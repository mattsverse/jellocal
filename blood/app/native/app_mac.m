// What the window needs of AppKit beyond Blood UI's own host.
#import <AppKit/AppKit.h>
#include <stdint.h>

// Blood UI's; none in a headless build.
__attribute__((weak)) void *blood_mac_nswindow(uint64_t host) { return (void)host, NULL; }

uint32_t jw_is_full_screen(uint64_t host) {
    NSWindow *window = host ? (__bridge NSWindow *)blood_mac_nswindow(host) : nil;
    return window && (window.styleMask & NSWindowStyleMaskFullScreen) ? 1 : 0;
}

// Until the pointer next moves, which AppKit sees to.
void jw_hide_pointer(void) { [NSCursor setHiddenUntilMouseMoves:YES]; }
void jw_show_pointer(void) {} // AppKit does, when it moves
