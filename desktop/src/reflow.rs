//! PDF-specific preferences. The generated chapters use the regular EPUB reader.
use crate::{Readest, dialogs::bytes, integrations::apart, mods, motion, settings::{Sub, colors}, ui};
use futures::{StreamExt, channel::mpsc};
use gpui::{AnyElement, Context, Div, FontWeight, Role, SharedString, div, prelude::*, px};
use readest_core::{cfi, library::{Book, lock}, pdf::{model, plans, reflow::{Math, Notes, Options, Quality}}, reader::Ask};
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet}, fs, io, path::Path, sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}}, time::{Duration, Instant}};

pub const QUALITY: [(Quality, &str); 2] = [(Quality::Fast, "Fast"), (Quality::HighAccuracy, "High Accuracy")];
pub const MATH: [(Math, &str); 3] = [(Math::Auto, "Automatic"), (Math::Original, "As printed"), (Math::Text, "Prefer text")];
pub const NOTES: [(Notes, &str); 4] = [(Notes::Auto, "Automatic"), (Notes::Inline, "On the page"), (Notes::Popup, "Pop-ups"), (Notes::None, "No footnotes")];

// Local to this copy of the book. Only the choices are stored, never the notes.
fn read_options(file: &Path) -> Option<Options> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

fn write_options(file: &Path, options: Option<Options>) -> io::Result<()> {
    let Some(options) = options else {
        return match fs::remove_file(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    };
    let next = file.with_extension("new");
    fs::write(&next, serde_json::to_vec(&options)?)?;
    fs::rename(next, file)
}

#[derive(Default)]
pub struct Panel {
    local: Option<Options>,
    saved: Option<plans::Summary>,
    // Closing the panel or changing quality cancels the previous result.
    checking: Option<gpui::Task<()>>,
}

impl Panel {
    fn options(&self) -> Options {
        self.local.unwrap_or_else(|| mods::mods().reflow)
    }
}

#[derive(Default)]
pub struct Saved {
    known: RefCell<HashMap<String, (u64, bool)>>,
    books: Option<Vec<(Arc<Book>, Options, Option<plans::Summary>)>>,
    scanning: Option<gpui::Task<()>>,
    confirm_clear: bool,
    clearing: bool,
    more: Option<(String, Quality)>,
    transfer: Option<(Arc<AtomicBool>, Option<u64>)>,
    active: Option<(String, Quality, Arc<AtomicBool>, Action)>,
    finished: Option<(Finished, motion::Spring, gpui::Task<()>)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Action { Prepare, Regenerate, Refresh, Page, Clear }

enum Finished { Model, Book(String, Quality) }

// A second reader window shares the same library and processing budget.
static BUSY: AtomicBool = AtomicBool::new(false);

// A PDF opened without auto-import stays off the shelf (add_passing), but is local.
fn preparable(book: &Book, current: Option<&str>) -> bool {
    book.format == "PDF" && book.downloaded_at.is_some() && (book.deleted_at.is_none() || current == Some(&book.hash))
}

fn description(saved: Option<&plans::Summary>) -> String {
    let Some(s) = saved else { return "No pages saved".into() };
    let original = if s.original > 0 { format!(" · {} original layout", s.original) } else { String::new() };
    let older = if s.older.is_empty() { String::new() } else { format!(" · {} older", s.older.len()) };
    format!("{} of {} pages{original}{older} · {}", s.saved, s.total, bytes(s.bytes))
}

fn prepare_label(saved: Option<&plans::Summary>, options: Options) -> Option<&'static str> {
    match saved {
        None => Some("Prepare"),
        Some(s) if s.options == options && s.saved < s.total => Some("Resume"),
        _ => None,
    }
}

// Receipt of the last byte is not verification, and a paused preparation can return Ok.
fn fraction(done: u64, total: u64) -> f32 {
    if total == 0 { 0. } else { (done as f32 / total as f32).min(0.999) }
}

fn complete(saved: Option<&plans::Summary>, options: Options, paused: bool) -> bool {
    !paused && saved.is_some_and(|s| s.options == options && s.total > 0 && s.saved == s.total)
}

impl Saved {
    fn model_finished(&self) -> Option<motion::Spring> {
        match self.finished { Some((Finished::Model, spring, _)) => Some(spring), _ => None }
    }

    fn has(&self, book: &Book, revision: u64, check: impl FnOnce() -> bool) -> bool {
        if book.format != "PDF" || book.downloaded_at.is_none() {
            return false;
        }
        let mut known = self.known.borrow_mut();
        if let Some(&(at, saved)) = known.get(&book.hash) && at == revision {
            return saved;
        }
        let saved = check();
        known.insert(book.hash.clone(), (revision, saved));
        saved
    }
}

impl Readest {
    pub fn has_reflow(&self, book: &Book) -> bool {
        self.shelf.reflows.has(book, plans::revision(), || {
            let dir = lock(&self.library).book_dir(&book.hash);
            plans::available(&dir)
        })
    }

    pub fn look_at_reflows(&mut self, cx: &mut Context<Self>) {
        self.shelf.reflows.books = None;
        self.scan_reflows(cx);
    }

    // Keep the current rows and scroll position until the refreshed totals arrive.
    fn scan_reflows(&mut self, cx: &mut Context<Self>) {
        self.shelf.reflows.more = None;
        self.shelf.reflows.confirm_clear = false;
        let defaults = mods::mods().reflow;
        let current = self.reader.as_ref().map(|r| r.book.hash.clone());
        let library = self.library.clone();
        let work = cx.background_spawn(async move {
            let books: Vec<_> = {
                let library = lock(&library);
                library.rows().iter().filter(|b| preparable(b, current.as_deref()))
                    .map(|b| (b.clone(), library.book_dir(&b.hash))).collect()
            };
            let mut rows = Vec::new();
            let installed = model::installed();
            for (book, dir) in books {
                let options = read_options(&dir.join("reflow.json")).unwrap_or(defaults);
                for (quality, _) in QUALITY {
                    let saved = plans::summary_for(&dir, quality);
                    if saved.is_some() || (Some(&book.hash) == current.as_ref() && (quality == Quality::Fast || installed)) {
                        rows.push((book.clone(), Options { quality, ..options }, saved));
                    }
                }
            }
            rows.sort_by_key(|(b, _, _)| (Some(&b.hash) != current.as_ref(), b.title.to_lowercase()));
            rows
        });
        self.shelf.reflows.scanning = Some(cx.spawn(async move |this, cx| {
            let rows = work.await;
            let _ = this.update(cx, |this, cx| {
                this.shelf.reflows.books = Some(rows);
                cx.notify();
            });
        }));
    }

    // The reader needs just one quality of one PDF, even on a large shelf.
    pub fn check_reflow_pages(&mut self, cx: &mut Context<Self>) {
        let Some(reader) = &mut self.reader else { return };
        let Some(panel) = &mut reader.reflow_panel else { return };
        let quality = panel.options().quality;
        let dir = lock(&self.library).book_dir(&reader.book.hash);
        let work = cx.background_spawn(async move { plans::summary_for(&dir, quality) });
        panel.checking = Some(cx.spawn(async move |this, cx| {
            let saved = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(panel) = this.reader.as_mut().and_then(|r| r.reflow_panel.as_mut()) {
                    panel.saved = saved;
                    panel.checking = None;
                    cx.notify();
                }
            });
        }));
    }

    fn refresh_reflows(&mut self, cx: &mut Context<Self>) {
        if self.sub == Some(Sub::Reflows) {
            self.scan_reflows(cx);
        }
        self.check_reflow_pages(cx);
        cx.notify();
    }

    fn celebrate(&mut self, finished: Finished, cx: &mut Context<Self>) {
        let Some(speed) = motion::redux() else { return };
        let mut pop = motion::Spring::at(0.);
        pop.aim(1., motion::DIALOG, 0.45);
        let until = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs_f32(1.4 / speed.clamp(0.5, 1.5))).await;
            let _ = this.update(cx, |this, cx| {
                this.shelf.reflows.finished = None;
                cx.notify();
            });
        });
        self.shelf.reflows.finished = Some((finished, pop, until));
    }

    fn reflow_progress(&self, id: &'static str, part: f32, finished: Option<motion::Spring>) -> Div {
        let t = self.theme;
        let part = if finished.is_some() { 1. } else { part };
        div().mt_2().flex().items_center().gap_2()
            .child(div().flex_1().min_w_0().child(self.progress_bar(id, part)))
            .child(div().min_w(px(40.)).text_right().text_sm().text_color(t.quiet).child(format!("{}%", (part * 100.) as u32)))
            .when_some(finished.filter(|_| motion::redux().is_some()), |el, pop| {
                el.child(div().relative().size_6().children(crate::reader::pops_in(pop, true, "LuSparkles", t.primary, t.primary)))
            })
    }

    fn clear_saved_reflows(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.shelf.reflows;
        if !std::mem::take(&mut state.confirm_clear) { return }
        let hashes: HashSet<_> = state.books.iter().flatten().filter(|(_, _, s)| s.is_some())
            .map(|(book, _, _)| book.hash.clone()).collect();
        if hashes.is_empty() { return }
        if BUSY.swap(true, Relaxed) {
            return self.say("Wait for the current reflow or download to finish.", false, cx);
        }
        state.clearing = true;
        state.more = None;
        state.finished = None;
        let library = self.library.clone();
        let done = apart(move || {
            let dirs: Vec<_> = {
                let library = lock(&library);
                hashes.iter().map(|hash| library.book_dir(hash)).collect()
            };
            let failed = dirs.iter().filter(|dir| plans::clear(dir).is_err()).count();
            (hashes, failed)
        });
        cx.spawn(async move |this, cx| {
            let result = done.await;
            BUSY.store(false, Relaxed);
            let _ = this.update(cx, |this, cx| {
                this.shelf.reflows.clearing = false;
                let Ok((hashes, failed)) = result else {
                    this.say("Clearing saved pages stopped unexpectedly.", true, cx);
                    return this.refresh_reflows(cx);
                };
                let refresh = move |this: &mut Self, cx: &mut Context<Self>| {
                    if let Some(reader) = &this.reader && hashes.contains(&reader.book.hash)
                        && let Some(options) = reader.page.as_ref().and_then(|p| p.viewport.reflow) {
                        reader.ask(Ask::ReflowChanged { quality: options.quality, cleared: true });
                    }
                    this.refresh_reflows(cx);
                };
                refresh(this, cx);
                this.tell_others(cx, refresh);
                if failed == 0 {
                    this.say("Cleared saved reflow pages.", false, cx);
                } else {
                    this.say(format!("Couldn’t clear saved pages for {failed} of the selected books."), true, cx);
                }
            });
        }).detach();
        cx.notify();
    }

    fn run_reflow(&mut self, hash: String, quality: Quality, action: Action, cx: &mut Context<Self>) {
        if BUSY.swap(true, Relaxed) {
            return self.say("A reflow is already in progress.", false, cx);
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.shelf.reflows.more = None;
        self.shelf.reflows.finished = None;
        self.shelf.reflows.confirm_clear = false;
        self.shelf.reflows.active = Some((hash.clone(), quality, stop.clone(), action));
        let (library, defaults) = (self.library.clone(), mods::mods().reflow);
        let current = self.reader.as_ref().map(|r| r.book.hash.clone());
        let here = self.reader.as_ref().filter(|r| r.book.hash == hash).and_then(|r| cfi::section(&r.place));
        let (tell, mut updates) = mpsc::unbounded();
        let done = apart(move || -> Result<bool, String> {
            let (dir, file, start) = {
                let library = lock(&library);
                let book = library.book(&hash).filter(|b| preparable(b, current.as_deref())).ok_or("This PDF is no longer on this device.")?;
                let start = here.or_else(|| library.peek_book(&hash).config().location.as_deref().and_then(cfi::section)).unwrap_or(0);
                (library.book_dir(&hash), library.book_path(book), start)
            };
            if action != Action::Clear && quality == Quality::HighAccuracy && !model::installed() {
                return Err("Download High Accuracy to prepare more pages.".into());
            }
            if matches!(action, Action::Regenerate | Action::Clear) {
                plans::clear_mode(&dir, quality).map_err(|e| e.to_string())?;
            }
            if action == Action::Clear { return Ok(false) }
            if action == Action::Regenerate { let _ = tell.unbounded_send(None); }
            let mut options = read_options(&dir.join("reflow.json")).unwrap_or(defaults);
            options.quality = quality;
            let last = Cell::new(Instant::now());
            let cancelled = || {
                if last.get().elapsed() >= Duration::from_millis(500) {
                    last.set(Instant::now());
                    let _ = tell.unbounded_send(plans::summary_for(&dir, quality));
                }
                stop.load(Relaxed)
            };
            if matches!(action, Action::Page | Action::Refresh) {
                plans::refresh(&dir, &file, options, start, action == Action::Page, cancelled)?;
            } else {
                plans::prepare(&dir, &file, options, start, cancelled)?;
            }
            let saved = plans::summary_for(&dir, quality);
            let finished = action != Action::Page && complete(saved.as_ref(), options, stop.load(Relaxed));
            let _ = tell.unbounded_send(saved);
            Ok(finished)
        });
        cx.spawn(async move |this, cx| {
            while let Some(saved) = updates.next().await {
                let _ = this.update(cx, |this, cx| {
                    let state = &mut this.shelf.reflows;
                    let Some((hash, quality, _, _)) = &state.active else { return };
                    if let Some(panel) = this.reader.as_mut().filter(|r| r.book.hash == *hash).and_then(|r| r.reflow_panel.as_mut())
                        && panel.options().quality == *quality {
                        panel.checking = None;
                        panel.saved = saved.clone();
                    }
                    if let Some(books) = &mut state.books
                        && let Some(row) = books.iter_mut().find(|(b, o, _)| b.hash == *hash && o.quality == *quality) {
                        row.2 = saved;
                    }
                    cx.notify();
                });
            }
            let result = done.await.unwrap_or_else(|_| Err("Reflow stopped unexpectedly.".into()));
            BUSY.store(false, Relaxed);
            let _ = this.update(cx, |this, cx| {
                let active = this.shelf.reflows.active.take();
                if let Err(message) = result {
                    this.say(message, true, cx);
                } else if let Some((hash, _, _, _)) = active {
                    if action != Action::Prepare && let Some(reader) = this.reader.as_ref().filter(|r| r.book.hash == hash) {
                        reader.ask(Ask::ReflowChanged { quality, cleared: action == Action::Clear });
                    }
                    if action == Action::Clear {
                        this.say("Cleared saved reflow pages for this version.", false, cx);
                    }
                    if result == Ok(true) { this.celebrate(Finished::Book(hash, quality), cx); }
                    // Preparation already sent the final summary, even on pause.
                    if action == Action::Prepare { return cx.notify() }
                }
                this.refresh_reflows(cx);
            });
        }).detach();
        cx.notify();
    }

    fn change_model(&mut self, remove: bool, cx: &mut Context<Self>) {
        if BUSY.swap(true, Relaxed) {
            return self.say("Wait for the current reflow or download to finish.", false, cx);
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.shelf.reflows.finished = None;
        self.shelf.reflows.transfer = Some((stop.clone(), (!remove).then_some(0)));
        let (tx, mut progress) = mpsc::unbounded();
        let done = apart(move || {
            if remove { return model::remove() }
            let mut last = Instant::now();
            model::download(|n| {
                if n == model::BYTES || last.elapsed() >= Duration::from_millis(100) {
                    let _ = tx.unbounded_send(n);
                    last = Instant::now();
                }
                !stop.load(Relaxed)
            })
        });
        cx.spawn(async move |this, cx| {
            while let Some(n) = progress.next().await {
                let _ = this.update(cx, |this, cx| {
                    if let Some((_, Some(bytes))) = &mut this.shelf.reflows.transfer {
                        *bytes = n;
                        cx.notify();
                    }
                });
            }
            let result = done.await.unwrap_or_else(|_| Err("Model transfer stopped.".into()));
            BUSY.store(false, Relaxed);
            let _ = this.update(cx, |this, cx| {
                this.shelf.reflows.transfer = None;
                if let Err(message) = result {
                    this.say(message, true, cx);
                } else if !remove {
                    this.celebrate(Finished::Model, cx);
                    if let Some(reader) = &this.reader {
                        reader.ask(Ask::ReflowChanged { quality: Quality::HighAccuracy, cleared: false });
                    }
                }
                this.refresh_reflows(cx);
            });
        }).detach();
        cx.notify();
    }

    fn model_controls(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let installed = model::installed();
        let mut card = div().px_4().py_3();
        if let Some((stop, n)) = &self.shelf.reflows.transfer {
            let Some(n) = *n else { return card.child("Removing model…") };
            card = card.child(format!("{} of {}", bytes(n), bytes(model::BYTES)))
                .child(self.reflow_progress("model download", fraction(n, model::BYTES), None));
            if n == model::BYTES {
                return card.child(div().mt_2().child("Verifying model…"));
            }
            let stop = stop.clone();
            card = card.child(ui::plate("Cancel download", t.base200, t.text, &t).mt_2()
                .on_click(cx.listener(move |_, _, _, cx| { stop.store(true, Relaxed); cx.notify(); })));
        } else if let Some(pop) = self.shelf.reflows.model_finished() {
            return card.child("High Accuracy installed").child(self.reflow_progress("model download", 1., Some(pop)));
        } else {
            let label = if installed { "Remove model" } else { "Download model" };
            card = card.child(ui::plate(label, t.base200, t.text, &t).px_3()
                .on_click(cx.listener(move |this, _, _, cx| this.change_model(installed, cx))));
        }
        card.child(div().text_sm().mt_2().text_color(t.quiet).child(if installed {
            "Removing the model keeps your prepared pages, notes and reading position."
        } else {
            "Optional 130.5 MiB download. Saved High Accuracy pages still work. Other pages use Fast until you install the model."
        }))
    }

    pub fn render_reflows(&self, cx: &mut Context<Self>) -> Div {
        let (state, t) = (&self.shelf.reflows, self.theme);
        let hint = |s: &'static str| div().px_4().mt_2().text_sm().text_color(t.quiet).child(s);
        let panel = div().child(ui::heading("High Accuracy", &t)).child(self.model_controls(cx));
        let Some(books) = &state.books else { return panel.child(hint("Checking saved pages…")) };
        if books.is_empty() {
            return panel.child(ui::moves("no saved reflows", ui::How::Rises(0.25), motion::MENU,
                hint("Open a PDF and choose Reflow in View Options. Pages are saved on this device as you read.")));
        }
        let total: u64 = books.iter().filter_map(|(_, _, s)| s.as_ref()).map(|s| s.bytes).sum();
        let installed = model::installed();
        let rows = books.iter().map(|(book, options, saved)| {
            let label = if options.quality == Quality::Fast { "Fast" } else { "High Accuracy" };
            div().id(SharedString::from(format!("saved-pdf {} {label}", book.hash))).w_full().py_3()
                .child(div().line_clamp(2).font_weight(FontWeight::MEDIUM).child(book.title.clone()))
                .child(div().mt_1().text_sm().text_color(t.quiet).child(format!("{label} · {}", description(saved.as_ref()))))
                .child(self.page_actions(&book.hash, *options, saved.as_ref(), installed, cx)).into_any_element()
        }).collect::<Vec<_>>();
        panel.child(ui::heading(format!("Saved pages · {}", bytes(total)), &t).mt_0())
            .child(ui::at_times("clearing reflows", state.clearing.then(|| hint("Clearing saved pages…"))))
            .when(total > 0 && !state.clearing && state.active.is_none() && state.transfer.is_none(), |el| {
                let toggle = |label, confirm, cx: &mut Context<Self>| {
                    ui::plate(label, t.base200, t.text, &t).px_3().h(px(44.))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.shelf.reflows.confirm_clear = confirm;
                            cx.notify();
                        }))
                };
                let row = div().px_4().py_2();
                let el = el.child(ui::at_times("offer clear", (!state.confirm_clear).then(|| {
                    div().px_4().py_2().child(toggle("Clear All Saved Reflows", true, cx))
                })));
                el.child(ui::at_times("confirm clear", state.confirm_clear.then(|| {
                    let n = books.iter().filter(|(_, _, s)| s.is_some()).map(|(b, _, _)| &b.hash).collect::<HashSet<_>>().len();
                    let noun = if n == 1 { "book" } else { "books" };
                    row.child(format!("Clear Fast and High Accuracy pages for {n} {noun} ({}) on this device?", bytes(total)))
                        .child(div().mt_2().text_sm().text_color(t.quiet).child("Your PDFs, notes, positions, settings and downloaded model will stay."))
                        .child(div().mt_2().flex().gap_2().child(toggle("Cancel", false, cx))
                            .child(ui::plate("Clear All", t.base200, t.text, &t).px_3().h(px(44.))
                                .on_click(cx.listener(|this, _, _, cx| this.clear_saved_reflows(cx)))))
                })))
            })
            // A fast clear can finish between frames. Animate the changed list itself.
            .child(ui::moves(("saved reflows", books.len()), ui::How::Fades, motion::MENU, ui::card(rows, &t)))
            .child(hint("Preparation starts near your reading position and continues through the whole book. Clearing saved pages keeps your PDF, reading position and notes."))
    }

    fn page_actions(&self, hash: &str, options: Options, saved: Option<&plans::Summary>, installed: bool, cx: &mut Context<Self>) -> Div {
        let (state, t, quality) = (&self.shelf.reflows, self.theme, options.quality);
        let hint = |s: &'static str| div().mt_2().text_sm().text_color(t.quiet).child(s);
        if let Some((book, q, stop, action)) = &state.active {
            if book != hash || *q != quality && self.sub == Some(Sub::Reflows) {
                return div();
            }
            if *action == Action::Clear {
                return div().child(ui::moves("clearing version", ui::How::Fades, motion::MENU, hint("Clearing saved pages…")));
            }
            let label = if stop.load(Relaxed) { "Pausing…" } else if *q == quality { "Pause" }
                else if *q == Quality::Fast { "Pause Fast" } else { "Pause High Accuracy" };
            let stop = stop.clone();
            if *action == Action::Page { return div().child(hint("Refreshing this page…")) }
            let part = saved.map_or(0., |s| if *action == Action::Refresh {
                fraction(s.saved.saturating_sub(s.older.len()) as u64, s.saved as u64)
            } else { fraction(s.saved as u64, s.total as u64) });
            return div().when(*q == quality, |el| el.child(self.reflow_progress("book preparation", part, None)))
                .child(ui::plate(label, t.base200, t.text, &t).mt_2()
                    .on_click(cx.listener(move |_, _, _, cx| { stop.store(true, Relaxed); cx.notify(); })));
        }
        if state.transfer.is_some() || state.clearing { return div() }
        let ready = quality == Quality::Fast || installed;
        let more = state.more.as_ref().is_some_and(|(book, q)| book == hash && *q == quality);
        let button = |label: &'static str, action, cx: &mut Context<Self>| {
            let hash = hash.to_owned();
            ui::plate(label, t.base200, t.text, &t).px_3().h(px(44.))
                .on_click(cx.listener(move |this, _, _, cx| this.run_reflow(hash.clone(), quality, action, cx)))
        };
        let primary = prepare_label(saved, options).filter(|_| ready);
        let same = saved.filter(|s| s.options == options);
        let older = same.is_some_and(|s| !s.older.is_empty());
        let here = self.reader.as_ref().filter(|r| r.book.hash == hash).and_then(|r| cfi::section(&r.place));
        let actions = div().flex().items_center().gap_2().mt_2()
            .when(ready && !older && same.is_some_and(|s| s.saved == s.total), |el| {
                el.child(ui::icon("MdCheck", 18., t.tint(t.primary, 1.))).child("Ready")
            })
            .when_some(primary, |el, label| el.child(button(label, Action::Prepare, cx)))
            .when(ready && older && primary.is_none(), |el| el.child(button("Refresh older pages", Action::Refresh, cx)))
            .when(saved.is_some(), |el| {
                let hash = hash.to_owned();
                el.child(ui::button("IoEllipsisVertical", 18., "Manage saved pages", &t).ml_auto().size(px(44.))
                    .when(more, |b| b.bg(t.base200))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.shelf.reflows.more = (!more).then(|| (hash.clone(), quality));
                        cx.notify();
                    })))
            });
        let finished = match &state.finished {
            Some((Finished::Book(book, q), pop, _)) if book == hash && *q == quality => Some(*pop),
            _ => None,
        };
        div().when_some(finished, |el, pop| el.child(self.reflow_progress("book preparation", 1., Some(pop))))
            .when(saved.is_some_and(|s| s.options != options), |el| el.child(hint("Saved with different settings. Rebuild to replace these pages.")))
            .child(actions)
            .child(ui::at_times(SharedString::from(format!("saved pages {hash} {quality:?}")), (more && saved.is_some()).then(|| {
                div().when(older, |el| {
                    let pages = &same.unwrap().older;
                    let mut list = pages.iter().take(10).map(|n| (n + 1).to_string()).collect::<Vec<_>>().join(", ");
                    if pages.len() > 10 { list.push_str(", …"); }
                    el.child(div().mt_2().text_sm().text_color(t.quiet).child(format!("Earlier reflow engine · Pages {list}")))
                }).child(div().flex().flex_wrap().gap_2().mt_2()
                    .when(ready && same.is_some() && here.is_some(), |el| el.child(button("Refresh this page", Action::Page, cx)))
                    .when(ready && older && primary.is_some(), |el| el.child(button("Refresh older pages", Action::Refresh, cx)))
                    .when(ready, |el| el.child(button("Rebuild", Action::Regenerate, cx)))
                    .child(button("Clear", Action::Clear, cx)))
                    .child(hint("Clearing this version keeps your notes and place in the original PDF."))
            })))
    }

    pub fn reflow_mode(&self) -> Option<bool> {
        let reader = self.reader.as_ref()?;
        (reader.book.format == "PDF" && reader.page.is_some()).then_some(!reader.fixed)
    }

    pub fn reflow_switch(&self, on: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let modes = [(false, "Original PDF"), (true, "Reflow")].map(|(enabled, label)| {
            let selected = enabled == on;
            colors::segment(label, (enabled as usize, 2), selected, &t)
                .aria_toggled(if selected { gpui::Toggled::True } else { gpui::Toggled::False })
                .flex_grow(1.).px_2().h(px(40.)).child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !selected { this.switch_reflow(enabled); }
                    cx.notify();
                }))
        });
        div().flex_none().flex().gap_1().items_center()
            .child(colors::track(&t).flex_grow(1.).children(modes))
            .child(ui::button("MdSettings", 18., "Reflow settings", &t).size(px(44.))
                .on_click(cx.listener(|this, _, _, cx| this.reflow_options(cx))))
    }

    pub fn switch_reflow(&mut self, enabled: bool) {
        if self.reflow_mode() != Some(!enabled) { return }
        let Some(r) = self.reader.as_mut() else { return };
        if r.reflow_panel.is_some() { return }
        r.auto = None;
        r.close_popups();
        let options = enabled.then(|| {
            let file = lock(&self.library).book_dir(&r.book.hash).join("reflow.json");
            read_options(&file).unwrap_or_else(|| mods::mods().reflow)
        });
        r.ask(Ask::Reflow(options));
    }

    pub fn reflow_options(&mut self, cx: &mut Context<Self>) {
        if self.reflow_mode().is_none() { return }
        if let Some(r) = &mut self.reader {
            self.menu = None;
            self.tray = None;
            self.shelf.reflows.more = None;
            self.unfolded.remove("reflow-details");
            let file = lock(&self.library).book_dir(&r.book.hash).join("reflow.json");
            r.bars = false;
            r.close_popups();
            r.reflow_panel = Some(Panel { local: read_options(&file), ..Panel::default() });
            self.check_reflow_pages(cx);
            cx.notify();
        }
    }

    fn set_reflow_options(&mut self, options: Option<Options>, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let Some(panel) = &mut r.reflow_panel else { return };
        if panel.local == options { return }
        if self.shelf.reflows.active.as_ref().is_some_and(|(hash, _, _, _)| *hash == r.book.hash) {
            return self.say("Pause preparation before changing this PDF’s settings.", false, cx);
        }
        let file = lock(&self.library).book_dir(&r.book.hash).join("reflow.json");
        match write_options(&file, options) {
            Ok(()) => {
                self.shelf.reflows.more = None;
                panel.local = options;
                panel.saved = None;
                if !r.fixed {
                    let updated = panel.options();
                    r.ask(Ask::Reflow(Some(updated)));
                }
                self.check_reflow_pages(cx);
            }
            Err(e) => self.say(format!("Could not save reflow options. {e}"), true, cx),
        }
        cx.notify();
    }

    pub fn render_reflow_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let reader = self.reader.as_ref()?;
        let panel = reader.reflow_panel.as_ref()?;
        let (local, options) = (panel.local, panel.options());
        let installed = model::installed();
        let row = |group: &'static str, label: &'static str, option: Options, cx: &mut Context<Self>| {
            let on = option == options;
            div().id(gpui::SharedString::from(format!("{group} {label}"))).role(Role::RadioButton).aria_label(format!("{group}, {label}"))
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .min_h(px(46.)).px_3().flex().items_center().justify_between().cursor_pointer()
                .hover(move |s| s.bg(t.base200)).child(label)
                .when(on, |el| el.child(ui::icon("MdCheck", 20., t.tint(t.primary, 1.))))
                .on_click(cx.listener(move |this, _, _, cx| this.set_reflow_options(Some(option), cx))).into_any_element()
        };
        let quality = QUALITY.map(|(quality, label)| {
            let on = options.quality == quality;
            colors::segment(label, ((quality == Quality::HighAccuracy) as usize, 2), on, &t)
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .flex_grow(1.).h(px(44.)).child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if !on { this.set_reflow_options(Some(Options { quality, ..options }), cx); }
                }))
        });
        let hint = |text: &'static str| div().mt_2().text_sm().text_color(t.quiet).child(text);
        let details = self.is_unfolded("reflow-details").then(|| {
            let math = MATH.map(|(math, label)| row("Math", label, Options { math, ..options }, cx));
            let notes = NOTES.map(|(notes, label)| row("Footnotes", label, Options { notes, ..options }, cx));
            div()
                .child(ui::heading("Math", &t).mt_3()).child(ui::full_card(math, &t))
                .child(hint(match options.math {
                    Math::Auto => "Keep complex formulas as printed and reflow ordinary text.",
                    Math::Original => "Keep lines containing formulas as printed.",
                    Math::Text => "Use the reading font for simple symbols. Preserve complex formulas.",
                }))
                .child(ui::heading("Footnotes", &t).mt_3()).child(ui::full_card(notes, &t))
                .child(hint(match options.notes {
                    Notes::Auto => "Keep detected footnotes on the page.",
                    Notes::Inline => "Group notes below the text with a divider.",
                    Notes::Popup => "Tap a linked number to read its note. Unmatched notes stay on the page.",
                    Notes::None => "Treat possible notes as ordinary text.",
                }))
        });
        let content = div()
            .child(ui::heading("Quality", &t).mt_1().pl_0()).child(colors::track(&t).children(quality))
            .child(hint(if options.quality == Quality::Fast {
                "Best for simple pages. Uses less power."
            } else {
                "On-device layout detection for formulas, tables and figures."
            }))
            .when(options.quality == Quality::HighAccuracy && (!installed || self.shelf.reflows.model_finished().is_some()), |el| el.child(self.model_controls(cx).px_0()))
            .child(ui::heading("Saved pages", &t).mt_4().pl_0())
            .when_else(panel.checking.is_some() && panel.saved.is_none(), |el| el.child(hint("Checking saved pages…")), |el| {
                el.child(description(panel.saved.as_ref()))
                    .child(self.page_actions(&reader.book.hash, options, panel.saved.as_ref(), installed, cx))
            })
            .child(ui::rule(&t).mt_3())
            .child(self.fold("reflow-details", "Math and footnotes", "RiFontFamily", 12., cx).pl_0())
            .child(ui::at_times("reflow-options", details))
            .child(hint(if local.is_some() { "Custom settings for this PDF." } else { "Using Mods defaults. Changes affect only this PDF." }))
            .when(local.is_some(), |el| el.child(ui::plate("Use Mods defaults", t.base200, t.text, &t)
                .mt_3().w_full().h(px(44.)).on_click(cx.listener(|this, _, _, cx| this.set_reflow_options(None, cx)))));
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            cx.stop_propagation();
            if let Some(r) = &mut this.reader {
                r.reflow_panel = None;
            }
            cx.notify();
        };
        let head = div().flex_none().flex().items_center().justify_between().pl_5().pr_1().py_1().border_b_1().border_color(t.lines())
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Reflow settings"))
            .child(ui::button("MdClose", 18., "Close", &t).size(px(48.)).on_click(cx.listener(move |this, _, _, cx| close(this, cx))));
        let inside = div().id("reflow-panel").px_5().pt_2().pb_5().child(content);
        let body = ui::scrolls(div().max_h(px((ui::high() * 0.85 - 60.).max(72.))), inside);
        let shade = ui::darkens(div().absolute().inset_0().occlude(), if t.eink { 0. } else { 0.36 })
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| close(this, cx)));
        Some(div().absolute().inset_0().flex().items_center().justify_center().p_3()
            .child(shade).child(ui::dialog_box(448., &t).child(head).child(body)).into_any_element())
    }
}

#[test]
fn an_open_local_pdf_can_be_prepared_without_importing_it() {
    let mut book = Book { hash: "open".into(), format: "PDF".into(), downloaded_at: Some(1), deleted_at: Some(2), ..Default::default() };
    assert!(preparable(&book, Some("open")));
    assert!(!preparable(&book, Some("other")));
    assert!(!preparable(&book, None));
    book.deleted_at = None;
    assert!(preparable(&book, None));
    book.downloaded_at = None;
    assert!(!preparable(&book, Some("open")));
}

#[test]
fn progress_waits_for_success_before_showing_completion() {
    assert_eq!(fraction(0, 0), 0.);
    assert_eq!(fraction(48, 96), 0.5);
    assert!(fraction(model::BYTES, model::BYTES) < 1.);
    let options = Options::default();
    let mut saved = plans::Summary { options, saved: 4, total: 5, ..Default::default() };
    assert!(!complete(Some(&saved), options, false));
    saved.saved = 5;
    assert!(!complete(Some(&saved), options, true));
    assert!(!complete(Some(&saved), Options { math: Math::Text, ..options }, false));
    assert!(complete(Some(&saved), options, false));
}

#[test]
fn only_matching_partial_pages_can_resume() {
    let options = Options::default();
    let mut saved = plans::Summary { options, saved: 4, total: 8, ..Default::default() };
    assert_eq!(prepare_label(None, options), Some("Prepare"));
    assert_eq!(prepare_label(Some(&saved), options), Some("Resume"));
    assert_eq!(prepare_label(Some(&saved), Options { math: Math::Text, ..options }), None);
    assert_eq!(prepare_label(Some(&saved), Options { quality: Quality::HighAccuracy, ..options }), None);
    saved.saved = saved.total;
    assert_eq!(prepare_label(Some(&saved), options), None);
}

#[test]
fn shelf_looks_once_per_revision_and_only_for_available_pdfs() {
    let saved = Saved::default();
    let mut book = Book { hash: "pdf".into(), format: "PDF".into(), ..Default::default() };
    assert!(!saved.has(&book, 0, || panic!("cloud-only book")));
    book.downloaded_at = Some(1);
    assert!(!saved.has(&book, 0, || false));
    assert!(!saved.has(&book, 0, || panic!("frame repeated")));
    assert!(saved.has(&book, 1, || true));
    assert!(saved.has(&book, 1, || panic!("frame repeated")));
    assert!(!saved.has(&book, 2, || false));
    book.format = "EPUB".into();
    assert!(!saved.has(&book, 3, || panic!("EPUB")));
}

#[test]
fn per_book_preferences_survive_reopening_and_can_follow_mods_again() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&dir).unwrap();
    let file = dir.join("reflow.json");
    let options = Options { math: Math::Original, notes: Notes::Popup, quality: Quality::HighAccuracy };
    assert_eq!(read_options(&file), None);
    write_options(&file, Some(options)).unwrap();
    assert_eq!(read_options(&file), Some(options));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    write_options(&file, None).unwrap();
    assert_eq!(read_options(&file), None);
    fs::remove_dir(dir).unwrap();
}
