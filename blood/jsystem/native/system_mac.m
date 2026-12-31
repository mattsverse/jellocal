// macOS: user defaults, IOKit, MediaPlayer and GameController.
#include "system.h"
#import <Foundation/Foundation.h>
#import <GameController/GameController.h>
#import <IOKit/pwr_mgt/IOPMLib.h>
#import <MediaPlayer/MediaPlayer.h>
#include <stdatomic.h>
#include <time.h>

uint64_t js_now(void) { return clock_gettime_nsec_np(CLOCK_UPTIME_RAW); }

// --- Appearance ---------------------------------------------------------------------------------

static atomic_bool dark;

static bool read_dark(void) {
    // Unset when light.
    NSString *style = [NSUserDefaults.standardUserDefaults stringForKey:@"AppleInterfaceStyle"];
    return [style caseInsensitiveCompare:@"dark"] == NSOrderedSame && style != nil;
}

static void check_dark(void) {
    bool now = read_dark();
    if (atomic_exchange(&dark, now) != now) js_push(JS_APPEARANCE, 0, now);
}

uint32_t js_is_dark(void) {
    js_start();
    return atomic_load(&dark);
}

// --- Keeping the display awake --------------------------------------------------------------------

void js_keep_awake(uint32_t on) {
    static IOPMAssertionID held = kIOPMNullAssertionID;
    if (on && held == kIOPMNullAssertionID) {
        IOReturn made = IOPMAssertionCreateWithName(kIOPMAssertionTypePreventUserIdleDisplaySleep,
                                                    kIOPMAssertionLevelOn, CFSTR("Jellocal is playing"), &held);
        if (made != kIOReturnSuccess) held = kIOPMNullAssertionID;
    } else if (!on && held != kIOPMNullAssertionID) {
        IOPMAssertionRelease(held);
        held = kIOPMNullAssertionID;
    }
}

// --- Now playing and media keys -------------------------------------------------------------------

static void set_commands(bool on) {
    MPRemoteCommandCenter *center = MPRemoteCommandCenter.sharedCommandCenter;
    NSArray<MPRemoteCommand *> *commands = @[
        center.playCommand, center.pauseCommand, center.togglePlayPauseCommand,
        center.nextTrackCommand, center.previousTrackCommand,
    ]; // in the order of JS_PLAY and the rest
    static bool listening;
    if (on && !listening) {
        listening = true;
        [commands enumerateObjectsUsingBlock:^(MPRemoteCommand *command, NSUInteger key, BOOL *stop) {
            (void)stop;
            [command addTargetWithHandler:^MPRemoteCommandHandlerStatus(MPRemoteCommandEvent *event) {
                (void)event;
                js_push(JS_MEDIA, (uint32_t)key, 0);
                return MPRemoteCommandHandlerStatusSuccess;
            }];
        }];
    }
    for (MPRemoteCommand *command in commands) command.enabled = on;
}

static NSString *text(const uint8_t *bytes, size_t len) {
    return [[NSString alloc] initWithBytes:bytes length:len encoding:NSUTF8StringEncoding] ?: @"";
}

void js_now_playing(const uint8_t *title, size_t title_len, const uint8_t *subtitle, size_t subtitle_len,
                    double duration, double position, double rate, uint32_t playing) {
    @autoreleasepool {
        NSMutableDictionary<NSString *, id> *info = [@{
            MPMediaItemPropertyTitle: text(title, title_len),
            MPNowPlayingInfoPropertyElapsedPlaybackTime: @(position),
            MPNowPlayingInfoPropertyPlaybackRate: @(playing ? rate : 0.0),
            MPNowPlayingInfoPropertyDefaultPlaybackRate: @(rate),
        } mutableCopy];
        if (subtitle_len > 0) info[MPMediaItemPropertyArtist] = text(subtitle, subtitle_len);
        if (duration > 0) info[MPMediaItemPropertyPlaybackDuration] = @(duration);
        set_commands(true);
        MPNowPlayingInfoCenter *center = MPNowPlayingInfoCenter.defaultCenter;
        center.nowPlayingInfo = info;
        center.playbackState = playing ? MPNowPlayingPlaybackStatePlaying : MPNowPlayingPlaybackStatePaused;
    }
}

void js_clear_now_playing(void) {
    @autoreleasepool {
        MPNowPlayingInfoCenter *center = MPNowPlayingInfoCenter.defaultCenter;
        if (!center.nowPlayingInfo) return;
        center.nowPlayingInfo = nil;
        center.playbackState = MPNowPlayingPlaybackStateStopped;
        set_commands(false);
    }
}

// --- Controllers ----------------------------------------------------------------------------------

static void listen_to(GCController *controller) {
    static dispatch_queue_t presses;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ presses = dispatch_queue_create("jellocal.gamepad", DISPATCH_QUEUE_SERIAL); });
    GCExtendedGamepad *pad = controller.extendedGamepad;
    if (!pad) return; // a remote, or a wheel
    controller.handlerQueue = presses;
    void (^hear)(GCControllerButtonInput *, uint32_t) = ^(GCControllerButtonInput *button, uint32_t code) {
        button.pressedChangedHandler = ^(GCControllerButtonInput *input, float value, BOOL pressed) {
            (void)input, (void)value;
            js_push(pressed ? JS_PRESS : JS_RELEASE, code, 0);
        };
    };
    hear(pad.dpad.up, JS_UP);
    hear(pad.dpad.down, JS_DOWN);
    hear(pad.dpad.left, JS_LEFT);
    hear(pad.dpad.right, JS_RIGHT);
    hear(pad.buttonA, JS_SOUTH);
    hear(pad.buttonB, JS_EAST);
    hear(pad.buttonX, JS_WEST);
    hear(pad.buttonY, JS_NORTH);
    hear(pad.buttonMenu, JS_START_BUTTON);
    hear(pad.buttonOptions, JS_SELECT); // nil on some, which hears nothing
    hear(pad.leftShoulder, JS_LEFT_BUMPER);
    hear(pad.rightShoulder, JS_RIGHT_BUMPER);
    __block js_stick stick = {0};
    pad.leftThumbstick.valueChangedHandler = ^(GCControllerDirectionPad *input, float x, float y) {
        (void)input;
        js_move_stick(&stick, x, y);
    };
}

void js_start(void) {
    static dispatch_once_t once;
    dispatch_once(&once, ^{
        @autoreleasepool {
            atomic_store(&dark, read_dark());
            // Both centres post from the main run loop, which Blood UI runs.
            [NSDistributedNotificationCenter.defaultCenter
                addObserverForName:@"AppleInterfaceThemeChangedNotification" object:nil queue:nil
                        usingBlock:^(NSNotification *note) { (void)note; check_dark(); }];
            // Also while another app is in front, so a direction let go there isn't still held on
            // the way back; `System` ignores the presses.
            GCController.shouldMonitorBackgroundEvents = YES;
            NSNotificationCenter *center = NSNotificationCenter.defaultCenter;
            [center addObserverForName:GCControllerDidConnectNotification object:nil queue:nil
                            usingBlock:^(NSNotification *note) { listen_to(note.object); }];
            [center addObserverForName:GCControllerDidDisconnectNotification object:nil queue:nil
                            usingBlock:^(NSNotification *note) { (void)note; js_push(JS_GONE, 0, 0); }];
            for (GCController *controller in GCController.controllers) listen_to(controller);
        }
    });
}
