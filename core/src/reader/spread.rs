//! A PDF's page that is zoomed into, as the best viewers have it (Google's for Android, Subsampling Scale Image View, Telephoto):
//! sharp are only the parts that are seen, and under them lies a small picture of all of the page for as long as it is near.
//! While fingers zoom, nothing is painted: what is there is drawn larger or smaller. For that there is more than the window
//! shows: all that would come into sight as far out as they can go.

use super::*;

/// The key of the small picture under a page.
pub(super) fn under(at: At) -> At {
    (at.0, usize::MAX - at.1)
}

pub(super) fn is_under(key: At) -> bool {
    key.1 > usize::MAX / 2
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
    /// Does this as if the window went on as far as there is something to see with the pages at half their size.
    fn widely<T>(&mut self, does: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let (at, over) = (self.at, self.over);
        let done = self.widen().and_then(|()| does(self));
        (self.at, self.over, self.wide.past) = (at, over, 0.0);
        done
    }

    fn widen(&mut self) -> Result<()> {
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
        Ok(())
    }

    /// Has the page go on beyond the window.
    pub(super) fn spread(&mut self, page: &mut Page<P>) -> Result<()> {
        let (tiles, ink, highlights) = self.widely(Self::beyond_window)?;
        // The last may be where words were read to.
        let ended = page.highlights.split_off(self.shown.len().min(page.highlights.len()));
        (page.tiles, page.ink, page.highlights) = (tiles, ink, highlights);
        page.highlights.extend(ended);
        Ok(())
    }

    /// What is under every page that fingers can bring into sight.
    pub(super) fn all_under(&mut self) -> Result<Vec<Piece>> {
        self.widely(|r| {
            let screen = r.screen(r.at)?;
            let places = r.places(&screen);
            Ok(screen.iter().zip(&places).map(|(&at, place)| r.small(at, place)).collect())
        })
    }

    /// What to paint under a page: half as large as the window is long, as Google has it.
    fn small(&self, at: At, place: &(Rect, f32)) -> Piece {
        let all = self.cropped(at, place);
        let by = (self.style.width.max(self.style.height) / 2.0 / all.width.max(all.height).max(1.0)).min(1.0);
        let less = |r: Rect| Rect { x: r.x * by, y: r.y * by, width: r.width * by, height: r.height * by };
        (under(at), less(all), (less(place.0), place.1 * by))
    }

    /// How far around the window parts are painted before they are seen, as Chromium has it.
    pub(super) fn border(&self) -> f32 {
        (0.15 * self.style.width.max(self.style.height)).min(312.0 / self.style.scale)
    }

    /// What is seen of a page there by its small picture, if that is painted.
    pub(super) fn beneath(&self, at: At, rect: Rect, place: &(Rect, f32)) -> Option<Tile<P>> {
        let ((image, covered, paper), all) = (self.pictures.get(&under(at))?.clone(), self.cropped(at, place));
        let ratio = all.width / covered.wide.max(1.0);
        Some(Tile { image, covered, paper, rect, ratio, of: Some(all) })
    }

    fn beyond_window(&mut self) -> Result<(Vec<Tile<P>>, Vec<(P, Rect)>, Vec<Shown>)> {
        const FAR: f32 = 1e6;
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        let (width, height) = (self.style.width, self.style.height);
        let off = |r: &Rect| (r.y - height).max(-r.y - r.height).max(0.0) + (r.x - width).max(-r.x - r.width).max(0.0);
        let (mut tiles, mut wanted) = (Vec::new(), Vec::new());
        for (&at, place) in screen.iter().zip(&places) {
            let (all, parts) = (self.cropped(at, place), self.parts(at, place, FAR));
            let own = |key: &At| self.pictures.get(key).cloned();
            // The sharp ones lie together. Around them it is all one, or there would be hundreds.
            let sharp = parts.iter().filter(|p| self.pictures.contains_key(&p.0)).map(|p| p.1).reduce(|a, b| {
                let (x, y) = (a.x.min(b.x), a.y.min(b.y));
                Rect { x, y, width: (a.x + a.width).max(b.x + b.width) - x, height: (a.y + a.height).max(b.y + b.height) - y }
            });
            let around = |s: Rect| {
                let (right, bottom, end, low) = (s.x + s.width, s.y + s.height, all.x + all.width, all.y + all.height);
                [(all.x, all.y, end, s.y), (all.x, bottom, end, low), (all.x, s.y, s.x, bottom), (right, s.y, end, bottom)].map(|(x, y, to, down)| Rect { x, y, width: to - x, height: down - y })
            };
            let blurred: Vec<Rect> = sharp.map_or(vec![all], |s| around(s).into_iter().filter(|r| r.width > 0.1 && r.height > 0.1).collect());
            let inside = |r: &Rect| sharp.is_some_and(|s| r.x + r.width / 2.0 > s.x && r.x + r.width / 2.0 < s.x + s.width && r.y + r.height / 2.0 > s.y && r.y + r.height / 2.0 < s.y + s.height);
            let cells = parts.iter().filter(|p| inside(&p.1)).map(|p| (own(&p.0), p.1)).chain(blurred.into_iter().map(|r| (None, r)));
            let before = tiles.len();
            for (own, rect) in cells {
                tiles.push(match own {
                    Some((image, covered, paper)) => Tile { image, covered, paper, rect, of: None, ratio: 1.0 },
                    None => self.beneath(at, rect, place).unwrap_or_else(|| {
                        let (image, covered, paper) = self.blank();
                        Tile { image, covered, paper, rect, of: None, ratio: 1.0 }
                    }),
                });
            }
            // Only pages of which there is nothing are painted now.
            if tiles.len() > before + 1 || sharp.is_none() {
                wanted.extend((!self.pictures.contains_key(&under(at))).then(|| (off(&all), self.small(at, place))));
            }
        }
        wanted.sort_by(|a, b| a.0.total_cmp(&b.0));
        self.painting.missing |= !wanted.is_empty();
        self.wide.wanted = wanted.into_iter().map(|w| w.1).collect();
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
