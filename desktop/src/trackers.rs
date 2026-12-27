//! How far a book is read and its highlights, sent to Hardcover, NeoDB and Notion while it is read; and Link Book, which says
//! which book it is there (Readest's useHardcoverSync.ts, useNeoDBSync.ts, useNotionSync.ts and their dialogs).

use crate::{
    Readest,
    catalogs::decoded,
    dialogs::Dialog,
    field::{Field, Typed},
    integrations::apart,
    reader::Reader,
    theme,
    ui::{self, card, icon},
};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, ObjectFit, RenderImage, Role, SharedString, Subscription, Task, div, img, prelude::*, px};
use readest_core::{
    flow, passing, trackers::notion,
    library::{Note, Shared, lock, now},
    reader::Ask,
    trackers::{anilist, Account, Done, Fail, Found, Job, Tracker},
    web,
};
use serde_json::Value;
use std::{collections::HashMap, sync::{Arc, Mutex}, time::Duration};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum What {
    Progress,
    Notes,
}

impl What {
    fn flow(self) -> flow::What {
        match self { Self::Progress => flow::What::Progress, Self::Notes => flow::What::Notes }
    }
}

/// One at a time: two would each send what the other is sending.
static ONE: Mutex<()> = Mutex::new(());

/// Which book is meant there, being looked for.
pub struct Linking {
    tracker: Tracker,
    hash: String,
    title: SharedString,
    linked: Option<Value>,
    field: Entity<Field>,
    busy: bool,
    error: Option<SharedString>,
    found: Option<Vec<Found>>,
    covers: HashMap<String, Arc<RenderImage>>,
    _typed: Subscription,
}

/// All that a job needs, to be taken along to another thread.
struct Errand {
    library: Shared,
    account: Account,
    book: readest_core::library::Book,
    contents: Arc<Vec<readest_core::epub::TocItem>>,
}

impl Errand {
    fn of(library: &Shared, account: Account, r: &Reader) -> Self {
        Self { library: library.clone(), account, book: r.book.clone(), contents: r.contents.clone() }
    }

    fn run<T>(&self, tracker: Tracker, (by_hand, pulls, what): (bool, bool, flow::What), does: impl FnOnce(&Job) -> Result<T, Fail>) -> Result<(Option<Value>, T), Fail> {
        let _one = ONE.lock();
        let (notes, link, dir, finished) = {
            let mut library = lock(&self.library);
            let open = library.open_book(&self.book.hash)?;
            let config = open.config();
            let found = (config.booknotes.clone(), tracker.link(&self.account, config.rest.get(tracker.key()), &self.book));
            drop(config);
            let finished = anilist::chapter_of(&self.book).filter(|_| tracker == Tracker::AniList).map_or(0., |c| anilist::finished(&c.0, library.rows()));
            (found.0, found.1, library.book_dir(&self.book.hash), finished)
        };
        let chapter = |n: &Note| {
            let section = readest_core::cfi::section(&n.cfi)?;
            self.contents.iter().rev().find(|c| c.section <= section).map(|c| c.label.clone())
        };
        let job = Job { account: &self.account, book: &self.book, notes: &notes, progress: self.book.progress, link: link.clone(), dir: &dir, by_hand, finished, chapter: &chapter };
        let done = does(&job);
        if !matches!(done, Err(Fail::Unmatched(_))) {
            flow::told(tracker.key(), pulls, what, Some(&self.book.title), &done);
        }
        Ok((link, done?))
    }

    /// Remembers which book it is there, unless the reader chose another meanwhile.
    fn keep(&self, tracker: Tracker, was: Option<Value>, link: Option<Value>) {
        let Some(link) = link.filter(|l| was.as_ref() != Some(l)) else { return };
        if tracker == Tracker::AniList {
            return link_series(&self.library, &self.book, Some(link), was);
        }
        let Ok(open) = lock(&self.library).open_book(&self.book.hash) else { return };
        let is = tracker.link(&self.account, open.config().rest.get(tracker.key()), &self.book);
        if is == was || is.is_some_and(|i| i["uuid"] == link["uuid"] && i["bookId"] == link["bookId"]) {
            open.config().rest.insert(tracker.key().into(), link);
            let _ = open.save();
        }
    }
}

/// AniList knows series, whose links are in the settings. `was`: only if it is still that one.
fn link_series(library: &Shared, book: &readest_core::library::Book, link: Option<Value>, was: Option<Value>) {
    let Some((series, _)) = anilist::chapter_of(book) else { return };
    lock(library).set(|s| {
        let all = s.anilist.rest.entry("series").or_insert_with(|| serde_json::json!({}));
        let Some(all) = all.as_object_mut().filter(|a| was.is_none() || a.get(&series).is_some_and(|l| Some(&l["mediaId"]) == was.as_ref().map(|w| &w["mediaId"]))) else { return };
        match link { Some(link) => drop(all.insert(series, link)), None => drop(all.remove(&series)) }
    });
}

impl Readest {
    /// The place or the notes are others: they are sent once that is quiet, where the reader wants it.
    pub fn track_book(&mut self, what: What, cx: &mut Context<Self>) {
        for tracker in Tracker::ALL {
            let auto = tracker == Tracker::Notion || tracker.of(&self.settings).auto_sync;
            if !auto || !tracker.is_on(&self.settings) || tracker == Tracker::Notion && what == What::Progress || what == What::Notes && !tracker.has_notes() {
                continue;
            }
            // NeoDB's servers are run by volunteers.
            let quiet = Duration::from_secs(match (tracker, what) { (Tracker::Notion, _) => 5, (Tracker::NeoDb | Tracker::Pagebound, What::Progress) => 60, _ => 10 });
            let waits = cx.spawn(async move |this, cx| {
                cx.background_executor().timer(quiet).await;
                let _ = this.update(cx, |this, cx| this.send_tracked(tracker, what, false, cx));
            });
            if let Some(r) = &mut self.reader {
                r.links.tracked.insert((tracker, what), waits);
            }
        }
    }

    /// What still waits is sent now: the book is closed.
    pub fn track_last(&mut self) {
        let Some(r) = &mut self.reader else { return };
        for ((tracker, what), _) in r.links.tracked.drain().collect::<Vec<_>>() {
            let errand = Errand::of(&self.library, tracker.of(&self.settings).clone(), r);
            std::thread::spawn(move || {
                if let Ok((was, done)) = errand.run(tracker, (false, false, what.flow()), |job| match what { What::Progress => tracker.progress(job), What::Notes => tracker.notes(job) }) {
                    errand.keep(tracker, was, done.link);
                }
            });
        }
    }

    fn send_tracked(&mut self, tracker: Tracker, what: What, says: bool, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        r.links.tracked.remove(&(tracker, what));
        let errand = Errand::of(&self.library, tracker.of(&self.settings).clone(), r);
        let sent = apart(move || -> Result<Done, Fail> {
            let (was, mut done) = errand.run(tracker, (says, false, what.flow()), |job| match what { What::Progress => tracker.progress(job), What::Notes => tracker.notes(job) })?;
            errand.keep(tracker, was, done.link.take());
            done.failed.take().map_or(Ok(done), Err)
        });
        cx.spawn(async move |this, cx| {
            let sent = sent.await.unwrap_or_else(|_| Err(Fail::Other("stopped".into())));
            let _ = this.update(cx, |this, cx| match sent {
                Ok(done) => {
                    // Another thread wrote there, too.
                    this.reset();
                    this.set(|s| tracker.of_mut(s).last_synced_at = now());
                    if says {
                        this.say(done.says, false, cx);
                    } else if tracker == Tracker::AniList && !done.says.is_empty() {
                        this.hint(done.says, cx);
                    }
                }
                Err(e) if says => this.say(match (&e, what) {
                    (Fail::Refused, _) => e.to_string(),
                    (_, What::Progress) => format!("{} progress sync failed: {e}", tracker.name()),
                    (_, What::Notes) => format!("{} notes sync failed: {e}", tracker.name()),
                }, true, cx),
                Err(Fail::Unmatched(_)) if tracker == Tracker::AniList => {}
                Err(e) => eprintln!("{}: {e}", tracker.name()),
            });
        }).detach();
    }

    /// Asks where the book is there. The reader is asked before the page is left: it may be behind.
    fn pull_tracked(&mut self, tracker: Tracker, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        let errand = Errand::of(&self.library, tracker.of(&self.settings).clone(), r);
        let hash = r.book.hash.clone();
        let found = apart(move || {
            let (was, (link, there)) = errand.run(tracker, (true, true, flow::What::Progress), |job| tracker.pull(job))?;
            errand.keep(tracker, was, Some(link));
            Ok(there)
        });
        cx.spawn(async move |this, cx| {
            let found = found.await.unwrap_or_else(|_| Err(Fail::Other("stopped".into())));
            let _ = this.update(cx, |this, cx| {
                let Some(r) = this.reader.as_ref().filter(|r| r.book.hash == hash) else { return };
                match found {
                    Ok(None) => this.say(format!("{} has no reading progress for this book.", tracker.name()), false, cx),
                    Ok(Some(there)) => {
                        let part = there.now / there.of;
                        // As it is sent: a page here is so much of a page there.
                        let sent = r.book.progress.filter(|p| p.1 > 0.).map(|p| (p.0 / p.1 * there.of).round().max(1.));
                        if sent == Some(there.now) {
                            return this.hint("Reading Progress Synced", cx);
                        }
                        let percent = format!("{:.2}", part * 100.);
                        let says = if there.is_pages { format!("Page {} of {} ({percent}%)", there.now, there.of) } else { format!("Approximately {percent}%") };
                        this.dialog = Some(Dialog::Pulled(tracker, says, part));
                        cx.notify();
                    }
                    Err(e @ Fail::Refused) => this.say(e.to_string(), true, cx),
                    Err(e) => this.say(format!("{} progress sync failed: {e}", tracker.name()), true, cx),
                }
            });
        }).detach();
    }

    pub fn render_pull(&self, tracker: Tracker, says: &str, part: f64, cx: &mut Context<Self>) -> AnyElement {
        self.asks("Sync Conflict", format!("{}: {says}", tracker.name()), ("Go to Location", theme::WARNING.map(theme::hsla)), cx, move |this, _, cx| {
            if let Some(r) = &this.reader {
                r.ask(Ask::Fraction(part));
            }
            this.hint("Reading Progress Synced", cx);
        })
    }

    pub fn track_items(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let mut out = Vec::new();
        for tracker in Tracker::ALL.into_iter().filter(|t| t.is_on(&self.settings)) {
            let (name, fold) = match tracker { Tracker::Hardcover => ("Hardcover Sync", ["Push Progress", "Pull Progress", "Push Notes", "Link Book"]), Tracker::NeoDb => ("NeoDB Sync", ["Push Progress", "", "Push Notes", "Link Book"]), Tracker::Notion => ("Notion Sync", ["", "", "Push Notes", ""]), Tracker::Pagebound => ("Pagebound Sync", ["Push Progress", "", "", "Link Book"]), Tracker::AniList => ("AniList Sync", ["Push Progress", "", "", "Link Series"]) };
            if tracker == Tracker::AniList && self.reader.as_ref().is_none_or(|r| anilist::chapter_of(&r.book).is_none()) {
                continue;
            }
            let linked = self.linked_to(tracker).and_then(|l| l["title"].as_str().map(str::to_owned)).unwrap_or_default();
            out.extend(self.folded(name, cx, |cx| fold.into_iter().filter(|f| !f.is_empty()).map(|label| {
                let line = self.pick(label, "", cx, move |this, _, cx| match label {
                    "Push Progress" => this.send_tracked(tracker, What::Progress, true, cx),
                    "Pull Progress" => this.pull_tracked(tracker, cx),
                    "Push Notes" => this.send_tracked(tracker, What::Notes, true, cx),
                    _ => this.link_book(tracker, cx),
                }).id(SharedString::from(format!("{name} {label}")));
                if !label.starts_with("Link") || linked.is_empty() { return line.into_any_element() }
                div().child(line).child(div().px_3().pb_1().max_w(px(220.)).truncate().text_xs().text_color(self.theme.faint(0.6)).child(linked.clone())).into_any_element()
            }).collect()));
        }
        out
    }

    fn linked_to(&self, tracker: Tracker) -> Option<Value> {
        let open = lock(&self.library).open_book(&self.reader.as_ref()?.book.hash).ok()?;
        let config = open.config();
        tracker.link(tracker.of(&self.settings), config.rest.get(tracker.key()), &self.reader.as_ref()?.book)
    }

    fn link_book(&mut self, tracker: Tracker, cx: &mut Context<Self>) {
        let linked = self.linked_to(tracker);
        let Some(r) = &self.reader else { return };
        let (hash, title) = (r.book.hash.clone(), r.book.title.clone());
        // An ISBN finds this very edition.
        let isbn = r.book.metadata.as_ref().and_then(|m| m["isbn"].as_str()).filter(|i| tracker == Tracker::NeoDb && !i.is_empty());
        let words = isbn.map_or_else(|| format!("{title} {}", r.book.author).trim().to_owned(), str::to_owned);
        let words = if tracker == Tracker::AniList { anilist::chapter_of(&r.book).map_or(words, |c| c.0) } else { words };
        let hint = match tracker { Tracker::NeoDb => "Search NeoDB, or paste a link", Tracker::Pagebound => "Search Pagebound", Tracker::AniList => "Search AniList", _ => "Search Hardcover" };
        let field = cx.new(|cx| {
            let mut field = Field::new(hint, cx);
            field.set(words, cx);
            field
        });
        let _typed = cx.subscribe(&field, |this, _, typed: &Typed, cx| match typed {
            Typed::Enter => this.look_for_link(cx),
            _ => cx.notify(),
        });
        self.dialog = Some(Dialog::Link(Box::new(Linking { tracker, hash, title: title.into(), linked, field, busy: false, error: None, found: None, covers: HashMap::new(), _typed })));
        self.look_for_link(cx);
    }

    fn look_for_link(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Link(l)) = &mut self.dialog else { return };
        let words = l.field.read(cx).text().trim().to_owned();
        if words.is_empty() || l.busy {
            return;
        }
        (l.busy, l.error) = (true, None);
        let (tracker, account) = (l.tracker, l.tracker.of(&self.settings).clone());
        let found = apart(move || tracker.search(&account, &words));
        cx.spawn(async move |this, cx| {
            let found = found.await.unwrap_or_else(|_| Err(Fail::Other("stopped".into())));
            let covers: Vec<String> = found.iter().flatten().filter_map(|f| f.cover.clone()).collect();
            let _ = this.update(cx, |this, cx| {
                let Some(Dialog::Link(l)) = &mut this.dialog else { return };
                l.busy = false;
                match found {
                    Ok(found) => l.found = Some(found),
                    Err(e) => l.error = Some(e.to_string().into()),
                }
                cx.notify();
            });
            for url in covers {
                let from = url.clone();
                let made = apart(move || {
                    let mut got = web::agent(false).get(&from).call().ok().filter(|g| g.status().is_success())?;
                    decoded(&got.body_mut().with_config().limit(8 << 20).read_to_vec().ok()?)
                }).await.ok().flatten();
                let goes_on = this.update(cx, |this, cx| {
                    let Some(Dialog::Link(l)) = &mut this.dialog else { return false };
                    l.covers.extend(made.map(|m| (url, m)));
                    cx.notify();
                    true
                });
                if !goes_on.unwrap_or(false) {
                    return;
                }
            }
        }).detach();
        cx.notify();
    }

    /// Says which book it is there; or that this is to be found out again.
    fn set_link(&mut self, link: Option<Value>, cx: &mut Context<Self>) {
        let Some(Dialog::Link(l)) = self.dialog.take() else { return };
        let says = match &link {
            Some(link) => format!("Linked to “{}”", link["title"].as_str().unwrap_or_default()),
            None => format!("{} link removed. The next sync will match the book again.", l.tracker.name()),
        };
        let (open, dir) = {
            let mut library = lock(&self.library);
            (library.open_book(&l.hash), library.book_dir(&l.hash))
        };
        let Ok(open) = open else { return };
        if l.tracker == Tracker::AniList {
            let book = lock(&self.library).book(&l.hash).cloned();
            if let Some(book) = book {
                link_series(&self.library, &book, link, None);
                self.reset();
            }
            return self.say(says, false, cx);
        }
        let same = |a: &Value, b: &Value| a["bookId"] == b["bookId"] && a["uuid"] == b["uuid"];
        if !l.linked.as_ref().zip(link.as_ref()).is_some_and(|(a, b)| same(a, b)) {
            l.tracker.forget(&dir);
            {
                let mut config = open.config();
                match link {
                    Some(link) => _ = config.rest.insert(l.tracker.key().into(), link),
                    None => _ = config.rest.remove(l.tracker.key()),
                }
            }
            if let Err(e) = open.save() {
                return self.say(e, true, cx);
            }
        }
        self.say(says, false, cx);
    }

    pub fn render_link(&self, l: &Linking, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let name = l.tracker.name();
        let ready = !l.busy && !l.field.read(cx).text().trim().is_empty();
        let search = if l.busy { ui::busy_plate("Search", false, t.base200, t.text, &t).cursor_default() } else if ready { ui::plate("Search", t.text, t.base100, &t) } else { ui::plate("Search", t.faint(0.1), t.faint(0.2), &t).cursor_default() };
        let rows = l.found.iter().flatten().enumerate().map(|(i, f)| {
            let same = |a: &Value| a["bookId"] == f.link["bookId"] && a["uuid"] == f.link["uuid"] && a["mediaId"] == f.link["mediaId"];
            let link = f.link.clone();
            let cover = f.cover.as_ref().and_then(|c| l.covers.get(c));
            div().id(("found", i)).role(Role::Button).aria_label(SharedString::from(f.title.clone())).w_full().px_4().py_3().flex().items_center().gap_3().cursor_pointer().hover(move |s| s.bg(t.base200.opacity(0.6)))
                .child(div().h(px(56.)).w_10().flex_none().rounded_sm().overflow_hidden().bg(t.base200).flex().items_center().justify_center().map(|el| match cover {
                    Some(c) => el.child(img(c.clone()).size_full().object_fit(ObjectFit::Cover)),
                    None => el.child(icon("MdMenuBook", 20., t.faint(0.55))),
                }))
                .child(div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::MEDIUM).child(ui::said(f.title.clone()))).child(div().truncate().text_sm().text_color(t.faint(0.65)).child(ui::said(f.about.clone()))))
                .children(l.linked.as_ref().is_some_and(same).then(|| icon("MdCheck", 20., t.text)))
                .on_click(cx.listener(move |this, _, _, cx| this.set_link(Some(link.clone()), cx)))
                .into_any_element()
        }).collect::<Vec<_>>();
        let none = l.found.as_ref().is_some_and(Vec::is_empty) && !l.busy;
        let body = div().px_6().pt_2().pb_6().flex().flex_col().gap_4()
            .child(div().text_sm().text_color(t.faint(0.7)).child(match l.tracker {
                Tracker::AniList => "Pick the manga that this series is on AniList. Its chapters are counted there as you finish them.".to_owned(),
                Tracker::Pagebound => format!("Pick the {name} book that matches “{}”. Reading progress will sync to it.", l.title),
                _ => format!("Pick the {name} book that matches “{}”. Reading progress and notes will sync to it.", l.title),
            }))
            .children(l.linked.as_ref().map(|k| {
                div().min_h(px(56.)).px_4().py_3().flex().items_center().gap_3().rounded_lg().border_1().border_color(t.base200)
                    .child(div().flex_1().min_w_0().child(div().text_xs().text_color(t.faint(0.65)).child("Currently linked")).child(div().truncate().font_weight(FontWeight::MEDIUM).child(ui::said(k["title"].as_str().unwrap_or_default().to_owned()))))
                    .child(ui::plate("Unlink", gpui::transparent_black(), t.error(), &t).on_click(cx.listener(|this, _, _, cx| this.set_link(None, cx))))
            }))
            .child(div().flex().gap_2().child(ui::input(&l.field, &t).flex_1().min_w_0().h_10()).child(search.h_10().px_4().on_click(cx.listener(|this, _, _, cx| this.look_for_link(cx)))))
            .children(l.error.clone().map(|e| div().text_sm().text_color(t.error()).child(e)))
            .when(none, |el| el.child(div().py_6().text_center().text_color(t.faint(0.65)).child("No matching books found. Try a different title or author.")))
            .when(!rows.is_empty(), |el| el.child(ui::scrolls(div().max_h(px(400.)), div().id("links").flex().flex_col().rounded_lg().border_1().border_color(t.base200).children(rows))));
        let title = match l.tracker { Tracker::NeoDb => "Link NeoDB Book", Tracker::Pagebound => "Link Pagebound Book", Tracker::AniList => "Link AniList Series", _ => "Link Hardcover Book" };
        self.panel(title, 620., body, cx)
    }

    pub fn tracker_page(&self, tracker: Tracker, cx: &mut Context<Self>) -> Div {
        let (t, a, name) = (self.theme, tracker.of(&self.settings), tracker.name());
        let page = div().child(self.trail("Integrations", name, cx));
        let Some(form) = &self.joining else { return page };
        let last = if a.last_synced_at == 0 { "Never".to_owned() } else { crate::dialogs::when(a.last_synced_at) };
        let link = |url: String| {
            let shown = url.trim_start_matches("https://").to_owned();
            div().flex().child(div().id("token-page").text_color(t.primary).cursor_pointer().underline().child(shown).on_click(cx.listener(move |_, _, _, cx| cx.open_url(&url))))
        };
        if a.access_token.is_empty() {
            let token = |i: usize, cx: &gpui::App| self.labeled("Access Token", &form.fields()[i], false, cx);
            let of = |i| crate::settings::typed(form, i, cx);
            let (about, fields, ready): (Div, Vec<Div>, bool) = match tracker {
                Tracker::Hardcover => (self.about("Connect your Hardcover account to sync reading progress and notes. Get your access token at").child(link("https://hardcover.app/account/api".into())), vec![token(0, cx)], !of(0).is_empty()),
                Tracker::NeoDb => {
                    let server = Some(of(0)).filter(|s| !s.is_empty()).unwrap_or_else(|| "neodb.social".into());
                    let server = if server.starts_with("http") { server } else { format!("https://{server}") };
                    (self.about("Connect your NeoDB account to sync reading progress and notes. Get your access token at").child(link(format!("{}/developer", server.trim_end_matches('/')))), vec![self.labeled("Server URL", &form.fields()[0], false, cx), token(1, cx)], !of(1).is_empty())
                }
                Tracker::Pagebound => (self.about("Sign in with your Pagebound email and password to sync reading progress. If you use Apple or Google sign-in, set a password in Pagebound first."), vec![self.labeled("Email address", &form.fields()[0], false, cx), self.labeled("Password", &form.fields()[1], false, cx)], !of(0).is_empty() && !of(1).is_empty()),
                Tracker::AniList => {
                    let page = if of(0).is_empty() { "https://anilist.co/settings/developer".to_owned() } else { anilist::token_page(&of(0)) };
                    let about = self.about("Connect your AniList account to update your manga list as you finish chapters. Create a client in AniList's developer settings with this redirect URL, type its ID here, and the link leads to your access token.")
                        .child(div().text_sm().child(anilist::PIN)).child(link(page));
                    (about, vec![self.labeled("Client ID", &form.fields()[0], false, cx), token(1, cx)], !of(1).is_empty())
                }
                Tracker::Notion => (self.about("Connect a Notion database to sync highlights and notes. Create an integration and share a database with it at").child(link("https://www.notion.so/my-integrations".into())), vec![token(0, cx), self.labeled("Database ID", &form.fields()[1], false, cx)], !of(0).is_empty() && !of(1).is_empty()),
            };
            return page.child(about).child(div().flex().flex_col().gap_4().children(fields).children(self.wrong()).child(self.connects(ready, cx)));
        }
        let about = match tracker {
            Tracker::NeoDb => format!("Connected to {} as {}. Last synced {last}.", a.server.trim_start_matches("https://"), a.username),
            Tracker::AniList => format!("Connected to {name} as {}. Last synced {last}. To track a series, open one of its chapters and choose AniList Sync, then Link Series, in the book menu.", a.username),
            _ => format!("Connected to {name}. Last synced {last}."),
        };
        let own = tracker == Tracker::Notion && a.rest.get("useCustomTemplate") == Some(&true.into());
        let mut rows = vec![self.toggle_noted(true, "Sync Enabled", "", a.enabled, cx, move |s, on| tracker.of_mut(s).enabled = on)];
        rows.push(match tracker {
            Tracker::Notion => self.toggle_noted(!own, "Include Chapter Heading", "", a.include_chapter_heading, cx, move |s, on| tracker.of_mut(s).include_chapter_heading = on),
            _ => self.toggle_noted(true, "Auto Sync", "", a.auto_sync, cx, move |s, on| tracker.of_mut(s).auto_sync = on),
        });
        if tracker == Tracker::Notion {
            rows.push(self.toggle_noted(true, "Use Custom Template", "", own, cx, |s, on| drop(s.notion.rest.insert("useCustomTemplate".into(), on.into()))));
        }
        let template = self.joining.as_ref().and_then(|f| f.fields().first()).filter(|_| own).map(|field| {
            let wrong = passing::wrong_in(field.read(cx).text());
            div().flex().flex_col().gap(px(6.))
                .child(div().flex().items_center().justify_between().child(ui::heading("Note Template", &t).my_0()).child(ui::link("Reset Template", t.primary).text_sm().on_click(cx.listener(|this, _, _, cx| {
                    if let Some(field) = this.joining.as_ref().and_then(|f| f.fields().first()).cloned() {
                        field.update(cx, |f, cx| f.set(notion::TEMPLATE, cx));
                    }
                    this.set(|s| drop(s.notion.rest.insert("customTemplate".into(), notion::TEMPLATE.into())));
                    cx.notify();
                }))))
                .child(ui::input(field, &t).h(px(208.)).text_xs().line_height(px(16.)).font_family(ui::MONO))
                .children(wrong.map(|e| div().text_xs().text_color(t.error()).child(ui::said(e))))
                .child(self.tips(&[
                    "Each highlight is rendered as Markdown with Nunjucks, then sent to Notion as blocks",
                    "Quotes take the highlight color, and > [!NOTE] becomes a callout",
                    "Variables: title, chapter.title, annotation.text, annotation.note, annotation.color, annotation.style, annotation.page, annotation.timestamp, annotation.link, annotation.appLink",
                ]))
        });
        page.child(self.about(about)).child(div().flex().flex_col().gap_5().child(card(rows, &t)).children(template).child(self.disconnects(cx, move |this| {
            this.set(|s| {
                let a = tracker.of_mut(s);
                let rest = if tracker == Tracker::Notion { std::mem::take(&mut a.rest) } else { Default::default() };
                *a = Account { rest, server: std::mem::take(&mut a.server), include_chapter_heading: a.include_chapter_heading, ..Account::default() };
            });
        })))
    }
}

/// What waits to be sent.
pub type Tracked = HashMap<(Tracker, What), Task<()>>;
