//! What Readest can't do: all of it is off until the reader wants it, and what they want stays on this device, as
//! Readest's servers know nothing of it.

use crate::{Readest, motion, ui, windows};
use gpui::{AnyElement, App, Context, Div, Window, div, prelude::*, px};
use readest_core::library::lock;
use serde::{Deserialize, Serialize};
use std::{cell::Cell, path::Path};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Mods {
    /// How large everything but the book's own text is.
    pub interface_size: f32,
    pub animations: bool,
    pub animation_speed: f32,
    pub liquid_glass: bool,
    pub glass_bars: bool,
    pub glass_menus: bool,
    pub glass_buttons: bool,
    /// How much color there is in it, in percents, and how blurred what is behind menus is.
    pub glass_tint: f32,
    pub glass_blur: f32,
}

impl Default for Mods {
    fn default() -> Self {
        Self { interface_size: 1., animations: false, animation_speed: 1., liquid_glass: false, glass_bars: true, glass_menus: true, glass_buttons: true, glass_tint: 20., glass_blur: 6. }
    }
}

const FILE: &str = "mods.json";

thread_local! {
    /// The same for every window; none before it was read.
    static MODS: Cell<Option<Mods>> = const { Cell::new(None) };
    static SAVED: Cell<Option<Mods>> = const { Cell::new(None) };
}

pub fn mods() -> Mods {
    MODS.get().unwrap_or_default()
}

/// Reads them once, and has a window that opens go by them.
pub fn begin(dir: &Path, window: &mut Window, cx: &mut App) {
    if MODS.get().is_none() {
        let said = std::fs::read_to_string(dir.join(FILE)).ok();
        MODS.set(Some(said.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()));
        SAVED.set(MODS.get());
        if mods().animations {
            cx.set_reduce_motion(crate::device::is_still());
        }
    }
    window.set_interface_size(size(), cx);
}

fn size() -> f32 {
    mods().interface_size.clamp(0.7, 1.6)
}

impl Readest {
    fn change_mods(&mut self, change: impl FnOnce(&mut Mods), cx: &mut Context<Self>) {
        let mut new = mods();
        change(&mut new);
        if new.animations && !mods().animations {
            cx.set_reduce_motion(crate::device::is_still());
        }
        MODS.set(Some(new));
        if SAVED.replace(Some(new)) == Some(new) {
            return;
        }
        let file = lock(&self.library).dir().join(FILE);
        let next = file.with_extension("new");
        let text = serde_json::to_string_pretty(&new).unwrap_or_default();
        if let Err(e) = std::fs::write(&next, text).and_then(|_| std::fs::rename(&next, &file)) {
            self.say(e.to_string(), true, cx);
        }
        cx.defer(|cx| windows::each(cx, |_, window, cx| {
            window.set_interface_size(size(), cx);
            cx.notify();
        }));
    }

    pub fn reset_mods(&mut self, cx: &mut Context<Self>) {
        self.change_mods(|m| *m = Mods::default(), cx);
    }

    fn mod_switch(&self, label: &'static str, note: &'static str, on: bool, cx: &mut Context<Self>, set: fn(&mut Mods, bool)) -> AnyElement {
        ui::noted(label, note, ui::switch(label, on, &self.theme).on_click(cx.listener(move |this, _, _, cx| {
            this.change_mods(|m| set(m, !on), cx);
            cx.notify();
        })), &self.theme)
    }

    /// A slider of whole percents or px, written down once it is let go of.
    fn mod_slider(&self, label: &'static str, now: f32, most: f32, unit: &'static str, cx: &mut Context<Self>, set: fn(&mut Mods, f32)) -> AnyElement {
        let slider = self.slider(label, now / most, 1. / most, cx, move |_, to| {
            let mut new = mods();
            set(&mut new, (to * most).round());
            MODS.set(Some(new));
        });
        ui::row(label, self.kept(format!("{now}{unit}"), slider, cx))
    }

    fn kept(&self, says: String, slider: Div, cx: &mut Context<Self>) -> Div {
        div().flex().items_center().gap_3().child(div().text_color(self.theme.faint(0.65)).child(says)).child(slider)
            // What a slider goes through isn't all written down.
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.change_mods(|_| (), cx)))
            .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.change_mods(|_| (), cx)))
    }

    /// Whose glass it is, and what they want said of it.
    fn notice(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (t, open) = (self.theme, window.use_keyed_state("notice", cx, |_, _| false));
        let on = *open.read(cx);
        div().mt_2().px_4().text_xs().text_color(t.faint(0.65))
            .child(div().id("Glass by Morphe").role(gpui::Role::Button).cursor_pointer().hover(|s| s.underline()).child("The look of the glass is from Morphe for YouTube (GPL-3.0). Notice").on_click(move |_, _, cx| open.update(cx, |o, cx| {
                *o = !*o;
                cx.notify();
            })))
            .when(on, |el| el.child(div().mt_2().child(crate::glass::NOTICE)))
    }

    pub fn mods_tab(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (t, m) = (&self.theme, mods());
        let percent = (m.interface_size * 100.).round();
        // In steps, as a slider would go away from under the pointer as everything grows.
        let size = self.stepped("Interface Size", div().min_w(px(44.)).mr_3().flex().flex_row_reverse().child("%"), percent, 5., (70., 160.), cx, |this, to, cx| this.change_mods(|m| m.interface_size = to / 100., cx));
        // From half as fast to twice, what is usual in the middle.
        let speed = self.slider("Animation Speed", (m.animation_speed.log2() + 1.) / 2., 0.05, cx, |_, to| {
            let speed = (2f32.powf(to * 2. - 1.) * 100.).round() / 100.;
            let mut new = mods();
            new.animation_speed = speed;
            MODS.set(Some(new));
        });
        let kept = self.kept(format!("{:.2}×", m.animation_speed), speed, cx);
        let mut moves = vec![self.mod_switch("Animations Redux", "Springy menus, dialogs and panels", m.animations, cx, |m, on| m.animations = on)];
        if m.animations {
            moves.push(ui::row("Animation Speed", kept));
        }
        let mut glass = vec![self.mod_switch("Liquid Glass", if crate::glass::DRAWN { "Bends and blurs what is behind it" } else { "Lets through what is behind it; it doesn't bend that on Windows yet" }, m.liquid_glass, cx, |m, on| m.liquid_glass = on)];
        if m.liquid_glass {
            glass.push(self.mod_switch("Glass Bars", "They float over the page", m.glass_bars, cx, |m, on| m.glass_bars = on));
            glass.push(self.mod_switch("Glass Menus and Dialogs", "", m.glass_menus, cx, |m, on| m.glass_menus = on));
            glass.push(self.mod_switch("Glass Buttons", "", m.glass_buttons, cx, |m, on| m.glass_buttons = on));
            glass.push(self.mod_slider("Glass Tint", m.glass_tint, 60., "%", cx, |m, to| m.glass_tint = to));
            glass.push(self.mod_slider("Glass Blur", m.glass_blur, 18., " px", cx, |m, to| m.glass_blur = to));
        }
        div()
            .child(ui::heading("Interface", t).mt_0())
            .child(ui::card([ui::noted("Interface Size", "Book text stays the same", size, t)], t))
            .child(ui::heading("Glass", t))
            .child(ui::card(glass, t))
            .when(m.liquid_glass, |el| el.child(self.notice(window, cx)))
            .child(ui::heading("Motion", t))
            .child(ui::card(moves, t))
            .when(m.animations && cx.reduce_motion(), |el| el.child(div().mt_2().pl_4().text_xs().text_color(t.faint(0.65)).child("Your system asks apps not to animate, so nothing moves.")))
            .when(m.animations && t.eink && !cx.reduce_motion(), |el| el.child(div().mt_2().pl_4().text_xs().text_color(t.faint(0.65)).child("Nothing moves in E-Ink Mode.")))
    }
}

/// Whether things are to move as they do in here, and how fast.
pub fn moves(eink: bool, cx: &App) -> Option<f32> {
    let m = mods();
    (m.animations && !eink && !cx.reduce_motion()).then_some(m.animation_speed.clamp(0.02, 4.))
}

/// Tells the clock that things go by.
pub fn tick(eink: bool, still: bool, cx: &App) {
    motion::go_by(moves(eink, cx), still);
}
