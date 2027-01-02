//! The words that were looked up, to go through them again and to take them elsewhere: Readest's
//! components/vocabulary.

use crate::{
    glass::Glassy, Menu, Readest,
    dialogs::Dialog,
    field::{Field, Typed},
    lookup::Over,
    motion::{PAGE, WAY},
    ui::{self, Fades, Raised, icon},
};
use gpui::{Anchor, AnyElement, Context, Div, Entity, Focusable, FontWeight, HighlightStyle, Hsla, Role, SharedString, Stateful, StyledText, Subscription, Task, UniformListScrollHandle, Window, div, prelude::*, px, uniform_list};
use readest_core::{
    library::lock,
    vocabulary::{self, Entry, Filter, Occurrence, SORTS, Source, State, found_in},
};
use std::ops::Range;

/// How wide the box is, and from which width of it on a word stands beside the list.
const WIDE: f32 = 760.;

const STATES: [(Option<State>, &str); 4] = [(None, "All"), (Some(State::None), "Looked Up"), (Some(State::Learning), "Learning"), (Some(State::Mastered), "Mastered")];

/// What is shown of them, by what was asked for and how the words were then.
struct Listed {
    by: (u64, Filter, String),
    words: Vec<String>,
    /// How many there are of each state, whichever is chosen.
    counts: [usize; 4],
    /// The languages, by their names, with how many words each has.
    langs: Vec<(String, SharedString, usize)>,
    books: Vec<Source>,
    /// There is a word at all.
    any: bool,
}

/// The hint being written.
struct Hint {
    field: Entity<Field>,
    /// A dictionary is asked for one.
    asks: Option<Task<()>>,
    _typed: Subscription,
}

pub struct Vocabulary {
    search: Entity<Field>,
    filter: Filter,
    book: String,
    sort: String,
    chosen: Option<String>,
    hint: Option<Hint>,
    listed: Option<Listed>,
    list: UniformListScrollHandle,
    /// The word is looked up again.
    pub over: Option<Over>,
    pub anki: crate::anki::Linked,
    _typed: Subscription,
}

/// The name of a language.
fn lang_name(code: &str) -> SharedString {
    if code == "und" { "Unknown".into() } else { crate::dialogs::language(code).into() }
}

/// As a browser writes a day, in English.
fn day(ms: u64) -> String {
    let at = jiff::Timestamp::from_millisecond(ms as i64).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system());
    format!("{}/{}/{}", at.month(), at.day(), at.year())
}

fn source(o: Option<&Occurrence>, at: u64) -> String {
    o.and_then(|o| o.book_title.as_ref()).map_or(day(at), |title| format!("{title} · {}", day(at)))
}

impl Readest {
    pub fn show_vocabulary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = cx.new(|cx| Field::new("Search or look up a word", cx));
        let _typed = cx.subscribe_in(&search, window, |this, field, typed: &Typed, window, cx| {
            let text = field.read(cx).text().to_owned();
            match (typed, &mut this.vocabulary) {
                (Typed::Changed, Some(v)) => v.filter.text = text,
                (Typed::Enter, Some(_)) => this.look_up_typed(window, cx),
                (Typed::Escape, Some(_)) if !text.is_empty() => field.update(cx, |f, cx| f.set("", cx)),
                (Typed::Escape, _) => if !this.leave_word() { this.close_dialog(window, cx) },
                _ => {}
            }
            cx.notify();
        });
        self.vocabulary = Some(Box::new(Vocabulary {
            search, filter: Filter::default(), book: String::new(), sort: "recent".into(), chosen: None, hint: None, listed: None, list: UniformListScrollHandle::new(), over: None, anki: Default::default(), _typed,
        }));
        self.dialog = Some(Dialog::Vocabulary);
        self.look_for_anki(cx);
        self.sync.ask(readest_core::sync::Do::Changed);
        cx.notify();
    }

    /// The words changed here: they are to be saved, sent, and shown anew.
    pub fn words_changed(&mut self, cx: &mut Context<Self>) {
        lock(&self.library).save_words();
        self.sync.ask(readest_core::sync::Do::Changed);
        cx.notify();
    }

    /// Goes back from what is over the list. False if nothing is.
    pub fn leave_word(&mut self) -> bool {
        let slim = self.slim;
        if self.vocabulary.as_ref().is_some_and(|v| v.over.is_none()) && self.leave_anki() {
            return true;
        }
        WAY.set(-2.);
        self.vocabulary.as_mut().is_some_and(|v| v.over.take().is_some() || v.hint.take().is_some() || slim && v.chosen.take().is_some())
    }

    /// Keeps a word that was looked up, or was marked before.
    pub fn keep_word(&mut self, word: &str, lang: &str, at: &Occurrence, always: bool, cx: &mut Context<Self>) {
        let words = lock(&self.library).words.clone();
        let mut words = lock(&words);
        if always || words.state(word, lang).0 != State::None {
            words.record(word, lang, at.clone());
            drop(words);
            self.words_changed(cx);
        }
    }

    /// What is selected goes to the words without being looked up.
    pub fn add_word(&mut self, cx: &mut Context<Self>) {
        let Some((word, lang, at)) = self.word_here() else { return };
        self.keep_word(&word, &lang, &at, true, cx);
        self.say("Added to vocabulary", false, cx);
        self.reader.iter_mut().for_each(|r| r.close_popups());
        cx.notify();
    }

    /// The word that is selected, the language of its book, and the sentence it is in.
    pub fn word_here(&mut self) -> Option<(String, String, Occurrence)> {
        let (text, _) = self.chosen_text()?;
        let r = self.reader.as_ref()?;
        let (sentence, cfi) = r.selection.as_ref().map(|s| (s.sentence.clone(), s.cfi.clone())).unwrap_or_default();
        let lang = vocabulary::lang(r.languages.first().map(|l| &**l));
        let at = Occurrence::new(if sentence.is_empty() { text.trim().to_owned() } else { sentence }, Some(&r.book), Some(cfi));
        Some((text.trim().to_owned(), lang, at))
    }

    /// Two buttons for how well a word is known, and what the reader wants to be told of it while it is learned.
    /// `at` is the sentence it is looked up in, where that isn't kept yet.
    pub fn word_marks(&self, word: &str, lang: &str, at: Option<&Occurrence>, cx: &mut Context<Self>) -> Option<Div> {
        let t = self.theme;
        if vocabulary::key(word).is_empty() {
            return None;
        }
        let words = lock(&self.library).words.clone();
        let (state, _) = lock(&words).state(word, lang);
        let chip = |to: State, label: &'static str, cx: &mut Context<Self>| {
            let (on, word, lang, at) = (state == to, word.to_owned(), lang.to_owned(), at.cloned());
            div().id(label).role(Role::Button).aria_label(label).aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .h_8().px_3().flex().items_center().rounded_full().border_1().text_xs().cursor_pointer()
                .map(|el| if on { el.border_color(t.text).bg(t.text).text_color(t.solid) } else { el.border_color(if t.eink { t.text } else { t.faint(0.2) }).text_color(t.faint(0.7)).hover(move |s| s.bg(t.base200.opacity(0.6))) })
                .child(label)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    let next = if on { State::None } else { to };
                    let words = lock(&this.library).words.clone();
                    {
                        let mut words = lock(&words);
                        if let Some(at) = at.clone().filter(|_| next != State::None) {
                            words.record(&word, &lang, at);
                        }
                        words.edit(&word, &lang, |e| e.state = next);
                    }
                    this.words_changed(cx);
                    this.word_hint(window, cx);
                }))
        };
        Some(div().flex().justify_center().gap_2().pb_1().child(chip(State::Learning, "Learning", cx)).child(chip(State::Mastered, "Mastered", cx)))
    }

    /// Shows it only where it says something else than before.
    fn list_words(&mut self, cx: &mut Context<Self>) {
        let words = lock(&self.library).words.clone();
        let mut words = lock(&words);
        words.all();
        let Some(v) = &mut self.vocabulary else { return };
        let by = (words.version, v.filter.clone(), v.sort.clone());
        if v.listed.as_ref().is_some_and(|l| l.by == by) {
            return;
        }
        let all = words.all();
        // These stay as they are while the reader only looks for something.
        let (langs, books) = match v.listed.take() {
            Some(l) if l.by.0 == by.0 => (l.langs, l.books),
            _ => {
                let mut langs: Vec<(String, SharedString, usize)> = Vec::new();
                for e in all.values().filter(|e| e.is_here()) {
                    match langs.iter_mut().find(|l| l.0 == e.lang) {
                        Some(l) => l.2 += 1,
                        None => langs.push((e.lang.clone(), lang_name(&e.lang), 1)),
                    }
                }
                langs.sort_by(|a, b| a.1.cmp(&b.1));
                (langs, vocabulary::books(all.values()))
            }
        };
        // What was chosen may be gone: with its last word, or as another edition's.
        if !v.filter.lang.is_empty() && !langs.iter().any(|l| l.0 == v.filter.lang) {
            v.filter.lang.clear();
        }
        if let Some(hashes) = &v.filter.books {
            let still = books.iter().find(|b| b.id == v.book).or_else(|| books.iter().find(|b| b.hashes.iter().any(|h| hashes.contains(h))));
            (v.book, v.filter.books) = still.map_or_else(Default::default, |b| (b.id.clone(), Some(b.hashes.clone())));
        }
        let every = vocabulary::filter(all.values(), &Filter { state: None, ..v.filter.clone() }, &v.sort);
        let counts = STATES.map(|(s, _)| every.iter().filter(|e| s.is_none_or(|s| s == e.state)).count());
        let shown = every.into_iter().filter(|e| v.filter.state.is_none_or(|s| s == e.state)).map(|e| e.id.clone()).collect();
        let any = !langs.is_empty();
        v.listed = Some(Listed { by: (words.version, v.filter.clone(), v.sort.clone()), words: shown, counts, langs, books, any });
        cx.notify();
    }

    fn chosen_word(&self) -> Option<Entry> {
        let id = self.vocabulary.as_ref()?.chosen.clone()?;
        let words = lock(&self.library).words.clone();
        lock(&words).all().get(&id).filter(|e| e.is_here()).cloned()
    }

    pub fn render_vocabulary(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        self.list_words(cx);
        let t = self.theme;
        let Some(v) = &self.vocabulary else { return div().into_any_element() };
        let Some(l) = &v.listed else { return div().into_any_element() };
        let side = if self.slim { 16. } else { 24. };
        let body = if let Some(panel) = &v.anki.panel {
            div().size_full().px(px(side)).flex().flex_col().child(self.render_anki(panel, cx))
        } else if l.any {
            div().size_full().px(px(side)).flex().flex_col().text_size(px(ui::em(14.))).line_height(px(ui::em(21.)))
                .child(self.word_search(v, l, cx))
                .when(l.langs.len() > 1, |el| el.child(self.word_langs(v, l, side, cx)))
                .child(self.word_filters(v, l, side, cx))
                .child(self.word_list(v, l, window, cx))
        } else {
            div().size_full().px(px(side)).flex().flex_col().child(self.word_search(v, l, cx))
                .child(div().flex_1().flex().flex_col().gap_4().items_center().justify_center().text_center().text_sm().text_color(t.faint(0.7)).child("Words you look up while reading appear here.")
                    .when(v.anki.there, |el| el.child(ui::plate("Import from Anki", t.text, t.base100, &t).h_8().px_3().on_click(cx.listener(|this, _, window, cx| this.import_anki(window, cx))))))
        };
        let over = v.over.as_ref().and_then(|o| if let Over::Words(l) = o { Some(self.render_word_again(l, window, cx)) } else { None });
        if self.slim {
            let head = self.sheet_head("Vocabulary", 1., cx);
            let sheet = self.sheet_dialog(1., t.base100, div().relative().flex_1().min_h_0().flex().flex_col().child(head).child(div().my_2().flex_1().min_h_0().child(body)), cx);
            return div().absolute().size_full().top_0().left_0().child(sheet).children(over).into_any_element();
        }
        let bar = div().mt_1().h_11().flex_none().px_3().flex().items_center()
            .child(div().size_6())
            .child(div().flex_1().text_center().font_weight(FontWeight::BOLD).child("Vocabulary"))
            .child(ui::round("MdClose", 24., 16., "Close", &t).on_click(cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                cx.notify();
            })));
        let wide = WIDE.min(f32::from(self.room.width) * 0.9);
        let inside = ui::dialog_box(wide, &t).h(self.room.height * 0.85).child(bar).child(div().mt_1().mb_2().flex_1().min_h_0().child(body));
        div().absolute().size_full().top_0().left_0().child(self.placed(1., self.shade(cx), inside)).children(over).into_any_element()
    }

    /// How wide the box is that a word is looked up in from here.
    pub fn word_box(&self) -> f32 {
        (f32::from(self.room.width) * 0.5).clamp(360., 600.)
    }

    /// What a dictionary says of the word, over the list: on a sheet, or in a box.
    fn render_word_again(&self, l: &crate::lookup::Lookup, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let close = |el: Div, cx: &mut Context<Self>| {
            el.on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                this.leave_word();
                cx.notify();
            }))
        };
        if self.slim {
            let inside = self.render_lookup_sheet(l, false, window, cx);
            return close(self.sheet_shade(0.75), cx).child(self.over_sheet(0.75, t.base100, inside, cx)).into_any_element();
        }
        let shade = close(div().absolute().inset_0().occlude().bg(gpui::hsla(0., 0., 0., if t.eink { 0. } else { 0.5 })), cx);
        let inside = ui::dialog_box(self.word_box(), &t).h(self.room.height * 0.65).pt_2().child(self.render_lookup_docked(l, window, cx));
        self.placed(1., shade, inside)
    }

    /// A round button of the row over the words.
    fn word_button(&self, name: &'static str, label: &'static str) -> Stateful<Div> {
        ui::round(name, 40., 20., label, &self.theme).bg(self.theme.base200)
    }

    fn look_up_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(v) = &self.vocabulary else { return };
        let word = v.search.read(cx).text().trim().to_owned();
        if word.is_empty() || v.over.is_some() {
            return;
        }
        let lang = if v.filter.lang.is_empty() {
            vocabulary::lang(self.reader.as_ref().and_then(|r| r.languages.first().map(String::as_str)))
        } else {
            v.filter.lang.clone()
        };
        self.focus.focus(window, cx);
        self.look_up_again(word, &lang, window, cx);
    }

    fn word_search(&self, v: &Vocabulary, l: &Listed, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let typed = !v.search.read(cx).text().is_empty();
        let sorts = self.menu == Some(Menu::Choice("Sort by".into()));
        let exports = self.menu == Some(Menu::Choice("Export".into()));
        let sorted = v.sort.clone();
        let field = v.search.clone();
        let opens = |b: Stateful<Div>, label: &'static str, cx: &mut Context<Self>| {
            b.on_click(cx.listener(move |this, _, _, cx| {
                this.menu = Some(Menu::Choice(label.into()));
                cx.notify();
            }))
        };
        let some = !l.words.is_empty();
        div().flex_none().pb_3().flex().items_center().gap_2()
            .child(
                div().id("search").flex_1().min_w_0().h_10().px(px(14.)).flex().items_center().gap_2().rounded_full().bg(t.base200).lined(&t)
                    .map(|el| if typed {
                        el.child(ui::button("PiBookOpenText", 20., "Look up in dictionaries", &t).size_6().on_click(cx.listener(|this, _, window, cx| {
                            cx.stop_propagation();
                            this.look_up_typed(window, cx);
                        })))
                    } else {
                        el.child(icon("MdSearch", 20., t.faint(0.5)))
                    })
                    .child(div().flex_1().min_w_0().h_5().line_height(px(20.)).text_sm().child(field))
                    .when(typed, |el| {
                        el.child(div().id("Clear").role(Role::Button).aria_label("Clear").mr(px(-8.)).size_8().flex_none().flex().items_center().justify_center().cursor_pointer().child(icon("IoMdCloseCircle", 16., t.faint(0.5))).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(v) = &this.vocabulary {
                                v.search.clone().update(cx, |f, cx| f.set("", cx));
                            }
                            cx.notify();
                        })))
                    })
                    .on_click(cx.listener(|this, _, window, cx| {
                        if let Some(v) = &this.vocabulary {
                            v.search.focus_handle(cx).focus(window, cx);
                        }
                    })),
            )
            .when(v.anki.there, |el| {
                let b = self.word_button("PiArrowsClockwise", "Sync with Anki");
                el.child(if v.anki.busy { b.opacity(0.4).cursor_default() } else { b.on_click(cx.listener(|this, _, window, cx| this.sync_anki(None, window, cx))) })
            })
            .child(div().relative().child(opens(self.word_button("MdSort", "Sort by"), "Sort by", cx)).when(sorts, |el| {
                let rows = SORTS.map(|(id, label)| self.choose(label, id == sorted, cx, move |this, _, _| if let Some(v) = &mut this.vocabulary { v.sort = id.into() }));
                el.child(ui::drop_from(4., Anchor::TopRight, 0., ui::menu(&t).min_w(px(192.)).children(rows)))
            }))
            .child(div().relative().child(if v.anki.there { self.word_button("PiDotsThreeVertical", "More") } else { self.word_button("PiExport", "Export") }.map(|el| if some || v.anki.there { opens(el, "Export", cx) } else { el.opacity(0.4).cursor_default() })).when(exports, |el| {
                let premium = !self.sync.cloud.is_premium();
                let anki = self.pick("Export to Anki", "PiCardsThree", cx, |this, window, cx| this.export_words(true, window, cx)).when(premium, |el| el.child(div().text_xs().text_color(t.faint(0.6)).child("Premium")));
                let more = |label: &'static str, name: &'static str, cx: &mut Context<Self>, does: fn(&mut Self, &mut Window, &mut Context<Self>)| {
                    self.pick(label, name, cx, does).when(premium, |el| el.child(div().text_xs().text_color(t.faint(0.6)).child("Premium")))
                };
                let menu = ui::menu(&t).min_w(px(192.))
                    .when(some, |el| el.child(self.pick("Export CSV", "PiFileCsv", cx, |this, window, cx| this.export_words(false, window, cx))).child(anki))
                    .when(v.anki.there, |el| el.child(more("Import Anki Deck...", "PiDownloadSimple", cx, Self::import_anki)).child(more("Anki Card Profiles...", "PiCards", cx, Self::anki_profiles)))
                    .child(more("Dictionary for Anki Cards...", "PiBookOpenText", cx, Self::anki_dictionary));
                el.child(ui::drop_from(4., Anchor::TopRight, 0., menu))
            }))
    }

    /// The words that are shown, as a file.
    fn export_words(&mut self, anki: bool, window: &mut Window, cx: &mut Context<Self>) {
        if anki && !self.sync.cloud.is_premium() {
            if self.account.is_none() {
                self.close_dialog(window, cx);
                return self.sign_in(window, cx);
            }
            return self.say("Export to Anki is a Premium feature of Readest.", true, cx);
        }
        let Some(l) = self.vocabulary.as_ref().and_then(|v| v.listed.as_ref()) else { return };
        let words = lock(&self.library).words.clone();
        let mut words = lock(&words);
        let kept = words.all();
        let all: Vec<Entry> = l.words.iter().filter_map(|id| kept.get(id)).cloned().collect();
        drop(words);
        let name = if anki { "readest-vocabulary-anki.txt" } else { "readest-vocabulary.csv" };
        let entries = anki.then(|| self.entries_for(all.clone()));
        // Dictionaries on the web take their time.
        if anki && self.settings.dictionary_settings.anki_entry_provider_id.is_some() {
            self.say("Looking up dictionary entries…", false, cx);
        }
        let to = crate::device::save_path(cx, dirs::download_dir(), name);
        cx.spawn(async move |this, cx| {
            let Ok(Some(path)) = to.await else { return };
            let saved = cx.background_spawn(async move {
                let all: Vec<&Entry> = all.iter().collect::<Vec<_>>();
                let text = match entries { Some(entries) => vocabulary::to_anki(&all, &entries()), None => vocabulary::to_csv(&all) };
                std::fs::write(&path, text).map_err(|e| e.to_string()).and_then(|()| crate::device::put(&path))
            }).await;
            let _ = this.update(cx, |this, cx| {
                this.say(if saved.is_ok() { "Exported successfully" } else { "Failed to export vocabulary." }, saved.is_err(), cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// A row that goes as far as the box does, and is moved sideways where it is longer.
    fn word_row(&self, id: &'static str, side: f32, all: Vec<AnyElement>) -> Stateful<Div> {
        div().id(id).flex_none().mx(px(-side)).px(px(side)).flex().items_center().overflow_x_scroll().children(all)
    }

    fn word_count(&self, n: usize) -> Div {
        // Figures of one width.
        let figures = gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)]));
        div().text_xs().font_features(figures).opacity(if self.theme.eink { 1. } else { 0.6 }).child(n.to_string())
    }

    fn word_langs(&self, v: &Vocabulary, l: &Listed, side: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let all = (String::new(), "All".into(), l.langs.iter().map(|l| l.2).sum());
        let tabs = [all].iter().chain(&l.langs).map(|(code, name, count)| {
            let (on, code) = (v.filter.lang == *code, code.clone());
            div().id(SharedString::from(format!("lang {code}"))).role(Role::Button).aria_label(name.clone()).h_9().flex_none().px_4().flex().items_center().gap(px(6.)).rounded_full().font_weight(FontWeight::MEDIUM).whitespace_nowrap().cursor_pointer()
                .map(|el| if on { el.bg(t.base200).lined(&t) } else { el.text_color(t.faint(0.6)).readest_hover(t, move |s| s.text_color(t.text)) }).fades_in(t, 150.)
                .child(name.clone()).child(self.word_count(*count))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(v) = &mut this.vocabulary {
                        let at = |code: &str| v.listed.as_ref().and_then(|l| l.langs.iter().position(|l| l.0 == code)).map_or(0, |i| i + 1);
                        WAY.set(if at(&code) < at(&v.filter.lang) { -1. } else { 1. });
                        v.filter.lang = code.clone();
                    }
                    cx.notify();
                }))
                .into_any_element()
        }).collect();
        self.word_row("languages", side, tabs).gap_1().pb_2()
    }

    fn word_filters(&self, v: &Vocabulary, l: &Listed, side: f32, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let look = |el: Stateful<Div>, on: bool| {
            let el = el.h_8().flex_none().flex().items_center().rounded_full().text_sm().whitespace_nowrap().cursor_pointer();
            if on { el.border_1().border_color(t.text).bg(t.text).text_color(t.solid) } else { el.bg(t.base200).lined(&t).hover(move |s| s.bg(t.base300.opacity(0.6))) }.fades_in(t, 150.)
        };
        let mut all: Vec<AnyElement> = STATES.iter().zip(l.counts).map(|(&(state, label), count)| {
            look(div().id(label).role(Role::Button).aria_label(label), v.filter.state == state).px(px(14.)).gap(px(6.)).child(label).child(self.word_count(count))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(v) = &mut this.vocabulary {
                        let at = |state| STATES.iter().position(|s| s.0 == state);
                        WAY.set(if at(state) < at(v.filter.state) { -1. } else { 1. });
                        v.filter.state = state;
                    }
                    cx.notify();
                }))
                .into_any_element()
        }).collect();
        let now = l.books.iter().find(|b| b.id == v.book && v.filter.books.is_some());
        let open = self.menu == Some(Menu::Choice("Book".into()));
        let front: Hsla = if now.is_some() { t.solid } else { t.text };
        let button = look(div().id("Book").role(Role::ComboBox).aria_label("Book"), now.is_some()).max_w(px(208.)).pl_3().pr(px(6.)).gap_1()
            .child(icon("PiBooks", 16., front)).child(div().min_w_0().truncate().child(now.map_or("All Books".to_owned(), |b| b.label.clone()))).child(icon("MdArrowDropDown", 20., front.opacity(0.6)))
            .on_click(cx.listener(|this, _, _, cx| {
                this.menu = Some(Menu::Choice("Book".into()));
                cx.notify();
            }));
        let list = open.then(|| {
            let every = [Source { id: String::new(), label: "All Books".into(), hashes: Default::default() }];
            let rows: Vec<_> = every.iter().chain(&l.books).cloned().map(|b| {
                let on = b.id == now.map_or("", |n| &n.id);
                self.choose(b.label.clone(), on, cx, move |this, _, _| {
                    if let Some(v) = &mut this.vocabulary {
                        (v.book, v.filter.books) = (b.id.clone(), Some(b.hashes.clone()).filter(|h| !h.is_empty()));
                    }
                })
            }).collect();
            ui::drop_by(4., Anchor::TopLeft, ui::menu(&t).min_w(px(192.)).max_w(px(320.)).max_h(px(320.)).overflow_y_scroll().children(rows))
        });
        all.push(div().relative().flex_none().child(button).children(list).into_any_element());
        self.word_row("filters", side, all).gap_2().pb_3()
    }

    fn word_list(&self, v: &Vocabulary, l: &Listed, _window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let detail = self.chosen_word();
        let list = (!self.slim || detail.is_none()).then(|| {
            let lines = uniform_list("words", l.words.len(), cx.processor(|this, range: Range<usize>, _, cx| {
                let t = this.theme;
                let Some(l) = this.vocabulary.as_ref().and_then(|v| v.listed.as_ref()) else { return Vec::new() };
                let chosen = this.vocabulary.as_ref().and_then(|v| v.chosen.clone());
                let words = lock(&this.library).words.clone();
                let mut words = lock(&words);
                let kept = words.all();
                range.filter_map(|i| {
                    let e = kept.get(l.words.get(i)?)?;
                    let (id, on) = (e.id.clone(), chosen.as_ref() == Some(&e.id));
                    let tag = (e.state != State::None).then(|| {
                        let learns = e.state == State::Learning;
                        div().flex_none().px(px(6.)).rounded_full().border_1().text_size(px(10.)).line_height(px(15.))
                            .map(|el| if learns { el.bg(t.text).text_color(t.solid).border_color(t.text) } else { el.border_color(if t.eink { t.text } else { t.faint(0.3) }) })
                            .child(if learns { "Learning" } else { "Mastered" })
                    });
                    Some(
                        div().id(SharedString::from(e.id.clone())).role(Role::Button).aria_label(e.word.clone()).w_full().px_3().py_2().border_b_1().border_color(t.faint(0.05)).cursor_pointer()
                            .map(|el| if on { el.bg(t.base200) } else { el.hover(move |s| s.bg(t.base200.opacity(0.6))) })
                            .child(div().w_full().flex().items_center().gap_2().child(div().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(e.word.replace('\n', " "))).children(tag))
                            .child(div().w_full().truncate().text_xs().line_height(px(16.)).opacity(if t.eink { 1. } else { 0.6 }).child(source(e.occurrences.first(), e.seen())))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Some(v) = &mut this.vocabulary {
                                    WAY.set(2.);
                                    (v.chosen, v.hint) = (Some(id.clone()), None);
                                }
                                cx.notify();
                            })),
                    )
                }).collect::<Vec<_>>()
            })).track_scroll(&v.list).size_full();
            // Those of another language, state or book come after one another.
            let which = SharedString::from(format!("{} {:?} {}", v.filter.lang, v.filter.state, v.book));
            div().relative().h_full().min_h_0().map(|el| if self.slim { el.w_full() } else { el.w(gpui::relative(0.4)).flex_none().border_r_1().border_color(t.faint(0.1)) })
                .child(ui::moves(which, ui::How::Leafs, PAGE, div().relative().size_full().map(|el| if l.words.is_empty() { el.child(div().p_4().text_center().text_sm().opacity(0.6).child("No words match")) } else { el.child(lines).child(ui::scroll_bar("words-bar", ui::Scroll::Area(v.list.0.borrow().base_handle.clone()), ui::Bar::Plain)) })))
        });
        let beside = (!self.slim || detail.is_some()).then(|| {
            div().flex_1().min_w_0().min_h_0().h_full().flex().map(|el| match &detail {
                Some(e) if self.slim => el.child(self.render_word(v, e, cx)),
                Some(e) => el.child(ui::moves(SharedString::from(format!("seen {}", e.id)), ui::How::Fades, PAGE, self.render_word(v, e, cx))),
                None => el.items_center().justify_center().text_sm().text_color(t.faint(0.6)).child("Select a word"),
            })
        });
        // On a phone a word pushes the list out of the way, and back.
        let page = |name: &'static str, el: Div| if self.slim { ui::moves(name, ui::How::Turns, PAGE, el) } else { el.into_any_element() };
        let (list, beside) = (list.map(|el| page("list", el)), beside.map(|el| page("word", el)));
        div().flex_1().min_h_0().flex().border_t_1().border_color(t.faint(0.1)).children(list).children(beside)
    }

    /// A small button with a border only on ink.
    fn word_act(&self, label: &'static str) -> Stateful<Div> {
        let t = self.theme;
        div().id(label).role(Role::Button).aria_label(label).h_6().flex_none().px_2().flex().items_center().rounded_lg().capsule().text_xs().line_height(px(18.)).font_weight(FontWeight::SEMIBOLD).cursor_pointer().when(t.eink, |el| el.border_1().border_color(t.text)).hover(move |s| s.bg(t.base300)).fades(t).child(label)
    }

    /// A word with all that is kept of it.
    fn render_word(&self, v: &Vocabulary, e: &Entry, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let act = |name: &'static str, label: &'static str, size: f32, color: Hsla| {
            div().id(label).role(Role::Button).aria_label(label).tooltip(ui::tip(label, &t)).size(px(44.)).flex_none().rounded_full().flex().items_center().justify_center().cursor_pointer().hover(move |s| s.bg(t.base300)).fades(t).child(icon(name, size, color))
        };
        let (word, lang, id) = (e.word.clone(), e.lang.clone(), e.id.clone());
        let head = div().mx(px(-12.)).flex().items_center().gap_1()
            .when(self.slim, |el| el.child(act("MdArrowBack", "Back", 20., t.text).on_click(cx.listener(|this, _, _, cx| {
                this.leave_word();
                cx.notify();
            }))))
            .child(div().flex_1().min_w_0().when(!self.slim, |el| el.pl_3()).text_size(px(20.)).line_height(px(28.)).font_weight(FontWeight::BOLD).child(crate::ui::said(e.word.clone())))
            .child(act("LuBookA", "Look up", 20., t.text).on_click(cx.listener(move |this, _, window, cx| this.look_up_again(word.clone(), &lang, window, cx))))
            .child(act("LuTrash2", "Delete", 19., t.error()).on_click(cx.listener(move |this, _, _, cx| {
                let words = lock(&this.library).words.clone();
                lock(&words).remove(&id);
                WAY.set(-2.);
                if let Some(v) = &mut this.vocabulary {
                    (v.chosen, v.hint) = (None, None);
                }
                this.words_changed(cx);
            })));
        let hint = match &v.hint {
            Some(h) => self.render_hint(h, cx),
            None => {
                let was = e.hint.clone();
                div().flex().items_center().gap_2().child(div().min_w_0().text_sm().when(was.is_none(), |el| el.text_color(t.faint(0.6))).child(was.clone().unwrap_or("No hint saved".into())))
                    .child(self.word_act("Edit Hint").on_click(cx.listener(move |this, _, window, cx| this.edit_hint(was.clone().unwrap_or_default(), window, cx))))
            }
        };
        let sentences: Vec<AnyElement> = e.occurrences.iter().enumerate().map(|(i, o)| {
            let bold = HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() };
            let text = StyledText::new(o.sentence.clone()).with_highlights(found_in(&o.sentence, &e.word).into_iter().map(|r| (r, bold)));
            let there = o.book_hash.clone().filter(|h| lock(&self.library).book(h).is_some_and(|b| b.deleted_at.is_none())).zip(o.cfi.clone());
            div().rounded_lg().bg(t.base200.opacity(0.5)).lined(&t).p_3().text_sm().line_height(px(20.))
                .child(text)
                .child(
                    div().mt_1().flex().items_center().gap_2().text_xs().line_height(px(16.))
                        .child(div().flex_1().min_w_0().truncate().opacity(if t.eink { 1. } else { 0.6 }).child(source(Some(o), o.at)))
                        .children(there.map(|(hash, cfi)| self.word_act("Open in book").id(("open", i)).on_click(cx.listener(move |this, _, window, cx| {
                            this.close_dialog(window, cx);
                            this.open_at(hash.clone(), Some(cfi.clone()), window, cx);
                            cx.notify();
                        })))),
                )
                .into_any_element()
        }).collect();
        let none = sentences.is_empty().then(|| div().text_sm().text_color(t.faint(0.6)).child("No sentences saved"));
        let inside = div().id(SharedString::from(format!("word {}", e.id))).p_4()
            .child(head)
            .child(div().mt_2().child(hint))
            .children(self.word_marks(&e.word, &e.lang, None, cx).map(|m| div().mt_3().child(m.justify_start())))
            .child(div().mt_4().mb_2().text_xs().line_height(px(16.)).font_weight(FontWeight::MEDIUM).text_color(t.faint(0.6)).child("SENTENCES"))
            .children(none)
            .child(div().flex().flex_col().gap_2().children(sentences));
        ui::scrolls(div().size_full(), inside)
    }

    fn edit_hint(&mut self, was: String, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            let mut field = Field::new("Short hint shown above the word", cx);
            field.set(was, cx);
            field
        });
        let _typed = cx.subscribe_in(&field, window, |this, _, typed: &Typed, _, cx| match typed {
            Typed::Enter => this.save_hint(cx),
            Typed::Escape => {
                this.leave_word();
                cx.notify();
            }
            _ => {}
        });
        field.focus_handle(cx).focus(window, cx);
        if let Some(v) = &mut self.vocabulary {
            v.hint = Some(Hint { field, asks: None, _typed });
        }
        cx.notify();
    }

    fn save_hint(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.chosen_word() else { return };
        let Some(h) = self.vocabulary.as_mut().and_then(|v| v.hint.take()) else { return };
        let text: String = h.field.read(cx).text().chars().take(80).collect();
        let words = lock(&self.library).words.clone();
        lock(&words).edit(&e.word, &e.lang, |e| e.hint = Some(text));
        self.words_changed(cx);
    }

    fn render_hint(&self, h: &Hint, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let busy = h.asks.is_some();
        div().flex().flex_col().gap_2()
            .child(ui::input(&h.field, &t).h_8().py(px(5.)))
            .child(
                div().flex().flex_wrap().gap_2()
                    .child(self.word_act(if busy { "Looking up…" } else { "From Dictionary" }).when(busy, |el| el.opacity(0.5)).when(!busy, |el| el.on_click(cx.listener(|this, _, window, cx| this.ask_for_hint(window, cx)))))
                    .child(div().flex_1())
                    .child(self.word_act("Cancel").on_click(cx.listener(|this, _, _, cx| {
                        this.leave_word();
                        cx.notify();
                    })))
                    .child(self.word_act("Save").bg(t.text).text_color(t.solid).hover(|s| s.opacity(0.88)).on_click(cx.listener(|this, _, _, cx| this.save_hint(cx)))),
            )
    }

    /// The first dictionary that knows the word says what it means.
    fn ask_for_hint(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(e) = self.chosen_word() else { return };
        let found = self.hint_of(e.word.clone(), if e.lang == "und" { String::new() } else { e.lang.clone() });
        let task = cx.spawn_in(window, async move |this, cx| {
            let hint = found.await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if let Some(h) = this.vocabulary.as_mut().and_then(|v| v.hint.as_mut()) {
                    h.asks = None;
                    if !hint.is_empty() {
                        h.field.update(cx, |f, cx| f.set(hint, cx));
                    }
                }
                cx.notify();
            });
        });
        if let Some(h) = self.vocabulary.as_mut().and_then(|v| v.hint.as_mut()) {
            h.asks = Some(task);
        }
        cx.notify();
    }
}
