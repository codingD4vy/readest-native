//! Keep the original ink of mathematics within otherwise reflowable lines.
use super::super::{kurbo::Rect, text::ReflowFace};
use super::{Image, Line, Math, Options, Prose, Role, Text, ink, plain};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{borrow::Cow, ops::Range, sync::LazyLock};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(super) enum Layout {
    Heading,
    Item,
    Inset,
    Turn,
    Definition,
    Entry,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Part {
    pub at: Range<usize>,
    pub kind: Kind,
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) enum Kind {
    Bold,
    Italic,
    Ink(Clip),
}

#[derive(Clone, Serialize, Deserialize)]
pub(super) struct Clip {
    pub page: usize,
    pub x: Range<usize>,
    pub y: Range<usize>,
    em: f32,
    baseline: f32,
}

impl Clip {
    pub fn id(&self) -> String {
        format!(
            "formula-{}-{}-{}-{}-{}",
            self.page, self.x.start, self.y.start, self.x.end, self.y.end
        )
    }
}

impl Part {
    pub fn is_ink(&self) -> bool {
        matches!(self.kind, Kind::Ink(_))
    }

    pub fn slice(&self, range: &Range<usize>) -> Option<Self> {
        let at = self.at.start.max(range.start)..self.at.end.min(range.end);
        (!at.is_empty()).then(|| Self {
            at: at.start - range.start..at.end - range.start,
            kind: self.kind.clone(),
        })
    }
}

pub(super) fn valid(p: &Prose, page: usize, w: usize, h: usize) -> bool {
    let mut last = 0;
    p.parts.iter().all(|part| {
        if part.at.start < last || part.at.is_empty() || p.text.get(part.at.clone()).is_none() {
            return false;
        }
        last = part.at.end;
        match &part.kind {
            Kind::Ink(c) => {
                c.page == page
                    && !c.x.is_empty()
                    && c.x.end <= w
                    && !c.y.is_empty()
                    && c.y.end <= h
                    && c.em.is_finite()
                    && c.em >= 1.
                    && c.baseline.is_finite()
                    && c.baseline.abs() <= h as f32 + c.em
            }
            _ => true,
        }
    })
}

impl Prose {
    pub(super) fn inline(&self, range: Range<usize>) -> String {
        use std::fmt::Write;
        let mut out = String::new();
        let mut at = range.start;
        for part in &self.parts {
            let from = range.start.max(part.at.start);
            let to = range.end.min(part.at.end);
            if from >= to {
                continue;
            }
            out += &self.unstyled(at..from);
            let text = self.unstyled(from..to);
            match &part.kind {
                Kind::Bold => write!(out, "<strong>{text}</strong>").unwrap(),
                Kind::Italic => write!(out, "<em>{text}</em>").unwrap(),
                Kind::Ink(c) => {
                    let id = c.id();
                    let width = c.x.len() as f32 / c.em;
                    let offset = (c.baseline - c.y.end as f32) / c.em;
                    // Keep the same text for copying and speech. The hidden span
                    // contributes its actual byte count to the paragraph's anchors.
                    let len = to - from;
                    write!(out, r#"<img id="{id}" src="{id}.png" alt="" style="display:inline!important;width:{width:.3}em!important;max-width:100%!important;height:auto!important;vertical-align:{offset:.3}em!important;margin:0!important"/><span data-region="{id}" data-words="[[0,{len},[0,0,1,1]]]" style="font-size:0!important;line-height:0!important;opacity:0!important;pointer-events:none!important">{text}</span>"#).unwrap();
                }
            }
            at = to;
        }
        out += &self.unstyled(at..range.end);
        out
    }
}

// Resolve horizontal crop boundaries against the actual printed strip. Never
// use a detector rectangle alone to cut the edges of an expression.
pub(super) fn fit<'a>(p: &'a Prose, image: &Image, strip: &Range<usize>) -> Option<Cow<'a, Prose>> {
    if !p.parts.iter().any(Part::is_ink) {
        return Some(Cow::Borrowed(p));
    }
    let width = image.width as usize;
    let painted = |x, y| painted(image, x, y);
    let column = |x| strip.clone().any(|y| painted(x, y));
    let mut out = p.clone();
    let mut right = 0;
    for part in &mut out.parts {
        let Kind::Ink(c) = &mut part.kind else {
            continue;
        };
        let radius = (0.32 * c.em).ceil().min(64.) as usize;
        let gap = |x: usize| {
            (x.saturating_sub(radius)..(x.saturating_add(radius).saturating_add(1)).min(width))
                .filter(|&v| !column(v))
                .min_by_key(|v| v.abs_diff(x))
        };
        let left = gap(c.x.start)?;
        let end = gap(c.x.end)?;
        let mut occupied = (left..end).filter(|&x| column(x));
        let start = occupied.next()?;
        if start < right {
            return None;
        }
        right = occupied.next_back().unwrap_or(start) + 1;
        // Include a blank border so interpolation doesn't repeat edge ink.
        c.x = start.saturating_sub(1)..(right + 1).min(width);
        let mut ink_rows = strip
            .clone()
            .filter(|&y| c.x.clone().any(|x| painted(x, y)));
        let first = ink_rows.next()?;
        let end = ink_rows.next_back().unwrap_or(first) + 1;
        let empty = |y| c.x.clone().all(|x| !painted(x, y));
        let upper = first > 0
            && (empty(first - 1)
                || first == strip.start && first >= 2 && c.y.start < first && empty(first - 2));
        c.y = first - usize::from(upper)
            ..end + usize::from(end < image.height as usize && empty(end));
    }
    Some(Cow::Owned(out))
}

pub(super) fn starts_formula(p: &Prose) -> bool {
    p.parts.first().is_some_and(|part| part.at.start == 0 && part.is_ink())
}

// Blank rows can separate a large operator from both its limits. Keep
// the printed stack only if every mark in both strips belongs to a
// tall operator and widening its clip takes no ink from adjacent words.
pub(super) fn limits(blocks: &mut Vec<super::Block>, text: &Text, image: &Image, scale: f32) {
    use super::Block;
    let layout = text.layout();
    let mut i = 0;
    while i + 2 < blocks.len() {
        let start = i;
        i += 1;
        let [Block::Source(top, above), Block::Paragraph(p), Block::Source(bottom, below)] =
            &blocks[start..start + 3] else { continue };
        if above.end >= below.start { continue; }
        if !p.parts.iter().any(Part::is_ink) { continue; }
        let mut next = p.clone();
        let mut columns = Vec::new();
        for part in &mut next.parts {
            let Kind::Ink(c) = &mut part.kind else { continue };
            if c.y.len() as f32 <= 1.2 * c.em || above.len().max(below.len()) as f32 > c.em
                || c.y.start < above.end || c.y.end > below.start
                || (c.y.start - above.end).max(below.start - c.y.end) as f32 > 0.6 * c.em
            {
                continue;
            }
            let operator = layout.runs.iter().find(|r| {
                let center = r.frame.center();
                c.x.contains(&((center.x * f64::from(scale)) as usize))
                    && c.y.contains(&((center.y * f64::from(scale)) as usize))
                    && text.reflow_face(&text.pieces[r.piece]).math
                    && matches!(text.content[r.text.clone()].trim(), "∧" | "∨" | "⋀" | "⋁" | "∑" | "∏" | "⋃" | "⋂")
            });
            let Some(op) = operator else { continue };
            let center = (op.frame.center().x * f64::from(scale)) as usize;
            if let Some(span) = stack(image, above, below, c, center) {
                columns.push(span);
            }
        }
        let covered = |x: &Range<usize>, y: &Range<usize>| {
            x.clone().all(|a| columns.iter().any(|span| span.contains(&a))
                || y.clone().all(|b| !painted(image, a, b)))
        };
        if !columns.is_empty() && covered(top, above) && covered(bottom, below) {
            // The lower limit may be the only interruption in a sentence.
            let mut end = start + 3;
            if let Some(Block::Paragraph(tail)) = blocks.get(end)
                && tail.layout.is_none() && super::is_cut(&next.text)
                && (next.last.1 - tail.first.1).abs() < 0.1 * next.last.1
                && (next.last.0 - tail.first.0).abs() <= 1.1 * next.last.1
                && (super::super::continues_word(&next.text, &tail.text)
                    || matches!(tail.parts.first(), Some(Part { at, kind: Kind::Ink(c) })
                        if at.start == 0 && c.y.start >= below.end && ((c.y.start - below.end) as f32) < c.em / 2.))
            {
                next.append(tail);
                end += 1;
            }
            blocks.splice(start..end, [Block::Paragraph(next)]);
        }
    }
}

pub(super) fn painted(image: &Image, x: usize, y: usize) -> bool {
    let pos = (y * image.width as usize + x) * 4;
    ink(&image.pixels[pos..pos + 4])
}

fn stack(image: &Image, above: &Range<usize>, below: &Range<usize>, c: &mut Clip, center: usize) -> Option<Range<usize>> {
    let width = image.width as usize;
    let radius = c.em.ceil() as usize;
    let area = center.saturating_sub(radius)..(center + radius).min(width);
    let mut span = center..center + 1;
    for strip in [above, below] {
        let mut xs = area.clone().filter(|&x| strip.clone().any(|y| painted(image, x, y)));
        let left = xs.next()?;
        let right = xs.next_back()? + 1;
        if left.midpoint(right).abs_diff(center) > radius / 2 { return None; }
        span.start = span.start.min(left);
        span.end = span.end.max(right);
    }
    let x = c.x.start.min(span.start.saturating_sub(1))..c.x.end.max((span.end + 1).min(width));
    if x.clone().any(|a| !c.x.contains(&a) && (above.end..below.start).any(|b| painted(image, a, b))) {
        return None;
    }
    c.x = x;
    c.y = above.start.saturating_sub(1)..(below.end + 1).min(image.height as usize);
    Some(span)
}

pub(super) fn needed(text: &Text, options: Options) -> bool {
    options.math != Math::Original
        && !text.content.is_empty()
        && text.pieces.len() < 10000
        && text
            .pieces
            .iter()
            .any(|p| !p.invisible && text.reflow_face(p).math)
}

struct Atom<'a> {
    value: &'a str,
    source: Range<usize>,
    rect: Rect,
    face: ReflowFace,
    base: f64,
    size: f64,
    formula: bool,
}

fn atoms<'a>(text: &'a Text, runs: &[usize]) -> Option<Vec<Atom<'a>>> {
    static WORD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\p{L}[\p{L}\p{M}]*|\p{N}+|\S").unwrap());
    let mut words = vec![];
    for &i in runs {
        let run = &text.layout().runs[i];
        let piece = &text.pieces[run.piece];
        let [across, down, _, _, _, base] = piece.place.as_coeffs();
        if run.angled
            || piece.invisible
            || across <= 0.
            || down.abs() > 0.1 * across
            || !piece.size.is_finite()
            || !(1.0..=256.0).contains(&piece.size)
            || run.text.len() > 8192
        {
            return None;
        }
        for m in WORD.find_iter(&text.content[run.text.clone()]) {
            let source = run.text.start + m.start()..run.text.start + m.end();
            let rect = piece.run_frame(
                text.along(piece, source.start),
                text.along(piece, source.end),
            );
            // A combining overlay can have zero advance. It is safe only
            // inside the crop of an actual, co-located mathematical glyph.
            let overlay = m.as_str() == "\u{338}" && text.reflow_face(piece).math;
            if !rect.is_finite() || rect.width() < 0. || rect.width() == 0. && !overlay || words.len() >= 512 {
                return None;
            }
            words.push(Atom {
                value: m.as_str(),
                source,
                rect,
                face: text.reflow_face(piece),
                base,
                size: piece.size,
                formula: false,
            });
        }
    }
    words.sort_by(|a, b| a.rect.x0.total_cmp(&b.rect.x0));
    for mark in words.iter().filter(|w| w.rect.width() == 0.) {
        if !words.iter().any(|w| w.rect.width() > 0. && w.rect.contains(mark.rect.center())
            && (w.face.math || operator(w.value))) {
            return None;
        }
    }
    Some(words)
}

fn operator(s: &str) -> bool {
    s.chars()
        .any(|c| "=+−×÷±∓·<>^{}".contains(c) || matches!(c,'←'..='⇿'|'∀'..='⋿'|'⟀'..='⟿'|'𝔀'..='𝟿'))
}

fn formula_groups(words: &mut [Atom], hints: &[Rect], em: f64, base: f64) -> bool {
    let mut evidence = false;
    for a in words.iter_mut() {
        let shifted = (a.base - base).abs() > 0.14 * em || (a.size - em).abs() > 0.12 * em;
        let detected = hints.iter().any(|r| r.contains(a.rect.center()));
        let symbol = operator(a.value);
        let word = a.value.chars().all(char::is_alphabetic);
        let single = word && a.value.chars().count() == 1;
        // Let font and baseline evidence fill gaps in the detector, but don't
        // let an oversized formula box eat the prose in the middle of a line.
        a.formula = a.face.math
            || symbol && detected
            || detected
                && (shifted
                    || single
                    || a.value.chars().all(char::is_numeric)
                    || matches!(
                        a.value,
                        "sin"
                            | "cos"
                            | "tan"
                            | "exp"
                            | "log"
                            | "ln"
                            | "lim"
                            | "max"
                            | "min"
                            | "det"
                            | "sup"
                            | "inf"
                            | "("
                            | ")"
                            | "["
                            | "]"
                            | "′"
                            | "*"
                    ));
        evidence |= a.face.math || detected && (symbol || shifted);
    }
    if !evidence {
        return false;
    }
    // In a line with recognized math a detector can miss a second
    // subscript. Require a smaller lowered letter touching a single base.
    for i in 1..words.len() {
        let (a, b) = (&words[i - 1], &words[i]);
        let letter = |w: &Atom| w.value.chars().count() == 1 && w.value.starts_with(char::is_alphabetic);
        if !b.formula && letter(a) && letter(b) && (a.base - base).abs() < em * 0.1
            && (0.5..0.85).contains(&(b.size / em)) && (0.14..0.5).contains(&((b.base - base) / em))
            && (b.rect.x0 - a.rect.x1).abs() < em * 0.1
        {
            words[i - 1].formula = true;
            words[i].formula = true;
        }
    }
    for i in 0..words.len() {
        if words[i].formula {
            continue;
        }
        let a = &words[i];
        let before = i > 0 && words[i - 1].formula && a.rect.x0 - words[i - 1].rect.x1 < 0.55 * em;
        let after = i + 1 < words.len()
            && words[i + 1].formula
            && words[i + 1].rect.x0 - a.rect.x1 < 0.55 * em;
        let shifted = (a.base - base).abs() > 0.14 * em || (a.size - em).abs() > 0.12 * em;
        if shifted && !(before || after) {
            return false;
        }
        if shifted
            || a.value == "+" && !before && !after && i > 0 && i + 1 < words.len()
                && words[i - 1].value.ends_with(char::is_alphabetic)
                && words[i + 1].value.starts_with(char::is_alphabetic)
            || (before || after) && (operator(a.value) || a.value.chars().all(char::is_numeric))
            || before
                && after
                && matches!(a.value, "," | ":" | "." | "/" | "-" | "(" | ")" | "[" | "]")
            || before && matches!(a.value, ")" | "]" | "′")
            || after && matches!(a.value, "(" | "[")
        {
            words[i].formula = true;
        }
    }
    true
}

// A dedicated mathematical face may use an ordinary letter for a special
// glyph. Do not synthesize a linear reading of stacked or unknown notation.
fn alternative(group: &[Atom], base: f64, em: f64) -> String {
    if let [a] = group {
        if let Some(c) = a.face.script {
            return c.to_string();
        }
        if (a.base - base).abs() < 0.1 * em
            && a.value.chars().count() == 1
            && (operator(a.value) || a.face.italic && a.value.chars().all(char::is_alphabetic))
        {
            return a.value.to_string();
        }
    }
    "…".into()
}

fn push_text(p: &mut Prose, text: &Text, a: &Atom, page: usize) {
    let start = p.text.len();
    let raw = a.source.start;
    let caps = &text.small_caps;
    let at = caps.partition_point(|&i| i < raw);
    p.small_caps.extend(
        caps[at..]
            .iter()
            .take_while(|&&i| i < a.source.end)
            .map(|i| start + i - raw),
    );
    p.text.push_str(a.value);
    if let Some([at, _, pos, n]) = p.runs.last_mut()
        && *pos + *n == raw
        && *at + *n == start
    {
        *n += a.value.len();
    } else {
        p.runs.push([start, page, raw, a.value.len()]);
    }
    let kind = if a.face.bold {
        Kind::Bold
    } else if a.face.italic {
        Kind::Italic
    } else {
        return;
    };
    if let Some(prev) = p.parts.last_mut()
        && std::mem::discriminant(&prev.kind) == std::mem::discriminant(&kind)
        && p.text[prev.at.end..start].trim().is_empty()
    {
        prev.at.end = p.text.len()
    } else {
        p.parts.push(Part {
            at: start..p.text.len(),
            kind,
        });
    }
}

// A short expression may be the last line of a sentence. Keep its whole
// printed crop, including the punctuation, but let it travel with the text.
pub(super) fn wrapped(
    before: &Prose,
    text: &Text,
    scale: f64,
    page: usize,
    x: &Range<usize>,
    y: &Range<usize>,
    inline: bool,
) -> Option<Prose> {
    let &[_, source, start, len] = before.runs.last()?;
    if source != page || before.layout == Some(Layout::Heading) {
        return None;
    }
    let layout = text.layout();
    let previous = layout.lines.iter().find(|l| {
        l.runs.iter().any(|&i| layout.runs[i].text.contains(&(start + len - 1)))
    })?;
    // A formula at the end of a line has a placeholder in the paragraph.
    // Check the last printed token before deciding the sentence ended.
    if !super::is_cut(&before.text) && !(inline && before.text.ends_with(':')) {
        let last = &layout.runs[*previous.runs.last()?];
        let end = last.frame.center();
        if !before.parts.last().is_some_and(|part| {
            part.at.end == before.text.len() && matches!(&part.kind, Kind::Ink(c)
                if c.page == page && c.x.contains(&((end.x * scale) as usize))
                    && c.y.contains(&((end.y * scale) as usize)))
        }) || !text.content[last.text.clone()].trim_end().ends_with(['=', '≤', '≥', '<', '>']) {
            return None;
        }
    }
    let mut rows = layout.lines.iter().filter(|l| {
        let center = l.frame.center();
        x.contains(&((center.x * scale) as usize)) && y.contains(&((center.y * scale) as usize))
    });
    let row = rows.next()?;
    let em = before.last.1;
    let hanging = (inline || before.layout == Some(Layout::Item))
        && hanging_line(previous.frame, row.frame, em);
    if rows.next().is_some()
        || !continues_line(previous.frame, row.frame, em, hanging, inline)
        || (row.frame.x0 * scale - x.start as f64).abs() > em * scale / 3.
        || (row.frame.x1 * scale - x.end as f64).abs() > em * scale / 3.
    {
        return None;
    }
    let mut words = atoms(text, &row.runs)?;
    let stop = words.pop()?;
    if !matches!(stop.value, "." | "," | ";")
        || (stop.size - em).abs() > 0.2 * em
        || !inline && !words.first()?.face.math
        || !formula_groups(&mut words, if inline { std::slice::from_ref(&row.frame) } else { &[] }, stop.size, stop.base)
        || words.iter().enumerate().any(|(i, w)| {
            // Some fonts overlay a bar and an equals sign to print a
            // single relation. Keep separate equations on their own line.
            let overlay = w.value == "=" && i > 0
                && words[i - 1].face.math && words[i - 1].value == "|" && words[i - 1].rect.x1 > w.rect.x0;
            !w.formula || !inline && !overlay && matches!(w.value, "=" | "≤" | "≥" | "<" | ">")
        })
    {
        return None;
    }
    let mut value = alternative(&words, stop.base, stop.size);
    let at = value.len();
    value.push_str(stop.value);
    let clip = Clip {
        page,
        x: x.clone(),
        y: y.clone(),
        em: (stop.size * scale) as f32,
        baseline: (stop.base * scale) as f32,
    };
    let edge = (row.frame.x0, stop.size);
    Some(Prose {
        parts: vec![Part { at: 0..value.len(), kind: Kind::Ink(clip) }],
        runs: vec![[at, page, stop.source.start, stop.value.len()]],
        text: value,
        first: edge,
        last: edge,
        ..Default::default()
    })
}

// A wrap fills the previous line and returns to the left edge of the
// same paragraph. An inline box on its own cannot prove a continuation.
fn in_paragraph(prev: Rect, row: Rect, em: f64, scale: f64, detected: &[[f32; 10]]) -> bool {
    let (mut together, mut formula) = (false, false);
    for r in detected {
        let at = |i: usize| f64::from(r[i]) / scale;
        let rect = Rect::from_points((at(2), at(3)), (at(6), at(7)));
        if !rect.contains(row.center()) { continue; }
        match r[0] as u32 {
            3 | 5 | 14 | 21 if r[1] >= 0.47 => return false,
            15 if r[1] >= 0.5 && rect.intersect(row).width() >= row.width() * 0.75 => formula = true,
            22 if r[1] >= 0.8 && rect.contains(prev.center())
                && (prev.x1 - rect.x1).abs() < em && (row.x0 - rect.x0).abs() < 0.5 * em => together = true,
            _ => {}
        }
    }
    together && formula
}

fn hanging_line(prev: Rect, row: Rect, em: f64) -> bool {
    prev.width() >= 16. * em && (0.6 * em..1.4 * em).contains(&(prev.x0 - row.x0))
}

fn continues_line(prev: Rect, row: Rect, em: f64, hanging: bool, inline: bool) -> bool {
    prev.width() >= 8. * em
        && row.width() <= if inline { (22. * em).min(prev.width() * 0.75) } else if hanging { 6. * em } else { 4. * em }
        && (hanging || (row.x0 - prev.x0).abs() < 0.4 * em)
        && (0.85 * em..1.6 * em).contains(&(row.y0 - prev.y0))
        && (0.8 * em..1.35 * em).contains(&row.height())
}

fn prose_metrics(words: &[Atom]) -> Option<(f64, f64)> {
    let prose = words.iter().filter(|w| !w.face.math && w.value.chars().all(char::is_alphabetic)
        && w.value.chars().nth(1).is_some());
    let longest = prose.clone().max_by_key(|w| w.value.chars().count())?;
    // A subscript can spell out an entire word. Prefer a larger baseline
    // only when a majority of ordinary words agree on both size and height.
    let larger = prose.clone().find(|w| longest.size < 0.85 * w.size
        && (longest.base - w.base).abs() > 0.14 * w.size);
    if let Some(w) = larger {
        let count = prose.clone().count();
        let aligned = prose.filter(|a| (a.base - w.base).abs() < 0.1 * w.size
            && (a.size - w.size).abs() < 0.1 * w.size).count();
        if aligned >= 3 && aligned * 2 > count {
            return Some((w.size, w.base));
        }
    }
    Some((longest.size, longest.base))
}

fn compose(
    text: &Text,
    runs: &[usize],
    hints: &[Rect],
    scale: f64,
    page: usize,
    math: Math,
    references: &[Range<usize>],
) -> Option<Prose> {
    let mut words = atoms(text, runs)?;
    let tail =
        matches!(&words[..],[a,b] if a.face.script.is_some() && matches!(b.value,";"|"."|","));
    let (em, base) = if tail {
        (words[0].size, words[0].base)
    } else {
        prose_metrics(&words)?
    };
    if em * scale < 1. || !base.is_finite() {
        return None;
    }
    let edge = (words[0].rect.x0, em);
    let mut p = Prose {
        first: edge,
        last: edge,
        ..Default::default()
    };
    if !formula_groups(&mut words, hints, em, base) {
        return None;
    }
    // A superscript after sentence punctuation belongs to the prose,
    // even when the detector includes it in a formula at the right edge.
    for i in 1..words.len() {
        if words[i - 1].value == "." && references.contains(&words[i].source)
            && words[i].value.bytes().all(|b| b.is_ascii_digit())
            && words[i - 1].base - words[i].base > 0.12 * em
        {
            words[i - 1].formula = false;
            words[i].formula = true;
        }
    }
    let mut i = 0;
    while i < words.len() {
        let a = &words[i];
        let mut end = i + 1;
        if a.formula {
            while end < words.len()
                && words[end].formula
                && words[end].rect.x0 - words[end - 1].rect.x1 < 0.85 * em
            {
                end += 1;
            }
        }
        // A calligraphic glyph may touch a following hyphen. Include the
        // hyphen in the crop and its text span so it paints exactly once.
        let hyphen = a.formula && a.face.script.is_some() && end == i + 1
            && words.get(end).is_some_and(|w| w.value == "-" && w.rect.x0 - a.rect.x1 < 0.3 * em)
            && words.get(end + 1).is_some_and(|w| !w.formula && w.value.starts_with(char::is_alphabetic)
                && w.source.start == words[end].source.end);
        if hyphen { end += 1; }
        let group = &words[i..end];
        let before = i.checked_sub(1).map(|j| &words[j]);
        let after = words.get(end);
        if let Some(prev) = before {
            let gap = (a.rect.x0 - prev.rect.x1) / em;
            if !(-0.24..1.15).contains(&gap) {
                return None;
            }
            let space = text
                .content
                .get(prev.source.end..a.source.start)
                .is_some_and(|s| s.chars().any(char::is_whitespace));
            if (gap > 0.14 || space)
                && !matches!(
                    a.value,
                    "," | "." | ";" | ":" | "!" | "?" | ")" | "]" | "”" | "’"
                )
                && !matches!(prev.value, "(" | "[" | "“" | "‘")
                && !(prev.formula && a.value == "-")
            {
                p.text.push(' ');
            }
        }
        if group.len() == 1 && a.formula && (1..=3).contains(&a.value.len())
            && a.value.bytes().all(|c| c.is_ascii_digit())
            && references.iter().any(|r| r == &a.source)
            && super::marks_after(&p.text)
        {
            p.lifted.push([p.text.len(), page, a.source.start, a.value.len()]);
            p.text.extend(a.value.bytes().map(super::superscript));
        } else if !a.formula {
            push_text(&mut p, text, a, page);
        } else {
            let rect = group.iter().map(|w| w.rect).reduce(|a, b| a.union(b))?;
            let left = before.map_or(rect.x0 - em * 0.12, |w| w.rect.x1.midpoint(rect.x0));
            let right = after.map_or(rect.x1 + em * 0.12, |w| w.rect.x0.midpoint(rect.x1));
            let px = |x: f64| (x * scale).round() as usize;
            let clip = Clip {
                page,
                x: px(left)..px(right),
                y: px(rect.y0)..px(rect.y1),
                em: (em * scale) as f32,
                baseline: (base * scale) as f32,
            };
            let alt = if hyphen {
                format!("{}-", alternative(&group[..1], base, em))
            } else {
                alternative(group, base, em)
            };
            if group.len() == 1
                && alt == a.value
                && a.value.chars().all(|c| c.is_ascii_alphabetic())
                && (math == Math::Text || a.face.italic && !a.face.bold)
            {
                push_text(&mut p, text, a, page);
            } else {
                let start = p.text.len();
                if group.len() == 1 && alt == a.value {
                    p.runs.push([start, page, a.source.start, alt.len()]);
                }
                p.text.push_str(&alt);
                if hyphen {
                    p.runs.push([p.text.len() - 1, page, group[1].source.start, 1]);
                }
                p.parts.push(Part {
                    at: start..p.text.len(),
                    kind: Kind::Ink(clip),
                });
            }
        }
        i = end;
    }
    let mut prose = p.text.clone();
    for part in p.parts.iter().rev().filter(|p| p.is_ink()) {
        prose.replace_range(part.at.clone(), "…");
    }
    ((tail || plain(&prose, math)) && !p.runs.is_empty()).then_some(p)
}

// Retain printed quantifiers even if the reader's text font lacks those
// glyphs. The original Unicode and byte ranges stay in the paragraph.
pub(super) fn quantifiers(
    p: &mut Prose, text: &Text, runs: &[usize], scale: f64, page: usize, covered: &mut Vec<Rect>,
) -> Option<()> {
    let words = atoms(text, runs)?;
    let symbol = |w: &Atom| matches!(w.value, "∀" | "∃");
    let mut parts = Vec::new();
    // Keep the bound variable with its quantifier. A gap may separate
    // two bindings or a binding and a predicate, as in ∀x ∃y R(x,y).
    let binds = |a: &Atom, b: &Atom| {
        let letter = |w: &Atom| w.value.chars().count() == 1 && w.value.starts_with(char::is_alphabetic);
        a.source.end == b.source.start
            || letter(a) && text.content[..a.source.start].ends_with(['∀', '∃'])
                && (symbol(b) || letter(b) && text.content[b.source.end..].starts_with('('))
    };
    for group in words.chunk_by(binds) {
        if group.iter().any(symbol) {
            parts.push(expression(p, &text.content, group, scale, page)?);
        }
    }
    if parts.is_empty() { return None }
    p.parts = parts;
    covered.extend(words.iter().filter(|w| symbol(w)).map(|w| w.rect));
    Some(())
}

fn expression(p: &Prose, original: &str, group: &[Atom], scale: f64, page: usize) -> Option<Part> {
    let first = group.first()?;
    let source = first.source.start..group.last()?.source.end;
    let &[offset, _, raw, _] = p.runs.iter().find(|r| (r[2]..r[2] + r[3]).contains(&source.start))?;
    let start = offset + (source.start - raw);
    let at = start..start + source.len();
    if p.text.get(at.clone())? != original.get(source)? { return None }
    let rect = group.iter().map(|w| w.rect).reduce(|a, b| a.union(b))?;
    let px = |v: f64| (v * scale).round() as usize;
    let clip = Clip {
        page,
        x: px(rect.x0)..px(rect.x1),
        y: px(rect.y0)..px(rect.y1),
        em: (first.size * scale) as f32,
        baseline: (first.base * scale) as f32,
    };
    Some(Part { at, kind: Kind::Ink(clip) })
}

pub(super) fn style(text: &Text, p: &mut Prose) {
    let existing = p.parts.len();
    for &[at, _, raw, len] in &p.runs {
        let i = text.pieces.partition_point(|piece| piece.text.end <= raw);
        let Some(piece) = text.pieces.get(i) else {
            continue;
        };
        let face = text.reflow_face(piece);
        let kind = if face.bold {
            Kind::Bold
        } else if face.italic {
            Kind::Italic
        } else {
            continue;
        };
        if p.parts[..existing].iter().any(|part| part.at.start < at + len && part.at.end > at) { continue }
        p.parts.push(Part {
            at: at..at + len,
            kind,
        });
    }
    if existing > 0 { p.parts.sort_by_key(|part| part.at.start); }
}

fn run_in(p: &Prose) -> bool {
    p.parts.first().is_some_and(|part| {
        part.at.start == 0 && matches!(part.kind, Kind::Bold) && part.at.end * 2 < p.text.len()
    })
}

fn lists(lines: &mut [Line]) {
    static MARKER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\(?([ivxlcdm]{1,6}|[a-z]|[0-9]{1,3})[.)]\s").unwrap());
    let items: Vec<_> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let p = l.prose.as_ref()?;
            if l.role != Role::Body || p.layout.is_some() {
                return None;
            }
            let m = MARKER.captures(&p.text)?;
            Some((i, l.x.start, l.y.start, l.y.len(), m[1].to_owned()))
        })
        .collect();
    for pair in items.windows(2) {
        let [(a, x, y, h, s), (b, u, v, _, t)] = pair else {
            continue;
        };
        if s != t && x.abs_diff(*u) <= h / 3 && y.abs_diff(*v) < h * 7 {
            for &i in [a, b] {
                lines[i].prose.as_mut().unwrap().layout = Some(Layout::Item);
            }
        }
    }
}

// A PDF can report the font's nominal height even when the visible
// ascenders and descenders extend beyond it. Only use the measured
// bounds of an isolated line, with blank rows on both sides.
fn printed_bounds(l: &Line, image: &Image) -> Option<Range<usize>> {
    let h = l.y.len();
    let w = image.width as usize;
    if h < 8 || l.x.len() < 6 * h || l.x.end > w || l.y.end + h / 4 >= image.height as usize {
        return None;
    }
    let blank = |y: &usize| {
        let row = *y * w;
        !image.pixels[4 * (row + l.x.start)..4 * (row + l.x.end)].chunks_exact(4).any(ink)
    };
    let top = (l.y.start.saturating_sub(h / 3)..=l.y.start).rev().find(blank)? + 1;
    let bottom = (l.y.end..=l.y.end + h / 4).find(blank)?;
    let height = bottom.saturating_sub(top);
    (height > h * 6 / 5 && height <= h * 7 / 5).then_some(top..bottom)
}

fn ordinary(l: &Line) -> bool {
    l.role == Role::Body && l.prose.as_ref().is_some_and(|p| {
        p.layout.is_none() && p.lifted.is_empty() && !p.parts.iter().any(Part::is_ink)
            // Slashes can be division or damaged text in an italic face.
            && !operator(&p.text) && !p.text.contains('/') && plain(&p.text, Math::Original)
            && p.text.split_whitespace().filter(|w| w.contains(char::is_alphabetic)).nth(1).is_some()
    })
}

// Some typesetters leave a full space after a run-in question or
// heading. Require a following line that crosses the gap and agrees
// with both margins. An empty gutter alone is also common in tables.
fn split_sentence(a: &Line, b: &Line, next: &Line, image: &Image) -> bool {
    let h = a.y.len();
    let gap = b.x.start.saturating_sub(a.x.end);
    if h < 4 || gap < h / 2 || gap > h * 3 / 2
        || a.y.start.abs_diff(b.y.start) > h / 6 || b.y.len().abs_diff(h) > h / 6
        || next.y.len().abs_diff(h) > h / 6 || next.y.start < a.y.end.saturating_sub(h / 6)
        || next.y.start > a.y.end + h
        || next.x.start.abs_diff(a.x.start) > h || next.x.end.abs_diff(b.x.end) > h
        || next.x.start + h > a.x.end || next.x.end < b.x.start + h
    {
        return false;
    }
    if ![a, b, next].into_iter().all(ordinary)
        || !a.prose.as_ref().is_some_and(|p| p.text.ends_with(['.', '?', '!']))
        || !b.prose.as_ref().is_some_and(|p| p.text.starts_with(char::is_uppercase))
    {
        return false;
    }
    let w = image.width as usize;
    let x = a.x.end + gap / 4..b.x.start - gap / 4;
    let y = a.y.start.min(b.y.start)..a.y.end.max(b.y.end);
    x.end <= w && y.end <= image.height as usize && y.into_iter().all(|row| {
        let offset = row * w;
        !image.pixels[4 * (offset + x.start)..4 * (offset + x.end)].chunks_exact(4).any(ink)
    })
}

// Justification can leave a word space wide enough to split a line
// beside inline math. Require a single detected paragraph spanning both
// fragments, including its margins, and no competing column or display.
fn split_math(a: &Line, b: &Line, image: &Image, scale: f64, paragraphs: &[Rect], protected: &[Rect]) -> bool {
    let h = a.y.len();
    let gap = b.x.start.saturating_sub(a.x.end);
    let (Some(left), Some(right)) = (&a.prose, &b.prose) else { return false };
    if h < 5 || gap < h / 3 || gap > h * 4 / 3
        || a.y.start.abs_diff(b.y.start) > h / 3 || a.y.end.abs_diff(b.y.end) > h / 6
        || [a, b].iter().any(|l| l.role != Role::Body || l.x.len() < 2 * h)
        || [left, right].iter().any(|p| p.layout.is_some() || !p.lifted.is_empty())
        || !left.parts.iter().chain(&right.parts).any(Part::is_ink)
        || !left.text.chars().chain(right.text.chars()).any(char::is_alphabetic)
    {
        return false;
    }
    let em = h as f64 / scale;
    let row = Rect::new(a.x.start as f64 / scale, a.y.start as f64 / scale,
        b.x.end as f64 / scale, a.y.end as f64 / scale);
    let mut covering = paragraphs.iter().filter(|p| p.y0 <= row.center().y && p.y1 >= row.center().y
        && p.x0 < row.x1 && p.x1 > row.x0);
    covering.next().is_some_and(|p| (p.x0 - row.x0).abs() <= 1.5 * em && (p.x1 - row.x1).abs() <= 0.5 * em)
        && covering.next().is_none()
        && !protected.iter().any(|r| r.intersect(row).area() > 0.)
        && covered_gap(a, b, left, right, image)
}

// A relation can extend beyond the font's advance width. Only accept ink
// in the word space if the fitted inline crop will reproduce every pixel.
fn covered_gap(a: &Line, b: &Line, left: &Prose, right: &Prose, image: &Image) -> bool {
    let band = a.y.start.min(b.y.start)..a.y.end.max(b.y.end);
    if band.end > image.height as usize || b.x.start > image.width as usize { return false; }
    let (Some(l), Some(r)) = (fit(left, image, &band), fit(right, image, &band)) else { return false };
    let mut blank = 0;
    for x in a.x.end..b.x.start {
        let mut occupied = false;
        for y in band.clone().filter(|&y| painted(image, x, y)) {
            if !l.parts.iter().chain(&r.parts).any(|p| matches!(&p.kind, Kind::Ink(c)
                if c.x.contains(&x) && c.y.contains(&y))) { return false; }
            occupied = true;
        }
        if !occupied { blank += 1; }
    }
    blank >= (b.x.start - a.x.end) / 3
}

fn list_number(s: &str, punctuated: bool) -> Option<(bool, u16)> {
    match s.as_bytes() {
        [c] if punctuated && c.is_ascii_alphabetic() => Some((true, u16::from(*c))),
        digits if digits.len() <= 3 && digits.iter().all(u8::is_ascii_digit) => Some((false, s.parse().ok()?)),
        _ => None,
    }
}

fn touches_formula(row: &Range<usize>, formula: &Range<usize>) -> bool {
    let gap = row.start.max(formula.start).saturating_sub(row.end.min(formula.end));
    gap <= row.len().min(formula.len()) / 3
}

fn underbrace_label(brace: Rect, row: Rect) -> bool {
    let em = brace.height();
    row.height() < 0.85 * em && row.width() < 8. * em
        && (row.x0..row.x1).contains(&brace.center().x)
        && (row.y0 - brace.y1).abs() < 0.5 * em
        && row.center().y > brace.y1
}

pub(super) fn refine(
    text: &Text,
    image: &Image,
    lines: &mut Vec<Line>,
    rows: &[[f32; 10]],
    scale: f32,
    page: usize,
    options: Options,
) -> bool {
    if options.math == Math::Original || lines.is_empty() {
        return false;
    }
    let scale = f64::from(scale);
    let layout = text.layout();
    let n = layout.lines.len();
    let braces: Vec<_> = layout.runs.iter().filter(|r| {
        text.content[r.text.clone()].contains(['︷', '︸', '⏟'])
            && text.reflow_face(&text.pieces[r.piece]).math
    }).map(|r| r.frame).collect();
    let mut hints = vec![];
    let mut headings = vec![];
    let mut paragraphs = vec![];
    let mut protected = vec![];
    for row in rows {
        let kind = row[0] as u32;
        let to = |i: usize| f64::from(row[i]) / scale;
        let r = Rect::from_points((to(2), to(3)), (to(6), to(7)))
            .union(Rect::from_points((to(4), to(5)), (to(8), to(9))));
        if !r.is_finite() || r.width() <= 0. || r.height() <= 0. {
            continue;
        }
        match kind {
            15 if row[1] >= 0.28 => hints.push(r),
            22 if row[1] >= 0.8 => paragraphs.push(r),
            6 | 17 if row[1] >= 0.47 => headings.push(r),
            3 | 5 | 14 | 21 if row[1] >= 0.28 => protected.push((r, kind == 5 && row[1] < 0.6)),
            _ => {}
        }
    }
    // A weak display box can include a separately detected text line
    // immediately above a derivation. Keep protecting the derivation.
    let protected: Vec<_> = protected.into_iter().filter_map(|(r, weak)| {
        if weak && let Some(p) = paragraphs.iter().find(|p| {
            (p.y0 - r.y0).abs() < p.height() * 0.3 && p.height() * 2. < r.height()
                && p.x1 < r.center().x && hints.iter().any(|h| p.contains(h.center()))
        }) {
            return Some(Rect::new(r.x0, p.y1, r.x1, r.y1));
        }
        Some(r)
    }).collect();
    // Mixed sizes are only provisional. Keep them out of the first
    // layout and let formula analysis take precedence over their text.
    let mut changed = false;
    let mut mixed = Vec::new();
    for (i, l) in lines.iter_mut().enumerate() {
        if l.role == Role::Mixed {
            l.role = Role::Body;
            if let Some(p) = l.prose.take() {
                mixed.push((i, p));
            }
        }
    }
    // A raised reference on a line with mathematics is still a reference.
    let has_notes = lines.iter().any(|l| l.role.note());
    let references = if has_notes {
        let sheet = super::Sheet::of(page, image.height as f32 / scale as f32, text);
        super::furniture::parts(page, &[sheet]).marks
    } else {
        Vec::new()
    };
    let mut remove = vec![false; lines.len()];
    let mut clips = vec![];
    for (i, line) in layout.lines.iter().enumerate() {
        if remove[i] || lines[i].role != Role::Body {
            continue;
        }
        let mut rect = line.frame;
        // The small label below an underbrace is part of the printed
        // expression even if its words would otherwise be readable.
        if braces.iter().any(|brace| underbrace_label(*brace, rect)) {
            changed |= lines[i].prose.take().is_some();
            continue;
        }
        if protected.iter().any(|z| z.contains(rect.center())) {
            continue;
        }
        let heading = headings
            .iter()
            .any(|z| z.contains(rect.center()) && z.width() >= rect.width() * 0.75);
        if let Some(p) = &mut lines[i].prose {
            style(text, p);
            if heading && !run_in(p) {
                p.layout = Some(Layout::Heading);
            }
            changed |= !p.parts.is_empty() || heading;
            // Keep a reliable, same-baseline transcription, including named
            // groups such as SO(3) and a series of ordinary italic variables.
            if !p.lifted.is_empty() || p.parts.iter().any(Part::is_ink)
                || !operator(&p.text)
                    && !line.runs.iter().any(|&r| {
                        let piece = &text.pieces[layout.runs[r].piece];
                        let face = text.reflow_face(piece);
                        face.script.is_some()
                            || face.math
                                && !face.italic
                                && text.content[layout.runs[r].text.clone()]
                                    .chars()
                                    .any(char::is_alphabetic)
                    })
            {
                continue;
            }
        }
        let nearby: Vec<_> = hints
            .iter()
            .copied()
            .filter(|r| (r.center().y - rect.center().y).abs() < rect.height() * 0.55)
            .collect();
        if nearby.is_empty()
            && !line
                .runs
                .iter()
                .any(|&r| text.reflow_face(&text.pieces[layout.runs[r].piece]).math)
        {
            continue;
        }
        // A superscript can disconnect runs even on one baseline. Require a
        // formula against the shared edge; never bridge a column gutter.
        let mut runs = line.runs.clone();
        let mut joined = None;
        if !nearby.is_empty() {
            for (j, other) in layout.lines.iter().enumerate().skip(i + 1) {
                let b = other.frame;
                let em = rect.height().min(b.height());
                let gap = b.x0.max(rect.x0) - b.x1.min(rect.x1);
                if remove[j]
                    || lines[j].role != Role::Body
                    || !(0.0..1.15 * em).contains(&gap)
                    || (b.center().y - rect.center().y).abs() > 0.2 * em
                    || b.height().max(rect.height()) > 1.4 * em
                    || lines[j]
                        .prose
                        .as_ref()
                        .is_some_and(|p| !p.lifted.is_empty())
                    || protected.iter().any(|z| z.contains(b.center()))
                    || !nearby.iter().any(|r| {
                        r.x1 >= b.x1.min(rect.x1) - 0.25 * em
                            && r.x0 <= b.x0.max(rect.x0) + 0.25 * em
                    })
                {
                    continue;
                }
                runs.extend(&other.runs);
                rect = rect.union(b);
                joined = Some(j);
                break;
            }
        }
        let composed = compose(text, &runs, &nearby, scale, page, options.math, &references);
        // Resolve a formula-only last line before adjacent image strips
        // can swallow it and the following list item into a single crop.
        let Some(mut p) = composed.or_else(|| {
            let prev = i.checked_sub(1)?;
            if joined.is_some() || remove[prev] || lines[i].prose.is_some()
                || !in_paragraph(layout.lines[prev].frame, rect, lines[prev].prose.as_ref()?.last.1, scale, rows)
            {
                return None;
            }
            wrapped(lines[prev].prose.as_ref()?, text, scale, page, &lines[i].x, &lines[i].y, true)
        }) else { continue };
        if text.content[layout.runs[runs[0]].text.clone()].trim_start().starts_with('•') {
            p.layout = Some(Layout::Item);
        } else if heading && !run_in(&p) {
            p.layout = Some(Layout::Heading);
        }
        if let Some(j) = joined {
            remove[j] = true;
            let px = |v: f64| (v * scale).round() as usize;
            lines[i].x = px(rect.x0)..px(rect.x1);
            lines[i].y = px(rect.y0)..px(rect.y1);
        }
        for part in &p.parts {
            if let Kind::Ink(c) = &part.kind {
                // A detached overbar can be separated from its base by
                // blank scanlines, just like the dots on i and j.
                lines[i].dots.push(c.x.clone());
                clips.push((c.x.clone(), lines[i].y.clone()));
            }
        }
        lines[i].prose = Some(p);
        changed = true;
    }
    let safe_text = |range: Range<usize>, allow_hidden: bool| !layout.lines[range].iter().any(|l| {
        protected.iter().chain(&hints).any(|z| z.intersect(l.frame).area() > 0.)
            || l.runs.iter().any(|&r| {
                let piece = &text.pieces[layout.runs[r].piece];
                let face = text.reflow_face(piece);
                (!allow_hidden && piece.invisible) || face.math || face.script.is_some()
            })
    });
    let safe = |range| safe_text(range, false);
    for (i, mut prose) in mixed {
        let l = &mut lines[i];
        // A new text row must not enable divide() to split a formula
        // sharing its band, including an expression in another column.
        if remove[i] || l.prose.is_some() || !safe(i..i + 1)
            || clips.iter().any(|(_, y)| touches_formula(&l.y, y))
        {
            continue;
        }
        style(text, &mut prose);
        l.prose = Some(prose);
        changed = true;
    }
    // Wide justification can put each word on its own PDF line.
    // Only combine a whole row of plain text inside one detected paragraph.
    for i in 0..n.saturating_sub(1) {
        let a = &lines[i];
        let h = a.y.len();
        if remove[i] || h < 5 || a.role != Role::Body || a.prose.is_none() { continue; }
        let mut end = i + 1;
        while end < n && !remove[end] && lines[end].role == Role::Body
            && lines[end].prose.is_some() && lines[end].y.start.abs_diff(a.y.start) <= h/6
            && lines[end].y.len().abs_diff(h) <= h/6
            && (h/2..=2*h).contains(&lines[end].x.start.saturating_sub(lines[end-1].x.end))
        { end += 1; }
        if end == i+1 || !safe(i..end) { continue; }
        let last = &lines[end-1];
        let r = layout.lines[i].frame.union(layout.lines[end-1].frame);
        if !paragraphs.iter().any(|p| p.contains(r.center()) && p.height() >= 2.*r.height()
            && r.x0 >= p.x0 - r.height()/3. && r.x1 <= p.x1 + r.height()/3.
            && r.width() >= 0.8*p.width()) { continue; }
        if lines[i..end].iter().any(|l| {
            let p = l.prose.as_ref().unwrap();
            p.layout.is_some() || !p.lifted.is_empty() || p.parts.iter().any(Part::is_ink)
                || operator(&p.text) || !p.text.contains(char::is_alphabetic)
        }) { continue; }
        let y = a.y.start..a.y.end;
        if last.x.end > image.width as usize || y.end > image.height as usize
            || lines[i..end].windows(2).any(|pair| {
                let x = pair[0].x.end+h/8..pair[1].x.start-h/8;
                y.clone().any(|j| x.clone().any(|k| painted(image,k,j)))
            }) { continue; }
        let mut joined = a.prose.clone().unwrap();
        for b in &lines[i+1..end] { joined.append(b.prose.as_ref().unwrap()); }
        if !plain(&joined.text, Math::Original) || joined.text.split_whitespace().count() < 4 { continue; }
        lines[i].x.end = last.x.end;
        lines[i].prose = Some(joined);
        for j in i+1..end {
            let dots = std::mem::take(&mut lines[j].dots);
            lines[i].dots.extend(dots);
            remove[j] = true;
        }
        changed = true;
    }
    // Keep the layout indices intact until formula analysis is finished.
    for i in 0..n.saturating_sub(1) {
        if remove[i] || remove[i + 1] {
            continue;
        }
        let (a, b) = if lines[i].x.start < lines[i + 1].x.start { (i, i + 1) } else { (i + 1, i) };
        let sentence = i + 2 < n && !remove[i + 2]
            && split_sentence(&lines[a], &lines[b], &lines[i + 2], image)
            && safe(i..i + 3);
        if !sentence && !split_math(&lines[a], &lines[b], image, scale, &paragraphs, &protected) {
            continue;
        }
        let right = lines[b].prose.take().unwrap();
        lines[a].prose.as_mut().unwrap().append(&right);
        lines[a].x.end = lines[b].x.end;
        if !sentence {
            lines[a].y = lines[a].y.start.min(lines[b].y.start)..lines[a].y.end.max(lines[b].y.end);
        }
        let dots = std::mem::take(&mut lines[b].dots);
        lines[a].dots.extend(dots);
        remove[b] = true;
        changed = true;
    }
    // Confirm a sequence of labels at the same indent. A bare number
    // also needs a hanging continuation. Never join a lone column value.
    let mut items = Vec::new();
    for i in 0..n.saturating_sub(1) {
        let (label, body) = (&lines[i], &lines[i + 1]);
        let h = body.y.len();
        if label.role != Role::Body || label.prose.is_some() || h < 4
            || label.x.end > body.x.start || body.x.start - label.x.end > h * 3 / 2
            || label.y.start.abs_diff(body.y.start) > h / 6 || label.y.len().abs_diff(h) > h / 6
            || !ordinary(body) || remove[i..i + 2].contains(&true)
        {
            continue;
        }
        let Some(words) = atoms(text, &layout.lines[i].runs) else { continue };
        // A bullet is often a standalone glyph in a symbol font. Only
        // accept it beside ordinary text with another aligned bullet.
        if matches!(words.as_slice(), [a] if a.value == "•") {
            // Body prose already passed the normal transcription checks.
            // A hidden text layer can supply its words when the detector
            // also sees the paragraph. The bullet itself must be visible.
            let confirmed = paragraphs.iter().any(|p| p.contains(layout.lines[i + 1].frame.center()));
            if safe_text(i + 1..i + 2, confirmed) {
                items.push((i, None, false, words));
            }
            continue;
        }
        if !safe(i..i + 2) { continue; }
        let (one, punctuated) = match words.as_slice() {
            [one, dot] if dot.value == "." => (one, true),
            [one] if i + 2 < n && !remove[i + 2] && ordinary(&lines[i + 2]) && safe(i + 2..i + 3) => {
                let next = &lines[i + 2];
                if body.x.start - label.x.end > h * 5 / 4 || next.x.start.abs_diff(body.x.start) > h / 3 || next.y.start < body.y.end
                    || next.y.start > body.y.end + h || next.y.len().abs_diff(h) > h / 6
                {
                    continue;
                }
                (one, false)
            }
            _ => continue,
        };
        if let Some(number) = list_number(one.value, punctuated) {
            items.push((i, Some(number), punctuated, words));
        }
    }
    for (i, label, punctuated, words) in &items {
        let i = *i;
        let h = lines[i].y.len();
        if !items.iter().any(|(j, other, dotted, _)| {
            let sequence = match (label, other) {
                (None, None) => i != *j,
                (Some((kind, a)), Some((style, b))) =>
                    kind == style && a.abs_diff(*b) == 1 && (*j > i) == (b > a),
                _ => false,
            };
            sequence && dotted == punctuated
                && lines[i].x.start.abs_diff(lines[*j].x.start) < h / 3
                && lines[i + 1].x.start.abs_diff(lines[*j + 1].x.start) < h / 3
                && lines[i].y.start.abs_diff(lines[*j].y.start) < 8 * h
        }) {
            continue;
        }
        let body = lines[i + 1].prose.take().unwrap();
        let mut item = Prose { first: body.first, layout: Some(Layout::Item), ..Default::default() };
        for word in words { push_text(&mut item, text, word, page); }
        if label.is_none() {
            // Keep the original symbol, including any protected font mark,
            // and end the clip in the gap before the first word.
            let x = lines[i].x.start..lines[i].x.end.midpoint(lines[i + 1].x.start);
            let y = lines[i].y.clone();
            clips.push((x.clone(), y.clone()));
            item.parts = vec![Part { at: 0..item.text.len(), kind: Kind::Ink(Clip {
                page, x, y, em: (words[0].size * scale) as f32, baseline: (words[0].base * scale) as f32,
            }) }];
        }
        item.append(&body);
        lines[i].prose = Some(item);
        lines[i].x.end = lines[i + 1].x.end;
        lines[i].dots = std::mem::take(&mut lines[i + 1].dots);
        remove[i + 1] = true;
        changed = true;
    }
    // Compare the original boxes throughout. Updating the previous row
    // early could make the last line of a paragraph look like a new size.
    let mut bounds = Vec::new();
    for i in 0..n {
        let l = &lines[i];
        if remove[i] || l.role != Role::Body || l.prose.is_none() {
            continue;
        }
        let heading = l.prose.as_ref().is_some_and(|p| p.layout == Some(Layout::Heading)
            && !p.parts.iter().any(Part::is_ink) && plain(&p.text, Math::Original));
        let aligned = |other: &Line| {
            let h = l.y.len();
            other.x.start.abs_diff(l.x.start) <= h && other.y.len().abs_diff(h) <= h / 6
                && (h..=2 * h).contains(&other.y.start.abs_diff(l.y.start)) && ordinary(other)
        };
        if (heading || ordinary(l) && (i > 0 && aligned(&lines[i - 1])
                || i + 1 < n && aligned(&lines[i + 1])))
            && let Some(y) = printed_bounds(l, image)
            && safe(i..i + 1)
        {
            bounds.push((i, y));
        }
    }
    for (i, y) in bounds {
        lines[i].y = y;
        changed = true;
    }
    // Unknown glyphs elsewhere on the same line must still block replacement.
    for (i, mark) in lines.iter().enumerate().skip(n) {
        remove[i] = clips
            .iter()
            .any(|(x, y)| x.contains(&mark.x.start) && y.contains(&mark.y.start));
    }
    let mut keep = remove.into_iter();
    lines.retain(|_| !keep.next().unwrap());
    lists(lines);
    // Distinguish a paragraph indent and a sequence of aligned axioms
    // from a soft wrap. Require a separate detected block at the new line.
    for i in 1..lines.len() {
        let (prev, cur) = (&lines[i - 1], &lines[i]);
        let h = cur.y.len();
        let (Some(a), Some(b)) = (&prev.prose, &cur.prose) else { continue };
        if cur.role != Role::Body || prev.role != Role::Body || h < 5 || b.layout.is_some()
            || cur.y.start < prev.y.start + h / 2 || cur.y.start > prev.y.end + h
        {
            continue;
        }
        let indented = (h * 3 / 4..=h * 5 / 4).contains(&cur.x.start.saturating_sub(prev.x.start))
            && a.text.ends_with(['.', '!', '?']) && b.text.starts_with(char::is_uppercase)
            && b.parts.iter().any(Part::is_ink);
        let series = cur.x.start.abs_diff(prev.x.start) < h / 3 && a.text.ends_with(',')
            && starts_formula(a) && starts_formula(b) && cur.x.len().max(prev.x.len()) < 22 * h;
        if (indented || series) && paragraphs.iter().any(|r| {
            ((r.y0 * scale) as usize).abs_diff(cur.y.start) < h / 3
                && ((r.x0 * scale) as usize).abs_diff(cur.x.start) < h / 2
        }) {
            lines[i].prose.as_mut().unwrap().layout = Some(Layout::Item);
            changed = true;
        }
    }
    changed
}

// A descender and the next superscript can occupy the same raster row,
// even when they are far apart. Split only between two known text lines,
// never across connected strokes. Leave ambiguous strips to the old plan.
pub(super) fn divide(
    strip: Range<usize>,
    across: &Range<usize>,
    lines: &[Line],
    image: &Image,
    em: usize,
) -> Vec<Range<usize>> {
    if strip.len() < em * 3 / 2 {
        return vec![strip];
    }
    let mut rows = lines
        .iter()
        .filter(|l| {
            across.contains(&l.x.start.midpoint(l.x.end))
                && strip.contains(&l.y.start.midpoint(l.y.end))
        })
        .collect::<Vec<_>>();
    // Closely spaced notes also share a strip. Split only if every line
    // belongs to the note area or this was already a mixed formula strip.
    if rows.len() < 2
        || !rows.iter().all(|l| l.role.note()) && !rows.iter().any(|l| {
            l.prose
                .as_ref()
                .is_some_and(|p| p.parts.iter().any(Part::is_ink))
        })
    {
        return vec![strip];
    }
    rows.sort_unstable_by_key(|l| l.y.start);
    let mut top = strip.start;
    let mut result = vec![];
    for pair in rows.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a.prose.is_none()
            || b.prose.is_none()
            || a.y.start + em * 3 / 4 > b.y.start
            || a.y.end.abs_diff(b.y.start) > em / 3
        {
            continue;
        }
        let mid = a.y.end.midpoint(b.y.start);
        let range = mid.saturating_sub(em / 5).max(top + em / 2)
            ..(mid + em / 5 + 1).min(strip.end.saturating_sub(em / 2));
        let at = |x: usize, y: usize| {
            let i = (y * image.width as usize + x) * 4;
            ink(&image.pixels[i..i + 4])
        };
        let cut = range
            .clone()
            .filter(|&y| {
                across.clone().all(|x| {
                    !at(x, y)
                        || (x.saturating_sub(1).max(across.start)..(x + 2).min(across.end))
                            .all(|x| !at(x, y - 1))
                })
            })
            .min_by_key(|y| y.abs_diff(mid));
        if let Some(y) = cut {
            result.push(top..y);
            top = y;
        } else if range.contains(&mid) {
            // One shared row is safe when every stroke crossing the cut
            // belongs to a lower formula with a blank row above its tip.
            // fit() can then include that tip without recapturing upper ink.
            let lower = b.prose.as_ref().unwrap();
            let upper = a.prose.as_ref().unwrap();
            let separate = across.clone().filter(|&x| at(x, mid)).all(|x| {
                let near = x.saturating_sub(1).max(across.start)..(x + 2).min(across.end);
                near.clone().all(|u| !at(u, mid + 1))
                    || (!upper
                        .parts
                        .iter()
                        .any(|p| matches!(&p.kind,Kind::Ink(c) if c.x.contains(&x)))
                        && lower.parts.iter().any(|p| {
                            matches!(&p.kind,Kind::Ink(c)
                        if c.x.contains(&x) && c.y.start<=mid && c.x.end<=image.width as usize
                        && c.x.clone().all(|u|!at(u,mid-1)))
                        }))
            });
            if separate {
                result.push(top..mid + 1);
                top = mid + 1;
            }
        }
    }
    result.push(top..strip.end);
    result
}

#[cfg(test)]
mod tests {
    use super::super::{Block, bands};
    use super::*;

    #[test]
    fn a_split_proof_needs_one_paragraph_and_no_unaccounted_ink() {
        let mut image = Image { width: 120, height: 30, pixels: vec![255; 120 * 30 * 4], opaque: true };
        let mut left: Prose = "Suppose x".into();
        left.parts.push(Part { at: 8..9, kind: Kind::Ink(Clip {
            page: 0, x: 49..55, y: 4..10, em: 10., baseline: 10.,
        }) });
        let a = Line { role: Role::Body, x: 2..55, y: 1..11, prose: Some(left), dots: vec![] };
        let b = Line { role: Role::Body, x: 65..117, y: 1..11, prose: Some("is finite.".into()), dots: vec![] };
        let row = Rect::new(2., 1., 117., 24.);
        let column = Rect::new(65., 1., 117., 24.);
        for x in 50..57 {
            image.pixels[4 * (6 * 120 + x)] = 0;
        }
        assert!(split_math(&a, &b, &image, 1., &[row], &[]));
        assert!(!split_math(&a, &b, &image, 1., &[], &[]));
        assert!(!split_math(&a, &b, &image, 1., &[row, column], &[]));
        assert!(!split_math(&a, &b, &image, 1., &[row], &[column]));
        image.pixels[4 * (6 * 120 + 63)] = 0;
        assert!(!split_math(&a, &b, &image, 1., &[row], &[]));
    }

    #[test]
    fn a_run_in_needs_one_column_clear_ink_and_ordinary_words() {
        let mut image = Image { width: 120, height: 30, pixels: vec![255; 120 * 30 * 4], opaque: true };
        let line = |x, y, s: &str| Line {
            role: Role::Body, x, y, prose: Some(s.into()), dots: vec![],
        };
        let a = line(2..55, 1..11, "Is this possible?");
        let b = line(65..117, 1..11, "People often");
        let next = line(2..117, 13..23, "ask this question.");
        assert!(split_sentence(&a, &b, &next, &image));
        let column = line(2..55, 13..23, "Another question.");
        assert!(!split_sentence(&a, &b, &column, &image));
        let formula = line(65..117, 1..11, "Where x = y");
        assert!(!split_sentence(&a, &formula, &next, &image));
        let ratio = line(65..117, 1..11, "Given a/b");
        assert!(!split_sentence(&a, &ratio, &next, &image));
        let mut cell = line(65..117, 1..11, "Table entry");
        cell.role = Role::Note;
        assert!(!split_sentence(&a, &cell, &next, &image));
        image.pixels[4 * (6 * 120 + 60)] = 0;
        assert!(!split_sentence(&a, &b, &next, &image));
    }

    #[test]
    fn measured_type_needs_clear_rows_and_cannot_swallow_a_diagram() {
        let mut image = Image { width: 100, height: 30, pixels: vec![255; 100 * 30 * 4], opaque: true };
        let l = Line { role: Role::Body, x: 5..92, y: 10..20, prose: Some("A longer phrase".into()), dots: vec![] };
        for row in 8..21 {
            image.pixels[4 * (row * 100 + 8)] = 0;
        }
        assert_eq!(printed_bounds(&l, &image), Some(8..21));
        for row in 0..8 {
            image.pixels[4 * (row * 100 + 8)] = 0;
        }
        assert_eq!(printed_bounds(&l, &image), None);
    }

    #[test]
    fn a_bare_letter_or_decimal_is_not_a_list_label() {
        assert!(list_number("A", false).is_none());
        assert!(list_number("2.5", true).is_none());
        assert_eq!(list_number("12", true), Some((false, 12)));
        assert_eq!(list_number("A", true), Some((true, 65)));
    }

    #[test]
    fn only_a_small_label_close_below_the_brace_belongs_to_it() {
        let brace = Rect::new(20., 10., 32., 20.);
        assert!(underbrace_label(brace, Rect::new(12., 22., 40., 29.)));
        assert!(!underbrace_label(brace, Rect::new(12., 22., 40., 32.)));
        assert!(!underbrace_label(brace, Rect::new(38., 22., 55., 29.)));
        assert!(!underbrace_label(brace, Rect::new(12., 29., 40., 36.)));
    }

    #[test]
    fn both_limits_must_fit_without_absorbing_neighboring_ink() {
        let mut image = Image { width: 60, height: 40, pixels: vec![255; 60 * 40 * 4], opaque: true };
        let op = Clip { page: 0, x: 18..31, y: 12..27, em: 10., baseline: 23. };
        let bind = |image: &Image| {
            let mut c = op.clone();
            stack(image, &(5..10), &(29..35), &mut c, 21)?;
            Some((c.x, c.y))
        };
        for x in 20..24 { image.pixels[4 * (7 * 60 + x)] = 0; }
        assert!(bind(&image).is_none());
        for x in 16..28 { image.pixels[4 * (31 * 60 + x)] = 0; }
        assert_eq!(bind(&image), Some((15..31, 4..36)));
        image.pixels[4 * (19 * 60 + 16)] = 0;
        assert!(bind(&image).is_none());
    }

    #[test]
    fn nearby_formula_strips_keep_their_old_boundaries() {
        assert!(touches_formula(&(27..49), &(2..28)));
        assert!(touches_formula(&(2..28), &(30..52)));
        assert!(!touches_formula(&(2..28), &(44..66)));
    }

    fn mixed() -> Prose {
        Prose {
            text: "try ℒ here".into(),
            parts: vec![
                Part {
                    at: 0..3,
                    kind: Kind::Bold,
                },
                Part {
                    at: 4..7,
                    kind: Kind::Ink(Clip {
                        page: 0,
                        x: 12..22,
                        y: 0..10,
                        em: 10.,
                        baseline: 8.,
                    }),
                },
            ],
            runs: vec![[0, 0, 8, 3], [8, 0, 14, 4]],
            ..Default::default()
        }
    }

    #[test]
    fn old_plans_and_inline_offsets_survive_storage_and_joining() {
        let old = r#"{"text":"we","runs":[[0,0,0,2]],"lifted":[],"first":[1,10],"last":[1,10]}"#;
        let mut p: Prose = serde_json::from_str(old).unwrap();
        assert!(p.parts.is_empty() && p.layout.is_none());
        p.append(&mixed());
        let mut p: Prose = serde_json::from_slice(&serde_json::to_vec(&p).unwrap()).unwrap();
        assert!(valid(&p, 0, 40, 10));
        assert!(!valid(&p, 1, 40, 10));
        assert!(!valid(&p, 0, 20, 10));
        assert_eq!(p.runs.last(), Some(&[11, 0, 14, 4]));
        let tail = p.slice(3..p.text.len());
        let html = tail.paragraph("", std::iter::empty());
        assert!(html.contains("<strong>try</strong>") && html.contains(">ℒ</span> here"));
        assert_eq!(html.matches("<img ").count(), 1);
        assert_eq!(tail.runs, mixed().runs);
        p.parts[1].at.end -= 1;
        assert!(!valid(&p, 0, 40, 10));
    }

    #[test]
    fn tight_lines_keep_their_own_ink_and_do_not_cut_a_touching_word() {
        let mut image = Image {
            width: 40,
            height: 22,
            pixels: vec![255; 40 * 22 * 4],
            opaque: true,
        };
        let mut lines = vec![];
        for y in [0, 11] {
            for row in y..y + 10 {
                for x in [1..10, 14..21, 25..39] {
                    image.pixels[4 * (row * 40 + x.start)..4 * (row * 40 + x.end)].fill(0);
                }
            }
            lines.push(Line {
                role: Role::Body,
                x: 1..39,
                y: y..y + 10,
                prose: Some(mixed()),
                dots: vec![],
            });
        }
        let result = bands(&image, &lines, 0..40, 0..22, 14);
        let [Block::Paragraph(p)] = &result[..] else {
            panic!("unexpected printed fallback")
        };
        assert_eq!(p.text, "try ℒ here try ℒ here");
        let crops: Vec<_> = p
            .parts
            .iter()
            .filter_map(|p| match &p.kind {
                Kind::Ink(c) => Some(c),
                _ => None,
            })
            .collect();
        assert_eq!(crops.len(), 2);
        assert_eq!(crops[0].x, 13..22);
        assert!(crops[0].y.end <= 11 && crops[1].y.start >= 10);
        image.pixels[4 * 40..4 * 80].fill(0);
        assert!(fit(&mixed(), &image, &(0..10)).is_none());

        // The same tight rows may be separate notes. Ordinary text or a
        // stroke crossing the gap must still keep its printed appearance.
        for (line, text) in lines.iter_mut().zip(["8 First note.", "9 Second note."]) {
            line.prose = Some(text.into());
        }
        let blocks = |image: &Image, lines: &[Line]| bands(image, lines, 0..40, 0..22, 14);
        assert!(matches!(&blocks(&image, &lines)[..], [Block::Source(..)]));
        for line in &mut lines { line.role = Role::Note; }
        assert!(matches!(&blocks(&image, &lines)[..], [Block::Note(_), Block::Note(_)]));
        image.pixels[4 * (10 * 40 + 5)..4 * (10 * 40 + 6)].fill(0);
        assert!(matches!(&blocks(&image, &lines)[..], [Block::Source(..)]));
    }

    #[test]
    fn extended_wrap_requires_both_paragraph_and_inline_evidence() {
        let prev = Rect::new(30., 10., 290., 20.);
        let tail = Rect::new(30., 22., 142., 33.);
        let paragraph = [22., 0.98, 60., 18., 580., 18., 580., 66., 60., 66.];
        let formula = [15., 0.95, 60., 44., 284., 44., 284., 66., 60., 66.];
        let mut display = formula;
        display[0] = 5.;
        let check = |rows: &[[f32; 10]]| in_paragraph(prev, tail, 10., 2., rows);
        assert!(check(&[paragraph, formula]));
        assert!(!check(&[paragraph]));
        assert!(!check(&[formula]));
        assert!(!check(&[paragraph, formula, display]));
        assert!(!in_paragraph(Rect::new(30., 10., 200., 20.), tail, 10., 2., &[paragraph, formula]));
        assert!(continues_line(prev, tail, 10., false, true));
        assert!(!continues_line(prev, Rect::new(80., 22., 192., 33.), 10., false, true));
        assert!(!continues_line(prev, Rect::new(30., 38., 142., 49.), 10., false, true));
    }

    #[test]
    fn a_wrapped_term_is_aligned_with_the_previous_line() {
        let prev = Rect::new(30., 10., 290., 20.);
        let term = |left, top, width| continues_line(prev, Rect::new(left, top, left + width, top + 11.), 10., false, false);
        assert!(term(30., 22., 24.));
        assert!(!term(148., 22., 24.)); // centered
        assert!(!term(30., 33., 24.)); // separately spaced
        assert!(!term(30., 22., 112.)); // long expression
        let item = |left, width| {
            let row = Rect::new(left, 22., left + width, 33.);
            continues_line(prev, row, 10., hanging_line(prev, row, 10.), false)
        };
        assert!(item(20., 58.));
        assert!(!item(20., 71.));
        assert!(!item(30., 58.));
        assert!(!item(130., 58.));
    }

    #[test]
    fn an_inline_expression_keeps_the_whole_token_and_exact_utf8_offsets() {
        let mut p = Prose {
            text: "Use ∀x here".into(),
            runs: vec![[0, 1, 5, 7], [7, 1, 12, 6]],
            ..Default::default()
        };
        let atom = |value, source, x| Atom {
            value, source, rect: Rect::new(x, 0., x + 5., 10.),
            size: 10., base: 8., face: ReflowFace::default(), formula: false,
        };
        let group = [atom("∀", 9..12, 10.), atom("x", 12..13, 18.)];
        let original = "Text Use ∀x here";
        let part = expression(&p, original, &group, 2., 1).unwrap();
        assert_eq!(part.at, 4..8);
        assert!(matches!(&part.kind, Kind::Ink(c) if c.x == (20..46) && c.y == (0..20)));
        p.parts.push(part);
        assert!(p.inline(0..p.text.len()).contains(">∀x</span> here"));
        p.text.insert(7, ' ');
        assert!(expression(&p, original, &group, 2., 1).is_none());
    }

    #[test]
    fn long_subscript_does_not_set_the_baseline_of_a_sentence() {
        let word = |value, size, base| Atom {
            value, size, base, source: 0..1, rect: Rect::ZERO,
            face: ReflowFace::default(), formula: false,
        };
        let words = [
            word("initial", 6., 10.), word("we", 10., 8.),
            word("can", 10., 8.), word("see", 10., 8.),
        ];
        assert_eq!(prose_metrics(&words), Some((10., 8.)));
        assert_eq!(prose_metrics(&words[..2]), Some((6., 10.)));
    }

    #[test]
    fn detector_alone_does_not_turn_a_sentence_into_an_image() {
        let sample = |s, x| Atom {
            value: s,
            source: 0..1,
            rect: Rect::new(x, 0., x + 4., 10.),
            face: ReflowFace::default(),
            base: 8.,
            size: 10.,
            formula: false,
        };
        let mut words = [
            sample("a", 0.),
            sample("variable", 7.),
            sample("x", 20.),
            sample("alone", 30.),
        ];
        assert!(!formula_groups(
            &mut words,
            &[Rect::new(0., 0., 44., 10.)],
            10.,
            8.
        ));
        let mut words = [
            sample("from", 0.),
            sample("x", 8.),
            sample("n", 12.),
            sample("alone", 18.),
        ];
        words[2].base = 4.;
        words[2].size = 7.;
        assert!(formula_groups(
            &mut words,
            &[Rect::new(6., 0., 25., 10.)],
            10.,
            8.
        ));
        assert_eq!(
            words.each_ref().map(|a| a.formula),
            [false, true, true, false]
        );
        assert_eq!(alternative(&words[1..3], 8., 10.), "…");
    }

    #[test]
    fn saved_expression_shares_its_paragraph_for_speech_selection_and_anchors() {
        use crate::{
            fonts,
            pdf::{
                Pdf,
                plans::Store,
                reflow::{Quality, stored},
            },
            section::Section,
            speech::skips::Skips,
            style::PageStyle,
        };
        use std::{path::Path, sync::Arc};
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/sample-paper.pdf");
        let pdf = Arc::new(Pdf::open(&file).unwrap());
        let options = Options {
            quality: Quality::HighAccuracy,
            ..Default::default()
        };
        let store = Store::open(&dir, &file, pdf.pages(), options).unwrap();
        for i in 0..pdf.pages() {
            let mut p = mixed();
            for r in &mut p.runs {
                r[1] = i;
            }
            if let Kind::Ink(c) = &mut p.parts[1].kind {
                c.page = i;
            }
            store.save(i, &[Block::Paragraph(p)], false).unwrap();
        }
        let book = stored(pdf, options, Some(store));
        for width in [390., 704.] {
            let style = PageStyle {
                width,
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
            let mut section = Section::load(&book, 0, &style, &fonts::of(&style.settings)).unwrap();
            let (a, b) = section.pdf_places(&[[0, 8, 18]]).unwrap();
            assert_eq!(section.text_of(a, b), "try ℒ here");
            assert_eq!(section.text_of(b, a), "try ℒ here");
            let mut ranges = vec![];
            section.pdf_ranges(a, b, &mut ranges);
            assert_eq!(ranges, [[0, 8, 11], [0, 14, 18]]);
            let (x, y) = section.every("ℒ")[0];
            let rects = section.rects(0, x, y);
            let r = &rects[0];
            let (x, y) = section
                .word_at(0, r.x + r.width / 2., r.y + r.height / 2.)
                .unwrap();
            assert_eq!(section.text_of(x, y), "ℒ");
            let lines = section.lines(
                None,
                Skips {
                    furniture: true,
                    marks: true,
                    brackets: Some(true),
                    notes: true,
                },
            );
            assert_eq!(
                lines.iter().map(|l| l.spoken()).collect::<Vec<_>>(),
                ["try ℒ here"]
            );
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_shared_row_requires_two_disconnected_tips() {
        let mut image = Image {
            width: 40,
            height: 20,
            pixels: vec![255; 40 * 20 * 4],
            opaque: true,
        };
        for (cols, rows) in [(12..18, 2..11), (27..34, 10..18)] {
            for y in rows {
                image.pixels[4 * (40 * y + cols.start)..4 * (40 * y + cols.end)].fill(0);
            }
        }
        let line = |x: Range<usize>, y: Range<usize>| {
            let mut p = mixed();
            if let Kind::Ink(c) = &mut p.parts[1].kind {
                c.x = x;
                c.y = y.clone();
            }
            Line {
                role: Role::Body,
                x: 0..40,
                y,
                prose: Some(p),
                dots: vec![],
            }
        };
        let lines = [line(10..20, 0..10), line(26..36, 10..20)];
        let parts = divide(0..20, &(0..40), &lines, &image, 10);
        assert_eq!(parts, [0..11, 11..20]);
        let lower = fit(lines[1].prose.as_ref().unwrap(), &image, &parts[1]).unwrap();
        assert!(matches!(&lower.parts[1].kind,Kind::Ink(c) if c.y.start==10));
        for y in 6..14 {
            image.pixels[(y * 40 + 15) * 4] = 0;
        }
        assert_eq!(divide(0..20, &(0..40), &lines, &image, 10), vec![0..20]);
    }
}
