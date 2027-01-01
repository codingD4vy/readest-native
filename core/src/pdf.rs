//! PDF books: pages painted by hayro, their text and where it is on them, contents and links.

use crate::{
    Result,
    epub::TocItem,
    formats::{self, comic::Comic},
    section::{Image, Link, Rect, each},
};
use hayro::{
    RenderCache, RenderSettings,
    hayro_interpret::{
        BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image as PdfImage, ImageDrawProps, InterpreterCache,
        InterpreterSettings, SoftMask, font::{Glyph, GlyphRun}, hayro_cmap::{BfString, WritingMode}, hold, interpret_page, util::{RectExt, TransformExt},
    },
    hayro_syntax::{
        self, DecryptionError, LoadPdfError,
        object::{self, Array, Dict, MaybeRef, Name, Object, ObjectIdentifier, Rect as PdfRect},
        page::Page,
    },
    kurbo::{self, Affine, BezPath, Point},
    render_into,
    vello_cpu::{self, Pixmap, RenderContext, color::AlphaColor},
};
use std::{cmp::Ordering, collections::{HashMap, HashSet}, fs::File, ops::Range, path::Path, sync::{Arc, atomic::{AtomicBool, AtomicU64, Ordering::Relaxed}}};
use unicode_segmentation::UnicodeSegmentation;

pub mod furniture;
pub mod model;
pub mod plans;
pub mod reflow;

/// Printed words split across lines are joined the same way for layout and speech.
pub(crate) fn continues_word(before: &str, after: &str) -> bool {
    before.ends_with(['-', '\u{ad}', '‐']) && after.trim_start().starts_with(char::is_lowercase)
}

mod layout;
mod text;
pub use hayro::kurbo::{PathEl, Point as At};
pub use text::{By, Last, Text};
/// Lines and curves on a page, and what of the window they are seen in.
pub type Shape = (Rect, BezPath);

/// Raised once nobody wants a page any more that is being painted.
pub type Stop = Arc<AtomicBool>;

/// A part of a page on white. None if it was given up.
fn drawn<'a>(page: &'a Page<'a>, cache: &RenderCache<'a>, scale: f32, part: Part, stop: Option<&Stop>) -> Option<Pixmap> {
    let mut context = RenderContext::new(part.width.max(1), part.height.max(1));
    let place = Affine::translate((-f64::from(part.x), -f64::from(part.y))) * Affine::scale(scale.into()) * page.initial_transform(true).to_kurbo();
    hold::stops_by(stop.cloned());
    render_into(page, cache, &InterpreterSettings::default(), &RenderSettings { hinting: false, ..RenderSettings::default() }, &mut context, place);
    hold::stops_by(None);
    if stop.is_some_and(|s| s.load(Relaxed)) {
        return None;
    }
    context.flush();
    let mut pixels = Pixmap::new(context.width(), context.height());
    let settings = vello_cpu::RasterizerSettings { target_init: vello_cpu::TargetInit::Clear(AlphaColor::WHITE), ..Default::default() };
    context.render_with(&mut pixels, &mut vello_cpu::Resources::default(), settings);
    Some(pixels)
}

/// Contents deeper or longer than any real ones are a loop.
const MAX_DEPTH: usize = 32;
const MAX_ENTRIES: usize = 20_000;

/// A book of pages of a fixed size: a PDF, or a comic.
pub struct Pdf {
    file: Pages,
    /// Another one for each that was opened.
    id: u64,
    pub toc: Vec<TocItem>,
}

enum Pages {
    Pdf(Box<hayro_syntax::Pdf>),
    Comic(Comic),
}

pub struct Info {
    pub title: String,
    pub authors: Vec<String>,
    pub pages: usize,
    /// The first page, small, as a PNG.
    pub cover: Option<Vec<u8>>,
}

pub fn info(path: &Path) -> Result<Info> {
    let pdf = Pdf::open(path)?;
    let text = |t: &Option<Box<[u8]>>| t.as_deref().map(text_string).unwrap_or_default().trim().to_owned();
    let Pages::Pdf(file) = &pdf.file else { return Err("This isn't a PDF".into()) };
    let about = file.metadata();
    let (width, height) = pdf.size(0);
    let page = Painter::new(&pdf).paint(0, (400.0 / width).min(600.0 / height), None, &Look::default());
    let mut cover = std::io::Cursor::new(Vec::new());
    let encoder = image::codecs::png::PngEncoder::new(&mut cover);
    let encoded = image::ImageEncoder::write_image(encoder, &page.pixels, page.width, page.height, image::ExtendedColorType::Rgba8);
    Ok(Info {
        title: text(&about.title),
        authors: Some(text(&about.author)).filter(|a| !a.is_empty()).into_iter().collect(),
        pages: pdf.pages(),
        cover: encoded.ok().map(|()| cover.into_inner()),
    })
}

impl Pdf {
    pub fn open(path: &Path) -> Result<Self> {
        static OPENED: AtomicU64 = AtomicU64::new(0);
        let id = OPENED.fetch_add(1, Relaxed);
        if formats::format(path)? == "CBZ" {
            let mut comic = Comic::open(path)?;
            return Ok(Self { toc: std::mem::take(&mut comic.toc), file: Pages::Comic(comic), id });
        }
        let cant = |e: std::io::Error| format!("Can't open {}: {e}", path.display());
        let file = File::open(path).map_err(cant)?;
        // SAFETY: the library's own copy, which nothing changes in place: it is replaced or deleted.
        let bytes = unsafe { memmap2::Mmap::map(&file) }.map_err(cant)?;
        let file = hayro_syntax::Pdf::new(Arc::new(bytes)).map_err(|e| match e {
            LoadPdfError::Decryption(DecryptionError::PasswordProtected) => "This PDF has a password, which can't be entered here yet".to_owned(),
            e => format!("Can't read this PDF: {e:?}"),
        })?;
        if file.pages().is_empty() {
            return Err("This PDF has no pages".into());
        }
        let toc = Contents::new(&file).read();
        Ok(Self { file: Pages::Pdf(Box::new(file)), toc, id })
    }

    pub fn pages(&self) -> usize {
        match &self.file {
            Pages::Pdf(file) => file.pages().len(),
            Pages::Comic(comic) => comic.pages(),
        }
    }

    /// Of a page, in points.
    pub fn size(&self, page: usize) -> (f32, f32) {
        let (width, height) = match &self.file {
            Pages::Pdf(file) => file.pages()[page].render_dimensions(),
            Pages::Comic(comic) => comic.size(page),
        };
        (width.max(1.0), height.max(1.0))
    }

    pub fn is_comic(&self) -> bool {
        matches!(self.file, Pages::Comic(_))
    }

    /// Whether its pages go from right to left, if it says so.
    pub fn rtl(&self) -> Option<bool> {
        match &self.file {
            Pages::Comic(comic) => Some(comic.rtl),
            Pages::Pdf(file) => {
                let root = file.xref().get::<Dict>(file.xref().root_id())?;
                let direction = root.get::<Dict>("ViewerPreferences")?.get::<Name>("Direction")?;
                (&*direction == b"R2L").then_some(true)
            }
        }
    }

    /// A PDF's own page.
    fn page(&self, page: usize) -> Option<(&hayro_syntax::Pdf, &Page<'_>)> {
        match &self.file {
            Pages::Pdf(file) => Some((file, &file.pages()[page])),
            Pages::Comic(_) => None,
        }
    }

    /// A part of a page on white: its width and height, and its pixels. None if it was given up.
    fn pixels<'a>(&'a self, page: usize, cache: &RenderCache<'a>, scale: f32, part: Part, stop: Option<&Stop>) -> Option<(u16, u16, Vec<u8>)> {
        match &self.file {
            Pages::Pdf(file) => {
                let painted = drawn(&file.pages()[page], cache, scale, part, stop)?;
                Some((painted.width(), painted.height(), painted.take_rgba8(vello_cpu::peniko::ImageAlphaType::AlphaPremultiplied)))
            }
            Pages::Comic(comic) => Some((part.width.max(1), part.height.max(1), comic.paint(page, scale, part))),
        }
    }

    /// What of a page is not empty margin, in points. All of an empty page.
    pub fn content(&self, page: usize) -> Rect {
        let (width, height) = self.size(page);
        let whole = Rect { x: 0.0, y: 0.0, width, height };
        let scale = LONG_EDGE / width.max(height);
        let part = Part { x: 0, y: 0, width: (width * scale) as u16, height: (height * scale) as u16 };
        let Some((_, _, small)) = self.pixels(page, &RenderCache::new(), scale, part, None) else { return whole };
        let Some([left, top, right, bottom]) = margins(&small, part.width.into(), part.height.into()) else { return whole };
        // A pixel of margin stays, and at least a quarter of the page.
        let inset = |pixels: usize| pixels.saturating_sub(2) as f32 / scale;
        let cut = |size: f32, before: usize, after: usize| {
            let (before, after) = (inset(before), inset(after));
            let ratio = if before + after > size * 0.75 { size * 0.75 / (before + after) } else { 1.0 };
            (before * ratio, size - (before + after) * ratio)
        };
        let ((x, width), (y, height)) = (cut(width, left, right), cut(height, top, bottom));
        Rect { x, y, width, height }
    }

    pub fn text(&self, page: usize) -> Text {
        self.extract_text(page, false)
    }

    fn extract_text(&self, page: usize, reflow: bool) -> Text {
        let Some((_, page)) = self.page(page) else { return Text::default() };
        let view = page.intersected_crop_box().to_kurbo();
        let mut reader = text::TextReader::new(page.initial_transform(true).to_kurbo(), view, reflow);
        let cache = InterpreterCache::new();
        let mut context = Context::new(Affine::IDENTITY, view, &cache, page.xref(), InterpreterSettings::default());
        interpret_page(page, &mut context, &mut reader);
        reader.flush();
        reader.text
    }

    /// Where a page's pictures are, in points: what is noted down as it is painted, found on its own.
    #[cfg(test)]
    fn pictures(&self, page: usize) -> Vec<kurbo::Rect> {
        let Some((_, page)) = self.page(page) else { return Vec::new() };
        let (width, height) = page.render_dimensions();
        let area = kurbo::Rect::new(0.0, 0.0, width.into(), height.into());
        let (cache, mut found) = (InterpreterCache::new(), Pictures::default());
        let mut context = Context::new(page.initial_transform(true).to_kurbo(), area, &cache, page.xref(), InterpreterSettings::default());
        interpret_page(page, &mut context, &mut found);
        found.0
    }

    /// The link at a point of a page, in points. One inside the book leads to a page's number.
    pub fn link_at(&self, page: usize, x: f32, y: f32) -> Option<Link> {
        let (file, at) = self.page(page)?;
        let transform = at.initial_transform(true).to_kurbo();
        let contents = Contents::new(file);
        at.raw().get::<Array>("Annots")?.iter::<Dict>().take(MAX_ENTRIES).find_map(|a| {
            if a.get::<Name>("Subtype")?.as_ref() != b"Link" {
                return None;
            }
            let area = transform.transform_rect_bbox(a.get::<PdfRect>("Rect")?.to_kurbo());
            if !area.contains(Point::new(x.into(), y.into())) {
                return None;
            }
            if let Some(uri) = a.get::<Dict>("A").and_then(|a| a.get::<object::String>("URI")) {
                let url = text_string(uri.as_bytes());
                return (url.starts_with("http://") || url.starts_with("https://")).then_some(Link::Web(url));
            }
            contents.page_of(&a).map(|page| Link::Book(page.to_string(), None))
        })
    }
}

/// How many bytes of decoded pictures are kept, for reports.
pub fn kept_pictures() -> usize {
    hold::bytes()
}

/// What a page's pixels are made of its own.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Look {
    /// The theme's background and text colors, in place of white and black.
    pub colors: Option<([u8; 3], [u8; 3])>,
    /// Light on dark; with `colors`, its pictures are part of that.
    pub invert: bool,
    /// In percent; 0 for as it is.
    pub contrast: f32,
}

/// A part of a page, in pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub x: i32,
    pub y: i32,
    pub width: u16,
    pub height: u16,
}

const LONG_EDGE: f32 = 1536.0;

/// How many rows and columns at the left, top, right and bottom have nothing on them: Readest's
/// imageMargins.ts, for a page that was painted small. Specks of a scan are nothing, too.
fn margins(pixels: &[u8], width: usize, height: usize) -> Option<[usize; 4]> {
    let at = |x: usize, y: usize| &pixels[(y * width + x) * 4..][..3];
    let sum = |x: usize, y: usize| at(x, y).iter().map(|v| u32::from(*v)).sum::<u32>();
    let around = |x: usize, y: usize| (y.saturating_sub(1)..=(y + 1).min(height - 1)).flat_map(move |v| (x.saturating_sub(1)..=(x + 1).min(width - 1)).map(move |u| (u, v)));
    let toned = |x: usize, y: usize| match sum(x, y) {
        0..720 => true,
        765 => false,
        // Pale, but beside pure white: the edge of a line, not of a scan's gray paper.
        _ => around(x, y).filter(|&(u, v)| sum(u, v) == 765).count() >= 3,
    };
    let dark = |x: usize, y: usize| at(x, y).iter().copied().min().unwrap_or(255);
    // Dark, or a few pixels large.
    let stroke = |x: usize, y: usize| {
        let mut group = vec![(x, y)];
        let (mut darkest, mut from, mut to, mut i) = (255, (x, y), (x, y), 0);
        while let Some(&(x, y)) = group.get(i) {
            i += 1;
            darkest = darkest.min(dark(x, y));
            (from, to) = ((from.0.min(x), from.1.min(y)), (to.0.max(x), to.1.max(y)));
            if darkest < 208 || to.0 - from.0 >= 3 || to.1 - from.1 >= 3 {
                return true;
            }
            for next in around(x, y) {
                if !group.contains(&next) && toned(next.0, next.1) {
                    group.push(next);
                }
            }
        }
        darkest <= 224 && group.iter().filter(|(x, y)| dark(*x, *y) - darkest < 16).count() >= 3
    };
    let marked = |x: usize, y: usize| sum(x, y) != 765 && toned(x, y) && stroke(x, y);
    let top = (0..height).find(|&y| (0..width).any(|x| marked(x, y)))?;
    let bottom = (0..height).find(|&y| (0..width).any(|x| marked(x, height - 1 - y)))?;
    let left = (0..width).find(|&x| (top..height - bottom).any(|y| marked(x, y)))?;
    let right = (0..width).find(|&x| (top..height - bottom).any(|y| marked(width - 1 - x, y)))?;
    Some([left, top, right, bottom])
}

/// Paints pages, and keeps what they share: fonts, letters, images.
pub struct Painter<'a> {
    pdf: &'a Pdf,
    cache: RenderCache<'a>,
    painted: usize,
    /// At how many pixels a point it painted: each has letters of its own.
    scales: Vec<u32>,
}

impl<'a> Painter<'a> {
    pub fn new(pdf: &'a Pdf) -> Self {
        Self { pdf, cache: RenderCache::new(), painted: 0, scales: Vec::new() }
    }

    /// A page at `scale` pixels a point, or a part of it.
    pub fn paint(&mut self, page: usize, scale: f32, part: Option<Part>, look: &Look) -> Image {
        self.paint_until(page, scale, part, look, None).expect("nobody stops it")
    }

    /// As above, unless it is given up meanwhile.
    pub fn paint_until(&mut self, page: usize, scale: f32, part: Option<Part>, look: &Look, stop: Option<&Stop>) -> Option<Image> {
        // The cache only grows, by a page's fonts and by letters of each size that a zoom went through.
        const SCALES: usize = 8;
        self.painted += 1;
        if !self.scales.contains(&scale.to_bits()) {
            self.scales.push(scale.to_bits());
        }
        if self.painted % 100 == 0 || self.scales.len() > SCALES {
            self.cache = RenderCache::new();
            self.scales = vec![scale.to_bits()];
        }
        let (width, height) = self.pdf.size(page);
        let scale = if part.is_some() { scale } else { scale.min(8192.0 / width.max(height)) };
        let part = part.unwrap_or(Part { x: 0, y: 0, width: (width * scale) as u16, height: (height * scale) as u16 });
        // A page zoomed far in comes in parts, and each has all of its pictures: a scan is a large one.
        let of_page = f32::from(part.width) * f32::from(part.height) / (width * height * scale * scale);
        let far_in = of_page < 0.5;
        hold::keeps(far_in.then_some(self.pdf.id));
        if !far_in && hold::bytes() > 0 {
            hold::let_go();
        }
        let marks = look.colors.is_some() && !look.invert;
        if marks {
            hold::notes_pictures();
        }
        let painted = self.pdf.pixels(page, &self.cache, scale, part, stop);
        hold::keeps(None);
        let on_it = if marks { hold::pictures() } else { Vec::new() };
        let (across, down, mut pixels) = painted?;
        if let Some((paper, ink)) = look.colors {
            let width = usize::from(across);
            // Photos stay as they are; a picture as large as half the page is a scan of it.
            let to = f64::from(scale);
            let on_it: Vec<_> = on_it.into_iter().map(|r| (r + kurbo::Vec2::new(part.x.into(), part.y.into())).scale_from_origin(1.0 / to)).collect();
            let keep = kept(&on_it, scale, self.pdf.size(page), part);
            let rows = |r: &[usize; 4]| { let [x0, y0, x1, y1] = *r; (y0..y1).map(move |y| (y * width + x0) * 4..(y * width + x1) * 4) };
            let photos: Vec<Vec<u8>> = keep.iter().map(|r| rows(r).flat_map(|row| pixels[row].to_vec()).collect()).collect();
            recolor(&mut pixels, paper, ink);
            for (r, photo) in keep.iter().zip(&photos) {
                for (row, was) in rows(r).zip(photo.chunks((r[2] - r[0]) * 4)) {
                    pixels[row].copy_from_slice(was);
                }
            }
        } else if look.invert {
            crate::tint::invert_page(&mut pixels);
        }
        if look.contrast > 0.0 && look.contrast != 100.0 {
            // As CSS has it: away from the middle gray.
            let table: Vec<u8> = (0..256).map(|v| ((v as f32 - 127.5) * look.contrast / 100.0 + 127.5).clamp(0.0, 255.0) as u8).collect();
            pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|p| (0..3).for_each(|i| p[i] = table[usize::from(p[i])]));
        }
        Some(Image { width: across.into(), height: down.into(), opaque: true, pixels })
    }
}

impl Drop for Painter<'_> {
    fn drop(&mut self) {
        hold::let_go();
    }
}

/// Takes the paper out of a page, so that what is marked goes under the letters and they stay as
/// dark as they are, as with Readest's blending. On its paper the page is what it was.
pub fn take_out_paper(image: &mut Image, paper: [u8; 3]) {
    // How much of a color there must be at least for it to come out as it is on this paper.
    let least: [[u8; 256]; 3] = std::array::from_fn(|c| {
        let p = usize::from(paper[c]);
        std::array::from_fn(|v| match v.cmp(&p) {
            Ordering::Less => ((p - v) * 255).div_ceil(p) as u8,
            Ordering::Equal => 0,
            Ordering::Greater => ((v - p) * 255).div_ceil(255 - p) as u8,
        })
    });
    each(&mut image.pixels, |p| {
        let a = (0..3).map(|c| least[c][usize::from(p[c])]).max().unwrap_or(255);
        let [r, g, b] = std::array::from_fn(|c| {
            let under = (u32::from(paper[c]) * u32::from(255 - a) + 127) / 255;
            p[c].saturating_sub(under as u8).min(a)
        });
        [r, g, b, a]
    });
    image.opaque = false;
}

/// As Readest does it: how light each pixel is becomes a place between the ink and the paper,
/// and what color it has stays.
fn recolor(pixels: &mut [u8], paper: [u8; 3], ink: [u8; 3]) {
    let ramp: Vec<[i32; 3]> = (0..256).map(|l| {
        std::array::from_fn(|c| i32::from(ink[c]) + (i32::from(paper[c]) - i32::from(ink[c])) * l / 255)
    }).collect();
    each(pixels, |[r, g, b, a]| {
        let was = [r, g, b].map(i32::from);
        let light = (was[0] * 2126 + was[1] * 7152 + was[2] * 722) / 10_000;
        let to = ramp[light as usize];
        let [r, g, b] = std::array::from_fn(|c| (to[c] + was[c] - light).clamp(0, 255) as u8);
        [r, g, b, a]
    });
}

/// Notes down where a page's pictures are.
#[cfg(test)]
#[derive(Default)]
struct Pictures(Vec<kurbo::Rect>);

#[cfg(test)]
impl<'a> Device<'a> for Pictures {
    fn draw_image(&mut self, image: PdfImage<'a, '_>, props: ImageDrawProps<'a>) {
        // A stencil is ink, and takes the ink's color.
        if let PdfImage::Raster(image) = image {
            self.0.push(props.transform.transform_rect_bbox(kurbo::Rect::new(0.0, 0.0, image.width().into(), image.height().into())));
        }
    }
    fn draw_glyph_run(&mut self, _: &GlyphRun<'_, 'a>, _: DrawProps<'a>, _: &DrawMode) {}
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// The pictures that keep their colors, in whole pixels: left, top, right, bottom. Those that meet
/// edge to edge are one, or a line of paper would show between them (Readest's pdf.js).
fn kept(pictures: &[kurbo::Rect], scale: f32, (width, height): (f32, f32), part: Part) -> Vec<[usize; 4]> {
    let page = f64::from(width * height * scale * scale);
    let mut all: Vec<[f64; 4]> = pictures.iter().map(|r| [r.x0, r.y0, r.x1, r.y1].map(|v| v * f64::from(scale)))
        .filter(|r| (r[2] - r[0]) * (r[3] - r[1]) < 0.5 * page)
        .collect();
    let near = |a: f64, b: f64| (a - b).abs() < 0.5;
    'again: loop {
        for i in 0..all.len() {
            for j in 0..all.len() {
                let (a, b) = (all[i], all[j]);
                let stacked = near(a[0], b[0]) && near(a[2], b[2]) && a[1] <= b[3] + 0.5 && b[1] <= a[3] + 0.5;
                let beside = near(a[1], b[1]) && near(a[3], b[3]) && a[0] <= b[2] + 0.5 && b[0] <= a[2] + 0.5;
                if i != j && (stacked || beside) {
                    all[i] = [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])];
                    all.swap_remove(j);
                    continue 'again;
                }
            }
        }
        break;
    }
    let (width, height) = (usize::from(part.width), usize::from(part.height));
    for r in &mut all {
        for (v, by) in r.iter_mut().zip([part.x, part.y, part.x, part.y]) {
            *v -= f64::from(by);
        }
    }
    // Inward: a pixel on the edge is part paper.
    let whole = |v: f64, most: usize| v.clamp(0.0, most as f64) as usize;
    all.iter().map(|r| [whole(r[0].ceil(), width), whole(r[1].ceil(), height), whole(r[2].floor(), width), whole(r[3].floor(), height)])
        .filter(|r| r[2] > r[0] && r[3] > r[1])
        .collect()
}

/// Finds which page something in the document leads to.
struct Contents<'a> {
    file: &'a hayro_syntax::Pdf,
    root: Dict<'a>,
    pages: HashMap<ObjectIdentifier, usize>,
}

impl<'a> Contents<'a> {
    fn new(file: &'a hayro_syntax::Pdf) -> Self {
        let pages = file.pages().iter().enumerate().filter_map(|(i, p): (usize, &Page)| Some((p.raw().obj_id()?, i))).collect();
        Self { root: file.xref().get(file.xref().root_id()).unwrap_or_default(), file, pages }
    }

    fn read(&self) -> Vec<TocItem> {
        let mut out = Vec::new();
        if let Some(outline) = self.root.get::<Dict>("Outlines") {
            self.items(&outline, 0, &mut out);
        }
        out
    }

    fn items(&self, parent: &Dict<'a>, depth: usize, out: &mut Vec<TocItem>) {
        let mut next = parent.get::<Dict>("First");
        while let Some(item) = next.filter(|_| depth < MAX_DEPTH && out.len() < MAX_ENTRIES) {
            let label = item.get::<object::String>("Title").map(|t| outline_label(t.as_bytes())).unwrap_or_default();
            let page = self.page_of(&item);
            if let (Some(section), false) = (page, label.is_empty()) {
                out.push(TocItem { label, section, fragment: None, depth });
            }
            self.items(&item, depth + 1, out);
            next = item.get("Next");
        }
    }

    /// The page an outline item or link leads to, by its destination or its action's.
    fn page_of(&self, item: &Dict<'a>) -> Option<usize> {
        let destination = item.get::<Object>("Dest").or_else(|| item.get::<Dict>("A")?.get::<Object>("D"))?;
        self.page_at(destination, 0)
    }

    fn page_at(&self, destination: Object<'a>, depth: usize) -> Option<usize> {
        if depth > 4 {
            return None;
        }
        match destination {
            Object::Array(place) => match place.raw_iter().next()? {
                MaybeRef::Ref(page) => self.pages.get(&ObjectIdentifier::from(page)).copied(),
                MaybeRef::NotRef(number) => usize::try_from(number.into_i32()?).ok().filter(|&i| i < self.file.pages().len()),
            },
            // A named one: its name is in an old table or a newer tree.
            Object::Name(name) => self.page_at(self.root.get::<Dict>("Dests")?.get::<Object>(&*name)?, depth + 1),
            Object::String(name) => {
                let tree = self.root.get::<Dict>("Names")?.get::<Dict>("Dests")?;
                self.page_at(self.named(&tree, name.as_bytes(), 0)?, depth + 1)
            }
            Object::Dict(d) => self.page_at(d.get::<Object>("D")?, depth + 1),
            _ => None,
        }
    }

    fn named(&self, node: &Dict<'a>, name: &[u8], depth: usize) -> Option<Object<'a>> {
        if depth > MAX_DEPTH {
            return None;
        }
        if let Some(names) = node.get::<Array>("Names") {
            let mut pairs = names.flex_iter();
            while let Some(key) = pairs.next::<object::String>() {
                let value = pairs.next::<Object>()?;
                if key.as_bytes() == name {
                    return Some(value);
                }
            }
        }
        node.get::<Array>("Kids")?.iter::<Dict>().find_map(|kid| {
            // Each kid says the first and last name in it.
            let mut ends = kid.get::<Array>("Limits").into_iter().flat_map(|l| l.iter::<object::String>().collect::<Vec<_>>());
            let within = ends.next().is_none_or(|first| first.as_bytes() <= name) && ends.next().is_none_or(|last| name <= last.as_bytes());
            within.then(|| self.named(&kid, name, depth + 1)).flatten()
        })
    }
}


// Some PDF producers pad bookmark titles with NULs. Decode first so the
// zero bytes in a UTF-16 character are never mistaken for padding.
fn outline_label(bytes: &[u8]) -> String {
    text_string(bytes).trim_end_matches('\0').split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Text in a PDF's own encoding or, where it says so, UTF-16 or UTF-8.
fn text_string(bytes: &[u8]) -> String {
    const HIGH: [char; 33] = [
        '•', '†', '‡', '…', '—', '–', 'ƒ', '⁄', '‹', '›', '−', '‰', '„', '“', '”', '‘', '’', '‚', '™', 'ﬁ', 'ﬂ', 'Ł', 'Œ', 'Š', 'Ÿ', 'Ž',
        'ı', 'ł', 'œ', 'š', 'ž', '\u{fffd}', '€',
    ];
    match bytes {
        [0xFE, 0xFF, ..] | [0xFF, 0xFE, ..] | [0xEF, 0xBB, 0xBF, ..] => crate::epub::decode(bytes),
        _ => bytes.iter().map(|&b| match b {
            0x80..=0xA0 => HIGH[usize::from(b - 0x80)],
            b => b.into(),
        }).collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn padded_outline_titles_keep_their_decoded_characters() {
        assert_eq!(outline_label(b"1.2  Theories\0\0"), "1.2 Theories");
        assert_eq!(outline_label(b"\xfe\xff\x00A\x03\xb8\x01\x00\0\0"), "AθĀ");
        assert!(outline_label(b"\0\0").is_empty());
    }

    #[test]
    fn pictures_are_noted_as_a_page_is_painted_and_nobody_needs_to_finish_it() {
        let pdf = Pdf::open(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sample-paper.pdf"))).unwrap();
        let mut found = 0;
        for page in 0..pdf.pages() {
            let ((width, height), scale) = (pdf.size(page), 1.5);
            let part = Part { x: 0, y: 0, width: (width * scale) as u16, height: (height * scale) as u16 };
            hold::notes_pictures();
            pdf.pixels(page, &RenderCache::new(), scale, part, None).unwrap();
            let noted = hold::pictures();
            let alone = pdf.pictures(page);
            assert_eq!(noted.len(), alone.len(), "page {page}");
            for (a, b) in noted.iter().zip(&alone) {
                let b = b.scale_from_origin(scale.into());
                assert!((a.x0 - b.x0).abs() + (a.y0 - b.y0).abs() + (a.x1 - b.x1).abs() + (a.y1 - b.y1).abs() < 0.1, "{a:?} {b:?}");
            }
            found += noted.len();
        }
        assert!(found > 0 || pdf.pages() < 5, "the paper has figures");
        let stop = Stop::new(AtomicBool::new(true));
        assert!(Painter::new(&pdf).paint_until(0, 1.0, None, &Look::default(), Some(&stop)).is_none());
        assert!(Painter::new(&pdf).paint_until(0, 1.0, None, &Look::default(), Some(&Stop::default())).is_some());
    }

    #[test]
    fn a_page_without_its_paper_is_the_same_on_it() {
        for paper in [[255; 3], [0x22; 3], [0; 3], [0xf0, 0xe0, 0xc8]] {
            let colors: Vec<[u8; 4]> = (0..=255u8).step_by(5).flat_map(|r| [0, 90, 255].map(|g| [r, g, 255 - r, 255])).chain([[paper[0], paper[1], paper[2], 255]]).collect();
            let mut image = Image { width: colors.len() as u32, height: 1, opaque: true, pixels: colors.concat() };
            take_out_paper(&mut image, paper);
            for (now, was) in image.pixels.chunks(4).zip(&colors) {
                for c in 0..3 {
                    let on_paper = i32::from(now[c]) + (i32::from(paper[c]) * i32::from(255 - now[3]) + 127) / 255;
                    assert!((on_paper - i32::from(was[c])).abs() <= 1, "{was:?} on {paper:?} is {on_paper} in {c}");
                }
            }
            assert_eq!(image.pixels.last(), Some(&0), "the paper itself is clear");
        }
    }

    #[test]
    fn each_pixel_is_changed() {
        // Paper with a letter's edge now and then, and an end that isn't a whole eight.
        let page: Vec<[u8; 4]> = (0..107u8).map(|i| if i % 37 < 4 { [i, 1, 2, 255] } else { [i / 50; 4] }).collect();
        let change = |[r, g, b, a]: [u8; 4]| [b, g ^ 9, r.wrapping_mul(3), a / 2];
        let mut pixels = page.concat();
        each(&mut pixels, change);
        assert_eq!(pixels, page.into_iter().map(change).collect::<Vec<_>>().concat());
    }
}
