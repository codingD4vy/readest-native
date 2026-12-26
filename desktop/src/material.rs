//! Material You: the look of Android's own apps, in the colors of what the reader has around them: their wallpaper, or
//! the cover of the book. The colors are made as Material's own library makes them (its tonal spot scheme, 2021), and
//! sizes and roles are its tokens.

use crate::{Readest, device, mods::{Source, mods}, theme::{Theme, hsla}};
use gpui::{App, AsyncApp, Bounds, Hsla, Pixels, Window, fill, point, px, size};
use material_colors::{color::Rgb, hct::Hct, image::extract_color, palette::TonalPalette};
use std::{cell::{Cell, RefCell}, collections::HashMap, path::{Path, PathBuf}};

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
}

/// The color it all comes from, whether it is dark, and what that makes.
type Made = (u32, bool, [Hsla; 13]);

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

fn make(seed: u32, dark: bool) -> [Hsla; 13] {
    let [_, r, g, b] = seed.to_be_bytes();
    let hue = Hct::new(Rgb::new(r, g, b)).get_hue();
    let of = |chroma: f64| TonalPalette::of(hue, chroma);
    let (primary, secondary, neutral, variant) = (of(36.), of(16.), of(6.), of(8.));
    let tone = |p: &TonalPalette, tones: [i32; 2]| {
        let c = p.tone(tones[dark as usize]);
        hsla(u32::from_be_bytes([0, c.red, c.green, c.blue]))
    };
    [
        // The page's, panels', and controls' shades, text and quieter text, and what is pressed.
        tone(&neutral, [98, 12]), tone(&neutral, [94, 6]), tone(&neutral, [90, 22]), tone(&neutral, [10, 90]), tone(&variant, [30, 80]), tone(&primary, [40, 80]),
        tone(&primary, [100, 20]), tone(&secondary, [90, 30]), tone(&secondary, [10, 90]), tone(&neutral, [98, 17]), tone(&neutral, [94, 12]), tone(&neutral, [98, 17]), tone(&variant, [50, 60]),
    ]
}

impl Theme {
    /// This one in Material's colors, if the reader wants that.
    pub fn in_material(self) -> Self {
        if !mods().material || self.eink {
            return self;
        }
        let seed = SEED.get().unwrap_or(self.link);
        let all = match MADE.get() {
            Some((of, dark, all)) if of == seed && dark == self.dark => all,
            _ => make(seed, self.dark),
        };
        MADE.set(Some((seed, self.dark, all)));
        let [base100, base200, base300, text, quiet, primary, on_primary, picked, on_picked, menu, bar, card, outline] = all;
        Self { base100, solid: base100, base200, base300, text, quiet, primary, material: Some(Material { on_primary, picked, on_picked, menu, bar, card, outline }), ..self }
    }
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

fn between(a: Hsla, b: Hsla, part: f32) -> Hsla {
    let (a, b) = (gpui::Rgba::from(a), gpui::Rgba::from(b));
    let part = part.clamp(0., 1.);
    let mix = |a: f32, b: f32| a + (b - a) * part;
    gpui::Rgba { r: mix(a.r, b.r), g: mix(a.g, b.g), b: mix(a.b, b.b), a: mix(a.a, b.a) }.into()
}

/// A switch as wide as `b`, whose handle is this far over, and has this much of its other color.
pub fn paint_switch(b: Bounds<Pixels>, (at, strong): (f32, f32), t: &Theme, m: &Material, window: &mut Window) {
    // 52 x 32, with a handle of 16 or 24.
    let scale = f32::from(b.size.height) / 32.;
    let round = b.size.height / 2.;
    window.paint_quad(fill(b, between(t.base300, t.primary, strong)).corner_radii(round).border_widths(px(2. * scale)).border_color(between(m.outline, t.primary, strong)));
    let handle = px((16. + 8. * at.clamp(0., 1.1)) * scale);
    let middle = point(b.left() + round + (b.size.width - round * 2.) * at.clamp(-0.05, 1.05), b.center().y);
    window.paint_quad(fill(Bounds::centered_at(middle, size(handle, handle)), between(m.outline, m.on_primary, strong)).corner_radii(handle / 2.));
}

/// A slider in all of `b`: a track of 16, a handle of 4 across it with room around that, and a dot where it ends.
pub fn paint_slider(b: Bounds<Pixels>, part: f32, t: &Theme, m: &Material, window: &mut Window) {
    let (high, gap, middle) = (px(16.).min(b.size.height), px(6.), b.center().y);
    let x = b.left() + px(2.) + (b.size.width - px(4.)) * part.clamp(0., 1.);
    let mut track = |from: Pixels, to: Pixels, color: Hsla, [first, last]: [f32; 2]| {
        if to - from > px(1.) {
            let r = |r: f32| px(r).min((to - from) / 2.);
            let radii = gpui::Corners { top_left: r(first), bottom_left: r(first), top_right: r(last), bottom_right: r(last) };
            window.paint_quad(fill(Bounds::new(point(from, middle - high / 2.), size(to - from, high)), color).corner_radii(radii));
        }
    };
    track(b.left(), x - gap, t.primary, [8., 2.]);
    track(x + gap, b.right(), m.picked, [2., 8.]);
    if b.right() - x > gap + high {
        window.paint_quad(fill(Bounds::centered_at(point(b.right() - high / 2., middle), size(px(4.), px(4.))), t.primary).corner_radii(px(2.)));
    }
    window.paint_quad(fill(Bounds::centered_at(point(x, middle), size(px(4.), b.size.height)), t.primary).corner_radii(px(2.)));
}

#[test]
fn colors_are_those_of_materials_own_library() {
    // Its baseline: the seed 0x6750A4 makes these, by its theme builder.
    let light = make(0x6750a4, false);
    let of = |c: Hsla| {
        let c = gpui::Rgba::from(c);
        [c.r, c.g, c.b].map(|v| (v * 255.).round() as i32)
    };
    for (got, want) in [(light[5], [0x65, 0x55, 0x8f]), (light[7], [0xe8, 0xde, 0xf8]), (light[0], [0xfe, 0xf7, 0xff]), (light[3], [0x1d, 0x1b, 0x20])] {
        assert!(of(got).iter().zip(want).all(|(a, b)| (a - b).abs() <= 1), "{:?} {want:?}", of(got));
    }
}
