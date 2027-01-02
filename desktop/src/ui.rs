//! Readest's controls, at its sizes.

use crate::{Readest, field::Field, glass::{Glassy, Kind, glass}, material::Shaped, motion::{self, BAR, Bezier, EASE, Fade, Glide, Moment, NOTCH, Roll, Spring, TAILWIND, curve}, theme::Theme};
use gpui::{
    Anchor, AnyElement, AnyView, App, Focusable, AvailableSpace, Bounds, BoxShadow, ContentMask, Context, DispatchPhase, Div, ElementId, Entity, GlobalElementId, InspectorElementId, LayoutId, FontWeight, HitboxBehavior, Hsla, ListState, LongPressEvent,
    Hitbox, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, PlatformInput, Point, Role, ScrollDelta, ScrollEvent, ScrollHandle, SharedString,
    Stateful, Svg, Toggled, TouchDragEvent, TouchPhase, Window, anchored, canvas, deferred, div, fill, hsla, point, prelude::*, px, size, svg,
};
use std::{cell::Cell, rc::Rc, time::{Duration, Instant}};

thread_local! {
    /// The window that is drawn: how wide it is, as Readest's styles ask it.
    static WIDE: Cell<f32> = const { Cell::new(f32::MAX) };
    /// And how high, with what a keyboard covers of it.
    static HIGH: Cell<f32> = const { Cell::new(f32::MAX) };
}

pub fn fit(wide: f32, high: f32) {
    WIDE.set(wide);
    HIGH.set(high);
}

/// Dialogs have the whole height of a window this low.
pub fn short() -> bool {
    HIGH.get() < 640.
}

pub fn high() -> f32 {
    HIGH.get()
}

pub fn wide() -> f32 {
    WIDE.get()
}

/// Tailwind's `max-sm`: where Readest has its layout for phones.
pub fn slim() -> bool {
    WIDE.get() < 640.
}

/// `useResponsiveSize`: most icons are larger in a window that isn't a desktop's.
pub fn big(size: f32) -> f32 {
    if WIDE.get() <= 1024. { size * 1.25 } else { size }
}

/// Readest's `.content`: the letters of what is read beside the book.
pub fn content() -> f32 {
    match WIDE.get() {
        w if w <= 480. => 20.,
        w if w <= 1024. => 18.4,
        _ => 16.,
    }
}

/// For a button whose icon is as large in any window.
pub fn exact(size: f32) -> f32 {
    size / big(1.)
}

/// A size that goes by the letters of a dialog or a menu, which are 14 px, and 16 in a narrow window.
pub fn em(size: f32) -> f32 {
    if WIDE.get() <= 768. { size * 16. / 14. } else { size }
}

pub fn icon(name: &'static str, size: f32, color: Hsla) -> Svg {
    let (name, by) = crate::assets::in_look(name);
    svg().path(name).size(px(size * by)).flex_none().text_color(color)
}

/// Under what is on a menu, whatever else its class says (`.dropdown-content`).
fn under_menu<T: Styled>(on: T) -> T {
    on.shadow(vec![BoxShadow::new(px(0.), px(2.), hsla(0., 0., 0., 0.15)).blur_radius(px(5.))])
}

pub trait Raised: Styled {
    /// Lifts something off what is behind it: with a shadow of Tailwind's, or with a line around it on ink.
    fn raised(self, t: &Theme, shadow: fn(Self) -> Self) -> Self {
        if t.eink { self.border_1().border_color(t.text) } else { shadow(self) }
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
        div().pt_4().font_family("Inter").child(moves(
            "tip",
            How::Rises(0.25),
            motion::MENU,
            div().px_2().py_1().rounded_md().bg(t.text).text_color(t.solid).text_xs().raised(&t, Styled::shadow_none).child(self.0.clone()),
        ))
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
    let (hover, hidden) = (if t.material.is_some() { t.text.opacity(0.08) } else { t.on_glass(Kind::Button).base300.opacity(0.7) }, crate::mods::hides(&label));
    div()
        .id(label.clone())
        .role(Role::Button)
        .aria_label(label)
        .size_8()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_lg().capsule().morphs(t)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .fades(t)
        .child(icon(name, big(icon_size), t.text))
        .when(hidden, |el| el.hidden())
}

/// A round one: a window's or dialog's, or a stepper's.
pub fn round(name: &'static str, across: f32, icon_size: f32, label: impl Into<SharedString>, t: &Theme) -> Stateful<Div> {
    round_in(t.faint(0.85), name, across, icon_size, label, t)
}

fn round_in(color: Hsla, name: &'static str, across: f32, icon_size: f32, label: impl Into<SharedString>, t: &Theme) -> Stateful<Div> {
    let (label, hover) = (label.into(), if t.material.is_some() { t.base200.blend(color.opacity(0.08)) } else { t.on_glass(Kind::Button).base300 });
    div()
        .id(label.clone())
        .role(Role::Button)
        .aria_label(label)
        .size(px(across))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full().morphs(t)
        .cursor_pointer()
        .bg(t.base200)
        .hover(move |s| s.bg(hover))
        .fades(t)
        .child(icon(name, icon_size, color))
}

/// A button with words on it.
pub fn plate(label: impl Into<SharedString>, back: Hsla, front: Hsla, t: &Theme) -> Stateful<Div> {
    let label = label.into();
    bare_plate(label.clone(), back, front, t).child(label)
}

/// One that is at work: it says so with a spinner, and maybe with words.
pub fn busy_plate(label: &'static str, words: bool, back: Hsla, front: Hsla, t: &Theme) -> Stateful<Div> {
    bare_plate(label.into(), back, front, t).child(spinner(20., front, t)).when(words, |el| el.child(label))
}

pub fn bare_plate(label: SharedString, back: Hsla, front: Hsla, t: &Theme) -> Stateful<Div> {
    // The page's own color is clear on glass, where words of it would not be seen.
    let front = if front == t.base100 { t.solid } else { front };
    // A color says nothing on ink.
    let (back, front) = if !t.eink || back == t.base200 { (back, front) } else { (t.text, t.solid) };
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
        .rounded_lg().capsule().morphs(t)
        .bg(back)
        .lined(t)
        .text_color(front)
        .text_size(px(14.))
        .font_weight(FontWeight::SEMIBOLD)
        .cursor_pointer()
        .map(|el| if t.material.is_some() {
            el.hover(move |s| s.bg(back.blend(front.opacity(0.08))))
        } else {
            el.readest_hover(t, |s| s.opacity(0.88))
        })
        .fades(t)
}

/// A button below a question, in its two colors.
pub fn answer(label: impl Into<SharedString>, [back, front]: [Hsla; 2], t: &Theme) -> Stateful<Div> {
    plate(label, back, front, t).h_8().px_3()
}

/// The one that leaves all as it is.
pub fn cancel(t: &Theme) -> Stateful<Div> {
    let clear = gpui::transparent_black();
    if t.eink { answer("Cancel", [t.base200, t.text], t).bg(clear).border_color(clear) } else { answer("Cancel", [t.neutral(), t.quiet], t) }
}

/// A question as Readest's `Alert` has it: what it is about, what else there is to it, and its two buttons.
pub fn alert(title: impl Into<SharedString>, message: Option<SharedString>, inside: impl IntoIterator<Item = AnyElement>, [no, yes]: [Stateful<Div>; 2], t: &Theme) -> Stateful<Div> {
    let wide = match WIDE.get() {
        w if w < 640. => 448.,
        w if w < 768. => 512.,
        _ => 576.,
    };
    let said = div().flex_1().min_w_0().flex().flex_col().gap_1().child(div().font_weight(FontWeight::MEDIUM).child(title.into())).children(message);
    dialog_box(wide, t).bg(t.base300).rounded_lg().when_some(t.material, |el, m| el.rounded(px(28.)).bg(m.high)).p_4().gap_3().text_size(px(14.)).line_height(px(20.))
        .child(div().flex().items_start().gap_3().child(div().h_5().flex_none().flex().items_center().child(icon("AlertInfo", 24., t.tint(crate::theme::hsla(crate::theme::INFO), 1.)))).child(said))
        .children(inside)
        .child(div().flex().items_center().justify_end().gap_2().child(no).child(yes))
}

/// ponytail: what each system surely has; Readest's `font-mono` is a list of such.
pub const MONO: &str = if cfg!(windows) { "Consolas" } else if cfg!(target_os = "macos") { "Menlo" } else { "DejaVu Sans Mono" };

/// A box to tick, and what for.
pub fn checkbox(label: impl Into<SharedString>, on: bool, t: &Theme) -> Stateful<Div> {
    ticked(label, on, None, t)
}

/// The box of a checkbox: daisyUI's, whose mark is two bars turned by an eighth. The longer one grows out of the other.
pub fn tick(on: bool, t: &Theme) -> Tick {
    Tick(on, *t)
}

#[derive(IntoElement)]
pub struct Tick(bool, Theme);

impl RenderOnce for Tick {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self(on, t) = self;
        let fade = window.use_keyed_state("tick", cx, |_, _| Fade::steady(400., on));
        let (part, moves) = fade.update(cx, |f, _| f.show(on));
        if moves && !t.eink {
            window.request_animation_frame();
        }
        // It waits for 100 ms, is there 100 ms later, and grows for 300. With Animations Redux nothing waits.
        let of = |lasts: f32| {
            let k = curve(EASE, ((400. * if on { part } else { 1. - part } - 100.) / lasts).clamp(0., 1.));
            if on { k } else { 1. - k }
        };
        let (grown, seen) = match motion::redux() {
            _ if t.eink => (on as u8 as f32, on as u8 as f32),
            Some(_) => (part, (3. * part).min(1.)),
            None => (of(300.), of(100.)),
        };
        let (color, tip) = (t.material.map_or(t.text, |m| m.on_primary).opacity(seen), 0.6 - 1.6 * grown);
        let mark = drawn(move |b, window| {
            let (middle, half) = (b.center(), f32::from(b.size.width) / 2.);
            let mut path = gpui::PathBuilder::fill();
            for (i, (x, y)) in [(-0.6, 1.), (-0.6, 0.6), (0., 0.6), (0., tip), (0.4, tip), (0.4, 1.)].into_iter().enumerate() {
                let turn = std::f32::consts::FRAC_1_SQRT_2 * half;
                let at = point(middle.x + px((x - y) * turn), middle.y + px((x + y) * turn));
                if i == 0 { path.move_to(at) } else { path.line_to(at) }
            }
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        });
        div().size_5().flex_none().rounded(px(8.)).border_1().border_color(if t.eink { t.text } else { t.text.opacity(0.2) }).p(px(3.)).when_some(t.material, |el, m| el.size(px(18.)).rounded(px(2.)).p_0().border_2().border_color(if on { t.primary } else { m.outline }).when(on, |el| el.bg(t.primary))).when(seen > 0., |el| el.child(mark.size_full()))
    }
}

/// With something between the box and what it is for.
pub fn ticked(label: impl Into<SharedString>, on: bool, dot: Option<Div>, t: &Theme) -> Stateful<Div> {
    let label = label.into();
    div()
        .id(label.clone())
        .role(Role::CheckBox)
        .aria_label(label.clone())
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .flex()
        .items_center()
        .gap_2()
        .cursor_pointer()
        .child(tick(on, t))
        .children(dot)
        .child(div().min_w_0().child(label))
}

/// How far something that goes on and on is: a part of its time, in seconds. On ink it stands still.
pub fn round_and_round(lasts: f64, window: &mut Window, t: &Theme) -> f32 {
    if t.eink {
        return 0.;
    }
    window.request_animation_frame();
    (std::time::UNIX_EPOCH.elapsed().unwrap_or_default().as_secs_f64() / lasts).fract() as f32
}

/// A picture that turns about itself, once in a second.
pub fn turning(name: &'static str, size: f32, color: Hsla, window: &mut Window, t: &Theme) -> AnyElement {
    if t.material.is_some() {
        return spinner(size * 1.25, color, t).into_any_element();
    }
    let part = round_and_round(1., window, t);
    icon(name, size, color).with_transformation(gpui::Transformation::rotate(gpui::percentage(part))).into_any_element()
}

/// The menu's line that syncs, and tells when that was. Its arrows go round, their own way, while it does.
#[derive(IntoElement)]
pub struct SyncIcon(pub Theme);

impl RenderOnce for SyncIcon {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let part = round_and_round(1., window, &self.0);
        icon("MdSync", big(16.), self.0.text).with_transformation(gpui::Transformation::rotate(gpui::percentage((1. - part).rem_euclid(1.))))
    }
}

/// daisyUI's `loading-spinner`: an arc that grows and shrinks as it goes round.
#[derive(IntoElement)]
pub struct Spinner {
    across: f32,
    color: Hsla,
    t: Theme,
}

pub fn spinner(across: f32, color: Hsla, t: &Theme) -> Spinner {
    Spinner { across, color, t: *t }
}

impl RenderOnce for Spinner {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        let Self { across, color, t } = self;
        if t.material.is_some() {
            return drawn(move |b, window| {
                window.request_animation_frame();
                crate::material::paint_loading(b, color, window);
            }).size(px(across)).flex_none();
        }
        let (round, part) = (round_and_round(2., window, &t), round_and_round(1.5, window, &t));
        // Of a circle 24 wide, with a line 3 wide around a radius of 9.5.
        let whole = std::f32::consts::TAU * 9.5;
        let (from, long) = match (t.eink, part) {
            (true, _) => (0., 42.),
            (_, p) if p < 0.475 => (16. * p / 0.475, 42. * p / 0.475),
            (_, p) => (16. + 43. * (p - 0.475) / 0.525, 42.),
        };
        let to = (from + long).min(whole).max(from + 0.01);
        drawn(move |b, window| {
            let by = across / 24.;
            let at = |s: f32| {
                let a = (s / whole + round) * std::f32::consts::TAU;
                b.center() + point(px(9.5 * by * a.cos()), px(9.5 * by * a.sin()))
            };
            let mut line = gpui::PathBuilder::stroke(px(3. * by)).with_style(gpui::PathStyle::Stroke(gpui::StrokeOptions {
                line_width: px(3. * by).into(), line_cap: gpui::LineCap::Round, line_join: gpui::LineJoin::Round, ..Default::default()
            }));
            line.move_to(at(from));
            for i in 1..=24 {
                line.line_to(at(from + (to - from) * i as f32 / 24.));
            }
            if let Ok(line) = line.build() {
                window.paint_path(line, color);
            }
        })
        .size(px(across))
        .flex_none()
    }
}

/// The part of a bar that is full. It goes there in a moment.
#[derive(IntoElement)]
pub struct Grows {
    id: ElementId,
    part: f32,
    lasts: f32,
    bar: Div,
}

pub fn grows(id: impl Into<ElementId>, part: f32, lasts: f32, bar: Div, t: &Theme) -> Grows {
    Grows { id: id.into(), part, lasts: if t.eink { 0. } else { lasts }, bar }
}

impl RenderOnce for Grows {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if self.lasts == 0. || cx.reduce_motion() {
            return self.bar.w(gpui::relative(self.part));
        }
        let glide = window.use_keyed_state(self.id, cx, |_, _| Glide::at(self.part));
        let (part, moves) = glide.update(cx, |g, _| g.go(self.part, self.lasts, TAILWIND));
        if moves {
            window.request_animation_frame();
        }
        self.bar.w(gpui::relative(part))
    }
}

/// A ring that is full so far, in the ink of what it is on. It goes there in a moment.
#[derive(IntoElement)]
pub struct Rings(ElementId, f32, f32, Theme);

pub fn rings(id: impl Into<ElementId>, part: f32, wide: f32, ink: Hsla, t: &Theme) -> Rings {
    Rings(id.into(), part, wide, Theme { primary: ink, text: ink, ..*t })
}

impl RenderOnce for Rings {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let glide = window.use_keyed_state(self.0, cx, |_, _| Glide::at(self.1));
        let (part, moves) = glide.update(cx, |g, _| g.go(self.1, if self.3.eink { 0. } else { 300. }, TAILWIND));
        if moves {
            window.request_animation_frame();
        }
        div().relative().size_full().child(crate::player::ring(part, self.2, &self.3))
    }
}

/// Words to press.
pub fn link(label: impl Into<SharedString>, color: Hsla) -> Stateful<Div> {
    let label = label.into();
    div().id(label.clone()).role(Role::Button).aria_label(label.clone()).text_color(color).cursor_pointer().hover(|s| s.opacity(0.7)).child(label)
}

/// The card a menu is on, which scrolls as all else does if there is too little room for it.
#[derive(IntoElement)]
pub struct Menu {
    card: Stateful<Div>,
    from: &'static std::panic::Location<'static>,
}

impl Styled for Menu {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        self.card.style()
    }
}

impl ParentElement for Menu {
    fn extend(&mut self, all: impl IntoIterator<Item = AnyElement>) {
        self.card.extend(all);
    }
}

impl InteractiveElement for Menu {
    fn interactivity(&mut self) -> &mut gpui::Interactivity {
        self.card.interactivity()
    }
}

impl StatefulInteractiveElement for Menu {}

impl RenderOnce for Menu {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // It begins at its top whenever it is opened.
        let handle = window.use_keyed_state(ElementId::CodeLocation(*self.from), cx, |_, _| ScrollHandle::new()).read(cx).clone();
        div().relative().flex().flex_col()
            .child(self.card.track_scroll(&handle))
            .child(scroll_bar("menu bar", Scroll::Area(handle), Bar::Plain))
    }
}

#[track_caller]
pub fn menu(t: &Theme) -> Menu {
    let t = &t.on_glass(Kind::Menu);
    let card = div()
        .id("menu")
        .role(Role::Menu)
        .occlude()
        .max_h(px((HIGH.get() - 96.).max(96.)))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .p(px(10.))
        .rounded(px(14.)).curved(20.)
        .bg(t.base100)
        .raised(&t, under_menu)
        .when_some(t.material, |el, m| el.rounded(px(16.)).p_1().bg(m.menu))
        .glassy(Kind::Menu, t)
        .text_color(t.text)
        .text_size(px(em(14.)))
        .line_height(px(em(21.)))
        .font_weight(FontWeight::NORMAL);
    Menu { card, from: std::panic::Location::caller() }
}

pub fn rule(t: &Theme) -> Div {
    div().h(px(1.)).flex_none().my_1().bg(if t.eink { t.text } else { t.lines() })
}

/// A line of a menu, with an icon or a check mark (or room for one), 40 high; 44 in a narrow window.
pub fn item(label: impl Into<SharedString>, name: &'static str, t: &Theme) -> Stateful<Div> {
    let picture = match name {
        "" => Check(false, t.text).into_any_element(),
        "MdCheck" => Check(true, t.text).into_any_element(),
        _ => icon(name, big(16.), t.text).into_any_element(),
    };
    item_with(label, Some(picture), t)
}

/// Apple's slider, whose knob turns to glass while it is held.
pub fn paint_apple_slider(b: Bounds<Pixels>, now: f32, held: bool, t: &Theme, window: &mut Window, cx: &mut App) {
    let fade = window.use_keyed_state("held", cx, |_, _| Fade::eased(200., false));
    let (held, moves) = fade.update(cx, |f, _| f.show(held));
    if moves {
        window.request_animation_frame();
    }
    crate::glass::paint_slider(b, now, held, t, window);
}

/// One of `n` to choose from, side by side, as Material's connected buttons and Apple's segmented controls are. `el` is
/// as Readest has it, and stays that without them.
pub fn joined(el: Stateful<Div>, (i, n): (usize, usize), on: bool, t: &Theme) -> Stateful<Div> {
    if let Some(m) = t.material {
        let (first, last) = (px(if on || i == 0 { 999. } else { 8. }), px(if on || i + 1 == n { 999. } else { 8. }));
        let el = el.shadow_none().border_0().bg(if on { t.primary } else { t.base300 }).text_color(if on { m.on_primary } else { t.quiet });
        let (el, ends) = (el.rounded_l(first).rounded_r(last), if on { 999. } else { 4. });
        return el.active(move |s| {
            let s = if i == 0 { s } else { s.rounded_l(px(ends)) };
            if i + 1 == n { s } else { s.rounded_r(px(ends)) }
        });
    }
    if glass(Kind::Button, t).is_none() {
        return el;
    }
    let el = el.rounded_full().text_color(t.text);
    if on { el.bg(if t.dark { t.text.opacity(0.24) } else { t.solid }).shadow_sm().font_weight(FontWeight::SEMIBOLD) } else { el }
}

/// What they lie on.
pub fn joins(el: Div, t: &Theme) -> Div {
    match t.material {
        Some(_) => el.p_0().gap(px(2.)).bg(gpui::transparent_black()),
        None if glass(Kind::Button, t).is_some() => el.rounded_full().bg(t.text.opacity(0.09)),
        None => el,
    }
}

/// The color of a picture on one of them.
pub fn joined_ink(on: bool, t: &Theme) -> Hsla {
    match t.material {
        Some(m) if on => m.on_primary,
        Some(_) => t.quiet,
        None if on || glass(Kind::Button, t).is_some() => t.text,
        None => t.faint(0.6),
    }
}

/// A panel at a side of the window, over the page. One of glass floats, a little in from the edges.
pub fn pane(el: Div, t: &Theme) -> Div {
    el.raised(t, Styled::shadow_2xl).when(glass(Kind::Menu, t).is_some(), |el| el.m(px(8.)).curved(20.)).glassy(Kind::Menu, t)
}

/// The mark of a line that is on. With Animations Redux it is put there, and goes, while one looks.
#[derive(IntoElement)]
pub struct Check(pub bool, pub Hsla);

/// What was elsewhere when it was drawn last goes from there, with Animations Redux.
fn goes_to(id: impl Into<ElementId>, to: f32, window: &mut Window, cx: &mut App) -> Spring {
    window.use_keyed_state(id, cx, |_, _| Spring::at(to)).update(cx, |there, _| {
        if motion::redux().is_none() {
            *there = Spring::at(to);
        }
        there.go(to, motion::MENU);
        *there
    })
}

impl RenderOnce for Check {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let there = goes_to("check", self.0 as u8 as f32, window, cx);
        let (seen, _, moves) = there.now();
        (seen > 0. || moves).then(|| on_its_way(icon("MdCheck", big(16.), self.1), move |b| Rc::new(move || {
            let (there, _, moves) = there.now();
            // A bit too large on its way.
            let over = 0.5 * there * (1. - there);
            (gpui::Motion { scale: 0.4 + 0.6 * there + over, around: b.center(), opacity: there.min(1.), ..Default::default() }, moves)
        })))
        .map_or_else(|| div().into_any_element(), IntoElement::into_any_element)
    }
}

/// A row that can't be used now is seen to be so.
pub fn dim(id: &'static str, can: bool, row: AnyElement) -> AnyElement {
    Dims(id, if can { 1. } else { 0.5 }, row).into_any_element()
}

#[derive(IntoElement)]
struct Dims(&'static str, f32, AnyElement);

impl RenderOnce for Dims {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let there = goes_to(ElementId::Name(format!("dims {}", self.0).into()), self.1, window, cx);
        on_its_way(div().w_full().child(self.2), move |_| Rc::new(move || {
            let (opacity, _, moves) = there.now();
            (gpui::Motion { opacity, ..Default::default() }, moves)
        }))
    }
}

/// One of a list, this far down in it: when others go, it comes up from where it was.
#[derive(IntoElement)]
struct Moved(ElementId, f32, AnyElement);

pub fn moved_up(id: impl Into<ElementId>, at: f32, child: impl IntoElement) -> impl IntoElement {
    Moved(id.into(), at, child.into_any_element())
}

impl RenderOnce for Moved {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (there, at) = (goes_to(self.0, self.1, window, cx), self.1);
        on_its_way(self.2, move |_| Rc::new(move || {
            let (now, _, moves) = there.now();
            (gpui::Motion { by: point(px(0.), px(now - at)), ..Default::default() }, moves)
        }))
    }
}

/// What hangs from above, if it is there: with Animations Redux it comes down, and goes up again.
pub fn hangs(id: impl Into<ElementId>, there: bool, child: impl IntoElement) -> impl IntoElement {
    Hangs(id.into(), there, child.into_any_element())
}

#[derive(IntoElement)]
struct Hangs(ElementId, bool, AnyElement);

impl RenderOnce for Hangs {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let there = goes_to(self.0, self.1 as u8 as f32, window, cx);
        let (down, _, moves) = there.now();
        (down > 0. || moves).then(|| on_its_way(self.2, move |b| Rc::new(move || {
            let (down, _, moves) = there.now();
            (gpui::Motion { by: point(px(0.), b.size.height * (down - 1.)), ..Default::default() }, moves)
        })))
        .map_or_else(|| div().into_any_element(), IntoElement::into_any_element)
    }
}

/// What is this high now: with Animations Redux it gets there bit by bit.
#[derive(IntoElement)]
pub struct Tall(pub SharedString, pub f32, pub Box<dyn FnOnce(Div) -> AnyElement>);

impl RenderOnce for Tall {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (high, _, moves) = goes_to(ElementId::Name(self.0), self.1, window, cx).now();
        if moves {
            window.request_animation_frame();
        }
        // It is as high as it is itself, once it is there.
        self.2(div().when(moves, |el| el.h(px(high))))
    }
}

/// What is there at times: with Animations Redux it gets its room bit by bit, and what is below it moves along.
pub fn at_times(id: impl Into<ElementId>, child: Option<impl IntoElement>) -> impl IntoElement {
    AtTimes(id.into(), child.map(IntoElement::into_any_element))
}

#[derive(IntoElement)]
struct AtTimes(ElementId, Option<AnyElement>);

impl RenderOnce for AtTimes {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self(id, child) = self;
        // How high it is, for when it isn't there any more.
        let high = window.use_keyed_state(ElementId::Name(format!("{id} high").into()), cx, |_, _| Rc::new(Cell::new((None, px(0.))))).read(cx).clone();
        let (part, _, goes_on) = goes_to(id, child.is_some() as u8 as f32, window, cx).now();
        if goes_on {
            window.request_animation_frame();
        }
        match child {
            // It fades as it goes.
            Some(child) => {
                let lines = div().w_full().flex().flex_col().child(moves("at times", How::Goes, motion::MENU, child)).into_any_element();
                Unfold { lines, part, high: Some(high) }.into_any_element()
            }
            None => div().h(high.get().1 * part).flex_none().into_any_element(),
        }
    }
}

pub fn item_with(label: impl Into<SharedString>, icon: Option<impl IntoElement>, t: &Theme) -> Stateful<Div> {
    let label = label.into();
    item_of(label.clone(), label, icon, t)
}

/// One that says something in a way of its own.
pub fn item_of(label: SharedString, says: impl IntoElement, icon: Option<impl IntoElement>, t: &Theme) -> Stateful<Div> {
    let hover = if t.material.is_some() { t.text.opacity(0.08) } else { t.on_glass(Kind::Menu).base300 };
    let hidden = crate::mods::hides(&label);
    div()
        .id(label.clone())
        .role(Role::MenuItem)
        .aria_label(label.clone())
        .flex()
        .items_center()
        .px_1()
        .py(px(10.))
        .rounded_md().curved(10.)
        .when(t.material.is_some(), |el| el.rounded(px(12.)).px_2())
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .map(|el| if slim() { el.text_size(px(16.)).line_height(px(24.)) } else { el.text_size(px(14.)).line_height(px(20.)) })
        .child(div().size(px(big(16.))).flex_none().children(icon))
        .child(div().mx_2().flex_1().min_w_0().child(says))
        .when(hidden, |el| el.hidden())
}

pub fn check(on: bool) -> &'static str {
    if on { "MdCheck" } else { "" }
}

/// The keys for a menu's line.
pub fn keys(keys: &'static str, t: &Theme) -> Div {
    div().when(slim(), |el| el.hidden()).ml_4().px(px(6.)).py(px(1.)).rounded_md().bg(t.base300.opacity(0.75)).text_color(t.quiet).text_size(px(12.)).line_height(px(18.)).child(keys)
}

pub fn switch(label: &'static str, on: bool, t: &Theme) -> Stateful<Div> {
    switch_if(true, false, label, on, t)
}

/// One that can't be turned now is pale, and its knob hollow. A small one is as high as a line.
pub fn switch_if(can: bool, small: bool, label: &'static str, on: bool, t: &Theme) -> Stateful<Div> {
    let t = *t;
    let apple = glass(Kind::Button, &t).is_some();
    let (wide, high, knob_size) = match (small, t.material) { (true, None) if apple => (45., 20., 0.), (_, None) if apple => (63., 28., 0.), (true, _) => (32., 20., 12.), (_, None) => (48., 24., 20.), _ => (52., 32., 24.) };
    div()
        .id(label)
        .role(Role::Switch)
        .aria_label(label)
        .aria_toggled(if on { Toggled::True } else { Toggled::False })
        .rounded_full()
        .w(px(wide))
        .h(px(high))
        .flex_none()
        .map(|el| if can { el.cursor_pointer() } else { el.opacity(0.3).cursor_default() })
        .child(
            canvas(
                |_, _, _| (),
                move |b, _, window, cx| {
                    // daisyUI's times: the knob slides in 0.2 s, its color follows in 0.3.
                    let moves = window.use_keyed_state("knob", cx, |_, _| (Fade::eased(300., on).springy(), Fade::eased(300., on)));
                    let ((at, slides), (strong, fades), fast) = moves.update(cx, |m, _| (m.0.show(on), m.1.show(on), m.0.fast()));
                    if (slides || fades) && !t.eink {
                        window.request_animation_frame();
                    }
                    let (at, strong) = if t.eink { (on as u8 as f32, on as u8 as f32) } else { (at, strong) };
                    if let Some(m) = &t.material {
                        return crate::material::paint_switch(b, (at, strong), &t, m, window);
                    }
                    if apple {
                        return crate::glass::paint_switch(b, (at, strong), &t, window);
                    }
                    let color = t.text.opacity(0.5 + 0.5 * strong);
                    window.paint_quad(fill(b, color.opacity(0.)).corner_radii(b.size.height / 2.).border_widths(px(1.)).border_color(color));
                    // One on a spring is longer the faster it goes.
                    let long = knob_size * (1. + (fast.abs() * 0.04).min(0.3));
                    let x = (4. + (wide - 8. - knob_size) * at - (long - knob_size) / 2.).clamp(2., wide - 2. - long);
                    let knob = Bounds::new(b.origin + point(px(x), px((high - knob_size) / 2.)), size(px(long), px(knob_size)));
                    // On ink the knob is hollow when it is off, too.
                    let hollow = !can || t.eink && !on;
                    let knob = fill(knob, if hollow { color.opacity(0.) } else { color }).corner_radii(px(knob_size / 2.));
                    window.paint_quad(if hollow { knob.border_widths(px(1.)).border_color(color) } else { knob });
                },
            )
            .size_full(),
        )
}

/// A list of settings on a card, a line between each two.
pub fn card(rows: impl IntoIterator<Item = AnyElement>, t: &Theme) -> Div {
    let line = t.base200;
    if let Some(m) = t.material {
        // Each is a card of its own, round where the list is.
        let rows: Vec<_> = rows.into_iter().collect();
        let last = rows.len().saturating_sub(1);
        return div().flex().flex_col().gap(px(2.)).children(rows.into_iter().enumerate().map(|(i, row)| {
            let (top, low) = (if i == 0 { 20. } else { 4. }, if i == last { 20. } else { 4. });
            div().min_h(px(60.)).px_4().flex().items_center().bg(m.card).rounded_t(px(top)).rounded_b(px(low)).child(row)
        }));
    }
    div().rounded(px(16.)).overflow_hidden().bg(t.base100).border_1().border_color(if t.eink { t.text } else { t.base200 }).pl_4().flex().flex_col().children(
        rows.into_iter().enumerate().map(|(i, row)| {
            div().min_h(px(56.)).pr_4().flex().items_center().when(i > 0, |d| d.border_t_1().border_color(line)).child(row)
        }),
    )
}

/// A card whose lines go from side to side, and whose rows have their own room.
pub fn full_card(rows: impl IntoIterator<Item = AnyElement>, t: &Theme) -> Div {
    let line = t.base200;
    div().rounded(px(16.)).overflow_hidden().bg(t.base100).border_1().border_color(if t.eink { t.text } else { line })
        .when_some(t.material, |el, m| el.rounded(px(20.)).border_0().bg(m.card)).flex().flex_col()
        .children(rows.into_iter().enumerate().map(|(i, row)| div().when(i > 0, |d| d.border_t(px(if t.material.is_some() { 2. } else { 1. })).border_color(line)).child(row)))
}

/// The last row of a card where it leads somewhere and says no more than where: as low as its words.
pub fn low(row: AnyElement, t: &Theme) -> Div {
    div().pr_4().border_t_1().border_color(t.base200).child(row)
}

/// A setting: what it is, and its control.
pub fn row(label: impl Into<SharedString>, control: impl IntoElement) -> AnyElement {
    let label = label.into();
    div().w_full().relative().flex().items_center().gap_4().children(glow(&label)).child(div().flex_1().min_w_0().child(label)).child(control).into_any_element()
}

/// One that says more of itself in a second line.
pub fn noted(label: impl Into<SharedString>, note: impl Into<SharedString>, control: impl IntoElement, t: &Theme) -> AnyElement {
    let (label, note) = (label.into(), note.into());
    let glow = glow(&label);
    let words = div().flex_1().min_w_0().child(label).when(!note.is_empty(), |el| {
        el.child(div().truncate().text_size(px(em(11.2))).line_height(px(em(15.4))).text_color(t.faint(0.65)).child(note))
    });
    div().w_full().relative().flex().items_center().gap_4().children(glow).child(words).child(control).into_any_element()
}

pub fn heading(label: impl Into<SharedString>, t: &Theme) -> Div {
    let label = label.into();
    div().relative().children(glow(&label)).mt_6().mb_2().pl_4().text_size(px(em(11.2))).line_height(px(em(16.8))).font_weight(FontWeight::MEDIUM).text_color(if t.material.is_some() { t.primary } else { t.faint(0.65) }).child(label)
}

/// A setting that was searched for.
struct Sought {
    label: &'static str,
    color: Hsla,
    /// Where it is, and since when it is shown.
    at: Option<Bounds<Pixels>>,
    since: Option<Instant>,
}

thread_local! {
    static SOUGHT: std::cell::RefCell<Option<Sought>> = const { std::cell::RefCell::new(None) };
}

/// The page that opens goes to the setting of this name.
pub fn seek(label: &'static str, color: Hsla) {
    SOUGHT.set(Some(Sought { label, color, at: None, since: None }));
}

/// Behind the one that was searched for: it lights up twice.
fn glow(label: &str) -> Option<gpui::Canvas<()>> {
    let color = SOUGHT.with_borrow(|s| s.as_ref().filter(|s| s.label == label).map(|s| s.color))?;
    Some({
        canvas(|b, _, _| SOUGHT.with_borrow_mut(|s| if let Some(s) = s { s.at.get_or_insert(b); }), move |b, _, window, _| {
            let Some(shown) = SOUGHT.with_borrow(|s| s.as_ref()?.since.map(|s| s.elapsed().as_secs_f32())) else { return window.request_animation_frame() };
            if shown > 1. {
                return SOUGHT.set(None);
            }
            // Up and down in half a second each time, both ways slow at first and at last.
            let half = (shown * 4.) % 2.;
            let part = crate::motion::curve((0.42, 0., 0.58, 1.), if half < 1. { half } else { 2. - half });
            window.paint_quad(fill(b, color.opacity(0.15 * part)).corner_radii(px(8.)));
            window.request_animation_frame();
        })
        .absolute()
        .inset_0()
    })
}

/// Paints something that is seen the same way in a mirrored window, as a check mark is.
pub fn upright(b: Bounds<Pixels>, window: &mut Window, paint: impl FnOnce(&mut Window)) {
    if window.is_mirrored() { window.turned_over(b, paint) } else { paint(window) }
}

/// A canvas of that kind.
pub fn drawn(paint: impl FnOnce(Bounds<Pixels>, &mut Window) + 'static) -> gpui::Canvas<()> {
    canvas(|_, _, _| (), move |b, _, window, _| upright(b, window, |window| paint(b, window)))
}

/// Something in a language that is read from right to left: what stays as it is there, as a page does, or within that what
/// is mirrored after all.
pub fn turned(el: impl IntoElement) -> AnyElement {
    if crate::words::from_right() { Turned(el.into_any_element()).into_any_element() } else { el.into_any_element() }
}

struct Turned(AnyElement);

impl Element for Turned {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, at: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        window.turned_over(at, |window| self.0.prepaint(window, cx));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, at: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        window.turned_over(at, |window| self.0.paint(window, cx));
    }
}

/// What isn't the app's own: a title, a name, a note. It is never taken for a label and said in another language.
pub fn said(text: impl Into<SharedString>) -> gpui::StyledText {
    gpui::StyledText::new(text)
}

/// A title of this size with its letters a little closer, as Tailwind's `tracking-tight` has them. GPUI
/// has no such spacing, so each letter is put where it belongs.
pub fn tight(text: impl Into<SharedString>, size: f32) -> Div {
    let text = crate::words::label_of(text.into());
    let long = text.chars().count() as f32;
    let closer = px(size * 0.025);
    let shown = said(text.clone());
    let letters = drawn(move |b, window| {
        let style = window.text_style();
        let shape = |text: SharedString| window.text_system().shape_line(text.clone(), px(size), &[style.to_run(text.len())], None);
        let (line, dots) = (shape(text), shape("…".into()));
        let foot = b.center().y + (line.ascent - line.descent) / 2.;
        // Cut where there is no room for all of it.
        let room = b.size.width - closer * long;
        let end = if line.width() > b.size.width + px(0.5) { room - dots.width() } else { line.width() };
        let mut rest = line.runs.iter().flat_map(|r| r.glyphs.iter().map(|g| (r.font_id, g))).enumerate().map(|(i, (font, g))| (font, g.id, g.position.x - closer * i as f32)).peekable();
        while let Some((font, id, x)) = rest.next() {
            // The first stays in any case, as in browsers.
            if x > px(0.) && rest.peek().map_or(line.width() - closer * long, |n| n.2) > end {
                if let Some((font, g)) = dots.runs.first().and_then(|r| Some((r.font_id, r.glyphs.first()?))) {
                    let _ = window.paint_glyph(point(b.origin.x + x, foot), font, g.id, px(size), style.color);
                }
                break;
            }
            let _ = window.paint_glyph(point(b.origin.x + x, foot), font, id, px(size), style.color);
        }
    });
    div().relative().flex_none().whitespace_nowrap().mr(-closer * long).text_size(px(size)).child(div().invisible().child(shown)).child(letters.absolute().inset_0())
}

/// A box to type in.
pub fn input(field: &Entity<Field>, t: &Theme) -> Div {
    div()
        .h_10()
        .px_3()
        .py(px(9.))
        .rounded_lg().capsule()
        .border_1()
        .border_color(t.faint(0.2))
        .bg(t.base100)
        .text_color(t.text)
        .text_size(px(14.))
        .line_height(px(20.))
        .child(field.clone())
}

/// Calls back with where the pointer is from a press in here until it lets go, wherever it goes; and whether that was all.
pub fn follow(id: &'static str, hitbox: Hitbox, window: &mut Window, cx: &mut App, on: impl Fn(gpui::Point<Pixels>, bool, &mut Window, &mut App) + 'static) {
    follow_track(id, hitbox, false, window, cx, on)
}

/// A thumb with its own tap action must not change a fractional value until
/// the finger actually moves along the track.
pub fn follow_track(id: &'static str, hitbox: Hitbox, drag_only: bool, window: &mut Window, cx: &mut App, on: impl Fn(gpui::Point<Pixels>, bool, &mut Window, &mut App) + 'static) {
    let held = window.use_keyed_state(id, cx, |_, _| None::<(Pixels, bool)>);
    let on = std::rc::Rc::new(on);
    let (pressed, down, area) = (held.clone(), on.clone(), hitbox.clone());
    window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
        if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && area.is_hovered(window) {
            pressed.update(cx, |held, _| *held = Some((e.position.x, !drag_only)));
            if !drag_only {
                down(e.position, false, window, cx);
            }
        }
    });
    let (pulled, moved) = (held.clone(), on.clone());
    window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
        if phase != DispatchPhase::Capture { return; }
        let Some((start, moving)) = *pulled.read(cx) else { return };
        if !moving {
            if (e.position.x - start).abs() < px(4.) { return; }
            pulled.update(cx, |held, _| *held = Some((start, true)));
        }
        moved(e.position, false, window, cx);
    });
    window.on_mouse_event(move |e: &MouseUpEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && held.read(cx).is_some() {
            let moved = held.update(cx, |held, _| held.take().is_some_and(|(_, moved)| moved));
            if moved {
                on(e.position, true, window, cx);
                if drag_only { cx.stop_propagation(); }
            }
        }
    });
    takes_fingers(hitbox, window);
}

/// Where a finger does what the mouse would: it presses, pulls and lets go. Elsewhere one that moves scrolls.
pub fn finger() -> impl IntoElement {
    canvas(|b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal), |_, hitbox, window, _| takes_fingers(hitbox, window)).absolute().inset_0()
}

fn takes_fingers(hitbox: Hitbox, window: &mut Window) {
    window.on_mouse_event(move |e: &TouchDragEvent, phase, window, cx| {
        if e.phase == TouchPhase::Started && phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
            // The finger is this one's from here on.
            window.prevent_default();
            cx.stop_propagation();
            as_mouse(PlatformInput::MouseDown(MouseDownEvent { button: MouseButton::Left, position: e.start_position, click_count: 1, ..Default::default() }), window, cx);
        }
    });
}

/// Calls back as soon as a finger or the mouse is down in here, whatever comes of that.
pub fn touched(on: impl Fn(&mut App) + 'static) -> impl IntoElement {
    let on = std::rc::Rc::new(on);
    canvas(|_, _, _| (), move |b, _, window, _| {
        let finger = on.clone();
        window.on_mouse_event(move |e: &gpui::TouchEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && e.phase == TouchPhase::Started && b.contains(&e.position) {
                finger(cx);
            }
        });
        window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
            if phase == DispatchPhase::Capture && e.button == MouseButton::Left && b.contains(&e.position) {
                on(cx);
            }
        });
    })
    .absolute()
    .inset_0()
}

/// Calls back when a finger rests in here, which may take it, and then with where that goes until it is gone.
pub fn held(on: impl Fn(&LongPressEvent, &mut Window, &mut App) -> bool + 'static) -> impl IntoElement {
    canvas(|b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal), move |_, hitbox, window, _| {
        window.on_mouse_event(move |e: &LongPressEvent, phase, window, cx| {
            if e.phase != TouchPhase::Started {
                if phase == DispatchPhase::Capture {
                    on(e, window, cx);
                }
            } else if phase == DispatchPhase::Bubble && hitbox.is_hovered(window) && on(e, window, cx) {
                window.prevent_default();
                cx.stop_propagation();
            }
        });
    })
    .absolute()
    .inset_0()
}

/// Where a finger that rests so long picks up what is dragged from here, and has it until it lets go.
pub fn lifts(after: Duration, lifted: impl Fn() + 'static) -> impl IntoElement {
    canvas(|b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal), move |_, hitbox, window, _| {
        let area = hitbox.clone();
        window.on_mouse_event(move |e: &TouchDragEvent, phase, window, _| {
            if e.phase == TouchPhase::Started && phase == DispatchPhase::Bubble && area.is_hovered(window) {
                window.rest_after(after);
            }
        });
        window.on_mouse_event(move |e: &LongPressEvent, phase, window, cx| {
            if e.phase == TouchPhase::Started && phase == DispatchPhase::Bubble && hitbox.is_hovered(window) {
                window.prevent_default();
                cx.stop_propagation();
                lifted();
                // As the mouse's, a drag begins only once it has moved: to here, from a bit further in.
                let (position, button) = (e.position, MouseButton::Left);
                let aside = px(if position.x < hitbox.center().x { 3. } else { -3. });
                as_mouse(PlatformInput::MouseDown(MouseDownEvent { button, position: point(position.x + aside, position.y), click_count: 1, ..Default::default() }), window, cx);
                as_mouse(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: Some(button), ..Default::default() }), window, cx);
            }
        });
    })
    .absolute()
    .inset_0()
}

/// Hands on as the mouse's what a finger does after that; once in a window.
pub fn fingers_move() -> impl IntoElement {
    canvas(|_, _, _| (), |_, _, window, _| {
        window.on_mouse_event(|e: &TouchDragEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                if e.phase == TouchPhase::Started {
                    motion::pressed(e.position);
                    crate::device::lively(true, cx);
                }
                goes_on(e.phase, e.position, window, cx);
            }
        });
        window.on_mouse_event(|e: &LongPressEvent, phase, window, cx| {
            if phase == DispatchPhase::Capture {
                motion::pressed(e.position);
            }
            if phase == DispatchPhase::Capture && cx.has_active_drag() {
                goes_on(e.phase, e.position, window, cx);
            }
        });
    })
    .absolute()
}

fn goes_on(phase: TouchPhase, position: Point<Pixels>, window: &mut Window, cx: &mut App) {
    if phase == TouchPhase::Started {
        return;
    }
    let button = MouseButton::Left;
    // What the system takes the finger away from isn't dropped anywhere.
    let nowhere = point(px(-1.), px(-1.));
    let position = if phase == TouchPhase::Cancelled && cx.has_active_drag() { nowhere } else { position };
    if phase != TouchPhase::Ended {
        // Nor is what it pressed: it is as if the mouse had been let go of elsewhere.
        let presses = phase != TouchPhase::Cancelled || cx.has_active_drag();
        as_mouse(PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button: presses.then_some(button), ..Default::default() }), window, cx);
    }
    if phase != TouchPhase::Moved {
        // Nor is it a click: such a touch comes before each one that follows a swipe, to end what may still roll on.
        let position = if phase == TouchPhase::Cancelled { nowhere } else { position };
        as_mouse(PlatformInput::MouseUp(MouseUpEvent { button, position, click_count: 1, ..Default::default() }), window, cx);
        window.defer(cx, |window, _| window.leave_mouse());
    }
}

fn as_mouse(event: PlatformInput, window: &Window, cx: &mut App) {
    window.defer(cx, move |window, cx| drop(window.dispatch_event(event, cx)));
}

/// Opens below what it is a child of (or above it, where there is no room below), over everything.
#[track_caller]
pub fn drop_down(anchor: Anchor, menu: impl IntoElement) -> impl IntoElement {
    drop_by(8., anchor, menu)
}

/// This far below it.
#[track_caller]
pub fn drop_by(gap: f32, anchor: Anchor, menu: impl IntoElement) -> impl IntoElement {
    // In a narrow window a menu at the right goes as far that way as it can.
    drop_from(gap, anchor, if slim() && anchor == Anchor::TopRight { 640. } else { 0. }, menu)
}

/// And this far to the right, if there is room.
#[track_caller]
pub fn drop_from(gap: f32, anchor: Anchor, aside: f32, menu: impl IntoElement) -> impl IntoElement {
    let (at, gap) = if crate::glass::covers() { (div().absolute().top(px(-4.)), 0.) } else { (div().absolute().bottom_0(), gap) };
    let at = match anchor {
        Anchor::TopRight => at.right_0(),
        Anchor::TopCenter => at.left_1_2(),
        _ => at.left_0(),
    };
    let margin = if slim() { 16. } else { 8. };
    at.child(deferred(anchored().anchor(anchor).offset(point(px(aside), px(0.))).snap_to_window_with_margin(px(margin)).child(div().pt(px(gap)).child(springs(motion::MENU, menu)))).with_priority(2))
}

/// A menu at a point: where the mouse was pressed.
#[track_caller]
pub fn menu_at(p: gpui::Point<Pixels>, menu: impl IntoElement) -> impl IntoElement {
    deferred(anchored().position(p).snap_to_window_with_margin(px(8.)).child(springs(motion::MENU, menu))).with_priority(2)
}

#[derive(Clone)]
pub enum Scroll {
    Area(ScrollHandle),
    List(ListState),
}

impl Scroll {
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

    fn by(&self, by: f32) {
        match self {
            Self::Area(a) => {
                let at = a.offset();
                a.set_offset(point(at.x, (at.y - px(by)).clamp(-a.max_offset().y.max(px(0.)), px(0.))));
            }
            Self::List(l) => l.scroll_by(px(by)),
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

/// How something scrolls: the bar held by the mouse, the wheel's way, and when the bar was last of use.
struct Rolling {
    held: Option<f32>,
    roll: Roll,
    last: Option<f32>,
    used: Option<Instant>,
    waits: bool,
    fade: Fade,
}

fn glide(roll: Entity<Roll>, at: ScrollHandle, window: &Window) {
    window.on_next_frame(move |window, cx| {
        let (by, on) = roll.update(cx, |r, _| (r.step(), r.rolls()));
        at.set_offset(point((at.offset().x - px(by)).clamp(-at.max_offset().x.max(px(0.)), px(0.)), px(0.)));
        if !window.rolled(&at, at.offset()) { window.refresh(); }
        if on {
            glide(roll, at, window);
        }
    });
}

pub fn roll_across(roll: &Entity<Roll>, at: &ScrollHandle, by: f32, speed: Option<f32>, window: &Window, cx: &mut App) {
    let start = roll.update(cx, |r, _| {
        let was = r.rolls();
        r.across(-f32::from(at.offset().x), f32::from(at.max_offset().x), by, speed);
        !was && r.rolls()
    });
    if start { glide(roll.clone(), at.clone(), window); }
}

/// Handle wheel notches before the enclosing library's vertical scrollbar. A trackpad already glides.
pub fn carousel_wheel(at: ScrollHandle, roll: Entity<Roll>) -> impl IntoElement {
    let strip = at.clone();
    canvas(move |_, window, _| window.insert_hitbox(strip.bounds(), HitboxBehavior::Normal), move |_, hitbox, window, _| {
        window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture || !hitbox.should_handle_scroll(window) { return }
            let ScrollDelta::Lines(lines) = e.delta else {
                return roll.update(cx, |r, _| *r = Roll::default());
            };
            let across = if e.modifiers.shift && lines.x == 0. { lines.y } else if lines.x.abs() > lines.y.abs() { lines.x } else { return };
            roll_across(&roll, &at, -across * NOTCH, None, window, cx);
            cx.stop_propagation();
        });
    }).size_0()
}

/// A row of tabs that may be longer than its room, with a button that goes on along it.
pub fn strip(id: &'static str, tabs: impl IntoIterator<Item = impl IntoElement>, t: &Theme, window: &mut Window, cx: &mut App) -> Div {
    let (more, roll) = (window.use_keyed_state((id, 0usize), cx, |_, _| false), window.use_keyed_state((id, 1usize), cx, |_, _| Roll::default()));
    let handle = window.use_keyed_state((id, 2usize), cx, |_, _| ScrollHandle::new()).read(cx).clone();
    // What there is to go is known once it is laid out.
    let (seen, at) = (more.clone(), handle.clone());
    let looks = canvas(|_, _, _| (), move |_, _, window, cx| {
        let on = at.max_offset().x + at.offset().x > px(1.);
        if *seen.read(cx) != on {
            seen.update(cx, |s, _| *s = on);
            window.on_next_frame(|window, _| window.refresh());
        }
    });
    let row = div().id(id).flex_1().min_w_0().h_10().flex().items_center().gap_1().overflow_x_scroll().track_scroll(&handle).children(tabs);
    div().flex_1().min_w_0().flex().items_center().child(row).child(looks.size_0()).when(*more.read(cx), |el| {
        el.child(mute_button("MdChevronRight", 20., "Scroll tabs".into(), t).rounded_full().tooltip(tip("Scroll tabs", t)).on_click(move |_, window, cx| {
            roll_across(&roll, &handle, f32::from(handle.bounds().size.width) * 0.7, None, window, cx);
        }))
    })
}

/// Goes the wheel's way frame by frame, to its end.
fn roll_on(rolling: Entity<Rolling>, scroll: Scroll, window: &Window) {
    window.on_next_frame(move |window, cx| {
        let (by, on) = rolling.update(cx, |r, _| (r.roll.step(), r.roll.rolls()));
        scroll.by(by);
        if !matches!(&scroll, Scroll::Area(a) if window.rolled(a, a.offset())) {
            window.refresh();
        }
        if on {
            roll_on(rolling, scroll, window);
        }
    });
}

#[derive(Clone, Copy, PartialEq)]
pub enum Bar {
    Plain,
    /// A press beside the handle goes a page that way.
    Pages,
    /// Only the wheel glides.
    Unseen,
}

/// How far from its place's ends a scroll bar begins and ends: 2, or more where it would leave the round corner of the box
/// that all of this is in, which cuts it off only at its straight edges.
fn clear_of_corners(at: Bounds<Pixels>, window: &Window) -> (f32, f32) {
    let (clip, all) = (window.content_mask().bounds, window.viewport_size());
    if clip.right() - at.right() > px(6.) || clip.size.width > all.width - px(4.) || clip.size.height > all.height - px(4.) {
        return (2., 2.);
    }
    let m = crate::mods::mods();
    let round: f32 = if m.material { 28. } else if m.liquid_glass { 34. } else { 16. };
    let inside = 2. + f32::from(clip.right() - at.right());
    let clear = round - (round * round - (round - inside).max(0.).powi(2)).sqrt();
    let from = |off: Pixels| (clear - f32::from(off)).max(2.);
    (from(at.top() - clip.top()), from(clip.bottom() - at.bottom()))
}

/// Readest's scroll bar over its parent, which is filled by what scrolls: it shows for a while after
/// each move, and can be dragged. It makes the mouse wheel glide, too, as it does in a browser.
pub fn scroll_bar(id: impl Into<ElementId>, scroll: Scroll, kind: Bar) -> impl IntoElement {
    let id = id.into();
    canvas(
        |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
        move |bounds, hitbox, window, cx| {
            let rolling = window.use_keyed_state(id, cx, |_, _| Rolling {
                held: None, roll: Roll::default(), last: None, used: None, waits: false, fade: Fade::new(150.),
            });
            let (at, most, shows) = scroll.place();
            if kind == Bar::Pages
                && let Some(there) = SOUGHT.with_borrow_mut(|s| s.as_mut().filter(|s| s.since.is_none()).and_then(|s| s.at.inspect(|_| s.since = Some(Instant::now()))))
            {
                // To the middle, as far as that goes.
                let by = f32::from(there.center().y - bounds.center().y);
                rolling.update(cx, |r, _| r.roll.push((at + by).clamp(0., most.max(0.)) - at));
                roll_on(rolling.clone(), scroll.clone(), window);
            }
            if most < 1. || shows < 1. {
                return;
            }
            // As the `os-theme-dark` of its scroll bars has it, which Readest uses with every theme. In a box it ends before the
            // round corners.
            let (head, foot) = clear_of_corners(bounds, window);
            let track = f32::from(bounds.size.height) - head - foot;
            let length = (track * shows / (shows + most)).max(33.).min(track);
            let bar = Bounds::new(point(bounds.right() - px(10.), bounds.top()), size(px(10.), bounds.size.height));
            let handle = Bounds::new(bar.origin + point(px(2.), px(head + at.clamp(0., most) / most * (track - length))), size(px(6.), px(length)));
            let mouse = window.mouse_position();
            let over = hitbox.is_hovered(window) && bar.contains(&mouse);
            let ((shown, fades), fade, held, wait) = rolling.update(cx, |r, _| {
                if r.last.replace(at).is_some_and(|last| (last - at).abs() > 0.5) || r.held.is_some() || over && r.fade.show_now() > 0. {
                    r.used = Some(Instant::now());
                }
                let on = r.used.is_some_and(|u| u.elapsed() < BAR);
                (r.fade.show(on), r.fade.clone(), r.held.is_some(), on && !std::mem::replace(&mut r.waits, on))
            });
            if wait {
                let rolling = rolling.downgrade();
                window
                    .spawn(cx, async move |cx| {
                        cx.background_executor().timer(BAR + Duration::from_millis(10)).await;
                        let _ = cx.update(|window, cx| {
                            let _ = rolling.update(cx, |r, _| r.waits = false);
                            window.refresh();
                        });
                    })
                    .detach();
            }
            if (shown > 0. || fades) && kind != Bar::Unseen {
                let strong = if held { 0.66 } else if over && handle.contains(&mouse) { 0.55 } else { 0.44 };
                let scroll = scroll.clone();
                let moving = move || {
                    let (opacity, fades) = fade.now();
                    let (to, rolls) = (scroll.place().0, matches!(&scroll, Scroll::Area(a) if a.is_rolling()));
                    let by = point(px(0.), px((to.clamp(0., most) - at.clamp(0., most)) / most * (track - length)));
                    (gpui::Motion { by, opacity, ..Default::default() }, fades || rolls)
                };
                window.with_moving(Rc::new(moving), |window| window.paint_quad(fill(handle, hsla(0., 0., 0., strong)).corner_radii(px(3.))));
            }

            let (rolls, to) = (rolling.clone(), scroll.clone());
            let wheel = hitbox.clone();
            window.on_mouse_event(move |e: &ScrollEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || !wheel.should_handle_scroll(window) {
                    return;
                }
                let ScrollDelta::Lines(lines) = e.delta else {
                    return rolls.update(cx, |r, _| r.roll = Roll::default()); // a touchpad glides by itself
                };
                if lines.y == 0. || lines.x.abs() > lines.y.abs() {
                    return;
                }
                let (at, most, _) = to.place();
                let was = rolls.update(cx, |r, _| {
                    let was = r.roll.rolls();
                    let end = at + r.roll.left();
                    r.roll.push((end - lines.y * NOTCH).clamp(0., most) - end);
                    was
                });
                if !was {
                    roll_on(rolls.clone(), to.clone(), window);
                }
                cx.stop_propagation();
            });
            if shown == 0. && !held || kind == Bar::Unseen {
                return;
            }
            let (press, to) = (rolling.clone(), scroll.clone());
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture || e.button != MouseButton::Left || !bar.contains(&e.position) || !hitbox.is_hovered(window) {
                    return;
                }
                let on_handle = e.position.y >= handle.top() && e.position.y <= handle.bottom();
                if on_handle {
                    press.update(cx, |r, _| (r.held, r.roll) = (Some(f32::from(e.position.y - handle.origin.y)), Roll::default()));
                } else if kind == Bar::Pages {
                    let by = if e.position.y < handle.top() { -shows } else { shows };
                    press.update(cx, |r, _| {
                        r.roll = Roll::default();
                        r.roll.push((at + by).clamp(0., most) - at);
                    });
                    roll_on(press.clone(), to.clone(), window);
                } else {
                    return;
                }
                window.refresh();
                cx.stop_propagation();
            });
            let drag = rolling.clone();
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture {
                    return;
                }
                if let Some(from) = drag.read(cx).held {
                    let top = f32::from(e.position.y - bar.origin.y) - head - from;
                    scroll.go((top / (track - length).max(1.) * most).clamp(0., most));
                    window.refresh();
                    cx.stop_propagation();
                } else if bar.contains(&e.position) != over {
                    window.refresh();
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture && rolling.read(cx).held.is_some() {
                    rolling.update(cx, |r, _| r.held = None);
                    window.refresh();
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

/// Something that scrolls up and down in what is around it, with its bar.
#[derive(IntoElement)]
pub struct Scrolls {
    around: Div,
    inside: Stateful<Div>,
    kind: Bar,
    at: Option<ScrollHandle>,
}

pub fn scrolls(around: Div, inside: Stateful<Div>) -> Scrolls {
    Scrolls { around, inside, kind: Bar::Plain, at: None }
}

impl Scrolls {
    pub fn pages(mut self) -> Self {
        self.kind = Bar::Pages;
        self
    }

    /// Its place is kept there, for when it comes back.
    pub fn at(mut self, at: Option<ScrollHandle>) -> Self {
        self.at = at;
        self
    }
}

impl RenderOnce for Scrolls {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let id = self.inside.interactivity().element_id.clone().expect("a Stateful has one");
        let at = self.at;
        let handle = at.unwrap_or_else(|| window.use_keyed_state(ElementId::Name(format!("{id} at").into()), cx, |_, _| ScrollHandle::new()).read(cx).clone());
        // All of it is laid out: some way up and down it is only moved.
        let (off, most) = (handle.offset().y, handle.max_offset().y);
        handle.is_enough((handle.is_rolling() && most > px(1.)).then(|| (point(px(0.), (off - px(400.)).max(-most)), point(px(0.), (off + px(400.)).min(px(0.))))));
        self.around
            .relative()
            .min_h_0()
            .flex()
            .flex_col()
            .child(self.inside.flex_auto().min_h_0().overflow_y_scroll().track_scroll(&handle))
            .child(scroll_bar(ElementId::Name(format!("{id} bar").into()), Scroll::Area(handle), self.kind))
    }
}

impl Readest {
    /// A menu's line that closes the menu and does something.
    pub fn pick(
        &self, label: impl Into<SharedString>, icon: &'static str, cx: &mut Context<Self>,
        does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.keeps(label, icon, cx, move |this, window, cx| {
            this.menu = None;
            does(this, window, cx);
        })
    }

    /// The same for one of several, of which one is chosen: Material fills that one.
    pub fn choose(
        &self, label: impl Into<SharedString>, on: bool, cx: &mut Context<Self>,
        does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        self.pick(label, check(on), cx, does).when_some(self.theme.material.filter(|_| on), |el, m| el.bg(m.picked).text_color(m.on_picked))
    }

    /// One that leaves it open: what it does is seen, and may be undone at once.
    pub fn keeps(
        &self, label: impl Into<SharedString>, icon: &'static str, cx: &mut Context<Self>,
        does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) -> Stateful<Div> {
        item(label, icon, &self.theme).on_click(cx.listener(move |this, _, window, cx| {
            does(this, window, cx);
            cx.notify();
        }))
    }

    /// The line that syncs, and tells when that was.
    pub fn pick_sync(&self, cx: &mut Context<Self>, does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Div {
        let line = match self.syncing {
            true => item_with(self.synced(), Some(SyncIcon(self.theme)), &self.theme),
            false => item(self.synced(), "MdSync", &self.theme),
        }.on_click(cx.listener(move |this, _, window, cx| {
            does(this, window, cx);
            cx.notify();
        }));
        div().flex().flex_col().child(line).child(self.keeps_wide())
    }

    /// As wide as the longest that is ever said of the last sync, so that a menu stays as wide while it is open.
    pub fn keeps_wide(&self) -> Div {
        div().h_0().overflow_hidden().invisible().child(item("Synced a few seconds ago", "", &self.theme))
    }

    /// A line that opens more lines below it.
    pub fn fold(&self, key: &'static str, label: impl Into<SharedString>, icon: &'static str, py: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let turned = self.unfolded.get(key).map_or(0., |f| f[1].show_now());
        // It goes round and down a bit.
        let arrow = gpui::Transformation::rotate(gpui::percentage(turned / 2.)).with_translation(point(px(0.), px(turned * 2. - 1.)));
        match self.face.as_ref().filter(|_| key == "account") {
            Some(face) => item_with(label, Some(gpui::img(face.clone()).size_full().rounded_full().object_fit(gpui::ObjectFit::Cover)), &self.theme),
            None => item(label, icon, &self.theme),
        }
            .py(px(py))
            .pr(px(10.))
            .child(self::icon("MenuArrow", 10., self.theme.text).with_transformation(arrow))
            .on_click(cx.listener(move |this, _, _, cx| {
                let on = this.toggle_fold(key, cx);
                match key {
                    "Group by..." => this.set(|s| s.library_group_by_expanded = on),
                    "Sort by..." => this.set(|s| s.library_sort_by_expanded = on),
                    _ => {}
                }
                cx.notify();
            }))
    }

    pub fn toggle_fold(&mut self, key: &'static str, cx: &App) -> bool {
        let on = !self.is_unfolded(key);
        let fades = self.unfolded.entry(key).or_insert_with(|| Fade::folds(false));
        if self.theme.eink || cx.reduce_motion() {
            *fades = Fade::folds(on);
        } else {
            for fade in fades { fade.show(on); }
        }
        on
    }

    pub fn is_unfolded(&self, key: &str) -> bool {
        self.unfolded.get(key).is_some_and(|f| f[0].is_on())
    }

    /// The lines that `fold` opens, as far as they are open.
    pub fn unfolds(&self, key: &str, lines: impl FnOnce(Div) -> Div) -> Option<Unfold> {
        let part = self.unfolded.get(key)?[0].show_now();
        (part > 0.).then(|| Unfold { lines: lines(div().w_full().flex().flex_col()).into_any_element(), part, high: None })
    }

    /// The same field and selection behavior as direct page entry. The draft
    /// stays local until submit or blur, so typing a decimal never repaginates.
    pub fn editable_value(
        &self, label: &'static str, value: f32, range: (f32, f32), shown: Div, cx: &mut Context<Self>,
        set: impl Fn(&mut Self, f32, &mut Context<Self>) + Clone + 'static,
    ) -> AnyElement {
        use crate::field::Typed;
        if range.0 >= range.1 {
            return shown.into_any_element();
        }
        let key = (label, range);
        if let Some(input) = self.number_input.as_ref().filter(|edit| edit.key == key) {
            let field = input.field.clone();
            return div().id("editing-value").w(px(64.)).h_8().py_1().px_1().rounded_md()
                .border_1().border_color(self.theme.primary).bg(self.theme.base100).text_color(self.theme.text)
                .on_mouse_down_out(cx.listener(|this, _, window, cx| this.focus.focus(window, cx)))
                .child(field).into_any_element();
        }
        shown.id("value").role(Role::Button).aria_label(format!("Edit {label}, {value}")).cursor_text()
            .rounded_md().hover({ let color = self.theme.base200; move |style| style.bg(color) })
            .on_click(cx.listener(move |this, _, window, cx| {
                let field = cx.new(|cx| {
                    let mut f = Field::new("", cx);
                    f.set(decimal(value).to_string(), cx);
                    f.select_all(cx);
                    f
                });
                cx.subscribe_in(&field, window, |this, field, event: &Typed, window, cx| {
                    if matches!(event, Typed::Changed) { return; }
                    if matches!(event, Typed::Escape) {
                        this.number_input.take_if(|e| e.field == *field);
                    }
                    this.focus.focus(window, cx);
                    cx.notify();
                }).detach();
                let id = field.entity_id();
                cx.on_blur(&field.focus_handle(cx), window, move |this, _, cx| {
                    if let Some(edit) = this.number_input.take_if(|e| e.field.entity_id() == id) {
                        if let Some(to) = entered(edit.field.read(cx).text(), range).filter(|v| *v != decimal(value)) {
                            (edit.set)(this, to, cx);
                        }
                        cx.notify();
                    }
                }).detach();
                field.focus_handle(cx).focus(window, cx);
                this.number_input = Some(NumberInput { key, field, set: Box::new(set.clone()) });
                cx.notify();
            })).into_any_element()
    }

    /// A number with − and +.
    pub fn stepper(
        &self, label: &'static str, value: f32, step: f32, range: (f32, f32), cx: &mut Context<Self>,
        set: impl Fn(&mut Self, f32, &mut Context<Self>) + Clone + 'static,
    ) -> Stateful<Div> {
        self.stepped(label, div().min_w_6().mr_3().text_right(), value, step, range, cx, set)
    }

    pub fn stepped(
        &self, label: &'static str, number: Div, value: f32, step: f32, (min, max): (f32, f32), cx: &mut Context<Self>,
        set: impl Fn(&mut Self, f32, &mut Context<Self>) + Clone + 'static,
    ) -> Stateful<Div> {
        let t = &self.theme;
        let to = move |by: f32| decimal(value + by).clamp(min, max);
        let shown = number.min_w(px(36.)).h_8().flex().items_center().justify_end().child(decimal(value).to_string());
        let turn = |name: &'static str, does: &'static str, by: f32, cx: &mut Context<Self>| {
            let (set, new) = (set.clone(), to(by));
            let on = if by > 0. { value < max } else { value > min };
            if !on {
                return div().id(does).role(Role::Button).aria_label(does).size_8().flex_none().flex().items_center().justify_center().child(icon(name, 16., t.faint(0.2)));
            }
            round_in(t.text, name, 32., 16., does, t).on_click(cx.listener(move |this, _, _, cx| {
                set(this, new, cx);
                cx.notify();
            }))
        };
        div()
            .id(label)
            .flex()
            .items_center()
            .gap_2()
            .child(self.editable_value(label, value, (min, max), shown, cx, set.clone()))
            .child(turn("FiMinus", "Decrease", -step, cx))
            .child(turn("FiPlus", "Increase", step, cx))
    }

    /// A part of the whole, 0 to 1, on a line to drag along.
    pub fn slider(&self, id: &'static str, now: f32, step: f32, cx: &mut Context<Self>, set: impl Fn(&mut Self, f32) + Clone + 'static) -> Div {
        let (t, this) = (self.theme, cx.entity().downgrade());
        let line = canvas(|b, window, _| window.insert_hitbox(b, gpui::HitboxBehavior::Normal), move |b, hit, window, cx| {
            let held = window.use_keyed_state(id, cx, |_, _| false);
            let apple = glass(Kind::Button, &t).is_some();
            if let Some(m) = &t.material {
                crate::material::paint_slider(b, now, *held.read(cx), &t, m, window);
            } else if apple {
                let on = *held.read(cx);
                paint_apple_slider(b, now, on, &t, window, cx);
            }
            let (knob, room) = (px(20.), b.size.width - px(20.));
            let at = room * now.clamp(0., 1.);
            let middle = b.center().y;
            let bar = Bounds::new(point(b.origin.x, middle - px(5.)), size(b.size.width, px(10.)));
            if t.material.is_none() && !apple {
                window.paint_quad(fill(bar, t.text.opacity(0.1)).corner_radii(px(5.)));
                window.paint_quad(fill(Bounds::new(bar.origin, size(at + knob / 2., px(10.))), t.text).corner_radii(px(5.)));
                window.paint_quad(fill(Bounds::new(point(b.origin.x + at, middle - knob / 2.), size(knob, knob)), t.solid).corner_radii(knob / 2.).border_widths(px(4.)).border_color(t.text));
            }
            let go = move |x: Pixels, cx: &mut gpui::App| {
                let to = ((x - b.origin.x - knob / 2.) / room).clamp(0., 1.);
                let set = set.clone();
                let _ = this.update(cx, |this, cx| {
                    set(this, (to / step).round() * step);
                    cx.notify();
                });
            };
            let (press, drag, moved) = (held.clone(), held.clone(), go.clone());
            window.on_mouse_event(move |e: &gpui::MouseDownEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Bubble && e.button == MouseButton::Left && hit.is_hovered(window) {
                    press.update(cx, |held, _| *held = true);
                    go(e.position.x, cx);
                }
            });
            window.on_mouse_event(move |e: &gpui::MouseMoveEvent, phase, _, cx| {
                if phase == gpui::DispatchPhase::Capture && *drag.read(cx) {
                    moved(e.position.x, cx);
                }
            });
            window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, _, cx| {
                if phase == gpui::DispatchPhase::Capture && *held.read(cx) {
                    held.update(cx, |held, _| *held = false);
                }
            });
        });
        div().w(px(128.)).h(px(if t.material.is_some() { 32. } else if glass(Kind::Button, &t).is_some() { 26. } else { 20. })).relative().cursor_pointer().child(line.size_full()).child(finger())
    }

    /// The shade behind a dialog. A press on it closes that.
    pub fn shade(&self, cx: &mut Context<Self>) -> Div {
        self.shaded(0.5, cx)
    }

    /// One this dark.
    pub fn shaded(&self, dark: f32, cx: &mut Context<Self>) -> Div {
        // Under a phone's own bars, too.
        darkens(div().absolute().top(-self.inset.top).bottom(-self.inset.bottom).left(-self.inset.left).right(-self.inset.right).occlude(), if self.theme.eink { 0. } else { dark }).on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                cx.notify();
            }),
        )
    }

    /// A dialog's box in the middle of the window, with its title and a button to close it.
    pub fn panel(&self, title: impl Into<SharedString>, width: f32, body: impl IntoElement, cx: &mut Context<Self>) -> AnyElement {
        self.panel_of(1., title, width, body, cx)
    }

    /// One that has only this part of a narrow window's height.
    pub fn panel_of(&self, part: f32, title: impl Into<SharedString>, width: f32, body: impl IntoElement, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let title = title.into();
        if self.slim {
            let id = SharedString::from(format!("sheet of {title}"));
            let body = scrolls(div().my_2().flex_1().min_h_0(), div().id(id).size_full().child(body));
            return self.sheet_dialog(part, t.base100, div().flex_1().min_h_0().flex().flex_col().child(self.sheet_head(title, part, cx)).child(body), cx);
        }
        let body = if short() { scrolls(div().flex_1().min_h_0(), div().id("body").size_full().child(body)).into_any_element() } else { body.into_any_element() };
        self.placed(
            part,
            self.shade(cx),
            dialog_box(width, &t)
                    .child(
                        div()
                            .h_12()
                            .flex_none()
                            .px_3()
                            .flex()
                            .items_center()
                            .child(div().size_6())
                            .child(div().flex_1().text_center().font_weight(FontWeight::BOLD).child(title))
                            .child(round("MdClose", 24., 16., "Close", &t).on_click(cx.listener(|this, _, window, cx| {
                                this.close_dialog(window, cx);
                                cx.notify();
                            }))),
                    )
                    .child(body),
        )
    }

    /// A dialog's box where it belongs: in the middle, or on the edge of a low window with this part of its height.
    pub fn placed(&self, part: f32, shade: Div, inside: Stateful<Div>) -> AnyElement {
        let high = self.room.height * part;
        let shade = shade.flex().justify_center();
        let large = self.theme.large;
        let zoomed = |inside| springs(motion::DIALOG, zoomed(large, inside));
        let shade = if short() { shade.items_end().child(zoomed(inside.h(high).max_h(high))) } else { shade.items_center().p_4().child(zoomed(inside)) };
        shade.into_any_element()
    }
}

/// As high as this, or as a narrow window lets it be.
pub fn tall(high: f32) -> Div {
    if slim() || short() { div().h_full() } else { div().h(px(high)) }
}

pub fn dialog_box(width: f32, t: &Theme) -> Stateful<Div> {
    div()
        .id("dialog")
        .role(Role::Dialog)
        .occlude()
        // A press in it is not one on the shade.
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .opacity(t.boxes)
        .w(px(width))
        .max_w_full()
        .max_h_full()
        .flex()
        .flex_col()
        .rounded(px(if t.material.is_some() { 28. } else { 16. })).curved(26.)
        .overflow_hidden()
        .bg(t.base100)
        .text_color(t.text)
        .text_size(px(em(14.)))
        .line_height(px(em(21.)))
        .raised(&t, Styled::shadow_2xl)
        .glassy(Kind::Menu, t)
}

/// How something comes in and goes out with Animations Redux.
#[derive(Clone, Copy)]
pub enum How {
    /// Out of what was pressed, and back into it.
    Grows,
    Fades,
    /// It is there at once, and fades as it goes.
    Goes,
    /// From so many times its own width and height away.
    From(f32, f32),
    /// From its own height below, faintly; or from above, for -1.
    Rises(f32),
    /// As one page after the other.
    Turns,
    /// As one part of a page after the other, which never pushes.
    Leafs,
    /// From the right, faintly, and back to there; or the left, for -1.
    Beside(f32),
    /// Out of a tip this far along its lower edge, or its upper one.
    Tip(f32, bool),
    /// The same of its right edge, or its left one.
    Side(f32, bool),
}

impl How {
    /// How it is seen when this much of it is there.
    fn seen(self, there: f32, goes: bool, b: Bounds<Pixels>, out_of: Option<Point<Pixels>>) -> gpui::Motion {
        let (off, all) = (1. - there, gpui::Motion::default());
        match self {
            Self::Grows => {
                let around = out_of.map_or(b.center(), |p| point(p.x.clamp(b.left(), b.right()), p.y.clamp(b.top(), b.bottom())));
                gpui::Motion { scale: 1. - if motion::expressive() { 0.2 } else { 0.1 } * off, around, opacity: (2. * there).min(1.), ..all }
            }
            Self::Tip(x, low) => Self::Grows.seen(there, goes, b, Some(point(b.left() + px(x), if low { b.bottom() } else { b.top() }))),
            Self::Side(y, right) => Self::Grows.seen(there, goes, b, Some(point(if right { b.right() } else { b.left() }, b.top() + px(y)))),
            Self::Goes if !goes => all,
            Self::Fades | Self::Goes => gpui::Motion { opacity: there, ..all },
            Self::Rises(y) => gpui::Motion { by: point(px(0.), b.size.height * (y * off)), scale: 1. - 0.06 * off, around: b.center(), opacity: (1.5 * there).min(1.), ..all },
            Self::Beside(x) => gpui::Motion { by: point(px(24. * x * off), px(0.)), opacity: there, ..all },
            Self::From(x, y) => gpui::Motion { by: point(b.size.width * (x * off), b.size.height * (y * off)), ..all },
            // What leads further pushes its way in: both are whole, side by side.
            Self::Turns if motion::WAY.get().abs() > 1. => {
                gpui::Motion { by: point(b.size.width * (off * motion::WAY.get().signum() * if goes { -1. } else { 1. }), px(0.)), ..all }
            }
            Self::Turns | Self::Leafs => {
                // Neither way when it has only just opened.
                let (way, shows) = (motion::WAY.get().clamp(-1., 1.), if goes { 2. * there - 1. } else { 1.25 * there - 0.25 });
                gpui::Motion { by: point(px(28. * off * if goes { -way } else { way }), px(0.)), opacity: shows.clamp(0., 1.), ..all }
            }
        }
    }
}

struct Moves {
    id: ElementId,
    child: AnyElement,
    how: How,
    lasts: f32,
}

/// Something that comes and goes like this, if things are to move. It is where it belongs at once for the pointer.
pub fn moves(id: impl Into<ElementId>, how: How, lasts: f32, child: impl IntoElement) -> AnyElement {
    let child = child.into_any_element();
    if motion::redux().is_none() { child } else { Moves { id: id.into(), child, how, lasts }.into_any_element() }
}

/// A menu or a dialog; one for each place in the code that has some.
#[track_caller]
pub fn springs(lasts: f32, child: impl IntoElement) -> AnyElement {
    moves(ElementId::CodeLocation(*std::panic::Location::caller()), How::Grows, lasts, child)
}

/// Something with a shade over all that is behind it, which comes and goes on its own.
pub fn darkens(el: Div, dark: f32) -> Div {
    let color = hsla(0., 0., 0., dark);
    if motion::redux().is_none() { el.bg(color) } else { el.child(moves("shade", How::Fades, motion::DIALOG, div().absolute().inset_0().bg(color))) }
}

impl Element for Moves {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.prepaint(window, cx);
    }

    fn paint(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, at: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        let Some(id) = id else { return };
        let (how, lasts, of) = (self.how, self.lasts, (window.window_handle().window_id(), id.clone()));
        let life = motion::life(&of, at, lasts, matches!(how, How::Grows | How::Rises(_) | How::Tip(..) | How::Side(..)));
        let comes = life.clone();
        let moving = Rc::new(move || {
            let (there, _, moves) = comes.there.get().now();
            (how.seen(there, false, at, comes.out_of), moves)
        });
        let leaves = Rc::new(move || motion::leaves(&of, &life, lasts).map(|there| how.seen(there, true, at, life.out_of)));
        let paint = |window: &mut Window| window.with_moving(moving, |window| window.with_leave(id, gpui::Motion::default(), leaves, |window| self.child.paint(window, cx)));
        if matches!(how, How::Turns) { window.with_clip(at, paint) } else { paint(window) }
    }
}

/// The room that a side panel this wide (or 0) has beside the page, as it comes and goes: the page has the rest of it, so its
/// other edge stays where it is.
pub fn makes_room(wide: f32, window: &mut Window, cx: &mut App) -> f32 {
    let to = (wide > 0.) as u8 as f32;
    let (room, moves) = window.use_keyed_state("makes room", cx, |_, _| (Spring::at(to), wide)).update(cx, |(there, was), _| {
        if motion::redux().is_none() {
            *there = Spring::at(to);
        }
        if wide > 0. {
            *was = wide;
        }
        let (at, moves) = there.go(to, if wide > 0. { motion::SIDE } else { motion::SIDE / 1.5 });
        (at * *was, moves)
    });
    if moves {
        window.request_animation_frame();
    }
    room.max(0.)
}

/// Whether a panel is beside the page (1) or over it (0), and what is between as that changes while it is there.
pub fn pins(there: bool, pinned: bool, window: &mut Window, cx: &mut App) -> f32 {
    let to = pinned as u8 as f32;
    let (at, moves) = window.use_keyed_state("pins", cx, |_, _| (Spring::at(to), there)).update(cx, |(way, was), _| {
        if !std::mem::replace(was, there) || motion::redux().is_none() {
            *way = Spring::at(to);
        }
        way.go(to, motion::SIDE)
    });
    if moves {
        window.request_animation_frame();
    }
    at.clamp(0., 1.)
}

/// Something of which nothing is seen beside where it is, however far what is in it moves.
pub fn clipped(el: impl IntoElement) -> AnyElement {
    Clipped(el.into_any_element()).into_any_element()
}

struct Clipped(AnyElement);

impl Element for Clipped {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.0.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.0.prepaint(window, cx);
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, at: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        window.with_clip(at, |window| self.0.paint(window, cx));
    }
}

/// Something that is painted this far from where it is.
pub struct Aside {
    child: AnyElement,
    by: By,
    /// How it is seen going once it isn't there.
    leaves: Option<(ElementId, gpui::Leaves)>,
    /// A cover in it isn't there yet.
    waits: bool,
}

enum By {
    /// As far as this says when it is drawn.
    Once(Box<dyn FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> gpui::Motion>),
    /// As this says for each frame, also for those that draw nothing anew.
    Moves(Box<dyn FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> gpui::Moving>),
}

pub fn aside(child: impl IntoElement, by: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> gpui::Motion + 'static) -> Aside {
    Aside { child: child.into_any_element(), by: By::Once(Box::new(by)), leaves: None, waits: false }
}

/// The same for what goes its way without being drawn anew.
pub fn on_its_way(child: impl IntoElement, by: impl FnOnce(Bounds<Pixels>) -> gpui::Moving + 'static) -> Aside {
    Aside { child: child.into_any_element(), by: By::Moves(Box::new(|at, _, _| by(at))), leaves: None, waits: false }
}

impl Aside {
    pub fn leaves(mut self, id: impl Into<ElementId>, how: impl Fn() -> Option<gpui::Motion> + 'static) -> Self {
        self.leaves = Some((id.into(), Rc::new(how)));
        self
    }
}

impl Element for Aside {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        self.leaves.as_ref().map(|l| l.0.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let others = crate::covers::WAITS.replace(false);
        let id = self.child.request_layout(window, cx);
        self.waits = crate::covers::WAITS.replace(others || crate::covers::WAITS.get());
        (id, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.child.prepaint(window, cx);
    }

    fn paint(&mut self, id: Option<&GlobalElementId>, _: Option<&InspectorElementId>, at: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        crate::covers::WAITS.set(self.waits);
        let by = std::mem::replace(&mut self.by, By::Once(Box::new(|_, _, _| gpui::Motion::default())));
        let (motion, moving) = match by {
            By::Once(by) => (by(at, window, cx), None),
            By::Moves(by) => (gpui::Motion::default(), Some(by(at, window, cx))),
        };
        let leaves = self.leaves.take().zip(id);
        let paint = |window: &mut Window| match leaves {
            Some(((_, leaves), id)) => window.with_leave(id, motion, leaves, |window| self.child.paint(window, cx)),
            None => window.with_motion(motion, |window| self.child.paint(window, cx)),
        };
        match moving {
            Some(moving) => window.with_moving(moving, paint),
            None => paint(window),
        }
    }
}

/// Something that fills its place, and whose picture is kept: while there is no `child`, that of the last frame is painted again.
pub struct Kept(&'static str, Option<AnyElement>);

pub fn kept(id: &'static str, child: Option<AnyElement>) -> AnyElement {
    Kept(id, child).into_any_element()
}

impl Element for Kept {
    type RequestLayoutState = ();
    type PrepaintState = ();

    // What is in it is the same with it and without.
    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let id = match &mut self.1 {
            Some(child) => child.request_layout(window, cx),
            None => window.request_layout(gpui::Style { size: size(gpui::relative(1.).into(), gpui::relative(1.).into()), ..Default::default() }, [], cx),
        };
        (id, ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        if let Some(child) = &mut self.1 {
            child.prepaint(window, cx);
        }
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        match &mut self.1 {
            Some(child) => window.keep(self.0, |window| child.paint(window, cx)),
            None => drop(window.paint_again(self.0)),
        }
    }
}

/// Of a row of tabs: where it begins, and where the one picked is. What is behind that one glides from one to the next,
/// and so do the tabs themselves when one gets longer.
#[derive(Clone, Default)]
pub struct Track {
    base: Rc<Cell<Point<Pixels>>>,
    picked: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Track {
    /// Whether what is behind the picked one is drawn on its own: if it moves, or is glass.
    fn draws(t: &Theme) -> bool {
        motion::redux().is_some() || glass(Kind::Bar, t).is_some() || t.material.is_some()
    }

    /// What is behind the picked one; the first thing in the row.
    pub fn mark(&self, id: &'static str, picked: impl Into<ElementId>, t: &Theme, color: Hsla, round: f32) -> Option<AnyElement> {
        if !Self::draws(t) {
            return None;
        }
        // On glass it is a shade, and a drop of clear glass only on its way.
        let floats = glass(Kind::Bar, t).is_some();
        let drop = glass(Kind::Button, t).filter(|_| floats && motion::redux().is_some()).map(|mut g| {
            (g.tint[3], g.frost) = (0., 0.);
            g
        });
        // A temporary third glass layer over Settings would switch the
        // toolbar behind it to Morphe mid-slide. Keep the moving tint.
        #[cfg(target_os = "ios")]
        let drop = drop.filter(|g| id != "tab picked" || g.system == 0. || !crate::glass::native_available());
        let color = if floats { t.text.opacity(0.1) } else { color };
        let (this, begins, picked) = (self.clone(), self.base.clone(), picked.into());
        // Material's are round, and those of a bar are no wider than this.
        let (color, round) = t.material.map_or((color, round), |m| (m.picked, 999.));
        let most = (t.material.is_some() && id != "tab picked" && id != "shelf picked").then_some(size(px(64.), px(32.)));
        Some(canvas(move |b, _, _| begins.set(b.origin), move |_, _, window, cx| {
            let Some(b) = this.picked.take() else { return };
            let from = this.base.get();
            let to = [b.origin.x - from.x, b.origin.y - from.y, b.size.width, b.size.height].map(f32::from);
            let state = window.use_keyed_state(id, cx, |_, _| (picked.clone(), to.map(Spring::at)));
            let springs = state.update(cx, |(was, s), _| {
                // The same one elsewhere is there at once.
                if std::mem::replace(was, picked.clone()) == picked {
                    s.iter_mut().zip(to).for_each(|(s, to)| s.shift(to - s.to));
                } else if motion::redux().is_none() {
                    *s = to.map(Spring::at);
                }
                s.iter_mut().zip(to).for_each(|(s, to)| { s.run(to, motion::TAB); });
                *s
            });
            let place = move |at: [f32; 4]| {
                let at = Bounds::new(from + point(px(at[0]), px(at[1])), size(px(at[2]), px(at[3])));
                most.map_or(at, |most| Bounds::centered_at(at.center(), most.min(&at.size)))
            };
            // It is painted where it goes to, and moved there: for that nothing is drawn anew.
            let (glassy, rest) = (drop.is_some(), place(to));
            let moving = move |of_glass: bool| move || {
                let now = springs.map(|s| s.now());
                let at = place(now.map(|n| n.0));
                let far = if glassy { (now.iter().zip(to).map(|(n, to)| (n.0 - to).abs()).sum::<f32>() / 24.).min(1.) } else { 0. };
                let opacity = if of_glass { far } else { 1. - 0.7 * far };
                (gpui::Motion { by: at.origin - rest.origin, grow: at.size.width - rest.size.width, opacity, ..Default::default() }, now.iter().any(|n| n.2))
            };
            let round = px(if floats { 999. } else { round }).min(rest.size.height / 2.);
            window.with_moving(Rc::new(moving(false)), |window| window.paint_quad(fill(rest, color).corner_radii(round)));
            if let Some(drop) = drop.filter(|_| moving(true)().1) {
                let at = rest.dilate(px(4.));
                window.with_moving(Rc::new(moving(true)), |window| window.paint_glass(at, (at.size.height / 2.).into(), drop));
            }
        }).absolute().top_0().left_0().size_0().into_any_element())
    }

    /// In the picked one, instead of what is behind it.
    pub fn here<E: Styled + ParentElement>(&self, el: E, t: &Theme, color: Hsla) -> E {
        if !Self::draws(t) {
            return el.bg(color);
        }
        let picked = self.picked.clone();
        el.child(canvas(move |b, _, _| picked.set(Some(b)), |_, _, _, _| ()).absolute().inset_0())
    }

    /// One of the row.
    pub fn glides(&self, id: impl Into<ElementId>, child: impl IntoElement) -> AnyElement {
        if motion::redux().is_none() {
            return child.into_any_element();
        }
        let (base, id) = (self.base.clone(), id.into());
        let by = move |at: Bounds<Pixels>, window: &mut Window, cx: &mut App| -> gpui::Moving {
            let to = f32::from(at.origin.x - base.get().x);
            let state = window.use_keyed_state(id, cx, |_, _| Spring::at(to));
            let spring = state.update(cx, |s, _| {
                let _ = s.go(to, motion::TAB);
                *s
            });
            Rc::new(move || {
                let (now, _, moves) = spring.now();
                (gpui::Motion { by: point(px(now - to), px(0.)), ..Default::default() }, moves)
            })
        };
        Aside { child: child.into_any_element(), by: By::Moves(Box::new(by)), leaves: None, waits: false }.into_any_element()
    }
}

/// Something that is painted so many times as large as it is laid out, around its middle.
struct Zoomed {
    child: AnyElement,
    by: f32,
    /// What it is told of the pointer.
    press: Option<Entity<Press>>,
}

/// Of so many sizes only that letters are drawn anew for few of them.
pub fn zoomed(by: f32, child: impl IntoElement) -> AnyElement {
    let (child, by) = (child.into_any_element(), (by * 200.).round() / 200.);
    if by == 1. { child } else { Zoomed { child, by, press: None }.into_any_element() }
}

/// What gives way when it is pressed, and maybe grows when the pointer is over it.
#[derive(IntoElement)]
pub struct Presses {
    id: ElementId,
    child: AnyElement,
    /// How large it gets by the pointer over it, and by the press.
    to: [f32; 2],
    /// How long the button is down before that counts as a press, in seconds, and how long the way takes in ms.
    delay: f32,
    lasts: f32,
    curve: Bezier,
    /// What half a second of it does.
    held: Option<Held>,
    spring: bool,
}

type Held = Box<dyn Fn(&mut Window, &mut App)>;

#[derive(Default)]
struct Press {
    over: bool,
    down: Option<(gpui::Point<Pixels>, Moment)>,
    /// It was held, or moved away, so letting go isn't a click any more.
    spent: bool,
    size: Glide,
    spring: Option<Spring>,
    finger: Option<(gpui::TouchId, Point<Pixels>)>,
}

impl Press {
    fn contact(&mut self, event: &gpui::TouchEvent, over: bool) -> bool {
        if self.finger.is_some_and(|(id, _)| id != event.id) { return false }
        let next = match event.phase {
            TouchPhase::Started if over => Some((event.id, event.position)),
            TouchPhase::Moved => self.finger.filter(|(_, at)| (event.position - *at).magnitude() <= 10.),
            _ => None,
        };
        std::mem::replace(&mut self.finger, next) != next
    }
}

/// A single spring per window, shared by all the ordinary clickable controls.
/// The topmost action wins so a nested button never also compresses its row.
#[derive(Default)]
struct ButtonPress {
    target: Option<GlobalElementId>,
    press: Press,
}

fn press_spring(spring: &mut Spring, to: f32, down: bool) {
    if spring.to != to {
        if down { spring.aim(to, 134., 0.92); } else { spring.aim(to, 238., 0.60); }
    }
}

impl gpui::ControlPress for ButtonPress {
    fn input(&mut self, event: &dyn std::any::Any, target: Option<&GlobalElementId>) -> bool {
        let p = &mut self.press;
        let down = if let Some(e) = event.downcast_ref::<gpui::TouchEvent>() {
            if !p.contact(e, target.is_some()) { return false }
            p.finger.is_some()
        } else if let Some(e) = event.downcast_ref::<MouseDownEvent>() {
            if e.button != MouseButton::Left || target.is_none() { return false }
            p.down = Some((e.position, Moment::now()));
            true
        } else if let Some((start, _)) = p.down {
            let released = event.downcast_ref::<MouseUpEvent>().is_some_and(|e| e.button == MouseButton::Left);
            let away = event.downcast_ref::<MouseMoveEvent>().is_some_and(|e| (e.position - start).magnitude() > 10.);
            if !released && !away && !event.is::<gpui::MouseExitEvent>() { return false }
            p.down = None;
            false
        } else {
            return false;
        };
        if down && self.target.as_ref() != target {
            self.target = target.cloned();
            p.spring = None;
        }
        let spring = p.spring.get_or_insert_with(|| Spring::at(0.));
        press_spring(spring, down as u8 as f32, down);
        // A very short tap may land and lift between two frames.
        if !down && spring.now().0 < 0.1 && spring.now().1 <= 0. && (event.is::<MouseUpEvent>()
            || event.downcast_ref::<gpui::TouchEvent>().is_some_and(|e| e.phase == TouchPhase::Ended)) {
            spring.push(0.65, 200.);
        }
        true
    }

    fn motion(&self, id: &GlobalElementId, bounds: Bounds<Pixels>) -> Option<gpui::Moving> {
        if self.target.as_ref() != Some(id) { return None }
        let spring = self.press.spring?;
        if spring.to == 0. && !spring.now().2 { return None }
        let around = bounds.center();
        // Small icons give like covers. A full-width row moves only a few pixels.
        let depth = (6. / f32::from(bounds.size.width.max(bounds.size.height)).max(1.)).min(0.085);
        Some(Rc::new(move || {
            let (at, _, moves) = spring.now();
            let scale = 1. - depth * at.clamp(-0.18, 1.);
            (gpui::Motion { scale, around, ..Default::default() }, moves)
        }))
    }
}

#[test]
fn redux_buttons_press_on_contact_without_moving_the_hit_target() {
    use gpui::ControlPress;
    let id = GlobalElementId::default();
    let mut button = ButtonPress::default();
    let touch = |phase, x| gpui::TouchEvent {
        id: gpui::TouchId(4), phase, position: point(px(x), px(0.)), ..Default::default()
    };
    let area = Bounds::new(point(px(2.), px(6.)), size(px(40.), px(32.)));
    let start = Instant::now();
    motion::tick(start);
    assert!(!button.input(&touch(TouchPhase::Started, 0.), None));
    assert!(button.input(&touch(TouchPhase::Started, 0.), Some(&id)));
    motion::tick(start + Duration::from_millis(32));
    let (held, _) = button.motion(&id, area).unwrap()();
    assert!(held.scale < 1. && held.scale >= 0.915);
    assert_eq!(held.around, area.center());
    let row = Bounds::new(area.origin, size(px(320.), px(44.)));
    assert!(button.motion(&id, row).unwrap()().0.scale > held.scale);
    assert!(button.input(&touch(TouchPhase::Moved, 13.), None));
    assert_eq!(button.press.spring.unwrap().to, 0.);
    assert!(!button.input(&touch(TouchPhase::Ended, 13.), None));
    for i in 2..50 { motion::tick(start + Duration::from_millis(i * 32)); }
    assert!(button.motion(&id, area).is_none());
    assert!(button.input(&touch(TouchPhase::Started, 0.), Some(&id)));
    assert!(button.input(&touch(TouchPhase::Ended, 0.), Some(&id)));
    assert!(button.press.spring.unwrap().now().1 > 0.);
}

#[test]
fn shelf_feedback_releases_on_lift_scroll_or_cancellation() {
    let mut press = Press::default();
    let mut contact = |id, phase, x| press.contact(&gpui::TouchEvent {
        id: gpui::TouchId(id), phase, position: gpui::point(px(x), px(0.)), ..Default::default()
    }, true);
    assert!(contact(1, TouchPhase::Started, 0.));
    assert!(!contact(2, TouchPhase::Ended, 0.));
    assert!(!contact(1, TouchPhase::Moved, 9.));
    assert!(contact(1, TouchPhase::Moved, 11.));
    assert!(!contact(1, TouchPhase::Moved, 0.));
    assert!(contact(3, TouchPhase::Started, 0.));
    assert!(contact(3, TouchPhase::Cancelled, 0.));
    assert!(contact(4, TouchPhase::Started, 0.));
    assert!(contact(4, TouchPhase::Ended, 0.));
    assert!(press.finger.is_none() && press.down.is_none() && !press.spent);
}

pub fn presses(id: impl Into<ElementId>, to: [f32; 2], lasts: f32, curve: Bezier, child: impl IntoElement) -> Presses {
    Presses { id: id.into(), child: child.into_any_element(), to, delay: 0., lasts, curve, held: None, spring: false }
}

impl Presses {
    /// Covers have room to move. A full-width row needs a lighter touch.
    pub fn shelf(mut self) -> Self {
        self.spring = motion::redux().is_some();
        if self.spring {
            self.delay = 0.;
            self.to[1] = if self.to[1] < 1. { 0.935 } else { 0.982 };
        }
        self
    }

    pub fn after(mut self, delay: f32) -> Self {
        self.delay = delay;
        self
    }

    pub fn held(mut self, does: impl Fn(&mut Window, &mut App) + 'static) -> Self {
        self.held = Some(Box::new(does));
        self
    }
}

impl RenderOnce for Presses {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        // Dialog pills and auto-scroll controls have their own press size.
        // Give them the same immediate contact and release as covers.
        self.spring |= self.to[1] < 1. && window.control_press.is_some();
        let press = window.use_keyed_state(self.id, cx, |_, _| Press { size: Glide::at(1.), ..Default::default() });
        let waits = self.held.is_some();
        let long = press.update(cx, |p, _| {
            let long = self.held.is_some() && p.down.is_some_and(|(_, since)| since.past() >= 0.5);
            if long {
                (p.down, p.spent) = (None, true);
            }
            long
        });
        if let Some(does) = self.held.filter(|_| long) {
            window.on_next_frame(move |window, cx| does(window, cx));
        }
        let (by, moves) = press.update(cx, |p, _| {
            let held = if self.spring && p.finger.is_some() { Some(true) } else { p.down.map(|(_, since)| since.past() >= self.delay) };
            let to = if held == Some(true) { self.to[1] } else if p.over { self.to[0] } else { 1. };
            let (by, moves) = if self.spring {
                let spring = p.spring.get_or_insert_with(|| Spring::at(1.));
                press_spring(spring, to, held == Some(true));
                let (by, _, moves) = spring.now();
                (by, moves)
            } else {
                p.spring = None;
                p.finger = None;
                p.size.go(to, self.lasts, self.curve)
            };
            (by, moves || held == Some(false) || waits && p.down.is_some())
        });
        if moves {
            window.request_animation_frame();
        }
        Zoomed { child: self.child, by: if self.spring { by } else { (by * 200.).round() / 200. }, press: Some(press) }
    }
}

impl Element for Zoomed {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui::Hitbox>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.child.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, at: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) -> Option<gpui::Hitbox> {
        window.with_layout_zoom(self.by, at.center(), |window| self.child.prepaint(window, cx));
        self.press.is_some().then(|| window.insert_hitbox(at, gpui::HitboxBehavior::Normal))
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), hit: &mut Option<gpui::Hitbox>, window: &mut Window, cx: &mut App) {
        // The book or swatch already moves. Its nested actions still respond.
        let custom = window.custom_press;
        window.custom_press |= self.press.is_some();
        window.with_zoom(self.by, |window| self.child.paint(window, cx));
        window.custom_press = custom;
        let (Some(press), Some(hit)) = (self.press.clone(), hit.take()) else { return };
        // A phone can synthesize the mouse click only on lift. Start visual
        // feedback at first contact, leaving taps, long presses and scrolling
        // entirely to the existing gesture handlers.
        if press.read(cx).spring.is_some() {
            let (press, area) = (press.clone(), hit.clone());
            window.on_mouse_event(move |e: &gpui::TouchEvent, phase, window, cx| {
                if phase != DispatchPhase::Capture { return }
                if e.phase != TouchPhase::Started && press.read(cx).finger.is_none() { return }
                let over = e.phase == TouchPhase::Started && area.is_hovered(window) && window.pressed_control().is_none();
                if !over && press.read(cx).finger.is_none() { return }
                if press.update(cx, |p, _| p.contact(e, over)) {
                    window.refresh();
                }
            });
        }
        window.on_mouse_event({
            let (press, hit) = (press.clone(), hit.clone());
            move |e: &gpui::MouseDownEvent, phase, window, cx| {
                if phase == gpui::DispatchPhase::Capture && e.button == MouseButton::Left && hit.is_hovered(window) && window.pressed_control().is_none() {
                    press.update(cx, |p, _| (p.down, p.spent) = (Some((e.position, Moment::now())), false));
                    window.refresh();
                }
            }
        });
        window.on_mouse_event({
            let press = press.clone();
            move |e: &gpui::MouseMoveEvent, phase, window, cx| {
                let over = hit.is_hovered(window);
                let changed = phase == gpui::DispatchPhase::Capture && press.update(cx, |p, _| {
                    let gone = p.down.is_some_and(|(at, _)| (e.position - at).magnitude() > 10.);
                    if gone {
                        (p.down, p.spent) = (None, true);
                    }
                    std::mem::replace(&mut p.over, over) != over || gone
                });
                if changed {
                    window.refresh();
                }
            }
        });
        window.on_mouse_event(move |_: &gpui::MouseUpEvent, phase, window, cx| match phase {
            gpui::DispatchPhase::Capture => if press.update(cx, |p, _| p.down.take().is_some()) {
                window.refresh();
            },
            // This is heard before what is in it hears it.
            gpui::DispatchPhase::Bubble => if press.update(cx, |p, _| std::mem::take(&mut p.spent)) && !cx.has_active_drag() {
                cx.stop_propagation();
            },
        });
    }
}

/// Something that fades in as it comes, as Readest's dialogs do.
#[derive(IntoElement)]
pub struct Appears {
    id: ElementId,
    what: Div,
    still: bool,
}

pub fn appears(id: impl Into<ElementId>, what: Div, t: &Theme) -> Appears {
    // It comes in as everything does if things are to move.
    Appears { id: id.into(), what, still: t.eink || motion::redux().is_some() }
}

impl RenderOnce for Appears {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let since = *window.use_keyed_state(self.id, cx, |_, _| Moment::now()).read(cx);
        let part = if self.still { 1. } else { crate::motion::part(since, 0., 100.) };
        if part < 1. {
            window.request_animation_frame();
        }
        self.what.opacity(curve(crate::motion::EASE_OUT, part))
    }
}

/// Something at the bottom that comes up the last 8 px to where it is, `below` above the edge.
#[derive(IntoElement)]
pub struct Rises {
    id: ElementId,
    what: Div,
    below: f32,
    still: bool,
}

pub fn rises(id: impl Into<ElementId>, what: Div, below: f32, t: &Theme) -> Rises {
    Rises { id: id.into(), what, below, still: t.eink }
}

impl RenderOnce for Rises {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let since = *window.use_keyed_state(self.id, cx, |_, _| Moment::now()).read(cx);
        let part = if self.still { 1. } else { crate::motion::part(since, 0., 200.) };
        if part < 1. {
            window.request_animation_frame();
        }
        let part = curve(TAILWIND, part);
        self.what.bottom(px(self.below - 8. * (1. - part))).opacity(part)
    }
}

/// An icon that goes round to where it is to be: `to` in parts of a turn.
#[derive(IntoElement)]
pub struct Turns {
    id: ElementId,
    picture: Svg,
    to: f32,
    still: bool,
}

pub fn turns(id: impl Into<ElementId>, picture: Svg, to: f32, t: &Theme) -> Turns {
    Turns { id: id.into(), picture, to, still: t.eink }
}

impl RenderOnce for Turns {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let glide = window.use_keyed_state(self.id, cx, |_, _| Glide::at(self.to));
        let lasts = if self.still || cx.reduce_motion() { 0. } else if motion::redux().is_some() { motion::MENU } else { 150. };
        let (at, moves) = glide.update(cx, |g, _| g.go(self.to, lasts, TAILWIND));
        if moves {
            window.request_animation_frame();
        }
        self.picture.with_transformation(gpui::Transformation::rotate(gpui::percentage(at.rem_euclid(1.))))
    }
}

/// Something that fills its place at half its size, as with CSS's `zoom`.
pub struct Halved(pub AnyElement);

impl Element for Halved {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let mut style = gpui::Style::default();
        style.size = size(gpui::relative(1.).into(), gpui::relative(1.).into());
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, at: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        // It is told its place, and not moved there.
        window.with_layout_zoom(0.5, gpui::Point::default(), |window| self.0.prepaint_as_root(at.origin * 2., at.size.map(|side| (side * 2.).into()), window, cx));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        window.with_zoom(0.5, |window| self.0.paint(window, cx));
    }
}

/// daisyUI's and Tailwind's `ease-out`.
pub const OUT: Bezier = (0., 0., 0.2, 1.);

/// Give each window its theme's hover treatment, including custom actions
/// outside the shared button and menu builders.
pub fn hover_feedback(window: &mut Window, t: &Theme, reduce: bool) {
    let (tint, duration) = hover_style(t, reduce);
    window.control_hover = Some((tint, duration, |part| curve(OUT, part)));
    if reduce || t.eink || motion::redux().is_none() {
        window.control_press = None;
    } else if window.control_press.is_none() {
        window.control_press = Some(Box::<ButtonPress>::default());
    }
}

// Material and Liquid Glass highlight the control surface and keep its label steady.
pub(crate) fn hover_layer(t: &Theme) -> Option<(Hsla, f32)> {
    if t.material.is_some() {
        Some((t.text.opacity(0.08), 150.))
    } else if glass(Kind::Button, t).is_some() || glass(Kind::Menu, t).is_some() {
        Some((t.text.opacity(0.11), 170.))
    } else {
        None
    }
}

pub(crate) fn hover_style(t: &Theme, reduce: bool) -> (Hsla, Duration) {
    let (tint, ms) = hover_layer(t).unwrap_or((t.primary.opacity(0.12), 200.));
    let ms = if reduce || t.eink { 0. } else { ms / motion::redux().unwrap_or(1.) };
    (tint, Duration::from_millis(ms.round() as u64))
}

/// What is hovered or chosen goes over into its colors.
pub trait Fades: InteractiveElement {
    /// The other themes use the window's shared hover layer instead.
    fn readest_hover(self, t: impl std::borrow::Borrow<Theme>, style: impl FnOnce(gpui::StyleRefinement) -> gpui::StyleRefinement) -> Self {
        if hover_layer(t.borrow()).is_some() { self } else { self.hover(style) }
    }

    /// As daisyUI has it for its buttons.
    fn fades(self, t: impl std::borrow::Borrow<Theme>) -> Self {
        if t.borrow().eink { self } else { self.fade_colors(Duration::from_millis(200), |part| curve(OUT, part)) }
    }

    /// As Tailwind has it for what isn't one, in so many ms.
    fn fades_in(self, t: impl std::borrow::Borrow<Theme>, ms: f32) -> Self {
        if t.borrow().eink { self } else { self.fade_colors(Duration::from_millis(ms as u64), |part| curve(TAILWIND, part)) }
    }
}

impl<T: InteractiveElement> Fades for T {}

/// Lines of which only the upper part shows while they come or go. What is below them moves along.
pub struct Unfold {
    lines: AnyElement,
    part: f32,
    /// How wide it was, by which its lines are broken, and how high it was then.
    high: Option<Rc<Cell<(Option<Pixels>, Pixels)>>>,
}

impl Element for Unfold {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        let wide = self.high.as_ref().and_then(|h| h.get().0);
        let whole = self.lines.layout_as_root(size(wide.map_or(AvailableSpace::MaxContent, AvailableSpace::Definite), AvailableSpace::MaxContent), window, cx);
        let mut style = gpui::Style { flex_shrink: 0., ..Default::default() };
        match &self.high {
            Some(high) => high.set((wide, whole.height)),
            None => style.min_size.width = whole.width.into(),
        }
        style.size.height = (whole.height * self.part).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, at: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        let room = size(AvailableSpace::Definite(at.size.width), AvailableSpace::MaxContent);
        if let Some(high) = &self.high && high.get().0 != Some(at.size.width) {
            high.set((Some(at.size.width), high.get().1));
            window.request_animation_frame();
        }
        window.with_content_mask(Some(ContentMask { bounds: at }), |window| self.lines.prepaint_as_root(at.origin, room, window, cx));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, at: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        window.with_content_mask(Some(ContentMask { bounds: at }), |window| self.lines.paint(window, cx));
        if self.part < 1. {
            window.request_animation_frame();
        }
    }
}

type ApplyNumber = Box<dyn Fn(&mut Readest, f32, &mut Context<Readest>)>;

pub struct NumberInput {
    key: (&'static str, (f32, f32)),
    field: Entity<Field>,
    set: ApplyNumber,
}

fn decimal(n: f32) -> f32 {
    (n * 100.).round() / 100.
}

fn entered(text: &str, (min, max): (f32, f32)) -> Option<f32> {
    let text = text.trim();
    if min >= max || !text.bytes().all(|b| b.is_ascii_digit() || matches!(b, b'-' | b'.' | b',')) {
        return None;
    }
    let n = text.replace(',', ".").parse::<f32>().ok()?;
    n.is_finite().then(|| decimal(n.clamp(min, max)).clamp(min, max))
}

#[test]
fn number_entry_uses_the_range_independently_of_the_button_increment() {
    assert_eq!(entered("17", (0., 144.)), Some(17.));
    assert_eq!(entered(" 17.5 ", (8., 120.)), Some(17.5));
    assert_eq!(entered("-0,25", (-4., 8.)), Some(-0.25));
    assert_eq!(entered(".625", (0., 1.)), Some(0.63));
    assert_eq!(entered("9999", (100., 900.)), Some(900.));
    assert_eq!(entered("0", (13.5, 120.)), Some(13.5));
    assert_eq!(entered("30", (20., 20.)), None);
    for text in ["", "-", ".", "1e3", "NaN", "inf", "1,2.3", "8px"] {
        assert_eq!(entered(text, (0., 100.)), None);
    }
}
