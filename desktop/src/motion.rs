//! How things come, go and scroll, with the times and curves measured in Readest as it runs
//! (its stylesheet has a slide between books and the shelf that no browser ever plays).

use crate::{dialogs::Dialog, reader::Reader, shelf::Was};
use gpui::{Bounds, GlobalElementId, Pixels, Point, WindowId};
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc, time::{Duration, Instant}};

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
    /// How often all was drawn. Between two of those things may move, and nobody is asked to draw them.
    static DRAWS: Cell<u32> = const { Cell::new(0) };
}

/// A new frame is drawn. One that was long in coming counts for no more than two: what begins with it
/// is seen to begin, as in a browser, and not found to be over.
pub fn tick(now: Instant) {
    let (clock, last) = CLOCK.get().unwrap_or((now, now));
    CLOCK.set(Some((clock + now.saturating_duration_since(last).min(Duration::from_millis(34)), now)));
}

/// All is drawn anew, for this time.
pub fn draw(now: Instant) {
    tick(now);
    DRAWS.set(DRAWS.get().wrapping_add(1));
}

pub fn draws() -> u32 {
    DRAWS.get()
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

/// The child arrives from the right and leaves by the same edge.
/// Keep the parent underneath so neither direction exposes the window.
pub fn group_slide(back: bool, progress: f32) -> (f32, f32) {
    let at = if back { 1. - progress } else { progress };
    (-0.18 * at, 1. - at)
}

#[test]
fn group_navigation_retraces_its_steps() {
    assert_eq!(group_slide(false, 0.), (0., 1.));
    assert_eq!(group_slide(true, 0.), (-0.18, 0.));
    for i in 0..=32 {
        let at = i as f32 / 32.;
        let (parent, child) = group_slide(false, at);
        assert_eq!((parent, child), group_slide(true, 1. - at));
        assert!(parent <= 0. && parent + 1. >= child);
    }
}

/// On the way into a book, or out of the one that is kept here to be seen leaving: one fades over the other.
/// So do the shelf's groups.
pub struct Pass {
    pub book: Option<Reader>,
    pub shelf: Option<(Was, bool)>,
    /// The book that leaves is still read aloud.
    pub plays: bool,
    /// The book comes out of its cover.
    pub grows: Option<crate::flights::Grows>,
    /// What was there is drawn, for a window of this size: nothing in it changes, so it is only painted again from then on.
    pub drawn: Option<gpui::Size<Pixels>>,
    /// From the first frame on, so that none of it is missed.
    begun: Option<Moment>,
}

impl Pass {
    pub fn new(book: Option<Reader>) -> Self {
        Self { book, shelf: None, plays: false, grows: None, drawn: None, begun: None }
    }

    /// Into a book, out of its cover if that is seen.
    pub fn out_of(grows: Option<crate::flights::Grows>) -> Self {
        Self { grows, ..Self::new(None) }
    }

    pub fn from_playing() -> Self {
        Self { plays: true, ..Self::new(None) }
    }

    pub fn group(shelf: Was, back: bool) -> Self {
        Self { shelf: Some((shelf, back)), ..Self::new(None) }
    }

    /// How much of the new screen shows; none when it is all there.
    pub fn now(&mut self) -> Option<f32> {
        let speed = if self.shelf.is_some() { redux().unwrap_or(1.) } else { 1. };
        let t = part(*self.begun.get_or_insert_with(Moment::now), 0., 300. / speed);
        (t < 1.).then(|| curve(TAILWIND, t))
    }
}

thread_local! {
    /// How fast things move with Animations Redux, unless that is off; and whether what is there now was there before,
    /// so that it doesn't come in.
    static REDUX: Cell<(Option<f32>, bool)> = const { Cell::new((None, false)) };
    /// Whether what moves is on Material's expressive springs.
    static EXPRESSIVE: Cell<bool> = const { Cell::new(false) };
    /// Which way the pages of a dialog go: 1 for one further on, -1 for one back.
    pub static WAY: Cell<f32> = const { Cell::new(1.) };
    /// Where the pointer was pressed last, and when.
    static PRESSED: Cell<Option<(Point<Pixels>, Instant)>> = const { Cell::new(None) };
}

/// How long they take in ms, until as good as nothing is left of the way: half of that is over in a quarter of the time.
pub const MENU: f32 = 220.;
pub const PAGE: f32 = 260.;
pub const TAB: f32 = 300.;
pub const DIALOG: f32 = 320.;
pub const SIDE: f32 = 400.;

pub fn go_by(redux: Option<f32>, still: bool) {
    let was = REDUX.get().0;
    REDUX.set((redux, still || was.is_none()));
}

pub fn expressive() -> bool {
    EXPRESSIVE.get()
}

pub fn express(on: bool) {
    EXPRESSIVE.set(on);
}

pub fn redux() -> Option<f32> {
    REDUX.get().0
}

/// Whether what is there now was there before.
pub fn still() -> bool {
    REDUX.get().1
}

pub fn pressed(at: Point<Pixels>) {
    PRESSED.set(Some((at, Instant::now())));
}

/// Something on a spring: turned back halfway it doesn't stop first, but goes on from the speed it has.
#[derive(Clone, Copy)]
pub struct Spring {
    from: f32,
    speed: f32,
    pub to: f32,
    since: Moment,
    /// How stiff it is, and how much it is held back: at 1 it doesn't go past where it is going.
    stiff: f32,
    held: f32,
}

impl Spring {
    pub fn at(to: f32) -> Self {
        Self { from: to, speed: 0., to, since: Moment(Instant::now()), stiff: 1000., held: 1. }
    }

    /// Has it be about there after so many ms.
    pub fn aim(&mut self, to: f32, lasts: f32, held: f32) {
        let (from, speed, _) = self.now();
        *self = Self { from, speed, to, since: Moment::now(), stiff: 6600. / lasts.max(1.) * redux().unwrap_or(1.), held };
    }

    /// It only sets out after so many ms.
    pub fn later(mut self, by: f32) -> Self {
        self.since.0 += Duration::from_secs_f32(by.max(0.) / 1000.);
        self
    }

    /// The same for what has a place or a size, which goes too far a little where all is expressive: by the damping and
    /// stiffness of Material's `ExpressiveMotionTokens`, fast, default or slow.
    pub fn send(&mut self, to: f32, lasts: f32) {
        self.aim(to, lasts, 1.);
        if expressive() {
            let (stiffness, held) = if lasts < 240. { (800f32, 0.6) } else if lasts < 330. { (380., 0.8) } else { (200., 0.8) };
            (self.stiff, self.held) = (stiffness.sqrt() * redux().unwrap_or(1.), held);
        }
    }

    /// Where it is, how fast it goes (a second), and whether it moves still.
    pub fn now(&self) -> (f32, f32, bool) {
        let (t, w) = (self.since.past(), self.stiff);
        if t * w * self.held > 9. || self.from == self.to && self.speed == 0. {
            return (self.to, 0., false);
        }
        let off = self.from - self.to;
        let (x, v) = if self.held >= 1. {
            let b = self.speed + w * off;
            let e = (-w * t).exp();
            ((off + b * t) * e, (b - w * (off + b * t)) * e)
        } else {
            let (slows, turns) = (w * self.held, w * (1. - self.held * self.held).sqrt());
            let b = (self.speed + slows * off) / turns;
            let (e, (s, c)) = ((-slows * t).exp(), (turns * t).sin_cos());
            let x = (off * c + b * s) * e;
            (x, (b * c - off * s) * turns * e - slows * x)
        };
        (self.to + x, v, true)
    }
}

impl Spring {
    /// To there, unless it is on its way already.
    pub fn go(&mut self, to: f32, lasts: f32) -> (f32, bool) {
        if self.to != to {
            self.aim(to, lasts, 1.);
        }
        let (at, _, moves) = self.now();
        (at, moves)
    }

    /// A push of about so far, which it comes back from.
    pub fn push(&mut self, far: f32, lasts: f32) {
        let was = self.speed_now();
        self.send(self.to, lasts);
        // Without a bounce, `far` is where it turns.
        self.speed = was + far * self.stiff * std::f32::consts::E;
    }

    fn speed_now(&self) -> f32 {
        self.now().1
    }

    /// To there as `send` has it.
    pub fn run(&mut self, to: f32, lasts: f32) -> (f32, bool) {
        if self.to != to {
            self.send(to, lasts);
        }
        let (at, _, moves) = self.now();
        (at, moves)
    }

    /// Where it is and where it goes to are both elsewhere now.
    pub fn shift(&mut self, by: f32) {
        (self.from, self.to) = (self.from + by, self.to + by);
    }
}

/// What comes and goes: how far it is there, from 0 to 1, and what it came out of.
pub struct Life {
    pub there: Cell<Spring>,
    pub out_of: Option<Point<Pixels>>,
    /// Where it belongs.
    at: Cell<Bounds<Pixels>>,
}

type Lives = HashMap<(WindowId, GlobalElementId), Rc<Life>>;

thread_local! {
    static LIVES: RefCell<Lives> = RefCell::default();
}

/// The life of something that is there: it begins, or it turns back on its way out.
pub fn life(of: &(WindowId, GlobalElementId), at: Bounds<Pixels>, lasts: f32, lively: bool) -> Rc<Life> {
    // One that comes elsewhere while the last still goes is another: a menu of the next button.
    if LIVES.with_borrow(|all| all.get(of).is_some_and(|l| l.there.get().to == 0. && l.at.get().origin != at.origin)) {
        end(of);
    }
    let life = LIVES.with_borrow_mut(|all| all.entry(of.clone()).or_insert_with(|| {
        let still = still();
        let out_of = PRESSED.get().filter(|p| p.1.elapsed() < Duration::from_secs(1)).map(|p| p.0);
        Rc::new(Life { there: Cell::new(Spring::at(if still { 1. } else { 0. })), out_of, at: Cell::new(at) })
    }).clone());
    life.at.set(at);
    let mut there = life.there.get();
    if there.to != 1. {
        if lively { there.send(1., lasts) } else { there.aim(1., lasts, 1.) }
        life.there.set(there);
    }
    life
}

/// How far it still is there once it isn't: it goes in two thirds of the time it came in.
pub fn leaves(of: &(WindowId, GlobalElementId), life: &Life, lasts: f32) -> Option<f32> {
    let mut there = life.there.get();
    if there.to != 0. {
        there.aim(0., lasts / 1.5, 1.);
        life.there.set(there);
    }
    let (at, _, goes) = there.now();
    let seen = REDUX.get().0.filter(|_| goes && at > 0.005 && !REDUX.get().1).map(|_| at);
    if seen.is_none() {
        end(of);
    }
    seen
}

pub fn end(of: &(WindowId, GlobalElementId)) {
    LIVES.with_borrow_mut(|all| all.remove(of));
}

/// What a window was goes over into what it is.
pub fn dissolves() -> gpui::Leaves {
    let mut way = Spring::at(1.);
    way.aim(0., DIALOG, 1.);
    Rc::new(move || {
        let (there, _, goes) = way.now();
        goes.then(|| gpui::Motion { opacity: there.clamp(0., 1.), ..Default::default() })
    })
}

/// Something that moves to where it is told, from wherever it is.
#[derive(Default)]
pub struct Glide {
    from: f32,
    to: f32,
    /// How fast it was when it was told.
    speed: f32,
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
            let (from, speed) = self.sprung().map_or_else(|| (self.now().0, 0.), |s| (s.0, s.1));
            *self = Self { from, to, speed, since: Some(Moment::now()), lasts, curve };
        }
        self.now()
    }

    fn sprung(&self) -> Option<(f32, f32, bool)> {
        let (faster, since) = (redux()?, self.since?);
        Some(Spring { from: self.from, speed: self.speed, to: self.to, since, stiff: 6600. / self.lasts.max(1.) * faster, held: 1. }.now())
    }

    fn now(&self) -> (f32, bool) {
        if let Some((at, _, moves)) = self.sprung() {
            return (at, moves);
        }
        match self.since.map(|s| part(s, 0., self.lasts)) {
            Some(t) if t < 1. => (self.from + (self.to - self.from) * curve(self.curve, t), true),
            _ => (self.to, false),
        }
    }
}

/// Something that fades in and out where it is, and turns back halfway if it must.
#[derive(Clone)]
pub struct Fade {
    from: f32,
    on: bool,
    since: Option<Moment>,
    lasts: f32,
    curve: Bezier,
    /// With Animations Redux: how fast it was when it turned, and how much it is held back (`Spring`).
    speed: f32,
    held: f32,
}

impl Fade {
    pub fn new(lasts: f32) -> Self {
        Self { from: 0., on: false, since: None, lasts, curve: TAILWIND, speed: 0., held: 1. }
    }

    /// One that is there already, or not, and moves with CSS's `ease`.
    pub fn eased(lasts: f32, on: bool) -> Self {
        Self { on, curve: EASE, ..Self::new(lasts) }
    }

    /// One that says evenly how much of its time is over.
    pub fn steady(lasts: f32, on: bool) -> Self {
        Self { curve: (0., 0., 1., 1.), ..Self::eased(lasts, on) }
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

    /// One that goes a little too far before it rests, with Animations Redux.
    pub fn springy(self) -> Self {
        Self { held: 0.72, ..self }
    }

    fn turn(&mut self, on: bool) {
        let (from, speed) = self.sprung().map_or_else(|| (self.now().0, 0.), |s| (s.0, s.1));
        (self.from, self.speed, self.on, self.since) = (from, speed, on, Some(Moment::now()));
    }

    fn sprung(&self) -> Option<(f32, f32, bool)> {
        let (faster, since) = (redux()?, self.since?);
        let (stiff, held) = if self.held < 1. && expressive() { (800f32.sqrt(), 0.6) } else { (6600. / self.lasts.max(1.), self.held) };
        Some(Spring { from: self.from, speed: self.speed, to: self.on as u8 as f32, since, stiff: stiff * faster, held }.now())
    }

    /// How fast it goes, in ways a second.
    pub fn fast(&self) -> f32 {
        self.sprung().map_or(0., |s| s.1)
    }

    /// How much it shows, and whether that changes still.
    pub fn show(&mut self, on: bool) -> (f32, bool) {
        if on != self.on {
            self.turn(on);
        }
        self.now()
    }

    pub fn show_now(&self) -> f32 {
        self.now().0
    }

    /// With Tailwind's `ease-out` on the way in and its `ease-in` on the way out.
    pub fn slide(&mut self, on: bool) -> (f32, bool) {
        if on != self.on {
            self.turn(on);
            self.curve = if on { (0., 0., 0.2, 1.) } else { (0.4, 0., 1., 1.) };
        }
        self.now()
    }

    pub fn now(&self) -> (f32, bool) {
        if let Some((at, _, moves)) = self.sprung() {
            return (if self.held < 1. { at } else { at.clamp(0., 1.) }, moves);
        }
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
        Dialog::About | Dialog::Update | Dialog::Bookshelves(_) | Dialog::Stats | Dialog::Shortcuts | Dialog::Rules => Some(true),
        Dialog::Keep(k) => Some(!k.is_pin()),
        Dialog::Settings(_) | Dialog::Details | Dialog::Listen(_) | Dialog::Audiobook(_) | Dialog::Share(_) | Dialog::Catalogs | Dialog::Catalog | Dialog::Conflict | Dialog::Export(_) | Dialog::Import | Dialog::SyncInfo(_) | Dialog::Naming => Some(false),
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

    /// Count the part still in flight when aiming at either edge of a strip.
    pub fn across(&mut self, at: f32, max: f32, by: f32, speed: Option<f32>) {
        let end = at + self.left();
        let by = (end + by).clamp(0., max.max(0.)) - end;
        if by == 0. { return; }
        if let Some(speed) = speed {
            self.turn(by);
            self.lasts /= speed;
        } else {
            self.push(by);
        }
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
        let start = Instant::now();
        tick(start);
        let since = Moment::now();
        // An idle app, then a slow first frame: the way has only begun.
        tick(start + Duration::from_millis(120));
        assert!((0.0339..0.035).contains(&since.past()), "{}", since.past());
        tick(start + Duration::from_millis(125));
        assert!((0.0385..0.04).contains(&since.past()), "{}", since.past());
        CLOCK.set(None);
    }

    #[test]
    fn carousel_arrows_share_the_wheel_destination_and_stop_at_the_edges() {
        let mut roll = Roll::default();
        roll.push(120.);
        roll.across(0., 600., 320., Some(2.));
        assert_eq!(roll.left(), 440.);
        assert!(roll.at(0.075) > 0. && roll.at(0.075) < 440.);
        assert_eq!(roll.at(0.15), 440.);
        roll.across(0., 600., 320., Some(1.));
        assert_eq!(roll.left(), 600.);
        roll.done = 150.;
        roll.across(150., 600., -320., Some(1.));
        assert_eq!(150. + roll.left(), 280.);
        roll.across(150., 600., -320., Some(1.));
        assert_eq!(150. + roll.left(), 0.);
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

#[test]
fn springs_keep_their_speed() {
    let ago = |ms| Moment(Instant::now() - Duration::from_millis(ms));
    let half = Spring { from: 0., speed: 0., to: 1., since: ago(60), stiff: 6600. / 220., held: 1. };
    let (at, speed, moves) = half.now();
    assert!(moves && at > 0.4 && at < 0.7 && speed > 1., "{at} {speed}");
    // Turned back it goes on a little first.
    let back = Spring { from: at, speed, to: 0., since: ago(5), stiff: 6600. / 220., held: 1. };
    assert!(back.now().0 > at);
    // Held back less it goes too far, and rests there in the end.
    let far = (0..60).map(|i| Spring { since: ago(i * 10), held: 0.72, ..half }.now().0).fold(0., f32::max);
    assert!(far > 1.01 && far < 1.1, "{far}");
    assert_eq!(Spring { since: ago(2000), held: 0.72, ..half }.now(), (1., 0., false));
}
