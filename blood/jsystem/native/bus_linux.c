// Linux: the desktop over D-Bus (GIO), on one thread with its own main context. The UI thread hands
// it work with `js_on_bus` and never waits for it, but for the first answer about dark mode.
#define _GNU_SOURCE
#include "system.h"
#include "linux.h"
#include <gio/gio.h>
#include <math.h>
#include <string.h>
#include <time.h>

#define SETTINGS "org.freedesktop.portal.Settings"
#define APPEARANCE "org.freedesktop.appearance"
#define SAVER "org.freedesktop.ScreenSaver"
#define PLAYER_PATH "/org/mpris/MediaPlayer2"
#define PLAYER "org.mpris.MediaPlayer2.Player"
#define TIMEOUT_MS 10000

static GMainContext *context;
static GDBusConnection *bus; // the bus thread's; NULL without a session bus
static GMutex bus_lock;
static GCond bus_known;
static bool bus_tried;

uint64_t js_now(void) {
    struct timespec now;
    clock_gettime(CLOCK_MONOTONIC, &now);
    return (uint64_t)now.tv_sec * 1000000000u + (uint64_t)now.tv_nsec;
}

void js_on_bus(GSourceFunc work, gpointer data, GDestroyNotify done) {
    js_start();
    g_main_context_invoke_full(context, G_PRIORITY_DEFAULT, work, data, done);
}

GDBusConnection *js_bus(int64_t ms) {
    js_start();
    gint64 until = g_get_monotonic_time() + ms * G_TIME_SPAN_MILLISECOND;
    g_mutex_lock(&bus_lock);
    while (!bus_tried)
        if (!g_cond_wait_until(&bus_known, &bus_lock, until)) break;
    GDBusConnection *there = bus_tried ? bus : NULL;
    g_mutex_unlock(&bus_lock);
    return there;
}

// --- Appearance ---------------------------------------------------------------------------------

// Dark until something says otherwise.
static GMutex dark_lock;
static GCond dark_known;
static bool dark = true, dark_answered;

static void set_dark(bool now) {
    g_mutex_lock(&dark_lock);
    bool changed = dark != now;
    dark = now;
    dark_answered = true;
    g_cond_broadcast(&dark_known);
    g_mutex_unlock(&dark_lock);
    if (changed) js_push(JS_APPEARANCE, 0, now);
}

static void no_dark_answer(void) {
    g_mutex_lock(&dark_lock);
    dark_answered = true;
    g_cond_broadcast(&dark_known);
    g_mutex_unlock(&dark_lock);
}

// 1 prefers dark. 0, no preference, is GNOME's ordinary light style.
static bool take_scheme(GVariant *value) {
    GVariant *inner = g_variant_ref(value);
    while (g_variant_is_of_type(inner, G_VARIANT_TYPE_VARIANT)) { // Read wraps it twice
        GVariant *next = g_variant_get_variant(inner);
        g_variant_unref(inner);
        inner = next;
    }
    bool good = g_variant_is_of_type(inner, G_VARIANT_TYPE_UINT32);
    if (good) set_dark(g_variant_get_uint32(inner) == 1);
    g_variant_unref(inner);
    return good;
}

static void on_scheme(GObject *source, GAsyncResult *result, gpointer unused) {
    (void)unused;
    GVariant *answer = g_dbus_connection_call_finish(G_DBUS_CONNECTION(source), result, NULL);
    GVariant *value = answer ? g_variant_get_child_value(answer, 0) : NULL;
    if (!value || !take_scheme(value)) no_dark_answer();
    if (value) g_variant_unref(value);
    if (answer) g_variant_unref(answer);
}

static void on_setting(GDBusConnection *from, const char *sender, const char *path, const char *interface,
                       const char *signal, GVariant *args, gpointer unused) {
    (void)from, (void)sender, (void)path, (void)interface, (void)signal, (void)unused;
    if (!g_variant_is_of_type(args, G_VARIANT_TYPE("(ssv)"))) return;
    const char *key;
    GVariant *value;
    g_variant_get(args, "(&s&sv)", NULL, &key, &value);
    if (strcmp(key, "color-scheme") == 0) take_scheme(value);
    g_variant_unref(value);
}

uint32_t js_is_dark(void) {
    js_start();
    // The portal usually answers at once: a little patience saves a first frame in the wrong colours.
    static bool waited;
    gint64 until = g_get_monotonic_time() + 100 * G_TIME_SPAN_MILLISECOND;
    g_mutex_lock(&dark_lock);
    while (!waited && !dark_answered)
        if (!g_cond_wait_until(&dark_known, &dark_lock, until)) break;
    waited = true;
    bool now = dark;
    g_mutex_unlock(&dark_lock);
    return now;
}

// --- Keeping the display awake --------------------------------------------------------------------

// The ways to ask, in turn: the screen saver at its usual path and its old one, then the portal.
enum { SAVER_NEW, SAVER_OLD, BY_PORTAL, WAYS };
static const char *const saver_paths[] = {"/org/freedesktop/ScreenSaver", "/ScreenSaver"};
static struct {
    bool wanted, asking, held;
    int way;         // being tried, or that worked. WAYS: none did, until next time
    uint32_t cookie; // the screen saver's
    char *request;   // the portal's
} awake;

static void settle_awake(void);

static void on_awake(GObject *source, GAsyncResult *result, gpointer unused) {
    (void)unused;
    GVariant *answer = g_dbus_connection_call_finish(G_DBUS_CONNECTION(source), result, NULL);
    awake.asking = false;
    if (answer) {
        awake.held = true;
        if (awake.way == BY_PORTAL) g_variant_get(answer, "(o)", &awake.request);
        else g_variant_get(answer, "(u)", &awake.cookie);
        g_variant_unref(answer);
    } else {
        awake.way++;
    }
    settle_awake();
}

// One step from how it is towards what's wanted.
static void settle_awake(void) {
    if (!bus || awake.asking) return;
    if (!awake.wanted) {
        if (awake.held && awake.way == BY_PORTAL)
            g_dbus_connection_call(bus, PORTAL, awake.request, "org.freedesktop.portal.Request", "Close", NULL, NULL,
                                   G_DBUS_CALL_FLAGS_NONE, TIMEOUT_MS, NULL, NULL, NULL);
        else if (awake.held)
            g_dbus_connection_call(bus, SAVER, saver_paths[awake.way], SAVER, "UnInhibit",
                                   g_variant_new("(u)", awake.cookie), NULL, G_DBUS_CALL_FLAGS_NONE, TIMEOUT_MS, NULL,
                                   NULL, NULL);
        g_clear_pointer(&awake.request, g_free);
        awake.held = false;
        awake.way = SAVER_NEW;
        return;
    }
    if (awake.held || awake.way == WAYS) return;
    awake.asking = true;
    if (awake.way == BY_PORTAL) {
        GVariantBuilder options;
        g_variant_builder_init(&options, G_VARIANT_TYPE_VARDICT);
        g_variant_builder_add(&options, "{sv}", "reason", g_variant_new_string("Playing"));
        g_dbus_connection_call(bus, PORTAL, PORTAL_PATH, "org.freedesktop.portal.Inhibit", "Inhibit",
                               g_variant_new("(sua{sv})", "", 4u | 8u, &options), // suspending and idling
                               G_VARIANT_TYPE("(o)"), G_DBUS_CALL_FLAGS_NONE, TIMEOUT_MS, NULL, on_awake, NULL);
    } else {
        g_dbus_connection_call(bus, SAVER, saver_paths[awake.way], SAVER, "Inhibit",
                               g_variant_new("(ss)", "Jellocal", "Playing"), G_VARIANT_TYPE("(u)"),
                               G_DBUS_CALL_FLAGS_NONE, TIMEOUT_MS, NULL, on_awake, NULL);
    }
}

static gboolean want_awake(gpointer on) {
    awake.wanted = on != NULL;
    settle_awake();
    return G_SOURCE_REMOVE;
}

void js_keep_awake(uint32_t on) { js_on_bus(want_awake, on ? &awake : NULL, NULL); }

// --- Now playing and media keys (MPRIS) -----------------------------------------------------------

static const char interfaces[] =
    "<node>"
    "<interface name='org.mpris.MediaPlayer2'>"
    "<method name='Raise'/><method name='Quit'/>"
    "<property name='CanQuit' type='b' access='read'/>"
    "<property name='CanRaise' type='b' access='read'/>"
    "<property name='HasTrackList' type='b' access='read'/>"
    "<property name='Identity' type='s' access='read'/>"
    "<property name='DesktopEntry' type='s' access='read'/>"
    "<property name='SupportedUriSchemes' type='as' access='read'/>"
    "<property name='SupportedMimeTypes' type='as' access='read'/>"
    "</interface>"
    "<interface name='" PLAYER "'>"
    "<method name='Next'/><method name='Previous'/><method name='Pause'/><method name='PlayPause'/>"
    "<method name='Stop'/><method name='Play'/>"
    "<method name='Seek'><arg direction='in' name='Offset' type='x'/></method>"
    "<method name='SetPosition'><arg direction='in' name='TrackId' type='o'/>"
    "<arg direction='in' name='Position' type='x'/></method>"
    "<method name='OpenUri'><arg direction='in' name='Uri' type='s'/></method>"
    "<signal name='Seeked'><arg name='Position' type='x'/></signal>"
    "<property name='PlaybackStatus' type='s' access='read'/>"
    "<property name='Rate' type='d' access='read'/>"
    "<property name='MinimumRate' type='d' access='read'/>"
    "<property name='MaximumRate' type='d' access='read'/>"
    "<property name='Metadata' type='a{sv}' access='read'/>"
    "<property name='Volume' type='d' access='read'/>"
    "<property name='Position' type='x' access='read'/>"
    "<property name='CanGoNext' type='b' access='read'/>"
    "<property name='CanGoPrevious' type='b' access='read'/>"
    "<property name='CanPlay' type='b' access='read'/>"
    "<property name='CanPause' type='b' access='read'/>"
    "<property name='CanSeek' type='b' access='read'/>"
    "<property name='CanControl' type='b' access='read'/>"
    "</interface></node>";

typedef struct {
    char *title, *subtitle;
    double duration, position, rate;
    bool playing;
    uint64_t at; // when `position` was so
    uint32_t track;
} track;

// The bus thread's. No title: nothing is playing.
static track now;
static guint bus_name;

static void free_track(gpointer data) {
    track *t = data;
    g_free(t->title);
    g_free(t->subtitle);
    g_free(t);
}

static double position_of(const track *t) {
    double at = t->position + (t->playing ? (double)(js_now() - t->at) / 1e9 * t->rate : 0);
    return t->duration > 0 ? fmin(at, t->duration) : at;
}

static gint64 micros(double seconds) { return (gint64)(fmax(seconds, 0) * 1e6); }

static GVariant *metadata(void) {
    GVariantBuilder map;
    g_variant_builder_init(&map, G_VARIANT_TYPE_VARDICT);
    if (now.title) {
        g_autofree char *id = g_strdup_printf("/com/matteogassend/jellocal/track/%u", now.track);
        g_variant_builder_add(&map, "{sv}", "mpris:trackid", g_variant_new_object_path(id));
        g_variant_builder_add(&map, "{sv}", "xesam:title", g_variant_new_string(now.title));
        if (*now.subtitle) {
            const char *artists[] = {now.subtitle, NULL};
            g_variant_builder_add(&map, "{sv}", "xesam:artist", g_variant_new_strv(artists, -1));
        }
        if (now.duration > 0)
            g_variant_builder_add(&map, "{sv}", "mpris:length", g_variant_new_int64(micros(now.duration)));
    }
    return g_variant_builder_end(&map);
}

static GVariant *get_property(GDBusConnection *from, const char *sender, const char *path, const char *interface,
                              const char *name, GError **error, gpointer unused) {
    (void)from, (void)sender, (void)path, (void)interface, (void)error, (void)unused;
    static const char *const yes[] = {"CanGoNext", "CanGoPrevious", "CanPlay", "CanPause", "CanControl", NULL};
    if (g_strv_contains(yes, name)) return g_variant_new_boolean(TRUE);
    if (strcmp(name, "Identity") == 0) return g_variant_new_string("Jellocal");
    if (strcmp(name, "DesktopEntry") == 0) return g_variant_new_string("com.matteogassend.jellocal");
    if (g_str_has_prefix(name, "Supported")) return g_variant_new_strv(NULL, 0);
    if (strcmp(name, "PlaybackStatus") == 0)
        return g_variant_new_string(!now.title ? "Stopped" : now.playing ? "Playing" : "Paused");
    if (strcmp(name, "Metadata") == 0) return metadata();
    if (strcmp(name, "Position") == 0) return g_variant_new_int64(now.title ? micros(position_of(&now)) : 0);
    // The rate can't be set from here, so the range is what it is.
    if (g_str_has_suffix(name, "Rate")) return g_variant_new_double(now.title ? now.rate : 1);
    if (strcmp(name, "Volume") == 0) return g_variant_new_double(1);
    return g_variant_new_boolean(FALSE); // CanQuit, CanRaise, HasTrackList, CanSeek
}

static void on_method(GDBusConnection *from, const char *sender, const char *path, const char *interface,
                      const char *name, GVariant *args, GDBusMethodInvocation *call, gpointer unused) {
    (void)from, (void)sender, (void)path, (void)interface, (void)args, (void)unused;
    static const struct { const char *name; uint32_t key; } keys[] = {
        {"Play", JS_PLAY}, {"Pause", JS_PAUSE}, {"PlayPause", JS_TOGGLE}, {"Next", JS_NEXT},
        {"Previous", JS_PREVIOUS}, {"Stop", JS_PAUSE},
    };
    for (size_t i = 0; i < G_N_ELEMENTS(keys); i++)
        if (now.title && strcmp(name, keys[i].name) == 0) js_push(JS_MEDIA, keys[i].key, 0);
    // The rest are for what the properties say it can't do, and then do nothing.
    g_dbus_method_invocation_return_value(call, NULL);
}

static void changed(const char *const *names) {
    GVariantBuilder map;
    g_variant_builder_init(&map, G_VARIANT_TYPE_VARDICT);
    for (; *names; names++)
        g_variant_builder_add(&map, "{sv}", *names, get_property(NULL, NULL, NULL, NULL, *names, NULL, NULL));
    g_dbus_connection_emit_signal(bus, NULL, PLAYER_PATH, "org.freedesktop.DBus.Properties", "PropertiesChanged",
                                  g_variant_new("(sa{sv}as)", PLAYER, &map, NULL), NULL);
}

static const char *const about_playing[] = {"PlaybackStatus", "Metadata", "Rate", "MinimumRate", "MaximumRate", NULL};

static gboolean set_track(gpointer data) {
    track *next = data;
    if (!bus) return G_SOURCE_REMOVE;
    bool same = now.title && strcmp(now.title, next->title) == 0 && strcmp(now.subtitle, next->subtitle) == 0;
    // Position isn't among the properties that announce themselves: only a jump is told.
    bool jumped = same && fabs(position_of(next) - position_of(&now)) > 1;
    bool differs = !same || now.playing != next->playing || now.rate != next->rate || now.duration != next->duration;
    next->track = now.track + !same;
    track old = now;
    now = *next;
    *next = old; // for free_track
    if (!bus_name)
        bus_name = g_bus_own_name_on_connection(bus, "org.mpris.MediaPlayer2.jellocal", G_BUS_NAME_OWNER_FLAGS_NONE,
                                                NULL, NULL, NULL, NULL);
    if (differs) changed(about_playing);
    if (jumped)
        g_dbus_connection_emit_signal(bus, NULL, PLAYER_PATH, PLAYER, "Seeked",
                                      g_variant_new("(x)", micros(position_of(&now))), NULL);
    return G_SOURCE_REMOVE;
}

static gboolean clear_track(gpointer unused) {
    (void)unused;
    if (!now.title) return G_SOURCE_REMOVE;
    g_clear_pointer(&now.title, g_free);
    g_clear_pointer(&now.subtitle, g_free);
    changed(about_playing);
    // Off the desktop's list of players until there's something to play again.
    g_bus_unown_name(bus_name);
    bus_name = 0;
    return G_SOURCE_REMOVE;
}

void js_now_playing(const uint8_t *title, size_t title_len, const uint8_t *subtitle, size_t subtitle_len,
                    double duration, double position, double rate, uint32_t playing) {
    track *t = g_new0(track, 1);
    *t = (track){
        .title = g_utf8_make_valid((const char *)title, (gssize)title_len),
        .subtitle = g_utf8_make_valid((const char *)subtitle, (gssize)subtitle_len),
        .duration = duration, .position = position, .rate = rate, .playing = playing, .at = js_now(),
    };
    js_on_bus(set_track, t, free_track);
}

void js_clear_now_playing(void) { js_on_bus(clear_track, NULL, NULL); }

// --- The thread -----------------------------------------------------------------------------------

static gpointer run(gpointer unused) {
    (void)unused;
    g_main_context_push_thread_default(context);
    bus = g_bus_get_sync(G_BUS_TYPE_SESSION, NULL, NULL);
    if (bus) g_dbus_connection_set_exit_on_close(bus, FALSE);
    g_mutex_lock(&bus_lock);
    bus_tried = true;
    g_cond_broadcast(&bus_known);
    g_mutex_unlock(&bus_lock);
    if (bus) {
        js_follow_portal(bus);
        // Follow it before asking, so a change in between isn't missed.
        g_dbus_connection_signal_subscribe(bus, PORTAL, SETTINGS, "SettingChanged", PORTAL_PATH, APPEARANCE,
                                           G_DBUS_SIGNAL_FLAGS_NONE, on_setting, NULL, NULL);
        g_dbus_connection_call(bus, PORTAL, PORTAL_PATH, SETTINGS, "Read",
                               g_variant_new("(ss)", APPEARANCE, "color-scheme"), G_VARIANT_TYPE("(v)"),
                               G_DBUS_CALL_FLAGS_NONE, TIMEOUT_MS, NULL, on_scheme, NULL);
        static const GDBusInterfaceVTable vtable = {.method_call = on_method, .get_property = get_property};
        GDBusNodeInfo *node = g_dbus_node_info_new_for_xml(interfaces, NULL);
        for (GDBusInterfaceInfo **each = node->interfaces; *each; each++)
            g_dbus_connection_register_object(bus, PLAYER_PATH, *each, &vtable, NULL, NULL, NULL);
        g_dbus_node_info_unref(node);
    } else {
        no_dark_answer();
    }
    GMainLoop *loop = g_main_loop_new(context, FALSE);
    g_main_loop_run(loop);
    return NULL;
}

void js_start(void) {
    static gsize started;
    if (!g_once_init_enter(&started)) return;
    context = g_main_context_new();
    g_thread_unref(g_thread_new("jellocal-bus", run, NULL));
    js_start_pads();
    g_once_init_leave(&started, 1);
}
