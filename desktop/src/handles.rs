//! A finger on the text: the word it rests on is selected, and the ends of what is selected, or of a highlight, are
//! pulled by their handles, on to the next page too. And two fingers on a PDF, which make it larger.

use crate::{Readest, reader::Reader, theme, ui};
use gpui::{
    AnyElement, Bounds, Context, Corners, CursorStyle, DispatchPhase, Hsla, LongPressEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PinchEvent, TouchPhase, Window,
    canvas, div, fill, point, prelude::*, px, size,
};
use readest_core::{phone, reader::Ask, section::Rect, style::Geometry};
use std::time::{Duration, Instant};

/// How long a corner is held for the page to turn, in ms.
const HOLDS: f32 = 500.;

/// An end of what is marked is pulled along.
pub struct Stretch {
    /// Of a highlight, not of what is selected.
    id: Option<String>,
    end: bool,
    /// How far from the text's end it was taken hold of; and where that end is now.
    grip: (f32, f32),
    at: (f32, f32),
    /// By a finger that rests here since it selected a word; and whether it went on.
    rests: Option<(f32, f32)>,
    went: bool,
}

/// The pointer is in a corner of the page with an end of what is selected: on the page turns there, or back.
pub struct Corner {
    on: bool,
    at: (f32, f32),
    since: Instant,
    turned: bool,
}

/// Two fingers make a PDF larger: its page as it was is drawn so until they are gone and it is made anew.
#[derive(Clone)]
pub struct Pinch {
    pub ratio: f32,
    /// Where they were at first, and where they are.
    from: (f32, f32),
    to: (f32, f32),
    /// They went far enough apart, or together, for it to be meant.
    pub meant: bool,
}

impl Pinch {
    /// Where that brings a part of the page.
    pub fn place(&self, r: &mut Rect) {
        let by = self.ratio;
        *r = Rect { x: self.to.0 + (r.x - self.from.0) * by, y: self.to.1 + (r.y - self.from.1) * by, width: r.width * by, height: r.height * by };
    }
}

/// The corner of the text a point is in, or has gone out at: whether that is where it goes on.
fn corner(r: &Reader, (x, y): (f32, f32)) -> Option<bool> {
    let (w, h) = (r.style.width, r.style.height);
    let g = Geometry::new(&r.style);
    let area = if r.fixed { [0., 0., w, h] } else { [g.beside.0, g.text_top, w - g.beside.0 - g.beside.1, g.text_height] };
    let [_, _, width, height] = area;
    if r.style.settings.scrolled || width <= 0. || height <= 0. || x < 0. || y < 0. || x > w || y > h {
        return None;
    }
    let (x, y) = (if r.rtl() { width - (x - area[0]) } else { x - area[0] }, y - area[1]);
    let (rx, ry) = ((width * 0.15).min(50.), (height * 0.15).min(50.));
    let within = |dx: f32, dy: f32| (dx / rx).powi(2) + (dy / ry).powi(2) <= 1.;
    if x > width || y > height || within(width - x, height - y) {
        Some(true)
    } else {
        (x < 0. || y < 0. || within(x, y)).then_some(false)
    }
}

impl Readest {
    pub fn pinched(&mut self, e: &PinchEvent, _: &mut Window, cx: &mut Context<Self>) {
        // What one finger began is not meant.
        if e.phase == TouchPhase::Started && let Some(swipe) = self.reader.as_mut().and_then(|r| r.swipe.take()) {
            self.swipe_ends(swipe, false);
        }
        let Some(r) = self.reader.as_mut().filter(|r| r.fixed && r.drawing.is_none()) else { return };
        let (at, zoom) = (r.at(e.position), r.page.as_ref().map_or(1., |p| p.zoom));
        if e.phase == TouchPhase::Started {
            r.stretch = None;
            r.pinch = Some(Pinch { ratio: 1., from: at, to: at, meant: false });
        }
        let Some(p) = &mut r.pinch else { return };
        p.ratio *= 1. + e.delta;
        if p.meant {
            (p.ratio, p.to) = (p.ratio.clamp(0.5 / zoom, 5. / zoom), at);
        } else if (p.ratio - 1.).abs() > 0.08 {
            *p = Pinch { ratio: 1., from: at, to: at, meant: true };
            let _ = r.asks.send(Ask::Spread(true));
        }
        if matches!(e.phase, TouchPhase::Ended | TouchPhase::Cancelled) {
            let to = (zoom * p.ratio * 100.).round() / 100.;
            if !p.meant || to == zoom || e.phase == TouchPhase::Cancelled {
                if r.pinch.take().is_some_and(|p| p.meant) {
                    r.ask(Ask::Spread(false));
                }
            } else {
                // Seen until the page is there as large as that.
                let held = [p.from, p.to];
                r.ask(Ask::Zoom(to, Some(held)));
                self.set(|s| s.zoom_level = to * 100.);
            }
        }
        cx.notify();
    }

    /// A finger rests on the page, and may go on from there. Whether it is taken.
    fn holds(&mut self, e: &LongPressEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(r) = &mut self.reader else { return false };
        let at = r.at(e.position);
        match e.phase {
            TouchPhase::Started => {
                if r.drawing.is_some() || r.over.is_some() || r.swipe.is_some() || r.pinch.is_some() {
                    return false;
                }
                if r.selection.is_some() || r.chosen.is_some() {
                    r.close_popups();
                }
                r.touched = true;
                r.stretch = Some(Stretch { id: None, end: true, grip: (0., 0.), at, rests: Some(at), went: false });
                r.ask(Ask::Hold(at.0, at.1));
                crate::device::ask("held", "");
            }
            TouchPhase::Moved => {
                let Some(s) = &mut r.stretch else { return false };
                s.went |= s.rests.is_some_and(|from| (at.0 - from.0).hypot(at.1 - from.1) > 10.);
                if s.went {
                    self.stretch_to(at, cx);
                }
            }
            _ => self.stretch_ends(window, cx),
        }
        cx.notify();
        true
    }

    fn stretch_to(&mut self, to: (f32, f32), cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let Some(s) = &mut r.stretch else { return };
        s.at = (to.0 - s.grip.0, to.1 - s.grip.1);
        let at = s.at;
        r.ask_stretch(false);
        r.note_corner(at);
        cx.notify();
    }

    pub fn stretch_ends(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        if r.stretch.as_ref().is_some_and(|s| s.rests.is_none() || s.went) {
            r.ask_stretch(true);
        }
        r.corner = None;
        if r.stretch.take().is_some_and(|s| s.rests.is_some()) {
            self.selected(window, cx);
        }
        cx.notify();
    }

    /// The last of what was selected is on its way: what is to happen to it then does.
    pub fn selected(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(40)).await;
            let _ = this.update_in(cx, |this, window, cx| this.quick_action(window, cx));
        })
        .detach();
    }

    /// Hears of a finger that rests on the page; and of a handle that is pulled, wherever the pointer goes.
    pub fn hears_hold(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (this, that) = (cx.entity().downgrade(), cx.entity().downgrade());
        let pulled = self.reader.as_ref().is_some_and(|r| r.stretch.as_ref().is_some_and(|s| s.rests.is_none()));
        let held = ui::held(move |e, window, cx| this.update(cx, |this, cx| this.holds(e, window, cx)).unwrap_or(false));
        let follows = canvas(|_, _, _| (), move |_, _, window, _| {
            let done = that.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = that.update(cx, |this, cx| {
                        let Some(r) = &this.reader else { return };
                        // Let go of outside of the window.
                        if e.pressed_button == Some(MouseButton::Left) { this.stretch_to(r.at(e.position), cx) } else { this.stretch_ends(window, cx) }
                    });
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = done.update(cx, |this, cx| this.stretch_ends(window, cx));
                }
            });
        });
        div().absolute().inset_0().child(held).when(pulled, |el| el.child(follows))
    }

    /// The handles, what is under a finger that pulls one, and the edges of a page that is about to turn.
    // ponytail: where a highlight goes on over the page's end its handle is at that end; Readest has none there.
    pub fn render_handles(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = self.theme;
        let mut out = self.render_corner(window, cx);
        let Some(r) = self.reader.as_ref().filter(|r| r.over.is_none() && r.writing.is_none() && r.note().is_none() && r.turning.is_none()) else { return out };
        let stretch = r.stretch.as_ref().filter(|s| s.rests.is_none());
        if r.stretch.is_some() != stretch.is_some() {
            return out;
        }
        let (rects, color) = match (r.shown(), &r.selection) {
            (Some(h), _) => (&h.rects, theme::highlight(&h.color)),
            (None, Some(s)) if r.touched || phone() => (&s.rects, theme::highlight(self.settings.highlight_styles.get(&self.settings.highlight_style).map_or("yellow", |c| c))),
            _ => return out,
        };
        let color = if t.eink { t.text } else { color };
        let (Some(first), Some(last)) = (rects.first(), rects.last()) else { return out };
        let ends = [(false, (first.x, first.y)), (true, (last.x + last.width, last.y + last.height))];
        if let Some(s) = stretch {
            out.push(self.text_handle(s.end, s.at, color, true, cx));
            if phone() && !t.eink {
                out.extend(self.render_loupe(s.at, color));
            }
        } else {
            out.extend(ends.map(|(end, at)| self.text_handle(end, at, color, false, cx)));
        }
        out
    }

    /// A line in the text with a ball at its end: above where it starts, and below where it ends.
    fn text_handle(&self, end: bool, at: (f32, f32), color: Hsla, held: bool, cx: &mut Context<Self>) -> AnyElement {
        let [wide, ball, stem] = [24., 16., 12.].map(ui::big);
        let high = wide + stem;
        let top = if end { at.1 - wide / 2. - stem / 8. } else { at.1 - wide };
        let shape = canvas(|_, _, _| (), move |b, _, window, _| {
            let part = |x: f32, y: f32, w: f32, h: f32| Bounds::new(b.origin + point(px(x), px(if end { y } else { high - y - h })), size(px(w), px(h)));
            window.paint_quad(fill(part(wide / 2. - 1., 0., 2., stem), color).corner_radii(px(1.)));
            window.paint_quad(fill(part((wide - ball) / 2., stem, ball, ball), color).corner_radii(px(ball / 2.)));
        });
        div()
            .id(if end { "handle-end" } else { "handle-start" })
            .absolute()
            .left(px(at.0 - wide / 2.))
            .top(px(top))
            .w(px(wide))
            .h(px(high))
            .child(shape.size_full())
            .when(!held, |el| {
                el.occlude()
                    .cursor(CursorStyle::OpenHand)
                    .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                        cx.stop_propagation();
                        let Some(r) = &mut this.reader else { return };
                        let on = r.at(e.position);
                        let id = r.shown().map(|h| h.id.clone());
                        r.stretch = Some(Stretch { id, end, grip: (on.0 - at.0, on.1 - at.1), at, rests: None, went: false });
                        cx.notify();
                    }))
                    .child(ui::finger())
            })
            .into_any_element()
    }

    /// The text under a finger, a little larger, above it.
    fn render_loupe(&self, at: (f32, f32), color: Hsla) -> Option<AnyElement> {
        const LARGER: f32 = 1.1;
        let r = self.reader.as_ref()?;
        let page = r.page.clone()?;
        let [gap, margin, radius] = [22., 8., 28.].map(ui::big);
        let (wide, high) = ((radius * 3.6).round(), radius * 2.);
        let left = (at.0 - wide / 2.).min(r.style.width - wide - margin).max(margin);
        let top = (at.1 - high - gap).min(r.style.height - high - margin).max(margin);
        let line = (high * 0.44).round();
        let inside = canvas(|_, _, _| (), move |b, _, window, _| {
            for tile in &page.tiles {
                // As the page has it, but around the middle of this.
                let own = crate::page::whole(tile, point(px(0.), px(0.)), window);
                let from = b.center() + point((own.origin.x - px(at.0)) * LARGER, (own.origin.y - px(at.1)) * LARGER);
                let place = Bounds::new(from, own.size.map(|v| v * LARGER));
                let _ = window.paint_image(b, place, Corners::all(b.size.height / 2.), tile.image.clone(), 0, false);
            }
        });
        let shadow = gpui::BoxShadow::new(px(0.), px(6.), gpui::black().opacity(0.28)).blur_radius(px(24.));
        Some(
            div()
                .absolute()
                .left(px(left))
                .top(px(top))
                .w(px(wide))
                .h(px(high))
                .rounded_full()
                .border(px(2.5))
                .border_color(color)
                .bg(theme::hsla(self.theme.paper))
                .shadow(vec![shadow])
                .child(inside.size_full())
                .child(div().absolute().left(px(wide / 2. - 3.5)).top(px((high - line) / 2. - 2.5)).w(px(2.)).h(px(line)).bg(color))
                .into_any_element(),
        )
    }

    /// Two edges fill while a corner is held; then the page turns, once until it is left again.
    fn render_corner(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = self.theme;
        let Some(r) = &mut self.reader else { return Vec::new() };
        let Some(c) = &mut r.corner else { return Vec::new() };
        let filled = if t.eink || c.turned { 1. } else { (c.since.elapsed().as_secs_f32() * 1000. / HOLDS).min(1.) };
        let (on, at, turned) = (c.on, c.at, c.turned);
        if !turned {
            window.request_animation_frame();
            if c.since.elapsed().as_secs_f32() * 1000. >= HOLDS {
                c.turned = true;
                if r.stretch.is_none() {
                    // What the mouse selects goes on from where it began, which is out of sight now.
                    r.press = None;
                    r.stretch = Some(Stretch { id: None, end: on, grip: (0., 0.), at, rests: None, went: true });
                }
                // Where it began is known by then, and so is what it goes on to.
                r.ask_stretch(false);
                r.ask(Ask::TurnSelecting(if on { 1 } else { -1 }));
                r.ask_stretch(false);
                cx.notify();
            }
        }
        let g = Geometry::new(&r.style);
        let (w, h) = (r.style.width, r.style.height);
        let [left, top, wide, high] = if r.fixed { [0., 0., w, h] } else { [g.beside.0, g.text_top, w - g.beside.0 - g.beside.1, g.text_height] };
        let color = t.text.opacity(if t.eink { 1. } else if turned { 0.75 } else { 0.35 });
        // On is to the right and down.
        let bar = |x: f32, y: f32, w: f32, h: f32| div().absolute().left(px(left + x)).top(px(top + y)).w(px(w)).h(px(h)).rounded_full().bg(color).into_any_element();
        let (long, tall) = (wide * filled, high * filled);
        if on { vec![bar(wide - 3., high - tall, 3., tall), bar(wide - long, high - 3., long, 3.)] } else { vec![bar(0., 0., 3., tall), bar(0., 0., long, 3.)] }
    }
}

impl Reader {
    fn ask_stretch(&self, done: bool) {
        let Some(s) = &self.stretch else { return };
        let words = s.rests.is_some();
        // Within the line, not at its edge.
        let inside = if words { 0. } else if s.end { -2. } else { 2. };
        self.ask(Ask::Stretch { id: s.id.clone(), end: s.end, to: (s.at.0, s.at.1 + inside), words, done });
    }

    /// Where the pointer is with what is selected.
    pub fn note_corner(&mut self, at: (f32, f32)) {
        match (corner(self, at), &mut self.corner) {
            (Some(on), Some(c)) if c.on == on => c.at = at,
            (to, c) => *c = to.map(|on| Corner { on, at, since: Instant::now(), turned: false }),
        }
    }
}
