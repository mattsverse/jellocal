// Between the Linux files.
#pragma once
#include <gio/gio.h>

#define PORTAL "org.freedesktop.portal.Desktop"
#define PORTAL_PATH "/org/freedesktop/portal/desktop"

void js_start_pads(void);
// Runs `work` on the bus thread, where GIO's callbacks then arrive.
void js_on_bus(GSourceFunc work, gpointer data, GDestroyNotify done);
// The session bus, from any thread, waiting `ms` at most for it. NULL when there's none.
GDBusConnection *js_bus(int64_t ms);
// Has the portal's answers heard. On the bus thread, once it has a bus.
void js_follow_portal(GDBusConnection *bus);
