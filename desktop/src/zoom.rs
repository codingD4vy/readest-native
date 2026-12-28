//! A PDF's pages go larger and smaller with two fingers, or with Ctrl and the wheel: as they were drawn until that is
//! over, and made anew then. Steps glide, as in Readest: see its useIframeEvents.ts and `pinchZoom` of foliate-js.

use crate::{Readest, motion::{self, EASE_OUT, Moment, curve, part}, reader::{Reader, Shot}};
use gpui::{Context, PinchEvent, Task, TouchPhase, Window};
use readest_core::{reader::Ask, section::Rect};
use std::time::Duration;

/// How long a step glides, in ms.
const GLIDE: f32 = 150.;
/// Notches of a wheel come slower than what a touchpad sends: until then another may follow.
const NOTCH_SETTLES: Duration = Duration::from_millis(300);
const SETTLES: Duration = Duration::from_millis(120);

type Point = (f32, f32);

pub struct Pinch {
    ratio: f32,
    /// What was under the fingers at first, or the pointer, and where that is to be.
    from: Point,
    to: Point,
    /// They went far enough apart, or together, for it to be meant.
    pub meant: bool,
    /// Where the pages were at first, all together, and how large their part of the window is.
    pages: Rect,
    view: Point,
    /// In a strip there are more pages, down or sideways.
    strip: Option<bool>,
    /// Where they were seen as the last step was made, and when.
    glides: Option<([f32; 3], Moment)>,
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
    fn new(shot: &Shot, view: Point, at: Point, sideways: bool) -> Self {
        Self { ratio: 1., from: at, to: at, meant: false, pages: crate::page::all_of(shot), view, strip: shot.strip.map(|_| sideways), glides: None, asked: None, settles: None }
    }

    /// What was at the first point stays under the second, as far as the pages can go there. Those that aren't larger
    /// than the window are in its middle.
    fn end(&self) -> [f32; 3] {
        let start = |start: f32, size: f32, view: f32, from: f32, to: f32, goes_on: bool| {
            let (free, room) = (to - (from - start) * self.ratio, view - size * self.ratio);
            if goes_on { free } else if room >= -1. { room / 2. } else { free.clamp(room, 0.) }
        };
        let (p, v) = (&self.pages, self.view);
        [start(p.x, p.width, v.0, self.from.0, self.to.0, self.strip == Some(true)), start(p.y, p.height, v.1, self.from.1, self.to.1, self.strip == Some(false)), self.ratio]
    }

    pub fn now(&self) -> Stretched {
        let (end, from) = (self.end(), (self.pages.x, self.pages.y));
        let Some((was, since)) = &self.glides else { return Stretched { from, to: end, glides: false } };
        let t = part(*since, 0., GLIDE);
        let k = curve(EASE_OUT, t);
        Stretched { from, to: std::array::from_fn(|i| was[i] + (end[i] - was[i]) * k), glides: t < 1. }
    }

    /// So much larger again, with what is there staying where it is.
    fn step(&mut self, by: f32, at: Point, glides: bool) {
        let was = self.now().to;
        self.ratio *= by;
        self.to = (at.0 + by * (self.to.0 - at.0), at.1 + by * (self.to.1 - at.1));
        self.glides = glides.then(|| (was, Moment::now()));
    }

    /// The pages are there in the size that was asked for. False if nothing was done since: then they are all there is.
    pub fn goes_on(&mut self, shot: &Shot) -> bool {
        let Some((ratio, to)) = self.asked.take().filter(|a| a.0 != self.ratio) else { return false };
        (self.from, self.pages) = (to, crate::page::all_of(shot));
        self.ratio /= ratio;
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

    fn begins_pinch(&mut self, at: Point) {
        let sideways = self.style.settings.scrolled_direction == "horizontal";
        let view = (self.style.width, self.style.height);
        self.pinch = self.page.as_ref().map(|p| Pinch::new(p, view, at, sideways));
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
        let Some(r) = self.reader.as_mut().filter(|r| r.fixed && r.drawing.is_none()) else { return };
        let zoom = r.page.as_ref().map_or(1., |p| p.zoom);
        if e.phase == TouchPhase::Started {
            r.stretch = None;
            r.begins_pinch(at);
        }
        let Some(p) = &mut r.pinch else { return };
        p.ratio *= 1. + e.delta;
        if p.meant {
            (p.ratio, p.to) = (p.ratio.clamp(0.5 / zoom, 5. / zoom), at);
        } else if (p.ratio - 1.).abs() > 0.08 {
            (p.ratio, p.from, p.to, p.meant) = (1., at, at, true);
            let _ = r.asks.send(Ask::Spread(true));
        }
        if matches!(e.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            self.zoom_ends(e.phase == TouchPhase::Ended);
        }
        cx.notify();
    }

    /// Has the pages made in the size they are seen in, which they stay until those are there.
    fn zoom_ends(&mut self, stays: bool) {
        let Some(r) = &mut self.reader else { return };
        let zoom = r.page.as_ref().map_or(1., |p| p.zoom);
        let Some(p) = &mut r.pinch else { return };
        let to = (zoom * p.ratio * 100.).round() / 100.;
        if !p.meant || to == zoom || !stays {
            if r.pinch.take().is_some_and(|p| p.meant) {
                r.ask(Ask::Spread(false));
            }
            return;
        }
        p.asked = Some((p.ratio, p.to));
        let held = [p.from, p.to];
        r.ask(Ask::Zoom(to, Some(held)));
        self.set(|s| s.zoom_level = to * 100.);
    }

    /// So much larger, toward this place. False where pages have no zoom, or are drawn on.
    pub fn zoom_by(&mut self, by: f32, at: Point, notch: bool, cx: &mut Context<Self>) -> bool {
        let (at, glides) = (self.zooms_at(at), notch && !self.theme.eink && !cx.reduce_motion());
        let Some(r) = self.reader.as_mut().filter(|r| r.fixed && r.drawing.is_none() && r.page.is_some()) else { return false };
        let zoom = r.page.as_ref().map_or(1., |p| p.zoom);
        let now = r.zoom();
        let by = (now * by).clamp(0.5, 5.) / now;
        if r.pinch.is_none() {
            if by == 1. {
                return true;
            }
            r.stretch = None;
            r.begins_pinch(at);
            let _ = r.asks.send(Ask::Spread(true));
        }
        let Some(p) = &mut r.pinch else { return true };
        p.meant = true;
        p.step(by, at, glides);
        p.ratio = p.ratio.clamp(0.5 / zoom, 5. / zoom);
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
        let Some(r) = &self.reader else { return };
        if r.fixed {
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
    fn what_is_under_the_pointer_stays_there() {
        let pages = Rect { x: 0., y: 0., width: 600., height: 600. };
        let mut p = Pinch { ratio: 1., from: (150., 90.), to: (150., 90.), meant: true, pages, view: (600., 600.), strip: None, glides: None, asked: None, settles: None };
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
    }
}
