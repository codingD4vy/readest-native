//! Looks for words through a whole book, away from the thread that shows it.

use crate::{
    formats,
    Result,
    cfi::{self, Place},
    epub::Book,
    pdf::Pdf,
    reader::Spot,
    section,
};
use blitz_dom::{NodeId, node::NodeData};
use std::{path::Path, sync::Arc};

/// Letters shown on each side of what was found, and results in all.
const CONTEXT: usize = 50;
const MOST: usize = 2000;

#[derive(Clone, Debug)]
pub struct Found {
    pub before: String,
    pub text: String,
    pub after: String,
    pub spot: Spot,
}

/// Looks for `query`, whatever its case, and calls `found` with each chapter that has it: its place
/// in the reading order and the results. Ends early when that returns false.
pub fn search(path: &Path, query: &str, mut found: impl FnMut(usize, Vec<Found>) -> bool) -> Result<()> {
    let wanted = fold(query.trim()).0;
    if wanted.is_empty() {
        return Ok(());
    }
    let mut count = 0;
    if formats::is_fixed(path) {
        let pdf = Pdf::open(path)?;
        for page in 0..pdf.pages() {
            let text = pdf.text(page).content;
            let results: Vec<_> = matches(&text, &wanted).into_iter()
                .map(|(a, b)| around(&text, a, b, Spot::Letters(page, a..b)))
                .collect();
            count += results.len();
            if !results.is_empty() && !found(page, results) || count > MOST {
                break;
            }
        }
        return Ok(());
    }
    let book = Arc::new(Book::open(path)?);
    for i in 0..book.spine.len() {
        // A chapter that can't be read has nothing to find in it.
        let Ok(doc) = section::parse(&book, i) else { continue };
        // The chapter's text in one piece, and where each part of it is from.
        let (mut text, mut pieces) = (String::new(), Vec::<(usize, NodeId)>::new());
        let mut stack = vec![doc.root_element().id];
        while let Some(id) = stack.pop() {
            let Some(node) = doc.get_node(id) else { continue };
            match &node.data {
                NodeData::Text(t) => {
                    pieces.push((text.len(), id));
                    text += &t.content;
                }
                NodeData::Element(e) => {
                    if matches!(&*e.name.local, "head" | "style" | "script") {
                        continue;
                    }
                    // Words of two paragraphs don't make one.
                    if !matches!(&*e.name.local, "a" | "b" | "i" | "em" | "strong" | "span" | "small" | "sup" | "sub" | "font" | "u" | "code") && !text.ends_with('\n') {
                        text.push('\n');
                    }
                }
                _ => {}
            }
            stack.extend(node.children.iter().rev());
        }
        let place = |at: usize| {
            let k = pieces.partition_point(|p| p.0 <= at).checked_sub(1)?;
            let (from, node) = pieces[k];
            let length = match &doc.get_node(node)?.data {
                NodeData::Text(t) => t.content.len(),
                _ => 0,
            };
            Some(Place { node, offset: (at - from).min(length) })
        };
        let results: Vec<_> = matches(&text, &wanted).into_iter().filter_map(|(a, b)| {
            // The end is after the last letter, in the node that letter is in.
            let last = text[..b].char_indices().next_back()?;
            let mut end = place(last.0)?;
            end.offset += last.1.len_utf8();
            let cfi = cfi::range(&doc, &book.spine[i].cfi, place(a)?, end)?;
            Some(around(&text, a, b, Spot::Cfi(cfi)))
        }).collect();
        count += results.len();
        if !results.is_empty() && !found(i, results) || count > MOST {
            break;
        }
    }
    Ok(())
}

/// Lower case with every run of white space one space, and where each letter came from.
fn fold(text: &str) -> (Vec<char>, Vec<usize>) {
    let (mut letters, mut from) = (Vec::new(), Vec::new());
    for (i, c) in text.char_indices() {
        if c == '\u{ad}' {
            continue;
        }
        if c.is_whitespace() {
            if letters.last() != Some(&' ') {
                letters.push(' ');
                from.push(i);
            }
            continue;
        }
        // One kind of quotation mark finds the other.
        let c = match c { '‘' | '’' => '\'', '“' | '”' => '"', c => c };
        for l in c.to_lowercase() {
            letters.push(l);
            from.push(i);
        }
    }
    (letters, from)
}

fn matches(text: &str, wanted: &[char]) -> Vec<(usize, usize)> {
    let (letters, from) = fold(text);
    let (mut out, mut k) = (Vec::new(), 0);
    while k + wanted.len() <= letters.len() {
        if letters[k..k + wanted.len()] == *wanted {
            let last = from[k + wanted.len() - 1];
            let end = last + text[last..].chars().next().map_or(0, char::len_utf8);
            out.push((from[k], end));
            k += wanted.len();
        } else {
            k += 1;
        }
    }
    out
}

fn around(text: &str, a: usize, b: usize, spot: Spot) -> Found {
    let squeeze = |s: &str| {
        let one_line = s.split_whitespace().collect::<Vec<_>>().join(" ");
        let lead = if s.starts_with(char::is_whitespace) { " " } else { "" };
        let trail = if s.ends_with(char::is_whitespace) && !one_line.is_empty() { " " } else { "" };
        format!("{lead}{one_line}{trail}")
    };
    let from = text[..a].char_indices().rev().take(CONTEXT).last().map_or(a, |c| c.0);
    let to = text[b..].char_indices().nth(CONTEXT).map_or(text.len(), |c| b + c.0);
    let cut = |more: bool| if more { "…" } else { "" };
    Found {
        before: format!("{}{}", cut(from > 0), squeeze(&text[from..a]).trim_start()),
        text: squeeze(&text[a..b]).trim().to_owned(),
        after: format!("{}{}", squeeze(&text[b..to]).trim_end(), cut(to < text.len())),
        spot,
    }
}
