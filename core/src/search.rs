//! Looks for words through a book, or all of them, away from the thread that shows it. What matches is as in Readest's
//! containsSearch.ts, textSearch.ts and library-search-algorithms.js.

use crate::{
    Result,
    cfi::{self, Place},
    epub::Book,
    formats,
    library::{load, store},
    pdf::Pdf,
    reader::Spot,
    section,
};
use blitz_dom::{NodeId, node::NodeData};
use blitz_html::HtmlDocument;
use serde::{Deserialize, Serialize};
use std::{collections::{HashMap, HashSet}, ops::Range, path::{Path, PathBuf}, sync::Arc};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};
use unicode_segmentation::UnicodeSegmentation;

/// Letters shown on each side of what was found.
const CONTEXT: usize = 50;
/// Results in a book, when it is searched by itself and among all.
pub const MOST: usize = 10_000;
pub const MOST_OF_ONE: usize = 500;
const LONGEST_FUZZY: usize = 256;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mode {
    #[default]
    Contains,
    WholeWords,
    Regex,
    NearbyWords,
    Fuzzy,
}

/// Readest's `BookSearchConfig`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Rules {
    /// "book", or "section" for the chapter that is read.
    pub scope: String,
    pub mode: Mode,
    pub match_case: bool,
    pub match_diacritics: bool,
    pub nearby_words: usize,
    /// What older versions had for the mode.
    pub match_whole_words: bool,
}

impl Default for Rules {
    fn default() -> Self {
        Self { scope: "book".into(), mode: Mode::Contains, match_case: false, match_diacritics: false, nearby_words: 10, match_whole_words: false }
    }
}

#[derive(Clone, Debug)]
pub struct Found {
    pub before: String,
    /// What was found, in parts: whether each is a word that was looked for, or between them.
    pub parts: Vec<(String, bool)>,
    pub after: String,
    /// In the chapter's text.
    pub range: Range<usize>,
    /// Where in the book it is; for a search in all books, that is found out when it is gone to.
    pub spot: Option<Spot>,
    /// Its words, where they are apart.
    pub runs: Vec<Range<usize>>,
    pub marks: Vec<Spot>,
}

impl Found {
    /// What is marked on the page.
    pub fn marked(&self) -> Vec<Spot> {
        if self.marks.is_empty() { self.spot.iter().cloned().collect() } else { self.marks.clone() }
    }
}

/// What of a text matches: from where to where, and the words of that if they are apart.
#[derive(Clone, Debug, PartialEq)]
struct Match {
    range: Range<usize>,
    runs: Vec<Range<usize>>,
}

/// Something to look for.
pub struct Query {
    rules: Rules,
    text: String,
    folded: Vec<char>,
    regex: Option<fancy_regex::Regex>,
    words: Vec<String>,
}

impl Query {
    pub fn new(text: &str, rules: &Rules) -> Result<Self> {
        let mut query = Self { rules: rules.clone(), text: text.to_owned(), folded: Vec::new(), regex: None, words: Vec::new() };
        match rules.mode {
            Mode::Contains | Mode::WholeWords => query.folded = query.fold(text.trim()).0,
            Mode::Regex => {
                let pattern = format!("{}{text}", if rules.match_case { "" } else { "(?i)" });
                query.regex = Some(fancy_regex::Regex::new(&pattern).map_err(|_| "Invalid regular expression")?);
            }
            Mode::NearbyWords => {
                for word in text.split_whitespace() {
                    let word = query.plain(word);
                    if !query.words.contains(&word) {
                        query.words.push(word);
                    }
                }
                if query.words.len() < 2 {
                    return Err("Enter at least two different words".into());
                }
            }
            Mode::Fuzzy => {
                query.text = text.trim().to_owned();
                if query.text.graphemes(true).count() > LONGEST_FUZZY {
                    return Err("Search query is too long".into());
                }
            }
        }
        Ok(query)
    }

    fn plain(&self, s: &str) -> String {
        let s = if self.rules.match_case { s.to_owned() } else { s.to_lowercase() };
        if self.rules.match_diacritics { s } else { s.nfd().filter(|c| !is_combining_mark(*c)).collect() }
    }

    /// The letters that count, with every run of white space as one space, and where each came from.
    fn fold(&self, text: &str) -> (Vec<char>, Vec<usize>) {
        let (mut letters, mut from) = (Vec::with_capacity(text.len()), Vec::with_capacity(text.len()));
        for (i, c) in text.char_indices() {
            if c.is_whitespace() {
                if letters.last() != Some(&' ') {
                    letters.push(' ');
                    from.push(i);
                }
                continue;
            }
            if c.is_ascii() {
                letters.push(if self.rules.match_case { c } else { c.to_ascii_lowercase() });
                from.push(i);
                continue;
            }
            if c == '\u{ad}' || !self.rules.match_diacritics && is_combining_mark(c) {
                continue;
            }
            // One kind of quotation mark finds the other.
            let c = match c { '‘' | '’' => '\'', '“' | '”' => '"', c => c };
            let mut push = |l: char| {
                letters.push(l);
                from.push(i);
            };
            let mut plain = |l: char| {
                if self.rules.match_diacritics || l.is_ascii() { push(l) } else { l.nfd().filter(|m| !is_combining_mark(*m)).for_each(&mut push) }
            };
            if self.rules.match_case { plain(c) } else { c.to_lowercase().for_each(plain) }
        }
        (letters, from)
    }

    fn find(&self, text: &str, most: usize) -> Vec<Match> {
        let one = |range| Match { range, runs: Vec::new() };
        match self.rules.mode {
            Mode::Contains => self.contained(text, most, &|_| true).into_iter().map(one).collect(),
            Mode::WholeWords => {
                let (mut starts, mut ends) = (HashSet::new(), HashSet::new());
                for (i, word) in text.unicode_word_indices() {
                    starts.insert(i);
                    ends.insert(i + word.len());
                }
                self.contained(text, most, &|r| starts.contains(&r.start) && ends.contains(&r.end)).into_iter().map(one).collect()
            }
            Mode::Regex => self.regex.iter().flat_map(|re| re.find_iter(text).map_while(|m| m.ok())).filter(|m| m.end() > m.start()).take(most).map(|m| one(m.range())).collect(),
            Mode::NearbyWords => self.nearby(text, most),
            Mode::Fuzzy => self.fuzzy(text, most),
        }
    }

    /// The first ones in a text.
    pub(crate) fn first(&self, text: &str, most: usize) -> Vec<Range<usize>> {
        self.find(text, most).into_iter().map(|m| m.range).collect()
    }

    fn contained(&self, text: &str, most: usize, fits: &dyn Fn(&Range<usize>) -> bool) -> Vec<Range<usize>> {
        let wanted = &self.folded;
        let mut out = Vec::new();
        if wanted.is_empty() {
            return out;
        }
        let (letters, from) = self.fold(text);
        let mut k = 0;
        while k + wanted.len() <= letters.len() && out.len() < most {
            if letters[k] != wanted[0] || letters[k..k + wanted.len()] != *wanted {
                k += 1;
                continue;
            }
            let last = from[k + wanted.len() - 1];
            let mut end = last + text[last..].chars().next().map_or(0, char::len_utf8);
            // The marks on its last letter are part of it; where they count, it is another letter.
            let marks: usize = text[end..].chars().take_while(|c| is_combining_mark(*c)).map(char::len_utf8).sum();
            let another = self.rules.match_diacritics && marks > 0;
            end += marks;
            let range = from[k]..end;
            if !another && fits(&range) {
                out.push(range);
                k += wanted.len();
            } else {
                k += 1;
            }
        }
        out
    }

    /// Places where all of the words are within so many words of each other.
    fn nearby(&self, text: &str, most: usize) -> Vec<Match> {
        let han = |c: char| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{20000}'..='\u{3134f}');
        let (mut words, mut unit) = (Vec::new(), 0);
        for (i, word) in text.unicode_word_indices() {
            words.push((unit, i..i + word.len()));
            // Where there are no spaces, letters are counted.
            unit += if word.contains(han) { word.chars().count() } else { 1 };
        }
        let mut found: Vec<(usize, usize, Range<usize>)> = Vec::new();
        let mut seen = vec![false; self.words.len()];
        for (unit, range) in &words {
            if let Some(q) = self.words.iter().position(|w| *w == self.plain(&text[range.clone()])) {
                seen[q] = true;
                found.push((q, *unit, range.clone()));
            }
        }
        // A word that is never one by itself may be part of others.
        if !words.is_empty() && seen.contains(&false) {
            for (q, word) in self.words.iter().enumerate().filter(|(q, _)| !seen[*q]) {
                let part = Query { folded: self.fold(word).0, rules: self.rules.clone(), text: String::new(), regex: None, words: Vec::new() };
                for range in part.contained(text, usize::MAX, &|_| true) {
                    let at = words.partition_point(|w| w.1.start <= range.start).saturating_sub(1);
                    found.push((q, words[at].0, range));
                }
            }
            found.sort_by_key(|f| (f.2.start, f.2.end));
        }
        let (mut counts, mut different, mut low, mut last) = (vec![0; self.words.len()], 0, 0, None);
        let mut out = Vec::new();
        for high in 0..found.len() {
            different += usize::from(counts[found[high].0] == 0);
            counts[found[high].0] += 1;
            let mut window = None;
            while different == self.words.len() {
                window = Some(low);
                counts[found[low].0] -= 1;
                different -= usize::from(counts[found[low].0] == 0);
                low += 1;
            }
            let Some(from) = window.filter(|&w| last.is_none_or(|l| w > l) && found[high].1 - found[w].1 <= self.rules.nearby_words) else { continue };
            last = Some(high);
            let runs: Vec<_> = found[from..=high].iter().map(|f| f.2.clone()).collect();
            out.push(Match { range: runs[0].start..found[high].2.end, runs });
            if out.len() >= most {
                break;
            }
        }
        out
    }

    /// With a letter or two wrong, left out or between.
    fn fuzzy(&self, text: &str, most: usize) -> Vec<Match> {
        struct Letter {
            range: Range<usize>,
            key: String,
            loose: String,
        }
        let loose = Query { rules: Rules { match_case: false, match_diacritics: false, ..self.rules.clone() }, text: String::new(), folded: Vec::new(), regex: None, words: Vec::new() };
        let letters = |s: &str| -> Vec<Letter> { s.grapheme_indices(true).map(|(i, g)| Letter { range: i..i + g.len(), key: self.plain(g), loose: loose.plain(g) }).collect() };
        let (query, source) = (letters(&self.text), letters(text));
        if query.is_empty() || source.is_empty() || most == 0 {
            return Vec::new();
        }
        let typos = match query.len() { 0..=2 => 0, 3..=5 => 1, _ => 2 };
        let least = query.len() - typos;
        let span = query.len() * 3;
        let width = span + 1;
        let mut table = vec![0u16; (query.len() + 1) * width];
        let mut found: HashMap<Vec<Range<usize>>, (usize, i64, Range<usize>)> = HashMap::new();
        let enough = most.min(2000) * span.min(32);
        let starts: HashSet<&str> = query[..=typos].iter().map(|l| &*l.key).collect();
        let mut wanted: HashMap<&str, i64> = HashMap::new();
        query.iter().for_each(|l| *wanted.entry(&l.key).or_default() += 1);
        // How many of the query's letters are in the window that starts at each letter.
        let mut counts: HashMap<&str, i64> = HashMap::new();
        let mut there = 0;
        let mut count = |key: &str, by: i64| -> i64 {
            let Some((key, &of)) = wanted.get_key_value(key) else { return 0 };
            let n = counts.entry(key).or_default();
            let before = (*n).min(of);
            *n += by;
            (*n).min(of) - before
        };
        source.iter().take(span).for_each(|l| there += count(&l.key, 1));
        let runs_of = |at: &[usize]| {
            let mut runs: Vec<Range<usize>> = Vec::new();
            for &p in at {
                match runs.last_mut().filter(|r| r.end == source[p].range.start) {
                    Some(run) => run.end = source[p].range.end,
                    None => runs.push(source[p].range.clone()),
                }
            }
            runs
        };
        // The same but for its case or marks, where those count, isn't a slip.
        let strict = self.rules.match_case || self.rules.match_diacritics;
        let another = |start: usize, end: usize| {
            strict && source.len() >= query.len() && (start.saturating_sub(typos)..=start.min(source.len() - query.len())).filter(|w| w + query.len() > end).any(|w| {
                let window = &source[w..w + query.len()];
                window.iter().zip(&query).all(|(a, b)| a.loose == b.loose) && window.iter().zip(&query).any(|(a, b)| a.key != b.key)
            })
        };
        'starts: for start in 0..source.len() {
            let long = span.min(source.len() - start);
            if starts.contains(&*source[start].key) && there >= least as i64 {
                table.fill(0);
                for q in 1..=query.len() {
                    for s in 1..=long {
                        let row = q * width;
                        table[row + s] = if query[q - 1].key == source[start + s - 1].key { table[row - width + s - 1] + 1 } else { table[row - width + s].max(table[row + s - 1]) };
                    }
                }
                for length in least..=long {
                    if usize::from(table[query.len() * width + length]) < least {
                        continue;
                    }
                    let (mut at, mut q, mut s) = (Vec::new(), query.len(), length);
                    while q > 0 && s > 0 {
                        let row = q * width;
                        if query[q - 1].key == source[start + s - 1].key && table[row + s] == table[row - width + s - 1] + 1 {
                            at.push(start + s - 1);
                            (q, s) = (q - 1, s - 1);
                        } else if table[row - width + s] >= table[row + s - 1] {
                            q -= 1;
                        } else {
                            s -= 1;
                        }
                    }
                    at.reverse();
                    let (Some(&first), Some(&last)) = (at.first(), at.last()) else { continue };
                    let (wrong, over) = (query.len() - at.len(), last - first + 1);
                    let dense = at.len() as f64 / over as f64 >= if wrong == 0 { 0.45 } else { 0.65 };
                    let score = at.len() as i64 * 12 - wrong as i64 * 6;
                    let runs = runs_of(&at);
                    if first != start || wrong > typos || over > span || !dense || runs.len() - 1 > (query.len() / 3).max(2) || score < query.len() as i64 * 6 || another(start, last) {
                        continue;
                    }
                    let whole = source[start].range.start..source[last].range.end;
                    let best = found.entry(runs).or_insert((wrong, score, whole.clone()));
                    if score > best.1 {
                        *best = (wrong, score, whole);
                    }
                    if found.len() >= enough {
                        break 'starts;
                    }
                }
            }
            there += count(&source[start].key, -1);
            if let Some(next) = source.get(start + span) {
                there += count(&next.key, 1);
            }
        }
        let mut ranked: Vec<_> = found.into_iter().map(|(runs, (wrong, score, range))| (wrong, -score, range.len(), range.start, Match { range, runs })).collect();
        ranked.sort_by_key(|r| (r.0, r.1, r.2, r.3));
        let mut out: Vec<Match> = Vec::new();
        for (.., m) in ranked {
            if out.len() < most && !out.iter().any(|o| m.range.start < o.range.end && m.range.end > o.range.start) {
                out.push(m);
            }
        }
        out.sort_by_key(|m| m.range.start);
        out
    }

    /// The results in a chapter's text.
    fn results(&self, text: &str, most: usize) -> Vec<Found> {
        let squeeze = |s: &str| {
            let one_line = s.split_whitespace().collect::<Vec<_>>().join(" ");
            let lead = if s.starts_with(char::is_whitespace) { " " } else { "" };
            let trail = if s.ends_with(char::is_whitespace) && !one_line.is_empty() { " " } else { "" };
            format!("{lead}{one_line}{trail}")
        };
        self.find(text, most).into_iter().map(|m| {
            let (a, b) = (m.range.start, m.range.end);
            let from = text[..a].char_indices().rev().take(CONTEXT).last().map_or(a, |c| c.0);
            let to = text[b..].char_indices().nth(CONTEXT).map_or(text.len(), |c| b + c.0);
            let cut = |more: bool| if more { "…" } else { "" };
            let mut parts = Vec::new();
            if m.runs.is_empty() {
                parts.push((squeeze(&text[a..b]).trim().to_owned(), true));
            } else {
                let mut at = a;
                for run in &m.runs {
                    if run.start > at {
                        parts.push((squeeze(&text[at..run.start]), false));
                    }
                    if run.end > at {
                        parts.push((squeeze(&text[run.start.max(at)..run.end]), true));
                        at = run.end;
                    }
                }
            }
            Found {
                before: format!("{}{}", cut(from > 0), squeeze(&text[from..a]).trim_start()),
                parts,
                after: format!("{}{}", squeeze(&text[b..to]).trim_end(), cut(to < text.len())),
                range: a..b,
                spot: None,
                runs: m.runs,
                marks: Vec::new(),
            }
        }).collect()
    }
}

/// The texts of a book's chapters, kept beside it so that only the first search reads all of the book.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Texts {
    version: u32,
    size: u64,
    sections: Vec<String>,
    labels: Vec<String>,
}

const VERSION: u32 = 1;
pub const TEXTS: &str = "text.json";

/// Only for the library's own files: nothing is written beside others.
fn kept_at(path: &Path) -> Option<PathBuf> {
    (path.file_stem()? == "book").then(|| path.with_file_name(TEXTS))
}

enum Source {
    Pages(Box<Pdf>),
    Chapters(Arc<Book>),
}

impl Source {
    fn open(path: &Path) -> Result<Self> {
        Ok(if formats::is_fixed(path) { Self::Pages(Box::new(Pdf::open(path)?)) } else { Self::Chapters(Arc::new(Book::open(path)?)) })
    }

    fn sections(&self) -> usize {
        match self {
            Self::Pages(pdf) => pdf.pages(),
            Self::Chapters(book) => book.spine.len(),
        }
    }

    /// A chapter that can't be read has nothing to find in it.
    fn text(&self, i: usize) -> String {
        match self {
            Self::Pages(pdf) => pdf.text(i).content,
            Self::Chapters(book) => section::parse(book, i).map(|doc| text_of(&doc).0).unwrap_or_default(),
        }
    }

    fn label(&self, i: usize) -> String {
        let toc = match self {
            Self::Pages(pdf) => &pdf.toc,
            Self::Chapters(book) => &book.toc,
        };
        toc.iter().rev().find(|t| t.section <= i).map(|t| t.label.clone()).unwrap_or_default()
    }

    fn spots(&self, i: usize, ranges: Vec<Range<usize>>) -> Vec<Option<Spot>> {
        let book = match self {
            Self::Pages(_) => return ranges.into_iter().map(|r| Some(Spot::Letters(i, r))).collect(),
            Self::Chapters(book) => book,
        };
        let Ok(doc) = section::parse(book, i) else { return vec![None; ranges.len()] };
        let (text, pieces) = text_of(&doc);
        ranges.into_iter().map(|r| cfi_of(&doc, &text, &pieces, &book.spine[i].cfi, r).map(Spot::Cfi)).collect()
    }
}

/// Where a part of the text that `text_of` gives is. `base` is the chapter's.
pub(crate) fn cfi_of(doc: &HtmlDocument, text: &str, pieces: &[(usize, NodeId)], base: &str, r: Range<usize>) -> Option<String> {
    let place = |at: usize| {
        let k = pieces.partition_point(|p| p.0 <= at).checked_sub(1)?;
        let (from, node) = pieces[k];
        let length = match &doc.get_node(node)?.data {
            NodeData::Text(t) => t.content.len(),
            _ => 0,
        };
        Some(Place { node, offset: (at - from).min(length) })
    };
    // The end is after the last letter, in the node that letter is in.
    let last = text.get(..r.end)?.char_indices().next_back()?;
    let mut end = place(last.0)?;
    end.offset += last.1.len_utf8();
    cfi::range(doc, base, place(r.start)?, end)
}

/// A chapter's text in one piece, and where each part of it is from.
pub(crate) fn text_of(doc: &HtmlDocument) -> (String, Vec<(usize, NodeId)>) {
    let (mut text, mut pieces) = (String::new(), Vec::new());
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
    (text, pieces)
}

/// A chapter with what was found in it.
#[derive(Clone, Debug)]
pub struct Chapter {
    pub section: usize,
    pub label: String,
    pub found: Vec<Found>,
}

/// Goes through a book and tells of each chapter that has something, and how far it is, 0 to 1. Ends early when `told` returns
/// false. `placed` says where in the book each result is; without it, `spot_of` does when one is gone to. True if there are more.
pub fn search(path: &Path, query: &Query, only: Option<usize>, most: usize, placed: bool, mut told: impl FnMut(Option<Chapter>, f64) -> bool) -> Result<bool> {
    let size = std::fs::metadata(path).map(|m| m.len()).map_err(|e| format!("Can't read {}: {e}", path.display()))?;
    let kept = kept_at(path);
    let mut texts = kept.as_ref().and_then(|k| load::<Texts>(k).ok().flatten()).filter(|t| (t.version, t.size) == (VERSION, size)).unwrap_or(Texts { version: VERSION, size, ..Texts::default() });
    let whole = !texts.sections.is_empty();
    let source = if whole && !placed { None } else { Some(Source::open(path)?) };
    let sections = source.as_ref().map_or(texts.sections.len(), Source::sections);
    let mut count = 0;
    for i in 0..sections {
        if !whole && let Some(source) = &source {
            texts.sections.push(source.text(i));
            texts.labels.push(source.label(i));
        }
        let mut chapter = None;
        if only.is_none_or(|o| o == i) && count < most {
            let mut found = query.results(&texts.sections[i], most - count);
            count += found.len();
            if let Some(source) = source.as_ref().filter(|_| placed && !found.is_empty()) {
                let spots = source.spots(i, found.iter().map(|f| f.range.clone()).collect());
                found.iter_mut().zip(spots).for_each(|(f, spot)| f.spot = spot);
                let runs: Vec<_> = found.iter().flat_map(|f| f.runs.clone()).collect();
                if !runs.is_empty() {
                    let mut spots = source.spots(i, runs).into_iter();
                    found.iter_mut().for_each(|f| f.marks = spots.by_ref().take(f.runs.len()).flatten().collect());
                }
                found.retain(|f| f.spot.is_some());
            }
            chapter = (!found.is_empty()).then(|| Chapter { section: i, label: texts.labels[i].clone(), found });
        }
        // All of the texts are kept, whichever chapter was asked for.
        let done = whole && count >= most;
        if !told(chapter, (i + 1) as f64 / sections as f64) {
            return Ok(false);
        }
        if done {
            break;
        }
    }
    if !whole && let Some(kept) = kept {
        let _ = store(&kept, &texts); // it is only faster with it
    }
    Ok(count >= most)
}

/// Where in the book a result is.
pub fn spot_of(path: &Path, section: usize, range: Range<usize>) -> Option<Spot> {
    Source::open(path).ok()?.spots(section, vec![range]).pop()?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(text: &str, query: &str, rules: Rules) -> Vec<String> {
        Query::new(query, &rules).unwrap().find(text, 100).into_iter().map(|m| if m.runs.is_empty() { text[m.range].to_owned() } else { m.runs.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>().join("|") }).collect()
    }

    #[test]
    fn folded_search_keeps_original_byte_ranges() {
        let phrase = "A\t\u{a0}CA\u{ad}FE\u{301}";
        let text = format!("θ {phrase} 中");
        let query = Query::new("a cafe", &Rules::default()).unwrap();
        let start = "θ ".len();
        assert_eq!(query.first(&text, 1), [start..start + phrase.len()]);
    }

    #[test]
    fn words_are_found_as_asked() {
        let of = |mode| Rules { mode, ..Rules::default() };
        let text = "The Café was closed. A cafe\u{301} near the cafeteria; don’t go, Cafe! the  old\ncafe";
        assert_eq!(found(text, "cafe", of(Mode::Contains)), ["Café", "cafe\u{301}", "cafe", "Cafe", "cafe"]);
        assert_eq!(found(text, "cafe", of(Mode::WholeWords)), ["Café", "cafe\u{301}", "Cafe", "cafe"]);
        assert_eq!(found(text, "cafe", Rules { match_diacritics: true, ..of(Mode::WholeWords) }), ["Cafe", "cafe"]);
        assert_eq!(found(text, "Cafe", Rules { match_case: true, match_diacritics: true, ..Rules::default() }), ["Cafe"]);
        assert_eq!(found(text, "don't GO", of(Mode::Contains)), ["don’t go"]);
        assert_eq!(found(text, "old cafe", of(Mode::Contains)), ["old\ncafe"]);
        assert_eq!(found(text, r"\bc\w+a\b", of(Mode::Regex)), ["cafeteria"]);
        assert_eq!(found(text, "cafe closed", Rules { nearby_words: 5, ..of(Mode::NearbyWords) }), ["Café|closed"]);
        assert_eq!(found(text, "closed old", Rules { nearby_words: 5, ..of(Mode::NearbyWords) }), Vec::<String>::new());
        assert_eq!(found("She recieved it, and he received that.", "received", of(Mode::Fuzzy)).len(), 2);
        for text in ["one", "one one", "Café cafe"] {
            assert_eq!(Query::new(text, &of(Mode::NearbyWords)).err().unwrap(), "Enter at least two different words");
        }
        assert_eq!(Query::new("(", &of(Mode::Regex)).err().unwrap(), "Invalid regular expression");
        let results = Query::new("closed", &Rules::default()).unwrap().results(text, 9);
        assert_eq!((results[0].before.as_str(), results[0].parts[0].0.as_str(), results[0].after.starts_with(". A")), ("The Café was ", "closed", true));
    }
}
