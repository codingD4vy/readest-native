//! A round swatch that opens a square, a bar and a box to pick a color with: react-colorful's, as in Readest.

use crate::{
    Menu, Readest,
    field::{Field, Typed},
    theme,
    ui::{self, Raised},
};
use gpui::{
    Anchor, Bounds, Context, DispatchPhase, Div, Entity, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, SharedString, Subscription, canvas,
    div, fill, hsla, linear_color_stop, linear_gradient, point, prelude::*, px, size,
};
use std::rc::Rc;

type Set = Rc<dyn Fn(&mut Readest, u32, &mut Context<Readest>)>;

pub struct Picker {
    color: u32,
    /// Hue, saturation and value of it. Black has a hue here.
    hsv: [f32; 3],
    hex: Entity<Field>,
    set: Set,
    /// For a color that counts once the picker closes.
    done: Option<Set>,
    _typed: Subscription,
}

fn to_hsv(color: u32) -> [f32; 3] {
    let [r, g, b] = theme::bytes(color).map(|c| f32::from(c) / 255.);
    let (most, least) = (r.max(g).max(b), r.min(g).min(b));
    let d = most - least;
    let hue = match () {
        _ if d == 0. => 0.,
        _ if most == r => ((g - b) / d).rem_euclid(6.),
        _ if most == g => (b - r) / d + 2.,
        _ => (r - g) / d + 4.,
    };
    [hue / 6., if most == 0. { 0. } else { d / most }, most]
}

fn from_hsv([h, s, v]: [f32; 3]) -> u32 {
    let part = |n: f32| {
        let k = (n + h * 6.) % 6.;
        ((v - v * s * k.min(4. - k).clamp(0., 1.)) * 255.).round() as u32
    };
    part(5.) << 16 | part(3.) << 8 | part(1.)
}

pub fn hex(color: u32) -> String {
    format!("#{color:06x}")
}

impl Readest {
    /// Hands over what was picked, once the picker is closed.
    pub fn picked(&mut self, cx: &mut Context<Self>) {
        if matches!(self.menu, Some(Menu::Color(_))) {
            return;
        }
        if let Some(p) = self.picker.take()
            && let Some(done) = p.done
        {
            done(self, p.color, cx);
        }
    }

    /// A color to pick, which counts once the picker closes. With the dropper beside it.
    pub fn color_adder(&self, id: &'static str, label: &'static str, color: u32, cx: &mut Context<Self>, done: impl Fn(&mut Self, u32, &mut Context<Self>) + 'static) -> Div {
        let done: Set = Rc::new(done);
        // The one being picked is seen on the button.
        let shown = self.picker.as_ref().filter(|_| self.menu == Some(Menu::Color(id.into()))).map_or(color, |p| p.color);
        self.color_button(id.into(), label.into(), shown, false, Rc::new(|_, _, _| ()), Some(done), cx)
    }
    fn pick_color(&mut self, hsv: [f32; 3], cx: &mut Context<Self>) {
        let Some(p) = &mut self.picker else { return };
        (p.hsv, p.color) = (hsv, from_hsv(hsv));
        let (field, color, set) = (p.hex.clone(), p.color, p.set.clone());
        field.update(cx, |f, cx| f.set(hex(color), cx));
        set(self, color, cx);
        cx.notify();
    }

    /// The color something has, on a button to pick another.
    pub fn color_input(
        &self, id: impl Into<SharedString>, label: impl Into<SharedString>, color: u32, square: bool, cx: &mut Context<Self>,
        set: impl Fn(&mut Self, u32, &mut Context<Self>) + 'static,
    ) -> Div {
        self.color_button(id.into(), label.into(), color, square, Rc::new(set), None, cx)
    }

    #[allow(clippy::too_many_arguments)]
    fn color_button(&self, id: SharedString, label: SharedString, color: u32, square: bool, set: Set, done: Option<Set>, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let open = self.menu == Some(Menu::Color(id.clone()));
        let dropper = done.is_some();
        let key = id.clone();
        let swatch = div()
            .id(id.clone())
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .tooltip(ui::tip(label, &t))
            .map(|el| if square { el.size_8().rounded_md().border_1().border_color(t.faint(0.2)) } else { el.size_7().rounded_full().border_2().border_color(t.base300).raised(&t, Styled::shadow_xs) })
            .bg(theme::hsla(color))
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                let field = cx.new(|cx| Field::new("#", cx));
                field.update(cx, |f, cx| f.set(hex(color), cx));
                let typed = cx.subscribe(&field, |this, field, typed: &Typed, cx| {
                    let read = theme::read(field.read(cx).text());
                    if let (Typed::Changed, Some(color), Some(p)) = (typed, read, &mut this.picker) && p.color != color {
                        (p.color, p.hsv) = (color, to_hsv(color));
                        let set = p.set.clone();
                        set(this, color, cx);
                        cx.notify();
                    }
                });
                this.picker = Some(Picker { color, hsv: to_hsv(color), hex: field, set: set.clone(), done: done.clone(), _typed: typed });
                this.menu = Some(Menu::Color(id.clone()));
                cx.notify();
            }));
        let swatch = match square || t.eink {
            true => swatch.into_any_element(),
            false => ui::presses(key, [1.1, 1.1], 150., crate::motion::TAILWIND, swatch).into_any_element(),
        };
        let swatch = div().flex().items_center().gap(px(6.)).child(swatch).when(dropper, |el| el.child(div().size_7().flex().items_center().justify_center().child(ui::icon("CgColorPicker", 20., t.faint(0.6)))));
        div().relative().child(swatch).when(open, |el| el.children(self.picker.as_ref().map(|p| ui::drop_down(Anchor::TopRight, self.render_picker(p, cx)))))
    }

    /// The square and the bar to pick a color on.
    fn render_picker(&self, p: &Picker, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let [h, s, v] = p.hsv;
        let this = cx.entity().downgrade();
        let ring = move |at: gpui::Point<Pixels>, color: Hsla, window: &mut gpui::Window| {
            let place = Bounds::new(at - point(px(10.), px(10.)), size(px(20.), px(20.)));
            window.paint_quad(fill(place, color).corner_radii(px(10.)).border_widths(px(2.)).border_color(gpui::white()));
        };
        // Held once pressed, it follows the pointer past its edges too.
        let area = move |id: &'static str, paint: fn(Bounds<Pixels>, f32, &mut gpui::Window), at: (f32, f32), color: Hsla, to: fn([f32; 3], f32, f32) -> [f32; 3]| {
            let this = this.clone();
            canvas(|_, _, _| (), move |b, _, window, cx| {
                let held = window.use_keyed_state(id, cx, |_, _| false);
                paint(b, h, window);
                ring(b.origin + point(b.size.width * at.0, b.size.height * at.1), color, window);
                let go = move |p: gpui::Point<Pixels>, cx: &mut gpui::App| {
                    let part = |v: Pixels, of: Pixels| (v / of).clamp(0., 1.);
                    let (x, y) = (part(p.x - b.origin.x, b.size.width), part(p.y - b.origin.y, b.size.height));
                    let _ = this.update(cx, |this, cx| this.pick_color(to([h, s, v], x, y), cx));
                };
                let (press, drag, moved) = (held.clone(), held.clone(), go.clone());
                window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && e.button == MouseButton::Left && b.contains(&e.position) {
                        press.update(cx, |held, _| *held = true);
                        go(e.position, cx);
                    }
                });
                window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && *drag.read(cx) {
                        moved(e.position, cx);
                    }
                });
                window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture && *held.read(cx) {
                        held.update(cx, |held, _| *held = false);
                    }
                });
            })
        };
        let shades = area(
            "shades",
            |b, h, window| {
                let clear = |c: Hsla| c.opacity(0.);
                window.paint_quad(fill(b, hsla(h, 1., 0.5, 1.)));
                window.paint_quad(fill(b, linear_gradient(90., linear_color_stop(gpui::white(), 0.), linear_color_stop(clear(gpui::white()), 1.))));
                window.paint_quad(fill(b, linear_gradient(0., linear_color_stop(gpui::black(), 0.), linear_color_stop(clear(gpui::black()), 1.))));
            },
            (s, 1. - v),
            theme::hsla(p.color),
            |[h, ..], x, y| [h, x, 1. - y],
        );
        let hues = area(
            "hues",
            |b, _, window| {
                for n in 0..6 {
                    let part = Bounds::new(b.origin + point(b.size.width * (n as f32 / 6.), px(0.)), size(b.size.width / 6. + px(0.5), b.size.height));
                    let color = |n: i32| hsla(n as f32 / 6., 1., 0.5, 1.);
                    window.paint_quad(fill(part, linear_gradient(90., linear_color_stop(color(n), 0.), linear_color_stop(color(n + 1), 1.))));
                }
            },
            (h, 0.5),
            hsla(h, 1., 0.5, 1.),
            |[_, s, v], x, _| [x.min(0.9999), s, v],
        );
        ui::menu(&t)
            .w(px(220.))
            .child(div().relative().w_full().h(px(150.)).child(shades.size_full()).child(ui::finger()))
            .child(div().relative().mt(px(10.)).w_full().h(px(20.)).child(hues.size_full()).child(ui::finger()))
            .child(div().mt(px(10.)).child(ui::input(&p.hex, &t).h_9().py(px(7.))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_come_back_the_same() {
        for color in [0, 0xffffff, 0x486e8a, 0xff0000, 0x00ff7f, 0x1a1c1f, 0xbda0cc] {
            assert_eq!(from_hsv(to_hsv(color)), color, "{color:06x}");
        }
    }
}
