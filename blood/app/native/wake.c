// How far local time is ahead of UTC now, in seconds.
#define _DEFAULT_SOURCE
#include <time.h>

long long jw_utc_offset(void) {
    time_t now = time(NULL);
#ifdef _WIN32
    struct tm local, utc;
    if (localtime_s(&local, &now) || gmtime_s(&utc, &now)) return 0;
    // Both as if UTC: what's between them is the offset, daylight saving included.
    return (long long)(_mkgmtime(&local) - _mkgmtime(&utc));
}
#else
    struct tm local;
    return localtime_r(&now, &local) ? (long long)local.tm_gmtoff : 0;
}
#endif

// Whatever jsystem hears wakes the UI through the player's pipe, so there's one descriptor to watch.
void jl_wake(void);
void js_set_wake(void (*wake)(void));
void jw_connect_wake(void) { js_set_wake(jl_wake); }

// Blood UI watches the pipe except on Windows, where this ends the window's wait instead (`ui_win_post_wake`,
// safe from any thread, and with a window that has closed).
#ifdef _WIN32
#include <stdatomic.h>
unsigned long long ui_win_post_wake(unsigned long long host);
void jl_set_end_wait(void (*end)(void));
static atomic_ullong waiting;
static void end_wait(void) { ui_win_post_wake(atomic_load(&waiting)); }
void jw_wake_window(unsigned long long host) {
    if (atomic_exchange(&waiting, host) != host) jl_set_end_wait(end_wait);
}
#else
void jw_wake_window(unsigned long long host) { (void)host; }
#endif

#ifndef __APPLE__
// Full screen is told from the window's size there, and the pointer stays.
unsigned int jw_is_full_screen(unsigned long long host) { return (void)host, 0; }
#ifdef _WIN32
__declspec(dllimport) int __stdcall ShowCursor(int show);
void jw_hide_pointer(void) { ShowCursor(0); }
void jw_show_pointer(void) { ShowCursor(1); }
#else
void jw_hide_pointer(void) {}
void jw_show_pointer(void) {}
#endif
#endif

// BGRA to RGBA, where that's all a texture takes.
void jw_swap_red_blue(unsigned char *pixels, unsigned long long len) {
    for (unsigned long long i = 0; i + 3 < len; i += 4) {
        unsigned char blue = pixels[i];
        pixels[i] = pixels[i + 2];
        pixels[i + 2] = blue;
    }
}
