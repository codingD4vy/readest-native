//! A link to a book for someone else (Readest's ShareBookDialog), and what syncs a book (SyncInfoDialog).

use crate::{
    glass::Glassy, Readest,
    dialogs::{Dialog, bytes, when},
    field::{Field, Typed},
    integrations::apart,
    theme,
    ui::{self, Fades, Raised, icon},
};
use gpui::{AnyElement, ClipboardItem, Context, Div, Entity, FontWeight, SharedString, Subscription, Window, div, prelude::*, px};
use readest_core::{
    cloud::Share,
    kosync::Kosync,
    library::{Book, lock, now, told_by},
    links::{self, Link},
    reader::{Ask, Spot},
    sync::Do,
};

pub struct Sharing {
    book: Book,
    size: Option<u64>,
    days: u32,
    /// Where the reader is in it, and whether that goes with the link: nobody is told unasked.
    place: Option<String>,
    with_place: bool,
    busy: bool,
    /// How much of the book is in the cloud, of one that wasn't yet.
    sent: Option<f32>,
    made: Option<Share>,
    copied: bool,
    error: Option<String>,
}

/// What the reader is typing as a file's name for KOReader.
pub struct Naming {
    field: Entity<Field>,
    _typed: Subscription,
}

impl Readest {
    pub fn share_book(&mut self, hash: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.account.is_none() {
            return self.sign_in(window, cx);
        }
        let library = lock(&self.library);
        let Some(book) = library.book(hash).cloned() else { return };
        let size = std::fs::metadata(library.book_path(&book)).ok().map(|m| m.len());
        drop(library);
        let place = self.reader.as_ref().filter(|r| r.book.hash == hash).and_then(|_| lock(&self.library).open_book(hash).ok()?.config().location.clone());
        self.dialog = Some(Dialog::Share(Box::new(Sharing { book, size, days: 3, place, with_place: false, busy: false, sent: None, made: None, copied: false, error: None })));
        cx.notify();
    }

    fn sharing(&mut self) -> Option<&mut Sharing> {
        match &mut self.dialog {
            Some(Dialog::Share(s)) => Some(s),
            _ => None,
        }
    }

    /// Gives a book's file to another app.
    pub fn send_book(&mut self, hash: &str, cx: &mut Context<Self>) {
        self.pick_mode(false);
        let Some((path, name)) = ({
            let library = lock(&self.library);
            library.book(hash).map(|b| (library.book_path(b), format!("{}.{}", readest_core::cloud::safe_name(b.source_title.as_deref().unwrap_or(&b.title)), b.file_name().rsplit('.').next().unwrap_or_default())))
        }) else { return };
        if !path.exists() {
            return self.say("Book file is not available locally", crate::Said::Warning, cx);
        }
        let sent = crate::device::send(path, name);
        cx.spawn(async move |this, cx| {
            if let Err(e) = sent.await {
                let _ = this.update(cx, |this, cx| this.say(e, true, cx));
            }
        })
        .detach();
    }

    /// Opens what a link from another app is to.
    pub fn open_link(&mut self, link: String, window: &mut Window, cx: &mut Context<Self>) {
        match links::read(&link) {
            Some(Link::Book { hash, cfi }) => self.open_at(hash, cfi, window, cx),
            Some(Link::Share(_)) if self.account.is_none() => self.say("Sign in to import shared books", false, cx),
            Some(Link::Share(token)) => self.take_share(token, window, cx),
            None => match links::page(&link) {
                Some(url) => self.clip(url, window, cx),
                None => self.say("Only links to books in Readest can be opened here yet.", true, cx),
            }
        }
    }

    /// The article of a web page becomes a book.
    pub fn clip(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        self.say("Saving article from share…", false, cx);
        let work = apart(move || readest_core::feeds::clip(&url));
        cx.spawn_in(window, async move |this, cx| {
            let made = work.await.unwrap_or_else(|_| Err("Could not fetch this page".into()));
            let _ = this.update_in(cx, |this, window, cx| match made {
                Ok(file) => this.add(vec![file], false, window, cx),
                Err(e) => this.say(e, true, cx),
            });
        }).detach();
    }

    pub fn open_at(&mut self, hash: String, cfi: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if lock(&self.library).book(&hash).is_none_or(|b| b.deleted_at.is_some()) {
            return self.say("Book not in your library", crate::Said::Warning, cx);
        }
        self.spot = cfi.map(|cfi| (hash.clone(), cfi));
        if self.reader.as_ref().is_some_and(|r| r.book.hash == hash) {
            return self.go_to_spot();
        }
        if self.reader.is_some() {
            self.close_book();
        }
        self.open_book(&hash, window, cx);
    }

    /// Once the book is open that a link had a place in.
    pub fn go_to_spot(&mut self) {
        if let Some((_, cfi)) = self.spot.take_if(|s| self.reader.as_ref().is_some_and(|r| r.book.hash == s.0)) {
            self.ask(Ask::Go(Spot::Cfi(cfi)));
        }
    }

    /// A book that someone shared becomes one of the reader's own, and opens where they were in it.
    fn take_share(&mut self, token: String, window: &mut Window, cx: &mut Context<Self>) {
        let (cloud, library) = (self.sync.cloud.clone(), self.library.clone());
        let work = apart(move || {
            let taken = cloud.take_share(&token).map_err(|e| e.to_string())?;
            let dir = {
                let library = lock(&library);
                if library.book(&taken.book_hash).is_some_and(|b| b.deleted_at.is_none()) {
                    return Ok((taken, None));
                }
                library.dir().to_owned()
            };
            let folder = std::env::temp_dir().join(format!("readest-{token}"));
            let book = cloud.shared_book(&token, &folder).map_err(|e| e.to_string()).and_then(|file| readest_core::library::copy_in(&dir, &file));
            let _ = std::fs::remove_dir_all(folder);
            // The cloud has it, and its cover.
            Ok::<_, String>((taken, Some(Book { uploaded_at: Some(now()), ..book? })))
        });
        cx.spawn_in(window, async move |this, cx| {
            let done = work.await.unwrap_or_else(|_| Err("Could not import shared book".into()));
            let _ = this.update_in(cx, |this, window, cx| match done {
                Ok((taken, new)) => {
                    if let Some(book) = new {
                        let left = lock(&this.library).add(book);
                        this.shelf.changed(&this.library);
                        this.sync.ask(Do::Changed);
                        left.into_iter().for_each(|old| this.sync.ask(Do::Remove(old)));
                    }
                    this.open_at(taken.book_hash, taken.cfi, window, cx);
                    this.say(if taken.already_owned { "Already in your library" } else { "Added to your library" }, crate::Said::Done, cx);
                }
                Err(e) => this.say(e, true, cx),
            });
        })
        .detach();
    }

    fn make_share(&mut self, cx: &mut Context<Self>) {
        let (cloud, library) = (self.sync.cloud.clone(), self.library.clone());
        let Some(s) = self.sharing().filter(|s| !s.busy) else { return };
        (s.busy, s.error) = (true, None);
        let (book, days, place) = (s.book.clone(), s.days, s.place.clone().filter(|_| s.with_place));
        let (tell, mut told) = futures::channel::mpsc::unbounded();
        let work = apart(move || {
            // A link gives what is in the cloud.
            if book.uploaded_at.is_none() {
                let dir = lock(&library).book_dir(&book.hash);
                cloud.upload_book(&book, &dir, &|done, all| drop(tell.unbounded_send(done as f32 / all.max(1) as f32)))?;
                lock(&library).update(&book.hash, |b| {
                    b.uploaded_at = Some(now());
                    b.touch();
                });
            }
            drop(tell);
            cloud.share(&book, days, place.as_deref())
        });
        cx.spawn(async move |this, cx| {
            use futures::StreamExt;
            while let Some(part) = told.next().await {
                let _ = this.update(cx, |this, cx| {
                    if let Some(s) = this.sharing() {
                        s.sent = Some(part);
                    }
                    cx.notify();
                });
            }
            let made = work.await;
            let _ = this.update(cx, |this, cx| {
                this.sync.ask(Do::Changed);
                this.shelf.changed(&this.library);
                let Some(s) = this.sharing() else { return };
                (s.busy, s.sent) = (false, None);
                match made {
                    Ok(Ok(share)) => s.made = Some(share),
                    Ok(Err(e)) => s.error = Some(e.to_string()),
                    Err(_) => s.error = Some("Could not create share link".into()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn end_share(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cloud = self.sync.cloud.clone();
        let Some(s) = self.sharing().filter(|s| !s.busy) else { return };
        let Some(share) = s.made.clone() else { return };
        s.busy = true;
        let work = apart(move || cloud.unshare(&share));
        cx.spawn_in(window, async move |this, cx| {
            let done = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match done {
                    Ok(Ok(())) => {
                        this.close_dialog(window, cx);
                        this.say("Share revoked", crate::Said::Done, cx);
                    }
                    other => {
                        if let Some(s) = this.sharing() {
                            s.busy = false;
                            s.error = Some(match other { Ok(Err(e)) => e.to_string(), _ => "Could not revoke share".into() });
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn render_share(&self, s: &Sharing, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let soft = t.base200.opacity(0.6);
        let about = [s.book.author.clone(), s.book.format.clone(), s.size.map(bytes).unwrap_or_default()].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join(" · ");
        let hero = div().flex().items_center().gap_4()
            .child(self.render_flat_cover(&s.book, 80.))
            .child(div().flex_1().min_w_0().child(div().line_clamp(2).text_size(px(18.)).line_height(px(22.5)).font_weight(FontWeight::SEMIBOLD).child(crate::ui::said(s.book.title.clone()))).child(div().mt(px(6.)).truncate().text_color(t.faint(0.6)).child(about)));
        let wide = |label: SharedString, name: &'static str, main: bool| {
            let front = if main { t.base100 } else { t.text };
            div().id(label.clone()).role(gpui::Role::Button).aria_label(label.clone()).w_full().h_12().rounded(px(16.)).flex().items_center().justify_center().gap_2().font_weight(FontWeight::SEMIBOLD).bg(if main { t.primary } else { t.base200 }).lined(&t).text_color(front).cursor_pointer().hover(|s| s.opacity(0.9)).fades(t).child(icon(name, 20., front)).child(label)
        };
        let error = s.error.clone().map(|e| div().text_xs().text_color(t.error()).child(e));
        let mut body = div().px_6().py_4().pt_2().flex().flex_col().gap_5().child(hero);
        body = match &s.made {
            None => {
                let (days, busy) = (s.days, s.busy);
                let pills = ui::joins(div().flex().p(px(3.)).rounded_lg().bg(t.base300.opacity(0.6)), &t).children([(0, 1), (1, 3), (2, 7)].map(|(i, n)| {
                    let on = n == days;
                    let el = div().id(("days", n as usize)).role(gpui::Role::RadioButton).px_3().py_1().rounded_md().capsule().cursor_pointer().when(on, |el| el.bg(t.base100).raised(&t, Styled::shadow_xs)).child(format!("{n} days"));
                    ui::joined(el, (i, 3), on, &t).when(!busy, |el| el.on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(s) = this.sharing() {
                            s.days = n;
                        }
                        cx.notify();
                    })))
                }));
                let row = |label: &'static str| div().min_h_12().px_4().py_2().flex().items_center().justify_between().gap_3().child(div().font_weight(FontWeight::MEDIUM).child(label));
                let with = s.with_place;
                body.child(
                    div().rounded(px(16.)).overflow_hidden().bg(soft).lined(&t)
                        .child(row("Expires in").child(pills))
                        .when(s.place.is_some(), |el| el.child(row("Share reading progress").border_t_1().border_color(t.faint(0.05)).child(ui::switch("Share reading progress", with, &t).when(!busy, |el| el.on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(s) = this.sharing() {
                                s.with_place = !with;
                            }
                            cx.notify();
                        })))))),
                )
                .children(s.sent.map(|part| div().child(div().mb(px(6.)).text_xs().text_color(t.faint(0.7)).child(format!("Uploading book… {:.0}%", part * 100.))).child(div().w_full().h_2().rounded_full().overflow_hidden().bg(t.base300).child(div().h_full().w(gpui::relative(part)).bg(t.primary)))))
                .children(error)
                .child(wide(if busy { "Generating…" } else { "Generate share link" }.into(), "IoLinkOutline", true).when(busy, |el| el.opacity(0.5)).on_click(cx.listener(|this, _, _, cx| this.make_share(cx))))
            }
            Some(share) => {
                let (address, copied, busy) = (share.url.clone(), s.copied, s.busy);
                let text = format!("{}\n{address}", s.book.title);
                let until = share.expires_at.parse::<jiff::Timestamp>().map(|t| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%b %-d, %Y, %-I:%M %p").to_string()).unwrap_or_default();
                let copy = cx.listener({
                    let address = address.clone();
                    move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                        cx.write_to_clipboard(ClipboardItem::new_string(address.clone()));
                        if let Some(s) = this.sharing() {
                            s.copied = true;
                        }
                        this.say("Link copied", crate::Said::Done, cx);
                        cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(std::time::Duration::from_secs(2)).await;
                            let _ = this.update(cx, |this, cx| {
                                if let Some(s) = this.sharing() {
                                    s.copied = false;
                                }
                                cx.notify();
                            });
                        })
                        .detach();
                    }
                });
                body.when(s.with_place, |el| el.child(div().flex().items_center().gap(px(6.)).text_xs().font_weight(FontWeight::MEDIUM).text_color(t.primary).child(icon("IoCheckmarkCircle", 16., t.primary)).child("Includes your reading progress")))
                    .child(
                        div().rounded(px(16.)).bg(soft).lined(&t).p_2().pl_4().flex().items_center().gap_2()
                            .child(div().flex_1().min_w_0().truncate().font_family(ui::MONO).text_xs().child(address))
                            .child(
                                div().id("Copy link").role(gpui::Role::Button).aria_label("Copy link").h_8().px_3().rounded_xl().flex().items_center().gap_1().font_weight(FontWeight::SEMIBOLD).cursor_pointer().bg(if copied { theme::hsla(0x22c55e) } else { t.primary }).text_color(t.solid)
                                    .child(icon(if copied { "IoCheckmarkCircle" } else { "IoCopyOutline" }, 16., t.solid)).child(if copied { "Copied" } else { "Copy" }).on_click(copy),
                            ),
                    )
                    .when(crate::phone(), |el| el.child(wide("Share via…".into(), "IoShareSocialOutline", false).on_click(move |_, _, _| crate::device::share(&text))))
                    .child(
                        div().flex().items_center().justify_center().text_xs().text_color(t.faint(0.6)).child(format!("Expires {until}")).child(div().mx(px(6.)).child("·"))
                            .child(ui::link(if busy { "Revoking…" } else { "Revoke share" }, t.error()).on_click(cx.listener(|this, _, window, cx| this.end_share(window, cx)))),
                    )
                    .children(error)
            }
        };
        self.panel("Share Book", 460., body, cx)
    }

    // What syncs a book.

    pub fn show_sync_info(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        let ko = &self.settings.kosync;
        let naming = (ko.enabled && ko.checksum_method == "filename").then(|| {
            let name = ko.file_name(&r.book);
            let field = cx.new(|cx| {
                let mut f = Field::new("", cx);
                f.set(name, cx);
                f
            });
            let _typed = cx.subscribe(&field, |this, field, typed: &Typed, cx| if let Typed::Enter = typed {
                let name = field.read(cx).text().to_owned();
                this.name_for_koreader(&name, cx);
            });
            Naming { field, _typed }
        });
        self.menu = None;
        self.dialog = Some(Dialog::SyncInfo(naming.map(Box::new)));
        cx.notify();
    }

    /// A name that is that of the format is none of the book's own, so that it follows the format.
    fn name_for_koreader(&mut self, name: &str, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let name = name.trim();
        let own = !name.is_empty() && name != Kosync::named(&r.book, self.settings.kosync.filename_format.as_deref());
        lock(&self.library).update(&r.book.hash, |b| {
            let mut meta = b.metadata.as_ref().and_then(|m| m.as_object()).cloned().unwrap_or_default();
            if own { drop(meta.insert("kosyncFilename".into(), name.into())) } else { drop(meta.remove("kosyncFilename")) }
            b.metadata = Some(meta.into());
            b.metadata_updated_at = Some(now().max(b.metadata_updated_at.unwrap_or(0) + 1));
        });
        if let Some(book) = lock(&self.library).book(&r.book.hash).cloned() {
            r.book = book;
        }
        let shown = self.settings.kosync.file_name(&r.book);
        if let Some(Dialog::SyncInfo(Some(n))) = &self.dialog {
            n.field.update(cx, |f, cx| f.set(shown, cx));
        }
        self.sync.ask(Do::Changed);
        cx.notify();
    }

    pub fn render_sync_info(&self, naming: Option<&Naming>, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (t, book) = (self.theme, &self.reader.as_ref()?.book);
        let label = |label: SharedString| div().text_xs().text_color(t.faint(0.6)).child(label.to_uppercase());
        let row = |name: SharedString, value: String| -> Div {
            div().flex().flex_col().gap_1().child(label(name)).child(div().rounded_md().p_2().bg(t.base200).lined(&t).text_color(t.faint(0.9)).font_family(ui::MONO).text_xs().child(if value.is_empty() { "(none)".into() } else { value }))
        };
        let (title, authors, ids) = told_by(book);
        let last = match self.settings.synced_at {
            _ if self.syncing => "Syncing…".into(),
            0 => "Never synced".into(),
            at => when(at),
        };
        let body = div().px_6().pb_6().pt_2().flex().flex_col().gap_3()
            .child(row("Book Fingerprint".into(), book.meta_hash.clone().unwrap_or_default()))
            .child(row("Title".into(), title))
            .child(row("Author".into(), authors.join(", ")))
            .child(row("Identifiers".into(), ids.join(", ")))
            .children(naming.map(|n| {
                let formats = [("Original", "original"), ("Author - Title", "author-title"), ("Title - Author", "title-author")];
                div().flex().flex_col().gap_1().child(label("File Name".into())).child(ui::input(&n.field, &t).h_9().py(px(7.)).bg(t.base200).font_family(ui::MONO).text_xs())
                    .child(div().flex().flex_wrap().gap_1().children(formats.map(|(label, format)| {
                        let name = Kosync::named(book, Some(format));
                        ui::plate(label, t.base200, t.text, &t).h_8().px_3().font_weight(FontWeight::NORMAL).on_click(cx.listener(move |this, _, _, cx| this.name_for_koreader(&name, cx)))
                    })))
            }))
            .child(row("Last Synced".into(), last));
        Some(self.panel_of(0.7, "Sync Info", 520., body, cx))
    }
}
