//! The voices there are, to hear and to choose from: in the player, and in Settings for each language.

use crate::{
    Readest,
    field::Field,
    settings::{Options, Sub},
    ui::{self, Fades, icon},
};
use futures::{StreamExt, channel::mpsc};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, Role, Window, div, prelude::*, px};
use readest_core::{
    reader::{Aloud, Ask},
    speech::{self, VOICES, Voice, player},
};
use std::sync::Arc;

/// Under this name Readest keeps what is liked of these voices.
const ENGINE: &str = "edge-tts";

pub struct Shelf {
    filter: Entity<Field>,
    female: Option<bool>,
    /// Those that were liked when the list was opened: one that comes or goes would move the rows under the pointer.
    listed: Vec<String>,
    /// The voice that is tried, whether it is heard yet, and what plays it.
    tried: Option<(String, bool, Option<player::Preview>)>,
    /// The language that is chosen for while no book is open.
    lang: Option<String>,
}

impl Shelf {
    pub fn new(cx: &mut Context<Readest>) -> Self {
        let filter = cx.new(|cx| Field::new("Filter voices", cx));
        cx.observe(&filter, |_, _, cx| cx.notify()).detach();
        Self { filter, female: None, listed: Vec::new(), tried: None, lang: None }
    }
}

fn key(id: &str) -> String {
    format!("{ENGINE}:{id}")
}

fn base(lang: &str) -> &str {
    lang.split(['-', '_']).next().unwrap_or(lang)
}

/// A language's name without its country.
fn name_of(lang: &str) -> String {
    let known = VOICES.iter().find(|v| v.lang == lang).or_else(|| VOICES.iter().find(|v| base(v.lang) == base(lang)));
    known.map_or_else(|| lang.to_owned(), |v| if v.lang == lang { v.language.to_owned() } else { v.language.split(" (").next().unwrap_or(v.language).to_owned() })
}

impl Readest {
    /// The language voices are chosen for in Settings: the open book's, or the reader's.
    fn voice_lang(&self) -> String {
        let book = self.reader.as_ref().and_then(|r| r.languages.first()).map(|l| base(l).to_lowercase());
        let own = || self.voices.lang.clone().unwrap_or_else(|| {
            let said = ["LC_ALL", "LANG"].iter().find_map(|v| std::env::var(v).ok()).map(|v| base(&v).to_owned());
            said.filter(|l| VOICES.iter().any(|v| base(v.lang) == l)).unwrap_or_else(|| "en".into())
        });
        book.filter(|l| !l.is_empty()).unwrap_or_else(own)
    }

    fn chosen_voice(&self, lang: &str) -> Option<&'static Voice> {
        let id = self.settings.tts_preferred_voices.get(base(lang))?;
        VOICES.iter().find(|v| v.id == *id)
    }

    /// What the row that leads to the voices says of them.
    pub fn voice_status(&self) -> String {
        let lang = self.voice_lang();
        format!("{} · {}", name_of(&lang), self.chosen_voice(&lang).map_or("Automatic", |v| v.name().0))
    }

    /// The list is opened anew.
    pub fn look_at_voices(&mut self, cx: &mut Context<Self>) {
        (self.voices.female, self.voices.tried) = (None, None);
        self.voices.filter.update(cx, |f, cx| f.set("", cx));
    }

    /// Has a voice say something, or be silent again.
    fn try_voice(&mut self, voice: &'static Voice, lang: &str, cx: &mut Context<Self>) {
        let was = self.voices.tried.take();
        if was.is_some_and(|w| w.0 == voice.id) {
            return;
        }
        // One voice at a time.
        if self.listens().is_some_and(|h| h.playing) {
            self.ask(Ask::Aloud(Aloud::Toggle));
        }
        self.voices.tried = Some((voice.id.into(), false, None));
        if self.reader.is_some() {
            // With the page that is read.
            self.ask(Ask::Sample(voice.id.into()));
        } else {
            let lang = if voice.name().1 == Some("Multilingual") { lang } else { voice.lang };
            self.play_sample(voice.id.into(), speech::sample(lang).into(), lang.into(), cx);
        }
    }

    pub fn play_sample(&mut self, voice: String, text: String, lang: String, cx: &mut Context<Self>) {
        let Some(tried) = self.voices.tried.as_mut().filter(|t| t.0 == voice) else { return };
        let (text, lang) = if text.is_empty() { (speech::sample(&voice).to_owned(), voice.clone()) } else { (text, lang) };
        let (sender, mut told) = mpsc::unbounded();
        let cloud = self.sync.cloud.clone();
        let say: speech::Say = Arc::new(move |text, lang, voice| cloud.say(text, lang, voice));
        tried.2 = Some(player::preview(say, player::device(), text, lang, voice.clone(), move |t| drop(sender.unbounded_send(t))));
        cx.spawn(async move |this, cx| {
            while let Some(told) = told.next().await {
                let _ = this.update(cx, |this, cx| {
                    let mine = this.voices.tried.as_mut().filter(|t| t.0 == voice);
                    match (told, mine) {
                        (Ok(true), Some(tried)) => tried.1 = true,
                        (Ok(false), Some(_)) => this.voices.tried = None,
                        (Err(e), Some(_)) => {
                            this.voices.tried = None;
                            this.say(format!("Couldn't play this voice: {e}"), true, cx);
                        }
                        _ => {}
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// The voices of a language: `chosen` has a check, and `pick` is for the one that is clicked.
    pub fn voice_list(&self, lang: &str, chosen: Option<&str>, window: &mut Window, cx: &mut Context<Self>, pick: impl Fn(&mut Self, &'static Voice, &mut Context<Self>) + Clone + 'static) -> Div {
        let t = self.theme;
        let shelf = &self.voices;
        let asked = shelf.filter.read(cx).text().trim().to_lowercase();
        let all = speech::voices(lang);
        let fits = |v: &Voice| {
            shelf.female.is_none_or(|f| v.female == Some(f)) && (asked.is_empty() || format!("{} {} {}", v.name().0, v.language, v.name().1.unwrap_or("")).to_lowercase().contains(&asked))
        };
        let genders = [(None, "All"), (Some(true), "Female"), (Some(false), "Male")].map(|(female, name)| {
            let on = shelf.female == female;
            div().id(name).role(Role::RadioButton).aria_label(name).h(px(36.)).px_4().flex().items_center().rounded_full().text_size(px(12.)).font_weight(FontWeight::MEDIUM).cursor_pointer()
                .map(|el| if on { el.bg(t.base300) } else { el.text_color(t.faint(0.6)) }).child(name)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.voices.female = female;
                    cx.notify();
                }))
        });
        let fit: Vec<_> = all.into_iter().filter(|v| fits(v)).collect();
        let liked: Vec<_> = fit.iter().copied().filter(|v| shelf.listed.contains(&key(v.id))).collect();
        let mut row = |v: &'static Voice, list: &'static str| -> AnyElement {
            let ((name, more), on, pick, lang) = (v.name(), chosen == Some(v.id), pick.clone(), lang.to_owned());
            let badge = v.female.map(|f| div().flex_none().px_2().rounded_full().text_xs().bg(t.base200).child(if f { "Female" } else { "Male" }));
            let under = [Some(v.language), more].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            let tried = shelf.tried.as_ref().filter(|p| p.0 == v.id).map(|p| p.1);
            let ink = if tried.is_some() { t.base100 } else { t.text };
            let sign = match tried {
                Some(false) => ui::turning("PiSpinner", 20., ink, window, &t),
                Some(true) => icon("MdStop", 20., ink).into_any_element(),
                None => icon("MdPlayArrow", 20., ink).into_any_element(),
            };
            let play = div().id("play").role(Role::Button).aria_label(if tried.is_some() { "Stop Preview".into() } else { format!("Preview {name}") }).tooltip(ui::tip(if tried.is_some() { "Stop Preview" } else { "Preview" }, &t))
                .size_10().flex_none().rounded_full().flex().items_center().justify_center().cursor_pointer()
                .map(|el| if tried.is_some() { el.bg(t.text) } else { el.bg(t.base200).hover(move |s| s.bg(t.base300)) }).fades_in(t, 150.)
                .child(sign)
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.try_voice(v, &lang, cx);
                    cx.notify();
                }));
            let likes = self.settings.tts_favorite_voices.contains(&key(v.id));
            let heart = div().id("heart").role(Role::Button).aria_label(if likes { format!("Remove {name} from favorites") } else { format!("Add {name} to favorites") }).tooltip(ui::tip(if likes { "Remove from favorites" } else { "Add to favorites" }, &t))
                .size_10().flex_none().rounded_full().flex().items_center().justify_center().cursor_pointer()
                .child(icon(if likes { "MdFavorite" } else { "MdFavoriteBorder" }, 20., if likes { t.text } else { t.faint(0.5) }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    let key = key(v.id);
                    this.set(|s| if likes { s.tts_favorite_voices.retain(|k| *k != key) } else { s.tts_favorite_voices.push(key) });
                    cx.notify();
                }));
            div().id(gpui::SharedString::from(format!("{list} {}", v.id))).role(Role::Button).aria_label(name).w_full().min_h(px(56.)).flex().items_center().gap_3().cursor_pointer()
                .child(play)
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.))
                    .child(div().flex().items_center().gap(px(6.)).child(name).children(badge))
                    .child(div().truncate().text_size(px(12.)).text_color(t.faint(0.65)).child(under)))
                .child(div().w_5().flex().justify_center().when(on, |el| el.child(icon("MdCheck", 20., t.text))))
                .child(heart)
                .on_click(cx.listener(move |this, _, _, cx| {
                    pick(this, v, cx);
                    cx.notify();
                }))
                .into_any_element()
        };
        let none = fit.is_empty();
        let (liked, fit): (Vec<_>, Vec<_>) = (liked.into_iter().map(|v| row(v, "Favorites")).collect(), fit.into_iter().map(|v| row(v, "Edge TTS")).collect());
        div().w_full().flex().flex_col().gap_4()
            .child(div().h_9().flex().items_center().rounded_lg().bg(t.base100).when(t.eink, |el| el.border_1().border_color(t.text)).child(icon("MdSearch", 16., t.faint(0.5)).ml_3()).child(div().flex_1().h(px(21.)).px_2().child(shelf.filter.clone())))
            .child(div().flex().child(div().flex().p(px(2.)).rounded_full().bg(t.base200).children(genders)))
            .when(none, |el| el.child(div().px_4().py_6().text_center().text_color(t.faint(0.7)).child("No voices match this filter")))
            .children([("Favorites", liked), ("Edge TTS", fit)].into_iter().filter(|l| !l.1.is_empty()).map(|(title, rows)| {
                div().child(ui::heading(title, &t)).child(ui::card(rows, &t))
            }))
    }

    /// The page of the settings.
    pub fn voices_page(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let (lang, book) = (self.voice_lang(), self.reader.is_some());
        let about = if book { "Preview voices with the page you are reading and choose one for this language" } else { "Preview voices and choose the one each language is read with" };
        let language = if book {
            div().py(px(8.)).text_color(t.faint(0.7)).child(name_of(&lang)).into_any_element()
        } else {
            let mut all: Vec<&str> = VOICES.iter().map(|v| base(v.lang)).collect();
            all.sort_unstable();
            all.dedup();
            let mut all: Options = all.into_iter().map(|l| (l.to_owned().into(), name_of(l).into())).collect();
            all.sort_by(|a, b| a.1.cmp(&b.1));
            div().w(px(200.)).child(self.select("Language", &lang, all, false, cx, |this, lang, _| (this.voices.lang, this.voices.tried) = (Some(lang), None))).into_any_element()
        };
        let chosen = self.chosen_voice(&lang).map(|v| v.id);
        let of = base(&lang).to_owned();
        div()
            .child(self.trail("TTS", "Voice Library", cx))
            .child(self.about(about))
            .child(ui::card([ui::row("Language", language)], &t).mb_6())
            .child(self.voice_list(&lang, chosen, window, cx, move |this, v, _| {
                let of = of.clone();
                this.set(|s| drop(s.tts_preferred_voices.insert(of, v.id.to_owned())));
            }))
    }

    /// No voice is tried where no list is seen.
    pub fn hush(&mut self) {
        let seen = matches!(self.dialog, Some(crate::dialogs::Dialog::Listen(crate::aloud::View::Voice))) || matches!(self.dialog, Some(crate::dialogs::Dialog::Settings(_))) && self.sub == Some(Sub::Voices);
        if !seen {
            self.voices.tried = None;
            if self.voices.listed != self.settings.tts_favorite_voices {
                self.voices.listed = self.settings.tts_favorite_voices.clone();
            }
        }
    }
}
