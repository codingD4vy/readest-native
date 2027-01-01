//! What is on the page: its picture, highlights and notes, and the popup for what is selected.

use crate::{
    glass::{Glassy, Kind},
    Readest,
    field::{Field, Typed},
    motion::{self, Fade, Moment, Spring, part},
    reader::Shot,
    theme::{self, COLORS, Theme},
    ui::{self, Raised, icon},
};
use gpui::{
    AnyElement, Bounds, Context, Corners, Div, Focusable, FontWeight, Hsla, ImageId, Motion, PathBuilder, Pixels, Point, RenderImage, Window, canvas,
    div, fill, point, prelude::*, px, size,
};
use readest_core::{
    reader::{Ask, NAMED, Shown, Tile},
    section::Rect,
    turn::Sheet,
};
use std::{cell::RefCell, collections::HashMap, rc::Rc, sync::Arc};

const WIDE: f32 = 300.;
const HIGH: f32 = 44.;
const EDITOR: f32 = 180.;

/// The style of another place where the text of a highlight is.
const COPY: &str = "copy";

/// How it is drawn.
fn style_of(h: &Shown) -> &str {
    if h.copy && h.style != NAMED { COPY } else { &h.style }
}

/// How strong the line under a copy is, or under a name that the X-Ray knows.
fn strength(h: &Shown, eink: bool) -> f32 {
    if eink || h.style == NAMED { 1. } else { 0.5 }
}

/// A highlight as it is on the page.
pub fn mark(style: &str, color: Hsla, opacity: f32, r: Bounds<Pixels>, vertical: bool, window: &mut Window) {
    let bottom = r.origin.y + r.size.height;
    match style {
        // Beside a line that goes down, on its right.
        "underline" if vertical => window.paint_quad(fill(Bounds::new(point(r.right() - px(1.), r.origin.y), size(px(2.), r.size.height)), color)),
        "squiggly" if vertical => {
            let (step, out) = (px(3.), px(3.));
            let mut line = PathBuilder::stroke(px(1.6));
            line.move_to(point(r.right() - px(1.), r.origin.y));
            for i in 1..=(r.size.height / step) as usize {
                line.line_to(point(r.right() - px(1.) + if i % 2 == 1 { out } else { px(0.) }, r.origin.y + step * i as f32));
            }
            if let Ok(line) = line.build() {
                window.paint_path(line, color);
            }
        }
        COPY | NAMED => {
            let (from, to) = if vertical { (point(r.right() - px(1.), r.origin.y), point(r.right() - px(1.), bottom)) } else { (point(r.origin.x, bottom - px(0.5)), point(r.right(), bottom - px(0.5))) };
            let mut line = PathBuilder::stroke(px(1.)).dash_array(&if style == NAMED { [px(1.), px(1.5)] } else { [px(2.), px(2.)] });
            line.move_to(from);
            line.line_to(to);
            if let Ok(line) = line.build() {
                window.paint_path(line, color);
            }
        }
        "underline" => window.paint_quad(fill(Bounds::new(point(r.origin.x, bottom - px(1.)), size(r.size.width, px(2.))), color)),
        "squiggly" => {
            let (step, up) = (px(3.), px(3.));
            let mut line = PathBuilder::stroke(px(1.6));
            line.move_to(point(r.origin.x, bottom + px(1.)));
            for i in 1..=(r.size.width / step) as usize {
                line.line_to(point(r.origin.x + step * i as f32, bottom + px(1.) - if i % 2 == 1 { up } else { px(0.) }));
            }
            if let Ok(line) = line.build() {
                window.paint_path(line, color);
            }
        }
        _ => window.paint_quad(fill(r, color.opacity(opacity))),
    }
}

const RIBBON: f32 = 44.;

/// The bookmark at the page's top right.
pub fn ribbon() -> impl IntoElement {
    ribbon_of(RIBBON, true)
}

/// One this long; only its outline is there where none is.
fn ribbon_of(high: f32, there: bool) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let mut path = if there { PathBuilder::fill() } else { PathBuilder::stroke(px(2.)) };
            let notch = high - (RIBBON * 0.22).round();
            path.move_to(b.origin);
            for (x, y) in [(24., 0.), (24., high), (12., notch), (0., high)] {
                path.line_to(b.origin + point(px(x), px(y)));
            }
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, if there { theme::hsla(0xf44336) } else { gpui::white().opacity(0.9) });
            }
        },
    )
    .absolute()
    .top_0()
    .right_0()
    .w(px(24.))
    .h(px(high))
}

/// The page is pulled down, for a bookmark.
pub struct Pulled {
    pub far: f32,
    /// It had one when that began.
    had: bool,
    /// The arrow turns over once it is far enough.
    over: Fade,
    /// Let go of, and on its way back.
    since: Option<Moment>,
}

impl Pulled {
    pub fn new(far: f32, had: bool) -> Self {
        Self { far, had, over: Fade::new(200.), since: None }
    }

    /// How far the page follows: as the finger goes, and less the further that is.
    fn down(&self) -> f32 {
        let far = self.far.max(0.);
        let back = self.since.map_or(0., |s| 1. - (1. - part(s, 0., 250.)).powi(3));
        (far.min(120.) + (far - 120.).max(0.) * 0.35) * (1. - back)
    }

    fn enough(&self) -> bool {
        self.far >= 100.
    }

    /// Whether that was far enough.
    pub fn let_go(&mut self) -> bool {
        self.since = Some(Moment::now());
        self.enough()
    }
}

/// The arrow between a popup and what it is for: under the popup when that is above.
pub fn arrow(above: bool, color: Hsla) -> Div {
    let triangle = canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let (tip, base) = if above { (1., 0.) } else { (0., 1.) };
            let at = |x: f32, y: f32| b.origin + point(b.size.width * x, b.size.height * y);
            let mut path = PathBuilder::fill();
            path.move_to(at(0., base));
            path.line_to(at(0.5, tip));
            path.line_to(at(1., base));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    );
    div().absolute().w(px(14.)).h(px(7.)).child(triangle.size_full())
}

/// One that points to a side.
pub fn arrow_aside(right: bool, color: Hsla) -> Div {
    let triangle = canvas(
        |_, _, _| (),
        move |b, _, window, _| {
            let (tip, base) = if right { (1., 0.) } else { (0., 1.) };
            let at = |x: f32, y: f32| b.origin + point(b.size.width * x, b.size.height * y);
            let mut path = PathBuilder::fill();
            path.move_to(at(base, 0.));
            path.line_to(at(tip, 0.5));
            path.line_to(at(base, 1.));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        },
    );
    div().absolute().w(px(7.)).h(px(14.)).child(triangle.size_full())
}

pub struct Tool {
    pub id: &'static str,
    pub label: &'static str,
    pub icon: &'static str,
}

/// So many rows and columns the tools have, 32 px each.
fn grid(count: usize) -> (usize, usize) {
    let rows = count.div_ceil((WIDE as usize - 16) / 32).max(1);
    (rows, count.div_ceil(rows).max(1))
}

/// What can be done with what is selected, in Readest's order.
const TOOLS: [Tool; 15] = [
    Tool { id: "copy", label: "Copy", icon: "FiCopy" },
    Tool { id: "copylink", label: "Copy Link", icon: "FiLink" },
    Tool { id: "highlight", label: "Highlight", icon: "PiHighlighterFill" },
    Tool { id: "annotate", label: "Annotate", icon: "BsPencilSquare" },
    Tool { id: "search", label: "Search", icon: "FiSearch" },
    Tool { id: "dictionary", label: "Dictionary", icon: "LuBookA" },
    Tool { id: "contextdictionary", label: "Context Dictionary", icon: "LuSparkles" },
    Tool { id: "xray", label: "X-Ray", icon: "LuScanSearch" },
    Tool { id: "vocabulary", label: "Add to Vocabulary", icon: "LuBookPlus" },
    Tool { id: "translate", label: "Translate", icon: "BsTranslate" },
    Tool { id: "tts", label: "Speak", icon: "FaHeadphones" },
    Tool { id: "proofread", label: "Proofread", icon: "IoIosBuild" },
    Tool { id: "share", label: "Share", icon: "FiShare" },
    Tool { id: "shareqr", label: "Share as QR Code", icon: "MdQrCode2" },
    Tool { id: "quotecard", label: "Quote Card", icon: "FiImage" },
];

/// Those there are here: only a phone has a screen for sharing.
pub fn tools() -> impl Iterator<Item = &'static Tool> {
    TOOLS.iter().filter(|t| (t.id != "share" || crate::phone()) && !crate::mods::hides(t.label))
}

/// What a selection is on, as browsers have it.
#[derive(Clone, Copy)]
enum Lit {
    Tint(Hsla),
    /// The letters turn light on it.
    Turned(Hsla, f32),
}

/// What is marked on the page, or in a note over it.
struct Marks {
    highlights: Vec<Shown>,
    selection: Vec<Rect>,
    /// Of a PDF, and its color.
    shapes: (Vec<readest_core::pdf::Shape>, Hsla),
    lit: Lit,
    found: Vec<Rect>,
    reached: Vec<Rect>,
    spoken: (Vec<Rect>, String, Hsla),
    ahead: Vec<(Rect, bool)>,
    vertical: bool,
    opacity: f32,
    t: Theme,
    negatives: Negatives,
}

/// Pictures of pages in negative, by the picture's id, for as long as they are marked.
pub type Negatives = Rc<RefCell<HashMap<ImageId, Arc<RenderImage>>>>;

fn negative(image: &RenderImage) -> Arc<RenderImage> {
    let size = image.size(0);
    let mut pixels = image.as_bytes(0).unwrap_or_default().to_vec();
    pixels.as_chunks_mut::<4>().0.iter_mut().for_each(|p| p[..3].iter_mut().for_each(|c| *c = 255 - *c));
    let buffer = image::RgbaImage::from_raw(i32::from(size.width) as u32, i32::from(size.height) as u32, pixels).expect("a page's pixels");
    Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buffer)]))
}

impl Marks {
    /// Where all of it is.
    fn rects(&mut self) -> impl Iterator<Item = &mut Rect> {
        let lists = [&mut self.selection, &mut self.found, &mut self.reached, &mut self.spoken.0];
        lists.into_iter().flatten().chain(self.highlights.iter_mut().flat_map(|h| &mut h.rects)).chain(self.ahead.iter_mut().map(|a| &mut a.0))
    }

    /// What is selected on pages of a PDF.
    fn paint_shapes(&self, pinch: Option<&crate::zoom::Stretched>, origin: Point<Pixels>, window: &mut Window) {
        use readest_core::pdf::PathEl;
        for (seen, shape) in &self.shapes.0 {
            let (mut seen, mut unit) = (*seen, Rect { x: 0., y: 0., width: 1., height: 1. });
            if let Some(pinch) = pinch {
                [&mut seen, &mut unit].into_iter().for_each(|r| pinch.place(r));
            }
            let at = |p: readest_core::pdf::At| origin + point(px(unit.x + p.x as f32 * unit.width), px(unit.y + p.y as f32 * unit.height));
            let mut path = PathBuilder::fill().with_style(gpui::PathStyle::Fill(gpui::FillOptions { fill_rule: gpui::FillRule::NonZero }));
            for part in shape.elements() {
                match *part {
                    PathEl::MoveTo(p) => path.move_to(at(p)),
                    PathEl::LineTo(p) => path.line_to(at(p)),
                    PathEl::QuadTo(by, p) => path.curve_to(at(p), at(by)),
                    PathEl::CurveTo(a, b, p) => path.cubic_bezier_to(at(p), at(a), at(b)),
                    PathEl::ClosePath => path.close(),
                }
            }
            if let Ok(path) = path.build() {
                within(quad(&seen, origin), window, |window| window.paint_path(path, self.shapes.1));
            }
        }
    }

    /// Those on a tile that go over its picture, or those that go under it.
    fn paint(&self, tile: &Tile<Arc<RenderImage>>, over: bool, origin: Point<Pixels>, window: &mut Window) {
        let within_it = |r: &&Rect| tile.rect.contains(r.x + r.width / 2., r.y + r.height / 2.);
        let here = |r: &&Rect| within_it(r) && tile.covers(r) == over;
        for h in self.highlights.iter().filter(|h| !self.is_negative(h)) {
            for r in h.rects.iter().filter(here) {
                mark(style_of(h), if h.copy { self.t.faint(strength(h, self.t.eink)) } else if self.t.negative { self.t.text } else { theme::highlight(&h.color) }, self.opacity, quad(r, origin), self.vertical, window);
            }
        }
        for r in self.reached.iter().filter(here) {
            window.paint_quad(fill(quad(r, origin), theme::hsla(0x808080).opacity(self.opacity)));
        }
        for r in self.spoken.0.iter().filter(here) {
            crate::aloud::paint_spoken(&self.spoken.1, self.spoken.2, self.opacity, quad(r, origin), self.vertical, window);
        }
        for r in self.selection.iter().filter(here).filter(|_| !self.t.eink) {
            match self.lit {
                Lit::Tint(color) => window.paint_quad(fill(level(r, origin, window), color)),
                Lit::Turned(color, blue) => {
                    let place = level(r, origin, window);
                    if blue < 1. {
                        window.paint_quad(fill(place, gpui::black().opacity(0.2157 * (1. - blue))));
                    }
                    if over {
                        window.paint_quad(fill(place, color.opacity(0.35 * blue)));
                    }
                }
            }
        }
        for r in self.found.iter().filter(here) {
            let red = theme::hsla(0xff0000);
            window.paint_quad(fill(quad(r, origin), red.opacity(0.)).corner_radii(px(3.)).border_widths(px(2.)).border_color(red));
        }
        for (r, picture) in self.ahead.iter().filter(|(r, _)| over && within_it(&r)) {
            let color = behind(tile, r).filter(|_| !picture);
            let color = color.unwrap_or_else(|| tile.paper.map_or(self.t.paper, |[r, g, b]| u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b)));
            // Letters reach over their boxes, a hyphen beyond them.
            let line = if self.vertical { r.width } else { r.height };
            let (below, beside) = if *picture { (1., 1.) } else { ((line * 0.3).min(8.), (line * 0.5).min(12.)) };
            let grown = match self.vertical {
                true => Rect { x: r.x - below, y: r.y - 1., width: r.width + 1. + below, height: r.height + 1. + beside },
                false => Rect { x: r.x - 1., y: r.y - 1., width: r.width + 1. + beside, height: r.height + 1. + below },
            };
            window.paint_quad(fill(quad(&grown, origin), theme::hsla(color)));
        }
        // On ink a tint is a grey smear: what is marked shows as the page's negative there.
        let mut turned: Vec<(&Rect, Option<Hsla>)> = self.highlights.iter().filter(|h| self.is_negative(h)).flat_map(|h| &h.rects).filter(within_it).map(|r| (r, None)).collect();
        match self.lit {
            _ if self.t.eink => turned.extend(self.selection.iter().filter(within_it).map(|r| (r, None))),
            // A line may be on two tiles.
            Lit::Turned(color, _) => turned.extend(self.selection.iter().filter(|r| r.y < tile.rect.y + tile.rect.height && r.y + r.height > tile.rect.y).filter(|r| r.x < tile.rect.x + tile.rect.width && r.x + r.width > tile.rect.x).filter(|r| !tile.covers(r)).map(|r| (r, Some(color)))),
            Lit::Tint(_) => {}
        }
        if !over || turned.is_empty() {
            return;
        }
        let image = self.negatives.borrow_mut().entry(tile.image.id).or_insert_with(|| negative(&tile.image)).clone();
        let paper = tile.paper.map_or(self.t.paper, |[r, g, b]| u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b));
        let whole = whole(tile, origin, window);
        for (r, on) in turned {
            let place = if on.is_some() { level(r, origin, window) } else { quad(r, origin) }.intersect(&whole);
            // Fade the reversed letters with their blue background. Other
            // negative highlights on the same tile keep their full contrast.
            let opacity = match (on, self.lit) {
                (Some(_), Lit::Turned(_, blue)) => blue,
                _ => 1.,
            };
            within(place, window, |window| window.with_motion(Motion { opacity, ..Default::default() }, |window| {
                window.paint_quad(fill(place, on.unwrap_or(theme::hsla(paper ^ 0xffffff))));
                let _ = window.paint_image(whole, whole, Corners::default(), image.clone(), 0, false);
            }));
        }
    }

    fn is_negative(&self, h: &Shown) -> bool {
        self.t.negative && !["underline", "squiggly", COPY, NAMED].contains(&style_of(h))
    }
}

/// The color a line of text is on, where that isn't the page's: the one most of its place has.
fn behind(tile: &Tile<Arc<RenderImage>>, r: &Rect) -> Option<u32> {
    let size = tile.image.size(0);
    let (width, height) = (i32::from(size.width) as usize, i32::from(size.height) as usize);
    let all = tile.of.as_ref().unwrap_or(&tile.rect);
    let (pixels, scale) = (tile.image.as_bytes(0)?, width as f32 / all.width);
    let at = |v: f32, most: usize| ((v * scale).max(0.) as usize).min(most);
    let (x, y) = (r.x - all.x, r.y - all.y);
    let mut found: HashMap<[u8; 4], usize> = HashMap::new();
    for y in (at(y, height)..at(y + r.height, height)).step_by(3) {
        for x in (at(x, width)..at(x + r.width, width)).step_by(5) {
            let i = (y * width + x) * 4;
            *found.entry([pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]).or_default() += 1;
        }
    }
    let [b, g, r, a] = *found.iter().max_by_key(|f| f.1)?.0;
    (a == 255).then_some(u32::from(r) << 16 | u32::from(g) << 8 | u32::from(b))
}

fn quad(r: &Rect, origin: Point<Pixels>) -> Bounds<Pixels> {
    Bounds::new(origin + point(px(r.x), px(r.y)), size(px(r.width), px(r.height)))
}

/// The same on whole pixels, as browsers have what is selected: its lines meet without a seam.
fn level(r: &Rect, origin: Point<Pixels>, window: &Window) -> Bounds<Pixels> {
    let scale = window.scale_factor();
    let on = |v: Pixels| px((f32::from(v) * scale).round() / scale);
    let q = quad(r, origin);
    Bounds::from_corners(q.origin.map(on), q.bottom_right().map(on))
}

/// A picture's place at its own size: while the window is resized the last page stays sharp, not stretched.
pub fn whole(tile: &Tile<Arc<RenderImage>>, origin: Point<Pixels>, window: &Window) -> Bounds<Pixels> {
    if let Some(of) = &tile.of {
        return quad(of, origin);
    }
    let pixels = tile.image.size(0);
    // Paper alone, until the page is painted.
    if pixels.width.0 == 1 {
        return quad(&tile.rect, origin);
    }
    let own = |v: gpui::DevicePixels| px(i32::from(v) as f32 / window.scale_factor() * tile.ratio);
    Bounds::new(quad(&tile.rect, origin).origin, size(own(pixels.width), own(pixels.height)))
}

/// From where to where a tile's paper is seen: the outer ones have all of the room beside the pages.
fn out_to_edges(tiles: &[Tile<Arc<RenderImage>>], tile: &Tile<Arc<RenderImage>>, width: f32) -> (f32, f32) {
    let r = &tile.rect;
    (if tiles.iter().any(|t| t.rect.x < r.x) { r.x } else { 0. }, if tiles.iter().any(|t| t.rect.x > r.x) { r.x + r.width } else { width })
}

/// Which lines of a tile's picture are in the window.
pub fn seen(page: &Shot, tile: &Tile<Arc<RenderImage>>) -> std::ops::Range<f32> {
    let (own, rect) = (tile.image.size(0).map(|v| i32::from(v) as f32), &tile.rect);
    let (top, dense) = match &tile.of {
        Some(of) => (of.y, own.height / of.height.max(1.)),
        None => (rect.y, own.width / rect.width.max(1.)),
    };
    if page.sideways {
        return 0. ..own.height;
    }
    let from = page.strip.unwrap_or(0.) - top;
    from * dense..(from + page.size.1) * dense
}

fn within(bounds: Bounds<Pixels>, window: &mut Window, paint: impl FnOnce(&mut Window)) {
    window.with_content_mask(Some(gpui::ContentMask { bounds, ..Default::default() }), paint);
}

/// The page as pixels: laid on a sheet at `scale` px to one of CSS, its own pictures `by` times their size.
pub fn flat(app: &Readest, page: &Shot, scale: f32, by: f32, sheet: &mut Sheet) {
    let marks = app.marks(Some(page));
    let place = |r: &Rect| [r.x, r.y, r.width, r.height].map(|v| v * scale);
    let color = |c: Hsla| {
        let c = gpui::Rgba::from(c);
        ([c.b, c.g, c.r].map(|v| (v * 255.).round() as u8), c.a)
    };
    let (width, height) = (sheet.width as f32 / scale, sheet.height as f32 / scale);
    for tile in &page.tiles {
        if let Some([r, g, b]) = tile.paper {
            let (left, right) = out_to_edges(&page.tiles, tile, width);
            let beside = if app.reader.as_ref().is_some_and(|r| r.fixed) { tile.rect } else { Rect { x: left, y: 0., width: right - left, height } };
            sheet.fill(place(&beside), [b, g, r], 1.);
        }
        let under_or_over = |over: bool, sheet: &mut Sheet| {
            for h in &marks.highlights {
                for r in h.rects.iter().filter(|r| tile.rect.contains(r.x + r.width / 2., r.y + r.height / 2.) && tile.covers(r) == over) {
                    let (c, _) = color(if h.copy { marks.t.text } else { theme::highlight(&h.color) });
                    let line = ["underline", "squiggly", COPY, NAMED].contains(&style_of(h));
                    let r = match line {
                        true if page.vertical => Rect { x: r.x + r.width - 1., width: 2., ..*r },
                        true => Rect { y: r.y + r.height - 1., height: 2., ..*r },
                        false => *r,
                    };
                    sheet.fill(place(&r), c, if line { 1. } else { marks.opacity });
                }
            }
        };
        under_or_over(false, sheet);
        let (w, h) = (i32::from(tile.image.size(0).width) as usize, i32::from(tile.image.size(0).height) as usize);
        sheet.lay((w, h, tile.image.as_bytes(0).unwrap_or_default()), (tile.rect.x * scale, tile.rect.y * scale), by, 1.);
        under_or_over(true, sheet);
    }
    for (ink, rect) in &page.ink {
        let (w, h) = (i32::from(ink.size(0).width) as usize, i32::from(ink.size(0).height) as usize);
        sheet.lay((w, h, ink.as_bytes(0).unwrap_or_default()), (rect.x * scale, rect.y * scale), rect.width * scale / w as f32, 1.);
    }
}

/// A page that goes over into one with another look.
pub struct Restyled {
    from: Arc<Shot>,
    way: Spring,
    change: Change,
}

#[derive(Clone, Copy)]
enum Change { Fade, Fit, Font(f32), Unveil, Scroll { sideways: bool }, Link(f32) }

impl Restyled {
    pub fn new(from: Arc<Shot>, to: &Shot, fixed: bool, previous: Option<&Self>, previewed: bool) -> Self {
        let reflow = to.viewport.reflow.is_some();
        let unveil = from.viewport.reflow.is_some() != reflow;
        if unveil || from.strip.is_some() != to.strip.is_some() {
            // Track the visible fraction of one layout so a quick reversal
            // keeps both the position and the velocity of the spring.
            let (change, entering, lasts) = if unveil {
                (Change::Unveil, reflow, motion::SIDE)
            } else {
                (Change::Scroll { sideways: from.sideways || to.sideways }, to.strip.is_some(), motion::DIALOG)
            };
            let mut way = previous.filter(|old| std::mem::discriminant(&old.change) == std::mem::discriminant(&change))
                .map_or_else(|| Spring::at(if entering { 0. } else { 1. }), |old| old.way);
            way.aim(if entering { 1. } else { 0. }, lasts, 1.);
            return Self { from, way, change };
        }
        let (change, lasts, damping) = if to.linked && to.jumps > from.jumps {
            let direction = if to.progress < from.progress { -1. } else { 1. };
            (Change::Link(direction), motion::DIALOG, 1.)
        } else if previewed && from.font_size != to.font_size {
            // Both layouts already follow the same font size. Only the line breaks change.
            (Change::Fade, 140., 1.)
        } else if !fixed && from.font_size != to.font_size {
            // Continue from the scale actually visible during repeated key presses.
            let scale = previous.map_or(1., |old| match old.change {
                Change::Font(ratio) => 1. + (ratio - 1.) * (1. - old.way.now().0),
                _ => 1.,
            });
            let ratio = (scale * from.font_size / to.font_size.max(1.)).clamp(0.88, 1.12);
            (Change::Font(ratio), 260., 0.73)
        } else if fixed && from.size != to.size && from.number == to.number && from.tiles.len() == to.tiles.len() && to.strip.is_none() {
            (Change::Fit, motion::SIDE, 1.)
        } else {
            (Change::Fade, motion::MENU, 1.)
        };
        let mut way = Spring::at(0.);
        way.aim(1., lasts, damping);
        Self { from, way, change }
    }

    fn font(&self, el: AnyElement, ratio: f32) -> AnyElement {
        let way = self.way;
        ui::on_its_way(el, move |at| Rc::new(move || {
            let (there, _, moves) = way.now();
            (Motion { scale: 1. + (ratio - 1.) * (1. - there), around: at.center(), ..Default::default() }, moves)
        })).into_any_element()
    }

    // The paper can be transparent. Fade both layers together without a blank frame between them.
    fn opacity(there: f32, new: bool) -> f32 {
        if new { there } else { 1. - there }.clamp(0., 1.)
    }

    // Keep each layer on its own path when reversing the transition.
    fn scroll_layer(there: f32, strip: bool) -> (f32, f32) {
        let opacity = Self::opacity(there, strip);
        let offset = (1. - opacity) * if strip { 10. } else { -10. };
        (opacity, offset)
    }

    /// How much of the one that comes is seen, or of the one that goes.
    fn shows(&self, new: bool) -> gpui::Moving {
        let way = self.way;
        let change = self.change;
        let strip = self.from.strip.is_some() != new;
        Rc::new(move || {
            let (there, _, moves) = way.now();
            let (opacity, by) = if let Change::Scroll { sideways } = change {
                let (opacity, offset) = Self::scroll_layer(there, strip);
                (opacity, if sideways { point(px(offset), px(0.)) } else { point(px(0.), px(offset)) })
            } else if let Change::Link(direction) = change {
                // Let the destination settle in as the old passage recedes.
                let opacity = Self::opacity(there, new);
                let offset = if new { 22. } else { -10. };
                (opacity, point(px(0.), px(direction * offset * (1. - opacity))))
            } else {
                (Self::opacity(there, new), Default::default())
            };
            (Motion { opacity, by, ..Default::default() }, moves)
        })
    }
}

#[test]
fn scroll_mode_keeps_both_layouts_on_the_same_path_when_reversed() {
    for step in -1..=101 {
        let t = step as f32 / 100.;
        let (page, up) = Restyled::scroll_layer(t, false);
        let (strip, down) = Restyled::scroll_layer(t, true);
        assert_eq!(page + strip, 1.);
        assert!((down - up - 10.).abs() < 0.0001);
    }
    assert_eq!(Restyled::scroll_layer(0., false), (1., 0.));
    assert_eq!(Restyled::scroll_layer(1., true), (1., 0.));
}

#[test]
fn a_style_change_never_fades_to_empty_paper() {
    for step in -1..=101 {
        let t = step as f32 / 100.;
        let (old, new) = (Restyled::opacity(t, false), Restyled::opacity(t, true));
        assert_eq!(old + new, 1.);
        assert_eq!(new, t.clamp(0., 1.));
    }
}

/// Where the pages of a PDF are on the screen, all together.
pub fn all_of(shot: &Shot) -> Rect {
    let all = shot.tiles.iter().map(|t| t.of.unwrap_or(t.rect));
    all.reduce(|a, b| {
        let (x, y) = (a.x.min(b.x), a.y.min(b.y));
        Rect { x, y, width: (a.x + a.width).max(b.x + b.width) - x, height: (a.y + a.height).max(b.y + b.height) - y }
    }).unwrap_or_default()
}

impl Readest {
    /// Measured in Readest: a PDF has the accent color of forms, a dark page the theme's; else it is
    /// the browser's own, which goes grey once the popup has the keyboard.
    fn under_selected(&self) -> Lit {
        let (t, r) = (self.theme, self.reader.as_ref().expect("an open book"));
        let blue = if r.selects() { 1. } else if motion::redux().is_some() { r.selection_blue.show_now() } else { 0. };
        match () {
            () if t.dark => Lit::Tint(t.primary.opacity(0.4)),
            () if blue > 0. => Lit::Turned(theme::hsla(if cfg!(windows) { 0x0078d7 } else { 0x3367d1 }), blue),
            () => Lit::Tint(gpui::black().opacity(0.2157)),
        }
    }

    /// Over a page of a PDF, which can stay white in the dark.
    fn over_selected(&self) -> Hsla {
        let (t, s) = (self.theme, &self.settings);
        let dark = t.dark && (s.apply_theme_to_p_d_f || s.invert_img_color_in_dark);
        match (t.eink, dark) {
            (true, true) => gpui::white().opacity(0.25),
            (true, false) => gpui::black().opacity(0.25),
            (_, dark) => theme::hsla(0x1683d8).opacity(if dark { 0.4 } else { 0.14 }),
        }
    }

    fn marks(&self, page: Option<&Shot>) -> Marks {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let selected = r.selection.as_ref().filter(|s| !s.in_note);
        // What a note is written on is highlighted already; it stays so if there is one in the end.
        let noted = selected.filter(|_| r.writing.is_some() && r.chosen.is_none()).map(|s| {
            let style = self.settings.highlight_style.clone();
            let color = self.settings.highlight_styles.get(&style).cloned().unwrap_or_else(|| "yellow".into());
            Shown { global: false, copy: false, id: String::new(), style, color, note: String::new(), text: s.text.clone(), rects: s.rects.clone() }
        });
        Marks {
            selection: selected.filter(|_| noted.is_none()).map(|s| s.lit.clone()).unwrap_or_default(),
            shapes: (selected.filter(|_| noted.is_none()).map(|s| s.shapes.clone()).unwrap_or_default(), self.over_selected()),
            highlights: page.map(|p| p.highlights.clone()).unwrap_or_default().into_iter().chain(noted).collect(),
            lit: self.under_selected(),
            found: page.map(|p| p.found.clone()).unwrap_or_default(),
            reached: page.filter(|_| r.reached.is_some()).map(|p| p.reached.clone()).unwrap_or_default(),
            spoken: (r.listening.beat.marked(&r.listening.spoken), self.settings.tts_highlight_style.clone(), crate::aloud::color_of(&self.settings.tts_highlight_color)),
            ahead: r.listening.ahead.clone(),
            vertical: page.is_some_and(|p| p.vertical),
            opacity: self.settings.highlight_opacity,
            t,
            negatives: r.negatives.clone(),
        }
    }

    /// The page, on its way from what it was if that had another look.
    pub fn render_restyled(&mut self, page: Option<Arc<Shot>>, window: &Window) -> AnyElement {
        let r = self.reader.as_mut().expect("an open book");
        r.restyled.take_if(|l| !l.way.now().2 || motion::redux().is_none());
        let now = self.keeps_middle(page.as_deref(), self.render_page(page.clone(), false));
        let (Some(l), Some(page)) = (self.reader.as_ref().and_then(|r| r.restyled.as_ref()), page) else { return now };
        let way = l.way;
        if let Change::Font(ratio) = l.change {
            return l.font(now, ratio);
        }
        if matches!(l.change, Change::Unveil) {
            // Peel back the printed sheet. Both pages stay at their final
            // coordinates, so neither the text nor its highlights stretch.
            let was = self.render_page(Some(l.from.clone()), true).into_any_element();
            let (text, paper) = if page.viewport.reflow.is_some() { (now, was) } else { (was, now) };
            let part = way.now().0.clamp(0., 1.);
            let cut = px((page.size.1 * part).round());
            let dark = gpui::linear_color_stop(gpui::black().opacity(0.18 * (part - way.to).abs()), 0.);
            let clear = gpui::linear_color_stop(gpui::transparent_black(), 1.);
            let sheet = div().absolute().top(cut).bottom_0().left_0().right_0().overflow_hidden().bg(self.theme.page)
                .child(div().absolute().top(-cut).bottom_0().left_0().right_0().child(paper))
                .child(div().absolute().top_0().left_0().right_0().h(px(24.)).bg(gpui::linear_gradient(180., dark, clear)));
            window.request_animation_frame();
            return div().relative().size_full().child(text).child(sheet).into_any_element();
        }
        if matches!(l.change, Change::Fade | Change::Scroll { .. } | Change::Link(_)) {
            let layer = |page: AnyElement| div().absolute().inset_0().child(page);
            let (goes, comes) = (l.shows(false), l.shows(true));
            let was = self.keeps_middle(Some(&l.from), self.render_page(Some(l.from.clone()), true));
            return div().relative().size_full().child(ui::on_its_way(layer(was), move |_| goes)).child(ui::on_its_way(layer(now), move |_| comes)).into_any_element();
        }
        // It is as large as it was, and where it was, and goes from there.
        let (from, to) = (all_of(&l.from), all_of(&page));
        ui::on_its_way(now, move |at| Rc::new(move || {
            let (there, _, moves) = way.now();
            let middle = |r: &Rect| point(px(r.x + r.width / 2.), px(r.y + r.height / 2.));
            let small = from.width / to.width.max(1.);
            (Motion { scale: small + (1. - small) * there, around: at.origin + middle(&to), by: (middle(&from) - middle(&to)) * (1. - there), ..Default::default() }, moves)
        })).into_any_element()
    }

    /// What is read is in the middle of its room, and goes only half as far as the page's edge when the sidebar comes, goes or is
    /// pulled wider: so it does all the way, also as long as it is still laid out for the room there was.
    fn keeps_middle(&self, page: Option<&Shot>, el: impl IntoElement) -> AnyElement {
        let r = self.reader.as_ref().expect("an open book");
        let Some(page) = page.filter(|_| !r.fixed) else { return el.into_any_element() };
        let mut el = el.into_any_element();
        if let Some((size, _)) = r.font_zoom {
            let laid_out = page.font_size.max(1.);
            el = ui::on_its_way(el, move |at| Rc::new(move || {
                let (font, _, moves) = size.now();
                // Ease large jumps into the margins instead of clipping the first line.
                let scale = 1. + 0.14 * ((font / laid_out - 1.) / 0.14).tanh();
                (Motion { scale, around: point(at.center().x, at.origin.y), ..Default::default() }, moves)
            })).into_any_element();
        }
        if self.parallel.cell.is_some() { return el }
        let own = page.size.0;
        ui::aside(el, move |at, _, _| {
            let by = (f32::from(at.size.width) - own) / 2.;
            Motion { by: point(px(by.round()), px(0.)), ..Default::default() }
        }).into_any_element()
    }

    /// Something that lies on the page, and is seen as that is.
    pub fn goes_with_page(&self, el: impl IntoElement) -> AnyElement {
        let r = self.reader.as_ref().expect("an open book");
        let el = self.keeps_middle(r.page.as_deref(), el);
        match &r.restyled {
            Some(l) => match l.change {
                Change::Font(ratio) => l.font(el, ratio),
                Change::Fade | Change::Scroll { .. } | Change::Link(_) => { let comes = l.shows(true); ui::on_its_way(el, move |_| comes).into_any_element() }
                _ => el,
            },
            None => el,
        }
    }

    /// The page; one that `moves` isn't where the pointer takes it to be.
    pub fn render_page(&self, page: Option<Arc<Shot>>, moves: bool) -> impl IntoElement + use<> {
        let r = self.reader.as_ref().expect("an open book");
        let area = r.area.clone();
        let pdf = r.book.format == "PDF" && page.as_ref().is_some_and(|p| p.viewport.reflow.is_none());
        let fixed = pdf || r.fixed;
        let header = if pdf { readest_core::style::Geometry::pdf_header(&r.style) } else { 0. };
        let mut marks = self.marks(page.as_deref());
        let lines = r.drawing.as_ref().map(|d| d.over(&self.settings, page.as_ref().map_or(r.style.width, |p| p.board.width)).0).unwrap_or_default();
        let below = px(readest_core::style::Geometry::band_below(&r.style.settings));
        let pinch = r.pinch.as_ref().filter(|p| p.meant && !moves).map(|p| p.now());
        let tint = self.ruler_tint();
        let fresh = r.fresh.clone();
        canvas(|_, _, _| (), move |bounds, _, window, _| {
            if !moves {
                area.set(bounds);
            }
            let Some(page) = &page else { return };
            let origin = bounds.origin;
            // A strip goes under the line above it, and the one below if that has its own room.
            let top = px(page.strip.unwrap_or(header));
            let seen = match page.strip_seen {
                // One that goes to the left, between those at the sides.
                Some((from, room)) if page.vertical => Bounds::new(origin + point(bounds.size.width - px(from + room), px(0.)), size(px(room), bounds.size.height)),
                _ => Bounds::new(origin + point(px(0.), top), size(bounds.size.width, bounds.size.height - top - if page.strip.is_some() { below } else { px(0.) })),
            };
            // As it was, with all that is marked on it, but as large as it is to be.
            let (mut tiles, mut ink) = (page.tiles.clone(), page.ink.clone());
            if let Some(pinch) = &pinch {
                if pinch.glides {
                    window.request_animation_frame();
                }
                for t in &mut tiles {
                    t.ratio *= pinch.ratio();
                    [Some(&mut t.rect), t.of.as_mut()].into_iter().flatten().for_each(|r| pinch.place(r));
                }
                ink.iter_mut().map(|i| &mut i.1).chain(marks.rects()).for_each(|r| pinch.place(r));
            }
            within(seen, window, |window| {
                // All of the window's pictures at once would hold up the first frame of a book by several.
                if fresh.get() {
                    let mut most = 12;
                    if !tiles.iter().all(|t| window.preload_image(&t.image, whole(t, origin, window), &mut most)) {
                        return window.request_animation_frame();
                    }
                    fresh.set(false);
                }
                for tile in &tiles {
                    if let Some(paper) = tile.paper {
                        let (left, right) = out_to_edges(&tiles, tile, bounds.size.width.into());
                        let [r, g, b] = paper.map(u32::from);
                        let beside = match page.strip {
                            Some(_) => tile.rect,
                            None => Rect { x: left, y: 0., width: right - left, height: f32::from(bounds.size.height) },
                        };
                        window.paint_quad(fill(if fixed && tile.of.is_none() { whole(tile, origin, window) } else if fixed { quad(&tile.rect, origin) } else { quad(&beside, origin) }, theme::hsla(r << 16 | g << 8 | b)));
                    }
                }
                if let Some((r, color)) = &tint {
                    window.paint_quad(fill(quad(r, origin), *color).corner_radii(px(16.)));
                }
                for tile in &tiles {
                    let whole = whole(tile, origin, window);
                    marks.paint(tile, false, origin, window);
                    // The last tile of a chapter's strip ends before its picture does.
                    let part = if page.strip.is_some() && !fixed || tile.of.is_some() { quad(&tile.rect, origin) } else { whole };
                    within(part, window, |window| drop(window.paint_image(whole, whole, Corners::default(), tile.image.clone(), 0, false)));
                    marks.paint(tile, true, origin, window);
                }
                marks.paint_shapes(pinch.as_ref(), origin, window);
                for (ink, rect) in &ink {
                    let place = quad(rect, origin);
                    let _ = window.paint_image(place, place, Corners::default(), ink.clone(), 0, false);
                }
                lines.iter().for_each(|line| line.paint(origin, window));
            });
            crate::times::shown();
        })
        .size_full()
    }

    /// How far down the page is pulled, and what shows above it.
    pub fn render_pulled(&mut self, window: &mut Window) -> Option<(f32, Vec<AnyElement>)> {
        let eink = self.theme.eink;
        let r = self.reader.as_mut()?;
        let pulled = r.pulled.as_mut()?;
        let (down, enough) = (pulled.down(), pulled.enough());
        if pulled.since.is_some() && (down < 0.5 || eink) {
            r.pulled = None;
            return None;
        }
        let (over, turns) = pulled.over.show(enough);
        if turns || pulled.since.is_some() {
            window.request_animation_frame();
        }
        // On e-ink nothing moves.
        if eink {
            return None;
        }
        let says = match (pulled.had, enough) {
            (true, true) => "Release to remove bookmark",
            (true, false) => "Pull down to remove bookmark",
            (false, true) => "Release to add bookmark",
            (false, false) => "Pull down to add bookmark",
        };
        let hint = div()
            .absolute()
            .right(px(48.))
            // Just above the page, until there is room.
            .top(px((down - 26.).min(12.)))
            .h(px(20.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(14.))
            .text_color(gpui::white().opacity(0.9))
            .child(icon("RiArrowDownLine", 14., gpui::white().opacity(0.9)).with_transformation(gpui::Transformation::rotate(gpui::percentage(over / 2.))))
            .child(says);
        let band = div().absolute().top_0().left_0().right_0().h(px(down)).overflow_hidden().bg(theme::hsla(0x6c717a)).child(hint);
        Some((down, vec![band.into_any_element(), ribbon_of(down.max(RIBBON), pulled.had != enough).into_any_element()]))
    }

    /// The note over the page.
    pub fn render_footnote(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let r = self.reader.as_ref()?;
        let note = r.note()?.clone();
        let (f, tip, above) = (note.frame, note.tip, note.above);
        let (area, vertical) = (r.area.clone(), r.vertical());
        let marks = Marks {
            highlights: note.highlights.clone(),
            selection: r.selection.as_ref().filter(|s| s.in_note).map(|s| s.lit.clone()).unwrap_or_default(),
            lit: self.under_selected(),
            shapes: (Vec::new(), t.text),
            found: Vec::new(),
            reached: Vec::new(),
            spoken: Default::default(),
            ahead: Vec::new(),
            vertical,
            opacity: self.settings.highlight_opacity,
            t,
            negatives: r.negatives.clone(),
        };
        let act = |name: &'static str, label: &'static str| ui::button(name, 18., label, &t).rounded_full().bg(t.base200.opacity(0.8)).occlude().absolute();
        let back = act("MdArrowBack", "Back").left_2().top_2();
        let there = act("MdOutlineArrowOutward", "Jump to Location").bottom_2().map(|el| if vertical { el.left_2() } else { el.right_2() });
        let (fore, thumb) = (popup_color(&t), t.faint(0.3));
        let text = canvas(|_, _, _| (), move |bounds, _, window, _| {
            within(bounds, window, |window| {
                let origin = area.get().origin;
                for tile in &note.tiles {
                    let whole = whole(tile, origin, window);
                    marks.paint(tile, false, origin, window);
                    let _ = window.paint_image(whole, whole, Corners::default(), tile.image.clone(), 0, false);
                    marks.paint(tile, true, origin, window);
                }
                let (room, all) = (f32::from(bounds.size.height), note.length);
                if vertical {
                    let room = f32::from(bounds.size.width);
                    if all > room + 1. {
                        let long = (room * room / all).max(24.);
                        let on = (room - long) * note.past / (all - room);
                        let bar = Bounds::new(bounds.bottom_right() - point(px(on + long), px(6.)), size(px(long), px(4.)));
                        window.paint_quad(fill(bar, thumb).corner_radii(px(2.)));
                    }
                } else if all > room + 1. {
                    let long = (room * room / all).max(24.);
                    let down = (room - long) * note.past / (all - room);
                    let bar = Bounds::new(bounds.origin + point(bounds.size.width - px(6.), px(down)), size(px(4.), px(long)));
                    window.paint_quad(fill(bar, thumb).corner_radii(px(2.)));
                }
            });
        });
        // Anchor the same Redux transition as the selection menu at the actual arrow.
        let (at, start, room) = if vertical { (tip.1, f.y, f.height) } else { (tip.0, f.x, f.width) };
        let middle = (at - start).clamp(12., (room - 12.).max(12.));
        let offset = px(middle - 7.);
        let (arrow, how) = if vertical {
            let arrow = arrow_aside(!above, fore).top(offset);
            (if above { arrow.left(px(-6.)) } else { arrow.right(px(-6.)) }, ui::How::Side(middle, !above))
        } else {
            let arrow = arrow(above, fore).left(offset);
            (if above { arrow.bottom(px(-6.)) } else { arrow.top(px(-6.)) }, ui::How::Tip(middle, above))
        };
        Some(ui::moves("footnote", how, motion::MENU,
            div()
                .absolute()
                .left(px(f.x))
                .top(px(f.y))
                .w(px(f.width))
                .h(px(f.height))
                .child(
                    div()
                        .size_full()
                        .rounded_lg().curved(20.)
                        .overflow_hidden()
                        .border_1()
                        .border_color(t.faint(0.2))
                        .bg(fore)
                        .raised(&t, Styled::shadow_2xl)
                        .glassy(Kind::Menu, &t)
                        .child(text.size_full()),
                )
                .child(arrow)
                .when(r.note().is_some_and(|n| n.can_go_back), |el| {
                    el.child(back.on_click(cx.listener(|this, _, _, _| this.ask(Ask::NoteBack))))
                })
                .when(r.note().is_some_and(|n| n.can_go_there), |el| {
                    el.child(there.on_click(cx.listener(|this, _, _, _| this.ask(Ask::GoToNote))))
                }),
        ))
    }

    /// The same on a page that turns, only to be seen.
    pub fn bubbles_on(shot: &Shot) -> impl Iterator<Item = gpui::Div> {
        shot.highlights.iter().filter(|h| !h.note.is_empty() && !h.copy).filter_map(|h| h.rects.first()).map(|first| {
            div().absolute().left(px(first.x + first.width - 10.)).top(px(first.y - 10.)).child(icon("MdComment", 20., theme::hsla(0xfbbf24).opacity(0.9)))
        })
    }

    /// A bubble at each highlight with a note.
    pub fn render_bubbles(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(page) = self.reader.as_ref().filter(|r| r.turning.is_none()).and_then(|r| r.page.as_ref()) else { return Vec::new() };
        let r = self.reader.as_ref().expect("an open book");
        let bubble = |h: &readest_core::reader::Shown, cx: &mut Context<Self>| {
            let first = r.zoomed(h.rects.first()?);
            let id = h.id.clone();
            Some(
                div()
                    .id(gpui::SharedString::from(format!("note {}", h.id)))
                    .role(gpui::Role::Button)
                    .aria_label("Note")
                    .occlude()
                    .absolute()
                    .left(px(first.x + first.width - 10.))
                    .top(px(first.y - 10.))
                    .cursor_pointer()
                    .child(icon("MdComment", 20., theme::hsla(0xfbbf24).opacity(0.9)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(r) = &mut this.reader {
                            r.close_popups();
                            (r.chosen, r.reading) = (Some(id.clone()), true);
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            )
        };
        page.highlights.iter().filter(|h| !h.note.is_empty() && !h.copy).filter_map(|h| bubble(h, cx)).collect()
    }

    /// Highlights the selection, in a style and the color last used with it.
    pub fn highlight(&mut self, style: &str, cx: &mut Context<Self>) {
        let color = self.settings.highlight_styles.get(style).cloned().unwrap_or_else(|| "yellow".into());
        self.set(|s| s.highlight_style = style.into());
        self.ask(Ask::Highlight(style.into(), color, String::new()));
        cx.notify();
    }

    fn restyle(&mut self, style: &str, color: &str, cx: &mut Context<Self>) {
        self.set(|s| {
            s.highlight_style = style.into();
            s.highlight_styles.insert(style.into(), color.into());
        });
        let Some(r) = &self.reader else { return };
        r.ask(match &r.chosen {
            Some(id) => Ask::Restyle(id.clone(), style.into(), color.into()),
            None => Ask::Highlight(style.into(), color.into(), String::new()),
        });
        cx.notify();
    }

    /// Opens a box for a note on the selection or the highlight pressed.
    pub fn write_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        let note = r.shown().map(|h| h.note.clone()).unwrap_or_default();
        let field = cx.new(|cx| Field::new("Add Note", cx).lines());
        field.update(cx, |f, cx| f.set(note, cx));
        cx.subscribe_in(&field, window, |this, _, typed: &Typed, window, cx| match typed {
            Typed::Enter => this.save_note(window, cx),
            Typed::Escape => this.leave_note(window, cx),
            _ => {}
        })
        .detach();
        field.focus_handle(cx).focus(window, cx);
        if let Some(r) = &mut self.reader {
            r.writing = Some(field);
        }
        cx.notify();
    }

    pub fn leave_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reader {
            r.close_popups();
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn save_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let style = self.settings.highlight_style.clone();
        let color = self.settings.highlight_styles.get(&style).cloned().unwrap_or_else(|| "yellow".into());
        let Some(r) = &mut self.reader else { return };
        let Some(field) = r.writing.take() else { return };
        let note = field.read(cx).text().trim().to_owned();
        match r.chosen.take() {
            Some(id) => r.ask(Ask::Annotate(id, note)),
            None if !note.is_empty() => {
                r.ask(Ask::Highlight(style, color, note));
                // The popup for it isn't wanted: the note was all.
                (r.selection, r.silent) = (None, true);
            }
            None => r.close_popups(),
        }
        r.reading = false;
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// The tools for a selection as the reader has them, each with whether a line is before it.
    fn tools(&self) -> Vec<(&'static Tool, bool)> {
        let (mut out, mut line): (Vec<(&'static Tool, bool)>, bool) = (Vec::new(), false);
        for item in &self.settings.annotation_toolbar_items {
            line |= item == "separator";
            if let Some(tool) = tools().find(|t| t.id == *item && !out.iter().any(|o| o.0.id == t.id)) {
                let starts = std::mem::take(&mut line) && !out.is_empty();
                out.push((tool, starts));
            }
        }
        out
    }

    fn use_tool(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        match id {
            "copy" => self.copy(cx),
            "highlight" => {
                let style = self.settings.highlight_style.clone();
                self.highlight(&style, cx);
            }
            "annotate" => self.write_note(window, cx),
            "search" => self.search_selection(window, cx),
            "dictionary" => self.look_up_selection(None, window, cx),
            "contextdictionary" if self.account.is_none() => self.say("Sign in to use it.", true, cx),
            "contextdictionary" => self.look_up_selection(Some(readest_core::dictionary::CONTEXT), window, cx),
            "xray" if self.ais().is_empty() => self.say("Sign in to use it.", true, cx),
            "xray" => self.look_up_selection(Some(readest_core::dictionary::XRAY), window, cx),
            "vocabulary" => self.add_word(cx),
            "copylink" => self.copy_link(cx),
            "proofread" => self.proofread_selection(window, cx),
            "share" => self.share_selection(),
            "shareqr" => self.show_code(cx),
            "quotecard" => self.make_quote(cx),
            "translate" => self.translate_selection(cx),
            "tts" => {
                if let Some(id) = self.reader.as_ref().and_then(|r| r.shown()).map(|h| h.id.clone()) {
                    self.ask(Ask::SelectMark(id));
                }
                self.speak(true, cx)
            }
            _ => {}
        }
    }

    pub fn share_selection(&mut self) {
        if let Some((text, _)) = self.chosen_text() {
            crate::device::share(&text);
            self.reader.iter_mut().for_each(|r| r.close_popups());
        }
    }

    pub fn search_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let text = r.selection.as_ref().map(|s| s.text.clone()).or(r.shown().map(|h| h.text.clone())).unwrap_or_default();
        r.close_popups();
        let text = readest_core::chinese::unconverted(text.lines().next().unwrap_or_default(), &self.settings.convert_chinese_variant);
        self.search_for(&text, window, cx);
    }

    /// Where a note is written, and what ends that.
    fn writes(&self, el: Div, field: &gpui::Entity<Field>, cx: &mut Context<Self>) -> Div {
        let blue = self.theme.blue();
        let size = 0.875 * ui::content();
        el.p_4().flex().flex_col().text_size(px(size)).line_height(px(size * 1.25)).font_weight(FontWeight::NORMAL).child(div().flex_1().min_h_0().child(field.clone())).child(
            div().mt_2().flex().justify_end().gap_3()
                .child(ui::link("Cancel", blue).on_click(cx.listener(|this, _, window, cx| this.leave_note(window, cx))))
                .child(ui::link("Save", blue).on_click(cx.listener(|this, _, window, cx| this.save_note(window, cx)))),
        )
    }

    /// What a word means, or the note that is being written, over the lower part of a narrow window.
    pub fn render_popup_sheet(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = self.reader.as_ref().filter(|_| self.slim)?;
        let (part, inside) = match (&r.over, &r.writing) {
            (Some(crate::lookup::Over::Words(l)), _) => (0.75, self.render_lookup_sheet(l, true, window, cx)),
            // A third of the window, on top of the keyboard.
            (None, Some(field)) => {
                let all = self.tall + f32::from(crate::device::around().keyboard);
                ((0.3 * all / self.tall).min(1.), self.writes(div().flex_1().min_h_0(), field, cx))
            }
            _ => return None,
        };
        let shade = self.sheet_shade(part).on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, window, cx| this.leave_note(window, cx)));
        Some(ui::appears("popup sheet", shade.child(self.over_sheet(part, self.theme.base100, inside, cx)), &self.theme).into_any_element())
    }

    /// The popup for the selection, or for the highlight pressed.
    pub fn render_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        // A note is written on a sheet in a narrow window.
        let r = self.reader.as_ref().filter(|r| r.over.is_none() && !(self.slim && r.writing.is_some()))?;
        let shown = r.shown();
        let rects = shown.map(|h| &h.rects).or(r.selection.as_ref().map(|s| &s.rects))?;
        // It goes along while the page is made larger or smaller.
        let [first, last] = &[r.zoomed(rects.first()?), r.zoomed(rects.last()?)];
        let (width, height) = (r.style.width, r.style.height);
        // By the end with more room beside it, 12 px off the text.
        let above = first.y - 12.;
        let below = last.y + last.height + 6.;
        // As long as that lasts, it stays on its side of the text.
        let up = r.popup_up.get().filter(|_| r.pinch.as_ref().is_some_and(|p| p.meant)).unwrap_or(above > height - below);
        r.popup_up.set(Some(up));
        let anchor = if up { first } else { last };
        let middle = (anchor.x + anchor.width / 2.).clamp(16., (width - 16.).max(16.));
        let tools = self.tools();
        let lines = tools.iter().filter(|t| t.1).count() as f32;
        let small = r.writing.is_none() && !shown.is_some_and(|h| r.reading && !h.note.is_empty());
        // Those that don't fit in one row go on in more.
        let rows = if small { grid(tools.len()).0 } else { 1 };
        let columns = grid(tools.len()).1;
        // Larger in windows as wide as a tablet or less.
        let aside = ui::big(10.);
        // In a vertical book it stands beside the text, and its tools under each other.
        let vertical = r.vertical();
        let most = ui::big(WIDE).min(if vertical { height } else { width } - 2. * aside);
        let wide = if small { (ui::big(44.) * columns as f32 + if rows > 1 { 0. } else { ui::big(12.) * lines }).max(ui::big(236.)).min(most) } else { most };
        let high = ui::big(HIGH) * rows as f32;
        let left = (middle - wide / 2.).clamp(aside, (width - wide - aside).max(aside));
        let back = popup_color(&t);
        let line = t.faint(0.2);
        let reading = shown.filter(|h| r.reading && !h.note.is_empty());
        let inside = if let Some(field) = &r.writing {
            self.writes(card(back, line, &t).map(|el| if vertical { el.w(px(ui::big(EDITOR))).h_full() } else { el.h(px(ui::big(EDITOR))) }), field, cx)
        } else if let Some(h) = reading {
            card(back, line, &t)
                .when(vertical, |el| el.w(px(ui::big(EDITOR))).h_full())
                .p_4()
                .child(ui::scrolls(div(), div().id("note").max_h(px(220.)).child(crate::ui::said(h.note.clone()))))
                .child(
                    div()
                        .mt_3()
                        .flex()
                        .justify_end()
                        .gap_3()
                        .child(ui::link("Edit", t.blue()).on_click(cx.listener(|this, _, window, cx| this.write_note(window, cx)))),
                )
        } else {
            let marked = shown.is_some();
            let mut buttons = Vec::new();
            for (tool, starts) in &tools {
                if *starts && rows == 1 {
                    let line = div().flex_none().bg(t.faint(0.25));
                    buttons.push(if vertical { line.w_5().h(px(1.)) } else { line.h_5().w(px(1.)) }.into_any_element());
                }
                let id = tool.id;
                let button = if marked && id == "highlight" {
                    ui::button("RiDeleteBinLine", 20., "Delete Highlight", &t).rounded_md().capsule().on_click(cx.listener(|this, _, _, cx| {
                        if let Some(r) = &mut this.reader
                            && let Some(id) = r.chosen.take()
                        {
                            r.ask(Ask::Remove(vec![id]));
                        }
                        cx.notify();
                    }))
                } else {
                    ui::button(tool.icon, 20., tool.label, &t).rounded_md().capsule().on_click(cx.listener(move |this, _, window, cx| this.use_tool(id, window, cx)))
                };
                buttons.push(button.into_any_element());
            }
            if vertical && rows == 1 {
                card(back, line, &t).w(px(ui::big(HIGH))).h_full().py_2().flex().flex_col().items_center().justify_between().children(buttons)
            } else if vertical {
                let cell = ((wide - 18.) / columns as f32).floor();
                let cells = buttons.into_iter().map(|b| div().h(px(cell)).w(px((high - 18.) / rows as f32)).flex().items_center().justify_center().child(b));
                card(back, line, &t).w(px(high)).h_full().p_2().flex().flex_col().flex_wrap().children(cells)
            } else if rows == 1 {
                card(back, line, &t).h(px(ui::big(HIGH))).px_2().flex().items_center().justify_between().children(buttons)
            } else {
                let cell = ((wide - 18.) / columns as f32).floor();
                let cells = buttons.into_iter().zip(&tools).enumerate().map(|(i, (b, tool))| {
                    let line = (tool.1 && i % columns > 0).then(|| div().absolute().left_0().top_1_2().mt(px(-10.)).h_5().w(px(1.)).bg(t.faint(0.25)));
                    div().relative().w(px(cell)).h(px((high - 18.) / rows as f32)).flex().items_center().justify_center().child(b).children(line)
                });
                card(back, line, &t).h(px(high)).p_2().flex().flex_wrap().children(cells)
            }
        };
        let options = (r.writing.is_none() && reading.is_none()).then(|| {
            // For a new highlight, what was picked last.
            let style = shown.map_or(&self.settings.highlight_style, |h| &h.style).clone();
            let color = shown.map(|h| &h.color).or(self.settings.highlight_styles.get(&style)).cloned().unwrap_or_default();
            let everywhere = shown.filter(|h| !r.fixed && !h.text.is_empty()).map(|h| (h.id.clone(), h.global));
            self.render_options(&style, &color, everywhere, back, line, vertical, cx)
        });
        // Glass has none.
        let back = if crate::glass::glass(Kind::Menu, &t).is_some() { gpui::transparent_black() } else { back };
        if vertical {
            // By the start of what is selected, on the side with more room.
            let (before, after) = (first.x - 6., first.x + first.width + 6.);
            let on_left = first.x > width - first.x - first.width;
            let middle = (first.y + first.height / 2.).clamp(16., (height - 16.).max(16.));
            let top = (middle - wide / 2.).clamp(aside, (height - wide - aside).max(aside));
            let triangle = arrow_aside(on_left, back).top(px(middle - top - 7.));
            let popup = div().absolute().top(px(top)).h(px(wide)).flex().gap(px(ui::big(7.) + 1.));
            return Some(ui::moves("popup", ui::How::Side(middle - top, on_left), crate::motion::MENU, if on_left {
                popup.right(px(width - before + 6.)).children(options).child(inside).child(triangle.right(px(-6.)))
            } else {
                popup.left(px(after + 6.)).child(inside).children(options).child(triangle.left(px(-6.)))
            }));
        }
        let triangle = arrow(up, back).left(px(middle - left - 7.));
        let grows = |popup| ui::moves(("popup", up as usize), ui::How::Tip(middle - left, up), crate::motion::MENU, popup);
        let popup = div().absolute().left(px(left)).w(px(wide)).flex().flex_col().gap(px(ui::big(7.) + 1.));
        Some(if up {
            grows(popup.bottom(px(height - above)).children(options).child(inside).child(triangle.bottom(px(-6.))))
        } else {
            grows(popup.top(px((below + 6.).min((height - high - aside).max(0.)))).child(inside).children(options).child(triangle.top(px(-6.))))
        })
    }

    /// The styles and colors under the popup of a highlight.
    #[allow(clippy::too_many_arguments)]
    fn render_options(&self, style: &str, color: &str, everywhere: Option<(String, bool)>, back: Hsla, line: Hsla, vertical: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let styles = ["highlight", "underline", "squiggly"].map(|name| {
            let on = name == style;
            let own = if on { color.to_owned() } else { self.settings.highlight_styles.get(name).cloned().unwrap_or_else(|| "yellow".into()) };
            let shade = theme::highlight(&own);
            let letter = div().size(px(ui::big(16.))).flex().items_center().justify_center().text_size(px(16.)).line_height(px(16.)).child("A");
            div()
                .id(name)
                .role(gpui::Role::Button)
                .aria_label(match name {
                    "highlight" => "Highlight",
                    "underline" => "Underline",
                    _ => "Squiggly",
                })
                .size(px(ui::big(30.)))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(back)
                .when(on, |el| el.border_2().border_color(t.text))
                .when(!on, |el| el.border_1().border_color(line))
                .cursor_pointer()
                .child(if name == "highlight" {
                    letter.rounded(px(2.)).bg(shade).text_color(theme::hsla(0x1f2937))
                } else {
                    let under = canvas(|_, _, _| (), move |b, _, window, _| mark(name, shade, 1., b, false, window));
                    letter.relative().child(under.absolute().top_0().h_full().left(px(ui::big(8.) - 5.5)).w(px(11.)))
                })
                .on_click(cx.listener(move |this, _, _, cx| this.restyle(name, &own, cx)))
        });
        let style = style.to_owned();
        let colors = COLORS.map(|(name, _)| {
            let (on, style) = (name == color, style.clone());
            div()
                .id(name)
                .role(gpui::Role::Button)
                .aria_label(name)
                .size(px(ui::big(16.)))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(theme::highlight(name))
                .cursor_pointer()
                .when(on, |el| el.child(icon("FaCheck", ui::big(10.), theme::hsla(0x171717))))
                .on_click(cx.listener(move |this, _, _, cx| this.restyle(&style, name, cx)))
        });
        let own = self.settings.user_highlight_colors.iter().enumerate().map(|(i, c)| {
            let (on, style, hex) = (c.hex == color, style.clone(), c.hex.clone());
            let el = div().id(("own", i)).role(gpui::Role::Button).aria_label(c.label.clone().unwrap_or_else(|| hex.clone()));
            el.size(px(ui::big(16.))).flex_none().flex().items_center().justify_center().rounded_full().bg(theme::highlight(&hex)).cursor_pointer()
                .when(on, |el| el.child(icon("FaCheck", ui::big(10.), theme::hsla(0x171717))))
                .on_click(cx.listener(move |this, _, _, cx| this.restyle(&style, &hex, cx)))
        });
        let own: Vec<_> = own.collect();
        let everywhere = everywhere.map(|(id, on)| {
            let says = "Apply to every occurrence in the book";
            div().id(says).role(gpui::Role::Button).aria_label(says).tooltip(ui::tip(says, &t)).flex_none().size(px(ui::big(30.))).flex().items_center().justify_center().rounded_full().border_1().border_color(line)
                .bg(if on && t.eink { t.text } else { back }).cursor_pointer()
                .child(icon("MdLibraryAddCheck", ui::big(16.), if !on { t.faint(0.8) } else if t.eink { t.base100 } else { t.primary }))
                .on_click(cx.listener(move |this, _, _, _| this.ask(Ask::Global(id.clone()))))
        });
        if vertical {
            let strip = div().w(px(ui::big(30.))).py(px(ui::big(8.))).flex().flex_col().items_center().gap(px(ui::big(6.))).rounded_full().border_1().border_color(line).bg(back).id("colors").max_h(px(ui::big(178.))).overflow_y_scroll();
            return div().occlude().h_full().flex().flex_col().items_center().justify_between().child(div().flex().flex_col().gap(px(ui::big(8.))).children(styles)).children(everywhere).child(strip.children(colors).children(own));
        }
        div()
            .occlude()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(ui::big(8.)))
            .child(div().flex_none().flex().gap(px(ui::big(8.))).children(styles))
            .children(everywhere)
            .child(div().min_w_0().h(px(ui::big(30.))).px(px(ui::big(8.))).flex().items_center().gap(px(ui::big(6.))).rounded_full().border_1().border_color(line).bg(back).id("colors").max_w(px(ui::big(178.))).overflow_x_scroll().children(colors).children(own))
    }
}

pub fn popup_color(t: &Theme) -> Hsla {
    if t.dark || t.eink { t.base100 } else { t.base300 }
}

fn card(back: Hsla, line: Hsla, t: &Theme) -> Div {
    div()
        .occlude()
        .rounded_lg().curved(20.)
        .border_1()
        .border_color(line)
        .bg(back)
        .raised(t, Styled::shadow_2xl)
        .glassy(Kind::Menu, t)
        .text_size(px(14.))
        .font_weight(FontWeight::NORMAL)
}
