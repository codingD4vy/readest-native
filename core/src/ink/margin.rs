//! Notes written beside the text (Readest's inkNotes.ts and inkWords.ts). One shows as it was written
//! while the margin has the room. When it hasn't, its words, which are found by where the strokes
//! are and in which order they were drawn, are wrapped as typed ones are, or it folds to a mark.

use super::{Dot, Stroke};
use crate::section::Rect;
use std::collections::HashMap;

/// A box by its edges.
#[derive(Clone, Copy, Debug)]
struct Edges {
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
}

impl Edges {
    fn of<'d>(dots: impl IntoIterator<Item = &'d Dot>) -> Self {
        let none = Self { left: f64::MAX, top: f64::MAX, right: f64::MIN, bottom: f64::MIN };
        dots.into_iter().fold(none, |b, d| Self { left: b.left.min(d.x), top: b.top.min(d.y), right: b.right.max(d.x), bottom: b.bottom.max(d.y) })
    }

    fn width(&self) -> f64 {
        self.right - self.left
    }

    fn height(&self) -> f64 {
        self.bottom - self.top
    }

    fn rect(&self) -> Rect {
        Rect { x: self.left as f32, y: self.top as f32, width: self.width() as f32, height: self.height() as f32 }
    }
}

fn median(values: impl IntoIterator<Item = f64>) -> Option<f64> {
    let mut all: Vec<f64> = values.into_iter().collect();
    all.sort_by(f64::total_cmp);
    all.get(all.len() / 2).copied()
}

fn mean(values: impl Iterator<Item = f64>) -> f64 {
    let (sum, n) = values.fold((0.0, 0.0), |(sum, n), v| (sum + v, n + 1.0));
    sum / f64::max(n, 1.0)
}

#[derive(Clone, Debug, PartialEq)]
struct Word {
    strokes: Vec<usize>,
    left: f64,
    right: f64,
}

#[derive(Default)]
struct Row {
    strokes: Vec<usize>,
    tops: Vec<f64>,
    bases: Vec<f64>,
}

impl Row {
    fn top(&self) -> f64 {
        median(self.tops.iter().copied()).unwrap_or(0.0)
    }

    fn base(&self) -> f64 {
        median(self.bases.iter().copied()).unwrap_or(0.0)
    }
}

/// The lines with their words, in reading order, and where the letters of each stand; and how high a letter is.
fn words(strokes: &[Vec<Dot>]) -> (Vec<(Vec<Word>, f64)>, f64) {
    let boxes: Vec<Edges> = strokes.iter().map(Edges::of).collect();
    let letter = median(boxes.iter().map(Edges::height).filter(|h| *h > 2.0)).filter(|h| *h != 0.0).unwrap_or(10.0);
    // Dots, crossbars and lines under words go to a line once letters have made it.
    let is_small = |b: &Edges| b.height() < letter * 0.45;

    let mut rows: Vec<Row> = Vec::new();
    let mut row_of: Vec<Option<usize>> = vec![None; boxes.len()];
    let (mut now, mut last): (Option<usize>, Option<Edges>) = (None, None);
    for (i, b) in boxes.iter().enumerate().filter(|(_, b)| !is_small(b)) {
        // The order settles what the place alone can't: letters stay on the line that is being
        // written until the pen goes back to where lines start, down, or far away.
        let back = last.is_some_and(|l| b.left < l.left - letter * 1.5);
        let down = now.is_some_and(|n| b.bottom > rows[n].base() + letter * 0.9);
        let away = last.is_none_or(|l| b.left > l.right + letter * 6.0);
        if now.is_none_or(|n| back || away || b.top > rows[n].base()) {
            let (mut best, mut most) = (None, 0.4);
            for (k, row) in rows.iter().enumerate() {
                if back && down && now == Some(k) {
                    continue;
                }
                let (top, base) = (row.top(), row.base());
                let share = (b.bottom.min(base) - b.top.max(top)) / b.height().min(base - top);
                if share > most {
                    (most, best) = (share, Some(k));
                }
            }
            now = best.or_else(|| {
                rows.push(Row::default());
                Some(rows.len() - 1)
            });
        }
        let Some(row) = now else { continue };
        rows[row].strokes.push(i);
        rows[row].tops.push(b.top);
        rows[row].bases.push(b.bottom);
        (row_of[i], last) = (now, Some(*b));
    }
    let mut written: Option<usize> = None;
    for (i, b) in boxes.iter().enumerate() {
        written = row_of[i].or(written);
        if row_of[i].is_some() {
            continue;
        }
        let y = (b.top + b.bottom) / 2.0;
        let reach = letter * 0.8;
        let off = |row: &Row| (row.top() - reach - y).max(y - row.base() - reach).max(0.0);
        let best = written.filter(|w| off(&rows[*w]) == 0.0).or_else(|| (0..rows.len()).min_by(|a, b| off(&rows[*a]).total_cmp(&off(&rows[*b]))));
        let row = best.filter(|k| off(&rows[*k]) <= letter).unwrap_or_else(|| {
            rows.push(Row { strokes: Vec::new(), tops: vec![b.top], bases: vec![b.bottom] });
            rows.len() - 1
        });
        rows[row].strokes.push(i);
    }

    // From left to right, each with how far it is from all before it.
    let spaced: Vec<Vec<(usize, f64)>> = rows.iter().map(|row| {
        let mut all = row.strokes.clone();
        all.sort_by(|a, b| boxes[*a].left.total_cmp(&boxes[*b].left));
        let mut right = f64::NEG_INFINITY;
        all.into_iter().map(|i| {
            let gap = boxes[i].left - right;
            right = right.max(boxes[i].right);
            (i, gap)
        }).collect()
    }).collect();
    // Gaps are of two sizes, in words and between them: they part where those do.
    let gaps: Vec<f64> = spaced.iter().flat_map(|row| row.iter().skip(1)).map(|g| g.1.max(0.0)).collect();
    let mut split = letter * 0.6;
    if gaps.iter().any(|g| *g > split) {
        for _ in 0..8 {
            let inside = mean(gaps.iter().copied().filter(|g| *g <= split));
            let between = mean(gaps.iter().copied().filter(|g| *g > split));
            split = ((inside + between) / 2.0).max(letter * 0.4).min(letter * 1.2);
        }
    }
    let mut lines: Vec<(Vec<Word>, f64)> = rows.iter().zip(spaced).map(|(row, spaced)| {
        let mut words: Vec<Word> = Vec::new();
        for (i, gap) in spaced {
            let b = boxes[i];
            match words.last_mut().filter(|_| gap < split) {
                Some(word) => {
                    word.strokes.push(i);
                    word.right = word.right.max(b.right);
                }
                None => words.push(Word { strokes: vec![i], left: b.left, right: b.right }),
            }
        }
        (words, row.base())
    }).collect();
    lines.sort_by(|a, b| a.1.total_cmp(&b.1));
    (lines, letter)
}

/// Where a note's strokes go: each is moved, and then all are scaled.
struct Wrapped {
    moves: Vec<(f64, f64)>,
    scale: f64,
    /// Where it begins once moved, and how wide it is once scaled too.
    left: f64,
    top: f64,
    width: f64,
}

/// Lays a note out in a width. As written while it fits, unless `always`: the reader set it. A
/// sketch shrinks, and so does writing whose words can't be told; words move.
fn wrap(strokes: &[Vec<Dot>], width: f64, always: bool, by_words: bool) -> Wrapped {
    let all = Edges::of(strokes.iter().flatten());
    let placed = |moves: Vec<(f64, f64)>, fits: f64| {
        let moved: Vec<Dot> = strokes.iter().zip(&moves).flat_map(|(dots, m)| dots.iter().map(|d| Dot::new(d.x + m.0, d.y + m.1))).collect();
        let b = Edges::of(&moved);
        let scale = f64::min(1.0, width / fits);
        Wrapped { moves, scale, left: b.left, top: b.top, width: b.width() * scale }
    };
    let natural = all.width();
    let mut moves = vec![(0.0, 0.0); strokes.len()];
    if natural <= width && !always {
        return placed(moves, width);
    }
    let (lines, letter) = words(strokes);
    // Each with how far it is from the one before it on its line.
    let all_words: Vec<(&Word, f64, Option<f64>)> = lines.iter().flat_map(|(words, base)| {
        words.iter().enumerate().map(move |(i, w)| (w, *base, i.checked_sub(1).map(|b| w.left - words[b].right)))
    }).collect();
    let is_sketch = all_words.len() < 3 || strokes.iter().any(|s| Edges::of(s).height() > letter * 5.0);
    if !by_words || is_sketch {
        return placed(moves, width.max(natural));
    }
    let some = |v: Option<f64>, or: f64| v.filter(|v| *v != 0.0).unwrap_or(or);
    let gap = some(median(all_words.iter().filter_map(|w| w.2)), letter);
    let pitch = some(median(lines.windows(2).map(|l| l[1].1 - l[0].1)), letter * 2.4);
    let room = all_words.iter().map(|w| w.0.right - w.0.left).fold(width, f64::max);
    let (mut x, mut row) = (0.0, 0.0);
    for (word, base, before) in all_words {
        let space = if x != 0.0 { before.unwrap_or(gap) } else { 0.0 };
        if x != 0.0 && x + space + word.right - word.left > room {
            (x, row) = (0.0, row + 1.0);
        } else {
            x += space;
        }
        for i in &word.strokes {
            moves[*i] = (all.left + x - word.left, lines[0].1 + row * pitch - base);
        }
        x += word.right - word.left;
    }
    placed(moves, room)
}

/// Where a note goes: beside its line, from the edge of the text out. CSS px of the chapter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    /// On the left of the text, and beside which of its columns.
    pub left: bool,
    pub column: usize,
    /// The text's edge on that side, and where the margin ends.
    pub edge: f64,
    pub limit: f64,
    /// The top of the line it is beside, and how high that is: what a note is measured in.
    pub top: f64,
    pub unit: f64,
    /// Where the page starts and ends; a strip has none.
    pub page: Option<(f64, f64)>,
}

impl Frame {
    /// The room for a note.
    pub fn room(&self) -> f64 {
        (self.limit - self.edge).abs() - 2.0 * GAP
    }
}

pub struct Note {
    /// The drawing that it is.
    pub id: String,
    pub strokes: Vec<Stroke>,
    pub frame: Frame,
    /// The width the reader set, in lines.
    pub wrap: Option<f64>,
}

/// One where it shows now.
#[derive(Clone, Debug)]
pub struct Placed {
    pub id: String,
    pub strokes: Vec<Stroke>,
    pub frame: Frame,
    /// Of one that is folded, its mark.
    pub room: Rect,
    pub scale: f64,
    pub folded: bool,
    /// Where each stroke goes; nowhere if it is folded.
    pub lines: Vec<Vec<Dot>>,
}

#[derive(Clone, Default)]
struct Layout {
    key: String,
    strokes: Vec<Stroke>,
    /// How far each stroke is moved before all are scaled.
    moves: HashMap<String, (f64, f64)>,
    scale: f64,
    /// What they are shifted by then, from the frame's edge and top.
    shift: (f64, f64),
    /// How far it is pushed off a note above it, or up on to the page.
    down: f64,
    folded: bool,
    /// The notes above leave no room for it: it is folded then too.
    crowded: bool,
    /// It isn't as it was written.
    relaid: bool,
    /// Strokes joined it since.
    drawn_on: bool,
}

/// Room kept between a note that was laid out again and the text, the edge and other notes.
const GAP: f64 = 10.0;
/// With less room than this, one that doesn't fit is folded.
const LEAST: f64 = 90.0;
/// The mark of one that is.
const MARK: f64 = 18.0;
/// How near a stroke is to the note it belongs to; more for a large hand.
const REACH: (f64, f64) = (60.0, 34.0);

fn apart(a: f64, a_size: f64, b: f64, b_size: f64) -> f64 {
    (a - b - b_size).max(b - a - a_size).max(0.0)
}

/// The notes beside a chapter. While the reader draws they stay laid out as they are: a word that is
/// being written must not go to the next line.
#[derive(Default)]
pub struct Notes {
    layouts: HashMap<String, Layout>,
    placed: Vec<Placed>,
    /// How the words that the last stroke joined were moved.
    joined: Option<(String, (f64, f64))>,
}

/// As it was written, from the text's edge and the top of its line.
fn as_written(stroke: &Stroke, unit: f64) -> Vec<Dot> {
    let edge = stroke.edge.unwrap_or(0.0);
    stroke.points.iter().map(|d| Dot { x: (d.x - edge) * unit, y: d.y * unit, ..*d }).collect()
}

impl Notes {
    pub fn placed(&self) -> &[Placed] {
        &self.placed
    }

    /// `known`: whether a drawing is still there, if not on this page.
    pub fn place(&mut self, notes: Vec<Note>, drawing: bool, by_words: bool, known: impl Fn(&str) -> bool) {
        let mut all: Vec<(Note, Vec<Vec<Dot>>, Edges)> = notes.into_iter().map(|note| {
            let layout = self.layout(&note, drawing, by_words);
            let lines = layout.on_page(&note);
            let room = Edges::of(lines.iter().flatten());
            (note, lines, room)
        }).collect();
        all.sort_by(|a, b| a.2.top.total_cmp(&b.2.top));
        let mut above: HashMap<(usize, bool), (f64, bool)> = HashMap::new();
        self.placed = all.into_iter().filter_map(|(note, mut lines, mut room)| {
            let layout = self.layouts.get_mut(&note.id)?;
            let (start, end) = note.frame.page.unwrap_or((f64::NEG_INFINITY, f64::INFINITY));
            let side = (note.frame.column, note.frame.left);
            let last = above.get(&side).copied().unwrap_or((f64::NEG_INFINITY, false));
            if !drawing {
                // Two notes as they were written never move each other.
                let mut top = room.top;
                if layout.relaid || last.1 {
                    top = top.max(last.0 + GAP);
                }
                // One laid out again stays on the page, up from its end if it must.
                if layout.relaid {
                    top = top.min(end - room.height() - GAP).max(last.0).max(start);
                }
                layout.down = top - room.top;
                layout.crowded = top + room.height() > end && (layout.relaid || top > room.top);
            }
            let folded = layout.folded || layout.crowded;
            let (scale, down) = (layout.scale, layout.down);
            let Note { id, strokes, frame, .. } = note;
            if folded {
                return Some(Placed { id, strokes, frame, room: mark(&frame), scale: 1.0, folded, lines: Vec::new() });
            }
            above.insert(side, (last.0.max(room.top + down + room.height()), layout.relaid || down != 0.0));
            (room.top, room.bottom) = (room.top + down, room.bottom + down);
            lines.iter_mut().flatten().for_each(|d| d.y += down);
            Some(Placed { id, strokes, frame, room: room.rect(), scale, folded, lines })
        }).collect();
        self.layouts.retain(|id, _| known(id));
    }

    /// The note that a stroke here belongs to; only one that it is inside of, if `inside`.
    pub fn near(&self, ink: &Rect, inside: bool) -> Option<&Placed> {
        let (width, height) = (f64::from(ink.width), f64::from(ink.height));
        let (x, y) = (f64::from(ink.x) + width / 2.0, f64::from(ink.y) + height / 2.0);
        let (mut best, mut nearest) = (None, 1.0);
        for note in self.placed.iter().filter(|n| !n.folded) {
            let r = &note.room;
            let (dx, dy) = (apart(x, 0.0, r.x.into(), r.width.into()), apart(y, 0.0, r.y.into(), r.height.into()));
            let far = if inside { dx.max(dy) } else { (dx / REACH.0.max(2.0 * height)).max(dy / REACH.1.max(1.5 * height)) };
            if far < nearest {
                (nearest, best) = (far, Some(note));
            }
        }
        best
    }

    /// Dots drawn on a note as it keeps them. They join it by the stroke nearest to them, so that
    /// those it has don't change for a new one.
    pub fn join(&mut self, note: &Placed, dots: &[Dot]) -> Vec<Dot> {
        let Some(layout) = self.layouts.get(&note.id) else { return dots.to_vec() };
        let ink = Edges::of(dots);
        let (mut by, mut nearest) = ((0.0, 0.0), f64::INFINITY);
        for (stroke, line) in note.strokes.iter().zip(&note.lines) {
            let b = Edges::of(line);
            // A word is nearer along its line than from the one above.
            let far = apart(ink.left, ink.width(), b.left, b.width()).hypot(2.0 * apart(ink.top, ink.height(), b.top, b.height()));
            if far <= nearest {
                (nearest, by) = (far, layout.moves.get(&stroke.id).copied().unwrap_or_default());
            }
        }
        self.joined = Some((note.id.clone(), by));
        let Frame { edge, top, unit, .. } = note.frame;
        let own = note.strokes.first().and_then(|s| s.edge).unwrap_or(0.0);
        dots.iter().map(|d| Dot {
            x: ((d.x - edge - layout.shift.0) / layout.scale - by.0) / unit + own,
            y: ((d.y - top - layout.shift.1 - layout.down) / layout.scale - by.1) / unit,
            ..*d
        }).collect()
    }

    fn layout(&mut self, note: &Note, drawing: bool, by_words: bool) -> &Layout {
        let f = &note.frame;
        let key = format!("{} {:.1} {:.1} {:?} {:?}", f.left, f.unit, (f.limit - f.edge).abs(), f.page.map(|p| p.1), note.wrap);
        if let Some(kept) = self.layouts.get_mut(&note.id).filter(|k| k.key == key) {
            let same = kept.strokes == note.strokes;
            if drawing && !same {
                let by = self.joined.as_ref().filter(|j| j.0 == note.id).map_or((0.0, 0.0), |j| j.1);
                for stroke in &note.strokes {
                    kept.moves.entry(stroke.id.clone()).or_insert(by);
                }
                (kept.strokes, kept.drawn_on) = (note.strokes.clone(), true);
            }
            if drawing || same && !kept.drawn_on {
                return &self.layouts[&note.id];
            }
        }
        self.layouts.insert(note.id.clone(), Layout::new(note, key, by_words));
        &self.layouts[&note.id]
    }
}

impl Layout {
    fn new(note: &Note, key: String, by_words: bool) -> Self {
        let Note { strokes, frame, wrap: set, .. } = note;
        let ink: Vec<Vec<Dot>> = strokes.iter().map(|s| as_written(s, frame.unit)).collect();
        let b = Edges::of(ink.iter().flatten());
        // How far out from the text it starts and ends.
        let (start, end) = if frame.left { (-b.right, -b.left) } else { (b.left, b.right) };
        let ids = || strokes.iter().map(|s| s.id.clone());
        let layout = Self { key, strokes: strokes.clone(), moves: ids().map(|id| (id, (0.0, 0.0))).collect(), scale: 1.0, ..Self::default() };
        let room = frame.room();
        if set.is_none() && end <= room + 2.0 * GAP {
            return layout;
        }
        if room < LEAST && b.width() > room {
            return Self { folded: true, ..layout };
        }
        let wrapped = wrap(&ink, set.map_or(f64::INFINITY, |w| w * frame.unit).min(room), set.is_some(), by_words);
        let out = GAP.max(start.min(GAP + room - wrapped.width));
        Self {
            moves: ids().zip(wrapped.moves).collect(),
            scale: wrapped.scale,
            shift: ((if frame.left { -out - wrapped.width } else { out }) - wrapped.left * wrapped.scale, wrapped.top * (1.0 - wrapped.scale)),
            relaid: true,
            ..layout
        }
    }

    fn on_page(&self, note: &Note) -> Vec<Vec<Dot>> {
        let f = &note.frame;
        note.strokes.iter().map(|stroke| {
            let (dx, dy) = self.moves.get(&stroke.id).copied().unwrap_or_default();
            as_written(stroke, f.unit).into_iter().map(|d| Dot { x: f.edge + self.shift.0 + (d.x + dx) * self.scale, y: f.top + self.shift.1 + (d.y + dy) * self.scale, ..d }).collect()
        }).collect()
    }
}

/// Where the mark of a folded note is, beside the line that is beside.
fn mark(f: &Frame) -> Rect {
    let out = ((f.limit - f.edge).abs() - MARK).clamp(0.0, 4.0);
    let left = if f.left { f.edge - out - MARK } else { f.edge + out };
    Rect { x: left as f32, y: (f.top + (f.unit - MARK) / 2.0) as f32, width: MARK as f32, height: MARK as f32 }
}

/// That mark: a scribble as large as its place.
pub fn scribble(r: &Rect) -> Vec<Dot> {
    const STEPS: usize = 7;
    (0..STEPS).map(|i| Dot::new(
        f64::from(r.x) + 2.0 + f64::from(r.width - 4.0) * i as f64 / (STEPS - 1) as f64,
        f64::from(r.y) + f64::from(r.height) * if i % 2 == 1 { 0.28 } else { 0.72 },
    )).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    fn frame(room: f64) -> Frame {
        Frame { left: false, column: 0, edge: 700.0, limit: 700.0 + room, top: 100.0, unit: 20.0, page: Some((0.0, 1000.0)) }
    }

    /// Six words of four letters each, as one line.
    fn note(id: &str, room: f64) -> Note {
        let letter = |i: usize| { let x = (i * 12 + i / 4 * 14) as f64; vec![Dot::new((20.0 + x) / 20.0, 0.0), Dot::new((29.0 + x) / 20.0, 0.7)] };
        let strokes = (0..24).map(|i| Stroke { id: format!("{id}{i:02}"), shape: Some("noteR".into()), edge: Some(0.0), points: letter(i), ..Default::default() }).collect();
        Note { id: id.into(), strokes, frame: frame(room), wrap: None }
    }

    #[test]
    fn a_note_is_wrapped_where_there_is_less_room() {
        let place = |notes: &mut Notes, all: Vec<Note>, drawing| { notes.place(all, drawing, true, |_| true); notes.placed().to_vec() };
        let mut notes = Notes::default();
        let wide = place(&mut notes, vec![note("a", 500.0)], false);
        assert_eq!((wide[0].room.x, wide[0].room.y, wide[0].scale, wide[0].room.height), (720.0, 100.0, 1.0, 14.0), "as it was written");
        let narrow = place(&mut notes, vec![note("a", 200.0)], false);
        let r = narrow[0].room;
        assert!(r.x >= 709.9 && r.x + r.width <= 890.1 && r.height > 40.0 && narrow[0].scale == 1.0, "{r:?}");
        // One beside it below makes way.
        let two = place(&mut notes, vec![note("a", 200.0), note("b", 200.0)], false);
        assert!(two[1].room.y >= two[0].room.y + two[0].room.height + 9.9);
        let folded = place(&mut Notes::default(), vec![note("a", 40.0)], false);
        assert!(folded[0].folded && folded[0].room.width == 18.0 && folded[0].lines.is_empty());

        // What is drawn on it stays where it was drawn until the reader is done.
        let one = place(&mut notes, vec![note("a", 200.0)], false);
        let at = Rect { x: one[0].room.x + 40.0, y: one[0].room.y + 50.0, width: 8.0, height: 10.0 };
        let near = notes.near(&at, false).cloned().unwrap();
        let drawn = [Dot::new(at.x.into(), at.y.into()), Dot::new((at.x + 8.0).into(), (at.y + 10.0).into())];
        let mut more = note("a", 200.0);
        more.strokes.push(Stroke { id: "new".into(), points: notes.join(&near, &drawn), ..more.strokes[0].clone() });
        let there = place(&mut notes, vec![more], true)[0].lines.last().unwrap()[0];
        assert!((there.x - drawn[0].x).hypot(there.y - drawn[0].y) < 0.01);
    }

    /// Against its own code: `INK_NOTES` is a file of notes and where it puts them.
    #[test]
    fn as_readest_places() {
        let Some(cases) = std::env::var_os("INK_NOTES") else { return };
        let cases: Vec<Value> = serde_json::from_slice(&std::fs::read(cases).unwrap()).unwrap();
        let note = |v: &Value| {
            let (f, n) = (&v["frame"], |v: &Value| v.as_f64().unwrap());
            let page = f["bottom"].as_f64().map(|b| (0.0, b));
            let frame = Frame { left: f["side"] == "L", column: f["column"].as_u64().unwrap() as usize, edge: n(&f["edge"]), limit: n(&f["limit"]), top: n(&f["top"]), unit: n(&f["unit"]), page };
            Note { id: v["id"].as_str().unwrap().into(), strokes: serde_json::from_value(v["strokes"].clone()).unwrap(), frame, wrap: v["wrap"].as_f64() }
        };
        let near = |a: f64, b: &Value| (a - b.as_f64().unwrap()).abs() < 0.02;
        for case in &cases {
            let check = |notes: &Notes, said: &Value, what: &str| {
                let said = said.as_array().unwrap();
                assert_eq!(notes.placed().len(), said.len());
                for (p, s) in notes.placed().iter().zip(said) {
                    let r = [p.room.x, p.room.y, p.room.width, p.room.height];
                    let ends = p.lines.iter().zip(s["ends"].as_array().unwrap()).all(|(l, e)| near(l[0].x, &e[0]) && near(l[0].y, &e[1]) && near(l[l.len() - 1].x, &e[2]) && near(l[l.len() - 1].y, &e[3]));
                    assert!(p.id == s["id"] && p.folded == s["folded"] && near(p.scale, &s["scale"]) && r.iter().zip(s["rect"].as_array().unwrap()).all(|(a, b)| near((*a).into(), b)) && ends, "{what}: {} {r:?} {} {} not {}", p.id, p.scale, p.folded, s["rect"]);
                }
            };
            let mut all: Vec<Note> = case["notes"].as_array().unwrap().iter().map(note).collect();
            let by_words = case["byWords"] == true;
            let mut notes = Notes::default();
            let again = |all: &[Note]| all.iter().map(|n| Note { id: n.id.clone(), strokes: n.strokes.clone(), ..*n }).collect::<Vec<_>>();
            notes.place(again(&all), false, by_words, |_| true);
            check(&notes, &case["first"], "first");
            let at = |k: &str| case["at"][k].as_f64().unwrap() as f32;
            let ink = Rect { x: at("left"), y: at("top"), width: at("width"), height: at("height") };
            let hit = notes.near(&ink, case["inside"] == true).cloned();
            assert_eq!(hit.as_ref().map(|h| &*h.id), case["near"].as_str());
            let (Some(hit), Some(step)) = (hit, case["steps"].get(0)) else { continue };
            let dots = notes.join(&hit, &[Dot::new(ink.x.into(), ink.y.into()), Dot::new((ink.x + ink.width).into(), (ink.y + ink.height).into())]);
            assert!(near(dots[0].x, &step["joined"][0][0]) && near(dots[0].y, &step["joined"][0][1]));
            let own = all.iter_mut().find(|n| n.id == hit.id).unwrap();
            own.strokes.push(Stroke { id: format!("{}-new", own.id), points: dots, ..own.strokes[0].clone() });
            notes.place(again(&all), true, by_words, |_| true);
            check(&notes, &step["drawing"], "drawing");
            notes.place(again(&all), false, by_words, |_| true);
            check(&notes, &step["done"], "done");
        }
    }
}
