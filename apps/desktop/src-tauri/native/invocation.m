#import <AppKit/AppKit.h>
#import <stdlib.h>
#import <string.h>
// Called only on the main thread following an explicit destination setup action.
char *jargon_pick_codex_executable(void) {
    NSOpenPanel *panel = [NSOpenPanel openPanel];
    panel.title = @"Choose the installed Codex executable";
    panel.message = @"Select the Codex 0.153.4 executable for this isolated skill destination. Nothing runs until you confirm discovery.";
    panel.canChooseFiles = YES;
    panel.canChooseDirectories = NO;
    panel.allowsMultipleSelection = NO;
    if ([panel runModal] != NSModalResponseOK || panel.URL == nil) return NULL;
    return strdup(panel.URL.fileSystemRepresentation);
}
