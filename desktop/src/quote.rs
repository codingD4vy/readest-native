//! A passage as a picture to share: Readest's QuoteCardDialog.

use crate::{glass::Glassy, Readest, dialogs::Dialog, reader::picture, theme, ui::{self, Fades, Raised}};
use gpui::{AnyElement, Context, Div, FontWeight, ObjectFit, RenderImage, Role, SharedString, Styled, Window, div, img, prelude::*, px};
use readest_core::{fonts, library::lock, quote::{self, COLORS, Card, LAYOUTS, Looks, SHAPES}, section::Image, style::family_of};
use std::sync::Arc;

fn rgb(color: gpui::Hsla) -> [u8; 3] {
    let c = gpui::Rgba::from(color);
    [c.r, c.g, c.b].map(|c| (c * 255.).round() as u8)
}

/// The card that is being made, and how it looks.
pub struct Quoting {
    card: Card,
    looks: Looks,
    serif: bool,
    /// One of `COLORS`, or the theme's own.
    colors: usize,
    /// The theme's.
    own: [[u8; 3]; 3],
    drawn: Option<(Arc<RenderImage>, Arc<Vec<u8>>, (u32, u32), bool)>,
}

impl Readest {
    /// Makes a card of what is selected.
    pub fn make_quote(&mut self, cx: &mut Context<Self>) {
        let Some((text, _)) = self.chosen_text() else { return };
        let Some(r) = &mut self.reader else { return };
        let chapter = r.page.as_ref().and_then(|p| p.contents).and_then(|i| r.contents.get(i)).map(|c| c.label.trim().to_owned()).unwrap_or_default();
        let (title, author) = (r.book.title.clone(), r.book.author.clone());
        let link = r.link(true);
        let cover = lock(&self.library).cover_path(&r.book.hash);
        let own = [r.style.paper, r.style.ink, rgb(self.theme.primary)];
        r.close_popups();
        let code = link.and_then(|l| qrcodegen::QrCode::encode_text(&l, qrcodegen::QrCodeEcc::Low).ok()).map(|c| {
            let size = c.size();
            (size as usize, (0..size * size).map(|i| c.get_module(i % size, i / size)).collect())
        });
        // The large one, where it is kept.
        let cover = std::fs::read(cover.with_file_name("cover.png")).or_else(|_| std::fs::read(&cover)).ok().and_then(|b| readest_core::picture(&b)).map(|p| p.to_rgba8());
        let date = jiff::Zoned::now().strftime("%b %-d, %Y").to_string();
        let serif = self.settings.default_font == "Serif";
        let looks = Looks { layout: "classic".into(), shape: "fit".into(), colors: COLORS[0].1, family: String::new(), info: true, code: true };
        self.dialog = Some(Dialog::Quote(Box::new(Quoting { card: Card { text, title, author, chapter, date, cover, code }, looks, serif, colors: 0, own, drawn: None })));
        self.draw_quote(cx);
    }

    fn quoting(&mut self) -> Option<&mut Quoting> {
        match &mut self.dialog {
            Some(Dialog::Quote(q)) => Some(q),
            _ => None,
        }
    }

    fn draw_quote(&mut self, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let Some(q) = self.quoting() else { return };
        q.looks.colors = COLORS.get(q.colors).map_or(q.own, |c| c.1);
        q.looks.family = family_of(&settings, q.serif);
        let (card, looks) = (q.card.clone(), q.looks.clone());
        let wanted = looks.clone();
        let made = cx.background_spawn(async move {
            let (image, cut): (Image, bool) = quote::draw(&card, &looks, &fonts::of(&settings));
            let (size, file) = ((image.width, image.height), quote::png(&image).unwrap_or_default());
            (picture(image), Arc::new(file), size, cut)
        });
        cx.spawn(async move |this, cx| {
            let made = made.await;
            let _ = this.update(cx, |this, cx| {
                // Another look may have been chosen meanwhile.
                if let Some(q) = this.quoting().filter(|q| q.looks == wanted) {
                    q.drawn = Some(made);
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn quote_as(&mut self, change: impl FnOnce(&mut Quoting), cx: &mut Context<Self>) {
        if let Some(q) = self.quoting() {
            change(q);
        }
        self.draw_quote(cx);
    }

    /// Readest's SegmentedControl: one of a few, side by side.
    fn segments<const N: usize>(&self, label: &'static str, now: &str, all: [(&'static str, &'static str); N], cx: &mut Context<Self>, set: fn(&mut Quoting, &'static str)) -> Div {
        let t = self.theme;
        div().flex().flex_col().gap_2().child(div().text_sm().font_weight(FontWeight::MEDIUM).child(label)).child(
            ui::joins(div().w_full().flex().rounded_lg().p(px(2.)).bg(t.base200).lined(&t), &t).children(std::array::from_fn::<_, N, _>(|i| {
                let (value, name) = all[i];
                let on = value == now;
                let el = div().id(SharedString::from(format!("{label} {value}"))).role(Role::RadioButton).aria_label(name).flex_1().flex().justify_center().rounded_md().capsule().px_2().py_1().text_sm().font_weight(FontWeight::MEDIUM).cursor_pointer().child(name)
                    .map(|el| if on { el.bg(if t.dark { t.base300 } else { t.base100 }).raised(&t, Styled::shadow_xs) } else { el.text_color(t.faint(0.7)).readest_hover(t, move |s| s.text_color(t.text)) }).fades_in(t, 150.);
                ui::joined(el, (i, N), on, &t).on_click(cx.listener(move |this, _, _, cx| this.quote_as(|q| set(q, value), cx)))
            })),
        )
    }

    pub fn render_quote(&self, q: &Quoting, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let slim = self.slim;
        let high = f32::from(window.viewport_size().height) * if slim { 0.4 } else { 0.65 };
        let room = if slim { f32::from(self.room.width) - 72. } else { 500. };
        let card = q.drawn.as_ref().map(|(picture, _, (w, h), _)| {
            let by = (room / *w as f32).min(high / *h as f32);
            img(picture.clone()).w(px(*w as f32 * by)).h(px(*h as f32 * by)).object_fit(ObjectFit::Fill).rounded(px(4.)).shadow_md().lined(&t)
        });
        let cut = q.drawn.as_ref().is_some_and(|d| d.3).then(|| div().text_xs().text_color(t.faint(0.7)).child("The quote was shortened to fit the card."));
        let preview = div().bg(t.base200).rounded_lg().p_3().flex().flex_col().items_center().gap_2().min_h(px(200.)).when(!slim, |el| el.flex_1().min_w_0()).children(card).children(cut);
        let colors = div().flex().flex_col().gap_2().child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Colors")).child(
            div().flex().gap_3().children(COLORS.iter().map(|c| (c.0, c.1)).chain([("Reader Theme", q.own)]).enumerate().map(|(i, (label, [back, ink, _]))| {
                let on = q.colors == i;
                let color = |[r, g, b]: [u8; 3]| theme::hsla(u32::from_be_bytes([0, r, g, b]));
                div().id(label).role(Role::RadioButton).aria_label(label).tooltip(ui::tip(label, &t)).size(px(44.)).p(px(2.)).rounded_full().border_2().border_color(if on { t.text } else { gpui::transparent_black() }).cursor_pointer()
                    .child(div().size_full().rounded_full().border_1().border_color(t.faint(0.2)).bg(color(back)).text_color(color(ink)).font_family("Bitter").text_sm().flex().items_center().justify_center().child("Aa"))
                    .on_click(cx.listener(move |this, _, _, cx| this.quote_as(|q| q.colors = i, cx)))
            })),
        );
        let switch = |label: &'static str, says: &'static str, on: bool, set: fn(&mut Quoting, bool), cx: &mut Context<Self>| {
            ui::noted(label, says, ui::switch_if(true, false, label, on, &t).on_click(cx.listener(move |this, _, _, cx| this.quote_as(|q| set(q, !on), cx))), &t)
        };
        let mut rows = vec![switch("Book Info", "", q.looks.info, |q, on| q.looks.info = on, cx)];
        if q.card.code.is_some() {
            rows.push(switch("QR Code", "Links to this passage in Readest", q.looks.code, |q, on| q.looks.code = on, cx));
        }
        let title: String = q.card.title.chars().map(|c| if "/\\:*?\"<>|".contains(c) || c.is_control() { '_' } else { c }).take(120).collect();
        let name = format!("{}-quote.png", if title.is_empty() { "Readest" } else { &title });
        let file = q.drawn.as_ref().map(|d| d.1.clone());
        let act = |label: &'static str, strong: bool, does: fn(&mut Self, Arc<Vec<u8>>, String, &mut Context<Self>), cx: &mut Context<Self>| {
            let (file, name) = (file.clone(), name.clone());
            ui::plate(label, if strong { t.text } else { gpui::transparent_black() }, if strong { t.base100 } else { t.text }, &t).when(file.is_none(), |el| el.opacity(0.4)).when_some(file, |el, file| {
                el.on_click(cx.listener(move |this, _, _, cx| does(this, file.clone(), name.clone(), cx)))
            })
        };
        let phone = crate::phone();
        let buttons = div().flex().flex_wrap().justify_end().gap_2()
            .when(!phone, |el| el.child(act("Copy Image", false, |this, file, _, cx| this.copy_picture(file, cx), cx)))
            .child(act("Save Image", !phone, |this, file, name, cx| this.save_picture(file, "png", name, cx), cx))
            .when(phone, |el| el.child(act("Share", true, |this, file, name, cx| this.share_picture(file, "png", name, cx), cx)));
        let choices = div().flex().flex_col().gap_4().when(!slim, |el| el.w(px(320.)).flex_none())
            .child(self.segments("Layout", &q.looks.layout, LAYOUTS, cx, |q, v| q.looks.layout = v.into()))
            .child(colors)
            .child(self.segments("Font", if q.serif { "serif" } else { "sans" }, [("serif", "Serif"), ("sans", "Sans")], cx, |q, v| q.serif = v == "serif"))
            .child(self.segments("Shape", &q.looks.shape, SHAPES, cx, |q, v| q.looks.shape = v.into()))
            .child(ui::card(rows, &t)).child(buttons);
        let body = div().px_6().pt_2().pb_4().flex().gap_4().when(slim, |el| el.flex_col()).when(!slim, |el| el.items_start()).child(preview).child(choices);
        self.panel("Quote Card", 896., body, cx)
    }
}
