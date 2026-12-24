//! Places as KOReader has them (`/body/DocFragment[3]/body/div/p[2]/text().17`), made of ours and
//! found again: after Readest's utils/xcfi.ts. White space in a row counts as one letter there, and
//! one tag among its like has no number.

use crate::{cfi::{Place, children}, dom::Dom, epub::{Book, Kind}};
use blitz_dom::{NodeId, node::NodeData};
use regex::Regex;
use std::{collections::HashMap, sync::LazyLock};

fn text<'a>(dom: Dom<'a>, n: NodeId) -> Option<&'a str> {
    match &dom.0.get_node(n)?.data {
        NodeData::Text(t) => Some(&t.content),
        _ => None,
    }
}

fn body(dom: Dom) -> Option<NodeId> {
    dom.children(dom.0.root_element().id).find(|&n| dom.tag(n) == "body")
}

/// White space is as it is in these.
fn is_kept(dom: Dom, n: NodeId) -> bool {
    dom.up(n).any(|n| ["pre", "code", "listing", "plaintext", "xmp", "textarea"].contains(&dom.tag(n)))
}

const BLOCKS: [&str; 24] = [
    "body", "div", "p", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "dl", "dt", "dd", "blockquote", "pre", "section", "article", "aside", "figure", "table", "td", "th",
];

/// The texts of an element, those with nothing between them as one. White space before the first element isn't one.
fn runs(dom: Dom, n: NodeId) -> Vec<Vec<NodeId>> {
    let (mut out, mut open): (Vec<Vec<NodeId>>, bool) = (Vec::new(), false);
    let mut leading = false;
    for (i, c) in children(dom.0, n).into_iter().enumerate() {
        match text(dom, c) {
            Some("") => {}
            Some(_) if open => out.last_mut().expect("an open run").push(c),
            Some(_) => {
                leading |= i == 0;
                out.push(vec![c]);
                open = true;
            }
            None => open = false,
        }
    }
    let blank = |run: &Vec<NodeId>| run.iter().all(|&t| text(dom, t).unwrap_or_default().chars().all(|c| c.is_ascii_whitespace()));
    if leading && BLOCKS.contains(&dom.tag(n)) && !is_kept(dom, n) && out.first().is_some_and(blank) {
        out.remove(0);
    }
    out
}

/// How many letters KOReader counts in a text up to a byte of it.
fn count(text: &str, upto: usize, kept: bool) -> usize {
    let mut before = false;
    text.char_indices().take_while(|(i, _)| *i < upto).filter(|(_, c)| {
        let space = c.is_ascii_whitespace();
        !(std::mem::replace(&mut before, space) && space && !kept)
    }).count()
}

/// The byte where so many letters are before.
fn byte(text: &str, letters: usize, kept: bool) -> usize {
    let (mut before, mut seen) = (false, 0);
    for (i, c) in text.char_indices() {
        let space = c.is_ascii_whitespace();
        if std::mem::replace(&mut before, space) && space && !kept {
            continue;
        }
        if seen == letters {
            return i;
        }
        seen += 1;
    }
    text.len()
}

/// How a book's sections are found in what KOReader has: it reads a FictionBook as it is, and an older Kindle book as one page.
pub enum Layout {
    Epub,
    /// The elements of the first body, each a section here, and how many sections there are.
    Fiction(Vec<String>, usize),
    /// How many elements of each kind are at the top of each section, and what they are in.
    Mobi(&'static str, Vec<HashMap<String, usize>>),
}

/// Newer versions of KOReader number an element without its like, too: `p[1]` is `p`.
pub fn plain(pointer: &str) -> String {
    static FIRST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"([\w-])\[1\]").unwrap());
    FIRST.replace_all(pointer, "$1").into_owned()
}

fn number(name: &str) -> (&str, usize) {
    name.split_once('[').map_or((name, 1), |(tag, n)| (tag, n.trim_end_matches(']').parse().unwrap_or(1).max(1)))
}

/// The empty mark that foliate-js puts where a link leads to in a Kindle book.
fn is_mark(dom: Dom, n: NodeId) -> bool {
    dom.tag(n) == "a" && dom.attr(n, "id").is_some_and(|i| i.starts_with("filepos")) && dom.nodes(n).is_empty()
}

/// What an element of a FictionBook was called there.
fn fiction_name<'a>(dom: Dom<'a>, n: NodeId) -> &'a str {
    if dom.tag(n) == "img" { "image" } else { dom.attr(n, "class").and_then(|c| c.split_whitespace().next()).unwrap_or(dom.tag(n)) }
}

impl Layout {
    pub fn of(book: &Book) -> Self {
        let docs = (0..book.spine.len()).map(|i| crate::section::parse(book, i).ok());
        match book.kind {
            Kind::Epub => Self::Epub,
            Kind::Fiction => {
                let main = book.spine.iter().filter(|s| s.size > 0).count();
                Self::Fiction(docs.take(main).flatten().filter_map(|d| Some(fiction_name(Dom(&d), Dom(&d).children(body(Dom(&d))?).next()?).to_owned())).collect(), book.spine.len())
            }
            Kind::Mobi => {
                let mut guided = false;
                let counts = docs.enumerate().map(|(i, doc)| {
                    let mut count = HashMap::new();
                    let Some(doc) = doc else { return count };
                    let dom = Dom(&doc);
                    for n in body(dom).into_iter().flat_map(|b| dom.children(b)).filter(|&n| !is_mark(dom, n)) {
                        guided |= i == 0 && dom.tag(n) == "guide";
                        *count.entry(dom.tag(n).to_owned()).or_default() += 1;
                    }
                    count
                }).collect();
                Self::Mobi(if guided { "/html/body/body" } else { "/html/body" }, counts)
            }
        }
    }

    /// What of a section stands for all of it, and its name.
    fn root(&self, dom: Dom, section: usize) -> Option<(NodeId, String)> {
        let body = body(dom)?;
        Some(match self {
            Self::Epub => (body, format!("/body/DocFragment[{}]/body", section + 1)),
            Self::Mobi(path, _) => (body, (*path).to_owned()),
            Self::Fiction(tags, all) => {
                let root = dom.children(body).next()?;
                let Some(tag) = tags.get(section) else { return Some((root, format!("/FictionBook/body[{}]", section - tags.len() + 2))) };
                let nth = tags[..=section].iter().filter(|t| *t == tag).count();
                let step = if tags.iter().filter(|t| *t == tag).count() > 1 { format!("{tag}[{nth}]") } else { tag.clone() };
                (root, format!("/FictionBook/{}/{step}", if tags.len() < *all { "body[1]" } else { "body" }))
            }
        })
    }

    fn name<'a>(&self, dom: Dom<'a>, n: NodeId) -> &'a str {
        if matches!(self, Self::Fiction(..)) { fiction_name(dom, n) } else { dom.tag(n) }
    }

    /// How many of a kind are before a section, and in all, at the top of one page.
    fn beside(&self, section: usize, tag: &str) -> Option<(usize, usize)> {
        let Self::Mobi(_, counts) = self else { return None };
        let of = |some: &[HashMap<String, usize>]| some.iter().filter_map(|c| c.get(tag)).sum();
        Some((of(&counts[..section.min(counts.len())]), of(counts)))
    }

    /// Which chapter a place is in, from 0.
    pub fn section(&self, pointer: &str) -> Option<usize> {
        match self {
            Self::Epub => {
                let rest = pointer.strip_prefix("/body/DocFragment")?;
                match rest.strip_prefix('[') {
                    Some(n) => n.split(']').next()?.parse::<usize>().ok()?.checked_sub(1),
                    None => Some(0),
                }
            }
            Self::Fiction(tags, all) => {
                let mut parts = pointer.strip_prefix("/FictionBook/")?.split('/');
                let (_, body) = number(parts.next().filter(|b| b.starts_with("body"))?);
                if body > 1 {
                    return Some(tags.len() + body - 2).filter(|i| i < all);
                }
                let (tag, nth) = number(parts.next()?.split('.').next()?);
                tags.iter().enumerate().filter(|(_, t)| *t == tag).nth(nth - 1).map(|t| t.0)
            }
            Self::Mobi(_, counts) => {
                let mut parts = pointer.strip_prefix("/html/body")?.split('/').filter(|p| !p.is_empty()).peekable();
                parts.next_if_eq(&"body");
                let Some(step) = parts.next() else { return Some(0) };
                let (tag, nth) = number(step.split('.').next()?);
                let mut seen = 0;
                counts.iter().position(|c| {
                    seen += c.get(tag).copied().unwrap_or(0);
                    seen >= nth
                })
            }
        }
    }
}

fn path(dom: Dom, layout: &Layout, section: usize, mut n: NodeId) -> Option<String> {
    let ((root, name), mut parts) = (layout.root(dom, section)?, Vec::new());
    while n != root {
        let mut parent = dom.0.get_node(n)?.parent?;
        while dom.attr(parent, crate::marked::SKIP).is_some() {
            parent = dom.0.get_node(parent)?.parent?;
        }
        if dom.attr(n, crate::marked::SKIP).is_none() && !is_mark(dom, n) {
            let tag = layout.name(dom, n);
            let alike: Vec<NodeId> = children(dom.0, parent).into_iter().filter(|&c| layout.name(dom, c) == tag && !is_mark(dom, c)).collect();
            let (mut at, mut all) = (alike.iter().position(|&c| c == n)? + 1, alike.len());
            if parent == root && let Some((before, total)) = layout.beside(section, tag) {
                (at, all) = (at + before, total);
            }
            let tag = tag.to_lowercase();
            parts.push(if all == 1 { tag } else { format!("{tag}[{at}]") });
        }
        n = parent;
    }
    parts.push(name);
    parts.reverse();
    Some(parts.join("/"))
}

pub fn write(dom: Dom, layout: &Layout, section: usize, place: Place) -> Option<String> {
    let Some(_) = text(dom, place.node) else { return path(dom, layout, section, place.node) };
    let mut parent = dom.0.get_node(place.node)?.parent?;
    while dom.attr(parent, crate::marked::SKIP).is_some() {
        parent = dom.0.get_node(parent)?.parent?;
    }
    let base = path(dom, layout, section, parent)?;
    let runs = runs(dom, parent);
    let Some(k) = runs.iter().position(|r| r.contains(&place.node)) else { return Some(base) };
    let before: usize = runs[k].iter().take_while(|&&t| t != place.node).map(|&t| text(dom, t).map_or(0, str::len)).sum();
    let all: String = runs[k].iter().filter_map(|&t| text(dom, t)).collect();
    let at = count(&all, before + place.offset, is_kept(dom, parent));
    Some(if runs.len() == 1 { format!("{base}/text().{at}") } else { format!("{base}/text()[{}].{at}", k + 1) })
}

/// A place in a section, which `Layout::section` says it is in.
pub fn find(dom: Dom, layout: &Layout, section: usize, pointer: &str) -> Option<Place> {
    let (mut at, _) = layout.root(dom, section)?;
    let steps: Vec<&str> = pointer.split('/').filter(|p| !p.is_empty()).collect();
    // What is before a section's own.
    let skipped = match layout {
        Layout::Epub => 3,
        Layout::Fiction(tags, _) => if section < tags.len() { 3 } else { 2 },
        Layout::Mobi(..) => if steps.get(2) == Some(&"body") { 3 } else { 2 },
    };
    let root = at;
    let mut end = None;
    for part in steps.into_iter().skip(skipped) {
        // `p[2]`, `p`, `text()[2].17`, `p[2].17`.
        let (name, offset) = part.rsplit_once('.').and_then(|(n, o)| Some((n, Some(o.parse::<usize>().ok()?)))).unwrap_or((part, None));
        let (tag, number) = match name.split_once('[') {
            Some((tag, n)) => (tag, n.strip_suffix(']')?.parse::<usize>().ok()?.max(1)),
            None => (name, 0),
        };
        if tag == "text()" {
            end = Some((number, offset.unwrap_or(0)));
            break;
        }
        let before = if at == root { layout.beside(section, tag).map_or(0, |b| b.0) } else { 0 };
        at = children(dom.0, at).into_iter().filter(|&c| layout.name(dom, c).eq_ignore_ascii_case(tag) && !is_mark(dom, c)).nth(number.saturating_sub(1).checked_sub(before)?)?;
        if let Some(offset) = offset {
            // In all of its text.
            let mut left = offset;
            for (n, t) in dom.texts(at) {
                let long = t.chars().count();
                if left <= long {
                    return Some(Place { node: n, offset: byte(t, left, true) });
                }
                left -= long;
            }
        }
    }
    let Some((number, letters)) = end else { return Some(Place { node: at, offset: 0 }) };
    let runs = runs(dom, at);
    let said = |r: &&Vec<NodeId>| r.iter().any(|&t| !text(dom, t).unwrap_or_default().trim().is_empty());
    let run = if number > 0 { runs.get(number - 1)? } else { runs.iter().find(said).or(runs.first())? };
    let all: String = run.iter().filter_map(|&t| text(dom, t)).collect();
    let mut left = byte(&all, letters, is_kept(dom, at));
    for &t in run {
        let long = text(dom, t)?.len();
        if left <= long {
            return Some(Place { node: t, offset: left });
        }
        left -= long;
    }
    run.last().map(|&t| Place { node: t, offset: text(dom, t).map_or(0, str::len) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use blitz_dom::DocumentConfig;
    use blitz_html::HtmlDocument;

    #[test]
    fn places_go_and_come_back() {
        let html = "<html><body>\n <div>\n  <p>One  two</p>\n  <p>Three <b>four</b> five\n   six é seven</p></div><h1>End</h1></body></html>";
        let doc = HtmlDocument::from_html(html, DocumentConfig::default());
        let dom = Dom(&doc);
        for (word, pointer) in [("two", "/div/p[1]/text().4"), ("Three", "/div/p[2]/text()[1].0"), ("four", "/div/p[2]/b/text().0"), ("seven", "/div/p[2]/text()[2].12"), ("End", "/h1/text().0")] {
            let (node, text) = dom.texts(doc.root_element().id).into_iter().find(|t| t.1.contains(word)).unwrap();
            let place = Place { node, offset: text.find(word).unwrap() };
            let own = format!("/body/DocFragment[7]/body{pointer}");
            assert_eq!(write(dom, &Layout::Epub, 6, place).unwrap(), own);
            assert_eq!((Layout::Epub.section(&own), find(dom, &Layout::Epub, 6, &own)), (Some(6), Some(place)), "{word}");
        }
        assert!(find(dom, &Layout::Epub, 6, "/body/DocFragment[7]/body/div/p[9]/text().1").is_none());
    }
}
