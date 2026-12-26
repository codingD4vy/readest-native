//! Readest for Android: the same screens as on desktops, in an activity.
#![cfg(target_os = "android")]

use gpui::Application;

#[unsafe(no_mangle)]
fn android_main(app: android_activity::AndroidApp) {
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info).with_tag("readest"));
    gpui_mobile::android::jni::install_panic_hook();
    readest_core::begin();
    let dir = app.internal_data_path();
    gpui_mobile::android::jni::init_platform(&app);
    let Some(platform) = gpui_mobile::android::jni::shared_platform() else { return };
    readest_native::run(Application::with_platform(platform.into_rc()), dir, Vec::new());
}
