#import <AppKit/AppKit.h>
#import <CoreGraphics/CoreGraphics.h>
#import <dispatch/dispatch.h>
#import <limits.h>
#import <math.h>
#import <stdatomic.h>
#import <string.h>

typedef struct {
    int detected;
    int onscreen;
    int wx;
    int wy;
    int ww;
    int wh;
    int sx;
    int sy;
    int sw;
    int sh;
    int wechat_frontmost;
    int weslack_frontmost;
    char title[256];
} WeSlackMacWindowProbe;

typedef struct {
    int x;
    int y;
    int w;
    int h;
    int frame_x;
    int frame_y;
    int frame_w;
    int frame_h;
} WeSlackCachedScreen;

typedef void (*WeSlackFrontmostCallback)(int wechat_frontmost, int weslack_frontmost);

static atomic_int g_wechat_frontmost = 0;
static atomic_int g_weslack_frontmost = 0;
static WeSlackFrontmostCallback g_frontmost_cb = NULL;

static WeSlackCachedScreen g_screens[16];
static int g_screen_count = 0;
static NSObject *g_screen_lock = nil;
static id g_workspace_observer = nil;
static id g_screen_observer = nil;

static NSString *const kWeChatBundleId = @"com.tencent.xinWeChat";
static NSString *const kWeSlackBundleId = @"io.weslack.sidecar";

static void refresh_frontmost_flags_on_main(BOOL notify_cb) {
    NSRunningApplication *front = [[NSWorkspace sharedWorkspace] frontmostApplication];
    NSString *bid = front.bundleIdentifier ?: @"";
    int is_wechat = [bid isEqualToString:kWeChatBundleId] ? 1 : 0;
    int is_weslack = [bid isEqualToString:kWeSlackBundleId] ? 1 : 0;
    atomic_store(&g_wechat_frontmost, is_wechat);
    atomic_store(&g_weslack_frontmost, is_weslack);
    if (notify_cb && g_frontmost_cb != NULL) {
        g_frontmost_cb(is_wechat, is_weslack);
    }
}

static void refresh_screens_on_main(void) {
    NSArray<NSScreen *> *screens = [NSScreen screens];
    if (screens == nil || screens.count == 0) {
        return;
    }
    CGFloat primaryHeight = screens[0].frame.size.height;
    WeSlackCachedScreen next_screens[16];
    int count = 0;
    for (NSScreen *screen in screens) {
        if (count >= 16) break;
        NSRect frame = screen.frame;
        NSRect vf = screen.visibleFrame;
        // 将 AppKit 左下角原点坐标转换为与 CoreGraphics / Tauri 一致的左上角原点坐标
        int cg_fx = (int)llround(frame.origin.x);
        int cg_fy = (int)llround(primaryHeight - (frame.origin.y + frame.size.height));
        int cg_fw = (int)llround(frame.size.width);
        int cg_fh = (int)llround(frame.size.height);

        int cg_vx = (int)llround(vf.origin.x);
        int cg_vy = (int)llround(primaryHeight - (vf.origin.y + vf.size.height));
        int cg_vw = (int)llround(vf.size.width);
        int cg_vh = (int)llround(vf.size.height);

        next_screens[count].x = cg_vx;
        next_screens[count].y = cg_vy;
        next_screens[count].w = cg_vw;
        next_screens[count].h = cg_vh;
        next_screens[count].frame_x = cg_fx;
        next_screens[count].frame_y = cg_fy;
        next_screens[count].frame_w = cg_fw;
        next_screens[count].frame_h = cg_fh;
        count += 1;
    }
    if (g_screen_lock != nil) {
        @synchronized(g_screen_lock) {
            memcpy(g_screens, next_screens, sizeof(WeSlackCachedScreen) * (size_t)count);
            g_screen_count = count;
        }
    }
}

void weslack_macos_window_observer_init(WeSlackFrontmostCallback cb) {
    g_frontmost_cb = cb;
    if (g_screen_lock == nil) {
        g_screen_lock = [[NSObject alloc] init];
    }
    dispatch_async(dispatch_get_main_queue(), ^{
        @autoreleasepool {
            @try {
                refresh_screens_on_main();
                refresh_frontmost_flags_on_main(NO);

                if (g_workspace_observer == nil) {
                    NSNotificationCenter *wsCenter = [[NSWorkspace sharedWorkspace] notificationCenter];
                    g_workspace_observer = [wsCenter
                        addObserverForName:NSWorkspaceDidActivateApplicationNotification
                                    object:nil
                                     queue:[NSOperationQueue mainQueue]
                                usingBlock:^(NSNotification * _Nonnull note) {
                        (void)note;
                        refresh_frontmost_flags_on_main(YES);
                    }];
                }

                if (g_screen_observer == nil) {
                    g_screen_observer = [[NSNotificationCenter defaultCenter]
                        addObserverForName:NSApplicationDidChangeScreenParametersNotification
                                    object:nil
                                     queue:[NSOperationQueue mainQueue]
                                usingBlock:^(NSNotification * _Nonnull note) {
                        (void)note;
                        refresh_screens_on_main();
                    }];
                }
            } @catch (NSException *exception) {
                (void)exception;
            }
        }
    });
}

static void pick_screen_for_target(int wx, int wy, int ww, int wh, int *sx, int *sy, int *sw, int *sh) {
    WeSlackCachedScreen snapshot[16];
    int count = 0;
    if (g_screen_lock != nil) {
        @synchronized(g_screen_lock) {
            count = g_screen_count;
            if (count > 0) {
                memcpy(snapshot, g_screens, sizeof(WeSlackCachedScreen) * (size_t)count);
            }
        }
    }

    if (count > 0) {
        int cx = wx + ww / 2;
        int cy = wy + wh / 2;
        int best_idx = 0;
        BOOL matched = NO;
        long long best_dist = LLONG_MAX;
        for (int i = 0; i < count; i++) {
            WeSlackCachedScreen s = snapshot[i];
            // 半开区间 [frame_x, frame_x + frame_w) 确保相邻显示器共享边界归属确定、不依赖 NSScreen 枚举顺序
            if (cx >= s.frame_x && cx < s.frame_x + s.frame_w &&
                cy >= s.frame_y && cy < s.frame_y + s.frame_h) {
                best_idx = i;
                matched = YES;
                break;
            }
            long long scx = (long long)s.frame_x + (long long)s.frame_w / 2;
            long long scy = (long long)s.frame_y + (long long)s.frame_h / 2;
            long long dx = (long long)cx - scx;
            long long dy = (long long)cy - scy;
            long long dist = dx * dx + dy * dy;
            if (!matched && dist < best_dist) {
                best_dist = dist;
                best_idx = i;
            }
        }
        *sx = snapshot[best_idx].x;
        *sy = snapshot[best_idx].y;
        *sw = snapshot[best_idx].w;
        *sh = snapshot[best_idx].h;
        return;
    }

    // 线程安全 CoreGraphics 兜底（不依赖 AppKit 主线程）
    CGDirectDisplayID displays[16];
    uint32_t dcount = 0;
    if (CGGetActiveDisplayList(16, displays, &dcount) == kCGErrorSuccess && dcount > 0) {
        int cx = wx + ww / 2;
        int cy = wy + wh / 2;
        CGRect best = CGDisplayBounds(displays[0]);
        for (uint32_t i = 0; i < dcount; i++) {
            CGRect b = CGDisplayBounds(displays[i]);
            if (cx >= (int)b.origin.x && cx < (int)(b.origin.x + b.size.width) &&
                cy >= (int)b.origin.y && cy < (int)(b.origin.y + b.size.height)) {
                best = b;
                break;
            }
        }
        int menu_inset = ((int)llround(best.origin.x) == 0 && (int)llround(best.origin.y) == 0) ? 33 : 0;
        *sx = (int)llround(best.origin.x);
        *sy = (int)llround(best.origin.y) + menu_inset;
        *sw = (int)llround(best.size.width);
        *sh = (int)llround(best.size.height) - menu_inset;
        return;
    }

    *sx = 0;
    *sy = 33;
    *sw = 1470;
    *sh = 923;
}

static BOOL is_wechat_owner(NSString *owner) {
    if (owner == nil) return NO;
    return [owner isEqualToString:@"WeChat"] ||
           [owner isEqualToString:@"微信"] ||
           [owner isEqualToString:@"Weixin"];
}

void weslack_macos_probe_wechat_window(WeSlackMacWindowProbe *out) {
    if (out == NULL) return;
    memset(out, 0, sizeof(WeSlackMacWindowProbe));
    out->wechat_frontmost = atomic_load(&g_wechat_frontmost);
    out->weslack_frontmost = atomic_load(&g_weslack_frontmost);

    @autoreleasepool {
        @try {
            CGWindowListOption opts = kCGWindowListOptionAll | kCGWindowListExcludeDesktopElements;
            CFArrayRef listRef = CGWindowListCopyWindowInfo(opts, kCGNullWindowID);
            if (listRef != NULL) {
                NSArray *windows = CFBridgingRelease(listRef);
                BOOL found = NO;
                int best_onscreen = -1;
                int best_has_title = -1;
                long long best_area = -1;
                int best_x = 0, best_y = 0, best_w = 0, best_h = 0;
                NSString *best_title = @"";

                for (NSDictionary *info in windows) {
                    NSString *owner = info[(id)kCGWindowOwnerName];
                    if (!is_wechat_owner(owner)) continue;

                    NSNumber *layerNum = info[(id)kCGWindowLayer];
                    if (layerNum == nil || [layerNum intValue] != 0) continue;

                    NSDictionary *boundsDict = info[(id)kCGWindowBounds];
                    if (![boundsDict isKindOfClass:[NSDictionary class]]) continue;

                    CGRect rect = CGRectZero;
                    if (!CGRectMakeWithDictionaryRepresentation((__bridge CFDictionaryRef)boundsDict, &rect)) {
                        continue;
                    }
                    int w = (int)llround(rect.size.width);
                    int h = (int)llround(rect.size.height);
                    // 过滤 500x500 无标题占位窗、280x380 小浮窗与 30/33px 菜单栏条，仅保留真实微信主窗口。
                    // 注：macOS 10.15+ 未授录屏权限时 kCGWindowName 会返回 nil，这是预期降级；
                    // 仅凭零权限即可读取的 OwnerName/Layer/Bounds/Onscreen + 尺寸过滤与最大面积排序即可唯一命中主窗口。
                    if (w < 520 || h < 420) continue;

                    NSNumber *onscreenNum = info[(id)kCGWindowIsOnscreen];
                    int onscreen = (onscreenNum != nil && [onscreenNum boolValue]) ? 1 : 0;
                    NSString *winTitle = info[(id)kCGWindowName];
                    NSString *trimmedTitle = [winTitle isKindOfClass:[NSString class]]
                        ? [winTitle stringByTrimmingCharactersInSet:[NSCharacterSet whitespaceAndNewlineCharacterSet]]
                        : @"";
                    int has_title = ([trimmedTitle length] > 0) ? 1 : 0;
                    long long area = (long long)w * (long long)h;

                    BOOL better = NO;
                    if (!found) {
                        better = YES;
                    } else if (onscreen != best_onscreen) {
                        better = (onscreen > best_onscreen);
                    } else if (has_title != best_has_title) {
                        better = (has_title > best_has_title);
                    } else if (area > best_area) {
                        better = YES;
                    }

                    if (better) {
                        found = YES;
                        best_onscreen = onscreen;
                        best_has_title = has_title;
                        best_area = area;
                        best_x = (int)llround(rect.origin.x);
                        best_y = (int)llround(rect.origin.y);
                        best_w = w;
                        best_h = h;
                        best_title = trimmedTitle;
                    }
                }

                if (found) {
                    out->detected = 1;
                    out->onscreen = best_onscreen;
                    out->wx = best_x;
                    out->wy = best_y;
                    out->ww = best_w;
                    out->wh = best_h;
                    pick_screen_for_target(best_x, best_y, best_w, best_h,
                                           &out->sx, &out->sy, &out->sw, &out->sh);
                    const char *utf8 = [best_title UTF8String];
                    if (utf8 != NULL) {
                        strncpy(out->title, utf8, sizeof(out->title) - 1);
                        out->title[sizeof(out->title) - 1] = '\0';
                    }
                    return;
                }
            }
        } @catch (NSException *exception) {
            (void)exception;
        }
    }

    pick_screen_for_target(0, 0, 1, 1, &out->sx, &out->sy, &out->sw, &out->sh);
}

void weslack_macos_get_primary_visible_rect(int *x, int *y, int *w, int *h) {
    int sx = 0, sy = 33, sw = 1470, sh = 923;
    pick_screen_for_target(0, 0, 1, 1, &sx, &sy, &sw, &sh);
    if (x) *x = sx;
    if (y) *y = sy;
    if (w) *w = sw;
    if (h) *h = sh;
}

int weslack_macos_activate_wechat(void) {
    __block int launched_or_found = 0;
    void (^activateBlock)(void) = ^{
        @autoreleasepool {
            @try {
                NSArray<NSRunningApplication *> *apps =
                    [NSRunningApplication runningApplicationsWithBundleIdentifier:kWeChatBundleId];
                if (apps.count > 0) {
                    NSRunningApplication *wechat = apps.firstObject;
                    [wechat unhide];
                    NSURL *bundleUrl = wechat.bundleURL;
                    if (bundleUrl != nil) {
                        NSWorkspaceOpenConfiguration *cfg = [NSWorkspaceOpenConfiguration configuration];
                        cfg.activates = YES;
                        [[NSWorkspace sharedWorkspace] openApplicationAtURL:bundleUrl
                                                              configuration:cfg
                                                          completionHandler:nil];
                    } else {
                        [wechat activateWithOptions:NSApplicationActivateAllWindows];
                    }
                    launched_or_found = 1;
                } else {
                    NSURL *appUrl = [[NSWorkspace sharedWorkspace] URLForApplicationWithBundleIdentifier:kWeChatBundleId];
                    if (appUrl != nil) {
                        NSWorkspaceOpenConfiguration *cfg = [NSWorkspaceOpenConfiguration configuration];
                        cfg.activates = YES;
                        [[NSWorkspace sharedWorkspace] openApplicationAtURL:appUrl
                                                              configuration:cfg
                                                          completionHandler:nil];
                        launched_or_found = 1;
                    }
                }
            } @catch (NSException *exception) {
                (void)exception;
            }
        }
    };
    if ([NSThread isMainThread]) {
        activateBlock();
    } else {
        dispatch_async(dispatch_get_main_queue(), activateBlock);
        launched_or_found = 1;
    }
    return launched_or_found;
}

void weslack_macos_order_front_no_activate(void *ns_window_ptr) {
    // 必须由 Rust 侧在 main thread 持有有效 WebviewWindow 期间同步调用，绝不把裸指针逃逸到异步块中
    if (ns_window_ptr == NULL || ![NSThread isMainThread]) return;
    @autoreleasepool {
        @try {
            NSWindow *win = (__bridge NSWindow *)ns_window_ptr;
            if (win != nil) {
                [win orderFrontRegardless];
            }
        } @catch (NSException *exception) {
            (void)exception;
        }
    }
}
