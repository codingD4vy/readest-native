//! A book's pictures and a PDF's pages in the reader's colors: what Readest does with CSS and SVG
//! filters (its style.ts, imageBackground.ts and imageClassifier.ts), done to the pixels.

use crate::{dom::Dom, section::each, style::PageStyle};
use blitz_dom::NodeId;
use regex::Regex;
use std::sync::LazyLock;

type Color = [u8; 3];

/// What is done to a picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tint {
    Invert,
    /// Black on white becomes ink of this color on nothing: a letter drawn as a picture, or a diagram.
    Ink(Color),
    /// An antialiased mark rendered by the PDF reader on white.
    Coverage(Color),
    /// Its white becomes the paper.
    Paper(Color),
    /// Inverted, its black becomes the paper.
    InvertPaper(Color),
    /// Its white becomes nothing; the rest stays, or is inverted.
    Clear(bool),
}

/// The part of one color channel that is left on a paper it is multiplied with.
fn times(a: u8, b: u8) -> u8 {
    ((u32::from(a) * u32::from(b) + 127) / 255) as u8
}

impl Tint {
    /// Of a picture on the page, or none.
    pub fn of(dom: Dom, img: NodeId, style: &PageStyle, pixels: &[u8], (width, height): (u32, u32)) -> Option<Self> {
        let s = &style.settings;
        if s.transparent_image_background && dom.attr(dom.0.root_element().id, "data-pdf-reflow").is_some() && printed_ink(pixels) {
            let ink = if !style.dark { [0; 3] } else if s.invert_img_color_in_dark { [255; 3] } else { style.ink };
            return Some(Tint::Coverage(ink));
        }
        let monochrome = || is_monochrome(pixels, width, height);
        let letter = dom.attr(img, "data-in-line").is_some() || dom.attr(img, "class").is_some_and(|c| c.contains("gaiji"));
        let alone_in_sized = dom.parent(img).is_some_and(|p| {
            dom.tag(p) == "p" && dom.attr(p, "width").is_some() && dom.attr(p, "height").is_some() && dom.children(p).count() == 1
        });
        if s.transparent_image_background && !(style.dark && !s.invert_img_color_in_dark && (letter || monochrome())) {
            return Some(Tint::Clear(style.dark && s.invert_img_color_in_dark));
        }
        if !style.dark {
            return (letter || alone_in_sized || s.override_color).then_some(Tint::Paper(style.paper));
        }
        let covers = || dom.up(img).any(|n| {
            dom.has(n, "class", &["cover"]) || dom.attr(n, "epub:type").is_some_and(|t| t.to_lowercase().contains("cover"))
        });
        let drawing = letter || !covers() && monochrome();
        Some(match (drawing, s.invert_img_color_in_dark) {
            (true, true) => Tint::InvertPaper(style.paper),
            (false, true) => Tint::Invert,
            (true, false) => Tint::Ink(style.ink),
            // Dark paper would take the picture with it.
            (false, false) if alone_in_sized && !s.override_color => Tint::Paper(style.paper),
            _ => return None,
        })
    }

    /// A color with nothing seen through it, and how much of it shows after.
    fn apply(self, [r, g, b]: Color) -> (Color, u8) {
        let light = |r: u8, g: u8, b: u8, w: [i32; 3]| (i32::from(r) * w[0] + i32::from(g) * w[1] + i32::from(b) * w[2]) / 1000;
        match self {
            Tint::Invert => ([255 - r, 255 - g, 255 - b], 255),
            // On white, a half-covered black stroke is gray. Carry its
            // coverage through resizing instead of retaining an opaque fringe.
            Tint::Coverage(ink) => (ink, 255 - light(r, g, b, [299, 587, 114]) as u8),
            Tint::Clear(_) if r.min(g).min(b) >= 245 => ([0; 3], 0),
            Tint::Clear(invert) => (if invert { [255 - r, 255 - g, 255 - b] } else { [r, g, b] }, 255),
            Tint::InvertPaper(p) => {
                // Blended as `screen` does.
                let on = |c: u8, p: u8| 255 - times(c, 255 - p);
                ([on(r, p[0]), on(g, p[1]), on(b, p[2])], 255)
            }
            Tint::Ink(ink) => {
                let l = light(r, g, b, [299, 587, 114]);
                let to = |c: u8, i: u8| (i32::from(i) + i32::from(c) - l).clamp(0, 255) as u8;
                // Nearly white is white: 1 - 1.0418 of the darkest channel.
                let shows = (255 * 10_000 - i32::from(r.min(g).min(b)) * 10_418).max(0) / 10_000;
                ([to(r, ink[0]), to(g, ink[1]), to(b, ink[2])], shows as u8)
            }
            Tint::Paper(p) => ([times(r, p[0]), times(g, p[1]), times(b, p[2])], 255),
        }
    }

    /// A picture's pixels: blue, green, red and alpha, premultiplied.
    pub fn picture(self, pixels: &[u8]) -> Vec<u8> {
        let mut out = pixels.to_vec();
        let mut last = ([0; 4], [0; 4]);
        for p in out.as_chunks_mut::<4>().0 {
            // Neighbors are often the same.
            if last.0 != *p || p[3] == 0 {
                let a = p[3];
                if a == 0 {
                    continue;
                }
                let full = |c: u8| (u32::from(c) * 255 / u32::from(a)).min(255) as u8;
                let ([r, g, b], shows) = self.apply([full(p[2]), full(p[1]), full(p[0])]);
                let a = times(a, shows);
                last = (*p, [times(b, a), times(g, a), times(r, a), a]);
            }
            *p = last.1;
        }
        out
    }

    /// What is done to a drawing that is a file of its own, by what is in it.
    pub fn of_svg(source: &str, style: &PageStyle) -> Option<Self> {
        if !style.dark {
            return None;
        }
        if style.settings.invert_img_color_in_dark {
            return Some(Tint::Invert);
        }
        let gray = |c: Color| c[0].abs_diff(c[1]) < 6 && c[1].abs_diff(c[2]) < 6;
        (!source.contains("<image") && COLOR.captures_iter(source).all(|c| gray(color(&c[3])))).then_some(Tint::Ink(style.ink))
    }

    /// A drawing's colors, in its source. Its paper stays, as no color can be made nothing here.
    pub fn svg(self, source: &str, style: &PageStyle) -> String {
        static ROOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<svg\b[^>]*?").unwrap());
        let change = |c: Color| {
            let (to, shows) = self.apply(c);
            let [r, g, b]: Color = std::array::from_fn(|i| times(to[i], shows).saturating_add(times(style.paper[i], 255 - shows)));
            format!("#{r:02x}{g:02x}{b:02x}")
        };
        let out = COLOR.replace_all(source, |c: &regex::Captures| format!("{}{}{}", &c[1], &c[2], change(color(&c[3]))));
        // What has no color is black.
        let Some(root) = ROOT.find(&out) else { return out.into_owned() };
        let has = out[root.start()..].split('>').next().is_some_and(|tag| tag.contains(" fill"));
        if has { out.into_owned() } else { format!("{} fill=\"{}\"{}", &out[..root.start() + 4], change([0; 3]), &out[root.start() + 4..]) }
    }
}

/// The colors a drawing's source names.
static COLOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\b(fill|stroke|stop-color|color)(\s*[=:]\s*["']?\s*)(#[0-9a-f]{6}|#[0-9a-f]{3}|black|white|gray|grey|red|green|blue|yellow|orange)\b"#).unwrap()
});

fn color(name: &str) -> Color {
    let name = name.to_lowercase();
    if let Some(hex) = name.strip_prefix('#') {
        let hex: String = if hex.len() == 3 { hex.chars().flat_map(|c| [c, c]).collect() } else { hex.to_owned() };
        let all = u32::from_str_radix(&hex, 16).unwrap_or(0);
        return [(all >> 16) as u8, (all >> 8) as u8, all as u8];
    }
    match &*name {
        "white" => [255; 3], "gray" | "grey" => [128; 3], "red" => [255, 0, 0], "green" => [0, 128, 0], "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0], "orange" => [255, 165, 0], _ => [0; 3],
    }
}

// PDF rasterization can leave a few levels of chroma even in black type.
// Require actual white paper and check every pixel so small colored marks survive.
fn printed_ink(pixels: &[u8]) -> bool {
    let pixels = pixels.as_chunks::<4>().0;
    let mut white = 0;
    for &[b, g, r, a] in pixels {
        let low = r.min(g).min(b);
        if a != 255 || r.max(g).max(b) - low > 6 { return false }
        white += usize::from(low >= 235);
    }
    white > pixels.len() / 2
}

/// Whether a picture is black on white: a diagram, a formula, a table. Not a photo, nor what is
/// white on black already.
pub fn is_monochrome(pixels: &[u8], width: u32, height: u32) -> bool {
    const SIDE: usize = 128;
    let (width, height) = (width as usize, height as usize);
    if width == 0 || height == 0 || pixels.len() < width * height * 4 {
        return false;
    }
    let (mut color, mut white, mut middle, mut dark) = (0u32, 0u32, 0u32, 0u32);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let at = ((y * height / SIDE) * width + x * width / SIDE) * 4;
            // On white. The pixels are premultiplied.
            let under = 255 - i32::from(pixels[at + 3]);
            let [b, g, r] = [0, 1, 2].map(|c| i32::from(pixels[at + c]) + under);
            color += ((r - g).abs() + (g - b).abs()) as u32;
            match (299 * r + 587 * g + 114 * b) / 1000 {
                235.. => white += 1,
                35..=220 => middle += 1,
                ..=30 => dark += 1,
                _ => {}
            }
        }
    }
    let all = (SIDE * SIDE) as f32;
    let [color, white, middle, dark] = [color, white, middle, dark].map(|n| n as f32 / all);
    color <= 10.0 && !(dark >= 0.7 && middle <= 0.125) && (white >= 0.7 && middle <= 0.125 || white >= 0.8 && middle <= 0.15)
}

/// How bright an inverted letter's edge is made. A renderer draws the edges of black letters thinner
/// than those of white ones, so inverted text would look thin (Readest's #8705). The paper of a scan,
/// which is nearly white, stays nearly black.
fn lift(x: f32) -> f32 {
    let top = 0.25f32.powf(0.83);
    if x <= 0.1 { x } else if x >= 0.25 { x.powf(0.83) } else { 0.1 + (x - 0.1) * (top - 0.1) / 0.15 }
}

/// A PDF's page, in red, green, blue and alpha: light on dark, with its hues as they were.
pub fn invert_page(pixels: &mut [u8]) {
    static LIFT: LazyLock<[u8; 256]> = LazyLock::new(|| {
        // Readest has the curve in twenty straight pieces.
        std::array::from_fn(|v| {
            let x = v as f32 / 255.0 * 20.0;
            let (i, part) = (x.floor(), x.fract());
            let at = |i: f32| lift((i / 20.0).min(1.0));
            ((at(i) + (at(i + 1.0) - at(i)) * part) * 255.0).round() as u8
        })
    });
    each(pixels, |[r, g, b, a]| {
        if r == g && g == b {
            // Gray has no hue.
            let v = LIFT[usize::from(255 - r)];
            return [v, v, v, a];
        }
        let [r, g, b] = [255 - r, 255 - g, 255 - b].map(i32::from);
        // hue-rotate(180deg)
        let turned = [-574 * r + 1430 * g + 144 * b, 426 * r + 430 * g + 144 * b, 426 * r + 1430 * g - 856 * b];
        let [r, g, b] = turned.map(|v| LIFT[((v + 500) / 1000).clamp(0, 255) as usize]);
        [r, g, b, a]
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn letters_drawn_as_pictures_become_ink() {
        // White goes, black takes the ink's color, and gray is ink seen through.
        let ink = Tint::Ink([224, 200, 180]);
        let of = |v: u8| ink.picture(&[v, v, v, 255])[..].to_vec();
        assert_eq!(of(255), [0; 4]);
        assert_eq!(of(0), [180, 200, 224, 255]);
        let half = of(128);
        assert!((115..125).contains(&half[3]), "{half:?}");
        // Seen through already, it stays so.
        assert_eq!(ink.picture(&[0, 0, 0, 100])[3], 100);
    }

    #[test]
    fn printed_strokes_keep_their_coverage_on_transparent_paper() {
        let mut ramp = vec![255; 256 * 4];
        for value in 0..=255u8 { ramp.extend([value, value, value, 255]); }
        assert!(printed_ink(&ramp));
        for (i, p) in Tint::Coverage([0; 3]).picture(&ramp)[256 * 4..].chunks_exact(4).enumerate() {
            assert_eq!(p, [0, 0, 0, 255 - i as u8]);
        }
        assert_eq!(Tint::Coverage([255; 3]).picture(&[128, 128, 128, 255]), [127; 4]);
        ramp.extend([0, 0, 220, 255]);
        assert!(!printed_ink(&ramp));
        assert!(!printed_ink(&[128, 128, 128, 255]));
    }

    #[test]
    fn diagrams_are_told_from_photos() {
        let made = |f: fn(usize, usize) -> [u8; 3]| -> bool {
            let pixels: Vec<u8> = (0..200 * 200).flat_map(|i| { let [r, g, b] = f(i % 200, i / 200); [b, g, r, 255] }).collect();
            is_monochrome(&pixels, 200, 200)
        };
        assert!(made(|x, y| if x % 20 == 0 || y % 20 == 0 { [0; 3] } else { [255; 3] }));
        assert!(!made(|x, y| if x % 20 == 0 || y % 20 == 0 { [255; 3] } else { [0; 3] }));
        assert!(!made(|x, _| [(x + 20) as u8; 3]));
        assert!(!made(|x, _| if x % 10 == 0 { [200, 20, 20] } else { [255, 240, 200] }));
        assert!(!is_monochrome(&[], 0, 0));
    }

    #[test]
    fn a_page_is_inverted_as_readest_does() {
        let page = |c: Color| { let mut p = [c[0], c[1], c[2], 255]; invert_page(&mut p); [p[0], p[1], p[2]] };
        assert_eq!((page([255; 3]), page([0; 3])), ([0; 3], [255; 3]));
        // A scan's paper stays dark, a letter's edge is lifted: Readest measured 108 against 120 and more.
        assert_eq!(page([240; 3]), [15; 3]);
        assert!((123..=128).contains(&page([148; 3])[0]), "{:?}", page([148; 3]));
        // Blue stays blue.
        let blue = page([0, 0, 238]);
        assert!(blue[2] > blue[0] && blue[2] > blue[1], "{blue:?}");
    }

    #[test]
    fn drawings_change_their_colors() {
        let style = PageStyle { width: 1.0, height: 1.0, scale: 1.0, paper: [34; 3], ink: [224; 3], link: [0; 3], dark: true, settings: Default::default(), vertical: false, beside: false };
        let out = Tint::Invert.svg(r##"<svg viewBox="0 0 1 1"><path d="M0"/><rect style="fill: #fff; stroke:#FF0000"/><use href="#abc"/></svg>"##, &style);
        assert_eq!(out, r##"<svg fill="#ffffff" viewBox="0 0 1 1"><path d="M0"/><rect style="fill: #000000; stroke:#00ffff"/><use href="#abc"/></svg>"##);
        let out = Tint::Ink([224; 3]).svg(r##"<svg fill="black"><rect fill="white"/></svg>"##, &style);
        assert_eq!(out, r##"<svg fill="#e0e0e0"><rect fill="#222222"/></svg>"##);
    }
}
