//! Notes, which are shown over the page: which links lead to one, and how much of the chapter
//! there is the note. By foliate-js's footnotes.js and Readest's footnoteHeuristics.ts.

use crate::{
    cfi,
    dom::{Dom, set},
    epub,
};
use blitz_dom::{BaseDocument, NodeId, node::NodeData};
use blitz_html::HtmlDocument;
use regex::Regex;
use std::sync::LazyLock;

macro_rules! pattern {
    ($name:ident, $text:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a pattern"));
    };
}
// What the text of a link to a note is like: 1, [1], a1, 注1, ①, *, †.
pattern!(MARKER, r"(?i)^[（(［\[【〔〈〖]?\s*(?:[＊*※†‡]\s*[0-9０-９]*|(?:[a-zA-Z]{1,2}|(?:訳|原|編)?[注註](?:釈)?|Notes?)\s*[0-9０-９]+(?:[〜～~-][0-9０-９]+)?|[①-⑳㉑-㊿]|[0-9０-９]+(?:[〜～~-][0-9０-９]+)?)\s*[）)］\]】〕〉〗]?$");
pattern!(START, r"^\s*(?:[（(［\[【〔〈〖]?\s*(?:[＊*※†‡]\s*[0-9０-９]*|(?:[a-zA-Z]{1,2}|(?:訳|原|編)?[注註](?:釈)?|Notes?)\s*[0-9０-９]+|[①-⑳㉑-㊿]|[0-9０-９]+)\s*[）)］\]】〕〉〗]?[.、．\s\u{3000}])");
pattern!(WAY_BACK, r"(?i)^[（(［\[【〔〈〖]?\s*(?:(?:本文|解説|上)[へに]?)?(?:戻る|もどる|back|return|jump back)\s*[）)］\]】〕〉〗]?$|^[\^↩↑←⏎]$");
pattern!(NUMBERED, r"^[（(［\[【]?\s*([0-9０-９]+)\s*[）)］\]】]?[.、．\s]+\S");
pattern!(DIGITS, r"[0-9０-９]+");

const INLINE: [&str; 10] = ["a", "span", "sup", "sub", "em", "strong", "i", "b", "small", "big"];

impl Dom<'_> {
    /// Whether it stands above the line. Of a chapter that is laid out.
    pub fn raised(self, n: NodeId) -> bool {
        self.tag(n) == "sup" || {
            let align = self.0.resolved_style_value(n, "vertical-align");
            ["super", "top", "text-top"].contains(&&*align) || align.trim_end_matches("px").parse::<f32>().is_ok_and(|v| v > 0.0)
        }
    }

    /// Whether it is a mark that a note is told by: small and above the line, or a link.
    pub fn is_marker(self, n: NodeId) -> bool {
        MARKER.is_match(self.text(n).trim()) && (self.raised(n) || self.is(n, &["a"]) && self.attr(n, "href").is_some_and(|h| h.contains('#')))
    }

    fn leads_back(self, a: NodeId) -> bool {
        self.declared(a, &["backlink"])
            || self.has(a, "class", &["backlink", "footnote-backref", "reversefootnote"])
            || WAY_BACK.is_match(self.text(a).trim())
    }

    /// An inline element around a whole note's paragraphs.
    fn wraps_blocks(self, n: NodeId) -> bool {
        self.is(n, &INLINE) && self.children(n).any(|c| !self.is(c, &INLINE))
    }
}

/// A link that was pressed: what it takes to tell the note it leads to.
#[derive(Clone, Debug, Default)]
pub struct Reference {
    href: String,
    /// Its own, and of an empty anchor before it: where a note leads back to.
    ids: Vec<String>,
    text: String,
    /// The book says that it leads to a note.
    declared: bool,
    /// It looks like one: it stands above the line, or it is a number.
    raised: bool,
    number: bool,
}

impl Reference {
    pub fn of(doc: &BaseDocument, a: NodeId) -> Self {
        let dom = Dom(doc);
        let href = dom.attr(a, "href").unwrap_or_default().to_owned();
        let declared = |a| dom.declared(a, &["noteref", "biblioref", "glossref"]);
        let classes = ["duokan-footnote", "footnote-link", "footnote", "footnote-ref", "noteref"];
        // A cross-reference in the text goes where a note's own link does.
        let same = || {
            href.contains('#') && dom.links(doc.root_element().id).into_iter().any(|m| {
                dom.attr(m, "href") == Some(&href) && dom.declared(m, &["noteref"])
            })
        };
        let mut around = dom.children(a);
        let only = around.next().filter(|_| around.next().is_none());
        let raised = !dom.declared(a, &["backlink"]) && [Some(a), only, dom.parent(a)].into_iter().flatten().any(|n| dom.raised(n));
        let marker = |a: NodeId| MARKER.is_match(dom.text(a).trim());
        // Many numbers side by side are an index, or a list of chapters.
        let alone = || dom.up(a).skip(1).take(3).all(|n| dom.links(n).into_iter().filter(|&l| l != a && marker(l)).take(2).count() < 2);
        let before = dom.place(a).and_then(|(parent, i)| {
            let blank = |n: &NodeId| dom.tag(*n).is_empty() && dom.text(*n).trim().is_empty();
            let n = dom.nodes(parent)[..i].iter().rev().copied().find(|n| !blank(n))?;
            (dom.tag(n) == "a" && dom.attr(n, "href").is_none() && dom.text(n).trim().is_empty()).then_some(n)
        });
        Self {
            declared: declared(a) || dom.has(a, "class", &classes) || same(),
            raised,
            number: marker(a) && alone(),
            ids: [Some(a), before].into_iter().flatten().filter_map(|n| dom.attr(n, "id")).map(str::to_owned).collect(),
            text: dom.text(a),
            href,
        }
    }

    /// Whether it may lead to a note.
    pub fn is_note(&self) -> bool {
        self.declared || self.raised || self.number
    }

    /// A link in a note leads to another.
    pub fn followed(mut self) -> Self {
        self.declared = true;
        self
    }
}

/// The note in an attribute of a marker that is no link, as Chinese shops write them.
pub fn written(doc: &BaseDocument, at: NodeId) -> Option<String> {
    let dom = Dom(doc);
    let classes = ["js_readerFooterNote", "zhangyue-footnote", "duokan-footnote", "qqreader-footnote"];
    let marker = dom.up(at).find(|&n| dom.has(n, "class", &classes))?;
    if dom.up(at).any(|n| dom.tag(n) == "a" && dom.attr(n, "href").is_some()) {
        return None;
    }
    let picture = dom.inside(marker).into_iter().find(|&n| dom.tag(n) == "img");
    let said = [(Some(marker), "data-wr-footernote"), (Some(marker), "zy-footnote"), (picture, "alt"), (Some(marker), "alt"), (Some(at), "alt")];
    said.into_iter().filter_map(|(n, name)| dom.attr(n?, name)).find(|v| !v.trim().is_empty()).map(str::to_owned)
}

/// Part of a chapter: some of the nodes in an element.
#[derive(Clone, Debug, PartialEq)]
pub struct Extract {
    inside: NodeId,
    from: usize,
    to: usize,
}

/// An id whatever its number is.
fn unnumbered(id: &str) -> String {
    DIGITS.replace_all(id, "#").into_owned()
}

/// Whether an element after a note is the next one, not more of it.
fn is_next(dom: Dom, next: NodeId, note: NodeId) -> bool {
    if dom.is(next, &["li", "aside", "dt"])
        || dom.declared(next, &["footnote", "endnote", "biblioentry"])
        || dom.has(next, "epub:type", &["rearnote"])
    {
        return true;
    }
    // Its id is the note's with another number, or it has one where the note has none.
    if let Some(id) = dom.attr(next, "id").filter(|id| !id.is_empty())
        && dom.attr(note, "id").filter(|id| !id.is_empty()).is_none_or(|own| own != id && unnumbered(own) == unnumbered(id))
    {
        return true;
    }
    let inside = dom.inside(next);
    if inside.iter().any(|&a| dom.tag(a) == "a" && (dom.attr(a, "id").is_some() || dom.attr(a, "name").is_some())) || START.is_match(&dom.text(next)) {
        return true;
    }
    let anchors: Vec<NodeId> = inside.iter().copied().filter(|&a| dom.tag(a) == "a").collect();
    if anchors.iter().any(|&a| !dom.leads_back(a)) {
        return true;
    }
    let first = |n| dom.links(n).first().and_then(|&a| dom.attr(a, "href"));
    matches!((first(note), first(next)), (Some(a), Some(b)) if a != b)
}

/// A long note can be a `p` of class `note` and plain ones after it, up to the next note, unless
/// they speak of either: then they are the text the notes are set in.
fn end_of_long(dom: Dom, note: NodeId) -> Option<NodeId> {
    let cites = |a: NodeId, note: NodeId| {
        let href = dom.attr(a, "href").unwrap_or_default();
        let id = epub::resolve("", href).1;
        let named = |id: &str| [note].into_iter().chain(dom.inside(note)).any(|n| dom.attr(n, "id") == Some(id) || dom.attr(n, "name") == Some(id));
        href.starts_with("kindle:") || href.starts_with("filepos:") || id.is_some_and(|id| named(&id))
    };
    if dom.tag(note) != "p" || dom.attr(note, "hidden").is_some() {
        return None;
    }
    let plain = |n: NodeId| dom.tag(n) == "p" && !dom.has(n, "class", &["note"]);
    let more: Vec<NodeId> = dom.following(note).take_while(|&n| plain(n)).collect();
    let next = dom.following(note).nth(more.len()).filter(|&n| !more.is_empty() && dom.has(n, "class", &["note"]) && is_next(dom, n, note))?;
    let links = more.into_iter().flat_map(|n| dom.links(n));
    (!links.into_iter().any(|a| cites(a, next) || cites(a, note))).then_some(next)
}

/// Whether a note begins with the number that leads to it, with its text in another block.
fn is_numbered(dom: Dom, note: NodeId, reference: &Reference) -> bool {
    let Some(number) = DIGITS.find(&reference.text).filter(|_| dom.wraps_blocks(note)) else { return false };
    let (mut text, mut last) = (String::new(), None);
    for (n, content) in dom.texts(note) {
        let block = dom.up(dom.parent(n).unwrap_or(note)).find(|&b| b == note || !dom.is(b, &INLINE));
        if last.replace(block).is_some_and(|l| l != block) {
            text.push(' ');
        }
        text += content;
    }
    NUMBERED.captures(text.trim()).is_some_and(|c| c[1] == *number.as_str())
}

/// The note a link leads to, in the chapter it leads to. None when it is something else.
pub fn find(doc: &BaseDocument, fragment: Option<&str>, reference: &Reference) -> Option<Extract> {
    let dom = Dom(doc);
    let body = dom.children(doc.root_element().id).find(|&n| dom.tag(n) == "body")?;
    let contents = |n: NodeId| Extract { inside: n, from: 0, to: dom.nodes(n).len() };
    let through = |first: NodeId, last: NodeId| Some(Extract { inside: dom.parent(first)?, from: dom.place(first)?.1, to: dom.place(last)?.1 + 1 });
    let Some(target) = fragment.and_then(|f| crate::section::target(doc, f)) else {
        return reference.declared.then(|| contents(body));
    };
    // Out of what is within a line, to the paragraph.
    let mut el = target;
    if !dom.wraps_blocks(target) {
        el = dom.up(target).find(|&n| !dom.is(n, &INLINE))?;
        if el == body {
            el = dom.following(target).next().filter(|&n| !dom.is(n, &INLINE)).or(reference.declared.then_some(target))?;
        }
    }
    // A number alone is a guess, which the note has to bear out.
    let guess = !reference.declared && !reference.raised;
    if dom.is(el, &["li", "aside"]) {
        return Some(contents(el));
    }
    if dom.tag(el) == "dt" {
        return through(el, dom.following(el).take_while(|&n| dom.tag(n) == "dd").last().unwrap_or(el));
    }
    if let Some(item) = dom.up(el).find(|&n| dom.tag(n) == "li") {
        return Some(contents(item));
    }
    if let Some(note) = dom.up(el).find(|&n| dom.has(n, "class", &["note"])) {
        return match end_of_long(dom, note).and_then(|next| dom.place(next)) {
            Some((inside, to)) => Some(Extract { inside, from: dom.place(note)?.1, to }),
            None => Some(contents(note)),
        };
    }
    if guess && dom.children(el).count() > 3 {
        let leads_back = || {
            dom.tag(el) == "p" && reference.href.starts_with('#')
                && dom.links(el).into_iter().any(|a| {
                    let (path, id) = epub::resolve("", dom.attr(a, "href").unwrap_or_default());
                    path.is_empty() && id.is_some_and(|id| reference.ids.contains(&id))
                })
        };
        return if leads_back() || is_numbered(dom, el, reference) { through(el, el) } else { None };
    }
    if dom.inside(el).into_iter().any(|n| dom.tag(n) == "a") {
        let (inside, from) = dom.place(el)?;
        let next = dom.following(el).find(|&n| is_next(dom, n, el)).and_then(|n| dom.place(n));
        return Some(Extract { inside, from, to: next.map_or(dom.nodes(inside).len(), |n| n.1) });
    }
    if guess && !is_numbered(dom, el, reference) {
        return None;
    }
    if dom.text(el).trim().is_empty() && dom.children(el).next().is_none() {
        return dom.parent(el).map(contents);
    }
    through(el, el)
}

/// Hides all of a chapter but a part of it. The rest stays where it is, so a CFI of the part is one
/// of the chapter. What the part is in keeps its looks, but not where the book put it: hidden in
/// the text, or in the margin.
pub fn leave(doc: &mut HtmlDocument, part: &Extract) {
    let dom = Dom(doc);
    let chain: Vec<NodeId> = dom.up(part.inside).take_while(|&n| dom.tag(n) != "body").collect();
    let body = chain.last().map_or(Some(part.inside), |&n| dom.parent(n));
    // What stays at each level: the part, then what it is in.
    let mut kept = part.from..part.to;
    let (mut elements, mut texts) = (Vec::new(), Vec::new());
    for &level in chain.iter().chain(&body) {
        for (_, &n) in dom.nodes(level).iter().enumerate().filter(|(i, _)| !kept.contains(i)) {
            match dom.0.get_node(n).map(|n| &n.data) {
                Some(NodeData::Element(_)) => elements.push(n),
                Some(NodeData::Text(t)) if !t.content.trim().is_empty() => texts.push(n),
                _ => {}
            }
        }
        kept = dom.place(level).map_or(0..0, |(_, i)| i..i + 1);
    }
    let styles: Vec<(NodeId, String)> = chain.iter().map(|&n| {
        let list = if dom.is(n, &["ol", "ul"]) { "padding-inline-start: 0 !important;" } else { "" };
        (n, format!(
            "{}; display: block !important; visibility: visible !important; position: static !important; float: none !important;
            margin: 0 !important; width: auto !important; height: auto !important; min-width: 0 !important; min-height: 0 !important;
            max-width: none !important; max-height: none !important; {list}",
            dom.attr(n, "style").unwrap_or_default().trim_end_matches(';')
        ))
    }).collect();
    for n in elements {
        set(doc, n, "style", "display: none !important");
    }
    for n in texts {
        doc.mutate().set_node_text(n, "");
    }
    for (n, style) in styles {
        set(doc, n, "style", &style);
    }
}

/// The paragraph a link leads to, which is marked for a moment after the jump.
pub fn block_at(doc: &BaseDocument, target: NodeId) -> Option<(cfi::Place, cfi::Place)> {
    let dom = Dom(doc);
    let blocks = ["p", "li", "blockquote", "dd", "dt", "h1", "h2", "h3", "h4", "h5", "h6"];
    let says = |n: &NodeId| !dom.text(*n).trim().is_empty();
    let block = dom.up(target).find(|&n| dom.is(n, &blocks)).unwrap_or(target);
    let block = [block].into_iter().find(says)
        .or_else(|| dom.parent(block).filter(|&p| dom.tag(p) != "body" && says(&p)))
        .or_else(|| dom.following(block).find(says))?;
    let texts = dom.texts(block);
    let (first, last) = (texts.first()?, texts.last()?);
    Some((cfi::Place { node: first.0, offset: 0 }, cfi::Place { node: last.0, offset: last.1.len() }))
}

/// Shows a part that the book hides: it would show it by a script.
pub fn unhide(doc: &mut HtmlDocument, part: &Extract) {
    let nodes = Dom(doc).nodes(part.inside)[part.from..part.to].to_vec();
    for n in nodes {
        if Dom(doc).tag(n).is_empty() {
            continue;
        }
        let own = Dom(doc).attr(n, "style").unwrap_or_default().trim_end_matches(';').to_owned();
        set(doc, n, "style", &format!("{own}; display: block !important; visibility: visible !important"));
    }
}

/// A page that says only this.
pub fn page_of(text: &str) -> String {
    let text = text.replace('&', "&amp;").replace('<', "&lt;");
    format!("<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><title/></head><body><p>{text}</p></body></html>")
}
