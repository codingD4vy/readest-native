//! Readest's themes (its styles/themes.ts): three colors each, and shades of them.

use crate::material::Material;
use gpui::{Hsla, Rgba, Window, WindowAppearance, rgb};
use readest_core::{library::Settings, replica::CustomTheme};

#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
    /// The page; the shelf and panels; controls on those.
    pub base100: Hsla,
    pub base200: Hsla,
    pub base300: Hsla,
    /// The first of these, also where that is let through.
    pub solid: Hsla,
    /// What books are on.
    pub page: Hsla,
    /// Set where it is all to look like that.
    pub material: Option<Material>,
    pub text: Hsla,
    pub quiet: Hsla,
    pub primary: Hsla,
    pub dark: bool,
    /// On a screen of electronic ink: lines, not shades; and highlights as the page's negative,
    /// unless it has colors.
    pub eink: bool,
    pub negative: bool,
    /// How much of a dialog's box shows, while it comes or goes.
    pub boxes: f32,
    /// And how large it is meanwhile.
    pub large: f32,
    pub paper: u32,
    pub ink: u32,
    pub link: u32,
}

pub type Colors = (u32, u32, u32);

/// Name, label, and text, background and accent, in the light and in the dark.
pub const THEMES: [(&str, &str, Colors, Colors); 11] = [
    ("default", "Default", (0x171717, 0xffffff, 0x0066cc), (0xe0e0e0, 0x222222, 0x77bbee)),
    ("gray", "Gray", (0x222222, 0xe0e0e0, 0x4488cc), (0xc6c6c6, 0x444444, 0x88ccee)),
    ("sepia", "Sepia", (0x5b4636, 0xf1e8d0, 0x008b8b), (0xffd595, 0x342e25, 0x48d1cc)),
    ("grass", "Grass", (0x232c16, 0xd7dbbd, 0x177b4d), (0xd8deba, 0x333627, 0xa6d608)),
    ("cherry", "Cherry", (0x4e1609, 0xf0d1d5, 0xde3838), (0xe5c4c8, 0x462f32, 0xff646e)),
    ("sky", "Sky", (0x262d48, 0xcedef5, 0x2d53e5), (0xbabee1, 0x282e47, 0xff646e)),
    ("solarized", "Solarized", (0x586e75, 0xfdf6e3, 0x268bd2), (0x93a1a1, 0x002b36, 0x268bd2)),
    ("gruvbox", "Gruvbox", (0x3c3836, 0xfbf1c7, 0x076678), (0xebdbb2, 0x282828, 0x83a598)),
    ("nord", "Nord", (0x2e3440, 0xeceff4, 0x5e81ac), (0xd8dee9, 0x2e3440, 0x88c0d0)),
    ("contrast", "Contrast", (0x000000, 0xffffff, 0x4488cc), (0xffffff, 0x000000, 0x88ccee)),
    ("sunset", "Sunset", (0x423126, 0xfff7f0, 0xfe6b64), (0xf6e1d7, 0x3c2b25, 0xff9c94)),
];

pub fn hsla(color: u32) -> Hsla {
    Rgba::into(rgb(color))
}

/// What is behind selected text in a field, which is white then: Chromium's own, as it lets a bit of the field through.
pub fn selected() -> Hsla {
    if cfg!(windows) { hsla(0x0078d7) } else { hsla(0x0040c5).opacity(0.8) }
}

/// A color as it is written.
pub fn written(color: Hsla) -> u32 {
    let c = gpui::Rgba::from(color);
    [c.r, c.g, c.b].into_iter().fold(0, |all, c| all << 8 | (c * 255.).round() as u32)
}

pub fn bytes(color: u32) -> [u8; 3] {
    let [_, r, g, b] = color.to_be_bytes();
    [r, g, b]
}

/// `#rrggbb`, or one digit for each.
pub fn number(color: Hsla) -> u32 {
    let c = gpui::Rgba::from(color);
    [c.r, c.g, c.b].into_iter().fold(0, |all, v| all << 8 | (v * 255.).round() as u32)
}

pub fn read(color: &str) -> Option<u32> {
    let digits = color.trim().strip_prefix('#').unwrap_or(color.trim());
    let digits = if digits.len() == 3 { digits.chars().flat_map(|c| [c, c]).collect() } else { digits.to_owned() };
    u32::from_str_radix(&digits, 16).ok().filter(|_| digits.len() == 6)
}

/// A theme's colors, in the light and in the dark, whether it is Readest's or the reader's own.
pub fn colors(name: &str, own: &[CustomTheme]) -> (Colors, Colors) {
    let of = |c: &readest_core::replica::Colors, or: Colors| (read(&c.fg).unwrap_or(or.0), read(&c.bg).unwrap_or(or.1), read(&c.primary).unwrap_or(or.2));
    let given = |t: &(&str, &str, Colors, Colors)| (t.2, t.3);
    let own = || own.iter().find(|t| t.name == name).map(|t| (of(&t.colors.light, THEMES[0].2), of(&t.colors.dark, THEMES[0].3)));
    THEMES.iter().find(|t| t.0 == name).map(given).or_else(own).unwrap_or(given(&THEMES[0]))
}

/// Whether it is dark in this mode: as the system is, or as it is around the reader, unless one was chosen.
pub fn is_dark(mode: &str, window: &Window) -> bool {
    match mode {
        "light" => false,
        "dark" => true,
        "ambient" if let Some(dim) = crate::device::dim() => dim,
        _ => matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark),
    }
}

/// Whether white has more contrast than black against this background.
pub fn light_ink(background: Hsla) -> bool {
    let c = gpui::Rgba::from(background);
    let part = |v: f32| if v <= 0.03928 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
    let light = 0.2126 * part(c.r) + 0.7152 * part(c.g) + 0.0722 * part(c.b);
    (light + 0.05) / 0.05 < 1.05 / (light + 0.05)
}

impl Theme {
    pub fn new((light, night): (Colors, Colors), dark: bool) -> Self {
        let (ink, paper, link) = if dark { night } else { light };
        let (bg, fg) = (hsla(paper), hsla(ink));
        let step = |c: Hsla, by: f32, saturation: f32| Hsla {
            l: (c.l + if dark { by } else { -by }).clamp(0., 1.),
            s: (c.s - saturation).max(0.),
            ..c
        };
        Self {
            base100: bg,
            solid: bg,
            page: bg,
            material: None,
            base200: step(bg, 0.05, 0.),
            base300: step(bg, 0.12, 0.),
            text: fg,
            quiet: step(fg, -0.2, 0.2),
            primary: hsla(link),
            dark,
            eink: false,
            negative: false,
            boxes: 1.,
            large: 1.,
            paper,
            ink,
            link,
        }
    }

    /// Of the books, or of the shelf.
    pub fn of(settings: &Settings, reading: bool, window: &Window) -> Self {
        let (mode, color) = settings.theme(reading);
        let dark = is_dark(mode, window);
        let own = if THEMES.iter().any(|t| t.0 == color) { Vec::new() } else { settings.replicas.themes() };
        let theme = Self::new(colors(color, &own), dark);
        if !settings.is_eink {
            return theme.in_material();
        }
        Self { quiet: theme.text, eink: true, negative: !settings.is_color_eink, ..theme }
    }

    /// A color let through; on ink, that of the text, as there are no lighter ones.
    pub fn tint(&self, color: Hsla, alpha: f32) -> Hsla {
        if self.eink { self.text } else { color.opacity(alpha) }
    }

    /// The blue of what is picked.
    pub fn blue(&self) -> Hsla {
        if self.material.is_some() { self.primary } else { hsla(0x3b82f6) }
    }

    /// Of the lines between things.
    pub fn lines(&self) -> Hsla {
        if crate::glass::glass(crate::glass::Kind::Menu, self).is_some() { self.text.opacity(0.11) } else { self.base200 }
    }

    pub fn faint(&self, alpha: f32) -> Hsla {
        self.tint(self.text, alpha)
    }

    /// Of what went wrong.
    pub fn error(&self) -> Hsla {
        self.tint(hsla(ERROR[0]), 1.)
    }

    /// What is written on the primary color: that, most of the way to white, or to black if that is easier to read.
    pub fn on_primary(&self) -> Hsla {
        let c = gpui::Rgba::from(self.primary);
        let to = if light_ink(self.primary) { 1. } else { 0. };
        let mix = |v: f32| v + (to - v) * 0.8;
        gpui::Rgba { r: mix(c.r), g: mix(c.g), b: mix(c.b), a: 1. }.into()
    }

    /// daisyUI's `neutral`; what is written on it is `quiet`.
    pub fn neutral(&self) -> Hsla {
        let c = self.base100;
        Hsla { l: (c.l + if self.dark { 0.15 } else { -0.15 }).clamp(0., 1.), s: (c.s - 0.2).max(0.), ..c }
    }
}

pub const COLORS: [(&str, u32); 5] =
    [("red", 0xf87171), ("yellow", 0xfacc15), ("green", 0x4ade80), ("blue", 0x60a5fa), ("violet", 0xa78bfa)];

/// daisyUI's for what isn't so, each with that of words on it: what is wrong, and what is better thought about twice.
pub const ERROR: [u32; 2] = [0xff5861, 0x190303];
pub const WARNING: [u32; 2] = [0xffbe00, 0x170d00];
pub const INFO: u32 = 0x00b5ff;

/// The reader's own colors in place of those.
static OWN: std::sync::RwLock<std::collections::BTreeMap<String, u32>> = std::sync::RwLock::new(std::collections::BTreeMap::new());

pub fn set_highlights(settings: &Settings) {
    if let Ok(mut own) = OWN.write() {
        *own = settings.custom_highlight_colors.iter().filter_map(|(name, color)| Some((name.clone(), read(color)?))).collect();
    }
}

/// A highlight's color, by Readest's name for it or as `#rrggbb`.
pub fn highlight(name: &str) -> Hsla {
    // Another one for it, if the reader chose one.
    let named = OWN.read().ok().and_then(|own| own.get(name).copied()).or_else(|| COLORS.iter().find(|c| c.0 == name).map(|c| c.1));
    let written = || u32::from_str_radix(name.strip_prefix('#')?, 16).ok();
    hsla(named.or_else(written).unwrap_or(COLORS[1].1))
}

/// The cover of a book without one: the same color on every device (Readest's utils/cover.ts).
pub fn cover(hash: &str) -> Hsla {
    const COLORS: [u32; 8] = [0x8d642e, 0x77566e, 0xa15543, 0x386456, 0x486780, 0x356c70, 0x935c6b, 0x4d557b];
    let sum = hash.bytes().fold(2166136261u32, |sum, b| (sum ^ u32::from(b)).wrapping_mul(16777619));
    hsla(COLORS[sum as usize % COLORS.len()])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_ink_follows_paper_even_with_custom_colors() {
        for dark in [false, true] {
            let t = Theme::new(colors("default", &[]), dark);
            assert_eq!(light_ink(t.base200), dark);
            assert_eq!(light_ink(t.page), dark);
        }
        assert!(light_ink(hsla(0x0000ff)));
        assert!(!light_ink(hsla(0xffff00)));
    }

    #[test]
    fn shades_are_readests() {
        // Measured in its nightly.
        let near = |c: Hsla, want: u32| {
            let (a, b) = (Rgba::from(c), rgb(want));
            [(a.r, b.r), (a.g, b.g), (a.b, b.b)].iter().all(|(x, y)| (x - y).abs() < 0.01)
        };
        let light = Theme::new(colors("default", &[]), false);
        assert!(near(light.base200, 0xf2f2f2) && near(light.base300, 0xe0e0e0) && near(light.quiet, 0x4a4a4a));
        assert!(near(Theme::new(colors("default", &[]), true).base200, 0x2f2f2f));
    }
}
