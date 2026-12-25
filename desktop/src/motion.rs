//! How things come, go and scroll, with the times and curves measured in Readest as it runs
//! (its stylesheet has a slide between books and the shelf that no browser ever plays).

use crate::{dialogs::Dialog, reader::Reader, shelf::Was};
use std::{cell::Cell, time::{Duration, Instant}};

pub type Bezier = (f32, f32, f32, f32);
pub const EASE_OUT: Bezier = (0., 0., 0.58, 1.);
/// CSS's `ease`.
pub const EASE: Bezier = (0.25, 0.1, 0.25, 1.);
/// Tailwind's own.
pub const TAILWIND: Bezier = (0.4, 0., 0.2, 1.);

/// CSS's `cubic-bezier`, at a part of the time.
pub fn curve((x1, y1, x2, y2): Bezier, part: f32) -> f32 {
    let at = |a: f32, b: f32, t: f32| 3. * a * t * (1. - t) * (1. - t) + 3. * b * t * t * (1. - t) + t * t * t;
    let (mut low, mut high) = (0., 1.);
    for _ in 0..16 {
        let mid = (low + high) / 2.;
        if at(x1, x2, mid) < part { low = mid } else { high = mid }
    }
    at(y1, y2, (low + high) / 2.)
}

thread_local! {
    /// The time by which things move, and when it was last told.
    static CLOCK: Cell<Option<(Instant, Instant)>> = const { Cell::new(None) };
}

/// A new frame is drawn. One that was long in coming counts for no more than two: what begins with it
/// is seen to begin, as in a browser, and not found to be over.
pub fn tick(now: Instant) {
    let (clock, last) = CLOCK.get().unwrap_or((now, now));
    CLOCK.set(Some((clock + now.saturating_duration_since(last).min(Duration::from_millis(34)), now)));
}

/// A moment of that clock.
#[derive(Clone, Copy, PartialEq)]
pub struct Moment(Instant);

impl Moment {
    pub fn now() -> Self {
        Self(CLOCK.get().map_or_else(Instant::now, |c| c.0))
    }

    /// Seconds since then.
    pub fn past(self) -> f32 {
        Self::now().0.saturating_duration_since(self.0).as_secs_f32()
    }
}

/// The part of a time that is over, after a delay; both in ms.
pub fn part(since: Moment, delay: f32, lasts: f32) -> f32 {
    ((since.past() * 1000. - delay) / lasts).clamp(0., 1.)
}

/// On the way into a book, or out of the one that is kept here to be seen leaving: one fades over the other.
/// So do the shelf's groups.
pub struct Pass {
    pub book: Option<Reader>,
    pub shelf: Option<Was>,
    /// The book that leaves is still read aloud.
    pub plays: bool,
    /// From the first frame on, so that none of it is missed.
    begun: Option<Moment>,
}

impl Pass {
    pub fn new(book: Option<Reader>) -> Self {
        Self { book, shelf: None, plays: false, begun: None }
    }

    pub fn from_playing() -> Self {
        Self { plays: true, ..Self::new(None) }
    }

    pub fn from(shelf: Was) -> Self {
        Self { shelf: Some(shelf), ..Self::new(None) }
    }

    /// How much of the new screen shows; none when it is all there.
    pub fn now(&mut self) -> Option<f32> {
        let t = part(*self.begun.get_or_insert_with(Moment::now), 0., 300.);
        (t < 1.).then(|| curve(TAILWIND, t))
    }
}

/// Something that moves to where it is told, from wherever it is.
#[derive(Default)]
pub struct Glide {
    from: f32,
    to: f32,
    since: Option<Moment>,
    lasts: f32,
    curve: Bezier,
}

impl Glide {
    /// One that is there.
    pub fn at(to: f32) -> Self {
        Self { to, ..Self::default() }
    }

    /// Where it is, and whether it moves still.
    pub fn go(&mut self, to: f32, lasts: f32, curve: Bezier) -> (f32, bool) {
        if to != self.to {
            *self = Self { from: self.now().0, to, since: Some(Moment::now()), lasts, curve };
        }
        self.now()
    }

    fn now(&self) -> (f32, bool) {
        match self.since.map(|s| part(s, 0., self.lasts)) {
            Some(t) if t < 1. => (self.from + (self.to - self.from) * curve(self.curve, t), true),
            _ => (self.to, false),
        }
    }
}

/// Something that fades in and out where it is, and turns back halfway if it must.
pub struct Fade {
    from: f32,
    on: bool,
    since: Option<Moment>,
    lasts: f32,
    curve: Bezier,
}

impl Fade {
    pub fn new(lasts: f32) -> Self {
        Self { from: 0., on: false, since: None, lasts, curve: TAILWIND }
    }

    /// One that is there already, or not, and moves with CSS's `ease`.
    pub fn eased(lasts: f32, on: bool) -> Self {
        Self { on, curve: EASE, ..Self::new(lasts) }
    }

    /// One that is there, and moves with Tailwind's `ease-out`.
    pub fn out(lasts: f32) -> Self {
        Self { curve: (0., 0., 0.2, 1.), ..Self::eased(lasts, true) }
    }

    /// What unfolds in a menu, and the arrow beside it (daisyUI's own).
    pub fn folds(on: bool) -> [Self; 2] {
        [Self { curve: (0., 0., 0.2, 1.), ..Self::eased(200., on) }, Self::eased(200., on)]
    }

    pub fn is_on(&self) -> bool {
        self.on
    }

    /// How much it shows, and whether that changes still.
    pub fn show(&mut self, on: bool) -> (f32, bool) {
        if on != self.on {
            (self.from, self.on, self.since) = (self.now().0, on, Some(Moment::now()));
        }
        self.now()
    }

    pub fn show_now(&self) -> f32 {
        self.now().0
    }

    /// With Tailwind's `ease-out` on the way in and its `ease-in` on the way out.
    pub fn slide(&mut self, on: bool) -> (f32, bool) {
        if on != self.on {
            (self.from, self.on, self.since) = (self.now().0, on, Some(Moment::now()));
            self.curve = if on { (0., 0., 0.2, 1.) } else { (0.4, 0., 1., 1.) };
        }
        self.now()
    }

    fn now(&self) -> (f32, bool) {
        let to = if self.on { 1. } else { 0. };
        // As in CSS, what has only part of the way takes only part of the time.
        let lasts = self.lasts * (to - self.from).abs();
        match self.since.map(|s| part(s, 0., lasts.max(1.))) {
            Some(t) if t < 1. => (self.from + (to - self.from) * curve(self.curve, t), true),
            _ => (to, false),
        }
    }
}

/// A sheet over the window's bottom, that is pulled by its handle: away, or up to the window's whole height
/// if it is a shorter one (`Dialog`'s and `useSwipeToDismiss`'s rules).
#[derive(Default)]
pub struct Sheet {
    /// It was pulled up to the whole height.
    pub whole: bool,
    /// Where its top is as a part of the window's height, while it isn't where it rests.
    top: f32,
    held: Option<Held>,
    /// It goes by itself: from where, to where, for how many seconds, and since when.
    slides: Option<(f32, f32, f32, Moment)>,
}

#[derive(Clone, Copy)]
struct Held {
    /// The pointer, and how far below the sheet's top it took hold.
    from: f32,
    grip: f32,
    since: Instant,
    /// How much of the height it has at rest; 1 for one that only has the whole.
    part: f32,
}

impl Sheet {
    pub fn rest(&self, part: f32) -> f32 {
        if self.whole { 0. } else { 1. - part }
    }

    /// Where its top is, as a part of the window's height.
    pub fn top(&self, part: f32) -> f32 {
        match (self.held, self.slides) {
            (Some(_), _) => self.top,
            (_, Some((from, to, lasts, since))) => from + (to - from) * curve(EASE_OUT, self::part(since, 0., lasts * 1000.)),
            _ => self.rest(part),
        }
    }

    pub fn moves(&self) -> bool {
        self.slides.is_some_and(|(_, _, lasts, since)| part(since, 0., lasts * 1000.) < 1.)
    }

    pub fn hold(&mut self, y: f32, high: f32, part: f32) {
        self.top = self.top(part);
        self.held = Some(Held { from: y, grip: y - self.top * high, since: Instant::now(), part });
        self.slides = None;
    }

    pub fn pull(&mut self, y: f32, high: f32) {
        if let Some(h) = self.held {
            self.top = ((y - h.grip) / high).clamp(0., 1.);
        }
    }

    /// The pointer let go there. How soon the sheet is to be closed, if it is.
    pub fn release(&mut self, y: f32) -> Option<Duration> {
        let h = self.held.take()?;
        let speed = (y - h.from) / (h.since.elapsed().as_secs_f32() * 1000.).max(1.);
        let (upper, lower) = if h.part < 1. { (0.8 - h.part, 1.2 - h.part) } else { (0.5, 0.5) };
        let goes = speed > 0.5 || speed >= 0. && self.top >= lower;
        self.whole = !goes && !(h.part < 1. && self.top > upper && self.top < lower);
        let (to, lasts) = if goes { (1., 0.15 / speed.max(0.5)) } else { (self.rest(h.part), 0.3) };
        self.slides = Some((self.top, to, lasts, Moment::now()));
        goes.then_some(Duration::from_secs_f32(lasts))
    }
}

/// Readest makes some of its dialogs as they open: those fade in whole, and are gone at once. Others
/// are always there: their shade is at once as it stays, and the box fades in, and out again,
/// and grows from 95 % meanwhile. The rest just appear.
fn kept(dialog: &Dialog) -> Option<bool> {
    match dialog {
        Dialog::About | Dialog::Bookshelves(_) | Dialog::Stats | Dialog::Shortcuts | Dialog::Rules => Some(true),
        Dialog::Keep(k) => Some(!k.is_pin()),
        Dialog::Settings(_) | Dialog::Details | Dialog::Listen(_) | Dialog::Share(_) | Dialog::Catalogs | Dialog::Catalog | Dialog::Conflict | Dialog::Export(_) | Dialog::Import | Dialog::SyncInfo(_) | Dialog::Naming => Some(false),
        _ => None,
    }
}

/// How much a dialog that came then shows, and its box, and how large that is; none when it is all there.
pub fn coming(dialog: &Dialog, since: Moment) -> Option<(f32, f32, f32)> {
    let kept = kept(dialog)?;
    let (whole, t) = (part(since, 0., if kept { 300. } else { 100. }), part(since, 50., 200.));
    let k = curve(EASE_OUT, whole);
    (whole < 1.).then(|| if kept { (1., curve(EASE_OUT, t), 0.95 + 0.05 * k) } else { (k, 1., 1.) })
}

/// The same of the box of one that was closed then; none when nothing of it shows any more.
pub fn going(dialog: &Dialog, since: Moment) -> Option<(f32, f32)> {
    let whole = part(since, 0., 300.);
    (kept(dialog) == Some(true) && whole < 1.).then(|| (1. - curve(EASE_OUT, part(since, 50., 200.)), 1. - 0.05 * curve(EASE_OUT, whole)))
}

/// A mouse wheel's way, as Chromium goes it: 120 px in 0.2 s, and what comes meanwhile is joined on
/// without a jolt (its `ScrollOffsetAnimationCurve`).
pub struct Roll {
    way: f32,
    /// How much of the way was handed out.
    done: f32,
    begun: Moment,
    lasts: f32,
    curve: Bezier,
}

impl Default for Roll {
    fn default() -> Self {
        Self { way: 0., done: 0., begun: Moment::now(), lasts: 0., curve: TAILWIND }
    }
}

impl Roll {
    fn at(&self, seconds: f32) -> f32 {
        if seconds >= self.lasts { self.way } else { self.way * curve(self.curve, seconds / self.lasts) }
    }

    pub fn rolls(&self) -> bool {
        self.way != self.done
    }

    /// How far it has still to go.
    pub fn left(&self) -> f32 {
        self.way - self.done
    }

    pub fn push(&mut self, by: f32) {
        self.push_at(by, self.begun.past());
    }

    fn push_at(&mut self, by: f32, t: f32) {
        let here = self.at(t);
        let speed = if self.rolls() { (self.at(t + 0.001) - here) / 0.001 } else { 0. };
        let way = self.way - here + by;
        let mut lasts = (12. - (way.abs() - 120.) / 60.).clamp(6., 12.) / 60.;
        if speed * way > 0. {
            lasts = lasts.min(way / speed * 2.5);
        }
        let slope = if way == 0. { 0. } else { (speed * lasts / way).clamp(-1000., 1000.) };
        *self = Self { way, done: self.done - here, begun: Moment::now(), lasts, curve: (0.42, 0.42 * slope, 0.58, 1.) };
    }

    /// A turn of a strip, where those are animated: 0.3 s.
    pub fn turn(&mut self, by: f32) {
        *self = Self { way: self.left() + by, done: 0., begun: Moment::now(), lasts: 0.3, curve: (0.25, 0.46, 0.45, 0.94) };
    }

    /// How far to go now.
    pub fn step(&mut self) -> f32 {
        let at = self.at(self.begun.past());
        at - std::mem::replace(&mut self.done, at)
    }
}

/// How far a wheel's line goes; a notch is three.
pub const NOTCH: f32 = 40.;

/// For how long a scroll bar stays after the last move.
pub const BAR: Duration = Duration::from_millis(1300);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slow_frame_is_not_skipped() {
        tick(Instant::now());
        let since = Moment::now();
        std::thread::sleep(Duration::from_millis(120));
        // An idle app, then a slow first frame: the way has only begun.
        tick(Instant::now());
        assert!((0.034..0.035).contains(&since.past()), "{}", since.past());
        std::thread::sleep(Duration::from_millis(5));
        tick(Instant::now());
        assert!(since.past() < 0.034 + 0.034);
        CLOCK.set(None);
    }

    #[test]
    fn a_wheel_rolls_as_in_chrome() {
        // Seen in Chrome 143: ms after the notch, and px gone.
        let mut roll = Roll::default();
        roll.push_at(120., 0.);
        for (ms, px) in [(36., 7.), (69., 30.), (102., 64.), (136., 96.), (169., 115.), (202., 120.)] {
            assert!((roll.at(ms / 1000.) - px).abs() < 3., "{ms} ms: {} px", roll.at(ms / 1000.));
        }
        // Two more notches, 65 and 131 ms after the first began. Each goes on from where the last one was.
        let mut gone = roll.at(0.065);
        roll.push_at(120., 0.065);
        for (ms, px) in [(21., 45.), (38., 68.), (55., 95.)] {
            assert!((gone + roll.at(ms / 1000.) - px).abs() < 9., "{ms} ms: {} px, not {px}", gone + roll.at(ms / 1000.));
        }
        gone += roll.at(0.066);
        roll.push_at(120., 0.066);
        for (ms, px) in [(22., 159.), (41., 196.), (56., 233.), (89., 303.), (122., 346.), (170., 360.)] {
            assert!((gone + roll.at(ms / 1000.) - px).abs() < 12., "{ms} ms: {} px, not {px}", gone + roll.at(ms / 1000.));
        }
    }

    #[test]
    fn a_fade_turns_back_where_it_is() {
        let mut fade = Fade::new(300.);
        assert_eq!(fade.show(false), (0., false));
        fade.show(true);
        fade.since = Some(Moment(Instant::now() - Duration::from_millis(150)));
        let (half, _) = fade.show(true);
        assert!((half - 0.775).abs() < 0.05, "{half}");
        let (now, moves) = fade.show(false);
        assert!(moves && (now - half).abs() < 0.05, "{now}");
        fade.since = Some(Moment(Instant::now() - Duration::from_millis(400)));
        assert_eq!(fade.show(false), (0., false));
    }
}
