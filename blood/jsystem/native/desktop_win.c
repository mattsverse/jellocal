// Windows: the folder picker, and opening links and folders, each on a thread of its own: the picker
// waits for its answer, and what opens a link can take its time.
#include "win.h"
#include <shellapi.h>
#include <shlobj.h>
#include <stdlib.h>
#include <string.h>

typedef struct {
    wchar_t *title;  // the picker's. NULL: this opens `target`
    wchar_t *target; // the folder to start in or open, or the link
    HWND owner;      // the window the picker is over
    size_t len;
    uint8_t text[];  // `target` as it came, to say it wasn't opened
} request;

static void push_path(const wchar_t *path) {
    // A name that isn't UTF-16 has no UTF-8 either.
    int size = WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, path, -1, NULL, 0, NULL, NULL);
    char *text = size > 1 ? malloc((size_t)size) : NULL;
    if (text && WideCharToMultiByte(CP_UTF8, WC_ERR_INVALID_CHARS, path, -1, text, size, NULL, NULL))
        js_push_text(JS_FOLDER, JS_PICKED, (const uint8_t *)text, (size_t)size - 1);
    else
        js_push(JS_FOLDER, JS_FAILED, 0);
    free(text);
}

static void pick(const request *r) {
    IFileOpenDialog *dialog = NULL;
    IShellItem *from = NULL, *picked = NULL;
    wchar_t *path = NULL;
    DWORD options = 0;
    HRESULT got = CoCreateInstance(&CLSID_FileOpenDialog, NULL, CLSCTX_INPROC_SERVER, &IID_IFileOpenDialog, (void **)&dialog);
    if (SUCCEEDED(got)) got = dialog->lpVtbl->GetOptions(dialog, &options);
    if (SUCCEEDED(got))
        got = dialog->lpVtbl->SetOptions(dialog, options | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM | FOS_NOCHANGEDIR | FOS_DONTADDTORECENT);
    if (SUCCEEDED(got)) {
        dialog->lpVtbl->SetTitle(dialog, r->title);
        if (*r->target && SUCCEEDED(SHCreateItemFromParsingName(r->target, NULL, &IID_IShellItem, (void **)&from)))
            dialog->lpVtbl->SetFolder(dialog, from);
        got = dialog->lpVtbl->Show(dialog, r->owner);
    }
    if (got == HRESULT_FROM_WIN32(ERROR_CANCELLED)) {
        js_push(JS_FOLDER, JS_CANCELLED, 0);
    } else {
        if (SUCCEEDED(got)) got = dialog->lpVtbl->GetResult(dialog, &picked);
        if (SUCCEEDED(got)) got = picked->lpVtbl->GetDisplayName(picked, SIGDN_FILESYSPATH, &path);
        if (SUCCEEDED(got)) push_path(path);
        else js_push(JS_FOLDER, JS_FAILED, 0);
    }
    CoTaskMemFree(path);
    if (picked) picked->lpVtbl->Release(picked);
    if (from) from->lpVtbl->Release(from);
    if (dialog) dialog->lpVtbl->Release(dialog);
}

static DWORD WINAPI run(void *data) {
    request *r = data;
    HRESULT com = CoInitializeEx(NULL, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE);
    if (r->title) {
        pick(r);
    } else {
        // NOASYNC: this thread doesn't stay to see it through.
        SHELLEXECUTEINFOW open = {
            .cbSize = sizeof open, .fMask = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI, .lpVerb = L"open",
            .lpFile = r->target, .nShow = SW_SHOWNORMAL,
        };
        if (!ShellExecuteExW(&open)) js_push_text(JS_NOT_OPENED, 0, r->text, r->len);
    }
    if (SUCCEEDED(com)) CoUninitialize();
    free(r->title);
    free(r->target);
    free(r);
    return 0;
}

// Takes `title` and `target`. False when it can't even be tried.
static bool ask(wchar_t *title, wchar_t *target, const uint8_t *text, size_t len) {
    request *r = target ? malloc(sizeof *r + len) : NULL;
    if (r) {
        // Asked from the UI thread, so that's the app's window, if it's in front.
        *r = (request){.title = title, .target = target, .owner = title ? GetActiveWindow() : NULL, .len = len};
        memcpy(r->text, text, len);
        HANDLE thread = CreateThread(NULL, 0, run, r, 0, NULL);
        if (thread) {
            CloseHandle(thread);
            return true;
        }
    }
    free(r);
    free(title);
    free(target);
    return false;
}

void js_pick_folder(const uint8_t *title, size_t title_len, const uint8_t *folder, size_t folder_len) {
    wchar_t *name = js_wide(title, title_len);
    if (!name || !ask(name, js_wide(folder, folder_len), folder, folder_len)) js_push(JS_FOLDER, JS_FAILED, 0);
}

void js_open_link(const uint8_t *url, size_t len) {
    if (!ask(NULL, js_wide(url, len), url, len)) js_push_text(JS_NOT_OPENED, 0, url, len);
}

static bool is_folder(const wchar_t *path) {
    DWORD what = path ? GetFileAttributesW(path) : INVALID_FILE_ATTRIBUTES;
    return what != INVALID_FILE_ATTRIBUTES && what & FILE_ATTRIBUTE_DIRECTORY;
}

uint32_t js_open_folder(const uint8_t *path, size_t len) {
    wchar_t *folder = js_wide(path, len);
    size_t units = folder ? wcslen(folder) : 0;
    // With a \ at its end it can only be the folder, never a program of the same name (films.exe).
    wchar_t *target = is_folder(folder) ? malloc((units + 2) * sizeof *target) : NULL;
    if (target) {
        for (size_t i = 0; i < units; i++) target[i] = folder[i] == L'/' ? L'\\' : folder[i];
        if (target[units - 1] != L'\\') target[units++] = L'\\';
        target[units] = 0;
    }
    free(folder);
    if (!target) return 0;
    if (!ask(NULL, target, path, len)) js_push_text(JS_NOT_OPENED, 0, path, len);
    return 1;
}

uint32_t js_is_folder(const uint8_t *path, size_t len) {
    wchar_t *folder = js_wide(path, len);
    bool is = is_folder(folder);
    free(folder);
    return is;
}
