//! Covers of books in Windows' File Explorer (Readest's src-tauri/src/windows/explorer_thumbnails.rs): the library next to the
//! app makes them (explorer/), and is registered here for this user alone, where no other app shows covers yet.

use crate::tray::{OURS, delete, flag, put, wide};
use std::{io, ptr::{null, null_mut}};
use windows_sys::Win32::{
    Foundation::ERROR_SUCCESS,
    System::Registry::{HKEY, HKEY_CLASSES_ROOT, HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_REG_SZ, RegDeleteTreeW, RegGetValueW},
    UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify},
};

/// As in explorer/src/provider.rs.
const PROVIDER: &str = "{88043CE9-A9AD-456B-9FA8-3DF3C7D82DB0}";
const HANDLER: &str = "{e357fccd-a995-4576-b01f-234630154e96}";
const KINDS: [&str; 9] = ["epub", "mobi", "azw", "azw3", "kf8", "fb2", "cbz", "cbr", "pdf"];
const CHOSEN: &str = "ExplorerThumbnails";

fn text(root: HKEY, key: &str) -> Option<String> {
    let (mut value, mut size) = ([0u16; 512], 1024u32);
    // SAFETY: the buffer is as large as is said.
    let error = unsafe { RegGetValueW(root, wide(key).as_ptr(), null(), RRF_RT_REG_SZ, null_mut(), value.as_mut_ptr().cast(), &mut size) };
    (error == ERROR_SUCCESS).then(|| String::from_utf16_lossy(&value).split('\0').next().unwrap_or_default().to_owned())
}

fn write(key: &str, name: &str, value: &str) -> io::Result<()> {
    put(key, name, REG_SZ, &wide(value).into_iter().flat_map(u16::to_le_bytes).collect::<Vec<_>>())
}

pub fn on() -> bool {
    flag(CHOSEN)
}

pub fn turn(on: bool) -> io::Result<()> {
    let own = format!(r"Software\Classes\CLSID\{PROVIDER}");
    if on {
        let library = std::env::current_exe()?.with_file_name("readest_thumbnail.dll");
        if !library.is_file() {
            return Err(io::ErrorKind::NotFound.into());
        }
        write(&own, "", "Readest Native Thumbnail Provider")?;
        let served = format!(r"{own}\InprocServer32");
        write(&served, "", &library.to_string_lossy())?;
        write(&served, "ThreadingModel", "Apartment")?;
        // It is only given the file's path, which Explorer's own process has.
        put(&own, "DisableProcessIsolation", REG_DWORD, &1u32.to_le_bytes())?;
    }
    for kind in KINDS {
        let slot = format!(r".{kind}\ShellEx\{HANDLER}");
        let key = format!(r"Software\Classes\{slot}");
        let ours = |v: &String| v.eq_ignore_ascii_case(PROVIDER);
        if !on {
            if text(HKEY_CURRENT_USER, &key).is_some_and(|v| ours(&v)) {
                delete(&key, "")?;
            }
        } else if text(HKEY_CLASSES_ROOT, &slot).is_none_or(|v| v.is_empty() || ours(&v)) {
            write(&key, "", PROVIDER)?;
        }
    }
    if !on {
        // SAFETY: the name ends with a zero.
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, wide(&own).as_ptr()) };
    }
    put(OURS, CHOSEN, REG_DWORD, &u32::from(on).to_le_bytes())?;
    // SAFETY: this kind of news has nothing with it.
    unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED as i32, SHCNF_IDLIST, null(), null()) };
    Ok(())
}
