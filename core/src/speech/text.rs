//! What of a book is read aloud, sentence by sentence, as Readest cuts it (foliate-js's tts.js and
//! its own nodeFilter.ts).

use crate::{cfi::Place, dom::Dom, pdf::Text, section::Section};
use blitz_dom::{NodeId, node::NodeData};
use regex::Regex;
use std::{ops::Range, sync::LazyLock};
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
}

impl Line {
    /// For a voice, or to show: with single spaces.
    pub fn spoken(&self) -> String {
        self.text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// Where a part of its text begins and ends in the book.
    pub fn places(&self, part: Range<usize>) -> Option<(At, At)> {
        let first = self.pieces.iter().find(|p| p.from + p.len > part.start)?;
        let last = self.pieces.iter().rev().find(|p| p.from < part.end)?;
        let on = |p: &Piece, by: usize| match p.at {
            At::Epub(place) => At::Epub(Place { offset: place.offset + by, ..place }),
            At::Pdf(at) => At::Pdf(at + by),
        };
        Some((on(first, part.start.saturating_sub(first.from)), on(last, (part.end - last.from).min(last.len))))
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
                let at = match p.at {
                    At::Epub(place) => At::Epub(Place { offset: place.offset + skip, ..place }),
                    At::Pdf(at) => At::Pdf(at + skip),
                };
                let start = p.from + skip;
                Piece { at, from: start - from, len: (p.from + p.len).min(to) - start }
            });
            out.push(Line { section, block: *block, text: text.to_owned(), lang: language_of(text, lang), pieces: pieces.collect() });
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
fn tidy(lang: &str) -> Option<String> {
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
    section: usize,
    book: Option<String>,
    now: Gathered,
    /// Of the text gathered now.
    lang: String,
    block: usize,
    out: Vec<Line>,
}

impl Walk<'_> {
    fn end_block(&mut self) {
        let now = std::mem::take(&mut self.now);
        now.lines(self.section, &mut self.block, false, &self.lang, &mut self.out);
    }

    /// Notes and their marks, and what is no text.
    fn skips(&self, n: NodeId) -> bool {
        static MARK: LazyLock<[Regex; 2]> = LazyLock::new(|| [r"^[\[(]?[*\d]+[)\]]?$", r"^\s*[\[(]?[*\d†‡§]+[)\]]?\s*$"].map(|r| Regex::new(r).unwrap()));
        let dom = self.dom;
        dom.is(n, &["canvas", "head", "script", "style", "rt", "rp"])
            || dom.has(n, "class", &["epubtype-footnote", "duokan-footnote-content", "duokan-footnote-item"])
            || dom.is(n, &["aside"]) && dom.has(n, "epub:type", &["footnote", "endnote", "note", "rearnote"])
            || dom.is(n, &["a"]) && MARK[0].is_match(&dom.text(n))
            || dom.is(n, &["sup"]) && MARK[1].is_match(&dom.text(n))
    }

    fn walk(&mut self, n: NodeId, lang: &str) {
        let Some(node) = self.dom.0.get_node(n) else { return };
        if let NodeData::Text(t) = &node.data {
            // Laid out nowhere, it can't be shown either.
            if node.inline_root_ancestor().is_some() {
                if self.now.text.trim().is_empty() {
                    self.lang = lang.to_owned();
                }
                self.now.add(&t.content, At::Epub(Place { node: n, offset: 0 }));
            }
            return;
        }
        let block = self.dom.is(n, BLOCKS);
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
        let own = own.filter(|l| !(l.starts_with("en") && self.book.as_ref().is_some_and(|b| !b.starts_with("en"))));
        let lang = own.unwrap_or_else(|| lang.to_owned());
        for &child in self.dom.nodes(n) {
            self.walk(child, &lang);
        }
    }
}

impl Section {
    /// The sentences of a chapter, in order.
    pub fn lines(&self, book: Option<&str>) -> Vec<Line> {
        let book = book.and_then(tidy);
        let lang = book.clone().unwrap_or_else(|| "en".into());
        let mut walk = Walk { dom: self.dom(), section: self.index, book, now: Gathered::default(), lang: lang.clone(), block: 0, out: Vec::new() };
        walk.walk(self.dom().0.root_element().id, &lang);
        walk.end_block();
        walk.out
    }
}

/// The sentences of a PDF's page. Words cut at the end of a line are whole again.
pub fn lines_of_page(page: usize, text: &Text, lang: Option<&str>) -> Vec<Line> {
    let mut all = Gathered::default();
    let mut at = 0;
    for line in text.content.split_inclusive('\n') {
        let (words, next) = (line.trim_end_matches('\n'), &text.content[at + line.len()..]);
        let cut = words.ends_with(['-', '\u{ad}', '\u{2010}']) && next.starts_with(char::is_lowercase);
        let kept = if cut { &words[..words.len() - words.chars().next_back().map_or(0, char::len_utf8)] } else { words };
        all.add(kept, At::Pdf(at));
        if !cut {
            all.text.push(' ');
        }
        at += line.len();
    }
    let (mut out, lang) = (Vec::new(), lang.and_then(tidy).unwrap_or_else(|| "en".into()));
    all.lines(page, &mut 0, true, &lang, &mut out);
    out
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
