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
    Turn,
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
    let painted = |x: usize, y: usize| {
        let pos = (y * width + x) * 4;
        ink(&image.pixels[pos..pos + 4])
    };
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
            if !rect.is_finite() || rect.width() <= 0. || words.len() >= 512 {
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
) -> Option<Prose> {
    let &[_, source, start, len] = before.runs.last()?;
    if source != page || before.layout == Some(Layout::Heading) || !super::is_cut(&before.text) {
        return None;
    }
    let layout = text.layout();
    let previous = layout.lines.iter().find(|l| {
        l.runs.iter().any(|&i| layout.runs[i].text.contains(&(start + len - 1)))
    })?;
    let mut rows = layout.lines.iter().filter(|l| {
        let center = l.frame.center();
        x.contains(&((center.x * scale) as usize)) && y.contains(&((center.y * scale) as usize))
    });
    let row = rows.next()?;
    let em = before.last.1;
    if rows.next().is_some()
        || !continues_line(previous.frame, row.frame, em)
        || (row.frame.x0 * scale - x.start as f64).abs() > em * scale / 3.
        || (row.frame.x1 * scale - x.end as f64).abs() > em * scale / 3.
    {
        return None;
    }
    let mut words = atoms(text, &row.runs)?;
    let stop = words.pop()?;
    if !matches!(stop.value, "." | "," | ";")
        || (stop.size - em).abs() > 0.2 * em
        || !words.first()?.face.math
        || !formula_groups(&mut words, &[], stop.size, stop.base)
        || words.iter().any(|w| !w.formula || matches!(w.value, "=" | "≤" | "≥" | "<" | ">"))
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

fn continues_line(prev: Rect, row: Rect, em: f64) -> bool {
    prev.width() >= 8. * em
        && row.width() <= 4. * em
        && (row.x0 - prev.x0).abs() < 0.4 * em
        && (0.85 * em..1.6 * em).contains(&(row.y0 - prev.y0))
        && (0.8 * em..1.35 * em).contains(&row.height())
}

fn compose(
    text: &Text,
    runs: &[usize],
    hints: &[Rect],
    scale: f64,
    page: usize,
    math: Math,
) -> Option<Prose> {
    let mut words = atoms(text, runs)?;
    let tail =
        matches!(&words[..],[a,b] if a.face.script.is_some() && matches!(b.value,";"|"."|","));
    let main = if tail {
        &words[0]
    } else {
        words
            .iter()
            .filter(|w| !w.face.math && w.value.chars().all(char::is_alphabetic))
            .max_by_key(|w| w.value.chars().count())?
    };
    if !tail && main.value.chars().count() < 2 {
        return None;
    }
    let (em, base) = (main.size, main.base);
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
        if !a.formula {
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
            let alt = alternative(group, base, em);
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

pub(super) fn style(text: &Text, p: &mut Prose) {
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
        p.parts.push(Part {
            at: at..at + len,
            kind,
        });
    }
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

pub(super) fn refine(
    text: &Text,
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
    let mut hints = vec![];
    let mut headings = vec![];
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
            6 | 17 if row[1] >= 0.47 => headings.push(r),
            3 | 5 | 14 | 21 if row[1] >= 0.28 => protected.push(r),
            _ => {}
        }
    }
    let mut remove = vec![false; lines.len()];
    let mut clips = vec![];
    let mut changed = false;
    for (i, line) in layout.lines.iter().enumerate() {
        if remove[i] || lines[i].role != Role::Body {
            continue;
        }
        let mut rect = line.frame;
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
            if !p.lifted.is_empty()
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
        let Some(mut p) = compose(text, &runs, &nearby, scale, page, options.math) else {
            continue;
        };
        if heading && !run_in(&p) {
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
                clips.push((c.x.clone(), lines[i].y.clone()));
            }
        }
        lines[i].prose = Some(p);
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
        || !rows.iter().all(|l| l.role == Role::Note) && !rows.iter().any(|l| {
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
    fn a_wrapped_term_is_aligned_with_the_previous_line() {
        let prev = Rect::new(30., 10., 290., 20.);
        let term = |left, top, width| continues_line(prev, Rect::new(left, top, left + width, top + 11.), 10.);
        assert!(term(30., 22., 24.));
        assert!(!term(148., 22., 24.)); // centered
        assert!(!term(30., 33., 24.)); // separately spaced
        assert!(!term(30., 22., 112.)); // long expression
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
