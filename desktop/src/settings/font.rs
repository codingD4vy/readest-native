//! Settings: Font, and the page of the reader's own fonts behind it.

use super::Sub;
use crate::{
    Menu, Readest,
    field::{Field, Typed},
    glass::Kind,
    ui::{self, Fades, Raised, card, heading, icon, row},
};
use gpui::{Anchor, AnyElement, Context, Div, Entity, FontWeight, PathPromptOptions, SharedString, Stateful, Subscription, anchored, deferred, div, prelude::*, px, uniform_list};
use readest_core::{
    fonts::{self, CJK_SANS_SERIF, CJK_SERIF, MONOSPACE, SANS_SERIF, SERIF},
    library::{Settings, lock},
    sync::Do,
};

/// The open list of fonts: what is searched for in it, and whether the system's are listed.
pub struct FontList {
    search: Entity<Field>,
    system: bool,
    _typed: Subscription,
}

const LINE: f32 = 40.;

type Set = fn(&mut Settings, String);

/// What the interface knows a font by. Bitter's file starts at its thinnest; the covers' is as it is read.
pub fn face(name: &SharedString) -> SharedString {
    let [serif, sans, _] = fonts::generic();
    match &**name {
        "Bitter" => "Bitter Cover".into(),
        // These two are any such font.
        "Serif Font" => serif.into(),
        "Sans-Serif Font" => sans.into(),
        _ => name.clone(),
    }
}

/// A list over its button.
fn above(id: &'static str, list: impl IntoElement) -> Div {
    let list = ui::moves(SharedString::from(format!("{id} list")), ui::How::Grows, crate::motion::MENU, list);
    div().absolute().right_0().top_0().child(deferred(anchored().anchor(Anchor::BottomRight).snap_to_window_with_margin(px(8.)).child(div().pb_1().child(list))).with_priority(2))
}

impl Readest {
    /// The reader's own families, each once; those too whose files are still in the cloud?
    fn own_fonts(&self, all: bool) -> Vec<String> {
        let mut own: Vec<String> = Vec::new();
        for f in &self.settings.custom_fonts {
            if (all || !f.unavailable) && !own.contains(&f.family) {
                own.push(f.family.clone());
            }
        }
        own
    }

    /// Lets the interface write the names of fonts in them: those that come with the app, and the reader's own.
    pub fn show_fonts(&mut self, cx: &mut Context<Self>) {
        if self.faces {
            return;
        }
        let own = lock(&self.library).font_paths();
        let read = cx.background_spawn(async move {
            let bundled = SERIF.iter().chain(&SANS_SERIF).chain(&MONOSPACE).filter_map(|n| fonts::bundled(n));
            bundled.chain(own.iter().filter_map(|p| fonts::read(p))).map(std::borrow::Cow::Owned).collect::<Vec<_>>()
        });
        cx.spawn(async move |this, cx| {
            let read = read.await;
            // The first letters in them take longer than a frame: not while the settings are still coming in.
            cx.background_executor().timer(std::time::Duration::from_millis(600)).await;
            let _ = this.update(cx, |this, cx| {
                // One the interface can't use is written in its own font.
                let _ = cx.text_system().add_fonts(read);
                this.faces = true;
                cx.notify();
            });
        })
        .detach();
    }

    fn font_line(&self, name: SharedString, on: bool, cx: &mut Context<Self>, set: Set) -> Div {
        let (t, face) = (&self.theme, face(&name));
        let line = self.pick(name.clone(), ui::check(on), cx, move |this, _, _| {
            this.fonts = None;
            this.set(|s| set(s, name.to_string()));
        });
        // The line's own font, once the interface has it.
        let line = line.w_full().h(px(LINE)).py_0().px_2().text_color(t.text).when(self.faces, |el| el.font_family(face));
        div().w_full().h(px(LINE)).px_2().child(line)
    }

    fn font_button(&self, id: &'static str, shown: SharedString) -> Stateful<Div> {
        let t = self.theme;
        // One that isn't here is written in another of its kind.
        let there = id == "Font Category" || fonts::has(&shown) || self.own_fonts(false).iter().any(|f| *f == *shown);
        let face = if there { face(&shown) } else { (&fonts::generic()[match id { "Monospace Font" => 2, "Sans-Serif Font" => 1, _ => 0 }]).into() };
        div()
            .id(id)
            .role(gpui::Role::ComboBox)
            .aria_label(id)
            .h_8()
            .px(px(if self.slim { 11. } else { 21. }))
            .flex()
            .items_center()
            .gap_1()
            .rounded_lg()
            .bg(t.base200)
            .lined(&t)
            .cursor_pointer()
            .hover(move |s| s.bg(t.base300)).fades(t)
            .child(div().truncate().text_size(px(14.)).when(self.faces, |el| el.font_family(face)).child(shown))
            .child(icon("FiChevronUp", ui::big(16.), t.text))
    }

    /// Which of the two the book is in: on such a button, too.
    fn font_category(&self, cx: &mut Context<Self>) -> AnyElement {
        const BOTH: [(&str, &str); 2] = [("Serif", "Serif Font"), ("Sans-serif", "Sans-Serif Font")];
        let (t, id) = (self.theme, "Font Category");
        let now = BOTH.iter().find(|b| b.0.eq_ignore_ascii_case(&self.settings.default_font)).unwrap_or(&BOTH[0]);
        let button = self.font_button(id, now.1.into()).on_click(cx.listener(move |this, _, _, cx| {
            this.menu = Some(Menu::Choice(id.into()));
            cx.notify();
        }));
        let list = (self.menu == Some(Menu::Choice(id.into()))).then(|| {
            let lines = BOTH.map(|b| self.font_line(b.1.into(), b == *now, cx, |s, v| s.default_font = BOTH[usize::from(v == BOTH[1].1)].0.into()));
            above(id, ui::menu(&t).w(px(176.)).px_0().bg(t.on_glass(Kind::Menu).base200).children(lines))
        });
        row(id, div().relative().child(button).children(list))
    }

    fn font_choice(&self, label: &'static str, now: &str, offered: &[&[&str]], cx: &mut Context<Self>, set: Set) -> AnyElement {
        let t = self.theme;
        let id = SharedString::from(label);
        let open = self.menu == Some(Menu::Choice(id.clone()));
        let shown = SharedString::from(now.to_owned());
        let button = self.font_button(label, shown.clone())
            .on_click(cx.listener(move |this, _, _, cx| {
                let search = cx.new(|cx| Field::new("Search...", cx));
                let typed = cx.subscribe(&search, |_, _, _: &Typed, cx| cx.notify());
                this.fonts = Some(FontList { search, system: false, _typed: typed });
                this.menu = Some(Menu::Choice(id.clone()));
                cx.notify();
            }));
        let list = self.fonts.as_ref().filter(|_| open).map(|list| {
            // The reader's own come first, and of Readest's those there are.
            let offered: Vec<SharedString> =
                self.own_fonts(false).into_iter().map(Into::into).chain(offered.iter().flat_map(|l| l.iter()).filter(|n| fonts::has(n)).map(|n| SharedString::from((*n).to_owned()))).collect();
            let system: Vec<SharedString> = fonts::of_system().iter().map(|n| n.clone().into()).collect();
            let term = list.search.read(cx).text().trim().to_lowercase();
            let few = (offered.len() as f32 * LINE).min(320.);
            let (names, high) = if term.is_empty() {
                (offered, few)
            } else {
                let mut all: Vec<_> = offered.into_iter().chain(system.iter().cloned()).filter(|n| n.to_lowercase().contains(&term)).collect();
                let mut seen = std::collections::HashSet::new();
                all.retain(|n| seen.insert(n.clone()));
                (all, few + LINE)
            };
            let lines = |id: &'static str, names: Vec<SharedString>, now: SharedString, cx: &mut Context<Self>| {
                uniform_list(id, names.len(), cx.processor(move |this, range: std::ops::Range<usize>, _, cx| {
                    range.map(|i| this.font_line(names[i].clone(), names[i] == now, cx, set)).collect::<Vec<_>>()
                }))
            };
            let searching = !term.is_empty();
            let none = names.is_empty();
            let main = if none {
                div().h(px(high)).px_4().py_2().opacity(0.6).child("No search results found").into_any_element()
            } else {
                lines("fonts", names, shown.clone(), cx).h(px(high)).into_any_element()
            };
            let more = div()
                .id("System Fonts")
                .role(gpui::Role::MenuItem)
                .aria_label("System Fonts")
                .mx_2()
                .h(px(LINE))
                .px_2()
                .flex()
                .items_center()
                .rounded_md()
                .cursor_pointer()
                .hover(move |s| s.bg(t.base300))
                .child(icon("FiChevronLeft", 16., t.text))
                .child(div().ml_2().child("System Fonts"))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(list) = &mut this.fonts {
                        list.system = !list.system;
                    }
                    cx.notify();
                }));
            let beside = (list.system && !searching).then(|| {
                let high = (system.len() as f32 * LINE).min(320.);
                let list = ui::menu(&t).w(px(200.)).px_0().bg(t.on_glass(Kind::Menu).base200).child(lines("system-fonts", system, shown.clone(), cx).h(px(high)));
                ui::moves("beside", ui::How::Grows, crate::motion::MENU, list)
            });
            let main = ui::menu(&t)
                .w(px(176.))
                .px_0()
                .bg(t.on_glass(Kind::Menu).base200)
                .child(div().px_2().pb_2().child(ui::input(&list.search, &t).h_8().py(px(5.))))
                .child(main)
                .when(!searching, |el| el.child(more));
            let both = div().flex().items_end().gap_4().children(beside).child(main);
            above(label, both)
        });
        row(label, div().relative().max_w(gpui::relative(0.6)).child(button).children(list))
    }

    /// Whether a book's own fonts of a kind give way.
    fn ignored(&self, kind: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let on = self.settings.ignore_publisher_fonts.iter().any(|k| k == kind);
        let line = self.toggle_noted(!self.settings.override_font, "Ignore publisher font names", "", on, cx, move |s, on| {
            s.ignore_publisher_fonts.retain(|k| k != kind);
            if on {
                s.ignore_publisher_fonts.push(kind.into());
            }
        });
        // There are three of these on the page.
        div().id(kind).w_full().h(px(56.)).flex().items_center().child(line).into_any_element()
    }

    pub fn font_tab(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (&self.theme, &self.settings);
        let cjk = self.reader.as_ref().is_some_and(|r| r.languages.iter().any(|l| ["zh", "ja", "ko"].iter().any(|c| l.to_lowercase().starts_with(c))));
        // Category and faces: no line between the faces, as in Readest.
        let tall = |el: AnyElement| div().w_full().h(px(56.)).flex().items_center().child(el);
        let faces = div()
            .w_full()
            .child(tall(self.font_choice("Serif Font", &s.serif_font, &[&SERIF, &CJK_SERIF], cx, |s, v| s.serif_font = v)))
            .child(self.ignored("serif", cx))
            .child(tall(self.font_choice("Sans-Serif Font", &s.sans_serif_font, &[&SANS_SERIF, &CJK_SANS_SERIF], cx, |s, v| s.sans_serif_font = v)))
            .child(self.ignored("sans-serif", cx))
            .child(tall(self.font_choice("Monospace Font", &s.monospace_font, &[&MONOSPACE], cx, |s, v| s.monospace_font = v)))
            .child(self.ignored("monospace", cx));
        div()
            .child(div().px_4().child(self.toggle("Override Book Font", s.override_font, cx, |s, on| s.override_font = on)))
            .child(heading("Font Size", t))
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
                self.font_category(cx),
                faces.into_any_element(),
            ], t))
            .when(cjk, |el| {
                el.child(heading("CJK Font", t)).child(card([
                    self.font_choice("CJK Font", &s.default_c_j_k_font, &[&CJK_SERIF, &CJK_SANS_SERIF, &["Noto Serif CJK SC", "Noto Sans CJK SC", "Noto Serif CJK JP", "Noto Sans CJK JP", "Noto Serif CJK KR", "Noto Sans CJK KR"]], cx, |s, v| s.default_c_j_k_font = v),
                ], t))
            })
            .child(heading("Custom Fonts", t))
            .child(card([], t).child(ui::low(self.leads("Manage Fonts", "", cx, Sub::Fonts(false)), t).border_t_0()))
    }

    fn import_fonts(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Import Font".into()) });
        cx.spawn(async move |this, cx| {
            let result = chosen.await;
            let _ = this.update(cx, |this, cx| match result {
                Ok(Ok(Some(paths))) => {
                    for path in paths {
                        let added = lock(&this.library).add_font(&path);
                        if let Err(e) = added {
                            this.say(e, true, cx);
                        }
                    }
                    // Those are new to the interface, too.
                    this.faces = false;
                    this.show_fonts(cx);
                    this.set(|_| ());
                    cx.notify();
                }
                Ok(Err(e)) => this.say(format!("Can't show the file picker: {e}."), true, cx),
                _ => {}
            });
        })
        .detach();
    }

    /// A font that was asked for is here.
    pub fn font_came(&mut self, id: &str) {
        let all = &self.settings.custom_fonts;
        let is_it = |family: &String| all.iter().any(|f| f.content_id == id && f.family == *family) && !all.iter().any(|f| f.family == *family && f.unavailable);
        if let Some((family, serif)) = self.font_wanted.take_if(|w| is_it(&w.0)) {
            self.set(|s| if serif { s.serif_font = family } else { s.sans_serif_font = family });
        }
    }

    pub fn fonts_page(&self, deleting: bool, cx: &mut Context<Self>) -> Div {
        let (t, s) = (self.theme, &self.settings);
        let serif = s.default_font == "Serif";
        let now = if serif { &s.serif_font } else { &s.sans_serif_font };
        let own = self.own_fonts(true);
        let delete = (!own.is_empty()).then(|| {
            ui::mute_button("MdDelete", 16., if deleting { "Cancel Delete".into() } else { "Delete Font".into() }, &t)
                .w_auto()
                .px_3()
                .gap_2()
                .child(if deleting { "Cancel" } else { "Delete" })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sub = Some(Sub::Fonts(!deleting));
                    cx.notify();
                }))
        });
        let plain = |id: SharedString| {
            div().id(id).relative().h_12().rounded(px(16.)).border_1().border_color(if t.eink { t.text } else { t.base200 }).bg(t.base100).flex().items_center().justify_center().gap_2()
        };
        let import = plain("Import Font".into())
            .role(gpui::Role::Button)
            .aria_label("Import Font")
            .cursor_pointer()
            .hover(move |s| s.bg(t.base300.opacity(0.4)).border_color(t.base300)).fades_in(t, 150.)
            .font_weight(FontWeight::MEDIUM)
            .child(div().size_5().rounded_full().bg(t.base200).flex().items_center().justify_center().child(icon("MdAdd", 14., t.faint(0.6))))
            .child("Import Font")
            .on_click(cx.listener(|this, _, _, cx| this.import_fonts(cx)));
        let cards = own.into_iter().map(|family| {
            let name = SharedString::from(family.clone());
            let away: Vec<String> = s.custom_fonts.iter().filter(|f| f.family == family && f.unavailable).map(|f| format!("font/{}", f.content_id)).collect();
            let sign = if away.is_empty() {
                None
            } else if away.iter().any(|f| self.sync.is_coming(f)) {
                Some(ui::spinner(16., t.text, &t).into_any_element())
            } else {
                Some(icon("MdOutlineCloudDownload", 16., t.faint(0.6)).into_any_element())
            };
            plain(name.clone())
                .role(gpui::Role::Button)
                .aria_label(name.clone())
                .when(*now == family, |el| el.bg(t.primary.opacity(0.5)).border_color(t.primary.opacity(0.5)))
                .children(sign)
                .child(div().px_2().truncate().when(self.faces, |el| el.font_family(name.clone())).child(name))
                .map(|el| if deleting {
                    el.child(div().absolute().top(px(-10.)).right(px(-10.)).child(ui::round("IoMdCloseCircleOutline", 24., 24., "Delete Font", &t).on_click(cx.listener(move |this, _, _, cx| {
                        lock(&this.library).remove_fonts(|f| f.family == family);
                        this.set(|_| ());
                        this.sub = Some(Sub::Fonts(!this.settings.custom_fonts.is_empty()));
                        cx.notify();
                    }))))
                } else {
                    el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                        let family = family.clone();
                        // One in the cloud comes first, and is chosen once it is here.
                        this.font_wanted = (!away.is_empty()).then(|| (family.clone(), serif));
                        away.iter().for_each(|f| this.sync.ask(Do::Download(f.clone())));
                        if away.is_empty() {
                            this.set(|s| if serif { s.serif_font = family } else { s.sans_serif_font = family });
                        }
                        cx.notify();
                    }))
                })
        });
        let cards: Vec<_> = cards.collect();
        // Not as the others have it: this page came first.
        let back = div().id("back").role(gpui::Role::Button).aria_label("Font").font_weight(FontWeight::SEMIBOLD).cursor_pointer().child("Font").on_click(cx.listener(|this, _, _, cx| {
            this.sub = None;
            cx.notify();
        }));
        let crumbs = div().h_8().mb_6().flex().items_center().justify_between()
            .child(div().flex().items_center().child(back).child(div().w(px(26.)).flex().justify_center().child(icon("MdChevronRight", 18., t.faint(0.4)))).child(div().font_weight(FontWeight::MEDIUM).child("Custom Fonts")));
        div()
            .child(crumbs.children(delete))
            .child(div().grid().grid_cols(2).gap_4().child(import).children(cards))
            .child(self.tips(&["Supported font formats: .ttf, .otf, .woff, .woff2", "Custom fonts can be selected from the font lists in the Font panel"]).mt_6())
    }

    pub fn tips(&self, lines: &[&'static str]) -> Div {
        let t = self.theme;
        let dot = move || div().h(px(16.7)).w_4().flex_none().flex().items_center().justify_center().child(div().size(px(6.)).rounded_full().bg(t.faint(0.7)));
        div()
            .p_3()
            .rounded_lg()
            .bg(t.base200.opacity(0.4))
            .text_color(t.faint(0.7))
            .text_size(px(ui::em(11.9)))
            .line_height(px(ui::em(17.85)))
            .child(div().mb(px(6.)).flex().items_center().gap(px(6.)).font_weight(FontWeight::MEDIUM).child(icon("MdInfoOutline", 16., t.faint(0.7))).child("Tips"))
            .children(lines.iter().enumerate().map(|(i, line)| div().when(i > 0, |el| el.mt(px(2.))).flex().items_start().gap_2().child(dot()).child(div().flex_1().min_w_0().child(*line))))
    }
}
