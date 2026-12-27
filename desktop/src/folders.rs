//! Importing a folder: which of its books, whether they are read where they are, and the folders that are looked through for new
//! ones (Readest's ImportFromFolderDialog, WatchedFoldersPane and useAutoImportFolders).

use crate::{glass::Glassy, Readest, dialogs::Dialog, field::{Field, Typed}, settings::options, ui::{self, Fades, Raised, icon}};
use gpui::{AnyElement, Context, Div, Entity, Focusable, FontWeight, PathPromptOptions, Role, SharedString, Window, div, prelude::*, px};
use readest_core::{folders::{self, Choice, FORMATS, Found}, formats::comic, library::lock, sync::Do};
use std::{collections::HashSet, path::{Path, PathBuf}, time::Duration};

/// The dialog as it is filled in.
pub struct Importing {
    choice: Choice,
    watch: bool,
    size: Entity<Field>,
    /// The folders that are watched are shown.
    watched: bool,
}

/// A text that is to be a book, and what it is to be called.
pub struct Pasting {
    title: Entity<Field>,
    text: Entity<Field>,
}

/// A folder whose pictures are to be a comic, and what is a page of it.
pub struct Pictures {
    folder: PathBuf,
    pages: Vec<String>,
    list: gpui::UniformListScrollHandle,
    /// The comic that is to have these pages, by its hash.
    again: String,
    busy: bool,
    error: Option<&'static str>,
}

/// The feed that is asked for.
pub struct Feeding {
    url: Entity<Field>,
    failed: Option<String>,
    busy: bool,
}

/// How the watched folders are looked through.
#[derive(Default)]
pub struct Watch {
    /// Files that couldn't be added: they aren't tried again until the app starts anew.
    pub failed: HashSet<PathBuf>,
    busy: bool,
}

impl Readest {
    pub fn choose_folder(&mut self, cx: &mut Context<Self>) {
        let mut choice = self.settings.folder_choice.clone();
        if !Path::new(&choice.folder).is_dir() {
            choice.folder.clear();
        }
        let size = cx.new(|cx| Field::new("0", cx));
        size.update(cx, |f, cx| f.set(choice.min_kb.to_string(), cx));
        choice.in_place |= self.settings.reads_in_place(&choice.folder);
        let watch = self.settings.watches(&choice.folder);
        self.dialog = Some(Dialog::Folder(Box::new(Importing { choice, watch, size, watched: false })));
        cx.notify();
    }

    fn importing(&mut self) -> Option<&mut Importing> {
        match &mut self.dialog {
            Some(Dialog::Folder(i)) => Some(i),
            _ => None,
        }
    }

    fn pick_folder(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose a folder".into()) });
        cx.spawn(async move |this, cx| {
            let chosen = chosen.await;
            let _ = this.update(cx, |this, cx| match chosen {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    let folder = paths[0].to_string_lossy().into_owned();
                    let (in_place, watch) = (this.settings.reads_in_place(&folder), this.settings.watches(&folder));
                    if let Some(i) = this.importing() {
                        i.choice.in_place |= in_place;
                        (i.choice.folder, i.watch) = (folder, watch);
                    }
                    cx.notify();
                }
                Ok(Err(e)) => this.say(format!("Can't show the file picker: {e}. You can drop books on this window."), true, cx),
                _ => {}
            });
        })
        .detach();
    }

    pub fn render_folder(&self, i: &Importing, cx: &mut Context<Self>) -> AnyElement {
        if i.watched {
            return self.render_watched(cx);
        }
        let (t, c) = (self.theme, &i.choice);
        let small = |text: &'static str| div().text_xs().line_height(px(16.)).text_color(t.faint(0.7)).child(text);
        let chosen = !c.folder.is_empty();
        let folder = div().id("folder").role(Role::Button).aria_label("Choose a folder").w_full().px_3().py(px(10.)).flex().items_center().gap_2().rounded_lg().bg(t.base200.opacity(0.4)).lined(&t).cursor_pointer()
            .hover(move |s| s.bg(t.base200.opacity(0.7))).fades(t)
            .child(icon("MdFolderOpen", 20., t.faint(0.7)))
            .child(div().flex_1().min_w_0().truncate().when(!chosen, |el| el.text_color(t.faint(0.5))).child(if chosen { c.folder.clone() } else { "Choose a folder".into() }))
            .on_click(cx.listener(|this, _, _, cx| this.pick_folder(cx)));
        let formats = FORMATS.map(|(id, label, _)| {
            let on = c.formats.iter().any(|f| f == id);
            div().w(gpui::relative(0.5)).pr_3().child(ui::checkbox(label, on, &t).px_1().py_1().rounded_md().hover(move |s| s.bg(t.base200.opacity(0.5))).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(i) = this.importing() {
                    if on { i.choice.formats.retain(|f| f != id) } else { i.choice.formats.push(id.into()) }
                }
                cx.notify();
            })))
        });
        let size = div().flex().items_center().justify_between().gap_3().child("File size larger than")
            .child(div().w(px(96.)).relative().child(ui::input(&i.size, &t).h_9().pr_8()).child(div().absolute().right_2().top_0().h_9().flex().items_center().text_xs().text_color(t.faint(0.7)).child("KB")));
        let ticked = |label: &'static str, says: &'static str, on: bool, set: fn(&mut Importing, bool), cx: &mut Context<Self>| {
            let id = SharedString::from(label);
            div().id(id.clone()).role(Role::CheckBox).aria_label(id).flex().items_start().gap_2().px_1().py_1().rounded_md().cursor_pointer().hover(move |s| s.bg(t.base200.opacity(0.5))).fades(t)
                .child(div().mt(px(2.)).child(ui::tick(on, &t)))
                .child(div().flex_1().min_w_0().child(label).child(small(says).text_color(t.faint(0.6))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(i) = this.importing() {
                        set(i, !on);
                    }
                    cx.notify();
                }))
        };
        let registered = self.settings.reads_in_place(&c.folder);
        let place = if registered {
            "This folder is an external library. Uncheck to stop reading its books in place; future imports will copy books into the library."
        } else {
            "Read books from their original folders instead of copying them into the library. Saves disk space; cloud auto-upload still works if enabled."
        };
        let watch = c.in_place.then(|| {
            div().ml_6().child(ticked(
                "Auto-import new books from this folder", "When new books are added to this folder, import them automatically the next time Readest opens or returns to the foreground.",
                i.watch, |i, on| i.watch = on, cx,
            ))
        });
        let radio = |label: &'static str, says: &'static str, flat: bool, cx: &mut Context<Self>| {
            let on = c.flat == flat;
            div().id(label).role(Role::RadioButton).aria_label(label).flex().items_start().gap_2().px_1().py_1().rounded_md().capsule().cursor_pointer().hover(move |s| s.bg(t.base200.opacity(0.5))).fades(t)
                .child(div().mt(px(2.)).size(px(20.)).flex_none().rounded_full().border_1().border_color(if on { t.text } else { t.faint(0.2) }).flex().items_center().justify_center()
                    .when(on, |el| el.child(div().size(px(12.)).rounded_full().bg(t.text))))
                .child(div().flex_1().min_w_0().child(label).child(small(says).text_color(t.faint(0.6))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(i) = this.importing() {
                        i.choice.flat = flat;
                    }
                    cx.notify();
                }))
        };
        let names: Vec<String> = self.settings.auto_import_folders.iter().map(|f| name(f)).collect();
        let watched = (!names.is_empty()).then(|| {
            ui::card([div().id("watched").role(Role::Button).aria_label("Watched Folders").w_full().py_3().flex().items_center().gap_3().cursor_pointer()
                .child(div().flex_1().min_w_0().child("Watched Folders").child(div().truncate().text_size(px(ui::em(11.9))).text_color(t.faint(0.65)).child(names.join(", "))))
                .child(icon("MdChevronRight", 20., t.faint(0.5)))
                .on_click(cx.listener(|this, _, _, cx| {
                    if let Some(i) = this.importing() {
                        i.watched = true;
                    }
                    cx.notify();
                })).into_any_element()], &t)
        });
        let ready = chosen && !c.formats.is_empty();
        let part = |title: &'static str, inside: Div| div().flex().flex_col().gap(px(6.)).child(small(title)).child(inside);
        let body = div().px_6().pt_2().pb_4().flex().flex_col().gap_4().text_sm()
            .child(part("Folder", div().child(folder)))
            .child(part("File Formats", div().flex().flex_wrap().gap_y_1().children(formats)))
            .child(size)
            .child(div().flex().flex_col().gap(px(6.)).child(ticked("Read books in place", place, c.in_place, |i, on| i.choice.in_place = on, cx)).children(watch))
            .child(part("Folder Structure", div().flex().flex_col().gap(px(6.))
                .child(radio("Create groups from subfolders", "Each first-level subfolder becomes a library group.", false, cx))
                .child(radio("Import all into library", "Recursively add every matching file directly to the library.", true, cx))))
            .children(watched)
            .child(div().flex().justify_end().gap_2()
                .child(ui::plate("Cancel", gpui::transparent_black(), t.text, &t).on_click(cx.listener(|this, _, window, cx| {
                    this.close_dialog(window, cx);
                    cx.notify();
                })))
                .child(ui::plate("OK", t.text, t.base100, &t).when(!ready, |el| el.opacity(0.4)).when(ready, |el| el.on_click(cx.listener(|this, _, window, cx| this.import_folder(window, cx))))));
        self.panel("Import Books", 480., body, cx)
    }

    fn render_watched(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let rows: Vec<AnyElement> = self.settings.auto_import_folders.iter().enumerate().map(|(k, folder)| {
            let (a, b, flat) = (folder.clone(), folder.clone(), self.settings.is_flat(folder));
            div().w_full().py_2().flex().items_center().gap_2()
                .child(div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::MEDIUM).child(name(folder))).child(div().truncate().text_size(px(ui::em(11.9))).text_color(t.faint(0.65)).child(folder.clone())))
                .child(self.value(true, format!("Folder Structure {k}"), if flat { "flatten" } else { "keep" }, options([("keep", "Groups"), ("flatten", "Flat")]), cx, move |this, v, _| {
                    let flat = v == "flatten";
                    this.set(|s| s.watch(&a, true, flat, None));
                    if let Some(i) = this.importing().filter(|i| folders::same(&i.choice.folder, &a)) {
                        i.choice.flat = flat;
                    }
                }))
                .child(ui::button("IoMdCloseCircleOutline", 20., "Stop watching", &t).id(("stop watching", k)).on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| s.watch(&b, false, false, None));
                    if let Some(i) = this.importing().filter(|i| folders::same(&i.choice.folder, &b)) {
                        i.watch = false;
                    }
                    cx.notify();
                })))
                .into_any_element()
        }).collect();
        let none = rows.is_empty().then(|| div().py_4().flex().justify_center().text_size(px(ui::em(11.9))).text_color(t.faint(0.65)).child("No folders are watched."));
        let body = div().px_6().pt_2().pb_4().flex().flex_col().gap_3().text_sm()
            .child(div().flex().flex_col().gap_1()
                .child(div().flex().items_center().gap_1().child(ui::button("MdArrowBackIosNew", 16., "Back", &t).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(i) = this.importing() {
                        i.watched = false;
                    }
                    cx.notify();
                }))).child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child("Watched Folders")))
                .child(div().text_size(px(ui::em(11.9))).line_height(px(ui::em(19.))).text_color(t.faint(0.65)).child("Readest re-scans these folders when it opens or returns to the foreground and imports any new books. Each folder keeps the structure it was imported with.")))
            .children(none)
            .when(!self.settings.auto_import_folders.is_empty(), |el| el.child(ui::card(rows, &t)));
        self.panel("Import Books", 480., body, cx)
    }

    /// Adds the books of the folder, as the dialog has it.
    fn import_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(i) = self.importing() else { return };
        let (mut choice, watch, size) = (i.choice.clone(), i.watch, i.size.clone());
        choice.min_kb = size.read(cx).text().trim().parse().unwrap_or(0);
        self.close_dialog(window, cx);
        let kept = choice.clone();
        self.set(|s| {
            s.read_in_place(&kept.folder, kept.in_place);
            s.watch(&kept.folder, kept.in_place && watch, kept.flat, Some(&kept));
            s.folder_choice = kept;
        });
        // Some hundred folders deep on a slow disk this takes a while.
        let scan = cx.background_spawn(async move {
            let folder = PathBuf::from(&choice.folder);
            folders::scan(&folder, &choice.endings(), choice.min_kb * 1024).map(|files| folders::found(&folder, files, choice.flat, choice.in_place))
        });
        cx.spawn_in(window, async move |this, cx| {
            let found = scan.await;
            let _ = this.update_in(cx, |this, window, cx| match found {
                Err(_) => this.say("Couldn't read this folder. Please pick the folder again, or choose a different location.", true, cx),
                Ok(found) if found.is_empty() => this.say("No matching books found in the selected folder.", false, cx),
                Ok(found) => this.add_found(found, false, false, window, cx),
            });
        })
        .detach();
        cx.notify();
    }

    /// Readest's ComicFolder.
    pub fn choose_pictures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose a folder".into()) });
        cx.spawn_in(window, async move |this, cx| {
            let folder = match chosen.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => paths[0].clone(),
                Ok(Err(e)) => return drop(this.update(cx, |this, cx| this.say(format!("Can't show the file picker: {e}. You can drop books on this window."), true, cx))),
                _ => return,
            };
            let (from, folder) = (folder.clone(), folder);
            let pages = cx.background_spawn(async move { comic::pages_in(&from) }).await.unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                this.dialog = Some(Dialog::Comic(Pictures { folder, pages, list: Default::default(), again: String::new(), busy: false, error: None }));
                cx.notify();
            });
        })
        .detach();
    }

    pub fn render_comic(&self, p: &Pictures, cx: &mut Context<Self>) -> AnyElement {
        let (t, pages) = (self.theme, p.pages.clone());
        let ready = !p.busy && !pages.is_empty();
        let list = gpui::uniform_list("pages", pages.len(), move |shown, _, _| shown.map(|i| div().h(px(28.)).w_full().flex().items_center().gap_1().text_sm()
            .child(div().flex_none().child(ui::said(format!("{}.", i + 1)))).child(div().min_w_0().truncate().child(ui::said(pages[i].clone())))).collect::<Vec<_>>()).track_scroll(&p.list);
        let high = (p.pages.len() as f32 * 28.).min(0.45 * ui::high());
        let comics: Vec<_> = lock(&self.library).books().filter(|b| b.deleted_at.is_none() && b.format == "CBZ" && b.meta("identifier").and_then(|i| i.as_str()).is_some_and(|i| i.starts_with(comic::FOLDER))).cloned().collect();
        let again = (!comics.is_empty() && !p.pages.is_empty()).then(|| {
            let all = [("".into(), "New Comic".into())].into_iter().chain(comics.iter().map(|b| (b.hash.clone().into(), b.title.clone().into()))).collect();
            let to = self.value(!p.busy, "Reconnect Folder", &p.again, all, cx, |this, to, _| if let Some(Dialog::Comic(p)) = &mut this.dialog { (p.again, p.error) = (to, None) });
            ui::card([ui::row("Reconnect Folder", div().max_w(gpui::relative(0.6)).child(to))], &t)
        });
        let body = div().px_6().pt_2().pb_6().flex().flex_col().gap_4().text_sm()
            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(ui::said(p.folder.file_name().unwrap_or_default().to_string_lossy().into_owned())))
            .children(again)
            .map(|el| if p.pages.is_empty() { el.child(div().text_color(t.error()).child("No supported images found.")) } else { el.child(list.h(px(high))) })
            .children(p.error.map(|e| div().text_color(t.error()).child(e)))
            .child(div().flex().justify_end().gap_2()
                .child(ui::plate("Cancel", gpui::transparent_black(), t.text, &t).on_click(cx.listener(|this, _, window, cx| {
                    this.close_dialog(window, cx);
                    cx.notify();
                })))
                .child(ui::plate("Import", t.text, t.base100, &t).when(!ready, |el| el.opacity(0.4)).when(ready, |el| el.on_click(cx.listener(|this, _, window, cx| this.import_pictures(window, cx))))));
        self.panel("From Image Folder", 520., body, cx)
    }

    fn import_pictures(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Comic(p)) = &mut self.dialog else { return };
        (p.busy, p.error) = (true, None);
        let (folder, pages, count) = (p.folder.clone(), p.pages.clone(), p.pages.len());
        // The comic it was before: the name it was first packed under, what it goes by, and its file.
        let old = lock(&self.library).book(&p.again).map(|b| {
            let name = b.original_filename.as_deref().map_or(b.title.as_str(), |n| n.strip_suffix(".cbz").unwrap_or(n)).to_owned();
            (b.hash.clone(), (name, b.meta("identifier").and_then(|i| i.as_str()).unwrap_or_default().to_owned()))
        });
        let library = self.library.clone();
        let packed = cx.background_spawn(async move {
            let Some((hash, was)) = old else { return comic::pack(&folder, &pages, None).map_err(|e| e.to_string()) };
            let path = { let l = lock(&library); l.book(&hash).map(|b| l.book_path(b)) }.filter(|p| p.exists()).ok_or("Download this comic before changing its pages.")?;
            let moved = comic::moved(&path, &pages)?.ok_or("Some original pages are missing. Choose the complete folder.")?;
            let file = comic::pack(&folder, &pages, Some(was)).map_err(|e| e.to_string())?;
            if readest_core::library::hash(&file).map_err(|e| e.to_string())? != hash {
                lock(&library).move_pages(&hash, &moved, count)?;
            }
            Ok(file)
        });
        cx.spawn_in(window, async move |this, cx| {
            let packed = packed.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match packed {
                    Ok(file) => {
                        if matches!(this.dialog, Some(Dialog::Comic(_))) {
                            this.close_dialog(window, cx);
                        }
                        this.add(vec![file], false, window, cx);
                    }
                    Err(e) => if let Some(Dialog::Comic(p)) = &mut this.dialog {
                        let known = ["Download this comic before changing its pages.", "Some original pages are missing. Choose the complete folder."];
                        (p.busy, p.error) = (false, Some(known.into_iter().find(|k| *k == e).unwrap_or("Failed to import book.")));
                    },
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn paste_book(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let title = cx.new(|cx| Field::new("Pasted Text", cx));
        let text = cx.new(|cx| Field::new("", cx).lines());
        // What it is called without a title is seen as it is written.
        cx.subscribe(&text, |this, text, _: &Typed, cx| {
            let named = folders::title_of(text.read(cx).text());
            if let Some(Dialog::Paste(p)) = &this.dialog {
                p.title.update(cx, |f, cx| {
                    f.set_hint(if named.is_empty() { "Pasted Text".into() } else { named });
                    cx.notify();
                });
            }
            cx.notify();
        }).detach();
        text.focus_handle(cx).focus(window, cx);
        self.dialog = Some(Dialog::Paste(Pasting { title, text }));
        cx.notify();
    }

    pub fn render_paste(&self, p: &Pasting, cx: &mut Context<Self>) -> AnyElement {
        let (t, field) = (self.theme, p.text.clone());
        let small = |text: &'static str| div().text_xs().line_height(px(16.)).text_color(t.faint(0.7)).child(text);
        let ready = !p.text.read(cx).text().trim().is_empty();
        let paste = div().id("paste").role(Role::Button).aria_label("Paste").h_6().px_2().flex().items_center().gap(px(6.)).rounded_md().capsule().text_xs().font_weight(FontWeight::SEMIBOLD).cursor_pointer().hover(move |s| s.bg(t.base200)).fades(t)
            .child(icon("MdContentPaste", 14., t.text)).child("Paste")
            .on_click(cx.listener(move |this, _, _, cx| match cx.read_from_clipboard().and_then(|c| c.text()) {
                Some(text) => field.update(cx, |f, cx| {
                    f.set(text, cx);
                    cx.emit(Typed::Changed);
                }),
                None => this.say("Could not read the clipboard. Paste into the text box instead.", true, cx),
            }));
        let body = div().px_6().pt_2().pb_6().flex().flex_col().gap_4().text_sm()
            .child(div().text_color(t.faint(0.7)).child("Paste an article or notes to read or listen to them like a book"))
            .child(div().flex().flex_col().gap(px(6.)).child(small("Book title")).child(ui::input(&p.title, &t)))
            .child(div().flex().flex_col().gap(px(6.)).child(div().flex().items_center().justify_between().child(small("Text")).child(paste))
                .child(div().h(px(192.)).p_3().rounded_lg().border_1().border_color(if t.eink { t.text } else { t.base300 }).child(p.text.clone())))
            .child(div().flex().justify_end().gap_2()
                .child(ui::plate("Cancel", gpui::transparent_black(), t.text, &t).on_click(cx.listener(|this, _, window, cx| {
                    this.close_dialog(window, cx);
                    cx.notify();
                })))
                .child(ui::plate("Import", t.text, t.base100, &t).when(!ready, |el| el.opacity(0.4)).when(ready, |el| el.on_click(cx.listener(|this, _, window, cx| this.import_paste(window, cx))))));
        self.panel("Import Pasted Text", 520., body, cx)
    }

    fn import_paste(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Paste(p)) = &self.dialog else { return };
        let (title, text) = (p.title.read(cx).text().trim().to_owned(), p.text.read(cx).text().to_owned());
        match folders::pasted(&text, &title) {
            Ok(file) => {
                self.close_dialog(window, cx);
                self.add(vec![file], false, window, cx);
            }
            Err(e) => self.say(format!("Failed to import book. {e}"), true, cx),
        }
    }

    /// Readest's AddFeedModal.
    pub fn ask_for_feed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = cx.new(|cx| Field::new("https://example.com/feed.xml", cx));
        cx.subscribe_in(&url, window, |this, _, typed: &Typed, _, cx| match typed {
            Typed::Enter => this.subscribe_to(None, cx),
            _ => cx.notify(),
        }).detach();
        url.focus_handle(cx).focus(window, cx);
        self.dialog = Some(Dialog::Feed(Feeding { url, failed: None, busy: false }));
        cx.notify();
    }

    pub fn render_add_feed(&self, f: &Feeding, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let ready = !f.busy && !f.url.read(cx).text().trim().is_empty();
        let body = div().px_6().pt_2().pb_6().flex().flex_col().gap_4().text_sm()
            .child(div().text_color(t.faint(0.6)).child("Paste an RSS, Atom, or JSON Feed URL to subscribe."))
            .child(ui::input(&f.url, &t))
            .children(f.failed.clone().map(|e| div().text_color(t.error()).child(e)))
            .child(div().flex().justify_end().gap_2()
                .child(ui::plate("Cancel", gpui::transparent_black(), t.text, &t).on_click(cx.listener(|this, _, window, cx| {
                    this.close_dialog(window, cx);
                    cx.notify();
                })))
                .child(ui::plate("Subscribe", t.text, t.base100, &t).when(!ready, |el| el.opacity(0.4)).when(ready, |el| el.on_click(cx.listener(|this, _, _, cx| this.subscribe_to(None, cx))))));
        self.panel("Add Feed", 480., body, cx)
    }

    pub fn subscribe_to(&mut self, url: Option<&str>, cx: &mut Context<Self>) {
        let Some(Dialog::Feed(f)) = &mut self.dialog else { return };
        let url = url.unwrap_or(f.url.read(cx).text()).trim().to_owned();
        if f.busy || url.is_empty() {
            return;
        }
        if !["http://", "https://"].iter().any(|s| url.to_lowercase().starts_with(s)) {
            f.failed = Some("Enter a URL starting with http:// or https://".into());
            return cx.notify();
        }
        (f.busy, f.failed) = (true, None);
        let got = cx.background_spawn(async move { readest_core::feeds::subscribe(&url) });
        cx.spawn(async move |this, cx| {
            let got = got.await;
            let _ = this.update(cx, |this, cx| {
                match (got, &mut this.dialog) {
                    (Ok(book), dialog) => {
                        if matches!(dialog, Some(Dialog::Feed(_))) {
                            *dialog = None;
                        }
                        let said = format!("Subscribed to \"{}\"", book.title);
                        lock(&this.library).add(book);
                        this.shelf.changed(&this.library);
                        this.sync.ask(Do::Changed);
                        this.say(said, false, cx);
                    }
                    (Err(e), Some(Dialog::Feed(f))) => (f.busy, f.failed) = (false, Some(e)),
                    (Err(e), _) => this.say(e, true, cx),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Looks for new books in the watched folders, a moment after the window came to the front.
    pub fn look_in_folders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings.auto_import_folders.is_empty() || std::mem::replace(&mut self.watch.busy, true) {
            return;
        }
        let (library, failed) = (self.library.clone(), self.watch.failed.clone());
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(800)).await;
            let found: Vec<Found> = cx.background_spawn(async move { folders::news(&library, &failed) }).await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.watch.busy = false;
                this.add_found(found, false, true, window, cx);
            });
        })
        .detach();
    }
}

fn name(folder: &str) -> String {
    Path::new(folder).file_name().map_or_else(|| folder.to_owned(), |n| n.to_string_lossy().into_owned())
}
