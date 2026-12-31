// Linux: the Secret Service (GNOME Keyring, KWallet, KeePassXC) over D-Bus, a call at a time. These
// wait for their answers on the caller's thread.
#define _GNU_SOURCE
#include "system.h"
#include "linux.h"
#include <string.h>

#define SECRETS "org.freedesktop.secrets"
#define SECRETS_PATH "/org/freedesktop/secrets"
#define SERVICE "org.freedesktop.Secret.Service"
#define ITEM "org.freedesktop.Secret.Item"
#define PROMPT "org.freedesktop.Secret.Prompt"
#define SCHEMA "dev.rune.Credential"
// One call's share of the session's time: a service that takes longer is stuck.
#define CALL_MS 5000

struct js_secrets {
    GDBusConnection *bus;
    char *path;       // the service's name for this session
    gint64 deadline;  // for everything but prompts
    uint32_t patience_ms;
    GString *reply;
};

static uint32_t status_of(const GError *error) {
    if (g_error_matches(error, G_IO_ERROR, G_IO_ERROR_TIMED_OUT)) return JS_TIMED_OUT;
    g_autofree char *name = g_dbus_error_get_remote_error(error);
    if (!name) return JS_FAULT;
    static const char *const absent[] = {"org.freedesktop.DBus.Error.ServiceUnknown",
                                         "org.freedesktop.DBus.Error.NameHasNoOwner", NULL};
    static const char *const missing[] = {
        "org.freedesktop.Secret.Error.NoSuchObject", "org.freedesktop.DBus.Error.UnknownObject",
        "org.freedesktop.DBus.Error.UnknownInterface",
        "org.freedesktop.DBus.Error.UnknownMethod", // GNOME Keyring's, for an item just deleted
        NULL};
    static const char *const late[] = {"org.freedesktop.DBus.Error.NoReply", "org.freedesktop.DBus.Error.Timeout",
                                       "org.freedesktop.DBus.Error.TimedOut", NULL};
    if (g_strv_contains(absent, name) || g_str_has_prefix(name, "org.freedesktop.DBus.Error.Spawn."))
        return JS_UNSUPPORTED;
    if (g_strv_contains(missing, name)) return JS_MISSING;
    if (g_strv_contains(late, name)) return JS_TIMED_OUT;
    if (strcmp(name, "org.freedesktop.Secret.Error.IsLocked") == 0) return JS_DENIED;
    return JS_FAULT;
}

static void clear_reply(js_secrets *s) {
    explicit_bzero(s->reply->str, s->reply->len);
    g_string_truncate(s->reply, 0);
}

static void put(GString *out, GVariant *value) {
    if (g_variant_is_of_type(value, G_VARIANT_TYPE_UINT64)) {
        g_string_append_printf(out, "%" G_GUINT64_FORMAT, g_variant_get_uint64(value));
    } else if (g_variant_is_of_type(value, G_VARIANT_TYPE_OBJECT_PATH)) {
        g_string_append(out, g_variant_get_string(value, NULL));
    } else if (g_variant_is_container(value)) {
        char between = g_variant_is_of_type(value, G_VARIANT_TYPE_TUPLE) ? '\n' : ' ';
        for (gsize i = 0; i < g_variant_n_children(value); i++) {
            if (i) g_string_append_c(out, between);
            g_autoptr(GVariant) child = g_variant_get_child_value(value, i);
            put(out, child);
        }
    }
}

// The answer, which must be of type `wants`, or NULL and why in `status`. Takes `args`.
static GVariant *call(js_secrets *s, const char *path, const char *interface, const char *method, GVariant *args,
                      const char *wants, uint32_t *status) {
    gint64 left = (s->deadline - g_get_monotonic_time()) / G_TIME_SPAN_MILLISECOND;
    if (left <= 0 || !g_variant_is_object_path(path)) {
        if (args) g_variant_unref(g_variant_ref_sink(args));
        *status = left <= 0 ? JS_TIMED_OUT : JS_FAULT;
        return NULL;
    }
    g_autoptr(GError) error = NULL;
    GVariant *answer = g_dbus_connection_call_sync(s->bus, SECRETS, path, interface, method, args,
                                                   G_VARIANT_TYPE(wants), G_DBUS_CALL_FLAGS_NONE,
                                                   (int)MIN(left, CALL_MS), NULL, &error);
    *status = answer ? JS_OK : status_of(error);
    return answer;
}

// `call`, with the answer in the session's reply.
static uint32_t step(js_secrets *s, const char *path, const char *interface, const char *method, GVariant *args,
                     const char *wants) {
    clear_reply(s);
    uint32_t status;
    g_autoptr(GVariant) answer = call(s, path, interface, method, args, wants, &status);
    if (answer) put(s->reply, answer);
    return status;
}

static char *text(const uint8_t *bytes, size_t len) { return g_strndup((const char *)bytes, len); }

js_secrets *js_secrets_open(uint32_t limit_ms, uint32_t patience_ms, uint32_t *status) {
    GDBusConnection *bus = js_bus(limit_ms);
    *status = JS_UNSUPPORTED;
    if (!bus) return NULL;
    js_secrets *s = g_new0(js_secrets, 1);
    s->bus = bus;
    s->deadline = g_get_monotonic_time() + (gint64)limit_ms * G_TIME_SPAN_MILLISECOND;
    s->patience_ms = patience_ms;
    s->reply = g_string_new(NULL);
    // `plain`: secrets cross the user's own bus as they are, as Rune's and most of libsecret's do.
    g_autoptr(GVariant) answer = call(s, SECRETS_PATH, SERVICE, "OpenSession",
                                      g_variant_new("(sv)", "plain", g_variant_new_string("")), "(vo)", status);
    if (answer) {
        g_variant_get(answer, "(vo)", NULL, &s->path);
        return s;
    }
    if (*status == JS_MISSING) *status = JS_UNSUPPORTED; // something else has the name
    js_secrets_close(s);
    return NULL;
}

void js_secrets_close(js_secrets *s) {
    if (s->path)
        g_dbus_connection_call(s->bus, SECRETS, s->path, "org.freedesktop.Secret.Session", "Close", NULL, NULL,
                               G_DBUS_CALL_FLAGS_NONE, CALL_MS, NULL, NULL, NULL);
    clear_reply(s);
    g_string_free(s->reply, TRUE);
    g_free(s->path);
    g_free(s);
}

size_t js_secrets_reply(js_secrets *s, uint8_t *out, size_t room) {
    if (s->reply->len && s->reply->len <= room) memcpy(out, s->reply->str, s->reply->len);
    return s->reply->len;
}

static GVariant *attributes(const uint8_t *service, size_t service_len, const uint8_t *account, size_t account_len) {
    g_autofree char *service_text = text(service, service_len), *account_text = text(account, account_len);
    GVariantBuilder map;
    g_variant_builder_init(&map, G_VARIANT_TYPE("a{ss}"));
    g_variant_builder_add(&map, "{ss}", "xdg:schema", SCHEMA);
    g_variant_builder_add(&map, "{ss}", "service", service_text);
    g_variant_builder_add(&map, "{ss}", "account", account_text);
    return g_variant_builder_end(&map);
}

uint32_t js_secrets_search(js_secrets *s, const uint8_t *service, size_t service_len, const uint8_t *account,
                           size_t account_len) {
    return step(s, SECRETS_PATH, SERVICE, "SearchItems",
                g_variant_new("(@a{ss})", attributes(service, service_len, account, account_len)), "(aoao)");
}

uint32_t js_secrets_unlock(js_secrets *s, const uint8_t *paths, size_t len) {
    g_autofree char *joined = text(paths, len);
    g_auto(GStrv) each = g_strsplit(joined, " ", -1);
    for (char **path = each; *path; path++)
        if (!g_variant_is_object_path(*path)) return JS_FAULT;
    return step(s, SECRETS_PATH, SERVICE, "Unlock",
                g_variant_new("(@ao)", g_variant_new_objv((const char *const *)each, -1)), "(aoo)");
}

typedef struct { bool done, dismissed; GVariant *result; } answer;

static void on_completed(GDBusConnection *from, const char *sender, const char *path, const char *interface,
                         const char *signal, GVariant *args, gpointer data) {
    (void)from, (void)sender, (void)path, (void)interface, (void)signal;
    answer *a = data;
    if (a->done) return;
    a->done = a->dismissed = true;
    if (!g_variant_is_of_type(args, G_VARIANT_TYPE("(bv)"))) return;
    gboolean dismissed;
    g_variant_get(args, "(bv)", &dismissed, &a->result);
    a->dismissed = dismissed;
}

static gboolean on_late(gpointer late) {
    *(bool *)late = true;
    return G_SOURCE_REMOVE;
}

uint32_t js_secrets_prompt(js_secrets *s, const uint8_t *path_bytes, size_t len) {
    g_autofree char *path = text(path_bytes, len);
    if (!g_variant_is_object_path(path)) return JS_FAULT;
    gint64 began = g_get_monotonic_time();
    answer a = {0};
    bool late = false;
    // A context of its own, so only this prompt's answer is waited for, whichever thread this is.
    GMainContext *own = g_main_context_new();
    g_main_context_push_thread_default(own);
    guint heard = g_dbus_connection_signal_subscribe(s->bus, SECRETS, PROMPT, "Completed", path, NULL,
                                                     G_DBUS_SIGNAL_FLAGS_NONE, on_completed, &a, NULL);
    uint32_t status = step(s, path, PROMPT, "Prompt", g_variant_new("(s)", ""), "()");
    if (status == JS_OK) {
        GSource *timer = g_timeout_source_new(s->patience_ms);
        g_source_set_callback(timer, on_late, &late, NULL);
        g_source_attach(timer, own);
        while (!a.done && !late) g_main_context_iteration(own, TRUE);
        g_source_destroy(timer);
        g_source_unref(timer);
        if (a.done) {
            status = a.dismissed ? JS_DENIED : JS_OK;
            if (!a.dismissed) put(s->reply, a.result);
        } else {
            // Left on the screen: Prompt.Dismiss crashes GNOME Keyring 46, and answering it late still
            // unlocks for the next call.
            status = JS_TIMED_OUT;
        }
    }
    g_dbus_connection_signal_unsubscribe(s->bus, heard);
    g_main_context_pop_thread_default(own);
    g_main_context_unref(own);
    if (a.result) g_variant_unref(a.result);
    s->deadline += g_get_monotonic_time() - began;
    return status;
}

uint32_t js_secrets_default(js_secrets *s) {
    return step(s, SECRETS_PATH, SERVICE, "ReadAlias", g_variant_new("(s)", "default"), "(o)");
}

uint32_t js_secrets_make_default(js_secrets *s) {
    GVariantBuilder properties;
    g_variant_builder_init(&properties, G_VARIANT_TYPE_VARDICT);
    g_variant_builder_add(&properties, "{sv}", "org.freedesktop.Secret.Collection.Label",
                          g_variant_new_string("Login"));
    return step(s, SECRETS_PATH, SERVICE, "CreateCollection", g_variant_new("(a{sv}s)", &properties, "default"),
                "(oo)");
}

uint32_t js_secrets_modified(js_secrets *s, const uint8_t *item, size_t len) {
    g_autofree char *path = text(item, len);
    return step(s, path, "org.freedesktop.DBus.Properties", "Get", g_variant_new("(ss)", ITEM, "Modified"), "(v)");
}

uint32_t js_secrets_read(js_secrets *s, const uint8_t *item, size_t len) {
    g_autofree char *path = text(item, len);
    clear_reply(s);
    uint32_t status;
    g_autoptr(GVariant) answer = call(s, path, ITEM, "GetSecret", g_variant_new("(o)", s->path), "((oayays))", &status);
    if (!answer) return status;
    g_autoptr(GVariant) secret = g_variant_get_child_value(answer, 0);
    g_autoptr(GVariant) value = g_variant_get_child_value(secret, 2);
    gsize size;
    const char *bytes = g_variant_get_fixed_array(value, &size, 1);
    // At its full size at once: growing would leave copies behind.
    g_string_free(s->reply, TRUE);
    s->reply = g_string_sized_new(size);
    g_string_append_len(s->reply, bytes, (gssize)size);
    return JS_OK;
}

uint32_t js_secrets_remove(js_secrets *s, const uint8_t *item, size_t len) {
    g_autofree char *path = text(item, len);
    return step(s, path, ITEM, "Delete", NULL, "(o)");
}

uint32_t js_secrets_store(js_secrets *s, const uint8_t *collection, size_t collection_len, const uint8_t *service,
                          size_t service_len, const uint8_t *account, size_t account_len, const uint8_t *secret,
                          size_t secret_len) {
    g_autofree char *path = text(collection, collection_len);
    // Rune's label, as a keyring manager shows it.
    g_autofree char *label =
        g_strdup_printf("%.*s @ %.*s", (int)account_len, (const char *)account, (int)service_len, (const char *)service);
    GVariantBuilder properties;
    g_variant_builder_init(&properties, G_VARIANT_TYPE_VARDICT);
    g_variant_builder_add(&properties, "{sv}", ITEM ".Label", g_variant_new_string(label));
    g_variant_builder_add(&properties, "{sv}", ITEM ".Attributes",
                          attributes(service, service_len, account, account_len));
    GVariant *value = g_variant_new("(o@ay@ays)", s->path, g_variant_new_fixed_array(G_VARIANT_TYPE_BYTE, NULL, 0, 1),
                                    g_variant_new_fixed_array(G_VARIANT_TYPE_BYTE, secret, secret_len, 1),
                                    "application/octet-stream");
    // TRUE: an item with the same attributes in this collection is replaced.
    return step(s, path, "org.freedesktop.Secret.Collection", "CreateItem",
                g_variant_new("(a{sv}@(oayays)b)", &properties, value, TRUE), "(oo)");
}
