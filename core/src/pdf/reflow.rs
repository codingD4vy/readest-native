//! An on-demand PDF page in the EPUB typesetter. The page is partitioned
//! along empty rows. Where ordinary prose cannot account for the ink,
//! keep the whole band as printed, including vector paths and symbols.
use super::{
    Look, Painter, Pdf, Text,
    furniture::{self, AROUND, Sheet},
};
use crate::speech::skips::{goes_on, is_cut, is_mark, marks_after};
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
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    ops::Range,
    sync::{Arc, LazyLock},
};

const ORIGINAL: &str = "This page is best read in its original layout.";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    pub math: Math,
    pub notes: Notes,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Math {
    #[default]
    Auto,
    Original,
    Text,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Notes {
    #[default]
    Auto,
    Inline,
    Popup,
    None,
}

pub struct Page<P> {
    pub tiles: Vec<P>,
    pub links: Vec<NoteLink>,
}

#[derive(Clone, Debug)]
pub struct NoteLink {
    pub rect: crate::section::Rect,
    pub number: String,
    pub text: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Role {
    Body,
    Running,
    Note,
}

struct Line {
    role: Role,
    x: Range<usize>,
    y: Range<usize>,
    prose: Option<String>,
}

fn raised(c: char) -> bool {
    "¹²³⁰⁴⁵⁶⁷⁸⁹".contains(c)
}

fn plain(text: &str, math: Math) -> bool {
    // A parenthesized year and locator can fill a line by themselves.
    static CITATION: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\([0-9]{4}[a-z]?(?:/[0-9]{4}[a-z]?)?,\s*[0-9]+(?:[–-][0-9]+)?\)[.,;:]?$")
            .unwrap()
    });
    if text.starts_with('(') && CITATION.is_match(text) {
        return true;
    }

    // One word can finish a paragraph. Require more context for arithmetic
    // and keep a raised power in its original setting.
    let mut words = text
        .split(|c: char| !c.is_alphabetic())
        .filter(|w| w.chars().count() >= 2);
    if math == Math::Original
        && (text.contains(['=', '+', '×', '÷', '−', '^'])
            || text
                .split(|c: char| !c.is_alphabetic())
                .any(|w| w.chars().count() == 1 && w.starts_with(|c| ('Α'..='ω').contains(&c)))
            || text.chars().any(|c| ('∀'..='⋿').contains(&c)))
    {
        return false;
    }
    if words.next().is_none()
        || math != Math::Text && text.contains('=') && words.take(2).count() < 2
    {
        return false;
    }
    text.char_indices().all(|(i, c)| {
        c.is_ascii_alphanumeric()
            || c.is_whitespace()
            || matches!(c, 'À'..='Ö' | 'Ø'..='ö' | 'ø'..='ɏ' | 'Α'..='ω' | 'Ѐ'..='ӿ')
            || ".,:;!?()[]’‘“”'\"-‐‑–—…%&/=".contains(c)
            || math == Math::Text && ("+−×÷±".contains(c) || ('∀'..='⋿').contains(&c))
            // A single quoted mathematical character in ordinary prose.
            || ('∀'..='⋿').contains(&c) && text[..i].ends_with(['‘', '“', '«'])
                && text[i+c.len_utf8()..].starts_with(['’', '”', '»'])
            || raised(c) && (i == 0 || text[..i].ends_with(raised) || marks_after(&text[..i]))
    })
}

// The same PDF analysis used by Clean Read Aloud. Omit repeated furniture,
// but keep the reader's footnotes, including their numbers.
fn lines(text: &Text, scale: f64, page: usize, sheets: &[Sheet], options: Options) -> Vec<Line> {
    let furniture::Parts {
        running,
        notes,
        marks,
    } = furniture::parts(page, sheets);
    let covered = |at: &Range<usize>, ranges: &[Range<usize>]| {
        ranges
            .iter()
            .any(|r| r.start <= at.start && r.end >= at.end)
    };
    let layout = text.layout();
    let to = |n: f64| (n * scale).round().max(0.) as usize;
    let page_lines = layout.lines.iter().map(|l| {
        let mut value = String::new();
        let mut end = None;
        let mut regular = true;
        let mut runs = l.runs.iter().map(|&i| &layout.runs[i]).collect::<Vec<_>>();
        runs.sort_by(|a, b| a.frame.x0.total_cmp(&b.frame.x0));
        let role = if runs.iter().all(|r| !r.angled && covered(&r.text, &running)) {
            Role::Running
        } else if options.notes != Notes::None && runs.iter().any(|r| covered(&r.text, &notes)) {
            Role::Note
        } else {
            Role::Body
        };
        let size = runs
            .iter()
            .map(|r| text.pieces[r.piece].size)
            .fold(0.0, f64::max);
        for run in runs {
            let piece = &text.pieces[run.piece];
            let part = text.content[run.text.clone()].trim();
            let reference = covered(&run.text, &marks) && part.chars().all(|c| c.is_ascii_digit());
            regular &= !run.angled
                && (reference
                    || (piece.size - size).abs() < size * 0.1
                        && l.frame.height() < run.frame.height() * 1.2);
            if let Some((x, at)) = end {
                let gap = run.frame.x0 - x;
                if !reference
                    && (gap > size * 0.14
                        || text
                            .content
                            .get(at..run.text.start)
                            .is_some_and(|s| s.chars().any(char::is_whitespace)))
                {
                    value.push(' ');
                }
                regular &= gap < size && gap > -0.2 * size;
            }
            if reference {
                for digit in part.bytes() {
                    value.push(
                        ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'][(digit - b'0') as usize],
                    );
                }
            } else {
                value.push_str(part);
            }
            end = Some((run.frame.x1, run.text.end));
        }
        Line {
            role,
            x: to(l.frame.x0)..to(l.frame.x1),
            y: to(l.frame.y0)..to(l.frame.y1),
            prose: (regular && plain(&value, options.math)).then_some(value),
        }
    });
    // A second mark in a band makes it ineligible for text replacement.
    page_lines
        .chain(text.protected.iter().map(|p| {
            let (x, y) = (to(p.x), to(p.y));
            Line {
                role: Role::Body,
                x: x..x,
                y: y..y,
                prose: None,
            }
        }))
        .collect()
}

enum Block {
    Paragraph(String),
    Note(String),
    Source(Range<usize>, Range<usize>),
}

fn ink(pixel: &[u8]) -> bool {
    pixel[..3].iter().any(|c| *c < 229)
}

fn continues(prev: &Line, next: &Line, gap: usize, em: usize) -> bool {
    if prev.role != next.role || gap > em || prev.y.len().abs_diff(next.y.len()) > em / 5 {
        return false;
    }
    let (before, after) = (
        prev.prose.as_deref().unwrap_or(""),
        next.prose.as_deref().unwrap_or(""),
    );
    if prev.role == Role::Note
        && (after.split_whitespace().next().is_some_and(is_mark) || after.starts_with(raised))
    {
        return false;
    }
    let indented = next.x.start > prev.x.start + em;
    if indented && !(prev.role == Role::Note && is_cut(before)) {
        return false;
    }
    is_cut(before) && goes_on(after) || gap <= em * 3 / 4 && prev.x.len() >= next.x.len() * 3 / 4
}

fn append(p: &mut String, s: &str) {
    if super::continues_word(p, s) {
        p.pop();
    } else if !p.ends_with(['-', '‐', '‑']) {
        p.push(' ');
    }
    p.push_str(s);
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
        let first = matches.next();
        // A page number can share the row with a running title. Never
        // discard a row that also carries body text or a protected mark.
        if first.is_some_and(|l| l.role == Role::Running)
            && matches.clone().all(|l| l.role == Role::Running)
        {
            let running: Vec<_> = first.into_iter().chain(matches.clone()).collect();
            let accounted = |x: usize, y: usize| {
                running.iter().any(|l| {
                    x + em / 4 >= l.x.start
                        && x <= l.x.end + em / 4
                        && y + em / 4 >= l.y.start
                        && y <= l.y.end + em / 4
                })
            };
            if strip.clone().all(|y| {
                row(y)
                    .enumerate()
                    .all(|(x, p)| !ink(p) || accounted(x + across.start, y))
            }) {
                previous = None;
                continue;
            }
        }
        if let Some(l) = first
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
                && continues(prev, l, gap, em)
                && let Some(Block::Paragraph(p) | Block::Note(p)) = result.last_mut()
            {
                append(p, s);
            } else if l.role == Role::Note {
                result.push(Block::Note(s.clone()));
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
    if !blocks
        .iter()
        .any(|b| matches!(b, Block::Paragraph(_) | Block::Note(_)))
    {
        return Err(ORIGINAL.into());
    }
    Ok(blocks)
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

struct Pair {
    number: String,
    body: usize,
    marker: Range<usize>,
    note: usize,
    text: String,
}

fn digits(s: &str) -> String {
    s.chars()
        .map(|c| {
            "⁰¹²³⁴⁵⁶⁷⁸⁹"
                .chars()
                .position(|n| n == c)
                .map_or(c, |n| (b'0' + n as u8) as char)
        })
        .collect()
}

// Only move a complete, numbered note after a unique, raised reference on
// this page. A cut sentence, duplicate number or ambiguous label stays put.
fn pair_notes(blocks: &[Block]) -> Vec<Pair> {
    static LABEL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\[?([0-9¹²³⁰⁴-⁹]{1,3})[\].:]?\s+(.+)$").unwrap());
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[¹²³⁰⁴-⁹]+").unwrap());
    let mut notes: HashMap<String, Option<(usize, &str)>> = HashMap::new();
    let mut markers = Vec::new();
    let mut counts = HashMap::new();
    for (i, block) in blocks.iter().enumerate() {
        match block {
            Block::Note(line) => {
                if let Some(caps) = LABEL.captures(line) {
                    let text = caps.get(2).unwrap().as_str();
                    let complete = !is_cut(text) && text.chars().any(char::is_alphabetic);
                    notes
                        .entry(digits(&caps[1]))
                        .and_modify(|v| *v = None)
                        .or_insert(complete.then_some((i, text)));
                }
            }
            Block::Paragraph(line) => {
                for m in NUMBER.find_iter(line).filter(|m| {
                    m.start() > 0
                        && m.as_str().chars().count() <= 3
                        && marks_after(&line[..m.start()])
                }) {
                    let number = digits(m.as_str());
                    *counts.entry(number.clone()).or_insert(0) += 1;
                    markers.push((number, i, m.range()));
                }
            }
            Block::Source(..) => {}
        }
    }
    markers
        .into_iter()
        .filter_map(|(number, body, marker)| {
            let (note, text) = (*notes.get(&number)?)?;
            if body >= note
                || counts[&number] != 1
                || blocks.get(note + 1).is_some_and(|next| match next {
                    Block::Note(line) => !LABEL.is_match(line),
                    Block::Source(..) => true,
                    _ => false,
                })
            {
                return None;
            }
            Some(Pair {
                number,
                body,
                marker,
                note,
                text: text.to_owned(),
            })
        })
        .collect()
}

// Resolve the actual EPUB anchor rectangles, including text wrapping and type size.
fn links(section: &mut Section, pairs: &[Pair], width: f32) -> Option<Vec<NoteLink>> {
    if pairs.is_empty() {
        return Some(Vec::new());
    }
    let height = section.strip().0;
    let anchors = section.links().to_vec();
    pairs
        .iter()
        .map(|p| {
            let id = format!("ref-{}", p.number);
            let (_, boxes) = anchors
                .iter()
                .find(|(node, _)| section.id_of(*node) == Some(&id))?;
            let rect = boxes.iter().copied().reduce(|a, b| {
                let (x, y) = (a.x.min(b.x), a.y.min(b.y));
                crate::section::Rect {
                    x,
                    y,
                    width: (a.x + a.width).max(b.x + b.width) - x,
                    height: (a.y + a.height).max(b.y + b.height) - y,
                }
            })?;
            (rect.width > 0.
                && rect.height > 0.
                && rect.x >= 0.
                && rect.x + rect.width <= width + 1.
                && rect.y >= 0.
                && rect.y + rect.height <= height + 1.)
                .then(|| NoteLink {
                    rect,
                    number: p.number.clone(),
                    text: p.text.clone(),
                })
        })
        .collect()
}

fn book(
    image: &Image,
    blocks: &[Block],
    scale: f32,
    font: f32,
    mode: Notes,
    linked: &[Pair],
) -> Result<Arc<Book>> {
    let mut files = HashMap::new();
    let mut html =
        String::from(r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title/></head><body>"#);
    for (i, block) in blocks.iter().enumerate() {
        match block {
            Block::Paragraph(s) => {
                html.push_str("<p>");
                let mut end = 0;
                for pair in linked.iter().filter(|p| p.body == i) {
                    html.push_str(&escape(&s[end..pair.marker.start]));
                    html.push_str(&format!(r##"<a id="ref-{}" href="#note-{}" style="text-decoration:underline;white-space:nowrap">{}</a>"##,
                        pair.number, pair.number, &s[pair.marker.clone()]));
                    end = pair.marker.end;
                }
                html.push_str(&escape(&s[end..]));
                html.push_str("</p>");
            }
            Block::Note(s) => {
                if let Some(pair) = linked.iter().find(|p| p.note == i) {
                    html.push_str(&format!(
                        r#"<aside id="note-{}" style="display:none">{}</aside>"#,
                        pair.number,
                        escape(s)
                    ));
                } else {
                    if mode == Notes::Inline && (i == 0 || !matches!(blocks[i - 1], Block::Note(_)))
                    {
                        html.push_str("<hr/>");
                    }
                    html.push_str(&format!("<p>{}</p>", escape(s)));
                }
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
pub fn render(pdf: &Pdf, page: usize, style: PageStyle) -> Result<Vec<Image>> {
    render_with(pdf, page, style, Options::default()).map(|p| p.tiles)
}

pub fn render_with(
    pdf: &Pdf,
    page: usize,
    style: PageStyle,
    options: Options,
) -> Result<Page<Image>> {
    render_cached(pdf, page, style, &mut HashMap::new(), options)
}

pub(crate) fn render_cached(
    pdf: &Pdf,
    page: usize,
    mut style: PageStyle,
    texts: &mut HashMap<usize, Text>,
    options: Options,
) -> Result<Page<Image>> {
    if pdf.is_comic() || page >= pdf.pages() || !(160.0..=1200.).contains(&style.width) {
        return Err(ORIGINAL.into());
    }
    let (w, h) = pdf.size(page);
    let scale = (2048. / w.max(h)).min(3.);
    if !(w * scale >= 1. && h * scale >= 1.) {
        return Err(ORIGINAL.into());
    }
    if texts.len() > 32 {
        texts.retain(|&i, _| i.abs_diff(page) < 12);
    }
    let text = texts.entry(page).or_insert_with(|| pdf.text(page));
    if text.content.is_empty() || text.pieces.len() + text.protected.len() > 10000 {
        return Err(ORIGINAL.into());
    }
    let around = page.saturating_sub(AROUND)..(page + AROUND + 1).min(pdf.pages());
    for i in around.clone() {
        texts.entry(i).or_insert_with(|| pdf.text(i));
    }
    let sheets: Vec<_> = around
        .map(|i| Sheet::of(i, pdf.size(i).1, &texts[&i]))
        .collect();
    let lines = lines(&texts[&page], f64::from(scale), page, &sheets, options);
    let image = Painter::new(pdf).paint(page, scale, None, &Look::default());
    let blocks = plan(&image, &lines)?;
    let s = &mut style.settings;
    s.scrolled = true;
    s.show_header = false;
    s.show_footer = false;
    (style.vertical, style.beside) = (false, false);
    let fonts = fonts::of(s);
    let pairs = if options.notes == Notes::Popup {
        pair_notes(&blocks)
    } else {
        Vec::new()
    };
    let load = |pairs: &[Pair]| {
        let page = book(
            &image,
            &blocks,
            scale,
            style.settings.default_font_size,
            options.notes,
            pairs,
        )?;
        Section::load(&page, 0, &style, &fonts)
    };
    let mut section = load(&pairs)?;
    let links = match links(&mut section, &pairs, style.width) {
        Some(links) => links,
        None => {
            // An invisible reference must never make the note inaccessible.
            section = load(&[])?;
            Vec::new()
        }
    };
    drop(image);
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
    Ok(Page { tiles, links })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn reflow_preferences_respect_source_and_keep_unmatched_notes_visible() {
        assert_eq!(
            serde_json::from_str::<Options>("{}").unwrap(),
            Options::default()
        );
        assert!(!plain("Let θ be a small angle.", Math::Original));
        assert!(plain("Let θ be a small angle.", Math::Auto));
        assert!(!plain("For all x ∈ S.", Math::Auto));
        assert!(plain("For all x ∈ S.", Math::Text));
        assert!(!plain("The area is x².", Math::Text));
        let mut blocks = vec![
            Block::Paragraph("The observation.¹⁷ Another.¹⁸".into()),
            Block::Note("17 See the first & second results.".into()),
            Block::Note("18 This note continues".into()),
        ];
        let pairs = pair_notes(&blocks);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].number, "17");
        assert_eq!(pairs[0].text, "See the first & second results.");
        blocks.push(Block::Note("17 Another use of this number.".into()));
        assert!(pair_notes(&blocks).is_empty());
        blocks.pop();
        blocks.insert(0, Block::Paragraph("Same number again.¹⁷".into()));
        assert!(pair_notes(&blocks).is_empty());
        blocks[0] = Block::Paragraph("We measured x².".into());
        blocks.push(Block::Note("2 A footnote.".into()));
        assert_eq!(pair_notes(&blocks).len(), 1);
    }

    #[test]
    fn short_lines_and_notes_keep_their_place() {
        let plain = |s: &str| plain(s, Math::Auto);
        assert!(plain("ture."));
        assert!(plain("(1998/2013, 246)."));
        assert!(plain("(2020a, 11–12)"));
        assert!(!plain("(1, 2)"));
        assert!(plain("The symbol ‘∀’ is read aloud."));
        assert!(plain("of record (1985/2000, 123)."));
        assert!(plain("The experiment.¹⁷ It continued."));
        assert!(!plain("The area is x²."));
        assert!(!plain("sin θ = x"));
        assert!(!plain("10⁶"));
        let mut image = Image {
            width: 240,
            height: 120,
            pixels: vec![255; 240 * 120 * 4],
            opaque: true,
        };
        let mut lines: Vec<_> = [
            (Role::Running, 60..180, 4, "CHAPTER"),
            (Role::Body, 12..220, 22, "We measured the tempera-"),
            (Role::Body, 12..60, 36, "ture.¹⁷"),
            (Role::Note, 12..220, 62, "17 This note continues"),
            (Role::Note, 27..118, 76, "here."),
            (Role::Note, 12..204, 90, "18 A separate note."),
        ]
        .into_iter()
        .map(|(role, x, top, text)| {
            for y in top..top + 8 {
                image.pixels[(240 * y + x.start) * 4..(240 * y + x.end) * 4].fill(0);
            }
            Line {
                role,
                x,
                y: top..top + 11,
                prose: Some(text.into()),
            }
        })
        .collect();
        let out = plan(&image, &lines).unwrap();
        assert!(
            matches!(out.as_slice(), [Block::Paragraph(a),Block::Note(b),Block::Note(c)]
            if a=="We measured the temperature.¹⁷" && b=="17 This note continues here." && c=="18 A separate note.")
        );
        // A drawing, even one alongside a header, must survive.
        image.pixels[(240 * 6 + 20) * 4..(240 * 6 + 25) * 4].fill(0);
        assert!(matches!(&plan(&image,&lines).unwrap()[0], Block::Source(x,_) if x.start==20));
        lines[0].role = Role::Body;
        assert!(matches!(
            &plan(&image, &lines).unwrap()[0],
            Block::Source(..)
        ));
    }

    #[test]
    fn a_proof_mark_and_a_fraction_stay_as_printed() {
        let plain = |s: &str| plain(s, Math::Auto);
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
                role: Role::Body,
                x: 10..150,
                y: 9..21,
                prose: Some("Let n be an integer.".into()),
            },
            Line {
                role: Role::Body,
                x: 175..181,
                y: 54..62,
                prose: None,
            },
            Line {
                role: Role::Body,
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
            let blocks = plan(
                &image,
                &lines(&text, scale.into(), page, &[], Options::default()),
            )
            .unwrap();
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
