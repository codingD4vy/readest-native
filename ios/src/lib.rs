//! UIKit owns the event loop. GPUI owns the same library and reader as Android.
#![cfg(target_os = "ios")]

use gpui_mobile::ios::ffi;
use std::ffi::{CStr, c_char, c_void};
use std::path::Path;

/// Called once on the UIKit main thread. The host retains the returned controller.
///
/// # Safety
/// `support` must be a valid, nul-terminated UTF-8 Application Support directory.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn readest_start(support: *const c_char) -> *mut c_void {
    if support.is_null() {
        return std::ptr::null_mut();
    }
    let Ok(path) = unsafe { CStr::from_ptr(support) }.to_str() else {
        return std::ptr::null_mut();
    };
    let root = Path::new(path).join("Readest");
    if !root.is_absolute() || std::fs::create_dir_all(&root).is_err() {
        return std::ptr::null_mut();
    }
    readest_core::begin();
    ffi::gpui_ios_set_embedded();
    readest_native::run(Some(root), Vec::new());
    #[cfg(target_abi = "sim")]
    if std::env::var_os("READEST_CHECK_REFLOW").is_some() {
        std::thread::spawn(|| match readest_core::pdf::model::check_simulator() {
            Ok(()) => eprintln!("High Accuracy inference passed"),
            Err(error) => eprintln!("High Accuracy inference failed {error}"),
        });
    }
    // Acquired just now, on the same thread. GPUI also accepts a null handle.
    unsafe { ffi::gpui_ios_view_controller(ffi::gpui_ios_get_window()) }
}
