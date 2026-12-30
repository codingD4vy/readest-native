//! The bar beside a book that is one strip, as Chromium draws it for Readest: a grip between two arrows. Measured there.

use crate::{Readest, reader::Shot};
use gpui::{prelude::*, *};
use readest_core::{phone, reader::Ask};

/// How much of the window it takes.
pub const WIDE: f32 = 15.;
/// The arrows' boxes, which is as short as the grip gets, too.
const ARROW: f32 = 17.;

/// Where a grip is on its way, and how long it and the way are.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grip {
    at: f32,
    long: f32,
    way: f32,
    /// How much of the strip the way is for.
    of: f32,
}

impl Grip {
    /// For a window that sees `room` of a strip `of` long, from `at` on.
    fn new((at, of): (f32, f32), room: f32) -> Option<Self> {
        let way = room - 2. * ARROW;
        if of <= room + 1. || way <= ARROW {
            return None;
        }
        let long = (way * room / of).max(ARROW);
        Some(Self { at: ARROW + (way - long) * (at / (of - room)).clamp(0., 1.), long, way: way - long, of: of - room })
    }

    /// Where the strip is with the grip's start here.
    fn place(&self, start: f32) -> f32 {
        ((start - ARROW) / self.way).clamp(0., 1.) * self.of
    }
}

impl Readest {
    /// Whether a book's bar takes some of its room: beside it, or below it where it goes sideways.
    pub fn has_bar(&self) -> Option<bool> {
        let (s, r) = (&self.settings, self.reader.as_ref()?);
        (s.scrolled && !s.hide_scrollbar && !phone() && r.drawing.is_none()).then_some(r.fixed && s.scrolled_direction == "horizontal" || r.vertical())
    }

    pub fn render_bar(&self, page: &Shot, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (r, across) = (self.reader.as_ref()?, self.has_bar()?);
        let (top, room) = match page.strip_seen? {
            // From the left, where the strip goes that way from the right.
            (from, room) if page.vertical => (r.style.width - from - room, room),
            seen => if across { (0., r.style.width) } else { seen },
        };
        let grip = Grip::new(page.scrolls?, room)?;
        // From right to left it starts at the right.
        let back = across && r.rtl();
        let grip = if back { Grip { at: room - grip.at - grip.long, ..grip } } else { grip };
        // Keep the grip under the pointer while a distant PDF page is being prepared.
        let grip = match r.grip {
            Some((_, at)) if page.viewport.reflow.is_some() => Grip { at: at.clamp(ARROW, ARROW + grip.way), ..grip },
            _ => grip,
        };
        let color = self.theme.text.opacity(0.35);
        let held = r.grip.is_some();
        let this = cx.entity().downgrade();
        let along = move |b: Bounds<Pixels>, p: Point<Pixels>| f32::from(if across { p.x - b.origin.x } else { p.y - b.origin.y });
        let shape = canvas(|_, _, _| (), move |b, _, window, _| {
            // As it stands; lying, its sides are swapped.
            let part = |x: f32, y: f32, w: f32, h: f32| {
                let ((x, y), (w, h)) = if across { ((y, x), (h, w)) } else { ((x, y), (w, h)) };
                Bounds::new(b.origin + point(px(x), px(y)), size(px(w), px(h)))
            };
            window.paint_quad(fill(part(3., grip.at, 9., grip.long), color).corner_radii(px(4.5)));
            for (tip, base) in [(6.3, 11.), (room - 7.3, room - 12.)] {
                let at = |x: f32, y: f32| b.origin + if across { point(px(y), px(x)) } else { point(px(x), px(y)) };
                let mut arrow = PathBuilder::fill();
                arrow.add_polygon(&[at(7.5, tip), at(12., base), at(3., base)], true);
                if let Ok(arrow) = arrow.build() {
                    window.paint_path(arrow, color);
                }
            }
            if held {
                let (that, done) = (this.clone(), this.clone());
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = that.update(cx, |this, cx| this.pull_bar(along(b, e.position), grip, e.pressed_button == Some(MouseButton::Left), cx));
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = done.update(cx, |this, cx| this.pull_bar(0., grip, false, cx));
                    }
                });
            }
        });
        let start = self.reader.as_ref()?.area.clone();
        let press = cx.listener(move |this, e: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            let Some(r) = &mut this.reader else { return };
            let at = f32::from(if across { e.position.x - start.get().origin.x } else { e.position.y - start.get().origin.y }) - top;
            // Chromium: an arrow goes 40 px, and beside the grip it is most of a window.
            let step = if at < ARROW { -40. } else if at > room - ARROW { 40. } else if at < grip.at { -room * 0.875 } else if at > grip.at + grip.long { room * 0.875 } else { 0. };
            if step == 0. {
                r.grip = Some((at - grip.at, grip.at));
            } else if across {
                r.across.push(step);
            } else {
                r.glide.push(step);
            }
            cx.notify();
        });
        // ponytail: an arrow or the way beside the grip goes on by one step a press; Chromium repeats it while held.
        let bar = div().id("scrollbar").absolute().occlude().cursor(CursorStyle::Arrow).child(shape.size_full()).on_mouse_down(MouseButton::Left, press);
        Some(if across { bar.left(px(top)).bottom_0().w(px(room)).h(px(WIDE)) } else { bar.right_0().top(px(top)).w(px(WIDE)).h(px(room)) }.into_any_element())
    }

    fn pull_bar(&mut self, at: f32, grip: Grip, held: bool, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        if let Some((from, _)) = r.grip.filter(|_| held) {
            r.grip = Some((from, at - from));
            let to = grip.place(at - from);
            let back = r.rtl() && r.page.as_ref().is_some_and(|p| p.sideways);
            r.ask(Ask::ScrollTo(if back { grip.of - to } else { to }));
        } else {
            r.grip = None;
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::Grip;

    #[test]
    fn the_grip_is_where_chromium_has_it() {
        // A PDF 67076 px long in a window of 800, and a chapter of 8718 in one of 756, both 3000 px down.
        let pdf = Grip::new((3004., 67076.), 800.).unwrap();
        assert!((pdf.at - 51.).abs() < 0.5 && pdf.long == 17., "{pdf:?}");
        let chapter = Grip::new((3000., 8718.), 756.).unwrap();
        assert!((chapter.at - 265.).abs() < 0.7 && (chapter.long - 62.).abs() < 0.7, "{chapter:?}");
        assert!((chapter.place(chapter.at) - 3000.).abs() < 0.1);
        assert_eq!(Grip::new((0., 700.), 756.), None);
    }
}
