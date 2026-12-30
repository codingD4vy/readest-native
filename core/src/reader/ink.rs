//! Drawing on the open book: strokes are tied to what they mark, put where that is now, and kept
//! in the book's notes as they are drawn. A page of a PDF has one drawing, a note in the margin is
//! one, and so are marks on the text that were drawn one after another or touch.

use super::*;
use crate::ink::{self, Dot, Shape, Stroke, Trace, margin, merge};

/// A letter written soon after another and close to it goes with the same words.
const BURST: Duration = Duration::from_secs(4);
const BURST_GAP: f32 = 0.05;
/// How far, in lines, ink may be beside text and still be on it.
const REACH: f32 = 0.6;
/// A box smaller than this is a tap, on what is that near.
const TAP: f32 = 12.0;

type Span = (Place, Place);

/// A stroke, the note it is of, and the section or page it is on.
#[derive(Clone, Debug, PartialEq)]
struct Kept {
    note: String,
    section: usize,
    stroke: Stroke,
}

/// How wide a note in the margin is that is picked whole, and how far that goes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Width {
    pub left: bool,
    pub now: f32,
    pub most: f32,
}

/// The narrowest one can be made.
pub const NARROWEST: f32 = 80.0;

/// A note that is folded, opened: as it was written, and where its mark is.
#[derive(Clone)]
pub struct Unfolded<P> {
    pub picture: P,
    pub size: (f32, f32),
    pub mark: Rect,
    pub left: bool,
}

/// What one act did to the strokes: at which place, what was there, and what is now.
struct Change {
    at: usize,
    was: Option<Kept>,
    is: Option<Kept>,
}

/// The strokes picked, as they show.
#[derive(Clone, Debug, PartialEq)]
pub struct Picked {
    pub room: Rect,
    /// If all have the same.
    pub color: Option<String>,
    /// Whether all are a marker's.
    pub marker: bool,
    pub width: Option<Width>,
}

/// Where what a stroke is tied to is in its chapter: its lines, whether it is a letter, and where that is.
type Tied = Option<(Vec<Rect>, bool, Rect)>;

/// The stroke drawn last, which the next one may go with.
struct Last {
    span: Option<Span>,
    section: usize,
    at: Instant,
    room: Rect,
    drawing: String,
}

#[derive(Default)]
pub(super) struct Drawing {
    strokes: Vec<Kept>,
    read: bool,
    undo: Vec<Vec<Change>>,
    redo: Vec<Vec<Change>>,
    /// The reader draws. Until they are done, notes in the margins stay as they are laid out.
    on: bool,
    last: Option<Last>,
    tied: HashMap<String, Tied>,
    /// The notes beside each chapter, the widths the reader set for them, and the one being set.
    margins: HashMap<usize, margin::Notes>,
    wraps: HashMap<String, f64>,
    draft: Option<(String, f64)>,
    picked: Vec<String>,
    /// How many strokes were drawn, so that the window knows which of its own are here.
    pub drawn: u32,
}

/// Ink that moves with a page or a chapter: placed from the corner of that, and painted once, in parts.
pub(super) struct Sheet<P> {
    traces: Vec<Trace>,
    /// How wide the page is, and its pixels to one of CSS.
    of: (f32, f32),
    patches: Vec<Patch<P>>,
}

struct Patch<P> {
    room: Rect,
    traces: Vec<Trace>,
    /// By column and row; none where nothing is drawn.
    parts: HashMap<(usize, usize), Option<(P, Rect)>>,
}

/// How large those parts are, pixels.
const PART: f32 = 1024.0;

/// A section on the screen: how far its coordinates are off those of the page area, and which of
/// its tiles show.
#[derive(Clone)]
struct Here {
    section: usize,
    off: (f32, f32),
    tiles: Vec<(usize, Rect)>,
}

fn moved(r: &Rect, (x, y): (f32, f32)) -> Rect {
    Rect { x: r.x + x, y: r.y + y, ..*r }
}

fn new_id(kind: &str) -> String {
    // A time and some chance, in Readest's letters.
    let mut n = crate::library::now() * 1296 + fastrand::u64(..1296);
    let mut digits = Vec::new();
    while n > 0 {
        digits.push(char::from_digit((n % 36) as u32, 36).unwrap_or('0'));
        n /= 36;
    }
    kind.chars().chain(digits.into_iter().rev()).collect()
}

/// What ink is tied to is found by asking what is at points of the page.
struct Finder<'s> {
    section: &'s mut Section,
    here: Here,
    flows: bool,
    order: HashMap<blitz_dom::NodeId, usize>,
    g: Geometry,
    width: f32,
    notes: &'s mut margin::Notes,
    /// The page lies on its side.
    vertical: bool,
}

/// How a line that lies on its side stands on the screen, but for where. As Readest keeps them, strokes of a vertical book
/// are given as it stands, by all of the box of what they mark.
fn stood(dots: &[Dot]) -> Vec<Dot> {
    dots.iter().map(|d| Dot { x: -d.y, y: d.x, ..*d }).collect()
}

fn laid(dots: Vec<Dot>) -> Vec<Dot> {
    dots.into_iter().map(|d| Dot { x: d.y, y: -d.x, ..d }).collect()
}

/// A stroke as it is tied to what it marks.
struct Pinned {
    to: To,
    shape: Option<String>,
    edge: Option<f64>,
    dots: Vec<Dot>,
}

enum To {
    Text(Span),
    /// The note in the margin that it joins, by what that is tied to, and how much smaller that shows than it was written.
    Note { anchor: String, drawing: String, scale: f64 },
}

/// A column of text on the page, and where the margins beside it end.
struct Column {
    left: f32,
    right: f32,
    start: f32,
    end: f32,
}

/// That of a tile that is there.
fn column(g: &Geometry, width: f32, place: &Rect) -> Column {
    let left = place.x + g.text_left;
    // The outer ones have all of the room beside the pages.
    let start = if place.x - g.left < 1.0 { 0.0 } else { place.x };
    let end = if place.x + g.tile > g.left + g.tile * g.columns as f32 - 1.0 { width } else { place.x + g.tile };
    Column { left, right: left + g.text_width, start: start.min(left), end: end.max(left + g.text_width) }
}

impl Finder<'_> {
    fn lines(&mut self, (a, b): Span) -> Vec<Rect> {
        let boxes = self.section.boxes(a, b);
        ink::lines(&boxes).iter().map(|r| moved(r, self.here.off)).collect()
    }

    fn room(&mut self, span: Span) -> Option<Rect> {
        ink::whole(&self.lines(span)).filter(|r| r.height > 0.0)
    }

    /// What is nearest to a point, of what shows.
    fn at(&mut self, x: f32, y: f32) -> Option<Span> {
        let off = |r: &Rect| if self.flows { (r.y - y).max(y - r.y - r.height) } else { (r.x - x).max(x - r.x - r.width) }.max(0.0);
        let (tile, place) = *self.here.tiles.iter().min_by(|a, b| off(&a.1).total_cmp(&off(&b.1)))?;
        let span = self.section.content_at(tile, x - place.x, y - place.y)?;
        let Some(room) = self.room(span) else { return Some(span) };
        let point = (room.x + room.width / 2.0 - self.here.off.0, room.y + room.height / 2.0 - self.here.off.1);
        let tile = self.section.tile_of(point);
        (self.flows || self.here.tiles.iter().any(|t| t.0 == tile)).then_some(span)
    }

    fn exactly(&mut self, x: f32, y: f32) -> Option<Span> {
        let span = self.at(x, y)?;
        self.room(span).filter(|r| x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height).map(|_| span)
    }

    /// What ink at a point is on. Between two lines that is the upper one, as an underline's is.
    fn covered(&mut self, x: f32, y: f32) -> Option<Span> {
        let near = |r: &Rect| {
            let far = r.height * REACH;
            x >= r.x - far && x <= r.x + r.width + far && y >= r.y - far && y <= r.y + r.height + far
        };
        let hit = self.at(x, y)?;
        let room = self.room(hit)?;
        if y >= room.y && y <= room.y + room.height {
            return Some(hit);
        }
        for step in [0.5, 1.0] {
            let above = self.at(x, y - room.height * step).and_then(|s| Some((s, self.room(s)?)));
            if let Some((above, _)) = above.filter(|(_, r)| y >= r.y && near(r)) {
                return Some(above);
            }
        }
        near(&room).then_some(hit)
    }

    /// From the first thing to the last that is found at these points.
    fn span(&mut self, points: &[Dot], words: bool, mut find: impl FnMut(&mut Self, f32, f32) -> Option<Span>) -> Option<Span> {
        let found: Vec<Span> = points.iter().filter_map(|d| find(self, d.x as f32, d.y as f32)).collect();
        let key = |p: &Place| (self.order.get(&p.node).copied().unwrap_or(0), p.offset);
        let first = found.iter().map(|s| s.0).min_by_key(key)?;
        let last = found.iter().map(|s| s.1).max_by_key(key)?;
        Some(if words { self.section.whole_words((first, last)) } else { (first, last) })
    }

    /// The first thing met on the way from one point to another.
    fn toward(&mut self, from: (f32, f32), to: (f32, f32)) -> Option<Span> {
        (0..=8).find_map(|i| {
            let t = i as f32 / 8.0;
            let span = self.at(from.0 + (to.0 - from.0) * t, from.1 + (to.1 - from.1) * t)?;
            if self.room(span).is_some() {
                return Some(span);
            }
            let before = self.section.letter_before(span)?;
            self.room(before).map(|_| before)
        })
    }

    /// The words on one line that an underline is under. A hand isn't steady, and touches the next line too.
    fn on_line(&mut self, points: &[Dot]) -> Option<Span> {
        let mut rooms: Vec<Rect> = points.iter().filter_map(|d| { let s = self.covered(d.x as f32, d.y as f32)?; self.room(s) }).collect();
        let middle = |r: &Rect| r.y + r.height / 2.0;
        rooms.sort_by(|a, b| middle(a).total_cmp(&middle(b)));
        let line = *rooms.get(rooms.len() / 2)?;
        let on = |this: &mut Self, x: f32, y: f32| {
            let hit = this.covered(x, y)?;
            this.room(hit).filter(|r| (middle(r) - middle(&line)).abs() < r.height.max(line.height) / 2.0).map(|_| hit)
        };
        let span = self.span(points, true, on)?;
        // A word cut at the line's end would bring in the next line.
        if self.lines(span).len() > 1 { self.span(points, false, on) } else { Some(span) }
    }

    /// The box of a letter. The first one after a hyphen at a line's end has that of the hyphen too.
    fn letter(&mut self, (a, b): Span) -> Option<Rect> {
        self.section.boxes(a, b).last().map(|r| moved(r, self.here.off)).filter(|r| r.height > 0.0)
    }

    /// A line drawn in a margin: of the note that is there, or the first of one.
    fn note(&mut self, dots: &[Dot], b: &Rect, center: f32) -> Option<Pinned> {
        let (x, y) = (dots[0].x as f32, dots[0].y as f32);
        let across = b.x + b.width / 2.0;
        let off = |r: &Rect| (r.x - across).max(across - r.x - r.width).max(0.0);
        let place = self.here.tiles.iter().map(|t| t.1).min_by(|a, b| off(a).total_cmp(&off(b)))?;
        let column = column(&self.g, self.width, &place);
        if (column.left..=column.right).contains(&across) {
            return None;
        }
        let left = across < column.left;
        let middle = (column.left + column.right) / 2.0;
        let edge = if left { column.left } else { column.right };
        let mut beside = self.toward((if left { edge + 1.0 } else { edge - 1.0 }, y), (middle, y)).or_else(|| self.toward((x, y), (middle, center)))?;
        if !self.section.is_letter(beside) {
            return None;
        }
        // After a hyphen at the line's end is the first letter of the next line; the one before it is on this one.
        if self.letter(beside).is_some_and(|r| r.y > y) {
            let mut before = self.section.letter_before(beside);
            while let Some(b) = before.filter(|b| self.section.text_of(b.0, b.1) == "\u{ad}") {
                before = self.section.letter_before(b);
            }
            let on_it = |r: &Rect| r.y <= y && r.y + r.height >= y;
            beside = before.filter(|b| self.letter(*b).is_some_and(|r| on_it(&r))).unwrap_or(beside);
        }
        let room = self.letter(beside)?;
        // A bar or a bracket marks the lines beside it, unless it is drawn on a note.
        let is_bar = ink::is_bar(b, room.height);
        let there = |x: f32, y: f32| (x - self.here.off.0, y - self.here.off.1);
        let (bx, by) = there(b.x, b.y);
        if let Some(note) = self.notes.near(&Rect { x: bx, y: by, ..*b }, is_bar).cloned() {
            let first = note.strokes.first()?;
            let there: Vec<Dot> = dots.iter().map(|d| Dot { x: d.x - f64::from(self.here.off.0), y: d.y - f64::from(self.here.off.1), ..*d }).collect();
            let to = To::Note { anchor: first.anchor.clone()?, drawing: note.id.clone(), scale: note.scale };
            return Some(Pinned { to, shape: first.shape.clone(), edge: first.edge, dots: self.notes.join(&note, &there) });
        }
        if is_bar {
            return None;
        }
        // One drawn over words marks them, however far out it goes: round the last ones, or an arrow
        // from them. A letter can brush the text's edge.
        let inside = if left { b.x + b.width - edge } else { edge - b.x };
        if inside > room.height / 4.0 && self.span(&few(&ink::dense(dots, f64::from(room.height) / 2.0)), true, Self::covered).is_some() {
            return None;
        }
        let far = (f64::from(edge - room.x) / f64::from(room.height) * 1e4).round() / 1e4;
        Some(Pinned { to: To::Text(beside), shape: Some(if left { "noteL" } else { "noteR" }.into()), edge: Some(far), dots: Shape::Note.tie(dots, &[room])? })
    }

    fn tie(&mut self, dots: &[Dot], center: (f32, f32), before: Option<Span>) -> Option<Pinned> {
        // Readest has none beside lines that go down.
        let note = if self.vertical { None } else { self.note(dots, &ink::bounds(dots), center.1) };
        note.or_else(|| self.mark(dots, center, before).map(|(span, shape, dots)| Pinned { to: To::Text(span), shape: shape.name(), edge: None, dots }))
    }

    /// Ties a line on the page to what it marks.
    fn mark(&mut self, dots: &[Dot], center: (f32, f32), before: Option<Span>) -> Option<(Span, Shape, Vec<Dot>)> {
        let b = ink::bounds(dots);
        let near = self.toward((b.x + b.width / 2.0, b.y + b.height / 2.0), center);
        if let Some(line) = near.and_then(|s| self.room(s)).map(|r| r.height) {
            let flat = ink::is_flat(&b, line);
            let path = if flat { ink::dense(dots, f64::from(line) / 2.0) } else { dots.to_vec() };
            let samples = few(&path);
            let covered = if flat {
                self.on_line(&samples)
            } else {
                self.span(&ink::inside(dots), true, Self::exactly)
                    .or_else(|| self.span(&samples, true, Self::exactly))
                    .or_else(|| self.span(&samples, true, Self::covered))
            };
            let tied = if self.vertical {
                covered.zip(near).and_then(|(s, near)| self.standing(s, near, dots))
            } else {
                let shape = if flat { Shape::Flow } else { Shape::Box };
                covered.and_then(|s| Some((s, shape, shape.tie(&path, &self.lines(s))?)))
            };
            if tied.is_some() {
                return tied;
            }
        }
        // Beside the text: a bar along its lines, or a note.
        let nearest = self.toward((dots[0].x as f32, dots[0].y as f32), center)?;
        let room = self.room(nearest)?;
        if !self.vertical && ink::is_bar(&b, room.height) {
            let x = b.x + b.width / 2.0;
            let (top, bottom) = (b.y + room.height / 2.0, b.y + b.height - room.height / 2.0);
            let ends = self.toward((x, top), (center.0, top)).zip(self.toward((x, bottom), (center.0, bottom)));
            if let Some((first, last)) = ends {
                let span = (first.0, last.1);
                let lines = self.lines(span);
                let shape = ink::whole(&lines).map(|all| if x < all.x + all.width / 2.0 { Shape::Left } else { Shape::Right });
                if let Some((shape, dots)) = shape.and_then(|s| Some((s, s.tie(dots, &lines)?))) {
                    return Some((span, shape, dots));
                }
            }
        }
        // One that was left behind by a turned page isn't gone on with.
        let shows = |this: &mut Self, s: Span| this.room(s).is_some_and(|r| {
            let tile = this.section.tile_of((r.x + r.width / 2.0 - this.here.off.0, r.y + r.height / 2.0 - this.here.off.1));
            this.flows || this.here.tiles.iter().any(|t| t.0 == tile)
        });
        let at = before.filter(|s| shows(self, *s)).unwrap_or(nearest);
        let shape = if self.section.is_letter(at) { Shape::Note } else { Shape::Box };
        if self.vertical {
            let all = ink::whole(&self.lines(at))?.upright(0.0);
            return Some((at, shape, shape.tie(&stood(dots), &[all])?));
        }
        Some((at, shape, shape.tie(dots, &self.lines(at))?))
    }

    /// Ties a line on a vertical page to what it covers.
    fn standing(&mut self, span: Span, near: Span, dots: &[Dot]) -> Option<(Span, Shape, Vec<Dot>)> {
        let (dots, line) = (stood(dots), self.room(near)?.width);
        let all = ink::whole(&self.lines(span))?.upright(0.0);
        Some(if ink::is_flat(&ink::bounds(&dots), line) {
            (span, Shape::Flow, Shape::Flow.tie(&ink::dense(&dots, f64::from(line) / 2.0), &[all])?)
        } else {
            (span, Shape::Box, Shape::Box.tie(&dots, &[all])?)
        })
    }
}

/// Some of the dots of a line, to look at what is there.
fn few(dots: &[Dot]) -> Vec<Dot> {
    dots.iter().step_by((dots.len() / 24).max(1)).copied().collect()
}

fn line(s: &Stroke, page: f32, dots: Vec<Dot>) -> Trace {
    Trace { id: s.id.clone(), color: s.color.clone(), width: s.width * f64::from(page), marker: s.is_marker(), dots }
}

fn on(r: Rect, dots: &[Dot]) -> Vec<Dot> {
    dots.iter().map(|d| Dot { x: f64::from(r.x) + d.x * f64::from(r.width), y: f64::from(r.y) + d.y * f64::from(r.height), ..*d }).collect()
}

impl<P: Clone> Reader<'_, P> {
    /// Takes the strokes from the notes, if those changed.
    fn read_ink(&mut self) {
        if std::mem::replace(&mut self.ink.read, true) {
            return;
        }
        let is_pdf = matches!(self.doc, Doc::Pdf { .. });
        let mut strokes = Vec::new();
        self.ink.wraps.clear();
        for note in self.open.config().booknotes.iter().filter(|n| n.kind == "ink" && n.is_shown()) {
            self.ink.wraps.extend(merge::Meta::of(note).wrap.map(|w| (note.id.clone(), w.0)));
            let ink = note.rest.get("ink").and_then(|i| i.as_array()).into_iter().flatten();
            for stroke in ink.filter_map(|s| <Stroke as serde::Deserialize>::deserialize(s).ok()) {
                let of = |cfi: &str| self.doc.section_of(cfi);
                let section = if is_pdf { stroke.page.or(of(&note.cfi)) } else { of(stroke.anchor.as_deref().unwrap_or(&note.cfi)) };
                strokes.extend(section.map(|section| Kept { note: note.id.clone(), section, stroke }));
            }
        }
        // In whichever order the notes are.
        let sorted = |all: &[Kept]| { let mut all = all.to_vec(); all.sort_by(|a, b| a.stroke.id.cmp(&b.stroke.id)); all };
        if sorted(&strokes) != sorted(&self.ink.strokes) {
            // Another device's: what was done here can't be told apart from it any more.
            (self.ink.strokes, self.ink.undo, self.ink.redo) = (strokes, Vec::new(), Vec::new());
        }
    }

    /// What was drawn over two pages as one goes to the page it is over, once both are seen.
    fn part_spreads(&mut self) {
        if !matches!(self.doc, Doc::Pdf { .. }) || self.flows() || self.ink.strokes.iter().all(|k| k.stroke.space.is_some()) {
            return;
        }
        let pages: Vec<(usize, Rect)> = self.sheets().unwrap_or_default().into_iter().map(|(at, rect)| (at.0, rect)).collect();
        let is_old = |k: &Kept| k.stroke.space.is_none() && pages.iter().any(|p| p.0 == k.section);
        if pages.len() > 1 && pages[0].0 != pages[1].0 && self.ink.strokes.iter().any(is_old) && merge::split(&mut self.open.config().booknotes, self.at.0, &pages, page_cfi) {
            self.unsaved = true;
            self.ink.read = false;
            self.read_ink();
        }
    }

    /// The notes changed, or the pages were made anew.
    pub(super) fn forget_ink(&mut self) {
        self.ink.read = false;
    }

    pub(super) fn untie_ink(&mut self) {
        self.ink.tied.clear();
        self.ink.margins.clear();
        self.ink.last = None;
    }

    fn sections_here(&mut self) -> Result<Vec<Here>> {
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        let mut out: Vec<Here> = Vec::new();
        for (&(i, tile), (place, _)) in screen.iter().zip(places) {
            if let Some(here) = out.iter_mut().find(|h| h.section == i) {
                here.tiles.push((tile, place));
                continue;
            }
            let (across, down) = self.section(i)?.in_chapter(tile, 0.0, 0.0);
            out.push(Here { section: i, off: (place.x - across, place.y - down), tiles: vec![(tile, place)] });
        }
        Ok(out)
    }

    /// The pages of a PDF on the screen, or halves of them, and where all of each is: ink is given in parts of that.
    fn sheets(&mut self) -> Result<Vec<(At, Rect)>> {
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        Ok(screen.into_iter().zip(places).map(|(at, (place, _))| (at, place)).collect())
    }

    /// Where the pen is on the page, and by the width of which it is broad: a book's window, or the pages of a PDF there are.
    pub(super) fn board(&mut self) -> Result<Rect> {
        let window = Rect { x: 0.0, y: 0.0, width: self.style.width, height: self.style.height };
        if self.flows() || !matches!(self.doc, Doc::Pdf { .. }) {
            return Ok(window);
        }
        Ok(self.sheets()?.into_iter().map(|s| s.1).reduce(ink::union).unwrap_or(window))
    }

    /// Whether a stroke is on this half of a wide page that is shown as two.
    fn on_half(&self, (page, half): At, dots: &[Dot]) -> bool {
        let Doc::Pdf { pdf, .. } = &self.doc else { return true };
        if !self.halved(page) {
            return true;
        }
        let b = ink::bounds(dots);
        let x = (b.x + b.width / 2.0) * pdf.size(page).0;
        let off = |half| { let part = self.crop((page, half)); (x - part.x - part.width / 2.0).abs() };
        let (own, other) = (off(half), off(1 - half));
        own < other || own == other && half == 0
    }

    /// Where every stroke on the screen is now.
    fn traces(&mut self) -> Result<Vec<Trace>> {
        let all = self.sheets_of_ink()?;
        Ok(all.into_iter().flat_map(|((x, y), mut traces)| {
            traces.iter_mut().flat_map(|t| &mut t.dots).for_each(|d| (d.x, d.y) = (d.x + f64::from(x), d.y + f64::from(y)));
            traces
        }).collect())
    }

    /// Has a drawing in sight, once its page is there.
    pub(super) fn show_drawing(&mut self, note: &str) -> Result<()> {
        self.read_ink();
        let own: Vec<String> = self.ink.strokes.iter().filter(|k| k.note == note).map(|k| k.stroke.id.clone()).collect();
        let dots: Vec<Dot> = self.traces()?.into_iter().filter(|t| own.contains(&t.id)).flat_map(|t| t.dots).collect();
        if dots.is_empty() { Ok(()) } else { self.have_in_sight(ink::bounds(&dots)) }
    }

    /// The strokes on a page of a PDF that is so large.
    fn traces_on(&self, at: At, rect: Rect) -> Vec<Trace> {
        let size = Rect { x: 0.0, y: 0.0, ..rect };
        self.ink.strokes.iter().filter(|k| k.section == at.0 && self.on_half(at, &k.stroke.points)).map(|k| line(&k.stroke, rect.width, on(size, &k.stroke.points))).collect()
    }

    /// The strokes on the screen by what they move with: where that is, and they from there.
    fn sheets_of_ink(&mut self) -> Result<Vec<((f32, f32), Vec<Trace>)>> {
        // PDF strokes are anchored to the printed page, never to a generated chapter.
        if self.reflow.is_some() { return Ok(Vec::new()) }
        self.read_ink();
        self.part_spreads();
        if self.ink.strokes.is_empty() {
            self.ink.margins.clear();
            return Ok(Vec::new());
        }
        if matches!(self.doc, Doc::Pdf { .. }) {
            let sheets = self.sheets()?;
            return Ok(sheets.into_iter().map(|(at, rect)| ((rect.x, rect.y), self.traces_on(at, rect))).collect());
        }
        let page = Rect { x: 0.0, y: 0.0, width: self.style.width, height: self.style.height };
        // As the page stands, if it lies on its side.
        let vertical = self.style.vertical;
        let wide = if vertical { page.height } else { page.width };
        let (mut out, mut loose, g) = (Vec::new(), Vec::new(), Geometry::new(&self.style));
        for here in self.sections_here()? {
            let mut tied = Vec::new();
            let mut notes: Vec<margin::Note> = Vec::new();
            let strokes: Vec<(String, Stroke)> = self.ink.strokes.iter().filter(|k| k.section == here.section).map(|k| (k.note.clone(), k.stroke.clone())).collect();
            for (drawing, s) in strokes {
                let Some(anchor) = &s.anchor else {
                    // Tied to nothing, it stays where it was drawn; a strip has no such place.
                    if !self.flows() {
                        let dots = if vertical { laid(on(page.upright(0.0), &s.points)) } else { on(page, &s.points) };
                        loose.push(line(&s, wide, dots));
                    }
                    continue;
                };
                if !self.ink.tied.contains_key(anchor) {
                    let section = self.section(here.section)?;
                    let to = section.find(anchor).and_then(|(a, b)| {
                        let boxes = section.boxes(a, b);
                        Some((ink::lines(&boxes), section.is_letter((a, b)), *boxes.last()?))
                    }).filter(|t| !t.0.is_empty());
                    self.ink.tied.insert(anchor.clone(), to);
                }
                let Some((lines, by_letter, letter)) = self.ink.tied[anchor].clone() else { continue };
                let Some(room) = Some(letter).filter(|_| s.is_note()).or(ink::whole(&lines)) else { continue };
                let tile = self.section(here.section)?.tile_of((room.x + room.width / 2.0, room.y + room.height / 2.0));
                let shows = if self.flows() { here.tiles.first() } else { here.tiles.iter().find(|t| t.0 == tile) };
                let Some((_, place)) = shows else { continue };
                if s.is_note() && letter.height > 0.0 && !vertical {
                    if let Some(note) = notes.iter_mut().find(|n| n.id == drawing) {
                        note.strokes.push(s);
                        continue;
                    }
                    let (column, off) = (column(&g, page.width, place), here.off);
                    let left = s.shape.as_deref() == Some("noteL");
                    let (edge, limit) = if left { (column.left, column.start) } else { (column.right, column.end) };
                    let frame = margin::Frame {
                        left, column: if self.flows() { 0 } else { tile }, edge: (edge - off.0).into(), limit: (limit - off.0).into(), top: letter.y.into(), unit: letter.height.into(),
                        page: (!self.flows()).then_some((g.text_top.into(), (g.text_top + g.text_height).into())),
                    };
                    let wrap = self.ink.draft.as_ref().filter(|d| d.0 == drawing).map(|d| d.1).or(self.ink.wraps.get(&drawing).copied());
                    notes.push(margin::Note { id: drawing, strokes: vec![s], frame, wrap });
                    continue;
                }
                let shape = Shape::read(s.shape.as_deref(), by_letter);
                let parts = if vertical {
                    let all = ink::whole(&lines).unwrap_or_default().upright(0.0);
                    shape.place(&s.points, &[all]).into_iter().map(laid).collect()
                } else {
                    shape.place(&s.points, &lines)
                };
                tied.extend(parts.into_iter().filter(|p| !p.is_empty()).map(|p| line(&s, wide, p)));
            }
            if !notes.is_empty() || self.ink.margins.contains_key(&here.section) {
                let by_words = self.section(here.section)?.wraps_by_words();
                let Drawing { margins, strokes, on, .. } = &mut self.ink;
                let known: HashSet<&str> = strokes.iter().map(|k| &*k.note).collect();
                let margin = margins.entry(here.section).or_default();
                margin.place(notes, *on, by_words, |id| known.contains(id));
                for note in margin.placed() {
                    if note.folded {
                        let color = note.strokes[0].color.clone();
                        tied.push(Trace { id: note.id.clone(), color, width: 2.0, marker: false, dots: margin::scribble(&note.room) });
                    }
                    tied.extend(note.strokes.iter().zip(&note.lines).map(|(s, dots)| { let t = line(s, page.width, dots.clone()); Trace { width: t.width * note.scale, ..t } }));
                }
            }
            out.push((here.off, tied));
        }
        out.push(((0.0, 0.0), loose));
        Ok(out)
    }

    /// The ink on the screen, as pictures and where they go, and what is picked of it.
    pub(super) fn inked(&mut self) -> Result<(Vec<(P, Rect)>, Option<Picked>)> {
        let (top, height) = if self.flows() { self.window() } else { (0.0, self.style.height) };
        let mut out = Vec::new();
        for ((x, y), traces) in self.sheets_of_ink()? {
            let seen = Rect { x: -x, y: top - y, width: self.style.width, height };
            out.extend(self.wet(traces, seen, usize::MAX).0.into_iter().map(|(p, r)| (p, moved(&r, (x, y)))));
        }
        if self.ink.picked.is_empty() {
            return Ok((out, None));
        }
        let all = self.traces()?;
        let picked: Vec<&Trace> = all.iter().filter(|t| self.ink.picked.contains(&t.id)).collect();
        let room = picked.iter().map(|t| t.room()).reduce(ink::union);
        let picked = room.map(|room| Picked {
            room,
            color: Some(picked[0].color.clone()).filter(|c| picked.iter().all(|t| t.color == *c)),
            marker: picked.iter().all(|t| t.marker),
            width: self.picked_note().map(|n| Width { left: n.frame.left, now: n.room.width, most: (n.frame.room() as f32).max(NARROWEST) }),
        });
        Ok((out, picked))
    }

    fn margin_notes(&self) -> impl Iterator<Item = &margin::Placed> {
        self.ink.margins.values().flat_map(|m| m.placed())
    }

    fn folded(&self, id: &str) -> Option<&margin::Placed> {
        self.margin_notes().find(|n| n.folded && n.id == id)
    }

    /// The note in the margin whose strokes are those picked.
    fn picked_note(&self) -> Option<&margin::Placed> {
        let picked = &self.ink.picked;
        self.margin_notes().find(|n| !n.folded && n.strokes.len() == picked.len() && n.strokes.iter().all(|s| picked.contains(&s.id)))
    }

    /// Makes that note as wide, and keeps it so once `done`.
    pub(super) fn widen_note(&mut self, px: f32, done: bool) -> Result<()> {
        let Some(note) = self.picked_note() else { return Ok(()) };
        let most = (note.frame.room() as f32).max(NARROWEST);
        let (id, width) = (note.id.clone(), f64::from(px.clamp(NARROWEST, most)) / note.frame.unit);
        self.ink.draft = (!done).then(|| (id.clone(), width));
        if !done {
            return self.show();
        }
        if let Some(note) = self.open.config().booknotes.iter_mut().find(|n| n.id == id) {
            note.touch();
            let meta = merge::Meta { wrap: Some(((width * 100.0).round() / 100.0, note.updated_at)), ..merge::Meta::of(note) };
            note.rest.insert(merge::META.into(), meta.write());
        }
        self.noted()
    }

    /// The ink that a tap here is on: a note that is folded, opened, or any other.
    pub(super) fn tap_ink(&mut self, x: f32, y: f32) -> Result<Option<Option<Unfolded<P>>>> {
        let at = Rect { x, y, width: 0.0, height: 0.0 };
        let hit = self.sheets_of_ink()?.into_iter().find_map(|((dx, dy), traces)| {
            traces.into_iter().find(|t| t.is_in(moved(&at, (-dx, -dy)), TAP.into())).map(|t| (t.id, (dx, dy)))
        });
        Ok(hit.map(|(id, off)| self.folded(&id).map(|n| (n.strokes.clone(), moved(&n.room, off), n.frame.left)).and_then(|(strokes, mark, left)| {
            let (image, size) = ink::preview(&strokes, None, f32::MAX, self.style.scale)?;
            Some(Unfolded { picture: (self.picture)(if self.style.vertical { image.upright() } else { image }), size, mark, left })
        })))
    }

    /// Opens a note that is folded, or takes up the pen.
    pub(super) fn tapped_ink(&mut self, x: f32, y: f32) -> Result<bool> {
        let Some(hit) = self.tap_ink(x, y)? else { return Ok(false) };
        self.say(Tell::Ink(hit.map(Box::new)));
        Ok(true)
    }

    /// That of all pages there are while fingers zoom them.
    pub(super) fn ink_beyond(&mut self) -> Result<Vec<(P, Rect)>> {
        self.read_ink();
        // ponytail: of a page zoomed far in it is less sharp until they are gone; all of it at that size takes too long.
        let by = (2.0 / self.zoom).min(1.0);
        let mut out = Vec::new();
        for (at, rect) in self.sheets()? {
            let all = Rect { x: 0.0, y: 0.0, width: rect.width * by, height: rect.height * by };
            let traces = self.traces_on(at, all);
            let ink = self.wet(traces, all, usize::MAX).0;
            out.extend(ink.into_iter().map(|(p, r)| (p, Rect { x: rect.x + r.x / by, y: rect.y + r.y / by, width: r.width / by, height: r.height / by })));
        }
        Ok(out)
    }

    /// The pictures of these strokes that are in `seen`, and how many of them had to be painted: no more than `most`.
    fn wet(&mut self, traces: Vec<Trace>, seen: Rect, most: usize) -> (Vec<(P, Rect)>, usize) {
        if traces.is_empty() {
            return (Vec::new(), 0);
        }
        let of @ (page, scale) = (self.style.width, self.style.scale);
        let mut sheet = match self.inks.iter().position(|s| s.of == of && s.traces == traces) {
            Some(i) => self.inks.remove(i),
            None => {
                let patches = ink::patches(&traces).into_iter().map(|(room, traces)| Patch { room, traces, parts: HashMap::new() }).collect();
                Sheet { traces, of, patches }
            }
        };
        let (size, mut painted, mut out) = (PART / scale, 0, Vec::new());
        for patch in &mut sheet.patches {
            // From a whole pixel on, so that parts meet without a seam.
            let (left, top) = ((patch.room.x * scale).floor() / scale, (patch.room.y * scale).floor() / scale);
            let (right, bottom) = (patch.room.x + patch.room.width, patch.room.y + patch.room.height);
            let some = |from: f32, to: f32, seen: f32, room: f32| ((seen.max(from) - from) / size).floor() as usize..((((seen + room).min(to) - from) / size).ceil().max(0.0) as usize);
            for row in some(top, bottom, seen.y, seen.height) {
                for column in some(left, right, seen.x, seen.width) {
                    if painted == most && !patch.parts.contains_key(&(column, row)) {
                        continue;
                    }
                    let part = patch.parts.entry((column, row)).or_insert_with(|| {
                        painted += 1;
                        let area = Rect { x: left + column as f32 * size, y: top + row as f32 * size, width: size, height: size };
                        ink::paint(&patch.traces, page.into(), area, scale).map(|(image, rect)| ((self.picture)(if self.style.vertical { image.upright() } else { image }), rect))
                    });
                    out.extend(part.clone());
                }
            }
        }
        self.inks.push(sheet);
        // Those of the pages around are kept.
        let old = self.inks.len().saturating_sub(8 + 2 * self.pictures.len());
        self.inks.drain(..old);
        (out, painted)
    }

    /// Paints some ink of the pages around that isn't yet. False when it all is.
    pub(super) fn ink_ahead(&mut self, around: &[At]) -> bool {
        if !self.flows() || !matches!(self.doc, Doc::Pdf { .. }) || self.ink.strokes.is_empty() {
            return false;
        }
        around.iter().any(|&at| {
            let rect = self.places(&[at])[0].0;
            // As much of a page zoomed far in as is about to show.
            let seen = Rect { x: 0.0, y: 0.0, width: self.style.width, height: self.style.height };
            self.wet(self.traces_on(at, rect), seen, 1).1 > 0
        })
    }

    /// The mark on text that this line touches: it goes with that.
    fn drawing_at(&mut self, dots: &[Dot]) -> Result<Option<String>> {
        const JOINS: f64 = 2.0;
        let touched: HashSet<String> = self.traces()?.into_iter().filter(|t| t.touches(dots, JOINS)).map(|t| t.id).collect();
        Ok(self.ink.strokes.iter().rfind(|k| touched.contains(&k.stroke.id) && !k.stroke.is_note()).map(|k| k.note.clone()))
    }

    /// A line was drawn, so many px broad.
    pub(super) fn draw(&mut self, dots: Vec<Dot>, marker: bool, color: String, broad: f64) -> Result<()> {
        self.ink.drawn += 1;
        self.read_ink();
        if dots.is_empty() {
            return self.show();
        }
        let board = self.board()?;
        let far = |v: f64, from: f32, size: f32| v.clamp(from.into(), (from + size).into());
        let dots: Vec<Dot> = dots.iter().map(|d| Dot { x: far(d.x, board.x, board.width), y: far(d.y, board.y, board.height), ..*d }).collect();
        let (wide, high) = (f64::from(board.width), f64::from(board.height));
        let parts = |dots: &[Dot], by: Rect| -> Vec<Dot> { dots.iter().map(|d| Dot { x: (d.x - f64::from(by.x)) / f64::from(by.width), y: (d.y - f64::from(by.y)) / f64::from(by.height), ..*d }).collect() };
        // As few as do, by how large all there is to draw on is.
        let few = ink::simplify(&parts(&dots, board));
        let dots: Vec<Dot> = few.iter().map(|d| Dot { x: f64::from(board.x) + d.x * wide, y: f64::from(board.y) + d.y * high, ..*d }).collect();
        let b = ink::bounds(&dots);
        let Some((at, ..)) = self.tile_at(b.x + b.width / 2.0, b.y + b.height / 2.0)? else { return self.show() };
        let section = at.0;
        let mut stroke = Stroke { id: new_id("s"), color, tool: marker.then(|| "marker".into()), t: Some(now()), ..Stroke::default() };
        let drawing;
        if matches!(self.doc, Doc::Pdf { .. }) {
            let Some((_, page)) = self.sheets()?.into_iter().find(|s| s.0 == at) else { return self.show() };
            (stroke.page, stroke.space) = (Some(section), Some("page".into()));
            (stroke.points, stroke.width) = (parts(&dots, page), broad / f64::from(page.width));
            // The same on every device, so that what two of them draw on a page is one drawing.
            drawing = format!("ink-p{section}");
        } else {
            let window = Rect { x: 0.0, y: 0.0, width: self.style.width, height: self.style.height };
            let small = ink::bounds(&few);
            let gap = |r: &Rect| (small.x - r.x - r.width).max(r.x - small.x - small.width).max(small.y - r.y - r.height).max(r.y - small.y - small.height).max(0.0);
            let burst = self.ink.last.take().filter(|l| l.section == section && l.at.elapsed() < BURST && gap(&l.room) < BURST_GAP);
            let mut notes = self.ink.margins.remove(&section).unwrap_or_default();
            let pinned = match self.sections_here()?.into_iter().find(|h| h.section == section) {
                Some(here) => {
                    let (flows, g, vertical) = (self.flows(), Geometry::new(&self.style), self.style.vertical);
                    let of = self.section(section)?;
                    let order = of.reading_order();
                    let mut finder = Finder { section: of, here, flows, order, g, width: window.width, notes: &mut notes, vertical };
                    let pinned = finder.tie(&dots, (window.width / 2.0, window.height / 2.0), burst.as_ref().and_then(|l| l.span));
                    pinned.and_then(|p| Some(match p.to {
                        To::Text(span) => (finder.section.cfi(span.0, span.1)?, Some(span), None, Pinned { to: To::Text(span), ..p }),
                        To::Note { ref anchor, ref drawing, scale } => (anchor.clone(), None, Some((drawing.clone(), scale)), p),
                    }))
                }
                None => None,
            };
            self.ink.margins.insert(section, notes);
            (stroke.points, stroke.width) = if self.style.vertical {
                // Of the page as it stands: from its left, and down.
                (few.iter().map(|d| Dot { x: 1.0 - d.y, y: d.x, ..*d }).collect(), broad / f64::from(window.height))
            } else {
                (few, broad / f64::from(window.width))
            };
            let (mut span, mut joins) = (None, None);
            if let Some((anchor, at, joined, p)) = pinned {
                (stroke.anchor, stroke.shape, stroke.edge, stroke.points) = (Some(anchor), p.shape, p.edge, p.dots);
                (span, joins) = (at, joined);
            }
            stroke.width /= joins.as_ref().map_or(1.0, |j| j.1);
            drawing = match joins {
                Some((drawing, _)) => drawing,
                None if stroke.is_note() => new_id("ink-"),
                None => match burst {
                    Some(last) => last.drawing,
                    None => self.drawing_at(&dots)?.unwrap_or_else(|| new_id("ink-")),
                },
            };
            // A note in the margin is gone on with by where it is, not by when.
            self.ink.last = (!stroke.is_note()).then(|| Last { span, section, at: Instant::now(), room: small, drawing: drawing.clone() });
        }
        stroke.points = ink::round(stroke.points);
        self.act(vec![Change { at: self.ink.strokes.len(), was: None, is: Some(Kept { note: drawing, section, stroke }) }])
    }

    /// Does something to the strokes that can be undone.
    fn act(&mut self, changes: Vec<Change>) -> Result<()> {
        if changes.is_empty() {
            return self.show();
        }
        self.apply(&changes, true);
        self.keep_ink(&changes, true)?;
        self.ink.undo.push(changes);
        self.ink.redo.clear();
        self.noted()
    }

    fn apply(&mut self, changes: &[Change], forward: bool) {
        let strokes = &mut self.ink.strokes;
        // What goes, goes from the end, and what comes, comes from the start: so every place is right.
        for c in changes.iter().rev() {
            let gone = if forward { &c.was } else { &c.is };
            if let Some(i) = gone.as_ref().and_then(|g| strokes.iter().position(|k| k.stroke.id == g.stroke.id)) {
                strokes.remove(i);
            }
        }
        for c in changes {
            if let Some(new) = if forward { &c.is } else { &c.was } {
                strokes.insert(c.at.min(strokes.len()), new.clone());
            }
        }
    }

    /// Undoes what was done last to the pages that show, or does it again.
    pub(super) fn redo_ink(&mut self, again: bool) -> Result<()> {
        let Some(i) = self.next_change(again)? else { return Ok(()) };
        let changes = if again { &mut self.ink.redo } else { &mut self.ink.undo }.remove(i);
        self.apply(&changes, again);
        self.keep_ink(&changes, again)?;
        if again { self.ink.undo.push(changes) } else { self.ink.redo.push(changes) }
        self.noted()
    }

    /// What Undo would take back, or Redo do again, on the pages that show.
    pub(super) fn next_change(&mut self, again: bool) -> Result<Option<usize>> {
        if self.reflow.is_some() { return Ok(None) }
        let screen = self.screen(self.at)?;
        let shows = |c: &Change| c.was.iter().chain(&c.is).any(|k| screen.iter().any(|at| at.0 == k.section));
        Ok(if again { &self.ink.redo } else { &self.ink.undo }.iter().rposition(|changes| changes.iter().any(shows)))
    }

    fn take_out(&mut self, ids: &HashSet<String>) -> Result<()> {
        let strokes = self.ink.strokes.iter().enumerate().filter(|(_, k)| ids.contains(&k.stroke.id));
        let changes = strokes.map(|(at, k)| Change { at, was: Some(k.clone()), is: None }).collect();
        self.act(changes)
    }

    pub(super) fn erase(&mut self, way: &[Dot], radius: f64) -> Result<()> {
        let hit: HashSet<String> = self.traces()?.iter().filter(|t| t.touches(way, radius) && self.folded(&t.id).is_none()).map(|t| t.id.clone()).collect();
        if hit.is_empty() { Ok(()) } else { self.take_out(&hit) }
    }

    pub(super) fn pick_ink(&mut self, room: Option<Rect>) -> Result<()> {
        self.ink.draft = None;
        self.ink.picked = match room {
            None => Vec::new(),
            // A tap: on a note in the margin it is all of that.
            Some(room) if room.width.max(room.height) < TAP => {
                let all = self.traces()?;
                let hit = all.iter().rfind(|t| t.is_in(room, TAP.into())).map(|t| t.id.clone());
                if hit.as_ref().is_some_and(|id| self.folded(id).is_some()) {
                    self.tapped_ink(room.x, room.y)?;
                    return self.show();
                }
                let note = hit.as_ref().and_then(|id| self.margin_notes().find(|n| n.strokes.iter().any(|s| s.id == *id)));
                note.map_or(hit.into_iter().collect(), |n| n.strokes.iter().map(|s| s.id.clone()).collect())
            }
            Some(room) => self.traces()?.iter().filter(|t| t.is_in(room, 0.0) && self.folded(&t.id).is_none()).map(|t| t.id.clone()).collect(),
        };
        self.show()
    }

    pub(super) fn remove_picked(&mut self) -> Result<()> {
        let ids = std::mem::take(&mut self.ink.picked).into_iter().collect();
        self.take_out(&ids)
    }

    pub(super) fn color_picked(&mut self, color: &str) -> Result<()> {
        let changes = self.ink.strokes.iter().enumerate().filter(|(_, k)| self.ink.picked.contains(&k.stroke.id) && k.stroke.color != color).map(|(at, k)| {
            let mut new = k.clone();
            new.stroke.color = color.to_owned();
            Change { at, was: Some(k.clone()), is: Some(new) }
        }).collect();
        self.act(changes)
    }

    /// The pen is taken up, or put down: then the notes beside the text are laid out anew.
    pub(super) fn take_pen(&mut self, on: bool) {
        (self.ink.on, self.ink.last, self.ink.draft) = (on, None, None);
        self.ink.picked.clear();
    }

    /// Writes what changed into the notes, as changes: what another device drew meanwhile stays.
    fn keep_ink(&mut self, changes: &[Change], forward: bool) -> Result<()> {
        let (section_cfi, at) = (|this: &Self, section: usize| match &this.doc {
            Doc::Epub(book) => format!("epubcfi({})", book.spine[section].cfi),
            Doc::Pdf { .. } => page_cfi(section),
        }, now());
        let is_pdf = matches!(self.doc, Doc::Pdf { .. });
        let ratios: Vec<(usize, f64)> = if is_pdf { self.sheets()?.iter().map(|(at, r)| (at.0, (f64::from(r.height / r.width) * 1e4).round() / 1e4)).collect() } else { Vec::new() };
        let mut unread: Vec<(String, String)> = Vec::new();
        let mut config = self.open.config();
        let mut drawings: Vec<&str> = changes.iter().flat_map(|c| c.was.iter().chain(&c.is)).map(|k| &*k.note).collect();
        drawings.sort_unstable();
        drawings.dedup();
        for id in drawings {
            let known = config.booknotes.iter().position(|n| n.id == id);
            let new = || Note { id: id.into(), created_at: at, updated_at: at, ..Note::new(merge::INK, String::new(), String::new()) };
            let mut note = known.map_or_else(new, |i| config.booknotes.remove(i));
            let mut meta = merge::Meta::of(&note);
            let mut ink = note.rest.remove(merge::INK).and_then(|i| if let serde_json::Value::Array(all) = i { Some(all) } else { None }).unwrap_or_default();
            if let Some(gone) = note.deleted_at.filter(|_| !ink.is_empty()) {
                // Deleted from a list, it still has them.
                (meta.cleared, ink) = (gone, Vec::new());
            }
            let time = |s: Option<&serde_json::Value>| s.and_then(|s| s["t"].as_u64()).unwrap_or(0);
            for change in changes.iter().filter(|c| c.was.iter().chain(&c.is).any(|k| k.note == id)) {
                let (gone, new) = if forward { (&change.was, &change.is) } else { (&change.is, &change.was) };
                let Some(stroke) = new.as_ref().or(gone.as_ref()).map(|k| &k.stroke) else { continue };
                let there = ink.iter().position(|s| s["id"] == *stroke.id);
                let before = time(there.map(|i| &ink[i]));
                if new.is_none() {
                    there.map(|i| ink.remove(i));
                    meta.erased.insert(stroke.id.clone(), at.max(before + 1));
                    continue;
                }
                // Later than what it was, by a clock that may be ahead of this one.
                let last = before.max(meta.erased.remove(&stroke.id).unwrap_or(0)).max(meta.cleared);
                let stroke = Stroke { t: Some(at.max(last + 1)), ..stroke.clone() };
                let value = serde_json::json!(stroke);
                match there {
                    Some(i) => ink[i] = value,
                    None => ink.push(value),
                }
                if let Some(k) = self.ink.strokes.iter_mut().find(|k| k.stroke.id == stroke.id) {
                    k.stroke = stroke;
                }
            }
            let first = ink.first().and_then(|s| {
                let anchor = s["anchor"].as_str().filter(|_| !is_pdf);
                let section = s["page"].as_u64().map(|p| p as usize).or_else(|| self.doc.section_of(anchor.unwrap_or(&note.cfi)));
                let section = section.or_else(|| self.ink.strokes.iter().find(|k| s["id"] == *k.stroke.id).map(|k| k.section))?;
                Some((section, anchor.map_or_else(|| section_cfi(self, section), str::to_owned)))
            });
            if known.is_some() {
                note.touch();
            }
            match first {
                Some((section, cfi)) => {
                    note.deleted_at = None;
                    if is_pdf {
                        note.page = Some(section as f64 + 1.0);
                        meta.ratio = ratios.iter().find(|r| r.0 == section).map(|r| r.1).or(meta.ratio);
                    }
                    if note.cfi != cfi || note.text.as_deref().is_none_or(str::is_empty) {
                        note.text = Some(String::new());
                        unread.extend((!is_pdf && cfi.contains('!')).then(|| (note.id.clone(), cfi.clone())));
                    }
                    note.cfi = cfi;
                }
                None => note.deleted_at = Some(note.updated_at),
            }
            note.rest.insert(merge::INK.into(), ink.into());
            note.rest.insert(merge::META.into(), meta.write());
            // Where it was in the list; a new one is last.
            let i = known.unwrap_or(config.booknotes.len());
            config.booknotes.insert(i, note);
        }
        drop(config);
        for (id, cfi) in unread {
            let Some(i) = self.doc.section_of(&cfi) else { continue };
            let section = self.section(i)?;
            let text = section.find(&cfi).map(|(a, b)| section.text_of(a, b)).unwrap_or_default();
            let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect();
            if let Some(note) = self.open.config().booknotes.iter_mut().find(|n| n.id == id && n.cfi == cfi) {
                note.text = Some(text);
            }
        }
        Ok(())
    }
}
