// What GStreamer and libass give C only as macros, struct fields or varargs. The assertions hold
// native.blood's copies of their constants and layouts to the installed headers.
#include "player.h"
#include <ass/ass.h>
#include <gst/app/gstappsink.h>
#include <gst/gst.h>
#include <stdarg.h>
#include <stdio.h>

typedef struct { uint64_t source; uint32_t type, pad; } message_head;
void jl_message_head(GstMessage *message, message_head *out) {
    *out = (message_head){(uint64_t)(uintptr_t)GST_MESSAGE_SRC(message), GST_MESSAGE_TYPE(message), 0};
}
uint32_t jl_event_type(GstEvent *event) { return GST_EVENT_TYPE(event); }

// libass says which font it picked for every line of text: only what's fatal or an error matters.
__attribute__((format(printf, 2, 0)))
static void message(int level, const char *format, va_list args, void *data) {
    (void)data;
    if (level > 1) return;
    char line[512];
    int len = vsnprintf(line, sizeof line, format, args);
    if (len > 0) fprintf(stderr, "jellocal: libass: %s\n", line);
}
void jl_ass_quieten(ASS_Library *library) { ass_set_message_cb(library, message, NULL); }

#define SAME(name, value) _Static_assert((name) == (value), #name)
SAME(G_TYPE_BOOLEAN, 20);
SAME(G_TYPE_INT, 24);
SAME(G_TYPE_DOUBLE, 60);
SAME(G_TYPE_STRING, 64);
SAME(G_TYPE_OBJECT, 80);
SAME(sizeof(GValue), 24);
SAME(sizeof(GError), 16);
SAME(offsetof(GError, message), 8);
SAME(sizeof(GstAppSinkCallbacks), 7 * sizeof(void *));
SAME(offsetof(GstAppSinkCallbacks, new_preroll), sizeof(void *));
SAME(offsetof(GstAppSinkCallbacks, new_sample), 2 * sizeof(void *));
SAME(GST_STATE_VOID_PENDING, 0);
SAME(GST_STATE_NULL, 1);
SAME(GST_STATE_PAUSED, 3);
SAME(GST_STATE_PLAYING, 4);
SAME(GST_STATE_CHANGE_FAILURE, 0);
SAME(GST_FORMAT_TIME, 3);
SAME(GST_SEEK_FLAG_FLUSH, 1);
SAME(GST_SEEK_FLAG_ACCURATE, 2);
SAME(GST_SEEK_FLAG_KEY_UNIT, 4);
SAME(GST_SEEK_TYPE_NONE, 0);
SAME(GST_SEEK_TYPE_SET, 1);
SAME(GST_MESSAGE_EOS, 1);
SAME(GST_MESSAGE_ERROR, 2);
SAME(GST_MESSAGE_STATE_CHANGED, 64);
SAME(GST_MESSAGE_ASYNC_DONE, 1 << 21);
SAME(GST_RESOURCE_ERROR_SEEK, 11);
SAME(GST_EVENT_FLUSH_STOP, 5127);
SAME(GST_EVENT_CAPS, 12814);
SAME(GST_PAD_PROBE_TYPE_EVENT_DOWNSTREAM, 64);
SAME(GST_PAD_PROBE_TYPE_EVENT_FLUSH, 256);
SAME(GST_PAD_PROBE_OK, 1);
SAME(GST_FLOW_OK, 0);
SAME(GST_FLOW_EOS, -3);
SAME(GST_FLOW_ERROR, -5);
SAME(GST_PAD_SINK, 2);
SAME(GST_RANK_MARGINAL, 64);
SAME(GST_PARSE_FLAG_FATAL_ERRORS, 1);
SAME(GST_ELEMENT_FACTORY_TYPE_DECODER, 1);
SAME(GST_ELEMENT_FACTORY_TYPE_DEMUXER | GST_ELEMENT_FACTORY_TYPE_PARSER, 96);
SAME(GST_ELEMENT_FACTORY_TYPE_MEDIA_VIDEO, 1ull << 49);
SAME(ASS_FONTPROVIDER_AUTODETECT, 1);
SAME(offsetof(ASS_Image, stride), 8);
SAME(offsetof(ASS_Image, bitmap), 16);
SAME(offsetof(ASS_Image, color), 24);
SAME(offsetof(ASS_Image, dst_x), 28);
SAME(offsetof(ASS_Image, dst_y), 32);
SAME(offsetof(ASS_Image, next), 40);
