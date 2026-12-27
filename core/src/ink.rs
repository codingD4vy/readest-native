//! Drawing on pages, as Readest's (its services/handwriting): what a stroke is, how it is tied to
//! the words it marks so that it goes where they go, and how it looks.

pub mod margin;
pub mod merge;

use crate::section::{Image, Rect};
use anyrender::{ImageRenderer, PaintScene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use kurbo::{Affine, BezPath, Cap, Join, Stroke as Line, Vec2};
use peniko::{Color, Fill};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

pub const PEN_COLORS: [&str; 5] = ["#1a1a1a", "#1f6feb", "#c2410c", "#15803d", "#9333ea"];
pub const MARKER_COLORS: [&str; 5] = ["#facc15", "#4ade80", "#f472b6", "#60a5fa", "#fb923c"];
/// The finest and the broadest there are, as a part of the page's width.
pub const PEN_WIDTHS: (f32, f32) = (0.0005, 0.016);
pub const MARKER_WIDTHS: (f32, f32) = (0.005, 0.045);
/// A pen is no broader on a page wider than this: the text isn't larger there either.
const WIDEST: f64 = 600.0;
/// How much of the text under a marker is covered.
pub const MARKER_ALPHA: f32 = 0.45;

/// A place of the pen, and how hard it was pressed if that is known, 0 to 1.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(from = "Vec<f64>", into = "Vec<f64>")]
pub struct Dot {
    pub x: f64,
    pub y: f64,
    pub force: Option<f64>,
}

impl From<Vec<f64>> for Dot {
    fn from(v: Vec<f64>) -> Self {
        let at = |i: usize| v.get(i).copied().filter(|v| v.is_finite());
        Self { x: at(0).unwrap_or(0.0), y: at(1).unwrap_or(0.0), force: at(2) }
    }
}

impl From<Dot> for Vec<f64> {
    fn from(d: Dot) -> Self {
        [d.x, d.y].into_iter().chain(d.force).collect()
    }
}

impl Dot {
    pub fn new(x: f64, y: f64) -> Self {
        Self { x, y, force: None }
    }

    fn map(self, x: f64, y: f64) -> Self {
        Self { x, y, ..self }
    }

    fn to(self, other: Self) -> f64 {
        (other.x - self.x).hypot(other.y - self.y)
    }

    /// A part of the way to another.
    fn toward(self, other: Self, part: f64) -> Self {
        let force = match (self.force, other.force) {
            (Some(a), Some(b)) => Some(a + (b - a) * part),
            (a, b) => a.or(b),
        };
        Self { x: self.x + (other.x - self.x) * part, y: self.y + (other.y - self.y) * part, force }
    }
}

/// One line drawn, as Readest keeps it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    pub id: String,
    pub color: String,
    /// As a part of the page's width.
    pub width: f64,
    /// `marker`; none for a pen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<String>,
    /// The CFI of what it marks, by which the points are then given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor: Option<String>,
    /// How it changes when that is laid out anew: `flow`, `box`, `spanL`, `spanR`; `noteL` or `noteR`
    /// for a note beside the text; none for what only moves with a letter.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shape: Option<String>,
    /// Of a note in the margin: how far the text's edge was from its letter, in lines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edge: Option<f64>,
    /// The page of a PDF it is on, from 0.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<usize>,
    /// `page`: the points are parts of that. Without, they are of what was on the screen, which can
    /// be two pages.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<String>,
    /// When it was drawn or last changed, ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub t: Option<u64>,
    pub points: Vec<Dot>,
    /// What a newer Readest adds.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Stroke {
    pub fn is_marker(&self) -> bool {
        self.tool.as_deref() == Some("marker")
    }

    /// Whether it is of a note in the margin.
    pub fn is_note(&self) -> bool {
        matches!(self.shape.as_deref(), Some("noteL" | "noteR"))
    }
}

/// How broad a pen of this width is on a page.
pub fn width_on(page: f64, width: f64, marker: bool) -> f64 {
    if marker { width } else { width * (WIDEST / page.max(1.0)).min(1.0) }
}

pub fn bounds(dots: &[Dot]) -> Rect {
    let by = |f: fn(f64, f64) -> f64, of: fn(&Dot) -> f64, from: f64| dots.iter().map(of).fold(from, f);
    let (left, top) = (by(f64::min, |d| d.x, f64::MAX), by(f64::min, |d| d.y, f64::MAX));
    let (right, bottom) = (by(f64::max, |d| d.x, f64::MIN), by(f64::max, |d| d.y, f64::MIN));
    Rect { x: left as f32, y: top as f32, width: (right - left) as f32, height: (bottom - top) as f32 }
}

/// Leaves out the dots a line doesn't need (Ramer, Douglas and Peucker's way).
pub fn simplify(dots: &[Dot]) -> Vec<Dot> {
    const NEAR: f64 = 0.0002;
    const FORCE: f64 = 0.05;
    let strays = |p: Dot, a: Dot, b: Dot| {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let length = dx * dx + dy * dy;
        let t = if length == 0.0 { 0.0 } else { (((p.x - a.x) * dx + (p.y - a.y) * dy) / length).clamp(0.0, 1.0) };
        let far = (p.x - (a.x + t * dx)).hypot(p.y - (a.y + t * dy)) / NEAR;
        let harder = p.force.zip(a.force.zip(b.force)).map_or(0.0, |(p, (a, b))| (p - (a + t * (b - a))).abs() / FORCE);
        far.max(harder)
    };
    let mut keep = vec![dots.len() < 3; dots.len()];
    let mut left = Vec::new();
    if let [first, .., last] = &mut keep[..] {
        (*first, *last) = (true, true);
        left.push((0, dots.len() - 1));
    }
    while let Some((start, end)) = left.pop() {
        let far = (start + 1..end).map(|i| (strays(dots[i], dots[start], dots[end]), i)).filter(|f| f.0 > 1.0);
        if let Some((_, i)) = far.max_by(|a, b| a.0.total_cmp(&b.0)) {
            keep[i] = true;
            left.extend([(start, i), (i, end)]);
        }
    }
    dots.iter().zip(keep).filter(|k| k.1).map(|k| *k.0).collect()
}

/// To a tenth of a pixel or so, as they are kept.
pub fn round(dots: Vec<Dot>) -> Vec<Dot> {
    let to = |v: f64, by: f64| (v * by).round() / by;
    dots.into_iter().map(|d| Dot { x: to(d.x, 1e4), y: to(d.y, 1e4), force: d.force.map(|f| to(f, 100.0)) }).collect()
}

// How ink follows what it marks (Readest's anchor.ts).

fn middle(r: &Rect) -> f32 {
    r.y + r.height / 2.0
}

pub fn union(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.min(b.x), a.y.min(b.y));
    Rect { x, y, width: (a.x + a.width).max(b.x + b.width) - x, height: (a.y + a.height).max(b.y + b.height) - y }
}

/// The lines some boxes make up, down to where they go on in the next column.
pub fn lines(boxes: &[Rect]) -> Vec<Rect> {
    let mut lines: Vec<Rect> = Vec::new();
    for r in boxes.iter().filter(|r| r.width != 0.0 || r.height != 0.0) {
        match lines.last_mut() {
            Some(last) if r.y < last.y - r.height / 2.0 => break,
            Some(last) if (middle(r) - middle(last)).abs() < r.height.max(last.height) / 2.0 => *last = union(*last, *r),
            _ => lines.push(*r),
        }
    }
    lines
}

pub fn whole(lines: &[Rect]) -> Option<Rect> {
    lines.iter().copied().reduce(union)
}

/// Dots of a grid inside what a line goes round.
pub fn inside(path: &[Dot]) -> Vec<Dot> {
    const GRID: usize = 7;
    let b = bounds(path);
    let is_in = |x: f64, y: f64| {
        let mut inside = false;
        let mut last = path[path.len() - 1];
        for &d in path {
            if (d.y > y) != (last.y > y) && x < (last.x - d.x) * (y - d.y) / (last.y - d.y) + d.x {
                inside = !inside;
            }
            last = d;
        }
        inside
    };
    if b.width <= 0.0 || b.height <= 0.0 {
        return Vec::new();
    }
    let at = |from: f32, of: f32, i: usize| f64::from(from) + f64::from(of) * i as f64 / GRID as f64;
    (1..GRID).flat_map(|i| (1..GRID).map(move |j| (i, j)))
        .map(|(i, j)| (at(b.x, b.width, i), at(b.y, b.height, j)))
        .filter(|&(x, y)| is_in(x, y)).map(|(x, y)| Dot::new(x, y)).collect()
}

/// Whether a line over text is flat, as an underline is, and not round something.
pub fn is_flat(b: &Rect, line: f32) -> bool {
    b.height <= line * 0.9 && b.width >= line * 1.5
}

/// Whether a line beside the text is a bar along it, and not a note.
pub fn is_bar(b: &Rect, line: f32) -> bool {
    b.height >= line * 2.0 && b.width <= b.height * 0.5
}

/// Dots every `step` along the way.
pub fn dense(dots: &[Dot], step: f64) -> Vec<Dot> {
    let mut out: Vec<Dot> = dots.first().copied().into_iter().collect();
    if step <= 0.0 {
        return dots.to_vec();
    }
    for pair in dots.windows(2) {
        let n = (pair[0].to(pair[1]) / step).ceil().max(1.0);
        for k in 1..=n as usize {
            let mut dot = pair[0].toward(pair[1], k as f64 / n);
            if pair[0].force.is_none() || pair[1].force.is_none() {
                dot.force = None;
            }
            out.push(dot);
        }
    }
    out
}

/// By what of it a stroke is given: see [`Stroke::shape`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    /// By a letter: moves with it, and grows with the font.
    Note,
    /// Along the lines, in parts of all of them, and off its line.
    Flow,
    /// In parts of the box.
    Box,
    /// Off the left or right edge of the lines, and down them.
    Left,
    Right,
}

impl Shape {
    pub fn read(name: Option<&str>, by_letter: bool) -> Self {
        match name {
            Some("flow") => Shape::Flow,
            Some("box") => Shape::Box,
            Some("spanL") => Shape::Left,
            Some("spanR") => Shape::Right,
            // From before there were shapes, or newer than this.
            _ => if by_letter { Shape::Note } else { Shape::Box },
        }
    }

    pub fn name(self) -> Option<String> {
        let name = match self {
            Shape::Note => return None,
            Shape::Flow => "flow",
            Shape::Box => "box",
            Shape::Left => "spanL",
            Shape::Right => "spanR",
        };
        Some(name.into())
    }

    /// From the page to what the stroke marks.
    pub fn tie(self, dots: &[Dot], lines: &[Rect]) -> Option<Vec<Dot>> {
        let b = whole(lines)?.wide();
        if b.2 <= 0.0 && self != Shape::Note || b.3 <= 0.0 {
            return None;
        }
        let (left, top, width, height) = b;
        let line = lines[0].wide().3;
        let each = |f: &dyn Fn(Dot) -> (f64, f64)| dots.iter().map(|&d| { let (x, y) = f(d); d.map(x, y) }).collect();
        Some(match self {
            Shape::Note => each(&|d| ((d.x - left) / height, (d.y - top) / height)),
            Shape::Box => each(&|d| ((d.x - left) / width, (d.y - top) / height)),
            Shape::Left => each(&|d| ((d.x - left) / line, (d.y - top) / height)),
            Shape::Right => each(&|d| ((d.x - left - width) / line, (d.y - top) / height)),
            Shape::Flow => {
                let at = dots.iter().map(|d| d.y).sum::<f64>() / dots.len() as f64;
                let far = |l: &Rect| (at - f64::from(middle(l))).abs();
                let i = (0..lines.len()).min_by(|&a, &b| far(&lines[a]).total_cmp(&far(&lines[b])))?;
                let widths = |of: &[Rect]| of.iter().map(|l| f64::from(l.width)).sum::<f64>();
                let (before, all, own) = (widths(&lines[..i]), widths(lines), lines[i].wide());
                each(&|d| ((before + d.x - own.0) / all, (d.y - own.1) / own.3))
            }
        })
    }

    /// Back to the page. An underline over several lines is a part on each.
    pub fn place(self, dots: &[Dot], lines: &[Rect]) -> Vec<Vec<Dot>> {
        let Some((left, top, width, height)) = whole(lines).map(|b| b.wide()) else { return Vec::new() };
        let line = lines[0].wide().3;
        let each = |f: &dyn Fn(Dot) -> (f64, f64)| vec![dots.iter().map(|&d| { let (x, y) = f(d); d.map(x, y) }).collect()];
        match self {
            Shape::Note => each(&|d| (left + d.x * height, top + d.y * height)),
            Shape::Box => each(&|d| (left + d.x * width, top + d.y * height)),
            Shape::Left => each(&|d| (left + d.x * line, top + d.y * height)),
            Shape::Right => each(&|d| (left + width + d.x * line, top + d.y * height)),
            Shape::Flow => {
                let mut starts = Vec::new();
                let all = lines.iter().fold(0.0, |sum, l| { starts.push(sum); sum + f64::from(l.width) });
                let mut parts: Vec<Vec<Dot>> = Vec::new();
                let (mut on, mut down) = (None::<usize>, 0.0);
                for d in dots {
                    let at = d.x * all;
                    let i = starts.iter().rposition(|s| at >= *s).unwrap_or(0);
                    let (left, top, width, height) = lines[i].wide();
                    if on != Some(i) {
                        // The line it leaves is marked to its end, the next one from its start.
                        let first = on.map(|from| {
                            let ((l, t, w, h), forward) = (lines[from].wide(), i > from);
                            if let Some(last) = parts.last_mut() {
                                last.push(Dot::new(if forward { l + w } else { l }, t + down * h));
                            }
                            Dot::new(if forward { left } else { left + width }, top + d.y * height)
                        });
                        parts.push(first.into_iter().collect());
                        on = Some(i);
                    }
                    if let Some(part) = parts.last_mut() {
                        part.push(d.map(left + at - starts[i], top + d.y * height));
                    }
                    down = d.y;
                }
                parts
            }
        }
    }
}

impl Rect {
    fn wide(&self) -> (f64, f64, f64, f64) {
        (self.x.into(), self.y.into(), self.width.into(), self.height.into())
    }
}

// How it looks (Readest's renderer.ts).

/// A line on the page area, in CSS px, ready to be painted.
#[derive(Clone, Debug, PartialEq)]
pub struct Trace {
    pub id: String,
    pub color: String,
    pub width: f64,
    pub marker: bool,
    pub dots: Vec<Dot>,
}

/// Pressed as one does, a pen is as broad as it is set.
pub fn pressed(force: Option<f64>) -> f64 {
    0.5 + force.unwrap_or(0.5)
}

/// From, by way of, and to.
type Piece = (Dot, Option<Dot>, Dot);

/// A smooth curve through the dots, but for real corners.
fn curve(dots: &[Dot], page: f64) -> Vec<Piece> {
    const CUT: f64 = 0.0015;
    let mut pieces = Vec::new();
    let mut from = dots[0];
    for pair in dots.windows(2).skip(1) {
        let (via, next) = (pair[0], pair[1]);
        let mid = via.toward(next, 0.5);
        let (before, after) = (from.to(via), via.to(mid));
        let turn = ((mid.x - via.x) / after - (via.x - from.x) / before).hypot((mid.y - via.y) / after - (via.y - from.y) / before);
        let reach = 4.0 * CUT * page / turn;
        if before > reach {
            let start = via.toward(from, reach / before);
            pieces.push((from, None, start));
            from = start;
        }
        let to = if after > reach { via.toward(mid, reach / after) } else { mid };
        pieces.push((from, Some(via), to));
        from = to;
    }
    pieces.push((from, None, dots[dots.len() - 1]));
    pieces
}

/// The outline of a line as broad as it was pressed: one side there, the other one back.
fn outline(pieces: &[Piece], base: f64) -> BezPath {
    const STEP: f64 = 1.5;
    let long = |p: &Piece| p.1.map_or(p.0.to(p.2), |via| p.0.to(via) + via.to(p.2));
    let step = STEP.max(pieces.iter().map(long).sum::<f64>() / 200_000.0);
    let mut discs: Vec<(f64, f64, f64)> = Vec::new();
    for piece in pieces {
        let (from, via, to) = *piece;
        let n = (long(piece) / step).ceil().max(1.0) as usize;
        for k in usize::from(!discs.is_empty())..=n {
            let t = k as f64 / n as f64;
            let straight = from.toward(to, t);
            let (x, y) = via.map_or((straight.x, straight.y), |v| {
                let at = |a: f64, b: f64, c: f64| (1.0 - t) * (1.0 - t) * a + 2.0 * (1.0 - t) * t * b + t * t * c;
                (at(from.x, v.x, to.x), at(from.y, v.y, to.y))
            });
            discs.push((x, y, base * pressed(straight.force) / 2.0));
        }
    }
    let (mut left, mut right): (Vec<(f64, f64)>, Vec<(f64, f64)>) = (Vec::new(), Vec::new());
    let last = discs.len() - 1;
    let angle = |i: usize| { let (a, b) = (discs[i.saturating_sub(1)], discs[(i + 1).min(last)]); (b.1 - a.1).atan2(b.0 - a.0) };
    for (i, &(x, y, r)) in discs.iter().enumerate() {
        let (ty, tx) = angle(i).sin_cos();
        // In a tight turn the inner side would fold back over itself.
        let push = |side: &mut Vec<(f64, f64)>, sx: f64, sy: f64| {
            if side.last().is_none_or(|l| (sx - l.0) * tx + (sy - l.1) * ty >= 0.0) {
                side.push((sx, sy));
            }
        };
        push(&mut left, x - ty * r, y + tx * r);
        push(&mut right, x + ty * r, y - tx * r);
    }
    let mut path = BezPath::new();
    path.move_to(left[0]);
    left.iter().for_each(|p| path.line_to(*p));
    let half = std::f64::consts::FRAC_PI_2;
    let cap = |path: &mut BezPath, (x, y, r): (f64, f64, f64), from: f64| {
        let arc = kurbo::Arc { center: (x, y).into(), radii: Vec2::new(r, r), start_angle: from, sweep_angle: -2.0 * half, x_rotation: 0.0 };
        arc.to_cubic_beziers(0.1, |a, b, c| path.curve_to(a, b, c));
    };
    cap(&mut path, discs[last], angle(last) + half);
    right.iter().rev().for_each(|p| path.line_to(*p));
    cap(&mut path, discs[0], angle(0) - half);
    path.close_path();
    path
}

fn color(text: &str) -> Color {
    let digits = text.trim_start_matches('#');
    let n = u32::from_str_radix(digits, 16).ok().filter(|_| digits.len() == 6).unwrap_or(0x1a1a1a);
    let [_, r, g, b] = n.to_be_bytes();
    Color::from_rgb8(r, g, b)
}

/// The room a line takes with its breadth.
fn broad(t: &Trace) -> Rect {
    let (b, w) = (bounds(&t.dots), t.width as f32 + 2.0);
    Rect { x: b.x - w, y: b.y - w, width: b.width + 2.0 * w, height: b.height + 2.0 * w }
}

/// Lines whose rooms touch, together, in the order they were drawn, and the room of all of them.
/// Each can be painted by itself.
pub fn patches(traces: &[Trace]) -> Vec<(Rect, Vec<Trace>)> {
    let touch = |a: &Rect, b: &Rect| a.x <= b.x + b.width && b.x <= a.x + a.width && a.y <= b.y + b.height && b.y <= a.y + a.height;
    let mut out: Vec<(Rect, Vec<usize>)> = Vec::new();
    for (i, t) in traces.iter().enumerate().filter(|(_, t)| !t.dots.is_empty()) {
        let mut new = (broad(t), vec![i]);
        // Grown by one, it may touch another.
        while let Some(k) = out.iter().position(|o| touch(&o.0, &new.0)) {
            let old = out.swap_remove(k);
            new = (union(old.0, new.0), [old.1, new.1].concat());
        }
        out.push(new);
    }
    out.into_iter().map(|(room, mut of)| { of.sort_unstable(); (room, of.into_iter().map(|i| traces[i].clone()).collect()) }).collect()
}

/// A picture of strokes on a page `page` px wide, no larger than they are, and where it goes.
pub fn paint(traces: &[Trace], page: f64, area: Rect, scale: f32) -> Option<(Image, Rect)> {
    let all = traces.iter().filter(|t| !t.dots.is_empty()).map(broad).reduce(union)?;
    // On whole pixels of the screen, or next to one by the last digit.
    let down = |v: f32| (v * scale + 0.01).floor() / scale;
    let (x, y) = (down(all.x.max(area.x)), down(all.y.max(area.y)));
    let (right, bottom) = ((all.x + all.width).min(area.x + area.width), (all.y + all.height).min(area.y + area.height));
    let (width, height) = (((right - x) * scale - 0.01).ceil(), ((bottom - y) * scale - 0.01).ceil());
    if width < 1.0 || height < 1.0 {
        return None;
    }
    let at = Affine::scale(scale.into()) * Affine::translate((-f64::from(x), -f64::from(y)));
    let (width, height) = (width as u32, height as u32);
    let mut pixels = Vec::new();
    VelloCpuImageRenderer::new(width, height).render_to_vec(
        |scene| {
            for t in traces.iter().filter(|t| !t.dots.is_empty()) {
                let ink = if t.marker { color(&t.color).with_alpha(MARKER_ALPHA) } else { color(&t.color) };
                if let [d] = t.dots[..] {
                    let r = t.width * if t.marker { 1.0 } else { pressed(d.force) } / 2.0;
                    scene.fill(Fill::NonZero, at, ink, None, &kurbo::Circle::new((d.x, d.y), r));
                    continue;
                }
                let pieces = curve(&t.dots, page);
                if !t.marker && t.dots.iter().any(|d| d.force.is_some()) {
                    scene.fill(Fill::NonZero, at, ink, None, &outline(&pieces, t.width));
                    continue;
                }
                let mut path = BezPath::new();
                path.move_to((t.dots[0].x, t.dots[0].y));
                for (_, via, to) in pieces {
                    match via {
                        Some(via) => path.quad_to((via.x, via.y), (to.x, to.y)),
                        None => path.line_to((to.x, to.y)),
                    }
                }
                let line = Line::new(t.width).with_join(Join::Round).with_caps(if t.marker { Cap::Butt } else { Cap::Round });
                scene.stroke(&line, at, ink, None, &path);
            }
        },
        &mut pixels,
    );
    let rect = Rect { x, y, width: width as f32 / scale, height: height as f32 / scale };
    Some((Image { width, height, opaque: false, pixels }, rect))
}

/// A drawing by itself, off its page: the ink on its first page, or a note as it was written in a margin. None for
/// marks on text, which say nothing without it. And how large that is, CSS px (Readest's inkPreview.ts).
/// `high`: no higher than that.
pub fn preview(strokes: &[Stroke], ratio: Option<f64>, high: f32, scale: f32) -> Option<(Image, (f32, f32))> {
    // About as wide as a page is, and as high as a line and a page of A4 are.
    const PAGE: f64 = 600.0;
    const LINE: f64 = 20.0;
    const PEN: f64 = 1.8;
    let first = strokes.first()?;
    let is_note = first.anchor.is_some();
    if if is_note { !first.is_note() } else { first.page.is_none() } {
        return None;
    }
    let (x, y) = if is_note { (LINE, LINE) } else { (PAGE, PAGE * ratio.unwrap_or(std::f64::consts::SQRT_2)) };
    let mut traces: Vec<Trace> = strokes.iter().filter(|s| s.page == first.page && s.anchor == first.anchor).map(|s| Trace {
        id: String::new(),
        color: s.color.clone(),
        width: if is_note && !s.is_marker() { PEN } else { s.width * PAGE },
        marker: s.is_marker(),
        dots: s.points.iter().map(|d| Dot::new(d.x * x, d.y * y)).collect(),
    }).collect();
    let b = traces.iter().filter(|t| !t.dots.is_empty()).map(|t| bounds(&t.dots)).reduce(union)?;
    let pad = traces.iter().map(|t| t.width).fold(0.0, f64::max) / 2.0 + 1.0;
    let (left, top) = (f64::from(b.x) - pad, f64::from(b.y) - pad);
    traces.iter_mut().flat_map(|t| &mut t.dots).for_each(|d| (d.x, d.y) = (d.x - left, d.y - top));
    let all = Rect { x: 0.0, y: 0.0, width: b.width + 2.0 * pad as f32, height: b.height + 2.0 * pad as f32 };
    let by = (high / all.height).min(1.0);
    let (image, rect) = paint(&traces, PAGE, all, scale * by)?;
    Some((image, (rect.width * by, rect.height * by)))
}

/// That of a note, as the lists show it.
pub fn sketch(note: &crate::library::Note, high: f32, scale: f32) -> Option<(Image, (f32, f32))> {
    let strokes: Vec<Stroke> = note.rest.get(merge::INK)?.as_array()?.iter().filter_map(|s| Stroke::deserialize(s).ok()).collect();
    preview(&strokes, merge::Meta::of(note).ratio, high, scale)
}

/// How near two lines come, each through its dots.
fn apart(a: &[Dot], b: &[Dot]) -> f64 {
    let pairs = |d: &[Dot]| -> Vec<(Dot, Dot)> { if let [one] = d { vec![(*one, *one)] } else { d.windows(2).map(|w| (w[0], w[1])).collect() } };
    let off = |p: Dot, (a, b): (Dot, Dot)| {
        let (dx, dy) = (b.x - a.x, b.y - a.y);
        let long = dx * dx + dy * dy;
        let t = if long == 0.0 { 0.0 } else { (((p.x - a.x) * dx + (p.y - a.y) * dy) / long).clamp(0.0, 1.0) };
        (p.x - a.x - t * dx).hypot(p.y - a.y - t * dy)
    };
    let left = |a: Dot, b: Dot, c: Dot| (c.y - a.y) * (b.x - a.x) > (b.y - a.y) * (c.x - a.x);
    let cross = |(a, b): (Dot, Dot), (c, d): (Dot, Dot)| left(a, c, d) != left(b, c, d) && left(a, b, c) != left(a, b, d);
    let (a, b) = (pairs(a), pairs(b));
    a.iter().flat_map(|&s| b.iter().map(move |&t| (s, t)))
        .map(|(s, t)| if cross(s, t) { 0.0 } else { off(s.0, t).min(off(s.1, t)).min(off(t.0, s)).min(off(t.1, s)) })
        .fold(f64::MAX, f64::min)
}

impl Trace {
    /// Whether a way comes within `radius` of it.
    pub fn touches(&self, way: &[Dot], radius: f64) -> bool {
        !way.is_empty() && !self.dots.is_empty() && apart(&self.dots, way) <= radius + self.width / 2.0
    }

    /// Whether a box holds some of it, crosses it, or is that near to it.
    pub fn is_in(&self, b: Rect, reach: f64) -> bool {
        let (x, y, w, h) = b.wide();
        let round = [(x, y), (x + w, y), (x + w, y + h), (x, y + h), (x, y)].map(|(x, y)| Dot::new(x, y));
        self.dots.iter().any(|d| (x..=x + w).contains(&d.x) && (y..=y + h).contains(&d.y)) || self.touches(&round, reach)
    }

    pub fn room(&self) -> Rect {
        let (b, w) = (bounds(&self.dots), self.width as f32);
        Rect { x: b.x - w / 2.0, y: b.y - w / 2.0, width: b.width + w, height: b.height + w }
    }
}
