//! Readest, native: its library and its reader in one window. The books, their pages and the sync
//! are readest-core's; this draws what it says and passes on clicks and keys. The programs are `main.rs` for desktops
//! and `mobile` for Android.
//!
//!   readest-native [BOOK...]     adds the books, and opens the last
//!   READEST_NATIVE_HOME=DIR      keeps the library there

mod account;
mod aloud;
mod assets;
mod audiobook;
mod bar;
mod bookshelves;
mod browser;
mod carry;
mod catalogs;
mod chapters;
mod chat;
mod color;
mod covers;
mod details;
mod device;
mod dialogs;
mod discord;
mod drawing;
mod field;
mod find;
mod flights;
mod folders;
mod groups;
mod handles;
mod integrations;
mod keep;
mod keys;
mod lens;
mod lookup;
mod media;
#[cfg(any(target_os = "android", target_os = "ios"))]
mod media_phone;
mod glass;
mod material;
mod mods;
mod motion;
mod nearby;
mod next;
mod peek;
mod notebook;
mod notes;
mod novel;
#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod own;
mod pad;
mod page;
mod pairing;
mod palette;
mod parallel;
mod player;
mod pulls;
mod passing;
mod proofread;
mod quote;
mod reader;
mod reflow;
mod roles;
mod ruler;
mod session;
mod settings;
mod share;
mod shelf;
mod sidebar;
mod slim;
mod solo;
mod stats;
mod status;
mod stream;
mod syncing;
mod tags;
mod texture;
mod theme;
mod themes;
mod times;
#[cfg(windows)]
mod explorer;
#[cfg(windows)]
mod tray;
mod anki;
mod homes;
mod trackers;
mod turn;
mod ui;
mod update;
mod upright;
mod viewer;
mod vim;
#[cfg(feature = "report")]
mod sweep;
mod vocabulary;
mod voices;
mod welcome;
mod widgets;
mod windows;
mod words;
mod xray;
mod zoom;

use glass::Glassy;
use dialogs::Dialog;
use futures::{StreamExt, channel::mpsc};
use gpui::{
    App, Bounds, Context, CursorStyle, Decorations, Edges, Entity, ExternalPaths, FocusHandle, FontWeight, HitboxBehavior,
    MouseButton, PathPromptOptions, Pixels, Point, ResizeEdge, SharedString, Size, Task, Window,
    WindowControlArea, canvas, div, point, prelude::*, px, size,
};
use readest_core::{
    cloud::Account,
    homes::books,
    library::{self, Library, Settings, Shared, lock},
    sync::{Do, News, Sync},
};
use std::{
    rc::Rc,
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    time::Duration,
};
use theme::Theme;

/// Room around the window for its shadow, where this app draws its frame itself.
const SHADOW: f32 = 10.;
/// Windows are the user's to open, move and size elsewhere; a phone has the one.
pub use readest_core::phone;

/// The menu that is open. The last ones are at where the mouse was pressed.
#[derive(Clone, PartialEq)]
pub enum Menu {
    Import(bool),
    View,
    App,
    Page,
    Book,
    /// What the notes in the sidebar are narrowed down by.
    Notes,
    Delete,
    More,
    XRay,
    Choice(SharedString),
    /// A color to pick, by what it is of.
    Color(SharedString),
    /// What is done to text as it is selected.
    Quick,
    /// On a picture in the book.
    OnPicture,
    /// The button that ends Read Aloud, over the cover in the bar.
    Ends,
    OnBook(String, Point<Pixels>),
    OnGroup(Vec<String>, Point<Pixels>),
}

/// A panel whose edge is pulled.
#[derive(Clone, Copy, PartialEq)]
pub enum Pull {
    Side,
    Notebook,
    Details,
    /// A popup: its corner or its title, from where, and where it was.
    Popup { grip: bool, from: (gpui::Point<Pixels>, readest_core::section::Rect) },
    /// The reading ruler: where the pointer was, and where it was.
    Ruler(f32, f32),
    /// A sheet by its handle.
    Sheet,
    /// The tools to draw with: how far their corner is off the pointer, and how large they are.
    Tools { off: (f32, f32), bar: (f32, f32) },
    /// What parts two books: from where, how much of so many px the first one had then.
    Books { upright: bool, from: f32, split: f32, all: f32 },
    /// The handle of a note in the margin: from where, how wide that was, and whether it is left of the text.
    Note { from: f32, width: f32, left: bool },
}

/// A message for a while.
/// What a message is of: Readest shows each in a place and with a sign of its own.
#[derive(Clone, Copy, PartialEq)]
pub enum Said {
    Plain,
    Done,
    Warning,
    Failed,
}

impl From<bool> for Said {
    fn from(failed: bool) -> Self {
        if failed { Said::Failed } else { Said::Plain }
    }
}

struct Toast {
    message: SharedString,
    kind: Said,
    /// Its time is over.
    goes: bool,
    fade: motion::Fade,
    _gone: Task<()>,
}

pub struct Transfer {
    pub hash: String,
    pub title: String,
    pub up: bool,
    pub done: f32,
    pub failed: Option<String>,
}

pub struct Readest {
    pub library: Shared,
    pub sync: Rc<Sync>,
    /// The reading statistics that are shown, and those of the book whose details are.
    pub update: update::Update,
    pub stats: Option<Box<stats::Showing>>,
    pub vocabulary: Option<Box<vocabulary::Vocabulary>>,
    /// The books that are read into their X-Ray, by their hashes.
    pub xrays: std::collections::HashMap<String, xray::Update>,
    pub total: Option<readest_core::stats::Total>,
    /// The window is for one book, not for the shelf.
    pub alone: bool,
    /// Other windows don't know yet what was set here.
    changed: bool,
    /// The next book is for this window.
    here: bool,
    pub settings: Settings,
    pub theme: Theme,
    pub account: Option<Account>,
    /// Their picture.
    face: Option<PathBuf>,
    pub syncing: bool,
    pub transfers: Vec<Transfer>,
    /// Opened as soon as it is downloaded.
    pub wanted: Option<String>,
    /// Where a link is to in a book, until that is open.
    spot: Option<(String, String)>,
    pub shelf: shelf::Shelf,
    pub reader: Option<reader::Reader>,
    /// The books beside it in this window.
    pub parallel: parallel::Parallel,
    pub menu: Option<Menu>,
    pub unfolded: HashMap<&'static str, [motion::Fade; 2]>,
    pub dialog: Option<Dialog>,
    number_input: Option<ui::NumberInput>,
    /// The book whose details are shown, in a dialog or beside the shelf, and whether there is room for them there.
    pub details: Option<details::Details>,
    pub peek: Option<peek::Peek>,
    pub can_pin: bool,
    /// A cover by itself, over everything.
    pub cover: Option<viewer::Viewer>,
    /// The settings dialog's last tab, and its style sheet.
    pub tab: settings::Tab,
    pub css: Entity<field::Field>,
    /// How high that is, and where its corner was taken hold of.
    css_high: (f32, Option<f32>),
    pub theme_editor: Option<themes::Editor>,
    pub picker: Option<color::Picker>,
    /// A page of the settings behind one of their rows.
    pub sub: Option<settings::Sub>,
    awake: Option<status::Awake>,
    pub fonts: Option<settings::FontList>,
    pub watch: folders::Watch,
    /// The interface has the fonts there are to choose from.
    pub faces: bool,
    /// The pictures under pages and the shelf, as they are over each color.
    textures: texture::Textures,
    /// Whether the theme page is about the shelf, not the books.
    pub of_shelf: (bool, bool),
    pub label: Option<(SharedString, Entity<field::Field>)>,
    /// The edge of a panel follows the pointer.
    pub pull: Option<Pull>,
    /// How much the sidebar is beside the page and not over it, as that changes.
    pub side_pins: f32,
    /// The window is narrower than Readest's layout for desktops needs; and whether the reader's bars are the ones for phones.
    pub slim: bool,
    pub phone: bool,
    /// What a phone's own bars and its camera cover of the window. The app is between them; what is over all goes under them.
    pub inset: Edges<Pixels>,
    /// The height of the whole window, and what of it is the app's.
    pub tall: f32,
    pub room: Size<Pixels>,
    pub tray: Option<slim::Tray>,
    trays: [motion::Fade; 3],
    pulls: pulls::Pulls,
    /// The book that is still read aloud after it was left.
    playing: Option<reader::Reader>,
    /// The last sleep timer can finish while a different book or dialog is open.
    sleep_ended: Option<(String, readest_core::reader::Spot, readest_core::reader::Spot)>,
    audiobook: Option<audiobook::Audiobook>,
    podcast: Option<audiobook::Podcast>,
    pairing: Option<Box<pairing::Pairing>>,
    /// The libraries of the Audiobookshelf server that Settings show.
    abs_libraries: Option<Result<Vec<(String, String)>, ()>>,
    pub sheet: motion::Sheet,
    /// Between the shelf and a book.
    pass: Option<motion::Pass>,
    /// How large the window was in the last frame, if that was one screen alone.
    seen: Option<Size<Pixels>>,
    /// Since when the dialog is there, and the one that is going.
    came: Option<(std::mem::Discriminant<Dialog>, motion::Moment)>,
    going: Option<(Dialog, motion::Moment)>,
    /// Which screens there are, to tell when there are others.
    scene: [bool; 4],
    look: Option<mods::Look>,
    toast: Option<Toast>,
    /// The PIN is asked for before anything else.
    lock: Option<keep::Pin>,
    pub voices: voices::Shelf,
    pub dictionaries: lookup::Opened,
    pub naming: Option<settings::Naming>,
    pub passphrase: Option<syncing::Passphrase>,
    /// A font of the cloud that was chosen, and whether for serif.
    pub font_wanted: Option<(String, bool)>,
    pub locks: syncing::Locks,
    pub joining: Option<settings::Joining>,
    pub serving: Option<settings::Serving>,
    mailbox: Option<settings::Mailbox>,
    drops: nearby::Drops,
    casting: roles::Casting,
    audio: chapters::Audio,
    lens: lens::Lens,
    servers: settings::Servers,
    flows: settings::flow::Flows,
    /// What came by itself for a series that is kept on this device.
    kept: HashSet<String>,
    /// The reader's own instructions for the AI that explains words.
    pub prompt: Entity<field::Field>,
    /// A catalog on the web that is looked through, where the shelf is; and one that is written.
    pub browser: Option<catalogs::Browser>,
    pub form: Option<catalogs::Form>,
    pub ruling: Option<proofread::Ruling>,
    pub learning: Option<keys::Learning>,
    /// The books' metadata is read again: how far that is.
    refreshing: Option<SharedString>,
    adding: usize,
    pub focus: FocusHandle,
}

thread_local! {
    /// A book is open where the phone has one window.
    static READS: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    /// How far a page reaches in beside the camera: its margin is smaller than the title's line, or there is none.
    static LIFT: std::cell::Cell<Pixels> = const { std::cell::Cell::new(px(0.)) };
}

impl Readest {
    /// A window for this book, or for the shelf, with files to open; or a book beside another.
    pub fn new(book: Option<String>, files: Vec<PathBuf>, parallel: parallel::Parallel, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let own = parallel.first.is_none();
        let common = cx.global::<windows::Common>();
        let (library, sync, locked) = (common.library.clone(), common.sync.clone(), common.locked);
        mods::begin(&lock(&library).dir().to_owned(), window, cx);
        let settings = lock(&library).settings().clone();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        window.set_clock(motion::tick);
        // However the window is closed.
        cx.on_release(|this, _| {
            this.stop_playing();
            this.end_book();
        })
        .detach();
        if own {
            let this = cx.weak_entity();
            window.on_window_should_close(cx, move |window, cx| {
                let _ = this.update(cx, |this, cx| this.stays(window, cx));
                !windows::hides(window, cx)
            });
        }
        cx.observe_window_appearance(window, |_, _, cx| cx.notify()).detach();
        // What was typed in is gone: keys are for the app again.
        cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx)).detach();
        cx.observe_window_activation(window, move |this, window, cx| {
            let active = window.is_window_active();
            if active {
                mods::look_around();
                // A phone comes back to the app more often than it starts it.
                if own {
                    this.look_for_update(false, cx);
                }
                if this.reader.is_none() {
                    this.look_in_folders(window, cx);
                }
                this.sync.ask(this.reader.as_ref().map_or(Do::Library, |r| Do::Book(r.book.hash.clone())));
                this.drain_inbox(cx);
            }
            this.run_nearby(cx);
            this.shows_nearby(active);
            this.links_active(active, cx);
            // The focus may only go from one part of a window to another.
            if !active && this.reader.is_some() {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(100)).await;
                    let _ = this.update_in(cx, |this, window, _| if let Some(r) = this.reader.as_ref().filter(|_| !window.is_window_active()) { r.ask(readest_core::reader::Ask::LooksAway) });
                }).detach();
            }
        })
        .detach();
        let mut shelf = shelf::Shelf::new(window, cx);
        shelf.changed(&library);
        let prompt = cx.new(|cx| {
            let mut f = field::Field::new("Explain the selected text in {{targetLang}}. Focus on historical context and word origins. Skip examples and synonyms.", cx).lines();
            f.set(settings.dictionary_settings.context_system_prompt.clone().unwrap_or_default(), cx);
            f
        });
        cx.subscribe(&prompt, |this, field, typed: &field::Typed, cx| {
            if let field::Typed::Changed = typed {
                let text = field.read(cx).text().to_owned();
                this.set(|s| s.dictionary_settings.context_system_prompt = Some(text));
            }
        })
        .detach();
        let mut this = Self {
            lock: locked.then(|| keep::Pin::new(keep::PinFor::Unlock)),
            refreshing: None,
            voices: voices::Shelf::new(cx),
            dictionaries: Default::default(),
            naming: None, passphrase: None, font_wanted: None, locks: Default::default(), joining: None, serving: None, mailbox: None, drops: Default::default(), casting: Default::default(), audio: chapters::Audio::begin(book.is_none(), cx), lens: Default::default(), servers: Default::default(), flows: Default::default(), kept: HashSet::new(), prompt, browser: None, form: None, ruling: None,
            learning: None,
            alone: book.is_some(),
            changed: false,
            here: true,
            theme: Theme::of(&settings, false, window),
            shelf,
            account: sync.cloud.account(), face: None,
            library, sync, settings, focus, syncing: false, transfers: Vec::new(), wanted: None, spot: None, reader: None, parallel, menu: None,
            unfolded: HashMap::new(), dialog: None, details: None, peek: None, can_pin: false, cover: None, toast: None, adding: 0, tab: settings::Tab::Font,
            css: cx.new(|cx| field::Field::new("Enter CSS for book content styling...", cx).pale(0.7).lines()), css_high: (320., None),
            theme_editor: None, number_input: None,
            update: Default::default(), stats: None, vocabulary: None, xrays: Default::default(),
            total: None,
            picker: None,
            sub: None,
            awake: None,
            fonts: None,
            faces: false,
            watch: Default::default(),
            textures: Default::default(),
            of_shelf: (true, true),
            label: None,
            pull: None,
            side_pins: 0.,
            slim: false, phone: false, inset: Edges::default(), tall: 0., room: Size::default(), tray: None, trays: slim::trays(), pulls: Default::default(), sheet: Default::default(), playing: None, sleep_ended: None, audiobook: None, podcast: None, pairing: None, abs_libraries: None,
            pass: None, seen: None,
            came: None,
            going: None,
            scene: [false; 4],
            look: None,
        };
        this.measure(window);
        if own {
            this.listen_to_driver(window, cx);
        }
        // Long lists are read before they are asked for, so that nobody waits for that.
        let (stats, words) = { let library = lock(&this.library); (library.stats.clone(), library.words.clone()) };
        cx.background_spawn(async move {
            lock(&stats).load();
            lock(&words).all();
        })
        .detach();
        if own {
            Self::hear_phone(window, cx);
            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            Self::hear_pad(window, cx);
            Self::watch_catalogs(cx);
            this.look_for_update(false, cx);
            readest_core::speech::served::keep_in(lock(&this.library).dir().join("Cache").join("voices.json"));
            this.know_served(false, cx);
        }
        let last = || this.settings.last_open_book.clone().filter(|_| this.settings.open_last_books && files.is_empty() && cx.windows().len() < 2);
        let launch = if cfg!(target_os = "android") && own && book.is_none() && files.is_empty() {
            session::launch(&device::ask("restore", ""), mods::mods().restore_interrupted_session)
        } else {
            session::Launch::Usual
        };
        match launch {
            session::Launch::Resume(hash, state) => this.open_book_with_session(&hash, Some(state), window, cx),
            session::Launch::Library => this.here = false,
            session::Launch::Usual => match book.or_else(last) {
                Some(hash) => this.open_book(&hash, window, cx),
                None if files.is_empty() => this.here = false,
                None => {}
            },
        }
        this.add(files, true, window, cx);
        this.look_for_face(cx);
        // It starts in the book.
        this.pass = None;
        if locked {
            this.blink(cx);
            this.recognize();
        } else if own && !this.alone {
            this.welcome_once(cx);
        }
        // Exercise real menu transitions on the CI simulator, never on a device.
        #[cfg(all(target_os = "ios", target_abi = "sim"))]
        if let Some(path) = std::env::var_os("READEST_MENU_CHECK") {
            cx.spawn_in(window, async move |this, cx| {
                for step in ["welcome", "glass", "ready", "app", "view", "mods", "reflows", "choice", "dismiss", "library", "import", "details", "compact", "pdf", "epub", "shelf"] {
                    while std::fs::read_to_string(&path).ok().as_deref() != Some(step) {
                        cx.background_executor().timer(std::time::Duration::from_millis(200)).await;
                    }
                    while this.update(cx, |this, _| this.adding != 0).unwrap_or(false) {
                        cx.background_executor().timer(Duration::from_millis(200)).await;
                    }
                    if this.update_in(cx, |this, window, cx| {
                        match step {
                            "welcome" => assert!(matches!(this.dialog, Some(Dialog::Welcome(_)))),
                            "glass" => this.change_mods(|m| (m.material, m.liquid_glass) = (false, true), cx),
                            "ready" => this.accept_welcome(window, cx),
                            "app" => this.open_bar_menu(Menu::App, cx),
                            "view" => this.open_bar_menu(Menu::View, cx),
                            "mods" => {
                                this.tab = settings::Tab::Mods;
                                this.open_settings(cx);
                            }
                            "reflows" => {
                                this.sub = Some(settings::Sub::Reflows);
                                this.look_at_reflows(cx);
                            }
                            "choice" => this.menu = Some(Menu::Choice("Reflow Quality".into())),
                            "dismiss" => this.menu = None,
                            "import" => {
                                let root = std::path::Path::new(&path).parent().unwrap();
                                this.add(vec![root.join("sample-alice.epub"), root.join("sample-paper.pdf")], false, window, cx);
                            }
                            "details" | "pdf" | "epub" => {
                                let format = if step == "epub" { "EPUB" } else { "PDF" };
                                let hash = lock(&this.library).books().find(|b| b.format.eq_ignore_ascii_case(format)).expect("fixture imported").hash.clone();
                                if step == "details" {
                                    this.show_details(&hash, cx);
                                } else {
                                    if this.reader.is_some() { this.close_book(); }
                                    this.open_book(&hash, window, cx);
                                    assert!(this.reader.as_ref().is_some_and(|r| r.book.hash == hash));
                                }
                            }
                            "compact" => this.change_mods(|m| m.hide_empty_details = true, cx),
                            "shelf" => this.close_book(),
                            _ => (this.sub, this.dialog) = (None, None),
                        }
                        cx.notify();
                        eprintln!("Menu check {step}");
                    }).is_err() { break; }
                }
            }).detach();
        }
        this
    }

    fn set_frame(&self, reading: bool) {
        READS.set(reading);
        // At small margins the header can share the cutout band only when it
        // needn't stay centered or compete with the system's status icons.
        let lift = if !self.settings.show_header { f32::MAX }
            else if self.settings.always_show_status_bar {
                let around = device::around();
                f32::from(around.cutout.top - around.status).min(0.)
            } else if mods::mods().center_header { 0. }
            else { (16. - self.settings.margin_top_px).max(0.) };
        LIFT.set(px(lift));
    }

    /// Which of Readest's layouts the window has room for.
    fn measure(&mut self, window: &Window) {
        self.set_frame(self.reader.is_some());
        let room = Self::room(window);
        (self.tall, self.room) = (f32::from(window.viewport_size().height - device::around().keyboard), room);
        ui::fit(f32::from(room.width), f32::from(room.height + device::around().keyboard));
        self.slim = ui::slim();
        self.phone = self.slim || phone() && room.width <= room.height;
        self.inset = if phone() { Self::frame(window) } else { Edges::default() };
        if words::from_right() {
            // What is on the left is so on the page alone.
            let side = self.inset.left.max(self.inset.right);
            (self.inset.left, self.inset.right) = (side, side);
        }
        if self.has_keys() {
            self.settle_phone();
        }
    }

    /// Changes settings. Those of a book that is open change for it alone if the reader wants that.
    pub fn set(&mut self, change: impl FnOnce(&mut Settings)) {
        let hash = self.reader.as_ref().map(|r| r.book.hash.as_str());
        let mut library = lock(&self.library);
        // Whether the sidebar is there is each window's own affair.
        let side = self.settings.is_side_bar_visible;
        let unsynced = |l: &Library| hash.and_then(|h| l.book(h)).is_some_and(|b| b.unsynced);
        let before = unsynced(&library);
        library.set_in(hash, |s| {
            s.is_side_bar_visible = side;
            change(s);
        });
        let was = std::mem::replace(&mut self.settings, library.settings_in(hash));
        // To put thousands of books in order takes longer than a frame has: only for what changes that.
        self.shelf.stale |= self.settings.replicas != was.replicas || self.settings.others(&was).iter().any(|o| o.starts_with("library") || matches!(o.as_str(), "absServers" | "uiLanguage"));
        if unsynced(&library) != before || library.settings().replicas.rows.values().any(|r| r.unsent) {
            self.sync.ask(Do::Changed);
        }
        self.changed = true;
    }

    /// Takes over what else changed them.
    pub fn reset(&mut self) {
        let side = self.settings.is_side_bar_visible;
        self.settings = lock(&self.library).settings_in(self.reader.as_ref().map(|r| r.book.hash.as_str()));
        self.settings.is_side_bar_visible = side;
        self.shelf.stale = true;
    }

    /// A message for a few seconds; a failure stays longer.
    pub fn say(&mut self, message: impl Into<SharedString>, kind: impl Into<Said>, cx: &mut Context<Self>) {
        let kind = kind.into();
        let time = Duration::from_secs(if kind == Said::Plain { 3 } else { 5 });
        let gone = cx.spawn(async move |this, cx| {
            for (time, goes) in [(time, true), (Duration::from_millis(300), false)] {
                cx.background_executor().timer(time).await;
                let _ = this.update(cx, |this, cx| {
                    this.toast.iter_mut().for_each(|t| t.goes = goes);
                    if !goes {
                        this.toast = None;
                    }
                    cx.notify();
                });
            }
        });
        self.toast = Some(Toast { message: message.into(), kind, goes: false, fade: motion::Fade::new(300.), _gone: gone });
        cx.notify();
    }

    fn look_for_face(&mut self, cx: &mut Context<Self>) {
        let (cloud, dir) = (self.sync.cloud.clone(), lock(&self.library).dir().to_owned());
        let face = cx.background_spawn(async move { cloud.face(&dir) });
        cx.spawn(async move |this, cx| {
            let face = face.await;
            let _ = this.update(cx, |this, cx| if this.face != face {
                this.face = face;
                cx.notify();
            });
        })
        .detach();
    }

    pub fn news(&mut self, news: News, window: &mut Window, cx: &mut Context<Self>) {
        let title = |this: &Self, hash: &str| lock(&this.library).book(hash).map(|b| b.title.clone()).unwrap_or_default();
        match news {
            News::Account(account) => {
                if account.is_some() && matches!(self.dialog, Some(Dialog::SignIn(_))) {
                    self.close_dialog(window, cx);
                    self.say("Signed in. Your library is syncing.", false, cx);
                }
                self.account = account;
                self.look_for_face(cx);
                self.know_served(false, cx);
                // Signing out starts the sync over: what the settings say of it changed.
                self.reset();
            }
            News::Code(code) => self.told_code(code, cx),
            News::TooManyDevices(devices) => self.told_devices(devices, cx),
            News::SignInFailed(e) => self.told_sign_in_failed(e),
            News::Syncing(on) => self.syncing = on,
            News::Folder(kind, step) => self.told_server(kind, Ok(step), cx),
            News::BookData(hash) => {
                if self.reader.as_ref().is_some_and(|r| r.book.hash == hash) {
                    self.casting.forget();
                    self.tell_cast();
                    self.read_xray(cx);
                }
            }
            News::FolderDone(kind, done) => self.told_server(kind, Err(done), cx),
            News::Stats => self.stats_changed(cx),
            // The next look at them shows it.
            News::Words => {}
            News::Shelf => {
                if !self.alone {
                    self.shelf.changed(&self.library);
                }
                self.rules_changed();
                self.keep_series(cx);
            }
            News::Cover(hash) => self.shelf.cover(&self.library, hash, cx),
            News::Synced(_) => {
                self.reset();
                self.look_for_face(cx);
            }
            News::Transfer { hash, done } => match self.transfers.iter_mut().find(|t| t.hash == hash && t.failed.is_none()) {
                Some(t) => {
                    t.done = done.unwrap_or(1.);
                    self.shelf.stale |= done.is_none();
                }
                None => {
                    if let Some(done) = done {
                        let up = lock(&self.library).book(&hash).is_some_and(|b| b.downloaded_at.is_some());
                        self.transfers.push(Transfer { title: title(self, &hash), hash, up, done, failed: None });
                    }
                }
            },
            News::DownloadedNotes(hash) => {
                for r in self.reader.iter().chain(&self.playing).filter(|r| r.book.hash == hash) {
                    r.ask(readest_core::reader::Ask::NotesChanged);
                }
            }
            News::Downloaded(hash) => {
                self.shelf.changed(&self.library);
                if self.wanted.take_if(|w| *w == hash).is_some() && self.reader.is_none() {
                    self.open_book(&hash, window, cx);
                } else {
                    self.say(format!("Book downloaded: {}", title(self, &hash)), false, cx);
                }
            }
            News::Locked { .. } | News::Keys { .. } | News::WrongKeys(_) => self.told_locks(news, window, cx),
            News::File(of) => {
                // What was made without it is made again.
                self.textures.clear();
                self.faces = false;
                self.reset();
                if let Some(id) = of.strip_prefix("font/") {
                    self.show_fonts(cx);
                    self.font_came(id);
                }
            }
            News::Failed(e) => {
                if let Some(t) = self.transfers.iter_mut().find(|t| t.done < 1. && e.starts_with(&t.title)) {
                    t.failed = Some(e[t.title.len()..].trim_start_matches(": ").to_owned());
                }
                self.wanted = None;
                self.say(e, true, cx);
            }
        }
        cx.notify();
    }

    /// Copies books in, off this thread; then opens the last of them, if asked.
    pub fn add(&mut self, files: Vec<PathBuf>, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.shelf.folder();
        let found = |path| readest_core::folders::Found { path, group: folder.clone().map(Some), in_place: false };
        self.add_found(files.into_iter().map(found).collect(), open, false, window, cx);
    }

    /// A book is new here: the other devices are to have it, and to lose those it stands for now.
    pub fn send_new(&mut self, hash: String, left: Vec<String>) {
        if self.account.is_some() {
            self.sync.ask(Do::Changed);
            if self.settings.sync_books {
                self.sync.ask(Do::Upload(hash));
            }
            left.into_iter().for_each(|old| self.sync.ask(Do::Remove(old)));
        }
    }

    /// The same for files that say themselves which group they go in. `quiet`: nobody asked, so what fails isn't said.
    pub fn add_found(&mut self, files: Vec<readest_core::folders::Found>, open: bool, quiet: bool, window: &mut Window, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        self.adding += files.len();
        // Only opened files come with `open`; they stay out of the library unless the reader wants them in.
        let passing = open && !self.settings.auto_import_books_on_open;
        let dir = lock(&self.library).dir().to_owned();
        let (sender, mut added) = mpsc::unbounded();
        cx.background_spawn(async move {
            for file in files {
                let _ = sender.unbounded_send((library::take_in(&dir, &file.path, file.in_place), file.group, file.path.clone()));
                readest_core::folders::forget(&file.path);
                // What a phone gives is a copy, made for this.
                if cfg!(target_os = "android") && !file.in_place {
                    let _ = std::fs::remove_file(&file.path);
                }
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            let (mut last, mut count, mut failed) = (None, 0, Vec::new());
            while let Some((book, group, path)) = added.next().await {
                let _ = this.update(cx, |this, cx| {
                    this.adding -= 1;
                    match book {
                        Ok(book) => {
                            let hash = book.hash.clone();
                            let mut left = Vec::new();
                            {
                                let mut library = lock(&this.library);
                                if passing { library.add_passing(book) } else { left = library.add(book) }
                                if let Some(group) = &group {
                                    library.set_group(std::slice::from_ref(&hash), group.as_deref());
                                }
                            }
                            this.shelf.changed(&this.library);
                            if !passing {
                                this.send_new(hash.clone(), left);
                            }
                            (last, count) = (Some(hash), count + 1);
                        }
                        Err(_) if quiet => drop(this.watch.failed.insert(path)),
                        Err(e) => failed.push((path.file_name().unwrap_or_default().to_string_lossy().into_owned(), e)),
                    }
                    cx.notify();
                });
            }
            let _ = this.update_in(cx, |this, window, cx| {
                let done = if count == 1 { "1 book imported".to_owned() } else { format!("{count} books imported") };
                match last {
                    Some(hash) if open => this.open_book(&hash, window, cx),
                    Some(_) if failed.is_empty() => this.say(done.clone(), false, cx),
                    _ => {}
                }
                let why = match failed.as_slice() {
                    [] => return,
                    [(name, e)] => format!("Failed to import {name}: {e}"),
                    [..] if failed.len() < 6 => format!("Failed to import {}", failed.iter().map(|f| f.0.as_str()).collect::<Vec<_>>().join(", ")),
                    [(name, _), ..] => format!("Failed to import {name} and {} more", failed.len() - 1),
                };
                this.say(if count > 0 { format!("{done}. {why}") } else { why }, true, cx);
            });
        })
        .detach();
        cx.notify();
    }

    pub fn choose_files(&mut self, folder: bool, window: &mut Window, cx: &mut Context<Self>) {
        if folder && phone() && !cfg!(target_os = "ios") {
            // The phone says what was in it.
            return drop(device::ask("folder", &readest_core::formats::ENDINGS.join(" ")));
        }
        if folder && !cfg!(target_os = "ios") {
            return self.choose_folder(cx);
        }
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: !folder, directories: folder, multiple: !folder, prompt: Some("Import books".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let result = chosen.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(Ok(Some(paths))) => this.add_all(paths, false, window, cx),
                Ok(Err(e)) => this.say(format!("Can't show the file picker: {e}. You can drop books on this window."), true, cx),
                Err(_) => this.say("The file picker closed unexpectedly. You can drop books on this window.", true, cx),
                Ok(Ok(None)) => {}
            });
        })
        .detach();
    }

    /// Books, and the books in folders.
    fn add_all(&mut self, paths: Vec<PathBuf>, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        let (folders, mut files): (Vec<_>, Vec<_>) = paths.into_iter().partition(|p| p.is_dir());
        let mut folders: Vec<_> = folders.into_iter().map(|f| (f, 0)).collect();
        while let Some((folder, depth)) = folders.pop() {
            for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
                let (path, kind) = (entry.path(), entry.file_type());
                let known = readest_core::formats::can_open(&path);
                if kind.as_ref().is_ok_and(|k| k.is_file()) && known {
                    files.push(path);
                } else if kind.is_ok_and(|k| k.is_dir()) && depth < 8 {
                    folders.push((path, depth + 1));
                }
            }
        }
        if files.is_empty() {
            return self.say("No books there that can be opened.", true, cx);
        }
        files.sort();
        self.add(files, open, window, cx);
    }

    /// Opens a book, or gets it from the cloud first.
    pub fn open_book(&mut self, hash: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.open_book_with_session(hash, None, window, cx);
    }

    fn open_book_with_session(&mut self, hash: &str, resume: Option<readest_core::reader::Resume>, window: &mut Window, cx: &mut Context<Self>) {
        if resume.is_some() && !session::available(&lock(&self.library), hash) {
            self.here = false;
            return;
        }
        times::asked();
        let Some(book) = lock(&self.library).book(hash).cloned() else { return };
        if !book.can_open() {
            return self.say(format!("{} books can't be opened here yet.", book.format), true, cx);
        }
        if (book.is_streamed() && !book.is_audiobook() || books::is_theirs(&book)) && book.downloaded_at.is_none() {
            self.wanted = Some(book.hash.clone());
            return self.keep_streamed(book, window, cx);
        }
        if book.downloaded_at.is_none() && !(book.has_no_file() && book.is_audiobook()) {
            if self.account.is_none() {
                return self.sign_in(window, cx);
            }
            self.wanted = Some(book.hash.clone());
            self.sync.ask(Do::Download(book.hash));
            return cx.notify();
        }
        if book.is_audiobook() {
            return self.open_audiobook(book, window, cx);
        }
        #[cfg(feature = "report")]
        let _until = self.report(&book, window, cx);
        // The one that is read aloud comes back as it is.
        let plays = self.playing.as_ref().is_some_and(|r| r.book.hash == hash);
        // As in Readest, it takes the place of all that are open.
        if let Some(first) = self.parallel.first.clone().filter(|_| self.reader.is_some()) {
            let hash = book.hash;
            return window.defer(cx, move |window, cx| drop(first.update(cx, |f, cx| f.open_book(&hash, window, cx))));
        }
        if !self.parallel.others.is_empty() {
            self.parallel = Default::default();
        }
        if !std::mem::take(&mut self.here) && !plays && !self.alone && !phone() && self.settings.open_book_in_new_window {
            let hash = book.hash;
            return cx.defer(move |cx| windows::open_book(hash, cx));
        }
        self.dialog = None;
        self.menu = None;
        self.shelf.covers.look_again();
        let config = {
            // Its own settings come first.
            let mut library = lock(&self.library);
            let opened = readest_core::timed!(library.open_book(hash), "reads what is known of the book");
            self.settings = readest_core::timed!(library.settings_in(opened.as_ref().ok().map(|o| o.hash.as_str())), "reads its settings");
            opened
        };
        // Restore against the page's full viewport, before the first reader frame.
        if resume.is_some() {
            self.set_frame(true);
        }
        let opened = match self.playing.take_if(|_| plays) {
            Some(reader) => Ok(reader),
            None => readest_core::timed!(config.and_then(|open| reader::Reader::open(self, book, open, resume, window, cx)), "begins to read"),
        };
        self.parallel.aside = None;
        match opened {
            Ok(mut reader) => {
                reader.notebook.open = self.settings.is_notebook_pinned && !self.slim;
                self.reader = Some(reader);
                let grows = self.reader.as_ref().and_then(|r| self.shelf.grows(&r.book));
                self.pass = Some(motion::Pass::out_of(grows));
                self.go_to_spot();
                self.settings.is_side_bar_visible = self.side_rests();
                // That is written down once the cover has become the page: with all settings it takes a phone more than a frame.
                let hash = hash.to_owned();
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(900)).await;
                    let _ = this.update(cx, |this, _| if this.reader.as_ref().is_some_and(|r| r.book.hash == hash) {
                        readest_core::timed!(this.remember_book(Some(hash)), "writes down which book it is");
                    });
                }).detach();
                self.show_reading();
            }
            Err(e) => {
                self.reset();
                self.say(e, true, cx);
            }
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// The last book belongs to the device. Saving it does not change the
    /// open book's view settings or require other windows to redraw their shelves.
    fn remember_book(&mut self, hash: Option<String>) {
        let mut library = lock(&self.library);
        if library.settings().last_open_book != hash {
            library.set(|s| s.last_open_book = hash.clone());
        }
        self.settings.last_open_book = hash;
    }

    /// Back to the shelf. The book's thread saves its place and notes, and ends.
    /// One that is read aloud goes on, unseen.
    pub fn close_book(&mut self) {
        // Beside others it only goes: see `settle_books`.
        // ponytail: what is read aloud ends then, too.
        if self.parallel.cell.is_some() {
            self.end_book();
            self.menu = None;
            return;
        }
        if self.listens().is_some() && !self.alone {
            self.push_last(false);
            self.save_notebook();
            self.stop_playing();
            self.playing = self.reader.take();
            let back = self.playing.as_ref().is_some_and(|r| self.shelf.takes_back(&r.book.hash));
            self.pass = (!back).then(motion::Pass::from_playing);
        } else if let Some(reader) = self.end_book() {
            // It is only seen to leave.
            let back = self.shelf.takes_back(&reader.book.hash);
            self.pass = (!back).then(|| motion::Pass::new(Some(reader)));
        } else {
            return;
        }
        self.remember_book(None);
        self.menu = None;
    }

    pub fn close_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.leave_role();
        // What is over a dialog goes first.
        if self.learning.take().is_some() {
            return cx.notify();
        }
        if self.naming.is_some() {
            return self.end_naming(cx);
        }
        if self.is_keeping() {
            return;
        }
        if self.form.is_some() {
            self.end_catalog();
            return cx.notify();
        }
        if self.passphrase.is_some() {
            self.end_passphrase();
            return cx.notify();
        }
        if let Some(mut dialog) = self.dialog.take() {
            if let Dialog::News(crate::catalogs::Over { back, .. }) | Dialog::Missed(crate::catalogs::Over { back, .. }) = &mut dialog && let Some(back) = back.take() {
                self.dialog = Some(*back);
                return cx.notify();
            }
            match dialog {
                Dialog::SignIn(_) => self.sync.ask(Do::CancelSignIn),
                Dialog::Conflict => self.end_conflict(),
                Dialog::Peek => if let Some((_, seen)) = self.peek.take().and_then(|p| p.seen()) { cx.drop_image(seen, None) },
                Dialog::Pairing => self.pairing = None,
                Dialog::Stats => self.end_stats(),
                // It is still seen going.
                Dialog::Vocabulary => self.vocabulary.iter_mut().for_each(|v| v.over = None),
                _ => {}
            }
            self.going = motion::redux().is_none().then(|| (dialog, motion::Moment::now()));
        }
        (self.menu, self.theme_editor, self.sub, self.label) = (None, None, None, None);
        self.focus.focus(window, cx);
    }

    /// Off, light, dark, or as the system is.
    pub fn next_theme_mode(&mut self) {
        self.turn_theme_mode(true);
    }

    pub fn mode_beside(&self, on: bool) -> &'static str {
        let all = ["auto", "light", "dark", "ambient"];
        let all = &all[..if device::senses_light() { 4 } else { 3 }];
        let now = self.settings.theme(self.reader.is_some()).0;
        all[pulls::beside(all, |m| *m == now, on)]
    }

    pub fn turn_theme_mode(&mut self, on: bool) {
        // Of the shelf alone only where that was set apart.
        let apart = self.reader.is_none() && self.settings.library_theme_mode.is_some();
        let next = self.mode_beside(on);
        self.set(|s| if apart { s.library_theme_mode = Some(next.into()) } else { s.theme_mode = next.into() });
    }

    pub fn theme_mode(&self) -> (&'static str, &'static str) {
        mode_says(self.settings.theme(self.reader.is_some()).0)
    }

    /// What of the window is this app's own frame: its shadow, on Linux.
    fn frame(window: &Window) -> Edges<Pixels> {
        // On a phone, what the system's bars and the camera cover.
        if phone() {
            let (around, read) = (device::around(), READS.get());
            let (cutout, buttons) = (around.cutout, around.buttons);
            // UIKit keeps its status bar and home indicator visible while reading.
            if cfg!(target_os = "ios") { return cutout; }
            // A page is as large with the system's bars as without them.
            return if read { Edges { top: (cutout.top - LIFT.get()).max(px(0.)), ..cutout } } else {
                Edges { top: cutout.top.max(around.status), right: cutout.right.max(buttons.right), bottom: cutout.bottom.max(buttons.bottom), left: cutout.left.max(buttons.left) }
            };
        }
        let side = |tiled: bool| px(if tiled { 0. } else { SHADOW });
        match window.window_decorations() {
            Decorations::Client { tiling } => {
                Edges { top: side(tiling.top), right: side(tiling.right), bottom: side(tiling.bottom), left: side(tiling.left) }
            }
            Decorations::Server => Edges::default(),
        }
    }

    /// The window without its frame.
    pub fn room(window: &Window) -> Size<Pixels> {
        let (all, frame) = (window.viewport_size(), Self::frame(window));
        size(all.width - frame.left - frame.right, all.height - frame.top - frame.bottom - device::around().keyboard)
    }

    /// The buttons a window has at its top right, where the system draws none.
    pub fn window_buttons(&self, window: &Window) -> Option<impl IntoElement + use<>> {
        let own = cfg!(windows) || matches!(window.window_decorations(), Decorations::Client { .. });
        let t = &self.theme;
        let button = |name: &'static str, label: &'static str, area: WindowControlArea, press: fn(&mut Window, &mut App)| {
            let button = ui::round(name, 24., 16., label, t)
                .bg(t.base200.opacity(0.35))
                .occlude()
                .window_control_area(area)
                // Windows does it itself, for its snap menu.
                .when(!cfg!(windows), |b| b.on_click(move |_, window, cx| press(window, cx)));
            if t.eink { button.into_any_element() } else { ui::presses(label, [1.05, 1.05], 200., motion::TAILWIND, button).into_any_element() }
        };
        let whole = window.is_maximized() || window.is_fullscreen();
        own.then(|| {
            div()
                .id("window-buttons")
                .flex()
                .flex_none()
                .items_center()
                .gap_2()
                .child(button("WinMin", "Minimize", WindowControlArea::Min, |w, _| w.minimize_window()))
                .child(button(if whole { "WinRestore" } else { "WinMax" }, "Maximize or Restore", WindowControlArea::Max, |w, _| {
                    if w.is_fullscreen() { w.toggle_fullscreen() } else { w.zoom_window() }
                }))
                .child(button("WinClose", "Close", WindowControlArea::Close, windows::close))
        })
    }

    fn render_toast(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (t, slim) = (self.theme, self.slim);
        let wide = f32::from(Self::room(window).width);
        // What is waited for is no message: that one goes, and what came of it comes.
        let waits = (self.toast.is_none() && self.adding == 0).then(|| self.wanted.as_ref()).flatten().filter(|_| motion::redux().is_some());
        let part = waits.map(|w| self.transfers.iter().find(|x| x.hash == *w && x.failed.is_none()).map_or(0., |x| x.done));
        let said = self.toast.as_mut().map(|t| (t.message.clone(), t.kind, t.fade.show(!t.goes)));
        let adding = || (self.adding > 0).then(|| (format!("Importing {} books…", self.adding).into(), Said::Plain, (1., false)));
        let wanted = || self.wanted.as_ref().map(|_| ("Downloading book…".into(), Said::Plain, (1., false)));
        let (message, kind, (shown, moves)): (SharedString, Said, (f32, bool)) = said.or_else(adding).or_else(wanted)?;
        if moves && !t.eink {
            window.request_animation_frame();
        }
        let plain = kind == Said::Plain;
        // With Animations Redux it comes and goes by itself.
        let shown = if motion::redux().is_some() { 1. } else { shown };
        let words = div().font_weight(FontWeight::MEDIUM).map(|el| match (plain, slim) {
            (true, _) => el.max_w(px(wide * if slim { 0.6 } else { 0.8 })).truncate(),
            (false, true) => el.min_w(px(wide * 0.6)).max_w(px(wide * 0.8)),
            (false, false) => el.min_w(px(160.)).max_w(px(320.)),
        });
        let high = if slim { 24. } else { 20. };
        // Shades that are told from the paper of every theme that comes with the app.
        let (sign, tone) = match kind {
            Said::Plain => ("MdInfo", t.text),
            Said::Done => ("MdCheckCircle", theme::hsla(if t.dark { 0x05df72 } else { 0x008236 })),
            Said::Warning => ("MdWarning", theme::hsla(if t.dark { 0xffb900 } else { 0xbb4d00 })),
            Said::Failed => ("MdError", theme::hsla(if t.dark { 0xff6467 } else { 0xe7000b })),
        };
        let close = (!plain).then(|| {
            ui::round("MdClose", 32., 18., "Dismiss", &t).flex_none().my(px(if slim { -4. } else { -6. })).mr(px(-6.)).on_click(cx.listener(|this, _, _, cx| {
                this.toast = None;
                cx.notify();
            }))
        });
        let card = div()
            .id("toast")
            .role(gpui::Role::Alert)
            .aria_label(message.clone())
            .occlude()
            .max_w(px((wide - 32.).min(640.)))
            .px_4()
            .py_3()
            .flex()
            .items_start()
            .gap_3()
            .rounded(px(8.)).curved(20.)
            .border_1()
            .border_color(if t.eink { t.text } else { t.base300 })
            .bg(t.base100)
            .when(!t.eink, |el| el.shadow_lg().opacity(shown))
            .glassy(glass::Kind::Menu, &t)
            .text_size(px(if slim { 16. } else { 14. }))
            .line_height(px(high))
            .child(div().h(px(high)).flex_none().flex().items_center().child(match part {
                Some(part) => div().size_5().child(ui::rings("part", part, 2.5, t.text, &t)).into_any_element(),
                None => ui::icon(sign, 20., if t.eink { t.text } else { tone }).into_any_element(),
            }))
            .child(words.child(message))
            .children(close);
        let card = ui::moves(if part.is_some() { "waits" } else if plain { "says" } else { "warns" }, ui::How::Rises(if plain { 1. } else { -1. }), motion::DIALOG, card);
        let place = div().absolute().left_0().right_0().flex();
        Some(match plain {
            false => place.top(px(60.)).map(|el| if slim { el.justify_center() } else { el.pr_4().justify_end() }).child(card),
            true => place.top_0().bottom_0().items_center().justify_center().child(card),
        })
    }
}

/// Which edge of the window a point in its frame is at.
fn edge_at(p: Point<Pixels>, all: Size<Pixels>) -> Option<ResizeEdge> {
    let near = px(SHADOW + 2.);
    let (top, bottom) = (p.y < near, p.y > all.height - near);
    let (left, right) = (p.x < near, p.x > all.width - near);
    Some(match (top, bottom, left, right) {
        (true, _, true, _) => ResizeEdge::TopLeft,
        (true, _, _, true) => ResizeEdge::TopRight,
        (_, true, true, _) => ResizeEdge::BottomLeft,
        (_, true, _, true) => ResizeEdge::BottomRight,
        (true, ..) => ResizeEdge::Top,
        (_, true, ..) => ResizeEdge::Bottom,
        (_, _, true, _) => ResizeEdge::Left,
        (_, _, _, true) => ResizeEdge::Right,
        _ => return None,
    })
}

/// Makes the top of the window what it is moved by.
pub fn drags_window<E: InteractiveElement>(bar: E) -> E {
    // Pressed on the bar itself, and not moved since.
    static HELD: AtomicBool = AtomicBool::new(false);
    let bar = bar.window_control_area(WindowControlArea::Drag);
    if cfg!(windows) {
        // The system moves and maximizes it.
        return bar;
    }
    // The window manager has the pointer once a move starts, and would take the second click too.
    bar.on_mouse_down(MouseButton::Left, |e, window, _| {
        HELD.store(e.click_count == 1, Ordering::Relaxed);
        if e.click_count == 2 {
            window.zoom_window();
        }
    })
    .on_mouse_up(MouseButton::Left, |_, _, _| HELD.store(false, Ordering::Relaxed))
    .on_mouse_move(|e, window, _| {
        if HELD.swap(false, Ordering::Relaxed) && e.pressed_button == Some(MouseButton::Left) {
            window.start_window_move();
        }
    })
}

impl Readest {
    /// The shelf or the open book; for a moment both, on the way from one to the other.
    fn render_screen(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let ready = self.reader.as_ref().is_some_and(|r| r.page.is_some());
        let now = |p: &mut motion::Pass| match &mut p.grows { Some(g) => g.now(ready), None => p.now() };
        let pass = self.pass.take().filter(|p| !self.theme.eink && (p.shelf.is_none() || !cx.reduce_motion())).and_then(|mut p| { let now = now(&mut p)?; Some((p, now)) });
        self.shelf.flights.borrow_mut().rests = pass.is_some();
        let out = pass.as_ref().and_then(|p| p.0.grows.as_ref()).map(|g| g.way());
        let mut render = |this: &mut Self| {
            // The shelf and the books may have a theme each.
            this.theme = Theme::of(&this.settings, this.reader.is_some(), window);
            if this.reader.is_some() {
                let title = this.camera_title(window);
                if let Some(reader) = &mut this.reader { reader.title_above = title.is_some(); }
                let page = this.render_reader(window, cx).into_any_element();
                // What a phone's camera covers is of the page, too, as that comes and goes.
                let i = this.inset;
                let page = if i == Edges::default() { page } else {
                    let paper = div().absolute().top(-i.top).right(-i.right).bottom(-i.bottom).left(-i.left).bg(this.theme.page);
                    div().size_full().relative().child(paper).child(page).children(title).into_any_element()
                };
                if motion::redux().is_some() { this.out_of_cover(page, out.clone()) } else { page }
            } else if this.browser.is_some() {
                this.render_browser(window, cx)
            } else if this.podcast.is_some() || this.audiobook.as_ref().is_some_and(|a| a.shown) {
                this.render_audiobook(window, cx)
            } else {
                this.render_shelf(window, cx).into_any_element()
            }
        };
        let Some((mut pass, shows)) = pass else {
            let screen = render(self);
            // With a menu it isn't what is to be seen later: that goes on its own.
            self.seen = self.menu.is_none().then_some(self.room);
            return ui::kept("screen", Some(screen));
        };
        // What was there is still in the window: it needn't be drawn even once.
        pass.drawn = pass.drawn.or(self.seen.take());
        let new = render(self);
        // What was, is there again for as long as that takes to draw.
        let mut trade = |this: &mut Self| {
            std::mem::swap(&mut this.reader, if pass.plays { &mut this.playing } else { &mut pass.book });
            if let Some((was, _)) = &mut pass.shelf {
                this.shelf.trade(was);
            }
        };
        let old = (pass.drawn.replace(self.room) != Some(self.room)).then(|| {
            trade(self);
            let old = render(self);
            trade(self);
            old
        });
        // What grows asks for its frames itself.
        if pass.grows.is_none() {
            window.request_animation_frame();
        }
        let old = ui::kept("screen", old);
        let place = |screen| div().absolute().inset_0().child(screen);
        if let Some(grows) = &pass.grows {
            let screen = div().size_full().relative().child(place(old).id("was")).child(place(new).occlude()).child(self.growing_cover(grows));
            self.pass = Some(pass);
            return screen.into_any_element();
        }
        let back = pass.shelf.as_ref().map(|(_, back)| *back);
        self.pass = Some(pass);
        if let Some(back) = back.filter(|_| motion::redux().is_some()) {
            let (parent, child) = motion::group_slide(back, shows);
            let (old, new) = (place(old).id("was").into_any_element(), place(new).into_any_element());
            let (under, over) = if back { (new, old) } else { (old, new) };
            let slide = |screen: gpui::AnyElement, x: f32| ui::aside(screen, move |b, _, _| gpui::Motion {
                by: gpui::point(b.size.width * x, px(0.)), ..Default::default()
            });
            return div().size_full().relative().overflow_hidden()
                .child(slide(under, parent)).child(slide(over, child))
                .child(div().absolute().inset_0().occlude()).into_any_element();
        }
        div().size_full().relative().child(place(old).id("was")).child(place(new).opacity(shows).occlude()).into_any_element()
    }

    /// The dialog, as far as it has come, or as the last one goes.
    fn render_dialogs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if self.dialog.is_none() && let Some(r) = &self.reader
            && self.sleep_ended.as_ref().is_some_and(|(hash, ..)| hash == &r.book.hash)
            && let Some((_, start, end)) = self.sleep_ended.take() {
            self.dialog = Some(Dialog::SleepEnded(start, end));
        }
        // What is in one is on glass, if they are of that.
        let theme = self.theme;
        self.theme = theme.on_glass(glass::Kind::Menu);
        let dialogs = self.render_dialogs_on(window, cx);
        self.theme = theme;
        dialogs
    }

    fn render_dialogs_on(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        if motion::redux().is_some() {
            (self.came, self.going) = (None, None);
            if self.dialog.is_none() {
                motion::WAY.set(0.);
            }
            // What is of one kind of dialog is not taken for what is of another.
            let mut kind = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(&std::mem::discriminant(self.dialog.as_ref()?), &mut kind);
            let id = ("dialog", std::hash::Hasher::finish(&kind));
            return self.render_dialog(window, cx).map(|el| div().id(id).absolute().inset_0().child(el).into_any_element());
        }
        let still = self.theme.eink;
        let (all, boxed, large) = match &self.dialog {
            Some(dialog) => {
                self.going = None;
                let kind = std::mem::discriminant(dialog);
                let since = self.came.filter(|c| c.0 == kind).get_or_insert_with(|| (kind, motion::Moment::now())).1;
                self.came = Some((kind, since));
                match motion::coming(dialog, since).filter(|_| !still) {
                    Some(shows) => shows,
                    None => return self.render_dialog(window, cx),
                }
            }
            None => {
                self.came = None;
                let (dialog, since) = self.going.take().filter(|_| !still)?;
                let shows = motion::going(&dialog, since)?;
                self.going = Some((dialog, since));
                (1., shows.0, shows.1)
            }
        };
        window.request_animation_frame();
        let goes = self.going.take().map(|(dialog, since)| {
            self.dialog = Some(dialog);
            since
        });
        (self.theme.boxes, self.theme.large) = (boxed, large);
        let el = self.render_dialog(window, cx);
        (self.theme.boxes, self.theme.large) = (1., 1.);
        if let Some(since) = goes {
            self.going = self.dialog.take().map(|d| (d, since));
        }
        el.map(|el| div().absolute().inset_0().opacity(all).child(el).into_any_element())
    }

    /// Where on the page something of the window is, which the page is told of from the other side if that is mirrored; and
    /// the other way.
    pub fn on_page(&self, at: gpui::Point<gpui::Pixels>, window: &Window) -> gpui::Point<gpui::Pixels> {
        if !words::from_right() {
            return at;
        }
        let (frame, room) = (Self::frame(window), Self::room(window));
        let both = frame.left * 2. + room.width + px(self.beside(window) - self.beside_end(window));
        point(both - at.x, at.y)
    }

    /// What lies over the shelf and the books, in all of the window.
    fn render_overs(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let mut overs: Vec<gpui::AnyElement> = self.render_dialogs(window, cx).into_iter().collect();
        overs.extend(self.render_over_details(cx));
        overs.extend(self.cover.is_some().then(|| self.render_viewer(window, cx)).flatten());
        overs.extend(self.render_replacing(cx));
        // A press beside an open menu closes it, and does nothing else.
        if self.menu.is_some() {
            overs.push(div().absolute().inset_0().occlude().on_any_mouse_down(cx.listener(|this, _, _, cx| {
                this.menu = None;
                cx.notify();
            })).into_any_element());
        }
        overs.extend(self.render_drops(cx));
        overs.extend(self.render_toast(window, cx).map(IntoElement::into_any_element));
        // Over all, so that nothing else hears of the pointer.
        if let Some(pull) = self.pull {
            let over = div().absolute().inset_0().occlude().cursor(match pull { Pull::Side | Pull::Notebook | Pull::Details | Pull::Note { .. } => CursorStyle::ResizeLeftRight, Pull::Popup { grip: true, .. } => CursorStyle::ResizeUpLeftDownRight, Pull::Popup { .. } | Pull::Tools { .. } => CursorStyle::ClosedHand, Pull::Ruler(..) | Pull::Sheet | Pull::Books { upright: true, .. } => CursorStyle::ResizeUpDown, Pull::Books { .. } => CursorStyle::ResizeLeftRight })
                .on_mouse_move(cx.listener(move |this, e: &gpui::MouseMoveEvent, window, cx| {
                    if e.pressed_button != Some(MouseButton::Left) {
                        this.pull = None;
                        return cx.notify();
                    }
                    let on_page = this.on_page(e.position, window);
                    if let Pull::Tools { off, bar } = pull {
                        this.drag_tools(off, bar, on_page, false);
                        return cx.notify();
                    }
                    if let Pull::Note { from, width, left } = pull {
                        return this.widen_note(from, width, left, on_page.x, false);
                    }
                    if let Pull::Books { .. } = pull {
                        this.pull_books(pull, e.position);
                        return cx.notify();
                    }
                    if pull == Pull::Sheet {
                        this.sheet.pull(f32::from(e.position.y), this.tall);
                        return cx.notify();
                    }
                    if let Pull::Ruler(from, top) = pull {
                        let vertical = this.reader.as_ref().is_some_and(|r| r.vertical());
                        this.drag_ruler((from, top), if vertical { -f32::from(on_page.x) } else { f32::from(e.position.y) });
                        return cx.notify();
                    }
                    if let Pull::Popup { grip, from } = pull {
                        this.pull_popup(grip, from, on_page);
                        return cx.notify();
                    }
                    if pull == Pull::Details {
                        let all = f32::from(Self::room(window).width);
                        let wide = (all - f32::from(e.position.x)).min(all - details::SHELF).max(details::LEAST).round();
                        this.settings.library_book_details_width = wide;
                        return cx.notify();
                    }
                    let part = f32::from(e.position.x - px(f32::from(Self::frame(window).left))) / f32::from(Self::room(window).width);
                    let part = if pull == Pull::Notebook { 1. - part } else { part };
                    let width = format!("{}%", (part.clamp(0.05, 0.45) * 10000.).round() / 100.);
                    // It is written down once it is let go: a mouse says where it is many times in a frame.
                    *(if pull == Pull::Notebook { &mut this.settings.notebook_width } else { &mut this.settings.side_bar_width }) = width;
                    cx.notify();
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, e: &gpui::MouseUpEvent, window, cx| {
                    match this.pull.take() {
                        Some(Pull::Sheet) => this.drop_sheet(e.position.y, window, cx),
                        Some(Pull::Popup { grip: true, .. }) => this.popup_pulled(window, cx),
                        Some(Pull::Ruler(..)) => this.ruler_dragged(),
                        Some(Pull::Tools { off, bar }) => this.drag_tools(off, bar, this.on_page(e.position, window), true),
                        Some(Pull::Note { from, width, left }) => this.widen_note(from, width, left, this.on_page(e.position, window).x, true),
                        Some(Pull::Side | Pull::Notebook | Pull::Details) => {
                            let (side, notebook, details) = (this.settings.side_bar_width.clone(), this.settings.notebook_width.clone(), this.settings.library_book_details_width);
                            this.set(|s| (s.side_bar_width, s.notebook_width, s.library_book_details_width) = (side, notebook, details));
                        }
                        _ => {}
                    }
                    cx.notify();
                }));
            overs.push(over.into_any_element());
        }
        overs
    }
}

impl Render for Readest {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        motion::draw(window.frame_time());
        device::lively(false, cx);
        crate::words::speak(&self.settings.ui_language, cx);
        if window.is_mirrored() != words::from_right() {
            window.defer(cx, |window, cx| window.set_mirrored(words::from_right().then_some(words::turns), cx));
        }
        self.seek_colors(cx);
        self.settle_books(window, cx);
        #[cfg(target_os = "android")]
        if self.parallel.first.is_none() {
            session::remember(self.reader.as_ref(), mods::mods().restore_interrupted_session);
        }
        self.go_on_fetching(window, cx);
        self.look_for_hints(cx);
        let others = self.parallel.others.clone();
        let changed = others.iter().fold(std::mem::take(&mut self.changed), |all, o| o.update(cx, |o, _| std::mem::take(&mut o.changed)) || all);
        if changed && self.reader.is_some() {
            self.start_xray(cx);
        }
        if changed && (cx.windows().len() > 1 || !others.is_empty()) {
            cx.defer(|cx| windows::each(cx, |this, _, cx| {
                this.reset();
                cx.notify();
            }));
        }
        self.theme = Theme::of(&self.settings, self.reader.is_some(), window);
        theme::set_highlights(&self.settings);
        self.picked(cx);
        // What is on another screen didn't come in: it is just there.
        let scene = [self.reader.is_some(), self.browser.is_some(), self.pass.is_some(), self.lock.is_some()];
        mods::tick(self.theme.eink, std::mem::replace(&mut self.scene, scene) != scene, cx);
        ui::hover_feedback(window, &self.theme, cx.reduce_motion());
        if mods::differs(&mut self.look, &self.theme, &self.settings, self.reader.is_some()) {
            window.dissolve(motion::dissolves());
        }
        let t = self.theme;
        if let Some(e) = lock(&self.library).failure() {
            self.toast = Some(Toast { message: e.into(), kind: Said::Failed, goes: false, fade: motion::Fade::eased(0., true), _gone: Task::ready(()) });
        }
        // One lock covers both the open book and Read Aloud, including playback over the shelf.
        let reading = self.reader.is_some();
        let speaking = self.reader.iter().chain(&self.playing).any(|r| r.listening.heard.as_ref().is_some_and(|h| h.playing));
        if self.settings.keeps_screen_awake(reading, speaking) != self.awake.is_some() {
            self.awake = match self.awake.take() {
                Some(_) => None,
                None => status::Awake::new().map_err(|e| {
                    self.set(|s| {
                        if reading { s.screen_wake_lock = false; }
                        if speaking { s.tts_screen_wake_lock = false; }
                    });
                    self.say(e, true, cx);
                }).ok(),
            };
        }
        let frame = Self::frame(window);
        self.measure(window);
        // Menus keep away from the window's edge by that much more.
        let framed = !phone() && frame != Edges::default();
        window.set_client_inset(px(if framed { SHADOW } else { 0. }));
        self.hush();
        if self.sheet.moves() || self.unfolded.values().flatten().any(|f| f.now().1) {
            window.request_animation_frame();
        }
        let screen = match self.lock.take() {
            Some(pin) => {
                let screen = self.render_lock(&pin, window, cx);
                (self.lock, self.menu, self.dialog) = (Some(pin), None, None);
                screen
            }
            None => self.render_screen(window, cx),
        };
        let hears = self.hears(cx).unwrap_or_else(|| cx.entity());
        let overs = self.render_overs(window, cx);
        let theirs = others.iter().map(|o| div().id(("over", o.entity_id())).absolute().inset_0().children(o.update(cx, |o, cx| o.render_overs(window, cx)))).collect::<Vec<_>>();
        let app = div()
            .id("app")
            .track_focus(&self.focus)
            .on_key_down(window.listener_for(&hears, Self::key))
            // A phone's Back first lowers the keyboard, and does no more than that.
            .capture_key_down(cx.listener(|this, e: &gpui::KeyDownEvent, window, cx| {
                if phone() && e.keystroke.key == "escape" && !this.focus.is_focused(window) && device::types() {
                    this.focus.focus(window, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .capture_any_mouse_down(window.listener_for(&hears, Self::mouse_key))
            .when(self.lock.is_none(), |el| el.on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| this.add_all(files.paths().to_vec(), false, window, cx))))
            .relative()
            .size_full()
            .when(!phone(), |el| el.overflow_hidden())
            .bg(t.base100)
            .font_family("Inter")
            .text_color(t.text)
            .text_size(px(14.))
            .line_height(px(20.))
            .child(screen)
            .children(overs)
            .children(theirs);
        let app = app.child(ui::fingers_move());
        div()
            .size_full()
            .when(phone(), |el| el.bg(if self.reader.is_some() { t.page } else { t.base200 }))
            .pt(frame.top)
            .pr(frame.right)
            .pb(frame.bottom + device::around().keyboard)
            .pl(frame.left)
            .when(framed, |el| {
                let edges = canvas(
                    |_, window, _| {
                        let all = Bounds::new(point(px(0.), px(0.)), window.viewport_size());
                        window.insert_hitbox(all, HitboxBehavior::Normal)
                    },
                    |_, hitbox, window, _| {
                        let Some(edge) = edge_at(window.mouse_position(), window.viewport_size()) else { return };
                        let cursor = match edge {
                            ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
                            ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
                            ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
                            ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
                        };
                        window.set_cursor_style(cursor, &hitbox);
                    },
                );
                el.child(edges.absolute().size_full())
                    .on_mouse_move(|e, window, _| {
                        if edge_at(e.position, window.viewport_size()).is_some() {
                            window.refresh();
                        }
                    })
                    .on_mouse_down(MouseButton::Left, |e, window, _| {
                        if let Some(edge) = edge_at(e.position, window.viewport_size()) {
                            window.start_window_resize(edge);
                        }
                    })
            })
            .child(app.when(framed, |el| el.shadow(vec![gpui::BoxShadow::new(px(0.), px(0.), gpui::hsla(0., 0., 0., 0.35)).blur_radius(px(8.))])))
    }
}

/// The app can't start, or go on, and says why: on Windows nobody sees what is only printed.
pub fn give_up(why: &str) -> ! {
    eprintln!("{why}");
    #[cfg(windows)]
    if std::env::var_os("CI").is_none() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONERROR, MB_OK, MessageBoxW};
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        // SAFETY: both texts end with a zero, and are there until it returns.
        unsafe { MessageBoxW(std::ptr::null_mut(), wide(why).as_ptr(), wide("Readest Native").as_ptr(), MB_OK | MB_ICONERROR) };
    }
    std::process::exit(1)
}

/// Opens the library that is in a folder, and these books, with what draws on this system.
pub fn run(#[cfg(not(target_os = "ios"))] app: gpui::Application, dir: Option<PathBuf>, files: Vec<PathBuf>) {
    #[cfg(target_os = "android")]
    let _ = gpui_mobile::android::window::ON_FIRST_PRESENT.set(|| { device::ask("presented", ""); });
    // Where desktops say which language the reader's is.
    // SAFETY: nothing of ours runs yet that could read it meanwhile.
    #[cfg(target_os = "android")]
    unsafe { std::env::set_var("LANG", device::ask("locale", "")) };
    // SAFETY: as above.
    #[cfg(any(windows, target_os = "macos"))]
    unsafe { std::env::set_var("LANG", sys_locale::get_locale().unwrap_or_default()) };
    times::asked();
    // A library that can't be read is left as it is, and this says why.
    let give_up = |e: String| -> ! { crate::give_up(&e) };
    #[cfg(windows)]
    {
        let usual = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |p| {
            usual(p);
            if std::thread::current().name() == Some("main") {
                crate::give_up(&format!("Readest Native has to close: {p}"));
            }
        }));
    }
    let dir = dir.unwrap_or_else(|| give_up("This system names no folder for app data".into()));
    readest_core::flow::begin(&dir);
    // A single UIKit scene owns the library. No desktop instance listener.
    #[cfg(target_os = "ios")]
    let first = None;
    #[cfg(not(target_os = "ios"))]
    let first = match windows::First::or_tell(&dir, &files).unwrap_or_else(|e| give_up(e)) {
        None => return,
        some => some,
    };
    let library = readest_core::keep::place(&dir).and_then(Library::open);
    let own = library.as_ref().map(Library::font_paths).unwrap_or_default();
    std::thread::spawn(move || {
        readest_core::fonts::warm();
        // One that went missing is only missing.
        own.iter().for_each(|f| drop(readest_core::fonts::add(f)));
    });
    #[cfg(not(target_os = "ios"))]
    let app = app.with_assets(assets::Assets);
    // The Finder tells of the files it wants opened in a way of its own, also of those the app was started for.
    #[cfg(target_os = "macos")]
    let mut asked = {
        let (sender, asked) = futures::channel::mpsc::unbounded();
        app.on_open_urls(move |urls| {
            let files: Vec<PathBuf> = urls.iter().filter_map(|u| url::Url::parse(u).ok()?.to_file_path().ok()).collect();
            let _ = sender.unbounded_send(files);
        });
        asked
    };
    let launch = move |cx: &mut App| {
        let library = library.unwrap_or_else(|e| give_up(e));
        assets::add_fonts(cx);
        // As the pages are.
        cx.set_text_rendering_mode(gpui::TextRenderingMode::Grayscale);
        windows::begin(library, dir, files, first, cx).unwrap_or_else(|e| give_up(e));
        #[cfg(target_os = "macos")]
        {
            use futures::StreamExt;
            gpui::actions!(readest, [Quit]);
            cx.on_action(|_: &Quit, cx| cx.quit());
            cx.bind_keys([gpui::KeyBinding::new("cmd-q", Quit, None)]);
            cx.set_menus([gpui::Menu::new("Readest").items([gpui::MenuItem::action("Quit Readest", Quit)])]);
            cx.spawn(async move |cx| {
                while let Some(files) = asked.next().await {
                    cx.update(|cx| windows::open_shelf(files, cx));
                }
            })
            .detach();
        }
    };
    #[cfg(not(target_os = "ios"))]
    app.run(launch);
    #[cfg(target_os = "ios")]
    {
        use gpui_mobile::ios::ffi;
        ffi::set_app_callback_with_assets(assets::Assets, Box::new(launch));
        ffi::run_app();
    }
}

/// What a theme mode is called, and its picture.
pub fn mode_says(mode: &str) -> (&'static str, &'static str) {
    match mode {
        "light" => ("Light Mode", "PiSun"),
        "dark" => ("Dark Mode", "PiMoon"),
        "ambient" if device::senses_light() => ("Ambient Mode", "MdOutlineSensors"),
        _ => ("Auto Mode", "TbSunMoon"),
    }
}
