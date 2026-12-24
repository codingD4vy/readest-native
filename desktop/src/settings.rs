//! The settings dialog: Font, Layout, Theme, Behavior and Custom, as in Readest.

use crate::{
    Menu, Readest,
    dialogs::Dialog,
    theme::{self, THEMES, Theme},
    ui::{self, Raised, card, heading, icon, row, switch},
};
use gpui::{Anchor, AnyElement, Context, Div, FontWeight, SharedString, Window, div, prelude::*, px, uniform_list};
use readest_core::{library::Settings, reader};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Font,
    Layout,
    Theme,
    Behavior,
    Voice,
    Custom,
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
            Tab::Font => back!(default_font serif_font sans_serif_font monospace_font default_font_size minimum_font_size font_weight override_font),
            Tab::Layout => back!(use_book_layout override_layout paragraph_margin line_height word_spacing letter_spacing text_indent
                full_justification hyphenation margin_top_px margin_bottom_px margin_left_px margin_right_px gap_percent max_column_count
                max_inline_size show_header show_footer progress_style),
            Tab::Theme => back!(theme_mode theme_color override_color invert_img_color_in_dark highlight_opacity tts_highlight_granularity tts_highlight_style),
            Tab::Behavior => back!(scrolled disable_click fullscreen_click_area swap_click_area is_eink is_color_eink hide_bookshelf_page_buttons),
            Tab::Voice => back!(tts_player_style),
            Tab::Custom => back!(user_stylesheet),
        }
    }
}

impl Readest {
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        let css = self.settings.user_stylesheet.clone();
        self.css.update(cx, |f, cx| f.set(css, cx));
        self.menu = None;
        self.dialog = Some(Dialog::Settings(self.tab));
    }

    /// A setting that is on or off.
    fn toggle(&self, label: &'static str, on: bool, cx: &mut Context<Self>, set: fn(&mut Settings, bool)) -> AnyElement {
        row(label, switch(label, on, &self.theme).on_click(cx.listener(move |this, _, _, cx| {
            this.set(|s| set(s, !on));
            cx.notify();
        })))
    }

    /// One that means something only while another is on.
    fn toggle_if(&self, on: bool, label: &'static str, is: bool, cx: &mut Context<Self>, set: fn(&mut Settings, bool)) -> AnyElement {
        if on { self.toggle(label, is, cx, set) } else { div().w_full().opacity(0.4).child(row(label, switch(label, is, &self.theme).cursor_default())).into_any_element() }
    }

    fn number(&self, label: &'static str, value: f32, step: f32, range: (f32, f32), cx: &mut Context<Self>, set: fn(&mut Settings, f32)) -> AnyElement {
        row(label, self.stepper(label, value, step, range, cx, move |this, value, _| this.set(|s| set(s, value))))
    }

    /// A setting that is one of several.
    fn choice(
        &self, label: &'static str, now: &str, options: Vec<(SharedString, SharedString)>, cx: &mut Context<Self>, set: fn(&mut Settings, String),
    ) -> AnyElement {
        row(label, self.select(label, now, options, false, cx, move |this, value, _| this.set(|s| set(s, value))))
    }

    /// One of several, on a button that opens them.
    pub fn select(
        &self, id: impl Into<SharedString>, now: &str, options: Vec<(SharedString, SharedString)>, boxed: bool, cx: &mut Context<Self>,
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
                    (this.tab, this.theme_editor) = (to, None);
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
                        el.child(ui::drop_down(Anchor::TopRight, ui::menu(&t).child(reset)))
                    }),
            )
            .child(ui::round("MdClose", 24., 16., "Close", &t).bg(t.base300.opacity(0.65)).ml_2().mr_2().on_click(cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                cx.notify();
            })));
        let page = match tab {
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
                    .child(ui::scrolls(div().flex_1(), div().id(("tab", tab as usize + if self.theme_editor.is_some() { 10 } else { 0 })).px(px(59.)).pb_6().child(page)).pages())
                    .children(self.theme_editor.as_ref().filter(|_| tab == Tab::Theme).map(|e| self.render_theme_bar(e, cx))),
            )
            .into_any_element()
    }

    fn font_tab(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (&self.theme, &self.settings);
        let fonts: Vec<(SharedString, SharedString)> = reader::font_names().into_iter().map(|f| (f.clone().into(), f.into())).collect();
        let kinds = [("Serif", "Serif Font"), ("Sans-serif", "Sans-Serif Font")].map(|(v, l)| (v.into(), l.into())).to_vec();
        div()
            .child(div().px_4().py_3().child(self.toggle("Override Book Font", s.override_font, cx, |s, on| s.override_font = on)))
            .child(heading("Font Size", t).mt_2())
            .child(card([
                self.number("Default Font Size", s.default_font_size, 1., (s.minimum_font_size, 120.), cx, |s, v| s.default_font_size = v),
                self.number("Minimum Font Size", s.minimum_font_size, 1., (1., 120.), cx, |s, v| {
                    (s.minimum_font_size, s.default_font_size) = (v, s.default_font_size.max(v));
                }),
            ], t))
            .child(heading("Font Weight", t))
            .child(card([self.number("Font Weight", s.font_weight, 100., (100., 900.), cx, |s, v| s.font_weight = v)], t))
            .child(heading("Preferred Font", t))
            .child(card([
                self.choice("Font Category", &s.default_font, kinds, cx, |s, v| s.default_font = v),
                self.choice("Serif Font", &s.serif_font, fonts.clone(), cx, |s, v| s.serif_font = v),
                self.choice("Sans-Serif Font", &s.sans_serif_font, fonts.clone(), cx, |s, v| s.sans_serif_font = v),
                self.choice("Monospace Font", &s.monospace_font, fonts, cx, |s, v| s.monospace_font = v),
            ], t))
    }

    fn layout_tab(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (&self.theme, &self.settings);
        let mut paragraph = vec![self.toggle("Use Book Layout", s.use_book_layout, cx, |s, on| s.use_book_layout = on)];
        if !s.use_book_layout {
            paragraph.extend([
                self.number("Paragraph Margin", s.paragraph_margin, 0.1, (0., 4.), cx, |s, v| s.paragraph_margin = v),
                self.number("Line Spacing", s.line_height, 0.1, (1., 3.), cx, |s, v| s.line_height = v),
                self.number("Word Spacing", s.word_spacing, 0.5, (-4., 8.), cx, |s, v| s.word_spacing = v),
                self.number("Letter Spacing", s.letter_spacing, 0.5, (-2., 4.), cx, |s, v| s.letter_spacing = v),
                self.number("Text Indent", s.text_indent, 1., (-2., 4.), cx, |s, v| s.text_indent = v),
                self.toggle("Full Justification", s.full_justification, cx, |s, on| s.full_justification = on),
                self.toggle("Hyphenation", s.hyphenation, cx, |s, on| s.hyphenation = on),
            ]);
        }
        let styles = [("fraction", "Page Number"), ("percentage", "Percentage")].map(|(v, l)| (v.into(), l.into())).to_vec();
        div()
            .child(div().px_4().py_3().child(self.toggle("Override Book Layout", s.override_layout, cx, |s, on| s.override_layout = on)))
            .child(heading("Paragraph", t).mt_2())
            .child(card(paragraph, t))
            .child(heading("Page", t))
            .child(card([
                self.number("Top Margin (px)", s.margin_top_px, 4., (16., 144.), cx, |s, v| s.margin_top_px = v),
                self.number("Bottom Margin (px)", s.margin_bottom_px, 4., (16., 144.), cx, |s, v| s.margin_bottom_px = v),
                self.number("Left Margin (px)", s.margin_left_px, 4., (0., 144.), cx, |s, v| s.margin_left_px = v),
                self.number("Right Margin (px)", s.margin_right_px, 4., (0., 144.), cx, |s, v| s.margin_right_px = v),
                self.number("Additional Margin (%)", s.gap_percent, 1., (0., 30.), cx, |s, v| s.gap_percent = v),
                self.number("Maximum Number of Columns", s.max_column_count as f32, 1., (1., 4.), cx, |s, v| s.max_column_count = v as usize),
                self.number("Maximum Column Width", s.max_inline_size, 50., (200., 9999.), cx, |s, v| s.max_inline_size = v),
            ], t))
            .child(heading("Header & Footer", t))
            .child(card([
                self.toggle("Show Header", s.show_header, cx, |s, on| s.show_header = on),
                self.toggle("Show Footer", s.show_footer, cx, |s, on| s.show_footer = on),
                self.choice("Reading Progress Style", &s.progress_style, styles, cx, |s, v| s.progress_style = v),
            ], t))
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
                    [("highlight", "Highlighter"), ("underline", "Underline"), ("strikethrough", "Strikethrough"), ("squiggly", "Squiggly"), ("outline", "Outline")].map(|(v, l)| (v.into(), l.into())).to_vec(),
                    cx,
                    |s, v| s.tts_highlight_style = v,
                ),
            ], &t))
    }

    fn voice_tab(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (&self.theme, &self.settings);
        let styles = [("full", "Full"), ("minimal", "Minimal")].map(|(v, l)| (v.into(), l.into())).to_vec();
        div()
            .child(heading("Media Info", t).mt_3())
            .child(card([self.choice("Player Style", &s.tts_player_style, styles, cx, |s, v| s.tts_player_style = v)], t))
    }

    fn behavior_tab(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (&self.theme, &self.settings);
        div()
            .child(heading("Scroll", t).mt_3())
            .child(card([self.toggle("Scrolled Mode", s.scrolled, cx, |s, on| s.scrolled = on)], t))
            .child(heading("Pagination", t))
            .child(card([
                self.toggle("Click to Paginate", !s.disable_click, cx, |s, on| s.disable_click = !on),
                self.toggle("Click Both Sides", s.fullscreen_click_area, cx, |s, on| s.fullscreen_click_area = on),
                self.toggle("Swap Click Sides", s.swap_click_area, cx, |s, on| s.swap_click_area = on),
            ], t))
            .child(heading("Device", t))
            .child(card([
                self.toggle("E-Ink Mode", s.is_eink, cx, |s, on| s.is_eink = on),
                self.toggle_if(s.is_eink, "Color E-Ink Mode", s.is_color_eink, cx, |s, on| s.is_color_eink = on),
                self.toggle_if(s.is_eink, "Hide Bookshelf Buttons", s.hide_bookshelf_page_buttons, cx, |s, on| s.hide_bookshelf_page_buttons = on),
            ], t))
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
