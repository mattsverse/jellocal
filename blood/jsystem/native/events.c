// The queue every callback pushes into.
#include "system.h"
#include <math.h>
#include <stdlib.h>
#include <string.h>

#ifdef _WIN32
#include <windows.h>
static SRWLOCK guard = SRWLOCK_INIT;
static void lock(void) { AcquireSRWLockExclusive(&guard); }
static void unlock(void) { ReleaseSRWLockExclusive(&guard); }
#else
#include <pthread.h>
static pthread_mutex_t guard = PTHREAD_MUTEX_INITIALIZER;
static void lock(void) { pthread_mutex_lock(&guard); }
static void unlock(void) { pthread_mutex_unlock(&guard); }
#endif

enum { ROOM = 256 };
typedef struct entry { js_event event; uint8_t *text; } entry;
static entry queue[ROOM];
static entry given; // the UI thread's: what js_next last gave
static uint32_t first, count;
static void (*wake_ui)(void);

void js_set_wake(void (*wake)(void)) {
    lock();
    wake_ui = wake;
    unlock();
}

static void push(entry e) {
    lock();
    if (count == ROOM) {
        // The UI has been stuck for a while. Any one of these could be a button let go, so rather
        // than lose that and repeat its key for good, forget them all and let everything go. All but
        // the few with a text: someone is waiting for each of those.
        entry kept[ROOM];
        uint32_t n = 0;
        for (uint32_t i = 0; i < ROOM; i++) {
            entry old = queue[(first + i) % ROOM];
            if (old.event.kind < JS_FOLDER) continue;
            if (n < ROOM / 2) kept[n++] = old;
            else free(old.text);
        }
        queue[0] = (entry){.event.kind = JS_GONE};
        memcpy(queue + 1, kept, n * sizeof *kept);
        first = 0;
        count = 1 + n;
    }
    queue[(first + count++) % ROOM] = e;
    void (*wake)(void) = wake_ui;
    unlock();
    if (wake) wake();
}

void js_push(uint32_t kind, uint32_t code, double value) { push((entry){{kind, code, value}, NULL}); }

void js_push_text(uint32_t kind, uint32_t code, const uint8_t *text, size_t len) {
    uint8_t *copy = len ? malloc(len) : NULL;
    if (copy) memcpy(copy, text, len);
    push((entry){{kind, code, copy ? (double)len : 0}, copy});
}

uint32_t js_next(js_event *out) {
    lock();
    uint32_t some = count > 0;
    if (some) {
        free(given.text);
        given = queue[first];
        *out = given.event;
        first = (first + 1) % ROOM;
        count--;
    }
    unlock();
    return some;
}

size_t js_text(uint8_t *out, size_t room) {
    size_t len = given.text ? (size_t)given.event.value : 0;
    if (len && len <= room) memcpy(out, given.text, len);
    return len;
}

void js_move_stick(js_stick *stick, float x, float y) {
    const float to[2] = {x, y};
    for (uint32_t axis = 0; axis < 2; axis++) {
        float was = stick->at[axis];
        // Back to the middle always counts.
        if (to[axis] == was || (to[axis] != 0 && fabsf(to[axis] - was) < 0.01f)) continue;
        stick->at[axis] = to[axis];
        js_push(JS_AXIS, axis, to[axis]);
    }
}
