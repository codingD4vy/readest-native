//! How a page curls or flips over: Readest's own shapes (pageCurlMesh.ts and pageCurl.ts; pageFlipModel.ts
//! and pageFlip.ts), drawn without a graphics card.
//!
//! How a sheet flips follows, as in Readest, the idea of Folio's page turn (github.com/proclus381/folio). What is seen of it
//! and its shadow is adapted, as there, from page-turn-core of react-native-natural-page-turn:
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

    /// Lays a picture at this place, `scale` times as large, with so much of it showing; it isn't premultiplied.
    pub fn lay(&mut self, (width, height, pixels): (usize, usize, &[u8]), (left, top): (f32, f32), scale: f32, opacity: f32) {
        let shows = (opacity * 256.0) as u32;
        let (left, top) = (left.round() as i64, top.round() as i64);
        let ends = |from: i64, size: usize, most: usize| (from.max(0) as usize, (from + (size as f32 * scale).ceil() as i64).clamp(0, most as i64) as usize);
        let ((x0, x1), (y0, y1)) = (ends(left, width, self.width), ends(top, height, self.height));
        let from = |v: usize, start: i64, most: usize| (((v as i64 - start) as f32 / scale) as usize).min(most - 1);
        for y in y0..y1 {
            let row = &pixels[from(y, top, height) * width * 4..][..width * 4];
            for x in x0..x1 {
                let p = &row[from(x, left, width) * 4..][..4];
                let to = &mut self.pixels[(y * self.width + x) * 4..][..3];
                let much = (u32::from(p[3]) + u32::from(p[3] >> 7)) * shows >> 8;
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
const ANGLE: f64 = PI64 / (HINGES + 1) as f64;

/// A rigid strip of the paper between two hinges, as it is seen: in px, with what is linear over it.
struct Strip {
    /// How far each point is, 1 where the page lies, and what it is there: u, v, shade and height.
    corners: Vec<[f32; 5]>,
    points: Vec<[f32; 2]>,
    /// Of 1/q, u/q, v/q, shade/q and height/q: at x = y = 0, and how each grows across and down.
    planes: [[f32; 3]; 5],
    front: bool,
    /// Not lifted nor moved.
    flat: bool,
}

/// The strips of a leaf that is turned by `progress`, those that lie higher after the others.
fn strips(size: (f32, f32), px: (f32, f32), progress: f32, spread: bool) -> Vec<Strip> {
    // Two strips meet at the same points, whichever of them these are worked out for.
    let (width, height) = (f64::from(size.0), f64::from(size.1));
    let px = (f64::from(px.0), f64::from(px.1));
    let p = f64::from(progress).clamp(0.0, 1.0);
    let leaf = if spread { width / 2.0 } else { width };
    let origin = width - leaf;
    let bend = 0.7 * leaf * if spread { 1.0 - p * p } else { 1.0 };
    // Held in the middle; Readest leans it as if that were a little off.
    let slope = 0.2 * (1.0 - p);
    let norm = 1f64.hypot(slope);
    let (nx, ny) = (1.0 / norm, slope / norm);
    let fold = leaf - (leaf + bend) * p;
    let step = bend / HINGES as f64 / norm;
    let distance = |[x, y]: [f64; 2]| (x - fold) * nx + (y - height / 2.0) * ny;
    let clip = |polygon: &[[f64; 2]], edge: f64, above: bool| {
        let mut out = Vec::with_capacity(6);
        for (i, &a) in polygon.iter().enumerate() {
            let b = polygon[(i + 1) % polygon.len()];
            let (da, db) = (distance(a) - edge, distance(b) - edge);
            let inside = |d: f64| if above { d >= 0.0 } else { d <= 0.0 };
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
    let strip = |polygon: Vec<[f64; 2]>, turns: usize, lifted: bool| -> Option<Strip> {
        let made: Vec<([f64; 2], [f64; 5])> = polygon.iter().map(|&[x, y]| {
            let (source, s) = (origin + x, distance([x, y]));
            let (mut at, mut z, mut shade) = ([source, y], 0.0, 0.0);
            if lifted {
                let (away, high) = if step < 1e-6 {
                    (-s, 0.0)
                } else {
                    let angle = turns as f64 * ANGLE;
                    let sum = step * (angle / 2.0).sin() / (ANGLE / 2.0).sin();
                    let rest = s - turns as f64 * step;
                    let band = (s / step).min(HINGES as f64);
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
            *plane = [va[k] - x * a[0] - y * a[1], x, y].map(|v| v as f32);
        }
        let corners = made.iter().map(|&(_, [near, u, v, shade, z])| [1.0, u, v, shade, z].map(|k| (k / near) as f32)).collect();
        Some(Strip { corners, points: made.iter().map(|m| m.0.map(|v| v as f32)).collect(), planes, front: d > 0.0, flat: !lifted })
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
                out.push(strip(clip(&clip(&whole, band as f64 * step, true), (band + 1) as f64 * step, false), band, true));
            }
            out.push(strip(clip(&whole, HINGES as f64 * step, true), HINGES, true));
        }
    }
    out.into_iter().flatten().collect()
}

/// A corner of the triangles a graphics card draws a leaf with: where it is seen, across and down the page from 0 to 1; how far
/// away that is; which place of the page it is; how gray, or of a sheet that flips how upright, it is there; how high; and
/// what: 0 and 1 for the front and the back of a page that curls, 2 and 3 of one that flips, and 4 for its shadow.
pub type Corner = [f32; 8];

/// The same as `curl` in triangles, the later ones over the others.
pub fn curled(size: (f32, f32), progress: f32, spread: bool, mirrored: bool) -> Vec<Corner> {
    let mut out = Vec::with_capacity(1024);
    for strip in strips(size, size, progress, spread) {
        let kind = f32::from(u8::from(!strip.front));
        let corner = |i: usize| {
            let ([x, y], [q, u, v, shade, high]) = (strip.points[i], strip.corners[i]);
            let x = x / size.0;
            [if mirrored { 1.0 - x } else { x }, y / size.1, q, u, v, shade, high, kind]
        };
        (1..strip.points.len() - 1).for_each(|i| out.extend([0, i, i + 1].map(corner)));
    }
    out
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
/// Where the finger is said to be when one that comes back shows first: just short of upright.
const MIN_EDGE: f64 = 0.14;
const CAMERA: f64 = 4.0;
const MAX_NEARER: f64 = 1.34;
const MAX_BEND: f64 = 2.15;
/// How long a turn by itself takes, and which part of that a hand holds the edge for.
const TAP: f64 = 0.72;
const TAP_HELD: f64 = 0.4;
/// How far the edge is bent ahead of the sheet, by that and by a finger, in radians; and how far the paper beyond the fold rolls up.
const LEAD: [f64; 2] = [0.55, 0.35];
const CURL: [f64; 2] = [0.9, 1.1];
const FOLD: f64 = 0.68;
/// Of the free edge: how fast it springs back and how soon it rests, what pushes and pulls it, and how it bounces off the page.
const SPRING: [f64; 2] = [20.0, 0.3];
const INERTIA: f64 = 0.012;
const AIR: f64 = 0.05;
const WEIGHT: f64 = 0.12;
const MOST_PUSH: f64 = 0.6;
const BOUNCE: f64 = 0.3;

fn smooth(from: f64, to: f64, v: f64) -> f64 {
    let t = ((v - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn nearer(depth: f64) -> f64 {
    MAX_NEARER.min(CAMERA / (CAMERA - depth.max(0.0)).max(0.001))
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Held,
    /// It turns by itself.
    Alone,
    Fall,
    Done,
}

/// A sheet that swings over the spine while its free edge rides on it as a spring, seen from its side. Its angle from the page
/// along its length, 0 at the spine and 1 at the edge, is how far it is turned, and more of the bend the further out, and of
/// the curl beyond the fold. A hand sets the bend while it holds the sheet; let go, that springs: the edge trails a fast
/// sheet, whips over as it lands and comes to rest. All in page widths, from the spine.
pub struct Flip {
    /// It comes from beyond the spine, instead of going there.
    back: bool,
    /// It is over when nothing of it is left on the page.
    leaves: bool,
    phase: Phase,
    /// How far it is turned, 0 to 1, how fast it turns, and where to.
    turn: f64,
    pace: f64,
    goal: f64,
    age: f64,
    rested: f64,
    curl: f64,
    /// And how fast that changes.
    bend: [f64; 2],
    /// The angle it is turned by, its speed, and how that changes.
    swing: [f64; 3],
    /// Where the finger took hold.
    grab: f64,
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
        let mut flip = Self::flat(back, Phase::Alone);
        flip.leaves = !back;
        flip.arrive();
        flip
    }

    fn flat(back: bool, phase: Phase) -> Self {
        Self {
            back, leaves: false, phase, turn: 0.0, pace: 0.0, goal: 0.0, age: 0.0, rested: 0.0, curl: 0.0, bend: [0.0; 2], swing: [0.0; 3], grab: 1.0,
            profile: std::array::from_fn(|i| [i as f64 / SEGMENTS as f64, 0.0, 1.0]), lift: 0.0, speed: 0.0, edge_speed: 0.0, curvature: 0.0, flattening: 0.0,
        }
    }

    /// A finger takes hold of it this far across the page; of one that comes back it has the free edge.
    pub fn hold(back: bool, across: f32) -> Self {
        let mut flip = Self { grab: if back { 1.0 } else { f64::from(across) }, ..Self::flat(back, Phase::Held) };
        flip.follow(flip.grab, 0.0);
        flip
    }

    /// So near the spine a finger has no grip on it: it stays where it is until it turns by itself.
    fn slips(&self) -> bool {
        self.grab < 0.25
    }

    /// The finger has pulled it this part of the way, so many seconds after the last time.
    pub fn pull(&mut self, part: f32, seconds: f32) {
        let (part, dt, was) = (f64::from(part), f64::from(seconds).max(0.001), self.turn);
        self.follow(if self.back { MIN_EDGE - (1.0 + MIN_EDGE) * part } else { self.grab - part }, dt);
        let now = ((self.turn - was) / dt).clamp(-6.0, 6.0);
        self.pace += (now - self.pace) * (1.0 - (-dt / 0.045).exp());
    }

    /// It is let go of, so many seconds after it was last pulled: to go on, or back.
    pub fn let_go(&mut self, on: bool, seconds: f32) {
        self.leaves = on != self.back;
        if self.slips() {
            *self = Self { leaves: self.leaves, ..Self::flat(self.back, if on { Phase::Alone } else { Phase::Done }) };
        } else {
            self.pace *= (-f64::from(seconds).max(0.0) / 0.09).exp();
            (self.phase, self.goal) = (Phase::Fall, f64::from(u8::from(on)));
            (self.swing[0], self.swing[1]) = (PI64 * self.turn, PI64 * self.pace);
            self.bend[1] = LEAD[1] * PI64 * self.swing[0].cos() * self.pace;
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

    /// The sheet swings so that the point held stays under the finger.
    fn follow(&mut self, to: f64, dt: f64) {
        if self.slips() {
            return;
        }
        let stiff = (to / self.grab).clamp(-1.0, 1.0).acos() / PI64;
        let up = (PI64 * stiff).sin();
        self.bend[0] = LEAD[1] * up;
        self.curl = CURL[1] * smooth(0.0, 0.3, self.grab - to) * (0.35 + 0.65 * up);
        self.turn = stiff;
        // Held within its edge it swings less than a stiff one would, as the paper beyond lifts.
        if self.grab < 1.0 {
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..24 {
                self.turn = (low + high) / 2.0;
                let held = (self.grab * SEGMENTS as f64).round() as usize;
                let (x, z) = self.shape().take(held).last().unwrap_or_default();
                if 0.5 + (x - 0.5) * nearer(z) > to { low = self.turn } else { high = self.turn }
            }
        }
        self.build(dt);
    }

    /// The points of the paper after the one at the spine.
    fn shape(&self) -> impl Iterator<Item = (f64, f64)> {
        let (swing, bend, curl) = (PI64 * self.turn, self.bend[0], self.curl);
        // It rolls over as it passes upright: always away from the pages beneath.
        let away = 1.0 - 2.0 * smooth(0.42, 0.58, self.turn);
        (0..SEGMENTS).scan((0.0, 0.0), move |at, k| {
            let s = (k as f64 + 0.5) / SEGMENTS as f64;
            let angle = (swing + bend * s * s + away * curl * ((s - FOLD) / (1.0 - FOLD)).max(0.0)).clamp(0.0, PI64);
            *at = (at.0 + angle.cos() / SEGMENTS as f64, at.1 + angle.sin() / SEGMENTS as f64);
            Some(*at)
        })
    }

    /// Goes on for this long. False when it lies, or nothing of it is left on the page.
    pub fn advance(&mut self, seconds: f32) -> bool {
        let mut left = f64::from(seconds).clamp(0.0, 0.25);
        while left > 1e-9 && self.phase != Phase::Done {
            let step = left.min(1.0 / 60.0);
            self.step(step);
            left -= step;
        }
        self.phase != Phase::Done && (!self.leaves || self.seen().1)
    }

    fn step(&mut self, dt: f64) {
        let mut held = None;
        let landed = if self.phase == Phase::Alone {
            self.age += dt;
            let part = (self.age / TAP).min(1.0);
            self.turn = 0.5 - 0.5 * (PI64 * part).cos();
            self.curl = CURL[0] * (PI64 * (part / 0.66).min(1.0)).sin().max(0.0).powf(0.8) * (1.0 - part).powf(0.7);
            // The hand lifts the corner, so the edge leads; then the sheet falls and the edge trails.
            held = (part < TAP_HELD).then(|| LEAD[0] * (2.0 * PI64 * part).sin() * (1.0 - 0.35 * part));
            part >= 1.0
        } else {
            self.fall(dt);
            let landed = self.turn == self.goal;
            self.curl *= (-dt * if landed { 30.0 } else { 7.0 }).exp();
            landed
        };
        self.flex(dt, held);
        if landed {
            self.rested += dt;
            if self.bend[0].abs() < 0.01 && self.bend[1].abs() < 0.3 && self.curl < 0.02 || self.rested > 0.4 {
                (self.phase, self.bend[0], self.curl) = (Phase::Done, 0.0, 0.0);
            }
        }
        self.build(dt);
    }

    /// Falls to the page as a spring that doesn't swing, aimed a little past it so that it lands with speed.
    fn fall(&mut self, dt: f64) {
        let target = self.goal + if self.goal > 0.0 { 0.08 } else { -0.08 };
        let omega = 2.0 / 0.14;
        let x = omega * dt;
        let decay = 1.0 / (1.0 + x + 0.48 * x * x + 0.235 * x * x * x);
        let change = self.turn - target;
        let pulled = (self.pace + omega * change) * dt;
        self.turn = (target + (change + pulled) * decay).clamp(0.0, 1.0);
        self.pace = if self.turn == 0.0 || self.turn == 1.0 { 0.0 } else { (self.pace - omega * pulled) * decay };
    }

    /// Moves the free edge: where the hand has it, or as a spring on the swing.
    fn flex(&mut self, dt: f64, held: Option<f64>) {
        let swing = PI64 * self.turn;
        let speed = (swing - self.swing[0]) / dt;
        self.swing[2] += ((speed - self.swing[1]) / dt - self.swing[2]) * (1.0 - (-dt / 0.012).exp());
        (self.swing[0], self.swing[1]) = (swing, speed);
        let [bend, fast] = &mut self.bend;
        if let Some(held) = held {
            (*fast, *bend) = ((held - *bend) / dt, held);
            return;
        }
        let push = MOST_PUSH * ((INERTIA * self.swing[2] + AIR * speed) / MOST_PUSH).tanh();
        let rest = -push - WEIGHT * swing.cos();
        let steps = (dt * 240.0).ceil();
        let h = dt / steps;
        for _ in 0..steps as usize {
            *fast += (SPRING[0] * SPRING[0] * (rest - *bend) - 2.0 * SPRING[1] * SPRING[0] * *fast) * h;
            *bend += *fast * h;
            if swing + *bend < 0.0 {
                *bend = -swing;
                *fast *= if *fast < 0.0 { -BOUNCE } else { 1.0 };
            } else if swing + *bend > PI64 {
                *bend = PI64 - swing;
                *fast *= if *fast > 0.0 { -BOUNCE } else { 1.0 };
            }
        }
    }

    fn build(&mut self, dt: f64) {
        let was = self.profile;
        self.lift = 0.0;
        let points: Vec<(f64, f64)> = self.shape().collect();
        for (i, (x, z)) in std::iter::once((0.0, 0.0)).chain(points).enumerate() {
            (self.profile[i][0], self.profile[i][1]) = (x, z);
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
        let curvature = (self.bend[0].abs() + self.curl).min(MAX_BEND);
        self.flattening = per_second(self.curvature - curvature).max(0.0);
        self.curvature = curvature;
        self.speed = per_second(speeds) / POINTS as f64;
        self.edge_speed = per_second(self.profile[SEGMENTS][0] - was[SEGMENTS][0]);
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

    /// The same as `draw` in triangles, the later ones over the others; and where the shadow is, how wide, and how strong.
    pub fn flipped(&self, mirrored: bool) -> (Vec<Corner>, [f32; 3]) {
        let seen = self.seen().0;
        let place = |x: f32| if mirrored { 1.0 - x } else { x };
        let all = |[a, b, c, d]: [Corner; 4]| [a, b, c, c, b, d];
        let mut parts: Vec<usize> = (0..SEGMENTS).filter(|&k| (seen.points[k + 1][0] - seen.points[k][0]).abs() >= 0.000001).collect();
        parts.sort_by(|&a, &b| (seen.points[a][1] + seen.points[a + 1][1]).total_cmp(&(seen.points[b][1] + seen.points[b + 1][1])));
        let shadow = seen.shadow.map(|v| v as f32);
        let under = [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0], [1.0, 1.0]].map(|[x, y]| [place(x), y, 1.0, x, y, 0.0, 0.0, 4.0]);
        let mut out = if shadow[2] > 0.0 { all(under).to_vec() } else { Vec::new() };
        for k in parts {
            let kind = if seen.points[k + 1][0] > seen.points[k][0] { 2.0 } else { 3.0 };
            out.extend(all([(k, 0.0), (k + 1, 0.0), (k, 1.0), (k + 1, 1.0)].map(|(i, v): (usize, f32)| {
                let [x, depth, upright] = seen.points[i];
                let near = nearer(depth.into()) as f32;
                [place(x), 0.5 + (v - 0.5) * near, 1.0 / near, i as f32 / SEGMENTS as f32, v, upright, 0.0, kind]
            })));
        }
        (out, shadow)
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
                assert!(seen.points[i].iter().zip(want).all(|(a, b)| (a - b).abs() < 0.0006), "{i}: {:?}, not {want:?}", seen.points[i]);
            }
            assert!(seen.shadow.iter().zip(shadow).all(|(a, b)| (a - b).abs() < 0.0006), "{:?}", seen.shadow);
        };
        // By itself, on and back: at some frames, and how many there are.
        let runs = |mut flip: Flip, then: &[(usize, [[f32; 3]; 3], [f64; 3])], ends: usize| {
            for frame in 1.. {
                let over = !flip.advance(1.0 / 60.0);
                then.iter().filter(|t| t.0 == frame).for_each(|t| check(&flip, t.1, t.2));
                if over {
                    return assert_eq!(frame, ends);
                }
            }
        };
        runs(Flip::new(false), &[
            (1, [[0.3124, 0.0021, 0.9999], [0.6252, 0.009, 0.9994], [1.0033, 0.0545, 0.9737]], [1.0033, 0.0553, 0.0396]),
            (12, [[0.2513, 0.1705, 0.8203], [0.5067, 0.365, 0.7302], [0.6694, 0.6962, -0.153]], [0.6729, 0.1488, 0.1666]),
        ], 24);
        runs(Flip::new(true), &[(6, [[0.2072, 0.2187, -0.7009], [0.4252, 0.4496, -0.6378], [0.6827, 0.7566, -0.4961]], [0.6827, 0.143, 0.1399])], 21);
        // Held by a finger, a while after it was let go of, and how many frames until it is over.
        let held = |back: bool, across: f32, parts: &[f32], on: bool, rests: f32, first: ([[f32; 3]; 3], [f64; 3]), then: &[(usize, [[f32; 3]; 3], [f64; 3])], ends: usize| {
            let mut flip = Flip::hold(back, across);
            parts.iter().for_each(|&part| flip.pull(part, 1.0 / 60.0));
            check(&flip, first.0, first.1);
            flip.let_go(on, rests);
            runs(flip, then, ends);
        };
        held(false, 0.9, &[0.1, 0.2, 0.3], true, 0.01, ([[0.223, 0.2036, 0.7475], [0.4592, 0.4189, 0.6946], [0.5855, 0.7564, -0.2788]], [0.6001, 0.155, 0.1305]),
            &[(5, [[-0.0861, 0.3098, -0.0998], [-0.1545, 0.6218, 0.0384], [-0.0678, 0.9676, 0.6483]], [0.0, 0.1771, 0.1946])], 6);
        held(false, 0.9, &[0.3, 0.6, 0.95], false, 0.02, ([[0.0443, 0.3024, 0.23], [0.0714, 0.6093, 0.1293], [-0.1603, 0.921, -0.9127]], [0.0721, 0.1791, 0.0111]),
            &[(5, [[0.1289, 0.2718, 0.461], [0.2412, 0.5586, 0.3087], [0.1622, 0.9155, -0.5805]], [0.266, 0.1794, 0.3326])], 20);
        held(false, 0.2, &[0.05, 0.1], false, 0.1, ([[0.3125, 0.0, 1.0], [0.625, 0.0, 1.0], [1.0, 0.0, 1.0]], [1.0, 0.045, 0.018]), &[], 1);
        let lifted = ([[0.0702, 0.2954, -0.3466], [0.1754, 0.5835, -0.4361], [0.1805, 0.9422, 0.3793]], [0.2345, 0.1865, 0.1683]);
        held(true, 0.0, &[0.2, 0.4], false, 0.01, lifted, &[(5, [[-0.1036, 0.3072, 0.1476], [-0.1871, 0.6184, -0.0148], [-0.0731, 0.9492, -0.779]], [0.0, 0.1799, 0.2798])], 6);
        held(true, 0.0, &[0.2, 0.4], true, 0.01, lifted, &[(5, [[0.253, 0.1682, -0.8336], [0.5195, 0.3495, -0.7888], [0.7611, 0.654, -0.1736]], [0.7611, 0.1374, 0.1486])], 17);

        // How high it is lifted at most, and where its highest point is seen to be.
        for (progress, spread, high) in [(0.3, false, 252.46), (0.8, false, 290.86), (0.5, true, 106.54)] {
            let most = strips((600.0, 800.0), (600.0, 800.0), progress, spread).iter().flat_map(|s| {
                s.points.iter().map(|p| { let at = |k: usize| s.planes[k][0] + s.planes[k][1] * p[0] + s.planes[k][2] * p[1]; at(4) / at(0) })
            }).fold(0.0, f32::max);
            assert!((most - high).abs() < 0.5, "{progress}: {most}, not {high}");
        }

        // In triangles it is in the same places as in pixels.
        let on = |corners: &[Corner], x: f32, y: f32| corners.as_chunks::<3>().0.iter().rev().find_map(|t| {
            let side = |a: &Corner, b: &Corner| (b[0] - a[0]) * (y - a[1]) - (b[1] - a[1]) * (x - a[0]);
            let [a, b, c] = [side(&t[1], &t[2]), side(&t[2], &t[0]), side(&t[0], &t[1])];
            let within = [a, b, c].iter().all(|v| *v >= 0.0) || [a, b, c].iter().all(|v| *v <= 0.0);
            let (a, b, c) = (a * t[0][2], b * t[1][2], c * t[2][2]);
            within.then(|| ((a * t[0][3] + b * t[1][3] + c * t[2][3]) / (a + b + c), t[0][7]))
        });
        let mut ruler = Sheet::new(200, 100, [0, 0, 0]);
        ruler.pixels.as_chunks_mut::<4>().0.iter_mut().enumerate().for_each(|(i, p)| p[0] = (i % 200) as u8);
        let mut flip = Flip::new(false);
        (0..9).for_each(|_| drop(flip.advance(1.0 / 60.0)));
        let curls = (curl(&ruler, &ruler, (200.0, 100.0), 0.4, false), curled((200.0, 100.0), 0.4, false, false), [0.0, 1.0]);
        let flips = (flip.draw(&ruler), flip.flipped(false).0, [2.0, 3.0]);
        for (pixels, corners, [front, _]) in [curls, flips] {
            let mut fronts = 0;
            for x in (3..200).step_by(7) {
                let p = &pixels[(50 * 200 + x) * 4..][..4];
                match on(&corners, (x as f32 + 0.5) / 200.0, 0.505) {
                    Some((u, kind)) if kind == front => {
                        fronts += 1;
                        assert!(p[3] == 255 && (u * 200.0 - 0.5 - f32::from(p[0])).abs() < 40.0, "{x}: {u} {p:?}");
                    }
                    Some((_, 4.0)) | None => assert!(p[3] < 255, "{x}: {p:?}"),
                    Some(_) => assert!(p[3] == 255, "{x}: {p:?}"),
                }
            }
            assert!(fronts > 5, "{fronts}");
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
