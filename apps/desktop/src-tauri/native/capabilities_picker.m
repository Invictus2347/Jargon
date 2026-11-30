#import <AppKit/AppKit.h>
#import <UniformTypeIdentifiers/UniformTypeIdentifiers.h>
#include <stdbool.h>
#include <string.h>

// User-selected local files only. Neither dialog reads project metadata itself.
char *jargon_pick_capability_source(bool project) {
    NSOpenPanel *panel = [NSOpenPanel openPanel];
    panel.title = project ? @"Choose the destination project" : @"Choose a capability manifest";
    panel.message = project ? @"Jargon reads only .agents/skills metadata after you separately enable discovery."
                            : @"Review this catalog before saving it. Metadata cannot authorize execution.";
    panel.canChooseDirectories = project;
    panel.canChooseFiles = !project;
    panel.allowsMultipleSelection = NO;
    panel.resolvesAliases = NO;
    panel.canCreateDirectories = NO;
    if (!project) panel.allowedContentTypes = @[UTTypeJSON];
    if ([panel runModal] != NSModalResponseOK) return NULL;
    return strdup(panel.URL.path.UTF8String);
}
