// Jargon-owned bounded native insertion adapter. Never logs target or clipboard content.
#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <CoreGraphics/CoreGraphics.h>
#import <Carbon/Carbon.h>
#import <libproc.h>
#import <sys/sysctl.h>
#import <unistd.h>
#import <time.h>
#import <math.h>
#import <os/log.h>

// Numeric reason values are the private FFI mirror of types.rs::Reason.
enum { JI_OK=0, JI_PERMISSION=1, JI_UNAVAILABLE=2, JI_UNSUPPORTED=3, JI_EXECUTABLE=4, JI_SECURE=5, JI_READONLY=6, JI_INCOMPLETE=7, JI_CHANGED=8, JI_EXITED=9, JI_SELECTION=10, JI_UNQUALIFIED=11, JI_CLIP_UNSUPPORTED=12, JI_CLIP_CHANGED=13, JI_BUSY=14, JI_CANCELLED=15, JI_REJECTED=16, JI_DUPLICATE=17, JI_TEXT=18, JI_UNCONFIRMED=19, JI_MISMATCH=20, JI_NO_RECOVERY=21, JI_RECOVERY_CHANGED=22, JI_EXPIRED=23, JI_NATIVE=24, JI_ACTIVATION=25 };
typedef bool (*JargonGuard)(void *);
typedef struct { void *target; int reason; int adapter; bool selected; bool direct; unsigned char version[128]; unsigned char os_build[64]; } CaptureInfo;
typedef struct { int outcome; int reason; int restored; void *recovery; void *clipboard_recovery; } ResultInfo;
static ResultInfo result(int outcome,int reason) {return (ResultInfo){outcome,reason,-1,NULL,NULL};}
static const NSUInteger maxCharacters=65536;
static const NSUInteger maxClipboardBytes=4*1024*1024;
static NSString *const ownershipType=@"com.jargon.clipboard-owner";

static void onMain(void (^block)(void)) {if (NSThread.isMainThread) block(); else dispatch_sync(dispatch_get_main_queue(),block);}
static CFAbsoluteTime nativeNow(void) {struct timespec time;clock_gettime(CLOCK_MONOTONIC_RAW,&time);return time.tv_sec+time.tv_nsec/1000000000.0;}
static CFAbsoluteTime deadline(void) {return nativeNow()+0.75;}
static bool remaining(AXUIElementRef element,CFAbsoluteTime until) {
    CFTimeInterval left=until-nativeNow();
    return left>0 && AXUIElementSetMessagingTimeout(element,(float)left)==kAXErrorSuccess;
}
static id attribute(AXUIElementRef element,CFStringRef name,CFAbsoluteTime until) {
    if (!element || !remaining(element,until)) return nil;
    CFTypeRef value=NULL;
    if (AXUIElementCopyAttributeValue(element,name,&value)!=kAXErrorSuccess || !value) return nil;
    return CFBridgingRelease(value);
}
static bool settable(AXUIElementRef element,CFStringRef name,CFAbsoluteTime until) {
    Boolean yes=false;
    return remaining(element,until) && AXUIElementIsAttributeSettable(element,name,&yes)==kAXErrorSuccess && yes;
}
// 1 settable, 0 definitely not, -1 unknown (error or deadline).
static int settableState(AXUIElementRef element,CFStringRef name,CFAbsoluteTime until) {
    Boolean yes=false;
    if (!element || !remaining(element,until)) return -1;
    AXError error=AXUIElementIsAttributeSettable(element,name,&yes);
    if (error==kAXErrorSuccess) return yes ? 1 : 0;
    return error==kAXErrorAttributeUnsupported || error==kAXErrorNoValue ? 0 : -1;
}
// 1 has an element value, 0 definitely has none, -1 unknown (error or deadline).
static int presenceState(AXUIElementRef element,CFStringRef name,CFAbsoluteTime until) {
    if (!element || !remaining(element,until)) return -1;
    CFTypeRef value=NULL;
    AXError error=AXUIElementCopyAttributeValue(element,name,&value);
    if (error==kAXErrorSuccess) {
        bool present=value && CFGetTypeID(value)==AXUIElementGetTypeID();
        if (value) CFRelease(value);
        return present ? 1 : 0;
    }
    return error==kAXErrorAttributeUnsupported || error==kAXErrorNoValue ? 0 : -1;
}
static AXError setAttribute(AXUIElementRef element,CFStringRef name,CFTypeRef value,CFAbsoluteTime until) {
    if (!remaining(element,until)) return kAXErrorCannotComplete;
    return AXUIElementSetAttributeValue(element,name,value);
}
static AXUIElementRef element(id value) {
    return value && CFGetTypeID((__bridge CFTypeRef)value)==AXUIElementGetTypeID() ? (__bridge AXUIElementRef)value : NULL;
}
static NSString *string(id value) {return [value isKindOfClass:NSString.class] ? value : nil;}
static bool processBirth(pid_t pid,uint64_t *seconds,uint64_t *micros) {
    struct proc_bsdinfo info={0};
    if (proc_pidinfo(pid,PROC_PIDTBSDINFO,0,&info,sizeof(info))!=(int)sizeof(info)) return false;
    *seconds=info.pbi_start_tvsec; *micros=info.pbi_start_tvusec; return true;
}
static NSRunningApplication *frontApplication(void) {__block NSRunningApplication *app;onMain(^{app=NSWorkspace.sharedWorkspace.frontmostApplication;});return app;}
static bool rangeValue(id value,NSRange *output) {
    if (!value || CFGetTypeID((__bridge CFTypeRef)value)!=AXValueGetTypeID() || AXValueGetType((__bridge AXValueRef)value)!=kAXValueCFRangeType) return false;
    CFRange range;
    if (!AXValueGetValue((__bridge AXValueRef)value,kAXValueCFRangeType,&range) || range.location<0 || range.length<0) return false;
    if ((uint64_t)range.location>maxCharacters || (uint64_t)range.length>maxCharacters) return false;
    *output=NSMakeRange((NSUInteger)range.location,(NSUInteger)range.length);return true;
}
static bool safeRange(NSRange range,NSString *value) {return range.location<=value.length && range.length<=value.length-range.location;}

@interface JargonTargetProof:NSObject
@property(nonatomic,assign) AXUIElementRef app;
@property(nonatomic,assign) AXUIElementRef window;
@property(nonatomic,assign) AXUIElementRef field;
@property(nonatomic) pid_t pid;
@property(nonatomic) uint64_t birthSeconds;
@property(nonatomic) uint64_t birthMicros;
@property(nonatomic,copy) NSString *bundle;
@property(nonatomic,copy) NSString *document;
@property(nonatomic,copy) NSString *value;
@property(nonatomic) NSRange selection;
@property(nonatomic) BOOL direct;
@property(nonatomic) BOOL dispatched;
@end
@implementation JargonTargetProof
- (void)dealloc {if (_app) CFRelease(_app);if (_window) CFRelease(_window);if (_field) CFRelease(_field);}
@end
@interface JargonRecovery:NSObject
@property(nonatomic,strong) JargonTargetProof *proof;
@property(nonatomic,copy) NSString *expectedValue;
@property(nonatomic,copy) NSString *priorSelection;
@property(nonatomic) NSRange insertedRange;
@property(nonatomic) BOOL dispatched;
@end
@implementation JargonRecovery
@end

bool jargon_insertion_permission(bool request) {
    if (!request) return AXIsProcessTrusted();
    NSDictionary *options=@{(__bridge NSString *)kAXTrustedCheckOptionPrompt:@YES};
    return AXIsProcessTrustedWithOptions((__bridge CFDictionaryRef)options);
}
static int identity(JargonTargetProof *proof) {
    uint64_t seconds=0,micros=0;
    if (!processBirth(proof.pid,&seconds,&micros) || seconds!=proof.birthSeconds || micros!=proof.birthMicros) return JI_EXITED;
    NSRunningApplication *app=[NSRunningApplication runningApplicationWithProcessIdentifier:proof.pid];
    if (!app || app.terminated || ![app.bundleIdentifier isEqualToString:proof.bundle]) return JI_EXITED;
    return JI_OK;
}
static int inspectField(JargonTargetProof *proof,NSString **value,NSRange *selection,CFAbsoluteTime until) {
    NSString *role=string(attribute(proof.field,kAXRoleAttribute,until));
    NSString *subrole=string(attribute(proof.field,kAXSubroleAttribute,until));
    if ([subrole isEqualToString:(__bridge NSString *)kAXSecureTextFieldSubrole]) return JI_SECURE;
    if (![role isEqualToString:(__bridge NSString *)kAXTextAreaRole] && ![role isEqualToString:(__bridge NSString *)kAXTextFieldRole]) return JI_UNSUPPORTED;
    id enabled=attribute(proof.field,kAXEnabledAttribute,until);
    if (![enabled isKindOfClass:NSNumber.class] || ![enabled boolValue]) return JI_READONLY;
    proof.direct=settable(proof.field,kAXSelectedTextAttribute,until);
    // Selected range alone does not prove editability; read-only viewers also expose it.
    if (!proof.direct) return JI_READONLY;
    id window=attribute(proof.field,kAXWindowAttribute,until);
    if (!element(window) || !CFEqual(proof.window,element(window))) return JI_CHANGED;
    NSString *document=string(attribute(proof.window,kAXDocumentAttribute,until));
    if (!document.length || ![document isEqualToString:proof.document]) return JI_CHANGED;
    NSString *current=string(attribute(proof.field,kAXValueAttribute,until));
    NSRange range;
    if (!current || current.length>maxCharacters || !rangeValue(attribute(proof.field,kAXSelectedTextRangeAttribute,until),&range) || !safeRange(range,current)) return JI_INCOMPLETE;
    *value=current;*selection=range;return JI_OK;
}
static int currentFocus(JargonTargetProof *proof,CFAbsoluteTime until) {
    if (frontApplication().processIdentifier!=proof.pid) return JI_CHANGED;
    id window=attribute(proof.app,kAXFocusedWindowAttribute,until);
    id field=attribute(proof.app,kAXFocusedUIElementAttribute,until);
    return element(window) && element(field) && CFEqual(proof.window,element(window)) && CFEqual(proof.field,element(field)) ? JI_OK : JI_CHANGED;
}
static int validate(JargonTargetProof *proof,BOOL requireFocus,BOOL originalSelection,NSString *expected,CFAbsoluteTime until) {
    if (!AXIsProcessTrusted()) return JI_PERMISSION;
    int code=identity(proof);if (code) return code;
    NSString *value;NSRange selection;
    code=inspectField(proof,&value,&selection,until);if (code) return code;
    if (![value isEqualToString:expected] || (originalSelection && !NSEqualRanges(selection,proof.selection))) return JI_CHANGED;
    return requireFocus ? currentFocus(proof,until) : JI_OK;
}
static int explicitFocus(JargonTargetProof *proof) {
    int code=validate(proof,NO,YES,proof.value,deadline());if (code) return code;
    __block BOOL activated=NO;
    onMain(^{NSRunningApplication *app=[NSRunningApplication runningApplicationWithProcessIdentifier:proof.pid];activated=[app activateWithOptions:0];});
    if (!activated) return JI_ACTIVATION;
    CFAbsoluteTime until=deadline();
    if (remaining(proof.window,until)) AXUIElementPerformAction(proof.window,kAXRaiseAction);
    setAttribute(proof.field,kAXFocusedAttribute,kCFBooleanTrue,until);
    do {code=validate(proof,YES,YES,proof.value,until);if (!code) return JI_OK;if (code!=JI_CHANGED) return code;usleep(10000);} while (nativeNow()<until);
    return JI_ACTIVATION;
}
static void writeUTF8(NSString *value,unsigned char *buffer,size_t size) {
    if (!size) return;
    const char *text=value.UTF8String ?: "";
    strlcpy((char *)buffer,text,size);
}
typedef bool (*JargonTargetAdmission)(void *,int,const char *,const char *);
void jargon_insertion_capture(JargonTargetAdmission admit,void *context,CaptureInfo *output) {
    @autoreleasepool {
        if (!output) return;memset(output,0,sizeof(*output));
        if (!AXIsProcessTrusted()){output->reason=JI_PERMISSION;return;}
        NSRunningApplication *running=frontApplication();
        NSString *bundle=running.bundleIdentifier;
        if (!running || running.terminated || running.processIdentifier==getpid()){output->reason=JI_UNAVAILABLE;return;}
        NSSet *executable=[NSSet setWithArray:@[@"com.apple.Terminal",@"com.googlecode.iterm2",@"dev.warp.Warp-Stable",@"com.mitchellh.ghostty"]];
        if ([executable containsObject:bundle ?: @""]){output->reason=JI_EXECUTABLE;return;}
        int adapter=[bundle isEqualToString:@"com.apple.TextEdit"] ? 1 : 0;
#ifdef JARGON_INSERTION_FIXTURE
        if ([bundle isEqualToString:@"com.jargon.insertion-fixture"]) adapter=2;
#endif
        if (!adapter){output->reason=JI_UNSUPPORTED;return;}
        NSString *version=running.bundleURL ? string([[NSBundle bundleWithURL:running.bundleURL] objectForInfoDictionaryKey:@"CFBundleShortVersionString"]) : nil;
        const char *versionBytes=version.UTF8String;
        char osbuild[64]={0};size_t length=sizeof(osbuild);
        if (!versionBytes || !versionBytes[0] || strlen(versionBytes)>=sizeof(output->version) ||
            sysctlbyname("kern.osversion",osbuild,&length,NULL,0)!=0 || length==0 || length>=sizeof(osbuild)) {
            output->reason=JI_INCOMPLETE;return;
        }
        if (!admit || !admit(context,adapter,versionBytes,osbuild)) {output->reason=JI_UNQUALIFIED;return;}
        JargonTargetProof *proof=[JargonTargetProof new];proof.pid=running.processIdentifier;proof.bundle=bundle;
        uint64_t seconds,micros;
        if (!processBirth(proof.pid,&seconds,&micros)){output->reason=JI_EXITED;return;}
        proof.birthSeconds=seconds;proof.birthMicros=micros;proof.app=AXUIElementCreateApplication(proof.pid);
        CFAbsoluteTime until=deadline();
        id window=attribute(proof.app,kAXFocusedWindowAttribute,until);
        id field=attribute(proof.app,kAXFocusedUIElementAttribute,until);
        if (!element(window) || !element(field)){output->reason=JI_INCOMPLETE;return;}
        proof.window=(AXUIElementRef)CFRetain(element(window));proof.field=(AXUIElementRef)CFRetain(element(field));
        proof.document=string(attribute(proof.window,kAXDocumentAttribute,until));
        // Initial TextEdit admission is only a named plain .txt document. Untitled,
        // browser, rich-text, terminal and unknown document identities remain Copy-only.
        NSURL *documentURL=[NSURL URLWithString:proof.document ?: @""];
        if (!proof.document.length || (adapter==1 && ![documentURL.pathExtension.lowercaseString isEqualToString:@"txt"])) {output->reason=JI_INCOMPLETE;return;}
        NSString *value;NSRange selection;int code=inspectField(proof,&value,&selection,until);
        if (code){output->reason=code;return;}
        if (currentFocus(proof,until)){output->reason=JI_CHANGED;return;}
        proof.value=value;proof.selection=selection;
        writeUTF8(version,output->version,sizeof(output->version));strlcpy((char *)output->os_build,osbuild,sizeof(output->os_build));
        output->adapter=adapter;output->selected=selection.length>0;output->direct=proof.direct;
        output->target=(void *)CFBridgingRetain(proof);
    }
}
// Read-only context has its own closed FFI. It never exports JargonTargetProof,
// enters dispatch, or uses AXValue/the replacement preview/clipboard.
typedef bool (*JargonSourceAdmission)(void *,const char *,const char *,const char *);
typedef struct {
    char *text; int reason; unsigned char source_app[128]; unsigned char document_label[1025];
    uint32_t start; uint32_t length; bool truncated; bool has_bounds; double bounds[4];
} SelectionInfo;
static NSRunningApplication *contextFront(CFAbsoluteTime until) {
    if (nativeNow()>=until) return nil;
    if (NSThread.isMainThread) return NSWorkspace.sharedWorkspace.frontmostApplication;
    __block NSRunningApplication *app=nil;
    dispatch_semaphore_t ready=dispatch_semaphore_create(0);
    dispatch_async(dispatch_get_main_queue(),^{
        if (nativeNow()<until) app=NSWorkspace.sharedWorkspace.frontmostApplication;
        dispatch_semaphore_signal(ready);
    });
    int64_t nanos=(int64_t)(MAX(0,until-nativeNow())*NSEC_PER_SEC);
    if(dispatch_semaphore_wait(ready,dispatch_time(DISPATCH_TIME_NOW,nanos)))return nil;
    return app;
}
static id contextAttribute(AXUIElementRef element,CFStringRef name,CFAbsoluteTime until,JargonGuard guard,void *context) {
    return guard(context) ? attribute(element,name,until) : nil;
}
static id contextParameter(AXUIElementRef element,CFStringRef name,CFTypeRef parameter,CFAbsoluteTime until,JargonGuard guard,void *context) {
    if(!guard(context) || !remaining(element,until))return nil;
    CFTypeRef value=NULL;
    if(AXUIElementCopyParameterizedAttributeValue(element,name,parameter,&value)!=kAXErrorSuccess || !value)return nil;
    return CFBridgingRelease(value);
}
static int contextFocus(JargonTargetProof *proof,CFAbsoluteTime until,JargonGuard guard,void *context) {
    if(!guard(context))return 8;
    NSRunningApplication *front=contextFront(until);
    if(!front)return nativeNow()>=until ? 7 : 4;
    if(front.processIdentifier!=proof.pid || identity(proof)!=JI_OK)return 4;
    id window=contextAttribute(proof.app,kAXFocusedWindowAttribute,until,guard,context);
    id field=contextAttribute(proof.app,kAXFocusedUIElementAttribute,until,guard,context);
    return element(window) && element(field) && CFEqual(proof.window,element(window)) && CFEqual(proof.field,element(field)) ? 0 : 4;
}
static BOOL contextSameDocument(NSString *a,NSString *b) {return (!a.length && !b.length) || [a isEqualToString:b];}
// Any focused element of an admitted app is a source, except secure text. Returns 0 with
// *ranged=YES when a bounded AXSelectedTextRange exists, 0 with *ranged=NO when only the
// AXSelectedText attribute can answer, or a refusal code.
static int contextField(JargonTargetProof *proof,NSRange *selection,BOOL *ranged,CFAbsoluteTime until,JargonGuard guard,void *context) {
    NSString *subrole=string(contextAttribute(proof.field,kAXSubroleAttribute,until,guard,context));
    if([subrole isEqualToString:(__bridge NSString *)kAXSecureTextFieldSubrole])return 3;
    // A password field anywhere holds secure input; never read around it.
    if(IsSecureEventInputEnabled())return 3;
    bool flag=false;id protected=contextAttribute(proof.field,CFSTR("AXProtectedContent"),until,guard,context);
    if([protected isKindOfClass:NSNumber.class] && (flag=[protected boolValue]))return 3;
    id window=contextAttribute(proof.field,kAXWindowAttribute,until,guard,context);
    NSString *document=string(contextAttribute(proof.window,kAXDocumentAttribute,until,guard,context));
    // Menus, sheets and some web content report no owning window; the focus recheck still binds the app/window/element.
    if((element(window) && !CFEqual(proof.window,element(window))) || !contextSameDocument(document,proof.document))return 4;
    *ranged=rangeValue(contextAttribute(proof.field,kAXSelectedTextRangeAttribute,until,guard,context),selection);
    return !*ranged && nativeNow()>=until ? 7 : 0;
}
static NSString *contextBoundedText(NSString *selected,BOOL cut) {
    if(cut && selected.length)selected=[selected substringToIndex:[selected rangeOfComposedCharacterSequenceAtIndex:selected.length-1].location];
    __block NSMutableString *bounded=[NSMutableString string];__block NSUInteger bytes=0;
    [selected enumerateSubstringsInRange:NSMakeRange(0,selected.length) options:NSStringEnumerationByComposedCharacterSequences usingBlock:^(NSString *piece,NSRange part,NSRange enclosing,BOOL *stop){
        (void)part;(void)enclosing;NSUInteger size=[piece lengthOfBytesUsingEncoding:NSUTF8StringEncoding];
        if(size>12288-bytes){*stop=YES;return;}[bounded appendString:piece];bytes+=size;
    }];
    if(!bounded.length || !bounded.UTF8String || strlen(bounded.UTF8String)!=bytes)return nil;
    return bounded;
}
#ifdef JARGON_INSERTION_FIXTURE
char *jargon_context_bounded_fixture(const char *text,bool cut) {
    @autoreleasepool {NSString *bounded=contextBoundedText(text ? [NSString stringWithUTF8String:text] : nil,cut);return bounded ? strdup(bounded.UTF8String) : NULL;}
}
#endif
void jargon_context_selection_capture(JargonGuard guard,JargonSourceAdmission admit,void *context,SelectionInfo *output) {
    @autoreleasepool {
        if(!output)return;memset(output,0,sizeof(*output));
        if(!guard || !admit || !guard(context)){output->reason=8;return;}
        CFAbsoluteTime until=deadline();
        if(!AXIsProcessTrusted()){output->reason=1;return;}
        NSRunningApplication *running=contextFront(until);
        NSString *bundle=running.bundleIdentifier;
        if(!running || running.terminated || running.processIdentifier==getpid()){output->reason=nativeNow()>=until ? 7 : 2;return;}
        // Unidentifiable processes are never a source; the Rust policy owns the allow/deny decision.
        if(!bundle.length){output->reason=2;return;}
        NSString *version=running.bundleURL ? string([[NSBundle bundleWithURL:running.bundleURL] objectForInfoDictionaryKey:@"CFBundleShortVersionString"]) : nil;
        if(!version.length)version=@"unversioned";
        char osbuild[64]={0};size_t oslength=sizeof(osbuild);
        if(sysctlbyname("kern.osversion",osbuild,&oslength,NULL,0) || !admit(context,bundle.UTF8String,version.UTF8String,osbuild)){output->reason=2;return;}
        JargonTargetProof *proof=[JargonTargetProof new];proof.pid=running.processIdentifier;proof.bundle=bundle;
        uint64_t seconds,micros;
        if(!processBirth(proof.pid,&seconds,&micros)){output->reason=4;return;}
        proof.birthSeconds=seconds;proof.birthMicros=micros;proof.app=AXUIElementCreateApplication(proof.pid);
        id window=contextAttribute(proof.app,kAXFocusedWindowAttribute,until,guard,context);
        id field=contextAttribute(proof.app,kAXFocusedUIElementAttribute,until,guard,context);
        if(!element(window) || !element(field)){output->reason=nativeNow()>=until ? 7 : 6;return;}
        proof.window=(AXUIElementRef)CFRetain(element(window));proof.field=(AXUIElementRef)CFRetain(element(field));
        proof.document=string(contextAttribute(proof.window,kAXDocumentAttribute,until,guard,context));
        NSURL *documentURL=proof.document.length ? [NSURL URLWithString:proof.document] : nil;
        NSString *documentLabel=documentURL.isFileURL && documentURL.lastPathComponent.length ? documentURL.lastPathComponent : @"Selected text";
        if([documentLabel lengthOfBytesUsingEncoding:NSUTF8StringEncoding]>1024)documentLabel=@"Selected text";
        NSRange selection=NSMakeRange(0,0);BOOL ranged=NO;int code=contextField(proof,&selection,&ranged,until,guard,context);
        if(code){output->reason=code;return;}
        if((code=contextFocus(proof,until,guard,context))){output->reason=code;return;}
        NSString *selected=nil;id bounds=nil;BOOL cut=NO;NSRange observed=selection;
        if(ranged && selection.length){
            // Bound the requested substring BEFORE reading. Never fetch a huge full selection.
            NSRange requested=NSMakeRange(selection.location,MIN(selection.length,4096));
            CFRange cfRange=CFRangeMake((CFIndex)requested.location,(CFIndex)requested.length);
            AXValueRef range=AXValueCreate(kAXValueCFRangeType,&cfRange);
            if(!range){output->reason=6;return;}
            selected=string(contextParameter(proof.field,kAXStringForRangeParameterizedAttribute,range,until,guard,context));
            bounds=contextParameter(proof.field,kAXBoundsForRangeParameterizedAttribute,range,until,guard,context);
            CFRelease(range);
            if(selected && selected.length!=requested.length)selected=nil;
            cut=requested.length<selection.length;
        }
        if(!selected){
            // Web views and many custom controls only answer AXSelectedText. It cannot be
            // bounded before retrieval, so it is cut to the same 4096 units immediately.
            NSString *whole=string(contextAttribute(proof.field,kAXSelectedTextAttribute,until,guard,context));
            if(!whole){output->reason=nativeNow()>=until ? 7 : 6;return;}
            if(!whole.length){output->reason=5;return;}
            cut=whole.length>4096;
            selected=cut ? [whole substringToIndex:4096] : whole;
            selection=NSMakeRange(0,whole.length);
        }
        // A bounded substring can end inside an arbitrarily long combining cluster.
        // Discard its last cluster when truncated rather than expose a partial one.
        NSString *bounded=contextBoundedText(selected,cut);
        NSRange after=NSMakeRange(0,0);BOOL afterRanged=NO;code=contextField(proof,&after,&afterRanged,until,guard,context);
        if(!code && ranged && (!afterRanged || !NSEqualRanges(observed,after)))code=4;
        if(!code)code=contextFocus(proof,until,guard,context);
        if(!guard(context))code=8;else if(nativeNow()>=until)code=7;
        if(code){output->reason=code;return;}
        if(!bounded){output->reason=6;return;}
        output->start=(uint32_t)selection.location;output->length=(uint32_t)selection.length;
        output->truncated=cut || bounded.length<selection.length;
        if(bounds && CFGetTypeID((__bridge CFTypeRef)bounds)==AXValueGetTypeID() && AXValueGetType((__bridge AXValueRef)bounds)==kAXValueCGRectType){
            CGRect rect;if(AXValueGetValue((__bridge AXValueRef)bounds,kAXValueCGRectType,&rect) && isfinite(rect.origin.x) && isfinite(rect.origin.y) && isfinite(rect.size.width) && isfinite(rect.size.height) && rect.size.width>=0 && rect.size.height>=0){
                output->has_bounds=true;output->bounds[0]=rect.origin.x;output->bounds[1]=rect.origin.y;output->bounds[2]=rect.size.width;output->bounds[3]=rect.size.height;
            }
        }
        NSString *appLabel=running.localizedName.length ? running.localizedName : @"Focused app";
        if([appLabel lengthOfBytesUsingEncoding:NSUTF8StringEncoding]>120)appLabel=@"Focused app";
        writeUTF8(appLabel,output->source_app,sizeof(output->source_app));
        writeUTF8(documentLabel,output->document_label,sizeof(output->document_label));
        output->text=strdup(bounded.UTF8String);
    }
}
char *jargon_insertion_selection_preview(void *raw,uint64_t *length,bool *truncated) {
    @autoreleasepool {
        JargonTargetProof *proof=(__bridge JargonTargetProof *)raw;
        if(!proof || !length || !truncated || !safeRange(proof.selection,proof.value))return NULL;
        *length=proof.selection.length;*truncated=proof.selection.length>512;
        NSString *selected=[proof.value substringWithRange:proof.selection];
        NSRange preview=NSMakeRange(0,MIN(selected.length,512));
        if(preview.length)preview=[selected rangeOfComposedCharacterSequencesForRange:preview];
        return strdup([[selected substringWithRange:preview] UTF8String] ?: "");
    }
}
void jargon_insertion_release_string(char *text){if(text){volatile unsigned char *bytes=(volatile unsigned char *)text;size_t count=strlen(text);while(count--)*bytes++=0;free(text);}}
void jargon_insertion_release_target(void *target){if (target){id released=CFBridgingRelease(target);(void)released;}}
void jargon_insertion_release_recovery(void *recovery){if (recovery){id released=CFBridgingRelease(recovery);(void)released;}}

@interface JargonClipboardLease:NSObject
@property(nonatomic,strong) NSArray<NSPasteboardItem *> *saved;
@property(nonatomic,copy) NSData *marker;
@property(nonatomic,copy) NSData *payload;
@property(nonatomic) NSInteger savedCount;
@property(nonatomic) NSInteger ownedCount;
@end
@implementation JargonClipboardLease
@end
static bool ownsClipboard(NSPasteboard *pasteboard,JargonClipboardLease *lease) {
    return pasteboard.changeCount==lease.ownedCount && [[pasteboard dataForType:ownershipType] isEqualToData:lease.marker] && [[pasteboard dataForType:NSPasteboardTypeString] isEqualToData:lease.payload];
}
static int leaseClipboardOn(NSPasteboard *pasteboard,NSString *text,JargonClipboardLease **output) {
    __block int code=JI_OK;__block JargonClipboardLease *lease;
    onMain(^{
        NSInteger count=pasteboard.changeCount;NSArray<NSPasteboardItem *> *items=pasteboard.pasteboardItems;
        if (items.count>16){code=JI_CLIP_UNSUPPORTED;return;}
        NSSet *allowed=[NSSet setWithArray:@[NSPasteboardTypeString,NSPasteboardTypeRTF,NSPasteboardTypeHTML,NSPasteboardTypePNG,NSPasteboardTypeTIFF,
            // AppKit synthesizes these standard aliases for ordinary eager text/RTF.
            // Preserve every advertised representation; do not silently omit aliases.
            @"NSStringPboardType",@"NeXT Rich Text Format v1.0 pasteboard type",
            @"public.utf16-external-plain-text",@"CorePasteboardFlavorType 0x75743136"]];
        NSMutableArray *copies=[NSMutableArray array];NSUInteger total=0;
        for (NSPasteboardItem *item in items) {
            if (!item.types.count || item.types.count>16){code=JI_CLIP_UNSUPPORTED;return;}
            NSPasteboardItem *copy=[NSPasteboardItem new];
            for (NSString *type in item.types) {
                if (![allowed containsObject:type]){code=JI_CLIP_UNSUPPORTED;return;}
                NSData *data=[item dataForType:type];
                if (!data || data.length>maxClipboardBytes-total){code=JI_CLIP_UNSUPPORTED;return;}
                total+=data.length;if (![copy setData:data forType:type]){code=JI_CLIP_UNSUPPORTED;return;}
            }
            [copies addObject:copy];
        }
        if (pasteboard.changeCount!=count){code=JI_CLIP_CHANGED;return;}
        lease=[JargonClipboardLease new];lease.saved=copies;lease.savedCount=count;
        lease.marker=[NSUUID.UUID.UUIDString dataUsingEncoding:NSUTF8StringEncoding];lease.payload=[text dataUsingEncoding:NSUTF8StringEncoding];
        NSPasteboardItem *item=[NSPasteboardItem new];[item setData:lease.marker forType:ownershipType];[item setData:lease.payload forType:NSPasteboardTypeString];
        NSInteger cleared=[pasteboard clearContents];
        if (pasteboard.changeCount!=cleared){code=JI_CLIP_CHANGED;return;}
        if (![pasteboard writeObjects:@[item]]){
            // Restore only the still-owned empty pasteboard; never overwrite a newer copy.
            if (pasteboard.changeCount==cleared){[pasteboard writeObjects:copies];}
            code=JI_NATIVE;return;
        }
        lease.ownedCount=pasteboard.changeCount;
        if (!ownsClipboard(pasteboard,lease)){code=JI_CLIP_CHANGED;return;}
    });
    if (!code) *output=lease;return code;
}
static bool clipboardStillOwned(JargonClipboardLease *lease) {__block BOOL owns=NO;onMain(^{owns=ownsClipboard(NSPasteboard.generalPasteboard,lease);});return owns;}
static bool restoreClipboardOn(NSPasteboard *pasteboard,JargonClipboardLease *lease) {
    __block BOOL restored=NO;
    onMain(^{if (!ownsClipboard(pasteboard,lease))return;NSInteger count=[pasteboard clearContents];if (pasteboard.changeCount!=count)return;restored=lease.saved.count ? [pasteboard writeObjects:lease.saved] : YES;});
    return restored;
}
static int leaseClipboard(NSString *text,JargonClipboardLease **output) {
    __block NSPasteboard *board;onMain(^{board=NSPasteboard.generalPasteboard;});return leaseClipboardOn(board,text,output);
}
static bool restoreClipboard(JargonClipboardLease *lease) {
    __block NSPasteboard *board;onMain(^{board=NSPasteboard.generalPasteboard;});return restoreClipboardOn(board,lease);
}
// Layout-aware Cmd+V (ported from Handy's input.rs): find the physical key that the
// layout turns into "v" while Command is held, so Dvorak and AZERTY paste correctly.
// Command matters: "Dvorak - QWERTY Cmd" and non-Latin layouts map Cmd shortcuts to
// ANSI positions. Falls back to kVK_ANSI_V when the layout exposes no Unicode data.
static CGKeyCode commandVKeyCodeIn(TISInputSourceRef source) {
    if (!source)return kVK_ANSI_V;
    CFDataRef data=(CFDataRef)TISGetInputSourceProperty(source,kTISPropertyUnicodeKeyLayoutData);
    const UCKeyboardLayout *layout=data ? (const UCKeyboardLayout *)CFDataGetBytePtr(data) : NULL;
    if (!layout)return kVK_ANSI_V;
    UInt32 kbdType=LMGetKbdType();
    for (UInt16 code=0;code<128;code++) {
        UInt32 dead=0;UniChar chars[4];UniCharCount length=0;
        OSStatus status=UCKeyTranslate(layout,code,kUCKeyActionDisplay,(cmdKey>>8)&0xFF,kbdType,
            kUCKeyTranslateNoDeadKeysMask,&dead,4,&length,chars);
        if (status==noErr && length==1 && chars[0]=='v')return code;
    }
    return kVK_ANSI_V;
}
// TIS must run on the main thread.
static CGKeyCode commandVKeyCode(void) {
    __block CGKeyCode code=kVK_ANSI_V;
    onMain(^{TISInputSourceRef source=TISCopyCurrentKeyboardLayoutInputSource();code=commandVKeyCodeIn(source);if(source)CFRelease(source);});
    return code;
}
// Test hook: resolve Cmd+V for an installed layout by input source id; -1 if not installed.
int jargon_insertion_command_v_keycode_for(const char *sourceId) {
    @autoreleasepool {
        NSString *wanted=sourceId ? [NSString stringWithUTF8String:sourceId] : nil;if(!wanted)return -1;
        NSDictionary *filter=@{(__bridge NSString *)kTISPropertyInputSourceID:wanted};
        CFArrayRef list=TISCreateInputSourceList((__bridge CFDictionaryRef)filter,true);
        int code=-1;
        if (list && CFArrayGetCount(list)>0)code=commandVKeyCodeIn((TISInputSourceRef)CFArrayGetValueAtIndex(list,0));
        if (list)CFRelease(list);
        return code;
    }
}
static bool pasteOnce(pid_t pid) {
    CGKeyCode v=commandVKeyCode();
    CGEventSourceRef source=CGEventSourceCreate(kCGEventSourceStatePrivate);
    if (!source)return false;
    CGEventRef down=CGEventCreateKeyboardEvent(source,v,true),up=CGEventCreateKeyboardEvent(source,v,false);
    if (!down || !up){if(down)CFRelease(down);if(up)CFRelease(up);CFRelease(source);return false;}
    CGEventSetFlags(down,kCGEventFlagMaskCommand);CGEventSetFlags(up,kCGEventFlagMaskCommand);
    CGEventPostToPid(pid,down);CGEventPostToPid(pid,up);CFRelease(down);CFRelease(up);CFRelease(source);return true;
}
static bool readback(JargonTargetProof *proof,NSString *expected) {
    CFAbsoluteTime until=deadline();
    do {
        if (identity(proof))return false;
        NSString *value;NSRange range;
        if (!inspectField(proof,&value,&range,until) && [value isEqualToString:expected])return true;
        usleep(10000);
    } while (nativeNow()<until);
    return false;
}
ResultInfo jargon_insertion_dispatch(void *raw,const char *utf8,bool replace,bool returnFocus,bool clipboard,JargonGuard guard,void *context) {
    @autoreleasepool {
        JargonTargetProof *proof=(__bridge JargonTargetProof *)raw;
        if (!proof)return result(0,JI_UNAVAILABLE);if (proof.dispatched)return result(0,JI_DUPLICATE);
        NSString *text=utf8 ? [NSString stringWithUTF8String:utf8] : nil;
        if (!text.length || text.length>maxCharacters || !safeRange(proof.selection,proof.value))return result(0,JI_TEXT);
        if (proof.selection.length && !replace)return result(0,JI_SELECTION);
        int code=returnFocus ? explicitFocus(proof) : validate(proof,YES,YES,proof.value,deadline());
        if (code)return result(0,code);
        NSString *expected=[proof.value stringByReplacingCharactersInRange:proof.selection withString:text];
        if (expected.length>maxCharacters)return result(0,JI_TEXT);
        JargonClipboardLease *lease=nil;
        if (clipboard){code=leaseClipboard(text,&lease);if(code)return result(0,code);}
        code=validate(proof,YES,YES,proof.value,deadline());
        if (!code && lease && !clipboardStillOwned(lease))code=JI_CLIP_CHANGED;
        if (code){ResultInfo out=result(0,code);if(lease)out.restored=restoreClipboard(lease);return out;}
        if (!guard || !guard(context)){ResultInfo out=result(0,JI_REJECTED);if(lease)out.restored=restoreClipboard(lease);return out;}
        proof.dispatched=YES;
        // The authorization boundary above is the dispatch linearization point.
        // Never Return, auto-submit, fall through to another strategy or retry a write.
        BOOL sent=clipboard ? pasteOnce(proof.pid) : setAttribute(proof.field,kAXSelectedTextAttribute,(__bridge CFStringRef)text,deadline())==kAXErrorSuccess;
        BOOL verified=readback(proof,expected) && (![expected isEqualToString:proof.value] || (!clipboard && sent));
        ResultInfo out=result(verified ? 2 : 1,verified ? JI_OK : sent ? JI_MISMATCH : JI_UNCONFIRMED);
        if(lease){
            if(verified)out.restored=restoreClipboard(lease);
            else {out.restored=0;out.clipboard_recovery=(void *)CFBridgingRetain(lease);}
        }
        if(verified){JargonRecovery *recovery=[JargonRecovery new];recovery.proof=proof;recovery.expectedValue=expected;recovery.priorSelection=[proof.value substringWithRange:proof.selection];recovery.insertedRange=NSMakeRange(proof.selection.location,text.length);out.recovery=(void *)CFBridgingRetain(recovery);}
        return out;
    }
}
ResultInfo jargon_insertion_restore(void *raw,const char *utf8,JargonGuard guard,void *context) {
    @autoreleasepool {
        JargonRecovery *recovery=(__bridge JargonRecovery *)raw;
        if (!recovery || recovery.dispatched || !recovery.priorSelection)return result(0,JI_NO_RECOVERY);
        NSString *text=utf8 ? [NSString stringWithUTF8String:utf8] : nil;
        if (!text.length || text.length>maxCharacters || !safeRange(recovery.insertedRange,recovery.expectedValue))return result(0,JI_TEXT);
        JargonTargetProof *proof=recovery.proof;
        // Full unchanged value is stricter than range/neighbor anchors, never weaker.
        int code=validate(proof,NO,NO,recovery.expectedValue,deadline());if(code)return result(0,JI_RECOVERY_CHANGED);
        __block BOOL focused=NO;onMain(^{focused=[[NSRunningApplication runningApplicationWithProcessIdentifier:proof.pid] activateWithOptions:0];});
        if(!focused)return result(0,JI_ACTIVATION);
        CFAbsoluteTime until=deadline();if(remaining(proof.window,until))AXUIElementPerformAction(proof.window,kAXRaiseAction);setAttribute(proof.field,kAXFocusedAttribute,kCFBooleanTrue,until);
        code=validate(proof,YES,NO,recovery.expectedValue,deadline());if(code)return result(0,JI_RECOVERY_CHANGED);
        NSString *expected=[recovery.expectedValue stringByReplacingCharactersInRange:recovery.insertedRange withString:text];if(expected.length>maxCharacters)return result(0,JI_TEXT);
        if(!guard || !guard(context))return result(0,JI_REJECTED);
        recovery.dispatched=YES;
        CFRange range=CFRangeMake((CFIndex)recovery.insertedRange.location,(CFIndex)recovery.insertedRange.length);
        AXValueRef selection=AXValueCreate(kAXValueCFRangeType,&range);
        AXError selected=setAttribute(proof.field,kAXSelectedTextRangeAttribute,selection,deadline());CFRelease(selection);
        if(selected!=kAXErrorSuccess)return result(1,JI_UNCONFIRMED);
        NSString *current;NSRange actual;
        code=inspectField(proof,&current,&actual,deadline());
        if(code || !NSEqualRanges(actual,recovery.insertedRange) || ![current isEqualToString:recovery.expectedValue] || currentFocus(proof,deadline()))return result(1,JI_UNCONFIRMED);
        AXError wrote=setAttribute(proof.field,kAXSelectedTextAttribute,(__bridge CFStringRef)text,deadline());
        BOOL verified=readback(proof,expected);
        return result(verified?2:1,verified?JI_OK:wrote==kAXErrorSuccess?JI_MISMATCH:JI_UNCONFIRMED);
    }
}
int jargon_insertion_restore_clipboard(void *raw,JargonGuard guard,void *context) {
    @autoreleasepool {
        JargonClipboardLease *lease=(__bridge JargonClipboardLease *)raw;if(!lease)return JI_NO_RECOVERY;
        __block int code=JI_CANCELLED;
        onMain(^{if(guard && guard(context))code=restoreClipboardOn(NSPasteboard.generalPasteboard,lease)?JI_OK:JI_CLIP_CHANGED;});
        return code;
    }
}
int jargon_insertion_copy(const char *utf8) {
    @autoreleasepool {NSString *text=utf8 ? [NSString stringWithUTF8String:utf8] : nil;if(!text)return JI_TEXT;__block BOOL copied=NO;onMain(^{NSPasteboard *pasteboard=NSPasteboard.generalPasteboard;[pasteboard clearContents];copied=[pasteboard setString:text forType:NSPasteboardTypeString];});return copied?JI_OK:JI_NATIVE;}
}

// ---- Generic dictation delivery (any focused app, Handy-style paste) ----
// Only coarse facts cross the FFI: pid, process birth, booleans. Never field text.
extern Boolean IsSecureEventInputEnabled(void);
// Content-free delivery trace (booleans and result codes only, never text or app names):
//   log show --last 10m --predicate 'subsystem == "com.jargon.desktop" AND category == "delivery"'
static os_log_t deliveryLog(void) {
    static os_log_t log;static dispatch_once_t once;
    dispatch_once(&once,^{log=os_log_create("com.jargon.desktop","delivery");});
    return log;
}
typedef struct { int32_t pid; uint64_t birth_seconds; uint64_t birth_micros; bool executable; } AutoFront;
// field: 0 unknown, 1 takes text, 2 known not to (auto.rs::FieldProbe).
typedef struct { bool trusted; bool front_matches; bool secure_input; bool secure_field; int32_t field; } AutoProbe;
static NSSet *executableBundles(void) {
    return [NSSet setWithArray:@[@"com.apple.Terminal",@"com.googlecode.iterm2",@"dev.warp.Warp-Stable",@"com.mitchellh.ghostty",@"net.kovidgoyal.kitty",@"io.alacritty",@"com.github.wez.wezterm"]];
}
bool jargon_auto_front(AutoFront *output) {
    @autoreleasepool {
        if (!output) return false; memset(output,0,sizeof(*output));
        NSRunningApplication *running=frontApplication();
        bool own=running && running.processIdentifier==getpid();
        uint64_t seconds,micros;
        bool recorded=running && !running.terminated && !own && processBirth(running.processIdentifier,&seconds,&micros);
        os_log(deliveryLog(),"start focus recorded=%{public}d jargon_frontmost=%{public}d trusted=%{public}d",recorded,own,(int)AXIsProcessTrusted());
        if (!recorded) return false;
        output->pid=running.processIdentifier;output->birth_seconds=seconds;output->birth_micros=micros;
        output->executable=[executableBundles() containsObject:running.bundleIdentifier ?: @""];
        return true;
    }
}
// `classify` NO is the final guard just before the chord: it needs only front_matches,
// secure_input and secure_field, so it skips the four role/settable/caret/ancestor queries
// that decide whether a field takes text (the decision probe, a moment earlier, ran them).
static void autoProbe(int32_t pid,uint64_t birthSeconds,uint64_t birthMicros,AutoProbe *output,bool classify) {
    @autoreleasepool {
        if (!output) return; memset(output,0,sizeof(*output));
        output->trusted=AXIsProcessTrusted();
        output->secure_input=IsSecureEventInputEnabled();
        NSRunningApplication *running=frontApplication();
        uint64_t seconds=0,micros=0;
        output->front_matches=running && !running.terminated && running.processIdentifier==pid &&
            processBirth(pid,&seconds,&micros) && seconds==birthSeconds && micros==birthMicros;
        os_log(deliveryLog(),"probe trusted=%{public}d front_matches=%{public}d secure_input=%{public}d",output->trusted,output->front_matches,output->secure_input);
        if (!output->trusted || !output->front_matches) return;
        AXUIElementRef app=AXUIElementCreateApplication(pid);
        if (!app) return;
        CFAbsoluteTime until=deadline();
        id field=attribute(app,kAXFocusedUIElementAttribute,until);
        CFRelease(app);
        if (!element(field)) return;
        NSString *subrole=string(attribute(element(field),kAXSubroleAttribute,until));
        output->secure_field=[subrole isEqualToString:(__bridge NSString *)kAXSecureTextFieldSubrole];
        if (output->secure_field || !classify) return;
        // Text roles, a settable value or caret, or (web) an editable ancestor take text.
        // "Not a text field" needs every query to answer a definite no: any AX error
        // or timeout leaves it unknown, and the paste receipt decides instead.
        NSString *role=string(attribute(element(field),kAXRoleAttribute,until));
        if (!role.length) return;
        NSSet *textRoles=[NSSet setWithArray:@[(__bridge NSString *)kAXTextFieldRole,(__bridge NSString *)kAXTextAreaRole,(__bridge NSString *)kAXComboBoxRole]];
        if ([textRoles containsObject:role]) { output->field=1; return; }
        int value=settableState(element(field),kAXValueAttribute,until);
        int caret=settableState(element(field),kAXSelectedTextRangeAttribute,until);
        int ancestor=presenceState(element(field),CFSTR("AXEditableAncestor"),until);
        if (value==1 || caret==1 || ancestor==1) output->field=1;
        else if (value==0 && caret==0 && ancestor==0) output->field=2;
    }
}
void jargon_auto_probe(int32_t pid,uint64_t birthSeconds,uint64_t birthMicros,AutoProbe *output) {
    autoProbe(pid,birthSeconds,birthMicros,output,true);
}
// ---- Read-receipt paste ----
// The transcript goes on the pasteboard as a promise: AppKit asks the provider for the
// text only when a consumer reads it, so the first request after the chord is the
// receipt that the target took the paste. The previous clipboard is restored after that
// receipt, never on a blind timer (a fixed delay pasted the OLD clipboard on this Mac).
// Clipboard managers that honour the nspasteboard.org markers skip the item.
static NSString *const transientType=@"org.nspasteboard.TransientType";
static NSString *const concealedType=@"org.nspasteboard.ConcealedType";
static NSString *const autoGeneratedType=@"org.nspasteboard.AutoGeneratedType";
enum { RECEIPT_NONE=0, RECEIPT_READ=1, RECEIPT_EARLY=2 };
enum { SETTLE_LEAVE=0, SETTLE_RESTORE=1, SETTLE_KEEP=2 };
// Rust owns the decision (auto.rs::settle): (chord posted, receipt, still ours) -> SETTLE_*.
typedef int (*JargonSettle)(bool,int,bool);
typedef struct { int receipt; int clipboard; } AutoPaste;
@interface JargonPromise:NSObject<NSPasteboardItemDataProvider>
@property(nonatomic,strong) NSArray<NSPasteboardItem *> *saved;
@property(nonatomic,copy) NSData *marker;
@property(nonatomic,copy) NSString *text;
@property(nonatomic) NSInteger ownedCount;
// Set just before the chord. A promise is fulfilled once, so a read before this
// (a clipboard manager ignoring the markers) uses up the only receipt.
@property(atomic) BOOL armed;
@property(atomic) BOOL readEarly;
@property(atomic) CFAbsoluteTime readAt;
@end
@implementation JargonPromise
// AppKit services promises on the main run loop; only the text type is promised.
- (void)pasteboard:(NSPasteboard *)pasteboard item:(NSPasteboardItem *)item provideDataForType:(NSPasteboardType)type {
    (void)pasteboard;
    [item setData:[self.text dataUsingEncoding:NSUTF8StringEncoding] forType:type];
    if (!self.armed) self.readEarly=YES; else if (self.readAt==0) self.readAt=nativeNow();
}
@end
static int receiptOf(JargonPromise *promise) {return promise.readAt>0 ? RECEIPT_READ : promise.readEarly ? RECEIPT_EARLY : RECEIPT_NONE;}
// Ownership is the change count plus the eager marker. Never read the text type here:
// that would fulfil our own promise and spend the receipt.
static bool ownsPromise(NSPasteboard *pasteboard,JargonPromise *promise) {
    return pasteboard.changeCount==promise.ownedCount && [[pasteboard dataForType:ownershipType] isEqualToData:promise.marker];
}
// Main thread. Saves every readable representation (bounded), unlike the reviewed-type lease above.
static int publishPromiseOn(NSPasteboard *pasteboard,NSString *text,JargonPromise **output) {
    NSInteger count=pasteboard.changeCount;NSMutableArray *copies=[NSMutableArray array];NSUInteger total=0;
    for (NSPasteboardItem *item in pasteboard.pasteboardItems) {
        NSPasteboardItem *copy=[NSPasteboardItem new];BOOL any=NO;
        for (NSString *type in item.types) {
            NSData *data=[item dataForType:type];if (!data) continue;
            if (data.length>64*1024*1024-total) return JI_CLIP_UNSUPPORTED;
            total+=data.length;if ([copy setData:data forType:type])any=YES;
        }
        if (any)[copies addObject:copy];
    }
    if (pasteboard.changeCount!=count) return JI_CLIP_CHANGED;
    JargonPromise *promise=[JargonPromise new];promise.saved=copies;promise.text=text;
    promise.marker=[NSUUID.UUID.UUIDString dataUsingEncoding:NSUTF8StringEncoding];
    NSPasteboardItem *item=[NSPasteboardItem new];
    [item setData:promise.marker forType:ownershipType];
    for (NSString *type in @[transientType,concealedType,autoGeneratedType])[item setData:[NSData data] forType:type];
    if (![item setDataProvider:promise forTypes:@[NSPasteboardTypeString]]) return JI_NATIVE;
    [pasteboard clearContents];
    if (![pasteboard writeObjects:@[item]]){[pasteboard clearContents];if(copies.count)[pasteboard writeObjects:copies];return JI_NATIVE;}
    promise.ownedCount=pasteboard.changeCount;
    *output=promise;return JI_OK;
}
// Main thread. The ownership check and the write share one main-thread turn, and the
// native guard repeats the rule that matters: a clipboard that is no longer ours
// (the user copied something meanwhile) is never written, whatever was decided.
static void settlePromiseOn(NSPasteboard *pasteboard,JargonPromise *promise,bool posted,JargonSettle decide,AutoPaste *output) {
    int receipt=posted ? receiptOf(promise) : RECEIPT_NONE;
    bool owned=ownsPromise(pasteboard,promise);
    int action=decide ? decide(posted,receipt,owned) : SETTLE_LEAVE;
    if (!owned) action=SETTLE_LEAVE;
    output->receipt=receipt;output->clipboard=-1;
    if (action==SETTLE_RESTORE) {
        [pasteboard clearContents];
        output->clipboard=!promise.saved.count || [pasteboard writeObjects:promise.saved] ? 1 : -1;
    } else if (action==SETTLE_KEEP) {
        // An ordinary eager copy: it outlives Jargon and clipboard managers may keep it.
        [pasteboard clearContents];
        if ([pasteboard setString:promise.text forType:NSPasteboardTypeString]) output->clipboard=0;
    }
}
// Sleeps off the main thread; on it, keeps the run loop turning so a promise can still be served.
static void pauseFor(CFTimeInterval seconds) {
    if (seconds<=0) return;
    if (NSThread.isMainThread) CFRunLoopRunInMode(kCFRunLoopDefaultMode,seconds,false); else usleep((useconds_t)(seconds*1000000));
}
// Physically held modifiers, as bits: 1 Control, 2 Option, 4 Shift, 8 Command.
// The HID state is the hardware, so Jargon's own synthetic events never count.
uint32_t jargon_auto_held_modifiers(void) {
    CGEventFlags flags=CGEventSourceFlagsState(kCGEventSourceStateHIDSystemState);
    return (flags&kCGEventFlagMaskControl ? 1 : 0)|(flags&kCGEventFlagMaskAlternate ? 2 : 0)|(flags&kCGEventFlagMaskShift ? 4 : 0)|(flags&kCGEventFlagMaskCommand ? 8 : 0);
}
static void postKey(CGEventSourceRef source,CGKeyCode key,bool down,CGEventFlags flags) {
    CGEventRef event=CGEventCreateKeyboardEvent(source,key,down);
    if (!event) return;
    CGEventSetFlags(event,flags);CGEventPost(kCGHIDEventTap,event);CFRelease(event);
}
// Command pressed as a real key around V, held long enough to register: apps that poll
// keyboard state (rather than trusting the flags on the V event) need the modifier down,
// and very short chords get dropped.
//
// Modifiers still physically held from the shortcut (Option of Option+Space, or a
// modifier-only chord) would turn the paste into Option+Cmd+V. The caller has already
// waited for them; whatever is still down gets a synthetic key-up first, so the session's
// modifier state is clean, and every event carries its flags explicitly, so the V the
// target receives is exactly Command+V. The keys are not pressed again afterwards: the
// user's eventual physical release is then a harmless extra key-up.
//
// Posted from the calling worker thread on purpose. The chord has sleeps in it, and the
// main run loop must stay free to serve the pasteboard promise the moment the target asks.
static bool postPasteChord(void) {
    CGKeyCode v=commandVKeyCode();
    CGEventSourceRef source=CGEventSourceCreate(kCGEventSourceStateCombinedSessionState);
    if (!source) return false;
    uint32_t held=jargon_auto_held_modifiers();
    const CGKeyCode sides[4][2]={{kVK_Control,kVK_RightControl},{kVK_Option,kVK_RightOption},{kVK_Shift,kVK_RightShift},{kVK_Command,kVK_RightCommand}};
    for (int bit=0;bit<4;bit++) if (held&(1u<<bit)) {postKey(source,sides[bit][0],false,0);postKey(source,sides[bit][1],false,0);}
    if (held) usleep(20000);
    postKey(source,kVK_Command,true,kCGEventFlagMaskCommand);usleep(25000);
    postKey(source,v,true,kCGEventFlagMaskCommand);usleep(30000);
    postKey(source,v,false,kCGEventFlagMaskCommand);usleep(30000);
    postKey(source,kVK_Command,false,0);
    CFRelease(source);
    os_log(deliveryLog(),"chord posted released_held_modifiers=%{public}d",held!=0);
    return true;
}
static const CFTimeInterval receiptTimeout=1.5; // How long the target gets to read the pasteboard.
static const CFTimeInterval restoreFloor=0.35;  // Early-read case only: no receipt, so keep the old fixed wait.
static const CFTimeInterval readGrace=0.15;     // Targets often read more than once (types, then data).
// Arms the receipt, posts the chord and waits for the target to read. False: nothing was posted.
static bool pasteAndAwaitRead(JargonPromise *promise) {
    promise.armed=YES;
    CFAbsoluteTime posted=nativeNow();
    if (!postPasteChord()) return false;
    while (promise.readAt==0 && nativeNow()-posted<receiptTimeout) pauseFor(0.002);
    CFAbsoluteTime read=promise.readAt;
    // With a receipt: let the target finish its (repeated) reads, measured from the read
    // itself, never from the chord. With only an early read no receipt can come, so that
    // case keeps the old fixed floor. With neither, the timeout has already run.
    if (read>0) pauseFor(read+readGrace-nativeNow());
    else if (promise.readEarly) pauseFor(posted+restoreFloor-nativeNow());
    return true;
}
// Returns JI_OK after posting Cmd+V. output->receipt is RECEIPT_*; output->clipboard is
// 1 prior clipboard restored, 0 transcript left on it, -1 left alone (a newer copy is on it).
int jargon_auto_paste(const char *utf8,int32_t pid,uint64_t birthSeconds,uint64_t birthMicros,JargonSettle decide,AutoPaste *output) {
    @autoreleasepool {
        if (!output) return JI_NATIVE;
        *output=(AutoPaste){RECEIPT_NONE,-1};
        NSString *text=utf8 ? [NSString stringWithUTF8String:utf8] : nil;
        if (!text.length || text.length>maxCharacters) return JI_TEXT;
        if (!AXIsProcessTrusted()) return JI_PERMISSION;
        __block JargonPromise *promise=nil;__block int code=JI_OK;
        onMain(^{code=publishPromiseOn(NSPasteboard.generalPasteboard,text,&promise);});
        if (code) return code;
        // Final focus and secure-input check at the dispatch boundary. No fixed settle first:
        // writeObjects has returned, so the promise is already on the pasteboard.
        AutoProbe probe;autoProbe(pid,birthSeconds,birthMicros,&probe,false);
        code=!probe.front_matches ? JI_CHANGED : (probe.secure_input || probe.secure_field) ? JI_SECURE : JI_OK;
        bool posted=!code && pasteAndAwaitRead(promise);
        if (!code && !posted) code=JI_NATIVE;
        // The receipt is read again inside this main-thread turn, after any promise
        // callback queued ahead of it, so a read that just landed still counts.
        onMain(^{settlePromiseOn(NSPasteboard.generalPasteboard,promise,posted,decide,output);});
        os_log(deliveryLog(),"paste code=%{public}d secure_field=%{public}d receipt=%{public}d clipboard=%{public}d",code,probe.secure_field,output->receipt,output->clipboard);
        return code;
    }
}

#ifdef JARGON_INSERTION_FIXTURE
static int fixtureSettle(bool posted,int receipt,bool owned) {
    return !owned ? SETTLE_LEAVE : (!posted || receipt!=RECEIPT_NONE) ? SETTLE_RESTORE : SETTLE_KEEP;
}
static int fixtureRestoreAlways(bool posted,int receipt,bool owned) {(void)posted;(void)receipt;(void)owned;return SETTLE_RESTORE;}
static int fixtureKeepAlways(bool posted,int receipt,bool owned) {(void)posted;(void)receipt;(void)owned;return SETTLE_KEEP;}
// Child half of the cross-process check: read a named pasteboard like a paste target would.
bool jargon_insertion_fixture_read(const char *name) {
    @autoreleasepool {
        NSPasteboard *board=[NSPasteboard pasteboardWithName:[NSString stringWithUTF8String:name]];
        return [[board stringForType:NSPasteboardTypeString] isEqualToString:@"synthetic-output"];
    }
}
// Read-receipt promise on dedicated named pasteboards; never the user's general clipboard.
// 0 a standard Cocoa text view's paste is a receipt, and the prior clipboard comes back
// 1 a read before the chord is "early", never a receipt
// 2 no read: the transcript stays, as an ordinary copy
// 3 the user copied meanwhile: their copy survives a restore decision
// 4 the user copied meanwhile: their copy survives a keep decision
// 5 another process reading (path = this executable) is served on the main run loop
bool jargon_insertion_fixture_promise(int scenario,const char *path) {
    @autoreleasepool {
        if (!NSThread.isMainThread)return false;
        NSPasteboard *board=[NSPasteboard pasteboardWithUniqueName];
        NSPasteboardItem *before=[NSPasteboardItem new];
        [before setString:@"synthetic-before" forType:NSPasteboardTypeString];
        NSData *rtf=[@"{\\rtf1 synthetic-rich}" dataUsingEncoding:NSUTF8StringEncoding];
        [before setData:rtf forType:NSPasteboardTypeRTF];
        [board writeObjects:@[before]];
        JargonPromise *promise=nil;
        if (publishPromiseOn(board,@"synthetic-output",&promise)){[board releaseGlobally];return false;}
        BOOL pass=ownsPromise(board,promise) && [board.types containsObject:transientType] && [board.types containsObject:concealedType] && receiptOf(promise)==RECEIPT_NONE;
        BOOL posted=YES;AutoPaste out={0,0};
        BOOL priorBack=NO;
        if (scenario==0) {
            promise.armed=YES;
            NSTextView *view=[[NSTextView alloc] initWithFrame:NSMakeRect(0,0,200,100)];
            pass=pass && [view readSelectionFromPasteboard:board] && [view.string isEqualToString:@"synthetic-output"] && receiptOf(promise)==RECEIPT_READ && ownsPromise(board,promise);
            settlePromiseOn(board,promise,posted,fixtureSettle,&out);
            priorBack=YES;pass=pass && out.receipt==RECEIPT_READ && out.clipboard==1;
        } else if (scenario==1) {
            pass=pass && [[board stringForType:NSPasteboardTypeString] isEqualToString:@"synthetic-output"] && receiptOf(promise)==RECEIPT_EARLY;
            promise.armed=YES;
            pass=pass && [[board stringForType:NSPasteboardTypeString] isEqualToString:@"synthetic-output"] && receiptOf(promise)==RECEIPT_EARLY;
            settlePromiseOn(board,promise,posted,fixtureSettle,&out);
            priorBack=YES;pass=pass && out.receipt==RECEIPT_EARLY && out.clipboard==1;
        } else if (scenario==2) {
            promise.armed=YES;
            settlePromiseOn(board,promise,posted,fixtureSettle,&out);
            pass=pass && out.receipt==RECEIPT_NONE && out.clipboard==0 && ![board.types containsObject:ownershipType] && ![board.types containsObject:concealedType] && [[board stringForType:NSPasteboardTypeString] isEqualToString:@"synthetic-output"];
        } else if (scenario==3 || scenario==4) {
            promise.armed=YES;
            if (scenario==3) promise.readAt=nativeNow();
            [board clearContents];[board setString:@"synthetic-newer-copy" forType:NSPasteboardTypeString];
            settlePromiseOn(board,promise,posted,NULL,&out);pass=pass && out.clipboard==-1;
            // Even a decision that ignores ownership cannot get past the native guard.
            settlePromiseOn(board,promise,posted,scenario==3 ? fixtureRestoreAlways : fixtureKeepAlways,&out);
            pass=pass && out.clipboard==-1 && [[board stringForType:NSPasteboardTypeString] isEqualToString:@"synthetic-newer-copy"];
        } else if (scenario==5) {
            promise.armed=YES;
            NSTask *task=[NSTask new];task.executableURL=[NSURL fileURLWithPath:[NSString stringWithUTF8String:path ?: ""]];
            task.arguments=@[@"read",board.name];
            pass=pass && [task launchAndReturnError:nil];
            // Like the app: the main run loop serves the promise while a reader in another process waits.
            CFAbsoluteTime until=nativeNow()+10;
            while (pass && task.running && nativeNow()<until) pauseFor(0.01);
            pass=pass && !task.running && task.terminationStatus==0 && receiptOf(promise)==RECEIPT_READ && ownsPromise(board,promise);
            if (task.running)[task terminate];
            settlePromiseOn(board,promise,posted,fixtureSettle,&out);
            priorBack=YES;pass=pass && out.clipboard==1;
        } else pass=NO;
        if (priorBack) pass=pass && [[board stringForType:NSPasteboardTypeString] isEqualToString:@"synthetic-before"] && [[board dataForType:NSPasteboardTypeRTF] isEqualToData:rtf];
        [board releaseGlobally];return pass;
    }
}
#endif

#ifdef JARGON_INSERTION_FIXTURE
// Dedicated named pasteboards only. This fixture never reads/writes the user's general clipboard.
bool jargon_insertion_fixture_clipboard(int scenario) {
    @autoreleasepool {
        if (!NSThread.isMainThread)return false;
        NSPasteboard *board=[NSPasteboard pasteboardWithUniqueName];
        NSPasteboardItem *before=[NSPasteboardItem new];
        [before setString:@"synthetic-before" forType:NSPasteboardTypeString];
        NSData *expectedRTF=[@"{\\rtf1 synthetic-rich}" dataUsingEncoding:NSUTF8StringEncoding];
        [before setData:expectedRTF forType:NSPasteboardTypeRTF];
        if(scenario==3)[before setData:[NSData dataWithBytes:"x" length:1] forType:@"com.jargon.unsupported-fixture"];
        if(scenario!=0)[board writeObjects:@[before]];
        NSInteger originalCount=board.changeCount;
        JargonClipboardLease *lease;int code=leaseClipboardOn(board,@"synthetic-output",&lease);
        BOOL pass=NO;
        if(scenario==3){pass=code==JI_CLIP_UNSUPPORTED&&board.changeCount==originalCount&&[[board stringForType:NSPasteboardTypeString] isEqualToString:@"synthetic-before"];}
        else if(!code){
            if(scenario==2||scenario==4){[board clearContents];[board setString:scenario==2?@"synthetic-newer-copy":@"synthetic-output" forType:NSPasteboardTypeString];}
            BOOL restored=restoreClipboardOn(board,lease);
            if(scenario==0)pass=restored&&board.pasteboardItems.count==0;
            if(scenario==1)pass=restored&&[[board dataForType:NSPasteboardTypeRTF] isEqualToData:expectedRTF]&&[[board stringForType:NSPasteboardTypeString] isEqualToString:@"synthetic-before"];
            if(scenario==2)pass=!restored&&[[board stringForType:NSPasteboardTypeString] isEqualToString:@"synthetic-newer-copy"];
            if(scenario==4)pass=!restored&&[[board stringForType:NSPasteboardTypeString] isEqualToString:@"synthetic-output"];
        }
        [board releaseGlobally];return pass;
    }
}
#endif
