//! What is in a book's text but isn't meant to be said: the numbers of its pages, the headers over them, the marks of
//! its notes and the notes themselves. Readest reads all of it, in the middle of sentences. How such text is written
//! is told here; where it stands, by `text.rs` for a chapter and by `pdf/furniture.rs` for a PDF's page.

use regex::Regex;
use std::{collections::HashMap, ops::Range, sync::LazyLock};

/// What isn't read aloud. Nothing of it, as in Readest, unless the reader says so.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Skips {
    /// Numbers of pages, and what is printed over or under the text of each.
    pub furniture: bool,
    /// The small numbers that lead to notes.
    pub marks: bool,
    /// Those in brackets that are as large as the text, [12], which may be meant to be said. As Readest does it where
    /// this doesn't say: it reads them unless they are links.
    pub brackets: Option<bool>,
    pub notes: bool,
}

/// A page's number, and whether it is a Roman one.
fn number(word: &str) -> Option<(i64, bool)> {
    if word.len() <= 5 && word.bytes().all(|b| b.is_ascii_digit()) {
        return word.parse().ok().map(|n| (n, false));
    }
    let small = word.to_ascii_lowercase();
    if small.is_empty() || small.len() > 9 || word != small && word != word.to_ascii_uppercase() {
        return None;
    }
    let of = |c| Some(match c { 'i' => 1, 'v' => 5, 'x' => 10, 'l' => 50, 'c' => 100, 'd' => 500, 'm' => 1000, _ => return None });
    let values: Vec<i64> = small.chars().map(of).collect::<Option<_>>()?;
    Some((values.iter().enumerate().map(|(i, v)| if values.get(i + 1).is_some_and(|next| next > v) { -v } else { *v }).sum(), true))
}

/// The numbers a line begins or ends with, and whether there is nothing else in it: 12, - 12 -, xii, Page 12 of 300.
pub fn numbers(line: &str) -> (Vec<(i64, bool)>, bool) {
    const BESIDE: [&str; 12] = ["page", "p", "pg", "pp", "of", "seite", "s", "página", "pagina", "pág", "стр", "页"];
    let words: Vec<&str> = line.split(|c: char| c.is_whitespace() || "|•·–—/".contains(c)).map(|w| w.trim_matches(|c: char| !c.is_alphanumeric())).filter(|w| !w.is_empty()).collect();
    let alone = words.iter().any(|w| number(w).is_some()) && words.iter().all(|w| number(w).is_some() || BESIDE.contains(&&*w.to_lowercase()));
    let ends = if alone { words.as_slice() } else { &[] };
    let found = ends.iter().chain(words.first().filter(|_| !alone)).chain(words.last().filter(|_| !alone && words.len() > 1)).filter_map(|w| number(w)).collect();
    (found, alone)
}

/// What a header is known by from page to page: its letters. None for too few of them.
pub fn letters(line: &str) -> Option<String> {
    let all: String = line.chars().filter(|c| c.is_alphabetic()).flat_map(char::to_lowercase).collect();
    (all.chars().count() >= 3).then_some(all)
}

/// Whether a sentence hasn't ended where this does.
pub fn is_cut(text: &str) -> bool {
    let end = text.trim_end().trim_end_matches(|c: char| "\"'”’»›)]}」』》*".contains(c));
    end.ends_with(char::is_alphanumeric) || end.ends_with([',', '-', '–', '—', '\u{ad}', '\u{2010}', '、', '，', '&'])
}

/// Whether what begins so may be the rest of a sentence, as nothing says that it isn't.
pub fn goes_on(text: &str) -> bool {
    text.trim_start().trim_start_matches(|c: char| "\"'“‘«‹([{「『《".contains(c)).chars().next().is_some_and(|c| c.is_lowercase() || c.is_ascii_digit() || c.is_alphabetic() && !c.is_uppercase())
}

/// Whether a small number raised after this is a note's mark, and not a power: “said.¹²” and “word¹²”, not “x²”, “km²” or “10⁶”.
pub fn marks_after(before: &str) -> bool {
    let before = before.trim_end();
    let word = &before[before.trim_end_matches(char::is_alphanumeric).len()..];
    let digits = word.bytes().all(|b| b.is_ascii_digit());
    if word.is_empty() {
        // Words in brackets have notes, too, what is counted together has powers.
        if before.ends_with(')') {
            return before.rsplit('(').next().is_some_and(|within| within.split(|c: char| !c.is_alphabetic()).any(|w| w.chars().count() > 2));
        }
        // After a sign, unless that is one to count with.
        return !before.ends_with(['=', '+', '-', '−', '×', '/', '^', '√', '∑', '∫']);
    }
    // A year has notes, other numbers have powers.
    if digits { word.len() == 4 && word.starts_with(['1', '2']) } else { word.chars().count() > 2 && !["sin", "cos", "tan", "log", "exp"].contains(&word) }
}

impl Skips {
    /// The marks in a text that aren't said.
    pub fn marks_in(self, text: &str) -> impl Iterator<Item = Range<usize>> {
        marks_in(text).filter(move |m| if text[m.clone()].contains('[') { self.brackets == Some(true) } else { self.marks })
    }
}

/// The marks of notes in a text that are written as such: said.¹² and said [12].
fn marks_in(text: &str) -> impl Iterator<Item = Range<usize>> {
    static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[¹²³⁰⁴-⁹]+(?:[⁻,–-][¹²³⁰⁴-⁹]+)*|\s?\[[1-9]\d{0,2}(?:\s?[,;–-]\s?\d{1,3})*\]").unwrap());
    MARK.find_iter(text).filter(|m| {
        let before = &text[..m.start()];
        // A program's `a[0]` is no note.
        if m.as_str().contains('[') { !before.is_empty() && (m.as_str().starts_with(char::is_whitespace) || !before.ends_with(|c: char| c.is_alphanumeric() || c == ']' || c == '_')) } else { marks_after(before) }
    }).map(|m| m.range())
}

/// Whether a small raised text is a mark: 12, *, [3], 1,2.
/// ponytail: letters are ones, too, in a few books; but in more of them they are mathematics.
pub fn is_mark(text: &str) -> bool {
    static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\[(]?(?:[1-9]\d{0,2}(?:\s?[,;–-]\s?\d{1,3})*|[*∗†‡§¶#]{1,3})[\])]?[.,]?$").unwrap());
    MARK.is_match(text.trim())
}

/// Which of a chapter's paragraphs are headers and page numbers that were left in it as it was made of printed pages:
/// numbers that count up, and lines that come again and again. Chapters have numbered parts and refrains, too; but
/// only what was between two pages stands in the middle of sentences.
pub fn left_over(blocks: &[&str]) -> Vec<bool> {
    let mut out = vec![false; blocks.len()];
    let mut like: HashMap<String, Vec<usize>> = HashMap::new();
    let mut runs: Vec<Vec<(usize, i64)>> = Vec::new();
    for (i, text) in blocks.iter().enumerate().filter(|b| b.1.len() < 120) {
        match numbers(text) {
            (found, true) => {
                let n = found[0].0;
                match runs.last_mut().filter(|r| (1..=2).contains(&(n - r[r.len() - 1].1))) {
                    Some(run) => run.push((i, n)),
                    None => runs.push(vec![(i, n)]),
                }
            }
            _ => if let Some(l) = letters(text) { like.entry(l).or_default().push(i) },
        }
    }
    let groups: Vec<Vec<usize>> = runs.into_iter().map(|r| r.into_iter().map(|r| r.0).collect()).chain(like.into_values()).filter(|g: &Vec<usize>| g.len() > 2).collect();
    let within: Vec<bool> = (0..blocks.len()).map(|i| groups.iter().any(|g| g.contains(&i))).collect();
    let between = |i: usize| {
        let before = (0..i).rev().find(|&k| !within[k] && !blocks[k].is_empty());
        let after = (i + 1..blocks.len()).find(|&k| !within[k] && !blocks[k].is_empty());
        before.is_some_and(|k| is_cut(blocks[k])) && after.is_some_and(|k| goes_on(blocks[k]))
    };
    for group in groups {
        if group.iter().filter(|&&i| between(i)).count() * 5 >= group.len() {
            group.iter().for_each(|&i| out[i] = true);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_not_to_be_said_is_told_by_how_it_is_written() {
        assert_eq!(numbers("- 12 -"), (vec![(12, false)], true));
        assert_eq!(numbers("xiv"), (vec![(14, true)], true));
        assert_eq!(numbers("Page 12 of 300"), (vec![(12, false), (300, false)], true));
        assert_eq!(numbers("12 THE GREAT GATSBY"), (vec![(12, false)], false));
        assert_eq!(numbers("Chapter One | 45"), (vec![(45, false)], false));
        assert!(!numbers("He left.").1 && numbers("He left.").0.is_empty());
        let marks = |t: &str| { let mut out = t.to_owned(); marks_in(t).collect::<Vec<_>>().into_iter().rev().for_each(|r| out.replace_range(r, "")); out };
        assert_eq!(marks("He said so.¹² In 1995³ it was 5 km² of 10⁶, as (x + y)² shows (in part)⁴ [3, 4]. See a[1] and b [12]."), "He said so. In 1995 it was 5 km² of 10⁶, as (x + y)² shows (in part). See a[1] and b.");
        // The small ones without those in brackets, and the other way around.
        let said = |marks, brackets| Skips { marks, brackets: Some(brackets), ..Skips::default() }.marks_in("so.¹² and [3].").count();
        assert_eq!([said(true, true), said(true, false), said(false, true), said(false, false)], [2, 1, 1, 0]);
        assert!(is_mark("12") && is_mark("*") && is_mark("[3]") && is_mark("1,2") && !is_mark("th") && !is_mark("1995"));
        assert!(is_cut("the man went") && is_cut("well-") && !is_cut("He went.”") && !is_cut("Really?"));
    }

    #[test]
    fn a_chapter_of_printed_pages_loses_what_was_between_them() {
        let blocks = ["ONE", "It was a night on which the old man went", "12", "THE NIGHT", "into the garden. He sat.", "He thought about the", "THE NIGHT", "13", "sea.", "It rose and", "14", "THE NIGHT", "fell."];
        assert_eq!(left_over(&blocks).iter().enumerate().filter(|o| *o.1).map(|o| o.0).collect::<Vec<_>>(), [2, 3, 6, 7, 10, 11]);
        // Parts of a chapter, and a refrain.
        let parts = ["1", "He went home.", "So it goes", "2", "She stayed.", "So it goes", "3", "They met.", "So it goes", "4", "They left."];
        assert!(!left_over(&parts).contains(&true));
    }
}
