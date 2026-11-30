#import <AppKit/AppKit.h>
#include <stdbool.h>
#include <stdint.h>

// Auto Prompt (macOS Services). Info.plist declares "Auto Prompt with Jargon"
// (autoPrompt: plain text in and out, replaces the selection) and the send-only
// "Auto Prompt with Jargon (Copy)" (autoPromptCopy: for read-only text, the
// prompt is kept in Jargon for Copy). This file only carries the
// pasteboard text: Rust owns the session, the provider call and every delivery
// (src/runtime/auto_prompt.rs).
extern uint64_t jargon_auto_prompt_begin(const char *text, bool returns);
extern int32_t jargon_auto_prompt_poll(uint64_t ticket, char **out);
extern void jargon_auto_prompt_finish(uint64_t ticket, bool returned);
extern void jargon_auto_prompt_free(char *text);

// Below Info.plist's NSTimeout (30 s), so Jargon answers before macOS gives up.
// A rewrite still running then ends in Jargon for Copy; it is never pasted later.
static const NSTimeInterval JargonServiceWait = 25.0;

@interface JargonServiceProvider : NSObject
- (void)autoPrompt:(NSPasteboard *)pboard userData:(NSString *)userData error:(NSString **)error;
- (void)autoPromptCopy:(NSPasteboard *)pboard userData:(NSString *)userData error:(NSString **)error;
@end

@implementation JargonServiceProvider
- (void)autoPrompt:(NSPasteboard *)pboard userData:(NSString *)userData error:(NSString **)error {
    NSString *text = [pboard stringForType:NSPasteboardTypeString];
    uint64_t ticket = jargon_auto_prompt_begin(text.UTF8String, true);
    if (ticket == 0) {
        if (error) *error = @"Auto Prompt did not run. Jargon shows why.";
        return;
    }
    // The host waits for this reply. Keep Jargon's run loop turning (the pill,
    // timers) while Rust rewrites on its own threads; never block it outright.
    NSDate *deadline = [NSDate dateWithTimeIntervalSinceNow:JargonServiceWait];
    char *result = NULL;
    int32_t state = 0;
    while ((state = jargon_auto_prompt_poll(ticket, &result)) == 0 && deadline.timeIntervalSinceNow > 0) {
        @autoreleasepool {
            [[NSRunLoop currentRunLoop] runMode:NSDefaultRunLoopMode
                                     beforeDate:[NSDate dateWithTimeIntervalSinceNow:0.05]];
        }
    }
    BOOL returned = NO;
    if (state == 1 && result != NULL) {
        NSString *prompt = [NSString stringWithUTF8String:result];
        jargon_auto_prompt_free(result);
        if (prompt.length > 0) {
            [pboard clearContents];
            returned = [pboard setString:prompt forType:NSPasteboardTypeString];
        }
    }
    jargon_auto_prompt_finish(ticket, returned);
    if (!returned && error) {
        *error = state == 0   ? @"Auto Prompt is still rewriting. The prompt will be ready to copy in Jargon."
                 : state == 3 ? @"Waiting for Send in Jargon. The prompt will be ready to copy there."
                              : @"Auto Prompt returned no text. The selection is unchanged.";
    }
}
// Send-only: nothing waits and nothing is returned. The prompt ends in Jargon.
- (void)autoPromptCopy:(NSPasteboard *)pboard userData:(NSString *)userData error:(NSString **)error {
    NSString *text = [pboard stringForType:NSPasteboardTypeString];
    if (jargon_auto_prompt_begin(text.UTF8String, false) == 0 && error) {
        *error = @"Auto Prompt did not run. Jargon shows why.";
    }
}
@end

static JargonServiceProvider *jargon_service_provider;

// Main thread, after the app finished launching.
void jargon_services_install(void) {
    if (jargon_service_provider != nil) return;
    jargon_service_provider = [JargonServiceProvider new];
    [NSApp setServicesProvider:jargon_service_provider];
    NSUpdateDynamicServices();
}
