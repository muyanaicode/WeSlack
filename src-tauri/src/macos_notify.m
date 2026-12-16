#import <AppKit/AppKit.h>
#import <UserNotifications/UserNotifications.h>
#import <dispatch/dispatch.h>

typedef void (*WeSlackNotifyClickCallback)(const char *item_id);

static WeSlackNotifyClickCallback g_weslack_click_cb = NULL;

@interface WeSlackNotificationDelegate : NSObject <UNUserNotificationCenterDelegate>
@end

@implementation WeSlackNotificationDelegate

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
       willPresentNotification:(UNNotification *)notification
         withCompletionHandler:(void (^)(UNNotificationPresentationOptions options))completionHandler {
    (void)center;
    (void)notification;
    if (@available(macOS 11.0, *)) {
        completionHandler(UNNotificationPresentationOptionBanner |
                          UNNotificationPresentationOptionList |
                          UNNotificationPresentationOptionSound);
    } else {
        completionHandler(UNNotificationPresentationOptionSound);
    }
}

- (void)userNotificationCenter:(UNUserNotificationCenter *)center
didReceiveNotificationResponse:(UNNotificationResponse *)response
         withCompletionHandler:(void (^)(void))completionHandler {
    (void)center;
    NSString *itemId = response.notification.request.content.userInfo[@"item_id"];
    if (itemId == nil) {
        itemId = response.notification.request.identifier ?: @"";
    }
    NSString *copiedId = [itemId copy];
    dispatch_async(dispatch_get_main_queue(), ^{
        [NSApp activateIgnoringOtherApps:YES];
        if (g_weslack_click_cb != NULL) {
            g_weslack_click_cb([copiedId UTF8String]);
        }
    });
    completionHandler();
}

@end

static WeSlackNotificationDelegate *g_weslack_delegate = nil;

void weslack_macos_notify_init(WeSlackNotifyClickCallback cb) {
    g_weslack_click_cb = cb;
    @autoreleasepool {
        @try {
            if ([[NSBundle mainBundle] bundleIdentifier] == nil) {
                return;
            }
            UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
            if (g_weslack_delegate == nil) {
                g_weslack_delegate = [[WeSlackNotificationDelegate alloc] init];
            }
            center.delegate = g_weslack_delegate;
            [center requestAuthorizationWithOptions:(UNAuthorizationOptionAlert |
                                                     UNAuthorizationOptionSound |
                                                     UNAuthorizationOptionBadge)
                                  completionHandler:^(BOOL granted, NSError * _Nullable error) {
                (void)granted;
                (void)error;
            }];
        } @catch (NSException *exception) {
            (void)exception;
        }
    }
}

void weslack_macos_notify_post(const char *identifier,
                               const char *title,
                               const char *subtitle,
                               const char *body,
                               const char *item_id) {
    @autoreleasepool {
        @try {
            if ([[NSBundle mainBundle] bundleIdentifier] == nil) {
                return;
            }
            NSString *nsId = identifier ? [NSString stringWithUTF8String:identifier] : [[NSUUID UUID] UUIDString];
            NSString *nsTitle = title ? [NSString stringWithUTF8String:title] : @"WeSlack";
            NSString *nsSub = subtitle ? [NSString stringWithUTF8String:subtitle] : @"";
            NSString *nsBody = body ? [NSString stringWithUTF8String:body] : @"";
            NSString *nsItemId = item_id ? [NSString stringWithUTF8String:item_id] : @"";

            UNMutableNotificationContent *content = [[UNMutableNotificationContent alloc] init];
            content.title = nsTitle;
            content.subtitle = nsSub;
            content.body = nsBody;
            content.sound = [UNNotificationSound defaultSound];
            content.userInfo = @{ @"item_id": nsItemId };

            UNNotificationRequest *request =
                [UNNotificationRequest requestWithIdentifier:nsId content:content trigger:nil];
            UNUserNotificationCenter *center = [UNUserNotificationCenter currentNotificationCenter];
            [center addNotificationRequest:request withCompletionHandler:^(NSError * _Nullable error) {
                (void)error;
            }];
        } @catch (NSException *exception) {
            (void)exception;
        }
    }
}

void weslack_macos_set_dock_badge(int count) {
    dispatch_async(dispatch_get_main_queue(), ^{
        @autoreleasepool {
            @try {
                NSDockTile *tile = [NSApp dockTile];
                if (tile != nil) {
                    if (count > 0) {
                        [tile setBadgeLabel:[NSString stringWithFormat:@"%d", count]];
                    } else {
                        [tile setBadgeLabel:@""];
                    }
                    [tile display];
                }
            } @catch (NSException *exception) {
                (void)exception;
            }
        }
    });
}
