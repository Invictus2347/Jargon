#import <Foundation/Foundation.h>
#import <Vision/Vision.h>
#import <CoreGraphics/CoreGraphics.h>
#import <stdatomic.h>
#import <stdbool.h>
#import <string.h>

typedef struct { float x,y,width,height,confidence; uint32_t length; unsigned char text[1024]; } JargonOcrRegion;
typedef struct { uint32_t count; int32_t reason; bool truncated; JargonOcrRegion regions[64]; } JargonOcrOutput;
// No disk, URL, screenshot, logging or network APIs. Caller retains RGBA until this returns.
void jargon_ocr_recognize(unsigned char *rgba,size_t len,uint32_t width,uint32_t height,
 uint32_t timeout_ms,bool (*current)(void *),void *context,JargonOcrOutput *out) {
 if(!out)return;memset(out,0,sizeof(*out));out->reason=1;
 if(!rgba||!out||width==0||height==0||width>2048||height>2048||
  (uint64_t)width*height>2000000||len!=(size_t)width*height*4||!timeout_ms||!current||!current(context))return;
 @autoreleasepool {
  CGColorSpaceRef space=CGColorSpaceCreateDeviceRGB();
  CGDataProviderRef provider=CGDataProviderCreateWithData(NULL,rgba,len,NULL);
  CGImageRef pixels=CGImageCreate(width,height,8,32,width*4,space,kCGImageAlphaPremultipliedLast|kCGBitmapByteOrder32Big,provider,NULL,false,kCGRenderingIntentDefault);
  CGColorSpaceRelease(space);CGDataProviderRelease(provider);if(!pixels)return;
  VNRecognizeTextRequest *request=[VNRecognizeTextRequest new];
  request.recognitionLevel=VNRequestTextRecognitionLevelFast;request.usesLanguageCorrection=NO;
  request.recognitionLanguages=@[@"en-US"];request.preferBackgroundProcessing=YES;
  VNImageRequestHandler *handler=[[VNImageRequestHandler alloc] initWithCGImage:pixels options:@{}];
  __block atomic_bool finished=false;__block atomic_int stopped=0;
  uint64_t deadline=clock_gettime_nsec_np(CLOCK_UPTIME_RAW)+(uint64_t)timeout_ms*1000000;
  dispatch_group_t monitor=dispatch_group_create();
  dispatch_group_async(monitor,dispatch_get_global_queue(QOS_CLASS_USER_INITIATED,0),^{
   while(!atomic_load(&finished)) {
    int reason=!current(context)?3:(clock_gettime_nsec_np(CLOCK_UPTIME_RAW)>=deadline?2:0);
    if(reason){atomic_store(&stopped,reason);[request cancel];break;}
    [NSThread sleepForTimeInterval:0.005];
   }
  });
  NSError *error=nil;BOOL success=[handler performRequests:@[request] error:&error];
  atomic_store(&finished,true);dispatch_group_wait(monitor,DISPATCH_TIME_FOREVER);
  int reason=atomic_load(&stopped);
  if(!current(context))reason=3;
  if(!reason&&clock_gettime_nsec_np(CLOCK_UPTIME_RAW)>=deadline)reason=2;
  if(reason)out->reason=reason;
  else if(success&&!error) {
   for(VNRecognizedTextObservation *observation in request.results) {
    if(out->count>=64){out->truncated=true;break;}
    VNRecognizedText *candidate=[[observation topCandidates:1] firstObject];if(!candidate)continue;
    NSData *text=[candidate.string dataUsingEncoding:NSUTF8StringEncoding];if(!text.length)continue;
    if(text.length>=1024){out->truncated=true;continue;}
    JargonOcrRegion *region=&out->regions[out->count++];CGRect bounds=observation.boundingBox;
    region->x=bounds.origin.x;region->y=1-bounds.origin.y-bounds.size.height;
    region->width=bounds.size.width;region->height=bounds.size.height;region->confidence=candidate.confidence;
    region->length=(uint32_t)text.length;memcpy(region->text,text.bytes,text.length);
   }
   out->reason=out->count?0:4;
  }
  handler=nil;request=nil;CGImageRelease(pixels);
 }
}
