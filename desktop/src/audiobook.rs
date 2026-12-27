//! The player of audiobooks (Readest's app/player): one plays at a time, also while its page is left.

use crate::{
    Readest,
    aloud::{Held, TIMES, clock, glyph, pressable, rate, speed},
    dialogs::Dialog,
    player::{self as beat, Beat},
    ui::{self, Raised, icon},
};
use gpui::{AnyElement, Context, FontWeight, ObjectFit, Role, SharedString, Task, Window, div, prelude::*, px};
#[cfg(target_os = "android")]
use crate::media_phone as souvlaki;
use readest_core::{
    audiobook::{self, BACK, Chapter, ON, player::{Files, Player, Track}},
    library::{Book, lock},
    reader::{Heard, Timer},
    speech::player,
};
use souvlaki::{MediaControlEvent as Key, MediaPosition, SeekDirection};
use std::{fs::File, sync::Arc, time::{Duration, Instant}};

/// So often the place is written down while it plays.
const SAVES: Duration = Duration::from_secs(15);

/// What opens over the player.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Speed,
    Timer,
    Chapters,
}

pub struct Audiobook {
    pub book: Book,
    player: Player,
    chapters: Vec<Chapter>,
    /// Where next and previous go.
    starts: Vec<f64>,
    pub heard: Heard,
    pub beat: Beat,
    pub rate: f32,
    until: Option<Instant>,
    chapter: Option<usize>,
    pub held: Option<Held>,
    /// Its page is open.
    pub shown: bool,
    saved: Instant,
    /// Something was heard of it; and that it broke off has been said.
    began: bool,
    told: bool,
    _looks: Task<()>,
}

/// What an audiobook is made of, once it is known.
struct Opened {
    player: Player,
    chapters: Vec<Chapter>,
    starts: Vec<f64>,
    all: f64,
}

impl Audiobook {
    /// The chapter that is heard.
    pub fn label(&self) -> String {
        self.chapter.and_then(|i| self.chapters.get(i)).map(|c| c.title.clone()).unwrap_or_default()
    }

    /// Looks where it is. A chapter that is entered by a jump isn't one that ended.
    fn look(&mut self, jumped: bool) -> audiobook::player::Now {
        let now = self.player.now();
        let chapter = self.chapters.iter().rposition(|c| c.start <= now.at);
        if chapter != self.chapter && !jumped && self.heard.timer == Timer::ChapterEnd && self.chapter.is_some() {
            self.player.play(false);
        }
        self.chapter = chapter;
        let new = Heard {
            playing: now.playing, waits: now.waits, at: now.at as f32, ready: now.ready as f32, line: chapter.unwrap_or(0),
            seconds_left: self.until.map(|t| t.saturating_duration_since(Instant::now()).as_secs()), ..self.heard.clone()
        };
        self.beat.hears(Some(&self.heard), Some(&new));
        self.heard = new;
        now
    }
}

fn open(path: std::path::PathBuf, at: f64) -> Result<Opened, String> {
    let about = audiobook::about(&path)?;
    let all = about.duration;
    // One that was heard to its end begins again.
    let at = if at >= all - 1. { 0. } else { at };
    let files: Files = Arc::new(move |_| Ok(Box::new(File::open(&path).map_err(|e| e.to_string())?)));
    let player = Player::new(vec![Track { start: 0., duration: all, ending: "m4b".into() }], files, device(), at)?;
    Ok(Opened { player, starts: about.chapters.iter().map(|c| c.start).collect(), chapters: about.chapters, all })
}

/// The hidden desktop that builds are looked at on has no sound: there it goes by the clock.
fn device() -> player::Open {
    #[cfg(feature = "profiler")]
    if std::env::var_os("READEST_NATIVE_DRIVE").is_some() {
        return Box::new(|mut fill, _| {
            let (stop, stopped) = std::sync::mpsc::channel::<()>();
            std::thread::spawn(move || while stopped.recv_timeout(Duration::from_millis(20)) == Err(std::sync::mpsc::RecvTimeoutError::Timeout) { fill(&mut [0.; 441]) });
            Ok((22_050, Box::new(stop) as Box<dyn Send>))
        });
    }
    player::device()
}

impl Readest {
    /// The page of the player is what is seen.
    pub fn on_player(&self) -> bool {
        self.reader.is_none() && self.audiobook.as_ref().is_some_and(|a| a.shown)
    }

    pub fn open_audiobook(&mut self, book: Book, window: &mut Window, cx: &mut Context<Self>) {
        (self.dialog, self.menu) = (None, None);
        if let Some(a) = self.audiobook.as_mut().filter(|a| a.book.hash == book.hash) {
            a.shown = true;
            return cx.notify();
        }
        self.stop_playing();
        self.end_audiobook(cx);
        let path = lock(&self.library).book_path(&book);
        let at = book.progress.map_or(0., |p| p.0);
        let opened = cx.background_spawn(async move { open(path, at) });
        cx.spawn_in(window, async move |this, cx| {
            let opened = opened.await;
            let _ = this.update_in(cx, |this, window, cx| match opened {
                Ok(o) => this.begin_audiobook(book, o, window, cx),
                Err(e) => {
                    eprintln!("The audiobook can't be opened: {e}");
                    this.say("Failed to open the book file", true, cx);
                }
            });
        }).detach();
    }

    fn begin_audiobook(&mut self, book: Book, o: Opened, window: &mut Window, cx: &mut Context<Self>) {
        self.tell_others(cx, |o, cx| o.end_audiobook(cx));
        let heard = Heard {
            playing: true, waits: true, at: 0., all: o.all as f32, ready: 0., lang: String::new(), voice: "", timer: Timer::Off, seconds_left: None, repeat: 0, away: false, section: 0, sections: 1,
            lines: Arc::default(), told: Arc::default(), line: 0, opens: false,
        };
        let looks = cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                if !this.update_in(cx, |this, window, cx| this.look_at_audiobook(window, cx)).unwrap_or(false) {
                    return;
                }
            }
        });
        let mut a = Audiobook {
            book, player: o.player, chapters: o.chapters, starts: o.starts, heard, beat: Beat::default(), rate: 1., until: None, chapter: None, held: None, shown: self.reader.is_none(), saved: Instant::now(), began: false, told: false, _looks: looks,
        };
        a.look(true);
        self.audiobook = Some(a);
        self.show_audiobook_media(true, window, cx);
        cx.notify();
    }

    /// False once there is nothing more to look at.
    fn look_at_audiobook(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(a) = &mut self.audiobook else { return false };
        let was = a.heard.clone();
        let now = a.look(false);
        a.began |= now.playing && !now.waits;
        if now.done || a.until.is_some_and(|t| t <= Instant::now()) {
            if now.done {
                a.heard.at = a.heard.all;
            }
            self.keep_audiobook_place(now.done);
            self.audiobook = None;
            self.close_audiobook_sheet();
            self.hide_media(cx);
            cx.notify();
            return false;
        }
        if let Some(e) = now.trouble.filter(|_| !std::mem::replace(&mut a.told, true)) {
            eprintln!("The audiobook stopped: {e}");
            if !a.began {
                self.audiobook = None;
                self.say("Failed to load the audiobook.", true, cx);
                self.hide_media(cx);
                return false;
            }
            self.say("Playback interrupted, tap play to retry", true, cx);
        }
        let a = self.audiobook.as_mut().expect("it plays");
        a.told &= !a.heard.playing;
        let paused = was.playing && !a.heard.playing;
        if paused || a.heard.playing && a.saved.elapsed() >= SAVES {
            self.keep_audiobook_place(false);
        }
        self.show_audiobook_media(false, window, cx);
        let a = self.audiobook.as_ref().expect("it plays");
        if a.shown || was.playing != a.heard.playing || was.waits != a.heard.waits || was.seconds_left != a.heard.seconds_left {
            cx.notify();
        }
        true
    }

    fn keep_audiobook_place(&mut self, ended: bool) {
        let Some(a) = &mut self.audiobook else { return };
        a.saved = Instant::now();
        // Not what was only seen to load.
        if a.began {
            lock(&self.library).read(&a.book.hash, (a.heard.at.round() as f64, a.heard.all.round() as f64), ended);
            self.shelf.stale = true;
        }
    }

    pub fn end_audiobook(&mut self, cx: &mut Context<Self>) {
        if self.audiobook.is_none() {
            return;
        }
        self.keep_audiobook_place(false);
        self.audiobook = None;
        self.close_audiobook_sheet();
        self.hide_media(cx);
        cx.notify();
    }

    fn close_audiobook_sheet(&mut self) {
        self.dialog.take_if(|d| matches!(d, Dialog::Audiobook(_)));
    }

    /// Back to the shelf; it plays on.
    pub fn leave_player(&mut self) -> bool {
        self.audiobook.as_mut().is_some_and(|a| std::mem::take(&mut a.shown))
    }

    pub fn toggle_audiobook(&mut self, cx: &mut Context<Self>) {
        let Some(a) = &mut self.audiobook else { return };
        a.player.play(!a.heard.playing);
        a.look(true);
        self.keep_audiobook_place(false);
        cx.notify();
    }

    fn seek_audiobook(&mut self, to: f64, cx: &mut Context<Self>) {
        let Some(a) = &mut self.audiobook else { return };
        a.player.seek(to);
        a.look(true);
        self.keep_audiobook_place(false);
        cx.notify();
    }

    /// On or back: by a while, or to the next chapter.
    fn skip_audiobook(&mut self, on: bool, chapter: bool, cx: &mut Context<Self>) {
        let Some(a) = &mut self.audiobook else { return };
        a.beat.steps(on, !chapter);
        let at = a.player.now().at;
        let to = match (on, chapter) {
            (true, true) => audiobook::next(&a.starts, at),
            (false, true) => Some(audiobook::previous(&a.starts, at)),
            (true, false) => Some(at + ON),
            (false, false) => Some(at - BACK),
        };
        if let Some(to) = to {
            self.seek_audiobook(to, cx);
        }
    }

    pub fn let_go_of_audiobook(&mut self, cx: &mut Context<Self>) {
        let Some(a) = &mut self.audiobook else { return };
        match a.held.take() {
            Some(Held::Speed(at)) => {
                a.rate = speed(at);
                a.player.rate(a.rate);
            }
            Some(Held::Place(at)) => {
                let to = (at * a.heard.all) as f64;
                self.seek_audiobook(to, cx);
            }
            None => {}
        }
        cx.notify();
    }

    pub fn audiobook_key(&mut self, key: Key, cx: &mut Context<Self>) {
        let Some((playing, rate)) = self.audiobook.as_ref().map(|a| (a.heard.playing, a.rate)) else { return };
        match key {
            Key::Play if !playing => self.toggle_audiobook(cx),
            Key::Pause | Key::Stop if playing => self.toggle_audiobook(cx),
            Key::Toggle => self.toggle_audiobook(cx),
            Key::Next => self.skip_audiobook(true, true, cx),
            Key::Previous => self.skip_audiobook(false, true, cx),
            Key::Seek(way) | Key::SeekBy(way, _) => self.skip_audiobook(matches!(way, SeekDirection::Forward), false, cx),
            Key::SetPosition(MediaPosition(to)) => self.seek_audiobook(to.as_secs_f64() * rate as f64, cx),
            _ => {}
        }
    }

    pub fn render_audiobook(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let Some(a) = &self.audiobook else { return div().into_any_element() };
        if a.beat.moves() || a.heard.waits {
            window.request_animation_frame();
        }
        let (title, author, label) = (a.book.title.clone(), a.book.author.clone(), a.label());
        let bar = crate::drags_window(div().id("player-bar")).relative().h_12().flex_none().px_2().flex().items_center()
            .child(div().absolute().inset_0().px_16().flex().flex_col().items_center().justify_center()
                .child(div().max_w_full().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child(ui::said(title.clone())))
                .child(div().max_w_full().truncate().text_xs().text_color(t.faint(0.7)).child(ui::said(author.clone()))))
            .child(ui::button("MdArrowBack", 20., "Go Back", &t).occlude().on_click(cx.listener(|this, _, _, cx| {
                this.leave_player();
                cx.notify();
            })))
            .child(div().flex_1())
            .children(self.window_buttons(window));
        let cover = div().mt_4().size(px(224.)).flex_none().rounded(px(16.)).overflow_hidden().map(|el| if t.eink { el.lined(&t) } else { el.shadow_lg() });
        let cover = match self.shelf.covers.get(&a.book.hash) {
            Some(path) => cover.child(crate::covers::picture(&path, 224., 224.).size_full().rounded(px(16.)).object_fit(ObjectFit::Cover)),
            None => cover.bg(t.base200).flex().items_center().justify_center().child(icon("MdMenuBook", 48., t.faint(0.4))),
        };
        let line = |text: String, faint: f32| (!text.is_empty()).then(|| div().max_w_full().truncate().text_sm().text_color(t.faint(faint)).child(ui::said(text)));
        let names = div().w_full().flex().flex_col().items_center().gap(px(2.)).text_center()
            .child(div().max_w_full().line_clamp(2).text_size(px(18.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).child(ui::said(title)))
            .children(line(author, 0.7)).children(line(label, 0.6));

        let playing = a.heard.playing;
        let skip = |name: &'static str, size: f32, label: &'static str, on: bool, chapter: bool, cx: &mut Context<Self>| {
            pressable(beat::step_picture(&a.beat, name, size, t.text, on, !chapter), 8., label, &t).on_click(cx.listener(move |this, _, _, cx| this.skip_audiobook(on, chapter, cx)))
        };
        let label = if playing { "Pause" } else { "Play" };
        let (back, ink, round) = beat::disc(&a.beat, playing, &t).unwrap_or((t.text, t.solid, 0.5));
        let play = div().id("play").role(Role::Button).aria_label(label).relative().mx_2().size(px(64.)).flex().items_center().justify_center().rounded(px(64. * round)).bg(back).cursor_pointer()
            .when(!t.eink, |el| el.hover(|s| s.opacity(0.9)))
            .child(beat::picture(&a.beat, playing, 32., ink))
            .when(a.heard.waits, |el| el.child(crate::aloud::ring(58., &crate::theme::Theme { text: ink, ..t })))
            .on_click(cx.listener(|this, _, _, cx| this.toggle_audiobook(cx)));
        let transport = div().flex().items_center().justify_center().gap_2()
            .child(skip("MdSkipPrevious", 28., "Previous Chapter", false, true, cx))
            .child(skip("TbRewindBackward15", 24., "Back 15 Seconds", false, false, cx))
            .child(play)
            .child(skip("TbRewindForward30", 24., "Forward 30 Seconds", true, false, cx))
            .child(skip("MdSkipNext", 28., "Next Chapter", true, true, cx));

        let tile = |label: &'static str, top: AnyElement, under: SharedString, to: Page, cx: &mut Context<Self>| {
            div().id(label).role(Role::Button).aria_label(label).flex_1().min_w_0().h(px(56.)).flex().flex_col().items_center().justify_center().gap(px(2.)).rounded(px(12.))
                .bg(t.base200).lined(&t).cursor_pointer().child(top)
                .child(div().max_w_full().truncate().px_1().text_xs().text_color(t.faint(0.6)).child(under))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dialog = Some(Dialog::Audiobook(to));
                    cx.notify();
                }))
        };
        let timer = match a.heard.timer {
            Timer::ChapterEnd => "End of Chapter".into(),
            Timer::Minutes(_) => a.heard.seconds_left.map_or("Sleep Timer".into(), |s| SharedString::from(clock(s as f32, false))),
            Timer::Off => "Sleep Timer".into(),
        };
        let small = |name| icon(name, 18., t.text).into_any_element();
        let tiles = div().w_full().max_w(px(448.)).flex().gap_2()
            .child(tile("Speed", div().text_sm().font_weight(FontWeight::SEMIBOLD).child(rate(a.rate)).into_any_element(), "Speed".into(), Page::Speed, cx))
            .child(tile("Sleep Timer", small("MdAlarm"), timer, Page::Timer, cx))
            .when(!a.chapters.is_empty(), |el| el.child(tile("Chapters", small("MdChevronRight"), "Chapters".into(), Page::Chapters, cx)));
        let body = div().id("audiobook").w_full().flex().flex_col().items_center().gap_4().px_4().pb_6().pt_2()
            .child(cover).child(names)
            .child(div().w_full().max_w(px(448.)).child(ui::turned(self.scrubber(&a.heard, &a.beat, a.held, cx))))
            .child(ui::turned(transport)).child(tiles);
        div().size_full().flex().flex_col().bg(t.base100).text_color(t.text).pt(self.inset.top).pb(self.inset.bottom)
            .child(bar).child(ui::scrolls(div().flex_1().min_h_0(), body)).into_any_element()
    }

    pub fn render_audiobook_sheet(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let Some(a) = &self.audiobook else { return self.shade(cx).into_any_element() };
        let title = match page { Page::Speed => "Speed", Page::Timer => "Set Timeout", Page::Chapters => "Chapters" };
        let row = |id: usize, cx: &mut Context<Self>, act: Box<dyn Fn(&mut Audiobook)>| {
            div().id(("choice", id)).role(Role::Button).w_full().px_2().py_2().flex().items_center().gap_2().rounded_lg().cursor_pointer().text_sm().on_click(cx.listener(move |this, _, window, cx| {
                this.audiobook.iter_mut().for_each(&act);
                this.close_dialog(window, cx);
                cx.notify();
            }))
        };
        let body = match page {
            Page::Speed => div().pt_4().pb_4().child(self.speeds(cx)).into_any_element(),
            Page::Timer => ui::scrolls(div().flex_1(), div().id("times").pb_4().children(TIMES.into_iter().enumerate().map(|(i, (timer, name))| {
                row(i, cx, Box::new(move |a| {
                    a.heard.timer = timer;
                    a.until = if let Timer::Minutes(m) = timer { Some(Instant::now() + Duration::from_secs(60 * m as u64)) } else { None };
                    a.look(true);
                }))
                .child(div().size_6().flex().items_center().justify_center().when(timer == a.heard.timer, |el| el.child(icon("MdCheck", 16., t.text)))).child(name)
            }))).into_any_element(),
            Page::Chapters => ui::scrolls(div().flex_1(), div().id("audio-chapters").pb_4().children(a.chapters.iter().enumerate().map(|(i, c)| {
                let (here, start) = (a.chapter == Some(i), c.start);
                row(i, cx, Box::new(move |a| {
                    a.player.seek(start);
                    a.look(true);
                }))
                .gap_3().when(here, |el| el.lined(&t).when(!t.eink, |el| el.bg(t.base200)).child(icon("MdGraphicEq", 16., t.text)))
                .child(div().flex_1().min_w_0().truncate().when(here, |el| el.font_weight(FontWeight::SEMIBOLD)).child(ui::said(c.title.clone())))
                .child(div().flex_none().text_xs().text_color(t.faint(0.6)).child(clock(c.start as f32, false)))
            }))).into_any_element(),
        };
        let inside = div().flex_1().min_h_0().px_4().flex().flex_col().child(body);
        let head = div().relative().flex_none().h(px(44.)).flex().items_center().justify_center().font_weight(FontWeight::BOLD).child(title);
        if self.slim {
            return self.sheet_dialog(0.6, t.base100, div().relative().flex_1().min_h_0().flex().flex_col().child(head).child(inside), cx);
        }
        let close = glyph("MdClose", 18., 6., "Close", &t).absolute().right_2().top_1().on_click(cx.listener(|this, _, window, cx| {
            this.close_dialog(window, cx);
            cx.notify();
        }));
        self.placed(0.6, self.shade(cx), ui::dialog_box(420., &t).max_h(window.viewport_size().height * 0.85).child(head.child(close)).child(inside))
    }
}
