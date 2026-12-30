//! The EPUB container: package document, spine, table of contents, cover and files.

use crate::{Result, formats};
use percent_encoding::percent_decode_str;
use regex::Regex;
use roxmltree::{Document, Node, ParsingOptions};
use serde_json::{Map, Value, json};
use std::{collections::HashMap, fs::File, io::{BufReader, Read}, path::Path, sync::{LazyLock, Mutex}};
use zip::ZipArchive;

/// No file in a book unpacks to more than this (a zip bomb would).
const MAX_FILE: u64 = 256 << 20;

/// Bytes of text to a page, in Readest's page numbers.
pub(crate) const LOCATION: u64 = 1500;

pub struct Book {
    pub title: String,
    pub author: String,
    pub metadata: Metadata,
    pub spine: Vec<SpineItem>,
    pub toc: Vec<TocItem>,
    /// Where the pages of the printed book are, if it says so.
    pub pages: Vec<TocItem>,
    pub cover: Option<String>,
    pub kind: Kind,
    /// Whether its pages go from right to left, if it says so.
    pub rtl: Option<bool>,
    /// What its places call each of its chapters, if not by where that is in the book.
    slots: Vec<usize>,
    /// The chapters that aren't the story, as its cover and its contents; and those it begins with (`true`).
    pub landmarks: Vec<(usize, bool)>,
    pub(crate) pdf_reflow: bool,
    files: Files,
}

/// What KOReader takes a book for: it names places in some by what is in the file itself.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Epub,
    Fiction,
    Mobi,
}

enum Files {
    Zip(Box<Mutex<ZipArchive<BufReader<File>>>>),
    /// Those of a book of another kind, as if it were an EPUB.
    Made(MadeFiles),
}

type MadeFiles = Box<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

/// A book of another kind, taken apart into what an EPUB has.
pub struct Made {
    pub metadata: Metadata,
    pub spine: Vec<MadeItem>,
    pub toc: Vec<TocItem>,
    /// The file that is its cover.
    pub cover: Option<String>,
    pub kind: Kind,
    pub read: MadeFiles,
}

pub struct MadeItem {
    pub path: String,
    pub xhtml: bool,
    pub size: u64,
}

impl From<Made> for Book {
    fn from(made: Made) -> Self {
        // foliate-js numbers sections without a CFI of their own.
        let spine = made.spine.into_iter().enumerate().map(|(i, s)| SpineItem { path: s.path, xhtml: s.xhtml, cfi: format!("/6/{}", (i + 1) * 2), size: s.size, overlay: None }).collect();
        let author = list_names(&made.metadata.authors, made.metadata.languages.first().map_or("en", |l| l));
        Self { title: made.metadata.title.clone(), author, metadata: made.metadata, spine, toc: made.toc, pages: Vec::new(), cover: made.cover, kind: made.kind, rtl: None, slots: Vec::new(), landmarks: Vec::new(), pdf_reflow: false, files: Files::Made(made.read) }
    }
}

pub struct SpineItem {
    /// Path in the zip.
    pub path: String,
    pub xhtml: bool,
    /// The CFI steps to this item in the package document: `/6/4[id]`.
    pub cfi: String,
    /// Unpacked bytes, for progress through the book: none where it isn't in the reading order.
    pub size: u64,
    /// Where its narrator's part in it is told.
    pub overlay: Option<String>,
}

/// What the package document says of the book, read as foliate-js does: an edition's identity
/// in Readest is made of it.
#[derive(Clone, Debug, Default)]
pub struct Metadata {
    pub title: String,
    pub authors: Vec<String>,
    /// The one that is the book's, if it says which.
    pub identifier: String,
    pub identifiers: Vec<Identifier>,
    pub subtitle: String,
    /// Calibre's own columns, as foliate-js reads them.
    pub columns: Vec<Value>,
    pub languages: Vec<String>,
    pub publisher: String,
    pub published: String,
    pub description: String,
    pub subjects: Vec<String>,
    pub series: String,
    pub series_index: String,
}

#[derive(Clone, Debug)]
pub struct Identifier {
    pub scheme: Option<String>,
    pub value: String,
}

impl Identifier {
    pub fn normalized(&self) -> String {
        let v = &self.value;
        match () {
            _ if self.scheme.is_some() => v.clone(),
            _ if v.contains("urn:") => v.rsplit(':').next().unwrap_or_default().to_owned(),
            _ => v.split_once(':').map_or(v.as_str(), |(_, rest)| rest).to_owned(),
        }
    }
}

impl Metadata {
    /// Readest's `BookMetadata`.
    pub fn to_json(&self) -> Value {
        let some = |s: &str| (!s.is_empty()).then(|| Value::from(s));
        // One of something is itself, not a list.
        let list = |all: Vec<Value>| match all.len() {
            0 => None,
            1 => all.into_iter().next(),
            _ => Some(Value::from(all)),
        };
        let texts = |all: &[String]| list(all.iter().map(|s| Value::from(s.as_str())).collect());
        let own = if self.identifier.is_empty() { self.identifiers.first().map_or("", |i| &i.value) } else { &self.identifier };
        let ids = self.identifiers.iter().map(|id| match &id.scheme {
            Some(scheme) => json!({ "scheme": scheme, "value": id.value }),
            None => Value::from(id.value.as_str()),
        });
        let series = some(&self.series).map(|name| match some(&self.series_index) {
            Some(position) => json!({ "series": { "name": name, "position": position } }),
            None => json!({ "series": { "name": name } }),
        });
        let fields = [
            ("title", some(&self.title)),
            ("author", texts(&self.authors)),
            ("subtitle", some(&self.subtitle)),
            ("identifier", some(own)),
            ("altIdentifier", list(ids.collect()).filter(|ids| ids.as_str() != Some(own))),
            ("language", texts(&self.languages)),
            ("publisher", some(&self.publisher)),
            ("published", some(&self.published)),
            ("description", some(&self.description)),
            ("subject", texts(&self.subjects)),
            ("belongsTo", series),
            ("calibreColumns", (!self.columns.is_empty()).then(|| self.columns.clone().into())),
        ];
        fields.into_iter().filter_map(|(k, v)| Some((k.to_owned(), v?))).collect::<Map<_, _>>().into()
    }
}

#[derive(Clone, Debug)]
pub struct TocItem {
    pub label: String,
    pub section: usize,
    pub fragment: Option<String>,
    pub depth: usize,
}

struct ManifestItem {
    path: String,
    media_type: String,
    properties: String,
    overlay: Option<String>,
}

impl Book {
    /// The first of its languages, or "".
    pub fn language(&self) -> &str {
        self.metadata.languages.first().map_or("", |l| l)
    }

    /// Its places call its chapters by these numbers.
    pub fn numbered(mut self, slots: Vec<usize>) -> Self {
        self.spine.iter_mut().zip(&slots).for_each(|(item, slot)| item.cfi = format!("/6/{}", (slot + 1) * 2));
        self.slots = slots;
        self
    }

    /// The chapter that a place is in.
    pub fn section_of(&self, cfi: &str) -> Option<usize> {
        let slot = crate::cfi::section(cfi)?;
        if self.slots.is_empty() { Some(slot) } else { self.slots.iter().position(|s| *s == slot) }
    }

    pub fn open(path: &Path) -> Result<Self> {
        if path.ends_with(crate::feeds::FILE) {
            return crate::feeds::open(path);
        }
        let format = formats::format(path)?;
        if let Some(made) = formats::open(path, format, None)? {
            return Ok(made.into());
        }
        let file = File::open(path).map_err(|e| format!("Can't open {}: {e}", path.display()))?;
        let mut zip = ZipArchive::new(BufReader::new(file)).map_err(|e| format!("It isn't a whole EPUB file ({e})."))?;
        let container = read(&mut zip, "META-INF/container.xml")?;
        let opf_path = xml(&container, |d| {
            find(d.root(), "rootfile").and_then(|n| n.attribute("full-path")).map(str::to_owned)
        })?
        .ok_or("The EPUB names no package document")?;
        let opf = read(&mut zip, &opf_path)?;
        let (mut book, nav, ncx) = xml(&opf, |d| package(d, &opf_path))??;
        let rtl = xml(&opf, progression)?;
        let guide: Vec<(String, String)> = xml(&opf, |d| all(d.root(), "reference").filter_map(|r| Some((r.attribute("type")?.to_owned(), r.attribute("href")?.to_owned()))).collect())?;
        // `size` says so far whether the item is in the reading order.
        for item in &mut book.0 {
            item.size *= index(&zip, &item.path)
                .and_then(|i| Some(zip.by_index_raw(i).ok()?.size()))
                .unwrap_or(0);
        }
        let sections: HashMap<&str, usize> =
            book.0.iter().enumerate().map(|(i, s)| (s.path.as_str(), i)).collect();
        let (mut toc, mut pages) = (Vec::new(), Vec::new());
        let mut landmarks = Vec::new();
        if let Some(nav) = nav
            && let Ok(text) = read(&mut zip, &nav) {
                let _ = xml(&text, |d| {
                    nav_toc(d, "toc", &nav, &sections, &mut toc);
                    nav_toc(d, "page-list", &nav, &sections, &mut pages);
                    let marks = all(d.root(), "nav").find(|n| types(n).any(|t| t == "landmarks"));
                    landmarks = marks.into_iter().flat_map(|n| all(n, "a")).filter_map(|a| landmark(types(&a), a.attribute("href")?, &nav, &sections)).collect();
                });
            }
        if let (true, Some(ncx)) = (toc.is_empty() || pages.is_empty(), ncx)
            && let Ok(text) = read(&mut zip, &ncx) {
                let _ = xml(&text, |d| {
                    if let (true, Some(map)) = (toc.is_empty(), find(d.root(), "navMap")) {
                        ncx_toc(map, "navPoint", &ncx, &sections, 0, &mut toc);
                    }
                    if let (true, Some(list)) = (pages.is_empty(), find(d.root(), "pageList")) {
                        ncx_toc(list, "pageTarget", &ncx, &sections, 0, &mut pages);
                    }
                });
            }
        let (spine, metadata, cover) = book;
        if landmarks.is_empty() {
            let sections: HashMap<&str, usize> = spine.iter().enumerate().map(|(i, s)| (s.path.as_str(), i)).collect();
            landmarks = guide.iter().filter_map(|(kind, href)| landmark(std::iter::once(kind.as_str()), href, &opf_path, &sections)).collect();
        }
        let title = metadata.title.clone();
        let author = list_names(&metadata.authors, metadata.languages.first().map_or("en", |l| l));
        Ok(Self { title, author, metadata, spine, toc, pages, cover, kind: Kind::Epub, rtl, slots: Vec::new(), landmarks, pdf_reflow: false, files: Files::Zip(Box::new(Mutex::new(zip))) })
    }

    /// What its narrator reads of a chapter. Nothing where the book lacks the recording.
    pub fn narrated(&self, section: usize) -> Vec<crate::speech::narrated::Piece> {
        let Some(at) = self.spine.get(section).and_then(|s| s.overlay.as_ref()) else { return Vec::new() };
        let mut all = self.read(at).map(|smil| crate::speech::narrated::pieces(&String::from_utf8_lossy(&smil), at)).unwrap_or_default();
        let mut there = HashMap::new();
        all.retain(|p| *there.entry(p.path.clone()).or_insert_with(|| self.has(&p.path)));
        all
    }

    /// Whether it has a recording of its own: the first chapter that tells of one has it.
    pub fn has_narrator(&self) -> bool {
        self.spine.iter().position(|s| s.overlay.is_some()).is_some_and(|i| !self.narrated(i).is_empty())
    }

    /// Whether this file is in it, and not empty.
    fn has(&self, path: &str) -> bool {
        match &self.files {
            Files::Zip(zip) => {
                let mut zip = zip.lock().unwrap();
                index(&zip, path).is_some_and(|i| zip.by_index_raw(i).is_ok_and(|f| f.size() > 0))
            }
            Files::Made(_) => false,
        }
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        match &self.files {
            Files::Zip(zip) => read(&mut zip.lock().unwrap(), path),
            Files::Made(read) => read(path).ok_or_else(|| format!("{path} is missing from the book")),
        }
    }

    /// How far through the book `fraction` of section `i` is, 0 to 1, by unpacked size.
    pub fn progress(&self, i: usize, fraction: f64) -> f64 {
        let size = |s: &[SpineItem]| s.iter().map(|s| s.size as f64).sum::<f64>();
        let at = size(&self.spine[..i]) + self.spine[i].size as f64 * fraction;
        (at / size(&self.spine).max(1.0)).clamp(0.0, 1.0)
    }

    /// Where the contents entries are: chapter, and how far into it. Takes a while, as all chapters are read.
    pub fn parts_of_contents(&self) -> Vec<(usize, f64)> {
        let mut read: Option<(usize, String)> = None;
        self.toc.iter().map(|t| {
            let Some(id) = &t.fragment else { return (t.section, 0.0) };
            if read.as_ref().is_none_or(|r| r.0 != t.section) {
                let source = self.spine.get(t.section).and_then(|s| self.read(&s.path).ok()).unwrap_or_default();
                read = Some((t.section, String::from_utf8_lossy(&source).into_owned()));
            }
            (t.section, Self::fragment_in(&read.as_ref().unwrap().1, id))
        }).collect()
    }

    /// How far into a chapter's file an element is.
    fn fragment_in(source: &str, id: &str) -> f64 {
        // One that a book of another kind names by something else.
        if let Some(attribute) = id.strip_prefix('[').and_then(|i| i.strip_suffix(']')).and_then(|i| i.split_once('=')) {
            return source.find(&format!("{}=\"{}\"", attribute.0, attribute.1)).unwrap_or(0) as f64 / source.len().max(1) as f64;
        }
        let at = ["id", "name"].iter().flat_map(|a| ['"', '\''].map(|q| format!("{a}={q}{id}{q}"))).find_map(|a| source.find(&a));
        at.unwrap_or(0) as f64 / source.len().max(1) as f64
    }

    /// Readest's page numbers: how many there are,
    pub fn locations(&self) -> u64 {
        self.spine.iter().map(|s| s.size).sum::<u64>().div_ceil(LOCATION).max(1)
    }

    /// and the one, from 1, at `fraction` of section `i`.
    pub fn location(&self, i: usize, fraction: f64) -> u64 {
        let before: u64 = self.spine[..i].iter().map(|s| s.size).sum();
        ((before as f64 + self.spine[i].size as f64 * fraction) as u64 / LOCATION + 1).min(self.locations())
    }
}

/// "A, B, and C" in English, plainly "A, B, C" in the rest.
fn list_names(names: &[String], language: &str) -> String {
    match names {
        [a, b] if language.starts_with("en") => format!("{a} and {b}"),
        [first @ .., last] if !first.is_empty() && language.starts_with("en") => format!("{}, and {last}", first.join(", ")),
        _ => names.join(", "),
    }
}

type Package = (Vec<SpineItem>, Metadata, Option<String>);

/// White space as HTML has it: a no-break space is not.
fn squeeze(s: &str) -> String {
    s.split(['\t', '\n', '\x0C', '\r', ' ']).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
}

/// What Calibre's own columns say of a book: in one element for all in EPUB 3, or one for each. Those that are empty are left out.
fn columns(node: Node) -> Vec<Value> {
    let plain = |v: &Value| if v["__class__"] == "datetime.datetime" { v["__value__"].clone() } else { v.clone() };
    let column = |key: &str, of: &Value| {
        let (label, kind, value) = (key.strip_prefix('#')?, of["datatype"].as_str().unwrap_or("text"), plain(&of["#value#"]));
        let is_empty = value.is_null() || value == "" || value.as_array().is_some_and(Vec::is_empty) || kind == "datetime" && value.as_str().is_some_and(|v| v.starts_with("0101-01-01")) || kind == "rating" && value.as_f64() == Some(0.0);
        let mut out = json!({ "label": label, "name": of["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(label), "datatype": kind, "value": value });
        let extra = plain(&of["#extra#"]);
        if !extra.is_null() {
            out["extra"] = extra;
        }
        (!is_empty).then_some(out)
    };
    let read = |text: &str| serde_json::from_str::<Value>(text).unwrap_or_default();
    let new: Vec<Value> = all(node, "meta").filter(|m| m.attribute("property").is_some_and(|p| p.eq_ignore_ascii_case("calibre:user_metadata"))).flat_map(|m| match read(&texts(m)) {
        Value::Object(each) => each.iter().filter_map(|(k, v)| column(k, v)).collect(),
        _ => Vec::new(),
    }).collect();
    if !new.is_empty() {
        return new;
    }
    all(node, "meta").filter_map(|m| column(m.attribute("name")?.strip_prefix("calibre:user_metadata:")?, &read(m.attribute("content")?))).collect()
}

fn metadata(root: Node) -> Metadata {
    const DC: &str = "http://purl.org/dc/elements/1.1/";
    const OPF: &str = "http://www.idpf.org/2007/opf";
    let Some(node) = find(root, "metadata") else { return Metadata::default() };
    let dc = |name: &'static str| {
        all(node, name).filter(|n| n.tag_name().namespace().is_none_or(|ns| ns == DC)).collect::<Vec<_>>()
    };
    let text = |n: &Node| squeeze(&texts(*n));
    let first = |name| dc(name).first().map(text).unwrap_or_default();
    // EPUB 3 says more of an element in others that name its id; EPUB 2 in attributes.
    let refined = |n: &Node, property: &str| {
        let id = n.attribute("id")?;
        let about = |m: &Node| m.attribute("refines").is_some_and(|r| r.strip_prefix('#') == Some(id));
        all(node, "meta").find(|m| about(m) && m.attribute("property") == Some(property)).map(|m| text(&m))
    };
    let role = |n: &Node| refined(n, "role").or_else(|| n.attribute((OPF, "role")).map(str::to_owned)).unwrap_or_default();
    let titles = dc("title");
    let title = titles.iter().find(|t| refined(t, "title-type").as_deref() == Some("main")).or(titles.first());
    // Someone in another known role isn't the author, creator or not.
    let known = ["art", "clr", "edt", "ill", "nrt", "trl", "pbl"];
    let creators = dc("creator").into_iter().filter(|n| !known.contains(&role(n).as_str()));
    let contributors = dc("contributor").into_iter().filter(|n| role(n) == "aut");
    let identifiers = dc("identifier").iter().map(|n| {
        let (value, lower) = (text(n), text(n).to_lowercase());
        let plain = |value| Identifier { scheme: None, value };
        if lower.starts_with("urn:") {
            return plain(value);
        }
        if lower.starts_with("doi:") {
            return plain(format!("urn:{value}"));
        }
        match n.attribute((OPF, "scheme")).filter(|_| refined(n, "identifier-type").is_none()) {
            Some(s) if ["doi", "isbn", "uuid"].contains(&s.to_lowercase().as_str()) => plain(format!("urn:{s}:{value}")),
            Some(s) => Identifier { scheme: Some(s.to_owned()), value },
            None => plain(value),
        }
    }).collect();
    let named = |name: &str| all(node, "meta").find(|m| m.attribute("name") == Some(name)).and_then(|m| m.attribute("content"));
    let collection = all(node, "meta").find(|m| {
        m.attribute("property") == Some("belongs-to-collection") && refined(m, "collection-type").as_deref() == Some("series")
    });
    let (series, series_index) = match collection {
        Some(c) => (text(&c), refined(&c, "group-position").unwrap_or_default()),
        None => (squeeze(named("calibre:series").unwrap_or_default()), named("calibre:series_index").unwrap_or_default().to_owned()),
    };
    let unique = root.attribute("unique-identifier");
    let ids = dc("identifier");
    let identifier = ids.iter().find(|n| unique.is_some() && n.attribute("id") == unique).or(ids.first()).map(text).unwrap_or_default();
    let dates = dc("date");
    let published = dates.iter().find(|d| d.attribute((OPF, "event")) == Some("publication")).or(dates.first());
    Metadata {
        title: title.map(text).unwrap_or_default(),
        authors: creators.chain(contributors).map(|n| text(&n)).filter(|n| !n.is_empty()).collect(),
        identifier,
        identifiers,
        subtitle: titles.iter().find(|t| refined(t, "title-type").as_deref() == Some("subtitle")).map(text).unwrap_or_default(),
        columns: columns(node),
        languages: dc("language").iter().map(text).filter(|l| !l.is_empty()).collect(),
        publisher: first("publisher"),
        published: published.map(text).unwrap_or_default(),
        description: first("description"),
        subjects: dc("subject").iter().map(text).filter(|s| !s.is_empty()).collect(),
        // Calibre writes 1.0 for 1.
        series_index: series_index.trim_end_matches(".0").to_owned(),
        series,
    }
}

/// Which way the pages go.
fn progression(d: &Document) -> Option<bool> {
    find(d.root_element(), "spine")?.attribute("page-progression-direction").filter(|d| *d != "default").map(|d| d == "rtl")
}

fn package(d: &Document, opf_path: &str) -> Result<(Package, Option<String>, Option<String>)> {
    let root = d.root_element();
    let mut manifest = HashMap::new();
    for item in all(root, "item") {
        if let (Some(id), Some(href)) = (item.attribute("id"), item.attribute("href")) {
            manifest.insert(
                id,
                ManifestItem {
                    path: resolve(opf_path, href).0,
                    media_type: item.attribute("media-type").unwrap_or_default().split(';').next().unwrap_or_default().trim().to_lowercase(),
                    properties: item.attribute("properties").unwrap_or_default().to_owned(),
                    overlay: item.attribute("media-overlay").map(str::to_owned),
                },
            );
        }
    }
    let spine_node = find(root, "spine").ok_or("The EPUB has no reading order")?;
    // CFI steps count element children from 2 in twos, with the element's id after its step.
    let step = |n: Node| {
        let k = n.prev_siblings().skip(1).filter(Node::is_element).count();
        let id = n.attribute("id").map(|id| format!("[{}]", crate::cfi::escape(id))).unwrap_or_default();
        format!("/{}{id}", 2 * (k + 1))
    };
    let spine: Vec<_> = all(spine_node, "itemref")
        .filter_map(|r| {
            let item = manifest.get(r.attribute("idref")?)?;
            Some(SpineItem {
                path: item.path.clone(),
                xhtml: item.media_type != "text/html",
                cfi: step(spine_node) + &step(r),
                size: u64::from(r.attribute("linear") != Some("no")),
                overlay: item.overlay.as_deref().and_then(|o| manifest.get(o)).map(|o| o.path.clone()),
            })
        })
        .collect();
    if spine.is_empty() {
        return Err("The EPUB has no chapters".into());
    }
    let has = |i: &&ManifestItem, p: &str| i.properties.split_whitespace().any(|x| x == p);
    let is_image = |i: &&ManifestItem| i.media_type.starts_with("image/");
    let cover_id = all(root, "meta")
        .find(|m| m.attribute("name") == Some("cover"))
        .and_then(|m| m.attribute("content"));
    let cover = manifest
        .values()
        .find(|i| has(i, "cover-image"))
        .or_else(|| cover_id.and_then(|id| manifest.get(id)).filter(is_image))
        .or_else(|| manifest.values().find(|i| is_image(i) && i.path.to_lowercase().contains("cover")))
        .map(|i| i.path.clone());
    let nav = manifest.values().find(|i| has(i, "nav")).map(|i| i.path.clone());
    let ncx = spine_node
        .attribute("toc")
        .and_then(|id| manifest.get(id))
        .or_else(|| manifest.values().find(|i| i.media_type == "application/x-dtbncx+xml"))
        .map(|i| i.path.clone());
    Ok(((spine, metadata(root), cover), nav, ncx))
}

fn entry(label: String, href: &str, from: &str, sections: &HashMap<&str, usize>, depth: usize) -> Option<TocItem> {
    let (path, fragment) = resolve(from, href);
    let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(TocItem { label, section: *sections.get(path.as_str())?, fragment, depth })
}

fn types<'a>(n: &Node<'a, '_>) -> impl Iterator<Item = &'a str> + use<'a> {
    n.attributes().find(|a| a.name() == "type").map_or("", |a| a.value()).split_whitespace()
}

fn landmark<'a>(kinds: impl Iterator<Item = &'a str>, href: &str, from: &str, sections: &HashMap<&str, usize>) -> Option<(usize, bool)> {
    let begins = kinds.map(|k| match k {
        "bodymatter" | "text" => Some(true),
        "cover" | "titlepage" | "title-page" | "toc" | "copyright-page" | "colophon" => Some(false),
        _ => None,
    }).max().flatten()?;
    Some((*sections.get(resolve(from, href).0.as_str())?, begins))
}

fn texts(n: Node) -> String {
    n.descendants().filter(Node::is_text).filter_map(|t| t.text()).collect()
}

fn nav_toc(d: &Document, what: &str, from: &str, sections: &HashMap<&str, usize>, out: &mut Vec<TocItem>) {
    let is_toc = |n: &Node| {
        n.attributes().any(|a| a.name() == "type" && a.value().split_whitespace().any(|t| t == what))
    };
    let navs: Vec<_> = all(d.root(), "nav").collect();
    let first = navs.first().filter(|_| what == "toc");
    let Some(nav) = navs.iter().find(|n| is_toc(n)).or(first) else { return };
    for a in all(*nav, "a") {
        let depth = a.ancestors().take_while(|n| n != nav).filter(|n| n.tag_name().name() == "ol").count();
        if let Some(href) = a.attribute("href") {
            out.extend(entry(texts(a), href, from, sections, depth.saturating_sub(1)));
        }
    }
}

fn ncx_toc(n: Node, kind: &str, from: &str, sections: &HashMap<&str, usize>, depth: usize, out: &mut Vec<TocItem>) {
    for point in n.children().filter(|c| c.tag_name().name() == kind) {
        let child = |name| point.children().find(|c| c.tag_name().name() == name);
        if let (Some(label), Some(src)) = (child("navLabel"), child("content").and_then(|c| c.attribute("src"))) {
            out.extend(entry(texts(label), src, from, sections, depth));
        }
        ncx_toc(point, kind, from, sections, depth + 1, out);
    }
}

fn all<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> impl Iterator<Item = Node<'a, 'i>> {
    n.descendants().filter(move |c| c.tag_name().name() == name)
}

fn find<'a, 'i>(n: Node<'a, 'i>, name: &'static str) -> Option<Node<'a, 'i>> {
    all(n, name).next()
}

fn xml<T>(bytes: &[u8], f: impl FnOnce(&Document) -> T) -> Result<T> {
    // ponytail: &nbsp; is the one HTML entity seen in package and nav files; the parser knows XML's five.
    let text = decode(bytes).replace("&nbsp;", "\u{a0}");
    // Comments go: `--` is not allowed inside one, and KindleUnpack copies the title into one of the package's.
    static COMMENT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)(<!\[CDATA\[.*?\]\]>)|<!--.*?-->").unwrap());
    let text = COMMENT.replace_all(&text, "$1");
    let options = ParsingOptions { allow_dtd: true, ..Default::default() };
    let d = Document::parse_with_options(text.trim_start(), options).map_err(|e| format!("Bad XML: {e}"))?;
    Ok(f(&d))
}

/// UTF-8, or UTF-16 where its byte order mark says so.
pub fn decode(bytes: &[u8]) -> String {
    let wide = |b: &[u8], f: fn([u8; 2]) -> u16| {
        String::from_utf16_lossy(&b.as_chunks::<2>().0.iter().map(|c| f([c[0], c[1]])).collect::<Vec<_>>())
    };
    match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [0xFF, 0xFE, rest @ ..] => wide(rest, u16::from_le_bytes),
        [0xFE, 0xFF, rest @ ..] => wide(rest, u16::from_be_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

/// `href` from the file at `from`: a path in the zip, and its fragment.
pub fn resolve(from: &str, href: &str) -> (String, Option<String>) {
    let (path, fragment) = href.split_once('#').map_or((href, None), |(p, f)| (p, Some(f)));
    let text = |s: &str| percent_decode_str(s).decode_utf8_lossy().into_owned();
    let fragment = fragment.filter(|f| !f.is_empty()).map(text);
    if path.is_empty() {
        return (from.to_owned(), fragment);
    }
    let path = text(path);
    let dir = if path.starts_with('/') { "" } else { from.rsplit_once('/').map_or("", |d| d.0) };
    let mut parts = Vec::new();
    for part in dir.split('/').chain(path.split('/')) {
        match part {
            "" | "." => {}
            ".." => drop(parts.pop()),
            p => parts.push(p),
        }
    }
    (parts.join("/"), fragment)
}

fn index(zip: &ZipArchive<BufReader<File>>, path: &str) -> Option<usize> {
    // Some books name a file in another case than they store it.
    zip.index_for_name(path)
        .or_else(|| zip.file_names().position(|n| n.is_ok_and(|n| n.eq_ignore_ascii_case(path))))
}

fn read(zip: &mut ZipArchive<BufReader<File>>, path: &str) -> Result<Vec<u8>> {
    let i = index(zip, path).ok_or_else(|| format!("{path} is missing from the book"))?;
    let entry = zip.by_index(i).map_err(|e| format!("{path}: {e}"))?;
    let mut bytes = Vec::new();
    entry.take(MAX_FILE).read_to_end(&mut bytes).map_err(|e| format!("{path}: {e}"))?;
    Ok(bytes)
}

#[test]
fn a_comment_may_have_dashes_in_it() {
    let text = xml(b"<a><!-- War -- and Peace --><b>x</b><c><![CDATA[<!-- y -->]]></c></a>", |d| texts(d.root())).unwrap();
    assert_eq!(text, "x<!-- y -->");
}
