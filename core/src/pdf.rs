//! PDF books: pages painted by hayro, their text and where it is on them, contents and links.

use crate::{
    Result,
    epub::TocItem,
    formats::{self, comic::Comic},
    section::{Image, Link, Rect},
};
use hayro::{
    RenderCache, RenderSettings,
    hayro_interpret::{
        BlendMode, ClipPath, Context, Device, DrawMode, DrawProps, Image as PdfImage, ImageDrawProps, InterpreterCache,
        InterpreterSettings, SoftMask, font::{Glyph, GlyphRun}, hayro_cmap::BfString, interpret_page, util::{RectExt, TransformExt},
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
use std::{cmp::Ordering, collections::HashMap, fs::File, ops::Range, path::Path, sync::Arc};
use unicode_segmentation::UnicodeSegmentation;

/// A part of a page on white.
fn drawn<'a>(page: &'a Page<'a>, cache: &RenderCache<'a>, scale: f32, part: Part) -> Pixmap {
    let mut context = RenderContext::new(part.width.max(1), part.height.max(1));
    let place = Affine::translate((-f64::from(part.x), -f64::from(part.y))) * Affine::scale(scale.into()) * page.initial_transform(true).to_kurbo();
    render_into(page, cache, &InterpreterSettings::default(), &RenderSettings { hinting: false, ..RenderSettings::default() }, &mut context, place);
    context.flush();
    let mut pixels = Pixmap::new(context.width(), context.height());
    let settings = vello_cpu::RasterizerSettings { target_init: vello_cpu::TargetInit::Clear(AlphaColor::WHITE), ..Default::default() };
    context.render_with(&mut pixels, &mut vello_cpu::Resources::default(), settings);
    pixels
}

/// Contents deeper or longer than any real ones are a loop.
const MAX_DEPTH: usize = 32;
const MAX_ENTRIES: usize = 20_000;

/// A book of pages of a fixed size: a PDF, or a comic.
pub struct Pdf {
    file: Pages,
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
        if formats::format(path)? == "CBZ" {
            let mut comic = Comic::open(path)?;
            return Ok(Self { toc: std::mem::take(&mut comic.toc), file: Pages::Comic(comic) });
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
        Ok(Self { file: Pages::Pdf(Box::new(file)), toc })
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

    /// A part of a page on white: its width and height, and its pixels.
    fn pixels<'a>(&'a self, page: usize, cache: &RenderCache<'a>, scale: f32, part: Part) -> (u16, u16, Vec<u8>) {
        match &self.file {
            Pages::Pdf(file) => {
                let painted = drawn(&file.pages()[page], cache, scale, part);
                (painted.width(), painted.height(), painted.data_as_u8_slice().to_vec())
            }
            Pages::Comic(comic) => (part.width.max(1), part.height.max(1), comic.paint(page, scale, part)),
        }
    }

    /// What of a page is not empty margin, in points. All of an empty page.
    pub fn content(&self, page: usize) -> Rect {
        let (width, height) = self.size(page);
        let whole = Rect { x: 0.0, y: 0.0, width, height };
        let scale = LONG_EDGE / width.max(height);
        let part = Part { x: 0, y: 0, width: (width * scale) as u16, height: (height * scale) as u16 };
        let small = self.pixels(page, &RenderCache::new(), scale, part).2;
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
        let Some((_, page)) = self.page(page) else { return Text::default() };
        let (width, height) = page.render_dimensions();
        let mut reader = TextReader::default();
        let area = kurbo::Rect::new(0.0, 0.0, width.into(), height.into());
        let cache = InterpreterCache::new();
        let mut context = Context::new(page.initial_transform(true).to_kurbo(), area, &cache, page.xref(), InterpreterSettings::default());
        interpret_page(page, &mut context, &mut reader);
        reader.text
    }

    /// Where a page's pictures are, in points.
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
}

impl<'a> Painter<'a> {
    pub fn new(pdf: &'a Pdf) -> Self {
        Self { pdf, cache: RenderCache::new(), painted: 0 }
    }

    /// A page at `scale` pixels a point, or a part of it.
    pub fn paint(&mut self, page: usize, scale: f32, part: Option<Part>, look: &Look) -> Image {
        // The cache only grows.
        self.painted += 1;
        if self.painted % 100 == 0 {
            self.cache = RenderCache::new();
        }
        let (width, height) = self.pdf.size(page);
        let scale = if part.is_some() { scale } else { scale.min(8192.0 / width.max(height)) };
        let part = part.unwrap_or(Part { x: 0, y: 0, width: (width * scale) as u16, height: (height * scale) as u16 });
        let (across, down, mut pixels) = self.pdf.pixels(page, &self.cache, scale, part);
        if let Some((paper, ink)) = look.colors {
            let width = usize::from(across);
            // Photos stay as they are; a picture as large as half the page is a scan of it.
            let keep = if look.invert { Vec::new() } else { kept(&self.pdf.pictures(page), scale, self.pdf.size(page), part) };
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
        Image { width: across.into(), height: down.into(), opaque: true, pixels }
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
    for p in image.pixels.as_chunks_mut::<4>().0 {
        let a = (0..3).map(|c| least[c][usize::from(p[c])]).max().unwrap_or(255);
        for c in 0..3 {
            let under = (u32::from(paper[c]) * u32::from(255 - a) + 127) / 255;
            p[c] = p[c].saturating_sub(under as u8).min(a);
        }
        p[3] = a;
    }
    image.opaque = false;
}

/// As Readest does it: how light each pixel is becomes a place between the ink and the paper,
/// and what color it has stays.
fn recolor(pixels: &mut [u8], paper: [u8; 3], ink: [u8; 3]) {
    let ramp: Vec<[i32; 3]> = (0..256).map(|l| {
        std::array::from_fn(|c| i32::from(ink[c]) + (i32::from(paper[c]) - i32::from(ink[c])) * l / 255)
    }).collect();
    for p in pixels.as_chunks_mut::<4>().0 {
        let [r, g, b] = [p[0], p[1], p[2]].map(i32::from);
        let light = (r * 2126 + g * 7152 + b * 722) / 10_000;
        let to = ramp[light as usize];
        for (c, v) in [r, g, b].into_iter().enumerate() {
            p[c] = (to[c] + v - light).clamp(0, 255) as u8;
        }
    }
}

/// A letter, or a few that are one glyph: where in the text, and where on the page in points.
struct Letter {
    text: Range<usize>,
    rect: Rect,
    line: usize,
}

/// A page's text in the order it was written, which for nearly all books is reading order.
#[derive(Default)]
pub struct Text {
    /// With a space where a gap shows one, and a line break after each line.
    pub content: String,
    letters: Vec<Letter>,
}

impl Text {
    /// The letter at a point or, when dragging past the text, nearest to it: the nearest line first.
    fn letter_near(&self, x: f32, y: f32) -> Option<usize> {
        let outside = |v: f32, from: f32, size: f32| (from - v).max(v - from - size).max(0.0);
        let far = |l: &Letter| (outside(y, l.rect.y, l.rect.height), outside(x, l.rect.x, l.rect.width));
        (0..self.letters.len()).min_by(|&a, &b| {
            let ((ay, ax), (by, bx)) = (far(&self.letters[a]), far(&self.letters[b]));
            // Lines overlap a little; and in the next column a line may be as near.
            (ay * 4.0 + ax).total_cmp(&(by * 4.0 + bx))
        })
    }

    /// The gap between letters nearest to a point, as a place in `content`.
    pub fn place_at(&self, x: f32, y: f32) -> Option<usize> {
        let letter = &self.letters[self.letter_near(x, y)?];
        let after = x > letter.rect.x + letter.rect.width / 2.0;
        Some(if after { letter.text.end } else { letter.text.start })
    }

    /// The word at a point that is on it.
    pub fn word_at(&self, x: f32, y: f32) -> Option<Range<usize>> {
        let letter = &self.letters[self.letter_near(x, y)?];
        let r = &letter.rect;
        if x < r.x || x > r.x + r.width || y < r.y || y > r.y + r.height {
            return None;
        }
        self.content.split_word_bound_indices()
            .map(|(from, word)| (from..from + word.len(), word))
            .find(|(range, word)| range.contains(&letter.text.start) && word.chars().any(char::is_alphanumeric))
            .map(|(range, _)| range)
    }

    /// A box for each line of a range.
    pub fn rects(&self, range: &Range<usize>) -> Vec<Rect> {
        let mut out: Vec<(usize, Rect)> = Vec::new();
        for l in self.letters.iter().filter(|l| l.text.start < range.end && l.text.end > range.start) {
            match out.last_mut().filter(|(line, _)| *line == l.line) {
                Some((_, r)) => {
                    let (right, bottom) = ((r.x + r.width).max(l.rect.x + l.rect.width), (r.y + r.height).max(l.rect.y + l.rect.height));
                    (r.x, r.y) = (r.x.min(l.rect.x), r.y.min(l.rect.y));
                    (r.width, r.height) = (right - r.x, bottom - r.y);
                }
                None => out.push((l.line, l.rect)),
            }
        }
        out.into_iter().map(|(_, r)| r).collect()
    }

    /// The text of a range on one line, words cut at line ends whole again.
    pub fn text_of(&self, range: &Range<usize>) -> String {
        let text = self.content.get(range.clone()).unwrap_or_default();
        let mut out = String::new();
        for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let cut = out.ends_with(['-', '\u{ad}', '\u{2010}']) && line.starts_with(char::is_lowercase);
            if cut {
                out.pop();
            } else if !out.is_empty() {
                out.push(' ');
            }
            out += line;
        }
        out
    }

    /// Where a highlight's text is on the page. Programs space and hyphenate the same text
    /// differently, so only the letters are compared, as Readest does (its pageTextAnchor.ts).
    pub fn find(&self, text: &str) -> Option<Range<usize>> {
        let letters = |s: &str| {
            let mut out: Vec<(char, Range<usize>)> = Vec::new();
            for (i, c) in s.char_indices() {
                let skip = c.is_whitespace() || c.is_control() || "\u{ad}\u{2010}\u{2011}-*•‣⁃∙■○●◦".contains(c);
                if !skip {
                    out.extend(c.to_lowercase().map(|l| (l, i..i + c.len_utf8())));
                }
            }
            out
        };
        let (page, wanted) = (letters(&self.content), letters(text));
        if wanted.is_empty() || wanted.len() > page.len() {
            return None;
        }
        let at = page.windows(wanted.len()).position(|w| w.iter().zip(&wanted).all(|(a, b)| a.0 == b.0))?;
        Some(page[at].1.start..page[at + wanted.len() - 1].1.end)
    }
}

/// Notes down letters where a page would have painted them.
#[derive(Default)]
struct TextReader {
    text: Text,
    line: usize,
    /// Where the last letter ended, and how tall it was.
    end: Option<(Point, f64)>,
}

impl TextReader {
    fn letter(&mut self, text: &str, transform: Affine, advance: f64) {
        // Glyphs are 1000 units to the em.
        let corner = |x: f64, y: f64| transform * Point::new(x, y);
        let (start, end) = (corner(0.0, 0.0), corner(advance, 0.0));
        let height = (corner(0.0, 1000.0) - start).hypot();
        if !(height > 0.0 && height.is_finite() && start.is_finite() && end.is_finite()) {
            return;
        }
        if let Some((last, last_height)) = self.end {
            // ponytail: a line runs left to right, level. Text turned on its side selects letter by letter.
            let (gap, drop) = (start.x - last.x, (start.y - last.y).abs());
            let em = height.max(last_height);
            if drop > em * 0.5 || gap < -em || gap > em * 3.0 {
                self.line += 1;
                self.text.content.push('\n');
            } else if gap > em * 0.18 && !self.text.content.ends_with(' ') && !text.starts_with(' ') {
                self.text.content.push(' ');
            }
        }
        self.end = Some((end, height));
        let from = self.text.content.len();
        self.text.content += text;
        // From a little under the line to the top of its tall letters.
        let corners = [corner(0.0, -220.0), corner(advance, -220.0), corner(0.0, 780.0), corner(advance, 780.0)];
        let least = |f: fn(&Point) -> f64| corners.iter().map(f).fold(f64::INFINITY, f64::min) as f32;
        let most = |f: fn(&Point) -> f64| corners.iter().map(f).fold(f64::NEG_INFINITY, f64::max) as f32;
        let (x, y) = (least(|p| p.x), least(|p| p.y));
        let rect = Rect { x, y, width: most(|p| p.x) - x, height: most(|p| p.y) - y };
        self.text.letters.push(Letter { text: from..self.text.content.len(), rect, line: self.line });
    }
}

impl<'a> Device<'a> for TextReader {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, _: &DrawMode) {
        for glyph in run.glyphs() {
            let text = match glyph.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => continue,
            };
            let text: String = text.chars().filter(|c| !c.is_control()).collect();
            if text.is_empty() {
                continue;
            }
            let advance = match &**glyph {
                Glyph::Outline(g) => g.advance_width(),
                Glyph::Type3(g) => g.advance_width(),
            };
            self.letter(&text, props.transform * glyph.transform(), advance.unwrap_or(500.0).into());
        }
    }
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn draw_image(&mut self, _: PdfImage<'a, '_>, _: ImageDrawProps<'a>) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

/// Notes down where a page's pictures are.
#[derive(Default)]
struct Pictures(Vec<kurbo::Rect>);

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
            let label = item.get::<object::String>("Title").map(|t| text_string(t.as_bytes())).unwrap_or_default();
            let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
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
}
