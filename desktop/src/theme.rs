use gpui::{Hsla, Rgba, rgb, rgba};

pub struct Theme {
    pub page: Rgba,
    pub panel: Rgba,
    pub hover: Rgba,
    pub line: Rgba,
    pub text: Rgba,
    pub quiet: Rgba,
    pub accent: Rgba,
    pub selection: Rgba,
    /// Of the page's own text and links.
    pub css_text: &'static str,
    pub css_link: &'static str,
}

pub fn of(dark: bool) -> Theme {
    if dark {
        Theme {
            page: rgb(0x1b1b1a), panel: rgb(0x242423), hover: rgb(0x32322f), line: rgb(0x363633), text: rgb(0xdededa),
            quiet: rgb(0x9a9a93), accent: rgb(0x7fb0e8), selection: rgba(0x4a78b080), css_text: "#dededa", css_link: "#7fb0e8",
        }
    } else {
        Theme {
            page: rgb(0xffffff), panel: rgb(0xf6f6f4), hover: rgb(0xe9e9e5), line: rgb(0xe2e2dd), text: rgb(0x1c1c1a),
            quiet: rgb(0x6d6d66), accent: rgb(0x2a63a8), selection: rgba(0x8db9ee80), css_text: "#1c1c1a", css_link: "#2a63a8",
        }
    }
}

/// Readest's highlight colors, by the names its files use.
pub const HIGHLIGHTS: [(&str, u32); 5] =
    [("yellow", 0xfacc15), ("green", 0x4ade80), ("blue", 0x60a5fa), ("red", 0xf87171), ("violet", 0xa78bfa)];

pub fn highlight(name: &str, alpha: f32) -> Hsla {
    let found = HIGHLIGHTS.iter().find(|h| h.0 == name).unwrap_or(&HIGHLIGHTS[0]);
    Hsla::from(rgb(found.1)).opacity(alpha)
}
