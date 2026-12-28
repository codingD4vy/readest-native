//! While two fingers zoom a PDF there is more of it than the window shows: all that would come into
//! sight as far out as they can go, as Readest has the pages around in its document anyway.

use super::*;

/// How a PDF's page is painted for that where it has only parts about the window: all of it, but small.
fn small(at: At) -> At {
    (at.0, usize::MAX - at.1)
}

/// What is still to be painted, the nearest first.
pub(super) type Wanted = Vec<Piece>;

#[derive(Default)]
pub(super) struct Spread {
    pub on: bool,
    /// How much more of the strip than the window is seen.
    pub past: f32,
    pub wanted: Wanted,
}

impl<P: Clone> Reader<'_, P> {
    /// Has the page go on beyond the window.
    pub(super) fn spread(&mut self, page: &mut Page<P>) -> Result<()> {
        let (at, over) = (self.at, self.over);
        if self.flows() {
            // Half the size is the smallest.
            let past = self.window().1 * (2.0 * self.zoom - 1.0).max(0.0);
            let mut before = 0.0;
            while before < past && let Some(one) = self.next_on_strip(self.at, -1)?.filter(|a| *a != self.at) {
                let high = self.height_of(one)?;
                (self.at, self.over.1, before) = (one, self.over.1 + high, before + high);
            }
            self.wide.past = past;
        }
        let more = self.beyond_window();
        (self.at, self.over, self.wide.past) = (at, over, 0.0);
        let (tiles, ink, highlights) = more?;
        // The last may be where words were read to.
        let ended = page.highlights.split_off(self.shown.len().min(page.highlights.len()));
        (page.tiles, page.ink, page.highlights) = (tiles, ink, highlights);
        page.highlights.extend(ended);
        Ok(())
    }

    fn beyond_window(&mut self) -> Result<(Vec<Tile<P>>, Vec<(P, Rect)>, Vec<Shown>)> {
        const FAR: f32 = 1e6;
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        let (width, height) = (self.style.width, self.style.height);
        let off = |r: &Rect| (r.y - height).max(-r.y - r.height).max(0.0) + (r.x - width).max(-r.x - r.width).max(0.0);
        let (mut tiles, mut wanted) = (Vec::new(), Wanted::new());
        for (&at, place) in screen.iter().zip(&places) {
            let (all, parts) = (self.cropped(at, place), self.parts(at, place, FAR));
            let whole = parts.len() == 1 && parts[0].0 == at;
            // No larger than at 100%, and small enough to be painted at once.
            let by = (1.0 / self.zoom).min(0.5);
            let under = if whole { None } else { self.pictures.get(&small(at)).cloned() };
            if whole && !self.pictures.contains_key(&at) {
                wanted.push((at, all, *place));
            } else if !whole && under.is_none() {
                let less = |r: Rect| Rect { x: r.x * by, y: r.y * by, width: r.width * by, height: r.height * by };
                wanted.push((small(at), less(all), (less(place.0), place.1 * by)));
            }
            for (key, rect) in parts {
                let ((image, covered, paper), of, ratio) = match (self.pictures.get(&key), &under) {
                    (Some(own), _) => (own.clone(), None, 1.0),
                    (None, Some(under)) => (under.clone(), Some(all), 1.0 / by),
                    (None, None) => (self.blank(), None, 1.0),
                };
                tiles.push(Tile { image, covered, paper, rect, of, ratio });
            }
        }
        wanted.sort_by(|a, b| off(&a.1).total_cmp(&off(&b.1)));
        self.painting.missing |= !wanted.is_empty();
        self.wide.wanted = wanted;
        Ok((tiles, self.ink_beyond()?, self.highlights()?))
    }

    /// Has the next of it painted.
    pub(super) fn paint_beyond(&mut self) {
        // One at a time: whoever draws has to go on doing so while the fingers move.
        if self.painting.paints() {
            return;
        }
        let next = self.wide.wanted.iter().find(|w| !self.pictures.contains_key(&w.0)).copied();
        self.order(next.as_slice());
    }
}
