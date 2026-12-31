// HDR at the display's full brightness. Blood UI draws 8-bit SDR, so its texture slots can't carry it;
// but its Metal layer is clear wherever the UI draws nothing. So the video goes in a view of its own
// just under that one, in an AVSampleBufferDisplayLayer: the system's video path, which takes the
// decoder's 10-bit frames as they are and maps them to whatever the screen can do at the moment.
//
// Frames go to it straight from the streaming thread, already on time, so the UI needn't draw for the
// video to move.
#import "frame.h"
#ifdef JL_CORE_VIDEO
#import <AVFoundation/AVFoundation.h>
#import <AppKit/AppKit.h>
#import <CoreMedia/CoreMedia.h>
#import <QuartzCore/QuartzCore.h>

// Blood UI's own (pkg/ui/mac/shell_mac.m), which win over these at link time. These are for a program
// without it, such as this package's tests.
__attribute__((weak)) void *blood_mac_nswindow(uint64_t host) { return (void)host, NULL; }
__attribute__((weak)) float blood_ui_ui_scale(uint64_t host) { return (void)host, 1.0f; }

static NSWindow *window_of(uint64_t host) {
    return host && NSThread.isMainThread ? (__bridge NSWindow *)blood_mac_nswindow(host) : nil;
}

// ---- The views ----

@interface JlHdrVideo : NSView
@end

@implementation JlHdrVideo
- (CALayer *)makeBackingLayer {
    AVSampleBufferDisplayLayer *layer = [AVSampleBufferDisplayLayer layer];
    // The app has worked out the shape, pixel aspect and all.
    layer.videoGravity = AVLayerVideoGravityResize;
    layer.wantsExtendedDynamicRangeContent = YES;
#if __MAC_OS_X_VERSION_MAX_ALLOWED >= 260000
    if (@available(macOS 26.0, *)) layer.preferredDynamicRange = CADynamicRangeHigh;
#endif
    return layer;
}
@end

// Black all over, for the bars, with the video in it. Under the Metal view, so it never sees the mouse.
@interface JlHdrStage : NSView {
@public
    JlHdrVideo *_video;
    AVSampleBufferVideoRenderer *_renderer;
    CMVideoFormatDescriptionRef _format; // the watch's own
    CGFloat _shape;                      // width over height when the video is as big as fits; 0 otherwise
}
@end

@implementation JlHdrStage
- (instancetype)initWithFrame:(NSRect)frame {
    if (!(self = [super initWithFrame:frame])) return nil;
    self.wantsLayer = YES;
    self.layer.backgroundColor = CGColorGetConstantColor(kCGColorBlack);
    self.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    _video = [[JlHdrVideo alloc] initWithFrame:NSZeroRect];
    _video.wantsLayer = YES;
    _renderer = ((AVSampleBufferDisplayLayer *)_video.layer).sampleBufferRenderer;
    [self addSubview:_video];
    return self;
}
- (void)dealloc {
    if (_format) CFRelease(_format);
}
- (BOOL)isFlipped { return YES; }
- (NSView *)hitTest:(NSPoint)point { return (void)point, nil; }

static NSRect fitted(NSSize in, CGFloat shape) {
    CGFloat w = MIN(in.width, in.height * shape), h = w / shape;
    return NSMakeRect((in.width - w) / 2, (in.height - h) / 2, w, h);
}

- (void)moveVideoTo:(NSRect)to {
    // On whole pixels, as Blood UI puts its own: an edge between two would blend with the bars.
    to = [self backingAlignedRect:to options:NSAlignAllEdgesNearest];
    if (NSEqualRects(to, _video.frame)) return;
    [CATransaction begin];
    CATransaction.disableActions = YES;
    _video.frame = to;
    [CATransaction commit];
}

- (void)place:(NSRect)to {
    NSRect fit = to.size.height > 0 ? fitted(self.bounds.size, to.size.width / to.size.height) : NSZeroRect;
    bool fits = to.size.height > 0 && fabs(fit.origin.x - to.origin.x) < 1 && fabs(fit.origin.y - to.origin.y) < 1
        && fabs(fit.size.width - to.size.width) < 1.5 && fabs(fit.size.height - to.size.height) < 1.5;
    _shape = fits ? to.size.width / to.size.height : 0;
    [self moveVideoTo:to];
}

// While the user drags the window's edge, or it goes full screen, AppKit resizes this before the app
// has laid out again: a video that filled the window keeps filling it.
- (void)resizeSubviewsWithOldSize:(NSSize)old {
    (void)old;
    if (_shape > 0) [self moveVideoTo:fitted(self.bounds.size, _shape)];
}
@end

// ---- Frames ----

// A streaming thread's, or the main one's when a view starts watching; one at a time either way.
static void enqueue(void *data, pixels p, const jl_frame *info) {
    if (!(info->flags & JL_KEPT_HDR)) return;
    @autoreleasepool {
        JlHdrStage *stage = (__bridge JlHdrStage *)data;
        if (!stage->_format || !CMVideoFormatDescriptionMatchesImageBuffer(stage->_format, p)) {
            if (stage->_format) CFRelease(stage->_format);
            stage->_format = NULL;
            if (CMVideoFormatDescriptionCreateForImageBuffer(NULL, p, &stage->_format)) return;
        }
        CMSampleTimingInfo timing = {kCMTimeInvalid, kCMTimeZero, kCMTimeInvalid};
        CMSampleBufferRef sample = NULL;
        if (CMSampleBufferCreateReadyWithImageBuffer(NULL, p, stage->_format, &timing, &sample)) return;
        CFArrayRef all = CMSampleBufferGetSampleAttachmentsArray(sample, true);
        CFDictionarySetValue((CFMutableDictionaryRef)CFArrayGetValueAtIndex(all, 0), kCMSampleAttachmentKey_DisplayImmediately, kCFBooleanTrue);
        AVSampleBufferVideoRenderer *renderer = stage->_renderer;
        // The system may take its video hardware back (sleep, a GPU reset): it says so, once, and wants
        // this before it goes on.
        if (renderer.status == AVQueuedSampleBufferRenderingStatusFailed || renderer.requiresFlushToResumeDecoding) [renderer flush];
        [renderer enqueueSampleBuffer:sample];
        CFRelease(sample);
    }
}

// ---- A view ----

typedef struct {
    jl_object object;
    uint64_t window;
    surface *surface;
    CFTypeRef stage; // a JlHdrStage
} hdr_view;

static void teardown(jl_object *object) {
    hdr_view *v = (hdr_view *)object;
    @autoreleasepool {
        jl_surface_watch(v->surface, NULL, NULL);
        jl_surface_unref(v->surface);
        JlHdrStage *stage = CFBridgingRelease(v->stage);
        [stage->_renderer flushWithRemovalOfDisplayedImage:YES completionHandler:nil];
        [stage removeFromSuperview];
    }
    free(v);
}

// Puts the stage right under Blood UI's Metal view, over whatever else is in the window. Blood UI slips
// its glass in there too, when the app asks for some, so this is looked at every time.
static bool stack(JlHdrStage *stage, NSWindow *window) {
    NSView *root = window.contentView;
    NSArray<NSView *> *views = root.subviews;
    NSUInteger metal = [views indexOfObjectPassingTest:^BOOL(NSView *view, NSUInteger i, BOOL *stop) {
        (void)i, (void)stop;
        return [view.layer isKindOfClass:CAMetalLayer.class];
    }];
    if (metal == NSNotFound) return false;
    if (metal > 0 && views[metal - 1] == stage) return true;
    if (stage.superview != root) stage.frame = root.bounds;
    [root addSubview:stage positioned:NSWindowBelow relativeTo:views[metal]];
    return true;
}

static void place(hdr_view *v, double x, double y, double width, double height) {
    CGFloat scale = blood_ui_ui_scale(v->window);
    if (!(width >= 0 && height >= 0 && isfinite(x) && isfinite(y) && isfinite(width) && isfinite(height))) return;
    [(__bridge JlHdrStage *)v->stage place:NSMakeRect(x * scale, y * scale, width * scale, height * scale)];
}

// 0 without a window, or off the main thread; 1 for one on no screen (minimized); 2 and 3 for one on a
// screen that goes no brighter than SDR white, and on one that does.
uint32_t jl_hdr_screen(uint64_t host, jl_display *out) {
    (void)out;
    @autoreleasepool {
        NSWindow *window = window_of(host);
        if (!window) return 0;
        if (!window.screen) return 1;
        return window.screen.maximumPotentialExtendedDynamicRangeColorComponentValue > 1.0 ? 3 : 2;
    }
}

// A view showing `picture`'s frames, from the next jl_hdr_place on; 0 without a window.
uint64_t jl_hdr_open(uint64_t host, surface *picture) {
    @autoreleasepool {
        NSWindow *window = window_of(host);
        hdr_view *v = window ? calloc(1, sizeof *v) : NULL;
        if (!v) return 0;
        JlHdrStage *stage = [[JlHdrStage alloc] initWithFrame:window.contentView.bounds];
        v->window = host;
        v->surface = jl_surface_ref(picture);
        v->stage = CFBridgingRetain(stage);
        jl_surface_watch(picture, enqueue, (__bridge void *)stage);
        return jl_publish(&v->object, JL_HDR_VIEW, teardown);
    }
}

// Whether `view` is still one of `picture` in that window.
uint32_t jl_hdr_shows(uint64_t view, uint64_t host, surface *picture) {
    hdr_view *v = jl_get(view, JL_HDR_VIEW);
    if (!v) return 0;
    bool same = v->window == host && v->surface == picture;
    jl_put(&v->object);
    return same;
}

// Moves the video, and with `stacked` first puts the view back under Blood UI's. 0 when it can't be.
uint32_t jl_hdr_place(uint64_t view, uint32_t stacked, double x, double y, double width, double height) {
    hdr_view *v = NSThread.isMainThread ? jl_get(view, JL_HDR_VIEW) : NULL;
    if (!v) return 0;
    bool there;
    @autoreleasepool {
        there = !stacked || stack((__bridge JlHdrStage *)v->stage, window_of(v->window));
        if (there) place(v, x, y, width, height);
    }
    jl_put(&v->object);
    return there;
}

void jl_hdr_close(uint64_t view) {
    if (NSThread.isMainThread) jl_retire(view, JL_HDR_VIEW);
}

// ---- For the tests ----

static uint32_t be(const uint8_t *at, int bytes) {
    uint32_t v = 0;
    while (bytes--) v = v << 8 | *at++;
    return v;
}

static NSData *data_of(CVPixelBufferRef p, CFStringRef key, NSUInteger len) {
    id value = CFBridgingRelease(CVBufferCopyAttachment(p, key, NULL));
    return [value isKindOfClass:NSData.class] && [value length] == len ? value : nil;
}

static NSString *name_of(CVPixelBufferRef p, CFStringRef key) { return CFBridgingRelease(CVBufferCopyAttachment(p, key, NULL)); }

uint32_t jl_check_hdr_frame(surface *picture, jl_hdr_frame *out) {
    jl_frame info;
    pixels p = NULL;
    bool kept = jl_surface_latest(picture, &info, &p) && info.flags & JL_KEPT_HDR;
    if (kept) @autoreleasepool {
        *out = (jl_hdr_frame){.format = CVPixelBufferGetPixelFormatType(p)};
        NSString *primaries = name_of(p, kCVImageBufferColorPrimariesKey), *transfer = name_of(p, kCVImageBufferTransferFunctionKey),
                 *matrix = name_of(p, kCVImageBufferYCbCrMatrixKey);
        if (primaries) out->primaries = (uint32_t)CVColorPrimariesGetIntegerCodePointForString((__bridge CFStringRef)primaries);
        if (transfer) out->transfer = (uint32_t)CVTransferFunctionGetIntegerCodePointForString((__bridge CFStringRef)transfer);
        if (matrix) out->matrix = (uint32_t)CVYCbCrMatrixGetIntegerCodePointForString((__bridge CFStringRef)matrix);
        const uint8_t *display = data_of(p, kCVImageBufferMasteringDisplayColorVolumeKey, 24).bytes;
        if (display) {
            out->green_x = be(display, 2), out->blue_x = be(display + 4, 2), out->red_x = be(display + 8, 2), out->white_x = be(display + 12, 2);
            out->mastering_max = be(display + 16, 4), out->mastering_min = be(display + 20, 4);
        }
        const uint8_t *light = data_of(p, kCVImageBufferContentLightLevelInfoKey, 4).bytes;
        if (light) out->max_cll = be(light, 2), out->max_fall = be(light + 2, 2);
        if (!CVPixelBufferLockBaseAddress(p, kCVPixelBufferLock_ReadOnly)) {
            size_t x = info.width / 2, y = info.height / 2;
            const uint16_t *luma = (const void *)((const uint8_t *)CVPixelBufferGetBaseAddressOfPlane(p, 0) + y * CVPixelBufferGetBytesPerRowOfPlane(p, 0));
            const uint16_t *chroma = (const void *)((const uint8_t *)CVPixelBufferGetBaseAddressOfPlane(p, 1) + y / 2 * CVPixelBufferGetBytesPerRowOfPlane(p, 1));
            out->y = luma[x] >> 6, out->cb = chroma[x & ~1u] >> 6, out->cr = chroma[x | 1u] >> 6;
            CVPixelBufferUnlockBaseAddress(p, kCVPixelBufferLock_ReadOnly);
        }
    }
    if (p) jl_pixels_unref(p);
    return kept;
}
#endif
