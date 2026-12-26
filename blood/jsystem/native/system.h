// The C side of `jsystem`. Callbacks and threads stay in here: what they hear goes in one queue
// (events.c), which the UI thread empties with js_next.
#pragma once
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

// js_event.kind, and what `code` and `value` then are.
enum {
    JS_APPEARANCE = 1, // value: 1 dark, 0 light
    JS_MEDIA = 2,      // code: a media key
    JS_PRESS = 3,      // code: a button
    JS_RELEASE = 4,    // code: a button
    JS_AXIS = 5,       // code: 0 for x, 1 for y (up is positive); value: -1 to 1
    JS_GONE = 6,       // a controller went away
    // These carry a text, for js_text; `value` is its length in bytes.
    JS_FOLDER = 7,     // the folder picker closed. code: JS_PICKED (text: the path, on Linux
                       // as a file:// URI) and so on
    JS_NOT_OPENED = 8, // nothing could open it. text: the link or folder
};
enum { JS_PICKED = 0, JS_CANCELLED = 1, JS_FAILED = 2 };
enum { JS_PLAY = 0, JS_PAUSE = 1, JS_TOGGLE = 2, JS_NEXT = 3, JS_PREVIOUS = 4 };
// Buttons by where they are: south is an Xbox controller's A, west its X.
enum {
    JS_UP = 0, JS_DOWN = 1, JS_LEFT = 2, JS_RIGHT = 3,
    JS_SOUTH = 4, JS_EAST = 5, JS_WEST = 6, JS_NORTH = 7,
    JS_START_BUTTON = 8, JS_SELECT = 9, JS_LEFT_BUMPER = 10, JS_RIGHT_BUMPER = 11,
    JS_BUTTONS = 12,
};
typedef struct js_event { uint32_t kind, code; double value; } js_event;

// What wakes the UI, called from any thread after each push: jplayer's jl_wake, as the app watches
// one pipe for both. The app's own C sets it, before js_start.
void js_set_wake(void (*wake)(void));

// Everything below is called from the UI thread.
void js_start(void); // starts listening; again does nothing
uint32_t js_next(js_event *out); // the oldest event, 0 when there's none
size_t js_text(uint8_t *out, size_t room); // the text of the event js_next last gave; its length
uint64_t js_now(void); // nanoseconds, on the clock Blood UI's deadlines use
uint32_t js_is_dark(void);
void js_keep_awake(uint32_t on);
// `duration` <= 0 when unknown.
void js_now_playing(const uint8_t *title, size_t title_len, const uint8_t *subtitle, size_t subtitle_len,
                    double duration, double position, double rate, uint32_t playing);
void js_clear_now_playing(void);

// From any thread: queues an event and wakes the UI. For the tests, too.
void js_push(uint32_t kind, uint32_t code, double value);
void js_push_text(uint32_t kind, uint32_t code, const uint8_t *text, size_t len);

// A controller's left stick as last sent. Sends what moved enough to matter: at rest a stick
// trembles hundreds of times a second, and each event wakes the UI.
typedef struct js_stick { float at[2]; } js_stick;
void js_move_stick(js_stick *stick, float x, float y);

// From the UI thread; what comes of them arrives as JS_FOLDER and JS_NOT_OPENED.
// `folder`, where to start, may be empty.
void js_pick_folder(const uint8_t *title, size_t title_len, const uint8_t *folder, size_t folder_len);
void js_open_link(const uint8_t *url, size_t len);
uint32_t js_open_folder(const uint8_t *path, size_t len); // 0 when it isn't a folder
uint32_t js_is_folder(const uint8_t *path, size_t len);

// What the secret stores' calls give. From any thread.
enum { JS_OK = 0, JS_UNSUPPORTED = 1, JS_DENIED = 2, JS_TIMED_OUT = 3, JS_FAULT = 4, JS_MISSING = 5 };

// --- macOS and Windows --------------------------------------------------------------------------

// The Keychain's entry for `service` and `account`; or Credential Manager's named `service`, as Rune
// names it, when it's `account`'s: JS_MISSING when it's another's, whose place storing takes.
uint32_t js_credential_read(const uint8_t *service, size_t service_len, const uint8_t *account, size_t account_len,
                            uint8_t *out, size_t room, uint64_t *len);
uint32_t js_credential_store(const uint8_t *service, size_t service_len, const uint8_t *account, size_t account_len,
                             const uint8_t *secret, size_t secret_len);
uint32_t js_credential_delete(const uint8_t *service, size_t service_len, const uint8_t *account, size_t account_len);

// --- Linux only ---------------------------------------------------------------------------------

// The Secret Service (org.freedesktop.secrets), one step at a time: jsystem's secrets.blood puts
// them together. They wait, but never past the session's time.
typedef struct js_secrets js_secrets; // for one thread at a time

// `limit_ms` for everything together, but for prompts: each has `patience_ms` for its answer. Gives
// NULL when `status` isn't JS_OK.
js_secrets *js_secrets_open(uint32_t limit_ms, uint32_t patience_ms, uint32_t *status);
void js_secrets_close(js_secrets *s);
// What the last step answered: its values a line each, a list's with spaces between.
size_t js_secrets_reply(js_secrets *s, uint8_t *out, size_t room);
// An item is known by the attributes Rune gives it, so the Rust app and this one share theirs.
uint32_t js_secrets_search(js_secrets *s, const uint8_t *service, size_t service_len, const uint8_t *account,
                           size_t account_len);                                    // unlocked, locked
uint32_t js_secrets_unlock(js_secrets *s, const uint8_t *paths, size_t len);       // unlocked, prompt
uint32_t js_secrets_prompt(js_secrets *s, const uint8_t *path, size_t len);        // its result
uint32_t js_secrets_default(js_secrets *s);                                        // collection
uint32_t js_secrets_make_default(js_secrets *s);                                   // collection, prompt
uint32_t js_secrets_modified(js_secrets *s, const uint8_t *item, size_t len);      // seconds
uint32_t js_secrets_read(js_secrets *s, const uint8_t *item, size_t len);          // the secret itself
uint32_t js_secrets_remove(js_secrets *s, const uint8_t *item, size_t len);        // prompt
uint32_t js_secrets_store(js_secrets *s, const uint8_t *collection, size_t collection_len, const uint8_t *service,
                          size_t service_len, const uint8_t *account, size_t account_len, const uint8_t *secret,
                          size_t secret_len);                                      // item, prompt
