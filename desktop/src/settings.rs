//! The settings dialog, as in Readest: its frame, and the rows its pages are made of.

mod behavior;
mod font;
mod layout;
pub use behavior::QUICK;
pub use font::FontList;

use crate::{
    Menu, Readest,
    dialogs::Dialog,
    theme::{self, THEMES, Theme},
    ui::{self, Raised, card, heading, icon, noted, row, switch},
};
use gpui::{Anchor, AnyElement, Context, Div, FontWeight, SharedString, Window, div, prelude::*, px, uniform_list};
use readest_core::library::Settings;

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Font,
    Layout,
    Theme,
    Behavior,
    Voice,
    Custom,
}

/// A page behind a row of one of those.
#[derive(Clone, Copy, PartialEq)]
pub enum Sub {
    /// Whether they are being deleted.
    Fonts(bool),
}

/// The lines of a list to choose from.
pub type Options = Vec<(SharedString, SharedString)>;

pub fn options<const N: usize>(all: [(&'static str, &'static str); N]) -> Options {
    all.map(|(value, label)| (value.into(), label.into())).to_vec()
}

const TABS: [(Tab, &str, &str); 6] = [
    (Tab::Font, "RiFontSize", "Font"),
    (Tab::Layout, "RiDashboardLine", "Layout"),
    (Tab::Theme, "VscSymbolColor", "Theme"),
    (Tab::Behavior, "LiaHandPointerSolid", "Behavior"),
    (Tab::Voice, "PiSpeakerHigh", "TTS"),
    (Tab::Custom, "IoAccessibilityOutline", "Custom"),
];

impl Tab {
    /// Puts back what Readest starts with.
    fn reset(self, s: &mut Settings) {
        let d = Settings::default();
        macro_rules! back {
            ($($name:ident)*) => {{ $(s.$name = d.$name;)* }};
        }
        match self {
            Tab::Font => back!(default_font serif_font sans_serif_font monospace_font default_font_size minimum_font_size font_weight override_font
                ignore_publisher_fonts default_c_j_k_font),
            Tab::Layout => back!(use_book_layout override_layout paragraph_margin line_height word_spacing letter_spacing text_indent
                full_justification hyphenation remove_blank_lines margin_top_px margin_bottom_px margin_left_px margin_right_px compact_margin_top_px
                compact_margin_bottom_px compact_margin_left_px compact_margin_right_px gap_percent column_gap_px max_column_count max_inline_size
                max_block_size show_header show_footer show_remaining_time show_remaining_pages show_progress_info progress_style reference_page_count
                show_sticky_progress_bar solid_scrolled_footer show_current_time use24_hour_clock show_current_battery_status show_battery_percentage
                header_footer_font_size header_footer_text_color header_footer_background header_footer_bg_opacity),
            Tab::Theme => back!(theme_mode theme_color override_color invert_img_color_in_dark highlight_opacity tts_highlight_granularity tts_highlight_style),
            Tab::Behavior => back!(scrolled no_continuous_scroll scrolling_overlap hide_scrollbar disable_click fullscreen_click_area swap_click_area
                disable_double_click show_pagination_buttons stable_page_numbers enable_annotation_quick_actions show_instant_draw_button copy_with_citation
                is_eink),
            Tab::Voice => back!(tts_player_style),
            Tab::Custom => back!(user_stylesheet),
        }
    }
}

impl Readest {
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        let css = self.settings.user_stylesheet.clone();
        self.css.update(cx, |f, cx| f.set(css, cx));
        (self.menu, self.sub) = (None, None);
        self.show_fonts(cx);
        self.dialog = Some(Dialog::Settings(self.tab));
    }

    /// A setting that is on or off.
    fn toggle(&self, label: &'static str, on: bool, cx: &mut Context<Self>, set: fn(&mut Settings, bool)) -> AnyElement {
        self.toggle_if(true, label, on, cx, set)
    }

    /// One that means something only while another is on.
    fn toggle_if(&self, can: bool, label: &'static str, on: bool, cx: &mut Context<Self>, set: fn(&mut Settings, bool)) -> AnyElement {
        self.toggle_noted(can, label, "", on, cx, move |s, on| set(s, on))
    }

    /// One that says more of itself.
    fn toggle_noted(&self, can: bool, label: &'static str, note: &'static str, on: bool, cx: &mut Context<Self>, set: impl Fn(&mut Settings, bool) + 'static) -> AnyElement {
        let knob = switch(label, on, &self.theme);
        let knob = if can {
            knob.on_click(cx.listener(move |this, _, _, cx| {
                this.set(|s| set(s, !on));
                cx.notify();
            }))
        } else {
            knob.cursor_default()
        };
        dim(can, noted(label, note, knob, &self.theme))
    }

    fn number(&self, label: &'static str, value: f32, step: f32, range: (f32, f32), cx: &mut Context<Self>, set: fn(&mut Settings, f32)) -> AnyElement {
        self.number_if(true, label, value, step, range, cx, set)
    }

    #[allow(clippy::too_many_arguments)]
    fn number_if(
        &self, can: bool, label: &'static str, value: f32, step: f32, range: (f32, f32), cx: &mut Context<Self>, set: impl Fn(&mut Settings, f32) + Clone + 'static,
    ) -> AnyElement {
        let range = if can { range } else { (value, value) };
        dim(can, row(label, self.stepper(label, value, step, range, cx, move |this, value, _| this.set(|s| set(s, value)))))
    }

    /// A setting that is one of several.
    fn choice(&self, label: &'static str, now: &str, options: Options, cx: &mut Context<Self>, set: impl Fn(&mut Settings, String) + Clone + 'static) -> AnyElement {
        self.choice_if(true, label, now, options, cx, set)
    }

    fn choice_if(
        &self, can: bool, label: &'static str, now: &str, options: Options, cx: &mut Context<Self>, set: impl Fn(&mut Settings, String) + Clone + 'static,
    ) -> AnyElement {
        dim(can, row(label, div().max_w(gpui::relative(0.6)).child(self.value(can, label, now, options, cx, move |this, value, _| this.set(|s| set(s, value))))))
    }

    /// The value something has, which opens the others.
    fn value(
        &self, can: bool, id: impl Into<SharedString>, now: &str, options: Options, cx: &mut Context<Self>,
        set: impl Fn(&mut Self, String, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        let (t, id) = (self.theme, id.into());
        let open = self.menu == Some(Menu::Choice(id.clone()));
        let shown = options.iter().find(|o| o.0 == now).map_or_else(|| SharedString::from(now.to_owned()), |o| o.1.clone());
        let button = div()
            .id(id.clone())
            .role(gpui::Role::ComboBox)
            .aria_label(id.clone())
            .h_9()
            .pl_2()
            .flex()
            .items_center()
            .min_w_0()
            .child(div().min_w_0().truncate().child(shown))
            .child(icon("MdArrowDropDown", 20., t.faint(0.55)))
            .when(can, |el| {
                el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = Some(Menu::Choice(id.clone()));
                    cx.notify();
                }))
            });
        let lines = open.then(|| {
            let lines = options.into_iter().map(|(value, label)| {
                let (on, set) = (value == now, set.clone());
                self.pick(label, ui::check(on), cx, move |this, _, cx| set(this, value.to_string(), cx)).py(px(6.)).pr_3()
            });
            ui::drop_down(Anchor::TopRight, ui::menu(&t).min_w(px(140.)).p(px(6.)).children(lines.collect::<Vec<_>>()))
        });
        div().relative().child(button).children(lines)
    }

    /// A row that leads to a page of its own.
    fn leads(&self, title: &'static str, status: impl Into<SharedString>, cx: &mut Context<Self>, to: Sub) -> AnyElement {
        let (t, status) = (&self.theme, status.into());
        div()
            .id(title)
            .role(gpui::Role::Button)
            .aria_label(title)
            .w_full()
            .py(px(16.))
            .flex()
            .items_center()
            .gap_3()
            .cursor_pointer()
            .child(
                div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(title).when(!status.is_empty(), |el| {
                    el.child(div().truncate().text_size(px(11.9)).line_height(px(17.)).text_color(t.faint(0.65)).child(status))
                }),
            )
            .child(icon("MdChevronRight", 20., t.faint(0.5)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.sub = Some(to);
                cx.notify();
            }))
            .into_any_element()
    }

    /// Above such a page: the one it belongs to, to go back to, and its name.
    fn trail(&self, from: &'static str, title: &'static str, cx: &mut Context<Self>) -> Div {
        div()
            .mt_4()
            .mb_6()
            .h_8()
            .flex()
            .items_center()
            .gap_2()
            .child(div().id("back").role(gpui::Role::Button).aria_label(from).cursor_pointer().font_weight(FontWeight::SEMIBOLD).child(from).on_click(cx.listener(|this, _, _, cx| {
                this.sub = None;
                cx.notify();
            })))
            .child(icon("MdChevronRight", 16., self.theme.faint(0.5)))
            .child(div().flex_1().font_weight(FontWeight::MEDIUM).child(title))
    }

    /// One of several, on a button that opens them.
    pub fn select(
        &self, id: impl Into<SharedString>, now: &str, options: Options, boxed: bool, cx: &mut Context<Self>,
        set: impl Fn(&mut Self, String, &mut Context<Self>) + Clone + 'static,
    ) -> Div {
        let (t, id) = (self.theme, id.into());
        let open = self.menu == Some(Menu::Choice(id.clone()));
        let shown = options.iter().find(|o| o.0 == now).map_or_else(|| SharedString::from(now.to_owned()), |o| o.1.clone());
        let now = now.to_owned();
        let button = div()
            .id(id.clone())
            .role(gpui::Role::ComboBox)
            .aria_label(id.clone())
            .w_full()
            .h_8()
            .px_3()
            .flex()
            .items_center()
            .gap_2()
            .rounded_lg()
            .map(|el| if boxed { el.h_10().border_1().border_color(if t.eink { t.text } else { t.base200 }) } else { el.bg(t.base200).lined(&t) })
            .cursor_pointer()
            .hover(move |s| if boxed { s.border_color(t.base300) } else { s.bg(t.base300) })
            .child(div().flex_1().min_w_0().truncate().child(shown))
            .child(icon("FiChevronDown", 16., t.text))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = Some(Menu::Choice(id.clone()));
                cx.notify();
            }));
        let list = open.then(|| {
            let count = options.len();
            let lines = uniform_list(
                "options",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|i| {
                            let ((value, label), set) = (options[i].clone(), set.clone());
                            let line = this.pick(label, ui::check(value == now), cx, move |this, _, cx| set(this, value.to_string(), cx));
                            line.w_full().h_8().py_0()
                        })
                        .collect::<Vec<_>>()
                }),
            );
            let height = 32. * count.min(9) as f32;
            ui::drop_down(Anchor::TopRight, ui::menu(&t).w(px(260.)).child(lines.h(px(height))))
        });
        div().relative().child(button).children(list)
    }

    pub fn render_settings(&self, tab: Tab, _: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let tabs = TABS.map(|(to, name, label)| {
            let on = to == tab;
            div()
                .id(label)
                .role(gpui::Role::Tab)
                .aria_label(label)
                .aria_selected(on)
                .when(!on, |el| el.tooltip(ui::tip(label, &t)))
                .h_8()
                .px_2()
                .flex()
                .items_center()
                .gap_2()
                .rounded_lg()
                .cursor_pointer()
                .font_weight(FontWeight::SEMIBOLD)
                .when(on, |el| el.bg(t.base300).child(icon(name, 20., t.text)).child(label))
                .when(!on, |el| el.hover(move |s| s.bg(t.base300.opacity(0.6))).child(icon(name, 20., t.text)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    (this.tab, this.theme_editor, this.sub) = (to, None, None);
                    this.dialog = Some(Dialog::Settings(to));
                    cx.notify();
                }))
        });
        let more = self.menu == Some(Menu::More);
        let bar = div()
            .h(px(48.))
            .flex_none()
            .px_2()
            .flex()
            .items_center()
            .gap_1()
            .children(tabs)
            .child(div().flex_1())
            .child(
                div()
                    .relative()
                    .child(ui::button("PiDotsThreeVerticalBold", 20., "Settings Menu", &t).on_click(cx.listener(|this, _, _, cx| {
                        this.menu = Some(Menu::More);
                        cx.notify();
                    })))
                    .when(more, |el| {
                        let reset = self.pick(format!("Reset {}", TABS.iter().find(|t| t.0 == tab).map_or("Settings", |t| t.2)), "", cx, move |this, _, cx| {
                            this.set(|s| tab.reset(s));
                            if tab == Tab::Custom {
                                this.css.update(cx, |f, cx| f.set("", cx));
                            }
                        });
                        let (book, all) = (self.reader.is_some(), self.settings.is_global);
                        let scope = |label: &'static str, on: bool, to: bool, cx: &mut Context<Self>| match book {
                            true => self.pick(label, ui::check(on), cx, move |this, _, _| this.set(|s| s.is_global = to)),
                            false => ui::item(label, ui::check(on), &t).opacity(0.5).cursor_default(),
                        };
                        let menu = ui::menu(&t).child(scope("Apply to All Books", !book || all, true, cx)).child(scope("Apply to This Book", book && !all, false, cx)).child(reset);
                        let menu = menu.when(tab == Tab::Font, |el| {
                            el.child(self.pick("Clear Custom Fonts", "", cx, |this, _, _| {
                                readest_core::library::lock(&this.library).remove_fonts(|_| true);
                                this.set(|_| ());
                            }))
                            .child(self.pick("Manage Custom Fonts", "", cx, |this, _, _| this.sub = Some(Sub::Fonts(false))))
                        });
                        el.child(ui::drop_down(Anchor::TopRight, menu))
                    }),
            )
            .child(ui::round("MdClose", 24., 16., "Close", &t).bg(t.base300.opacity(0.65)).ml_2().mr_2().on_click(cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                cx.notify();
            })));
        let page = match tab {
            Tab::Font if let Some(Sub::Fonts(deleting)) = self.sub => self.fonts_page(deleting, cx),
            Tab::Font => self.font_tab(cx),
            Tab::Layout => self.layout_tab(cx),
            Tab::Theme => match &self.theme_editor {
                Some(editor) => self.render_theme_editor(editor, cx),
                None => self.theme_tab(cx),
            },
            Tab::Behavior => self.behavior_tab(cx),
            Tab::Voice => self.voice_tab(cx),
            Tab::Custom => self.custom_tab(cx),
        };
        // In a book, what a setting does shows behind.
        let shade = gpui::hsla(0., 0., 0., if t.eink { 0. } else if self.reader.is_some() { 0.2 } else { 0.5 });
        self.shade(cx)
            .bg(shade)
            .flex()
            .items_center()
            .justify_center()
            .p_4()
            .child(
                ui::dialog_box(590., &t)
                    .bg(t.base200)
                    .h(px(533.))
                    .child(bar)
                    .child(ui::scrolls(div().flex_1(), div().id(("tab", tab as usize + if self.theme_editor.is_some() || self.sub.is_some() { 10 } else { 0 })).px(px(59.)).pb_6().child(page)).pages())
                    .children(self.theme_editor.as_ref().filter(|_| tab == Tab::Theme).map(|e| self.render_theme_bar(e, cx))),
            )
            .into_any_element()
    }

    fn theme_tab(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (self.theme, &self.settings);
        let modes = [("auto", "TbSunMoon", "Auto Mode"), ("light", "PiSun", "Light Mode"), ("dark", "PiMoon", "Dark Mode")].map(|(mode, name, label)| {
            let on = s.theme_mode == mode;
            div()
                .id(mode)
                .role(gpui::Role::Button)
                .aria_label(label)
                .tooltip(ui::tip(label, &t))
                .w(px(44.))
                .h(px(36.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .when(on, |el| el.bg(t.base300).raised(&t, 1., 2., 0.06))
                .child(icon(name, 20., t.faint(if on { 1. } else { 0.65 })))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| s.theme_mode = mode.into());
                    cx.notify();
                }))
        });
        let own = s.replicas.themes();
        let given = THEMES.iter().map(|t| (t.0.to_owned(), t.1.to_owned(), None));
        let all = given.chain(own.iter().map(|o| (o.name.clone(), o.label.clone(), Some(o.clone()))));
        let colors: Vec<_> = all.map(|(name, label, custom)| {
            let c = Theme::new(theme::colors(&name, &own), t.dark);
            let on = s.theme_color == name;
            let label = SharedString::from(label);
            let edit = custom.filter(|_| on).map(|custom| {
                let el = div().id("edit-theme").role(gpui::Role::Button).aria_label("Edit Theme").absolute().top_2().right_2().child(icon("BiPencil", 16., c.text));
                el.on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.edit_theme(Some(&custom), cx);
                }))
            });
            div()
                .id(SharedString::from(name.clone()))
                .role(gpui::Role::Button)
                .aria_label(label.clone())
                .relative()
                .w(px(146.))
                .h(px(80.))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .rounded_lg()
                .bg(c.base100)
                .text_color(c.text)
                .raised(&t, 1., 3., 0.12)
                .border_2()
                .border_color(if on { t.text } else { gpui::transparent_black() })
                .cursor_pointer()
                .child(div().text_size(px(18.)).line_height(px(28.)).font_weight(FontWeight::BOLD).child("Aa"))
                .child(div().max_w_full().px_2().truncate().font_weight(FontWeight::SEMIBOLD).child(label))
                .children(edit)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| s.theme_color = name.clone());
                    cx.notify();
                }))
        }).collect();
        let new = div()
            .id("new-theme")
            .role(gpui::Role::Button)
            .aria_label("Custom")
            .w(px(146.))
            .h(px(80.))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_1()
            .rounded_lg()
            .border_1()
            .border_dashed()
            .border_color(t.text)
            .cursor_pointer()
            .hover(move |s| s.bg(t.base300.opacity(0.4)))
            .child(icon("PiPlus", 24., t.text))
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Custom"))
            .on_click(cx.listener(|this, _, _, cx| this.edit_theme(None, cx)));
        div()
            .child(div().px_4().py_3().child(row("Theme Mode", div().flex().children(modes))))
            .child(heading("Theme Color", &t).mt_2())
            .child(div().flex().flex_wrap().gap_4().children(colors).child(new))
            .child(div().mt_6().px_4().child(self.toggle_if(t.dark, "Invert Image In Dark Mode", s.invert_img_color_in_dark, cx, |s, on| s.invert_img_color_in_dark = on)))
            .child(div().mt_6().px_4().child(self.toggle("Override Book Color", s.override_color, cx, |s, on| s.override_color = on)))
            .child(heading("Highlight Colors", &t))
            .child(card([self.number("Opacity", s.highlight_opacity, 0.1, (0.1, 1.), cx, |s, v| s.highlight_opacity = v)], &t))
            .child(heading("TTS Highlighting", &t))
            .child(card([
                self.choice("Granularity", &s.tts_highlight_granularity, [("word", "Word"), ("sentence", "Sentence")].map(|(v, l)| (v.into(), l.into())).to_vec(), cx, |s, v| s.tts_highlight_granularity = v),
                self.choice(
                    "Style",
                    &s.tts_highlight_style,
                    options([("highlight", "Highlighter"), ("underline", "Underline"), ("strikethrough", "Strikethrough"), ("squiggly", "Squiggly"), ("outline", "Outline")]),
                    cx,
                    |s, v| s.tts_highlight_style = v,
                ),
            ], &t))
    }

    fn voice_tab(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (&self.theme, &self.settings);
        let styles = options([("full", "Full"), ("minimal", "Minimal")]);
        div()
            .child(heading("Media Info", t).mt_3())
            .child(card([self.choice("Player Style", &s.tts_player_style, styles, cx, |s, v| s.tts_player_style = v)], t))
    }

    fn custom_tab(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let changed = self.css.read(cx).text() != self.settings.user_stylesheet;
        let apply = div()
            .id("apply")
            .role(gpui::Role::Button)
            .aria_label("Apply")
            .absolute()
            .bottom_2()
            .right_4()
            .h_8()
            .px_3()
            .flex()
            .items_center()
            .rounded_md()
            .bg(t.base200)
            .hover({
                let over = t.base300;
                move |s| s.bg(over)
            })
            .cursor_pointer()
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .child("Apply")
            .on_click(cx.listener(|this, _, _, cx| {
                let css = this.css.read(cx).text().to_owned();
                this.set(|s| s.user_stylesheet = css);
                cx.notify();
            }));
        div().child(heading("Custom Content CSS", t).mt_3()).child(
            div().relative().h(px(200.)).p_4().rounded(px(16.)).bg(t.base100).child(self.css.clone()).when(changed, |el| el.child(apply)),
        )
    }
}

/// A row that can't be used now is seen to be so.
fn dim(can: bool, row: AnyElement) -> AnyElement {
    if can { row } else { div().w_full().opacity(0.5).child(row).into_any_element() }
}
