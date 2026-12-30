//! Books from the web in the system's own browser (Readest's WebSourcesDialog and useWebBrowserDownloads): what is downloaded
//! there is added, and a page can be kept as a book. On a computer another program shows it (browser/), next to this one; on a
//! phone Browser.java does. Both say what happened in the same words, a line of JSON each.

use crate::{Readest, Said as Kind, dialogs::Dialog, field::{Field, Typed}, integrations::apart, theme::Theme, ui::{self, Raised, icon}, words::said};
use futures::{StreamExt, channel::mpsc::{UnboundedSender, unbounded}};
use gpui::{AnyElement, Context, Entity, Focusable, FontWeight, Role, SharedString, Window, div, prelude::*, px};
use readest_core::{browsed, library::{self, WebSource, lock}};
use serde_json::{Value, json};
use std::{collections::HashMap, path::PathBuf, sync::{Mutex, atomic::{AtomicU64, Ordering::Relaxed}, mpsc}, time::Duration};

const CHROME: &str = include_str!("../assets/browser/chrome.js");
const PICK: &str = include_str!("../assets/browser/pick.js");
const CAPTURE: &str = include_str!("../assets/browser/capture.js");

/// What the reader left the browser with.
pub enum Left {
    Closed,
    /// A page as it was shown, and its address.
    Page(String, String),
    Image(String),
    /// A book that was added there.
    Book(String),
}

/// What it is opened for.
#[derive(Clone, Copy, PartialEq)]
pub enum For {
    Books,
    /// The list of a novel's chapters.
    Chapters,
    Cover,
}

pub struct Sources {
    url: Entity<Field>,
    name: Entity<Field>,
    failed: Option<String>,
    busy: bool,
}

type Shown = Option<(String, String)>;

/// Who hears of the window; and who waits for a page that is only read.
static HEARS: Mutex<Option<UnboundedSender<Value>>> = Mutex::new(None);
static WAITS: Mutex<Option<HashMap<u64, mpsc::Sender<Shown>>>> = Mutex::new(None);

/// What the browser said.
pub fn heard(line: &str) {
    let Ok(line) = serde_json::from_str::<Value>(line) else { return };
    let Some(page) = line.get("rendered") else {
        if let Some(to) = &*lock(&HEARS) {
            let _ = to.unbounded_send(line);
        }
        return;
    };
    let waits = lock(&WAITS).as_mut().and_then(|w| w.remove(&page["id"].as_u64()?));
    if let Some(waits) = waits {
        let text = |name: &str| page[name].as_str().filter(|t| !t.is_empty()).map(str::to_owned);
        let _ = waits.send(text("html").zip(text("url")));
    }
}

#[cfg(target_os = "android")]
fn say(what: Value, _: &std::path::Path) -> Result<(), String> {
    crate::device::ask("browser", &what.to_string());
    Ok(())
}

/// Starts it if it isn't there; it ends with this process, whose words it reads.
#[cfg(target_os = "ios")]
fn say(_: Value, _: &std::path::Path) -> Result<(), String> {
    Err("Browser integration is unavailable on iOS".into())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn say(what: Value, home: &std::path::Path) -> Result<(), String> {
    use std::{io::{BufRead, BufReader, Write}, process::{Child, Command, Stdio}};
    static THERE: Mutex<Option<Child>> = Mutex::new(None);
    let mut there = lock(&THERE);
    if there.as_mut().is_none_or(|c| !matches!(c.try_wait(), Ok(None))) {
        let program = std::env::current_exe().map_err(|e| e.to_string())?.with_file_name(format!("readest-browser{}", std::env::consts::EXE_SUFFIX));
        if !program.is_file() {
            return Err("The browser is a program of its own, readest-browser, which has to be next to this one.".into());
        }
        let mut command = Command::new(program);
        command.arg(home.join("browser")).stdin(Stdio::piped()).stdout(Stdio::piped());
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        let out = child.stdout.take().expect("it is piped");
        std::thread::spawn(move || {
            BufReader::new(out).lines().map_while(Result::ok).for_each(|line| heard(&line));
            // It ended by itself: nobody is to wait for it.
            lock(&WAITS).take();
            heard(r#"{"failed":true}"#);
        });
        *there = Some(child);
    }
    let input = there.as_mut().and_then(|c| c.stdin.as_mut()).expect("it is piped");
    writeln!(input, "{what}").and_then(|()| input.flush()).map_err(|e| e.to_string())
}

/// A page as the browser has it once its scripts are done, for what runs beside the window. None once `stop` says so.
pub fn shown(url: &str, home: &std::path::Path, stop: &dyn Fn() -> bool) -> Shown {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    // It has one page for this.
    static TURN: Mutex<()> = Mutex::new(());
    let _turn = lock(&TURN);
    if stop() {
        return None;
    }
    let (id, (to, from)) = (NEXT.fetch_add(1, Relaxed), mpsc::channel());
    lock(&WAITS).get_or_insert_default().insert(id, to);
    say(json!({ "render": { "id": id, "url": url } }), home).ok()?;
    (0..200).find_map(|_| match from.recv_timeout(Duration::from_millis(200)) {
        Ok(page) => Some(page),
        Err(mpsc::RecvTimeoutError::Timeout) if !stop() => None,
        Err(_) => Some(None),
    })?
}

/// The words and colors for the browser's own buttons.
fn options(what: For, t: &Theme) -> Value {
    let hex = |c: gpui::Hsla| {
        let c = gpui::Rgba::from(c);
        let part = |v: f32| (v * 255.).round() as u8;
        format!("#{:02x}{:02x}{:02x}", part(c.r), part(c.g), part(c.b))
    };
    let labels = [
        ("close", "Close"), ("clipPage", if what == For::Chapters { "Use Chapter List" } else { "Clip Page" }), ("selectImage", "Choose cover"), ("imageSelectionHint", "Choose an image on this page."),
        ("imageSelectionUnavailable", "Open the full-size image preview, then choose the cover again."), ("useImage", "Use this cover"), ("cancel", "Cancel"), ("bookCover", "Book cover"),
        ("imageBrowseHint", "Browse for a cover, then choose it here."), ("imageSelected", "Cover selected"), ("imageConfirmHint", "Use this image as the book cover?"), ("chooseAnother", "Choose another"),
        ("back", "Back"), ("forward", "Forward"), ("reload", "Reload"), ("stop", "Stop"), ("menu", "More"), ("openInBrowser", "Open in Browser"), ("copyLink", "Copy Link"), ("signOut", "Sign out of this site"),
        ("notSecure", "Not secure"), ("downloading", "Downloading"), ("importing", "Importing"), ("added", "Added to library"), ("failed", "Import failed"), ("unsupported", "Not a supported book format"), ("open", "Open"),
    ];
    let labels: serde_json::Map<String, Value> = labels.into_iter().map(|(key, text)| (key.to_owned(), said(text).into())).collect();
    json!({ "background": hex(t.solid), "foreground": hex(t.text), "isEink": t.eink, "selectImage": what == For::Cover, "direction": if crate::words::from_right() { "rtl" } else { "ltr" }, "labels": labels })
}

impl Readest {
    fn home(&self) -> PathBuf {
        lock(&self.library).dir().to_owned()
    }

    /// Opens the browser there, and goes on once the reader has left it.
    pub fn surf(&mut self, url: &str, what: For, window: &mut Window, cx: &mut Context<Self>, done: impl FnOnce(&mut Self, Left, &mut Window, &mut Context<Self>) + 'static) -> Result<(), String> {
        let home = self.home();
        let options = options(what, &self.theme);
        let put = |script: &str| script.replace("__READEST_BROWSER_OPTIONS__", &options.to_string());
        let wish = json!({ "url": url, "dir": home.join("Cache").join("browser-downloads"), "picks": what == For::Cover, "script": format!("{}\n{}", put(CHROME), put(PICK)), "pick": put(PICK), "capture": CAPTURE, "options": options });
        let (to, mut hears) = unbounded();
        // One window: who had it before hears no more.
        *lock(&HEARS) = Some(to);
        say(json!({ "browse": wish }), &home)?;
        cx.spawn_in(window, async move |this, cx| {
            let left = loop {
                let Some(line) = hears.next().await else { break Left::Closed };
                let text = |v: &Value, name: &str| v[name].as_str().unwrap_or_default().to_owned();
                if let Some(d) = line.get("download") {
                    let (path, name, good) = (PathBuf::from(text(d, "path")), text(d, "filename"), d["success"] == true);
                    let _ = this.update_in(cx, |this, window, cx| this.downloaded(path, name, good, window, cx));
                } else if let Some(page) = line.get("page") {
                    break Left::Page(text(page, "url"), text(page, "html"));
                } else if let Some(image) = line["image"].as_str() {
                    break browsed::picked(image).map_or(Left::Closed, Left::Image);
                } else if let Some(hash) = line["open"].as_str() {
                    break Left::Book(hash.to_owned());
                } else if line.get("failed").is_some() {
                    let _ = this.update(cx, |this, cx| this.say("The browser closed by itself. On Linux it needs WebKitGTK (webkit2gtk-4.1).", true, cx));
                    break Left::Closed;
                } else if line.get("closed").is_some() {
                    break Left::Closed;
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                done(this, left, window, cx);
                cx.notify();
            });
        })
        .detach();
        Ok(())
    }

    fn tell_browser(&self, state: &str, file: &str, hash: Option<&str>) {
        let _ = say(json!({ "status": { "state": state, "filename": file, "bookHash": hash } }), &self.home());
    }

    /// A file the reader got in the browser becomes a book.
    fn downloaded(&mut self, path: PathBuf, name: String, good: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !good {
            self.tell_browser("failed", &name, None);
            return self.say("Download failed", true, cx);
        }
        if !browsed::is_book(&name) {
            let _ = std::fs::remove_file(path);
            return self.tell_browser("unsupported", &name, None);
        }
        self.tell_browser("importing", &name, None);
        let (home, group) = (self.home(), self.shelf.folder());
        let work = apart(move || {
            let files = browsed::books_in(&path)?;
            let books = files.iter().map(|file| library::take_in(&home, file, false)).collect::<Result<Vec<_>, _>>();
            for file in files {
                let _ = std::fs::remove_file(file);
            }
            let _ = std::fs::remove_dir_all(path.with_extension("books"));
            books
        });
        cx.spawn_in(window, async move |this, cx| {
            let books = work.await.unwrap_or_else(|_| Err("Import failed".into()));
            let _ = this.update(cx, |this, cx| {
                let books = match books {
                    Ok(books) => books,
                    Err(e) => {
                        this.tell_browser("failed", &name, None);
                        return this.say(e, true, cx);
                    }
                };
                for book in books {
                    let (hash, title) = (book.hash.clone(), book.title.clone());
                    let left = {
                        let mut library = lock(&this.library);
                        let left = library.add(book);
                        if let Some(group) = &group {
                            library.set_group(std::slice::from_ref(&hash), Some(group));
                        }
                        left
                    };
                    this.shelf.changed(&this.library);
                    this.send_new(hash.clone(), left);
                    this.tell_browser("added", &name, Some(&hash));
                    this.say(format!("Saved “{title}” to your library."), Kind::Done, cx);
                }
            });
        })
        .detach();
    }

    pub fn show_web_sources(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = cx.new(|cx| Field::new("https://example.com", cx));
        let name = cx.new(|cx| Field::new("Name (optional)", cx));
        cx.subscribe_in(&url, window, |this, _, typed: &Typed, window, cx| match typed {
            Typed::Enter => this.open_source(None, window, cx),
            _ => cx.notify(),
        }).detach();
        url.focus_handle(cx).focus(window, cx);
        self.dialog = Some(Dialog::Browse(Sources { url, name, failed: None, busy: false }));
        cx.notify();
    }

    fn sources(&mut self) -> Option<&mut Sources> {
        match &mut self.dialog {
            Some(Dialog::Browse(s)) => Some(s),
            _ => None,
        }
    }

    /// What is typed as an address, or that it is none.
    fn typed_source(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let s = self.sources()?;
        let url = browsed::address(s.url.read(cx).text());
        s.failed = url.is_none().then(|| "Please enter a valid http(s) URL".into());
        cx.notify();
        url
    }

    fn add_source(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.typed_source(cx) else { return };
        let Some(s) = self.sources() else { return };
        let (from, name) = (s.url.clone(), s.name.clone());
        let title = Some(name.read(cx).text().trim().to_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| browsed::host(&url));
        [from, name].into_iter().for_each(|f| f.update(cx, |f, cx| f.set("", cx)));
        self.set(|s| match s.web_sources.iter_mut().find(|w| w.url == url) {
            Some(known) => known.name = title,
            None => s.web_sources.push(WebSource { id: library::id(), name: title, url }),
        });
    }

    pub(crate) fn open_source(&mut self, url: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = url.or_else(|| self.typed_source(cx)) else { return };
        if self.sources().is_none_or(|s| s.busy) {
            return;
        }
        let opened = self.surf(&url, For::Books, window, cx, |this, left, window, cx| {
            if let Some(s) = this.sources() {
                s.busy = false;
            }
            match left {
                Left::Page(url, html) => {
                    if this.sources().is_some() {
                        this.close_dialog(window, cx);
                    }
                    this.clip_shown(url, html, window, cx);
                }
                Left::Book(hash) => {
                    if this.sources().is_some() {
                        this.close_dialog(window, cx);
                    }
                    this.open_at(hash, None, window, cx);
                }
                Left::Image(_) | Left::Closed => {}
            }
        });
        if let Some(s) = self.sources() {
            (s.busy, s.failed) = (opened.is_ok(), opened.err());
        }
        cx.notify();
    }

    fn clip_shown(&mut self, url: String, html: String, window: &mut Window, cx: &mut Context<Self>) {
        self.say("Saving article from share…", false, cx);
        let work = apart(move || readest_core::feeds::clip_page(&html, &url));
        cx.spawn_in(window, async move |this, cx| {
            let made = work.await.unwrap_or_else(|_| Err("Could not fetch this page".into()));
            let _ = this.update_in(cx, |this, window, cx| match made {
                Ok(file) => this.add(vec![file], false, window, cx),
                Err(e) => this.say(e, true, cx),
            });
        })
        .detach();
    }

    pub fn render_web_sources(&self, s: &Sources, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let can = !s.busy && !s.url.read(cx).text().trim().is_empty();
        let bare = |label: &'static str| ui::plate(label, gpui::transparent_black(), t.text, &t);
        let all = &self.settings.web_sources;
        let rows = all.iter().enumerate().map(|(i, source)| {
            let (url, gone) = (source.url.clone(), source.id.clone());
            div().flex().items_center().gap_2().pl_3().pr_1().when(i > 0, |el| el.border_t_1().border_color(t.base200))
                .child(div().id(SharedString::from(source.id.clone())).role(Role::Button).aria_label(source.name.clone()).flex_1().min_w_0().py_3().flex().items_center().gap_3().cursor_pointer().child(icon("MdLanguage", 20., t.quiet))
                    .child(div().min_w_0().flex().flex_col().child(div().truncate().text_sm().font_weight(FontWeight::MEDIUM).child(ui::said(source.name.clone()))).child(div().truncate().text_xs().text_color(t.quiet).child(ui::said(source.url.clone()))))
                    .on_click(cx.listener(move |this, _, window, cx| this.open_source(Some(url.clone()), window, cx))))
                .child(ui::button("MdClose", 16., "Remove", &t).on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| s.web_sources.retain(|w| w.id != gone));
                    cx.notify();
                })))
        });
        let body = div().px_6().pt_2().pb_6().flex().flex_col().gap_4().text_sm()
            .child(div().text_color(t.quiet).child("Open a website, sign in if needed, then choose Clip Page to save it to your library. Books you download are also imported."))
            .when(!all.is_empty(), |el| el.child(ui::scrolls(div().max_h(px(280.)), div().id("web-sources").rounded_lg().border_1().border_color(t.base200).lined(&t).children(rows))))
            .child(div().flex().flex_col().gap_2().child(ui::input(&s.url, &t)).child(ui::input(&s.name, &t)).children(s.failed.clone().map(|e| div().text_color(t.error()).child(e))))
            .child(div().pt_1().flex().flex_wrap().justify_end().gap_2()
                .child(bare("Close").on_click(cx.listener(|this, _, window, cx| {
                    this.close_dialog(window, cx);
                    cx.notify();
                })))
                .child(bare("Add Source").when(!can, |el| el.opacity(0.4)).when(can, |el| el.on_click(cx.listener(|this, _, _, cx| this.add_source(cx)))))
                .child(ui::plate("Browse", t.text, t.base100, &t).when(!can, |el| el.opacity(0.4)).when(can, |el| el.on_click(cx.listener(|this, _, window, cx| this.open_source(None, window, cx))))));
        self.panel("From Web Browser", 480., body, cx)
    }
}
