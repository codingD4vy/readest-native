//! Advanced Settings: backups, where the library is, its cache, and the PIN. The work is the core's `keep`.

use crate::{
    Readest,
    dialogs::{Dialog, bytes},
    theme,
    ui::{self, icon},
    windows::{Common, each},
};
use futures::{StreamExt, channel::mpsc};
use gpui::{AnyElement, Context, Div, Font, FontWeight, Hsla, KeyDownEvent, PathPromptOptions, Stateful, Window, div, prelude::*, px};
use readest_core::{
    keep::{self, Leftover},
    library::lock,
    phone,
    sync::Do,
};
use std::{
    path::PathBuf,
    sync::LazyLock,
    time::{Duration, Instant},
};

/// What blinks goes by this.
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

const RED: u32 = 0xff6f70;
const GREEN: u32 = 0x00d390;
const YELLOW: u32 = 0xfcb700;

/// How far some work is: so many done, of how many, and what is next.
pub type Work = (usize, usize, String);

#[derive(Clone)]
pub enum State {
    Idle,
    Working(Work),
    Done(String),
    Failed(String),
}

pub enum Keep {
    /// Whether a restore, and whether the library, the settings and what the reader signs in to services with go in.
    Backup { state: State, restores: bool, books: bool, settings: bool, keys: bool },
    /// What is there to delete, once that is known; whether that of deleted books counts; and whether the reader is asked.
    Cache { state: State, files: Option<Vec<Leftover>>, deleted: bool, asks: bool },
    /// How many files the library has, and how large they are; and where to.
    Move { state: State, size: Option<(usize, u64)>, to: Option<PathBuf> },
    Pin(Pin),
}

#[derive(Clone, Copy, PartialEq)]
pub enum PinFor {
    Unlock,
    Set,
    Change,
    Disable,
}

/// The current PIN, the new one, and that again.
pub struct Pin {
    pub what: PinFor,
    typed: [String; 3],
    at: usize,
    error: Option<&'static str>,
    /// It shakes, for having been wrong.
    shaken: Option<Instant>,
    /// The phone knows its reader otherwise, and (`Some(true)`) is looking: then there is nothing else to see.
    looks: Option<bool>,
}

impl Keep {
    pub fn is_pin(&self) -> bool {
        matches!(self, Self::Pin(_))
    }
}

impl Pin {
    pub fn new(what: PinFor) -> Self {
        Self { what, typed: Default::default(), at: if what == PinFor::Set { 1 } else { 0 }, error: None, shaken: None, looks: None }
    }

    fn fields(&self) -> &'static [usize] {
        match self.what {
            PinFor::Unlock | PinFor::Disable => &[0],
            PinFor::Set => &[1, 2],
            PinFor::Change => &[0, 1, 2],
        }
    }
}

impl Readest {
    /// The lines of the menu.
    pub fn advanced_items(&self, el: Div, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let line = |label: &'static str, cx: &mut Context<Self>, make: fn() -> Keep| {
            self.pick(label, "", cx, move |this, _, cx| {
                this.dialog = Some(Dialog::Keep(Box::new(make())));
                this.begin_keep(cx);
            })
        };
        let backup = || Keep::Backup { state: State::Idle, restores: false, books: true, settings: true, keys: false };
        let locked = self.settings.pin_code_enabled;
        let refreshing = self.refreshing.clone();
        let refresh = ui::item("Refresh Metadata", "", &t)
            .when_some(refreshing.clone(), |el, at| el.opacity(0.5).child(div().text_xs().text_color(t.quiet).child(at)))
            .when(refreshing.is_none(), |el| el.on_click(cx.listener(|this, _, _, cx| this.refresh_metadata(cx))));
        el.child(line("Backup & Restore", cx, backup))
            // ponytail: Readest has it on Android too, for memory cards.
            .when(!phone(), |el| el.child(line("Change Data Location", cx, || Keep::Move { state: State::Idle, size: None, to: None })))
            .child(refresh)
            .child(line("Manage Cache", cx, || Keep::Cache { state: State::Idle, files: None, deleted: false, asks: false }))
            .when(!locked, |el| el.child(line("Set PIN…", cx, || Keep::Pin(Pin::new(PinFor::Set))).tooltip(ui::tip("Require a 4-digit PIN to open Readest", &t))))
            .when(locked, |el| {
                el.child(line("Change PIN…", cx, || Keep::Pin(Pin::new(PinFor::Change)))).child(line("Disable PIN…", cx, || Keep::Pin(Pin::new(PinFor::Disable))))
                    .when(crate::device::recognizes(), |el| {
                        let on = self.settings.biometric_unlock_enabled;
                        el.child(ui::item("Unlock with biometrics", ui::check(on), &t).on_click(cx.listener(move |this, _, _, cx| {
                            this.set(|s| s.biometric_unlock_enabled = !on);
                            cx.notify();
                        })))
                    })
            })
    }

    fn keep(&mut self) -> Option<&mut Keep> {
        match &mut self.dialog {
            Some(Dialog::Keep(k)) => Some(k),
            _ => None,
        }
    }

    /// Whether something runs that isn't to be left.
    pub fn is_keeping(&self) -> bool {
        let Some(Dialog::Keep(k)) = &self.dialog else { return false };
        matches!(&**k, Keep::Backup { state: State::Working(_), .. } | Keep::Cache { state: State::Working(_), .. } | Keep::Move { state: State::Working(_), .. })
    }

    /// Finds out what a dialog that was just opened tells.
    pub fn begin_keep(&mut self, cx: &mut Context<Self>) {
        let library = self.library.clone();
        match self.keep() {
            Some(Keep::Cache { deleted, files, asks, .. }) => {
                (*files, *asks) = (None, false);
                let deleted = *deleted;
                let found = cx.background_spawn(async move { keep::leftovers(&library, deleted) });
                cx.spawn(async move |this, cx| {
                    let found = found.await;
                    let _ = this.update(cx, |this, cx| {
                        // Not of an older look, which could have had other files.
                        if let Some(Keep::Cache { state, files, deleted: now, .. }) = this.keep() && *now == deleted {
                            match found {
                                Ok(found) => *files = Some(found),
                                Err(_) => *state = State::Failed("Failed to read cache".into()),
                            }
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            Some(Keep::Move { .. }) => {
                let dir = lock(&library).dir().to_owned();
                let found = cx.background_spawn(async move { keep::size(&dir) });
                cx.spawn(async move |this, cx| {
                    let found = found.await;
                    let _ = this.update(cx, |this, cx| {
                        if let Some(Keep::Move { size, .. }) = this.keep() {
                            *size = found.ok();
                        }
                        cx.notify();
                    });
                })
                .detach();
            }
            _ => {}
        }
    }

    /// Does something slow, tells how far it is, and then what came of it.
    fn work<T: Send + 'static>(
        &mut self, cx: &mut Context<Self>, does: impl FnOnce(keep::Told) -> T + Send + 'static, at: fn(&mut Self, Work),
        then: impl FnOnce(&mut Self, T, &mut Context<Self>) + 'static,
    ) {
        let (sender, mut steps) = mpsc::unbounded();
        let done = cx.background_spawn(async move {
            does(&mut |at, of, what| drop(sender.unbounded_send((at, of, what.to_owned()))))
        });
        cx.spawn(async move |this, cx| {
            while let Some(step) = steps.next().await {
                // Only the last of those that came at once.
                let step = std::iter::from_fn(|| steps.try_recv().ok()).last().unwrap_or(step);
                let _ = this.update(cx, |this, cx| {
                    at(this, step);
                    cx.notify();
                });
            }
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                then(this, done, cx);
                cx.notify();
            });
        })
        .detach();
    }

    fn keep_is(&mut self, now: State) {
        if let Some(Keep::Backup { state, .. } | Keep::Cache { state, .. } | Keep::Move { state, .. }) = self.keep() {
            *state = now;
        }
    }

    fn at_work(&mut self, work: Work) {
        self.keep_is(State::Working(work));
    }

    fn back_up(&mut self, cx: &mut Context<Self>) {
        let Some(Keep::Backup { restores, books, settings, keys, .. }) = self.keep() else { return };
        *restores = false;
        let (books, settings, keys) = (*books, *settings, *settings && *keys);
        let name = format!("readest-backup-{}.zip", jiff::Zoned::now().strftime("%Y-%m-%d"));
        let to = crate::device::save_path(cx, dirs::document_dir(), &name);
        cx.spawn(async move |this, cx| {
            let to = to.await;
            let _ = this.update(cx, |this, cx| match to {
                Ok(Some(to)) => {
                    this.at_work((0, 0, String::new()));
                    let library = this.library.clone();
                    this.work(cx, move |told| keep::back_up(&library, &to, books, settings, keys, told).and_then(|()| crate::device::put(&to)), Self::at_work, |this, done, _| {
                        this.keep_is(match done {
                            Ok(()) => State::Done("Your backup has been saved to the selected location.".into()),
                            Err(e) => State::Failed(format!("Backup failed: {e}")),
                        });
                    });
                }
                Err(e) => this.keep_is(State::Failed(format!("Backup failed: {e}"))),
                _ => {}
            });
        })
        .detach();
    }

    fn restore(&mut self, cx: &mut Context<Self>) {
        if let Some(Keep::Backup { restores, .. }) = self.keep() {
            *restores = true;
        }
        let from = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Select Backup".into()) });
        cx.spawn(async move |this, cx| {
            let from = from.await;
            let _ = this.update(cx, |this, cx| match from {
                Ok(Ok(Some(from))) if !from.is_empty() => {
                    this.at_work((0, 0, String::new()));
                    let library = this.library.clone();
                    this.work(cx, move |told| keep::restore(&library, &from[0], told), Self::at_work, |this, done, cx| {
                        this.keep_is(match done {
                            Ok(done) => {
                                let books = done.library.then(|| format!("{} books added, {} books updated.", done.added, done.updated));
                                let settings = done.settings.then(|| "Settings have been restored.".to_owned());
                                let damaged = (done.damaged > 0).then(|| format!("Damaged files left out: {}", done.damaged));
                                State::Done(books.into_iter().chain(settings).chain(damaged).collect::<Vec<_>>().join(" "))
                            }
                            Err(e) => State::Failed(format!("Restore failed: {e}")),
                        });
                        this.reset();
                        this.shelf.changed(&this.library);
                        cx.defer(|cx| each(cx, |this, _, cx| {
                            this.reset();
                            cx.notify();
                        }));
                        if this.account.is_some() {
                            this.sync.ask(Do::Library);
                        }
                    });
                }
                Ok(Err(e)) => this.keep_is(State::Failed(format!("Restore failed: {e}"))),
                _ => {}
            });
        })
        .detach();
    }

    fn clear_cache(&mut self, cx: &mut Context<Self>) {
        let library = self.library.clone();
        let Some(Keep::Cache { files, .. }) = self.keep() else { return };
        let Some(files) = files.take() else { return };
        self.at_work((0, files.len(), String::new()));
        self.work(cx, move |told| keep::clear(&library, &files, told), Self::at_work, |this, failed, _| {
            this.keep_is(match failed {
                0 => State::Done("Cache cleared".into()),
                1 => State::Failed("Failed to delete 1 file".into()),
                n => State::Failed(format!("Failed to delete {n} files")),
            });
        });
    }

    fn choose_place(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose New Folder".into()) });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| {
                match (chosen, this.keep()) {
                    (Ok(Ok(Some(paths))), Some(Keep::Move { to, state, .. })) => (*to, *state) = (paths.first().map(|p| keep::folder_in(p)), State::Idle),
                    (Ok(Err(_)), Some(Keep::Move { state, .. })) => *state = State::Failed("Failed to select directory".into()),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn move_library(&mut self, cx: &mut Context<Self>) {
        let (library, root) = (self.library.clone(), cx.global::<Common>().root.clone());
        let Some(Keep::Move { to: Some(to), .. }) = self.keep() else { return };
        let to = to.clone();
        self.at_work((0, 0, String::new()));
        self.work(cx, move |told| keep::move_to(&library, &root, &to, told), Self::at_work, |this, done, _| {
            this.keep_is(match done {
                Ok(()) => State::Done("Your data has been moved to the new location. Please restart the application to complete the process.".into()),
                Err(e) => State::Failed(format!("Migration failed: {e}")),
            });
        });
    }

    fn refresh_metadata(&mut self, cx: &mut Context<Self>) {
        self.refreshing = Some("Loading library...".into());
        let library = self.library.clone();
        let at = |this: &mut Self, (at, of, _): Work| this.refreshing = Some(format!("{at} / {of}").into());
        self.work(cx, move |told| keep::refresh(&library, told), at, |this, read, cx| {
            this.refreshing = Some(if read == 1 { "1 book refreshed".into() } else { format!("{read} books refreshed").into() });
            this.shelf.changed(&this.library);
            if this.account.is_some() {
                this.sync.ask(Do::Library);
            }
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                let _ = this.update(cx, |this, cx| {
                    this.refreshing = None;
                    cx.notify();
                });
            })
            .detach();
        });
        cx.notify();
    }

    pub fn render_keep(&self, keep: &Keep, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match keep {
            Keep::Backup { state, restores, books, settings, keys } => self.render_backup(state, *restores, [*books, *settings, *keys], window, cx),
            Keep::Cache { state, files, deleted, asks } => self.render_cache(state, files.as_deref(), *deleted, *asks, window, cx),
            Keep::Move { state, size, to } => self.render_move(state, *size, to.as_ref(), window, cx),
            Keep::Pin(pin) => self.render_pin_dialog(pin, window, cx),
        }
    }

    fn outlined(&self, label: &'static str, name: &'static str, on: bool) -> Stateful<Div> {
        let t = self.theme;
        let clear = t.base100.opacity(0.);
        let el = ui::plate(label, clear, t.text, &t).when(self.slim, |el| el.h_12()).border_1().border_color(t.text.opacity(if on { 0.8 } else { 0.2 }));
        // The picture goes before the words.
        el.when(!name.is_empty(), |el| el.flex_row_reverse().child(icon(name, 20., t.text))).when(!on, |el| el.opacity(0.4).cursor_default())
    }

    pub fn progress_bar(&self, id: &'static str, part: f32) -> AnyElement {
        let t = self.theme;
        match &t.material {
            Some(m) => crate::material::wavy(id, part, &t, m).into_any_element(),
            None => div().h_2().w_full().rounded_full().overflow_hidden().bg(t.base200).child(ui::grows(id, part, if crate::motion::redux().is_some() { 450. } else { 300. }, div().h_full().rounded_full().bg(t.primary), &t)).into_any_element(),
        }
    }

    /// Work on its way: a bar, what is next, and how much there is.
    fn progress(&self, title: &'static str, (at, of, what): &Work, of_what: &str, window: &mut Window) -> Div {
        let t = self.theme;
        let part = if *of > 0 { *at as f32 / *of as f32 } else { 0. };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div().flex().items_center().gap_2()
                    .child(ui::turning("RiLoader2Line", 16., t.primary, window, &t))
                    .child(div().font_weight(FontWeight::MEDIUM).child(title))
                    .child(div().text_color(t.faint(0.7)).child(format!("{:.0}%", part * 100.))),
            )
            .child(self.progress_bar(title, part))
            .when(!what.is_empty(), |el| el.child(div().truncate().text_xs().text_color(t.faint(0.6)).child(what.clone())))
            .child(div().text_xs().text_color(t.faint(0.6)).child(format!("{at} of {of} {of_what}")))
    }

    fn outcome(&self, good: bool, title: &'static str, text: &str) -> Div {
        let color = theme::hsla(if good { GREEN } else { RED });
        let color = if self.theme.eink { self.theme.text } else { color };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().flex().items_center().gap_2().text_color(color).child(icon(if good { "RiCheckboxCircleFill" } else { "RiErrorWarningFill" }, 20., color)).child(div().font_weight(FontWeight::MEDIUM).child(title)))
            .child(self.boxed(color, text))
    }

    fn boxed(&self, color: Hsla, text: &str) -> Div {
        div().p_3().rounded_lg().border_1().border_color(color.opacity(0.2)).bg(color.opacity(0.1)).text_color(color.opacity(0.8)).child(text.to_owned())
    }

    fn close_button(&self, label: &'static str, cx: &mut Context<Self>) -> Stateful<Div> {
        self.outlined(label, "", true).flex_1().on_click(cx.listener(|this, _, window, cx| {
            this.close_dialog(window, cx);
            cx.notify();
        }))
    }

    fn render_backup(&self, state: &State, restores: bool, [books, settings, keys]: [bool; 3], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let tick = |label: &'static str, on: bool, flip: fn(&mut Keep), cx: &mut Context<Self>| {
            ui::checkbox(label, on, &t).items_start().text_size(px(14.)).line_height(px(20.)).on_click(cx.listener(move |this, _, _, cx| {
                this.keep().map(flip);
                cx.notify();
            }))
        };
        let inside = match state {
            State::Idle => div()
                .flex()
                .flex_col()
                .gap_3()
                .child(div().text_size(px(14.)).line_height(px(20.)).text_color(t.faint(0.7)).child("Create a backup of your library and settings or restore from a previous backup. Restoring will merge with your current library."))
                .child(
                    div().flex().flex_col().gap_2()
                        .child(tick("Library", books, |k| if let Keep::Backup { books, .. } = k { *books = !*books }, cx))
                        .child(tick("Settings", settings, |k| if let Keep::Backup { settings, .. } = k { *settings = !*settings }, cx))
                        .when(settings, |el| el.child(tick("Include account credentials (sync tokens, passwords). The backup file is not encrypted.", keys, |k| if let Keep::Backup { keys, .. } = k { *keys = !*keys }, cx).ml_6().text_color(t.faint(0.7)))),
                )
                .child({
                    let on = books || settings;
                    self.outlined("Create Backup", "RiUploadCloud2Line", on).when(on, |el| el.on_click(cx.listener(|this, _, _, cx| this.back_up(cx))))
                })
                .child(self.outlined("Restore from Backup", "RiDownloadCloud2Line", true).on_click(cx.listener(|this, _, _, cx| this.restore(cx)))),
            State::Working(work) => self.progress(if restores { "Restoring library..." } else { "Creating backup..." }, work, "items", window),
            State::Done(text) => self.outcome(true, if restores { "Restore completed successfully!" } else { "Backup completed successfully!" }, text),
            State::Failed(e) => self.outcome(false, "Operation failed", e),
        };
        let buttons = div().flex().gap_3().pt_2();
        let buttons = match state {
            State::Working(_) => buttons,
            State::Idle => buttons.child(self.close_button("Cancel", cx)),
            _ => buttons.child(self.close_button("Close", cx)).when(matches!(state, State::Failed(_)), |el| {
                el.child(ui::plate("Try Again", t.primary, t.on_primary(), &t).flex_1().on_click(cx.listener(|this, _, _, cx| {
                    this.keep_is(State::Idle);
                    cx.notify();
                })))
            }),
        };
        self.panel_of(if readest_core::phone() { 0.65 } else { 1. }, "Backup & Restore", 520., div().map(|el| if self.slim { el.px_12() } else { el.px_6() }).py_4().flex().flex_col().gap_6().child(inside).child(buttons), cx)
    }

    fn render_cache(&self, state: &State, files: Option<&[Leftover]>, deleted: bool, asks: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let looks = files.is_none() && matches!(state, State::Idle);
        let (n, size) = files.map_or((0, 0), |f| (f.len(), f.iter().map(|f| f.size).sum::<u64>()));
        let sign = match state {
            State::Done(_) => icon("RiCheckboxCircleFill", 32., theme::hsla(GREEN)).into_any_element(),
            State::Failed(_) => icon("RiErrorWarningFill", 28., theme::hsla(RED)).into_any_element(),
            State::Working(_) => ui::turning("RiLoader2Line", 28., t.faint(0.8), window, &t),
            State::Idle if looks => ui::turning("RiLoader2Line", 28., t.faint(0.8), window, &t),
            State::Idle => icon("RiDatabase2Line", 28., t.faint(0.8)).into_any_element(),
        };
        let says = match state {
            State::Done(s) | State::Failed(s) => s.clone(),
            _ if looks => "Calculating cache size...".into(),
            _ => if n == 1 { "1 file".into() } else { format!("{n} files") },
        };
        let hero = div()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .child(div().size_16().rounded_full().bg(t.base200).flex().items_center().justify_center().child(sign))
            .child(
                div().flex().flex_col().items_center().gap_1()
                    .child(div().text_size(px(30.)).line_height(px(36.)).font_weight(FontWeight::BOLD).child(if looks { "—".into() } else { bytes(size) }))
                    .child(div().text_color(t.faint(0.6)).child(says))
                    .when(n > 0 && !deleted && matches!(state, State::Idle), |el| {
                        el.child(div().text_color(t.faint(0.6)).child(format!("Includes {n} orphaned book {} not in your library", if n == 1 { "file" } else { "files" })))
                    }),
            );
        let idle = matches!(state, State::Idle);
        let body = div()
            .px_4()
            .pb_4()
            .pt_3()
            .flex()
            .flex_col()
            .gap_6()
            .child(hero)
            .when(matches!(state, State::Idle | State::Failed(_)), |el| {
                let switch = ui::switch("Clear Deleted Books", deleted, &t).when(idle && !looks, |el| {
                    el.on_click(cx.listener(|this, _, _, cx| {
                        if let Some(Keep::Cache { deleted, .. }) = this.keep() {
                            *deleted = !*deleted;
                        }
                        this.begin_keep(cx);
                        cx.notify();
                    }))
                });
                el.child(div().child(ui::card([ui::row("Clear Deleted Books", switch)], &t)).child(div().mt_2().px_4().text_xs().text_color(t.quiet).child("Also removes the covers, progress, and notes they left behind")))
            })
            .when_some(match state { State::Working(w) => Some(w), _ => None }, |el, work| el.child(self.progress("Clearing cache...", work, "files", window)))
            .when(asks, |el| {
                let text = if deleted {
                    "This will delete all cached files and the files left behind by deleted books. This cannot be undone."
                } else {
                    "This will delete all cached files and orphaned book files not in your library. This cannot be undone."
                };
                el.child(div().flex().items_center().gap_2().text_size(px(13.)).text_color(t.faint(0.6)).child(icon("RiErrorWarningFill", 16., theme::hsla(YELLOW))).child(div().flex_1().child(text)))
            })
            .child(match state {
                State::Done(_) => ui::plate("Close", t.text, t.base100, &t).h_11().rounded(px(12.)).on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))).into_any_element(),
                _ => {
                    let can = idle && n > 0;
                    let go = ui::plate(if asks { "Confirm Clear" } else if matches!(state, State::Working(_)) { "Clearing..." } else { "Clear Cache" }, t.text, t.base100, &t).h_11().rounded(px(12.)).flex_1();
                    let go = if can {
                        go.on_click(cx.listener(move |this, _, _, cx| {
                            if asks {
                                this.clear_cache(cx);
                            }
                            if let Some(Keep::Cache { asks: now, .. }) = this.keep() {
                                *now = !asks;
                            }
                            cx.notify();
                        }))
                    } else {
                        go.opacity(0.4).cursor_default()
                    };
                    let cancel = ui::plate("Cancel", t.base100.opacity(0.), t.text, &t).h_11().rounded(px(12.)).flex_1().on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx)));
                    div().flex().gap(px(10.)).child(cancel).child(go).into_any_element()
                }
            });
        self.panel("Manage Cache", 440., body, cx)
    }

    fn render_move(&self, state: &State, size: Option<(usize, u64)>, to: Option<&PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let place = |id: &'static str, path: PathBuf, color: Hsla, back: Hsla, edge: Hsla, cx: &mut Context<Self>| {
            let text = path.to_string_lossy().into_owned();
            div().id(id).w_full().p_3().flex().items_center().gap_2().rounded_lg().border_1().border_color(edge).bg(back).cursor_pointer().tooltip(ui::tip("Show in Folder", &t))
                .child(icon("RiFolderOpenLine", 16., color))
                .child(div().flex_1().min_w_0().text_color(color).font(Font { fallbacks: None, ..gpui::font("monospace") }).child(text))
                .on_click(cx.listener(move |_, _, _, cx| cx.reveal_path(&path)))
        };
        let title = |s: &'static str| div().font_weight(FontWeight::SEMIBOLD).child(s);
        let here = lock(&self.library).dir().to_owned();
        let (working, done) = (matches!(state, State::Working(_)), matches!(state, State::Done(_)));
        let ready = to.is_some() && matches!(state, State::Idle) && size.is_some();
        let body = div()
            .px_6()
            .py_4()
            .flex()
            .flex_col()
            .gap_6()
            .child(
                div().flex().flex_col().gap_2().child(title("Current Data Location")).child(place("here", here, t.faint(0.7), t.base200, t.base300, cx)).child(
                    div().flex().gap_4().text_xs().text_color(t.faint(0.6)).map(|el| match size {
                        Some((n, all)) => el.child(format!("File count: {n}")).child(format!("Total size: {}", bytes(all))),
                        None => el.child("Loading..."),
                    }),
                ),
            )
            .when(!done, |el| {
                el.child(
                    div().flex().flex_col().gap_3().child(title("New Data Location"))
                        .children(to.map(|to| place("there", to.clone(), t.primary, t.primary.opacity(0.1), t.primary.opacity(0.2), cx)))
                        .child(self.outlined(if to.is_some() { "Choose Different Folder" } else { "Choose New Folder" }, "", !working).h_8().when(!working, |el| el.on_click(cx.listener(|this, _, _, cx| this.choose_place(cx))))),
                )
            })
            .map(|el| match state {
                State::Working(work) => el.child(self.progress("Migrating data...", work, "files", window)),
                State::Done(text) => el.child(self.outcome(true, "Migration completed successfully!", text)),
                State::Failed(e) => el.child(self.outcome(false, "Migration failed", e)),
                State::Idle => el,
            })
            .when(ready, |el| {
                let yellow = theme::hsla(YELLOW);
                el.child(
                    div().p_3().flex().gap_2().rounded_lg().border_1().border_color(yellow.opacity(0.2)).bg(yellow.opacity(0.1)).child(icon("RiErrorWarningFill", 16., yellow)).child(
                        div().flex_1().child(div().font_weight(FontWeight::MEDIUM).child("Important Notice")).child(div().text_color(t.faint(0.8)).child("This will move all your app data to the new location. Make sure the destination has enough free space.")),
                    ),
                )
            })
            .child(if done {
                div().flex().gap_3().pt_2().child(self.close_button("Close", cx)).child(ui::plate("Restart App", t.primary, t.on_primary(), &t).flex_1().on_click(cx.listener(|_, _, _, cx| cx.restart())))
            } else {
                let start = ui::plate("Start Migration", t.primary, t.on_primary(), &t).flex_1();
                let start = if ready { start.on_click(cx.listener(|this, _, _, cx| this.move_library(cx))) } else { start.opacity(0.4).cursor_default() };
                div().flex().gap_3().pt_2().child(self.close_button("Cancel", cx)).child(start)
            });
        self.panel("Change Data Location", 520., body, cx)
    }

    // The PIN.

    fn pin(&mut self) -> Option<&mut Pin> {
        if self.lock.is_some() {
            return self.lock.as_mut();
        }
        match self.keep() {
            Some(Keep::Pin(pin)) => Some(pin),
            _ => None,
        }
    }

    /// A key while a PIN is asked for. False when it is none for it.
    pub fn pin_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(pin) = self.pin() else { return false };
        let key = event.keystroke.key.as_str();
        let at = pin.at;
        match key {
            "backspace" => drop(pin.typed[at].pop()),
            "tab" => {
                let fields = pin.fields();
                let k = fields.iter().position(|f| *f == at).unwrap_or(0);
                pin.at = fields[if event.keystroke.modifiers.shift { k + fields.len() - 1 } else { k + 1 } % fields.len()];
            }
            "enter" => self.submit_pin(window, cx),
            _ if key.len() == 1 && key.as_bytes()[0].is_ascii_digit() => {
                pin.error = None;
                if pin.typed[at].len() < 4 {
                    pin.typed[at].push_str(key);
                }
                if pin.typed[at].len() == 4 {
                    match pin.what {
                        PinFor::Unlock => self.submit_pin(window, cx),
                        PinFor::Disable => {}
                        _ => pin.at = (at + 1).min(2),
                    }
                }
            }
            _ => return self.lock.is_some(),
        }
        cx.notify();
        true
    }

    /// Once for all windows.
    fn unlock(&mut self, cx: &mut Context<Self>) {
        cx.global_mut::<Common>().locked = false;
        self.lock = None;
        cx.defer(|cx| each(cx, |this, window, cx| {
            this.lock = None;
            this.focus.focus(window, cx);
            cx.notify();
        }));
    }

    /// Has the phone look for its reader's finger or face, if that will do.
    pub fn recognize(&mut self) {
        let Some(pin) = self.lock.as_mut().filter(|_| self.settings.biometric_unlock_enabled && crate::device::recognizes()) else { return };
        pin.looks = Some(true);
        crate::device::ask("biometric", &["Unlock Readest", "Cancel"].map(crate::words::label).join("\n"));
    }

    pub fn recognized(&mut self, is_reader: bool, cx: &mut Context<Self>) {
        match &mut self.lock {
            Some(_) if is_reader => self.unlock(cx),
            Some(pin) => pin.looks = Some(false),
            None => {}
        }
        cx.notify();
    }

    fn submit_pin(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let settings = lock(&self.library).settings().clone();
        let Some(pin) = self.pin() else { return };
        let (what, [now, new, again]) = (pin.what, pin.typed.clone());
        let whole = |s: &str| s.len() == 4;
        let wrong = "Incorrect PIN";
        let error = match what {
            PinFor::Set | PinFor::Change if what == PinFor::Set || whole(&now) => {
                if what == PinFor::Change && !keep::is_pin(&settings, &now) {
                    Some(wrong)
                } else if !whole(&new) {
                    Some("PIN must be 4 digits")
                } else if new != again {
                    Some("PINs do not match")
                } else {
                    None
                }
            }
            _ if !whole(&now) => Some("PIN must be 4 digits"),
            _ => (!keep::is_pin(&settings, &now)).then_some(wrong),
        };
        if let Some(error) = error {
            pin.error = Some(error);
            if error == wrong {
                (pin.typed[0], pin.at) = (String::new(), 0);
                pin.shaken = (what == PinFor::Unlock).then(Instant::now);
            }
            return;
        }
        if what == PinFor::Unlock {
            return self.unlock(cx);
        }
        let done = keep::set_pin(&mut lock(&self.library), (what != PinFor::Disable).then_some(&*new));
        self.reset();
        if what != PinFor::Change {
            self.set(|s| s.biometric_unlock_enabled = what == PinFor::Set && crate::device::recognizes());
        }
        self.close_dialog(window, cx);
        if let Err(e) = done {
            self.say(e, true, cx);
        }
    }

    fn dots(&self, pin: &Pin, field: usize, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let typed = pin.typed[field].len();
        let here = pin.at == field;
        // As `pin-shake` goes: there and back in 0.4 s.
        let x = pin.shaken.map_or(0., |since| {
            let at = since.elapsed().as_secs_f32() / 0.4;
            let stops = [0., -8., 8., -6., 6., 0.];
            let k = (at * 5.) as usize;
            if k >= 5 || t.eink { 0. } else { stops[k] + (stops[k + 1] - stops[k]) * (at * 5. - k as f32) }
        });
        let blinks = START.elapsed().as_millis() % 1000 < 500;
        if x != 0. {
            window.request_animation_frame();
        }
        div()
            .id(("pin", field))
            .role(gpui::Role::TextInput)
            .aria_label(["Current PIN", "New PIN", "Confirm new PIN"][field])
            .relative()
            .left(px(x))
            .flex()
            .gap_3()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(pin) = this.pin() {
                    pin.at = field;
                }
                cx.notify();
            }))
            .children((0..4).map(|i| {
                let next = here && i == typed;
                div()
                    .relative()
                    .h_12()
                    .w_10()
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_lg()
                    .border_1()
                    .border_color(t.faint(if i < typed || next { 0.4 } else { 0.2 }))
                    .bg(t.base200.opacity(0.6))
                    .when(i < typed, |el| el.child(div().size_3().rounded_full().bg(t.text)))
                    .when(next && (blinks || t.eink), |el| el.child(div().absolute().bottom_2().left(px(11.)).w_4().h(px(2.)).rounded_full().bg(t.text)))
            }))
    }

    /// Has the line under the next digit blink.
    pub fn blink(&self, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(500)).await;
            let Ok(true) = this.update(cx, |this, cx| {
                let there = this.pin().is_some();
                if there && !this.theme.eink {
                    cx.notify();
                }
                there
            }) else { return };
        })
        .detach();
    }

    fn pin_error(&self, pin: &Pin) -> Div {
        div().h_4().text_center().text_xs().text_color(if self.theme.eink { self.theme.text } else { theme::hsla(RED) }).children(pin.error)
    }

    fn render_pin_dialog(&self, pin: &Pin, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (title, about, go) = match pin.what {
            PinFor::Change => ("Change PIN", "Enter your current PIN, then choose a new 4-digit PIN.", "Change PIN"),
            PinFor::Disable => ("Disable PIN", "Enter your current PIN to disable the app lock.", "Disable"),
            _ => (
                "Set PIN",
                "Pick a 4-digit PIN. You will need to enter it every time you open Readest. There is no way to recover a forgotten PIN. Clearing the app data is the only way to reset it.",
                "Set PIN",
            ),
        };
        let fields: Vec<_> = pin.fields().iter().map(|&f| {
            let label = ["Current PIN", "New PIN", "Confirm new PIN"][f];
            div().flex().flex_col().items_center().gap_2().child(div().text_xs().font_weight(FontWeight::MEDIUM).text_color(t.faint(0.7)).child(label)).child(self.dots(pin, f, window, cx))
        }).collect();
        let inside = ui::dialog_box(448., &t)
            .p_6()
            .child(div().mb(px(6.)).text_size(px(18.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).child(title))
            .child(div().mb_6().text_color(t.faint(0.7)).text_size(px(14.)).line_height(px(22.75)).child(about))
            .child(
                div().flex().flex_col().gap_5().children(fields).child(self.pin_error(pin)).child(
                    div().flex().justify_end().gap_3()
                        .child(ui::plate("Cancel", t.base100, t.text, &t).font_weight(FontWeight::MEDIUM).on_click(cx.listener(|this, _, window, cx| {
                            this.close_dialog(window, cx);
                            cx.notify();
                        })))
                        .child(ui::plate(go, t.primary, t.on_primary(), &t).px_5().font_weight(FontWeight::MEDIUM).on_click(cx.listener(|this, _, window, cx| {
                            this.submit_pin(window, cx);
                            cx.notify();
                        }))),
                ),
            );
        self.shade(cx).flex().items_center().justify_center().p_4().child(ui::springs(crate::motion::DIALOG, inside)).into_any_element()
    }

    /// What there is of the app until the PIN is typed.
    pub fn render_lock(&self, pin: &Pin, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        div()
            .id("locked")
            .role(gpui::Role::Dialog)
            .aria_label("App locked")
            .size_full()
            .bg(t.base100)
            .relative()
            .child(crate::drags_window(div().id("bar").absolute().top_0().left_0().right_0().h_12().flex().items_center().justify_end().px_4()).children(self.window_buttons(window)))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px_6()
            .when(pin.looks != Some(true), |el| {
                el.child(div().mb_2().text_size(px(20.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).child("Enter your PIN"))
                    .child(div().mb_8().max_w(px(384.)).text_center().text_color(t.faint(0.6)).child("Readest is locked. Enter your 4-digit PIN to continue."))
                    .child(self.dots(pin, 0, window, cx))
                    .child(div().mt_4().child(self.pin_error(pin)))
                    .children(pin.looks.map(|_| ui::plate("Use biometrics", gpui::transparent_black(), t.text, &t).mt_2().h_10().font_weight(FontWeight::MEDIUM).on_click(cx.listener(|this, _, _, cx| {
                        this.recognize();
                        cx.notify();
                    }))))
                    .child(div().mt_10().max_w(px(384.)).text_center().text_xs().line_height(px(20.)).text_color(t.faint(0.4)).child("Forgetting your PIN locks you out of this device. You'll need to clear the app's data to reset it."))
            })
            .into_any_element()
    }
}

