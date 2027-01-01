//! A book of one HTML, of a web page or of Markdown: a section for each `<h1>`, and contents of its headings, as Readest's
//! htmlBook.ts and html.ts make it.

use super::language_of;
use crate::{Result, dom::Dom, epub::{Identifier, Kind, Made, MadeItem, Metadata, TocItem}};
use base64::Engine;
use blitz_dom::{NodeId, node::NodeData};
use blitz_html::HtmlDocument;
use regex::{Captures, Regex, bytes};
use std::{collections::{HashMap, HashSet}, sync::LazyLock};

pub const STYLE: &str = r"
img { max-width: 100%; height: auto; }
pre { white-space: pre-wrap; overflow-wrap: break-word; }
pre, code { font-family: monospace; }
table { border-collapse: collapse; }
th, td { border: 1px solid currentColor; padding: 0.2em 0.5em; }
blockquote { margin-inline: 1em; }
.md-footnotes { margin-block-start: 2em; font-size: 0.9em; }
.md-footnotes hr { width: 30%; margin-inline-start: 0; border: 0; border-top: 1px solid currentColor; opacity: 0.4; }
sup a, .footnote-backref { text-decoration: none; }
.footnote-backref { margin-inline-start: 0.4em; }
";

/// What stays of a page that anyone may have written.
const TAGS: [&str; 41] = [
    "h1", "h2", "h3", "h4", "h5", "h6", "p", "br", "hr", "blockquote", "pre", "code", "strong", "em", "b", "i", "u", "s", "del", "ins", "sup", "sub", "span", "ul", "ol", "li", "dl", "dt", "dd", "table", "thead",
    "tbody", "tr", "th", "td", "a", "img", "figure", "figcaption", "section", "",
];
/// And of its formulas, where they may stay.
const MATHS: [&str; 34] = [
    "math", "menclose", "merror", "mfenced", "mfrac", "mi", "mlabeledtr", "mmultiscripts", "mn", "mo", "mover", "mpadded", "mphantom", "mprescripts", "mroot", "mrow", "ms", "mspace", "msqrt", "mstyle", "msub", "msubsup", "msup",
    "mtable", "mtd", "mtext", "mtr", "munder", "munderover", "semantics", "none", "maction", "annotation", "annotation-xml",
];
const MATH_ATTRIBUTES: [&str; 12] = ["display", "displaystyle", "mathvariant", "accent", "stretchy", "linethickness", "columnalign", "open", "close", "width", "xmlns", "fence"];
const ATTRIBUTES: [&str; 8] = ["href", "src", "alt", "title", "colspan", "rowspan", "id", "class"];
/// These go with all that is in them; the rest leave it.
const GONE: [&str; 17] = ["script", "style", "iframe", "object", "embed", "form", "input", "head", "title", "template", "noscript", "svg", "math", "audio", "video", "textarea", "select"];
const EMPTY: [&str; 3] = ["br", "hr", "img"];

pub fn parse(html: &str) -> HtmlDocument {
    HtmlDocument::from_html(html, crate::section::unseen())
}

pub fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

#[derive(Clone, Copy, PartialEq)]
enum Clean {
    No,
    Yes,
    /// Publisher abstracts use both HTML and JATS names.
    Abstract,
    /// But for formulas.
    ButMaths,
}

/// An element and what is in it as XHTML; only what may stay, if asked. Ids that are given stand for their own.
fn write(dom: Dom, n: NodeId, clean: Clean, ids: &HashMap<NodeId, String>, out: &mut String) {
    // Readability takes a heading beside a few words, as wikis have it, for nothing.
    let n = if clean != Clean::No { n } else { wrapped_heading(dom, n).unwrap_or(n) };
    let Some(node) = dom.0.get_node(n) else { return };
    match &node.data {
        NodeData::Text(t) => *out += &escape(&t.content),
        NodeData::Element(e) => {
            let tag = &*e.name.local;
            let tag = if clean == Clean::Abstract {
                match tag.strip_prefix("jats:").unwrap_or(tag) {
                    "italic" => "i",
                    "bold" => "b",
                    "break" => "br",
                    other => other,
                }
            } else { tag };
            let math = clean == Clean::ButMaths && MATHS.contains(&tag);
            let cleans = clean != Clean::No;
            if cleans && !math && GONE.contains(&tag) || dom.has(n, "class", &["sf-hidden"]) || matches!(tag, "script" | "style") {
                return;
            }
            let kept = !cleans || math || TAGS.contains(&tag);
            if kept {
                *out += "<";
                *out += tag;
                if let Some(id) = ids.get(&n) {
                    *out += &format!(" id=\"{}\"", escape(id));
                }
                for a in e.attrs().iter().filter(|a| if cleans { ATTRIBUTES.contains(&&*a.name.local) || math && MATH_ATTRIBUTES.contains(&&*a.name.local) } else { a.name.local.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c)) }) {
                    if &*a.name.local == "id" && ids.contains_key(&n) || a.value.trim_start().to_ascii_lowercase().starts_with("javascript:") {
                        continue;
                    }
                    *out += &format!(" {}=\"{}\"", &*a.name.local, escape(&a.value));
                }
                *out += if EMPTY.contains(&tag) { "/>" } else { ">" };
            }
            dom.nodes(n).iter().for_each(|&c| write(dom, c, clean, ids, out));
            if kept && !EMPTY.contains(&tag) {
                *out += &format!("</{tag}>");
            }
        }
        _ => {}
    }
}

fn wrapped_heading(dom: Dom, n: NodeId) -> Option<NodeId> {
    if dom.tag(n) != "div" {
        return None;
    }
    let mut notable = dom.inside(n).into_iter().filter(|&c| dom.is(c, &["h1", "h2", "h3", "h4", "h5", "h6", "img", "picture", "svg", "video", "audio"]));
    let heading = notable.next().filter(|&h| dom.tag(h).starts_with('h') && dom.parent(h) == Some(n) && notable.next().is_none())?;
    let long = |n| dom.text(n).trim().encode_utf16().count();
    (long(n) < long(heading) + 25).then_some(heading)
}

pub fn body(dom: Dom) -> Option<NodeId> {
    let root = dom.0.root_element().id;
    dom.children(root).find(|&n| dom.tag(n) == "body")
}

pub fn sanitized(html: &str) -> String {
    cleaned(html, Clean::Yes)
}

pub(crate) fn sanitized_abstract(html: &str) -> String {
    cleaned(html, Clean::Abstract)
}

/// The same, with its formulas.
pub fn sanitized_with_maths(html: &str) -> String {
    cleaned(html, Clean::ButMaths)
}

fn cleaned(html: &str, clean: Clean) -> String {
    let doc = parse(html);
    let dom = Dom(&doc);
    let mut out = String::new();
    for &n in body(dom).into_iter().flat_map(|b| dom.nodes(b)) {
        write(dom, n, clean, &HashMap::new(), &mut out);
    }
    out
}

/// Notes of a text, by what they are called, and what writes a chapter's own list of them.
pub trait Notes {
    fn number(&self, html: String, section: usize, id: &mut dyn FnMut(String) -> String) -> String;
}

pub struct NoNotes;

impl Notes for NoNotes {
    fn number(&self, html: String, _: usize, _: &mut dyn FnMut(String) -> String) -> String {
        html
    }
}

/// Files that a book's pages name, by path.
pub type Files = Box<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// `safe` has been cleaned. Its pictures are files relative to `folder`.
pub fn book(safe: &str, mut metadata: Metadata, rtl: bool, folder: &str, files: Option<Files>, cover: Option<Vec<u8>>, notes: &dyn Notes) -> Made {
    static HREF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r##" href="#([^"]+)""##).unwrap());
    static ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<[^<>]+ id="([^"]+)""#).unwrap());
    let doc = parse(safe);
    let dom = Dom(&doc);
    let top: Vec<NodeId> = body(dom).map(|b| dom.nodes(b).to_vec()).unwrap_or_default();
    let all: Vec<NodeId> = body(dom).map(|b| dom.inside(b)).unwrap_or_default();
    if metadata.languages.is_empty() {
        metadata.languages.push(language_of(&body(dom).map(|b| dom.text(b)).unwrap_or_default()));
    }

    // No id twice, and one for each heading.
    let originals: HashSet<&str> = all.iter().filter_map(|&n| dom.attr(n, "id")).collect();
    let mut used = HashSet::new();
    let mut unique = |base: String| {
        let (mut id, mut n) = (base.clone(), 1);
        while used.contains(&id) || id != base && originals.contains(&*id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        used.insert(id.clone());
        id
    };
    let mut ids = HashMap::new();
    for &n in &all {
        if let Some(id) = dom.attr(n, "id").filter(|id| !id.is_empty()) {
            ids.insert(n, unique(id.to_owned()));
        }
    }
    let headings: Vec<(NodeId, usize)> = all.iter().filter_map(|&n| Some((n, dom.tag(n).strip_prefix('h')?.parse().ok().filter(|l| (1..=6).contains(l))?))).collect();
    for (n, _) in &headings {
        if !ids.contains_key(n) {
            ids.insert(*n, unique(slug(&dom.text(*n))));
        }
    }

    let is_element = |n: NodeId| dom.0.get_node(n).is_some_and(|n| n.element_data().is_some());
    let full = |group: &[NodeId]| group.iter().any(|&n| is_element(n) || !dom.text(n).trim().is_empty());
    let (mut groups, mut now) = (Vec::new(), Vec::new());
    for n in top {
        if dom.tag(n) == "h1" {
            if full(&now) {
                groups.push(std::mem::take(&mut now));
            }
            now.clear();
        }
        now.push(n);
    }
    if full(&now) || groups.is_empty() {
        groups.push(now);
    }
    let mut section_of = HashMap::new();
    // As they are written there, each names the kind of its elements again.
    let tops: Vec<u64> = groups.iter().map(|g| g.iter().filter(|&&n| is_element(n)).count() as u64 * 37).collect();
    let mut parts: Vec<String> = groups.iter().enumerate().map(|(i, group)| {
        let mut out = String::new();
        for &n in group {
            for c in [n].into_iter().chain(dom.inside(n)) {
                section_of.insert(c, i);
            }
            write(dom, n, Clean::No, &ids, &mut out);
        }
        notes.number(out, i, &mut unique)
    }).collect();

    let mut toc = Vec::new();
    let mut levels: Vec<usize> = Vec::new();
    for (n, level) in &headings {
        let label = dom.text(*n).trim().to_owned();
        if label.is_empty() {
            continue;
        }
        levels.retain(|l| l < level);
        toc.push(TocItem { label, section: section_of.get(n).copied().unwrap_or(0), fragment: ids.get(n).cloned(), depth: levels.len() });
        levels.push(*level);
    }
    let page = |i: usize| format!("{folder}part{i:04}.xhtml");
    let places: HashMap<String, usize> = parts.iter().enumerate().flat_map(|(i, p)| ID.captures_iter(p).map(move |c| (c[1].to_owned(), i)).collect::<Vec<_>>()).collect();
    for (i, part) in parts.iter_mut().enumerate() {
        *part = HREF.replace_all(part, |c: &Captures| match places.get(&c[1]) {
            Some(&to) if to != i => format!(" href=\"part{to:04}.xhtml#{}\"", &c[1]),
            _ => c[0].to_owned(),
        }).into_owned();
    }
    let dir = if rtl { " dir=\"rtl\"" } else { "" };
    let pages: HashMap<String, String> = parts.into_iter().enumerate().map(|(i, inner)| {
        (page(i), format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"{dir}><head><meta charset=\"utf-8\"/><style>{STYLE}</style></head><body>{inner}</body></html>"))
    }).collect();
    let spine = (0..pages.len()).map(|i| MadeItem { path: page(i), xhtml: true, size: pages[&page(i)].len() as u64 + tops[i] }).collect();
    // A document that came with its pictures has the first of them for a cover.
    let first = all.iter().filter(|&&n| dom.tag(n) == "img").find_map(|&n| dom.attr(n, "src")).filter(|_| files.is_some()).map(|src| crate::epub::resolve(&page(0), src).0);
    let picture = if cover.is_some() { Some("cover".into()) } else { first };
    let read = move |path: &str| match (path, &cover) {
        ("cover", Some(cover)) => Some(cover.clone()),
        _ => pages.get(path).map(|p| p.clone().into_bytes()).or_else(|| files.as_ref()?(path)),
    };
    Made { metadata, spine, toc, cover: picture, kind: Kind::Epub, read: Box::new(read) }
}

fn slug(text: &str) -> String {
    let kept: String = text.to_lowercase().trim().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-' || c.is_whitespace()).collect();
    let words = kept.split(|c: char| c.is_whitespace() || c == '_').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    let words = words.trim_matches('-');
    if words.is_empty() { "section".into() } else { words.to_owned() }
}

pub fn file_as_id(name: &str) -> Vec<Identifier> {
    vec![Identifier { scheme: None, value: name.to_owned() }]
}

/// What is in an element, as it is written.
pub fn inner(dom: Dom, n: NodeId) -> String {
    let mut out = String::new();
    dom.nodes(n).iter().for_each(|&c| write(dom, c, Clean::No, &HashMap::new(), &mut out));
    out
}

/// A page as it can be read again. What was hidden when it was saved stays so; scripts say nothing here.
fn written(dom: Dom, title: &str) -> String {
    let mut whole = format!("<html><head><title>{}</title></head><body>", escape(title));
    for &n in body(dom).into_iter().flat_map(|b| dom.nodes(b)) {
        write(dom, n, Clean::No, &HashMap::new(), &mut whole);
    }
    whole + "</body></html>"
}

/// The article of a page, without what is around it: its title, who wrote it, and the article.
fn article(whole: &str, url: Option<&str>) -> Option<(String, Option<String>, String)> {
    let found = dom_smoothie::Readability::new(whole, url, Some(dom_smoothie::Config::default())).ok()?.parse().ok()?;
    let by = found.byline.map(|b| b.trim().to_owned()).filter(|b| !b.is_empty());
    Some((found.title.trim().to_owned(), by, found.content.to_string()))
}

/// The same of a page as it came from the web.
pub fn readable(page: &str, url: Option<&str>) -> Option<(String, Option<String>, String)> {
    let doc = parse(page);
    let dom = Dom(&doc);
    let title = dom.inside(doc.root_element().id).into_iter().find(|&n| dom.tag(n) == "title").map(|n| dom.text(n).trim().to_owned()).unwrap_or_default();
    article(&written(dom, &title), url).filter(|a| !a.2.trim().is_empty())
}

pub fn open(bytes: &[u8], name: &str) -> Result<Made> {
    let saved = Saved::read(bytes)?;
    let html = saved.as_ref().map_or_else(|| crate::epub::decode(bytes), |s| s.html.clone());
    let doc = parse(&html);
    let dom = Dom(&doc);
    let root = doc.root_element().id;
    let all = dom.inside(root);
    let title = all.iter().find(|&&n| dom.tag(n) == "title").map(|&n| dom.text(n).trim().to_owned()).unwrap_or_default();
    let of = |name| dom.attr(root, name).filter(|v| !v.trim().is_empty()).map(|v| v.trim().to_lowercase());
    let rtl = of("dir").or_else(|| dom.attr(body(dom)?, "dir").map(str::to_lowercase)).as_deref() == Some("rtl");
    // A page that has no article is shown whole.
    let whole = written(dom, &title);
    let (found, _, content) = article(&whole, None).unwrap_or_default();
    let mut safe = sanitized(if content.trim().is_empty() { &whole } else { &content });
    if let Some(saved) = &saved {
        safe = saved.put_pictures_in(&safe);
    }
    let bare = name.rsplit_once('.').map_or(name, |n| n.0);
    let metadata = Metadata {
        title: [found, title, bare.to_owned()].into_iter().find(|t| !t.is_empty()).unwrap_or_default(),
        identifiers: file_as_id(name),
        languages: dom.attr(root, "lang").map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).into_iter().collect(),
        ..Metadata::default()
    };
    Ok(book(&safe, metadata, rtl, "", None, None, &NoNotes))
}

/// A page saved as one file with what is on it (MHTML).
struct Saved {
    html: String,
    location: String,
    pictures: HashMap<String, String>,
}

type Headers = HashMap<String, String>;

fn headers(block: &[u8]) -> Headers {
    static FOLDED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\r?\n[ \t]+").unwrap());
    let block = String::from_utf8_lossy(block).into_owned();
    FOLDED.replace_all(&block, " ").lines().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_lowercase(), v.trim().to_owned())).collect()
}

fn split(part: &[u8]) -> (Headers, &[u8]) {
    static BLANK: LazyLock<bytes::Regex> = LazyLock::new(|| bytes::Regex::new(r"\r?\n\r?\n").unwrap());
    match BLANK.find(part) {
        Some(m) => (headers(&part[..m.start()]), &part[m.end()..]),
        None => (headers(part), &[]),
    }
}

fn parameter(value: &str, name: &str) -> Option<String> {
    let c = Regex::new(&format!(r#"(?i){name}\s*=\s*(?:"([^"]*)"|([^;\s]+))"#)).ok()?.captures(value)?;
    Some(c.get(1).or(c.get(2))?.as_str().to_owned())
}

fn unpacked(headers: &Headers, body: &[u8]) -> Vec<u8> {
    match headers.get("content-transfer-encoding").map(|e| e.to_lowercase()).as_deref() {
        Some("base64") => {
            let text: Vec<u8> = body.iter().copied().filter(|b| !b.is_ascii_whitespace()).collect();
            base64::engine::general_purpose::STANDARD.decode(text).unwrap_or_default()
        }
        Some("quoted-printable") => {
            let (mut out, mut i) = (Vec::new(), 0);
            while i < body.len() {
                if body[i] == b'=' {
                    if body[i + 1..].starts_with(b"\r\n") || body[i + 1..].starts_with(b"\n") {
                        i += if body[i + 1] == b'\r' { 3 } else { 2 };
                        continue;
                    }
                    if let Some(byte) = body.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok()) {
                        out.push(byte);
                        i += 3;
                        continue;
                    }
                }
                out.push(body[i]);
                i += 1;
            }
            out
        }
        _ => body.to_vec(),
    }
}

impl Saved {
    fn read(bytes: &[u8]) -> Result<Option<Self>> {
        static HEADER: LazyLock<bytes::Regex> = LazyLock::new(|| bytes::Regex::new(r"^[!-9;-~]+:").unwrap());
        if !HEADER.is_match(&bytes[..bytes.len().min(256)]) {
            return Ok(None);
        }
        let (top, rest) = split(bytes);
        let kind = top.get("content-type").cloned().unwrap_or_default();
        let Some(boundary) = parameter(&kind, "boundary").filter(|_| kind.to_lowercase().starts_with("multipart/related")) else { return Ok(None) };
        let between = bytes::Regex::new(&format!(r"(?-u)(?:^|\r?\n)--{}([^\n]*)(?:\n|$)", regex::escape(&boundary))).map_err(|e| e.to_string())?;
        let marks: Vec<_> = between.captures_iter(rest).map(|c| (c.get(0).map(|m| (m.start(), m.end())).unwrap_or_default(), c[1].starts_with(b"--"))).collect();
        let parts: Vec<_> = marks.iter().enumerate().filter(|(_, m)| !m.1).map(|(i, m)| split(&rest[m.0.1..marks.get(i + 1).map_or(rest.len(), |n| n.0.0.max(m.0.1))])).collect();
        let page = parts.iter().find(|p| p.0.get("content-type").is_some_and(|t| t.to_lowercase().starts_with("text/html"))).ok_or("There is no page in this file")?;
        let base = top.get("content-location").cloned().unwrap_or_default();
        let location = page.0.get("content-location").map_or(base.clone(), |l| absolute(l, &base));
        let under = if base.is_empty() { &location } else { &base };
        let mut pictures = HashMap::new();
        for (headers, body) in &parts {
            let kind = headers.get("content-type").map(|t| t.split(';').next().unwrap_or_default().trim().to_lowercase()).unwrap_or_default();
            if !kind.starts_with("image/") {
                continue;
            }
            let data = format!("data:{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(unpacked(headers, body)));
            if let Some(l) = headers.get("content-location") {
                pictures.insert(absolute(l, under), data.clone());
            }
            if let Some(id) = headers.get("content-id") {
                pictures.insert(format!("cid:{}", id.trim_matches(['<', '>'])), data);
            }
        }
        let charset = page.0.get("content-type").and_then(|t| parameter(t, "charset")).and_then(|c| encoding_rs::Encoding::for_label(c.as_bytes())).unwrap_or(encoding_rs::UTF_8);
        let html = charset.decode(&unpacked(&page.0, page.1)).0.into_owned();
        Ok(Some(Self { html, location, pictures }))
    }

    fn put_pictures_in(&self, html: &str) -> String {
        static SRC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#" src="([^"]*)""#).unwrap());
        SRC.replace_all(html, |c: &Captures| {
            let src = c[1].replace("&amp;", "&");
            let data = self.pictures.get(&src).or_else(|| self.pictures.get(&absolute(&src, &self.location)));
            data.map_or_else(|| c[0].to_owned(), |d| format!(" src=\"{d}\""))
        }).into_owned()
    }
}

fn absolute(url: &str, base: &str) -> String {
    url::Url::options().base_url(url::Url::parse(base).ok().as_ref()).parse(url).map_or_else(|_| url.to_owned(), String::from)
}
