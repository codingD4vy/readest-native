//! Split source images only along blank rows near detector boundaries.
use super::{Block, Image, Line, ink};
use std::ops::Range;

pub(super) fn needed(blocks: &[Block], image: &Image) -> bool {
    !matches!(blocks,[Block::Source(x,y)] if x.len()==image.width as usize && y.len()==image.height as usize)
        && blocks.iter().any(|b| matches!(b, Block::Source(..)))
}

pub(super) fn split(
    image: &Image,
    blocks: Vec<Block>,
    rows: &[[f32; 10]],
    lines: &[Line],
) -> Vec<Block> {
    let mut regions = Vec::new();
    for row in rows {
        let kind = row[0] as u32;
        if !matches!(kind, 3 | 5 | 14 | 21) || row[1] < if kind == 5 { 0.28 } else { 0.47 } {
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
            .filter(|(_, a, b)| {
                a.start < x.end && a.end > x.start && b.start < y.end && b.end > y.start
            })
            .collect::<Vec<_>>();
        if relevant.is_empty() {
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
        for (_, _, box_y) in &relevant {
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
                                .any(|(_, _, r)| r.start + radius < j && j + radius < r.end)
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
