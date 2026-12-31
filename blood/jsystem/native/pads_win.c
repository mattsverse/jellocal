// Windows controllers, through Windows.Gaming.Input as gilrs reads them, on the listening thread.
// Windows gives their input only to the app in front, and says all is let go in the others.
#include "win.h"
#include <math.h>
#include <roapi.h>
#include <windows.gaming.input.h>
#include <winstring.h>

// The SDK's names for these, in C.
#define INPUT_(name) __x_ABI_CWindows_CGaming_CInput_C##name
typedef INPUT_(IRawGameController) Raw;
typedef INPUT_(IRawGameControllerStatics) RawStatics;
typedef INPUT_(IGamepad) Gamepad;
typedef INPUT_(IGamepadStatics2) GamepadStatics;
typedef enum INPUT_(GameControllerSwitchPosition) Hat;
typedef __FIVectorView_1_Windows__CGaming__CInput__CRawGameController RawList;
typedef __FIEventHandler_1_Windows__CGaming__CInput__CRawGameController Handler;
typedef __FIEventHandler_1_Windows__CGaming__CInput__CRawGameControllerVtbl HandlerVtbl;

// No library has them for C.
static const IID ID_RAW_STATICS = {0xeb8d0792, 0xe95a, 0x4b19, {0xaf, 0xc7, 0x0a, 0x59, 0xf8, 0xbf, 0x75, 0x9e}};
static const IID ID_GAMEPAD_STATICS = {0x42676dc5, 0x0856, 0x47c4, {0x92, 0x13, 0xb3, 0x95, 0x50, 0x4c, 0x3a, 0x3c}};
static const IID ID_HANDLER = {0x00621c22, 0x42e8, 0x529f, {0x92, 0x70, 0x83, 0x6b, 0x32, 0x93, 0x1d, 0x72}};

enum { PADS = 16, MOST = 64 };

// What a controller that Windows doesn't know as a gamepad calls its buttons, from JS_SOUTH on: as in
// SDL's database, which gilrs goes by. The d-pad is its first hat, the left stick its first two axes.
typedef struct { uint16_t vendor, product; uint8_t buttons[JS_BUTTONS - JS_SOUTH]; } layout;
#define SONY {1, 2, 0, 3, 9, 8, 4, 5}
static const layout layouts[] = {
    {0x054c, 0x05c4, SONY}, {0x054c, 0x09cc, SONY}, {0x054c, 0x0ba0, SONY}, // DualShock 4 and its adapter
    {0x054c, 0x0ce6, SONY}, {0x054c, 0x0df2, SONY},                         // DualSense, and Edge
    {0x057e, 0x2009, {0, 1, 2, 3, 9, 8, 4, 5}},                             // Switch Pro
};

typedef struct {
    Raw *raw;
    Gamepad *gamepad;     // NULL when it's read by its layout
    const layout *layout; // NULL with a gamepad
    uint32_t held;        // a bit per button
    js_stick stick;
} pad;

typedef struct { uint32_t held; float x, y; } reading;

static pad pads[PADS];
static int pad_count;
static RawStatics *all;
static GamepadStatics *gamepads;
static HANDLE changed;

static HRESULT STDMETHODCALLTYPE handler_query(Handler *self, REFIID id, void **out) {
    bool known = IsEqualIID(id, &IID_IUnknown) || IsEqualIID(id, &IID_IAgileObject) || IsEqualIID(id, &ID_HANDLER);
    *out = known ? self : NULL;
    return known ? S_OK : E_NOINTERFACE;
}
// It's never freed.
static ULONG STDMETHODCALLTYPE handler_count(Handler *self) { return (void)self, 1; }
static HRESULT STDMETHODCALLTYPE on_change(Handler *self, IInspectable *from, Raw *which) {
    (void)self, (void)from, (void)which;
    SetEvent(changed);
    return S_OK;
}

static void *statics(const wchar_t *class, const IID *id) {
    HSTRING name = NULL;
    void *made = NULL;
    WindowsCreateString(class, (UINT32)wcslen(class), &name);
    if (FAILED(RoGetActivationFactory(name, id, &made))) made = NULL;
    WindowsDeleteString(name);
    return made;
}

void js_open_pads(HANDLE when_changed) {
    static HandlerVtbl calls = {handler_query, handler_count, handler_count, on_change};
    static Handler handler = {&calls};
    changed = when_changed;
    all = statics(RuntimeClass_Windows_Gaming_Input_RawGameController, &ID_RAW_STATICS);
    gamepads = statics(RuntimeClass_Windows_Gaming_Input_Gamepad, &ID_GAMEPAD_STATICS);
    if (!all) return; // not in this edition of Windows
    EventRegistrationToken token;
    all->lpVtbl->add_RawGameControllerAdded(all, &handler, &token);
    all->lpVtbl->add_RawGameControllerRemoved(all, &handler, &token);
}

static uint32_t hat_buttons(Hat hat) {
    // Up, then clockwise.
    static const uint8_t held[] = {
        0, 1 << JS_UP, 1 << JS_UP | 1 << JS_RIGHT, 1 << JS_RIGHT, 1 << JS_DOWN | 1 << JS_RIGHT, 1 << JS_DOWN,
        1 << JS_DOWN | 1 << JS_LEFT, 1 << JS_LEFT, 1 << JS_UP | 1 << JS_LEFT,
    };
    return (size_t)hat < sizeof held ? held[hat] : 0;
}

static bool read_gamepad(Gamepad *gamepad, reading *now) {
    static const struct { uint32_t theirs; int ours; } names[] = {
        {GamepadButtons_DPadUp, JS_UP}, {GamepadButtons_DPadDown, JS_DOWN}, {GamepadButtons_DPadLeft, JS_LEFT},
        {GamepadButtons_DPadRight, JS_RIGHT}, {GamepadButtons_A, JS_SOUTH}, {GamepadButtons_B, JS_EAST},
        {GamepadButtons_X, JS_WEST}, {GamepadButtons_Y, JS_NORTH}, {GamepadButtons_Menu, JS_START_BUTTON},
        {GamepadButtons_View, JS_SELECT}, {GamepadButtons_LeftShoulder, JS_LEFT_BUMPER},
        {GamepadButtons_RightShoulder, JS_RIGHT_BUMPER},
    };
    struct INPUT_(GamepadReading) got;
    if (FAILED(gamepad->lpVtbl->GetCurrentReading(gamepad, &got))) return false;
    *now = (reading){0, (float)got.LeftThumbstickX, (float)got.LeftThumbstickY};
    for (size_t i = 0; i < ARRAYSIZE(names); i++)
        if ((uint32_t)got.Buttons & names[i].theirs) now->held |= 1u << names[i].ours;
    return true;
}

static bool read_raw(const pad *p, reading *now) {
    INT32 buttons = 0, hats = 0, axes = 0;
    boolean down[MOST];
    Hat hat[MOST];
    DOUBLE axis[MOST];
    UINT64 when;
    if (FAILED(p->raw->lpVtbl->get_ButtonCount(p->raw, &buttons)) || FAILED(p->raw->lpVtbl->get_SwitchCount(p->raw, &hats)) ||
        FAILED(p->raw->lpVtbl->get_AxisCount(p->raw, &axes)) || buttons > MOST || hats > MOST || axes > MOST ||
        FAILED(p->raw->lpVtbl->GetCurrentReading(p->raw, (UINT32)buttons, down, (UINT32)hats, hat, (UINT32)axes, axis, &when)))
        return false;
    *now = (reading){.held = hats > 0 ? hat_buttons(hat[0]) : 0};
    for (int i = 0; i < JS_BUTTONS - JS_SOUTH; i++)
        if (p->layout->buttons[i] < buttons && down[p->layout->buttons[i]]) now->held |= 1u << (JS_SOUTH + i);
    // 0 to 1, y growing downwards. Before its first report all is 0, which isn't the stick's corner.
    if (axes >= 2 && when) {
        now->x = (float)(axis[0] * 2 - 1);
        now->y = (float)(1 - axis[1] * 2);
    }
    return true;
}

static bool read_pad(const pad *p, reading *now) { return p->gamepad ? read_gamepad(p->gamepad, now) : read_raw(p, now); }

// The stick, less gilrs' dead zone, with what's left stretched over the whole range.
static void move_stick(pad *p, float x, float y) {
    const float dead = 0.1f;
    float tip = fminf(hypotf(x, y), 1);
    float scale = tip <= dead ? 0 : (tip - dead) / (1 - dead) / tip;
    js_move_stick(&p->stick, x * scale + 0.0f, y * scale + 0.0f); // (+ 0: no negative zero.)
}

static void add_pad(Raw *raw) {
    if (pad_count == PADS) return;
    pad p = {.raw = raw};
    if (!gamepads || FAILED(gamepads->lpVtbl->FromGameController(gamepads, (void *)raw, &p.gamepad))) p.gamepad = NULL;
    if (!p.gamepad) {
        UINT16 vendor = 0, product = 0;
        raw->lpVtbl->get_HardwareVendorId(raw, &vendor);
        raw->lpVtbl->get_HardwareProductId(raw, &product);
        for (size_t i = 0; i < ARRAYSIZE(layouts); i++)
            if (layouts[i].vendor == vendor && layouts[i].product == product) p.layout = &layouts[i];
        if (!p.layout) return; // a wheel, or one nobody has described
    }
    // What's already held isn't pressed now, like the A that launched the app.
    reading now;
    if (read_pad(&p, &now)) p.held = now.held;
    raw->lpVtbl->AddRef(raw);
    pads[pad_count++] = p;
}

static void drop_pad(int i) {
    if (pads[i].gamepad) pads[i].gamepad->lpVtbl->Release(pads[i].gamepad);
    pads[i].raw->lpVtbl->Release(pads[i].raw);
    pads[i] = pads[--pad_count];
    js_push(JS_GONE, 0, 0);
}

void js_find_pads(void) {
    RawList *list = NULL;
    if (!all || FAILED(all->lpVtbl->get_RawGameControllers(all, &list))) return;
    Raw *there[PADS] = {0};
    UINT32 size = 0;
    // One at a time: iterating crashes when Steam started the app (gilrs issue 132).
    list->lpVtbl->get_Size(list, &size);
    for (UINT32 i = 0; i < size && i < PADS; i++)
        if (FAILED(list->lpVtbl->GetAt(list, i, &there[i]))) there[i] = NULL;
    // Backwards: dropping one moves the last into its place.
    for (int i = pad_count - 1; i >= 0; i--) {
        bool still = false;
        for (int j = 0; j < PADS; j++) still |= there[j] == pads[i].raw;
        if (!still) drop_pad(i);
    }
    for (int j = 0; j < PADS; j++) {
        if (!there[j]) continue;
        bool known = false;
        for (int i = 0; i < pad_count; i++) known |= pads[i].raw == there[j];
        if (!known) add_pad(there[j]);
        there[j]->lpVtbl->Release(there[j]);
    }
    list->lpVtbl->Release(list);
}

bool js_read_pads(void) {
    for (int i = 0; i < pad_count; i++) {
        pad *p = &pads[i];
        reading now;
        if (!read_pad(p, &now)) continue;
        uint32_t differs = now.held ^ p->held;
        p->held = now.held;
        // Let go first: a d-pad can go straight from one side to the other.
        for (uint32_t b = 0; b < JS_BUTTONS; b++) if (differs & ~now.held & 1u << b) js_push(JS_RELEASE, b, 0);
        for (uint32_t b = 0; b < JS_BUTTONS; b++) if (differs & now.held & 1u << b) js_push(JS_PRESS, b, 0);
        move_stick(p, now.x, now.y);
    }
    return pad_count > 0;
}
