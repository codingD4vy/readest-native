#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! Readest, native: a shelf and a reader in one window. The books live in readest-core; this draws
//! them and passes on clicks and keys.
//!
//!   readest-native [BOOK.epub...]     adds the books, and opens the last
//!   READEST_NATIVE_HOME=DIR           keeps the library there

mod reader;
mod shelf;
mod theme;
mod times;

use futures::{StreamExt, channel::mpsc};
use gpui::{
    App, Bounds, Context, ExternalPaths, FocusHandle, KeyDownEvent, PathPromptOptions, SharedString, TitlebarOptions,
    Window, WindowBounds, WindowOptions, div, prelude::*, px, size,
};
use readest_core::library::{self, Entry, Library};
use std::path::PathBuf;

pub struct Readest {
    pub library: Library,
    pub books: Vec<Entry>,
    /// Typed on the shelf: narrows it.
    pub filter: String,
    /// Asked about before it is deleted.
    pub deleting: Option<String>,
    pub reader: Option<reader::Reader>,
    pub message: Option<SharedString>,
    adding: usize,
    focus: FocusHandle,
}

impl Readest {
    fn new(library: Library, files: Vec<PathBuf>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.on_app_quit(|this, _| {
            this.close_book();
            this.library.flush();
            async {}
        })
        .detach();
        let books = library.books();
        let mut this = Self {
            library, books, filter: String::new(), deleting: None, reader: None, message: None, adding: 0, focus,
        };
        this.add(files, true, window, cx);
        this
    }

    /// Copies books in, off this thread; then opens the last of them, if asked.
    fn add(&mut self, files: Vec<PathBuf>, open: bool, window: &mut Window, cx: &mut Context<Self>) {
        if files.is_empty() {
            return;
        }
        self.adding += files.len();
        self.message = None;
        let dir = self.library.dir().to_owned();
        let (sender, mut added) = mpsc::unbounded();
        cx.background_spawn(async move {
            for file in files {
                let _ = sender.unbounded_send(library::copy_in(&dir, &file));
            }
        })
        .detach();
        cx.spawn_in(window, async move |this, cx| {
            let mut last = None;
            while let Some(book) = added.next().await {
                let _ = this.update(cx, |this, cx| {
                    this.adding -= 1;
                    match book {
                        Ok(book) => {
                            last = Some(book.hash.clone());
                            this.library.add(book);
                            this.books = this.library.books();
                        }
                        Err(e) => this.message = Some(e.into()),
                    }
                    cx.notify();
                });
            }
            if let (true, Some(hash)) = (open, last) {
                let _ = this.update_in(cx, |this, window, cx| this.open_book(&hash, window, cx));
            }
        })
        .detach();
        cx.notify();
    }

    pub fn choose_files(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let options = PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Add books".into()) };
        let chosen = cx.prompt_for_paths(options);
        cx.spawn_in(window, async move |this, cx| {
            let result = chosen.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(Ok(Some(files))) => this.add(files, false, window, cx),
                Ok(Err(e)) => {
                    this.message = Some(format!("Can't show the file picker: {e}. You can drop books on this window.").into());
                    cx.notify();
                }
                _ => {}
            });
        })
        .detach();
    }

    pub fn open_book(&mut self, hash: &str, window: &mut Window, cx: &mut Context<Self>) {
        times::asked();
        let Some(book) = self.books.iter().find(|b| b.hash == hash).cloned() else { return };
        self.message = None;
        self.reader = Some(reader::Reader::open(book, self.library.book_dir(hash), self.library.settings(), window, cx));
        cx.notify();
    }

    /// Back to the shelf. The book's thread saves its notes and ends.
    pub fn close_book(&mut self) {
        if let Some(reader) = self.reader.take() {
            if let Some(page) = &reader.page {
                self.library.set_progress(&reader.book.hash, page.progress);
            }
            self.books = self.library.books();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if key == "f11" {
            return window.toggle_fullscreen();
        }
        if self.reader.is_some() {
            self.reader_key(event, window, cx);
        } else {
            match key {
                "escape" if self.deleting.is_some() => self.deleting = None,
                "escape" => self.filter.clear(),
                "backspace" => drop(self.filter.pop()),
                "enter" => {
                    if let Some(hash) = self.shown().first().map(|b| b.hash.clone()) {
                        self.open_book(&hash, window, cx);
                    }
                }
                "o" if event.keystroke.modifiers.secondary(cx) => self.choose_files(window, cx),
                // ponytail: plain keys only; typing Chinese or Japanese here needs an input method, so a text field.
                _ => {
                    let m = event.keystroke.modifiers;
                    if let Some(text) = event.keystroke.key_char.as_ref().filter(|_| !m.control && !m.platform) {
                        self.filter += text;
                    }
                }
            }
        }
        cx.notify();
    }
}

impl Render for Readest {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = theme::of(self.library.settings().dark);
        if let Some(e) = self.library.failure() {
            self.message = Some(e.into());
        }
        let adding = (self.adding > 0).then(|| format!("Adding {} books…", self.adding).into());
        let message = self.message.clone().or(adding);
        div()
            .id("app")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .on_drop(cx.listener(|this, files: &ExternalPaths, window, cx| this.add(files.paths().to_vec(), false, window, cx)))
            .size_full()
            .flex()
            .flex_col()
            .bg(t.page)
            .text_color(t.text)
            .text_sm()
            .child(if self.reader.is_some() {
                self.render_reader(window, cx).into_any_element()
            } else {
                self.render_shelf(window, cx).into_any_element()
            })
            .when_some(message, |el, message: SharedString| {
                el.child(
                    div()
                        .id("message")
                        .absolute()
                        .bottom_8()
                        .left_8()
                        .max_w(px(520.))
                        .px_4()
                        .py_2()
                        .rounded_md()
                        .bg(t.text)
                        .text_color(t.page)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.message = None;
                            cx.notify();
                        }))
                        .child(message),
                )
            })
    }
}

fn main() {
    times::asked();
    std::thread::spawn(readest_core::reader::fonts);
    let files: Vec<PathBuf> = std::env::args_os().skip(1).map(PathBuf::from).collect();
    let dir = std::env::var_os("READEST_NATIVE_HOME")
        .map(PathBuf::from)
        .or_else(|| Some(dirs::data_dir()?.join("readest-native")));
    let library = dir.ok_or_else(|| "This system names no folder for app data".to_owned()).and_then(Library::open);
    gpui_platform::application().run(move |cx: &mut App| {
        // A library that can't be read is left as it is, and this says why.
        let library = library.unwrap_or_else(|e| {
            eprintln!("{e}");
            std::process::exit(1)
        });
        let bounds = Bounds::centered(None, size(px(1180.), px(820.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions { title: Some("Readest".into()), ..Default::default() }),
            window_min_size: Some(size(px(360.), px(360.))),
            app_id: Some("readest-native".into()),
            ..Default::default()
        };
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        let window = cx.open_window(options, |window, cx| cx.new(|cx| Readest::new(library, files, window, cx)));
        cx.spawn(async move |_| {
            if let Err(e) = window.await {
                eprintln!("Can't open a window: {e}");
                std::process::exit(1);
            }
        })
        .detach();
        cx.activate(true);
    });
}
