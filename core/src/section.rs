//! One spine item laid out in columns, each a tile of a page: painting them, and mapping between
//! points, text and tiles.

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
use std::sync::Arc;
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
        Ok(Self { index, doc, width: g.tile, height: style.height, scale: style.scale, base_cfi: item.cfi.clone() })
    }

    /// How many columns the chapter takes.
    pub fn tiles(&self) -> usize {
        self.doc.tree().columns().map_or(1, |c| c.slices.len()).max(1)
    }

    fn scroll_to(&mut self, tile: usize) {
        self.doc.set_viewport_scroll(Point { x: f64::from(self.width) * tile as f64, y: 0.0 });
    }

    /// Hit tests take the chapter's coordinates; boxes come back in the tile scrolled to.
    fn in_chapter(&self, tile: usize, x: f32) -> f32 {
        x + self.width * tile as f32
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
        let (node, offset) = self.doc.caret_position_from_point(self.in_chapter(tile, x), y)?;
        Some(Place { node, offset })
    }

    /// The word at a point that is on it.
    pub fn word_at(&mut self, tile: usize, x: f32, y: f32) -> Option<(Place, Place)> {
        self.scroll_to(tile);
        let (node, offset) = self.doc.caret_position_on_text(self.in_chapter(tile, x), y)?;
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
            .filter(|r| r.width > 0.0 && r.x + r.width > 0.0 && r.x < width && r.y < height)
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

    /// The tile a CFI starts on.
    pub fn tile_of(&mut self, cfi: &str) -> Option<usize> {
        let (start, _) = self.find(cfi)?;
        self.tile_of_place(start)
    }

    pub fn tile_of_fragment(&mut self, fragment: &str) -> Option<usize> {
        let node = self.doc.get_fragment_target(fragment)?;
        self.tile_of_place(Place { node, offset: 0 })
    }

    pub fn tile_of_place(&mut self, place: Place) -> Option<usize> {
        self.scroll_to(0);
        // The text from there on: a place in collapsed white space has no box of its own.
        let texts = self.texts(self.doc.root_element().id);
        let first = if self.text(place.node).is_some() { place.node } else { *self.texts(place.node).first().unwrap_or(&place.node) };
        let x = texts.iter().skip_while(|&&n| n != first).find_map(|&n| {
            let from = if n == place.node { place.offset } else { 0 };
            self.doc.text_rects(n, from, self.text(n)?.len()).into_iter().find(|r| r.width > 0.0)
        });
        // No text: an image.
        let x = x.or_else(|| self.doc.get_client_bounding_rect(place.node))?.x;
        Some(((x.max(0.0) as f32 / self.width) as usize).min(self.tiles() - 1))
    }

    /// The first text on `tile`.
    pub fn first_on(&mut self, tile: usize) -> Option<Place> {
        self.scroll_to(tile);
        self.texts(self.doc.root_element().id).into_iter().find_map(|node| {
            let content = self.text(node)?;
            let on_page = |r: &blitz_dom::BoundingRect| r.width > 0.0 && r.x + r.width > 0.0;
            self.doc.text_rects(node, 0, content.len()).iter().any(on_page).then_some(())?;
            // The first letter not on an earlier tile: letters go on through the tiles in order.
            let letters: Vec<usize> = content.char_indices().map(|(i, _)| i).collect();
            let at = letters.partition_point(|&i| {
                let next = i + content[i..].chars().next().map_or(0, char::len_utf8);
                self.doc.text_rects(node, i, next).last().is_none_or(|r| r.x + r.width <= 0.0)
            });
            Some(Place { node, offset: *letters.get(at)? })
        })
    }

    /// A CFI for the first text on `tile`: where to come back to. None on one with only images.
    pub fn cfi_of(&mut self, tile: usize) -> Option<String> {
        let place = self.first_on(tile)?;
        cfi::point(&self.doc, &self.base_cfi, place)
    }

    /// Some of the text from a place on, for a bookmark.
    pub fn text_from(&self, place: Place, letters: usize) -> String {
        let rest = self.text(place.node).unwrap_or_default().get(place.offset..).unwrap_or_default();
        rest.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(letters).collect()
    }

    pub fn link_at(&self, tile: usize, x: f32, y: f32) -> Option<Link> {
        let mut node = self.doc.get_node(self.doc.hit(self.in_chapter(tile, x), y)?.node_id);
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
