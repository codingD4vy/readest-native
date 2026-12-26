//! Liquid Glass as Morphe has it for YouTube: how strong it is for each kind of thing. The optics are in the renderer
//! (`glass.wgsl`).
//!
//! The numbers are those of Morphe's LiquidGlassEngine, LiquidGlassCapsule and LiquidGlassMenus, Copyright 2026 Morphe,
//! GPL-3.0 with the terms of `licenses/MORPHE-NOTICE.txt`: https://github.com/MorpheApp/morphe-patches/pull/6768.
//! Changed: the tint is of the theme's color, menus are tinted where text would be hard to read, too, and more is
//! blurred behind menus and bars, as there is text there.

use crate::{mods::mods, theme::Theme};
use gpui::{Glass, Hsla, Rgba, Styled};

pub const NOTICE: &str = include_str!("../../licenses/MORPHE-NOTICE.txt");

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    Bar,
    /// And dialogs, and whatever pops up.
    Menu,
    Button,
}

/// What none is drawn as where the renderer can't: Windows' own.
/// ponytail: Direct3D has no such shader yet, so there it is a color let through; one goes into its renderer.
pub const DRAWN: bool = !cfg!(windows);

/// How far edges bend what is behind (the least, and as much more with all of it), how wide they are, the most of its
/// height they take, how far colors go apart, how bright highlights are.
const LOOKS: [[f32; 7]; 3] = [[5.5, 15., 20., 12., 0.44, 3.55, 0.95], [4.5, 12., 20., 12., 0.30, 2.8, 0.88], [4., 9., 12., 6., 0.44, 2.6, 0.90]];
const REFRACTION: f32 = 0.9;
const DISPERSION: f32 = 0.9;
const GLOSS: f32 = 0.92;
const VIBRANCE: f32 = 1.24;
/// The tint over what is as bright as the text on it.
const CONTRAST: f32 = 0.55;

/// The glass of such a thing, if the reader wants that.
pub fn glass(kind: Kind, t: &Theme) -> Option<Glass> {
    let m = mods();
    let on = match kind { Kind::Bar => m.glass_bars, Kind::Menu => m.glass_menus, Kind::Button => m.glass_buttons };
    if !m.liquid_glass || m.material || !on || t.eink {
        return None;
    }
    let [shift, more_shift, band, more_band, most, dispersion, gloss] = LOOKS[kind as usize];
    let tint = m.glass_tint / 100.;
    // Clear glass is clear everywhere.
    let readable = (tint / 0.2).min(1.);
    let c = Rgba::from(t.solid);
    let tint = match kind {
        Kind::Menu => (tint + if t.dark { 0.10 } else { 0.12 }).clamp(0.16, 0.72),
        _ => (tint * 1.1).clamp(0.04 * readable, 0.78),
    };
    // Bars are clearer than what one reads.
    let frost = match kind { Kind::Menu => m.glass_blur, Kind::Bar => m.glass_blur / 2., Kind::Button => 0. };
    let (shadow_alpha, shadow_blur) = match kind { Kind::Menu => (if t.dark { 0.30 } else { 0.16 }, 18.), _ => (if t.dark { 0.22 } else { 0.09 }, 10.5) };
    Some(Glass {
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

pub trait Glassy: Styled {
    /// Glass instead of the color, the line and the shadow it has, if that is wanted for such things.
    fn glassy(mut self, kind: Kind, t: &Theme) -> Self {
        let Some(glass) = glass(kind, t) else { return self };
        self = self.border_0();
        (self.style().background, self.style().box_shadow) = (None, None);
        if DRAWN { self.glass(glass) } else { self.bg(t.solid.opacity(0.85)) }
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
        Self { base100: through(self.solid, 0.45), base200: through(self.solid, 0.18), base300: self.text.opacity(0.11), ..self }
    }
}
