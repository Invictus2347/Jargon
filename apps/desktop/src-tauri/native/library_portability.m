#import <AppKit/AppKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include <stdlib.h>
#include <string.h>
// Called on AppKit's main thread. Renderer never supplies a filesystem path.
char *jargon_pick_library_file(int saving, int csv) {
    if (saving) {
        NSAlert *alert = [NSAlert new];
        alert.messageText = @"Export readable personal content?";
        alert.informativeText = @"The file contains only your selected library entries, including their prompts and definitions. It is not encrypted. History, credentials and company data are not included.";
        [alert addButtonWithTitle:@"Choose destination…"];
        [alert addButtonWithTitle:@"Cancel"];
        if ([alert runModal] != NSAlertFirstButtonReturn) return NULL;
        NSSavePanel *panel = [NSSavePanel savePanel];
        panel.title = @"Export selected Jargon entries";
        panel.nameFieldStringValue = csv ? @"Jargon Library.csv" : @"Jargon Library.json";
        panel.allowedContentTypes = @[csv ? UTTypeCommaSeparatedText : UTTypeJSON];
        panel.canCreateDirectories = YES;
        if ([panel runModal] != NSModalResponseOK) return NULL;
        return strdup(panel.URL.path.UTF8String);
    }
    NSOpenPanel *panel = [NSOpenPanel openPanel];
    panel.title = @"Preview a personal library import";
    panel.allowedContentTypes = @[csv ? UTTypeCommaSeparatedText : UTTypeJSON];
    panel.canChooseDirectories = NO; panel.allowsMultipleSelection = NO;
    if ([panel runModal] != NSModalResponseOK) return NULL;
    return strdup(panel.URL.path.UTF8String);
}

// Explicit History JSON export. This file is outside encrypted retention.
char *jargon_pick_history_file(void) {
    NSAlert *alert = [NSAlert new];
    alert.messageText = @"Export selected history as readable text?";
    alert.informativeText = @"Only the history entries you selected will be exported. The JSON file is not encrypted and will not be removed when you delete Jargon history. Choose a location you control.";
    [alert addButtonWithTitle:@"Choose destination…"];
    [alert addButtonWithTitle:@"Cancel"];
    if ([alert runModal] != NSAlertFirstButtonReturn) return NULL;
    NSSavePanel *panel = [NSSavePanel savePanel];
    panel.title = @"Export selected Jargon history";
    panel.nameFieldStringValue = @"Jargon History.json";
    panel.allowedContentTypes = @[UTTypeJSON];
    panel.canCreateDirectories = YES;
    if ([panel runModal] != NSModalResponseOK) return NULL;
    return strdup(panel.URL.path.UTF8String);
}

// Two explicitly selected files; install verifies every pinned digest and entry.
char *jargon_pick_rewrite_file(int model) {
    NSOpenPanel *panel = [NSOpenPanel openPanel];
    panel.title = model ? @"Choose the pinned GGUF model" : @"Choose the pinned llama.cpp runtime archive";
    panel.canChooseDirectories = NO;
    panel.allowsMultipleSelection = NO;
    if ([panel runModal] != NSModalResponseOK) return NULL;
    return strdup(panel.URL.path.UTF8String);
}
