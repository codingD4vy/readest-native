//! The open book in step with BookOrbit and Grimmory (Readest's useBookOrbitNotesSync.ts and useGrimmoryNotesSync.ts), and which
//! server says how far it is read.

use crate::{Readest, integrations::apart, reader::Reader, settings::{options, typed}, theme, ui::{self, card}};
use gpui::{Context, Div, Task, div, prelude::*, px};
use readest_core::{
    Result,
    flow::{self, What},
    homes::{Account, Home, Pass, books},
    kosync::{Kosync, Progress},
    library::{Book, Shared, lock},
    reader::Ask,
    sync::Do,
};
use std::{collections::{HashMap, HashSet}, sync::Mutex, time::Duration};

/// So often at most, and once more when that is over.
const EVERY: Duration = Duration::from_secs(5);
/// One pass at a time: two would send the same notes.
static ONE: Mutex<()> = Mutex::new(());

/// Who says how far a book is read.
///
/// ponytail: only one of them, the first that is on; a list of them once someone has two.
#[derive(Clone)]
pub enum Places {
    Koreader(Kosync),
    Home(Home, Box<Account>, Shared),
    /// The ebook is one of an Audiobookshelf server.
    Shelf(Shared),
}

impl Places {
    pub fn strategy(&self) -> &str {
        match self { Self::Koreader(k) => &k.strategy, Self::Home(_, a, _) => &a.strategy, Self::Shelf(_) => "silent" }
    }

    pub fn device_id(&self) -> &str {
        match self { Self::Koreader(k) => &k.device_id, Self::Home(_, a, _) => &a.device_id, Self::Shelf(_) => "" }
    }

    /// Whether the place goes there by itself.
    pub fn sends(&self) -> bool {
        self.strategy() != "receive" && match self { Self::Koreader(_) | Self::Shelf(_) => true, Self::Home(_, a, _) => a.auto_sync }
    }

    /// Whether places are there as they are here, and not as KOReader writes them.
    pub fn has_cfis(&self) -> bool {
        matches!(self, Self::Home(Home::Grimmory, ..) | Self::Shelf(_))
    }

    pub fn get(&self, book: &Book) -> Result<Option<Progress>> {
        let got = match self { Self::Koreader(k) => k.get(book), Self::Home(h, a, library) => h.place(a, library, book), Self::Shelf(library) => readest_core::abs::place(library, book) };
        flow::log(self.id(), true, What::Progress, Some(&book.title), got.as_ref().map(|p| p.is_some() as usize).map_err(Clone::clone));
        got
    }

    pub fn put(&self, book: &Book, place: &str, percentage: f64) {
        let done = match self { Self::Koreader(k) => k.put(book, place, percentage).map(drop), Self::Home(h, a, library) => h.put(a, library, book, place, percentage), Self::Shelf(library) => readest_core::abs::put(library, book, place, percentage) };
        flow::told(self.id(), false, What::Progress, Some(&book.title), &done);
        if let Err(e) = done {
            eprintln!("the place wasn't sent: {e}");
        }
    }

    fn id(&self) -> &'static str {
        match self { Self::Koreader(_) => "kosync", Self::Home(h, ..) => h.key(), Self::Shelf(_) => "audiobookshelf" }
    }

    pub fn name(&self) -> &'static str {
        match self { Self::Koreader(_) => "KOReader Sync", Self::Home(Home::Orbit, ..) => "BookOrbit Sync", Self::Home(Home::Grimmory, ..) => "Grimmory Sync", Self::Shelf(_) => "Audiobookshelf" }
    }
}

#[derive(Default)]
pub struct Passes {
    waits: HashMap<Home, Task<()>>,
    /// The reader was told that the book isn't there.
    told: HashSet<Home>,
}

impl Readest {
    pub fn places(&self) -> Option<Places> {
        if self.reader.as_ref().is_some_and(|r| r.book.is_streamed()) {
            return Some(Places::Shelf(self.library.clone()));
        }
        let k = &self.settings.kosync;
        if k.enabled && !k.username.is_empty() && !k.userkey.is_empty() {
            return Some(Places::Koreader(k.clone()));
        }
        Home::ALL.into_iter().find(|h| h.is_on(&self.settings) && h.of(&self.settings).sync_progress).map(|h| Places::Home(h, Box::new(h.of(&self.settings).clone()), self.library.clone()))
    }

    fn pass_of(&self, home: Home, r: &Reader) -> Option<Pass> {
        let account = home.of(&self.settings).clone();
        let mut library = lock(&self.library);
        let open = library.open_book(&r.book.hash).ok()?;
        let book = library.book(&r.book.hash)?.clone();
        let mut colors: HashMap<String, String> = theme::COLORS.iter().map(|(name, c)| ((*name).to_owned(), format!("#{c:06x}"))).collect();
        colors.extend(self.settings.custom_highlight_colors.clone());
        Some(Pass { home, account, library: self.library.clone(), open, book, chapters: r.contents.iter().map(|c| (c.section, c.label.clone())).collect(), colors })
    }

    /// The page or the notes are others: soon the servers know.
    pub fn go_home(&mut self, cx: &mut Context<Self>) {
        for home in Home::ALL.into_iter().filter(|h| h.is_on(&self.settings)) {
            let a = home.of(&self.settings);
            let any = a.sync_notes || a.sync_stats || a.sync_book_states || home == Home::Orbit && a.sync_progress;
            let Some(r) = self.reader.as_mut().filter(|r| any && !r.links.homes.waits.contains_key(&home)) else { continue };
            r.links.homes.waits.insert(home, cx.spawn(async move |this, cx| {
                cx.background_executor().timer(EVERY).await;
                let _ = this.update(cx, |this, cx| this.run_home(home, cx));
            }));
        }
    }

    fn run_home(&mut self, home: Home, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        r.links.homes.waits.remove(&home);
        let hash = r.book.hash.clone();
        let Some(pass) = self.reader.as_ref().and_then(|r| self.pass_of(home, r)) else { return };
        let went = apart(move || {
            let _one = ONE.lock();
            pass.run()
        });
        cx.spawn(async move |this, cx| {
            let went = went.await.unwrap_or_else(|_| Err("stopped".into()));
            let _ = this.update(cx, |this, cx| {
                let went = match went {
                    Ok(went) => went,
                    Err(e) => return eprintln!("{}: {e}", home.name()),
                };
                if went.changed {
                    this.sync.ask(Do::Changed);
                }
                let Some(r) = this.reader.as_mut().filter(|r| r.book.hash == hash) else { return };
                if went.changed {
                    r.ask(Ask::NotesChanged);
                }
                if went.unmatched && r.links.homes.told.insert(home) {
                    this.say(match home {
                        Home::Orbit => "Book not found in BookOrbit. Link it under Unmatched KOReader Books in BookOrbit to sync it.",
                        Home::Grimmory => "Book not found in Grimmory. Add the same file to Grimmory to sync it.",
                    }, true, cx);
                }
            });
        }).detach();
    }

    /// The book is closed: what waits is seen to now.
    pub fn go_home_last(&mut self) {
        let Some(r) = &mut self.reader else { return };
        let homes: Vec<Home> = r.links.homes.waits.drain().map(|w| w.0).collect();
        let Some(r) = &self.reader else { return };
        for pass in homes.into_iter().filter_map(|h| self.pass_of(h, r)).collect::<Vec<_>>() {
            std::thread::spawn(move || {
                let _one = ONE.lock();
                if let Err(e) = pass.run() {
                    eprintln!("{}: {e}", pass.home.name());
                }
            });
        }
    }

    pub fn home_page(&self, home: Home, cx: &mut Context<Self>) -> Div {
        let (t, a) = (self.theme, home.of(&self.settings));
        let page = div().child(self.trail("Integrations", home.name(), cx));
        let Some(form) = &self.joining else { return page };
        let headers = |i: usize, cx: &gpui::App| {
            div().flex().flex_col().gap(px(6.)).child(self.labeled("Custom Headers (optional)", &form.fields()[i], true, cx)).child(div().pt(px(3.)).text_xs().text_color(t.faint(0.6)).child("Add one header per line using \"Header-Name: value\"."))
        };
        if !home.is_known(a) {
            let ready = (0..3).all(|i| !typed(form, i, cx).is_empty());
            let tips: &[&'static str] = match home {
                Home::Orbit => &["Create KOReader credentials in BookOrbit under Settings > Integrations > KOReader, then enter them here with your server address."],
                Home::Grimmory => &["Sign in with your Grimmory account.", "Books are matched by file: a book syncs when the same file is in your Grimmory library."],
            };
            return page.child(self.about(format!("Connect to your {} server.", home.name()))).child(
                div().flex().flex_col().gap_4()
                    .child(self.labeled("Server URL", &form.fields()[0], false, cx))
                    .child(self.self_signed(form.self_signed, cx))
                    .child(self.labeled("Username", &form.fields()[1], false, cx))
                    .child(self.labeled("Password", &form.fields()[2], false, cx))
                    .children(form.fields().get(4).map(|key| self.labeled("API Key (optional)", key, false, cx)))
                    .child(headers(3, cx))
                    .child(self.tips(tips))
                    .children(self.wrong())
                    .child(self.connects(ready, cx)),
            );
        }
        let mut rows = vec![self.toggle_noted(true, "Sync Server Connected", "", a.enabled, cx, move |s, on| home.of_mut(s).enabled = on)];
        if home == Home::Orbit {
            rows.push(self.toggle_noted(true, "Auto Sync", "", a.auto_sync, cx, move |s, on| home.of_mut(s).auto_sync = on));
        }
        rows.extend([
            self.choice("Sync Strategy", &a.strategy, options([("prompt", "Ask on conflict"), ("silent", "Always use latest"), ("send", "Send only"), ("receive", "Receive only")]), cx, move |s, v| home.of_mut(s).strategy = v),
            self.toggle_noted(true, "Sync Reading Progress", "", a.sync_progress, cx, move |s, on| home.of_mut(s).sync_progress = on),
            self.toggle_noted(true, "Sync Highlights and Bookmarks", "", a.sync_notes, cx, move |s, on| home.of_mut(s).sync_notes = on),
            self.toggle_noted(true, "Sync Reading Statistics", "", a.sync_stats, cx, move |s, on| home.of_mut(s).sync_stats = on),
            self.toggle_noted(true, "Sync Reading Status", "", a.sync_book_states, cx, move |s, on| home.of_mut(s).sync_book_states = on),
        ]);
        let shows = home == Home::Orbit && books::is_open(a);
        if shows {
            let on = books::syncs(a);
            rows.push(ui::row("Libraries to Sync", ui::switch("Libraries to Sync", on, &t).on_click(cx.listener(move |this, _, _, cx| {
                this.set(|s| drop(s.bookorbit.rest.insert("syncLibrary".into(), (!on).into())));
                this.ask_orbit(cx);
                if on { this.forget_orbit() } else { this.sync_shelves(cx) }
                cx.notify();
            }))));
        }
        if home == Home::Orbit {
            rows.push(ui::row("Device Name", div().w(px(220.)).h_5().child(form.fields()[0].clone())));
        }
        page.child(self.about(format!("Sync as {}", a.username))).child(
            div().flex().flex_col().gap_5()
                .child(card(rows, &t))
                .children((shows && books::syncs(a)).then(|| self.orbit_libraries(cx)))
                .child(self.self_signed(a.allow_self_signed_cert, cx))
                .child(headers(1, cx))
                .children(self.wrong())
                .child(self.disconnects(cx, move |this| {
                    if home == Home::Orbit {
                        this.forget_orbit();
                    }
                    this.set(|s| {
                    let a = home.of_mut(s);
                    (a.password, a.userkey, a.enabled) = (String::new(), String::new(), false);
                    ["apiKey", "syncLibrary", "libraryIds", "lastLibrarySyncAt"].iter().for_each(|k| drop(a.rest.remove(*k)));
                }) })),
        )
    }
}
