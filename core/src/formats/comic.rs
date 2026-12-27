//! Comics: a zip of pictures, one to a page, as foliate-js reads it (comic-book.js).

use super::{Zip, name_of, names_in, open_zip, read_in};
use crate::{Result, epub::{Identifier, Metadata, TocItem}, pdf::Part, section::Rect};
use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer, images::{Image as Resized, ImageRef}};
use image::RgbaImage;
use regex::Regex;
use serde_json::{Value, json};
use std::{cmp::Ordering, collections::VecDeque, io, path::{Path, PathBuf}, sync::{Arc, LazyLock, Mutex}};

const ENDINGS: [&str; 9] = [".jpg", ".jpeg", ".png", ".gif", ".bmp", ".webp", ".svg", ".jxl", ".avif"];
/// Pages kept as pictures: the ones seen, and one to turn to.
const KEPT: usize = 3;

fn is_picture(name: &str) -> bool {
    let base = name.rsplit('/').next().unwrap_or_default().to_lowercase();
    !name.starts_with("__MACOSX/") && !base.starts_with('.') && ENDINGS.iter().any(|e| base.ends_with(e))
}

/// The pictures in a folder as the pages of a comic: where each is in it, in their order (Readest's utils/comicFolder.ts).
pub fn pages_in(folder: &Path) -> io::Result<Vec<String>> {
    let found = crate::folders::scan(folder, &ENDINGS.map(|e| e[1..].to_owned()), 0)?;
    let within = |p: PathBuf| Some(p.strip_prefix(folder).ok()?.components().map(|c| c.as_os_str().to_string_lossy()).collect::<Vec<_>>().join("/"));
    let mut pages: Vec<_> = found.into_iter().filter_map(within).filter(|p| is_picture(p)).collect();
    pages.sort_by(|a, b| in_order(a, b));
    Ok(pages)
}

/// What a comic goes by that was made of a folder.
pub const FOLDER: &str = "urn:readest:comic-folder-";

/// Where each page of a comic is among those of a folder. None if one of them isn't there.
pub fn moved(comic: &Path, pages: &[String]) -> Result<Option<Vec<usize>>> {
    let zip = open_zip(comic)?;
    let mut old: Vec<_> = names_in(&zip).into_iter().filter(|n| is_picture(n)).collect();
    old.sort_by(|a, b| in_order(a, b));
    Ok(old.iter().map(|o| pages.iter().position(|p| p == o)).collect())
}

/// Those pages as a comic, in a file that is only there until it is a book. `was`: what it was called when it was made of this
/// folder before, and what it goes by. The same pages make the same file, and others another one.
pub fn pack(folder: &Path, pages: &[String], was: Option<(String, String)>) -> io::Result<PathBuf> {
    let (title, id) = was.unwrap_or_else(|| (folder.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), format!("{FOLDER}{}", uuid::Uuid::new_v4())));
    let file = crate::folders::written(&format!("{}.cbz", crate::folders::safe(&title).unwrap_or("Comic".into())), &[])?;
    let mut zip = zip::ZipWriter::new(io::BufWriter::new(std::fs::File::create(&file)?));
    // Pictures are packed already.
    let as_is = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored).last_modified_time(zip::DateTime::default());
    zip.start_file("ComicInfo.xml", as_is)?;
    let title = title.replace('&', "&amp;").replace('<', "&lt;");
    // A book is known by a few places in its file, which may all miss a page that was added: so all of them are told of at its start.
    let mut all = String::new();
    for page in pages {
        let file = folder.join(page);
        all += &format!("{page}\n{}\n{}\n", file.metadata()?.len(), crate::library::hash(&file)?);
    }
    io::Write::write_all(&mut zip, format!("<ComicInfo><Title>{title}</Title><Web>{id}</Web></ComicInfo><!--{}{}-->", " ".repeat(256), crate::shared::md5(&all)).as_bytes())?;
    for page in pages {
        zip.start_file(page, as_is)?;
        io::copy(&mut std::fs::File::open(folder.join(page))?, &mut zip)?;
    }
    zip.finish()?.into_inner().map_err(|e| e.into_error())?;
    Ok(file)
}

/// A plain zip of pictures is a comic, too.
pub fn only_pictures(zip: &Zip) -> bool {
    let base = |n: &str| n.rsplit('/').next().unwrap_or_default().to_lowercase();
    let names: Vec<_> = names_in(zip).into_iter().filter(|n| !n.starts_with("__MACOSX/") && !base(n).starts_with('.') && base(n) != "comicinfo.xml").collect();
    !names.is_empty() && names.iter().all(|n| is_picture(n))
}

/// Folder by folder, and numbers as such: "2.jpg" is before "10.jpg".
fn in_order(a: &str, b: &str) -> Ordering {
    let (one, two): (Vec<_>, Vec<_>) = (a.split('/').collect(), b.split('/').collect());
    one.iter().zip(&two).map(|(a, b)| natural(a, b)).find(|o| o.is_ne()).unwrap_or(one.len().cmp(&two.len()))
}

fn natural(a: &str, b: &str) -> Ordering {
    let pieces = |s: &str| {
        let mut out: Vec<(u8, u128, String)> = Vec::new();
        for c in s.to_lowercase().chars() {
            match (c.to_digit(10), out.last_mut()) {
                (Some(d), Some(last)) if last.0 == 1 => last.1 = last.1.saturating_mul(10).saturating_add(d.into()),
                (Some(d), _) => out.push((1, d.into(), String::new())),
                // Signs come before numbers, and those before letters.
                (None, last) => {
                    let kind = if c.is_alphabetic() { 2 } else { 0 };
                    match last.filter(|l| l.0 == kind) {
                        Some(last) => last.2.push(c),
                        None => out.push((kind, 0, c.into())),
                    }
                }
            }
        }
        out
    };
    pieces(a).cmp(&pieces(b))
}

pub struct Comic {
    zip: Mutex<Zip>,
    pages: Vec<String>,
    sizes: Mutex<Vec<Option<(f32, f32)>>>,
    kept: Mutex<VecDeque<(usize, Arc<RgbaImage>)>>,
    pub toc: Vec<TocItem>,
    pub metadata: Metadata,
    /// Read from right to left.
    pub rtl: bool,
    cover: usize,
}

impl Comic {
    pub fn open(path: &Path) -> Result<Self> {
        let mut zip = open_zip(path)?;
        let names = names_in(&zip);
        let mut pages: Vec<_> = names.iter().filter(|n| is_picture(n)).cloned().collect();
        pages.sort_by(|a, b| in_order(a, b));
        if pages.is_empty() {
            return Err("There are no pictures in this comic".into());
        }
        let info = names.iter().find(|n| n.eq_ignore_ascii_case("ComicInfo.xml")).or_else(|| names.iter().find(|n| n.rsplit('/').next().is_some_and(|b| b.eq_ignore_ascii_case("ComicInfo.xml")))).cloned();
        let comment = serde_json::from_slice::<Value>(zip.comment()).unwrap_or_default();
        let mut found = comment.get("ComicBookInfo/1.0").map(by_comment).unwrap_or_default();
        if let Some(xml) = info.as_ref().and_then(|n| read_in(&mut zip, n)).map(|b| crate::epub::decode(&b)) {
            found.over(by_file(&xml));
        }
        let m = &mut found.metadata;
        if m.title.is_empty() {
            m.title = name_of(path);
        }
        // Its numbers are of its own folder.
        let folder = info.as_ref().and_then(|n| n.rfind('/').map(|i| n[..=i].to_owned())).unwrap_or_default();
        let cover = found.cover.filter(|&c| c < pages.len() && pages.iter().all(|p| p.starts_with(&folder))).unwrap_or(0);
        let mut toc: Vec<TocItem> = Vec::new();
        let mut open = String::new();
        for (section, page) in pages.iter().enumerate() {
            let (dir, name) = page.rsplit_once('/').unwrap_or(("", page));
            if dir != open && !dir.is_empty() {
                toc.push(TocItem { label: dir.to_owned(), section, fragment: None, depth: 0 });
            }
            open = dir.to_owned();
            toc.push(TocItem { label: name.to_owned(), section, fragment: None, depth: usize::from(!dir.is_empty()) });
        }
        let sizes = Mutex::new(vec![None; pages.len()]);
        Ok(Self { zip: Mutex::new(zip), pages, sizes, kept: Default::default(), toc, metadata: found.metadata, rtl: found.rtl, cover })
    }

    pub fn pages(&self) -> usize {
        self.pages.len()
    }

    /// The bytes of the picture that is its cover.
    pub fn cover(&self) -> Option<Vec<u8>> {
        read_in(&mut self.zip.lock().unwrap(), &self.pages[self.cover])
    }

    /// Of a page, in the pixels of its picture. One that can't be read is an empty page.
    pub fn size(&self, page: usize) -> (f32, f32) {
        if let Some(size) = self.sizes.lock().unwrap()[page] {
            return size;
        }
        let read = || {
            let bytes = read_in(&mut self.zip.lock().unwrap(), &self.pages[page])?;
            if self.pages[page].to_lowercase().ends_with(".svg") {
                let small = drawn(&bytes)?;
                return Some((small.width() as f32, small.height() as f32));
            }
            let (w, h) = crate::picture_size(&bytes)?;
            Some((w as f32, h as f32))
        };
        let size = read().filter(|s| s.0 >= 1.0 && s.1 >= 1.0).unwrap_or((800.0, 1200.0));
        self.sizes.lock().unwrap()[page] = Some(size);
        size
    }

    fn picture(&self, page: usize) -> Arc<RgbaImage> {
        if let Some(found) = self.kept.lock().unwrap().iter().find(|k| k.0 == page) {
            return found.1.clone();
        }
        let bytes = read_in(&mut self.zip.lock().unwrap(), &self.pages[page]).unwrap_or_default();
        let picture = if self.pages[page].to_lowercase().ends_with(".svg") { drawn(&bytes) } else { crate::picture(&bytes).map(|i| i.into_rgba8()) };
        let picture = Arc::new(picture.unwrap_or_else(|| {
            let (w, h) = self.size(page);
            RgbaImage::from_pixel(w as u32, h as u32, image::Rgba([255; 4]))
        }));
        let mut kept = self.kept.lock().unwrap();
        kept.push_back((page, picture.clone()));
        if kept.len() > KEPT {
            kept.pop_front();
        }
        picture
    }

    /// A part of a page at so many pixels to one of its own, on white.
    pub fn paint(&self, page: usize, scale: f32, part: Part) -> Vec<u8> {
        let picture = self.picture(page);
        let (width, height) = (u32::from(part.width.max(1)), u32::from(part.height.max(1)));
        let mut out = vec![255; (width * height * 4) as usize];
        // What of the part is on the page, in pixels of both.
        let along = |from: i32, size: u32, whole: u32| {
            let (a, b) = (from.max(0), (from + size as i32).min((whole as f32 * scale).round() as i32));
            (b > a).then_some((a - from, (b - a) as u32, f64::from(a) / f64::from(scale)))
        };
        let (Some((x, w, left)), Some((y, h, top))) = (along(part.x, width, picture.width()), along(part.y, height, picture.height())) else { return out };
        let size = |n: u32, from: f64, whole: u32| (f64::from(n) / f64::from(scale)).min(f64::from(whole) - from).max(0.01);
        let (pw, ph) = picture.dimensions();
        let Ok(source) = ImageRef::new(pw, ph, picture.as_raw(), PixelType::U8x4) else { return out };
        let mut to = Resized::new(w, h, PixelType::U8x4);
        let filter = if scale < 1.0 { FilterType::Hamming } else { FilterType::CatmullRom };
        let options = ResizeOptions::new().resize_alg(ResizeAlg::Convolution(filter)).crop(left, top, size(w, left, pw), size(h, top, ph));
        if Resizer::new().resize(&source, &mut to, &options).is_err() {
            return out;
        }
        for (row, line) in to.buffer().chunks_exact(w as usize * 4).enumerate() {
            let at = ((y as usize + row) * width as usize + x as usize) * 4;
            for (p, c) in out[at..at + line.len()].as_chunks_mut::<4>().0.iter_mut().zip(line.as_chunks::<4>().0) {
                let a = u32::from(c[3]);
                (0..3).for_each(|i| p[i] = ((u32::from(c[i]) * a + 255 * (255 - a) + 127) / 255) as u8);
            }
        }
        out
    }

    /// All of a page is a picture.
    pub fn whole(&self, page: usize) -> Rect {
        let (width, height) = self.size(page);
        Rect { x: 0.0, y: 0.0, width, height }
    }
}

/// An SVG page, on nothing, at its own size.
fn drawn(svg: &[u8]) -> Option<RgbaImage> {
    let text = crate::epub::decode(svg);
    let tag = text.find("<svg").map(|i| &text[i..]).and_then(|t| t.split_once('>')).map_or("", |t| t.0);
    let number = |name: &str| Regex::new(&format!(r#"\s{name}\s*=\s*["']([0-9.]+)(?:px)?["']"#)).ok()?.captures(tag)?[1].parse::<f32>().ok();
    let view: Option<Vec<f32>> = tag.split_once("viewBox=").map(|v| v.1[1..].split(['"', '\'']).next().unwrap_or_default().split([' ', ',']).filter_map(|n| n.parse().ok()).collect());
    let (w, h) = number("width").zip(number("height")).or_else(|| view.filter(|v| v.len() == 4).map(|v| (v[2], v[3])))?;
    let (w, h) = (w.clamp(1.0, 4096.0), h.clamp(1.0, 4096.0));
    let html = format!("<body style=\"margin:0\"><img style=\"display:block;width:{w}px;height:{h}px\" src=\"data:image/svg+xml;base64,{}\"></body>", base64::Engine::encode(&base64::engine::general_purpose::STANDARD, svg));
    let image = crate::section::label(&html, w, h, 1.0);
    RgbaImage::from_raw(image.width, image.height, image.pixels)
}

#[derive(Default)]
struct Found {
    metadata: Metadata,
    rtl: bool,
    cover: Option<usize>,
}

impl Found {
    /// What `other` says is taken; what it doesn't stays.
    fn over(&mut self, other: Found) {
        let (a, b) = (&mut self.metadata, other.metadata);
        for (to, from) in [(&mut a.title, b.title), (&mut a.publisher, b.publisher), (&mut a.published, b.published), (&mut a.description, b.description), (&mut a.series, b.series), (&mut a.series_index, b.series_index)] {
            if !from.is_empty() {
                *to = from;
            }
        }
        for (to, from) in [(&mut a.authors, b.authors), (&mut a.languages, b.languages), (&mut a.subjects, b.subjects)] {
            if !from.is_empty() {
                *to = from;
            }
        }
        if !b.identifiers.is_empty() {
            a.identifiers = b.identifiers;
        }
        (self.rtl, self.cover) = (other.rtl, other.cover);
    }
}

/// ComicInfo.xml.
fn by_file(xml: &str) -> Found {
    let Ok(d) = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}').trim_start()) else { return Found::default() };
    let get = |name: &str| d.descendants().find(|n| n.tag_name().name() == name).and_then(|n| n.text()).map(|t| t.trim().to_owned()).unwrap_or_default();
    let list = |s: String| Some(s).filter(|s| !s.is_empty()).into_iter().collect::<Vec<_>>();
    let positive = |name| get(name).parse::<u32>().ok().filter(|n| *n > 0);
    let mut subjects: Vec<String> = Vec::new();
    for s in [get("Genre"), get("Tags")].iter().flat_map(|v| v.split([',', ';', '|'])).map(str::trim).filter(|s| !s.is_empty()) {
        if !subjects.iter().any(|k| k == s) {
            subjects.push(s.to_owned());
        }
    }
    let published = positive("Year").map(|year| match (positive("Month").filter(|m| *m <= 12), positive("Day").filter(|d| *d <= 31)) {
        (Some(m), Some(d)) => format!("{year:04}-{m:02}-{d:02}"),
        (Some(m), None) => format!("{year:04}-{m:02}"),
        _ => format!("{year:04}"),
    });
    let cover = d.descendants().filter(|n| n.tag_name().name() == "Page").find(|n| n.attribute("Type") == Some("FrontCover")).and_then(|n| n.attribute("Image")?.parse().ok());
    Found {
        metadata: Metadata {
            title: get("Title"), authors: list(get("Writer")), identifiers: list(get("Web")).into_iter().map(|value| Identifier { scheme: None, value }).collect(), languages: list(get("LanguageISO")),
            publisher: get("Publisher"), published: published.unwrap_or_default(), description: get("Summary"), subjects, series: get("Series"), series_index: get("Number"), ..Metadata::default()
        },
        rtl: get("Manga") == "YesAndRightToLeft",
        cover,
    }
}

/// ComicBookInfo, in the zip's comment.
fn by_comment(info: &Value) -> Found {
    let text = |key: &str| match &info[key] {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.as_f64().map(|n| n.to_string()).unwrap_or_default(),
        _ => String::new(),
    };
    let credits: Vec<_> = info["credits"].as_array().into_iter().flatten().filter_map(|c| Some(format!("{} ({})", c["person"].as_str()?, c["role"].as_str().unwrap_or_default()))).collect();
    let list = |s: String| Some(s).filter(|s| !s.is_empty()).into_iter().collect::<Vec<_>>();
    let published = info["publicationYear"].as_u64().zip(info["publicationMonth"].as_u64().filter(|m| (1..=12).contains(m))).map(|(y, m)| format!("{y}-{m:02}")).unwrap_or_default();
    Found {
        metadata: Metadata {
            title: text("title"), authors: list(credits.join(", ")), languages: list([text("language"), text("lang")].into_iter().find(|l| !l.is_empty()).unwrap_or_default()), publisher: text("publisher"), published,
            series: text("series"), series_index: text("issue"), ..Metadata::default()
        },
        ..Found::default()
    }
}

type Number = Option<(usize, String)>;

/// A name says that it is a whole volume, not one chapter of it.
pub fn is_volume(name: &str) -> bool {
    matches!(numbers(name), (_, Some(_), None))
}

/// The name without what surrounds it, the volume in it and the chapter.
fn numbers(name: &str) -> (String, Number, Number) {
    static RULES: LazyLock<[Regex; 6]> = LazyLock::new(|| {
        [
            r"^(?:\s*\[[^\]]*\])+", r"(?:[\s_]*(?:\([^)]*\)|\[[^\]]*\]))+$",
            r"(?i)(?:^|[\s_.-]+)(?:v(?:\.\s*)?|vol(?:ume)?[\s._]*)([0-9]+(?:\.[0-9]+)?[a-z]?)(?:[^a-z0-9]|$)",
            r"(?i)(?:^|[\s_.-]+)(?:c(?:\.\s*)?|ch(?:apter)?[\s._]*|#)([0-9]+(?:\.[0-9]+)?[a-z]?)(?:[^a-z0-9]|$)",
            r"(?i)[\s_-]+((?:0[0-9]{1,3}|[0-9]{3}|(?:1[0-8]|2[1-9]|[03-9][0-9])[0-9]{2})(?:\.[0-9]+)?[a-z]?)$",
            r"第([0-9]+)(巻|話)",
        ].map(|r| Regex::new(r).unwrap())
    });
    let [front, back, volume, chapter, plain, japanese] = &*RULES;
    let stem = name.rsplit_once('.').map_or(name, |n| n.0);
    let stem = front.replace(stem, "").into_owned();
    let stem = back.replace(&stem, "").into_owned();
    let of = |re: &Regex, kind: Option<&str>| re.captures_iter(&stem).find(|c| kind.is_none_or(|k| &c[2] == k)).map(|c| (c.get(0).map_or(0, |m| m.start()), c[1].to_owned()));
    let volume = of(volume, None).or_else(|| of(japanese, Some("巻")));
    let chapter = of(chapter, None).or_else(|| of(japanese, Some("話"))).or_else(|| of(plain, None));
    (stem, volume, chapter)
}

/// The series, volume and number in a comic's file name, as `Berserk v02 c012a (2004)`.
pub fn series_in(name: &str) -> Option<Value> {
    let (stem, volume, chapter) = numbers(name);
    let number = chapter.or(volume.clone())?;
    let end = number.0.min(volume.as_ref().map_or(usize::MAX, |v| v.0));
    let name = stem[..end].trim_end_matches(|c: char| c.is_whitespace() || "_,:.-".contains(c)).trim();
    if name.is_empty() {
        return None;
    }
    let mut series = json!({ "name": name, "position": number.1 });
    if let Some(volume) = volume {
        series["volume"] = volume.1.into();
    }
    Some(series)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn comics_are_in_order_and_named() {
        let mut pages = vec!["Ch 0060 (2)/001.jpg", "Ch 0060/010.jpg", "Ch 0060/2.jpg", "10.png", "9.png"];
        pages.sort_by(|a, b| in_order(a, b));
        assert_eq!(pages, ["9.png", "10.png", "Ch 0060/2.jpg", "Ch 0060/010.jpg", "Ch 0060 (2)/001.jpg"]);
        assert_eq!(series_in("[Group] Berserk v02 c012a (2004).cbz").unwrap(), json!({ "name": "Berserk", "position": "012a", "volume": "02" }));
        assert_eq!(series_in("Saga 012 (2013) (Digital).cbz").unwrap(), json!({ "name": "Saga", "position": "012" }));
        assert_eq!(series_in("Catch-22.cbz"), None);
        assert_eq!(series_in("Blade Runner 2049.cbz"), None);
        let info = by_file("<ComicInfo><Title>T</Title><Series>S</Series><Number>3</Number><Year>2020</Year><Month>4</Month><Manga>YesAndRightToLeft</Manga><Genre>A, B</Genre><Tags>B</Tags></ComicInfo>");
        assert_eq!((info.metadata.published.as_str(), info.metadata.subjects.len(), info.rtl), ("2020-04", 2, true));
    }
}
