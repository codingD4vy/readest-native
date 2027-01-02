//! The phone this runs on, as Android's activity (`ReadestActivity.java`) has it: what covers the window, its light,
//! its keys, and what other apps send. On desktops there is nothing of it.

use crate::{Readest, motion::Fade, ui::{Raised, icon}};
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use gpui::{AnyElement, App, Context, Edges, Pixels, Window, div, prelude::*, px};
use readest_core::{phone, speech::{self, Said, Say, Trouble}};
use std::{cell::Cell, collections::BTreeMap, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex}, time::{Duration, Instant}};

/// What lies over the window, in its pixels.
#[derive(Clone, Copy, Default)]
pub struct Around {
    /// The camera.
    pub cutout: Edges<Pixels>,
    /// Horizontal extent of top cutouts while Android's status icons are hidden.
    pub camera: [Pixels; 2],
    /// How high the status bar is, whether it shows or not.
    pub status: Pixels,
    /// The navigation bar's buttons, where the system has any.
    pub buttons: Edges<Pixels>,
    pub keyboard: Pixels,
    /// How far the round corners of the screen reach.
    pub corner: Pixels,
}

impl Around {
    /// Left edge of a title that fits entirely on one side of the camera.
    pub fn title_left(&self, width: f32, text: f32, height: f32, centered: bool) -> Option<f32> {
        let [left, right] = self.camera.map(f32::from);
        let spare = (f32::from(self.cutout.top) - height) / 2.;
        if spare < 2. || left < 0. || right <= left || right > width { return None; }
        let edge = self.clearance(spare).max(12.);
        if centered {
            let x = (width - text) / 2.;
            return (x >= edge && (x + text + 8. <= left || x >= right + 8.)).then_some(x);
        }
        if edge + text + 8. <= left { Some(edge) }
        else if right + 8. + text <= width - edge { Some(width - edge - text) }
        else { None }
    }

    /// How far from the side a line in a corner is clear of it, whose letters are this far from the top or the bottom.
    pub fn clearance(&self, edge: f32) -> f32 {
        let (round, edge) = (f32::from(self.corner), edge.max(0.));
        if edge >= round { 0. } else { round - (round * round - (round - edge) * (round - edge)).sqrt() + 4. }
    }
}

type Word = (String, String);

static AROUND: Mutex<Around> = Mutex::new(Around { camera: [px(0.); 2], cutout: Edges { top: px(0.), right: px(0.), bottom: px(0.), left: px(0.) }, status: px(0.), buttons: Edges { top: px(0.), right: px(0.), bottom: px(0.), left: px(0.) }, keyboard: px(0.), corner: px(0.) });
/// What the phone says waits here until there is a window to hear it.
static WORDS: LazyLock<(UnboundedSender<Word>, Mutex<Option<UnboundedReceiver<Word>>>)> = LazyLock::new(|| {
    let (to, from) = unbounded();
    (to, Mutex::new(Some(from)))
});
/// What the phone was asked for last, so that it is asked only for what changes.
static WANTED: Mutex<BTreeMap<&'static str, String>> = Mutex::new(BTreeMap::new());

/// When the keyboard went down last.
static LOWERED: Mutex<Option<Instant>> = Mutex::new(None);

/// Whether the keyboard is up, or was until Back was pressed: the phone lowers it before that is heard of here.
pub fn types() -> bool {
    AROUND.lock().unwrap().keyboard > px(0.) || LOWERED.lock().unwrap().is_some_and(|l| l.elapsed() < Duration::from_millis(600))
}

pub fn around() -> Around {
    let (a, larger) = (*AROUND.lock().unwrap(), crate::mods::mods().interface_size);
    let all = |e: Edges<Pixels>| e.map(|p| *p / larger);
    Around { camera: a.camera.map(|x| x / larger), cutout: all(a.cutout), status: a.status / larger, buttons: all(a.buttons), keyboard: a.keyboard / larger, corner: a.corner / larger }
}

/// The picture behind their windows, where it can be told.
pub fn wallpaper() -> Option<std::path::PathBuf> {
    // A Mac tells that only to who may control other apps.
    #[cfg(target_os = "macos")]
    return None;
    #[cfg(any(target_os = "android", target_os = "ios"))]
    return None;
    #[cfg(windows)]
    return std::env::var_os("APPDATA").map(|a| std::path::Path::new(&a).join("Microsoft/Windows/Themes/TranscodedWallpaper")).filter(|p| p.exists());
    #[cfg(target_os = "linux")]
    {
        use std::path::PathBuf;
        let home = std::env::home_dir()?;
        // Plasma's may be a folder with one picture in several sizes.
        let one = |p: PathBuf| match p.is_dir() {
            true => std::fs::read_dir(p.join("contents/images")).ok()?.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e != "svg")).max(),
            false => p.is_file().then_some(p),
        };
        let path = |said: &str| one(PathBuf::from(said.trim().trim_matches('\'').trim_start_matches("file://").replace("%20", " ")));
        if std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().contains("KDE") {
            let config = std::fs::read_to_string(home.join(".config/plasma-org.kde.plasma.desktop-appletsrc")).ok()?;
            return papers(&config).find_map(path);
        }
        let asked = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.background", "picture-uri"]).output().ok()?;
        path(&String::from_utf8_lossy(&asked.stdout))
    }
}

/// The pictures of Plasma's desktops in its settings: what belongs to no activity is a panel, or of a desktop that was.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn papers(config: &str) -> impl Iterator<Item = &str> {
    let (mut group, mut desks) = ("", std::collections::HashSet::new());
    config.lines().filter_map(move |l| {
        if l.starts_with('[') {
            group = l.strip_prefix("[Containments][").and_then(|l| l.split(']').next()).unwrap_or_default();
        }
        if l.strip_prefix("activityId=").is_some_and(|a| !a.is_empty()) {
            desks.insert(group);
        }
        l.strip_prefix("Image=").filter(|_| desks.contains(group))
    })
}

#[test]
fn a_wallpaper_is_of_a_desktop_there_is() {
    let config = "[Containments][4]\nactivityId=\n[Containments][4][Wallpaper][org.kde.image][General]\nImage=/old.png\n[Containments][43]\nactivityId=36\nlastScreen=0\n[Containments][43][Wallpaper][org.kde.image][General]\nImage=file:///new.jpg\n";
    assert_eq!(papers(config).collect::<Vec<_>>(), ["file:///new.jpg"]);
}

/// One of a Mac's settings.
#[cfg(target_os = "macos")]
fn default(of: &[&str]) -> Option<String> {
    let said = std::process::Command::new("defaults").arg("read").args(of).output().ok().filter(|o| o.status.success())?;
    Some(String::from_utf8_lossy(&said.stdout).trim().to_owned())
}

/// The color that the system has for what is chosen: on Android, the wallpaper's.
pub fn accent() -> Option<u32> {
    #[cfg(target_os = "ios")]
    return None;
    #[cfg(target_os = "macos")]
    return Some(match default(&["-g", "AppleAccentColor"]).as_deref() {
        Some("-1") => 0x8c8c8c,
        Some("0") => 0xff5257,
        Some("1") => 0xf7821b,
        Some("2") => 0xffc600,
        Some("3") => 0x62ba46,
        Some("5") => 0xa550a7,
        Some("6") => 0xf74f9e,
        _ => 0x007aff,
    });
    #[cfg(target_os = "android")]
    return u32::from_str_radix(&ask("accent", ""), 16).ok();
    #[cfg(windows)]
    {
        let (mut color, mut opaque) = (0u32, 0i32);
        // SAFETY: it writes both.
        let failed = unsafe { windows_sys::Win32::Graphics::Dwm::DwmGetColorizationColor(&mut color, &mut opaque) } != 0;
        (!failed).then_some(color & 0xffffff)
    }
    #[cfg(target_os = "linux")]
    {
        let config = std::fs::read_to_string(std::env::home_dir()?.join(".config/kdeglobals")).ok()?;
        let said = config.lines().find_map(|l| l.strip_prefix("AccentColor="))?;
        let c: Vec<u8> = said.split(',').filter_map(|c| c.trim().parse().ok()).collect();
        (c.len() >= 3).then(|| u32::from_be_bytes([0, c[0], c[1], c[2]]))
    }
}

/// Whether the reader told the system that they want nothing to move.
pub fn is_still() -> bool {
    #[cfg(target_os = "ios")]
    {
        unsafe extern "C" { fn readest_reduce_motion() -> bool; }
        return unsafe { readest_reduce_motion() };
    }
    #[cfg(target_os = "macos")]
    return default(&["com.apple.universalaccess", "reduceMotion"]).as_deref() == Some("1");
    #[cfg(target_os = "android")]
    return ask("still", "") == "1";
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{SPI_GETCLIENTAREAANIMATION, SystemParametersInfoW};
        let mut moves = 1i32;
        // SAFETY: it writes a BOOL there.
        unsafe { SystemParametersInfoW(SPI_GETCLIENTAREAANIMATION, 0, (&raw mut moves).cast(), 0) };
        moves == 0
    }
    #[cfg(target_os = "linux")]
    {
        let desk = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        if desk.contains("KDE") {
            let config = std::env::home_dir().and_then(|home| std::fs::read_to_string(home.join(".config/kdeglobals")).ok()).unwrap_or_default();
            return config.lines().any(|l| l.split_once('=').is_some_and(|(k, v)| k.trim() == "AnimationDurationFactor" && v.trim().parse() == Ok(0f32)));
        }
        let asked = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.interface", "enable-animations"]).output();
        asked.is_ok_and(|o| o.stdout.starts_with(b"false"))
    }
}

/// How much more contrast the reader wants everywhere, 0 to 1, and whether they want nothing to be seen through.
pub fn eyes() -> (f32, bool) {
    #[cfg(target_os = "ios")]
    {
        unsafe extern "C" {
            fn readest_increase_contrast() -> bool;
            fn readest_reduce_transparency() -> bool;
        }
        return unsafe { (readest_increase_contrast() as u8 as f32, readest_reduce_transparency()) };
    }
    #[cfg(target_os = "macos")]
    return (
        (default(&["com.apple.universalaccess", "increaseContrast"]).as_deref() == Some("1")) as u8 as f32,
        default(&["com.apple.universalaccess", "reduceTransparency"]).as_deref() == Some("1"),
    );
    #[cfg(target_os = "android")]
    {
        let said = ask("eyes", "");
        let mut said = said.split(' ').map(|n| n.parse().unwrap_or(0f32));
        (said.next().unwrap_or(0.).clamp(0., 1.), said.next() == Some(1.))
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::{Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW}, WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW}};
        let mut high = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, dwFlags: 0, lpszDefaultScheme: std::ptr::null_mut() };
        // SAFETY: it writes no more than what it is told the size of.
        unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, high.cbSize, (&raw mut high).cast(), 0) };
        // "Transparency effects" is a switch for looks and speed there: many have it off, and pick glass here all the same.
        ((high.dwFlags & HCF_HIGHCONTRASTON != 0) as u8 as f32, false)
    }
    // Plasma has no such settings.
    #[cfg(target_os = "linux")]
    {
        let asked = std::process::Command::new("gsettings").args(["get", "org.gnome.desktop.a11y.interface", "high-contrast"]).output();
        (asked.is_ok_and(|o| o.stdout.starts_with(b"true")) as u8 as f32, false)
    }
}

/// Whether it is dark around the phone, once its sensor said so.
static DIM: Mutex<Option<bool>> = Mutex::new(None);

pub fn dim() -> Option<bool> {
    *DIM.lock().unwrap()
}

/// Whether the phone knows how light it is around it.
pub fn senses_light() -> bool {
    static SENSES: LazyLock<bool> = LazyLock::new(|| phone() && ask("senses", "") == "1");
    *SENSES
}

/// It doesn't go back and forth where the light is near the middle (Readest's utils/ambientLight.ts).
fn dark_in(lux: f32, was: Option<bool>) -> bool {
    match was {
        None => lux < 35.,
        Some(_) if lux < 20. => true,
        Some(_) if lux > 50. => false,
        Some(was) => was,
    }
}

#[test]
fn a_dim_room_is_told_from_a_light_one() {
    let mut now = None;
    let said = [30., 45., 51., 25., 19., 49., 60.].map(|lux| {
        now = Some(dark_in(lux, now));
        now.unwrap()
    });
    assert_eq!(said, [true, true, false, false, true, true, false]);
}

#[cfg(target_os = "ios")]
#[unsafe(no_mangle)]
extern "C" fn readest_insets(top: f32, right: f32, bottom: f32, left: f32, keyboard: f32) {
    let cutout = Edges { top: px(top), right: px(right), bottom: px(bottom), left: px(left) };
    let mut current = AROUND.lock().unwrap();
    if current.cutout == cutout && current.keyboard == px(keyboard) {
        return;
    }
    *current = Around { cutout, keyboard: px(keyboard), ..Default::default() };
    drop(current);
    let _ = WORDS.0.unbounded_send(("around".into(), String::new()));
}

#[cfg(target_os = "ios")]
#[unsafe(no_mangle)]
extern "C" fn readest_import_books() {
    // Queue the action instead of reentering GPUI from UIKit.
    told("importBooks".into(), String::new());
}

/// From the activity: what happened, and to what.
fn told(what: String, value: String) {
    if what == "lux" {
        let (Ok(lux), mut dim) = (value.parse(), DIM.lock().unwrap()) else { return };
        let was = *dim;
        *dim = Some(dark_in(lux, was));
        if *dim == was {
            return;
        }
    }
    if what == "around" {
        let n: Vec<_> = value.split(' ').filter_map(|n| n.parse().ok().map(px)).collect();
        let &[left, top, right, bottom, status, first, last, under, keyboard, corner, ref rest @ ..] = &n[..] else { return };
        let camera = rest.try_into().unwrap_or([px(0.); 2]);
        if keyboard == px(0.) && around().keyboard > px(0.) {
            *LOWERED.lock().unwrap() = Some(Instant::now());
        }
        *AROUND.lock().unwrap() = Around { camera, cutout: Edges { top, right, bottom, left }, status, buttons: Edges { left: first, right: last, bottom: under, top: px(0.) }, keyboard, corner };
    }
    if what == "browser" {
        return crate::browser::heard(&value);
    }
    let _ = WORDS.0.unbounded_send((what, value));
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
extern "system" fn Java_com_readest_native_1app_ReadestActivity_tell<'a>(
    mut env: jni::EnvUnowned<'a>, _: jni::objects::JClass<'a>, what: jni::objects::JObject<'a>, value: jni::objects::JObject<'a>,
) {
    // The launch intent can arrive before GPUI has installed its AndroidApp.
    // Use this callback's environment so the event always reaches WORDS.
    use gpui_mobile::android::jni::get_string;
    env.with_env(|env| {
        told(get_string(env, &what), get_string(env, &value));
        Ok::<_, jni::errors::Error>(())
    }).resolve::<jni::errors::LogErrorAndDefault>()
}

/// Asks the activity for something, and for its answer; one that starts with `!` says what went wrong.
#[cfg(target_os = "android")]
pub fn ask(what: &str, value: &str) -> String {
    use gpui_mobile::android::jni::{find_app_class, get_string, with_env};
    let answer = readest_core::timed!(with_env(|env| {
        let class = find_app_class(env, "com.readest.native_app.ReadestActivity")?;
        let say = |e: jni::errors::Error| e.to_string();
        let (what, value) = (env.new_string(what).map_err(say)?, env.new_string(value).map_err(say)?);
        let answer = env.call_static_method(&class, jni::jni_str!("ask"), jni::jni_sig!("(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;"), &[(&what).into(), (&value).into()]).and_then(|v| v.l());
        let answer = answer.map_err(|e| {
            env.exception_clear();
            e.to_string()
        })?;
        Ok(get_string(env, &answer))
    }), "asks Android: {what}");
    answer.unwrap_or_else(|e| format!("!{e}"))
}

#[cfg(not(target_os = "android"))]
pub fn ask(_: &str, _: &str) -> String {
    String::new()
}

/// An app that takes words: its component, its name, and whether words go there.
pub type LookupApp = (String, String, bool);
static LOOKUPS: Mutex<Vec<LookupApp>> = Mutex::new(Vec::new());

/// Asked for beforehand, as it takes the system a while.
fn know_lookup_apps() {
    let said = ask("lookups", "");
    let all = said.lines().filter(|_| !said.starts_with('!')).filter_map(|l| { let mut parts = l.split('\t'); Some((parts.next()?.to_owned(), parts.next()?.to_owned(), parts.next()? == "1")) }).collect();
    *LOOKUPS.lock().unwrap() = all;
}

pub fn lookup_apps() -> Vec<LookupApp> {
    LOOKUPS.lock().unwrap().clone()
}

/// Words go to that one from now on; to none in particular if it is empty.
pub fn choose_lookup_app(id: &str) {
    ask("lookup-app", id);
    LOOKUPS.lock().unwrap().iter_mut().for_each(|a| a.2 = a.0 == id);
}

/// Asks for it unless that is what was asked for last.
pub fn want(what: &'static str, value: impl Into<String>) {
    let value = value.into();
    let mut wanted = WANTED.lock().unwrap();
    if phone() && wanted.get(what) != Some(&value) {
        ask(what, &value);
        wanted.insert(what, value);
    }
}

thread_local! {
    /// When the last frame was drawn, when things last moved, and whether the screen is to be fast for that.
    static MOVES: Cell<(Option<Instant>, Option<Instant>, bool)> = const { Cell::new((None, None, false)) };
    /// Only a book's page is to be seen, which is read for minutes and doesn't move.
    static READS: Cell<bool> = const { Cell::new(false) };
}

/// The screen has to be as fast as it can while things move, and a while after: a finger comes, or one
/// frame follows another. Else its rate is the system's to choose, which saves the battery while one reads.
/// It takes a phone a moment to go from one to the other, and what a tap has move would begin slowly: where
/// more than a page is to be seen, on the shelf or in a menu, the screen stays fast for as long as one looks at that.
pub fn lively(touched: bool, cx: &mut App) {
    if !phone() {
        return;
    }
    let now = Instant::now();
    let (frame, moved, fast) = MOVES.get();
    let moves = touched || frame.is_some_and(|f| now - f < Duration::from_millis(40));
    MOVES.set((Some(now), if moves { Some(now) } else { moved }, fast || moves));
    if fast || !moves {
        return;
    }
    want("fast", "1");
    cx.spawn(async move |cx| loop {
        cx.background_executor().timer(Duration::from_secs(1)).await;
        let (frame, moved, _) = MOVES.get();
        if moved.is_none_or(|m| m.elapsed() > Duration::from_secs(if READS.get() { 3 } else { 60 })) {
            MOVES.set((frame, moved, false));
            break want("fast", "0");
        }
    })
    .detach();
}

/// Whether what goes over the connection costs: a phone knows.
pub fn metered() -> bool {
    phone() && ask("metered", "") == "1"
}

/// Whether the phone knows its reader's finger or face.
pub fn recognizes() -> bool {
    phone() && ask("biometric", "") == "1"
}

/// Asks which voices of its own the phone has, or the computer; it may take a while to say.
pub fn know_voices(cx: &mut Context<Readest>) {
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let voices = crate::own::voices;
    #[cfg(target_os = "android")]
    let voices = || ask("voices", "");
    #[cfg(target_os = "ios")]
    let voices = String::new;
    let told = crate::integrations::apart(voices);
    cx.spawn(async move |this, cx| {
        if let Ok(told) = told.await && !told.starts_with('!') {
            speech::set_own(told);
            let _ = this.update(cx, |_, cx| cx.notify());
        }
    })
    .detach();
}

/// What a voice of the phone's own, or of the computer's, makes of a text.
#[cfg(target_os = "ios")]
fn spoken(_: &str, _: &str) -> Result<Said, Trouble> {
    Err(Trouble::Offline("iOS system voices are unavailable".to_owned()))
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn spoken(text: &str, voice: &str) -> Result<Said, Trouble> {
    Ok(Said { sound: crate::own::say(text, voice).map_err(Trouble::Offline)?, words: Vec::new() })
}

#[cfg(target_os = "android")]
fn spoken(text: &str, voice: &str) -> Result<Said, Trouble> {
    // The voice's id ends with the line.
    let path = ask("say", &format!("{voice}\n{text}"));
    match path.strip_prefix('!') {
        Some(e) => Err(Trouble::Offline(e.to_owned())),
        None => {
            let sound = std::fs::read(&path).map_err(|e| Trouble::Offline(e.to_string()));
            let _ = std::fs::remove_file(&path);
            Ok(Said { sound: sound?, words: Vec::new() })
        }
    }
}

/// Says it with the phone's voice where that is one of those, and as `online` does otherwise.
pub fn with_own_voices(online: Say) -> Say {
    Arc::new(move |text, lang, voice| if speech::find(voice).is_some_and(|v| v.is_phones()) { spoken(text, voice) } else { online(text, lang, voice) })
}

/// Asks where to save a file of this name. What is written there has to be `put` then.
pub fn save_path(cx: &App, folder: Option<PathBuf>, name: &str) -> impl Future<Output = Result<Option<PathBuf>, String>> + use<> {
    let name = name.to_owned();
    let desk = (!phone()).then(|| cx.prompt_for_new_path(&folder.or_else(dirs::home_dir).unwrap_or_default(), Some(&name)));
    async move {
        if let Some(chosen) = desk {
            return chosen.await.map_or(Ok(None), |c| c.map_err(|e| e.to_string()));
        }
        let path = crate::integrations::apart(move || ask("save", &name)).await.unwrap_or_default();
        match path.strip_prefix('!') {
            Some(e) => Err(e.to_owned()),
            None => Ok(Some(path).filter(|p| !p.is_empty()).map(PathBuf::from)),
        }
    }
}

/// Asks which app is to have a text. A phone has a screen of its own for that.
pub fn share(text: &str) {
    ask("share", text);
}

/// The same with a file, which goes there under this name.
pub fn send(path: PathBuf, name: String) -> impl Future<Output = Result<(), String>> {
    let sent = crate::integrations::apart(move || ask("send", &format!("{}\n{name}", path.display())));
    async move { sent.await.unwrap_or_default().strip_prefix('!').map_or(Ok(()), |e| Err(e.to_owned())) }
}

/// On a phone the system has the file from here; elsewhere it is where it was to be.
pub fn put(path: &Path) -> Result<(), String> {
    let done = if phone() { ask("put", &path.to_string_lossy()) } else { String::new() };
    done.strip_prefix('!').map_or(Ok(()), |e| Err(e.to_owned()))
}

/// A picture as a file of its own, to be handed on. For one of these at a time.
pub fn picture(file: &[u8], kind: &str) -> Result<PathBuf, String> {
    let path = std::env::temp_dir().join(format!("image.{kind}"));
    std::fs::write(&path, file).map_err(|e| e.to_string())?;
    Ok(path)
}

/// The light of the screen that a finger sets.
pub struct Light {
    /// Set in the book, where the system's own light is wanted otherwise: until the book is left.
    pub now: Option<f32>,
    /// It shows, and since when no finger sets it.
    shows: Option<Option<Instant>>,
    fade: Fade,
}

impl Default for Light {
    fn default() -> Self {
        Self { now: None, shows: None, fade: Fade::new(200.) }
    }
}

impl Readest {
    /// The system's status bar shows: over the shelf, and with the reader's own bars.
    pub fn has_status(&self) -> bool {
        self.settings.always_show_status_bar || self.reader.as_ref().is_none_or(|r|
            r.bars && (self.theme.eink || !r.using_camera_space()))
    }

    /// How much of the window's top the system has.
    pub fn over_top(&self) -> Pixels {
        let around = around();
        if self.has_status() { around.cutout.top.max(around.status) } else { around.cutout.top }
    }

    /// How far the status bar reaches into the part of the window that the app has.
    pub fn under_status(&self) -> Pixels {
        if phone() && self.outer().top { self.over_top() - self.inset.top } else { px(0.) }
    }

    /// Which edges of the window the page has: all, but beside another book.
    pub fn outer(&self) -> Edges<bool> {
        self.parallel.cell.map_or(Edges::all(true), |c| c.outer)
    }

    /// What a phone's bars and its camera cover at the page's own edges.
    pub fn inset_here(&self) -> Edges<Pixels> {
        let (outer, inset) = (self.outer(), self.inset);
        let at = |is: bool, by: Pixels| if is { by } else { px(0.) };
        Edges { top: at(outer.top, inset.top), right: at(outer.right, inset.right), bottom: at(outer.bottom, inset.bottom), left: at(outer.left, inset.left) }
    }

    /// How far the system's buttons reach over a page, which is as large with them as without.
    pub fn over_page(&self) -> Edges<Pixels> {
        let (over, outer) = (self.over_window(), self.outer());
        let at = |is: bool, by: Pixels| if is { by } else { px(0.) };
        Edges { top: px(0.), right: at(outer.right, over.right), bottom: at(outer.bottom, over.bottom), left: at(outer.left, over.left) }
    }

    /// The same for all of the window.
    pub fn over_window(&self) -> Edges<Pixels> {
        let (inset, buttons) = (self.inset, around().buttons);
        let over = |buttons: Pixels, inset: Pixels| (buttons - inset).max(px(0.));
        Edges { top: px(0.), right: over(buttons.right, inset.right), bottom: over(buttons.bottom, inset.bottom), left: over(buttons.left, inset.left) }
    }

    /// What a sheet has to keep free at its end.
    pub fn under_sheet(&self) -> Pixels {
        self.inset.bottom + if self.reader.as_ref().is_some_and(|r| r.bars) { self.over_window().bottom } else { px(0.) }
    }

    /// Has the phone be as the settings and what is open want it.
    pub fn settle_phone(&mut self) {
        if !phone() {
            return;
        }
        let s = &self.settings;
        let digit = |on: bool| if on { '1' } else { '0' };
        #[cfg(target_os = "ios")]
        {
            use gpui_mobile::{StatusBarContentStyle, SystemChromeStyle, set_system_chrome};
            // UIKit keeps the icons visible. Only ask it to update when contrast flips.
            thread_local! { static LIGHT: Cell<Option<bool>> = const { Cell::new(None) }; }
            let light = crate::theme::light_ink(if self.reader.is_some() { self.theme.page } else { self.theme.base200 });
            if LIGHT.replace(Some(light)) != Some(light) {
                set_system_chrome(&SystemChromeStyle {
                    status_bar_style: if light { StatusBarContentStyle::Light } else { StatusBarContentStyle::Dark },
                    ..Default::default()
                });
            }
        }
        #[cfg(not(target_os = "ios"))]
        {
            let buttons = self.reader.as_ref().is_none_or(|r| r.bars) && around().buttons != Edges::default();
            want("bars", String::from_iter([self.has_status(), buttons, self.theme.dark].map(digit)));
        }
        want("turn", if self.reader.is_some() { &s.screen_orientation } else { "auto" });
        // The keys are the volume's while the voice is heard, and while there is more than the page.
        let plain = self.dialog.is_none() && self.menu.is_none() && self.reader.as_ref().is_some_and(|r| !r.bars && r.listening.heard.as_ref().is_none_or(|h| !h.playing));
        READS.set(plain && self.pass.is_none() && !s.is_side_bar_visible && self.reader.as_ref().is_some_and(|r| !r.notebook.open));
        want("sense", digit(s.theme(self.reader.is_some()).0 == "ambient" && senses_light()).to_string());
        want("volume", digit(plain && s.volume_keys_to_flip).to_string());
        let own = (!s.auto_screen_brightness && s.screen_brightness >= 0.).then_some(s.screen_brightness / 100.);
        let light = self.reader.as_ref().and_then(|r| r.light.now.or(own));
        want("light", light.unwrap_or(-1.).to_string());
        if !self.has_cover() {
            want("edge", "");
        }
    }

    /// Listens to the phone, from the first window on.
    pub fn hear_phone(window: &mut Window, cx: &mut Context<Self>) {
        // A computer that is to be a phone may have a camera and buttons over its window, too.
        if let Ok(around) = std::env::var("READEST_NATIVE_AROUND") {
            told("around".into(), around);
        }
        let Some(mut words) = WORDS.1.lock().unwrap().take() else { return };
        know_voices(cx);
        cx.spawn_in(window, async move |this, cx| {
            while let Some((what, value)) = futures::StreamExt::next(&mut words).await {
                let _ = this.update_in(cx, |this, window, cx| {
                    let files = || value.lines().map(Into::into).collect();
                    match &*what {
                        #[cfg(target_os = "ios")]
                        "importBooks" if this.reader.is_none() && this.lock.is_none() && this.dialog.is_none() && this.menu.is_none() => {
                            this.choose_files(false, window, cx);
                        }
                        "open" => this.add_all(files(), true, window, cx),
                        "add" => this.add_all(files(), false, window, cx),
                        "link" => this.open_link(value, window, cx),
                        "failed" => this.say(value, true, cx),
                        "recognized" => this.recognized(value == "1", cx),
                        "volume" => {
                            let by = if value == "up" { -1 } else { 1 };
                            match this.hears(cx) {
                                Some(o) => o.update(cx, |o, _| o.turn(by)),
                                None => this.turn(by),
                            }
                        }
                        "pad" => this.pad_pressed(&value, window, cx),
                        #[cfg(target_os = "android")]
                        "media" => crate::media_phone::MediaControlEvent::read(&value).into_iter().for_each(|key| match this.parallel.others.iter().find(|o| o.read(cx).listens().is_some()).cloned() {
                            Some(o) => o.update(cx, |o, cx| o.media_pressed(key, cx)),
                            None => this.media_pressed(key, cx),
                        }),
                        // The system may have changed what this app wanted while another was in front.
                        "back" => {
                            // Apps may have come or gone, and one be chosen.
                            std::thread::spawn(know_lookup_apps);
                            WANTED.lock().unwrap().clear();
                            want("fast", if MOVES.get().2 { "1" } else { "0" });
                            this.run_nearby(cx);
                            this.shows_nearby(true);
                            this.reader.iter_mut().for_each(|r| r.light = Light::default());
                            // What came from other devices since it was closed.
                            static FIRST: std::sync::Once = std::sync::Once::new();
                            FIRST.call_once(|| this.tell_widgets());
                        }
                        "away" => {
                            this.shows_nearby(false);
                            this.tell_widgets();
                        }
                        _ => {}
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// The screen's light as it is now, from 0 to 1.
    pub fn lit(&self) -> f32 {
        let own = Some(self.settings.screen_brightness / 100.).filter(|v| !self.settings.auto_screen_brightness && *v >= 0.);
        self.reader.as_ref().and_then(|r| r.light.now).or(own).or_else(|| ask("lit", "").parse().ok()).unwrap_or(0.5).clamp(0., 1.)
    }

    /// Sets that, and keeps it if it isn't the system's to say.
    pub fn light_up(&mut self, to: f32, done: bool) {
        let keeps = done && !self.settings.auto_screen_brightness;
        if let Some(r) = &mut self.reader {
            r.light.now = (!keeps).then_some(to);
        }
        if keeps {
            self.set(|s| s.screen_brightness = (to * 100.).round());
        }
    }

    /// A finger that slides up or down along the left edge of the page.
    pub fn slides_light(&self, x: f32) -> bool {
        phone() && self.settings.swipe_brightness_gesture && x <= f32::from(self.room.width) * 0.1
    }

    /// It went that far down since it began at this light.
    pub fn slide_light(&mut self, from: f32, far: f32, done: bool) {
        let to = slid(from, far, self.tall);
        self.light_up(to, done);
        if let Some(r) = &mut self.reader {
            r.light.shows = Some(done.then(Instant::now));
        }
    }

    /// How much light there is, while a finger sets it and a while after.
    pub fn render_light(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.reader.as_ref()?.light.shows?;
        let (t, level) = (self.theme, self.lit());
        let light = &mut self.reader.as_mut()?.light;
        let since = light.shows?;
        let here = since.is_none_or(|s| s.elapsed() < HIDES);
        let (shown, moves) = light.fade.show(here);
        if t.eink && !here || !here && !moves {
            light.shows = None;
            return None;
        }
        if moves {
            window.request_animation_frame();
        } else if let Some(since) = since {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(HIDES.saturating_sub(since.elapsed())).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        let tens = |v: f32| if t.eink { (v / 10.).round() * 10. } else { v };
        let bar = div().relative().h(px(160.)).w(px(6.)).overflow_hidden().rounded_full().bg(t.faint(0.2))
            .child(div().absolute().bottom_0().left_0().w_full().rounded_full().bg(t.text).h(gpui::relative(tens(level.sqrt() * 100.) / 100.)));
        let card = div().flex().flex_col().items_center().gap_2().rounded_full().px_2().py_3().bg(t.base100.opacity(0.9)).raised(&t, Styled::shadow_md).map(|el| crate::glass::Glassy::glassy(el, crate::glass::Kind::Bar, &t))
            .child(div().text_xs().line_height(px(16.)).child(format!("{:.0}", tens((level * 100.).round()))))
            .child(bar)
            .child(icon("PiSun", 16., t.text));
        Some(div().absolute().top_0().bottom_0().left(px(12.)).flex().items_center().opacity(if t.eink { 1. } else { shown }).child(card).into_any_element())
    }
}

/// How long it is there after the finger.
const HIDES: Duration = Duration::from_millis(600);

/// The light after a finger went this far down from another: as evenly as the eye sees it, all of it in a window's height.
fn slid(from: f32, far: f32, high: f32) -> f32 {
    (from.clamp(0., 1.).sqrt() - far / high.max(1.)).clamp(0., 1.).powi(2)
}

#[test]
fn titles_fit_beside_reported_cutouts_only() {
    let mut a = Around { camera: [px(160.), px(200.)], ..Default::default() };
    a.cutout.top = px(40.);
    assert_eq!(a.title_left(360., 130., 18., false), Some(12.));
    assert_eq!(a.title_left(360., 160., 18., false), None);
    assert_eq!(a.title_left(360., 100., 40., false), None);
    assert_eq!(a.title_left(360., 80., 18., true), None);
    a.camera = [px(0.), px(50.)];
    assert_eq!(a.title_left(360., 80., 18., true), Some(140.));
    assert_eq!(a.title_left(360., 250., 18., true), None);
    assert_eq!(a.title_left(360., 175., 18., false), Some(173.));
    a.camera = [px(0.); 2];
    assert_eq!(a.title_left(360., 80., 18., false), None);
}

#[test]
fn light_follows_a_finger() {
    assert_eq!(slid(0.25, -250., 1000.), 0.5625);
    assert_eq!((slid(0.25, 600., 1000.), slid(0.25, -600., 1000.), slid(-1., 0., 0.)), (0., 1., 0.));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_keep_clear_of_round_corners() {
        let phone = Around { corner: px(40.), ..Default::default() };
        // Readest's getCornerClearance gives these.
        for (edge, clear) in [(0., 44.), (10., 17.5425), (40., 0.), (60., 0.)] {
            assert!((phone.clearance(edge) - clear).abs() < 0.001, "{edge}: {}", phone.clearance(edge));
        }
        assert_eq!(Around::default().clearance(0.), 0.);
    }
}
