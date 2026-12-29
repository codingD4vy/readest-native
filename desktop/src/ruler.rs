//! The reading ruler: a band over the lines that are read, or a line under them, with the rest of
//! the page dimmed. Turning the page moves it on first, as long as there are lines left.

use crate::{Pull, Readest, motion::{Bezier, Moment, curve}, theme};
use gpui::{AnyElement, Context, CursorStyle, Hsla, MouseButton, Window, div, prelude::*, px};
use readest_core::{library::Settings, ruler::{self, Column, FIXED_LINE}, section::Rect};
use std::time::Duration;

const WAY: Duration = Duration::from_millis(600);
/// How it gets from one place to the next.
const EASE: Bezier = (0.25, 0.46, 0.45, 0.94);

#[derive(Default)]
pub struct Ruler {
    column: usize,
    /// The lines it is on.
    block: (f32, f32),
    /// Where it comes from, and since when.
    from: Option<(Rect, Moment)>,
    is: Rect,
    /// The page it was put on: how far through the book, and how it was laid out.
    page: Option<(f64, Vec<Column>)>,
    /// The strip moves, and then it goes to the first line, or the last.
    waits: Option<bool>,
}

fn count(s: &Settings) -> usize {
    if s.reading_ruler_style == "line" { 1 } else { s.reading_ruler_lines.max(1.) as usize }
}

fn room(s: &Settings, fixed: bool) -> f32 {
    if fixed { 0. } else { (s.default_font_size * s.line_height * 0.3).round() }
}

impl Ruler {
    pub fn has(&self, y: f32) -> bool {
        self.page.is_some() && self.is.y <= y && y <= self.is.y + self.is.height
    }

    pub fn high(&self) -> f32 {
        self.is.height
    }

    /// Where it is now, on its way.
    fn now(&self) -> (Rect, bool) {
        let Some((from, since)) = self.from else { return (self.is, false) };
        let part = since.past() / WAY.as_secs_f32();
        if part >= 1. {
            return (self.is, false);
        }
        let p = curve(EASE, part);
        let mix = |a: f32, b: f32| a + (b - a) * p;
        (Rect { x: mix(from.x, self.is.x), y: mix(from.y, self.is.y), width: mix(from.width, self.is.width), height: mix(from.height, self.is.height) }, true)
    }

    fn go(&mut self, to: Rect, glides: bool) {
        self.from = (glides && self.page.is_some()).then(|| (self.now().0, Moment::now()));
        self.is = to;
    }

    /// Around lines of a column.
    fn put(&mut self, (column, block): (usize, (f32, f32)), page: (f32, f32), s: &Settings, glides: bool) {
        let Some((_, columns)) = &self.page else { return };
        let room = room(s, false);
        let (left, right) = match columns.get(column).filter(|_| columns.len() > 1) {
            Some(c) => ((c.left - room).max(0.), (c.right + room).min(page.0)),
            None => (8., page.0 - 8.),
        };
        // Never higher than a line more than it is for: a heading may be large.
        let most = if s.reading_ruler_style == "line" { f32::MAX } else { ((count(s) + 1) as f32 * s.default_font_size * s.line_height).round() };
        let high = (block.1 - block.0 + 2. * room).min(most);
        let top = ((block.0 + block.1 - high) / 2.).max(0.);
        (self.column, self.block) = (column, block);
        self.go(Rect { x: left, y: top, width: right - left, height: high.min(page.1 - top) }, glides);
    }
}

impl Readest {
    /// Turns the page, once the ruler has been over all of it.
    pub fn turn(&mut self, by: isize) {
        if !self.turn_reflow(by) && !self.move_ruler(by > 0) {
            self.ask(readest_core::reader::Ask::Turn(by));
        }
    }

    /// A page came: it goes to its first lines, or going back to its last; and on the same page to the same lines.
    pub fn ruler_on_page(&mut self) {
        let s = &self.settings;
        let Some(r) = self.reader.as_mut() else { return };
        let (Some(page), size) = (r.page.clone(), r.lying()) else { return };
        if !s.reading_ruler_enabled {
            r.ruler = Ruler::default();
            return;
        }
        let was = r.ruler.page.replace((page.progress, page.columns.clone()));
        if r.fixed || page.columns.is_empty() {
            let high = count(s) as f32 * FIXED_LINE;
            let moved = was.as_ref().is_none_or(|w| w.0 != page.progress);
            if moved || r.ruler.is.height != high || r.ruler.is.width != size.0 - 16. {
                let top = if was.is_none() { s.reading_ruler_position / 100. * size.1 - high / 2. } else if moved { s.margin_top_px } else { r.ruler.is.y };
                r.ruler.go(Rect { x: 8., y: top.clamp(0., (size.1 - high).max(0.)), width: size.0 - 16., height: high }, was.is_some());
            }
            return;
        }
        let strip = page.strip.is_some();
        let to = match (&was, r.ruler.waits.take()) {
            (_, Some(on)) => ruler::end(count(s), on, &page.columns),
            // The strip goes under it.
            (Some(_), None) if strip => return,
            (Some((before, _)), None) if *before != page.progress => ruler::end(count(s), page.progress > *before, &page.columns),
            (Some((_, columns)), None) if *columns == page.columns => return,
            (Some(_), None) => ruler::next(r.ruler.column, (r.ruler.block.0, r.ruler.block.0), count(s), true, &page.columns),
            (None, None) => {
                let at = s.reading_ruler_position / 100. * size.1 - count(s) as f32 * s.default_font_size * s.line_height / 2.;
                ruler::next(0, (at, at), count(s), true, &page.columns)
            }
        };
        if let Some(to) = to {
            let glides = was.is_some_and(|w| w.0 != page.progress);
            r.ruler.put(to, size, s, glides);
        }
    }

    /// Goes on by a block of lines, or back. False when the page has to turn.
    pub fn move_ruler(&mut self, on: bool) -> bool {
        let s = &self.settings;
        let Some(r) = self.reader.as_mut().filter(|_| s.reading_ruler_enabled) else { return false };
        let (Some(page), size) = (r.page.clone(), r.lying()) else { return false };
        if r.fixed || page.columns.is_empty() {
            let is = r.ruler.is;
            let y = (is.y + if on { is.height } else { -is.height }).clamp(0., (size.1 - is.height).max(0.));
            if (y - is.y).abs() < 0.5 {
                return false;
            }
            r.ruler.go(Rect { y, ..is }, true);
            return true;
        }
        let Some(to) = ruler::next(r.ruler.column, r.ruler.block, count(s), on, &page.columns) else {
            r.ruler.waits = page.strip.is_some().then_some(on);
            return false;
        };
        if page.strip.is_some() {
            // One that doesn't fit is scrolled to.
            let (half, middle) = ((to.1.1 - to.1.0) / 2. + room(s, false), (to.1.0 + to.1.1) / 2.);
            if middle - half < 0. || middle + half > size.1 {
                r.ruler.waits = Some(on);
                return false;
            }
        }
        r.ruler.put(to, size, s, true);
        true
    }

    pub fn drag_ruler(&mut self, from: (f32, f32), to: f32) {
        let Some(r) = &mut self.reader else { return };
        let y = (from.1 + to - from.0).clamp(0., (r.lying().1 - r.ruler.is.height).max(0.));
        r.ruler.from = None;
        r.ruler.is.y = y;
        let room = room(&self.settings, r.fixed);
        r.ruler.block = (y + room, y + r.ruler.is.height - room);
    }

    /// Let go of: that is where it is the next time.
    pub fn ruler_dragged(&mut self) {
        let Some(r) = &self.reader else { return };
        let at = (r.ruler.is.y + r.ruler.is.height / 2.) / r.lying().1.max(1.) * 100.;
        self.set(|s| s.reading_ruler_position = at.clamp(0., 100.));
    }

    /// What is behind the text in the band, where the ruler has a color.
    pub fn ruler_tint(&self) -> Option<(Rect, Hsla)> {
        let (s, t) = (&self.settings, &self.theme);
        let r = self.reader.as_ref().filter(|r| r.ruler.page.is_some())?;
        if !s.reading_ruler_enabled || s.reading_ruler_style == "line" || s.reading_ruler_color == "transparent" || t.eink && !s.is_color_eink {
            return None;
        }
        let is = r.ruler.now().0;
        Some((if r.vertical() { is.upright(r.style.width) } else { is }, theme::hsla(tinted(t.paper, &s.reading_ruler_color, s.reading_ruler_opacity))))
    }

    pub fn render_ruler(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (s, t) = (&self.settings, self.theme);
        let r = self.reader.as_ref().filter(|r| s.reading_ruler_enabled && r.ruler.page.is_some() && r.note().is_none())?;
        let (is, moves) = r.ruler.now();
        if moves {
            window.request_animation_frame();
        }
        // It is worked out where a line goes across, and stands upright in a vertical book.
        let ((width, height), vertical) = (r.lying(), r.vertical());
        let place = move |x: f32, y: f32, w: f32, h: f32| {
            let r = Rect { x, y, width: w.max(0.), height: h.max(0.) };
            let r = if vertical { r.upright(height) } else { r };
            div().absolute().left(px(r.x)).top(px(r.y)).w(px(r.width)).h(px(r.height))
        };
        let app = cx.entity();
        let handle = |id: &'static str| {
            let app = app.clone();
            let edge = if vertical { div().top_0().bottom_0().w_4().cursor(CursorStyle::ResizeLeftRight) } else { div().left_0().right_0().h_4().cursor(CursorStyle::ResizeUpDown) };
            edge.id(id).absolute().occlude().child(crate::ui::finger()).on_mouse_down(MouseButton::Left, move |e, _, cx| {
                cx.stop_propagation();
                app.update(cx, |app, cx| {
                    app.pull = Some(Pull::Ruler(if vertical { -f32::from(e.position.x) } else { f32::from(e.position.y) }, is.y));
                    cx.notify();
                });
            })
        };
        let all = div().absolute().inset_0();
        if s.reading_ruler_style == "line" {
            let thick = s.reading_ruler_line_thickness;
            let y = (is.y + is.height - room(s, r.fixed)).clamp(0., height - thick);
            let color = if t.eink && !s.is_color_eink { t.text } else { theme::hsla(theme::read(&s.reading_ruler_line_color).unwrap_or(0x808080)).opacity(if t.eink { 1. } else { s.reading_ruler_opacity }) };
            let handle = handle("ruler");
            return Some(all.child(place(is.x, y, is.width, thick).bg(color).child(if vertical { handle.left(px(-8.)) } else { handle.top(px(-8.)) })).into_any_element());
        }
        let dim = t.page.opacity(s.reading_ruler_opacity.min(0.9));
        let shade = |x: f32, y: f32, w: f32, h: f32| place(x, y, w, h).bg(dim);
        // In columns those beside it are dimmed, too.
        let alone = r.page.as_ref().is_none_or(|p| p.columns.len() < 2);
        let (left, right) = if alone { (0., width) } else { (is.x, is.x + is.width) };
        let tinted = self.ruler_tint().is_some();
        let edge = if t.eink { Some(t.text) } else if tinted { None } else { Some(t.faint(0.55)) };
        Some(
            all.child(shade(0., 0., width, is.y))
                .child(shade(0., is.y + is.height, width, height - is.y - is.height))
                .child(shade(0., is.y, left, is.height))
                .child(shade(right, is.y, width - right, is.height))
                .child(
                    place(is.x, is.y, is.width, is.height).rounded(px(16.)).when_some(edge, |el, c| el.border_1().border_color(c)).map(|el| match vertical {
                        true => el.child(handle("ruler-top").right(px(-8.))).child(handle("ruler-bottom").left(px(-8.))),
                        false => el.child(handle("ruler-top").top(px(-8.))).child(handle("ruler-bottom").bottom(px(-8.))),
                    }),
                )
                .into_any_element(),
        )
    }
}

/// The page's color as Readest's filter makes it: `sepia(o) saturate(2) hue-rotate(d)`.
fn tinted(paper: u32, color: &str, opacity: f32) -> u32 {
    let c = [16, 8, 0].map(|s| (paper >> s & 0xff) as f32 / 255.);
    let turn: f32 = match color { "green" => 70., "blue" => 135., "rose" => 225., _ => 0. };
    let by = |m: [[f32; 3]; 3], c: [f32; 3]| m.map(|row| (row[0] * c[0] + row[1] * c[1] + row[2] * c[2]).clamp(0., 1.));
    let k = 1. - opacity.clamp(0., 1.);
    let sepia = [
        [0.393 + 0.607 * k, 0.769 - 0.769 * k, 0.189 - 0.189 * k],
        [0.349 - 0.349 * k, 0.686 + 0.314 * k, 0.168 - 0.168 * k],
        [0.272 - 0.272 * k, 0.534 - 0.534 * k, 0.131 + 0.869 * k],
    ];
    let s = 2.;
    let saturate = [
        [0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s],
        [0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s],
        [0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s],
    ];
    let (sin, cos) = turn.to_radians().sin_cos();
    let rotate = [
        [0.213 + cos * 0.787 - sin * 0.213, 0.715 - cos * 0.715 - sin * 0.715, 0.072 - cos * 0.072 + sin * 0.928],
        [0.213 - cos * 0.213 + sin * 0.143, 0.715 + cos * 0.285 + sin * 0.140, 0.072 - cos * 0.072 - sin * 0.283],
        [0.213 - cos * 0.213 - sin * 0.787, 0.715 - cos * 0.715 + sin * 0.715, 0.072 + cos * 0.928 + sin * 0.072],
    ];
    by(rotate, by(saturate, by(sepia, c))).into_iter().fold(0, |all, v| all << 8 | (v * 255.).round() as u32)
}

#[cfg(test)]
mod tests {
    #[test]
    fn white_is_tinted() {
        let parts = |c: u32| [16, 8, 0].map(|s| c >> s & 0xff);
        // Half of sepia leaves 97 % of white's blue, and that made twice as strong 94 %.
        let [r, _, b] = parts(super::tinted(0xffffff, "yellow", 0.5));
        assert!(r == 255 && b == 240, "yellow has less blue: {r} {b}");
        let [r, g, _] = parts(super::tinted(0xffffff, "green", 0.5));
        assert!(g > r, "green: {r} {g}");
        assert_eq!(super::tinted(0x000000, "blue", 0.9), 0);
    }
}
