//! FictionBook, as foliate-js shows it (fb2.js): its own elements become those of HTML.

use crate::{Result, epub::{Identifier, Kind, Made, MadeItem, Metadata, TocItem}};
use base64::Engine;
use roxmltree::{Document, Node, ParsingOptions};
use std::collections::HashMap;

const XLINK: &str = "http://www.w3.org/1999/xlink";

const STYLE: &str = r#"@namespace epub "http://www.idpf.org/2007/ops";
body > img, section > img { display: block; margin: auto; }
.title h1 { text-align: center; }
body > section > .title, body.notesBodyType > .title { margin: 3em 0; }
body.notesBodyType > section .title h1 { text-align: start; }
body.notesBodyType > section .title { margin: 1em 0; }
p { text-indent: 1em; margin: 0; }
:not(p) + p, p:first-child { text-indent: 0; }
.stanza { text-indent: 0; margin: 1em 0; }
.text-author, .date { text-align: end; }
.text-author:before { content: "—"; }
table { border-collapse: collapse; }
td, th { padding: .25em; }
a[epub|type~="noteref"] { font-size: .75em; vertical-align: super; }
body:not(.notesBodyType) > .title, body:not(.notesBodyType) > .epigraph { margin: 3em 0; }
"#;

/// Which elements are known somewhere: what is not is left out, with all that is in it.
#[derive(Clone, Copy)]
enum In {
    Style,
    Table,
    Row,
    Poem,
    Title,
    Section,
    Body,
    Nothing,
}

enum To {
    Picture,
    Link,
    Element(&'static str, In, &'static [&'static str]),
}

fn known(inside: In, name: &str) -> Option<To> {
    use In::*;
    let cell = &["colspan", "rowspan", "align", "valign"][..];
    let to = |tag, inside| Some(To::Element(tag, inside, &[]));
    match (inside, name) {
        (Style | Section | Body, "image") => Some(To::Picture),
        (Style, "a") => Some(To::Link),
        (Style, "strong") => to("strong", Style),
        (Style, "emphasis") => to("em", Style),
        (Style, "style") => to("span", Style),
        (Style, "strikethrough") => to("s", Style),
        (Style, "sub") => to("sub", Style),
        (Style, "sup") => to("sup", Style),
        (Style, "code") => to("code", Style),
        (Table, "tr") => Some(To::Element("tr", Row, &["align"])),
        (Row, "th") => Some(To::Element("th", Style, cell)),
        (Row, "td") => Some(To::Element("td", Style, cell)),
        (Poem | Section, "epigraph") => to("blockquote", Section),
        (Poem | Section, "subtitle") => to("h2", Style),
        (Poem | Section, "text-author") | (Poem, "date") | (Section, "p") => to("p", Style),
        (Poem, "stanza") => to("div", Poem),
        (Poem, "v") => to("div", Style),
        (Title, "p") => to("h1", Style),
        (Title | Section, "empty-line") => to("br", Nothing),
        (Section, "title") => to("header", Title),
        (Section, "annotation") => to("aside", Nothing),
        (Section | Body, "section") => to("section", Section),
        (Section, "poem") => to("blockquote", Poem),
        (Section, "cite") => to("blockquote", Section),
        (Section, "table") => to("table", Table),
        (Body, "title") => to("section", Title),
        (Body, "epigraph") => to("section", Section),
        _ => None,
    }
}

fn escaped(s: &str, quotes: bool, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => *out += "&amp;",
            '<' => *out += "&lt;",
            '>' => *out += "&gt;",
            '"' if quotes => *out += "&quot;",
            c => out.push(c),
        }
    }
}

struct Writer<'a> {
    /// In which section each id is.
    ids: &'a HashMap<&'a str, usize>,
    pictures: &'a HashMap<&'a str, String>,
    /// Which of its parts' titles the contents lead to.
    titles: &'a HashMap<roxmltree::NodeId, usize>,
}

impl Writer<'_> {
    fn write(&self, n: Node, inside: In, out: &mut String) {
        if n.is_text() {
            return escaped(n.text().unwrap_or_default(), false, out);
        }
        if n.is_comment() {
            *out += "<!--";
            *out += n.text().unwrap_or_default();
            *out += "-->";
        }
        match known(inside, n.tag_name().name()).filter(|_| n.is_element()) {
            None => {}
            Some(To::Picture) => {
                *out += "<img src=\"";
                escaped(&self.picture(n), true, out);
                *out += "\"/>";
            }
            Some(To::Link) => {
                let href = n.attribute((XLINK, "href")).unwrap_or("null");
                // Within the book: to the page that has it.
                let to = href.strip_prefix('#').and_then(|id| self.ids.get(id)).map(|i| format!("{}{href}", page(*i)));
                self.open("a", n, &[], out);
                *out += " href=\"";
                escaped(to.as_deref().unwrap_or(href), true, out);
                *out += if n.attribute("type") == Some("note") { "\" xmlns:epub=\"http://www.idpf.org/2007/ops\" epub:type=\"noteref\"" } else { "\"" };
                self.close("a", n, In::Style, out);
            }
            Some(To::Element(tag, within, attributes)) => {
                self.open(tag, n, attributes, out);
                if let Some(i) = self.titles.get(&n.id()) {
                    *out += &format!(" data-foliate-id=\"{i}\"");
                }
                self.close(tag, n, within, out);
            }
        }
    }

    fn open(&self, tag: &str, n: Node, attributes: &[&str], out: &mut String) {
        *out += "<";
        *out += tag;
        let mut set = |name: &str, value: &str| {
            *out += " ";
            *out += name;
            *out += "=\"";
            escaped(value, true, out);
            *out += "\"";
        };
        if let Some(id) = n.attribute("id").filter(|id| !id.is_empty()) {
            set("id", id);
        }
        set("class", n.tag_name().name());
        for name in attributes {
            if let Some(value) = n.attribute(*name).filter(|v| !v.is_empty()) {
                set(name, value);
            }
        }
    }

    fn close(&self, tag: &str, n: Node, within: In, out: &mut String) {
        let at = out.len();
        *out += ">";
        for c in n.children() {
            self.write(c, within, out);
        }
        if out.len() == at + 1 {
            out.pop();
            *out += "/>";
        } else {
            *out += "</";
            *out += tag;
            *out += ">";
        }
    }

    fn picture(&self, n: Node) -> String {
        let href = n.attribute((XLINK, "href")).unwrap_or("data:,");
        href.split_once('#').and_then(|(_, id)| self.pictures.get(id)).cloned().unwrap_or_else(|| href.to_owned())
    }
}

fn page(i: usize) -> String {
    format!("part{i:04}.xhtml")
}

fn squeeze(s: &str) -> String {
    s.split(['\t', '\n', '\x0C', '\r', ' ']).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

fn text(n: Node) -> String {
    squeeze(&n.descendants().filter(Node::is_text).filter_map(|t| t.text()).collect::<String>())
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.descendants().skip(1).find(|c| c.tag_name().name() == name)
}

fn decoded(bytes: &[u8]) -> String {
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(200)]).to_lowercase();
    let named = start.split_once("encoding").and_then(|(_, rest)| rest.split(['"', '\'']).nth(1)).filter(|e| *e != "utf-8").and_then(|e| encoding_rs::Encoding::for_label(e.as_bytes()));
    match named {
        Some(encoding) => encoding.decode(bytes).0.into_owned(),
        None => crate::epub::decode(bytes),
    }
}

pub fn open(bytes: &[u8]) -> Result<Made> {
    let source = decoded(bytes);
    let options = ParsingOptions { allow_dtd: true, ..Default::default() };
    let d = Document::parse_with_options(source.trim_start(), options).map_err(|e| format!("This FictionBook can't be read: {e}"))?;
    let root = d.root();
    let bodies: Vec<_> = root.descendants().filter(|n| n.tag_name().name() == "body").collect();
    let first = *bodies.first().ok_or("There is no text in this book")?;

    // Each part of the first body is a section, and each of the others, which have notes, is one.
    let mut sections: Vec<(Node, bool)> = first.children().filter(|c| c.is_element() && known(In::Body, c.tag_name().name()).is_some()).map(|c| (c, false)).collect();
    sections.extend(bodies.iter().skip(1).map(|b| (*b, true)));

    let (mut ids, mut titles) = (HashMap::new(), HashMap::new());
    let mut toc = Vec::new();
    for (i, (n, notes)) in sections.iter().enumerate() {
        for id in n.descendants().filter_map(|c| c.attribute("id")) {
            ids.insert(id, i);
        }
        let head = n.descendants().skip(usize::from(!*notes)).find(|c| match c.tag_name().name() {
            "title" | "subtitle" | "text-author" | "date" => true,
            // Those of a title are headings.
            "p" => c.parent().is_none_or(|p| p.tag_name().name() != "title"),
            _ => false,
        });
        let own = (n.tag_name().name() == "title").then_some(*n);
        toc.push(TocItem { label: head.or(own).map(text).unwrap_or_default(), section: i, fragment: None, depth: 0 });
        if *notes || n.tag_name().name() != "section" {
            continue;
        }
        let parts = n.children().filter(|c| c.tag_name().name() == "section").filter_map(|c| c.children().find(|t| t.tag_name().name() == "title"));
        for (k, title) in parts.enumerate() {
            titles.insert(title.id(), k);
            toc.push(TocItem { label: text(title), section: i, fragment: Some(format!("[data-foliate-id={k}]")), depth: 1 });
        }
    }
    let mut files = HashMap::new();
    let mut pictures = HashMap::new();
    for (i, b) in root.descendants().filter(|n| n.tag_name().name() == "binary").enumerate() {
        let Some(id) = b.attribute("id") else { continue };
        let name = format!("picture{i}{}", if b.attribute("content-type").is_some_and(|t| t.contains("svg")) { ".svg" } else { "" });
        files.insert(name.clone(), b.text().unwrap_or_default().split_whitespace().collect::<String>());
        pictures.insert(id, name);
    }
    let writer = Writer { ids: &ids, pictures: &pictures, titles: &titles };
    let mut spine = Vec::new();
    let mut pages = HashMap::new();
    for (i, (n, notes)) in sections.iter().enumerate() {
        let mut body = String::new();
        if *notes {
            body += "<body class=\"body notesBodyType\">";
            n.children().for_each(|c| writer.write(c, In::Body, &mut body));
            body += "</body>";
        } else {
            writer.write(*n, In::Body, &mut body);
        }
        // What a picture's name takes is not text; but a section that is one counts as what is in it. Links are longer here.
        let named: usize = n.descendants().filter(|c| c.tag_name().name() == "image").map(|c| match files.get(&writer.picture(c)) {
            Some(data) if c == *n => 0usize.wrapping_sub(data.len() + 6),
            _ => writer.picture(c).len(),
        }).fold(0, usize::wrapping_add);
        let links = n.descendants().filter(|c| c.tag_name().name() == "a" && c.attribute((XLINK, "href")).and_then(|h| h.strip_prefix('#')).is_some_and(|id| ids.contains_key(id))).count() * page(i).len();
        let html = format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\">\n    <head><link href=\"fb2.css\" rel=\"stylesheet\" type=\"text/css\"/></head>\n    <body>{body}</body>\n</html>");
        spine.push(MadeItem { path: page(i), xhtml: true, size: if *notes { 0 } else { (html.len() + 52 - links).wrapping_sub(named) as u64 } });
        pages.insert(page(i), html);
    }

    let find = |n: Option<Node<'_, '_>>, name: &str| n.and_then(|n| child(n, name)).map(text).unwrap_or_default();
    let of = |name: &str| root.descendants().find(|n| n.tag_name().name() == name);
    let (about, file, print) = (of("title-info"), of("document-info"), of("publish-info"));
    let person = |n: Node| {
        let part = |name| child(n, name).map(text).unwrap_or_default();
        let nick = part("nickname");
        if nick.is_empty() { [part("first-name"), part("middle-name"), part("last-name")].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" ") } else { nick }
    };
    let all = |name: &'static str| about.into_iter().flat_map(move |n| n.children().filter(move |c| c.tag_name().name() == name));
    let series = all("sequence").find_map(|n| Some((squeeze(n.attribute("name")?), n.attribute("number").unwrap_or_default().to_owned())).filter(|s| !s.0.is_empty())).unwrap_or_default();
    let id = find(file, "id");
    let metadata = Metadata {
        title: find(about, "book-title"),
        authors: all("author").map(person).filter(|a| !a.is_empty()).collect(),
        identifiers: (!id.is_empty()).then_some(Identifier { scheme: None, value: id }).into_iter().collect(),
        languages: Some(find(about, "lang")).filter(|l| !l.is_empty()).into_iter().collect(),
        publisher: find(print, "publisher"),
        published: all("date").next().map(|d| d.attribute("value").map_or_else(|| text(d), str::to_owned)).unwrap_or_default(),
        description: all("annotation").next().map(|n| {
            let mut out = String::new();
            n.children().for_each(|c| writer.write(c, In::Section, &mut out));
            out
        }).unwrap_or_default(),
        subjects: all("genre").map(text).collect(),
        series: series.0,
        series_index: series.1,
        ..Metadata::default()
    };
    let cover = about.and_then(|n| child(n, "coverpage")).and_then(|c| child(c, "image")).map(|n| writer.picture(n)).filter(|p| files.contains_key(p));
    let read = move |path: &str| {
        if path == "fb2.css" {
            return Some(STYLE.as_bytes().to_vec());
        }
        match files.get(path) {
            Some(data) => base64::engine::general_purpose::GeneralPurpose::new(&base64::alphabet::STANDARD, base64::engine::GeneralPurposeConfig::new().with_decode_padding_mode(base64::engine::DecodePaddingMode::Indifferent)).decode(data).ok(),
            None => pages.get(path).map(|p| p.clone().into_bytes()),
        }
    };
    Ok(Made { metadata, spine, toc, cover, kind: Kind::Fiction, read: Box::new(read) })
}
