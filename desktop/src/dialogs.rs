//! The library's dialogs: a book's details, its group, its status, its end, and the files on their way.

use crate::{
    Readest,
    account::SignIn,
    settings::Tab,
    theme,
    ui::{self, icon},
};
use gpui::{AnyElement, Context, Div, FontWeight, Window, div, prelude::*, px};
use readest_core::{
    library::{Book, lock},
    sync::Do,
};

const ABOUT_VERSION: &str = concat!("Readest Native ", env!("CARGO_PKG_VERSION"));

pub enum Dialog {
    SignIn(SignIn),
    /// Those of `Readest::details`.
    Details,
    Groups(crate::groups::Groups),
    Tags(Box<crate::tags::Tagging>),
    Status(Vec<String>),
    /// These books, and whether only from this device.
    Delete(Vec<String>, Way),
    /// Which of them are shown: all, or those of `SHOWN`.
    Transfers(usize),
    About,
    Welcome(crate::welcome::Welcome),
    /// Sites books are got from.
    Browse(crate::browser::Sources),
    /// What a newer version brings.
    Update,
    /// A look at a comic.
    Peek,
    /// What syncs; the passphrase for sign-ins, and whether it is to be forgotten.
    Sync,
    Passphrase,
    ForgetPassphrase,
    /// The Read Aloud player.
    Listen(crate::aloud::View),
    SleepEnded(readest_core::reader::Spot, readest_core::reader::Spot),
    Audiobook(crate::audiobook::Page),
    Pairing,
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
    /// What a catalog is to do with new books, before it does; the books it couldn't get; and what was open before.
    News(crate::catalogs::Over<(readest_core::opds::Catalog, readest_core::opds::News)>),
    Missed(crate::catalogs::Over<String>),
    /// Which of two places a book is at.
    Conflict,
    /// What is replaced in the book.
    Rules,
    /// Where speed reading is to begin, and whether it was left off somewhere.
    FlashFrom(bool),
    Stats,
    /// The words that were looked up.
    Vocabulary,
    /// Which book this is on another site; and where it is read to there.
    Link(Box<crate::trackers::Linking>),
    Pulled(readest_core::trackers::Tracker, String, f64),
    /// So many highlights are to go.
    Clear(usize),
    ClearXRay,
    /// A link in the book that leads out of it.
    Web(String),
    /// Notes on their way out of the book, and in.
    Export(Box<crate::passing::Exporting>),
    Import,
    /// A folder to import books from.
    Folder(Box<crate::folders::Importing>),
    /// A passage as a picture.
    Quote(Box<crate::quote::Quoting>),
    /// The address of a feed.
    Feed(crate::folders::Feeding),
    /// A text to make a book of.
    Paste(crate::folders::Pasting),
    Comic(crate::folders::Pictures),
    /// Who some books are to be sent to.
    Nearby,
    /// The chapters of some books that are to be heard without a connection.
    Audio,
    AudioDownloads,
    /// Which books of this series stay on this device.
    Offline(String),
    Novel(Box<crate::novel::Fetching>),
    Share(Box<crate::share::Sharing>),
    SyncInfo(Option<Box<crate::share::Naming>>),
    /// Settings and actions to search in.
    Palette(Box<crate::palette::Palette>),
    /// A text as a code to be photographed.
    Code(std::sync::Arc<gpui::RenderImage>),
}

/// What is deleted of a book.
#[derive(Clone, Copy, PartialEq)]
pub enum Way {
    /// It, wherever it is: what was read and noted stays for when it comes back.
    All,
    /// That too.
    Purge,
    /// Its file on this device.
    Device,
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
    readest_core::formats::unescape_html(&out).trim().replace('\u{a0}', " ")
}

#[test]
fn descriptions_decode_entities_once_after_removing_markup() {
    assert_eq!(plain("<p>Caf&eacute;&nbsp;&amp; &#x3B1;</p><p>&ldquo;It&#8217;s&rdquo; &lt;b&gt;</p>"), "Café & α\n“It’s” <b>");
    assert_eq!(plain("R&D &unknown; &amp;lt;"), "R&D &unknown; &lt;");
}

pub fn goodreads(book: &Book) -> String {
    let query = format!("{} {}", book.title, book.author);
    let coded: String = query.bytes().map(|b| if b.is_ascii_alphanumeric() { char::from(b).to_string() } else { format!("%{b:02X}") }).collect();
    format!("https://www.goodreads.com/search?q={coded}")
}

pub fn date(ms: u64) -> String {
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
    // A year alone is its first day, as JavaScript has it.
    let year = Some(text.trim()).filter(|y| y.len() == 4 && y.bytes().all(|b| b.is_ascii_digit())).map(|y| format!("January 1, {}", y.trim_start_matches('0')));
    day.map(|d| d.strftime("%B %-d, %Y").to_string()).or(year).unwrap_or_else(|| text.to_owned())
}

pub fn bytes(n: u64) -> String {
    match n as f64 / 1024. {
        k if k >= 1048576. => format!("{:.2} GB", k / 1048576.),
        k if k >= 1024. => format!("{:.2} MB", k / 1024.),
        k => format!("{k:.2} kB"),
    }
}

pub fn language(code: &str) -> String {
    const NAMES: [(&str, &str); 42] = [
        ("en", "English"), ("zh", "Chinese"), ("es", "Spanish"), ("fr", "French"), ("de", "German"), ("it", "Italian"),
        ("pt", "Portuguese"), ("ru", "Russian"), ("ja", "Japanese"), ("ko", "Korean"), ("nl", "Dutch"), ("sv", "Swedish"),
        ("pl", "Polish"), ("tr", "Turkish"), ("ar", "Arabic"), ("he", "Hebrew"), ("hi", "Hindi"), ("el", "Greek"),
        ("cs", "Czech"), ("da", "Danish"), ("fi", "Finnish"), ("uk", "Ukrainian"), ("vi", "Vietnamese"), ("la", "Latin"),
        ("fa", "Persian"), ("th", "Thai"), ("id", "Indonesian"), ("ms", "Malay"), ("no", "Norwegian"), ("nb", "Norwegian Bokmål"),
        ("hu", "Hungarian"), ("ro", "Romanian"), ("bg", "Bulgarian"), ("ca", "Catalan"), ("hr", "Croatian"), ("sk", "Slovak"),
        ("sl", "Slovenian"), ("sr", "Serbian"), ("et", "Estonian"), ("lv", "Latvian"), ("lt", "Lithuanian"), ("ga", "Irish"),
    ];
    let base = code.split(['-', '_']).next().unwrap_or_default().to_lowercase();
    NAMES.iter().find(|n| n.0 == base).map_or(code, |n| n.1).to_owned()
}

impl Readest {
    fn delete_books(&mut self, books: &[String], way: Way, cx: &mut Context<Self>) {
        for hash in books {
            let mut library = lock(&self.library);
            let Some((title, cloud)) = library.book(hash).map(|b| (b.title.clone(), b.uploaded_at.is_some())) else { continue };
            // What the cloud has of it goes first, or it would come back.
            if way == Way::Purge && self.account.is_some() {
                self.sync.ask(Do::Purge(hash.clone()));
                continue;
            }
            let _ = std::fs::remove_dir_all(readest_core::speech::kept::stays(&cx.global::<crate::windows::Common>().root.join("Cache").join("tts"), hash));
            if way == Way::Purge {
                for of in ["tts", "page-thumbnails"] {
                    let _ = std::fs::remove_dir_all(cx.global::<crate::windows::Common>().root.join("Cache").join(of).join(hash));
                }
            }
            let done = match way {
                Way::All => library.delete(hash),
                Way::Purge => library.purge(hash),
                Way::Device => library.delete_file(hash),
            };
            drop(library);
            match done {
                Ok(()) => {
                    self.sync.ask(if way != Way::Device && cloud && self.account.is_some() { Do::Remove(hash.clone()) } else { Do::Changed });
                    let what = match way { Way::All => "Book deleted", Way::Purge => "Purged book data", Way::Device => "Deleted local copy of the book" };
                    self.say(format!("{what}: {title}"), false, cx);
                }
                Err(e) => self.say(e, true, cx),
            }
        }
        self.shelf.changed(&self.library);
        self.pick_mode(false);
    }

    /// The books of a series, which of them were read and have a file here that the cloud has, too, and whether any is in the cloud.
    fn of_series(&self, series: &str) -> (Vec<String>, u64, bool) {
        let library = lock(&self.library);
        let books: Vec<_> = library.books().filter(|b| b.deleted_at.is_none() && b.series().is_some_and(|s| s.0.trim() == series)).collect();
        let read: Vec<_> = books.iter().filter(|b| readest_core::bookshelves::status(b).0 == "finished" && b.downloaded_at.is_some() && b.uploaded_at.is_some()).collect();
        let size = read.iter().filter_map(|b| std::fs::metadata(library.book_path(b)).ok()).map(|m| m.len()).sum();
        (read.iter().map(|b| b.hash.clone()).collect(), size, books.iter().any(|b| b.uploaded_at.is_some()))
    }

    /// Leads to that, for a series that has something of it.
    pub fn offline_button(&self, series: &str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (read, _, cloud) = self.of_series(series);
        let series = series.to_owned();
        (cloud || !read.is_empty()).then(|| ui::button("MdOutlineDownloadForOffline", 24., "Offline", &self.theme).size_11().on_click(cx.listener(move |this, _, _, cx| {
            this.dialog = Some(Dialog::Offline(series.clone()));
            cx.notify();
        })).into_any_element())
    }

    fn render_offline(&self, series: &str, cx: &mut Context<Self>) -> AnyElement {
        let (t, (read, size, cloud)) = (self.theme, self.of_series(series));
        let now = self.settings.keep_offline.get(series).copied().unwrap_or(0).to_string();
        let name = series.to_owned();
        let count = cloud.then(|| {
            let all = [("0", "Off"), ("3", "3"), ("5", "5"), ("10", "10")].map(|o| (o.0.into(), o.1.into())).to_vec();
            let choose = self.value(true, "Keep next unread", &now, all, cx, move |this, to, cx| {
                let count = to.parse().unwrap_or(0);
                this.set(|s| _ = if count == 0 { s.keep_offline.remove(&name) } else { s.keep_offline.insert(name.clone(), count) });
                this.keep_series(cx);
            });
            ui::card([ui::noted("Keep next unread", if crate::device::metered() { "Waits for Wi-Fi" } else { "Downloads the next ones as you finish" }, choose, &t)], &t)
        });
        let finished = (!read.is_empty()).then(|| {
            let about = format!("{} · {}", crate::words::said(&format!("{} on this device", read.len())), bytes(size));
            let remove = ui::plate("Remove", gpui::transparent_black(), t.text, &t).on_click(cx.listener(move |this, _, _, cx| {
                this.delete_books(&read, Way::Device, cx);
                cx.notify();
            }));
            div().child(div().px_4().mb_2().text_xs().line_height(px(16.)).text_color(t.faint(0.65)).child("Your progress, notes and bookmarks stay. Only books saved in the cloud are removed, so you can download them again."))
                .child(ui::card([ui::noted("Finished", about, remove, &t)], &t))
        });
        self.panel("Offline", 480., div().px_6().pt_2().pb_6().flex().flex_col().gap_4().children(count).children(finished), cx)
    }

    /// Has the next books of such series come, but not over a connection that is paid for by what goes over it. Each once: one that
    /// was stopped or failed is the reader's to get.
    pub fn keep_series(&mut self, _: &mut Context<Self>) {
        if self.settings.keep_offline.is_empty() || self.account.is_none() || crate::device::metered() {
            return;
        }
        let books = lock(&self.library).rows().to_vec();
        for hash in readest_core::shelf::to_keep(&books, &self.settings.keep_offline) {
            if self.kept.insert(hash.clone()) {
                self.sync.ask(Do::Download(hash));
            }
        }
    }

    pub fn render_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.write_export(window, cx);
        Some(match self.dialog.as_ref()? {
            Dialog::SignIn(form) => self.render_sign_in(form, cx),
            Dialog::Details => return Some(self.render_details(None, cx)),
            Dialog::Tags(g) => self.render_tags(g, cx),
            Dialog::Groups(g) => self.render_groups(g, cx),
            Dialog::Status(books) => self.render_set_status(books, cx),
            Dialog::Delete(books, way) => self.render_delete(books, *way, cx),
            &Dialog::Transfers(shown) => self.render_transfers(shown, cx),
            Dialog::About => self.render_about(cx),
            Dialog::Welcome(w) => self.render_welcome(w, cx),
            Dialog::Update => self.render_update(cx),
            Dialog::Peek => return self.render_peek(cx),
            Dialog::Palette(p) => self.render_palette(p, cx),
            Dialog::Sync => self.render_sync(cx),
            Dialog::Passphrase => self.render_passphrase(cx)?,
            Dialog::ForgetPassphrase => self.render_forget_passphrase(cx),
            &Dialog::Listen(view) => return Some(self.render_listen(view, window, cx)),
            Dialog::Pairing => return self.render_pairing(cx),
            &Dialog::Audiobook(page) => return Some(self.render_audiobook_sheet(page, window, cx)),
            Dialog::Settings(tab) => self.render_settings(*tab, window, cx),
            Dialog::Bookshelves(m) => self.render_bookshelves(m, window, cx),
            Dialog::Keep(k) => self.render_keep(k, window, cx),
            Dialog::Naming => self.render_naming(cx)?,
            Dialog::SleepEnded(start, end) => {
                let t = self.theme;
                let go = |label: &'static str, spot: &readest_core::reader::Spot, cx: &mut Context<Self>| {
                    let spot = spot.clone();
                    ui::answer(label, [t.base300, t.text], &t).on_click(cx.listener(move |this, _, window, cx| {
                        this.close_dialog(window, cx);
                        this.ask(readest_core::reader::Ask::Go(spot.clone()));
                        cx.notify();
                    }))
                };
                let choices = [go("Timer start", start, cx), go("Where I stopped", end, cx)];
                self.shade(cx).flex().items_center().justify_center().p_4().child(ui::springs(crate::motion::DIALOG, ui::alert("Sleep timer ended", Some("Where would you like to resume reading?".into()), [], choices, &t))).into_any_element()
            }
            Dialog::Conflict => self.render_conflict(cx)?,
            Dialog::Link(l) => self.render_link(l, cx),
            Dialog::Pulled(tracker, says, part) => self.render_pull(*tracker, says, *part, cx),
            Dialog::Rules => self.render_rules(cx)?,
            &Dialog::FlashFrom(saved) => self.render_flash_from(saved, cx),
            Dialog::Stats => return Some(self.render_stats(window, cx)),
            Dialog::Vocabulary => return Some(self.render_vocabulary(window, cx)),
            &Dialog::Clear(count) => {
                let message = format!("Are you sure to clear all {count} highlights and notes?");
                self.asks("Clear Annotations", message, ("Confirm", theme::WARNING.map(theme::hsla)), cx, move |this, _, cx| {
                    this.ask(readest_core::reader::Ask::ClearNotes);
                    this.say(format!("Cleared {count} highlights and notes."), false, cx);
                })
            }
            Dialog::ClearXRay => self.render_clear_xray(cx),
            Dialog::Web(url) => {
                let to = url.clone();
                self.asks("Open External Link", url.clone(), ("Open", [self.theme.text, self.theme.base100]), cx, move |_, _, cx| cx.open_url(&to))
            }
            Dialog::Code(code) => self.panel("Share as QR Code", 448., div().p_4().flex().justify_center().child(gpui::img(code.clone()).size(px(400.))), cx),
            Dialog::Export(_) => self.render_export(window, cx)?,
            Dialog::Share(s) => self.render_share(s, cx),
            Dialog::SyncInfo(n) => self.render_sync_info(n.as_deref(), cx)?,
            Dialog::Import => self.render_import(cx),
            Dialog::Folder(i) => self.render_folder(i, cx),
            Dialog::Paste(p) => self.render_paste(p, cx),
            Dialog::Comic(p) => self.render_comic(p, cx),
            Dialog::Nearby => self.render_nearby(cx),
            Dialog::Audio => self.render_audio(window, cx),
            Dialog::AudioDownloads => self.render_audio_downloads(window, cx),
            Dialog::Offline(series) => self.render_offline(series, cx),
            Dialog::Browse(s) => self.render_web_sources(s, cx),
            Dialog::Novel(f) => self.render_novel(f, cx),
            Dialog::Feed(f) => self.render_add_feed(f, cx),
            Dialog::Quote(q) => self.render_quote(q, window, cx),
            Dialog::Catalogs => self.render_catalogs(cx),
            Dialog::News(n) => self.render_news(&n.of.0, n.of.1, cx),
            Dialog::Missed(m) => self.render_missed(&m.of, cx),
            Dialog::Catalog => self.render_catalog_form(cx)?,
            Dialog::Shortcuts => self.render_shortcuts(cx),
        })
    }

    /// A box at the bottom of the window. Pressing beside it closes it.
    fn low(&self, inside: impl IntoElement, cx: &mut Context<Self>) -> AnyElement {
        self.shaded(0., cx).flex().items_end().justify_center().p_4().child(ui::moves("low", ui::How::From(0., 1.2), crate::motion::DIALOG, inside)).into_any_element()
    }

    fn render_set_status(&self, books: &[String], cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        // What is behind the words, and they themselves.
        let (amber, green, slate) = ([0xf59e0b, if t.dark { 0xfbbf24 } else { 0xd97706 }], [0x00a96e; 2], [0x64748b, if t.dark { 0xcbd5e1 } else { 0x475569 }]);
        let (amber, green, slate) = (amber.map(theme::hsla), green.map(theme::hsla), slate.map(theme::hsla));
        let choice = |label: &'static str, status: Option<&'static str>, color: [gpui::Hsla; 2], cx: &mut Context<Self>| {
            let books = books.to_vec();
            ui::presses(label, [1., 0.97], 200., ui::OUT, pill(label, color, &t).on_click(cx.listener(move |this, _, window, cx| {
                this.set_status(&books, status);
                this.pick_mode(false);
                this.close_dialog(window, cx);
                cx.notify();
            })))
        };
        let range = if let [one] = books { self.unfinished_range(one) } else { None };
        let range = range.map(|(label, hashes)| ui::presses("Mark a range", [1., 0.97], 200., ui::OUT, pill(label, green, &t).on_click(cx.listener(move |this, _, window, cx| {
            this.set_status(&hashes, Some("finished"));
            this.pick_mode(false);
            this.close_dialog(window, cx);
            cx.notify();
        }))));
        let count = if books.len() == 1 { "1 book".to_owned() } else { format!("{} books", books.len()) };
        let inside = ui::dialog_box(620., &t)
            .w_auto()
            .bg(t.base200)
            .border_1()
            .border_color(t.faint(0.1))
            .p_4()
            .gap_3()
            .child(
                div().relative().flex().items_center().justify_center().text_center().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).child(format!("Set status for {count}")).when(self.slim, |el| {
                    let out = div().id("Cancel").role(gpui::Role::Button).aria_label("Cancel").absolute().right_0().p(px(6.)).rounded_full().cursor_pointer().text_color(t.faint(0.7));
                    el.child(out.child(icon("PiX", 20., t.faint(0.7))).on_click(cx.listener(|this, _, window, cx| {
                        this.close_dialog(window, cx);
                        cx.notify();
                    })))
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .justify_center()
                    .gap_2()
                    .child(choice("Mark as Unread", Some("unread"), amber, cx))
                    .child(choice("Mark as Finished", Some("finished"), green, cx))
                    .children(range)
                    .child(choice("Mark as On hold", Some("abandoned"), slate, cx))
                    .child(choice("Clear Status", None, [t.base300, t.text], cx))
                    .when(!self.slim, |el| el.child(ui::presses("Cancel", [1., 0.97], 200., ui::OUT, pill("Cancel", [t.base300, t.text], &t).on_click(cx.listener(|this, _, window, cx| {
                        this.close_dialog(window, cx);
                        cx.notify();
                    }))))),
            );
        self.low(inside, cx)
    }

    /// Asks over the middle of the window before something is done.
    pub fn asks(&self, title: impl Into<gpui::SharedString>, message: String, yes: (&'static str, [gpui::Hsla; 2]), cx: &mut Context<Self>, does: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static) -> AnyElement {
        let t = self.theme;
        let no = ui::cancel(&t).on_click(cx.listener(|this, _, window, cx| {
            this.close_dialog(window, cx);
            cx.notify();
        }));
        let yes = ui::answer(yes.0, yes.1, &t).on_click(cx.listener(move |this, _, window, cx| {
            this.close_dialog(window, cx);
            does(this, window, cx);
            cx.notify();
        }));
        self.shade(cx).flex().items_center().justify_center().p_4().child(ui::springs(crate::motion::DIALOG, ui::alert(title, Some(message.into()), [], [no, yes], &t))).into_any_element()
    }

    fn render_delete(&self, books: &[String], way: Way, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let device_only = way == Way::Device;
        let (n, again) = {
            let library = lock(&self.library);
            (books.len(), books.iter().filter_map(|h| library.book(h)).filter(|b| b.downloaded_at.is_some() && b.uploaded_at.is_some()).count())
        };
        // From its details it is only this one.
        let own = self.details.as_ref().is_some_and(|d| books == [d.book.hash.clone()]);
        let books = books.to_vec();
        let leads = |el: gpui::Stateful<Div>, way: Way, cx: &mut Context<Self>| {
            let books = books.clone();
            el.on_click(cx.listener(move |this, _, _, cx| {
                this.dialog = Some(Dialog::Delete(books.clone(), way));
                cx.notify();
            })).into_any_element()
        };
        let row = |label: &'static str, about: String, danger: bool| {
            let (line, back, ink) = if danger && !t.eink { (t.error().opacity(0.4), t.error().opacity(0.1), t.error()) } else { (if t.eink { t.text } else { t.faint(0.1) }, t.base100.opacity(0.6), t.text) };
            div().id(label).p_3().flex().items_center().gap_3().rounded_lg().border_1().border_color(line).bg(back).cursor_pointer()
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().font_weight(FontWeight::MEDIUM).text_color(ink).child(label)).child(div().text_xs().line_height(px(16.)).text_color(t.quiet).child(about)))
        };
        let option = |label: &'static str, about: String, is: Way, cx: &mut Context<Self>| {
            leads(row(label, about, false).child(div().size_5().flex_none().rounded_full().border_1().border_color(t.faint(0.5)).flex().items_center().justify_center().when(device_only == (is == Way::Device), |el| {
                el.child(div().size(px(10.)).rounded_full().bg(t.text))
            })), is, cx)
        };
        let file = if again == 1 { "Remove the downloaded file of 1 book and keep it in the cloud.".into() } else { format!("Remove the downloaded files of {again} books and keep them in the cloud.") };
        let scope = (again > 0 && !own).then(|| {
            div().flex().flex_col().gap_2()
                .child(option("Remove from Cloud & Device", "Delete the selected books from your library, including any cloud copies.".into(), Way::All, cx))
                .child(option("Remove from Device Only", file, Way::Device, cx)).into_any_element()
        });
        let purge = (!device_only).then(|| {
            let on = way == Way::Purge;
            let about = if on { "This permanently erases reading progress, notes, and bookmarks. This cannot be undone." } else { "Also erase reading progress, notes, and bookmarks." };
            let red = if on && !t.eink { crate::theme::Theme { text: t.error(), ..t } } else { t };
            leads(row("Purge all reading data", about.into(), on).child(ui::switch_if(true, true, "Purge", on, &red)), if on { Way::All } else { Way::Purge }, cx)
        });
        let message = match way {
            Way::Device if own => "Are you sure to delete the local copy of the selected book?".into(),
            _ if own => "Are you sure to delete the selected book?".into(),
            _ if n == 1 => "Are you sure to delete 1 selected book?".into(),
            _ => format!("Are you sure to delete {n} selected books?"),
        };
        let no = ui::cancel(&t).on_click(cx.listener(|this, _, window, cx| {
            this.close_dialog(window, cx);
            cx.notify();
        }));
        let of_scope = device_only && scope.is_some();
        let (label, color) = match way {
            Way::Purge => ("Purge & Delete", [t.error(), theme::hsla(0x4d0218)]),
            Way::Device if of_scope => ("Remove", theme::WARNING.map(theme::hsla)),
            _ => ("Delete", theme::WARNING.map(theme::hsla)),
        };
        let yes = ui::answer(label, color, &t).on_click(cx.listener(move |this, _, window, cx| {
            this.close_dialog(window, cx);
            this.delete_books(&books, way, cx);
            cx.notify();
        }));
        let title = if of_scope { "Confirm Removal" } else { "Confirm Deletion" };
        let inside = ui::alert(title, (!of_scope).then(|| gpui::SharedString::from(message)), scope.into_iter().chain([ui::at_times("purge data", purge).into_any_element()]), [no, yes], &t);
        self.low(inside, cx)
    }

    /// Readest's TransferQueuePanel.
    fn render_transfers(&self, shown: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (up, down): (Vec<_>, Vec<_>) = {
            let library = lock(&self.library);
            let pick = |up: bool| library.books().filter(|b| !b.has_no_file() && (b.downloaded_at.is_some(), b.uploaded_at.is_some()) == (up, !up)).map(|b| b.hash.clone()).collect();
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
        // What waits is known to the sync alone.
        let (waiting, paused) = self.sync.waiting();
        let state = |x: &crate::Transfer| if x.failed.is_some() { 3 } else if x.done >= 1. { 2 } else { 1 };
        let count = |of: usize| self.transfers.iter().filter(|x| state(x) == of).count();
        let (active, done, failed) = (count(1), count(2), count(3));
        let line = |up: bool, title: String, bad: bool, says: Div, more: Option<AnyElement>, button: Option<AnyElement>| {
            div().p_3().flex().items_center().gap_3()
                .child(icon(if up { "MdOutlineCloudUpload" } else { "MdOutlineCloudDownload" }, 18., if bad { theme::hsla(0xff6f70) } else { t.text }))
                .child(div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::MEDIUM).child(crate::ui::said(title))).child(says.text_xs().text_color(if bad { theme::hsla(0xff6f70) } else { t.faint(0.6) })).children(more))
                .children(button)
        };
        let mut lines: Vec<(usize, Div)> = self.transfers.iter().rev().map(|x| {
            let says = match (&x.failed, x.done >= 1., x.up) {
                (Some(e), ..) => div().child(e.clone()),
                (None, true, true) => div().child("Uploaded"),
                (None, true, false) => div().child("Downloaded"),
                (None, false, up) => div().flex().gap_1().child(if up { "Uploading" } else { "Downloading" }).child(format!("{:.0}%", x.done * 100.)),
            };
            let bar = (state(x) == 1).then(|| div().mt_1().h(px(6.)).rounded_full().overflow_hidden().bg(t.base300).child(ui::grows(gpui::SharedString::from(format!("part {}", x.hash)), x.done, if crate::motion::redux().is_some() { 300. } else { 0. }, div().h_full().bg(t.primary), &t)).into_any_element());
            let (hash, up) = (x.hash.clone(), x.up);
            let again = x.failed.is_some().then(|| ui::button("MdRefresh", 18., "Retry", &t).on_click(cx.listener(move |this, _, _, cx| {
                this.transfers.retain(|t| t.hash != hash);
                this.sync.ask(if up { Do::Upload(hash.clone()) } else { Do::Download(hash.clone()) });
                cx.notify();
            })).into_any_element());
            (state(x), line(x.up, x.title.clone(), x.failed.is_some(), says, bar, again))
        }).collect();
        let titles = lock(&self.library);
        lines.extend(waiting.iter().map(|file| {
            let own = file.clone();
            let leave = ui::button("MdClose", 18., "Cancel", &t).on_click(cx.listener(move |this, _, _, cx| {
                this.sync.leave(Some(&own));
                cx.notify();
            }));
            (1, line(file.1, titles.book(&file.0).map(|b| b.title.clone()).unwrap_or_default(), false, div().child("Waiting..."), None, Some(leave.into_any_element())))
        }));
        drop(titles);
        // What is on its way, what waits, what failed, and what is done.
        lines.sort_by_key(|l| [0, 0, 2, 1][l.0]);
        lines.retain(|l| shown == 0 || l.0 == shown);
        let tabs = ["All", "Active", "Completed", "Failed"].into_iter().enumerate().map(|(i, label)| {
            let el = div().id(label).role(gpui::Role::Tab).aria_label(label).aria_selected(i == shown).rounded_lg().px_3().py_1().text_sm().cursor_pointer().child(label);
            let el = if i == shown { el.bg(t.primary).text_color(t.on_primary()) } else { el.bg(t.base200).hover(move |s| s.bg(t.base300)) };
            crate::ui::Fades::fades_in(el, t, 150.).on_click(cx.listener(move |this, _, _, cx| {
                this.dialog = Some(Dialog::Transfers(i));
                cx.notify();
            })).into_any_element()
        }).collect::<Vec<_>>();
        let number = |label: &'static str, n: usize| div().flex().child(label).child(format!(": {n}"));
        let act = |there: bool, name: &'static str, label: &'static str, cx: &mut Context<Self>, does: fn(&mut Self)| {
            there.then(|| ui::plate(label, gpui::transparent_black(), t.text, &t).h_8().px_3().gap_1().flex_row_reverse().child(icon(name, 16., t.text)).on_click(cx.listener(move |this, _, _, cx| {
                does(this);
                cx.notify();
            })))
        };
        let foot = [
            act(failed > 0, "MdRefresh", "Retry All", cx, |this| {
                let failed: Vec<_> = this.transfers.extract_if(.., |x| x.failed.is_some()).collect();
                failed.into_iter().for_each(|x| this.sync.ask(if x.up { Do::Upload(x.hash) } else { Do::Download(x.hash) }));
            }),
            act(!waiting.is_empty(), "MdDeleteSweep", "Clear Pending", cx, |this| this.sync.leave(None)),
            act(done > 0, "MdDeleteSweep", "Clear Completed", cx, |this| this.transfers.retain(|x| x.failed.is_some() || x.done < 1.)),
            act(failed > 0, "MdDeleteSweep", "Clear Failed", cx, |this| this.transfers.retain(|x| x.failed.is_none())),
        ];
        let none = if signed_in { "No transfers" } else { "Sign in to keep your books in the cloud" };
        let body = div()
            .child(div().px_4().pb_2().flex().justify_end()
                .children(all("MdCloudUpload", "Upload All", up, true, cx)).children(all("MdCloudDownload", "Download All", down, false, cx))
                .child(ui::button(if paused { "MdPlayArrow" } else { "MdPause" }, 18., if paused { "Resume Transfers" } else { "Pause Transfers" }, &t).on_click(cx.listener(move |this, _, _, cx| {
                    this.sync.pause(!paused);
                    cx.notify();
                }))))
            .child(div().px_4().py_2().flex().flex_wrap().gap_x_4().text_sm().bg(t.base200).child(number("Active", active)).child(number("Pending", waiting.len())).child(number("Completed", done)).child(number("Failed", failed)))
            .child(div().p_4().flex().gap_2().border_b_1().border_color(t.base300).children(tabs))
            .child(ui::scrolls(div().h(px(320.)), div().id("transfers").p_2().map(|el| if lines.is_empty() { el.child(div().py_8().text_center().text_color(t.faint(0.6)).child(none)) } else { el.children(lines.into_iter().map(|l| l.1)) })))
            .when(foot.iter().any(Option::is_some), |el| el.child(div().p_4().flex().flex_wrap().items_center().justify_around().gap_2().border_t_1().border_color(t.base300).children(foot.into_iter().flatten())));
        self.panel("Cloud File Transfers", 512., body, cx)
    }

    fn render_about(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let blue = t.blue();
        let link = |label: &'static str, to: &'static str| ui::link(label, blue).underline().on_click(move |_, _, cx| cx.open_url(to));
        let small = || div().text_size(px(12.)).line_height(px(16.)).text_color(t.quiet);
        let row = || small().flex().flex_wrap().justify_center().gap_x_1();
        let body = div().px_6().pb_10().flex().flex_col().items_center().text_center()
            .child(div().mt_8().text_size(px(24.)).line_height(px(32.)).font_weight(FontWeight::BOLD).child("Readest"))
            .child(div().id("version").role(gpui::Role::Button).aria_label("Copy").mt_2().text_sm().text_color(t.quiet).cursor_pointer().child(ABOUT_VERSION).on_click(cx.listener(|this, _, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(ABOUT_VERSION.into()));
                this.say("Copied to clipboard", false, cx);
            })))
            .child(self.update_line(cx))
            .child(div().mt_2().text_sm().text_color(t.quiet).child("An unofficial build with no browser in it"))
            .child(div().w_full().h(px(1.)).my(px(if self.slim { 48. } else { 16. })).bg(t.base300))
            .child(div().px_4().flex().flex_col().items_center().gap_2()
                .child(div().text_sm().text_color(t.quiet).child("Readest is © 2026 Bilingify LLC"))
                .child(small().child("This software is licensed under the GNU Affero General Public License v3.0. You are free to use, modify, and distribute this software under the terms of the AGPL v3 license. Please see the license for more details."))
                .child(row().child(link("The license", "https://www.gnu.org/licenses/agpl-3.0.html")).child("·").child(link("Source code of this build", "https://github.com/codingD4vy/readest-native")).child("·").child(link("Readest on GitHub", "https://github.com/readest/readest")))
                .child(div().my_2().flex().flex_wrap().justify_center().gap_4().text_size(px(if self.slim { 14. } else { 12. })).line_height(px(20.))
                    .child(link("Terms of Service", "https://readest.com/terms-of-service")).child(link("Privacy Policy", "https://readest.com/privacy-policy"))));
        self.panel("About Readest", 480., body, cx)
    }
}

fn pill(label: impl Into<gpui::SharedString>, [back, front]: [gpui::Hsla; 2], t: &theme::Theme) -> gpui::Stateful<Div> {
    let plain = back == t.base300;
    let label = label.into();
    div()
        .id(label.clone())
        .role(gpui::Role::Button)
        .aria_label(label.clone())
        .px_4()
        .py_2()
        .rounded_full()
        .border_1()
        .map(|el| match (t.eink, plain) {
            (true, _) => el.border_color(t.text).bg(t.base100).text_color(t.text),
            (_, true) => el.border_color(t.faint(0.1)).bg(back).text_color(front).shadow_xs(),
            _ => el.border_color(back.opacity(0.2)).bg(back.opacity(0.15)).text_color(front).shadow_xs(),
        })
        .text_size(px(14.))
        .line_height(px(20.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .child(label)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn about_shows_the_packaged_version_without_a_channel_suffix() {
        assert_eq!(ABOUT_VERSION.strip_prefix("Readest Native "), Some(env!("CARGO_PKG_VERSION")));
    }

    #[test]
    fn details_are_readable() {
        assert_eq!(plain("<p>One &amp; two</p><p>a<br/>b</p>"), "One & two\na\nb");
        assert_eq!(published("1897-01-01T00:00:00+00:00"), "January 1, 1897");
        assert_eq!(published("circa 1900"), "circa 1900");
        assert_eq!(bytes(414_345), "404.63 kB");
        assert_eq!(language("en-US"), "English");
    }
}
