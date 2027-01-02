//! Settings: Theme.

use super::options;
use crate::{
    Readest,
    color::hex,
    field::{Field, Typed},
    texture::{self, GIVEN, Look},
    theme::{self, COLORS, THEMES, Theme},
    ui::{self, Fades, Raised, card, heading, icon, row},
};
use gpui::{Context, Div, FontWeight, PathPromptOptions, SharedString, Stateful, canvas, div, prelude::*, px};
use readest_core::library::{UserColor, lock};

/// The most colors of their own a reader can add.
const OWN: usize = 10;

/// What the parts of a choice between a few lie on.
pub fn track(t: &Theme) -> Div {
    ui::joins(div().flex().items_center().rounded_full().p(px(2.)).bg(t.base200).lined(t), t)
}

/// The so manieth of so many.
pub fn segment(label: &'static str, at: (usize, usize), on: bool, t: &Theme) -> Stateful<Div> {
    let text = t.material.filter(|_| on).map_or(t.text, |m| m.on_primary);
    let el = div()
        .id(label)
        .role(gpui::Role::RadioButton)
        .aria_label(label)
        .h_9()
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .cursor_pointer()
        .text_size(px(ui::em(11.9)))
        .font_weight(FontWeight::MEDIUM)
        .when(on, |el| if t.eink { el.bg(t.text).text_color(t.base100) } else { el.bg(t.base300).raised(t, Styled::shadow_xs) })
        .when(!on, |el| el.text_color(t.faint(0.6)).readest_hover(t, move |s| s.text_color(text))).fades_in(t, 150.);
    ui::joined(el, at, on, t)
}

/// The last of the cards: it adds one.
fn adds(label: &'static str, t: &Theme) -> Stateful<Div> {
    div()
        .id(label)
        .role(gpui::Role::Button)
        .aria_label(label)
        .p_3()
        .flex()
        .flex_col()
        .items_center()
        .justify_end()
        .gap_1()
        .rounded_lg()
        // A shadow shows through what has no color.
        .bg(t.base200)
        .raised(t, Styled::shadow_md)
        .border_1()
        .border_dashed()
        // Tailwind's own color for a line that has none.
        .border_color(if t.eink { t.text } else { theme::hsla(0xe5e7eb) })
        .cursor_pointer()
        .child(icon("PiPlus", ui::big(24.), t.text))
        .child(div().max_w_full().truncate().font_weight(FontWeight::SEMIBOLD).child(label))
}

impl Readest {
    /// A part of the page that is about the shelf or about the books.
    fn scoped(&self, label: &'static str, shelf: bool, cx: &mut Context<Self>, set: fn(&mut Self, bool)) -> Stateful<Div> {
        let t = &self.theme;
        let sides = [("Library", true), ("Reader", false)].map(|(name, to)| {
            segment(name, (!to as usize, 2), shelf == to, t).child(name).on_click(cx.listener(move |this, _, _, cx| {
                set(this, to);
                cx.notify();
            }))
        });
        // There are two of them, whose sides have the same names.
        div().id(label).flex().items_center().justify_between().child(heading(label, t).my_0()).child(track(t).children(sides))
    }

    pub fn theme_tab(&self, window: &gpui::Window, cx: &mut Context<Self>) -> Div {
        let (t, s) = (self.theme, &self.settings);
        let pdf = self.reader.as_ref().is_some_and(|r| r.fixed);
        let shelf = self.of_shelf.0;
        let (now_mode, now_color) = s.theme(!shelf);
        // In the light or the dark that the shelf, or the books, are in.
        let dark = theme::is_dark(now_mode, window);
        let mut modes = vec![("auto", "TbSunMoon", "Auto Mode"), ("light", "MdOutlineLightMode", "Light Mode"), ("dark", "MdOutlineDarkMode", "Dark Mode")];
        if crate::device::senses_light() {
            modes.push(("ambient", "MdOutlineSensors", "Ambient Mode"));
        }
        let many = modes.len();
        let modes = modes.into_iter().enumerate().map(|(i, (mode, name, label))| {
            let on = now_mode == mode;
            segment(label, (i, many), on, &t).tooltip(ui::tip(label, &t)).min_w(px(44.)).child(icon(name, ui::big(20.), if t.eink { if on { t.text } else { t.faint(0.6) } } else { ui::joined_ink(on, &t) })).on_click(cx.listener(move |this, _, _, cx| {
                this.set(|s| if shelf { s.library_theme_mode = Some(mode.into()) } else { s.theme_mode = mode.into() });
                cx.notify();
            }))
        }).collect::<Vec<_>>();
        let own = s.replicas.themes();
        let given = THEMES.iter().map(|t| (t.0.to_owned(), t.1.to_owned(), None));
        let all = given.chain(own.iter().map(|o| (o.name.clone(), o.label.clone(), Some(o.clone()))));
        let colors: Vec<_> = all.map(|(name, label, custom)| {
            let c = Theme::new(theme::colors(&name, &own), dark);
            let on = now_color == name;
            let label = SharedString::from(label);
            let edit = custom.filter(|_| on).map(|custom| {
                let el = div().id("edit-theme").role(gpui::Role::Button).aria_label("Edit Theme").absolute().top_2().right_2().child(icon("BiPencil", ui::big(16.), c.text));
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
                .min_h(px(80.))
                .p_3()
                .flex()
                .flex_col()
                .items_center()
                .justify_end()
                .rounded_lg()
                .bg(c.base100)
                .text_color(c.text)
                .raised(&t, Styled::shadow_md)
                .border_2()
                .border_color(if on { c.text } else { gpui::transparent_black() })
                .cursor_pointer()
                .child(div().text_size(px(18.)).line_height(px(28.)).font_weight(FontWeight::BOLD).child("Aa"))
                .child(div().max_w_full().truncate().font_weight(FontWeight::SEMIBOLD).child(label))
                .children(edit)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| if shelf { s.library_theme_color = Some(name.clone()) } else { s.theme_color = name.clone() });
                    cx.notify();
                }))
        }).collect();
        let new = adds("Custom", &t)
            .on_click(cx.listener(|this, _, _, cx| this.edit_theme(None, cx)));
        div()
            .child(self.scoped("Theme", self.of_shelf.0, cx, |this, shelf| this.of_shelf.0 = shelf))
            .child(div().mt_2().px_4().child(row("Theme Mode", track(&t).children(modes))))
            .child(heading("Theme Color", &t))
            .child(div().grid().grid_cols(3).gap_4().children(colors).child(new))
            .when(!crate::mods::mods().invert_in_menu, |el| el.child(div().mt_6().px_4().child(self.toggle_if(t.dark, "Invert Image In Dark Mode", s.invert_img_color_in_dark, cx, |s, on| s.invert_img_color_in_dark = on))))
            .child(div().mt_6().px_4().child(self.toggle_if(!pdf, "Transparent Image Background", s.transparent_image_background, cx, |s, on| s.transparent_image_background = on)))
            .child(div().mt_6().px_4().child(self.toggle("Override Book Color", s.override_color, cx, |s, on| s.override_color = on)))
            .child(self.background_part(window.scale_factor(), cx))
            .child(self.highlight_part(cx))
            .child(self.marks_part(cx))
    }

    fn import_textures(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Import Image".into()) });
        cx.spawn(async move |this, cx| {
            let result = chosen.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => {
                    for path in paths {
                        let added = lock(&this.library).add_texture(&path);
                        if let Err(e) = added {
                            this.say(e, true, cx);
                        }
                    }
                    this.set(|_| ());
                    cx.notify();
                }
                Ok(Err(e)) => this.say(format!("Can't show the file picker: {e}."), true, cx),
                _ => {}
            });
        })
        .detach();
    }

    fn background_part(&self, dots: f32, cx: &mut Context<Self>) -> Div {
        let (t, s, shelf) = (self.theme, &self.settings, self.of_shelf.1);
        let (now, opacity, fit) = s.texture(!shelf);
        let given = std::iter::once("none").chain(GIVEN.iter().map(|g| g.0)).map(|id| (SharedString::from(id), false));
        let own = s.custom_textures.iter().map(|c| (SharedString::from(c.id.clone()), true));
        let wide = ((self.dialog_width() - 2. * self.side() - 32.) / 3. * dots) as u32;
        let cards: Vec<_> = given.chain(own).map(|(id, own)| {
            let picture = (id != "none").then(|| self.texture((id.to_string(), Look::Card(wide, (80. * dots) as u32)), cx)).flatten();
            let (on, choose, gone) = (id == now, id.clone(), id.clone());
            div()
                .id(id.clone())
                .role(gpui::Role::Button)
                .aria_label(id)
                .relative()
                .min_h(px(80.))
                .rounded_lg()
                .bg(t.base100)
                .raised(&t, Styled::shadow_md)
                .cursor_pointer()
                .children(picture.map(|p| canvas(|_, _, _| (), move |b, _, window, _| texture::cover(&p, b, px(8.), window)).absolute().inset_0()))
                .child(div().absolute().inset_0().rounded_lg().border_2().border_color(if on { t.text } else { t.base300 }))
                .when(own, |el| {
                    let close = div().id("delete").role(gpui::Role::Button).aria_label("Delete").tooltip(ui::tip("Delete", &t));
                    el.child(close.absolute().left_2().top_2().p_1().rounded_full().bg(theme::hsla(0xef4444)).child(icon("MdClose", 16., gpui::white())).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        lock(&this.library).remove_texture(&gone);
                        this.set(|s| {
                            if s.background_texture_id == *gone {
                                s.background_texture_id = "none".into();
                            }
                            if s.library_background_texture_id.as_deref() == Some(&*gone) {
                                s.library_background_texture_id = Some("none".into());
                            }
                        });
                        cx.notify();
                    })))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| if shelf { s.library_background_texture_id = Some(choose.to_string()) } else { s.background_texture_id = choose.to_string() });
                    cx.notify();
                }))
        }).collect();
        let import = adds("Import Image", &t)
            .on_click(cx.listener(|this, _, _, cx| this.import_textures(cx)));
        let more = (now != "none").then(|| {
            let slider = self.slider("background-opacity", opacity, 0.05, cx, move |this, v| {
                this.set(|s| if shelf { s.library_background_opacity = Some(v) } else { s.background_opacity = v });
            });
            let shown = div().w_12().h_8().flex().items_center().justify_end().text_color(t.faint(0.7)).child(format!("{:.0}%", opacity * 100.));
            let number = self.editable_value("Background Opacity", opacity * 100., (0., 100.), shown, cx, move |this, percent, _| {
                this.set(|s| if shelf { s.library_background_opacity = Some(percent / 100.) } else { s.background_opacity = percent / 100. });
            });
            card([
                row("Opacity", div().flex().items_center().gap_2().child(slider).child(number)),
                self.choice("Size", fit, options([("auto", "Auto"), ("cover", "Cover"), ("contain", "Contain")]), cx, move |s, v| {
                    if shelf { s.library_background_size = Some(v) } else { s.background_size = v }
                }),
            ], &t).mt_4()
        });
        div()
            .mt_6()
            .child(self.scoped("Background Image", shelf, cx, |this, shelf| this.of_shelf.1 = shelf).mb_2())
            .child(div().grid().grid_cols(3).gap_4().children(cards).child(import))
            .children(more)
    }

    /// The ruler, programs, and what is said.
    fn marks_part(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (self.theme, &self.settings);
        let on = s.reading_ruler_enabled;
        let line = s.reading_ruler_style == "line";
        let color = if line {
            div().when(on, |el| el.child(self.color_input("ruler-line", "Ruler Color", theme::read(&s.reading_ruler_line_color).unwrap_or(0x808080), false, cx, |this, c, _| this.set(|s| s.reading_ruler_line_color = hex(c)))))
        } else {
            let dots = [("transparent", None), ("yellow", Some(0xfacc15)), ("green", Some(0x4ade80)), ("blue", Some(0x60a5fa)), ("rose", Some(0xfb7185))].map(|(name, color)| {
                let now = s.reading_ruler_color == name;
                let ring = |out: f32, wide: f32, color| div().absolute().top(px(-1. - out)).left(px(-1. - out)).size(px(32. + 2. * out)).rounded_full().border(px(wide)).border_color(color);
                div().id(name).role(gpui::Role::Button).aria_label(name).relative().size_8().rounded_full().border_1().border_color(if t.eink { t.text } else { t.base200 }).when_some(color, |el, c| el.bg(theme::hsla(c)))
                    .when(now, |el| el.child(ring(1., 1., gpui::white())).child(ring(3., 2., t.text)))
                    .map(|el| if on { el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                        this.set(|s| s.reading_ruler_color = name.into());
                        cx.notify();
                    })) } else { el.opacity(0.5) })
            });
            div().flex().gap_2().children(dots)
        };
        let ruler = card([
            self.toggle("Enable Reading Ruler", on, cx, |s, v| s.reading_ruler_enabled = v),
            self.choice_if(on, "Ruler Style", &s.reading_ruler_style, options([("band", "Band"), ("line", "Line")]), cx, |s, v| s.reading_ruler_style = v),
            if line {
                self.number_if(on, "Line Thickness", s.reading_ruler_line_thickness, 1., (1., 8.), cx, |s, v| s.reading_ruler_line_thickness = v)
            } else {
                self.number_if(on, "Lines to Highlight", s.reading_ruler_lines, 1., (1., 6.), cx, |s, v| s.reading_ruler_lines = v.round())
            },
            row("Ruler Color", color),
            self.number_if(on, "Opacity", s.reading_ruler_opacity, 0.1, (0.1, 0.9), cx, |s, v| s.reading_ruler_opacity = v),
        ], &t);
        let languages = readest_core::marked::LANGUAGES.map(|l| (l.into(), if l == "auto-detect" { "Auto".into() } else { SharedString::from(l) })).to_vec();
        let code = card([
            self.toggle("Enable Highlighting", s.code_highlighting, cx, |s, v| s.code_highlighting = v),
            self.choice_if(s.code_highlighting, "Code Language", &s.code_language, languages, cx, |s, v| s.code_language = v),
        ], &t);
        let own = s.dialogue_highlight_custom_color;
        let mut said = vec![self.toggle_noted(true, "Background", if !s.dialogue_highlight { "Off" } else if own { "Custom" } else { "Follows the theme color" }, s.dialogue_highlight, cx, |s, v| s.dialogue_highlight = v)];
        if s.dialogue_highlight {
            let sides = [("Auto", false), ("Custom", true)].map(|(label, to)| {
                segment(label, (to as usize, 2), own == to, &t).child(label).on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| s.dialogue_highlight_custom_color = to);
                    cx.notify();
                }))
            });
            said.push(row("Background Style", track(&t).children(sides)));
        }
        if s.dialogue_highlight && own {
            said.push(row("Background Color", self.color_input("dialogue-back", "Background Color", theme::read(&s.dialogue_highlight_color).unwrap_or(0xfacc15), false, cx, |this, c, _| this.set(|s| s.dialogue_highlight_color = hex(c)))));
        }
        let colored = s.dialogue_highlight_custom_text_color;
        said.push(self.toggle_noted(true, "Text Color", if colored { "Custom" } else { "Default" }, colored, cx, |s, v| {
            s.dialogue_highlight_custom_text_color = v;
            if s.dialogue_highlight_text_color.is_empty() {
                s.dialogue_highlight_text_color = "#808080".into();
            }
        }));
        if colored {
            said.push(row("Color", self.color_input("dialogue-text", "Text Color", theme::read(&s.dialogue_highlight_text_color).unwrap_or(0x808080), false, cx, |this, c, _| this.set(|s| s.dialogue_highlight_text_color = hex(c)))));
        }
        said.push(self.choice("Weight", &s.dialogue_highlight_weight, options([("normal", "Normal"), ("slightly-heavier", "Slightly heavier"), ("bold", "Bold")]), cx, |s, v| s.dialogue_highlight_weight = v));
        said.push(self.toggle_noted(true, "Italic Text", "Mark italic text like dialogue", s.dialogue_highlight_italic, cx, |s, v| s.dialogue_highlight_italic = v));
        div()
            .child(heading("Reading Ruler", &t)).child(ruler)
            .child(heading("Code Highlighting", &t)).child(code)
            .child(heading("Dialogue Highlighting", &t)).child(card(said, &t))
    }

    /// A color's name, to be written another.
    fn named(&self, id: SharedString, name: String, plain: &'static str, cx: &mut Context<Self>, set: impl Fn(&mut Self, String) + Clone + 'static) -> Div {
        let t = self.theme;
        let field = self.label.as_ref().filter(|l| l.0 == id).map(|l| {
            div().absolute().top(px(-34.)).left_1_2().ml(px(-52.)).w(px(104.)).h(px(26.)).px_1().py(px(4.)).line_height(px(16.)).rounded_md().border_1().border_color(t.base300).bg(t.base100).raised(&t, Styled::shadow_lg).text_xs().child(l.1.clone())
        });
        let (shown, color) = if name.is_empty() { (plain.to_owned(), t.faint(0.4)) } else { (name.clone(), t.faint(0.75)) };
        let button = div().id(id.clone()).role(gpui::Role::Button).aria_label(shown.clone()).max_w_full().truncate().text_xs().line_height(px(16.)).text_color(color).cursor_pointer().child(shown);
        div().relative().w_full().flex().justify_center().child(button.on_click(cx.listener(move |this, _, window, cx| {
            let field = cx.new(|cx| Field::new("Name", cx));
            field.update(cx, |f, cx| f.set(name.clone(), cx));
            let set = set.clone();
            cx.subscribe_in(&field, window, move |this, field, typed: &Typed, window, cx| {
                match typed {
                    Typed::Enter => {
                        let text: String = field.read(cx).text().trim().chars().take(20).collect();
                        set(this, text);
                    }
                    Typed::Escape => {}
                    _ => return,
                }
                this.label = None;
                this.focus.focus(window, cx);
                cx.notify();
            })
            .detach();
            gpui::Focusable::focus_handle(field.read(cx), cx).focus(window, cx);
            this.label = Some((id.clone(), field));
            cx.notify();
        }))).children(field)
    }

    fn highlight_part(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (self.theme, &self.settings);
        let cell = || div().min_w_0().flex().flex_col().items_center().gap(px(6.));
        let grid = || div().w_full().grid().grid_cols(if self.slim { 3 } else { 5 }).gap_3();
        let five = COLORS.map(|(name, given)| {
            let color = s.custom_highlight_colors.get(name).and_then(|c| theme::read(c)).unwrap_or(given);
            let plain = match name { "red" => "Red", "yellow" => "Yellow", "green" => "Green", "blue" => "Blue", _ => "Violet" };
            let label = s.default_highlight_labels.get(name).cloned().unwrap_or_default();
            cell()
                .child(self.color_input(format!("highlight-{name}"), "Edit color", color, false, cx, move |this, color, _| this.set(|s| drop(s.custom_highlight_colors.insert(name.into(), hex(color))))))
                .child(self.named(format!("label-{name}").into(), label, plain, cx, move |this, text| {
                    this.set(|s| drop(if text.is_empty() { s.default_highlight_labels.remove(name) } else { s.default_highlight_labels.insert(name.into(), text) }));
                }))
        });
        let count = s.user_highlight_colors.len();
        let add = self.color_adder("add-color", "Add custom color", 0x808080, cx, |this, color, _| {
            let color = hex(color);
            if this.settings.user_highlight_colors.len() < OWN && !this.settings.user_highlight_colors.iter().any(|c| c.hex == color) {
                this.set(|s| s.user_highlight_colors.push(UserColor { hex: color, label: None }));
            }
        });
        let own: Vec<_> = s.user_highlight_colors.iter().enumerate().map(|(i, c)| {
            let gone = c.hex.clone();
            let delete = div().id(("delete", i)).role(gpui::Role::Button).aria_label("Delete").absolute().top(px(-4.)).right(px(-4.)).p(px(2.)).rounded_full().bg(theme::hsla(0xef4444)).cursor_pointer().child(icon("MdClose", 12., gpui::white()));
            cell()
                .id(("own", i))
                .group("own")
                .relative()
                .child(self.color_input(format!("own-{i}"), "Edit color", theme::read(&c.hex).unwrap_or(0x808080), false, cx, move |this, color, _| {
                    let color = hex(color);
                    // Two of the same would be one.
                    if !this.settings.user_highlight_colors.iter().any(|c| c.hex == color) {
                        this.set(|s| s.user_highlight_colors[i].hex = color);
                    }
                }))
                .child(self.named(format!("own-label-{i}").into(), c.label.clone().unwrap_or_default(), "Add label", cx, move |this, text| {
                    this.set(|s| s.user_highlight_colors[i].label = Some(text).filter(|t| !t.is_empty()));
                }))
                .child(delete.invisible().group_hover("own", |s| s.visible()).on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| s.user_highlight_colors.retain(|c| c.hex != gone));
                    cx.notify();
                })))
        }).collect();
        div().child(heading("Highlight Colors", &t)).child(card([
            grid().py_4().children(five).into_any_element(),
            div().w_full().py_4()
                .child(div().flex().items_center().justify_between().child(format!("Custom Colors ({count}/{OWN})")).child(add))
                .when(count > 0, |el| el.child(grid().mt_4().children(own)))
                .into_any_element(),
            self.number("Opacity", s.highlight_opacity, 0.1, (0.1, 1.), cx, |s, v| s.highlight_opacity = v),
        ], &t))
    }
}
