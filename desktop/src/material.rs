//! Material 3 Expressive: the look of Android's own apps, in the colors of what the reader has around them: their
//! wallpaper, or the cover of the book. The colors are made as Material's own library makes them (its schemes of 2025),
//! and sizes, shapes, springs and roles are the tokens of Compose's `androidx.compose.material3`.

use crate::{Readest, device, mods::{Source, Style, eyes, mods}, motion::Glide, theme::{Theme, hsla}};
use gpui::{App, AsyncApp, Bounds, Hsla, InteractiveElement, IntoElement, PathBuilder, Pixels, StatefulInteractiveElement, Styled, Window, canvas, fill, point, px, size};
use material_colors::{color::Rgb, hct::Hct, dynamic_color::{DynamicScheme, Platform, SpecVersion, Variant}, image::extract_color};
use std::{cell::{Cell, RefCell}, collections::HashMap, f32::consts::TAU, path::{Path, PathBuf}, sync::LazyLock};

/// What each thing is drawn in; the rest are the theme's.
#[derive(Clone, Copy, PartialEq)]
pub struct Material {
    pub on_primary: Hsla,
    /// Behind what is picked, and what is on that.
    pub picked: Hsla,
    pub on_picked: Hsla,
    pub menu: Hsla,
    pub bar: Hsla,
    pub card: Hsla,
    pub outline: Hsla,
    /// What counts most over a page, and what is on that.
    pub strong: Hsla,
    pub on_strong: Hsla,
    /// A field to search in, and what else lies above a bar.
    pub high: Hsla,
}

/// The color it all comes from, or a theme's three; whether it is dark, how lively and in how much contrast it is, and what
/// that makes.
type Made = (([u32; 3], bool, Style, u32), [Hsla; 16]);

thread_local! {
    /// What is known of pictures: none for one that says nothing.
    static SEEN: RefCell<HashMap<PathBuf, Option<u32>>> = RefCell::default();
    /// The wallpaper, or the color that the system says.
    static AROUND: RefCell<(Option<PathBuf>, Option<u32>)> = RefCell::default();
    /// What the window that is drawn goes by.
    static SEED: Cell<Option<u32>> = const { Cell::new(None) };
    static MADE: Cell<Option<Made>> = const { Cell::new(None) };
}

/// The reader may have another wallpaper now.
pub fn look_around() {
    if !mods().material {
        return;
    }
    let paper = device::wallpaper();
    AROUND.with_borrow_mut(|around| {
        if let Some(paper) = paper.as_ref().filter(|p| around.0.as_ref() != Some(p)) {
            SEEN.with_borrow_mut(|seen| seen.remove(paper));
        }
        *around = (paper, device::accent());
    });
}

/// Before a window is drawn that has this book open.
pub fn seek(cover: Option<PathBuf>, cx: &mut App) {
    let from = mods().material_from;
    let (paper, accent) = AROUND.with_borrow(Clone::clone);
    let picture = match from {
        Source::Cover => cover.or(paper),
        Source::System => paper,
        Source::Theme => None,
    };
    let Some(picture) = picture else { return SEED.set(accent.filter(|_| from != Source::Theme)) };
    if let Some(said) = SEEN.with_borrow(|seen| seen.get(&picture).copied()) {
        return SEED.set(said.or(accent));
    }
    // Until it is known all stays as it was.
    SEEN.with_borrow_mut(|seen| seen.insert(picture.clone(), SEED.get()));
    cx.spawn(async move |cx: &mut AsyncApp| {
        let path = picture.clone();
        let found = cx.background_executor().spawn(async move { color_of(&path) }).await;
        SEEN.with_borrow_mut(|seen| seen.insert(picture, found));
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

/// The color that most says what a picture is like.
fn color_of(picture: &Path) -> Option<u32> {
    let small = readest_core::picture(&std::fs::read(picture).ok()?)?.thumbnail(128, 128).to_rgb8();
    let c = extract_color(&small.pixels().map(|p| Rgb::new(p[0], p[1], p[2])).collect::<Vec<_>>());
    Some(u32::from_be_bytes([0, c.red, c.green, c.blue]))
}

fn hct(color: u32) -> Hct {
    let [_, r, g, b] = color.to_be_bytes();
    Hct::new(Rgb::new(r, g, b))
}

/// Which of a theme's page, text and accent says what it is like: the first that isn't gray. An accent is often of another
/// color than all the rest, and Material goes by the hue only.
fn telling(colors: [u32; 3]) -> u32 {
    colors.into_iter().find(|c| hct(*c).get_chroma() >= 5.).unwrap_or(colors[2])
}

fn make(seed: u32, dark: bool, style: Style, contrast: f32, spec: SpecVersion) -> [Hsla; 16] {
    let variant = match style { Style::Tonal => Variant::TonalSpot, Style::Vibrant => Variant::Vibrant, Style::Expressive => Variant::Expressive, Style::Neutral => Variant::Neutral };
    let s = DynamicScheme::from_spec(hct(seed), variant, dark, Some(contrast.into()), Platform::Phone, spec);
    [
        // The page's, panels', and controls' shades, text and quieter text, and what is pressed.
        s.surface(), s.surface_container(), s.surface_container_highest(), s.on_surface(), s.on_surface_variant(), s.primary(),
        s.on_primary(), s.secondary_container(), s.on_secondary_container(), s.surface_container_low(), s.surface_container(), s.surface_bright(), s.outline(),
        s.primary_container(), s.on_primary_container(), s.surface_container_high(),
    ].map(|c| hsla(u32::from_be_bytes([0, c.red, c.green, c.blue])))
}

impl Theme {
    /// This one in Material's colors, if the reader wants that.
    pub fn in_material(self) -> Self {
        if !mods().material || self.eink {
            return self;
        }
        let from = SEED.get().map_or([self.paper, self.ink, self.link], |c| [c; 3]);
        let (style, contrast) = (mods().material_style, eyes().0);
        let of = (from, self.dark, style, contrast.to_bits());
        let all = match MADE.get() {
            Some((was, all)) if was == of => all,
            _ => make(telling(from), self.dark, style, contrast, SpecVersion::Spec2025),
        };
        MADE.set(Some((of, all)));
        let [base100, base200, base300, text, quiet, primary, on_primary, picked, on_picked, menu, bar, card, outline, strong, on_strong, high] = all;
        Self { base100, solid: base100, base200, base300, text, quiet, primary, material: Some(Material { on_primary, picked, on_picked, menu, bar, card, outline, strong, on_strong, high }), ..self }
    }
}

/// Whether the library is as Material's expressive apps have theirs.
pub fn library(t: &Theme) -> bool {
    mods().material_library && t.material.is_some()
}

impl Readest {
    /// Whose cover it is that colors may come from.
    pub fn seek_colors(&self, cx: &mut App) {
        if mods().material {
            let cover = self.reader.as_ref().map(|r| readest_core::library::lock(&self.library).cover_path(&r.book.hash)).filter(|c| c.exists());
            seek(cover, cx);
        }
    }
}

pub fn between(a: Hsla, b: Hsla, part: f32) -> Hsla {
    let (a, b) = (gpui::Rgba::from(a), gpui::Rgba::from(b));
    let part = part.clamp(0., 1.);
    let mix = |a: f32, b: f32| a + (b - a) * part;
    gpui::Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: mix(a.a, b.a) }.into()
}

/// A switch as wide as `b`, whose handle is this far over, and has this much of its other color.
pub fn paint_switch(b: Bounds<Pixels>, (at, strong): (f32, f32), t: &Theme, m: &Material, window: &mut Window) {
    // 52 x 32, with a handle of 24 that has a sign on it, and is larger on its way.
    let scale = f32::from(b.size.height) / 32.;
    let round = b.size.height / 2.;
    window.paint_quad(fill(b, between(t.base300, t.primary, strong)).corner_radii(round).border_widths(px(2. * scale)).border_color(between(m.outline, t.primary, strong)));
    let handle = px((24. + 4. * (4. * at * (1. - at)).clamp(0., 1.)) * scale);
    let middle = point(b.left() + round + (b.size.width - round * 2.) * at.clamp(-0.05, 1.05), b.center().y);
    window.paint_quad(fill(Bounds::centered_at(middle, size(handle, handle)), between(m.outline, m.on_primary, strong)).corner_radii(handle / 2.));
    // A cross, or a check: of 16.
    let cross: &[[(f32, f32); 2]] = &[[(-4., -4.), (4., 4.)], [(4., -4.), (-4., 4.)]];
    let check: &[[(f32, f32); 2]] = &[[(-5., 0.2), (-1.8, 3.5)], [(-1.8, 3.5), (5.2, -3.8)]];
    for (sign, color, seen) in [(cross, t.base300, 1. - 2. * strong), (check, t.primary, 2. * strong - 1.)] {
        if seen > 0. {
            for ends in sign {
                line(ends.iter().map(|p| middle + point(px(p.0 * scale), px(p.1 * scale))), 1.8 * scale, color.opacity(seen), window);
            }
        }
    }
}

fn line(points: impl Iterator<Item = gpui::Point<Pixels>>, wide: f32, color: Hsla, window: &mut Window) {
    let mut line = PathBuilder::stroke(px(wide)).with_style(gpui::PathStyle::Stroke(gpui::StrokeOptions {
        line_width: px(wide).into(), line_cap: gpui::LineCap::Round, line_join: gpui::LineJoin::Round, ..Default::default()
    }));
    for (i, p) in points.enumerate() {
        if i == 0 { line.move_to(p) } else { line.line_to(p) }
    }
    if let Ok(line) = line.build() {
        window.paint_path(line, color);
    }
}

/// A slider in all of `b`: a track of 16 with corners of 8, or of 40 with corners of 12; a handle of 4 across it with room
/// around that, which is half as wide while it is held; and a dot where it ends.
pub fn paint_slider(b: Bounds<Pixels>, part: f32, held: bool, t: &Theme, m: &Material, window: &mut Window) {
    let (high, round) = if b.size.height > px(40.) { (b.size.height - px(4.), 12.) } else { (px(16.).min(b.size.height), 8.) };
    let (gap, middle) = (px(6.), b.center().y);
    let x = b.left() + px(2.) + (b.size.width - px(4.)) * part.clamp(0., 1.);
    let mut track = |from: Pixels, to: Pixels, color: Hsla, [first, last]: [f32; 2]| {
        if to - from > px(1.) {
            let r = |r: f32| px(r).min((to - from) / 2.);
            let radii = gpui::Corners { top_left: r(first), bottom_left: r(first), top_right: r(last), bottom_right: r(last) };
            window.paint_quad(fill(Bounds::new(point(from, middle - high / 2.), size(to - from, high)), color).corner_radii(radii));
        }
    };
    track(b.left(), x - gap, t.primary, [round, 2.]);
    track(x + gap, b.right(), m.picked, [2., round]);
    if b.right() - x > gap + high {
        window.paint_quad(fill(Bounds::centered_at(point(b.right() - px(8.), middle), size(px(4.), px(4.))), t.primary).corner_radii(px(2.)));
    }
    window.paint_quad(fill(Bounds::centered_at(point(x, middle), size(px(if held { 2. } else { 4. }), b.size.height)), t.primary).corner_radii(px(2.)));
}

/// How far something is on Material's default spring for what moves slowly, so many seconds after it began.
fn sprung(past: f32) -> f32 {
    // Damping 0.6, stiffness 200: as its loading indicator has it.
    1. - (-8.485 * past).exp() * ((11.314 * past).cos() + 0.75 * (11.314 * past).sin())
}

/// A bar for work on its way, 10 high: what is done is a wave of 40 by 3 that runs, and is straight at its beginning and end.
pub fn wavy(id: &'static str, part: f32, t: &Theme, m: &Material) -> impl IntoElement + use<> {
    let (color, track) = (t.primary, m.picked);
    canvas(|_, _, _| (), move |b, _, window, cx| {
        let state = window.use_keyed_state(id, cx, |_, _| (Glide::at(part), Glide::at(0.)));
        let high = if part > 0.1 && part < 0.95 { 1. } else { 0. };
        let (at, high) = if cx.reduce_motion() {
            (part, 0.)
        } else {
            let lasts = if crate::motion::redux().is_some() { 450. } else { 300. };
            let ((at, moves), (high, waves)) = state.update(cx, |(at, h), _| (at.go(part, lasts, crate::motion::TAILWIND), h.go(high, 500., (0.2, 0., 0., 1.))));
            if moves || waves || high > 0. { window.request_animation_frame(); }
            (at, high)
        };
        let run = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs_f64().fract() as f32;
        let (left, wide, middle) = (f32::from(b.left()) + 2., f32::from(b.size.width) - 4., b.center().y);
        let end = wide * at.clamp(0., 1.);
        if at > 0. {
            let steps = (end / 2.).ceil().max(1.) as usize;
            line((0..=steps).map(|i| {
                let x = end * i as f32 / steps as f32;
                point(px(left + x), middle + px(3. * high * ((x / 40. - run) * TAU).sin()))
            }), 4., color, window);
        }
        let from = if at > 0. { end + 8. } else { 0. };
        if from < wide {
            line([from, wide].map(|x| point(px(left + x), middle)).into_iter(), 4., track, window);
            window.paint_quad(fill(Bounds::centered_at(point(px(left + wide), middle), size(px(4.), px(4.))), color).corner_radii(px(2.)));
        }
    }).w_full().h(px(10.))
}

/// How far the edge of each of the loading indicator's shapes is from its middle, all around.
static SHAPES: LazyLock<Vec<[f32; 90]>> = LazyLock::new(|| {
    // Corners (x, y, radius) in a box of 1, how often they are repeated around its middle, and whether each second time
    // is the other way round: those of `MaterialShapes.kt`.
    let star = |n: usize, r: f32| (vec![(1., 0.5, r), (0.5 + 0.4 * (TAU / (2 * n) as f32).cos(), 0.5 + 0.4 * (TAU / (2 * n) as f32).sin(), r)], n, false);
    let corners: [(Vec<(f32, f32, f32)>, usize, bool); 6] = [
        (vec![(0.193, 0.277, 0.053), (0.176, 0.055, 0.053)], 10, false),
        star(9, 0.25),
        (vec![(0.5, -0.009, 0.172), (1.03, 0.365, 0.164), (0.828, 0.97, 0.169)], 1, true),
        (vec![(0.961, 0.039, 0.426), (1.001, 0.428, 0.), (1., 0.609, 1.)], 2, true),
        star(8, 0.075),
        (vec![(1.237, 1.236, 0.258), (0.5, 0.918, 0.233)], 4, false),
    ];
    let mut all: Vec<_> = corners.into_iter().map(|(some, reps, mirrored)| {
        let polar: Vec<_> = some.iter().map(|&(x, y, r)| ((y - 0.5).atan2(x - 0.5), (x - 0.5).hypot(y - 0.5), r)).collect();
        let times = if mirrored { reps * 2 } else { reps };
        let (each, last) = (TAU / times as f32, polar.len() - 1);
        let points: Vec<_> = (0..times).flat_map(|n| (0..=last).map(move |i| (n, i))).filter_map(|(n, i)| {
            let turned = mirrored && n % 2 == 1;
            let of = polar[if turned { last - i } else { i }];
            let at = each * n as f32 + if turned { each - of.0 + 2. * polar[0].0 } else { of.0 };
            (!turned || i < last).then(|| (of.1 * at.cos(), of.1 * at.sin(), of.2))
        }).collect();
        around(&points)
    }).collect();
    // An oval of 1 by 0.64, turned back by an eighth.
    all.push(std::array::from_fn(|i| {
        let a = i as f32 / 90. * TAU + TAU / 8.;
        0.5 / (a.cos().powi(2) + (a.sin() / 0.64).powi(2)).sqrt()
    }));
    // As large as the place for it allows.
    for shape in &mut all {
        let most = shape.iter().copied().fold(0., f32::max);
        shape.iter_mut().for_each(|r| *r /= most);
    }
    all
});

/// The edge of such corners, rounded, by its angle.
fn around(points: &[(f32, f32, f32)]) -> [f32; 90] {
    let n = points.len();
    let to = |p: (f32, f32, f32), q: (f32, f32, f32)| {
        let (x, y) = (q.0 - p.0, q.1 - p.1);
        let long = x.hypot(y).max(1e-6);
        (x / long, y / long, long)
    };
    // To each side's end, half the angle between them, and how far from the corner its circle would touch both.
    let corners: Vec<_> = (0..n).map(|i| {
        let (a, b) = (to(points[i], points[(i + n - 1) % n]), to(points[i], points[(i + 1) % n]));
        let half = ((a.0 * b.0 + a.1 * b.1).clamp(-1., 1.).acos() / 2.).max(1e-3);
        (a, b, half, points[i].2 / half.tan())
    }).collect();
    let mut edge = Vec::new();
    for i in 0..n {
        let ((a, b, half, cut), p) = (corners[i], points[i]);
        // Two on one side share it as they need it.
        let share = |other: f32, long: f32| if cut + other > long { long / (cut + other) } else { 1. };
        let cut = cut * share(corners[(i + n - 1) % n].3, a.2).min(share(corners[(i + 1) % n].3, b.2));
        let (round, far) = (cut * half.tan(), cut / half.cos());
        let way = to((0., 0., 0.), (a.0 + b.0, a.1 + b.1, 0.));
        let middle = (p.0 + way.0 * far, p.1 + way.1 * far);
        for k in 0..=12 {
            let k = k as f32 / 12.;
            let side = |a: f32, b: f32, p: f32, m: f32| p + cut * (a * (1. - k) + b * k) - m;
            let on = to((0., 0., 0.), (side(a.0, b.0, p.0, middle.0), side(a.1, b.1, p.1, middle.1), 0.));
            edge.push((middle.0 + on.0 * round, middle.1 + on.1 * round));
        }
    }
    std::array::from_fn(|i| {
        let (y, x) = (i as f32 / 90. * TAU).sin_cos();
        // Where a line from the middle meets it.
        (0..edge.len()).filter_map(|k| {
            let (a, b) = (edge[k], edge[(k + 1) % edge.len()]);
            let (dx, dy) = (b.0 - a.0, b.1 - a.1);
            let across = x * dy - y * dx;
            let (far, on) = ((a.0 * dy - a.1 * dx) / across, (a.0 * y - a.1 * x) / across);
            (across.abs() > 1e-9 && far > 0. && (-1e-3..=1.001).contains(&on)).then_some(far)
        }).fold(0., f32::max)
    })
}

/// Material's loading indicator: seven shapes that turn into one another, each in 650 ms, while all goes round in 4666.
pub fn paint_loading(b: Bounds<Pixels>, color: Hsla, window: &mut Window) {
    let past = std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs_f64();
    let (step, since) = ((past / 0.65) as usize, (past / 0.65).fract() as f32 * 0.65);
    let far = sprung(since);
    let (from, to) = (&SHAPES[step % SHAPES.len()], &SHAPES[(step + 1) % SHAPES.len()]);
    let turn = ((step % 4) as f32 + far) * TAU / 4. + (past / 4.666).fract() as f32 * TAU;
    let (middle, half) = (b.center(), f32::from(b.size.width.min(b.size.height)) / 2.);
    let mut path = PathBuilder::fill();
    for i in 0..90 {
        let (r, a) = (half * (from[i] + (to[i] - from[i]) * far), i as f32 / 90. * TAU + turn);
        let at = middle + point(px(r * a.cos()), px(r * a.sin()));
        if i == 0 { path.move_to(at) } else { path.line_to(at) }
    }
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

pub trait Shaped: Styled + InteractiveElement + StatefulInteractiveElement + Sized {
    /// Round, and squarer while it is pressed.
    fn morphs(self, t: &Theme) -> Self {
        if t.material.is_some() { self.rounded_full().active(|s| s.rounded(px(8.))) } else { self }
    }
}

impl<T: Styled + InteractiveElement + StatefulInteractiveElement> Shaped for T {}

#[test]
fn colors_are_those_of_materials_own_library() {
    // Its baseline: the seed 0x6750A4 makes these, by its theme builder.
    let light = make(0x6750a4, false, Style::Tonal, 0., SpecVersion::Spec2021);
    let of = |c: Hsla| {
        let c = gpui::Rgba::from(c);
        [c.r, c.g, c.b].map(|v| (v * 255.).round() as i32)
    };
    for (got, want) in [(light[5], [0x65, 0x55, 0x8f]), (light[7], [0xe8, 0xde, 0xf8]), (light[0], [0xfe, 0xf7, 0xff]), (light[3], [0x1d, 0x1b, 0x20])] {
        assert!(of(got).iter().zip(want).all(|(a, b)| (a - b).abs() <= 1), "{:?} {want:?}", of(got));
    }
}

#[test]
fn a_theme_says_what_it_is_like() {
    let of = |name: &str, dark: bool| {
        let (light, night) = crate::theme::colors(name, &[]);
        let (ink, paper, link) = if dark { night } else { light };
        (telling([paper, ink, link]), (ink, paper, link))
    };
    // By its page; by its text on a page that is gray or white; and by its accent if there is no other color.
    for (name, dark) in [("sepia", false), ("sepia", true), ("grass", false), ("cherry", true), ("sky", true), ("solarized", true), ("nord", false)] {
        let (said, (_, paper, _)) = of(name, dark);
        assert_eq!(said, paper, "{name}");
    }
    for (name, dark) in [("gruvbox", true), ("sunset", false)] {
        let (said, (ink, ..)) = of(name, dark);
        assert_eq!(said, ink, "{name}");
    }
    for name in ["default", "gray", "contrast"] {
        for dark in [false, true] {
            let (said, (.., link)) = of(name, dark);
            assert_eq!(said, link, "{name}");
        }
    }
}

#[test]
fn loading_shapes_go_round_their_middle() {
    // How near the edge of each comes, as it is for the corners and roundings of Google's.
    let least: Vec<f32> = SHAPES.iter().map(|s| s.iter().copied().fold(1., f32::min)).collect();
    for (least, want) in least.iter().zip([0.79, 0.91, 0.78, 0.82, 0.85, 0.73, 0.64]) {
        assert!((least - want).abs() < 0.02, "{least} {want}");
    }
}
