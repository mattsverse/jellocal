// HDR at the display's full brightness, on Windows. Blood UI draws 8-bit SDR into a DirectComposition
// target of its own over the window, clear wherever the UI draws nothing. A window may have a second one
// under that: the video goes there, in a swapchain of 16-bit floats where 1.0 is 80 cd/m2 (scRGB), which
// the system shows as bright as the screen can.
//
// What a code of the video's looks like is hdr.blood's `Curve`; the shader here only looks it up. Frames
// are drawn straight from the streaming thread, already on time, so the UI needn't draw for the video to move.
#ifdef _WIN32
#define COBJMACROS
#include <initguid.h>
#include <d3d11.h>
#include <d3dcompiler.h>
#include <dxgi1_6.h>
#include "frame.h"
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>

// Blood UI's own, which wins over this at link time. This is for a program without it, such as our tests.
__attribute__((weak)) float blood_ui_ui_scale(uint64_t host) { return (void)host, 1.0f; }

#define LET_GO(p) do { if (p) IUnknown_Release((IUnknown *)(p)); (p) = NULL; } while (0)

// ---- DirectComposition, whose header is only for C++ ----

typedef struct com { const void *const *methods; } com;
// Method `n` of dcomp.h's interfaces, counted from IUnknown's; overloads are laid out last first.
#define METHOD(o, n, ...) ((HRESULT(STDMETHODCALLTYPE *)(com *, ##__VA_ARGS__))(o)->methods[n])
static HRESULT commit(com *device) { return METHOD(device, 3)(device); }
static HRESULT new_target(com *device, HWND window, BOOL topmost, com **out) { return METHOD(device, 6, HWND, BOOL, com **)(device, window, topmost, out); }
static HRESULT new_visual(com *device, com **out) { return METHOD(device, 7, com **)(device, out); }
static HRESULT set_root(com *target, com *visual) { return METHOD(target, 3, com *)(target, visual); }
static HRESULT set_transform(com *visual, const float m[6]) { return METHOD(visual, 8, const float *)(visual, m); }
static HRESULT set_smooth(com *visual) { return METHOD(visual, 11, int)(visual, 1); }
static HRESULT set_content(com *visual, IDXGISwapChain1 *content) { return METHOD(visual, 15, void *)(visual, content); }
static HRESULT add_over(com *visual, com *child, com *sibling) { return METHOD(visual, 16, com *, BOOL, com *)(visual, child, TRUE, sibling); }
static const GUID COMPOSITION_DEVICE = {0xC37EA93A, 0xE7AA, 0x450D, {0xB1, 0x6F, 0x97, 0x46, 0xCB, 0x04, 0x07, 0xF3}};
STDAPI DCompositionCreateDevice(IDXGIDevice *device, REFIID iid, void **out);

// ---- The window, and its screen ----

static BOOL CALLBACK look_at(HWND window, LPARAM found) {
    wchar_t name[32];
    HWND *windows = (HWND *)found;
    if (!GetClassNameW(window, name, 32) || wcscmp(name, L"BloodUiWindowClass") || GetWindowLongW(window, GWL_EXSTYLE) & WS_EX_TOOLWINDOW) return TRUE;
    windows[windows[0] ? 1 : 0] = window;
    return TRUE;
}

// Blood UI doesn't say which window a handle of its is. With two there's no telling, and so no HDR.
static HWND window_of(uint64_t host) {
    HWND windows[2] = {0};
    if (host) EnumThreadWindows(GetCurrentThreadId(), look_at, (LPARAM)windows);
    return windows[1] ? NULL : windows[0];
}

// How bright SDR's white is on a screen, which its user sets; 80 when it doesn't say.
static float white_of(const wchar_t *screen) {
    DISPLAYCONFIG_PATH_INFO paths[32];
    DISPLAYCONFIG_MODE_INFO modes[96];
    UINT32 n = 32, m = 96;
    if (QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &n, paths, &m, modes, NULL)) return 80;
    for (UINT32 i = 0; i < n; i++) {
        DISPLAYCONFIG_SOURCE_DEVICE_NAME source = {{DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, sizeof source, paths[i].sourceInfo.adapterId, paths[i].sourceInfo.id}, {0}};
        DISPLAYCONFIG_SDR_WHITE_LEVEL white = {{DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, sizeof white, paths[i].targetInfo.adapterId, paths[i].targetInfo.id}, 0};
        if (!DisplayConfigGetDeviceInfo(&source.header) && !wcscmp(source.viewGdiDeviceName, screen) && !DisplayConfigGetDeviceInfo(&white.header))
            return (float)white.SDRWhiteLevel * 80 / 1000;
    }
    return 80;
}

static jl_display read_screen(HMONITOR screen) {
    jl_display found = {0};
    IDXGIFactory1 *factory = NULL;
    IDXGIAdapter1 *adapter = NULL;
    IDXGIOutput *output = NULL;
    if (FAILED(CreateDXGIFactory1(&IID_IDXGIFactory1, (void **)&factory))) return found;
    for (UINT a = 0; !found.white && SUCCEEDED(IDXGIFactory1_EnumAdapters1(factory, a, &adapter)); a++) {
        for (UINT o = 0; !found.white && SUCCEEDED(IDXGIAdapter1_EnumOutputs(adapter, o, &output)); o++) {
            IDXGIOutput6 *six = NULL;
            DXGI_OUTPUT_DESC1 d;
            if (SUCCEEDED(IDXGIOutput_QueryInterface(output, &IID_IDXGIOutput6, (void **)&six)) && SUCCEEDED(IDXGIOutput6_GetDesc1(six, &d)) && d.Monitor == screen)
                found = (jl_display){d.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, d.MaxLuminance, white_of(d.DeviceName)};
            LET_GO(six);
            LET_GO(output);
        }
        LET_GO(adapter);
    }
    LET_GO(factory);
    return found;
}

// 0 without a window of this thread's that something can go under, 1 for a minimized one, else 2 and
// what its screen can do. The app asks every turn: it's looked up again after a second, or on another screen.
uint32_t jl_hdr_screen(uint64_t host, jl_display *out) {
    static HMONITOR known;
    static ULONGLONG at;
    static jl_display found;
    HWND window = window_of(host);
    // Without composition Blood UI's drawing is opaque, and covers whatever is under it.
    if (!window || !(GetWindowLongW(window, GWL_EXSTYLE) & WS_EX_NOREDIRECTIONBITMAP)) return 0;
    if (IsIconic(window)) return 1;
    HMONITOR screen = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
    ULONGLONG now = GetTickCount64();
    if (screen != known || now - at >= 1000) found = read_screen(screen), known = screen, at = now;
    *out = found;
    return 2;
}

// ---- Drawing ----

static const char SHADER[] =
    "Texture2D<float> Y : t0; Texture2D<float2> C : t1; Buffer<float> K : t2; SamplerState S;\n"
    "float4 vs(uint i : SV_VertexID) : SV_Position { return float4(i == 1 ? 3 : -1, i == 2 ? -3 : 1, 0, 1); }\n"
    "float at(float code, uint from) { code = clamp(code, 0, 1023); uint i = min((uint)code, 1022); return lerp(K[from + i], K[from + i + 1], code - i); }\n"
    "float4 ps(float4 p : SV_Position) : SV_Target {\n"
    "  const float codes = 65535.0 / 64;\n" // P010 keeps its 10 bits at the top of 16
    "  float2 size; C.GetDimensions(size.x, size.y);\n"
    "  float y = (Y.Load(int3(p.xy, 0)) * codes - K[2048]) * K[2049];\n"
    // Chroma sits on the left one of its two columns.
    "  float2 c = (C.Sample(S, (p.xy / 2 + float2(0.25, 0)) / size) * codes - 512) * K[2050];\n"
    "  float3 e = float3(y + 1.4746 * c.y, y - 0.16455313 * c.x - 0.57135313 * c.y, y + 1.8814 * c.x);\n"
    "  float3 l = float3(at(e.r, 0), at(e.g, 0), at(e.b, 0)) * at(max(e.r, max(e.g, e.b)), 1024);\n"
    // BT.2020 primaries to scRGB's, which takes the colours outside BT.709 as negative.
    "  return float4(dot(l, float3(1.660491, -0.587641, -0.072850)), dot(l, float3(-0.124550, 1.132900, -0.008349)), dot(l, float3(-0.018151, -0.100579, 1.118730)), 1);\n"
    "}\n";

typedef struct {
    ID3D11Device *device;
    ID3D11DeviceContext *context;
    ID3D11Buffer *curve;
    ID3D11Texture2D *planes[2];
    ID3D11ShaderResourceView *seen[3]; // the planes and the curve
    IDXGISwapChain1 *chain, *black;    // the video, and what's round it
    uint32_t width, height;
} painter;

static IDXGISwapChain1 *new_chain(painter *p, IDXGIFactory2 *factory, uint32_t width, uint32_t height) {
    DXGI_SWAP_CHAIN_DESC1 d = {.Width = width, .Height = height, .Format = DXGI_FORMAT_R16G16B16A16_FLOAT, .SampleDesc.Count = 1, .BufferCount = 2,
                               .BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT, .SwapEffect = DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL, .AlphaMode = DXGI_ALPHA_MODE_IGNORE};
    IDXGISwapChain1 *chain = NULL;
    IDXGISwapChain3 *three = NULL;
    if (FAILED(IDXGIFactory2_CreateSwapChainForComposition(factory, (IUnknown *)p->device, &d, NULL, &chain))) return NULL;
    // What floats mean unless told otherwise; said all the same.
    if (SUCCEEDED(IDXGISwapChain1_QueryInterface(chain, &IID_IDXGISwapChain3, (void **)&three))) IDXGISwapChain3_SetColorSpace1(three, DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709);
    LET_GO(three);
    return chain;
}

static ID3D11Texture2D *next_buffer(IDXGISwapChain1 *chain) {
    ID3D11Texture2D *buffer = NULL;
    return SUCCEEDED(IDXGISwapChain1_GetBuffer(chain, 0, &IID_ID3D11Texture2D, (void **)&buffer)) ? buffer : NULL;
}

static ID3D11RenderTargetView *target_of(painter *p, ID3D11Texture2D *texture) {
    ID3D11RenderTargetView *target = NULL;
    if (texture) ID3D11Device_CreateRenderTargetView(p->device, (ID3D11Resource *)texture, NULL, &target);
    return target;
}

static void painter_free(painter *p) {
    if (p->context) ID3D11DeviceContext_ClearState(p->context);
    for (int i = 0; i < 2; i++) LET_GO(p->planes[i]);
    for (int i = 0; i < 3; i++) LET_GO(p->seen[i]);
    LET_GO(p->curve);
    LET_GO(p->chain);
    LET_GO(p->black);
    // Direct3D lets go of a swapchain for real only at the next flush.
    if (p->context) ID3D11DeviceContext_Flush(p->context);
    LET_GO(p->context);
    LET_GO(p->device);
}

static bool shaders(painter *p) {
    ID3DBlob *code[2] = {0};
    ID3D11VertexShader *vertex = NULL;
    ID3D11PixelShader *pixel = NULL;
    ID3D11SamplerState *smooth = NULL;
    D3D11_SAMPLER_DESC d = {.Filter = D3D11_FILTER_MIN_MAG_MIP_LINEAR, .AddressU = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressV = D3D11_TEXTURE_ADDRESS_CLAMP, .AddressW = D3D11_TEXTURE_ADDRESS_CLAMP};
    bool ok = SUCCEEDED(D3DCompile(SHADER, sizeof SHADER - 1, NULL, NULL, NULL, "vs", "vs_5_0", 0, 0, &code[0], NULL))
        && SUCCEEDED(D3DCompile(SHADER, sizeof SHADER - 1, NULL, NULL, NULL, "ps", "ps_5_0", 0, 0, &code[1], NULL))
        && SUCCEEDED(ID3D11Device_CreateVertexShader(p->device, ID3D10Blob_GetBufferPointer(code[0]), ID3D10Blob_GetBufferSize(code[0]), NULL, &vertex))
        && SUCCEEDED(ID3D11Device_CreatePixelShader(p->device, ID3D10Blob_GetBufferPointer(code[1]), ID3D10Blob_GetBufferSize(code[1]), NULL, &pixel))
        && SUCCEEDED(ID3D11Device_CreateSamplerState(p->device, &d, &smooth));
    if (ok) {
        // The context keeps these, and nothing here ever sets others.
        ID3D11DeviceContext_IASetPrimitiveTopology(p->context, D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        ID3D11DeviceContext_VSSetShader(p->context, vertex, NULL, 0);
        ID3D11DeviceContext_PSSetShader(p->context, pixel, NULL, 0);
        ID3D11DeviceContext_PSSetSamplers(p->context, 0, 1, &smooth);
    }
    LET_GO(code[0]);
    LET_GO(code[1]);
    LET_GO(vertex);
    LET_GO(pixel);
    LET_GO(smooth);
    return ok;
}

static bool new_texture(painter *p, DXGI_FORMAT format, uint32_t width, uint32_t height, UINT bind, ID3D11Texture2D **out) {
    D3D11_TEXTURE2D_DESC d = {.Width = width, .Height = height, .MipLevels = 1, .ArraySize = 1, .Format = format, .SampleDesc.Count = 1,
                              .Usage = bind ? D3D11_USAGE_DEFAULT : D3D11_USAGE_STAGING, .BindFlags = bind, .CPUAccessFlags = bind ? 0 : D3D11_CPU_ACCESS_READ};
    return SUCCEEDED(ID3D11Device_CreateTexture2D(p->device, &d, NULL, out));
}

// The planes' textures, for video of this size.
static bool resize(painter *p, uint32_t width, uint32_t height) {
    if (p->width == width && p->height == height) return true;
    p->width = p->height = 0;
    for (int i = 0; i < 2; i++) {
        LET_GO(p->seen[i]);
        LET_GO(p->planes[i]);
        if (!new_texture(p, i ? DXGI_FORMAT_R16G16_UNORM : DXGI_FORMAT_R16_UNORM, i ? (width + 1) / 2 : width, i ? (height + 1) / 2 : height, D3D11_BIND_SHADER_RESOURCE, &p->planes[i])
            || FAILED(ID3D11Device_CreateShaderResourceView(p->device, (ID3D11Resource *)p->planes[i], NULL, &p->seen[i]))) return false;
    }
    // Resizing wants nothing left of the old buffers, which the GPU may still be letting go of.
    ID3D11DeviceContext_Flush(p->context);
    if (p->chain && FAILED(IDXGISwapChain1_ResizeBuffers(p->chain, 0, width, height, DXGI_FORMAT_UNKNOWN, 0))) return false;
    p->width = width, p->height = height;
    return true;
}

#define FOR_COMPOSITION D3D11_CREATE_DEVICE_BGRA_SUPPORT // whatever the format
// Without a desktop there are no swapchains to be had: `shown` is whether to ask for them.
static bool painter_open(painter *p, uint32_t width, uint32_t height, bool shown) {
    IDXGIDevice *device = NULL;
    IDXGIAdapter *adapter = NULL;
    IDXGIFactory2 *factory = NULL;
    D3D11_BUFFER_DESC d = {.ByteWidth = sizeof(jl_curve), .BindFlags = D3D11_BIND_SHADER_RESOURCE};
    D3D11_SHADER_RESOURCE_VIEW_DESC floats = {.Format = DXGI_FORMAT_R32_FLOAT, .ViewDimension = D3D11_SRV_DIMENSION_BUFFER, .Buffer.NumElements = sizeof(jl_curve) / 4};
    bool ok = (SUCCEEDED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_HARDWARE, NULL, FOR_COMPOSITION, NULL, 0, D3D11_SDK_VERSION, &p->device, NULL, &p->context))
               || SUCCEEDED(D3D11CreateDevice(NULL, D3D_DRIVER_TYPE_WARP, NULL, FOR_COMPOSITION, NULL, 0, D3D11_SDK_VERSION, &p->device, NULL, &p->context)))
        && SUCCEEDED(ID3D11Device_QueryInterface(p->device, &IID_IDXGIDevice, (void **)&device)) && SUCCEEDED(IDXGIDevice_GetAdapter(device, &adapter))
        && SUCCEEDED(IDXGIAdapter_GetParent(adapter, &IID_IDXGIFactory2, (void **)&factory))
        && (!shown || ((p->chain = new_chain(p, factory, width, height)) && (p->black = new_chain(p, factory, 8, 8))))
        && SUCCEEDED(ID3D11Device_CreateBuffer(p->device, &d, NULL, &p->curve))
        && SUCCEEDED(ID3D11Device_CreateShaderResourceView(p->device, (ID3D11Resource *)p->curve, &floats, &p->seen[2]))
        && shaders(p) && resize(p, width, height);
    if (ok && shown) {
        ID3D11Texture2D *buffer = next_buffer(p->black);
        ID3D11RenderTargetView *target = target_of(p, buffer);
        if (target) ID3D11DeviceContext_ClearRenderTargetView(p->context, target, ((float[4]){0, 0, 0, 1}));
        ok = target && SUCCEEDED(IDXGISwapChain1_Present(p->black, 0, 0));
        LET_GO(target);
        LET_GO(buffer);
    }
    LET_GO(factory);
    LET_GO(adapter);
    LET_GO(device);
    return ok;
}

static void painter_curve(painter *p, const jl_curve *curve) {
    ID3D11DeviceContext_UpdateSubresource(p->context, (ID3D11Resource *)p->curve, 0, NULL, curve, 0, 0);
}

static bool paint(painter *p, GstBuffer *buffer, const jl_frame *info, ID3D11Texture2D *on) {
    GstVideoFrame from;
    if (!jl_map_kept(&from, buffer, info)) return false;
    for (int i = 0; i < 2; i++)
        ID3D11DeviceContext_UpdateSubresource(p->context, (ID3D11Resource *)p->planes[i], 0, NULL, from.data[i], (UINT)from.info.stride[i], 0);
    gst_video_frame_unmap(&from);
    ID3D11RenderTargetView *target = target_of(p, on);
    if (!target) return false;
    D3D11_VIEWPORT all = {0, 0, (float)info->width, (float)info->height, 0, 1};
    ID3D11DeviceContext_RSSetViewports(p->context, 1, &all);
    ID3D11DeviceContext_PSSetShaderResources(p->context, 0, 3, p->seen);
    ID3D11DeviceContext_OMSetRenderTargets(p->context, 1, &target, NULL);
    ID3D11DeviceContext_Draw(p->context, 3, 0);
    ID3D11DeviceContext_OMSetRenderTargets(p->context, 0, NULL, NULL);
    LET_GO(target);
    return true;
}

// ---- A view ----

typedef struct {
    jl_object object;
    uint64_t host;
    HWND window;
    surface *surface;
    painter painter; // whoever is watching the surface's, and the UI's thread's while nobody is
    atomic_bool lost; // the GPU was reset, or taken away: a new view is needed
    com *device, *target, *root, *bars, *video;
    float at[6]; // the video's place, as last set
} hdr_view;

static void show(void *data, pixels p, const jl_frame *info) {
    hdr_view *v = data;
    if (!(info->flags & JL_KEPT_HDR) || atomic_load(&v->lost)) return;
    ID3D11Texture2D *next = resize(&v->painter, info->width, info->height) ? next_buffer(v->painter.chain) : NULL;
    bool painted = next && paint(&v->painter, p, info, next);
    LET_GO(next);
    if (!painted || FAILED(IDXGISwapChain1_Present(v->painter.chain, 0, 0))) atomic_store(&v->lost, true);
}

static void teardown(jl_object *object) {
    hdr_view *v = (hdr_view *)object;
    jl_surface_watch(v->surface, NULL, NULL);
    jl_surface_unref(v->surface);
    if (v->target) set_root(v->target, NULL);
    if (v->device) commit(v->device);
    LET_GO(v->video);
    LET_GO(v->bars);
    LET_GO(v->root);
    LET_GO(v->target);
    LET_GO(v->device);
    painter_free(&v->painter);
    free(v);
}

// Lays it all out, to be shown by the first commit.
static bool compose(hdr_view *v) {
    // As big as any window, whose edges cut it off: the bars need no resizing.
    static const float everywhere[6] = {4096, 0, 0, 4096, 0, 0};
    return SUCCEEDED(DCompositionCreateDevice(NULL, &COMPOSITION_DEVICE, (void **)&v->device)) && SUCCEEDED(new_target(v->device, v->window, FALSE, &v->target))
        && SUCCEEDED(new_visual(v->device, &v->root)) && SUCCEEDED(new_visual(v->device, &v->bars)) && SUCCEEDED(new_visual(v->device, &v->video))
        && SUCCEEDED(set_content(v->bars, v->painter.black)) && SUCCEEDED(set_transform(v->bars, everywhere))
        && SUCCEEDED(set_content(v->video, v->painter.chain)) && SUCCEEDED(set_smooth(v->video))
        && SUCCEEDED(add_over(v->root, v->bars, NULL)) && SUCCEEDED(add_over(v->root, v->video, v->bars)) && SUCCEEDED(set_root(v->target, v->root));
}

// A view for `picture`'s frames, which jl_hdr_curve starts and jl_hdr_place shows; 0 when there can't be one.
uint64_t jl_hdr_open(uint64_t host, surface *picture) {
    jl_frame info;
    HWND window = window_of(host);
    hdr_view *v = window && jl_surface_latest(picture, &info, NULL) ? calloc(1, sizeof *v) : NULL;
    if (!v) return 0;
    v->host = host, v->window = window, v->surface = jl_surface_ref(picture);
    if (painter_open(&v->painter, info.width, info.height, true) && compose(v)) return jl_publish(&v->object, JL_HDR_VIEW, teardown);
    teardown(&v->object);
    return 0;
}

// Shows frames by `curve` from now on, the one on screen at once.
void jl_hdr_curve(uint64_t view, const jl_curve *curve) {
    hdr_view *v = jl_get(view, JL_HDR_VIEW);
    if (!v) return;
    jl_surface_watch(v->surface, NULL, NULL);
    painter_curve(&v->painter, curve);
    jl_surface_watch(v->surface, show, v);
    jl_put(&v->object);
}

uint32_t jl_hdr_shows(uint64_t view, uint64_t host, surface *picture) {
    hdr_view *v = jl_get(view, JL_HDR_VIEW);
    if (!v) return 0;
    bool same = v->host == host && v->surface == picture;
    jl_put(&v->object);
    return same;
}

// Moves the video; the first time, puts it all under Blood UI's drawing. 0 when it can't be.
uint32_t jl_hdr_place(uint64_t view, uint32_t stacked, double x, double y, double width, double height) {
    (void)stacked;
    hdr_view *v = jl_get(view, JL_HDR_VIEW);
    if (!v) return 0;
    jl_frame info;
    bool there = !atomic_load(&v->lost) && IsWindow(v->window) && jl_surface_latest(v->surface, &info, NULL);
    if (there && width >= 0 && height >= 0) {
        double scale = blood_ui_ui_scale(v->host) * GetDpiForWindow(v->window) / 96.0;
        // On whole pixels, as Blood UI puts its own: an edge between two would blend with the bars.
        float left = (float)(int)(x * scale + 0.5), top = (float)(int)(y * scale + 0.5);
        float at[6] = {((float)(int)((x + width) * scale + 0.5) - left) / (float)info.width, 0, 0, ((float)(int)((y + height) * scale + 0.5) - top) / (float)info.height, left, top};
        if (memcmp(at, v->at, sizeof at)) {
            there = SUCCEEDED(set_transform(v->video, at)) && SUCCEEDED(commit(v->device));
            memcpy(v->at, at, sizeof at);
        }
    }
    jl_put(&v->object);
    return there;
}

void jl_hdr_close(uint64_t view) { jl_retire(view, JL_HDR_VIEW); }

// ---- For the tests ----

// What the frame on screen comes out as at a pixel, by `curve`: 2 when read back from a swapchain, 1 from a
// plain texture for want of a desktop, 0 when it can't be.
uint32_t jl_check_hdr_light(surface *picture, const jl_curve *curve, uint32_t x, uint32_t y, float *out) {
    painter p = {0};
    jl_frame info;
    pixels frame = NULL;
    ID3D11Texture2D *drawn = NULL, *copy = NULL;
    D3D11_MAPPED_SUBRESOURCE seen = {0};
    if (!jl_surface_latest(picture, &info, &frame)) return 0;
    uint32_t from = !(info.flags & JL_KEPT_HDR) ? 0 : 2;
    if (from && painter_open(&p, info.width, info.height, true)) drawn = next_buffer(p.chain);
    else if (from) {
        painter_free(&p);
        from = painter_open(&p, info.width, info.height, false) && new_texture(&p, DXGI_FORMAT_R16G16B16A16_FLOAT, info.width, info.height, D3D11_BIND_RENDER_TARGET, &drawn);
    }
    if (drawn) painter_curve(&p, curve);
    if (drawn && paint(&p, frame, &info, drawn) && new_texture(&p, DXGI_FORMAT_R16G16B16A16_FLOAT, 1, 1, 0, &copy)) {
        ID3D11DeviceContext_CopySubresourceRegion(p.context, (ID3D11Resource *)copy, 0, 0, 0, 0, (ID3D11Resource *)drawn, 0, (&(D3D11_BOX){x, y, 0, x + 1, y + 1, 1}));
        ID3D11DeviceContext_Map(p.context, (ID3D11Resource *)copy, 0, D3D11_MAP_READ, 0, &seen);
    }
    if (!seen.pData || (p.chain && FAILED(IDXGISwapChain1_Present(p.chain, 0, 0)))) from = 0;
    if (from) for (int i = 0; i < 3; i++) {
        uint16_t half = ((const uint16_t *)seen.pData)[i];
        uint32_t bits = (uint32_t)(half & 0x7fff) << 13;
        float value;
        memcpy(&value, &(uint32_t){bits ? bits + (112u << 23) : 0}, 4);
        out[i] = half & 0x8000 ? -value : value;
    }
    LET_GO(copy);
    LET_GO(drawn);
    painter_free(&p);
    jl_pixels_unref(frame);
    return from;
}
#endif
