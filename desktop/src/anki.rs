//! The vocabulary's link to AnkiDroid: Sync with Anki, other decks taken in, what the cards look like, and the dictionary whose
//! entries are on them (Readest's useAnkiLink.ts and its panels).

use crate::{Readest, device, field::{Field, Typed}, integrations::apart, lookup::opened_as, settings::Options, ui::{self, Fades, Raised}};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, SharedString, Subscription, Window, div, prelude::*, px};
use readest_core::{
    anki::{Anki, DECK, Deck, Kind, Profile, Profiles, SOURCES, Trouble, usual_lang},
    dictionary::{self, Dictionary},
    library::{Shared, lock},
    vocabulary::Entry,
};
use std::{collections::HashMap, sync::Arc};

/// What is shown in place of the words.
pub enum Panel {
    /// Whether the cards there are get a voice.
    Audio,
    Import { decks: Vec<Deck>, deck: i64, lang: String },
    Dictionary,
    Profiles { decks: Vec<Deck>, kinds: Vec<Kind>, editing: Option<Editing> },
}

pub struct Editing {
    id: String,
    name: Entity<Field>,
    tags: Entity<Field>,
    _typed: [Subscription; 2],
}

#[derive(Default)]
pub struct Linked {
    pub panel: Option<Panel>,
    /// AnkiDroid is there.
    pub there: bool,
    pub busy: bool,
}

/// The words, to be asked about on a thread of their own.
#[derive(Clone)]
struct Errand {
    library: Shared,
    profiles: Profiles,
}

impl Errand {
    fn with<T>(&self, does: impl FnOnce(&Anki) -> T) -> T {
        let (words, file) = {
            let library = lock(&self.library);
            (library.words.clone(), library.dir().join("anki.json"))
        };
        let ask = |q: &serde_json::Value| {
            let got = device::ask("anki", &q.to_string());
            serde_json::from_str(&got).unwrap_or_else(|_| serde_json::json!({ "error": got }))
        };
        does(&Anki { ask: &ask, words: &words, profiles: &self.profiles, file: &file, name: &crate::dialogs::language })
    }
}

impl Readest {
    fn errand(&self) -> Errand {
        Errand { library: self.library.clone(), profiles: self.settings.anki_profiles.clone() }
    }

    /// The vocabulary was opened: what was learned in Anki since is taken in, without a word unless it changes something.
    pub fn look_for_anki(&mut self, cx: &mut Context<Self>) {
        if !cfg!(target_os = "android") {
            return;
        }
        let (errand, may) = (self.errand(), self.sync.cloud.is_premium());
        let found = apart(move || errand.with(|a| {
            let (there, granted) = a.status();
            (there, (there && granted && may).then(|| a.pull().map(|p| p.0)))
        }));
        cx.spawn(async move |this, cx| {
            let Ok((there, went)) = found.await else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some(v) = &mut this.vocabulary {
                    v.anki.there = there;
                }
                match went {
                    Some(Ok(went)) if went.added + went.mastered > 0 => {
                        this.words_changed(cx);
                        this.say(went.says(), false, cx);
                    }
                    Some(Err(e)) => eprintln!("Anki: {e:?}"),
                    _ => {}
                }
                cx.notify();
            });
        }).detach();
    }

    /// Whether the account has it; or it is said what is missing.
    pub fn may_use_anki(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let may = self.sync.cloud.is_premium();
        if !may && self.account.is_none() {
            self.close_dialog(window, cx);
            self.sign_in(window, cx);
        } else if !may {
            self.say("Anki is a Premium feature of Readest.", true, cx);
        }
        may
    }

    /// Does something there, once it may, and then something here.
    fn at_anki<T: Send + 'static>(&mut self, window: &mut Window, cx: &mut Context<Self>, does: impl FnOnce(&Anki) -> Result<T, Trouble> + Send + 'static, then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static) {
        if !self.may_use_anki(window, cx) || self.vocabulary.as_ref().is_none_or(|v| v.anki.busy) {
            return;
        }
        if let Some(v) = &mut self.vocabulary {
            v.anki.busy = true;
        }
        let errand = self.errand();
        let done = apart(move || errand.with(|a| a.ready().and_then(|()| does(a))));
        cx.spawn(async move |this, cx| {
            let done = done.await.unwrap_or_else(|_| Err(Trouble::Other("stopped".into())));
            let _ = this.update(cx, |this, cx| {
                if let Some(v) = &mut this.vocabulary {
                    v.anki.busy = false;
                    v.anki.there &= !matches!(done, Err(Trouble::Away));
                }
                match done {
                    Ok(got) => then(this, got, cx),
                    Err(e) => {
                        eprintln!("Anki: {e:?}");
                        this.say(e.to_string(), true, cx);
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn show_anki(&mut self, panel: Option<Panel>) {
        if let Some(v) = &mut self.vocabulary {
            v.anki.panel = panel;
        }
    }

    /// Those that a card's entry can come from: no web searches, and none that costs something.
    fn card_dictionaries(&self) -> Options {
        let (all, own) = (&self.settings.dictionary_settings, &self.settings.custom_dictionaries);
        let known = |id: &String| match &**id {
            dictionary::WIKTIONARY => Some("Wiktionary".into()),
            dictionary::WIKIPEDIA => Some("Wikipedia".into()),
            id => own.iter().find(|d| d.id == id && d.deleted_at.is_none() && !d.unsupported && !d.unavailable).map(|d| SharedString::from(d.name.clone())),
        };
        all.provider_order.iter().filter(|id| all.is_on(id)).filter_map(|id| Some((SharedString::from(id.clone()), known(id)?))).collect()
    }

    /// The one that the reader chose, to be opened where it is used.
    fn card_dictionary(&self) -> impl FnOnce() -> Option<Arc<dyn Dictionary>> + Send + use<> {
        let id = self.settings.dictionary_settings.anki_entry_provider_id.clone().filter(|id| self.card_dictionaries().iter().any(|d| d.0 == **id));
        let (opened, own, root) = (self.dictionaries.clone(), self.settings.custom_dictionaries.clone(), lock(&self.library).dir().join("Dictionaries"));
        move || opened_as(&opened, &id?, &own, &root).ok()
    }

    /// What it has of these words, for a file: unlike with Sync there is no next time to go on.
    pub fn entries_for(&self, words: Vec<Entry>) -> impl FnOnce() -> HashMap<String, String> + Send + use<> {
        let open = self.card_dictionary();
        move || {
            let Some(it) = open() else { return HashMap::new() };
            words.into_iter().map(|e| (e.id.clone(), readest_core::anki::entry(&*it, &e.word, &e.lang))).collect()
        }
    }

    /// `audio`: what the reader said to that, if it was asked.
    pub fn sync_anki(&mut self, audio: Option<bool>, window: &mut Window, cx: &mut Context<Self>) {
        self.show_anki(None);
        let open = self.card_dictionary();
        self.at_anki(window, cx, move |a| {
            if audio == Some(false) {
                a.no_audio();
            }
            if audio.is_none() && a.asks_for_audio()? {
                return Ok(None);
            }
            a.sync(audio == Some(true), open().as_deref()).map(Some)
        }, |this, went, cx| match went {
            None => this.show_anki(Some(Panel::Audio)),
            Some(went) => {
                this.words_changed(cx);
                this.say(went.says(), false, cx);
            }
        });
    }

    pub fn import_anki(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.at_anki(window, cx, |a| a.decks(), |this, decks, cx| {
            let words = lock(&this.library).words.clone();
            let lang = usual_lang(lock(&words).all());
            match decks.iter().find(|d| d.name == DECK).or(decks.first()).map(|d| d.id) {
                Some(deck) => this.show_anki(Some(Panel::Import { decks, deck, lang })),
                None => this.say("No decks in AnkiDroid.", true, cx),
            }
        });
    }

    pub fn anki_profiles(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.at_anki(window, cx, |a| Ok((a.decks()?, a.kinds()?)), |this, (decks, mut kinds), _| {
            kinds.retain(|k| k.name != DECK);
            this.show_anki(Some(Panel::Profiles { decks, kinds, editing: None }));
        });
    }

    pub fn anki_dictionary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.may_use_anki(window, cx) {
            self.show_anki(Some(Panel::Dictionary));
        }
    }

    /// Goes back from a panel. False if there is none.
    pub fn leave_anki(&mut self) -> bool {
        let Some(panel) = self.vocabulary.as_mut().and_then(|v| v.anki.panel.as_mut()) else { return false };
        if let Panel::Profiles { editing, .. } = panel && editing.take().is_some() {
            return true;
        }
        self.show_anki(None);
        true
    }

    fn edit_profile(&mut self, id: String, cx: &mut Context<Self>) {
        let p = self.settings.anki_profiles.profiles.iter().find(|p| p.id == id).cloned().unwrap_or_default();
        let mut field = |hint: &'static str, text: String| cx.new(|cx| {
            let mut f = Field::new(hint, cx);
            f.set(text, cx);
            f
        });
        let (name, tags) = (field("Name", p.name), field("Separate tags with spaces", p.tags.join(" ")));
        let _typed = [&name, &tags].map(|f| cx.subscribe(f, |this, _, typed: &Typed, cx| {
            if let Typed::Escape = typed {
                this.leave_anki();
                return cx.notify();
            }
            let Some(Panel::Profiles { editing: Some(e), .. }) = this.vocabulary.as_ref().and_then(|v| v.anki.panel.as_ref()) else { return };
            let (id, name, tags) = (e.id.clone(), e.name.read(cx).text().trim().to_owned(), e.tags.read(cx).text().split_whitespace().map(str::to_owned).collect::<Vec<_>>());
            this.set(|s| if let Some(p) = s.anki_profiles.profiles.iter_mut().find(|p| p.id == id) {
                (p.name, p.tags) = (name, tags);
            });
            cx.notify();
        }));
        if let Some(Panel::Profiles { editing, .. }) = self.vocabulary.as_mut().and_then(|v| v.anki.panel.as_mut()) {
            *editing = Some(Editing { id, name, tags, _typed });
        }
        cx.notify();
    }

    /// A line with a value to choose.
    fn anki_line(&self, label: impl Into<SharedString>, id: String, now: &str, options: Options, cx: &mut Context<Self>, set: impl Fn(&mut Self, String, &mut Context<Self>) + Clone + 'static) -> Div {
        let label = label.into();
        div().w_full().min_h_10().flex().items_center().justify_between().gap_3().text_sm()
            .child(div().min_w_0().truncate().child(ui::said(label)))
            .child(div().max_w(gpui::relative(0.65)).child(self.value(true, format!("anki {id}"), now, options, cx, set)))
    }

    pub fn render_anki(&self, panel: &Panel, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let title = |text: &'static str| div().font_weight(FontWeight::MEDIUM).text_size(px(16.)).child(text);
        let quiet = |text: &'static str| div().text_xs().text_color(t.faint(0.6)).child(text);
        let ends = |all: Vec<AnyElement>| div().flex().justify_end().gap_2().children(all);
        let back = |label: &'static str, cx: &mut Context<Self>| ui::plate(label, gpui::transparent_black(), t.text, &t).h_8().px_3().on_click(cx.listener(|this, _, _, cx| {
            this.leave_anki();
            cx.notify();
        }));
        let main = |label: &'static str| ui::plate(label, t.text, t.base100, &t).h_8().px_3();
        let body = div().w_full().max_w(px(448.)).mx_auto().p_4().flex().flex_col().gap_3();
        let body = match panel {
            Panel::Audio => body.child(title("Add Audio to Anki Cards"))
                .child(div().text_sm().child("Each card can read its word aloud with your device's text-to-speech. Readest adds new fields to its note type and fills them on the cards you already have."))
                .child(quiet("Sync AnkiDroid with AnkiWeb before you continue. After this change, AnkiDroid's next sync asks to upload or download the whole collection: choose Upload."))
                .child(ends(vec![
                    ui::plate("Not now", gpui::transparent_black(), t.text, &t).h_8().px_3().on_click(cx.listener(|this, _, window, cx| this.sync_anki(Some(false), window, cx))).into_any_element(),
                    main("Add Audio").on_click(cx.listener(|this, _, window, cx| this.sync_anki(Some(true), window, cx))).into_any_element(),
                ])),
            Panel::Import { decks, deck, lang } => {
                let all = decks.iter().map(|d| (d.id.to_string().into(), d.name.clone().into())).collect();
                let mut langs: Options = readest_core::translate::LANGS.iter().map(|l| l.0.split('-').next().unwrap_or(l.0)).chain([&**lang]).map(|l| (l.to_lowercase().into(), crate::dialogs::language(l).into())).collect();
                langs.sort_by(|a, b| a.1.cmp(&b.1));
                langs.dedup();
                let (deck, lang) = (*deck, lang.clone());
                body.child(title("Import from Anki"))
                    .child(self.anki_line("Deck", "deck".into(), &deck.to_string(), all, cx, |this, v, _| if let Some(Panel::Import { deck, .. }) = this.vocabulary.as_mut().and_then(|v| v.anki.panel.as_mut()) { *deck = v.parse().unwrap_or(*deck) }))
                    .child(self.anki_line("Language", "language".into(), &lang, langs, cx, |this, v, _| if let Some(Panel::Import { lang, .. }) = this.vocabulary.as_mut().and_then(|v| v.anki.panel.as_mut()) { *lang = v }))
                    .child(quiet("New words come in as Learning. Words Anki counts as mature come in as Mastered."))
                    .child(ends(vec![back("Cancel", cx).into_any_element(), main("Import").on_click(cx.listener(move |this, _, window, cx| {
                        let lang = lang.clone();
                        this.at_anki(window, cx, move |a| a.take_deck(deck, &lang), |this, went, cx| {
                            this.show_anki(None);
                            this.words_changed(cx);
                            let mut says = format!("Imported {} new words", went.added);
                            for (n, text) in [(went.mastered, "now Mastered"), (went.skipped, "skipped")] {
                                if n > 0 {
                                    says += &format!(" · {n} {text}");
                                }
                            }
                            this.say(if went.cards { says } else { format!("{says} · Update AnkiDroid to bring back mastered words.") }, false, cx);
                        });
                    })).into_any_element()]))
            }
            Panel::Dictionary => {
                let mut all = self.card_dictionaries();
                all.insert(0, (SharedString::default(), "None".into()));
                let there = self.vocabulary.as_ref().is_some_and(|v| v.anki.there);
                let now = self.settings.dictionary_settings.anki_entry_provider_id.clone().filter(|id| all.iter().any(|a| a.0 == **id)).unwrap_or_default();
                body.child(title("Dictionary for Anki Cards"))
                    .child(div().text_sm().child(if there { "Sync with Anki puts this dictionary's entry on the back of each card, for up to 30 cards per Sync" } else { "Export to Anki puts this dictionary's entry on the back of each card" }))
                    .child(self.anki_line("Dictionary", "dictionary".into(), &now, all, cx, |this, v, _| this.set(|s| s.dictionary_settings.anki_entry_provider_id = Some(v).filter(|v| !v.is_empty()))))
                    .child(ends(vec![main("Done").on_click(cx.listener(|this, _, _, cx| {
                        this.leave_anki();
                        cx.notify();
                    })).into_any_element()]))
            }
            Panel::Profiles { decks, kinds, editing: Some(e) } => self.render_profile(body, decks, kinds, e, cx),
            Panel::Profiles { .. } => {
                let all = &self.settings.anki_profiles;
                let rows: Vec<_> = all.profiles.iter().map(|p| {
                    let id = p.id.clone();
                    let or = |a: &str, b: &'static str| if a.is_empty() { b.to_owned() } else { a.to_owned() };
                    div().id(SharedString::from(format!("profile {id}"))).role(gpui::Role::Button).aria_label(SharedString::from(p.name.clone())).w_full().px_3().py_2().rounded_lg().bg(t.base200).lined(&t).cursor_pointer().hover(move |s| s.bg(t.base300.opacity(0.6))).fades_in(t, 150.)
                        .child(div().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(ui::said(or(&p.name, "New Profile"))))
                        .child(div().truncate().text_xs().text_color(t.faint(0.6)).child(format!("{} · {}", or(&p.deck, "Readest Vocabulary, by Language"), or(&p.note_type, DECK))))
                        .on_click(cx.listener(move |this, _, _, cx| this.edit_profile(id.clone(), cx)))
                }).collect();
                let words = lock(&self.library).words.clone();
                let (mut langs, mut books): (Vec<String>, Vec<(String, String)>) = Default::default();
                for e in lock(&words).all().values().filter(|e| e.is_here()) {
                    if !langs.contains(&e.lang) {
                        langs.push(e.lang.clone());
                    }
                    for (hash, title) in e.occurrences.iter().filter_map(|o| Some((o.book_hash.as_ref()?, o.book_title.as_ref()?))) {
                        if !books.iter().any(|b| b.0 == *hash) {
                            books.push((hash.clone(), title.clone()));
                        }
                    }
                }
                books.sort_by(|a, b| a.1.cmp(&b.1));
                let choices = |none: &'static str| -> Options { std::iter::once((SharedString::default(), none.into())).chain(all.profiles.iter().map(|p| (p.id.clone().into(), p.name.clone().into()))).collect() };
                let give = |map: fn(&mut Profiles) -> &mut std::collections::BTreeMap<String, String>, of: String| move |this: &mut Self, v: String, _: &mut Context<Self>| {
                    let of = of.clone();
                    this.set(|s| {
                        let map = map(&mut s.anki_profiles);
                        if v.is_empty() { map.remove(&of); } else { map.insert(of, v); }
                    });
                };
                let uses = (!all.profiles.is_empty()).then(|| div().flex().flex_col().gap_1()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child("Languages"))
                    .children(langs.into_iter().map(|l| self.anki_line(crate::dialogs::language(&l), format!("of {l}"), all.languages.get(&l).map_or("", String::as_str), choices(DECK), cx, give(|p| &mut p.languages, l.clone()))))
                    .when(!books.is_empty(), |el| el.child(div().mt_2().text_sm().font_weight(FontWeight::MEDIUM).child("Books")))
                    .children(books.into_iter().map(|(hash, title)| self.anki_line(title, format!("of {hash}"), all.books.get(&hash).map_or("", String::as_str), choices("Language's Profile"), cx, give(|p| &mut p.books, hash.clone())))));
                body.child(title("Anki Card Profiles")).child(div().text_sm().child("Choose the deck, note type and fields Sync with Anki uses for a language or a book"))
                    .children(rows)
                    .child(div().flex().child(ui::plate("New Profile", t.base200, t.text, &t).h_8().px_3().on_click(cx.listener(|this, _, _, cx| {
                        let id = uuid::Uuid::new_v4().simple().to_string()[..12].to_owned();
                        let new = Profile { id: id.clone(), ..Profile::default() };
                        this.set(|s| s.anki_profiles.profiles.push(new));
                        this.edit_profile(id, cx);
                    }))))
                    .children(uses)
                    .child(ends(vec![main("Done").on_click(cx.listener(|this, _, _, cx| {
                        this.leave_anki();
                        cx.notify();
                    })).into_any_element()]))
            }
        };
        ui::scrolls(div().size_full(), div().id("anki").size_full().child(body)).into_any_element()
    }

    fn render_profile(&self, body: Div, decks: &[Deck], kinds: &[Kind], e: &Editing, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let Some(p) = self.settings.anki_profiles.profiles.iter().find(|p| p.id == e.id) else { return body };
        let kind = kinds.iter().find(|k| k.name == p.note_type);
        // One from a device whose collection has a kind that this one lacks still shows what it had.
        let fields: Vec<String> = kind.map_or_else(|| p.fields.keys().cloned().collect(), |k| k.fields.clone());
        let named = |none: &'static str, all: Vec<String>, now: &str| -> Options {
            let mut out: Options = vec![(SharedString::default(), none.into())];
            out.extend(all.into_iter().map(|n| (n.clone().into(), n.into())));
            if !out.iter().any(|o| o.0 == now) {
                out.push((now.to_owned().into(), now.to_owned().into()));
            }
            out
        };
        let change = |does: fn(&mut Profile, String), id: String| move |this: &mut Self, v: String, _: &mut Context<Self>| {
            let id = id.clone();
            this.set(|s| if let Some(p) = s.anki_profiles.profiles.iter_mut().find(|p| p.id == id) { does(p, v) });
        };
        let sources: Options = std::iter::once((SharedString::default(), "Empty".into())).chain(SOURCES.map(|(v, l)| (v.into(), l.into()))).collect();
        let lines: Vec<_> = fields.iter().map(|f| {
            let (id, field) = (p.id.clone(), f.clone());
            self.anki_line(f.clone(), format!("field {f}"), p.fields.get(f).map_or("", String::as_str), sources.clone(), cx, move |this, v, _| {
                let (id, field) = (id.clone(), field.clone());
                this.set(|s| if let Some(p) = s.anki_profiles.profiles.iter_mut().find(|p| p.id == id) {
                    if v.is_empty() { p.fields.remove(&field); } else { p.fields.insert(field, v); }
                });
            })
        }).collect();
        let has = |p: &Profile, source: &str| fields.iter().find(|f| p.fields.get(*f).is_some_and(|s| s == source)).cloned();
        // Those of one kind have to agree on where these are: by them its notes are read.
        let clash = self.settings.anki_profiles.profiles.iter().find(|o| o.id != p.id && !p.note_type.is_empty() && o.note_type == p.note_type && ["word", "hint", "entry"].iter().any(|s| has(o, s) != has(p, s))).map(|o| o.name.clone());
        let quiet = |text: SharedString| div().text_xs().text_color(t.faint(0.6)).child(text);
        let removed = p.id.clone();
        body.child(div().font_weight(FontWeight::MEDIUM).text_size(px(16.)).child("Edit Profile"))
            .child(self.labeled("Name", &e.name, false, cx))
            .child(self.anki_line("Deck", "profile deck".into(), &p.deck, named("Readest Vocabulary, by Language", decks.iter().map(|d| d.name.clone()).collect(), &p.deck), cx, change(|p, v| p.deck = v, p.id.clone())))
            .child(self.anki_line("Note Type", "profile kind".into(), &p.note_type, named(DECK, kinds.iter().map(|k| k.name.clone()).collect(), &p.note_type), cx, change(|p, v| (p.note_type, p.fields) = (v, Default::default()), p.id.clone())))
            .children(lines)
            .when(!p.note_type.is_empty() && has(p, "word").is_none(), |el| el.child(quiet("Choose a field for the word: Sync finds cards by it".into())))
            .children(clash.map(|name| quiet(format!("Word, Hint and Dictionary Entry must use the same fields as in “{name}”").into())))
            .when(p.fields.values().any(|v| v == "link"), |el| el.child(quiet("To open Link to Book from a card, turn on “Allow cards to launch other apps” in AnkiDroid’s Advanced settings".into())))
            .child(self.labeled("Tags", &e.tags, false, cx))
            .child(div().flex().justify_between()
                .child(ui::plate("Delete", gpui::transparent_black(), t.error(), &t).h_8().px_3().on_click(cx.listener(move |this, _, _, cx| {
                    let id = removed.clone();
                    this.set(|s| s.anki_profiles.remove(&id));
                    this.leave_anki();
                    cx.notify();
                })))
                .child(ui::plate("Done", t.text, t.base100, &t).h_8().px_3().on_click(cx.listener(|this, _, _, cx| {
                    this.leave_anki();
                    cx.notify();
                }))))
    }
}
