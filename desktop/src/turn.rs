//! Readest's Paging Animation, with its times and curves: Push and Slide move the pages themselves, Page
//! Curl and Page Flip a picture of one (see the core's `turn`).

use crate::{
    Readest,
    motion::{Bezier, Moment, curve, part},
    reader::{Reader, Said, Shot},
    theme,
};
use gpui::{AnyElement, App, BoxShadow, Context, Corners, RenderImage, ScrollDelta, ScrollEvent, ScrollSource, TouchPhase, Window, canvas, div, linear_color_stop, linear_gradient, point, prelude::*, px};
use readest_core::{
    phone,
    reader::Ask,
    section,
    turn::{Flip, Sheet, curl, curled, mirror},
};
use std::{cell::OnceCell, collections::VecDeque, fmt::Write, rc::Rc, sync::Arc, time::Instant};

/// Readest's names for them.
pub const STYLES: [(&str, &str); 4] = [("push", "Push"), ("slide", "Slide"), ("curl", "Page Curl"), ("flip", "Page Flip")];

const SLIDE: Bezier = (0.25, 0.46, 0.45, 0.94);
/// Of a PDF's pages that push each other.
const SETTLE: Bezier = (0.2, 0., 0.2, 1.);
/// So many pixels of moving paper are made anew for every frame at most; on a finer screen it is less sharp until it lies.
const MOST: f32 = 2_500_000.;

/// One page gives way to another.
pub struct Turning {
    from: Arc<Shot>,
    /// What is before and after it, as far as it is known. A turn by itself goes to what is shown since.
    beside: [Option<Arc<Shot>>; 2],
    goes: Goes,
    /// How far it was when it was last seen: 1 is a page on, and -1 one back. And which way that is.
    way: f32,
    forward: bool,
    flip: Option<(Flip, Instant)>,
    /// The page that moves, and of a spread what is under it, which is on its back.
    sheets: Option<(Sheet, Sheet)>,
    frame: Option<Arc<RenderImage>>,
    /// The same two as the graphics card has them, painted once.
    leaves: [Rc<OnceCell<gpui::Apart>>; 2],
}

enum Goes {
    /// By itself, on or back; from the first frame on, so that none of it is missed.
    Alone(bool, Option<Moment>),
    Held,
    /// Let go of there, to there, in so many ms; and how much faster than that a throw made it, 0 to 1.
    Settles(f32, f32, Moment, f32, f32),
}

impl Turning {
    pub fn new(from: Arc<Shot>, forward: bool) -> Self {
        Self { from, beside: [None, None], goes: Goes::Alone(forward, None), way: 0., forward, flip: None, sheets: None, frame: None, leaves: Default::default() }
    }

    /// What a finger is about to pull into sight came.
    pub fn found(&mut self, by: isize, page: Option<Arc<Shot>>) {
        self.beside[usize::from(by > 0)] = page;
    }

    /// Lets go of the last picture made.
    pub fn end(self, window: &mut Window, cx: &mut App) {
        if let Some(frame) = self.frame {
            cx.drop_image(frame, Some(window));
        }
    }
}

/// A finger that slides over the page.
pub struct Swipe {
    /// Where it was put down, and since when.
    from: (f32, f32),
    since: Instant,
    /// Up or down, not to a side; and then maybe with the ruler.
    upright: bool,
    ruler: bool,
    /// How far it went, and how far that was when it was known to slide: to the right, or down.
    far: f32,
    before: f32,
    /// Of one that goes up or down, how far it went to a side.
    aside: f32,
    /// Where it was in the last moments.
    lately: VecDeque<(Instant, f32)>,
    /// How far on another turn had the pages when this finger took them over.
    caught: Option<f32>,
    /// It began at the edge, with this much light: it sets that.
    light: Option<f32>,
}

/// A finger on a page that is larger than the window, or on a strip.
pub struct Pan {
    /// What it first goes along is what it moves for good: nothing if that is at its end there, as in a browser.
    takes: bool,
    /// The page was at its left edge, at its right one.
    edges: (bool, bool),
    since: Instant,
    /// How far it went; none once it is gone, and what it threw rolls on.
    far: Option<(f32, f32)>,
}

impl Reader {
    /// A table that is wider than the page scrolls in place, and the page has nothing of that. One that takes all of a page lets
    /// a finger go on to the next from its edge, as in Readest's scrollable.ts.
    pub fn slides_table(&mut self, e: &ScrollEvent, (x, y): (f32, f32), at: (f32, f32), window: &Window) -> bool {
        let touch = e.source == ScrollSource::Touch;
        if !touch || e.touch_phase == TouchPhase::Started {
            self.slides_on = self.page.as_ref().and_then(|p| {
                let w = p.wide.iter().find(|w| w.rect.contains(at.0, at.1))?;
                let leaves = touch && p.strip.is_none() && w.beyond.1 > 4. && if x > 0. { w.at.0 <= 1. } else { w.at.0 >= w.beyond.0 - 1. };
                let takes = if x.abs() > y.abs() { w.beyond.0 > 4. && !leaves } else { w.beyond.1 > 4. };
                takes.then_some((w.section, w.which))
            });
        }
        let Some((section, which)) = self.slides_on else { return false };
        let free = window.free_scroll();
        self.ask(Ask::Slide(section, which, if touch { (-f32::from(free.x), -f32::from(free.y)) } else { (-x, -y) }));
        true
    }
}

impl Swipe {
    fn went(&mut self, by: f32) {
        self.far += by;
        self.lately.push_back((Instant::now(), self.far));
        while self.lately.len() > 2 && self.lately[1].0.elapsed().as_millis() > 90 {
            self.lately.pop_front();
        }
    }

    /// Since it last moved, in ms.
    fn rests(&self) -> f32 {
        self.lately.back().map_or(f32::MAX, |l| l.0.elapsed().as_secs_f32() * 1000.)
    }

    /// How fast it goes, in px a ms, over the last 90 ms or between the last two places; not at all if it rests.
    fn speed(&self, last: bool) -> f32 {
        let from = if last { self.lately.len().checked_sub(2).and_then(|i| self.lately.get(i)) } else { self.lately.front() };
        let (Some(from), Some(to)) = (from, self.lately.back()) else { return 0. };
        if self.rests() > 80. { 0. } else { (to.1 - from.1) / ((to.0 - from.0).as_secs_f32() * 1000.).max(1.) }
    }
}

fn in_out(t: f32) -> f32 {
    if t < 0.5 { 2. * t * t } else { 1. - (1. - t) * (1. - t) * 2. }
}

fn out(t: f32) -> f32 {
    1. - (1. - t) * (1. - t)
}

impl Readest {
    /// Whether going from one page to the next is seen.
    pub fn turns_pages(&self) -> bool {
        let s = &self.settings;
        let whole = |p: &Shot| p.zoom <= 1. && s.zoom_mode == "fit-page";
        s.animated && !self.theme.eink && !s.scrolled && self.reader.as_ref().is_some_and(|r| !r.fixed || r.page.as_ref().is_some_and(|p| whole(p)))
    }

    /// A finger slides over a page that turns: to a side it takes the page with it, up it has the bars come or go.
    pub fn swiped(&mut self, e: &ScrollEvent, (x, y): (f32, f32), at: (f32, f32), window: &mut Window, cx: &mut Context<Self>) {
        let (follows, disabled) = (self.turns_pages(), self.settings.disable_swipe);
        let push = self.settings.page_turn_style == "push";
        let light = (e.touch_phase == TouchPhase::Started && y != 0. && self.slides_light(at.0)).then(|| self.lit());
        let Some(r) = &mut self.reader else { return };
        match e.touch_phase {
            TouchPhase::Started => {
                let upright = y != 0.;
                if r.selection.is_some() || r.chosen.is_some() || r.over.is_some() || !upright && disabled {
                    return;
                }
                let mut swipe = Swipe { from: at, since: Instant::now(), upright, ruler: upright && self.settings.reading_ruler_enabled && r.ruler.has(r.down(at)), far: 0., before: x + y, aside: f32::from(window.free_scroll().x), lately: VecDeque::new(), caught: None, light };
                swipe.went(x + y);
                if !upright {
                    r.hide_bars();
                    let mut beside = [None, None];
                    if let Some(turn) = r.turning.take() {
                        // Pushed pages go on from where they are; others lie at once.
                        if push && !r.fixed {
                            let to = match turn.goes {
                                Goes::Alone(on, _) => if on { 1. } else { -1. },
                                Goes::Held => 0.,
                                Goes::Settles(_, to, ..) => to,
                            };
                            swipe.caught = Some(turn.way - to);
                            if to != 0. {
                                beside[usize::from(to < 0.)] = Some(turn.from.clone());
                            }
                        }
                        turn.end(window, cx);
                    }
                    if follows && let Some(from) = r.page.clone() {
                        r.turning = Some(Turning { beside, goes: Goes::Held, ..Turning::new(from, (x > 0.) == r.rtl()) });
                        // The one that comes into sight first.
                        let first = if (x > 0.) == r.rtl() { 1 } else { -1 };
                        r.ask(Ask::Peek(first));
                        r.ask(Ask::Peek(-first));
                    }
                }
                r.swipe = Some(swipe);
            }
            TouchPhase::Moved => {
                let Some(swipe) = &mut r.swipe else { return };
                swipe.went(if swipe.upright { y } else { x });
                swipe.aside += f32::from(window.free_scroll().x);
                if let Some(from) = swipe.light {
                    let far = swipe.far;
                    if far.abs() >= 18. || r.light.now.is_some() {
                        self.slide_light(from, far, false);
                    }
                    return cx.notify();
                }
                if swipe.ruler {
                    let (from, to) = (swipe.from.1, swipe.from.1 + swipe.far);
                    // Its middle goes where the finger is.
                    let top = from - r.ruler.high() / 2.;
                    self.drag_ruler((from, top), to);
                    return cx.notify();
                }
                // As far down it is for a bookmark; not from the window's edge, where the system has its own.
                if let Some(pulled) = &mut r.pulled {
                    pulled.far = swipe.far;
                } else if swipe.upright && swipe.far >= 18. && swipe.from.1 >= 10. && !self.settings.disable_pull_down_to_bookmark {
                    if std::mem::take(&mut r.bars) {
                        r.swipe = None;
                    } else {
                        r.pulled = Some(crate::page::Pulled::new(swipe.far, r.page.as_ref().is_some_and(|p| p.bookmarked)));
                    }
                }
            }
            TouchPhase::Ended | TouchPhase::Cancelled => {
                // What it did doesn't roll on.
                window.prevent_default();
                let Some(swipe) = r.swipe.take() else { return };
                let on_purpose = e.touch_phase == TouchPhase::Ended;
                if let Some(from) = swipe.light {
                    if swipe.far.abs() >= 18. {
                        self.slide_light(from, swipe.far, true);
                    }
                } else if swipe.ruler {
                    self.ruler_dragged();
                } else if let Some(pulled) = &mut r.pulled {
                    if pulled.let_go() && on_purpose {
                        r.ask(Ask::Bookmark);
                    }
                } else if swipe.upright {
                    let straight = swipe.far.abs() > swipe.aside.abs() * 2. && swipe.aside.abs() < r.style.width * 0.3;
                    r.bars = swipe.far < -10. && straight && !r.bars && on_purpose;
                } else {
                    self.swipe_ends(swipe, on_purpose);
                }
            }
        }
        cx.notify();
    }

    /// A finger moves a page any way there is more of it, and turns it only if it pulls it past its edge.
    pub fn pan(&mut self, e: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (locked, disabled) = (self.settings.lock_horizontal_pan, self.settings.disable_swipe);
        let free = window.free_scroll();
        let (x, y) = (f32::from(free.x), f32::from(free.y));
        let Some(r) = &mut self.reader else { return };
        let Some(p) = r.page.clone() else { return };
        let (scrolled, sideways) = (p.strip.is_some(), p.sideways);
        let down = !sideways || p.beyond.1 > 1.;
        if e.touch_phase == TouchPhase::Started {
            let edges = (p.aside <= 1., p.aside >= p.beyond.0 - 1.);
            let across = !locked && x != 0. && (sideways || if x > 0. { !edges.0 } else { !edges.1 });
            let along = down && y != 0. && (scrolled && !sideways || if y > 0. { p.above > 1. } else { p.above < p.beyond.1 - 1. });
            r.pan = Some(Pan { takes: across || along, edges, since: Instant::now(), far: Some((0., 0.)) });
            if scrolled {
                r.hide_bars();
            }
        }
        let Some(pan) = &mut r.pan else { return };
        pan.far = pan.far.map(|far| (far.0 + x, far.1 + y));
        let (takes, edges, passed) = (pan.takes, pan.edges, pan.since.elapsed().as_secs_f32() * 1000.);
        let gone = if e.touch_phase == TouchPhase::Ended { pan.far.take() } else { None };
        if takes {
            r.ask(Ask::Scroll(-x, if down { -y } else { 0. }));
        }
        let Some(far) = gone.filter(|_| !scrolled) else { return };
        let past = if far.0 < 0. { edges.1 } else { edges.0 };
        if past && !disabled && far.0.abs() > far.1.abs() && far.0.abs() > 30. && far.0.abs() / passed > 0.2 {
            window.prevent_default();
            let on = if r.rtl() { far.0 } else { -far.0 };
            self.turn_whole(on.signum() as isize);
        } else if far.1 < -10. && far.1.abs() > far.0.abs() * 2. {
            if p.beyond.1 <= 1. {
                r.bars = !r.bars;
            }
        } else {
            r.hide_bars();
        }
        cx.notify();
    }

    /// Turns a page that was larger or smaller than it is to a whole one.
    fn turn_whole(&mut self, by: isize) {
        let Some(r) = &mut self.reader else { return };
        if r.fixed && !r.style.settings.scrolled && r.page.as_ref().is_some_and(|p| p.zoom != 1.) {
            r.ask(Ask::Zoom(1., None));
            r.ask(Ask::Turn(by));
            self.set(|s| s.zoom_level = 100.);
        } else {
            r.ask(Ask::Turn(by));
        }
    }

    /// How far a finger has the page: 1 is a page on, and -1 one back.
    fn pulled(&self, swipe: &Swipe) -> f32 {
        let r = self.reader.as_ref().expect("an open book");
        let (width, on) = (r.style.width, if r.rtl() { 1. } else { -1. });
        match self.settings.page_turn_style.as_str() {
            "push" if !r.fixed => (swipe.caught.unwrap_or(0.) + swipe.far * on / width).clamp(-1., 1.),
            // What a page is known by to be pulled isn't seen; and it doesn't go the other way.
            style => {
                let way = swipe.before * on;
                let hidden = if matches!(style, "push" | "slide") { swipe.before.abs() } else { 0. };
                ((swipe.far * on * way.signum() - hidden) / width).clamp(0., 1.) * way.signum()
            }
        }
    }

    /// The finger is gone: the page goes on, or back, as Readest judges it.
    pub fn swipe_ends(&mut self, swipe: Swipe, on_purpose: bool) {
        let from = self.pulled(&swipe);
        let style = self.settings.page_turn_style.clone();
        let Some(r) = &mut self.reader else { return };
        let (width, on) = (r.style.width, if r.rtl() { 1. } else { -1. });
        let (far, passed) = (swipe.far * on, swipe.since.elapsed().as_secs_f32() * 1000.);
        let Some(turn) = &mut r.turning else {
            // The page stayed where it was: only the whole of it counts.
            let turns = if r.fixed { far.abs() > 30. && far.abs() / passed > 0.2 } else { far.abs() / passed >= 0.05 };
            if turns && on_purpose {
                self.turn_whole(far.signum() as isize);
            }
            return;
        };
        let way = swipe.before * on;
        let there = |by: f32| turn.beside[usize::from(by > 0.)].is_some();
        let (mut to, mut lasts, mut thrown) = (0., 300., 0.);
        let boost = |speed: f32, least: f32, most: f32| ((speed.abs() - least) / (most - least)).clamp(0., 1.);
        match style.as_str() {
            "push" if !r.fixed => {
                let speed = swipe.speed(true) * on;
                let by_speed = speed * 2.;
                let by_way = if far.abs() > width * 0.06 { far.signum() } else { 0. };
                let more = if by_speed.abs() > by_way.abs() { by_speed } else { by_way };
                // A page that was caught is judged from where it was going.
                to = (if swipe.caught.is_some() { 0. } else { far / width } + 0.5 + more).floor().clamp(-1., 1.);
            }
            _ => {
                let (part, speed) = ((far * way.signum() / width).clamp(0., 1.), swipe.speed(false) * on * way.signum());
                let turns = if matches!(style.as_str(), "push" | "slide") { part + speed * 240. / width > 0.5 } else { far * way.signum() / passed > 0.3 || part > 0.5 };
                if turns {
                    to = way.signum();
                }
                let left = (to - from).abs();
                match style.as_str() {
                    "push" => lasts = (240. * left / (speed.abs() / 0.3).clamp(1., 2.)).max(60.),
                    "slide" => {
                        thrown = if speed * if turns { 1. } else { -1. } > 0. { boost(speed, 0.2, 1.) } else { 0. };
                        lasts = 450. * left;
                        if thrown > 0. {
                            lasts = (lasts / (1. + thrown)).max(lasts.min(90.));
                        }
                    }
                    _ => lasts = if speed.abs() > 0.3 { left * width / speed.abs() } else { 240. * left }.clamp(100., 240.),
                }
            }
        }
        if !on_purpose {
            to = 0.;
        }
        if to != 0. && !there(to) {
            // It is the book's end, or the finger was faster than the page.
            r.turning = None;
            return r.ask(Ask::Turn(to as isize));
        }
        if let Some((flip, _)) = &mut turn.flip {
            flip.let_go(to != 0., swipe.rests() / 1000.);
        }
        turn.goes = Goes::Settles(from, to, Moment::now(), lasts, thrown);
        if to != 0. {
            let _ = r.asks.send(Ask::Turn(to as isize));
        }
    }

    /// The page area while one page gives way to another; none once the new one lies there.
    pub fn render_turn(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Vec<AnyElement>> {
        let held = self.reader.as_ref()?.swipe.as_ref().filter(|s| !s.upright).map(|s| (self.pulled(s), s.from.0));
        let r = self.reader.as_mut()?;
        let mut turn = r.turning.take()?;
        let (shown, width, fixed) = (r.page.clone()?, r.style.width, r.fixed);
        let style = self.settings.page_turn_style.clone();
        let flips = style == "flip" && !shown.spread;
        // On phones Readest has other times for what isn't pushed.
        let (mut lasts, ease): (f32, fn(f32) -> f32) = match style.as_str() {
            "curl" | "flip" if phone() => (240., |t| t),
            "slide" if phone() => (450., in_out),
            "curl" | "flip" => (450., in_out),
            "slide" => (300., |t| curve(SLIDE, t)),
            _ if fixed => (240., |t| curve(SETTLE, t)),
            _ => (300., out),
        };
        let (mut moving, way) = match &mut turn.goes {
            Goes::Alone(on, begun) => {
                let t = part(*begun.get_or_insert_with(Moment::now), 0., lasts);
                (t < 1., ease(t) * if *on { 1. } else { -1. })
            }
            Goes::Held => (true, held.map_or(0., |h| h.0)),
            Goes::Settles(from, to, since, takes, thrown) => {
                lasts = *takes;
                let t = part(*since, 0., lasts);
                let eased = match style.as_str() {
                    "slide" => in_out(t) * (1. - *thrown / 3.) + (1. - (1. - t).powi(3)) * *thrown / 3.,
                    "curl" | "flip" => t,
                    _ => ease(t),
                };
                (t < 1., *from + (*to - *from) * eased)
            }
        };
        if way != 0. {
            turn.forward = way > 0.;
        }
        let (forward, from) = (turn.forward, turn.from.clone());
        let alone = matches!(turn.goes, Goes::Alone(..));
        let beside = if alone { Some(shown.clone()) } else { turn.beside[usize::from(forward)].clone() };
        // Where nothing is, or isn't yet, nothing gives way.
        let Some(to) = beside else {
            if !matches!(turn.goes, Goes::Held) {
                turn.end(window, cx);
                return None;
            }
            self.reader.as_mut()?.turning = Some(turn);
            return Some(vec![self.leaf(&from, cx).into_any_element()]);
        };
        if flips {
            let (flip, last) = turn.flip.get_or_insert_with(|| {
                let across = held.map_or(0.9, |h| if shown.rtl { 1. - h.1 / width } else { h.1 / width });
                (if alone { Flip::new(!forward) } else { Flip::hold(!forward, across) }, Instant::now())
            });
            let passed = last.elapsed().as_secs_f32();
            *last = Instant::now();
            if matches!(turn.goes, Goes::Held) { flip.pull(way.abs(), passed) } else { moving = flip.advance(passed) }
        }
        turn.way = way;
        let (there, around) = match turn.goes {
            Goes::Alone(..) => (true, &to),
            Goes::Held => (false, &from),
            // The page gone to is told of in a moment.
            Goes::Settles(_, end, since, ..) => (end == 0. || !Arc::ptr_eq(&shown, &from) || since.past() > 1., if end == 0. { &from } else { &to }),
        };
        if !moving && there {
            turn.end(window, cx);
            return None;
        }
        let turned = way.abs();
        if !matches!(turn.goes, Goes::Held) {
            window.request_animation_frame();
        }
        let whole = |v: f32| px((v * window.scale_factor()).round() / window.scale_factor());
        let rtl = shown.rtl;
        let layers = match style.as_str() {
            "slide" => {
                // The page that goes, or comes back, is over the other, with a shadow about it.
                let ((under, over), away) = if forward { ((&to, &from), turned) } else { ((&from, &to), 1. - turned) };
                let shadow = BoxShadow { color: gpui::black().opacity(0.35), offset: point(px(0.), px(0.)), blur_radius: px(24.), spread_radius: px(0.), inset: false };
                let over = self.leaf(over, cx).left(whole(if rtl { width } else { -width } * away));
                let over = if phone() {
                    // There it is only at the edge that is seen.
                    let (dark, clear) = (linear_color_stop(gpui::black().opacity(0.35), 0.), linear_color_stop(gpui::black().opacity(0.), 1.));
                    over.child(div().absolute().top_0().bottom_0().w(px(28.)).bg(linear_gradient(if rtl { 270. } else { 90. }, dark, clear)).map(|el| if rtl { el.left(px(-28.)) } else { el.left(px(width)) }))
                } else {
                    over.shadow(vec![shadow])
                };
                vec![self.leaf(under, cx).into_any_element(), over.into_any_element()]
            }
            "curl" | "flip" => {
                // On phones a page that comes back curls back over; elsewhere Readest has the one that goes curl the other way.
                let returns = !forward && (flips || phone());
                let mirrored = rtl != (!forward && !returns);
                let (moves, under) = if returns { (&to, &from) } else { (&from, &to) };
                if Window::PAINTS_LEAVES {
                    let size = (width, self.reader.as_ref()?.style.height);
                    let (corners, shadow) = match &turn.flip {
                        Some((flip, _)) => flip.flipped(mirrored),
                        None => (curled(size, if returns { 1. - turned } else { turned }, to.spread, mirrored), [0.; 3]),
                    };
                    let corners = corners.into_iter().map(|[x, y, q, u, v, shade, high, kind]| gpui::LeafCorner { at: [x, y, q, 0.], page: [u, v], shade, high, kind, ..Default::default() }).collect();
                    let [page, back] = turn.leaves.clone();
                    let mut once = |of: &Arc<Shot>, kept: &Rc<OnceCell<gpui::Apart>>| kept.get().is_none().then(|| self.leaf(of, cx));
                    let parts = [once(moves, &page), if to.spread { once(under, &back) } else { None }];
                    let paper = canvas(
                        move |b, window, cx| parts.map(|part| part.map(|part| {
                            let mut part = div().w(b.size.width).h(b.size.height).relative().child(part).into_any_element();
                            part.prepaint_as_root(b.origin, b.size.into(), window, cx);
                            part
                        })),
                        move |b, parts, window, cx| {
                            for (part, kept) in parts.into_iter().zip([&page, &back]) {
                                if let Some(mut part) = part {
                                    let _ = kept.set(window.paint_apart(b, |window| part.paint(window, cx)));
                                }
                            }
                            if let Some(page) = page.get().cloned() {
                                window.paint_leaf(b, gpui::Leaf { page, back: back.get().cloned(), corners, size: size.into(), mirrored, shadow });
                            }
                        },
                    );
                    let layers = vec![self.leaf(under, cx).into_any_element(), paper.absolute().inset_0().into_any_element()];
                    self.reader.as_mut()?.turning = Some(turn);
                    return Some(layers);
                }
                if turn.sheets.is_none() {
                    let back = if to.spread { self.sheet(under, window, cx) } else { Sheet::new(1, 1, [0; 3]) };
                    let mut sheets = (self.sheet(moves, window, cx), back);
                    if mirrored {
                        for sheet in [&mut sheets.0, &mut sheets.1] {
                            mirror(&mut sheet.pixels, sheet.width);
                        }
                    }
                    turn.sheets = Some(sheets);
                }
                let (page, back) = turn.sheets.as_ref().expect("made above");
                let mut pixels = match &turn.flip {
                    Some((flip, _)) => flip.draw(page),
                    None => curl(page, back, (width, self.reader.as_ref()?.style.height), if returns { 1. - turned } else { turned }, to.spread),
                };
                if mirrored {
                    mirror(&mut pixels, page.width);
                }
                let picture = image::RgbaImage::from_raw(page.width as u32, page.height as u32, pixels).expect("a page's pixels");
                let picture = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(picture)]));
                if let Some(last) = turn.frame.replace(picture.clone()) {
                    cx.drop_image(last, Some(window));
                }
                let paper = canvas(|_, _, _| (), move |b, _, window, _| drop(window.paint_image(b, b, Corners::default(), picture.clone(), 0, false)));
                vec![self.leaf(under, cx).into_any_element(), paper.absolute().inset_0().into_any_element()]
            }
            _ => {
                // Only the pages move: what is around them is the new one's at once.
                let way = if forward != rtl { -1. } else { 1. };
                let beside = |shot: &Arc<Shot>, x: f32| div().absolute().top_0().left(whole(x)).size_full().child(self.render_page(Some(shot.clone()), true)).children(Self::bubbles_on(shot)).into_any_element();
                let mut layers: Vec<_> = self.textured(self.theme.paper, cx).map(|t| t.into_any_element()).into_iter().collect();
                layers.extend([beside(&from, way * width * turned), beside(&to, way * width * (turned - 1.))]);
                layers.extend(self.render_around(around, false));
                layers.extend(around.bookmarked.then(|| crate::page::ribbon().into_any_element()));
                layers
            }
        };
        self.reader.as_mut()?.turning = Some(turn);
        Some(layers)
    }

    /// All of a page as it lies there.
    fn leaf(&self, shot: &Arc<Shot>, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(theme::hsla(self.theme.paper))
            .children(self.textured(self.theme.paper, cx))
            .child(self.render_page(Some(shot.clone()), true))
            .children(Self::bubbles_on(shot))
            .children(self.render_around(shot, false))
            .when(shot.bookmarked, |el| el.child(crate::page::ribbon()))
    }

    /// The same as pixels.
    fn sheet(&self, shot: &Arc<Shot>, window: &Window, cx: &mut Context<Self>) -> Sheet {
        let r = self.reader.as_ref().expect("an open book");
        let (t, s) = (self.theme, &r.style);
        let scale = s.scale * (MOST / (s.width * s.height * s.scale * s.scale)).sqrt().min(1.);
        // Blue first, as GPUI has its pictures.
        let color = |c: u32| { let [r, g, b] = theme::bytes(c); [b, g, r] };
        let mut sheet = Sheet::new((s.width * scale).round() as usize, (s.height * scale).round() as usize, color(t.paper));
        if let Some((image, fit, opacity)) = self.texture_here(t.paper, cx) {
            let own = image.size(0);
            crate::texture::places(&image, &fit, (s.width, s.height), |place, by| {
                let pixels = image.as_bytes(0).unwrap_or_default();
                sheet.lay((i32::from(own.width) as usize, i32::from(own.height) as usize, pixels), (place.0 * scale, place.1 * scale), by * scale, opacity);
            });
        }
        crate::page::flat(self, shot, scale, scale / window.scale_factor(), &mut sheet);
        if shot.vertical {
            for (image, [x, y, ..]) in self.strips(shot) {
                let own = image.size(0);
                let own = (i32::from(own.width) as usize, i32::from(own.height) as usize);
                sheet.lay((own.0, own.1, image.as_bytes(0).unwrap_or_default()), (x * scale, y * scale), scale / window.scale_factor(), 1.);
            }
        } else if let Some(around) = self.around_as_html(shot) {
            let image = crate::reader::picture(section::label(&around, s.width, s.height, scale));
            let own = image.size(0);
            sheet.lay((i32::from(own.width) as usize, i32::from(own.height) as usize, image.as_bytes(0).unwrap_or_default()), (0., 0.), 1., 1.);
        }
        sheet
    }

    /// The header and the footer, as `render_around` has them.
    // ponytail: without the ticks of the bar and the battery's outline, for the half second this is seen.
    fn around_as_html(&self, shot: &Shot) -> Option<String> {
        let (t, s) = (self.theme, &self.settings);
        let Said { title, left, clock, battery, place } = self.said(shot);
        let size = if s.header_footer_font_size > 0. { s.header_footer_font_size } else { 12. };
        let [above, below] = self.bands(size);
        let color = theme::written(self.around_color());
        let text = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;");
        let weight = if t.eink { 400 } else { 300 };
        let mut html = format!(
            "<style>body{{margin:0}} div{{white-space:nowrap}} .l{{position:absolute;display:flex;align-items:center;gap:8px;font:{weight} {size}px/1.5 Inter;color:#{color:06x}}} .z{{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis}}</style>",
        );
        if let Some(title) = title {
            let _ = write!(html, "<div class=l style='top:{}px;height:{}px;left:{}px;right:{}px'><div class=z>{}</div></div>", above.0, above.1, above.2, above.3, text(&title));
        }
        if s.show_footer {
            let _ = write!(html, "<div class=l style='bottom:0;height:{}px;left:{}px;right:{}px'>", below.1, below.2, below.3);
            let zone = if s.show_sticky_progress_bar {
                let _ = write!(html, "<div style='flex:1;height:6px;border:1px solid #{color:06x}66;border-radius:4px'><div style='width:{}%;height:6px;background:#{color:06x}80'></div></div>", shot.progress * 100.);
                "<div>"
            } else {
                "<div class=z>"
            };
            if let Some(left) = left {
                let _ = write!(html, "{zone}{}</div>", text(&crate::words::said(&left)));
            }
            let status: Vec<_> = clock.into_iter().chain(battery.map(|b| b.to_string()).filter(|_| s.show_battery_percentage)).collect();
            let _ = write!(html, "<div>{}</div>{}<div style='text-align:right'>{}</div></div></div>", status.join(" "), zone, text(&place.unwrap_or_default()));
        }
        Some(html)
    }
}

impl Reader {
    /// Whether a finger slid far to a side, to the right, once it is gone.
    pub fn slid(&mut self, e: &ScrollEvent, window: &mut Window) -> Option<bool> {
        let ScrollDelta::Pixels(by) = e.delta else { return None };
        if e.source != ScrollSource::Touch {
            return None;
        }
        self.slides = if e.touch_phase == TouchPhase::Started { 0. } else { self.slides } + f32::from(by.x);
        if e.touch_phase != TouchPhase::Ended {
            return None;
        }
        window.prevent_default();
        Some(std::mem::take(&mut self.slides)).filter(|far| far.abs() > 50.).map(|far| far > 0.)
    }
}
