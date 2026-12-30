//! PDF-specific preferences. The generated chapters use the regular EPUB reader.
use crate::{Readest, dialogs::bytes, integrations::apart, mods, ui};
use futures::{StreamExt, channel::mpsc};
use gpui::{AnyElement, Context, Div, FontWeight, Role, div, prelude::*, px};
use readest_core::{cfi, library::{Book, lock}, pdf::{model, plans, reflow::{Math, Notes, Options, Quality}}, reader::Ask};
use std::{cell::{Cell, RefCell}, collections::HashMap, fs, io, path::Path, sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}}, time::{Duration, Instant}};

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

pub struct Panel {
    local: Option<Options>,
}

#[derive(Default)]
pub struct Saved {
    known: RefCell<HashMap<String, (u64, bool)>>,
    books: Option<Vec<(Arc<Book>, Quality, Option<plans::Summary>)>>,
    transfer: Option<(Arc<AtomicBool>, u64)>,
    active: Option<(String, Quality, Arc<AtomicBool>)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Action { Prepare, Regenerate, Clear }

// A second reader window shares the same library and processing budget.
static BUSY: AtomicBool = AtomicBool::new(false);

fn description(saved: Option<&plans::Summary>) -> String {
    let Some(s) = saved else { return "No pages saved".into() };
    let original = if s.original > 0 { format!(" · {} original layout", s.original) } else { String::new() };
    format!("{} of {} pages{original} · {}", s.saved, s.total, bytes(s.bytes))
}

impl Saved {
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
        if self.shelf.reflows.active.is_some() { return }
        self.shelf.reflows.books = None;
        let current = self.reader.as_ref().map(|r| r.book.hash.clone());
        let library = self.library.clone();
        let work = cx.background_spawn(async move {
            let books: Vec<_> = {
                let library = lock(&library);
                library.on_shelf().filter(|b| b.format == "PDF" && b.downloaded_at.is_some())
                    .map(|b| (b.clone(), library.book_dir(&b.hash))).collect()
            };
            let mut rows = Vec::new();
            let installed = model::installed();
            for (book, dir) in books {
                for (quality, _) in QUALITY {
                    let saved = plans::summary_for(&dir, quality);
                    if saved.is_some() || (Some(&book.hash) == current.as_ref() && (quality == Quality::Fast || installed)) {
                        rows.push((book.clone(), quality, saved));
                    }
                }
            }
            rows.sort_by_key(|(b, _, _)| (Some(&b.hash) != current.as_ref(), b.title.to_lowercase()));
            rows
        });
        cx.spawn(async move |this, cx| {
            let rows = work.await;
            let _ = this.update(cx, |this, cx| {
                this.shelf.reflows.books = Some(rows);
                cx.notify();
            });
        }).detach();
    }

    fn run_reflow(&mut self, hash: String, quality: Quality, action: Action, cx: &mut Context<Self>) {
        if BUSY.swap(true, Relaxed) {
            return self.say("A reflow is already in progress.", false, cx);
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.shelf.reflows.active = Some((hash.clone(), quality, stop.clone()));
        let (library, defaults) = (self.library.clone(), mods::mods().reflow);
        let here = self.reader.as_ref().filter(|r| r.book.hash == hash).and_then(|r| cfi::section(&r.place));
        let (tell, mut updates) = mpsc::unbounded();
        let done = apart(move || {
            let (dir, file, start) = {
                let library = lock(&library);
                let book = library.book(&hash).filter(|b| b.downloaded_at.is_some() && b.deleted_at.is_none()).ok_or("This PDF is no longer on this device.")?;
                let start = here.or_else(|| library.peek_book(&hash).config().location.as_deref().and_then(cfi::section)).unwrap_or(0);
                (library.book_dir(&hash), library.book_path(book), start)
            };
            if action != Action::Clear && quality == Quality::HighAccuracy && !model::installed() {
                return Err("Download High Accuracy to prepare more pages.".into());
            }
            if action != Action::Prepare {
                plans::clear_mode(&dir, quality).map_err(|e| e.to_string())?;
            }
            if action == Action::Clear { return Ok(()) }
            let mut options = read_options(&dir.join("reflow.json")).unwrap_or(defaults);
            options.quality = quality;
            let last = Cell::new(Instant::now());
            plans::prepare(&dir, &file, options, start, || {
                if last.get().elapsed() >= Duration::from_millis(500) {
                    last.set(Instant::now());
                    let _ = tell.unbounded_send(plans::summary_for(&dir, quality));
                }
                stop.load(Relaxed)
            })
        });
        cx.spawn(async move |this, cx| {
            while let Some(saved) = updates.next().await {
                let _ = this.update(cx, |this, cx| {
                    let state = &mut this.shelf.reflows;
                    if let Some((hash, quality, _)) = &state.active && let Some(books) = &mut state.books
                        && let Some(row) = books.iter_mut().find(|(b, q, _)| b.hash == *hash && q == quality) {
                        row.2 = saved;
                        cx.notify();
                    }
                });
            }
            let result = done.await.unwrap_or_else(|_| Err("Reflow stopped unexpectedly.".into()));
            BUSY.store(false, Relaxed);
            let _ = this.update(cx, |this, cx| {
                this.shelf.reflows.active = None;
                if let Err(message) = result {
                    this.say(message, true, cx);
                }
                this.look_at_reflows(cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn change_model(&mut self, remove: bool, cx: &mut Context<Self>) {
        if BUSY.swap(true, Relaxed) {
            return self.say("Wait for the current reflow or download to finish.", false, cx);
        }
        let stop = Arc::new(AtomicBool::new(false));
        self.shelf.reflows.transfer = Some((stop.clone(), 0));
        let (tx, mut progress) = mpsc::unbounded();
        let done = apart(move || {
            if remove { return model::remove() }
            let mut last = Instant::now();
            model::download(|n| {
                if last.elapsed() >= Duration::from_millis(250) {
                    let _ = tx.unbounded_send(n);
                    last = Instant::now();
                }
                !stop.load(Relaxed)
            })
        });
        cx.spawn(async move |this, cx| {
            while let Some(n) = progress.next().await {
                let _ = this.update(cx, |this, cx| {
                    if let Some((_, bytes)) = &mut this.shelf.reflows.transfer {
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
                } else if !remove && let Some(reader) = &this.reader {
                    reader.ask(Ask::ReflowModelReady);
                }
                this.look_at_reflows(cx);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn model_controls(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let installed = model::installed();
        let mut card = div().px_4().py_3();
        if let Some((stop, n)) = &self.shelf.reflows.transfer {
            let stop = stop.clone();
            card = card.child(format!("{} of {}", bytes(*n), bytes(model::BYTES)))
                .child(ui::plate("Cancel download", t.base200, t.text, &t).mt_2()
                    .on_click(cx.listener(move |_, _, _, cx| { stop.store(true, Relaxed); cx.notify(); })));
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
        let panel = div().child(ui::heading("High Accuracy", &t).mt_0()).child(self.model_controls(cx));
        let Some(books) = &state.books else { return panel.child(hint("Checking saved pages…")) };
        if books.is_empty() {
            return panel.child(hint("Open a PDF and choose Reflow in View Options. Pages are saved on this device as you read."));
        }
        let total: u64 = books.iter().filter_map(|(_, _, s)| s.as_ref()).map(|s| s.bytes).sum();
        let installed = model::installed();
        let rows = books.iter().enumerate().map(|(i, (book, quality, saved))| {
            let quality = *quality;
            let label = if quality == Quality::Fast { "Fast" } else { "High Accuracy" };
            let ready = quality == Quality::Fast || installed;
            let button = |label: &'static str, action, cx: &mut Context<Self>| {
                let hash = book.hash.clone();
                ui::plate(label, t.base200, t.text, &t).px_3().on_click(cx.listener(move |this, _, _, cx| this.run_reflow(hash.clone(), quality, action, cx)))
            };
            let actions = div().flex().flex_wrap().gap_2().mt_2();
            let actions = match &state.active {
                Some((hash, q, stop)) if *hash == book.hash && *q == quality => {
                    let stop = stop.clone();
                    actions.child(ui::plate(if stop.load(Relaxed) { "Pausing…" } else { "Pause" }, t.base200, t.text, &t).on_click(cx.listener(move |_, _, _, cx| {
                        stop.store(true, Relaxed);
                        cx.notify();
                    })))
                }
                Some(_) => actions,
                None => actions
                    .when(ready && saved.as_ref().is_none_or(|s| s.saved < s.total), |el| el.child(button(if saved.is_some() { "Resume" } else { "Prepare" }, Action::Prepare, cx)))
                    .when(ready && saved.is_some(), |el| el.child(button("Regenerate", Action::Regenerate, cx)))
                    .when(saved.is_some(), |el| el.child(button("Clear", Action::Clear, cx))),
            };
            div().id(("saved-pdf", i)).w_full().py_3()
                .child(div().line_clamp(2).font_weight(FontWeight::MEDIUM).child(book.title.clone()))
                .child(div().mt_1().text_sm().text_color(t.quiet).child(format!("{label} · {}", description(saved.as_ref()))))
                .child(actions).into_any_element()
        });
        panel.child(ui::heading(format!("{} on this device", bytes(total)), &t).mt_0())
            .child(ui::card(rows, &t))
            .child(hint("Preparation starts near your reading position and continues through the whole book. Clearing saved pages keeps your PDF, reading position and notes."))
    }

    pub fn switch_reflow(&mut self, enabled: bool) {
        let Some(r) = self.reader.as_mut() else { return };
        r.bars = false;
        r.auto = None;
        r.close_popups();
        let options = enabled.then(|| {
            let file = lock(&self.library).book_dir(&r.book.hash).join("reflow.json");
            read_options(&file).unwrap_or_else(|| mods::mods().reflow)
        });
        r.ask(Ask::Reflow(options));
    }

    pub fn reflow_options(&mut self) {
        if let Some(r) = &mut self.reader {
            let file = lock(&self.library).book_dir(&r.book.hash).join("reflow.json");
            r.bars = false;
            r.reflow_panel = Some(Panel { local: read_options(&file) });
        }
    }

    fn set_reflow_options(&mut self, options: Option<Options>, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let file = lock(&self.library).book_dir(&r.book.hash).join("reflow.json");
        match write_options(&file, options) {
            Ok(()) => {
                r.reflow_panel = Some(Panel { local: options });
                r.ask(Ask::Reflow(Some(options.unwrap_or_else(|| mods::mods().reflow))));
            }
            Err(e) => self.say(format!("Could not save reflow options. {e}"), true, cx),
        }
        cx.notify();
    }

    pub fn render_reflow_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let local = self.reader.as_ref()?.reflow_panel.as_ref()?.local;
        let options = local.unwrap_or_else(|| mods::mods().reflow);
        let row = |group: &'static str, label: &'static str, option: Options, cx: &mut Context<Self>| {
            let on = option == options;
            div().id(gpui::SharedString::from(format!("{group} {label}"))).role(Role::RadioButton).aria_label(format!("{group}, {label}"))
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .min_h(px(46.)).px_3().flex().items_center().justify_between().cursor_pointer()
                .hover(move |s| s.bg(t.base200)).child(label)
                .when(on, |el| el.child(ui::icon("MdCheck", 20., t.tint(t.primary, 1.))))
                .on_click(cx.listener(move |this, _, _, cx| this.set_reflow_options(Some(option), cx))).into_any_element()
        };
        let quality = QUALITY.map(|(quality, label)| row("Quality", label, Options { quality, ..options }, cx));
        let math = MATH.map(|(math, label)| row("Math", label, Options { math, ..options }, cx));
        let notes = NOTES.map(|(notes, label)| row("Footnotes", label, Options { notes, ..options }, cx));
        let hint = |text: &'static str| div().mt_2().text_sm().text_color(t.quiet).child(text);
        let content = div()
            .child(hint(if local.is_some() { "Saved for this PDF on this device." } else { "Using defaults from Mods. Changes apply only to this PDF." }))
            .child(ui::heading("Quality", &t).mt_3()).child(ui::full_card(quality, &t))
            .when(options.quality == Quality::HighAccuracy, |el| {
                if model::installed() {
                    el.child(hint("Use on-device layout detection for formulas, tables and figures."))
                } else {
                    el.child(self.model_controls(cx))
                }
            })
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
            .when(local.is_some(), |el| el.child(ui::plate("Use Mods defaults", t.base200, t.text, &t)
                .mt_3().w_full().h(px(48.)).on_click(cx.listener(|this, _, _, cx| this.set_reflow_options(None, cx)))));
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            cx.stop_propagation();
            if let Some(r) = &mut this.reader {
                r.reflow_panel = None;
            }
            cx.notify();
        };
        let head = div().flex_none().flex().items_center().justify_between().pl_5().pr_1().py_1().border_b_1().border_color(t.lines())
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Reflow options"))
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
