//! A book's text as an AI is given it, with the way back into the book. After Readest's bookText.ts and mentions.ts.

use crate::{
    Result,
    cfi::{self, Place},
    epub::Book,
    formats, marked,
    pdf::Pdf,
    reader::page_cfi,
    section,
    speech::roles::Names,
    vocabulary,
};
use blitz_dom::{NodeId, node::NodeData};
use blitz_html::HtmlDocument;
use std::{collections::HashMap, ops::Range, path::Path, rc::Rc, sync::Arc};

const SKIPPED: [&str; 7] = ["script", "style", "noscript", "template", "rt", "rp", "head"];
/// What is on either side of any other isn't one word.
const INLINE: [&str; 33] = [
    "a", "abbr", "b", "bdi", "bdo", "big", "cite", "code", "data", "del", "dfn", "em", "font", "i", "ins", "kbd", "mark", "q", "rb", "rtc", "ruby", "s", "samp", "small", "span", "strike", "strong", "sub", "sup", "time", "tt", "u", "var",
];

enum Of {
    Chapters(Arc<Book>),
    Pages(Box<Pdf>),
}

/// A chapter's text, its white space collapsed.
pub struct Text {
    pub text: String,
    /// Where each piece begins in it, its node, and whether the white space it began with was dropped.
    pieces: Vec<(usize, NodeId, bool)>,
    doc: Option<HtmlDocument>,
    base: String,
}

fn content(doc: &HtmlDocument, node: NodeId) -> &str {
    match doc.get_node(node).map(|n| &n.data) {
        Some(NodeData::Text(t)) => &t.content,
        _ => "",
    }
}

/// Adds a text with its white space collapsed. True if what it began with was dropped, as what is before it ends in some.
fn collapse(out: &mut String, text: &str) -> bool {
    let from = out.len();
    let dropped = (out.is_empty() || out.ends_with(' ')) && text.starts_with(char::is_whitespace);
    for c in text.chars() {
        if !c.is_whitespace() {
            out.push(c);
        } else if !out.is_empty() && !out.ends_with(' ') {
            out.push(' ');
        }
    }
    dropped && out.len() >= from
}

impl Text {
    fn of(doc: HtmlDocument, base: &str) -> Self {
        let (mut text, mut pieces) = (String::new(), Vec::new());
        let apart = |text: &mut String| if !text.is_empty() && !text.ends_with(' ') { text.push(' ') };
        // An element comes again when all in it was seen.
        let mut stack = vec![(doc.root_element().id, false)];
        while let Some((id, over)) = stack.pop() {
            let Some(node) = doc.get_node(id) else { continue };
            match &node.data {
                NodeData::Text(t) => {
                    let from = text.len();
                    let dropped = collapse(&mut text, &t.content);
                    if text.len() > from {
                        pieces.push((from, id, dropped));
                    }
                    continue;
                }
                NodeData::Element(e) => {
                    let name = &*e.name.local;
                    if SKIPPED.contains(&name) || node.attr(blitz_dom::local_name!("class")).is_some_and(|c| c.split_whitespace().any(|c| c == marked::INERT)) {
                        continue;
                    }
                    if !INLINE.contains(&name) && name != "wbr" {
                        apart(&mut text);
                        if !over {
                            stack.push((id, true));
                        }
                    }
                }
                _ => {}
            }
            if !over {
                stack.extend(node.children.iter().rev().map(|c| (*c, false)));
            }
        }
        Self { text, pieces, doc: Some(doc), base: base.to_owned() }
    }

    /// The place of a letter of it.
    pub fn cfi_at(&self, at: usize) -> String {
        let Some(doc) = &self.doc else { return self.base.clone() };
        let Some(&(from, node, dropped)) = self.pieces.partition_point(|p| p.0 <= at).checked_sub(1).map(|i| &self.pieces[i]) else { return format!("epubcfi({}!/4)", self.base) };
        let text = content(doc, node);
        // Its own white space comes in again.
        let mut raw = if dropped { text.len() - text.trim_start().len() } else { 0 };
        let mut left = at - from;
        while left > 0 && let Some(c) = text[raw..].chars().next() {
            if c.is_whitespace() {
                raw = text.len() - text[raw..].trim_start().len();
                left -= 1;
            } else {
                raw += c.len_utf8();
                left = left.saturating_sub(c.len_utf8());
            }
        }
        cfi::point(doc, &self.base, Place { node, offset: raw }).unwrap_or_else(|| format!("epubcfi({}!/4)", self.base))
    }

    /// Where in it the page at a place in this chapter begins.
    pub fn offset_of(&self, place: &str) -> usize {
        let Some(doc) = &self.doc else { return 0 };
        let Some((start, _)) = cfi::find(doc, place) else { return 0 };
        if let Some(&(from, node, dropped)) = self.pieces.iter().find(|p| p.1 == start.node) {
            let read = content(doc, node).get(..start.offset).unwrap_or_default();
            let mut out = String::new();
            // Something before it, so that nothing is dropped but what was.
            out.push(if dropped { ' ' } else { 'x' });
            collapse(&mut out, read);
            return (from + out.len() - 1).min(self.text.len());
        }
        let page = cfi::start(place);
        let before = |p: &(usize, NodeId, bool)| cfi::point(doc, &self.base, Place { node: p.1, offset: 0 }).is_some_and(|c| cfi::compare(&c, &page).is_lt());
        self.pieces.get(self.pieces.partition_point(before)).map_or(self.text.len(), |p| p.0)
    }
}

/// A book that is read through, chapter by chapter.
pub struct Story {
    of: Of,
    /// Those whose places may still be asked for.
    seen: HashMap<usize, Rc<Text>>,
}

impl Story {
    pub fn open(path: &Path) -> Result<Self> {
        let of = if formats::is_fixed(path) { Of::Pages(Box::new(Pdf::open(path)?)) } else { Of::Chapters(Arc::new(Book::open(path)?)) };
        Ok(Self { of, seen: HashMap::new() })
    }

    fn sections(&self) -> usize {
        match &self.of {
            Of::Chapters(book) => book.spine.len(),
            Of::Pages(pdf) => pdf.pages(),
        }
    }

    fn section_of(&self, place: &str) -> usize {
        match &self.of {
            Of::Chapters(book) => book.section_of(place),
            Of::Pages(_) => cfi::section(place),
        }.unwrap_or(0).min(self.sections().saturating_sub(1))
    }

    /// The chapters that are part of the story: a title page would be a name's first mention, and a table of contents tells
    /// what is to come.
    fn chapters(&self) -> Vec<usize> {
        let Of::Chapters(book) = &self.of else { return (0..self.sections()).collect() };
        let start = book.landmarks.iter().filter(|l| l.1).map(|l| l.0).min().unwrap_or(0);
        let there: Vec<usize> = (0..book.spine.len()).filter(|&i| book.spine[i].size > 0).collect();
        let story: Vec<usize> = there.iter().copied().filter(|&i| i >= start && (book.landmarks.contains(&(i, true)) || !book.landmarks.contains(&(i, false)))).collect();
        if story.is_empty() { there } else { story }
    }

    /// What the contents call the chapter.
    pub fn label(&self, i: usize) -> String {
        let toc = match &self.of {
            Of::Chapters(book) => &book.toc,
            Of::Pages(pdf) => &pdf.toc,
        };
        toc.iter().rev().find(|t| t.section <= i).map_or_else(|| format!("Section {}", i + 1), |t| t.label.clone())
    }

    pub fn text(&mut self, i: usize) -> Rc<Text> {
        if let Some(known) = self.seen.get(&i) {
            return known.clone();
        }
        let text = Rc::new(match &self.of {
            Of::Pages(pdf) => {
                let mut text = String::new();
                collapse(&mut text, &pdf.text(i).content);
                Text { text, pieces: Vec::new(), doc: None, base: page_cfi(i) }
            }
            // One that can't be read says nothing.
            Of::Chapters(book) => match section::parse(book, i) {
                Ok(doc) => Text::of(doc, &book.spine[i].cfi),
                Err(_) => Text { text: String::new(), pieces: Vec::new(), doc: None, base: format!("epubcfi({}!/4)", book.spine[i].cfi) },
            },
        });
        self.seen.insert(i, text.clone());
        text
    }

    /// Those before this one aren't asked for any more.
    pub fn done_with(&mut self, before: usize) {
        self.seen.retain(|i, _| *i >= before);
    }

    /// The chapters up to the page at a place, and how much of each was read by there; without one, all of the book.
    pub fn read(&self, place: Option<&str>) -> Vec<(usize, bool)> {
        let last = place.map(|p| self.section_of(p));
        self.chapters().into_iter().filter(|i| last.is_none_or(|l| *i <= l)).map(|i| (i, last == Some(i))).collect()
    }
}

/// About a page of it.
#[derive(Clone, Debug)]
pub struct Passage {
    /// The order of reading through the book, with room for a chapter's letters; in UTF-16, as Readest counts.
    pub position: u64,
    pub section: usize,
    pub start: usize,
    pub text: String,
}

const LETTERS: usize = 1000;
const ROOM: u64 = 100_000_000;

fn wide(text: &str) -> usize {
    text.encode_utf16().count()
}

/// The byte after so many UTF-16 units.
fn after(text: &str, units: usize) -> usize {
    let mut seen = 0;
    text.char_indices().find(|(_, c)| {
        seen += c.len_utf16();
        seen > units
    }).map_or(text.len(), |c| c.0)
}

/// Where a passage that starts here ends: at the last sentence's end in its last fifth, or else at a space.
fn passage_end(text: &str) -> usize {
    let full = after(text, LETTERS);
    if full == text.len() {
        return full;
    }
    let from = after(text, LETTERS - LETTERS / 5);
    let tail = &text[from..full];
    let cut = [". ", "? ", "! ", "” "].iter().filter_map(|m| tail.rfind(m).map(|i| i + m.chars().next().map_or(0, char::len_utf8))).max();
    let cut = cut.or_else(|| ['。', '！', '？', ' '].iter().filter_map(|m| tail.rfind(*m)).max());
    match cut {
        Some(cut) => from + cut + tail[cut..].chars().next().map_or(0, char::len_utf8),
        None => full,
    }
}

/// Goes through the passages after a position, up to the page at a place or to the end, until `each` returns false.
pub fn passages(story: &mut Story, position: Option<u64>, place: Option<&str>, mut each: impl FnMut(&mut Story, Passage) -> bool) {
    let from = position.map_or((0, 0), |p| ((p / ROOM) as usize, (p % ROOM) as usize));
    for (i, is_last) in story.read(place).into_iter().filter(|s| s.0 >= from.0) {
        let text = story.text(i);
        let end = if let (true, Some(place)) = (is_last, place) { text.offset_of(place) } else { text.text.len() };
        let mut start = if i == from.0 { after(&text.text, from.1) } else { 0 };
        while start < end {
            let stop = start + passage_end(&text.text[start..end]);
            let part = &text.text[start..stop];
            let at = std::mem::replace(&mut start, stop);
            if !part.trim().is_empty() && !each(story, Passage { position: i as u64 * ROOM + wide(&text.text[..stop]) as u64, section: i, start: at, text: part.to_owned() }) {
                return;
            }
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mention {
    /// Its sentence.
    pub text: String,
    pub section: usize,
    at: usize,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Mentions {
    pub count: usize,
    /// The first, and the latest ones.
    pub some: Vec<Mention>,
}

const AROUND: usize = 400;

fn sentence(text: &str, at: Range<usize>) -> String {
    let from = text[..at.start].char_indices().rev().nth(AROUND - 1).map_or(0, |c| c.0);
    let to = text[at.end..].char_indices().nth(AROUND).map_or(text.len(), |c| at.end + c.0);
    let after = &text[at.end..to];
    let sentence = vocabulary::sentence(&text[from..at.start], &text[at.clone()], after);
    // A sentence's end leaves the closing mark of the one before.
    let mut rest = sentence.as_str();
    while let Some(c) = rest.chars().next() {
        let next = rest[c.len_utf8()..].chars().next();
        let closes = matches!(c, '”' | '’' | ')' | ']') || c.is_whitespace() || matches!(c, '"' | '\'' | '»') && next.is_none_or(|n| n.is_whitespace() || matches!(n, '”' | '’' | ')' | ']'));
        if !closes {
            break;
        }
        rest = &rest[c.len_utf8()..];
    }
    // One in quotation marks ends inside the closing one.
    let ends = |c: char| matches!(c, '.' | '!' | '?' | '。' | '！' | '？' | '…');
    let closing = after.find(ends).map(|i| {
        let after = &after[i..];
        let stop = after.find(|c| !ends(c)).unwrap_or(after.len());
        let marks = after[stop..].find(|c| !"”’\"'»«“」』".contains(c)).unwrap_or(after.len() - stop);
        (&after[..stop], &after[stop..stop + marks])
    });
    match closing {
        Some((end, marks)) if rest.starts_with(super::QUOTED) && rest.ends_with(end) => format!("{rest}{marks}"),
        _ => rest.to_owned(),
    }
}

/// Where a book mentions any of these names up to the page at a place, or in all of it. `texts` keeps the chapters' texts.
pub fn mentions(path: &Path, names: &[String], place: Option<&str>, most: usize) -> Result<Mentions> {
    let names = Names::of(names.iter().map(|n| (n.as_str(), 0)));
    let mut out = Mentions::default();
    if names.is_empty() {
        return Ok(out);
    }
    let mut story = Story::open(path)?;
    for (i, is_last) in story.read(place) {
        let text = story.text(i);
        let end = if let (true, Some(place)) = (is_last, place) { text.offset_of(place) } else { text.text.len() };
        for at in names.places(&text.text[..end]) {
            out.count += 1;
            if out.some.len() == most {
                out.some.remove(1);
            }
            out.some.push(Mention { text: sentence(&text.text, at.clone()), section: i, at: at.start });
        }
        story.done_with(i + 1);
    }
    Ok(out)
}

/// The place of a mention.
pub fn place_of(path: &Path, mention: &Mention) -> Result<String> {
    Ok(Story::open(path)?.text(mention.section).cfi_at(mention.at))
}

/// How often each of these people, by any of their names, is mentioned from the chapter at a place on, and then in those
/// before it, until half a novel was read.
pub fn count(path: &Path, place: &str, people: &[Vec<String>]) -> Result<Vec<usize>> {
    let names: Vec<Names> = people.iter().map(|p| Names::of(p.iter().map(|n| (n.as_str(), 0)))).collect();
    let mut story = Story::open(path)?;
    let (mut counts, mut left, here) = (vec![0; people.len()], 300_000, story.section_of(place));
    let (before, on): (Vec<usize>, Vec<usize>) = story.chapters().into_iter().partition(|i| *i < here);
    for i in on.into_iter().chain(before.into_iter().rev()) {
        let text = story.text(i);
        let end = after(&text.text, left);
        for (count, names) in counts.iter_mut().zip(&names) {
            *count += names.places(&text.text).iter().filter(|r| r.end <= end).count();
        }
        left = left.saturating_sub(wide(&text.text));
        story.done_with(usize::MAX);
        if left == 0 {
            break;
        }
    }
    Ok(counts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_leads_back_to_its_place() {
        let html = "<html><head><title>no</title></head><body><p>One  <b>two</b>\n three.</p><p>\n Ruby<ruby>x<rt>no</rt></ruby> é end</p></body></html>";
        let text = Text::of(HtmlDocument::from_html(html, section::unseen()), "/6/4");
        assert_eq!(text.text, "One two three. Rubyx é end ");
        for word in ["One", "two", "three", "Ruby", "é", "end"] {
            let at = text.text.find(word).unwrap();
            assert_eq!(text.offset_of(&text.cfi_at(at)), at, "{word}: {}", text.cfi_at(at));
        }
    }

    #[test]
    fn passages_end_with_sentences() {
        let text = format!("{}. Next one goes on {}", "a".repeat(900), "b ".repeat(200));
        assert_eq!(passage_end(&text), 902);
        assert_eq!(passage_end("short"), 5);
        let text = "He left.” “Is Tom here?” she asked.";
        let at = text.find("Tom").unwrap();
        assert_eq!(sentence(text, at..at + 3), "“Is Tom here?”");
    }
}
