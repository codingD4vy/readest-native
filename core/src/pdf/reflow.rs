//! An on-demand PDF page in the EPUB typesetter. The page is partitioned
//! along empty rows. Where ordinary prose cannot account for the ink,
//! keep the whole band as printed, including vector paths and symbols.
use super::{Look, Painter, Pdf, Text};
use crate::{
    Result,
    epub::{Book, Kind, Made, MadeItem, Metadata},
    fonts,
    section::{Image, Section},
    style::PageStyle,
};
use image::{
    ExtendedColorType, ImageEncoder,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use std::{collections::HashMap, ops::Range, sync::Arc};

const ORIGINAL: &str = "This page is best read in its original layout.";

struct Line {
    x: Range<usize>,
    y: Range<usize>,
    prose: Option<String>,
}

fn plain(text: &str) -> bool {
    text.split_whitespace()
        .filter(|w| w.chars().filter(|c| c.is_alphabetic()).count() >= 2)
        .count()
        >= 3
        && text.chars().all(|c| {
            c.is_ascii_alphanumeric()
                || c.is_whitespace()
                || matches!(c, 'À'..='Ö' | 'Ø'..='ö' | 'ø'..='ɏ' | 'Α'..='ω' | 'Ѐ'..='ӿ')
                || ".,:;!?()’‘“”'\"-–—…%&/=".contains(c)
        })
}

fn lines(text: &Text, scale: f64) -> Vec<Line> {
    let layout = text.layout();
    let to = |n: f64| (n * scale).round().max(0.) as usize;
    let page_lines = layout.lines.iter().map(|l| {
        let mut value = String::new();
        let mut end = None;
        let mut regular = true;
        let mut runs = l.runs.iter().map(|&i| &layout.runs[i]).collect::<Vec<_>>();
        runs.sort_by(|a, b| a.frame.x0.total_cmp(&b.frame.x0));
        let size = text.pieces[runs[0].piece].size;
        for run in runs {
            let piece = &text.pieces[run.piece];
            regular &= !run.angled
                && (piece.size - size).abs() < size * 0.1
                && l.frame.height() < run.frame.height() * 1.2;
            if let Some((x, at)) = end {
                let gap = run.frame.x0 - x;
                if gap > size * 0.14
                    || text
                        .content
                        .get(at..run.text.start)
                        .is_some_and(|s| s.chars().any(char::is_whitespace))
                {
                    value.push(' ');
                }
                regular &= gap < size && gap > -0.2 * size;
            }
            value.push_str(text.content[run.text.clone()].trim());
            end = Some((run.frame.x1, run.text.end));
        }
        Line {
            x: to(l.frame.x0)..to(l.frame.x1),
            y: to(l.frame.y0)..to(l.frame.y1),
            prose: (regular && plain(&value)).then_some(value),
        }
    });
    // A second mark in a band makes it ineligible for text replacement.
    page_lines
        .chain(text.protected.iter().map(|p| {
            let (x, y) = (to(p.x), to(p.y));
            Line {
                x: x..x,
                y: y..y,
                prose: None,
            }
        }))
        .collect()
}

enum Block {
    Paragraph(String),
    Source(Range<usize>, Range<usize>),
}

fn ink(pixel: &[u8]) -> bool {
    pixel[..3].iter().any(|c| *c < 229)
}

fn bands(
    image: &Image,
    lines: &[Line],
    across: Range<usize>,
    down: Range<usize>,
    em: usize,
) -> Vec<Block> {
    let w = image.width as usize;
    let row = |y: usize| {
        image.pixels[(y * w + across.start) * 4..(y * w + across.end) * 4].chunks_exact(4)
    };
    let mut strips: Vec<Range<usize>> = Vec::new();
    for y in down {
        if row(y).any(ink) {
            if let Some(last) = strips.last_mut().filter(|last| y <= last.end + em / 14) {
                last.end = y + 1;
            } else {
                strips.push(y..y + 1);
            }
        }
    }
    let mut result = Vec::new();
    let mut previous: Option<&Line> = None;
    let mut bottom = 0;
    for strip in strips {
        let mut left = across.end;
        let mut right = across.start;
        for y in strip.clone() {
            left = left.min(across.start + row(y).position(ink).unwrap_or(across.len()));
            right = right.max(across.start + row(y).rposition(ink).map_or(0, |x| x + 1));
        }
        let gap = strip.start - bottom;
        bottom = strip.end;
        let mut matches = lines.iter().filter(|l| {
            across.contains(&l.x.start.midpoint(l.x.end))
                && strip.contains(&l.y.start.midpoint(l.y.end))
        });
        // Every printed mark, including an isolated proof-end square, belongs
        // to exactly one band. Reject mixed baselines and unexplained ink.
        if let Some(l) = matches.next()
            && matches.next().is_none()
            && let Some(s) = &l.prose
            && l.x.start >= across.start
            && l.x.end <= across.end
            && l.x.start.abs_diff(left) <= em / 3
            && l.x.end.abs_diff(right) <= em / 3
            && strip.len() <= l.y.len() * 6 / 5
            && strip.len() >= l.y.len() / 3
        {
            if let Some(prev) = previous
                && gap <= em * 3 / 4
                && l.x.start <= prev.x.start + em
                && let Some(Block::Paragraph(p)) = result.last_mut()
            {
                if !p.ends_with('-') {
                    p.push(' ');
                }
                p.push_str(s);
            } else {
                result.push(Block::Paragraph(s.clone()));
            }
            previous = Some(l);
        } else {
            previous = None;
            if let Some(Block::Source(x, y)) = result.last_mut()
                && gap <= em
            {
                x.start = x.start.min(left);
                x.end = x.end.max(right);
                y.end = strip.end;
            } else {
                result.push(Block::Source(left..right, strip));
            }
        }
    }
    result
}

/// A title or a footer can span two columns. Search for a sustained clear
/// gutter in the body and move its ends to blank rows so the cuts never
/// cross a painted glyph. Require substantial prose on both sides.
fn gutter(page: &Image, lines: &[Line], em: usize) -> Option<(usize, Range<usize>)> {
    let (w, h) = (page.width as usize, page.height as usize);
    if w < 6 * em || h < 6 * em || lines.len() < 10 {
        return None;
    }
    let clear = |y: usize, x: Range<usize>| {
        !page.pixels[(y * w + x.start) * 4..(y * w + x.end) * 4]
            .chunks_exact(4)
            .any(ink)
    };
    let mut best = None;
    let mut longest = h / 2;
    let radius = em / 3;
    for mid in (w * 2 / 5..w * 3 / 5).step_by(radius) {
        let mut top = 0;
        for y in 0..=h {
            if y < h && clear(y, mid - radius..mid + radius) {
                continue;
            }
            if y - top > longest {
                let mut body = top..y;
                while !body.is_empty() && !clear(body.start, 0..w) {
                    body.start += 1;
                }
                while !body.is_empty() && !clear(body.end - 1, 0..w) {
                    body.end -= 1;
                }
                let enough = |side: Range<usize>| {
                    lines
                        .iter()
                        .filter(|l| {
                            l.prose.is_some()
                                && l.x.len() >= w / 5
                                && l.x.start >= side.start
                                && l.x.end <= side.end
                                && l.y.start >= body.start
                                && l.y.end <= body.end
                        })
                        .take(5)
                        .count()
                        == 5
                };
                if body.len() > longest && enough(0..mid) && enough(mid..w) {
                    longest = body.len();
                    best = Some((mid, body));
                }
            }
            top = y + 1;
        }
    }
    best
}

fn plan(page: &Image, lines: &[Line]) -> Result<Vec<Block>> {
    let mut heights = lines
        .iter()
        .filter(|l| l.prose.is_some())
        .map(|l| l.y.len())
        .collect::<Vec<_>>();
    heights.sort_unstable();
    let em = (*heights.get(heights.len() / 2).ok_or(ORIGINAL)?).clamp(4, 128);
    let w = page.width as usize;
    let h = page.height as usize;
    let blocks = if let Some((mid, body)) = gutter(page, lines, em) {
        let mut blocks = bands(page, lines, 0..w, 0..body.start, em);
        blocks.extend(bands(page, lines, 0..mid, body.clone(), em));
        blocks.extend(bands(page, lines, mid..w, body.clone(), em));
        blocks.extend(bands(page, lines, 0..w, body.end..h, em));
        blocks
    } else {
        bands(page, lines, 0..w, 0..h, em)
    };
    if !blocks.iter().any(|b| matches!(b, Block::Paragraph(_))) {
        return Err(ORIGINAL.into());
    }
    Ok(blocks)
}

fn book(image: &Image, blocks: Vec<Block>, scale: f32, font: f32) -> Result<Arc<Book>> {
    let mut files = HashMap::new();
    let mut html =
        String::from(r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title/></head><body>"#);
    for (i, block) in blocks.into_iter().enumerate() {
        match block {
            Block::Paragraph(s) => {
                let escaped = s
                    .replace('&', "&amp;")
                    .replace('<', "&lt;")
                    .replace('>', "&gt;");
                html.push_str(&format!("<p>{escaped}</p>"));
            }
            Block::Source(x, y) => {
                let path = format!("region-{i}.png");
                let mut pixels = Vec::with_capacity(4 * x.len() * y.len());
                for row in y.clone() {
                    let from = (row * image.width as usize + x.start) * 4;
                    pixels.extend_from_slice(&image.pixels[from..from + x.len() * 4]);
                }
                let mut bytes = vec![];
                PngEncoder::new_with_quality(
                    &mut bytes,
                    CompressionType::Fast,
                    FilterType::NoFilter,
                )
                .write_image(
                    &pixels,
                    x.len() as u32,
                    y.len() as u32,
                    ExtendedColorType::Rgba8,
                )
                .map_err(|e| e.to_string())?;
                let width = (x.len() as f32 / scale * font / 11.).round().max(1.);
                html.push_str(&format!(r#"<div style="text-align:center"><img src="{path}" style="width:{width}px;max-width:100%;height:auto"/></div>"#));
                files.insert(path, bytes);
            }
        }
    }
    html.push_str("</body></html>");
    let path = "page.xhtml".to_owned();
    let size = html.len() as u64;
    files.insert(path.clone(), html.into_bytes());
    Ok(Arc::new(
        Made {
            metadata: Metadata::default(),
            kind: Kind::Epub,
            toc: vec![],
            cover: None,
            spine: vec![MadeItem {
                path,
                xhtml: true,
                size,
            }],
            read: Box::new(move |path| files.get(path).cloned()),
        }
        .into(),
    ))
}

/// No on-disk page images or synthetic book progress. The PDF remains open.
pub fn render(pdf: &Pdf, page: usize, mut style: PageStyle) -> Result<Vec<Image>> {
    if pdf.is_comic() || page >= pdf.pages() || !(160.0..=1200.).contains(&style.width) {
        return Err(ORIGINAL.into());
    }
    let (w, h) = pdf.size(page);
    let scale = (2048. / w.max(h)).min(3.);
    if !(w * scale >= 1. && h * scale >= 1.) {
        return Err(ORIGINAL.into());
    }
    let text = pdf.text(page);
    if text.content.is_empty() || text.pieces.len() + text.protected.len() > 10000 {
        return Err(ORIGINAL.into());
    }
    let lines = lines(&text, f64::from(scale));
    let image = Painter::new(pdf).paint(page, scale, None, &Look::default());
    let blocks = plan(&image, &lines)?;
    let book = book(&image, blocks, scale, style.settings.default_font_size)?;
    drop(image);
    let s = &mut style.settings;
    s.scrolled = true;
    s.show_header = false;
    s.show_footer = false;
    s.max_inline_size = style.width;
    s.compact_margin_left_px = 20.;
    s.compact_margin_right_px = 20.;
    s.gap_percent = 0.;
    (style.vertical, style.beside) = (false, false);
    let fonts = fonts::of(s);
    let mut section = Section::load(&book, 0, &style, &fonts)?;
    let (height, step) = section.strip();
    // Cap the memory for one preview, including unusually long or malicious pages.
    if section.tiles() > 32 || style.width * height * style.scale.powi(2) > 12_000_000. {
        return Err("This page is too large for the reflow preview.".into());
    }
    let mut tiles = vec![];
    for n in 0..section.tiles() {
        let mut tile = section.paint(n);
        tile.height = tile
            .height
            .min(((height - n as f32 * step) * style.scale).ceil() as u32);
        tile.pixels
            .truncate(4 * tile.width as usize * tile.height as usize);
        if tile.height > 0 {
            tiles.push(tile);
        }
    }
    Ok(tiles)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn a_proof_mark_and_a_fraction_stay_as_printed() {
        let mut image = Image {
            width: 200,
            height: 100,
            pixels: vec![255; 200 * 100 * 4],
            opaque: true,
        };
        for (x, y) in [
            (10..150, 10..19),
            (35..95, 37..46),
            (30..100, 48..49),
            (35..95, 52..61),
            (175..181, 55..61),
            (10..140, 80..89),
        ] {
            for row in y {
                image.pixels[(200 * row + x.start) * 4..(200 * row + x.end) * 4].fill(0);
            }
        }
        let lines = [
            Line {
                x: 10..150,
                y: 9..21,
                prose: Some("Let n be an integer.".into()),
            },
            Line {
                x: 175..181,
                y: 54..62,
                prose: None,
            },
            Line {
                x: 10..140,
                y: 78..91,
                prose: Some("Now the proof is complete.".into()),
            },
        ];
        let blocks = plan(&image, &lines).unwrap();
        assert!(
            matches!(blocks.as_slice(), [Block::Paragraph(p), Block::Source(x,y), Block::Paragraph(_)]
            if p.contains(" n ") && x == &(30..181) && y == &(37..61))
        );
        assert!(plain("Let n be any integer and θ a real angle."));
        assert!(!plain("n"));
        assert!(!plain("Here is an integral ∫ of interest."));
        assert!(plan(&image, &[]).is_err());
    }

    #[test]
    fn a_real_pdf_uses_epub_layout_at_phone_and_tablet_widths() {
        let pdf =
            Pdf::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/sample-paper.pdf"))
                .unwrap();
        for page in 0..pdf.pages() {
            let style = PageStyle {
                width: 390.,
                height: 600.,
                scale: 1.5,
                paper: [255; 3],
                ink: [22; 3],
                link: [0, 0, 255],
                dark: false,
                settings: Default::default(),
                vertical: false,
                beside: false,
            };
            let scale = 2048. / pdf.size(page).1;
            let text = pdf.text(page);
            let image = Painter::new(&pdf).paint(page, scale, None, &Look::default());
            let blocks = plan(&image, &lines(&text, scale.into())).unwrap();
            let words = blocks
                .iter()
                .filter_map(|b| match b {
                    Block::Paragraph(p) => Some(p.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" ");
            if page == 0 {
                let left = words.find("The abstract should appear").unwrap();
                let bottom = words.find("These guidelines include").unwrap();
                let right = words.find("To achieve the best rendering").unwrap();
                assert!(left < bottom && bottom < right);
            }
            let narrow = render(&pdf, page, style.clone()).unwrap();
            let wide = render(
                &pdf,
                page,
                PageStyle {
                    width: 704.,
                    ..style
                },
            )
            .unwrap();
            for (tiles, width) in [(&narrow, 585), (&wide, 1056)] {
                assert!(!tiles.is_empty());
                assert!(tiles.iter().all(
                    |t| t.width == width && t.pixels.len() == (t.width * t.height * 4) as usize
                ));
                assert!(
                    tiles
                        .iter()
                        .any(|t| t.pixels.chunks_exact(4).filter(|p| ink(p)).count() > 500)
                );
            }
            let length = |tiles: &[Image]| tiles.iter().map(|t| t.height).sum::<u32>();
            assert!(length(&narrow) > length(&wide));
        }
    }
}
