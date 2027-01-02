//! The settings dialog, as in Readest: its frame, and the rows its pages are made of.

mod behavior;
pub(crate) mod colors;
pub mod flow;
mod font;
mod inbox;
mod integrations;
mod language;
mod layout;
mod servers;
mod services;
mod shelves;
mod voice;
pub use servers::Servers;
pub use behavior::quick;
pub use font::{FontList, face};
pub use inbox::Mailbox;
pub use integrations::Joining;
pub use integrations::typed;
pub use language::Naming;
pub use services::{From as AisFrom, Serving};

use crate::{
    glass::Glassy, Menu, Readest,
    dialogs::Dialog,
    phone,
    ui::{self, Fades, Raised, heading, icon, noted, row},
};
use gpui::{Anchor, AnyElement, Context, Div, FontWeight, SharedString, Window, div, prelude::*, px, uniform_list};
use readest_core::library::Settings;

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Font,
    Layout,
    Theme,
    Behavior,
    Language,
    Integrations,
    Voice,
    Custom,
    Mods,
}

/// A page behind a row of one of those.
#[derive(Clone, Copy, PartialEq)]
pub enum Sub {
    /// Whether they are being deleted.
    Fonts(bool),
    Voices,
    Dictionaries(crate::lookup::Editing),
    Shortcuts,
    Toolbar,
    Kosync,
    Server(readest_core::folder::Kind),
    Readwise,
    Obsidian,
    Tracker(readest_core::trackers::Tracker),
    Home(readest_core::homes::Home),
    /// Audiobookshelf: all servers, or one of them.
    Shelves(Option<usize>),
    Catalogs,
    Inbox,
    Nearby,
    /// What is moved by all of them, or by one.
    Flow(Option<&'static str>),
    /// The AI services, the translators and prompts, the voices of the reader's own services, and one of these being set up.
    Ais(AisFrom),
    Translators,
    Lens,
    Speakers,
    Serving,
    /// Of the mods: what can be done without, and what belongs to the look that is on.
    Features,
    Look,
    Motion,
    Contents,
    Aloud,
    Bar,
    Zoom,
    Reflows,
}

/// The lines of a list to choose from.
pub type Options = Vec<(SharedString, SharedString)>;

pub fn options<const N: usize>(all: [(&'static str, &'static str); N]) -> Options {
    all.map(|(value, label)| (value.into(), label.into())).to_vec()
}

pub const TABS: [(Tab, &str, &str); 9] = [
    (Tab::Font, "RiFontSize", "Font"),
    (Tab::Layout, "RiDashboardLine", "Layout"),
    (Tab::Theme, "VscSymbolColor", "Theme"),
    (Tab::Behavior, "LiaHandPointerSolid", "Behavior"),
    (Tab::Language, "RiTranslate2", "Language"),
    (Tab::Integrations, "RiShareLine", "Integrations"),
    (Tab::Voice, "PiSpeakerHigh", "TTS"),
    (Tab::Custom, "IoAccessibilityOutline", "Custom"),
    (Tab::Mods, "LuSparkles", "Mods"),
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
                compact_margin_bottom_px compact_margin_left_px compact_margin_right_px double_border border_color gap_percent column_gap_px max_column_count max_inline_size
                max_block_size show_header show_footer show_remaining_time show_remaining_pages show_progress_info progress_style reference_page_count
                show_sticky_progress_bar solid_scrolled_footer show_current_time use24_hour_clock show_current_battery_status show_battery_percentage
                header_footer_font_size header_footer_text_color header_footer_background header_footer_bg_opacity),
            Tab::Theme => back!(theme_mode theme_color library_theme_mode library_theme_color override_color invert_img_color_in_dark transparent_image_background
                highlight_opacity background_texture_id background_opacity background_size library_background_texture_id library_background_opacity
                library_background_size custom_highlight_colors default_highlight_labels code_highlighting code_language dialogue_highlight
                dialogue_highlight_custom_color dialogue_highlight_color dialogue_highlight_custom_text_color dialogue_highlight_text_color dialogue_highlight_italic
                dialogue_highlight_weight reading_ruler_enabled reading_ruler_lines reading_ruler_opacity reading_ruler_color reading_ruler_style reading_ruler_line_color
                reading_ruler_line_thickness),
            Tab::Behavior => back!(scrolled no_continuous_scroll scrolling_overlap hide_scrollbar disable_click fullscreen_click_area swap_click_area
                disable_swipe disable_pull_down_to_bookmark disable_double_click show_pagination_buttons stable_page_numbers enable_annotation_quick_actions show_instant_draw_button copy_to_notebook keep_selection_after_lookup copy_with_citation
                is_eink),
            Tab::Language => back!(translation_enabled translation_provider translation_target_lang show_translate_source tts_read_aloud_text translation_font
                word_lens_enabled word_lens_level word_lens_hint_lang word_lens_gloss_font_size word_lens_gloss_color translation_font_style translation_font_size translation_color translation_opacity hide_embedded_translation
                convert_chinese_variant replace_quotation_marks),
            Tab::Integrations => {}
            Tab::Voice => back!(tts_player_style tts_media_metadata tts_skip_inline_annotations tts_hide_text_ahead tts_highlight_granularity tts_highlight_style tts_highlight_color),
            Tab::Custom => back!(user_stylesheet),
            // Those aren't of these settings.
            Tab::Mods => {}
        }
    }
}

impl Readest {
    pub fn open_settings(&mut self, cx: &mut Context<Self>) {
        let css = self.settings.user_stylesheet.clone();
        self.css.update(cx, |f, cx| f.set(css, cx));
        (self.menu, self.sub) = (None, None);
        self.show_fonts(cx);
        self.of_shelf = (self.reader.is_none(), self.reader.is_none());
        self.dialog = Some(Dialog::Settings(self.tab));
    }

    /// A setting that is on or off.
    pub fn toggle(&self, label: &'static str, on: bool, cx: &mut Context<Self>, set: fn(&mut Settings, bool)) -> AnyElement {
        self.toggle_if(true, label, on, cx, set)
    }

    /// One that means something only while another is on.
    fn toggle_if(&self, can: bool, label: &'static str, on: bool, cx: &mut Context<Self>, set: fn(&mut Settings, bool)) -> AnyElement {
        self.toggle_noted(can, label, "", on, cx, move |s, on| set(s, on))
    }

    /// One that says more of itself.
    pub fn toggle_noted(&self, can: bool, label: &'static str, note: &'static str, on: bool, cx: &mut Context<Self>, set: impl Fn(&mut Settings, bool) + 'static) -> AnyElement {
        let knob = ui::switch_if(can, false, label, on, &self.theme);
        let knob = if can {
            knob.on_click(cx.listener(move |this, _, _, cx| {
                this.set(|s| set(s, !on));
                cx.notify();
            }))
        } else {
            knob
        };
        ui::dim(label, can, noted(label, note, knob, &self.theme))
    }

    fn number(&self, label: &'static str, value: f32, step: f32, range: (f32, f32), cx: &mut Context<Self>, set: fn(&mut Settings, f32)) -> AnyElement {
        self.number_if(true, label, value, step, range, cx, set)
    }

    #[allow(clippy::too_many_arguments)]
    fn number_if(
        &self, can: bool, label: &'static str, value: f32, step: f32, range: (f32, f32), cx: &mut Context<Self>, set: impl Fn(&mut Settings, f32) + Clone + 'static,
    ) -> AnyElement {
        let range = if can { range } else { (value, value) };
        row(label, self.stepper(label, value, step, range, cx, move |this, value, _| this.set(|s| set(s, value))))
    }

    /// A setting that is one of several.
    pub fn choice(&self, label: &'static str, now: &str, options: Options, cx: &mut Context<Self>, set: impl Fn(&mut Settings, String) + Clone + 'static) -> AnyElement {
        self.choice_if(true, label, now, options, cx, set)
    }

    fn choice_if(
        &self, can: bool, label: &'static str, now: &str, options: Options, cx: &mut Context<Self>, set: impl Fn(&mut Settings, String) + Clone + 'static,
    ) -> AnyElement {
        row(label, div().max_w(gpui::relative(0.6)).child(self.value(can, label, now, options, cx, move |this, value, _| this.set(|s| set(s, value)))))
    }

    /// The value something has, which opens the others.
    pub fn value(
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
            .rounded_full()
            .flex()
            .items_center()
            .gap_1()
            .min_w_0()
            .when(!can, |el| el.text_color(t.faint(0.4)))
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
                self.choose(label, on, cx, move |this, _, cx| set(this, value.to_string(), cx)).py(px(6.)).pr_3()
            });
            // A long list is moved through.
            let lines = div().id("options").max_h(px(400.)).overflow_y_scroll().children(lines.collect::<Vec<_>>());
            ui::drop_down(Anchor::TopRight, ui::menu(&t).min_w(px(140.)).p(px(6.)).child(lines))
        });
        div().relative().child(button).children(lines)
    }

    /// A row that leads to a page of its own.
    pub fn leads(&self, title: &'static str, status: impl Into<SharedString>, cx: &mut Context<Self>, to: Sub) -> AnyElement {
        let (t, status) = (&self.theme, status.into());
        let accent = t.primary;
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
            .readest_hover(t, move |s| s.text_color(accent))
            .child(
                div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(title).when(!status.is_empty(), |el| {
                    el.child(div().truncate().text_size(px(ui::em(11.9))).line_height(px(ui::em(17.85))).text_color(t.faint(0.65)).child(status))
                }),
            )
            .child(icon("MdChevronRight", 20., t.faint(0.5)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.sub = Some(to);
                if to == Sub::Voices {
                    this.look_at_voices(cx);
                } else if to == Sub::Reflows {
                    this.look_at_reflows(cx);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    /// Above such a page: the one it belongs to, to go back to, and its name.
    pub fn trail(&self, from: &'static str, title: &'static str, cx: &mut Context<Self>) -> Div {
        self.trail_to(from, title, cx, |this| this.sub = None)
    }

    pub fn trail_to(&self, from: &'static str, title: impl Into<SharedString>, cx: &mut Context<Self>, back: impl Fn(&mut Self) + 'static) -> Div {
        let t = self.theme;
        let name = |text: SharedString| div().line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).child(ui::tight(text, 18.));
        // The parent's name gives way first, down to its first letter.
        let mut parent = div().min_w(px(27.));
        parent.style().flex_shrink = Some(1000.);
        div()
            .mb_4()
            .px_4()
            .flex()
            .items_center()
            .gap_2()
            .child(parent.id("back").role(gpui::Role::Button).aria_label(from).cursor_pointer().readest_hover(t, move |s| s.text_color(t.primary)).fades_in(t, 150.).child(name(from.into())).on_click(cx.listener(move |this, _, _, cx| {
                back(this);
                cx.notify();
            })))
            .child(icon("MdChevronRight", 20., t.faint(0.4)))
            .child(div().min_w_0().child(name(title.into()).text_color(t.faint(0.7))))
            .child(div().flex_1())
    }

    /// What such a page is for, under its name.
    pub fn about(&self, says: impl Into<SharedString>) -> Div {
        div().mt(px(-10.)).mb_6().px_4().line_height(px(ui::em(22.75))).text_color(self.theme.faint(0.7)).child(says.into())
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
            .rounded_lg().capsule()
            .map(|el| if boxed { el.h_10().border_1().border_color(if t.eink { t.text } else { t.base200 }) } else { el.bg(t.base200).lined(&t) })
            .cursor_pointer()
            .hover(move |s| if boxed { s.border_color(t.base300) } else { s.bg(t.base300) }).fades(t)
            .child(div().flex_1().min_w_0().truncate().child(shown))
            .child(icon("FiChevronDown", 16., t.text))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = Some(Menu::Choice(id.clone()));
                cx.notify();
            }));
        let list = open.then(|| {
            let count = options.len();
            // Lines of one height, for a finger on a phone; so what is long is cut.
            let high = if self.slim { 40. } else { 32. };
            let lines = uniform_list(
                "options",
                count,
                cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|i| {
                            let ((value, label), set) = (options[i].clone(), set.clone());
                            let line = this.choose(label, value == now, cx, move |this, _, cx| set(this, value.to_string(), cx));
                            line.w_full().h(px(high)).py_0().truncate()
                        })
                        .collect::<Vec<_>>()
                }),
            );
            let height = high * count.min(9) as f32;
            ui::drop_down(Anchor::TopRight, ui::menu(&t).w(px(if self.slim { 320. } else { 260. })).child(lines.h(px(height))))
        });
        div().relative().child(button).children(list)
    }

    /// How wide the settings are; on a tablet more of the screen.
    fn dialog_width(&self) -> f32 {
        let room = f32::from(self.room.width);
        if phone() || self.room.width < self.room.height { (room * 0.75).max(520.).min(room) } else { (room * 0.5).clamp(520., 600.) }
    }

    /// The room at either side of a page of them.
    fn side(&self) -> f32 {
        if self.slim { 24. } else { 0.1 * self.dialog_width() }
    }

    pub fn render_settings(&self, tab: Tab, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        // Each page begins at its top.
        let deep = match self.sub {
            Some(Sub::Kosync | Sub::Readwise | Sub::Home(_) | Sub::Tracker(_)) => self.joining.as_ref().map_or(0, Joining::long),
            Some(Sub::Translators) => 5,
            Some(Sub::Ais(_)) => 6,
            Some(Sub::Serving) => 7,
            Some(Sub::Lens) => 8,
            Some(Sub::Server(kind)) => 9 + kind as usize,
            _ => 0,
        };
        let id = ("tab", tab as usize + if self.theme_editor.is_some() || self.sub.is_some() { 10 + deep * 10 } else { 0 });
        // The pages of a tab are further on than the tab, and so are the tabs after it.
        let (place, seen) = ((tab as usize, id.1), window.use_keyed_state("place", cx, |_, _| ((tab as usize, id.1), gpui::ScrollHandle::new(), ui::How::Goes)));
        // The tab has its place again when one comes back from what it leads to.
        // The first page comes in with the dialog. Only navigation turns a page.
        let (was, tab_at, how) = seen.update(cx, |(s, at, how), _| {
            if *s != place {
                *how = ui::How::Turns;
            }
            if s.0 != place.0 {
                *at = Default::default();
            }
            (std::mem::replace(s, place), at.clone(), *how)
        });
        if was != place {
            // Into what a tab leads to, and back; or from tab to tab.
            let far = if place.0 == was.0 { 2. } else { 1. };
            crate::motion::WAY.set(if place > was { far } else { -far });
        }
        // On open, the selected label comes in with its icon and the dialog.
        let label_motion = if matches!(how, ui::How::Goes) { ui::How::Goes } else { ui::How::Fades };
        let track = ui::Track::default();
        let tabs = TABS.into_iter().filter(|tab| !crate::mods::hides_tab(tab.0)).map(|(to, name, label)| {
            let on = to == tab;
            let tab = div()
                .id(label)
                .role(gpui::Role::Tab)
                .aria_label(label)
                .aria_selected(on)
                .when(!on, |el| el.tooltip(ui::tip(label, &t)))
                .h_8()
                .px_2()
                .flex()
                .items_center()
                .gap_1()
                .rounded_lg().capsule()
                .cursor_pointer()
                .font_weight(FontWeight::SEMIBOLD)
                .flex_none()
                .border_1()
                .border_color(gpui::transparent_black())
                .child(icon(name, ui::big(20.), t.text))
                .when(on, |el| track.here(el, &t, t.base300).when(!self.slim, |el| el.child(ui::moves("name", label_motion, crate::motion::TAB, label))))
                .when(!on, |el| el.hover(move |s| s.bg(t.base300.opacity(0.6)))).fades(t)
                .on_click(cx.listener(move |this, _, _, cx| {
                    (this.tab, this.theme_editor, this.sub) = (to, None, None);
                    this.dialog = Some(Dialog::Settings(to));
                    cx.notify();
                }));
            track.glides(("way of", to as usize), tab)
        }).collect::<Vec<_>>();
        let tabs = track.mark("tab picked", tab as usize, &t, t.base300, 8.).into_iter().chain(tabs);
        let search = ui::button("FiSearch", 20., "Search Settings", &t).on_click(cx.listener(|this, _, window, cx| {
            this.toggle_palette(window, cx);
            cx.notify();
        }));
        let more = self.menu == Some(Menu::More);
        let menu = 
                div()
                    .relative()
                    .child(ui::button("PiDotsThreeVerticalBold", 20., "Settings Menu", &t).on_click(cx.listener(|this, _, _, cx| {
                        this.menu = Some(Menu::More);
                        cx.notify();
                    })))
                    .when(more, |el| {
                        let reset = self.pick(format!("Reset {}", TABS.iter().find(|t| t.0 == tab).map_or("Settings", |t| t.2)), "", cx, move |this, _, cx| {
                            if tab == Tab::Mods {
                                return this.reset_mods(cx);
                            }
                            this.set(|s| tab.reset(s));
                            if tab == Tab::Custom {
                                this.css.update(cx, |f, cx| f.set("", cx));
                            }
                        });
                        let (book, all) = (self.reader.is_some(), self.settings.is_global);
                        let scope = |label: &'static str, on: bool, to: bool, cx: &mut Context<Self>| match book {
                            true => self.choose(label, on, cx, move |this, _, _| this.set(|s| s.is_global = to)),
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
                    });
        // On a phone it leaves some of the book in sight.
        let part = if phone() { 0.7 } else { 1. };
        let bar = match self.slim {
            true => {
                let title = TABS.iter().find(|t| t.0 == tab).map_or("", |t| t.2);
                let whole = self.sheet.rest(part) == 0.;
                div().flex_none()
                    .child(
                        div().relative().h_8().flex().justify_center().line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).child(title)
                            .when(whole, |el| el.child(div().absolute().left_3().top(px(-4.)).child(self.sheet_back("Back", 32., cx, |this, window, cx| if this.sub.take().is_none() && this.theme_editor.take().is_none() { this.close_dialog(window, cx) }))))
                            .child(div().absolute().right_3().top(px(-4.)).flex().gap_2().child(search).child(menu)),
                    )
                    // So that nine fit on a phone.
                    .child(div().id("settings-tabs").h_10().ml_3().flex().items_center().gap(px(1.)).overflow_x_scroll().children(tabs))
            }
            false => div()
                .h(px(48.))
                .flex_none()
                .px_2()
                .flex()
                .items_center()
                .child(ui::strip("settings-tabs", tabs, &t, window, cx))
                .child(search)
                .child(menu.ml_2())
                .child(ui::round("MdClose", 24., ui::big(16.), "Close", &t).bg(t.base300.opacity(0.65)).ml_2().mr_1().on_click(cx.listener(|this, _, window, cx| {
                    this.close_dialog(window, cx);
                    cx.notify();
                }))),
        };
        let page = match tab {
            Tab::Font if let Some(Sub::Fonts(deleting)) = self.sub => self.fonts_page(deleting, cx),
            Tab::Voice if self.sub == Some(Sub::Voices) => self.voices_page(window, cx),
            Tab::Voice if self.sub == Some(Sub::Speakers) => self.speakers_page(cx),
            Tab::Language | Tab::Integrations if let Some(Sub::Ais(from)) = self.sub => self.ais_page(from, cx),
            Tab::Language if self.sub == Some(Sub::Translators) => self.translators_page(cx),
            Tab::Language if self.sub == Some(Sub::Lens) => self.lens_page(cx),
            _ if self.sub == Some(Sub::Serving) => self.serving_page(window, cx),
            Tab::Font => self.font_tab(cx),
            Tab::Layout => self.layout_tab(cx),
            Tab::Theme => match &self.theme_editor {
                Some(editor) => self.render_theme_editor(editor, cx),
                None => self.theme_tab(window, cx),
            },
            Tab::Behavior if self.sub == Some(Sub::Shortcuts) => self.shortcuts_page(cx),
            Tab::Behavior if self.sub == Some(Sub::Toolbar) => self.toolbar_page(cx),
            Tab::Behavior => self.behavior_tab(cx),
            Tab::Language if let Some(Sub::Dictionaries(editing)) = self.sub => self.dictionaries_page(editing, cx),
            Tab::Language => self.language_tab(cx),
            Tab::Integrations if self.sub == Some(Sub::Kosync) => self.kosync_page(cx),
            Tab::Integrations if let Some(Sub::Server(kind)) = self.sub => self.server_page(kind, cx),
            Tab::Integrations if self.sub == Some(Sub::Readwise) => self.readwise_page(cx),
            Tab::Integrations if self.sub == Some(Sub::Obsidian) => self.obsidian_page(cx),
            Tab::Integrations if let Some(Sub::Shelves(one)) = self.sub => self.shelves_page(one, cx),
            Tab::Integrations if let Some(Sub::Home(home)) = self.sub => self.home_page(home, cx),
            Tab::Integrations if let Some(Sub::Tracker(tracker)) = self.sub => self.tracker_page(tracker, cx),
            Tab::Integrations if self.sub == Some(Sub::Catalogs) => self.catalogs_page(cx),
            Tab::Integrations if self.sub == Some(Sub::Nearby) => self.nearby_page(cx),
            Tab::Integrations if self.sub == Some(Sub::Inbox) => self.mailbox_page(cx),
            Tab::Integrations if let Some(Sub::Flow(one)) = self.sub => self.flow_page(one, cx),
            Tab::Integrations => self.integrations_tab(cx),
            Tab::Voice => self.voice_tab(cx),
            Tab::Custom => self.custom_tab(cx),
            Tab::Mods if let Some(sub) = self.sub => self.mods_page(sub, window, cx),
            Tab::Mods => self.mods_tab(cx),
        };
        let foot = self.theme_editor.as_ref().filter(|_| tab == Tab::Theme).map(|e| self.render_theme_bar(e, cx));
        let page = ui::scrolls(div().flex_1(), div().id(id).px(px(self.side())).pt(px(if self.slim { 24. } else { 16. })).pb_6().child(page)).pages().at((id.1 < 10).then_some(tab_at));
        let page = ui::moves(("page", id.1), how, crate::motion::PAGE, page);
        if self.slim {
            return self.sheet_dialog(part, t.base200, div().flex_1().min_h_0().flex().flex_col().child(bar).child(page).children(foot), cx);
        }
        // In a book, what a setting does shows behind.
        let dark = if self.reader.is_some() { 0.2 } else { 0.5 };
        self.placed(
            part,
            self.shaded(dark, cx),
                ui::dialog_box(self.dialog_width(), &t)
                    .bg(t.base200)
                    .h(self.room.height * if self.room.width < self.room.height { 0.5 } else { 0.65 })
                    .child(bar)
                    .child(page)
                    .children(foot),
        )
    }

    fn custom_tab(&self, cx: &mut Context<Self>) -> Div {
        let t = &self.theme;
        let changed = self.css.read(cx).text() != self.settings.user_stylesheet;
        let wrong = readest_core::css::wrong(self.css.read(cx).text());
        let apply = div()
            .id("apply")
            .role(gpui::Role::Button)
            .aria_label("Apply")
            .absolute()
            .bottom_2()
            .right_5()
            .h_8()
            .px_3()
            .flex()
            .items_center()
            .rounded_md().capsule()
            .bg(t.base200)
            .text_xs()
            .font_weight(FontWeight::MEDIUM)
            .child("Apply")
            .map(|el| if wrong.is_some() {
                el.opacity(0.5)
            } else {
                let over = t.base300;
                el.hover(move |s| s.bg(over)).fades_in(t, 150.).cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                    let css = readest_core::css::formatted(this.css.read(cx).text());
                    this.css.update(cx, |f, cx| f.set(css.clone(), cx));
                    this.set(|s| s.user_stylesheet = css);
                    cx.notify();
                }))
            });
        // The corner of a browser's text area, by which it is made higher or lower.
        let (this, high, ink, most) = (cx.entity(), self.css_high.0, t.faint(0.5), f32::from(self.room.height).max(200.));
        let grip = gpui::canvas(|b, window, _| window.insert_hitbox(b, gpui::HitboxBehavior::Normal), move |b, hitbox, window, cx| {
            for far in [4., 9.] {
                let mut line = gpui::PathBuilder::stroke(px(1.));
                let end = b.bottom_right() - gpui::point(px(6.), px(6.));
                line.move_to(end - gpui::point(px(far), px(0.)));
                line.line_to(end - gpui::point(px(0.), px(far)));
                if let Ok(line) = line.build() {
                    window.paint_path(line, ink);
                }
            }
            window.set_cursor_style(gpui::CursorStyle::ResizeUpDown, &hitbox);
            ui::follow("css grip", hitbox, window, cx, move |p, done, _, cx| {
                this.update(cx, |this, cx| {
                    let off = f32::from(p.y - b.bottom());
                    let from = *this.css_high.1.get_or_insert(off);
                    this.css_high = ((high + off - from).clamp(96., most), Some(from).filter(|_| !done));
                    cx.notify();
                });
            });
        });
        let edge = if wrong.is_some() { t.error().opacity(0.6) } else if t.eink { t.text } else { t.base200 };
        div().child(heading("Custom Content CSS", t).mt_0()).child(
            div().relative().h(px(high)).p_4().rounded(px(16.)).bg(t.base100).border_1().border_color(edge).child(self.css.clone()).when(changed, |el| el.child(apply))
                .child(grip.absolute().bottom_0().right_0().size(px(24.))),
        ).children(wrong.map(|wrong| div().mt_1().pl_4().text_sm().text_color(t.error()).child(wrong)))
    }
}
