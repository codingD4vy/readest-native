//! How screens and dialogs come and go, with Readest's times and curves. Nothing waits for it: what
//! was asked for is there from the first frame, and only shows more and more.

use crate::reader::Reader;
use std::time::{Duration, Instant};

/// From one screen to another.
const PASS: Duration = Duration::from_millis(300);
/// How far, in px, a screen slides meanwhile.
const SLIDE: f32 = 30.;
const COME: Duration = Duration::from_millis(200);
const GO: Duration = Duration::from_millis(150);
/// How far a dialog comes up. (A browser grows it a little instead, which can't be done here.)
const RISE: f32 = 10.;

/// CSS's `cubic-bezier`, at a part of the time.
fn curve((x1, y1, x2, y2): (f32, f32, f32, f32), part: f32) -> f32 {
    let at = |a: f32, b: f32, t: f32| 3. * a * t * (1. - t) * (1. - t) + 3. * b * t * t * (1. - t) + t * t * t;
    let (mut low, mut high) = (0., 1.);
    for _ in 0..16 {
        let mid = (low + high) / 2.;
        if at(x1, x2, mid) < part { low = mid } else { high = mid }
    }
    at(y1, y2, (low + high) / 2.)
}

fn part(since: Instant, of: Duration) -> f32 {
    (since.elapsed().as_secs_f32() / of.as_secs_f32()).min(1.)
}

/// On the way into a book, or out of the one that is kept here to be seen leaving.
pub struct Pass {
    pub book: Option<Reader>,
    /// From the first frame on, so that none of it is missed.
    begun: Option<Instant>,
}

impl Pass {
    pub fn into_book() -> Self {
        Self { book: None, begun: None }
    }

    pub fn out_of(book: Reader) -> Self {
        Self { book: Some(book), begun: None }
    }

    /// Where the old screen and the new one are, and how much they show; none when it is over.
    pub fn now(&mut self) -> Option<[(f32, f32); 2]> {
        let t = part(*self.begun.get_or_insert_with(Instant::now), PASS);
        let k = curve((0.4, 0., 0.2, 1.), t);
        let way = if self.book.is_none() { -SLIDE } else { SLIDE };
        (t < 1.).then_some([(way * k, 1. - k), (-way * (1. - k), k)])
    }
}

/// How much a dialog that came then shows, and how far it is below its place.
pub fn coming(since: Instant) -> Option<(f32, f32)> {
    let t = part(since, COME);
    let k = curve((0., 0., 0.58, 1.), t);
    (t < 1.).then_some((k, RISE * (1. - k)))
}

/// How much one that was closed then still shows.
pub fn going(since: Instant) -> Option<f32> {
    let t = part(since, GO);
    (t < 1.).then(|| 1. - curve((0., 0., 0.58, 1.), t))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn curves_are_the_browsers() {
        // As Chrome's own `cubic-bezier(0.4, 0, 0.2, 1)` and `ease-out` are at these times.
        for (t, ease, out) in [(0., 0., 0.), (0.25, 0.1296, 0.3778), (0.5, 0.7756, 0.6846), (0.75, 0.9685, 0.9065), (1., 1., 1.)] {
            let (a, b) = (curve((0.4, 0., 0.2, 1.), t), curve((0., 0., 0.58, 1.), t));
            assert!((a - ease).abs() < 0.01 && (b - out).abs() < 0.01, "{t}: {a} {b}");
        }
    }
}
