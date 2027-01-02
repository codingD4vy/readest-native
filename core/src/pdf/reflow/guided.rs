//! Split source images only along blank rows near detector boundaries.
use super::{Block, Image, Line, ink};
use std::ops::Range;

// A detected algorithm relies on indentation. An overbar can be the
// only painted part of a formula above the line's font box. Keep those
// lines in print even when the underlying letters look like plain prose.
pub(super) fn preserve(image: &Image, lines: &mut [Line], rows: &[[f32; 10]]) -> bool {
    let mut changed = false;
    for r in rows {
        let code = r[0] == 1. && r[1] >= 0.8;
        let caption = r[0] == 7. && r[1] >= 0.8;
        if !code && !caption && !(r[0] == 15. && r[1] >= 0.6) { continue; }
        let x = r[2].min(r[8]) as usize..(r[4].max(r[6]) as usize).min(image.width as usize);
        let y = r[3].min(r[5]) as usize..(r[7].max(r[9]) as usize).min(image.height as usize);
        if x.is_empty() || y.is_empty() { continue; }
        for line in lines.iter_mut().filter(|l| l.prose.is_some() && y.contains(&l.y.start.midpoint(l.y.end))) {
            let em = line.y.len();
            if caption {
                // Separate captions on one baseline can become a single
                // line in the PDF. Never typeset the interleaved sentence.
                if !rows.iter().any(|s| s[0] == 7. && s[1] >= 0.8
                    && s[2] as usize > x.end && y.contains(&(s[3].midpoint(s[7]) as usize))
                    && line.x.start < x.end && line.x.end > s[2] as usize) { continue; }
            } else if code {
                if y.len() < 2 * em || !x.contains(&line.x.start.midpoint(line.x.end)) { continue; }
            } else {
                if x.start < line.x.start || x.end > line.x.end || y.start >= line.y.start { continue; }
                let width = image.width as usize;
                let overbar = (y.start..line.y.start.min(y.end)).any(|j| {
                    let start = j * width + x.start;
                    let mut run = 0;
                    image.pixels[4*start..4*(start+x.len())].chunks_exact(4).any(|p| {
                        run = if ink(p) { run+1 } else { 0 };
                        run > em/2
                    })
                });
                if !overbar || !(line.y.start..(line.y.start + em/3).min(y.end)).any(|j| {
                    (line.x.start..line.x.end.min(width)).all(|i| !super::inline::painted(image, i, j))
                }) { continue; }
            }
            line.prose = None;
            changed = true;
        }
    }
    changed
}

pub(super) fn needed(blocks: &[Block], image: &Image) -> bool {
    !matches!(blocks,[Block::Source(x,y)] if x.len()==image.width as usize && y.len()==image.height as usize)
        && blocks.iter().any(|b| matches!(b, Block::Source(..)))
}

// A proof may mix dense inline notation with centered displays. A
// display is safe only if one unchanged crop contains all its ink.
pub(super) fn intact_displays(image: &Image, blocks: &[Block], rows: &[[f32;10]]) -> bool {
    if rows.iter().any(|r| matches!(r[0] as u32, 3 | 14 | 21) && r[1] >= 0.28)
        || !rows.iter().any(|r| r[0] == 22. && r[1] >= 0.8)
        || !rows.iter().any(|r| r[0] == 15. && r[1] >= 0.5)
        || !rows.iter().any(|r| r[0] == 5. && r[1] >= 0.8) { return false; }
    rows.iter().filter(|r| r[0] == 5. && r[1] >= 0.28).all(|r| {
        let x = r[2].min(r[8]) as usize..(r[4].max(r[6]) as usize).min(image.width as usize);
        let y = r[3].min(r[5]) as usize..(r[7].max(r[9]) as usize).min(image.height as usize);
        !x.is_empty() && !y.is_empty() && blocks.iter().any(|b| matches!(b, Block::Source(a,d)
            if a.contains(&x.start.midpoint(x.end)) && d.contains(&y.start.midpoint(y.end))
            && y.clone().all(|j| x.clone().all(|i| a.contains(&i) && d.contains(&j)
                || !super::inline::painted(image,i,j)))))
    })
}

// A narrow sidebar alongside a single wide text column can overlap
// several paragraphs. Require separate model regions, a continuous ink-free
// gutter and full-width blank rows above and below the overlapping material.
pub(super) fn sidebar(image: &Image, lines: &[Line], rows: &[[f32; 10]]) -> Option<Vec<Block>> {
    let (w, h) = (image.width as usize, image.height as usize);
    let text = || rows.iter().filter(|r| matches!(r[0] as u32, 0 | 17 | 22) && r[1] >= 0.8);
    let mut wide = text().filter(|r| r[6] - r[2] > w as f32 / 2. && r[2] > w as f32 / 5.);
    let main = wide.clone().map(|r| r[2] as usize).min()?;
    if wide.nth(2).is_none() || main > w/3 { return None; }
    let side = || text().filter(|r| (r[6] as usize) < main);
    if side().nth(3).is_none() { return None; }
    let edge = side().map(|r| r[6] as usize).max()?;
    let em = lines.iter().filter(|l| l.x.len() > w/2 && l.prose.is_some()).map(|l| l.y.len()).min()?.clamp(4,128);
    let gap = (em/5).max(1);
    let clear = |j: usize, a: Range<usize>| image.pixels[4*(j*w+a.start)..4*(j*w+a.end)]
        .chunks_exact(4).all(|p| !ink(p));
    let start = side().map(|r| r[3] as usize).min()?.min(h);
    let end = side().map(|r| r[7] as usize).max()?;
    if end > h || start >= end { return None; }
    // A rule inside the sidebar may extend past all of its labels.
    let mid = (edge+gap..=main).rev().find(|&m| (start..end).all(|j| clear(j, m-gap..m+gap)))?;
    let top = (0..start).rev().take_while(|&j| clear(j, mid-gap..mid+gap))
        .filter(|&j| clear(j, 0..w)).last()?;
    let bottom = (end..h).take_while(|&j| clear(j, mid-gap..mid+gap))
        .filter(|&j| clear(j, 0..w)).last()?;
    if bottom-top < h/2 { return None; }
    let bands = |a, b| super::bands(image, lines, a, b, em);
    // Keep title and byline before the metadata, and do not interrupt
    // the body when the last sentence carries over to the next page.
    let heading = text().filter(|r| r[0] == 17. && r[2] >= main as f32 && r[3] as usize >= start)
        .map(|r| r[3] as usize).min().unwrap_or(start).min(bottom);
    let at = (top..heading).rev().find(|&j| clear(j, mid..w))?;
    let mut body = bands(mid..w, at..bottom);
    if !body.iter().any(|b| matches!(b, Block::Paragraph(_))) { return None; }
    let mut out = bands(0..w, 0..top);
    out.extend(bands(mid..w, top..at));
    out.extend(bands(0..mid, top..bottom));
    out.append(&mut body);
    out.extend(bands(0..w, bottom..h));
    Some(out)
}

// File order can interleave short columns above a full-width illustration.
// Only retry a whole-page fallback. Leave the entire lower panel intact.
pub(super) fn panel_start(image: &Image, lines: &[Line]) -> Option<usize> {
    let (w, h) = (image.width as usize, image.height as usize);
    if lines.iter().filter(|l| l.prose.is_some() && l.x.len() >= w / 3).count() < 12 {
        return None;
    }
    let row = |y: usize| image.pixels[4*y*w..4*(y+1)*w].chunks_exact(4);
    let bar = (0..h/2).find(|&y| {
        let mut run = 0;
        row(y).any(|p| {
            run = if ink(p) { run + 1 } else { 0 };
            run > w * 3 / 4
        })
    })?;
    // A rule, a table border or a background alone is not a safe cut.
    (h/5..bar).rev().find(|&y| !row(y).any(ink))
}

pub(super) fn above_panel(
    image: &Image, lines: &[Line], rows: &[[f32; 10]], end: usize,
) -> Option<Vec<Block>> {
    let (w, h) = (image.width as usize, image.height as usize);
    let mut heights = Vec::new();
    let mut count = [0; 2];
    let (mut left, mut right) = (0, w);
    for l in lines.iter().filter(|l| l.y.start < end) {
        if l.y.end > end || l.x.start < w/2 && l.x.end > w/2 { return None; }
        let side = usize::from(l.x.start >= w/2);
        if side == 0 { left = left.max(l.x.end); } else { right = right.min(l.x.start); }
        if l.x.len() >= w/3 && l.prose.is_some() {
            heights.push(l.y.len());
            count[side] += 1;
        }
    }
    if count[0].min(count[1]) < 6 { return None; }
    heights.sort_unstable();
    let em = heights[heights.len()/2].clamp(4, 128);
    if right.checked_sub(left)? < 2*em { return None; }

    // Require paragraph detections on both sides. Never cut through a
    // detected chart, formula, picture or table, even on a clear row.
    let mut prose = [false; 2];
    let mut figure = false;
    for r in rows {
        let top = r[3].min(r[5]).min(r[7]).min(r[9]);
        if top >= end as f32 {
            figure |= r[0] == 14. && r[1] >= 0.5;
        } else if matches!(r[0] as u32, 3 | 5 | 14 | 21) && r[1] >= 0.28 {
            return None;
        } else if r[0] == 22. && r[1] >= 0.9 && r[6]-r[2] > w as f32/3. {
            if r[7] > end as f32 || r[2] < w as f32/2. && r[6] > w as f32/2. { return None; }
            if r[7]-r[3] >= (4*em) as f32 {
                prose[usize::from(r[2] >= w as f32/2.)] = true;
            }
        }
    }
    if !figure || !prose[0] || !prose[1] { return None; }

    // A hairline may divide the columns. Reject any other ink in the gap.
    let gap = left + em/3..right - em/3;
    let mut rule: Option<(usize, usize, usize)> = None;
    let mut height = 0;
    for y in 0..end {
        let pixels = &image.pixels[4*(y*w+gap.start)..4*(y*w+gap.end)];
        let mut xs = pixels.chunks_exact(4).enumerate().filter(|(_, p)| ink(p)).map(|(x, _)| x);
        if let Some(x) = xs.next() {
            let last = xs.next_back().unwrap_or(x);
            let (a, b, start) = *rule.get_or_insert((x, last, y));
            if y != start + height { return None; }
            height += 1;
            if x == 0 || last+1 == gap.len() || last-x > em/5 || a.abs_diff(x) > 1 || b.abs_diff(last) > 1 {
                return None;
            }
        }
    }
    if height > 0 && height < 4 * em { return None; }
    let mut out = Vec::new();
    for column in [0..gap.start, gap.end..w] {
        let blocks = super::bands(image, lines, column, 0..end, em);
        if !blocks.iter().any(|b| matches!(b, Block::Paragraph(_))) { return None; }
        let mut blocks = blocks.into_iter().peekable();
        if let (Some(Block::Paragraph(a)), Some(Block::Paragraph(b))) = (out.last_mut(), blocks.peek())
            && super::continues_paragraph(a, b)
        {
            a.append(b);
            blocks.next();
        }
        out.extend(blocks);
    }
    out.push(Block::Figure(0..w, end..h));
    Some(out)
}

// A frame can join every row on a page, leaving no initial paragraph
// to trigger detection. A margin label can also hide a frame's edge.
pub(super) fn frames(image: &Image, lines: &[Line]) -> Option<Vec<Block>> {
    let mut heights: Vec<_> = lines.iter().filter(|l| l.prose.is_some() && l.role == super::Role::Body)
        .map(|l| l.y.len()).collect();
    if heights.len() < 4 { return None; }
    heights.sort_unstable();
    let em = heights[heights.len()/2].clamp(4, 128);
    let blocks = super::bands(image, lines, 0..image.width as usize, 0..image.height as usize, em);
    (blocks.iter().all(|b| matches!(b, Block::Source(..))) && blocks.iter().any(|b|
        matches!(b, Block::Source(x, y) if interior(image, x, y, true).is_some()))).then_some(blocks)
}

fn interior(image: &Image, x: &Range<usize>, y: &Range<usize>, continuation: bool)
    -> Option<(Range<usize>, Range<usize>)>
{
    if x.len() < image.width as usize / 3 || x.len() < 32 || y.len() < 32 {
        return None;
    }
    let painted = |i, j| {
        let at = 4 * (j * image.width as usize + i);
        ink(&image.pixels[at..at + 4])
    };
    // Antialiasing can leave the outermost corner pixel unpainted.
    let row = |j| {
        let mut gaps = (x.start + 1..x.end - 1).filter(|&i| !painted(i, j));
        let Some(first) = gaps.next() else { return true };
        // Some publishers open the middle of the horizontal edge where
        // a box continues across a page break. Both sides must be solid.
        if !continuation { return false; }
        let last = gaps.next_back().unwrap_or(first);
        let gap = last - first + 1;
        gap >= x.len() / 12 && gap <= x.len() / 4
            && first.midpoint(last).abs_diff(x.start.midpoint(x.end)) <= 2
            && (first..=last).all(|i| !painted(i, j))
    };
    let column = |i| (y.start + 1..y.end - 1).all(|j| painted(i, j));
    let inside = |r: &Range<usize>, solid: &dyn Fn(usize) -> bool| {
        let a = r.clone().take(5).take_while(|&v| solid(v)).count();
        let b = r.clone().rev().take(5).take_while(|&v| solid(v)).count();
        (a > 0 && a < 5 && b > 0 && b < 5).then_some(r.start + a..r.end - b)
    };
    if let Some(across) = inside(x, &column) {
        // A slightly slanted rule can leave a partial outer scanline.
        // Still require a complete rule immediately inside it.
        let top = usize::from(!row(y.start));
        let bottom = usize::from(!row(y.end - 1));
        if let Some(down) = inside(&(y.start + top..y.end - bottom), &row) {
            // At most one additional edge pixel can be partially
            // covered by this same stroke. Never trim detached marks.
            let trim = |mut range: Range<usize>, orthogonal: &Range<usize>, horizontal: bool| {
                let touches = |i, edge| {
                    let at = |j, k| if horizontal { painted(k, j) } else { painted(j, k) };
                    orthogonal.clone().all(|k| !at(i, k) || at(edge, k))
                };
                if touches(range.start, range.start - 1) { range.start += 1; }
                if touches(range.end - 1, range.end) { range.end -= 1; }
                range
            };
            return Some((trim(across.clone(), &down, false), trim(down, &across, true)));
        }
    }
    // Rounded frames have a single continuous stroke at each edge.
    // Verify all four sides and an empty inner perimeter before trimming.
    let pad = (x.len().min(y.len()) / 20).min(x.len() / 40);
    if pad < 6 || !continuation { return None; }
    let across = x.start + pad..x.end - pad;
    let down = y.start + pad..y.end - pad;
    let edge = |mut pixels: Range<usize>, at: &dyn Fn(usize) -> bool| {
        let Some(first) = pixels.find(|&i| at(i)) else { return false };
        let last = pixels.rfind(|&i| at(i)).unwrap_or(first);
        last - first < 6 && (first..=last).all(at)
    };
    if !across.clone().all(|i| edge(y.start..down.start, &|j| painted(i,j))
        && edge(down.end..y.end, &|j| painted(i,j)))
        || !down.clone().all(|j| edge(x.start..across.start, &|i| painted(i,j))
            && edge(across.end..x.end, &|i| painted(i,j))) { return None; }
    Some((across, down))
}

type Region = (u32, Range<usize>, Range<usize>);

fn dense_column(lines: &[Line], x: &Range<usize>, y: &Range<usize>) -> bool {
    let mut previous = 0;
    let mut wide = 0;
    let mut count = 0;
    for line in lines.iter().filter(|l| !l.y.is_empty() && !l.x.is_empty()
        && x.contains(&l.x.start.midpoint(l.x.end)) && y.contains(&l.y.start.midpoint(l.y.end))) {
        if line.y.start.midpoint(line.y.end) <= previous { return false; }
        previous = line.y.end;
        count += 1;
        if line.x.start.abs_diff(x.start) < x.len() / 10 && line.x.len() > x.len() * 4 / 5
            && line.prose.as_ref().is_some_and(|p|
                p.text.split_whitespace().filter(|s| s.starts_with(char::is_alphabetic)).count() >= 6)
        {
            wide += 1;
        }
    }
    wide >= 6 && wide * 2 >= count
}

fn framed(
    image: &Image,
    lines: &[Line],
    x: &Range<usize>,
    y: &Range<usize>,
    protected: Option<&[&Region]>,
) -> Option<Vec<Block>> {
    use super::inline::{Kind, Layout};
    let (across, down) = interior(image, x, y, protected.is_some())?;
    let painted = |i, j| {
        let at = 4 * (j * image.width as usize + i);
        ink(&image.pixels[at..at + 4])
    };
    let mut body = lines.iter().filter(|l| across.contains(&l.x.start.midpoint(l.x.end))
        && down.contains(&l.y.start.midpoint(l.y.end)));
    let first = body.next()?;
    if protected.is_none() && (first.role != super::Role::Body
        || !first.prose.as_ref()?.parts.iter().any(|p| matches!(p.kind, Kind::Bold))
        || body.clone().count() < 2 || body.any(|l| l.role != super::Role::Body || l.prose.is_none()))
    {
        return None;
    }
    let em = first.y.len().clamp(4, 128);
    let pad = (em / 3).min(across.len().min(down.len()) / 4);
    if (0..pad).any(|d| {
        across.clone().any(|i| painted(i, down.start + d) || painted(i, down.end - 1 - d))
            || down.clone().any(|j| painted(across.start + d, j) || painted(across.end - 1 - d, j))
    }) {
        return None;
    }
    if let Some(regions) = protected {
        // Never read a table one row at a time. Snap its detector box
        // outwards to empty rows and keep all columns together. Do the
        // same for diagrams and display equations.
        let empty = |j| across.clone().all(|i| !painted(i, j));
        let mut spans = Vec::new();
        for (kind, _, range) in regions {
            let top = (down.start..=range.start.clamp(down.start, down.end - 1)).rev().find(|&j| empty(j))?;
            let bottom = (range.end.clamp(down.start, down.end - 1)..down.end).find(|&j| empty(j))?;
            if top < bottom { spans.push((top..bottom, *kind == 21)); }
        }
        spans.sort_by_key(|(r, _)| r.start);
        let mut result = Vec::new();
        let mut start = down.start;
        let mut spans = spans.into_iter().peekable();
        while let Some((mut span, mut table)) = spans.next() {
            while let Some((other, also)) = spans.next_if(|(r, _)| r.start <= span.end) {
                span.end = span.end.max(other.end);
                table |= also;
            }
            result.extend(super::bands(image, lines, across.clone(), start..span.start, em));
            start = span.end;
            result.push(if table { Block::Table(across.clone(), span) } else { Block::Source(across.clone(), span) });
        }
        result.extend(super::bands(image, lines, across, start..down.end, em));
        let mut prose = 0;
        for block in &mut result {
            if let Block::Paragraph(p) = block {
                p.layout.get_or_insert(Layout::Inset);
                prose += p.text.split_whitespace().count();
            }
        }
        // If a weakly identified column alternates prose with broad
        // unrecognised strips, keeping the frame preserves legibility.
        if regions.is_empty() {
            let strips = result.iter().filter_map(|b| match b {
                Block::Source(a, b) if a.len() * 2 >= x.len() => Some(b.len()),
                _ => None,
            });
            if strips.clone().count() >= 3 && strips.sum::<usize>() * 4 > y.len() { return None; }
        }
        return (prose >= 20).then_some(result);
    }
    let mut blocks = super::bands(image, lines, across, down, em);
    if blocks.len() < 2 { return None; }
    for block in &mut blocks {
        let Block::Paragraph(p) = block else { return None };
        if p.parts.iter().any(super::inline::Part::is_ink) { return None; }
        if p.layout.is_none() { p.layout = Some(Layout::Inset); }
    }
    Some(blocks)
}

// A ruled table may already be split into alternating text and image
// strips. Replace only the blocks between its two printed rules. Never
// rebuild the rest of the page, which can have columns or margin notes.
fn ruled_tables(image: &Image, blocks: &mut Vec<Block>, regions: &[Region]) {
    let (w, h) = (image.width as usize, image.height as usize);
    for (_, x, y) in regions.iter().filter(|(kind, x, _)| *kind == 21 && x.len() > w / 2) {
        let pad = (x.len() / 40).max(1);
        let rule = |edge: usize| {
            (edge.saturating_sub(pad)..(edge + pad).min(h))
                .filter(|&j| (x.start + pad..x.end - pad).all(|i| super::inline::painted(image, i, j)))
                .min_by_key(|j| j.abs_diff(edge))
        };
        let (Some(top), Some(bottom)) = (rule(y.start), rule(y.end)) else { continue };
        if bottom <= top + 2 * pad { continue; }
        let Some(first) = blocks.iter().position(|b| matches!(b, Block::Source(_, r) if r.contains(&top)
            && top - r.start < 5)) else { continue };
        let Some(last) = blocks.iter().position(|b| matches!(b, Block::Source(_, r) if r.contains(&bottom)
            && r.end - bottom <= 5)) else { continue };
        if first >= last { continue; }
        let Block::Source(_, a) = &blocks[first] else { continue };
        let Block::Source(_, b) = &blocks[last] else { continue };
        let down = a.start..b.end;
        let across = x.start.saturating_sub(pad)..(x.end + pad).min(w);
        if blocks[first..=last].iter().any(|b| match b {
            Block::Paragraph(_) => false,
            Block::Source(_, r) => r.start < down.start || r.end > down.end,
            _ => true,
        }) || down.clone().any(|j| (0..across.start).chain(across.end..w)
            .any(|i| super::inline::painted(image, i, j))) { continue; }
        blocks.splice(first..=last, [Block::Table(across, down)]);
    }
}

// Blank rows inside a diagram can detach an axis label or a key.
// Work back from a separately detected caption and require every
// intervening block to lie inside the same chart or illustration.
fn figures(blocks: &mut Vec<Block>, lines: &[Line], regions: &[Region]) {
    let start = |p: &super::Prose| {
        let offset = p.runs.first()?[2];
        lines.iter().position(|l| l.prose.as_ref().and_then(|p| p.runs.first()).is_some_and(|r| r[2] == offset))
    };
    let label = |p: &super::Prose| {
        if p.layout.is_some() || p.parts.iter().any(super::inline::Part::is_ink) { return None; }
        let i = start(p)?;
        let a = &lines[i];
        if a.prose.as_ref()?.runs == p.runs {
            return Some((a.x.clone(), a.y.clone()));
        }
        let b = lines.get(i + 1)?;
        let mut both = a.prose.clone()?;
        both.append(b.prose.as_ref()?);
        (both.runs == p.runs && b.y.start >= a.y.end && b.y.start - a.y.end <= a.y.len())
            .then(|| (a.x.start.min(b.x.start)..a.x.end.max(b.x.end), a.y.start..b.y.end))
    };
    for (_, cx, cy) in regions.iter().filter(|r| r.0 == 7) {
        let Some(end) = blocks.iter().position(|b| matches!(b, Block::Paragraph(p)
            if start(p).map(|i| &lines[i]).is_some_and(|l| cy.contains(&l.y.start.midpoint(l.y.end))
                && l.y.start <= cy.start + l.y.len() / 2
                && cx.contains(&l.x.start.midpoint(l.x.end))))) else { continue };
        let Some((_, x, y)) = regions.iter().filter(|(kind, x, y)| matches!(kind, 3 | 14)
            && y.end.abs_diff(cy.start) <= cy.len() && y.len() >= 3 * cy.len()
            && x.start < cx.end && x.end > cx.start).max_by_key(|r| r.2.len()) else { continue };
        // A caption can itself begin with a formula strip. Require
        // the first row to be readable before gathering the figure.
        let pad = cy.len();
        let inside = |a: &Range<usize>, b: &Range<usize>| {
            a.start + pad >= x.start && a.end <= x.end + pad
                && b.start + pad >= y.start && b.end <= y.end + pad
                && b.end <= cy.start + pad / 8
        };
        let mut first = end;
        let mut image = false;
        let mut across = x.end..x.start;
        let mut down = y.end..y.start;
        while first > 0 {
            let (a, b) = match &blocks[first - 1] {
                Block::Source(a, b) if inside(a, b) => {
                    image = true;
                    (a.clone(), b.clone())
                }
                Block::Paragraph(p) => {
                    let Some(pair) = label(p).filter(|(a, b)| inside(a, b) && a.len() * 4 < x.len() * 3)
                        else { break };
                    pair
                }
                _ => break,
            };
            across.start = across.start.min(a.start);
            across.end = across.end.max(a.end);
            down.start = down.start.min(b.start);
            down.end = down.end.max(b.end);
            first -= 1;
        }
        if image && down.start.abs_diff(y.start) <= cy.len() && down.end.abs_diff(y.end) <= cy.len() {
            blocks.splice(first..end, [Block::Figure(across, down)]);
        }
    }
}

// Two independently captioned columns can have a shared PDF baseline.
// Split only a printed caption band, along a verified blank gutter.
fn separate_captions(image: &Image, blocks: &mut Vec<Block>, regions: &[Region]) {
    let captions: Vec<_> = regions.iter().filter(|r| r.0 == 7).collect();
    if captions.len() < 2 { return; }
    for i in (0..blocks.len()).rev() {
        let Block::Source(x, y) = &blocks[i] else { continue };
        let mut inside = captions.iter().filter(|(_, a, b)| x.contains(&a.start.midpoint(a.end))
            && y.contains(&b.start.midpoint(b.end)) && b.start <= y.start && y.end <= b.end);
        let (Some(a), Some(b), None) = (inside.next(),inside.next(),inside.next()) else { continue };
        let (l,r) = if a.1.start < b.1.start { (&a.1,&b.1) } else { (&b.1,&a.1) };
        if l.end >= r.start { continue; }
        let split = l.end.midpoint(r.start);
        if y.clone().any(|j| (split-1..=split+1).any(|k| super::inline::painted(image,k,j))) { continue; }
        let pair = [Block::Source(x.start..split,y.clone()),Block::Source(split..x.end,y.clone())];
        blocks.splice(i..=i, pair);
    }
}

// A float at the top of the second column belongs beside the body,
// never between the two halves of the same sentence. Keep its caption
// and any adjacent notes in their existing order before the paragraph.
fn join_around_float(blocks: &mut Vec<Block>, lines: &[Line], rows: &[[f32; 10]], width: usize) {
    let mid = width/2;
    let right = |r: &&[f32; 10]| r[2] >= mid as f32 && r[1] >= 0.8;
    let Some(top) = rows.iter().filter(right)
        .filter(|r| r[0] == 22. && r[6]-r[2] > width as f32/4.)
        .map(|r| r[3] as usize).min() else { return };
    let above = |kind| rows.iter().filter(right).any(|r| r[0] == kind && (r[7] as usize) <= top);
    if !above(7.) || !(above(14.) || above(3.) || above(21.)) { return; }
    let first = |p: &super::Prose| {
        let offset = p.runs.first()?[2];
        lines.iter().find(|l| l.prose.as_ref().and_then(|p| p.runs.first()).is_some_and(|r| r[2] == offset))
    };
    let Some(end) = blocks.iter().position(|b| matches!(b, Block::Paragraph(p)
        if first(p).is_some_and(|l| l.x.start >= mid && l.y.start.abs_diff(top) < l.y.len()/2)))
        else { return; };
    let mut float = false;
    for i in (0..end).rev() {
        match &blocks[i] {
            Block::Note(_) => continue,
            Block::Table(x, y) | Block::Figure(x, y) | Block::Source(x, y) => {
                if x.start >= mid && y.end <= top { float = true; }
                else if x.end > mid || y.len() > 4 { return; }
            }
            Block::Paragraph(p) => {
                let Some(l) = first(p) else { return };
                if l.x.start >= mid && l.y.end <= top { continue; }
                let Block::Paragraph(q) = &blocks[end] else { return };
                let year = p.text.ends_with(',') && p.text.rsplit_once('(').is_some_and(|(_, s)| !s.contains(')'))
                    && q.text.as_bytes().get(..5).is_some_and(|b| b[..4].iter().all(u8::is_ascii_digit) && b[4] == b')');
                // If the left block continues earlier text, keep that
                // connection and place the float after the joined paragraph.
                let move_before = !super::goes_on(&p.text);
                if !float || l.x.end > mid || !move_before && super::is_cut(&q.text)
                    || !(super::continues_paragraph(p, q) || year) { return; }
                // A name or acronym can start a block mid-sentence after
                // a printed formula. Move past the entire detected paragraph,
                // including any strips that have no text of their own.
                let inside = |r: &[f32; 10], x: &Range<usize>, y: &Range<usize>| {
                    (r[2]..r[6]).contains(&(x.start.midpoint(x.end) as f32))
                        && (r[3]..r[7]).contains(&(y.start.midpoint(y.end) as f32))
                };
                let mut start = i;
                if move_before && let Some(row) = rows.iter().find(|r| r[0] == 22. && r[1] >= 0.8
                    && r[6] <= mid as f32 && inside(r, &l.x, &l.y))
                {
                    while start > 0 {
                        let (x, y) = match &blocks[start - 1] {
                            Block::Source(x, y) => (x, y),
                            Block::Paragraph(p) => {
                                let Some(line) = first(p) else { break };
                                (&line.x, &line.y)
                            }
                            _ => break,
                        };
                        if x.end > mid || y.start >= l.y.start || !inside(row, x, y) { break; }
                        start -= 1;
                    }
                }
                let Block::Paragraph(tail) = blocks.remove(end) else { unreachable!() };
                let Block::Paragraph(head) = &mut blocks[i] else { unreachable!() };
                head.append(&tail);
                if move_before { blocks[start..end].rotate_right(end - i - 1); }
                return;
            }
        }
    }
}

pub(super) fn split(
    image: &Image,
    blocks: Vec<Block>,
    rows: &[[f32; 10]],
    lines: &[Line],
) -> Vec<Block> {
    let mut regions = Vec::new();
    let retry = blocks.iter().all(|b| matches!(b, Block::Source(..)))
        && rows.iter().any(|row| row[0] as u32 == 22 && row[1] >= 0.5);
    for row in rows {
        let kind = row[0] as u32;
        if !matches!(kind, 3 | 5 | 7 | 14 | 21) || row[1] < if kind == 5 { 0.28 } else { 0.47 } {
            continue;
        }
        let extent = |k: usize, limit: usize| {
            let v = [0, 2, 4, 6].map(|j| (row[j + k].round() as usize).min(limit));
            *v.iter().min().unwrap()..*v.iter().max().unwrap()
        };
        let x = extent(2, image.width as usize);
        let y = extent(3, image.height as usize);
        if !x.is_empty() && !y.is_empty() {
            regions.push((kind, x, y));
        }
    }
    let mut result = Vec::new();
    let mut blocks = blocks;
    if !retry { ruled_tables(image, &mut blocks, &regions); }
    for block in blocks {
        let Block::Source(x, y) = &block else {
            result.push(block);
            continue;
        };
        let ink_at = |j: usize, span: &Range<usize>| {
            let offset = j * image.width as usize;
            image.pixels[4 * (offset + span.start)..4 * (offset + span.end)]
                .chunks_exact(4)
                .any(ink)
        };
        let relevant = regions
            .iter()
            .filter(|(kind, a, b)| {
                *kind != 7 && a.start < x.end && a.end > x.start && b.start < y.end && b.end > y.start
            })
            .collect::<Vec<_>>();
        let prose = rows.iter().any(|r| r[0] as u32 == 22 && r[1] >= 0.5
            && x.contains(&((r[2].midpoint(r[6])) as usize))
            && y.contains(&((r[3].midpoint(r[7])) as usize))
            && (r[6] - r[2]).abs() > x.len() as f32 * 0.5);
        // A detector can mistake the frame itself for a table. Only
        // override the outer box for a dense single column. Interior
        // rows still go through normal ink and text matching.
        let outer = matches!(&relevant[..], [(21, a, b)]
            if a.start.abs_diff(x.start) + a.end.abs_diff(x.end) < x.len() / 10
                && b.start.abs_diff(y.start) + b.end.abs_diff(y.end) < y.len() / 10);
        if !prose && (outer || relevant.is_empty()) && y.len() > image.height as usize / 6
            && dense_column(lines, x, y)
            && let Some(text) = framed(image, lines, x, y, Some(&[]))
        {
            result.extend(text);
            continue;
        }
        if (relevant.is_empty() || retry || prose && relevant.iter().all(|(_, a, b)|
            a.start > x.start && a.end < x.end && b.start > y.start && b.end < y.end))
            && let Some(text) = framed(image, lines, x, y, prose.then_some(&relevant))
        {
            result.extend(text);
            continue;
        }
        if relevant.is_empty() || retry {
            result.push(block);
            continue;
        }
        // Blank rows can separate a mark from its letter. Count only ink
        // inside the same line, not its padding or a neighboring column.
        let printed = lines
            .iter()
            .filter_map(|line| {
                let span = x.start.max(line.x.start)..x.end.min(line.x.end);
                if span.is_empty() {
                    return None;
                }
                let rows = y.start.max(line.y.start)..y.end.min(line.y.end);
                let mut painted = rows.filter(|&j| ink_at(j, &span));
                Some(painted.next()?..=painted.next_back()?)
            })
            .collect::<Vec<_>>();
        let mut cuts = vec![y.start, y.end];
        for (kind, _, box_y) in &relevant {
            // A right-aligned equation number can extend past the detector
            // box. The entire height of the display still belongs together.
            if *kind == 5 && box_y.start <= y.start && y.end <= box_y.end
            {
                continue;
            }
            let radius = (box_y.len() / 4).clamp(6, 25);
            for edge in [box_y.start, box_y.end] {
                let lo = edge.saturating_sub(radius).max(y.start + 1);
                let hi = (edge + radius + 1).min(y.end);
                if let Some(j) = (lo..hi)
                    .filter(|&j| {
                        !printed.iter().any(|r| r.contains(&j))
                            && !ink_at(j, x)
                            && !ink_at(j - 1, x)
                            && !relevant
                                .iter()
                                .any(|(kind, _, r)| if *kind == 5 {
                                    r.start < j && j < r.end
                                } else {
                                    r.start + radius < j && j + radius < r.end
                                })
                    })
                    .min_by_key(|j| j.abs_diff(edge))
                {
                    cuts.push(j);
                }
            }
        }
        if cuts.len() == 2 {
            result.push(block);
            continue;
        }
        cuts.sort_unstable();
        cuts.dedup();
        for pair in cuts.windows(2) {
            let mut left = x.end;
            let mut right = x.start;
            let mut top = pair[1];
            let mut bottom = pair[0];
            for j in pair[0]..pair[1] {
                let offset = j * image.width as usize;
                let row =
                    || image.pixels[4 * (offset + x.start)..4 * (offset + x.end)].chunks_exact(4);
                if let Some(i) = row().position(ink) {
                    left = left.min(x.start + i);
                    right = right.max(x.start + row().rposition(ink).unwrap() + 1);
                    top = top.min(j);
                    bottom = j + 1;
                }
            }
            if left < right && top < bottom {
                result.push(Block::Source(left..right, top..bottom));
            }
        }
    }
    separate_captions(image, &mut result, &regions);
    figures(&mut result, lines, &regions);
    join_around_float(&mut result, lines, rows, image.width as usize);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detector_edges_cannot_cut_through_printed_ink() {
        let mut image = Image {
            width: 20,
            height: 40,
            opaque: true,
            pixels: vec![255; 20 * 40 * 4],
        };
        for y in (2..12).chain(20..36) {
            image.pixels[(y * 20 + 6) * 4] = 0;
        }
        let block = || Block::Source(2..15, 2..36);
        let row = [5., 0.9, 4., 1., 12., 1., 12., 10., 4., 10.];
        assert!(!needed(&[Block::Source(0..20, 0..40)], &image));
        assert!(needed(&[block()], &image));
        assert_eq!(split(&image, vec![block()], &[], &[]).len(), 1);
        let enclosing = [5., 0.97, 1., 1., 16., 1., 16., 37., 1., 37.];
        for y in 6..10 { image.pixels[(y * 20 + 6) * 4] = 255; }
        assert_eq!(split(&image, vec![block()], &[enclosing], &[]).len(), 1);
        // An equation tag outside the detected formula cannot detach its limits.
        let numbered = [5., 0.97, 4., 1., 9., 1., 9., 37., 4., 37.];
        image.pixels[(21 * 20 + 14) * 4] = 0;
        assert_eq!(split(&image, vec![block()], &[numbered], &[]).len(), 1);
        image.pixels[(21 * 20 + 14) * 4] = 255;
        for y in 6..10 { image.pixels[(y * 20 + 6) * 4] = 0; }
        let parts = split(&image, vec![block()], &[row], &[]);
        assert_eq!(parts.len(), 2);
        for y in (2..12).chain(20..36) {
            assert_eq!(
                parts
                    .iter()
                    .filter(|part| matches!(part,
                        Block::Source(x, rows) if x.contains(&6) && rows.contains(&y)
                    ))
                    .count(),
                1
            );
        }
        // Dots and accents can leave blank rows inside one printed line.
        // A line in a different column must not suppress a genuine split.
        let mut line = Line {
            role: super::super::Role::Body,
            x: 16..20,
            y: 2..36,
            prose: None,
            dots: vec![],
        };
        assert_eq!(
            split(&image, vec![block()], &[row], std::slice::from_ref(&line)).len(),
            2
        );
        line.x = 4..9;
        assert_eq!(
            split(&image, vec![block()], &[row], std::slice::from_ref(&line)).len(),
            1
        );
        // The line box extends into the gap, but the ink below is off to the right.
        for y in 20..36 {
            image.pixels[(y * 20 + 6) * 4] = 255;
            image.pixels[(y * 20 + 12) * 4] = 0;
        }
        assert_eq!(split(&image, vec![block()], &[row], &[line]).len(), 2);
        // A connected stroke crosses the proposed cut. Preserve the entire region.
        for y in 12..20 {
            image.pixels[(y * 20 + 6) * 4] = 0;
        }
        assert_eq!(split(&image, vec![block()], &[row], &[]).len(), 1);
    }
}
