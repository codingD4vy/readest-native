//! The editor of the reader's own themes: six colors and a name, as in Readest.

use crate::{
    Readest,
    color::hex,
    field::{Field, Typed},
    theme::{self, Theme},
    ui::{self, Raised},
};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, Subscription, div, prelude::*, px};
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
    _named: Subscription,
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
        let named = cx.subscribe(&name, |_, _, _: &Typed, cx| cx.notify());
        self.theme_editor = Some(Editor { name, colors, _named: named });
        cx.notify();
    }

    pub fn render_theme_editor(&self, e: &Editor, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let side = |title: &'static str, from: usize, cx: &mut Context<Self>| {
            let [ink, paper, link] = [0, 1, 2].map(|n| theme::hsla(e.colors[from + n]));
            let rows = ["Text Color", "Background Color", "Link Color"].into_iter().enumerate().map(|(n, label)| {
                let i = from + n;
                let swatch = self.color_input(format!("color-{i}"), format!("{title}: {label}"), e.colors[i], true, cx, move |this, color, _| {
                    if let Some(e) = &mut this.theme_editor {
                        e.colors[i] = color;
                    }
                });
                div().flex().items_center().justify_between().gap_2().child(div().flex_1().min_w_0().truncate().child(label)).child(swatch)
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
            .when(known, |el| el.child(small(ui::plate("Delete", t.error(), theme::hsla(theme::ERROR[1]), &t)).on_click(cx.listener(|this, _, _, cx| this.keep_theme(false, cx)))))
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
    fn colors_are_read() {
        assert_eq!((theme::read("#fa0"), theme::read("red"), theme::read("#12345")), (Some(0xffaa00), None, None));
    }
}
