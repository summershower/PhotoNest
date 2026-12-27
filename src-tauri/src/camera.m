#import <ImageCaptureCore/ImageCaptureCore.h>

// All ImageCaptureCore objects are confined to the main queue. The Rust worker
// only gets JSON and copied byte ranges. No object pointers cross this bridge.
@interface CameraBrowser : NSObject <ICDeviceBrowserDelegate, ICCameraDeviceDelegate>
@property(strong) ICDeviceBrowser *browser;
@property(strong) NSMutableDictionary<NSString *,ICCameraDevice *> *devices;
@property(strong) NSMutableDictionary<NSString *,ICCameraFile *> *files;
@property(strong) NSMutableSet *ready;
@property(strong) NSMutableDictionary *errors;
@end
static CameraBrowser *monitor;
static NSString *identity(ICDevice *d) {
    return d.serialNumberString ?: d.UUIDString ?: d.persistentIDString;
}
@implementation CameraBrowser
- (instancetype)init {
    if ((self=[super init])) {
        _devices=[NSMutableDictionary new]; _files=[NSMutableDictionary new];
        _ready=[NSMutableSet new]; _errors=[NSMutableDictionary new];
        _browser=[ICDeviceBrowser new]; _browser.delegate=self;
        _browser.browsedDeviceTypeMask=(ICDeviceTypeMask)(ICDeviceTypeMaskCamera | (NSUInteger)ICDeviceLocationTypeMaskLocal);
        [_browser start];
    }
    return self;
}
- (void)deviceBrowser:(ICDeviceBrowser *)b didAddDevice:(ICDevice *)d moreComing:(BOOL)more {
    if (d.usbVendorID!=0x05ac || ![d isKindOfClass:ICCameraDevice.class] || !identity(d).length) return;
    self.devices[identity(d)]=(ICCameraDevice *)d;
    d.delegate=self;
}
- (void)deviceBrowser:(ICDeviceBrowser *)b didRemoveDevice:(ICDevice *)d moreGoing:(BOOL)more {
    [self didRemoveDevice:d];
}
- (void)didRemoveDevice:(ICDevice *)d {
    NSString *key=identity(d);
    if (!key || self.devices[key]!=d) return;
    [self.devices removeObjectForKey:key]; [self.ready removeObject:key]; [self.errors removeObjectForKey:key];
    [self.files removeAllObjects];
}
- (void)device:(ICDevice *)d didCloseSessionWithError:(NSError *)err {
    if(identity(d)) [self.ready removeObject:identity(d)];
}
- (void)device:(ICDevice *)d didOpenSessionWithError:(NSError *)err {
    if(err && identity(d)) self.errors[identity(d)]=err.localizedDescription;
}
- (void)deviceDidBecomeReadyWithCompleteContentCatalog:(ICCameraDevice *)d {
    if(identity(d)) [self.ready addObject:identity(d)];
}
- (void)cameraDeviceDidRemoveAccessRestriction:(ICDevice *)d {}
- (void)cameraDeviceDidEnableAccessRestriction:(ICDevice *)d {}
- (void)cameraDevice:(ICCameraDevice *)d didAddItems:(NSArray *)items {}
- (void)cameraDevice:(ICCameraDevice *)d didRemoveItems:(NSArray *)items {}
- (void)cameraDevice:(ICCameraDevice *)d didRenameItems:(NSArray *)items {}
- (void)cameraDeviceDidChangeCapability:(ICCameraDevice *)d {}
- (void)cameraDevice:(ICCameraDevice *)d didReceivePTPEvent:(NSData *)event {}
- (void)cameraDevice:(ICCameraDevice *)d didReceiveThumbnail:(CGImageRef)t forItem:(ICCameraItem *)i error:(NSError *)e {}
- (void)cameraDevice:(ICCameraDevice *)d didReceiveMetadata:(NSDictionary *)m forItem:(ICCameraItem *)i error:(NSError *)e {}
@end

static void addFile(ICCameraItem *item,NSMutableArray *items,NSMutableSet *seen,NSDateFormatter *fmt) {
    if (![item isKindOfClass:ICCameraFile.class] || [seen containsObject:item]) return;
    [seen addObject:item];
    ICCameraFile *file=(ICCameraFile *)item;
    NSString *name=file.name ?: file.originalFilename ?: @"";
    NSString *handle=NSUUID.UUID.UUIDString;
    monitor.files[handle]=file;
    NSDate *date=file.exifCreationDate ?: file.fileCreationDate ?: file.creationDate;
    NSDate *changed=file.fileModificationDate ?: file.modificationDate;
    NSString *key=[NSString stringWithFormat:@"%@/%@/%@",file.originatingAssetID ?: @"", file.parentFolder.name ?: @"", name];
    [items addObject:@{@"handle":handle,@"key":key,@"name":name,@"size":@(MAX(0,file.fileSize)),
        @"date":date?[fmt stringFromDate:date]:@"",
        @"revision":changed?@(changed.timeIntervalSince1970).stringValue:@"",
        @"group":file.groupUUID ?: @""}];
    for (ICCameraItem *sidecar in file.sidecarFiles) addFile(sidecar,items,seen,fmt);
    if(file.pairedRawImage) addFile(file.pairedRawImage,items,seen,fmt);
}
char *pn_list(const char *device, int start) {
    __block char *result=NULL;
    dispatch_sync(dispatch_get_main_queue(), ^{
        if(!monitor) monitor=[CameraBrowser new];
        NSMutableArray *items=[NSMutableArray new];
        id response=items;
        if (!device) {
            for (NSString *key in monitor.devices)
                [items addObject:@{@"id":key,@"name":monitor.devices[key].name ?: @"iPhone"}];
        } else {
            NSString *key=[NSString stringWithUTF8String:device];
            ICCameraDevice *d=monitor.devices[key];
            if (!d) response=@{@"error":@"设备已断开"};
            else if (d.isAccessRestrictedAppleDevice) response=@{@"error":@"请解锁 iPhone 并信任此电脑，再重试"};
            else if (start && !d.hasOpenSession) {
                [monitor.errors removeObjectForKey:key];
                d.mediaPresentation=ICMediaPresentationOriginalAssets;
                [d requestOpenSession];
                response=NSNull.null;
            } else if(monitor.errors[key]) response=@{@"error":monitor.errors[key]};
            else if(![monitor.ready containsObject:key]) response=NSNull.null;
            else {
                [monitor.files removeAllObjects];
                NSDateFormatter *fmt=[NSDateFormatter new];
                fmt.locale=[NSLocale localeWithLocaleIdentifier:@"en_US_POSIX"];
                fmt.dateFormat=@"yyyy-MM-dd HH:mm:ss";
                NSMutableSet *seen=[NSMutableSet new];
                for (ICCameraItem *f in d.mediaFiles) addFile(f,items,seen,fmt);
            }
        }
        NSData *data=[NSJSONSerialization dataWithJSONObject:response options:NSJSONWritingFragmentsAllowed error:nil];
        if(data) result=strdup([[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding].UTF8String);
    });
    return result;
}
void pn_free(char *ptr){free(ptr);}
long pn_read(const char *handle,long offset,void *dst,long length){
    @autoreleasepool {
        NSString *key=[NSString stringWithUTF8String:handle];
        dispatch_semaphore_t wait=dispatch_semaphore_create(0);
        __block NSData *bytes=nil;
        dispatch_async(dispatch_get_main_queue(), ^{
            ICCameraFile *f=monitor.files[key];
            if(!f){dispatch_semaphore_signal(wait);return;}
            [f requestReadDataAtOffset:offset length:length completion:^(NSData *data, NSError *error){
                if (!error) bytes=data;
                dispatch_semaphore_signal(wait);
            }];
        });
        if (dispatch_semaphore_wait(wait,dispatch_time(DISPATCH_TIME_NOW,60*NSEC_PER_SEC)) || !bytes.length || bytes.length>(NSUInteger)length) return -1;
        memcpy(dst,bytes.bytes,bytes.length);
        return bytes.length;
    }
}
