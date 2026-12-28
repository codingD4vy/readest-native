//! Settings: Language, and the dictionaries behind it.

use super::{Sub, options};
use crate::{
    glass::Glassy, Readest,
    dialogs::Dialog,
    field::Field,
    lookup::Editing,
    theme,
    ui::{self, Fades, Raised, card, heading, icon},
};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, Role, Stateful, Window, div, prelude::*, px};
use readest_core::{
    dictionary::{self, Imported, WebSearch},
    translate,
    library::{lock, now},
};

/// What a dictionary is dragged as.
struct Moved(String, String);

impl Render for Moved {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().px_3().py_2().rounded_md().bg(gpui::black().opacity(0.7)).text_color(gpui::white()).text_sm().child(self.1.clone())
    }
}

/// A page to look words up on, or a dictionary's name, being written.
pub struct Naming {
    /// None for a new one.
    id: Option<String>,
    name: Entity<Field>,
    /// None for a dictionary: it has only a name.
    url: Option<Entity<Field>>,
}

/// One of the list.
struct Line {
    id: String,
    name: String,
    badge: &'static str,
    /// The reader's own: it can be renamed and deleted.
    own: bool,
    dead: bool,
}

impl Readest {
    pub fn language_tab(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let mut langs = options(readest_core::languages::NAMES);
        langs.sort_by_key(|l| l.1.to_lowercase());
        langs.insert(0, ("".into(), "System Language".into()));
        div()
            .child(heading("Language", &t).mt_0())
            .child(card([self.choice("Language", &self.settings.ui_language, langs, cx, |s, v| s.ui_language = v)], &t))
            .child(heading("Dictionaries", &t))
            .child(card([self.leads("Manage Dictionaries", "", cx, Sub::Dictionaries(Editing::No))], &t))
            .child(heading("Word Lens", &t))
            .child(card([self.leads("Word Lens", "Show a short native-language hint above difficult words.", cx, Sub::Lens)], &t))
            .children(self.translation_cards(cx))
            .children(self.chinese_cards(cx).into_iter().flatten())
    }

    /// For who reads Chinese, Japanese or Korean, or has a book in one of them open.
    fn chinese_cards(&self, cx: &mut Context<Self>) -> Option<[Div; 4]> {
        let (t, s) = (self.theme, &self.settings);
        let cjk = |lang: &str| ["zh", "ja", "ko"].iter().any(|l| lang.to_lowercase().starts_with(l));
        (cjk(&crate::words::own_lang()) || self.reader.as_ref().and_then(|r| r.languages.first()).is_some_and(|l| cjk(l))).then(|| {
            let marks = self.toggle_noted(true, "Replace Quotation Marks", "Enabled only in vertical layout.", s.replace_quotation_marks, cx, |s, on| s.replace_quotation_marks = on);
            let way = self.choice("Convert Mode", &s.convert_chinese_variant, options(readest_core::chinese::WAYS), cx, |s, v| s.convert_chinese_variant = v);
            [heading("Punctuation", &t), card([marks], &t), heading("Convert Simplified and Traditional Chinese", &t), card([way], &t)]
        })
    }

    /// The book beside its translation, and how that looks.
    fn translation_cards(&self, cx: &mut Context<Self>) -> [Div; 4] {
        let (t, s) = (self.theme, &self.settings);
        let (on, can) = (s.translation_enabled, self.translates_to().is_some());
        let note = if self.reader.is_some() && !can { "Not available for this book." } else { "" };
        let mut langs: Vec<(gpui::SharedString, gpui::SharedString)> = translate::LANGS.iter().map(|l| (l.0.into(), l.1.into())).collect();
        langs.sort_by_key(|l| l.1.to_lowercase());
        langs.dedup();
        langs.splice(0..0, [("".into(), "System Language".into()), ("book".into(), "Book Language".into())]);
        let own = self.own_translator(&s.translation_provider);
        let service = own.as_ref().map_or("deepl", |_| &s.translation_provider);
        let mut translation = vec![
            self.toggle_noted(can || on, "Enable Translation", note, on, cx, |s, on| s.translation_enabled = on),
            self.toggle("Show Source Text", s.show_translate_source, cx, |s, on| s.show_translate_source = on),
            self.choice("TTS Text", &s.tts_read_aloud_text, options([("both", "Source and Translated"), ("translated", "Translated Only"), ("source", "Source Only")]), cx, |s, v| s.tts_read_aloud_text = v),
            self.choice("Translation Service", service, self.translators(), cx, |s, v| s.translation_provider = v),
            self.choice("Translate To", &s.translation_target_lang, langs, cx, |s, v| s.translation_target_lang = v),
            self.translators_row(cx),
        ];
        if own.is_some_and(|s| s.kind == readest_core::services::OPENAI) {
            let prompts = options([("default", "Default")]).into_iter().chain(s.translation_prompts.iter().map(|p| (p.id.clone().into(), p.name.clone().into()))).collect();
            let now = s.translation_prompts.iter().find(|p| p.id == s.translation_prompt_id).map_or("default", |p| &p.id);
            translation.insert(4, self.choice("Prompt", now, prompts, cx, |s, v| s.translation_prompt_id = v));
        }
        let color = theme::read(&s.translation_color);
        let plain = color.is_some().then(|| {
            div().id("no translation color").role(Role::Button).aria_label("Default").h_6().px_2().flex().items_center().rounded_md().capsule().text_xs().font_weight(FontWeight::SEMIBOLD).cursor_pointer().lined(&t)
                .hover(move |s| s.bg(t.base200)).fades(t).child("Default")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.set(|s| s.translation_color.clear());
                    cx.notify();
                }))
        });
        let swatch = self.color_adder("translation color", "Text Color", color.unwrap_or(0x808080), cx, |this, color, _| this.set(|s| s.translation_color = crate::color::hex(color)));
        let opacity = div().flex().items_center().gap_2()
            .child(div().w(px(128.)).h_6().child(self.slider("translation opacity", (s.translation_opacity - 0.1) / 0.9, 1. / 9., cx, |this, to| this.set(|s| s.translation_opacity = ((to * 0.9 + 0.1) * 10.).round() / 10.))))
            .child(div().w_10().flex().justify_end().text_sm().text_color(t.faint(0.7)).child(format!("{:.0}%", s.translation_opacity * 100.)));
        let looks = [
            self.choice("Font", &s.translation_font, options([("", "Default"), ("serif", "Serif Font"), ("sans-serif", "Sans-Serif Font"), ("monospace", "Monospace Font")]), cx, |s, v| s.translation_font = v),
            self.choice("Font Style", &s.translation_font_style, options([("normal", "Normal"), ("italic", "Italic"), ("bold", "Bold"), ("bold-italic", "Bold Italic")]), cx, |s, v| s.translation_font_style = v),
            self.choice("Font Size", &s.translation_font_size.to_string(), options([("0.85", "Small"), ("1", "Default"), ("1.15", "Large"), ("1.3", "Extra Large")]), cx, |s, v| s.translation_font_size = v.parse().unwrap_or(1.)),
            ui::noted("Text Color", if s.translation_color.is_empty() { "Default".to_owned() } else { s.translation_color.clone() }, div().flex().items_center().gap_2().children(plain).child(swatch), &t),
            ui::row("Opacity", opacity),
            self.toggle_noted(true, "Hide Embedded Translation", "Translations in bilingual EPUBs", s.hide_embedded_translation, cx, |s, on| s.hide_embedded_translation = on),
        ];
        [heading("Translation", &t), card(translation, &t), heading("Translated Text", &t), card(looks, &t)]
    }

    fn dictionary_lines(&self) -> Vec<Line> {
        let s = &self.settings;
        let line = |id: &String| {
            let own = !id.starts_with("builtin:") && !id.starts_with("web:builtin:");
            let (name, badge, dead) = match id.as_str() {
                dictionary::WIKTIONARY => ("Wiktionary".to_owned(), "Built-in", false),
                dictionary::WIKIPEDIA => ("Wikipedia".to_owned(), "Built-in", false),
                dictionary::CONTEXT => ("Context Dictionary".to_owned(), "", self.ais().is_empty()),
                dictionary::SYSTEM if !cfg!(any(target_os = "android", target_os = "macos")) => return None,
                dictionary::SYSTEM => ("System Dictionary".to_owned(), "", false),
                dictionary::XRAY => ("X-Ray".to_owned(), "", self.ais().is_empty()),
                web if web.starts_with("web:") => (s.dictionary_settings.web(web)?.0, "Web", false),
                id => {
                    let it = s.custom_dictionaries.iter().find(|d| d.id == id && d.deleted_at.is_none())?;
                    (it.name.clone(), match it.kind.as_str() { "stardict" => "StarDict", "mdict" => "MDict", "slob" => "Slob", "bgl" => "BGL", "yomitan" => "Yomitan", _ => "DICT" }, it.unsupported || it.unavailable)
                }
            };
            Some(Line { id: id.clone(), name, badge, own, dead })
        };
        s.dictionary_settings.provider_order.iter().filter_map(line).collect()
    }

    pub fn dictionaries_page(&self, editing: Editing, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let lines = self.dictionary_lines();
        let own = lines.iter().any(|l| l.own);
        let mode = |to: Editing, name: &'static str, label: &'static str, cx: &mut Context<Self>| {
            let on = editing == to;
            div().id(label).role(Role::Button).aria_label(label).h_8().px_3().flex().items_center().gap_2().rounded_lg().capsule().text_sm().font_weight(FontWeight::SEMIBOLD).cursor_pointer().hover(move |s| s.bg(t.base300)).fades(t)
                .when(!on, |el| el.child(icon(name, 16., t.text))).child(if on { "Cancel" } else { label })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sub = Some(Sub::Dictionaries(if on { Editing::No } else { to }));
                    cx.notify();
                }))
        };
        let modes = own.then(|| div().flex().gap_1().mr(px(-16.)).child(mode(Editing::Names, "MdEdit", "Edit", cx)).child(mode(Editing::Deleting, "MdDelete", "Delete", cx)));
        let rows: Vec<AnyElement> = lines.into_iter().map(|l| self.dictionary_row(l, editing, cx)).collect();
        let add = |label: &'static str| -> Stateful<Div> {
            div().id(label).role(Role::Button).aria_label(label).flex_1().h(px(44.)).flex().items_center().justify_center().gap(px(10.)).rounded_lg().capsule().border_1().border_color(if t.eink { t.text } else { t.base200 }).bg(t.base100).text_sm().font_weight(FontWeight::MEDIUM).cursor_pointer()
                .hover(move |s| s.border_color(t.base300).bg(t.base300.opacity(0.4))).fades_in(t, 150.)
                .child(div().size_5().rounded_full().flex().items_center().justify_center().bg(t.base200).child(icon("MdAdd", 14., t.faint(0.6)))).child(label)
        };
        let size = self.settings.dictionary_settings.font_scale;
        let sizes = options([("0.85", "85%"), ("1", "100%"), ("1.15", "115%"), ("1.3", "130%"), ("1.5", "150%"), ("1.75", "175%")]);
        let note = |text: &'static str| div().mt_1().px_4().text_size(px(ui::em(11.2))).line_height(px(ui::em(18.2))).text_color(t.faint(0.65)).child(text);
        div()
            .child(self.trail("Language", "Dictionaries", cx).children(modes))
            .child(ui::full_card(rows, &t))
            .child(heading("Appearance", &t).mt_4())
            .child(card([self.choice("Font Size", &size.to_string(), sizes, cx, |s, v| s.dictionary_settings.font_scale = v.parse().unwrap_or(1.))], &t))
            .child(note("Sets the text size of dictionary results, independent of the reading view."))
            .child(heading("Pronunciation", &t).mt_4())
            .child(card([self.toggle("Auto-play Pronunciation", self.settings.dictionary_settings.auto_play_pronunciation, cx, |s, on| s.dictionary_settings.auto_play_pronunciation = on)], &t))
            .child(note("Plays the recording a dictionary bundles with the entry, when it has one."))
            .child(heading("Vocabulary", &t).mt_4())
            .child(card([self.toggle("Save Looked-up Words", self.settings.dictionary_settings.save_lookups_to_vocabulary, cx, |s, on| s.dictionary_settings.save_lookups_to_vocabulary = on)], &t))
            .child(note("Keeps each looked-up word with its sentence for review and export."))
            .child(
                div().mt_4().flex().gap(px(10.))
                    .child(add("Import Dictionary").on_click(cx.listener(|this, _, _, cx| this.choose_dictionaries(cx))))
                    .child(add("Add Web Search").on_click(cx.listener(|this, _, window, cx| this.name_dictionary(None, window, cx)))),
            )
            .children(Some(crate::device::lookup_apps()).filter(|a| !a.is_empty()).map(|apps| {
                let now = apps.iter().find(|a| a.2).map(|a| a.0.clone()).unwrap_or_default();
                let all = options([("", "Default")]).into_iter().chain(apps.into_iter().map(|a| (a.0.into(), a.1.into()))).collect();
                div().child(heading("System Dictionary", &t).mt_4()).child(card([self.choice("Lookup App", &now, all, cx, |_, v| crate::device::choose_lookup_app(&v))], &t))
            }))
            .child(heading("AI", &t).mt_4())
            .child(card([self.ais_row(super::AisFrom::Dictionaries, cx)], &t))
            .children(self.dictionary_ai().map(|ai| self.context_card(&ai, cx)))
            .children(self.xray_ai().map(|ai| self.xray_card(&ai, cx)))
            .child(self.tips(&[
                "StarDict bundles need .ifo, .idx, and .dict.dz files (.syn optional).",
                "MDict bundles use .mdx files; companion .mdd and .css files are optional.",
                "DICT bundles need a .index file and a .dict.dz file.",
                "Slob bundles need a .slob file.",
                "Babylon dictionaries are single .bgl files.",
                "Yomitan dictionaries are single .zip files.",
                "Select all the bundle files together when importing.",
            ]).mt_4())
    }

    /// How an AI is to explain words, and which.
    fn context_card(&self, ai: &str, cx: &mut Context<Self>) -> Div {
        let (t, d) = (self.theme, &self.settings.dictionary_settings);
        let own = d.context_prompt_id.as_deref() == Some("custom");
        let words = |text: &'static str| div().px_4().text_size(px(ui::em(11.2))).line_height(px(ui::em(15.4))).text_color(t.faint(0.65)).child(text);
        let field = own.then(|| {
            div().mt_3().flex().flex_col().gap_2().child(self.labeled("Dictionary Instructions", &self.prompt, true, cx))
                .child(words("The selected text, surrounding passage, book title, and author are included automatically. Leave blank to use the default prompt."))
                .child(words("Variables: {{sourceLang}}, {{targetLang}}, {{bookTitle}}, {{bookAuthor}}"))
        });
        let most = d.context_max_output_tokens.unwrap_or(0).to_string();
        let all = self.ais();
        let which = all.iter().any(|a| a.0 != readest_core::services::CLOUD).then(|| self.choice("AI Service", ai, all, cx, |s, v| s.dictionary_settings.context_translator_id = Some(v)));
        let prompts = &self.settings.translation_prompts;
        let prompt = match prompts.iter().find(|p| d.context_prompt_id.as_ref() == Some(&p.id)) { _ if own => "custom", Some(p) => &p.id, None => "default" };
        let mut ways = options([("default", "Default")]);
        ways.extend(prompts.iter().map(|p| (p.id.clone().into(), p.name.clone().into())));
        ways.push(("custom".into(), "Custom Instructions".into()));
        let about = if ai == readest_core::services::CLOUD {
            "Explains the selected text as it is used in the passage, in your translation target language, using Readest Cloud AI. Turn it on above to ask with every lookup, or add the Context Dictionary tool to the selection toolbar to ask only when you tap it."
        } else {
            "Explains the selected text as it is used in the passage, in your translation target language. Turn it on above to ask with every lookup, or add the Context Dictionary tool to the selection toolbar to ask only when you tap it."
        };
        div().child(heading("Context Dictionary", &t))
            .child(words(about).mb_2())
            .child(card(which.into_iter().chain([
                self.choice("Prompt", prompt, ways, cx, |s, v| s.dictionary_settings.context_prompt_id = Some(v)),
                self.choice("Maximum Output Tokens", &most, options([("0", "Provider Default"), ("256", "256"), ("512", "512"), ("1024", "1024")]), cx, |s, v| s.dictionary_settings.context_max_output_tokens = v.parse().ok().filter(|n| *n > 0)),
            ]), &t))
            .children(field)
    }

    /// Who reads books into their X-Ray, and when.
    fn xray_card(&self, ai: &str, cx: &mut Context<Self>) -> Div {
        let (t, d) = (self.theme, &self.settings.dictionary_settings);
        let (all, cloud, retries) = (self.ais(), ai == readest_core::services::CLOUD, self.xray_can_retry());
        let says = [
            if cloud { "Collects the characters, places and events you have read about, without spoilers, using Readest Cloud AI." } else { "Collects the characters, places and events you have read about, without spoilers, using your AI service." },
            "Turn it on above to show it with every lookup, or add the X-Ray tool to the selection toolbar to show it only when you tap it.",
        ].into_iter().chain(retries.then_some("Retrying sends book text to your other AI services, which may charge for it.")).map(crate::words::said).collect::<Vec<_>>().join(" ");
        let most = d.xray_max_output_tokens.unwrap_or(0).to_string();
        let which = all.iter().any(|a| a.0 != readest_core::services::CLOUD).then(|| self.choice("AI Service ", ai, all, cx, |s, v| s.dictionary_settings.xray_translator_id = Some(v)));
        let retry = retries.then(|| self.toggle("Retry with Other AI Services", d.xray_fallback, cx, |s, on| s.dictionary_settings.xray_fallback = on));
        div().mt_4().child(heading("X-Ray", &t))
            .child(div().px_4().mb_2().text_size(px(ui::em(11.2))).line_height(px(ui::em(15.4))).text_color(t.faint(0.65)).child(ui::said(says)))
            .child(card(which.into_iter().chain(retry).chain([
                self.toggle("Update While Reading", d.xray_auto_update, cx, |s, on| s.dictionary_settings.xray_auto_update = on),
                self.toggle_noted(true, "Underline Names in the Text", "Tap one to see its X-Ray.", d.xray_inline, cx, |s, on| s.dictionary_settings.xray_inline = on),
                self.choice("Maximum Output Tokens ", &most, options([("0", "Provider Default"), ("2048", "2048"), ("4096", "4096"), ("8192", "8192"), ("16384", "16384")]), cx, |s, v| s.dictionary_settings.xray_max_output_tokens = v.parse().ok().filter(|n| *n > 0)),
            ]), &t))
    }

    fn dictionary_row(&self, l: Line, editing: Editing, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (id, on) = (l.id.clone(), self.settings.dictionary_settings.is_on(&l.id) && !l.dead);
        let toggled = id.clone();
        let knob = ui::switch_if(!l.dead, true, if on { "Disable" } else { "Enable" }, on, &t).when(!l.dead, |el| el.on_click(cx.listener(move |this, _, _, cx| {
            this.set(|s| {
                s.dictionary_settings.provider_enabled.insert(toggled.clone(), !on);
            });
            cx.notify();
        })));
        let more = (editing != Editing::No && l.own).then(|| {
            let (deletes, id) = (editing == Editing::Deleting, id.clone());
            if deletes { ui::button("IoMdCloseCircleOutline", 20., "Delete", &t) } else { ui::button("MdEdit", 16., "Edit", &t) }
                .on_click(cx.listener(move |this, _, window, cx| if deletes { this.delete_dictionary(&id, cx) } else { this.name_dictionary(Some(id.clone()), window, cx) }))
        });
        let badge = (!l.badge.is_empty()).then(|| div().flex_none().h_5().px(px(10.)).flex().items_center().rounded_full().text_xs().line_height(px(18.)).bg(t.base200).child(l.badge));
        let name = div().flex().items_center().gap_2()
            .child(div().id("handle").relative().h_7().w_5().flex_none().flex().items_center().justify_center().cursor(gpui::CursorStyle::OpenHand).child(icon("MdDragIndicator", 16., t.faint(0.6))).child(ui::finger()))
            .child(div().min_w_0().child(div().truncate().font_weight(FontWeight::MEDIUM).when(l.dead, |el| el.text_color(t.faint(0.6))).child(l.name.clone()))
                .when(l.dead && [dictionary::CONTEXT, dictionary::XRAY].contains(&&*l.id), |el| {
                    let ink = theme::hsla(theme::WARNING[0]);
                    el.child(div().mt_1().flex().items_center().gap_1().text_xs().line_height(px(16.)).text_color(ink).child(icon("MdInfoOutline", 14., ink)).child("Sign in to use it."))
                }));
        let to = id.clone();
        div().id(gpui::SharedString::from(id.clone())).w_full()
            .on_drag(Moved(id, l.name), |moved, _, _, cx| {
                let copy = Moved(moved.0.clone(), moved.1.clone());
                cx.new(|_| copy)
            })
            .drag_over::<Moved>(move |s, _, _, _| s.bg(t.base200))
            .on_drop(cx.listener(move |this, moved: &Moved, _, cx| {
                this.set(|s| {
                    let order = &mut s.dictionary_settings.provider_order;
                    if let (Some(from), Some(to)) = (order.iter().position(|o| *o == moved.0), order.iter().position(|o| *o == to)) {
                        let one = order.remove(from);
                        order.insert(to, one);
                    }
                });
                cx.notify();
            }))
            .child(div().w_full().px_3().py_2().flex().items_center().gap_2().hover(move |s| s.bg(t.base200.opacity(0.4))).child(div().flex_1().min_w_0().child(name)).children(badge).child(knob).children(more))
            .into_any_element()
    }

    fn choose_dictionaries(&mut self, cx: &mut Context<Self>) {
        let asked = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Import Dictionary".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(files))) = asked.await else { return };
            let _ = this.update(cx, |this, cx| this.import_dictionaries(files, cx));
        })
        .detach();
    }

    pub fn import_dictionaries(&mut self, files: Vec<std::path::PathBuf>, cx: &mut Context<Self>) {
        let root = lock(&self.library).dir().join("Dictionaries");
        self.say("Importing…", false, cx);
        let work = cx.background_spawn(async move { dictionary::import(&files, &root) });
        cx.spawn(async move |this, cx| {
            let made = work.await;
            let _ = this.update(cx, |this, cx| {
                match made {
                    Err(e) => this.say(format!("Failed to import dictionary: {e}"), true, cx),
                    Ok((made, left)) => {
                        let count = made.len();
                        this.set(|s| {
                            for it in made {
                                // The same one again takes the place of the one there was.
                                if !s.dictionary_settings.provider_order.contains(&it.id) {
                                    s.dictionary_settings.provider_order.insert(0, it.id.clone());
                                }
                                s.dictionary_settings.provider_enabled.entry(it.id.clone()).or_insert(true);
                                s.custom_dictionaries.retain(|d| d.id != it.id);
                                s.custom_dictionaries.push(it);
                            }
                        });
                        match (count, left.is_empty()) {
                            (_, false) => this.say(format!("Skipped incomplete bundles: {}", left.join(", ")), true, cx),
                            (0, _) => this.say("No new dictionaries were imported", false, cx),
                            (1, _) => this.say("Imported 1 dictionary", false, cx),
                            _ => this.say(format!("Imported {count} dictionaries"), false, cx),
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn delete_dictionary(&mut self, id: &str, cx: &mut Context<Self>) {
        self.dictionaries.lock().unwrap_or_else(|e| e.into_inner()).remove(id);
        let root = lock(&self.library).dir().join("Dictionaries");
        if let Some(it) = self.settings.custom_dictionaries.iter().find(|d| d.id == id).filter(|d| !d.bundle_dir.is_empty() && !d.bundle_dir.contains(['/', '\\', '.'])) {
            let _ = std::fs::remove_dir_all(root.join(&it.bundle_dir));
        }
        self.set(|s| {
            let all = &mut s.dictionary_settings;
            all.provider_order.retain(|o| o != id);
            all.provider_enabled.remove(id);
            all.web_searches.retain(|w| w.id != id);
            s.custom_dictionaries.retain(|d: &Imported| d.id != id);
        });
        if !self.dictionary_lines().iter().any(|l| l.own) {
            self.sub = Some(Sub::Dictionaries(Editing::No));
        }
        cx.notify();
    }

    fn name_dictionary(&mut self, id: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let web = id.as_ref().and_then(|id| self.settings.dictionary_settings.web(id));
        let named = id.as_ref().and_then(|id| self.settings.custom_dictionaries.iter().find(|d| d.id == *id)).map(|d| d.name.clone());
        let own = named.is_some();
        let (name, url) = web.unwrap_or((named.unwrap_or_default(), String::new()));
        let mut field = |hint: &'static str, text: String| {
            let field = cx.new(|cx| Field::new(hint, cx));
            field.update(cx, |f, cx| f.set(text, cx));
            field
        };
        let first = field(if own { "Dictionary name" } else { "e.g. Google" }, name);
        let naming = Naming { id, name: first.clone(), url: (!own).then(|| field("https://www.google.com/search?q=%WORD%", url)) };
        gpui::Focusable::focus_handle(&first, cx).focus(window, cx);
        self.naming = Some(naming);
        self.dialog = Some(Dialog::Naming);
        cx.notify();
    }

    pub fn end_naming(&mut self, cx: &mut Context<Self>) {
        self.naming = None;
        (self.tab, self.sub) = (super::Tab::Language, Some(Sub::Dictionaries(Editing::No)));
        self.dialog = Some(Dialog::Settings(super::Tab::Language));
        cx.notify();
    }

    fn save_naming(&mut self, cx: &mut Context<Self>) {
        let Some(n) = &self.naming else { return };
        let name = n.name.read(cx).text().trim().to_owned();
        let url = n.url.as_ref().map(|u| u.read(cx).text().trim().to_owned());
        let id = n.id.clone();
        if name.is_empty() {
            return self.say("Name is required", true, cx);
        }
        if let Some(url) = &url {
            let lower = url.to_lowercase();
            if !(lower.starts_with("http://") || lower.starts_with("https://")) || !lower.contains("%word%") && !lower.contains("%25word%25") {
                return self.say("URL template must start with http(s):// and contain %WORD%.", true, cx);
            }
        }
        self.set(|s| match (id, url) {
            (Some(id), None) => s.custom_dictionaries.iter_mut().filter(|d| d.id == id).for_each(|d| d.name = name.clone()),
            (Some(id), Some(url)) => s.dictionary_settings.web_searches.iter_mut().filter(|w| w.id == id).for_each(|w| (w.name, w.url_template) = (name.clone(), url.clone())),
            (None, Some(url)) => {
                let id = format!("web:{}", now());
                s.dictionary_settings.provider_order.push(id.clone());
                s.dictionary_settings.provider_enabled.insert(id.clone(), true);
                s.dictionary_settings.web_searches.push(WebSearch { id, name, url_template: url, deleted_at: None });
            }
            _ => {}
        });
        self.end_naming(cx);
    }

    pub fn render_naming(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (t, n) = (self.theme, self.naming.as_ref()?);
        let title = match (&n.id, &n.url) { (_, None) => "Edit Dictionary", (Some(_), _) => "Edit Web Search", _ => "Add Web Search" };
        let label = |text: &'static str| div().text_sm().child(text);
        let body = div().px_6().pb_6().flex().flex_col().gap_3()
            .child(div().flex().flex_col().gap_1().child(label("Name")).child(ui::input(&n.name, &t)))
            .children(n.url.as_ref().map(|u| {
                div().flex().flex_col().gap_1().child(label("URL Template")).child(ui::input(u, &t)).child(div().text_xs().text_color(t.faint(0.6)).child("Use %WORD% where the looked-up word should appear."))
            }))
            .child(
                div().mt_3().flex().justify_end().gap_2()
                    .child(ui::plate("Cancel", t.base200, t.text, &t).on_click(cx.listener(|this, _, _, cx| this.end_naming(cx))))
                    .child(ui::plate("Save", t.primary, t.on_primary(), &t).on_click(cx.listener(|this, _, _, cx| this.save_naming(cx)))),
            );
        Some(self.panel(title, 448., body, cx))
    }
}
