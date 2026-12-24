//! Readest's Paging Animation, with its times and curves: Push and Slide move the pages themselves, Page
//! Curl and Page Flip a picture of one (see the core's `turn`).

use crate::{
    Readest,
    motion::{Bezier, curve, part},
    reader::{Said, Shot},
    theme,
};
use gpui::{AnyElement, App, BoxShadow, Context, Corners, RenderImage, Window, canvas, div, point, prelude::*, px};
use readest_core::{
    section,
    style::Geometry,
    turn::{Flip, Sheet, curl, mirror},
};
use std::{fmt::Write, sync::Arc, time::Instant};

/// Readest's names for them.
pub const STYLES: [(&str, &str); 4] = [("push", "Push"), ("slide", "Slide"), ("curl", "Page Curl"), ("flip", "Page Flip")];

const SLIDE: Bezier = (0.25, 0.46, 0.45, 0.94);
/// Of a PDF's pages that push each other.
const SETTLE: Bezier = (0.2, 0., 0.2, 1.);
/// So many pixels of moving paper are made anew for every frame at most; on a finer screen it is less sharp until it lies.
const MOST: f32 = 2_500_000.;

/// One page gives way to another.
pub struct Turning {
    from: Arc<Shot>,
    forward: bool,
    /// From the first frame on, so that none of it is missed.
    begun: Option<Instant>,
    flip: Option<(Flip, Instant)>,
    /// The page that moves, and of a spread what is under it, which is on its back.
    sheets: Option<(Sheet, Sheet)>,
    frame: Option<Arc<RenderImage>>,
}

impl Turning {
    pub fn new(from: Arc<Shot>, forward: bool) -> Self {
        Self { from, forward, begun: None, flip: None, sheets: None, frame: None }
    }

    /// Lets go of the last picture made.
    pub fn end(self, window: &mut Window, cx: &mut App) {
        if let Some(frame) = self.frame {
            cx.drop_image(frame, Some(window));
        }
    }
}

/// Readest lets the paper itself say when it lies.
fn flip(turn: &mut Turning) -> (bool, f32) {
    let (flip, last) = turn.flip.get_or_insert_with(|| (Flip::new(!turn.forward), Instant::now()));
    let passed = last.elapsed().as_secs_f32();
    *last = Instant::now();
    (flip.advance(passed), 0.)
}

impl Readest {
    /// Whether going from one page to the next is seen.
    pub fn turns_pages(&self) -> bool {
        let s = &self.settings;
        let whole = |p: &Shot| p.zoom <= 1. && s.zoom_mode == "fit-page";
        s.animated && !self.theme.eink && !s.scrolled && self.reader.as_ref().is_some_and(|r| !r.fixed || r.page.as_ref().is_some_and(|p| whole(p)))
    }

    /// The page area while one page gives way to another; none once the new one lies there.
    pub fn render_turn(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Vec<AnyElement>> {
        let r = self.reader.as_mut()?;
        let mut turn = r.turning.take()?;
        let (to, width, fixed) = (r.page.clone()?, r.style.width, r.fixed);
        let style = self.settings.page_turn_style.clone();
        let begun = *turn.begun.get_or_insert_with(Instant::now);
        let (moving, turned) = match style.as_str() {
            "flip" if !to.spread => flip(&mut turn),
            "curl" | "flip" => {
                let t = part(begun, 0., 450.);
                (t < 1., if t < 0.5 { 2. * t * t } else { 1. - (1. - t) * (1. - t) * 2. })
            }
            "slide" => {
                let t = part(begun, 0., 300.);
                (t < 1., curve(SLIDE, t))
            }
            _ if fixed => {
                let t = part(begun, 0., 240.);
                (t < 1., curve(SETTLE, t))
            }
            _ => {
                let t = part(begun, 0., 300.);
                (t < 1., 1. - (1. - t) * (1. - t))
            }
        };
        if !moving {
            turn.end(window, cx);
            return None;
        }
        window.request_animation_frame();
        let whole = |v: f32| px((v * window.scale_factor()).round() / window.scale_factor());
        let (from, forward, rtl) = (turn.from.clone(), turn.forward, to.rtl);
        let layers = match style.as_str() {
            "slide" => {
                // The page that goes, or comes back, is over the other, with a shadow about it.
                let ((under, over), away) = if forward { ((&to, &from), turned) } else { ((&from, &to), 1. - turned) };
                let shadow = BoxShadow { color: gpui::black().opacity(0.35), offset: point(px(0.), px(0.)), blur_radius: px(24.), spread_radius: px(0.), inset: false };
                vec![self.leaf(under, cx).into_any_element(), self.leaf(over, cx).left(whole(if rtl { width } else { -width } * away)).shadow(vec![shadow]).into_any_element()]
            }
            "curl" | "flip" => {
                let (moves, under) = if forward { (&from, &to) } else { (&to, &from) };
                if turn.sheets.is_none() {
                    let back = if to.spread { self.sheet(under, window, cx) } else { Sheet::new(1, 1, [0; 3]) };
                    let mut sheets = (self.sheet(moves, window, cx), back);
                    if rtl {
                        for sheet in [&mut sheets.0, &mut sheets.1] {
                            mirror(&mut sheet.pixels, sheet.width);
                        }
                    }
                    turn.sheets = Some(sheets);
                }
                let (page, back) = turn.sheets.as_ref().expect("made above");
                let mut pixels = match &turn.flip {
                    Some((flip, _)) => flip.draw(page),
                    None => curl(page, back, (width, self.reader.as_ref()?.style.height), if forward { turned } else { 1. - turned }, to.spread),
                };
                if rtl {
                    mirror(&mut pixels, page.width);
                }
                let picture = image::RgbaImage::from_raw(page.width as u32, page.height as u32, pixels).expect("a page's pixels");
                let picture = Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(picture)]));
                if let Some(last) = turn.frame.replace(picture.clone()) {
                    cx.drop_image(last, Some(window));
                }
                let paper = canvas(|_, _, _| (), move |b, _, window, _| drop(window.paint_image(b, b, Corners::default(), picture.clone(), 0, false)));
                vec![self.leaf(under, cx).into_any_element(), paper.absolute().inset_0().into_any_element()]
            }
            _ => {
                // Only the pages move: what is around them is the new one's at once.
                let way = if forward != rtl { -1. } else { 1. };
                let beside = |shot: &Arc<Shot>, x: f32| div().absolute().top_0().left(whole(x)).size_full().child(self.render_page(Some(shot.clone()), true)).into_any_element();
                let mut layers: Vec<_> = self.textured(self.theme.paper, cx).map(|t| t.into_any_element()).into_iter().collect();
                layers.extend([beside(&from, way * width * turned), beside(&to, way * width * (turned - 1.))]);
                layers.extend(self.render_around(&to, false));
                layers
            }
        };
        self.reader.as_mut()?.turning = Some(turn);
        Some(layers)
    }

    /// All of a page as it lies there.
    fn leaf(&self, shot: &Arc<Shot>, cx: &mut Context<Self>) -> gpui::Div {
        div()
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .bg(theme::hsla(self.theme.paper))
            .children(self.textured(self.theme.paper, cx))
            .child(self.render_page(Some(shot.clone()), true))
            .children(self.render_around(shot, false))
            .when(shot.bookmarked, |el| el.child(crate::page::ribbon()))
    }

    /// The same as pixels.
    fn sheet(&self, shot: &Arc<Shot>, window: &Window, cx: &mut Context<Self>) -> Sheet {
        let r = self.reader.as_ref().expect("an open book");
        let (t, s) = (self.theme, &r.style);
        let scale = s.scale * (MOST / (s.width * s.height * s.scale * s.scale)).sqrt().min(1.);
        // Blue first, as GPUI has its pictures.
        let color = |c: u32| { let [r, g, b] = theme::bytes(c); [b, g, r] };
        let mut sheet = Sheet::new((s.width * scale).round() as usize, (s.height * scale).round() as usize, color(t.paper));
        if let Some((image, fit)) = self.texture_here(t.paper, cx) {
            let own = image.size(0);
            crate::texture::places(&image, &fit, (s.width, s.height), |place, by| {
                let pixels = image.as_bytes(0).unwrap_or_default();
                sheet.lay((i32::from(own.width) as usize, i32::from(own.height) as usize, pixels), (place.0 * scale, place.1 * scale), by * scale);
            });
        }
        crate::page::flat(self, shot, scale, scale / window.scale_factor(), &mut sheet);
        if let Some(around) = self.around_as_html(shot) {
            let image = crate::reader::picture(section::label(&around, s.width, s.height, scale));
            let own = image.size(0);
            sheet.lay((i32::from(own.width) as usize, i32::from(own.height) as usize, image.as_bytes(0).unwrap_or_default()), (0., 0.), 1.);
        }
        sheet
    }

    /// The header and the footer, as `render_around` has them.
    // ponytail: without the ticks of the bar and the battery's outline, for the half second this is seen.
    fn around_as_html(&self, shot: &Shot) -> Option<String> {
        let (t, s) = (self.theme, &self.settings);
        let r = self.reader.as_ref()?;
        let Said { title, left, clock, battery, place } = self.said(shot);
        let (beside, size) = (if r.fixed { (24., 24.) } else { Geometry::new(&r.style).beside }, if s.header_footer_font_size > 0. { s.header_footer_font_size } else { 12. });
        let color = theme::written(self.around_color());
        let text = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;");
        let weight = if t.eink { 400 } else { 300 };
        let mut html = format!(
            "<style>body{{margin:0}} div{{white-space:nowrap}} .l{{position:absolute;left:{}px;right:{}px;display:flex;align-items:center;gap:8px;font:{weight} {size}px/1.5 Inter;color:#{color:06x}}} .z{{flex:1;min-width:0;overflow:hidden;text-overflow:ellipsis}}</style>",
            beside.0, beside.1,
        );
        if let Some(title) = title {
            let _ = write!(html, "<div class=l style='top:0;height:{}px'><div class=z>{}</div></div>", s.margin_top_px.max(18.), text(&title));
        }
        if s.show_footer {
            let _ = write!(html, "<div class=l style='bottom:0;height:{}px'>", s.margin_bottom_px.max(18.));
            let zone = if s.show_sticky_progress_bar {
                let _ = write!(html, "<div style='flex:1;height:6px;border:1px solid #{color:06x}66;border-radius:4px'><div style='width:{}%;height:6px;background:#{color:06x}80'></div></div>", shot.progress * 100.);
                "<div>"
            } else {
                "<div class=z>"
            };
            if let Some(left) = left {
                let _ = write!(html, "{zone}{}</div>", text(&left));
            }
            let status: Vec<_> = clock.into_iter().chain(battery.map(|b| b.to_string()).filter(|_| s.show_battery_percentage)).collect();
            let _ = write!(html, "<div>{}</div>{}<div style='text-align:right'>{}</div></div></div>", status.join(" "), zone, text(&place.unwrap_or_default()));
        }
        Some(html)
    }
}
