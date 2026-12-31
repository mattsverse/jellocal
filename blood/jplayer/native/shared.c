// What threads share: handles, the wake flag and its pipe, and each player's state.
#define _GNU_SOURCE
#include "frame.h"
#include <stdatomic.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#ifndef _WIN32
#include <errno.h>
#include <fcntl.h>
#include <pthread.h>
#include <unistd.h>
#endif

// ---- Handles ----

// A handle is a slot and that slot's generation, so a stale one (a copy kept past the close) finds
// nothing rather than freed memory.
#define SLOTS 64u
static struct { jl_object *object; uint32_t generation; } slots[SLOTS];
static GMutex slots_lock;

uint64_t jl_publish(jl_object *object, uint32_t kind, void (*destroy)(jl_object *)) {
    object->refs = 1;
    object->kind = kind;
    object->destroy = destroy;
    uint64_t handle = 0;
    g_mutex_lock(&slots_lock);
    for (uint32_t i = 0; i < SLOTS && !handle; i++) {
        if (slots[i].object) continue;
        slots[i].object = object;
        handle = (uint64_t)++slots[i].generation << 8 | i;
    }
    g_mutex_unlock(&slots_lock);
    if (!handle) destroy(object);
    return handle;
}

static jl_object *find(uint64_t handle, uint32_t kind) {
    uint64_t i = handle & 0xff;
    if (i >= SLOTS || handle >> 8 != slots[i].generation) return NULL;
    jl_object *object = slots[i].object;
    return object && object->kind == kind ? object : NULL;
}

void *jl_get(uint64_t handle, uint32_t kind) {
    g_mutex_lock(&slots_lock);
    jl_object *object = find(handle, kind);
    if (object) object->refs++;
    g_mutex_unlock(&slots_lock);
    return object;
}

void jl_put(jl_object *object) {
    g_mutex_lock(&slots_lock);
    uint32_t left = --object->refs;
    g_mutex_unlock(&slots_lock);
    if (!left) object->destroy(object);
}

void jl_retire(uint64_t handle, uint32_t kind) {
    g_mutex_lock(&slots_lock);
    jl_object *object = find(handle, kind);
    if (object) slots[handle & 0xff].object = NULL;
    g_mutex_unlock(&slots_lock);
    if (object) jl_put(object);
}

// ---- Waking the UI ----

static atomic_bool wake_pending;
uint32_t jl_wake_pending(void) { return atomic_load(&wake_pending); }

#ifdef _WIN32
// Blood UI can't watch a descriptor here: the app gives a function that ends its window's wait, and asks
// after the flag then.
static _Atomic(void (*)(void)) end_wait;
void jl_set_end_wait(void (*end)(void)) { atomic_store(&end_wait, end); }
int32_t jl_wake_fd(void) { return -1; }
void jl_wake(void) {
    if (atomic_exchange(&wake_pending, true)) return;
    void (*end)(void) = atomic_load(&end_wait);
    if (end) end();
}
void jl_wake_drain(void) { atomic_store(&wake_pending, false); }
#else
static int wake_pipe[2] = {-1, -1};
static pthread_once_t wake_once = PTHREAD_ONCE_INIT;

static void open_wake_pipe(void) {
    if (pipe(wake_pipe)) { wake_pipe[0] = wake_pipe[1] = -1; return; }
    for (int i = 0; i < 2; i++) {
        fcntl(wake_pipe[i], F_SETFL, O_NONBLOCK);
        fcntl(wake_pipe[i], F_SETFD, FD_CLOEXEC);
    }
}

int32_t jl_wake_fd(void) {
    pthread_once(&wake_once, open_wake_pipe);
    return wake_pipe[0];
}

void jl_wake(void) {
    if (jl_wake_fd() < 0 || atomic_exchange(&wake_pending, true)) return;
    ssize_t n;
    do n = write(wake_pipe[1], "", 1); while (n < 0 && errno == EINTR);
}

// Clears the flag after reading: a wake in between writes nothing, but what it's about was there
// before the caller looks. The other order could eat its byte and leave the flag set for good.
void jl_wake_drain(void) {
    char bytes[16];
    ssize_t n;
    if (jl_wake_fd() < 0) return;
    do n = read(wake_pipe[0], bytes, sizeof bytes); while (n > 0 || (n < 0 && errno == EINTR));
    atomic_store(&wake_pending, false);
}
#endif

// ---- A player's state ----

// playback.blood's `Playback`; pipeline.blood's `Pipe`.
typedef struct { double start, rate, last_seek, refused_seek; uint32_t prerolled, exact; } playback;
typedef struct { uint64_t playbin, sink, bus, thread; } pipe_of;

typedef struct {
    jl_object object;
    surface *surface;
    converter *converter; // the streaming thread's own
    pipe_of pipe;         // written before any thread or handle has the player, and once none has
    GMutex seeks; // guards `playback`, held through each seek; taken before `lock`
    playback playback;
    GMutex lock; // guards the two below
    uint32_t status;
    char *error;
    size_t error_len;
    atomic_uint flags;
    atomic_int pending_audio;
} player;

// `before`, or NULL, is a player whose picture this one starts with.
player *jl_player_new(player *before) {
    player *p = calloc(1, sizeof *p);
    if (!p) return NULL;
    p->surface = before ? jl_surface_ref(before->surface) : jl_surface_new();
    p->converter = jl_converter_new();
    g_mutex_init(&p->seeks);
    g_mutex_init(&p->lock);
    atomic_store(&p->pending_audio, -1);
    return p;
}

// Once nothing calls back into it.
void jl_player_free(player *p) {
    jl_converter_free(p->converter);
    jl_surface_unref(p->surface);
    g_mutex_clear(&p->seeks);
    g_mutex_clear(&p->lock);
    free(p->error);
    free(p);
}

surface *jl_player_surface(player *p) { return p->surface; }
converter *jl_player_converter(player *p) { return p->converter; }
void jl_player_pipe(player *p, pipe_of *out) { *out = p->pipe; }
void jl_player_set_pipe(player *p, const pipe_of *pipe) { p->pipe = *pipe; }

void jl_player_lock(player *p, playback *out) {
    g_mutex_lock(&p->seeks);
    *out = p->playback;
}
void jl_player_unlock(player *p, const playback *now) {
    p->playback = *now;
    g_mutex_unlock(&p->seeks);
}

uint32_t jl_player_flags(player *p) { return atomic_load(&p->flags); }
void jl_player_raise(player *p, uint32_t flags) { atomic_fetch_or(&p->flags, flags); }
void jl_player_lower(player *p, uint32_t flags) { atomic_fetch_and(&p->flags, ~flags); }
int32_t jl_player_swap_audio(player *p, int32_t nth) { return atomic_exchange(&p->pending_audio, nth); }

void jl_player_say(player *p, uint32_t status, const uint8_t *error, size_t len) {
    char *text = len ? malloc(len) : NULL;
    if (text) memcpy(text, error, len);
    g_mutex_lock(&p->lock);
    char *old = p->error;
    p->status = status;
    p->error = text;
    p->error_len = text ? len : 0;
    g_mutex_unlock(&p->lock);
    free(old);
}

uint32_t jl_player_status(player *p) {
    g_mutex_lock(&p->lock);
    uint32_t status = p->status;
    g_mutex_unlock(&p->lock);
    return status;
}

// Writes as much of the error's text as fits; gives its whole length.
uint64_t jl_player_error(player *p, uint8_t *out, size_t cap) {
    g_mutex_lock(&p->lock);
    size_t len = p->error_len;
    if (len && cap) memcpy(out, p->error, len < cap ? len : cap);
    g_mutex_unlock(&p->lock);
    return len;
}

// ---- libass's three objects, under one lock ----

typedef struct { uint64_t library, track, renderer; } libass;
typedef struct { jl_object object; GMutex lock; libass all; } ass;

ass *jl_ass_new(const libass *all) {
    ass *a = calloc(1, sizeof *a);
    if (!a) return NULL;
    g_mutex_init(&a->lock);
    a->all = *all;
    return a;
}
ass *jl_ass_enter(uint64_t handle, libass *out) {
    ass *a = jl_get(handle, JL_ASS);
    if (!a) return NULL;
    g_mutex_lock(&a->lock);
    *out = a->all;
    return a;
}
void jl_ass_leave(ass *a) {
    g_mutex_unlock(&a->lock);
    jl_put(&a->object);
}
void jl_ass_free(ass *a, libass *out) {
    *out = a->all;
    g_mutex_clear(&a->lock);
    free(a);
}

// ---- Small things ----

void jl_log(const uint8_t *text, size_t len) { fprintf(stderr, "jellocal: %.*s\n", (int)len, (const char *)text); }
void jl_peek(void *out, size_t n, const void *from) { if (n) memcpy(out, from, n); }
