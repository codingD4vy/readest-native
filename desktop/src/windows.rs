//! The windows: one for the shelf, and as many as the reader wants for books. They share the library and its sync.

use crate::{Readest, reader::Reader};
use futures::{StreamExt, channel::mpsc};
use gpui::{App, Bounds, Context, Global, TitlebarOptions, Window, WindowBounds, WindowDecorations, WindowHandle, WindowOptions, point, prelude::*, px, size};
use readest_core::{
    library::{Library, Shared, lock},
    sync::{Do, News, Sync},
};
use std::{
    collections::HashMap,
    fs::{File, OpenOptions, TryLockError},
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};

/// The app is on its way out, and opens nothing more.
static ENDS: AtomicBool = AtomicBool::new(false);

/// What they share.
pub struct Common {
    pub library: Shared,
    pub sync: Rc<Sync>,
    /// Where the app looks for the library first.
    pub root: PathBuf,
    /// The PIN wasn't typed yet.
    pub locked: bool,
    /// Where the last window of each kind was, and that of each book (`reader/` and its hash): left, top, width, height, and whether it filled the screen.
    places: HashMap<String, (f32, f32, f32, f32, bool)>,
}

impl Global for Common {}

/// The library is this app's as long as it runs; `files` are to be opened.
pub fn begin(library: Library, root: PathBuf, files: Vec<PathBuf>, first: Option<First>, cx: &mut App) -> Result<(), String> {
    let places = std::fs::read(library.dir().join("windows.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let locked = library.settings().pin_code_enabled;
    let library = library.shared();
    let (sender, mut news) = mpsc::unbounded();
    let sync = Rc::new(Sync::start(library.clone(), move |n| drop(sender.unbounded_send(n)))?);
    readest_core::bilingual::keep_in(root.join("Cache").join("translations"));
    cx.set_global(Common { library, sync, root, locked, places });
    cx.spawn(async move |cx| {
        while let Some(news) = news.next().await {
            cx.update(|cx| told(&news, cx));
        }
    })
    .detach();
    if let Some(first) = first {
        let (sender, mut asked) = mpsc::unbounded();
        std::thread::spawn(move || first.listen(|files| sender.unbounded_send(files).is_ok()));
        cx.spawn(async move |cx| {
            while let Some(files) = asked.next().await {
                cx.update(|cx| open_shelf(files, cx));
            }
        })
        .detach();
    }
    #[cfg(windows)]
    {
        let language = lock(&cx.global::<Common>().library).settings().ui_language.clone();
        crate::words::speak(&language, cx);
        tray(cx);
    }
    cx.on_window_closed(|cx, _| {
        if cx.windows().is_empty() {
            cx.quit();
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        ENDS.store(true, Ordering::Relaxed);
        each(cx, |this, window, cx| {
            this.stays(window, cx);
            this.push_last(true);
            this.stop_playing();
            this.end_audiobook(cx);
            this.end_book();
        });
        let common = cx.global::<Common>();
        common.sync.stop();
        let mut library = lock(&common.library);
        if let Ok(places) = serde_json::to_vec(&common.places) {
            let _ = std::fs::write(library.dir().join("windows.json"), places); // then they open in the middle
        }
        library.flush();
        async {}
    })
    .detach();
    open(None, files, cx);
    Ok(())
}

/// Does something in every window but one that is being drawn or told something now; and with each book that is open
/// beside another.
pub fn each(cx: &mut App, mut does: impl FnMut(&mut Readest, &mut Window, &mut Context<Readest>)) {
    for window in all(cx) {
        let _ = window.update(cx, |this, window, cx| {
            does(this, window, cx);
            this.parallel.others.clone().iter().for_each(|o| o.update(cx, |o, cx| does(o, window, cx)));
        });
    }
}

pub fn all(cx: &App) -> Vec<WindowHandle<Readest>> {
    cx.windows().iter().filter_map(|w| w.downcast::<Readest>()).collect()
}

fn find(cx: &App, is: impl Fn(&Readest) -> bool) -> Option<WindowHandle<Readest>> {
    all(cx).into_iter().find(|w| w.read(cx).is_ok_and(|r| is(r) || r.parallel.others.iter().any(|o| is(o.read(cx)))))
}

/// The shelf's window is told all; a book's what it is about, or all if it is the only one.
fn told(news: &News, cx: &mut App) {
    let shelf = find(cx, |r| !r.alone);
    let windows = all(cx);
    for window in &windows {
        let chief = shelf.as_ref().or(windows.first()) == Some(window);
        let _ = window.update(cx, |this, window, cx| {
            let all = matches!(news, News::Account(_) | News::Code(_) | News::TooManyDevices(_) | News::SignInFailed(_) | News::Syncing(_) | News::Shelf | News::Synced(_));
            if chief || all {
                this.news(news.clone(), window, cx);
            }
            if all || matches!(news, News::File(_)) {
                this.parallel.others.clone().iter().for_each(|o| o.update(cx, |o, cx| o.news(news.clone(), window, cx)));
            }
        });
    }
}

/// Brings the shelf's window to the front, or opens one; then opens these.
pub fn open_shelf(files: Vec<PathBuf>, cx: &mut App) {
    match find(cx, |r| !r.alone) {
        Some(window) => {
            let _ = window.update(cx, |this, window, cx| {
                #[cfg(windows)]
                seen(window, true);
                window.activate_window();
                this.add(files, true, window, cx);
            });
        }
        None => open(None, files, cx),
    }
}

/// Opens a book in a window of its own, or brings the one it is in to the front.
// ponytail: Readest opens it again in another; two that keep the same book's place would only confuse.
pub fn open_book(hash: String, cx: &mut App) {
    match find(cx, |r| r.reader.as_ref().is_some_and(|r| r.book.hash == hash)) {
        Some(window) => drop(window.update(cx, |_, window, _| window.activate_window())),
        None => open(Some(hash), Vec::new(), cx),
    }
}

fn open(book: Option<String>, files: Vec<PathBuf>, cx: &mut App) {
    // A book has the window it was left in, and a new one that of the last.
    let places = &cx.global::<Common>().places;
    let own = book.as_ref().and_then(|b| places.get(&format!("reader/{b}"))).copied();
    let own_place = own.is_some();
    let place = own.or_else(|| places.get(if book.is_some() { "reader" } else { "main" }).copied());
    let on_screen = |b: &Bounds<_>, cx: &App| cx.displays().iter().any(|d| d.bounds().intersects(b));
    let bounds = match place {
        Some((x, y, w, h, whole)) => {
            let own = Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
            // Another of the same kind lies beside the first, not over it.
            let others = if own_place { 0. } else { all(cx).iter().filter(|w| w.read(cx).is_ok_and(|r| r.alone == book.is_some())).count() as f32 * 24. };
            let own = own + point(px(others), px(others));
            let own = if on_screen(&own, cx) { own } else { Bounds::centered(None, own.size, cx) };
            if whole { WindowBounds::Maximized(own) } else { WindowBounds::Windowed(own) }
        }
        None => WindowBounds::Windowed(Bounds::centered(None, size(px(1180.), px(820.)), cx)),
    };
    let options = WindowOptions {
        window_bounds: Some(bounds),
        titlebar: Some(TitlebarOptions {
            title: Some("Readest".into()),
            // ponytail: on a Mac the system's own bar stays over ours, with its three buttons.
            appears_transparent: !cfg!(target_os = "macos"),
            ..Default::default()
        }),
        window_decorations: Some(WindowDecorations::Client),
        window_min_size: Some(size(px(360.), px(360.))),
        app_id: Some("readest-native".into()),
        #[cfg(windows)]
        show: !(cx.windows().is_empty() && starts_unseen()),
        // Another window may have the focus while this one is read in and scrolled.
        inactive_frame_interval: None,
        ..Default::default()
    };
    let window = cx.open_window(options, move |window, cx| {
        let this = cx.new(|cx| Readest::new(book, files, Default::default(), window, cx));
        if this.read(cx).settings.always_on_top {
            window.on_next_frame(|window, _| on_top(window, true));
        }
        this
    });
    cx.spawn(async move |cx| {
        if let Err(e) = window.await {
            eprintln!("Can't open a window: {e}");
            cx.update(|cx| if cx.windows().is_empty() { crate::give_up(&format!("Can't open a window: {e}")) });
        }
    })
    .detach();
    cx.activate(true);
}

/// By this app's own button.
pub fn close(window: &mut Window, cx: &mut App) {
    if let Some(Some(this)) = window.root::<Readest>() {
        this.update(cx, |this, cx| this.stays(window, cx));
    }
    if !hides(window, cx) {
        window.remove_window();
    }
}

impl Readest {
    /// Remembers where the window is, for its book, and for the next one of its kind.
    pub fn stays(&mut self, window: &Window, cx: &mut App) {
        if self.parallel.first.is_some() {
            return;
        }
        let (b, whole) = match window.window_bounds() {
            WindowBounds::Windowed(b) => (b, false),
            WindowBounds::Maximized(b) | WindowBounds::Fullscreen(b) => (b, true),
        };
        let place = (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height), whole);
        let places = &mut cx.global_mut::<Common>().places;
        if let Some(r) = self.reader.as_ref().filter(|_| self.alone) {
            places.insert(format!("reader/{}", r.book.hash), place);
        }
        places.insert(if self.alone { "reader" } else { "main" }.into(), place);
    }

    /// The open book's thread saves its place and notes, and ends.
    pub fn end_book(&mut self) -> Option<Reader> {
        self.push_last(false);
        self.save_notebook();
        let left = self.still_fetches();
        let mut reader = self.reader.take()?;
        self.audio.next.extend(left.then(|| reader.book.hash.clone()));
        self.show_reading();
        reader.ask(readest_core::reader::Ask::Aloud(readest_core::reader::Aloud::Stop));
        reader.end();
        if !reader.aside {
            self.sync.ask(Do::Closed(reader.book.hash.clone()));
        }
        Some(reader)
    }

    /// Leaves the book: for the shelf, or, where it has a window of its own, closes that.
    pub fn leave_book(&mut self, to_shelf: bool, window: &mut Window, cx: &mut Context<Self>) {
        if to_shelf {
            // All that are open here are left.
            if let Some(first) = self.parallel.first.clone() {
                return window.defer(cx, move |window, cx| drop(first.update(cx, |f, cx| f.leave_book(true, window, cx))));
            }
            self.parallel = Default::default();
        }
        self.close_book();
        if self.parallel.cell.is_some() {
            return cx.notify();
        }
        if self.alone {
            self.stays(window, cx);
            window.remove_window();
            if to_shelf {
                cx.defer(|cx| open_shelf(Vec::new(), cx));
            }
        }
        cx.notify();
    }
}

/// The only one of this app that uses a library. Another that is started asks it to open its files, and ends.
pub struct First {
    /// Held as long as the app runs.
    _lock: File,
    listener: TcpListener,
    word: String,
}

impl First {
    /// None when another was there and has the files now.
    #[cfg_attr(target_os = "ios", allow(dead_code))]
    pub fn or_tell(dir: &Path, files: &[PathBuf]) -> Result<Option<Self>, String> {
        let failed = |e: std::io::Error| format!("Can't use {}: {e}", dir.display());
        std::fs::create_dir_all(dir).map_err(failed)?;
        // To be read, too: Windows locks no file that is open to be added to only.
        let lock = OpenOptions::new().create(true).read(true).append(true).open(dir.join("lock")).map_err(failed)?;
        let at = dir.join("instance");
        // The other may be starting still, or on its way out: then this one is next.
        for _ in 0..80 {
            let locked = match lock.try_lock() {
                Ok(()) => true,
                Err(TryLockError::WouldBlock) => false,
                Err(TryLockError::Error(e)) => return Err(failed(e)),
            };
            if locked {
                let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(failed)?;
                // Only who may read this folder can ask for anything.
                let word = uuid::Uuid::new_v4().to_string();
                let port = listener.local_addr().map_err(failed)?.port();
                let _ = std::fs::remove_file(&at);
                let mut options = OpenOptions::new();
                options.create_new(true).write(true);
                #[cfg(unix)]
                std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
                options.open(&at).and_then(|mut f| write!(f, "{port} {word}")).map_err(failed)?;
                return Ok(Some(Self { _lock: lock, listener, word }));
            }
            let told = std::fs::read_to_string(&at).ok().and_then(|s| {
                let (port, word) = s.split_once(' ')?;
                let mut to = TcpStream::connect((Ipv4Addr::LOCALHOST, port.parse().ok()?)).ok()?;
                let files: Vec<_> = files.iter().map(|f| std::path::absolute(f).unwrap_or_else(|_| f.clone())).collect();
                to.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
                to.write_all(format!("{word}\n{}\n", serde_json::to_string(&files).ok()?).as_bytes()).ok()?;
                to.read_exact(&mut [0]).ok()
            });
            if told.is_some() {
                return Ok(None);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        Err("Readest is running already, but doesn't answer.".into())
    }

    fn listen(self, open: impl Fn(Vec<PathBuf>) -> bool) {
        for from in self.listener.incoming().flatten() {
            let _ = from.set_read_timeout(Some(Duration::from_secs(2)));
            let mut lines = BufReader::new((&from).take(1 << 20)).lines();
            if lines.next().and_then(Result::ok).as_deref() != Some(&*self.word) {
                continue;
            }
            let Some(files) = lines.next().and_then(Result::ok).and_then(|l| serde_json::from_str(&l).ok()) else { continue };
            if ENDS.load(Ordering::Relaxed) || !open(files) {
                return;
            }
            let _ = (&from).write_all(b"k");
        }
    }
}

#[test]
fn a_library_is_for_one_app_at_a_time() {
    let dir = std::env::temp_dir().join(format!("readest-first-{}", std::process::id()));
    let first = First::or_tell(&dir, &[]).unwrap().expect("nobody else is there");
    let (sender, told) = std::sync::mpsc::channel();
    std::thread::spawn(move || first.listen(move |files| sender.send(files).is_ok()));
    assert!(First::or_tell(&dir, &["/a.epub".into()]).unwrap().is_none());
    assert_eq!(told.recv().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(dir);
}

/// Keeps a window over all others, or no longer.
#[cfg(windows)]
pub fn on_top(window: &Window, on: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{HWND_NOTOPMOST, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos};
    let Ok(RawWindowHandle::Win32(h)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw()) else { return };
    // SAFETY: the handle is of a window that is open, as it was just asked for it on its own thread.
    unsafe { SetWindowPos(h.hwnd.get() as _, if on { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
}

/// Shows a window again that was closed to the icon by the clock, or hides it.
#[cfg(windows)]
fn seen(window: &Window, on: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible, SW_HIDE, SW_RESTORE, SW_SHOW, SetForegroundWindow, ShowWindow};
    let Ok(RawWindowHandle::Win32(h)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw()) else { return };
    let h = h.hwnd.get() as _;
    // SAFETY: as in `on_top`.
    unsafe {
        if !on {
            ShowWindow(h, SW_HIDE);
        } else if IsIconic(h) != 0 {
            ShowWindow(h, SW_RESTORE);
        } else if IsWindowVisible(h) == 0 {
            ShowWindow(h, SW_SHOW);
        }
        if on {
            SetForegroundWindow(h);
        }
    }
}

/// Started with Windows, and to the icon.
#[cfg(windows)]
fn starts_unseen() -> bool {
    static FIRST: AtomicBool = AtomicBool::new(true);
    let t = crate::tray::Tray::read();
    FIRST.swap(false, Ordering::Relaxed) && t.icon && t.starts_in_it && crate::tray::is_there() && std::env::args().any(|a| a == crate::tray::STARTED)
}

/// Shows the icon by the clock, or takes it away, as the reader chose.
#[cfg(windows)]
pub fn tray(cx: &mut App) {
    use crate::tray::{Does, QUITS, Tray, hide, show};
    if !Tray::read().icon {
        hide();
        // Without it there is no way back to a hidden window.
        for window in all(cx) {
            let _ = window.update(cx, |_, window, _| seen(window, true));
        }
        return;
    }
    let (sender, mut told) = mpsc::unbounded();
    show(["Show Readest", "Quit Readest"].map(crate::words::said), move |does| drop(sender.unbounded_send(does)));
    cx.spawn(async move |cx| {
        while let Some(does) = told.next().await {
            cx.update(|cx| match does {
                Does::Show => open_shelf(Vec::new(), cx),
                Does::Quit => {
                    QUITS.store(true, Ordering::Relaxed);
                    cx.quit();
                }
            });
        }
    })
    .detach();
}

/// Whether the last window, asked to close, only hides, as the reader may want it on Windows.
pub fn hides(window: &Window, cx: &App) -> bool {
    #[cfg(windows)]
    {
        let t = crate::tray::Tray::read();
        if t.icon && t.closes_to_it && crate::tray::is_there() && !crate::tray::QUITS.load(Ordering::Relaxed) && cx.windows().len() == 1 {
            seen(window, false);
            return true;
        }
    }
    let _ = (window, cx);
    false
}

/// ponytail: X11 only; on Wayland no app can ask for that.
#[cfg(target_os = "linux")]
pub fn on_top(window: &Window, on: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use x11rb::{connection::Connection, protocol::xproto::{ClientMessageEvent, ConnectionExt, EventMask}};
    let id = match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Xcb(h)) => h.window.get(),
        Ok(RawWindowHandle::Xlib(h)) => h.window as u32,
        _ => return,
    };
    let ask = || -> Result<(), Box<dyn std::error::Error>> {
        let (x, screen) = x11rb::connect(None)?;
        let atom = |name: &str| x.intern_atom(false, name.as_bytes());
        let (state, above) = (atom("_NET_WM_STATE")?, atom("_NET_WM_STATE_ABOVE")?);
        let event = ClientMessageEvent::new(32, id, state.reply()?.atom, [u32::from(on), above.reply()?.atom, 0, 1, 0]);
        x.send_event(false, x.setup().roots[screen].root, EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY, event)?.check()?;
        Ok(())
    };
    let _ = ask(); // a window manager that has no such thing leaves it as it is
}

#[cfg(target_os = "macos")]
pub fn on_top(window: &Window, on: bool) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use std::ffi::{c_char, c_void};
    #[link(name = "objc")]
    unsafe extern "C" {
        fn sel_registerName(name: *const c_char) -> *const c_void;
        fn objc_msgSend();
    }
    let Ok(RawWindowHandle::AppKit(h)) = HasWindowHandle::window_handle(window).map(|h| h.as_raw()) else { return };
    // SAFETY: the view is of a window that is open, as it was just asked for it on the app's own thread; both messages
    // are sent as they are declared: `-[NSView window]` and `-[NSWindow setLevel:]`.
    unsafe {
        let send = objc_msgSend as unsafe extern "C" fn();
        let of: unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void = std::mem::transmute(send);
        let set: unsafe extern "C" fn(*mut c_void, *const c_void, isize) = std::mem::transmute(send);
        let window = of(h.ns_view.as_ptr(), sel_registerName(c"window".as_ptr()));
        if !window.is_null() {
            // NSNormalWindowLevel, and NSFloatingWindowLevel.
            set(window, sel_registerName(c"setLevel:".as_ptr()), if on { 3 } else { 0 });
        }
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn on_top(_: &Window, _: bool) {}
