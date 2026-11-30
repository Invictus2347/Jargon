#import <AppKit/AppKit.h>
#import <ApplicationServices/ApplicationServices.h>
#import <ScreenCaptureKit/ScreenCaptureKit.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdlib.h>
#include <string.h>
#include <math.h>
// ScreenCaptureKit scales on the GPU, so a smaller capture is the cheapest place to save time and upload
// bytes. Providers resize anything larger themselves (Anthropic: 1568 px on the long edge or ~1.15 MP;
// OpenAI scales to a 768 px short side), so the extra pixels only cost encode time, upload and server-side
// resizing. The Rust side still accepts up to 2048 px / 2 MP; this is the size the capture asks for.
static const double kCaptureMaxEdge=1568.0;
static const double kCaptureMaxPixels=1150000.0;
static void wipe(void *memory,size_t len){volatile uint8_t *bytes=memory;while(len--)*bytes++=0;}
typedef struct { uint32_t window_id; int32_t pid; double x,y,width,height; char bundle[256],version[128],os[128]; uint32_t displays[16],display_count; } JargonImageSource;
typedef struct { uint8_t *bytes; size_t len; uint32_t width,height; int32_t reason; } JargonImagePixels;
// Pure policy hook is also exercised without accessing the user's window.
bool jargon_image_sensitive_eligible(bool ax_allowed,bool focused_available,bool subrole_known,bool secure) {
    return ax_allowed && focused_available && subrole_known && !secure;
}
extern Boolean IsSecureEventInputEnabled(void);
// "Known" includes known-absent: most controls have no subrole, and an app may have
// nothing focused. Only an Accessibility failure (timeout, cannot complete) or an
// actual secure field makes the source ineligible.
static bool ax_absent(AXError error){return error==kAXErrorNoValue||error==kAXErrorAttributeUnsupported;}
static bool source_focus_is_safe(pid_t pid) {
    if(!AXIsProcessTrusted()||pid<=0||pid==getpid()||IsSecureEventInputEnabled())return false;
    AXUIElementRef app=AXUIElementCreateApplication(pid);AXUIElementSetMessagingTimeout(app,0.15);
    CFTypeRef focused=NULL,subrole=NULL;
    AXError focusError=AXUIElementCopyAttributeValue(app,kAXFocusedUIElementAttribute,&focused);
    bool hasFocus=focusError==kAXErrorSuccess && focused && CFGetTypeID(focused)==AXUIElementGetTypeID();
    bool focusedAvailable=hasFocus||ax_absent(focusError);
    bool subroleKnown=!hasFocus,secure=false;
    if(hasFocus){AXUIElementSetMessagingTimeout((AXUIElementRef)focused,0.15);AXError subroleError=AXUIElementCopyAttributeValue((AXUIElementRef)focused,kAXSubroleAttribute,&subrole);
      bool text=subroleError==kAXErrorSuccess && subrole && CFGetTypeID(subrole)==CFStringGetTypeID();
      subroleKnown=text||ax_absent(subroleError)||(subroleError==kAXErrorSuccess&&!subrole);secure=text&&CFEqual(subrole,kAXSecureTextFieldSubrole);}
    bool allowed=jargon_image_sensitive_eligible(AXIsProcessTrusted(),focusedAvailable,subroleKnown,secure);
    if(subrole)CFRelease(subrole);if(focused)CFRelease(focused);CFRelease(app);return allowed;
}
static bool source_equal(JargonImageSource a,JargonImageSource b){return a.window_id==b.window_id&&a.pid==b.pid&&a.x==b.x&&a.y==b.y&&a.width==b.width&&a.height==b.height&&strcmp(a.bundle,b.bundle)==0&&strcmp(a.version,b.version)==0&&strcmp(a.os,b.os)==0&&a.display_count==b.display_count&&memcmp(a.displays,b.displays,sizeof(a.displays))==0;}
static bool window_info(uint32_t window_id, int32_t pid, JargonImageSource *out) {
    if(pid==getpid()||pid<=0)return false;
    NSRunningApplication *app=[NSRunningApplication runningApplicationWithProcessIdentifier:pid];
    if(!app||app.terminated||!app.bundleIdentifier||[app.bundleIdentifier isEqualToString:NSBundle.mainBundle.bundleIdentifier])return false;
    NSArray *windows=CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly|kCGWindowListExcludeDesktopElements,kCGNullWindowID));
    for(NSDictionary *info in windows){if([info[(id)kCGWindowNumber] unsignedIntValue]!=window_id||[info[(id)kCGWindowOwnerPID] intValue]!=pid||[info[(id)kCGWindowLayer] intValue]!=0||![info[(id)kCGWindowIsOnscreen] boolValue])continue;
      CGRect bounds; if(!CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)info[(id)kCGWindowBounds],&bounds)||CGRectIsEmpty(bounds)||!isfinite(bounds.origin.x)||!isfinite(bounds.origin.y))return false;
      NSString *version=[[NSBundle bundleWithURL:app.bundleURL] objectForInfoDictionaryKey:@"CFBundleVersion"];if(!version)return false;
      memset(out,0,sizeof(*out));out->window_id=window_id;out->pid=pid;out->x=bounds.origin.x;out->y=bounds.origin.y;out->width=bounds.size.width;out->height=bounds.size.height;
      if(strlen(app.bundleIdentifier.UTF8String)>=sizeof(out->bundle)||strlen(version.UTF8String)>=sizeof(out->version))return false;
      if(CGGetDisplaysWithRect(bounds,16,out->displays,&out->display_count)!=kCGErrorSuccess||out->display_count==0)return false;
      strlcpy(out->bundle,app.bundleIdentifier.UTF8String,sizeof(out->bundle));strlcpy(out->version,version.UTF8String,sizeof(out->version));strlcpy(out->os,NSProcessInfo.processInfo.operatingSystemVersionString.UTF8String,sizeof(out->os));return true;
    }return false;
}
bool jargon_image_bind(JargonImageSource *out) {
    if(!out||!CGPreflightScreenCaptureAccess()||!AXIsProcessTrusted())return false;
    NSRunningApplication *front=NSWorkspace.sharedWorkspace.frontmostApplication;if(!front||front.processIdentifier==getpid()||!source_focus_is_safe(front.processIdentifier))return false;
    AXUIElementRef app=AXUIElementCreateApplication(front.processIdentifier);AXUIElementSetMessagingTimeout(app,0.15);CFTypeRef focused=NULL,window=NULL,position=NULL,size=NULL,subrole=NULL;
    bool ok=false;do{
      // Secure-field eligibility was decided by source_focus_is_safe above.
      if(AXUIElementCopyAttributeValue(app,kAXFocusedWindowAttribute,&window)!=kAXErrorSuccess)break;
      AXUIElementSetMessagingTimeout((AXUIElementRef)window,0.15);
      if(AXUIElementCopyAttributeValue((AXUIElementRef)window,kAXPositionAttribute,&position)!=kAXErrorSuccess||AXUIElementCopyAttributeValue((AXUIElementRef)window,kAXSizeAttribute,&size)!=kAXErrorSuccess)break;
      CGPoint point;CGSize extent;if(CFGetTypeID(position)!=AXValueGetTypeID()||CFGetTypeID(size)!=AXValueGetTypeID()||!AXValueGetValue((AXValueRef)position,kAXValueCGPointType,&point)||!AXValueGetValue((AXValueRef)size,kAXValueCGSizeType,&extent))break;
      NSArray *windows=CFBridgingRelease(CGWindowListCopyWindowInfo(kCGWindowListOptionOnScreenOnly|kCGWindowListExcludeDesktopElements,kCGNullWindowID));unsigned matches=0;JargonImageSource candidate={0};
      for(NSDictionary *info in windows){if([info[(id)kCGWindowOwnerPID]intValue]!=front.processIdentifier)continue;JargonImageSource item;if(window_info([info[(id)kCGWindowNumber]unsignedIntValue],front.processIdentifier,&item)&&fabs(item.x-point.x)<0.5&&fabs(item.y-point.y)<0.5&&fabs(item.width-extent.width)<0.5&&fabs(item.height-extent.height)<0.5){candidate=item;matches++;}}
      if(matches==1){*out=candidate;ok=true;}
    }while(false);
    if(subrole)CFRelease(subrole);if(size)CFRelease(size);if(position)CFRelease(position);if(window)CFRelease(window);if(focused)CFRelease(focused);CFRelease(app);return ok;
}
bool jargon_image_verify(const JargonImageSource *source){if(!source||!CGPreflightScreenCaptureAccess()||!AXIsProcessTrusted()||!source_focus_is_safe(source->pid))return false;pid_t front=NSWorkspace.sharedWorkspace.frontmostApplication.processIdentifier;if(front!=source->pid&&front!=getpid())return false;JargonImageSource current;return window_info(source->window_id,source->pid,&current)&&source_equal(*source,current);}
@interface JargonScreenshotResult:NSObject
@property(nonatomic) BOOL closed;
@property(nonatomic) NSMutableData *bytes;
@property(nonatomic) uint32_t width;
@property(nonatomic) uint32_t height;
@end
@implementation JargonScreenshotResult
@end
void jargon_image_capture(const JargonImageSource *source,uint32_t timeout_ms,bool (*current)(void *),void *context,JargonImagePixels *out){
    memset(out,0,sizeof(*out));out->reason=1;if(!source||timeout_ms==0||!current||!current(context)||!jargon_image_verify(source)||NSThread.isMainThread)return;
    if(@available(macOS 14.0,*)){
      JargonImageSource expected=*source;JargonScreenshotResult *result=[JargonScreenshotResult new];dispatch_semaphore_t ready=dispatch_semaphore_create(0);
      [SCShareableContent getShareableContentExcludingDesktopWindows:YES onScreenWindowsOnly:YES completionHandler:^(SCShareableContent *content,NSError *error){
        @synchronized(result){if(result.closed||!current(context))return;}
        if(error){dispatch_semaphore_signal(ready);return;}SCWindow *chosen=nil;for(SCWindow *window in content.windows){if(window.windowID==expected.window_id&&window.owningApplication.processID==expected.pid&&window.onScreen){chosen=window;break;}}
        if(!chosen||!CGRectEqualToRect(chosen.frame,CGRectMake(expected.x,expected.y,expected.width,expected.height))){dispatch_semaphore_signal(ready);return;}
        SCContentFilter *filter=[[SCContentFilter alloc]initWithDesktopIndependentWindow:chosen];double scale=filter.pointPixelScale;double w=expected.width*scale,h=expected.height*scale;
        if(!isfinite(w)||!isfinite(h)||w<=0||h<=0){dispatch_semaphore_signal(ready);return;}double reduction=fmin(1.0,fmin(kCaptureMaxEdge/fmax(w,h),sqrt(kCaptureMaxPixels/(w*h))));
        SCStreamConfiguration *config=[SCStreamConfiguration new];config.width=MAX(1,(size_t)floor(w*reduction));config.height=MAX(1,(size_t)floor(h*reduction));config.showsCursor=NO;config.scalesToFit=YES;config.ignoreShadowsSingleWindow=YES;
        @synchronized(result){if(result.closed||!current(context)||!jargon_image_verify(&expected))return;
        [SCScreenshotManager captureImageWithFilter:filter configuration:config completionHandler:^(CGImageRef image,NSError *captureError){
          @synchronized(result){if(result.closed||!current(context)){dispatch_semaphore_signal(ready);return;}
            if(image&&!captureError){size_t width=CGImageGetWidth(image),height=CGImageGetHeight(image);if(width>0&&height>0&&width<=2048&&height<=2048&&width*height<=2000000){
              NSMutableData *pixels=[NSMutableData dataWithLength:width*height*4];CGColorSpaceRef rgb=CGColorSpaceCreateDeviceRGB();CGContextRef ctx=CGBitmapContextCreate(pixels.mutableBytes,width,height,8,width*4,rgb,kCGImageAlphaPremultipliedLast|kCGBitmapByteOrder32Big);
              if(ctx){CGContextTranslateCTM(ctx,0,height);CGContextScaleCTM(ctx,1,-1);CGContextDrawImage(ctx,CGRectMake(0,0,width,height),image);CGContextRelease(ctx);result.bytes=pixels;result.width=(uint32_t)width;result.height=(uint32_t)height;}CGColorSpaceRelease(rgb);
            }}
          }dispatch_semaphore_signal(ready);
        }];}
      }];
      long timedOut=dispatch_semaphore_wait(ready,dispatch_time(DISPATCH_TIME_NOW,MIN(timeout_ms,1500)*NSEC_PER_MSEC));
      @synchronized(result){result.closed=YES;if(!timedOut&&current(context)&&result.bytes&&jargon_image_verify(&expected)){out->len=result.bytes.length;out->bytes=malloc(out->len);if(out->bytes){memcpy(out->bytes,result.bytes.bytes,out->len);out->width=result.width;out->height=result.height;out->reason=0;}}if(result.bytes){wipe(result.bytes.mutableBytes,result.bytes.length);result.bytes=nil;}}
    }
}
void jargon_image_free(uint8_t *bytes,size_t len){if(bytes){wipe(bytes,len);free(bytes);}}
