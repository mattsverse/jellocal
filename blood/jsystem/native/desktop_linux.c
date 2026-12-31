// Linux: the folder picker, and opening links and folders, through the desktop portal. Everything
// but js_open_folder's look at the folder happens on the bus thread.
#define _GNU_SOURCE
#include "system.h"
#include "linux.h"
#include <fcntl.h>
#include <gio/gunixfdlist.h>
#include <string.h>
#include <unistd.h>

#define REQUEST "org.freedesktop.portal.Request"
#define OPENER "org.freedesktop.portal.OpenURI"
// The portal answers at once, but may have to be started first.
#define CALL_MS 25000

// One dialog or opening the portal was asked for.
typedef struct {
    char *title;  // the picker's. NULL: this opens `target`
    char *target; // the folder to start in or open, or the link
    int folder;   // the one to open; -1 for a link
} request;

static GHashTable *waiting; // the requests, by the path their Response comes from

static void free_request(gpointer data) {
    request *r = data;
    if (r->folder >= 0) close(r->folder);
    g_free(r->title);
    g_free(r->target);
    g_free(r);
}

static void not_opened(const char *target) {
    js_push_text(JS_NOT_OPENED, 0, (const uint8_t *)target, strlen(target));
}

static void on_exit_of(GPid pid, int status, gpointer target) {
    g_spawn_close_pid(pid);
    if (!g_spawn_check_wait_status(status, NULL)) not_opened(target);
}

// Without the portal: xdg-open, given the target as an argument of its own. It starts with "http" or
// "/", so it can't be taken for an option.
static void xdg_open(const char *target) {
    char *argv[] = {"xdg-open", (char *)target, NULL};
    GPid pid;
    GSpawnFlags flags = G_SPAWN_SEARCH_PATH | G_SPAWN_DO_NOT_REAP_CHILD | G_SPAWN_STDOUT_TO_DEV_NULL |
                        G_SPAWN_STDERR_TO_DEV_NULL;
    if (!g_spawn_async(NULL, argv, NULL, flags, NULL, NULL, &pid, NULL)) {
        not_opened(target);
        return;
    }
    GSource *exit = g_child_watch_source_new(pid);
    g_source_set_callback(exit, G_SOURCE_FUNC(on_exit_of), g_strdup(target), g_free);
    g_source_attach(exit, g_main_context_get_thread_default());
    g_source_unref(exit);
}

static void portal_failed(const request *r) {
    if (r->title) js_push(JS_FOLDER, JS_FAILED, 0);
    else xdg_open(r->target);
}

// Takes the request waiting for `path`, for the caller to free. NULL when it's been dealt with.
static request *take(const char *path) {
    gpointer key = NULL, r = NULL;
    if (g_hash_table_steal_extended(waiting, path, &key, &r)) g_free(key);
    return r;
}

static void on_sent(GObject *source, GAsyncResult *result, gpointer data) {
    g_autofree char *path = data;
    GVariant *answer =
        g_dbus_connection_call_with_unix_fd_list_finish(G_DBUS_CONNECTION(source), NULL, result, NULL);
    if (answer) {
        g_variant_unref(answer);
        return;
    }
    request *r = take(path);
    if (!r) return;
    portal_failed(r);
    free_request(r);
}

static void on_response(GDBusConnection *from, const char *sender, const char *path, const char *interface,
                        const char *signal, GVariant *args, gpointer unused) {
    (void)from, (void)sender, (void)interface, (void)signal, (void)unused;
    request *r = take(path);
    if (!r) return;
    // 0 is done and 1 cancelled. 2 is "ended some other way", which is what the GTK portal says when a
    // dialog is closed with Escape: the person's doing too, so nothing else is tried.
    uint32_t code = JS_FAILED;
    GVariant *results = NULL;
    if (g_variant_is_of_type(args, G_VARIANT_TYPE("(ua{sv})"))) g_variant_get(args, "(u@a{sv})", &code, &results);
    if (r->title && code == 0) {
        g_autofree const char **uris = NULL;
        bool any = g_variant_lookup(results, "uris", "^a&s", &uris) && uris[0];
        const char *uri = any ? uris[0] : "";
        js_push_text(JS_FOLDER, any ? JS_PICKED : JS_FAILED, (const uint8_t *)uri, strlen(uri));
    } else if (r->title) {
        js_push(JS_FOLDER, JS_CANCELLED, 0);
    }
    if (results) g_variant_unref(results);
    free_request(r);
}

// The portal went away, and its dialogs with it: no Response is coming.
static void on_owner(GDBusConnection *from, const char *sender, const char *path, const char *interface,
                     const char *signal, GVariant *args, gpointer unused) {
    (void)from, (void)sender, (void)path, (void)interface, (void)signal, (void)unused;
    const char *owner = "";
    if (g_variant_is_of_type(args, G_VARIANT_TYPE("(sss)"))) g_variant_get(args, "(&s&s&s)", NULL, NULL, &owner);
    if (*owner) return;
    GHashTableIter each;
    gpointer r;
    g_hash_table_iter_init(&each, waiting);
    while (g_hash_table_iter_next(&each, NULL, &r)) {
        portal_failed(r);
        g_hash_table_iter_remove(&each);
    }
}

void js_follow_portal(GDBusConnection *bus) {
    waiting = g_hash_table_new_full(g_str_hash, g_str_equal, g_free, free_request);
    // Once for all of them, before any is asked for, so no Response can be missed.
    g_dbus_connection_signal_subscribe(bus, PORTAL, REQUEST, "Response", NULL, NULL, G_DBUS_SIGNAL_FLAGS_NONE,
                                       on_response, NULL, NULL);
    g_dbus_connection_signal_subscribe(bus, "org.freedesktop.DBus", "org.freedesktop.DBus", "NameOwnerChanged",
                                       "/org/freedesktop/DBus", PORTAL, G_DBUS_SIGNAL_FLAGS_NONE, on_owner, NULL,
                                       NULL);
}

static gboolean send_request(gpointer data) {
    request *r = data;
    GDBusConnection *bus = js_bus(0);
    if (!bus) {
        portal_failed(r);
        free_request(r);
        return G_SOURCE_REMOVE;
    }
    // The path a Response comes from is made of our name on the bus and a token we choose.
    static uint32_t count;
    g_autofree char *token = g_strdup_printf("jellocal%u", ++count);
    g_autofree char *us = g_strdelimit(g_strdup(g_dbus_connection_get_unique_name(bus) + 1), ".", '_');
    char *path = g_strdup_printf(PORTAL_PATH "/request/%s/%s", us, token);
    g_hash_table_insert(waiting, g_strdup(path), r);

    GVariantBuilder options;
    g_variant_builder_init(&options, G_VARIANT_TYPE_VARDICT);
    g_variant_builder_add(&options, "{sv}", "handle_token", g_variant_new_string(token));
    const char *interface = OPENER, *method = "OpenURI";
    GVariant *args;
    g_autoptr(GUnixFDList) fds = NULL;
    if (r->title) {
        interface = "org.freedesktop.portal.FileChooser";
        method = "OpenFile";
        g_variant_builder_add(&options, "{sv}", "directory", g_variant_new_boolean(TRUE));
        if (*r->target)
            g_variant_builder_add(&options, "{sv}", "current_folder", g_variant_new_bytestring(r->target));
        args = g_variant_new("(ssa{sv})", "", r->title, &options);
    } else if (r->folder >= 0) {
        method = "OpenFile"; // OpenDirectory would show it selected in its parent
        fds = g_unix_fd_list_new_from_array(&r->folder, 1); // which closes it
        r->folder = -1;
        args = g_variant_new("(sha{sv})", "", 0, &options);
    } else {
        args = g_variant_new("(ssa{sv})", "", r->target, &options);
    }
    g_dbus_connection_call_with_unix_fd_list(bus, PORTAL, PORTAL_PATH, interface, method, args, G_VARIANT_TYPE("(o)"),
                                             G_DBUS_CALL_FLAGS_NONE, CALL_MS, fds, NULL, on_sent, path);
    return G_SOURCE_REMOVE;
}

static void ask(char *title, const uint8_t *target, size_t len, int folder) {
    request *r = g_new(request, 1);
    *r = (request){.title = title, .target = g_strndup((const char *)target, len), .folder = folder};
    js_on_bus(send_request, r, NULL);
}

void js_pick_folder(const uint8_t *title, size_t title_len, const uint8_t *folder, size_t folder_len) {
    ask(g_strndup((const char *)title, title_len), folder, folder_len, -1);
}

void js_open_link(const uint8_t *url, size_t len) { ask(NULL, url, len, -1); }

static int open_dir(const uint8_t *path, size_t len) {
    g_autofree char *name = g_strndup((const char *)path, len);
    return open(name, O_RDONLY | O_DIRECTORY | O_CLOEXEC | O_NONBLOCK);
}

uint32_t js_open_folder(const uint8_t *path, size_t len) {
    int folder = open_dir(path, len);
    if (folder < 0) return 0;
    ask(NULL, path, len, folder);
    return 1;
}

uint32_t js_is_folder(const uint8_t *path, size_t len) {
    int folder = open_dir(path, len);
    if (folder >= 0) close(folder);
    return folder >= 0;
}
