//! Where a page's text is printed: its lines, the column each is in, and the order they are read in; and what is selected,
//! as one shape. After Readest's pdfLayout.ts and pdfSelection.ts, whose names for things are kept where it helps.

use super::*;
use kurbo::Rect as Frame;
use std::cell::RefCell;

/// A piece of the text that says something. They are in the order of the file.
pub struct Run {
    pub piece: usize,
    pub text: Range<usize>,
    pub frame: Frame,
    /// A mark at an angle over the page has a box over the lines it crosses.
    pub angled: bool,
    rtl: bool,
    letters: usize,
}

/// A line as it is printed: runs level with each other and a word space apart.
#[derive(Clone)]
pub struct Line {
    pub frame: Frame,
    pub runs: Vec<usize>,
}

#[derive(Default)]
pub struct Layout {
    /// How high the body text is.
    em: f64,
    pub runs: Vec<Run>,
    pub lines: Vec<Line>,
    /// The runs as they are read, and the lines, for a page whose file has them in another order.
    read: Vec<usize>,
    pub sorted: Option<Vec<usize>>,
    columns: RefCell<HashMap<usize, Frame>>,
}

/// A part of a run, by places in the page's text.
pub struct Slice {
    pub run: usize,
    pub text: Range<usize>,
}

pub fn overlap_x(a: &Frame, b: &Frame) -> f64 {
    a.x1.min(b.x1) - a.x0.max(b.x0)
}
fn overlap_y(a: &Frame, b: &Frame) -> f64 {
    a.y1.min(b.y1) - a.y0.max(b.y0)
}
fn middle(f: &Frame) -> f64 {
    (f.y0 + f.y1) / 2.0
}
fn off_x(f: &Frame, x: f64) -> f64 {
    (f.x0 - x).max(0.0).max(x - f.x1)
}
fn off_y(f: &Frame, y: f64) -> f64 {
    (f.y0 - y).max(0.0).max(y - f.y1)
}
fn in_column(line: &Frame, column: &Frame) -> bool {
    overlap_x(line, column) >= line.width().min(column.width()) / 2.0
}
/// The first of those that are nearest.
fn nearest<T>(items: impl IntoIterator<Item = T>, far: impl Fn(&T) -> f64) -> Option<T> {
    let mut best: Option<(f64, T)> = None;
    for item in items {
        let d = far(&item);
        if best.as_ref().map_or(f64::INFINITY, |b| b.0) > d {
            best = Some((d, item));
        }
    }
    best.map(|b| b.1)
}

/// Body text is set in lines at least this wide, in ems.
const TEXT: f64 = 10.0;

fn printed(runs: &[Run]) -> Vec<Line> {
    let mut lines: Vec<Line> = Vec::new();
    let mut order: Vec<usize> = (0..runs.len()).collect();
    order.sort_by(|&a, &b| runs[a].frame.y0.total_cmp(&runs[b].frame.y0));
    for i in order {
        let own = runs[i].frame;
        let mut line = Line { frame: own, runs: vec![i] };
        let same = |k: &usize| {
            let other = &runs[*k].frame;
            let em = own.height().min(other.height());
            // A bracket around several lines is none of them.
            own.height().max(other.height()) < 2.0 * em && overlap_y(&own, other) > em / 2.0 && overlap_x(&own, other) > -em
        };
        lines.retain(|l| {
            if l.frame.y1 < own.y0 || !l.runs.iter().any(same) {
                return true;
            }
            line = Line { frame: line.frame.union(l.frame), runs: l.runs.iter().chain(&line.runs).copied().collect() };
            false
        });
        lines.push(line);
    }
    lines.iter_mut().for_each(|l| l.runs.sort_unstable());
    lines
}

/// Whether other lines come between the runs of this one in the file.
fn is_torn(line: &Line) -> bool {
    line.runs.iter().max().unwrap() - line.runs.iter().min().unwrap() >= line.runs.len()
}

impl Layout {
    pub fn new(runs: Vec<Run>) -> Self {
        let mut heights: Vec<f64> = runs.iter().map(|r| r.frame.height()).collect();
        heights.sort_by(f64::total_cmp);
        let em = heights.get(heights.len() / 2).copied().unwrap_or(0.0);
        let lines = printed(&runs);
        let mut layout = Self { em, read: (0..runs.len()).collect(), runs, lines, ..Self::default() };
        if (0..layout.lines.len()).any(|l| layout.is_text(l) && layout.is_filled_in(l)) {
            for l in 0..layout.lines.len() {
                if is_torn(&layout.lines[l]) && !layout.is_rtl(l) {
                    let runs = &layout.runs;
                    layout.lines[l].runs.sort_by(|&a, &b| runs[a].frame.x0.total_cmp(&runs[b].frame.x0));
                }
            }
            let sorted = layout.sort_lines();
            layout.read = sorted.iter().flat_map(|&l| layout.lines[l].runs.iter().copied()).collect();
            layout.sorted = Some(sorted);
        }
        layout
    }

    fn is_text(&self, line: usize) -> bool {
        self.lines[line].frame.width() >= TEXT * self.em
    }

    fn is_rtl(&self, line: usize) -> bool {
        self.lines[line].runs.iter().any(|&r| self.runs[r].rtl)
    }

    /// Whether text of this line comes later in the file than text after it, or ends the line a word space away. A line can
    /// also be torn when it is two, of columns close to each other.
    fn is_filled_in(&self, line: usize) -> bool {
        let l = &self.lines[line];
        if self.is_rtl(line) || !is_torn(l) {
            return false;
        }
        let mut runs = l.runs.clone();
        runs.sort_by(|&a, &b| self.runs[a].frame.x0.total_cmp(&self.runs[b].frame.x0));
        runs.windows(2).any(|w| {
            let (last, run) = (&self.runs[w[0]].frame, &self.runs[w[1]].frame);
            w[1] != w[0] + 1 && (w[1] < w[0] || run.x0 - last.x1 < run.height().min(last.height()) / 2.0)
        })
    }

    /// The column a line is in: it grows by the closest line above or below, for as long as nothing else is beside the lines
    /// it holds.
    fn column(&self, line: usize) -> Frame {
        if let Some(known) = self.columns.borrow().get(&line) {
            return *known;
        }
        let mut frame = self.lines[line].frame;
        let mut held = vec![line];
        let mut rest: Vec<usize> = (0..self.lines.len()).filter(|&l| l != line).collect();
        loop {
            let at = |l: usize| &self.lines[l].frame;
            let alone = |l: usize| {
                let grown = frame.union(*at(l));
                !rest.iter().any(|&o| o != l && overlap_x(at(o), &grown) > 0.0 && middle(at(o)) > grown.y0 && middle(at(o)) < grown.y1)
            };
            let mut next: Vec<(f64, usize)> = rest.iter().filter(|&&l| overlap_x(at(l), &frame) > 0.0).map(|&l| ((-overlap_y(at(l), &frame)).max(0.0), l)).collect();
            next.sort_by(|a, b| a.0.total_cmp(&b.0));
            let Some((_, next)) = next.into_iter().find(|n| alone(n.1)) else { break };
            frame = frame.union(*at(next));
            held.push(next);
            rest.retain(|&l| l != next);
        }
        let mut columns = self.columns.borrow_mut();
        for l in held {
            columns.entry(l).or_insert(frame);
        }
        columns[&line]
    }

    /// The column of the body text a line belongs to, also for a piece of a formula.
    fn text_column(&self, line: usize) -> Option<Frame> {
        if self.is_text(line) {
            return Some(self.column(line));
        }
        let own = self.lines[line].frame;
        let near = (0..self.lines.len()).filter(|&l| self.is_text(l) && overlap_x(&self.lines[l].frame, &own) >= own.width() / 2.0);
        nearest(near, |&l| -overlap_y(&self.lines[l].frame, &own)).map(|l| self.column(l))
    }

    /// The lines in the order they are read. A browser writes a page's formulas to a PDF after its text, so the file's order
    /// is kept only for the lines that follow it down their column, as most of the text does. The others go below the line
    /// they are printed under.
    fn sort_lines(&self) -> Vec<usize> {
        let letters = |l: usize| self.lines[l].runs.iter().map(|&r| self.runs[r].letters).sum::<usize>();
        // Where its longest run is in the file.
        let main: Vec<usize> = self.lines.iter().map(|l| nearest(l.runs.iter().copied(), |&r| -(self.runs[r].letters as f64)).unwrap()).collect();
        let mut columns: Vec<(Option<Frame>, Vec<usize>)> = Vec::new();
        for l in 0..self.lines.len() {
            let own = self.text_column(l);
            let known = columns.iter_mut().find(|c| match (&own, &c.0) {
                (Some(a), Some(b)) => overlap_x(a, b) > 0.7 * a.width().max(b.width()),
                (a, b) => a.is_none() && b.is_none(),
            });
            match known {
                Some(c) => c.1.push(l),
                None => columns.push((own, vec![l])),
            }
        }
        let (mut sorted, mut moved): (Vec<usize>, Vec<(usize, usize)>) = (Vec::new(), Vec::new());
        for (c, (_, lines)) in columns.iter_mut().enumerate() {
            let at = |l: usize| &self.lines[l].frame;
            lines.sort_by(|&a, &b| middle(at(a)).total_cmp(&middle(at(b))).then(at(a).x0.total_cmp(&at(b).x0)));
            // The longest text in the file's order down the column: a line, how long it is to there, and the one before.
            let mut chains: Vec<(usize, usize, Option<usize>)> = Vec::new();
            for &l in lines.iter() {
                let before = nearest((0..chains.len()).filter(|&k| main[chains[k].0] < main[l]), |&k| -(chains[k].1 as f64));
                chains.push((l, letters(l) + before.map_or(0, |k| chains[k].1), before));
            }
            let mut kept = HashSet::new();
            let mut chain = nearest(0..chains.len(), |&k| -(chains[k].1 as f64));
            while let Some(k) = chain {
                kept.insert(chains[k].0);
                chain = chains[k].2;
            }
            for &l in lines.iter() {
                if kept.contains(&l) { sorted.push(l) } else { moved.push((l, c)) }
            }
        }
        sorted.sort_by_key(|&l| main[l]);
        for (l, c) in moved {
            let column = &columns[c].1;
            let at = column.iter().position(|&x| x == l).unwrap();
            let place = |x: usize| sorted.iter().position(|&s| s == x);
            let to = match at.checked_sub(1) {
                Some(above) => place(column[above]).map(|p| p + 1),
                None => column[at..].iter().find_map(|&x| place(x)),
            };
            sorted.insert(to.unwrap_or(sorted.len()), l);
        }
        sorted
    }

    /// Where a place is as the page is read: which run, and where in it. A start is in the run that begins there, an end in the
    /// one that ends there; between the runs they are at those that are within.
    fn locate(&self, place: usize, is_start: bool) -> Option<(usize, usize)> {
        let there = |run: usize| self.read.iter().position(|&r| r == run);
        let own = self.runs.iter().position(|r| if is_start { r.text.start <= place && place < r.text.end } else { r.text.start < place && place <= r.text.end });
        if let Some(run) = own {
            return Some((there(run)?, place));
        }
        if is_start {
            let low = self.runs.partition_point(|r| r.text.end <= place);
            // From before all of the text is so as it is read, too; and to after it.
            let at = if low == 0 { 0 } else { there(low)? };
            return Some((at, self.runs.get(*self.read.get(at)?)?.text.start));
        }
        let low = self.runs.partition_point(|r| r.text.start < place);
        let at = if low == self.runs.len() { low.checked_sub(1)? } else { there(low.checked_sub(1)?)? };
        Some((at, self.runs[*self.read.get(at)?].text.end))
    }

    /// The text between the two ends of a range as the page is read. As a file can have a formula after text that follows it,
    /// its end can be read before its start.
    pub fn slices(&self, range: &Range<usize>) -> Vec<Slice> {
        let (Some(a), Some(b)) = (self.locate(range.start, true), self.locate(range.end, false)) else { return Vec::new() };
        let (first, last) = (a.min(b), a.max(b));
        (first.0..=last.0).filter_map(|at| {
            let run = self.read[at];
            let text = &self.runs[run].text;
            let from = if at == first.0 { first.1 } else { text.start };
            let to = if at == last.0 { last.1 } else { text.end };
            (from < to).then_some(Slice { run, text: from..to })
        }).collect()
    }

    /// Where the text begins and ends as it is read.
    pub fn bounds(&self) -> Option<(usize, usize)> {
        Some((self.runs[*self.read.first()?].text.start, self.runs[*self.read.last()?].text.end))
    }

    /// What a CFI can hold of a range. It is one range of the file, and where a formula comes after the page's text there, that
    /// has all the text between them, too. Such a formula is left out then, rather than what isn't selected taken in.
    pub fn covered(&self, range: &Range<usize>) -> Range<usize> {
        if self.sorted.is_none() {
            return range.clone();
        }
        let mut slices = self.slices(range);
        slices.sort_by_key(|s| s.run);
        let mut parts: Vec<(Range<usize>, usize, usize)> = Vec::new();
        for s in slices {
            let (text, run) = (&self.runs[s.run].text, s.run);
            match parts.last_mut() {
                Some((all, last, long)) if *last + 1 == run && all.end == self.runs[*last].text.end && s.text.start == text.start => {
                    (all.end, *last, *long) = (s.text.end, run, *long + s.text.len());
                }
                _ => parts.push((s.text.clone(), run, s.text.len())),
            }
        }
        nearest(parts, |p| -(p.2 as f64)).map_or(range.clone(), |p| p.0)
    }

    /// The run a point off the letters belongs to: on the line level with it, in the column of the run where the pointer last
    /// was, until that reaches the text of another column.
    pub fn beside(&self, (x, y): (f64, f64), last: Option<usize>) -> Option<usize> {
        let at = |l: usize| &self.lines[l].frame;
        let all = || 0..self.lines.len();
        let start = last.and_then(|piece| all().find(|&l| self.lines[l].runs.iter().any(|&r| self.runs[r].piece == piece)))
            .or_else(|| nearest(all(), |&l| off_x(at(l), x) + 4.0 * off_y(at(l), y)))?;
        let mut column = self.column(start);
        let reached = all().filter(|&l| {
            let f = at(l);
            !in_column(f, &column) && off_y(f, y) < f.height() && if f.x0 > column.x0 { x >= f.x0 } else { x <= f.x1 }
        });
        if let Some(l) = nearest(reached, |&l| off_x(at(l), x)) {
            column = self.column(l);
        }
        let own: Vec<usize> = all().filter(|&l| in_column(at(l), &column)).collect();
        let gap = own.iter().map(|&l| off_y(at(l), y)).fold(f64::INFINITY, f64::min);
        // Next to a tall bracket, one of the lines it is around.
        let level = nearest(own.iter().copied().filter(|&l| off_y(at(l), y) == gap), |&l| (middle(at(l)) - y).abs() + at(l).height())?;
        // Of the parts of that line, as in a table's row, the one closest to the point.
        let parts = own.iter().copied().filter(|&l| overlap_y(at(l), at(level)) > at(l).height().max(at(level).height()) / 2.0);
        let line = nearest(parts, |&l| off_x(at(l), x))?;
        // Along the line first: an exponent is no closer for being higher up.
        nearest(self.lines[line].runs.iter().copied(), |&r| off_x(&self.runs[r].frame, x) + off_y(&self.runs[r].frame, y) / 2.0)
    }
}

/// Of a line, how far apart parts of it, or of a formula, are filled as one, in ems of the body text; of a table's row; and lines.
const GAP: f64 = 3.7;
const CELL_GAP: f64 = 1.5;
const LINES_GAP: f64 = 1.9;
/// Lines closer than this belong together however little they overlap.
const LINE_GAP: f64 = 0.75;
/// Letters reach out of their run's box, which is one font size high.
const PADDING: (f64, f64) = (0.18, 0.25);
const CORNER: f64 = 0.32;
/// Edges closer than this are drawn as one, as of the lines of justified text.
const SNAP: f64 = 0.1;

struct Region {
    frame: Frame,
    column: Option<Frame>,
    /// In a column of its own, like the cells of a table.
    is_cell: bool,
}

fn is_clear(area: &Frame, others: &[Frame], tolerance: f64) -> bool {
    !others.iter().any(|o| overlap_x(o, area) > tolerance && overlap_y(o, area) > tolerance)
}

/// Joins what is side by side: the cells of a matrix with the brackets around it.
fn join(mut regions: Vec<Region>, others: &[Frame], em: f64) -> Vec<Region> {
    regions.sort_by(|a, b| a.frame.y0.total_cmp(&b.frame.y0));
    let mut joined: Vec<Region> = Vec::new();
    for mut region in regions {
        let mut i = 0;
        while i < joined.len() {
            let other = &joined[i];
            let (a, b) = (region.frame.height(), other.frame.height());
            let (low, high) = (a.min(b), a.max(b));
            // The lines of a paragraph can overlap by a little, but not the parts of a formula.
            let height = if low > 1.5 * em { em } else { low };
            let gap = if region.is_cell && other.is_cell && high < 1.5 * em { CELL_GAP } else { GAP };
            let beside = overlap_y(&region.frame, &other.frame) > 0.25 * height
                && overlap_x(&region.frame, &other.frame) >= -gap * em
                && match (&region.column, &other.column) { (Some(a), Some(b)) => in_column(a, b), _ => true };
            let both = region.frame.union(other.frame);
            if beside && is_clear(&both, others, 0.08 * em) {
                region = Region { frame: both, column: region.column.or(other.column), is_cell: region.is_cell };
                joined.remove(i);
                i = 0;
            } else {
                i += 1;
            }
        }
        joined.push(region);
    }
    joined.sort_by(|a, b| a.frame.y0.total_cmp(&b.frame.y0));
    joined
}

/// Pads a region, but not into the text around it.
fn pad(region: Frame, others: &[Frame], em: f64) -> Frame {
    let mut room = [f64::INFINITY; 4];
    for other in others {
        if overlap_y(other, &region) > 0.08 * em {
            if other.x1 <= region.x0 + 1.0 {
                room[0] = room[0].min(region.x0 - other.x1);
            }
            if other.x0 >= region.x1 - 1.0 {
                room[1] = room[1].min(other.x0 - region.x1);
            }
        } else if overlap_x(other, &region) > 0.0 {
            if other.y0 < region.y0 { room[2] = room[2].min(region.y0 - other.y1) } else { room[3] = room[3].min(other.y0 - region.y1) }
        }
    }
    // Half of the space to text that isn't selected is that text's.
    let by = |padding: f64, space: f64| (padding * em).max(2.0).min(space / 2.0).max(0.0);
    Frame::new(region.x0 - by(PADDING.0, room[0]), region.y0 - by(PADDING.1, room[2]), region.x1 + by(PADDING.0, room[1]), region.y1 + by(PADDING.1, room[3]))
}

fn snap(regions: &mut [Frame], others: &[Frame], em: f64) {
    for left in [true, false] {
        let side = |f: &Frame| if left { f.x0 } else { f.x1 };
        let sign = if left { -1.0 } else { 1.0 };
        let mut order: Vec<usize> = (0..regions.len()).collect();
        order.sort_by(|&a, &b| (sign * side(&regions[b])).total_cmp(&(sign * side(&regions[a]))));
        let mut edge = f64::INFINITY;
        for i in order {
            let own = side(&regions[i]);
            if (edge - own).abs() > SNAP * em {
                edge = own;
                continue;
            }
            let mut moved = regions[i];
            if left { moved.x0 = edge } else { moved.x1 = edge }
            if is_clear(&moved, others, 0.0) {
                regions[i] = moved;
            }
        }
    }
}

fn rounded(path: &mut BezPath, f: &Frame, radius: f64) {
    let r = radius.min(f.width() / 2.0).min(f.height() / 2.0);
    path.move_to((f.x0 + r, f.y0));
    for (line, corner, end) in [
        ((f.x1 - r, f.y0), (f.x1, f.y0), (f.x1, f.y0 + r)), ((f.x1, f.y1 - r), (f.x1, f.y1), (f.x1 - r, f.y1)),
        ((f.x0 + r, f.y1), (f.x0, f.y1), (f.x0, f.y1 - r)), ((f.x0, f.y0 + r), (f.x0, f.y0), (f.x0 + r, f.y0)),
    ] {
        path.line_to(line);
        path.quad_to(corner, end);
    }
    path.close_path();
}

/// Rounds the inner corner at a point, open to `dx` and `dy`: clockwise like the boxes, as what is wound around once is filled.
fn inner(path: &mut BezPath, (x, y): (f64, f64), dx: f64, dy: f64) {
    path.move_to((x, y));
    if dx * dy > 0.0 {
        path.line_to((x + dx, y));
        path.quad_to((x, y), (x, y + dy));
    } else {
        path.line_to((x, y + dy));
        path.quad_to((x, y), (x + dx, y));
    }
    path.close_path();
}

/// Fills the space between a line and the next, and rounds the corners that makes.
fn between(path: &mut BezPath, lines: &[Frame], others: &[Frame], em: f64, radius: f64) {
    for (i, a) in lines.iter().enumerate() {
        let mut row = f64::INFINITY;
        for b in &lines[i + 1..] {
            let gap = b.y0 - a.y1;
            if gap > LINES_GAP * em || b.y0 >= row {
                break;
            }
            let wide = overlap_x(a, b);
            if wide <= 0.0 || b.y1 <= a.y1 + em / 2.0 {
                continue;
            }
            row = row.min(middle(b));
            let (left, right) = (a.x0.max(b.x0), a.x1.min(b.x1));
            if gap > LINE_GAP * em && wide < (3.5 * em).max(2.2 * gap) || gap > 0.0 && !is_clear(&Frame::new(left, a.y1, right, b.y0), others, 0.06 * em) {
                continue;
            }
            let top = a.y0.max(a.y1.min(b.y0) - radius);
            let bottom = b.y1.min(a.y1.max(b.y0) + radius);
            rounded(path, &Frame::new(left, top, right, bottom), 0.0);
            for (x, side, step) in [(left, -1.0, a.x0 - b.x0), (right, 1.0, b.x1 - a.x1)] {
                let r = radius.min(step.abs()) / 2.0;
                // A step out to the next line leaves the corner above it, a step in the one below this.
                if r > 0.25 {
                    inner(path, (x, if step > 0.0 { b.y0 } else { a.y1 }), side * r, if step > 0.0 { -r } else { r });
                }
            }
        }
    }
}

impl Text {
    /// Its runs, for `examples/pieces.rs`, and how far they reach.
    pub fn describe(&self, scale: f32) -> (serde_json::Value, (f32, f32)) {
        let scale = f64::from(scale);
        let layout = self.layout();
        let far = layout.runs.iter().fold((0.0f64, 0.0f64), |m, r| (m.0.max(r.frame.x1), m.1.max(r.frame.y1)));
        let runs = layout.runs.iter().map(|r| {
            let (piece, text) = (&self.pieces[r.piece], &self.content[r.text.clone()]);
            let ends: Vec<f64> = text.char_indices().flat_map(|(i, c)| vec![self.along(piece, r.text.start + i); c.len_utf16()]).chain([piece.width])
                .map(|x| piece.run_frame(x, x).x0 * scale).collect();
            serde_json::json!({ "piece": r.piece, "from": r.text.start, "text": text, "box": [r.frame.x0 * scale, r.frame.y0 * scale, r.frame.x1 * scale, r.frame.y1 * scale], "ends": ends, "angled": r.angled, "rtl": r.rtl })
        }).collect();
        (runs, (far.0 as f32 + 20.0, far.1 as f32 + 20.0))
    }

    pub fn layout(&self) -> &Layout {
        self.layout.get_or_init(|| Layout::new(self.runs()))
    }

    fn runs(&self) -> Vec<Run> {
        self.pieces.iter().enumerate().filter(|(_, p)| !p.blank(&self.content)).filter_map(|(i, p)| {
            let text = &self.content[p.text.clone()];
            let frame = p.run_frame(0.0, p.width);
            let turned = p.place.as_coeffs();
            let angle = turned[1].atan2(turned[0]).to_degrees();
            (frame.width() > 0.0 && frame.height() > 0.0).then(|| Run {
                piece: i,
                text: p.text.clone(),
                frame,
                angled: (angle / 90.0 - (angle / 90.0).round()).abs() > 0.001,
                rtl: text.chars().any(|c| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{feff}')),
                letters: text.chars().count(),
            })
        }).collect()
    }

    fn slice_frame(&self, layout: &Layout, run: usize, part: Range<usize>, scale: f64) -> Option<Frame> {
        let run = &layout.runs[run];
        let text = &self.content[part.clone()];
        let from = part.start + (text.len() - text.trim_start().len());
        let to = part.start + text.trim_end().len();
        if from >= to {
            return None;
        }
        let whole = self.content[run.text.start..from].trim().is_empty() && self.content[to..run.text.end].trim().is_empty();
        let frame = if whole { run.frame } else {
            let piece = &self.pieces[run.piece];
            let f = piece.run_frame(self.along(piece, from), self.along(piece, to));
            Frame::new(f.x0, f.y0.max(run.frame.y0), f.x1, f.y1.min(run.frame.y1))
        };
        Some(Frame::new(frame.x0 * scale, frame.y0 * scale, frame.x1 * scale, frame.y1 * scale))
    }

    /// The shape of what is selected, on a page at so many pixels a point. The browser would paint a box for each run, as wide
    /// and as high as its stand-in text: they leave gaps between words, overlap in formulas and miss tall brackets.
    pub fn shape(&self, range: &Range<usize>, scale: f32) -> BezPath {
        let (layout, scale) = (self.layout(), f64::from(scale));
        let slices = layout.slices(range);
        let em = layout.em * scale;
        let (mut selected, mut others) = (Vec::new(), Vec::new());
        for (l, line) in layout.lines.iter().enumerate() {
            let mut parts: Vec<(Frame, bool)> = Vec::new();
            for &r in line.runs.iter().filter(|&&r| slices.len() < 2 || !layout.runs[r].angled) {
                let all = &layout.runs[r].text;
                let part = slices.iter().find(|s| s.run == r).map_or(all.start..all.start, |s| s.text.clone());
                for (text, on) in [(part.clone(), true), (all.start..part.start, false), (part.end..all.end, false)] {
                    parts.extend(self.slice_frame(layout, r, text, scale).map(|f| (f, on)));
                }
            }
            parts.sort_by(|a, b| a.0.x0.total_cmp(&b.0.x0));
            for all in parts.chunk_by(|a, b| a.1 == b.1) {
                let frame = all.iter().skip(1).fold(all[0].0, |f, p| f.union(p.0));
                if all[0].1 {
                    let is_cell = layout.column(l).height() > line.frame.height() + 0.5 * layout.em;
                    selected.push(Region { frame, column: layout.text_column(l), is_cell });
                } else {
                    others.push(frame);
                }
            }
        }
        let radius = (CORNER * em).clamp(3.0, 6.0);
        let mut regions: Vec<Frame> = join(selected, &others, em).iter().map(|r| pad(r.frame, &others, em)).collect();
        snap(&mut regions, &others, em);
        let mut path = BezPath::new();
        regions.iter().for_each(|r| rounded(&mut path, r, radius));
        between(&mut path, &regions, &others, em, radius);
        path
    }
}
