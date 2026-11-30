// Test probe for scripts/pill-window.test.mjs: builds the real recording panel
// from shell.m, shows it, and prints where the window server would stack and
// place it. Compiled and run by the test only; never part of the app.
#include "../../src-tauri/native/shell.m"

int main(void) {
    @autoreleasepool {
        [NSApplication sharedApplication];
        static unsigned char logo[44 * 44 * 4];
        if (!jargon_shell_create_panel(logo, sizeof logo)) { printf("{\"created\":false}\n"); return 1; }
        jargon_shell_place_panel((__bridge void *)recordingPanel);
        NSRect pill = [recordingPanel convertRectToScreen:[pillSurface convertRect:pillSurface.bounds toView:nil]];
        BOOL onScreen = NO;
        for (NSScreen *screen in NSScreen.screens) if (NSContainsRect(screen.frame, pill)) onScreen = YES;
        printf("{\"created\":true,\"level\":%ld,\"dockLevel\":%d,\"menuBarLevel\":%d,\"screens\":%lu,\"pillOnScreen\":%s}\n",
            (long)recordingPanel.level, CGWindowLevelForKey(kCGDockWindowLevelKey), CGWindowLevelForKey(kCGMainMenuWindowLevelKey),
            (unsigned long)NSScreen.screens.count, onScreen ? "true" : "false");
    }
    return 0;
}
