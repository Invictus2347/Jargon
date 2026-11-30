// Jargon-owned. Native notifications purge ephemeral practice text before resume.
#import <AppKit/AppKit.h>
#import <os/log.h>
void jargon_install_privacy_observers(void (*purge)(int)) {
    NSNotificationCenter *workspace = [[NSWorkspace sharedWorkspace] notificationCenter];
    [workspace addObserverForName:NSWorkspaceWillSleepNotification object:nil queue:nil usingBlock:^(NSNotification *note) { (void)note; purge(1); }];
    [[NSDistributedNotificationCenter defaultCenter] addObserverForName:@"com.apple.screenIsLocked" object:nil queue:nil usingBlock:^(NSNotification *note) { (void)note; purge(2); }];
}

// Main-thread native user selection; only a selected local archive crosses into Rust.
char *jargon_pick_archive(void) {
    NSOpenPanel *panel = [NSOpenPanel openPanel];
    panel.canChooseDirectories = NO;
    panel.allowsMultipleSelection = NO;
    panel.title = @"Import a Jargon speech model";
    panel.message = @"Choose the original model file. Jargon verifies its checksum before installing.";
    if ([panel runModal] != NSModalResponseOK || !panel.URL.isFileURL) return NULL;
    return strdup(panel.URL.path.fileSystemRepresentation);
}
void jargon_free_path(char *path) { free(path); }

#import <AVFoundation/AVFoundation.h>
int jargon_microphone_permission(void) {
    return (int)[AVCaptureDevice authorizationStatusForMediaType:AVMediaTypeAudio];
}
void jargon_request_microphone(void (*reply)(int, void *), void *context) {
    [AVCaptureDevice requestAccessForMediaType:AVMediaTypeAudio completionHandler:^(BOOL granted) {
        reply(granted ? 1 : 0, context);
    }];
}

char *jargon_pick_vault_file(int saving) {
    NSSavePanel *panel = saving ? [NSSavePanel savePanel] : [NSOpenPanel openPanel];
    panel.title = saving ? @"Back up encrypted Jargon settings" : @"Restore encrypted Jargon settings";
    panel.message = @"The backup stays encrypted and requires this profile’s key in your Mac’s Keychain.";
    if (saving) panel.nameFieldStringValue = @"Jargon-backup.jargon-vault";
    else { ((NSOpenPanel *)panel).canChooseDirectories = NO; ((NSOpenPanel *)panel).allowsMultipleSelection = NO; }
    if ([panel runModal] != NSModalResponseOK || !panel.URL.isFileURL) return NULL;
    return strdup(panel.URL.path.fileSystemRepresentation);
}
int jargon_confirm_settings_change(int restoring) {
    NSAlert *alert = [[NSAlert alloc] init];
    alert.messageText = restoring ? @"Restore this encrypted backup?" : @"Reset Jargon settings?";
    alert.informativeText = restoring ? @"This replaces the current settings and saved library. Jargon preserves the current encrypted vault beside it for recovery. The backup must use the same Keychain key." : @"This resets preferences to their defaults. Your saved library and encryption key are preserved.";
    [alert addButtonWithTitle:@"Cancel"];
    [alert addButtonWithTitle:restoring ? @"Restore backup" : @"Reset settings"];
    return [alert runModal] == NSAlertSecondButtonReturn ? 1 : 0;
}

// Called only from Rust's debug_assertions-gated, capped closed-record formatter.
// This is not a general logging API and never receives capture or user text.
void jargon_log_privacy_diagnostic(const char *record) {
    if (!record) return;
    static os_log_t privacyLog;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ privacyLog = os_log_create("com.jargon.desktop", "privacy-lifecycle"); });
    os_log_with_type(privacyLog, OS_LOG_TYPE_DEFAULT, "%{public}s", record);
}
