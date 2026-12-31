// Windows: the registry for light and dark, the display, and the system's media controls.
#include "win.h"
#include <math.h>
#include <roapi.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <systemmediatransportcontrolsinterop.h>
#include <windows.media.h>
#include <winstring.h>

uint64_t js_now(void) {
    LARGE_INTEGER ticks, each;
    QueryPerformanceCounter(&ticks);
    QueryPerformanceFrequency(&each);
    uint64_t t = (uint64_t)ticks.QuadPart, f = (uint64_t)each.QuadPart;
    return t / f * 1000000000u + t % f * 1000000000u / f;
}

wchar_t *js_wide(const uint8_t *text, size_t len) {
    if (len > INT_MAX) return NULL;
    // Asked for nothing, the call below fails.
    int units = len ? MultiByteToWideChar(CP_UTF8, MB_ERR_INVALID_CHARS, (const char *)text, (int)len, NULL, 0) : 0;
    if (len && !units) return NULL;
    wchar_t *wide = malloc(((size_t)units + 1) * sizeof *wide);
    if (!wide) return NULL;
    if (units) MultiByteToWideChar(CP_UTF8, 0, (const char *)text, (int)len, wide, units);
    wide[units] = 0;
    return wide;
}

// --- Appearance ---------------------------------------------------------------------------------

#define THEME L"Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize"

static atomic_bool dark;

static bool read_dark(void) {
    DWORD light = 1, size = sizeof light;
    // Unset is light.
    RegGetValueW(HKEY_CURRENT_USER, THEME, L"AppsUseLightTheme", RRF_RT_REG_DWORD, NULL, &light, &size);
    return light == 0;
}

static bool watch_theme(HKEY key, HANDLE changed) {
    return key && RegNotifyChangeKeyValue(key, FALSE, REG_NOTIFY_CHANGE_LAST_SET, changed, TRUE) == ERROR_SUCCESS;
}

// Hears the theme change, and the controllers, which can only be asked how they are: 125 times a second,
// as gilrs does, but only while there are any.
static DWORD WINAPI listen(void *unused) {
    (void)unused;
    RoInitialize(RO_INIT_MULTITHREADED);
    HANDLE changes[2] = {CreateEventW(NULL, FALSE, FALSE, NULL), CreateEventW(NULL, FALSE, FALSE, NULL)};
    if (!changes[0] || !changes[1]) return 1;
    HKEY key = NULL;
    RegOpenKeyExW(HKEY_CURRENT_USER, THEME, 0, KEY_NOTIFY, &key);
    watch_theme(key, changes[0]);
    js_open_pads(changes[1]);
    // It may have changed since js_start looked, before it was watched.
    SetEvent(changes[0]);
    SetEvent(changes[1]);
    bool any = false;
    for (;;) {
        DWORD what = WaitForMultipleObjects(2, changes, FALSE, any ? 8 : INFINITE);
        if (what == WAIT_FAILED) return 1;
        if (what == WAIT_OBJECT_0) {
            // Once each time: ask again before looking, so no change is missed.
            watch_theme(key, changes[0]);
            bool now = read_dark();
            if (atomic_exchange(&dark, now) != now) js_push(JS_APPEARANCE, 0, now);
        }
        if (what == WAIT_OBJECT_0 + 1) js_find_pads();
        any = js_read_pads();
    }
}

void js_start(void) {
    static bool started;
    if (started) return;
    started = true;
    atomic_store(&dark, read_dark());
    HANDLE thread = CreateThread(NULL, 0, listen, NULL, 0, NULL);
    if (thread) CloseHandle(thread);
}

uint32_t js_is_dark(void) {
    js_start();
    return atomic_load(&dark);
}

// --- Keeping the display awake --------------------------------------------------------------------

// It's kept for the thread that asks: always the UI's.
void js_keep_awake(uint32_t on) {
    SetThreadExecutionState(on ? ES_CONTINUOUS | ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED : ES_CONTINUOUS);
}

// --- Now playing and media keys -------------------------------------------------------------------

// The SDK's names for these, in C.
#define MEDIA(name) __x_ABI_CWindows_CMedia_C##name
typedef MEDIA(ISystemMediaTransportControls) Controls;
typedef MEDIA(ISystemMediaTransportControls2) Controls2;
typedef MEDIA(ISystemMediaTransportControlsDisplayUpdater) Updater;
typedef MEDIA(ISystemMediaTransportControlsTimelineProperties) Timeline;
typedef MEDIA(ISystemMediaTransportControlsButtonPressedEventArgs) Pressed;
typedef MEDIA(IVideoDisplayProperties) Video;
typedef __FITypedEventHandler_2_Windows__CMedia__CSystemMediaTransportControls_Windows__CMedia__CSystemMediaTransportControlsButtonPressedEventArgs Handler;
typedef __FITypedEventHandler_2_Windows__CMedia__CSystemMediaTransportControls_Windows__CMedia__CSystemMediaTransportControlsButtonPressedEventArgsVtbl HandlerVtbl;

// No library has them for C.
static const IID ID_CONTROLS = {0x99fa3ff4, 0x1742, 0x42a6, {0x90, 0x2e, 0x08, 0x7d, 0x41, 0xf9, 0x65, 0xec}};
static const IID ID_CONTROLS2 = {0xea98d2f6, 0x7f3c, 0x4af2, {0xa5, 0x86, 0x72, 0x88, 0x98, 0x08, 0xef, 0xb1}};
static const IID ID_TIMELINE = {0x5125316a, 0xc3a2, 0x475b, {0x85, 0x07, 0x93, 0x53, 0x4d, 0xc8, 0x8f, 0x15}};
static const IID ID_INTEROP = {0xddb0472d, 0xc911, 0x4a1f, {0x86, 0xd9, 0xdc, 0x3d, 0x71, 0xa9, 0x5f, 0x5a}};
static const IID ID_HANDLER = {0x0557e996, 0x7b23, 0x5bae, {0xaa, 0x81, 0xea, 0x0d, 0x67, 0x11, 0x43, 0xa4}};

static HRESULT STDMETHODCALLTYPE handler_query(Handler *self, REFIID id, void **out) {
    bool known = IsEqualIID(id, &IID_IUnknown) || IsEqualIID(id, &IID_IAgileObject) || IsEqualIID(id, &ID_HANDLER);
    *out = known ? self : NULL;
    return known ? S_OK : E_NOINTERFACE;
}
// It's never freed.
static ULONG STDMETHODCALLTYPE handler_count(Handler *self) { return (void)self, 1; }

// On a thread of the system's.
static HRESULT STDMETHODCALLTYPE on_button(Handler *self, Controls *from, Pressed *args) {
    (void)self, (void)from;
    enum MEDIA(SystemMediaTransportControlsButton) button;
    if (FAILED(args->lpVtbl->get_Button(args, &button))) return S_OK;
    // The Play/Pause key comes as whichever of the two would change something.
    switch (button) {
        case SystemMediaTransportControlsButton_Play: js_push(JS_MEDIA, JS_PLAY, 0); break;
        case SystemMediaTransportControlsButton_Pause: js_push(JS_MEDIA, JS_PAUSE, 0); break;
        case SystemMediaTransportControlsButton_Next: js_push(JS_MEDIA, JS_NEXT, 0); break;
        case SystemMediaTransportControlsButton_Previous: js_push(JS_MEDIA, JS_PREVIOUS, 0); break;
        default: break;
    }
    return S_OK;
}

static HSTRING hstring(const wchar_t *text) {
    HSTRING made = NULL;
    WindowsCreateString(text, (UINT32)wcslen(text), &made);
    return made;
}

static Controls *controls; // NULL until something plays, or where there are none
static Controls2 *controls2;
static Updater *updater;
static Timeline *timeline;
static bool showing;

static bool make_controls(void) {
    // Lets this work whatever the calling thread has set up, and for good: the controls stay.
    CO_MTA_USAGE_COOKIE cookie;
    CoIncrementMTAUsage(&cookie);
    // They belong to a window. One of our own, never shown, outlives any the app opens and closes; the
    // UI thread's loop looks after its messages with the rest.
    HWND window = CreateWindowExW(0, L"STATIC", L"Jellocal", WS_OVERLAPPED, 0, 0, 0, 0, NULL, NULL,
                                  GetModuleHandleW(NULL), NULL);
    if (!window) return false;
    ISystemMediaTransportControlsInterop *interop = NULL;
    IInspectable *made = NULL;
    HSTRING name = hstring(RuntimeClass_Windows_Media_SystemMediaTransportControls);
    HSTRING line = hstring(RuntimeClass_Windows_Media_SystemMediaTransportControlsTimelineProperties);
    static HandlerVtbl calls = {handler_query, handler_count, handler_count, on_button};
    static Handler handler = {&calls};
    EventRegistrationToken token;
    bool ok = SUCCEEDED(RoGetActivationFactory(name, &ID_INTEROP, (void **)&interop)) &&
              SUCCEEDED(interop->lpVtbl->GetForWindow(interop, window, &ID_CONTROLS, (void **)&controls)) &&
              SUCCEEDED(controls->lpVtbl->QueryInterface(controls, &ID_CONTROLS2, (void **)&controls2)) &&
              SUCCEEDED(controls->lpVtbl->get_DisplayUpdater(controls, &updater)) &&
              SUCCEEDED(RoActivateInstance(line, &made)) &&
              SUCCEEDED(made->lpVtbl->QueryInterface(made, &ID_TIMELINE, (void **)&timeline)) &&
              SUCCEEDED(controls->lpVtbl->add_ButtonPressed(controls, &handler, &token));
    if (ok) {
        controls->lpVtbl->put_IsPlayEnabled(controls, TRUE);
        controls->lpVtbl->put_IsPauseEnabled(controls, TRUE);
        controls->lpVtbl->put_IsNextEnabled(controls, TRUE);
        controls->lpVtbl->put_IsPreviousEnabled(controls, TRUE);
    }
    if (made) made->lpVtbl->Release(made);
    if (interop) interop->lpVtbl->Release(interop);
    WindowsDeleteString(line);
    WindowsDeleteString(name);
    return ok;
}

static HSTRING text(const uint8_t *bytes, size_t len) {
    wchar_t *wide = js_wide(bytes, len);
    HSTRING made = wide ? hstring(wide) : NULL; // NULL is the empty one
    free(wide);
    return made;
}

// In the 100 ns the system counts in.
static __x_ABI_CWindows_CFoundation_CTimeSpan span(double seconds) {
    return (__x_ABI_CWindows_CFoundation_CTimeSpan){.Duration = isfinite(seconds) && seconds > 0 ? (INT64)(fmin(seconds, 1e9) * 1e7) : 0};
}

void js_now_playing(const uint8_t *title, size_t title_len, const uint8_t *subtitle, size_t subtitle_len,
                    double duration, double position, double rate, uint32_t playing) {
    static bool tried, ready;
    if (!tried) ready = make_controls();
    tried = true;
    if (!ready) return;
    controls->lpVtbl->put_IsEnabled(controls, TRUE);
    controls->lpVtbl->put_PlaybackStatus(controls, playing ? MediaPlaybackStatus_Playing : MediaPlaybackStatus_Paused);
    controls2->lpVtbl->put_PlaybackRate(controls2, rate);
    updater->lpVtbl->put_Type(updater, MediaPlaybackType_Video);
    Video *video = NULL;
    if (SUCCEEDED(updater->lpVtbl->get_VideoProperties(updater, &video))) {
        HSTRING name = text(title, title_len), under = text(subtitle, subtitle_len);
        video->lpVtbl->put_Title(video, name);
        video->lpVtbl->put_Subtitle(video, under);
        WindowsDeleteString(under);
        WindowsDeleteString(name);
        video->lpVtbl->Release(video);
    }
    updater->lpVtbl->Update(updater);
    // All zero when the length isn't known, which shows none.
    __x_ABI_CWindows_CFoundation_CTimeSpan end = span(duration), at = span(position);
    if (at.Duration > end.Duration) at = end;
    timeline->lpVtbl->put_StartTime(timeline, span(0));
    timeline->lpVtbl->put_MinSeekTime(timeline, span(0));
    timeline->lpVtbl->put_EndTime(timeline, end);
    timeline->lpVtbl->put_MaxSeekTime(timeline, end);
    timeline->lpVtbl->put_Position(timeline, at);
    controls2->lpVtbl->UpdateTimelineProperties(controls2, timeline);
    showing = true;
}

void js_clear_now_playing(void) {
    if (!showing) return;
    showing = false;
    updater->lpVtbl->ClearAll(updater);
    updater->lpVtbl->Update(updater);
    controls->lpVtbl->put_PlaybackStatus(controls, MediaPlaybackStatus_Closed);
    controls->lpVtbl->put_IsEnabled(controls, FALSE);
}
