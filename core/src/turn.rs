//! How a page curls or flips over: Readest's own shapes (pageCurlMesh.ts and pageCurl.ts; pageFlipModel.ts
//! and pageFlip.ts), drawn without a graphics card.
//!
//! The flip is adapted, as Readest's is, from page-turn-core of react-native-natural-page-turn:
//!
//! MIT License, Copyright (c) 2026 yum
//!
//! Permission is hereby granted, free of charge, to any person obtaining a copy of this software and
//! associated documentation files (the "Software"), to deal in the Software without restriction, including
//! without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
//! copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the
//! following conditions: The above copyright notice and this permission notice shall be included in all
//! copies or substantial portions of the Software. THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY
//! KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
//! PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR
//! ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
//! OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.

use std::f32::consts::PI;

/// A picture of a page, opaque, four bytes a pixel. Which of them is red doesn't matter here.
pub struct Sheet {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
}

/// As in a mirror: a page that goes to the right does what one does that goes to the left.
pub fn mirror(pixels: &mut [u8], width: usize) {
    for row in pixels.chunks_exact_mut(width.max(1) * 4) {
        row.as_chunks_mut::<4>().0.reverse();
    }
}

impl Sheet {
    pub fn new(width: usize, height: usize, color: [u8; 3]) -> Self {
        Self { width, height, pixels: [color[0], color[1], color[2], 255].repeat(width * height) }
    }

    /// Fills a part, in px.
    pub fn fill(&mut self, [x, y, width, height]: [f32; 4], color: [u8; 3], opacity: f32) {
        let whole = |from: f32, size: f32, most: usize| (from.round().max(0.0) as usize).min(most)..((from + size).round().max(0.0) as usize).min(most);
        let (across, down) = (whole(x, width, self.width), whole(y, height, self.height));
        let much = (opacity * 256.0) as u32;
        for y in down {
            for p in self.pixels[(y * self.width + across.start) * 4..(y * self.width + across.end.max(across.start)) * 4].as_chunks_mut::<4>().0 {
                for i in 0..3 {
                    p[i] = mix(p[i], color[i], much);
                }
            }
        }
    }

    /// Lays a picture at this place, `scale` times as large; it isn't premultiplied.
    pub fn lay(&mut self, (width, height, pixels): (usize, usize, &[u8]), (left, top): (f32, f32), scale: f32) {
        let (left, top) = (left.round() as i64, top.round() as i64);
        let ends = |from: i64, size: usize, most: usize| (from.max(0) as usize, (from + (size as f32 * scale).ceil() as i64).clamp(0, most as i64) as usize);
        let ((x0, x1), (y0, y1)) = (ends(left, width, self.width), ends(top, height, self.height));
        let from = |v: usize, start: i64, most: usize| (((v as i64 - start) as f32 / scale) as usize).min(most - 1);
        for y in y0..y1 {
            let row = &pixels[from(y, top, height) * width * 4..][..width * 4];
            for x in x0..x1 {
                let p = &row[from(x, left, width) * 4..][..4];
                let to = &mut self.pixels[(y * self.width + x) * 4..][..3];
                let much = u32::from(p[3]) + u32::from(p[3] >> 7);
                for i in 0..3 {
                    to[i] = mix(to[i], p[i], much);
                }
            }
        }
    }

    /// The color at a place, 0 to 1 across and down, between its pixels.
    #[inline]
    fn at(&self, u: f32, v: f32) -> [u8; 3] {
        let place = |v: f32, size: usize| {
            let at = ((v * size as f32 - 0.5) * 256.0).clamp(0.0, (size - 1) as f32 * 256.0) as usize;
            (at >> 8, (at & 255) as u32, usize::from(at >> 8 < size - 1))
        };
        let ((x, fx, right), (y, fy, below)) = (place(u, self.width), place(v, self.height));
        let (a, down) = ((y * self.width + x) * 4, below * self.width * 4);
        let p = &self.pixels;
        [0, 1, 2].map(|i| {
            let row = |from: usize| u32::from(p[from + i]) * (256 - fx) + u32::from(p[from + right * 4 + i]) * fx;
            ((row(a) * (256 - fy) + row(a + down) * fy) >> 16) as u8
        })
    }
}

/// `much` of 256 parts of `b`.
#[inline]
fn mix(a: u8, b: u8, much: u32) -> u8 {
    ((u32::from(a) * (256 - much) + u32::from(b) * much) >> 8) as u8
}

/// Has the rows of a picture made by as many threads as it is worth.
fn rows(out: &mut [u8], width: usize, make: impl Fn(usize, &mut [u8]) + Sync) {
    let height = out.len() / (width * 4).max(1);
    let threads = std::thread::available_parallelism().map_or(1, |n| n.get()).min(8);
    let each = height.div_ceil(threads).max(1);
    std::thread::scope(|scope| {
        for (k, part) in out.chunks_mut(each * width * 4).enumerate() {
            let make = &make;
            scope.spawn(move || part.chunks_mut(width * 4).enumerate().for_each(|(y, row)| make(k * each + y, row)));
        }
    });
}

const HINGES: usize = 64;
const ANGLE: f32 = PI / (HINGES + 1) as f32;

/// A rigid strip of the paper between two hinges, as it is seen: in px, with what is linear over it.
struct Strip {
    points: Vec<[f32; 2]>,
    /// Of 1/q, u/q, v/q, shade/q and height/q: at x = y = 0, and how each grows across and down.
    planes: [[f32; 3]; 5],
    front: bool,
    /// Not lifted nor moved.
    flat: bool,
}

/// The strips of a leaf that is turned by `progress`, those that lie higher after the others.
fn strips(size: (f32, f32), px: (f32, f32), progress: f32, spread: bool) -> Vec<Strip> {
    let (width, height) = size;
    let p = progress.clamp(0.0, 1.0);
    let leaf = if spread { width / 2.0 } else { width };
    let origin = width - leaf;
    let bend = 0.7 * leaf * if spread { 1.0 - p * p } else { 1.0 };
    // Held in the middle; Readest leans it as if that were a little off.
    let slope = 0.2 * (1.0 - p);
    let norm = 1f32.hypot(slope);
    let (nx, ny) = (1.0 / norm, slope / norm);
    let fold = leaf - (leaf + bend) * p;
    let step = bend / HINGES as f32 / norm;
    let distance = |[x, y]: [f32; 2]| (x - fold) * nx + (y - height / 2.0) * ny;
    let clip = |polygon: &[[f32; 2]], edge: f32, above: bool| {
        let mut out = Vec::with_capacity(6);
        for (i, &a) in polygon.iter().enumerate() {
            let b = polygon[(i + 1) % polygon.len()];
            let (da, db) = (distance(a) - edge, distance(b) - edge);
            let inside = |d: f32| if above { d >= 0.0 } else { d <= 0.0 };
            if inside(da) {
                out.push(a);
            }
            if inside(da) != inside(db) {
                let t = da / (da - db);
                out.push([a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]);
            }
        }
        out
    };
    // `turns` is how many hinges are before the strip.
    let strip = |polygon: Vec<[f32; 2]>, turns: usize, lifted: bool| -> Option<Strip> {
        let made: Vec<([f32; 2], [f32; 5])> = polygon.iter().map(|&[x, y]| {
            let (source, s) = (origin + x, distance([x, y]));
            let (mut at, mut z, mut shade) = ([source, y], 0.0, 0.0);
            if lifted {
                let (away, high) = if step < 1e-6 {
                    (-s, 0.0)
                } else {
                    let angle = turns as f32 * ANGLE;
                    let sum = step * (angle / 2.0).sin() / (ANGLE / 2.0).sin();
                    let rest = s - turns as f32 * step;
                    let band = (s / step).min(HINGES as f32);
                    shade = (0.25 - (0.25 - band / 128.0).abs()).max(0.0);
                    (sum * ((angle - ANGLE) / 2.0).cos() + rest * angle.cos(), sum * ((angle - ANGLE) / 2.0).sin() + rest * angle.sin())
                };
                at = [source - (s - away) * nx, y - (s - away) * ny];
                z = high;
            }
            // Seen from 3.5 page widths; what is lifted leans to the top as it comes near.
            let depth = 2.0 * z / (7.0 * width);
            let q = 1.0 - depth;
            let (cx, cy) = (at[0] / width * 2.0 - 1.0, at[1] / height * 2.0 - 1.0);
            ([(cx / q + 1.0) / 2.0 * px.0, (1.0 - (depth - cy) / q) / 2.0 * px.1], [1.0, source / width, y / height, shade, z].map(|v| v / q))
        }).collect();
        let area = |i: usize| {
            let [[ax, ay], [bx, by], [cx, cy]] = [made[0].0, made[i].0, made[i + 1].0];
            (bx - ax) * (cy - ay) - (cx - ax) * (by - ay)
        };
        // By its largest triangle; none for a strip that is seen from its edge.
        let i = (1..made.len().saturating_sub(1)).max_by(|&a, &b| area(a).abs().total_cmp(&area(b).abs()))?;
        let d = area(i);
        if d.abs() < 1e-3 {
            return None;
        }
        let ([(a, va), (b, vb), (c, vc)], mut planes) = ([made[0], made[i], made[i + 1]], [[0.0; 3]; 5]);
        for (k, plane) in planes.iter_mut().enumerate() {
            let (ab, ac) = (vb[k] - va[k], vc[k] - va[k]);
            let x = (ab * (c[1] - a[1]) - ac * (b[1] - a[1])) / d;
            let y = (ac * (b[0] - a[0]) - ab * (c[0] - a[0])) / d;
            *plane = [va[k] - x * a[0] - y * a[1], x, y];
        }
        Some(Strip { points: made.iter().map(|m| m.0).collect(), planes, front: d > 0.0, flat: !lifted })
    };
    let whole = [[0.0, 0.0], [leaf, 0.0], [leaf, height], [0.0, height]];
    let mut out = Vec::new();
    if spread {
        out.push(strip(vec![[-origin, 0.0], [0.0, 0.0], [0.0, height], [-origin, height]], 0, false));
    }
    if p == 0.0 {
        out.push(strip(whole.to_vec(), 0, false));
    } else if spread || p < 1.0 {
        if step < 1e-6 {
            out.push(strip(whole.to_vec(), 0, true));
        } else {
            out.push(strip(clip(&whole, 0.0, false), 0, false));
            for band in 0..HINGES {
                // The first of the strips lies as the page does: it only bends at the next hinge.
                out.push(strip(clip(&clip(&whole, band as f32 * step, true), (band + 1) as f32 * step, false), band, true));
            }
            out.push(strip(clip(&whole, HINGES as f32 * step, true), HINGES, true));
        }
    }
    out.into_iter().flatten().collect()
}

/// A page that curls away, or of a spread its right leaf, on whose back is what is under it: clear
/// where nothing of it is. `size` is the page's in CSS px, `progress` 0 for flat to 1 for turned.
pub fn curl(page: &Sheet, under: &Sheet, size: (f32, f32), progress: f32, spread: bool) -> Vec<u8> {
    let (width, height) = (page.width, page.height);
    let strips = strips(size, (width as f32, height as f32), progress, spread);
    let mut out = vec![0; width * height * 4];
    rows(&mut out, width, |y, row| {
        let line = y as f32 + 0.5;
        for strip in &strips {
            let (mut from, mut to) = (f32::MAX, f32::MIN);
            for (i, a) in strip.points.iter().enumerate() {
                let b = strip.points[(i + 1) % strip.points.len()];
                if (a[1] <= line) != (b[1] <= line) {
                    let x = a[0] + (line - a[1]) / (b[1] - a[1]) * (b[0] - a[0]);
                    (from, to) = (from.min(x), to.max(x));
                }
            }
            let ends = |x: f32| ((x - 0.5).ceil().max(0.0) as usize).min(width);
            let (from, to) = (ends(from), ends(to));
            if from >= to {
                continue;
            }
            if strip.flat {
                row[from * 4..to * 4].copy_from_slice(&page.pixels[(y * width + from) * 4..(y * width + to) * 4]);
                continue;
            }
            for x in from..to {
                let [q, u, v, shade, high] = strip.planes.map(|[at, across, down]| at + across * (x as f32 + 0.5) + down * line);
                let z = 1.0 / q;
                let (u, v) = (u * z, v * z);
                let gray = |c: [u8; 3], much: f32| c.map(|c| mix(c, 128, (much * 256.0) as u32));
                let mut color = match (strip.front, spread) {
                    (true, _) => page.at(u, v),
                    (false, true) => under.at(1.0 - u, v),
                    // The print shows through the paper.
                    (false, false) => gray(page.at(u, v), 0.4),
                };
                color = gray(color, shade * z);
                if high * z > 10.0 {
                    let edge = (u.min(1.0 - u) * size.0 / 2.0).min(v.min(1.0 - v) * size.1 / 2.0);
                    if edge < 1.0 {
                        color = gray(color, 0.4 * (1.0 - edge).clamp(0.0, 1.0));
                    }
                }
                row[x * 4..x * 4 + 4].copy_from_slice(&[color[0], color[1], color[2], 255]);
            }
        }
    });
    out
}

const POINTS: usize = 65;
const SEGMENTS: usize = POINTS - 1;
const INVERSE_BESSEL: [f64; 11] = [
    2.1667709839070377, -0.18629174453685354, 0.02265270180455248, -0.0037165828681793253, 0.0007038952663799921,
    -0.00014500246546194032, 0.000031566578791633, -0.000007135535298704449, 0.0000016623788064225635,
    -0.0000003841457726910674, 0.00000009309814723863693,
];
const MIN_EDGE: f64 = 0.14;
const MAX_BEND: f64 = 2.147033481101353;
/// Where the paper leaves the hand of a turn by a key or a click.
const RELEASE: f64 = 0.9;
/// How a sheet goes that turns by itself, and one that a finger let go of: how fast it lifts, how it straightens, and
/// how much faster it is played than it would go.
const ALONE: [f64; 3] = [0.5 * 4.0, 10.0, 1.6];
const THROWN: [f64; 3] = [1.35 * 2.0, 7.0, 1.0];
const PRESS: f64 = 0.12;
const CAMERA: f64 = 4.0;
const MAX_NEARER: f64 = 1.34;

/// How far a sheet bends whose ends are this far from each other.
fn bend_for(chord: f64) -> f64 {
    if chord >= 0.999999 {
        return 0.0;
    }
    let chord = chord.clamp(MIN_EDGE, 0.999999);
    let x = 2.0 * (chord - 0.035) / (1.0 - 0.035) - 1.0;
    let (mut before, mut last) = (0.0, 0.0);
    for c in INVERSE_BESSEL[1..].iter().rev() {
        (before, last) = (last, 2.0 * x * last - before + c);
    }
    (x * last - before + INVERSE_BESSEL[0]) * (1.0 - chord).max(0.0).sqrt()
}

fn nearer(depth: f64) -> f64 {
    MAX_NEARER.min(CAMERA / (CAMERA - depth.max(0.0)).max(0.001))
}

/// How far a sheet that is still pressed on can be turned, how far it is where its fold comes free, and where its edge is then.
static HINGE: std::sync::LazyLock<[f64; 3]> = std::sync::LazyLock::new(|| {
    let most = PI64 - bend_for(MIN_EDGE) - 0.015;
    [most, most * 0.4, MIN_EDGE / (most * 0.4).cos()]
});
const HINGE_BEND: f64 = 2.1266855842119465;

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Press,
    Held,
    Turn,
    /// Winds back to its fold, and then falls back.
    Unturn,
    Fall,
    Done,
}

/// A whole sheet that is lifted over the spine: paper that bends but doesn't stretch, seen from its side.
/// It is flat to begin with, and turns by itself or with a finger. All in page widths, from the spine.
pub struct Flip {
    /// It comes from beyond the spine, instead of going there.
    back: bool,
    /// It is over when nothing of it is left on the page.
    leaves: bool,
    phase: Phase,
    elapsed: f64,
    manner: [f64; 3],
    /// Where its free edge is held, how much it is turned, how far the turn has come, and the pace it was given.
    edge: f64,
    tilt: f64,
    turned: f64,
    pace: f64,
    /// Where the finger took hold, where it is, and how fast it goes.
    finger: [f64; 3],
    /// Where each point of the paper is, to the right and up, and how upright it is there.
    profile: [[f64; 3]; POINTS],
    lift: f64,
    speed: f64,
    edge_speed: f64,
    curvature: f64,
    flattening: f64,
}

/// What is seen of it: x, depth and uprightness of each point; the parts that go one way on the
/// screen; and the shadow's place, width and strength.
struct Seen {
    points: [[f32; 3]; POINTS],
    runs: Vec<(usize, usize, bool)>,
    shadow: [f64; 3],
}

impl Flip {
    pub fn new(back: bool) -> Self {
        let profile = std::array::from_fn(|i| [i as f64 / SEGMENTS as f64, 0.0, 1.0]);
        let mut flip = Self {
            back, leaves: !back, phase: Phase::Press, elapsed: 0.0, manner: ALONE, edge: RELEASE, tilt: 0.0, turned: 0.0, pace: 1.0, finger: [0.0; 3],
            profile, lift: 0.0, speed: 0.0, edge_speed: 0.0, curvature: 0.0, flattening: 0.0,
        };
        flip.arrive();
        flip
    }

    /// A finger takes hold of it this far across the page; of one that comes back it has the free edge.
    pub fn hold(back: bool, across: f32) -> Self {
        let at = if back { 1.0 } else { f64::from(across) };
        let mut flip = Self { phase: Phase::Held, manner: THROWN, finger: [at, at, 0.0], ..Self::new(false) };
        flip.back = back;
        flip.follow(0.0);
        flip
    }

    /// The finger has pulled it this part of the way, so many seconds after the last time.
    pub fn pull(&mut self, part: f32, seconds: f32) {
        let (part, dt) = (f64::from(part), f64::from(seconds).max(0.001));
        let [from, last, speed] = self.finger;
        let to = if self.back { MIN_EDGE - (1.0 + MIN_EDGE) * part } else { from - part };
        let now = ((to - last) / dt).clamp(-6.0, 6.0);
        self.finger = [from, to, speed + (now - speed) * (1.0 - (-dt / 0.045).exp())];
        self.follow(dt);
    }

    /// It is let go of, so many seconds after it was last pulled: to go on, or back.
    pub fn let_go(&mut self, on: bool, seconds: f32) {
        self.leaves = on != self.back;
        self.elapsed = 0.0;
        if on {
            let thrown = (-self.finger[2]).max(0.0) * (-f64::from(seconds) / 0.09).exp();
            (self.phase, self.pace) = (Phase::Turn, (0.95 + thrown * 0.6).clamp(0.95, 2.0));
        } else if self.turned > 0.0 {
            self.phase = Phase::Unturn;
        } else {
            self.phase = Phase::Fall;
        }
        self.arrive();
    }

    /// One that comes from out of sight does so at once.
    fn arrive(&mut self) {
        for _ in 0..240 {
            if self.leaves || self.seen().1 || !self.advance(1.0 / 120.0) {
                break;
            }
        }
    }

    fn follow(&mut self, dt: f64) {
        let [from, at, _] = self.finger;
        let [most, tilt, chord] = *HINGE;
        // Near the spine it has no good hold of it.
        if from < 0.25 {
            (self.edge, self.tilt, self.turned) = (1.0 - ((from - at).max(0.0) * 0.2).min(0.04), 0.0, 0.0);
            return self.press(self.edge, 0.0, dt);
        }
        let finger = (1.0 + at - from).clamp(-1.0, 1.0);
        if finger <= MIN_EDGE {
            (self.edge, self.tilt) = (chord, tilt);
        } else {
            self.tilt = most * 0.4 * ((0.36 - finger) / (0.36 - MIN_EDGE)).clamp(0.0, 1.0);
            self.edge = (finger / self.tilt.cos().max(0.000001)).clamp(MIN_EDGE, 1.0);
        }
        self.turned = self.beyond_fold(finger);
        if self.turned > 0.0 { self.swing(self.turned, chord, tilt, dt) } else { self.press(self.edge, self.tilt, dt) }
    }

    /// Past the fold the finger's place is how far the turn has come.
    fn beyond_fold(&self, finger: f64) -> f64 {
        let tilt = HINGE[1];
        let part = ((MIN_EDGE - finger) / (MIN_EDGE + self.finger[0].clamp(0.0, 1.0))).clamp(0.0, 1.0);
        if part <= 0.0 || part >= 1.0 {
            return part;
        }
        let (wanted, room) = (tilt + (PI64 - tilt) * part, (PI64 - tilt - HINGE_BEND).max(0.0));
        let swing = room / PI64;
        let landing = swing / (swing + 1.0);
        if wanted <= PI64 - HINGE_BEND && room > 1e-9 {
            return landing * ((wanted - tilt) / room);
        }
        let kept = ((PI64 - wanted) / HINGE_BEND).clamp(0.0, 1.0);
        landing + (1.0 - kept.powf(1.0 / (1.0 + self.manner[1] / 14.0))) * (1.0 - landing)
    }

    /// Goes on for this long. False when it lies, or nothing of it is left on the page.
    pub fn advance(&mut self, seconds: f32) -> bool {
        let mut left = (f64::from(seconds) * self.manner[2]).clamp(0.0, 0.25);
        while left > 0.0 && self.phase != Phase::Done {
            let step = left.min(0.05);
            self.step(step);
            left -= step;
        }
        self.phase != Phase::Done && (!self.leaves || self.seen().1)
    }

    fn step(&mut self, dt: f64) {
        self.elapsed += dt;
        let [_, tilt, chord] = *HINGE;
        match self.phase {
            Phase::Press => {
                let part = (self.elapsed / PRESS).min(1.0);
                self.press(1.0 + (RELEASE - 1.0) * part, 0.0, dt);
                if part >= 1.0 {
                    (self.phase, self.elapsed) = (Phase::Turn, 0.0);
                }
            }
            Phase::Turn => {
                let lasts = (self.edge + 1.0) * ((PI64 - self.tilt) / PI64) / (self.manner[0] * 1.15 * self.pace).max(0.1);
                let p = self.turned + (1.0 - self.turned) * (self.elapsed / ((1.0 - self.turned) * lasts).max(1e-6)).min(1.0);
                self.swing(p, self.edge, self.tilt, dt);
                if p >= 1.0 {
                    (self.phase, self.speed, self.edge_speed, self.flattening) = (Phase::Done, 0.0, 0.0, 0.0);
                }
            }
            Phase::Unturn => {
                let p = (self.elapsed / (0.8 * self.turned).max(1e-6)).min(1.0);
                self.swing(self.turned * (1.0 - p).powi(3), chord, tilt, dt);
                if p >= 1.0 {
                    (self.phase, self.elapsed, self.edge, self.tilt) = (Phase::Fall, 0.0, chord, tilt);
                }
            }
            Phase::Fall => {
                let whole = if self.edge >= 0.999999 { 0.0 } else { (bend_for(self.edge) / bend_for(MIN_EDGE)).clamp(0.0, 1.0) };
                let lasts = 3.0 * (1.0 - self.edge) / (0.65 + (6.3 - 0.65) * whole);
                let eased = 1.0 - (1.0 - (self.elapsed / lasts.max(1e-8)).min(1.0)).powi(3);
                self.press(self.edge + (1.0 - self.edge) * eased, self.tilt * (1.0 - eased), dt);
                if self.elapsed >= lasts {
                    self.phase = Phase::Done;
                }
            }
            Phase::Held | Phase::Done => {}
        }
    }

    /// Its free edge is pushed towards the spine.
    fn press(&mut self, edge: f64, tilt: f64, dt: f64) {
        self.rebuild(tilt.clamp(0.0, HINGE[0]), bend_for(edge.clamp(MIN_EDGE, 1.0)), 0.0, 0.0, dt);
    }

    /// It swings about the spine, and is laid down on the other side.
    fn swing(&mut self, p: f64, edge: f64, tilt: f64, dt: f64) {
        let start = bend_for(edge.clamp(MIN_EDGE, 1.0));
        let room = PI64 - tilt - start;
        let swing = (room / PI64).clamp(0.0, 1.0);
        let landing = swing / (swing + 1.0);
        let landed = if p > landing { (p - landing) / (1.0 - landing) } else { 0.0 };
        let kept = (1.0 - landed).clamp(0.0, 1.0).powf(1.0 + self.manner[1] / 14.0);
        let bend = start * kept;
        let rotation = if p > landing || landing <= 0.0 { PI64 - bend } else { tilt + room * (p / landing) };
        self.rebuild(rotation, bend, 1.0 - kept * kept * kept, landed, dt);
    }

    fn rebuild(&mut self, rotation: f64, bend: f64, evenness: f64, landed: f64, dt: f64) {
        let (was, curved) = (self.profile, self.curvature);
        let amplitude = bend.clamp(0.0, MAX_BEND);
        let tangent = |material: f64| {
            let airborne = 1.0 - landed;
            if landed > 0.0 && (material <= landed || airborne <= 1e-9) {
                return PI64;
            }
            let curl = if landed > 0.0 { (material - landed) / airborne } else { material };
            let pinned = (PI64 * curl).cos();
            rotation + amplitude * (pinned + evenness * (1.0 - 2.0 * curl - pinned))
        };
        let (offset, weight) = (0.5 / 3f64.sqrt(), 0.5 / SEGMENTS as f64);
        let (mut x, mut z) = (0.0, 0.0);
        self.lift = 0.0;
        (self.profile[0][0], self.profile[0][1]) = (0.0, 0.0);
        for k in 0..SEGMENTS {
            for side in [-1.0, 1.0] {
                let (sin, cos) = tangent((k as f64 + 0.5 + side * offset) / SEGMENTS as f64).sin_cos();
                (x, z) = (x + cos * weight, z + sin * weight);
            }
            (self.profile[k + 1][0], self.profile[k + 1][1]) = (x, z);
            self.lift = self.lift.max(z);
        }
        let mut speeds = 0.0;
        for i in 0..POINTS {
            let (a, b) = (self.profile[i.saturating_sub(1)], self.profile[(i + 1).min(SEGMENTS)]);
            let (dx, dz) = (b[0] - a[0], b[1] - a[1]);
            self.profile[i][2] = dx / dx.hypot(dz).max(1e-7);
            speeds += (self.profile[i][0] - was[i][0]).hypot(self.profile[i][1] - was[i][1]);
        }
        let per_second = |v: f64| if dt > 0.0 { v / dt } else { 0.0 };
        self.speed = per_second(speeds) / POINTS as f64;
        self.edge_speed = per_second(self.profile[SEGMENTS][0] - was[SEGMENTS][0]);
        self.curvature = bend.abs();
        self.flattening = per_second(curved - self.curvature).max(0.0);
    }

    /// And whether any of it is on the page.
    fn seen(&self) -> (Seen, bool) {
        let side = if self.back { -1.0 } else { 1.0 };
        let mut far = f64::MIN;
        let points: [[f64; 3]; POINTS] = std::array::from_fn(|i| {
            let [x, z, upright] = self.profile[i];
            let x = 0.5 + (side * x - 0.5) * nearer(z);
            far = far.max(x);
            [x, z, upright]
        });
        let (mut runs, mut start, mut right) = (Vec::with_capacity(4), 0, None);
        for k in 0..SEGMENTS {
            let by = points[k + 1][0] - points[k][0];
            if by.abs() < 0.000001 {
                continue;
            }
            let now = by > 0.0;
            match right {
                None => right = Some(now),
                Some(before) if before != now && runs.len() < 3 => {
                    runs.push((start, k, before));
                    (start, right) = (k, Some(now));
                }
                _ => {}
            }
        }
        runs.push((start, SEGMENTS, right.unwrap_or(true)));
        let curl = (self.curvature / MAX_BEND).clamp(0.0, 1.0);
        let pressed = curl * (1.0 - (-self.flattening / 8.0).exp()) * (0.62 + (1.0 - (-self.edge_speed.max(0.0) / 1.8).exp()) * 0.38);
        // It fades while the free edge is off the page.
        let reach = ((side * self.profile[SEGMENTS][0] + 0.035) / 0.135).clamp(0.0, 1.0);
        let there = reach * reach * (3.0 - 2.0 * reach);
        let strength = if self.phase == Phase::Done { 0.0 } else {
            ((0.018 + self.lift * 0.28 + self.speed * 0.011 + pressed * 0.12) * there / (1.0 + (-self.edge_speed).max(0.0) * 0.14)).clamp(0.0, 0.34)
        };
        let strength = if strength < 0.0005 { 0.0 } else { strength };
        let shadow = [far, (0.045 + self.lift * 0.12 + curl * 0.035 + pressed * 0.045).clamp(0.045, 0.28), strength];
        (Seen { points: points.map(|p| p.map(|v| v as f32)), runs, shadow }, far > 0.0 || strength > 0.0)
    }

    /// The sheet as it is now, and its shadow: clear where neither is.
    pub fn draw(&self, page: &Sheet) -> Vec<u8> {
        enum Column {
            Shadow(u8),
            Back([u8; 3]),
            /// Where across the page, how light in 256 parts, and how near.
            Front(f32, u32, f32),
        }
        let (width, height) = (page.width, page.height);
        let (seen, _) = self.seen();
        let paper = page.at(2.5 / width as f32, 2.5 / height as f32);
        // Its fold is upright: a column of the screen is all of one place across the page.
        let columns: Vec<Column> = (0..width).map(|x| {
            let x = (x as f32 + 0.5) / width as f32;
            let mut top: Option<(f32, f32, f32, bool)> = None;
            for &(from, to, right) in &seen.runs {
                let (a, b) = (seen.points[from][0], seen.points[to][0]);
                if x < a.min(b) || x > a.max(b) {
                    continue;
                }
                let (mut low, mut high) = (from, to);
                while high - low > 1 {
                    let middle = (low + high) / 2;
                    let before = if right { seen.points[middle][0] <= x } else { seen.points[middle][0] >= x };
                    if before { low = middle } else { high = middle }
                }
                let ([ax, az, an], [bx, bz, bn]) = (seen.points[low], seen.points[high]);
                if (bx - ax).abs() < 0.000001 {
                    continue;
                }
                let t = ((x - ax) / (bx - ax)).clamp(0.0, 1.0);
                let (a, b) = (nearer(az.into()) as f32, nearer(bz.into()) as f32);
                let d = (1.0 - t) * a + t * b;
                let t = if d <= 0.000001 { t } else { t * b / d };
                let (depth, front) = (az + (bz - az) * t, bx > ax);
                let bent = 1.0 - (an + (bn - an) * t).abs();
                let shade = bent * 0.16 + if front { 0.0 } else { bent * 0.055 };
                if top.is_none_or(|top| depth > top.2) {
                    top = Some(((low as f32 + t) / SEGMENTS as f32, 1.0 - shade.min(0.2), depth, front));
                }
            }
            match top {
                Some((_, light, _, false)) => Column::Back(paper.map(|c| (f32::from(c) * light) as u8)),
                Some((at, light, depth, true)) => Column::Front(at, (light * 256.0) as u32, 1.0 / nearer(depth.into()) as f32),
                None => {
                    let [place, wide, strength] = seen.shadow;
                    let away = (f64::from(x) - place) / wide.max(0.035);
                    let cast = (-away * away * 2.4).exp() * strength + (-f64::from(x) * 44.0).exp() * (strength * 0.32).min(0.07);
                    Column::Shadow((cast.clamp(0.0, 0.42) * 255.0) as u8)
                }
            }
        }).collect();
        let mut out = vec![0; width * height * 4];
        rows(&mut out, width, |y, row| {
            let y = (y as f32 + 0.5) / height as f32 - 0.5;
            for (column, p) in columns.iter().zip(row.as_chunks_mut::<4>().0) {
                *p = match column {
                    Column::Shadow(much) => [0, 0, 0, *much],
                    Column::Back([a, b, c]) => [*a, *b, *c, 255],
                    Column::Front(x, light, far) => {
                        let [a, b, c] = page.at(*x, 0.5 + y * far).map(|c| (u32::from(c) * light >> 8) as u8);
                        [a, b, c, 255]
                    }
                };
            }
        });
        out
    }
}

const PI64: f64 = std::f64::consts::PI;

#[cfg(test)]
mod tests {
    use super::*;

    /// The numbers are those Readest's own code gives (pageFlipModel.ts and pageCurlMesh.ts, run in Node).
    #[test]
    fn pages_curl_and_flip_as_in_readest() {
        let check = |flip: &Flip, points: [[f32; 3]; 3], shadow: [f64; 3]| {
            let seen = flip.seen().0;
            for (i, want) in [20, 40, 64].into_iter().zip(points) {
                assert!(seen.points[i].iter().zip(want).all(|(a, b)| (a - b).abs() < 0.0002), "{i}: {:?}, not {want:?}", seen.points[i]);
            }
            assert!(seen.shadow.iter().zip(shadow).all(|(a, b)| (a - b).abs() < 0.0002), "{:?}", seen.shadow);
        };
        let mut flip = Flip::new(false);
        flip.advance(1.0 / 60.0);
        check(&flip, [[0.2983, 0.0782, 0.9862], [0.6161, 0.0870, 0.9935], [0.9778, 0.0, 0.9557]], [0.9778, 0.0612, 0.0623]);
        (2..=6).for_each(|_| assert!(flip.advance(1.0 / 60.0)));
        check(&flip, [[0.2186, 0.2064, 0.8588], [0.5341, 0.2803, 0.9980], [0.9015, 0.1630, 0.8968]], [0.9015, 0.0892, 0.1228]);
        assert_eq!((7..).find(|_| !flip.advance(1.0 / 60.0)), Some(14));
        let mut flip = Flip::new(true);
        (1..=6).for_each(|_| assert!(flip.advance(1.0 / 60.0)));
        check(&flip, [[0.2782, 0.1250, 0.8253], [0.4752, 0.3652, 0.3615], [0.5236, 0.7351, -0.0254]].map(|[a, b, c]| [a, b, -c]), [0.5248, 0.1437, 0.1487]);
        assert_eq!((7..).find(|_| !flip.advance(1.0 / 60.0)), Some(25));

        // Held by a finger, a while after it was let go of, and how many frames until it is over.
        let held = |back: bool, across: f32, parts: &[f32], on: bool, rests: f32, then: [([[f32; 3]; 3], [f64; 3]); 2], ends: usize| {
            let mut flip = Flip::hold(back, across);
            parts.iter().for_each(|&part| flip.pull(part, 1.0 / 60.0));
            check(&flip, then[0].0, then[0].1);
            flip.let_go(on, rests);
            (0..5).for_each(|_| { flip.advance(1.0 / 60.0); });
            check(&flip, then[1].0, then[1].1);
            assert_eq!((6..).find(|_| !flip.advance(1.0 / 60.0)), Some(ends));
        };
        held(false, 0.9, &[0.1, 0.2, 0.3], true, 0.01, [
            ([[0.1534, 0.2542, 0.8058], [0.4687, 0.2861, 0.9062], [0.7, 0.0, 0.417]], [0.7, 0.1012, 0.0786]),
            ([[-0.2881, 0.1768, -0.5877], [-0.3885, 0.4725, 0.4278], [-0.1014, 0.7, 0.9112]], [0.0, 0.1476, 0.0215]),
        ], 6);
        held(false, 0.9, &[0.3, 0.6, 0.95], false, 0.02, [
            ([[-0.2651, 0.1952, -0.2377], [-0.1108, 0.3884, 0.9832], [0.1138, 0.0892, 0.0747]], [0.1138, 0.1266, 0.0937]),
            ([[-0.172, 0.2744, 0.1404], [0.0613, 0.4106, 0.9206], [0.2308, 0.0852, -0.0352]], [0.2308, 0.1571, 0.2553]),
        ], 29);
        held(false, 0.2, &[0.05, 0.1], false, 0.1, [
            ([[0.2996, 0.0743, 0.9876], [0.6172, 0.0826, 0.9941], [0.98, 0.0, 0.9601]], [0.98, 0.0604, 0.0504]),
            ([[0.3125, 0.0, 1.0], [0.625, 0.0, 1.0], [1.0, 0.0, 1.0]], [1.0, 0.045, 0.0]),
        ], 6);
        held(true, 0.0, &[0.2, 0.4], false, 0.01, [
            ([[0.3063, 0.0318, -0.8985], [0.4232, 0.2909, 0.3067], [0.0736, 0.442, 0.99]], [0.4348, 0.1464, 0.1174]),
            ([[0.2275, 0.1802, -0.2992], [0.0312, 0.3843, 0.9928], [-0.1318, 0.0968, 0.1382]], [0.2326, 0.1259, 0.0]),
        ], 20);

        // How high it is lifted at most, and where its highest point is seen to be.
        for (progress, spread, high) in [(0.3, false, 252.46), (0.8, false, 290.86), (0.5, true, 106.54)] {
            let most = strips((600.0, 800.0), (600.0, 800.0), progress, spread).iter().flat_map(|s| {
                s.points.iter().map(|p| { let at = |k: usize| s.planes[k][0] + s.planes[k][1] * p[0] + s.planes[k][2] * p[1]; at(4) / at(0) })
            }).fold(0.0, f32::max);
            assert!((most - high).abs() < 0.5, "{progress}: {most}, not {high}");
        }

        // Flat it is the page, and turned it is gone.
        let mut page = Sheet::new(60, 80, [200, 100, 50]);
        page.fill([10.0, 10.0, 20.0, 5.0], [0; 3], 1.0);
        let under = Sheet::new(60, 80, [255; 3]);
        assert!(curl(&page, &under, (60.0, 80.0), 0.0, false) == page.pixels);
        assert!(curl(&page, &under, (60.0, 80.0), 1.0, false).iter().all(|b| *b == 0));
        let half = curl(&page, &under, (60.0, 80.0), 0.5, false);
        assert!(half[..4] == [200, 100, 50, 255] && half[(40 * 60 + 59) * 4 + 3] == 0);
    }
}
