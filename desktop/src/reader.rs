//! An open book: its page, Readest's bars over it, and what keys, clicks and menus do in it.

use crate::{
    aloud::Listening,
    motion::{Fade, NOTCH, Roll},
    Menu, Readest,
    dialogs::Dialog,
    drags_window,
    field::{Field, Typed},
    sidebar::{Side, Tab},
    theme::{self, Theme, bytes},
    ui::{self, Raised, icon, item, rule, shadow},
};
use futures::{StreamExt, channel::mpsc as news};
use gpui::{
    Anchor, Bounds, ClipboardItem, Context, CursorStyle, Div, Entity, Focusable, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage, ScrollDelta, ScrollEvent, SharedString, Stateful, Task,
    Window, canvas, div, fill, point, prelude::*, px, size,
};
use readest_core::{
    epub::TocItem,
    library::{Book, Note, Settings, lock},
    reader::{self, Ask, Page, Popup, Selection, Shown, Tell, Under},
    section::Image,
    style::{Geometry, PageStyle},
    sync::Do,
};
use std::{
    cell::Cell,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

const HEADER: f32 = 44.;
pub const FOOTER: f32 = 52.;

pub type Shot = Page<Arc<RenderImage>>;

/// What `Back` and `Forward` lead to: contents entries.
struct Way {
    from: Option<usize>,
    to: Option<usize>,
    forward: bool,
    _until: Task<()>,
}

pub struct Reader {
    pub book: Book,
    pub path: PathBuf,
    asks: mpsc::Sender<Ask>,
    pub contents: Arc<Vec<TocItem>>,
    pub numbers: Arc<Vec<u64>>,
    /// A PDF: pages of a fixed size.
    pub fixed: bool,
    pub notes: Arc<Vec<Note>>,
    pub page: Option<Arc<Shot>>,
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
    /// Where a press began, and whether it became a drag.
    press: Option<((f32, f32), bool)>,
    /// Where a hand that drags the page last was.
    hand: Option<(f32, f32)>,
    wheel: (f32, Option<Instant>),
    /// How far the wheel is still to move the strip, and when it last did: it glides, as in a browser.
    glide: Roll,
    /// The bars, as they fade in and out.
    shown: Fade,
    /// The bars show while the pointer is where they are, or after a click in the middle.
    near: bool,
    pub bars: bool,
    hint: Option<(SharedString, Task<()>)>,
    /// The way back from a jump, and then on again, offered for a while.
    way: Option<Way>,
    slide: Option<f32>,
    number: Option<Entity<Field>>,
    pub side: Side,
    /// While the reader draws.
    pub listening: Listening,
    pub drawing: Option<crate::drawing::Drawing>,
    pub negatives: crate::page::Negatives,
    _news: Task<()>,
}

/// A page's pixels as GPUI wants them: BGRA, not premultiplied.
fn picture(image: Image) -> Arc<RenderImage> {
    let mut pixels = image.pixels;
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        let a = u32::from(p[3]);
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = (u32::from(*c) * 255 / a).min(255) as u8;
            }
        }
    }
    let buffer = image::RgbaImage::from_raw(image.width, image.height, pixels).expect("a page's pixels");
    Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buffer)]))
}

impl Reader {
    pub fn open(app: &Readest, book: Book, window: &mut Window, cx: &mut Context<Readest>) -> Result<Self, String> {
        let (path, open) = {
            let mut library = lock(&app.library);
            (library.book_path(&book), library.open_book(&book.hash)?)
        };
        let style = app.page_style(window);
        let (sender, mut told) = news::unbounded();
        let asks = reader::open(path.clone(), open, style.clone(), picture, move |t| drop(sender.unbounded_send(t)));
        app.sync.ask(Do::Opened(book.hash.clone(), asks.clone()));
        let news = cx.spawn_in(window, async move |this, cx| {
            while let Some(tell) = told.next().await {
                if this.update_in(cx, |this, window, cx| this.told(tell, window, cx)).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            book, path, asks, contents: Arc::default(), numbers: Arc::default(), fixed: false, notes: Arc::default(), page: None, style, under: Under::Nothing, reached: None,
            area: Rc::default(), selection: None, chosen: None, reading: false, silent: false, writing: None, press: None, hand: None, wheel: (0., None), glide: Roll::default(), shown: Fade::new(300.), near: false,
            bars: false, hint: None, way: None, slide: None, number: None, side: Side::new(window, cx), listening: Listening::new(cx), drawing: None, negatives: Default::default(), _news: news,
        })
    }

    /// Lets go of the book's thread, which then saves and ends, and hears no more of it.
    pub fn end(&mut self) {
        self.asks = mpsc::channel().0;
        self._news = Task::ready(());
    }

    /// Whether there is more of the page than the window shows, for a hand to drag into view.
    fn roams(&self) -> bool {
        let Some(page) = self.page.as_ref().filter(|_| self.note().is_none()) else { return false };
        let out = |t: &readest_core::reader::Tile<_>| {
            let r = &t.rect;
            r.x < -1. || r.y < -1. || r.x + r.width > self.style.width + 1. || r.y + r.height > self.style.height + 1.
        };
        page.strip.is_some() || self.fixed && page.tiles.iter().any(out)
    }

    pub fn hide_bars(&mut self) {
        (self.near, self.bars) = (false, false);
    }

    pub fn ask(&self, ask: Ask) {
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
        (self.chosen, self.reading, self.writing) = (None, false, None);
        if self.selection.take().is_some() {
            self.ask(Ask::Deselect);
        }
    }

    fn at(&self, p: Point<Pixels>) -> (f32, f32) {
        let o = self.area.get().origin;
        (f32::from(p.x - o.x), f32::from(p.y - o.y))
    }

    pub fn chapter(&self, i: Option<usize>) -> String {
        i.and_then(|i| self.contents.get(i)).map(|c| c.label.clone()).unwrap_or_default()
    }
}

impl Readest {
    /// How wide the sidebar is beside the page; one that isn't pinned is over it.
    pub fn beside(&self) -> f32 {
        let s = &self.settings;
        if s.is_side_bar_visible && s.is_side_bar_pinned { s.side_bar_width } else { 0. }
    }

    pub fn page_style(&self, window: &Window) -> PageStyle {
        let room = Self::room(window);
        let t = Theme::of(&self.settings, window);
        let mut settings = Settings { replicas: Default::default(), synced_at: 0, last_synced_at_books: 0, ..self.settings.clone() };
        if self.reader.as_ref().is_some_and(|r| r.drawing.is_some()) {
            // The text makes room for the tools.
            settings.margin_bottom_px = settings.margin_bottom_px.max(FOOTER + 8.);
        }
        if settings.tts_player_style == "minimal" && self.listens().is_some() {
            // That card stays, so the text keeps clear of it.
            settings.margin_bottom_px = if settings.show_footer { settings.margin_bottom_px.max(16.) } else { 16. } + 56.;
        }
        PageStyle {
            width: (f32::from(room.width) - self.beside()).max(120.),
            // A PDF's page is whole above the tools.
            height: (f32::from(room.height) - if self.reader.as_ref().is_some_and(|r| r.drawing.is_some() && r.fixed) { FOOTER } else { 0. }).max(120.),
            scale: window.scale_factor(),
            paper: bytes(t.paper),
            ink: bytes(t.ink),
            link: bytes(t.link),
            dark: t.dark,
            // What is of the library is not the page's to be laid out anew for.
            settings,
        }
    }

    fn told(&mut self, tell: Tell<Arc<RenderImage>>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        match tell {
            Tell::Opened { contents, fixed } => {
                r.side.list.reset(contents.len());
                (r.contents, r.fixed) = (Arc::new(contents), fixed);
            }
            Tell::Numbers(numbers) => r.numbers = Arc::new(numbers),
            Tell::Page(page) => {
                crate::times::arrived();
                let here = r.page.as_ref().map(|p| (p.contents, p.number));
                if here != Some((page.contents, page.number)) {
                    r.side.turned(page.contents, here.is_none_or(|h| h.0 != page.contents));
                }
                if page.jumps > r.page.as_ref().map_or(0, |p| p.jumps) && let Some(from) = page.back {
                    r.way = Some(Way { from, to: page.contents, forward: false, _until: Self::soon(cx) });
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
                let kept = |id: &gpui::ImageId| page.tiles.iter().chain(page.note.iter().flat_map(|n| &n.tiles)).any(|t| t.image.id == *id);
                r.negatives.borrow_mut().retain(|id, _| kept(id));
                r.listening.spoken = page.spoken.clone();
                r.page = Some(Arc::from(page));
                if r.chosen.is_some() && r.shown().is_none() {
                    (r.chosen, r.reading, r.writing) = (None, false, None);
                }
            }
            Tell::Selection(selection) => {
                if selection.is_some() {
                    (r.chosen, r.reading, r.writing) = (None, false, None);
                }
                r.selection = selection;
            }
            Tell::Spoken(rects) => r.listening.spoken = rects,
            Tell::Aloud(heard) => {
                let over = heard.is_none();
                r.listening.hears(heard);
                if over && matches!(self.dialog, Some(Dialog::Listen(_))) {
                    self.close_dialog(window, cx);
                }
            }
            Tell::Highlight(_) if std::mem::take(&mut r.silent) => {}
            Tell::Highlight(id) => (r.chosen, r.reading, r.writing) = (Some(id), false, None),
            Tell::Blank(x) => self.clicked(x),
            Tell::Under(under) => r.under = under,
            Tell::Web(url) => cx.open_url(&url),
            Tell::Notes(notes) => {
                r.notes = Arc::new(notes);
                r.side.noted();
            }
            Tell::Moved(at, of) => {
                let hash = r.book.hash.clone();
                r.book.progress = Some((at, of));
                lock(&self.library).read(&hash, (at, of));
                self.shelf.stale = true;
                self.sync.ask(Do::Changed);
            }
            Tell::Synced => {
                let gone = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs(2)).await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(r) = &mut this.reader {
                            r.hint = None;
                        }
                        cx.notify();
                    });
                });
                r.hint = Some(("Reading Progress Synced".into(), gone));
            }
            Tell::Failed(e) => {
                // One that never showed a page didn't open: back to the shelf.
                if r.page.is_none() {
                    self.close_book();
                    self.focus.focus(window, cx);
                }
                self.say(e, true, cx);
            }
        }
        cx.notify();
    }

    /// A click on the page itself: the sides turn it, the middle shows the bars.
    fn clicked(&mut self, x: f32) {
        let s = self.settings.clone();
        let Some(r) = &mut self.reader else { return };
        let across = x / r.style.width;
        if s.disable_click || (0.375..=0.625).contains(&across) {
            r.bars = !r.bars;
        } else if r.bars {
            r.bars = false;
        } else {
            r.ask(Ask::Turn(if s.fullscreen_click_area || (across > 0.5) != s.swap_click_area { 1 } else { -1 }));
        }
    }

    pub fn reader_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if !self.focus.is_focused(window) {
            return;
        }
        crate::times::asked();
        if self.reader.as_ref().is_some_and(|r| r.drawing.is_some()) && self.drawing_key(event, cx) {
            return;
        }
        let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        let (command, shift, alt) = (m.secondary(cx), m.shift, m.alt);
        let Some(r) = &mut self.reader else { return };
        let (some, any) = (r.selection.is_some(), r.selection.is_some() || r.chosen.is_some());
        // A PDF larger than the window is moved over first.
        let strip = r.style.settings.scrolled;
        let tall = r.fixed && !strip && r.page.as_ref().is_some_and(|p| p.tiles.iter().any(|t| t.rect.height > r.style.height + 1.));
        match key {
            "left" | "up" if alt => r.ask(Ask::Section(-1)),
            "right" | "down" if alt => r.ask(Ask::Section(1)),
            "up" | "k" if tall && !shift && !command => r.ask(Ask::Scroll(0., -80.)),
            "down" | "j" if tall && !shift && !command => r.ask(Ask::Scroll(0., 80.)),
            "f" if command => {
                if some {
                    self.search_selection(window, cx);
                } else {
                    self.show_search(window, cx);
                }
            }
            "f" if shift => self.open_settings(cx),
            "h" if command && some => self.highlight("highlight", cx),
            "u" if command && some => self.highlight("underline", cx),
            "n" if command && any => self.write_note(window, cx),
            "c" if command => self.copy(cx),
            "y" if any => self.copy(cx),
            "b" if command => r.ask(Ask::Bookmark),
            "w" if command => self.close_book(),
            "=" | "+" if command || shift => self.larger(1),
            "-" | "_" if command || shift => self.larger(-1),
            "0" if command => self.larger(0),
            "r" if some => self.speak(true, cx),
            "]" | "[" if r.listening.heard.is_some() => r.ask(Ask::Aloud(readest_core::reader::Aloud::Step { on: key == "]", sentence: true })),
            "}" | "{" if r.listening.heard.is_some() => r.ask(Ask::Aloud(readest_core::reader::Aloud::Step { on: key == "}", sentence: false })),
            _ if command => {}
            "j" if shift => self.set(|s| s.scrolled = !s.scrolled),
            "d" if strip => r.ask(Ask::Scroll(0., r.style.height / 2.)),
            "u" if strip => r.ask(Ask::Scroll(0., -r.style.height / 2.)),
            "h" | "l" if shift => {
                r.way = None;
                r.ask(if key == "h" { Ask::Back } else { Ask::Forward });
            }
            "right" | "down" | "pagedown" | "l" | "j" => r.ask(Ask::Turn(1)),
            "left" | "up" | "pageup" | "h" | "k" => r.ask(Ask::Turn(-1)),
            "space" if r.listening.heard.is_some() && !shift => r.ask(Ask::Aloud(readest_core::reader::Aloud::Toggle)),
            "space" => r.ask(Ask::Turn(if shift { -1 } else { 1 })),
            "home" => r.ask(Ask::Fraction(0.)),
            "end" => r.ask(Ask::Fraction(1.)),
            "t" => self.speak(false, cx),
            "s" => self.set(|s| s.is_side_bar_visible = !s.is_side_bar_visible),
            "enter" => r.bars = !r.bars,
            "escape" if any => r.close_popups(),
            "escape" if r.note().is_some() => r.ask(Ask::CloseNote),
            "escape" if r.bars => r.bars = false,
            "escape" if self.settings.is_side_bar_visible && !self.settings.is_side_bar_pinned => self.set(|s| s.is_side_bar_visible = false),
            _ => {}
        }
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
    pub fn larger(&mut self, by: i32) {
        let Some(r) = &self.reader else { return };
        if r.fixed {
            let zoom = r.page.as_ref().map_or(1., |p| p.zoom);
            r.ask(Ask::Zoom(if by == 0 { 1. } else { ((zoom + 0.1 * by as f32) * 10.).round() / 10. }));
        } else {
            self.set(|s| {
                let to = if by == 0 { 16. } else { s.default_font_size + by as f32 };
                s.default_font_size = to.clamp(s.minimum_font_size, 120.);
            });
        }
    }

    pub fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        if let Some(text) = r.selection.as_ref().map(|s| s.text.clone()).or(r.shown().map(|h| h.text.clone())) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            r.close_popups();
            self.say("Copied to clipboard", false, cx);
        }
    }

    fn press(&mut self, e: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
        let Some(r) = &mut self.reader else { return };
        let at = r.at(e.position);
        if r.drawing.is_some() {
            return self.draw_from(at, cx);
        }
        if r.note().is_some_and(|n| !n.frame.contains(at.0, at.1)) {
            // Beside a note is where to press to be done with it.
            r.press = None;
            r.close_popups();
            r.ask(Ask::CloseNote);
        } else if e.click_count == 2 {
            r.press = None;
            r.ask(Ask::SelectWord(at.0, at.1));
        } else {
            r.press = Some((at, false));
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

    fn moved(&mut self, e: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let to = r.at(e.position);
        if let Some(from) = r.hand {
            // Let go of outside of the window.
            r.hand = e.pressed_button.is_some().then_some(to);
            if r.hand.is_some() {
                r.ask(Ask::Scroll(from.0 - to.0, from.1 - to.1));
            }
            return cx.notify();
        }
        if r.drawing.is_some() {
            r.near = false;
            // Let go of outside of the window.
            return if e.pressed_button == Some(MouseButton::Left) { self.draw_to(to, cx) } else { self.draw_done(cx) };
        }
        let near = r.press.is_none() && (to.1 < HEADER || to.1 > r.style.height - FOOTER);
        if near != r.near {
            r.near = near;
            cx.notify();
        }
        if r.press.is_none() {
            r.ask(Ask::Point(to.0, to.1));
        }
        let Some((from, dragging)) = &mut r.press else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            r.press = None;
            return;
        }
        *dragging |= (from.0 - to.0).hypot(from.1 - to.1) > 4.;
        if *dragging {
            let from = *from;
            if r.fixed && r.selection.is_none() && r.under == Under::Nothing && r.roams() {
                // Not on text: this drags the page.
                (r.hand, r.press) = (Some(to), None);
                r.ask(Ask::Scroll(from.0 - to.0, from.1 - to.1));
                return cx.notify();
            }
            r.ask(Ask::Select { from, to });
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

    fn release(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        if r.hand.take().is_some() {
            return cx.notify();
        }
        if r.drawing.is_some() {
            return self.draw_done(cx);
        }
        if let Some((at, false)) = r.press.take() {
            if r.selection.is_some() || r.chosen.is_some() {
                r.close_popups();
            } else {
                r.ask(Ask::Tap(at.0, at.1));
            }
        }
        cx.notify();
    }

    fn wheel(&mut self, e: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let command = e.modifiers.secondary(cx);
        let Some(r) = &mut self.reader else { return };
        let (x, y) = match e.delta {
            ScrollDelta::Lines(d) => (d.x * NOTCH, d.y * NOTCH),
            ScrollDelta::Pixels(d) => (f32::from(d.x), f32::from(d.y)),
        };
        let on_note = r.note().map(|n| n.frame.contains(r.at(e.position).0, r.at(e.position).1));
        if on_note == Some(false) {
            return;
        }
        if on_note == Some(true) || r.style.settings.scrolled && !command {
            r.close_popups();
            if e.delta.precise() {
                r.ask(if on_note.is_some() { Ask::ScrollNote(-y) } else { Ask::Scroll(-x, -y) });
            } else {
                r.glide.push(-y);
                cx.notify();
            }
            return;
        }
        // Over a PDF larger than the window it moves that, until its end.
        let page = r.page.clone();
        let edge = |back: bool| {
            let tiles = || page.iter().flat_map(|p| &p.tiles);
            if back { tiles().all(|t| t.rect.y >= -1.) } else { tiles().all(|t| t.rect.y + t.rect.height <= r.style.height + 1.) }
        };
        if r.fixed && !command && !edge(y > 0.) {
            r.wheel = (0., Some(Instant::now()));
            return r.ask(Ask::Scroll(-x, -y));
        }
        // A touchpad sends a stream: one page per 40 px, and no more than eight pages a second.
        let by = x + y;
        let (sum, last) = &mut r.wheel;
        *sum = if sum.signum() == by.signum() { *sum + by } else { by };
        if sum.abs() >= 40. && last.is_none_or(|l| l.elapsed() > Duration::from_millis(120)) {
            let on = *sum < 0.;
            (*sum, *last) = (0., Some(Instant::now()));
            if command {
                self.larger(if on { -1 } else { 1 });
            } else {
                r.ask(Ask::Turn(if on { 1 } else { -1 }));
            }
        }
    }

    pub fn render_reader(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let style = self.page_style(window);
        let t = self.theme;
        let r = self.reader.as_mut().expect("an open book");
        if style != r.style {
            r.style = style.clone();
            r.ask(Ask::Style(Box::new(style)));
        }
        if r.glide.rolls() {
            let step = r.glide.step();
            r.ask(if r.note().is_some() { Ask::ScrollNote(step) } else { Ask::Scroll(0., step) });
            window.request_animation_frame();
        }
        let r = self.reader.as_ref().expect("an open book");
        let menu = matches!(self.menu, Some(Menu::Page));
        let drawing = r.drawing.is_some();
        let bars = !drawing && (r.near || r.bars || menu || r.slide.is_some() || r.number.is_some());
        let selecting = r.press.is_some_and(|p| p.1);
        let (shown, fades) = self.reader.as_mut().expect("an open book").shown.show(bars);
        if fades && !t.eink {
            window.request_animation_frame();
        }
        let shown = if t.eink { if bars { 1. } else { 0. } } else { shown };
        let card = self.render_card(shown, window, cx).filter(|_| !drawing);
        let r = self.reader.as_ref().expect("an open book");
        let s = &self.settings;
        let beside = self.beside();
        let page = div()
            .id("page")
            .relative()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .cursor(if r.hand.is_some() { CursorStyle::ClosedHand } else if drawing { CursorStyle::Crosshair } else { match r.under {
                Under::Nothing if r.fixed && r.roams() => CursorStyle::OpenHand,
                Under::Nothing => CursorStyle::Arrow,
                Under::Text => CursorStyle::IBeam,
                Under::Link => CursorStyle::PointingHand,
            } })
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_move(cx.listener(Self::moved))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_down(MouseButton::Middle, cx.listener(Self::grab))
            .on_mouse_up(MouseButton::Middle, cx.listener(Self::release))
            .on_scroll(cx.listener(Self::wheel))
            .on_hover(cx.listener(Self::left))
            .child(self.render_page())
            .children(self.render_around(shown == 1.))
            .when(r.page.as_ref().is_some_and(|p| p.bookmarked), |el| el.child(crate::page::ribbon()))
            .children(self.render_bubbles(cx))
            .children(self.render_footnote(cx))
            .when(!selecting, |el| el.children(self.render_popup(cx)))
            .when(!drawing, |el| el.children(self.render_way_back(cx)))
            .children(self.render_dock(cx))
            .when(shown > 0., |el| {
                el.child(div().absolute().inset_0().opacity(shown).child(self.render_header(window, cx)).child(self.render_footer(window, cx)))
            })
            .children(self.render_back_to_voice(cx))
            .children(card);
        let side = s.is_side_bar_visible.then(|| self.render_side(window, cx).into_any_element());
        div().size_full().relative().flex().bg(t.base100).map(|el| {
            if beside > 0. {
                el.children(side).child(page)
            } else {
                el.child(page).when_some(side, |el, side| {
                    el.child(
                        div().absolute().inset_0().occlude().bg(gpui::hsla(0., 0., 0., 0.2)).on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.set(|s| s.is_side_bar_visible = false);
                                cx.notify();
                            }),
                        ),
                    )
                    .child(div().absolute().top_0().bottom_0().left_0().raised(&t, 0., 24., 0.2).child(side))
                })
            }
        })
    }

    /// The chapter's title over the page, and the page's number under it.
    fn render_around(&self, bars: bool) -> Vec<Div> {
        let (t, s) = (&self.theme, &self.settings);
        let r = self.reader.as_ref().expect("an open book");
        let Some(page) = r.page.as_ref().filter(|_| !bars) else { return Vec::new() };
        let g = Geometry::new(&r.style);
        let (left, right) = if r.fixed { (24., 24.) } else { g.beside };
        let line = |top: bool, height: f32| {
            let line = div().absolute().left(px(left)).right(px(right)).h(px(height)).flex().items_center().text_xs().line_height(px(18.)).font_weight(FontWeight::LIGHT);
            // Over a PDF's own page.
            let line = if r.fixed { line.text_color(theme::hsla(0x808080)) } else { line.text_color(t.text) };
            if top { line.top_0() } else { line.bottom_0() }
        };
        let place = match s.progress_style.as_str() {
            "percentage" => format!("{:.0}%", page.progress * 100.),
            _ => format!("{} / {}", page.number, page.numbers),
        };
        let mut lines = Vec::new();
        if s.show_header && !r.fixed {
            lines.push(line(true, s.margin_top_px.max(18.)).child(div().flex_1().truncate().child(r.chapter(page.contents))));
        }
        if let Some((hint, _)) = &r.hint {
            lines.push(line(true, s.margin_top_px.max(18.)).justify_end().child(div().px_2().rounded_md().bg(t.base100).child(hint.clone())));
        }
        if s.show_footer && r.drawing.is_none() {
            // Over the text of a strip, on some paper of its own.
            let place = div().child(place).when(page.strip.is_some(), |el| el.px(px(6.)).rounded_md().bg(t.base100.opacity(0.85)));
            lines.push(line(false, s.margin_bottom_px.max(18.)).justify_end().child(place));
        }
        lines
    }

    fn render_header(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let marked = r.page.as_ref().is_some_and(|p| p.bookmarked);
        let act = |name: &'static str, size: f32, label: &'static str| ui::button(name, size, label, &t).occlude();
        let close = ui::round("WinClose", 24., 16., "Close Book", &t).occlude().bg(t.base200.opacity(0.35)).on_click(cx.listener(|this, _, _, cx| {
            this.close_book();
            cx.notify();
        }));
        let own = self.window_buttons(window).is_some();
        let turn = |name: &'static str, label: &'static str, area: gpui::WindowControlArea, does: fn(&mut Window)| {
            ui::round(name, 24., 16., label, &t).occlude().bg(t.base200.opacity(0.35)).window_control_area(area).when(!cfg!(windows), |b| b.on_click(move |_, w, _| does(w)))
        };
        let whole = window.is_maximized() || window.is_fullscreen();
        drags_window(div().id("header"))
            .occlude()
            .on_hover(cx.listener(Self::left))
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(HEADER))
            .px(px(if self.beside() > 0. { 22. } else { 12. }))
            .pr_4()
            .bg(t.base100)
            .map(|el| if t.eink { el.border_b_1().border_color(t.text) } else { el.shadow(shadow(1., 2., 0.05)) })
            .flex()
            .items_center()
            .when(Self::room(window).width >= px(640.) && self.page_room(window) >= 350., |el| {
                el.child(
                    div().absolute().inset_0().flex().items_center().justify_center().child(
                        div().max_w_1_2().truncate().text_xs().line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).child(r.book.title.clone()),
                    ),
                )
            })
            .child(
                div()
                    .bg(t.base100)
                    .flex()
                    .gap_4()
                    .when(!self.settings.is_side_bar_visible, |el| el.child(self.side_button(cx).occlude()))
                    .child(act("VscLibrary", 18., "Go to Library").on_click(cx.listener(|this, _, _, cx| {
                        this.close_book();
                        cx.notify();
                    })))
                    .child(
                        act(if marked { "RiBookmarkFill" } else { "RiBookmarkLine" }, 18., if marked { "Remove Bookmark" } else { "Add Bookmark" })
                            .on_click(cx.listener(|this, _, _, _| this.ask(Ask::Bookmark))),
                    )
                    .child(act("PiScribbleLoop", 18., "Draw").on_click(cx.listener(|this, _, _, cx| this.toggle_drawing(cx)))),
            )
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .relative()
                            .child(self.bar_icon("MdOutlineMenu", 20., "View Options", Menu::Page, t.text, cx))
                            .when(self.menu == Some(Menu::Page), |el| el.child(ui::drop_down(Anchor::TopRight, self.page_menu(cx)))),
                    )
                    .child(
                        div()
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
        self.set(|s| s.is_side_bar_visible = s.is_side_bar_pinned);
        cx.notify();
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
        let zoom = r.page.as_ref().map_or(1., |p| p.zoom);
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
        let (cover, themed, strip) = (s.keep_cover_spread, s.apply_theme_to_p_d_f, s.scrolled);
        let two = s.spread_mode != "none" && !strip;
        let wide = if strip { s.scrolled_zoom_mode == "fit-width" } else { s.zoom_mode == "fit-width" };
        fn zoom_mode(s: &mut readest_core::library::Settings, to: &str) {
            if s.scrolled { s.scrolled_zoom_mode = to.into() } else { s.zoom_mode = to.into() }
        }
        ui::menu(&t)
            .bg(t.base200)
            .min_w(px(266.))
            .when(r.fixed, |el| {
                el.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(round("MdZoomOut", "Zoom Out", false).on_click(cx.listener(|this, _, _, _| this.larger(-1))))
                        .child(ui::link(format!("{:.0}%", zoom * 100.), t.text).on_click(cx.listener(|this, _, _, _| this.larger(0))))
                        .child(round("MdZoomIn", "Zoom In", false).on_click(cx.listener(|this, _, _, _| this.larger(1)))),
                )
                .child(
                    div()
                        .my_2()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(set("TbColumns1", "Single Page", !two && !strip, cx, |s| (s.spread_mode, s.scrolled) = ("none".into(), false)))
                        .child(set("TbColumns2", "Auto Spread", two, cx, |s| (s.spread_mode, s.scrolled) = ("auto".into(), false)))
                        .child(set("TbCarouselVertical", "Vertical Scrolling", strip, cx, |s| s.scrolled = true))
                        .child(div().w(px(1.)).h_6().bg(t.base300))
                        .child(set("IoMdExpand", "Fit Page", !wide, cx, |s| zoom_mode(s, "fit-page")))
                        .child(set("TbArrowAutofitWidth", "Fit Width", wide, cx, |s| zoom_mode(s, "fit-width"))),
                )
                .child(if two {
                    self.pick("Separate Cover Page", ui::check(cover), cx, move |this, _, _| this.set(|s| s.keep_cover_spread = !cover))
                } else {
                    item("Separate Cover Page", ui::check(cover), &t).opacity(0.4).cursor_default()
                })
                .child(self.pick("Apply Theme Colors", ui::check(themed), cx, move |this, _, _| this.set(|s| s.apply_theme_to_p_d_f = !themed)))
                .child(rule(&t).bg(t.base300))
            })
            .when(!r.fixed, |el| {
                let scrolled = self.pick("Scrolled Mode", ui::check(strip), cx, move |this, _, _| this.set(|s| s.scrolled = !strip));
                el.child(scrolled.child(ui::keys("Shift+J", &t))).child(rule(&t).bg(t.base300))
            })
            .child(if self.account.is_some() {
                self.pick(self.synced(), "MdSync", cx, |this, _, _| {
                    this.sync.ask(Do::Book);
                    this.sync.ask(Do::Library);
                })
            } else {
                self.pick("Sign in to Sync", "MdSyncProblem", cx, |this, window, cx| this.sign_in(window, cx))
            })
            .child(rule(&t).bg(t.base300))
            .child(self.pick("Fullscreen", "", cx, |_, window, _| window.toggle_fullscreen()).child(ui::keys("F11", &t)))
            .child(item(mode, mode_icon, &t).on_click(cx.listener(|this, _, _, cx| {
                this.next_theme_mode();
                cx.notify();
            })))
            .child(self.pick("Settings", "PiGear", cx, |this, _, cx| this.open_settings(cx)).child(ui::keys("Shift+F", &t)))
    }

    /// How wide the pages' part of the window is.
    fn page_room(&self, window: &Window) -> f32 {
        f32::from(Self::room(window).width) - self.beside()
    }

    fn render_footer(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let roomy = self.page_room(window) >= 500.;
        let r = self.reader.as_ref().expect("an open book");
        let page = r.page.clone();
        let (back, forward) = page.as_ref().map_or((false, false), |p| (p.back.is_some(), p.can_go_forward));
        let act = |name: &'static str, label: &'static str, on: bool, ask: fn() -> Ask, cx: &mut Context<Self>| {
            let el = ui::button(name, 20., label, &t);
            let go = move |this: &mut Self| {
                if let Some(r) = &mut this.reader {
                    let ask = ask();
                    if matches!(ask, Ask::Back | Ask::Forward) {
                        r.way = None;
                    }
                    r.ask(ask);
                }
            };
            if on { el.on_click(cx.listener(move |this, _, _, _| go(this))) } else { el.opacity(0.5).cursor_default() }
        };
        let place = page.as_ref().map(|p| format!("{} / {}", p.number, p.numbers)).unwrap_or_default();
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
            .bg(t.base100)
            .map(|el| if t.eink { el.border_t_1().border_color(t.text) } else { el.shadow(shadow(-1., 2., 0.05)) })
            .flex()
            .items_center()
            .gap_4()
            .when(roomy, |el| el.child(act("RiArrowLeftDoubleLine", "Previous Section", true, || Ask::Section(-1), cx)))
            .child(act("RiArrowLeftSLine", "Previous Page", true, || Ask::Turn(-1), cx))
            .when(roomy, |el| {
                el.child(act("RiArrowGoBackLine", "Go Back", back, || Ask::Back, cx))
                    .child(act("RiArrowGoForwardLine", "Go Forward", forward, || Ask::Forward, cx))
            })
            .child(match &r.number {
                Some(field) => ui::input(field, &t).w(px(75.)).h_7().px_2().py(px(3.)).into_any_element(),
                None => div()
                    .id("number")
                    .role(gpui::Role::Button)
                    .aria_label("Go to Page")
                    .tooltip(ui::tip("Go to Page", &t))
                    .min_w(px(75.))
                    .text_center()
                    .cursor_text()
                    .child(place)
                    .on_click(cx.listener(|this, _, window, cx| this.type_number(window, cx)))
                    .into_any_element(),
            })
            .child(self.render_slider(cx))
            .child(ui::mute_button("FaHeadphones", 20., "Speak".into(), &Theme { text: if r.listening.heard.is_some() { theme::hsla(0x3b82f6) } else { t.text }, ..t }).tooltip(ui::tip("Speak", &t)).on_click(cx.listener(|this, _, _, cx| this.speak(false, cx))))
            .child(act("RiArrowRightSLine", "Next Page", true, || Ask::Turn(1), cx))
            .when(roomy, |el| el.child(act("RiArrowRightDoubleLine", "Next Section", true, || Ask::Section(1), cx)))
    }

    fn type_number(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| Field::new("Page", cx));
        cx.subscribe_in(&field, window, |this, field, typed: &Typed, window, cx| {
            if let Typed::Enter = typed
                && let Ok(n) = field.read(cx).text().trim().parse()
            {
                this.ask(Ask::Number(n));
            }
            if !matches!(typed, Typed::Changed) {
                if let Some(r) = &mut this.reader {
                    r.number = None;
                }
                this.focus.focus(window, cx);
            }
            cx.notify();
        })
        .detach();
        field.focus_handle(cx).focus(window, cx);
        // Left for something else, it is gone.
        cx.on_blur(&field.focus_handle(cx), window, |this, _, cx| {
            if let Some(r) = &mut this.reader {
                r.number = None;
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
        // A browser's range input, which Readest's is.
        let blue = theme::hsla(if t.dark { 0x99c8ff } else { 0x0075ff });
        let (track, line) = if t.dark { (theme::hsla(0x3b3b3b), theme::hsla(0x858585)) } else { (theme::hsla(0xefefef), theme::hsla(0xb2b2b2)) };
        div().id("slider").role(gpui::Role::Slider).aria_label("Jump to Location").aria_numeric_value(f64::from(at)).flex_1().h_4().mx_2().cursor_pointer().child(
            canvas(
                |_, _, _| (),
                move |b, _, window, _| {
                    let bar = Bounds::new(b.origin + point(px(0.), px(4.)), size(b.size.width, px(8.)));
                    window.paint_quad(fill(bar, track).corner_radii(px(4.)).border_widths(px(1.)).border_color(line));
                    let x = (b.size.width - px(16.)) * at;
                    window.paint_quad(fill(Bounds::new(bar.origin, size(x + px(8.), px(8.))), blue).corner_radii(px(4.)));
                    window.paint_quad(fill(Bounds::new(b.origin + point(x, px(0.)), size(px(16.), px(16.))), blue).corner_radii(px(8.)));
                    let to = move |p: Point<Pixels>| ((p.x - b.origin.x - px(8.)) / (b.size.width - px(16.))).clamp(0., 1.);
                    let slide = move |app: &Entity<Self>, to: Option<f32>, cx: &mut gpui::App| {
                        app.update(cx, |this, cx| {
                            if let Some(r) = &mut this.reader {
                                if let Some(to) = to {
                                    r.ask(Ask::Fraction(f64::from(to)));
                                }
                                r.slide = to;
                            }
                            cx.notify();
                        });
                    };
                    let down = app.clone();
                    window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                        if phase.bubble() && e.button == MouseButton::Left && b.contains(&e.position) {
                            slide(&down, Some(to(e.position)), cx);
                        }
                    });
                    let moved = app.clone();
                    window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                        if phase.capture() && moved.read(cx).reader.as_ref().is_some_and(|r| r.slide.is_some()) {
                            slide(&moved, (e.pressed_button == Some(MouseButton::Left)).then(|| to(e.position)), cx);
                        }
                    });
                    let up = app.clone();
                    window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                        if phase.capture() && up.read(cx).reader.as_ref().is_some_and(|r| r.slide.is_some()) {
                            slide(&up, None, cx);
                        }
                    });
                },
            )
            .size_full(),
        )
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
        let way = r.way.as_ref().filter(|_| r.slide.is_none())?;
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
        Some(
            div().absolute().left_0().right_0().bottom(px(line + 56.)).flex().justify_center().px_4().child(
                div()
                    .occlude()
                    .h_12()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .rounded(px(12.))
                    .bg(t.base200)
                    .font_weight(FontWeight::SEMIBOLD)
                    .raised(&t, 10., 15., 0.12)
                    .child(div().id("way back").px_3().max_w(px(420.)).truncate().cursor_pointer().child(label).on_click(go))
                    .child(div().id("wave").px_2().cursor_pointer().child(icon("MdClose", 18., t.text)).on_click(close)),
            ),
        )
    }

    /// Saves the highlights and notes as a Markdown file.
    pub fn export_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        let mut out = format!("# {}\n\n{}\n", r.book.title, r.book.author);
        let mut chapter = None;
        for note in r.side.in_order(r).iter().filter(|n| n.kind == "annotation") {
            let of = r.side.contents_of(r, note);
            if chapter != Some(of) {
                chapter = Some(of);
                out += &format!("\n## {}\n", of.map_or_else(String::new, |i| r.chapter(Some(i))));
            }
            let text = note.text.as_deref().unwrap_or_default().replace('\n', "\n> ");
            out += &format!("\n> {text}\n");
            if !note.note.is_empty() {
                out += &format!("\n{}\n", note.note);
            }
        }
        let name: String = r.book.title.chars().map(|c| if c.is_alphanumeric() || " -_".contains(c) { c } else { ' ' }).collect();
        let dir = dirs::document_dir().or_else(dirs::home_dir).unwrap_or_default();
        let chosen = cx.prompt_for_new_path(&dir, Some(&format!("{}.md", name.trim())));
        cx.spawn_in(window, async move |this, cx| {
            let (said, failed) = match chosen.await {
                Ok(Ok(Some(path))) => match std::fs::write(&path, out) {
                    Ok(()) => ("Annotations exported".to_owned(), false),
                    Err(e) => (format!("Can't write {}: {e}", path.display()), true),
                },
                Ok(Err(e)) => (format!("Can't show the file picker: {e}"), true),
                _ => return,
            };
            let _ = this.update(cx, |this, cx| this.say(said, failed, cx));
        })
        .detach();
    }

    pub fn show_tab(&mut self, tab: Tab) {
        if let Some(r) = &mut self.reader {
            r.side.show(tab);
        }
        self.set(|s| s.is_side_bar_visible = true);
    }

    pub fn show_about(&mut self) {
        self.dialog = Some(Dialog::About);
    }
}
