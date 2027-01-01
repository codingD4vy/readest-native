//! Magnify pages with two fingers or Ctrl and the wheel. PDFs repaint at the new scale once the gesture ends.
//! Steps glide, as in Readest. See its useIframeEvents.ts and `pinchZoom` of foliate-js.

use crate::{Readest, motion::{self, EASE_OUT, Moment, Spring, curve, part}, reader::{Reader, Shot}};
use gpui::{Context, PinchEvent, Task, TouchPhase, Window};
use readest_core::{reader::Ask, section::Rect};
use std::time::{Duration, Instant};

/// How long a step glides, in ms.
const GLIDE: f32 = 150.;
/// Notches of a wheel come slower than what a touchpad sends: until then another may follow.
const NOTCH_SETTLES: Duration = Duration::from_millis(300);
const SETTLES: Duration = Duration::from_millis(120);
/// A pinch that takes no longer is a quick one.
const QUICK: Duration = Duration::from_millis(250);
/// And how near the fingers have to come for it, of how far apart they were: a small one only makes the page smaller.
const CLOSE: f32 = 0.75;
/// How near to 100% a zoom is caught, and how far it has to go to be free again; as logarithms.
const CATCHES: f32 = 0.07;
const FREES: f32 = 0.13;

type Point = (f32, f32);

/// How a step goes to its end.
#[derive(Clone, Copy)]
enum Glide {
    Eases(Moment),
    /// Into its place at 100%, with a bounce, or out of it.
    Springs(Spring),
}

impl Glide {
    fn springs(held: f32) -> Self {
        let mut s = Spring::at(0.);
        s.aim(1., 260., held);
        Self::Springs(s)
    }

    /// How much of it is done, and whether it goes on.
    fn now(&self) -> (f32, bool) {
        match self {
            Self::Eases(since) => {
                let t = part(*since, 0., GLIDE);
                (curve(EASE_OUT, t), t < 1.)
            }
            Self::Springs(s) => {
                let (at, _, moves) = s.now();
                (at, moves)
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Strip {
    Down,
    Across { rtl: bool },
}

pub struct Pinch {
    ratio: f32,
    /// Where the fingers have it, which may be elsewhere while 100% holds it.
    fingers: f32,
    begun: Instant,
    /// How far apart they are of what they were at first, wherever the page can go no further.
    apart: f32,
    /// Whether it is held there; and it isn't caught before it was away from there.
    snapped: bool,
    armed: bool,
    /// What was under the fingers at first, or the pointer, and where that is to be.
    from: Point,
    to: Point,
    /// They went far enough apart, or together, for it to be meant.
    pub meant: bool,
    /// Where the pages were at first, all together, and how large their part of the window is.
    pages: Rect,
    view: Point,
    header: f32,
    /// In a strip there are more pages, down or sideways.
    strip: Option<Strip>,
    /// Where they were seen as the last step was made, and when.
    glides: Option<([f32; 3], Glide)>,
    /// How far it was when the pages were asked for in another size, which aren't there yet.
    asked: Option<(f32, Point)>,
    settles: Option<Task<()>>,
}

/// Where a pinch has the pages now: their corner, and how much larger they are.
#[derive(Clone, Copy)]
pub struct Stretched {
    from: Point,
    to: [f32; 3],
    /// That changes without anybody doing something.
    pub glides: bool,
}

impl Stretched {
    pub fn ratio(&self) -> f32 {
        self.to[2]
    }

    /// Where that brings a part of the page.
    pub fn place(&self, r: &mut Rect) {
        let [x, y, by] = self.to;
        *r = Rect { x: x + (r.x - self.from.0) * by, y: y + (r.y - self.from.1) * by, width: r.width * by, height: r.height * by };
    }
}

impl Pinch {
    fn new(shot: &Shot, view: Point, header: f32, at: Point, fixed: bool) -> Self {
        let (pages, strip) = Self::bounds(shot, fixed);
        Self { ratio: 1., fingers: 1., begun: Instant::now(), apart: 1., snapped: false, armed: false, from: at, to: at, meant: false, pages, view, header, strip, glides: None, asked: None, settles: None }
    }

    fn bounds(shot: &Shot, fixed: bool) -> (Rect, Option<Strip>) {
        if !fixed && shot.strip.is_none() {
            // Include the page margins, even when the last column is empty.
            return (Rect { x: -shot.aside, y: -shot.above, width: shot.size.0 * shot.zoom, height: shot.size.1 * shot.zoom }, None);
        }
        // A horizontal strip fits the window's height at 100%. The sharp tiles can cover only part of it.
        if shot.sideways && let Some((at, width)) = shot.scrolls {
            let height = shot.size.1 * shot.zoom;
            let x = if shot.rtl { shot.size.0 - width + at } else { -at };
            let y = if height <= shot.size.1 + 1. { (shot.size.1 - height) / 2. } else { -shot.aside };
            return (Rect { x, y, width, height }, Some(Strip::Across { rtl: shot.rtl }));
        }
        (crate::page::all_of(shot), shot.strip.map(|_| Strip::Down))
    }

    /// What was at the first point stays under the second, as far as the pages can go there. Those that aren't larger
    /// than the window are in its middle.
    fn end(&self) -> [f32; 3] {
        let start = |start: f32, size: f32, view: f32, from: f32, to: f32, strip: Option<Strip>| {
            let (free, room) = (to - (from - start) * self.ratio, view - size * self.ratio);
            match strip {
                Some(Strip::Down) => free,
                Some(Strip::Across { rtl }) if room >= 0. => if rtl { room } else { 0. },
                None if room >= -1. => room / 2.,
                _ => free.clamp(room, 0.),
            }
        };
        let (p, v) = (&self.pages, self.view);
        let (across, down) = match self.strip { Some(Strip::Down) => (None, self.strip), _ => (self.strip, None) };
        // Match the final PDF layout, including the space reserved for its header.
        let h = self.header;
        let y = h + start(p.y - h, p.height, v.1 - h, self.from.1 - h, self.to.1 - h, down);
        [start(p.x, p.width, v.0, self.from.0, self.to.0, across), y, self.ratio]
    }

    pub fn now(&self) -> Stretched {
        let (end, from) = (self.end(), (self.pages.x, self.pages.y));
        let Some((was, since)) = &self.glides else { return Stretched { from, to: end, glides: false } };
        let (k, glides) = since.now();
        Stretched { from, to: std::array::from_fn(|i| was[i] + (end[i] - was[i]) * k), glides }
    }

    /// So much larger again, with what is there staying where it is.
    fn step(&mut self, by: f32, at: Point, glides: bool) {
        let was = self.now().to;
        self.ratio *= by;
        self.to = (at.0 + by * (self.to.0 - at.0), at.1 + by * (self.to.1 - at.1));
        self.glides = glides.then(|| (was, Glide::Eases(Moment::now())));
    }

    /// Fingers are there again before the last ones' zoom was over: it goes on from where it is.
    fn taken(&mut self, at: Point) {
        self.from = (self.from.0 + (at.0 - self.to.0) / self.ratio, self.from.1 + (at.1 - self.to.1) / self.ratio);
        (self.to, self.fingers, self.begun, self.apart, self.settles) = (at, self.ratio, Instant::now(), 1., None);
    }

    /// To this size at once, or with a spring that is held back so much.
    fn goes_to(&mut self, ratio: f32, held: Option<f32>) {
        let was = self.now().to;
        self.ratio = ratio;
        self.glides = held.map(|held| (was, Glide::springs(held)));
    }

    /// The size for where the fingers are, of a page that is made this large: 100% holds on to it. True once it was caught.
    fn snaps(&mut self, zoom: f32, moves: bool) -> bool {
        let off = (zoom * self.fingers).ln().abs();
        self.armed |= off > FREES;
        if self.snapped && off > FREES {
            self.snapped = false;
            self.goes_to(self.fingers, moves.then_some(1.));
        } else if !self.snapped && self.armed && off < CATCHES {
            (self.snapped, self.armed) = (true, false);
            self.goes_to(1. / zoom, moves.then_some(0.55));
            return true;
        } else if !self.snapped {
            self.ratio = self.fingers;
        }
        false
    }

    /// The pages are there in the size that was asked for. False if nothing was done since: then they are all there is.
    pub fn goes_on(&mut self, shot: &Shot, fixed: bool) -> bool {
        let Some((ratio, to)) = self.asked.take().filter(|a| a.0 != self.ratio) else { return false };
        self.from = to;
        (self.pages, self.strip) = Self::bounds(shot, fixed);
        self.ratio /= ratio;
        self.fingers /= ratio;
        if let Some((was, _)) = &mut self.glides {
            was[2] /= ratio;
        }
        true
    }
}

impl Reader {
    /// Where a part of the page is seen while two fingers or the wheel zoom.
    pub fn zoomed(&self, r: &Rect) -> Rect {
        let mut r = *r;
        if let Some(p) = self.pinch.as_ref().filter(|p| p.meant) {
            p.now().place(&mut r);
        }
        r
    }

    /// How large the pages are, also while that changes.
    pub fn zoom(&self) -> f32 {
        self.page.as_ref().map_or(1., |p| p.zoom) * self.pinch.as_ref().filter(|p| p.meant).map_or(1., |p| p.ratio)
    }

    fn minimum_zoom(&self) -> f32 {
        if self.fixed { 0.5 } else { 1. }
    }

    pub fn can_zoom_page(&self) -> bool {
        self.fixed || crate::mods::mods().pan_text && self.note().is_none()
    }

    fn begins_pinch(&mut self, at: Point) {
        let view = (self.style.width, self.style.height);
        let header = if self.fixed && self.book.format == "PDF" { readest_core::style::Geometry::pdf_header(&self.style) } else { 0. };
        self.pinch = self.page.as_ref().map(|p| Pinch::new(p, view, header, at, self.fixed));
    }
}

impl Readest {
    /// Where a zoom goes to: what is there stays there.
    fn zooms_at(&self, at: Point) -> Point {
        let middle = self.reader.as_ref().filter(|_| crate::mods::mods().zoom_center).map(|r| (r.style.width / 2., r.style.height / 2.));
        middle.unwrap_or(at)
    }

    pub fn pinched(&mut self, e: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        // What one finger began is not meant.
        if e.phase == TouchPhase::Started && let Some(r) = &mut self.reader {
            // Nor what is left of the two does afterwards.
            r.pan = None;
            if let Some(swipe) = r.swipe.take() {
                self.swipe_ends(swipe, false);
            }
        }
        let Some(at) = self.reader.as_ref().map(|r| r.at(e.position)) else { return };
        let at = self.zooms_at(at);
        let (mods, moves) = (crate::mods::mods(), motion::redux().is_some());
        let Some(r) = self.reader.as_mut().filter(|r| r.can_zoom_page() && r.drawing.is_none()) else { return };
        let zoom = r.page.as_ref().map_or(1., |p| p.zoom);
        let min = r.minimum_zoom();
        if e.phase == TouchPhase::Started {
            r.stretch = None;
            match r.pinch.as_mut().filter(|p| p.meant && p.asked.is_none()) {
                Some(p) => p.taken(at),
                None => r.begins_pinch(at),
            }
        }
        let Some(p) = &mut r.pinch else { return };
        p.fingers *= 1. + e.delta;
        p.apart *= 1. + e.delta;
        if p.meant {
            (p.fingers, p.to) = (p.fingers.clamp(min / zoom, 5. / zoom), at);
            if !mods.zoom_snaps {
                p.ratio = p.fingers;
            } else if p.snaps(zoom, moves) {
                crate::device::ask("buzz", "light");
            }
        } else if (p.fingers - 1.).abs() > 0.08 {
            (p.fingers, p.from, p.to, p.meant) = (1., at, at, true);
            if r.fixed { let _ = r.asks.send(Ask::Spread(true)); }
        }
        if matches!(e.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            let ended = e.phase == TouchPhase::Ended;
            if ended && p.meant && mods.zoom_back && zoom * p.ratio < 0.995 && p.apart < CLOSE && p.begun.elapsed() < QUICK {
                p.goes_to(1. / zoom, moves.then_some(0.6));
            }
            if ended && p.meant && p.now().glides {
                // The page is made anew once it is at rest.
                p.settles = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(NOTCH_SETTLES).await;
                    while this.update(cx, |this, _| this.reader.as_ref().and_then(|r| r.pinch.as_ref()).is_some_and(|p| p.now().glides)).unwrap_or(false) {
                        cx.background_executor().timer(Duration::from_millis(16)).await;
                    }
                    let _ = this.update(cx, |this, cx| {
                        this.zoom_ends(true);
                        cx.notify();
                    });
                }));
            } else {
                self.zoom_ends(ended);
            }
        }
        cx.notify();
    }

    /// Has the pages made in the size they are seen in, which they stay until those are there.
    fn zoom_ends(&mut self, stays: bool) {
        let Some(r) = &mut self.reader else { return };
        let zoom = r.page.as_ref().map_or(1., |p| p.zoom);
        let min = r.minimum_zoom();
        let Some(p) = &mut r.pinch else { return };
        // Only the menu rounds to a whole percent. Rounding here moves the ink when the sharp tiles arrive.
        let to = (zoom * p.ratio).clamp(min, 5.);
        if !p.meant || to == zoom || !stays {
            if r.pinch.take().is_some_and(|p| p.meant) && r.fixed {
                r.ask(Ask::Spread(false));
            }
            return;
        }
        p.asked = Some((p.ratio, p.to));
        let held = [p.from, p.to];
        r.ask(Ask::Zoom(to, Some(held)));
        if r.fixed { self.set(|s| s.zoom_level = to * 100.); }
    }

    /// So much larger, toward this place. False where pages have no zoom, or are drawn on.
    pub fn zoom_by(&mut self, by: f32, at: Point, notch: bool, cx: &mut Context<Self>) -> bool {
        let (at, glides) = (self.zooms_at(at), notch && !self.theme.eink && !cx.reduce_motion());
        let Some(r) = self.reader.as_mut().filter(|r| r.can_zoom_page() && r.drawing.is_none() && r.page.is_some()) else { return false };
        let zoom = r.page.as_ref().map_or(1., |p| p.zoom);
        let min = r.minimum_zoom();
        let now = r.zoom();
        let to = (now * by).clamp(min, 5.);
        // A step past 100% ends there, and the next one goes on.
        let caught = crate::mods::mods().zoom_snaps && (now - 1.) * (to - 1.) < 0. && (now - 1.).abs() > 0.005;
        let by = if caught { 1. } else { to } / now;
        if r.pinch.is_none() {
            if by == 1. {
                return true;
            }
            r.stretch = None;
            r.begins_pinch(at);
            if r.fixed { let _ = r.asks.send(Ask::Spread(true)); }
        }
        let Some(p) = &mut r.pinch else { return true };
        p.meant = true;
        p.step(by, at, glides);
        p.ratio = p.ratio.clamp(min / zoom, 5. / zoom);
        p.fingers = p.ratio;
        if caught && glides && motion::redux().is_some() && let Some((_, glide)) = &mut p.glides {
            *glide = Glide::springs(0.55);
        }
        p.settles = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(if notch { NOTCH_SETTLES } else { SETTLES }).await;
            let _ = this.update(cx, |this, cx| {
                this.zoom_ends(true);
                cx.notify();
            });
        }));
        cx.notify();
        true
    }

    /// Larger by so many steps of a tenth, or 0 for as large as it is at first.
    pub fn larger(&mut self, by: i32, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        if !r.fixed && by == 0 && (r.zoom() > 1. || r.pinch.is_some()) {
            r.pinch = None;
            r.ask(Ask::Zoom(1., None));
        } else if r.fixed {
            let now = r.zoom();
            let zoom = (if by == 0 { 1. } else { ((now + 0.1 * by as f32) * 10.).round() / 10. }).clamp(0.5, 5.);
            // With Animations Redux it glides there, too.
            let middle = (r.style.width / 2., r.style.height / 2.);
            if motion::redux().is_some() && self.zoom_by(zoom / now, middle, true, cx) {
                return;
            }
            self.ask(Ask::Zoom(zoom, None));
            // The book is opened as large again.
            self.set(|s| s.zoom_level = zoom * 100.);
        } else {
            self.set(|s| {
                let to = if by == 0 { 16. } else { s.default_font_size + by as f32 };
                s.default_font_size = to.clamp(s.minimum_font_size, 120.);
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_zoom_is_caught_at_100_percent_and_goes_on() {
        let pages = Rect { x: 0., y: 0., width: 600., height: 600. };
        let mut p = Pinch { ratio: 1., fingers: 1., begun: Instant::now(), apart: 1., snapped: false, armed: false, from: (0., 0.), to: (0., 0.), meant: true, pages, view: (600., 600.), header: 0., strip: None, glides: None, asked: None, settles: None };
        // The page is made at 200%, so 100% is half of that.
        let mut at = |fingers: f32| { p.fingers = fingers; (p.snaps(2., false), p.ratio) };
        assert_eq!([at(0.8), at(0.52), at(0.49), at(0.45), at(0.4)], [(false, 0.8), (true, 0.5), (false, 0.5), (false, 0.5), (false, 0.4)]);
        // One that begins there isn't held.
        p.fingers = 1.;
        (p.snapped, p.armed) = (false, false);
        assert_eq!((p.snaps(1., false), p.fingers = 1.05, p.snaps(1., false), p.ratio), (false, (), false, 1.05));
    }

    #[test]
    fn what_is_under_the_pointer_stays_there() {
        let pages = Rect { x: 0., y: 0., width: 600., height: 600. };
        let mut p = Pinch { ratio: 1., fingers: 1., begun: Instant::now(), apart: 1., snapped: false, armed: false, from: (150., 90.), to: (150., 90.), meant: true, pages, view: (600., 600.), header: 0., strip: None, glides: None, asked: None, settles: None };
        let seen = |p: &Pinch, x: f32, y: f32| { let mut r = Rect { x, y, width: 0., height: 0. }; p.now().place(&mut r); (r.x, r.y) };
        p.step(2., (150., 90.), false);
        assert_eq!(seen(&p, 150., 90.), (150., 90.));
        // The pointer went elsewhere: what it finds there stays, too.
        let there = seen(&p, 200., 300.);
        p.step(1.5, there, false);
        let now = seen(&p, 200., 300.);
        assert!((now.0 - there.0).abs() < 0.01 && (now.1 - there.1).abs() < 0.01, "{now:?} {there:?}");
        // Pages that have room are in the middle, wherever the pointer is.
        p.step(0.25, (0., 0.), false);
        let (left, top) = seen(&p, 0., 0.);
        assert!((left - 75.).abs() < 0.01 && (top - 75.).abs() < 0.01, "{left} {top}");
        // Adding a header above the same reading area moves the centered page down by exactly its height.
        p.header = 44.;
        p.view.1 += p.header;
        assert!((p.end()[1] - 119.).abs() < 0.01);
        p.ratio = 2.;
        p.to.1 = 600.;
        assert_eq!(p.end()[1], p.header);
    }

    #[test]
    fn a_horizontal_pinch_stops_at_the_ends_before_release() {
        let pages = Rect { x: -90., y: -180., width: 3000., height: 900. };
        let mut p = Pinch { ratio: 0.6, fingers: 0.6, begun: Instant::now(), apart: 1., snapped: false, armed: false, from: (500., 320.), to: (500., 320.), meant: true, pages, view: (600., 600.), header: 0., strip: Some(Strip::Across { rtl: false }), glides: None, asked: None, settles: None };
        let check = |p: &Pinch, left: f32| {
            let [x, y, _] = p.end();
            assert!((x - left).abs() < 0.01 && (y - 30.).abs() < 0.01, "{x} {y}");
        };
        check(&p, 0.);
        p.pages.x = -2400.;
        check(&p, -1200.);
        p.strip = Some(Strip::Across { rtl: true });
        p.pages.width = 800.;
        check(&p, 120.);
    }
}
