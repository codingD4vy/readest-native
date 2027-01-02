//! What Readest has for phones: in a narrow window the reader's bar at the bottom with the panels that come
//! up from behind it, and sheets for what is beside the page elsewhere.

use crate::{
    glass::{Glassy, Kind, glass},
    Pull, Readest,
    motion::Fade,
    settings::Tab as Page,
    sidebar::Tab,
    pulls::Swiped,
    theme::{self, Theme},
    ui::{self, Fades, Raised, big, icon},
};
use gpui::{
    AnyElement, Bounds, Context, Div, FontWeight, HitboxBehavior, MouseButton, MouseDownEvent, Pixels, Role, SharedString, Stateful, Window, canvas, div,
    fill, prelude::*, px, size,
};
use readest_core::{phone, reader::Ask};

/// What the bar's buttons bring up.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tray {
    Color,
    Progress,
    Font,
}

impl Tray {
    fn height(self) -> f32 {
        match self {
            Self::Color if !phone() => 140.,
            Self::Progress => 199.,
            _ => 216.,
        }
    }
}

/// How high the bar is, with a line above its buttons, and where it floats.
pub const BAR: f32 = 65.;
const CAPSULE: f32 = 58.;

pub fn trays() -> [Fade; 3] {
    std::array::from_fn(|_| Fade::new(150.))
}

/// Where a slider is, what it goes through, and how it looks.
struct Track {
    label: &'static str,
    now: f32,
    from: f32,
    to: f32,
    step: f32,
    high: f32,
    /// A tap on an end goes one step, not all the way.
    steps: bool,
    ends: [AnyElement; 2],
    bubble: AnyElement,
}

/// What is on the part of a track that is full, and on its bubble.
fn on_full(t: &Theme) -> gpui::Hsla {
    t.material.map_or(t.text, |m| m.on_primary)
}

impl Readest {
    /// Distance from the page edge, excluding the safe area below the page.
    pub fn bottom_clearance(&self) -> f32 {
        let floats = crate::glass::afloat(&self.theme);
        let bottom = f32::from(self.over_page().bottom);
        if !self.phone {
            return bottom + crate::reader::FOOTER + if floats { 8. } else { 0. };
        }
        let bar = bottom + if floats { CAPSULE + 12. } else { BAR };
        let open = self.tray.filter(|_| self.reader.as_ref().is_some_and(|r| r.bars));
        // A closing tray still covers the page until its last frame.
        let high = [Tray::Color, Tray::Progress, Tray::Font].into_iter()
            .filter(|tray| open == Some(*tray) || !self.theme.eink && self.trays[*tray as usize].show_now() > 0.)
            .map(Tray::height).fold(0., f32::max);
        if high == 0. { bar } else { bar + high + if floats { 8. } else { -1. } }
    }

    /// The bar, as far as it has come up, with the panels behind it.
    pub fn render_bottom(&mut self, shown: f32, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let below = f32::from(self.inset.bottom + self.over_page().bottom);
        let (floats, low, track) = (crate::glass::afloat(&t), below + 12., ui::Track::default());
        let mods = crate::mods::mods();
        let compact = mods.compact_bar;
        let shortcut = self.reflow_mode().filter(|_| mods.reflow_button);
        let beside = self.beside(window) > 0.;
        let count = if beside { 4. } else { 5. } + if shortcut.is_some() { 1. } else { 0. };
        let width = f32::from(self.room.width);
        let slot = ((width - 40.) / count).clamp(0., 58.);
        let gone = BAR + if floats { low } else { below };
        let open = self.reader.as_ref().is_some_and(|r| r.bars).then_some(self.tray).flatten();
        let mut panels = Vec::new();
        for (i, tray) in [Tray::Color, Tray::Progress, Tray::Font].into_iter().enumerate() {
            let on = open == Some(tray);
            let (up, moves) = self.trays[i].slide(on);
            let up = if t.eink { on as u8 as f32 } else { up };
            if moves && !t.eink {
                window.request_animation_frame();
            }
            if up == 0. {
                continue;
            }
            let high = tray.height();
            let inside = match tray {
                Tray::Color => self.color_tray(window, cx),
                Tray::Progress => self.progress_tray(cx),
                Tray::Font => self.font_tray(cx),
            };
            panels.push(
                div().absolute().left_0().right_0().bottom(px(BAR - 1. + below - (1. - up) * high)).occlude().px_4().pt_8().pb_4()
                    .bg(if t.eink { t.base100 } else { t.base200 }).when(t.eink, |el| el.border_t_1().border_color(t.text))
                    .when(floats, |el| el.left(px(16.)).right(px(16.)).bottom(px(low + CAPSULE + 8. - (1. - up) * 24.)).opacity(up).rounded(px(28.)).when(t.material.is_some(), Styled::shadow_lg).glassy(Kind::Menu, &t))
                    .flex().flex_col().items_center().gap_8().child(inside),
            );
        }
        let heard = self.reader.as_ref().is_some_and(|r| r.listening.heard.is_some());
        let button = |name: &'static str, size: f32, label: &'static str, on: bool| {
            ui::mute_button(name, size, label.into(), &Theme { text: if on { t.blue() } else { t.text }, ..t })
                .when(shortcut.is_some(), |b| b.w(px(slot)).h(px(44.)))
        };
        let tray = |b: Stateful<Div>, to: Tray, cx: &mut Context<Self>| {
            b.when(floats && shortcut.is_none(), |b| b.w(px(if t.material.is_some() { 64. } else { 62. } - if compact { 6. } else { 0. })).h(px(CAPSULE - 10.))).when((floats || t.material.is_some()) && open == Some(to), |b| track.here(b, &t, t.base300)).on_click(cx.listener(move |this, _, _, cx| {
                if this.pulls.was_pulled() {
                    return;
                }
                this.tray = (this.tray != Some(to)).then_some(to);
                cx.notify();
            }))
        };
        // Where it floats each has as much of it as the others, so that the outer ones are as far from its round ends as from its
        // edges, and more.
        let cell = |b: AnyElement| if floats || shortcut.is_some() { div().flex_1().flex().items_center().justify_center().child(b).into_any_element() } else { b };
        let inset = if compact { ((width - 40. - count * 58.) / 2.).max(0.) } else { 0. };
        let aside = 16. + inset;
        let bar = div().absolute().left_0().right_0().bottom_0().h(px(BAR + below)).occlude().px_8().pt_4().flex().map(|el| if compact { el.justify_center().gap(px(28.)) } else { el.justify_between() })
            .border_t_1().border_color(if t.eink { t.text } else { t.base300.opacity(0.5) }).bg(if t.eink { t.base100 } else { t.base200 })
            .when(shortcut.is_some() && !floats, |el| el.pt_0().pb(px(below)).items_center().gap_0().px(px(12. + inset)))
            // One of glass floats.
            .when(floats, |el| el.left(px(aside)).right(px(aside)).bottom(px(low)).h(px(CAPSULE)).pt_0().px(px(4.)).gap_0().items_center().rounded_full().when(t.material.is_some(), Styled::shadow_lg).glassy(Kind::Bar, &t))
            .children(track.mark("tray picked", open.map_or(9, |o| o as usize), &t, t.base300, CAPSULE / 2. - 4.))
            .when(!beside, |el| {
                el.child(cell(button("IoIosList", 23., "Table of Contents", false).on_click(cx.listener(|this, _, _, cx| {
                    this.tray = None;
                    if let Some(r) = &mut this.reader {
                        r.bars = false;
                        r.side.searching = false;
                    }
                    this.show_tab(Tab::Contents, cx);
                    cx.notify();
                })).into_any_element()))
            })
            .child(cell({
                let button = tray(button("PiSun", 20., "Color", open == Some(Tray::Color)), Tray::Color, cx);
                self.pulls(Swiped::Colors, button, window, cx)
            }))
            .child(cell({
                let button = tray(button("RxSlider", 20., "Reading Progress", open == Some(Tray::Progress)), Tray::Progress, cx);
                self.pulls(Swiped::Pages, button, window, cx)
            }))
            .child(cell(tray(button("RiFontFamily", 18., "Font & Layout", open == Some(Tray::Font)), Tray::Font, cx).into_any_element()))
            .when_some(shortcut, |el, on| {
                let app = cx.entity().downgrade();
                let label = if on { "Show original PDF" } else { "Read in Reflow" };
                let b = button("FiBookOpen", 20., label, on)
                    .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                    .tooltip(ui::tip(format!("{label} · Right-click for settings"), &t))
                    .when(on, |b| b.bg(t.base300).border_1().border_color(t.blue()))
                    .child(ui::held(move |e, _, cx| {
                        e.phase == gpui::TouchPhase::Started && app.update(cx, |this, cx| this.reflow_options(cx)).is_ok()
                    }))
                    .on_mouse_down(MouseButton::Right, cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.reflow_options(cx);
                    }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = None;
                        this.tray = None;
                        if let Some(r) = &mut this.reader { r.bars = false; }
                        this.switch_reflow(!on);
                        cx.notify();
                    }));
                el.child(cell(b.into_any_element()))
            })
            .child(cell(match self.cover_slot(38., cx) {
                Some(slot) => div().h(px(32.)).flex().items_center().child(slot).into_any_element(),
                None => button("MdOutlineHeadphones", 20., "Speak", heard).on_click(cx.listener(move |this, _, _, cx| {
                    this.tray = None;
                    if let Some(r) = this.reader.as_mut().filter(|_| heard) {
                        r.bars = false;
                    }
                    this.speak(false, cx);
                })).into_any_element(),
            }));
        div().id("footer").absolute().left_0().right_0().bottom(-self.inset.bottom - px((1. - shown) * gone)).h(px(BAR + below)).children(panels).child(bar).into_any_element()
    }

    fn color_tray(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let own = self.settings.replicas.themes();
        let (mode, now) = self.settings.theme(true);
        let choice = |id: SharedString, back, front, on: bool| {
            div().id(id.clone()).role(Role::Button).aria_label(id).relative().h(px(40.)).min_w(px(80.)).px_3().flex_none().flex().items_center().justify_center().rounded_lg().capsule().cursor_pointer()
                .bg(back).text_color(front).lined(&t)
                .map(|el| if on { el.child(div().absolute().inset(px(-4.)).rounded(px(12.)).border_2().border_color(t.primary)) } else { el.hover(|s| s.opacity(0.8)) })
        };
        let dark = theme::is_dark(mode, window);
        let colors: Vec<_> = self.theme_colors().into_iter().map(|(name, label)| {
            let c = Theme::new(theme::colors(&name, &own), dark);
            choice(label.clone().into(), c.base100, c.text, now == name).text_xs().line_height(px(16.)).font_weight(FontWeight::MEDIUM).child(label).on_click(cx.listener(move |this, _, _, cx| {
                this.set(|s| s.theme_color = name.clone());
                cx.notify();
            }))
        }).collect();
        let night = Theme::new(theme::colors(now, &own), true);
        let (label, picture) = self.theme_mode();
        let next = choice(label.into(), night.base100, night.text, mode == "dark").child(icon(picture, 20., night.text)).on_click(cx.listener(|this, _, _, cx| {
            this.next_theme_mode();
            cx.notify();
        }));
        let light = phone().then(|| {
            let level = self.lit();
            let sun = |size, color| icon("PiSun", size, color).into_any_element();
            // As evenly as the eye sees it.
            let light = Track { label: "Screen Brightness", now: level.sqrt() * 100., from: 0., to: 100., step: 1., high: 44., steps: false, ends: [sun(16., on_full(&t)), sun(24., t.text)], bubble: div().child(format!("{:.0}", level * 100.)).into_any_element() };
            self.track(light, cx, |this, to, done, _, _| this.light_up((to * to / 100.).round() / 100., done)).mb_8()
        });
        div().w_full()
            .children(light)
            .child(div().p_2().text_sm().line_height(px(20.)).font_weight(FontWeight::MEDIUM).child("Color"))
            .child(div().id("theme-colors").w_full().overflow_x_scroll().p_2().flex().gap_3().children(colors).child(next))
    }

    fn progress_tray(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let page = r.page.clone();
        let (number, numbers) = page.as_ref().map_or((0, 0), |p| (p.number, p.numbers));
        let at = r.slide.unwrap_or(if numbers > 0 { number as f32 / numbers as f32 } else { 0. });
        let pill = self.scrub_label().unwrap_or_else(|| div().rounded_full().bg(t.base100).lined(&t).px_2().py_1().text_size(px(16.)).line_height(px(24.)).child(self.page_number(true, cx)));
        let slide = Track {
            label: "Reading Progress", now: at * 100., from: 0., to: 100., step: 1., high: big(28.), steps: false, ends: [div().into_any_element(), div().into_any_element()],
            bubble: div().child(format!("{:.0}%", at * 100.)).into_any_element(),
        };
        let slide = self.track(slide, cx, |this, to, done, width, _| {
            if let Some(r) = &mut this.reader { r.scrub_to(to / 100., width, done); }
        });
        let (back, forward) = page.as_ref().map_or((false, false), |p| (p.back.is_some(), p.can_go_forward));
        let rtl = r.rtl();
        let buttons: [(&'static str, &'static str, bool, fn() -> Ask); 6] = [
            ("RiArrowLeftDoubleLine", "Previous Section", true, || Ask::Section(-1)),
            ("RiArrowLeftSLine", "Previous Page", true, || Ask::Turn(-1)),
            ("RiArrowGoBackLine", "Go Back", back, || Ask::Back),
            ("RiArrowGoForwardLine", "Go Forward", forward, || Ask::Forward),
            ("RiArrowRightSLine", "Next Page", true, || Ask::Turn(1)),
            ("RiArrowRightDoubleLine", "Next Section", true, || Ask::Section(1)),
        ];
        // Mirrored for a book that is: the first is still the way back, with the arrow of the last.
        let names = buttons.map(|b| b.0);
        let row = buttons.into_iter().enumerate().map(|(i, (name, label, on, ask))| {
            let name = if rtl { names[match i { 2 => 3, 3 => 2, i => 5 - i }] } else { name };
            let el = ui::button(name, 20., label, &t);
            if on { el.on_click(cx.listener(move |this, _, _, _| this.press_footer(ask()))) } else { el.opacity(0.5).cursor_default() }
        });
        let row = div().w_full().flex().map(|el| if rtl { el.flex_row_reverse() } else { el }).justify_between().children(row);
        div().w_full().flex().flex_col().items_center().gap_8()
            .child(ui::turned(div().w_full().flex().flex_col().items_center().gap_4().when(numbers > 0, |el| el.child(pill)).child(slide)))
            .child(ui::turned(row))
    }

    fn font_tray(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let s = &self.settings;
        let words = |text: &'static str, size: f32| div().text_size(px(size)).line_height(px(if size < 13. { 16. } else if size < 15. { 20. } else { 24. })).child(text).into_any_element();
        let small = || [words("Small", 14.), words("Large", 14.)];
        let picture = |name: &'static str| icon(name, big(20.), on_full(&t)).into_any_element();
        let font = self.editable_value("Quick Font Size", s.default_font_size, (s.minimum_font_size, 120.),
            div().size(px(44.)).flex().items_center().justify_center().child(s.default_font_size.to_string()),
            cx, |this, value, _| this.set(|s| s.default_font_size = value));
        let letters = Track { label: "Font Size", now: s.default_font_size, from: 8., to: 30., step: 1., high: 44., steps: true, ends: [words("A", 12.), words("A", 16.)], bubble: font };
        let margin = Track { label: "Page Margin", now: (s.margin_top_px / 88. + s.gap_percent / 10.) * 50., from: 0., to: 100., step: 10., high: 44., steps: true, ends: small(), bubble: picture("TbBoxMargin") };
        let lines = Track { label: "Line Spacing", now: s.line_height * 10., from: 8., to: 24., step: 1., high: 44., steps: true, ends: small(), bubble: picture("RxLineHeight") };
        let more = div().id("More Settings").role(Role::Button).aria_label("More Settings").mt(px(-16.)).self_end().h_8().px_2().flex().items_center().gap(px(6.)).rounded_lg().capsule().cursor_pointer().hover(move |s| s.bg(t.base300.opacity(0.7))).fades(t)
            .text_size(px(14.)).line_height(px(21.)).text_color(t.faint(0.7)).child(icon("PiGear", 16., t.faint(0.7))).child("More Settings").on_click(cx.listener(|this, _, _, cx| {
                if let Some(r) = &mut this.reader {
                    r.bars = false;
                }
                this.tab = Page::Font;
                this.open_settings(cx);
                cx.notify();
            }));
        let half = || div().flex_1().min_w_0();
        div().w_full().flex().flex_col().gap_8()
            .child(self.track(letters, cx, |this, to, _, _, _| this.set(|s| s.default_font_size = to)))
            .child(
                div().w_full().flex().gap_6()
                    .child(half().child(self.track(margin, cx, |this, to, _, _, _| {
                        let margin = (to / 100. * 88.).round();
                        this.set(|s| {
                            (s.margin_top_px, s.margin_bottom_px, s.margin_left_px, s.margin_right_px) = (margin, margin / 2., margin / 2., margin / 2.);
                            s.gap_percent = (to / 10.).round();
                        });
                    })))
                    .child(half().child(self.track(lines, cx, |this, to, _, _, _| this.set(|s| s.line_height = to / 10.)))),
            )
            .child(more)
    }

    /// Readest's `Slider`: a round track, filled up to a bubble on it.
    fn track(&self, track: Track, cx: &mut Context<Self>, set: impl Fn(&mut Self, f32, bool, f32, &mut Context<Self>) + 'static) -> Stateful<Div> {
        let (t, high) = (self.theme, track.high);
        let marks = self.reader.as_ref().filter(|_| track.label == "Reading Progress").map(|r| r.track_marks(track.now / 100.));
        let (now, from, to, step) = (track.now, track.from, track.to, track.step);
        let part = ((now - from) / (to - from)).clamp(0., 1.);
        let set = std::rc::Rc::new(set);
        // A tap at either end goes on by one step, not there. These are never over the bubble.
        let ends = track.steps.then(|| [false, true].map(|up| {
            let set = set.clone();
            let end = div().id(if up { "more" } else { "less" }).occlude().absolute().top_0().bottom_0().max_w(px(high * 1.5)).w(gpui::relative(if up { 1. - part } else { part }));
            let end = end.on_click(cx.listener(move |this, _, _, cx| {
                let value = ((now + if up { step } else { -step }).clamp(from, to) / step).round() * step;
                set(this, value, true, 0., cx);
                cx.notify();
            }));
            let room = div().absolute().top_0().bottom_0();
            if up { room.left(px(high)).right_0().child(end.right_0()) } else { room.left_0().right(px(high)).child(end.left_0()) }
        }));
        let this = cx.entity().downgrade();
        let under = canvas(
            |b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal),
            move |b, hitbox, window, cx| {
                let round = px(high / 2.);
                window.paint_quad(fill(b, t.material.map_or(t.base300.opacity(0.4), |m| m.picked)).corner_radii(round));
                if part > 0. {
                    window.paint_quad(fill(Bounds::new(b.origin, size((b.size.width - px(high)) * part + px(high), b.size.height)), t.material.map_or(t.base300, |_| t.primary)).corner_radii(round));
                }
                let precise = marks.as_ref().is_some_and(|m| m.precise());
                let pad = if precise { round } else { px(8.) };
                if let Some(m) = &marks { m.paint(b, pad, &t, window); }
                let width = (b.size.width - pad * 2.).max(px(1.));
                // Keep the original whole-percent steps for ordinary controls.
                ui::follow_track(track.label, hitbox, track.steps, window, cx, move |p, done, _, cx| {
                    let at = ((p.x - b.left() - pad) / width).clamp(0., 1.) * 100.;
                    let value = if precise { at } else { ((from + at.floor() / 100. * (to - from)) / step).round() * step };
                    let _ = this.update(cx, |this, cx| {
                        set(this, value, done, f32::from(width), cx);
                        cx.notify();
                    });
                });
            },
        );
        let [first, last] = track.ends;
        let bubble = div().size(px(high)).rounded_full().bg(if glass(Kind::Menu, &t).is_some() { crate::material::between(t.solid, t.text, if t.dark { 0.3 } else { 0. }) } else { t.base200 }).when_some(t.material, |el, m| el.bg(t.primary).text_color(m.on_primary)).raised(&t, Styled::shadow_md).flex().items_center().justify_center().text_xs().line_height(px(16.)).child(track.bubble);
        div().id(track.label).role(Role::Slider).aria_label(track.label).aria_numeric_value(f64::from(now)).relative().w_full().h(px(high)).flex_none().cursor_pointer()
            .child(under.absolute().inset_0())
            .child(div().absolute().inset_0().px_6().flex().items_center().justify_between().child(div().text_color(on_full(&t)).child(first)).child(last))
            // It goes as far as leaves it whole: the room for that is its box without its own width.
            .child(div().absolute().top_0().bottom_0().left_0().right(px(high)).child(div().absolute().left(gpui::relative(part)).child(bubble)))
            .children(ends.into_iter().flatten())
    }

    /// The handle at a sheet's top. The sheet rests at this part of the window's height.
    pub fn handle(&self, part: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        div().id("handle").h_6().w_full().flex_none().relative().flex().items_center().justify_center().occlude().cursor(gpui::CursorStyle::ResizeUpDown)
            .child(div().h_1().w_10().rounded_full().bg(self.theme.faint(0.5)))
            .child(ui::finger())
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.sheet.hold(f32::from(e.position.y), this.tall, part);
                this.pull = Some(Pull::Sheet);
                cx.notify();
            }))
    }

    /// The way out of a sheet that has the whole window.
    pub fn sheet_back(&self, label: &'static str, across: f32, cx: &mut Context<Self>, does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> Stateful<Div> {
        // A round button as small as this one squeezes its icon.
        let size = if across < 30. { across - 2. } else { big(22.) };
        div().id(label).role(Role::Button).aria_label(label).occlude().size(px(across)).flex_none().flex().items_center().justify_center().cursor_pointer().child(icon("MdArrowBackIosNew", size, self.theme.text))
            .on_click(cx.listener(move |this, _, window, cx| {
                does(this, window, cx);
                cx.notify();
            }))
    }

    /// The sheet was let go of: it goes back where it rests, or away and what it is of with it.
    pub fn drop_sheet(&mut self, y: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        let Some(soon) = self.sheet.release(f32::from(y)) else { return };
        crate::device::ask("buzz", "light");
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(soon).await;
            let _ = this.update_in(cx, |this, window, cx| {
                if this.dialog.is_some() {
                    this.close_dialog(window, cx);
                    this.going = None;
                } else if this.reader.as_ref().is_some_and(|r| r.over.is_some() || r.writing.is_some()) {
                    this.leave_note(window, cx);
                } else if this.reader.as_ref().is_some_and(|r| r.notebook.open) {
                    this.close_notebook(cx);
                } else {
                    this.set(|s| s.is_side_bar_visible = false);
                }
                this.sheet = Default::default();
                cx.notify();
            });
        })
        .detach();
    }

    /// Something over the whole of a narrow window, or its lower part, that a handle at its top pulls away.
    pub fn over_sheet(&self, part: f32, back: gpui::Hsla, inside: impl IntoElement, cx: &mut Context<Self>) -> AnyElement {
        ui::moves("comes up", ui::How::From(0., 1.), crate::motion::SIDE, self.sheet_of(part, back, false, inside, cx))
    }

    /// One that isn't of glass where others are: glass is for what lies on it then.
    pub fn over_solid(&self, part: f32, back: gpui::Hsla, inside: impl IntoElement, cx: &mut Context<Self>) -> AnyElement {
        ui::moves("comes up", ui::How::From(0., 1.), crate::motion::SIDE, self.sheet_of(part, back, true, inside, cx))
    }

    fn sheet_of(&self, part: f32, back: gpui::Hsla, solid: bool, inside: impl IntoElement, cx: &mut Context<Self>) -> Stateful<Div> {
        let (all, top) = (self.tall, self.sheet.top(part));
        // Clear of the system's bar where it reaches that far up.
        let clear = f32::from(self.over_top()) * (1. - (top * all / 44.).min(1.));
        // One of glass that leaves some of the window free is a card a little in from the edges, and is less clear and at them
        // the higher it is pulled.
        let free = if !solid && glass(Kind::Menu, &self.theme).is_some() { (top / 0.15).min(1.) } else { 0. };
        let (edge, round) = (px(8. * free), px(16. + 18. * free));
        div().id("sheet").absolute().left(edge).right(edge).top(px(top * all)).bottom(edge).occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .pt(px(clear)).pb(self.under_sheet()).rounded_t(round).when(free > 0., |el| el.rounded_b(round)).overflow_hidden().bg(back).when(!solid, |el| el.glassy(Kind::Menu, &self.theme)).when(solid, |el| el.rounded_t(px(38.))).text_color(self.theme.text)
            .map(|mut el| {
                // At the edges it goes on below the window.
                if let Some(glass) = &mut el.style().glass {
                    glass.docked = (free == 0.) as u8 as f32;
                    glass.tint[3] += (0.85 - glass.tint[3]).max(0.) * 0.6 * (1. - free);
                }
                el
            })
            .when(self.theme.eink, |el| el.border_t_1().border_color(self.theme.text))
            .flex().flex_col().child(self.handle(part, cx)).child(inside)
    }

    /// A dialog as Readest has it in a narrow window: over all of it, or over this part of its height.
    pub fn sheet_dialog(&self, part: f32, back: gpui::Hsla, inside: impl IntoElement, cx: &mut Context<Self>) -> AnyElement {
        self.sheet_shade(part)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                cx.notify();
            }))
            .child(ui::moves("comes up", ui::How::From(0., 1.), crate::motion::SIDE, self.sheet_of(part, back, false, inside, cx).opacity(self.theme.boxes).text_size(px(ui::em(14.))).line_height(px(ui::em(21.)))))
            .into_any_element()
    }

    /// Its title, and the way out of one that has the whole window; the handle and the shade do for a shorter one.
    pub fn sheet_head(&self, title: impl Into<SharedString>, part: f32, cx: &mut Context<Self>) -> Div {
        let whole = self.sheet.rest(part) == 0.;
        div().mt_2().h_11().flex_none().relative().px_2().flex().items_center()
            .child(div().absolute().inset_0().px_10().flex().items_center().justify_center().child(div().truncate().font_weight(FontWeight::BOLD).child(title.into())))
            .when(whole, |el| el.child(self.sheet_back("Close", 32., cx, |this, window, cx| this.close_dialog(window, cx))))
    }

    /// The shade under a sheet, which goes with it.
    pub fn sheet_shade(&self, part: f32) -> Div {
        let gone = ((self.sheet.top(part) - self.sheet.rest(part)) / (1. - self.sheet.rest(part)).max(0.01)).clamp(0., 1.);
        ui::darkens(div().absolute().top(-self.inset.top).bottom(-self.inset.bottom).left(-self.inset.left).right(-self.inset.right).occlude(), if self.theme.eink { 0. } else { 0.5 * (1. - gone) })
    }
}
