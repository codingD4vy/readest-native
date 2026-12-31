//! Around a page whose lines go down: the chapter's title at its right and where the reader is at its left, as text that goes
//! down too, and the frame that Readest calls Double Border.

use crate::{
    Readest,
    reader::{Reader, Said, Shot},
    theme,
};
use gpui::{AnyElement, RenderImage, div, img, prelude::*, px};
use readest_core::{section, style::Geometry};
use std::{fmt::Write, sync::Arc};

/// How wide the frame's strips are at its sides.
const STRIP: f32 = 32.;

/// A strip beside the text, by what is written on it.
pub type Strips = std::cell::RefCell<Vec<(String, Arc<RenderImage>)>>;

impl Reader {
    /// The lines of this book go down.
    pub fn vertical(&self) -> bool {
        self.page.as_ref().is_some_and(|p| p.vertical)
    }

    /// The page's size as it is laid out, where a line goes across.
    pub fn lying(&self) -> (f32, f32) {
        let (width, height) = (self.style.width, self.style.height);
        if self.vertical() { (height, width) } else { (width, height) }
    }

    /// Where the text is, or a page that has its own margins.
    pub fn text_area(&self) -> [f32; 4] {
        let (w, h, s) = (self.style.width, self.style.height, &self.style.settings);
        if self.fixed {
            return [0., 0., w, h];
        }
        if self.vertical() {
            let ((right, left), top, bottom) = (Geometry::sides(s), s.compact_margin_top_px * 1.5, s.compact_margin_bottom_px * 1.5);
            return [left, top, w - left - right, h - top - bottom];
        }
        let g = Geometry::new(&self.style);
        [g.beside.0, g.text_top, w - g.beside.0 - g.beside.1, g.text_height]
    }
}

impl Readest {
    /// What is written at the right and at the left, and where: from the left, from the top, how wide, how high.
    pub fn strips(&self, page: &Shot, clear: [f32; 2]) -> Vec<(Arc<RenderImage>, [f32; 4])> {
        let (t, r) = (self.theme, self.reader.as_ref().expect("an open book"));
        let s = &r.style.settings;
        let Said { title, left, clock, battery, place } = self.said(page);
        let (top, bottom) = (s.compact_margin_top_px * 1.5, s.compact_margin_bottom_px * 1.5);
        // Reserve the final height once so animation never rasterizes a new strip per frame.
        let (top, bottom) = (top.max(clear[0]), bottom.max(clear[1]));
        let long = r.style.height - top - bottom;
        if long <= 0. { return Vec::new(); }
        // The 32 px of the margin next to the text, or all of it where it is narrower; or the frame's.
        let band = |margin: f32| {
            let high = margin.max(16.);
            if s.double_border { (margin, STRIP) } else { (high - high.min(STRIP), high.min(STRIP)) }
        };
        let size = if s.header_footer_font_size > 0. { s.header_footer_font_size } else { 12. };
        let (color, weight) = (theme::written(self.around_color()), if t.eink { 400 } else { 300 });
        let text = |s: &str| s.replace('&', "&amp;").replace('<', "&lt;");
        let style = format!("<style>body{{margin:0}} div{{white-space:nowrap}} .l{{display:flex;align-items:center;height:100vh;width:100vw;font:{weight} {size}px/1.25 Inter;color:#{color:06x}}} .z{{flex:1;min-width:0;overflow:hidden}}</style>");
        let mut out = Vec::new();
        if let Some(title) = title {
            let (off, wide) = band(s.margin_right_px);
            let html = format!("{style}<div class=l><div style='max-width:85%;overflow:hidden'>{}</div></div>", text(&title));
            out.push((self.strip(html, long, wide), [r.style.width - off - wide, top, wide, long]));
        }
        if !s.show_footer {
            return out;
        }
        let mut html = format!("{style}<div class=l style='gap:{}px'>", if s.show_sticky_progress_bar { 12 } else { 8 });
        let zone = if s.show_sticky_progress_bar {
            let _ = write!(html, "<div style='flex:1;height:6px;border:1px solid #{color:06x}66;border-radius:4px;position:relative;overflow:hidden'><div style='width:{}%;height:6px;border-radius:4px;background:#{color:06x}80'></div>", page.progress * 100.);
            for at in r.ticks.iter() {
                let _ = write!(html, "<div style='position:absolute;top:0;bottom:0;width:1px;left:{}%;background:#{color:06x}66'></div>", at * 100.);
            }
            html += "</div>";
            "<div style='"
        } else {
            "<div class=z style='"
        };
        if let Some(left) = left {
            let _ = write!(html, "{zone}'>{}</div>", text(&crate::words::said(&left)));
        }
        html += "<div style='display:flex;align-items:center;gap:8px'>";
        if let Some(clock) = clock {
            let _ = write!(html, "<div>{}</div>", text(&clock));
        }
        if let Some(level) = battery {
            let number = if s.show_battery_percentage { level.to_string() } else { String::new() };
            let _ = write!(
                html,
                "<div style='position:relative;width:25px;height:12px'><svg style='position:absolute;left:0;top:0' width='25' height='12' viewBox='0 0 25 12'><g fill='#{color:06x}'><rect x='.5' y='.5' width='21' height='11' rx='2' fill='none' stroke='#{color:06x}' stroke-opacity='.75'/>\
                <rect x='.5' y='.5' width='{}' height='11' rx='1' fill-opacity='.3'/><path d='M23 4V8C23.8 8 24 7 24 6C24 5 23.8 4 23 4Z' fill-opacity='.75'/></g></svg>\
                <div style='position:absolute;left:0;top:0;width:22px;text-align:center;font:500 8px/12px Inter'>{number}</div></div>",
                level as f32 * 0.21,
            );
        }
        let _ = write!(html, "</div>{zone};text-align:right'>{}</div></div>", text(&place.unwrap_or_default()));
        let (off, wide) = band(s.margin_left_px);
        out.push((self.strip(html, long, wide), [off, top, wide, long]));
        out
    }

    /// A strip is painted when what is on it is new.
    fn strip(&self, html: String, long: f32, wide: f32) -> Arc<RenderImage> {
        let r = self.reader.as_ref().expect("an open book");
        let mut made = r.strips.borrow_mut();
        let key = format!("{long} {wide} {html}");
        let i = made.iter().position(|m| m.0 == key).unwrap_or_else(|| {
            // Those of the pages a turn is between.
            if made.len() > 7 {
                made.remove(0);
            }
            made.push((key, crate::reader::picture(section::label_down(&html, long, wide, r.style.scale))));
            made.len() - 1
        });
        made[i].1.clone()
    }

    pub fn render_strips(&self, page: &Shot, clear: [f32; 2], moves: [bool; 2], shown: f32) -> Vec<AnyElement> {
        let width = self.reader.as_ref().expect("an open book").style.width;
        let strips = self.strips(page, clear).into_iter().map(|(image, [x, y, w, h])| {
            let footer = x < width / 2.;
            let alpha = if moves[footer as usize] { 1. } else { (1. - 2. * shown).max(0.) };
            img(image).absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).opacity(alpha).into_any_element()
        });
        self.double_border().into_iter().chain(strips).collect()
    }

    /// Two lines around the text, and one beside each strip.
    fn double_border(&self) -> Option<AnyElement> {
        const AROUND: f32 = 10.;
        let s = &self.reader.as_ref()?.style.settings;
        if !s.double_border {
            return None;
        }
        let color = theme::hsla(if s.border_color == "black" { 0 } else { 0xff0000 });
        let right = if s.show_header { s.margin_right_px } else { s.compact_margin_right_px };
        let left = if s.show_footer { s.margin_left_px } else { s.compact_margin_left_px };
        let (top, bottom) = (s.compact_margin_top_px, s.compact_margin_bottom_px);
        let strip = |shows: bool| if shows { STRIP } else { 0. };
        let line = || div().absolute().border_color(color);
        let high = |el: gpui::Div| el.top(px(top)).bottom(px(bottom));
        Some(
            div()
                .absolute()
                .inset_0()
                .child(line().border(px(4.)).left(px(left - AROUND)).right(px(right - AROUND)).top(px(top - AROUND)).bottom(px(bottom - AROUND)))
                .child(high(line().border_1().left(px(left + strip(s.show_footer))).right(px(right + strip(s.show_header)))))
                .when(s.show_footer, |el| el.child(high(line().border_y_1().border_l_1().left(px(left)).w(px(STRIP)))))
                .when(s.show_header, |el| el.child(high(line().border_y_1().border_r_1().right(px(right)).w(px(STRIP)))))
                .into_any_element(),
        )
    }
}
