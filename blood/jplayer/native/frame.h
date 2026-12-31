// A decoded frame turned into the BGRA Blood UI samples, and the one on screen. What each is called with
// is in native.blood.
#pragma once
#include "player.h"
#include <gst/video/video.h>
#include <stdbool.h>

// macOS keeps pixels in CVPixelBuffers, which Blood UI samples in place; elsewhere they're copied up
// from plain memory. JL_SOFTWARE builds the second way on macOS too, to check it.
#if defined(__APPLE__) && !defined(JL_SOFTWARE)
#define JL_CORE_VIDEO 1
#include <CoreVideo/CoreVideo.h>
typedef CVPixelBufferRef pixels;
#else
typedef GstBuffer *pixels;
#endif

void jl_pixels_unref(pixels p);
#ifdef _WIN32
bool jl_map_kept(GstVideoFrame *out, pixels p, const jl_frame *info); // one kept in HDR, to be read
#endif
// Copies the rows, packed, into `out`. 0 when it can't hold them all.
uint32_t jl_pixels_copy(pixels p, const jl_frame *info, uint8_t *out, size_t cap);

// The picture on screen. Shared by a player and the one that replaces it for a seek, so the paused
// picture stays up until the new stream's first frame.
typedef struct surface surface;
surface *jl_surface_new(void);
surface *jl_surface_ref(surface *s);
void jl_surface_unref(surface *s);
void jl_surface_show(surface *s, pixels taken, const jl_frame *info); // takes `taken`; gives it its id
// Calls `watch` with the frame shown now and each one after, on the thread that shows it. One watch at
// a time: NULL ends it, and none is running once that returns.
typedef void (*watch_fn)(void *data, pixels p, const jl_frame *info);
void jl_surface_watch(surface *s, watch_fn watch, void *data);
uint32_t jl_surface_latest(surface *s, jl_frame *info, pixels *retained); // either may be NULL

// How bright a stream was made to be; 0 for what its caps don't say.
typedef struct { uint32_t max_cll, mastering_max; } jl_light; // cd/m2; 0.0001 cd/m2
void jl_caps_light(GstCaps *caps, jl_light *out);

// frames.blood's `Stream`. The colours are GstVideoColorimetry's; `hdr` is its own conclusion,
// and `tabled` whether jl_converter_tables was called.
typedef struct {
    uint32_t width, height, depth, p010;
    uint32_t range, matrix, transfer, primaries;
    jl_light light;
    uint32_t hdr, tabled;
} jl_stream;
// frames.blood's `Rows`.
typedef struct { uint32_t width, from, to, full, luma_stride, chroma_stride, out_stride, pad; } jl_rows;
// Tone-maps rows from..to, of planes that start at row 0, into `out`, which starts at row `from`. Strides
// and lengths are in samples, of 16 bits for P010 and 8 for NV12. A pointer rather than a name to link, so
// a program that never shows a frame needn't have it.
typedef void (*tone_fn)(const void *tables, const void *luma, size_t luma_len, const void *chroma, size_t chroma_len,
                        uint32_t *out, size_t out_len, const jl_rows *rows);

// Used by one streaming thread at a time.
typedef struct converter converter;
converter *jl_converter_new(void);
void jl_converter_free(converter *c);
// What the sample's stream is: 0 when that can't be told, 1 as settled before, 2 for one new since the
// last sample, whose colours are to be settled before a frame of it is converted.
uint32_t jl_converter_stream(converter *c, GstSample *sample, jl_stream *out);
void jl_converter_settle(converter *c, const jl_stream *stream);
void jl_converter_tables(converter *c, const void *tables, tone_fn tone); // for this stream's tone mapping
// Three ways to a picture; NULL where one can't be had.
pixels jl_frame_keep(converter *c, GstSample *sample, uint32_t *in_place);
pixels jl_frame_on_gpu(converter *c, GstSample *sample);
pixels jl_frame_on_cpu(converter *c, GstSample *sample);
