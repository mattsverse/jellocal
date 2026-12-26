// Pixels: the picture on screen, and a decoder's frames turned into the BGRA Blood UI samples (8-bit, one
// plane). Which way a frame goes, what its colours are taken for, and the tone mapping are frames.blood's;
// here is what needs GstVideoFrame, CoreVideo or VideoToolbox.
#define _GNU_SOURCE
#include "frame.h"
#include <string.h>
#ifdef JL_CORE_VIDEO
#include <VideoToolbox/VideoToolbox.h>
#endif

// frames.blood's copies of these.
#define SAME(name, value) _Static_assert((name) == (value), #name)
SAME(GST_VIDEO_COLOR_RANGE_0_255, 1);
SAME(GST_VIDEO_COLOR_RANGE_16_235, 2);
SAME(GST_VIDEO_COLOR_MATRIX_BT709, 3);
SAME(GST_VIDEO_COLOR_MATRIX_BT601, 4);
SAME(GST_VIDEO_TRANSFER_BT709, 5);
SAME(GST_VIDEO_TRANSFER_SMPTE2084, 14);
SAME(GST_VIDEO_TRANSFER_ARIB_STD_B67, 15);
SAME(GST_VIDEO_COLOR_PRIMARIES_BT709, 1);
SAME(GST_VIDEO_COLOR_PRIMARIES_BT2020, 7);

// ---- Pixels ----

#ifdef JL_CORE_VIDEO
static pixels pixels_ref(pixels p) { return CVPixelBufferRetain(p); }
void jl_pixels_unref(pixels p) { CVPixelBufferRelease(p); }
#else
static pixels pixels_ref(pixels p) { return gst_buffer_ref(p); }
void jl_pixels_unref(pixels p) { gst_buffer_unref(p); }
#endif

// Gives `use` the pixels' memory and stride.
typedef void (*use_fn)(void *data, uint8_t *bytes, size_t stride);
static bool pixels_with(pixels p, bool write, uint32_t width, use_fn use, void *data) {
#ifdef JL_CORE_VIDEO
    (void)width;
    CVPixelBufferLockFlags flags = write ? 0 : kCVPixelBufferLock_ReadOnly;
    if (CVPixelBufferLockBaseAddress(p, flags)) return false;
    uint8_t *bytes = CVPixelBufferGetBaseAddress(p);
    if (bytes) use(data, bytes, CVPixelBufferGetBytesPerRow(p));
    CVPixelBufferUnlockBaseAddress(p, flags);
    return bytes != NULL;
#else
    GstMapInfo map;
    if (!gst_buffer_map(p, &map, write ? GST_MAP_WRITE : GST_MAP_READ)) return false;
    use(data, map.data, (size_t)width * 4);
    gst_buffer_unmap(p, &map);
    return true;
#endif
}

typedef struct { uint8_t *out; const jl_frame *info; } copying;
static void copy_rows(void *data, uint8_t *bytes, size_t stride) {
    const copying *c = data;
    size_t row = (size_t)c->info->width * 4;
    if (stride == row) memcpy(c->out, bytes, row * c->info->height);
    else for (size_t y = 0; y < c->info->height; y++) memcpy(c->out + y * row, bytes + y * stride, row);
}
uint32_t jl_pixels_copy(pixels p, const jl_frame *info, uint8_t *out, size_t cap) {
    return cap >= (size_t)info->width * info->height * 4 && pixels_with(p, false, info->width, copy_rows, &(copying){out, info});
}

// ---- The picture on screen ----

struct surface {
    GMutex lock;
    uint32_t refs;
    uint64_t last_id;
    jl_frame info;
    pixels shown;
    GMutex watching; // held through `watch`; taken before `lock`
    watch_fn watch;
    void *watch_data;
};

surface *jl_surface_new(void) {
    surface *s = g_new0(surface, 1);
    g_mutex_init(&s->lock);
    g_mutex_init(&s->watching);
    s->refs = 1;
    return s;
}

surface *jl_surface_ref(surface *s) {
    g_mutex_lock(&s->lock);
    s->refs++;
    g_mutex_unlock(&s->lock);
    return s;
}

void jl_surface_unref(surface *s) {
    g_mutex_lock(&s->lock);
    uint32_t left = --s->refs;
    g_mutex_unlock(&s->lock);
    if (left) return;
    if (s->shown) jl_pixels_unref(s->shown);
    g_mutex_clear(&s->lock);
    g_mutex_clear(&s->watching);
    g_free(s);
}

void jl_surface_show(surface *s, pixels taken, const jl_frame *made) {
    jl_frame info = *made;
    g_mutex_lock(&s->watching);
    g_mutex_lock(&s->lock);
    pixels old = s->shown;
    info.id = ++s->last_id;
    s->info = info;
    s->shown = taken;
    g_mutex_unlock(&s->lock);
    if (old) jl_pixels_unref(old);
    // Only this function replaces `taken`, under `watching`, so it's still there.
    if (s->watch) s->watch(s->watch_data, taken, &info);
    g_mutex_unlock(&s->watching);
}

void jl_surface_watch(surface *s, watch_fn watch, void *data) {
    g_mutex_lock(&s->watching);
    s->watch = watch;
    s->watch_data = data;
    if (watch && s->shown) watch(data, s->shown, &s->info);
    g_mutex_unlock(&s->watching);
}

uint32_t jl_surface_latest(surface *s, jl_frame *info, pixels *retained) {
    g_mutex_lock(&s->lock);
    bool there = s->shown != NULL;
    if (there && info) *info = s->info;
    if (there && retained) *retained = pixels_ref(s->shown);
    g_mutex_unlock(&s->lock);
    return there;
}

// ---- A stream's conversion ----

#define SLICES 4

#define TABLES_SIZE (2 * 1024 * 4 + 4100) // frames.blood's `Tables`, whose layout only it knows

struct converter {
    GstCaps *caps; // what the rest is for
    GstVideoInfo info;
    jl_stream stream;
    GstVideoConverter *plain;
    void *tables;
    tone_fn tone;
    GThreadPool *slicers;
    GMutex lock;
    GCond sliced;
    int slices_left;
    const GstVideoFrame *in; // the frame being sliced, and where it goes
    uint8_t *out;
    size_t stride;
#ifdef JL_CORE_VIDEO
    CVPixelBufferPoolRef pool;      // BGRA
    CVPixelBufferPoolRef deep_pool; // 10-bit, for HDR kept as it is
    VTPixelTransferSessionRef transfer;
#else
    GstBufferPool *pool;
#endif
};

converter *jl_converter_new(void) {
    converter *c = g_new0(converter, 1);
    g_mutex_init(&c->lock);
    g_cond_init(&c->sliced);
    return c;
}

static void forget_stream(converter *c) {
    g_clear_pointer(&c->caps, gst_caps_unref);
    g_clear_pointer(&c->plain, gst_video_converter_free);
    g_clear_pointer(&c->tables, g_free);
#ifdef JL_CORE_VIDEO
    CVPixelBufferPoolRelease(c->pool);
    CVPixelBufferPoolRelease(c->deep_pool);
    c->deep_pool = NULL;
    if (c->transfer) {
        VTPixelTransferSessionInvalidate(c->transfer);
        CFRelease(c->transfer);
    }
    c->transfer = NULL;
#else
    if (c->pool) {
        // Frames still out come back to it, and it goes with the last.
        gst_buffer_pool_set_active(c->pool, FALSE);
        gst_object_unref(c->pool);
    }
#endif
    c->pool = NULL;
}

void jl_converter_free(converter *c) {
    forget_stream(c);
    if (c->slicers) g_thread_pool_free(c->slicers, FALSE, TRUE);
    g_mutex_clear(&c->lock);
    g_cond_clear(&c->sliced);
    g_free(c);
}

static void slice(gpointer nth, gpointer data) {
    converter *c = data;
    int i = GPOINTER_TO_INT(nth) - 1, width = c->info.width, height = c->info.height;
    int from = height * i / SLICES, to = height * (i + 1) / SLICES;
    size_t bytes = c->stream.p010 ? 2 : 1, luma = (size_t)c->in->info.stride[0], chroma = (size_t)c->in->info.stride[1];
    jl_rows rows = {(uint32_t)width, (uint32_t)from, (uint32_t)to, c->stream.range == GST_VIDEO_COLOR_RANGE_0_255,
                    (uint32_t)(luma / bytes), (uint32_t)(chroma / bytes), (uint32_t)(c->stride / 4), 0};
    // The last row of each may stop at its last sample, short of the stride.
    size_t luma_len = (size_t)(height - 1) * rows.luma_stride + (size_t)width;
    size_t chroma_len = (size_t)((height + 1) / 2 - 1) * rows.chroma_stride + (size_t)(width + 1) / 2 * 2;
    size_t out_len = to > from ? (size_t)(to - from - 1) * rows.out_stride + (size_t)width : 0;
    uint32_t *out = (uint32_t *)(void *)(c->out + (size_t)from * c->stride);
    c->tone(c->tables, c->in->data[0], luma_len, c->in->data[1], chroma_len, out, out_len, &rows);
    g_mutex_lock(&c->lock);
    if (!--c->slices_left) g_cond_signal(&c->sliced);
    g_mutex_unlock(&c->lock);
}

static bool tone_map(converter *c, const GstVideoFrame *in, uint8_t *out, size_t stride) {
    if (!c->tables) return false;
    if (!c->slicers) c->slicers = g_thread_pool_new(slice, c, SLICES, FALSE, NULL);
    c->in = in, c->out = out, c->stride = stride;
    c->slices_left = SLICES;
    for (int i = 1; i <= SLICES; i++) g_thread_pool_push(c->slicers, GINT_TO_POINTER(i), NULL);
    g_mutex_lock(&c->lock);
    while (c->slices_left) g_cond_wait(&c->sliced, &c->lock);
    g_mutex_unlock(&c->lock);
    return true;
}

static bool plain(converter *c, const GstVideoFrame *in, uint8_t *bytes, size_t stride) {
    GstVideoFrame out = {0};
    gst_video_info_set_format(&out.info, GST_VIDEO_FORMAT_BGRA, (guint)c->info.width, (guint)c->info.height);
    // The converter refuses two sides that don't agree on these.
    out.info.fps_n = c->info.fps_n;
    out.info.fps_d = c->info.fps_d;
    out.info.interlace_mode = c->info.interlace_mode;
    // Video is shown as it's coded, its curve taken for the display's, as other players do. Only
    // wider primaries need their light worked out.
    out.info.colorimetry.transfer = GST_VIDEO_TRANSFER_BT709;
    if (!c->plain) {
        bool wide = c->stream.primaries == GST_VIDEO_COLOR_PRIMARIES_BT2020;
        GstStructure *options = gst_structure_new("options",
            GST_VIDEO_CONVERTER_OPT_THREADS, G_TYPE_UINT, (guint)SLICES,
            GST_VIDEO_CONVERTER_OPT_GAMMA_MODE, GST_TYPE_VIDEO_GAMMA_MODE, wide ? GST_VIDEO_GAMMA_MODE_REMAP : GST_VIDEO_GAMMA_MODE_NONE,
            GST_VIDEO_CONVERTER_OPT_PRIMARIES_MODE, GST_TYPE_VIDEO_PRIMARIES_MODE, wide ? GST_VIDEO_PRIMARIES_MODE_FAST : GST_VIDEO_PRIMARIES_MODE_NONE,
            NULL);
        c->plain = gst_video_converter_new(&c->info, &out.info, options);
        if (!c->plain) return false;
    }
    out.info.stride[0] = (gint)stride;
    out.data[0] = bytes;
    gst_video_converter_frame(c->plain, in, &out);
    return true;
}

typedef struct { converter *c; GstVideoFrame *in; bool ok; } conversion;
static void convert(void *data, uint8_t *bytes, size_t stride) {
    conversion *v = data;
    v->ok = v->c->stream.hdr ? tone_map(v->c, v->in, bytes, stride) : plain(v->c, v->in, bytes, stride);
}

void jl_caps_light(GstCaps *caps, jl_light *out) {
    *out = (jl_light){0};
    GstVideoContentLightLevel light;
    if (gst_video_content_light_level_from_caps(&light, caps)) out->max_cll = light.max_content_light_level;
    GstVideoMasteringDisplayInfo display;
    if (gst_video_mastering_display_info_from_caps(&display, caps)) out->mastering_max = display.max_display_mastering_luminance;
}

uint32_t jl_converter_stream(converter *c, GstSample *sample, jl_stream *out) {
    GstCaps *caps = gst_sample_get_caps(sample);
    if (!gst_sample_get_buffer(sample) || !caps) return 0;
    if (caps == c->caps) {
        *out = c->stream;
        return 1;
    }
    forget_stream(c);
    if (!gst_video_info_from_caps(&c->info, caps)) return 0;
    c->caps = gst_caps_ref(caps);
    const GstVideoColorimetry *colour = &c->info.colorimetry;
    *out = (jl_stream){.width = (uint32_t)c->info.width, .height = (uint32_t)c->info.height,
                       .depth = GST_VIDEO_INFO_COMP_DEPTH(&c->info, 0), .p010 = GST_VIDEO_INFO_FORMAT(&c->info) == GST_VIDEO_FORMAT_P010_10LE,
                       .range = colour->range, .matrix = colour->matrix, .transfer = colour->transfer, .primaries = colour->primaries};
    jl_caps_light(caps, &out->light);
    return 2;
}

void jl_converter_settle(converter *c, const jl_stream *stream) {
    c->stream = *stream;
    c->info.colorimetry = (GstVideoColorimetry){stream->range, stream->matrix, stream->transfer, stream->primaries};
}

void jl_converter_tables(converter *c, const void *tables, tone_fn tone) {
    c->tone = tone;
    g_free(c->tables);
    c->tables = g_malloc(TABLES_SIZE);
    memcpy(c->tables, tables, TABLES_SIZE);
}

#ifdef JL_CORE_VIDEO
// GstCoreVideoMeta, from gst-plugins-bad's sys/applemedia/corevideobuffer.h (the same since
// GStreamer 1.6, and not installed): how `vtdec` says which CVPixelBuffer a frame is in.
typedef struct { GstMeta meta; CVBufferRef cvbuf; CVPixelBufferRef pixbuf; } core_video_meta;

static CVPixelBufferRef decoded_in_place(GstBuffer *buffer) {
    // The type exists only once the applemedia plugin has loaded.
    GType api = g_type_from_name("GstCoreVideoMetaAPI");
    core_video_meta *meta = api ? (core_video_meta *)gst_buffer_get_meta(buffer, api) : NULL;
    if (!meta || !meta->cvbuf || CFGetTypeID(meta->cvbuf) != CVPixelBufferGetTypeID()) return NULL;
    return CVPixelBufferGetIOSurface(meta->cvbuf) ? meta->cvbuf : NULL;
}

static pixels blank_from(CVPixelBufferPoolRef *pool, const GstVideoInfo *info, OSType type) {
    if (!*pool) {
        int32_t w = info->width, h = info->height, code = (int32_t)type;
        CFNumberRef width = CFNumberCreate(NULL, kCFNumberSInt32Type, &w), height = CFNumberCreate(NULL, kCFNumberSInt32Type, &h),
                    format = CFNumberCreate(NULL, kCFNumberSInt32Type, &code);
        CFDictionaryRef surface = CFDictionaryCreate(NULL, NULL, NULL, 0, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
        const void *keys[] = {kCVPixelBufferWidthKey, kCVPixelBufferHeightKey, kCVPixelBufferPixelFormatTypeKey,
                              kCVPixelBufferIOSurfacePropertiesKey, kCVPixelBufferMetalCompatibilityKey};
        const void *values[] = {width, height, format, surface, kCFBooleanTrue};
        CFDictionaryRef wanted = CFDictionaryCreate(NULL, keys, values, 5, &kCFTypeDictionaryKeyCallBacks, &kCFTypeDictionaryValueCallBacks);
        CVPixelBufferPoolCreate(NULL, NULL, wanted, pool);
        CFRelease(wanted), CFRelease(surface), CFRelease(format), CFRelease(height), CFRelease(width);
    }
    pixels p = NULL;
    return *pool && !CVPixelBufferPoolCreatePixelBuffer(NULL, *pool, &p) ? p : NULL;
}
static pixels blank(converter *c) { return blank_from(&c->pool, &c->info, kCVPixelFormatType_32BGRA); }

// Has whoever reads the frame, VideoToolbox or the display, take its colours as the caps give them. `vtdec` doesn't tell the decoder
// about them, so it guesses BT.709 and attaches a colour space saying so, which would win.
static void tag(CVPixelBufferRef from, const GstVideoColorimetry *colour) {
    CVBufferRemoveAttachment(from, kCVImageBufferCGColorSpaceKey);
    CFStringRef matrix = CVYCbCrMatrixGetStringForIntegerCodePoint((int)gst_video_color_matrix_to_iso(colour->matrix));
    CFStringRef transfer = CVTransferFunctionGetStringForIntegerCodePoint((int)gst_video_transfer_function_to_iso(colour->transfer));
    CFStringRef primaries = CVColorPrimariesGetStringForIntegerCodePoint((int)gst_video_color_primaries_to_iso(colour->primaries));
    if (matrix) CVBufferSetAttachment(from, kCVImageBufferYCbCrMatrixKey, matrix, kCVAttachmentMode_ShouldPropagate);
    if (transfer) CVBufferSetAttachment(from, kCVImageBufferTransferFunctionKey, transfer, kCVAttachmentMode_ShouldPropagate);
    if (primaries) CVBufferSetAttachment(from, kCVImageBufferColorPrimariesKey, primaries, kCVAttachmentMode_ShouldPropagate);
}

static bool transfer(converter *c, CVPixelBufferRef from, pixels to) {
    if (!c->transfer) {
        if (VTPixelTransferSessionCreate(NULL, &c->transfer)) return false;
        VTSessionSetProperty(c->transfer, kVTPixelTransferPropertyKey_RealTime, kCFBooleanTrue);
        VTSessionSetProperty(c->transfer, kVTPixelTransferPropertyKey_DestinationColorPrimaries, kCVImageBufferColorPrimaries_ITU_R_709_2);
        VTSessionSetProperty(c->transfer, kVTPixelTransferPropertyKey_DestinationTransferFunction,
                             c->stream.hdr ? kCVImageBufferTransferFunction_sRGB : kCVImageBufferTransferFunction_ITU_R_709_2);
    }
    tag(from, &c->info.colorimetry);
    return !VTPixelTransferSessionTransferImage(c->transfer, from, to);
}

static uint8_t *put_be(uint8_t *at, uint32_t v, int bytes) {
    while (bytes--) *at++ = (uint8_t)(v >> (8 * bytes));
    return at;
}

static void attach(CVPixelBufferRef to, CFStringRef key, const uint8_t *bytes, CFIndex len) {
    CFDataRef data = CFDataCreate(NULL, bytes, len);
    CVBufferSetAttachment(to, key, data, kCVAttachmentMode_ShouldPropagate);
    CFRelease(data);
}

// How bright the stream was made to be, laid out as HEVC's SEI messages are: what the display's tone
// mapping starts from.
static void tag_light(CVPixelBufferRef to, GstCaps *caps) {
    uint8_t bytes[24], *at = bytes;
    GstVideoMasteringDisplayInfo display;
    if (gst_video_mastering_display_info_from_caps(&display, caps)) {
        // Green, blue, red.
        for (int i = 1; i <= 3; i++) at = put_be(put_be(at, display.display_primaries[i % 3].x, 2), display.display_primaries[i % 3].y, 2);
        at = put_be(put_be(at, display.white_point.x, 2), display.white_point.y, 2);
        put_be(put_be(at, display.max_display_mastering_luminance, 4), display.min_display_mastering_luminance, 4);
        attach(to, kCVImageBufferMasteringDisplayColorVolumeKey, bytes, 24);
    }
    GstVideoContentLightLevel light;
    if (gst_video_content_light_level_from_caps(&light, caps)) {
        put_be(put_be(bytes, light.max_content_light_level, 2), light.max_frame_average_light_level, 2);
        attach(to, kCVImageBufferContentLightLevelInfoKey, bytes, 4);
    }
}

static bool copy_deep(const GstVideoFrame *in, CVPixelBufferRef to) {
    if (CVPixelBufferGetPlaneCount(to) != 2 || CVPixelBufferLockBaseAddress(to, 0)) return false;
    for (guint plane = 0; plane < 2; plane++) {
        const uint8_t *from = in->data[plane];
        uint8_t *out = CVPixelBufferGetBaseAddressOfPlane(to, plane);
        ptrdiff_t stride = in->info.stride[plane];
        size_t out_stride = CVPixelBufferGetBytesPerRowOfPlane(to, plane);
        // Luma is 2 bytes a pixel, chroma 4 for every two.
        size_t row = (size_t)(plane ? (in->info.width + 1) / 2 * 4 : in->info.width * 2);
        int rows = plane ? (in->info.height + 1) / 2 : in->info.height;
        for (int y = 0; y < rows; y++) memcpy(out + (size_t)y * out_stride, from + y * stride, row);
    }
    CVPixelBufferUnlockBaseAddress(to, 0);
    return true;
}

// The frame as it was decoded, 10-bit HDR, or NULL when it can't be had.
pixels jl_frame_keep(converter *c, GstSample *sample, uint32_t *in_place) {
    GstBuffer *buffer = gst_sample_get_buffer(sample);
    CVPixelBufferRef kept = decoded_in_place(buffer);
    if (kept) {
        CVPixelBufferRetain(kept);
        *in_place = 1;
    } else {
        bool full = c->info.colorimetry.range == GST_VIDEO_COLOR_RANGE_0_255;
        kept = blank_from(&c->deep_pool, &c->info, full ? kCVPixelFormatType_420YpCbCr10BiPlanarFullRange : kCVPixelFormatType_420YpCbCr10BiPlanarVideoRange);
        GstVideoFrame in;
        if (!kept || !gst_video_frame_map(&in, &c->info, buffer, GST_MAP_READ)) {
            CVPixelBufferRelease(kept);
            return NULL;
        }
        bool copied = copy_deep(&in, kept);
        gst_video_frame_unmap(&in);
        if (!copied) {
            CVPixelBufferRelease(kept);
            return NULL;
        }
    }
    tag(kept, &c->info.colorimetry);
    tag_light(kept, c->caps);
    return kept;
}

// A VideoToolbox frame drawn into BGRA without leaving the GPU, or NULL for any other.
pixels jl_frame_on_gpu(converter *c, GstSample *sample) {
    CVPixelBufferRef from = decoded_in_place(gst_sample_get_buffer(sample));
    pixels made = from ? blank(c) : NULL;
    if (!made || transfer(c, from, made)) return made;
    jl_pixels_unref(made);
    return NULL;
}
#else
static pixels blank(converter *c) {
    if (!c->pool) {
        guint size = (guint)c->info.width * (guint)c->info.height * 4;
        c->pool = gst_buffer_pool_new();
        GstStructure *config = gst_buffer_pool_get_config(c->pool);
        gst_buffer_pool_config_set_params(config, NULL, size, 0, 0);
        gst_buffer_pool_set_config(c->pool, config);
        gst_buffer_pool_set_active(c->pool, TRUE);
    }
    pixels p = NULL;
    return gst_buffer_pool_acquire_buffer(c->pool, &p, NULL) == GST_FLOW_OK ? p : NULL;
}
#ifdef _WIN32
// The decoder's own memory, held rather than copied.
pixels jl_frame_keep(converter *c, GstSample *sample, uint32_t *in_place) { return (void)c, (void)in_place, gst_buffer_ref(gst_sample_get_buffer(sample)); }
bool jl_map_kept(GstVideoFrame *out, pixels p, const jl_frame *info) {
    GstVideoInfo as;
    return gst_video_info_set_format(&as, GST_VIDEO_FORMAT_P010_10LE, info->width, info->height) && gst_video_frame_map(out, &as, p, GST_MAP_READ);
}
#else
pixels jl_frame_keep(converter *c, GstSample *sample, uint32_t *in_place) { return (void)c, (void)sample, (void)in_place, NULL; }
#endif
pixels jl_frame_on_gpu(converter *c, GstSample *sample) { return (void)c, (void)sample, NULL; }
#endif

// Mapped with the buffer's own strides: a decoder may lay its rows out wider than the caps say.
pixels jl_frame_on_cpu(converter *c, GstSample *sample) {
    pixels made = blank(c);
    if (!made) return NULL;
    GstVideoFrame in;
    conversion v = {c, &in, false};
    if (gst_video_frame_map(&in, &c->info, gst_sample_get_buffer(sample), GST_MAP_READ)) {
        if (!pixels_with(made, true, (uint32_t)c->info.width, convert, &v)) v.ok = false;
        gst_video_frame_unmap(&in);
    }
    if (v.ok) return made;
    jl_pixels_unref(made);
    return NULL;
}

#ifndef _WIN32
// Only Windows' view needs telling how bright to show each code, and can say what it made of one.
void jl_hdr_curve(uint64_t view, const jl_curve *curve) { (void)view, (void)curve; }
uint32_t jl_check_hdr_light(surface *picture, const jl_curve *curve, uint32_t x, uint32_t y, float *out) {
    return (void)picture, (void)curve, (void)x, (void)y, (void)out, 0;
}
#endif
#if !defined(JL_CORE_VIDEO) && !defined(_WIN32)
// hdr.m and hdr_win.c have the real ones.
uint32_t jl_hdr_screen(uint64_t window, jl_display *out) { return (void)window, (void)out, 0; }
uint64_t jl_hdr_open(uint64_t window, surface *picture) { return (void)window, (void)picture, 0; }
uint32_t jl_hdr_shows(uint64_t view, uint64_t window, surface *picture) { return (void)view, (void)window, (void)picture, 0; }
uint32_t jl_hdr_place(uint64_t view, uint32_t stacked, double x, double y, double width, double height) {
    return (void)view, (void)stacked, (void)x, (void)y, (void)width, (void)height, 0;
}
void jl_hdr_close(uint64_t view) { (void)view; }
#endif
#ifndef JL_CORE_VIDEO
uint32_t jl_check_hdr_frame(surface *picture, jl_hdr_frame *out) {
#ifdef _WIN32
    jl_frame info;
    pixels p = NULL;
    GstVideoFrame f;
    if (!jl_surface_latest(picture, &info, &p)) return 0;
    bool kept = info.flags & JL_KEPT_HDR && jl_map_kept(&f, p, &info);
    if (kept) {
        const uint8_t *chroma = (const uint8_t *)f.data[1] + info.height / 4 * (size_t)f.info.stride[1];
        *out = (jl_hdr_frame){.y = ((const uint16_t *)(const void *)((const uint8_t *)f.data[0] + info.height / 2 * (size_t)f.info.stride[0]))[info.width / 2] >> 6,
                              .cb = ((const uint16_t *)(const void *)chroma)[info.width / 4 * 2] >> 6, .cr = ((const uint16_t *)(const void *)chroma)[info.width / 4 * 2 + 1] >> 6};
        gst_video_frame_unmap(&f);
    }
    jl_pixels_unref(p);
    return kept;
#else
    return (void)picture, (void)out, 0;
#endif
}
#endif
