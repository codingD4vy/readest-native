//! A piece of HTML that is no book's: laid out in a strip and painted once, and where its links are.

use crate::{dom::Dom, section::{Image, Rect}};
use anyrender::ImageRenderer;
use anyrender_vello_cpu::VelloCpuImageRenderer;
use blitz_dom::{DocumentConfig, FontContext, Point, StyleThreading};
use blitz_html::HtmlDocument;
use blitz_traits::{net::{NetHandler, NetProvider, Request}, shell::{ColorScheme, Viewport}};
use std::sync::Arc;

/// Gives the files a sheet asks for by name.
pub type Files = Arc<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;

const ORIGIN: &str = "sheet://own/";
/// How high a part is, and all of them at most, in CSS px.
pub const PART: f32 = 1000.0;
const MOST: f32 = 30_000.0;

struct Own(Files);

impl NetProvider for Own {
    fn fetch(&self, _doc: usize, request: Request, handler: Box<dyn NetHandler>) {
        let url = request.url.to_string();
        let found = if url.starts_with("data:") {
            data_url::DataUrl::process(&url).ok().and_then(|d| Some(d.decode_to_vec().ok()?.0))
        } else {
            // Anything on the web is left out.
            url.strip_prefix(ORIGIN).and_then(|path| (self.0)(&percent_encoding::percent_decode_str(path).decode_utf8_lossy()))
        };
        match found {
            Some(bytes) => handler.bytes(url, bytes.into()),
            None => handler.error(url, "not there".into()),
        }
    }
}

pub struct Sheet {
    pub width: f32,
    pub height: f32,
    /// One below the other, each `PART` high but the last.
    pub parts: Vec<Image>,
    pub links: Vec<(Rect, String)>,
    /// How wide what is on it is.
    pub fit: f32,
    /// How far down its fourth line ends.
    pub fold: f32,
}

/// Markdown as HTML, with what HTML is in it.
pub fn markdown(text: &str) -> String {
    let options = pulldown_cmark::Options::ENABLE_STRIKETHROUGH | pulldown_cmark::Options::ENABLE_TABLES | pulldown_cmark::Options::ENABLE_TASKLISTS;
    let mut out = String::new();
    // A line's end is one, as in what is typed.
    let parts = pulldown_cmark::Parser::new_ext(text, options).map(|e| if e == pulldown_cmark::Event::SoftBreak { pulldown_cmark::Event::HardBreak } else { e });
    pulldown_cmark::html::push_html(&mut out, parts);
    out
}

/// `html` as wide as `width` CSS px, painted at `scale`.
pub fn sheet(html: &str, width: f32, scale: f32, dark: bool, fonts: &FontContext, files: Files) -> Sheet {
    sheet_of("", html, width, scale, dark, fonts, files)
}

/// The same of something at `path`, which its links start from.
pub fn sheet_of(path: &str, html: &str, width: f32, scale: f32, dark: bool, fonts: &FontContext, files: Files) -> Sheet {
    let size = |v: f32| (v * scale).round() as u32;
    let config = DocumentConfig {
        viewport: Some(Viewport::new(size(width), size(PART), scale, if dark { ColorScheme::Dark } else { ColorScheme::Light })),
        base_url: Some(format!("{ORIGIN}{path}")),
        net_provider: Some(Arc::new(Own(files))),
        font_ctx: Some(fonts.clone()),
        style_threading: StyleThreading::Sequential,
        ..DocumentConfig::default()
    };
    let mut doc = HtmlDocument::from_html(html, config);
    for _ in 0..8 {
        doc.resolve(0.0);
        if !doc.has_pending_critical_resources() && !doc.has_changes() {
            break;
        }
    }
    if dark && lift(&mut doc) {
        doc.resolve(0.0);
    }
    let height = doc.root_element().final_layout().size.height.clamp(1.0, MOST).ceil();
    let rect = |r: blitz_dom::BoundingRect| Rect { x: r.x as f32, y: r.y as f32, width: r.width as f32, height: r.height as f32 };
    let dom = Dom(&doc);
    let links = dom.links(doc.root_element().id).into_iter().flat_map(|a| {
        let to = dom.attr(a, "href").unwrap_or_default().to_owned();
        let texts = dom.texts(a).into_iter().flat_map(|(n, text)| doc.text_rects(n, 0, text.len())).map(rect);
        let pictures = dom.inside(a).into_iter().filter(|&n| dom.is(n, &["img", "svg"])).filter_map(|n| doc.get_client_bounding_rect(n)).map(rect);
        texts.chain(pictures).filter(|r| r.width > 0.0).map(|r| (r, to.clone())).collect::<Vec<_>>()
    }).collect();
    let body = dom.children(doc.root_element().id).find(|&n| dom.tag(n) == "body");
    let fit = body.into_iter().flat_map(|b| dom.children(b)).filter_map(|n| doc.get_client_bounding_rect(n)).map(|r| (r.x + r.width) as f32).fold(0.0, f32::max);
    let mut lines: Vec<f32> = Vec::new();
    for (n, text) in dom.texts(doc.root_element().id) {
        for r in doc.text_rects(n, 0, text.len()).into_iter().map(rect).filter(|r| r.width > 0.0) {
            if lines.last().is_none_or(|&l| r.y + r.height / 2.0 > l) {
                lines.push(r.y + r.height);
            }
        }
        if lines.len() > 4 {
            break;
        }
    }
    let fold = if lines.len() > 4 { lines[3] } else { height };
    let mut parts = Vec::new();
    while (parts.len() as f32) * PART < height {
        let top = parts.len() as f32 * PART;
        let (w, h) = (size(width), size((height - top).min(PART)).max(1));
        doc.set_viewport_scroll(Point { x: 0.0, y: f64::from(top) });
        let mut pixels = Vec::new();
        VelloCpuImageRenderer::new(w, h).render_to_vec(|scene| blitz_paint::paint_scene(scene, &mut doc, f64::from(scale), w, h, 0, 0), &mut pixels);
        parts.push(Image { width: w, height: h, opaque: false, pixels });
    }
    Sheet { width, height, parts, links, fit, fold }
}

/// Dark text that isn't on a light box of its own gets as light as it was dark, as in Readest's `liftDarkTextColors`.
fn lift(doc: &mut HtmlDocument) -> bool {
    let (mut found, mut stack) = (Vec::new(), vec![(doc.root_element().id, false)]);
    let dom = Dom(doc);
    let bytes = |c: style::color::AbsoluteColor| {
        let c = c.to_color_space(style::color::ColorSpace::Srgb);
        (c.raw_components().map(|v| (v * 255.0).clamp(0.0, 255.0)), c.alpha)
    };
    let bright = |c: [f32; 4]| c[0] * 0.299 + c[1] * 0.587 + c[2] * 0.114;
    while let Some((n, on_light)) = stack.pop() {
        let mut here = on_light;
        if let Some(s) = doc.get_node(n).and_then(|n| n.primary_styles()) {
            let own = s.get_inherited_text().color;
            let (paper, alpha) = bytes(s.get_background().background_color.resolve_to_absolute(&own));
            if alpha > 0.5 {
                here = bright(paper) >= 128.0;
            }
            let (ink, _) = bytes(own);
            if !here && bright(ink) < 128.0 {
                let by = (255.0 - 2.0 * bright(ink)).round();
                found.push((n, [ink[0], ink[1], ink[2]].map(|c| (c + by).min(255.0) as u8)));
            }
        }
        stack.extend(dom.children(n).map(|c| (c, here)));
    }
    let any = !found.is_empty();
    for (n, [r, g, b]) in found {
        let style = format!("{};color:rgb({r},{g},{b}) !important", Dom(doc).attr(n, "style").unwrap_or_default());
        crate::dom::set(doc, n, "style", &style);
    }
    any
}

/// Text for between tags.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}
