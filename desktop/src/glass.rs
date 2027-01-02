//! Liquid Glass as Morphe has it for YouTube: how strong it is for each kind of thing. The optics are in the renderer
//! (`glass.wgsl`, also translated to Metal on Macs).
//!
//! The numbers are those of Morphe's LiquidGlassEngine, LiquidGlassCapsule and LiquidGlassMenus, Copyright 2026 Morphe,
//! GPL-3.0 with the terms of `licenses/MORPHE-NOTICE.txt`: https://github.com/MorpheApp/morphe-patches/pull/6768.
//! Changed: the tint is of the theme's color, menus are tinted where text would be hard to read, too, and more is
//! blurred behind menus and bars, as there is text there, in the dark it is lighter than what is behind it, and what
//! `glass.wgsl` says.

use crate::{material::between, mods::{eyes, mods}, theme::Theme};
use gpui::{Bounds, BoxShadow, Glass, Hsla, Pixels, Rgba, Styled, Window, fill, hsla, point, px, size, white};

pub const NOTICE: &str = include_str!("../../licenses/MORPHE-NOTICE.txt");

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Bar,
    /// And dialogs, and whatever pops up.
    Menu,
    Button,
}

/// How far edges bend what is behind (the least, and as much more with all of it), how wide they are, the most of its
/// height they take, how far colors go apart, how bright highlights are.
const LOOKS: [[f32; 7]; 3] = [[5.5, 15., 20., 12., 0.44, 3.55, 0.95], [4.5, 12., 20., 12., 0.30, 2.8, 0.88], [4., 9., 12., 6., 0.44, 2.6, 0.90]];
const REFRACTION: f32 = 0.9;
const DISPERSION: f32 = 0.9;
const GLOSS: f32 = 0.92;
const VIBRANCE: f32 = 1.24;
/// The tint over what is as bright as the text on it.
const CONTRAST: f32 = 0.55;

#[cfg(target_os = "ios")]
pub fn native_available() -> bool {
    unsafe extern "C" { fn readest_supports_glass() -> bool; }
    unsafe { readest_supports_glass() }
}

fn wants(kind: Kind) -> bool {
    let m = mods();
    let on = match kind { Kind::Bar => m.glass_bars, Kind::Menu => m.glass_menus, Kind::Button => m.glass_buttons };
    m.liquid_glass && !m.material && on
}

/// The glass of such a thing, if the reader wants that.
pub fn glass(kind: Kind, t: &Theme) -> Option<Glass> {
    if !wants(kind) || t.eink {
        return None;
    }
    let m = mods();
    let [shift, more_shift, band, more_band, most, dispersion, gloss] = LOOKS[kind as usize];
    let tint = m.glass_tint / 100.;
    // Clear glass is clear everywhere.
    let readable = (tint / 0.2).min(1.);
    let c = Rgba::from(if t.dark { between(t.solid, t.text, 0.12) } else { t.solid });
    let solid = eyes().1;
    let tint = match kind {
        // With less transparency it is frosted, and what is behind it only a hint of color.
        _ if solid => 0.9,
        Kind::Menu => (tint + if t.dark { 0.10 } else { 0.12 }).clamp(0.16, 0.72),
        _ => (tint * 1.1).clamp(0.04 * readable, 0.78),
    };
    // Whatever has words or signs on it is Apple's regular glass, which blurs. Only what one holds is clear.
    let frost = match kind { _ if solid => m.glass_blur.max(12.), Kind::Button => m.glass_blur / 2., _ => m.glass_blur };
    let (shadow_alpha, shadow_blur) = match kind { Kind::Menu => (if t.dark { 0.30 } else { 0.16 }, 18.), _ => (if t.dark { 0.22 } else { 0.09 }, 10.5) };
    Some(Glass {
        system: (m.prefers_system_glass() && !solid && eyes().0 == 0.) as u8 as f32,
        tint: [c.r, c.g, c.b, tint],
        touch_lens: [0., 0., 0., if kind == Kind::Menu { 0. } else { 1. }],
        shift: shift + more_shift * REFRACTION,
        band: band + more_band * REFRACTION,
        band_most: most,
        dispersion: dispersion * DISPERSION,
        gloss: gloss * GLOSS,
        dark: t.dark as u8 as f32,
        rim: 1.,
        saturation: VIBRANCE,
        contrast: CONTRAST * readable,
        frost,
        shadow_alpha, shadow_blur, shadow_y: 3.,
        alpha: 1.,
        ..Default::default()
    })
}

/// Buttons that belong together, on a glass of their own this high. One alone is on a disc.
pub fn group(el: gpui::Div, high: f32, button: f32, t: &Theme) -> gpui::Div {
    el.flex().items_center().h(px(high)).px(px((high - button) / 2.)).rounded_full().glassy(Kind::Bar, t)
}

/// Whether menus come out of the place of their button and over it, as on Apple's phones.
pub fn covers() -> bool {
    crate::ui::slim() && wants(Kind::Menu)
}

/// Whether what is at a page's foot floats over it: of glass, or as a toolbar of Material's.
pub fn afloat(t: &Theme) -> bool {
    glass(Kind::Bar, t).is_some() || t.material.is_some()
}

/// Whether the library's bars float in groups over its books, as Apple has it: nothing in it is of glass but those.
pub fn library(t: &Theme) -> bool {
    mods().glass_library && glass(Kind::Bar, t).is_some()
}

/// What one holds: a white capsule, which turns to clear glass and grows the more it is moved (`held`, 0 to 1).
/// Nothing else on glass is of glass.
pub fn paint_knob(middle: gpui::Point<Pixels>, high: f32, held: f32, t: &Theme, window: &mut Window) {
    let held = held.clamp(0., 1.);
    let by = high * (1. + 0.3 * held);
    let at = Bounds::centered_at(middle, size(px(by * 1.55), px(by)));
    let round = (at.size.height / 2.).into();
    let clear = glass(Kind::Button, t).filter(|_| held > 0.01);
    // Like the Settings tab marker, a transient knob must not displace
    // the reader toolbar from one of the two UIKit glass planes.
    #[cfg(target_os = "ios")]
    let clear = clear.filter(|g| g.system == 0. || !native_available());
    let white = white().opacity(if clear.is_some() { 1. - 0.9 * held } else { 1. });
    window.paint_drop_shadows(at, round, &[BoxShadow::new(px(0.), px(2.), hsla(0., 0., 0., if clear.is_some() { 0.18 * (1. - held) } else { 0.18 })).blur_radius(px(6.))]);
    if let Some(mut glass) = clear {
        (glass.alpha, glass.frost, glass.tint[3]) = (held, 0., 0.);
        window.paint_glass(at, round, glass);
    }
    window.paint_quad(fill(at, white).corner_radii(round));
}

/// Apple's switch: 63 x 28.
pub fn paint_switch(b: Bounds<Pixels>, (at, strong): (f32, f32), t: &Theme, window: &mut Window) {
    window.paint_quad(fill(b, between(t.text.opacity(0.16), t.primary, strong)).corner_radii(b.size.height / 2.));
    let high = f32::from(b.size.height) * 24. / 28.;
    let half = px(high * 1.55 / 2. + f32::from(b.size.height) / 14.);
    let x = b.left() + half + (b.size.width - half * 2.) * at.clamp(-0.03, 1.03);
    paint_knob(point(x, b.center().y), high, (5. * at * (1. - at)).min(1.), t, window);
}

/// And its slider, in all of `b`: a thin line, and the capsule on it.
pub fn paint_slider(b: Bounds<Pixels>, part: f32, held: f32, t: &Theme, window: &mut Window) {
    let (high, half, part) = (px(6.), px(18.6), part.clamp(0., 1.));
    let line = Bounds::new(point(b.left(), b.center().y - high / 2.), size(b.size.width, high));
    let x = b.left() + half + (b.size.width - half * 2.) * part;
    window.paint_quad(fill(line, t.text.opacity(0.14)).corner_radii(px(3.)));
    window.paint_quad(fill(Bounds::new(line.origin, size(x - b.left(), high)), t.primary).corner_radii(px(3.)));
    paint_knob(point(x, b.center().y), 24., held, t, window);
}

/// A textured backdrop keeps the effect visible even over a blank library.
pub fn sample(t: &Theme) -> gpui::Div {
    use gpui::prelude::*;
    let colors = [0x4268b3, 0x90ccd2, 0xf3c47c, 0xe07d63, 0xb485b4];
    let panel = [Kind::Bar, Kind::Menu, Kind::Button].into_iter().find_map(|kind| glass(kind, t));
    let Some(panel) = panel.filter(|_| eyes().0 == 0.) else { return gpui::div() };
    gpui::div().mt_3().h(px(68.)).rounded_lg().overflow_hidden().relative().flex()
        .children(colors.into_iter().cycle().take(20).map(|c| gpui::div().flex_1().h_full().bg(gpui::rgb(c))))
        .child(gpui::div().absolute().top(px(10.)).bottom(px(10.)).left_8().right_8().rounded_full().glass(panel))
}

pub trait Glassy: Styled {
    /// Glass instead of the color, the line and the shadow it has, if that is wanted for such things.
    fn glassy(mut self, kind: Kind, t: &Theme) -> Self {
        let Some(glass) = glass(kind, t) else { return self };
        self = self.border_0();
        (self.style().background, self.style().box_shadow) = (None, None);
        if eyes().0 > 0. {
            return self.bg(t.solid).border_1().border_color(t.text);
        }
        self.glass(glass)
    }

    /// As round as it can be, where buttons are of glass: Readest's own are nearly square.
    fn capsule(self) -> Self {
        if wants(Kind::Button) { self.rounded_full() } else { self }
    }

    /// Corners such as glass has, for what is as large as a menu, and what lies within one.
    fn curved(self, by: f32) -> Self {
        if wants(Kind::Menu) { self.rounded(gpui::px(by)) } else { self }
    }
}

impl<T: Styled> Glassy for T {}

impl Theme {
    /// The colors of what is on such glass: lets it through.
    pub fn on_glass(self, kind: Kind) -> Self {
        if glass(kind, &self).is_none() {
            return self;
        }
        let through = |c: Hsla, a: f32| c.opacity(a);
        // A card is lighter than what it is on, in the dark, too.
        Self { base100: if self.dark { self.text.opacity(0.07) } else { through(self.solid, 0.45) }, base200: through(self.solid, 0.18), base300: self.text.opacity(0.11), ..self }
    }
}
