#import <AppKit/AppKit.h>
#include <stdlib.h>
#include <string.h>
char *jargon_pick_diagnostics_file(void) {
    NSSavePanel *panel = [NSSavePanel savePanel];
    panel.title = @"Choose diagnostics export destination";
    panel.message = @"Jargon will show this destination beside the exact reviewed bundle. A separate confirmation writes the file.";
    panel.nameFieldStringValue = @"jargon-diagnostics.json";
    panel.canCreateDirectories = YES;
    if ([panel runModal] != NSModalResponseOK || panel.URL == nil) return NULL;
    return strdup(panel.URL.fileSystemRepresentation);
}
