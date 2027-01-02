//! Read Aloud: the card over the page while a voice reads, and the player it opens.

use crate::{
    glass::{Glassy, Kind},
    Readest,
    dialogs::Dialog,
    motion::{self, Fade, Roll, Spring},
    player::{self as beat, Beat},
    theme::{self, Theme},
    ui::{self, Fades, Raised, Scroll, icon},
};
use gpui::{
    AnyElement, Bounds, Context, Div, Entity, FontWeight, Hsla, ListAlignment, ListState, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Role,
    SharedString, Stateful, Svg, Window, canvas, div, fill, linear_color_stop, linear_gradient, point, prelude::*, px, relative, size,
};
use readest_core::{
    reader::{Aloud, Ask, Heard, Timer, Voicing},
    section::Rect,
    speech::{self, Pace, narrated::NARRATOR, player},
};
use std::{cell::Cell, collections::HashMap, rc::Rc, sync::Arc, time::{Duration, Instant}};

/// How long the card stays once the bars are gone.
const LINGER: Duration = Duration::from_secs(5);
const CARD: f32 = 56.;
/// And its corners.
const ROUND: f32 = 16.;
const SHEET: f32 = 224.;
const SLOWEST: f32 = 0.5;
const FASTEST: f32 = 3.;

/// The player's pages.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum View {
    Main,
    Speed,
    Voice,
    Timer,
    Chapters,
    /// The characters of the book, one of them, and the voices for that one.
    Roles,
    Role,
    RoleVoice,
}

impl View {
    fn depth(self) -> u8 {
        match self {
            Self::Main => 0,
            Self::Speed | Self::Voice | Self::Timer | Self::Chapters => 1,
            Self::Roles => 2,
            Self::Role => 3,
            Self::RoleVoice => 4,
        }
    }
}

/// The enclosing dialog already animates the first page. Only navigation moves its contents.
struct PlayerPages {
    view: View,
    part: Spring,
    height: Rc<Cell<Option<Spring>>>,
    frame: Rc<Cell<Bounds<Pixels>>>,
    /// A departing page can be recalled before its picture has faded away.
    offsets: HashMap<View, Rc<Cell<Spring>>>,
}

impl PlayerPages {
    fn new(view: View, part: f32) -> Self {
        Self { view, part: Spring::at(part), height: Rc::default(), frame: Rc::default(), offsets: HashMap::from([(view, Rc::new(Cell::new(Spring::at(0.))))]) }
    }

    fn turn(&mut self, view: View) -> Rc<Cell<Spring>> {
        if self.view != view {
            let way = if view.depth() > self.view.depth() { 1. } else { -1. };
            let old = &self.offsets[&self.view];
            let mut out = old.get();
            out.aim(-way, motion::PAGE / 1.5, 1.);
            old.set(out);
            let next = self.offsets.entry(view).or_insert_with(|| Rc::new(Cell::new(Spring::at(way))));
            let mut incoming = next.get();
            if !incoming.now().2 {
                incoming = Spring::at(way);
            }
            incoming.aim(0., motion::PAGE, 1.);
            next.set(incoming);
            self.view = view;
        }
        self.offsets[&view].clone()
    }
}

fn page_motion(offset: Spring) -> (gpui::Motion, bool) {
    let (at, _, moving) = offset.now();
    (gpui::Motion { by: point(px(28. * at), px(0.)), opacity: (1. - at.abs()).max(0.), ..Default::default() }, moving)
}

/// Fade the text itself at the edge of a translucent sheet. A painted gradient would tint
/// the glass behind the words. Keep a long sentence legible while it spans the viewport.
fn transcript_opacity(top: f32, bottom: f32, high: f32) -> f32 {
    let inside = bottom.min(high - top);
    let t = (inside / (high * 0.25).max(1.)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

/// What is dragged in the player, and how far along it is.
#[derive(Clone, Copy, PartialEq)]
pub enum Held {
    Speed(f32),
    Place(f32),
}

/// What the page shows of Read Aloud.
pub struct Listening {
    pub heard: Option<Box<Heard>>,
    pub spoken: Vec<Rect>,
    pub ahead: Vec<(Rect, bool)>,
    /// How the reading was told to mark the page.
    pub shows: (bool, bool),
    /// The chapter's sentences, as a list that follows the voice.
    sheet: ListState,
    line: usize,
    /// Its way to the sentence that is read now; where it left the list; and since when the reader looks elsewhere in it.
    glide: Roll,
    put: f32,
    looks: Option<Instant>,
    held: Option<Held>,
    /// The card stays while the pointer is on it, and for a while after the bars.
    over: bool,
    since: Instant,
    card: Fade,
    pub beat: Beat,
    waits: Option<Instant>,
    /// The first is heard of it.
    pub begins: bool,
    /// The persistent player appeared or left since the last page layout.
    pub player_changed: bool,
    pub fetched: Option<crate::chapters::Fetched>,
}

impl Listening {
    pub fn new() -> Self {
        Self {
            heard: None, spoken: Vec::new(), ahead: Vec::new(), shows: Default::default(), sheet: ListState::new(0, ListAlignment::Top, px(200.)).measure_all(), line: usize::MAX, glide: Roll::default(), put: 0., looks: None, held: None,
            over: false, since: Instant::now(), card: Fade::new(300.), beat: Beat::default(), waits: None, begins: false, player_changed: false, fetched: None,
        }
    }

    pub fn hears(&mut self, heard: Option<Box<Heard>>) {
        self.player_changed |= self.heard.is_some() != heard.is_some();
        self.begins = self.heard.is_none();
        self.beat.hears(self.heard.as_deref(), heard.as_deref());
        if let Some(h) = &heard {
            if self.heard.as_ref().is_none_or(|old| !Arc::ptr_eq(&old.lines, &h.lines)) {
                // With room above the first and below the last.
                self.sheet.reset(h.lines.len() + 2);
                (self.line, self.glide, self.looks) = (usize::MAX, Roll::default(), None);
            }
            if self.heard.is_none() {
                self.since = Instant::now();
            }
            self.waits = if h.waits { self.waits.or(Some(Instant::now())) } else { None };
        } else {
            (self.waits, self.held) = (None, None);
        }
        self.heard = heard;
    }

    /// This is marked now: on the same page (`goes`) or not; and in a strip (`strip`) that may only have moved.
    pub fn speaks(&mut self, rects: Vec<Rect>, goes: bool, strip: bool) {
        self.beat.marks(&self.spoken, &rects, goes, strip);
        self.spoken = rects;
    }

    /// Keeps the sentence that is read in the middle of the list, unless the reader looks elsewhere
    /// in it, and gives it back a while after. True while it moves.
    fn follow(&mut self, heard: &Heard) -> bool {
        let at = -f32::from(self.sheet.scroll_px_offset_for_scrollbar().y);
        if (at - self.put).abs() > 1. && self.line != usize::MAX {
            (self.looks, self.glide) = (Some(Instant::now()), Roll::default());
        }
        self.put = at;
        if self.looks.is_some_and(|l| l.elapsed() > Duration::from_secs(4)) {
            (self.looks, self.line) = (None, usize::MAX - 1);
        }
        if self.looks.is_some() {
            return true;
        }
        if self.line != heard.line {
            let (view, Some(item)) = (self.sheet.viewport_bounds(), self.sheet.bounds_for_item(heard.line + 1)) else {
                // Not laid out yet: it is measured with the next frame.
                self.sheet.scroll_to(gpui::ListOffset { item_ix: heard.line.min(self.sheet.item_count()), offset_in_item: px(0.) });
                self.put = -f32::from(self.sheet.scroll_px_offset_for_scrollbar().y);
                return true;
            };
            let far = f32::from(if item.size.height > view.size.height { item.top() - view.top() } else { item.center().y - view.center().y });
            let first = self.line == usize::MAX;
            self.line = heard.line;
            if first || far.abs() > 2. * SHEET {
                self.sheet.scroll_by(px(far));
            } else {
                self.glide.push(far);
            }
        }
        if self.glide.rolls() {
            self.sheet.scroll_by(px(self.glide.step()));
        }
        self.put = -f32::from(self.sheet.scroll_px_offset_for_scrollbar().y);
        self.glide.rolls()
    }

    /// The sentence in the middle of the list, while the reader looks around in it.
    fn looked_at(&self) -> Option<usize> {
        self.looks?;
        let middle = self.sheet.viewport_bounds().center().y;
        (1..self.sheet.item_count().saturating_sub(1)).find(|&i| self.sheet.bounds_for_item(i).is_some_and(|b| b.top() <= middle && middle < b.bottom())).map(|i| i - 1)
    }

    /// Nothing is heard for so long that it should be said.
    fn is_waiting(&self) -> bool {
        self.waits.is_some_and(|w| w.elapsed() > Duration::from_secs(1))
    }
}

pub fn clock(seconds: f32, hours: bool) -> String {
    let s = seconds.max(0.) as u64;
    if hours || s >= 3600 { format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60) } else { format!("{}:{:02}", s / 60, s % 60) }
}

pub fn rate(rate: f32) -> String {
    format!("{}×", (rate * 100.).round() / 100.)
}

pub const TIMES: [(Timer, &str); 15] = [
    (Timer::Off, "No Timeout"), (Timer::ChapterEnd, "End of Chapter"), (Timer::Minutes(1), "1 minute"), (Timer::Minutes(3), "3 minutes"),
    (Timer::Minutes(5), "5 minutes"), (Timer::Minutes(10), "10 minutes"), (Timer::Minutes(20), "20 minutes"), (Timer::Minutes(30), "30 minutes"),
    (Timer::Minutes(45), "45 minutes"), (Timer::Minutes(60), "1 hour"), (Timer::Minutes(120), "2 hours"), (Timer::Minutes(180), "3 hours"),
    (Timer::Minutes(240), "4 hours"), (Timer::Minutes(360), "6 hours"), (Timer::Minutes(480), "8 hours"),
];

/// A button that is only its picture, as the card and the player have them.
pub fn glyph(name: &'static str, icon_size: f32, pad: f32, label: &'static str, t: &Theme) -> Stateful<Div> {
    pressable(icon(name, icon_size, t.text), pad, label, t)
}

pub fn pressable(picture: impl IntoElement, pad: f32, label: impl Into<SharedString>, t: &Theme) -> Stateful<Div> {
    let label = label.into();
    let over = t.text.opacity(0.08);
    div().id(label.clone()).role(Role::Button).aria_label(label.clone()).tooltip(ui::tip(label, t)).flex_none().p(px(pad)).rounded_full().cursor_pointer()
        .when(!t.eink, |el| el.hover(move |s| s.bg(over)).fades(t)).child(picture)
}

/// How the player comes: out of the button that starts it, as what is of glass does, or up from below.
pub fn comes() -> ui::How {
    if crate::mods::mods().liquid_glass && !crate::mods::mods().material { ui::How::Grows } else { ui::How::Rises(1.) }
}

/// Turns around a button while it waits for the voice.
pub fn ring(across: f32, t: &Theme) -> impl IntoElement {
    let color = t.text;
    let turn = if t.eink { 0. } else { (std::time::SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default().as_millis() % 1000) as f32 / 1000. };
    ui::drawn(move |b, window| {
        let wide = (across / 16.).round().max(2.);
        let (r, middle) = (across / 2. - wide / 2., b.center());
        for (from, part, alpha) in [(0., 1., 0.25), (turn, 0.25, 1.)] {
            let mut path = gpui::PathBuilder::stroke(px(wide));
            let steps = (48. * part) as usize;
            for i in 0..=steps {
                let angle = (from + part * i as f32 / steps as f32 - 0.25) * std::f32::consts::TAU;
                let at = middle + point(px(r * angle.cos()), px(r * angle.sin()));
                if i == 0 { path.move_to(at) } else { path.line_to(at) }
            }
            if let Ok(path) = path.build() {
                window.paint_path(path, color.opacity(alpha));
            }
        }
    })
    .absolute()
    .inset_0()
}

impl Readest {
    pub fn aloud(&mut self, ask: Aloud) {
        if let (Aloud::Step { on, sentence }, Some(r)) = (&ask, &mut self.reader) {
            r.listening.beat.steps(*on, *sentence);
        }
        self.ask(Ask::Aloud(ask));
    }

    pub fn listens(&self) -> Option<&Heard> {
        self.reader.as_ref()?.listening.heard.as_deref()
    }

    fn pace(&self) -> Pace {
        let s = &self.settings;
        Pace { rate: s.tts_rate, sentence_gap: s.tts_sentence_gap, paragraph_gap: s.tts_paragraph_gap }
    }

    /// Whether words are marked, and what is ahead of them hidden.
    pub fn shows(&self) -> (bool, bool) {
        (self.settings.tts_highlight_granularity == "word", self.settings.tts_hide_text_ahead)
    }

    /// Starts to read from the page, or from what is selected; or stops.
    pub fn speak(&mut self, selection: bool, cx: &mut Context<Self>) {
        if self.listens().is_some() && !selection {
            self.aloud(Aloud::Stop);
            return cx.notify();
        }
        self.begin_aloud(selection, false, cx);
    }

    /// `goes_on`: from the sentence that is read now.
    fn begin_aloud(&mut self, selection: bool, goes_on: bool, cx: &mut Context<Self>) {
        self.start_voice(selection, goes_on, None, cx);
    }

    pub fn start_voice(&mut self, selection: bool, goes_on: bool, at: Option<(f32, f32)>, cx: &mut Context<Self>) {
        // Only one voice is heard.
        self.end_audiobook(cx);
        self.stop_playing();
        self.tell_others(cx, |o, _| if o.listens().is_some() { o.aloud(Aloud::Stop) });
        self.know_served(false, cx);
        let (cloud, s) = (self.sync.cloud.clone(), &self.settings);
        let shows = self.shows();
        let mut say: speech::Say = Arc::new(move |text, lang, voice| cloud.say(text, lang, voice));
        if let Some(r) = self.reader.as_ref().filter(|_| s.tts_cache) {
            let root = cx.global::<crate::windows::Common>().root.join("Cache").join("tts");
            say = speech::kept::kept(say, root, &r.book.hash, (s.tts_cache_megabytes as u64) << 20);
        }
        let say = self.as_said(crate::device::with_own_voices(say));
        if at.is_none() || self.listens().is_none() {
            self.tell_cast();
        }
        // For when nothing is heard of the online ones.
        static ASKED: std::sync::Once = std::sync::Once::new();
        ASKED.call_once(|| crate::device::know_voices(cx));
        let s = &self.settings;
        let voice = Box::new(Voicing {
            say,
            device: player::device(),
            pace: self.pace(),
            voices: s.tts_preferred_voices.clone().into_iter().collect(),
            pause_after: s.tts_pause_after_sentence,
            by_word: shows.0,
            hides: shows.1,
            selection,
            goes_on,
            narrated: s.tts_use_narration,
            paired: self.paired_with(),
            skips: crate::mods::skips(),
        });
        self.aloud(match at {
            Some((x, y)) => Aloud::StartAt(x, y, voice),
            None => Aloud::Start(voice),
        });
        cx.notify();
    }

    /// With the words that are only said another way.
    pub fn as_said(&self, say: speech::Say) -> speech::Say {
        said_by(self.reader.as_ref().map_or(&[], |r| &r.rules), self.settings.tts_skip_inline_annotations, say)
    }

    fn play_button(&self, disc: bool, across: f32, pad: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let listening = &self.reader.as_ref().expect("an open book").listening;
        let plays = listening.heard.as_ref().is_some_and(|h| h.playing);
        let picture = if disc { beat::on_disc(&listening.beat, plays, across, &self.theme) } else { beat::picture(&listening.beat, plays, across, self.theme.text) };
        pressable(picture, pad, if plays { "Pause" } else { "Play" }, &self.theme).on_click(cx.listener(|this, _, _, _| this.aloud(Aloud::Toggle)))
    }

    /// So many seconds the book's narrator goes on or back at once, if not by a paragraph.
    fn skips(&self) -> Option<u32> {
        self.settings.tts_narration_skip_seconds.filter(|&s| s > 0 && self.listens().is_some_and(|h| h.voice == NARRATOR))
    }

    fn step_button(&self, name: &'static str, icon_size: f32, pad: f32, label: &'static str, on: bool, sentence: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let l = &self.reader.as_ref().expect("an open book").listening;
        if let Some((heard, by)) = l.heard.as_ref().zip(self.skips()).filter(|_| !sentence) {
            let to = (heard.at + if on { by as f32 } else { -(by as f32) }).clamp(0., heard.all);
            let says = if on { format!("Forward {by} Seconds") } else { format!("Back {by} Seconds") };
            let picture = div().size(px(icon_size)).flex().items_center().justify_center().text_sm().font_weight(FontWeight::SEMIBOLD).child(format!("{}{by}", if on { "+" } else { "−" }));
            return pressable(picture, pad, says, &self.theme).on_click(cx.listener(move |this, _, _, _| this.aloud(Aloud::Seek(to))));
        }
        pressable(beat::step_picture(&l.beat, name, icon_size, self.theme.text, on, sentence), pad, label, &self.theme).on_click(cx.listener(move |this, _, _, cx| {
            this.aloud(Aloud::Step { on, sentence });
            cx.notify();
        }))
    }

    /// The card, where `bars` says how much of the reader's bars shows.
    pub fn render_card(&mut self, bars: f32, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.has_cover() {
            return self.render_cover_player(bars, cx);
        }
        let t = self.theme;
        let minimal = self.settings.tts_player_style == "minimal";
        let open = matches!(self.dialog, Some(Dialog::Listen(_)));
        let r = self.reader.as_mut()?;
        let l = &mut r.listening;
        let heard = l.heard.clone()?;
        let waiting = l.is_waiting();
        if bars > 0. || l.over || waiting || open {
            l.since = Instant::now();
        }
        let stays = minimal || l.since.elapsed() < LINGER;
        let (shows, fades) = l.card.show(stays && !open);
        if fades || waiting {
            window.request_animation_frame();
        }
        if open || shows == 0. {
            return None;
        }
        let s = &self.settings;
        let rest = if s.show_footer { s.margin_bottom_px.max(16.) } else { 16. };
        // Keep the player above the bar and any tray still covering the page.
        let bottom = rest + (self.bottom_clearance() + 8. - rest) * bars;
        let r = self.reader.as_ref()?;
        let page = r.page.clone();
        let label = page.map(|p| r.chapter(p.contents)).unwrap_or_default();
        let hours = heard.all >= 3600.;
        let left = heard.all - heard.at;
        let timer = heard.seconds_left.map(|s| clock(s as f32, false));
        let expand = cx.listener(|this: &mut Self, _: &gpui::ClickEvent, _, cx| {
            this.dialog = Some(Dialog::Listen(View::Main));
            cx.notify();
        });
        // What is cut off is cut off straight, also at round corners: so each line is the lowest slice of a shape like the card's.
        let line = |part: f32, color: Hsla| {
            let part = part.clamp(0.001, 1.);
            div().absolute().left_0().bottom_0().h(px(3.)).w(relative(part)).overflow_hidden()
                .child(div().absolute().left_0().bottom_0().h(px(CARD)).w(relative(1. / part)).rounded(px(ROUND)).bg(color))
        };
        let track = div().absolute().left_0().right_0().bottom_0().h(px(3.)).child(line(1., t.text.opacity(0.15)))
            .when(!t.eink, |el| el.child(line(heard.ready / heard.all.max(0.1), t.text.opacity(0.35))))
            .child(line(r.listening.beat.place(), if t.eink { t.text } else { t.primary }));
        let row = div().h(px(CARD)).flex().items_center().text_color(t.text);
        let row = if minimal {
            let marks = div().id("Highlight").role(Role::Button).aria_label("Highlight").tooltip(ui::tip("Highlight", &t)).w(px(56.)).p_1().flex().justify_center().cursor_pointer().child(beat::marker(&r.listening.beat, 26., t.faint(0.7), &t, window))
                .on_click(cx.listener(|this, _, window, cx| _ = this.reader_action("onTTSHighlightSentence", "", false, window, cx)));
            let time = div().id("time").role(Role::Button).aria_label("Open Read Aloud player").min_w(px(56.)).flex().flex_col().items_center().cursor_pointer()
                .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(format!("-{}", clock(left, false))))
                .children(timer.map(|s| div().text_xs().text_color(t.faint(0.6)).child(s)));
            let play = self.play_button(false, 26., 4., cx).relative().when(waiting, |el| el.child(ring(34., &t)));
            // As the buttons of a machine they are in this order everywhere.
            row.child(ui::turned(div().size_full().flex().items_center().justify_between().px_3()
                .child(marks)
                .child(self.step_button("MdKeyboardDoubleArrowLeft", 26., 4., "Previous Paragraph", false, false, cx))
                .child(self.step_button("MdKeyboardArrowLeft", 26., 4., "Previous Sentence", false, true, cx))
                .child(play)
                .child(self.step_button("MdKeyboardArrowRight", 26., 4., "Next Sentence", true, true, cx))
                .child(self.step_button("MdKeyboardDoubleArrowRight", 26., 4., "Next Paragraph", true, false, cx))
                .child(time.on_click(expand))))
        } else {
            let time = format!("{} · -{}", clock(heard.at, hours), clock(left, hours));
            let under = [label.to_string(), time].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ");
            let play = self.play_button(true, 100. / 3., 16. / 3., cx).relative().when(waiting, |el| el.child(ring(38., &t)));
            let title = div().id("expand").role(Role::Button).aria_label("Open Read Aloud player").flex_1().min_w_0().flex().items_center().gap_2().cursor_pointer()
                .child(self.small_cover(40., 40., 8.))
                .child(div().min_w_0().flex().flex_col()
                    .child(div().truncate().text_sm().child(self.reader.as_ref()?.book.title.clone()))
                    .child(div().truncate().text_xs().text_color(t.faint(0.7)).child(under)));
            row.gap_1().px_2()
                .child(title.on_click(expand))
                .children(timer.map(|s| div().flex_none().text_xs().text_color(t.faint(0.7)).child(s)))
                .child(self.step_button("MdSkipPrevious", 28., 4., "Previous Sentence", false, true, cx))
                .child(play)
                .child(self.step_button("MdSkipNext", 28., 4., "Next Sentence", true, true, cx))
                .child(glyph("MdClose", 20., 4., "Stop reading aloud", &t).on_click(cx.listener(|this, _, _, _| this.aloud(Aloud::Stop))))
        };
        let card = div().id("listening").occlude().relative().w_full().max_w(px(448.)).overflow_hidden().rounded(px(ROUND)).bg(if t.eink { t.base100 } else { t.base300 })
            .raised(&t, Styled::shadow_lg).glassy(Kind::Bar, &t).child(track).child(row)
            .on_hover(cx.listener(|this, inside: &bool, _, cx| {
                if let Some(r) = &mut this.reader {
                    r.listening.over = *inside;
                    if *inside {
                        r.hide_bars();
                    }
                }
                cx.notify();
            }));
        Some(div().absolute().left_0().right_0().bottom(px(bottom)).px_4().flex().justify_center().opacity(shows).child(ui::moves("listening moves", comes(), crate::motion::DIALOG, card)).into_any_element())
    }

    /// Does something with the book that is read aloud unseen as if it were open; with the open one if there is none.
    pub fn as_playing<R>(&mut self, does: impl FnOnce(&mut Self) -> R) -> R {
        let apart = self.playing.is_some();
        if apart {
            std::mem::swap(&mut self.reader, &mut self.playing);
        }
        let done = does(self);
        if apart {
            std::mem::swap(&mut self.reader, &mut self.playing);
        }
        done
    }

    pub fn stop_playing(&mut self) {
        let left = self.as_playing(|this| this.still_fetches());
        let Some(mut r) = self.playing.take() else { return };
        self.audio.next.extend(left.then(|| r.book.hash.clone()));
        r.ask(Ask::Aloud(Aloud::Stop));
        r.end();
        self.sync.ask(readest_core::sync::Do::Closed(r.book.hash.clone()));
    }

    /// Over the shelf, the book that is still read aloud: a press opens it.
    pub fn render_playing(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let t = self.theme;
        if self.shelf.picked.is_some() {
            return None;
        }
        let (hash, name, heard, beat) = match &self.audiobook {
            Some(a) => (a.book.hash.clone(), a.book.title.clone(), &a.heard, &a.beat),
            None => {
                let r = self.playing.as_ref()?;
                (r.book.hash.clone(), r.book.title.clone(), r.listening.heard.as_deref()?, &r.listening.beat)
            }
        };
        let cover = match self.shelf.covers.get(&hash) {
            Some(path) => crate::covers::picture(&path, 40., 40.).size_10().flex_none().rounded_full().object_fit(ObjectFit::Cover).into_any_element(),
            None => div().size_10().flex_none().rounded_full().lined(&t).bg(t.base200).flex().items_center().justify_center().child(icon("MdMenuBook", ui::big(20.), t.faint(0.4))).into_any_element(),
        };
        let label = if heard.playing { "Pause" } else { "Play" };
        let wide = f32::from(self.room.width);
        let pill = div().id("playing").role(Role::Button).aria_label(format!("Open Book: {name}")).occlude().h(px(56.)).max_w(px(wide - 32.)).when(self.slim, |el| el.min_w(px(wide * 0.6)))
            .px_2().flex().items_center().gap_2().rounded_full().bg(if t.eink { t.base100 } else { t.base300 }).raised(&t, Styled::shadow_lg).glassy(Kind::Bar, &t).text_color(t.text).cursor_pointer()
            .child(cover)
            .child(div().flex_1().min_w_0().truncate().text_sm().child(crate::ui::said(name)))
            .children(heard.seconds_left.map(|s| div().flex_none().text_xs().text_color(t.text.opacity(0.7)).child(clock(s as f32, false))))
            .child(pressable(beat::on_disc(beat, heard.playing, 25., &t), 6.5, label, &t).on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                if this.audiobook.is_some() { this.toggle_audiobook(cx) } else { this.as_playing(|this| this.aloud(Aloud::Toggle)) }
            })))
            .child(glyph("MdClose", 20., 4., "Stop reading aloud", &t).on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.stop_playing();
                this.end_audiobook(cx);
                cx.notify();
            })))
            .on_click(cx.listener(move |this, _, window, cx| this.open_book(&hash, window, cx)));
        let below = 16. + f32::from(self.inset.bottom) / 4. + if self.search_is_low() { 52. } else { 0. };
        Some(ui::rises("playing", div().absolute().left_0().right_0().bottom(px(below)).flex().justify_center().child(ui::moves("playing moves", comes(), crate::motion::DIALOG, pill)), below, &t))
    }

    fn small_cover(&self, width: f32, height: f32, radius: f32) -> AnyElement {
        let t = self.theme;
        let path = self.reader.as_ref().and_then(|r| self.shelf.covers.get(&r.book.hash));
        let box_ = div().flex_none().w(px(width)).h(px(height)).rounded(px(radius)).overflow_hidden();
        match path {
            Some(path) => box_.child(crate::covers::picture(&path, width, height).size_full().rounded(px(radius)).object_fit(ObjectFit::Cover)).into_any_element(),
            None => box_.bg(t.base200).flex().items_center().justify_center().child(icon("MdMenuBook", 20., t.faint(0.4))).into_any_element(),
        }
    }

    /// The way back to what is read, from another page.
    pub fn render_back_to_voice(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let t = self.theme;
        self.listens().filter(|h| h.away)?;
        let pill = div().id("back-to-voice").role(Role::Button).aria_label("Back to Read Aloud").occlude().h(px(36.)).px_4().flex().items_center().rounded_full()
            .text_sm().bg(if t.eink { t.base100 } else { t.base300 }).raised(&t, Styled::shadow_lg).glassy(Kind::Bar, &t).cursor_pointer().child("Back to Read Aloud");
        Some(div().absolute().top_0().left_0().right_0().py_1().flex().justify_center()
            .child(ui::moves("back to voice", ui::How::Rises(-1.), crate::motion::MENU, pill.on_click(cx.listener(|this, _, _, _| this.aloud(Aloud::Back))))))
    }

    /// Something to drag along: where it is held is a part of its width. Let go of, that is set.
    pub fn pull(&self, id: &'static str, room: f32, as_held: fn(f32) -> Held, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let app = cx.entity();
        div().id(id).role(Role::Slider).absolute().inset_0().cursor_pointer().child(canvas(|b, window, _| window.insert_hitbox(b, gpui::HitboxBehavior::Normal), move |b: Bounds<Pixels>, hit, window, _| {
            let to = move |x: Pixels| ((x - b.origin.x - px(room)) / (b.size.width - px(2. * room))).clamp(0., 1.);
            let (down, moved, up) = (app.clone(), app.clone(), app.clone());
            let kind = std::mem::discriminant(&as_held(0.));
            let holds = move |app: &Entity<Self>, cx: &gpui::App| app.read(cx).held().is_some_and(|h| std::mem::discriminant(&h) == kind);
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase.bubble() && e.button == MouseButton::Left && hit.is_hovered(window) {
                    down.update(cx, |this, cx| this.hold(Some(as_held(to(e.position.x))), cx));
                }
            });
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase.capture() && holds(&moved, cx) {
                    let held = (e.pressed_button == Some(MouseButton::Left)).then(|| as_held(to(e.position.x)));
                    moved.update(cx, |this, cx| this.hold(held, cx));
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase.capture() && holds(&up, cx) {
                    up.update(cx, |this, cx| this.let_go(cx));
                }
            });
        }).size_full()).child(crate::ui::finger())
    }

    /// What is held in the player that is shown: an audiobook's, or that of the open book.
    fn held(&self) -> Option<Held> {
        if self.on_player() { self.audiobook.as_ref()?.held } else { self.reader.as_ref()?.listening.held }
    }

    fn hold(&mut self, held: Option<Held>, cx: &mut Context<Self>) {
        if self.on_player() {
            self.audiobook.iter_mut().for_each(|a| a.held = held);
        } else if let Some(r) = &mut self.reader {
            r.listening.held = held;
        }
        cx.notify();
    }

    pub fn set_paragraph_gap(&mut self, seconds: f32) {
        self.set(|s| s.tts_paragraph_gap = seconds);
        self.aloud(Aloud::Pace(self.pace()));
    }

    pub fn set_rate(&mut self, rate: f32) {
        self.set(|s| s.tts_rate = rate);
        let pace = self.pace();
        self.aloud(Aloud::Pace(pace));
    }

    fn let_go(&mut self, cx: &mut Context<Self>) {
        if self.on_player() {
            return self.let_go_of_audiobook(cx);
        }
        let Some(r) = &mut self.reader else { return };
        match r.listening.held.take() {
            Some(Held::Speed(at)) => {
                self.set_rate(speed(at));
            }
            Some(Held::Place(at)) => {
                let all = r.listening.heard.as_ref().map_or(0., |h| h.all);
                // Keep the thumb where it was released while the reader confirms the seek.
                r.listening.beat.scrubbed(at);
                self.aloud(Aloud::Seek(at * all));
            }
            None => {}
        }
        cx.notify();
    }

    pub fn render_listen(&mut self, view: View, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let Some(heard) = self.listens().cloned() else { return self.shade(cx).into_any_element() };
        let title = match view { View::Main => "", View::Speed => "Speed", View::Voice => "Select Voice", View::Timer => "Set Timeout", View::Chapters => "Offline Audio", View::Roles => "Multi-role Narration", View::RoleVoice => "Select Voice", View::Role => "" };
        let name = SharedString::from(if view == View::Role { self.role_name() } else { title.into() });
        let title = || if view == View::Role { ui::said(name.clone()).into_any_element() } else { name.clone().into_any_element() };
        let back = glyph("MdArrowBackIosNew", 19., 6., "Go Back", &t).on_click(cx.listener(move |this, _, _, cx| {
            this.listen_back(view);
            cx.notify();
        }));
        // The words that are read take more of the window.
        let part = if view == View::Main { 0.8 } else { 0.65 };
        let head = (view != View::Main).then(|| {
            // Only a sheet that has the whole window has an arrow.
            if self.slim && self.sheet.rest(part) != 0. {
                let from = match view { View::Roles => "Select Voice", View::Role => "Multi-role Narration", _ => "Read Aloud" };
                return self.trail_to(from, name.clone(), cx, move |this| this.listen_back(view));
            }
            div().relative().flex_none().h(px(44.)).px_1().flex().items_center()
                .child(div().absolute().inset_0().flex().items_center().justify_center().font_weight(FontWeight::BOLD).child(title()))
                .child(back)
        });
        let body = match view {
            View::Main => self.listen_main(&heard, window, cx).into_any_element(),
            View::Speed => {
                let by = self.settings.tts_narration_skip_seconds.map(|s| s.to_string()).unwrap_or_default();
                let all: crate::settings::Options = [("", "—")].into_iter().chain(["5", "10", "15", "20", "30", "45", "60"].map(|s| (s, s))).map(|(v, s)| (v.into(), s.into())).collect();
                let skip = (heard.voice == NARRATOR).then(|| div().mt_4().child(ui::card([self.choice("Skip Interval (Seconds)", &by, all, cx, |s, v| s.tts_narration_skip_seconds = v.parse().ok())], &t))
                    .child(div().mt_1().px_4().text_xs().text_color(t.faint(0.65)).child("Leave blank to skip by paragraph.")));
                div().pt_2().pb_4().child(self.speeds(cx)).children(skip).into_any_element()
            }
            View::Voice => ui::scrolls(div().flex_1(), div().id("voices").pb_4().px(px(2.)).child(self.listen_voices(&heard, window, cx))).into_any_element(),
            View::Chapters => self.listen_chapters(&heard, window, cx).into_any_element(),
            View::Roles | View::Role | View::RoleVoice => {
                let page = match view { View::Roles => self.roles_page(cx), View::Role => self.role_page(cx), _ => self.role_voices(window, cx) };
                ui::scrolls(div().flex_1(), div().id(("roles", view as usize)).pb_4().px(px(2.)).child(page)).into_any_element()
            }
            View::Timer => ui::scrolls(div().flex_1(), div().id("times").pb_4().children(TIMES.map(|(timer, name)| {
                div().id(name).role(Role::Button).aria_label(name).w_full().px_2().py_2().flex().items_center().gap_2().rounded_lg().cursor_pointer().text_sm()
                    .child(div().size_6().flex().items_center().justify_center().when(timer == heard.timer, |el| el.child(icon("MdCheck", 16., t.text))))
                    .child(name)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.aloud(Aloud::Fade(crate::mods::mods().sleep_fade));
                        this.aloud(Aloud::SleepBookmarks(crate::mods::mods().sleep_bookmarks));
                        this.aloud(Aloud::Timer(timer));
                        this.dialog = Some(Dialog::Listen(View::Main));
                        cx.notify();
                    }))
            })).child({
                let on = crate::mods::mods().sleep_fade;
                ui::noted("Fade Out", "Gently fade over the final third of the timer, up to 15 minutes, or as the chapter ends", ui::switch("Fade Out", on, &t).on_click(cx.listener(move |this, _, _, cx| {
                    this.change_mods(|m| m.sleep_fade = !on, cx);
                    this.aloud(Aloud::Fade(!on));
                    cx.notify();
                })), &t)
            }).child({
                let on = crate::mods::mods().sleep_bookmarks;
                let label = "Leave bookmarks when sleep timer is enabled";
                ui::noted(label, "Mark where the timer starts and where playback stops", ui::switch(label, on, &t).on_click(cx.listener(move |this, _, _, cx| {
                    this.change_mods(|m| m.sleep_bookmarks = !on, cx);
                    this.aloud(Aloud::SleepBookmarks(!on));
                    cx.notify();
                })), &t)
            })).into_any_element(),
        };
        let high = window.viewport_size().height * 0.85;
        let close = ui::round("MdClose", 24., 16., "Close", &t).bg(t.base300.opacity(0.65)).on_click(cx.listener(|this, _, window, cx| {
            this.close_dialog(window, cx);
            cx.notify();
        }));
        let body = div().flex_1().min_h_0().px_4().flex().flex_col().child(body);
        let tall = matches!(view, View::Voice | View::Chapters | View::Roles | View::Role | View::RoleVoice);
        if motion::redux().is_none() {
            if self.slim {
                return self.sheet_dialog(part, t.base100, div().relative().flex_1().min_h_0().flex().flex_col().children(head).child(body), cx);
            }
            let player = ui::dialog_box(420., &t).map(|el| if tall { el.h(high) } else { el.max_h(high) })
                .children(head).child(body).when(view == View::Main, |el| el.child(div().absolute().top_1().right_3().child(close)));
            return self.placed(part, self.shade(cx), player);
        }

        let sheet = self.slim || ui::short();
        let pages = window.use_keyed_state("read aloud pages", cx, |_, _| PlayerPages::new(view, part));
        let (offset, height, frame, (part, resizing)) = pages.update(cx, |pages, _| {
            if motion::still() {
                *pages = PlayerPages::new(view, part);
            }
            if sheet {
                pages.height.set(None);
            }
            (pages.turn(view), pages.height.clone(), pages.frame.clone(), pages.part.go(part, motion::PAGE))
        });
        if resizing && sheet {
            window.request_animation_frame();
        }

        // In a regular window measure the page at its own height, even while the one glass
        // dialog around it is shrinking or growing. Short windows use their sheet fraction.
        let current = height.get().map(|spring| px(spring.now().0));
        let page = div().relative().w_full().min_h_0().flex().flex_col().children(head).child(body)
            .when(!self.slim && view == View::Main, |el| el.child(div().absolute().top_1().right_3().child(close)))
            .map(|el| if sheet { el.flex_1() } else if tall { el.h(high) } else { el.max_h(high) })
            .when(current.is_some(), |el| el.absolute().top_0().left_0());
        let leaves = offset.clone();
        let previous = Rc::new(Cell::new(Bounds::default()));
        let (last, live) = (previous.clone(), frame.clone());
        let page = ui::aside(page, move |bounds, window, _| {
            let clip = window.content_mask().bounds;
            last.set(clip);
            live.set(clip);
            if !sheet {
                let target = f32::from(bounds.size.height);
                let mut spring = height.get().unwrap_or_else(|| Spring::at(target));
                let (_, moving) = spring.go(target, motion::PAGE);
                height.set(Some(spring));
                if moving {
                    window.request_animation_frame();
                }
            }
            let (paint, moving) = page_motion(offset.get());
            if moving {
                window.request_animation_frame();
            }
            paint
        }).leaves(("read aloud page", view as usize), move || {
            let (mut paint, moving) = page_motion(leaves.get());
            if !moving || paint.opacity <= 0. || motion::redux().is_none() || motion::still() {
                return None;
            }
            // GPUI replays the outgoing picture above the rest of the window. Keep its
            // contents inside the player as it contracts, especially on the Speed page.
            let (was, now) = (previous.get(), frame.get());
            if now.size.height < was.size.height {
                paint.scale = now.size.height / was.size.height;
                paint.around = was.center();
                paint.by.y = now.center().y - was.center().y;
            }
            Some(paint)
        });
        if self.slim {
            return self.sheet_dialog(part, t.base100, page, cx);
        }
        self.placed(part, self.shade(cx), ui::dialog_box(420., &t).max_h(high).when_some(current, |el, high| el.h(high)).child(page))
    }

    fn listen_main(&mut self, heard: &Heard, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        if self.reader.as_mut().is_some_and(|r| r.listening.follow(heard)) {
            window.request_animation_frame();
        }
        let r = self.reader.as_ref().expect("an open book");
        let (l, waiting) = (&r.listening, r.listening.is_waiting());
        if waiting {
            window.request_animation_frame();
        }
        let chapter = r.page.clone().map(|p| r.chapter(p.contents)).unwrap_or_default();
        let (lines, line) = (heard.lines.clone(), heard.line);
        let (rows, looked) = (lines.len(), l.looked_at());
        let told = heard.told.clone();
        let glass = crate::glass::glass(Kind::Menu, &t).is_some();
        let sheet = gpui::list(l.sheet.clone(), cx.processor(move |this, i: usize, _, cx| {
            if i == 0 || i > rows {
                return div().h(px(SHEET / 2.)).into_any_element();
            }
            let i = i - 1;
            let row = div().w_full().child(
                div().w_full().rounded(px(12.)).px(px(56.)).py(px(9.)).text_center().text_size(px(14.)).line_height(px(19.25))
                    .map(|el| if i == line {
                        el.font_weight(FontWeight::SEMIBOLD).text_color(t.text).when(!t.eink && !glass, |el| el.bg(t.base200))
                    } else {
                        el.text_color(t.faint(if looked == Some(i) { 0.7 } else if glass { 0.55 } else { 0.4 }))
                    })
                    .children(told.get(&i).map(|told| this.tellers(told, i, cx)))
                    .child(ui::said(lines[i].clone())),
            );
            if !glass {
                return row.into_any_element();
            }
            ui::aside(row, |bounds, window, _| {
                let clip = window.content_mask().bounds;
                let opacity = transcript_opacity((bounds.top() - clip.top()).into(), (bounds.bottom() - clip.top()).into(), clip.size.height.into());
                gpui::Motion { opacity, ..Default::default() }
            }).into_any_element()
        }));
        let mist = |angle: f32| {
            let clear = t.base100.opacity(0.);
            div().absolute().left_0().right_0().h(px(SHEET * 0.16)).bg(linear_gradient(angle, linear_color_stop(clear, 0.), linear_color_stop(t.base100, 1.)))
        };
        let from_here = looked.map(|i| {
            div().absolute().right_0().top(px(SHEET / 2. - 14.)).child(ui::round("MdPlayArrow", 28., 16., "Play", &t).bg(t.base300).on_click(cx.listener(move |this, _, _, cx| {
                this.aloud(Aloud::Line(i));
                if let Some(r) = &mut this.reader {
                    r.listening.looks = None;
                }
                cx.notify();
            })))
        });
        let sheet = div().relative().w_full().h(px(SHEET)).child(sheet.size_full()).child(ui::scroll_bar("sheet-bar", Scroll::List(l.sheet.clone()), ui::Bar::Unseen))
            .when(!t.eink && !glass, |el| el.child(mist(0.).top_0()).child(mist(180.).bottom_0())).children(from_here);

        let scrubber = self.scrubber(heard, &l.beat, l.held, cx);

        let mode = |on: bool, el: Stateful<Div>| {
            el.h(px(36.)).min_w(px(36.)).px(px(6.)).flex().items_center().justify_center().rounded_full().cursor_pointer().when(on, |el| el.bg(t.base300))
        };
        let pauses = self.settings.tts_pause_after_sentence;
        let color = |on: bool| if on { t.text } else { t.faint(0.6) };
        let pause_after = mode(pauses, div().id("pause-after").role(Role::Button).aria_label("Pause After Each Sentence").tooltip(ui::tip("Pause After Each Sentence", &t)))
            .child(icon("TbArrowBarToRight", 18., color(pauses)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.set(|s| s.tts_pause_after_sentence = !pauses);
                this.aloud(Aloud::PauseAfter(!pauses));
                cx.notify();
            }));
        let says = ["Set Repeat Start (A)", "Set Repeat End (B)", "Clear A-B Repeat"][heard.repeat.min(2) as usize];
        let repeat = mode(heard.repeat > 0, div().id("repeat").role(Role::Button).aria_label(says).tooltip(ui::tip(says, &t)))
            .child(div().flex().text_sm().font_weight(FontWeight::SEMIBOLD).text_color(color(heard.repeat > 0)).child("A-").child(div().when(heard.repeat == 1, |el| el.opacity(0.4)).child("B")))
            .on_click(cx.listener(|this, _, _, _| this.aloud(Aloud::Repeat)));
        let label = if heard.playing { "Pause" } else { "Play" };
        let (back, ink, round) = beat::disc(&l.beat, heard.playing, &t).unwrap_or((t.text, t.solid, 0.5));
        let play = div().id("play").role(Role::Button).aria_label(label).relative().mx_2().size(px(56.)).flex().items_center().justify_center().rounded(px(56. * round))
            .bg(back).cursor_pointer().when(!t.eink, |el| el.hover(|s| s.opacity(0.9)).fades(t)).child(beat::picture(&l.beat, heard.playing, 32., ink))
            .when(waiting, |el| el.child(ring(50., &Theme { text: t.base100, ..t })))
            .on_click(cx.listener(|this, _, _, _| this.aloud(Aloud::Toggle)));
        let fixed = r.fixed;
        let transport = div().w_full().flex().items_center().justify_between().child(pause_after)
            .child(div().flex().items_center().gap_1()
                .child(self.step_button("MdKeyboardDoubleArrowLeft", 24., 8., if fixed { "Previous Page" } else { "Previous Paragraph" }, false, false, cx))
                .child(self.step_button("MdKeyboardArrowLeft", 28., 8., "Previous Sentence", false, true, cx))
                .child(play)
                .child(self.step_button("MdKeyboardArrowRight", 28., 8., "Next Sentence", true, true, cx))
                .child(self.step_button("MdKeyboardDoubleArrowRight", 24., 8., if fixed { "Next Page" } else { "Next Paragraph" }, true, false, cx)))
            .child(repeat);

        let tile = |label: &'static str, top: AnyElement, under: SharedString, to: View, cx: &mut Context<Self>| {
            div().id(label).role(Role::Button).aria_label(label).flex_1().min_w_0().h(px(56.)).flex().flex_col().items_center().justify_center().gap(px(2.)).rounded(px(12.))
                .bg(t.base200).lined(&t).cursor_pointer().child(top)
                .child(div().max_w_full().truncate().px_1().text_xs().text_color(t.faint(0.6)).child(under))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dialog = Some(Dialog::Listen(to));
                    cx.notify();
                }))
        };
        let voice = speech::find(heard.voice).map_or(if heard.voice == NARRATOR { "Book narration" } else { "Voice" }, |v| v.name().0);
        let timer = match heard.timer {
            Timer::ChapterEnd => "End of Chapter".into(),
            Timer::Minutes(_) => heard.seconds_left.map_or("Sleep Timer".into(), |s| clock(s as f32, false)),
            Timer::Off => "Sleep Timer".into(),
        };
        let glyph = |name: &'static str| -> AnyElement { let i: Svg = icon(name, 18., t.text); i.into_any_element() };
        let tiles = div().w_full().flex().gap_2()
            .child(tile("Speed", div().text_sm().font_weight(FontWeight::SEMIBOLD).child(rate(self.settings.tts_rate)).into_any_element(), "Speed".into(), View::Speed, cx))
            .child(tile("Voice", glyph("RiVoiceAiFill"), voice.into(), View::Voice, cx))
            .child(tile("Sleep Timer", glyph("MdAlarm"), SharedString::from(timer), View::Timer, cx))
            .child(tile("Highlight", beat::marker(&l.beat, 18., t.text, &t, window), "Highlight".into(), View::Main, cx).on_click(cx.listener(|this, _, window, cx| _ = this.reader_action("onTTSHighlightSentence", "", false, window, cx))));

        div().w_full().pt_4().pb_4().flex().flex_col().items_center().gap_4()
            .child(div().w_full().flex().items_center().gap_3()
                .child(self.small_cover(32., 48., 8.))
                .child(div().flex_1().min_w_0().mr_8().flex().flex_col().gap(px(2.))
                    .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(crate::ui::said(r.book.title.clone())))
                    .child(div().truncate().text_sm().text_color(t.faint(0.7)).child(chapter))))
            .child(sheet)
            .child(ui::turned(scrubber))
            .child(ui::turned(transport))
            .child(tiles)
            .children(self.offline_tile(heard, cx))
            .children(self.end_button(cx))
    }

    pub fn scrubber(&self, heard: &Heard, beat: &Beat, held: Option<Held>, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let hours = heard.all >= 3600.;
        let at = if let Some(Held::Place(p)) = held { p * heard.all } else { beat.place() * heard.all };
        let part = |seconds: f32| relative((seconds / heard.all.max(0.1)).clamp(0., 1.));
        let time = |s: String| div().min_w(px(40.)).text_center().text_xs().child(s);
        div().w_full().flex().items_center().gap_2().py_1()
            .child(time(clock(at, hours)))
            .child(div().relative().flex_1().h(px(16.)).flex().items_center()
                .child(div().absolute().left_0().right_0().h(px(4.)).rounded_full().bg(t.text.opacity(0.15)))
                .child(div().absolute().left_0().h(px(4.)).w(part(heard.ready.max(at))).rounded_full().bg(t.text.opacity(0.4)))
                .child(div().absolute().left_0().h(px(4.)).w(part(at)).rounded_full().bg(t.text))
                .child(div().absolute().left_0().right(px(12.)).h(px(12.)).child(div().absolute().left(part(at)).size(px(12.)).rounded_full().bg(t.text)))
                .child(self.pull("Chapter progress", 6., Held::Place, cx)))
            .child(time(format!("-{}", clock(heard.all - at, hours))))
    }

    pub fn speeds(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let rate_now = if self.on_player() { self.audiobook.as_ref().map_or(1., |a| a.rate) } else { self.settings.tts_rate };
        let now = if let Some(Held::Speed(at)) = self.held() { speed(at) } else { rate_now };
        let part = |v: f32| relative((v - SLOWEST) / (FASTEST - SLOWEST));
        let label = |v: f32, text: String, strong: bool| {
            div().absolute().top_0().left(part(v)).ml(px(-20.)).w(px(40.)).text_center().text_xs()
                .map(|el| if strong { el.font_weight(FontWeight::SEMIBOLD) } else { el.text_color(t.faint(0.5)) }).child(text)
        };
        let marks = (1..=6).map(|i| i as f32 * 0.5);
        let ticks = (0..=50).map(|i| {
            let v = SLOWEST + i as f32 * 0.05;
            let (high, wide, alpha) = if (v - now).abs() < 0.025 { (28., 2., 1.) } else if i % 10 == 0 { (20., 2., 0.4) } else { (14., 1., 0.25) };
            div().absolute().top_0().left(part(v)).ml(px(-wide / 2.)).w(px(wide)).h(px(high)).rounded_full().bg(t.text.opacity(alpha))
        });
        div().w_full().px_4().py_2().child(div().relative()
            .child(div().relative().h_5()
                .children(marks.filter(|m| (m - now).abs() >= 0.2 - 0.001).map(|m| label(m, format!("{m:.1}"), false)))
                .child(label(now, rate(now), true)))
            .child(div().relative().h_7().children(ticks))
            .child(self.pull("Speed", 0., Held::Speed, cx)))
    }

    fn listen_voices(&self, heard: &Heard, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let engine = ui::card([self.engine_row(&heard.lang, cx)], &self.theme);
        let narrates = heard.voice == NARRATOR;
        let own = (self.reader.as_ref().is_some_and(|r| r.narrated) || self.pairs() == Some(true)).then(|| {
            let row = div().id("Book narration").role(Role::Button).aria_label("Book narration").w_full().min_h(px(56.)).flex().items_center().gap_3().cursor_pointer()
                .child(div().flex_1().child("Book narration")).when(narrates, |el| el.child(icon("MdCheck", 20., self.theme.text)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !narrates {
                        this.set(|s| s.tts_use_narration = true);
                        this.begin_aloud(false, true, cx);
                    }
                    this.dialog = Some(Dialog::Listen(View::Main));
                    cx.notify();
                }));
            div().child(ui::heading("Narration", &self.theme).mt_0()).child(ui::card([row.into_any_element()], &self.theme))
        });
        div().flex().flex_col().gap_4().children(own).children((!narrates).then(|| self.roles_row(cx))).child(engine).child(self.voice_list(&heard.lang, Some(heard.voice), window, cx, move |this, v, cx| {
            let Some(lang) = this.listens().map(|h| h.lang.clone()) else { return };
            let base = lang.split('-').next().unwrap_or(&lang).to_owned();
            this.set(|s| drop(s.tts_preferred_voices.insert(base, v.id.to_owned())));
            if narrates {
                this.set(|s| s.tts_use_narration = false);
                this.begin_aloud(false, true, cx);
            } else {
                this.aloud(Aloud::Voice(lang, v.id.to_owned()));
            }
            this.dialog = Some(Dialog::Listen(View::Main));
        }))
        .pt_1()
    }
}

/// With the words that are only said another way.
pub fn said_by(rules: &[readest_core::proofread::Rule], bare: bool, say: speech::Say) -> speech::Say {
    let say: speech::Say = if bare { Arc::new(move |text, lang, voice| say(&speech::without_readings(text), lang, voice)) } else { say };
    let rules: Vec<_> = rules.iter().filter(|r| r.only_for_tts && r.enabled).cloned().collect();
    if rules.is_empty() { say } else { Arc::new(move |text, lang, voice| say(&readest_core::proofread::said(&rules, text), lang, voice)) }
}

/// The speed at a part of the ruler, on one of its marks.
pub fn speed(at: f32) -> f32 {
    ((SLOWEST + at * (FASTEST - SLOWEST)) / 0.05).round() * 0.05
}

/// Marks what is heard on the page.
pub fn paint_spoken(style: &str, color: gpui::Hsla, opacity: f32, r: Bounds<Pixels>, vertical: bool, window: &mut Window) {
    match style {
        "strikethrough" if vertical => window.paint_quad(fill(Bounds::new(point(r.center().x - px(1.), r.top()), size(px(2.), r.size.height)), color)),
        "strikethrough" => window.paint_quad(fill(Bounds::new(point(r.left(), r.center().y - px(1.)), size(r.size.width, px(2.))), color)),
        "outline" => window.paint_quad(fill(r, color.opacity(0.)).corner_radii(px(3.)).border_widths(px(3.)).border_color(color)),
        _ => crate::page::mark(style, color, opacity, r, vertical, window),
    }
}

/// The color it is marked with.
pub fn color_of(hex: &str) -> gpui::Hsla {
    theme::hsla(theme::read(hex).unwrap_or(0x808080))
}

#[test]
fn player_pages_reverse_in_place() {
    let start = Instant::now();
    motion::tick(start);
    let mut pages = PlayerPages::new(View::Main, 0.8);
    let main = pages.turn(View::Main);
    assert_eq!(main.get().now(), (0., 0., false));
    let voice = pages.turn(View::Voice);
    assert_eq!(voice.get().now().0, 1.);
    motion::tick(start + Duration::from_millis(32));
    let (from, speed, _) = main.get().now();
    assert!(from < 0. && speed < 0.);
    assert!(voice.get().now().0 > 0.);
    let back = pages.turn(View::Main);
    assert!(Rc::ptr_eq(&back, &main));
    let (at, velocity, moving) = back.get().now();
    assert!(moving && (at - from).abs() < 1e-5 && (velocity - speed).abs() < 1e-5);
    assert_eq!(voice.get().to, 1.);
    for step in 2..=16 {
        motion::tick(start + Duration::from_millis(32 * step));
    }
    assert_eq!(back.get().now(), (0., 0., false));
    assert_eq!(voice.get().now(), (1., 0., false));
}

#[test]
fn transcript_edges_are_symmetric_and_long_lines_stay_visible() {
    let edge = transcript_opacity(-15., 15., SHEET);
    assert!(edge > 0. && edge < 1.);
    assert_eq!(edge, transcript_opacity(SHEET - 15., SHEET + 15., SHEET));
    assert_eq!(transcript_opacity(-30., 0., SHEET), 0.);
    assert_eq!(transcript_opacity(92., 132., SHEET), 1.);
    assert_eq!(transcript_opacity(-40., SHEET + 40., SHEET), 1.);
}
