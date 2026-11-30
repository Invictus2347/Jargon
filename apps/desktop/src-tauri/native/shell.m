// Jargon-owned native shell. No image capture, text inspection or permission reset.
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <CoreGraphics/CoreGraphics.h>
#import <ServiceManagement/ServiceManagement.h>
#import <QuartzCore/QuartzCore.h>
#import <Carbon/Carbon.h>
#include <pthread.h>

static void (*shellEvent)(int) = NULL;
// Recording pill geometry (points). Compact like Handy/Wispr: 40pt capsule.
#define PILL_HEIGHT 40.0
#define PILL_GAP 14.0      // pill bottom above the Dock / visible frame
#define PILL_MARGIN 18.0   // transparent room for the shadow
#define PANEL_WIDTH 380.0
#define PILL_MIN_WIDTH 120.0
#define PILL_MAX_WIDTH 340.0
#define PILL_ACTIVE_WIDTH 150.0
#define PILL_TEXT_INSET 20.0   // a label's right edge stays this far inside the capsule
static NSMutableArray *shellObservers;
void jargon_shell_install_observers(void (*callback)(int)) {
    if (shellObservers) return;
    shellEvent = callback;
    shellObservers = [NSMutableArray new];
    NSNotificationCenter *workspace = NSWorkspace.sharedWorkspace.notificationCenter;
    for (NSString *name in @[NSWorkspaceWillSleepNotification, NSWorkspaceSessionDidResignActiveNotification]) {
        [shellObservers addObject:[workspace addObserverForName:name object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) { if (shellEvent) shellEvent([note.name isEqualToString:NSWorkspaceWillSleepNotification] ? 1 : 7); }]];
    }
    for (NSString *name in @[NSWorkspaceDidWakeNotification, NSWorkspaceSessionDidBecomeActiveNotification]) {
        [shellObservers addObject:[workspace addObserverForName:name object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) { (void)note; if (shellEvent) shellEvent(2); }]];
    }
    NSDistributedNotificationCenter *distributed = NSDistributedNotificationCenter.defaultCenter;
    [shellObservers addObject:[distributed addObserverForName:@"com.apple.screenIsLocked" object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) { (void)note; if (shellEvent) shellEvent(8); }]];
    [shellObservers addObject:[distributed addObserverForName:@"com.apple.screenIsUnlocked" object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) { (void)note; if (shellEvent) shellEvent(2); }]];
    [shellObservers addObject:[NSNotificationCenter.defaultCenter addObserverForName:NSApplicationDidChangeScreenParametersNotification object:nil queue:NSOperationQueue.mainQueue usingBlock:^(NSNotification *note) { (void)note; if (shellEvent) shellEvent(3); }]];
}

// Select the display occupied by the frontmost app's foremost normal window.
// CG metadata bounds need no screenshot or content extraction. When unavailable,
// use the pointer display; never move focus to discover a display.
void jargon_shell_place_panel(void *rawPanel) {
    NSWindow *panel = (__bridge NSWindow *)rawPanel;
    NSArray<NSScreen *> *screens = NSScreen.screens;
    if (!screens.count) return;
    NSScreen *chosen = nil;
    pid_t frontPID = NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;
    CFArrayRef info = CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements, kCGNullWindowID);
    if (info) {
        for (NSDictionary *window in (__bridge NSArray *)info) {
            if ([window[(id)kCGWindowOwnerPID] intValue] != frontPID || [window[(id)kCGWindowLayer] intValue] != 0) continue;
            CGRect bounds;
            if (!CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)window[(id)kCGWindowBounds], &bounds)) continue;
            CGFloat mainTop = NSMaxY(screens.firstObject.frame);
            NSRect cocoa = NSMakeRect(bounds.origin.x, mainTop - bounds.origin.y - bounds.size.height, bounds.size.width, bounds.size.height);
            CGFloat largest = 0;
            for (NSScreen *screen in screens) {
                NSRect overlap = NSIntersectionRect(cocoa, screen.frame);
                CGFloat area = overlap.size.width * overlap.size.height;
                if (area > largest) { largest = area; chosen = screen; }
            }
            if (chosen) break;
        }
        CFRelease(info);
    }
    if (!chosen) for (NSScreen *screen in screens) if (NSPointInRect(NSEvent.mouseLocation, screen.frame)) { chosen = screen; break; }
    if (!chosen) chosen = screens.firstObject;
    NSRect visible = chosen.visibleFrame;
    NSSize size = panel.frame.size;
    // The pill floats PILL_GAP above the Dock (visibleFrame excludes it); the panel
    // extends PILL_MARGIN below the pill so its shadow is not clipped.
    [panel setFrameOrigin:NSMakePoint(round(NSMidX(visible) - size.width / 2.0), NSMinY(visible) + PILL_GAP - PILL_MARGIN)];
}

bool jargon_shell_key_is_down(unsigned short code) {
    // Caps Lock's session state follows the lock; the hardware state is the key.
    return CGEventSourceKeyState(code == 57 ? kCGEventSourceStateHIDSystemState : kCGEventSourceStateCombinedSessionState, code);
}

bool jargon_shell_accessibility_trusted(void) { return AXIsProcessTrusted(); }

// Shortcuts Carbon hotkeys cannot express (fn/Globe, a left or right modifier,
// Caps Lock, two modifiers alone, two ordinary keys) are matched by Rust from
// one physical-key source: an active session event tap on its own thread, so a
// busy main thread can never stall typing. It needs Accessibility, the same
// permission Jargon already asks for to type. Rust decides every event
// synchronously (keytap.rs) and this code only applies the verdict:
//   low byte 0 pass, 1 swallow, 2 hold (first key of a two-key chord), 3 drop
//   the held key and this one (the chord formed); bytes 1 and 2 are key codes
//   + 1 to type first (a chord that turned out to be typing), 0 for none.
// A held key is replayed, in order and marked so the tap ignores it, before
// any later event, when its timer ends, or when the tap stops: nothing typed
// is ever lost.
#define JARGON_REPLAY_MARK 0x4A52474EULL
#define JARGON_CAPS_DOWN (1ULL << 62)
typedef struct {
    CFMachPortRef tap;
    CFRunLoopSourceRef source;
    CFRunLoopRef loop;
    CGEventRef held;
    CFRunLoopTimerRef timer;
    dispatch_semaphore_t ready;
    volatile bool stop;
} KeyTap;
static int (*keyTapReport)(int, unsigned short, uint64_t, bool) = NULL;
static void (*keyTapExpire)(void) = NULL;
static double keyTapWindow = 0.05;
static KeyTap *keyTapCurrent = NULL;  // guarded by keytap_queue()

static dispatch_queue_t keytap_queue(void) {
    static dispatch_queue_t queue;
    static dispatch_once_t once;
    dispatch_once(&once, ^{ queue = dispatch_queue_create("com.jargon.keytap", DISPATCH_QUEUE_SERIAL); });
    return queue;
}
static void keytap_post(CGEventRef event) {
    CGEventRef copy = CGEventCreateCopy(event);
    if (!copy) return;
    CGEventSetIntegerValueField(copy, kCGEventSourceUserData, (int64_t)JARGON_REPLAY_MARK);
    CGEventPost(kCGSessionEventTap, copy);
    CFRelease(copy);
}
static void keytap_cancel_timer(KeyTap *state) {
    if (state->timer) {
        CFRunLoopTimerInvalidate(state->timer);
        CFRelease(state->timer);
        state->timer = NULL;
    }
}
static void keytap_flush(KeyTap *state) {
    keytap_cancel_timer(state);
    if (state->held) {
        keytap_post(state->held);
        CFRelease(state->held);
        state->held = NULL;
    }
}
static void keytap_drop(KeyTap *state) {
    keytap_cancel_timer(state);
    if (state->held) {
        CFRelease(state->held);
        state->held = NULL;
    }
}
static void keytap_timer_fired(CFRunLoopTimerRef timer, void *info) {
    (void)timer;
    KeyTap *state = info;
    if (keyTapExpire) keyTapExpire();
    keytap_flush(state);
}
static CGEventRef keytap_callback(CGEventTapProxy proxy, CGEventType type, CGEventRef event, void *info) {
    (void)proxy;
    KeyTap *state = info;
    if (type == kCGEventTapDisabledByTimeout || type == kCGEventTapDisabledByUserInput) {
        keytap_flush(state);
        if (keyTapReport) keyTapReport(3, 0, 0, false);
        CGEventTapEnable(state->tap, true);
        return event;
    }
    if (type != kCGEventKeyDown && type != kCGEventKeyUp && type != kCGEventFlagsChanged) return event;
    if ((uint64_t)CGEventGetIntegerValueField(event, kCGEventSourceUserData) == JARGON_REPLAY_MARK) return event;
    if (!keyTapReport) return event;
    unsigned short code = (unsigned short)CGEventGetIntegerValueField(event, kCGKeyboardEventKeycode);
    uint64_t flags = (uint64_t)CGEventGetFlags(event);
    int kind = type == kCGEventFlagsChanged ? 0 : (type == kCGEventKeyDown ? 1 : 2);
    // While a password field holds secure input, macOS hides the keys typed
    // into it, so a modifier chord could not be told from typing: modifier
    // changes are not matched then (a missed release is recovered from the
    // hardware state afterwards).
    if (kind == 0 && IsSecureEventInputEnabled()) return event;
    // The Caps Lock flag is the lock state; Rust needs the key itself, on
    // every event, because releasing Caps Lock sends no event at all.
    if (CGEventSourceKeyState(kCGEventSourceStateHIDSystemState, 57)) flags |= JARGON_CAPS_DOWN;
    bool repeat = kind == 1 && CGEventGetIntegerValueField(event, kCGKeyboardEventAutorepeat) != 0;
    int result = keyTapReport(kind, code, flags, repeat);
    int verdict = result & 0xFF;
    bool replayed = false;
    for (int i = 1; i <= 2; i++) {
        int key = (result >> (8 * i)) & 0xFF;
        if (!key) continue;
        // Type the swallowed key after all: a key press of that physical key
        // with the current modifier state; its own release then passes.
        keytap_flush(state);
        CGEventRef press = CGEventCreateKeyboardEvent(NULL, (CGKeyCode)(key - 1), true);
        if (press) {
            CGEventSetFlags(press, CGEventGetFlags(event));
            keytap_post(press);
            CFRelease(press);
        }
        replayed = true;
    }
    if (replayed && verdict == 0) {
        keytap_post(event);
        return NULL;
    }
    switch (verdict) {
        case 3:
            keytap_drop(state);
            return NULL;
        case 1:
            keytap_flush(state);
            return NULL;
        case 2:
            keytap_flush(state);
            state->held = CGEventCreateCopy(event);
            if (!state->held) return event;
            CFRunLoopTimerContext context = {0, state, NULL, NULL, NULL};
            state->timer = CFRunLoopTimerCreate(NULL, CFAbsoluteTimeGetCurrent() + keyTapWindow, 0, 0, 0, keytap_timer_fired, &context);
            CFRunLoopAddTimer(state->loop, state->timer, kCFRunLoopCommonModes);
            return NULL;
        default:
            if (!state->held) return event;
            // Replay the held key first, then this one, so the order is kept.
            keytap_flush(state);
            keytap_post(event);
            return NULL;
    }
}
static void *keytap_thread(void *arg) {
    KeyTap *state = arg;
    state->loop = (CFRunLoopRef)CFRetain(CFRunLoopGetCurrent());
    CFRunLoopAddSource(state->loop, state->source, kCFRunLoopCommonModes);
    CGEventTapEnable(state->tap, true);
    dispatch_semaphore_signal(state->ready);
    // A stop requested before the loop first ran is not lost: the flag is
    // checked between bounded runs.
    while (!__atomic_load_n(&state->stop, __ATOMIC_ACQUIRE)) {
        CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0.5, false);
    }
    CGEventTapEnable(state->tap, false);
    keytap_flush(state);
    CFRunLoopRemoveSource(state->loop, state->source, kCFRunLoopCommonModes);
    CFMachPortInvalidate(state->tap);
    CFRelease(state->source);
    CFRelease(state->tap);
    CFRelease(state->loop);
    free(state);
    return NULL;
}
static void keytap_remove_locked(void) {
    KeyTap *state = keyTapCurrent;
    keyTapCurrent = NULL;
    if (!state) return;
    // Retain the loop first: once stop is set the tap thread may free state.
    CFRunLoopRef loop = (CFRunLoopRef)CFRetain(state->loop);
    // The tap thread flushes any held key and frees itself.
    __atomic_store_n(&state->stop, true, __ATOMIC_RELEASE);
    CFRunLoopStop(loop);
    CFRunLoopWakeUp(loop);
    CFRelease(loop);
}
void jargon_keytap_remove(void) {
    dispatch_sync(keytap_queue(), ^{ keytap_remove_locked(); });
}
bool jargon_keytap_install(int (*report)(int, unsigned short, uint64_t, bool), void (*expire)(void), unsigned window_ms) {
    __block bool installed = false;
    dispatch_sync(keytap_queue(), ^{
        keytap_remove_locked();
        keyTapReport = report;
        keyTapExpire = expire;
        keyTapWindow = window_ms / 1000.0;
        KeyTap *state = calloc(1, sizeof(KeyTap));
        if (!state) return;
        CGEventMask mask = CGEventMaskBit(kCGEventKeyDown) | CGEventMaskBit(kCGEventKeyUp) | CGEventMaskBit(kCGEventFlagsChanged);
        state->tap = CGEventTapCreate(kCGSessionEventTap, kCGHeadInsertEventTap, kCGEventTapOptionDefault, mask, keytap_callback, state);
        if (!state->tap) {
            free(state);
            return;
        }
        state->source = CFMachPortCreateRunLoopSource(NULL, state->tap, 0);
        state->ready = dispatch_semaphore_create(0);
        pthread_t thread;
        pthread_attr_t attributes;
        pthread_attr_init(&attributes);
        pthread_attr_setdetachstate(&attributes, PTHREAD_CREATE_DETACHED);
        if (!state->source || pthread_create(&thread, &attributes, keytap_thread, state) != 0) {
            pthread_attr_destroy(&attributes);
            if (state->source) CFRelease(state->source);
            CFMachPortInvalidate(state->tap);
            CFRelease(state->tap);
            free(state);
            return;
        }
        pthread_attr_destroy(&attributes);
        dispatch_semaphore_wait(state->ready, DISPATCH_TIME_FOREVER);
        keyTapCurrent = state;
        installed = true;
    });
    return installed;
}

// While the shortcut recorder listens (Jargon focused, so a local monitor needs
// no permission): fn/Globe and Caps Lock, which the WebView does not report as
// held keys. Caps Lock sends no release event, so its key state is polled.
static id captureLocal;
static NSTimer *capsPoll;
void jargon_shell_capture_monitor(bool install, void (*callback)(unsigned short, bool)) {
    dispatch_async(dispatch_get_main_queue(), ^{
        if (captureLocal) { [NSEvent removeMonitor:captureLocal]; captureLocal = nil; }
        [capsPoll invalidate];
        capsPoll = nil;
        if (!install || !callback) return;
        captureLocal = [NSEvent addLocalMonitorForEventsMatchingMask:NSEventMaskFlagsChanged handler:^NSEvent *(NSEvent *event) {
            if (event.keyCode == 63) {
                callback(63, (event.modifierFlags & NSEventModifierFlagFunction) != 0);
            } else if (event.keyCode == 57 && !capsPoll) {
                callback(57, true);
                capsPoll = [NSTimer scheduledTimerWithTimeInterval:0.03 repeats:YES block:^(NSTimer *timer) {
                    if (CGEventSourceKeyState(kCGEventSourceStateHIDSystemState, 57)) return;
                    [timer invalidate];
                    capsPoll = nil;
                    callback(57, false);
                }];
            }
            return event;
        }];
    });
}

// The character a key types on the current layout with no modifiers, so a
// keycap shows "Ö" rather than ";" on a German layout. Main thread only.
char *jargon_shell_key_label(unsigned short code) {
    TISInputSourceRef source = TISCopyCurrentKeyboardLayoutInputSource();
    if (!source) return NULL;
    CFDataRef data = (CFDataRef)TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData);
    char *result = NULL;
    if (data) {
        const UCKeyboardLayout *layout = (const UCKeyboardLayout *)CFDataGetBytePtr(data);
        UInt32 dead = 0;
        UniChar chars[8];
        UniCharCount length = 0;
        OSStatus status = UCKeyTranslate(layout, code, kUCKeyActionDisplay, 0, LMGetKbdType(), kUCKeyTranslateNoDeadKeysBit, &dead, 8, &length, chars);
        if (status == noErr && length > 0) {
            NSString *text = [NSString stringWithCharacters:chars length:length];
            result = strdup(text.UTF8String ?: "");
        }
    }
    CFRelease(source);
    return result;
}
void jargon_shell_free_label(char *label) { free(label); }

// 0 not registered; 1 enabled; 2 requires approval; 3 unavailable/not found.
int jargon_shell_login_status(void) {
    if (@available(macOS 13.0, *)) {
        switch ([SMAppService agentServiceWithPlistName:@"com.jargon.desktop.login.plist"].status) {
            case SMAppServiceStatusNotRegistered: return 0;
            case SMAppServiceStatusEnabled: return 1;
            case SMAppServiceStatusRequiresApproval: return 2;
            case SMAppServiceStatusNotFound: return 3;
        }
    }
    return 3;
}
// Returns actual status after the requested operation, -1 on native failure.
int jargon_shell_set_login(bool enabled) {
    if (@available(macOS 13.0, *)) {
        NSError *error = nil;
        BOOL success = enabled ? [[SMAppService agentServiceWithPlistName:@"com.jargon.desktop.login.plist"] registerAndReturnError:&error]
                               : [[SMAppService agentServiceWithPlistName:@"com.jargon.desktop.login.plist"] unregisterAndReturnError:&error];
        return success ? jargon_shell_login_status() : -1;
    }
    return 3;
}

// Recording pill: a genuine non-activating NSPanel (no WebView, no activation,
// no keyboard focus, never receives clicks). It shows scalar meter data and
// short status words only; never PCM or transcript text.
//
// Kinds (from Rust pill.rs PillView::native): 0 hidden, 1 starting, 2 listening,
// 3 transcribing, 4 inserted, 5 copied, 6 review, 7 cancelled, 8 error,
// 9 rewriting (a model is working; Prompt and Command only).
// Inserted is the one success state: Rust sends it only for a confirmed read paste,
// so it is the only kind that turns the bars green. Copied/Review/Error never do.
enum { PillHidden = 0, PillStarting, PillListening, PillTranscribing, PillInserted, PillCopied, PillReview, PillCancelled, PillError, PillRewriting };
// Modes (PillMode::native): the session's bar color.
enum { PillModeDictate = 0, PillModePrompt, PillModeCommand };
#define WAVE_BARS 13
#define WAVE_BAR_WIDTH 3.0
#define WAVE_BAR_GAP 2.5
#define WAVE_MAX_HEIGHT 24.0
#define WAVE_WIDTH (WAVE_BARS * WAVE_BAR_WIDTH + (WAVE_BARS - 1) * WAVE_BAR_GAP)
#define MARK_SIZE 14.0
#define MARK_GAP 10.0
enum { WaveStarting = 0, WaveListening, WaveTranscribing, WaveRewriting, WaveInserted };
#define WAVE_REST_HEIGHT WAVE_BAR_WIDTH
// Rewriting: a sine wave travels through the bar heights, one period every 1.2s.
#define REWRITE_PERIOD 1.2
#define REWRITE_MIN_HEIGHT 4.0
#define REWRITE_MAX_HEIGHT 16.0
#define REWRITE_STILL_HEIGHT 9.0
// Inserted: bars cross-fade to green while a short settle pulse lifts and drops them.
#define SUCCESS_FADE 0.18
#define SUCCESS_PULSE 0.36
#define SUCCESS_WINDOW 0.5

// Bar colors. The pill is always dark (its panel forces the dark appearance), so
// these are fixed sRGB values, not dynamic colors. They mirror the --pill-* tokens
// in src/tokens.css (the browser preview reads those): keep the two in step.
//   --pill-dictate #ffffff   --pill-prompt #0a84ff   --pill-command #ff9f0a
//   --pill-success #30d158   (--pill-clipping #ff453a: input clipping while listening)
static NSColor *pill_rgb(unsigned hex) {
    return [NSColor colorWithSRGBRed:((hex >> 16) & 0xff) / 255.0 green:((hex >> 8) & 0xff) / 255.0 blue:(hex & 0xff) / 255.0 alpha:1];
}
static NSColor *pill_mode_color(int mode) {
    static NSColor *colors[3];
    if (!colors[0]) { colors[PillModeDictate] = pill_rgb(0xffffff); colors[PillModePrompt] = pill_rgb(0x0a84ff); colors[PillModeCommand] = pill_rgb(0xff9f0a); }
    return colors[mode >= 0 && mode <= PillModeCommand ? mode : PillModeDictate];
}
static NSColor *pill_success_color(void) { static NSColor *c; if (!c) c = pill_rgb(0x30d158); return c; }
static NSColor *pill_clipping_color(void) { static NSColor *c; if (!c) c = pill_rgb(0xff453a); return c; }
static BOOL pill_kind_active(int kind) { return kind == PillStarting || kind == PillListening || kind == PillTranscribing || kind == PillRewriting; }
static BOOL pill_kind_flash(int kind) { return kind >= PillInserted && kind <= PillError; }

static BOOL reduce_motion(void);

@interface JargonNativeRecordingPanel : NSPanel
@end
@implementation JargonNativeRecordingPanel
- (BOOL)canBecomeKeyWindow { return NO; }
- (BOOL)canBecomeMainWindow { return NO; }
@end

// Live waveform, Wispr-style. Listening: bars react in place to the current
// level, mirrored from the center (center tallest), each with a short decay tail.
// Starting: the dots breathe together. Transcribing: a highlight sweeps across.
// Rewriting: a calm sine wave travels through the bar heights. Inserted: the bars
// cross-fade to green with a small settle pulse. The color is the session mode's.
@interface JargonWaveView : NSView {
@public
    CGFloat shown[WAVE_BARS];
    CGFloat smoothed;
    int mode;
    int tint;
    BOOL clipping;
    CFAbsoluteTime started;
    CFAbsoluteTime successAt;
}
@end
@implementation JargonWaveView
- (BOOL)isOpaque { return NO; }
- (NSView *)hitTest:(NSPoint)point { (void)point; return nil; }
- (void)drawRect:(NSRect)dirty {
    (void)dirty;
    NSColor *ink = clipping && mode == WaveListening ? pill_clipping_color() : pill_mode_color(tint);
    CGFloat x = round((NSWidth(self.bounds) - WAVE_WIDTH) / 2.0);
    CGFloat midY = NSMidY(self.bounds);
    CFAbsoluteTime now = CFAbsoluteTimeGetCurrent();
    CGFloat t = now - started;
    // System "Reduce motion": the decorative breath and sweep hold still. The
    // listening bars still follow the mic level, which is information.
    BOOL still = reduce_motion();
    CGFloat pulse = still ? 0.6 : 0.5 + 0.5 * sin(t * 2.0 * M_PI / 1.1 - M_PI / 2.0);   // 0..1, 1.1s breath
    CGFloat sweep = fmod(t / 1.3, 1.0) * 1.6 - 0.3;                         // -0.3 -> 1.3
    CGFloat mix = 0;   // 0 = mode color, 1 = success green
    if (mode == WaveInserted) {
        CGFloat k = still ? 1.0 : fmin(1.0, fmax(0.0, (now - successAt) / SUCCESS_FADE));
        mix = 1.0 - pow(1.0 - k, 3.0);
        ink = [ink blendedColorWithFraction:mix ofColor:pill_success_color()] ?: pill_success_color();
    }
    for (int i = 0; i < WAVE_BARS; i++) {
        CGFloat u = (CGFloat)i / (WAVE_BARS - 1);
        CGFloat alpha;
        if (mode == WaveListening) alpha = 0.72 + 0.28 * (1.0 - fabs(u - 0.5) * 2.0);
        else if (mode == WaveStarting) alpha = 0.25 + 0.4 * pulse;
        else if (mode == WaveRewriting) alpha = still ? 0.85 : 0.7 + 0.3 * fmin(1.0, fmax(0.0, (shown[i] - REWRITE_MIN_HEIGHT) / (REWRITE_MAX_HEIGHT - REWRITE_MIN_HEIGHT)));
        else if (mode == WaveInserted) alpha = 0.75 + 0.25 * mix;
        else if (still) alpha = 0.75;
        else { CGFloat d = (u - sweep) / 0.18; alpha = 0.35 + 0.65 * exp(-d * d); }
        CGFloat h = fmax(WAVE_BAR_WIDTH, shown[i]);
        NSRect bar = NSMakeRect(x + i * (WAVE_BAR_WIDTH + WAVE_BAR_GAP), round(midY - h / 2.0), WAVE_BAR_WIDTH, h);
        [[ink colorWithAlphaComponent:alpha] setFill];
        [[NSBezierPath bezierPathWithRoundedRect:bar xRadius:WAVE_BAR_WIDTH / 2.0 yRadius:WAVE_BAR_WIDTH / 2.0] fill];
    }
}
@end

// Capsule surface: HUD material, always dark (the panel forces the dark Aqua
// appearance, like Wispr Flow / Superwhisper), hairline edge.
@interface JargonPillSurface : NSVisualEffectView
@end
@implementation JargonPillSurface
- (NSView *)hitTest:(NSPoint)point { (void)point; return nil; }
- (void)viewDidChangeEffectiveAppearance {
    [super viewDidChangeEffectiveAppearance];
    [self.effectiveAppearance performAsCurrentDrawingAppearance:^{
        BOOL dark = [self.effectiveAppearance bestMatchFromAppearancesWithNames:@[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]] == NSAppearanceNameDarkAqua;
        self.layer.borderColor = [NSColor colorWithWhite:dark ? 1.0 : 0.0 alpha:dark ? 0.14 : 0.08].CGColor;
    }];
}
@end

static JargonNativeRecordingPanel *recordingPanel;
static NSView *pillStage;
static JargonPillSurface *pillSurface;
// Everything drawn on the capsule lives in this clip view: it tracks the
// surface's size (also while the width animates) and its rounded mask keeps a
// label inside the capsule even if AppKit drops the visual effect view's mask.
static NSView *pillContent;
static JargonWaveView *pillWave;
static NSImageView *pillMark, *pillIcon;
static NSTextField *pillLabel, *pillTimer;
static NSTimer *pillTimerTick;
static int currentKind, pillMode;
static NSUInteger pillHideToken;
static double meterLevel, meterElapsed;
static bool meterClipping;
static CFAbsoluteTime meterTime;
static NSString *contextLabel;

// Jargon brand colour (tokens.css --accent): forest in light, mint in dark.
static NSColor *brand_color(void) {
    static NSColor *color;
    if (!color) {
        color = [NSColor colorWithName:@"JargonBrand" dynamicProvider:^NSColor *(NSAppearance *appearance) {
            BOOL dark = [appearance bestMatchFromAppearancesWithNames:@[NSAppearanceNameAqua, NSAppearanceNameDarkAqua]] == NSAppearanceNameDarkAqua;
            return dark ? [NSColor colorWithSRGBRed:0xa6 / 255.0 green:0xd1 / 255.0 blue:0xba / 255.0 alpha:1]
                        : [NSColor colorWithSRGBRed:0x1c / 255.0 green:0x3d / 255.0 blue:0x33 / 255.0 alpha:1];
        }];
    }
    return color;
}
static BOOL reduce_motion(void) { return NSWorkspace.sharedWorkspace.accessibilityDisplayShouldReduceMotion; }
static CAMediaTimingFunction *ease_out(void) { return [CAMediaTimingFunction functionWithControlPoints:0.23 :1.0 :0.32 :1.0]; }
static NSRect pill_frame(CGFloat width) {
    return NSMakeRect(round((PANEL_WIDTH - width) / 2.0), PILL_MARGIN, width, PILL_HEIGHT);
}
// Scale about the pill's bottom center, so it grows up out of the Dock edge.
static CATransform3D pill_scale(CGFloat scale) {
    CGFloat px = PANEL_WIDTH / 2.0, py = PILL_MARGIN;
    return CATransform3DConcat(CATransform3DConcat(CATransform3DMakeTranslation(-px, -py, 0), CATransform3DMakeScale(scale, scale, 1)), CATransform3DMakeTranslation(px, py, 0));
}

static BOOL groupWarn;
// True only inside the width animation group: the mark, wave and icon then move
// in step with the capsule instead of snapping (the wave never jumps).
static BOOL pillLayoutAnimated;
static void pill_place(NSView *view, NSRect rect) {
    if (pillLayoutAnimated) view.animator.frame = rect; else view.frame = rect;
}
static void pill_place_group(BOOL warn);
static void sync_pill_timer(void);
// The Inserted color fade and settle pulse need frames for a moment, then stop.
static BOOL pill_success_animating(void) {
    return currentKind == PillInserted && pillWave && !pillWave.hidden && !reduce_motion()
        && CFAbsoluteTimeGetCurrent() - pillWave->successAt < SUCCESS_WINDOW;
}
// 30fps only while a visible pill is starting, listening, transcribing, rewriting
// or animating the Inserted transition.
static void pill_frame_tick(void) {
    JargonWaveView *wave = pillWave;
    if (!wave) return;
    BOOL live = currentKind == PillListening;
    BOOL rewriting = currentKind == PillRewriting;
    BOOL success = currentKind == PillInserted;
    CFAbsoluteTime now = CFAbsoluteTimeGetCurrent();
    double target = live && CFAbsoluteTimeGetCurrent() - meterTime <= 0.2 ? meterLevel : 0;
    wave->smoothed += (target - wave->smoothed) * (target > wave->smoothed ? 0.6 : 0.25);
    CGFloat t = CFAbsoluteTimeGetCurrent() - wave->started;
    CGFloat center = (WAVE_BARS - 1) / 2.0;
    for (int i = 0; i < WAVE_BARS; i++) {
        CGFloat goal = WAVE_BAR_WIDTH;
        CGFloat rate = 0;   // 0 = the listening rates below
        if (rewriting) {
            CGFloat u = (CGFloat)i / (WAVE_BARS - 1);
            CGFloat w = 0.5 + 0.5 * sin(2.0 * M_PI * (t / REWRITE_PERIOD - u));
            goal = reduce_motion() ? REWRITE_STILL_HEIGHT : REWRITE_MIN_HEIGHT + w * (REWRITE_MAX_HEIGHT - REWRITE_MIN_HEIGHT);
            rate = 0.4;
        } else if (success) {
            CGFloat d = fabs(i - center) / center;
            CGFloat envelope = 1.0 - 0.7 * pow(d, 1.4);
            CGFloat p = fmin(1.0, fmax(0.0, (now - wave->successAt) / SUCCESS_PULSE));
            CGFloat bump = reduce_motion() ? 0 : sin(M_PI * p);
            goal = WAVE_REST_HEIGHT + envelope * (4.0 + 10.0 * bump);
            rate = reduce_motion() ? 1.0 : 0.5;
        } else if (live) {
            // Mirrored: bars equidistant from center share envelope and wobble.
            CGFloat d = fabs(i - center) / center;
            CGFloat envelope = 1.0 - 0.7 * pow(d, 1.4);
            CGFloat wobble = reduce_motion() ? 1.0 : 0.72 + 0.28 * sin(t * (5.1 + 1.3 * d) + d * 4.0);
            goal = WAVE_BAR_WIDTH + pow(fmax(0, wave->smoothed), 0.6) * envelope * wobble * (WAVE_MAX_HEIGHT - WAVE_BAR_WIDTH);
        }
        // Fast rise, short tail on release.
        wave->shown[i] += (goal - wave->shown[i]) * (rate ?: (goal > wave->shown[i] ? 0.55 : 0.2));
    }
    wave->mode = live ? WaveListening : rewriting ? WaveRewriting : success ? WaveInserted : currentKind == PillStarting ? WaveStarting : WaveTranscribing;
    wave->tint = pillMode;
    wave->clipping = meterClipping;
    wave.needsDisplay = YES;
    // Last 20s before the 2:00 cap: the countdown takes the monogram's slot.
    BOOL warn = live && meterElapsed >= 100000;
    pillTimer.hidden = !warn;
    if (pill_kind_active(currentKind)) {
        pillMark.hidden = warn;
        if (warn != groupWarn && !pillWave.hidden) pill_place_group(warn);
    }
    if (warn) {
        NSInteger left = MAX(0, 120 - (NSInteger)(meterElapsed / 1000));
        pillTimer.stringValue = [NSString stringWithFormat:@"0:%02ld", (long)left];
    }
    // The last Inserted frame is drawn above; then the timer can stop.
    if (success && !pill_success_animating()) sync_pill_timer();
}
static void sync_pill_timer(void) {
    BOOL needed = recordingPanel.visible && (pill_kind_active(currentKind) || pill_success_animating());
    if (!needed) { [pillTimerTick invalidate]; pillTimerTick = nil; return; }
    if (pillTimerTick) return;
    pillTimerTick = [NSTimer timerWithTimeInterval:1.0 / 30.0 repeats:YES block:^(NSTimer *timer) { (void)timer; pill_frame_tick(); }];
    [NSRunLoop.mainRunLoop addTimer:pillTimerTick forMode:NSRunLoopCommonModes];
}

static NSTextField *pill_text(CGFloat size, NSFontWeight weight) {
    NSTextField *field = [NSTextField labelWithString:@""];
    field.font = [NSFont systemFontOfSize:size weight:weight];
    field.textColor = NSColor.labelColor;
    field.lineBreakMode = NSLineBreakByTruncatingTail;
    field.maximumNumberOfLines = 1;
    field.accessibilityElement = NO;
    [pillContent addSubview:field];
    return field;
}

bool jargon_shell_create_panel(const unsigned char *rgba, size_t length) {
    if (recordingPanel || !NSThread.isMainThread || length != 44 * 44 * 4) return false;
    recordingPanel = [[JargonNativeRecordingPanel alloc] initWithContentRect:NSMakeRect(0, 0, PANEL_WIDTH, PILL_HEIGHT + PILL_MARGIN * 2)
        styleMask:NSWindowStyleMaskBorderless | NSWindowStyleMaskNonactivatingPanel backing:NSBackingStoreBuffered defer:NO];
    recordingPanel.title = @"Jargon dictation";
    // Always a dark capsule, whatever the wallpaper or system theme: white bars stay
    // white, and the four bar colors read the same everywhere.
    recordingPanel.appearance = [NSAppearance appearanceNamed:NSAppearanceNameDarkAqua];
    recordingPanel.becomesKeyOnlyIfNeeded = YES;
    recordingPanel.floatingPanel = YES;
    // Set the level after floatingPanel: that setter resets it to the floating
    // level, which is below the Dock. The pill must draw over the Dock, the menu
    // bar and full-screen apps, wherever the Dock happens to be showing.
    recordingPanel.level = NSPopUpMenuWindowLevel;
    recordingPanel.hidesOnDeactivate = NO;
    recordingPanel.worksWhenModal = YES;
    recordingPanel.releasedWhenClosed = NO;
    recordingPanel.ignoresMouseEvents = YES;   // never intercepts a click; Escape cancels
    recordingPanel.hasShadow = YES;             // window-server shadow follows the capsule's alpha
    recordingPanel.opaque = NO;
    recordingPanel.backgroundColor = NSColor.clearColor;
    recordingPanel.animationBehavior = NSWindowAnimationBehaviorNone;
    recordingPanel.collectionBehavior = NSWindowCollectionBehaviorCanJoinAllSpaces | NSWindowCollectionBehaviorFullScreenAuxiliary | NSWindowCollectionBehaviorStationary | NSWindowCollectionBehaviorIgnoresCycle;

    pillStage = recordingPanel.contentView;
    pillStage.wantsLayer = YES;
    pillStage.layer.masksToBounds = NO;

    pillSurface = [[JargonPillSurface alloc] initWithFrame:pill_frame(PILL_ACTIVE_WIDTH)];
    pillSurface.material = NSVisualEffectMaterialHUDWindow;
    pillSurface.blendingMode = NSVisualEffectBlendingModeBehindWindow;
    pillSurface.state = NSVisualEffectStateActive;
    pillSurface.wantsLayer = YES;
    pillSurface.layer.cornerRadius = PILL_HEIGHT / 2.0;
    pillSurface.layer.cornerCurve = kCACornerCurveContinuous;
    pillSurface.layer.masksToBounds = YES;
    pillSurface.layer.borderWidth = 0.5;
    pillSurface.accessibilityElement = YES;
    pillSurface.accessibilityRole = NSAccessibilityStaticTextRole;
    [pillStage addSubview:pillSurface];
    [pillSurface viewDidChangeEffectiveAppearance];
    pillContent = [[NSView alloc] initWithFrame:pillSurface.bounds];
    pillContent.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    pillContent.wantsLayer = YES;
    pillContent.layer.cornerRadius = PILL_HEIGHT / 2.0;
    pillContent.layer.cornerCurve = kCACornerCurveContinuous;
    pillContent.layer.masksToBounds = YES;
    pillContent.accessibilityElement = NO;
    [pillSurface addSubview:pillContent];

    NSBitmapImageRep *bitmap = [[NSBitmapImageRep alloc] initWithBitmapDataPlanes:NULL pixelsWide:44 pixelsHigh:44 bitsPerSample:8 samplesPerPixel:4 hasAlpha:YES isPlanar:NO colorSpaceName:NSDeviceRGBColorSpace bytesPerRow:176 bitsPerPixel:32];
    memcpy(bitmap.bitmapData, rgba, length);
    NSImage *mark = [[NSImage alloc] initWithSize:NSMakeSize(44, 44)];
    [mark addRepresentation:bitmap]; mark.template = YES;
    pillMark = [NSImageView imageViewWithImage:mark];
    pillMark.imageScaling = NSImageScaleProportionallyUpOrDown;
    pillMark.contentTintColor = NSColor.secondaryLabelColor;
    pillMark.accessibilityElement = NO;
    [pillContent addSubview:pillMark];

    pillWave = [[JargonWaveView alloc] initWithFrame:NSZeroRect];
    pillWave.accessibilityElement = NO;
    [pillContent addSubview:pillWave];

    pillIcon = [NSImageView new];
    pillIcon.imageScaling = NSImageScaleProportionallyDown;
    pillIcon.symbolConfiguration = [NSImageSymbolConfiguration configurationWithPointSize:13 weight:NSFontWeightSemibold];
    pillIcon.accessibilityElement = NO;
    [pillContent addSubview:pillIcon];

    pillLabel = pill_text(12.5, NSFontWeightMedium);
    pillTimer = pill_text(11, NSFontWeightSemibold);
    pillTimer.font = [NSFont monospacedDigitSystemFontOfSize:11 weight:NSFontWeightSemibold];
    pillTimer.textColor = NSColor.systemOrangeColor;
    pillTimer.alignment = NSTextAlignmentCenter;
    currentKind = PillHidden;
    return true;
}

// Mark (or the 2:00 countdown) + wave are one group centered in the active pill.
static void pill_place_group(BOOL warn) {
    groupWarn = warn;
    CGFloat midY = PILL_HEIGHT / 2.0, slot = warn ? 30 : MARK_SIZE, gap = warn ? 6 : MARK_GAP;
    CGFloat groupX = round((PILL_ACTIVE_WIDTH - (slot + gap + WAVE_WIDTH)) / 2.0);
    pill_place(pillMark, NSMakeRect(groupX, round(midY - MARK_SIZE / 2.0), MARK_SIZE, MARK_SIZE));
    pill_place(pillTimer, NSMakeRect(groupX, round(midY - 7.5), slot, 15));
    pill_place(pillWave, NSMakeRect(groupX + slot + gap - 2, round(midY - 14), WAVE_WIDTH + 4, 28));
}

// Lay out the capsule's content for a kind and return its width.
// Grouped kinds (the active ones, and Inserted) share one mark + wave group so the
// wave never jumps when a session finishes; Inserted swaps the monogram for a check.
static CGFloat pill_layout(int kind, NSString *text) {
    // Static bars + a word; a rewriting label (a request carrying a screenshot) takes its place.
    BOOL working_label = kind == PillRewriting && reduce_motion() && !text.length;
    if (working_label) text = @"Working";
    BOOL active = pill_kind_active(kind);
    BOOL success = kind == PillInserted;
    BOOL grouped = active || success;
    BOOL starting_label = kind == PillStarting && text.length;
    BOOL trailing = working_label || ((success || kind == PillRewriting) && text.length);   // mark + wave + label
    CGFloat midY = PILL_HEIGHT / 2.0;
    // +4: the label cell is a little wider than the glyph run; without it a long label ellipsizes.
    CGFloat textWidth = ceil([text sizeWithAttributes:@{NSFontAttributeName: pillLabel.font}].width) + 4;
    CGFloat width;
    pillMark.hidden = !active;
    pillWave.hidden = !grouped || starting_label;
    pillIcon.hidden = active;
    pillLabel.hidden = !(starting_label || trailing || !grouped);
    pillTimer.hidden = YES;
    if (grouped) {
        if (trailing) {
            CGFloat waveX = 18 + MARK_SIZE + MARK_GAP;
            CGFloat labelX = waveX + WAVE_WIDTH + MARK_GAP;
            width = fmin(PILL_MAX_WIDTH, fmax(PILL_ACTIVE_WIDTH, labelX + textWidth + PILL_TEXT_INSET + 2));
            groupWarn = NO;
            NSRect mark = NSMakeRect(18, round(midY - MARK_SIZE / 2.0), MARK_SIZE, MARK_SIZE);
            pill_place(pillMark, mark);
            pill_place(pillTimer, mark);
            pill_place(pillWave, NSMakeRect(waveX - 2, round(midY - 14), WAVE_WIDTH + 4, 28));
            // Never wider than the room left inside the capsule's right inset.
            pillLabel.frame = NSMakeRect(labelX, round(midY - 8.5), fmax(0, width - labelX - PILL_TEXT_INSET), 17);
        } else {
            width = starting_label ? fmin(PILL_MAX_WIDTH, fmax(PILL_ACTIVE_WIDTH, 18 + MARK_SIZE + 9 + textWidth + PILL_TEXT_INSET + 2)) : PILL_ACTIVE_WIDTH;
            pill_place_group(NO);
            if (starting_label) {
                pill_place(pillMark, NSMakeRect(18, round(midY - MARK_SIZE / 2.0), MARK_SIZE, MARK_SIZE));
                pillLabel.frame = NSMakeRect(18 + MARK_SIZE + 9, round(midY - 8.5), fmax(0, width - 18 - MARK_SIZE - 9 - PILL_TEXT_INSET), 17);
            }
        }
        if (success) {
            pillIcon.image = [NSImage imageWithSystemSymbolName:@"checkmark" accessibilityDescription:nil];
            pillIcon.contentTintColor = pill_success_color();
            CGFloat markX = trailing || starting_label ? 18 : round((PILL_ACTIVE_WIDTH - (MARK_SIZE + MARK_GAP + WAVE_WIDTH)) / 2.0);
            pill_place(pillIcon, NSMakeRect(markX, round(midY - MARK_SIZE / 2.0), MARK_SIZE, MARK_SIZE));
        }
        pillLabel.textColor = success ? NSColor.labelColor : NSColor.secondaryLabelColor;
    } else {
        NSString *symbol = @"checkmark";
        NSColor *tint = NSColor.systemGreenColor;
        switch (kind) {
            case PillCopied: symbol = @"doc.on.clipboard"; tint = NSColor.labelColor; break;
            case PillReview: symbol = @"text.bubble"; tint = brand_color(); break;
            case PillCancelled: symbol = @"xmark"; tint = NSColor.secondaryLabelColor; break;
            case PillError: symbol = @"exclamationmark.triangle.fill"; tint = NSColor.systemOrangeColor; break;
            default: break;
        }
        pillIcon.image = [NSImage imageWithSystemSymbolName:symbol accessibilityDescription:nil];
        pillIcon.contentTintColor = tint;
        CGFloat iconWidth = 16, gap = 7;
        width = fmin(PILL_MAX_WIDTH, fmax(PILL_MIN_WIDTH, 18 + iconWidth + gap + textWidth + 20));
        CGFloat contentWidth = fmin(width - 18 - PILL_TEXT_INSET, iconWidth + gap + textWidth);
        CGFloat x = round((width - contentWidth) / 2.0);
        pillIcon.frame = NSMakeRect(x, round(midY - 8), iconWidth, 16);
        pillLabel.frame = NSMakeRect(x + iconWidth + gap, round(midY - 8.5), fmax(0, fmin(contentWidth - iconWidth - gap, width - PILL_TEXT_INSET - (x + iconWidth + gap))), 17);
        pillLabel.textColor = kind == PillCancelled ? NSColor.secondaryLabelColor : NSColor.labelColor;
    }
    pillLabel.stringValue = text ?: @"";
    return width;
}

static void pill_set_width(CGFloat width, BOOL animated) {
    NSRect frame = pill_frame(width);
    if (NSEqualRects(frame, pillSurface.frame)) return;
    if (!animated || reduce_motion()) {
        pillSurface.frame = frame;
        [recordingPanel invalidateShadow];
        return;
    }
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
        context.duration = 0.28;
        context.timingFunction = ease_out();
        context.allowsImplicitAnimation = YES;
        pillSurface.animator.frame = frame;
    } completionHandler:^{ [recordingPanel invalidateShadow]; }];
}

static void pill_fade_in_after(NSView *view, double delay) {
    if (view.hidden || reduce_motion()) { view.alphaValue = 1; return; }
    view.alphaValue = 0;
    void (^fade)(void) = ^{
        [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
            context.duration = 0.18;
            context.timingFunction = ease_out();
            view.animator.alphaValue = 1;
        }];
    };
    if (delay <= 0) fade();
    else dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(delay * NSEC_PER_SEC)), dispatch_get_main_queue(), fade);
}
static void pill_fade_in(NSView *view) { pill_fade_in_after(view, 0); }

static void pill_show(void) {
    pillHideToken++;
    BOOL appearing = !recordingPanel.visible;
    if (appearing) {
        jargon_shell_place_panel((__bridge void *)recordingPanel);
        recordingPanel.alphaValue = 0;
        [recordingPanel orderFrontRegardless];
    }
    [pillStage.layer removeAnimationForKey:@"sublayerTransform"];
    pillStage.layer.sublayerTransform = CATransform3DIdentity;
    if (!reduce_motion() && (appearing || recordingPanel.alphaValue < 1)) {
        // Enter: spring from 0.9 at the bottom edge; never from zero.
        CASpringAnimation *pop = [CASpringAnimation animationWithKeyPath:@"sublayerTransform"];
        pop.mass = 1; pop.stiffness = 420; pop.damping = 28;
        pop.fromValue = [NSValue valueWithCATransform3D:pill_scale(0.9)];
        pop.toValue = [NSValue valueWithCATransform3D:CATransform3DIdentity];
        pop.duration = pop.settlingDuration;
        [pillStage.layer addAnimation:pop forKey:@"sublayerTransform"];
        dispatch_after(dispatch_time(DISPATCH_TIME_NOW, (int64_t)(pop.duration * NSEC_PER_SEC)), dispatch_get_main_queue(), ^{ [recordingPanel invalidateShadow]; });
    }
    if (appearing) [recordingPanel invalidateShadow];
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
        context.duration = reduce_motion() ? 0.12 : 0.2;
        context.timingFunction = ease_out();
        recordingPanel.animator.alphaValue = 1;
    }];
}

static void pill_hide(BOOL animated) {
    NSUInteger token = ++pillHideToken;
    if (!recordingPanel.visible) return;
    if (!animated) {
        [pillStage.layer removeAllAnimations];
        pillStage.layer.sublayerTransform = CATransform3DIdentity;
        [recordingPanel orderOut:nil];
        recordingPanel.alphaValue = 1;
        return;
    }
    // Exit: quicker than the enter, slight shrink toward the Dock.
    CGFloat duration = 0.16;
    if (!reduce_motion()) {
        CABasicAnimation *shrink = [CABasicAnimation animationWithKeyPath:@"sublayerTransform"];
        shrink.fromValue = [NSValue valueWithCATransform3D:pillStage.layer.sublayerTransform];
        shrink.toValue = [NSValue valueWithCATransform3D:pill_scale(0.94)];
        shrink.duration = duration;
        shrink.timingFunction = ease_out();
        shrink.fillMode = kCAFillModeForwards;
        shrink.removedOnCompletion = NO;
        [pillStage.layer addAnimation:shrink forKey:@"sublayerTransform"];
    }
    [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
        context.duration = duration;
        context.timingFunction = ease_out();
        recordingPanel.animator.alphaValue = 0;
    } completionHandler:^{
        if (token != pillHideToken) return;   // shown again mid-exit
        [pillStage.layer removeAnimationForKey:@"sublayerTransform"];
        pillStage.layer.sublayerTransform = CATransform3DIdentity;
        [recordingPanel orderOut:nil];
        sync_pill_timer();
    }];
}

void jargon_shell_pill_render(int kind, int mode, const char *rawText) {
    if (!recordingPanel || kind < PillHidden || kind > PillRewriting) return;
    NSString *text = rawText ? [NSString stringWithUTF8String:rawText] ?: @"" : @"";
    int previous = currentKind;
    currentKind = kind;
    pillMode = mode >= PillModeDictate && mode <= PillModeCommand ? mode : PillModeDictate;
    if (kind == PillHidden) {
        pill_hide(YES);
        sync_pill_timer();
        return;
    }
    BOOL wasVisible = recordingPanel.visible && recordingPanel.alphaValue > 0.01 && previous != PillHidden;
    if (kind == PillListening && previous != PillListening) {
        pillWave->smoothed = 0; meterLevel = 0; meterElapsed = 0; meterClipping = false; meterTime = 0;
    }
    if (previous != kind) pillWave->started = CFAbsoluteTimeGetCurrent();
    if (kind == PillInserted && previous != kind) {
        // Fade the bars to green in step with the paste. If there were no bars on
        // screen (a late delivery), start green: nothing to cross-fade from.
        BOOL fromBars = wasVisible && pill_kind_active(previous);
        pillWave->successAt = CFAbsoluteTimeGetCurrent() - (fromBars ? 0 : 10);
        // No frames run for a late delivery: put the bars at rest now, not
        // halfway from whatever the previous session left behind.
        if (!fromBars) {
            CGFloat center = (WAVE_BARS - 1) / 2.0;
            for (int i = 0; i < WAVE_BARS; i++) pillWave->shown[i] = WAVE_REST_HEIGHT + 4.0 * (1.0 - 0.7 * pow(fabs(i - center) / center, 1.4));
        }
    }
    CGFloat before = NSWidth(pillSurface.frame);
    CGFloat width;
    if (wasVisible && !reduce_motion()) {
        // Capsule width and the mark/wave/icon positions animate in one group.
        __block CGFloat laidOut = before;
        [NSAnimationContext runAnimationGroup:^(NSAnimationContext *context) {
            context.duration = 0.28;
            context.timingFunction = ease_out();
            context.allowsImplicitAnimation = YES;
            pillLayoutAnimated = YES;
            laidOut = pill_layout(kind, text);
            pillLayoutAnimated = NO;
            NSRect frame = pill_frame(laidOut);
            if (!NSEqualRects(frame, pillSurface.frame)) pillSurface.animator.frame = frame;
        } completionHandler:^{ [recordingPanel invalidateShadow]; }];
        width = laidOut;
    } else {
        width = pill_layout(kind, text);
        pill_set_width(width, NO);
    }
    BOOL widening = wasVisible && width > before + 0.5;
    if (wasVisible && previous != kind) {
        // Words and glyphs cross-fade; the bars morph (listening -> dots) instead.
        // A label that needs a wider capsule waits until the capsule has grown, so
        // it is never seen running past the right edge mid-animation.
        pill_fade_in(pillIcon); pill_fade_in_after(pillLabel, widening && !reduce_motion() ? 0.2 : 0);
        // Coming from a flash that had no wave group, fade the group in.
        if (pill_kind_flash(previous) && previous != PillInserted) pill_fade_in(pillWave); else pillWave.alphaValue = 1;
        if (pill_kind_flash(previous)) pill_fade_in(pillMark); else pillMark.alphaValue = 1;
    } else {
        pillIcon.alphaValue = 1; pillLabel.alphaValue = 1; pillWave.alphaValue = 1; pillMark.alphaValue = 1;
    }
    if (kind == PillInserted && previous != kind && !reduce_motion()) {
        if (@available(macOS 14.0, *)) [pillIcon addSymbolEffect:[NSSymbolBounceEffect effect] options:[NSSymbolEffectOptions options] animated:YES];
    }
    NSString *spoken = kind == PillListening ? @"Listening" : kind == PillTranscribing ? @"Transcribing" : kind == PillRewriting ? (text.length ? [@"Working, " stringByAppendingString:text] : @"Working") : kind == PillInserted && !text.length ? @"Inserted" : kind == PillStarting && !text.length ? @"Starting microphone" : text;
    pillSurface.accessibilityLabel = spoken;
    pillSurface.accessibilityHelp = contextLabel;
    // Spoken for VoiceOver on every state change except Starting/Listening:
    // speech while the microphone is open could be captured into the
    // dictation, so those two stay silent (the label above is still readable on
    // demand). Transcribing is announced because capture has already stopped.
    if (previous != kind && kind >= PillTranscribing) {
        NSAccessibilityPriorityLevel priority = kind == PillError ? NSAccessibilityPriorityHigh : NSAccessibilityPriorityMedium;
        NSAccessibilityPostNotificationWithUserInfo(NSApp, NSAccessibilityAnnouncementRequestedNotification,
            @{NSAccessibilityAnnouncementKey: spoken, NSAccessibilityPriorityKey: @(priority)});
    }
    pill_frame_tick();
    pill_show();
    sync_pill_timer();
}
void jargon_shell_set_context_label(const char *value) {
    contextLabel = value ? [NSString stringWithUTF8String:value] : nil;
    if (pillSurface) pillSurface.accessibilityHelp = contextLabel.length ? contextLabel : nil;
}
void jargon_shell_update_meter(double level, double elapsed, bool clipping) {
    if (!recordingPanel || currentKind != PillListening || !isfinite(level) || !isfinite(elapsed)) return;
    meterLevel = fmax(0, fmin(1, level));
    meterElapsed = fmax(0, elapsed);
    meterClipping = clipping;
    meterTime = CFAbsoluteTimeGetCurrent();
}
// false: immediate hide (privacy reset, sleep, quit). true: re-show the current pill.
void jargon_shell_set_panel_visible(bool visible) {
    if (!recordingPanel) return;
    if (visible) {
        if (currentKind != PillHidden) pill_show();
    } else {
        currentKind = PillHidden;
        pill_hide(NO);
    }
    sync_pill_timer();
}
bool jargon_shell_panel_is_visible(void) { return recordingPanel && recordingPanel.visible; }
bool jargon_shell_panel_is_nonactivating(void) {
    return recordingPanel && !recordingPanel.canBecomeKeyWindow && !recordingPanel.canBecomeMainWindow && (recordingPanel.styleMask & NSWindowStyleMaskNonactivatingPanel);
}
void jargon_shell_destroy_panel(void) {
    [pillTimerTick invalidate]; pillTimerTick = nil;
    pillHideToken++;
    [recordingPanel orderOut:nil]; [recordingPanel close]; recordingPanel = nil; contextLabel = nil;
    pillStage = nil; pillSurface = nil; pillContent = nil; pillWave = nil; pillMark = nil; pillIcon = nil; pillLabel = nil; pillTimer = nil;
    currentKind = PillHidden;
}

// Metadata-only source binding for the pre-panel readable-text entry. Content
// extraction, sensitive-source policy and final source validation remain in brokers.
typedef struct { AXUIElementRef app; AXUIElementRef window; AXUIElementRef element; CFTypeRef document; pid_t pid; } JargonContextSource;
static bool context_attribute(AXUIElementRef element, CFStringRef name, CFTypeRef *out) {
    if (AXUIElementCopyAttributeValue(element, name, out) != kAXErrorSuccess || !*out) return false;
    if (!CFEqual(name, kAXDocumentAttribute) && CFGetTypeID(*out) != AXUIElementGetTypeID()) {
        CFRelease(*out); *out = NULL; return false;
    }
    return true;
}
void jargon_context_source_free(void *raw) {
    if (!raw) return;
    JargonContextSource *source = raw;
    if (source->app) CFRelease(source->app);
    if (source->window) CFRelease(source->window);
    if (source->element) CFRelease(source->element);
    if (source->document) CFRelease(source->document);
    free(source);
}
void *jargon_context_source_bind(void) {
    if (!AXIsProcessTrusted()) return NULL;
    AXUIElementRef system = AXUIElementCreateSystemWide();
    AXUIElementSetMessagingTimeout(system, 0.1);
    JargonContextSource *source = calloc(1, sizeof(JargonContextSource));
    if (!source) { CFRelease(system); return NULL; }
    bool valid = context_attribute(system, kAXFocusedApplicationAttribute, (CFTypeRef *)&source->app);
    CFRelease(system);
    if (valid) {
        AXUIElementSetMessagingTimeout(source->app, 0.1);
        valid = AXUIElementGetPid(source->app, &source->pid) == kAXErrorSuccess && source->pid != getpid()
            && context_attribute(source->app, kAXFocusedWindowAttribute, (CFTypeRef *)&source->window)
            && context_attribute(source->app, kAXFocusedUIElementAttribute, (CFTypeRef *)&source->element);
    }
    if (valid) {
        AXUIElementSetMessagingTimeout(source->window, 0.1);
        context_attribute(source->window, kAXDocumentAttribute, &source->document);
    }
    if (!valid) { jargon_context_source_free(source); return NULL; }
    return source;
}
bool jargon_context_source_current(void *raw) {
    if (!raw || !AXIsProcessTrusted()) return false;
    JargonContextSource *expected = raw;
    JargonContextSource *current = jargon_context_source_bind();
    if (!current) return false;
    bool same = expected->pid == current->pid && CFEqual(expected->app, current->app)
        && CFEqual(expected->window, current->window) && CFEqual(expected->element, current->element)
        && ((!expected->document && !current->document) || (expected->document && current->document && CFEqual(expected->document, current->document)));
    jargon_context_source_free(current);
    return same;
}
