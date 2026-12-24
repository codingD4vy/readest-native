//! Readest's controls, at its sizes.

use crate::{Readest, field::Field, theme::Theme};
use gpui::{
    Anchor, AnyElement, AnyView, App, Bounds, BoxShadow, Context, DispatchPhase, Div, Entity, FontWeight, Hsla, ListState,
    MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Role, ScrollHandle, SharedString, Stateful, Svg,
    Toggled, Window, anchored, canvas, deferred, div, fill, hsla, point, prelude::*, px, size, svg,
};

pub fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    svg().path(name).size(px(size)).flex_none().text_color(color)
}

pub fn shadow(down: f32, blur: f32, alpha: f32) -> Vec<BoxShadow> {
    vec![BoxShadow::new(px(0.), px(down), hsla(0., 0., 0., alpha)).blur_radius(px(blur))]
}

pub trait Raised: Styled {
    /// Lifts something off what is behind it: with a shadow, or with a line around it on ink.
    fn raised(self, t: &Theme, down: f32, blur: f32, alpha: f32) -> Self {
        if t.eink { self.border_1().border_color(t.text) } else { self.shadow(shadow(down, blur, alpha)) }
    }

    /// A line around something that only has one on ink.
    fn lined(self, t: &Theme) -> Self {
        if t.eink { self.border_1().border_color(t.text) } else { self }
    }
}

impl<T: Styled> Raised for T {}

struct Tip(SharedString, Theme);

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.1;
        // Clear of the pointer.
        div().pt_4().font_family("Inter").child(
            div().px_2().py_1().rounded_md().bg(t.text).text_color(t.base100).text_xs().raised(&t, 2., 6., 0.2).child(self.0.clone()),
        )
    }
}

pub fn tip<T: Into<SharedString>>(text: T, t: &Theme) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static + use<T> {
    let (text, t): (SharedString, Theme) = (text.into(), *t);
    move |_, cx| cx.new(|_| Tip(text.clone(), t)).into()
}

/// An icon to press, 32 by 32, that says what it does.
pub fn button(name: &'static str, icon_size: f32, label: impl Into<SharedString>, t: &Theme) -> Stateful<Div> {
    let label = label.into();
    mute_button(name, icon_size, label.clone(), t).tooltip(tip(label, t))
}

pub fn mute_button(name: &'static str, icon_size: f32, label: SharedString, t: &Theme) -> Stateful<Div> {
    let hover = t.base300.opacity(0.7);
    div()
        .id(label.clone())
        .role(Role::Button)
        .aria_label(label)
        .size_8()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_lg()
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(icon(name, icon_size, t.text))
}

/// A round one: a window's or dialog's, or a stepper's.
pub fn round(name: &'static str, across: f32, icon_size: f32, label: impl Into<SharedString>, t: &Theme) -> Stateful<Div> {
    let (label, hover) = (label.into(), t.base300);
    div()
        .id(label.clone())
        .role(Role::Button)
        .aria_label(label)
        .size(px(across))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .bg(t.base200)
        .hover(move |s| s.bg(hover))
        .child(icon(name, icon_size, t.faint(0.85)))
}

/// A button with words on it.
pub fn plate(label: impl Into<SharedString>, back: Hsla, front: Hsla, t: &Theme) -> Stateful<Div> {
    let label = label.into();
    // A color says nothing on ink.
    let (back, front) = if !t.eink || back == t.base200 { (back, front) } else { (t.text, t.base100) };
    div()
        .id(label.clone())
        .role(Role::Button)
        .aria_label(label.clone())
        .h_10()
        .px_4()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .rounded_lg()
        .bg(back)
        .lined(t)
        .text_color(front)
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .hover(|s| s.opacity(0.88))
        .child(label)
}

/// Words to press.
pub fn link(label: impl Into<SharedString>, color: Hsla) -> Stateful<Div> {
    let label = label.into();
    div().id(label.clone()).role(Role::Button).aria_label(label.clone()).text_color(color).cursor_pointer().hover(|s| s.opacity(0.7)).child(label)
}

/// The card a menu is on.
pub fn menu(t: &Theme) -> Stateful<Div> {
    div()
        .id("menu")
        .role(Role::Menu)
        .occlude()
        .flex()
        .flex_col()
        .p(px(10.))
        .rounded(px(14.))
        .bg(t.base100)
        .raised(&t, 12., 40., 0.22)
        .text_color(t.text)
        .text_size(px(14.))
        .line_height(px(20.))
        .font_weight(FontWeight::NORMAL)
}

pub fn rule(t: &Theme) -> Div {
    div().h(px(1.)).flex_none().my_1().bg(if t.eink { t.text } else { t.base200 })
}

/// A line of a menu, with an icon or a check mark (or room for one), 40 high.
pub fn item(label: impl Into<SharedString>, name: &'static str, t: &Theme) -> Stateful<Div> {
    let (label, hover) = (label.into(), t.base300);
    div()
        .id(label.clone())
        .role(Role::MenuItem)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .px_1()
        .py(px(10.))
        .rounded_md()
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(div().size_4().flex_none().children((!name.is_empty()).then(|| icon(name, 16., t.text))))
        .child(div().mx_2().flex_1().min_w_0().child(label))
}

pub fn check(on: bool) -> &'static str {
    if on { "MdCheck" } else { "" }
}

/// The keys for a menu's line.
pub fn keys(keys: &'static str, t: &Theme) -> Div {
    div().ml_4().px(px(6.)).py(px(1.)).rounded_md().bg(t.base300.opacity(0.75)).text_color(t.quiet).text_size(px(12.)).line_height(px(18.)).child(keys)
}

pub fn switch(label: &'static str, on: bool, t: &Theme) -> Stateful<Div> {
    let color = if on { t.text } else { t.faint(0.5) };
    div()
        .id(label)
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .w(px(48.))
        .h_6()
        .flex_none()
        .px(px(3.))
        .flex()
        .items_center()
        .when(on, |d| d.justify_end())
        .rounded_full()
        .border_1()
        .border_color(color)
        .cursor_pointer()
        // On ink the knob is hollow when it is off.
        .child(div().size_5().rounded_full().map(|el| if t.eink && !on { el.border_1().border_color(color) } else { el.bg(color) }))
}

/// A list of settings on a card, a line between each two.
pub fn card(rows: impl IntoIterator<Item = AnyElement>, t: &Theme) -> Div {
    let line = t.base200;
    div().rounded(px(16.)).overflow_hidden().bg(t.base100).lined(t).pl(px(17.)).flex().flex_col().children(
        rows.into_iter().enumerate().map(|(i, row)| {
            div().min_h(px(56.)).pr(px(17.)).flex().items_center().when(i > 0, |d| d.border_t_1().border_color(line)).child(row)
        }),
    )
}

/// A setting: what it is, and its control.
pub fn row(label: impl Into<SharedString>, control: impl IntoElement) -> AnyElement {
    div().w_full().flex().items_center().gap_4().child(div().flex_1().min_w_0().child(label.into())).child(control).into_any_element()
}

pub fn heading(label: impl Into<SharedString>, t: &Theme) -> Div {
    div().mt_6().mb_2().pl_4().text_size(px(11.2)).line_height(px(16.8)).font_weight(FontWeight::MEDIUM).text_color(t.faint(0.65)).child(label.into())
}

/// A box to type in.
pub fn input(field: &Entity<Field>, t: &Theme) -> Div {
    div()
        .h_10()
        .px_3()
        .py(px(9.))
        .rounded_lg()
        .border_1()
        .border_color(t.faint(0.2))
        .bg(t.base100)
        .text_color(t.text)
        .text_size(px(14.))
        .line_height(px(20.))
        .child(field.clone())
}

/// Opens below what it is a child of (or above it, where there is no room below), over everything.
pub fn drop_down(anchor: Anchor, menu: impl IntoElement) -> impl IntoElement {
    let at = match anchor {
        Anchor::TopRight => div().absolute().right_0().bottom_0(),
        Anchor::TopCenter => div().absolute().left_1_2().bottom_0(),
        _ => div().absolute().left_0().bottom_0(),
    };
    at.child(deferred(anchored().anchor(anchor).snap_to_window_with_margin(px(8.)).child(div().pt_2().child(menu))).with_priority(2))
}

/// A menu at a point: where the mouse was pressed.
pub fn menu_at(p: Point<Pixels>, menu: impl IntoElement) -> impl IntoElement {
    deferred(anchored().position(p).snap_to_window_with_margin(px(8.)).child(menu)).with_priority(2)
}

#[derive(Clone)]
pub enum Scroll {
    Area(ScrollHandle),
    List(ListState),
}

impl Scroll {
    fn bounds(&self) -> Bounds<Pixels> {
        match self {
            Self::Area(a) => a.bounds(),
            Self::List(l) => l.viewport_bounds(),
        }
    }

    /// How far down it is, how far that goes, and how much shows.
    fn place(&self) -> (f32, f32, f32) {
        match self {
            Self::Area(a) => (-f32::from(a.offset().y), f32::from(a.max_offset().y), f32::from(a.bounds().size.height)),
            Self::List(l) => {
                let at = -f32::from(l.scroll_px_offset_for_scrollbar().y);
                (at, f32::from(l.max_offset_for_scrollbar().y), f32::from(l.viewport_bounds().size.height))
            }
        }
    }

    fn go(&self, to: f32) {
        let to = point(px(0.), px(-to));
        match self {
            Self::Area(a) => a.set_offset(to),
            Self::List(l) => l.set_offset_from_scrollbar(to),
        }
    }
}

/// A thin scroll bar at the right edge of its parent, to see and to drag.
pub fn scroll_bar(id: &'static str, scroll: Scroll, t: &Theme) -> impl IntoElement {
    let color = t.text;
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            // Where on the bar it is held.
            let held = window.use_keyed_state(id, cx, |_, _| None::<f32>);
            let (at, most, shows) = scroll.place();
            if most < 1. || shows < 1. {
                return;
            }
            let length = (shows * shows / (shows + most)).max(28.).min(shows);
            let top = at.clamp(0., most) / most * (shows - length);
            let bar = Bounds::new(bounds.origin + point(px(0.), px(top)), size(bounds.size.width, px(length)));
            // It shows while the pointer is over what it scrolls.
            let (mouse, all) = (window.mouse_position(), scroll.bounds());
            let inside = all.contains(&mouse) && window.is_window_hovered();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, _| {
                if phase == DispatchPhase::Bubble && all.contains(&e.position) != inside {
                    window.refresh();
                }
            });
            let strong = held.read(cx).is_some() || bar.contains(&mouse);
            if strong || inside {
                let shown = Bounds::new(bar.origin + point(px(2.), px(2.)), size(bar.size.width - px(3.), bar.size.height - px(4.)));
                window.paint_quad(fill(shown, color.opacity(if strong { 0.45 } else { 0.2 })).corner_radii(px(3.)));
            }

            let press = held.clone();
            window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && e.button == MouseButton::Left && bar.contains(&e.position) {
                    press.update(cx, |held, _| *held = Some(f32::from(e.position.y - bar.origin.y)));
                    cx.stop_propagation();
                }
            });
            let drag = held.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if let (DispatchPhase::Capture, Some(from)) = (phase, *drag.read(cx)) {
                    let top = f32::from(e.position.y - bounds.origin.y) - from;
                    scroll.go((top / (shows - length).max(1.) * most).clamp(0., most));
                    window.refresh();
                    cx.stop_propagation();
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && held.read(cx).is_some() {
                    held.update(cx, |held, _| *held = None);
                }
            });
        },
    )
    .absolute()
    .top_0()
    .right_0()
    .h_full()
    .w(px(9.))
}

impl Readest {
    /// A menu's line that closes the menu and does something.
    pub fn pick(
        &self, label: impl Into<SharedString>, icon: &'static str, cx: &mut Context<Self>,
        does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        item(label, icon, &self.theme).on_click(cx.listener(move |this, _, window, cx| {
            this.menu = None;
            does(this, window, cx);
            cx.notify();
        }))
    }

    /// A line that opens more lines below it.
    pub fn fold(&self, label: &'static str, icon: &'static str, py: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let turn = if self.unfolded.contains(label) { 0.5 } else { 0. };
        item(label, icon, &self.theme)
            .py(px(py))
            .pr_3()
            .child(self::icon("FaChevronDown", 10., self.theme.text).with_transformation(gpui::Transformation::rotate(gpui::percentage(turn))))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !this.unfolded.remove(label) {
                    this.unfolded.insert(label);
                }
                cx.notify();
            }))
    }

    /// A number with − and +.
    pub fn stepper(
        &self, label: &'static str, value: f32, step: f32, (min, max): (f32, f32), cx: &mut Context<Self>,
        set: impl Fn(&mut Self, f32, &mut Context<Self>) + Clone + 'static,
    ) -> Stateful<Div> {
        let t = &self.theme;
        let places = if step < 0.1 { 100. } else if step < 1. { 10. } else { 1. };
        let to = move |by: f32| (((value + by) * places).round() / places).clamp(min, max);
        let turn = |name: &'static str, does: &'static str, by: f32, cx: &mut Context<Self>| {
            let (set, new) = (set.clone(), to(by));
            let on = new != value;
            round(name, 32., 16., does, t).when(!on, |b| b.opacity(0.5).cursor_default()).when(on, |b| {
                b.on_click(cx.listener(move |this, _, _, cx| {
                    set(this, new, cx);
                    cx.notify();
                }))
            })
        };
        div()
            .id(label)
            .flex()
            .items_center()
            .gap_2()
            .child(div().min_w_6().mr_4().text_right().child(((value * places).round() / places).to_string()))
            .child(turn("FiMinus", "Decrease", -step, cx))
            .child(turn("FiPlus", "Increase", step, cx))
    }

    /// The shade behind a dialog. A press on it closes that.
    pub fn shade(&self, cx: &mut Context<Self>) -> Div {
        div().absolute().inset_0().occlude().bg(hsla(0., 0., 0., if self.theme.eink { 0. } else { 0.5 })).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                cx.notify();
            }),
        )
    }

    /// A dialog's box in the middle of the window, with its title and a button to close it.
    pub fn panel(&self, title: impl Into<SharedString>, width: f32, body: impl IntoElement, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        self.shade(cx)
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(
                dialog_box(width, &t)
                    .child(
                        div()
                            .h_12()
                            .flex_none()
                            .px_3()
                            .flex()
                            .items_center()
                            .child(div().size_6())
                            .child(div().flex_1().text_center().font_weight(FontWeight::BOLD).child(title.into()))
                            .child(round("MdClose", 24., 16., "Close", &t).on_click(cx.listener(|this, _, window, cx| {
                                this.close_dialog(window, cx);
                                cx.notify();
                            }))),
                    )
                    .child(body),
            )
            .into_any_element()
    }
}

pub fn dialog_box(width: f32, t: &Theme) -> Stateful<Div> {
    div()
        .id("dialog")
        .role(Role::Dialog)
        .occlude()
        // A press in it is not one on the shade.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .relative()
        .top(px(t.below))
        .w(px(width))
        .max_w_full()
        .max_h_full()
        .flex()
        .flex_col()
        .rounded(px(16.))
        .overflow_hidden()
        .bg(t.base100)
        .text_color(t.text)
        .text_size(px(14.))
        .line_height(px(21.))
        .raised(&t, 20., 40., 0.3)
}
