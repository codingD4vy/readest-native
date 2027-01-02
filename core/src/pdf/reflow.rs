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
    Mixed,
    MarginLabel,
    Locator,
    Number(u32),
    Running,
    Note,
    NoteTail { readable: bool },
}

impl Role {
    fn note(self) -> bool {
        matches!(self, Role::Note | Role::NoteTail { .. })
    }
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
        if self.layout == Some(inline::Layout::Entry) && url_wrap(&self.text, &next.text) {
            self.extend(next);
            return;
        }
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
        self.extend(next);
    }

    fn extend(&mut self, next: &Self) {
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

fn superscript(digit: u8) -> char {
    ['⁰', '¹', '²', '³', '⁴', '⁵', '⁶', '⁷', '⁸', '⁹'][(digit - b'0') as usize]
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
            || ".,:;!?()[]’‘“”ʼˮ'\"-‐‑–—…§%&/=\u{ad}".contains(c)
            || inline && matches!(c, '*' | '<' | '>')
            || math == Math::Text && ("+−×÷±".contains(c) || ('∀'..='⋿').contains(&c))
            // A single quoted mathematical character in ordinary prose.
            || ('∀'..='⋿').contains(&c) && text[..i].ends_with(['‘', '“', '«'])
                && text[i+c.len_utf8()..].starts_with(['’', '”', '»'])
            || raised(c) && (i == 0 || text[..i].ends_with(raised) || marks_after(&text[..i]))
    })
}

// Single-line logical notation may share a baseline with its sentence.
// A display or another operator needs the original layout.
fn quantified_prose(text: &str) -> bool {
    text.contains(['∀', '∃']) && !text.contains('/')
        && text.split_whitespace().filter(|w| w.chars().all(char::is_alphabetic)
            && w.chars().filter(|c| c.is_lowercase()).nth(2).is_some()).nth(2).is_some()
        && plain(&text.replace(['∀', '∃', '¬'], ""), Math::Original)
}

// Currency signs and number signs also occur in notation. Accept only
// complete amounts or identifiers within ordinary prose.
fn numbered_prose(text: &str) -> bool {
    const SYMBOLS: [char; 5] = ['$', '£', '€', '¥', '#'];
    if !text.contains(SYMBOLS) || text.contains('=') {
        return false;
    }
    static AMOUNT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^[$£€¥](?:[0-9]{1,3}(?:,[0-9]{3})+|[0-9]+)(?:\.[0-9]{1,2})?$").unwrap()
    });
    let mut words = 0;
    let mut amount = false;
    for token in text.split_whitespace() {
        if matches!(token, "-" | "–" | "—" | "x" | "X")
            || amount && token.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '.' | ','))
        {
            return false;
        }
        amount = token.contains(SYMBOLS);
        if amount {
            let number = token.trim_start_matches(['(', '‘', '“', '"'])
                .trim_end_matches(['.', ',', ';', ':', '!', '?', '’', '”', '"', ')']);
            if let Some(id) = number.strip_prefix('#') {
                if id.is_empty() || !id.bytes().all(|c| c.is_ascii_digit()) {
                    return false;
                }
            } else if !AMOUNT.is_match(number) {
                return false;
            }
        } else if token.chars().any(char::is_lowercase) && token.chars().filter(|c| c.is_alphabetic()).count() >= 2 {
            words += 1;
        }
    }
    words >= 2 && plain(&text.replace(SYMBOLS, ""), Math::Original)
}

fn aligned_faces(mut faces: impl Iterator<Item = (f64, f64, bool)>) -> bool {
    let Some((base, size, false)) = faces.next() else { return false };
    let (mut smallest, mut largest) = (size, size);
    let (mut top, mut bottom) = (base, base);
    for (y, em, math) in faces {
        if math || !y.is_finite() || !em.is_finite() { return false }
        smallest = smallest.min(em);
        largest = largest.max(em);
        top = top.min(y);
        bottom = bottom.max(y);
    }
    size.is_finite() && base.is_finite() && smallest > 0.
        && largest <= smallest * 1.5 && bottom - top <= smallest * 0.05
}

fn date_tail(s: &str) -> bool {
    static DAY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:[1-9]|[12][0-9]|3[01]), [12][0-9]{3}(?:\.$|, https?://)").unwrap()
    });
    DAY.is_match(s)
}

enum NoteJoin {
    Url,
    Citation,
}

// A missing URL fragment or numeric citation can strand a whole footnote
// outside its popup. Require an adjacent note and positive evidence for
// the join. Never add a space or drop a printed hyphen in a URL.
fn note_wrap(before: &str, tail: &str) -> Option<NoteJoin> {
    static PAGES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:[0-9]{1,3} )?\([12][0-9]{3}\): [0-9]{1,5}[–-][0-9]{1,5}\.$").unwrap()
    });
    let last = before.split_whitespace().next_back()?;
    if (last.starts_with("https://") || last.starts_with("http://"))
        && last.ends_with(['/', '.', '-', '_'])
    {
        let (piece, rest) = tail.split_once(' ').unwrap_or((tail, ""));
        return (piece.contains(['_', '#'])
            && piece.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.%/#,;".contains(&b))
            && (rest.is_empty() || plain(rest, Math::Original))).then_some(NoteJoin::Url);
    }
    let month = matches!(last, "January" | "February" | "March" | "April" | "May" | "June"
        | "July" | "August" | "September" | "October" | "November" | "December");
    (before.chars().any(char::is_alphabetic)
        && last.ends_with(char::is_alphanumeric)
        && (PAGES.is_match(tail) || month && date_tail(tail))).then_some(NoteJoin::Citation)
}

// Older typesetters can print a spacing accent, back up, and print
// a letter underneath it. Only compose inside a word, and only when
// the composed letter fits the exact byte span of the printed accent.
fn overprinted_accent(before: &str, after: &str) -> Option<(char, usize)> {
    let mut chars = before.chars().rev();
    let accent = chars.next()?;
    let combining = match accent {
        '¨' => '\u{308}', '´' => '\u{301}', 'ˇ' => '\u{30c}', '˝' => '\u{30b}',
        _ => return None,
    };
    let mut rest = after.chars();
    let base = rest.next()?;
    if !chars.next().is_some_and(char::is_alphabetic)
        && !rest.next().is_some_and(char::is_alphabetic) { return None; }
    let letter = unicode_normalization::char::compose(if base == 'ı' { 'i' } else { base }, combining)?;
    (letter.len_utf8() == accent.len_utf8()).then_some((letter, base.len_utf8()))
}

fn section_heading(number: &str, title: &str) -> bool {
    number.split('.').all(|n| (1..=3).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
        && title.split_whitespace().filter(|s| s.chars().filter(|c| c.is_alphabetic()).count() >= 3).nth(1).is_some()
        && plain(title, Math::Original)
}

// Some fonts give a separate hyphen glyph a wider advance than the
// typesetter uses. Only tolerate the overlap inside a contiguous word.
fn kerned_hyphen(before: &str, after: &str) -> bool {
    before.strip_suffix('‐').is_some_and(|s| s.chars().rev().take_while(|c| c.is_alphabetic()).nth(1).is_some())
        && after.chars().take_while(|c| c.is_alphabetic()).nth(1).is_some()
}

// The same PDF analysis used by Clean Read Aloud. Omit repeated furniture,
// but keep the reader's footnotes, including their numbers.
fn lines(text: &Text, scale: f64, page: usize, sheets: &[Sheet], options: Options) -> Vec<Line> {
    let furniture::Parts {
        running,
        notes,
        marks,
    } = furniture::reflow_parts(page, sheets, options.quality == Quality::HighAccuracy);
    let covered = |at: &Range<usize>, ranges: &[Range<usize>]| {
        ranges
            .iter()
            .any(|r| r.start <= at.start && r.end >= at.end)
    };
    let layout = text.layout();
    let to = |n: f64| (n * scale).round().max(0.) as usize;
    let mut quantified = Vec::new();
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
        let mut uniform = true;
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
        // A thin vertical divider in a numbered heading can use a
        // different face and wider spacing than the title itself.
        let heading = role == Role::Body && matches!(runs.as_slice(), [n, bar, title]
            if text.content[bar.text.clone()].trim() == "|"
                && section_heading(text.content[n.text.clone()].trim(), text.content[title.text.clone()].trim())
                && [n, title].iter().all(|r| {
                    let face = text.reflow_face(&text.pieces[r.piece]);
                    face.bold && !face.math && face.script.is_none()
                })
                && (n.frame.y0 - title.frame.y0).abs() < size / 8.
                && (n.frame.height() - title.frame.height()).abs() < size / 8.
                && (bar.frame.center().y - title.frame.center().y).abs() < size / 4.);
        for run in runs {
            let piece = &text.pieces[run.piece];
            visible &= !piece.invisible;
            if visible && regular {
                dots.extend(text.dotted_letters(piece).map(|r| to(r.x0)..to(r.x1)));
            }
            let raw = &text.content[run.text.clone()];
            let mut part = raw.trim();
            let mut start = run.text.start + raw.len() - raw.trim_start().len();
            // A detached, raised label starts the note. Keep its source
            // digits available for pairing with the reference in the body.
            let label = role == Role::Note && l.runs.len() == 1
                && options.quality == Quality::HighAccuracy && covered(&run.text, &marks)
                && notes.iter().any(|r| r.start == run.text.start);
            let reference = !label && covered(&run.text, &marks)
                && part.split(',').all(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()));
            // A text asterisk next to a variable can be set with a smaller
            // face. Keep position-dependent scripts and stacked math protected.
            let star = options.math == Math::Text
                && part == "*"
                && value.ends_with(char::is_alphabetic)
                && end.is_some_and(|(x, _)| (run.frame.x0 - x).abs() < size * 0.25);
            regular &= !run.angled;
            uniform &= reference || star || (piece.size - size).abs() < size * 0.1
                && l.frame.height() < run.frame.height() * 1.2;
            if let Some((x, at)) = end {
                let gap = run.frame.x0 - x;
                // Some symbol fonts advance a full em despite reporting a narrower glyph.
                let bound = at == start && gap < size * 0.5 && value.ends_with(['∀', '∃'])
                    && part.starts_with(char::is_alphabetic);
                if !reference && !star
                    && (gap > size * 0.14 && !bound
                        || text
                            .content
                            .get(at..run.text.start)
                            .is_some_and(|s| s.chars().any(char::is_whitespace)))
                {
                    value.push(' ');
                }
                if options.quality == Quality::HighAccuracy && visible && uniform && regular
                    && gap <= -0.2 * size && gap > -0.8 * size && at == start
                    && let Some((letter, len)) = overprinted_accent(value, part)
                    && !text.reflow_face(piece).math
                    && let Some(previous) = run.piece.checked_sub(1).map(|i| &text.pieces[i])
                    && previous.text.end == start && !text.reflow_face(previous).math
                    && piece.face.is_some() && previous.face == piece.face
                    && (previous.place.as_coeffs()[5] - piece.place.as_coeffs()[5]).abs() < 0.1 * size
                {
                    value.pop();
                    value.push(letter);
                    start += len;
                    part = &part[len..];
                } else {
                    regular &= gap < (if heading { 1.5 } else { 1. }) * size && (gap > -0.2 * size
                        || gap > -0.3 * size && at == start && visible && uniform
                            && kerned_hyphen(value, part) && !text.reflow_face(piece).math
                        || role == Role::Note && value.ends_with('·') && gap > -0.3 * size);
                }
            }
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
                        value.push(superscript(digit));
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
        // Italic and roman fonts can have different nominal sizes on
        // one baseline. Require ordinary words and matching origins.
        let aside = role == Role::Note && options.quality == Quality::HighAccuracy && visible
            && value.contains('·') && (editorial_aside(value)
                || prose.runs.first().is_some_and(|r| wrapped_aside(&text.content, r[2], &notes)))
            && aligned_faces(l.runs.iter().filter_map(|&i| {
                let piece = &text.pieces[layout.runs[i].piece];
                let face = text.reflow_face(piece);
                (text.content[layout.runs[i].text.clone()].trim() != "·")
                    .then_some((piece.place.as_coeffs()[5], piece.size, face.math || face.script.is_some()))
            }));
        if heading && visible && regular {
            uniform = true;
            prose.layout = Some(inline::Layout::Heading);
        }
        if aside { uniform = true; }
        if !uniform {
            regular &= options.quality == Quality::HighAccuracy && visible && role == Role::Body
                && prose.lifted.is_empty() && !value.contains(['=', '/', '*'])
                && (plain(value, Math::Original) || numbered_prose(value))
                && value.split_whitespace().filter(|s| s.chars().filter(|c| c.is_alphabetic()).count() >= 2).nth(2).is_some()
                && aligned_faces(l.runs.iter().map(|&i| {
                    let piece = &text.pieces[layout.runs[i].piece];
                    let face = text.reflow_face(piece);
                    (piece.place.as_coeffs()[5], piece.size, face.math || face.script.is_some())
                }));
        }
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
        // A detached label must sit beside note text in the same strip.
        // Its reference can be on the following page.
        let label = options.quality == Quality::HighAccuracy && role == Role::Note
            && (1..=3).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_digit())
            && marks.iter().any(|m| text.content[m.clone()].trim() == value);
        let numbered = options.quality == Quality::HighAccuracy && regular && visible
            && role == Role::Body && numbered_prose(value)
            && l.runs.iter().all(|&r| !text.reflow_face(&text.pieces[layout.runs[r].piece]).math);
        let margin = options.quality == Quality::HighAccuracy && role == Role::Body
            && visible && regular && dialogue::marker(value) && l.runs.iter().all(|&r| {
                let face = text.reflow_face(&text.pieces[layout.runs[r].piece]);
                !face.math && face.script.is_none()
            });
        let years = options.quality == Quality::HighAccuracy && regular && visible
            && role == Role::Body && value.strip_prefix('(').and_then(|s| s.strip_suffix(")."))
                .and_then(|s| s.split_once('–')).is_some_and(|(a, b)| {
                    a.len() == 4 && b.len() == 4 && a.bytes().chain(b.bytes()).all(|c| c.is_ascii_digit())
                });
        let locator = options.quality == Quality::HighAccuracy && role == Role::Body && regular && visible
            && uniform && (value.starts_with(|c: char| c.is_ascii_digit())
                && value.chars().all(|c| c.is_ascii_digit() || ".,:;() –-".contains(c))
                || value.contains('?') && value.contains('=') && !plain(value, options.math))
            && l.runs.iter().all(|&r| !text.reflow_face(&text.pieces[layout.runs[r].piece]).math);
        let logical = options.math != Math::Original && role == Role::Body && visible && regular && uniform
            && prose.lifted.is_empty() && quantified_prose(value)
            && aligned_faces(l.runs.iter().map(|&i| {
                let piece = &text.pieces[layout.runs[i].piece];
                let face = text.reflow_face(piece);
                (piece.place.as_coeffs()[5], piece.size, face.math || face.script.is_some())
            }));
        let readable = heading && visible || aside || label || margin || numbered || years || plain(value, options.math)
            || role == Role::Note && citation_tail(value);
        let tail = options.quality == Quality::HighAccuracy && role == Role::Note
            && regular && visible && !value.contains('=')
            && (readable || !value.contains("://"))
            && (date_tail(value) || !readable && value.contains(['_', '#', '–', '-']))
            && l.runs.iter().all(|&r| !text.reflow_face(&text.pieces[layout.runs[r].piece]).math);
        let symbols = logical && inline::quantifiers(&mut prose, text, &l.runs, scale, page, &mut quantified).is_some();
        Line {
            role: if tail { Role::NoteTail { readable } }
                else if locator { Role::Locator }
                else if margin { Role::MarginLabel }
                else if !uniform && regular && readable { Role::Mixed }
                else { role },
            x: to(l.frame.x0)..to(right),
            y: to(l.frame.y0)..to(l.frame.y1),
            dots,
            prose: (!side && regular && (readable || symbols || tail || locator)).then_some(prose),
        }
    });
    // A symbol already preserved as ink in its paragraph is accounted for.
    // Every other protected mark still prevents replacing its printed band.
    let mut lines: Vec<_> = page_lines.collect();
    lines.extend(text.protected.iter()
        .filter(|p| !quantified.iter().any(|r| r.contains(**p)))
        .map(|p| {
            let (x, y) = (to(p.x), to(p.y));
            Line {
                role: Role::Body,
                x: x..x,
                y: y..y,
                dots: Vec::new(),
                prose: None,
            }
        }));
    if options.quality == Quality::HighAccuracy {
        hanging_entries(&mut lines);
        dialogue::mark(&mut lines);
    }
    lines
}

fn url_wrap(before: &str, after: &str) -> bool {
    let Some(last) = before.split_whitespace().next_back() else { return false };
    ["https://", "http://", "www."].iter().any(|prefix| last.starts_with(prefix))
        && (last.ends_with('/') || after.contains('/'))
        && after.chars().all(|c| c.is_ascii_alphanumeric() || "-_.~:/?#[]@!$&'()*+,;=%–".contains(c))
}

// Bibliographies and indexes can have identical line spacing throughout.
// Confirm a recurring author/year or term/locator pattern, then use the
// two left edges of each column to distinguish entries from wraps.
fn hanging_entries(lines: &mut [Line]) {
    static ENTRY: LazyLock<Regex> = LazyLock::new(|| Regex::new(
        r"^\p{L}[^=]{1,90}(?:[., ]+[12][0-9]{3}[a-z]?[. )]| [0-9]{1,4}(?:[,–-] *[0-9]{1,4})*,?$)"
    ).unwrap());
    let mut edges = std::collections::BTreeMap::new();
    for l in lines.iter().filter(|l| l.role == Role::Body && l.y.len() >= 5) {
        if let Some(p) = &l.prose {
            let (count, evidence, em) = edges.entry(l.x.start).or_insert((0, 0, 0));
            *count += 1;
            if ENTRY.is_match(&p.text) {
                *evidence += 1;
                *em = l.y.len();
            }
        }
    }
    let mut columns = Vec::new();
    for (&x, &(count, evidence, em)) in &edges {
        if count < 8 || evidence * 2 < count { continue; }
        if let Some((&indent, _)) = edges.range(x + em * 3 / 4..=x + 2 * em).find(|(_, stats)| stats.0 >= 3) {
            columns.push((x, indent, em));
        }
    }
    let mut prior = None;
    for l in lines {
        let matched = columns.iter().find(|&&(x, indent, em)|
            (l.x.start == x || l.x.start == indent) && l.y.len().abs_diff(em) <= 2);
        if l.role == Role::Locator {
            l.role = Role::Body;
            let valid = matched.is_some_and(|&(_, indent, _)| l.x.start == indent)
                && l.prose.as_ref().is_some_and(|p| !p.text.contains('=')
                    || prior.is_some_and(|s| url_wrap(s, &p.text)));
            if !valid {
                if let Some(n) = l.prose.take().and_then(|p| p.text.parse().ok()) {
                    l.role = Role::Number(n);
                }
            }
        } else if l.role == Role::Body && matched.is_some_and(|&(x, _, _)| l.x.start == x)
            && let Some(p) = &mut l.prose
        {
            p.layout = Some(inline::Layout::Entry);
        }
        prior = l.prose.as_ref().map(|p| p.text.as_str());
    }
}

#[derive(Clone, Serialize, Deserialize)]
enum Block {
    Paragraph(Prose),
    Note(Prose),
    Source(Range<usize>, Range<usize>),
    // Keep the cells together without synthesizing a linear reading order.
    Table(Range<usize>, Range<usize>),
    Figure(Range<usize>, Range<usize>),
}

fn ink(pixel: &[u8]) -> bool {
    pixel[..3].iter().any(|c| *c < 229)
}

fn continues(prev: &Line, next: &Line, gap: usize, em: usize) -> bool {
    if prev.prose.as_ref().is_some_and(|p| p.layout == Some(inline::Layout::Heading))
        || next.prose.as_ref().is_some_and(|p| p.layout.is_some()) { return false; }
    let same = prev.role == next.role || prev.role.note() && next.role.note()
        || prev.role == Role::MarginLabel && next.role == Role::Body;
    if !same || gap > em { return false; }
    // A subscript in a leading label can make the first line taller
    // even though the following prose wraps at the same font size.
    if prev.y.len().abs_diff(next.y.len()) > em / 5 {
        if prev.role == Role::Body && gap <= em / 2
            && prev.x.start.abs_diff(next.x.start) < em / 3
            && let Some((a, b)) = prev.prose.as_ref().zip(next.prose.as_ref())
            && a.layout.is_none() && inline::starts_formula(a)
            && (a.last.1 - b.first.1).abs() < 0.1 * a.last.1
            && is_cut(&a.text) && goes_on(&b.text)
        {
            return true;
        }
        // A tightly wrapped formula can also start the next line.
        return prev.role == Role::Body && gap < em / 3 && prev.x.start.abs_diff(next.x.start) < em / 3
            && prev.prose.as_ref().zip(next.prose.as_ref()).is_some_and(|(a, b)| {
                a.layout.is_none() && (a.last.1 - b.first.1).abs() < 0.1 * a.last.1
                    && a.parts.iter().any(inline::Part::is_ink) && inline::starts_formula(b)
                    && (is_cut(&a.text) || a.parts.last().is_some_and(|p| p.is_ink() && p.at.end == a.text.len()))
            });
    }
    let (before, after) = (
        prev.prose.as_ref().map_or("", |p| p.text.as_str()),
        next.prose.as_ref().map_or("", |p| p.text.as_str()),
    );
    if next.role.note()
        && (after.split_whitespace().next().is_some_and(is_mark) || after.starts_with(raised))
    {
        return false;
    }
    if prev.role == Role::MarginLabel {
        return next.x.start.abs_diff(prev.x.start) <= em / 2;
    }
    if prev.prose.as_ref().is_some_and(|p| p.layout == Some(inline::Layout::Item))
        && gap > em / 2 && before.ends_with(['.', '!', '?']) && after.starts_with(char::is_uppercase)
        && next.x.start.abs_diff(prev.x.start) < em / 3
    {
        return false;
    }
    let indented = next.x.start > prev.x.start + em;
    let turn = (dialogue::turn(prev) || prev.prose.as_ref().is_some_and(|p| matches!(p.layout, Some(inline::Layout::Item | inline::Layout::Entry))))
        && next.x.start <= prev.x.start + 3 * em;
    if indented && !turn && !(next.role.note() && is_cut(before)) {
        return false;
    }
    is_cut(before) && goes_on(after) || gap <= em * 3 / 4 && prev.x.len() >= next.x.len() * 3 / 4
}

// Some editions put a raised dot on each side of editorial prose.
// Require whole words, so multiplication and dotted identifiers stay printed.
fn wrapped_aside(text: &str, at: usize, notes: &[Range<usize>]) -> bool {
    let Some(i) = notes.iter().position(|r| r.contains(&at)) else { return false };
    let row = &text[notes[i].clone()];
    if !row.contains("—·") && !row.contains("·—") { return false; }
    notes[i.saturating_sub(1)..notes.len().min(i + 2)].windows(2).any(|pair| {
        let (a, b) = (&pair[0], &pair[1]);
        a.end + 1 == b.start && text[a.clone()].contains("—·") && text[b.clone()].contains("·—")
            && editorial_aside(&text[a.start..b.end])
    })
}

fn editorial_aside(text: &str) -> bool {
    let mut parts = text.split('·');
    let (Some(before), Some(words), Some(after), None) =
        (parts.next(), parts.next(), parts.next(), parts.next()) else { return false };
    (before.ends_with(char::is_whitespace) && !after.starts_with(char::is_alphanumeric)
        || before.ends_with('—') && after.starts_with('—'))
        && words == words.trim()
        && words.split_whitespace().all(|w| w.trim_end_matches(',').chars().all(char::is_alphabetic))
        && words.split_whitespace().any(|w| w.chars().count() >= 3)
        && plain(&text.replace('·', ""), Math::Original)
}

fn detached_note(a: &Line, b: &Line) -> Option<Prose> {
    let (label, body) = (a.prose.as_ref()?, b.prose.as_ref()?);
    let em = b.y.len();
    // A hanging superscript leaves room for longer labels in the same
    // gutter. Require the smaller glyph to overlap the top of the prose.
    let raised = a.y.start <= b.y.start && b.y.start - a.y.start <= em / 3
        && a.y.len() * 2 >= em && a.y.len() * 5 <= em * 4 && a.y.end >= b.y.start + em / 3;
    let aligned = a.y.start.abs_diff(b.y.start) <= em / 6 && a.y.len().abs_diff(em) <= em / 6;
    if a.role != Role::Note || b.role != Role::Note
        || !label.text.bytes().all(|c| c.is_ascii_digit()) || !body.text.chars().any(char::is_alphabetic)
        || !(raised || aligned) || a.x.end > b.x.start
        || b.x.start - a.x.end > if raised { 2 * em } else { em * 5 / 4 }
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
                && top.start + em / 6 >= l.y.start && l.y.contains(&y)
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
    if lines.iter().any(|l| l.role.note() || l.prose.as_ref().is_some_and(|p| p.parts.iter().any(inline::Part::is_ink))) {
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
        // A printed note and the last printed line of the body can be
        // closer than one em. Keep their selectable text layers separate.
        let note_row = first.is_some_and(|l| l.role.note()) && matches.clone().all(|l| l.role.note());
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
            // A ruled masthead can also have a vector logo between the
            // running title and the folio. Require both ends of the strip
            // to be accounted for, with a rule spanning most of its width.
            let ruled = running.len() >= 2 && strip.end <= image.height as usize / 10 && strip.len() <= 2 * em
                && right - left > w / 2
                && running.iter().any(|l| l.x.start.abs_diff(left) <= em / 4)
                && running.iter().any(|l| l.x.end.abs_diff(right) <= em / 4)
                && running.iter().filter_map(|l| l.prose.as_ref()).any(|p|
                    p.text.starts_with(|c: char| c.is_ascii_digit())
                        && p.text.ends_with(|c: char| c.is_ascii_digit()))
                && strip.clone().any(|y| row(y).filter(|p| ink(p)).count() * 4 >= (right - left) * 3);
            if ruled || strip.clone().all(|y| {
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
        let join = first.filter(|l| matches!(l.role, Role::NoteTail { .. })).and_then(|l| {
            let prev = previous?;
            let Block::Note(p) = result.last()? else { return None };
            let height = prev.y.len();
            if !prev.role.note() || gap > height || height.abs_diff(l.y.len()) > height / 8
                || prev.x.start.abs_diff(l.x.start) > 3 * height || l.x.end > prev.x.end + height
            {
                return None;
            }
            note_wrap(&p.text, &l.prose.as_ref()?.text)
        });
        if let Some(first) = first
            && matches.next().is_none()
            && (second.is_none() || note.is_some())
            && let l = second.unwrap_or(first)
            && l.role != Role::Mixed
            && (l.role != Role::MarginLabel || across.len() < w / 4)
            && let Some(candidate) = note.as_ref().or(l.prose.as_ref())
            && (!matches!(l.role, Role::NoteTail { readable: false }) || join.is_some())
            && (!candidate.text.bytes().all(|b| b.is_ascii_digit())
                || matches!(result.last(), Some(Block::Paragraph(p)) if p.layout == Some(inline::Layout::Entry)))
            && first.x.start >= across.start
            && l.x.end <= across.end
            && first.x.start.abs_diff(left) <= em / 3
            && l.x.end.abs_diff(right) <= em / 3
            && strip.len() <= l.y.len() * 6 / 5
            && strip.len() >= l.y.len() / 3
            && let Some(s) = inline::fit(candidate, image, &strip)
        {
            if let Some(join) = join && let Some(Block::Note(p)) = result.last_mut() {
                match join {
                    NoteJoin::Url => p.extend(&s),
                    NoteJoin::Citation => p.append(&s),
                }
            } else if note.is_none()
                && let Some(prev) = previous
                && continues(prev, l, gap, em)
                && let Some(Block::Paragraph(p) | Block::Note(p)) = result.last_mut()
            {
                p.append(&s);
            } else if l.role.note() {
                result.push(Block::Note(s.into_owned()));
            } else {
                result.push(Block::Paragraph(s.into_owned()));
            }
            previous = Some(l);
        } else {
            previous = None;
            if let Some(Block::Source(x, y)) = result.last_mut()
                && gap <= em
                && !(note_row && lines.iter().any(|l| {
                    l.role == Role::Body && x.contains(&l.x.start.midpoint(l.x.end))
                        && y.contains(&l.y.start.midpoint(l.y.end))
                }))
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

// Short columns below a spanning abstract can resemble a table. Require
// long prose in both columns and independent agreement from file order.
fn ordered_columns(lines: &[Line], mid: usize, body: &Range<usize>, width: usize) -> bool {
    let mut count = [0; 2];
    let mut wide = [0; 2];
    let mut last_left = 0;
    let mut first_right = usize::MAX;
    for l in lines.iter().filter(|l| body.contains(&l.y.start.midpoint(l.y.end))) {
        if l.x.start < mid && l.x.end > mid { return false; }
        let Some(p) = &l.prose else { continue };
        let right = l.x.start >= mid;
        if l.x.len() >= width / 7 && p.text.split_whitespace().filter(|s|
            s.chars().filter(|c| c.is_alphabetic()).nth(1).is_some()).nth(2).is_some()
        {
            count[right as usize] += 1;
            wide[right as usize] += usize::from(l.x.len() >= width / 3);
        }
        for &[_, _, start, len] in &p.runs {
            if right { first_right = first_right.min(start); }
            else { last_left = last_left.max(start + len); }
        }
    }
    // At least one side must be a full text column, not a group of
    // narrow contents or index entries separated by several gutters.
    count[0].min(count[1]) >= 4 && wide[0].max(wide[1]) >= 8
        && last_left > 0 && first_right < usize::MAX && last_left <= first_right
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
    let mut longest = h / 5;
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
                if body.len() > longest
                    && (body.len() > h / 2 && enough(0..mid) && enough(mid..w)
                        || ordered_columns(lines, mid, &body, w))
                {
                    longest = body.len();
                    best = Some((mid, body));
                }
            }
            top = y + 1;
        }
    }
    best
}

// A glossary definition beside a paragraph can overlap several unrelated
// lines below it. Require a clear margin and a matching term in the adjacent
// paragraph. Read the entire definition after that paragraph.
fn margin_label(label: &Line, w: usize) -> bool {
    label.role == Role::Body && (label.x.end < w / 3 || label.x.start >= w * 2 / 3)
        && label.x.len() <= w / 4 && label.y.len() >= 4
        && label.prose.as_ref().is_some_and(|p| p.text.contains(':'))
}

fn margin_definition(page: &Image, lines: &[Line], rows: &[[f32; 10]]) -> Option<Vec<Block>> {
    let (w, h) = (page.width as usize, page.height as usize);
    let words = |s: &str| s.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty()).map(str::to_lowercase).collect::<Vec<_>>();
    let adjacent = |label: &Line| {
        lines.iter().filter(|l| l.role == Role::Body && l.prose.is_some()
            && l.x.len() > w / 3 && l.y.len() > label.y.len()
            && l.y.start.abs_diff(label.y.start) <= 6 * l.y.len())
            .min_by_key(|l| (l.y.start.abs_diff(label.y.start) / l.y.len(), std::cmp::Reverse(l.x.len())))
    };
    lines.iter().find_map(|label| {
        let left = label.x.end < w / 3;
        if !margin_label(label, w) || label.y.end > h {
            return None;
        }
        let near = adjacent(label)?;
        let em = near.y.len().clamp(4, 128);
        // The adjacent line can be indented, including inside a framed box.
        let wide = lines.iter().filter(|l| l.role == Role::Body && l.prose.is_some() && l.x.len() > w / 3
            && l.y.start.abs_diff(label.y.start) <= 12 * em);
        // A border lies outside the glyph bounds. Keep its vertical
        // stroke on the body side rather than cutting inside the frame.
        let stroke = |x: &usize| (label.y.start.saturating_sub(em)..(label.y.end + em).min(h)).all(|y| {
            let i = (y * w + x) * 4;
            ink(&page.pixels[i..i + 4])
        });
        let cut = if left {
            let edge = wide.map(|l| l.x.start).filter(|&x| x > label.x.end + em / 2).min()?;
            (label.x.end + em / 2..edge).rfind(stroke).unwrap_or(edge).checked_sub(em / 2)?
        } else {
            let edge = wide.map(|l| l.x.end).filter(|&x| x + em / 2 < label.x.start).max()?;
            (edge..label.x.start.saturating_sub(em / 2)).find(stroke).unwrap_or(edge) + em / 2
        };
        if cut < em || cut + em > w || (left && label.x.end >= cut) || (!left && label.x.start <= cut) {
            return None;
        }
        // A full-width figure can sit above or below the margin column.
        // Only separate it at a page-wide blank gap.
        let crosses = |y: &usize| {
            let i = y * w + cut;
            page.pixels[4 * (i - em / 4)..4 * (i + em / 4)].chunks_exact(4).any(ink)
        };
        let blank = |mut rows: Range<usize>| rows.all(|j|
            !page.pixels[4 * j * w..4 * (j + 1) * w].chunks_exact(4).any(ink));
        let mut top = 0;
        let mut bottom = h;
        if let Some(y) = (0..label.y.start).rfind(crosses) {
            top = (y + em / 2..label.y.start.saturating_sub(em))
                .find(|&j| blank(j + 1 - em / 2..j + 1))?;
        }
        if let Some(y) = (label.y.start..h).find(crosses) {
            bottom = (label.y.end + em..=y.saturating_sub(em / 2)).rev()
                .find(|&j| blank(j..j + em / 2))?;
        }
        if lines.iter().any(|l| l.y.end > top && l.y.start < bottom
            && (l.y.start < top || l.y.end > bottom || l.x.start < cut && l.x.end > cut)) {
            return None;
        }
        let (side, main) = if left { (0..cut, cut..w) } else { (cut..w, 0..cut) };
        let mut margin = bands(page, lines, side, top..bottom, label.y.len());
        if margin.is_empty() { return None; }
        let bold_start = |p: &Prose| p.parts.first().is_some_and(|part|
            part.at.start == 0 && matches!(part.kind, inline::Kind::Bold));
        for i in (1..margin.len()).rev() {
            if let [Block::Paragraph(a), Block::Paragraph(b)] = &mut margin[i - 1..=i]
                && bold_start(a) && ((!a.text.contains(':') && b.text.contains(':') && bold_start(b))
                    || (a.text.contains(':') && !b.text.contains(':') && !bold_start(b)
                        && b.text.starts_with(char::is_lowercase)))
            {
                a.append(b);
                margin.remove(i);
            }
        }
        let mut body = bands(page, lines, 0..w, 0..top, em);
        body.extend(bands(page, lines, main, top..bottom, em));
        body.extend(bands(page, lines, 0..w, bottom..h, em));
        let mut blocks = guided::split(page, body, rows, lines);
        // Distinct terms can occur in one paragraph. Require each to appear
        // in margin order in the paragraph beside its label.
        let mut end = (blocks.len(), 0);
        for mut block in margin.into_iter().rev() {
            let Block::Paragraph(definition) = &mut block else { return None };
            let (title, explanation) = definition.text.split_once(':')?;
            let bold = bold_start(definition);
            if title.chars().filter(|c| c.is_alphabetic()).count() < 4
                || explanation.split_whitespace().count() < if bold { 2 } else { 4 }
                || definition.parts.iter().any(inline::Part::is_ink)
            {
                return None;
            }
            let start = definition.runs.first()?[2];
            let first = lines.iter().find(|l| l.role == Role::Body && l.prose.as_ref()
                .and_then(|p| p.runs.first()).is_some_and(|r| r[2] == start))?;
            let anchor = adjacent(first)?.prose.as_ref()?.runs.first()?[2];
            let nearby: Vec<_> = lines.iter().filter(|l| bold && l.y.start.abs_diff(first.y.start) <= em * 6)
                .filter_map(|l| Some(l.prose.as_ref()?.runs.first()?[2])).collect();
            // Parenthetical alternatives are often only in the glossary.
            let term = words(if bold { title.split(" (").next()? } else { title });
            if term.is_empty() { return None; }
            end = blocks.iter().enumerate().find_map(|(i, b)| {
                let Block::Paragraph(p) = b else { return None };
                if i > end.0 || !matches!(p.layout, None | Some(inline::Layout::Inset))
                    || !bold && !p.text.trim_end_matches(raised).ends_with(['.', '!', '?'])
                    || !p.runs.iter().any(|r| r[2] == anchor || nearby.contains(&r[2]))
                {
                    return None;
                }
                let body = words(&p.text);
                let limit = if i == end.0 { end.1 } else { body.len() };
                let pos = body[..limit].windows(term.len()).rposition(|phrase| phrase == term)?;
                Some((i, pos))
            }).or_else(|| {
                // The label may be singular and the body plural. Only use
                // proximity when typography also identifies a glossary entry.
                if !bold { return None; }
                blocks.iter().enumerate().take(end.0 + 1).find_map(|(i, b)| {
                    let Block::Paragraph(p) = b else { return None };
                    if !matches!(p.layout, None | Some(inline::Layout::Inset)) { return None; }
                    p.runs.iter().any(|r| r[2] == anchor).then(|| (i, words(&p.text).len()))
                })
            })?;
            definition.layout = Some(inline::Layout::Definition);
            blocks.insert(end.0 + 1, block);
        }
        Some(blocks)
    })
}

fn proof_layout(rows: &[[f32; 10]]) -> bool {
    // Require both prose and inline detections before opening an opaque
    // page. Keep tables, illustrations and displayed equations intact.
    !rows.iter().any(|r| matches!(r[0] as u32, 3 | 5 | 14 | 21) && r[1] >= 0.28)
        && rows.iter().any(|r| r[0] == 22. && r[1] >= 0.8)
        && rows.iter().any(|r| r[0] == 15. && r[1] >= 0.5)
}

// In a contents list the titles and page references can all be separate
// runs. Keep the printed rows and their text layers even if removal of a
// running title leaves no ordinary paragraph on the page.
fn contents_rows(blocks: &[Block], lines: &[Line], em: usize) -> bool {
    if blocks.len() < 3 || blocks.len() > lines.len() { return false; }
    let mut last = 0;
    for block in blocks {
        let Block::Source(x, y) = block else { return false };
        if y.len() > 2 * em { return false; }
        let row = || lines.iter().filter(|l| x.contains(&l.x.start.midpoint(l.x.end))
            && y.contains(&l.y.start.midpoint(l.y.end)));
        let Some(end) = row().max_by_key(|l| l.x.end) else { return false };
        let Role::Number(n) = end.role else { return false };
        if !row().any(|l| l.role == Role::Body
            && l.x.end < end.x.start && l.prose.as_ref().is_some_and(|p| p.text.contains(char::is_alphabetic)))
        { return false; }
        if n <= last { return false; }
        last = n;
    }
    true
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
        && !contents_rows(&blocks, lines, em)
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
    // Percentages of the printed region occupied by a raised note number.
    hit: Option<[f32; 4]>,
    note: usize,
    end: usize,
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

// A formula or citation can leave a printed band in the middle of a
// footnote. Keep its original pixels. Text is used only to identify the
// boundary, never as a replacement for the band.
#[derive(Default)]
struct PrintedNotes {
    parts: Option<furniture::Parts>,
    bands: HashMap<usize, String>,
    labels: Vec<usize>,
    references: Vec<(String, usize, Range<usize>)>,
    marks: Vec<(String, usize, [f32; 4])>,
}

// A font can map a superior glyph to an ordinary ASCII digit. Require
// explicit glyph evidence for every digit, including across split runs.
fn superior_references(p: &Prose, page: usize, positions: &[usize]) -> Vec<Range<usize>> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[0-9]+").unwrap());
    NUMBER.find_iter(&p.text).filter(|m| {
        m.start() > 0 && m.len() <= 3 && marks_after(&p.text[..m.start()])
            && m.range().all(|at| p.runs.iter().any(|&[i, pg, src, n]| {
                pg == page && (i..i+n).contains(&at) && positions.binary_search(&(src + at - i)).is_ok()
            }))
    }).map(|m| m.range()).collect()
}

// Consecutive short notes can have been joined into one paragraph.
// Only split at a labelled small-print line in the original PDF.
fn literal_labels(p: &Prose, page: usize, small: &[Range<usize>]) -> Option<Vec<Range<usize>>> {
    if p.layout.is_some() || !p.text.starts_with(raised) { return None; }
    let mut out = Vec::new();
    let mut start = 0;
    let mut previous = None;
    for (i, _) in p.text.match_indices(raised) {
        if i != 0 && !p.text[..i].ends_with(char::is_whitespace) { continue; }
        let (number, body) = note_label(&p.text[i..])?;
        let n = digits(number).parse::<usize>().ok()?;
        let from = p.text.len() - body.len();
        let [_, pg, at, _] = clipped(&p.runs, from..p.text.len(), 0).next()?;
        if pg != page || !small.iter().any(|r| r.contains(&at)) { return None; }
        if let Some(last) = previous {
            let end = p.text[..i].trim_end().len();
            if n != last + 1 || is_cut(&p.text[start..end])
                || !p.runs.iter().any(|&[pos, pg, src, _]| pos == i && pg == page
                    && small.iter().any(|r| r.contains(&at) && (r.start == src || r.start == at)))
            {
                return None;
            }
            out.push(start..end);
            start = i;
        }
        previous = Some(n);
    }
    out.push(start..p.text.len());
    Some(out)
}

fn stacked_below(digit: super::kurbo::Rect, other: super::kurbo::Rect) -> bool {
    let em = digit.height();
    (other.x0..other.x1).contains(&digit.center().x)
        && (0.75..1.3).contains(&((other.y0 - digit.y0) / em))
        && other.height() <= 1.15 * em
}

fn printed_note_layer(spans: &[Range<usize>], parts: &furniture::Parts, continuation: bool) -> bool {
    let Some(first) = spans.first() else { return false };
    // The whole note can be printed, with no preceding note paragraph.
    // Require a raised label at the start of the small print in that case.
    spans.iter().all(|s| parts.notes.iter().any(|r| r.start <= s.start && s.end <= r.end))
        && (continuation || parts.notes.iter().any(|r| {
            r.contains(&first.start) && parts.marks.iter().any(|m| m.start == r.start && m.end <= first.start)
        }))
}

fn printed_notes(blocks: &mut Vec<Block>, text: &Text, page: usize, high: f32, scale: f32) -> PrintedNotes {
    let sheet = Sheet::of(page, high, text);
    let mut result = PrintedNotes::default();
    // Some fonts encode raised numbers directly. Only consider labelled
    // paragraphs at the end of the page, in smaller type than the prose.
    let small: Vec<_> = sheet.small_print().collect();
    for i in (0..blocks.len()).rev() {
        let Block::Paragraph(p) = &blocks[i] else { continue };
        let Some(ranges) = literal_labels(p, page, &small) else { break };
        if ranges.len() > 1 {
            if blocks[i..].iter().any(|b| matches!(b, Block::Source(..))) { break; }
            let split: Vec<_> = ranges.iter().map(|r| Block::Paragraph(p.slice(r.clone()))).collect();
            blocks.splice(i..=i, split);
            for index in &mut result.labels { *index += ranges.len() - 1; }
        }
        result.labels.extend(i..i + ranges.len());
    }
    if !text.superior_digits.is_empty() {
        for (i, block) in blocks.iter().enumerate() {
            let Block::Paragraph(p) = block else { continue };
            for range in superior_references(p, page, &text.superior_digits) {
                result.references.push((p.text[range.clone()].into(), i, range));
            }
        }
    }
    if !blocks.iter().any(|b| matches!(b, Block::Source(..))) { return result; }
    let parts = result.parts.insert(furniture::parts(page, &[sheet]));
    if parts.notes.is_empty() { return result; }
    let layout = text.layout();
    // On a formula-only line the usual baseline can be a subscript.
    // Measure the rise from the period immediately before the label.
    for pair in text.pieces.windows(2) {
        let [period, mark] = pair else { continue };
        let n = &text.content[mark.text.clone()];
        if (1..=3).contains(&n.len()) && n.bytes().all(|c| c.is_ascii_digit())
            && period.line == mark.line && period.text.end == mark.text.start && text.content[period.text.clone()].ends_with('.')
            && !mark.invisible && mark.size < 0.85 * period.size
            && period.place.as_coeffs()[5] - mark.place.as_coeffs()[5] > 0.12 * period.size
            && !parts.marks.contains(&mark.text)
            && parts.notes.iter().any(|r| text.content[r.clone()].strip_prefix(n)
                .is_some_and(|s| !s.starts_with(|c: char| c.is_ascii_digit())))
        {
            parts.marks.push(mark.text.clone());
        }
    }
    // The original superscript stays painted in the PDF. Put the native
    // EPUB link over its glyphs, never over the whole picture.
    for mark in &parts.marks {
        let number = digits(text.content[mark.clone()].trim());
        if !(1..=3).contains(&number.len()) || !number.bytes().all(|c| c.is_ascii_digit())
            || parts.notes.iter().any(|r| r.contains(&mark.start))
        {
            continue;
        }
        let rects = text.rects(mark);
        let [r] = rects.as_slice() else { continue };
        // A fraction numerator can also be a small raised digit. Check
        // for denominator glyphs immediately underneath that digit.
        if let Some(digit) = layout.runs.iter().find(|run| run.text == *mark)
            && layout.runs.iter().any(|run| stacked_below(digit.frame, run.frame))
        {
            continue;
        }
        for (i, block) in blocks.iter().enumerate() {
            let Block::Source(x, y) = block else { continue };
            let left = (r.x * scale - x.start as f32) / x.len() as f32;
            let top = (r.y * scale - y.start as f32) / y.len() as f32;
            let w = r.width * scale / x.len() as f32;
            let h = r.height * scale / y.len() as f32;
            if (0.0..1.).contains(&(left + w / 2.)) && (0.0..1.).contains(&(top + h / 2.)) {
                let hit = [left.max(0.), top.max(0.), (left + w).min(1.), (top + h).min(1.)];
                result.marks.push((number, i, hit.map(|v| v * 100.)));
                break;
            }
        }
    }
    for (i, block) in blocks.iter().enumerate() {
        let Block::Source(x, y) = block else { continue };
        if (y.start as f32) < high * scale * 0.4 || y.len() as f32 > high * scale * 0.35 {
            continue;
        }
        let mut value = String::new();
        for line in &layout.lines {
            let point = line.frame.center();
            if !x.contains(&((point.x * scale as f64) as usize)) || !y.contains(&((point.y * scale as f64) as usize)) {
                continue;
            }
            let mut row = String::new();
            for &j in &line.runs {
                let run = &layout.runs[j];
                // A raised label may form a separate line, even after its
                // prose in layout order. Never move a second note with it.
                let another_mark = (!value.is_empty() || !row.is_empty())
                    && parts.marks.iter().any(|m| run.text.contains(&m.start));
                if another_mark || run.angled || text.pieces[run.piece].invisible
                    || !(parts.notes.iter().any(|r| r.start <= run.text.start && r.end >= run.text.end)
                        || text.reflow_face(&text.pieces[run.piece]).math
                            && parts.notes.iter().any(|r| r.end == run.text.start)
                            && parts.notes.iter().any(|r| r.start == run.text.end + 1))
                {
                    row.clear();
                    break;
                }
                if !row.is_empty() { row.push(' '); }
                row.push_str(text.content[run.text.clone()].trim());
            }
            if row.is_empty() || !value.is_empty() && (note_label(&row).is_some()
                || row.len() <= 3 && row.bytes().all(|b| b.is_ascii_digit()))
            {
                value.clear();
                break;
            }
            if !value.is_empty() { value.push(' '); }
            value.push_str(&row);
        }
        if !value.is_empty() && !value.contains('©') {
            result.bands.insert(i, value);
        }
    }
    result
}

#[cfg(test)]
fn pair_notes(blocks: &[Block]) -> Vec<Pair> {
    popup_notes(blocks, &PrintedNotes::default(), true)
}

// Keep the paragraphs of a note together. A new number normally ends
// the note, except for an indented sequence introduced by a colon.
fn popup_notes(blocks: &[Block], printed: &PrintedNotes, group: bool) -> Vec<Pair> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[¹²³⁰⁴-⁹]+").unwrap());
    let mut markers = Vec::new();
    let mut counts = HashMap::new();
    for (i, block) in blocks.iter().enumerate() {
        let Block::Paragraph(line) = block else { continue };
        if printed.labels.contains(&i) { continue; }
        for m in NUMBER.find_iter(&line.text).filter(|m| m.start() > 0
            && m.as_str().chars().count() <= 3 && marks_after(&line.text[..m.start()]))
        {
            let number = digits(m.as_str());
            *counts.entry(number.clone()).or_insert(0) += 1;
            markers.push((number, i, m.range(), None));
        }
    }
    for (number, i, range) in &printed.references {
        if printed.labels.contains(i) { continue; }
        *counts.entry(number.clone()).or_insert(0) += 1;
        markers.push((number.clone(), *i, range.clone(), None));
    }
    markers.sort_by_key(|(_, i, m, _)| (*i, m.start));
    for (number, i, hit) in &printed.marks {
        *counts.entry(number.clone()).or_insert(0) += 1;
        markers.push((number.clone(), *i, 0..0, Some(*hit)));
    }
    let note_text = |i: usize| match blocks.get(i)? {
        Block::Note(p) => Some(p.text.as_str()),
        Block::Paragraph(p) if printed.labels.contains(&i) => Some(p.text.as_str()),
        Block::Source(..) => printed.bands.get(&i).map(String::as_str),
        _ => None,
    };
    let mut notes = HashMap::new();
    let mut i = 0;
    while i < blocks.len() {
        let start = i;
        i += 1;
        let Some((num, text)) = note_text(start).and_then(note_label) else { continue };
        let number = digits(num);
        let mut tail = text;
        let mut list = 1;
        if group && counts.contains_key(&number) {
            while let Some(next) = note_text(i) {
                if let Some((n, _)) = note_label(next) {
                    if !text.ends_with(':') || n.parse::<usize>() != Ok(list) || counts.contains_key(n)
                        || !matches!((&blocks[start], &blocks[i]), (Block::Note(a), Block::Note(b))
                            if b.first.0 > a.first.0 + a.first.1)
                    {
                        break;
                    }
                    list += 1;
                } else if !is_cut(tail) && !(tail.ends_with(':') || next.starts_with(char::is_lowercase)) {
                    // A printed formula can end a sentence inside a note.
                    // Require the next unnumbered line to be confirmed note
                    // text, with the image sandwiched inside the same note.
                    if i <= start + 1 || !printed.bands.contains_key(&(i - 1))
                        || !matches!(blocks[i], Block::Note(_))
                    {
                        break;
                    }
                }
                tail = next;
                i += 1;
            }
        }
        let complete = !is_cut(tail) && text.chars().any(char::is_alphabetic)
            && !blocks.get(i).is_some_and(|next| match next {
                Block::Note(p) => note_label(&p.text).is_none(),
                Block::Source(..) | Block::Table(..) | Block::Figure(..) => true,
                _ => false,
            });
        notes.entry(number).and_modify(|v| *v = None).or_insert(complete.then_some((start, i)));
    }
    markers.into_iter().filter_map(|(number, body, marker, hit)| {
        let (note, end) = (*notes.get(&number)?)?;
        (body < note && counts[&number] == 1).then_some(Pair { number, body, marker, hit, note, end })
    }).collect()
}

fn can_join(a: &Prose, b: &Prose) -> bool {
    (a.last.0 - b.first.0).abs() <= 1.5 * a.last.1 && continues_paragraph(a, b)
}

// A column break changes the left edge, but not the sentence or type size.
fn continues_paragraph(a: &Prose, b: &Prose) -> bool {
    let (em, size) = (a.last.1, b.first.1);
    !matches!(a.layout, Some(inline::Layout::Heading | inline::Layout::Inset | inline::Layout::Definition)) && b.layout.is_none()
        && is_cut(&a.text)
        && a.text.chars().any(char::is_lowercase)
        && !a.text.ends_with(raised)
        && goes_on(&b.text)
        && !b.text.starts_with(|c: char| c.is_numeric())
        && (em - size).abs() <= 0.14 * em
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
        Block::Source(..) | Block::Table(..) | Block::Figure(..) => true,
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

    // Offsets count the UTF-8 bytes displayed, excluding XHTML markup.
    // Keep literal superscripts intact. Only digits raised by reflow need <sup>.
    fn paragraph<'a>(&self, class: &str, links: impl Iterator<Item = &'a Pair>) -> String {
        let mut spans = Vec::new();
        let mut html = String::new();
        let (mut end, mut shown) = (0, 0);
        let mut links = links.peekable();
        let mut grouped = false;
        let literal = |pair: &Pair| clipped(&self.runs, pair.marker.clone(), 0).next().is_some();
        while let Some(pair) = links.next() {
            let piece = end..pair.marker.start;
            html.push_str(&self.inline(piece.clone()));
            spans.extend(clipped(&self.runs, piece.clone(), shown));
            shown += piece.len();
            let original = literal(pair);
            let superscript = original && self.text[pair.marker.clone()].starts_with(raised);
            let more = !original && links.peek().is_some_and(|next| {
                &self.text[pair.marker.end..next.marker.start] == "," && !literal(next)
            });
            if !grouped && !superscript {
                html.push_str(if more { r#"<sup epub:type="noteref">"# } else { "<sup>" });
            }
            html.push_str(&format!(
                r##"<a epub:type="noteref" id="ref-{}" href="#note-{}">{}</a>"##,
                pair.number, pair.number,
                if original { &self.text[pair.marker.clone()] } else { &pair.number }
            ));
            if original {
                if !superscript { html.push_str("</sup>"); }
                spans.extend(clipped(&self.runs, pair.marker.clone(), shown));
                shown += pair.marker.len();
                end = pair.marker.end;
                continue;
            }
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
            Some(inline::Layout::Inset) => r#" style="margin-left:1em;margin-right:1em""#,
            Some(inline::Layout::Definition) => r#" class="pdf-definition" epub:type="footnote""#,
            Some(inline::Layout::Entry) => r#" style="margin-left:1em;text-indent:-1em;text-align:left""#,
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
            Block::Source(x, y) | Block::Table(x, y) | Block::Figure(x, y) => {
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
            let full = options.quality == Quality::HighAccuracy
                && matches!(&blocks[..], [Block::Source(x, y)] if x.len() == image.width as usize && y.len() == image.height as usize);
            let frames = full.then(|| guided::frames(&image, &lines)).flatten();
            let panel = full.then(|| guided::panel_start(&image, &lines)).flatten();
            let margin = full && lines.len() >= 4 && lines.iter().any(|l| margin_label(l, image.width as usize));
            // A dense proof can have notation on every line, so even a
            // full-page fallback can need inline analysis.
            let proof = full && lines.len() >= 4 && inline::needed(text, options);
            // A math font is not required for outlines with a text layer.
            let dense = full && options.math != Math::Original && lines.iter()
                .filter(|l| l.x.len() > image.width as usize / 2).nth(5).is_some();
            if options.quality == Quality::HighAccuracy
                && (margin || proof || dense || panel.is_some() || frames.is_some() || guided::needed(&blocks, &image)
                    || blocks.iter().any(|b| matches!(b, Block::Paragraph(_))) && inline::needed(text, options))
            {
                match self.detector.detect(&image) {
                    Ok(rows) => {
                        let (w, h) = pdf.size(page);
                        let scale = (2048. / w.max(h)).min(3.);
                        let refined = inline::refine(text, &image, &mut lines, &rows, scale, page, options);
                        let refined = guided::preserve(&image, &mut lines, &rows) || refined;
                        if let Some(updated) = guided::sidebar(&image, &lines, &rows) {
                            blocks = guided::split(&image, updated, &rows, &lines);
                        } else if let Some(updated) = margin_definition(&image, &lines, &rows) {
                            blocks = updated;
                        } else if let Some(frames) = frames {
                            let updated = guided::split(&image, frames, &rows, &lines);
                            if updated.iter().any(|b| matches!(b, Block::Paragraph(_))) {
                                blocks = updated;
                            }
                        } else if let Some(updated) = panel.and_then(|end| guided::above_panel(&image, &lines, &rows, end)) {
                            blocks = updated;
                        } else if dense && refined && !proof_layout(&rows)
                            && let Ok(updated) = plan(&image, &lines)
                            && guided::intact_displays(&image, &updated, &rows)
                        {
                            blocks = updated;
                        } else if !full || proof && proof_layout(&rows) {
                            if refined && let Ok(updated) = plan(&image, &lines) {
                                blocks = updated;
                            }
                            if !full || blocks.iter().any(|b| matches!(b, Block::Paragraph(_))) {
                                blocks = guided::split(&image, blocks, &rows, &lines);
                            }
                        }
                        inline::limits(&mut blocks, text, &image, scale);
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
            if options.quality == Quality::HighAccuracy
                && let Some(title) = pdf.toc.iter().find(|t| t.section == page && t.depth == 0)
            {
                chapter_opening(&mut blocks, &title.label);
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

// Use the outline to confirm a wrapped chapter title. Only on a
// confirmed opening page can an isolated DOI footer be moved safely
// out of a sentence that continues onto the next page.
fn chapter_opening(blocks: &mut Vec<Block>, title: &str) {
    let [Block::Paragraph(first), rest @ ..] = blocks.as_slice() else { return };
    let matches = |s: &str| {
        let label = s.split_once(' ').filter(|(n, _)| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
            .map_or(s, |(_, text)| text);
        printed::matches_title(s, &[title]) || printed::matches_title(label, &[title])
    };
    if !matches(&first.text) {
        let Some(Block::Paragraph(second)) = rest.first() else { return };
        if !matches(&format!("{} {}", first.text, second.text)) { return; }
        let Block::Paragraph(second) = blocks.remove(1) else { unreachable!() };
        let Block::Paragraph(first) = &mut blocks[0] else { unreachable!() };
        first.append(&second);
    }
    if let Block::Paragraph(first) = &mut blocks[0] {
        first.layout = Some(inline::Layout::Heading);
    }
    static DOI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^doi:\s*10\.[0-9]{4,9}/\S+$").unwrap());
    if blocks.len() > 2 && matches!(blocks.last(), Some(Block::Paragraph(p)) if DOI.is_match(&p.text))
        && let Some(Block::Paragraph(doi)) = blocks.pop()
    {
        blocks.insert(1, Block::Note(doi));
    }
}

// A long note can begin before the page that carries its reference.
// Recognize a numbered list independently of the label of the note.
fn item_number(s: &str) -> Option<usize> {
    s.split_whitespace().next()?.strip_suffix('.')?.parse().ok()
}

fn across_note(left: &[Block], right: &[Block]) -> Option<(usize, usize, String)> {
    let mut i = left.len().checked_sub(1)?;
    let j = right.iter().position(|b| matches!(b, Block::Note(_)))?;
    if j == 0 { return None; }
    let (Block::Note(last), Block::Note(first), Block::Note(end)) =
        (&left[i], &right[j], right.last()?) else { return None };
    if is_cut(&end.text) { return None; }
    if let Some(next) = item_number(&first.text) {
        if next < 3 || next > left.len() || !first.lifted.is_empty() { return None; }
        for n in (1..next).rev() {
            let Block::Note(p) = &left[i] else { return None };
            if !p.lifted.is_empty() || item_number(&p.text) != Some(n) { return None; }
            i = i.checked_sub(1)?;
        }
    } else if note_label(&first.text).is_some() || !can_join(last, first) {
        return None;
    }
    let Block::Note(start) = &left[i] else { return None };
    let (label, _) = note_label(&start.text)?;
    if i == 0 || item_number(&start.text).is_some()
        || !right[j + 1..].iter().all(|b| matches!(b, Block::Note(p) if note_label(&p.text).is_none()))
    {
        return None;
    }
    Some((i, j, digits(label)))
}

fn later_reference(pdf: &Pdf, page: usize, cache: &mut Cache, left: &[Block], right: &[Block], here: &mut [Block], on_left: bool) {
    let Some((i, j, number)) = across_note(left, right) else { return };
    let Block::Note(start) = &left[i] else { return };
    // On a page mostly occupied by a long note, the page alone gives
    // the wrong body size. Identify the label by its original offset.
    let Some(&[0, src, offset, _]) = start.runs.first() else { return };
    if src != page { return; }
    for pg in [page, page + 1] {
        let text = cache.texts.entry(pg).or_insert_with(|| pdf.extract_text(pg, true));
        let parts = furniture::parts(pg, &[Sheet::of(pg, pdf.size(pg).1, text)]);
        let mut marks = parts.marks.iter().filter(|m| text.content[(*m).clone()].trim() == number);
        let Some(mark) = marks.next() else { return };
        if marks.next().is_some() { return; }
        if pg == page {
            if mark.start != offset { return; }
        } else if parts.notes.iter().any(|r| r.contains(&mark.start)) {
            return;
        }
    }
    if on_left {
        here[i..].fill_with(|| Block::Note(Prose::default()));
    } else {
        let Block::Note(mut note) = left[i].clone() else { return };
        for block in left[i + 1..].iter().chain(&right[j..]) {
            let Block::Note(p) = block else { return };
            note.append(p);
        }
        here[j] = Block::Note(note);
        here[j + 1..].fill_with(|| Block::Note(Prose::default()));
    }
}

fn chapter(pdf: &Pdf, page: usize, cache: &mut Cache, options: Options) -> Result<Files> {
    cache.plans.retain(|&i, _| i.abs_diff(page) <= 3);
    let (original, mut image) = cache.load(pdf, page, options)?;
    let mut blocks = original.as_ref().clone();
    let popups = options.quality == Quality::HighAccuracy && options.notes == Notes::Popup;
    if page > 0
        && (matches!(blocks.first(), Some(Block::Paragraph(p)) if goes_on(&p.text))
            || blocks
                .iter()
                .any(|b| matches!(b, Block::Note(p) if note_label(&p.text).is_none()
                    || popups && item_number(&p.text).is_some_and(|n| n >= 3))))
        && let Ok((before, _)) = cache.load(pdf, page - 1, options)
    {
        join(&before, &original, &mut blocks, false);
        if popups { later_reference(pdf, page - 1, cache, &before, &original, &mut blocks, false); }
    }
    let last_body = original.iter().rfind(|b| !matches!(b, Block::Note(_)));
    if page + 1 < pdf.pages()
        && (matches!(last_body, Some(Block::Paragraph(p)) if is_cut(&p.text))
            || matches!(original.last(), Some(Block::Note(p)) if is_cut(&p.text)
                || popups && item_number(&p.text).is_some_and(|n| n >= 2)))
        && let Ok((after, _)) = cache.load(pdf, page + 1, options)
    {
        join(&original, &after, &mut blocks, true);
        if popups { later_reference(pdf, page, cache, &original, &after, &mut blocks, true); }
    }
    blocks.retain(|b| !matches!(b, Block::Paragraph(p) | Block::Note(p) if p.text.is_empty()));
    // Resolve wrapped endings here so previously prepared pages benefit too.
    if options.math != Math::Original {
        let (w, h) = pdf.size(page);
        let scale = f64::from((2048. / w.max(h)).min(3.));
        for i in (1..blocks.len()).rev() {
            let [Block::Paragraph(p), Block::Source(x, y)] = &mut blocks[i - 1..=i] else { continue };
            let em = p.last.1 * scale;
            let width = if p.layout == Some(inline::Layout::Item) { 6. } else { 4. };
            if x.len() as f64 > width * em || y.len() as f64 > 1.35 * em { continue }
            let text = cache.texts.entry(page).or_insert_with(|| pdf.extract_text(page, true));
            if let Some(tail) = inline::wrapped(p, text, scale, page, x, y, false) {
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
    // Store definitions after their anchor for page joining. CSS floats
    // precede the text they wrap, including when several share one anchor.
    let definition = |b: &Block| matches!(b, Block::Paragraph(p) if p.layout == Some(inline::Layout::Definition));
    let mut i = 0;
    while i + 1 < blocks.len() {
        let count = blocks[i + 1..].iter().take_while(|b| definition(b)).count();
        if count > 0 && matches!(blocks[i], Block::Paragraph(_)) && !definition(&blocks[i]) {
            blocks[i..=i + count].rotate_left(1);
        }
        i += count + 1;
    }
    let group = options.quality == Quality::HighAccuracy;
    // Both the reference and the note may be in printed regions. The
    // same analysis identifies unlinked notes for Read Aloud below.
    let mut printed = if options.notes == Notes::Popup && group
        && blocks.iter().any(|b| matches!(b, Block::Note(_))
            || blocks.len() > 1 && matches!(b, Block::Source(..))
            || matches!(b, Block::Paragraph(p) if p.text.starts_with(raised)))
    {
        let (w, h) = pdf.size(page);
        let text = cache.texts.entry(page).or_insert_with(|| pdf.extract_text(page, true));
        printed_notes(&mut blocks, text, page, h, (2048. / w.max(h)).min(3.))
    } else { PrintedNotes::default() };
    let linked = if options.notes == Notes::Popup {
        popup_notes(&blocks, &printed, group)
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
        let popup = linked.iter().find(|p| (p.note..p.end).contains(&i));
        if let Some(pair) = popup.filter(|p| p.note == i) {
            html.push_str(&format!(r#"<aside epub:type="footnote" id="note-{}">"#, pair.number));
        }
        match block {
            Block::Paragraph(s) => {
                html.push_str(&s.paragraph("", linked.iter().filter(|p| p.body == i)));
            }
            Block::Note(s) => {
                if popup.is_some() {
                    html.push_str(&s.paragraph("", std::iter::empty()));
                } else {
                    if options.notes == Notes::Inline
                        && (i == 0 || !matches!(blocks[i - 1], Block::Note(_)))
                    {
                        html.push_str("<hr/>");
                    }
                    html.push_str(&s.paragraph(r#" class="footnote""#, std::iter::empty()));
                }
            }
            Block::Source(x, y) | Block::Table(x, y) | Block::Figure(x, y) => {
                let (w, h) = pdf.size(page);
                let scale = (2048. / w.max(h)).min(3.);
                let image = image.get_or_insert_with(|| {
                    Painter::new(pdf).paint(page, scale, None, &Look::default())
                });
                let path = format!("region-{i}.png");
                let bytes = crop(image, x, y)?;
                let width = x.len() as f32 / scale / 11.;
                // Neither a table nor the whole-page fallback has a reliable reading order.
                let mut align = "center";
                let mut note_layer = false;
                let layer = if matches!(block, Block::Table(..))
                    || x.len() == image.width as usize && y.len() == image.height as usize
                {
                    String::new()
                } else {
                    let text = cache.texts.entry(page).or_insert_with(|| pdf.extract_text(page, true));
                    if options.quality == Quality::HighAccuracy && printed::at_margin(text, scale, x, y, w) {
                        align = "left";
                    }
                    let start = used.len();
                    let high = options.quality == Quality::HighAccuracy;
                    let tail = high && matches!(block, Block::Source(..))
                        && matches!(blocks[..i].last(), Some(Block::Paragraph(p))
                            if is_cut(&p.text) && p.layout.is_none()
                            && (p.last.0 * f64::from(scale) - x.start as f64).abs() < p.last.1 * f64::from(scale)
                            && (y.len() as f64) < 1.4 * p.last.1 * f64::from(scale));
                    let layer = printed::layer(text, page, i, scale, x, y, &mut used, &faces, high, tail);
                    // A printed region can belong entirely to a note
                    // even when there is no unambiguous popup target.
                    let continuation = matches!(blocks[..i].last(), Some(Block::Note(_)));
                    if options.notes != Notes::None && popup.is_none() && !layer.is_empty()
                        && matches!(block, Block::Source(..)) && (continuation || y.start as f32 > h * scale * 0.4)
                    {
                        let parts = printed.parts.get_or_insert_with(|| furniture::parts(page, &[Sheet::of(page, h, text)]));
                        note_layer = printed_note_layer(&used[start..], parts, continuation);
                    }
                    if matches!(block, Block::Figure(..)) && !layer.is_empty() {
                        format!(r#"<span data-pdf-figure="">{layer}</span>"#)
                    } else { layer }
                };
                let mut links = String::new();
                for pair in linked.iter().filter(|p| p.body == i) {
                    let Some([x, y, right, bottom]) = pair.hit else { continue };
                    let n = &pair.number;
                    links.push_str(&format!(
                        r##"<a epub:type="noteref" id="ref-{n}" href="#note-{n}" aria-label="{n}" style="position:absolute;left:{x}%;top:{y}%;width:{}%;height:{}%"></a>"##,
                        right - x, bottom - y,
                    ));
                }
                if links.is_empty() {
                    let class = if note_layer { r#" class="footnote""# } else { "" };
                    html.push_str(&format!(r#"<div{class} style="text-align:{align}"><img id="ink-{i}" src="{path}" style="width:{width}em;max-width:100%;height:auto"/>{layer}</div>"#));
                } else {
                    html.push_str(&format!(r#"<div style="text-align:{align}"><span style="display:inline-block;position:relative;width:{width}em;max-width:100%"><img id="ink-{i}" src="{path}" style="display:block;width:100%;height:auto"/>{links}</span>{layer}</div>"#));
                }
                files.insert(path, bytes);
            }
        }
        if popup.is_some_and(|p| p.end == i + 1) { html.push_str("</aside>"); }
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
    fn a_numbered_heading_requires_words_and_a_section_number() {
        assert!(section_heading("2.3", "Reasons for choosing a method"));
        assert!(!section_heading("2.", "A sentence with words"));
        assert!(!section_heading("2", "x = y"));
        assert!(!section_heading("1", "A long equation x = y"));
    }

    #[test]
    fn only_hide_a_ruled_masthead_between_confirmed_running_lines() {
        let mut image = Image { width: 240, height: 320, pixels: vec![255; 240 * 320 * 4], opaque: true };
        let mut lines: Vec<_> = [
            (Role::Running, 10..40, 5, "2 of 8"),
            (Role::Running, 160..230, 5, "Running title"),
            (Role::Body, 10..230, 40, "The first sentence on the page."),
        ].into_iter().map(|(role, x, top, text)| {
            for y in top..top + 8 {
                image.pixels[(240 * y + x.start) * 4..(240 * y + x.end) * 4].fill(0);
            }
            Line { role, x, y: top..top + 10, dots: vec![], prose: Some(text.into()) }
        }).collect();
        image.pixels[(240 * 13 + 10) * 4..(240 * 13 + 230) * 4].fill(0);
        assert!(matches!(plan(&image, &lines).unwrap().as_slice(), [Block::Paragraph(_)]));
        lines[1].role = Role::Body;
        assert!(matches!(plan(&image, &lines).unwrap()[0], Block::Source(..)));
        lines[1].role = Role::Running;
        image.pixels[(240 * 13 + 10) * 4..(240 * 13 + 230) * 4].fill(255);
        image.pixels[(240 * 8 + 70) * 4..(240 * 8 + 85) * 4].fill(0);
        assert!(matches!(plan(&image, &lines).unwrap()[0], Block::Source(..)));
    }

    #[test]
    fn only_allow_kerning_inside_a_hyphenated_word() {
        assert!(kerned_hyphen("an evidence‐", "based claim"));
        assert!(!kerned_hyphen("x‐", "ray"));
        assert!(!kerned_hyphen("net‐", "2"));
        assert!(!kerned_hyphen("one−", "two"));
        assert!(!kerned_hyphen("one‐ ", "two"));
    }

    #[test]
    fn short_columns_need_prose_in_column_order_and_an_empty_gutter() {
        let mut image = Image { width: 400, height: 640, pixels: vec![255; 400 * 640 * 4], opaque: true };
        let mut lines = Vec::new();
        for (x, y) in [(20..380, 344), (20..380, 518)] {
            image.pixels[(400 * y + x.start) * 4..(400 * y + x.end) * 4].fill(0);
        }
        for i in 0..16 {
            let x = if i < 8 { 20..190 } else { 210..380 };
            let y = 360 + (i % 8) * 18;
            image.pixels[(400 * y + x.start) * 4..(400 * y + x.end) * 4].fill(0);
            let mut p: Prose = "Ordinary words in a sentence".into();
            p.runs.push([0, 0, i * 32, p.text.len()]);
            lines.push(Line { role: Role::Body, x, y: y..y + 10, dots: vec![], prose: Some(p) });
        }
        let split = |image: &Image, lines: &[Line]| gutter(image, lines, 10, 0..400).is_some();
        assert!(split(&image, &lines));
        for l in &mut lines { l.x.end = l.x.start + 90; }
        assert!(!ordered_columns(&lines, 200, &(345..518), 400));
        for l in &mut lines { l.x.end = l.x.start + 170; }
        lines[8].prose.as_mut().unwrap().runs[0][2] = 32;
        assert!(!split(&image, &lines));
        lines[8].prose.as_mut().unwrap().runs[0][2] = 256;
        image.pixels[(400 * 430 + 20) * 4..(400 * 430 + 380) * 4].fill(0);
        assert!(!split(&image, &lines));
    }

    #[test]
    fn emphasis_is_level_but_scripts_and_math_fonts_are_not_prose() {
        let body = (10., 8., false);
        assert!(aligned_faces([body, (10., 11., false)].into_iter()));
        assert!(!aligned_faces([body, (8., 6., false)].into_iter()));
        assert!(!aligned_faces([body, (10., 9., true)].into_iter()));
        assert!(!aligned_faces([body, (10., 3., false)].into_iter()));
    }

    #[test]
    fn only_join_supported_note_continuations() {
        assert!(matches!(note_wrap("3 See https://example.org/a-", "part_b.html."), Some(NoteJoin::Url)));
        assert!(matches!(note_wrap("Journal of Testing", "40 (1984): 164–7."), Some(NoteJoin::Citation)));
        assert!(matches!(note_wrap("Accessed November", "29, 2017."), Some(NoteJoin::Citation)));
        assert!(matches!(note_wrap("Accessed April", "19, 2011, https://example.org/"), Some(NoteJoin::Citation)));
        let mut p = Prose { text: "See https://example.org/a-".into(), ..Default::default() };
        let at = p.text.len();
        p.extend(&Prose { text: "b_c.html;".into(), runs: vec![[0, 3, 20, 9]], ..Default::default() });
        assert_eq!(p.text, "See https://example.org/a-b_c.html;");
        assert_eq!(p.runs, [[at, 3, 20, 9]]);
        for (before, after) in [("Eq.", "2 (1972): 37–65."), ("See also", "29, 2017."),
            ("From", "x_1"), ("See https://example.org/", "x_1 + y"), ("Volume", "2 (1972) = 37")]
        {
            assert!(note_wrap(before, after).is_none());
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
    fn a_font_superior_requires_the_whole_number_and_a_prose_context() {
        let p = Prose {
            text: "Done.12 x2".into(),
            runs: vec![[0, 3, 10, 6], [6, 3, 30, 4]],
            ..Default::default()
        };
        assert!(superior_references(&p, 3, &[15]).is_empty());
        assert!(superior_references(&p, 4, &[15, 30]).is_empty());
        assert_eq!(superior_references(&p, 3, &[15, 30, 33]), vec![5..7]);
        let mut printed = PrintedNotes::default();
        printed.references.push(("12".into(), 0, 5..7));
        let blocks = [Block::Paragraph(p.clone()), Block::Note("12 A complete note.".into())];
        let links = popup_notes(&blocks, &printed, true);
        let html = p.paragraph("", links.iter());
        assert!(html.contains(r##"<sup><a epub:type="noteref" id="ref-12" href="#note-12">12</a></sup> x2"##));
        assert!(html.contains("data-pdf='[[0,3,10,5],[5,3,15,1],[6,3,30,1],[7,3,31,3]]'"));
    }

    #[test]
    fn combined_labels_need_distinct_lines_and_complete_notes() {
        let mut p = Prose {
            text: "³ First. ⁴ Second.".into(),
            runs: vec![[0, 0, 30, 9], [10, 0, 50, 11]],
            ..Default::default()
        };
        let small = [30..39, 50..61];
        let ranges = literal_labels(&p, 0, &small).unwrap();
        assert_eq!(ranges, [0..9, 10..21]);
        assert_eq!(p.slice(ranges[1].clone()).runs, [[0, 0, 50, 11]]);
        assert!(literal_labels(&p, 0, &[30..39]).is_none());
        p.text = "³ First, ⁴ Second.".into();
        assert!(literal_labels(&p, 0, &small).is_none());
        p.text = "³ First. ⁹ Second.".into();
        assert!(literal_labels(&p, 0, &small).is_none());
    }

    #[test]
    fn literal_labels_need_small_print_and_a_unique_reference() {
        let mut blocks = [
            Block::Paragraph("An observation.¹".into()),
            Block::Paragraph("¹ The supporting reference.".into()),
        ];
        let mut printed = PrintedNotes::default();
        assert!(popup_notes(&blocks, &printed, true).is_empty());
        printed.labels.push(1);
        assert_eq!(popup_notes(&blocks, &printed, true).len(), 1);
        blocks[0] = Block::Paragraph("First.¹ Second.¹".into());
        assert!(popup_notes(&blocks, &printed, true).is_empty());
        blocks[0] = Block::Paragraph("A power x¹".into());
        assert!(popup_notes(&blocks, &printed, true).is_empty());
    }

    #[test]
    fn literal_superscripts_keep_their_source_bytes_and_height() {
        let p = Prose {
            text: "A.³⁹ Next".into(),
            runs: vec![[0, 3, 10, 12]],
            ..Default::default()
        };
        let blocks = [Block::Paragraph(p.clone()), Block::Note("39 A note.".into())];
        let links = pair_notes(&blocks);
        let html = p.paragraph("", links.iter());
        assert!(html.contains(r##"href="#note-39">³⁹</a> Next"##), "{html}");
        assert!(!html.contains("<sup>"));
        assert!(html.contains("data-pdf='[[0,3,10,2],[2,3,12,5],[7,3,17,5]]'"), "{html}");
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
    fn a_printed_note_must_not_silence_unrelated_words() {
        let mut parts = furniture::Parts { notes: vec![20..55, 60..72], ..Default::default() };
        let words = [22..30, 40..55, 61..71];
        assert!(printed_note_layer(&words, &parts, true));
        assert!(!printed_note_layer(&words, &parts, false));
        parts.marks.push(20..22);
        assert!(printed_note_layer(&words, &parts, false));
        assert!(!printed_note_layer(&[61..71], &parts, false));
        assert!(!printed_note_layer(&[22..30, 56..59], &parts, false));
        assert!(!printed_note_layer(&[10..13, 40..55], &parts, true));
        assert!(!printed_note_layer(&[40..62], &parts, true));
        assert!(!printed_note_layer(&[], &parts, true));
    }

    #[test]
    fn separate_printed_notes_from_adjacent_body_ink() {
        let (page, mut lines) = margin_page(&[
            (40, 180, 20, 12, "Body formula"),
            (40, 180, 36, 10, "1 Printed note."),
        ]);
        for line in &mut lines { line.prose = None; }
        let split = |rows: &[Line]| bands(&page, rows, 0..320, 0..120, 12);
        assert!(matches!(&split(&lines)[..], [Block::Source(..)]));
        lines[1].role = Role::Note;
        assert!(matches!(&split(&lines)[..], [Block::Source(_, a), Block::Source(_, b)]
            if a.end <= b.start && b.start == 36));
    }

    #[test]
    fn a_printed_reference_can_open_a_wholly_printed_note() {
        let blocks = [Block::Source(10..100, 10..30), Block::Source(10..100, 80..100)];
        let mut printed = PrintedNotes::default();
        printed.marks.push(("3".into(), 0, [1., 2., 4., 7.]));
        printed.bands.insert(1, "3 A complete note.".into());
        let pairs = popup_notes(&blocks, &printed, true);
        assert_eq!(pairs.len(), 1);
        assert_eq!((pairs[0].body, pairs[0].note, pairs[0].end), (0, 1, 2));
        printed.bands.insert(1, "3 An incomplete".into());
        assert!(popup_notes(&blocks, &printed, true).is_empty());
    }

    #[test]
    fn grouped_note_keeps_original_image_and_requires_a_complete_tail() {
        let mut blocks = vec![
            Block::Paragraph("This result.³".into()),
            Block::Note("3 This proof uses".into()),
            Block::Source(5..100, 40..55),
            Block::Note("to finish the proof.".into()),
        ];
        let mut printed = PrintedNotes::default();
        assert!(popup_notes(&blocks, &printed, true).is_empty());
        printed.bands.insert(2, "the identity".into());
        let links = popup_notes(&blocks, &printed, true);
        assert_eq!(links.len(), 1);
        assert_eq!((links[0].note, links[0].end), (1, 4));
        assert!(popup_notes(&blocks, &printed, false).is_empty());
        printed.bands.insert(2, "the identity.".into());
        blocks[3] = Block::Note("The same holds by symmetry.".into());
        assert_eq!(popup_notes(&blocks, &printed, true)[0].end, 4);
        blocks[3] = Block::Note("4 A different note.".into());
        assert_eq!(popup_notes(&blocks, &printed, true)[0].end, 3);
        printed.bands.insert(2, "the identity".into());
        blocks.pop();
        assert!(popup_notes(&blocks, &printed, true).is_empty());
    }

    #[test]
    fn distinguish_editorial_dots_from_multiplication() {
        assert!(editorial_aside("They might ·in this case· infer a cause."));
        assert!(!editorial_aside("The product is x · y · z."));
        assert!(!editorial_aside("This is a·word·fragment."));
        assert!(!editorial_aside("We take ·one side."));
        let text = "Some evidence—·that is,\nwhat we can see·—remains.";
        let next = text.find('\n').unwrap() + 1;
        let notes = [0..next - 1, next..text.len()];
        assert!(wrapped_aside(text, 0, &notes) && wrapped_aside(text, next, &notes));
        assert!(!wrapped_aside(text, 0, &notes[..1]));
    }

    #[test]
    fn only_a_continuous_list_can_extend_a_note_onto_the_next_page() {
        let left = [
            Block::Paragraph("A claim.".into()),
            Block::Note("7 Three alternatives.".into()),
            Block::Note("1. The first.".into()),
            Block::Note("2. The second.".into()),
        ];
        let mut right = [Block::Paragraph("A claim.⁷".into()), Block::Note("3. The last.".into())];
        assert_eq!(across_note(&left, &right), Some((1, 1, "7".into())));
        assert!(across_note(&left[1..], &right).is_none());
        right[1] = Block::Note("4. Unrelated.".into());
        assert!(across_note(&left, &right).is_none());
        right[1] = Block::Note("3. An unfinished".into());
        assert!(across_note(&left, &right).is_none());
        right[1] = Block::Note("3 A separate note.".into());
        assert!(across_note(&left, &right).is_none());
    }

    #[test]
    fn a_numbered_list_in_a_note_is_not_three_separate_popups() {
        let mut blocks = vec![
            Block::Paragraph("First.¹ Later.²".into()),
            Block::Note("1 Consider these claims:".into()),
        ];
        for s in ["1. One claim.", "2. Another claim."] {
            let mut p = Prose::from(s);
            p.first.0 += 24.;
            blocks.push(Block::Note(p));
        }
        blocks.push(Block::Note("2 The next note.".into()));
        // Duplicate numbers in prose are ambiguous.
        assert!(pair_notes(&blocks).is_empty());
        blocks[0] = Block::Paragraph("First.¹⁹ Later.²⁰".into());
        blocks[1] = Block::Note("19 Consider these claims:".into());
        blocks[4] = Block::Note("20 The next note.".into());
        let links = pair_notes(&blocks);
        assert_eq!(links.len(), 2);
        assert_eq!((links[0].note, links[0].end), (1, 4));
        assert_eq!((links[1].note, links[1].end), (4, 5));
    }

    #[test]
    fn a_denominator_is_directly_below_the_raised_digit() {
        use super::super::kurbo::Rect;
        let digit = Rect::new(12., 10., 16., 17.);
        assert!(stacked_below(digit, Rect::new(9., 17., 20., 24.)));
        assert!(!stacked_below(digit, Rect::new(18., 17., 24., 24.)));
        assert!(!stacked_below(digit, Rect::new(0., 22., 50., 32.)));
    }

    #[test]
    fn a_printed_reference_needs_a_unique_target() {
        let blocks = vec![
            Block::Source(10..200, 40..55),
            Block::Note("4 A complete note.".into()),
        ];
        let mut printed = PrintedNotes::default();
        let hit = [40., 10., 43., 50.];
        printed.marks.push(("4".into(), 0, hit));
        let links = popup_notes(&blocks, &printed, true);
        assert_eq!(links[0].hit, Some(hit));
        printed.marks.push(("4".into(), 0, hit));
        assert!(popup_notes(&blocks, &printed, true).is_empty());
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
    fn section_references_are_punctuation_in_prose() {
        for math in [Math::Auto, Math::Original, Math::Text] {
            for text in ["In §1 I will talk about the problem.", "See § 1.2.", "Compare §§ 2–4."] {
                assert!(plain(text, math), "{text}");
            }
            assert!(!plain("In §1 the area is x².", math));
        }
        assert!(!plain("By §1 we have x ∈ S.", Math::Auto));
    }

    #[test]
    fn quoted_prose_and_inline_quantifiers_keep_their_source_characters() {
        for math in [Math::Auto, Math::Text, Math::Original] {
            assert!(plain("Itʼs a quotation ending with “hereˮ.", math));
        }
        for text in ["This sentence uses ¬∃xP(x) as its example.", "Each sentence uses ∀xQ(x) in the example."] {
            assert!(quantified_prose(text));
            assert!(!plain(text, Math::Original));
        }
        for text in ["∀xP(x)", "One ∃x", "We can write ∃x(x = 2) here.",
            "We can write ∀x∈S here.", "This gives ∃xP(x²) immediately."] {
            assert!(!quantified_prose(text), "{text}");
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
    fn numbers_need_intact_amounts_or_identifiers_in_prose() {
        for s in ["They voted on bill #187, which passed.", "It cost $20,000.", "£5 per month or €50.25 per year.", "She paid ¥300 for it.",
            "Why pay $2 for one bite?", "We paid $30, then received $3 back."] {
            assert!(numbered_prose(s), "{s}");
        }
        for s in ["Here #x denotes the number.", "Write the code #12.5 here.", "$20", "A, B, $99", "We paid $ 20.", "It was $5 12.", "It was $1,00.",
            "The sum is $2n-1.", "The cost is $3 - $2 = $1.", "We compute $3 x 4.",
            "Return $value to caller.", "The equation $2 + x$ follows.", "They paid $4.95J."] {
            assert!(!numbered_prose(s), "{s}");
        }
    }

    #[test]
    fn outline_confirms_wrapped_heading_and_doi_before_joining_pages() {
        let mut blocks = ["4 Looking at", "the stars", "A night under", "DOI: 10.1234/book-4"]
            .into_iter().map(|s| Block::Paragraph(s.into())).collect::<Vec<_>>();
        chapter_opening(&mut blocks, "A different title");
        assert_eq!(blocks.len(), 4);
        chapter_opening(&mut blocks, "Looking at the stars");
        assert!(matches!(&blocks[..], [Block::Paragraph(a), Block::Note(b), Block::Paragraph(c)]
            if a.text == "4 Looking at the stars" && a.layout == Some(inline::Layout::Heading)
                && b.text == "DOI: 10.1234/book-4" && c.text == "A night under"));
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
        number.y = 18..25;
        body.x.start = 35;
        assert_eq!(detached_note(&number, &body).unwrap().text, "12 A citation.");
        number.y = 14..21;
        assert!(detached_note(&number, &body).is_none());
        number.y = 18..25;
        body.x.start = 40;
        assert!(detached_note(&number, &body).is_none());
        body.x.start = 28;
        number.role = Role::Body;
        assert!(detached_note(&number, &body).is_none());
    }

    fn margin_page(rows: &[(usize, usize, usize, usize, &str)]) -> (Image, Vec<Line>) {
        let mut page = Image { width: 320, height: 120, pixels: vec![255; 320 * 120 * 4], opaque: true };
        let lines = rows.iter().enumerate().map(|(i, &(start, width, top, height, s))| {
            let x = start..start + width;
            for y in top..top + height - 1 {
                page.pixels[4 * (320 * y + x.start)..4 * (320 * y + x.end)].fill(0);
            }
            let mut p = Prose::from(s);
            p.runs.push([0, 0, i * 60, s.len()]);
            Line { role: Role::Body, x, y: top..top + height, prose: Some(p), dots: vec![] }
        }).collect();
        (page, lines)
    }

    fn region(kind: f32, x: f32, y: f32, right: f32, bottom: f32) -> [f32; 10] {
        [kind, 0.98, x, y, right, y, right, bottom, x, bottom]
    }

    #[test]
    fn keep_detached_overbars_and_indented_code_in_print() {
        let (mut page, mut lines) = margin_page(&[
            (20, 180, 20, 10, "Find the complement of A."),
            (20, 120, 40, 10, "def function():"),
            (40, 120, 55, 10, "return result"),
            (20, 180, 70, 10, "Continue the discussion."),
        ]);
        let formula = region(15., 160., 17., 178., 30.);
        assert!(!guided::preserve(&page, &mut lines, &[formula]));
        // The bar is above the glyph box. Leave a blank line beneath it.
        page.pixels[4*(18*320+162)..4*(18*320+171)].fill(0);
        assert!(!guided::preserve(&page, &mut lines, &[formula]));
        page.pixels[4*(20*320)..4*(21*320)].fill(255);
        assert!(guided::preserve(&page, &mut lines, &[formula, region(1., 15., 38., 162., 67.)]));
        assert!(lines[..3].iter().all(|l| l.prose.is_none()));
        assert!(lines[3].prose.is_some());
    }

    #[test]
    fn a_display_must_retain_every_mark_in_one_crop() {
        let (mut page, _) = margin_page(&[(60, 90, 40, 10, "Formula")]);
        let rows = [region(22., 0., 0., 310., 30.), region(15., 84., 4., 120., 10.),
            region(5., 58., 32., 160., 55.)];
        let blocks = [Block::Source(60..150, 40..50)];
        assert!(guided::intact_displays(&page, &blocks, &rows));
        page.pixels[4*(35*320+78)] = 0;
        assert!(!guided::intact_displays(&page, &blocks, &rows));
        assert!(!guided::intact_displays(&page, &blocks, &rows[..2]));
    }

    #[test]
    fn captions_cannot_interrupt_a_word_across_columns() {
        let (page, lines) = margin_page(&[
            (20, 120, 100, 8, "The simula-"),
            (175, 120, 48, 8, "Figure 1. A model."),
            (175, 120, 65, 8, "tor is ready."),
        ]);
        let p = |i: usize| Block::Paragraph(lines[i].prose.clone().unwrap());
        let blocks = || vec![p(0), Block::Figure(175..290, 4..44), p(1), p(2)];
        let rows = [region(22., 172., 64., 298., 92.), region(14., 175., 4., 290., 44.),
            region(7., 172., 46., 300., 57.)];
        assert_eq!(guided::split(&page, blocks(), &rows[..2], &lines).len(), 4);
        let joined = guided::split(&page, blocks(), &rows, &lines);
        assert!(matches!(&joined[..], [Block::Figure(..), Block::Paragraph(c), Block::Paragraph(p)]
            if c.text == "Figure 1. A model." && p.text == "The simulator is ready."));
        let mut continuing = blocks();
        if let Block::Paragraph(p) = &mut continuing[0] { p.text = "the simula-".into(); }
        let joined = guided::split(&page, continuing, &rows, &lines);
        assert!(matches!(&joined[..], [Block::Paragraph(p), Block::Figure(..), Block::Paragraph(_)]
            if p.text == "the simulator is ready."));
    }

    #[test]
    fn a_float_must_clear_the_whole_fragmented_paragraph() {
        let (page, lines) = margin_page(&[
            (20, 120, 45, 8, "Previous paragraph."),
            (20, 120, 60, 8, "The sample includes"),
            (20, 120, 85, 8, "and the source is"),
            (20, 120, 100, 8, "ABC. The results are"),
            (175, 120, 48, 8, "Figure 1. A model."),
            (175, 120, 65, 8, "consistent with the"),
        ]);
        let p = |i: usize| Block::Paragraph(lines[i].prose.clone().unwrap());
        let blocks = vec![p(0), p(1), Block::Source(20..140, 72..80), p(2), p(3),
            Block::Figure(175..290, 4..44), p(4), p(5)];
        let rows = [region(22., 18., 58., 145., 110.), region(22., 172., 64., 298., 92.),
            region(14., 175., 4., 290., 44.), region(7., 172., 46., 300., 57.)];
        let joined = guided::split(&page, blocks, &rows, &lines);
        assert!(matches!(&joined[..], [Block::Paragraph(a), Block::Figure(..), Block::Paragraph(c),
            Block::Paragraph(b), Block::Source(..), Block::Paragraph(d), Block::Paragraph(e)]
            if a.text == "Previous paragraph." && c.text == "Figure 1. A model."
                && b.text == "The sample includes" && d.text == "and the source is"
                && e.text == "ABC. The results are consistent with the"));
    }

    #[test]
    fn sidebar_requires_an_uninterrupted_gutter() {
        let mut rows = vec![];
        let mut boxes = vec![];
        for i in 0..4 {
            let y = 12 + 15*i;
            rows.push((10, 52, y, 8, "Side text"));
            rows.push((85, 210, y, 8, "Main paragraph"));
            boxes.push(region(22., 9., y as f32, 64., (y+9) as f32));
            boxes.push(region(22., 82., y as f32, 298., (y+9) as f32));
        }
        let (mut page, lines) = margin_page(&rows);
        assert!(guided::sidebar(&page, &lines, &boxes).is_some());
        page.pixels[4*(41*320+60)..4*(41*320+90)].fill(0);
        assert!(guided::sidebar(&page, &lines, &boxes).is_none());
    }

    #[test]
    fn interleaved_columns_above_a_figure_need_independent_layout_evidence() {
        let mut rows = Vec::new();
        for i in 0..6 {
            rows.push((20, 124, 4 + 8*i, 6, "Left column text"));
            rows.push((176, 124, 4 + 8*i, 6, "Right column text"));
        }
        let (mut page, mut lines) = margin_page(&rows);
        page.pixels[4*320*55..4*320*58].fill(0);
        for y in 4..50 {
            page.pixels[4*(320*y+160)] = 0;
        }
        let left = [22., 0.99, 20., 4., 144., 4., 144., 50., 20., 50.];
        let right = [22., 0.99, 176., 4., 300., 4., 300., 50., 176., 50.];
        let figure = [14., 0.97, 0., 60., 320., 60., 320., 120., 0., 120.];
        let end = guided::panel_start(&page, &lines).unwrap();
        let split = |page: &Image, lines: &[Line], rows: &[[f32; 10]]|
            guided::above_panel(page, lines, rows, end);
        let good = [left, right, figure];
        let blocks = split(&page, &lines, &good).unwrap();
        assert!(matches!(blocks.last(), Some(Block::Figure(x,y)) if *x == (0..320) && *y == (end..120)));
        let text: Vec<_> = blocks.iter().filter_map(|b| match b {
            Block::Paragraph(p) => Some(p.text.as_str()), _ => None,
        }).collect();
        let text = text.join(" ");
        assert_eq!((text.matches("Left").count(), text.matches("Right").count()), (6, 6));
        assert!(text.rfind("Left").unwrap() < text.find("Right").unwrap());
        // Uppercase starts a new paragraph. Lowercase can finish the left one.
        let separate = text.len();
        let n = blocks.len();
        lines[1].prose.as_mut().unwrap().text.replace_range(..1, "r");
        let joined = split(&page, &lines, &good).unwrap();
        assert_eq!(joined.len() + 1, n);
        assert!(joined.iter().any(|b| matches!(b, Block::Paragraph(p)
            if p.text.contains("text right") && p.text.len() == separate)));
        assert!(split(&page, &lines, &[left, figure]).is_none());
        assert!(split(&page, &lines, &[left, right]).is_none());
        for label in [3., 5., 14., 21.] {
            let mut crossing = figure;
            crossing[0] = label;
            crossing[3] = 45.;
            assert!(split(&page, &lines, &[left, right, figure, crossing]).is_none());
        }
        page.pixels[4*(320*32+155)] = 0;
        assert!(split(&page, &lines, &good).is_none());
        page.pixels[4*(320*32+155)] = 255;
        lines[0].x.end = 200;
        assert!(split(&page, &lines, &good).is_none());
    }

    #[test]
    fn framed_prose_requires_a_closed_border_and_no_unexplained_ink() {
        let (mut page, mut lines) = margin_page(&[
            (40, 160, 20, 12, "Worked example"),
            (40, 220, 50, 12, "Consider a simple"),
            (40, 180, 67, 12, "example."),
        ]);
        lines[0].prose.as_mut().unwrap().parts.push(inline::Part {
            at: 0..14, kind: inline::Kind::Bold,
        });
        for y in 5..100 {
            for x in 20..280 {
                if y == 5 || y == 99 || x == 20 || x == 279 {
                    page.pixels[4 * (320 * y + x)] = 0;
                }
            }
        }
        let split = |page: &Image, lines: &[Line], rows: &[[f32; 10]]| {
            guided::split(page, vec![Block::Source(20..280, 5..100)], rows, lines)
        };
        let blocks = split(&page, &lines, &[]);
        assert!(matches!(&blocks[..], [Block::Paragraph(_), Block::Paragraph(p)]
            if p.layout == Some(inline::Layout::Inset) && p.text == "Consider a simple example."));
        let table = [21., 0.9, 35., 10., 260., 10., 260., 86., 35., 86.];
        assert!(matches!(split(&page, &lines, &[table])[..], [Block::Source(..)]));
        page.pixels[4 * (320 * 99 + 279)] = 255;
        assert!(matches!(split(&page, &lines, &[])[..], [Block::Paragraph(_), Block::Paragraph(_)]));
        let edge = 4 * (320 * 30 + 20);
        page.pixels[edge] = 255;
        assert!(matches!(split(&page, &lines, &[])[..], [Block::Source(..)]));
        page.pixels[edge] = 0;
        page.pixels[4 * (320 * 40 + 110)] = 0;
        assert!(matches!(split(&page, &lines, &[])[..], [Block::Source(..)]));
    }

    #[test]
    fn only_compose_a_spacing_accent_in_a_word() {
        assert_eq!(overprinted_accent("K¨", "onig"), Some(('ö', 1)));
        assert_eq!(overprinted_accent("na¨", "ıve"), Some(('ï', 2)));
        assert_eq!(overprinted_accent("¨", "x"), None);
        assert_eq!(overprinted_accent("A´", " b"), None);
        assert_eq!(overprinted_accent("a", "b"), None);
    }

    #[test]
    fn a_full_page_of_notation_needs_positive_prose_evidence() {
        let row = |kind| [kind, 0.95, 0., 0., 0., 0., 0., 0., 0., 0.];
        assert!(!proof_layout(&[row(15.)]));
        assert!(!proof_layout(&[row(22.)]));
        assert!(proof_layout(&[row(15.), row(22.)]));
        for kind in [3., 5., 14., 21.] {
            assert!(!proof_layout(&[row(15.), row(22.), row(kind)]));
        }
    }

    #[test]
    fn references_need_repeated_citations_and_a_second_indent() {
        let sample = |s| {
            let rows: Vec<_> = (0..12).map(|i| {
                if i % 3 == 1 { (36, 120, i * 9, 8, "title continues.") }
                else { (24, 170, i * 9, 8, s) }
            }).collect();
            let (_, mut lines) = margin_page(&rows);
            hanging_entries(&mut lines);
            lines
        };
        let refs = sample("Smith, A. 2010. Example");
        assert_eq!(refs.iter().filter(|l| l.prose.as_ref().unwrap().layout == Some(inline::Layout::Entry)).count(), 8);
        assert!(sample("A normal paragraph.").iter().all(|l| l.prose.as_ref().unwrap().layout.is_none()));
        assert!(url_wrap("See https://example.org/", "document?id=15"));
        assert!(!url_wrap("The expression is", "x=1"));
    }

    #[test]
    fn a_figure_keeps_its_wrapped_label_but_leaves_the_caption_readable() {
        let (mut page, lines) = margin_page(&[
            (120, 90, 52, 10, "A short"),
            (120, 90, 65, 10, "axis label"),
            (20, 200, 85, 10, "Figure 1. A comparison."),
        ]);
        for y in 10..48 {
            page.pixels[4 * (y * 320 + 20)..4 * (y * 320 + 300)].fill(0);
        }
        let mut label = lines[0].prose.clone().unwrap();
        label.append(lines[1].prose.as_ref().unwrap());
        let split = |rows: &[[f32; 10]]| guided::split(&page, vec![
            Block::Source(20..300, 10..48), Block::Paragraph(label.clone()),
            Block::Paragraph(lines[2].prose.clone().unwrap()),
        ], rows, &lines);
        let chart = [3., 0.9, 20., 10., 300., 10., 300., 75., 20., 75.];
        let caption = [7., 0.9, 20., 85., 220., 85., 220., 95., 20., 95.];
        assert_eq!(split(&[chart]).len(), 3);
        let wrapped = [7., 0.9, 20., 76., 220., 76., 220., 96., 20., 96.];
        assert_eq!(split(&[chart, wrapped]).len(), 3);
        assert!(matches!(&split(&[chart, caption])[..],
            [Block::Figure(x, y), Block::Paragraph(p)] if *x == (20..300) && *y == (10..75)
                && p.text.starts_with("Figure 1.")));
    }

    #[test]
    fn a_frame_classified_as_a_table_needs_single_column_prose() {
        let rows = (0..6).map(|i| (38, 244, 14 + i * 15, 10, "A single line of ordinary prose inside a box.")).collect::<Vec<_>>();
        let (mut page, mut lines) = margin_page(&rows);
        for y in 5..108 {
            for x in 20..300 {
                if x == 20 || x == 299 || y == 5 || y == 106 || y == 107 && x > 120 {
                    page.pixels[4 * (320 * y + x)] = 0;
                }
            }
        }
        let table = [21., 0.95, 20., 5., 300., 5., 300., 108., 20., 108.];
        let split = |lines: &[Line]| guided::split(&page, vec![Block::Source(20..300, 5..108)], &[table], lines);
        assert!(split(&lines).iter().any(|b| matches!(b, Block::Paragraph(_))));
        lines[3].y = lines[2].y.clone();
        assert!(!split(&lines).iter().any(|b| matches!(b, Block::Paragraph(_))));
    }

    #[test]
    fn a_table_inside_a_frame_stays_intact_between_readable_paragraphs() {
        let (mut page, lines) = margin_page(&[
            (40, 220, 15, 12, "This paragraph explains which quantities the table compares and why."),
            (40, 80, 40, 12, "First cell"),
            (175, 80, 40, 12, "Second cell"),
            (40, 220, 75, 12, "The next paragraph discusses the measurements and their limitations in detail."),
        ]);
        for y in 4..100 {
            for x in 20..280 {
                if x == 20 || x == 279 || y == 99 || y == 4 && !(130..170).contains(&x) {
                    page.pixels[4 * (320 * y + x)] = 0;
                }
            }
        }
        let text = [22., 0.95, 39., 14., 261., 14., 261., 28., 39., 28.];
        let table = [21., 0.95, 39., 35., 261., 35., 261., 60., 39., 60.];
        let frames = guided::frames(&page, &lines).unwrap();
        let blocks = guided::split(&page, frames, &[text, table, table], &lines);
        assert!(matches!(blocks.as_slice(), [Block::Paragraph(a), Block::Table(x, y), Block::Paragraph(b)]
            if a.text.starts_with("This") && b.text.starts_with("The next")
                && x.contains(&40) && x.contains(&254) && y.contains(&40) && y.contains(&50)));
        page.pixels[4 * (320 * 42 + 20)] = 255;
        assert!(guided::frames(&page, &lines).is_none());
    }

    #[test]
    fn ruled_table_preserves_neighboring_columns_and_requires_both_rules() {
        let (mut page, lines) = margin_page(&[(40, 100, 50, 12, "continued cell")]);
        for y in [36, 78] {
            page.pixels[4 * (y * 320 + 20)..4 * (y * 320 + 300)].fill(0);
        }
        let table = [21., 0.99, 20., 35., 300., 35., 300., 79., 20., 79.];
        let split = |page: &Image| guided::split(page, vec![
            Block::Paragraph("Previous column".into()),
            Block::Source(20..300, 36..37),
            Block::Paragraph("continued cell".into()),
            Block::Source(20..300, 78..79),
            Block::Paragraph("Next column".into()),
        ], &[table], &lines);
        assert!(matches!(&split(&page)[..], [Block::Paragraph(a), Block::Table(_, y), Block::Paragraph(b)]
            if a.text == "Previous column" && *y == (36..79) && b.text == "Next column"));
        page.pixels[4 * (60 * 320 + 2)] = 0;
        assert_eq!(split(&page).len(), 5);
        page.pixels[4 * (60 * 320 + 2)] = 255;
        page.pixels[4 * (78 * 320 + 150)..4 * (78 * 320 + 151)].fill(255);
        assert_eq!(split(&page).len(), 5);
    }

    #[test]
    fn a_wrapped_glossary_label_between_full_width_regions() {
        let (page, mut lines) = margin_page(&[
            (10, 300, 2, 12, "A wide introduction."),
            (10, 220, 45, 12, "A blue moon is unusual."),
            (250, 60, 45, 9, "Blue"),
            (250, 60, 57, 9, "moon: twice monthly"),
            (10, 300, 90, 12, "A wide conclusion."),
        ]);
        for l in &mut lines[2..4] {
            l.prose.as_mut().unwrap().parts.push(inline::Part { at: 0..4, kind: inline::Kind::Bold });
        }
        let blocks = margin_definition(&page, &lines, &[]).unwrap();
        assert!(matches!(&blocks[..], [Block::Paragraph(a), Block::Paragraph(b), Block::Paragraph(c), Block::Paragraph(d)]
            if a.text == "A wide introduction." && d.text == "A wide conclusion." && b.text == "A blue moon is unusual."
                && c.layout == Some(inline::Layout::Definition) && c.text == "Blue moon: twice monthly"
                && c.runs.len() == 2));
    }

    #[test]
    fn margin_definitions_follow_their_paragraph_without_splitting_a_list() {
        for left in [false, true] {
            let x = if left { 90 } else { 10 };
            let side = if left { 10 } else { 250 };
            let (mut page, mut lines) = margin_page(&[
                (x, 220, 10, 12, "A “blue moon” is"),
                (side, 60, 11, 9, "Blue moon:"),
                (side, 60, 23, 9, "a second full moon"),
                (x, 180, 27, 12, "an uncommon sight."),
                (side, 60, 35, 9, "within a month"),
                (x, 160, 50, 12, "1. First item."),
                (x, 160, 68, 12, "2. Second item."),
            ]);
            for l in &mut lines[5..] {
                l.prose.as_mut().unwrap().layout = Some(inline::Layout::Item);
            }
            let blocks = margin_definition(&page, &lines, &[]).unwrap();
            let text: Vec<_> = blocks.iter().map(|b| match b {
                Block::Paragraph(p) => p.text.as_str(),
                _ => panic!("unexpected image"),
            }).collect();
            assert_eq!(text, ["A “blue moon” is an uncommon sight.",
                "Blue moon: a second full moon within a month", "1. First item.", "2. Second item."]);
            let label = lines[1].prose.as_mut().unwrap();
            label.text = "Blue star:".into();
            assert!(margin_definition(&page, &lines, &[]).is_none());
            lines[1].prose.as_mut().unwrap().text = "Blue moon:".into();
            let cut = if left { x - 6 } else { x + 226 };
            page.pixels[4 * (20 * 320 + cut)] = 0;
            assert!(margin_definition(&page, &lines, &[]).is_none());
        }
    }

    #[test]
    fn two_definitions_need_two_distinct_anchors_in_order() {
        let (page, mut lines) = margin_page(&[
            (10, 220, 10, 12, "We use kinetic energy."),
            (250, 60, 10, 9, "Kinetic energy: the energy of motion"),
            (10, 220, 50, 12, "Now consider momentum."),
            (250, 60, 50, 9, "Momentum: the product of mass and velocity"),
            (10, 220, 90, 12, "The argument continues."),
        ]);
        let blocks = margin_definition(&page, &lines, &[]).unwrap();
        assert_eq!(blocks.len(), lines.len());
        for (b, l) in blocks.iter().zip(&lines) {
            assert!(matches!(b, Block::Paragraph(p) if p.runs == l.prose.as_ref().unwrap().runs));
        }
        lines[2].prose.as_mut().unwrap().text = "Now consider acceleration.".into();
        assert!(margin_definition(&page, &lines, &[]).is_none());
    }

    #[test]
    fn glossary_terms_follow_one_complete_paragraph_in_source_order() {
        let (page, mut lines) = margin_page(&[
            (10, 220, 10, 12, "Kinetic energy depends on"),
            (250, 60, 10, 9, "Kinetic energy: the energy of motion"),
            (10, 220, 27, 12, "speed, as does"),
            (10, 220, 44, 12, "the momentum.¹⁸"),
            (250, 60, 44, 9, "Momentum: the product of mass and velocity"),
        ]);
        let blocks = margin_definition(&page, &lines, &[]).unwrap();
        assert_eq!(blocks.len(), 3);
        assert!(matches!(&blocks[1], Block::Paragraph(p) if p.text.starts_with("Kinetic energy:")));
        assert!(matches!(&blocks[2], Block::Paragraph(p) if p.text.starts_with("Momentum:")));
        lines[3].prose.as_mut().unwrap().text = "the momentum".into();
        assert!(margin_definition(&page, &lines, &[]).is_none());
        lines[0].prose.as_mut().unwrap().text = "Momentum depends on".into();
        lines[3].prose.as_mut().unwrap().text = "kinetic energy.".into();
        assert!(margin_definition(&page, &lines, &[]).is_none());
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
        assert!(dialogue::marker("(b)"));
        assert!(!dialogue::marker("(42)"));
        let label = lines.iter_mut().find(|l| l.x.start == 258).unwrap();
        label.role = Role::MarginLabel;
        label.prose = Some("(b)".into());
        let blocks = plan(&image, &lines).unwrap();
        assert!(matches!(&blocks[0], Block::Paragraph(p) if p.text == "(b) topic"));
        image.pixels[4*(320*16+238)..4*(320*16+258)].fill(0);
        assert!(matches!(plan(&image, &lines).unwrap()[0], Block::Source(..)));
    }

    #[test]
    fn printed_contents_need_ordered_page_numbers_beside_text() {
        let mut blocks = vec![];
        let mut lines = vec![];
        for (i, page) in ["12", "24", "31"].into_iter().enumerate() {
            let y = i * 24..i * 24 + 10;
            blocks.push(Block::Source(10..160, y.clone()));
            for (role, x, s) in [(Role::Body, 10..100, "Section title"), (Role::Number(page.parse().unwrap()), 135..160, page)] {
                lines.push(Line { role, x, y: y.clone(), dots: vec![], prose: Some(s.into()) });
            }
        }
        assert!(contents_rows(&blocks, &lines, 10));
        lines[5].role = Role::Number(19);
        assert!(!contents_rows(&blocks, &lines, 10));
        lines[5].role = Role::Number(31);
        lines[0].role = Role::Running;
        assert!(!contents_rows(&blocks, &lines, 10));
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
