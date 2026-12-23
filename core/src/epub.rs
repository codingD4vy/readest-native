//! The EPUB container: package document, spine, table of contents, cover and files.

use crate::Result;
use percent_encoding::percent_decode_str;
use roxmltree::{Document, Node, ParsingOptions};
use std::{collections::HashMap, fs::File, io::BufReader, io::Read, path::Path, sync::Mutex};
use zip::ZipArchive;

/// No file in a book unpacks to more than this (a zip bomb would).
const MAX_FILE: u64 = 256 << 20;

pub struct Book {
    pub title: String,
    pub author: String,
    pub language: String,
    pub spine: Vec<SpineItem>,
    pub toc: Vec<TocItem>,
    pub cover: Option<String>,
    zip: Mutex<ZipArchive<BufReader<File>>>,
}

pub struct SpineItem {
    /// Path in the zip.
    pub path: String,
    pub xhtml: bool,
    /// The CFI steps to this item in the package document: `/6/4[id]`.
    pub cfi: String,
    /// Unpacked bytes, for progress through the book.
    pub size: u64,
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
}

impl Book {
    pub fn open(path: &Path) -> Result<Self> {
        let file = File::open(path).map_err(|e| format!("Can't open {}: {e}", path.display()))?;
        let mut zip = ZipArchive::new(BufReader::new(file)).map_err(|e| format!("Not an EPUB: {e}"))?;
        let container = read(&mut zip, "META-INF/container.xml")?;
        let opf_path = xml(&container, |d| {
            find(d.root(), "rootfile").and_then(|n| n.attribute("full-path")).map(str::to_owned)
        })?
        .ok_or("The EPUB names no package document")?;
        let opf = read(&mut zip, &opf_path)?;
        let (mut book, nav, ncx) = xml(&opf, |d| package(d, &opf_path))??;
        for item in &mut book.0 {
            item.size = index(&zip, &item.path)
                .and_then(|i| Some(zip.by_index_raw(i).ok()?.size()))
                .unwrap_or(0);
        }
        let sections: HashMap<&str, usize> =
            book.0.iter().enumerate().map(|(i, s)| (s.path.as_str(), i)).collect();
        let mut toc = Vec::new();
        if let Some(nav) = nav {
            if let Ok(text) = read(&mut zip, &nav) {
                let _ = xml(&text, |d| nav_toc(d, &nav, &sections, &mut toc));
            }
        }
        if let (true, Some(ncx)) = (toc.is_empty(), ncx) {
            if let Ok(text) = read(&mut zip, &ncx) {
                let _ = xml(&text, |d| {
                    if let Some(map) = find(d.root(), "navMap") {
                        ncx_toc(map, &ncx, &sections, 0, &mut toc);
                    }
                });
            }
        }
        let (spine, title, author, language, cover) = book;
        Ok(Self { title, author, language, spine, toc, cover, zip: Mutex::new(zip) })
    }

    pub fn read(&self, path: &str) -> Result<Vec<u8>> {
        read(&mut self.zip.lock().unwrap(), path)
    }

    /// How far through the book `fraction` of section `i` is, 0 to 1, by unpacked size.
    pub fn progress(&self, i: usize, fraction: f64) -> f64 {
        let size = |s: &[SpineItem]| s.iter().map(|s| s.size as f64).sum::<f64>();
        let at = size(&self.spine[..i]) + self.spine[i].size as f64 * fraction;
        (at / size(&self.spine).max(1.0)).clamp(0.0, 1.0)
    }
}

type Package = (Vec<SpineItem>, String, String, String, Option<String>);

fn package(d: &Document, opf_path: &str) -> Result<(Package, Option<String>, Option<String>)> {
    let root = d.root_element();
    let mut manifest = HashMap::new();
    for item in all(root, "item") {
        if let (Some(id), Some(href)) = (item.attribute("id"), item.attribute("href")) {
            manifest.insert(
                id,
                ManifestItem {
                    path: resolve(opf_path, href).0,
                    media_type: item.attribute("media-type").unwrap_or_default().to_owned(),
                    properties: item.attribute("properties").unwrap_or_default().to_owned(),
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
                size: 0,
            })
        })
        .collect();
    if spine.is_empty() {
        return Err("The EPUB has no chapters".into());
    }
    let text = |name| {
        find(root, name)
            .map(|n| n.descendants().filter_map(|t| t.is_text().then(|| t.text()).flatten()).collect::<String>())
            .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
            .unwrap_or_default()
    };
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
    Ok(((spine, text("title"), text("creator"), text("language"), cover), nav, ncx))
}

fn entry(label: String, href: &str, from: &str, sections: &HashMap<&str, usize>, depth: usize) -> Option<TocItem> {
    let (path, fragment) = resolve(from, href);
    let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
    Some(TocItem { label, section: *sections.get(path.as_str())?, fragment, depth })
}

fn texts(n: Node) -> String {
    n.descendants().filter(Node::is_text).filter_map(|t| t.text()).collect()
}

fn nav_toc(d: &Document, from: &str, sections: &HashMap<&str, usize>, out: &mut Vec<TocItem>) {
    let is_toc = |n: &Node| {
        n.attributes().any(|a| a.name() == "type" && a.value().split_whitespace().any(|t| t == "toc"))
    };
    let navs: Vec<_> = all(d.root(), "nav").collect();
    let Some(nav) = navs.iter().find(|n| is_toc(n)).or(navs.first()) else { return };
    for a in all(*nav, "a") {
        let depth = a.ancestors().take_while(|n| n != nav).filter(|n| n.tag_name().name() == "ol").count();
        if let Some(href) = a.attribute("href") {
            out.extend(entry(texts(a), href, from, sections, depth.saturating_sub(1)));
        }
    }
}

fn ncx_toc(n: Node, from: &str, sections: &HashMap<&str, usize>, depth: usize, out: &mut Vec<TocItem>) {
    for point in n.children().filter(|c| c.tag_name().name() == "navPoint") {
        let child = |name| point.children().find(|c| c.tag_name().name() == name);
        if let (Some(label), Some(src)) = (child("navLabel"), child("content").and_then(|c| c.attribute("src"))) {
            out.extend(entry(texts(label), src, from, sections, depth));
        }
        ncx_toc(point, from, sections, depth + 1, out);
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
    let options = ParsingOptions { allow_dtd: true, ..Default::default() };
    let d = Document::parse_with_options(text.trim_start(), options).map_err(|e| format!("Bad XML: {e}"))?;
    Ok(f(&d))
}

/// UTF-8, or UTF-16 where its byte order mark says so.
pub fn decode(bytes: &[u8]) -> String {
    let wide = |b: &[u8], f: fn([u8; 2]) -> u16| {
        String::from_utf16_lossy(&b.chunks_exact(2).map(|c| f([c[0], c[1]])).collect::<Vec<_>>())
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
