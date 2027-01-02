//! What is said at the first start: what this is, and which mods to begin with. Until then it is Readest, and it stays that
//! for whoever wants it so. The mods lead back here.

use crate::{Readest, dialogs::Dialog, mods::{Mods, mods}, ui};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*};

pub struct Welcome {
    /// Which of `essentials` are to be turned on.
    on: Vec<bool>,
    was: Mods,
}

struct Essential {
    name: &'static str,
    note: &'static str,
    set: fn(&mut Mods, bool),
}

/// Those that all can do with, on a phone or on a computer.
fn essentials(touch: bool) -> Vec<Essential> {
    let one = |name, note, set| Essential { name, note, set };
    let mut all = vec![
        one("Smooth Animations", "Menus, panels and books move naturally", |m, on| m.animations = on),
        one("Clean Read Aloud", "Skips page numbers, headers and footnotes", |m, on| m.clean_aloud = on),
    ];
    if touch {
        all.push(one("Compact Bottom Bar", "Swipe its buttons for pages and themes", |m, on| (m.compact_bar, m.color_swipes, m.page_swipes) = (on, on, on)));
        all.push(one("Quick Pinch to 100%", "Pinch out fast, and the page fits again", |m, on| m.zoom_back = on));
    } else {
        all.push(one("Hide Empty Sidebar", "For books without contents", |m, on| m.no_empty_sidebar = on));
    }
    all
}

const LOOKS: [(&str, bool, bool); 3] = [("Readest", false, false), ("Material", true, false), ("Liquid Glass", false, true)];

impl Readest {
    /// At the first start, in the library.
    pub fn welcome_once(&mut self, cx: &mut Context<Self>) {
        if mods() == Mods::default() && self.reader.is_none() && self.dialog.is_none() {
            self.welcome(cx);
            self.change_mods(|m| m.welcomed = true, cx);
        }
    }

    pub fn welcome(&mut self, cx: &mut Context<Self>) {
        self.dialog = Some(Dialog::Welcome(Welcome { on: vec![true; essentials(readest_core::phone()).len()], was: mods() }));
        cx.notify();
    }

    pub(crate) fn accept_welcome(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if let Some(Dialog::Welcome(w)) = &self.dialog {
            let on = w.on.clone();
            self.change_mods(|m| {
                essentials(readest_core::phone()).iter().zip(&on).filter(|(_, on)| **on).for_each(|(e, _)| (e.set)(m, true));
                // Material's own things move.
                m.animations |= m.material;
            }, cx);
        }
        self.close_dialog(window, cx);
        cx.notify();
    }

    pub fn render_welcome(&self, w: &Welcome, cx: &mut Context<Self>) -> AnyElement {
        let (t, now) = (self.theme, mods());
        let says = |text: &'static str| div().text_color(t.faint(0.8)).child(text);
        let rows = essentials(readest_core::phone()).into_iter().zip(&w.on).enumerate().map(|(i, (e, &on))| {
            ui::noted(e.name, e.note, ui::switch(e.name, on, &t).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(Dialog::Welcome(w)) = &mut this.dialog {
                    w.on[i] = !on;
                }
                cx.notify();
            })), &t)
        }).collect::<Vec<_>>();
        // Each is there as soon as it is touched, to be seen.
        let looks = LOOKS.map(|(name, material, glass)| {
            let on = (now.material, now.liquid_glass) == (material, glass);
            ui::plate(name, if on { t.primary.opacity(0.16) } else { t.text.opacity(0.05) }, if on { t.primary } else { t.text }, &t).flex_1().min_w_0().px_1()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.change_mods(|m| (m.material, m.liquid_glass) = (material, glass), cx);
                    cx.notify();
                }))
        });
        let yes = ui::plate("Turn These On", t.primary, t.solid, &t).w_full().font_weight(FontWeight::SEMIBOLD)
            .on_click(cx.listener(|this, _, window, cx| this.accept_welcome(window, cx)));
        let plain = Mods { welcomed: false, ..w.was } == Mods::default();
        let was = Mods { welcomed: true, ..w.was };
        let no = ui::plate(if plain { "Keep It Like Readest" } else { "Leave It As It Was" }, gpui::transparent_black(), t.text, &t).w_full().on_click(cx.listener(move |this, _, window, cx| {
            this.change_mods(|m| *m = was, cx);
            this.close_dialog(window, cx);
            cx.notify();
        }));
        let body = div().px_6().pt_1().pb_6().flex().flex_col()
            .child(says("This is Readest, rebuilt without a browser inside, so that it opens fast and stays smooth. Thank you for trying it!"))
            .child(says("Right now it works like the Readest you know. Mods add what Readest can’t do. Here are the best ones to start with:").mt_3().mb_3())
            .child(ui::card(rows, &t))
            .child(ui::heading("Pick a Look", &t).mt_4())
            .child(div().flex().gap_2().children(looks))
            .child(div().mt_5().flex().flex_col().gap_1().child(yes).child(no))
            .child(div().mt_1().text_center().text_xs().text_color(t.faint(0.65)).child("There are many more, all in Settings, Mods. You can change your mind there at any time."));
        self.panel("Welcome to Readest Native", 440., body, cx)
    }
}
