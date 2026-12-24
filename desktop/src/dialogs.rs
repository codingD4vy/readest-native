//! The library's dialogs: a book's details, its group, its status, its end, and the files on their way.

use crate::{
    Menu, Readest,
    account::SignIn,
    field::{Field, Typed},
    settings::Tab,
    theme,
    ui::{self, icon},
};
use gpui::{Anchor, AnyElement, Context, Div, Entity, Focusable, FontWeight, SharedString, Window, div, prelude::*, px, relative};
use readest_core::{
    library::{Book, lock},
    shelf,
    sync::Do,
};

pub enum Dialog {
    SignIn(SignIn),
    /// A book, and the size of its file.
    Details(Box<Book>, Option<u64>),
    Groups(Groups),
    Status(Vec<String>),
    /// These books, and whether only from this device.
    Delete(Vec<String>, bool),
    Transfers,
    About,
    /// What syncs.
    Sync,
    /// The Read Aloud player.
    Listen(crate::aloud::View),
    Settings(Tab),
    Bookshelves(Box<crate::bookshelves::Manager>),
    /// Backups, the library's place, its cache, or the PIN.
    Keep(Box<crate::keep::Keep>),
    /// Which key does what.
    Shortcuts,
    /// A dictionary's name, or a page to look words up on.
    Naming,
    /// The catalogs on the web, and one of them being written.
    Catalogs,
    Catalog,
    /// Which of two places a book is at.
    Conflict,
    /// What is replaced in the book.
    Rules,
    /// Where speed reading is to begin, and whether it was left off somewhere.
    FlashFrom(bool),
    Stats,
    /// So many highlights are to go.
    Clear(usize),
    /// Notes on their way out of the book, and in.
    Export(Box<crate::passing::Exporting>),
    Import,
    /// A text as a code to be photographed.
    Code(std::sync::Arc<gpui::RenderImage>),
}

pub struct Groups {
    books: Vec<String>,
    /// The one picked, and those there are.
    group: Option<String>,
    all: Vec<String>,
    name: Entity<Field>,
    naming: bool,
}

/// The text of a description that may have HTML in it.
pub fn plain(html: &str) -> String {
    let (mut out, mut tag) = (String::new(), None::<String>);
    for c in html.chars() {
        match (&mut tag, c) {
            (None, '<') => tag = Some(String::new()),
            (None, c) => out.push(c),
            (Some(name), '>') => {
                if ["br", "br/", "br /", "/p", "/div", "/li"].contains(&name.to_lowercase().as_str()) {
                    out.push('\n');
                }
                tag = None;
            }
            (Some(name), c) => name.push(c),
        }
    }
    for (from, to) in [("&nbsp;", " "), ("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&#39;", "'"), ("&apos;", "'"), ("&amp;", "&")] {
        out = out.replace(from, to);
    }
    out.trim().to_owned()
}

pub fn goodreads(book: &Book) -> String {
    let query = format!("{} {}", book.title, book.author);
    let coded: String = query.bytes().map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
    format!("https://www.goodreads.com/search?q={coded}")
}

fn date(ms: u64) -> String {
    let time = jiff::Timestamp::from_millisecond(ms as i64).map(|t| t.to_zoned(jiff::tz::TimeZone::system()));
    time.map(|t| t.strftime("%B %-d, %Y").to_string()).unwrap_or_default()
}

/// A day and its time.
pub fn when(ms: u64) -> String {
    let time = jiff::Timestamp::from_millisecond(ms as i64).map(|t| t.to_zoned(jiff::tz::TimeZone::system()));
    time.map(|t| t.strftime("%x, %X").to_string()).unwrap_or_default()
}

/// A date from a book's metadata, or what is there of it.
pub fn published(text: &str) -> String {
    let day = text.get(..10).and_then(|d| d.parse::<jiff::civil::Date>().ok());
    day.map(|d| d.strftime("%B %-d, %Y").to_string()).unwrap_or_else(|| text.to_owned())
}

pub fn bytes(n: u64) -> String {
    match n as f64 / 1024. {
        k if k >= 1048576. => format!("{:.2} GB", k / 1048576.),
        k if k >= 1024. => format!("{:.2} MB", k / 1024.),
        k => format!("{k:.2} kB"),
    }
}

pub fn language(code: &str) -> String {
    const NAMES: [(&str, &str); 24] = [
        ("en", "English"), ("zh", "Chinese"), ("es", "Spanish"), ("fr", "French"), ("de", "German"), ("it", "Italian"),
        ("pt", "Portuguese"), ("ru", "Russian"), ("ja", "Japanese"), ("ko", "Korean"), ("nl", "Dutch"), ("sv", "Swedish"),
        ("pl", "Polish"), ("tr", "Turkish"), ("ar", "Arabic"), ("he", "Hebrew"), ("hi", "Hindi"), ("el", "Greek"),
        ("cs", "Czech"), ("da", "Danish"), ("fi", "Finnish"), ("uk", "Ukrainian"), ("vi", "Vietnamese"), ("la", "Latin"),
    ];
    let base = code.split(['-', '_']).next().unwrap_or_default().to_lowercase();
    NAMES.iter().find(|n| n.0 == base).map_or(code, |n| n.1).to_owned()
}

impl Readest {
    pub fn show_details(&mut self, hash: &str, cx: &mut Context<Self>) {
        let library = lock(&self.library);
        let Some(book) = library.book(hash).cloned() else { return };
        let size = std::fs::metadata(library.book_path(&book)).ok().map(|m| m.len());
        drop(library);
        self.dialog = Some(Dialog::Details(Box::new(book), size));
        self.stats_changed(cx);
    }

    pub fn group_books(&mut self, books: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let library = lock(&self.library);
        let all = shelf::folders(library.books());
        let group = books.first().and_then(|h| library.book(h)?.group_name.clone()).filter(|g| !g.is_empty());
        drop(library);
        let name = cx.new(|cx| Field::new("Group name", cx));
        cx.subscribe_in(&name, window, |this, _, typed: &Typed, window, cx| {
            match typed {
                Typed::Enter => this.name_group(cx),
                Typed::Escape => this.close_dialog(window, cx),
                _ => {}
            }
            cx.notify();
        })
        .detach();
        self.dialog = Some(Dialog::Groups(Groups { books, naming: all.is_empty(), group, all, name }));
        if let Some(Dialog::Groups(g)) = &self.dialog
            && g.naming
        {
            g.name.focus_handle(cx).focus(window, cx);
        }
    }

    /// Adds the group typed, and picks it.
    fn name_group(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Groups(g)) = &mut self.dialog else { return };
        // A name with slashes is a group in a group.
        let name = g.name.read(cx).text().split('/').map(str::trim).filter(|p| !p.is_empty()).collect::<Vec<_>>().join("/");
        if name.is_empty() {
            return;
        }
        if !g.all.contains(&name) {
            g.all.insert(0, name.clone());
        }
        (g.group, g.naming) = (Some(name), false);
        g.name.update(cx, |f, cx| f.set("", cx));
    }

    fn delete_books(&mut self, books: &[String], device_only: bool, cx: &mut Context<Self>) {
        for hash in books {
            let mut library = lock(&self.library);
            let cloud = library.book(hash).is_some_and(|b| b.uploaded_at.is_some());
            let done = if device_only { library.delete_file(hash) } else { library.delete(hash) };
            drop(library);
            match done {
                Ok(()) if !device_only && cloud && self.account.is_some() => self.sync.ask(Do::Remove(hash.clone())),
                Ok(()) => self.sync.ask(Do::Changed),
                Err(e) => self.say(e, true, cx),
            }
        }
        self.shelf.changed(&self.library, cx);
        self.pick_mode(false);
        let what = if device_only { "Removed from this device" } else { "Deleted" };
        self.say(if books.len() == 1 { format!("{what}: 1 book") } else { format!("{what}: {} books", books.len()) }, false, cx);
    }

    pub fn render_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.write_export(window, cx);
        Some(match self.dialog.as_ref()? {
            Dialog::SignIn(form) => self.render_sign_in(form, cx),
            Dialog::Details(book, size) => self.render_details(book, *size, cx),
            Dialog::Groups(g) => self.render_groups(g, cx),
            Dialog::Status(books) => self.render_set_status(books, cx),
            Dialog::Delete(books, device_only) => self.render_delete(books, *device_only, cx),
            Dialog::Transfers => self.render_transfers(cx),
            Dialog::About => self.render_about(cx),
            Dialog::Sync => self.render_sync(cx),
            &Dialog::Listen(view) => return Some(self.render_listen(view, window, cx)),
            Dialog::Settings(tab) => self.render_settings(*tab, window, cx),
            Dialog::Bookshelves(m) => self.render_bookshelves(m, window, cx),
            Dialog::Keep(k) => self.render_keep(k, window, cx),
            Dialog::Naming => self.render_naming(cx)?,
            Dialog::Conflict => self.render_conflict(cx)?,
            Dialog::Rules => self.render_rules(cx)?,
            &Dialog::FlashFrom(saved) => self.render_flash_from(saved, cx),
            Dialog::Stats => return Some(self.render_stats(window, cx)),
            &Dialog::Clear(count) => self.render_clear(count, cx),
            Dialog::Code(code) => self.panel("Share as QR Code", 448., div().p_4().flex().justify_center().child(gpui::img(code.clone()).size(px(400.))), cx),
            Dialog::Export(_) => self.render_export(window, cx)?,
            Dialog::Import => self.render_import(cx),
            Dialog::Catalogs => self.render_catalogs(cx),
            Dialog::Catalog => self.render_catalog_form(cx)?,
            Dialog::Shortcuts => self.render_shortcuts(cx),
        })
    }

    fn render_details(&self, book: &Book, size: Option<u64>, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        // One of something may be a list, or have its text inside.
        let meta = |key: &str| {
            let one = |v: &'_ serde_json::Value| v.get("value").and_then(|v| v.as_str()).or(v.as_str()).filter(|s| !s.is_empty()).map(str::to_owned);
            book.meta(key).and_then(|v| one(v.get(0).unwrap_or(v)))
        };
        let or = |s: Option<String>| s.unwrap_or_else(|| "Unknown".into());
        let cell = |name: &'static str, value: String| {
            div().w(relative(0.333)).pr_4().mb_4().overflow_hidden().child(div().font_weight(FontWeight::BOLD).child(name)).child(div().truncate().text_color(t.quiet).child(value))
        };
        let chips = |name: &'static str, values: Vec<String>| {
            let none = values.is_empty();
            div().w_full().mb_4().child(div().font_weight(FontWeight::BOLD).child(name)).child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .when(!none, |el| el.mt_1())
                    .children(values.into_iter().map(|v| div().px_2().py(px(3.)).rounded_full().border_1().border_color(t.text).text_xs().line_height(px(18.)).child(v)))
                    .when(none, |el| el.text_color(t.quiet).child("Unknown")),
            )
        };
        let part = |name: &'static str| div().w_full().mt_2().mb_3().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(t.tint(t.quiet, 0.85)).child(name);
        let subjects = match book.meta("subject") {
            Some(v) if v.is_array() => v.as_array().into_iter().flatten().filter_map(|s| Some(s.as_str()?.to_owned())).collect(),
            Some(v) => v.as_str().into_iter().flat_map(|s| s.split(',')).map(|s| s.trim().to_owned()).collect(),
            None => Vec::new(),
        };
        let (series, place) = book.series().map_or((None, None), |(s, n)| (Some(s), n));
        let (here, there) = (book.downloaded_at.is_some(), book.uploaded_at.is_some());
        let (moved, query, hash) = (book.clone(), goodreads(book), book.hash.clone());
        let delete = self.menu == Some(Menu::Delete);
        let more = self.menu == Some(Menu::More);
        let act = |name: &'static str, label: &'static str| ui::button(name, 20., label, &t);
        let removal = |label: &'static str, on: bool, device: bool, cx: &mut Context<Self>| {
            let hash = hash.clone();
            let line = self.pick(label, "", cx, move |this, _, _| this.dialog = Some(Dialog::Delete(vec![hash.clone()], device)));
            if on { line } else { ui::item(label, "", &t).opacity(0.4).cursor_default() }
        };
        let body = div()
            .id("details")
            .px_6()
            .pb_6()
            .child(
                div().h(px(128.)).mb_6().flex().gap_10().child(self.render_cover(book, 87.4)).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(div().line_clamp(2).text_size(px(18.)).line_height(px(28.)).font_weight(FontWeight::BOLD).child(book.title.clone()))
                        .child(div().mt_2().truncate().text_color(t.quiet).child(if book.author.is_empty() { "Unknown".into() } else { book.author.clone() }))
                        .child(div().flex_1())
                        .child(
                            div()
                                .flex()
                                .ml(px(-6.))
                                .gap_2()
                                .children((there && !here).then(|| ("MdOutlineCloudDownload", "Download from Cloud")).or((here).then_some(("MdOutlineCloudUpload", "Upload to Cloud"))).map(
                                    |(name, label)| {
                                        act(name, label).on_click(cx.listener(move |this, _, window, cx| {
                                            this.dialog = None;
                                            this.transfer(&moved, window, cx);
                                        }))
                                    },
                                ))
                                .child(
                                    div()
                                        .relative()
                                        .child(ui::button("MdOutlineDelete", 20., "Delete Book Options", &theme::Theme { text: theme::hsla(0xef4444), ..t }).on_click(cx.listener(
                                            |this, _, _, cx| {
                                                this.menu = Some(Menu::Delete);
                                                cx.notify();
                                            },
                                        )))
                                        .when(delete, |el| {
                                            let menu = ui::menu(&t)
                                                .bg(t.base200)
                                                .child(removal("Remove from Cloud & Device", true, false, cx))
                                                .child(removal("Remove from Device Only", here && there, true, cx));
                                            el.child(ui::drop_down(Anchor::TopCenter, menu))
                                        }),
                                )
                                .child(
                                    div()
                                        .relative()
                                        .child(act("MdMenu", "More Actions").on_click(cx.listener(|this, _, _, cx| {
                                            this.menu = Some(Menu::More);
                                            cx.notify();
                                        })))
                                        .when(more, |el| {
                                            let menu = ui::menu(&t).bg(t.base200).child(self.pick("Search on Goodreads", "", cx, move |_, _, cx| cx.open_url(&query)));
                                            el.child(ui::drop_down(Anchor::TopCenter, menu))
                                        }),
                                ),
                        ),
                ),
            )
            .child(
                div()
                    .px_4()
                    .flex()
                    .flex_wrap()
                    .child(part("Metadata"))
                    .child(cell("Publisher", or(meta("publisher"))))
                    .child(cell("Published", or(meta("published").map(|p| published(&p)))))
                    .child(cell("Updated", date(book.updated_at)))
                    .child(cell("Added", date(book.created_at)))
                    .child(cell("Language", or(meta("language").map(|l| language(&l)))))
                    .child(cell("Format", book.format.clone()))
                    .child(cell("File Size", or(size.map(bytes))))
                    .child(cell("Pages", or(shelf::pages(book).map(|n| n.to_string()))))
                    .child(cell("Identifier", or(meta("identifier"))))
                    .child(chips(if shelf::authors(book).len() > 1 { "Authors" } else { "Author" }, shelf::authors(book)))
                    .child(chips("Subjects", subjects))
                    .child(chips("Tags", book.tags.clone().unwrap_or_default()))
                    .child(part("Series"))
                    .child(cell("Series", or(series)))
                    .child(cell("Series Index", or(place)))
                    .child(self.render_book_stats(book, cx))
                    .child(part("Description"))
                    .child(div().w_full().text_color(t.quiet).child(meta("description").map_or("No description available".into(), |d| plain(&d)))),
            );
        self.panel("Book Details", 590., ui::scrolls(div().flex_1(), body), cx)
    }

    fn render_groups(&self, g: &Groups, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let blue = theme::hsla(0x3b82f6);
        let grouped = {
            let library = lock(&self.library);
            g.books.iter().filter_map(|h| library.book(h)).any(|b| b.group_name.as_ref().is_some_and(|n| !n.is_empty()))
        };
        let act = |name: &'static str, label: &'static str, on: bool| {
            let color = if on { blue } else { theme::hsla(0x9ca3af) };
            div().id(label).flex_1().p_2().flex().items_center().gap_2().text_size(px(16.)).text_color(color).when(on, |el| el.cursor_pointer().hover(|s| s.opacity(0.7))).child(icon(name, 20., color)).child(label)
        };
        let picked = g.group.is_some();
        let body = div()
            .id("groups")
            .p_6()
            .pt_0()
            .child(
                div()
                    .flex()
                    .gap_2()
                    .child(act("HiOutlineFolderMinus", "Remove From Group", grouped).when(grouped, |el| {
                        el.on_click(cx.listener(|this, _, window, cx| this.put_in_group(None, window, cx)))
                    }))
                    .child(act("HiOutlineFolderPlus", "Create New Group", true).on_click(cx.listener(|this, _, window, cx| {
                        if let Some(Dialog::Groups(g)) = &mut this.dialog {
                            g.naming = true;
                            g.name.focus_handle(cx).focus(window, cx);
                        }
                        cx.notify();
                    }))),
            )
            .when(g.naming, |el| {
                el.child(div().mt_4().flex().items_center().gap_2().child(ui::input(&g.name, &t).flex_1()).child(ui::link("Save", blue).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.name_group(cx);
                        cx.notify();
                    }),
                )))
            })
            .child(div().mt_4().flex().flex_wrap().children(g.all.iter().map(|name| {
                let (on, name, hover) = (g.group.as_ref() == Some(name), name.clone(), t.base300);
                div()
                    .id(SharedString::from(name.clone()))
                    .w(relative(0.5))
                    .p_2()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_md()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(icon("HiOutlineFolder", 20., t.text))
                    .child(div().flex_1().min_w_0().truncate().child(name.replace('/', " / ")))
                    .when(on, |el| el.child(icon("MdCheck", 20., blue)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(Dialog::Groups(g)) = &mut this.dialog {
                            g.group = (!on).then(|| name.clone());
                        }
                        cx.notify();
                    }))
            })))
            .child(
                div()
                    .mt_6()
                    .p_2()
                    .flex()
                    .justify_end()
                    .gap_8()
                    .child(ui::link("Cancel", t.text).on_click(cx.listener(|this, _, window, cx| {
                        this.close_dialog(window, cx);
                        cx.notify();
                    })))
                    .child(ui::link("Confirm", blue).when(!picked, |el| el.opacity(0.5)).when(picked, |el| {
                        el.on_click(cx.listener(|this, _, window, cx| {
                            let group = if let Some(Dialog::Groups(g)) = &this.dialog { g.group.clone() } else { None };
                            this.put_in_group(group, window, cx);
                        }))
                    })),
            );
        self.panel("Group Books", 440., ui::scrolls(div(), body), cx)
    }

    fn put_in_group(&mut self, group: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(Dialog::Groups(g)) = &self.dialog {
            lock(&self.library).set_group(&g.books, group.as_deref());
            self.sync.ask(Do::Changed);
        }
        self.shelf.stale = true;
        self.pick_mode(false);
        self.close_dialog(window, cx);
        cx.notify();
    }

    /// A box at the bottom of the window. Pressing beside it closes it.
    fn low(&self, inside: impl IntoElement, cx: &mut Context<Self>) -> AnyElement {
        self.shade(cx).bg(gpui::transparent_black()).flex().items_end().justify_center().p_4().child(inside).into_any_element()
    }

    fn render_set_status(&self, books: &[String], cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (amber, green, slate) = (theme::hsla(0xf59e0b), theme::hsla(0x10b981), theme::hsla(0x64748b));
        let choice = |label: &'static str, status: Option<&'static str>, color: gpui::Hsla, cx: &mut Context<Self>| {
            let books = books.to_vec();
            pill(label, color).on_click(cx.listener(move |this, _, window, cx| {
                this.set_status(&books, status);
                this.pick_mode(false);
                this.close_dialog(window, cx);
                cx.notify();
            }))
        };
        let count = if books.len() == 1 { "1 book".to_owned() } else { format!("{} books", books.len()) };
        let inside = ui::dialog_box(620., &t)
            .w_auto()
            .bg(t.base200)
            .border_1()
            .border_color(t.faint(0.1))
            .p_4()
            .gap_3()
            .child(div().text_center().font_weight(FontWeight::MEDIUM).child(format!("Set status for {count}")))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_2()
                    .child(choice("Mark as Unread", Some("unread"), amber, cx))
                    .child(choice("Mark as Finished", Some("finished"), green, cx))
                    .child(choice("Mark as On hold", Some("abandoned"), slate, cx))
                    .child(choice("Clear Status", None, slate, cx))
                    .child(pill("Cancel", t.text).bg(t.base300).on_click(cx.listener(|this, _, window, cx| {
                        this.close_dialog(window, cx);
                        cx.notify();
                    }))),
            );
        self.low(inside, cx)
    }

    fn render_clear(&self, count: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let body = div().px_6().pb_6().flex().flex_col().gap_6().child(div().text_center().child(format!("Are you sure to clear all {count} highlights and notes?"))).child(
            div().flex().justify_end().gap_2()
                .child(ui::plate("Cancel", t.base200, t.text, &t).on_click(cx.listener(|this, _, window, cx| this.close_dialog(window, cx))))
                .child(ui::plate("Confirm", theme::hsla(0xef4444), gpui::white(), &t).on_click(cx.listener(move |this, _, window, cx| {
                    this.close_dialog(window, cx);
                    this.ask(readest_core::reader::Ask::ClearNotes);
                    this.say(format!("Cleared {count} highlights and notes."), false, cx);
                }))),
        );
        self.panel("Clear Annotations", 448., body, cx)
    }

    fn render_delete(&self, books: &[String], device_only: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (n, again) = {
            let library = lock(&self.library);
            let again = books.iter().filter_map(|h| library.book(h)).filter(|b| b.downloaded_at.is_some() && b.uploaded_at.is_some()).count();
            (books.len(), again)
        };
        let of = |n: usize| if n == 1 { "1 book".to_owned() } else { format!("{n} books") };
        let option = |label: &'static str, about: String, device: bool, cx: &mut Context<Self>| {
            let (on, books) = (device == device_only, books.to_vec());
            div()
                .id(label)
                .p_3()
                .flex()
                .items_center()
                .gap_3()
                .rounded_lg()
                .border_1()
                .border_color(t.faint(0.1))
                .bg(t.base100.opacity(0.6))
                .cursor_pointer()
                .child(div().flex_1().child(div().font_weight(FontWeight::MEDIUM).child(label)).child(div().text_xs().text_color(t.quiet).child(about)))
                .child(div().size_5().rounded_full().border_1().border_color(t.faint(0.5)).flex().items_center().justify_center().when(on, |el| {
                    el.child(div().size(px(10.)).rounded_full().bg(t.text))
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.dialog = Some(Dialog::Delete(books.clone(), device));
                    cx.notify();
                }))
        };
        let message = format!("Are you sure to delete {}? Reading progress and notes come back if you add it again.", if n == 1 { "this book".into() } else { of(n) });
        let books = books.to_vec();
        let inside = ui::dialog_box(576., &t)
            .bg(t.base300)
            .rounded_lg()
            .p_4()
            .gap_3()
            .child(
                div().flex().gap_3().child(icon("MdInfoOutline", 24., theme::hsla(0x00b5fb))).child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().font_weight(FontWeight::MEDIUM).child(if device_only { "Confirm Removal" } else { "Confirm Deletion" }))
                        .when(!device_only, |el| el.child(message)),
                ),
            )
            .when(again > 0, |el| {
                el.child(option("Remove from Cloud & Device", "Delete from your library, on every device and in the cloud.".into(), false, cx))
                    .child(option("Remove from Device Only", format!("Remove the downloaded file of {} and keep it in the cloud.", of(again)), true, cx))
            })
            .child(
                div()
                    .flex()
                    .justify_end()
                    .gap_2()
                    .child(ui::plate("Cancel", t.text, t.base100, &t).h_8().px_3().on_click(cx.listener(|this, _, window, cx| {
                        this.close_dialog(window, cx);
                        cx.notify();
                    })))
                    .child(ui::plate(if device_only { "Remove" } else { "Delete" }, theme::hsla(0xffbf00), theme::hsla(0x2b1d00), &t).h_8().px_3().on_click(cx.listener(
                        move |this, _, window, cx| {
                            this.close_dialog(window, cx);
                            this.delete_books(&books, device_only, cx);
                            cx.notify();
                        },
                    ))),
            );
        self.low(inside, cx)
    }

    fn render_transfers(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (up, down): (Vec<_>, Vec<_>) = {
            let library = lock(&self.library);
            let pick = |up: bool| library.books().filter(|b| (b.downloaded_at.is_some(), b.uploaded_at.is_some()) == (up, !up)).map(|b| b.hash.clone()).collect();
            (pick(true), pick(false))
        };
        let signed_in = self.account.is_some();
        let all = |name: &'static str, label: &'static str, hashes: Vec<String>, up: bool, cx: &mut Context<Self>| {
            (signed_in && !hashes.is_empty()).then(|| {
                ui::button(name, 18., label, &t).w_auto().px_2().gap_1().child(div().text_xs().child(hashes.len().to_string())).on_click(cx.listener(move |this, _, _, cx| {
                    for hash in hashes.clone() {
                        this.sync.ask(if up { Do::Upload(hash) } else { Do::Download(hash) });
                    }
                    cx.notify();
                }))
            })
        };
        let lines = self.transfers.iter().rev().map(|x| {
            let red = theme::hsla(0xff6f70);
            let state = match (&x.failed, x.done >= 1., x.up) {
                (Some(e), ..) => div().text_color(red).child(e.clone()),
                (None, true, true) => div().child("Uploaded"),
                (None, true, false) => div().child("Downloaded"),
                (None, false, up) => div().child(format!("{} {:.0}%", if up { "Uploading" } else { "Downloading" }, x.done * 100.)),
            };
            let (hash, up) = (x.hash.clone(), x.up);
            div()
                .p_3()
                .flex()
                .items_center()
                .gap_3()
                .child(icon(if x.up { "MdOutlineCloudUpload" } else { "MdOutlineCloudDownload" }, 18., if x.failed.is_some() { red } else { t.text }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(div().truncate().font_weight(FontWeight::MEDIUM).child(x.title.clone()))
                        .child(state.text_xs().text_color(t.faint(0.6)))
                        .when(x.done < 1. && x.failed.is_none(), |el| {
                            el.child(div().mt_1().h(px(6.)).rounded_full().overflow_hidden().bg(t.base300).child(div().h_full().w(relative(x.done)).bg(t.primary)))
                        }),
                )
                .when(x.failed.is_some(), |el| {
                    el.child(ui::button("MdRefresh", 18., "Retry", &t).on_click(cx.listener(move |this, _, _, cx| {
                        this.transfers.retain(|t| t.hash != hash);
                        this.sync.ask(if up { Do::Upload(hash.clone()) } else { Do::Download(hash.clone()) });
                        cx.notify();
                    })))
                })
        });
        let lines = lines.collect::<Vec<_>>();
        let none = if signed_in { "No transfers" } else { "Sign in to keep your books in the cloud" };
        let body = div()
            .child(
                div()
                    .px_4()
                    .pb_2()
                    .flex()
                    .justify_end()
                    .border_b_1()
                    .border_color(t.base300)
                    .children(all("MdCloudUpload", "Upload All", up, true, cx))
                    .children(all("MdCloudDownload", "Download All", down, false, cx)),
            )
            .child(ui::scrolls(
                div().h(px(400.)),
                div().id("transfers").p_2().children(lines).when(self.transfers.is_empty(), |el| {
                    el.child(div().pt_16().text_center().text_color(t.faint(0.6)).child(none))
                }),
            ))
;
        self.panel("Cloud File Transfers", 512., body, cx)
    }

    /// Readest's Manage Sync, with what can be turned off here.
    fn render_sync(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let row = |name: &'static str, about: &'static str, on: bool, cx: &mut Context<Self>, set: fn(&mut readest_core::library::Settings)| div()
            .min_h(px(56.))
            .px_4()
            .py_3()
            .flex()
            .items_center()
            .justify_between()
            .gap_4()
            .child(
                div()
                    .flex_1()
                    .child(div().font_weight(FontWeight::MEDIUM).child(name))
                    .child(div().text_xs().text_color(t.faint(0.6)).child(about)),
            )
            .child(ui::switch(name, on, &t).on_click(cx.listener(move |this, _, _, cx| {
                this.set(set);
                this.sync.ask(Do::Changed);
                cx.notify();
            })));
        let list = || div().rounded(px(8.)).border_1().border_color(t.base300).bg(t.base100);
        let body = div()
            .px_6()
            .pb_6()
            .flex()
            .flex_col()
            .gap_2()
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Library & Media"))
            .child(list().child(row("Books", "Imported book files and library metadata", self.settings.sync_books, cx, |s| s.sync_books = !s.sync_books)))
            .child(div().mt_4().font_weight(FontWeight::SEMIBOLD).child("Account & Preferences"))
            .child(list().child(row("Reading statistics", "Reading time and pages read, synced across your devices and KOReader.", self.settings.sync_stats, cx, |s| s.sync_stats = !s.sync_stats)));
        self.panel("Manage Sync", 512., body, cx)
    }

    fn render_about(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let body = div()
            .px_8()
            .pb_8()
            .flex()
            .flex_col()
            .items_center()
            .gap_3()
            .text_center()
            .child(div().text_size(px(24.)).line_height(px(32.)).font_weight(FontWeight::BOLD).child("Readest"))
            .child(div().text_color(t.quiet).child(concat!("Native version ", env!("CARGO_PKG_VERSION"))))
            .child(div().text_color(t.quiet).child("An unofficial build with no browser in it, after Readest's nightly of December 2026 (f1a5861)."))
            .child(div().text_color(t.quiet).child("Free software under the AGPL-3.0, as Readest is."))
            .child(ui::link("github.com/readest/readest", t.primary).on_click(|_, _, cx| cx.open_url("https://github.com/readest/readest")));
        self.panel("About Readest", 480., body, cx)
    }
}

fn pill(label: &'static str, color: gpui::Hsla) -> gpui::Stateful<Div> {
    div()
        .id(label)
        .role(gpui::Role::Button)
        .aria_label(label)
        .px_4()
        .py_2()
        .rounded_full()
        .border_1()
        .border_color(color.opacity(0.2))
        .bg(color.opacity(0.15))
        .text_color(color)
        .font_weight(FontWeight::MEDIUM)
        .shadow(ui::shadow(1., 2., 0.05))
        .cursor_pointer()
        .hover(|s| s.opacity(0.8))
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn details_are_readable() {
        assert_eq!(plain("<p>One &amp; two</p><p>a<br/>b</p>"), "One & two\na\nb");
        assert_eq!(published("1897-01-01T00:00:00+00:00"), "January 1, 1897");
        assert_eq!(published("circa 1900"), "circa 1900");
        assert_eq!(bytes(414_345), "404.63 kB");
        assert_eq!(language("en-US"), "English");
    }
}
