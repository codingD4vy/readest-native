//! The icon among those by Windows' clock, closing to it, and the start with Windows (Readest's src-tauri/src/windows/tray.rs).
//! What the reader chose is in the registry, as there: it is needed before the first window.

use std::{io, os::windows::ffi::OsStrExt, ptr::{null, null_mut}, sync::{Mutex, atomic::{AtomicBool, AtomicIsize, Ordering::SeqCst}}};
use windows_sys::Win32::{
    Foundation::{ERROR_FILE_NOT_FOUND, ERROR_SUCCESS, HWND, LPARAM, LRESULT, POINT, WPARAM},
    System::{LibraryLoader::GetModuleHandleW, Registry::{HKEY_CURRENT_USER, REG_DWORD, REG_SZ, RRF_RT_ANY, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW}},
    UI::{
        Shell::{NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW},
        WindowsAndMessaging::{
            AppendMenuW, CreateIconFromResourceEx, CreatePopupMenu, CreateWindowExW, DefWindowProcW, DestroyMenu, DestroyWindow, DispatchMessageW, GetCursorPos, GetMessageW, MF_STRING, MSG,
            PostMessageW, PostQuitMessage, RegisterClassW, RegisterWindowMessageW, SetForegroundWindow, TPM_NONOTIFY, TPM_RETURNCMD, TrackPopupMenu, WM_APP, WM_CLOSE, WM_DESTROY, WM_LBUTTONUP, WM_RBUTTONUP, WNDCLASSW,
        },
    },
};

pub(crate) const OURS: &str = r"Software\Readest Native";
const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
/// Where the Task Manager keeps what was turned off there.
const APPROVED: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
const NAME: &str = "Readest Native";
/// How it is started with Windows.
pub const STARTED: &str = "--autostart";

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Tray {
    pub icon: bool,
    pub closes_to_it: bool,
    pub launches: bool,
    pub starts_in_it: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Does {
    Show,
    Quit,
}

type Tell = Box<dyn Fn(Does) + Send>;

static TELL: Mutex<Option<Tell>> = Mutex::new(None);
static LABELS: Mutex<[String; 2]> = Mutex::new([String::new(), String::new()]);
/// The unseen window that hears of the icon.
static HEARS: AtomicIsize = AtomicIsize::new(0);
/// The reader wants to leave, so no window hides instead.
pub static QUITS: AtomicBool = AtomicBool::new(false);
const ON_ICON: u32 = WM_APP + 1;

pub(crate) fn wide(text: &str) -> Vec<u16> {
    std::ffi::OsStr::new(text).encode_wide().chain([0]).collect()
}

fn told(error: u32) -> io::Result<()> {
    if matches!(error, ERROR_SUCCESS | ERROR_FILE_NOT_FOUND) { Ok(()) } else { Err(io::Error::from_raw_os_error(error as i32)) }
}

pub(crate) fn flag(name: &str) -> bool {
    let (mut value, mut size) = (0u32, 4u32);
    // SAFETY: both buffers are as large as is said.
    let error = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(OURS).as_ptr(), wide(name).as_ptr(), RRF_RT_REG_DWORD, null_mut(), (&raw mut value).cast(), &mut size) };
    error == ERROR_SUCCESS && value == 1
}

pub(crate) fn put(key: &str, name: &str, kind: u32, value: &[u8]) -> io::Result<()> {
    // SAFETY: the buffer is as large as is said.
    told(unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr(), kind, value.as_ptr().cast(), value.len() as u32) })
}

pub(crate) fn delete(key: &str, name: &str) -> io::Result<()> {
    // SAFETY: both names end with a zero.
    told(unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, wide(key).as_ptr(), wide(name).as_ptr()) })
}

/// Whether it was turned off in the Task Manager: then the first byte is odd.
fn turned_off() -> bool {
    let (mut value, mut size) = ([0u8; 64], 64u32);
    // SAFETY: both buffers are as large as is said.
    let error = unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(APPROVED).as_ptr(), wide(NAME).as_ptr(), RRF_RT_REG_BINARY, null_mut(), value.as_mut_ptr().cast(), &mut size) };
    error == ERROR_SUCCESS && value[0] & 1 == 1
}

/// Only where there is none yet, so that a copy that is tried once doesn't take the start over.
fn runs() -> io::Result<()> {
    // SAFETY: nothing is written but whether it is there.
    if unsafe { RegGetValueW(HKEY_CURRENT_USER, wide(RUN).as_ptr(), wide(NAME).as_ptr(), RRF_RT_ANY, null_mut(), null_mut(), null_mut()) } == ERROR_SUCCESS {
        return Ok(());
    }
    let command: Vec<u8> = wide(&format!("\"{}\" {STARTED}", std::env::current_exe()?.display())).into_iter().flat_map(u16::to_le_bytes).collect();
    put(RUN, NAME, REG_SZ, &command)
}

impl Tray {
    pub fn read() -> Self {
        Self { icon: flag("TrayIcon"), closes_to_it: flag("CloseToTray"), launches: flag("LaunchAtSignIn") && !turned_off(), starts_in_it: flag("StartInTray") }
    }

    /// The start first: where that isn't allowed, the rest stays as it was.
    pub fn keep(self) -> io::Result<()> {
        if self.launches { runs()? } else { delete(RUN, NAME)? }
        delete(APPROVED, NAME)?;
        for (name, on) in [("TrayIcon", self.icon), ("CloseToTray", self.closes_to_it), ("LaunchAtSignIn", self.launches), ("StartInTray", self.starts_in_it)] {
            put(OURS, name, REG_DWORD, &u32::from(on).to_le_bytes())?;
        }
        Ok(())
    }
}

pub fn is_there() -> bool {
    HEARS.load(SeqCst) != 0
}

/// Shows the icon, whose menu has these two; `tell` hears what is pressed.
pub fn show(labels: [String; 2], tell: impl Fn(Does) + Send + 'static) {
    *LABELS.lock().unwrap() = labels;
    *TELL.lock().unwrap() = Some(Box::new(tell));
    if !is_there() {
        // SAFETY: the thread has the window and hears its messages until that is gone.
        std::thread::spawn(|| unsafe { listen() });
        // Until it is there, so that a window can hide right away.
        for _ in 0..100 {
            if is_there() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}

pub fn hide() {
    let hears = HEARS.swap(0, SeqCst);
    if hears != 0 {
        // SAFETY: at worst the window is gone.
        unsafe { PostMessageW(hears as HWND, WM_CLOSE, 0, 0) };
    }
}

fn icon(hears: HWND) -> NOTIFYICONDATAW {
    static PICTURE: &[u8] = include_bytes!("../assets/tray.png");
    // SAFETY: all of it may be zero.
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    (data.cbSize, data.hWnd, data.uID, data.uFlags, data.uCallbackMessage) = (size_of::<NOTIFYICONDATAW>() as u32, hears, 1, NIF_ICON | NIF_MESSAGE | NIF_TIP, ON_ICON);
    // SAFETY: the picture is as large as is said; it is one that Windows reads as an icon's.
    data.hIcon = unsafe { CreateIconFromResourceEx(PICTURE.as_ptr(), PICTURE.len() as u32, 1, 0x0003_0000, 32, 32, 0) };
    wide("Readest").into_iter().zip(&mut data.szTip).for_each(|(c, to)| *to = c);
    data
}

/// # Safety
/// Only on a thread of its own.
unsafe fn listen() {
    unsafe {
        let (instance, class) = (GetModuleHandleW(null()), wide("ReadestNativeTray"));
        let mut kind: WNDCLASSW = std::mem::zeroed();
        (kind.lpfnWndProc, kind.hInstance, kind.lpszClassName) = (Some(hears as unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT), instance, class.as_ptr());
        RegisterClassW(&kind);
        let window = CreateWindowExW(0, class.as_ptr(), null(), 0, 0, 0, 0, 0, null_mut(), null_mut(), instance, null());
        if window.is_null() || Shell_NotifyIconW(NIM_ADD, &icon(window)) == 0 {
            return;
        }
        HEARS.store(window as isize, SeqCst);
        let mut message: MSG = std::mem::zeroed();
        while GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&message);
        }
    }
}

fn tell(does: Does) {
    if let Some(tell) = &*TELL.lock().unwrap() {
        tell(does);
    }
}

unsafe extern "system" fn hears(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    /// What is told when the taskbar began anew, without our icon.
    static ANEW: std::sync::LazyLock<u32> = std::sync::LazyLock::new(|| {
        let name = wide("TaskbarCreated");
        // SAFETY: the name ends with a zero.
        unsafe { RegisterWindowMessageW(name.as_ptr()) }
    });
    // SAFETY: called by Windows with a window of this class, on the thread that has it.
    unsafe {
        match message {
            ON_ICON if l as u32 == WM_LBUTTONUP => tell(Does::Show),
            ON_ICON if l as u32 == WM_RBUTTONUP => {
                let labels = LABELS.lock().unwrap().clone().map(|l| wide(&l));
                let (menu, mut at) = (CreatePopupMenu(), POINT { x: 0, y: 0 });
                AppendMenuW(menu, MF_STRING, 1, labels[0].as_ptr());
                AppendMenuW(menu, MF_STRING, 2, labels[1].as_ptr());
                GetCursorPos(&mut at);
                // Or it stays when something else is pressed.
                SetForegroundWindow(window);
                let picked = TrackPopupMenu(menu, TPM_RETURNCMD | TPM_NONOTIFY, at.x, at.y, 0, window, null());
                DestroyMenu(menu);
                match picked {
                    1 => tell(Does::Show),
                    2 => tell(Does::Quit),
                    _ => {}
                }
            }
            WM_CLOSE => {
                Shell_NotifyIconW(NIM_DELETE, &icon(window));
                DestroyWindow(window);
            }
            WM_DESTROY => PostQuitMessage(0),
            m if m == *ANEW => drop(Shell_NotifyIconW(NIM_ADD, &icon(window))),
            _ => return DefWindowProcW(window, message, w, l),
        }
    }
    0
}
