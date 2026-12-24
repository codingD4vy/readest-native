//! Readest's themes (its styles/themes.ts): three colors each, and shades of them.

use gpui::{Hsla, Rgba, Window, WindowAppearance, rgb};
use readest_core::library::Settings;

#[derive(Clone, Copy, PartialEq)]
pub struct Theme {
    /// The page; the shelf and panels; controls on those.
    pub base100: Hsla,
    pub base200: Hsla,
    pub base300: Hsla,
    pub text: Hsla,
    pub quiet: Hsla,
    pub primary: Hsla,
    pub dark: bool,
    pub paper: u32,
    pub ink: u32,
    pub link: u32,
}

type Colors = (u32, u32, u32);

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

pub fn bytes(color: u32) -> [u8; 3] {
    let [_, r, g, b] = color.to_be_bytes();
    [r, g, b]
}

impl Theme {
    pub fn new(name: &str, dark: bool) -> Self {
        let theme = THEMES.iter().find(|t| t.0 == name).unwrap_or(&THEMES[0]);
        let (ink, paper, link) = if dark { theme.3 } else { theme.2 };
        let (bg, fg) = (hsla(paper), hsla(ink));
        let step = |c: Hsla, by: f32, saturation: f32| Hsla {
            l: (c.l + if dark { by } else { -by }).clamp(0., 1.),
            s: (c.s - saturation).max(0.),
            ..c
        };
        Self {
            base100: bg,
            base200: step(bg, 0.05, 0.),
            base300: step(bg, 0.12, 0.),
            text: fg,
            quiet: step(fg, -0.2, 0.2),
            primary: hsla(link),
            dark,
            paper,
            ink,
            link,
        }
    }

    pub fn of(settings: &Settings, window: &Window) -> Self {
        let system = matches!(window.appearance(), WindowAppearance::Dark | WindowAppearance::VibrantDark);
        let dark = match settings.theme_mode.as_str() {
            "light" => false,
            "dark" => true,
            _ => system,
        };
        Self::new(&settings.theme_color, dark)
    }
}

pub const COLORS: [(&str, u32); 5] =
    [("red", 0xf87171), ("yellow", 0xfacc15), ("green", 0x4ade80), ("blue", 0x60a5fa), ("violet", 0xa78bfa)];

/// A highlight's color, by Readest's name for it or as `#rrggbb`.
pub fn highlight(name: &str) -> Hsla {
    let named = COLORS.iter().find(|c| c.0 == name).map(|c| c.1);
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
    fn shades_are_readests() {
        // Measured in its nightly.
        let near = |c: Hsla, want: u32| {
            let (a, b) = (Rgba::from(c), rgb(want));
            [(a.r, b.r), (a.g, b.g), (a.b, b.b)].iter().all(|(x, y)| (x - y).abs() < 0.01)
        };
        let light = Theme::new("default", false);
        assert!(near(light.base200, 0xf2f2f2) && near(light.base300, 0xe0e0e0) && near(light.quiet, 0x4a4a4a));
        assert!(near(Theme::new("default", true).base200, 0x2f2f2f));
    }
}
