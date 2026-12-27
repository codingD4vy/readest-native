//! Settings: the services a reader has a key of their own for. AI and DeepL to translate and explain, with the prompts for that,
//! and voices (Readest's AIServices, CustomTranslators and CustomTTSServices). All of them are Premium there, and so here.

use super::{Options, Sub, options};
use crate::{
    Menu, Readest,
    field::{Field, Typed},
    glass::Glassy,
    integrations::apart,
    ui::{self, Fades, Raised, card, icon},
};
use futures::{StreamExt, channel::mpsc};
use gpui::{Anchor, AnyElement, Context, Div, Entity, FontWeight, Role, SharedString, Stateful, Subscription, Window, div, prelude::*, px};
use readest_core::{
    library::now,
    services::{self, About, CLOUD, DEEPL, OPENAI, OWN, Prompt, Service},
    speech::{player, served},
};
use std::sync::Arc;

const URLS: [&str; 7] = [
    "https://api.openai.com/v1", "https://api.deepseek.com/v1", "https://openrouter.ai/api/v1", "https://api.siliconflow.cn/v1",
    "https://generativelanguage.googleapis.com/v1beta/openai", "http://127.0.0.1:11434/v1", "http://127.0.0.1:1234/v1",
];
const SPEECH_URLS: [&str; 3] = ["https://api.openai.com/v1", "https://api.siliconflow.cn/v1", "http://127.0.0.1:8880/v1"];
const SPEECH_MODELS: [&str; 4] = ["gpt-4o-mini-tts", "tts-1", "tts-1-hd", "kokoro"];

/// Where the page of the AI services was opened from.
#[derive(Clone, Copy, PartialEq)]
pub enum From {
    Translators,
    Dictionaries,
    Integrations,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Ai,
    DeepL,
    Prompt,
    Voices,
}

/// One of them being set up.
pub struct Serving {
    kind: Kind,
    /// None for a new one.
    id: Option<String>,
    name: String,
    /// What is typed, by the name of it.
    fields: Vec<(&'static str, Entity<Field>)>,
    /// The page it was opened from.
    back: Sub,
    /// Whether the model thinks, or the format of the sound.
    choice: String,
    disabled: bool,
    /// It is being tried; its models are asked for.
    busy: bool,
    fetching: bool,
    said: Option<Result<SharedString, SharedString>>,
    models: Vec<String>,
    _heard: Option<player::Preview>,
    _typed: Vec<Subscription>,
}

impl Serving {
    fn text(&self, name: &str, cx: &gpui::App) -> String {
        self.fields.iter().find(|f| f.0 == name).map(|f| f.1.read(cx).text().trim().to_owned()).unwrap_or_default()
    }

    fn ready(&self, cx: &gpui::App) -> bool {
        let has = |all: &[&str]| all.iter().all(|f| !self.text(f, cx).is_empty());
        match self.kind {
            Kind::Ai | Kind::Voices => has(&["Name", "Base URL", "Model"]),
            Kind::DeepL => has(&["Name", "API Key"]),
            Kind::Prompt => has(&["Name", "Prompt"]),
        }
    }

    fn service(&self, cx: &gpui::App) -> Service {
        let text = |name| self.text(name, cx);
        Service {
            kind: if self.kind == Kind::DeepL { DEEPL } else { OPENAI }.into(),
            name: text("Name"), base_url: text("Base URL"), api_key: text("API Key"), model: text("Model"),
            temperature: text("Temperature").replace(',', ".").parse().ok().filter(|t| (0.0..=2.0).contains(t)),
            thinking: self.choice.clone(), disabled: self.disabled, ..Default::default()
        }
    }

    fn voices(&self, cx: &gpui::App) -> served::Service {
        let text = |name| self.text(name, cx);
        served::Service {
            name: text("Name"), base_url: text("Base URL"), api_key: text("API Key"), model: text("Model"), voices: text("Voices"), instructions: text("Instructions"),
            response_format: self.choice.clone(), disabled: self.disabled, ..Default::default()
        }
    }
}

fn state(name: &str, disabled: bool) -> String {
    if disabled { format!("{name} · {}", crate::words::label("Disabled")) } else { name.to_owned() }
}

impl Readest {
    /// The AIs that can be asked, by id and name: Readest's own with an account, then the reader's.
    pub fn ais(&self) -> Options {
        let own = self.settings.ais().filter(|_| self.sync.cloud.is_premium()).map(|s| (s.id.clone().into(), s.name.clone().into()));
        self.account.iter().map(|_| (CLOUD.into(), "Readest Cloud AI".into())).chain(own).collect()
    }

    /// Which of them explains words: the one that was chosen, or else the reader's own first.
    pub fn dictionary_ai(&self) -> Option<SharedString> {
        let all = self.ais();
        let chosen = self.settings.dictionary_settings.context_translator_id.as_deref();
        all.iter().find(|a| Some(&*a.0) == chosen).or(all.iter().find(|a| a.0 != CLOUD)).or(all.first()).map(|a| a.0.clone())
    }

    /// Who translates by this setting, where that is a service of the reader's own.
    pub fn own_translator(&self, provider: &str) -> Option<Service> {
        self.settings.translator(provider).filter(|_| self.sync.cloud.is_premium()).cloned()
    }

    pub fn translators(&self) -> Options {
        let own = self.settings.custom_translators.iter().filter(|s| self.own_translator(&format!("{OWN}{}", s.id)).is_some());
        options([("deepl", "DeepL")]).into_iter().chain(own.map(|s| (format!("{OWN}{}", s.id).into(), s.name.clone().into()))).collect()
    }

    /// Has the voices of the reader's services. `asks` them which they are.
    pub fn know_served(&self, asks: bool, cx: &mut Context<Self>) {
        let all = if self.sync.cloud.is_premium() { self.settings.custom_tts_services.clone() } else { Vec::new() };
        let some = !all.is_empty();
        if (served::set(all) || asks) && some {
            let asked = apart(served::ask);
            cx.spawn(async move |this, cx| {
                let _ = asked.await;
                let _ = this.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
    }

    /// A row that leads somewhere, with what is said of it; `own` is a name that the reader gave.
    fn leads_on(&self, title: SharedString, own: bool, status: impl Into<SharedString>, premium: bool, cx: &mut Context<Self>, does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> AnyElement {
        let (t, status) = (self.theme, status.into());
        let name = if own { ui::said(title.clone()).into_any_element() } else { title.clone().into_any_element() };
        div().id(title.clone()).role(Role::Button).aria_label(title).w_full().py(px(16.)).flex().items_center().gap_3().cursor_pointer()
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().truncate().child(name)).when(!status.is_empty(), |el| {
                el.child(div().truncate().text_size(px(ui::em(11.9))).line_height(px(ui::em(17.85))).text_color(t.faint(0.65)).child(status))
            }))
            .when(premium, |el| el.child(div().flex_none().h_5().px_2().flex().items_center().rounded_full().text_xs().bg(t.base200).child("Premium")))
            .child(icon("MdChevronRight", 20., t.faint(0.5)))
            .on_click(cx.listener(move |this, _, window, cx| {
                does(this, window, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    /// To a page that only Premium has, or to where that is had.
    fn lead_premium(&mut self, to: Sub, window: &mut Window, cx: &mut Context<Self>) {
        if self.sync.cloud.is_premium() {
            self.sub = Some(to);
        } else if self.account.is_none() {
            self.close_dialog(window, cx);
            self.sign_in(window, cx);
        } else {
            self.say("Your own services are a Premium feature of Readest.", true, cx);
        }
    }

    /// The row that leads to the AI services.
    pub fn ais_row(&self, from: From, cx: &mut Context<Self>) -> AnyElement {
        let names: Vec<_> = self.ais().into_iter().filter(|a| from != From::Translators || a.0 != CLOUD).map(|a| a.1.to_string()).collect();
        let status = if names.is_empty() { "Use AI models with your own API key".to_owned() } else { names.join(", ") };
        self.leads_on("AI Services".into(), false, status, false, cx, move |this, _, _| this.sub = Some(Sub::Ais(from)))
    }

    pub fn translators_row(&self, cx: &mut Context<Self>) -> AnyElement {
        self.leads_on("Custom Translators".into(), false, "", !self.sync.cloud.is_premium(), cx, |this, window, cx| this.lead_premium(Sub::Translators, window, cx))
    }

    pub fn speakers_row(&self, cx: &mut Context<Self>) -> AnyElement {
        self.leads_on("Custom TTS Services".into(), false, "Use your own OpenAI-compatible speech service", !self.sync.cloud.is_premium(), cx, |this, window, cx| this.lead_premium(Sub::Speakers, window, cx))
    }

    fn adds(&self, label: &'static str, kind: Kind, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        div().id(label).role(Role::Button).aria_label(label).mt_2().w_full().h(px(44.)).flex().items_center().justify_center().gap(px(10.)).rounded_lg().capsule().border_1().border_color(if t.eink { t.text } else { t.base200 }).bg(t.base100).text_sm().font_weight(FontWeight::MEDIUM).cursor_pointer()
            .hover(move |s| s.border_color(t.base300).bg(t.base300.opacity(0.4))).fades_in(t, 150.)
            .child(div().size_5().rounded_full().flex().items_center().justify_center().bg(t.base200).child(icon("MdAdd", 14., t.faint(0.6)))).child(label)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.serve(kind, None, cx);
                cx.notify();
            }))
    }

    pub fn ais_page(&self, from: From, cx: &mut Context<Self>) -> Div {
        let (t, premium) = (self.theme, self.sync.cloud.is_premium());
        let (parent, back) = match from {
            From::Translators => ("Custom Translators", Some(Sub::Translators)),
            From::Dictionaries => ("Dictionaries", Some(Sub::Dictionaries(crate::lookup::Editing::No))),
            From::Integrations => ("Integrations", None),
        };
        let signed = self.account.is_some();
        let mut rows = vec![self.leads_on("Readest Cloud AI".into(), false, if signed { "Included with your account" } else { "Sign in to use it." }, false, cx, move |this, window, cx| {
            this.close_dialog(window, cx);
            if signed { cx.open_url("https://web.readest.com/user") } else { this.sign_in(window, cx) }
        })];
        if premium {
            for s in self.settings.custom_translators.iter().filter(|s| s.kind != DEEPL) {
                let id = s.id.clone();
                rows.push(self.leads_on(s.name.clone().into(), true, state(if s.kind == OPENAI { &s.model } else { "On-Device" }, s.disabled), false, cx, move |this, _, cx| this.serve(Kind::Ai, Some(id.clone()), cx)));
            }
        } else {
            rows.push(self.leads_on("Add AI Service".into(), false, "Use AI models with your own API key", true, cx, |this, window, cx| this.lead_premium(Sub::Ais(From::Integrations), window, cx)));
        }
        div()
            .child(self.trail_to(parent, "AI Services", cx, move |this| this.sub = back))
            .child(self.about("Set up AI models with your own API key once, and use them for translation and Context Dictionary"))
            .child(card(rows, &t))
            .when(premium, |el| el.child(self.adds("Add AI Service", Kind::Ai, cx)))
            .when(premium, |el| {
                let ways = &self.settings.ai_settings;
                el.child(ui::heading("AI Assistant", &t).mt_4()).child(card([
                    self.toggle_noted(true, "Enable AI Assistant", "Talk about a book in its notebook, with a service of your own", ways.enabled, cx, |s, on| s.ai_settings.enabled = on),
                    self.toggle_noted(true, "Spoiler Protection", "It knows only what you have read.", ways.spoiler_protection, cx, |s, on| s.ai_settings.spoiler_protection = on),
                ], &t))
            })
            .child(self.tips(&[
                "Readest Cloud AI works with Context Dictionary, not translation, and uses your weekly AI credits",
                "To use your own service for Context Dictionary, choose it in Dictionaries",
                "To translate with a service, choose it as the Translation Service in Language",
            ]).mt_4())
    }

    pub fn translators_page(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let mut rows = vec![self.ais_row(From::Translators, cx)];
        for s in self.settings.custom_translators.iter().filter(|s| s.kind == DEEPL) {
            let id = s.id.clone();
            rows.push(self.leads_on(s.name.clone().into(), true, state("DeepL", s.disabled), false, cx, move |this, _, cx| this.serve(Kind::DeepL, Some(id.clone()), cx)));
        }
        let mut prompts = vec![self.leads_on("Default".into(), false, "Built-in", false, cx, |this, _, cx| this.serve(Kind::Prompt, Some(String::new()), cx))];
        for p in &self.settings.translation_prompts {
            let id = p.id.clone();
            prompts.push(self.leads_on(p.name.clone().into(), true, "", false, cx, move |this, _, cx| this.serve(Kind::Prompt, Some(id.clone()), cx)));
        }
        div()
            .child(self.trail("Language", "Custom Translators", cx))
            .child(self.about("Add translation services with your own API key, and prompts that tell AI translators how to translate."))
            .child(ui::heading("Translators", &t).mt_0()).child(card(rows, &t)).child(self.adds("Add DeepL Translator", Kind::DeepL, cx))
            .child(ui::heading("Prompts", &t)).child(card(prompts, &t)).child(self.adds("Add Prompt", Kind::Prompt, cx))
    }

    pub fn speakers_page(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let rows: Vec<_> = self.settings.custom_tts_services.iter().map(|s| {
            let id = s.id.clone();
            self.leads_on(s.name.clone().into(), true, state(&s.model, s.disabled), false, cx, move |this, _, cx| this.serve(Kind::Voices, Some(id.clone()), cx))
        }).collect();
        div()
            .child(self.trail("TTS", "Custom TTS Services", cx))
            .child(self.about("Read aloud with your own OpenAI-compatible speech service, such as OpenAI or a self-hosted Kokoro server. Its voices appear in the voice list for every book."))
            .when(!rows.is_empty(), |el| el.child(card(rows, &t)))
            .child(self.adds("Add TTS Service", Kind::Voices, cx))
    }

    /// Opens one of them, or a new one. The prompt without an id is the one that comes with the app.
    fn serve(&mut self, kind: Kind, id: Option<String>, cx: &mut Context<Self>) {
        let s = &self.settings;
        let ai = s.custom_translators.iter().find(|s| Some(&s.id) == id.as_ref()).cloned();
        let voices = s.custom_tts_services.iter().find(|s| Some(&s.id) == id.as_ref()).cloned();
        let prompt = s.translation_prompts.iter().find(|s| Some(&s.id) == id.as_ref()).cloned();
        let local = "Optional for local servers";
        // Its name, what is shown while nothing is typed, and what is.
        let (name, choice, disabled, typed): (String, String, bool, Vec<(&'static str, &'static str, String)>) = match kind {
            Kind::Ai => {
                let s = ai.unwrap_or_else(|| Service { base_url: URLS[0].into(), ..Default::default() });
                (s.name.clone(), s.thinking, s.disabled, vec![
                    ("Name", "DeepSeek", s.name), ("Base URL", URLS[0], s.base_url), ("API Key", local, s.api_key), ("Model", "deepseek-chat", s.model),
                    ("Temperature", "Default", s.temperature.map(|t| t.to_string()).unwrap_or_default()),
                ])
            }
            Kind::DeepL => {
                let s = ai.unwrap_or_default();
                (s.name.clone(), String::new(), s.disabled, vec![("Name", "DeepL", s.name), ("API Key", "xxxxxxxx:fx", s.api_key)])
            }
            Kind::Voices => {
                let s = voices.unwrap_or_else(|| served::Service { base_url: SPEECH_URLS[0].into(), model: SPEECH_MODELS[0].into(), ..Default::default() });
                (s.name.clone(), s.response_format, s.disabled, vec![
                    ("Name", "OpenAI", s.name), ("Base URL", SPEECH_URLS[0], s.base_url), ("API Key", local, s.api_key), ("Model", SPEECH_MODELS[0], s.model),
                    ("Voices", "Kore, Puck, Zephyr", s.voices), ("Instructions", "Optional, for models that accept a speaking style", s.instructions),
                ])
            }
            Kind::Prompt => {
                let text = if id.as_deref() == Some("") { services::PROMPT.into() } else { prompt.as_ref().map(|p| p.system_prompt.clone()).unwrap_or_default() };
                let name = prompt.map(|p| p.name).unwrap_or_default();
                (name.clone(), String::new(), false, vec![("Name", "Literary", name), ("Prompt", "", text)])
            }
        };
        let fields: Vec<_> = typed.into_iter().map(|(name, hint, text)| (name, cx.new(|cx| {
            let mut field = Field::new(hint, cx);
            field.set(text, cx);
            match name { "API Key" => field.secret(), "Prompt" | "Instructions" => field.lines(), _ => field }
        }))).collect();
        Field::ring(&fields.iter().map(|f| f.1.clone()).collect::<Vec<_>>(), cx);
        let _typed = fields.iter().map(|f| cx.subscribe(&f.1, |this, _, typed: &Typed, cx| {
            if let (Typed::Changed, Some(form)) = (typed, &mut this.serving) {
                form.said = None;
            }
            cx.notify();
        })).collect();
        let back = self.sub.unwrap_or(Sub::Speakers);
        self.serving = Some(Serving { kind, id, name, fields, back, choice, disabled, busy: false, fetching: false, said: None, models: Vec::new(), _heard: None, _typed });
        self.sub = Some(Sub::Serving);
    }

    fn keep_served(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.serving.as_ref().filter(|f| f.ready(cx)) else { return };
        let (old, now) = (form.id.clone(), now());
        let id = old.clone().filter(|i| !i.is_empty()).unwrap_or_else(services::new_id);
        let back = form.back;
        macro_rules! put {
            ($list:ident, $new:expr) => {{
                let mut new = $new;
                (new.id, new.content_id, new.added_at, new.updated_at) = (id.clone(), id.clone(), now, now);
                self.set(|s| match s.$list.iter_mut().find(|s| s.id == id) {
                    Some(s) => {
                        (new.added_at, new.rest) = (s.added_at, std::mem::take(&mut s.rest));
                        *s = new;
                    }
                    None => s.$list.push(new),
                });
            }};
        }
        match form.kind {
            Kind::Prompt => put!(translation_prompts, Prompt { name: form.text("Name", cx), system_prompt: form.fields[1].1.read(cx).text().to_owned(), ..Default::default() }),
            Kind::Voices => {
                put!(custom_tts_services, form.voices(cx));
                self.know_served(true, cx);
            }
            _ => {
                // Without a choice the reader's own would explain words from now on: it stays with who did.
                if old.is_none() && form.kind == Kind::Ai && self.dictionary_ai().as_deref() == Some(CLOUD) {
                    self.set(|s| s.dictionary_settings.context_translator_id = Some(CLOUD.into()));
                }
                let form = self.serving.as_ref().expect("still there");
                put!(custom_translators, form.service(cx));
            }
        }
        (self.sub, self.serving) = (Some(back), None);
    }

    fn drop_served(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.serving.take() else { return };
        let Some(id) = form.id else { return };
        self.set(|s| {
            s.custom_translators.retain(|s| s.id != id);
            s.translation_prompts.retain(|s| s.id != id);
            s.custom_tts_services.retain(|s| s.id != id);
        });
        self.know_served(false, cx);
        self.sub = Some(form.back);
    }

    /// Has it say or translate a few words.
    fn try_served(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &self.serving else { return };
        let kind = form.kind;
        let (ai, voices) = (form.service(cx), form.voices(cx));
        let to = Some(self.settings.translation_target_lang.clone()).filter(|l| !l.is_empty() && l != "book").unwrap_or_else(crate::words::own_lang);
        let hello = crate::words::label("Hello! This is how this voice sounds.").to_string();
        let words = hello.clone();
        let tried = apart(move || match kind {
            Kind::Voices => voices.test(&hello).map(|(n, said)| (format!("{n} voices available"), Some(said))),
            _ => ai.translate(&["Hello, world.".into()], "AUTO", &to, services::PROMPT, &About::default()).map(|t| (format!("{}: {}", crate::words::label("Test translation"), t.concat()), None)),
        });
        if let Some(form) = &mut self.serving {
            (form.busy, form.said, form._heard) = (true, None, None);
        }
        cx.spawn(async move |this, cx| {
            let tried = tried.await.unwrap_or_else(|_| Err("Connection error".into()));
            let _ = this.update(cx, |this, cx| {
                let Some(form) = &mut this.serving else { return };
                form.busy = false;
                match tried {
                    Ok((said, sound)) => {
                        form.said = Some(Ok(said.into()));
                        form._heard = sound.map(|sound| {
                            let (sender, mut told) = mpsc::unbounded::<Result<bool, String>>();
                            cx.spawn(async move |this, cx| while let Some(told) = told.next().await {
                                if let Err(e) = told.map_err(SharedString::from) {
                                    let _ = this.update(cx, |this: &mut Self, cx| {
                                        this.serving.iter_mut().for_each(|f| f.said = Some(Err(e.clone())));
                                        cx.notify();
                                    });
                                }
                            }).detach();
                            player::preview(Arc::new(move |_, _, _| Ok(sound.clone())), player::device(), words, "en".into(), String::new(), move |t| drop(sender.unbounded_send(t)))
                        });
                    }
                    Err(e) => form.said = Some(Err(e.into())),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn fetch_models(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &mut self.serving else { return };
        form.fetching = true;
        let ai = form.service(cx);
        let found = apart(move || ai.models());
        cx.spawn(async move |this, cx| {
            let found = found.await.unwrap_or_else(|_| Err("Connection error".into()));
            let _ = this.update(cx, |this, cx| {
                let Some(form) = &mut this.serving else { return };
                form.fetching = false;
                match found {
                    Ok(models) => {
                        form.models = models;
                        this.menu = Some(Menu::Choice("Model".into()));
                    }
                    Err(e) => form.said = Some(Err(e.into())),
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn serving_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let Some(form) = &self.serving else { return div() };
        let (kind, back, fixed) = (form.kind, form.back, form.kind == Kind::Prompt && form.id.as_deref() == Some(""));
        let (title, about) = match kind {
            Kind::Ai => ("Add AI Service", "Use your own API key with an OpenAI-compatible service. Requests go directly from this device to the service."),
            Kind::DeepL => ("Add DeepL Translator", "Use your own DeepL API key. Requests go directly from this device to the service."),
            Kind::Prompt => (if fixed { "Default" } else { "Add Prompt" }, "Instructions sent to AI translators with every request. Choose a prompt per book under Translation."),
            Kind::Voices => ("Add TTS Service", "Use your own API key with an OpenAI-compatible speech service. Requests go directly from this device to the service."),
        };
        let parent = match (kind, back) { (Kind::Ai, _) => "AI Services", (Kind::Voices, _) => "Custom TTS Services", _ => "Custom Translators" };
        let title = if form.id.is_none() || fixed { title.into() } else { form.name.clone() };
        let takes = form.voices(cx).takes();
        let mut rows: Vec<AnyElement> = Vec::new();
        for (name, field) in &form.fields {
            let (name, tall) = (*name, matches!(*name, "Prompt" | "Instructions"));
            if fixed && name == "Name" || name == "Instructions" && !takes.0 {
                continue;
            }
            let known: Vec<SharedString> = match (name, kind) {
                ("Base URL", Kind::Voices) => SPEECH_URLS.map(Into::into).to_vec(),
                ("Base URL", _) => URLS.map(Into::into).to_vec(),
                ("Model", Kind::Voices) => SPEECH_MODELS.map(Into::into).to_vec(),
                ("Model", _) => form.models.iter().map(|m| m.clone().into()).collect(),
                _ => Vec::new(),
            };
            let own = field.clone();
            // What a browser would offer while one types.
            let offers = (!known.is_empty()).then(|| {
                let open = self.menu == Some(Menu::Choice(name.into()));
                let list = open.then(|| {
                    let lines: Vec<_> = known.into_iter().map(|value| {
                        let (field, on) = (own.clone(), own.read(cx).text() == &*value);
                        self.choose(value.clone(), on, cx, move |_, _, cx| field.update(cx, |f, cx| f.set(value.to_string(), cx))).h_8().flex_none()
                    }).collect();
                    ui::drop_down(Anchor::TopRight, ui::menu(&t).w(px(300.)).child(ui::scrolls(div(), div().id("offered").max_h(px(288.)).children(lines))))
                });
                div().relative().flex_none().child(ui::button("FiChevronDown", 14., name, &t).size_6().on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = Some(Menu::Choice(name.into()));
                    cx.notify();
                }))).children(list)
            });
            let models = (name == "Model" && kind == Kind::Ai).then(|| {
                let can = !form.text("Base URL", cx).is_empty() && !form.fetching;
                let sign = if form.fetching { ui::turning("PiSpinner", 16., t.text, window, &t) } else { icon("PiArrowsClockwise", 16., if can { t.text } else { t.faint(0.3) }).into_any_element() };
                div().id("Fetch Models").role(Role::Button).aria_label("Fetch Models").tooltip(ui::tip("Fetch Models", &t)).size_8().flex_none().flex().items_center().justify_center().rounded_lg().capsule().lined(&t)
                    .when(can, |el| el.cursor_pointer().hover(move |s| s.bg(t.base200)).on_click(cx.listener(|this, _, _, cx| {
                        this.fetch_models(cx);
                        cx.notify();
                    })))
                    .child(sign)
            });
            let input = ui::input(field, &t).flex_1().min_w_0();
            let input = match name {
                "Prompt" => input.h(px(192.)),
                "Instructions" => input.h(px(82.)),
                _ => div().flex_1().min_w_0().h_8().px_3().flex().items_center().gap_1().rounded_lg().capsule().border_1().border_color(t.faint(0.2)).bg(t.base100).text_size(px(14.)).line_height(px(20.))
                    .child(div().flex_1().min_w_0().h_5().child(field.clone())).children(offers),
            };
            // The one that comes with the app is only read.
            let input = if fixed { div().w_full().text_sm().line_height(px(22.)).child(services::PROMPT) } else { input };
            rows.push(div().w_full().py_3().flex().flex_col().gap_2().when(!fixed, |el| el.child(name)).child(div().flex().items_center().gap_2().when(tall, |el| el.items_start()).child(input).children(models)).into_any_element());
        }
        let set = |this: &mut Self, value: String| if let Some(form) = &mut this.serving { (form.choice, form.said) = (value, None) };
        if kind == Kind::Ai {
            let now = if form.choice == "off" { "off" } else { "default" };
            rows.push(ui::row("Thinking", div().child(self.value(true, "Thinking", now, options([("default", "Default"), ("off", "Off")]), cx, move |this, v, _| set(this, v)))));
        }
        if kind == Kind::Voices && takes.1 {
            let now = if form.choice.is_empty() { "mp3" } else { &form.choice };
            rows.push(ui::row("Format", div().child(self.value(true, "Format", now, options([("mp3", "MP3"), ("wav", "WAV"), ("none", "Default")]), cx, move |this, v, _| set(this, v)))));
        }
        if kind != Kind::Prompt {
            rows.push(ui::row("Enabled", ui::switch("Enabled", !form.disabled, &t).on_click(cx.listener(|this, _, _, cx| {
                if let Some(form) = &mut this.serving {
                    form.disabled = !form.disabled;
                }
                cx.notify();
            }))));
        }
        let ready = form.ready(cx);
        let plain = |label: &'static str| ui::plate(label, t.base200, t.text, &t);
        let faint = |label: &'static str| ui::plate(label, t.faint(0.1), t.faint(0.2), &t).cursor_default();
        let mut does: Vec<AnyElement> = Vec::new();
        match kind {
            Kind::Prompt if fixed => does.push(ui::plate("Duplicate", t.text, t.base100, &t).on_click(cx.listener(|this, _, _, cx| {
                this.sub = Some(Sub::Translators);
                this.serve(Kind::Prompt, None, cx);
                if let Some(form) = &this.serving {
                    form.fields[1].1.clone().update(cx, |f, cx| f.set(services::PROMPT, cx));
                }
                cx.notify();
            })).into_any_element()),
            Kind::Prompt => does.push(plain("Reset to Default").on_click(cx.listener(|this, _, _, cx| {
                if let Some(form) = &this.serving {
                    form.fields[1].1.clone().update(cx, |f, cx| f.set(services::PROMPT, cx));
                }
            })).into_any_element()),
            _ if form.busy => does.push(ui::busy_plate("Test", false, t.base200, t.text, &t).cursor_default().into_any_element()),
            _ if ready => does.push(plain("Test").on_click(cx.listener(|this, _, _, cx| this.try_served(cx))).into_any_element()),
            _ => does.push(faint("Test").into_any_element()),
        }
        if !fixed {
            let save = if ready { ui::plate("Save", t.text, t.base100, &t) } else { faint("Save") };
            does.push(save.when(ready, |el| el.on_click(cx.listener(|this, _, _, cx| {
                this.keep_served(cx);
                cx.notify();
            }))).into_any_element());
        }
        let said = form.said.clone().map(|said| {
            let (text, color) = match said { Ok(s) => (s, if kind == Kind::Voices { t.faint(0.7) } else { crate::theme::hsla(0x16a34a) }), Err(e) => (e, t.error()) };
            div().text_sm().text_color(color).child(text)
        });
        let red = t.error();
        let delete = (form.id.is_some() && !fixed).then(|| {
            let label = match kind { Kind::Voices => "Delete TTS Service", Kind::DeepL => "Delete Translator", _ => "Delete" };
            card([div().id(label).role(Role::Button).aria_label(label).w_full().py_3().text_color(red).cursor_pointer().child(label).on_click(cx.listener(|this, _, _, cx| {
                this.drop_served(cx);
                cx.notify();
            })).into_any_element()], &t)
        });
        div()
            .child(self.trail_to(parent, title, cx, move |this| (this.sub, this.serving) = (Some(back), None)))
            .child(self.about(about))
            .child(
                div().flex().flex_col().gap_5()
                    .child(card(rows, &t))
                    .when(kind == Kind::Prompt, |el| el.child(self.tips(&["Placeholders: {{sourceLang}} {{targetLang}} {{bookTitle}} {{bookAuthor}}", "Output formatting rules are added automatically."])))
                    .child(div().px_4().flex().flex_col().gap_3().children(said).child(div().flex().justify_end().gap_2().children(does)))
                    .children(delete),
            )
    }
}
