//! Highlights and notes on their way out, as Markdown, text or a file that Readest reads, and in: from Readest, Moon+ Reader and
//! ReadEra. After Readest's ExportMarkdownDialog, utils/note.ts and services/annotation/providers.

use crate::{
    Result,
    cfi::{self, Place},
    epub::Book,
    formats, ink::merge,
    library::{self, Config, Note, now},
    pdf::Pdf,
    reader::page_cfi, readwise,
    search::{Mode, Query, Rules},
    section, xpointer,
};
use blitz_html::HtmlDocument;
use jiff::{Timestamp, tz::TimeZone};
use minijinja::{Environment, UndefinedBehavior, Value as Said, value::Kwargs};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, path::Path, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;
use unicode_segmentation::UnicodeSegmentation;

/// Readest's `NoteExportConfig`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Export {
    pub include_title: bool,
    pub include_author: bool,
    pub include_date: bool,
    pub include_cover_image: bool,
    pub include_chapter_titles: bool,
    pub include_quotes: bool,
    pub include_context: bool,
    pub include_notes: bool,
    pub include_page_number: bool,
    pub include_timestamp: bool,
    pub include_chapter_separator: bool,
    /// "app" or "web".
    pub link_type: String,
    pub note_separator: String,
    pub use_custom_template: bool,
    /// Empty for the one there is.
    pub custom_template: String,
    pub export_as_plain_text: bool,
    /// "markdown", "text" or "json".
    pub export_format: String,
    pub excluded_colors: Vec<String>,
    pub excluded_styles: Vec<String>,
}

impl Default for Export {
    fn default() -> Self {
        Self {
            include_title: true, include_author: true, include_date: true, include_cover_image: false, include_chapter_titles: true, include_quotes: true, include_context: false, include_notes: true, include_page_number: true, include_timestamp: false,
            include_chapter_separator: false, link_type: "app".into(), note_separator: "\n\n".into(), use_custom_template: false, custom_template: String::new(), export_as_plain_text: false, export_format: "markdown".into(), excluded_colors: Vec::new(),
            excluded_styles: Vec::new(),
        }
    }
}

pub const TEMPLATE: &str = "{% if coverImageUrl %}![cover|300]({{ coverImageUrl }})

{% endif %}## {{ title }}
**Author**: {{ author }}

**Exported from Readest**: {{ exportDate | date('%Y-%m-%d') }}

---

### Highlights & Annotations

{% for chapter in chapters %}
#### {{ chapter.title }}
{% for annotation in chapter.annotations %}
{% if annotation.color == 'yellow' %}
- {{ annotation.text }}
{% elif annotation.color == 'red' %}
- ❗ {{ annotation.text }}
{% elif annotation.color == 'green' %}
- ✅ {{ annotation.text }}
{% elif annotation.color == 'blue' %}
- 💡 {{ annotation.text }}
{% elif annotation.color == 'violet' %}
- ✨ {{ annotation.text }}
{% else %}
- {{ annotation.text }}
{% endif %}
{% if annotation.note %}
**Note:** {{ annotation.note }}
{% endif %}
*{% if annotation.link %}[Page: {{ annotation.page }}]({{ annotation.link }}){% else %}Page: {{ annotation.page }}{% endif %} · Time: {{ annotation.timestamp | date('%Y-%m-%d %H:%M') }}*
{% endfor %}

---
{% endfor %}";

/// The notes under one entry of the contents.
#[derive(Clone, Debug)]
pub struct Group {
    pub label: String,
    pub notes: Vec<Note>,
}

const COLORS: [&str; 5] = ["red", "yellow", "green", "blue", "violet"];
const STYLES: [&str; 3] = ["highlight", "underline", "squiggly"];

/// The colors and the styles that notes have, to choose by where there is more than one.
pub fn kinds(groups: &[Group]) -> (Vec<String>, Vec<String>) {
    let all = |of: fn(&Note) -> Option<&String>, first: &[&str]| {
        let mut out: Vec<String> = Vec::new();
        for v in groups.iter().flat_map(|g| &g.notes).filter_map(of) {
            if !out.contains(v) {
                out.push(v.clone());
            }
        }
        out.sort_by_key(|v| first.iter().position(|f| f == v).unwrap_or(usize::MAX));
        out
    };
    (all(|n| n.color.as_ref(), &COLORS), all(|n| n.style.as_ref(), &STYLES).into_iter().filter(|s| STYLES.contains(&&**s)).collect())
}

fn local(at: u64) -> Option<jiff::Zoned> {
    Some(Timestamp::from_millisecond(at as i64).ok()?.to_zoned(TimeZone::system()))
}

/// As `toLocaleString` has it in English.
fn when(at: u64) -> String {
    local(at).map(|z| z.strftime("%-m/%-d/%Y, %-I:%M:%S %p").to_string()).unwrap_or_default()
}

fn quoted(text: &str) -> String {
    text.split('\n').map(|l| format!("> {l}")).collect::<Vec<_>>().join("\n")
}

/// One note as it is copied: what is marked, what is noted, and the way back to it.
pub fn copied(hash: &str, note: &Note, link_type: &str) -> String {
    let link = if link_type == "web" { readwise::link(hash, note) } else { readwise::app_link(hash, note) };
    let to = note.page.filter(|p| *p > 0.0).map_or("Open in Readest".into(), |p| format!("Page: {p}"));
    let said = [note.text.as_deref().map(quoted), Some(format!("**Note**: {}", note.note)).filter(|_| !note.note.is_empty()), Some(format!("*[{to}]({link})*"))];
    said.into_iter().flatten().filter(|s| s != "> ").collect::<Vec<_>>().join("\n\n")
}

impl Export {
    pub fn is_json(&self) -> bool {
        self.export_format == "json"
    }

    pub fn is_text(&self) -> bool {
        self.export_format == "text"
    }

    /// Whether the sentences around highlights are needed.
    pub fn wants_context(&self) -> bool {
        !self.is_json() && if self.use_custom_template { self.template().contains("annotation.context") } else { self.include_context }
    }

    pub fn template(&self) -> &str {
        if self.custom_template.is_empty() { TEMPLATE } else { &self.custom_template }
    }

    /// Without the colors and styles that are left out.
    pub fn chosen(&self, groups: &[Group]) -> Vec<Group> {
        let (colors, styles) = kinds(groups);
        let out = |all: &[String], gone: &[String], of: &Option<String>| all.len() > 1 && of.as_ref().is_some_and(|v| gone.contains(v));
        groups.iter().map(|g| Group { label: g.label.clone(), notes: g.notes.iter().filter(|n| !out(&colors, &self.excluded_colors, &n.color) && !out(&styles, &self.excluded_styles, &n.style)).cloned().collect() }).filter(|g| !g.notes.is_empty()).collect()
    }

    /// The file. `groups` are those chosen.
    pub fn render(&self, book: &library::Book, groups: &[Group], contexts: &HashMap<String, String>, config: &Config) -> String {
        if self.is_json() {
            return as_json(book, groups, config);
        }
        let link = |n: &Note| if self.link_type == "web" { readwise::link(&book.hash, n) } else { readwise::app_link(&book.hash, n) };
        let cover = book.metadata.as_ref().and_then(|m| m["coverImageUrl"].as_str()).filter(|u| u.starts_with("https://")).unwrap_or_default();
        let titled = |g: &Group| if g.label.is_empty() { "Untitled".to_owned() } else { g.label.clone() };
        let out = if self.use_custom_template {
            let chapters: Vec<Value> = groups.iter().map(|g| {
                let notes: Vec<Value> = g.notes.iter().map(|n| {
                    json!({
                        "id": n.id, "cfi": n.cfi, "bookHash": book.hash, "link": link(n), "webLink": readwise::link(&book.hash, n), "appLink": readwise::app_link(&book.hash, n), "text": n.text.clone().unwrap_or_default(),
                        "context": contexts.get(&n.id).cloned().unwrap_or_default(), "note": n.note, "style": n.style, "color": n.color, "page": n.page.map(|p| p as u64), "timestamp": n.updated_at, "createdAt": n.created_at, "updatedAt": n.updated_at,
                    })
                }).collect();
                json!({ "title": titled(g), "annotations": notes })
            }).collect();
            from_template(self.template(), &json!({ "title": book.title, "author": book.author, "exportDate": now(), "coverImageUrl": cover, "chapters": chapters }))
        } else {
            let mut lines: Vec<String> = Vec::new();
            if self.include_cover_image && !cover.is_empty() {
                lines.extend([format!("![cover|300]({cover})"), String::new()]);
            }
            if self.include_title {
                lines.push(format!("# {}", book.title));
            }
            if self.include_author && !book.author.is_empty() {
                lines.extend([format!("**Author**: {}", book.author), String::new()]);
            }
            if self.include_date {
                lines.extend([format!("**Exported from Readest**: {}", local(now()).map(|z| z.strftime("%Y-%m-%d").to_string()).unwrap_or_default()), String::new()]);
            }
            if self.include_title || self.include_author || self.include_date {
                lines.extend(["---".into(), String::new()]);
            }
            lines.extend(["## Highlights & Annotations".into(), String::new()]);
            for g in groups {
                if self.include_chapter_titles {
                    lines.push(format!("### {}", titled(g)));
                }
                for n in &g.notes {
                    if let Some(text) = n.text.as_ref().filter(|t| self.include_quotes && !t.is_empty()) {
                        lines.push(quoted(text));
                    }
                    if let Some(context) = contexts.get(&n.id).filter(|_| self.include_context) {
                        lines.extend([String::new(), format!("**Context**: {context}")]);
                    }
                    if self.include_notes && !n.note.is_empty() {
                        lines.extend([String::new(), format!("**Note**: {}", n.note)]);
                    }
                    let page = n.page.filter(|p| self.include_page_number && *p > 0.0).map(|p| format!("[Page: {p}]({})", link(n)));
                    let time = (self.include_timestamp && n.updated_at > 0).then(|| format!("Time: {}", when(n.updated_at)));
                    let about: Vec<String> = page.into_iter().chain(time).collect();
                    if !about.is_empty() {
                        lines.extend([String::new(), format!("*{}*", about.join(" · "))]);
                    }
                    lines.push(self.note_separator.clone());
                }
                if self.include_chapter_separator {
                    lines.extend(["---".into(), String::new()]);
                }
            }
            lines.join("\n")
        };
        if self.is_text() { bare(&out) } else { out }
    }
}

/// Markdown without its marks.
fn bare(text: &str) -> String {
    static MARKS: LazyLock<Vec<(Regex, &str)>> = LazyLock::new(|| {
        [
            (r"!\[[^\]]*\]\([^)]*\)", ""), (r"(?m)^#{1,6}\s+", ""), (r"\*\*(.+?)\*\*", "$1"), (r"\*(.+?)\*", "$1"), (r"(?m)^>\s+", ""), (r"(?m)^---$", ""), (r"(?m)^\s*[-*+]\s+", ""), (r"\[(.+?)\]\(.+?\)", "$1"),
        ].into_iter().map(|(r, to)| (Regex::new(r).unwrap(), to)).collect()
    });
    MARKS.iter().fold(text.to_owned(), |t, (r, to)| r.replace_all(&t, *to).into_owned()).trim().to_owned()
}

fn as_json(book: &library::Book, groups: &[Group], config: &Config) -> String {
    let annotations: Vec<Value> = groups.iter().flat_map(|g| &g.notes).filter(|n| ["annotation", "bookmark", "excerpt", "ink"].contains(&&*n.kind)).map(|n| {
        let mut out = json!({ "id": n.id, "type": n.kind, "cfi": n.cfi, "note": n.note, "createdAt": n.created_at, "updatedAt": n.updated_at });
        for (key, value) in [("text", &n.text), ("style", &n.style), ("color", &n.color)] {
            if let Some(v) = value.as_ref().filter(|v| !v.is_empty()) {
                out[key] = v.clone().into();
            }
        }
        for key in ["global", "xpointer0", "xpointer1", "ink"] {
            if let Some(v) = n.rest.get(key).filter(|v| !v.is_null() && **v != Value::Bool(false)) {
                out[key] = v.clone();
            }
        }
        if n.rest.contains_key(merge::META) {
            // What was erased means something only between copies of one library.
            out[merge::META] = merge::Meta { erased: Default::default(), cleared: 0, ..merge::Meta::of(n) }.write();
        }
        out
    }).collect();
    let mut about = json!({ "title": book.title, "author": book.author, "hash": book.hash, "format": book.format });
    if let Some(hash) = &book.meta_hash {
        about["metaHash"] = hash.clone().into();
    }
    let mut out = json!({ "$format": "readest-annotations", "version": 1, "exportedAt": now(), "book": about, "annotations": annotations });
    if let Some((at, of)) = config.progress {
        out["progress"] = json!([at, of]);
    }
    if let Some(location) = &config.location {
        out["location"] = location.clone().into();
    }
    // Points of a drawing are on one line.
    static NUMBERS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[\n[-\d.,\s]+\]").unwrap());
    let text = serde_json::to_string_pretty(&out).unwrap_or_default();
    NUMBERS.replace_all(&text, |c: &regex::Captures| c[0].split_whitespace().collect::<Vec<_>>().join(" ")).into_owned()
}

/// `date`, with Python's signs for its parts.
fn dated(value: &Said, format: Option<&str>) -> String {
    let day = value.as_str().and_then(|s| s.parse::<jiff::civil::Date>().ok()).and_then(|d| d.to_zoned(TimeZone::UTC).ok());
    let at = i64::try_from(value.clone()).ok().and_then(|n| local(n as u64)).or(day).or_else(|| value.as_str()?.parse::<Timestamp>().ok().map(|t| t.to_zoned(TimeZone::system())));
    let Some(z) = at else { return String::new() };
    match format {
        Some(f) => jiff::fmt::strtime::format(f, &z).unwrap_or_else(|_| f.to_owned()),
        None => z.strftime("%-m/%-d/%Y, %-I:%M:%S %p").to_string(),
    }
}

/// Fills in a template of Nunjucks, which is Jinja's.
pub fn from_template(template: &str, data: &Value) -> String {
    let mut env = Environment::new();
    env.set_lstrip_blocks(true);
    env.set_keep_trailing_newline(true);
    env.set_undefined_behavior(UndefinedBehavior::Chainable);
    env.set_auto_escape_callback(|_| minijinja::AutoEscape::None);
    env.set_formatter(|out, state, value| if value.is_none() { Ok(()) } else { minijinja::escape_formatter(out, state, value) });
    let text = |v: &Said| v.as_str().map(str::to_owned).unwrap_or_default();
    env.add_filter("date", |v: Said, f: Option<String>| dated(&v, f.as_deref()));
    env.add_filter("default", |v: Said, other: Option<Said>| if v.is_undefined() || v.is_none() || v.as_str() == Some("") { other.unwrap_or_else(|| "".into()) } else { v });
    env.add_filter("truncate", move |v: Said, length: Option<usize>, cut: Option<bool>, end: Option<String>, _: Kwargs| {
        let (s, length) = (text(&v), length.unwrap_or(255));
        if s.chars().count() <= length {
            return s;
        }
        let kept: String = s.chars().take(length).collect();
        let at = kept.rfind(' ').filter(|&i| i > 0 && cut != Some(true)).unwrap_or(kept.len());
        format!("{}{}", &kept[..at], end.as_deref().unwrap_or("..."))
    });
    env.add_filter("nl2br", move |v: Said| text(&v).replace('\n', "<br>\n"));
    env.add_filter("blockquote", move |v: Said| if text(&v).is_empty() { String::new() } else { quoted(&text(&v)) });
    env.add_filter("capitalize", move |v: Said| {
        let s = text(&v);
        let mut c = s.chars();
        c.next().map(|f| f.to_uppercase().chain(c.flat_map(char::to_lowercase)).collect::<String>()).unwrap_or_default()
    });
    env.add_filter("quoteRest", |v: Said, prefix: String| if v.is_undefined() || v.is_none() { String::new() } else { v.to_string().replace('\n', &format!("\n{prefix}")) });
    match env.render_str(&quoting(template), data) {
        Ok(out) => out,
        Err(e) => format!("[Template Error: {e}]\n\n{template}"),
    }
}

/// What is wrong with a template, if anything is.
pub fn wrong_in(template: &str) -> Option<String> {
    Environment::new().template_from_str(&quoting(template)).err().map(|e| e.to_string())
}

/// On a line that begins as a quotation, what is put in is quoted in all of its lines.
fn quoting(template: &str) -> String {
    static TOKEN: LazyLock<Regex> = LazyLock::new(|| {
        let string = r#""(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'"#;
        Regex::new(&format!(r#"(?s)\{{%-?\s*(?:raw|verbatim)\s*-?%\}}.*?\{{%-?\s*end(?:raw|verbatim)\s*-?%\}}|\{{#.*?#\}}|\{{%(?:{string}|[^"'%])*%\}}|\{{\{{(-?)((?:{string}|[^"'}}])*?)(-?)\}}\}}"#)).unwrap()
    });
    static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^(?:[ \t]*\{%(?:"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|[^"'%])*%\})*([ \t]*(?:>[ \t]*)+)"#).unwrap());
    TOKEN.replace_all(template, |c: &regex::Captures| {
        let Some(said) = c.get(2) else { return c[0].to_owned() };
        let at = c.get(0).map_or(0, |m| m.start());
        let line = &template[template[..at].rfind('\n').map_or(0, |i| i + 1)..at];
        let Some(marks) = HEAD.captures(line) else { return c[0].to_owned() };
        let marks = marks[1].split('>').map(str::trim_start).collect::<Vec<_>>().join("> ");
        format!("{{{{{} ({}) | quoteRest({:?}) {}}}}}", &c[1], said.as_str(), marks, &c[3])
    }).into_owned()
}

/// A book's chapters, read as they are asked for.
struct Chapters {
    book: Book,
    docs: HashMap<usize, HtmlDocument>,
}

fn squeeze(s: &str) -> String {
    s.nfc().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Chapters {
    fn open(path: &Path) -> Result<Self> {
        Ok(Self { book: Book::open(path)?, docs: HashMap::new() })
    }

    fn doc(&mut self, i: usize) -> Option<&HtmlDocument> {
        if !self.docs.contains_key(&i) {
            // Not all of a long book at once.
            if self.docs.len() > 40 {
                self.docs.clear();
            }
            self.docs.insert(i, section::parse(&self.book, i).ok()?);
        }
        self.docs.get(&i)
    }

    /// What a place covers, if it is in the book.
    fn text_at(&mut self, at: &str) -> Option<String> {
        let doc = self.doc(cfi::section(at)?)?;
        let (a, b) = cfi::find(doc, at)?;
        Some(cfi::between(doc, a, b))
    }

    /// Where a text is, first in the chapter it is said to be in. `once`: only if it is there no more than once.
    fn find(&mut self, i: usize, query: &Query, once: bool) -> Option<String> {
        let base = self.book.spine.get(i)?.cfi.clone();
        let doc = self.doc(i)?;
        let (text, pieces) = crate::search::text_of(doc);
        let found = query.first(&text, if once { 2 } else { 1 });
        let range = found.first().filter(|_| !once || found.len() == 1)?;
        crate::search::cfi_of(doc, &text, &pieces, &base, range.clone())
    }

    fn start_of(&self, i: usize) -> Option<String> {
        Some(format!("epubcfi({})", self.book.spine.get(i)?.cfi))
    }
}

/// The sentences that highlights are in, by the notes' ids: those that say more than the highlight does.
pub fn contexts(path: &Path, notes: &[Note]) -> HashMap<String, String> {
    let mut out = HashMap::new();
    if formats::is_fixed(path) {
        return out;
    }
    let Ok(mut chapters) = Chapters::open(path) else { return out };
    for note in notes {
        let Some(text) = note.text.as_ref().filter(|t| !t.is_empty()) else { continue };
        let Some(doc) = cfi::section(&note.cfi).and_then(|i| chapters.doc(i)) else { continue };
        let Some(sentence) = cfi::find(doc, &note.cfi).and_then(|(a, b)| sentence_of(doc, a, b)) else { continue };
        if !sentence.is_empty() && sentence != squeeze(text) {
            out.insert(note.id.clone(), sentence);
        }
    }
    out
}

fn sentence_of(doc: &HtmlDocument, a: Place, b: Place) -> Option<String> {
    const BLOCKS: [&str; 17] = ["p", "div", "li", "blockquote", "td", "th", "dd", "dt", "h1", "h2", "h3", "h4", "h5", "h6", "section", "article", "body"];
    let dom = crate::dom::Dom(doc);
    let block = dom.up(dom.0.get_node(a.node)?.parent?).find(|&n| BLOCKS.contains(&dom.tag(n)))?;
    let (mut text, mut from, mut to) = (String::new(), None, None);
    for (n, t) in dom.texts(block) {
        if n == a.node {
            from = Some(text.len() + a.offset);
        }
        if n == b.node {
            to = Some(text.len() + b.offset);
        }
        text += t;
    }
    let (from, to) = (from?, to?.saturating_sub(1).max(from?));
    let plain: String = text.chars().map(|c| if c.is_whitespace() && c.len_utf8() == 1 { ' ' } else { c }).collect();
    let bounds = |at: usize| plain.split_sentence_bound_indices().find(|(i, s)| *i <= at && at < i + s.len()).map(|(i, s)| i..i + s.len());
    Some(squeeze(plain.get(bounds(from)?.start..bounds(to)?.end)?))
}

/// Where notes come from.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum From {
    Readest,
    Moon,
    ReadEra,
}

/// Notes that found their places in a book.
#[derive(Debug, Default)]
pub struct Incoming {
    pub notes: Vec<Note>,
    /// Those that are nowhere in it, and those whose text had moved.
    pub unmatched: usize,
    pub moved: usize,
    /// Where the other app was in the book.
    pub location: Option<String>,
}

pub fn read(from: From, file: &Path, path: &Path, book: &library::Book) -> Result<Incoming> {
    let bytes = std::fs::read(file).map_err(|_| "Failed to read the selected file.")?;
    match from {
        From::Readest => from_readest(&crate::epub::decode(&bytes), path),
        From::Moon => from_moon(&crate::epub::decode(&bytes), path),
        From::ReadEra => from_readera(file, path, book),
    }
}

const NONE: &str = "No annotations found in the file.";
const FAILED: &str = "Failed to import annotations.";

/// The strokes of a drawing that can be drawn.
fn strokes(note: &Note) -> Vec<Value> {
    // Far more than any drawing has: parts of a page, or some dozens of lines beside the text.
    const FAR: f64 = 1000.0;
    let is_dot = |d: &Value| d.as_array().and_then(|d| d.iter().map(Value::as_f64).collect::<Option<Vec<f64>>>()).is_some_and(|d| {
        d.len() >= 2 && d[0].abs().max(d[1].abs()) <= FAR && (0.0..=1.0).contains(&d.get(2).copied().unwrap_or(0.0))
    });
    let has = |v: &Value| v.as_str().is_some_and(|s| !s.is_empty());
    note.rest.get(merge::INK).and_then(Value::as_array).into_iter().flatten().filter(|s| {
        has(&s["id"]) && has(&s["color"]) && s["width"].as_f64().is_some_and(|w| w > 0.0 && w <= 1.0)
            && (s["anchor"].is_null() || has(&s["anchor"])) && (s["page"].is_null() || s["page"].is_u64()) && (s["t"].is_null() || s["t"].is_number())
            && s["points"].as_array().is_some_and(|p| !p.is_empty() && p.iter().all(is_dot))
    }).cloned().collect()
}

fn from_readest(text: &str, path: &Path) -> Result<Incoming> {
    let not = "This is not a Readest annotations file.";
    let parsed: Value = serde_json::from_str(text).map_err(|_| not)?;
    let entries = parsed["annotations"].as_array().filter(|_| parsed["$format"] == "readest-annotations").ok_or(not)?;
    let entries: Vec<Note> = entries.iter().filter_map(|e| Note::deserialize(e).ok()).filter(|n| !n.id.is_empty() && !n.cfi.is_empty() && ["annotation", "bookmark", "excerpt", "ink"].contains(&&*n.kind)).collect();
    let entries: Vec<Note> = entries.into_iter().filter(|n| n.kind != merge::INK || !strokes(n).is_empty()).collect();
    if entries.is_empty() {
        return Err(NONE.into());
    }
    let mut out = Incoming { location: parsed["location"].as_str().map(str::to_owned), ..Incoming::default() };
    if formats::is_fixed(path) {
        let pages = Pdf::open(path).map_err(|_| FAILED)?.pages();
        let all = entries.len();
        let page = |s: &Value| s["page"].as_u64().map(|p| p as usize);
        let is_there = |p: Option<usize>| p.is_some_and(|p| p < pages);
        out.notes = entries.into_iter().filter_map(|mut n| {
            if n.kind == merge::INK {
                // A stroke of a page there isn't would be in the way of the next one drawn.
                let ink: Vec<Value> = strokes(&n).into_iter().filter(|s| is_there(page(s))).collect();
                let first = page(ink.first()?)?;
                if !is_there(cfi::section(&n.cfi)) {
                    n.cfi = page_cfi(first);
                    out.moved += 1;
                }
                n.rest.insert(merge::INK.into(), ink.into());
            }
            is_there(cfi::section(&n.cfi)).then_some(n)
        }).collect();
        out.unmatched = all - out.notes.len();
        out.notes.iter_mut().for_each(|n| n.page = cfi::section(&n.cfi).map(|p| p as f64 + 1.0));
        return Ok(out);
    }
    let mut chapters = Chapters::open(path).map_err(|_| FAILED)?;
    let sections = chapters.book.spine.len();
    let strict = Rules { match_case: true, match_diacritics: true, ..Rules::default() };
    for mut note in entries {
        // Only a highlight says what is at its place: a bookmark's text is for the list.
        let expected = note.text.as_deref().filter(|_| note.kind != "bookmark").map(squeeze).unwrap_or_default();
        if note.kind == merge::INK {
            let mut ink: Vec<Value> = strokes(&note).into_iter().filter(|s| s["page"].is_null() && s["anchor"].as_str().is_none_or(|a| cfi::section(a).is_some_and(|i| i < sections))).collect();
            let on_page = !note.cfi.contains('!') && cfi::section(&note.cfi).is_some_and(|i| i < sections);
            if !on_page && chapters.text_at(&note.cfi).is_none() {
                // It is listed where its first stroke is; one that is tied to nothing was on what isn't there.
                ink.retain(|s| s["anchor"].is_string());
                let place = ink.iter().filter_map(|s| s["anchor"].as_str()).find(|a| chapters.text_at(a).is_some());
                note.cfi = place.unwrap_or_default().into();
                note.text = None;
                out.moved += usize::from(!note.cfi.is_empty());
            }
            let is_there = !note.cfi.is_empty() && !ink.is_empty();
            note.rest.insert(merge::INK.into(), ink.into());
            if is_there { out.notes.push(note) } else { out.unmatched += 1 }
            continue;
        }
        let there = chapters.text_at(&note.cfi);
        if there.is_some() && (expected.is_empty() || there.as_deref().map(squeeze).as_deref() == Some(&*expected)) {
            out.notes.push(note);
            continue;
        }
        let query = Query::new(&expected, &strict).ok().filter(|_| !expected.is_empty());
        match query.and_then(|q| (0..sections).find_map(|i| chapters.find(i, &q, false))) {
            Some(cfi) => {
                note.cfi = cfi;
                out.moved += 1;
                out.notes.push(note);
            }
            None => out.unmatched += 1,
        }
    }
    Ok(out)
}

fn from_moon(text: &str, path: &Path) -> Result<Incoming> {
    struct Entry {
        id: String,
        word: String,
        note: String,
        chapter: i64,
        at: String,
        time: u64,
    }
    let is_number = |s: &str| !s.trim().is_empty() && s.trim().trim_start_matches('-').chars().all(|c| c.is_ascii_digit());
    let mut entries: Vec<Entry> = Vec::new();
    for (i, block) in text.replace("\r\n", "\n").replace('\r', "\n").split("\n#\n").enumerate() {
        let mut lines: Vec<&str> = block.split('\n').collect();
        if i == 0 {
            // The file's own three lines.
            if lines.get(1).is_none_or(|l| !l.starts_with("indent:")) || lines.len() < 3 {
                continue;
            }
            lines.drain(..3);
        }
        if lines.len() < 13 {
            continue;
        }
        let get = |k: usize| lines.get(k).map_or("", |l| l.trim());
        let any = || lines[10..lines.len().min(15)].iter().map(|l| l.trim()).find(|l| !l.is_empty() && !is_number(l)).unwrap_or_default();
        let (word, note) = match (lines.len() >= 14, get(13)) {
            (true, "0") => (get(12), get(11)),
            (true, "1") => (get(12), ""),
            (true, _) => (any(), ""),
            _ => (if get(12).is_empty() { any() } else { get(12) }, ""),
        };
        let entry = Entry { id: get(0).to_owned(), word: word.to_owned(), note: note.to_owned(), chapter: get(4).parse().unwrap_or(0), at: get(6).to_owned(), time: get(9).parse().unwrap_or(0) };
        let twice = |e: &Entry| e.word.to_lowercase() == entry.word.to_lowercase() && (&e.note, e.chapter, &e.at) == (&entry.note, entry.chapter, &entry.at);
        if !word.is_empty() && !entries.iter().any(twice) {
            entries.push(entry);
        }
    }
    if entries.is_empty() {
        return Err(NONE.into());
    }
    if formats::is_fixed(path) {
        return Err("No annotations could be located in this book.".into());
    }
    let mut chapters = Chapters::open(path).map_err(|_| FAILED)?;
    let (toc, sections) = (chapters.book.toc.iter().map(|t| t.section).collect::<Vec<_>>(), chapters.book.spine.len());
    let mut out = Incoming::default();
    for (i, e) in entries.into_iter().enumerate() {
        // A word is found with what is commonly put before and after it, too.
        let is_word = e.word.chars().next().is_some_and(|c| c.is_ascii_alphabetic()) && e.word.chars().all(|c| c.is_ascii_alphabetic() || "'-".contains(c));
        let escaped = regex::escape(&e.word);
        let pattern = if is_word {
            format!(r"(?:\b(?:under|over|trans|inter|super|extra|counter|semi|anti|pre|mis|non|dis|sub|out|up|re|un|in|im|il|ir|en|em)?)\K{escaped}(?=(?:ly|y|ing|ed|d|es|s|er|est|ness|ment|ful|less|able|ible)?\b)")
        } else {
            escaped
        };
        let Ok(query) = Query::new(&pattern, &Rules { mode: Mode::Regex, ..Rules::default() }) else { continue };
        let said = usize::try_from(e.chapter).ok().and_then(|c| toc.get(c)).copied();
        let found = said.and_then(|s| chapters.find(s, &query, false)).or_else(|| (0..sections).filter(|s| Some(*s) != said).find_map(|s| chapters.find(s, &query, false)));
        out.unmatched += usize::from(found.is_none());
        // One that isn't there is at least in its chapter.
        let Some(cfi) = found.or_else(|| chapters.start_of(said?)) else { continue };
        let at = if e.time > 0 { e.time } else { now() + i as u64 };
        let id = if e.id.is_empty() { format!("mrexpt-{}", library::id()) } else { format!("mrexpt-{}", e.id) };
        out.notes.push(Note { id, kind: "annotation".into(), cfi, text: Some(e.word), style: Some("highlight".into()), color: Some("yellow".into()), note: e.note, created_at: at, updated_at: at, ..Note::default() });
    }
    if out.notes.is_empty() { Err("No annotations could be located in this book.".into()) } else { Ok(out) }
}

fn from_readera(file: &Path, path: &Path, book: &library::Book) -> Result<Incoming> {
    let not = "This is not a ReadEra backup file.";
    let mut zip = std::fs::File::open(file).ok().and_then(|f| zip::ZipArchive::new(std::io::BufReader::new(f)).ok()).ok_or(not)?;
    let names: Vec<String> = zip.file_names().filter_map(|n| n.ok()).map(|n| n.to_string()).collect();
    let mut json = |name: &str| zip.by_name(name).ok().and_then(|f| serde_json::from_reader::<_, Value>(f).ok());
    let docs: Vec<Value> = match names.iter().find(|n| *n == "library.json" || n.ends_with("/library.json")) {
        Some(name) => json(name).and_then(|mut l| l["docs"].as_array_mut().map(std::mem::take)).ok_or(not)?,
        None => {
            static PART: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:^|/)docs_(\d+)\.json$").unwrap());
            let mut parts: Vec<(u32, &String)> = names.iter().filter_map(|n| Some((PART.captures(n)?[1].parse().ok()?, n))).collect();
            parts.sort();
            if parts.is_empty() {
                return Err(not.into());
            }
            let mut all = Vec::new();
            for (_, name) in parts {
                all.extend(json(name).and_then(|mut l| l.as_array_mut().map(std::mem::take)).ok_or(not)?);
            }
            all
        }
    };
    let doc = this_book(&docs, path, book).ok_or("This book was not found in the ReadEra backup.")?;
    let fixed = formats::is_fixed(path).then(|| Pdf::open(path)).transpose().map_err(|_| FAILED)?;
    let mut chapters = if fixed.is_none() { Some(Chapters::open(path).map_err(|_| FAILED)?) } else { None };
    let sections = fixed.as_ref().map(Pdf::pages).or(chapters.as_ref().map(|c| c.book.spine.len())).unwrap_or(0);
    let number = |v: &Value| v.as_u64();
    let position = |v: &Value| v.as_str().and_then(|s| serde_json::from_str::<Value>(s).ok()).unwrap_or_default();
    // A chapter by its number, or a page by its.
    let section_of = |p: &Value| -> Option<usize> {
        static AT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^/(body/DocFragment|page)\[(\d+)\]").unwrap());
        let i = match p["xPath"].as_str() {
            Some(x) => AT.captures(x).and_then(|c| c[2].parse::<usize>().ok()?.checked_sub(usize::from(&c[1] != "page"))),
            None => p["page"].as_u64().filter(|_| fixed.is_some()).map(|p| p as usize),
        };
        i.filter(|&i| i < sections)
    };
    let mut place = |p: &Value, i: usize, text: &str| -> (Option<String>, bool) {
        let Some(chapters) = &mut chapters else { return (Some(format!("epubcfi(/6/{})", (i + 1) * 2)), true) };
        let own = p["xPath"].as_str();
        let by_text = Some(squeeze(text)).filter(|t| !t.is_empty()).and_then(|t| Query::new(&t, &Rules::default()).ok()).and_then(|q| chapters.find(i, &q, own.is_some()));
        if by_text.is_some() {
            return (by_text, true);
        }
        let base = chapters.book.spine[i].cfi.clone();
        let by_place = own.filter(|x| x.starts_with("/body/DocFragment[")).and_then(|x| {
            let doc = chapters.doc(i)?;
            let find = |x: &str| xpointer::find(crate::dom::Dom(doc), &xpointer::Layout::Epub, i, &its_own(x));
            let a = find(x)?;
            let b = p["xPathEnd"].as_str().and_then(find).unwrap_or(a);
            if a == b { cfi::point(doc, &base, a) } else { cfi::range(doc, &base, a, b) }
        });
        if by_place.is_some() { (by_place, true) } else { (None, own.is_none()) }
    };
    let mut out = Incoming::default();
    for (kind, list) in [("annotation", &doc["citations"]), ("bookmark", &doc["bookmarks"])] {
        for n in list.as_array().into_iter().flatten() {
            let Some(uri) = n["note_uri"].as_str().filter(|u| !u.is_empty()) else { continue };
            let p = position(&n["note_data"]);
            let Some(i) = section_of(&p) else {
                out.unmatched += 1;
                continue;
            };
            let body = n["note_body"].as_str().unwrap_or_default();
            let (found, sure) = place(&p, i, if kind == "annotation" { body } else { "" });
            out.unmatched += usize::from(found.is_none() && !sure);
            let created_at = number(&n["note_insert_time"]).unwrap_or_else(now);
            let mark = n["note_mark"].as_u64().and_then(|m| ["yellow", "green", "blue", "red", "violet"].get(m as usize)).unwrap_or(&"yellow");
            let marked = kind == "annotation";
            out.notes.push(Note {
                id: format!("readera-{uri}"), kind: kind.into(), cfi: found.unwrap_or_else(|| format!("epubcfi(/6/{}!)", (i + 1) * 2)), page: fixed.as_ref().map(|_| i as f64 + 1.0), text: Some(body.to_owned()), style: marked.then(|| "highlight".into()),
                color: marked.then(|| (*mark).into()), note: n["note_extra"].as_str().unwrap_or_default().to_owned(), created_at, updated_at: number(&n["note_modified_time"]).unwrap_or(created_at), ..Note::default()
            });
        }
    }
    let p = position(&doc["data"]["doc_position"]);
    out.location = section_of(&p).and_then(|i| place(&p, i, "").0);
    if out.notes.is_empty() && out.location.is_none() { Err(NONE.into()) } else { Ok(out) }
}

/// As KOReader would write it: ReadEra has the book's own `body` in it, and boxes that aren't in the book.
fn its_own(pointer: &str) -> String {
    static OWN: LazyLock<[Regex; 2]> = LazyLock::new(|| [r"^(/body/DocFragment\[\d+\]/body)/(?:html/)?body", r"/autoBoxing(\[\d+\])?"].map(|r| Regex::new(r).unwrap()));
    OWN[1].replace_all(&OWN[0].replace(pointer, "$1"), "").into_owned()
}

/// Which of a backup's books this is: by its title, or else by all of its file.
fn this_book<'a>(docs: &'a [Value], path: &Path, book: &library::Book) -> Option<&'a Value> {
    let plain = |s: &str| {
        let s: String = s.to_lowercase().nfkd().filter(|c| !unicode_normalization::char::is_combining_mark(*c)).map(|c| if c.is_alphanumeric() { c } else { ' ' }).collect();
        s.split_whitespace().collect::<Vec<_>>().join(" ")
    };
    let get = |d: &Value, keys: &[&str]| keys.iter().find_map(|k| d["data"][*k].as_str().filter(|s| !s.is_empty())).map(plain).unwrap_or_default();
    let titles: Vec<String> = [Some(&book.title), book.source_title.as_ref()].into_iter().flatten().map(|t| plain(t)).filter(|t| !t.is_empty()).collect();
    let live = || docs.iter().filter(|d| d["data"].is_object() && d["data"]["doc_delete_time"].as_u64().is_none_or(|t| t == 0));
    let mut best: Option<(u8, usize, &Value)> = None;
    for d in live() {
        if d["data"]["doc_format"].as_str().is_some_and(|f| !f.is_empty() && !f.eq_ignore_ascii_case(&book.format)) {
            continue;
        }
        let mut score = 0;
        for name in [get(d, &["user_title", "doc_title"]), get(d, &["doc_file_name_title"])].iter().filter(|n| !n.is_empty()) {
            for title in &titles {
                let (short, long) = (name.len().min(title.len()), name.len().max(title.len()));
                let part = short >= 12 && (name.contains(title.as_str()) || title.contains(name.as_str())) && short * 2 >= long;
                score = score.max(if name == title { 2 } else { u8::from(part) });
            }
        }
        let author = plain(&book.author);
        if score > 0 && !author.is_empty() && author == get(d, &["user_authors", "doc_authors"]) {
            score += 1;
        }
        let notes = d["citations"].as_array().map_or(0, Vec::len) + d["bookmarks"].as_array().map_or(0, Vec::len);
        if score >= 2 && best.is_none_or(|b| (score, notes) > (b.0, b.1)) {
            best = Some((score, notes, d));
        }
    }
    best.map(|b| b.2).or_else(|| {
        use md5::Digest;
        let whole = std::fs::read(path).ok()?;
        let hash: String = md5::Md5::digest(&whole).iter().map(|b| format!("{b:02x}")).collect();
        live().find(|d| d["data"]["doc_md5"].as_str().is_some_and(|m| m.eq_ignore_ascii_case(&hash)))
    })
}

/// Puts these among a book's own. How many are new, or newer than what was there.
pub fn merge(own: &mut Vec<Note>, incoming: Vec<Note>) -> usize {
    let mut count = 0;
    for mut note in incoming {
        let at = now();
        let ids: HashSet<String> = strokes(&note).iter().map(|s| s["id"].to_string()).collect();
        // Strokes have times of their own: a deletion from before now would take them.
        let drawn_now = |note: &mut Note, at: u64| {
            let ink = note.rest.get_mut(merge::INK).and_then(Value::as_array_mut).into_iter().flatten();
            ink.filter(|s| ids.contains(&s["id"].to_string())).for_each(|s| s["t"] = at.into());
        };
        let Some(n) = own.iter_mut().find(|n| n.id == note.id) else {
            drawn_now(&mut note, at);
            if note.kind == merge::INK {
                note.rest.entry(merge::META).or_insert_with(|| json!({}));
            }
            own.push(Note { updated_at: at, ..note });
            count += 1;
            continue;
        };
        let later = at.max(n.changed_at() + 1);
        if n.deleted_at.is_some() {
            if note.kind == merge::INK {
                let mut meta = merge::Meta::of(n);
                let theirs = merge::Meta::of(&note);
                (meta.wrap, meta.ratio) = (theirs.wrap.or(meta.wrap), theirs.ratio.or(meta.ratio));
                note.rest.insert(merge::META.into(), meta.write());
            }
            *n = Note { deleted_at: None, ..note.over(n) };
        } else if n.updated_at < note.updated_at {
            *n = if note.kind == merge::INK { merge::merge(n, &note) } else { note.over(n) };
        } else {
            continue;
        }
        n.updated_at = later;
        drawn_now(n, later);
        count += 1;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: &str, text: &str, color: &str) -> Note {
        Note { id: id.into(), kind: "annotation".into(), cfi: "epubcfi(/6/4!/4/2,/1:0,/1:4)".into(), text: Some(text.into()), color: Some(color.into()), style: Some("highlight".into()), note: "Mine".into(), page: Some(7.0), updated_at: 1_700_000_000_000, ..Note::default() }
    }

    #[test]
    fn notes_go_out_as_readest_writes_them() {
        let book = library::Book { hash: "h".into(), title: "T".into(), author: "A".into(), format: "EPUB".into(), ..Default::default() };
        let groups = [Group { label: "One".into(), notes: vec![note("a", "First\nline", "yellow"), note("b", "Second", "red")] }];
        let export = Export { include_date: false, excluded_colors: vec!["red".into()], ..Export::default() };
        let out = export.render(&book, &export.chosen(&groups), &HashMap::new(), &Config::default());
        assert_eq!(out, "# T\n**Author**: A\n\n---\n\n## Highlights & Annotations\n\n### One\n> First\n> line\n\n**Note**: Mine\n\n*[Page: 7](readest://book/h/annotation/a?cfi=epubcfi(%2F6%2F4!%2F4%2F2%2C%2F1%3A0%2C%2F1%3A4))*\n\n\n");
        let text = Export { export_format: "text".into(), ..export.clone() }.render(&book, &export.chosen(&groups), &HashMap::new(), &Config::default());
        assert_eq!(text, "T\nAuthor: A\n\n\n\nHighlights & Annotations\n\nOne\nFirst\nline\n\nNote: Mine\n\nPage: 7)"); // as its own pattern leaves it
        let custom = Export { use_custom_template: true, custom_template: "{% for c in chapters %}{% for a in c.annotations %}\n> {{ a.text }}\n{{ a.color | upper }} {{ a.timestamp | date('%Y') }} {{ a.nothing | default('-') }}{{ a.style2 }}{% endfor %}{% endfor %}".into(), ..Export::default() };
        assert_eq!(custom.render(&book, &groups, &HashMap::new(), &Config::default()), "\n> First\n> line\nYELLOW 2023 -\n> Second\nRED 2023 -");
        assert!(Export { use_custom_template: true, ..Export::default() }.render(&book, &groups, &HashMap::new(), &Config::default()).contains("- ❗ Second"));
        let json: Value = serde_json::from_str(&Export { export_format: "json".into(), ..Export::default() }.render(&book, &groups, &HashMap::new(), &Config::default())).unwrap();
        assert_eq!((json["$format"].as_str(), json["annotations"].as_array().map(Vec::len)), (Some("readest-annotations"), Some(2)));
    }

    #[test]
    fn imported_notes_join_the_others() {
        let mut own = vec![Note { deleted_at: Some(9), ..note("a", "x", "red") }, note("b", "y", "red")];
        assert_eq!(merge(&mut own, vec![note("a", "x", "blue"), note("b", "y", "blue"), note("c", "z", "blue")]), 2);
        assert_eq!(own.iter().map(|n| (n.id.as_str(), n.color.as_deref(), n.is_shown())).collect::<Vec<_>>(), [("a", Some("blue"), true), ("b", Some("red"), true), ("c", Some("blue"), true)]);
    }
}
