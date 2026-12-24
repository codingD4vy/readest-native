//! One spine item laid out in columns, each a tile of a page, or in one strip, cut into tiles that
//! are painted one by one: painting them, and mapping between points, text and tiles.

use crate::{
    Result,
    cfi::{self, Place},
    epub::{self, Book},
    style::{self, Geometry, PageStyle},
};
use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{BaseDocument, DocumentConfig, FontContext, NodeId, Point, StyleThreading, node::NodeData};
use blitz_html::HtmlDocument;
use blitz_traits::{
    net::{NetHandler, NetProvider, Request},
    shell::{ColorScheme, Viewport},
};
use std::{collections::HashMap, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

/// Pixels of a page, premultiplied RGBA. Clear where nothing is printed, so that highlights go
/// under the text; `opaque` when the book paints the whole page, and they must go over it.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub opaque: bool,
    pub pixels: Vec<u8>,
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

/// Serves a book's own files, its style sheets by the reader's settings. Anything else a page asks
/// for is refused: a book makes no requests.
struct Files {
    book: Arc<Book>,
    style: PageStyle,
    width: f32,
}

const ORIGIN: &str = "epub://book/";

fn url_path(url: &str) -> Option<String> {
    Some(epub::resolve("", url.strip_prefix(ORIGIN)?.split(['?', '#']).next()?).0)
}

impl NetProvider for Files {
    fn fetch(&self, _doc: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        match url_path(&url).ok_or_else(|| "blocked".to_owned()).and_then(|p| self.book.read(&p)) {
            Ok(css) if url.split(['?', '#']).next().is_some_and(|u| u.to_lowercase().ends_with(".css")) => {
                handler.bytes(url, style::adapt(&epub::decode(&css), &self.style, self.width).into_bytes().into());
            }
            Ok(bytes) => handler.bytes(url, bytes.into()),
            Err(e) => handler.error(url, e),
        }
    }
}

pub struct Section {
    pub index: usize,
    doc: HtmlDocument,
    /// Of a tile, in CSS px, and device pixels per CSS px.
    width: f32,
    height: f32,
    scale: f32,
    /// How long the strip is, when it is one.
    strip: Option<f32>,
    /// Where the fragments asked for are.
    fragments: HashMap<String, Option<(f32, f32)>>,
    base_cfi: String,
}

/// The document alone, for looking through its text: nothing is loaded or laid out.
pub fn parse(book: &Book, index: usize) -> Result<HtmlDocument> {
    let item = book.spine.get(index).ok_or("No such chapter")?;
    let source = epub::decode(&book.read(&item.path)?);
    let config = DocumentConfig::default();
    Ok(if item.xhtml { HtmlDocument::from_xml(&source, config) } else { HtmlDocument::from_html(&source, config) })
}

impl Section {
    pub fn load(book: &Arc<Book>, index: usize, style: &PageStyle, fonts: &FontContext) -> Result<Self> {
        let item = book.spine.get(index).ok_or("No such chapter")?;
        let g = Geometry::new(style);
        let source = epub::decode(&book.read(&item.path)?);
        let source = style::dress(&source, &style::sheet(style, &g), style, g.text_width);
        let size = |v: f32| (v * style.scale).round() as u32;
        let config = DocumentConfig {
            viewport: Some(Viewport::new(
                size(g.tile),
                size(style.height),
                style.scale,
                if style.dark { ColorScheme::Dark } else { ColorScheme::Light },
            )),
            base_url: Some(format!("{ORIGIN}{}", item.path)),
            net_provider: Some(Arc::new(Files { book: book.clone(), style: style.clone(), width: g.text_width })),
            font_ctx: Some(fonts.clone()),
            style_threading: StyleThreading::Sequential,
            hyphenate: style.settings.hyphenation.then(|| hyphenate(&source, book)).flatten(),
            ..DocumentConfig::default()
        };
        let mut doc = if item.xhtml {
            HtmlDocument::from_xml(&source, config)
        } else {
            HtmlDocument::from_html(&source, config)
        };
        doc.add_user_agent_stylesheet(blitz_dom::UserAgentStylesheet::parse(&style::frame(&g)));
        // Stylesheets ask for more of them (@import), fonts and images as they load.
        for _ in 0..8 {
            doc.resolve(0.0);
            if !doc.has_pending_critical_resources() && !doc.has_changes() {
                break;
            }
        }
        // Tiles and strips end on whole device pixels, or the letters of the next would be drawn differently.
        let strip = g.scrolled.then(|| (doc.root_element().final_layout().size.height.max(1.0) * style.scale).ceil() / style.scale);
        let height = if g.scrolled { (style.height * style.scale).round() / style.scale } else { style.height };
        Ok(Self { index, doc, width: g.tile, height, scale: style.scale, strip, fragments: HashMap::new(), base_cfi: item.cfi.clone() })
    }

    /// How many tiles the chapter takes.
    pub fn tiles(&self) -> usize {
        match self.strip {
            Some(length) => (length / self.height).ceil() as usize,
            None => self.doc.tree().columns().map_or(1, |c| c.slices.len()),
        }.max(1)
    }

    /// How high a tile is: the last of a strip, not all of its picture.
    pub fn tile_height(&self, tile: usize) -> f32 {
        self.strip.map_or(self.height, |length| (length - self.height * tile as f32).clamp(1.0 / self.scale, self.height))
    }

    /// How long the strip is, and each of its tiles but the last.
    pub fn strip(&self) -> (f32, f32) {
        (self.strip.unwrap_or(self.height), self.height)
    }

    fn scroll_to(&mut self, tile: usize) {
        let (x, y) = self.in_chapter(tile, 0.0, 0.0);
        self.doc.set_viewport_scroll(Point { x: x.into(), y: y.into() });
    }

    /// Hit tests take the chapter's coordinates; boxes come back in the tile scrolled to.
    fn in_chapter(&self, tile: usize, x: f32, y: f32) -> (f32, f32) {
        match self.strip {
            Some(_) => (x, y + self.height * tile as f32),
            None => (x + self.width * tile as f32, y),
        }
    }

    pub fn paint(&mut self, tile: usize) -> Image {
        self.scroll_to(tile);
        let size = |v: f32| (v * self.scale).round() as u32;
        let (width, height) = (size(self.width), size(self.height));
        let mut pixels = Vec::new();
        VelloCpuImageRenderer::new(width, height).render_to_vec(
            |scene| {
                blitz_paint::paint_scene(scene, &mut self.doc, f64::from(self.scale), width, height, 0, 0);
            },
            &mut pixels,
        );
        Image { width, height, opaque: pixels.get(3) == Some(&255), pixels }
    }

    /// The text nearest a point on `tile`.
    pub fn place_at(&self, tile: usize, x: f32, y: f32) -> Option<Place> {
        let (x, y) = self.in_chapter(tile, x, y);
        let (node, offset) = self.doc.caret_position_from_point(x, y)?;
        Some(Place { node, offset })
    }

    /// The word at a point that is on it.
    pub fn word_at(&mut self, tile: usize, x: f32, y: f32) -> Option<(Place, Place)> {
        self.scroll_to(tile);
        let (across, down) = self.in_chapter(tile, x, y);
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
            .flat_map(|(node, a, b)| self.doc.text_rects(node, a, b))
            .map(|r| Rect { x: r.x as f32, y: r.y as f32, width: r.width as f32, height: r.height as f32 })
            .filter(|r| r.width > 0.0 && r.x + r.width > 0.0 && r.x < width && r.y + r.height > 0.0 && r.y < height)
            .collect()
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
        let node = self.doc.get_fragment_target(fragment);
        let point = node.and_then(|node| self.point_of_place(Place { node, offset: 0 }));
        self.fragments.insert(fragment.to_owned(), point);
        point
    }

    /// The tile a point of the chapter is on.
    pub fn tile_of(&self, (x, y): (f32, f32)) -> usize {
        let tile = if self.strip.is_some() { y / self.height } else { x / self.width };
        (tile.max(0.0) as usize).min(self.tiles() - 1)
    }

    pub fn tile_of_place(&mut self, place: Place) -> Option<usize> {
        self.point_of_place(place).map(|point| self.tile_of(point))
    }

    /// Where a place is in the chapter: the top left of its letter.
    pub fn point_of_place(&mut self, place: Place) -> Option<(f32, f32)> {
        self.scroll_to(0);
        // The text from there on: a place in collapsed white space has no box of its own.
        let texts = self.texts(self.doc.root_element().id);
        let first = if self.text(place.node).is_some() { place.node } else { *self.texts(place.node).first().unwrap_or(&place.node) };
        let r = texts.iter().skip_while(|&&n| n != first).find_map(|&n| {
            let from = if n == place.node { place.offset } else { 0 };
            self.doc.text_rects(n, from, self.text(n)?.len()).into_iter().find(|r| r.width > 0.0)
        });
        // No text: an image.
        let r = r.or_else(|| self.doc.get_client_bounding_rect(place.node))?;
        Some((r.x as f32, r.y as f32))
    }

    /// The first text on `tile`, or of a strip from `down` px below the start of that.
    pub fn first_on(&mut self, tile: usize, down: f32) -> Option<Place> {
        self.scroll_to(tile);
        let strip = self.strip.is_some();
        // A line of a strip of which more than half is above is gone past.
        let ahead = |r: &blitz_dom::BoundingRect| if strip { r.y + r.height / 2.0 > f64::from(down) } else { r.x + r.width > 0.0 };
        self.texts(self.doc.root_element().id).into_iter().find_map(|node| {
            let content = self.text(node)?;
            self.doc.text_rects(node, 0, content.len()).iter().any(|r| r.width > 0.0 && ahead(r)).then_some(())?;
            // The first letter not on an earlier tile: letters go on through the tiles in order.
            let letters: Vec<usize> = content.char_indices().map(|(i, _)| i).collect();
            let at = letters.partition_point(|&i| {
                let next = i + content[i..].chars().next().map_or(0, char::len_utf8);
                self.doc.text_rects(node, i, next).last().is_none_or(|r| !ahead(r))
            });
            Some(Place { node, offset: *letters.get(at)? })
        })
    }

    /// The CFI of a place.
    pub fn cfi_of(&self, place: Place) -> Option<String> {
        cfi::point(&self.doc, &self.base_cfi, place)
    }

    /// The box of the line at a point of a tile, if one is there.
    pub fn line_at(&mut self, tile: usize, x: f32, y: f32) -> Option<Rect> {
        self.scroll_to(tile);
        let (across, down) = self.in_chapter(tile, x, y);
        let (node, offset) = self.doc.caret_position_on_text(across, down)?;
        let content = self.text(node)?;
        let end = offset + content[offset..].chars().next().map_or(0, char::len_utf8);
        let start = if end > offset { offset } else { content[..offset].char_indices().last()?.0 };
        let r = self.doc.text_rects(node, start, end).into_iter().find(|r| r.width > 0.0)?;
        Some(Rect { x: r.x as f32, y: r.y as f32, width: r.width as f32, height: r.height as f32 })
    }

    /// Some of the text from a place on, for a bookmark.
    pub fn text_from(&self, place: Place, letters: usize) -> String {
        let rest = self.text(place.node).unwrap_or_default().get(place.offset..).unwrap_or_default();
        rest.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(letters).collect()
    }

    pub fn link_at(&self, tile: usize, x: f32, y: f32) -> Option<Link> {
        let (x, y) = self.in_chapter(tile, x, y);
        let mut node = self.doc.get_node(self.doc.hit(x, y)?.node_id);
        while let Some(n) = node {
            if let Some(href) = n.element_data().filter(|e| &*e.name.local == "a").and_then(|e| {
                e.attrs().iter().find(|a| &*a.name.local == "href").map(|a| a.value.to_string())
            }) {
                let url = self.doc.base_url().join(&href).ok()?.to_string();
                return match url_path(&url) {
                    Some(path) => Some(Link::Book(path, epub::resolve("", &url).1)),
                    None => (url.starts_with("http://") || url.starts_with("https://")).then_some(Link::Web(url)),
                };
            }
            node = n.parent.and_then(|p| self.doc.get_node(p));
        }
        None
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
            stack.extend(n.children.iter().rev());
        }
        out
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
        // As browsers have it: words of 5 letters on, 2 of them before the cut and 2 after.
        if word.chars().count() < 5 {
            return Vec::new();
        }
        let mut at = 0;
        let mut cuts: Vec<_> = hypher::hyphenate_bounded(word, language, 2, 2).map(|part| {
            at += part.len();
            at
        }).collect();
        cuts.pop();
        cuts
    }))
}
