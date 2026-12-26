// The C under `jplayer`: only what Blood can't hold or read itself. That's memory several threads share
// (handles, locks, flags), the wake pipe, GStreamer structs behind macros, and pixels. Every decision is
// in the .blood files, which call GStreamer and libass directly (native.blood).
#pragma once
#include <stddef.h>
#include <stdint.h>

// Waking the UI: a flag, and a non-blocking pipe holding at most one unread byte. No pipe on Windows,
// where jl_wake_fd gives -1.
int32_t jl_wake_fd(void);
void jl_wake(void);
uint32_t jl_wake_pending(void);
void jl_wake_drain(void);

// What a handle names. jl_get pins it, or gives NULL for a handle that is 0 or closed; each needs a
// jl_put. The last one, after jl_retire, calls `destroy`.
typedef struct jl_object { uint32_t refs, kind; void (*destroy)(struct jl_object *); } jl_object;
enum { JL_PLAYER = 1, JL_ASS = 2, JL_HDR_VIEW = 3 };
uint64_t jl_publish(jl_object *object, uint32_t kind, void (*destroy)(jl_object *));
void *jl_get(uint64_t handle, uint32_t kind);
void jl_put(jl_object *object);
void jl_retire(uint64_t handle, uint32_t kind);

// One line on stderr.
void jl_log(const uint8_t *text, size_t len);
// Copies `n` bytes from C's memory into Blood's.
void jl_peek(void *out, size_t n, const void *from);

// jl_frame.flags: decoded and converted without the CPU touching a pixel; was 10-bit; was HDR; still
// is (10-bit YCbCr rather than BGRA, which only hdr.m and hdr_win.c can show). Of one that is: HLG rather
// than PQ; codes from 0 to 1023 rather than video range.
enum { JL_IN_PLACE = 1, JL_TEN_BIT = 2, JL_HDR = 4, JL_KEPT_HDR = 8, JL_HLG = 16, JL_FULL = 32 };
typedef struct jl_frame {
    uint64_t id; // counts up from 1
    uint32_t width, height, flags;
    uint32_t peak; // cd/m2, of one still HDR; 0 when it doesn't say
} jl_frame;

// What Windows says of a screen: whether it's in HDR, and how bright it goes and shows SDR's white, in cd/m2.
typedef struct jl_display { uint32_t hdr; float max, white; } jl_display;
// hdr.blood's `Curve`.
typedef struct jl_curve { float light[1024], gain[1024], black, luma, chroma, pad; } jl_curve;

// What a kept HDR frame says of itself, and the 10-bit codes of its middle pixel, for the tests.
typedef struct jl_hdr_frame {
    uint32_t format; // the CVPixelBuffer's four-character code
    uint32_t primaries, transfer, matrix; // ISO/IEC 23091-2; 0 when it doesn't say
    uint32_t mastering_max, mastering_min; // 0.0001 cd/m2
    uint32_t red_x, green_x, blue_x, white_x; // 0.00002
    uint32_t max_cll, max_fall;
    uint32_t y, cb, cr;
} jl_hdr_frame;
