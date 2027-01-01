use super::{Block, Image, Line, Role, bands, ink, inline::Layout};
use std::ops::Range;

pub(super) fn marker(text: &str) -> bool {
    matches!(text.as_bytes(), [b'(', b'a'..=b'z' | b'A'..=b'Z', b')'])
}

pub(super) fn turn(line: &Line) -> bool {
    line.prose
        .as_ref()
        .is_some_and(|p| p.layout == Some(Layout::Turn))
}

// Require different speakers at the same indent. A colon in a paragraph
// or a lone run-in label isn't evidence of dialogue.
pub(super) fn mark(lines: &mut [Line]) {
    let labels: Vec<_> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| {
            let p = l.prose.as_ref()?;
            let (label, rest) = p.text.split_once(": ")?;
            (l.role == Role::Body
                && label.starts_with(char::is_uppercase)
                && label.chars().all(char::is_alphabetic)
                && label.chars().count() <= 12
                && !rest.trim().is_empty())
            .then_some((i, label))
        })
        .collect();
    let turns: Vec<_> = labels
        .iter()
        .filter_map(|&(i, label)| {
            let l = &lines[i];
            let em = l.y.len();
            labels
                .iter()
                .any(|&(j, other)| {
                    label != other
                        && l.x.start.abs_diff(lines[j].x.start) <= em / 3
                        && l.y.len().abs_diff(lines[j].y.len()) <= em / 6
                        && l.y.start.abs_diff(lines[j].y.start) <= 16 * em
                })
                .then_some(i)
        })
        .collect();
    for i in turns {
        lines[i].prose.as_mut().unwrap().layout = Some(Layout::Turn);
    }
}

// A small marginal heading may occupy several rows alongside a speaker.
// Read it before that turn. Split only along empty pixels and require both
// sides to reflow completely, otherwise retain the original protected band.
pub(super) fn margins(
    page: &Image,
    lines: &[Line],
    area: &Range<usize>,
    em: usize,
) -> Option<Vec<Block>> {
    let mut out = Vec::new();
    let mut top = 0;
    let height = page.height as usize;
    let clear = |y: usize, span: Range<usize>| {
        let offset = y * page.width as usize;
        !page.pixels[4 * (offset + span.start)..4 * (offset + span.end)]
            .chunks_exact(4)
            .any(ink)
    };
    for start in lines.iter().filter(|l| turn(l)) {
        if start.y.start < top || start.x.len() < 10 * em {
            continue;
        }
        let small = |l: &Line| {
            matches!(l.role, Role::Body | Role::MarginLabel)
                && l.prose.is_some()
                && l.y.len() * 8 <= start.y.len() * 7
                && l.x.len() < 7 * em
        };
        let Some(first) = lines.iter().find(|l| {
            small(l)
                && (l.y.start.abs_diff(start.y.start) <= em / 2
                    || l.y.start > start.y.start && l.y.start - start.y.start <= 6 * em
                        && l.prose.as_ref().is_some_and(|p| marker(p.text.split_whitespace().next().unwrap_or("")))
                        && !lines.iter().any(|t| turn(t) && t.y.start > start.y.start
                            && t.y.start <= l.y.start + em / 2))
                && (l.x.end + em / 2 < start.x.start || l.x.start > start.x.end + em / 2)
        }) else {
            continue;
        };
        let left = first.x.end < start.x.start;
        let mut edge = first.x.end;
        let mut end = first.y.end;
        for l in lines {
            if l.y.start < end
                || l.y.start > end + em / 2
                || !small(l)
                || l.x.start.abs_diff(first.x.start) > em / 3
            {
                continue;
            }
            edge = edge.max(l.x.end);
            end = l.y.end;
        }
        if end == first.y.end {
            continue;
        }
        let mid = if left {
            edge.midpoint(start.x.start)
        } else {
            first.x.start - em / 2
        };
        if mid < area.start + em / 3 || mid + em / 3 >= area.end {
            continue;
        }
        let mut main = area.start..mid;
        let mut side = mid..area.end;
        if left {
            std::mem::swap(&mut main, &mut side);
        }
        let before = start.y.start.min(first.y.start);
        let Some(a) = (top.max(before.saturating_sub(em / 2))..=before)
            .rev()
            .find(|&y| clear(y, area.clone()))
        else {
            continue;
        };
        // Do not stop halfway through a turn when its label is shorter.
        let boundary = lines
            .iter()
            .filter(|l| l.y.start >= end && (turn(l) || l.role != Role::Body))
            .map(|l| l.y.start)
            .min()
            .unwrap_or(height);
        let Some(b) = (end..=boundary.min(height - 1))
            .rev()
            .find(|&y| clear(y, area.clone()))
        else {
            continue;
        };
        if !(a..b).all(|y| clear(y, mid - em / 4..mid + em / 4)) {
            continue;
        }
        let mut label = bands(page, lines, side, a..b, first.y.len());
        let mut body = bands(page, lines, main, a..b, em);
        if body.is_empty()
            || label.is_empty()
            || !matches!(&body[0], Block::Paragraph(p) if p.layout == Some(Layout::Turn))
            || body
                .iter()
                .chain(&label)
                .any(|p| !matches!(p, Block::Paragraph(_)))
        {
            continue;
        }
        out.extend(bands(page, lines, area.clone(), top..a, em));
        out.append(&mut label);
        out.append(&mut body);
        top = b;
    }
    if out.is_empty() {
        return None;
    }
    out.extend(bands(page, lines, area.clone(), top..height, em));
    Some(out)
}
