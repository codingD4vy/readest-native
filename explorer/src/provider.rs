//! Shows the covers of books in Windows' File Explorer: Readest's thumbnail provider (extensions/windows-thumbnail), without its
//! preview pane, and registered by the app's own settings (desktop/src/explorer.rs) instead of an installer.
//!
//! Only where Readest is the app that opens such a file.
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

use windows::core::{IUnknown, Interface, GUID, HRESULT, PCWSTR, PWSTR};
use windows::Win32::Foundation::{
    CLASS_E_NOAGGREGATION, E_FAIL, E_INVALIDARG, E_NOINTERFACE, S_FALSE, S_OK,
};
use windows::Win32::Graphics::Gdi::{
    CreateDIBSection, BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HBITMAP,
};
use windows::Win32::System::Com::{CoTaskMemFree, IClassFactory, IClassFactory_Impl};
use windows::Win32::UI::Shell::{
    AssocQueryStringW, IInitializeWithItem, IInitializeWithItem_Impl, IShellItem,
    IThumbnailProvider, IThumbnailProvider_Impl, ASSOCF_NONE, ASSOCSTR_EXECUTABLE,
    SIGDN_FILESYSPATH, WTSAT_ARGB, WTS_ALPHATYPE,
};
use windows_core::BOOL;
use windows_core::{implement, Ref};

use super::cached_thumbnail_for_path;

// ─────────────────────────────────────────────────────────────────────────────
// CLSID for Readest Thumbnail Provider
// ─────────────────────────────────────────────────────────────────────────────

/// CLSID: {88043CE9-A9AD-456B-9FA8-3DF3C7D82DB0}
pub const CLSID_READEST_THUMBNAIL: GUID = GUID::from_u128(0x88043CE9_A9AD_456B_9FA8_3DF3C7D82DB0);

// DLL reference counting
static DLL_REF_COUNT: AtomicU32 = AtomicU32::new(0);
fn dll_add_ref() {
    DLL_REF_COUNT.fetch_add(1, Ordering::SeqCst);
}
fn dll_release() {
    DLL_REF_COUNT.fetch_sub(1, Ordering::SeqCst);
}

// ─────────────────────────────────────────────────────────────────────────────
// File Association Check
// ─────────────────────────────────────────────────────────────────────────────

/// Check if Readest.exe is the default application for a given file extension.
fn is_readest_default_for_extension(ext: &str) -> bool {
    let ext_wide: Vec<u16> = ext.encode_utf16().chain(std::iter::once(0)).collect();
    let mut buffer = [0u16; 260];
    let mut buffer_size = buffer.len() as u32;

    unsafe {
        let result = AssocQueryStringW(
            ASSOCF_NONE,
            ASSOCSTR_EXECUTABLE,
            PCWSTR(ext_wide.as_ptr()),
            None,
            Some(PWSTR(buffer.as_mut_ptr())),
            &mut buffer_size,
        );

        if result.is_ok() {
            let len = buffer.iter().position(|&c| c == 0).unwrap_or(buffer.len());
            let path = String::from_utf16_lossy(&buffer[..len]).to_lowercase();
            return path.contains("readest");
        }
    }

    false
}

/// Check if Readest is the default app for a specific file path.
fn is_readest_default_for_file(path: &PathBuf) -> bool {
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        let ext_with_dot = format!(".{}", ext.to_lowercase());
        return is_readest_default_for_extension(&ext_with_dot);
    }
    false
}

// ─────────────────────────────────────────────────────────────────────────────
// ThumbnailProvider
// ─────────────────────────────────────────────────────────────────────────────

/// Interior mutability wrapper for COM single-threaded apartment
struct ComCell<T>(UnsafeCell<T>);

impl<T> ComCell<T> {
    fn new(value: T) -> Self {
        Self(UnsafeCell::new(value))
    }
    fn get(&self) -> &T {
        unsafe { &*self.0.get() }
    }
    fn set(&self, value: T) {
        unsafe {
            *self.0.get() = value;
        }
    }
}

// SAFETY: COM thumbnail providers run in single-threaded apartment (STA)
unsafe impl<T> Sync for ComCell<T> {}
unsafe impl<T> Send for ComCell<T> {}

// Not agile: COM must run every call on the STA that created the provider.
#[implement(IThumbnailProvider, IInitializeWithItem, Agile = false)]
pub struct ThumbnailProvider {
    file_path: ComCell<Option<PathBuf>>,
    file_ext: ComCell<Option<String>>,
    should_provide: ComCell<bool>,
}

impl ThumbnailProvider {
    pub fn new() -> Self {
        dll_add_ref();
        Self {
            file_path: ComCell::new(None),
            file_ext: ComCell::new(None),
            should_provide: ComCell::new(false),
        }
    }
}

impl Default for ThumbnailProvider {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ThumbnailProvider {
    fn drop(&mut self) {
        dll_release();
    }
}

impl IInitializeWithItem_Impl for ThumbnailProvider_Impl {
    fn Initialize(&self, psi: Ref<'_, IShellItem>, _grfmode: u32) -> windows::core::Result<()> {
        let item = psi.ok()?;

        unsafe {
            let path_pwstr = item.GetDisplayName(SIGDN_FILESYSPATH)?;

            let mut len = 0usize;
            let mut ptr = path_pwstr.0;
            while *ptr != 0 {
                len += 1;
                ptr = ptr.add(1);
            }

            let slice = std::slice::from_raw_parts(path_pwstr.0, len);
            let path_str = String::from_utf16_lossy(slice);
            let path = PathBuf::from(&path_str);

            CoTaskMemFree(Some(path_pwstr.0 as *const c_void));

            let is_default = is_readest_default_for_file(&path);
            self.should_provide.set(is_default);

            if !is_default {
                return Ok(());
            }

            let ext = path
                .extension()
                .and_then(|e| e.to_str())
                .map(|s| s.to_lowercase())
                .unwrap_or_default();

            self.file_path.set(Some(path));
            self.file_ext.set(Some(ext));
        }
        Ok(())
    }
}

impl IThumbnailProvider_Impl for ThumbnailProvider_Impl {
    fn GetThumbnail(
        &self,
        cx: u32,
        phbmp: *mut HBITMAP,
        pdwalpha: *mut WTS_ALPHATYPE,
    ) -> windows::core::Result<()> {
        if !*self.should_provide.get() {
            return Err(E_FAIL.into());
        }

        let path = self.file_path.get().as_ref().ok_or(E_FAIL)?;
        let ext = self.file_ext.get().as_ref().ok_or(E_FAIL)?;

        let png_bytes = cached_thumbnail_for_path(path, ext, cx).map_err(|_| E_FAIL)?;
        let img = image::load_from_memory(&png_bytes).map_err(|_| E_FAIL)?;
        let rgba = img.to_rgba8();
        let (width, height) = (rgba.width(), rgba.height());

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width as i32,
                biHeight: -(height as i32),
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits: *mut c_void = std::ptr::null_mut();

        unsafe {
            let hbmp = CreateDIBSection(None, &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
                .map_err(|_| E_FAIL)?;
            if bits.is_null() {
                return Err(E_FAIL.into());
            }

            // RGBA -> BGRA
            let dst =
                std::slice::from_raw_parts_mut(bits as *mut u8, (width * height * 4) as usize);
            let src = rgba.as_raw();
            for i in 0..(width * height) as usize {
                let si = i * 4;
                dst[si] = src[si + 2]; // B
                dst[si + 1] = src[si + 1]; // G
                dst[si + 2] = src[si]; // R
                dst[si + 3] = src[si + 3]; // A
            }

            *phbmp = hbmp;
            *pdwalpha = WTSAT_ARGB;
        }
        Ok(())
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// ClassFactory
// ─────────────────────────────────────────────────────────────────────────────

#[implement(IClassFactory, Agile = false)]
pub struct ThumbnailProviderFactory;

impl ThumbnailProviderFactory {
    pub fn new() -> Self {
        dll_add_ref();
        Self
    }
}

impl Default for ThumbnailProviderFactory {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for ThumbnailProviderFactory {
    fn drop(&mut self) {
        dll_release();
    }
}

impl IClassFactory_Impl for ThumbnailProviderFactory_Impl {
    fn CreateInstance(
        &self,
        punkouter: Ref<'_, IUnknown>,
        riid: *const GUID,
        ppvobject: *mut *mut c_void,
    ) -> windows::core::Result<()> {
        unsafe {
            if ppvobject.is_null() {
                return Err(E_INVALIDARG.into());
            }
            *ppvobject = std::ptr::null_mut();
            if !punkouter.is_null() {
                return Err(CLASS_E_NOAGGREGATION.into());
            }

            let provider: IThumbnailProvider = ThumbnailProvider::new().into();
            provider.query(&*riid, ppvobject).ok()
        }
    }

    fn LockServer(&self, flock: BOOL) -> windows::core::Result<()> {
        if flock.as_bool() {
            dll_add_ref();
        } else {
            dll_release();
        }
        Ok(())
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// DLL Exports
// ─────────────────────────────────────────────────────────────────────────────

#[no_mangle]
pub extern "system" fn DllCanUnloadNow() -> HRESULT {
    if DLL_REF_COUNT.load(Ordering::SeqCst) == 0 {
        S_OK
    } else {
        S_FALSE
    }
}

#[no_mangle]
pub unsafe extern "system" fn DllGetClassObject(
    rclsid: *const GUID,
    riid: *const GUID,
    ppv: *mut *mut c_void,
) -> HRESULT {
    if ppv.is_null() || rclsid.is_null() || riid.is_null() {
        return E_INVALIDARG;
    }
    *ppv = std::ptr::null_mut();

    if *rclsid != CLSID_READEST_THUMBNAIL {
        return E_NOINTERFACE;
    }
    if *riid != IClassFactory::IID && *riid != IUnknown::IID {
        return E_NOINTERFACE;
    }

    let factory: IClassFactory = ThumbnailProviderFactory::new().into();
    factory.query(&*riid, ppv)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_and_factory_are_not_agile() {
        const IID_IMARSHAL: GUID = GUID::from_u128(0x00000003_0000_0000_c000_000000000046);
        let objects: [(&str, IUnknown); 2] = [
            ("ThumbnailProvider", ThumbnailProvider::new().into()),
            (
                "ThumbnailProviderFactory",
                ThumbnailProviderFactory::new().into(),
            ),
        ];
        for (object, unknown) in &objects {
            for (name, iid) in [
                (
                    "IAgileObject",
                    windows::Win32::System::Com::IAgileObject::IID,
                ),
                ("IMarshal", IID_IMARSHAL),
            ] {
                let mut ptr = std::ptr::null_mut();
                let hr = unsafe { unknown.query(&iid, &mut ptr) };
                assert!(
                    hr.is_err() && ptr.is_null(),
                    "{object} must not implement {name}, or COM bypasses its apartment"
                );
            }
        }
    }
}
