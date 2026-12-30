use super::{HashMap, Range, Text, escape};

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
) -> String {
    if text.pieces.len() > 10_000 || text.content.len() > 1 << 20 {
        return String::new();
    }
    let mut spans = Vec::new();
    let mut boxes = Vec::new();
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
        if !candidates.iter().any(|c| c.3 && c.4 >= 4)
            || candidates.iter().filter(|c| c.3 && c.4 >= 3).count() < 2
            || candidates.iter().filter(|c| c.3).count() < 3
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
        let first = candidates[0].0;
        let em = unit as f32 * scale;
        projected.push((
            first[0] * x.len() as f32,
            first[1] * y.len() as f32,
            em,
            candidates,
        ));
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
    for (_, _, _, items) in columns {
        for i in items {
            let candidates = std::mem::take(&mut projected[i].3);

            for (rect, range, piece, reliable, _, _, _) in candidates {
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

                if !body.is_empty() {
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
