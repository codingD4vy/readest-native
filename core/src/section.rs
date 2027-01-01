//! One spine item laid out in columns, each a tile of a page, or in one strip, cut into tiles that
//! are painted one by one: painting them, and mapping between points, text and tiles.

mod anchors;
mod printed;

use crate::{
    Result,
    cfi::{self, Place},
    dom::Dom,
    xpointer::Layout,
    epub::{self, Book},
    footnote::{self, Reference},
    pdf::By,
    style::{self, Geometry, PageStyle},
    tint::Tint,
};
use anyrender::{ImageRenderer, PaintScene, Scene};
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{Attribute, BaseDocument, DocumentConfig, FontContext, LocalName, Namespace, NodeId, Point, QualName, StyleThreading, node::NodeData, ns};
use blitz_html::HtmlDocument;
use peniko::Blob;
use blitz_traits::{
    net::{NetHandler, NetProvider, Request},
    shell::{ColorScheme, Viewport},
};
use rayon::prelude::*;
use std::{collections::HashMap, sync::{Arc, LazyLock, Mutex}};
use unicode_segmentation::UnicodeSegmentation;

/// Pixels of a page, premultiplied RGBA. Clear where nothing is printed, so that highlights go
/// under the text; `opaque` when the book paints the whole page, and they must go over it.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub opaque: bool,
    pub pixels: Vec<u8>,
}

impl Image {
    /// Turned a quarter to the right.
    pub fn upright(self) -> Self {
        let (width, height) = (self.width as usize, self.height as usize);
        let from = self.pixels.as_chunks::<4>().0;
        let pixels = (0..width).flat_map(|x| (0..height).rev().flat_map(move |y| from[y * width + x])).collect();
        Self { width: self.height, height: self.width, opaque: self.opaque, pixels }
    }
}

/// Changes every pixel. Most of a page is its paper, so eight like the last one are done at once.
pub fn each(pixels: &mut [u8], change: impl Fn([u8; 4]) -> [u8; 4]) {
    let (mut was, mut is) = ([[0; 4]; 8], [change([0; 4]); 8]);
    let (eights, rest) = pixels.as_chunks_mut::<4>().0.as_chunks_mut::<8>();
    for eight in eights {
        if *eight == was {
            *eight = is;
            continue;
        }
        for p in eight {
            if *p != was[0] {
                (was, is) = ([*p; 8], [change(*p); 8]);
            }
            *p = is[0];
        }
    }
    rest.iter_mut().for_each(|p| *p = change(*p));
}

/// In CSS px, or a PDF page's points.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        self.x <= x && x <= self.x + self.width && self.y <= y && y <= self.y + self.height
    }

    /// Where that is on the screen, of a page that is `high` as it lies on its side.
    pub fn upright(self, high: f32) -> Self {
        Self { x: high - self.y - self.height, y: self.x, width: self.height, height: self.width }
    }

    /// Made `scale` times as large, then moved.
    pub fn placed(self, scale: f32, x: f32, y: f32) -> Self {
        Self { x: self.x * scale + x, y: self.y * scale + y, width: self.width * scale, height: self.height * scale }
    }
}

pub enum Link {
    /// Inside the book: a path in the zip, and a fragment.
    Book(String, Option<String>),
    Web(String),
}

/// Something shown over the page: what a link leads to, or text a marker has with it.
#[derive(Clone, Debug)]
pub enum Noted {
    Link { section: usize, fragment: Option<String>, reference: Reference },
    Text(String),
}

/// Serves a book's own files, its style sheets by the reader's settings. Anything else a page asks
/// for is refused: a book makes no requests.
struct Files {
    book: Arc<Book>,
    style: PageStyle,
    width: f32,
    /// What a chapter asks for as it is read, unpacked together after it: some have thousands of small pictures.
    asked: Mutex<Option<Vec<Asked>>>,
}

type Asked = (String, Vec<u8>, Box<dyn NetHandler>);

impl Files {
    fn unpack(&self) {
        let asked = self.asked.lock().unwrap().take().unwrap_or_default();
        asked.into_par_iter().for_each(|(url, bytes, handler)| handler.bytes(url, bytes.into()));
    }
}

const ORIGIN: &str = "epub://book/";
/// How far from a link a press still means it, CSS px.
const NEAR: f32 = 10.0;

fn url_path(url: &str) -> Option<String> {
    Some(epub::resolve("", url.strip_prefix(ORIGIN)?.split(['?', '#']).next()?).0)
}

impl NetProvider for Files {
    fn fetch(&self, _doc: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        if url.starts_with("data:") {
            // In the page itself, so nothing is asked for.
            let data = data_url::DataUrl::process(&url).ok().and_then(|d| Some(d.decode_to_vec().ok()?.0));
            return match data {
                Some(data) if self.style.vertical => handler.bytes(url, laid_down(data).into()),
                Some(data) => handler.bytes(url, data.into()),
                None => handler.error(url, "damaged".into()),
            };
        }
        match url_path(&url).ok_or_else(|| "blocked".to_owned()).and_then(|p| self.book.read(&p)) {
            Ok(css) if url.split(['?', '#']).next().is_some_and(|u| u.to_lowercase().ends_with(".css")) => {
                handler.bytes(url, style::adapt(&epub::decode(&css), &self.style, self.width).into_bytes().into());
            }
            Ok(svg) if url.split(['?', '#']).next().is_some_and(|u| u.to_lowercase().ends_with(".svg")) => {
                let source = epub::decode(&svg);
                let bytes = match Tint::of_svg(&source, &self.style) {
                    Some(tint) => tint.svg(&source, &self.style).into_bytes(),
                    None => svg,
                };
                let bytes = if self.style.vertical { laid_down(bytes) } else { bytes };
                handler.bytes(url, bytes.into());
            }
            Ok(bytes) => {
                let bytes = if self.style.vertical { laid_down(bytes) } else { bytes };
                if let Some(asked) = &mut *self.asked.lock().unwrap() {
                    asked.push((url, bytes, handler));
                } else {
                    handler.bytes(url, bytes.into());
                }
            }
            Err(e) => handler.error(url, e),
        }
    }
}

/// A picture turned a quarter to the left, as it is on a page that lies on its side. Anything else stays as it is.
fn laid_down(file: Vec<u8>) -> Vec<u8> {
    if file.trim_ascii_start().starts_with(b"<") {
        static SIZE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"(?i)\s(viewBox|width|height)\s*=\s*["']([^"']*)["']"#).expect("a pattern"));
        let source = epub::decode(&file);
        let Some(svg) = source.find("<svg").map(|at| &source[at..]) else { return file };
        let head = &svg[..svg.find('>').unwrap_or(svg.len())];
        let says = |name: &str| SIZE.captures_iter(head).find(|c| c[1].eq_ignore_ascii_case(name)).map(|c| c[2].to_owned());
        let number = |name: &str| says(name).and_then(|v| v.trim().trim_end_matches("px").parse::<f32>().ok());
        let of = says("viewBox").and_then(|v| size_of(&v));
        let (Some(width), Some(height)) = (number("width").or(of.map(|b| b[2])), number("height").or(of.map(|b| b[3]))) else { return file };
        return format!("<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"{height}\" height=\"{width}\" viewBox=\"0 0 {height} {width}\"><g transform=\"translate(0 {width}) rotate(-90)\">{svg}</g></svg>").into_bytes();
    }
    if image::guess_format(&file).is_err() {
        return file;
    }
    let Ok(picture) = image::load_from_memory(&file) else { return file };
    let mut out = std::io::Cursor::new(Vec::new());
    // It is read again right away.
    let png = image::codecs::png::PngEncoder::new_with_quality(&mut out, image::codecs::png::CompressionType::Fast, image::codecs::png::FilterType::Sub);
    if picture.rotate270().write_with_encoder(png).is_ok() { out.into_inner() } else { file }
}

/// The four numbers of a `viewBox`.
fn size_of(view: &str) -> Option<[f32; 4]> {
    let all: Vec<f32> = view.split([' ', ',']).filter(|p| !p.is_empty()).map_while(|p| p.parse().ok()).collect();
    all.try_into().ok()
}

/// The same for what a chapter has itself: its drawings are turned, and what it says about widths is about heights.
fn lay_down(doc: &mut HtmlDocument) {
    use blitz_dom::{LocalName, Namespace, QualName};
    let dom = Dom(doc);
    let all = dom.inside(doc.root_element().id);
    let of_drawings = |n: NodeId| dom.up(n).skip(1).any(|n| dom.tag(n) == "svg");
    let sized: Vec<(NodeId, Option<String>, Option<String>)> = all.iter().map(|&n| (n, dom.attr(n, "width").map(str::to_owned), dom.attr(n, "height").map(str::to_owned)))
        .filter(|(n, width, height)| (width.is_some() || height.is_some()) && !of_drawings(*n)).collect();
    let drawings: Vec<(NodeId, [f32; 4])> = all.iter().filter(|&&n| dom.tag(n) == "svg" && !of_drawings(n)).filter_map(|&n| {
        let number = |name: &str| dom.attr(n, name)?.trim().trim_end_matches("px").parse::<f32>().ok();
        let view = dom.0.get_node(n)?.attrs()?.iter().find(|a| (*a.name.local).eq_ignore_ascii_case("viewbox")).and_then(|a| size_of(&a.value));
        Some((n, view.or_else(|| Some([0.0, 0.0, number("width")?, number("height")?]))?))
    }).collect();
    let name = |name: &str| QualName::new(None, Namespace::default(), LocalName::from(name));
    for (n, width, height) in sized {
        for (to, value) in [("width", height), ("height", width)] {
            match value {
                Some(value) => doc.mutate().set_attribute(n, name(to), &value),
                None => doc.mutate().clear_attribute(n, name(to)),
            }
        }
    }
    for (n, [x, y, width, height]) in drawings {
        let mut edit = doc.mutate();
        let turned = edit.create_element(name("g"), Vec::new());
        edit.set_attribute(turned, name("transform"), &format!("translate(0 {width}) rotate(-90) translate({} {})", -x, -y));
        edit.reparent_children(n, turned);
        edit.append_children(n, &[turned]);
        edit.clear_attribute(n, name("viewbox"));
        edit.set_attribute(n, name("viewBox"), &format!("0 0 {height} {width}"));
    }
}

/// Puts the pictures that SVGs in a chapter are around into them: many books have their cover so.
fn embed_pictures(doc: &mut HtmlDocument, book: &Book) {
    use base64::Engine;
    for n in doc.query_selector_all("image").unwrap_or_default().to_vec() {
        let Some((name, href)) = doc.get_node(n).and_then(|n| n.attrs()?.iter().find(|a| &*a.name.local == "href").map(|a| (a.name.clone(), a.value.to_string()))) else { continue };
        if href.starts_with("data:") {
            continue;
        }
        let file = doc.base_url().join(&href).ok().and_then(|u| url_path(u.as_str())).and_then(|p| book.read(&p).ok());
        let Some(file) = file else { continue };
        let kind = if file.trim_ascii_start().starts_with(b"<") { "svg+xml" } else { image::guess_format(&file).map_or("png", |f| f.to_mime_type().trim_start_matches("image/")) };
        let data = format!("data:image/{kind};base64,{}", base64::engine::general_purpose::STANDARD.encode(&file));
        doc.mutate().set_attribute(n, name, &data);
        crate::dom::set(doc, n, "data-file", &href);
    }
}

/// Gives a chapter's pictures the colors they have on this paper.
fn tint_pictures(doc: &mut HtmlDocument, style: &PageStyle) {
    let images = doc.query_selector_all("img").unwrap_or_default().to_vec();
    // One used often is worked on once.
    let mut done: Vec<(u64, Tint, Blob<u8>)> = Vec::new();
    for img in images {
        let picture = |doc: &HtmlDocument| doc.get_node(img)?.element_data()?.raster_image_data().cloned();
        let Some(picture) = picture(doc) else { continue };
        let Some(tint) = Tint::of(Dom(doc), img, style, picture.data.as_ref(), (picture.width, picture.height)) else { continue };
        let data = match done.iter().find(|d| d.0 == picture.data.id() && d.1 == tint) {
            Some(d) => d.2.clone(),
            None => {
                let data = Blob::new(Arc::new(tint.picture(picture.data.as_ref())));
                done.push((picture.data.id(), tint, data.clone()));
                data
            }
        };
        if let Some(p) = doc.get_node_mut(img).and_then(|n| n.element_data_mut()).and_then(|e| e.raster_image_data_mut()) {
            p.data = data;
        }
    }
}

/// Averages squares of so many pixels, of BGRA that is premultiplied.
fn shrunk(pixels: &[u8], width: usize, height: usize, by: usize) -> Vec<u8> {
    let (w, h) = (width / by, height / by);
    let half = (by * by / 2) as u32;
    let mut out = Vec::with_capacity(w * h * 4);
    let mut row = vec![0u32; w * 4];
    for y in 0..h {
        row.fill(0);
        for line in 0..by {
            let from = (y * by + line) * width * 4;
            for (sum, square) in row.as_chunks_mut::<4>().0.iter_mut().zip(pixels[from..from + w * by * 4].chunks_exact(by * 4)) {
                for p in square.as_chunks::<4>().0 {
                    (0..4).for_each(|c| sum[c] += u32::from(p[c]));
                }
            }
        }
        out.extend(row.iter().map(|&s| ((s + half) / (by * by) as u32) as u8));
    }
    out
}

/// Pictures that show at half their size or less are made that small well, once: as they are painted, only a few of their
/// pixels would be looked at. What is laid out stays as it is, and a chapter's pictures take less memory.
fn shrink_pictures(doc: &mut HtmlDocument, scale: f32, reflow: bool) {
    for img in doc.query_selector_all("img").unwrap_or_default().to_vec() {
        let Some(node) = doc.get_node(img) else { continue };
        let (size, Some(picture)) = (node.final_layout().size, node.element_data().and_then(|e| e.raster_image_data())) else { continue };
        let by = (picture.width as f32 / (size.width * scale).max(1.0)).min(picture.height as f32 / (size.height * scale).max(1.0)) as usize;
        let (w, h) = (picture.width as usize, picture.height as usize);
        if (!reflow && by < 2) || size.width < 1.0 || size.height < 1.0 || picture.data.as_ref().len() < w * h * 4 || doc.resolved_style_value(img, "object-fit") == "none" {
            continue;
        }
        let (pixels, width, height) = if reflow {
            // Use the same whole device pixels as Blitz's image box. Do this once per layout,
            // not once per tile, and keep the selectable text layer in its original coordinates.
            let (width, height) = ((size.width * scale) as u32, (size.height * scale) as u32);
            if (width, height) == (picture.width, picture.height) { continue }
            let Some(pixels) = printed::resize(picture.data.as_ref(), (picture.width, picture.height), (width, height)) else { continue };
            (pixels, width, height)
        } else {
            (shrunk(picture.data.as_ref(), w, h, by), (w / by) as u32, (h / by) as u32)
        };
        if let Some(p) = doc.get_node_mut(img).and_then(|n| n.element_data_mut()).and_then(|e| e.raster_image_data_mut()) {
            (p.data, p.width, p.height) = (Blob::new(Arc::new(pixels)), width, height);
        }
    }
}

#[test]
fn vims_keys_go_by_words_and_sentences() {
    let text = "One two, three. Four";
    assert_eq!([0, 3, 4].map(|at| motion(text, at, 'w')), [Some(4), Some(4), Some(9)]);
    assert_eq!((motion(text, 1, 'e'), motion(text, 3, 'e'), motion(text, 6, 'b'), motion(text, 4, 'b')), (Some(3), Some(7), Some(4), Some(0)));
    assert_eq!((motion(text, 1, ')'), motion(text, 18, '('), motion(text, 16, '(')), (Some(16), Some(16), Some(0)));
}

#[test]
fn a_picture_is_made_small_by_averages() {
    // Lines one pixel wide are half as strong at half the size, not gone.
    let lines: Vec<u8> = (0..4 * 4).flat_map(|i| if i % 2 == 0 { [0, 0, 0, 255] } else { [255; 4] }).collect();
    assert_eq!(shrunk(&lines, 4, 4, 2), [128, 128, 128, 255].repeat(4));
}

pub struct Section {
    pub index: usize,
    doc: HtmlDocument,
    /// Of a tile, in CSS px, and device pixels per CSS px.
    width: f32,
    height: f32,
    scale: f32,
    vertical: bool,
    /// Set for a chapter whose lines go across in a book whose lines go down: it is laid out as it stands, and only its places
    /// are given as on the page that lies.
    stands: Option<Stands>,
    /// The boxes of tables that are wider than their column, and scroll in place.
    wide: Vec<NodeId>,
    /// How long the strip is, when it is one.
    strip: Option<f32>,
    /// Where the fragments asked for are.
    fragments: HashMap<String, Option<(f32, f32)>>,
    /// Its links, and where their lines are.
    links: Option<Vec<(NodeId, Vec<Rect>)>>,
    base_cfi: String,
    printed: Vec<printed::Layer>,
    pdf_spans: std::sync::OnceLock<Vec<anchors::Span>>,
    /// Its paragraphs that can be translated, once they were asked for.
    sources: Option<Vec<Source>>,
}

/// How large a tile of the page that lies is, and how far from the left of the screen's page the chapter's own begins.
#[derive(Clone, Copy)]
struct Stands {
    width: f32,
    height: f32,
    left: f32,
}

/// A paragraph that can be translated: what it says, the tiles it is on, and whether its translation is there.
pub struct Source {
    pub text: String,
    pub tiles: std::ops::RangeInclusive<usize>,
    pub done: bool,
}

/// The element that a link's fragment is about. Books of other kinds have some that are named by another attribute than an id:
/// `[aid=1]`.
pub fn target(doc: &BaseDocument, fragment: &str) -> Option<NodeId> {
    let Some((name, value)) = fragment.strip_prefix('[').and_then(|f| f.strip_suffix(']')).and_then(|f| f.split_once('=')) else { return doc.get_fragment_target(fragment) };
    let dom = Dom(doc);
    dom.inside(doc.root_element().id).into_iter().find(|&n| dom.attr(n, name) == Some(value))
}

/// The document alone, for looking through its text: nothing is loaded or laid out.
/// A page that is no book's.
pub(crate) fn parse_text(html: &str) -> HtmlDocument {
    HtmlDocument::from_html(html, unseen())
}

pub fn parse(book: &Book, index: usize) -> Result<HtmlDocument> {
    let item = book.spine.get(index).ok_or("No such chapter")?;
    let source = epub::decode(&book.read(&item.path)?);
    Ok(if item.xhtml { HtmlDocument::from_xml(&source, unseen()) } else { HtmlDocument::from_html(&source, unseen()) })
}

/// For a document that is only read, not laid out. By default each one looks through all of the system's fonts first.
pub fn unseen() -> DocumentConfig {
    use parley::fontique::{Collection, CollectionOptions, SourceCache};
    static NONE: LazyLock<Mutex<FontContext>> = LazyLock::new(|| {
        Mutex::new(FontContext { source_cache: SourceCache::new_shared(), collection: Collection::new(CollectionOptions { shared: false, system_fonts: false }) })
    });
    DocumentConfig { font_ctx: Some(NONE.lock().unwrap().clone()), ..DocumentConfig::default() }
}

/// A piece of an interface, clear where nothing is. Sizes are in CSS px.
pub fn label(html: &str, width: f32, height: f32, scale: f32) -> Image {
    drawn_with(html, width, height, scale, crate::fonts::of(&crate::library::Settings::default()))
}

/// The same with these fonts.
pub fn drawn_with(html: &str, width: f32, height: f32, scale: f32, fonts: FontContext) -> Image {
    piece(html, width, height, scale, fonts, false)
}

/// One whose lines go down: `long` px from its top to its bottom, and so `wide`.
pub fn label_down(html: &str, long: f32, wide: f32, scale: f32) -> Image {
    piece(html, long, wide, scale, crate::fonts::of(&crate::library::Settings::default()), true)
}

fn piece(html: &str, width: f32, height: f32, scale: f32, fonts: FontContext, vertical: bool) -> Image {
    let size = |v: f32| (v * scale).round() as u32;
    let (width, height) = (size(width), size(height));
    let config = DocumentConfig {
        viewport: Some(Viewport::new(width, height, scale, ColorScheme::Light)),
        font_ctx: Some(fonts),
        style_threading: StyleThreading::Sequential,
        ..DocumentConfig::default()
    };
    let mut doc = HtmlDocument::from_html(html, config);
    doc.vertical = vertical;
    doc.resolve(0.0);
    let mut drawn = Drawn { scene: Scene::new(), width, height, vertical, room: None };
    blitz_paint::paint_scene(&mut drawn.scene, &mut doc, f64::from(scale), width, height, 0, 0);
    Image { opaque: false, ..drawn.paint() }
}

/// A tile, still to be painted.
pub struct Drawn {
    scene: Scene,
    width: u32,
    height: u32,
    /// It lies on its side, and is to stand up.
    vertical: bool,
    /// How far from the left it is in a picture that is so wide.
    room: Option<(u32, u32)>,
}

impl Drawn {
    pub fn paint(self) -> Image {
        let mut pixels = Vec::new();
        let ((mut width, height), way) = match self.vertical {
            true => ((self.height, self.width), kurbo::Affine::new([0.0, 1.0, -1.0, 0.0, self.height.into(), 0.0])),
            false => ((self.width, self.height), kurbo::Affine::IDENTITY),
        };
        VelloCpuImageRenderer::new(width, height).render_to_vec(|scene| scene.append_scene(self.scene, way), &mut pixels);
        if let Some((left, wide)) = self.room.filter(|r| r.1 > width) {
            let (from, room) = (left.min(wide - width) as usize * 4, wide as usize * 4);
            let mut all = vec![0; room * height as usize];
            for (to, row) in all.chunks_exact_mut(room).zip(pixels.chunks_exact(width as usize * 4)) {
                to[from..from + row.len()].copy_from_slice(row);
            }
            (width, pixels) = (wide, all);
        }
        Image { width, height, opaque: pixels.get(3) == Some(&255) && pixels.last() == Some(&255), pixels }
    }
}

/// Stylesheets ask for more of them (@import), fonts and images as they load.
fn settle(doc: &mut HtmlDocument) {
    for _ in 0..8 {
        doc.resolve(0.0);
        if !doc.has_pending_critical_resources() && !doc.has_changes() {
            break;
        }
    }
}

/// Whether a chapter's lines go down. As foliate-js looks: at the body, or else the first thing in it.
fn goes_down(doc: &HtmlDocument) -> bool {
    let Some(body) = doc.query_selector("body").ok().flatten() else { return false };
    [Some(body), Dom(doc).children(body).next()].into_iter().flatten().any(|n| doc.resolved_style_value(n, "cursor") == "vertical-text")
}

/// A table that scrolls in place: where the box it is in is on a tile, how far it went there, and how far it can.
#[derive(Clone, Debug, PartialEq)]
pub struct Wide {
    pub section: usize,
    pub which: usize,
    pub rect: Rect,
    pub at: (f32, f32),
    pub beyond: (f32, f32),
}

/// Puts each table that is wider than its column in a box of its own, which scrolls (Readest's scrollable.ts).
fn box_tables(doc: &mut HtmlDocument) -> Vec<NodeId> {
    // What a browser lays out a little too wide isn't meant to scroll.
    const TOLERANCE: f32 = 4.0;
    let dom = Dom(&*doc);
    // Its own box is no wider than the column here: its cells tell how wide it is, and lie in it as they do in no row.
    let mut ends: HashMap<NodeId, (f32, f32)> = HashMap::new();
    for &cell in doc.query_selector_all("td, th").unwrap_or_default().iter() {
        let (Some(table), Some(node)) = (dom.up(cell).find(|&n| dom.tag(n) == "table"), doc.get_node(cell)) else { continue };
        let (l, e) = (node.final_layout(), ends.entry(table).or_insert((f32::MAX, 0.0)));
        *e = (e.0.min(l.location.x), e.1.max(l.location.x + l.size.width));
    }
    let wide: Vec<(NodeId, f32)> = doc.query_selector_all("table").unwrap_or_default().iter().filter_map(|&n| {
        let room = dom.up(n).skip(1).filter_map(|p| Some(doc.get_node(p)?.final_layout().content_box_width())).find(|w| *w > 0.0)?;
        let &(left, right) = ends.get(&n)?;
        (left + right > room + TOLERANCE).then_some((n, left + right))
    }).collect();
    for &(n, needs) in &wide {
        let own = Dom(doc).attr(n, "style").unwrap_or_default().trim_end_matches(';').to_owned();
        crate::dom::set(doc, n, "style", &format!("{own}; min-width: {needs}px !important; max-width: none !important"));
    }
    let (html, plain) = (|n: &str| QualName::new(None, ns!(html), LocalName::from(n)), |n: &str| QualName::new(None, Namespace::default(), LocalName::from(n)));
    let mut change = doc.mutate();
    wide.into_iter().map(|(n, _)| {
        // No CFI counts it.
        let attributes = [("class", "scroll-wrapper"), (crate::marked::SKIP, "")].map(|(k, v)| Attribute { name: plain(k), value: v.into() }).to_vec();
        let wraps = change.create_element(html("div"), attributes);
        change.insert_nodes_before(n, &[wraps]);
        change.append_children(wraps, &[n]);
        wraps
    }).collect()
}

impl Section {
    pub fn load(book: &Arc<Book>, index: usize, style: &PageStyle, fonts: &FontContext) -> Result<Self> {
        let item = book.spine.get(index).ok_or("No such chapter")?;
        let g = Geometry::new(style);
        let source = epub::decode(&book.read(&item.path)?);
        // The reader can want all of it to go down.
        let may_stand = style.vertical && !g.scrolled && style.settings.writing_mode == "auto";
        if !may_stand || style::says_vertical(&source, &item.path, &|path| Some(epub::decode(&book.read(path).ok()?))) {
            let mut doc = Self::read(book, index, &source, style, fonts, &g);
            settle(&mut doc);
            if !may_stand || goes_down(&doc) {
                return Ok(Self::laid_out(doc, book, index, style, &g));
            }
        }
        // One column over all of a tile: the screen's page, or one of the two that are on it.
        let mut style = PageStyle { vertical: false, beside: false, width: g.high, height: g.tile, ..style.clone() };
        style.settings.max_column_count = 1;
        let own = Geometry::new(&style);
        let mut section = Self::laid_out(Self::read(book, index, &source, &style, fonts, &own), book, index, &style, &own);
        section.stands = Some(Stands { width: g.tile, height: g.high, left: own.left });
        Ok(section)
    }

    /// The note a link leads to, in a strip of its own. None when it leads to something else.
    pub fn note(book: &Arc<Book>, to: &Noted, style: &PageStyle, fonts: &FontContext, width: f32) -> Result<Option<Self>> {
        let g = Geometry::note(width, style.height);
        let (index, fragment, reference) = match to {
            Noted::Link { section, fragment, reference } => (*section, fragment, reference),
            Noted::Text(text) => {
                let doc = Self::read(book, 0, &footnote::page_of(text), style, fonts, &g);
                return Ok(Some(Self::laid_out(doc, book, 0, style, &g)));
            }
        };
        let source = epub::decode(&book.read(&book.spine.get(index).ok_or("No such chapter")?.path)?);
        let mut doc = Self::read(book, index, &source, style, fonts, &g);
        let Some(part) = footnote::find(&doc, fragment.as_deref(), reference) else { return Ok(None) };
        footnote::leave(&mut doc, &part);
        let mut section = Self::laid_out(doc, book, index, style, &g);
        // Nothing but the room around it: the book hides it.
        if section.strip().0 <= 2.0 * style.settings.default_font_size + 1.0 {
            footnote::unhide(&mut section.doc, &part);
            section = Self::laid_out(section.doc, book, index, style, &g);
        }
        Ok(Some(section))
    }

    /// Whether the lines of most of a book go down, by some of its chapters.
    pub fn vertical(book: &Arc<Book>, style: &PageStyle, fonts: &FontContext) -> bool {
        let count = book.spine.len();
        let says = |i: usize| {
            let item = book.spine.get(i)?;
            let source = epub::decode(&book.read(&item.path).ok()?);
            if !style::says_vertical(&source, &item.path, &|path| Some(epub::decode(&book.read(path).ok()?))) {
                return None;
            }
            let mut doc = Self::read(book, i, &source, style, fonts, &Geometry::new(style));
            settle(&mut doc);
            goes_down(&doc).then_some(())
        };
        // Each distinct sample gets one vote. Only a split needs a third chapter.
        let first = says(count / 4).is_some();
        if count < 2 {
            return first;
        }
        let second = says(count / 2).is_some();
        if first == second {
            return first;
        }
        count > 2 && says(count * 3 / 4).is_some()
    }

    fn read(book: &Arc<Book>, index: usize, source: &str, style: &PageStyle, fonts: &FontContext, g: &Geometry) -> HtmlDocument {
        let item = &book.spine[index];
        let source = style::dress(source, &style::sheet(style, g), style, g.text_width);
        let size = |v: f32| (v * style.scale).round() as u32;
        let files = Arc::new(Files { book: book.clone(), style: style.clone(), width: g.text_width, asked: Mutex::new(Some(Vec::new())) });
        let config = DocumentConfig {
            viewport: Some(Viewport::new(
                size(g.tile),
                size(g.high),
                style.scale,
                if style.dark { ColorScheme::Dark } else { ColorScheme::Light },
            )),
            base_url: Some(format!("{ORIGIN}{}", item.path)),
            net_provider: Some(files.clone()),
            font_ctx: Some(fonts.clone()),
            style_threading: StyleThreading::Sequential,
            hyphenate: hyphenate(&source, book),
            ..DocumentConfig::default()
        };
        let mut doc = if item.xhtml {
            HtmlDocument::from_xml(&source, config)
        } else {
            HtmlDocument::from_html(&source, config)
        };
        files.unpack();
        doc.add_user_agent_stylesheet(blitz_dom::UserAgentStylesheet::parse(&style::frame(g)));
        embed_pictures(&mut doc, book);
        if style.vertical {
            doc.vertical = true;
            lay_down(&mut doc);
        }
        crate::chinese::apply(&mut doc, &style.settings);
        if style.vertical && style.settings.replace_quotation_marks {
            crate::chinese::stand_quotes(&mut doc, book.language());
        }
        crate::proofread::apply(&mut doc, &style.settings.proofread_rules, |cfi| book.section_of(cfi) == Some(index));
        crate::bilingual::insert(&mut doc, &style.settings);
        crate::marked::mark(&mut doc, style);
        crate::lens::hint(&mut doc, &style.settings, book.language());
        crate::maths::mark(&mut doc);
        crate::prepare::prepare(&mut doc, style, g.text_width, g.text_height);
        doc
    }

    fn laid_out(mut doc: HtmlDocument, book: &Book, index: usize, style: &PageStyle, g: &Geometry) -> Self {
        settle(&mut doc);
        let wide = if style.vertical { Vec::new() } else { box_tables(&mut doc) };
        if !wide.is_empty() {
            settle(&mut doc);
        }
        tint_pictures(&mut doc, style);
        shrink_pictures(&mut doc, style.scale, book.pdf_reflow);
        // Tiles and strips end on whole device pixels, or the letters of the next would be drawn differently.
        let strip = g.scrolled.then(|| (doc.root_element().final_layout().size.height.max(1.0) * style.scale).ceil() / style.scale);
        let height = strip.map_or(g.high, |length| length.min((g.high * style.scale).round() / style.scale));
        let base_cfi = book.spine[index].cfi.clone();
        let printed = if book.pdf_reflow { printed::layers(&doc) } else { Vec::new() };
        Self { index, doc, width: g.tile, height, scale: style.scale, vertical: style.vertical, stands: None, wide, strip, fragments: HashMap::new(), links: None, base_cfi, pdf_spans: Default::default(), printed, sources: None }
    }

    /// How many tiles the chapter takes.
    pub fn tiles(&self) -> usize {
        match self.strip {
            Some(length) => (length / self.height).ceil() as usize,
            None => self.doc.tree().columns().map_or(1, |c| c.slices.len()),
        }.max(1)
    }

    /// Whether its text goes from right to left, as its elements say.
    pub fn is_rtl(&self) -> bool {
        if self.leftward().is_some() {
            return true;
        }
        let dom = Dom(&self.doc);
        let html = self.doc.root_element().id;
        let body = dom.children(html).into_iter().find(|&n| dom.tag(n) == "body");
        body.and_then(|b| dom.attr(b, "dir")).or_else(|| dom.attr(html, "dir")).is_some_and(|d| d.eq_ignore_ascii_case("rtl"))
    }

    /// Whether what is written beside its text by hand is in words with gaps between them.
    pub fn wraps_by_words(&self) -> bool {
        let dom = Dom(&self.doc);
        let language = dom.attr(self.doc.root_element().id, "lang").unwrap_or_default().to_lowercase();
        !self.is_rtl() && !["zh", "ja", "ko", "jpn", "kor"].iter().any(|l| language.split(['-', '_']).next() == Some(l) || language.starts_with("zho"))
    }

    /// Whether a tile starts where the book asks for a new page.
    pub fn begins(&self, tile: usize) -> bool {
        self.doc.tree().columns().is_some_and(|c| c.forced.get(tile) == Some(&true))
    }

    /// How high a tile is: the last of a strip, not all of its picture.
    pub fn tile_height(&self, tile: usize) -> f32 {
        self.strip.map_or(self.stands.map_or(self.height, |s| s.height), |length| (length - self.height * tile as f32).clamp(1.0 / self.scale, self.height))
    }

    /// How long the strip is, and each of its tiles but the last.
    pub fn strip(&self) -> (f32, f32) {
        (self.strip.unwrap_or(self.height), self.height)
    }

    /// Where the first column of a chapter from right to left is, whose box is at the right of the window.
    fn leftward(&self) -> Option<f32> {
        self.doc.tree().columns().filter(|c| c.rtl).map(|c| c.origin.0)
    }

    fn scroll_to(&mut self, tile: usize) {
        let (x, y) = self.inside(tile, 0.0, 0.0);
        self.doc.set_viewport_scroll(Point { x: x.into(), y: y.into() });
    }

    /// A point of a tile as it is on the chapter's own.
    fn own(&self, x: f32, y: f32) -> (f32, f32) {
        self.stands.map_or((x, y), |s| (s.height - y - s.left, x))
    }

    /// A box on the chapter's own tile as it is on the page's.
    fn given(&self, r: Rect) -> Rect {
        let Some(s) = self.stands else { return r };
        Rect { x: r.y, y: s.height - s.left - r.x - r.width, width: r.height, height: r.width }
    }

    /// The same of one that may be on any tile, when scrolled to the first.
    fn given_of_all(&self, r: Rect) -> Rect {
        let Some(s) = self.stands else { return r };
        let from = self.leftward().unwrap_or(0.0);
        let tile = ((r.x + 0.5) / self.width).floor() * if from != 0.0 { -1.0 } else { 1.0 };
        let on_it = self.given(Rect { x: r.x.rem_euclid(self.width), ..r });
        Rect { x: on_it.x + s.width * tile, ..on_it }
    }

    /// Where a tile's point is in the chapter, as its fragments and boxes are given.
    pub fn in_chapter(&self, tile: usize, x: f32, y: f32) -> (f32, f32) {
        self.stands.map_or_else(|| self.inside(tile, x, y), |s| (x + s.width * tile as f32, y))
    }

    /// Hit tests take the chapter's coordinates; boxes come back in the tile scrolled to.
    fn inside(&self, tile: usize, x: f32, y: f32) -> (f32, f32) {
        match self.strip {
            // The box of a chapter from right to left is at the right of the window.
            Some(_) => (x + self.doc.root_element().final_layout().location.x, y + self.height * tile as f32),
            // Those of a chapter that goes from right to left are on its left.
            None if self.leftward().is_some() => (x + self.leftward().unwrap_or(0.0) - self.width * tile as f32, y),
            None => (x + self.width * tile as f32, y),
        }
    }

    /// What there is to paint on a tile. This is soon done; painting it takes most of the time, and can be on another thread.
    pub fn drawn(&mut self, tile: usize) -> Drawn {
        self.scroll_to(tile);
        let size = |v: f32| (v * self.scale).round() as u32;
        // The last of a strip is shorter. Stood up it begins at the right, where nothing may be left over.
        let high = if self.vertical && self.strip.is_some() { self.tile_height(tile) } else { self.height };
        let room = self.stands.map(|s| (size(s.left), size(s.height)));
        let mut drawn = Drawn { scene: Scene::new(), width: size(self.width), height: size(high), vertical: self.vertical, room };
        blitz_paint::paint_scene(&mut drawn.scene, &mut self.doc, f64::from(self.scale), drawn.width, drawn.height, 0, 0);
        drawn
    }

    pub fn paint(&mut self, tile: usize) -> Image {
        self.drawn(tile).paint()
    }

    /// The text nearest a point on `tile`.
    pub fn place_at(&self, tile: usize, x: f32, y: f32) -> Option<Place> {
        let (x, y) = self.own(x, y);
        self.place_on(tile, x, y)
    }

    fn place_on(&self, tile: usize, x: f32, y: f32) -> Option<Place> {
        if let Some((_, _, caret)) = self.ink_hit(tile, x, y) { return Some(caret) }
        let (x, y) = self.inside(tile, x, y);
        let (node, offset) = self.doc.caret_position_from_point(x, y)?;
        Some(Place { node, offset })
    }

    /// The word at a point that is on it.
    pub fn word_at(&mut self, tile: usize, x: f32, y: f32) -> Option<(Place, Place)> {
        self.scroll_to(tile);
        let (x, y) = self.own(x, y);
        if let Some((a, b, _)) = self.ink_hit(tile, x, y) {
            // A printed box can include punctuation. Narrow only the word selection,
            // keeping the full text for dragging across boxes and for speech.
            let mut words = self.text(a.node)?.get(a.offset..b.offset)?.unicode_word_indices();
            let (start, first) = words.next()?;
            let (end, last) = words.next_back().unwrap_or((start, first));
            return Some((Place { offset: a.offset + start, ..a }, Place { offset: a.offset + end + last.len(), ..b }));
        }
        let (across, down) = self.inside(tile, x, y);
        let (node, offset) = self.doc.caret_position_on_text(across, down)?;
        // The caret is at the nearer edge of a letter: at a word's end it could be in the next one.
        self.text(node)?.split_word_bound_indices().find_map(|(from, word)| {
            let to = from + word.len();
            let on_it = || {
                self.doc.text_rects(node, from, to).iter().any(|r| {
                    let (x, y) = (f64::from(x), f64::from(y));
                    r.x <= x && x <= r.x + r.width && r.y <= y && y <= r.y + r.height
                })
            };
            (from <= offset && offset <= to && word.chars().any(char::is_alphanumeric) && on_it())
                .then_some((Place { node, offset: from }, Place { node, offset: to }))
        })
    }

    /// Where a range is on `tile`, a box for each line.
    pub fn rects(&mut self, tile: usize, start: Place, end: Place) -> Vec<Rect> {
        self.scroll_to(tile);
        let (width, height) = (self.width, self.height);
        self.text_between(start, end)
            .into_iter()
            .flat_map(|(node, a, b)| {
                let boxes = self.ink_rects(node, a..b).unwrap_or_else(|| self.doc.text_rects(node, a, b).into_iter()
                    .map(|r| Rect { x: r.x as f32, y: r.y as f32, width: r.width as f32, height: r.height as f32 }).collect());
                boxes.into_iter().map(move |r| (node, r))
            })
            .filter_map(|(node, r)| self.within(node, r))
            .filter(|r| r.width > 0.0 && r.x + r.width > 0.0 && r.x < width && r.y + r.height > 0.0 && r.y < height)
            .map(|r| self.given(r))
            .collect()
    }

    /// What of a box shows, where what it is in scrolls.
    fn within(&self, node: NodeId, r: Rect) -> Option<Rect> {
        if self.wide.is_empty() {
            return Some(r);
        }
        let Some(wraps) = self.dom().up(node).chain(self.doc.get_node(node)?.parent.into_iter().flat_map(|p| self.dom().up(p))).find(|n| self.wide.contains(n)) else { return Some(r) };
        let b = self.doc.get_client_bounding_rect(wraps)?;
        let (x, y) = (r.x.max(b.x as f32), r.y.max(b.y as f32));
        let (right, low) = ((r.x + r.width).min((b.x + b.width) as f32), (r.y + r.height).min((b.y + b.height) as f32));
        (right > x && low > y).then_some(Rect { x, y, width: right - x, height: low - y })
    }

    /// The tables on a tile that scroll in place.
    pub fn wide(&mut self, tile: usize) -> Vec<Wide> {
        if self.wide.is_empty() {
            return Vec::new();
        }
        self.scroll_to(tile);
        self.wide.iter().enumerate().filter_map(|(which, &n)| {
            let (r, node) = (self.doc.get_client_bounding_rect(n)?, self.doc.get_node(n)?);
            let rect = Rect { x: r.x as f32, y: r.y as f32, width: r.width as f32, height: r.height as f32 };
            let (at, beyond) = (node.scroll_offset(), (node.scroll_width() - node.client_width(), node.scroll_height() - node.client_height()));
            let seen = rect.x + rect.width > 0.0 && rect.x < self.width && rect.y + rect.height > 0.0 && rect.y < self.height;
            seen.then_some(Wide { section: self.index, which, rect, at: (at.x as f32, at.y as f32), beyond })
        }).collect()
    }

    /// Scrolls one of them. The tiles it is on, if it moved.
    pub fn slide(&mut self, which: usize, (x, y): (f32, f32)) -> Option<std::ops::RangeInclusive<usize>> {
        let &n = self.wide.get(which)?;
        let was = *self.doc.get_node(n)?.scroll_offset();
        self.doc.scroll_by(n, x.into(), y.into(), blitz_dom::ScrollBehavior::Instant);
        if *self.doc.get_node(n)?.scroll_offset() == was {
            return None;
        }
        self.links = None;
        self.scroll_to(0);
        let r = self.doc.get_client_bounding_rect(n)?;
        let tile = |y: f64| self.tile_of((r.x as f32, y as f32));
        Some(tile(r.y)..=tile(r.y + r.height))
    }

    /// Where a range is on `tile`, or where it shows as selected: as high as its lines, and a space wider at the end of
    /// one that it goes on from.
    pub fn shown(&mut self, tile: usize, start: Place, end: Place, lit: bool) -> Vec<Rect> {
        if !lit {
            return self.rects(tile, start, end);
        }
        self.scroll_to(tile);
        let (width, height) = (self.width, self.height);
        let mut all: Vec<(Rect, f32)> = Vec::new();
        for (node, a, b) in self.text_between(start, end) {
            if let Some(rects) = self.ink_rects(node, a..b) {
                all.extend(rects.into_iter().map(|r| (r, 0.)));
                continue;
            }
            let size = self.doc.get_node(node).and_then(|n| n.primary_styles().or(self.doc.get_node(n.parent?)?.primary_styles()).map(|s| s.get_font().font_size.computed_size().px()));
            let rects = self.doc.line_rects(node, a, b).into_iter().filter(|r| r.width > 0.0);
            all.extend(rects.filter_map(|r| Some((self.within(node, Rect { x: r.x as f32, y: r.y as f32, width: r.width as f32, height: r.height as f32 })?, size.unwrap_or_default()))));
        }
        for i in 1..all.len() {
            let (r, next) = (all[i - 1].0, all[i].0);
            let on = next.y < r.y + r.height / 2.0 && next.y + next.height > r.y + r.height / 2.0 && (next.x - r.x - r.width).abs() < all[i - 1].1 * 2.0;
            if !on {
                all[i - 1].0.width += all[i - 1].1 / 4.0;
            }
        }
        all.into_iter().map(|a| a.0).filter(|r| r.x + r.width > 0.0 && r.x < width && r.y + r.height > 0.0 && r.y < height).map(|r| self.given(r)).collect()
    }

    /// The word or paragraph around a place, as a browser takes them: at the end of a word it is in what comes next.
    pub fn unit(&self, place: Place, by: By) -> (Place, Place) {
        let Some(text) = self.text(place.node).filter(|_| by != By::Letters) else { return (place, place) };
        let at = |node: NodeId, offset: usize| Place { node, offset };
        if by == By::Words {
            let word = text.split_word_bound_indices().take_while(|w| w.0 <= place.offset).last();
            return word.map_or((place, place), |(i, w)| (at(place.node, i), at(place.node, i + w.len())));
        }
        let texts = self.doc.get_node(place.node).and_then(|n| n.inline_root_ancestor()).map(|block| self.texts(block.id)).unwrap_or_default();
        match (texts.first(), texts.last()) {
            (Some(&first), Some(&last)) => (at(first, 0), at(last, self.text(last).map_or(0, str::len))),
            _ => (place, place),
        }
    }

    /// What is on `tile` from a place on, or of all: a box for each line of text, and one for each picture.
    pub fn after(&mut self, tile: usize, from: Option<Place>) -> Vec<(Rect, bool)> {
        self.scroll_to(tile);
        let (width, height) = (self.width, self.height);
        let rect = |r: blitz_dom::BoundingRect| Rect { x: r.x as f32, y: r.y as f32, width: r.width as f32, height: r.height as f32 };
        let (mut out, mut stack, mut begun, mut beyond) = (Vec::new(), vec![self.doc.root_element().id], from.is_none(), 0);
        // ponytail: some texts in a row that are on later tiles end it; one placed back by the book's CSS after those would be missed.
        while let Some(id) = stack.pop().filter(|_| beyond < 16) {
            let Some(n) = self.doc.get_node(id) else { continue };
            let here = from.filter(|p| p.node == id);
            begun |= here.is_some();
            let picture = Dom(&self.doc).is(id, &["img", "svg", "image", "video", "canvas", "math"]);
            if !picture {
                stack.extend(n.children.iter().rev());
            }
            let found: Vec<Rect> = match self.text(id) {
                Some(text) if begun => self.doc.text_rects(id, here.map_or(0, |p| p.offset), text.len()).into_iter().map(rect).collect(),
                None if begun && picture && here.is_none() => self.doc.get_client_bounding_rect(id).map(rect).into_iter().collect(),
                _ => continue,
            };
            let found: Vec<Rect> = found.into_iter().filter(|r| r.width > 0.0).collect();
            match found.first() {
                Some(r) if r.x >= width || r.y >= height => beyond += 1,
                Some(_) => beyond = 0,
                None => {}
            }
            out.extend(found.into_iter().filter(|r| r.x + r.width > 0.0 && r.x < width && r.y + r.height > 0.0 && r.y < height).map(|r| (self.given(r), picture)));
        }
        out
    }

    /// The first and last selectable text, excluding hidden notes and source images.
    pub(crate) fn selectable_bounds(&self) -> Option<(Place, Place)> {
        let mut texts = self.texts(self.doc.root_element().id).into_iter().filter(|&n| {
            self.doc.get_node(n).is_some_and(|node| node.inline_root_ancestor().is_some())
                && self.text(n).is_some_and(|s| !s.trim().is_empty())
        });
        let first = texts.next()?;
        let last = texts.next_back().unwrap_or(first);
        Some((Place { node: first, offset: 0 }, Place { node: last, offset: self.text(last)?.len() }))
    }

    /// The text of a range, a line for each paragraph.
    pub fn text_of(&self, start: Place, end: Place) -> String {
        let mut paragraphs: Vec<(NodeId, String)> = Vec::new();
        for (node, a, b) in self.text_between(start, end) {
            // Laid out nowhere: a stylesheet, or white space between paragraphs.
            let Some(block) = self.doc.get_node(node).and_then(|n| n.inline_root_ancestor()) else { continue };
            if paragraphs.last().is_none_or(|p| p.0 != block.id) {
                paragraphs.push((block.id, String::new()));
            }
            paragraphs.last_mut().unwrap().1 += &self.text(node).unwrap_or_default()[a..b];
        }
        let squeezed = paragraphs.iter().map(|p| p.1.split_whitespace().collect::<Vec<_>>().join(" "));
        squeezed.filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n")
    }

    /// Wherever a text is within one of the chapter's own, readings aside (Readest's findTextRanges).
    pub fn every(&self, text: &str) -> Vec<(Place, Place)> {
        let dom = Dom(&self.doc);
        let nodes: Vec<NodeId> = self.texts(self.doc.root_element().id).into_iter().filter(|&n| self.doc.get_node(n).is_some_and(|n| n.inline_root_ancestor().is_some()) && !dom.up(n).any(|n| ["rt", "rp", "script", "style"].contains(&dom.tag(n)))).collect();
        let all = |text: &str| -> Vec<(Place, Place)> {
            let of = |&node: &NodeId| self.text(node).unwrap_or_default().match_indices(text).map(move |(i, m)| (Place { node, offset: i }, Place { node, offset: i + m.len() })).collect::<Vec<_>>();
            if text.trim().is_empty() { Vec::new() } else { nodes.iter().flat_map(of).collect() }
        };
        let found = all(text);
        if !found.is_empty() {
            return found;
        }
        // What was selected may have the readings between its signs.
        let (han, kana) = (|c: &char| matches!(c, '\u{3400}'..='\u{9fff}' | '\u{f900}'..='\u{faff}'), |c: &char| matches!(c, '\u{3041}'..='\u{30ff}'));
        let letters: Vec<char> = text.chars().collect();
        let (mut bare, mut i) = (String::new(), 0);
        while i < letters.len() {
            bare.push(letters[i]);
            let read = letters[i + 1..].iter().take_while(|c| kana(c)).count();
            i += if han(&letters[i]) && letters.get(i + 1 + read).is_some_and(|c| han(c)) { read + 1 } else { 1 };
        }
        if bare == text { Vec::new() } else { all(&bare) }
    }

    /// Wherever the chapter has one of these names, links and readings aside.
    pub(crate) fn named(&self, names: &crate::speech::roles::Names) -> Vec<(Place, Place)> {
        let dom = Dom(&self.doc);
        let nodes = self.texts(self.doc.root_element().id).into_iter().filter(|&n| self.doc.get_node(n).is_some_and(|n| n.inline_root_ancestor().is_some()) && !dom.up(n).any(|n| ["a", "rt", "rp", "script", "style"].contains(&dom.tag(n))));
        nodes.flat_map(|node| names.places(self.text(node).unwrap_or_default()).into_iter().map(move |r| (Place { node, offset: r.start }, Place { node, offset: r.end }))).collect()
    }

    /// Two places, the earlier first.
    pub fn in_order(&self, a: Place, b: Place) -> (Place, Place) {
        let texts = self.texts(self.doc.root_element().id);
        let at = |p: Place| (texts.iter().position(|&t| t == p.node), p.offset);
        if at(a) <= at(b) { (a, b) } else { (b, a) }
    }

    pub fn cfi(&self, start: Place, end: Place) -> Option<String> {
        cfi::range(&self.doc, &self.base_cfi, start, end)
    }

    pub fn find(&self, cfi: &str) -> Option<(Place, Place)> {
        cfi::find(&self.doc, cfi)
    }

    /// Where a fragment is in the chapter.
    pub fn point_of_fragment(&mut self, fragment: &str) -> Option<(f32, f32)> {
        if let Some(point) = self.fragments.get(fragment) {
            return *point;
        }
        let node = target(&self.doc, fragment);
        let point = node.and_then(|node| self.point_of_place(Place { node, offset: 0 }));
        self.fragments.insert(fragment.to_owned(), point);
        point
    }

    /// The tile a point of the chapter is on.
    pub fn tile_of(&self, (x, y): (f32, f32)) -> usize {
        let tile = if let Some(s) = self.stands { x / s.width } else if self.strip.is_some() { y / self.height } else if let Some(from) = self.leftward() { ((from - x) / self.width).ceil() } else { x / self.width };
        (tile.max(0.0) as usize).min(self.tiles() - 1)
    }

    pub fn tile_of_place(&mut self, place: Place) -> Option<usize> {
        self.point_of_place(place).map(|point| self.tile_of(point))
    }

    /// Where a place is in the chapter: the top left of its letter.
    pub fn point_of_place(&mut self, place: Place) -> Option<(f32, f32)> {
        self.scroll_to(0);
        if let Some(rects) = self.ink_rects(place.node, place.offset..usize::MAX) {
            let r = self.given_of_all(*rects.first()?);
            return Some((r.x, r.y));
        }
        // The text from there on: a place in collapsed white space has no box of its own.
        let texts = self.texts(self.doc.root_element().id);
        let first = if self.text(place.node).is_some() { place.node } else { *self.texts(place.node).first().unwrap_or(&place.node) };
        let r = texts.iter().skip_while(|&&n| n != first).find_map(|&n| {
            let from = if n == place.node { place.offset } else { 0 };
            self.doc.text_rects(n, from, self.text(n)?.len()).into_iter().find(|r| r.width > 0.0)
        });
        // No text: an image. A text that is laid out nowhere has no box.
        let r = r.or_else(|| self.text(place.node).is_none().then(|| self.doc.get_client_bounding_rect(place.node))?)?;
        let r = self.given_of_all(Rect { x: r.x as f32, y: r.y as f32, width: r.width as f32, height: r.height as f32 });
        Some((r.x, r.y))
    }

    /// Its paragraphs that can be translated, in order.
    pub fn sources(&mut self) -> &[Source] {
        if self.sources.is_none() {
            self.scroll_to(0);
            let of = |(node, text, done): (NodeId, String, bool)| {
                let texts = self.texts(node);
                let boxes = |&n: &NodeId| self.doc.text_rects(n, 0, self.text(n).map_or(0, str::len)).into_iter().filter(|r| r.width > 0.0);
                let on = |r: blitz_dom::BoundingRect| {
                    let r = self.given_of_all(Rect { x: r.x as f32, y: r.y as f32, width: r.width as f32, height: r.height as f32 });
                    self.tile_of((r.x, r.y))
                };
                let first = on(texts.iter().find_map(|n| boxes(n).next())?);
                let last = on(texts.iter().rev().find_map(|n| boxes(n).next_back())?);
                Some(Source { text, tiles: first..=last.max(first), done })
            };
            self.sources = Some(crate::bilingual::marked(&self.doc).into_iter().filter_map(of).collect());
        }
        self.sources.as_deref().unwrap_or_default()
    }

    /// How far on a line goes. One of a strip of which more than half is above is gone past.
    fn end_of(&self, r: &blitz_dom::BoundingRect) -> f64 {
        if self.strip.is_some() { r.y + r.height / 2.0 } else { r.x + r.width }
    }

    /// The first text on `tile`, or of a strip from `down` px below the start of that.
    pub fn first_on(&mut self, tile: usize, down: f32) -> Option<Place> {
        self.scroll_to(tile);
        let from = if self.strip.is_some() { f64::from(down) } else { 0.0 };
        let texts = self.texts(self.doc.root_element().id);
        // Whether one goes on to there; None for one that isn't seen.
        let reaches = |node: NodeId| {
            if self.printed.iter().any(|layer| layer.node == node) {
                return Some(self.printed_start(node, from as f32).is_some());
            }
            let rects = self.doc.text_rects(node, 0, self.text(node)?.len());
            rects.iter().filter(|r| r.width > 0.0).map(|r| self.end_of(r)).reduce(f64::max).map(|end| end > from)
        };
        // The outermost table a text is in.
        let table = |&node: &NodeId| std::iter::successors(Some(node), |n| self.doc.get_node(*n)?.parent).filter(|n| Dom(&self.doc).tag(*n) == "table").last();
        // Measuring all of a long chapter takes a while: texts go on down the page, but for those beside each other.
        // ponytail: one that floats beside more than so many others may be missed for the next.
        const BESIDE: usize = 40;
        let (mut low, mut high) = (0, texts.len());
        while low < high {
            let middle = (low + high) / 2;
            match (middle..high).find_map(|i| Some((i, reaches(texts[i])?))) {
                Some((i, false)) => low = i + 1,
                _ => high = middle,
            }
        }
        if let Some(all) = texts.get(low).and_then(table) {
            low = texts[..low].iter().rposition(|n| table(n) != Some(all)).map_or(0, |i| i + 1);
        }
        texts[low.saturating_sub(BESIDE)..].iter().copied().filter(|n| reaches(*n) == Some(true)).find_map(|node| {
            let content = self.text(node)?;
            if let Some(first) = self.printed_start(node, from as f32) { return Some(first) }
            // The first letter not on an earlier tile: letters go on through the tiles in order.
            let letters: Vec<usize> = content.char_indices().map(|(i, _)| i).collect();
            let at = letters.partition_point(|&i| {
                let next = i + content[i..].chars().next().map_or(0, char::len_utf8);
                self.doc.text_rects(node, i, next).last().is_none_or(|r| self.end_of(r) <= from)
            });
            Some(Place { node, offset: *letters.get(at)? })
        })
    }

    /// A place as KOReader writes it, and one of KOReader's.
    pub fn pointer(&self, layout: &Layout, place: Place) -> Option<String> {
        crate::xpointer::write(Dom(&self.doc), layout, self.index, place)
    }

    pub fn of_pointer(&self, layout: &Layout, pointer: &str) -> Option<Place> {
        crate::xpointer::find(Dom(&self.doc), layout, self.index, pointer)
    }

    /// The CFI of a place.
    pub fn cfi_of(&self, place: Place) -> Option<String> {
        cfi::point(&self.doc, &self.base_cfi, place)
    }

    /// The box of the line at a point of a tile, if one is there.
    pub fn line_at(&mut self, tile: usize, x: f32, y: f32) -> Option<Rect> {
        self.scroll_to(tile);
        let (x, y) = self.own(x, y);
        if let Some((a, b, _)) = self.ink_hit(tile, x, y) { return self.rects(tile, a, b).first().copied() }
        let (across, down) = self.inside(tile, x, y);
        let (node, offset) = self.doc.caret_position_on_text(across, down)?;
        let content = self.text(node)?;
        let end = offset + content[offset..].chars().next().map_or(0, char::len_utf8);
        let start = if end > offset { offset } else { content[..offset].char_indices().last()?.0 };
        let r = self.doc.text_rects(node, start, end).into_iter().find(|r| r.width > 0.0)?;
        Some(self.given(Rect { x: r.x as f32, y: r.y as f32, width: r.width as f32, height: r.height as f32 }))
    }

    /// Some of the text from a place on, for a bookmark.
    pub fn text_from(&self, place: Place, letters: usize) -> String {
        let rest = self.text(place.node).unwrap_or_default().get(place.offset..).unwrap_or_default();
        rest.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(letters).collect()
    }

    /// What is before and after a part, in its paragraph and the ones beside that: a thousand letters at most each.
    pub fn around(&self, a: Place, b: Place) -> (String, String) {
        const BLOCKS: [&str; 18] = ["p", "li", "blockquote", "dd", "dt", "td", "th", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "figcaption", "div", "section", "body"];
        let dom = Dom(&self.doc);
        let block = |n: NodeId| dom.up(n).find(|&n| BLOCKS.contains(&dom.tag(n))).unwrap_or(n);
        let beside = |n: NodeId, after: bool| {
            let all: Vec<NodeId> = dom.parent(n).map(|p| crate::cfi::children(dom.0, p)).unwrap_or_default().into_iter().filter(|&c| !dom.tag(c).is_empty()).collect();
            let i = all.iter().position(|&c| c == n)?;
            all.get(if after { i + 1 } else { i.checked_sub(1)? }).map(|&n| dom.text(n))
        };
        let (first, last) = (block(a.node), block(b.node));
        let (mut head, mut tail) = (String::new(), String::new());
        for (n, t) in dom.texts(first) {
            if n == a.node {
                head += t.get(..a.offset).unwrap_or_default();
                break;
            }
            head += t;
        }
        for (_, t) in dom.texts(last).into_iter().skip_while(|t| t.0 != b.node) {
            tail += if tail.is_empty() { t.get(b.offset..).unwrap_or_default() } else { t };
        }
        let plain = |t: String| t.split_whitespace().collect::<Vec<_>>().join(" ");
        // Whether a space is between is kept.
        let (apart, ends) = (head.ends_with(char::is_whitespace), tail.starts_with(char::is_whitespace));
        let before = plain(format!("{} {head}", beside(first, false).unwrap_or_default())) + if apart { " " } else { "" };
        let after = format!("{}{}", if ends { " " } else { "" }, plain(format!("{tail} {}", beside(last, true).unwrap_or_default())));
        let long = before.chars().count();
        (before.chars().skip(long.saturating_sub(1000)).collect(), after.chars().take(1000).collect())
    }

    /// The sentence that what is between these is in: of its own paragraph, without what is written over the words.
    pub fn sentence(&self, a: Place, b: Place, text: &str) -> String {
        const BLOCKS: [&str; 16] = ["p", "li", "blockquote", "dd", "dt", "td", "th", "h1", "h2", "h3", "h4", "h5", "h6", "pre", "figcaption", "div"];
        let dom = Dom(&self.doc);
        let block = |n: NodeId| dom.up(n).find(|&n| BLOCKS.contains(&dom.tag(n))).or(dom.parent(n)).unwrap_or(n);
        let is_over = |n: NodeId| dom.up(n).any(|n| ["rt", "rp"].contains(&dom.tag(n)));
        let (mut head, mut tail) = (String::new(), String::new());
        for (n, t) in dom.texts(block(a.node)).into_iter().filter(|t| t.0 == a.node || !is_over(t.0)) {
            if n == a.node {
                head += t.get(..a.offset).unwrap_or_default();
                break;
            }
            head += t;
        }
        for (n, t) in dom.texts(block(b.node)).into_iter().skip_while(|t| t.0 != b.node) {
            match n == b.node {
                true => tail += t.get(b.offset..).unwrap_or_default(),
                false if is_over(n) => {}
                false => tail += t,
            }
        }
        crate::vocabulary::sentence(&head, text, &tail)
    }

    /// The link at a point, or within a finger's width of it: a note's is a small thing to hit.
    pub fn link_at(&mut self, tile: usize, x: f32, y: f32) -> Option<NodeId> {
        let (x, y) = self.own(x, y);
        let (x, y) = self.inside(tile, x, y);
        let on = self.doc.hit(x, y).and_then(|hit| self.link_around(hit.node_id));
        on.or_else(|| {
            self.links().iter().rev().find(|(_, lines)| {
                lines.iter().any(|r| Rect { x: r.x - NEAR, y: r.y - NEAR, width: r.width + 2.0 * NEAR, height: r.height + 2.0 * NEAR }.contains(x, y))
            }).map(|l| l.0)
        })
    }

    fn link_around(&self, node: NodeId) -> Option<NodeId> {
        let mut node = self.doc.get_node(node);
        while let Some(n) = node {
            if n.element_data().is_some_and(|e| &*e.name.local == "a") && self.href(n.id).is_some() {
                return Some(n.id);
            }
            node = n.parent.and_then(|p| self.doc.get_node(p));
        }
        None
    }

    fn href(&self, link: NodeId) -> Option<&str> {
        self.doc.get_node(link)?.attrs()?.iter().find(|a| &*a.name.local == "href").map(|a| &*a.value)
    }

    /// Its links in the chapter's coordinates, unless there are very many.
    fn links(&mut self) -> &[(NodeId, Vec<Rect>)] {
        if self.links.is_none() {
            self.scroll_to(0);
            let all = self.doc.query_selector_all("a[href]").unwrap_or_default();
            let links = if all.len() > 1000 { Vec::new() } else { all.iter().map(|&a| (a, self.lines_of(a))).collect() };
            self.links = Some(links);
        }
        self.links.as_deref().unwrap_or_default()
    }

    /// The boxes of an element's text, or of what it has instead. In the tile scrolled to.
    fn lines_of(&self, node: NodeId) -> Vec<Rect> {
        let rect = |r: blitz_dom::BoundingRect| Rect { x: r.x as f32, y: r.y as f32, width: r.width as f32, height: r.height as f32 };
        let texts = self.texts(node).into_iter().flat_map(|n| self.doc.text_rects(n, 0, self.text(n).unwrap_or_default().len()));
        let lines: Vec<Rect> = texts.map(rect).filter(|r| r.width > 0.0).collect();
        if !lines.is_empty() {
            return lines;
        }
        let picture = self.doc.query_selector_in(node, "img, svg").ok().flatten().unwrap_or(node);
        self.doc.get_client_bounding_rect(picture).map(rect).into_iter().collect()
    }

    /// Where a link is on a tile.
    pub fn lines_on(&mut self, tile: usize, node: NodeId) -> Vec<Rect> {
        self.scroll_to(tile);
        self.lines_of(node).into_iter().map(|r| self.given(r)).collect()
    }

    /// Where a link leads.
    pub fn link(&self, link: NodeId) -> Option<Link> {
        let url = self.doc.base_url().join(self.href(link)?).ok()?.to_string();
        match url_path(&url) {
            Some(path) => Some(Link::Book(path, epub::resolve("", &url).1)),
            None => (url.starts_with("http://") || url.starts_with("https://")).then_some(Link::Web(url)),
        }
    }

    pub fn reference(&self, link: NodeId) -> Reference {
        Reference::of(&self.doc, link)
    }

    pub fn id_of(&self, node: NodeId) -> Option<&str> {
        self.doc.get_node(node)?.attrs()?.iter().find(|a| &*a.name.local == "id").map(|a| &*a.value)
    }

    /// The pictures of the chapter that can be looked at by themselves: an `img`, or an SVG around one.
    pub fn pictures(&self) -> Vec<NodeId> {
        let dom = self.dom();
        let all = dom.inside(self.doc.root_element().id).into_iter().filter(|&n| dom.is(n, &["img", "svg"]));
        all.filter(|&n| dom.attr(n, "zy-enlarge-src") != Some("none") && dom.attr(n, "zy-footnote").is_none() && self.picture_path(n).is_some()).collect()
    }

    /// The file a picture is of.
    pub fn picture_path(&self, n: NodeId) -> Option<String> {
        let dom = self.dom();
        let from = if dom.tag(n) == "img" {
            dom.attr(n, "src")
        } else {
            let image = dom.inside(n).into_iter().find(|&n| dom.tag(n) == "image")?;
            dom.attr(image, "data-file")
        };
        url_path(self.doc.base_url().join(from?).ok()?.as_str())
    }

    /// What the book says a picture is.
    pub fn caption(&self, n: NodeId) -> String {
        let dom = self.dom();
        let text = if dom.tag(n) == "img" { dom.attr(n, "alt").map(str::to_owned) } else { dom.inside(n).into_iter().find(|&n| dom.tag(n) == "title").map(|n| dom.text(n)) };
        text.unwrap_or_default().trim().to_owned()
    }

    /// A picture's file as large as it is, in the colors it has on this paper. None if it is drawn, not of px.
    pub fn picture(&self, n: NodeId, file: &[u8], style: &PageStyle) -> Option<Image> {
        let all = crate::picture(file)?.into_rgba8();
        let (width, height) = all.dimensions();
        let times = |c: u8, a: u8| (u32::from(c) * u32::from(a) / 255) as u8;
        let mut pixels: Vec<u8> = all.into_raw().as_chunks::<4>().0.iter().flat_map(|&[r, g, b, a]| [times(b, a), times(g, a), times(r, a), a]).collect();
        if self.dom().tag(n) == "img" && let Some(tint) = Tint::of(self.dom(), n, style, &pixels, (width, height)) {
            pixels = tint.picture(&pixels);
        }
        // Blue and red are the other way round there.
        pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p.swap(0, 2));
        Some(Image { width, height, opaque: false, pixels })
    }

    /// The picture or (true) the table at a point that would open by itself. A link in a table is one, and a table of two pages is the text.
    pub fn medium_at(&self, tile: usize, x: f32, y: f32) -> Option<(NodeId, bool)> {
        let (x, y) = self.own(x, y);
        let (x, y) = self.inside(tile, x, y);
        let dom = self.dom();
        let hit = self.doc.hit(x, y)?.node_id;
        let up = || std::iter::once(hit).chain(dom.up(hit));
        if let Some(n) = up().find(|&n| dom.tag(n) == "svg").or_else(|| Some(hit).filter(|&n| dom.tag(n) == "img")) {
            return self.picture_path(n).map(|_| (n, false));
        }
        let table = up().find(|&n| dom.tag(n) == "table")?;
        let in_link = up().take_while(|&n| n != table).any(|n| dom.tag(n) == "a");
        (!in_link && self.pages_of(table) < 2.0).then_some((table, true))
    }

    /// How many pages something covers.
    pub fn pages_of(&self, n: NodeId) -> f32 {
        self.doc.get_client_bounding_rect(n).map_or(0.0, |r| (r.width * r.height) as f32) / (self.width * self.height)
    }

    /// The note a marker at a point has in one of its attributes, and where the marker is.
    pub fn written_at(&mut self, tile: usize, x: f32, y: f32) -> Option<(String, Vec<Rect>)> {
        let (x, y) = self.own(x, y);
        let (across, down) = self.inside(tile, x, y);
        let node = self.doc.hit(across, down)?.node_id;
        let text = footnote::written(&self.doc, node)?;
        Some((text, self.lines_on(tile, node)))
    }

    /// Whether something in the chapter can be seen, or is hidden for the reader to ask for.
    pub fn shows(&self, fragment: &str) -> bool {
        let mut node = target(&self.doc, fragment).and_then(|n| self.doc.get_node(n));
        while let Some(n) = node.filter(|n| n.is_element()) {
            if self.doc.resolved_style_value(n.id, "display") == "none" || self.doc.resolved_style_value(n.id, "visibility") == "hidden" {
                return false;
            }
            node = n.parent.and_then(|p| self.doc.get_node(p));
        }
        true
    }

    /// The paragraph a fragment stands for.
    pub fn block_of(&self, fragment: &str) -> Option<(Place, Place)> {
        footnote::block_at(&self.doc, target(&self.doc, fragment)?)
    }

    /// The word at a point that has a hint over it.
    pub fn hinted_at(&self, tile: usize, x: f32, y: f32) -> Option<(Place, Place)> {
        let (x, y) = self.own(x, y);
        let (x, y) = self.inside(tile, x, y);
        let dom = Dom(&self.doc);
        let word = dom.up(self.doc.hit(x, y)?.node_id).find(|&n| dom.has(n, "class", &[crate::lens::CLASS]))?;
        let (node, text) = dom.texts(word).into_iter().next()?;
        Some((Place { node, offset: 0 }, Place { node, offset: text.len() }))
    }

    /// Whether there is text at a point.
    pub fn is_text(&self, tile: usize, x: f32, y: f32) -> bool {
        let (x, y) = self.own(x, y);
        if self.ink_hit(tile, x, y).is_some() { return true }
        let (x, y) = self.inside(tile, x, y);
        self.doc.caret_position_on_text(x, y).is_some()
    }

    pub(crate) fn dom(&self) -> Dom<'_> {
        Dom(&self.doc)
    }

    fn text(&self, node: NodeId) -> Option<&str> {
        match &self.doc.get_node(node)?.data {
            NodeData::Text(t) => Some(&t.content),
            _ => None,
        }
    }

    /// The text nodes in `node`, in reading order.
    fn texts(&self, node: NodeId) -> Vec<NodeId> {
        let doc: &BaseDocument = &self.doc;
        let (mut out, mut stack) = (Vec::new(), vec![node]);
        while let Some(id) = stack.pop() {
            let Some(n) = doc.get_node(id) else { continue };
            if matches!(n.data, NodeData::Text(_)) {
                out.push(id);
            }
            stack.extend(n.children.iter().rev().filter(|&&n| Dom(doc).attr(n, crate::marked::INERT).is_none()));
        }
        out
    }

    /// The place a letter or a word on from one, or back.
    pub fn step(&self, from: Place, back: bool, word: bool) -> Option<Place> {
        let texts = self.texts(self.doc.root_element().id);
        let mut i = texts.iter().position(|&t| t == from.node)?;
        let mut at = Some(from.offset);
        loop {
            // White space between two paragraphs is laid out nowhere.
            let text = self.text(texts[i]).filter(|t| !t.trim().is_empty());
            if let Some((text, at)) = text.zip(at.or(text.map(|t| if back { t.len() } else { 0 }))) {
                if let Some(offset) = step(text, at, back, word) {
                    return Some(Place { node: texts[i], offset });
                }
            }
            (i, at) = (if back { i.checked_sub(1)? } else { i + 1 }, None);
            texts.get(i)?;
        }
    }

    /// Where a key of Vim's visual mode goes from a place.
    pub fn motion(&mut self, from: Place, key: char) -> Option<Place> {
        let back = matches!(key, 'h' | 'b' | '(' | '{' | '0' | 'k');
        match key {
            // To the end of the paragraph, or its start; from there to that of the next.
            '{' | '}' => {
                let (a, b) = self.unit(self.step(from, back, false)?, By::Paragraphs);
                Some(if back { a } else { b })
            }
            '0' | '$' | 'j' | 'k' => {
                let tile = self.tile_of_place(from)?;
                self.scroll_to(tile);
                // The letter before is on the line, where one was selected up to here.
                let before = self.step(from, true, false).filter(|p| p.node == from.node);
                let (start, end) = before.map_or_else(|| self.letter(from), |p| Some((p, from)))?;
                let r = self.doc.text_rects(start.node, start.offset, end.offset).into_iter().find(|r| r.width > 0.0)?;
                let (x, y, high) = ((r.x + r.width) as f32, r.y as f32, r.height as f32);
                match key {
                    '0' => self.place_on(tile, 0.5, y + high / 2.0),
                    '$' => self.place_on(tile, self.width - 0.5, y + high / 2.0),
                    'j' => self.place_on(tile, x, y + high * 1.6).filter(|&p| p != from && self.in_order(from, p).0 == from).or_else(|| (tile + 1 < self.tiles()).then(|| self.place_on(tile + 1, x, 1.0))?),
                    _ => self.place_on(tile, x, y - high * 0.6).filter(|&p| p != from && self.in_order(from, p).1 == from).or_else(|| self.place_on(tile.checked_sub(1)?, x, self.height - 1.0)),
                }
            }
            _ => {
                let texts: Vec<NodeId> = { let (a, _) = self.unit(from, By::Paragraphs); self.doc.get_node(a.node).and_then(|n| n.inline_root_ancestor()).map(|block| self.texts(block.id)).unwrap_or_else(|| vec![from.node]) };
                // In the text of its paragraph, which may be in many pieces.
                let (mut text, mut starts) = (String::new(), Vec::new());
                for &n in &texts {
                    starts.push((text.len(), n));
                    text += self.text(n).unwrap_or_default();
                }
                let at = starts.iter().find(|s| s.1 == from.node)?.0 + from.offset;
                let to = motion(&text, at, key).filter(|&to| text[to.min(at)..to.max(at)].chars().any(|c| !c.is_whitespace()) || key == 'h' || key == 'l');
                match to {
                    // The end of a piece is before the start of the next.
                    Some(to) => starts.iter().rev().find(|s| s.0 < to || to == 0).map(|&(start, node)| Place { node, offset: to - start }),
                    // On to the next paragraph.
                    None => self.step(from, back, matches!(key, 'b' | 'e' | 'w' | '(' | ')')),
                }
            }
        }
    }

    /// What is at a point of a tile, for ink to be tied to: a letter, or a picture or table as one.
    pub fn content_at(&self, tile: usize, x: f32, y: f32) -> Option<(Place, Place)> {
        const WHOLE: [&str; 7] = ["img", "svg", "image", "video", "canvas", "math", "table"];
        // Beside the column is another one's text.
        let (x, y) = self.own(x, y);
        let (x, y) = self.inside(tile, x.clamp(0.0, self.width - 0.1), y);
        if let Some(hit) = self.doc.hit(x, y).filter(|h| Dom(&self.doc).is(h.node_id, &WHOLE)) {
            let place = Place { node: hit.node_id, offset: 0 };
            return Some((place, place));
        }
        let (node, offset) = self.doc.caret_position_from_point(x, y)?;
        self.letter(Place { node, offset })
    }

    /// The letter at a place, or the last one before it.
    fn letter(&self, at: Place) -> Option<(Place, Place)> {
        let content = self.text(at.node)?;
        let (from, letter) = content.char_indices().take_while(|(i, _)| *i <= at.offset).last()?;
        Some((Place { offset: from, ..at }, Place { offset: from + letter.len_utf8(), ..at }))
    }

    pub fn is_letter(&self, (a, b): (Place, Place)) -> bool {
        a.node == b.node && self.text(a.node).and_then(|t| t.get(a.offset..b.offset)).is_some_and(|t| t.chars().count() == 1)
    }

    /// The letter before one that has no place of its own, as a space at a line's end has none.
    pub fn letter_before(&self, (a, _): (Place, Place)) -> Option<(Place, Place)> {
        let before = self.text(a.node)?.get(..a.offset)?.char_indices().last()?.0;
        self.letter(Place { offset: before, ..a })
    }

    /// The words a range begins and ends in, whole.
    pub fn whole_words(&self, (a, b): (Place, Place)) -> (Place, Place) {
        let word = |p: Place, inside: usize| {
            let words = self.text(p.node)?.split_word_bound_indices();
            words.map(|(i, w)| (i, i + w.len(), w)).find(|w| w.0 <= inside && inside < w.1 && w.2.chars().any(char::is_alphanumeric))
        };
        let first = word(a, a.offset).map_or(a, |w| Place { offset: w.0, ..a });
        let last = b.offset.checked_sub(1).and_then(|inside| word(b, inside)).map_or(b, |w| Place { offset: w.1, ..b });
        (first, last)
    }

    /// The first text in the element of this name, or after it where it has none.
    pub(crate) fn first_text_of(&self, name: &str) -> Option<NodeId> {
        let dom = self.dom();
        let says = |n: &NodeId| self.doc.get_node(*n).is_some_and(|n| matches!(&n.data, NodeData::Text(t) if !t.content.trim().is_empty()));
        dom.inside(dom.0.root_element().id).into_iter().skip_while(|&n| dom.attr(n, "id") != Some(name) && dom.attr(n, "name") != Some(name)).find_map(|n| dom.nodes(n).iter().copied().find(says))
    }

    /// The text nodes' numbers in reading order.
    pub fn reading_order(&self) -> HashMap<NodeId, usize> {
        let dom = Dom(&self.doc);
        dom.inside(self.doc.root_element().id).into_iter().flat_map(|n| [n].into_iter().chain(dom.nodes(n).iter().copied())).enumerate().fold(HashMap::new(), |mut all, (i, n)| {
            all.entry(n).or_insert(i);
            all
        })
    }

    /// The boxes of a range in the chapter, as a browser gives them: of the text it begins and
    /// ends in, and of the elements between as wholes.
    pub fn boxes(&mut self, a: Place, b: Place) -> Vec<Rect> {
        self.scroll_to(0);
        let rect = |r: blitz_dom::BoundingRect| Rect { x: r.x as f32, y: r.y as f32, width: r.width as f32, height: r.height as f32 };
        let text = |n: NodeId, from: usize, to: usize| self.doc.text_rects(n, from, to).into_iter().map(rect).filter(|r| r.width > 0.0).collect::<Vec<_>>();
        if a.node == b.node {
            let all = match self.text(a.node) {
                Some(_) => text(a.node, a.offset.min(b.offset), a.offset.max(b.offset)),
                None => self.doc.get_client_bounding_rect(a.node).map(rect).into_iter().collect(),
            };
            return all.into_iter().map(|r| self.given_of_all(r)).collect();
        }
        let dom = Dom(&self.doc);
        let (a, b) = self.in_order(a, b);
        let ends: Vec<NodeId> = [a, b].iter().flat_map(|p| std::iter::successors(Some(p.node), |&n| self.doc.get_node(n)?.parent)).collect();
        let (mut out, mut stack, mut begun) = (Vec::new(), vec![self.doc.root_element().id], false);
        while let Some(n) = stack.pop() {
            if n == a.node {
                begun = true;
                match self.text(n) {
                    Some(t) => out.extend(text(n, a.offset, t.len())),
                    None => stack.extend(dom.nodes(n).iter().rev()),
                }
            } else if n == b.node {
                out.extend(text(n, 0, b.offset));
                break;
            } else if ends.contains(&n) {
                stack.extend(dom.nodes(n).iter().rev());
            } else if begun {
                match (self.text(n), self.doc.inline_fragment_rects(n)) {
                    (Some(t), _) => out.extend(text(n, 0, t.len())),
                    (_, Some(parts)) => out.extend(parts.into_iter().map(rect)),
                    _ => out.extend(self.doc.get_client_bounding_rect(n).map(rect)),
                }
            }
        }
        out.retain(|r| r.width > 0.0 && r.height > 0.0);
        out.into_iter().map(|r| self.given_of_all(r)).collect()
    }

    /// The parts of text nodes in a range given in either direction.
    fn text_between(&self, a: Place, b: Place) -> Vec<(NodeId, usize, usize)> {
        let texts = self.texts(self.doc.root_element().id);
        // An element stands for the start of its first text.
        let at = |p: Place| {
            if let Some(i) = texts.iter().position(|&t| t == p.node) {
                return Some((i, p.offset));
            }
            let first = *self.texts(p.node).first()?;
            Some((texts.iter().position(|&t| t == first)?, 0))
        };
        let (Some(a), Some(b)) = (at(a), at(b)) else { return Vec::new() };
        let (start, end) = (a.min(b), a.max(b));
        (start.0..=end.0)
            .map(|i| {
                let from = if i == start.0 { start.1 } else { 0 };
                let to = if i == end.0 { end.1 } else { self.text(texts[i]).unwrap_or_default().len() };
                (texts[i], from, to)
            })
            .filter(|(_, from, to)| from < to)
            .collect()
    }
}

/// Where a key of Vim's visual mode goes from a place in a text, of those that need no lines or paragraphs.
pub fn motion(text: &str, at: usize, key: char) -> Option<usize> {
    match key {
        'h' | 'b' => step(text, at, true, key == 'b'),
        'l' | 'e' => step(text, at, false, key == 'e'),
        // To the start of the next word.
        'w' => text.unicode_word_indices().map(|w| w.0).find(|&start| start > at),
        ')' => text.split_sentence_bound_indices().map(|(i, s)| i + s.len()).find(|&end| end > at),
        '(' => text.split_sentence_bound_indices().map(|s| s.0).take_while(|&start| start < at).last(),
        _ => None,
    }
}

/// The next edge of a letter or a word in a text, if there is one.
pub fn step(text: &str, at: usize, back: bool, word: bool) -> Option<usize> {
    if !word {
        let mut edges = text.grapheme_indices(true).map(|(i, _)| i).chain([text.len()]);
        return if back { edges.take_while(|&e| e < at).last() } else { edges.find(|&e| e > at) };
    }
    let words = text.split_word_bound_indices().filter(|(_, w)| w.chars().any(char::is_alphanumeric));
    if back { words.map(|w| w.0).take_while(|&e| e < at).last() } else { words.map(|(i, w)| i + w.len()).find(|&e| e > at) }
}

/// Where words may be cut, by the language the chapter or its book says it is in. None for one
/// without rules here.
fn hyphenate(source: &str, book: &Book) -> Option<blitz_dom::Hyphenate> {
    let root = source.find("<html").map(|at| &source[at..]).unwrap_or_default();
    let root = &root[..root.find('>').unwrap_or(0)];
    let attribute = root.split("lang=").nth(1).and_then(|l| l.get(1..)?.split(['"', '\'']).next());
    let language = attribute.filter(|l| !l.is_empty()).or(book.metadata.languages.first().map(|l| l.as_str()))?;
    let code: [u8; 2] = language.to_lowercase().get(..2)?.as_bytes().try_into().ok()?;
    let language = hypher::Lang::from_iso(code)?;
    Some(Arc::new(move |word: &str| {
        // As Chrome has it: words of 5 letters on, 2 of them before the cut and 3 after, and no
        // names in English.
        if word.chars().count() < 5 || code == *b"en" && word.starts_with(char::is_uppercase) {
            return Vec::new();
        }
        let mut at = 0;
        let mut cuts: Vec<_> = hypher::hyphenate_bounded(word, language, 2, 3).map(|part| {
            at += part.len();
            at
        }).collect();
        cuts.pop();
        cuts
    }))
}
