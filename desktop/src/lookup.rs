//! What is selected, looked up in dictionaries or translated: the popups over the page.

use crate::{
    glass::{Glassy, Kind},
    Menu, Pull, Readest,
    dialogs::Dialog,
    field::{Field, Typed},
    reader::picture,
    settings::{Options, Sub, Tab},
    theme::{self, Theme},
    ui::{self, Raised, icon},
};
use futures::{StreamExt, channel::mpsc};
use gpui::{AnyElement, Bounds, Context, Div, FontWeight, MouseButton, Pixels, Point, RenderImage, Role, ScrollHandle, Task, Window, div, img, point, prelude::*, px};
use readest_core::{
    dictionary::{self, CONTEXT, Dictionary, XRAY, Look, context::{self, Passage}},
    fonts,
    section::Rect,
    speech::{self, player},
    translate,
    vocabulary::{Occurrence, State},
    xray,
};
use std::{cell::Cell, collections::HashMap, rc::Rc, sync::{Arc, Mutex}};

/// Dictionaries stay open: some take a while to be.
pub type Opened = Arc<Mutex<HashMap<String, Arc<dyn Dictionary>>>>;

const WORDS: (f32, f32) = (480., 360.);
const TRANSLATION: (f32, f32) = (480., 265.);
/// So much room is left around a popup.
const ROOM: f32 = 10.;

pub enum Over {
    Words(Lookup),
    Translation(Translating),
    Proof(crate::proofread::Proofing),
}

/// An entry, painted.
struct Shown {
    parts: Vec<Arc<RenderImage>>,
    height: f32,
    fold: f32,
    links: Vec<(Rect, String)>,
    /// The recordings that go with it.
    files: readest_core::sheet::Files,
    source: String,
    neighbors: [Option<String>; 2],
}

impl Shown {
    /// Its recordings, in their order.
    fn sounds(&self) -> Option<(readest_core::sheet::Files, Vec<String>)> {
        let names: Vec<_> = self.links.iter().filter_map(|l| l.1.strip_prefix("sound://")).map(|n| n.trim().to_owned()).collect();
        (!names.is_empty()).then(|| (self.files.clone(), names))
    }
}

enum Card {
    Loading,
    Found(Shown),
    /// Nothing, or no answer: it isn't shown.
    Nothing,
}

pub struct Lookup {
    /// The word, and those come to from it.
    words: Vec<String>,
    lang: String,
    at: Vec<Rect>,
    asked_of: (Option<&'static str>, Passage),
    cards: Vec<(String, Card)>,
    similar: Vec<String>,
    /// Which of them the reader opened or folded.
    toggled: HashMap<String, bool>,
    scroll: ScrollHandle,
    /// Where it was moved to, or made as large.
    place: Option<Rect>,
    is: Rc<Cell<Bounds<Pixels>>>,
    /// What was selected stays so when this closes.
    pub hands_back: bool,
    /// The word is being said.
    speaks: Option<player::Preview>,
    /// The recording that came with an entry.
    plays: Option<player::Preview>,
    /// The language that the vocabulary has the word in; and the sentence it is looked up in, where that isn't kept.
    filed: Option<(String, Option<Occurrence>)>,
    /// What the reader wants to be told of a word that is learned: for which one that is.
    hint: Option<(String, gpui::Entity<Field>, gpui::Subscription)>,
    look: Look,
    _task: Task<()>,
}

pub struct Translating {
    text: String,
    at: Vec<Rect>,
    /// None while it is asked for.
    found: Option<Result<String, String>>,
    _task: Task<()>,
}

/// A dictionary, opened when it is first asked.
pub fn opened_as(opened: &Opened, id: &str, own: &[dictionary::Imported], root: &std::path::Path) -> Result<Arc<dyn Dictionary>, String> {
    let all = || opened.lock().unwrap_or_else(|e| e.into_inner());
    let known = all().get(id).cloned();
    if let Some(it) = known {
        return Ok(it);
    }
    let it: Arc<dyn Dictionary> = dictionary::open(id, own, root)?.into();
    all().insert(id.to_owned(), it.clone());
    Ok(it)
}

fn painted(entry: dictionary::Entry, look: &Look) -> Shown {
    let sheet = entry.sheet(look, &fonts::of(&readest_core::library::Settings::default()));
    Shown { height: sheet.height, fold: sheet.fold, links: sheet.links, files: entry.files, parts: sheet.parts.into_iter().map(picture).collect(), source: entry.source, neighbors: [None, None] }
}

fn adjacent(word: &str, words: &[String]) -> [Option<String>; 2] {
    let key = word.to_lowercase();
    let Some(i) = words.iter().position(|w| w.to_lowercase() == key) else { return [None, None] };
    [i.checked_sub(1).map(|j| words[j].clone()), words[i..].iter().find(|w| w.to_lowercase() != key).cloned()]
}

#[test]
fn adjacent_entries_skip_homographs_and_stop_at_the_ends() {
    let words = ["paint", "Polish", "polish", "polish", "post"].map(str::to_owned);
    assert_eq!(adjacent("polish", &words), [Some("paint".into()), Some("post".into())]);
    assert_eq!(adjacent("paint", &words)[0], None);
    assert_eq!(adjacent("post", &words)[1], None);
}

fn xray_entry(all: &xray::XRay, one: &xray::Entity) -> dictionary::Entry {
    dictionary::Entry { html: xray::entry(all, one, crate::words::said), source: "X-Ray".into(), files: Arc::new(|_| None) }
}

/// Where a popup of this size goes for a selection: its corner, whether it is above, and where its triangle is.
pub fn beside(at: &[Rect], (width, height): (f32, f32), page: (f32, f32)) -> Option<(f32, f32, bool, f32)> {
    let (first, last) = (at.first()?, at.last()?);
    let (above, below) = (first.y - 12., last.y + last.height + 6.);
    let up = above > page.1 - below;
    let anchor = if up { first } else { last };
    let middle = (anchor.x + anchor.width / 2.).clamp(16., (page.0 - 16.).max(16.));
    let left = (middle - width / 2.).clamp(ROOM, (page.0 - width - ROOM).max(ROOM));
    let top = if up { above - height } else { (below + 6.).min(page.1 - height - ROOM) };
    Some((left, top.max(ROOM), up, middle))
}

impl Readest {
    /// What the tools are for: the text and where it is.
    pub fn chosen_text(&mut self) -> Option<(String, Vec<Rect>)> {
        let r = self.reader.as_ref()?;
        let (text, at) = r.shown().map(|h| (h.text.clone(), h.rects.clone())).or(r.selection.as_ref().map(|s| (s.text.clone(), s.rects.clone())))?;
        (!text.trim().is_empty()).then_some((text, at))
    }

    /// In all dictionaries that are on, or in this one alone.
    pub fn look_up_selection(&mut self, only: Option<&'static str>, window: &mut Window, cx: &mut Context<Self>) {
        let Some((text, at)) = self.chosen_text() else { return };
        if only == Some(XRAY) && self.xray_docks() {
            if let Some(r) = &mut self.reader {
                r.close_popups();
            }
            return self.dock_xray(text.trim().to_owned(), cx);
        }
        if only.is_none() && cfg!(any(target_os = "android", target_os = "macos")) && self.settings.dictionary_settings.is_on(dictionary::SYSTEM) {
            let text = text.replace('\u{ad}', "");
            let text = text.trim();
            if cfg!(target_os = "macos") {
                cx.open_url(&format!("dict://{}", readest_core::web::encoded(text)));
            } else if crate::device::ask("define", text).starts_with('!') {
                self.say("No dictionary app found", true, cx);
            }
            return;
        }
        let Some(r) = &self.reader else { return };
        let lang = r.languages.first().cloned().unwrap_or_default();
        let (before, after) = r.selection.as_ref().map(|s| s.around.clone()).unwrap_or_default();
        let into = Some(self.settings.translate_target_lang.clone()).filter(|l| !l.is_empty()).unwrap_or_else(crate::words::own_lang);
        let passage = Passage { text: text.trim().into(), before: before.trim().into(), after: after.trim().into(), lang: lang.clone(), into, title: r.book.title.clone(), author: r.book.author.clone() };
        // With its sentence it is kept, unless that is turned off and the word isn't one that is learned.
        let kept = self.settings.dictionary_settings.save_lookups_to_vocabulary;
        let filed = self.word_here().filter(|_| only != Some(XRAY)).map(|(word, lang, at)| {
            self.keep_word(&word, &lang, &at, kept, cx);
            (lang, Some(at).filter(|_| !kept))
        });
        self.look_up(vec![text.trim().to_owned()], lang, at, (only, passage), filed, window, cx);
        self.word_hint(window, cx);
    }

    /// A word of the vocabulary once more: it was found in no passage now.
    pub fn look_up_again(&mut self, word: String, lang: &str, window: &mut Window, cx: &mut Context<Self>) {
        let tongue = if lang == "und" { String::new() } else { lang.to_owned() };
        let into = Some(self.settings.translate_target_lang.clone()).filter(|l| !l.is_empty()).unwrap_or_else(crate::words::own_lang);
        let passage = Passage { text: word.clone(), before: String::new(), after: String::new(), lang: tongue.clone(), into, title: String::new(), author: String::new() };
        self.look_up(vec![word], tongue, Vec::new(), (None, passage), Some((lang.to_owned(), None)), window, cx);
        self.word_hint(window, cx);
    }

    /// There is a field for a hint while a word that is learned is looked up. What is typed there is kept at once.
    pub fn word_hint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Over::Words(l)) = self.over() else { return };
        let (Some(word), Some(lang)) = (l.words.last().cloned(), l.filed.as_ref().map(|f| f.0.clone())) else { return };
        let words = readest_core::library::lock(&self.library).words.clone();
        let (state, was) = readest_core::library::lock(&words).state(&word, &lang);
        let same = l.hint.as_ref().is_some_and(|h| h.0 == word);
        let hint = match state {
            State::Learning if same => return,
            State::Learning => {
                let field = cx.new(|cx| {
                    let mut field = Field::new("Short hint shown above the word", cx);
                    field.set(was.unwrap_or_default(), cx);
                    field
                });
                let of = word.clone();
                let typed = cx.subscribe_in(&field, window, move |this, field, typed: &Typed, window, cx| match typed {
                    Typed::Changed => {
                        let text: String = field.read(cx).text().chars().take(80).collect();
                        readest_core::library::lock(&words).edit(&of, &lang, |e| e.hint = Some(text));
                        this.words_changed(cx);
                    }
                    _ => this.focus.focus(window, cx),
                });
                Some((word, field, typed))
            }
            _ => None,
        };
        if let Some(Over::Words(l)) = self.over_mut() {
            l.hint = hint;
        }
        cx.notify();
    }

    /// What a hint for a word may say, by the first of the reader's dictionaries that knows it.
    pub fn hint_of(&self, word: String, lang: String) -> impl Future<Output = Option<String>> + use<> {
        let (all, own) = (&self.settings.dictionary_settings, self.settings.custom_dictionaries.clone());
        let there = |id: &&String| all.is_on(id) && !id.starts_with("web:") && **id != *CONTEXT && **id != *XRAY && (id.starts_with("builtin:") || own.iter().any(|d| d.id == **id && d.deleted_at.is_none() && !d.unsupported && !d.unavailable));
        let asked: Vec<String> = all.provider_order.iter().filter(there).cloned().collect();
        let (opened, root) = (self.dictionaries.clone(), readest_core::library::lock(&self.library).dir().join("Dictionaries"));
        let found = crate::integrations::apart(move || {
            asked.iter().find_map(|id| {
                let it = opened_as(&opened, id, &own, &root).ok()?;
                let entry = dictionary::candidates(&word, &lang).iter().find_map(|form| it.look_up(form, &lang).ok().flatten())?;
                Some(dictionary::hint::hint(id, &entry, &word)).filter(|h| !h.is_empty())
            })
        });
        async move { found.await.ok().flatten() }
    }

    /// Shows what is selected as a code to be photographed.
    pub fn show_code(&mut self, cx: &mut Context<Self>) {
        let Some((text, _)) = self.chosen_text() else { return };
        let Ok(code) = qrcodegen::QrCode::encode_text(&text, qrcodegen::QrCodeEcc::Low) else {
            return self.say("Select a shorter passage to share as a QR code.", true, cx);
        };
        // With the quiet edge that it needs, and as large as it is shown.
        let all = code.size() + 8;
        let step = (800 / all).max(1);
        let picture = image::RgbaImage::from_fn((all * step) as u32, (all * step) as u32, |x, y| {
            let dark = code.get_module(x as i32 / step - 4, y as i32 / step - 4);
            image::Rgba(if dark { [0, 0, 0, 255] } else { [255; 4] })
        });
        if let Some(r) = &mut self.reader {
            r.close_popups();
        }
        self.dialog = Some(Dialog::Code(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(picture)]))));
        cx.notify();
    }

    fn look_up(&mut self, words: Vec<String>, lang: String, at: Vec<Rect>, (only, passage): (Option<&'static str>, Passage), filed: Option<(String, Option<Occurrence>)>, window: &mut Window, cx: &mut Context<Self>) {
        // Over the vocabulary it stays there, also with a book behind it.
        let again = matches!(self.dialog, Some(Dialog::Vocabulary));
        let docks = self.docks() && !again;
        if docks && let Some(r) = &mut self.reader {
            r.close_popups();
        }
        let (t, all) = (self.theme, &self.settings.dictionary_settings);
        let own = self.settings.custom_dictionaries.clone();
        let there = |id: &String| all.is_on(id) && !id.starts_with("web:") && (id.starts_with("builtin:") || own.iter().any(|d| d.id == *id && d.deleted_at.is_none() && !d.unsupported && !d.unavailable));
        let known = |id: &String| !id.starts_with("builtin:") || [dictionary::WIKTIONARY, dictionary::WIKIPEDIA].contains(&&**id) || **id == *CONTEXT && !self.ais().is_empty() || **id == *XRAY && !self.ais().is_empty() && self.reader.is_some();
        let asked: Vec<String> = match only {
            Some(only) => vec![only.to_owned()],
            None => all.provider_order.iter().filter(|id| there(id) && known(id)).cloned().collect(),
        };
        let prompt = match all.context_prompt_id.as_deref() {
            Some("custom") => all.context_system_prompt.clone(),
            id => self.settings.translation_prompts.iter().find(|p| Some(&*p.id) == id).map(|p| p.system_prompt.clone()),
        };
        let ai = self.dictionary_ai().and_then(|id| self.settings.ais().find(|s| s.id == *id).cloned());
        let most = all.context_max_output_tokens;
        let free = WORDS.0.min(self.reader.as_ref().map_or(WORDS.0, |r| r.style.width - 2. * ROOM));
        let (place, wide) = match self.over() {
            _ if docks => (None, self.notebook_width(window)),
            // On a sheet, in a box, or where the reader left the last one.
            _ if self.slim => (None, f32::from(self.room.width) + 2.),
            _ if again => (None, self.word_box() + 2.),
            Some(Over::Words(l)) => (l.place, l.place.map_or(free, |p| p.width)),
            _ => (None, free),
        };
        let look = Look { width: wide - 34., scale: window.scale_factor(), dark: t.dark, text: crate::color::hex(theme::number(t.text)), primary: crate::color::hex(theme::number(t.primary)), size: all.font_scale };
        let root = readest_core::library::lock(&self.library).dir().join("Dictionaries");
        let (sender, mut found) = mpsc::unbounded();
        let known = self.reader.as_ref().and_then(|r| r.xray.all.clone());
        for id in asked.clone() {
            let (own, root, opened, look, sender) = (own.clone(), root.clone(), self.dictionaries.clone(), look.clone(), sender.clone());
            let (word, lang) = (words.last().map_or(String::new(), |w| w.replace('\u{ad}', "")), lang.clone());
            let (cloud, passage, prompt, ai, known) = (self.sync.cloud.clone(), passage.clone(), prompt.clone(), ai.clone(), known.clone());
            std::thread::spawn(move || {
                let shown = |entry| painted(entry, &look);
                let mut similar = Vec::new();
                let mut find = || -> Result<Option<Shown>, String> {
                    if id == CONTEXT {
                        // What goes wrong is said there: it is asked for, and has its price.
                        let entry = context::explain(&cloud, ai.as_ref(), &passage, prompt.as_deref(), most).unwrap_or_else(|e| dictionary::Entry::says(&format!("Context Dictionary failed: {e}")));
                        return Ok(Some(shown(entry)));
                    }
                    if id == XRAY {
                        return Ok(known.as_ref().and_then(|x| Some(xray_entry(x, x.find(&word)?))).map(shown));
                    }
                    let it = opened_as(&opened, &id, &own, &root)?;
                    for form in dictionary::candidates(&word, &lang) {
                        if let Some(entry) = it.look_up(&form, &lang)? {
                            let mut card = shown(entry);
                            card.neighbors = adjacent(&form, &it.nearby(&form, 12));
                            return Ok(Some(card));
                        }
                    }
                    if !id.starts_with("builtin:") && word.chars().count() <= 64 {
                        similar = dictionary::closest(&word, it.nearby(&word, 500));
                    }
                    Ok(None)
                };
                let card = match find() {
                    Ok(Some(shown)) => Card::Found(shown),
                    Ok(None) => Card::Nothing,
                    Err(e) => {
                        eprintln!("{id}: {e}");
                        Card::Nothing
                    }
                };
                let _ = sender.unbounded_send((id, card, similar));
            });
        }
        // Of several only the first says it by itself.
        let plays = all.auto_play_pronunciation.then(|| asked.iter().find(|id| own.iter().any(|d| d.id == **id && d.kind == "mdict")).cloned()).flatten();
        let task = cx.spawn(async move |this, cx| {
            while let Some((id, card, similar)) = found.next().await {
                let told = this.update(cx, |this, cx| {
                    if let Some(Over::Words(l)) = this.over_mut()
                        && let Some(c) = l.cards.iter_mut().find(|c| c.0 == id)
                    {
                        let sounds = match &card { Card::Found(s) if plays.as_deref() == Some(&*id) => s.sounds(), _ => None };
                        c.1 = card;
                        if !similar.is_empty() {
                            let word = l.words.last().map_or(String::new(), |w| w.replace('\u{ad}', ""));
                            l.similar = dictionary::closest(&word, std::mem::take(&mut l.similar).into_iter().chain(similar));
                        }
                        l.plays = sounds.map(|(files, names)| player::recorded(files, names, player::device(), |_| ()));
                    }
                    cx.notify();
                });
                if told.is_err() {
                    break;
                }
            }
        });
        let cards = asked.into_iter().map(|id| (id, Card::Loading)).collect();
        let hands_back = matches!(self.over(), Some(Over::Words(l)) if l.hands_back);
        let it = Some(Over::Words(Lookup { words, lang, at, asked_of: (only, passage), cards, similar: Vec::new(), toggled: HashMap::new(), scroll: ScrollHandle::new(), place, is: Rc::default(), speaks: None, plays: None, hands_back, filed, hint: None, look, _task: task }));
        if again && let Some(v) = &mut self.vocabulary {
            v.over = it;
        } else if let Some(r) = &mut self.reader {
            if docks { r.notebook.looked_up = it } else { r.over = it }
        }
        cx.notify();
    }

    /// Moves what is looked up from its popup to the panel, which stays open then. The word goes back to the toolbar, if it may.
    fn pin_word(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Over::Words(l)) = self.reader.as_mut().and_then(|r| r.over.take()) else { return };
        let word = l.words.last().cloned().unwrap_or_default();
        self.set(|s| s.is_notebook_pinned = true);
        if l.asked_of.0 == Some(XRAY) {
            self.show_notebook(crate::xray::TAB, cx);
            return self.dock_xray(word, cx);
        }
        self.show_notebook("dictionary", cx);
        // One that a link led to was in no passage.
        let (first, of) = (l.words.len() == 1, l.asked_of);
        let passage = if first { of.1 } else { Passage { text: word.clone(), before: String::new(), after: String::new(), ..of.1 } };
        self.look_up(vec![word], l.lang, l.at, (of.0, passage), l.filed.map(|(lang, at)| (lang, at.filter(|_| first))), window, cx);
    }

    fn over(&self) -> Option<&Over> {
        if let Some(over) = self.vocabulary.as_ref().and_then(|v| v.over.as_ref()) {
            return Some(over);
        }
        let r = self.reader.as_ref()?;
        if self.docks() && r.over.is_none() { r.notebook.looked_up.as_ref() } else { r.over.as_ref() }
    }

    fn over_mut(&mut self) -> Option<&mut Over> {
        let docks = self.docks();
        if self.vocabulary.as_ref().is_some_and(|v| v.over.is_some()) {
            return self.vocabulary.as_mut()?.over.as_mut();
        }
        let r = self.reader.as_mut()?;
        if docks && r.over.is_none() { r.notebook.looked_up.as_mut() } else { r.over.as_mut() }
    }

    /// Goes on to a word an entry links to, or back to the one before.
    fn next_word(&mut self, to: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Over::Words(l)) = self.over() else { return };
        let (mut words, lang, at, of) = (l.words.clone(), l.lang.clone(), l.at.clone(), l.asked_of.clone());
        let filed = l.filed.clone();
        match to.map(|w| w.trim().to_owned()) {
            Some(word) if word.is_empty() || words.last() == Some(&word) => return,
            Some(word) => words.push(word),
            None => drop(words.pop()),
        }
        // One that is come to by a link is in no passage.
        let passage = if words.len() == 1 { of.1 } else { Passage { text: words.last().cloned().unwrap_or_default(), before: String::new(), after: String::new(), ..of.1 } };
        self.look_up(words, lang, at, (of.0, passage), filed, window, cx);
        self.word_hint(window, cx);
    }

    fn follow(&mut self, link: &str, files: &readest_core::sheet::Files, window: &mut Window, cx: &mut Context<Self>) {
        let word = |w: &str| Some(percent_decode(w.split('#').next().unwrap_or_default()).replace('_', " "));
        if let Some(place) = link.strip_prefix(xray::TO_PLACE) {
            self.go_to_quote(percent_decode(place), cx);
        } else if let Some(name) = link.strip_prefix(xray::TO_ENTRY).map(percent_decode) {
            // It takes the entry's place.
            let all = self.reader.as_ref().and_then(|r| r.xray.all.clone());
            if let (Some(all), Some(Over::Words(l))) = (all, self.over_mut())
                && let (Some(one), Some(card)) = (all.find(&name), l.cards.iter_mut().find(|c| c.0 == XRAY)) {
                card.1 = Card::Found(painted(xray_entry(&all, one), &l.look));
            }
            cx.notify();
        } else if link.starts_with("http://") || link.starts_with("https://") {
            cx.open_url(link);
        } else if let Some(name) = link.get(..8).filter(|l| l.eq_ignore_ascii_case("sound://")).map(|_| link[8..].trim().to_owned()) {
            if name.to_lowercase().ends_with(".spx") {
                return self.say("This audio can't play here — the dictionary uses an outdated format. Try one with Opus, MP3, or WAV audio.", true, cx);
            }
            if let Some(Over::Words(l)) = self.over_mut() {
                l.plays = Some(player::recorded(files.clone(), vec![name], player::device(), |_| ()));
            }
        } else if let Some(to) = link.strip_prefix("/wiki/").or(link.strip_prefix("entry://")).or(link.strip_prefix("bword://")) {
            self.next_word(word(to), window, cx);
        }
    }

    fn say_word(&mut self, cx: &mut Context<Self>) {
        let cloud = self.sync.cloud.clone();
        let preferred = self.settings.tts_preferred_voices.clone();
        let Some(Over::Words(l)) = self.over_mut() else { return };
        if l.speaks.take().is_some() {
            return cx.notify();
        }
        let lang = if l.lang.is_empty() { "en".to_owned() } else { l.lang.clone() };
        // An online one, or else the phone's own.
        let online = |v: &&String| speech::find(v).is_some_and(|v| v.own.is_none());
        let voice = speech::voice_for(&lang, preferred.get(lang.split('-').next().unwrap_or(&lang)).filter(online).map(|v| &**v), true).to_owned();
        let (sender, mut told) = mpsc::unbounded();
        let say = crate::device::with_own_voices(Arc::new(move |text, lang, voice| cloud.say(text, lang, voice)));
        let say: speech::Say = Arc::new(move |text, lang, voice| {
            say(text, lang, voice).or_else(|e| match speech::voice_for(lang, None, false) {
                own if speech::find(own).is_some_and(|v| v.is_phones()) => say(text, lang, own),
                _ => Err(e),
            })
        });
        let word = l.words.last().map_or(String::new(), |w| w.replace('\u{ad}', ""));
        l.speaks = Some(player::preview(say, player::device(), word, lang, voice, move |t| drop(sender.unbounded_send(t))));
        cx.spawn(async move |this, cx| {
            while let Some(told) = told.next().await {
                if told == Ok(true) {
                    continue;
                }
                let _ = this.update(cx, |this, cx| {
                    if let Some(Over::Words(l)) = this.over_mut() {
                        l.speaks = None;
                    }
                    if let Err(e) = told {
                        this.say(e, true, cx);
                    }
                    cx.notify();
                });
                break;
            }
        })
        .detach();
        cx.notify();
    }

    pub fn translate_selection(&mut self, cx: &mut Context<Self>) {
        let Some((text, at)) = self.chosen_text() else { return };
        self.translate(text, at, cx);
    }

    /// The language the open book can be read beside, if it can: not a PDF, nor a book that is in it.
    pub fn translates_to(&self) -> Option<String> {
        let r = self.reader.as_ref().filter(|r| !r.fixed)?;
        let said = readest_core::edits::all_of(r.book.meta("language"));
        translate::target(&self.settings.translation_target_lang, if said.is_empty() { &r.languages } else { &said }, &crate::words::own_lang())
    }

    /// Turns the translation beside the text on or off. Not there for a book that has none, as in Readest.
    pub fn translate_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (t, on, can) = (self.theme, self.settings.translation_enabled, self.translates_to().is_some());
        if !can && !on {
            return None;
        }
        let label = match (can, on) { (false, _) => "Translation Disabled", (_, true) => "Disable Translation", _ => "Enable Translation" };
        let looks = Theme { text: if on { t.blue() } else { t.text }, ..t };
        Some(ui::button("RiTranslate2", 18., label, &looks).occlude().on_click(cx.listener(move |this, _, _, cx| {
            this.set(|s| s.translation_enabled = !on);
            if let Some(r) = this.reader.as_mut().filter(|_| crate::phone()) {
                r.bars = false;
            }
            cx.notify();
        })).into_any_element())
    }

    /// Who translates, by the setting that says which service does; and what to say where that fails.
    fn translating(&self, provider: &str) -> impl Fn(&[String], &str, &str) -> Result<Vec<String>, String> + Send + 'static {
        use readest_core::{cloud::Error, services::About};
        let (cloud, own, prompt) = (self.sync.cloud.clone(), self.own_translator(provider), self.settings.prompt().to_owned());
        let about = self.reader.as_ref().map(|r| About { title: r.book.title.clone(), author: r.book.author.clone() }).unwrap_or_default();
        move |texts, from, to| {
            let said = match &own {
                Some(own) => own.translate(texts, from, to, &prompt, &about).map_err(Error::Other),
                None => cloud.translate(texts, from, to),
            };
            said.map_err(|e| match e {
                Error::SignedOut => "Unable to fetch the translation. Please log in first and try again.".to_owned(),
                e => format!("Unable to fetch the translation. Try again later.\n{e}"),
            })
        }
    }

    /// Has paragraphs of the open book translated, which its thread then puts under them.
    pub fn translate_page(&mut self, texts: Vec<String>, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        let s = &r.style.settings;
        let (translate, asks, to, kept) = (self.translating(&s.translation_provider), r.asks.clone(), s.translation_target_lang.clone(), s.translated_in());
        self.hint("Translating...", cx);
        let work = cx.background_spawn(async move {
            use readest_core::{bilingual, reader::Ask};
            // More would be too much for the server at once.
            let mut trouble = None;
            for some in texts.chunks(20) {
                let asked: Vec<String> = some.iter().map(|t| translate::given(t).to_owned()).collect();
                let said = if trouble.is_none() { translate(&asked, "AUTO", &to) } else { Err(String::new()) };
                let done = said.is_ok();
                match said {
                    Ok(said) => bilingual::learn(&kept, some.iter().cloned().zip(said.iter().map(|t| translate::polished(t, &to))).collect()),
                    Err(e) => drop(trouble.get_or_insert(e)),
                }
                let _ = asks.send(Ask::Translated(some.to_vec(), done));
            }
            trouble
        });
        cx.spawn(async move |this, cx| {
            let trouble = work.await;
            let _ = this.update(cx, |this, cx| {
                let Some(r) = &mut this.reader else { return };
                let before = std::mem::replace(&mut r.untranslated, trouble.clone());
                if let Some(e) = trouble.filter(|e| before.as_ref() != Some(e)) {
                    this.say(e, true, cx);
                }
            });
        })
        .detach();
    }

    fn translate(&mut self, text: String, at: Vec<Rect>, cx: &mut Context<Self>) {
        let (translate, from, to) = (self.translating(&self.settings.translate_provider), self.settings.translate_source_lang.clone(), self.settings.translate_target_lang.clone());
        let to = if to.is_empty() { crate::words::own_lang() } else { to };
        // As Readest: on one line.
        let asked = text.replace('\n', "").trim().to_owned();
        let work = cx.background_spawn(async move {
            translate(&[asked], &from, &to).map(|mut t| t.pop().unwrap_or_default())
        });
        let task = cx.spawn(async move |this, cx| {
            let found = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(Over::Translation(t)) = this.over_mut() {
                    t.found = Some(found);
                }
                cx.notify();
            });
        });
        if let Some(r) = &mut self.reader {
            r.over = Some(Over::Translation(Translating { text, at, found: None, _task: task }));
        }
        cx.notify();
    }

    /// A popup is moved by its title, or made larger by its corner. `from` is where the pointer was, and the popup.
    pub fn pull_popup(&mut self, grip: bool, from: (Point<Pixels>, Rect), to: Point<Pixels>) {
        let Some(r) = &mut self.reader else { return };
        let page = (r.style.width, r.style.height);
        let (dx, dy, start) = (f32::from(to.x - from.0.x), f32::from(to.y - from.0.y), from.1);
        let Some(Over::Words(l)) = &mut r.over else { return };
        if grip {
            let width = (start.width + dx).clamp(WORDS.0.min(start.width), (page.0 - 2. * ROOM).max(WORDS.0));
            let height = (start.height + dy).clamp(WORDS.1.min(start.height), (page.1 - 2. * ROOM).max(WORDS.1));
            let place = |at: f32, long: f32, all: f32| at.clamp(ROOM, (all - ROOM - long).max(ROOM));
            l.place = Some(Rect { x: place(start.x, width, page.0), y: place(start.y, height, page.1), width, height });
        } else if l.place.is_some() || dx.hypot(dy) >= 4. {
            let place = |at: f32, long: f32, all: f32| at.clamp(ROOM, (all - ROOM - long).max(ROOM));
            l.place = Some(Rect { x: place(start.x + dx, start.width, page.0), y: place(start.y + dy, start.height, page.1), ..start });
        }
    }

    /// It is as large as it will be: what is in it is laid out for that.
    pub fn popup_pulled(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Over::Words(l)) = self.over() else { return };
        if l.place.is_some_and(|p| f32::from(l.is.get().size.width) != p.width || p.width != WORDS.0) {
            let (words, lang, at, of, filed) = (l.words.clone(), l.lang.clone(), l.at.clone(), l.asked_of.clone(), l.filed.clone());
            self.look_up(words, lang, at, of, filed, window, cx);
            self.word_hint(window, cx);
        }
    }

    pub fn render_over(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = self.reader.as_ref()?;
        match r.over.as_ref()? {
            // In a narrow window it is a sheet (`render_popup_sheet`).
            Over::Words(_) if self.slim => None,
            Over::Words(l) => self.render_lookup(l, (r.style.width, r.style.height), window, cx),
            Over::Translation(t) => self.render_translation(t, (r.style.width, r.style.height), cx),
            Over::Proof(p) => self.render_proof(p, (r.style.width, r.style.height), cx),
        }
    }

    fn render_lookup(&self, l: &Lookup, page: (f32, f32), window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let fit = (WORDS.0.min(page.0 - 2. * ROOM), WORDS.1.min(page.1 - 2. * ROOM));
        let (left, top, up, middle) = beside(&l.at, fit, page)?;
        let is = l.place.unwrap_or(Rect { x: left, y: top, width: fit.0, height: fit.1 });
        let (title, body) = self.lookup_parts(l, Some(is), true, window, cx);
        let grip = div().id("grip").absolute().bottom_0().right_0().size_5().cursor(gpui::CursorStyle::ResizeUpLeftDownRight).on_mouse_down(MouseButton::Left, pulls(true, is, cx)).child(lines_of_grip(t.faint(0.4))).child(ui::finger());
        let hidden = is.y < 0. || l.place.is_some() || (if up { l.at[0].y - 12. < is.y + is.height - 1. } else { l.at[l.at.len() - 1].y + l.at[l.at.len() - 1].height + 12. > is.y + 1. });
        let area = l.is.clone();
        let popup = frame(&t).left(px(is.x)).top(px(is.y)).w(px(is.width)).h(px(is.height)).pt_2().flex().flex_col()
            .child(gpui::canvas(move |b, _, _| area.set(b), |_, _, _, _| ()).absolute().inset_0())
            .child(title).child(div().flex_1().min_h_0().pb_5().child(body)).child(grip);
        Some(self.with_triangle(popup, up, middle, &is, hidden))
    }

    /// In the panel beside the page.
    pub fn render_lookup_docked(&self, l: &Lookup, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (title, body) = self.lookup_parts(l, None, false, window, cx);
        div().size_full().pt_2().flex().flex_col().child(title).child(div().flex_1().min_h_0().child(body))
    }

    /// On a sheet, close to its handle.
    pub fn render_lookup_sheet(&self, l: &Lookup, manages: bool, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (title, body) = self.lookup_parts(l, None, manages, window, cx);
        div().mt(px(-8.)).flex_1().min_h_0().flex().flex_col().child(title).child(div().flex_1().min_h_0().child(body))
    }

    /// The word with its buttons, and what was found. A popup is moved by the first.
    fn lookup_parts(&self, l: &Lookup, is: Option<Rect>, manages: bool, window: &mut Window, cx: &mut Context<Self>) -> (Div, AnyElement) {
        let t = self.theme;
        let small = |name: &'static str, icon_size: f32, label: &'static str| ui::button(name, icon_size, label, &t).size_6().rounded_md();
        let slot = || div().size_8().flex().items_center().justify_center();
        let title = div().id("title").h_8().flex_none().map(|el| if self.slim { el.px(px(22.)).text_size(px(16.)) } else { el.px_2() }).flex().items_center().justify_between()
            .when_some(is, |el, is| el.relative().cursor(gpui::CursorStyle::OpenHand).child(ui::finger()).on_mouse_down(MouseButton::Left, pulls(false, is, cx)))
            .child(slot().when(l.words.len() > 1, |el| el.child(ui::button("MdArrowBack", ui::exact(20.), "Back", &t).on_click(cx.listener(|this, _, window, cx| this.next_word(None, window, cx))))))
            .child(div().min_w_0().flex_1().flex().items_center().justify_center().gap_1()
                .child(small("MdVolumeUp", ui::exact(18.), "Speak").flex().when(l.speaks.is_none(), |el| el.opacity(0.6)).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(|this, _, _, cx| this.say_word(cx))))
                .child(div().min_w_0().truncate().font_weight(FontWeight::BOLD).child(l.words.last().cloned().unwrap_or_default().replace('\n', " "))))
            .children((is.is_some() && !self.slim && self.reader.is_some() && self.vocabulary.is_none()).then(|| slot().child(small("MdOutlinePushPin", ui::exact(16.), "Pin to Notebook").opacity(0.6).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(|this, _, window, cx| this.pin_word(window, cx))))))
            .child(slot().when(manages, |el| el.child(small("MdSettings", ui::exact(16.), "Manage Dictionaries").opacity(0.6).on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()).on_click(cx.listener(|this, _, _, cx| {
                if let Some(r) = &mut this.reader {
                    r.close_popups();
                }
                (this.tab, this.sub) = (Tab::Language, Some(Sub::Dictionaries(Editing::No)));
                this.dialog = Some(Dialog::Settings(Tab::Language));
                cx.notify();
            })))));
        let over = |title: &'static str| div().mb_2().text_size(px(12.)).font_weight(FontWeight::MEDIUM).text_color(t.faint(0.6)).child(title.to_uppercase());
        let found = l.cards.iter().filter(|c| matches!(c.1, Card::Found(_))).count();
        let cards: Vec<_> = l.cards.iter().filter(|c| !matches!(c.1, Card::Nothing)).map(|(id, card)| self.render_card_of(id, card, *l.toggled.get(id).unwrap_or(&(found <= 3)), window, cx)).collect();
        let missed = !l.cards.is_empty() && cards.is_empty();
        let suggest = !l.similar.is_empty() && l.cards.iter().all(|(id, c)| id.starts_with("builtin:") || matches!(c, Card::Nothing));
        let dictionaries = (!l.cards.is_empty()).then(|| div().child(over("Dictionaries"))
            .when(missed, |el| el.child(div().text_sm().text_color(t.faint(0.7)).child("No dictionary entry found.")))
            .when(suggest, |el| el.child(div().py_2().child(over("Similar words")).child(div().flex().flex_wrap().gap_2().children(l.similar.iter().enumerate().map(|(i, word)| {
                let word = word.clone();
                div().id(("similar", i)).role(Role::Button).cursor_pointer().text_sm().text_color(t.primary).child(word.clone())
                    .on_click(cx.listener(move |this, _, window, cx| this.next_word(Some(word.clone()), window, cx)))
            })))))
            .child(div().flex().flex_col().gap_3().children(cards)));
        let all = &self.settings.dictionary_settings;
        let on: Vec<&String> = all.provider_order.iter().filter(|id| all.is_on(id)).collect();
        let web: Vec<_> = on.iter().filter(|_| l.asked_of.0 != Some(XRAY)).filter_map(|id| all.web(id)).map(|(name, template)| {
            let (word, hover) = (l.words.last().map_or(String::new(), |w| w.replace('\u{ad}', "")), t.base200.opacity(0.4));
            div().id(gpui::SharedString::from(name.clone())).role(Role::Link).aria_label(name.clone()).px_2().py_3().flex().items_center().justify_between().rounded_md().text_sm().cursor_pointer().hover(move |s| s.bg(hover))
                .child(name).child(icon("MdChevronRight", 18., t.faint(0.6)))
                .on_click(cx.listener(move |_, _, _, cx| cx.open_url(&dictionary::address(&template, &word))))
        }).collect();
        let web = (!web.is_empty()).then(|| div().child(over("Search the web")).children(web));
        let web_first = on.first().is_some_and(|id| id.starts_with("web:"));
        let sections = if web_first { [web, dictionaries] } else { [dictionaries, web] };
        let body = if l.asked_of.0 == Some(XRAY) && l.cards.iter().all(|c| matches!(c.1, Card::Nothing)) {
            self.xray_status(l.words.last(), window, cx).into_any_element()
        } else if on.is_empty() && l.asked_of.0.is_none() {
            div().size_full().px_6().flex().flex_col().items_center().justify_center().text_center()
                .child(div().font_weight(FontWeight::BOLD).child("No dictionaries enabled"))
                .child(div().mt_2().text_sm().text_color(t.faint(0.7)).child("Enable a dictionary in Settings → Language → Dictionaries.")).into_any_element()
        } else {
            ui::scrolls(div().size_full(), div().id("entries").track_scroll(&l.scroll).children(sections.into_iter().flatten().enumerate().map(|(i, s)| s.px_4().map(|s| if i == 0 { s.pt_2() } else { s.pt_4() })))).into_any_element()
        };
        // A word that a link led to was in no sentence.
        let word = l.words.last().map_or("", |w| w);
        let marks = l.filed.as_ref().and_then(|(lang, at)| self.word_marks(word, lang, at.as_ref().filter(|_| l.words.len() == 1), cx));
        let hint = l.hint.as_ref().filter(|h| h.0 == word).map(|h| div().px_4().pb_1().child(ui::input(&h.1, &t).h_8().py(px(5.))));
        (div().flex_none().child(title).children(marks).children(hint), body)
    }

    pub fn with_triangle(&self, popup: Div, up: bool, middle: f32, is: &Rect, hidden: bool) -> AnyElement {
        let triangle = crate::page::arrow(up, crate::page::popup_color(&self.theme)).left(px(middle - 7.)).top(px(if up { is.y + is.height - 1. } else { is.y - 6. }));
        div().absolute().size_full().top_0().left_0().child(popup).when(!hidden, |el| el.child(triangle)).into_any_element()
    }

    fn render_card_of(&self, id: &str, card: &Card, open: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let Card::Found(s) = card else {
            // There, half gone and there again, each way as Tailwind's `pulse` has it.
            let part = ui::round_and_round(2., window, &t) * 2.;
            let gone = crate::motion::curve((0.4, 0., 0.6, 1.), part.fract());
            return div().h_12().rounded(px(4.)).bg(t.base200.opacity(0.5 * if part < 1. { 1. - gone / 2. } else { 0.5 + gone / 2. })).into_any_element();
        };
        let high = if open { s.height } else { s.fold.min(160.) };
        let id = id.to_owned();
        let place: Rc<Cell<Bounds<Pixels>>> = Rc::default();
        let (measured, links, files) = (place.clone(), s.links.clone(), s.files.clone());
        let parts: Vec<_> = s.parts.iter().map(|p| {
            let (w, h) = (i32::from(p.size(0).width) as f32 / window.scale_factor(), i32::from(p.size(0).height) as f32 / window.scale_factor());
            img(p.clone()).w(px(w)).h(px(h)).flex_none()
        }).collect();
        div().id(gpui::SharedString::from(id.clone())).role(Role::Button).aria_label(s.source.clone()).cursor_pointer()
            .child(
                div().relative().h(px(high)).overflow_hidden().flex().flex_col()
                    .child(gpui::canvas(move |b, _, _| measured.set(b), |_, _, _, _| ()).absolute().inset_0())
                    .children(parts),
            )
            .child(div().mt_2().pb_2().border_b_1().border_color(t.faint(0.1)).text_size(px(12.)).text_color(t.faint(0.6)).flex().items_center()
                .child(div().flex_1().min_w_0().truncate().child(s.source.clone()))
                .children(s.neighbors.iter().zip(["MdChevronLeft", "MdChevronRight"]).filter_map(|(word, icon)| {
                    let word = word.clone()?;
                    Some(ui::button(icon, ui::exact(18.), word.clone(), &t).size_6().on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.next_word(Some(word.clone()), window, cx);
                    })))
                })))
            .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                if let Some(to) = on_link(&links, e.position() - place.get().origin).filter(|_| place.get().contains(&e.position())) {
                    return this.follow(&to, &files, window, cx);
                }
                if let Some(Over::Words(l)) = this.over_mut() {
                    l.toggled.insert(id.clone(), !open);
                }
                cx.notify();
            }))
            .into_any_element()
    }

    fn render_translation(&self, it: &Translating, page: (f32, f32), cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let wide = TRANSLATION.0.min(page.0 - 2. * ROOM);
        let (left, top, up, middle) = beside(&it.at, (wide, TRANSLATION.1), page)?;
        let mut all: Options = translate::LANGS.iter().map(|l| (l.0.into(), l.1.into())).collect();
        all.sort_by_key(|l| l.1.to_lowercase());
        let one = |first: (&'static str, &'static str)| std::iter::once((first.0.into(), first.1.into())).chain(all.iter().cloned()).collect::<Options>();
        // `EN` is what Readest starts with.
        let to = translate::LANGS.iter().find(|l| l.0.eq_ignore_ascii_case(&self.settings.translate_target_lang)).map_or("", |l| l.0);
        let part = |title: &'static str, choice: Div, text: AnyElement, id: &'static str| {
            ui::scrolls(div().max_h(px(300.)), div().id(id).max_h(px(300.)).p_4()
                .child(div().mb_2().flex().items_center().justify_between().child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title)).child(choice))
                .child(text))
        };
        let from = self.choose_lang("translate-from", &self.settings.translate_source_lang, one(("AUTO", "Auto Detect")), cx, |this, lang| this.set(|s| s.translate_source_lang = lang));
        let into = self.choose_lang("translate-to", to, one(("", "System Language")), cx, |this, lang| this.set(|s| s.translate_target_lang = lang));
        let found = match &it.found {
            None => div().italic().text_color(t.faint(0.8)).child("Loading..."),
            Some(Ok(text)) if text.is_empty() => div().child("No translation available."),
            Some(Ok(text)) => div().child(text.clone()),
            Some(Err(e)) => {
                let (said, why) = e.split_once('\n').unwrap_or((e, ""));
                div().child(div().text_color(theme::hsla(0xdc2626)).child(said.to_owned())).when(!why.is_empty(), |el| el.child(div().mt_1().text_xs().text_color(t.faint(0.6)).child(why.to_owned())))
            }
        };
        let all = self.translators();
        let by = all.iter().find(|a| a.0 == self.settings.translate_provider).unwrap_or(&all[0]).clone();
        let said = if matches!(it.found, Some(Ok(_))) { format!("Translated by {}.", by.1) } else { String::new() };
        let service = self.choose_lang("translate-by", &by.0, all, cx, |this, by| this.set(|s| s.translate_provider = by));
        let popup = frame(&t).left(px(left)).w(px(wide)).min_h(px(TRANSLATION.1)).flex().flex_col().justify_between()
            .map(|el| if up { el.bottom(px(page.1 - it.at[0].y + 12.)) } else { el.top(px(top)) })
            .child(part("Original Text", from, div().child(crate::ui::said(it.text.clone())).into_any_element(), "original"))
            .child(div().mx_4().border_t_1().border_color(t.faint(0.2)))
            .child(part("Translated Text", into, found.into_any_element(), "translated"))
            .child(div().h_10().px_4().flex().items_center().justify_between().text_xs().text_color(t.faint(0.6)).child(said).child(service.text_color(t.text)));
        let is = Rect { x: left, y: if up { it.at[0].y - 12. - TRANSLATION.1 } else { top }, width: wide, height: TRANSLATION.1 };
        Some(self.with_triangle(popup, up, middle, &is, false))
    }

    /// A language to choose, as text with an arrow.
    fn choose_lang(&self, id: &'static str, now: &str, all: Options, cx: &mut Context<Self>, set: impl Fn(&mut Self, String) + Clone + 'static) -> Div {
        let t = self.theme;
        let shown = all.iter().find(|l| l.0 == now).map_or_else(|| now.to_owned().into(), |l| l.1.clone());
        let open = self.menu == Some(Menu::Choice(id.into()));
        let now = now.to_owned();
        let button = div().id(id).role(Role::ComboBox).h_8().pl_3().pr_2().flex().items_center().gap_2().rounded_lg().capsule().text_sm().cursor_pointer().hover(move |s| s.bg(t.base200)).child(shown).child(icon("FiChevronDown", 14., t.text))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = Some(Menu::Choice(id.into()));
                cx.notify();
            }));
        let lines = open.then(|| {
            let lines: Vec<_> = all.into_iter().map(|(value, label)| {
                let set = set.clone();
                self.choose(label, value == now, cx, move |this, _, cx| {
                    set(this, value.to_string());
                    if let Some(Over::Translation(t)) = this.over() {
                        let (text, at) = (t.text.clone(), t.at.clone());
                        this.translate(text, at, cx);
                    }
                }).h_8().flex_none()
            }).collect();
            ui::drop_down(gpui::Anchor::TopRight, ui::menu(&t).w(px(220.)).child(ui::scrolls(div(), div().id("langs").max_h(px(320.)).children(lines))))
        });
        div().relative().child(button).children(lines)
    }
}

fn pulls(grip: bool, is: Rect, cx: &mut Context<Readest>) -> impl Fn(&gpui::MouseDownEvent, &mut Window, &mut gpui::App) + 'static + use<> {
    let app = cx.entity();
    move |e, _, cx| {
        cx.stop_propagation();
        app.update(cx, |app, cx| {
            app.pull = Some(Pull::Popup { grip, from: (e.position, is) });
            cx.notify();
        });
    }
}

fn on_link(links: &[(Rect, String)], at: Point<Pixels>) -> Option<String> {
    links.iter().find(|l| l.0.contains(f32::from(at.x), f32::from(at.y))).map(|l| l.1.clone())
}

pub fn frame(t: &Theme) -> Div {
    let back = crate::page::popup_color(t);
    div().absolute().occlude().overflow_hidden().rounded_lg().border_1().border_color(if t.eink { t.text } else { t.faint(0.2) }).bg(back).text_color(t.text).raised(t, Styled::shadow_2xl).glassy(Kind::Menu, t).text_size(px(16.)).font_weight(FontWeight::NORMAL)
}

/// Two strokes in the corner, for what can be made larger.
fn lines_of_grip(color: gpui::Hsla) -> impl IntoElement {
    ui::drawn(move |b, window| {
        for (from, to) in [((15., 6.), (6., 15.)), ((15., 11.), (11., 15.))] {
            let mut path = gpui::PathBuilder::stroke(px(1.5));
            path.move_to(b.origin + point(px(from.0), px(from.1)));
            path.line_to(b.origin + point(px(to.0), px(to.1)));
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
        }
    })
    .absolute()
    .size(px(16.))
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < bytes.len() {
        let hex = (bytes[i] == b'%').then(|| u8::from_str_radix(text.get(i + 1..i + 3)?, 16).ok()).flatten();
        out.push(hex.unwrap_or(bytes[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What is done to the list of dictionaries.
#[derive(Clone, Copy, PartialEq)]
pub enum Editing {
    No,
    Names,
    Deleting,
}
