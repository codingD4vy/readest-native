//! Two devices and Readest's own server between them. Runs only with READEST_SERVER, a server.json
//! for a server with the user reader@example.com / local-test-1 (see README).
use readest_core::{
    bookshelves, ink::Dot, replica::CustomTheme,
    library::{self, Library, Shared, lock},
    pdf::{By, Pdf},
    opds::Catalog,
    proofread::Rule,
    reader::{self, Ask, Page, Tell},
    section::Image,
    stats::{Read, Speed},
    style::PageStyle,
    sync::{Do, News, Sync},
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

const ALICE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sample-alice.epub");
const PAPER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sample-paper.pdf");

struct Device {
    dir: PathBuf,
    library: Shared,
    sync: Sync,
    news: mpsc::Receiver<News>,
}

impl Device {
    fn new(name: &str, server: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("readest-sync-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(server, dir.join("server.json")).unwrap();
        Self::start(dir)
    }

    fn start(dir: PathBuf) -> Self {
        let library = Library::open(dir.clone()).unwrap().shared();
        let (tell, news) = mpsc::channel();
        let sync = Sync::start(library.clone(), move |n| drop(tell.send(n))).unwrap();
        Self { dir, library, sync, news }
    }

    /// As when the app is closed and opened again.
    fn restart(self) -> Self {
        self.sync.stop();
        let dir = self.dir.clone();
        drop(self);
        Self::start(dir)
    }

    fn until<T>(&self, what: &str, mut want: impl FnMut(News) -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            match self.news.recv_timeout(end.saturating_duration_since(Instant::now())) {
                Ok(News::Failed(e)) => panic!("waiting for {what}: {e}"),
                Ok(News::SignInFailed(e)) => panic!("waiting for {what}: {e}"),
                Ok(n) => if let Some(found) = want(n) { return found },
                Err(_) => panic!("waited in vain for {what}"),
            }
        }
    }

    fn synced(&self) {
        while self.news.try_recv().is_ok() {}
        self.sync.ask(Do::Library);
        self.until("a sync", |n| matches!(n, News::Synced(_)).then_some(()));
    }

    fn sign_in(&self) {
        self.sync.ask(Do::SignIn { email: "reader@example.com".into(), password: "local-test-1".into() });
        let account = self.until("the account", |n| if let News::Account(a) = n { a } else { None });
        assert_eq!((account.email.as_str(), account.name.as_deref()), ("reader@example.com", Some("Test Reader")));
        self.until("the first sync", |n| matches!(n, News::Synced(_)).then_some(()));
    }

    fn add(&self, path: &str) -> String {
        let book = library::copy_in(&self.dir, Path::new(path)).unwrap();
        let hash = book.hash.clone();
        lock(&self.library).add(book);
        hash
    }

    fn open(&self, hash: &str) -> Reading {
        self.open_at(hash, false)
    }

    fn open_at(&self, hash: &str, resume: bool) -> Reading {
        let (tell, told) = mpsc::channel();
        let (path, open) = {
            let mut library = lock(&self.library);
            let book = library.book(hash).unwrap().clone();
            (library.book_path(&book), library.open_book(hash).unwrap())
        };
        let style = PageStyle { width: 600.0, height: 800.0, scale: 1.0, paper: [255; 3], ink: [0; 3], link: [0, 0, 255], dark: false, settings: Default::default(), vertical: false, beside: false };
        let at = open.config().reading_time();
        let asks = reader::open(path, open, style, Arc::new, move |t| drop(tell.send(t)));
        self.sync.ask(if resume { Do::Resumed(hash.into(), asks.clone(), at) } else { Do::Opened(hash.into(), asks.clone()) });
        Reading { hash: hash.into(), asks, told, library: self.library.clone(), changed: self.sync.sender() }
    }
}

/// An open book, which tells the library and the sync what a UI would.
struct Reading {
    hash: String,
    asks: mpsc::Sender<Ask>,
    told: mpsc::Receiver<Tell<Arc<Image>>>,
    library: Shared,
    changed: mpsc::Sender<Do>,
}

impl Reading {
    #[track_caller]
    fn until<T>(&self, what: &str, mut want: impl FnMut(&Tell<Arc<Image>>) -> Option<T>) -> T {
        let end = Instant::now() + Duration::from_secs(30);
        loop {
            let Ok(told) = self.told.recv_timeout(end.saturating_duration_since(Instant::now())) else { panic!("waited in vain for {what}") };
            match &told {
                Tell::Failed(e) => panic!("{e}"),
                Tell::Moved(at, of, ..) => {
                    lock(&self.library).read(&self.hash, (*at, *of), false);
                    let _ = self.changed.send(Do::Changed);
                }
                _ => {}
            }
            if let Some(found) = want(&told) {
                return found;
            }
        }
    }

    #[track_caller]
    fn page(&self) -> Page<Arc<Image>> {
        self.until("a page", |t| if let Tell::Page(p) = t { Some((**p).clone()) } else { None })
    }

    /// The first page that is so.
    #[track_caller]
    fn page_with(&self, is: impl Fn(&Page<Arc<Image>>) -> bool) -> Page<Arc<Image>> {
        self.asks.send(Ask::Turn(0)).unwrap();
        self.until("such a page", |t| if let Tell::Page(p) = t && is(p) { Some((**p).clone()) } else { None })
    }

    /// Waits until everything asked before is done.
    #[track_caller]
    fn settle(&self) {
        self.asks.send(Ask::Deselect).unwrap();
        self.until("an answer", |t| matches!(t, Tell::Selection(None)).then_some(()));
    }

    #[track_caller]
    fn ask(&self, ask: Ask) -> Page<Arc<Image>> {
        // Highlighting is of what is selected, which settling would drop.
        if !matches!(ask, Ask::Highlight(..)) {
            self.settle();
        }
        self.asks.send(ask).unwrap();
        let page = self.page();
        self.settle();
        page
    }

    fn close(self) {
        let _ = self.changed.send(Do::Closed(self.hash.clone()));
        drop(self.asks);
        while self.told.recv().is_ok() {}
    }
}

fn eventually(what: &str, mut is: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(30);
    while !is() {
        assert!(Instant::now() < end, "waited in vain for {what}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn two_devices_keep_the_same_library() {
    let Ok(server) = std::env::var("READEST_SERVER") else { return eprintln!("skipped: no READEST_SERVER") };
    let a = Device::new("a", &server);
    let hash = a.add(ALICE);
    let paper = a.add(PAPER);
    a.sign_in();
    for hash in [&hash, &paper] {
        a.sync.ask(Do::Upload(hash.clone()));
        a.until("the upload", |n| matches!(n, News::Transfer { done: None, .. }).then_some(()));
        eventually("the row to be sent", || !lock(&a.library).book(hash).unwrap().needs_push());
    }

    // The other device gets the shelf, covers and all, and the files when asked for.
    let b = Device::new("b", &server);
    b.sign_in();
    eventually("the covers", || [&hash, &paper].iter().all(|h| lock(&b.library).cover_path(h).exists()));
    {
        let library = lock(&b.library);
        let (ours, theirs) = (lock(&a.library).book(&hash).unwrap().clone(), library.book(&hash).unwrap().clone());
        assert_eq!(library.books().count(), 2);
        assert_eq!((&theirs.title, &theirs.author, &theirs.meta_hash, &theirs.format), (&ours.title, &ours.author, &ours.meta_hash, &ours.format));
        assert_eq!((theirs.metadata, theirs.page_count, theirs.cover_hash), (ours.metadata, ours.page_count, ours.cover_hash));
        assert!(theirs.downloaded_at.is_none() && !library.book_path(library.book(&hash).unwrap()).exists());
    }
    for hash in [&hash, &paper] {
        b.sync.ask(Do::Download(hash.clone()));
        assert_eq!(&b.until("the download", |n| if let News::Downloaded(h) = n { Some(h) } else { None }), hash);
        let library = lock(&b.library);
        assert_eq!(&library::hash(&library.book_path(library.book(hash).unwrap())).unwrap(), hash);
    }

    // Read, highlight and bookmark on one; the other opens the book there, with them.
    let on_a = a.open(&hash);
    on_a.page();
    on_a.ask(Ask::Contents(5));
    let left = on_a.ask(Ask::Turn(1));
    on_a.asks.send(Ask::Press { at: (100.0, 60.0), by: By::Letters, on: false }).unwrap();
    on_a.asks.send(Ask::Pull(400.0, 60.0)).unwrap();
    on_a.ask(Ask::Highlight("underline".into(), "green".into(), "Hm!".into()));
    on_a.ask(Ask::Bookmark);
    on_a.close();
    eventually("the place to be sent", || !lock(&a.library).book(&hash).unwrap().unsynced);
    let on_b = b.open(&hash);
    on_b.until("the other device's place", |t| matches!(t, Tell::Synced).then_some(()));
    let there = on_b.page_with(|p| !p.highlights.is_empty() && p.bookmarked);
    assert_eq!((there.number, there.highlights.len(), there.bookmarked), (left.number, 1, true));
    let mark = there.highlights[0].clone();
    assert_eq!((mark.style.as_str(), mark.color.as_str(), mark.note.as_str()), ("underline", "green", "Hm!"));

    // Changed there and read on; back here, the note is changed and the bookmark gone.
    on_b.ask(Ask::Annotate(mark.id.clone(), "Oh.".into()));
    on_b.ask(Ask::Bookmark);
    let further = on_b.ask(Ask::Turn(3));
    on_b.close();
    eventually("that to be sent", || !lock(&b.library).book(&hash).unwrap().unsynced);
    // A device that gets the book only now knows the place before it is opened.
    let c = Device::new("c", &server);
    c.sign_in();
    eventually("the shelf", || lock(&c.library).book(&hash).is_some());
    c.sync.ask(Do::Download(hash.clone()));
    c.until("the download", |n| matches!(n, News::Downloaded(_)).then_some(()));
    assert_eq!(c.open(&hash).page().number, further.number);
    let on_a = a.open(&hash);
    assert_eq!(on_a.page().number, left.number);
    on_a.until("the place further on", |t| matches!(t, Tell::Synced).then_some(()));
    assert_eq!(on_a.page().number, further.number);
    let back = on_a.ask(Ask::Turn(-3));
    assert_eq!((back.number, back.highlights[0].note.as_str(), back.bookmarked), (left.number, "Oh.", false));
    // Turned back on purpose: it stays there, though the cloud knows of a place further on.
    a.sync.ask(Do::Book(hash.clone()));
    std::thread::sleep(Duration::from_secs(5));
    let mut moved = false;
    while let Ok(t) = on_a.told.try_recv() {
        moved |= matches!(t, Tell::Synced);
    }
    assert!(!moved);
    on_a.close();

    // A PDF's highlight, which has no CFI, is found again by its page and text.
    let on_a = a.open(&paper);
    let page = on_a.page();
    let (sheet, pdf) = (page.tiles[0].rect, Pdf::open(Path::new(PAPER)).unwrap());
    let text = pdf.text(0);
    let line = text.rects(&text.find("These guidelines include complete").unwrap())[0].placed(sheet.width / pdf.size(0).0, sheet.x, sheet.y);
    let y = line.y + line.height / 2.0;
    on_a.asks.send(Ask::Press { at: (line.x + 1.0, y), by: By::Letters, on: false }).unwrap();
    on_a.asks.send(Ask::Pull(line.x + line.width - 1.0, y)).unwrap();
    let marked = on_a.ask(Ask::Highlight("highlight".into(), "red".into(), String::new()));
    on_a.close();
    eventually("the PDF's highlight to be sent", || !lock(&a.library).book(&paper).unwrap().unsynced);
    let on_b = b.open(&paper);
    on_b.page();
    let found = on_b.until("the PDF's highlight", |t| if let Tell::Page(p) = t { p.highlights.first().cloned() } else { None });
    assert_eq!((found.color.as_str(), &found.text, found.rects), ("red", &marked.highlights[0].text, marked.highlights[0].rects.clone()));
    on_b.close();

    // Two draw on one page, neither knowing of the other: it is one drawing with what both drew. What one erases goes.
    let (on_a, on_b) = (a.open(&paper), b.open(&paper));
    let sheet = on_a.page().tiles[0].rect;
    on_b.page();
    let line = |y: f32| (0..10).map(|i| Dot::new((sheet.x + 60.0 + i as f32 * 20.0).into(), (sheet.y + y).into())).collect::<Vec<_>>();
    let strokes = |on: &Device| {
        let open = lock(&on.library).open_book(&paper).unwrap();
        let config = open.config();
        let ink = config.booknotes.iter().filter(|n| n.kind == "ink").collect::<Vec<_>>();
        assert!(ink.iter().all(|n| n.id == "ink-p0"));
        ink.iter().filter(|n| n.is_shown()).flat_map(|n| n.rest["ink"].as_array().unwrap()).count()
    };
    let draw = |on: &Reading, y: f32| { on.ask(Ask::Draw(line(y), false, "#1a1a1a".into(), 3.0)); let _ = on.changed.send(Do::Changed); };
    draw(&on_a, 100.0);
    draw(&on_b, 200.0);
    let both = |n: usize, what: &str| eventually(what, || {
        [&a, &b].iter().for_each(|d| d.sync.ask(Do::Book(paper.clone())));
        std::thread::sleep(Duration::from_millis(400));
        strokes(&a) == n && strokes(&b) == n
    });
    both(2, "what both drew");
    on_a.settle();
    on_a.page_with(|p| p.ink.len() == 2);
    draw(&on_b, 300.0);
    on_a.ask(Ask::Erase(line(100.0), 4.0));
    let _ = on_a.changed.send(Do::Changed);
    both(2, "one more, and one less");
    // The other's line is seen before it is erased.
    let low = |p: &Page<Arc<Image>>| p.ink.iter().any(|(_, at)| at.y + at.height > sheet.y + 290.0);
    on_a.page_with(low);
    on_a.ask(Ask::Erase(line(300.0), 4.0));
    on_b.ask(Ask::Erase(line(200.0), 4.0));
    [&on_a, &on_b].iter().for_each(|on| drop(on.changed.send(Do::Changed)));
    both(0, "nothing any more");
    on_a.close();
    on_b.close();

    // What was changed of a book's details goes to the others, with its new cover.
    {
        use readest_core::edits::{self, Cover};
        let ours = lock(&a.library).book(&hash).unwrap().clone();
        let mut meta = ours.metadata.as_ref().unwrap().as_object().unwrap().clone();
        edits::put(&mut meta, "title", "Another Title");
        let cover = std::fs::read(lock(&a.library).book_dir(&paper).join("cover.png")).unwrap();
        assert!(edits::save(&a.library, &hash, meta, vec!["Kept".into()], &Cover::New(cover), true));
        assert_eq!(lock(&a.library).book(&hash).unwrap().cover_hash, ours.cover_hash, "told before the cloud has it");
        a.sync.ask(Do::Cover(hash.clone()));
        eventually("the cover to be sent", || lock(&a.library).book(&hash).unwrap().cover_hash != ours.cover_hash);
        b.sync.ask(Do::Library);
        eventually("the new title", || lock(&b.library).book(&hash).unwrap().title == "Another Title");
        let (here, there) = (lock(&a.library).book(&hash).unwrap().clone(), lock(&b.library).book(&hash).unwrap().clone());
        assert_eq!((there.tags, there.cover_hash), (here.tags.clone(), here.cover_hash.clone()));
        assert_eq!(there.metadata.unwrap()["original"]["title"], ours.title.as_str());
        // A link for someone else, until it is taken back.
        let share = a.sync.cloud.share(&here, 1, Some("epubcfi(/6/4!/4)")).unwrap();
        assert!(share.url.ends_with(&share.token) && !share.expires_at.is_empty());
        a.sync.cloud.unshare(&share).unwrap();
    }

    // Without a connection nothing is lost: it goes once there is one.
    let online = std::fs::read(b.dir.join("server.json")).unwrap();
    std::fs::write(b.dir.join("server.json"), r#"{"api":"http://127.0.0.1:1/api","auth":["http://127.0.0.1:1"],"key":"x"}"#).unwrap();
    let b = b.restart();
    let on_b = b.open(&hash);
    on_b.page();
    let last = on_b.ask(Ask::Contents(12));
    on_b.close();
    assert!(lock(&b.library).book(&hash).unwrap().unsynced && b.sync.cloud.account().is_some());
    std::fs::write(b.dir.join("server.json"), online).unwrap();
    let b = b.restart();
    b.until("the sync at the start", |n| matches!(n, News::Synced(_)).then_some(()));
    assert!(!lock(&b.library).book(&hash).unwrap().unsynced);
    a.synced();
    assert_eq!(lock(&a.library).book(&hash).unwrap().progress.unwrap().0, last.number as f64);

    // Shelves and themes made on one are on the other, and changes to different things of them meet.
    let mut id = String::new();
    let mut theme: CustomTheme = serde_json::from_value(serde_json::json!({ "name": CustomTheme::name("Mine"), "label": "Mine",
        "colors": { "light": { "fg": "#111111", "bg": "#fafafa", "primary": "#0000ff" }, "dark": { "fg": "#eeeeee", "bg": "#0a0a0a", "primary": "#00ffff" } } })).unwrap();
    lock(&a.library).set(|s| {
        id = bookshelves::add(s);
        s.replicas.set_theme(&theme, true);
    });
    a.sync.ask(Do::Changed);
    let all_sent = |d: &Device| lock(&d.library).settings().replicas.rows.values().all(|r| !r.unsent && !r.user_id.is_empty());
    eventually("the shelf to be sent", || all_sent(&a));
    b.synced();
    let shelves = |d: &Device| bookshelves::shelves(lock(&d.library).settings());
    assert!(shelves(&b) == shelves(&a) && shelves(&b)[1].definition.id == id);
    assert_eq!(lock(&b.library).settings().replicas.themes(), [theme.clone()]);
    let mut renamed = shelves(&b)[1].definition.clone();
    renamed.name = "Renamed".into();
    lock(&b.library).set(|s| bookshelves::save(&mut s.replicas, &renamed, false));
    lock(&a.library).set(|s| bookshelves::put(s, &id, 0));
    theme.colors.light.bg = "#ffffff".into();
    lock(&a.library).set(|s| s.replicas.set_theme(&theme, true));
    for d in [&a, &b] {
        d.sync.ask(Do::Changed);
        eventually("the changes to be sent", || all_sent(d));
    }
    for d in [&a, &b] {
        d.synced();
        assert_eq!(shelves(d)[0].definition, renamed);
        assert_eq!(lock(&d.library).settings().replicas.themes(), [theme.clone()]);
    }
    lock(&b.library).set(|s| bookshelves::delete(&mut s.replicas, &id));
    b.sync.ask(Do::Changed);
    eventually("the deletion to be sent", || all_sent(&b));
    a.synced();
    assert_eq!(shelves(&a).len(), 5);

    // Words replaced in every book go with the settings, those of one book with its place; changes on both meet.
    let rule = |scope: &str, pattern: &str| Rule { scope: scope.into(), pattern: pattern.into(), replacement: "x".into(), ..Default::default() };
    let kept: Vec<_> = [&a, &b].map(|d| lock(&d.library).open_book(&hash).unwrap()).into();
    let rules = |d: &Device| lock(&d.library).rules(&hash).into_iter().map(|r| (r.pattern, r.enabled)).collect::<Vec<_>>();
    let id = |d: &Device, pattern: &str| lock(&d.library).rules(&hash).into_iter().find(|r| r.pattern == pattern).unwrap().id;
    let send = |d: &Device| {
        d.sync.ask(Do::Changed);
        eventually("the rules to be sent", || all_sent(d) && !lock(&d.library).book(&hash).unwrap().unsynced);
    };
    let get = |d: &Device| {
        d.synced();
        d.sync.ask(Do::Opened(hash.clone(), mpsc::channel().0));
        d.sync.ask(Do::Closed(hash.clone()));
        d.synced();
    };
    lock(&a.library).add_rule(&hash, rule("library", "everywhere"));
    lock(&a.library).add_rule(&hash, rule("book", "here"));
    lock(&a.library).set(|s| s.custom_highlight_colors = [("red".to_owned(), "#ff0000".to_owned())].into());
    send(&a);
    get(&b);
    assert_eq!(rules(&b), [("everywhere".into(), true), ("here".into(), true)]);
    assert_eq!(lock(&b.library).settings().custom_highlight_colors["red"], "#ff0000");
    let (everywhere, here) = (id(&b, "everywhere"), id(&b, "here"));
    lock(&b.library).change_rule(&hash, &everywhere, |r| r.enabled = false);
    lock(&b.library).change_rule(&hash, &here, |r| r.deleted_at = Some(library::now()));
    lock(&a.library).add_rule(&hash, rule("book", "there"));
    for d in [&b, &a] {
        send(d);
    }
    for d in [&a, &b] {
        get(d);
        assert_eq!(rules(d), [("everywhere".into(), false), ("there".into(), true)]);
    }
    drop(kept);

    // Words that were looked up on both: their sentences meet, and what was changed last is its state.
    use readest_core::vocabulary::{Occurrence, State};
    let words = |d: &Device| lock(&d.library).words.clone();
    let look_up = |d: &Device, word: &str, sentence: &str| {
        let of = Occurrence::new(sentence.into(), lock(&d.library).book(&hash), Some("epubcfi(/6/4!/4)".into()));
        lock(&words(d)).record(word, "en", of);
        lock(&d.library).save_words();
    };
    let sent = |d: &Device| {
        d.sync.ask(Do::Changed);
        eventually("the words to be sent", || lock(&words(d)).to_push().is_empty());
    };
    look_up(&a, "Rabbit", "A White Rabbit ran close by her.");
    lock(&words(&a)).edit("rabbit", "en", |e| (e.state, e.hint) = (State::Learning, Some("lapin".into())));
    sent(&a);
    look_up(&b, "rabbit", "The Rabbit actually took a watch out.");
    look_up(&b, "watch", "The Rabbit actually took a watch out.");
    sent(&b);
    for d in [&a, &b] {
        d.synced();
        let words = words(d);
        let mut words = lock(&words);
        let rabbit = &words.all()["en:rabbit"];
        assert_eq!((rabbit.state, rabbit.hint.as_deref(), rabbit.occurrences.len(), rabbit.occurrences[0].book_title.as_deref()), (State::Learning, Some("lapin"), 2, Some("Another Title")));
        assert!(words.all().contains_key("en:watch") && words.cursor.is_some());
    }
    lock(&words(&a)).remove("en:watch");
    sent(&a);
    b.synced();
    assert!(!lock(&words(&b)).all()["en:watch"].is_here());

    // Fonts, backgrounds, dictionaries and catalogs, with their files; and sign-ins by a passphrase.
    let files = a.dir.join("own");
    std::fs::create_dir_all(&files).unwrap();
    let put = |name: &str, bytes: &[u8]| { let path = files.join(name); std::fs::write(&path, bytes).unwrap(); path };
    let font = put("Own.woff2", &std::fs::read(concat!(env!("CARGO_MANIFEST_DIR"), "/../core/fonts/Bitter.ttf")).unwrap());
    let picture = files.join("Own.png");
    image::RgbImage::from_pixel(8, 8, image::Rgb([9, 9, 9])).save(&picture).unwrap();
    let words = [put("own.index", b"word\tA\tF\n"), put("own.dict", b"a word")];
    let made = readest_core::dictionary::import(&words, &a.dir.join("Dictionaries")).unwrap().0.remove(0);
    let word = made.id.clone();
    {
        let mut library = lock(&a.library);
        library.add_font(&font).unwrap();
        library.add_texture(&picture).unwrap();
        library.set(|s| {
            s.dictionary_settings.provider_order.insert(0, word.clone());
            s.dictionary_settings.provider_enabled.insert(word.clone(), true);
            s.custom_dictionaries.push(made);
            s.opds_catalogs.push(Catalog { id: "own".into(), name: "Own".into(), url: "http://127.0.0.1:1/opds".into(), username: Some("someone".into()), password: Some("throwaway".into()), ..Default::default() });
            s.sync_categories.insert("credentials".into(), true);
        });
    }
    lock(&b.library).set(|s| { s.sync_categories.insert("credentials".into(), true); });
    a.sync.ask(Do::Unlock("only for this test".into()));
    a.until("the passphrase to be taken", |n| matches!(n, News::Keys { here: true, .. }).then_some(()));
    a.synced();
    let manifests = |d: &Device, n: usize| all_sent(d) && lock(&d.library).settings().replicas.rows.values().filter(|r| r.manifest_jsonb.is_some()).count() == n;
    eventually("the files to go up", || manifests(&a, 3));
    b.synced();
    eventually("the files that come by themselves", || {
        let library = lock(&b.library);
        let s = library.settings();
        s.custom_textures.iter().any(|t| !t.unavailable) && s.custom_dictionaries.iter().any(|d| !d.unavailable)
    });
    let family = {
        let library = lock(&b.library);
        let s = library.settings();
        assert_eq!(std::fs::read(b.dir.join("Images").join(&s.custom_textures[0].path)).unwrap(), std::fs::read(&picture).unwrap());
        assert_eq!((&*s.dictionary_settings.provider_order[0], &*s.custom_dictionaries[0].id), (&*word, &*word));
        assert!(readest_core::dictionary::open(&word, &s.custom_dictionaries, &b.dir.join("Dictionaries")).is_ok());
        assert!(s.custom_fonts[0].unavailable && s.opds_catalogs[0].name == "Own" && s.opds_catalogs[0].password.is_none());
        format!("font/{}", s.custom_fonts[0].content_id)
    };
    b.sync.ask(Do::Download(family));
    eventually("the font", || !lock(&b.library).settings().custom_fonts[0].unavailable);
    b.sync.ask(Do::Unlock("not the one".into()));
    b.until("the wrong passphrase to be refused", |n| matches!(n, News::WrongKeys(_)).then_some(()));
    b.sync.ask(Do::Unlock("only for this test".into()));
    eventually("the sign-in", || lock(&b.library).settings().opds_catalogs[0].password.as_deref() == Some("throwaway"));
    // Deleted there, gone here; imported again, there again.
    lock(&b.library).remove_fonts(|_| true);
    lock(&b.library).set(|s| s.opds_catalogs.clear());
    b.sync.ask(Do::Changed);
    eventually("the deletions to be sent", || all_sent(&b));
    a.synced();
    assert!(lock(&a.library).settings().custom_fonts.is_empty() && lock(&a.library).settings().opds_catalogs.is_empty());
    lock(&a.library).add_font(&font).unwrap();
    a.sync.ask(Do::Changed);
    eventually("the font to go up again", || all_sent(&a) && lock(&a.library).settings().replicas.rows.values().all(|r| !r.files_changed));
    b.synced();
    let family = format!("font/{}", lock(&b.library).settings().custom_fonts[0].content_id);
    b.sync.ask(Do::Download(family));
    eventually("the font once more", || !lock(&b.library).settings().custom_fonts[0].unavailable);

    // What was read on one is in the statistics of the other; deleted there, it is gone from the first.
    let totals = |d: &Device| {
        let stats = lock(&d.library).stats.clone();
        lock(&stats).totals().into_iter().filter(|t| t.hash == "f".repeat(32)).collect::<Vec<_>>()
    };
    let speed = Speed { lang: "en".into(), unit: "words".into(), count: 200, duration_ms: 60_000, start_time_ms: 1_790_000_000_000 };
    let read = |page, start| Read { page, start, duration: 60, pages: 9, speed: vec![speed.clone()] };
    let stats = lock(&a.library).stats.clone();
    lock(&stats).record(&"f".repeat(32), "Read elsewhere", "Ann", vec![read(1, 1_790_000_000), read(2, 1_790_000_060)]).unwrap();
    a.synced();
    b.synced();
    let there = totals(&b);
    assert_eq!(there.iter().map(|t| (&*t.title, t.seconds, t.pages)).collect::<Vec<_>>(), [("Read elsewhere", 120, 2)]);
    assert!(lock(&lock(&b.library).stats.clone()).tongues().iter().any(|t| t.lang == "en"));
    b.sync.ask(Do::Forget(there, None));
    eventually("the statistics are gone there", || totals(&b).is_empty());
    a.synced();
    assert!(totals(&a).is_empty());

    // Deleted on one, it is gone from the other, and its file from the cloud.
    lock(&a.library).delete(&paper).unwrap();
    a.sync.ask(Do::Remove(paper.clone()));
    eventually("the deletion to be sent", || !lock(&a.library).book(&paper).unwrap().needs_push());
    b.synced();
    assert_eq!(lock(&b.library).books().count(), 1);

    // Purged on one, its notes are gone where the other opens it again.
    let shown = |d: &Device| lock(&d.library).open_book(&hash).unwrap().config().booknotes.iter().filter(|n| n.is_shown()).count();
    assert!(shown(&b) > 0);
    a.sync.ask(Do::Purge(hash.clone()));
    eventually("the purge to be sent", || !lock(&a.library).book_dir(&hash).exists() && !lock(&a.library).book(&hash).unwrap().needs_push());
    b.synced();
    assert_eq!(lock(&b.library).books().count(), 0);
    b.add(ALICE);
    let on_b = b.open(&hash);
    on_b.page();
    eventually("the notes to go", || shown(&b) == 0);
    on_b.close();

    a.sync.ask(Do::SignOut);
    a.until("the end of the account", |n| matches!(n, News::Account(None)).then_some(()));
    assert!(!a.dir.join("account.json").exists());
    for d in [a, b] {
        let dir = d.dir.clone();
        drop(d);
        let _ = std::fs::remove_dir_all(dir);
    }
}

/// A phone may be offline at task recreation. The next library sync must retry
/// even when there's nothing waiting to upload. A pending view update must
/// carry the cloud location, including when that location is further back.
#[test]
fn interrupted_session_fetches_the_cloud_before_sending_settings() {
    use serde_json::{Value, json};
    use std::{io::{BufRead, BufReader, Read, Write}, net::{TcpListener, TcpStream}};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let dir = std::env::temp_dir().join(format!("readest-resume-{}", uuid::Uuid::new_v4()));
    let mut library = Library::open(dir.clone()).unwrap();
    library.set(|s| {
        s.sync_books = false;
        s.sync_stats = false;
        s.sync_categories.insert("vocabulary".into(), false);
    });
    let book = library::copy_in(&dir, Path::new(PAPER)).unwrap();
    let hash = book.hash.clone();
    library.add(book);
    library.update(&hash, |b| b.unsynced = false);
    let book = library.open_book(&hash).unwrap();
    {
        let mut c = book.config();
        c.location = Some(reader::page_cfi(1));
        c.progress = Some((2., 2.));
        c.updated_at = 100;
        c.sync.saw(100);
    }
    book.save().unwrap();
    drop(book);
    drop(library);
    std::fs::write(dir.join("server.json"), json!({"api":format!("http://{addr}"), "auth":[], "key":"local"}).to_string()).unwrap();
    std::fs::write(dir.join("account.json"), json!({"id":"test", "accessToken":"local", "expiresAt":9_000_000_000u64}).to_string()).unwrap();
    let (get, got) = mpsc::channel();
    let (post, posted) = mpsc::channel();
    let remote = json!({"configs":[{"book_hash":hash, "updated_at":200, "location":reader::page_cfi(0), "progress":[1,2]}]});
    let service = std::thread::spawn(move || {
        let mut offline = true;
        for stream in listener.incoming().flatten() {
            let mut stream = BufReader::new(stream);
            let mut request = String::new();
            if stream.read_line(&mut request).unwrap() == 0 { break; }
            let mut size = 0;
            loop {
                let mut line = String::new();
                stream.read_line(&mut line).unwrap();
                if line.trim().is_empty() { break; }
                if let Some(v) = line.to_lowercase().strip_prefix("content-length:") { size = v.trim().parse().unwrap(); }
            }
            let mut body = vec![0; size];
            stream.read_exact(&mut body).unwrap();
            let (status, reply) = if request.contains("type=configs") {
                get.send(()).unwrap();
                if std::mem::take(&mut offline) { (503, String::new()) } else { (200, remote.to_string()) }
            } else {
                let data: Value = serde_json::from_slice(&body).unwrap_or_default();
                if let Some(row) = data["configs"].get(0) { post.send(row.clone()).unwrap(); }
                (200, "{}".to_owned())
            };
            write!(stream.get_mut(), "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}", reply.len()).unwrap();
        }
    });
    let device = Device::start(dir.clone());
    device.synced();
    let open = lock(&device.library).open_book(&hash).unwrap();
    let reader = device.open_at(&hash, true);
    assert_eq!(reader.page().number, 2);
    got.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(!open.config().position_to_push());
    assert!(posted.try_recv().is_err());
    // A changed setting can have a later row time than the remote turn.
    {
        let mut c = open.config();
        c.sync.turned_at = Some(c.updated_at);
        c.updated_at = 300;
        c.sync.view = true;
    }
    device.synced();
    got.recv_timeout(Duration::from_secs(5)).unwrap();
    reader.until("a newer position earlier in the PDF", |t| matches!(t, Tell::Synced).then_some(()));
    assert_eq!(reader.page().number, 1);
    let sent = posted.recv_timeout(Duration::from_secs(5)).unwrap();
    assert_eq!(sent["location"], reader::page_cfi(0));
    assert_eq!(sent["progress"], json!([1., 2.]));
    assert_eq!(open.config().reading_time(), 200);
    assert!(!open.config().position_to_push());
    // A real page turn beats a delayed notification about the older restore.
    assert_eq!(reader.ask(Ask::Turn(1)).number, 2);
    reader.asks.send(Ask::RestoreSynced(200)).unwrap();
    reader.asks.send(Ask::Deselect).unwrap();
    reader.until("the delayed notification to be ignored", |t| {
        assert!(!matches!(t, Tell::Synced));
        matches!(t, Tell::Selection(None)).then_some(())
    });
    assert_eq!(open.config().location.as_deref(), Some(reader::page_cfi(1).as_str()));
    reader.close();
    device.synced();
    while got.try_recv().is_ok() {}
    while posted.try_recv().is_ok() {}
    // Turning off progress sync also covers the interrupted-session check.
    lock(&device.library).set(|s| { s.sync_categories.insert("progress".into(), false); });
    let local = device.open_at(&hash, true);
    assert_eq!(local.page().number, 2);
    local.close();
    device.sync.stop();
    assert!(got.try_recv().is_err() && posted.try_recv().is_err());
    drop(device);
    drop(TcpStream::connect(addr).unwrap());
    service.join().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}
