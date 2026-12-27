//! What services outside of Readest get of an open book, and give it: KOReader's sync server how far it is read (Readest's
//! useKOSync.ts), Readwise its highlights (useReadwiseSync.ts).

use crate::{
    Readest,
    dialogs::Dialog,
    ui::{self, Fades},
};
use futures::channel::oneshot;
use gpui::{AnyElement, Context, FontWeight, SharedString, Task, div, prelude::*, px};
use readest_core::{
    flow,
    kosync::Progress,
    library::{Book, Note, lock, now},
    reader::{Ask, Tell},
};
use std::time::{Duration, Instant};

/// So long nothing is to have changed before it is sent; but not longer than that.
const QUIET: Duration = Duration::from_secs(5);
const MOST: Duration = Duration::from_secs(30);

#[derive(Default, PartialEq)]
enum State {
    /// Not asked yet, or in vain.
    #[default]
    Idle,
    Checking,
    /// The reader is asked which place it is.
    Conflict,
    Synced,
}

/// Two places in a book, to choose from.
pub struct Conflict {
    remote: Progress,
    here: SharedString,
    there: SharedString,
}

#[derive(Default)]
pub struct Links {
    state: State,
    /// Where the book is now, if the server doesn't have that; and since when.
    place: Option<(String, f64)>,
    since: Option<Instant>,
    waits: Option<Task<()>>,
    /// What the server had when the reader last chose, or this app last sent.
    settled: Option<Progress>,
    sent: Option<(String, f64)>,
    pub conflict: Option<Conflict>,
    /// The place is to be sent as soon as it is known what the server has.
    asked: bool,
    /// The notes wait to be sent.
    notes: Option<Task<()>>,
    vault: Option<Task<()>>,
    pub tracked: crate::trackers::Tracked,
    pub homes: crate::homes::Passes,
}

impl crate::reader::Reader {
    /// Goes where the server says, and forgets the page that is left: sent now, it would undo that.
    fn go_to_remote(&mut self, remote: Progress) {
        (self.links.place, self.links.since, self.links.waits) = (None, None, None);
        self.ask(Ask::KoGo(remote));
    }
}

fn percent(of: f64) -> String {
    format!("{:.2}", of * 100.)
}

/// Does something that takes a while on a thread of its own, which goes on when the window is gone.
pub fn apart<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> oneshot::Receiver<T> {
    let (done, waits) = oneshot::channel();
    std::thread::spawn(move || drop(done.send(work())));
    waits
}

impl Readest {
    /// Asks the server how far the book is read elsewhere.
    pub fn pull_place(&mut self, cx: &mut Context<Self>) {
        let (Some(k), Some(r)) = (self.places(), &mut self.reader) else { return };
        if r.links.state == State::Checking || r.links.state == State::Conflict {
            return;
        }
        if k.strategy() == "send" {
            r.links.state = State::Synced;
            return;
        }
        r.links.state = State::Checking;
        let book = r.book.clone();
        let hash = book.hash.clone();
        let found = apart(move || k.get(&book));
        cx.spawn(async move |this, cx| {
            let found = found.await.unwrap_or_else(|_| Err(String::new()));
            let _ = this.update(cx, |this, cx| {
                let Some(r) = this.reader.as_mut().filter(|r| r.book.hash == hash) else { return };
                match found {
                    Ok(Some(remote)) => return r.ask(Ask::KoRemote(remote)),
                    Ok(None) => r.links.state = State::Synced,
                    // Nothing is sent before it is known what is there.
                    Err(_) => r.links.state = State::Idle,
                }
                if std::mem::take(&mut r.links.asked) && r.links.state == State::Synced {
                    this.push_place_now(cx);
                }
            });
        })
        .detach();
    }

    pub fn linked(&mut self, tell: Tell<std::sync::Arc<gpui::RenderImage>>, cx: &mut Context<Self>) {
        let Some(k) = self.places() else { return };
        let Some(r) = &mut self.reader else { return };
        match tell {
            Tell::KoWhere(progress, percentage) => {
                let place = (if k.has_cfis() && !r.fixed { r.place.clone() } else { progress }, percentage);
                if r.links.sent.as_ref() == Some(&place) {
                    return;
                }
                r.links.place = Some(place);
                let since = *r.links.since.get_or_insert_with(Instant::now);
                let left = MOST.saturating_sub(since.elapsed()).min(QUIET);
                r.links.waits = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(left).await;
                    let _ = this.update(cx, |this, _| this.push_place());
                }));
            }
            Tell::KoRemote { remote, found, there, own, all, newer, fresh } => {
                r.links.state = State::Synced;
                let asked = std::mem::take(&mut r.links.asked);
                if k.strategy() == "receive" || k.strategy() == "silent" && (newer || fresh) {
                    r.go_to_remote(*remote);
                    return self.hint("Reading Progress Synced", cx);
                }
                if k.strategy() != "prompt" {
                    return if asked { self.push_place_now(cx) };
                }
                let same = |a: &Progress| a.progress == remote.progress && a.percentage == remote.percentage;
                if r.links.settled.as_ref().is_some_and(same) || r.links.sent.as_ref().is_some_and(|s| remote.progress.as_deref() == Some(&s.0)) {
                    return if asked { self.push_place_now(cx) };
                }
                let (here, theirs) = (own as f64 / all as f64, remote.percentage.unwrap_or(0.0).clamp(0.0, 1.0));
                let own_device = remote.device_id.as_deref() == Some(k.device_id()) && !k.device_id().is_empty();
                let close = if own_device { 0.01 } else { 0.0001 };
                let progress = remote.progress.as_deref().unwrap_or_default();
                let named = progress.starts_with("/body") || progress.starts_with("epubcfi(");
                let differs = if r.fixed {
                    there != own && (!own_device || (here - theirs).abs() > close)
                } else if own_device {
                    (here - theirs).abs() > close
                } else if found {
                    there.abs_diff(own) as f64 / all as f64 > close
                } else {
                    // One that isn't found is asked about; one that is only a percentage is about there.
                    named || (here - theirs).abs() > close && !(theirs == 0.0 && own <= 1)
                };
                if !differs {
                    return if asked { self.push_place_now(cx) };
                }
                let page = |n: u64, part: f64| format!("Page {n} of {all} ({}%)", percent(part));
                let chapter = r.page.as_ref().and_then(|p| p.contents).map(|i| r.chapter(Some(i))).filter(|c| !c.trim().is_empty());
                let conflict = Conflict {
                    here: match chapter { Some(c) if !r.fixed => format!("{} ({}%)", c.trim(), percent(here)), _ => page(own, here) }.into(),
                    there: if r.fixed { page(there, theirs) } else { format!("Approximately {}%", percent(if found { there as f64 / all as f64 } else { theirs })) }.into(),
                    remote: *remote,
                };
                r.links.state = State::Conflict;
                r.links.waits = None;
                r.links.conflict = Some(conflict);
                self.dialog = Some(Dialog::Conflict);
            }
            _ => {}
        }
        cx.notify();
    }

    /// The book is somewhere else now.
    pub fn place_moved(&mut self) {
        let sends = self.places().is_some_and(|k| k.sends());
        if let Some(r) = self.reader.as_ref().filter(|r| sends && r.links.state == State::Synced) {
            r.ask(Ask::KoWhere);
        }
    }

    /// Sends the place that waits to be sent.
    pub fn push_place(&mut self) -> Option<oneshot::Receiver<()>> {
        let k = self.places().filter(|k| k.strategy() != "receive")?;
        let r = self.reader.as_mut().filter(|r| r.links.state == State::Synced)?;
        let (place, percentage) = r.links.place.take()?;
        (r.links.since, r.links.waits) = (None, None);
        r.links.sent = Some((place.clone(), percentage));
        let book = r.book.clone();
        Some(apart(move || k.put(&book, &place, percentage)))
    }

    /// Sends the place now, as asked for.
    fn push_place_now(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reader {
            // Without the server's answer this place may be the older one.
            if matches!(r.links.state, State::Idle | State::Checking) {
                r.links.asked = true;
                return self.pull_place(cx);
            }
            if r.links.state == State::Conflict {
                return;
            }
            // Its answer goes the usual way, with nothing to wait for.
            r.links.state = State::Synced;
            r.links.sent = None;
            r.links.since = Instant::now().checked_sub(MOST);
            r.ask(Ask::KoWhere);
        }
    }

    /// The window is in front again, or isn't.
    pub fn links_active(&mut self, active: bool, cx: &mut Context<Self>) {
        if active { self.pull_place(cx) } else {
            self.push_place();
            self.go_home_last();
        }
    }

    pub fn render_conflict(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (t, c) = (self.theme, self.reader.as_ref()?.links.conflict.as_ref()?);
        let device: SharedString = c.remote.device.clone().filter(|d| !d.is_empty()).unwrap_or_else(|| "another device".into()).into();
        let side = |id: &'static str, name: SharedString, says: SharedString, main: bool| {
            let (back, front) = if main { (t.primary, t.on_primary()) } else { (t.base100, t.text) };
            div().id(id).role(gpui::Role::Button).aria_label(name.clone()).w_full().px_4().py(px(14.)).flex().flex_col().gap_1().rounded_xl().border_1().border_color(if main { t.primary } else { t.base200 }).bg(back).text_color(front).cursor_pointer()
                .hover(move |s| if main { s.opacity(0.9) } else { s.bg(t.base200.opacity(0.6)) }).fades_in(t, 150.)
                .child(div().text_size(px(11.2)).line_height(px(16.8)).font_weight(FontWeight::MEDIUM).opacity(if main { 0.75 } else { 0.55 }).child(name))
                .child(div().line_clamp(2).text_sm().font_weight(FontWeight::MEDIUM).child(says))
        };
        let body = div().px_6().pb_6().flex().flex_col()
            .child(div().mt_1().mb_5().text_center().text_sm().text_color(t.faint(0.7)).child(format!("Reading progress on this device differs from “{device}”.")))
            .child(
                div().flex().flex_col().gap(px(10.))
                    .child(side("this-device", "This device".into(), c.here.clone(), false).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(r) = &mut this.reader {
                            (r.links.settled, r.links.state) = (r.links.conflict.take().map(|c| c.remote), State::Synced);
                        }
                        this.dialog = None;
                        this.push_place_now(cx);
                        cx.notify();
                    })))
                    .child(side("that-device", device, c.there.clone(), true).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(r) = &mut this.reader && let Some(c) = r.links.conflict.take() {
                            r.go_to_remote(c.remote.clone());
                            (r.links.settled, r.links.state) = (Some(c.remote), State::Synced);
                        }
                        this.dialog = None;
                        this.hint("Reading Progress Synced", cx);
                    }))),
            );
        Some(self.panel("Sync Conflict", 448., body, cx))
    }

    /// Closed without an answer: nothing is sent until the book is asked about again.
    pub fn end_conflict(&mut self) {
        if let Some(r) = self.reader.as_mut().filter(|r| r.links.conflict.is_some()) {
            (r.links.conflict, r.links.state) = (None, State::Idle);
        }
    }

    /// The highlights are sent to where they are wanted, a little after they changed.
    pub fn notes_changed(&mut self, cx: &mut Context<Self>) {
        self.track_book(crate::trackers::What::Notes, cx);
        self.go_home(cx);
        if self.vault().is_some() && let Some(r) = &mut self.reader {
            r.links.vault = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(QUIET).await;
                let _ = this.update(cx, |this, cx| this.push_to_vault(false, cx));
            }));
        }
        let sends = self.settings.readwise.enabled && !self.settings.readwise.access_token.is_empty();
        if let Some(r) = self.reader.as_mut().filter(|_| sends) {
            r.links.notes = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(QUIET).await;
                let _ = this.update(cx, |this, cx| this.push_highlights(false, cx));
            }));
        }
    }

    fn vault(&self) -> Option<readest_core::obsidian::Vault> {
        Some(self.settings.obsidian.clone()).filter(|v| v.enabled && !v.folder.is_empty())
    }

    /// The highlights to the book's note in Obsidian.
    fn push_to_vault(&mut self, says: bool, cx: &mut Context<Self>) {
        let (Some(vault), Some(r)) = (self.vault(), &self.reader) else { return };
        let (book, contents) = (r.book.clone(), r.contents.clone());
        let (notes, dir) = {
            let mut library = lock(&self.library);
            let Ok(open) = library.open_book(&book.hash) else { return };
            let notes: Vec<Note> = open.config().booknotes.clone();
            (notes, library.book_dir(&book.hash))
        };
        let sent = apart(move || {
            let chapter = |n: &Note| {
                let section = readest_core::cfi::section(&n.cfi)?;
                contents.iter().rev().find(|c| c.section <= section).map(|c| c.label.clone())
            };
            let sent = readest_core::obsidian::sync(&vault, &dir, &book, &notes, chapter);
            flow::told("obsidian", false, flow::What::Notes, Some(&book.title), &sent);
            sent
        });
        cx.spawn(async move |this, cx| {
            let sent = sent.await.unwrap_or_else(|_| Err("stopped".into()));
            let _ = this.update(cx, |this, cx| match sent {
                Ok(_) if says => this.say("Notes synced to Obsidian", false, cx),
                Err(e) if says => this.say(e, true, cx),
                Err(e) => eprintln!("{e}"),
                Ok(_) => {}
            });
        })
        .detach();
    }

    /// To Readwise: all, or those that are new.
    fn push_highlights(&mut self, all: bool, cx: &mut Context<Self>) {
        let (Some(r), service) = (&self.reader, self.settings.readwise.clone()) else { return };
        let (book, since): (Book, u64) = (r.book.clone(), if all { 0 } else { service.last_synced_at });
        let Ok(open) = lock(&self.library).open_book(&book.hash) else { return };
        let notes: Vec<Note> = open.config().booknotes.iter().filter(|n| n.updated_at.max(n.deleted_at.unwrap_or(0)) > since).cloned().collect();
        if notes.is_empty() && !all {
            return;
        }
        let began = now();
        let sent = apart(move || {
            let sent = service.push(&book, &notes);
            flow::log("readwise", false, flow::What::Notes, Some(&book.title), sent.clone());
            sent
        });
        cx.spawn(async move |this, cx| {
            let sent = sent.await.unwrap_or_else(|_| Err("stopped".into()));
            let _ = this.update(cx, |this, cx| match sent {
                Ok(_) => {
                    this.set(|s| s.readwise.last_synced_at = began);
                    if all {
                        this.say("Highlights synced to Readwise", false, cx);
                    }
                }
                Err(e) if all => this.say(format!("Readwise sync failed: {e}"), true, cx),
                Err(_) => {}
            });
        })
        .detach();
    }

    /// What the book's menu has for them.
    pub fn link_items(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = self.theme;
        let mut out = Vec::new();
        let tracked = self.track_items(cx);
        if self.places().is_some() || self.settings.readwise.enabled || self.vault().is_some() || !tracked.is_empty() {
            out.push(ui::rule(&t).into_any_element());
        }
        if let Some(places) = self.places() {
            out.extend(self.folded(places.name(), cx, |cx| vec![
                self.pick("Push Progress", "", cx, |this, _, cx| this.push_place_now(cx)).into_any_element(),
                self.pick("Pull Progress", "", cx, |this, _, cx| {
                    if let Some(r) = &mut this.reader {
                        (r.links.state, r.links.settled, r.links.sent) = (State::Idle, None, None);
                    }
                    this.pull_place(cx);
                }).into_any_element(),
            ]));
        }
        if self.settings.readwise.enabled {
            out.extend(self.folded("Readwise Sync", cx, |cx| vec![self.pick("Push Highlights", "", cx, |this, _, cx| this.push_highlights(true, cx)).into_any_element()]));
        }
        if self.vault().is_some() {
            out.extend(self.folded("Obsidian Sync", cx, |cx| vec![self.pick("Push Notes ", "", cx, |this, _, cx| this.push_to_vault(true, cx)).into_any_element()]));
        }
        out.extend(tracked);
        out
    }

    pub fn folded(&self, name: &'static str, cx: &mut Context<Self>, items: impl FnOnce(&mut Context<Self>) -> Vec<AnyElement>) -> Vec<AnyElement> {
        let mut out = vec![self.fold(name, name, "", 8., cx).into_any_element()];
        out.extend(self.unfolds(name, |el| el.children(items(cx).into_iter().map(|i| div().pl_1().child(i)))).map(IntoElement::into_any_element));
        out
    }

    /// Before the window goes: what waits is sent, for as long as that may take.
    pub fn push_last(&mut self, waits: bool) {
        self.track_last();
        self.go_home_last();
        let Some(sent) = self.push_place() else { return };
        if waits {
            let _ = futures::executor::block_on(futures::future::select(sent, Box::pin(async {
                let _ = apart(|| std::thread::sleep(Duration::from_secs(2))).await;
            })));
        }
    }
}
