//! Markdown files, and zips of one with its pictures, as Readest's md.ts shows them.

use super::{Zip, html, read_in};
use crate::epub::{Identifier, Made, Metadata};
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use regex::Regex;
use std::{collections::HashMap, sync::{LazyLock, Mutex}};

type Fields = HashMap<String, Vec<String>>;

pub fn open(source: &str, name: &str, zip: Option<(Zip, String)>) -> Made {
    let source = source.replace("\r\n", "\n");
    let (fields, text) = front(&source);
    let get = |names: &[&str]| names.iter().find_map(|n| fields.get(*n).filter(|v| !v.is_empty())).cloned().unwrap_or_default();
    let one = |names: &[&str]| get(names).into_iter().next().unwrap_or_default();
    let bare = name.trim_end_matches(".markdown").trim_end_matches(".md").to_owned();
    let title = one(&["title"]);
    let id = [one(&["identifier"]), one(&["isbn"]), name.to_owned()].into_iter().find(|i| !i.is_empty()).unwrap_or_default();
    let metadata = Metadata {
        title: if title.is_empty() { bare } else { title },
        authors: get(&["author", "authors"]),
        identifiers: vec![Identifier { scheme: None, value: id }],
        languages: Some(one(&["language", "lang"])).filter(|l| !l.is_empty()).into_iter().collect(),
        publisher: one(&["publisher"]),
        published: one(&["published", "date", "pubdate"]),
        description: one(&["description", "summary"]),
        subjects: get(&["subject", "tags", "keywords"]),
        series: one(&["series"]),
        series_index: one(&["seriesindex"]),
        ..Metadata::default()
    };
    let cover = one(&["cover", "coverimage", "image"]);
    let cover = data_url::DataUrl::process(&cover).ok().and_then(|u| u.decode_to_vec().ok()).map(|(bytes, _)| bytes);
    let (html, notes) = render(&inline_notes(text));
    let folder = zip.as_ref().and_then(|z| z.1.rsplit_once('/')).map(|f| format!("{}/", f.0)).unwrap_or_default();
    let files = zip.map(|(zip, _)| {
        let zip = Mutex::new(zip);
        Box::new(move |path: &str| read_in(&mut zip.lock().unwrap(), path)) as html::Files
    });
    html::book(&html::sanitized_with_maths(&html), metadata, false, &folder, files, cover, &Noted(notes))
}

/// The block of a few facts that a file may begin with: `key: value`, and lists.
fn front(text: &str) -> (Fields, &str) {
    static KEY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^([A-Za-z][\w-]*)[ \t]*:[ \t]*(.*)$").unwrap());
    // Find the closing quote before looking for a trailing comment. A hash
    // inside a quoted value belongs to the metadata, including in block lists.
    static QUOTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^("(?:[^"\\]|\\.)*"|'(?:[^']|'')*')(?:\s+#.*)?$"#).unwrap());
    static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+#.*$").unwrap());
    let plain = |raw: &str| {
        let v = raw.trim();
        if let Some(quoted) = QUOTED.captures(v) {
            let value = &quoted[1];
            return value[1..value.len() - 1].to_owned();
        }
        COMMENT.replace(v, "").trim().to_owned()
    };
    let text = text.trim_start_matches('\u{feff}');
    let Some((block, rest)) = text.strip_prefix("---").and_then(|t| t.split_once('\n')).filter(|t| t.0.trim().is_empty()).and_then(|(_, t)| {
        let mut at = 0;
        for line in t.split_inclusive('\n') {
            if line.trim_end() == "---" {
                return Some((&t[..at], &t[at + line.len()..]));
            }
            at += line.len();
        }
        None
    }) else { return (Fields::new(), text) };
    let (mut fields, mut of) = (Fields::new(), None::<String>);
    for line in block.lines().filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#')) {
        if let (Some(key), Some(item)) = (&of, line.trim_start().strip_prefix('-')) {
            fields.entry(key.clone()).or_default().extend(Some(plain(item)).filter(|v| !v.is_empty()));
            continue;
        }
        of = None;
        let Some(c) = KEY.captures(line) else { continue };
        let (key, raw) = (c[1].to_lowercase().replace(['-', '_'], ""), c[2].trim());
        if raw.is_empty() {
            of = Some(key);
        } else if let Some(list) = raw.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            fields.insert(key, list.split(',').map(plain).filter(|v| !v.is_empty()).collect());
        } else if !raw.starts_with(['|', '>']) {
            fields.insert(key, vec![plain(raw)]);
        }
    }
    (fields, rest)
}

#[test]
fn front_matter_distinguishes_quoted_hashes_from_comments() {
    let (fields, text) = front("---\ntitle: \"Volume #3\" # title\nauthor:\n - 'A # B' # author\n - O'Brien # other\nseries: C# # language\n---\nBody");
    assert_eq!(fields["title"], ["Volume #3"]);
    assert_eq!(fields["author"], ["A # B", "O'Brien"]);
    assert_eq!(fields["series"], ["C#"]);
    assert_eq!(text, "Body");
}

/// `^[a note]` becomes a mark and a note of its own at the end.
fn inline_notes(text: &str) -> String {
    if !text.contains("^[") {
        return text.to_owned();
    }
    let mut prefix = "inline".to_owned();
    while text.contains(&format!("[^{prefix}-")) {
        prefix.push('x');
    }
    let (mut out, mut notes, mut fence) = (String::new(), Vec::new(), None::<(char, usize)>);
    for line in text.split_inclusive('\n') {
        let start = line.trim_start_matches(' ');
        let mark = start.chars().next().filter(|c| "`~".contains(*c)).map(|c| (c, start.chars().take_while(|d| *d == c).count())).filter(|m| m.1 >= 3 && line.len() - start.len() <= 3);
        match (fence, mark) {
            (Some(open), Some(m)) if m.0 == open.0 && m.1 >= open.1 => fence = None,
            (None, Some(m)) => fence = Some(m),
            (None, None) => {
                let b = line.as_bytes();
                let mut i = 0;
                while i < line.len() {
                    if b[i] == b'`' {
                        let run = line[i..].bytes().take_while(|c| *c == b'`').count();
                        let end = line[i + run..].find(&line[i..i + run]).map_or(i + run, |e| i + run + e + run);
                        out += &line[i..end];
                        i = end;
                    } else if line[i..].starts_with("\\^") {
                        out += "\\^";
                        i += 2;
                    } else if line[i..].starts_with("^[") {
                        let mut depth = 0;
                        let end = line[i + 1..].char_indices().find(|(_, c)| {
                            depth += match c { '[' => 1, ']' => -1, _ => 0 };
                            depth == 0
                        }).map(|(e, _)| i + 1 + e);
                        match end.filter(|&e| !line[i + 2..e].trim().is_empty()) {
                            Some(end) => {
                                let label = format!("{prefix}-{}", notes.len() + 1);
                                notes.push(format!("[^{label}]: {}", line[i + 2..end].trim()));
                                out += &format!("[^{label}]");
                                i = end + 1;
                            }
                            None => {
                                out.push('^');
                                i += 1;
                            }
                        }
                    } else {
                        let c = line[i..].chars().next().unwrap_or(' ');
                        out.push(c);
                        i += c.len_utf8();
                    }
                }
                continue;
            }
            _ => {}
        }
        out += line;
    }
    if notes.is_empty() { text.to_owned() } else { format!("{}\n\n{}\n", out.trim_end(), notes.join("\n\n")) }
}

/// The text without its notes, and those by what they are called.
fn render(text: &str) -> (String, HashMap<String, String>) {
    let options = Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS | Options::ENABLE_FOOTNOTES | Options::ENABLE_MATH;
    let (mut main, mut notes, mut note) = (Vec::new(), HashMap::new(), None::<(String, Vec<Event>)>);
    let mut linked = 0;
    for event in pulldown_cmark::TextMergeStream::new(Parser::new_ext(text, options)) {
        match &event {
            Event::Start(Tag::Link { .. } | Tag::CodeBlock(_) | Tag::Image { .. }) => linked += 1,
            Event::End(TagEnd::Link | TagEnd::CodeBlock | TagEnd::Image) => linked -= 1,
            _ => {}
        }
        let event = match event {
            Event::Text(text) if linked == 0 && (text.contains("://") || text.contains("www.")) => Event::InlineHtml(with_links(&text).into()),
            Event::InlineMath(tex) => Event::InlineHtml(crate::maths::from_tex(tex.trim(), false).into()),
            Event::DisplayMath(tex) => Event::InlineHtml(crate::maths::from_tex(tex.trim(), true).into()),
            Event::HardBreak => Event::InlineHtml("<br>".into()),
            Event::Start(Tag::FootnoteDefinition(label)) => {
                note = Some((label.to_string(), Vec::new()));
                continue;
            }
            Event::End(TagEnd::FootnoteDefinition) => {
                if let Some((label, events)) = note.take() {
                    notes.insert(label, html_of(events));
                }
                continue;
            }
            Event::FootnoteReference(label) => Event::InlineHtml(format!("<sup><a class=\"md-note\" href=\"#{0}\">{0}</a></sup>", html::escape(&label)).into()),
            e => e,
        };
        note.as_mut().map_or(&mut main, |n| &mut n.1).push(event);
    }
    (html_of(main), notes)
}

/// Addresses are links without being marked as such.
fn with_links(text: &str) -> String {
    static ADDRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:https?://|www\.)[^\s<]+").unwrap());
    let (mut out, mut at) = (String::new(), 0);
    for m in ADDRESS.find_iter(text) {
        let mut url = m.as_str().trim_end_matches(['?', '!', '.', ',', ':', '*', '_', '~', '"', '\'', ';']);
        while url.ends_with(')') && url.matches(')').count() > url.matches('(').count() {
            url = &url[..url.len() - 1];
        }
        out += &html::escape(&text[at..m.start()]);
        let to = if url.to_lowercase().starts_with("www.") { format!("http://{url}") } else { url.to_owned() };
        out += &format!("<a href=\"{}\">{}</a>", html::escape(&to), html::escape(url));
        at = m.start() + url.len();
    }
    out + &html::escape(&text[at..])
}

fn html_of(events: Vec<Event>) -> String {
    let mut out = String::new();
    pulldown_cmark::html::push_html(&mut out, events.into_iter());
    out
}

/// Each chapter has its own list of notes, numbered from 1.
struct Noted(HashMap<String, String>);

impl html::Notes for Noted {
    fn number(&self, html: String, section: usize, unique: &mut dyn FnMut(String) -> String) -> String {
        static MARK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r##"<a href="#([^"]*)" class="md-note">[^<]*</a>|<a class="md-note" href="#([^"]*)">[^<]*</a>"##).unwrap());
        // What it is called, its id, and those of its marks.
        let mut placed: Vec<(String, String, Vec<String>)> = Vec::new();
        let mut number = |text: &str, placed: &mut Vec<(String, String, Vec<String>)>| {
            MARK.replace_all(text, |c: &regex::Captures| {
                let label = c.get(1).or(c.get(2)).map_or("", |m| m.as_str());
                if !self.0.contains_key(label) {
                    return format!("[^{label}]");
                }
                let at = placed.iter().position(|p| p.0 == label).unwrap_or_else(|| {
                    let id = unique(format!("fn-{section}-{}", placed.len() + 1));
                    placed.push((label.to_owned(), id, Vec::new()));
                    placed.len() - 1
                });
                let mark = unique(format!("fnref-{section}-{}", at + 1));
                placed[at].2.push(mark.clone());
                format!("<a id=\"{mark}\" href=\"#{}\" role=\"doc-noteref\">{}</a>", placed[at].1, at + 1)
            }).into_owned()
        };
        let mut html = number(&html, &mut placed);
        let mut texts = Vec::new();
        // A note may name another.
        while let Some(label) = placed.get(texts.len()).map(|p| p.0.clone()) {
            let clean = html::sanitized_with_maths(&self.0[&label]);
            texts.push(number(&clean, &mut placed));
        }
        if placed.is_empty() {
            return html;
        }
        html += "<section class=\"md-footnotes\" role=\"doc-endnotes\"><hr/><ol>";
        for ((_, id, marks), text) in placed.iter().zip(texts) {
            let back: String = marks.iter().enumerate().map(|(i, mark)| {
                let which = if marks.len() > 1 { format!("<sup>{}</sup>", i + 1) } else { String::new() };
                format!(" <a href=\"#{mark}\" role=\"doc-backlink\" class=\"footnote-backref\">↩{which}</a>")
            }).collect();
            let at = text.rfind("</p>").unwrap_or(text.len());
            html += &format!("<li id=\"{id}\" role=\"doc-endnote\">\n{}{back}{}</li>", &text[..at], &text[at..]);
        }
        html + "</ol></section>"
    }
}
