// macOS: the folder picker, opening links and folders, and the Keychain.
#include "system.h"
#import <AppKit/AppKit.h>
#import <Security/Security.h>
#include <string.h>

static NSString *text(const uint8_t *bytes, size_t len) {
    return [[NSString alloc] initWithBytes:bytes length:len encoding:NSUTF8StringEncoding];
}

static bool is_folder(NSString *path) {
    BOOL folder = NO;
    return path && [NSFileManager.defaultManager fileExistsAtPath:path isDirectory:&folder] && folder;
}

uint32_t js_is_folder(const uint8_t *path, size_t len) {
    @autoreleasepool { return is_folder(text(path, len)); }
}

// The panel goes on by itself: Blood UI's loop hands AppKit the events of windows that aren't its own.
void js_pick_folder(const uint8_t *title, size_t title_len, const uint8_t *folder, size_t folder_len) {
    @autoreleasepool {
        // Without an app (a test) there's no loop to run it.
        NSOpenPanel *panel = NSApp ? [NSOpenPanel openPanel] : nil;
        if (!panel) {
            js_push(JS_FOLDER, JS_FAILED, 0);
            return;
        }
        panel.canChooseFiles = NO;
        panel.canChooseDirectories = YES;
        panel.title = text(title, title_len) ?: @"";
        if (folder_len) panel.directoryURL = [NSURL fileURLWithPath:text(folder, folder_len) isDirectory:YES];
        [panel beginWithCompletionHandler:^(NSModalResponse response) {
            const char *path = panel.URL.path.UTF8String;
            if (response != NSModalResponseOK) js_push(JS_FOLDER, JS_CANCELLED, 0);
            else if (!path || !*path) js_push(JS_FOLDER, JS_FAILED, 0);
            else js_push_text(JS_FOLDER, JS_PICKED, (const uint8_t *)path, strlen(path));
        }];
    }
}

void js_open_link(const uint8_t *url, size_t len) {
    @autoreleasepool {
        NSData *asked = [NSData dataWithBytes:url length:len];
        void (^not_opened)(void) = ^{ js_push_text(JS_NOT_OPENED, 0, asked.bytes, asked.length); };
        NSString *link = text(url, len);
        NSURL *to = link ? [NSURL URLWithString:link] : nil;
        if (!to) {
            not_opened();
            return;
        }
        [NSWorkspace.sharedWorkspace openURL:to configuration:[NSWorkspaceOpenConfiguration configuration]
                           completionHandler:^(NSRunningApplication *app, NSError *error) {
                               (void)app;
                               if (error) not_opened();
                           }];
    }
}

// Shown selected in the folder it's in.
uint32_t js_open_folder(const uint8_t *path, size_t len) {
    @autoreleasepool {
        NSString *folder = text(path, len);
        if (!is_folder(folder)) return 0;
        [NSWorkspace.sharedWorkspace activateFileViewerSelectingURLs:@[[NSURL fileURLWithPath:folder isDirectory:YES]]];
        return 1;
    }
}

// --- The Keychain ---------------------------------------------------------------------------------

static uint32_t status(OSStatus got) {
    switch (got) {
        case errSecSuccess: return JS_OK;
        case errSecItemNotFound: return JS_MISSING;
        case errSecAuthFailed: case errSecInteractionNotAllowed: case errSecUserCanceled:
        case errSecNoAccessForItem: case errSecMissingEntitlement: return JS_DENIED;
        default: return JS_FAULT;
    }
}

// What an entry is known by: as `ui.desktop.CredentialHost` had it, whose entries these still are.
static NSMutableDictionary *entry(const uint8_t *service, size_t service_len, const uint8_t *account, size_t account_len) {
    return [@{
        (__bridge id)kSecClass: (__bridge id)kSecClassGenericPassword,
        (__bridge id)kSecAttrService: text(service, service_len) ?: @"",
        (__bridge id)kSecAttrAccount: text(account, account_len) ?: @"",
    } mutableCopy];
}

uint32_t js_credential_read(const uint8_t *service, size_t service_len, const uint8_t *account, size_t account_len,
                            uint8_t *out, size_t room, uint64_t *len) {
    @autoreleasepool {
        NSMutableDictionary *query = entry(service, service_len, account, account_len);
        query[(__bridge id)kSecReturnData] = @YES;
        query[(__bridge id)kSecMatchLimit] = (__bridge id)kSecMatchLimitOne;
        CFTypeRef found = NULL;
        uint32_t got = status(SecItemCopyMatching((__bridge CFDictionaryRef)query, &found));
        NSData *secret = CFBridgingRelease(found);
        if (got != JS_OK) return got;
        if (!secret.length || secret.length > room) return JS_FAULT;
        *len = secret.length;
        memcpy(out, secret.bytes, secret.length);
        return JS_OK;
    }
}

uint32_t js_credential_store(const uint8_t *service, size_t service_len, const uint8_t *account, size_t account_len,
                             const uint8_t *secret, size_t secret_len) {
    @autoreleasepool {
        NSMutableDictionary *query = entry(service, service_len, account, account_len);
        NSDictionary *kept = @{
            (__bridge id)kSecValueData: [NSData dataWithBytesNoCopy:(void *)secret length:secret_len freeWhenDone:NO],
            (__bridge id)kSecAttrAccessible: (__bridge id)kSecAttrAccessibleAfterFirstUnlock,
        };
        // Changing the one that's there keeps who may read it.
        OSStatus got = SecItemUpdate((__bridge CFDictionaryRef)query, (__bridge CFDictionaryRef)kept);
        if (got == errSecItemNotFound) {
            NSMutableDictionary *made = [query mutableCopy];
            [made addEntriesFromDictionary:kept];
            got = SecItemAdd((__bridge CFDictionaryRef)made, NULL);
            // Another thread got there first.
            if (got == errSecDuplicateItem) got = SecItemUpdate((__bridge CFDictionaryRef)query, (__bridge CFDictionaryRef)kept);
        }
        return status(got);
    }
}

uint32_t js_credential_delete(const uint8_t *service, size_t service_len, const uint8_t *account, size_t account_len) {
    @autoreleasepool {
        return status(SecItemDelete((__bridge CFDictionaryRef)entry(service, service_len, account, account_len)));
    }
}
