use super::{Block, HashMap, Image, Math, Prose, Range, Text, escape, ink, inline, plain};
use super::super::Point;

// A preserved list item or proof line can still share the prose margin.
// Require multiple long lines at that edge and actual text there. This
// leaves centered displays, figures, and multi-column pages alone.
pub(super) fn at_margin(text: &Text, scale: f32, x: &Range<usize>, y: &Range<usize>, width: f32) -> bool {
    let scale = f64::from(scale);
    let left = x.start as f64 / scale;
    let width = f64::from(width);
    if left > width * 0.25 || text.pieces.len() > 10_000 { return false; }
    let layout = text.layout();
    let mut aligned = 0;
    let mut starts_here = false;
    for line in &layout.lines {
        let r = line.frame;
        let em = r.height();
        if em <= 0. || em > width * 0.06 { continue; }
        if r.width() > width * 0.6 && (-0.35 * em..1.45 * em).contains(&(left - r.x0)) {
            aligned += 1;
        }
        if (left - r.x0).abs() < em / 3. && y.contains(&((r.center().y * scale) as usize))
            && (y.len() as f64) < 8. * em * scale
            && line.runs.iter().any(|&j| {
                let run = &layout.runs[j];
                !run.angled && !text.pieces[run.piece].invisible
                    && text.content[run.text.clone()].chars().any(char::is_alphabetic)
            })
        {
            starts_here = true;
        }
        if aligned >= 3 && starts_here { return true; }
    }
    false
}

// A section number can sit a full em away from its title. Chapter
// openers can share a strip with a graphic. Only recover printed words
// that agree with a bookmark pointing to this very page.
pub(super) fn matches_title(text: &str, titles: &[&str]) -> bool {
    titles.iter().any(|title| {
        title.split_whitespace().map(|w| w.trim_end_matches(':'))
            .eq(text.split_whitespace().map(|w| w.trim_end_matches(':')))
    })
}

pub(super) fn headings(
    blocks: &mut Vec<Block>, titles: &[&str], page: usize, text: &Text, image: &Image, scale: f64,
) {
    let px = |x: f64| (x * scale).round() as usize;
    for i in (0..blocks.len()).rev() {
        let Block::Source(x, y) = &blocks[i] else { continue };
        let inside = |p: Point| x.contains(&px(p.x)) && y.contains(&px(p.y));
        let runs = text.layout().runs.iter().filter(|r| inside(r.frame.center()));
        let mut p = Prose { layout: Some(inline::Layout::Heading), ..Default::default() };
        let mut right = 0;
        for run in runs {
            let piece = &text.pieces[run.piece];
            let face = text.reflow_face(piece);
            if piece.invisible || run.angled || face.math || !face.bold {
                p.text.clear();
                break;
            }
            let raw = &text.content[run.text.clone()];
            let word = raw.trim();
            if word.is_empty() { continue }
            if p.text.is_empty() {
                p.first = (run.frame.x0, piece.size);
            } else {
                p.text.push(' ');
            }
            p.last = (run.frame.x0, piece.size);
            let start = run.text.start + raw.len() - raw.trim_start().len();
            p.runs.push([p.text.len(), page, start, word.len()]);
            p.text.push_str(word);
            right = right.max(px(run.frame.x1));
        }
        if !plain(&p.text, Math::Original) || text.protected.iter().copied().any(inside) {
            continue;
        }
        let mut end = i;
        if !matches_title(&p.text, titles) {
            // A wrapped final line may already have reflowed on its own.
            let Some(Block::Paragraph(next)) = blocks.get(i + 1) else { continue };
            if next.parts.iter().any(inline::Part::is_ink) || next.runs.iter().any(|r| r[1] != page) {
                continue;
            }
            p.append(next);
            if !matches_title(&p.text, titles) { continue }
            end += 1;
        }
        // Preserve a separate right-hand graphic only across a blank gutter.
        let em = px(p.first.1).max(1);
        if x.start.abs_diff(px(p.first.0)) > em / 3 || y.len() > 4 * em { continue }
        let mut extra = None;
        if x.end > right + em / 3 {
            let Some(left) = (right + em / 3..x.end).find(|&col| y.clone().any(|row| {
                let at = (row * image.width as usize + col) * 4;
                ink(&image.pixels[at..at + 4])
            })) else { continue };
            if left < right + em { continue }
            extra = Some(Block::Source(left..x.end, y.clone()));
        }
        blocks.splice(i..=end, std::iter::once(Block::Paragraph(p)).chain(extra));
    }
}

// Trust a column break in the PDF's text stream only if both sides have
// several lines and the entire gutter is clear. Row-major tables, captions
// and a line spanning the columns keep their existing geometric order.
fn column_break(mut rows: Vec<(usize, kurbo::Rect)>) -> Option<usize> {
    if rows.len() < 4 { return None }
    rows.sort_unstable_by_key(|r| r.0);
    let at = rows.windows(2).position(|w| {
        let (a, b) = (w[0].1, w[1].1);
        a.y0 > b.y1 && a.x1 < b.x0
    })? + 1;
    let (left, right) = rows.split_at(at);
    if left.len() < 2 || right.len() < 2 { return None }
    let bounds = |lines: &[(usize, kurbo::Rect)]| {
        lines.iter().map(|r| r.1).reduce(|a, b| a.union(b)).unwrap()
    };
    let (a, b) = (bounds(left), bounds(right));
    (a.x1 < b.x0 && a.y0 < b.y1 && b.y0 < a.y1).then_some(right[0].0)
}

// A single printed row can be split at an inline formula. Trust the
// original stream only when the row fragments advance across the page
// and the next baseline is below them. A jump back up suggests columns.
fn prose_order(rows: &[(usize, f32, f32, f32, f32)]) -> Option<Vec<usize>> {
    let mut indices: Vec<_> = (0..rows.len()).collect();
    indices.sort_by_key(|&i| rows[i].0);
    let mut split = false;
    for pair in indices.windows(2) {
        let (_, _, right, y, em) = rows[pair[0]];
        let (_, left, _, top, size) = rows[pair[1]];
        if (size-em).abs() > em * 0.2 || top < y - em * 0.3 { return None; }
        if top < y + em * 0.45 {
            if left < right - em * 0.2 { return None; }
            split = true;
        }
    }
    split.then_some(indices)
}

#[test]
fn inline_gaps_do_not_create_columns_in_printed_prose() {
    let mut rows = [(21, 50., 80., 0., 10.), (0, 0., 40., 0., 10.),
                    (35, 0., 40., 12., 10.), (50, 50., 90., 12., 10.)];
    assert_eq!(prose_order(&rows), Some(vec![1,0,2,3]));
    rows[0].0 = 43;
    assert!(prose_order(&rows).is_none());
    rows[0].0 = 21;
    rows[0].1 = 30.;
    assert!(prose_order(&rows).is_none());
}

// Derive the selectable layer from native PDF ranges even on a saved page.
// Group by the PDF's baseline layout before looking at individual words.
pub(super) fn layer(
    text: &Text,
    page: usize,
    id: usize,
    scale: f32,
    x: &Range<usize>,
    y: &Range<usize>,
    used: &mut Vec<Range<usize>>,
    faces: &std::cell::OnceCell<std::collections::HashSet<u64>>,
    high: bool,
    tail: bool,
) -> String {
    if text.pieces.len() > 10_000 || text.content.len() > 1 << 20 {
        return String::new();
    }
    let mut spans: Vec<super::Span> = Vec::new();
    let mut boxes: Vec<(usize, usize, [f32; 4])> = Vec::new();
    let mut body = String::new();
    let layout = text.layout();
    // A font must provide several distinct prose words on the page. Single-letter
    // variables and short operator names do not establish a body font.
    let faces = faces.get_or_init(|| {
        let mut samples = HashMap::<u64, std::collections::HashSet<&str>>::new();
        for run in &layout.runs {
            let p = &text.pieces[run.piece];
            if p.invisible || run.angled {
                continue;
            }
            if let Some(face) = p.face {
                for s in text.content[run.text.clone()].split(|c: char| !c.is_alphabetic()) {
                    if s.chars().filter(|c| c.is_lowercase()).count() >= 4 {
                        samples.entry(face).or_default().insert(s);
                    }
                }
            }
        }
        samples
            .into_iter()
            .filter_map(|(f, v)| (v.len() >= 2).then_some(f))
            .collect()
    });
    let mut rows = layout
        .lines
        .iter()
        .filter(|l| {
            l.frame.y0 * (scale as f64) < (y.end as f64)
                && l.frame.y1 * (scale as f64) > y.start as f64
        })
        .collect::<Vec<_>>();
    rows.sort_by(|a, b| a.frame.y0.total_cmp(&b.frame.y0));
    let mut projected = Vec::new();
    let mut reading = Vec::new();
    let mut tilted_mark = false;
    for line in rows {
        let mut weights = HashMap::new();
        let mut candidates = Vec::new();
        for &key in &line.runs {
            let run = &layout.runs[key];
            let source = &text.pieces[run.piece];
            let [across, down, ..] = source.place.as_coeffs();
            if source.invisible {
                continue;
            }
            if run.angled || across <= 0. || down.abs() > 0.1 * across {
                // A lone tilted symbol has no reading order. Keep it in the image.
                // A rotated label (even one split across runs) can bridge several
                // lines, so leave that region entirely in print.
                let frame = run.frame;
                let s = f64::from(scale);
                if frame.x0 * s < x.end as f64
                    && frame.x1 * s > x.start as f64
                    && frame.y0 * s < y.end as f64
                    && frame.y1 * s > y.start as f64
                {
                    if tilted_mark
                        || text.content[run.text.clone()]
                            .trim()
                            .chars()
                            .nth(1)
                            .is_some()
                    {
                        return String::new();
                    }
                    tilted_mark = true;
                }
                continue;
            }
            let mut at = run.text.start;
            for piece in text.content[run.text.clone()].split_whitespace() {
                let start = at + text.content[at..run.text.end].find(piece).unwrap();
                at = start + piece.len();
                if used.iter().any(|r| start < r.end && at > r.start) {
                    continue;
                }
                let range = start..at;
                let rects = text.rects(&range);
                let [r] = rects.as_slice() else { continue };
                let l = (r.x * scale - x.start as f32) / x.len() as f32;
                let t = (r.y * scale - y.start as f32) / y.len() as f32;
                let w = r.width * scale / x.len() as f32;
                let h = r.height * scale / y.len() as f32;
                if !(0.0..1.).contains(&(l + w * 0.5)) || !(0.0..1.).contains(&(t + h * 0.5)) {
                    continue;
                }
                let box_ = [l.max(0.), t.max(0.), (l + w).min(1.), (t + h).min(1.)];
                let simple = piece
                    .chars()
                    .all(|c| c.is_alphabetic() || "'-.,;:?!()’‘“”–—".contains(c));
                let letters = piece.chars().filter(|c| c.is_alphabetic()).count();
                let regular = text.pieces[run.piece]
                    .face
                    .is_some_and(|face| faces.contains(&face));
                let reliable = regular && simple && (letters >= 2 || piece == "a" || piece == "I");
                let face = text.pieces[run.piece].face;
                if reliable && letters >= 3 {
                    *weights.entry(face).or_insert(0usize) += letters;
                }
                candidates.push((
                    box_,
                    range,
                    piece,
                    reliable,
                    letters,
                    face,
                    text.pieces[run.piece].size,
                ));
            }
        }
        let main = weights
            .into_iter()
            .max_by_key(|(key, n)| (*n, *key))
            .map(|(face, _)| face);
        // Don't read subscript labels or isolated codes from a second typeface.
        let mut sizes = candidates
            .iter()
            .filter(|v| v.3 && v.4 >= 3)
            .map(|v| v.6)
            .collect::<Vec<_>>();
        if sizes.is_empty() {
            continue;
        }
        sizes.sort_by(f64::total_cmp);
        let unit = sizes[sizes.len() / 2];
        for c in &mut candidates {
            c.3 &= c.6 >= 0.84 * unit && (c.4 >= 4 || Some(c.5) == main);
        }
        // Avoid reading diagrams and equations as lists of labels.
        // A short continuation can end in a printed expression. Retain
        // the leading prose word without making the formula speakable.
        let continuation = tail && candidates.first().is_some_and(|c| c.3 && c.4 >= 5
            && c.2.starts_with(char::is_lowercase) && c.0[0] < 0.1)
            && candidates.iter().any(|c| !c.3);
        if !continuation && (!candidates.iter().any(|c| c.3 && c.4 >= 4)
            || candidates.iter().filter(|c| c.3 && c.4 >= 3).count() < 2
            || candidates.iter().filter(|c| c.3).count() < 3)
        {
            continue;
        }
        candidates.sort_by(|a, b| a.0[0].total_cmp(&b.0[0]));
        // When a printed row has two disconnected labels, leave its order
        // unresolved rather than interleaving adjacent columns in speech.
        if candidates.windows(2).any(|w| {
            let (a, b) = (w[0].0, w[1].0);
            (b[0] - a[2]) * x.len() as f32 > 2.0 * (a[3] - a[1]).max(b[3] - b[1]) * y.len() as f32
        }) {
            continue;
        }
        reading.push((candidates[0].1.start, line.frame));
        let first = candidates[0].0;
        let em = unit as f32 * scale;
        projected.push((
            first[0] * x.len() as f32,
            first[1] * y.len() as f32,
            em,
            candidates,
        ));
    }
    // A formula or paragraph indent can split a column into several groups.
    // Keep each group intact and avoid trusting file offsets on repaired pages.
    if layout.sorted.is_none() && let Some(start) = column_break(reading) {
        projected.sort_by_key(|(_, _, _, words)| words[0].1.start >= start);
    }
    // Labels in a multi-column illustration can share baselines. Continue an
    // existing text column before moving across to the next caption.
    let mut columns = Vec::<(f32, f32, f32, Vec<usize>)>::new();
    for (i, &(left, top, em, _)) in projected.iter().enumerate() {
        if let Some(col) = columns.iter_mut().rev().find(|(x, y, h, _)| {
            (x - left).abs() < 0.8 * em
                && (h - em).abs() < 0.12 * em
                && (0.55 * em..1.8 * em).contains(&(top - y))
        }) {
            col.1 = top;
            col.3.push(i);
        } else {
            columns.push((left, top, em, vec![i]));
        }
    }
    if high && projected.len() > 1 {
        let positions = projected.iter().map(|(_, _, em, words)| {
            // Subscripts and operators can extend above or below the baseline.
            let mut prose = words.iter().filter(|w| w.3);
            let first = prose.next().unwrap();
            let last = prose.next_back().unwrap_or(first);
            (first.1.start, first.0[0] * x.len() as f32, last.0[2] * x.len() as f32,
                first.0[1] * y.len() as f32, *em)
        }).collect::<Vec<_>>();
        if let Some(order) = prose_order(&positions) {
            columns.clear();
            columns.push((0., 0., 0., order));
        }
    }
    for (_, _, _, items) in columns {
        for i in items {
            let candidates = std::mem::take(&mut projected[i].3);

            for (j, (rect, range, piece, reliable, _, _, _)) in candidates.into_iter().enumerate() {
                if !reliable {
                    // Copy and Read Aloud share this string. Mark a skipped run
                    // explicitly without inventing a transcription of the formula.
                    if !body.ends_with('…') {
                        if !body.is_empty() {
                            body.push(' ');
                        }
                        body.push('…');
                    }
                    continue;
                }

                if high && j == 0 && super::super::continues_word(&body, piece)
                    && let (Some(span), Some((_, len, prev))) = (spans.last_mut(), boxes.last_mut())
                    && rect[0] < prev[0] && rect[1] > prev[1] && span[2] < range.start
                {
                    let bytes = body.pop().unwrap().len_utf8();
                    span[3] -= bytes;
                    *len -= bytes;
                } else if !body.is_empty() {
                    body.push(' ');
                }
                spans.push([body.len(), page, range.start, range.len()]);
                boxes.push((body.len(), piece.len(), rect));
                body += piece;
                used.push(range);
            }
        }
    }
    if spans.is_empty() || spans.len() > 4096 {
        return String::new();
    }
    format!(
        r#"<span data-region="ink-{id}" data-pdf='{}' data-words='{}' style="position:absolute!important;opacity:0!important;white-space:nowrap!important;overflow:hidden!important;width:1px!important;height:1px!important;font-size:1px!important;line-height:1!important;pointer-events:none!important">{}</span>"#,
        serde_json::to_string(&spans).unwrap(),
        serde_json::to_string(&boxes).unwrap(),
        escape(&body)
    )
}

#[test]
fn column_break_requires_agreement_between_source_and_geometry() {
    let line = |offset, x: f64, y: f64| (offset, kurbo::Rect::new(x, y, x + 90., y + 10.));
    // The right column starts higher, and a gap interrupts the left column.
    let mut rows = vec![line(70, 120., 0.), line(0, 0., 15.), line(90, 120., 35.), line(40, 8., 70.)];
    assert_eq!(column_break(rows.clone()), Some(70));
    rows[2].0 = 20;
    assert_eq!(column_break(rows.clone()), None);
    rows[2].0 = 90;
    rows[1].1.x1 = 150.;
    assert_eq!(column_break(rows), None);
}
