//! Where a reading ruler goes: over so many lines, then the next so many, and on to the next
//! column. After Readest's app/reader/utils/readingRuler.ts.

use crate::section::Rect;

/// A column of text, and where its lines begin and end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Column {
    pub left: f32,
    pub right: f32,
    pub lines: Vec<(f32, f32)>,
}

/// So high is a line where there are none to go by, in a PDF.
pub const FIXED_LINE: f32 = 28.0;

/// The lines that these boxes of text are in. Boxes far higher than the others are no lines.
pub fn column(rects: &[Rect], height: f32) -> Option<Column> {
    let mut valid: Vec<&Rect> = rects.iter().filter(|r| r.width > 0.0 && r.height > 0.0).collect();
    if valid.len() >= 3 {
        let mut heights: Vec<f32> = valid.iter().map(|r| r.height).collect();
        heights.sort_by(f32::total_cmp);
        let most = heights[heights.len() / 2] * 1.8;
        valid.retain(|r| r.height <= most);
    }
    let (left, right) = valid.iter().fold((f32::MAX, f32::MIN), |(l, r), b| (l.min(b.x), r.max(b.x + b.width)));
    let mut spans: Vec<(f32, f32)> = valid.iter().map(|r| (r.y, r.y + r.height)).collect();
    spans.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut lines: Vec<(f32, f32)> = Vec::new();
    for s in spans {
        match lines.last_mut() {
            Some(l) if l.1.min(s.1) - l.0.max(s.0) > 0.5 * (l.1 - l.0).min(s.1 - s.0) => *l = (l.0.min(s.0), l.1.max(s.1)),
            _ => lines.push(s),
        }
    }
    // Of a line cut by the page's edge half has to be there.
    lines.retain(|l| l.1.min(height) - l.0.max(0.0) >= 0.5 * (l.1 - l.0));
    (!lines.is_empty()).then_some(Column { left, right, lines })
}

/// The next so many lines after a block, or before it.
fn snap(block: (f32, f32), count: usize, on: bool, lines: &[(f32, f32)]) -> Option<(f32, f32)> {
    let mut heights: Vec<f32> = lines.iter().map(|l| l.1 - l.0).collect();
    heights.sort_by(f32::total_cmp);
    let near = heights.get(heights.len() / 2)? * 0.3;
    let count = count.max(1);
    let (first, last) = if on {
        let first = lines.iter().position(|l| l.0 >= block.1 - near)?;
        (first, (first + count - 1).min(lines.len() - 1))
    } else {
        let last = lines.iter().rposition(|l| l.1 <= block.0 + near)?;
        ((last + 1).saturating_sub(count), last)
    };
    Some((lines[first].0, lines[last].1))
}

/// The next block, in this column or the next that has one. None at the end of the page.
pub fn next(at: usize, block: (f32, f32), count: usize, on: bool, columns: &[Column]) -> Option<(usize, (f32, f32))> {
    let at = at.min(columns.len().checked_sub(1)?);
    if let Some(found) = snap(block, count, on, &columns[at].lines) {
        return Some((at, found));
    }
    let (edge, mut others): (f32, Box<dyn Iterator<Item = usize>>) = if on { (f32::MIN, Box::new(at + 1..columns.len())) } else { (f32::MAX, Box::new((0..at).rev())) };
    others.find_map(|i| snap((edge, edge), count, on, &columns[i].lines).map(|b| (i, b)))
}

/// The first block of a page, or its last.
pub fn end(count: usize, on: bool, columns: &[Column]) -> Option<(usize, (f32, f32))> {
    if on { next(0, (f32::MIN, f32::MIN), count, true, columns) } else { next(usize::MAX, (f32::MAX, f32::MAX), count, false, columns) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_goes_over_lines_and_columns() {
        let line = |x: f32, y: f32| Rect { x, y, width: 100.0, height: 20.0 };
        // Two boxes in one line; a picture's box; a line cut off.
        let one = column(&[line(0.0, 0.0), Rect { height: 18.0, ..line(100.0, 1.0) }, line(0.0, 30.0), line(0.0, 60.0), Rect { height: 200.0, ..line(0.0, 0.0) }, line(0.0, 95.0)], 100.0).unwrap();
        assert_eq!((one.left, one.right, one.lines.len()), (0.0, 200.0, 3));
        let two = column(&[line(300.0, 0.0)], 100.0).unwrap();
        let all = [one, two];
        let first = end(2, true, &all).unwrap();
        assert_eq!(first, (0, (0.0, 50.0)));
        let second = next(0, first.1, 2, true, &all).unwrap();
        assert_eq!(second, (0, (60.0, 80.0)));
        let third = next(0, second.1, 2, true, &all).unwrap();
        assert_eq!(third, (1, (0.0, 20.0)));
        assert_eq!(next(1, third.1, 2, true, &all), None);
        assert_eq!(next(1, third.1, 2, false, &all), Some((0, (30.0, 80.0))));
        assert_eq!(end(1, false, &all), Some((1, (0.0, 20.0))));
    }
}
