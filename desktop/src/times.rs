//! READEST_NATIVE_TIMES=1 prints how long the shelf and each page took to be drawn after they were asked for.
//! READEST_NATIVE_DRIVE is a file that the app reads what to open from, one name at a time, and says how long
//! that took: so every dialog can be looked at and timed by a script.

use crate::{Menu, Readest, aloud::View, dialogs::Dialog, keep::{Keep, Pin, PinFor, State}, settings::{Sub, TABS, Tab as SettingsTab}, sidebar::Tab};
use gpui::{Context, Window};
use readest_core::library::lock;
use std::{cell::Cell, sync::LazyLock, time::{Duration, Instant}};

static ON: LazyLock<bool> = LazyLock::new(|| std::env::var_os("READEST_NATIVE_TIMES").is_some());

thread_local! {
    static ASKED: Cell<Option<Instant>> = const { Cell::new(None) };
    static ARRIVED: Cell<bool> = const { Cell::new(false) };
}

pub fn asked() {
    if *ON {
        ASKED.set(Some(Instant::now()));
    }
}

/// The page is here, and is drawn next.
pub fn arrived() {
    ARRIVED.set(true);
}

/// A page was drawn. The one there was before doesn't count.
pub fn shown() {
    if ARRIVED.take()
        && let Some(at) = ASKED.take()
    {
        eprintln!("drawn after {:.1} ms", at.elapsed().as_secs_f64() * 1000.);
    }
}

impl Readest {
    pub fn listen_to_driver(&self, window: &mut Window, cx: &mut Context<Self>) {
        // An app on a phone has no such variable, and can't take the file away.
        let phone = cfg!(all(target_os = "android", feature = "profiler"));
        let Some(file) = std::env::var_os("READEST_NATIVE_DRIVE").or(phone.then(|| "/data/local/tmp/readest-drive".into())) else { return };
        let changed = move |file: &std::ffi::OsStr| std::fs::metadata(file).and_then(|m| m.modified()).ok().filter(|_| phone);
        let mut done_with = changed(&file);
        cx.spawn_in(window, async move |this, cx| loop {
            cx.background_executor().timer(Duration::from_millis(20)).await;
            let now = changed(&file);
            if phone && now == done_with {
                continue;
            }
            done_with = now;
            let Ok(said) = std::fs::read_to_string(&file) else { continue };
            let _ = std::fs::remove_file(&file);
            #[cfg(feature = "profiler")]
            for line in said.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
                if crate::sweep::step(&this, line, cx).await.is_err() {
                    return;
                }
            }
            #[cfg(feature = "profiler")]
            crate::sweep::say("all done");
            #[cfg(not(feature = "profiler"))]
            let done = this.update_in(cx, |this, window, cx| {
                let at = Instant::now();
                for name in said.lines() {
                    this.drive(name.trim(), window, cx);
                }
                cx.notify();
                window.on_next_frame(move |_, _| eprintln!("{}: {:.1} ms", said.trim(), at.elapsed().as_secs_f64() * 1000.));
            });
            #[cfg(not(feature = "profiler"))]
            if done.is_err() {
                break;
            }
        }).detach();
    }

    pub fn drive(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let first: Vec<String> = lock(&self.library).books().take(1).map(|b| b.hash.clone()).collect();
        let book = first.first().cloned().unwrap_or_default();
        let keep = |this: &mut Self, keep: Keep, cx: &mut Context<Self>| {
            this.dialog = Some(Dialog::Keep(Box::new(keep)));
            this.begin_keep(cx);
        };
        // The book's menu is the sidebar's.
        if let Some(side) = self.on_side().filter(|_| name == "menu book") {
            return side.update(cx, |s, cx| {
                s.menu = Some(Menu::Book);
                cx.notify();
            });
        }
        let (name, more) = name.split_once(' ').unwrap_or((name, ""));
        match name {
            "close" => {
                (self.dialog, self.menu, self.sub) = (None, None, None);
                self.end_solo(cx);
            }
            // A book by its hash, or as `@PDF` the first there is of these.
            "open" => {
                let of = |kind: &str| lock(&self.library).books().find(|b| b.format == kind).map(|b| b.hash.clone());
                let hash = if more.is_empty() { Some(book) } else if let Some(kind) = more.strip_prefix('@') { of(kind) } else { Some(more.to_owned()) };
                if let Some(hash) = hash {
                    self.open_book(&hash, window, cx);
                }
            }
            // The player as if this part of a chapter were read, and which sentence; nothing is heard of it.
            #[cfg(feature = "profiler")]
            "heard" => if let Some(r) = &mut self.reader {
                use readest_core::reader::{Heard, Timer};
                let mut said = more.split(' ').map(|n| n.parse::<f32>().unwrap_or(0.)).chain(std::iter::repeat(0.));
                let (part, playing, line) = (said.next().unwrap_or(0.), said.next() == Some(1.), said.next().unwrap_or(0.) as usize);
                let lines = r.listening.heard.as_ref().map(|h| h.lines.clone()).unwrap_or_else(|| (0..40).map(|i| format!("This is sentence {i} of a chapter.")).collect::<Vec<_>>().into());
                let marked = |x: f32, y: usize, width: f32| readest_core::section::Rect { x, y: 47. + 28. * y as f32, width, height: 24. };
                r.listening.speaks(vec![marked(120., line * 2, 230.), marked(20., line * 2 + 1, 80. + 30. * (line % 5) as f32)], true, false);
                r.listening.hears(Some(Box::new(Heard { playing, waits: false, at: part * 300., all: 300., ready: (part * 300. + 40.).min(300.), lang: "en".into(), voice: "en-US-AriaNeural", timer: Timer::Off, seconds_left: None, repeat: 0, away: false, section: 3, sections: r.contents.last().map_or(1, |c| c.section + 1), lines, told: Default::default(), line, opens: true })));
                self.fetch_chapters(cx);
            },
            // Two who speak in the book, one of them edited.
            #[cfg(feature = "profiler")]
            "cast" => self.sample_cast(more == "one", window, cx),
            // Another book beside it.
            "beside" => self.read_beside(more, window, cx),
            "library" => self.leave_book(true, window, cx),
            "browse" => {
                self.show_web_sources(window, cx);
                if !more.is_empty() {
                    self.open_source(Some(more.to_owned()), window, cx);
                }
            }
            "about" => self.dialog = Some(Dialog::About),
            "update" => {
                self.update = crate::update::Update::Found(readest_core::updates::Release { version: "9.0.0".into(), notes: vec!["A change".into(), "Another, which is a good deal longer than the first and so takes more than one line of the box".into()], date: "2026-12-27".into(), page: "https://github.com/".into() });
                self.dialog = Some(Dialog::Update);
            }
            "novel" => self.ask_for_novel(window, cx),
            "transfers" => self.dialog = Some(Dialog::Transfers(0)),
            "stats" => self.open_stats(None, cx),
            "backup" => keep(self, Keep::Backup { state: State::Idle, restores: false, books: true, settings: true, keys: false }, cx),
            "cache" => keep(self, Keep::Cache { state: State::Idle, files: None, deleted: false, asks: false }, cx),
            "move" => keep(self, Keep::Move { state: State::Idle, size: None, to: None }, cx),
            "pin" => keep(self, Keep::Pin(Pin::new(PinFor::Set)), cx),
            "audio" => self.audio_books(if more.is_empty() { first } else { more.split(' ').map(str::to_owned).collect() }, window, cx),
            "audios" => self.dialog = Some(Dialog::AudioDownloads),
            "pick" => self.shelf.picked = Some(first.into_iter().collect()),
            "bookshelves" => self.open_bookshelves(cx),
            "catalogs" => self.show_catalogs(),
            "signin" => self.sign_in(window, cx),
            "sync" => self.show_sync(),
            "tags" => self.tag_books(first, cx),
            "groups" => self.group_books(first, window, cx),
            "status" => self.dialog = Some(Dialog::Status(first)),
            "delete" => self.dialog = Some(Dialog::Delete(first, crate::dialogs::Way::All)),
            "share" => self.share_book(&book, window, cx),
            "details" => self.show_details(&book, cx),
            "palette" => self.toggle_palette(window, cx),
            "export" => self.show_export(cx),
            "import" => self.dialog = Some(Dialog::Import),
            "folder" => self.choose_folder(cx),
            "paste" => self.paste_book(window, cx),
            "quote" => self.make_quote(cx),
            "clip" => self.open_link(more.into(), window, cx),
            "feed" => {
                self.ask_for_feed(window, cx);
                if !more.is_empty() {
                    self.subscribe_to(Some(more), cx);
                }
            }
            "rules" => self.show_rules(cx),
            "shortcuts" => self.dialog = Some(Dialog::Shortcuts),
            "drop" => {
                let all = lock(&self.library).books().map(|b| b.hash.clone()).take(2).collect();
                self.drop_books(all, cx);
            }
            "accept" => self.answer_drop(true, cx),
            "number" => self.ask(readest_core::reader::Ask::Number(more.parse().unwrap_or(1))),
            // The first table that is wider than the page, so far to the side.
            "slide" => if let Some(w) = self.reader.as_ref().and_then(|r| r.page.as_ref()?.wide.first()) {
                self.ask(readest_core::reader::Ask::Slide(w.section, w.which, (more.parse().unwrap_or(0.), 0.)));
            },
            "bars" => if let Some(r) = &mut self.reader { r.bars = !r.bars },
            "vocabulary" => self.show_vocabulary(window, cx),
            "speed" => self.speed_read(cx),
            "clear" => self.dialog = Some(Dialog::Clear(3)),
            #[cfg(feature = "profiler")]
            "xray" => match more {
                "" => self.sample_xray(cx),
                "tab" => self.show_notebook(crate::xray::TAB, cx),
                "chat" => self.show_notebook(crate::chat::TAB, cx),
                word => self.dock_xray(word.to_owned(), cx),
            },
            "web" => self.dialog = Some(Dialog::Web("https://example.com/".into())),
            "syncinfo" => self.show_sync_info(cx),
            "listen" => self.dialog = Some(Dialog::Listen(match more { "chapters" => View::Chapters, "voice" => View::Voice, "roles" => View::Roles, _ => View::Main })),
            "audiobook" => self.dialog = Some(Dialog::Audiobook(match more { "chapters" => crate::audiobook::Page::Chapters, "timer" => crate::audiobook::Page::Timer, _ => crate::audiobook::Page::Speed })),
            "pair" => self.show_pairing(cx),
            "leave" => drop(self.leave_player()),
            "contents" => self.show_tab(Tab::Contents, cx),
            "notes" => self.show_tab(Tab::Notes, cx),
            "bookmarks" => self.show_tab(Tab::Bookmarks, cx),
            "menu" => self.menu = [("import", Menu::Import(false)), ("view", Menu::View), ("app", Menu::App), ("page", Menu::Page), ("book", Menu::Book), ("more", Menu::More)].into_iter().find(|m| m.0 == more).map(|m| m.1),
            "settings" => {
                self.open_settings(cx);
                self.tab = TABS.iter().find(|t| t.2 == more).map_or(self.tab, |t| t.0);
                self.dialog = Some(Dialog::Settings(self.tab));
                self.sub = [("fonts", Sub::Fonts(false)), ("voices", Sub::Voices), ("dictionaries", Sub::Dictionaries(crate::lookup::Editing::No)), ("shortcuts", Sub::Shortcuts), ("toolbar", Sub::Toolbar), ("kosync", Sub::Kosync), ("readwise", Sub::Readwise), ("bookorbit", Sub::Home(readest_core::homes::Home::Orbit)), ("grimmory", Sub::Home(readest_core::homes::Home::Grimmory)), ("audiobookshelf", Sub::Shelves(None)), ("anilist", Sub::Tracker(readest_core::trackers::Tracker::AniList)), ("pagebound", Sub::Tracker(readest_core::trackers::Tracker::Pagebound)), ("hardcover", Sub::Tracker(readest_core::trackers::Tracker::Hardcover)), ("neodb", Sub::Tracker(readest_core::trackers::Tracker::NeoDb)), ("notion", Sub::Tracker(readest_core::trackers::Tracker::Notion)), ("catalogs", Sub::Catalogs), ("inbox", Sub::Inbox), ("nearby", Sub::Nearby), ("ais", Sub::Ais(crate::settings::AisFrom::Integrations)), ("webdav", Sub::Server(readest_core::folder::Kind::WebDav)), ("flow", Sub::Flow(None)), ("dropbox", Sub::Server(readest_core::folder::Kind::Dropbox)), ("googledrive", Sub::Server(readest_core::folder::Kind::GoogleDrive)), ("s3", Sub::Server(readest_core::folder::Kind::S3)), ("lens", Sub::Lens), ("translators", Sub::Translators), ("speakers", Sub::Speakers)].into_iter().find(|s| s.0 == more).map(|s| s.1);
                self.tab = match self.sub {
                    None => self.tab,
                    Some(Sub::Voices | Sub::Speakers) => SettingsTab::Voice,
                    Some(Sub::Dictionaries(_) | Sub::Translators | Sub::Lens) => SettingsTab::Language,
                    Some(Sub::Shortcuts | Sub::Toolbar) => SettingsTab::Behavior,
                    Some(Sub::Fonts(_)) => SettingsTab::Font,
                    Some(_) => SettingsTab::Integrations,
                };
                self.dialog = Some(Dialog::Settings(self.tab));
                if let Some(to @ (Sub::Kosync | Sub::Readwise | Sub::Inbox | Sub::Nearby | Sub::Flow(_) | Sub::Server(_) | Sub::Home(_) | Sub::Tracker(_) | Sub::Shelves(_))) = self.sub {
                    self.join(to, cx);
                }
            }
            // For a server of one's own with made-up accounts, named by a `server.json`.
            "as" => if let Some((email, password)) = more.split_once(' ') {
                self.sync.ask(readest_core::sync::Do::SignIn { email: email.into(), password: password.into() });
            },
            // Whether titles take the lines they are said to.
            "lines" => {
                let titles: Vec<String> = lock(&self.library).books().map(|b| b.title.clone()).collect();
                let (mut said, mut wrong) = (0, 0);
                for (title, (letters, width)) in titles.iter().flat_map(|t| [(12., 103.), (12., 164.), (16., 284.)].map(|by| (t, by))) {
                    let Some(lines) = self.lines_by_letters(title, letters, width, window) else { continue };
                    (said, wrong) = (said + 1, wrong + usize::from(lines != self.lines_shaped(title, letters, width, window)));
                }
                eprintln!("   lines: {wrong} of {said} wrong, {} not said", titles.len() * 3 - said);
            }
            // How long a text takes to be shaped, which other fonts than the screens' own may be needed for.
            "shape" => {
                let run = gpui::TextRun { len: more.len(), font: gpui::Font { weight: gpui::FontWeight(if self.slim { 400. } else { 600. }), ..gpui::font("Inter") }, color: self.theme.text, background_color: None, underline: None, strikethrough: None };
                let _ = window.text_system().shape_text(more.to_owned().into(), gpui::px(14.), &[run], None, None);
            }
            // Any setting, by the name it is saved under.
            "set" => if let Some((key, value)) = more.split_once(' ') {
                let value = serde_json::from_str(value).unwrap_or_else(|_| value.into());
                self.set(|s| {
                    let mut all = serde_json::to_value(&*s).unwrap_or_default();
                    all[key] = value;
                    match serde_json::from_value(all) { Ok(all) => *s = all, Err(e) => eprintln!("{key}: {e}") }
                });
            },
            _ => eprintln!("there is no {name}"),
        }
    }
}
