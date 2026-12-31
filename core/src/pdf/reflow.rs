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
    section::Image,
};
use image::{
    ExtendedColorType, ImageEncoder,
    codecs::png::{CompressionType, FilterType, PngEncoder},
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    ops::Range,
    sync::{Arc, LazyLock, Mutex},
};

mod dialogue;
mod printed;
mod guided;
mod inline;

const ORIGINAL: &str = "This page is best read in its original layout.";

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Options {
    pub quality: Quality,
    pub math: Math,
    pub notes: Notes,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Quality {
    #[default]
    Fast,
    HighAccuracy,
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
    Auto,
    Inline,
    #[default]
    Popup,
    None,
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
    prose: Option<Prose>,
    dots: Vec<Range<usize>>,
}

/// Start in the displayed paragraph, source page, start in Text::content,
/// and length. All offsets are UTF-8 bytes. Inserted spaces have no source.
type Span = [usize; 4];

fn clipped(runs: &[Span], range: Range<usize>, offset: usize) -> impl Iterator<Item = Span> {
    runs.iter().filter_map(move |&[at, page, start, len]| {
        let left = at.max(range.start);
        let right = (at + len).min(range.end);
        (left < right).then(|| {
            [
                offset + left - range.start,
                page,
                start + (left - at),
                right - left,
            ]
        })
    })
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Prose {
    text: String,
    runs: Vec<Span>,
    // Printed ASCII digits raised by the typesetter. They align again when
    // the EPUB link uses ASCII inside <sup>.
    lifted: Vec<Span>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    small_caps: Vec<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parts: Vec<inline::Part>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    layout: Option<inline::Layout>,
    // Left edge and height in PDF points of the first and last printed line.
    first: (f64, f64),
    last: (f64, f64),
}

impl Prose {
    fn slice(&self, range: Range<usize>) -> Self {
        Self {
            text: self.text[range.clone()].into(),
            runs: clipped(&self.runs, range.clone(), 0).collect(),
            small_caps: self.small_caps.iter()
                .filter(|i| range.contains(i))
                .map(|i| i - range.start)
                .collect(),
            parts: self.parts.iter().filter_map(|part| part.slice(&range)).collect(),
            layout: self.layout,
            lifted: clipped(&self.lifted, range, 0).collect(),
            first: self.first,
            last: self.last,
        }
    }

    fn append(&mut self, next: &Self) {
        if super::continues_word(&self.text, &next.text) {
            self.text.pop();
            let end = self.text.len();
            if let Some(last) = self.parts.last_mut() {
                last.at.end = last.at.end.min(end);
                if last.at.is_empty() { self.parts.pop(); }
            }
            self.runs.retain_mut(|[at, _, _, len]| {
                *len = (*len).min(end.saturating_sub(*at));
                *len > 0
            });
        } else if !self.text.ends_with(['-', '‐', '‑']) {
            self.text.push(' ');
        }
        let shift = |&[at, page, start, len]: &Span| [self.text.len() + at, page, start, len];
        self.runs.extend(next.runs.iter().map(shift));
        self.lifted.extend(next.lifted.iter().map(shift));
        self.small_caps.extend(next.small_caps.iter().map(|i| self.text.len() + i));
        self.parts.extend(next.parts.iter().cloned().map(|mut part| {
            part.at = self.text.len() + part.at.start..self.text.len() + part.at.end;
            part
        }));
        self.text.push_str(&next.text);
        self.last = next.last;
    }
}

fn raised(c: char) -> bool {
    "¹²³⁰⁴⁵⁶⁷⁸⁹".contains(c)
}

// Only relax Prefer text for notation embedded in prose. A bare operator
// might be multiplication, a conjugate in an equation or part of a diagram.
fn inline_notation(text: &str) -> bool {
    static STAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\p{L}\*\B").unwrap());
    static COMPARISON: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\b\p{L}\* [<>] \p{L}\b|\b\p{L} [<>] \p{L}\*\B").unwrap());

    text.split(|c: char| !c.is_alphabetic())
        .filter(|w| w.chars().count() >= 3)
        .nth(2)
        .is_some()
        && !text.chars().any(|c| "=+−×÷±".contains(c) || ('∀'..='⋿').contains(&c))
        && STAR.find_iter(text).count() == text.matches('*').count()
        && match text.matches(['<', '>']).count() {
            0 => true,
            1 => COMPARISON.is_match(text),
            _ => false,
        }
}

// A citation can wrap just before its year or after the author's name
// inside parentheses. Only detected notes accept incomplete citations.
fn citation_tail(text: &str) -> bool {
    static YEAR: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^\(?[0-9]{4}[a-z]?(?:/[0-9]{4}[a-z]?)?(?:,\s*[0-9]+(?:[–-][0-9]+)?)?\)[.,;:]?$").unwrap()
    });
    YEAR.is_match(text)
}

fn plain(text: &str, math: Math) -> bool {
    // Outside a note require both the opening parenthesis and a locator.
    if text.starts_with('(') && text.contains(',') && citation_tail(text) {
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
    let inline = math == Math::Text && text.contains('*') && inline_notation(text);
    text.char_indices().all(|(i, c)| {
        c.is_ascii_alphanumeric()
            || c.is_whitespace()
            || matches!(c, 'À'..='Ö' | 'Ø'..='ö' | 'ø'..='ɏ' | 'Α'..='ω' | 'Ѐ'..='ӿ')
            || ".,:;!?()[]’‘“”'\"-‐‑–—…%&/=\u{ad}".contains(c)
            || inline && matches!(c, '*' | '<' | '>')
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
        let edge = (l.frame.x0, l.frame.height());
        let mut prose = Prose {
            first: edge,
            last: edge,
            ..Default::default()
        };
        let value = &mut prose.text;
        let mut end: Option<(f64, usize)> = None;
        let mut regular = true;
        let mut visible = true;
        let mut dots = Vec::new();
        let mut runs = l.runs.iter().map(|&i| &layout.runs[i]).collect::<Vec<_>>();
        runs.sort_by(|a, b| a.frame.x0.total_cmp(&b.frame.x0));
        let side = runs.len() == 1
            && l.frame.height() > 10. * l.frame.width()
            && furniture::repeated_side(page, &runs[0].text, sheets);
        let role = if side || runs.iter().all(|r| !r.angled && covered(&r.text, &running)) {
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
            visible &= !piece.invisible;
            if visible && regular {
                dots.extend(text.dotted_letters(piece).map(|r| to(r.x0)..to(r.x1)));
            }
            let raw = &text.content[run.text.clone()];
            let part = raw.trim();
            let reference = covered(&run.text, &marks)
                && part.split(',').all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()));
            // A text asterisk next to a variable can be set with a smaller
            // face. Keep position-dependent scripts and stacked math protected.
            let star = options.math == Math::Text
                && part == "*"
                && value.ends_with(char::is_alphabetic)
                && end.is_some_and(|(x, _)| (run.frame.x0 - x).abs() < size * 0.25);
            regular &= !run.angled
                && (reference || star
                    || (piece.size - size).abs() < size * 0.1
                        && l.frame.height() < run.frame.height() * 1.2);
            if let Some((x, at)) = end {
                let gap = run.frame.x0 - x;
                if !reference && !star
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
            let start = run.text.start + raw.len() - raw.trim_start().len();
            let span = [value.len(), page, start, part.len()];
            if reference {
                // A raised run can contain several links. Track each number
                // separately because superscript digits expand in UTF-8.
                let mut source = start;
                for number in part.split(',') {
                    if source != start {
                        prose.runs.push([value.len(), page, source, 1]);
                        value.push(',');
                        source += 1;
                    }
                    prose.lifted.push([value.len(), page, source, number.len()]);
                    for digit in number.bytes() {
                        value.push(['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'][(digit - b'0') as usize]);
                    }
                    source += number.len();
                }
            } else if !part.is_empty() {
                prose.runs.push(span);
                let caps = &text.small_caps;
                let at = caps.partition_point(|&i| i < start);
                prose.small_caps.extend(
                    caps[at..].iter()
                        .take_while(|&&i| i < start + part.len())
                        .map(|i| value.len() + i - start),
                );
                value.push_str(part);
            }
            end = Some((run.frame.x1, run.text.end));
        }
        // A scan can hide a misread symbol in an otherwise plausible sentence.
        // Only trust the new inline notation when the PDF painted the text.
        regular &= visible || !value.contains('*');
        // Keep selection offsets identical to the original PDF. The soft
        // hyphen lives only in the paragraph and append removes it at a wrap.
        let mut right = l.frame.x1;
        if options.quality == Quality::HighAccuracy && regular && visible
            && value.ends_with(char::is_alphabetic)
            && let Some((_, at)) = end
            && let Ok(i) = text.soft_breaks.binary_search_by_key(&at, |b| b.0)
        {
            let tip = text.soft_breaks[i].1;
            if (right..=right + size * 0.6).contains(&tip.x)
                && (tip.y - l.frame.center().y).abs() < size * 0.4
            {
                right = tip.x;
                value.push('\u{ad}');
            }
        }
        // Keep a detached note number only when the same page has its
        // raised reference. The strip must also contain the note text.
        let label = options.quality == Quality::HighAccuracy && role == Role::Note
            && (1..=3).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit())
            && marks.iter().any(|m| text.content[m.clone()].trim() == value);
        Line {
            role,
            x: to(l.frame.x0)..to(right),
            y: to(l.frame.y0)..to(l.frame.y1),
            dots,
            prose: (!side && regular && (label || plain(value, options.math) || role == Role::Note && citation_tail(value))).then_some(prose),
        }
    });
    // A second mark in a band makes it ineligible for text replacement.
    let mut lines: Vec<_> = page_lines
        .chain(text.protected.iter().map(|p| {
            let (x, y) = (to(p.x), to(p.y));
            Line {
                role: Role::Body,
                x: x..x,
                y: y..y,
                dots: Vec::new(),
                prose: None,
            }
        }))
        .collect();
    if options.quality == Quality::HighAccuracy {
        dialogue::mark(&mut lines);
    }
    lines
}

#[derive(Clone, Serialize, Deserialize)]
enum Block {
    Paragraph(Prose),
    Note(Prose),
    Source(Range<usize>, Range<usize>),
}

fn ink(pixel: &[u8]) -> bool {
    pixel[..3].iter().any(|c| *c < 229)
}

fn continues(prev: &Line, next: &Line, gap: usize, em: usize) -> bool {
    if prev.prose.as_ref().is_some_and(|p| p.layout == Some(inline::Layout::Heading))
        || next.prose.as_ref().is_some_and(|p| p.layout.is_some()) { return false; }
    if prev.role != next.role || gap > em || prev.y.len().abs_diff(next.y.len()) > em / 5 {
        return false;
    }
    let (before, after) = (
        prev.prose.as_ref().map_or("", |p| p.text.as_str()),
        next.prose.as_ref().map_or("", |p| p.text.as_str()),
    );
    if prev.role == Role::Note
        && (after.split_whitespace().next().is_some_and(is_mark) || after.starts_with(raised))
    {
        return false;
    }
    let indented = next.x.start > prev.x.start + em;
    let turn = dialogue::turn(prev) && next.x.start <= prev.x.start + 3 * em;
    if indented && !turn && !(prev.role == Role::Note && is_cut(before)) {
        return false;
    }
    is_cut(before) && goes_on(after) || gap <= em * 3 / 4 && prev.x.len() >= next.x.len() * 3 / 4
}

fn detached_note(a: &Line, b: &Line) -> Option<Prose> {
    let (label, body) = (a.prose.as_ref()?, b.prose.as_ref()?);
    let em = b.y.len();
    if a.role != Role::Note || b.role != Role::Note
        || !label.text.bytes().all(|c| c.is_ascii_digit()) || !body.text.chars().any(char::is_alphabetic)
        || a.y.start.abs_diff(b.y.start) > em / 6 || a.y.len().abs_diff(em) > em / 6
        || a.x.end > b.x.start || b.x.start - a.x.end > em * 5 / 4
    {
        return None;
    }
    let mut note = label.clone();
    note.append(body);
    Some(note)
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
    // On a short line without ascenders, the dots on i and j can be
    // separated from every stem by blank rows. Require the PDF glyph boxes
    // to account for the entire detached strip before joining it.
    let dotted = |top: &Range<usize>, y: usize| {
        top.len() <= em / 4 && y - top.end <= em / 4 && lines.iter().any(|l| {
            l.prose.is_some() && !l.dots.is_empty()
                && l.y.contains(&top.start) && l.y.contains(&y)
                && top.clone().all(|v| row(v).enumerate().all(|(x, p)| {
                    !ink(p) || l.dots.iter().any(|r| r.contains(&(x + across.start)))
                }))
        })
    };
    let mut strips: Vec<Range<usize>> = Vec::new();
    for y in down {
        if row(y).any(ink) {
            if let Some(last) = strips.last_mut().filter(|last| y <= last.end + em / 14 || dotted(last, y)) {
                last.end = y + 1;
            } else {
                strips.push(y..y + 1);
            }
        }
    }
    let mut result = Vec::new();
    let mut previous: Option<&Line> = None;
    let mut bottom = 0;
    if lines.iter().any(|l| l.role == Role::Note || l.prose.as_ref().is_some_and(|p| p.parts.iter().any(inline::Part::is_ink))) {
        strips = strips.into_iter()
            .flat_map(|strip| inline::divide(strip, &across, lines, image, em))
            .collect();
    }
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
        let second = matches.next();
        let note = first.zip(second).and_then(|(a, b)| detached_note(a, b));
        if let Some(first) = first
            && matches.next().is_none()
            && (second.is_none() || note.is_some())
            && let l = second.unwrap_or(first)
            && let Some(candidate) = note.as_ref().or(l.prose.as_ref())
            && !candidate.text.bytes().all(|b| b.is_ascii_digit())
            && first.x.start >= across.start
            && l.x.end <= across.end
            && first.x.start.abs_diff(left) <= em / 3
            && l.x.end.abs_diff(right) <= em / 3
            && strip.len() <= l.y.len() * 6 / 5
            && strip.len() >= l.y.len() / 3
            && let Some(s) = inline::fit(candidate, image, &strip)
        {
            if note.is_none()
                && let Some(prev) = previous
                && continues(prev, l, gap, em)
                && let Some(Block::Paragraph(p) | Block::Note(p)) = result.last_mut()
            {
                p.append(&s);
            } else if l.role == Role::Note {
                result.push(Block::Note(s.into_owned()));
            } else {
                result.push(Block::Paragraph(s.into_owned()));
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

// A vertical running line can bridge every blank row in the body. Exclude
// its margin only if all the ink there belongs to it, with a clear gutter.
fn reading_area(page: &Image, lines: &[Line], em: usize) -> Range<usize> {
    let (w, h) = (page.width as usize, page.height as usize);
    let mut area = 0..w;
    for l in lines.iter().filter(|l| l.role == Role::Running && l.y.len() > h / 4 && l.y.len() > 10 * l.x.len()) {
        let margin = if l.x.start > w * 9 / 10 {
            l.x.start.saturating_sub(em)..w
        } else if l.x.end < w / 10 {
            0..(l.x.end + em).min(w)
        } else {
            continue;
        };
        if margin.is_empty() || lines.iter().any(|other| {
            !std::ptr::eq(other, l) && other.x.end >= margin.start && other.x.start < margin.end
        }) {
            continue;
        }
        let pad = em / 4;
        let isolated = (0..h).all(|y| {
            page.pixels[(y*w+margin.start)*4..(y*w+margin.end)*4].chunks_exact(4).enumerate().all(|(i, p)| {
                let x = margin.start + i;
                !ink(p) || x + pad >= l.x.start && x <= l.x.end + pad
                    && y + pad >= l.y.start && y <= l.y.end + pad
            })
        });
        if isolated {
            if margin.start == 0 { area.start = margin.end; } else { area.end = margin.start; }
        }
    }
    area
}

/// A title or a footer can span two columns. Search for a sustained clear
/// gutter in the body and move its ends to blank rows so the cuts never
/// cross a painted glyph. Require substantial prose on both sides.
fn gutter(page: &Image, lines: &[Line], em: usize, area: Range<usize>) -> Option<(usize, Range<usize>)> {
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
                while !body.is_empty() && !clear(body.start, area.clone()) {
                    body.start += 1;
                }
                while !body.is_empty() && !clear(body.end - 1, area.clone()) {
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
    let area = reading_area(page, lines, em);
    let h = page.height as usize;
    let blocks = if let Some((mid, body)) = gutter(page, lines, em, area.clone()) {
        let mut blocks = bands(page, lines, area.clone(), 0..body.start, em);
        blocks.extend(bands(page, lines, area.start..mid, body.clone(), em));
        blocks.extend(bands(page, lines, mid..area.end, body.clone(), em));
        blocks.extend(bands(page, lines, area, body.end..h, em));
        blocks
    } else {
        dialogue::margins(page, lines, &area, em)
            .unwrap_or_else(|| bands(page, lines, area, 0..h, em))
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

fn note_label(line: &str) -> Option<(&str, &str)> {
    static LABEL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\[?([0-9¹²³⁰⁴-⁹]{1,3})[\].:]?\s+(.+)$").unwrap());
    if let Some(caps) = LABEL.captures(line) {
        return Some((caps.get(1)?.as_str(), caps.get(2)?.as_str()));
    }
    // A raised marker can touch the first word. Ordinary digits still need a separator.
    let text = line.trim_start_matches(raised);
    let number = &line[..line.len() - text.len()];
    ((1..=3).contains(&number.chars().count()) && text.starts_with(char::is_alphabetic))
        .then_some((number, text))
}

// Only move a complete, numbered note after a unique, raised reference.
// A cut sentence, duplicate number or ambiguous label stays put.
fn pair_notes(blocks: &[Block]) -> Vec<Pair> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[¹²³⁰⁴-⁹]+").unwrap());
    let mut notes: HashMap<String, Option<usize>> = HashMap::new();
    let mut markers = Vec::new();
    let mut counts = HashMap::new();
    for (i, block) in blocks.iter().enumerate() {
        match block {
            Block::Note(line) => {
                if let Some((number, text)) = note_label(&line.text) {
                    let complete = !is_cut(text) && text.chars().any(char::is_alphabetic);
                    notes
                        .entry(digits(number))
                        .and_modify(|v| *v = None)
                        .or_insert(complete.then_some(i));
                }
            }
            Block::Paragraph(line) => {
                let line = &line.text;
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
            let note = (*notes.get(&number)?)?;
            if body >= note
                || counts[&number] != 1
                || blocks.get(note + 1).is_some_and(|next| match next {
                    Block::Note(line) => note_label(&line.text).is_none(),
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
            })
        })
        .collect()
}

fn can_join(a: &Prose, b: &Prose) -> bool {
    let ((x, em), (left, size)) = (a.last, b.first);
    a.layout != Some(inline::Layout::Heading) && b.layout.is_none()
        && is_cut(&a.text)
        && a.text.chars().any(char::is_lowercase)
        && !a.text.ends_with(raised)
        && goes_on(&b.text)
        && !b.text.starts_with(|c: char| c.is_numeric())
        && (em - size).abs() <= 0.14 * em
        && (x - left).abs() <= 1.5 * em
}

fn sentences(s: &str) -> impl DoubleEndedIterator<Item = usize> + '_ {
    s.char_indices().filter_map(|(i, c)| {
        (c == ' '
            && s[..i].ends_with(['.', '!', '?'])
            && s[i + 1..].starts_with(char::is_uppercase))
        .then_some(i)
    })
}

// Decide each boundary from the two original plans. A jump to the following
// page must make exactly the same decision as turning forward from this one.
fn join(left: &[Block], right: &[Block], here: &mut [Block], on_left: bool) {
    let last = left.iter().rposition(|b| !matches!(b, Block::Note(_)));
    let Some(i) = last else { return };
    if let Some(Block::Note(a)) = left.last()
        && let Some(j) = right.iter().position(|b| matches!(b, Block::Note(_)))
        && j > 0
        && let Block::Note(b) = &right[j]
        && note_label(&a.text).is_some()
        && note_label(&b.text).is_none()
        && !is_cut(&b.text)
        && can_join(a, b)
    {
        if on_left {
            if let Some(Block::Note(note)) = here.last_mut() {
                note.append(b);
            }
        } else {
            here[j] = Block::Note(Prose::default());
        }
    }

    let (Block::Paragraph(a), Some(Block::Paragraph(b))) = (&left[i], right.first()) else {
        return;
    };
    if !can_join(a, b) {
        return;
    }
    // Prefer the whole continuing paragraph, but leave content at every
    // printed page. Never move a note reference away from its note.
    let other = right[1..].iter().any(|b| !matches!(b, Block::Note(_)));
    let cut = super::continues_word(&a.text, &b.text);
    let take = other
        .then_some(b.text.len())
        .or_else(|| sentences(&b.text).next());
    // If the first paragraph itself continues the page before, it may
    // already belong to that page. Leave at least one independent block.
    let independent = left[..i].iter().enumerate().any(|(k, b)| match b {
        Block::Paragraph(p) => k != 0 || !goes_on(&p.text),
        Block::Source(..) => true,
        Block::Note(_) => false,
    });
    let give = independent
        .then_some(0)
        .or_else(|| sentences(&a.text).next_back().map(|at| at + 1))
        .or_else(|| {
            a.text
                .rfind(' ')
                .filter(|_| cut && !b.text.contains(' '))
                .map(|at| at + 1)
        });
    let give = give.filter(|&at| (i > 0 || !goes_on(&a.text)) && !a.text[at..].contains(raised));
    let take = take.filter(|&to| !b.text[..to].contains(raised));
    if take.is_none()
        && let Some(at) = give
    {
        if on_left {
            here[i] = Block::Paragraph(a.slice(0..at.saturating_sub(1)));
        } else {
            let mut start = a.slice(at..a.text.len());
            start.append(b);
            here[0] = Block::Paragraph(start);
        }
    } else if let Some(to) = take.or_else(|| {
        b.text
            .find(' ')
            .filter(|&at| cut && !b.text[..at].contains(raised))
    }) {
        if on_left {
            if let Block::Paragraph(end) = &mut here[i] {
                end.append(&b.slice(0..to));
            }
        } else {
            here[0] = Block::Paragraph(b.slice((to + 1).min(b.text.len())..b.text.len()));
        }
    }
}

impl Prose {
    // The text already contains capitals. Use the reader's relative size,
    // without changing their spelling or splitting a selectable word.
    fn unstyled(&self, range: Range<usize>) -> String {
        use unicode_segmentation::UnicodeSegmentation;
        let text = &self.text[range.clone()];
        if self.small_caps.is_empty() {
            return escape(text);
        }
        let mut html = String::new();
        let mut end = 0;
        for (i, word) in text.unicode_word_indices() {
            let start = range.start + i;
            if !word.bytes().all(|c| c.is_ascii_uppercase())
                || !(start..start + word.len()).all(|j| self.small_caps.binary_search(&j).is_ok())
            {
                continue;
            }
            html.push_str(&escape(&text[end..i]));
            html.push_str("<small>");
            html.push_str(word);
            html.push_str("</small>");
            end = i + word.len();
        }
        html.push_str(&escape(&text[end..]));
        html
    }

    // The offsets on a linked paragraph count the visible digits, not their
    // longer superscript spellings or the bytes of the XHTML markup.
    fn paragraph<'a>(&self, class: &str, links: impl Iterator<Item = &'a Pair>) -> String {
        let mut spans = Vec::new();
        let mut html = String::new();
        let (mut end, mut shown) = (0, 0);
        let mut links = links.peekable();
        let mut grouped = false;
        while let Some(pair) = links.next() {
            let piece = end..pair.marker.start;
            html.push_str(&self.inline(piece.clone()));
            spans.extend(clipped(&self.runs, piece.clone(), shown));
            shown += piece.len();
            let more = links.peek().is_some_and(|next| &self.text[pair.marker.end..next.marker.start] == ",");
            if !grouped {
                html.push_str(if more { r#"<sup epub:type="noteref">"# } else { "<sup>" });
            }
            html.push_str(&format!(
                r##"<a epub:type="noteref" id="ref-{}" href="#note-{}">{}</a>"##,
                pair.number, pair.number, pair.number
            ));
            if !more {
                html.push_str("</sup>");
            }
            grouped = more;
            for [at, p, s, n] in clipped(&self.lifted, pair.marker.clone(), 0) {
                let digits = self.text[pair.marker.start..pair.marker.start + at]
                    .chars()
                    .count();
                spans.push([shown + digits, p, s, n]);
            }
            shown += pair.number.len();
            end = pair.marker.end;
        }
        html.push_str(&self.inline(end..self.text.len()));
        spans.extend(clipped(&self.runs, end..self.text.len(), shown));
        let style = match self.layout {
            Some(inline::Layout::Heading) => r#" style="font-weight:bold;font-size:1.2em""#,
            Some(inline::Layout::Item) => r#" style="text-indent:1em""#,
            Some(inline::Layout::Turn) | None => "",
        };
        format!(
            "<p{class}{style} data-pdf='{}'>{html}</p>",
            serde_json::to_string(&spans).unwrap()
        )
    }
}

type Files = HashMap<String, Vec<u8>>;

fn physical(
    pdf: &Pdf,
    page: usize,
    texts: &mut HashMap<usize, Text>,
    options: Options,
) -> Result<(Vec<Block>, Image, Vec<Line>)> {
    let (w, h) = pdf.size(page);
    let scale = (2048. / w.max(h)).min(3.);
    if !(w * scale >= 1. && h * scale >= 1.) {
        return Err(ORIGINAL.into());
    }
    if texts.len() > 32 {
        texts.retain(|&i, _| i.abs_diff(page) < 12);
    }
    let image = Painter::new(pdf).paint(page, scale, None, &Look::default());
    let text = texts.entry(page).or_insert_with(|| pdf.extract_text(page, true));
    let page_lines = if text.content.is_empty() || text.pieces.len() + text.protected.len() > 10000 {
        Vec::new()
    } else {
        let around = page.saturating_sub(AROUND)..(page + AROUND + 1).min(pdf.pages());
        for i in around.clone() {
            texts.entry(i).or_insert_with(|| pdf.extract_text(i, true));
        }
        let sheets: Vec<_> = around
            .map(|i| Sheet::of(i, pdf.size(i).1, &texts[&i]))
            .collect();
        lines(&texts[&page], f64::from(scale), page, &sheets, options)
    };
    // A scan or cover is still a page in the reading order.
    let blocks = plan(&image, &page_lines).unwrap_or_else(|_| {
        vec![Block::Source(
            0..image.width as usize,
            0..image.height as usize,
        )]
    });
    Ok((blocks, image, page_lines))
}

#[derive(Default)]
struct Cache {
    detector: super::model::Detector,
    texts: HashMap<usize, Text>,
    plans: HashMap<usize, Arc<Vec<Block>>>,
    pages: VecDeque<(usize, Files)>,
    store: Option<super::plans::Store>,
    preparing: bool,
}

// Treat invalid persisted offsets as a cache miss, before slicing strings or
// source pixels. Only unjoined physical pages are written.
fn valid(blocks: &[Block], pdf: &Pdf, page: usize) -> bool {
    let (w, h) = pdf.size(page);
    let scale = (2048. / w.max(h)).min(3.);
    !blocks.is_empty()
        && blocks.iter().all(|b| match b {
            Block::Paragraph(p) | Block::Note(p) => {
                (!p.runs.is_empty() || p.parts.iter().any(inline::Part::is_ink))
                    && inline::valid(p, page, (w * scale) as usize, (h * scale) as usize)
                    && p.runs.iter().chain(&p.lifted).all(|&[at, i, start, len]| {
                        i == page
                            && len > 0
                            && p.text.is_char_boundary(at)
                            && len <= p.text.len() - at
                            && start.checked_add(len).is_some()
                    })
            }
            Block::Source(x, y) => {
                !x.is_empty()
                    && !y.is_empty()
                    && x.end <= (w * scale) as usize
                    && y.end <= (h * scale) as usize
            }
        })
}

impl Cache {
    fn load(
        &mut self,
        pdf: &Pdf,
        page: usize,
        options: Options,
    ) -> Result<(Arc<Vec<Block>>, Option<Image>)> {
        if let Some(blocks) = self.plans.get(&page) {
            return Ok((blocks.clone(), None));
        }
        let saved = self.store.as_ref().and_then(|s| s.load::<Vec<Block>>(page));
        let (blocks, image) = if let Some(plan) = saved.filter(|b| valid(b, pdf, page)) {
            (plan, None)
        } else {
            let (mut blocks, image, mut lines) = physical(pdf, page, &mut self.texts, options)?;
            // A partial book remains readable offline. A temporary Fast page
            // must never be saved as a completed High Accuracy page.
            let mut persist = true;
            let text = &self.texts[&page];
            if options.quality == Quality::HighAccuracy
                && (guided::needed(&blocks, &image) || blocks.iter().any(|b| matches!(b, Block::Paragraph(_))) && inline::needed(text, options)) {
                match self.detector.detect(&image) {
                    Ok(rows) => {
                        let (w, h) = pdf.size(page);
                        let scale = (2048. / w.max(h)).min(3.);
                        if inline::refine(text, &mut lines, &rows, scale, page, options)
                            && let Ok(updated) = plan(&image, &lines)
                        {
                            blocks = updated;
                        }
                        blocks = guided::split(&image, blocks, &rows, &lines);
                    }
                    Err(e) if self.preparing => return Err(e),
                    Err(_) => persist = false,
                }
            } else if options.quality == Quality::HighAccuracy && options.math != Math::Original {
                // A fully reflowed page skips detection. Its font evidence
                // is just as reliable as on a page with an image.
                for block in &mut blocks {
                    if let Block::Paragraph(p) = block {
                        inline::style(text, p);
                    }
                }
            }
            if persist && let Some(store) = &self.store {
                let original = matches!(blocks.as_slice(), [Block::Source(..)]);
                // A read can always continue when the disk is full. An
                // explicit preparation request must report the failure.
                if let Err(e) = store.save(page, &blocks, original)
                    && self.preparing
                {
                    return Err(e.to_string());
                }
            }
            (blocks, Some(image))
        };
        let blocks = Arc::new(blocks);
        self.plans.insert(page, blocks.clone());
        Ok((blocks, image))
    }
}

pub(super) fn prepare(
    pdf: &Pdf,
    options: Options,
    store: &super::plans::Store,
    pages: impl Iterator<Item = usize>,
) -> Result<()> {
    let mut cache = Cache {
        store: Some(store.clone()),
        preparing: true,
        ..Default::default()
    };
    for page in pages.filter(|&p| p < pdf.pages()) {
        cache.load(pdf, page, options)?;
        cache.plans.clear();
    }
    Ok(())
}

fn crop(image: &Image, x: &Range<usize>, y: &Range<usize>) -> Result<Vec<u8>> {
    if x.is_empty()
        || y.is_empty()
        || x.end > image.width as usize
        || y.end > image.height as usize
    {
        return Err(ORIGINAL.into());
    }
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
    Ok(bytes)
}

fn chapter(pdf: &Pdf, page: usize, cache: &mut Cache, options: Options) -> Result<Files> {
    cache.plans.retain(|&i, _| i.abs_diff(page) <= 3);
    let (original, mut image) = cache.load(pdf, page, options)?;
    let mut blocks = original.as_ref().clone();
    if page > 0
        && (matches!(blocks.first(), Some(Block::Paragraph(p)) if goes_on(&p.text))
            || blocks
                .iter()
                .any(|b| matches!(b, Block::Note(p) if note_label(&p.text).is_none())))
        && let Ok((before, _)) = cache.load(pdf, page - 1, options)
    {
        join(&before, &original, &mut blocks, false);
    }
    let last_body = original.iter().rfind(|b| !matches!(b, Block::Note(_)));
    if page + 1 < pdf.pages()
        && (matches!(last_body, Some(Block::Paragraph(p)) if is_cut(&p.text))
            || matches!(original.last(), Some(Block::Note(p)) if is_cut(&p.text)))
        && let Ok((after, _)) = cache.load(pdf, page + 1, options)
    {
        join(&original, &after, &mut blocks, true);
    }
    blocks.retain(|b| !matches!(b, Block::Paragraph(p) | Block::Note(p) if p.text.is_empty()));
    // Resolve wrapped endings here so previously prepared pages benefit too.
    if options.math != Math::Original {
        let (w, h) = pdf.size(page);
        let scale = f64::from((2048. / w.max(h)).min(3.));
        for i in (1..blocks.len()).rev() {
            let [Block::Paragraph(p), Block::Source(x, y)] = &mut blocks[i - 1..=i] else { continue };
            let em = p.last.1 * scale;
            if x.len() as f64 > 4. * em || y.len() as f64 > 1.35 * em { continue }
            let text = cache.texts.entry(page).or_insert_with(|| pdf.extract_text(page, true));
            if let Some(tail) = inline::wrapped(p, text, scale, page, x, y) {
                p.append(&tail);
                blocks.remove(i);
            }
        }
    }
    let titles: Vec<_> = pdf.toc.iter().filter(|t| t.section == page).map(|t| t.label.as_str()).collect();
    if !titles.is_empty() {
        for block in &mut blocks {
            if let Block::Paragraph(p) = block
                && p.layout.is_none()
                && p.runs.iter().all(|r| r[1] == page)
                && !p.parts.iter().any(inline::Part::is_ink)
                && printed::matches_title(&p.text, &titles)
            {
                p.layout = Some(inline::Layout::Heading);
            }
        }
    }
    if !titles.is_empty() && blocks.iter().any(|b| matches!(b, Block::Source(..))) {
        let (w, h) = pdf.size(page);
        let scale = (2048. / w.max(h)).min(3.);
        let text = cache.texts.entry(page).or_insert_with(|| pdf.extract_text(page, true));
        let raster = image.get_or_insert_with(|| Painter::new(pdf).paint(page, scale, None, &Look::default()));
        printed::headings(&mut blocks, &titles, page, text, raster, scale.into());
    }
    let linked = if options.notes == Notes::Popup {
        pair_notes(&blocks)
    } else {
        Vec::new()
    };
    let mut files = HashMap::new();
    let mut html = String::from(
        r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" data-pdf-reflow=""><head><title/><style>img{image-rendering:pixelated}</style></head><body>"#,
    );
    if cache.texts.len() > 32 {
        cache.texts.retain(|&i, _| i.abs_diff(page) < 12);
    }
    let faces = std::cell::OnceCell::new();
    let mut used = Vec::new();
    let mut adjacent = HashMap::new();
    for block in &blocks {
        if let Block::Paragraph(p) | Block::Note(p) = block {
            for part in &p.parts {
                if let inline::Kind::Ink(c) = &part.kind {
                    let paint = |n| {
                        let (w, h) = pdf.size(n);
                        Painter::new(pdf).paint(n, (2048. / w.max(h)).min(3.), None, &Look::default())
                    };
                    let raster = if c.page == page {
                        image.get_or_insert_with(|| paint(page))
                    } else {
                        adjacent.entry(c.page).or_insert_with(|| paint(c.page))
                    };
                    files.insert(format!("{}.png", c.id()), crop(raster, &c.x, &c.y)?);
                }
            }
            used.extend(p.runs.iter().chain(&p.lifted).filter(|r| r[1] == page).map(|r| r[2]..r[2] + r[3]));
        }
    }
    for (i, block) in blocks.iter().enumerate() {
        match block {
            Block::Paragraph(s) => {
                html.push_str(&s.paragraph("", linked.iter().filter(|p| p.body == i)));
            }
            Block::Note(s) => {
                if let Some(pair) = linked.iter().find(|p| p.note == i) {
                    html.push_str(&format!(
                        r#"<aside epub:type="footnote" id="note-{}">{}</aside>"#,
                        pair.number,
                        s.paragraph("", std::iter::empty())
                    ));
                } else {
                    if options.notes == Notes::Inline
                        && (i == 0 || !matches!(blocks[i - 1], Block::Note(_)))
                    {
                        html.push_str("<hr/>");
                    }
                    html.push_str(&s.paragraph(r#" class="footnote""#, std::iter::empty()));
                }
            }
            Block::Source(x, y) => {
                let (w, h) = pdf.size(page);
                let scale = (2048. / w.max(h)).min(3.);
                let image = image.get_or_insert_with(|| {
                    Painter::new(pdf).paint(page, scale, None, &Look::default())
                });
                let path = format!("region-{i}.png");
                let bytes = crop(image, x, y)?;
                let width = x.len() as f32 / scale / 11.;
                // The whole-page fallback has no reliable reading order.
                let layer = if x.len() == image.width as usize && y.len() == image.height as usize {
                    String::new()
                } else {
                    let text = cache.texts.entry(page).or_insert_with(|| pdf.extract_text(page, true));
                    printed::layer(text, page, i, scale, x, y, &mut used, &faces)
                };
                html.push_str(&format!(r#"<div style="text-align:center"><img id="ink-{i}" src="{path}" style="width:{width}em;max-width:100%;height:auto"/>{layer}</div>"#));
                files.insert(path, bytes);
            }
        }
    }
    html.push_str("</body></html>");
    files.insert("page.xhtml".into(), html.into_bytes());
    Ok(files)
}

/// Use the same virtual EPUB as other imported formats. One spine slot per
/// PDF page keeps the section of every CFI meaningful in either view.
pub fn book(pdf: Arc<Pdf>, options: Options) -> Arc<Book> {
    stored(pdf, options, None)
}

pub(crate) fn stored(
    pdf: Arc<Pdf>,
    options: Options,
    store: Option<super::plans::Store>,
) -> Arc<Book> {
    let spine = (0..pdf.pages())
        .map(|i| MadeItem {
            path: format!("{i}/page.xhtml"),
            xhtml: true,
            size: crate::epub::LOCATION,
        })
        .collect();
    let toc = pdf.toc.clone();
    // The layout workers can request both XHTML and relative images. Share
    // the extracted text and keep just a few rendered pages in memory.
    let cache = Mutex::new(Cache {
        store,
        ..Default::default()
    });
    let read = Box::new(move |path: &str| {
        let (dir, name) = path.split_once('/')?;
        let page = dir.parse::<usize>().ok().filter(|&i| i < pdf.pages())?;
        let mut cache = crate::library::lock(&cache);
        if let Some((_, files)) = cache.pages.iter().find(|(i, _)| *i == page) {
            return files.get(name).cloned();
        }
        let files = chapter(&pdf, page, &mut cache, options).ok()?;
        let bytes = files.get(name).cloned();
        if cache.pages.len() == 3 {
            cache.pages.pop_front();
        }
        cache.pages.push_back((page, files));
        bytes
    });
    let mut book: Book = Made {
        metadata: Metadata::default(),
        kind: Kind::Epub,
        toc,
        cover: None,
        spine,
        read,
    }.into();
    book.pdf_reflow = true;
    Arc::new(book)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{fonts, section::Section, style::PageStyle};
    use std::path::Path;

    impl From<&str> for Prose {
        fn from(s: &str) -> Self {
            Self {
                text: s.into(),
                first: (60., 12.),
                last: (60., 12.),
                ..Default::default()
            }
        }
    }

    #[test]
    fn continuation_only_pages_keep_text_in_both_slots() {
        let stitch = |a: &str, b: &str| {
            let left = [Block::Paragraph(a.into())];
            let right = [Block::Paragraph(b.into())];
            let mut slots = [left.clone(), right.clone()];
            join(&left, &right, &mut slots[0], true);
            join(&left, &right, &mut slots[1], false);
            slots.map(|[block]| match block {
                Block::Paragraph(p) => p.text,
                _ => unreachable!(),
            })
        };
        assert_eq!(
            stitch("A first sentence. We measured", "the time."),
            ["A first sentence.", "We measured the time."]
        );
        assert_eq!(
            stitch("We measured", "the time. Another sentence."),
            ["We measured the time.", "Another sentence."]
        );
        assert_eq!(
            stitch("We measured the tempera-", "ture."),
            ["We measured the", "temperature."]
        );
        assert_eq!(
            stitch("We measured the tempera-", "ture again."),
            ["We measured the temperature", "again."]
        );
        assert_eq!(
            stitch("We measured", "2. The next exercise"),
            ["We measured", "2. The next exercise"]
        );
        assert_eq!(
            stitch("A complete sentence.", "a new item. More."),
            ["A complete sentence.", "a new item. More."]
        );
        let wide = Prose {
            first: (160., 12.),
            .."a caption".into()
        };
        assert!(!can_join(&"This is".into(), &wide));
        let small = Prose {
            first: (60., 9.),
            .."a note".into()
        };
        assert!(!can_join(&"This is".into(), &small));
    }

    #[test]
    fn only_complete_small_cap_words_change_style_and_keep_their_pdf_offsets() {
        let mut first = Prose::from("NASA & PDF");
        first.runs.push([0, 0, 4, first.text.len()]);
        let mut next = Prose::from("θ OLD NEW WORD.");
        next.runs.push([0, 1, 2, next.text.len()]);
        // OLD has a regular initial. Splitting that word into separate
        // elements would make the initial selectable on its own.
        next.small_caps = vec![4, 5, 7, 8, 9];
        first.append(&next);
        let saved = serde_json::to_vec(&first).unwrap();
        let restored: Prose = serde_json::from_slice(&saved).unwrap();
        let phrase = restored.slice(11..restored.text.len());
        assert_eq!(phrase.inline(0..phrase.text.len()), "θ OLD <small>NEW</small> WORD.");
        let html = restored.paragraph("", std::iter::empty());
        assert!(html.contains("NASA &amp; PDF θ OLD <small>NEW</small> WORD."));
        first.small_caps.clear();
        assert_eq!(html.replace("<small>", "").replace("</small>", ""),
            first.paragraph("", std::iter::empty()));
    }

    #[test]
    fn displayed_offsets_cross_utf8_hyphens_escapes_and_note_links() {
        let mut text = Prose {
            text: "θ & α.¹⁷ Co‐".into(),
            runs: vec![[0, 4, 10, 8], [13, 4, 21, 6]],
            lifted: vec![[8, 4, 19, 2]],
            ..Default::default()
        };
        let next = Prose {
            text: "operate.".into(),
            runs: vec![[0, 5, 0, 8]],
            ..Default::default()
        };
        text.append(&next);
        let blocks = [
            Block::Paragraph(text.clone()),
            Block::Note("17 A note.".into()),
        ];
        let json = serde_json::to_vec(&blocks).unwrap();
        let restored: Vec<Block> = serde_json::from_slice(&json).unwrap();
        let pairs = pair_notes(&restored);
        let Block::Paragraph(text) = &restored[0] else {
            unreachable!()
        };
        let html = text.paragraph("", pairs.iter());
        assert!(
            html.contains("θ &amp; α.<sup>") && html.contains("</sup> Cooperate."),
            "{html}"
        );
        assert!(
            html.contains("data-pdf='[[0,4,10,8],[8,4,19,2],[10,4,21,3],[13,5,0,8]]'"),
            "{html}"
        );
    }

    #[test]
    fn only_a_complete_outline_match_confirms_a_title() {
        let titles = ["Chapter 7: A New Question", "7.1 A Test"];
        assert!(printed::matches_title("Chapter 7 A New Question", &titles));
        assert!(printed::matches_title("7.1 A Test", &titles));
        for s in ["Chapter 7", "7.1", "A Test", "7.1 A Test in a sentence.", "7.2 A Test"] {
            assert!(!printed::matches_title(s, &titles));
        }
    }

    #[test]
    fn adjacent_references_share_a_superscript_but_keep_distinct_targets() {
        let p = Prose {
            text: "Done.³,¹⁴ Now.".into(),
            runs: vec![[0, 2, 10, 5], [7, 2, 16, 1], [13, 2, 19, 5]],
            lifted: vec![[5, 2, 15, 1], [8, 2, 17, 2]],
            ..Default::default()
        };
        let mut blocks = [
            Block::Paragraph(p.clone()),
            Block::Note("3 First note.".into()),
            Block::Note("14 Second note.".into()),
        ];
        let links = pair_notes(&blocks);
        let html = p.paragraph("", links.iter());
        assert!(html.contains(r##"href="#note-3">3</a>,<a epub:type="noteref" id="ref-14" href="#note-14">14</a></sup> Now."##), "{html}");
        assert!(html.contains("data-pdf='[[0,2,10,5],[5,2,15,1],[6,2,16,1],[7,2,17,2],[9,2,19,5]]'"), "{html}");
        blocks[2] = Block::Note("14 Unfinished".into());
        let links = pair_notes(&blocks);
        assert_eq!(links.len(), 1);
        assert!(p.paragraph("", links.iter()).contains("3</a></sup>,¹⁴ Now."));
        assert!(!plain("Here x³,¹⁴.", Math::Auto));
    }

    #[test]
    fn resumes_independent_plans_and_replaces_invalid_offsets() {
        use crate::pdf::plans::{Store, summary};
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/sample-paper.pdf");
        let pdf = Pdf::open(&file).unwrap();
        let options = Options::default();
        let open = || Store::open(&dir, &file, pdf.pages(), options).unwrap();
        prepare(&pdf, options, &open(), [usize::MAX, 1].into_iter()).unwrap();
        assert_eq!(summary(&dir).unwrap().saved, 1);
        let store = open();
        // A new reader can use the saved plan without touching text or pixels.
        let mut cache = Cache {
            store: Some(store.clone()),
            ..Default::default()
        };
        assert!(cache.load(&pdf, 1, options).unwrap().1.is_none());
        assert!(cache.texts.is_empty());
        let invalid = Prose {
            runs: vec![[1, 0, 0, 2]],
            .."θ".into()
        };
        store.save(0, &[Block::Paragraph(invalid)], false).unwrap();
        assert!(!valid(&[Block::Source(0..usize::MAX, 0..5)], &pdf, 0));
        prepare(&pdf, options, &store, 0..pdf.pages()).unwrap();
        assert_eq!(summary(&dir).unwrap().saved, pdf.pages());
        let restored = store.load::<Vec<Block>>(0).unwrap();
        assert!(valid(&restored, &pdf, 0));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn reflow_preferences_respect_source_and_keep_unmatched_notes_visible() {
        assert_eq!(Options::default().notes, Notes::Popup);
        assert_eq!(serde_json::from_str::<Options>("{}").unwrap(), Options::default());
        let saved: Options = serde_json::from_str(r#"{"notes":"auto"}"#).unwrap();
        assert_eq!(saved.notes, Notes::Auto);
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
    fn wrapped_citations_stay_in_notes_without_relaxing_math() {
        for text in ["(1986).", "1990, 115–17)."] {
            assert!(citation_tail(text));
            assert!(!plain(text, Math::Original));
        }
        for text in ["(2, 3)", "(1250 + 12)", "1990", "x = 1950)"] {
            assert!(!citation_tail(text));
        }
    }

    #[test]
    fn only_raised_note_numbers_may_touch_the_first_word() {
        for (note, linked) in [
            ("¹⁷See the discussion.", true),
            ("¹⁷See the next", false),
            ("17See the discussion.", false),
            ("¹⁷²³See the discussion.", false),
            ("[17] See the discussion.", true),
        ] {
            let blocks = [Block::Paragraph("The observation.¹⁷".into()), Block::Note(note.into())];
            assert_eq!(!pair_notes(&blocks).is_empty(), linked, "{note}");
        }
    }

    #[test]
    fn simple_notation_needs_surrounding_prose() {
        for example in ["We vary x* and compare the results.", "This argument applies when y* < z."] {
            assert!(plain(example, Math::Text));
            assert!(!plain(example, Math::Auto));
            assert!(!plain(example, Math::Original));
        }
        for formula in ["z+z*=(x+iy)+(x−iy)", "v* = a + b", "sin θ < 1", "a < b < c", "We used units of m > s.",
            "The product uses a * b here.", "Compare the values x*y and x.", "The limit as x —> 0.",
            "The energy satisfies E* = mc².", "The product is a · b."] {
            assert!(!plain(formula, Math::Text), "{formula}");
        }
    }

    #[test]
    fn discretionary_breaks_join_without_moving_source_offsets() {
        let mut p: Prose = "a flexi\u{ad}".into();
        p.runs.push([0, 2, 30, 7]);
        let mut rest: Prose = "ble surface".into();
        rest.runs.push([0, 2, 38, 11]);
        p.append(&rest);
        assert_eq!(p.text, "a flexible surface");
        assert_eq!(p.runs, [[0, 2, 30, 7], [7, 2, 38, 11]]);
    }

    #[test]
    fn separated_note_numbers_need_aligned_note_text() {
        let mut number = Line { role: Role::Note, x: 6..18, y: 20..30, prose: Some("12".into()), dots: vec![] };
        let mut body = Line { role: Role::Note, x: 28..150, y: 20..30, prose: Some("A citation.".into()), dots: vec![] };
        assert_eq!(detached_note(&number, &body).unwrap().text, "12 A citation.");
        body.x.start = 40;
        assert!(detached_note(&number, &body).is_none());
        body.x.start = 28;
        number.role = Role::Body;
        assert!(detached_note(&number, &body).is_none());
    }

    #[test]
    fn dialogue_keeps_hanging_lines_and_separates_margin_heads() {
        let mut image = Image { width: 320, height: 100, pixels: vec![255; 320 * 100 * 4], opaque: true };
        let mut lines: Vec<_> = [
            (10..238, 12, 10, "A: This sentence"),
            (258..310, 13, 7, "New"),
            (258..304, 22, 7, "topic"),
            (30..220, 26, 10, "continues"),
            (30..210, 40, 10, "to the end."),
            (10..230, 54, 10, "B: Yes, it does."),
        ].into_iter().map(|(x, top, h, s)| {
            for y in top..top+h-1 {
                image.pixels[4*(320*y+x.start)..4*(320*y+x.end)].fill(0);
            }
            Line { role: Role::Body, x, y: top..top+h, prose: Some(s.into()), dots: vec![] }
        }).collect();
        dialogue::mark(&mut lines[..5]);
        assert!(!dialogue::turn(&lines[0]));
        dialogue::mark(&mut lines);
        let blocks = plan(&image, &lines).unwrap();
        let text: Vec<_> = blocks.iter().map(|b| match b {
            Block::Paragraph(p) => p.text.as_str(),
            _ => panic!("unexpected protected band"),
        }).collect();
        assert_eq!(text, ["New topic", "A: This sentence continues to the end.", "B: Yes, it does."]);
        image.pixels[4*(320*16+238)..4*(320*16+258)].fill(0);
        assert!(matches!(plan(&image, &lines).unwrap()[0], Block::Source(..)));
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
                dots: Vec::new(),
                prose: Some(text.into()),
            }
        })
        .collect();
        let out = plan(&image, &lines).unwrap();
        assert!(
            matches!(out.as_slice(), [Block::Paragraph(a),Block::Note(b),Block::Note(c)]
            if a.text=="We measured the temperature.¹⁷" && b.text=="17 This note continues here." && c.text=="18 A separate note.")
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
    fn only_ink_above_a_dotted_letter_belongs_to_the_word() {
        let mut image = Image { width: 100, height: 60, pixels: vec![255; 100 * 60 * 4], opaque: true };
        for (x, ys) in [(5..94, 3..15), (27..30, 25..28), (5..67, 32..44)] {
            for y in ys {
                image.pixels[(100*y+x.start)*4..(100*y+x.end)*4].fill(0);
            }
        }
        let mut lines = [
            Line { role: Role::Body, x: 5..94, y: 0..22, dots: vec![], prose: Some("Several new".into()) },
            Line { role: Role::Body, x: 5..67, y: 22..46, dots: vec![25..32], prose: Some("cities.".into()) },
        ];
        let blocks = plan(&image, &lines).unwrap();
        assert!(matches!(blocks.as_slice(), [Block::Paragraph(p)] if p.text == "Several new cities."));
        lines[1].dots[0] = 43..49;
        let blocks = plan(&image, &lines).unwrap();
        assert!(matches!(&blocks[1], Block::Source(x, y) if x == &(27..30) && y == &(25..28)));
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
                dots: Vec::new(),
                prose: Some("Let n be an integer.".into()),
            },
            Line {
                role: Role::Body,
                x: 175..181,
                y: 54..62,
                dots: Vec::new(),
                prose: None,
            },
            Line {
                role: Role::Body,
                x: 10..140,
                y: 78..91,
                dots: Vec::new(),
                prose: Some("Now the proof is complete.".into()),
            },
        ];
        let blocks = plan(&image, &lines).unwrap();
        assert!(
            matches!(blocks.as_slice(), [Block::Paragraph(p), Block::Source(x,y), Block::Paragraph(_)]
            if p.text.contains(" n ") && x == &(30..181) && y == &(37..61))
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
        let pdf = Arc::new(pdf);
        let book = book(pdf.clone(), Options::default());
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
                    Block::Paragraph(p) => Some(p.text.as_str()),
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
            let [narrow, wide] = [390., 704.].map(|width| {
                let style = PageStyle {
                    width,
                    ..style.clone()
                };
                let mut section =
                    Section::load(&book, page, &style, &fonts::of(&style.settings)).unwrap();
                let tiles: Vec<_> = (0..section.tiles()).map(|i| section.paint(i)).collect();
                assert!(!tiles.is_empty());
                assert!(tiles.iter().all(|t| t.width > 0
                    && t.width <= (width * style.scale) as u32
                    && t.pixels.len() == (t.width * t.height * 4) as usize));
                assert!(
                    tiles
                        .iter()
                        .any(|t| t.pixels.chunks_exact(4).filter(|p| ink(p)).count() > 500)
                );
                section.tiles()
            });
            assert!(narrow > wide);
        }
    }
}
