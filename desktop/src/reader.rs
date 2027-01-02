//! An open book: its page, Readest's bars over it, and what keys, clicks and menus do in it.

use crate::{
    mods::hides,
    glass::{Glassy, Kind, glass},
    turn::Turning,
    aloud::Listening,
    motion::{self, Fade, NOTCH, Roll, TAILWIND},
    Menu, Readest,
    dialogs::Dialog,
    drags_window,
    field::{Field, Typed},
    settings::quick,
    sidebar::{Side, Tab},
    status,
    theme::{self, Theme, bytes},
    ui::{self, Fades, Raised, icon, item, rule},
};
use futures::{StreamExt, channel::mpsc as news};
use gpui::{
    Anchor, AnyElement, Bounds, ClipboardItem, Context, CursorStyle, Div, Entity, Focusable, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage, ScrollDelta, ScrollEvent, ScrollSource, SharedString, Stateful, Task,
    TouchPhase, Window, canvas, div, fill, point, prelude::*, px, size,
};
use readest_core::{
    epub::TocItem,
    library::{Book, Note, Settings, lock},
    pdf::By,
    reader::{self, Ask, Look, Page, Popup, Selection, Shown, Tell, Under},
    section::{Image, each},
    style::{Geometry, PageStyle},
    sync::Do,
};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

mod scrub;

pub const HEADER: f32 = 44.;
pub const FOOTER: f32 = 52.;
/// Auto Scroll's paces, in percent.
const SLOWEST: f32 = 25.;
const FASTEST: f32 = 500.;
const PACE: f32 = 5.;

pub type Shot = Page<Arc<RenderImage>>;

/// An icon bounces in with an expanding ring, or drops away.
pub(crate) fn pops_in(pops: motion::Spring, marked: bool, name: &'static str, ink: gpui::Hsla, tint: gpui::Hsla) -> Vec<AnyElement> {
    let middle = || div().absolute().inset_0().flex().items_center().justify_center();
    let fill = ui::on_its_way(middle().child(ui::icon(name, ui::big(18.), ink)), move |b| Rc::new(move || {
        let (at, _, moves) = pops.now();
        let around = b.center();
        (match marked {
            true => gpui::Motion { scale: at.max(0.), around, opacity: (3. * at).clamp(0., 1.), ..Default::default() },
            false => gpui::Motion { scale: 1. - 0.3 * at, around, by: gpui::point(px(0.), px(9. * at)), opacity: (1. - at).clamp(0., 1.), ..Default::default() },
        }, moves)
    }));
    let ring = marked.then(|| ui::on_its_way(middle().child(div().size_8().rounded_full().border_2().border_color(tint)), move |b| Rc::new(move || {
        let (at, _, moves) = pops.now();
        (gpui::Motion { scale: 0.4 + 0.8 * at.clamp(0., 1.), around: b.center(), opacity: (0.8 * (1. - at)).clamp(0., 1.), ..Default::default() }, moves)
    })));
    ring.map(IntoElement::into_any_element).into_iter().chain([fill.into_any_element()]).collect()
}

/// What `Back` and `Forward` lead to: contents entries.
struct Way {
    from: Option<usize>,
    to: Option<usize>,
    forward: bool,
    /// How wide its words are, which changes with them.
    wide: Rc<Cell<Option<motion::Spring>>>,
    _until: Task<()>,
}

impl Way {
    fn measure(wide: &Cell<Option<motion::Spring>>, to: f32) -> bool {
        let mut w = wide.get().unwrap_or(motion::Spring::at(to));
        if (w.to - to).abs() > 0.5 {
            w.aim(to, motion::MENU, 1.);
        }
        // Store the new target even when another frame is already needed.
        wide.replace(Some(w)).is_none() || w.now().2
    }
}

#[test]
fn jump_pill_keeps_the_new_width_while_the_label_is_moving() {
    let wide = Cell::new(None);
    assert!(Way::measure(&wide, 84.));
    assert!(!Way::measure(&wide, 84.));
    for width in [420., 190., 84.] {
        assert!(Way::measure(&wide, width));
        assert_eq!(wide.get().unwrap().to, width);
    }
}

/// Auto Scroll, as it goes.
pub struct Auto {
    last: Instant,
    pub rests: bool,
    /// Its bar is there until then, and as long as the pointer is over it.
    until: Instant,
    over: bool,
    bar: Fade,
}

#[derive(Clone, Copy)]
enum Did {
    Bars,
    Turn(isize),
}

/// For so long the window waits for a page of its new size.
const IN_TIME: Duration = Duration::from_millis(30);

pub struct Reader {
    pub book: Book,
    pub read_at: u64,
    pub reflow_panel: Option<crate::reflow::Panel>,
    /// The book is open twice, and this is the second: its place isn't kept.
    pub aside: bool,
    pub path: PathBuf,
    pub asks: mpsc::Sender<Ask>,
    pub contents: Arc<Vec<TocItem>>,
    pub numbers: Arc<Vec<u64>>,
    /// Where chapters start, 0 to 1 through the book.
    pub ticks: Arc<Vec<f64>>,
    /// A PDF: pages of a fixed size.
    pub fixed: bool,
    pub sheets: Option<reader::Sheets>,
    /// It says where the pages of the printed book are.
    pub printed: bool,
    pub languages: Vec<String>,
    /// It has a recording of its own.
    pub narrated: bool,
    pub notes: Arc<Vec<Note>>,
    /// The CFI of where the reader is.
    pub place: String,
    pub page: Option<Arc<Shot>>,
    /// Its first one is still on the way to the GPU.
    pub fresh: Rc<Cell<bool>>,
    /// The news of the book, and a sign for each page of it.
    told: Rc<RefCell<news::UnboundedReceiver<Tell<Arc<RenderImage>>>>>,
    came: mpsc::Receiver<()>,
    /// With Animations Redux: the page goes over into the next one, which has other colors or is beside the sidebar; and
    /// how far it is.
    goes_over: bool,
    /// The bars come or go in a moment, unless the click has a second.
    waits: Option<Task<()>>,
    /// The page numbers in the contents are more than a guess, and are seen.
    pub counted: Fade,
    pub selection_blue: Fade,
    /// Whether the tools for what is selected are over it.
    pub popup_up: Cell<Option<bool>>,
    pub restyled: Option<crate::page::Restyled>,
    /// The size of the window it was laid out for.
    room: gpui::Size<Pixels>,
    /// When a page for the window's size was asked for, and whether the last one was there in time.
    resized: Instant,
    prompt: bool,
    pub style: PageStyle,
    /// What the pointer is on.
    under: Under,
    /// While it is there, what a link led to is marked.
    pub reached: Option<Task<()>>,
    /// Where the page is in the window.
    pub area: Rc<Cell<Bounds<Pixels>>>,
    pub selection: Option<Selection>,
    /// The highlight whose popup is open.
    pub chosen: Option<String>,
    /// Its note being read, or one being written.
    pub reading: bool,
    /// The next highlight made opens no popup.
    pub silent: bool,
    pub writing: Option<Entity<Field>>,
    /// What is selected is looked up, or translated.
    pub over: Option<crate::lookup::Over>,
    /// Where a press began, and whether it became a drag.
    pub press: Option<((f32, f32), bool)>,
    pressed: Option<Instant>,
    /// Where a hand that drags the page last was.
    hand: Option<(f32, f32)>,
    wheel: (f32, Option<Instant>),
    font_wheel: f32,
    /// The visible font size and last wheel step, while the text still has its old line breaks.
    pub font_zoom: Option<(motion::Spring, Instant)>,
    preparing_page: Option<Instant>,
    /// How far the wheel is still to move the strip, and when it last did: it glides, as in a browser.
    pub glide: Roll,
    /// The same from side to side.
    pub across: Roll,
    /// Pointer offset within the grip and the latest requested grip position.
    pub grip: Option<(f32, f32)>,
    /// The bars, as they fade in and out.
    shown: Fade,
    /// The bars show while the pointer is where they are, or after a click in the middle.
    near: bool,
    pub bars: bool,
    pub title_above: bool,
    /// Measured each frame between the actual groups of toolbar buttons.
    title_slot: Rc<Cell<Bounds<Pixels>>>,
    hint: Option<(SharedString, Task<()>)>,
    /// Why the last paragraphs couldn't be translated: that is said once.
    pub untranslated: Option<String>,
    /// What the last click did, which a second one right after takes back.
    did: Option<Did>,
    /// Until the pointer goes away, for lying still.
    idle: Option<Task<()>>,
    /// The strip moves by itself: how much is left over from the last step, and since when; and whether it rests.
    pub auto: Option<Auto>,
    /// Turns the clock.
    _clock: Task<()>,
    /// The way back from a jump, and then on again, offered for a while.
    way: Option<Way>,
    /// The bookmark in the header, since it was pressed.
    pops: Option<motion::Spring>,
    /// One page gives way to another.
    pub turning: Option<Turning>,
    /// A finger slides over the page; and pulled it down for a bookmark.
    pub swipe: Option<crate::turn::Swipe>,
    pub pan: Option<crate::turn::Pan>,
    /// The table that the finger, or what it threw, scrolls: its section, and which it is there.
    pub slides_on: Option<(usize, usize)>,
    pub pulled: Option<crate::page::Pulled>,
    /// The screen's light, which a finger can set along the page's edge.
    pub light: crate::device::Light,
    /// An end of what is selected, or of a highlight, is pulled along; maybe over a corner of the page. And whether a finger selected.
    pub stretch: Option<crate::handles::Stretch>,
    pub pinch: Option<crate::zoom::Pinch>,
    /// How far a finger slid to the right, over what is seen by itself.
    pub slides: f32,
    pub corner: Option<crate::handles::Corner>,
    pub touched: bool,
    pub slide: Option<f32>,
    scrub: scrub::Scrub,
    pub number: Option<Entity<Field>>,
    pub side: Side,
    /// While the reader draws.
    pub listening: Listening,
    pub drawing: Option<crate::drawing::Drawing>,
    /// A note from the margin, opened.
    pub unfolded: Option<Box<readest_core::reader::Unfolded<Arc<RenderImage>>>>,
    pub negatives: crate::page::Negatives,
    pub strips: crate::upright::Strips,
    pub vim: Option<crate::vim::Vim>,
    pub ruler: crate::ruler::Ruler,
    pub links: crate::integrations::Links,
    pub notebook: crate::notebook::Notebook,
    pub xray: crate::xray::Seen,
    pub chats: crate::chat::Chats,
    /// The next book of the series, offered on the last page.
    pub next: Option<crate::next::Next>,
    pub cover_goes: Option<Task<()>>,
    /// Pages turned since an e-ink screen was drawn anew.
    inked: u32,
    refreshes: Option<Task<()>>,
    /// A paragraph or a word is seen by itself.
    pub solo: Option<crate::solo::Solo>,
    /// A picture or a table is seen by itself; and the file of the picture a menu is about.
    pub viewer: Option<crate::viewer::Viewer>,
    pub file: Option<crate::viewer::File>,
    /// What is replaced in the book, in every book or in this.
    pub rules: Vec<readest_core::proofread::Rule>,
    _news: Task<()>,
}

// Reuse the controls clock in both directions. The reading title has the
// first half of the interval to clear the toolbar, including on reversal.
fn header_phases(shown: f32) -> (f32, f32) {
    ((2. * shown).clamp(0., 1.), (2. * shown - 1.).clamp(0., 1.))
}

/// Interpolate the label box, keeping its left edge fixed beside a camera
/// until even the top of the lettering can pass underneath it.
fn toolbar_label(from: (f32, f32, f32), to: (f32, f32, f32), below: Option<f32>, moved: f32) -> (f32, f32, f32) {
    let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
    // Clear the cutout early, leaving most of the motion for the longer
    // horizontal trip. Ease both ends so the change of direction is smooth.
    let (down, across) = if let Some(edge) = below {
        let down = 1. - (1. - moved).powi(3);
        let remaining = ((to.1 - edge) / (to.1 - from.1).max(1.)).clamp(0., 1.).cbrt();
        let t = (1. - (1. - moved) / remaining.max(0.001)).max(0.);
        (down, t * t * (3. - 2. * t))
    } else { (moved, moved) };
    (mix(from.0, to.0, across), mix(from.1, to.1, down), mix(from.2, to.2, across))
}

#[test]
fn chapter_label_retraces_its_path_and_fits_the_toolbar() {
    let from = (12., 20., 132.);
    for to in [(64., 62., 80.), (90., 66., 132.), (96., 62., 0.)] {
        let pose = |shown| toolbar_label(from, to, Some(49.), header_phases(shown).0);
        assert_eq!(pose(0.), from);
        for step in (0..=100).chain((0..100).rev()) {
            let shown = step as f32 / 100.;
            let (x, y, w) = pose(shown);
            if y <= 49. { assert_eq!((x, w), (from.0, from.2)); }
            if header_phases(shown).1 > 0. { assert_eq!((x, y, w), to); }
        }
    }
}

/// Distance from a page edge and opacity for its reading label.
/// Keep the original position if the margin is already large enough.
fn label_position(shown: f32, moves: bool, edge: f32, height: f32, size: f32, clear: f32) -> (f32, f32) {
    if !moves {
        return (edge, (1. - 2. * shown).max(0.));
    }
    let target = clear + 4. + size * 0.75 - height / 2.;
    (edge + (target - edge).max(0.) * shown, 1.)
}

#[test]
fn labels_clear_controls_without_moving_a_roomy_margin() {
    let pose = |shown, moves| label_position(shown, moves, 0., 20., 12., 70.);
    assert_eq!(pose(0., true), (0., 1.));
    assert_eq!(pose(0.5, false), (0., 0.));
    assert_eq!(pose(1., false), (0., 0.));
    assert_eq!(pose(1., true), (73., 1.));
    assert_eq!(pose(0.5, true), (36.5, 1.));
    assert_eq!(label_position(1., true, 0., 200., 12., 70.), (0., 1.));
    assert_eq!(label_position(1., true, -12., 20., 12., 294.), (297., 1.));
}

#[test]
fn reading_title_clears_the_toolbar_on_each_frame_in_both_directions() {
    for step in (0..=100).chain((0..100).rev()).chain(0..=31).chain((0..31).rev()) {
        let shown = step as f32 / 100.;
        let (moved, toolbar) = header_phases(shown);
        let (top, _) = label_position(moved, true, 0., 20., 12., 88.);
        let (_, alpha) = label_position(shown, false, 0., 20., 12., 88.);
        assert_eq!(1. - moved, alpha);
        if toolbar > 0. {
            assert_eq!(alpha, 0.);
            assert!(top >= 88.);
        }
    }
}

/// What is over and under the page.
pub struct Said {
    pub title: Option<String>,
    pub left: Option<String>,
    pub clock: Option<String>,
    pub battery: Option<u32>,
    pub place: Option<String>,
}

/// A page's pixels as GPUI wants them: BGRA, not premultiplied.
pub fn picture(image: Image) -> Arc<RenderImage> {
    let mut pixels = image.pixels;
    each(&mut pixels, |[r, g, b, a]| match a {
        0 | 255 => [b, g, r, a],
        _ => {
            let [r, g, b] = [r, g, b].map(|c| (u32::from(c) * 255 / u32::from(a)).min(255) as u8);
            [b, g, r, a]
        }
    });
    let buffer = image::RgbaImage::from_raw(image.width, image.height, pixels).expect("a page's pixels");
    Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buffer)]))
}

impl Reader {
    pub fn open(app: &Readest, book: Book, open: readest_core::library::Open, resume: Option<reader::Resume>, window: &mut Window, cx: &mut Context<Readest>) -> Result<Self, String> {
        let (path, rules, stats) = {
            let library = lock(&app.library);
            (library.book_path(&book), library.rules(&book.hash), library.stats.clone())
        };
        let (place, read_at) = {
            let config = open.config();
            (config.location.clone().unwrap_or_default(), config.reading_time())
        };
        let mut style = app.page_style(window);
        style.settings.proofread_rules = rules.clone();
        let (sender, told) = news::unbounded();
        let told = Rc::new(RefCell::new(told));
        let (comes, came) = mpsc::sync_channel(1);
        // What was read is written down on the book's own thread, which goes on for a moment after its window is gone.
        let library = app.library.clone();
        let (hash, sync, uploads) = (book.hash.clone(), app.sync.asks(), window.picture_uploads());
        let told_of = move |t: Tell<Arc<RenderImage>>| match t {
            Tell::Read(reads) => {
                let (title, author) = lock(&library).book(&hash).map(|b| (b.title.clone(), b.author.clone())).unwrap_or_default();
                if let Err(e) = lock(&stats).record(&hash, &title, &author, reads) {
                    eprintln!("{e}");
                }
                let _ = sync.send(Do::Changed);
            }
            t => {
                let page = matches!(t, Tell::Page(_));
                if let (Tell::Page(p) | Tell::Peek(_, Some(p)), Some(uploads)) = (&t, &uploads) {
                    p.tiles.iter().for_each(|tile| readest_core::timed!(uploads.send(&tile.image, crate::page::seen(p, tile)), "uploads a tile"));
                }
                if let Err(unread) = sender.unbounded_send(t) && let (Tell::Page(p) | Tell::Peek(_, Some(p)), Some(uploads)) = (unread.into_inner(), &uploads) {
                    p.tiles.iter().for_each(|tile| uploads.take_back(&tile.image));
                }
                if page {
                    let _ = comes.try_send(());
                }
            }
        };
        // A page is on the GPU before it is asked for, by the threads that paint: the book's own has to answer for each frame
        // while it is scrolled. Of one that is much larger than the window only what is seen goes there, by `told_of`.
        let (ahead, most) = (window.picture_uploads(), 2. * style.height.max(style.width) * style.scale);
        let made = move |image: Image| {
            let made = picture(image);
            let high = i32::from(made.size(0).height) as f32;
            if let Some(uploads) = ahead.as_ref().filter(|_| high <= most) {
                readest_core::timed!(uploads.send(&made, 0. ..high), "uploads a page ahead");
            }
            made
        };
        let asks = reader::open_at(path.clone(), open, style.clone(), resume, made, told_of);
        let (usual, stats, hash) = (asks.clone(), lock(&app.library).stats.clone(), book.hash.clone());
        cx.background_spawn(async move {
            let seconds = lock(&stats).usual_page(&hash);
            let _ = usual.send(Ask::Usual(seconds));
        })
        .detach();
        let aside = app.parallel.aside.is_some();
        match app.parallel.aside.clone() {
            Some(place) => drop(asks.send(Ask::Aside(Some(place).filter(|p| !p.is_empty())))),
            None => app.sync.ask(match resume {
                Some(_) => Do::Resumed(book.hash.clone(), asks.clone(), read_at),
                None => Do::Opened(book.hash.clone(), asks.clone()),
            }),
        }
        let (teller, all) = (book.hash.clone(), told.clone());
        let news = cx.spawn_in(window, async move |this, cx| {
            while let Some(tell) = futures::future::poll_fn(|cx| all.borrow_mut().poll_next_unpin(cx)).await {
                if this.update_in(cx, |this, window, cx| this.told_by(&teller, tell, window, cx)).is_err() {
                    break;
                }
            }
        });
        let clock = cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_secs(10)).await;
            let told = this.update(cx, |this, cx| {
                if this.settings.show_footer && (this.settings.show_current_time || this.settings.show_current_battery_status) {
                    cx.notify();
                }
            });
            if told.is_err() {
                break;
            }
        });
        Ok(Self {
            book, read_at, reflow_panel: None, aside, path, asks, contents: Arc::default(), numbers: Arc::default(), ticks: Arc::default(), fixed: false, sheets: None, printed: false, languages: Vec::new(), narrated: false, notes: Arc::default(), place, page: None, fresh: Rc::new(Cell::new(true)), told, came, goes_over: false, waits: None, counted: Fade::eased(200., false), selection_blue: Fade::new(180.), popup_up: Cell::default(), restyled: None, room: Default::default(), resized: Instant::now(), prompt: true, style, under: Under::Nothing, reached: None,
            area: Rc::default(), selection: None, chosen: None, reading: false, silent: false, writing: None, over: None, press: None, pressed: None, hand: None, wheel: (0., None), font_wheel: 0., font_zoom: None, preparing_page: None, glide: Roll::default(), across: Roll::default(), grip: None, shown: Fade::new(300.), title_above: false, title_slot: Rc::default(), near: false,
            bars: false, hint: None, untranslated: None, did: None, idle: None, auto: None, _clock: clock, way: None, pops: None, turning: None, swipe: None, pan: None, slides_on: None, pulled: None, light: Default::default(), stretch: None, pinch: None, slides: 0., corner: None, touched: false, slide: None, scrub: Default::default(), number: None, side: Side::new(window, cx), listening: Listening::new(), drawing: None, unfolded: None, negatives: Default::default(), strips: Default::default(), vim: None, ruler: Default::default(), links: Default::default(), notebook: Default::default(), xray: Default::default(), chats: Default::default(), next: None, cover_goes: None, inked: 0, refreshes: None, solo: None, viewer: None, file: None, rules, _news: news,
        })
    }

    /// Lets go of the book's thread, which then saves and ends, and hears no more of it.
    pub fn end(&mut self) {
        self.asks = mpsc::channel().0;
        self._news = Task::ready(());
    }

    /// A link to what is selected or marked, for the app, or to Readest's site.
    pub fn link(&self, web: bool) -> Option<String> {
        use readest_core::{library::Note, readwise};
        let known = self.shown().and_then(|h| self.notes.iter().find(|n| n.id == h.id)).cloned();
        let selected = || self.selection.as_ref().map(|s| self.notes.iter().find(|n| !n.cfi.is_empty() && n.cfi == s.cfi).cloned().unwrap_or_else(|| Note::new("annotation", s.cfi.clone(), s.text.clone())));
        let note = known.or_else(selected)?;
        Some(if web { readwise::link(&self.book.hash, &note) } else { readwise::app_link(&self.book.hash, &note) })
    }

    /// Text is being selected.
    pub fn selects(&self) -> bool {
        self.press.is_some_and(|p| p.1) || self.stretch.is_some()
    }

    /// Whether there is more of the page than the window shows, for a hand to drag into view.
    fn roams(&self) -> bool {
        let Some(page) = self.page.as_ref().filter(|_| self.note().is_none()) else { return false };
        page.strip.is_some() || page.beyond.0 > 1. || page.beyond.1 > 1.
    }

    /// The page is taken hold of from the moment it is pressed where there is no text.
    fn grips(&self) -> bool {
        self.hand.is_some() || self.press.is_some() && (self.fixed || crate::mods::mods().pan_text) && self.selection.is_none() && self.under == Under::Nothing && self.roams()
    }

    /// The hand goes from one point to another.
    fn drag(&self, from: (f32, f32), to: (f32, f32)) {
        // Unlike a wheel it doesn't move a strip that goes sideways by going up or down.
        let down = self.page.as_ref().is_none_or(|p| !p.sideways || p.beyond.1 > 1.);
        self.ask(Ask::Scroll(from.0 - to.0, if down { from.1 - to.1 } else { 0. }));
    }

    /// How far down the page a point is where its lines go across.
    pub fn down(&self, at: (f32, f32)) -> f32 {
        if self.vertical() { self.style.width - at.0 } else { at.1 }
    }

    /// The next page is to the left.
    pub fn rtl(&self) -> bool {
        self.page.as_ref().is_some_and(|p| p.rtl)
    }

    /// The bars show, or are about to.
    pub fn near(&self) -> bool {
        self.near || self.bars
    }

    /// Keep system icons out of the title's space until it has faded.
    pub fn using_camera_space(&self) -> bool {
        self.title_above && header_phases(self.shown.show_now()).0 < 1.
    }

    pub fn hide_bars(&mut self) {
        (self.near, self.bars) = (false, false);
    }

    pub fn ask(&self, ask: Ask) {
        // As in Readest: a page that turns is waited for.
        if self.turning.is_some() && matches!(ask, Ask::Turn(_) | Ask::Pages(_)) {
            return;
        }
        let _ = self.asks.send(ask); // a book that failed to open has said so
    }

    /// The highlight whose popup is open, if it is on this page.
    pub fn shown(&self) -> Option<&Shown> {
        let id = self.chosen.as_ref()?;
        let on_page = &self.page.as_ref()?.highlights;
        self.note().map_or(on_page, |n| &n.highlights).iter().find(|h| h.id == *id)
    }

    /// The note over the page.
    pub fn note(&self) -> Option<&Popup<Arc<RenderImage>>> {
        self.page.as_ref()?.note.as_ref()
    }

    /// Closes what is open over the page.
    pub fn close_popups(&mut self) {
        // The word that was looked up at once is there for the other tools.
        if matches!(self.over.take(), Some(crate::lookup::Over::Words(l)) if l.hands_back) {
            return;
        }
        (self.chosen, self.reading, self.writing) = (None, false, None);
        if self.selection.take().is_some() {
            self.ask(Ask::Deselect);
        }
    }

    pub fn at(&self, p: Point<Pixels>) -> (f32, f32) {
        let o = self.area.get().origin;
        (f32::from(p.x - o.x), f32::from(p.y - o.y))
    }

    /// Where the text is from: author, title and year, the chapters down to it, and the printed page.
    fn citation(&self) -> String {
        let metadata = |key: &str| self.book.metadata.as_ref().and_then(|m| m.get(key)).and_then(|v| v.as_str()).map(str::to_owned);
        // Only a plausible year: calibre writes 0101 for a book with no date.
        let year = metadata("published").and_then(|p| p.split(|c: char| !c.is_ascii_digit()).find(|y| y.len() == 4 && ["1", "2"].iter().any(|c| y.starts_with(c))).map(str::to_owned));
        let source = year.map_or_else(|| self.book.title.clone(), |y| format!("{} ({y})", self.book.title));
        let page = self.page.as_ref();
        let (mut path, mut depth) = (Vec::new(), usize::MAX);
        for item in page.and_then(|p| p.contents).into_iter().flat_map(|i| self.contents[..=i].iter().rev()) {
            if item.depth < depth {
                (depth, path) = (item.depth, [vec![item.label.trim().to_owned()], path].concat());
            }
        }
        path.retain(|l| !l.is_empty());
        let number = page.and_then(|p| if self.fixed { Some(p.number.to_string()) } else { p.printed.as_ref().filter(|_| self.printed).map(|p| p.0.clone()) });
        let parts = [self.book.author.clone(), source, path.join(" \u{203a} "), number.map(|n| format!("p. {n}")).unwrap_or_default()];
        format!("\u{2014} {}", parts.into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(", "))
    }

    pub fn chapter(&self, i: Option<usize>) -> String {
        i.and_then(|i| self.contents.get(i)).map(|c| c.label.clone()).unwrap_or_default()
    }
}

// A precision wheel can send fractions of a notch or several at once.
// Changing direction discards the old remainder, even at a size limit.
fn font_steps(remainder: &mut f32, delta: f32) -> i32 {
    if delta == 0. { return 0 }
    if remainder.signum() != delta.signum() { *remainder = 0.; }
    *remainder += delta;
    let steps = (*remainder / NOTCH).trunc();
    *remainder -= steps * NOTCH;
    steps as i32
}

#[test]
fn font_wheel_preserves_fast_steps_and_reverses_immediately() {
    let mut rest = 0.;
    let steps = [-1., -1., -2.5, 1., 0.6, 0., 0.5, -1.].map(|n| font_steps(&mut rest, n * NOTCH));
    assert_eq!(steps, [-1, -1, -2, 1, 0, 0, 1, -1]);
}

/// The pointer goes until it is moved, as it does for typing.
fn hide_pointer(window: &mut Window, cx: &mut gpui::App) {
    // ponytail: GPUI hides it only for a key with a letter; this one is no key's, and nothing hears it.
    let keystroke = gpui::Keystroke { modifiers: Default::default(), key: "pointer-idle".into(), key_char: Some(String::new()), ..Default::default() };
    // Once nothing is being changed: the app hears of it as of any key.
    window.defer(cx, move |window, cx| {
        window.dispatch_event(gpui::PlatformInput::KeyDown(KeyDownEvent { keystroke, is_held: false, prefer_character_input: false }), cx);
    });
}

impl Readest {
    /// How wide the sidebar is beside the page; one that isn't pinned is over it.
    pub fn beside(&self, window: &Window) -> f32 {
        let s = &self.settings;
        if s.is_side_bar_visible && s.is_side_bar_pinned && !self.slim { Self::panel_width(&s.side_bar_width, window) } else { 0. }
    }

    /// A panel at the side as wide as the reader made it, in percent of the window.
    pub fn panel_width(percent: &str, window: &Window) -> f32 {
        let room = f32::from(Self::room(window).width);
        (percent.trim_end_matches('%').parse().unwrap_or(15.) / 100. * room).min(0.45 * room).max(240.).round()
    }

    pub fn page_style(&self, window: &Window) -> PageStyle {
        let room = Self::room(window);
        let t = Theme::of(&self.settings, true, window);
        let mut settings = Settings { replicas: Default::default(), flashing: Default::default(), paragraph_font_scale: 1., synced_at: 0, last_synced_at_books: 0, screen_brightness: -1., ..self.settings.clone() };
        if let Some(r) = &self.reader {
            settings.proofread_rules = r.rules.clone();
        }
        settings.word_lens_hint_lang = self.hint_lang();
        let vertical = self.reader.as_ref().is_some_and(|r| r.vertical());
        // The book's thread is told the language itself, and only to translate what can be.
        let to = self.translates_to();
        settings.translation_enabled &= to.is_some();
        settings.translation_target_lang = to.unwrap_or_default();
        if self.own_translator(&settings.translation_provider).is_none() {
            settings.translation_provider = "deepl".into();
        }
        if self.in_corner() {
            // Nor is any text under the cover in the corner.
            settings.margin_bottom_px = settings.margin_bottom_px.max(crate::player::KEEPS_CLEAR);
            // Those of a vertical page's top and bottom count one and a half times.
            settings.compact_margin_bottom_px = settings.compact_margin_bottom_px.max(if vertical { crate::player::KEEPS_CLEAR / 1.5 } else { 0. });
        } else if settings.tts_player_style == "minimal" && self.listens().is_some() && !self.has_cover() {
            // That card stays, so the text keeps clear of it.
            settings.margin_bottom_px = if settings.show_footer { settings.margin_bottom_px.max(16.) } else { 16. } + 56.;
            settings.compact_margin_bottom_px += if vertical { 56. } else { 0. };
        }
        // The interface may be larger or smaller; the text of a book stays as the reader set it.
        let larger = crate::mods::mods().interface_size;
        for size in [&mut settings.default_font_size, &mut settings.minimum_font_size, &mut settings.max_inline_size, &mut settings.max_block_size, &mut settings.word_spacing, &mut settings.letter_spacing] {
            *size /= larger;
        }
        let high = self.parallel.cell.map_or(room.height, |c| c.at.size.height);
        PageStyle {
            width: (self.page_room(window) - if self.has_bar() == Some(false) { crate::bar::WIDE } else { 0. }).max(120.),
            height: (f32::from(high) - if self.has_bar() == Some(true) { crate::bar::WIDE } else { 0. }).max(120.),
            scale: window.scale_factor(),
            paper: bytes(t.paper),
            ink: bytes(t.ink),
            link: bytes(t.link),
            dark: t.dark,
            // What is of the library is not the page's to be laid out anew for.
            settings,
            // The book itself says so, or its Writing Mode.
            vertical: false,
            beside: false,
        }
    }

    /// Words that show for a moment at the page's top.
    pub fn hint(&mut self, says: impl Into<SharedString>, cx: &mut Context<Self>) {
        let gone = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(2)).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(r) = &mut this.reader {
                    r.hint = None;
                }
                cx.notify();
            });
        });
        if let Some(r) = &mut self.reader {
            r.hint = Some((says.into(), gone));
        }
        cx.notify();
    }

    fn told_by(&mut self, hash: &str, tell: Tell<Arc<RenderImage>>, window: &mut Window, cx: &mut Context<Self>) {
        if let Tell::SleepEnded(start, end) = tell {
            self.sleep_ended = Some((hash.to_owned(), start, end));
            return cx.notify();
        }
        if self.playing.as_ref().is_none_or(|r| r.book.hash != hash) {
            return self.told(tell, window, cx);
        }
        self.as_playing(|this| this.told(tell, window, cx));
        // It was read to its end, or something else ended that.
        if self.playing.as_ref().is_some_and(|r| r.listening.heard.is_none()) {
            self.stop_playing();
        }
    }

    /// Has the window show its new size with the page that fits it, as browsers do, not with the last one: at the
    /// edge that is pulled that would lag behind. A book that takes longer than a few frames is not waited for.
    fn wait_for_page(&mut self, slides: bool, window: &mut Window, cx: &mut Context<Self>) {
        // What is pulled goes along with the mouse first of all, and what moves begins at once: until there is another, the page
        // stays in the middle as it is.
        let in_time = if self.pull.is_some() || slides { Duration::ZERO } else { IN_TIME };
        let Some(r) = &mut self.reader else { return };
        r.resized = Instant::now();
        if !r.prompt {
            return;
        }
        let (told, hash, size) = (r.told.clone(), r.book.hash.clone(), (r.style.width, r.style.height));
        loop {
            while let Ok(tell) = { let next = told.borrow_mut().try_recv(); next } {
                self.told_by(&hash, tell, window, cx);
            }
            let Some(r) = self.reader.as_mut().filter(|r| r.page.as_ref().is_some_and(|p| p.size != size)) else { return };
            let left = in_time.saturating_sub(r.resized.elapsed());
            if left.is_zero() || r.came.recv_timeout(left).is_err() {
                r.prompt = false;
                return;
            }
        }
    }

    fn told(&mut self, tell: Tell<Arc<RenderImage>>, window: &mut Window, cx: &mut Context<Self>) {
        let turns = self.turns_pages();
        if let Tell::Page(p) | Tell::Peek(_, Some(p)) = &tell {
            p.tiles.iter().for_each(|tile| window.picture_came(&tile.image));
        }
        let Some(r) = &mut self.reader else { return };
        match tell {
            Tell::Opened { contents, sheets, printed, languages, narrated, .. } => {
                r.narrated = narrated;
                r.side.sort(self.settings.sorted_t_o_c, &contents, &[]);
                (r.contents, r.fixed, r.sheets, r.printed, r.languages) = (Arc::new(contents), sheets.is_some(), sheets, printed, languages);
                if r.book.format == "PDF" && !r.fixed {
                    r.drawing = None;
                    r.unfolded = None;
                }
                if crate::mods::mods().no_empty_sidebar {
                    self.settings.is_side_bar_visible = self.side_rests();
                }
                self.start_xray(cx);
                self.save_cover(cx);
                if let Some(hash) = self.reader.as_ref().map(|r| r.book.hash.clone()) {
                    self.sync.ask(Do::BookData(hash));
                }
            }
            Tell::Thumb(page, picture) => {
                for gone in r.side.page_came(page, picture) {
                    cx.drop_image(gone, Some(window));
                }
            }
            Tell::Guesses(numbers) => r.numbers = Arc::new(numbers),
            Tell::Numbers { contents, ticks } => {
                r.counted.show(true);
                (r.numbers, r.ticks) = (Arc::new(contents), Arc::new(ticks));
                r.side.notes.stale();
                if self.settings.sorted_t_o_c {
                    let (all, numbers) = (r.contents.clone(), r.numbers.clone());
                    let (at, page) = r.page.as_ref().map_or((None, 1), |p| (p.contents, p.number));
                    r.side.turned(at, true, page, &all, &numbers);
                }
            }
            Tell::Picture(p) => self.view_picture(p, window, cx),
            Tell::Table(table) => self.view_table(table, cx),
            Tell::PictureFile { file, kind, at } => {
                let place = r.area.get().origin + gpui::point(px(at.0), px(at.1));
                r.file = Some((file, kind, place));
                self.menu = Some(Menu::OnPicture);
            }
            Tell::Full(x, y) => {
                let across = x / r.style.width;
                if r.style.settings.disable_click || (0.375..=0.625).contains(&across) {
                    r.ask(Ask::Look(Look::At(x, y)));
                } else {
                    self.clicked(x, cx);
                }
            }
            // It was written down already.
            Tell::Read(_) => {}
            Tell::Glide(by) => r.glide.turn(by),
            Tell::Sample { voice, text, lang } => self.play_sample(voice, text, lang, cx),
            Tell::Peek(by, page) => {
                if let Some(turn) = &mut r.turning {
                    turn.found(by, page.map(|p| Arc::from(*p)));
                }
            }
            Tell::Reflowing(busy) => r.preparing_page = busy.then(Instant::now),
            Tell::Page(page) => {
                crate::times::arrived();
                if r.page.as_ref().is_none_or(|p| p.zoom != page.zoom) && r.pinch.as_mut().is_some_and(|p| !p.goes_on(&page, r.fixed)) {
                    r.pinch = None;
                }
                let first = r.page.is_none();
                let every = if self.theme.eink { self.settings.eink_auto_refresh_interval } else { 0 };
                if every > 0 && page.turned != 0 {
                    r.inked += 1;
                    if r.inked >= every {
                        r.inked = 0;
                        // The page is to be on the screen by then.
                        r.refreshes = Some(cx.background_spawn(async move {
                            std::thread::sleep(Duration::from_millis(200));
                            crate::device::ask("eink", "refresh");
                        }));
                    }
                }
                // Most of what may change is not seen on the page: it has the same pictures then, and doesn't go to come again.
                let same = |from: &Shot| from.tiles.iter().any(|a| page.tiles.iter().any(|b| Arc::ptr_eq(&a.image, &b.image)));
                let restyle = std::mem::take(&mut r.goes_over);
                if let Some(from) = &r.page && motion::redux().is_some() {
                    let switching = from.viewport.reflow.is_some() != page.viewport.reflow.is_some()
                        || from.strip.is_some() != page.strip.is_some()
                        || page.linked && page.jumps > from.jumps;
                    let resizing = !r.fixed && from.font_size != page.font_size && from.size == page.size;
                    if switching || resizing {
                        // Wait for real ink, keeping the last page under the controls.
                        if !page.tiles.iter().any(|t| i32::from(t.image.size(0).width) > 1) { return }
                    }
                    if switching || resizing || restyle && !same(from) {
                        r.restyled = Some(crate::page::Restyled::new(from.clone(), &page, r.fixed, r.restyled.as_ref(), r.font_zoom.is_some()));
                    } else if page.turned != 0 {
                        r.restyled = None;
                    }
                }
                // One that a finger turned is on its way.
                if turns && page.turned != 0 && r.turning.is_none() && let Some(from) = r.page.clone() {
                    r.turning = Some(Turning::new(from, page.turned > 0));
                }
                let here = r.page.as_ref().map(|p| (p.contents, p.number));
                // A bookmark that was just set or taken away, and not one of another page.
                if motion::redux().is_some() && here == Some((page.contents, page.number)) && r.page.as_ref().is_some_and(|p| p.bookmarked != page.bookmarked) {
                    let mut pops = motion::Spring::at(0.);
                    pops.aim(1., motion::DIALOG, if page.bookmarked { 0.45 } else { 1. });
                    r.pops = Some(pops);
                }
                if here != Some((page.contents, page.number)) {
                    let (all, numbers) = (r.contents.clone(), r.numbers.clone());
                    r.side.turned(page.contents, here.is_none_or(|h| h.0 != page.contents), page.number, &all, &numbers);
                }
                if page.jumps > r.page.as_ref().map_or(0, |p| p.jumps) && let Some(from) = page.back {
                    let wide = r.way.take().map(|w| w.wide).unwrap_or_default();
                    r.way = Some(Way { from, to: page.contents, forward: false, wide, _until: Self::soon(cx) });
                }
                if !page.reached.is_empty() {
                    r.reached = Some(cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_secs(4)).await;
                        let _ = this.update(cx, |this, cx| {
                            if let Some(r) = &mut this.reader {
                                r.reached = None;
                            }
                            cx.notify();
                        });
                    }));
                }
                if let Some(d) = &mut r.drawing {
                    d.arrived(page.drawn);
                }
                r.unfolded = r.unfolded.take().filter(|_| page.number == r.page.as_ref().map_or(0, |p| p.number));
                let kept = |id: &gpui::ImageId| page.tiles.iter().chain(page.note.iter().flat_map(|n| &n.tiles)).any(|t| t.image.id == *id);
                r.negatives.borrow_mut().retain(|id, _| kept(id));
                let strip = r.style.settings.scrolled;
                r.listening.speaks(page.spoken.clone(), strip || here == Some((page.contents, page.number)), strip);
                r.listening.ahead = page.ahead.clone();
                // It moves with the page.
                if let (Some(s), Some((rects, lit, shapes))) = (&mut r.selection, page.selected.clone()) {
                    (s.rects, s.lit, s.shapes) = (rects, lit, shapes);
                }
                if page.size == (r.style.width, r.style.height) {
                    r.prompt = r.resized.elapsed() < IN_TIME;
                }
                r.read_at = page.read_at;
                r.page = Some(Arc::from(page));
                if r.chosen.is_some() && r.shown().is_none() {
                    (r.chosen, r.reading, r.writing) = (None, false, None);
                }
                if r.reflow_panel.is_some() && !r.fixed {
                    self.check_reflow_pages(cx);
                }
                self.ruler_on_page();
                if first {
                    self.pull_place(cx);
                }
            }
            Tell::Selection(selection) => {
                if selection.is_some() {
                    (r.chosen, r.reading, r.writing) = (None, false, None);
                }
                r.selection = selection;
            }
            Tell::LookUp => self.look_up_selection(None, window, cx),
            Tell::AtEnd => self.offer_next(window, cx),
            Tell::LookUpName => self.look_up_selection(Some(readest_core::dictionary::XRAY), window, cx),
            Tell::Spoken(rects, ahead) => {
                r.listening.speaks(rects, true, false);
                r.listening.ahead = ahead;
            }
            Tell::SleepEnded(..) => {} // Routed by book in told_by.
            Tell::Aloud(heard) => {
                let over = heard.is_none();
                r.listening.hears(heard);
                self.show_media(window, cx);
                self.fetch_chapters(cx);
                if over && matches!(self.dialog, Some(Dialog::Listen(_))) {
                    self.close_dialog(window, cx);
                }
            }
            Tell::Highlight(_) if std::mem::take(&mut r.silent) => {}
            Tell::Highlight(id) => (r.chosen, r.reading, r.writing) = (Some(id), false, None),
            Tell::Blank(x) => if !self.clicks_in_page(cx) { self.clicked(x, cx) },
            Tell::Ink(Some(note)) => r.unfolded = Some(note),
            Tell::Ink(None) => self.toggle_drawing(cx),
            Tell::Under(under) => r.under = under,
            Tell::Web(url) => self.dialog = Some(Dialog::Web(url)),
            Tell::Untranslated(texts) => self.translate_page(texts, cx),
            Tell::Notes(notes) => {
                let (hash, new) = (r.book.hash.clone(), *r.notes != notes);
                r.notes = Arc::new(notes);
                r.side.noted();
                self.notes_changed(cx);
                self.read_notebook(cx);
                // The book may be open twice.
                if new {
                    self.tell_others(cx, move |o, _| if let Some(r) = o.reader.as_ref().filter(|r| r.book.hash == hash) { r.ask(Ask::NotesChanged) });
                }
            }
            Tell::Went(section, part) => self.went(section, part, cx),
            Tell::Moved(at, of, place, last, read_at) => {
                r.read_at = read_at;
                r.place = place;
                if r.aside {
                    self.xray_moved(cx);
                    return cx.notify();
                }
                let hash = r.book.hash.clone();
                r.book.progress = Some((at, of));
                lock(&self.library).read(&hash, (at, of), last);
                self.shelf.stale = true;
                // Once the page was stayed on the shelf is put in order, unseen: so that needn't be done as the book closes.
                self.shelf.settles = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                    let _ = this.update(cx, |this, cx| if this.reader.is_some() && this.pass.is_none() {
                        this.shelf.arrange(&this.library, &this.settings, cx);
                        crate::covers::reads(cx);
                    });
                }));
                self.sync.ask(Do::Changed);
                self.place_moved();
                self.track_book(crate::trackers::What::Progress, cx);
                self.go_home(cx);
                self.xray_moved(cx);
                self.next_leaves();
            }
            Tell::Synced => self.hint("Reading Progress Synced", cx),
            tell @ (Tell::Alone { .. } | Tell::Flashes { .. } | Tell::Flashed(_)) => self.solo_told(tell, cx),
            tell @ (Tell::KoWhere(..) | Tell::KoRemote { .. }) => self.linked(tell, cx),
            Tell::Failed(e) => {
                // One that never showed a page didn't open: back to the shelf.
                if r.page.is_none() {
                    self.close_book();
                    self.focus.focus(window, cx);
                    // There is a shelf in this window, too, for what else to do.
                    if std::mem::take(&mut self.alone) {
                        self.shelf.changed(&self.library);
                    }
                }
                self.say(e, true, cx);
            }
        }
        cx.notify();
    }

    /// A click on the page itself: the sides turn it, the middle shows the bars.
    fn clicked(&mut self, x: f32, cx: &mut Context<Self>) {
        let s = self.settings.clone();
        let Some(r) = &mut self.reader else { return };
        let across = x / r.style.width;
        let bars = if s.disable_click || (0.375..=0.625).contains(&across) { Some(!r.bars) } else { r.bars.then_some(false) };
        if let Some(to) = bars {
            // On text it may be the first of two, which pick a word: as long as Readest waits for the second.
            if r.under == Under::Text && !s.disable_double_click || crate::mods::mods().tap_aloud {
                r.waits = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_millis(250)).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(r) = &mut this.reader {
                            r.bars = to;
                        }
                        cx.notify();
                    });
                }));
            } else {
                (r.bars, r.did) = (to, Some(Did::Bars));
            }
        } else {
            let by = if s.fullscreen_click_area || (across > 0.5) != (s.swap_click_area != r.rtl()) { 1 } else { -1 };
            r.did = Some(Did::Turn(by));
            self.turn(by);
        }
    }

    /// Keys that are nobody's shortcut.
    pub fn reader_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) || self.reader.as_ref().is_some_and(|r| r.drawing.is_some()) && self.drawing_key(event, cx) {
            return;
        }
        if event.keystroke.key == "escape" && !self.close_vim(window, cx) {
            self.reader_back(cx);
        }
    }

    /// Closes what is open over the page. False when nothing is.
    pub fn reader_back(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(r) = &mut self.reader else { return false };
        if r.reflow_panel.take().is_some() {
            return true;
        }
        if r.selection.is_some() || r.chosen.is_some() {
            r.close_popups();
        } else if r.auto.is_some() {
            r.auto = None;
        } else if r.note().is_some() {
            r.ask(Ask::CloseNote);
        } else if r.bars {
            r.bars = false;
        } else if self.reader.as_ref().is_some_and(|r| r.notebook.open) && (!self.settings.is_notebook_pinned || self.slim) {
            self.close_notebook(cx);
        } else if self.settings.is_side_bar_visible && (!self.settings.is_side_bar_pinned || self.slim) {
            self.set(|s| s.is_side_bar_visible = false);
        } else {
            return false;
        }
        true
    }

    /// Does what a key is for. False when there is nothing to do it to.
    pub fn reader_action(&mut self, id: &str, pressed: &str, held: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use readest_core::reader::Aloud;
        crate::times::asked();
        let Some(r) = &mut self.reader else { return false };
        let (some, any, heard) = (r.selection.is_some(), r.selection.is_some() || r.chosen.is_some(), r.listening.heard.is_some());
        // A page larger than the window is moved over first.
        let strip = r.style.settings.scrolled;
        let tall = !strip && r.page.as_ref().is_some_and(|p| p.beyond.1 > 1.);
        let (style, color) = (self.settings.highlight_style.clone(), self.settings.highlight_styles.get(&self.settings.highlight_style).cloned().unwrap_or_else(|| "yellow".into()));
        match id {
            "onSwitchSideBar" if self.parallel.cell.is_some() => self.next_side(cx),
            "onSwitchSideBar" => {
                r.side.next_tab(cx);
                self.set(|s| s.is_side_bar_visible = true);
            }
            "onReloadPage" => self.ask(Ask::Reload),
            "onToggleParagraphMode" => self.toggle_paragraph(cx),
            "onStartRSVP" => self.speed_read(cx),
            "onToggleNotebook" => self.toggle_notebook(cx),
            "onToggleSideBar" => self.set(|s| s.is_side_bar_visible = !s.is_side_bar_visible),
            "onOpenTableOfContents" => {
                let there = r.side.show_contents(cx);
                self.set(|s| s.is_side_bar_visible = !(there && s.is_side_bar_visible));
            }
            "onShowSearchBar" if !some => self.show_search(window, cx),
            "onToggleScrollMode" => self.set(|s| s.scrolled = !s.scrolled),
            "onToggleBookmark" => r.ask(Ask::Bookmark),
            "onToggleTTS" => self.speak(false, cx),
            "onTTSPlayPause" if r.auto.is_some() => {
                if let Some(auto) = &mut r.auto {
                    auto.rests = !auto.rests;
                }
            }
            "onTTSPlayPause" if heard => r.ask(Ask::Aloud(Aloud::Toggle)),
            "onTTSGoNextSentence" | "onTTSGoPreviousSentence" if heard => r.ask(Ask::Aloud(Aloud::Step { on: id == "onTTSGoNextSentence", sentence: true })),
            "onTTSGoNextParagraph" | "onTTSGoPreviousParagraph" if heard => r.ask(Ask::Aloud(Aloud::Step { on: id == "onTTSGoNextParagraph", sentence: false })),
            "onTTSHighlightSentence" | "onTTSHighlightParagraph" if heard => {
                r.listening.beat.highlight();
                r.silent = true;
                r.ask(Ask::Aloud(Aloud::Mark { paragraph: id == "onTTSHighlightParagraph", style, color }));
            }
            "onToggleAutoScroll" => self.toggle_auto(),
            "onToggleEmbeddedTranslation" => self.set(|s| s.hide_embedded_translation = !s.hide_embedded_translation),
            "onIncreaseTranslationOpacity" | "onDecreaseTranslationOpacity" => {
                let by = if id == "onIncreaseTranslationOpacity" { 0.1 } else { -0.1 };
                self.set(|s| s.translation_opacity = ((s.translation_opacity + by).clamp(0.1, 1.) * 100.).round() / 100.);
            }
            "onToggleToolbar" => r.bars = !r.bars,
            "onHighlightSelection" if some => self.highlight("highlight", cx),
            "onUnderlineSelection" if some => self.highlight("underline", cx),
            "onAnnotateSelection" if any => self.write_note(window, cx),
            "onSearchSelection" if some => self.search_selection(window, cx),
            "onCopySelection" if any => self.copy(cx),
            "onTranslateSelection" if any => self.translate_selection(cx),
            "onDictionarySelection" if any => self.look_up_selection(None, window, cx),
            "onReadAloudSelection" if some => self.speak(true, cx),
            "onProofreadSelection" if some => self.proofread_selection(window, cx),
            "onAdjustTextSelection" if some => r.ask(Ask::Extend { back: pressed.ends_with("Left"), word: pressed.contains("ctrl") || pressed.contains("alt") }),
            "onVimFind" => self.open_vim(window, cx),
            "onVimNextMatch" | "onVimPrevMatch" => return self.vim_step(id == "onVimNextMatch"),
            "onVimExtendSelection" => return self.vim_pulls(pressed),
            "onCloseWindow" => {
                if !held {
                    self.leave_book(false, window, cx);
                }
            }
            "onGoUp" if tall => r.ask(Ask::Scroll(0., -80.)),
            "onGoDown" if tall => r.ask(Ask::Scroll(0., 80.)),
            "onGoLeft" | "onGoRight" => {
                let rtl = self.reader.as_ref().is_some_and(|r| r.rtl());
                self.turn(if (id == "onGoRight") != rtl { 1 } else { -1 });
            }
            "onGoDown" | "onGoNext" => self.turn(1),
            "onGoUp" | "onGoPrev" => self.turn(-1),
            "onGoPrevSection" => r.ask(Ask::Section(-1)),
            "onGoNextSection" => r.ask(Ask::Section(1)),
            "onGoHalfPageDown" if strip => r.ask(Ask::Scroll(0., r.lying().1 / 2.)),
            "onGoHalfPageUp" if strip => r.ask(Ask::Scroll(0., -r.lying().1 / 2.)),
            "onGoBookStart" => r.ask(Ask::Fraction(0.)),
            "onGoBookEnd" => r.ask(Ask::Fraction(1.)),
            "onGoBack" | "onGoForward" => {
                r.way = None;
                r.ask(if id == "onGoBack" { Ask::Back } else { Ask::Forward });
            }
            "onZoomIn" => self.larger(1, cx),
            "onZoomOut" => self.larger(-1, cx),
            "onResetZoom" => self.larger(0, cx),
            _ => return false,
        }
        true
    }

    /// Keys while drawing. The others are as ever.
    fn drawing_key(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        match key {
            "z" if m.secondary(cx) => self.ask(if m.shift { Ask::RedoInk } else { Ask::UndoInk }),
            "y" if m.secondary(cx) => self.ask(Ask::RedoInk),
            "escape" => self.toggle_drawing(cx),
            "delete" | "backspace" => self.ask(Ask::RemoveInk),
            _ => return false,
        }
        true
    }

    /// Larger letters, or a larger PDF; smaller; or, at 0, as they were.
    /// Copies a link to what is selected, which opens it in Readest.
    pub fn copy_link(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let Some(link) = r.link(false) else { return };
        cx.write_to_clipboard(ClipboardItem::new_string(link));
        r.close_popups();
        self.say("Copied to clipboard", false, cx);
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        if let Some(mut text) = r.selection.as_ref().map(|s| s.text.clone()).or(r.shown().map(|h| h.text.clone())) {
            if self.settings.copy_with_citation {
                text += &format!("\n\n{}", r.citation());
            }
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            if self.settings.copy_to_notebook && r.selection.is_some() {
                r.ask(Ask::Excerpt);
                r.close_popups();
                self.show_notebook("notes", cx);
                return self.say("Copied to Notebook", false, cx);
            }
            r.close_popups();
            self.say("Copied to clipboard", false, cx);
        }
    }

    /// Does to what is selected what the reader set to be done at once.
    pub fn quick_action(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let s = &self.settings;
        let Some(action) = s.annotation_quick_action.clone().filter(|_| s.enable_annotation_quick_actions) else { return };
        let Some(r) = self.reader.as_mut().filter(|r| r.selection.is_some()) else { return };
        match action.as_str() {
            "copy" => self.copy(cx),
            "highlight" => {
                r.silent = true;
                let style = self.settings.highlight_style.clone();
                self.highlight(&style, cx);
            }
            "search" => self.search_selection(window, cx),
            "tts" => self.speak(true, cx),
            "dictionary" => {
                let keeps = self.settings.keep_selection_after_lookup;
                self.look_up_selection(None, window, cx);
                if let Some(crate::lookup::Over::Words(l)) = self.reader.as_mut().and_then(|r| r.over.as_mut()) {
                    l.hands_back = keeps;
                }
            }
            "translate" => self.translate_selection(cx),
            "share" => self.share_selection(),
            // Another device's, which this app can't do yet: the tools are there.
            _ => {}
        }
    }

    fn press(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let Some(r) = &mut self.reader else { return };
        let at = r.at(e.position);
        // A phone sends two taps without any preceding mouse hover. Hit-test the
        // word on the reader thread, which also knows the current PDF transform.
        let quick = e.click_count == 2 && r.note().is_none() && crate::mods::mods().tap_aloud
            && (r.under == Under::Text || crate::phone());
        r.waits = None;
        if r.drawing.is_some() {
            return self.draw_from(at, None, cx);
        }
        if r.over.is_some() {
            // Beside a popup is where to press to be done with it.
            r.press = None;
            r.close_popups();
            return cx.notify();
        }
        if r.note().is_some_and(|n| !n.frame.contains(at.0, at.1)) {
            // Beside a note is where to press to be done with it.
            r.press = None;
            r.close_popups();
            r.ask(Ask::CloseNote);
        } else if quick || e.click_count >= 2 && (r.under == Under::Text || e.click_count == 2 && !r.style.settings.disable_double_click) {
            // Readest waits a quarter of a second to see whether a click stays alone. Here it counts
            // at once, and a second takes back what it did.
            match r.did.take() {
                Some(Did::Bars) => r.bars = !r.bars,
                Some(Did::Turn(by)) => self.turn(-by),
                None => {}
            }
            let Some(r) = &mut self.reader else { return };
            if quick {
                r.press = None;
                return self.start_voice(true, false, Some(at), cx);
            }
            // Dragging goes on by words, or by paragraphs after a third click. The tools come once it is let go of.
            r.press = (r.under == Under::Text).then_some((at, true));
            r.ask(Ask::Press { at, by: if e.click_count == 2 { By::Words } else { By::Paragraphs }, on: false });
        } else {
            (r.press, r.did, r.pressed) = (Some((at, e.modifiers.shift)), None, Some(Instant::now()));
            r.ask(Ask::Press { at, by: By::Letters, on: e.modifiers.shift });
        }
        cx.notify();
    }

    /// The middle button takes hold of the page, wherever it is pressed.
    fn grab(&mut self, e: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = self.reader.as_mut().filter(|r| r.roams()) {
            (r.hand, r.press) = (Some(r.at(e.position)), None);
            cx.notify();
        }
    }

    fn moved(&mut self, e: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        let hides = self.settings.autohide_cursor;
        let Some(r) = &mut self.reader else { return };
        r.idle = hides.then(|| {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    // What is selected is still aimed at.
                    if this.dialog.is_none() && this.menu.is_none() && this.reader.as_ref().is_some_and(|r| r.selection.is_none() && !r.near && !r.bars && r.drawing.is_none()) {
                        hide_pointer(window, cx);
                    }
                });
            })
        });
        if let Some(auto) = &mut r.auto {
            auto.until = Instant::now() + Duration::from_secs(2);
        }
        let to = r.at(e.position);
        if let Some(from) = r.hand {
            // Let go of outside of the window.
            r.hand = e.pressed_button.is_some().then_some(to);
            if r.hand.is_some() {
                r.drag(from, to);
            }
            return cx.notify();
        }
        if r.drawing.is_some() {
            r.near = false;
            // Let go of outside of the window.
            return if e.pressed_button == Some(MouseButton::Left) { self.draw_to(to, None, cx) } else { self.draw_done(cx) };
        }
        if r.stretch.is_some() {
            return;
        }
        // On phones, and in windows as narrow, only a tap has the bars come.
        let near = !self.slim && !readest_core::phone() && r.press.is_none() && (to.1 < HEADER || to.1 > r.style.height - FOOTER);
        if near != r.near {
            r.near = near;
            cx.notify();
        }
        if r.press.is_none() {
            r.ask(Ask::Point(to.0, to.1));
        }
        let Some((from, dragging)) = &mut r.press else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            (r.press, r.corner) = (None, None);
            return;
        }
        *dragging |= (from.0 - to.0).hypot(from.1 - to.1) > 4.;
        if *dragging {
            let from = *from;
            if r.grips() {
                // Not on text: this drags the page.
                (r.hand, r.press) = (Some(to), None);
                r.drag(from, to);
                return cx.notify();
            }
            r.touched = false;
            r.ask(Ask::Pull(to.0, to.1));
            if r.note().is_none() && (from.0 - to.0).hypot(from.1 - to.1) > 10. {
                r.note_corner(to);
                cx.notify();
            }
        }
    }

    /// The pointer left the page, or one of the bars over it. From one to the other isn't away.
    fn left(&mut self, inside: &bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let away = !window.is_window_hovered() || !r.area.get().contains(&window.mouse_position());
        if !inside && away && r.near {
            r.near = false;
            cx.notify();
        }
    }

    fn release(&mut self, _: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        if r.hand.take().is_some() {
            return cx.notify();
        }
        if r.drawing.is_some() {
            return self.draw_done(cx);
        }
        let (press, since) = (r.press.take(), r.pressed.take());
        r.corner = None;
        if let Some((_, true)) = press {
            self.selected(window, cx);
        }
        let Some(r) = &mut self.reader else { return };
        if let Some((at, false)) = press {
            if r.selection.is_some() || r.chosen.is_some() {
                r.close_popups();
            } else if r.style.settings.image_viewer_gesture == "longPress" && since.is_some_and(|s| s.elapsed() > Duration::from_millis(500)) {
                r.ask(Ask::Look(Look::At(at.0, at.1)));
            } else {
                r.ask(Ask::Tap(at.0, at.1));
            }
        }
        cx.notify();
    }

    fn wheel(&mut self, e: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let command = e.modifiers.secondary(cx);
        let Some(r) = &mut self.reader else { return };
        let (x, y) = match e.delta {
            ScrollDelta::Lines(d) => (d.x * NOTCH, d.y * NOTCH),
            ScrollDelta::Pixels(d) => (f32::from(d.x), f32::from(d.y)),
        };
        // With Shift a wheel goes sideways, as in browsers.
        let (x, y) = if e.modifiers.shift && x == 0. { (y, 0.) } else { (x, y) };
        let on_note = r.note().map(|n| n.frame.contains(r.at(e.position).0, r.at(e.position).1));
        if on_note == Some(false) {
            return;
        }
        let touch = e.source == ScrollSource::Touch;
        if touch && r.pinch.is_some() {
            return;
        }
        let at = r.at(e.position);
        if on_note.is_none() && !command && r.slides_table(e, (x, y), at, window) {
            return;
        }
        // The ruler goes with a finger that begins on it.
        if touch && on_note.is_none() && (r.swipe.is_some() || e.touch_phase == TouchPhase::Started && y != 0. && self.settings.reading_ruler_enabled && r.ruler.has(r.down(at))) {
            return self.swiped(e, (x, y), at, window, cx);
        }
        // At the edge it sets the screen's light.
        if touch && on_note.is_none() && e.touch_phase == TouchPhase::Started && y != 0. && self.slides_light(at.0) {
            return self.swiped(e, (x, y), at, window, cx);
        }
        let Some(r) = &mut self.reader else { return };
        // Pages that are to be seen whole come one at a time.
        let whole = r.fixed && r.style.settings.whole_pages() && r.page.as_ref().is_some_and(|p| p.zoom <= 1.);
        let scrolled = r.style.settings.scrolled && !command && !whole;
        // What is selected stays so, and its tools go along with it.
        if (on_note == Some(true) || scrolled) && r.selection.is_none() && !r.selects() {
            r.close_popups();
        }
        if touch && on_note.is_none() && !whole && (scrolled || r.roams()) {
            return self.pan(e, window, cx);
        }
        // Within a single page, give wheel notches the same glide as a strip. At the edge they turn a page.
        let single = !touch && !command && (r.fixed || r.roams()) && !whole && !scrolled && on_note.is_none();
        let across = single && r.roams() && x.abs() > y.abs();
        let down = single && r.page.as_ref().is_some_and(|p| if y > 0. { p.above > 1. } else { p.above < p.beyond.1 - 1. });
        if on_note == Some(true) || scrolled || across || down {
            let y = if across { 0. } else { y };
            if down {
                r.wheel = (0., Some(Instant::now()));
            }
            if e.delta.precise() {
                // A note in a vertical book goes on to the left.
                r.ask(if on_note.is_some() { Ask::ScrollNote(if r.vertical() && x.abs() > y.abs() { x } else { -y }) } else { Ask::Scroll(-x, -y) });
            } else {
                r.glide.push(-y);
                r.across.push(-x);
                cx.notify();
            }
            return;
        }
        if touch {
            return self.swiped(e, (x, y), at, window, cx);
        }
        // Text sizing must not inherit the page-turn delay or leave a
        // partial notch behind for the next page turn.
        if command && !r.can_zoom_page() {
            let delta = if e.delta.precise() { y } else { y.clamp(-NOTCH, NOTCH) };
            let steps = font_steps(&mut r.font_wheel, delta);
            if steps != 0 {
                if motion::redux().is_some() && let Some(page) = &r.page {
                    let now = Instant::now();
                    r.font_zoom.get_or_insert_with(|| (motion::Spring::at(page.font_size), now)).1 = now;
                }
                self.larger(steps, cx);
                cx.notify();
            }
            return;
        }
        r.font_wheel = 0.;
        // Any notch is one step of a tenth, and a touchpad's pinch as much as the fingers do.
        if command {
            if y != 0. { self.zoom_by((y.clamp(-10., 10.) / 100.).exp(), at, y.abs() >= 10., cx); }
            return;
        }
        let Some(r) = &mut self.reader else { return };
        // A touchpad sends a stream: one page per 40 px, and no more than eight pages a second.
        let x = if r.rtl() { -x } else { x };
        let by = if r.style.settings.reverse_wheel_paging && !whole { -(x + y) } else { x + y };
        let (sum, last) = &mut r.wheel;
        *sum = if sum.signum() == by.signum() { *sum + by } else { by };
        if sum.abs() >= 40. && last.is_none_or(|l| l.elapsed() > Duration::from_millis(120)) {
            let on = *sum < 0.;
            (*sum, *last) = (0., Some(Instant::now()));
            r.ask(Ask::Turn(if on { 1 } else { -1 }));
        }
    }

    /// The open books, with the sidebar and the notebook of one of them.
    pub fn render_reader(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let pages = self.render_pages(window, cx);
        let screen = match self.on_side() {
            Some(o) => o.update(cx, |o, cx| o.render_beside(pages, window, cx)),
            None => self.render_beside(pages, window, cx),
        };
        let mut overs = self.render_over_pages(window, cx);
        self.parallel.others.clone().iter().for_each(|o| overs.extend(o.update(cx, |o, cx| o.render_over_pages(window, cx))));
        screen.children(overs)
    }

    /// The page, with all that is over it.
    pub fn render_open(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let (mut style, shows) = (self.page_style(window), self.shows());
        let t = self.theme;
        self.speed_entry(window, cx);
        self.check_scrubber(cx);
        let (room, pulled) = (self.room, self.pull.is_some() || self.parallel.cell.is_some_and(|c| c.pulled));
        let r = self.reader.as_mut().expect("an open book");
        // Keep selection feedback immediate while dragging. Ease only the
        // handoff from selected text to the inactive highlight.
        if motion::redux().is_some() && !t.eink && !t.dark {
            if r.selects() {
                r.selection_blue = Fade::eased(180., true);
            } else if r.selection_blue.show(false).1 && r.selection.is_some() {
                window.request_animation_frame();
            }
        }
        let same_window = std::mem::replace(&mut r.room, room) == room;
        // For another zoom the book was asked already, and there the old page mustn't be seen again.
        style.settings.zoom_level = r.style.settings.zoom_level;
        // Follow the wheel immediately, but only rewrap after the burst. Keep the
        // same spring across direction changes and while the reader lays out the page.
        if r.fixed || motion::redux().is_none() {
            r.font_zoom = None;
        } else if let Some((size, last)) = &mut r.font_zoom {
            let target = style.settings.default_font_size;
            let (_, moving) = size.go(target, 190.);
            if last.elapsed() < Duration::from_millis(140) {
                style.settings.default_font_size = r.style.settings.default_font_size;
                window.request_animation_frame();
            } else if !moving && r.restyled.is_none() && r.page.as_ref().is_some_and(|p| p.font_size == target) {
                r.font_zoom = None;
            }
        }
        let player_changed = std::mem::take(&mut r.listening.player_changed);
        if style != r.style {
            let resized = (style.width, style.height) != (r.style.width, r.style.height);
            let colors = |s: &PageStyle| (s.settings.apply_theme_to_p_d_f, s.settings.invert_img_color_in_dark, s.settings.scrolled);
            // The minimal player and corner cover reserve a bottom margin.
            // Keep the ink steady while the player itself animates in or out.
            let player_margin = player_changed && (style.settings.margin_bottom_px != r.style.settings.margin_bottom_px
                || style.settings.compact_margin_bottom_px != r.style.settings.compact_margin_bottom_px);
            r.goes_over = !player_margin && motion::redux().is_some() && same_window && !pulled && if resized { r.fixed } else { colors(&style) != colors(&r.style) || crate::mods::mods().more_animations };
            // Text beside a sidebar that comes or goes only moves: it is as it will be as soon as that is there.
            let slides = same_window && motion::redux().is_some();
            r.style = style.clone();
            r.ask(Ask::Style(Box::new(style)));
            if resized && r.page.is_some() {
                self.wait_for_page(slides, window, cx);
            }
        }
        let r = self.reader.as_mut().expect("an open book");
        if std::mem::replace(&mut r.listening.shows, shows) != shows {
            r.ask(Ask::Aloud(readest_core::reader::Aloud::Shows(shows.0, shows.1)));
        }
        if !self.settings.is_side_bar_visible {
            r.side.notes.leave(cx);
        }
        if r.glide.rolls() || r.across.rolls() {
            let (aside, step) = (r.across.step(), r.glide.step());
            r.ask(if r.note().is_some() { Ask::ScrollNote(step) } else { Ask::Scroll(aside, step) });
            window.request_animation_frame();
        }
        self.scroll_by_itself(window, cx);
        let r = self.reader.as_ref().expect("an open book");
        let menu = matches!(self.menu, Some(Menu::Page));
        // While the cover is held they stay as they are.
        let stays = (self.menu == Some(Menu::Ends) || r.listening.beat.is_held()).then(|| r.shown.is_on());
        if r.listening.beat.moves() && !t.eink {
            window.request_animation_frame();
        }
        let drawing = r.drawing.is_some();
        let bars = !drawing && stays.unwrap_or(r.near || r.bars || menu || r.slide.is_some() || r.number.is_some());
        let selecting = r.selects();
        let (shown, fades) = self.reader.as_mut().expect("an open book").shown.show(bars);
        if fades && !t.eink {
            window.request_animation_frame();
        }
        let shown = if t.eink { if bars { 1. } else { 0. } } else { shown };
        if self.settings.is_side_bar_visible && let Some(r) = &mut self.reader {
            let width = if self.slim { f32::from(self.room.width) } else { Self::panel_width(&self.settings.side_bar_width, window) };
            let (all, numbers, at) = (r.contents.clone(), r.numbers.clone(), r.page.as_ref().and_then(|p| p.contents));
            r.side.show_pages(r.sheets.filter(|_| self.settings.show_t_o_c_thumbnails && !hides("Show Page Thumbnails")), width, at, &all, &numbers);
        }
        let card = self.render_card(shown, window, cx).filter(|_| !drawing);
        let auto = self.render_auto(!bars, window, cx);
        let turn = self.render_turn(window, cx);
        let pulled = self.render_pulled(window);
        let handles = self.render_handles(window, cx);
        let light = self.render_light(window, cx);
        let under = self.controls_top();
        let shot = self.reader.as_ref().and_then(|r| r.page.clone());
        let layers = turn.unwrap_or_else(|| {
            let mut layers: Vec<AnyElement> = self.textured(t.paper, cx).map(|t| t.into_any_element()).into_iter().collect();
            layers.push(self.render_restyled(shot.clone(), window));
            layers.extend(self.render_ruler(window, cx));
            layers.extend(shot.iter().flat_map(|shot| self.render_around(shot, Some(shown))));
            layers.push(ui::hangs("ribbon", shot.as_ref().is_some_and(|p| p.bookmarked) && !bars && pulled.is_none(), crate::page::ribbon()).into_any_element());
            layers
        });
        let footer = match shown > 0. {
            // Beside another book, that one is over them all: see `render_over_pages`.
            true if self.phone && self.parallel.cell.is_some() => div().into_any_element(),
            true if self.phone => ui::turned(div().absolute().inset_0().child(self.render_bottom(shown, window, cx))),
            true => div().absolute().inset_0().child(self.render_footer(cx))
                .children(self.scrub_label().map(|label| div().absolute().bottom(px(FOOTER + 16.)).left_4().right_4()
                    .flex().justify_center().child(label.shadow_md()))).into_any_element(),
            false => div().into_any_element(),
        };
        let r = self.reader.as_ref().expect("an open book");
        let s = &self.settings;
        div()
            .id("page")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .cursor(if r.grips() { CursorStyle::ClosedHand } else if drawing { CursorStyle::Crosshair } else { match r.under {
                Under::Nothing if (r.fixed || crate::mods::mods().pan_text) && r.roams() => CursorStyle::OpenHand,
                Under::Nothing => CursorStyle::Arrow,
                Under::Text => CursorStyle::IBeam,
                Under::Link => CursorStyle::PointingHand,
            } })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, e: &MouseDownEvent, _, _| {
                if let Some(r) = this.reader.as_ref().filter(|r| r.drawing.is_none()) {
                    let at = r.at(e.position);
                    r.ask(Ask::Look(Look::File(at.0, at.1)));
                }
            }))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::grab))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::release))
            .on_scroll(cx.listener(Self::wheel))
            .map(|el| if drawing { el.child(self.draws_touched(cx)) } else { el.on_pinch(cx.listener(Self::pinched)) })
            .on_hover(cx.listener(Self::left))
            .child(self.hears_hold(cx))
            .map(|el| match pulled {
                Some((down, band)) => el.child(div().absolute().top(px(down)).left_0().size_full().children(layers)).children(band),
                None => el.children(layers),
            })
            .children(Some(self.render_bubbles(cx)).filter(|b| !b.is_empty()).map(|b| self.goes_with_page(div().absolute().inset_0().children(b))))
            .children(handles)
            .children(self.render_footnote(cx))
            .when(!selecting, |el| el.children(self.render_popup(cx)))
            .children(self.render_over(window, cx))
            .children(self.render_next(cx))
            .when(!drawing, |el| el.children(self.render_way_back(cx)).children(self.render_results_bar(cx).or_else(|| self.render_notes_steps(cx))))
            .children(self.render_vim())
            .children(self.render_dock(cx))
            .children(self.render_unfolded(cx))
            .when_some(r.preparing_page, |el, since| {
                // A cached jump normally finishes before this would be visible.
                if since.elapsed() < Duration::from_millis(160) {
                    window.request_animation_frame();
                    return el;
                }
                let label = "Preparing page…";
                let hint = div().id("preparing-page").role(gpui::Role::Status).aria_label(label)
                    .flex().items_center().gap_2().px_3().py_2().rounded_full().shadow_sm().bg(t.base100).text_sm().text_color(t.text)
                    .when(motion::redux().is_some(), |el| el.child(ui::spinner(18., t.text, &t))).child(label);
                el.child(div().absolute().left_0().right_0().top(under + px(HEADER + 8.)).flex().justify_center()
                    .child(ui::moves("preparing page", ui::How::Fades, motion::MENU, hint)))
            })
            .children(self.reader.as_ref().and_then(|r| r.page.clone()).and_then(|p| self.render_bar(&p, cx)).map(|bar| ui::moves("page bar", ui::How::Fades, crate::motion::MENU, bar)))
            .when(shown > 0., |el| {
                let over = self.over_page();
                let sky = div().absolute().top(-under).left(-over.left).right(-over.right).h(under).bg(t.material.map_or(t.base100, |m| m.bar));
                let header = if s.show_header { header_phases(shown).1 } else { shown };
                let chapter = shot.as_ref().filter(|p| !p.vertical && s.show_header && crate::mods::mods().header_in_bar)
                    .and_then(|p| self.said(p).title);
                let all = div().absolute().top(under).left(over.left).right(over.right).bottom(if self.phone { px(0.) } else { over.bottom });
                // Lay out the buttons even before they fade in so the title
                // always has this frame's destination, including on reversal.
                let all = all.when(header > 0. || chapter.is_some(), |el| el.child(div().absolute().inset_0().opacity(header)
                        .when(readest_core::phone() && glass(Kind::Bar, &t).is_none(), |el| el.child(sky))
                        .child(ui::turned(div().size_full().child(self.render_header(chapter.is_some(), window, cx))))))
                    .child(div().absolute().inset_0().opacity(shown).child(footer)
                        .when(s.show_pagination_buttons, |el| el.child(self.side_buttons(cx))));
                // The fading bars and their buttons occlude the page. Keep its edge motion active above both.
                el.child(all.when(!bars && !drawing && !self.slim && !self.phone, |el| {
                    let edge = || div().absolute().left_0().right_0().on_mouse_move(cx.listener(Self::moved));
                    el.child(edge().top_0().h(px(HEADER))).child(edge().bottom_0().h(px(FOOTER)))
                })).when_some(chapter.filter(|_| !r.title_above), |el, title| {
                    el.child(self.toolbar_chapter(title, shown, None, window))
                })
            })
            .children(self.render_back_to_voice(cx))
            .children(auto)
            .children(card)
            .children(light)
    }

    /// The pages, with the sidebar and the notebook.
    pub fn render_beside(&mut self, page: AnyElement, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (t, beside) = (self.theme, self.beside(window));
        let under = if readest_core::phone() { self.over_top() - self.inset.top } else { px(0.) };
        let s = &self.settings;
        let edge = (s.is_side_bar_visible && !self.slim).then(|| {
            let x = Self::panel_width(&s.side_bar_width, window);
            div().id("Resize Sidebar").role(gpui::Role::Slider).aria_label("Resize Sidebar").occlude().absolute().top_0().h_full().left(px(x - 2.)).w(px(10.)).cursor(CursorStyle::ResizeLeftRight)
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.pull = Some(crate::Pull::Side);
                    cx.notify();
                }))
                .child(ui::finger())
        });
        // What is over the page is of glass, if that is wanted.
        let (side_there, notebook_pinned) = (s.is_side_bar_visible, s.is_notebook_pinned && !self.slim);
        // Apple's own contents over all of a phone aren't of glass: what lies on them is.
        let solid = self.slim && crate::sidebar::own(&t) == Some(crate::sidebar::Own::Apple);
        // While it is pinned or let go of, it is on its way between lying over the page and being beside it.
        let pins = ui::pins(side_there, beside > 0., window, cx);
        self.side_pins = pins;
        self.theme = if pins >= 1. || solid { t } else { t.on_glass(Kind::Menu) };
        let side = side_there.then(|| self.render_side(window, cx).into_any_element());
        self.theme = if notebook_pinned { t } else { t.on_glass(Kind::Menu) };
        let notebook = self.render_notebook(window, cx);
        self.theme = t;
        // Beside the page, they begin under the system's bar.
        let clear = |left: bool| glass(Kind::Menu, &t).is_some() && if left { beside == 0. } else { !notebook_pinned };
        let below = |el: AnyElement, left: bool| if readest_core::phone() && !self.slim {
            let over = self.over_window();
            div().h_full().pt(under).pb(over.bottom).map(|el| if left { el.pl(over.left) } else { el.pr(over.right) }).when(!clear(left), |el| el.bg(t.base200)).child(el).into_any_element()
        } else {
            el
        };
        let s = &self.settings;
        let (side, notebook) = (side.map(|el| below(el, true)), notebook.map(|el| below(el, false)));
        let (fixed, over) = if s.is_notebook_pinned && !self.slim { (notebook, None) } else { (None, notebook) };
        let room = ui::makes_room(beside, window, cx);
        let all = div().size_full().relative().flex().map(|el| {
            // The page comes first, so that it goes out from under the sidebar.
            let el = el.child(div().flex_1().min_w_0().h_full().flex().child(page).children(fixed));
            {
                el.when(room > 0., |el| el.flex_row_reverse().child(div().flex_none().w(px(room)))).when_some(side, |el, side| {
                    if self.slim {
                        let gone = cx.listener(|this, _, _, cx| {
                            this.set(|s| s.is_side_bar_visible = false);
                            cx.notify();
                        });
                        return el.child(self.sheet_shade(1.).on_mouse_down(MouseButton::Left, gone).child(if solid { self.over_solid(1., t.base200, side, cx) } else { self.over_sheet(1., t.base200, side, cx) }));
                    }
                    let place = div().absolute().top_0().bottom_0().left_0();
                    let over = 1. - pins;
                    let panel = match pins {
                        0. => ui::pane(place, &t),
                        1. => place,
                        _ if t.eink => place,
                        _ if glass(Kind::Menu, &t).is_some() => place.m(px(8. * over)).curved(20. * over).glassy(Kind::Menu, &t).child(div().absolute().inset_0().curved(20. * over).bg(t.base200.opacity(pins))),
                        // That of a pane, as it goes.
                        _ => place.shadow(vec![gpui::BoxShadow::new(px(0.), px(25.), gpui::hsla(0., 0., 0., 0.25 * over)).blur_radius(px(50.)).spread_radius(px(-12.))]),
                    };
                    el.when(beside == 0., |el| el.child(
                        ui::darkens(div().absolute().inset_0().occlude(), 0.2).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.set(|s| s.is_side_bar_visible = false);
                                cx.notify();
                            }),
                        ),
                    ))
                    .child(ui::moves("side", ui::How::From(-1. - 0.1 * over, 0.), crate::motion::SIDE, panel.child(side)))
                })
            }
        })
        .children(edge)
        .children(over);
        // What moves isn't seen beside the window, which has a shadow there.
        div().size_full().relative().bg(t.page).child(ui::clipped(all))
    }

    /// What of a book lies over all of the window.
    fn render_over_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut overs = Vec::new();
        let shown = self.reader.as_ref().map_or(0., |r| r.shown.show_now());
        if self.phone && shown > 0. && let Some(cell) = self.parallel.cell.take() {
            overs.push(div().absolute().inset_0().opacity(shown).child(self.render_bottom(shown, window, cx)).into_any_element());
            self.parallel.cell = Some(cell);
        }
        overs.extend(self.render_popup_sheet(window, cx));
        overs.extend(self.render_solo(window, cx).map(ui::turned));
        overs.extend(self.render_viewer(window, cx));
        overs.extend(self.render_picture_menu(cx));
        overs.extend(self.render_reflow_panel(cx));
        overs
    }

    // The OS icons and the toolbar can disappear at different times.
    // Keep the toolbar at its final inset until its last visible frame.
    fn controls_top(&self) -> gpui::Pixels {
        if !readest_core::phone() || !self.outer().top { return px(0.); }
        let around = crate::device::around();
        (around.cutout.top.max(around.status) - self.inset.top).max(px(0.))
    }

    /// Paint above the clipped page only if the entire title fits beside the camera.
    pub fn camera_title(&self, window: &Window) -> Option<Div> {
        let around = crate::device::around();
        let r = self.reader.as_ref()?;
        let shown = if self.theme.eink { f32::from(r.near() as u8) } else { r.shown.show_now() };
        if around.camera[1] <= px(0.) || self.has_status() || shown >= 0.5
            || self.parallel.cell.is_some() || self.settings.is_side_bar_visible || r.turning.is_some()
            || self.inset.top <= px(0.) || r.vertical() || r.notebook.open { return None; }
        let title = self.said(r.page.as_ref()?).title?;
        let size = if self.settings.header_footer_font_size > 0. { self.settings.header_footer_font_size } else { 12. };
        let mut style = window.text_style();
        style.font_family = "Inter".into();
        style.font_weight = if self.theme.eink { FontWeight::NORMAL } else { FontWeight::LIGHT };
        let width = window.text_system().shape_line(title.clone().into(), px(size), &[style.to_run(title.len())], None).width();
        let m = crate::mods::mods();
        let left = around.title_left(f32::from(self.room.width), f32::from(width).ceil() + 2., size * 1.5, m.center_header)?;
        if m.header_in_bar && shown > 0. {
            return Some(self.toolbar_chapter(title, shown, Some(left), window));
        }
        Some(div().absolute().opacity(1. - header_phases(shown).0).top(-self.inset.top).left(px(left)).h(around.cutout.top).flex().items_center()
            .text_color(self.around_color()).font_weight(style.font_weight).text_size(px(size)).line_height(px(size * 1.5)).whitespace_nowrap().child(title))
    }

    /// One label, laid out after the actual toolbar. Shrink its text box to
    /// fit (and let GPUI truncate) without pushing either button group aside.
    fn toolbar_chapter(&self, title: String, shown: f32, camera: Option<f32>, window: &Window) -> Div {
        let slot = self.reader.as_ref().unwrap().title_slot.clone();
        let moved = header_phases(shown).0;
        let font = if self.settings.header_footer_font_size > 0. { self.settings.header_footer_font_size } else { 12. };
        let mut style = window.text_style();
        style.font_family = "Inter".into();
        style.font_weight = if self.theme.eink { FontWeight::NORMAL } else { FontWeight::LIGHT };
        let width = window.text_system().shape_line(title.clone().into(), px(font), &[style.to_run(title.len())], None).width();
        let width = f32::from(width).ceil() + 2.;
        let (off, high, from, to) = self.bands(font)[0];
        let center = crate::mods::mods().center_header;
        let top = f32::from(self.inset.top);
        let cutout = f32::from(crate::device::around().cutout.top);
        let over = self.over_page();
        let ink = self.around_color();
        let line = div().flex().items_center().text_color(ink).font_weight(style.font_weight)
            .text_size(px(font)).line_height(px(font * 1.5)).child(div().min_w_0().truncate().child(ui::said(title)));
        div().absolute().inset_0().child(canvas(move |page, window, cx| {
            let gap = slot.get();
            let room = f32::from(page.size.width);
            let w = width.min((room - from - to).max(0.));
            let start = match camera {
                Some(x) => (x, cutout / 2. - top, width),
                None => (if center { (room - w) / 2. } else { from }, off + high / 2., w),
            };
            let mut x = f32::from(gap.center().x - page.left());
            if crate::words::from_right() { x = room + f32::from(over.left - over.right) - x; }
            let available = (f32::from(gap.size.width) - 12.).max(0.);
            let end_width = if available >= font * 2. && font * 1.5 <= HEADER { width.min(available) } else { 0. };
            let end = (x - end_width / 2., f32::from(gap.center().y - page.top()), end_width);
            let below = camera.map(|_| cutout - top + font * 0.75);
            let (x, y, w) = toolbar_label(start, end, below, moved);
            let mut label = line.w(px(w)).h(px(font * 1.5)).overflow_hidden()
                .when(end_width == 0., |el| el.opacity(1. - moved)).into_any_element();
            let at = page.origin + point(px(x), px(y - font * 0.75));
            label.prepaint_as_root(at, size(gpui::AvailableSpace::Definite(px(w)), gpui::AvailableSpace::Definite(px(font * 1.5))), window, cx);
            label
        }, |_, mut label, window, cx| label.paint(window, cx)).absolute().inset_0())
    }

    /// What the header and the footer say.
    pub fn said(&self, page: &Shot) -> Said {
        let s = &self.settings;
        let r = self.reader.as_ref().expect("an open book");
        let title = s.show_header.then(|| {
            let chapter = r.chapter(page.contents);
            if chapter.trim().is_empty() && r.book.format == "PDF" { r.book.title.clone() } else { chapter }
        }).filter(|t| !t.is_empty());
        let (pages, minutes) = page.left;
        let what = if r.fixed { "book" } else { "chapter" };
        let time = match (minutes / 60, minutes % 60) {
            (0, m) => format!("{m}m"),
            (h, 0) => format!("{h}h"),
            (h, m) => format!("{h}h {m}m"),
        };
        let some = if pages == 1 { "page" } else { "pages" };
        let left = match (s.show_remaining_time, s.show_remaining_pages) {
            (true, true) => Some(format!("{time} and {pages} {some} left in {what}")),
            (true, false) => Some(format!("{time} left in {what}")),
            (false, true) => Some(format!("{pages} {some} left in {what}")),
            _ => None,
        };
        let digits = usize::from(page.numbers > 100);
        let percent = || match page.number >= page.numbers {
            true => "100%".to_owned(),
            false => format!("{:.digits$}%", (page.progress * 100.).min(100. - 0.1f64.powi(digits as i32))),
        };
        let place = s.show_progress_info.then(|| match (s.progress_style.as_str(), &page.printed) {
            ("fraction", _) => format!("{} / {}", page.number, page.numbers),
            ("reference", Some((label, of))) => format!("{label} / {of}"),
            _ => percent(),
        });
        let clock = s.show_current_time.then(|| status::clock(s.use24_hour_clock));
        Said { title, left, clock, battery: s.show_current_battery_status.then(status::battery).flatten(), place }
    }

    /// The reader's own color for that; or over a PDF's page, which has its own, a gray.
    pub fn around_color(&self) -> gpui::Hsla {
        let (t, s) = (self.theme, &self.settings);
        let fixed = self.reader.as_ref().is_some_and(|r| r.fixed);
        let own = theme::read(&s.header_footer_text_color).filter(|_| !t.eink).map(theme::hsla);
        own.unwrap_or(if fixed && !(s.scrolled && s.footer_band()) { theme::hsla(0x808080) } else { t.text })
    }

    /// Where the lines above and below the page are, from its top and its bottom: how far, how high, and the room
    /// to their left and right, which keeps their letters clear of the camera and of a screen's round corners.
    pub fn bands(&self, size: f32) -> [(f32, f32, f32, f32); 2] {
        let (s, r, around) = (&self.settings, self.reader.as_ref().expect("an open book"), crate::device::around());
        let (from, to) = if r.fixed { (24., 24.) } else { Geometry::new(&r.style).beside };
        // The reading margin is independent of temporary controls.
        let [upper, lower] = [s.margin_top_px.max(16.), s.margin_bottom_px.max(18.)];
        let center = crate::mods::mods().center_header;
        let top = if s.always_show_status_bar { f32::from(around.cutout.top.max(around.status)) }
            else if center { f32::from(around.cutout.top) }
            else { (f32::from(around.cutout.top) + (s.margin_top_px - 16.).min(0.)).max(0.) };
        let round = |edge: f32, high: f32| around.clearance(edge + (high - size) / 2.);
        let (inset, outer) = (self.inset_here().map(|i| f32::from(*i)), self.outer());
        // The camera, and round corners, are at the window's edges.
        let top = if outer.top { top } else { 0. };
        let (above, below) = (if outer.top { round(top, upper) } else { 0. }, if outer.bottom { round(inset.bottom, lower) } else { 0. });
        let (left, right) = (from.max(above - inset.left), to.max(above - inset.right));
        let (left, right) = if center { (left.max(right), left.max(right)) } else { (left, right) };
        [
            (top - inset.top, upper, left, right),
            (0., lower, from.max(below - inset.left), to.max(below - inset.right).max(self.beside_cover())),
        ]
    }

    /// The chapter's title over the page, and under it where the reader is.
    pub fn render_around(&self, page: &Shot, controls: Option<f32>) -> Vec<AnyElement> {
        // Turning pages have no controls or transient hints.
        let shown = controls.unwrap_or(0.).clamp(0., 1.);
        let hints = controls.is_some() && shown < 0.5;
        let (t, s, m) = (self.theme, &self.settings, crate::mods::mods());
        let r = self.reader.as_ref().expect("an open book");
        let mut moves = [s.show_header && m.move_header, s.show_footer && m.move_footer];
        let mut clear = [0., 0.];
        if shown > 0. && moves.contains(&true) {
            clear[0] = f32::from(self.controls_top()) + HEADER + if glass(Kind::Bar, &t).is_some() { 16. } else { 0. };
            clear[1] = self.bottom_clearance();
            // A short split window can have less space than the labels need.
            if r.style.height < clear[0] + clear[1] + 3. * s.header_footer_font_size.max(12.) + 8. {
                moves = [false; 2];
            }
        }
        if shown >= 0.5 && !moves.contains(&true) {
            return Vec::new();
        }
        if page.vertical {
            let hint = r.hint.as_ref().filter(|_| hints).map(|(hint, _)| {
                div().absolute().top_1().right_2().text_size(px(12.)).child(div().px_2().rounded_md().bg(t.page).child(hint.clone())).into_any_element()
            });
            return self.render_strips(page, clear, moves, shown).into_iter().chain(hint).collect();
        }
        let Said { title, left, clock, battery, place } = self.said(page);
        let size = if s.header_footer_font_size > 0. { s.header_footer_font_size } else { 12. };
        let color = self.around_color();
        let bands = self.bands(size);
        let moved = header_phases(shown).0;
        let mut positions = [0, 1].map(|i| {
            let part = if i == 0 && moves[i] { moved } else { shown };
            label_position(part, moves[i], bands[i].0, bands[i].1, size, clear[i])
        });
        if controls.is_some() && (r.title_above || (m.header_in_bar && shown > 0.)) {
            positions[0].1 = if moves[0] && !m.header_in_bar { moved } else { 0. };
        }
        let line = |top: bool| {
            let i = !top as usize;
            let (_, high, from, to) = bands[i];
            let (off, alpha) = positions[i];
            let line = div().absolute().opacity(alpha).left(px(from)).right(px(to)).h(px(high)).flex().items_center().text_size(px(size)).line_height(px(size * 1.5)).text_color(color);
            let line = line.font_weight(if t.eink { FontWeight::NORMAL } else { FontWeight::LIGHT });
            if top { line.top(px(off)) } else { line.bottom(px(off)) }
        };
        // Paper under each part: where it is over text, or where the reader wants it.
        let floats = s.scrolled && !s.footer_band();
        let back = match s.header_footer_background.as_str() {
            "none" => None,
            custom => match theme::read(custom) {
                Some(_) if t.eink => Some(t.page),
                Some(c) => Some(theme::hsla(c).opacity(s.header_footer_bg_opacity)),
                None => None,
            },
        };
        let backing = |i: usize| {
            let auto = (i == 1 && floats) || positions[i].0 > bands[i].0;
            back.or_else(|| (auto && s.header_footer_background != "none").then(|| t.page.opacity(0.85)))
        };
        let under = backing(1);
        // Inset the paper, never the text. A new background must not reflow
        // the progress bar or move the numbers at either end of the line.
        let pill = |el: Div, back: Option<gpui::Hsla>| el.when_some(back, |el, back| el.px(px(6.)).mx(px(-6.)).rounded_md().bg(back).when(t.eink, |el| el.border_1().border_color(t.text)));
        let mut lines = Vec::new();
        if let Some(title) = title.filter(|_| positions[0].1 > 0.) {
            let bg = backing(0).map(|bg| if back.is_none() && !t.eink { bg.opacity(moved) } else { bg });
            let label = pill(div().min_w_0().truncate(), bg);
            lines.push(line(true).when(m.center_header, |el| el.justify_center()).child(label.child(ui::said(title))).into_any_element());
        }
        if let Some((hint, _)) = r.hint.as_ref().filter(|_| hints) {
            lines.push(line(true).justify_end().child(div().px_2().rounded_md().bg(t.page).child(hint.clone())).into_any_element());
        }
        if !s.show_footer || positions[1].1 == 0. {
            return lines;
        }
        let bar = s.show_sticky_progress_bar.then(|| {
            let (ticks, done) = (r.ticks.clone(), page.progress as f32);
            let (edge, fill, tick) = if t.eink { (color, color, color) } else { (color.opacity(0.4), color.opacity(0.5), color.opacity(0.4)) };
            let track = div().absolute().inset_0().rounded_full().overflow_hidden().border_1().border_color(edge);
            let track = track.child(div().absolute().top_0().bottom_0().left_0().w(gpui::relative(done.clamp(0., 1.))).rounded_full().bg(fill));
            div().flex_1().h_2().relative().child(track.children(ticks.iter().map(|at| div().absolute().top_0().bottom_0().left(gpui::relative(*at as f32)).w(px(1.)).bg(tick)).collect::<Vec<_>>()))
        });
        let whole = bar.is_some();
        // With a bar the rest is packed at its end; without, there are three zones.
        let zone = |el: Div| if whole { el.flex_none() } else { el.flex_1().min_w_0() };
        let status = (clock.is_some() || battery.is_some()).then(|| {
            pill(div().flex().flex_none().items_center().gap_2(), under).children(clock).children(battery.map(|level| self.battery(level, color, s.show_battery_percentage)))
        });
        let line = line(false)
            .gap(px(if whole { 12. } else { 8. }))
            .children(bar)
            .when_some(left, |el, left| el.child(zone(div()).flex().child(pill(div().min_w_0().truncate(), under).child(left))))
            .children(status)
            .child(zone(div()).flex().justify_end().children(place.map(|place| pill(div(), under).child(place))));
        lines.push(line.into_any_element());
        lines
    }

    /// Starts Auto Scroll, or ends it.
    pub fn toggle_auto(&mut self) {
        let strip = self.settings.scrolled;
        if let Some(r) = &mut self.reader {
            r.auto = if r.auto.is_some() || !strip { None } else { Some(Auto { last: Instant::now(), rests: false, until: Instant::now() + Duration::from_millis(2500), over: false, bar: Fade::out(200.) }) };
        }
    }

    fn scroll_by_itself(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // Something open over the page holds it.
        let held = self.menu.is_some() || self.dialog.is_some();
        let speed = 20. * self.settings.auto_scroll_speed / 100.;
        let Some(r) = &mut self.reader else { return };
        if !r.style.settings.scrolled {
            r.auto = None;
        }
        let Some(auto) = &mut r.auto else { return };
        if held || auto.rests || r.selection.is_some() {
            auto.last = Instant::now();
            return;
        }
        if r.page.as_ref().is_some_and(|p| p.end) {
            r.auto = None;
            return self.say("End of book", false, cx);
        }
        let step = speed * auto.last.elapsed().as_secs_f32();
        // Whole pixels, so that letters stay sharp.
        let step = (step * r.style.scale).floor() / r.style.scale;
        if step > 0. {
            // The part of a pixel left over counts for the next.
            auto.last += Duration::from_secs_f32(step / speed);
            let sideways = r.page.as_ref().is_some_and(|p| p.sideways);
            r.ask(if sideways { Ask::Scroll(step.min(120.) * if r.rtl() { -1. } else { 1. }, 0.) } else { Ask::Scroll(0., step.min(120.)) });
        }
        window.request_animation_frame();
    }

    /// Slower, faster, rest and end, under the page.
    /// What Auto Scroll is held with. It leaves the text alone once the pointer rests.
    fn render_auto(&mut self, alone: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        let (t, speed) = (self.theme, self.settings.auto_scroll_speed);
        let auto = self.reader.as_mut()?.auto.as_mut()?;
        let (part, moves) = auto.bar.show(alone && (auto.rests || auto.over || Instant::now() < auto.until));
        if moves {
            window.request_animation_frame();
        }
        if part == 0. {
            return None;
        }
        let (part, rests) = (if t.eink { 1. } else { part }, auto.rests);
        let button = |name: &'static str, label: &'static str, can: bool, cx: &mut Context<Self>, does: fn(&mut Self)| {
            let button = ui::mute_button(name, 18., label.into(), &t).rounded_full().p(px(6.)).when(!can, |el| el.opacity(0.3)).on_click(cx.listener(move |this, _, _, cx| {
                does(this);
                cx.notify();
            }));
            ui::presses(label, [1., if can { 0.9 } else { 1. }], 200., ui::OUT, button)
        };
        fn pace(this: &mut Readest, by: f32) {
            this.set(|s| s.auto_scroll_speed = (s.auto_scroll_speed + by).clamp(SLOWEST, FASTEST));
        }
        let line = || div().mx_1().h_4().w(px(1.)).bg(t.faint(0.1));
        let pill = div()
            .id("auto")
            .on_hover(cx.listener(|this, over: &bool, _, _| {
                if let Some(auto) = this.reader.as_mut().and_then(|r| r.auto.as_mut()) {
                    (auto.over, auto.until) = (*over, Instant::now() + Duration::from_secs(2));
                }
            }))
            .occlude()
            .flex()
            .items_center()
            .gap_1()
            .px_3()
            .py(px(6.))
            .rounded_full()
            .bg(t.base300)
            .border_1()
            .border_color(t.faint(0.1))
            .raised(&t, Styled::shadow_xs)
            .child(button("FiMinus", "Slower", speed > SLOWEST, cx, |this| pace(this, -PACE)))
            .child(div().min_w(px(56.)).flex().justify_center().font_weight(FontWeight::MEDIUM).child(format!("{speed:.0}%")))
            .child(button("FiPlus", "Faster", speed < FASTEST, cx, |this| pace(this, PACE)))
            .child(line())
            .child(button(if rests { "MdPlayArrow" } else { "MdOutlinePause" }, if rests { "Play" } else { "Pause" }, true, cx, |this| {
                if let Some(auto) = this.reader.as_mut().and_then(|r| r.auto.as_mut()) {
                    auto.rests = !auto.rests;
                }
            }))
            .child(line())
            .child(button("MdClose", "Exit Auto Scroll", true, cx, Self::toggle_auto));
        Some(div().absolute().left_0().right_0().bottom(px(24. - 16. * (1. - part))).flex().justify_center().opacity(part).child(ui::zoomed(0.9 + 0.1 * part, pill)))
    }

    /// The outline of a battery, as full as it is.
    fn battery(&self, level: u32, color: gpui::Hsla, number: bool) -> impl IntoElement + use<> {
        let t = self.theme;
        let line = color.opacity(if t.eink { 1. } else { 0.75 });
        let fill = color.opacity(if t.eink { 1. } else { 0.3 });
        let digits = |color: gpui::Hsla| div().absolute().left_0().top_0().w(px(22.)).h(px(12.)).flex().items_center().justify_center().text_size(px(8.)).line_height(px(12.)).font_weight(FontWeight::MEDIUM).text_color(color).child(level.to_string());
        div()
            .relative()
            .w(px(25.))
            .h(px(12.))
            .child(div().absolute().left_0().top_0().w(px(22.)).h(px(12.)).rounded(px(2.)).border_1().border_color(line))
            .child(div().absolute().right_0().top(px(4.)).w(px(1.5)).h(px(4.)).rounded_r(px(1.)).bg(line))
            .when(number, |el| el.child(digits(color)))
            .child(
                // On ink the part of the number over the full part is the paper's color.
                div().absolute().left(px(0.5)).top(px(0.5)).w(px(21. * level as f32 / 100.)).h(px(11.)).rounded(px(1.)).overflow_hidden().bg(fill).when(number && t.eink, |el| el.child(digits(t.base100).left(px(-0.5)).top(px(-0.5)))),
            )
    }

    /// Large buttons at the sides, with the bars: to the page before or after, or the chapter.
    fn side_buttons(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let button = |name: &'static str, label: &'static str, ask: fn() -> Ask, cx: &mut Context<Self>| {
            div().id(label).role(gpui::Role::Button).aria_label(label).occlude().size(px(80.)).flex().items_center().justify_center().cursor_pointer()
                .child(ui::presses("press", [1., 0.95], 150., TAILWIND, div().size_12().rounded_full().bg(t.base100.opacity(0.9)).raised(&t, Styled::shadow_lg).glassy(Kind::Button, &t).flex().items_center().justify_center().child(ui::icon(name, 24., t.text))))
                .on_click(cx.listener(move |this, _, _, _| this.ask(ask())))
        };
        let side = || div().absolute().top_1_2().mt(px(-40.)).flex().items_center().gap_1();
        let rtl = self.reader.as_ref().is_some_and(|r| r.rtl());
        let far = |name: &'static str, on: bool, cx: &mut Context<Self>| if on { button(name, "Next Section", || Ask::Section(1), cx) } else { button(name, "Previous Section", || Ask::Section(-1), cx) };
        let near = |name: &'static str, on: bool, cx: &mut Context<Self>| if on { button(name, "Next Page", || Ask::Turn(1), cx) } else { button(name, "Previous Page", || Ask::Turn(-1), cx) };
        div().absolute().inset_0()
            .child(side().left_2().child(far("RiArrowLeftDoubleLine", rtl, cx)).child(near("IoChevronBack", rtl, cx)))
            .child(side().right_2().child(near("IoChevronForward", !rtl, cx)).child(far("RiArrowRightDoubleLine", !rtl, cx)))
    }

    /// The button for what is done to text as it is selected, and its menu.
    fn quick_button(&self, cx: &mut Context<Self>) -> Div {
        let (t, now) = (self.theme, self.settings.annotation_quick_action.clone());
        let chosen = quick().find(|q| Some(q.0) == now.as_deref());
        let label = if chosen.is_some() { "Disable Quick Action" } else { "Enable Quick Action on Selection" };
        let size = ui::big(18.);
        let button = ui::mute_button("HighlighterBody", 0., label.into(), &t).occlude().when(chosen.is_some(), |el| el.bg(t.base300.opacity(0.5)));
        let button = match chosen {
            Some(q) if q.0 != "highlight" => button.child(ui::icon(q.2, size, t.text)),
            _ => {
                let style = &self.settings.highlight_style;
                let tip = chosen.map_or(theme::hsla(0x8f8f8f).opacity(0.5), |_| theme::highlight(self.settings.highlight_styles.get(style).map_or("yellow", |c| c)).opacity(0.8));
                button.child(div().relative().size(px(size)).child(div().absolute().inset_0().child(ui::icon("HighlighterTip", size, tip))).child(div().absolute().inset_0().child(ui::icon("HighlighterBody", size, t.text))))
            }
        };
        let open = self.menu == Some(Menu::Quick);
        div()
            .relative()
            .child(button.on_click(cx.listener(|this, _, _, cx| {
                this.menu = Some(Menu::Quick);
                cx.notify();
            })))
            .when(open, |el| {
                let mut lines: Vec<_> = quick().map(|&(name, label, icon, tip)| {
                    let on = now.as_deref() == Some(name);
                    self.pick(format!("Instant {label}"), icon, cx, move |this, _, cx| {
                        this.set(|s| s.annotation_quick_action = (!on).then(|| name.into()));
                        this.say(if on { format!("Instant {label} Disabled") } else { tip.into() }, false, cx);
                    })
                    .when(on, |el| el.bg(t.base300.opacity(0.85)))
                }).collect();
                if self.reflow_mode() != Some(true) {
                    lines.push(self.pick("Instant Draw", "PiScribbleLoop", cx, |this, _, cx| this.toggle_drawing(cx)));
                }
                el.child(ui::drop_down(Anchor::TopLeft, ui::menu(&t).bg(t.on_glass(Kind::Menu).base200).children(lines)))
            })
    }

    fn render_header(&self, chapter: bool, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let marked = r.page.as_ref().is_some_and(|p| p.bookmarked);
        let act = |name: &'static str, size: f32, label: &'static str| ui::button(name, size, label, &t).occlude();
        // A glass is enough behind them.
        let back = t.base200.opacity(if glass(Kind::Bar, &t).is_some() { 0. } else { 0.35 });
        let close = ui::round("WinClose", 24., 16., "Close Book", &t).occlude().bg(back).on_click(cx.listener(|this, _, window, cx| this.leave_book(false, window, cx)));
        // Beside another book it is only closed.
        let own = self.parallel.cell.is_none() && self.window_buttons(window).is_some();
        let turn = |name: &'static str, label: &'static str, area: gpui::WindowControlArea, does: fn(&mut Window)| {
            ui::round(name, 24., 16., label, &t).occlude().bg(back).window_control_area(area).when(!cfg!(windows), |b| b.on_click(move |_, w, _| does(w)))
        };
        let whole = window.is_maximized() || window.is_fullscreen();
        // A bar of glass floats.
        let floats = glass(Kind::Bar, &t).is_some();
        let high = if self.slim { 40. } else { 36. };
        let group = move |el: Div, button: f32| if floats { crate::glass::group(el, high, button, &t) } else { el };
        drags_window(div().id("header"))
            .occlude()
            .on_hover(cx.listener(Self::left))
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(HEADER))
            .px(px(if self.beside(window) > 0. || self.slim { 22. } else { 12. }))
            .pr_4()
            .bg(t.material.map_or(t.base100, |m| m.bar))
            .map(|el| if t.eink { el.border_b_1().border_color(t.text) } else { el.shadow_xs() })
            // Then only its groups of buttons are of glass, and the page fades out under them.
            .when(floats, |el| {
                let fade = gpui::linear_gradient(180., gpui::linear_color_stop(t.page.opacity(0.9), 0.), gpui::linear_color_stop(t.page.opacity(0.), 1.));
                el.top(px(0.)).h(px(HEADER + 16.)).pb(px(8.)).bg(fade).shadow_none()
            })
            .flex()
            .items_center()
            .when(!chapter && Self::room(window).width >= px(640.) && self.page_room(window) >= 350., |el| {
                el.child(
                    div().absolute().inset_0().when(floats, |el| el.bottom(px(8.))).flex().items_center().justify_center().child(
                        div().max_w_1_2().truncate().text_xs().line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).child(crate::ui::said(r.book.title.clone())),
                    ),
                )
            })
            .child(
                group(div(), 32.)
                    .when(!floats, |el| el.bg(t.material.map_or(t.base100, |m| m.bar)))
                    .flex()
                    .gap(px(if floats { 8. } else { 16. }))
                    .when(!self.settings.is_side_bar_visible && !self.slim, |el| el.child(self.side_button(cx).occlude()))
                    .when(!self.slim, |el| el.child(act("VscLibrary", 18., "Go to Library").on_click(cx.listener(|this, _, window, cx| this.leave_book(true, window, cx)))))
                    .child(
                        act(if marked && r.pops.is_none() { "RiBookmarkFill" } else { "RiBookmarkLine" }, 18., if marked { "Remove Bookmark" } else { "Add Bookmark" })
                            .when_some(r.pops, |el, pops| el.relative().children(pops_in(pops, marked, "RiBookmarkFill", t.text, theme::hsla(0xf44336))))
                            .on_click(cx.listener(|this, _, _, _| this.ask(Ask::Bookmark))),
                    )
                    .when(self.settings.show_instant_draw_button && self.reflow_mode() != Some(true), |el| el.child(act("PiScribbleLoop", 18., "Instant Draw").on_click(cx.listener(|this, _, _, cx| this.toggle_drawing(cx)))))
                    .when(self.settings.enable_annotation_quick_actions, |el| el.child(self.quick_button(cx).ml(px(6.)))),
            )
            .child(div().flex_1().min_w_0().when(chapter, |el| {
                let slot = r.title_slot.clone();
                el.relative().h_full().child(canvas(move |at, _, _| slot.set(at), |_, _, _, _| ()).absolute().inset_0())
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(if floats { 8. } else { 16. }))
                    .child(group(div(), 32.)
                    .flex()
                    .items_center()
                    .gap(px(if floats { 8. } else { 16. }))
                    .children(self.translate_button(cx))
                    .child(act("RiQuillPenLine", 18., "Notebook").on_click(cx.listener(|this, _, _, cx| this.toggle_notebook(cx))))
                    .child(
                        div()
                            .relative()
                            .child(self.bar_icon("MdOutlineMenu", 20., "View Options", Menu::Page, t.text, cx))
                            .when(self.menu == Some(Menu::Page), |el| el.child(ui::drop_by(6., Anchor::TopRight, self.page_menu(cx)))),
                    ))
                    .child(
                        group(div(), 24.)
                            .flex()
                            .gap_2()
                            .when(own, |el| {
                                el.child(turn("WinMin", "Minimize", gpui::WindowControlArea::Min, |w| w.minimize_window())).child(turn(
                                    if whole { "WinRestore" } else { "WinMax" },
                                    "Maximize or Restore",
                                    gpui::WindowControlArea::Max,
                                    |w| if w.is_fullscreen() { w.toggle_fullscreen() } else { w.zoom_window() },
                                ))
                            })
                            .child(close),
                    ),
            )
    }

    pub fn ask(&self, ask: Ask) {
        if let Some(r) = &self.reader {
            r.ask(ask);
        }
    }

    /// Somewhere chosen in the sidebar, which makes way unless it is pinned.
    pub fn go(&mut self, to: Ask, cx: &mut Context<Self>) {
        self.ask(to);
        let rests = self.side_rests();
        self.set(|s| s.is_side_bar_visible = rests);
        cx.notify();
    }

    /// Whether the sidebar is there by itself.
    pub fn side_rests(&self) -> bool {
        // With a book that is only just opened it isn't known yet what is in it.
        let empty = crate::mods::mods().no_empty_sidebar && self.reader.as_ref().is_none_or(|r| r.contents.is_empty());
        self.settings.is_side_bar_pinned && !self.slim && !empty
    }

    pub fn side_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let on = self.settings.is_side_bar_visible;
        ui::button(if on { "TbLayoutSidebarFilled" } else { "TbLayoutSidebar" }, 20., "Toggle Sidebar", &self.theme).on_click(cx.listener(|this, _, _, cx| {
            this.set(|s| s.is_side_bar_visible = !s.is_side_bar_visible);
            cx.notify();
        }))
    }

    /// The menu of the page: a PDF's size and pages, the sync, and the looks.
    fn page_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (t, s) = (self.theme, &self.settings);
        let r = self.reader.as_ref().expect("an open book");
        let (zoom, hover) = (r.zoom(), t.on_glass(Kind::Menu).base300);
        let round = |name: &'static str, label: &'static str, on: bool| {
            ui::button(name, 20., label, &t).size_9().rounded_full().when(on, |b| b.bg(t.base300.opacity(0.75)))
        };
        let (mode, mode_icon) = self.theme_mode();
        let set = |name, label, on: bool, cx: &mut Context<Self>, change: fn(&mut readest_core::library::Settings)| {
            round(name, label, on).on_click(cx.listener(move |this, _, _, cx| {
                this.set(change);
                cx.notify();
            }))
        };
        let (cover, themed, inverted, strip, split) = (s.keep_cover_spread, s.apply_theme_to_p_d_f, s.invert_img_color_in_dark, s.scrolled, s.split_wide_pages);
        let comic = r.book.format == "CBZ";
        let (across, trim) = (strip && s.scrolled_direction == "horizontal", if comic { s.trim_comic_margins } else { s.trim_p_d_f_margins });
        let two = s.spread_mode != "none" && !strip;
        // A strip that goes down has a fit of its own.
        fn own_fit(s: &readest_core::library::Settings) -> bool {
            s.scrolled && s.scrolled_direction != "horizontal" && !s.webtoon_mode
        }
        // One that goes sideways or has no gaps has none; and only at 100% does a page fit.
        let has_fit = !strip || own_fit(s);
        let fits = if own_fit(s) { &s.scrolled_zoom_mode } else { &s.zoom_mode }.clone();
        let fits = if has_fit && (zoom * 100.).round() == 100. { fits } else { String::new() };
        let (contrast, webtoon, locked, auto) = (s.contrast, s.webtoon_mode, s.lock_horizontal_pan, r.auto.is_some());
        let toggled = |label: &'static str, on: bool| (label, ui::check(on));
        fn zoom_mode(s: &mut readest_core::library::Settings, to: &str) {
            if own_fit(s) { s.scrolled_zoom_mode = to.into() } else { s.zoom_mode = to.into() }
        }
        let fit = |name, label, to: &'static str, cx: &mut Context<Self>| {
            let button = round(name, label, fits == to);
            if !has_fit {
                return button.opacity(0.4).cursor_default();
            }
            button.on_click(cx.listener(move |this, _, _, cx| {
                this.set(|s| zoom_mode(s, to));
                this.larger(0, cx);
                cx.notify();
            }))
        };
        ui::menu(&t)
            .bg(t.on_glass(Kind::Menu).base200)
            .when(!self.slim, |el| el.min_w(px(266.)))
            .when_some(self.reflow_mode(), |el, on| {
                el.child(self.reflow_switch(on, cx)).child(rule(&t).bg(t.on_glass(Kind::Menu).base300))
            })
            .when(r.fixed, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(round("MdZoomOut", "Zoom Out", false).on_click(cx.listener(|this, _, _, cx| this.larger(-1, cx))))
                        .child(div().id("zoom").role(gpui::Role::Button).aria_label("Reset Zoom").tooltip(ui::tip("Reset Zoom", &t)).w_1_2().h_8().flex().items_center().justify_center().rounded_md().capsule().cursor_pointer().hover(move |s| s.bg(hover))
                            .child(format!("{:.0}%", zoom * 100.)).on_click(cx.listener(|this, _, _, cx| this.larger(0, cx))))
                        .child(round("MdZoomIn", "Zoom In", false).on_click(cx.listener(|this, _, _, cx| this.larger(1, cx)))),
                )
                .child({
                    let step = |name: &'static str, label: &'static str, by: f32, can: bool, cx: &mut Context<Self>| {
                        round(name, label, false).when(!can, |el| el.opacity(0.4)).on_click(cx.listener(move |this, _, _, cx| {
                            this.set(|s| s.contrast = (s.contrast + by).clamp(50., 300.));
                            cx.notify();
                        }))
                    };
                    let last = s.last_contrast.filter(|_| contrast == 100.).map_or("Reset Contrast".into(), |l| format!("Contrast {l:.0}%"));
                    let now = div().id("contrast").role(gpui::Role::Button).aria_label("Reset Contrast").tooltip(ui::tip(last, &t)).w_1_2().h_8().flex().items_center().justify_center().gap_1().rounded_md().capsule().cursor_pointer().hover(move |s| s.bg(hover));
                    div()
                        .mt_2()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(step("MdRemove", "Decrease Contrast", -10., contrast > 50., cx))
                        .child(now.child(icon("MdContrast", 16., t.text)).child(format!("{contrast:.0}%")).on_click(cx.listener(|this, _, _, cx| {
                            this.set(|s| if s.contrast == 100. { s.contrast = s.last_contrast.unwrap_or(100.) } else { (s.last_contrast, s.contrast) = (Some(s.contrast), 100.) });
                            cx.notify();
                        })))
                        .child(step("MdAdd", "Increase Contrast", 10., contrast < 300., cx))
                })
                .child(
                    div()
                        .my_2()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(set("TbColumns1", "Single Page", !two && !strip, cx, |s| (s.spread_mode, s.scrolled, s.webtoon_mode) = ("none".into(), false, false)))
                        .child(set("TbColumns2", "Auto Spread", two, cx, |s| (s.spread_mode, s.scrolled, s.webtoon_mode) = ("auto".into(), false, false)))
                        .child(set("TbCarouselVertical", "Vertical Scrolling", strip && !across, cx, |s| (s.scrolled, s.scrolled_direction) = (true, "vertical".into())))
                        .child(set("TbCarouselHorizontal", "Horizontal Scrolling", across, cx, |s| (s.scrolled, s.scrolled_direction) = (true, "horizontal".into())))
                        .child(div().mx_2().w(px(1.)).h_6().bg(t.base300))
                        .child(fit("IoMdExpand", "Fit Page", "fit-page", cx))
                        .child(fit("TbArrowAutofitWidth", "Fit Width", "fit-width", cx))
                        .when(!strip, |el| el.child(fit("TbArrowAutofitHeight", "Fit Height", "fit-height", cx))),
                )
                .child(if two {
                    self.keeps("Separate Cover Page", ui::check(cover), cx, move |this, _, _| this.set(|s| s.keep_cover_spread = !cover))
                } else {
                    item("Separate Cover Page", ui::check(cover), &t).opacity(0.4).cursor_default()
                })
                .child({
                    let rtl = r.rtl();
                    self.pick("Right-to-Left Pages", ui::check(rtl), cx, move |this, _, _| this.set(|s| s.writing_mode = if rtl { "horizontal-tb" } else { "horizontal-rl" }.into()))
                })
                .child({
                    let (label, mark) = toggled("Lock Horizontal Panning", locked);
                    // It would leave the reader of a strip that goes sideways on one page.
                    if across {
                        item(label, mark, &t).opacity(0.4).cursor_default()
                    } else {
                        self.keeps(label, mark, cx, move |this, _, _| this.set(|s| s.lock_horizontal_pan = !locked))
                    }
                })
                .child(rule(&t).bg(t.on_glass(Kind::Menu).base300))
            })
            .when(!r.fixed, |el| {
                let scrolled = self.keeps("Scrolled Mode", ui::check(strip), cx, move |this, _, _| this.set(|s| s.scrolled = !strip));
                el.child(scrolled.child(ui::keys("Shift+J", &t)))
            })
            // ponytail: pages that turn need Readest's wipe from line to line; until then it is for strips.
            .child(if strip {
                self.pick("Auto Scroll", ui::check(auto), cx, |this, _, _| this.toggle_auto()).child(ui::keys("Shift+A", &t))
            } else {
                item("Auto Scroll", "", &t).opacity(0.4).cursor_default().child(ui::keys("Shift+A", &t))
            })
            .when(r.fixed && !comic, |el| {
                el.child(self.keeps("Apply Theme Colors", ui::check(themed), cx, move |this, _, _| this.set(|s| s.apply_theme_to_p_d_f = !themed)))
            })
            .when(crate::mods::mods().invert_in_menu, |el| {
                let (label, mark) = toggled("Invert Image In Dark Mode", inverted);
                el.child(match t.dark {
                    true => self.keeps(label, mark, cx, move |this, _, _| this.set(|s| s.invert_img_color_in_dark = !inverted)).into_any_element(),
                    false => item(label, mark, &t).opacity(0.4).cursor_default().into_any_element(),
                })
            })
            .child(rule(&t).bg(t.on_glass(Kind::Menu).base300))
            .when(!r.fixed, |el| {
                el.child(self.pick("Paragraph Mode", "", cx, |this, _, cx| this.toggle_paragraph(cx)).child(ui::keys("Shift+P", &t)))
                    .child(self.pick("Speed Reading Mode", "", cx, |this, _, cx| this.speed_read(cx)).child(ui::keys("Shift+V", &t)))
                    .when(!hides("Paragraph Mode"), |el| el.child(rule(&t).bg(t.on_glass(Kind::Menu).base300)))
            })
            .when(r.fixed && !across, |el| {
                let (label, mark) = toggled("Split Wide Pages", split);
                el.child(self.keeps(label, mark, cx, move |this, _, _| this.set(|s| s.split_wide_pages = !split)))
            })
            .when(r.fixed, |el| {
                let (label, mark) = toggled("Webtoon Mode", webtoon);
                el.child(self.keeps(label, mark, cx, move |this, _, cx| {
                    this.set(|s| {
                        if !webtoon && !s.scrolled {
                            (s.scrolled, s.scrolled_direction) = (true, "vertical".into());
                        }
                        s.webtoon_mode = !webtoon;
                    });
                    if !webtoon {
                        this.larger(0, cx);
                    }
                }))
                .child({
                    let (label, mark) = toggled("Trim White Margins", trim);
                    self.keeps(label, mark, cx, move |this, _, _| this.set(|s| if comic { s.trim_comic_margins = !trim } else { s.trim_p_d_f_margins = !trim })).min_h_11()
                })
                .when(!comic, |el| el.child(self.pick("Speed Reading Mode", "", cx, |this, _, cx| this.speed_read(cx)).child(ui::keys("Shift+V", &t))))
                .child(rule(&t).bg(t.on_glass(Kind::Menu).base300))
            })
            .child(div().flex().items_center().child(div().flex_1().min_w_0().child(if self.account.is_some() {
                self.pick_sync(cx, |this, _, _| {
                    this.sync.ask(Do::Book(this.reader.as_ref().map(|r| r.book.hash.clone()).unwrap_or_default()));
                    this.sync.ask(Do::Library);
                })
            } else {
                div().child(self.pick("Sign in to Sync", "MdSyncProblem", cx, |this, window, cx| this.sign_in(window, cx)))
            })).child(
                div().id("Sync Info").role(gpui::Role::Button).aria_label("Sync Info").tooltip(ui::tip("Sync Info", &t)).mx_1().px_2().h_8().flex().items_center().rounded_md().capsule().cursor_pointer().hover(move |s| s.bg(t.base300)).child(ui::icon("MdInfoOutline", 16., t.faint(0.7))).on_click(cx.listener(|this, _, _, cx| this.show_sync_info(cx))),
            ))
            .child(rule(&t).bg(t.on_glass(Kind::Menu).base300))
            .when(!crate::phone(), |el| el.child(self.pick("Fullscreen", "", cx, |_, window, _| window.toggle_fullscreen()).child(ui::keys("F11", &t))))
            .child(item(mode, mode_icon, &t).on_click(cx.listener(|this, _, _, cx| {
                this.next_theme_mode();
                cx.notify();
            })))
            .child(self.pick("Reading Statistics", "PiChartBar", cx, |this, _, cx| this.open_stats(None, cx)))
            .child(self.pick("Vocabulary", "PiCardsThree", cx, |this, window, cx| this.show_vocabulary(window, cx)))
            .child(self.pick("Settings", "PiGear", cx, |this, _, cx| this.open_settings(cx)).child(ui::keys("Shift+F", &t)))
            .when(!hides("Share Book"), |el| el.child(rule(&t).bg(t.on_glass(Kind::Menu).base300)))
            .child(self.pick("Share Book", "IoShareOutline", cx, |this, window, cx| {
                let hash = this.reader.as_ref().map(|r| r.book.hash.clone()).unwrap_or_default();
                this.share_book(&hash, window, cx);
            }))
    }

    /// How wide the pages' part of the window is.
    fn page_room(&self, window: &Window) -> f32 {
        self.parallel.cell.map_or_else(|| f32::from(Self::room(window).width) - self.beside(window) - self.beside_end(window), |c| c.at.size.width.into())
    }

    /// What a button of the footer asks.
    pub fn press_footer(&mut self, ask: Ask) {
        if let Some(r) = &mut self.reader {
            if matches!(ask, Ask::Back | Ask::Forward) {
                r.way = None;
            }
            r.ask(ask);
        }
    }

    fn render_footer(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let (back, forward) = r.page.as_ref().map_or((false, false), |p| (p.back.is_some(), p.can_go_forward));
        let act = |name: &'static str, label: &'static str, on: bool, ask: fn() -> Ask, cx: &mut Context<Self>| {
            let el = ui::button(name, 20., label, &t);
            if on { el.on_click(cx.listener(move |this, _, _, _| this.press_footer(ask()))) } else { el.opacity(0.5).cursor_default() }
        };
        let rtl = r.rtl();
        // The buttons at the page's sides do that already, where they are.
        let turns = !self.settings.show_pagination_buttons;
        let far = |name: &'static str, on: bool, cx: &mut Context<Self>| if on { act(name, "Next Section", true, || Ask::Section(1), cx) } else { act(name, "Previous Section", true, || Ask::Section(-1), cx) };
        let near = |name: &'static str, on: bool, cx: &mut Context<Self>| if on { act(name, "Next Page", true, || Ask::Turn(1), cx) } else { act(name, "Previous Page", true, || Ask::Turn(-1), cx) };
        div()
            .id("footer")
            .occlude()
            .on_hover(cx.listener(Self::left))
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(FOOTER))
            .px_4()
            .bg(t.material.map_or(t.base100, |m| m.bar))
            .map(|el| if t.eink { el.border_t_1().border_color(t.text) } else { el.shadow_xs() })
            // One of glass floats, and so do Material's.
            .when(crate::glass::afloat(&t), |el| el.bottom(px(8.)).left(px(10.)).right(px(10.)).rounded_full().when(t.material.is_some(), Styled::shadow_lg).glassy(Kind::Bar, &t))
            .overflow_x_scroll()
            .flex()
            .items_center()
            .gap_4()
            .when(turns, |el| el.child(far("RiArrowLeftDoubleLine", rtl, cx)).child(near("RiArrowLeftSLine", rtl, cx)))
            .child(act("RiArrowGoBackLine", "Go Back", back, || Ask::Back, cx))
            .child(act("RiArrowGoForwardLine", "Go Forward", forward, || Ask::Forward, cx))
            .child(div().mx_2().flex_none().text_sm().line_height(px(20.)).child(self.page_number(false, cx)))
            .child(self.render_slider(cx))
            .child(match self.cover_slot(34., cx) {
                Some(slot) => slot,
                None => ui::mute_button("FaHeadphones", 20., "Speak".into(), &Theme { text: if r.listening.heard.is_some() { t.blue() } else { t.text }, ..t }).tooltip(ui::tip("Speak", &t)).on_click(cx.listener(|this, _, _, cx| this.speak(false, cx))).into_any_element(),
            })
            .when(turns, |el| el.child(near("RiArrowRightSLine", !rtl, cx)).child(far("RiArrowRightDoubleLine", !rtl, cx)))
    }

    /// Where the book is, in the words that the reader chose for it, or as a page of so many: a press makes that a field
    /// to type a page in. While the slider is moved it is where that would lead.
    pub fn page_number(&self, pages: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let Some(page) = &r.page else { return div().into_any_element() };
        let (all, at) = (page.numbers, r.slide.map(f64::from));
        let number = at.map_or(page.number, |at| ((at * all as f64).ceil() as u64).clamp(1, all.max(1)));
        let (text, widest) = match (self.settings.progress_style.as_str(), &page.printed) {
            ("reference", Some((label, of))) => (format!("{label} / {of}"), format!("{of} / {of}")),
            (style, _) if pages || style == "fraction" => (format!("{number} / {all}"), format!("{all} / {all}")),
            _ if number >= all => ("100%".into(), "100%".into()),
            _ => (format!("{:.0}%", (at.unwrap_or(page.progress) * 100.).min(99.)), "100%".into()),
        };
        let widest = if text.len() > widest.len() { text.clone() } else { widest };
        let over = || div().absolute().inset_0().flex().items_center();
        let (hover, on) = (t.faint(0.1), r.number.is_some());
        // As wide as the last page needs it, so that nothing beside it moves.
        let el = div().id("Go to Page").font_features(gpui::FontFeatures(Arc::new(vec![("tnum".into(), 1)]))).role(gpui::Role::Button).aria_label("Go to Page").relative().px_1().py(px(2.)).rounded_md().capsule().whitespace_nowrap().child(div().invisible().child(widest));
        match &r.number {
            Some(field) => el.bg(hover).lined(&t).child(over().px_1().child(field.clone())),
            None => el.cursor_pointer().hover(move |s| s.bg(hover)).fades_in(t, 150.).tooltip(ui::tip("Go to Page", &t)).child(over().justify_center().child(text)).on_click(cx.listener(|this, _, window, cx| this.type_number(window, cx))),
        }
        .when(on, |el| el.cursor_text())
        .into_any_element()
    }

    fn type_number(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(page) = self.reader.as_ref().and_then(|r| r.page.clone()) else { return };
        let (now, all) = match &page.printed {
            Some((label, of)) if self.settings.progress_style == "reference" => (label.clone(), *of),
            _ => (page.number.to_string(), page.numbers),
        };
        let was = format!("{now} / {all}");
        let field = cx.new(|cx| {
            let mut f = Field::new("", cx);
            f.set(was.clone(), cx);
            f.select(0..now.len());
            f
        });
        // Typed over the page's number, with the rest left there or not.
        let go = move |this: &Self, text: &str| {
            let page = text.split('/').next().unwrap_or_default().trim().parse::<u64>();
            if let Some(n) = page.ok().filter(|n| *n > 0 && text != was) {
                this.ask(Ask::Number(n.min(all)));
            }
        };
        let end = |this: &mut Self| this.reader.as_mut().and_then(|r| r.number.take());
        let typed = go.clone();
        cx.subscribe_in(&field, window, move |this, field, event: &Typed, window, cx| {
            if matches!(event, Typed::Changed) {
                return;
            }
            // Before the focus leaves it, which would take it for typed, too.
            end(this);
            if let Typed::Enter = event {
                typed(this, field.read(cx).text());
            }
            this.focus.focus(window, cx);
            cx.notify();
        })
        .detach();
        field.focus_handle(cx).focus(window, cx);
        cx.on_blur(&field.focus_handle(cx), window, move |this, _, cx| {
            if let Some(field) = end(this) {
                go(this, field.read(cx).text());
            }
            cx.notify();
        })
        .detach();
        if let Some(r) = &mut self.reader {
            r.number = Some(field);
        }
        cx.notify();
    }

    fn render_slider(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let at = r.slide.unwrap_or_else(|| r.page.as_ref().map_or(0., |p| p.progress as f32));
        let app = cx.entity();
        let marks = r.track_marks(at);
        // A browser's range input, which Readest's is.
        let blue = theme::hsla(if t.dark { 0x99c8ff } else { 0x0075ff });
        let (apple, held) = (glass(Kind::Button, &t).is_some(), r.slide.is_some());
        let (track, line) = if t.dark { (theme::hsla(0x3b3b3b), theme::hsla(0x858585)) } else { (theme::hsla(0xefefef), theme::hsla(0xb2b2b2)) };
        div().id("slider").role(gpui::Role::Slider).aria_label("Jump to Location").aria_numeric_value(f64::from(at)).flex_1().h(px(if t.material.is_some() { 32. } else if apple { 26. } else { 16. })).mx_2().cursor_pointer().child(
            canvas(
                // What lies over it is pressed instead.
                |b, window, _| window.insert_hitbox(b, gpui::HitboxBehavior::Normal),
                move |b, hit, window, cx| {
                    if let Some(m) = &t.material {
                        crate::material::paint_slider(b, at, held, &t, m, window);
                    } else if apple {
                        ui::paint_apple_slider(b, at, held, &t, window, cx);
                    } else {
                        let bar = Bounds::new(b.origin + point(px(0.), px(4.)), size(b.size.width, px(8.)));
                        window.paint_quad(fill(bar, track).corner_radii(px(4.)).border_widths(px(1.)).border_color(line));
                        let x = (b.size.width - px(16.)) * at;
                        window.paint_quad(fill(Bounds::new(bar.origin, size(x + px(8.), px(8.))), blue).corner_radii(px(4.)));
                        window.paint_quad(fill(Bounds::new(b.origin + point(x, px(0.)), size(px(16.), px(16.))), blue).corner_radii(px(8.)));
                    }
                    let pad = px(if !marks.precise() { 8. } else if t.material.is_some() { 2. } else if apple { 18.6 } else { 8. });
                    marks.paint(b, pad, &t, window);
                    let width = (b.size.width - pad * 2.).max(px(1.));
                    ui::follow_track("slider", hit.clone(), false, window, cx, move |p, done, _, cx| {
                        let to = ((p.x - b.left() - pad) / width).clamp(0., 1.);
                        app.update(cx, |this, cx| {
                            if let Some(r) = &mut this.reader {
                                r.scrub_to(to, f32::from(width), done);
                            }
                            cx.notify();
                        });
                    });
                },
            )
            .size_full(),
        )
        .relative()
    }

    /// After a jump: the way back.
    /// Takes the way back away after a while.
    fn soon(cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(15)).await;
            let _ = this.update(cx, |this, cx| {
                if let Some(r) = &mut this.reader {
                    r.way = None;
                }
                cx.notify();
            });
        })
    }

    /// The way back from a jump; once taken, the way on again.
    fn render_way_back(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let t = self.theme;
        let r = self.reader.as_ref()?;
        let way = r.way.as_ref().filter(|_| r.slide.is_none() && !self.pulls.is_held())?;
        // A chapter's name says nothing when the jump stayed in it.
        let chapter = if way.from == way.to { String::new() } else { r.chapter(if way.forward { way.to } else { way.from }) };
        let label = if way.forward { "Go Forward" } else { "Go Back" };
        let label = if chapter.is_empty() { label.to_owned() } else { format!("{label} · {chapter}") };
        let s = &self.settings;
        let line = if s.show_footer { s.margin_bottom_px } else { 0. };
        let go = cx.listener(|this, _, _, cx| {
            let until = Self::soon(cx);
            if let Some(r) = &mut this.reader
                && let Some(way) = &mut r.way
            {
                let ask = if way.forward { Ask::Forward } else { Ask::Back };
                (way.forward, way._until) = (!way.forward, until);
                r.ask(ask);
            }
            cx.notify();
        });
        let close = cx.listener(|this, _, _, cx| {
            if let Some(r) = &mut this.reader {
                r.way = None;
            }
            cx.notify();
        });
        let moves = motion::redux().is_some();
        // The words push each other out, and what is around them goes along with how long they are.
        let most = (f32::from(self.room.width) - 130.).clamp(80., 420.);
        let words = div().relative().min_w_0().max_w(px(most)).truncate().child(label);
        let words = if moves {
            let (wide, said) = (way.wide.clone(), way.wide.get().map(|w| w.now().0));
            // Measure the destination independently of the current animated width.
            let words = words.flex_none().child(gpui::canvas(move |b, window, _| {
                if Way::measure(&wide, f32::from(b.size.width)) {
                    window.request_animation_frame();
                }
            }, |_, _, _, _| ()).absolute().inset_0());
            let words = ui::moves(("way", way.forward as usize), ui::How::Beside(if way.forward { 1. } else { -1. }), motion::PAGE, words);
            div().flex().min_w_0().overflow_hidden().when_some(said, |el, w| el.w(px(w))).child(words)
        } else {
            words
        };
        Some(ui::moves(
            "way back pill", ui::How::Rises(1.), motion::DIALOG,
            div().absolute().left_0().right_0().bottom(px(line + 56.).max(px(if self.phone && r.shown.is_on() { crate::slim::BAR + 24. } else { 0. }))).flex().justify_center().px_4().child(
                div()
                    .occlude()
                    .h_12()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .rounded_full()
                    .pr_2()
                    .bg(t.base200)
                    .font_weight(FontWeight::SEMIBOLD)
                    .raised(&t, Styled::shadow_lg)
                    .glassy(Kind::Bar, &t)
                    .child(div().id("way back").min_w_0().pl_5().pr_3().h_full().flex().items_center().cursor_pointer().child(words).on_click(go))
                    .child(ui::mute_button("MdClose", 18., "Close".into(), &t).ml(px(6.)).size_8().flex_none().rounded_full().hover(move |s| s.bg(t.base300)).on_click(close)),
            ),
        ))
    }

    pub fn show_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reader {
            r.side.show(tab, cx);
        }
        self.set(|s| s.is_side_bar_visible = true);
        self.parallel.takes = true;
    }

    pub fn show_about(&mut self) {
        self.dialog = Some(Dialog::About);
    }
}
