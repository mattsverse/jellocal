// Windows: Credential Manager, whose entries hold pointers, so Blood can't make or read them itself.
#include "win.h"
#include <stdlib.h>
#include <string.h>
#include <wincred.h>

static uint32_t status(BOOL done) {
    if (done) return JS_OK;
    DWORD error = GetLastError();
    return error == ERROR_NOT_FOUND ? JS_MISSING : error == ERROR_ACCESS_DENIED ? JS_DENIED : JS_FAULT;
}

// The entry named `service`, if it's `account`'s. The caller wipes and frees it.
static uint32_t find(const wchar_t *service, const wchar_t *account, CREDENTIALW **found) {
    uint32_t got = status(CredReadW(service, CRED_TYPE_GENERIC, 0, found));
    if (got != JS_OK || ((*found)->UserName && wcscmp((*found)->UserName, account) == 0)) return got;
    SecureZeroMemory((*found)->CredentialBlob, (*found)->CredentialBlobSize);
    CredFree(*found);
    return JS_MISSING;
}

uint32_t js_credential_read(const uint8_t *service, size_t service_len, const uint8_t *account, size_t account_len,
                            uint8_t *out, size_t room, uint64_t *len) {
    wchar_t *name = js_wide(service, service_len), *user = js_wide(account, account_len);
    CREDENTIALW *found;
    uint32_t got = name && user ? find(name, user, &found) : JS_FAULT;
    if (got == JS_OK) {
        *len = found->CredentialBlobSize;
        if (*len <= room) memcpy(out, found->CredentialBlob, *len);
        else got = JS_FAULT;
        SecureZeroMemory(found->CredentialBlob, found->CredentialBlobSize);
        CredFree(found);
    }
    free(user);
    free(name);
    return got;
}

uint32_t js_credential_store(const uint8_t *service, size_t service_len, const uint8_t *account, size_t account_len,
                             const uint8_t *secret, size_t secret_len) {
    wchar_t *name = js_wide(service, service_len), *user = js_wide(account, account_len);
    CREDENTIALW entry = {
        .Type = CRED_TYPE_GENERIC, .TargetName = name, .UserName = user, .CredentialBlob = (BYTE *)secret,
        .CredentialBlobSize = (DWORD)secret_len, .Persist = CRED_PERSIST_LOCAL_MACHINE,
    };
    uint32_t got = name && user ? status(CredWriteW(&entry, 0)) : JS_FAULT;
    free(user);
    free(name);
    return got;
}

uint32_t js_credential_delete(const uint8_t *service, size_t service_len, const uint8_t *account, size_t account_len) {
    wchar_t *name = js_wide(service, service_len), *user = js_wide(account, account_len);
    CREDENTIALW *found;
    uint32_t got = name && user ? find(name, user, &found) : JS_FAULT;
    if (got == JS_OK) {
        SecureZeroMemory(found->CredentialBlob, found->CredentialBlobSize);
        CredFree(found);
        got = status(CredDeleteW(name, CRED_TYPE_GENERIC, 0));
    }
    free(user);
    free(name);
    return got;
}
