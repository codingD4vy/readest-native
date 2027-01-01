//! What of a book is read aloud, sentence by sentence, as Readest cuts it (foliate-js's tts.js and
//! its own nodeFilter.ts).

use super::{narrated::{self, Cut}, skips::{self, Skips}};
use crate::{cfi::Place, dom::Dom, pdf::{Text, furniture::Cuts}, section::Section};
use blitz_dom::{NodeId, node::NodeData};
use regex::Regex;
use std::{collections::HashMap, ops::Range, path::PathBuf, sync::{Arc, LazyLock}};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

const BLOCKS: &[&str] = &[
    "article", "aside", "audio", "blockquote", "caption", "details", "dialog", "div", "dl", "dt", "dd", "figure", "footer", "form",
    "figcaption", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hgroup", "hr", "li", "main", "math", "nav", "ol", "p", "pre", "section", "tr",
];

/// Where a stretch of a line's text is in the book.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum At {
    Epub(Place),
    Pdf(usize),
}

impl At {
    fn on(self, by: usize) -> Self {
        match self {
            Self::Epub(place) => Self::Epub(Place { offset: place.offset + by, ..place }),
            Self::Pdf(at) => Self::Pdf(at + by),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Piece {
    at: At,
    /// Where it begins in the line's text, and how long it is.
    from: usize,
    len: usize,
}

/// A sentence.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub section: usize,
    /// The paragraph it is of, counted in its section.
    pub block: usize,
    /// As in the book, but on one line.
    pub text: String,
    pub lang: String,
    pieces: Vec<Piece>,
    /// From here on it is of the next section: a sentence that goes over to a PDF's next page.
    over: usize,
    /// Read by the book's narrator: where that is in the recording.
    pub cut: Option<Cut>,
}

impl Line {
    /// One that is nowhere in a book.
    #[cfg(test)]
    pub fn plain(section: usize, block: usize, text: &str, lang: &str) -> Self {
        Self { section, block, text: text.into(), lang: lang.into(), pieces: Vec::new(), over: text.len(), cut: None }
    }

    /// For a voice, or to show: with single spaces.
    pub fn spoken(&self) -> String {
        self.text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// The section a place in its text is of.
    pub fn section_at(&self, at: usize) -> usize {
        self.section + usize::from(at >= self.over && self.over < self.text.len())
    }

    /// What of its text is on the page that this place in it is on, if it is on two.
    pub fn side(&self, at: usize) -> Option<Range<usize>> {
        (self.over < self.text.len()).then(|| if at < self.over { 0..self.over } else { self.over..self.text.len() })
    }

    /// The stretches of a PDF's page a part of its text is made of, without what is left out between them.
    pub fn stretches(&self, part: Range<usize>) -> Vec<Range<usize>> {
        let part = self.within(part);
        let mut out: Vec<Range<usize>> = Vec::new();
        for p in self.pieces.iter().filter(|p| p.from < part.end && p.from + p.len > part.start) {
            let At::Pdf(at) = p.at else { continue };
            let (from, to) = (at + part.start.saturating_sub(p.from), at + (part.end - p.from).min(p.len));
            // A line's break, a hyphen or a note's mark is no gap.
            match out.last_mut().filter(|l| from >= l.end && from - l.end < 8) {
                Some(last) => last.end = to,
                None => out.push(from..to),
            }
        }
        out
    }

    /// A part of its text, as far as that is on one page.
    fn within(&self, part: Range<usize>) -> Range<usize> {
        if part.start < self.over { part.start..part.end.min(self.over) } else { part }
    }

    /// Where a part of its text begins and ends in the book.
    pub fn places(&self, part: Range<usize>) -> Option<(At, At)> {
        let part = self.within(part);
        let first = self.pieces.iter().find(|p| p.from + p.len > part.start)?;
        let last = self.pieces.iter().rev().find(|p| p.from < part.end)?;
        Some((first.at.on(part.start.saturating_sub(first.from)), last.at.on((part.end - last.from).min(last.len))))
    }

    /// Reverse the mapping used to highlight a spoken word.
    pub fn offset_of(&self, section: usize, place: At) -> Option<usize> {
        self.pieces.iter().find_map(|p| {
            let delta = match (p.at, place) {
                (At::Epub(a), At::Epub(b)) if a.node == b.node => b.offset.checked_sub(a.offset)?,
                (At::Pdf(a), At::Pdf(b)) => b.checked_sub(a)?,
                _ => return None,
            };
            (delta < p.len && self.section_at(p.from) == section).then_some(p.from + delta)
        })
    }

    pub fn whole(&self) -> Option<(At, At)> {
        self.places(0..self.text.len())
    }
}

/// Text with where it is from, as it is gathered.
#[derive(Default)]
struct Gathered {
    text: String,
    pieces: Vec<Piece>,
}

impl Gathered {
    fn add(&mut self, text: &str, at: At) {
        self.pieces.push(Piece { at, from: self.text.len(), len: text.len() });
        self.text.extend(text.chars().map(|c| if matches!(c, '\n' | '\r' | '\t') { ' ' } else { c }));
    }

    /// The rest of what was cut in two.
    fn join(&mut self, rest: Self) {
        self.text.truncate(self.text.trim_end().len());
        if !self.unhyphened(&rest.text) {
            self.text.push(' ');
        }
        let (by, start) = (self.text.len(), rest.text.trim_start());
        let lead = rest.text.len() - start.len();
        self.pieces.extend(rest.pieces.iter().filter(|p| p.from + p.len > lead).map(|p| {
            let skip = lead.saturating_sub(p.from);
            Piece { at: p.at.on(skip), from: p.from + skip - lead + by, len: p.len - skip }
        }));
        self.text += start;
    }

    /// Takes the hyphen off the end of a word that goes on. False if there is none.
    fn unhyphened(&mut self, rest: &str) -> bool {
        let cut = crate::pdf::continues_word(&self.text, rest);
        if cut {
            self.text.pop();
        }
        let end = self.text.len();
        self.pieces.retain_mut(|p| { p.len = p.len.min(end.saturating_sub(p.from)); p.len > 0 });
        cut
    }

    /// All of it as one.
    fn whole(&self, section: usize, block: usize, lang: &str) -> Option<Line> {
        let (from, text) = (self.text.len() - self.text.trim_start().len(), self.text.trim());
        let to = from + text.len();
        let pieces = self.pieces.iter().filter(|p| p.from < to && p.from + p.len > from).map(|p| {
            let skip = from.saturating_sub(p.from);
            let start = p.from + skip;
            Piece { at: p.at.on(skip), from: start - from, len: (p.from + p.len).min(to) - start }
        });
        (!text.is_empty()).then(|| Line { section, block, text: text.to_owned(), lang: lang.to_owned(), pieces: pieces.collect(), over: text.len(), cut: None })
    }

    /// The sentences in it. Of a book's paragraph each has that as its block, of a PDF each is one.
    fn lines(&self, section: usize, block: &mut usize, each: bool, lang: &str, out: &mut Vec<Line>) {
        let before = out.len();
        for range in sentences(&self.text, lang) {
            let cut = &self.text[range.clone()];
            let (from, text) = (range.start + cut.len() - cut.trim_start().len(), cut.trim());
            // Only signs, like the stars between two scenes.
            if !text.chars().any(char::is_alphanumeric) {
                continue;
            }
            let to = from + text.len();
            let pieces = self.pieces.iter().filter(|p| p.from < to && p.from + p.len > from).map(|p| {
                let skip = from.saturating_sub(p.from);
                let start = p.from + skip;
                Piece { at: p.at.on(skip), from: start - from, len: (p.from + p.len).min(to) - start }
            });
            out.push(Line { section, block: *block, text: text.to_owned(), lang: language_of(text, lang), pieces: pieces.collect(), over: text.len(), cut: None });
            *block += each as usize;
        }
        *block += (!each && out.len() > before) as usize;
    }
}

/// Whether a piece ends in an abbreviation, so that its sentence goes on in the next one.
fn goes_on(piece: &str, next: &str, lang: &str) -> bool {
    static SHORT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|[\s.])(?:Mrs?|Ms|Dr|Prof|Rev|St|Mt|Jr|Sr|No|Vol|Ch|Fig|pp?|[A-Z])\.\s*$").unwrap());
    // The same after an opening quote, bracket or dash. Only a number makes "No." one there: “No. I won't.” is two sentences.
    static OPENED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?:^|[\s—–])[\p{Ps}\p{Pi}\p{Pf}"']*(?:Mrs?|Ms|Dr|Prof|Rev|St|Mt|Vol|Ch|Fig|pp?|[A-Z]|(No))\.\s*$"#).unwrap());
    static LAST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|[^\p{L}\p{N}])(\p{L}+)\.\s*$").unwrap());
    static NUMBER: LazyLock<fancy_regex::Regex> = LazyLock::new(|| fancy_regex::Regex::new(r"^\(?(?:[0-9]|(?:[IVXL]|[IVXLCDM]{2,})(?![\p{L}\p{N}]))").unwrap());
    if SHORT.is_match(piece) || OPENED.captures(piece).is_some_and(|c| c.get(1).is_none() || next.starts_with(|c: char| c.is_ascii_digit())) {
        return true;
    }
    // To cover another language, its words go here; one in small letters is meant capitalized, too.
    let is_romanian = matches!(lang.split(['-', '_']).next(), Some("ro" | "ron" | "rum"));
    let Some(word) = LAST.captures(piece).filter(|_| is_romanian).map(|c| c[1].nfc().collect::<String>()) else { return false };
    const ALWAYS: &str = "dl dna dra dr sf prof univ ing arh av col lt str bd jud com șos şos î d Gh Șt Şt Al Ed";
    // Also words, or units after a number, which can end a sentence.
    const BEFORE_NUMBER: &str = "nr pag pg cap vol fig art alin sec bl sc et ap";
    // Pronouns that start one: I-a spus, L-am, I se.
    static PRONOUN: LazyLock<fancy_regex::Regex> = LazyLock::new(|| fancy_regex::Regex::new(r"^(?:[ILV]-\p{Ll}|I\s+(?:(?:se|le|te)(?!\p{L})|[slmt]-))").unwrap());
    let small: String = word.chars().next().into_iter().flat_map(char::to_lowercase).chain(word.chars().skip(1)).collect();
    let among = |all: &str| all.split(' ').any(|w| w == word || w == small);
    let is = |of: &fancy_regex::Regex| of.is_match(next).unwrap_or(false);
    among(ALWAYS) || among(BEFORE_NUMBER) && is(&NUMBER) && !is(&PRONOUN)
}

/// Cuts text into sentences, but not after an abbreviation, and with CJK quotes where they open.
pub fn sentences(text: &str, lang: &str) -> Vec<Range<usize>> {
    static OPENS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[。！？][\p{Pe}\p{Pf}]*([\p{Ps}\p{Pi}]+)$").unwrap());
    let mut ends: Vec<usize> = text.split_sentence_bound_indices().map(|(i, s)| i + s.len()).collect();
    let mut from = 0;
    for end in ends.iter_mut() {
        let was = *end;
        if was < text.len() && let Some(run) = OPENS.captures(&text[from..was]) {
            *end -= run[1].len();
        }
        from = was;
    }
    let (mut out, mut from): (Vec<Range<usize>>, usize) = (Vec::new(), 0);
    for (i, &end) in ends.iter().enumerate() {
        // What was put together so far may end in one, too: only the last cut's text says.
        let last = if i == 0 { 0 } else { ends[i - 1] };
        if i + 1 < ends.len() && goes_on(&text[last..end], &text[end..], lang) {
            continue;
        }
        out.push(from..end);
        from = end;
    }
    out
}

/// The language a sentence is in: what the book says of it, unless its letters say otherwise.
pub(crate) fn language_of(text: &str, said: &str) -> String {
    let base = said.split('-').next().unwrap_or("en");
    let count = |of: fn(char) -> bool| text.chars().filter(|&c| of(c)).count();
    let kana = count(|c| matches!(c, '\u{3040}'..='\u{30ff}'));
    let han = count(|c| matches!(c, '\u{4e00}'..='\u{9fff}' | '\u{3400}'..='\u{4dbf}'));
    let hangul = count(|c| matches!(c, '\u{ac00}'..='\u{d7af}'));
    let most = text.chars().filter(|c| c.is_alphabetic()).count() / 2;
    let by_letters = if kana > 0 && kana + han > most { "ja" } else if hangul > most { "ko" } else if han > most { "zh" } else { return said.to_owned() };
    // Kanji alone may be Japanese.
    if base == by_letters || base == "ja" && by_letters == "zh" { said.to_owned() } else { by_letters.to_owned() }
}

/// As a voice's language is written: `en`, `en-US`.
pub(crate) fn tidy(lang: &str) -> Option<String> {
    let mut parts = lang.split(['-', '_']);
    let base = parts.next().filter(|b| (2..=3).contains(&b.len()) && b.chars().all(|c| c.is_ascii_alphabetic()))?.to_lowercase();
    let base = match &*base { "eng" => "en", "deu" | "ger" => "de", "fra" | "fre" => "fr", "spa" => "es", "ita" => "it", "jpn" => "ja", "zho" | "chi" | "cmn" => "zh", "kor" => "ko", "rus" => "ru", "por" => "pt", "ron" | "rum" => "ro", "nld" | "dut" => "nl", _ => &base }.to_owned();
    Some(match parts.next().filter(|r| r.len() == 2) {
        Some(region) => format!("{base}-{}", region.to_uppercase()),
        None => base,
    })
}

struct Walk<'a> {
    dom: Dom<'a>,
    book: Option<String>,
    skips: Skips,
    now: Gathered,
    /// Of the text gathered now.
    lang: String,
    /// The paragraphs, and what language each is in.
    out: Vec<(Gathered, String)>,
}

impl Walk<'_> {
    fn end_block(&mut self) {
        let now = std::mem::take(&mut self.now);
        if !now.text.trim().is_empty() {
            self.out.push((now, self.lang.clone()));
        }
    }

    /// Notes and their marks, and what is no text.
    fn skips(&self, n: NodeId) -> bool {
        static MARK: LazyLock<[Regex; 2]> = LazyLock::new(|| [r"^[\[(]?[*\d]+[)\]]?$", r"^\s*[\[(]?[*\d†‡§]+[)\]]?\s*$"].map(|r| Regex::new(r).unwrap()));
        let dom = self.dom;
        dom.is(n, &["canvas", "head", "script", "style", "rt", "rp"])
            || dom.attr(n, "data-pdf-figure").is_some()
            || dom.has(n, "class", &["epubtype-footnote", "duokan-footnote-content", "duokan-footnote-item"])
            || dom.is(n, &["aside"]) && dom.has(n, "epub:type", &["footnote", "endnote", "note", "rearnote"])
            || dom.is(n, &["a"]) && MARK[0].is_match(&dom.text(n)) && !(self.skips.brackets == Some(false) && self.in_brackets(n))
            || dom.is(n, &["sup"]) && MARK[1].is_match(&dom.text(n))
            || self.skips != Skips::default() && self.skips_more(n)
    }

    /// Whether it is a mark like [12] that is no smaller than the text.
    fn in_brackets(&self, n: NodeId) -> bool {
        self.dom.text(n).trim_start().starts_with('[') && !self.dom.raised(n)
    }

    /// And what the reader wants to have skipped, which Readest reads.
    fn skips_more(&self, n: NodeId) -> bool {
        let (dom, skips) = (self.dom, self.skips);
        let named = |of: &Regex| dom.attr(n, "class").is_some_and(|c| c.split_whitespace().any(|c| of.is_match(c)));
        static PAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:page|pg)[-_]?(?:n(?:um(?:ber)?|o)?|break)s?$|^folio$|^running-?head(?:er)?$").unwrap());
        static NOTE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^(?:foot|end|rear)-?_?notes?(?:[-_]?(?:text|body|content|list|block|item|section|para))?\d*$").unwrap());
        skips.furniture && (dom.declared(n, &["pagebreak"]) || named(&PAGE) && dom.text(n).chars().count() < 60)
            || (if self.in_brackets(n) { skips.brackets == Some(true) } else { skips.marks }) && !dom.is(n, BLOCKS) && dom.text(n).chars().count() < 12 && (dom.declared(n, &["noteref"]) || dom.is_marker(n))
            || skips.notes && (dom.declared(n, &["footnote", "footnotes", "endnote", "endnotes", "rearnote", "rearnotes"]) || dom.is(n, BLOCKS) && named(&NOTE))
    }

    fn walk(&mut self, n: NodeId, lang: &str) {
        let Some(node) = self.dom.0.get_node(n) else { return };
        if let NodeData::Text(t) = &node.data {
            // Laid out nowhere, it can't be shown either.
            if node.inline_root_ancestor().is_some() {
                if self.now.text.trim().is_empty() {
                    self.lang = lang.to_owned();
                }
                let mut from = 0;
                for mark in self.skips.marks_in(&t.content).chain([t.content.len()..0]) {
                    if mark.start > from {
                        self.now.add(&t.content[from..mark.start], At::Epub(Place { node: n, offset: from }));
                    }
                    from = mark.end;
                }
            }
            return;
        }
        let translated = self.dom.has(n, "class", &[crate::bilingual::TARGET]);
        let block = translated || self.dom.is(n, BLOCKS);
        if block {
            self.end_block();
        }
        if self.skips(n) {
            return;
        }
        if self.dom.is(n, &["br"]) {
            // Unlike Readest, which runs the words on both sides of it together.
            self.now.text.push(' ');
        }
        let own = self.dom.attr(n, "xml:lang").or(self.dom.attr(n, "lang")).and_then(tidy);
        // Programs stamp English on every book; the book's own language wins.
        let own = own.filter(|l| !(l.starts_with("en") && self.book.as_ref().is_some_and(|b| !b.starts_with("en")) && !translated));
        let lang = own.unwrap_or_else(|| lang.to_owned());
        for &child in self.dom.nodes(n) {
            self.walk(child, &lang);
        }
    }
}

impl Section {
    /// The pieces of a chapter that its narrator reads, in the order they are read.
    pub fn narrated(&self, pieces: &[narrated::Piece], file: &Arc<PathBuf>, book: Option<&str>) -> Vec<Line> {
        let of = book.and_then(tidy);
        let lang = of.clone().unwrap_or_else(|| "en".into());
        let dom = self.dom();
        let named: HashMap<&str, NodeId> = dom.inside(dom.0.root_element().id).into_iter().filter_map(|n| Some((dom.attr(n, "id")?, n))).collect();
        let (mut out, mut block, mut last) = (Vec::new(), 0, None);
        for p in pieces {
            let Some(&n) = named.get(&*p.id) else { continue };
            let mut walk = Walk { dom, book: of.clone(), skips: Skips::default(), now: Gathered::default(), lang: lang.clone(), out: Vec::new() };
            walk.walk(n, &lang);
            walk.end_block();
            let mut parts = walk.out.into_iter();
            let Some((mut text, lang)) = parts.next() else { continue };
            parts.for_each(|p| text.join(p.0));
            // What is of one paragraph is one block, however small the pieces are.
            let of = dom.up(n).find(|&e| dom.is(e, BLOCKS));
            block += (last.replace(of).is_some_and(|l| l != of)) as usize;
            if let Some(line) = text.whole(self.index, block, &lang) {
                out.push(Line { cut: Some(Cut { book: file.clone(), path: p.path.as_str().into(), from: p.from, to: p.to, of: None }), ..line });
            }
        }
        out
    }

    /// The sentences of a chapter, in order.
    pub fn lines(&self, book: Option<&str>, skips: Skips) -> Vec<Line> {
        let of = book.and_then(tidy);
        let lang = of.clone().unwrap_or_else(|| "en".into());
        let mut walk = Walk { dom: self.dom(), book: of, skips, now: Gathered::default(), lang: lang.clone(), out: Vec::new() };
        walk.walk(self.dom().0.root_element().id, &lang);
        walk.end_block();
        let mut blocks = walk.out;
        if skips.furniture {
            let left = skips::left_over(&blocks.iter().map(|b| b.0.text.trim()).collect::<Vec<_>>());
            let mut whole: Vec<(Gathered, String)> = Vec::new();
            let mut gone = false;
            for (block, left) in blocks.into_iter().zip(left) {
                match whole.last_mut() {
                    _ if left => gone = true,
                    // The sentence it stood in is whole again.
                    Some(last) if std::mem::take(&mut gone) && skips::is_cut(&last.0.text) && skips::goes_on(&block.0.text) => last.0.join(block.0),
                    _ => whole.push(block),
                }
            }
            blocks = whole;
        }
        let (mut out, mut count) = (Vec::new(), 0);
        blocks.iter().for_each(|(text, lang)| text.lines(self.index, &mut count, false, lang, &mut out));
        // A chapter that is all notes was opened to be read.
        if out.is_empty() && skips.notes { self.lines(book, Skips { notes: false, ..skips }) } else { out }
    }
}

/// The sentences of a PDF's page. Words cut at the end of a line are whole again.
pub fn lines_of_page(page: usize, text: &Text, lang: Option<&str>, cuts: &Cuts) -> Vec<Line> {
    let lang = lang.and_then(tidy).unwrap_or_else(|| "en".into());
    // What is read of each line, and where that is in the page's text.
    let (mut lines, mut at): (Vec<Vec<Range<usize>>>, usize) = (Vec::new(), 0);
    let mut out = cuts.out.iter().peekable();
    for line in text.content.split_inclusive('\n') {
        let (mut from, end) = (at, at + line.trim_end_matches('\n').len());
        at += line.len();
        let mut kept = Vec::new();
        while let Some(gone) = out.next_if(|r| r.start < end) {
            if gone.start > from {
                kept.push(from..gone.start);
            }
            from = from.max(gone.end);
        }
        if from < end {
            kept.push(from..end);
        }
        if !kept.is_empty() {
            lines.push(kept);
        }
    }
    let (mut found, mut block, mut all) = (Vec::new(), 0, Gathered::default());
    for (i, line) in lines.iter().enumerate() {
        let start = line[0].start;
        if cuts.breaks.contains(&start) {
            std::mem::take(&mut all).lines(page, &mut block, true, &lang, &mut found);
        }
        if cuts.glued.contains(&start) {
            all.text.truncate(all.text.trim_end().len());
        }
        line.iter().for_each(|r| all.add(&text.content[r.clone()], At::Pdf(r.start)));
        if !lines.get(i + 1).is_some_and(|next| all.unhyphened(&text.content[next[0].clone()])) {
            all.text.push(' ');
        }
    }
    all.lines(page, &mut block, true, &lang, &mut found);
    found
}

/// The sentences of a PDF's page, where one that goes over to the next page is whole on the page it begins on.
pub fn across(before: Option<Vec<Line>>, mut lines: Vec<Line>, after: Option<Vec<Line>>) -> Vec<Line> {
    // The next page keeps its own if that is all it has, or nothing would lead on from it.
    let goes_over = |a: &[Line], b: &[Line]| {
        let (Some(a), Some(b), true) = (a.last(), b.first(), b.len() > 1) else { return false };
        // A name may follow; after a few words alone, like a title's, it hardly does.
        skips::is_cut(&a.text) && (skips::goes_on(&b.text) || a.text.len() > 60) || goes_on(&a.text, &b.text, &a.lang)
    };
    let first = before.is_some_and(|b| goes_over(&b, &lines)) as usize;
    if let Some(rest) = after.filter(|a| goes_over(&lines, a)).and_then(|a| a.into_iter().next()) {
        let last = lines.last_mut().expect("it goes over");
        let mut all = Gathered { text: std::mem::take(&mut last.text), pieces: std::mem::take(&mut last.pieces) };
        let count = all.pieces.len();
        all.join(Gathered { text: rest.text, pieces: rest.pieces });
        last.over = all.pieces.get(count).map_or(all.text.len(), |p| p.from);
        (last.text, last.pieces) = (all.text, all.pieces);
    }
    lines.split_off(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sentences_end_where_they_do() {
        let cut = |s: &str| sentences(s, "en").into_iter().map(|r| s[r].trim().to_owned()).collect::<Vec<_>>();
        assert_eq!(cut("Dr. Who met J. R. R. Tolkien. “Really?” he asked. Yes!"), ["Dr. Who met J. R. R. Tolkien.", "“Really?”", "he asked.", "Yes!"]);
        assert_eq!(cut("See Fig. 3 on p. 7. Then go on..."), ["See Fig. 3 on p. 7.", "Then go on..."]);
        assert_eq!(cut("他摔。“臭小子。”"), ["他摔。", "“臭小子。”"]);
        assert_eq!(cut(""), Vec::<String>::new());
        assert_eq!(cut("“Mr. Bennet!” she said. “No. I won't.” (No. 5) is mine."), ["“Mr. Bennet!”", "she said.", "“No.", "I won't.”", "(No. 5) is mine."]);
        let romanian = |s: &str| sentences(s, "ro").into_iter().map(|r| s[r].trim().to_owned()).collect::<Vec<_>>();
        assert_eq!(romanian("Vezi cap. XII. Dl. Popescu vine. Din cap. I-a spus."), ["Vezi cap. XII.", "Dl. Popescu vine.", "Din cap.", "I-a spus."]);
    }

    #[test]
    fn letters_tell_the_language() {
        assert_eq!(language_of("こんにちは世界", "en"), "ja");
        assert_eq!(language_of("東京都", "ja"), "ja");
        assert_eq!(language_of("Bonjour", "fr-FR"), "fr-FR");
        assert_eq!(tidy("ENG").as_deref(), Some("en"));
        assert_eq!(tidy("pt_br").as_deref(), Some("pt-BR"));
    }
}
