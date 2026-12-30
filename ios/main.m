// UIKit hosts the GPUI Metal view and the optional native library actions.
#import <UIKit/UIKit.h>
#import <QuartzCore/QuartzCore.h>
#include <stdbool.h>
#include <stdio.h>

extern void *readest_start(const char *);
extern void *gpui_ios_get_window(void);
extern void *gpui_ios_view_controller(void *);
extern void readest_library_action(int);
extern void readest_insets(float, float, float, float, float);
extern void gpui_ios_layout_view(void *);
extern bool gpui_ios_request_frame(void *);
extern void gpui_ios_set_frame_waker(void *, void (*)(void *), void *);
extern void gpui_ios_will_enter_foreground(void *);
extern void gpui_ios_did_become_active(void *);
extern void gpui_ios_will_resign_active(void *);
extern void gpui_ios_did_enter_background(void *);

bool readest_reduce_motion(void) { return UIAccessibilityIsReduceMotionEnabled(); }
bool readest_increase_contrast(void) { return UIAccessibilityDarkerSystemColorsEnabled(); }
bool readest_reduce_transparency(void) { return UIAccessibilityIsReduceTransparencyEnabled(); }
int readest_battery(void) {
    float level = UIDevice.currentDevice.batteryLevel;
    return level < 0 ? -1 : (int)(level * 100 + 0.5);
}
void readest_awake(bool enabled) {
    dispatch_async(dispatch_get_main_queue(), ^{
        UIApplication.sharedApplication.idleTimerDisabled = enabled;
    });
}

// GPUI reserves space and owns navigation. Retire unused controls each frame so a
// native button cannot stay above a menu, a book or the lock screen.
enum { ImportBooks, ImportMenu, SelectBooks, ControlCount };
static UIButton *controls[ControlCount];
static unsigned placed;
void readest_begin_controls(void) {
    if (!placed) return;
    placed = 0;
    dispatch_async(dispatch_get_main_queue(), ^{
        for (int i = 0; i < ControlCount; i++) {
            if (!(placed & (1u << i))) controls[i].hidden = YES;
        }
    });
}

bool readest_supports_glass(void) {
    if (@available(iOS 26.0, *)) {
        return !UIAccessibilityIsReduceTransparencyEnabled()
            && !UIAccessibilityDarkerSystemColorsEnabled()
            && gpui_ios_view_controller(gpui_ios_get_window()) != NULL;
    }
    return false;
}

void readest_place_control(int action, const char *label, float x, float y, float width, float height) {
    if (@available(iOS 26.0, *)) {
        UIViewController *reader = (__bridge UIViewController *)gpui_ios_view_controller(gpui_ios_get_window());
        if (!reader || action < 0 || action >= ControlCount || width <= 0 || height <= 0) return;
        NSString *title = [NSString stringWithUTF8String:label];
        UIButton *button = controls[action];
        if (!button) {
            UIButtonConfiguration *config = action == ImportBooks
                ? [UIButtonConfiguration prominentGlassButtonConfiguration]
                : [UIButtonConfiguration glassButtonConfiguration];
            if (action != ImportBooks) {
                config.image = [UIImage systemImageNamed:action == ImportMenu ? @"plus" : @"checkmark.circle"];
                config.contentInsets = NSDirectionalEdgeInsetsZero;
            }
            button = [UIButton buttonWithConfiguration:config primaryAction:nil];
            [button addAction:[UIAction actionWithHandler:^(UIAction *sender) {
                readest_library_action(action);
            }] forControlEvents:UIControlEventPrimaryActionTriggered];
            controls[action] = button;
#if TARGET_OS_SIMULATOR
            fprintf(stderr, "UIKit glass button %d created\n", action);
#endif
        }
        if (action == ImportBooks && ![button.configuration.title isEqualToString:title]) {
            UIButtonConfiguration *config = button.configuration;
            config.title = title;
            button.configuration = config;
        }
        button.accessibilityLabel = title;
        if (button.superview != reader.view) [reader.view addSubview:button];
        button.frame = CGRectMake(x, y, width, height);
        button.hidden = NO;
        placed |= 1u << action;
    }
}

@interface ReaderHost : UIViewController
@property(nonatomic, strong) UIViewController *reader;
@end

@implementation ReaderHost
- (void)viewDidLoad {
    [super viewDidLoad];
    self.view.backgroundColor = UIColor.systemBackgroundColor;
    [self addChildViewController:self.reader];
    UIView *view = self.reader.view;
    view.translatesAutoresizingMaskIntoConstraints = NO;
    [self.view addSubview:view];
    UIView *area = self.view;
    [NSLayoutConstraint activateConstraints:@[
        [view.leadingAnchor constraintEqualToAnchor:area.leadingAnchor],
        [view.trailingAnchor constraintEqualToAnchor:area.trailingAnchor],
        [view.topAnchor constraintEqualToAnchor:area.topAnchor],
        [view.bottomAnchor constraintEqualToAnchor:area.bottomAnchor],
        [view.bottomAnchor constraintGreaterThanOrEqualToAnchor:area.keyboardLayoutGuide.topAnchor]
    ]];
    [self.reader didMoveToParentViewController:self];
}
- (void)viewDidLayoutSubviews {
    [super viewDidLayoutSubviews];
    // Draw through the safe area. Only the content moves above the docked keyboard.
    UIEdgeInsets edge = self.view.safeAreaInsets;
    CGRect keyboard = self.view.keyboardLayoutGuide.layoutFrame;
    CGFloat covered = CGRectIsEmpty(keyboard) ? 0 : CGRectGetMaxY(self.view.bounds) - CGRectGetMinY(keyboard);
    readest_insets(edge.top, edge.right, edge.bottom, edge.left, MAX(0, covered - edge.bottom));
    gpui_ios_layout_view(gpui_ios_get_window());
}
- (UIViewController *)childViewControllerForStatusBarStyle { return self.reader; }
@end

@interface ReaderScene : UIResponder <UIWindowSceneDelegate>
@property(nonatomic, strong) UIWindow *window;
@property(nonatomic, strong) CADisplayLink *link;
@property(nonatomic) BOOL active;
@end

static void wake(void *context) {
    ReaderScene *scene = (__bridge ReaderScene *)context;
    if (scene.active) scene.link.paused = NO;
}

@implementation ReaderScene
- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session
      options:(UISceneConnectionOptions *)options {
    // GPUI keeps a single application for the process, including scene reconnects.
    static ReaderHost *host;
    if (!host) {
        NSURL *dir = [NSFileManager.defaultManager URLForDirectory:NSApplicationSupportDirectory
            inDomain:NSUserDomainMask appropriateForURL:nil create:YES error:nil];
        UIViewController *reader = (__bridge UIViewController *)readest_start(dir.path.UTF8String);
        if (!reader) {
            NSLog(@"Readest could not open its library or create the GPUI window");
            return;
        }
        host = [ReaderHost new];
        host.reader = reader;
    }
    self.window = [[UIWindow alloc] initWithWindowScene:(UIWindowScene *)scene];
    self.window.rootViewController = host;
    [self.window makeKeyAndVisible];
    UIDevice.currentDevice.batteryMonitoringEnabled = YES;
    self.link = [CADisplayLink displayLinkWithTarget:self selector:@selector(frame:)];
    self.link.paused = YES;
    gpui_ios_set_frame_waker(gpui_ios_get_window(), wake, (__bridge void *)self);
    [self.link addToRunLoop:NSRunLoop.mainRunLoop forMode:NSRunLoopCommonModes];
}
- (void)frame:(CADisplayLink *)link {
    link.paused = !gpui_ios_request_frame(gpui_ios_get_window());
}
- (void)sceneWillEnterForeground:(UIScene *)scene { gpui_ios_will_enter_foreground(NULL); }
- (void)sceneDidBecomeActive:(UIScene *)scene {
    self.active = YES;
    gpui_ios_did_become_active(NULL);
    self.link.paused = NO;
}
- (void)sceneWillResignActive:(UIScene *)scene {
    self.active = NO;
    self.link.paused = YES;
    gpui_ios_will_resign_active(NULL);
}
- (void)sceneDidEnterBackground:(UIScene *)scene { gpui_ios_did_enter_background(NULL); }
- (void)sceneDidDisconnect:(UIScene *)scene {
    gpui_ios_set_frame_waker(gpui_ios_get_window(), NULL, NULL);
    [self.link invalidate];
    self.link = nil;
    self.window.rootViewController = nil;
    self.window = nil;
}
@end

@interface ReaderDelegate : UIResponder <UIApplicationDelegate>
@end
@implementation ReaderDelegate
- (UISceneConfiguration *)application:(UIApplication *)application
    configurationForConnectingSceneSession:(UISceneSession *)session
    options:(UISceneConnectionOptions *)options {
    UISceneConfiguration *config = [[UISceneConfiguration alloc] initWithName:@"Readest" sessionRole:session.role];
    config.delegateClass = ReaderScene.class;
    return config;
}
@end

int main(int argc, char **argv) {
    @autoreleasepool {
        return UIApplicationMain(argc, argv, nil, NSStringFromClass(ReaderDelegate.class));
    }
}
