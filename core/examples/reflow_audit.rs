//! Local PDF regression report. See docs/reflow-audit.md for interpretation.
use readest_core::{
    epub::Book,
    fonts,
    pdf::{
        Pdf, model,
        reflow::{self, Quality},
    },
    section::Section,
    speech::skips::Skips,
    style::PageStyle,
};
use serde::Serialize;
use serde_json::json;
use std::{
    collections::{BTreeSet, HashMap},
    path::Path,
    sync::Arc,
};
use unicode_normalization::UnicodeNormalization;

const WIDTHS: [f32; 2] = [390., 704.];
const FRAGMENT: usize = 40;

// Ignore line breaks, discretionary hyphens, punctuation and note numbers.
fn letters(text: &str) -> Vec<char> {
    text.nfkc()
        .filter(|c| c.is_alphabetic())
        .flat_map(char::to_lowercase)
        .collect()
}

#[derive(Default, Serialize)]
struct Coverage {
    sampled: usize,
    matched: usize,
    repeated: usize,
    backwards: usize,
}

// A continuing paragraph can move into either neighbouring spine slot. Search
// the entire range, and ignore fragments that repeat in the source itself.
fn coverage(source: &[Vec<char>], output: &[char]) -> Vec<Coverage> {
    let mut hits: HashMap<&[char], (usize, usize, usize)> = source
        .iter()
        .flat_map(|page| page.chunks_exact(FRAGMENT))
        .map(|chunk| (chunk, (0, 0, 0)))
        .collect();
    for page in source {
        for window in page.windows(FRAGMENT) {
            if let Some(hit) = hits.get_mut(window) {
                hit.0 += 1;
            }
        }
    }
    for (offset, window) in output.windows(FRAGMENT).enumerate() {
        if let Some(hit) = hits.get_mut(window) {
            hit.1 += 1;
            hit.2 = offset;
        }
    }
    let mut previous = None;
    let mut result = Vec::new();
    for page in source {
        let mut score = Coverage::default();
        for chunk in page.chunks_exact(FRAGMENT) {
            let (occurrences, copies, offset) = hits[chunk];
            if occurrences != 1 {
                continue;
            }
            score.sampled += 1;
            score.matched += usize::from(copies > 0);
            score.repeated += usize::from(copies > 1);
            if copies == 1 && previous.replace(offset).is_some_and(|p| p > offset) {
                score.backwards += 1;
            }
        }
        result.push(score);
    }
    result
}

fn spoken(book: &Arc<Book>, page: usize, width: f32) -> Result<Vec<String>, &'static str> {
    let style = PageStyle {
        width,
        height: 810.,
        scale: 1.5,
        paper: [255; 3],
        ink: [22; 3],
        link: [0, 0, 255],
        dark: false,
        vertical: false,
        beside: false,
        settings: Default::default(),
    };
    let section = Section::load(book, page, &style, &fonts::of(&style.settings))
        .map_err(|_| "layout failed")?;
    let skips = Skips {
        furniture: true,
        marks: true,
        brackets: Some(true),
        notes: true,
    };
    Ok(section
        .lines(None, skips)
        .iter()
        .map(|line| line.spoken())
        .collect())
}

#[derive(Default)]
struct Page {
    text: Vec<char>,
    speech: [Vec<String>; 2],
    formulas: BTreeSet<String>,
    regions: usize,
    notes: usize,
    unpaired: usize,
}

fn inspect(book: &Arc<Book>, page: usize) -> Result<Page, &'static str> {
    let bytes = book
        .read(&book.spine[page].path)
        .map_err(|_| "reflow failed")?;
    let xml = std::str::from_utf8(&bytes).map_err(|_| "invalid UTF-8")?;
    let doc = roxmltree::Document::parse(xml).map_err(|_| "invalid XHTML")?;
    let body = doc
        .descendants()
        .find(|n| n.tag_name().name() == "body")
        .ok_or("missing body")?;
    let mut result = Page::default();
    let mut pairs = HashMap::<&str, (usize, usize)>::new();
    let note_type = ("http://www.idpf.org/2007/ops", "type");
    for node in body.descendants() {
        if node.is_text() {
            result.text.extend(letters(node.text().unwrap_or_default()));
            continue;
        }
        let id = node.attribute("id").unwrap_or_default();
        match (node.tag_name().name(), node.attribute(note_type)) {
            ("a", Some("noteref")) => {
                let target = node
                    .attribute("href")
                    .and_then(|s| s.strip_prefix('#'))
                    .unwrap_or_default();
                pairs.entry(target).or_default().0 += 1;
            }
            ("aside", Some("footnote")) => {
                pairs.entry(id).or_default().1 += 1;
                result.notes += 1;
            }
            ("img", _) if id.starts_with("formula-") => {
                result.formulas.insert(id.to_owned());
            }
            ("img", _) if id.starts_with("ink-") => result.regions += 1,
            _ => {}
        }
    }
    result.unpaired = pairs
        .into_iter()
        .filter(|(id, counts)| id.is_empty() || *counts != (1, 1))
        .count();
    let [phone, tablet] = WIDTHS.map(|width| spoken(book, page, width));
    result.speech = [phone?, tablet?];
    Ok(result)
}

fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let usage = "usage: reflow_audit FILE FIRST LAST [MODEL_ROOT]";
    if !(3..=4).contains(&args.len()) {
        return Err(usage.into());
    }
    let number = |i: usize| {
        args[i]
            .to_str()
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or(usage)
    };
    let (first, last) = (number(1)?, number(2)?);
    let pdf = Arc::new(Pdf::open(Path::new(&args[0])).map_err(|_| "cannot open PDF")?);
    if first == 0 || last < first || last > pdf.pages() {
        return Err(format!(
            "expected an inclusive range within 1..={}",
            pdf.pages()
        ));
    }
    let mut modes = vec![Quality::Fast];
    if let Some(root) = args.get(3) {
        model::configure(Path::new(root));
        if !model::installed() {
            return Err("expected MODEL_ROOT/Models/PP-DocLayoutV4.onnx".into());
        }
        modes.push(Quality::HighAccuracy);
    }
    let pages = first - 1..last;
    let source: Vec<_> = pages
        .clone()
        .map(|page| {
            let text = pdf.text(page);
            letters(&text.text_of(&(0..text.content.len())))
        })
        .collect();
    let mut fast: Vec<Page> = Vec::new();
    for quality in modes {
        let book = reflow::book(
            pdf.clone(),
            reflow::Options {
                quality,
                ..Default::default()
            },
        );
        let mut report = Vec::new();
        for page in pages.clone() {
            report.push(
                inspect(&book, page)
                    .map_err(|err| format!("{quality:?} page {}: {err}", page + 1))?,
            );
        }
        let text: Vec<_> = report.iter().flat_map(|p| p.text.iter().copied()).collect();
        let scores = coverage(&source, &text);
        for (i, page) in report.iter().enumerate() {
            let score = &scores[i];
            let mut flags = Vec::new();
            if score.sampled >= 5 && score.matched * 4 < score.sampled * 3 {
                flags.push("low_coverage");
            }
            if score.repeated > 0 {
                flags.push("duplicate");
            }
            if score.backwards > 0 {
                flags.push("order");
            }
            if page.unpaired > 0 {
                flags.push("note_target");
            }
            if page.speech[0] != page.speech[1] {
                flags.push("speech_width");
            }
            if page.text.len() >= FRAGMENT && page.speech[0].is_empty() {
                flags.push("silent");
            }
            let mut row = json!({
                "page": first + i, "quality": quality, "source_letters": source[i].len(),
                "coverage": score, "note_targets": page.notes, "unpaired": page.unpaired,
                "inline_formulas": page.formulas.len(), "printed_regions": page.regions,
                "sentences_390_704": page.speech.each_ref().map(Vec::len), "flags": flags,
            });
            if let Some(base) = fast.get(i) {
                row["vs_fast"] = json!({
                    "formulas_added": page.formulas.difference(&base.formulas).count(),
                    "formulas_removed": base.formulas.difference(&page.formulas).count(),
                    "speech_changed": page.speech != base.speech,
                });
            }
            println!("{row}");
        }
        fast = report;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matches_across_slots_and_excludes_source_repeats() {
        let [a, b, c, d] = ['a', 'b', 'c', 'd'].map(|ch| vec![ch; FRAGMENT]);
        let source = [
            [a.clone(), b.clone()].concat(),
            [c.clone(), d.clone(), d].concat(),
        ];
        let output = [c, a, b.clone(), b].concat();
        let scores = coverage(&source, &output);
        assert_eq!((scores[0].matched, scores[0].repeated), (2, 1));
        assert_eq!((scores[1].sampled, scores[1].backwards), (1, 1));
        assert_eq!(letters("ﬁn-\nish¹"), letters("finish"));
    }
}
