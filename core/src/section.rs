//! One spine item laid out in pages: painting, and mapping between points, text and pages.

use crate::{
    Result,
    cfi::{self, Place},
    epub::{self, Book},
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

#[derive(Clone, Debug, PartialEq)]
pub struct PageStyle {
    /// The page area in CSS px, and device pixels per CSS px.
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    /// Columns side by side: 2 is an open book.
    pub columns: usize,
    pub margin: f32,
    pub gap: f32,
    pub font_size: f32,
    pub line_height: f32,
    pub justify: bool,
    pub dark: bool,
    /// Text and link colors, `#rrggbb`. Text's overrides the book's when `dark`.
    pub text: String,
    pub link: String,
}

/// Pixels of a page, premultiplied RGBA. Clear where nothing is printed, so that highlights go
/// under the text; `opaque` when the book paints the whole page, and they must go over it.
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub opaque: bool,
    pub pixels: Vec<u8>,
}

/// In the page area, CSS px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

pub enum Link {
    /// Inside the book: a path in the zip, and a fragment.
    Book(String, Option<String>),
    Web(String),
}

/// Serves a book's own files. Anything else a page asks for is refused: a book makes no requests.
struct Files(Arc<Book>);

const ORIGIN: &str = "epub://book/";

fn url_path(url: &str) -> Option<String> {
    Some(epub::resolve("", url.strip_prefix(ORIGIN)?.split(['?', '#']).next()?).0)
}

impl NetProvider for Files {
    fn fetch(&self, _doc: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        match url_path(&url).ok_or_else(|| "blocked".to_owned()).and_then(|p| self.0.read(&p)) {
            Ok(bytes) => handler.bytes(url, bytes.into()),
            Err(e) => handler.error(url, e),
        }
    }
}

pub struct Section {
    pub index: usize,
    doc: HtmlDocument,
    style: PageStyle,
    base_cfi: String,
}

impl Section {
    pub fn load(book: &Arc<Book>, index: usize, style: &PageStyle, fonts: &FontContext) -> Result<Self> {
        let item = book.spine.get(index).ok_or("No such chapter")?;
        let source = epub::decode(&book.read(&item.path)?);
        let s = style;
        let config = DocumentConfig {
            viewport: Some(Viewport::new(
                (s.width * s.scale).round() as u32,
                (s.height * s.scale).round() as u32,
                s.scale,
                if s.dark { ColorScheme::Dark } else { ColorScheme::Light },
            )),
            base_url: Some(format!("{ORIGIN}{}", item.path)),
            net_provider: Some(Arc::new(Files(book.clone()))),
            font_ctx: Some(fonts.clone()),
            style_threading: StyleThreading::Sequential,
            ..DocumentConfig::default()
        };
        let mut doc = if item.xhtml {
            HtmlDocument::from_xml(&source, config)
        } else {
            HtmlDocument::from_html(&source, config)
        };
        doc.add_user_agent_stylesheet(blitz_dom::UserAgentStylesheet::parse(&css(style)));
        // Stylesheets ask for more of them (@import), fonts and images as they load.
        for _ in 0..8 {
            doc.resolve(0.0);
            if !doc.has_pending_critical_resources() && !doc.has_changes() {
                break;
            }
        }
        Ok(Self { index, doc, style: style.clone(), base_cfi: item.cfi.clone() })
    }

    pub fn pages(&self) -> usize {
        let columns = self.doc.tree().columns().map_or(1, |c| c.slices.len());
        columns.div_ceil(self.style.columns).max(1)
    }

    fn scroll_to(&mut self, page: usize) {
        self.doc.set_viewport_scroll(Point { x: f64::from(self.style.width) * page as f64, y: 0.0 });
    }

    /// Hit tests take the chapter's coordinates; boxes come back in the page scrolled to.
    fn in_chapter(&self, page: usize, x: f32) -> f32 {
        x + self.style.width * page as f32
    }

    pub fn paint(&mut self, page: usize) -> Image {
        self.scroll_to(page);
        let size = |v: f32| (v * self.style.scale).round() as u32;
        let (width, height) = (size(self.style.width), size(self.style.height));
        let mut pixels = Vec::new();
        VelloCpuImageRenderer::new(width, height).render_to_vec(
            |scene| {
                blitz_paint::paint_scene(scene, &mut self.doc, f64::from(self.style.scale), width, height, 0, 0);
            },
            &mut pixels,
        );
        Image { width, height, opaque: pixels.get(3) == Some(&255), pixels }
    }

    /// The text nearest a point on `page`.
    pub fn place_at(&self, page: usize, x: f32, y: f32) -> Option<Place> {
        let (node, offset) = self.doc.caret_position_from_point(self.in_chapter(page, x), y)?;
        Some(Place { node, offset })
    }

    /// The word at a point that is on it.
    pub fn word_at(&mut self, page: usize, x: f32, y: f32) -> Option<(Place, Place)> {
        self.scroll_to(page);
        let (node, offset) = self.doc.caret_position_on_text(self.in_chapter(page, x), y)?;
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

    /// Where a range is on `page`, a box for each line.
    pub fn rects(&mut self, page: usize, start: Place, end: Place) -> Vec<Rect> {
        self.scroll_to(page);
        let (width, height) = (self.style.width, self.style.height);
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

    /// The page a CFI starts on.
    pub fn page_of(&mut self, cfi: &str) -> Option<usize> {
        let (start, _) = self.find(cfi)?;
        self.page_of_place(start)
    }

    pub fn page_of_fragment(&mut self, fragment: &str) -> Option<usize> {
        let node = self.doc.get_fragment_target(fragment)?;
        self.page_of_place(Place { node, offset: 0 })
    }

    fn page_of_place(&mut self, place: Place) -> Option<usize> {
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
        Some(((x.max(0.0) as f32 / self.style.width) as usize).min(self.pages() - 1))
    }

    /// A CFI for the first text on `page`: where to come back to.
    pub fn page_cfi(&mut self, page: usize) -> Option<String> {
        self.scroll_to(page);
        let place = self.texts(self.doc.root_element().id).into_iter().find_map(|node| {
            let content = self.text(node)?;
            let on_page = |r: &blitz_dom::BoundingRect| r.width > 0.0 && r.x + r.width > 0.0;
            self.doc.text_rects(node, 0, content.len()).iter().any(on_page).then_some(())?;
            // The first letter not on an earlier page: letters go on through the pages in order.
            let letters: Vec<usize> = content.char_indices().map(|(i, _)| i).collect();
            let at = letters.partition_point(|&i| {
                let next = i + content[i..].chars().next().map_or(0, char::len_utf8);
                self.doc.text_rects(node, i, next).last().is_none_or(|r| r.x + r.width <= 0.0)
            });
            Some(Place { node, offset: *letters.get(at)? })
        })?;
        cfi::point(&self.doc, &self.base_cfi, place)
    }

    pub fn link_at(&self, page: usize, x: f32, y: f32) -> Option<Link> {
        let mut node = self.doc.get_node(self.doc.hit(self.in_chapter(page, x), y)?.node_id);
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

/// How pages are cut, over whatever the book says; and defaults under it.
fn css(s: &PageStyle) -> String {
    let width = s.width / s.columns as f32 - s.gap;
    let height = s.height - 2.0 * s.margin;
    let (margin, half, gap) = (s.margin, s.gap / 2.0, s.gap);
    let align = if s.justify { "justify" } else { "start" };
    let colors = if s.dark {
        let text = &s.text;
        format!(
            "html {{ background: transparent !important; color: {text} !important; }}
            body, body * {{ background-color: transparent !important; color: inherit !important; }}"
        )
    } else {
        String::new()
    };
    format!(
        "html {{ margin: 0 !important; border: 0 !important; box-sizing: content-box !important;
            width: {width}px !important; min-width: 0 !important; max-width: none !important;
            height: {height}px !important; min-height: 0 !important; max-height: none !important;
            padding: {margin}px {half}px !important; overflow: hidden !important;
            column-width: {width}px !important; column-gap: {gap}px !important; column-fill: auto !important;
            color: {text}; font-family: serif; font-size: {size}px;
            line-height: {line}; orphans: 2; widows: 2; }}
        body {{ margin: 0 !important; padding: 0 !important; width: auto !important; max-width: none !important;
            height: auto !important; }}
        {colors}
        p, li, blockquote, dd {{ text-align: {align}; }}
        a:any-link {{ color: {link} !important; text-decoration: none; }}
        img, svg, video {{ max-width: 100% !important; max-height: {height}px !important; object-fit: contain; }}
        pre {{ white-space: pre-wrap !important; }}",
        text = s.text,
        link = s.link,
        size = s.font_size,
        line = s.line_height,
    )
}
