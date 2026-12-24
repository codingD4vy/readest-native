//! A note shown over the page, in a box by the link that leads to it. As Readest's FootnotePopup.

use super::*;
use crate::section::Noted;

/// Room around the box, between it and the tip of its arrow, and its border, CSS px.
const AROUND: f32 = 10.0;
const ARROW: f32 = 6.0;
const BORDER: f32 = 1.0;

/// The box over the page, for the UI to draw.
#[derive(Clone)]
pub struct Popup<P> {
    /// In the page area, and the tip of its arrow, which is under the box if that is above the link.
    pub frame: Rect,
    pub tip: (f32, f32),
    pub above: bool,
    /// Its pictures, to be cut off where the box ends.
    pub tiles: Vec<Tile<P>>,
    pub highlights: Vec<Shown>,
    /// How long all of it is, and how much is scrolled past.
    pub length: f32,
    pub past: f32,
    pub can_go_back: bool,
    /// Whether the reader can be taken to where it is in the book.
    pub can_go_there: bool,
}

/// The note that is open.
pub(super) struct Over<P> {
    pub section: Section,
    /// What was opened, one from another: the last is shown.
    way: Vec<Noted>,
    /// Where the link in the page is.
    by: Vec<Rect>,
    frame: Rect,
    tip: (f32, f32),
    above: bool,
    past: f32,
    can_go_there: bool,
    pictures: HashMap<usize, (P, Arc<Covered>)>,
    pub shown: Vec<Shown>,
}

impl<P> Over<P> {
    fn room(&self) -> Rect {
        let f = self.frame;
        Rect { x: f.x + BORDER, y: f.y + BORDER, width: f.width - 2.0 * BORDER, height: f.height - 2.0 * BORDER }
    }

    /// The tiles seen, and where they go in the page area.
    fn tiles(&self) -> Vec<(usize, Rect)> {
        let (room, (length, high)) = (self.room(), self.section.strip());
        let first = (self.past / high) as usize;
        let last = ((self.past + room.height).min(length) / high).ceil() as usize;
        (first..last.max(first + 1)).map(|i| {
            (i, Rect { x: room.x, y: room.y + high * i as f32 - self.past, width: room.width, height: self.section.tile_height(i) })
        }).collect()
    }

    /// The tile at a point of the page area, or nearest to it, and the point on it.
    fn tile_at(&self, x: f32, y: f32) -> (usize, f32, f32) {
        let (room, high) = (self.room(), self.section.strip().1);
        let (x, y) = (x.clamp(room.x, room.x + room.width), y.clamp(room.y, room.y + room.height));
        let down = y - room.y + self.past;
        let tile = ((down / high) as usize).min(self.section.tiles() - 1);
        (tile, x - room.x, down - high * tile as f32)
    }

    pub fn rects(&mut self, a: Place, b: Place) -> Vec<Rect> {
        let room = self.room();
        let mut out = Vec::new();
        for (k, (tile, place)) in self.tiles().into_iter().enumerate() {
            let rects = self.section.rects(tile, a, b).into_iter().filter(|r| k == 0 || r.y >= 0.0);
            out.extend(rects.map(|r| r.placed(1.0, place.x, place.y)));
        }
        // Only what the box shows.
        out.retain(|r| r.y + r.height / 2.0 > room.y && r.y + r.height / 2.0 < room.y + room.height);
        out
    }

    pub fn between(&self, from: (f32, f32), to: (f32, f32)) -> Option<(Place, Place)> {
        let place = |(x, y)| {
            let (tile, x, y) = self.tile_at(x, y);
            self.section.place_at(tile, x, y)
        };
        place(from).zip(place(to)).filter(|(a, b)| a != b)
    }

    pub fn word_at(&mut self, x: f32, y: f32) -> Option<(Place, Place)> {
        let (tile, x, y) = self.tile_at(x, y);
        self.section.word_at(tile, x, y)
    }

    pub fn under(&mut self, x: f32, y: f32) -> Under {
        let (tile, x, y) = self.tile_at(x, y);
        if self.section.link_at(tile, x, y).is_some() { Under::Link } else if self.section.is_text(tile, x, y) { Under::Text } else { Under::Nothing }
    }
}

impl<P: Clone> Reader<'_, P> {
    /// Opens the note a link of the page, or of the note open, leads to. False when it is no note.
    pub(super) fn open_note(&mut self, way: Vec<Noted>, by: Vec<Rect>) -> Result<bool> {
        let (Doc::Epub(book), Some(to), Some(first), Some(last)) = (&self.doc, way.last(), by.first(), by.last()) else { return Ok(false) };
        let (width, height) = (self.style.width, self.style.height);
        // By the side of the link with more room, as the popup for a selection.
        let (up, down) = (first.y - 12.0, last.y + last.height + ARROW);
        let above = up > height - down;
        let (line, y) = if above { (first, up) } else { (last, down) };
        let inside = |v: f32, room: f32| v.clamp(AROUND, (room - AROUND).max(AROUND));
        let tip = (inside(line.x + line.width / 2.0, width), inside(y, height));
        let room = if above { tip.1 - AROUND } else { height - tip.1 - AROUND - ARROW }.min(height - AROUND - 12.0).max(50.0);
        let widest = (width - 2.0 * AROUND).min(720.0);
        let mut wide = 360f32.max(width / 4.0).min(widest);
        let mut tries = 0;
        let (section, high) = loop {
            let Some(section) = Section::note(book, to, &self.style, &self.fonts, wide - 2.0 * BORDER)? else { return Ok(false) };
            let length = section.strip().0;
            let high = (length + 2.0 * BORDER).min(room);
            // One much longer than its box gets a wider one.
            let wider = if length / high > 1.5 && tries < 3 { (360.0 * length / high).min(widest) } else { wide };
            if (wider - wide).abs() < 1.0 {
                break (section, high);
            }
            (wide, tries) = (wider, tries + 1);
        };
        let can_go_there = match to {
            // A note that the page hides is nowhere to go to.
            Noted::Link { section, fragment: Some(f), .. } => self.sections.get(section).is_none_or(|s| s.shows(f)),
            Noted::Link { .. } => true,
            Noted::Text(_) => false,
        };
        let snap = |v: f32| (v * self.style.scale).round() / self.style.scale;
        let y = if above { tip.1 - high } else { tip.1 + ARROW };
        let frame = Rect {
            x: snap((tip.0 - wide / 2.0).min(width - AROUND - wide).max(AROUND)),
            y: snap(y.min(height - AROUND - high).max(AROUND)),
            width: wide,
            height: high,
        };
        if matches!(self.selected, Some(Part::Note(..))) {
            self.select(None)?;
        }
        self.over_page = Some(Over { section, way, by, frame, tip, above, past: 0.0, can_go_there, pictures: HashMap::new(), shown: Vec::new() });
        self.show()?;
        Ok(true)
    }

    pub(super) fn close_note(&mut self) -> Result<()> {
        if self.over_page.take().is_none() {
            return Ok(());
        }
        if matches!(self.selected, Some(Part::Note(..))) {
            self.select(None)?;
        }
        self.show()
    }

    pub(super) fn scroll_note(&mut self, by: f32) -> Result<()> {
        let Some(over) = &mut self.over_page else { return Ok(()) };
        let past = (over.past + by).min(over.section.strip().0 - over.room().height).max(0.0);
        let past = (past * self.style.scale).round() / self.style.scale;
        if past == over.past {
            return Ok(());
        }
        over.past = past;
        self.show()
    }

    pub(super) fn note_back(&mut self) -> Result<()> {
        let Some(over) = &self.over_page else { return Ok(()) };
        let (mut way, by) = (over.way.clone(), over.by.clone());
        if way.len() > 1 {
            way.pop();
            self.open_note(way, by)?;
        }
        Ok(())
    }

    /// Leaves the note for the page it is on.
    pub(super) fn go_to_note(&mut self) -> Result<()> {
        let to = self.over_page.take().and_then(|over| over.way.last().cloned());
        let Some(Noted::Link { section, fragment, .. }) = to else { return self.show() };
        self.follow(section, fragment.as_deref())
    }

    pub(super) fn tap_note(&mut self, x: f32, y: f32) -> Result<()> {
        let Some(over) = &mut self.over_page else { return Ok(()) };
        if let Some(hit) = over.shown.iter().rev().find(|h| h.rects.iter().any(|r| r.contains(x, y))) {
            (self.tell)(Tell::Highlight(hit.id.clone()));
            return Ok(());
        }
        let (tile, x, y) = over.tile_at(x, y);
        let Some(a) = over.section.link_at(tile, x, y) else { return Ok(()) };
        match (over.section.link(a), &self.doc) {
            (Some(Link::Web(url)), _) => (self.tell)(Tell::Web(url)),
            (Some(Link::Book(path, fragment)), Doc::Epub(book)) => {
                let Some(section) = book.spine.iter().position(|s| s.path == path) else { return Ok(()) };
                // A note's own number, often a link to itself.
                let here = matches!(over.way.last(), Some(Noted::Link { fragment: Some(f), .. }) if over.section.id_of(a) == Some(f));
                if here {
                    return Ok(());
                }
                let reference = over.section.reference(a).followed();
                let (mut way, by) = (over.way.clone(), over.by.clone());
                way.push(Noted::Link { section, fragment: fragment.clone(), reference });
                if !self.open_note(way, by)? {
                    self.over_page = None;
                    self.follow(section, fragment.as_deref())?;
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// The box as it is now, with the highlights in it.
    pub(super) fn popup(&mut self) -> Option<Popup<P>> {
        let over = self.over_page.as_mut()?;
        let notes: Vec<Note> = self.open.config().booknotes.iter()
            .filter(|n| n.is_shown() && n.kind == "annotation" && cfi::section(&n.cfi) == Some(over.section.index)).cloned().collect();
        over.shown = notes.into_iter().filter_map(|note| {
            let (a, b) = over.section.find(&note.cfi)?;
            Shown::of(&note, over.rects(a, b))
        }).collect();
        let mut tiles = Vec::new();
        for (i, rect) in over.tiles() {
            if !over.pictures.contains_key(&i) {
                let image = over.section.paint(i);
                let covered = Arc::new(Covered::of(&image, image.width as f32 / self.style.scale));
                over.pictures.insert(i, ((self.picture)(image), covered));
            }
            let (image, covered) = over.pictures[&i].clone();
            tiles.push(Tile { image, covered, paper: None, rect });
        }
        Some(Popup {
            frame: over.frame,
            tip: over.tip,
            above: over.above,
            tiles,
            highlights: over.shown.clone(),
            length: over.section.strip().0,
            past: over.past,
            can_go_back: over.way.len() > 1,
            can_go_there: over.can_go_there,
        })
    }
}
