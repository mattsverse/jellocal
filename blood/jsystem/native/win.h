// Between the Windows files.
#pragma once
#include "system.h"
#include <windows.h>

// UTF-8 to UTF-16 with a NUL after it, for the caller to free. NULL when it isn't UTF-8.
wchar_t *js_wide(const uint8_t *text, size_t len);

// The controllers, on the listening thread. `changed` is set when one comes or goes.
void js_open_pads(HANDLE changed);
void js_find_pads(void);
bool js_read_pads(void); // false when there are none
