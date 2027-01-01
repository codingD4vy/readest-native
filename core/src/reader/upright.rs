//! A vertical book's page is laid out lying on its side: see `PageStyle::vertical`. What is asked about a point of the
//! screen is asked about that page, and what is told of it is where it is on the screen. `high` is how high the page is
//! as it lies: the screen's width.

use super::*;

fn point((x, y): (f32, f32), high: f32) -> (f32, f32) {
    (high - y, x)
}

fn all(rects: &mut [Rect], high: f32) {
    rects.iter_mut().for_each(|r| *r = r.upright(high));
}

impl Ask {
    pub(super) fn laid_down(self, high: f32, zoomed: bool) -> Self {
        let at = |x: f32, y: f32| (y, high - x);
        let dot = |d: Dot| Dot { x: d.y, y: f64::from(high) - d.x, ..d };
        match self {
            // Panning a magnified page moves both axes, including the pinch anchor.
            Ask::Zoom(zoom, held) => Ask::Zoom(zoom, held.map(|pair| pair.map(|(x, y)| at(x, y)))),
            Ask::Scroll(x, y) if zoomed => Ask::Scroll(y, -x),
            // A wheel goes along the strip, whose next lines are on the left.
            Ask::Scroll(x, y) => Ask::Scroll(0.0, if x.abs() > y.abs() { -x } else { y }),
            Ask::Press { at: (x, y), by, on } => Ask::Press { at: at(x, y), by, on },
            Ask::Stretch { id, end, to: (x, y), words, done } => Ask::Stretch { id, end, to: at(x, y), words, done },
            Ask::Pull(x, y) => { let (x, y) = at(x, y); Ask::Pull(x, y) }
            Ask::SelectWord(x, y) => { let (x, y) = at(x, y); Ask::SelectWord(x, y) }
            Ask::Hold(x, y) => { let (x, y) = at(x, y); Ask::Hold(x, y) }
            Ask::Tap(x, y) => { let (x, y) = at(x, y); Ask::Tap(x, y) }
            Ask::Point(x, y) => { let (x, y) = at(x, y); Ask::Point(x, y) }
            Ask::Look(Look::At(x, y)) => { let (x, y) = at(x, y); Ask::Look(Look::At(x, y)) }
            Ask::Look(Look::File(x, y)) => { let (x, y) = at(x, y); Ask::Look(Look::File(x, y)) }
            Ask::Draw(dots, marker, color, width) => Ask::Draw(dots.into_iter().map(dot).collect(), marker, color, width),
            Ask::Erase(way, radius) => Ask::Erase(way.into_iter().map(dot).collect(), radius),
            Ask::PickInk(Some(r)) => Ask::PickInk(Some(Rect { x: r.y, y: high - r.x - r.width, width: r.height, height: r.width })),
            ask => ask,
        }
    }
}

impl<P> Tell<P> {
    pub(super) fn upright(mut self, high: f32) -> Self {
        match &mut self {
            Tell::Page(page) | Tell::Peek(_, Some(page)) => page.stand_up(high),
            Tell::Selection(Some(s)) => {
                all(&mut s.rects, high);
                all(&mut s.lit, high);
            }
            Tell::Spoken(rects, ahead) => {
                all(rects, high);
                ahead.iter_mut().for_each(|a| a.0 = a.0.upright(high));
            }
            Tell::Ink(Some(note)) => (note.mark, note.size) = (note.mark.upright(high), (note.size.1, note.size.0)),
            Tell::PictureFile { at, .. } => *at = point(*at, high),
            Tell::Full(x, y) => (*x, *y) = point((*x, *y), high),
            _ => {}
        }
        self
    }
}

impl<P> Page<P> {
    fn stand_up(&mut self, high: f32) {
        self.tiles.iter_mut().for_each(|t| t.rect = t.rect.upright(high));
        self.highlights.iter_mut().for_each(|h| all(&mut h.rects, high));
        if let Some((rects, lit, _)) = &mut self.selected {
            all(rects, high);
            all(lit, high);
        }
        [&mut self.found, &mut self.reached, &mut self.spoken].into_iter().for_each(|rects| all(rects, high));
        self.ahead.iter_mut().for_each(|a| a.0 = a.0.upright(high));
        self.ink.iter_mut().for_each(|i| i.1 = i.1.upright(high));
        if let Some(picked) = &mut self.picked {
            picked.room = picked.room.upright(high);
        }
        if let Some(note) = &mut self.note {
            (note.frame, note.tip) = (note.frame.upright(high), point(note.tip, high));
            note.tiles.iter_mut().for_each(|t| t.rect = t.rect.upright(high));
            note.highlights.iter_mut().for_each(|h| all(&mut h.rects, high));
        }
        self.board = self.board.upright(high);
        self.size = (self.size.1, self.size.0);
        if self.zoom > 1.0 {
            self.beyond = (self.beyond.1, self.beyond.0);
            // Strips keep their cross-axis offset in aside, as for horizontal PDFs.
            if self.strip.is_none() {
                (self.aside, self.above) = (self.beyond.0 - self.above, self.aside);
            }
        }
        (self.vertical, self.sideways) = (true, self.strip.is_some());
    }
}

#[test]
fn what_is_asked_and_told_is_about_the_same_place() {
    // A letter at the start of the first line is at the right on the screen, at its top; and the next line is on its left.
    let (first, next) = (Rect { x: 24.0, y: 10.0, width: 16.0, height: 20.0 }, Rect { x: 24.0, y: 30.0, width: 16.0, height: 20.0 });
    let (a, b) = (first.upright(300.0), next.upright(300.0));
    assert_eq!((a, b.x), (Rect { x: 270.0, y: 24.0, width: 20.0, height: 16.0 }, 250.0));
    let Ask::Tap(x, y) = Ask::Tap(a.x + 1.0, a.y + 1.0).laid_down(300.0, false) else { panic!() };
    assert!(first.contains(x, y) && point((x, y), 300.0) == (a.x + 1.0, a.y + 1.0));
    assert!(matches!(Ask::Scroll(-5.0, 1.0).laid_down(300.0, false), Ask::Scroll(_, 5.0)));
}
