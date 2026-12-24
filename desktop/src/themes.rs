//! The editor of the reader's own themes: six colors and a name, as in Readest.

use crate::{
    Menu, Readest,
    field::{Field, Typed},
    theme::{self, Theme},
    ui::{self, Raised},
};
use gpui::{
    AnyElement, Bounds, Context, Div, DispatchPhase, Entity, FontWeight, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Subscription,
    canvas, div, fill, hsla, linear_color_stop, linear_gradient, point, prelude::*, px, size,
};
use readest_core::{
    library::now,
    replica::{Colors, CustomTheme, Modes},
    sync::Do,
};

/// Text, page and link: the light ones, then the dark.
type Six = [u32; 6];

const TEMPLATES: [Six; 3] = [
    [0x2b2b2b, 0xf3f3f3, 0x3c5a72, 0xd0d0d0, 0x1a1c1f, 0x486e8a],
    [0x3f2f3c, 0xf5ecf8, 0x7b5291, 0xd6cadd, 0x3a2c3d, 0xbda0cc],
    [0x2b2b2b, 0xdefcd9, 0x00796b, 0xc8e6c9, 0x273c33, 0x26a69a],
];

pub struct Editor {
    name: Entity<Field>,
    colors: Six,
    /// Hue, saturation and value of the color being picked. Black has a hue here.
    hsv: [f32; 3],
    hex: Entity<Field>,
    _heard: [Subscription; 2],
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

fn hex(color: u32) -> String {
    format!("#{color:06x}")
}

impl Readest {
    /// Opens the editor on a theme, or on a new one.
    pub fn edit_theme(&mut self, theme: Option<&CustomTheme>, cx: &mut Context<Self>) {
        let mut colors = TEMPLATES[now() as usize % TEMPLATES.len()];
        if let Some(t) = theme {
            let own = [&t.colors.light, &t.colors.dark].into_iter().flat_map(|c| [&c.fg, &c.bg, &c.primary]);
            colors.iter_mut().zip(own).for_each(|(c, own)| *c = theme::read(own).unwrap_or(*c));
        }
        let name = cx.new(|cx| Field::new("Custom Theme", cx));
        let label = theme.map_or("Custom", |t| &t.label).to_owned();
        name.update(cx, |f, cx| f.set(label, cx));
        let code = cx.new(|cx| Field::new("#", cx));
        let named = cx.subscribe(&name, |_, _, _: &Typed, cx| cx.notify());
        let coded = cx.subscribe(&code, |this, field, typed: &Typed, cx| {
            let read = theme::read(field.read(cx).text());
            if let (Typed::Changed, Some(color), Some(Menu::Color(i))) = (typed, read, this.menu.clone()) && let Some(e) = &mut this.theme_editor && e.colors[i] != color {
                (e.colors[i], e.hsv) = (color, to_hsv(color));
                cx.notify();
            }
        });
        self.theme_editor = Some(Editor { name, colors, hsv: [0.; 3], hex: code, _heard: [named, coded] });
        cx.notify();
    }

    fn pick_color(&mut self, i: usize, hsv: [f32; 3], cx: &mut Context<Self>) {
        let Some(e) = &mut self.theme_editor else { return };
        (e.hsv, e.colors[i]) = (hsv, from_hsv(hsv));
        let (field, text) = (e.hex.clone(), hex(e.colors[i]));
        field.update(cx, |f, cx| f.set(text, cx));
        cx.notify();
    }

    /// The square and the bar to pick a color on.
    fn render_color(&self, e: &Editor, i: usize, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let [h, s, v] = e.hsv;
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
                    let _ = this.update(cx, |this, cx| this.pick_color(i, to([h, s, v], x, y), cx));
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
            theme::hsla(e.colors[i]),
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
            .child(shades.w_full().h(px(150.)))
            .child(hues.mt(px(10.)).w_full().h(px(20.)))
            .child(div().mt(px(10.)).child(ui::input(&e.hex, &t).h_9().py(px(7.))))
    }

    pub fn render_theme_editor(&self, e: &Editor, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let side = |title: &'static str, from: usize, cx: &mut Context<Self>| {
            let [ink, paper, link] = [0, 1, 2].map(|n| theme::hsla(e.colors[from + n]));
            let rows = ["Text Color", "Background Color", "Link Color"].into_iter().enumerate().map(|(n, label)| {
                let i = from + n;
                let color = e.colors[i];
                let swatch = div()
                    .id(("color", i))
                    .role(gpui::Role::Button)
                    .aria_label(format!("{title}: {label}"))
                    .size_8()
                    .rounded_md()
                    .border_1()
                    .border_color(t.faint(0.2))
                    .bg(theme::hsla(color))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = Some(Menu::Color(i));
                        this.pick_color(i, to_hsv(color), cx);
                    }));
                let open = self.menu == Some(Menu::Color(i));
                div().flex().items_center().justify_between().gap_2().child(div().flex_1().min_w_0().truncate().child(label)).child(
                    div().relative().child(swatch).when(open, |el| {
                        el.child(ui::drop_down(if from == 0 { gpui::Anchor::TopCenter } else { gpui::Anchor::TopRight }, self.render_color(e, i, cx)))
                    }),
                )
            });
            let rows: Vec<_> = rows.collect();
            div().flex_1().min_w_0().p_3().rounded_lg().bg(t.base100).lined(&t).child(div().mb_3().text_center().font_weight(FontWeight::MEDIUM).child(title)).child(
                div().flex().flex_col().gap_2().children(rows),
            )
            .child(div().mt_4().mb_1().font_weight(FontWeight::MEDIUM).child("Preview"))
            .child(
                div().p_2().rounded(px(4.)).border_1().border_color(t.base300).bg(paper).text_color(ink).text_xs().line_height(px(16.))
                    .child("All the world’s a stage, and all the men and women merely players; they have their exits and their entrances, and one man in his time plays many parts.")
                    .child(div().mt_4().mb_2().italic().text_color(link).child("— William Shakespeare, As You Like It")),
            )
        };
        let sides = [side("Light Mode", 0, cx), side("Dark Mode", 3, cx)];
        div()
            .mt_6()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().flex().items_center().gap_4().child(div().font_weight(FontWeight::MEDIUM).child("Theme Name")).child(ui::input(&e.name, &t).flex_1()))
            .child(div().mt_4().flex().gap_6().children(sides))
    }

    /// What is under the editor: to keep the theme, or not.
    pub fn render_theme_bar(&self, e: &Editor, cx: &mut Context<Self>) -> AnyElement {
        let t: Theme = self.theme;
        let label = e.name.read(cx).text().trim().to_owned();
        let known = self.settings.replicas.themes().iter().any(|own| own.name == CustomTheme::name(&label));
        let small = |b: gpui::Stateful<Div>| b.h_8().px_2();
        let named = !label.is_empty();
        div()
            .flex_none()
            .px(px(59.))
            .py_2()
            .flex()
            .gap_2()
            .when(known, |el| el.child(small(ui::plate("Delete", theme::hsla(0xef4444), gpui::white(), &t)).on_click(cx.listener(|this, _, _, cx| this.keep_theme(false, cx)))))
            .child(div().flex_1())
            .child(small(ui::plate("Cancel", t.base200, t.text, &t)).on_click(cx.listener(|this, _, _, cx| {
                this.theme_editor = None;
                cx.notify();
            })))
            .child(small(ui::plate("Save", t.text, t.base100, &t)).when(!named, |b| b.opacity(0.5)).when(named, |b| {
                b.on_click(cx.listener(|this, _, _, cx| this.keep_theme(true, cx)))
            }))
            .into_any_element()
    }

    fn keep_theme(&mut self, keep: bool, cx: &mut Context<Self>) {
        let Some(e) = self.theme_editor.take() else { return };
        let label = e.name.read(cx).text().trim().to_owned();
        let of = |c: &[u32]| Colors { fg: hex(c[0]), bg: hex(c[1]), primary: hex(c[2]) };
        let theme = CustomTheme { name: CustomTheme::name(&label), label, colors: Modes { light: of(&e.colors[..3]), dark: of(&e.colors[3..]) } };
        self.set(|s| {
            s.replicas.set_theme(&theme, keep);
            s.theme_color = if keep { theme.name.clone() } else { "default".into() };
        });
        self.sync.ask(Do::Changed);
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors_come_back_the_same() {
        for c in TEMPLATES.into_iter().flatten().chain([0x000000, 0xffffff, 0xff0000, 0x00ff00, 0x0000ff, 0xff00ff, 0x123456]) {
            assert_eq!((hex(from_hsv(to_hsv(c))), theme::read(&hex(c))), (hex(c), Some(c)));
        }
        assert_eq!((theme::read("#fa0"), theme::read("red"), theme::read("#12345")), (Some(0xffaa00), None, None));
    }
}
