#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <CommonCrypto/CommonDigest.h>
#include <sys/sysctl.h>
#include <time.h>
#include <stdbool.h>
#include <string.h>
#include <unistd.h>
#include <math.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>

typedef bool (*WindowGuard)(void *);
typedef bool (*WindowAdmission)(void *,const char *,const char *,const char *);
typedef struct {
    char *text; int reason; unsigned char source_app[128]; unsigned char document_label[1025];
    uint32_t start; uint32_t length; bool truncated; bool has_bounds; double bounds[4]; unsigned char source_digest[65];
} WindowInfo;
static double windowNow(void) { struct timespec t;clock_gettime(CLOCK_MONOTONIC_RAW,&t);return t.tv_sec+t.tv_nsec/1e9; }
static bool windowRemaining(AXUIElementRef element,double until,WindowGuard guard,void *context) {
    double left=until-windowNow();
    return guard(context) && left>0 && AXUIElementSetMessagingTimeout(element,(float)left)==kAXErrorSuccess;
}
static id windowAttribute(AXUIElementRef element,CFStringRef name,double until,WindowGuard guard,void *context) {
    if(!windowRemaining(element,until,guard,context))return nil;CFTypeRef value=NULL;
    if(AXUIElementCopyAttributeValue(element,name,&value)!=kAXErrorSuccess || !value)return nil;
    return CFBridgingRelease(value);
}
__attribute__((unused)) static id windowParameter(AXUIElementRef element,CFStringRef name,CFTypeRef parameter,double until,WindowGuard guard,void *context) {
    if(!windowRemaining(element,until,guard,context))return nil;CFTypeRef value=NULL;
    if(AXUIElementCopyParameterizedAttributeValue(element,name,parameter,&value)!=kAXErrorSuccess || !value)return nil;
    return CFBridgingRelease(value);
}
static AXUIElementRef windowElement(id value) {return value && CFGetTypeID((__bridge CFTypeRef)value)==AXUIElementGetTypeID() ? (__bridge AXUIElementRef)value : NULL;}
static NSString *windowString(id value) {return [value isKindOfClass:NSString.class] ? value : nil;}
static bool windowBool(id value,bool *out) {if(![value isKindOfClass:NSNumber.class])return false;*out=[value boolValue];return true;}
__attribute__((unused)) static bool windowRange(id value,CFRange *out) {
    return value && CFGetTypeID((__bridge CFTypeRef)value)==AXValueGetTypeID()
        && AXValueGetType((__bridge AXValueRef)value)==kAXValueCFRangeType
        && AXValueGetValue((__bridge AXValueRef)value,kAXValueCFRangeType,out)
        && out->location>=0 && out->length>0 && out->location<=UINT32_MAX && out->length<=UINT32_MAX-out->location;
}
static bool windowRect(AXUIElementRef element,CGRect *out,double until,WindowGuard guard,void *context) {
    id point=windowAttribute(element,kAXPositionAttribute,until,guard,context);
    id size=windowAttribute(element,kAXSizeAttribute,until,guard,context);
    if(!point||!size||CFGetTypeID((__bridge CFTypeRef)point)!=AXValueGetTypeID()||CFGetTypeID((__bridge CFTypeRef)size)!=AXValueGetTypeID())return false;
    CGPoint p;CGSize s;
    if(AXValueGetType((__bridge AXValueRef)point)!=kAXValueCGPointType||AXValueGetType((__bridge AXValueRef)size)!=kAXValueCGSizeType||!AXValueGetValue((__bridge AXValueRef)point,kAXValueCGPointType,&p)||!AXValueGetValue((__bridge AXValueRef)size,kAXValueCGSizeType,&s))return false;
    if(!isfinite(p.x)||!isfinite(p.y)||!isfinite(s.width)||!isfinite(s.height)||s.width<=0||s.height<=0)return false;
    *out=CGRectMake(p.x,p.y,s.width,s.height);return true;
}
static NSRunningApplication *windowFront(double until) {
    if(windowNow()>=until)return nil;
    if(NSThread.isMainThread)return NSWorkspace.sharedWorkspace.frontmostApplication;
    __block NSRunningApplication *front=nil;dispatch_semaphore_t ready=dispatch_semaphore_create(0);
    dispatch_async(dispatch_get_main_queue(),^{if(windowNow()<until)front=NSWorkspace.sharedWorkspace.frontmostApplication;dispatch_semaphore_signal(ready);});
    if(dispatch_semaphore_wait(ready,dispatch_time(DISPATCH_TIME_NOW,(int64_t)(MAX(0,until-windowNow())*NSEC_PER_SEC))))return nil;
    return front;
}
// Shared production/fixture boundary. Never expand into non-visible characters.
__attribute__((unused)) static NSString *windowBoundText(NSString *text, NSUInteger *offset) {
    if (!text.length || text.length > 4096) return nil;
    NSRange first = [text rangeOfComposedCharacterSequenceAtIndex:0];
    NSRange last = [text rangeOfComposedCharacterSequenceAtIndex:text.length - 1];
    if (NSMaxRange(first) >= last.location) return nil;
    NSString *bounded = [text substringWithRange:NSMakeRange(NSMaxRange(first), last.location - NSMaxRange(first))];
    NSData *bytes = [bounded dataUsingEncoding:NSUTF8StringEncoding];
    if (!bytes.length || bytes.length > 12288 || memchr(bytes.bytes, 0, bytes.length)) return nil;
    *offset = NSMaxRange(first);
    return bounded;
}
#ifdef JARGON_INSERTION_FIXTURE
char *jargon_window_bounded_fixture(const char *input) {
    @autoreleasepool {
        if (!input) return NULL;
        NSUInteger offset = 0;
        NSString *bounded = windowBoundText([NSString stringWithUTF8String:input], &offset);
        return bounded ? strdup(bounded.UTF8String) : NULL;
    }
}
#endif
extern Boolean IsSecureEventInputEnabled(void);
// Linearized accessibility tree of the focused window, for any admitted app. Bounded four ways
// before anything is returned: wall clock, visited elements, depth and bytes. Secure fields,
// protected content and their subtrees are never read, and a visible password field makes the
// whole window ineligible. The result is a record dump (see thread_extract.rs); grouping it
// into messages is done in Rust, where it is testable.
enum { WINDOW_MAX_NODES=4000, WINDOW_MAX_DEPTH=60, WINDOW_MAX_CHILDREN=256, WINDOW_MAX_PIECE=2048, WINDOW_MAX_DUMP=262144, WINDOW_MAX_FIELD=240 };
typedef struct { unsigned nodes; bool secure; bool clipped; double until; double soft; WindowGuard guard; void *context; AXUIElementRef focused; NSMutableString *dump; NSString *url; } WindowWalk;
static bool windowSkippedRole(NSString *role) {
    static NSSet *skipped;static dispatch_once_t once;
    dispatch_once(&once,^{skipped=[NSSet setWithObjects:@"AXMenuBar",@"AXMenu",@"AXMenuItem",@"AXMenuBarItem",@"AXScrollBar",@"AXToolbar",@"AXImage",@"AXButton",@"AXPopUpButton",@"AXMenuButton",@"AXCheckBox",@"AXRadioButton",@"AXSlider",@"AXIncrementor",@"AXProgressIndicator",@"AXSplitter",@"AXGrowArea",@"AXValueIndicator",@"AXTabGroup",nil];});
    return [skipped containsObject:role];
}
// Page chrome that never holds the message being answered.
static bool windowSkippedSubrole(NSString *subrole) {
    static NSSet *skipped;static dispatch_once_t once;
    dispatch_once(&once,^{skipped=[NSSet setWithObjects:@"AXLandmarkNavigation",@"AXLandmarkBanner",@"AXLandmarkSearch",nil];});
    return [skipped containsObject:subrole];
}
static NSString *windowEscape(NSString *value,NSUInteger limit) {
    if(!value.length)return @"";
    if(value.length>limit)value=[value substringToIndex:[value rangeOfComposedCharacterSequenceAtIndex:limit-1].location];
    NSMutableString *out=[NSMutableString stringWithCapacity:value.length+8];
    for(NSUInteger i=0;i<value.length;i++){
        unichar c=[value characterAtIndex:i];
        switch(c){
            case '\\':[out appendString:@"\\\\"];break;
            case '\t':[out appendString:@"\\t"];break;
            case '\n':[out appendString:@"\\n"];break;
            case '\r':[out appendString:@"\\r"];break;
            case 0:break;
            default:[out appendFormat:@"%C",c];
        }
    }
    return out;
}
static NSString *windowPiece(AXUIElementRef node,NSString *role,WindowWalk *walk) {
    bool text=[role isEqualToString:(__bridge NSString *)kAXStaticTextRole]||[role isEqualToString:(__bridge NSString *)kAXTextAreaRole]||[role isEqualToString:(__bridge NSString *)kAXTextFieldRole]||[role isEqualToString:@"AXHeading"];
    if(!text)return nil;
    // Large editors are read by bounded range only, never by an unbounded AXValue.
    id count=windowAttribute(node,kAXNumberOfCharactersAttribute,walk->until,walk->guard,walk->context);
    if([count isKindOfClass:NSNumber.class] && [count unsignedIntegerValue]>WINDOW_MAX_PIECE){
        CFRange visible;NSUInteger total=[count unsignedIntegerValue];
        CFRange requested=windowRange(windowAttribute(node,kAXVisibleCharacterRangeAttribute,walk->until,walk->guard,walk->context),&visible)
            ? CFRangeMake(visible.location,MIN(visible.length,WINDOW_MAX_PIECE)) : CFRangeMake((CFIndex)(total-WINDOW_MAX_PIECE),WINDOW_MAX_PIECE);
        AXValueRef range=AXValueCreate(kAXValueCFRangeType,&requested);if(!range)return nil;
        NSString *part=windowString(windowParameter(node,kAXStringForRangeParameterizedAttribute,range,walk->until,walk->guard,walk->context));
        CFRelease(range);walk->clipped=true;return part;
    }
    NSString *value=windowString(windowAttribute(node,kAXValueAttribute,walk->until,walk->guard,walk->context));
    if(!value.length && ![role isEqualToString:(__bridge NSString *)kAXTextFieldRole] && ![role isEqualToString:(__bridge NSString *)kAXTextAreaRole])
        value=windowString(windowAttribute(node,kAXTitleAttribute,walk->until,walk->guard,walk->context));
    if(value.length>WINDOW_MAX_PIECE){walk->clipped=true;value=[value substringToIndex:[value rangeOfComposedCharacterSequenceAtIndex:WINDOW_MAX_PIECE].location];}
    return value;
}
// One round trip for several attributes of a node. A failed attribute is NSNull.
static NSArray *windowBatchOf(AXUIElementRef node,NSArray *names,double until,WindowGuard guard,void *context) {
    if(!windowRemaining(node,until,guard,context))return nil;
    CFArrayRef values=NULL;
    if(AXUIElementCopyMultipleAttributeValues(node,(__bridge CFArrayRef)names,0,&values)!=kAXErrorSuccess||!values)return nil;
    NSArray *raw=CFBridgingRelease(values);NSMutableArray *out=[NSMutableArray arrayWithCapacity:raw.count];
    for(id value in raw){
        bool failed=value && CFGetTypeID((__bridge CFTypeRef)value)==AXValueGetTypeID() && AXValueGetType((__bridge AXValueRef)value)==kAXValueAXErrorType;
        [out addObject:failed||!value ? (id)NSNull.null : value];
    }
    return out;
}
static NSArray *windowBatch(AXUIElementRef node,WindowWalk *walk) {
    static NSArray *names;static dispatch_once_t once;
    dispatch_once(&once,^{names=@[(__bridge NSString *)kAXRoleAttribute,(__bridge NSString *)kAXSubroleAttribute,@"AXProtectedContent",(__bridge NSString *)kAXChildrenAttribute,@"AXDOMIdentifier",@"AXDOMClassList",(__bridge NSString *)kAXDescriptionAttribute];});
    return windowBatchOf(node,names,walk->until,walk->guard,walk->context);
}
static id windowAt(NSArray *batch,NSUInteger index) {
    id value=index<batch.count ? batch[index] : nil;
    return value==NSNull.null ? nil : value;
}
// The focused field, for "write into the field I am in": its role and the text on each side of
// the cursor, bounded and read under its own short deadline. Nothing is returned for a secure or
// protected element, and a field whose size is unknown is never read in full. The record is
// parsed and bounded again in Rust (destination.rs).
enum { FOCUS_BEFORE=2000, FOCUS_AFTER=600, FOCUS_FULL_READ=8192 };
static bool windowCaret(id value,CFRange *out) {
    return value && CFGetTypeID((__bridge CFTypeRef)value)==AXValueGetTypeID()
        && AXValueGetType((__bridge AXValueRef)value)==kAXValueCFRangeType
        && AXValueGetValue((__bridge AXValueRef)value,kAXValueCFRangeType,out)
        && out->location>=0 && out->length>=0 && out->location<=UINT32_MAX && out->length<=UINT32_MAX-out->location;
}
// A UTF-16 slice can cut a surrogate pair; drop the orphan half rather than send a broken scalar.
static NSString *windowClean(NSString *text) {
    if(!text.length)return @"";
    NSUInteger from=0,to=text.length;
    if(CFStringIsSurrogateLowCharacter([text characterAtIndex:0]))from=1;
    if(to>from && CFStringIsSurrogateHighCharacter([text characterAtIndex:to-1]))to--;
    return [text substringWithRange:NSMakeRange(from,to-from)];
}
static NSString *windowRangeText(AXUIElementRef node,NSUInteger location,NSUInteger length,double until,WindowGuard guard,void *context) {
    if(!length)return @"";
    CFRange requested=CFRangeMake((CFIndex)location,(CFIndex)length);
    AXValueRef range=AXValueCreate(kAXValueCFRangeType,&requested);if(!range)return nil;
    NSString *part=windowString(windowParameter(node,kAXStringForRangeParameterizedAttribute,range,until,guard,context));
    CFRelease(range);return part;
}
static NSString *windowFocusLine(AXUIElementRef node,double until,WindowGuard guard,void *context) {
    static NSArray *names;static dispatch_once_t once;
    dispatch_once(&once,^{names=@[(__bridge NSString *)kAXRoleAttribute,(__bridge NSString *)kAXSubroleAttribute,@"AXProtectedContent",(__bridge NSString *)kAXDescriptionAttribute,@"AXPlaceholderValue",(__bridge NSString *)kAXTitleAttribute,(__bridge NSString *)kAXNumberOfCharactersAttribute,(__bridge NSString *)kAXSelectedTextRangeAttribute];});
    NSArray *batch=windowBatchOf(node,names,until,guard,context);
    if(!batch)return @"";
    NSString *role=windowString(windowAt(batch,0));
    if(!role.length)return @"";
    NSString *subrole=windowString(windowAt(batch,1)) ?: @"";
    if([subrole isEqualToString:(__bridge NSString *)kAXSecureTextFieldSubrole])return @"";
    bool flag=false;id protected=windowAt(batch,2);
    if(protected && (!windowBool(protected,&flag)||flag))return @"";
    NSString *label=windowString(windowAt(batch,3));
    if(!label.length)label=windowString(windowAt(batch,4));
    if(!label.length)label=windowString(windowAt(batch,5));
    id count=windowAt(batch,6);CFRange selected={0,0};bool hasSelection=windowCaret(windowAt(batch,7),&selected);
    bool hasTotal=[count isKindOfClass:NSNumber.class];NSUInteger total=hasTotal?[count unsignedIntegerValue]:0;
    bool textual=[role isEqualToString:(__bridge NSString *)kAXTextFieldRole]||[role isEqualToString:(__bridge NSString *)kAXTextAreaRole]||[role isEqualToString:(__bridge NSString *)kAXComboBoxRole];
    NSString *before=@"",*after=@"";bool readable=false,beforeClipped=false,afterClipped=false;
    if(textual && hasTotal){
        NSUInteger caret=hasSelection ? MIN((NSUInteger)selected.location,total) : total;
        NSUInteger end=hasSelection ? MIN((NSUInteger)selected.location+(NSUInteger)selected.length,total) : total;
        NSUInteger from=caret>FOCUS_BEFORE ? caret-FOCUS_BEFORE : 0;
        NSUInteger to=MIN(total,end+FOCUS_AFTER);
        if(!total){readable=true;}
        else if(total<=FOCUS_FULL_READ){
            NSString *value=windowString(windowAttribute(node,kAXValueAttribute,until,guard,context));
            if(value && value.length<=FOCUS_FULL_READ*2){
                readable=true;NSUInteger length=value.length;
                caret=MIN(caret,length);end=MIN(MAX(end,caret),length);from=caret>FOCUS_BEFORE ? caret-FOCUS_BEFORE : 0;to=MIN(length,end+FOCUS_AFTER);
                before=windowClean([value substringWithRange:NSMakeRange(from,caret-from)]);
                after=windowClean([value substringWithRange:NSMakeRange(end,to-end)]);
                beforeClipped=from>0;afterClipped=to<length;
            }
        } else {
            // A long document is read by bounded range only, never by an unbounded AXValue.
            NSString *head=windowRangeText(node,from,caret-from,until,guard,context);
            NSString *tail=hasSelection ? windowRangeText(node,end,to-end,until,guard,context) : @"";
            if(head && tail){readable=true;before=windowClean(head);after=windowClean(tail);beforeClipped=from>0;afterClipped=hasSelection && to<total;}
        }
    }
    return [NSString stringWithFormat:@"focus\t%@\t%@\t%@\t%@\t%@\t%d\t%d\t%d\t%@\t%@\n",windowEscape(role,64),windowEscape(subrole,64),windowEscape(label ?: @"",200),
        hasTotal?[NSString stringWithFormat:@"%lu",(unsigned long)MIN(total,(NSUInteger)UINT32_MAX)]:@"-",
        hasSelection?[NSString stringWithFormat:@"%ld",(long)selected.location]:@"-",
        readable?1:0,beforeClipped?1:0,afterClipped?1:0,windowEscape(before,FOCUS_BEFORE+64),windowEscape(after,FOCUS_AFTER+64)];
}
static void windowCollect(AXUIElementRef node,unsigned depth,WindowWalk *walk) {
    if(walk->secure)return;
    if(depth>WINDOW_MAX_DEPTH || walk->nodes>=WINDOW_MAX_NODES || walk->dump.length>=WINDOW_MAX_DUMP || windowNow()>=walk->soft){walk->clipped=true;return;}
    walk->nodes++;
    NSArray *batch=windowBatch(node,walk);
    if(!batch)return;
    NSString *role=windowString(windowAt(batch,0));
    NSString *subrole=windowString(windowAt(batch,1));
    // A visible password field makes the whole window ineligible, not just that field.
    if([subrole isEqualToString:(__bridge NSString *)kAXSecureTextFieldSubrole]){walk->secure=true;return;}
    bool flag=false;id protected=windowAt(batch,2);
    if(protected && (!windowBool(protected,&flag)||flag)){walk->secure=true;return;}
    if(!role || windowSkippedRole(role) || (subrole && windowSkippedSubrole(subrole)))return;
    // Raw text keeps boundary spaces so inline runs rejoin correctly. A whitespace-only run is
    // kept as one newline when it is a line break and dropped otherwise.
    NSString *piece=windowPiece(node,role,walk);
    if(piece.length && ![piece stringByTrimmingCharactersInSet:NSCharacterSet.whitespaceAndNewlineCharacterSet].length)piece=[piece containsString:@"\n"]?@"\n":nil;
    if(!walk->url && [role isEqualToString:@"AXWebArea"]){
        id url=windowAttribute(node,CFSTR("AXURL"),walk->until,walk->guard,walk->context);
        if([url isKindOfClass:NSURL.class])walk->url=[(NSURL *)url absoluteString];else walk->url=windowString(url);
        if(!walk->url)walk->url=@"";
    }
    id classes=windowAt(batch,5);NSString *classText=@"";
    if([classes isKindOfClass:NSArray.class]){
        NSMutableArray *names=[NSMutableArray array];
        for(id name in (NSArray *)classes)if([name isKindOfClass:NSString.class]&&[name length]<=48)[names addObject:name];
        classText=[names componentsJoinedByString:@" "];
    }
    NSString *domId=windowString(windowAt(batch,4)) ?: @"";
    NSString *label=piece.length ? @"" : (windowString(windowAt(batch,6)) ?: @"");
    bool focused=walk->focused && CFEqual(node,walk->focused);
    [walk->dump appendFormat:@"n\t%u\t%@\t%@\t%@\t%@\t%@\t%@\t%@\n",depth,windowEscape(role,64),windowEscape(subrole ?: @"",64),focused?@"F":@"-",windowEscape(domId,64),windowEscape(classText,WINDOW_MAX_FIELD),windowEscape(piece,WINDOW_MAX_PIECE),windowEscape(label,120)];
    // Text controls expose their own runs as children; the value above already covers them.
    if([role isEqualToString:(__bridge NSString *)kAXTextAreaRole]||[role isEqualToString:(__bridge NSString *)kAXTextFieldRole]||[role isEqualToString:(__bridge NSString *)kAXStaticTextRole])return;
    // The whole document, not just the scrolled viewport: the thread being answered may be partly off screen.
    id children=windowAt(batch,3);
    if(![children isKindOfClass:NSArray.class] || ![children count])children=windowAttribute(node,kAXVisibleChildrenAttribute,walk->until,walk->guard,walk->context);
    if(![children isKindOfClass:NSArray.class])return;
    NSArray *list=children;NSUInteger count=list.count;
    // A very long sibling list keeps its head and its tail: the latest message is last.
    NSUInteger head=count>WINDOW_MAX_CHILDREN?WINDOW_MAX_CHILDREN/2:count;
    for(NSUInteger index=0;index<count;index++){
        if(index>=head && index<count-(count>WINDOW_MAX_CHILDREN?WINDOW_MAX_CHILDREN/2:0))continue;
        id child=list[index];
        if(windowElement(child))windowCollect(windowElement(child),depth+1,walk);
        if(walk->secure)return;
    }
}
// Chromium applications build the web accessibility tree only once a client asks for it.
static bool windowIsChromium(NSString *bundle) {
    static NSArray *prefixes;static dispatch_once_t once;
    dispatch_once(&once,^{prefixes=@[@"com.google.Chrome",@"org.chromium.Chromium",@"com.microsoft.edgemac",@"com.brave.Browser",@"company.thebrowser.Browser",@"com.operasoftware.Opera",@"com.vivaldi.Vivaldi"];});
    for(NSString *prefix in prefixes)if([bundle hasPrefix:prefix])return true;
    return false;
}
void jargon_context_window_capture(WindowGuard guard,WindowAdmission admit,void *context,WindowInfo *output) {
    @autoreleasepool {
        if(!output)return;memset(output,0,sizeof(*output));
        if(!guard||!admit||!guard(context)){output->reason=8;return;}
        double until=windowNow()+0.700;
        if(!AXIsProcessTrusted()){output->reason=1;return;}
        NSRunningApplication *front=windowFront(until);
        NSString *bundle=front.bundleIdentifier;
        // Unidentifiable processes are never a source; the Rust policy owns the allow/deny decision.
        if(!front||front.terminated||front.processIdentifier==getpid()||!bundle.length){output->reason=2;return;}
        NSString *version=front.bundleURL ? windowString([[NSBundle bundleWithURL:front.bundleURL] objectForInfoDictionaryKey:@"CFBundleShortVersionString"]) : nil;
        if(!version.length)version=@"unversioned";
        char osbuild[64]={0};size_t oslength=sizeof(osbuild);
        if(sysctlbyname("kern.osversion",osbuild,&oslength,NULL,0)||!admit(context,bundle.UTF8String,version.UTF8String,osbuild)){output->reason=2;return;}
        // A password field anywhere holds secure input; never read around it.
        if(IsSecureEventInputEnabled()){output->reason=3;return;}
        id app=CFBridgingRelease(AXUIElementCreateApplication(front.processIdentifier));
        // Ask a Chromium browser to expose its web content to accessibility clients (idempotent,
        // local, and harmless to other apps). The first press after launch may still see a thin tree.
        if(windowIsChromium(bundle) && windowElement(app))AXUIElementSetAttributeValue(windowElement(app),CFSTR("AXManualAccessibility"),kCFBooleanTrue);
        id win=windowAttribute(windowElement(app),kAXFocusedWindowAttribute,until,guard,context);
        AXUIElementRef window=windowElement(win);
        if(!window){output->reason=windowNow()>=until?7:6;return;}
        id focused=windowAttribute(windowElement(app),kAXFocusedUIElementAttribute,until,guard,context);
        if(windowElement(focused) && [windowString(windowAttribute(windowElement(focused),kAXSubroleAttribute,until,guard,context)) isEqualToString:(__bridge NSString *)kAXSecureTextFieldSubrole]){output->reason=3;return;}
        bool flag=false;
        if(windowBool(windowAttribute(window,kAXMinimizedAttribute,until,guard,context),&flag)&&flag){output->reason=3;return;}
        NSString *document=windowString(windowAttribute(window,kAXDocumentAttribute,until,guard,context));
        NSString *title=windowString(windowAttribute(window,kAXTitleAttribute,until,guard,context)) ?: @"";
        CGRect bounds;bool hasBounds=windowRect(window,&bounds,until,guard,context);
        // The focused field gets its own short deadline so a slow editor cannot starve the walk.
        NSString *focusLine=windowElement(focused) ? windowFocusLine(windowElement(focused),MIN(until,windowNow()+0.150),guard,context) : @"";
        // The walk stops early enough to recheck the source before the hard deadline.
        WindowWalk walk={0,false,false,until,MIN(windowNow()+0.480,until-0.08),guard,context,windowElement(focused),[NSMutableString string],nil};
        windowCollect(window,0,&walk);
        if(walk.secure){output->reason=3;return;}
        if(!guard(context)){output->reason=8;return;}
        if(!walk.nodes||!walk.dump.length){output->reason=windowNow()>=until?7:5;return;}
        NSString *url=walk.url.length ? walk.url : (document ?: @"");
        NSString *text=[NSString stringWithFormat:@"JARGON-AX1\napp\t%@\ntitle\t%@\nurl\t%@\nclipped\t%d\n%@%@",windowEscape(bundle,128),windowEscape(title,300),windowEscape(url,300),walk.clipped?1:0,focusLine,walk.dump];
        NSData *bytes=[text dataUsingEncoding:NSUTF8StringEncoding];
        if(!bytes.length||bytes.length>WINDOW_MAX_DUMP+16384||memchr(bytes.bytes,0,bytes.length)){output->reason=6;return;}
        NSRunningApplication *current=windowFront(until);
        id afterWindow=windowAttribute(windowElement(app),kAXFocusedWindowAttribute,until,guard,context);
        NSString *afterDocument=windowString(windowAttribute(window,kAXDocumentAttribute,until,guard,context));
        int code=0;
        if(!current||current.processIdentifier!=front.processIdentifier||![current.launchDate isEqualToDate:front.launchDate]||!windowElement(afterWindow)||!CFEqual(window,windowElement(afterWindow))||!((!document.length&&!afterDocument.length)||[document isEqualToString:afterDocument]))code=4;
        if(IsSecureEventInputEnabled())code=3;
        if(!guard(context))code=8;else if(!code&&windowNow()>=until)code=7;
        if(code){output->reason=code;return;}
        NSString *identity=[NSString stringWithFormat:@"%d:%@:%lu:%@",front.processIdentifier,front.launchDate,(unsigned long)CFHash(window),document ?: @""];
        NSData *identityBytes=[identity dataUsingEncoding:NSUTF8StringEncoding];unsigned char digest[CC_SHA256_DIGEST_LENGTH];CC_SHA256(identityBytes.bytes,(CC_LONG)identityBytes.length,digest);
        for(unsigned i=0;i<CC_SHA256_DIGEST_LENGTH;i++)snprintf((char *)output->source_digest+i*2,3,"%02x",digest[i]);
        // The Rust side replaces start/length with those of the rendered transcript.
        output->start=0;output->length=1;output->truncated=walk.clipped;
        if(hasBounds){output->has_bounds=true;output->bounds[0]=bounds.origin.x;output->bounds[1]=bounds.origin.y;output->bounds[2]=bounds.size.width;output->bounds[3]=bounds.size.height;}
        NSString *label=front.localizedName.length && [front.localizedName lengthOfBytesUsingEncoding:NSUTF8StringEncoding]<=120 ? front.localizedName : @"Focused app";
        strlcpy((char *)output->source_app,label.UTF8String,sizeof(output->source_app));strlcpy((char *)output->document_label,"Focused window text",sizeof(output->document_label));
        output->text=strdup(text.UTF8String);
    }
}
void jargon_window_release_string(char *text) {if(text){volatile unsigned char *bytes=(volatile unsigned char *)text;size_t length=strlen(text);while(length--)*bytes++=0;free(text);}}
