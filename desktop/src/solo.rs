//! A paragraph by itself (Paragraph Mode), or a word (Speed Reading), over the whole window: Readest's
//! components/paragraph and components/rsvp.

use crate::{
    glass::{Glassy, Kind},
    Menu, Readest,
    dialogs::Dialog,
    field::{Field, Typed},
    keys,
    motion::{Fade, Moment, curve, part},
    theme,
    ui::{self, Fades, Raised, icon},
};
use gpui::{
    Anchor, AnyElement, Bounds, ClickEvent, Context, Div, Entity, FontWeight, HighlightStyle, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, RenderImage, Role, ScrollDelta, ScrollEvent, ScrollSource,
    ScrollHandle, SharedString, Stateful, StyledText, Task, TextLayout, Window, canvas, div, img, point, prelude::*, px, relative,
};
use readest_core::{
    flash::{self, Flashing},
    reader::{Alone, Aloud, Ask, Flash, FlashFrom, Flashes, Tell},
};
use std::{
    cell::Cell,
    ops::Range,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

const SCALES: [f32; 10] = [1., 1.15, 1.3, 1.5, 1.75, 2., 2.5, 3., 4., 5.];
/// Of the words around the one that shows: how many before and after it are written.
const CHUNK: usize = 50;
const BEFORE: usize = 200;
const AFTER: usize = 1000;

pub enum Solo {
    Paragraph(Paragraph),
    Words(Box<Words>),
}

pub struct Paragraph {
    parts: Vec<Arc<RenderImage>>,
    height: f32,
    at: usize,
    of: usize,
    /// When this mode came, and this paragraph.
    since: Moment,
    came: Moment,
    /// How it is to look: the window's width, the letters' size.
    look: (f32, f32),
    /// How far down it was moved, where it is higher than the window.
    past: f32,
    wheel: Option<Instant>,
    bar: Fade,
    until: Instant,
    near: bool,
    sizes: bool,
    away: bool,
    waits: Option<Task<()>>,
}

pub struct Words {
    all: Arc<Vec<Flash>>,
    at: usize,
    /// Which part of a word with hyphens.
    part: usize,
    plays: bool,
    speed: u32,
    pause: u32,
    /// Seconds before it goes on; and what waits for that, or for the next word.
    count: Option<u32>,
    next: Option<Task<()>>,
    runs: Option<Instant>,
    unspaced: bool,
    shows_settings: bool,
    entry: Option<Entity<Field>>,
    away: bool,
    /// The words around, as they were written: where in the text each is, and where that was drawn.
    around: Option<(Range<usize>, SharedString, Vec<Range<usize>>)>,
    layout: Option<TextLayout>,
    scroll: ScrollHandle,
    seen: Option<usize>,
    line: Rc<Cell<Bounds<Pixels>>>,
    held: bool,
    /// Those that are marked on the page.
    marked: Option<(usize, usize)>,
}

/// CSS's gray, with which Readest shades what lies over a book's own colors.
fn gray(alpha: f32) -> Hsla {
    theme::hsla(0x6b7280).opacity(alpha)
}

fn round(name: &'static str, across: f32, size: f32, label: &'static str, t: &theme::Theme) -> Stateful<Div> {
    ui::button(name, size, label, t).rounded_full().size(px(across)).p_0().hover(|s| s.bg(gray(0.2))).fades_in(t, 150.)
}

impl Solo {
    fn away(&mut self) -> &mut bool {
        match self {
            Solo::Paragraph(p) => &mut p.away,
            Solo::Words(w) => &mut w.away,
        }
    }
}

impl Words {
    fn at_once(&self, s: &Flashing, voiced: bool) -> usize {
        if self.unspaced || voiced { 1 } else { s.at_once }
    }

    fn rest(&mut self) {
        (self.plays, self.next, self.count, self.runs) = (false, None, None, None);
    }
}

impl Readest {
    fn scale_of_paragraph(&self) -> usize {
        SCALES.iter().position(|s| (s - self.settings.paragraph_font_scale).abs() < 0.01).unwrap_or(0)
    }

    pub fn toggle_paragraph(&mut self, cx: &mut Context<Self>) {
        let size = SCALES[self.scale_of_paragraph()];
        let Some(r) = self.reader.as_mut().filter(|r| !r.fixed) else { return };
        if r.solo.is_some() {
            return self.end_solo(cx);
        }
        let now = Instant::now();
        (r.selection, r.chosen, r.auto) = (None, None, None);
        r.solo = Some(Solo::Paragraph(Paragraph {
            parts: Vec::new(), height: 0., at: 0, of: 0, since: Moment::now(), came: Moment::now(), look: (0., size), past: 0., wheel: None, bar: Fade::new(300.), until: now + Duration::from_millis(2500), near: false, sizes: false,
            away: false, waits: None,
        }));
        self.wait_for_bar(cx);
        cx.notify();
    }

    fn wait_for_bar(&mut self, cx: &mut Context<Self>) {
        let Some(Solo::Paragraph(p)) = self.reader.as_mut().and_then(|r| r.solo.as_mut()) else { return };
        let left = p.until.saturating_duration_since(Instant::now());
        p.waits = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(left + Duration::from_millis(5)).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
    }

    /// Asks where to begin, if there is a choice.
    pub fn speed_read(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        if r.solo.is_some() {
            return self.end_solo(cx);
        }
        let saved = crate::lock(&self.library).has_flashed(&r.book.hash);
        if saved || r.selection.is_some() {
            self.dialog = Some(Dialog::FlashFrom(saved));
        } else {
            self.flash_from(FlashFrom::Page);
        }
        cx.notify();
    }

    fn flash_from(&mut self, from: FlashFrom) {
        let voiced = self.listens().is_some();
        let Some(r) = &mut self.reader else { return };
        let kept = |key: &str| crate::lock(&self.library).of_book(&r.book.hash, key).and_then(|v| v.as_u64()).map(|v| v as u32);
        let speed = kept("rsvpWpm").filter(|w| flash::SPEEDS.contains(w)).unwrap_or(flash::SPEED);
        let pause = kept("rsvpPause").filter(|p| flash::PAUSES.contains(p)).unwrap_or(flash::PAUSE);
        r.ask(Ask::Flash(Flashes::Letters(self.settings.flashing.by_letter)));
        r.ask(Ask::Flash(Flashes::Start(from)));
        (r.selection, r.chosen, r.auto) = (None, None, None);
        r.solo = Some(Solo::Words(Box::new(Words {
            all: Default::default(), at: 0, part: 0, plays: !voiced, speed, pause, count: None, next: None, runs: None, unspaced: false, shows_settings: false, entry: None, away: false, around: None, layout: None,
            scroll: ScrollHandle::new(), seen: None, line: Default::default(), held: false, marked: None,
        })));
    }

    pub fn end_solo(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        match r.solo.take() {
            Some(Solo::Paragraph(_)) => r.ask(Ask::Alone(None)),
            Some(Solo::Words(w)) => r.ask(Ask::Flash(Flashes::End(w.at))),
            None => {}
        }
        cx.notify();
    }

    /// What the book says of a paragraph, or of the words.
    pub fn solo_told(&mut self, tell: Tell<Arc<RenderImage>>, cx: &mut Context<Self>) {
        let voiced = self.listens().is_some();
        let s = self.settings.flashing.clone();
        let Some(r) = &mut self.reader else { return };
        match (tell, &mut r.solo) {
            (Tell::Alone { parts, height, at, of }, Some(Solo::Paragraph(p))) => {
                if (p.at, p.of) != (at, of) || p.parts.is_empty() {
                    (p.came, p.past) = (Moment::now(), 0.);
                }
                (p.parts, p.height, p.at, p.of) = (parts, height, at, of);
            }
            (Tell::Flashes { words, at }, Some(Solo::Words(w))) => {
                if words.is_empty() {
                    // The book is at its end.
                    return w.rest();
                }
                let first = w.all.is_empty() || w.at >= w.all.len();
                w.unspaced = words.iter().any(|f| flash::is_unspaced(&f.text));
                (w.all, w.at, w.part, w.around, w.seen, w.marked) = (Arc::new(words), at, 0, None, None, None);
                if w.plays && !voiced {
                    if first && !r.fixed { self.count_down(s.start_delay, cx) } else { self.flash_next(cx) }
                }
            }
            (Tell::Flashed(at), Some(Solo::Words(w))) => (w.at, w.part) = (at.min(w.all.len().saturating_sub(1)), 0),
            _ => {}
        }
    }

    fn words(&mut self) -> Option<&mut Words> {
        match &mut self.reader.as_mut()?.solo {
            Some(Solo::Words(w)) => Some(w),
            _ => None,
        }
    }

    fn count_down(&mut self, seconds: u32, cx: &mut Context<Self>) {
        let Some(w) = self.words() else { return };
        w.count = (seconds > 0).then_some(seconds);
        if seconds == 0 {
            w.runs.get_or_insert_with(Instant::now);
            return self.flash_next(cx);
        }
        w.next = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let _ = this.update(cx, |this, cx| {
                this.count_down(seconds - 1, cx);
                cx.notify();
            });
        }));
    }

    /// Waits for as long as what shows is to show.
    fn flash_next(&mut self, cx: &mut Context<Self>) {
        let s = self.settings.flashing.clone();
        let voiced = self.listens().is_some();
        let Some(w) = self.words() else { return };
        if !w.plays || voiced || w.at >= w.all.len() {
            w.next = None;
            return;
        }
        let runs = w.runs.map_or(0., |r| r.elapsed().as_secs_f32());
        let once = w.at_once(&s, false);
        let lasts = if once == 1 {
            let text = &w.all[w.at].text;
            let part = if s.split_hyphens { flash::parts(text).get(w.part).map_or(&text[..], |r| &text[r.clone()]) } else { text };
            // A blank would show between the same word twice; here it is a moment longer.
            let again = w.all.get(w.at + 1).is_some_and(|n| n.text == *text);
            let blank = if again { flash::lasts(" ", w.speed, w.pause, runs, &s) / 2 } else { Duration::ZERO };
            flash::lasts(part, w.speed, w.pause, runs, &s) + blank
        } else {
            w.all[w.at..flash::end(&w.all, w.at, once)].iter().map(|f| flash::lasts(&f.text, w.speed, w.pause, runs, &s)).sum()
        };
        w.next = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(lasts).await;
            let _ = this.update(cx, |this, cx| {
                this.flash_on(cx);
                cx.notify();
            });
        }));
    }

    fn flash_on(&mut self, cx: &mut Context<Self>) {
        let s = self.settings.flashing.clone();
        let Some(w) = self.words() else { return };
        let once = w.at_once(&s, false);
        if once == 1 && s.split_hyphens && w.part + 1 < flash::parts(&w.all[w.at].text).len() {
            w.part += 1;
            return self.flash_next(cx);
        }
        let to = if once == 1 { w.at + 1 } else { flash::end(&w.all, w.at, once) };
        w.part = 0;
        if to >= w.all.len() {
            (w.at, w.next) = (w.all.len(), None);
            return self.ask(Ask::Flash(Flashes::Start(FlashFrom::Next)));
        }
        w.at = to;
        self.flash_next(cx);
    }

    /// Goes to a word by hand. The voice, if there is one, goes on alone.
    fn flash_to(&mut self, to: usize) {
        let voiced = self.listens().is_some();
        let Some(w) = self.words() else { return };
        (w.at, w.part) = (to.min(w.all.len().saturating_sub(1)), 0);
        if voiced {
            w.away = true;
            let at = w.at;
            self.ask(Ask::Flash(Flashes::At(at)));
        }
    }

    fn flash_by(&mut self, by: isize) {
        if let Some(at) = self.words().map(|w| w.at) {
            self.flash_to(at.saturating_add_signed(by));
        }
    }

    /// To the word before or after, or as many as show at once; and rests there.
    fn flash_step(&mut self, on: bool) {
        let s = self.settings.flashing.clone();
        let voiced = self.listens().is_some();
        let Some(w) = self.words() else { return };
        w.rest();
        let once = w.at_once(&s, voiced);
        let to = if on { flash::end(&w.all, w.at, once) } else { flash::before(&w.all, w.at, once) };
        if to < w.all.len() {
            self.flash_to(to);
        }
    }

    fn flash_toggle(&mut self, cx: &mut Context<Self>) {
        if self.listens().is_some() {
            return self.aloud(Aloud::Toggle);
        }
        let s = self.settings.flashing.clone();
        let Some(w) = self.words() else { return };
        if w.plays {
            return w.rest();
        }
        w.plays = true;
        self.count_down(s.resume_delay.unwrap_or(s.start_delay), cx);
    }

    fn flash_speed(&mut self, speed: u32) {
        let speed = speed.clamp(*flash::SPEEDS.start(), *flash::SPEEDS.end());
        self.keep_flash("rsvpWpm", speed);
        if let Some(w) = self.words() {
            w.speed = speed;
        }
    }

    fn keep_flash(&self, key: &str, value: u32) {
        if let Some(r) = &self.reader {
            crate::lock(&self.library).set_of_book(&r.book.hash, key, value.into());
        }
    }

    fn change_flash(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Flashing)) {
        self.set(|s| change(&mut s.flashing));
        if let Some(w) = self.words() {
            w.part = 0;
            if w.plays && w.count.is_none() {
                self.flash_next(cx);
            }
        }
    }

    /// Starts the voice where one is, or ends it.
    fn solo_voice(&mut self, cx: &mut Context<Self>) {
        let starts = self.listens().is_none();
        if let Some(solo) = self.reader.as_mut().and_then(|r| r.solo.as_mut()) {
            *solo.away() = false;
            if let Solo::Words(w) = solo {
                w.rest();
                let at = w.at;
                if starts {
                    self.ask(Ask::Flash(Flashes::At(at)));
                }
            }
        }
        self.speak(false, cx);
    }

    fn step_paragraph(&mut self, by: isize) {
        let voiced = self.listens().is_some();
        let Some(r) = &mut self.reader else { return };
        r.ask(Ask::Alone(Some(Alone::By(by))));
        if let Some(solo) = r.solo.as_mut().filter(|_| voiced) {
            *solo.away() = true;
        }
    }

    /// Keys go nowhere else meanwhile. False if this isn't the mode.
    pub fn solo_key(&mut self, pressed: &str, event: Option<&KeyDownEvent>, cx: &mut Context<Self>) -> bool {
        let Some(solo) = self.reader.as_ref().and_then(|r| r.solo.as_ref()) else { return false };
        let words = matches!(solo, Solo::Words(_));
        let ends = keys::found(pressed, &self.settings.custom_shortcuts).contains(&if words { "onStartRSVP" } else { "onToggleParagraphMode" });
        if ends || pressed == "Escape" || pressed == "Backspace" && !words {
            if !event.is_some_and(|e| e.is_held) {
                self.end_solo(cx);
            }
            return true;
        }
        if !words {
            match pressed {
                " " | "j" | "ArrowDown" | "ArrowRight" => self.step_paragraph(1),
                "k" | "ArrowUp" | "ArrowLeft" => self.step_paragraph(-1),
                _ => {}
            }
            return true;
        }
        let speed = self.words().map_or(flash::SPEED, |w| w.speed);
        match pressed {
            " " => self.flash_toggle(cx),
            "shift+ArrowLeft" => self.flash_by(-15),
            "shift+ArrowRight" => self.flash_by(15),
            "ArrowLeft" | "ArrowDown" => self.flash_speed(speed.saturating_sub(flash::STEP)),
            "ArrowRight" | "ArrowUp" => self.flash_speed(speed + flash::STEP),
            "." => self.flash_step(true),
            "," => self.flash_step(false),
            "[" | "]" if self.words().is_some_and(|w| !w.unspaced) => {
                self.change_flash(cx, |f| f.at_once = if pressed == "]" { (f.at_once + 1).min(5) } else { f.at_once.saturating_sub(1).max(1) });
            }
            _ => {}
        }
        true
    }

    pub fn render_solo(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        match self.reader.as_ref()?.solo.as_ref()? {
            Solo::Paragraph(_) => self.render_paragraph(window, cx),
            Solo::Words(_) if self.settings.flashing.in_page => self.render_in_page(window, cx),
            Solo::Words(_) => self.render_words(window, cx),
        }
    }

    /// Speed reading on the page itself: a click there pauses it, or goes on.
    pub fn clicks_in_page(&mut self, cx: &mut Context<Self>) -> bool {
        let is = self.settings.flashing.in_page && self.words().is_some();
        if is {
            self.flash_toggle(cx);
        }
        is
    }

    fn set_in_page(&mut self, on: bool, cx: &mut Context<Self>) {
        self.set(|s| s.flashing.in_page = on);
        if let Some(w) = self.words() {
            w.marked = None;
        }
        if !on {
            self.ask(Ask::Flash(Flashes::Mark(None)));
        }
        cx.notify();
    }

    /// The words that are due are marked in the book's own text; under it are a few buttons (Readest's RSVPInPage.tsx).
    fn render_in_page(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (t, s) = (self.theme, self.settings.flashing.clone());
        let voiced = self.listens().is_some();
        let w = self.words()?;
        let (at, all) = (w.at, w.all.len());
        let now = (at < all).then(|| (at, flash::end(&w.all, at, w.at_once(&s, voiced)).clamp(at + 1, all) - 1));
        let marks = now.is_some() && w.marked != now;
        let sees = marks && w.seen != Some(at);
        (w.marked, w.seen) = (now.or(w.marked), if sees { Some(at) } else { w.seen });
        let (plays, count, speed) = (w.plays, w.count, w.speed);
        if marks {
            self.ask(Ask::Flash(Flashes::Mark(now)));
        }
        if sees && plays {
            self.ask(Ask::Flash(Flashes::Seen(at)));
        }
        let button = |name: &'static str, label: &'static str, cx: &mut Context<Self>, does: fn(&mut Self, &mut Context<Self>)| {
            ui::button(name, 18., label, &t).on_click(cx.listener(move |this, _, _, cx| {
                does(this, cx);
                cx.notify();
            }))
        };
        let line = || div().mx_1().h_4().w(px(1.)).bg(t.faint(0.1));
        let play = match count {
            Some(n) => div().size_8().flex().items_center().justify_center().text_sm().font_weight(FontWeight::SEMIBOLD).child(n.to_string()).into_any_element(),
            None => button(if plays { "IoPause" } else { "IoPlay" }, if plays { "Pause" } else { "Play" }, cx, |this, cx| this.flash_toggle(cx)).into_any_element(),
        };
        let bar = div().id("Speed Reading").role(Role::Toolbar).occlude().flex().items_center().gap_1().rounded_full().px_3().py(px(6.)).bg(t.base300).border_1().border_color(if t.eink { t.text } else { t.faint(0.1) }).text_color(t.text).raised(&t, Styled::shadow_md).glassy(Kind::Menu, &t)
            // It is hardly there while the words go by.
            .when(plays && count.is_none() && !t.eink, |el| el.opacity(0.25).hover(|s| s.opacity(1.)))
            .child(button("IoRemove", "Decrease speed", cx, |this, _| {
                let speed = this.words().map_or(flash::SPEED, |w| w.speed);
                this.flash_speed(speed.saturating_sub(flash::STEP));
            }))
            .child(div().min_w(px(56.)).flex().justify_center().text_sm().font_weight(FontWeight::MEDIUM).child(speed.to_string()))
            .child(button("IoAdd", "Increase speed", cx, |this, _| {
                let speed = this.words().map_or(flash::SPEED, |w| w.speed);
                this.flash_speed(speed + flash::STEP);
            }))
            .child(line()).child(button("IoPlaySkipBack", "Skip back 15 words", cx, |this, _| this.flash_by(-15))).child(play).child(line())
            .child(button("IoExpand", "Exit In-Page", cx, |this, cx| this.set_in_page(false, cx)))
            .child(button("MdClose", "Close Speed Reading", cx, |this, cx| this.end_solo(cx)));
        Some(div().absolute().left_0().right_0().bottom_6().flex().justify_center().child(bar).into_any_element())
    }

    /// That it goes along with the voice; or a button to do so again.
    fn follows(&self, plain: bool, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        self.listens()?;
        let away = match self.reader.as_ref()?.solo.as_ref()? {
            Solo::Paragraph(p) => p.away,
            Solo::Words(w) => w.away,
        };
        let pill = |back: Hsla| div().flex().items_center().gap(px(6.)).px_3().py_1().rounded_full().text_xs().line_height(px(14.)).font_weight(FontWeight::MEDIUM).bg(back).lined(&t);
        Some(if away {
            pill(if plain { gray(0.2) } else { t.base200 }).id("resume audio").role(Role::Button).aria_label("Resume audio").cursor_pointer().child(icon("IoSync", 14., t.text)).child("Resume audio")
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(solo) = this.reader.as_mut().and_then(|r| r.solo.as_mut()) {
                        *solo.away() = false;
                    }
                    this.aloud(Aloud::Back);
                    cx.stop_propagation();
                    cx.notify();
                }))
                .into_any_element()
        } else {
            pill(if plain { gray(0.15) } else { t.faint(0.1) }).child(icon("IoVolumeHigh", 14., t.text)).child("Following audio").into_any_element()
        })
    }

    fn render_paragraph(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let view = window.viewport_size();
        let (wide, high) = (f32::from(view.width), f32::from(view.height));
        let follows = self.follows(false, cx);
        let voice = self.listens().is_some();
        let scale = self.scale_of_paragraph();
        let r = self.reader.as_mut()?;
        let Some(Solo::Paragraph(p)) = &mut r.solo else { return None };
        // The room beside it, as Tailwind's px-4 and sm:px-6 have it.
        let room = wide - if wide < 640. { 32. } else { 48. };
        let look = (room, SCALES[scale]);
        let asks = p.look != look;
        p.look = look;
        let eased = |since: Moment| if t.eink { 1. } else { curve((0.22, 1., 0.36, 1.), part(since, 0., 300.)) };
        let whole = if t.eink { 1. } else { curve((0., 0., 0.58, 1.), part(p.since, 0., 300.)) };
        let come = eased(p.came);
        let shows = p.near || p.sizes || p.until > Instant::now();
        let (bar, fades) = p.bar.show(shows);
        let bar = if t.eink { if shows { 1. } else { 0. } } else { bar };
        if whole < 1. || come < 1. || fades && !t.eink {
            window.request_animation_frame();
        }
        let most = (high - 132.).min(608.).max(80.);
        let (tall, past) = (p.height.min(most), p.past);
        let mut y = -past;
        let sheet = div().relative().w(px(room)).h(px(tall)).overflow_hidden().opacity(come).top(px(8. * (1. - come))).children(p.parts.iter().map(|part| {
            let height = f32::from(part.size(0).height.0 as i16) / window.scale_factor();
            let at = y;
            y += height;
            img(part.clone()).absolute().left_0().top(px(at)).w(px(room)).h(px(height))
        }).collect::<Vec<_>>());
        let (at, of, sizes) = (p.at, p.of, p.sizes);
        if asks {
            r.ask(Ask::Alone(Some(Alone::Here { width: look.0, size: look.1 })));
        }
        let button = |name: &'static str, size: f32, label: &'static str| ui::button(name, size, label, &t).rounded_full().p_1();
        let on = |el: Stateful<Div>, cx: &mut Context<Self>, does: fn(&mut Self, &mut Context<Self>)| {
            el.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                cx.stop_propagation();
                does(this, cx);
                cx.notify();
            }))
        };
        let resize = |name: &'static str, label: &'static str, to: Option<usize>, cx: &mut Context<Self>| {
            button(name, 20., label).map(|el| match to {
                Some(to) => el.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.set(|s| s.paragraph_font_scale = SCALES[to]);
                    cx.notify();
                })),
                None => el.opacity(0.5).cursor_default(),
            })
        };
        let card = || div().rounded(px(16.)).bg(t.base300).raised(&t, Styled::shadow_lg).glassy(Kind::Bar, &t).flex().items_center().gap_1();
        let settings = sizes.then(|| {
            div().absolute().bottom_full().left_0().right_0().mb_2().flex().justify_center().child(
                card().px_4().py_2().text_sm()
                    .child(div().mr_1().text_color(t.faint(0.6)).font_weight(FontWeight::MEDIUM).child("Font Size"))
                    .child(resize("IoRemove", "Decrease font size", scale.checked_sub(1), cx))
                    .child(div().min_w_12().text_center().font_weight(FontWeight::MEDIUM).child(format!("{:.0}%", SCALES[scale] * 100.)))
                    .child(resize("IoAdd", "Increase font size", Some(scale + 1).filter(|&i| i < SCALES.len()), cx)),
            )
        });
        let percent = if of > 0 { ((at + 1) as f32 / of as f32 * 100.).round() } else { 0. };
        let bar = (bar > 0.).then(|| {
            div().absolute().left_0().right_0().bottom_6().flex().justify_center().opacity(bar).child(
                div().relative().occlude().id("paragraph bar").on_click(|_, _, cx| cx.stop_propagation()).children(settings).child(
                    card().h(px(56.)).px_2()
                        .child(on(button("MdChevronLeft", 26., "Previous Paragraph"), cx, |this, _| this.step_paragraph(-1)))
                        .child(div().min_w_24().px_1().flex().justify_center().gap_1().text_sm().child(format!("{} / {of}", at + 1)).child(div().text_color(t.faint(0.6)).child(format!("· {percent}%"))))
                        .child(on(button("MdChevronRight", 26., "Next Paragraph"), cx, |this, _| this.step_paragraph(1)))
                        .child(on(
                            if voice { button("IoVolumeHigh", 26., "Pause audio").bg(t.base200).text_color(t.primary) } else { button("IoVolumeMediumOutline", 26., "Play audio") },
                            cx,
                            |this, cx| this.solo_voice(cx),
                        ))
                        .child(on(button("IoSettingsSharp", 20., "Settings").when(sizes, |el| el.bg(t.base200)), cx, |this, _| {
                            if let Some(Solo::Paragraph(p)) = this.reader.as_mut().and_then(|r| r.solo.as_mut()) {
                                p.sizes = !p.sizes;
                            }
                        }))
                        .child(on(button("MdClose", 20., "Exit Paragraph Mode").ml(px(2.)).opacity(0.7), cx, |this, cx| this.end_solo(cx))),
                ),
            )
        });
        let layer = div()
            .id("paragraph mode")
            .absolute()
            .inset_0()
            .occlude()
            .opacity(whole)
            .bg(t.base100)
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .on_mouse_move(cx.listener(move |this, e: &MouseMoveEvent, _, cx| {
                if let Some(Solo::Paragraph(p)) = this.reader.as_mut().and_then(|r| r.solo.as_mut()) {
                    p.near = f32::from(e.position.y) > high - 100.;
                    p.until = Instant::now() + Duration::from_secs(2);
                }
                this.wait_for_bar(cx);
                cx.notify();
            }))
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                let turns = !this.settings.disable_click;
                match f32::from(e.position().x) / wide {
                    x if turns && x < 1. / 3. => this.step_paragraph(-1),
                    x if turns && x > 2. / 3. => this.step_paragraph(1),
                    _ => {
                        if let Some(Solo::Paragraph(p)) = this.reader.as_mut().and_then(|r| r.solo.as_mut()) {
                            (p.until, p.sizes) = (Instant::now() + Duration::from_millis(2500), false);
                        }
                        this.wait_for_bar(cx);
                    }
                }
                cx.notify();
            }))
            .on_scroll(cx.listener(move |this, e: &ScrollEvent, window, cx| {
                cx.stop_propagation();
                if let Some(right) = this.reader.as_mut().and_then(|r| r.slid(e, window)) {
                    if this.settings.disable_swipe {
                        return;
                    }
                    return this.step_paragraph(if right { -1 } else { 1 });
                }
                let down = match e.delta {
                    ScrollDelta::Lines(d) => -d.y * crate::motion::NOTCH,
                    ScrollDelta::Pixels(d) => -f32::from(d.y),
                };
                if e.modifiers.control {
                    return;
                }
                let Some(Solo::Paragraph(p)) = this.reader.as_mut().and_then(|r| r.solo.as_mut()) else { return };
                // One higher than the window is read to its end first.
                let to = (p.past + down).clamp(0., (p.height - most).max(0.));
                if to != p.past {
                    (p.past, p.wheel) = (to, Some(Instant::now()));
                    return cx.notify();
                }
                if down != 0. && e.source != ScrollSource::Touch && p.wheel.is_none_or(|w| w.elapsed() >= Duration::from_millis(150)) {
                    p.wheel = Some(Instant::now());
                    this.step_paragraph(if down > 0. { 1 } else { -1 });
                }
            }))
            .child(sheet)
            .children(follows.map(|f| div().absolute().top_3().left_0().right_0().flex().justify_center().child(f)))
            .children(bar);
        Some(layer.into_any_element())
    }

    fn render_words(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.show_fonts(cx);
        let t = self.theme;
        let s = self.settings.flashing.clone();
        let accent = flash::COLORS.get(s.color).and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok()).map_or(t.primary, theme::hsla);
        let set = &self.settings;
        let face = crate::settings::face(&SharedString::from(if set.default_font == "Serif" { set.serif_font.clone() } else { set.sans_serif_font.clone() }));
        let wide = f32::from(window.viewport_size().width);
        let high = f32::from(window.viewport_size().height);
        let rate = self.settings.tts_rate;
        // Tailwind's `md`: from here on there is more room for all of it.
        let md = |more: f32, less: f32| if wide >= 768. { more } else { less };
        let round = |name: &'static str, across: f32, size: f32, label: &'static str, t: &theme::Theme| round(name, across, size / ui::big(1.), label, t);
        let heard = self.listens().map(|h| h.playing);
        let (chapters, speeds) = (self.menu == Some(Menu::Choice("chapters".into())), self.menu == Some(Menu::Choice("speeds".into())));
        let follows = self.follows(true, cx);

        let r = self.reader.as_ref()?;
        let here = r.page.as_ref().and_then(|p| p.contents);
        let (label, contents) = (r.chapter(here), r.contents.clone());
        let Some(Solo::Words(w)) = &self.reader.as_ref()?.solo else { return None };
        let (all, at, speed, pause, plays, open, unspaced) = (w.all.clone(), w.at.min(w.all.len().saturating_sub(1)), w.speed, w.pause, heard.unwrap_or(w.plays), w.shows_settings, w.unspaced);
        let count = w.count.filter(|_| heard.is_none());
        let once = w.at_once(&s, heard.is_some());

        let pill = |id: &'static str| div().id(id).role(Role::Button).flex().items_center().gap(px(6.)).px_3().py(px(6.)).rounded_full().border_1().border_color(gray(0.2)).bg(gray(0.1)).text_sm().cursor_pointer().hover(|s| s.bg(gray(0.2))).fades_in(t, 150.);
        let list = |t: &theme::Theme| div().occlude().rounded(px(16.)).border_1().border_color(gray(0.2)).bg(t.base100).raised(t, Styled::shadow_2xl).glassy(Kind::Menu, t).text_sm();
        let menu = |name: &'static str| cx.listener(move |this: &mut Self, _: &ClickEvent, _, cx| {
            this.menu = Some(Menu::Choice(name.into()));
            cx.notify();
        });
        let chapter = pill("chapters").w_full().aria_label("Chapter").child(div().flex_1().min_w_0().truncate().child(label)).child(icon("FiChevronDown", 14., t.faint(0.5))).on_click(menu("chapters"));
        let chapter_list = chapters.then(|| {
            let lines: Vec<_> = contents.iter().enumerate().map(|(i, c)| {
                let (on, section) = (here == Some(i), c.section);
                div().id(("chapter", i)).w_full().rounded_md().pr_4().py(px(10.)).pl(px(16. + c.depth as f32 * 14.)).cursor_pointer().hover(|s| s.bg(gray(0.1))).fades_in(t, 150.)
                    .when(on, |el| el.bg(accent.opacity(0.15)).font_weight(FontWeight::SEMIBOLD)).child(crate::ui::said(c.label.clone()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        if let Some(w) = this.words() {
                            (w.next, w.count, w.at) = (None, None, w.all.len());
                        }
                        this.ask(Ask::Flash(Flashes::Start(FlashFrom::Section(section))));
                        cx.notify();
                    }))
            }).collect();
            ui::drop_down(Anchor::TopLeft, list(&t).w(px(wide - md(260., 190.))).px_2().child(ui::scrolls(div().max_h(px(256.)), div().id("chapter list").py_1().children(lines))))
        });
        let pace = pill("speeds").map(|el| match heard {
            Some(_) => el.aria_label("Audio pace").tooltip(ui::tip("Speed follows audio", &t)).child(icon("IoLockClosed", 14., t.faint(0.7))).child(div().font_weight(FontWeight::MEDIUM).child("Audio pace")),
            None => el.gap_1().aria_label("Select reading speed").tooltip(ui::tip("Select reading speed", &t)).child(div().font_weight(FontWeight::SEMIBOLD).child(speed.to_string())).child(div().text_xs().text_color(t.faint(0.5)).child("WPM")),
        }).child(icon("FiChevronDown", 12., t.faint(0.5))).on_click(menu("speeds"));
        let line = |id: usize, on: bool| div().id(("speed", id)).flex().items_center().justify_between().gap_3().rounded_md().px_4().py(px(6.)).cursor_pointer().hover(|s| s.bg(gray(0.1))).fades_in(t, 150.).when(on, |el| el.bg(accent.opacity(0.15)).font_weight(FontWeight::SEMIBOLD));
        let pace_list = speeds.then(|| {
            let lines: Vec<_> = if heard.is_some() {
                (2..=12).map(|i| {
                    let to = i as f32 * 0.25;
                    line(i, (rate - to).abs() < 0.001).child(format!("{to:.2}×")).on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.set_rate(to);
                        cx.notify();
                    }))
                }).collect()
            } else {
                flash::SPEEDS.step_by(flash::STEP as usize).map(|to| {
                    line(to as usize, to == speed).child(to.to_string()).child(div().text_xs().text_color(t.faint(0.4)).child("WPM")).on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.flash_speed(to);
                        cx.notify();
                    }))
                }).collect()
            };
            let fine = |name: &'static str, label: &'static str, by: i32, cx: &mut Context<Self>| {
                round(name, 28., 16., label, &t).on_click(cx.listener(move |this, _, _, cx| {
                    this.flash_speed(speed.saturating_add_signed(by));
                    this.write_speed(cx);
                    cx.notify();
                }))
            };
            let entry = w.entry.clone().filter(|_| heard.is_none()).map(|entry| {
                div().flex().items_center().justify_between().gap_1().px_2().py(px(6.)).border_b_1().border_color(gray(0.2))
                    .child(fine("IoRemove", "Decrease speed", -10, cx))
                    .child(div().w(px(56.)).h_6().rounded_md().border_1().border_color(gray(0.2)).bg(gray(0.1)).px_1().flex().items_center().font_weight(FontWeight::SEMIBOLD).child(entry))
                    .child(fine("IoAdd", "Increase speed", 10, cx))
            });
            ui::drop_down(Anchor::TopRight, list(&t).min_w(px(130.)).children(entry).child(ui::scrolls(div().max_h(px(256.)), div().id("speed list").children(lines))))
        });
        let head = div().flex_none().flex().items_center().gap(px(md(12., 8.))).px(px(md(20., 12.))).py(px(md(12., 8.)))
            .child(round("IoClose", 36., 20., "Close Speed Reading", &t).on_click(cx.listener(|this, _, _, cx| this.end_solo(cx))))
            .child(div().relative().flex_1().min_w_0().child(chapter).children(chapter_list))
            .child(div().relative().flex_none().child(pace).children(pace_list));

        // The words around it.
        let context = div().mx(px(md(16., 12.))).flex_none().overflow_hidden().rounded(px(md(12., 8.))).border_1().border_color(gray(0.2)).bg(gray(0.1)).child(
            div().id("context").role(Role::Button).aria_label(if s.no_context { "Show context" } else { "Hide context" }).flex().items_center().gap_2().px(px(md(16., 12.))).py(px(md(12., 8.))).text_xs().font_weight(FontWeight::SEMIBOLD)
                .opacity(0.6).hover(|s| s.opacity(1.)).cursor_pointer().child(icon("Context", md(16., 14.), t.text)).child(div().flex_1().child("CONTEXT"))
                .child(ui::turns("fold", ui::icon("IoChevronDown", 14., t.text), if s.no_context { 0. } else { 0.5 }, &t))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set(|s| s.flashing.no_context = !s.flashing.no_context);
                    cx.notify();
                })),
        );
        let shown: Vec<usize> = if all.is_empty() { Vec::new() } else { (at..flash::end(&all, at, once)).collect() };
        let context = context.child(ui::at_times("speed context", (!s.no_context && !all.is_empty()).then(|| self.render_context(&all, &shown, accent, face.clone(), high, window, cx))));

        let size = flash::SIZES[s.size.min(flash::SIZES.len() - 1)];
        let whole = |word: &str| flash::is_right_to_left(word) || s.whole_word && flash::is_unspaced(word);
        let bold = |text: &str| div().font_weight(FontWeight::BOLD).text_color(accent).child(text.to_owned());
        let word = div().relative().w_full().min_h_16().px_2().py_2().flex().items_center().justify_center().whitespace_nowrap().font_family(face).font_weight(FontWeight::MEDIUM).text_size(px(size)).line_height(px(size));
        let word = if all.is_empty() {
            word.child(div().italic().opacity(0.3).child("Ready"))
        } else if once > 1 && shown.len() > 1 {
            word.flex_wrap().gap_x(px(size / 2.)).gap_y_2().children(shown.iter().map(|&i| {
                let text = &all[i].text;
                if whole(text) {
                    return bold(text);
                }
                let (before, letter, after) = flash::split(text);
                div().flex().child(div().opacity(0.6).child(before.to_owned())).child(bold(letter)).child(div().opacity(0.6).child(after.to_owned()))
            }).collect::<Vec<_>>())
        } else {
            let part = self.reader.as_ref().and_then(|r| r.solo.as_ref()).map_or(0, |s| if let Solo::Words(w) = s { w.part } else { 0 });
            let text = &all[at].text;
            let text = if s.split_hyphens { flash::parts(text).get(part).map_or(&text[..], |r| &text[r.clone()]) } else { text };
            if whole(text) {
                word.child(bold(text))
            } else {
                let (before, letter, after) = flash::split(text);
                let aside = wide / 2. + size * if flash::is_unspaced(text) { 0.45 } else { 0.3 };
                word.child(div().absolute().right(px(aside)).opacity(0.6).child(before.to_owned())).child(bold(letter)).child(div().absolute().left(px(aside)).opacity(0.6).child(after.to_owned()))
            }
        };
        let guide = || div().w(px(1.)).flex_1().bg(t.faint(0.3));
        let beat = count.map(|n| {
            window.request_animation_frame();
            let turn = (window_seconds() % 2.) / 2.;
            let k = 1. - 0.5 * curve((0.4, 0., 0.6, 1.), if turn < 0.5 { turn * 2. } else { 2. - turn * 2. });
            div().mb_2().text_size(px(md(72., if wide >= 640. { 60. } else { 48. }))).line_height(px(md(72., if wide >= 640. { 60. } else { 48. }))).font_weight(FontWeight::BOLD).text_color(accent).opacity(if t.eink { 1. } else { k }).child(n.to_string())
        });
        // As wide as the window, so that the letter to look at stays in its middle.
        let middle = div().flex_1().min_h_0().w_full().py(px(md(24., 16.))).flex().flex_col().items_center().child(guide()).children(beat).child(word).child(guide())
            .id("speed word").on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                match f32::from(e.position().x) / wide {
                    x if x < 0.25 => this.flash_step(false),
                    x if x > 0.75 => this.flash_step(true),
                    _ => this.flash_toggle(cx),
                }
                cx.notify();
            }));

        let done = if all.is_empty() { 0. } else { at as f32 / all.len() as f32 };
        let left = if all.is_empty() { String::new() } else { format!(" · {} left", flash::left(all.len() - at, speed)) };
        let bounds = self.words()?.line.clone();
        let bar = div().id("progress").role(Role::Slider).aria_label("Reading progress").relative().h_2().rounded_sm().bg(gray(0.3)).cursor_pointer()
            .child(canvas(move |b, _, _| bounds.set(b), |_, _, _, _| {}).absolute().size_full())
            .child(div().absolute().left_0().top_0().h_full().rounded_sm().w(relative(done)).bg(accent))
            .child(div().absolute().top(px(-4.)).left(relative(done)).ml(px(-8.)).size_4().rounded_full().bg(accent).lined(&t))
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, _, cx| {
                if let Some(w) = this.words() {
                    w.held = true;
                }
                this.flash_at(e.position, cx);
            }));
        let act = |el: Stateful<Div>, cx: &mut Context<Self>, does: fn(&mut Self, &mut Context<Self>)| {
            el.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                does(this, cx);
                cx.notify();
            }))
        };
        let skip = |name: &'static str, tip: &'static str, back: bool| {
            let number = div().text_xs().font_weight(FontWeight::SEMIBOLD).opacity(0.8).child("15");
            let el = div().id(tip).role(Role::Button).aria_label(tip).tooltip(ui::tip(tip, &t)).flex().flex_none().items_center().gap(px(2.)).rounded_full().py(px(6.)).px(px(md(8., 6.))).cursor_pointer().hover(|s| s.bg(gray(0.2))).fades_in(t, 150.);
            if back { el.child(number).child(icon(name, md(24., 20.), t.text)) } else { el.child(icon(name, md(24., 20.), t.text)).child(number) }
        };
        let voice = if heard.is_some() { round("IoVolumeHigh", md(36., 32.), md(20., 16.), "Pause audio", &t).bg(accent.opacity(0.18)) } else { round("IoVolumeMediumOutline", md(36., 32.), md(20., 16.), "Play audio", &t) };
        let transport = div().flex().items_center().map(|el| if wide >= 768. { el.justify_center().gap_2() } else { el.justify_between() })
            .child(act(voice, cx, |this, cx| this.solo_voice(cx)))
            .child(act(skip("IoPlaySkipBack", "Back 15 words (Shift+Left)", true), cx, |this, _| this.flash_by(-15)))
            .child(act(round("IoRemove", md(36., 32.), md(20., 16.), "Slower (Left/Down)", &t), cx, |this, _| {
                let speed = this.words().map_or(flash::SPEED, |w| w.speed);
                this.flash_speed(speed.saturating_sub(flash::STEP));
            }))
            .child(act(round("IoCaretBack", md(36., 32.), md(20., 16.), "Previous word (,)", &t), cx, |this, _| this.flash_step(false)))
            .child(act(round(if plays { "IoPause" } else { "IoPlay" }, md(64., 56.), md(32., 28.), if plays { "Pause (Space)" } else { "Play (Space)" }, &t).bg(gray(0.15)).when(!plays, |el| el.pl_1()), cx, |this, cx| this.flash_toggle(cx)))
            .child(act(round("IoCaretForward", md(36., 32.), md(20., 16.), "Next word (.)", &t), cx, |this, _| this.flash_step(true)))
            .child(act(round("IoAdd", md(36., 32.), md(20., 16.), "Faster (Right/Up)", &t), cx, |this, _| {
                let speed = this.words().map_or(flash::SPEED, |w| w.speed);
                this.flash_speed(speed + flash::STEP);
            }))
            .child(act(skip("IoPlaySkipForward", "Forward 15 words (Shift+Right)", false), cx, |this, _| this.flash_by(15)))
            .child(act(round("IoSettingsSharp", md(36., 32.), md(20., 16.), "Settings", &t).when(open, |el| el.bg(gray(0.15))), cx, |this, _| {
                if let Some(w) = this.words() {
                    w.shows_settings = !w.shows_settings;
                }
            }));
        let settings = open.then(|| self.flash_settings(&s, pause, unspaced, heard.is_some(), cx));
        let foot = div().flex_none().px(px(md(16., 12.))).pt(px(md(16., 12.))).pb(px(md(32., 24.)))
            .child(
                div().mb(px(md(16., 12.))).flex().flex_col().gap(px(md(8., 6.)))
                    .child(
                        div().flex().map(|el| if wide >= 640. { el.items_center().justify_between() } else { el.flex_col().gap_1() }).text_xs()
                            .child(div().font_weight(FontWeight::SEMIBOLD).opacity(0.7).child("CHAPTER PROGRESS"))
                            .child(div().opacity(0.6).child(format!("{} / {} words{left}", thousands((at + 1).min(all.len())), thousands(all.len())))),
                    )
                    .child(bar),
            )
            .child(transport)
            .children(settings);
        Some(
            div().id("speed reading").absolute().inset_0().occlude().bg(t.base100).text_color(t.text).flex().flex_col()
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                    if this.words().is_some_and(|w| w.held) {
                        this.flash_at(e.position, cx);
                    }
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, _| {
                    if let Some(w) = this.words() {
                        w.held = false;
                    }
                }))
                .on_scroll(cx.listener(|this, e: &ScrollEvent, window, cx| {
                    if let Some(right) = this.reader.as_mut().and_then(|r| r.slid(e, window)) {
                        let speed = this.words().map_or(flash::SPEED, |w| w.speed);
                        this.flash_speed(if right { speed.saturating_sub(flash::STEP) } else { speed + flash::STEP });
                        cx.notify();
                    }
                }))
                .child(head)
                .children(follows.map(|f| div().flex_none().flex().justify_center().px_4().pb_1().child(f)))
                .child(context)
                .child(middle)
                .child(foot)
                .into_any_element(),
        )
    }

    /// The word a place on the progress bar stands for.
    fn flash_at(&mut self, p: gpui::Point<Pixels>, cx: &mut Context<Self>) {
        let Some(w) = self.words() else { return };
        let b = w.line.get();
        let part = ((p.x - b.origin.x) / b.size.width.max(px(1.))).clamp(0., 1.);
        let to = (part * w.all.len() as f32) as usize;
        self.flash_to(to);
        cx.notify();
    }

    /// What is written about the speed in its menu is the speed.
    fn write_speed(&mut self, cx: &mut Context<Self>) {
        let Some(w) = self.words() else { return };
        let (entry, speed) = (w.entry.clone(), w.speed);
        if let Some(entry) = entry {
            entry.update(cx, |f, cx| f.set(speed.to_string(), cx));
        }
    }

    /// The menu of speeds has a field for others.
    pub fn speed_entry(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = self.menu == Some(Menu::Choice("speeds".into()));
        let voiced = self.listens().is_some();
        let Some(w) = self.words() else { return };
        if open != w.entry.is_some() && !voiced {
            w.entry = open.then(|| cx.new(|cx| Field::new("", cx)));
            if let Some(entry) = w.entry.clone() {
                cx.subscribe_in(&entry, window, |this, entry, typed: &Typed, window, cx| match typed {
                    Typed::Enter => {
                        if let Ok(speed) = entry.read(cx).text().trim().parse() {
                            this.flash_speed(speed);
                        }
                        this.write_speed(cx);
                        this.focus.focus(window, cx);
                        cx.notify();
                    }
                    Typed::Escape => {
                        this.menu = None;
                        this.focus.focus(window, cx);
                        cx.notify();
                    }
                    _ => {}
                })
                .detach();
                self.write_speed(cx);
            } else {
                self.focus.focus(window, cx);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_context(&mut self, all: &Arc<Vec<Flash>>, shown: &[usize], accent: Hsla, face: SharedString, high: f32, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let roomy = window.viewport_size().width >= px(768.);
        let Some(w) = self.words() else { return div().id("around") };
        let at = shown.first().copied().unwrap_or(0);
        let chunk = at / CHUNK * CHUNK;
        let range = chunk.saturating_sub(BEFORE)..(chunk + CHUNK + AFTER).min(all.len());
        if w.around.as_ref().is_none_or(|a| a.0 != range) {
            let (mut text, mut places) = (String::new(), Vec::new());
            if range.start > 0 {
                text += "… ";
            }
            for f in &all[range.clone()] {
                places.push(text.len()..text.len() + f.text.len());
                text += &f.text;
                text.push(' ');
            }
            if range.end < all.len() {
                text.push('…');
            }
            (w.around, w.layout, w.seen) = (Some((range.clone(), text.into(), places)), None, None);
        }
        let Some((_, text, places)) = w.around.clone() else { return div().id("around") };
        // The word goes down from the second line to the last but one, and then up again.
        if w.seen != Some(at) {
            let b = w.scroll.bounds();
            match w.layout.as_ref().and_then(|l| Some((l.position_for_index(places.get(at - range.start)?.start)?, l.line_height()))) {
                Some((p, line)) => {
                    let (y, room) = (p.y - b.origin.y, b.size.height);
                    if y < px(0.) || y > room - line * 2. {
                        let to = w.scroll.offset().y - y + if room > line * 2. { line } else { px(0.) };
                        w.scroll.set_offset(point(px(0.), to.min(px(0.)).max(-w.scroll.max_offset().y)));
                    }
                    w.seen = Some(at);
                }
                None => window.request_animation_frame(),
            }
        }
        let marks: Vec<_> = shown.iter().filter_map(|i| places.get(i.checked_sub(range.start)?)).map(|r| (r.clone(), HighlightStyle { color: Some(accent), ..Default::default() })).collect();
        let written = StyledText::new(text).with_highlights(marks);
        w.layout = Some(written.layout().clone());
        let scroll = w.scroll.clone();
        div().id("around").max_h(px(high * 0.2)).overflow_y_scroll().track_scroll(&scroll).map(|el| if roomy { el.px_4().pb_4().text_size(px(18.)).line_height(px(29.25)) } else { el.px_3().pb_3().text_size(px(16.)).line_height(px(26.)) }).font_family(face).text_color(t.faint(0.7)).cursor_pointer().child(written)
            .on_click(cx.listener(move |this, e: &ClickEvent, _, cx| {
                let first = range.start;
                let Some(w) = this.words() else { return };
                let Some(i) = w.layout.as_ref().and_then(|l| l.index_for_position(e.position()).ok()).and_then(|i| places.iter().position(|p| p.contains(&i))) else { return };
                let plays = w.plays;
                w.rest();
                this.flash_to(first + i);
                if plays {
                    this.flash_toggle(cx);
                }
                cx.notify();
            }))
    }

    fn flash_settings(&self, s: &Flashing, pause: u32, unspaced: bool, voiced: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let named = |name: &'static str| div().text_color(t.faint(0.5)).font_weight(FontWeight::MEDIUM).child(name);
        let part = |name: &'static str, control: AnyElement| div().flex().items_center().gap_2().child(named(name)).child(control);
        let options = |of: Vec<(String, String)>| of.into_iter().map(|(v, l)| (SharedString::from(v), SharedString::from(l))).collect::<Vec<_>>();
        let delay = |n: u32| (n.to_string(), if n == 0 { "Off".into() } else { format!("{n}s") });
        let delays = || options((0..=3).map(delay).collect());
        let pick = |id: &'static str, now: String, of: Vec<(SharedString, SharedString)>, cx: &mut Context<Self>, set: fn(&mut Self, u32, &mut Context<Self>)| {
            self.value(true, id, &now, of, cx, move |this, v, cx| set(this, v.parse().unwrap_or_default(), cx)).h_6().flex().items_center().rounded_sm().border_1().border_color(gray(0.3)).bg(gray(0.2)).into_any_element()
        };
        let toggle = |name: &'static str, on: bool, cx: &mut Context<Self>, set: fn(&mut Flashing)| {
            part(name, ui::switch(name, on, &t).on_click(cx.listener(move |this, _, _, cx| {
                this.change_flash(cx, set);
                if name == "Character Mode" {
                    let on = this.settings.flashing.by_letter;
                    this.ask(Ask::Flash(Flashes::Letters(on)));
                }
                cx.notify();
            })).into_any_element())
        };
        let size = |name: &'static str, label: &'static str, to: Option<usize>, cx: &mut Context<Self>| {
            round(name, 24., 12., label, &t).map(|el| match to {
                Some(to) => el.on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| s.flashing.size = to);
                    cx.notify();
                })),
                None => el.opacity(0.5).cursor_default(),
            })
        };
        let colors = flash::COLORS.iter().enumerate().map(|(i, c)| {
            let color = u32::from_str_radix(c.trim_start_matches('#'), 16).map_or(t.primary, theme::hsla);
            div().id(("focus", i)).role(Role::RadioButton).aria_label(if i == 0 { SharedString::from("Theme color") } else { format!("Color {i}").into() }).size_6().rounded_full().bg(color).cursor_pointer()
                .border_2().border_color(if i == s.color { t.text } else { gpui::transparent_black() })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| s.flashing.color = i);
                    cx.notify();
                }))
        }).collect::<Vec<_>>();
        div().mt_3().flex().flex_wrap().items_center().justify_center().gap_x_8().gap_y_4().text_xs()
            .child(part("Punctuation Delay", pick("Punctuation Delay", pause.to_string(), options(flash::PAUSES.map(|p| (p.to_string(), format!("{p}ms"))).into()), cx, |this, v, _| {
                this.keep_flash("rsvpPause", v);
                if let Some(w) = this.words() {
                    w.pause = v;
                }
            })))
            .child(part("Start Delay", pick("Start Delay", s.start_delay.to_string(), delays(), cx, |this, v, _| this.set(|s| s.flashing.start_delay = v))))
            .child(part("Resume Delay", pick("Resume Delay", s.resume_delay.unwrap_or(s.start_delay).to_string(), delays(), cx, |this, v, _| this.set(|s| s.flashing.resume_delay = Some(v)))))
            .when(!unspaced, |el| {
                let of = options((1..=5).map(|n: u32| (n.to_string(), n.to_string())).collect());
                el.child(part("Words per Flash", pick("Words per Flash", s.at_once.to_string(), of, cx, |this, v, cx| this.change_flash(cx, |f| f.at_once = v as usize))).when(voiced, |el| el.opacity(0.5)))
            })
            .child(
                div().flex().items_center().gap(px(2.)).child(named("Font"))
                    .child(size("IoRemove", "Decrease font size", s.size.checked_sub(1), cx))
                    .child(div().min_w_4().text_center().font_weight(FontWeight::MEDIUM).child((s.size + 1).to_string()))
                    .child(size("IoAdd", "Increase font size", Some(s.size + 1).filter(|&i| i < flash::SIZES.len()), cx)),
            )
            .child(toggle("Split Hyphens", s.split_hyphens, cx, |f| f.split_hyphens = !f.split_hyphens))
            .child(div().flex().items_center().gap(px(6.)).child(named("In-Page")).child(ui::switch_if(true, true, "In-Page", false, &t).on_click(cx.listener(|this, _, _, cx| this.set_in_page(true, cx)))))
            .child(toggle("Warm-up", s.warm_up, cx, |f| f.warm_up = !f.warm_up))
            .child(toggle("Long Word Delay", s.longer_for_long, cx, |f| f.longer_for_long = !f.longer_for_long))
            .when(unspaced, |el| {
                el.child(toggle("Character Mode", s.by_letter, cx, |f| f.by_letter = !f.by_letter)).child(toggle("Highlight Word", s.whole_word, cx, |f| f.whole_word = !f.whole_word))
            })
            .child(div().flex().items_center().gap(px(6.)).child(named("Focus")).children(colors))
    }

    /// Where to begin: Readest's "Start RSVP Reading".
    pub fn render_flash_from(&self, saved: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let selected = self.reader.as_ref().and_then(|r| r.selection.as_ref()).map(|s| s.text.trim().to_owned()).filter(|s| !s.is_empty());
        let choice = |name: &'static str, title: &'static str, about: String, from: FlashFrom, cx: &mut Context<Self>| {
            div().id(title).role(Role::Button).aria_label(title).flex().items_center().gap_4().rounded_xl().bg(gray(0.1)).px_4().py_4().cursor_pointer().hover(|s| s.bg(gray(0.2))).fades_in(t, 150.)
                .child(div().flex_none().size_10().rounded_full().bg(t.primary.opacity(0.125)).flex().items_center().justify_center().child(icon(name, 24., t.primary)))
                .child(div().min_w_0().child(div().text_base().font_weight(FontWeight::SEMIBOLD).child(title)).child(div().when(from == FlashFrom::Selection, |el| el.max_w(px(250.)).truncate()).text_sm().text_color(t.faint(0.6)).child(about)))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.close_dialog(window, cx);
                    this.flash_from(from);
                    cx.notify();
                }))
        };
        let body = ui::dialog_box(448., &t).p_6().occlude()
            .child(div().mb_2().text_xl().font_weight(FontWeight::BOLD).child("Start RSVP Reading"))
            .child(div().mb_6().text_sm().text_color(t.faint(0.7)).child("Choose where to start reading"))
            .child(
                div().flex().flex_col().gap_3()
                    .child(choice("IoPlayCircle", "From Chapter Start", "Start reading from the beginning of the chapter".into(), FlashFrom::Chapter, cx))
                    .when(saved, |el| el.child(choice("IoBookmark", "Resume", "Continue from where you left off".into(), FlashFrom::Saved, cx)))
                    .child(choice("IoLocation", "From Current Page", "Start from where you are currently reading".into(), FlashFrom::Page, cx))
                    .when_some(selected, |el, text| {
                        let short: String = text.chars().take(50).collect();
                        let more = if short.len() < text.len() { "..." } else { "" };
                        el.child(choice("IoText", "From Selection", format!("\"{short}{more}\""), FlashFrom::Selection, cx))
                    }),
            )
            .child(
                div().id("Cancel").role(Role::Button).mt_6().w_full().rounded_xl().border_1().border_color(gray(0.3)).px_4().py_3().flex().justify_center().font_weight(FontWeight::MEDIUM).cursor_pointer().hover(|s| s.bg(gray(0.1))).fades_in(t, 150.).fades_in(t, 150.).child("Cancel")
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.close_dialog(window, cx);
                        cx.notify();
                    })),
            );
        self.shade(cx).flex().items_center().justify_center().p_4().child(ui::springs(crate::motion::DIALOG, body)).into_any_element()
    }
}

fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A clock for what beats.
fn window_seconds() -> f32 {
    static SINCE: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    SINCE.elapsed().as_secs_f32()
}
