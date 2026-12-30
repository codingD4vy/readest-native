//! X-Ray in the reader: the panel's tab, what is said of a name, and what reads the book into it. After Readest's
//! xrayService.ts, XRayView.tsx, XRayStatus.tsx and useXRayAutoUpdate.ts.

use crate::{
    glass::Glassy,
    Menu, Readest,
    dialogs::Dialog,
    field::{Field, Typed},
    integrations::apart,
    ui::{self, Fades, Raised, Scroll, icon},
    words::said,
};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, ListAlignment, ListState, Role, SharedString, Task, Window, div, list, prelude::*, px};
use readest_core::{
    cfi,
    library::lock,
    reader::{Ask, Spot},
    services::CLOUD,
    xray::{self, Ai, Data, Kept, Mention, Mentions, Order, XRay, key},
};
use std::{collections::{HashMap, HashSet}, path::PathBuf, sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration};

pub const TAB: &str = "xray";
/// A page is stayed on for so long before the book is read on.
const SETTLED: Duration = Duration::from_secs(3);
const MENTIONS: usize = 5;

/// How reading a book into its X-Ray goes. It goes on after the book is closed.
#[derive(Default)]
pub struct Update {
    pub stop: Option<Arc<AtomicBool>>,
    pub wrong: Option<String>,
    /// Where it ended and where the page was when it was too far behind to catch up by itself.
    behind: Option<(Option<u64>, String)>,
}

/// What an open book shows of it.
pub struct Seen {
    kept: Option<Arc<Kept>>,
    earlier: Option<Data>,
    /// So many batches are in `all`.
    read: usize,
    pub all: Option<Arc<XRay>>,
    kind: &'static str,
    field: Option<(Entity<Field>, gpui::Subscription)>,
    open: HashSet<String>,
    rows: ListState,
    listed: std::cell::RefCell<(usize, String)>,
    mentions: HashMap<String, Option<Mentions>>,
    /// What was looked up while the tab was there.
    word: Option<String>,
    settles: Option<Task<()>>,
    /// The names that are underlined.
    named: usize,
}

impl Default for Seen {
    fn default() -> Self {
        Self { kept: None, earlier: None, read: 0, all: None, kind: "character", field: None, open: HashSet::new(), rows: ListState::new(0, ListAlignment::Top, px(200.)), listed: Default::default(), mentions: HashMap::new(), word: None, settles: None, named: 0 }
    }
}

const TIMELINE: &str = "timeline";

fn label(kind: &str) -> &'static str {
    match kind {
        "character" => "Characters",
        "location" => "Places",
        "organization" => "Organizations",
        "artifact" => "Objects",
        "term" => "Terms",
        "event" => "Events",
        "concept" => "Concepts",
        _ => "Timeline",
    }
}

impl Readest {
    /// Something to look at.
    #[cfg(feature = "profiler")]
    pub fn sample_xray(&mut self, cx: &mut Context<Self>) {
        use xray::{Batch, Entity, Event, Fact, Quote, Relationship};
        let Some(hash) = self.reader.as_ref().map(|r| r.book.hash.clone()) else { return };
        let quote = |text: &str| vec![Quote { text: text.into(), cfi: "epubcfi(/6/6!/4/2/1:0)".into() }];
        let one = |name: &str, kind: &str, aliases: &[&str], about: &str| Entity { name: name.into(), kind: kind.into(), aliases: aliases.iter().map(|a| (*a).to_owned()).collect(), description: about.into(), facts: vec![Fact { key: "Age".into(), value: "seven".into() }], quotes: quote("Alice was beginning to get very tired."), ..Entity::default() };
        let data = Data {
            entities: vec![one("Alice", "character", &["the girl"], "A girl who follows a rabbit down a hole."), one("White Rabbit", "character", &["Rabbit"], "He is late, and has a watch."), one("Dinah", "character", &[], "Alice's cat."), one("Rabbit-hole", "location", &[], "Where it begins.")],
            relationships: vec![Relationship { source: "Alice".into(), target: "White Rabbit".into(), kind: "follows".into(), quotes: Vec::new() }],
            events: vec![Event { summary: "Alice falls down the rabbit-hole.".into(), quotes: quote("Down, down, down.") }],
        };
        let _ = Kept::change(&self.book_folder(&hash), |k| {
            k.batches = vec![Batch { position: 1, end_cfi: "epubcfi(/6/2!/4)".into(), data }];
            true
        });
        self.set(|s| {
            s.dictionary_settings.xray_inline = true;
            s.dictionary_settings.provider_enabled.insert(readest_core::dictionary::XRAY.into(), true);
        });
        self.read_xray(cx);
    }

    /// Who is asked for it: the one chosen, or else who explains words.
    pub fn xray_ai(&self) -> Option<SharedString> {
        let all = self.ais();
        let chosen = self.settings.dictionary_settings.xray_translator_id.as_deref();
        all.iter().find(|a| Some(&*a.0) == chosen).map(|a| a.0.clone()).or_else(|| self.dictionary_ai())
    }

    /// Only the reader's own services take over from one another.
    pub fn xray_can_retry(&self) -> bool {
        self.xray_ai().is_some_and(|a| a != CLOUD) && self.ais().iter().filter(|a| a.0 != CLOUD).count() > 1
    }

    pub fn xray_ais(&self) -> Vec<Ai> {
        let Some(first) = self.xray_ai() else { return Vec::new() };
        if first == CLOUD {
            let cloud = self.sync.cloud.clone();
            return vec![Ai { name: CLOUD.into(), ask: Arc::new(move |system, user, most| cloud.ask_ai("xray", system, user, most).map_err(|e| e.to_string())) }];
        }
        let own: Vec<_> = self.settings.ais().cloned().collect();
        let at = own.iter().position(|s| *s.id == *first).unwrap_or(0);
        let more = if self.settings.dictionary_settings.xray_fallback { own.len() } else { 1 };
        own[at..].iter().chain(&own[..at]).take(more).map(|s| {
            let s = s.clone();
            Ai { name: format!("{}\n{}", s.base_url, s.model), ask: Arc::new(move |system, user, most| s.chat_json(system, user, most)) }
        }).collect()
    }

    fn xray_tool(&self) -> bool {
        self.settings.annotation_toolbar_items.iter().any(|i| i == "xray")
    }

    /// Whether the panel has a tab for it.
    pub fn xray_shows(&self) -> bool {
        self.settings.dictionary_settings.is_on(readest_core::dictionary::XRAY) || self.xray_tool()
    }

    fn xray_on(&self) -> bool {
        let d = &self.settings.dictionary_settings;
        !self.ais().is_empty() && (self.xray_shows() || d.xray_auto_update || d.xray_inline)
    }

    /// The panel is open at its tab: what is looked up goes there.
    pub fn xray_docks(&self) -> bool {
        self.reader.as_ref().is_some_and(|r| r.notebook.open) && self.settings.notebook_active_tab == TAB
    }

    fn book_folder(&self, hash: &str) -> PathBuf {
        lock(&self.library).book_dir(hash)
    }

    /// The books of the series with a lower number, in order: none without a number, so that no later one tells too much.
    fn earlier_in_series(&self) -> Vec<String> {
        let Some(book) = self.reader.as_ref().map(|r| &r.book) else { return Vec::new() };
        let number = |b: &readest_core::library::Book| b.series().and_then(|(name, at)| Some((name.trim().to_owned(), at?.trim().parse::<f64>().ok()?)));
        let Some((series, at)) = number(book) else { return Vec::new() };
        let library = lock(&self.library);
        let mut all: Vec<(f64, String)> = library.books().filter(|b| b.deleted_at.is_none()).filter_map(|b| {
            let (name, n) = number(b)?;
            (name == series && n < at).then(|| (n, b.hash.clone()))
        }).collect();
        all.sort_by(|a, b| a.0.total_cmp(&b.0));
        all.into_iter().map(|b| b.1).collect()
    }

    /// Reads what is kept of the open book, away from the window, and then shows it.
    pub fn read_xray(&mut self, cx: &mut Context<Self>) {
        let Some(hash) = self.reader.as_ref().map(|r| r.book.hash.clone()) else { return };
        let dir = self.book_folder(&hash);
        let earlier: Vec<PathBuf> = self.earlier_in_series().iter().map(|h| self.book_folder(h)).collect();
        let work = apart(move || (Kept::open(&dir), xray::series(&earlier.iter().map(|d| Kept::open(d)).collect::<Vec<_>>())));
        cx.spawn(async move |this, cx| {
            let Ok((kept, earlier)) = work.await else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some(r) = this.reader.as_mut().filter(|r| r.book.hash == hash) {
                    (r.xray.kept, r.xray.earlier) = (Some(Arc::new(kept)), earlier);
                    r.xray.read = usize::MAX;
                    this.see_xray(cx);
                }
            });
        }).detach();
    }

    /// What is known by the page that is read, or in all of the book.
    pub fn see_xray(&mut self, cx: &mut Context<Self>) {
        let free = self.settings.xray_spoiler_free;
        let inline = self.settings.dictionary_settings.xray_inline && !self.ais().is_empty();
        let Some(r) = &mut self.reader else { return };
        let x = &mut r.xray;
        let Some(kept) = x.kept.clone() else { return };
        let read = kept.read_by(Some(&*r.place).filter(|_| free));
        if read != x.read {
            x.read = read;
            let own = (read > 0).then(|| XRay::of(kept.batches[..read].iter().map(|b| &b.data)));
            x.all = match (&own, &x.earlier) {
                (_, None) => own,
                (own, Some(earlier)) => Some(own.clone().unwrap_or_default().with_series(earlier)),
            }.map(Arc::new);
            x.listed.take();
            x.mentions.clear();
            let word = x.word.clone();
            if let Some(word) = word {
                self.xray_goes_to(&word, cx);
            }
            cx.notify();
        }
        let Some(r) = &mut self.reader else { return };
        let names: Vec<String> = r.xray.all.iter().filter(|_| inline).flat_map(|x| x.entities()).flat_map(|e| e.names().cloned()).collect();
        if names.len() != r.xray.named {
            r.xray.named = names.len();
            r.ask(Ask::Names(names));
        }
    }

    /// After a book was opened, or a setting of it changed.
    pub fn start_xray(&mut self, cx: &mut Context<Self>) {
        let there = self.reader.as_ref().is_some_and(|r| r.xray.kept.is_some());
        if there {
            self.see_xray(cx);
        } else if self.xray_on() {
            self.read_xray(cx);
        }
        self.xray_settles(cx);
    }

    /// The page is another: what is known by there is shown, and the book is read on once the page was stayed on.
    pub fn xray_moved(&mut self, cx: &mut Context<Self>) {
        if self.reader.as_ref().is_some_and(|r| r.xray.kept.is_some()) {
            self.see_xray(cx);
            self.xray_settles(cx);
        }
    }

    fn xray_settles(&mut self, cx: &mut Context<Self>) {
        let on = self.settings.dictionary_settings.xray_auto_update && !self.ais().is_empty();
        let Some(r) = &mut self.reader else { return };
        r.xray.settles = on.then(|| cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SETTLED).await;
            let _ = this.update(cx, |this, cx| this.update_xray(true, cx));
        }));
    }

    pub fn xray_runs(&self) -> bool {
        self.reader.as_ref().and_then(|r| self.xrays.get(&r.book.hash)).is_some_and(|u| u.stop.is_some())
    }

    pub fn stop_xray(&mut self, cx: &mut Context<Self>) {
        if let Some(stop) = self.reader.as_ref().and_then(|r| self.xrays.get_mut(&r.book.hash)).and_then(|u| u.stop.take()) {
            stop.store(true, Relaxed);
        }
        cx.notify();
    }

    /// Reads the book into its X-Ray up to the page, or to its end where spoilers are wanted. `along` is while reading on.
    pub fn update_xray(&mut self, along: bool, cx: &mut Context<Self>) {
        let (ais, free) = (self.xray_ais(), self.settings.xray_spoiler_free);
        let Some(r) = self.reader.as_ref().filter(|r| !r.place.is_empty() && !ais.is_empty()) else { return };
        let hash = r.book.hash.clone();
        let end = r.xray.kept.as_ref().and_then(|k| k.end());
        let update = self.xrays.entry(hash.clone()).or_default();
        if update.stop.is_some() {
            return;
        }
        // Found too far behind, the book isn't read for that again until something moves back.
        if along && update.behind.as_ref().is_some_and(|b| b.0 == end && cfi::compare(&r.place, &b.1).is_ge()) {
            return;
        }
        let stop = Arc::new(AtomicBool::new(false));
        *update = Update { stop: Some(stop.clone()), ..Update::default() };
        let lang = r.languages.first().cloned().unwrap_or_default();
        let into = Some(self.settings.translate_target_lang.clone()).filter(|l| !l.is_empty()).unwrap_or_else(crate::words::own_lang);
        let earlier = r.xray.earlier.iter().flat_map(|d| &d.entities).map(|e| e.name.clone()).collect();
        let place = r.place.clone();
        let order = Order {
            file: r.path.clone(), dir: lock(&self.library).book_dir(&hash), title: r.book.title.clone(), author: r.book.author.clone(), lang, into, here: place.clone(), whole: !along && !free, along,
            most: self.settings.dictionary_settings.xray_max_output_tokens.filter(|m| *m > 0), earlier, ais,
        };
        let (sender, mut told) = futures::channel::mpsc::unbounded();
        let (stops, of) = (stop.clone(), hash.clone());
        std::thread::spawn(move || {
            let done = xray::update(order, &stops, || drop(sender.unbounded_send(None)));
            let _ = sender.unbounded_send(Some(done));
        });
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(news) = told.next().await {
                let _ = this.update(cx, |this, cx| {
                    if let Some((done, wrong)) = news {
                        // It may have been stopped, and begun again.
                        if let Some(u) = this.xrays.get_mut(&of).filter(|u| u.stop.as_ref().is_none_or(|s| Arc::ptr_eq(s, &stop))) {
                            *u = Update { stop: None, wrong, behind: done.behind.then(|| (end, place.clone())) };
                        }
                        if done.saved > 0 {
                            this.sync.ask(readest_core::sync::Do::BookData(of.clone()));
                        }
                    } else if this.reader.as_ref().is_some_and(|r| r.book.hash == of) {
                        this.read_xray(cx);
                    }
                    cx.notify();
                });
            }
        }).detach();
        cx.notify();
    }

    pub fn clear_xray(&mut self, cx: &mut Context<Self>) {
        self.stop_xray(cx);
        let Some(hash) = self.reader.as_ref().map(|r| r.book.hash.clone()) else { return };
        if let Err(e) = Kept::clear(&self.book_folder(&hash)) {
            return self.say(e, true, cx);
        }
        self.sync.ask(readest_core::sync::Do::BookData(hash));
        self.read_xray(cx);
    }

    /// What is looked up while the tab is there: its entry, or where the book mentions it.
    pub fn dock_xray(&mut self, word: String, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reader {
            r.xray.word = Some(word.clone());
        }
        self.xray_goes_to(&word, cx);
    }

    fn xray_goes_to(&mut self, word: &str, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let Some(entity) = r.xray.all.as_ref().and_then(|x| x.find(word)) else { return cx.notify() };
        let (name, kind) = (entity.name.clone(), xray::TYPES.into_iter().find(|k| *k == entity.kind));
        r.xray.kind = kind.unwrap_or("character");
        self.xray_filter(name, cx);
    }

    fn xray_filter(&mut self, text: String, cx: &mut Context<Self>) {
        self.xray_field(cx);
        if let Some((field, _)) = self.reader.as_ref().and_then(|r| r.xray.field.as_ref()) {
            field.update(cx, |f, cx| f.set(text, cx));
        }
        cx.notify();
    }

    fn xray_field(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.reader.as_mut().filter(|r| r.xray.field.is_none()) else { return };
        let field = cx.new(|cx| Field::new("Search", cx));
        let typed = cx.subscribe(&field, |_, _, _: &Typed, cx| cx.notify());
        r.xray.field = Some((field, typed));
    }

    /// The tab was opened.
    pub fn show_xray(&mut self, cx: &mut Context<Self>) {
        self.xray_field(cx);
        self.read_xray(cx);
    }

    /// It is left: opened again, it begins with all of it, and what went wrong was seen.
    pub fn leave_xray(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        r.xray.word = None;
        if let Some((field, _)) = &r.xray.field {
            field.update(cx, |f, cx| f.set(String::new(), cx));
        }
        if let Some(u) = self.xrays.get_mut(&r.book.hash) {
            u.wrong = None;
        }
    }

    /// Where the book mentions these names, once that is found.
    fn mentions(&mut self, names: Vec<String>, cx: &mut Context<Self>) {
        let free = self.settings.xray_spoiler_free;
        let Some(r) = &mut self.reader else { return };
        let of = names.join("\0");
        if r.place.is_empty() || r.xray.mentions.contains_key(&of) {
            return;
        }
        r.xray.mentions.insert(of.clone(), None);
        let (path, place, hash) = (r.path.clone(), Some(r.place.clone()).filter(|_| free), r.book.hash.clone());
        let work = apart(move || xray::mentions(&path, &names, place.as_deref(), MENTIONS));
        cx.spawn(async move |this, cx| {
            let found = work.await.ok().and_then(Result::ok).unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                if let Some(r) = this.reader.as_mut().filter(|r| r.book.hash == hash) {
                    r.xray.mentions.insert(of, Some(found));
                    r.xray.rows.remeasure();
                }
                cx.notify();
            });
        }).detach();
    }

    pub fn go_to_quote(&mut self, cfi: String, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reader {
            r.close_popups();
        }
        if self.slim {
            self.close_notebook(cx);
        }
        self.ask(Ask::Go(Spot::Cfi(cfi)));
        cx.notify();
    }

    fn go_to_mention(&mut self, mention: Mention, cx: &mut Context<Self>) {
        let Some(path) = self.reader.as_ref().map(|r| r.path.clone()) else { return };
        let work = apart(move || xray::place_of(&path, &mention));
        cx.spawn(async move |this, cx| {
            if let Ok(Ok(place)) = work.await {
                let _ = this.update(cx, |this, cx| this.go_to_quote(place, cx));
            }
        }).detach();
    }

    fn quote_line(&self, i: usize, text: &str) -> gpui::Stateful<Div> {
        let t = self.theme;
        div().id(("quote", i)).role(Role::Button).aria_label("Jump to quote").min_h_8().w_full().rounded_md().px(px(6.)).py_1().text_sm().italic().text_color(t.faint(0.75)).cursor_pointer().hover(move |s| s.bg(t.base300.opacity(0.6))).child(ui::said(xray::in_quotes(text)))
    }

    /// The first time and the latest that the book has these names.
    fn mention_list(&self, names: &[&String], cx: &mut Context<Self>) -> Option<Div> {
        let of: Vec<String> = names.iter().map(|n| (*n).clone()).collect();
        let r = self.reader.as_ref()?;
        let Some(found) = r.xray.mentions.get(&of.join("\0")) else {
            let this = cx.entity().downgrade();
            cx.defer(move |cx| _ = this.update(cx, |this, cx| this.mentions(of, cx)));
            return None;
        };
        let found = found.as_ref().filter(|f| f.count > 0)?;
        Some(div().w_full().child(div().text_xs().text_color(self.theme.faint(0.6)).flex().gap_1().child("Mentions").child(format!("· {}", found.count)))
            .child(div().mt_1().flex().flex_col().gap_1().children(found.some.iter().enumerate().map(|(i, m)| {
                let to = m.clone();
                self.quote_line(i, &m.text).on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.go_to_mention(to.clone(), cx);
                }))
            }))))
    }

    /// Why the last update failed, or that the rest is left to the reader.
    fn xray_notes(&self) -> Option<Div> {
        let (t, u) = (self.theme, self.xrays.get(&self.reader.as_ref()?.book.hash)?);
        if u.wrong.is_none() && u.behind.is_none() {
            return None;
        }
        Some(div().flex().flex_col().gap_2().items_center().text_sm().text_center()
            .children(u.wrong.clone().map(|w| div().text_color(t.error()).child(SharedString::from(w))))
            .children(u.behind.is_some().then(|| div().text_color(t.faint(0.7)).child("X-Ray is behind your page. Update X-Ray to catch up."))))
    }

    /// In place of an entry, or of the whole tab while there is nothing: how it stands, and the way to update it.
    pub fn xray_status(&self, word: Option<&String>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (t, runs) = (self.theme, self.xray_runs());
        let (can, there) = (!self.ais().is_empty(), self.reader.as_ref().is_some_and(|r| r.xray.all.is_some()));
        let text = match (can, self.settings.xray_spoiler_free, there) {
            (false, ..) => "Sign in to use it.",
            (_, false, true) => "No X-Ray match found.",
            (_, false, false) => "X-Ray reads the whole book, spoilers included.",
            (_, true, true) => "No X-Ray match found up to your current location.",
            _ => "X-Ray uses only what you have read.",
        };
        let button = can.then(|| {
            div().flex().flex_col().items_center().gap_2()
                .child(ui::bare_plate(if runs { "Stop" } else { "Update X-Ray" }.into(), t.text, t.base100, &t).id("Update X-Ray").h_8().px_3().gap_2().when(runs, |el| el.child(ui::turning("RiLoader2Line", 14., t.solid, window, &t))).child(if runs { "Stop" } else { "Update X-Ray" })
                    .on_click(cx.listener(move |this, _, _, cx| if runs { this.stop_xray(cx) } else { this.update_xray(false, cx) })))
                .children(self.xray_notes())
        });
        div().size_full().flex().flex_col().items_center().justify_center().gap_4().px_4().py_3().text_center()
            .child(div().text_sm().text_color(t.faint(0.7)).child(text)).children(button).children(word.and_then(|w| self.mention_list(&[w], cx)))
    }

    /// What is done to it, in the panel's header.
    pub fn xray_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<Div> {
        self.reader.as_ref()?.xray.all.as_ref()?;
        let (t, runs) = (self.theme, self.xray_runs());
        let open = self.menu == Some(Menu::XRay);
        Some(div().relative().flex().items_center().gap_1()
            .when(runs, |el| el.child(ui::turning("RiLoader2Line", 14., t.text, window, &t)))
            .child(self.bar_icon("PiDotsThreeVerticalBold", 18., "More actions", Menu::XRay, t.text, cx))
            .when(open, |el| el.child(ui::drop_by(4., gpui::Anchor::TopRight, ui::menu(&t).min_w(px(180.))
                .child(self.pick(if runs { "Stop" } else { "Update X-Ray" }, if runs { "MdStop" } else { "LuRefreshCw" }, cx, move |this, _, cx| if runs { this.stop_xray(cx) } else { this.update_xray(false, cx) }))
                .child(self.pick("Clear X-Ray", "LuTrash2", cx, |this, _, _| this.dialog = Some(Dialog::ClearXRay)))))))
    }

    pub fn render_clear_xray(&self, cx: &mut Context<Self>) -> AnyElement {
        self.asks("Clear X-Ray", "Clear the X-Ray of this book?".into(), ("Clear", crate::theme::WARNING.map(crate::theme::hsla)), cx, |this, _, cx| this.clear_xray(cx)).into_any_element()
    }

    fn entity_card(&self, all: &XRay, entity: &xray::Entity, alone: bool, cx: &mut Context<Self>) -> AnyElement {
        let (t, name) = (self.theme, key(&entity.name));
        let open = alone || self.reader.as_ref().is_some_and(|r| r.xray.open.contains(&name));
        let point = |i: usize| div().id(("fact", i)).flex().gap_2().child(div().flex_none().child("•"));
        let inside = open.then(|| {
            let links = all.links_of(entity);
            let facts = entity.facts.iter().enumerate().map(|(i, f)| point(i).child(div().min_w_0().child(ui::said(format!("{}: {}", f.key, f.value)))));
            let from = entity.facts.len();
            let links = links.into_iter().enumerate().map(|(i, (link, other))| {
                let to = other.map(|o| o.name.clone());
                let text = ui::said(format!("{} · {} · {}", link.source, link.kind, link.target));
                point(from + i).child(div().min_w_0().when(to.is_some(), |el| el.underline()).child(text)).when_some(to, |el, to| el.role(Role::Button).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.xray_goes_to(&to, cx);
                })))
            });
            let lines: Vec<_> = facts.chain(links).collect();
            div().mt_2().flex().flex_col().gap_2()
                .children((!entity.aliases.is_empty()).then(|| div().child(ui::said(format!("{}: {}", said("Also known as"), entity.aliases.join(", "))))))
                .child(div().pl_1().flex().flex_col().gap_1().children(lines))
        });
        let mentions = open.then(|| self.mention_list(&entity.names().collect::<Vec<_>>(), cx)).flatten();
        let toggles = name.clone();
        div().px_3().pb_2().child(div().rounded_lg().border_1().border_color(if t.eink { t.text } else { t.faint(0.1) }).px_3().py_2()
            .child(div().id(SharedString::from(name.clone())).role(Role::Button).aria_label(entity.name.clone()).cursor_pointer().flex().items_start().justify_between().gap_2()
                .child(div().min_w_0().flex_1().child(div().font_weight(FontWeight::SEMIBOLD).child(ui::said(entity.name.clone()))).when(!entity.description.is_empty(), |el| el.child(div().mt(px(2.)).child(ui::said(entity.description.clone())))))
                .child(div().mt_1().flex_none().child(ui::turns(SharedString::from(format!("xray {name}")), icon("FiChevronDown", 16., t.text), if open { 0.5 } else { 0. }, &t)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(x) = this.reader.as_mut().map(|r| &mut r.xray) {
                        if !x.open.remove(&toggles) {
                            x.open.insert(toggles.clone());
                        }
                        x.rows.remeasure();
                    }
                    cx.notify();
                })))
            .child(ui::at_times(SharedString::from(format!("facts {name}")), inside.map(|body| div().child(body).children(mentions))))).into_any_element()
    }

    /// The panel's tab: who and what the book is about.
    pub fn render_xray(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let Some(r) = &self.reader else { return div() };
        let (x, free) = (&r.xray, self.settings.xray_spoiler_free);
        let switch = div().flex().items_center().justify_between().gap_2().text_sm().child("Spoiler-Free").child(ui::switch_if(true, true, "Spoiler-Free", free, &t).on_click(cx.listener(move |this, _, _, cx| {
            this.set(|s| s.xray_spoiler_free = !free);
            this.see_xray(cx);
            cx.notify();
        })));
        let around = div().flex_1().min_h_0().flex().flex_col();
        let Some(all) = x.all.clone() else {
            return around.child(div().flex_none().px_3().py_2().child(switch)).child(div().flex_1().min_h_0().child(self.xray_status(x.word.as_ref(), window, cx)));
        };
        let query = x.field.as_ref().map(|f| f.0.read(cx).text().trim().to_owned()).unwrap_or_default();
        let filter = query.to_lowercase();
        let count = |kind: &str| all.entities().filter(|e| e.kind == kind).count();
        let kinds: Vec<(&'static str, usize)> = xray::TYPES.into_iter().map(|k| (k, count(k))).filter(|k| k.1 > 0).chain([(TIMELINE, all.events.len())]).collect();
        let shown = kinds.iter().find(|k| k.0 == x.kind).unwrap_or(&kinds[0]).0;
        let chips = filter.is_empty().then(|| div().flex().flex_wrap().gap_1().children(kinds.iter().map(|&(kind, n)| {
            let on = kind == shown;
            div().id(kind).role(Role::Button).aria_label(label(kind)).aria_selected(on).min_h_8().flex_none().px_2().rounded_md().capsule().flex().items_center().gap_1().text_xs().cursor_pointer().fades(t)
                .map(|el| if on { el.bg(t.base300.opacity(0.85)).lined(&t) } else { el.hover(move |s| s.bg(t.base300.opacity(0.5))) })
                .child(label(kind)).child(div().text_color(t.faint(0.6)).child(n.to_string()))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(r) = &mut this.reader {
                        r.xray.kind = kind;
                    }
                    cx.notify();
                }))
        })));
        let search = x.field.as_ref().map(|f| ui::input(&f.0, &t).h_8().py(px(5.)));
        let top = div().flex_none().px_3().py_2().flex().flex_col().gap_2().child(switch).children(search).children(chips);
        let some: Vec<usize> = if !filter.is_empty() {
            all.entities().enumerate().filter(|(_, e)| e.names().any(|n| n.to_lowercase().contains(&filter))).map(|e| e.0).collect()
        } else if shown == TIMELINE {
            (0..all.events.len()).collect()
        } else {
            all.entities().enumerate().filter(|(_, e)| e.kind == shown).map(|e| e.0).collect()
        };
        let events = filter.is_empty() && shown == TIMELINE;
        let body = if some.is_empty() && !filter.is_empty() {
            div().px_3().pb_3().children(self.mention_list(&[&query], cx))
        } else {
            // Each list begins at its top.
            let of = if filter.is_empty() { shown.to_owned() } else { format!("?{filter}") };
            let of = (some.len(), of);
            if *x.listed.borrow() != of || x.rows.item_count() != some.len() {
                x.rows.reset(some.len());
                x.listed.replace(of);
            }
            let alone = !filter.is_empty() && some.len() == 1;
            let lines = list(x.rows.clone(), cx.processor(move |this, i: usize, _, cx| {
                let Some(&at) = some.get(i) else { return div().into_any_element() };
                if !events {
                    return all.entities().nth(at).map_or_else(|| div().into_any_element(), |e| this.entity_card(&all, e, alone, cx));
                }
                let Some(event) = all.events.get(at) else { return div().into_any_element() };
                let quotes = event.quotes.iter().enumerate().map(|(i, q)| {
                    let to = q.cfi.clone();
                    this.quote_line(i, &q.text).on_click(cx.listener(move |this, _, _, cx| this.go_to_quote(to.clone(), cx)))
                });
                div().id(("event", at)).px_3().pb_2().child(div().border_l_1().border_color(this.theme.faint(0.2)).pl_3().child(ui::said(event.summary.clone())).child(div().mt_1().flex().flex_col().gap_1().children(quotes))).into_any_element()
            }));
            div().relative().size_full().child(lines.size_full()).child(ui::scroll_bar("xray-bar", Scroll::List(x.rows.clone()), ui::Bar::Plain))
        };
        around.child(top).child(div().flex_1().min_h_0().child(body)).children(self.xray_notes().map(|n| div().flex_none().px_3().pb_2().child(n)))
    }
}
