// Linux controllers: the kernel's evdev nodes, read on a thread of their own, and inotify for the
// ones plugged in later.
#define _GNU_SOURCE
#include "system.h"
#include "linux.h"
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <linux/input.h>
#include <math.h>
#include <poll.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/inotify.h>
#include <sys/ioctl.h>
#include <unistd.h>

#define INPUT_DIR "/dev/input"
enum { PADS = 16 };

typedef struct {
    int fd, node;          // /dev/input/event<node>
    bool by_place;         // its X and Y are named for where they are
    bool dpad_buttons;     // its d-pad is four buttons, not a hat
    bool dropped;          // the kernel's buffer overflowed: skip to the next report
    uint32_t held;         // a bit per button
    struct input_absinfo axes[2];
    int32_t raw[2];
    js_stick stick;
} pad;

static pad pads[PADS];
static int pad_count;
// While opening one: what's already held isn't pressed now, like the A that launched the app.
static bool quiet;

static bool has(const uint8_t *bits, int bit) { return bits[bit / 8] >> (bit % 8) & 1; }

static int button_of(const pad *p, int code) {
    switch (code) {
        case BTN_DPAD_UP: return JS_UP;
        case BTN_DPAD_DOWN: return JS_DOWN;
        case BTN_DPAD_LEFT: return JS_LEFT;
        case BTN_DPAD_RIGHT: return JS_RIGHT;
        case BTN_SOUTH: return JS_SOUTH;
        case BTN_EAST: return JS_EAST;
        // The kernel calls these two north and west, and also X and Y, which on an Xbox controller
        // are the other way round. Its drivers go by the letters, but for Sony's and Nintendo's.
        case BTN_X: return p->by_place ? JS_NORTH : JS_WEST;
        case BTN_Y: return p->by_place ? JS_WEST : JS_NORTH;
        case BTN_START: return JS_START_BUTTON;
        case BTN_SELECT: return JS_SELECT;
        case BTN_TL: return JS_LEFT_BUMPER;
        case BTN_TR: return JS_RIGHT_BUMPER;
        default: return -1;
    }
}

static void set_button(pad *p, int button, bool down) {
    if (button < 0 || (p->held >> button & 1) == down) return;
    p->held ^= 1u << button;
    if (!quiet) js_push(down ? JS_PRESS : JS_RELEASE, (uint32_t)button, 0);
}

static void set_hat(pad *p, int code, int value) {
    if (p->dpad_buttons) return;
    int back = code == ABS_HAT0X ? JS_LEFT : JS_UP, on = code == ABS_HAT0X ? JS_RIGHT : JS_DOWN;
    // Let go of one side first: a hat can go straight from one to the other.
    if (value >= 0) set_button(p, back, false);
    if (value <= 0) set_button(p, on, false);
    if (value < 0) set_button(p, back, true);
    if (value > 0) set_button(p, on, true);
}

// The stick, less the driver's own dead zone, with what's left stretched over the whole range.
static void move_stick(pad *p) {
    float at[2], dead = 0;
    for (int i = 0; i < 2; i++) {
        float range = (float)p->axes[i].maximum - (float)p->axes[i].minimum;
        if (range <= 0) return;
        at[i] = ((float)p->raw[i] - (float)p->axes[i].minimum) / range * 2 - 1;
        dead = fmaxf(dead, (float)p->axes[i].flat / range * 2);
    }
    float far = fminf(hypotf(at[0], at[1]), 1);
    float scale = far <= dead || dead >= 1 ? 0 : (far - dead) / (1 - dead) / far;
    // evdev's y grows downwards. (+ 0: no negative zero.)
    js_move_stick(&p->stick, at[0] * scale + 0.0f, -at[1] * scale + 0.0f);
}

// Asks how everything is, after events were lost or on opening.
static void catch_up(pad *p) {
    uint8_t keys[KEY_MAX / 8 + 1] = {0};
    if (ioctl(p->fd, EVIOCGKEY(sizeof keys), keys) >= 0)
        for (int code = BTN_MISC; code <= KEY_MAX; code++) {
            int button = button_of(p, code);
            if (button >= JS_SOUTH || p->dpad_buttons) set_button(p, button, has(keys, code));
        }
    struct input_absinfo axis;
    for (int code = ABS_HAT0X; code <= ABS_HAT0Y; code++)
        if (ioctl(p->fd, EVIOCGABS(code), &axis) >= 0) set_hat(p, code, axis.value);
    for (int i = 0; i < 2; i++)
        if (ioctl(p->fd, EVIOCGABS(ABS_X + i), &axis) >= 0) p->raw[i] = axis.value;
    if (!quiet) move_stick(p);
}

static void open_node(const char *name) {
    int node, end = 0;
    if (sscanf(name, "event%d%n", &node, &end) != 1 || name[end] || pad_count == PADS) return;
    for (int i = 0; i < pad_count; i++) if (pads[i].node == node) return;
    char path[64];
    snprintf(path, sizeof path, INPUT_DIR "/event%d", node);
    // Refused until udev has let the user at it, which inotify tells as a change of attributes.
    int fd = open(path, O_RDONLY | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) return;
    pad p = {.fd = fd, .node = node};
    uint8_t keys[KEY_MAX / 8 + 1] = {0}, axes[ABS_MAX / 8 + 1] = {0};
    struct input_id id = {0};
    // Not a keyboard or a mouse, nor a controller's own touchpad or motion sensors: those are nodes
    // without an A button.
    if (ioctl(fd, EVIOCGBIT(EV_KEY, sizeof keys), keys) < 0 || ioctl(fd, EVIOCGBIT(EV_ABS, sizeof axes), axes) < 0 ||
        !has(keys, BTN_GAMEPAD) || !has(axes, ABS_X) || !has(axes, ABS_Y) || ioctl(fd, EVIOCGID, &id) < 0 ||
        ioctl(fd, EVIOCGABS(ABS_X), &p.axes[0]) < 0 || ioctl(fd, EVIOCGABS(ABS_Y), &p.axes[1]) < 0) {
        close(fd);
        return;
    }
    p.by_place = id.vendor == 0x054c || id.vendor == 0x057e;
    p.dpad_buttons = has(keys, BTN_DPAD_UP);
    pads[pad_count] = p;
    quiet = true;
    catch_up(&pads[pad_count++]);
    quiet = false;
}

static void drop_pad(int i) {
    close(pads[i].fd);
    pads[i] = pads[--pad_count];
    js_push(JS_GONE, 0, 0);
}

static void hear(pad *p, const struct input_event *event) {
    if (event->type == EV_SYN) {
        if (event->code == SYN_DROPPED) p->dropped = true;
        if (event->code != SYN_REPORT) return;
        if (p->dropped) catch_up(p); else move_stick(p);
        p->dropped = false;
    } else if (p->dropped) {
        return;
    } else if (event->type == EV_KEY && event->value != 2) {
        set_button(p, button_of(p, event->code), event->value);
    } else if (event->type == EV_ABS) {
        if (event->code == ABS_X || event->code == ABS_Y) p->raw[event->code - ABS_X] = event->value;
        if (event->code == ABS_HAT0X || event->code == ABS_HAT0Y) set_hat(p, event->code, event->value);
    }
}

// False once the controller is gone.
static bool read_pad(pad *p) {
    struct input_event events[32];
    for (;;) {
        ssize_t n = read(p->fd, events, sizeof events);
        if (n < 0 && errno == EINTR) continue;
        if (n < 0) return errno == EAGAIN;
        if (n == 0) return false;
        for (size_t i = 0; i < (size_t)n / sizeof *events; i++) hear(p, &events[i]);
    }
}

static void read_changes(int watch) {
    _Alignas(struct inotify_event) char bytes[4096];
    ssize_t n;
    while ((n = read(watch, bytes, sizeof bytes)) > 0)
        for (char *at = bytes; at < bytes + n;) {
            const struct inotify_event *event = (const void *)at;
            if (event->len) open_node(event->name);
            at += sizeof *event + event->len;
        }
}

static void *run(void *unused) {
    (void)unused;
    int watch = inotify_init1(IN_NONBLOCK | IN_CLOEXEC);
    // Watch before looking, so one plugged in meanwhile isn't missed.
    if (watch < 0 || inotify_add_watch(watch, INPUT_DIR, IN_CREATE | IN_MOVED_TO | IN_ATTRIB) < 0) {
        if (watch >= 0) close(watch);
        return NULL; // no input devices here (a container)
    }
    DIR *dir = opendir(INPUT_DIR);
    if (dir) {
        for (struct dirent *entry; (entry = readdir(dir));) open_node(entry->d_name);
        closedir(dir);
    }
    for (;;) {
        struct pollfd fds[PADS + 1] = {{.fd = watch, .events = POLLIN}};
        for (int i = 0; i < pad_count; i++) fds[i + 1] = (struct pollfd){.fd = pads[i].fd, .events = POLLIN};
        if (poll(fds, (nfds_t)pad_count + 1, -1) < 0) {
            if (errno == EINTR) continue;
            return NULL;
        }
        // Backwards: dropping one moves the last into its place. New ones come after.
        for (int i = pad_count - 1; i >= 0; i--)
            if (fds[i + 1].revents && !read_pad(&pads[i])) drop_pad(i);
        if (fds[0].revents) read_changes(watch);
    }
}

void js_start_pads(void) {
    pthread_t thread;
    if (pthread_create(&thread, NULL, run, NULL) == 0) pthread_detach(thread);
}
