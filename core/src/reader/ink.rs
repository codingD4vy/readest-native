//! Drawing on the open book: strokes are tied to what they mark, put where that is now, and kept
//! in the book's notes, one note for each time the reader took up the pen.

use super::*;
use crate::ink::{self, Dot, Shape, Stroke, Trace};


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
}

/// Where what a stroke is tied to is in its chapter: its lines, and whether it is a letter.
type Tied = Option<(Vec<Rect>, bool)>;

#[derive(Default)]
pub(super) struct Drawing {
    strokes: Vec<Kept>,
    read: bool,
    undo: Vec<Vec<Change>>,
    redo: Vec<Vec<Change>>,
    /// The note that is being drawn.
    note: String,
    last: Option<(Span, usize, Instant, Rect)>,
    tied: HashMap<String, Tied>,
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

    /// Ties a line on the page to what it marks.
    fn tie(&mut self, dots: &[Dot], center: (f32, f32), before: Option<Span>) -> Option<(Span, Shape, Vec<Dot>)> {
        let b = ink::bounds(dots);
        let near = self.toward((b.x + b.width / 2.0, b.y + b.height / 2.0), center);
        if let Some(line) = near.and_then(|s| self.room(s)).map(|r| r.height) {
            let few = |dots: &[Dot]| -> Vec<Dot> { dots.iter().step_by((dots.len() / 24).max(1)).copied().collect() };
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
            let shape = if flat { Shape::Flow } else { Shape::Box };
            let tied = covered.and_then(|s| Some((s, shape, shape.tie(&path, &self.lines(s))?)));
            if tied.is_some() {
                return tied;
            }
        }
        // Beside the text: a bar along its lines, or a note.
        let nearest = self.toward((dots[0].x as f32, dots[0].y as f32), center)?;
        let room = self.room(nearest)?;
        if ink::is_bar(&b, room.height) {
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
        Some((at, shape, shape.tie(dots, &self.lines(at))?))
    }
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
        for note in self.open.config().booknotes.iter().filter(|n| n.kind == "ink" && n.is_shown()) {
            let ink = note.rest.get("ink").and_then(|i| i.as_array()).into_iter().flatten();
            for stroke in ink.filter_map(|s| <Stroke as serde::Deserialize>::deserialize(s).ok()) {
                let of = |cfi: &str| cfi::section(cfi);
                let section = if is_pdf { stroke.page.or(of(&note.cfi)) } else { of(stroke.anchor.as_deref().unwrap_or(&note.cfi)) };
                strokes.extend(section.map(|section| Kept { note: note.id.clone(), section, stroke }));
            }
        }
        // In whichever order the notes are.
        let sorted = |all: &[Kept]| { let mut all = all.to_vec(); all.sort_by(|a, b| a.stroke.id.cmp(&b.stroke.id)); all };
        if sorted(&strokes) != sorted(&self.ink.strokes) {
            // Another device's: what was done here can't be told apart from it any more.
            (self.ink.strokes, self.ink.undo, self.ink.redo) = (strokes, Vec::new(), Vec::new());
            self.ink.picked.clear();
        }
    }

    /// The notes changed, or the pages were made anew.
    pub(super) fn forget_ink(&mut self) {
        self.ink.read = false;
    }

    pub(super) fn untie_ink(&mut self) {
        self.ink.tied.clear();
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
            let (across, down) = if self.flows() { (0.0, self.section(i)?.strip().1 * tile as f32) } else { (Geometry::new(&self.style).tile * tile as f32, 0.0) };
            out.push(Here { section: i, off: (place.x - across, place.y - down), tiles: vec![(tile, place)] });
        }
        Ok(out)
    }

    /// The pages of a PDF on the screen, and where each has its ink: on itself, or, of two side by
    /// side, over both, as in Readest.
    fn sheets(&mut self) -> Result<Vec<(usize, Rect)>> {
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        let both = places.iter().map(|p| p.0).reduce(ink::union);
        let flows = self.flows();
        Ok(screen.iter().zip(places).map(|(at, (place, _))| (at.0, both.filter(|_| !flows).unwrap_or(place))).collect())
    }

    /// Where every stroke on the screen is now.
    fn traces(&mut self) -> Result<Vec<Trace>> {
        let all = self.sheets_of_ink()?;
        Ok(all.into_iter().flat_map(|((x, y), mut traces)| {
            traces.iter_mut().flat_map(|t| &mut t.dots).for_each(|d| (d.x, d.y) = (d.x + f64::from(x), d.y + f64::from(y)));
            traces
        }).collect())
    }

    /// The strokes on a page of a PDF that is so large.
    fn traces_on(&self, page: usize, rect: Rect) -> Vec<Trace> {
        let size = Rect { x: 0.0, y: 0.0, ..rect };
        self.ink.strokes.iter().filter(|k| k.section == page).map(|k| line(&k.stroke, rect.width, on(size, &k.stroke.points))).collect()
    }

    /// The strokes on the screen by what they move with: where that is, and they from there.
    fn sheets_of_ink(&mut self) -> Result<Vec<((f32, f32), Vec<Trace>)>> {
        self.read_ink();
        if self.ink.strokes.is_empty() {
            return Ok(Vec::new());
        }
        if matches!(self.doc, Doc::Pdf { .. }) {
            let sheets = self.sheets()?;
            return Ok(sheets.into_iter().map(|(page, rect)| ((rect.x, rect.y), self.traces_on(page, rect))).collect());
        }
        let page = Rect { x: 0.0, y: 0.0, width: self.style.width, height: self.style.height };
        let (mut out, mut loose) = (Vec::new(), Vec::new());
        for here in self.sections_here()? {
            let mut tied = Vec::new();
            let strokes: Vec<Stroke> = self.ink.strokes.iter().filter(|k| k.section == here.section).map(|k| k.stroke.clone()).collect();
            for s in strokes {
                let Some(anchor) = &s.anchor else {
                    // Tied to nothing, it stays where it was drawn; a strip has no such place.
                    if !self.flows() {
                        loose.push(line(&s, page.width, on(page, &s.points)));
                    }
                    continue;
                };
                if !self.ink.tied.contains_key(anchor) {
                    let section = self.section(here.section)?;
                    let to = section.find(anchor).map(|(a, b)| (ink::lines(&section.boxes(a, b)), section.is_letter((a, b)))).filter(|t| !t.0.is_empty());
                    self.ink.tied.insert(anchor.clone(), to);
                }
                let Some((lines, by_letter)) = self.ink.tied[anchor].clone() else { continue };
                let Some(room) = ink::whole(&lines) else { continue };
                let tile = self.section(here.section)?.tile_of((room.x + room.width / 2.0, room.y + room.height / 2.0));
                if !self.flows() && !here.tiles.iter().any(|t| t.0 == tile) {
                    continue;
                }
                let parts = Shape::read(s.shape.as_deref(), by_letter).place(&s.points, &lines);
                tied.extend(parts.into_iter().filter(|p| !p.is_empty()).map(|p| line(&s, page.width, p)));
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
        });
        Ok((out, picked))
    }

    /// That of all pages there are while fingers zoom them.
    pub(super) fn ink_beyond(&mut self) -> Result<Vec<(P, Rect)>> {
        self.read_ink();
        // ponytail: of a page zoomed far in it is less sharp until they are gone; all of it at that size takes too long.
        let by = (2.0 / self.zoom).min(1.0);
        let mut out = Vec::new();
        for (page, rect) in self.sheets()? {
            let all = Rect { x: 0.0, y: 0.0, width: rect.width * by, height: rect.height * by };
            let traces = self.traces_on(page, all);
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
                        ink::paint(&patch.traces, page.into(), area, scale).map(|(image, rect)| ((self.picture)(image), rect))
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
            self.wet(self.traces_on(at.0, rect), seen, 1).1 > 0
        })
    }

    pub(super) fn draw(&mut self, dots: Vec<Dot>, marker: bool, color: String, width: f64) -> Result<()> {
        self.ink.drawn += 1;
        self.read_ink();
        if dots.is_empty() {
            return self.show();
        }
        let b = ink::bounds(&dots);
        let middle = (b.x + b.width / 2.0, b.y + b.height / 2.0);
        let is_pdf = matches!(self.doc, Doc::Pdf { .. });
        let (section, page) = if is_pdf {
            let far = |r: &Rect| (r.x - middle.0).max(middle.0 - r.x - r.width).max(0.0) + (r.y - middle.1).max(middle.1 - r.y - r.height).max(0.0);
            let Some(nearest) = self.sheets()?.into_iter().min_by(|a, b| far(&a.1).total_cmp(&far(&b.1))) else { return self.show() };
            nearest
        } else {
            let Some(((i, _), ..)) = self.tile_at(middle.0, middle.1)? else { return self.show() };
            (i, Rect { x: 0.0, y: 0.0, width: self.style.width, height: self.style.height })
        };
        let (left, top, wide, high) = (f64::from(page.x), f64::from(page.y), f64::from(page.width), f64::from(page.height));
        let on_page: Vec<Dot> = dots.iter().map(|d| Dot { x: ((d.x - left) / wide).clamp(0.0, 1.0), y: ((d.y - top) / high).clamp(0.0, 1.0), ..*d }).collect();
        let on_page = ink::simplify(&on_page);
        let (mut anchor, mut shape, mut points) = (None, None, on_page.clone());
        if !is_pdf && let Some(here) = self.sections_here()?.into_iter().find(|h| h.section == section) {
            let small = ink::bounds(&on_page);
            let gap = |r: &Rect| (small.x - r.x - r.width).max(r.x - small.x - small.width).max(small.y - r.y - r.height).max(r.y - small.y - small.height).max(0.0);
            let before = self.ink.last.as_ref().filter(|l| l.1 == section && l.2.elapsed() < BURST && gap(&l.3) < BURST_GAP).map(|l| l.0);
            let flows = self.flows();
            let of = self.section(section)?;
            let order = of.reading_order();
            let on_screen: Vec<Dot> = on_page.iter().map(|d| Dot { x: d.x * wide, y: d.y * high, ..*d }).collect();
            let mut finder = Finder { section: of, here, flows, order };
            let tied = finder.tie(&on_screen, (page.width / 2.0, page.height / 2.0), before);
            if let Some((span, how, tied)) = tied && let Some(cfi) = finder.section.cfi(span.0, span.1) {
                (anchor, shape, points) = (Some(cfi), how.name(), tied);
                self.ink.last = Some((span, section, Instant::now(), small));
            }
        }
        if self.ink.note.is_empty() {
            self.ink.note = new_id("ink-");
        }
        let stroke = Stroke {
            id: new_id("s"), color, width: ink::width_on(wide, width, marker), tool: marker.then(|| "marker".into()), anchor, shape,
            page: is_pdf.then_some(section), points: ink::round(points), rest: Default::default(),
        };
        let is = Some(Kept { note: self.ink.note.clone(), section, stroke });
        self.act(vec![Change { at: self.ink.strokes.len(), was: None, is }])
    }

    /// Does something to the strokes that can be undone.
    fn act(&mut self, changes: Vec<Change>) -> Result<()> {
        if changes.is_empty() {
            return self.show();
        }
        self.apply(&changes, true);
        self.ink.undo.push(changes);
        self.ink.redo.clear();
        self.keep_ink()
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
        let screen = self.screen(self.at)?;
        let from = if again { &mut self.ink.redo } else { &mut self.ink.undo };
        let shows = |c: &Change| c.was.iter().chain(&c.is).any(|k| screen.iter().any(|at| at.0 == k.section));
        let Some(i) = from.iter().rposition(|changes| changes.iter().any(shows)) else { return Ok(()) };
        let changes = from.remove(i);
        self.apply(&changes, again);
        if again { self.ink.undo.push(changes) } else { self.ink.redo.push(changes) }
        self.keep_ink()
    }

    fn take_out(&mut self, ids: &HashSet<String>) -> Result<()> {
        let strokes = self.ink.strokes.iter().enumerate().filter(|(_, k)| ids.contains(&k.stroke.id));
        let changes = strokes.map(|(at, k)| Change { at, was: Some(k.clone()), is: None }).collect();
        self.act(changes)
    }

    pub(super) fn erase(&mut self, way: &[Dot], radius: f64) -> Result<()> {
        let hit: HashSet<String> = self.traces()?.iter().filter(|t| t.touches(way, radius)).map(|t| t.id.clone()).collect();
        if hit.is_empty() { Ok(()) } else { self.take_out(&hit) }
    }

    pub(super) fn pick_ink(&mut self, room: Option<Rect>) -> Result<()> {
        let traces = self.traces()?;
        self.ink.picked = room.map_or(Vec::new(), |room| {
            let reach = if room.width.max(room.height) < TAP { f64::from(TAP) } else { 0.0 };
            traces.iter().filter(|t| t.is_in(room, reach)).map(|t| t.id.clone()).collect()
        });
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

    /// What is drawn from here on is a note of its own.
    pub(super) fn new_drawing(&mut self) {
        self.ink.note.clear();
        self.ink.last = None;
    }

    /// Writes the strokes into the notes they are of.
    fn keep_ink(&mut self) -> Result<()> {
        let mut notes: Vec<(String, Vec<Kept>)> = Vec::new();
        for k in &self.ink.strokes {
            match notes.iter_mut().find(|n| n.0 == k.note) {
                Some(n) => n.1.push(k.clone()),
                None => notes.push((k.note.clone(), vec![k.clone()])),
            }
        }
        let is_pdf = matches!(self.doc, Doc::Pdf { .. });
        let mut words = HashMap::new();
        for (id, strokes) in &notes {
            let first = &strokes[0];
            let cfi = match (&first.stroke.anchor, &self.doc) {
                (Some(anchor), _) => anchor.clone(),
                (None, Doc::Epub(book)) => format!("epubcfi({})", book.spine[first.section].cfi),
                (None, Doc::Pdf { .. }) => page_cfi(first.section),
            };
            let known = self.open.config().booknotes.iter().any(|n| n.id == *id && n.cfi == cfi && n.text.is_some());
            if !known && first.stroke.anchor.is_some() && !is_pdf {
                let section = self.section(first.section)?;
                let text = section.find(&cfi).map(|(a, b)| section.text_of(a, b)).unwrap_or_default();
                words.insert(id.clone(), text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(200).collect::<String>());
            }
            let mut config = self.open.config();
            let ink: Vec<Stroke> = strokes.iter().map(|k| k.stroke.clone()).collect();
            let old = config.booknotes.iter().position(|n| n.id == *id);
            let as_it_was = |n: &Note| n.is_shown() && n.rest.get("ink").and_then(|i| <Vec<Stroke> as serde::Deserialize>::deserialize(i).ok()).as_ref() == Some(&ink);
            if old.is_some_and(|i| as_it_was(&config.booknotes[i])) {
                continue;
            }
            let mut note = old.map_or_else(|| Note { id: id.clone(), ..Note::new("ink", String::new(), String::new()) }, |i| config.booknotes.remove(i));
            note.touch();
            note.deleted_at = None;
            note.page = is_pdf.then_some(first.section as f64 + 1.0);
            note.cfi = cfi;
            note.text = words.remove(id).or(note.text);
            note.rest.insert("ink".into(), serde_json::json!(ink));
            config.booknotes.push(note);
        }
        for note in self.open.config().booknotes.iter_mut().filter(|n| n.kind == "ink" && n.is_shown()) {
            if !notes.iter().any(|n| n.0 == note.id) {
                note.rest.insert("ink".into(), Vec::<()>::new().into());
                note.delete();
            }
        }
        self.noted()
    }
}
