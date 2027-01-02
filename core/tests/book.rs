//! Against a book highlighted in Readest: the same places must come out.
use readest_core::{
    cfi,
    epub::Book,
    ink::Dot,
    keep,
    library::{self, Config, Library, Note, Settings, lock},
    pdf::{self, By, Pdf},
    reader::{self, Aloud, Ask, Heard, Page, Spot, Tell, Timer, Voicing},
    search,
    section::{Image, Link, Noted, Rect, Section},
    speech::{Pace, Said, Trouble, Word},
    style::PageStyle,
};
use serde_json::{Value, json};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::{AtomicUsize, Ordering}, mpsc},
    time::Duration,
};

const ALICE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sample-alice.epub");
const PAPER: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sample-paper.pdf");

fn style() -> PageStyle {
    PageStyle { width: 600.0, height: 800.0, scale: 1.0, paper: [255; 3], ink: [23; 3], link: [0, 0, 255], dark: false, settings: Settings::default(), vertical: false, beside: false }
}

fn alice() -> (Arc<Book>, impl Fn(usize) -> Section) {
    let book = Arc::new(Book::open(Path::new(ALICE)).unwrap());
    let (b, fonts) = (book.clone(), readest_core::fonts::of(&Settings::default()));
    (book, move |i| Section::load(&b, i, &style(), &fonts).unwrap())
}

fn squash(s: &str) -> String {
    s.split_whitespace().collect()
}

#[test]
fn places_are_the_ones_readest_finds_and_writes() {
    // Made by data/alice-cfis.mjs with foliate-js, the code Readest uses.
    let (_, load) = alice();
    let cases: Value = serde_json::from_slice(include_bytes!("data/alice-cfis.json")).unwrap();
    let mut section = load(0);
    for case in cases.as_array().unwrap() {
        let (cfi, text) = (case["cfi"].as_str().unwrap(), case["text"].as_str().unwrap());
        let index = cfi::section(cfi).unwrap();
        assert_eq!(index as u64, case["section"].as_u64().unwrap());
        if section.index != index {
            section = load(index);
        }
        let Some((start, end)) = section.find(cfi) else {
            assert_eq!(text, "", "{cfi}"); // in a translation this copy hasn't
            continue;
        };
        assert_eq!(squash(&section.text_of(start, end)), text, "{cfi}");
        if case["made"].is_boolean() {
            assert_eq!(section.cfi(start, end).unwrap(), cfi);
        }
        if !text.is_empty() {
            let tile = section.tile_of_place(start).unwrap();
            assert!(!section.rects(tile, start, end).is_empty(), "{cfi} shows on tile {tile}");
        }
    }
}

#[test]
fn places_compare_as_in_readest() {
    use std::cmp::Ordering::*;
    for (a, b, order) in [
        ("epubcfi(/6/4!/4/2/1:5)", "epubcfi(/6/4!/4/2/1:9)", Less),
        ("epubcfi(/6/4!/4/10/1:5)", "epubcfi(/6/4!/4/2/1:9)", Greater),
        ("epubcfi(/6/4[a]!/4/2)", "epubcfi(/6/4[b]!/4/2)", Equal),
        ("epubcfi(/6/8!/4/2)", "epubcfi(/6/10!/4)", Less),
        ("epubcfi(/6/4!/4/2,/1:0,/3:4)", "epubcfi(/6/4!/4/2/1:0)", Greater),
        ("epubcfi(/6/4!/4,/2/1:0,/4/1:4)", "epubcfi(/6/4!/4/2/1:1)", Less),
    ] {
        assert_eq!((cfi::compare(a, b), cfi::compare(b, a)), (order, order.reverse()), "{a} {b}");
    }
    assert_eq!(cfi::start("epubcfi(/6/4!/4/2,/1:3,/3:4)"), "epubcfi(/6/4!/4/2/1:3)");
}

#[test]
fn a_book_is_known_by_the_hashes_readest_gives_it() {
    assert_eq!(library::hash(Path::new(ALICE)).unwrap(), "32bb20d7452627491831bb64a8d0dd94");
    let id = |scheme: Option<&str>, value: &str| readest_core::epub::Identifier { scheme: scheme.map(Into::into), value: value.into() };
    // From Readest's utils/book.ts: "Title|A,B|1234", and with a file name for a PDF.
    let authors = ["A".to_owned(), "B".to_owned()];
    let known = library::meta_hash("Title", &authors, &[id(None, "urn:isbn:1234"), id(Some("x"), "y")], None);
    assert_eq!(known, library::meta_hash("Title", &authors, &[id(Some("ISBN"), "1234")], None));
    assert_ne!(known, library::meta_hash("Title", &authors, &[id(Some("ISBN"), "1234")], Some("file")));
    let hash = |path: &Path| {
        let m = Book::open(path).unwrap().metadata;
        library::meta_hash(&m.title, &m.authors, &m.identifiers, None)
    };
    // Made by Readest's own getMetadataHash.
    assert_eq!(hash(Path::new(ALICE)), "205ace800743c689396a675894733999");
    // With READEST_FIXTURES (its test books) and READEST_ORACLE (what it says of them), all of those.
    let (Ok(books), Ok(oracle)) = (std::env::var("READEST_FIXTURES"), std::env::var("READEST_ORACLE")) else { return };
    let oracle: Value = serde_json::from_slice(&std::fs::read(oracle).unwrap()).unwrap();
    for (name, says) in oracle.as_object().unwrap() {
        let path = Path::new(&books).join(name);
        let book = Book::open(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let ours = json!({ "metaHash": hash(&path), "author": book.author, "pages": book.locations(), "sections": book.spine.len() });
        assert_eq!(&ours, says, "{name}");
    }
}

#[test]
fn every_tile_reopens_where_it_was_left() {
    let (book, load) = alice();
    for i in 0..book.spine.len() {
        let mut section = load(i);
        for tile in 0..section.tiles() {
            if let Some(cfi) = section.first_on(tile, 0.0).and_then(|p| section.cfi_of(p)) {
                let (place, _) = section.find(&cfi).unwrap();
                assert_eq!(section.tile_of_place(place), Some(tile), "section {i}, {cfi}");
            }
        }
    }
}

#[test]
fn a_point_on_text_gives_the_word_painted_there() {
    let (_, load) = alice();
    let mut section = load(4);
    let (start, end) = section.word_at(1, 100.0, 60.0).unwrap();
    let word = section.text_of(start, end);
    let rects = section.rects(1, start, end);
    // Hyphens put in words to cut lines at are not in their text.
    assert!(!word.is_empty() && !word.contains('\u{ad}') && !rects.is_empty(), "{word}: {rects:?}");
    assert!(rects.iter().any(|r| r.contains(100.0, 60.0)), "{rects:?}");
}

#[test]
fn a_book_that_paints_its_own_page_keeps_it() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sample-table-layout.epub");
    let book = Arc::new(Book::open(Path::new(path)).unwrap());
    let page = Section::load(&book, 1, &style(), &readest_core::fonts::of(&Settings::default())).unwrap().paint(0);
    // White text on a black page.
    assert!(page.opaque && page.pixels[..4] == [0, 0, 0, 255] && page.pixels.chunks(4).any(|p| p[0] > 200), "{:?}", &page.pixels[..4]);
}

#[test]
fn contents_lead_to_chapters_and_page_numbers_are_readests() {
    let (book, _) = alice();
    let chapter = book.toc.iter().find(|t| t.label.contains("Pool of Tears")).unwrap();
    assert_eq!(chapter.section, 4);
    assert!(book.progress(4, 0.5) > book.progress(4, 0.0) && book.progress(15, 1.0) == 1.0);
    // As its nightly shows them.
    assert_eq!(book.locations(), 112);
    let numbers: Vec<_> = book.toc.iter().take(8).map(|t| book.location(t.section, 0.0)).collect();
    assert_eq!(numbers, [1, 1, 3, 11, 19, 26, 37, 46]);
    let m = &book.metadata;
    assert_eq!((m.authors.join(","), m.publisher.as_str(), m.languages.join(",")), ("Lewis Carroll".into(), "Feedbooks", "en".into()));
}

fn library() -> (PathBuf, Library) {
    static N: AtomicUsize = AtomicUsize::new(0);
    let name = format!("readest-native-{}-{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed));
    let dir = std::env::temp_dir().join(name);
    let _ = std::fs::remove_dir_all(&dir);
    (dir.clone(), Library::open(dir).unwrap())
}

#[test]
fn the_library_keeps_books_and_never_writes_over_a_damaged_file() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    shelf.add(library::copy_in(&dir, Path::new(ALICE)).unwrap());
    shelf.add(library::copy_in(&dir, Path::new(PAPER)).unwrap());
    shelf.read(&hash, (28.0, 112.0), false);
    shelf.set(|s| s.default_font_size = 20.0);
    drop(shelf);

    let shelf = Library::open(dir.clone()).unwrap();
    let book = shelf.book(&hash).unwrap();
    assert_eq!((shelf.books().count(), book.author.as_str(), book.fraction(), book.format.as_str()), (2, "Lewis Carroll", Some(0.25), "EPUB"));
    assert_eq!((shelf.settings().default_font_size, shelf.settings().line_height), (20.0, 1.4));
    let paper = shelf.books().find(|b| b.format == "PDF").unwrap();
    assert_eq!((paper.title.as_str(), paper.page_count), ("sample-paper", Some(2.0)));
    assert!(shelf.cover_path(&hash).exists() && shelf.cover_path(&paper.hash).exists() && shelf.book_path(paper).exists());
    drop(shelf);

    std::fs::write(dir.join("library.json"), "{").unwrap();
    assert!(Library::open(dir.clone()).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_book_that_is_read_where_it_is_stays_there() {
    let (dir, mut shelf) = library();
    let own = dir.with_file_name(format!("{}-own", dir.file_name().unwrap().to_string_lossy()));
    std::fs::create_dir_all(own.join("New")).unwrap();
    let file = own.join("New/alice.epub");
    std::fs::copy(ALICE, &file).unwrap();
    let watched = own.to_string_lossy().into_owned();
    shelf.set(|s| {
        s.read_in_place(&watched, true);
        s.watch(&watched, true, false, None);
    });
    let shelf = shelf.shared();
    let news = || readest_core::folders::news(&shelf, &Default::default());
    let found = news();
    assert!(found.len() == 1 && found[0].in_place && found[0].group.as_ref().unwrap().as_ref().unwrap().ends_with("-own/New"));
    let book = library::take_in(&dir, &found[0].path, true).unwrap();
    let hash = book.hash.clone();
    lock(&shelf).add(book);
    assert!(news().is_empty(), "it is known now");
    assert!({ let l = lock(&shelf); l.book_path(l.book(&hash).unwrap()) } == file && lock(&shelf).cover_path(&hash).exists());
    lock(&shelf).delete(&hash).unwrap();
    assert!(file.exists() && news().is_empty(), "nor does it come back by itself");
    lock(&shelf).purge(&hash).unwrap();
    assert!(file.exists());
    // Copied after all, that is what is read, and what can be deleted.
    lock(&shelf).add(library::copy_in(&dir, &file).unwrap());
    let copy = { let l = lock(&shelf); l.book_path(l.book(&hash).unwrap()) };
    assert!(copy.starts_with(&dir) && copy.exists() && news().is_empty());
    lock(&shelf).delete(&hash).unwrap();
    assert!(!copy.exists() && file.exists());
    std::fs::remove_dir_all(own).unwrap();
}

#[test]
fn a_library_of_the_first_version_is_taken_over() {
    let (dir, shelf) = library();
    drop(shelf);
    let hash = library::copy_in(&dir, Path::new(ALICE)).unwrap().hash;
    let old = json!({ "books": [{ "hash": hash, "title": "Alice", "author": "L. C.", "updatedAt": 5, "progress": 0.5 }], "settings": { "fontSize": 21.0 } });
    std::fs::write(dir.join("library.json"), old.to_string()).unwrap();
    let notes = json!({ "location": "epubcfi(/6/10!/4/2/1:0)", "highlights": [{ "cfi": "epubcfi(/6/10!/4,/2/1:0,/2/1:5)", "text": "Hello", "color": "green", "createdAt": 3 }] });
    std::fs::write(dir.join("Books").join(&hash).join("notes.json"), notes.to_string()).unwrap();
    for _ in 0..2 {
        let mut shelf = Library::open(dir.clone()).unwrap();
        let book = shelf.book(&hash).unwrap();
        assert_eq!((book.title.as_str(), book.progress, shelf.settings().default_font_size), ("Alice", Some((56.0, 112.0)), 21.0));
        let open = shelf.open_book(&hash).unwrap();
        let config = open.config();
        assert_eq!((config.location.as_deref(), config.booknotes.len()), (Some("epubcfi(/6/10!/4/2/1:0)"), 1));
        assert_eq!((config.booknotes[0].color.as_deref(), config.booknotes[0].created_at), (Some("green"), 3));
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn what_two_devices_did_becomes_one() {
    let (dir, mut shelf) = library();
    let cloud = |changes: Value| -> library::Book {
        let mut row = json!({ "hash": "a", "format": "EPUB", "title": "T", "author": "A", "createdAt": 1, "updatedAt": 100, "uploadedAt": 50 });
        row.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
        serde_json::from_value(row).unwrap()
    };
    // Only books whose file is in the cloud come from it, and not deleted ones.
    let gone = cloud(json!({ "hash": "b", "deletedAt": 90 }));
    let elsewhere = cloud(json!({ "hash": "c", "uploadedAt": null }));
    assert_eq!(shelf.merge_books(vec![cloud(json!({})), gone, elsewhere]), ["a"]);
    assert!(shelf.rows().len() == 1 && !shelf.rows()[0].needs_push());

    // Read here; meanwhile put in a group elsewhere, before that. Both hold, and here's goes to the cloud.
    shelf.read("a", (5.0, 10.0), false);
    let read = shelf.rows()[0].updated_at;
    shelf.merge_books(vec![cloud(json!({ "groupName": "G", "groupUpdatedAt": 120, "updatedAt": 130 }))]);
    let book = &shelf.rows()[0];
    assert_eq!((book.group_name.as_deref(), book.progress, book.updated_at), (Some("G"), Some((5.0, 10.0)), read));
    assert!(book.needs_push());
    // The cloud has it now: nothing is left to send.
    let mut sent = (**book).clone();
    sent.downloaded_at = None;
    shelf.merge_books(vec![sent]);
    assert!(!shelf.rows()[0].needs_push());
    // Finished elsewhere, and a page turned there later: the status is by its own clock.
    shelf.update("a", |b| (b.reading_status, b.reading_status_updated_at) = (Some("finished".into()), Some(read + 10)));
    shelf.merge_books(vec![cloud(json!({ "readingStatus": "unread", "readingStatusUpdatedAt": 5, "updatedAt": read + 99 }))]);
    let book = &shelf.rows()[0];
    assert!(book.reading_status.as_deref() == Some("finished") && book.updated_at == read + 99 && book.needs_push());

    // Deleted elsewhere, later: gone from the shelf here.
    shelf.merge_books(vec![cloud(json!({ "deletedAt": read + 200, "updatedAt": read + 200 }))]);
    assert_eq!(shelf.books().count(), 0);

    let note = |id: &str, text: &str, at: u64, deleted: Option<u64>| Note {
        id: id.into(), kind: "annotation".into(), cfi: "epubcfi(/6/2!/4)".into(), note: text.into(), updated_at: at, deleted_at: deleted, ..Note::default()
    };
    let mut config = Config { booknotes: vec![note("1", "mine", 10, None), note("2", "mine", 10, None), note("3", "mine", 10, None)], ..Config::default() };
    assert_eq!(config.notes_to_push().len(), 3);
    let theirs = vec![note("1", "theirs", 20, None), note("2", "theirs", 5, None), note("3", "", 10, Some(10)), note("4", "theirs", 1, None)];
    assert!(config.merge_notes(theirs.clone()));
    let left: Vec<_> = config.booknotes.iter().map(|n| (n.id.as_str(), n.note.as_str(), n.is_shown())).collect();
    assert_eq!(left, [("1", "theirs", true), ("2", "mine", true), ("3", "", false), ("4", "theirs", true)]);
    // Only the one that is newer here is sent; and taking the same in again changes nothing.
    assert_eq!(config.notes_to_push().iter().map(|n| n.id.as_str()).collect::<Vec<_>>(), ["2"]);
    assert!(!config.merge_notes(theirs));
    drop(shelf); // it saves
    std::fs::remove_dir_all(dir).unwrap();
}

/// What a UI sees, one `Tell` at a time.
struct Ui(mpsc::Sender<Ask>, mpsc::Receiver<Tell<Arc<Image>>>);

fn open(shelf: &mut Library, hash: &str, style: PageStyle) -> Ui {
    reopen(shelf, hash, style, None)
}

fn reopen(shelf: &mut Library, hash: &str, style: PageStyle, resume: Option<reader::Resume>) -> Ui {
    let (tell, told) = mpsc::channel();
    let path = shelf.book_path(shelf.book(hash).unwrap());
    let open = shelf.open_book(hash).unwrap();
    Ui(reader::open_at(path, open, style, resume, Arc::new, move |t| drop(tell.send(t))), told)
}

/// Opens a book in a library of its own.
fn opened(path: &str, style: PageStyle) -> (Ui, PathBuf) {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(path)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    (open(&mut shelf, &hash, style), dir)
}

impl Ui {
    fn until<T>(&self, mut want: impl FnMut(Tell<Arc<Image>>) -> Option<T>) -> T {
        loop {
            match self.1.recv_timeout(Duration::from_secs(20)).expect("the reader answers") {
                Tell::Failed(e) => panic!("{e}"),
                t => if let Some(found) = want(t) { return found },
            }
        }
    }
    /// The next one that is painted: a strip that moves doesn't wait for that.
    fn page(&self) -> Page<Arc<Image>> {
        self.until(|t| if let Tell::Page(p) = t && p.tiles.iter().all(|t| t.image.width > 1) { Some(*p) } else { None })
    }
    fn ask(&self, ask: Ask) -> Page<Arc<Image>> {
        self.0.send(ask).unwrap();
        self.page()
    }
    fn select(&self, from: (f32, f32), to: (f32, f32)) -> String {
        self.0.send(Ask::Press { at: from, by: By::Letters, on: false }).unwrap();
        self.0.send(Ask::Pull(to.0, to.1)).unwrap();
        self.until(|t| if let Tell::Selection(Some(s)) = t { Some(s.text) } else { None })
    }
    /// What it wants translated within a moment, if anything.
    fn wants(&self) -> Option<Vec<String>> {
        while let Ok(tell) = self.1.recv_timeout(Duration::from_secs(3)) {
            match tell {
                Tell::Untranslated(texts) => return Some(texts),
                Tell::Failed(e) => panic!("{e}"),
                _ => {}
            }
        }
        None
    }

    fn close(self) {
        drop(self.0);
        while self.1.recv().is_ok() {} // it saves, then ends
    }
}

#[test]
fn magnifying_an_epub_keeps_the_page_and_pans_to_its_edges() {
    let mut look = style();
    look.settings.scrolled = false;
    look.settings.lock_horizontal_pan = true;
    let (ui, dir) = opened(ALICE, look);
    let first = ui.page();
    let near = ui.ask(Ask::Zoom(2., Some([(300., 400.), (300., 400.)])));
    assert_eq!((near.number, near.font_size), (first.number, first.font_size));
    assert_eq!((near.aside, near.above), (300., 400.));
    assert_eq!(near.tiles[0].ratio, 2.);
    assert_eq!(near.tiles[0].rect.x, 2. * first.tiles[0].rect.x - 300.);
    assert_eq!(near.tiles[0].rect.y, 2. * first.tiles[0].rect.y - 400.);
    let edge = ui.ask(Ask::Scroll(10000., 10000.));
    assert_eq!((edge.aside, edge.above), first.size);
    let reset = ui.ask(Ask::Zoom(1., None));
    assert_eq!((reset.zoom, reset.aside, reset.above), (1., 0., 0.));
    assert_eq!(reset.beyond, (0., 0.));
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_scrolled_book_zooms_around_the_word_and_keeps_its_unscaled_position() {
    let mut look = style();
    look.settings.scrolled = true;
    look.settings.lock_horizontal_pan = true;
    look.height = 490.;
    let body = "<p>Beacon in the distance.</p>".repeat(100);
    let path = made(&[&body], "");
    let book = Arc::new(Book::open(&path).unwrap());
    let mut page = Section::load(&book, 0, &look, &readest_core::fonts::of(&Settings::default())).unwrap();
    let (a, b) = page.every("Beacon")[3];
    let word = page.rects(0, a, b)[0];
    let (ui, dir) = opened(path.to_str().unwrap(), look);
    let first = ui.page();
    let top = first.strip.unwrap();
    let at = (word.x + word.width / 2., top + word.y + word.height / 2.);
    let zoomed = ui.ask(Ask::Zoom(2., Some([at, at])));
    assert!((zoomed.tiles[0].rect.y - (2. * top - at.1)).abs() <= 1.);
    assert_eq!(zoomed.aside, at.0);
    ui.0.send(Ask::SelectWord(at.0, at.1)).unwrap();
    let selection = ui.until(|t| if let Tell::Selection(Some(s)) = t { Some(s) } else { None });
    assert_eq!(selection.text, "Beacon");
    ui.0.send(Ask::Deselect).unwrap();
    ui.until(|t| matches!(t, Tell::Selection(None)).then_some(()));
    let moved = ui.ask(Ask::Scroll(40., 100.));
    assert_eq!(moved.aside, at.0 + 40.);
    assert!((zoomed.tiles[0].rect.y - moved.tiles[0].rect.y - 100.).abs() <= 1.);
    let reset = ui.ask(Ask::Zoom(1., None));
    assert_eq!((reset.zoom, reset.aside), (1., 0.));
    assert_eq!(json!(moved.viewport)["strip"], json!(reset.viewport)["strip"]);
    assert_eq!(json!(moved.viewport)["zoom"], 1.);
    assert!((reset.tiles[0].rect.y - (top + moved.tiles[0].rect.y) / 2.).abs() <= 1.);
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn a_zoomed_pdf_opens_centered_and_can_still_pan() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(PAPER)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let mut look = style();
    look.settings.zoom_level = 200.;
    look.settings.lock_horizontal_pan = false;
    let ui = open(&mut shelf, &hash, look);
    let first = ui.page();
    let edge = ui.ask(Ask::Scroll(10000., 0.));
    assert!(first.aside > 0. && (2. * first.aside - edge.aside).abs() < 1.);
    ui.close();
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn interrupted_task_restores_a_zoomed_pdf_without_writing_a_new_position() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(PAPER)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let mut look = style();
    look.settings.lock_horizontal_pan = false;
    let ui = open(&mut shelf, &hash, look.clone());
    ui.page();
    ui.ask(Ask::Number(2));
    ui.ask(Ask::Zoom(2.0, None));
    let left = ui.ask(Ask::Scroll(81.0, 143.0));
    assert!(left.aside > 0.0 && left.above > 0.0);
    ui.close();
    let opened = shelf.open_book(&hash).unwrap();
    let before = opened.config().clone();
    let state = reader::Resume { read_at: before.reading_time(), viewport: Some(left.viewport) };
    let json = serde_json::to_string(&state).unwrap();
    let ui = reopen(&mut shelf, &hash, look.clone(), Some(serde_json::from_str(&json).unwrap()));
    let again = ui.page();
    assert_eq!((again.number, again.zoom), (2, 2.0));
    assert!((again.aside - left.aside).abs() < 0.01 && (again.above - left.above).abs() < 0.01);
    ui.close();
    assert_eq!(opened.config().updated_at, before.updated_at);
    // A newer, earlier page wins even when it arrives before the reader thread starts.
    {
        let mut config = opened.config();
        config.location = Some(reader::page_cfi(0));
        config.updated_at += 1;
    }
    let ui = reopen(&mut shelf, &hash, look, Some(state));
    let newer = ui.page();
    assert_eq!((newer.number, newer.above, newer.aside), (1, 0.0, 0.0));
    ui.close();
    assert_eq!(opened.config().updated_at, before.updated_at + 1);
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn interrupted_task_restores_scroll_across_a_page_boundary_and_an_epub_passage() {
    for (path, reflow) in [(PAPER, false), (PAPER, true), (ALICE, false)] {
        let (dir, mut shelf) = library();
        let book = library::copy_in(&dir, Path::new(path)).unwrap();
        let hash = book.hash.clone();
        shelf.add(book);
        let mut look = style();
        look.settings.scrolled = true;
        look.height = 490.0;
        let ui = open(&mut shelf, &hash, look.clone());
        let mut first = ui.page();
        if reflow {
            first = ui.ask(Ask::Reflow(Some(Default::default())));
        }
        let by = if path == ALICE {
            ui.ask(Ask::Contents(5));
            730.0
        } else {
            first.tiles[0].rect.height - 123.0
        };
        let left = ui.ask(Ask::Scroll(0.0, by));
        ui.close();
        let opened = shelf.open_book(&hash).unwrap();
        let state = reader::Resume { read_at: opened.config().reading_time(), viewport: Some(left.viewport) };
        let saved = serde_json::to_string(&state).unwrap();
        let ui = reopen(&mut shelf, &hash, look.clone(), serde_json::from_str(&saved).unwrap());
        let again = ui.page();
        assert_eq!(left.number, again.number);
        assert!((left.tiles[0].rect.y - again.tiles[0].rect.y).abs() < 1.0);
        ui.close();
        assert_eq!(opened.config().reading_time(), state.read_at);
        if path == ALICE {
            look.width *= 0.7;
            let ui = reopen(&mut shelf, &hash, look.clone(), Some(state));
            let resized = ui.page();
            ui.close();
            let ui = open(&mut shelf, &hash, look);
            assert_eq!(resized.progress, ui.page().progress, "a size change uses the persisted CFI");
            ui.close();
        }
        drop(shelf);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_highlight_can_be_wherever_its_text_is() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let mut note = library::Note::new("annotation", "epubcfi(/6/2!/4/2,/1:0,/1:1)".into(), "Alice".into());
    note.style = Some("highlight".into());
    let id = note.id.clone();
    shelf.open_book(&hash).unwrap().config().booknotes.push(note);
    let ui = open(&mut shelf, &hash, style());
    ui.page();
    let copies = |p: &Page<Arc<Image>>| p.highlights.iter().filter(|h| h.copy).map(|h| h.rects.len()).collect::<Vec<_>>();
    assert!(copies(&ui.ask(Ask::Contents(4))).is_empty());
    let all = copies(&ui.ask(Ask::Global(id.clone())));
    assert!(!all.is_empty() && all.iter().all(|&n| n == 1), "{all:?}");
    assert!(copies(&ui.ask(Ask::Global(id))).is_empty());
    ui.close();
}

#[test]
fn scrubbing_to_a_bookmark_uses_its_anchor_and_one_history_entry() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let ui = open(&mut shelf, &hash, style());
    ui.page();
    let marked = ui.ask(Ask::Contents(4));
    ui.0.send(Ask::Bookmark).unwrap();
    let id = ui.until(|t| match t {
        Tell::Notes(n) if !n.is_empty() => Some(n[0].id.clone()),
        _ => None,
    });
    assert!(ui.page().bookmarked);
    let origin = ui.ask(Ask::Number(1));
    ui.ask(Ask::Fraction(0.7));
    let there = ui.ask(Ask::ScrubBookmark(id));
    assert!(there.bookmarked);
    assert_eq!(there.number, marked.number);
    assert_eq!(ui.ask(Ask::Back).number, origin.number);
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_book_reopens_where_it_was_with_its_highlights() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let ui = open(&mut shelf, &hash, style());
    let first = ui.page();
    assert_eq!((first.number, first.numbers, first.tiles.len()), (1, 112, 1));
    // A jump from the page the book opened on can be undone too, and done again.
    let there = ui.ask(Ask::Contents(4));
    assert!(there.back.is_some() && there.jumps == 1 && !there.linked && there.number == 19);
    let back = ui.ask(Ask::Back);
    assert_eq!((back.progress, back.back, back.can_go_forward), (first.progress, None, true));
    assert_eq!(ui.ask(Ask::Forward).number, 19);
    let start = ui.ask(Ask::Number(1));
    assert_eq!(start.number, 1);
    // Through every page and back: no page is skipped, chapters join up, and the ends hold.
    let (mut turns, mut progress) = (0, start.progress);
    let last = loop {
        ui.0.send(Ask::Turn(1)).unwrap();
        ui.0.send(Ask::Deselect).unwrap(); // answers even where there is nothing to turn to
        match ui.until(|t| match t { Tell::Page(p) => Some(Some(p)), Tell::Selection(_) => Some(None), _ => None }) {
            Some(page) => {
                assert!(page.progress > progress || turns == 0);
                (turns, progress) = (turns + 1, page.progress);
                ui.until(|t| if let Tell::Selection(_) = t { Some(()) } else { None });
            }
            None => break progress,
        }
    };
    assert!(turns > 80 && last > 0.97, "{turns} {last}");
    let mut back = ui.ask(Ask::Turn(-1));
    for _ in 1..turns {
        back = ui.ask(Ask::Turn(-1));
    }
    assert_eq!(back.progress, start.progress);

    let chapter = ui.ask(Ask::Contents(4));
    assert!(chapter.contents == Some(4));
    ui.ask(Ask::Turn(1));
    // Dragged backwards, it is the same highlight.
    let text = ui.select((300.0, 90.0), (100.0, 60.0));
    assert!(text.split(' ').count() > 5 && text.lines().count() == 2 && !text.contains('\u{ad}'), "a line for each paragraph: {text}");
    let page = ui.ask(Ask::Highlight("underline".into(), "green".into(), "why?".into()));
    assert_eq!((page.highlights.len(), page.highlights[0].rects.len(), page.highlights[0].note.as_str()), (1, 2, "why?"));
    let id = page.highlights[0].id.clone();
    assert_eq!(ui.until(|t| if let Tell::Highlight(i) = t { Some(i) } else { None }), id);
    let at = page.highlights[0].rects[1];
    ui.0.send(Ask::Tap(at.x + 5.0, at.y + 5.0)).unwrap();
    assert_eq!(ui.until(|t| if let Tell::Highlight(i) = t { Some(i) } else { None }), id);
    assert_eq!(ui.ask(Ask::Restyle(id.clone(), "highlight".into(), "red".into())).highlights[0].color, "red");
    assert!(ui.ask(Ask::Bookmark).bookmarked);
    let before = ui.ask(Ask::Turn(1));
    assert!(!before.bookmarked);
    ui.ask(Ask::Turn(-1));
    ui.close();

    let ui = open(&mut shelf, &hash, style());
    let again = ui.page();
    assert_eq!((again.number, again.progress, again.bookmarked), (page.number, page.progress, true));
    assert_eq!((again.highlights[0].color.as_str(), &again.highlights[0].text), ("red", &text));
    // Taken off, both stay known as deleted, for the other devices.
    ui.ask(Ask::Remove(vec![id]));
    assert!(!ui.ask(Ask::Bookmark).bookmarked);
    ui.close();
    let open = shelf.open_book(&hash).unwrap();
    let notes = &open.config().booknotes;
    assert!(notes.len() == 2 && notes.iter().all(|n| !n.is_shown()));
    drop(shelf); // it saves
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn two_books_side_by_side_go_together() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let wide = open(&mut shelf, &hash, style());
    wide.page();
    // The same book again, on narrower pages.
    let narrow = open(&mut shelf, &hash, PageStyle { width: 400.0, ..style() });
    narrow.page();
    narrow.ask(Ask::Aside(None));
    let went = |ui: &Ui| ui.until(|t| if let Tell::Went(section, part) = t { Some((section, part)) } else { None });
    wide.ask(Ask::Contents(4));
    for turn in 1..5 {
        let there = wide.ask(Ask::Turn(1));
        // The jump before wasn't told, but every turn is.
        let (section, part) = went(&wide);
        assert!(part > 0.0, "{turn}");
        let page = narrow.ask(Ask::Along(section, part));
        assert!((page.progress - there.progress).abs() < 0.01 && page.jumps == 0, "{} {}", page.progress, there.progress);
    }
    // One of as many pages is on the same, and nothing is told of going along.
    let same = open(&mut shelf, &hash, style());
    same.page();
    let there = wide.ask(Ask::Turn(1));
    let (section, part) = went(&wide);
    assert_eq!(same.ask(Ask::Along(section, part)).progress, there.progress);
    same.0.send(Ask::Deselect).unwrap();
    same.until(|t| match t { Tell::Went(..) => panic!("it didn't go by itself"), Tell::Selection(_) => Some(()), _ => None });
    same.close();
    // Where the second one goes isn't the book's place.
    let place = wide.ask(Ask::Turn(1)).number;
    narrow.ask(Ask::Fraction(1.0));
    narrow.close();
    wide.close();
    let ui = open(&mut shelf, &hash, style());
    assert_eq!(ui.page().number, place);
    ui.close();
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_book_is_read_beside_its_translation() {
    for (scrolled, lang) in [(false, "xx-pages"), (true, "xx-strip")] {
        let mut style = style();
        (style.settings.translation_enabled, style.settings.translation_target_lang, style.settings.scrolled) = (true, lang.into(), scrolled);
        let (ui, _) = opened(ALICE, style);
        ui.ask(Ask::Contents(4));
        let text = |ui: &Ui| ui.select((100.0, 100.0), (500.0, 700.0));
        let before = text(&ui);
        let (mut asked, mut times) = (Vec::new(), 0);
        ui.0.send(Ask::Deselect).unwrap();
        // Until it has all that it wants for this page.
        loop {
            ui.0.send(Ask::Point(1.0, 1.0)).unwrap();
            let Some(texts) = ui.wants() else { break };
            assert!(texts.iter().all(|t| !asked.contains(t)), "nothing is asked for twice");
            readest_core::bilingual::learn(lang, texts.iter().map(|t| (t.clone(), format!("[{t}]"))).collect());
            asked.extend(texts.clone());
            ui.0.send(Ask::Translated(texts, true)).unwrap();
            times += 1;
        }
        assert!(times > 0 && times < 8 && asked.len() < 60, "{times} times, {} texts", asked.len());
        let now = text(&ui);
        assert!(now.contains('[') && now.contains(']'), "{now}");
        let start = |s: &str| s.split_whitespace().take(3).collect::<Vec<_>>().join(" ");
        assert_eq!(start(&before), start(&now), "scrolled: {scrolled}");
    }
}

#[test]
fn a_book_is_read_into_its_xray_up_to_the_page() {
    use readest_core::xray::{self, Ai, Kept, Order};
    use std::sync::{Arc, atomic::AtomicBool};
    let dir = std::env::temp_dir().join(format!("readest-xray-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    // It finds whoever the first passage begins with, and makes up someone else.
    let ask = |_: &str, asked: &str, _: Option<u64>| {
        let asked: serde_json::Value = serde_json::from_str(asked).unwrap();
        let first: Vec<&str> = asked["passages"][0].as_str().unwrap().split_whitespace().take(3).collect();
        let quotes = |t: &str| serde_json::json!([{ "passage": 0, "text": t }]);
        Ok(serde_json::json!({ "entities": [{ "name": first[0], "type": "term", "quotes": quotes(&first.join(" ")) }, { "name": "Nobody", "type": "term", "quotes": quotes("not in the book") }] }).to_string())
    };
    let here = "epubcfi(/6/18!/4)";
    let order = |whole| Order { file: ALICE.into(), dir: dir.clone(), title: "Alice".into(), author: String::new(), lang: "en".into(), into: "en".into(), here: here.into(), whole, along: false, most: None, earlier: Vec::new(), ais: vec![Ai { name: "test".into(), ask: Arc::new(ask) }] };
    let stop = Arc::new(AtomicBool::new(false));
    let (done, wrong) = xray::update(order(false), &stop, || ());
    assert_eq!(wrong, None);
    let kept = Kept::open(&dir);
    assert!(done.saved > 1 && kept.batches.len() == done.saved, "{done:?}");
    assert!(kept.batches.windows(2).all(|b| b[0].position < b[1].position));
    assert_eq!(kept.read_by(Some(here)), kept.batches.len(), "nothing is from after the page");
    let quotes: Vec<_> = kept.batches.iter().flat_map(|b| &b.data.entities).flat_map(|e| &e.quotes).collect();
    assert!(quotes.len() == kept.batches.len() && quotes.iter().all(|q| q.cfi.starts_with("epubcfi(/6/") && !q.text.is_empty()), "{quotes:?}");
    // Its place is where its words are.
    let (ui, _) = opened(ALICE, style());
    ui.ask(Ask::Go(Spot::Cfi(quotes[1].cfi.clone())));
    let (more, _) = xray::update(order(false), &stop, || ());
    assert_eq!(more.saved, 0, "it was read to there");
    let (more, _) = xray::update(order(true), &stop, || ());
    assert!(more.saved > 1);
    let by = xray::mentions(std::path::Path::new(ALICE), &["Duchess".into()], Some(here), 3).unwrap();
    let all = xray::mentions(std::path::Path::new(ALICE), &["Duchess".into()], None, 3).unwrap();
    assert!(by.count > 0 && by.count < all.count && all.some.len() == 3 && all.some[0].text.contains("Duchess"), "{by:?} {all:?}");
    assert!(xray::place_of(std::path::Path::new(ALICE), &all.some[0]).unwrap().starts_with("epubcfi("));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_reflow_swipe_turns_once_even_when_the_previews_are_cold() {
    let pages: Vec<_> = (0..6).map(|n| vec![
        (12., 55., 60., format!("Observation on sheet {n} was taken under similar conditions.")),
    ]).collect();
    let mut s = style();
    s.settings.scrolled = false;
    s.width = 390.;
    let (ui, dir) = opened(printed(&pages).to_str().unwrap(), s);
    ui.page();
    ui.0.send(Ask::Reflow(Some(Default::default()))).unwrap();
    for by in [1, -1] {
        ui.0.send(Ask::Peek(by)).unwrap();
    }
    ui.0.send(Ask::Turn(1)).unwrap();
    let first = ui.page();
    let next = ui.page();
    assert!(next.progress > first.progress);
    assert_eq!(ui.ask(Ask::Turn(-1)).progress, first.progress);
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reflow_scrollbar_keeps_its_range_and_seeks_by_source_page() {
    let pages: Vec<_> = (0..18).map(|n| (0..(17 + n % 8)).map(|i| {
        (12., 55., 60. + i as f32 * 20., format!("Observation {i} on sheet {n} was taken under similar conditions."))
    }).collect()).collect();
    let mut s = style();
    s.height = 320.;
    s.settings.scrolled = true;
    s.settings.no_continuous_scroll = false;
    let (ui, dir) = opened(printed(&pages).to_str().unwrap(), s.clone());
    ui.page();
    let busy = || ui.until(|t| if let Tell::Reflowing(on) = t { Some(on) } else { None });
    ui.0.send(Ask::Reflow(Some(Default::default()))).unwrap();
    assert!(busy());
    let first = ui.page();
    assert!(!busy());
    let room = first.strip_seen.unwrap().1;
    let (start, length) = first.scrolls.unwrap();
    assert_eq!(start, 0.);
    let range = length - room;
    let zoomed = ui.ask(Ask::Zoom(2., Some([(120., first.strip.unwrap()); 2])));
    assert_eq!((zoomed.zoom, zoomed.aside), (2., 120.));
    assert_eq!(zoomed.scrolls, first.scrolls);
    ui.ask(Ask::Zoom(1., None));
    for target in [0.52, 0.2, 0.86, 1., 0., 0.52] {
        ui.0.send(Ask::ScrollTo(target * range)).unwrap();
        assert!(busy());
        let page = ui.page();
        assert!(!busy());
        let (at, of) = page.scrolls.unwrap();
        assert_eq!(of, length);
        assert!((at - target * range).abs() < 1., "{at} vs {}", target * range);
        assert_eq!(json!(page.viewport)["strip"][0][0], ((target * pages.len() as f32) as usize).min(pages.len() - 1));
        assert_eq!(page.end, target == 1.);
    }
    s.settings.no_continuous_scroll = true;
    let single = ui.ask(Ask::Style(Box::new(s)));
    assert!(single.scrolls.unwrap().1 < length);
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn drawings_stay_on_the_original_pdf() {
    let (ui, dir) = opened(PAPER, style());
    let board = ui.page().board;
    let (x, y) = (f64::from(board.x + board.width / 2.), f64::from(board.y + board.height / 2.));
    let draw = || Ask::Draw(vec![Dot::new(x, y), Dot::new(x + 30., y + 10.)], false, "#ff0000".into(), 3.);
    ui.ask(Ask::Pen(true));
    let original = ui.ask(draw());
    assert!(!original.ink.is_empty() && original.undoes.0);

    // A gesture queued before switching modes must not edit the original or the reflow.
    for ask in [Ask::Reflow(Some(Default::default())), Ask::Pen(true), draw(), Ask::UndoInk] {
        let page = ui.ask(ask);
        assert!(page.ink.is_empty() && page.picked.is_none());
        assert_eq!(page.drawn, original.drawn);
        assert_eq!(page.undoes, (false, false));
    }
    let back = ui.ask(Ask::Reflow(None));
    assert_eq!(back.ink.len(), original.ink.len());
    assert_eq!(back.undoes, original.undoes);
    assert!(ui.ask(Ask::UndoInk).ink.is_empty());
    assert!(!ui.ask(Ask::RedoInk).ink.is_empty());
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_drawing_stays_with_its_words() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let ui = open(&mut shelf, &hash, style());
    ui.page();
    ui.ask(Ask::Contents(4));
    ui.ask(Ask::Turn(1));
    // A highlight shows where the words are, before and after.
    ui.select((110.0, 60.0), (180.0, 60.0));
    let page = ui.ask(Ask::Highlight("highlight".into(), "yellow".into(), String::new()));
    let words = page.highlights[0].rects[0];
    let under = |r: Rect| (0..20).map(|i| Dot { x: (r.x + 2.0 + (r.width - 4.0) * i as f32 / 19.0) as f64, y: (r.y + r.height) as f64, force: None }).collect::<Vec<_>>();
    let line = under(words);
    let close = |page: &Page<Arc<Image>>| {
        let (at, ink) = (page.highlights[0].rects[0], page.ink.first().expect("ink").1);
        assert!(ink.x < at.x + 8.0 && ink.x + ink.width > at.x + at.width - 8.0, "{at:?} {ink:?}");
        assert!(ink.y < at.y + at.height + 4.0 && ink.y + ink.height > at.y + at.height - 6.0, "{at:?} {ink:?}");
    };
    let page = ui.ask(Ask::Draw(line.clone(), false, "#ff0000".into(), 3.0));
    close(&page);
    assert_eq!(page.undoes, (true, false));

    let mut large = style();
    large.settings.default_font_size *= 1.5;
    let page = ui.ask(Ask::Style(Box::new(large.clone())));
    assert!(page.highlights[0].rects[0].width > words.width * 1.2);
    close(&page);
    large.settings.scrolled = true;
    close(&ui.ask(Ask::Style(Box::new(large))));
    ui.ask(Ask::Style(Box::new(style())));

    assert!(ui.ask(Ask::UndoInk).ink.is_empty());
    close(&ui.ask(Ask::RedoInk));
    ui.close();
    // It is kept as Readest keeps it, and is there again.
    let notes = shelf.open_book(&hash).unwrap().config().booknotes.clone();
    let ink = notes.iter().find(|n| n.kind == "ink").unwrap();
    let stroke = &ink.rest["ink"][0];
    assert_eq!((stroke["shape"].as_str(), stroke["color"].as_str(), stroke["width"].as_f64()), (Some("flow"), Some("#ff0000"), Some(0.005)));
    assert!(ink.text.as_deref().is_some_and(|t| !t.is_empty()) && ink.page > Some(1.0) && stroke["t"].as_u64() > Some(0), "{ink:?}");
    // Brought back, it is newer than it was erased.
    assert!(ink.rest["inkMeta"].get("erased").is_none());
    let ui = open(&mut shelf, &hash, style());
    close(&ui.page());
    assert!(ui.ask(Ask::Erase(vec![line[0].clone(), line[10].clone()], 6.0)).ink.is_empty());
    ui.close();
    let gone = shelf.open_book(&hash).unwrap().config().booknotes.iter().find(|n| n.kind == "ink").cloned().unwrap();
    assert!(!gone.is_shown() && gone.rest["ink"] == json!([]) && gone.rest["inkMeta"]["erased"].as_object().unwrap().len() == 1);
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

/// Some letters by hand, each a line down and up again.
fn letters(at: (f64, f64), n: usize) -> Vec<Vec<Dot>> {
    (0..n).map(|i| {
        let x = at.0 + (i * 9 + i / 4 * 14) as f64;
        (0..12).map(|k| Dot::new(x + k as f64 * 0.5, at.1 + if k % 2 == 0 { 0.0 } else { 12.0 })).collect()
    }).collect()
}

#[test]
fn notes_are_written_in_the_margin() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let mut wide = PageStyle { width: 1500.0, ..style() };
    wide.settings.max_column_count = 1;
    let ui = open(&mut shelf, &hash, wide.clone());
    ui.page();
    ui.ask(Ask::Contents(4));
    ui.ask(Ask::Turn(1));
    ui.ask(Ask::Pen(true));
    let mut page = None;
    for dots in letters((1180.0, 300.0), 16) {
        page = Some(ui.ask(Ask::Draw(dots, false, "#1a1a1a".into(), 3.0)));
    }
    let drawn = page.unwrap().ink[0].1;
    assert!((drawn.x - 1180.0).abs() < 6.0 && (drawn.y - 300.0).abs() < 6.0, "{drawn:?}");
    let note = |shelf: &mut Library| {
        let all: Vec<_> = shelf.open_book(&hash).unwrap().config().booknotes.iter().filter(|n| n.kind == "ink").cloned().collect();
        assert_eq!(all.len(), 1, "one note");
        all[0].clone()
    };
    let one = note(&mut shelf);
    let ink = one.rest["ink"].as_array().unwrap().clone();
    assert!(ink.len() == 16 && ink.iter().all(|s| s["shape"] == "noteR" && s["anchor"] == ink[0]["anchor"] && s["edge"].as_f64() > Some(1.0)));

    // What another device draws on it meanwhile stays when this one goes on.
    let open_book = shelf.open_book(&hash).unwrap();
    let mut theirs = one.clone();
    let mut stroke = ink[0].clone();
    stroke["id"] = "theirs".into();
    theirs.rest["ink"].as_array_mut().unwrap().push(stroke);
    theirs.touch();
    open_book.config().merge_notes(vec![theirs]);
    ui.ask(Ask::UndoInk);
    let both = note(&mut shelf);
    let ids: Vec<_> = both.rest["ink"].as_array().unwrap().iter().map(|s| s["id"].as_str().unwrap().to_owned()).collect();
    assert!(ids.len() == 16 && ids.contains(&"theirs".to_owned()));
    assert_eq!(both.rest["inkMeta"]["erased"].as_object().unwrap().len(), 1);

    // A tap takes it whole, and it can be made narrower: its words go on to more lines.
    let before = ui.ask(Ask::Pen(true)).ink[0].1;
    let at = Rect { x: before.x + 6.0, y: before.y + 8.0, width: 0.0, height: 0.0 };
    let picked = ui.ask(Ask::PickInk(Some(at))).picked.unwrap();
    let width = picked.width.unwrap();
    assert!(!width.left && (width.now - picked.room.width).abs() < 8.0 && width.most > 200.0, "{width:?}");
    ui.ask(Ask::WidenNote(100.0, false));
    let narrow = ui.ask(Ask::WidenNote(100.0, true));
    ui.ask(Ask::Pen(false));
    assert!(narrow.picked.unwrap().room.height > picked.room.height * 1.5);
    assert!(note(&mut shelf).rest["inkMeta"]["wrap"]["width"].as_f64() > Some(3.0));

    // With hardly any margin it folds to a mark, that opens.
    let mut slim = wide;
    slim.width = 600.0;
    let page = ui.ask(Ask::Style(Box::new(slim)));
    let mark = page.ink.iter().map(|i| i.1).find(|r| r.width < 24.0).expect("a mark");
    ui.0.send(Ask::Tap(mark.x + mark.width / 2.0, mark.y + mark.height / 2.0)).unwrap();
    let open = ui.until(|t| if let Tell::Ink(i) = t { Some(i) } else { None }).expect("a note");
    assert!(open.size.0 > 100.0 && !open.left, "{:?}", open.size);
    ui.close();
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_file_only_opened_stays_out_of_the_library() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add_passing(book.clone());
    assert!(shelf.books().next().is_none() && !shelf.rows()[0].needs_push());
    let ui = open(&mut shelf, &hash, style());
    ui.page();
    ui.close();
    // Added for good, it is there; opened once more, it stays.
    shelf.add(book.clone());
    shelf.add_passing(book);
    assert_eq!(shelf.books().count(), 1);
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn chapters_start_beside_the_end_of_the_last() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let wide = PageStyle { width: 1180.0, height: 820.0, ..style() };
    let ui = open(&mut shelf, &hash, wide);
    assert_eq!(ui.page().tiles.len(), 2);
    // A jump starts the screen at its target; back from there is the end of the chapter before.
    let chapter = ui.ask(Ask::Contents(4));
    let before = ui.ask(Ask::Turn(-1));
    assert_eq!((chapter.number, before.contents), (19, Some(3)));
    assert_eq!(ui.ask(Ask::Turn(1)).number, 19);
    // A selection stays in its chapter, wherever it is dragged to.
    let text = ui.select((60.0, 300.0), (1100.0, 700.0));
    assert!(text.len() > 1000);
    ui.close();
    drop(shelf); // it saves
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn another_devices_place_is_gone_to_if_it_is_further_on() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let ui = open(&mut shelf, &hash, style());
    ui.page();
    let here = ui.ask(Ask::Contents(5));
    let theirs = |section: usize| Box::new(Config { location: Some(format!("epubcfi(/6/{section}!/4/2,/1:0,/3:9)")), progress: Some((1.0, 2.0)), updated_at: 77, ..Config::default() });
    // Behind: it stays. Ahead: it goes there, as that device's place, with nothing to send.
    for behind in [4, 14] {
        ui.0.send(Ask::Synced(theirs(behind))).unwrap();
    }
    let there = ui.ask(Ask::Synced(theirs(16)));
    assert!(there.progress > here.progress && there.contents == Some(5 + 1), "{:?}", there.contents);
    assert!(ui.ask(Ask::Bookmark).bookmarked); // answered: so what it did before is done
    ui.close();
    let open = shelf.open_book(&hash).unwrap();
    let config = open.config().clone();
    assert_eq!((config.updated_at, config.progress), (77, Some((1.0, 2.0))));
    drop(shelf); // it saves
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn pdfs_have_text_highlights_and_contents() {
    let paper = Pdf::open(Path::new(PAPER)).unwrap();
    assert_eq!((paper.pages(), paper.toc.len(), paper.toc[0].label.as_str()), (2, 1, "ABSTRACT"));
    assert_eq!(pdf::info(Path::new(PAPER)).unwrap().authors, ["foobar"]);
    let text = paper.text(0);
    assert!(text.content.starts_with("TITLE OF THE PAPER\nAuthor(s) Name(s)"), "{:?}", &text.content[..60]);
    // As Readest anchors a highlight that has only its text: spaces, hyphens and case don't count.
    let range = text.find("introduction these GUIDELINES include complete-descriptions").unwrap();
    assert_eq!(text.text_of(&range), "INTRODUCTION\nThese guidelines include complete descriptions");
    assert_eq!(text.rects(&range).len(), 2);

    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(PAPER)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let ui = open(&mut shelf, &hash, style());
    let page = ui.page();
    assert_eq!((page.number, page.numbers, page.tiles.len()), (1, 2, 1));
    let sheet = page.tiles[0].rect;
    let mut layout = style();
    assert_eq!(sheet.y, layout.settings.margin_top_px);
    assert_eq!(sheet.height + sheet.y, layout.height);
    layout.settings.show_header = false;
    let without = ui.ask(Ask::Style(Box::new(layout.clone()))).tiles[0].rect;
    assert!((without.width - 600.0).abs() < 1.0 && without.height > 770.0 && without.y > 5.0, "{without:?}");
    layout.settings.show_header = true;
    assert_eq!(ui.ask(Ask::Style(Box::new(layout))).tiles[0].rect.y, sheet.y);
    // Where the text is on the page is where it is in the window.
    let scale = sheet.width / paper.size(0).0;
    let word = text.rects(&range)[0].placed(scale, sheet.x, sheet.y);
    let picked = ui.select((word.x + 1.0, word.y + 3.0), (word.x + word.width - 1.0, word.y + 3.0));
    assert_eq!(picked, "INTRODUCTION");
    let marked = ui.ask(Ask::Highlight("highlight".into(), "yellow".into(), String::new()));
    assert_eq!(marked.highlights[0].text, "INTRODUCTION");
    assert_eq!(ui.ask(Ask::Turn(1)).number, 2);
    ui.close();
    let open_book = shelf.open_book(&hash).unwrap();
    assert_eq!(open_book.config().location.as_deref(), Some("epubcfi(/6/4)"));
    {
        // Sent as Readest takes a PDF highlight from a program that isn't it: by page and text.
        let config = open_book.config();
        let sent = &config.notes_to_push()[0];
        assert_eq!((sent.cfi.as_str(), sent.page, sent.text.as_deref()), ("", Some(1.0), Some("INTRODUCTION")));
    }
    // One made in Readest has a CFI, which says the page, and its text.
    open_book.config().merge_notes(vec![Note {
        id: "theirs".into(), kind: "annotation".into(), cfi: "epubcfi(/6/4!/4/4,/20/1:0,/20/1:9)".into(),
        text: Some("REFERENCES".into()), updated_at: 9, ..Note::default()
    }]);
    let ui = open(&mut shelf, &hash, style());
    let page = ui.page();
    assert_eq!((page.number, page.highlights.len(), page.highlights[0].id.as_str()), (2, 1, "theirs"));
    ui.close(); // Windows doesn't delete a file that is open
    drop(shelf); // it saves
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_book_scrolls_as_one_strip() {
    let (dir, mut shelf) = library();
    let mut scrolled = style();
    scrolled.settings.scrolled = true;
    let (height, band) = (scrolled.height, scrolled.settings.margin_top_px);
    // Where the strip is, by the tile at the top: it has no gaps.
    let check = |page: &Page<Arc<Image>>| {
        assert_eq!(page.strip, Some(if page.tiles[0].paper.is_some() { 0.0 } else { band }));
        assert!(page.tiles[0].rect.y <= page.strip.unwrap() + 0.5, "{:?}", page.tiles[0].rect);
        for two in page.tiles.windows(2) {
            let (end, start) = (two[0].rect.y + two[0].rect.height, two[1].rect.y);
            assert!((end - start).abs() < 9.0, "{end} {start}");
        }
        page.tiles[0].rect.y
    };
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let ui = open(&mut shelf, &hash, scrolled.clone());
    check(&ui.page());
    // A page says what size of window it is for: one that is pulled waits for the page that fits.
    for width in [980.0, 940.0, 900.0] {
        assert_eq!(ui.ask(Ask::Style(Box::new(PageStyle { width, ..scrolled.clone() }))).size, (width, scrolled.height));
    }
    ui.ask(Ask::Style(Box::new(scrolled.clone())));
    // A chapter starts under the line above the strip.
    let chapter = ui.ask(Ask::Contents(5));
    assert_eq!((check(&chapter), chapter.contents), (band, Some(5)));
    let on = ui.ask(Ask::Scroll(0.0, 500.0));
    assert!(check(&on) == band - 500.0 && on.progress > chapter.progress && on.number >= chapter.number);
    // Through two chapters and back it is where it was.
    let mut far = ui.ask(Ask::Scroll(0.0, 700.0));
    while far.contents != Some(7) {
        far = ui.ask(Ask::Scroll(0.0, 700.0));
        check(&far);
    }
    assert!(far.progress > on.progress);
    let mut back = ui.ask(Ask::Scroll(0.0, -700.0));
    while back.progress > on.progress + 1e-9 {
        back = ui.ask(Ask::Scroll(0.0, -700.0));
    }
    assert!((back.progress - on.progress).abs() < 1e-6 && (check(&back) - check(&on)).abs() < 0.01, "{} {}", back.progress, on.progress);
    // A turn goes on by nearly a window, to a whole line; and what is marked moves with its text.
    let turned = ui.ask(Ask::Turn(1));
    let picked = ui.select((400.0, 300.0), (600.0, 320.0));
    let marked = ui.ask(Ask::Highlight("highlight".into(), "yellow".into(), String::new()));
    let before = marked.highlights[0].clone();
    assert_eq!(before.text, picked);
    let after = ui.ask(Ask::Scroll(0.0, 100.0)).highlights[0].clone();
    assert!((before.rects[0].y - after.rects[0].y - 100.0).abs() < 1.0, "{:?} {:?}", before.rects[0], after.rects[0]);
    assert!(turned.progress > back.progress);
    // It reopens at the line it was left at.
    ui.ask(Ask::Contents(6));
    let left = ui.ask(Ask::Scroll(0.0, 1234.0));
    ui.close();
    let ui = open(&mut shelf, &hash, scrolled.clone());
    let again = ui.page();
    let line = |page: &Page<Arc<Image>>| page.progress;
    assert!((line(&left) - line(&again)).abs() < 0.002, "{} {}", left.progress, again.progress);
    let settled = again.tiles[0].rect.y;
    ui.close();
    let ui = open(&mut shelf, &hash, scrolled.clone());
    assert!((ui.page().tiles[0].rect.y - settled).abs() < 1.0, "it doesn't creep");
    // The end is at the end of the window, and is the last page.
    let end = ui.ask(Ask::Fraction(1.0));
    let last = end.tiles.last().unwrap().rect;
    assert!((last.y + last.height - height).abs() < 1.0 && end.number == end.numbers, "{last:?}");
    ui.close();

    let book = library::copy_in(&dir, Path::new(PAPER)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let ui = open(&mut shelf, &hash, scrolled.clone());
    let page = ui.page();
    check(&page);
    assert!((page.tiles[0].rect.width - scrolled.width).abs() < 1.0, "as wide as the window: {:?}", page.tiles[0].rect);
    // The second page is the last: it ends where the window does.
    let second = ui.ask(Ask::Number(2));
    check(&second);
    let last = second.tiles.last().unwrap().rect;
    assert!(second.number == 2 && (last.y + last.height - height).abs() < 5.0, "{last:?}");
    let between = ui.ask(Ask::Scroll(0.0, -300.0));
    assert_eq!((check(&between) < 0.0, between.tiles.len()), (true, 2));
    ui.close();
    drop(shelf); // it saves
    std::fs::remove_dir_all(dir).unwrap();
}

/// A PDF of so many pages, each with a hundred by a hundred grays scanned, and lines that take a while.
fn slow_pdf(pages: usize) -> String {
    let lines: String = (0..4000).map(|i| format!("{} {} m {} {} l S\n", i % 600, i % 7, (i * 7) % 600, 800 - i % 9)).collect();
    let drawn = format!("q 500 0 0 700 50 50 cm /I Do Q\n{lines}");
    let scan: String = (0..10_000).map(|i| format!("{:02x}", i * 31 % 256)).collect::<String>() + ">";
    let kids: String = (0..pages).map(|p| format!("{} 0 R ", p + 5)).collect();
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R >>".into(),
        format!("<< /Type /Pages /Count {pages} /Kids [{kids}] >>"),
        format!("<< /Type /XObject /Subtype /Image /Width 100 /Height 100 /ColorSpace /DeviceGray /BitsPerComponent 8 /Filter /ASCIIHexDecode /Length {} >>\nstream\n{scan}\nendstream", scan.len()),
        format!("<< /Length {} >>\nstream\n{drawn}\nendstream", drawn.len()),
    ];
    objects.extend((0..pages).map(|_| "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 600 800] /Contents 4 0 R /Resources << /XObject << /I 3 0 R >> >> >>".to_owned()));
    let mut out = "%PDF-1.4\n".to_owned();
    let at: Vec<usize> = objects.iter().enumerate().map(|(i, o)| { let at = out.len(); out += &format!("{} 0 obj\n{o}\nendobj\n", i + 1); at }).collect();
    let table = out.len();
    out += &format!("xref\n0 {}\n0000000000 65535 f \n", at.len() + 1);
    at.iter().for_each(|a| out += &format!("{a:010} 00000 n \n"));
    out + &format!("trailer << /Size {} /Root 1 0 R >>\nstartxref\n{table}\n%%EOF\n", at.len() + 1)
}

#[test]
fn whoever_hurries_through_a_pdf_gets_the_page_they_stop_at() {
    let file = std::env::temp_dir().join(format!("readest-slow-{}.pdf", std::process::id()));
    std::fs::write(&file, slow_pdf(40)).unwrap();
    let mut look = style();
    look.settings.scrolled = true;
    (look.settings.apply_theme_to_p_d_f, look.scale) = (true, 2.0);
    let (ui, dir) = opened(file.to_str().unwrap(), look);
    assert_eq!(ui.page().numbers, 40);
    // To and fro, before what was asked for can have been painted; and into it, where it comes in parts.
    let before = reader::given_up();
    for n in [40, 3, 30, 1, 25, 39, 24, 2, 20] {
        ui.0.send(Ask::Number(n)).unwrap();
        std::thread::sleep(Duration::from_millis(15));
        ui.0.send(Ask::Scroll(0.0, 900.0)).unwrap();
    }
    ui.0.send(Ask::Zoom(4.0, None)).unwrap();
    ui.0.send(Ask::Number(12)).unwrap();
    let there = ui.until(|t| if let Tell::Page(p) = t && p.number == 12 && p.tiles.iter().all(|t| t.image.width > 1) { Some(p) } else { None });
    assert!(!there.tiles.is_empty());
    println!("{} given up", reader::given_up() - before);
    // Zoomed into, what of the next page is about to be seen is painted before it is.
    ui.0.send(Ask::Zoom(2.0, None)).unwrap();
    ui.0.send(Ask::Number(5)).unwrap();
    ui.0.send(Ask::Scroll(0.0, 700.0)).unwrap();
    ui.until(|t| if let Tell::Page(p) = t && p.number == 5 { Some(()) } else { None });
    std::thread::sleep(Duration::from_millis(1500));
    while ui.1.try_recv().is_ok() {}
    ui.0.send(Ask::Scroll(0.0, 300.0)).unwrap();
    let both = ui.until(|t| if let Tell::Page(p) = t { Some(p) } else { None });
    assert!(both.tiles.iter().all(|t| t.image.width > 1), "nothing of it is blank");
    let ends: Vec<_> = both.tiles.iter().map(|t| t.rect.y).filter(|y| (0.0..800.0).contains(y)).collect();
    assert!(both.tiles.len() > 2 && !ends.is_empty(), "the next page is seen: {:?}", both.tiles.iter().map(|t| t.rect).collect::<Vec<_>>());
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_file(file).unwrap();
}

/// A book of these chapters (their bodies), with a picture 40 px across beside them.
fn made(chapters: &[&str], css: &str) -> PathBuf {
    made_with(chapters, css, None)
}

/// With a navigation document of these lists.
fn made_with(chapters: &[&str], css: &str, nav: Option<&str>) -> PathBuf {
    use std::io::Write;
    let (dir, _) = library();
    let path = dir.join("made.epub");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
    let mut add = |name: &str, content: &[u8]| {
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(content).unwrap();
    };
    add("META-INF/container.xml", br#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="c.opf"/></rootfiles></container>"#);
    let (mut items, mut refs) = (String::new(), String::new());
    for (i, body) in chapters.iter().enumerate() {
        items += &format!(r#"<item id="c{i}" href="c{i}.xhtml" media-type="application/xhtml+xml"/>"#);
        refs += &format!(r#"<itemref idref="c{i}"/>"#);
        let page = format!(
            r#"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><head><title/><style>{css}</style></head><body>{body}</body></html>"#
        );
        add(&format!("c{i}.xhtml"), page.as_bytes());
    }
    if let Some(nav) = nav {
        items += r#"<item id="nav" href="nav.xhtml" properties="nav" media-type="application/xhtml+xml"/>"#;
        add("nav.xhtml", format!(r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title/></head><body>{nav}</body></html>"#).as_bytes());
    }
    add("c.opf", format!(
        r#"<package xmlns="http://www.idpf.org/2007/opf"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Made</dc:title><dc:language>en</dc:language></metadata><manifest>{items}</manifest><spine>{refs}</spine></package>"#
    ).as_bytes());
    let mut picture = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(40, 40).write_to(&mut picture, image::ImageFormat::Png).unwrap();
    add("p.png", picture.get_ref());
    add("s.css", b".linked { margin-top: 50px }");
    zip.finish().unwrap();
    path
}

#[test]
fn lines_are_made_up_as_browsers_do() {
    // The link's word has a capital, as in Springer's books.
    let text = r#"<link rel="styleSheet" type="text/css" href="s.css"/><div id="a">A</div><div id="b" class="linked">B</div>
        <div><span class="wide"></span></div><div id="c">C</div><div class="wide">x<span class="wide"></span></div><div id="d">D</div>
        <div><b id="e">E</b></div><div><span class="room"></span><b id="f">F</b></div><div><img id="g" src="p.png" alt=""/> a line with a picture</div>"#;
    let css = "div { margin: 0 } .wide { display: inline-block; width: 100% } .room { padding-left: 20px; margin-right: 5px; border-left: 3px }";
    let book = Arc::new(Book::open(&made(&[text], css)).unwrap());
    let mut page = Section::load(&book, 0, &style(), &readest_core::fonts::of(&Settings::default())).unwrap();
    let mut at = |id: &str| page.point_of_fragment(id).unwrap();
    let line = 16.0 * 1.4;
    let down = |a: (f32, f32), b: (f32, f32)| ((b.1 - a.1) * 10.0).round() / 10.0;
    let (a, b, c, d) = (at("a"), at("b"), at("c"), at("d"));
    assert_eq!(down(a, b), line + 50.0, "the sheet counts");
    assert_eq!((down(b, c) - line).round(), line.round(), "a line has its height with only an empty box on it");
    assert_eq!((down(c, d) - line).round(), (2.0 * line).round(), "and so has one after text");
    assert_eq!((at("f").0 - at("e").0).round(), 25.0, "a span keeps its room, without a border that isn't drawn");
}

#[test]
fn a_vertical_book_stands_upright() {
    let text = "<p>One two</p><p>Three</p><p style=\"margin-right: 30px\"><img src=\"p.png\" alt=\"\" width=\"80\" height=\"40\" style=\"object-fit: fill\"/></p>";
    let css = "body { -epub-writing-mode: vertical-rl } p { margin: 0; line-height: 40px }";
    let mut style = style();
    (style.settings.use_book_layout, style.settings.line_height) = (true, 1.0);
    let (ui, dir) = opened(made(&[text, text, text], css).to_str().unwrap(), style.clone());
    let page = ui.page();
    let tile = &page.tiles[0];
    assert!(page.vertical && page.rtl && page.size == (600.0, 800.0) && (tile.image.width, tile.image.height) == (600, 800));
    // The first line is at the right, and goes down: its words are under each other.
    let word = |x: f32, y: f32| {
        ui.0.send(Ask::SelectWord(x, y)).unwrap();
        ui.until(|t| if let Tell::Selection(s) = t { Some(s.map(|s| (s.text, s.rects[0]))) } else { None })
    };
    let near = ui.ask(Ask::Zoom(2., Some([(564., 30.); 2])));
    assert_eq!((near.aside, near.above, near.beyond), (564., 30., page.size));
    assert_eq!(word(564., 30.).unwrap().0, "One");
    ui.0.send(Ask::Deselect).unwrap();
    ui.until(|t| matches!(t, Tell::Selection(None)).then_some(()));
    let moved = ui.ask(Ask::Scroll(-40., 50.));
    assert_eq!((moved.aside, moved.above), (524., 80.));
    ui.ask(Ask::Zoom(1., None));
    let (one, at) = word(564.0, 30.0).unwrap();
    assert!(one == "One" && at.height > at.width && at.x > 540.0 && (at.y - 24.0).abs() < 1.0, "{one} {at:?}");
    let (two, below) = word(564.0, at.y + at.height + 12.0).unwrap();
    assert!(two == "two" && below.x == at.x && below.y > at.y + at.height, "{two} {below:?}");
    let (three, beside) = word(524.0, 30.0).unwrap();
    assert!(three == "Three" && (at.x - beside.x - 40.0).abs() < 1.0, "{three} {beside:?}");
    // An underline goes along the words, at their left; it is kept as it stands, in parts of their box.
    let under: Vec<Dot> = (0..20).map(|i| Dot { x: f64::from(at.x) - 3.0, y: f64::from(at.y + 2.0 + (below.y + below.height - at.y - 4.0) * i as f32 / 19.0), force: None }).collect();
    let drawn = ui.ask(Ask::Draw(under, false, "#ff0000".into(), 3.0)).ink.first().expect("ink").1;
    assert!((drawn.x + drawn.width / 2.0 - at.x + 3.0).abs() < 2.0 && (drawn.y - at.y).abs() < 4.0 && drawn.height > below.y - at.y, "{at:?} {drawn:?}");
    let mut large = style.clone();
    large.settings.default_font_size *= 1.5;
    let moved = ui.ask(Ask::Style(Box::new(large))).ink.first().expect("ink").1;
    assert!(moved.height > drawn.height * 1.2 && moved.width < 12.0, "{drawn:?} {moved:?}");
    ui.ask(Ask::Style(Box::new(style.clone())));
    // A picture stands as it is in the book, 30 px to the left of the line before it.
    let black = |x: usize, y: usize| tile.image.pixels[(y * 600 + x) * 4..][..4] == [0, 0, 0, 255];
    let all: Vec<(usize, usize)> = (0..800).flat_map(|y| (0..600).map(move |x| (x, y))).filter(|&(x, y)| x < 500 && black(x, y)).collect();
    let (left, right) = (all.iter().map(|p| p.0).min().unwrap(), all.iter().map(|p| p.0).max().unwrap());
    let (top, bottom) = (all.iter().map(|p| p.1).min().unwrap(), all.iter().map(|p| p.1).max().unwrap());
    assert_eq!((right - left + 1, bottom - top + 1, top), (80, 40, 24));
    assert!((455..=475).contains(&right), "{left} {right}");
    // The next page is the next chapter; and in a strip the lines go on to the left.
    assert!(ui.ask(Ask::Turn(1)).progress > page.progress);
    style.settings.scrolled = true;
    let strip = ui.ask(Ask::Style(Box::new(style.clone())));
    let back = ui.ask(Ask::Scroll(50.0, 0.0));
    let (from, to) = (strip.scrolls.unwrap().0, back.scrolls.unwrap().0);
    assert!(strip.sideways && strip.rtl && from > 10.0 && (from - to - from.min(50.0)).abs() < 1.0, "{from} {to}");
    let first = |p: &Page<Arc<Image>>| p.tiles.iter().map(|t| t.rect.x + t.rect.width).fold(f32::MIN, f32::max);
    assert!(first(&back) < first(&strip) || back.tiles.len() > strip.tiles.len());
    let near = ui.ask(Ask::Zoom(2., Some([(300., 200.); 2])));
    assert!(near.sideways && near.vertical && near.aside == 200.);
    let moved = ui.ask(Ask::Scroll(-15., 40.));
    assert_eq!(moved.aside, 240.);
    assert!((moved.scrolls.unwrap().0 - near.scrolls.unwrap().0 - 15.).abs() < 1.);
    ui.ask(Ask::Zoom(1., None));
    // The reader can have it as any other.
    style.settings.writing_mode = "horizontal-tb".into();
    let page = ui.ask(Ask::Style(Box::new(style)));
    assert!(!page.vertical && !page.rtl && page.size == (600.0, 800.0));
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_chapter_that_goes_across_does_so_in_a_vertical_book() {
    let down = "<p>One two</p><p>Three</p>";
    let across = "<style>body { -epub-writing-mode: horizontal-tb !important }</style><p>Alpha beta</p><p><a id=\"n\" href=\"https://a.test/\">Gamma</a></p>".to_owned() + &"<p>more of it</p>".repeat(60);
    let css = "body { -epub-writing-mode: vertical-rl } p { margin: 0; line-height: 40px }";
    let mut style = style();
    (style.settings.use_book_layout, style.settings.line_height) = (true, 1.0);
    let (ui, dir) = opened(made(&[down, down, down, &across], css).to_str().unwrap(), style);
    ui.page();
    ui.ask(Ask::Turn(1));
    ui.ask(Ask::Turn(1));
    let page = ui.ask(Ask::Turn(1));
    let image = &page.tiles[0].image;
    assert!(page.vertical && page.size == (600.0, 800.0) && (image.width, image.height) == (600, 800));
    let word = |x: f32, y: f32| {
        ui.0.send(Ask::SelectWord(x, y)).unwrap();
        ui.until(|t| if let Tell::Selection(s) = t { Some(s.map(|s| (s.text, s.rects[0]))) } else { None })
    };
    // Where the first letters are, as they are painted.
    let ink = |x: usize, y: usize| { let p = &image.pixels[(y * 600 + x) * 4..][..4]; p[3] > 128 && p[0] < 100 };
    let top = (0..800).find(|&y| (0..600).any(|x| ink(x, y))).unwrap();
    let left = (0..600).find(|&x| (top..top + 20).any(|y| ink(x, y))).unwrap();
    let (alpha, at) = word(left as f32 + 4.0, top as f32 + 6.0).unwrap();
    assert!(alpha == "Alpha" && at.width > at.height && (at.x - left as f32).abs() < 3.0, "{alpha} {at:?} {left} {top}");
    let (beta, beside) = word(at.x + at.width + 14.0, at.y + at.height / 2.0).unwrap();
    assert!(beta == "beta" && beside.y == at.y && beside.x > at.x + at.width, "{beta} {beside:?}");
    let (gamma, below) = word(at.x + 5.0, at.y + at.height / 2.0 + 40.0).unwrap();
    assert!(gamma == "Gamma" && (below.y - at.y - 40.0).abs() < 1.0 && below.x == at.x, "{gamma} {below:?}");
    // It has more pages, whose text is in the same places.
    let next = ui.ask(Ask::Turn(1));
    assert!(next.progress > page.progress);
    let (more, there) = word(at.x + 5.0, at.y + at.height / 2.0).unwrap();
    assert!(more == "more" && (there.x - at.x).abs() < 1.0 && there.width > there.height, "{more} {there:?}");
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_a_link_to_another_passage_marks_the_jump_as_linked() {
    let path = made(&[r#"<p><a href="c1.xhtml#start" id="here">Next passage</a></p>"#, r#"<p id="start">Destination</p>"#], "");
    let book = Arc::new(Book::open(&path).unwrap());
    let mut page = Section::load(&book, 0, &style(), &readest_core::fonts::of(&Settings::default())).unwrap();
    let (x, y) = page.point_of_fragment("here").unwrap();
    let (ui, dir) = opened(path.to_str().unwrap(), style());
    let first = ui.page();
    let rect = first.tiles[0].rect;
    let next = ui.ask(Ask::Tap(rect.x + x + 1., rect.y + y + 1.));
    assert!(next.linked && next.jumps == first.jumps + 1 && next.back.is_some());
    let home = ui.ask(Ask::Number(1));
    assert!(!home.linked && home.jumps > next.jumps);
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn links_to_notes_show_the_note_alone() {
    let text = r##"<p>One<a epub:type="noteref" href="#a1" id="r1">1</a></p><aside epub:type="footnote" id="a1"><p>The first note.</p></aside>
        <p>Two<sup><a href="c1.xhtml#n2" id="r2">2</a></sup></p><div><div><p>Three <a href="c1.xhtml#n3" id="r3">[3]</a></p></div></div>
        <p>Four <a class="footnote" href="c1.xhtml#n4" id="r4">four</a></p><p>See <a href="c1.xhtml#n2" id="r5">the notes</a>.</p>
        <p>Pages <a href="c1.xhtml#n2" id="r6">1</a>, <a href="c1.xhtml#n2">2</a>, <a href="c1.xhtml#n2">3</a></p>
        <p>Word<a epub:type="glossref" href="c1.xhtml#g" id="r7">*</a></p>"##;
    let notes = r##"<h1>Notes</h1><p id="n2"><a href="c0.xhtml#r2">2</a>. The second.</p><p id="n3"><a href="c0.xhtml#r3">3</a>. The third.</p>
        <p>It goes on.</p><ol><li>Not this.</li><li id="n4"><p>The fourth. <a href="c0.xhtml#r4">↩</a></p></li></ol>
        <dl><dt id="g">Word</dt><dd>What it means.</dd><dt>Other</dt><dd>Something else.</dd></dl>"##;
    let book = Arc::new(Book::open(&made(&[text, notes], "")).unwrap());
    let (style, fonts) = (style(), readest_core::fonts::of(&Settings::default()));
    let mut page = Section::load(&book, 0, &style, &fonts).unwrap();
    let mut says = |id: &str| {
        let at = page.point_of_fragment(id).unwrap();
        let link = page.link_at(page.tile_of(at), at.0 + 1.0, at.1 + 1.0).unwrap();
        let Some(Link::Book(path, fragment)) = page.link(link) else { panic!("{id}") };
        let reference = page.reference(link);
        if !reference.is_note() {
            return None;
        }
        let section = book.spine.iter().position(|s| s.path == path).unwrap();
        let note = Section::note(&book, &Noted::Link { section, fragment, reference }, &style, &fonts, 300.0).unwrap()?;
        let end = note.strip().0;
        // From the first letter to the last, inside the room around them.
        let (from, to) = (note.place_at(0, 17.0, 20.0).unwrap(), note.place_at(0, 283.0, end - 20.0).unwrap());
        Some(note.text_of(from, to))
    };
    let some = |text: &str| Some(text.to_owned());
    assert_eq!(says("r1"), some("The first note."), "hidden in the text");
    assert_eq!(says("r2"), some("2. The second."), "above the line");
    assert_eq!(says("r4"), some("The fourth. ↩"), "an item of a list");
    assert_eq!(says("r7"), some("Word\nWhat it means."), "a word explained");
    // A plain number is one when no others are near it. The paragraph after the note is more of it.
    assert_eq!(says("r3"), some("3. The third.\nIt goes on."));
    assert_eq!((says("r5"), says("r6")), (None, None), "a link in the text, and a list of pages");
}

#[test]
fn a_page_the_book_has_begin_anew_begins_the_screen() {
    let text = r#"<p>First.</p><h2 class="new">Second</h2><p>Text.</p><p class="new">Third.</p><p>A picture <img src="p.png"/> in a line.</p>"#;
    let path = made(&[text], ".new { page-break-before: always }");
    let book = Arc::new(Book::open(&path).unwrap());
    let section = Section::load(&book, 0, &style(), &readest_core::fonts::of(&Settings::default())).unwrap();
    assert_eq!((0..section.tiles()).map(|t| section.begins(t)).collect::<Vec<_>>(), [false, true, true]);
    // A picture in a line is as high as the letters: the line is no higher than the others.
    let mut scrolled = style();
    scrolled.settings.scrolled = true;
    let line = |body: &str| Section::load(&Arc::new(Book::open(&made(&[body], "")).unwrap()), 0, &scrolled, &readest_core::fonts::of(&Settings::default())).unwrap().strip().0;
    assert!(line(r#"<p>A picture <img src="p.png"/> in a line.</p>"#) < line("<p>One line.</p>") + 4.0);

    // Two columns: each of the three is a screen of its own, there and back.
    let mut wide = style();
    wide.width = 1200.0;
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, &path).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let ui = open(&mut shelf, &hash, wide);
    assert_eq!(ui.page().tiles.len(), 1);
    assert_eq!((ui.ask(Ask::Turn(1)).tiles.len(), ui.ask(Ask::Turn(1)).tiles.len()), (1, 1));
    let last = ui.ask(Ask::Fraction(1.0));
    assert_eq!(last.number, last.numbers, "the end is the last page");
    let back = ui.ask(Ask::Turn(-1));
    assert!(back.tiles.len() == 1 && back.progress > 0.0 && ui.ask(Ask::Turn(-1)).progress == 0.0);
}

#[test]
fn search_finds_words_and_leads_to_them() {
    let (mut chapters, mut results) = (Vec::new(), Vec::new());
    let query = |text: &str| search::Query::new(text, &search::Rules::default()).unwrap();
    search::search(Path::new(ALICE), &query("white  RABBIT"), None, search::MOST, true, |chapter, _| {
        if let Some(c) = chapter {
            chapters.push(c.section);
            results.extend(c.found);
        }
        true
    }).unwrap();
    assert!(chapters.len() > 4 && results.len() > 15);
    assert!(results.iter().all(|f| f.parts[0].0.eq_ignore_ascii_case("white rabbit") && !f.after.is_empty()));
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let ui = open(&mut shelf, &hash, style());
    ui.page();
    for found in [&results[0], &results[12]] {
        let page = ui.ask(Ask::Go(found.spot.clone().unwrap()));
        assert!(!page.found.is_empty() && page.found[0].width > 60.0, "{:?}", page.found);
    }
    // All of them are marked, and the page says which of them it has.
    let all: Vec<_> = chapters.iter().flat_map(|&s| results.iter().filter(move |f| matches!(&f.spot, Some(Spot::Cfi(c)) if readest_core::cfi::section(c) == Some(s)))).map(|f| (readest_core::cfi::section(match &f.spot { Some(Spot::Cfi(c)) => c, _ => "" }).unwrap(), f.marked())).collect();
    assert_eq!(all.len(), results.len());
    let page = ui.ask(Ask::Results(Arc::new(all)));
    assert!(page.results.is_some_and(|(a, b)| a <= 12 && 12 <= b) && !page.found.is_empty(), "{:?}", page.results);
    assert!(ui.ask(Ask::Results(Arc::default())).found.is_empty());
    ui.close();
    // The library's own copy is searched by the texts kept beside it.
    let own = dir.join("Books").join(&hash).join("book.epub");
    for kept in [false, true] {
        assert_eq!(own.with_file_name("text.json").exists(), kept);
        let mut count = 0;
        search::search(&own, &query("white rabbit"), None, search::MOST_OF_ONE, false, |c, _| { count += c.map_or(0, |c| c.found.len()); true }).unwrap();
        assert_eq!(count, results.len());
    }
    assert_eq!(search::spot_of(&own, chapters[0], results[0].range.clone()), results[0].spot);
    let mut pages = Vec::new();
    search::search(Path::new(PAPER), &query("paper title"), None, search::MOST, true, |chapter, _| {
        if let Some(c) = chapter {
            pages.push((c.section, matches!(c.found[0].spot, Some(Spot::Letters(p, _)) if p == c.section)));
        }
        true
    }).unwrap();
    assert_eq!(pages[0], (0, true));
    drop(shelf); // it saves
    std::fs::remove_dir_all(dir).unwrap();
}

/// A voice that says each sentence in the same second, and a device a hundred times as fast as one is.
fn voicing(asked: Arc<std::sync::Mutex<Vec<(String, String)>>>) -> Voicing { voicing_at(asked, 200) }

/// 10 milliseconds of sound take so many microseconds.
fn voicing_at(asked: Arc<std::sync::Mutex<Vec<(String, String)>>>, takes: u64) -> Voicing {
    let say = move |text: &str, _: &str, voice: &str| {
        asked.lock().unwrap().push((text.to_owned(), voice.to_owned()));
        if text.starts_with("Oh dear! Oh") { return Err(Trouble::Skip) }
        let words: Vec<_> = text.split_whitespace().map(|w| w.trim_matches(|c: char| !c.is_alphanumeric())).filter(|w| !w.is_empty()).collect();
        let each = 1.0 / words.len() as f32;
        Ok(Said {
            sound: include_bytes!("data/voice.mp3").to_vec(),
            words: words.iter().enumerate().map(|(i, w)| Word { at: 0.3 + i as f32 * each, text: w.to_string() }).collect(),
        })
    };
    let device = move |mut fill: Box<dyn FnMut(&mut [f32]) + Send>, _| {
        let on = Arc::new(());
        let weak = Arc::downgrade(&on);
        std::thread::spawn(move || {
            let mut out = [0.0; 240];
            while weak.strong_count() > 0 {
                fill(&mut out);
                std::thread::sleep(Duration::from_micros(takes));
            }
        });
        Ok((24_000, Box::new(on) as Box<dyn Send>))
    };
    Voicing {
        say: Arc::new(say), device: Box::new(device), pace: Pace { rate: 1.0, sentence_gap: 0.15, paragraph_gap: 0.3 },
        voices: [("en".to_owned(), "en-GB-OliverNeural".to_owned())].into(), pause_after: false, by_word: true, hides: true, selection: false, goes_on: false, narrated: false, paired: None, skips: Default::default(),
    }
}

impl Ui {
    fn heard(&self, want: impl Fn(&Heard) -> bool) -> Heard {
        self.until(|t| if let Tell::Aloud(Some(h)) = t { want(&h).then_some(*h) } else { None })
    }
}

#[test]
fn a_book_is_read_aloud() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let ui = open(&mut shelf, &hash, style());
    ui.page();
    let chapter = ui.ask(Ask::Contents(2));
    let asked = Arc::default();
    ui.0.send(Ask::Aloud(Aloud::Start(Box::new(voicing(Arc::clone(&asked)))))).unwrap();
    // The page is turned after the voice, and what is heard is on it.
    let (mut spoken, mut hides, mut pages) = (0, 0, vec![chapter.number]);
    while pages.len() < 4 {
        ui.until(|t| match t {
            Tell::Page(p) => {
                assert!(!p.spoken.is_empty(), "page {} shows what is heard", p.number);
                (p.number != *pages.last().unwrap()).then(|| pages.push(p.number))
            }
            Tell::Spoken(r, ahead) => {
                spoken += (r.len() == 1) as usize;
                // A word that is heard isn't hidden; before its first, all of a sentence is.
                let hidden = |r: &readest_core::section::Rect| ahead.iter().any(|(a, _)| a.contains(r.x + r.width / 2.0, r.y + r.height / 2.0));
                let n = r.iter().filter(|r| hidden(r)).count();
                assert!(n == 0 || n == r.len(), "{r:?} {ahead:?}");
                hides += (!ahead.is_empty()) as usize;
                Some(())
            }
            _ => None,
        });
    }
    assert!(pages.windows(2).all(|w| w[1] > w[0]) && spoken > 50 && hides > 50, "{pages:?} {spoken} {hides}");
    let first = asked.lock().unwrap()[..3].to_vec();
    assert!(first.iter().all(|a| a.1 == "en-GB-OliverNeural") && !first[1].0.contains("  "), "{first:?}");
    let heard = ui.heard(|h| h.playing && h.at > 0.0);
    assert!(heard.all > heard.ready && heard.ready >= heard.at && !heard.away, "{heard:?}");

    // Somewhere else in the book it goes on without the page, and that comes back when asked.
    ui.ask(Ask::Turn(-1));
    ui.ask(Ask::Turn(-1));
    assert!(ui.heard(|h| h.away).playing);
    ui.0.send(Ask::Aloud(Aloud::Back)).unwrap();
    ui.heard(|h| !h.away);

    ui.0.send(Ask::Aloud(Aloud::Toggle)).unwrap();
    let still = ui.heard(|h| !h.playing);
    for (on, sentence) in [(true, true), (true, false), (false, true), (false, false)] {
        ui.0.send(Ask::Aloud(Aloud::Step { on, sentence })).unwrap();
        let now = ui.heard(|h| !h.playing);
        assert!(if on { now.at >= still.at } else { true }, "{now:?} {still:?}");
    }
    // What is read can be highlighted, a sentence or its paragraph.
    for paragraph in [false, true] {
        ui.0.send(Ask::Aloud(Aloud::Mark { paragraph, style: "highlight".into(), color: "yellow".into() })).unwrap();
    }
    let notes = ui.until(|t| match t { Tell::Notes(n) if n.iter().filter(|n| n.kind == "annotation").count() >= 2 => Some(n), _ => None });
    let mut long: Vec<usize> = notes.iter().rev().take(2).filter_map(|n| n.text.as_ref()).map(|t| t.len()).collect();
    long.sort();
    assert!(long[0] > 10 && long[1] >= long[0], "{long:?}");
    // Another size of the letters: the same sentence is marked where it is now.
    let mut large = style();
    large.settings.default_font_size *= 1.4;
    ui.0.send(Ask::Style(Box::new(large))).unwrap();
    ui.until(|t| match t { Tell::Page(p) if !p.spoken.is_empty() => Some(()), Tell::Spoken(r, _) if !r.is_empty() => Some(()), _ => None });
    // On to the next chapter, unless the timer ends it with this one.
    ui.0.send(Ask::Aloud(Aloud::Timer(Timer::Minutes(30)))).unwrap();
    ui.0.send(Ask::Aloud(Aloud::SleepBookmarks(true))).unwrap();
    ui.0.send(Ask::Aloud(Aloud::SleepBookmarks(false))).unwrap();
    ui.0.send(Ask::Aloud(Aloud::SleepBookmarks(true))).unwrap();
    let is_timer = |note: &Note, label: &str| {
        note.kind == "bookmark" && note.text.as_deref().is_some_and(|text| text.starts_with(label))
    };
    ui.until(|t| match t {
        Tell::Notes(n) if n.iter().any(|n| is_timer(n, "Started sleep timer at ")) => Some(()),
        _ => None,
    });
    // Changing the deadline keeps the original start bookmark.
    ui.0.send(Ask::Aloud(Aloud::Timer(Timer::ChapterEnd))).unwrap();
    ui.0.send(Ask::Aloud(Aloud::Seek(still.all - 4.0))).unwrap();
    ui.0.send(Ask::Aloud(Aloud::Toggle)).unwrap();
    let marks = ui.until(|t| match t {
        Tell::Notes(n) if n.iter().any(|n| is_timer(n, "Sleep timer ended at ")) => Some(n),
        _ => None,
    });
    assert_eq!(marks.iter().filter(|n| is_timer(n, "Started sleep timer at ")).count(), 1);
    assert_eq!(marks.iter().filter(|n| is_timer(n, "Sleep timer ended at ")).count(), 1);
    let (start, end) = ui.until(|t| match t { Tell::SleepEnded(a, b) => Some((a, b)), _ => None });
    ui.until(|t| matches!(t, Tell::Aloud(None)).then_some(()));
    assert_ne!(start, end);
    ui.ask(Ask::Go(start));
    ui.ask(Ask::Go(end));
    ui.close();
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

fn write_epub(file: &Path, all: &[(&str, Vec<u8>)]) {
    let mut zip = zip::ZipWriter::new(std::fs::File::create(file).unwrap());
    for (name, bytes) in all {
        zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
        std::io::Write::write_all(&mut zip, bytes).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn a_table_wider_than_the_page_scrolls_in_place() {
    let (dir, _) = library();
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("wide.epub");
    let row = |r: usize, n: usize| format!("<tr>{}</tr>", (0..n).map(|i| format!("<td>unbreakable{r}x{i}</td>")).collect::<String>());
    let rows = |count: usize, n: usize| (0..count).map(|r| row(r, n)).collect::<String>();
    let page = format!(r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title></head><body><p>Before.</p><table>{}</table><p>Between.</p><table id="w">{}</table><p id="after">After it.</p></body></html>"#, rows(2, 2), rows(3, 20));
    write_epub(&file, &[
        ("META-INF/container.xml", br#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="p.opf"/></rootfiles></container>"#.to_vec()),
        ("p.opf", br#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Wide</dc:title></metadata><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#.to_vec()),
        ("a.xhtml", page.into_bytes()),
    ]);
    let book = Arc::new(Book::open(&file).unwrap());
    let mut section = Section::load(&book, 0, &style(), &readest_core::fonts::of(&Settings::default())).unwrap();
    let all = section.wide(0);
    let [w] = &all[..] else { panic!("one of the two is wide: {all:?}") };
    assert!(w.beyond.0 > 500.0 && w.beyond.1 < 1.0 && w.rect.x >= 0.0 && w.rect.x + w.rect.width <= style().width, "{w:?}");
    // What is after it is where it was, for a CFI, too.
    let after = section.block_of("after").unwrap();
    assert!(section.cfi(after.0, after.1).unwrap().contains("/4/10[after]"), "{:?}", section.cfi(after.0, after.1));
    // The last word of a row comes into sight, and the first goes.
    let (first, _) = section.word_at(0, w.rect.x + 20.0, w.rect.y + 12.0).unwrap();
    let last = section.paint(0);
    assert_eq!(section.slide(0, (99_999.0, 0.0)), Some(0..=0));
    assert_eq!(section.slide(0, (10.0, 0.0)), None);
    assert!(section.wide(0)[0].at.0 > 500.0 && section.paint(0).pixels != last.pixels);
    let end = readest_core::cfi::Place { offset: first.offset + 5, ..first };
    assert!(section.rects(0, first, end).is_empty());
    let (a, b) = section.word_at(0, w.rect.x + w.rect.width - 40.0, w.rect.y + 12.0).unwrap();
    assert_eq!(section.text_of(a, b), "unbreakable0x19");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_book_is_read_by_its_own_narrator() {
    let (dir, mut shelf) = library();
    let file = dir.join("told.epub");
    let page = |inside: &str| format!(r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title></head><body>{inside}</body></html>"#).into_bytes();
    let par = |id: &str, from: f32, to: f32| format!(r#"<par><text src="two.xhtml#{id}"/><audio src="voice.mp3" clipBegin="{from}s" clipEnd="{to}s"/></par>"#);
    write_epub(&file, &[
        ("META-INF/container.xml", br#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="p.opf"/></rootfiles></container>"#.to_vec()),
        ("p.opf", br#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Told</dc:title><dc:language>en</dc:language></metadata>
            <manifest><item id="a" href="one.xhtml" media-type="application/xhtml+xml"/><item id="b" href="two.xhtml" media-type="application/xhtml+xml" media-overlay="s"/>
            <item id="s" href="two.smil" media-type="application/smil+xml"/><item id="v" href="voice.mp3" media-type="audio/mpeg"/></manifest><spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#.to_vec()),
        ("one.xhtml", page("<p>Nobody reads this page to you.</p>")),
        ("two.xhtml", page(r#"<p><span id="x">The first <i>words</i></span> <span id="y">and the rest.</span></p><p>Not recorded.</p><p id="z">Another paragraph.</p>"#)),
        ("two.smil", format!(r#"<smil xmlns="http://www.w3.org/ns/SMIL"><body>{}{}{}</body></smil>"#, par("x", 0.0, 0.4), par("y", 0.4, 0.8), par("z", 0.8, 1.2)).into_bytes()),
        ("voice.mp3", include_bytes!("data/voice.mp3").to_vec()),
    ]);
    let book = library::copy_in(&dir, &file).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let ui = open(&mut shelf, &hash, style());
    let asked: Arc<std::sync::Mutex<Vec<(String, String)>>> = Arc::default();
    let start = |narrated: bool, goes_on: bool| ui.0.send(Ask::Aloud(Aloud::Start(Box::new(Voicing { narrated, goes_on, ..voicing_at(Arc::clone(&asked), 10_000) })))).unwrap();
    // The page nobody reads is passed over, and no voice is asked.
    start(true, false);
    let heard = ui.heard(|h| h.line == 1);
    assert_eq!((heard.voice, &*heard.lines, (heard.all * 10.0).round()), ("media-overlay", &["The first words", "and the rest.", "Another paragraph."].map(str::to_owned).to_vec(), 12.0));
    assert!(asked.lock().unwrap().is_empty());
    // With another voice it goes on from there, by sentences.
    start(false, true);
    ui.heard(|h| h.voice == "en-GB-OliverNeural" && !h.waits);
    assert_eq!(asked.lock().unwrap()[0].0, "The first words and the rest.");
    ui.close();
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_book_is_read_by_a_recording_it_is_paired_with() {
    use readest_core::speech::paired::{self, Pair};
    let (dir, mut shelf) = library();
    let file = dir.join("bare.epub");
    let page = |inside: &str| format!(r#"<html xmlns="http://www.w3.org/1999/xhtml"><head><title>T</title></head><body>{inside}</body></html>"#).into_bytes();
    write_epub(&file, &[
        ("META-INF/container.xml", br#"<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="p.opf"/></rootfiles></container>"#.to_vec()),
        ("p.opf", br#"<package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>Bare</dc:title><dc:language>en</dc:language></metadata>
            <manifest><item id="a" href="one.xhtml" media-type="application/xhtml+xml"/><item id="b" href="two.xhtml" media-type="application/xhtml+xml"/><item id="n" href="nav.xhtml" properties="nav" media-type="application/xhtml+xml"/></manifest>
            <spine><itemref idref="a"/><itemref idref="b"/></spine></package>"#.to_vec()),
        ("nav.xhtml", br##"<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops"><body><nav epub:type="toc"><ol><li><a href="one.xhtml">Before</a></li><li><a href="two.xhtml#x">One</a></li><li><a href="two.xhtml#y">Two</a></li></ol></nav></body></html>"##.to_vec()),
        ("one.xhtml", page("<p>Nobody recorded this page.</p>")),
        ("two.xhtml", page(r#"<h2 id="x">One</h2><p>Twelve letters.</p><h2 id="y">Two</h2><p>It is not recorded.</p>"#)),
    ]);
    let book = library::copy_in(&dir, &file).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let sound = dir.join("voice.mp3");
    std::fs::write(&sound, include_bytes!("data/voice.mp3")).unwrap();
    let mut pairing = paired::read(vec![sound], 0).unwrap();
    let all = pairing.files[0].duration;
    assert!(all > 1.0 && pairing.chapters.len() == 1 && pairing.chapters[0].label == "voice", "{pairing:?}");
    pairing.mappings = vec![Pair { ebook_chapter_id: "two.xhtml#x".into(), audio_chapter_id: pairing.chapters[0].id.clone() }];
    let ui = open(&mut shelf, &hash, style());
    let shelf = shelf.shared();
    paired::keep(&shelf, &hash, Some(pairing)).unwrap();
    let kept = paired::of(&shelf, &hash).unwrap();
    let folder = library::lock(&shelf).book_dir(&hash).parent().unwrap().to_owned();
    assert!(folder.join(&kept.files[0].path).is_file());
    let asked: Arc<std::sync::Mutex<Vec<(String, String)>>> = Arc::default();
    ui.0.send(Ask::Aloud(Aloud::Start(Box::new(Voicing { narrated: true, paired: Some((kept, folder.clone(), None)), ..voicing_at(Arc::clone(&asked), 10_000) })))).unwrap();
    // Only the chapter that is paired, whose sentences share the recording.
    let heard = ui.heard(|h| h.line == 1);
    assert_eq!((heard.voice, &*heard.lines), ("media-overlay", &["One", "Twelve letters."].map(str::to_owned).to_vec()));
    assert!((heard.all as f64 - all).abs() < 0.01 && asked.lock().unwrap().is_empty());
    ui.close();
    paired::keep(&shelf, &hash, None).unwrap();
    assert!(paired::of(&shelf, &hash).is_none() && std::fs::read_dir(folder.join(&hash).join("audiobook")).unwrap().next().is_none());
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_pdf_is_read_aloud() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(PAPER)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let ui = open(&mut shelf, &hash, style());
    ui.page();
    let asked = Arc::default();
    ui.0.send(Ask::Aloud(Aloud::Start(Box::new(voicing(Arc::clone(&asked)))))).unwrap();
    ui.heard(|h| h.playing && h.at > 0.);
    // Off by default. Canceling at the same location leaves only the
    // manual bookmark, then one timestamp when the option is enabled.
    for timer in [Timer::Minutes(30), Timer::Off] {
        ui.0.send(Ask::Aloud(Aloud::Timer(timer))).unwrap();
    }
    ui.0.send(Ask::Bookmark).unwrap();
    let manual = ui.until(|t| match t {
        Tell::Notes(n) if !n.is_empty() => { assert_eq!(n.len(), 1); Some(n[0].id.clone()) }
        _ => None,
    });
    ui.0.send(Ask::Aloud(Aloud::SleepBookmarks(true))).unwrap();
    ui.0.send(Ask::Aloud(Aloud::Timer(Timer::Minutes(30)))).unwrap();
    let marks = ui.until(|t| match t { Tell::Notes(n) if n.len() > 1 => Some(n), _ => None });
    assert_eq!(marks.len(), 2);
    assert!(marks.iter().any(|n| n.id == manual));
    let start = marks.iter().find(|n| n.id != manual).unwrap();
    assert!(start.text.as_deref().unwrap().starts_with("Started sleep timer at "));
    let [page, a, b]: [usize; 3] = serde_json::from_value(start.rest["pdfRanges"][0].clone()).unwrap();
    assert!(page == 0 && a < b);
    ui.0.send(Ask::Aloud(Aloud::Timer(Timer::Off))).unwrap();
    // To the end of its two pages, where it stops by itself.
    let mut last = 1;
    ui.until(|t| match t {
        Tell::Page(p) => { last = p.number; None }
        Tell::SleepEnded(..) => panic!("canceled timer expired"),
        Tell::Notes(n) => { assert_eq!(n.len(), 2); None }
        Tell::Aloud(None) => Some(()),
        _ => None,
    });
    assert_eq!(last, 2);
    assert_eq!(ui.ask(Ask::Go(Spot::Note(start.id.clone()))).number, 1);
    let asked = asked.lock().unwrap();
    assert!(asked.len() > 40 && asked.iter().any(|a| a.0.contains("The abstract should appear at the top of the left")), "{:?}", &asked[..4]);
    ui.close();
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A PDF of these pages, each of lines with a size and a place, from its top left corner.
fn printed(pages: &[Vec<(f32, f32, f32, String)>]) -> PathBuf {
    printed_with(pages, |_| String::new())
}

fn printed_with(pages: &[Vec<(f32, f32, f32, String)>], extra: impl Fn(usize) -> String) -> PathBuf {
    let mut objects = vec!["<< /Type /Catalog /Pages 2 0 R >>".to_owned(), String::new(), "<< /Type /Font /Subtype /Type1 /BaseFont /Times-Roman >>".to_owned()];
    let mut kids = String::new();
    for (i, page) in pages.iter().enumerate() {
        let mut text: String = page.iter().map(|(size, x, y, words)| format!("BT /F {size} Tf {x} {} Td ({}) Tj ET\n", 700.0 - y, words.replace('(', "\\(").replace(')', "\\)"))).collect();
        text += &extra(i);
        kids += &format!("{} 0 R ", objects.len() + 1);
        objects.push(format!("<< /Type /Page /Parent 2 0 R /MediaBox [0 0 450 700] /Contents {} 0 R /Resources << /Font << /F 3 0 R >> >> >>", objects.len() + 2));
        objects.push(format!("<< /Length {} >>\nstream\n{text}\nendstream", text.len()));
    }
    objects[1] = format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len());
    let (mut out, mut places) = ("%PDF-1.4\n".to_owned(), Vec::new());
    for (i, object) in objects.iter().enumerate() {
        places.push(out.len());
        out += &format!("{} 0 obj\n{object}\nendobj\n", i + 1);
    }
    let start = out.len();
    out += &format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1);
    places.iter().for_each(|p| out += &format!("{p:010} 00000 n \n"));
    out += &format!("trailer << /Size {} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n", objects.len() + 1);
    let path = library().0.join("printed.pdf");
    std::fs::write(&path, out).unwrap();
    path
}

#[test]
fn an_imprint_above_a_numbered_header_does_not_hide_the_first_paragraph() {
    let pages = (1..=7).map(|number| {
        let mut lines = vec![(8., 60., 28., "Draft edition".into())];
        if number == 4 {
            lines.push((20., 60., 82., "4".into()));
        } else if number != 6 {
            lines.push((9., 60., 82., format!("Running title / {number}")));
        }
        lines.push((12., 60., 110., "Repeated opening words.".into()));
        lines.extend((0..20).map(|i| (12., 60., 145. + i as f32 * 16., format!("The station recorded sample {i}."))));
        lines
    }).collect::<Vec<_>>();
    let path = printed(&pages);
    let book = pdf::reflow::book(Arc::new(Pdf::open(&path).unwrap()), Default::default());
    for i in 0..pages.len() {
        let html = String::from_utf8(book.read(&format!("{i}/page.xhtml")).unwrap()).unwrap();
        assert!(!html.contains("Draft edition") && !html.contains("Running title"), "{html}");
        assert!(html.contains("Repeated opening words."), "{html}");
    }
    drop(book);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn numbered_notes_that_count_up_with_pages_are_not_footers() {
    let pages = (1..=5).map(|number| {
        let mut lines = (0..20).map(|i| (12., 60., 65. + i as f32 * 16., format!("Observation {i} was recorded at the station."))).collect::<Vec<_>>();
        lines.extend([
            (12., 60., 470., "This is a reliable observation.".into()),
            (7., 202., 466., number.to_string()),
            (12., 212., 470., "It was repeated.".into()),
            (8., 60., 30., format!("Field journal | {}", number + 10)),
        ]);
        if number % 2 == 0 {
            lines.push((8., 60., 590., format!("{number} A short citation (1985,")));
            lines.push((8., 60., 600., "12); another record.".into()));
        } else {
            lines.push((8., 60., 600., format!("{number} A short citation.")));
        }
        lines
    }).collect::<Vec<_>>();
    let path = printed(&pages);
    let book = pdf::reflow::book(Arc::new(Pdf::open(&path).unwrap()), Default::default());
    for i in 0..pages.len() {
        let html = String::from_utf8(book.read(&format!("{i}/page.xhtml")).unwrap()).unwrap();
        assert_eq!(html.matches("A short citation").count(), 1);
        if i % 2 == 1 { assert!(html.contains("citation (1985, 12); another record."), "{html}"); }
        assert!(html.contains(&format!("href=\"#note-{}\"", i + 1)));
        assert!(!html.contains("Field journal"));
    }
    drop(book);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn reflow_anchors_follow_the_printed_marker_and_leave_unmatched_notes_alone() {
    use pdf::reflow::{Notes, Options, book};
    let mut lines = (0..24).map(|i| (12., 60., 65. + i as f32 * 16., format!("Observation {i} was recorded at the station."))).collect::<Vec<_>>();
    lines.extend([
        (12., 60., 470., "This is a reliable observation.".into()),
        (7., 202., 466., "17".into()),
        (12., 212., 470., "It was repeated.".into()),
        (9., 60., 570., "17 The first record is complete.".into()),
        (9., 60., 582., "18 Another record is incomplete.".into()),
    ]);
    let path = printed(&[lines, vec![(12., 60., 110., "A new page of observations.".into())]]);
    let pdf = Arc::new(Pdf::open(&path).unwrap());
    for width in [320., 704.] {
        let mut style = PageStyle { width, height: 400., ..style() };
        style.settings.default_font_size = 20.;
        style.settings.max_column_count = 1;
        let fonts = readest_core::fonts::of(&style.settings);
        for notes in [Notes::Auto, Notes::Inline, Notes::None, Notes::Popup] {
            let options = Options { notes, ..Default::default() };
            let book = book(pdf.clone(), options);
            let mut page = Section::load(&book, 0, &style, &fonts).unwrap();
            let point = page.point_of_fragment("ref-17");
            assert_eq!(point.is_some(), notes == Notes::Popup);
            assert_eq!(page.every("Another").len(), 1, "{notes:?}");
            let Some(at) = point else { continue };
            let tile = page.tile_of(at);
            if width == 320. { assert!(tile > 0); }
            let (a, b) = page.every("Observation")[0];
            let word = page.rects(0, a, b)[0];
            let (ui, dir) = opened(path.to_str().unwrap(), style.clone());
            ui.page();
            let mut screen = ui.ask(Ask::Reflow(Some(options)));
            let rect = screen.tiles[0].rect;
            ui.0.send(Ask::SelectWord(rect.x + word.x + 6., rect.y + word.y + word.height / 2.)).unwrap();
            let selection = ui.until(|t| if let Tell::Selection(Some(s)) = t { Some(s) } else { None });
            assert_eq!(selection.text, "Observation");
            assert!(!selection.cfi.is_empty());
            let marked = ui.ask(Ask::Highlight("highlight".into(), "yellow".into(), String::new()));
            assert_eq!(marked.highlights.len(), 1);
            for _ in 0..tile {
                screen = ui.ask(Ask::Turn(1));
            }
            let link = page.every("17").into_iter().find_map(|(a, b)| {
                page.rects(tile, a, b).into_iter().find(|r| page.link_at(tile, r.x + 2., r.y + 2.).is_some())
            }).expect("tappable superscript");
            let rect = screen.tiles[0].rect;
            let opened = ui.ask(Ask::Tap(rect.x + link.x + 2., rect.y + link.y + 2.));
            assert!(!opened.linked && opened.jumps == screen.jumps);
            let popup = opened.note.expect("native EPUB footnote");
            assert!(!popup.tiles.is_empty());
            ui.ask(Ask::CloseNote);
            for _ in tile..page.tiles() {
                screen = ui.ask(Ask::Turn(1));
            }
            assert!(screen.progress >= 0.5);
            let original = ui.ask(Ask::Reflow(None));
            assert_eq!(original.number, 2);
            ui.ask(Ask::Reflow(Some(options)));
            let hit = Spot::Letters(0, pdf.text(0).find("Observation").unwrap());
            let found = ui.ask(Ask::Go(hit.clone()));
            assert!(!found.found.is_empty());
            assert_eq!(found.highlights[0].id, marked.highlights[0].id);
            let results = ui.ask(Ask::Results(Arc::new(vec![(0, vec![hit])])));
            assert_eq!(results.results, Some((0, 0)));
            style.settings.default_font_size += 3.;
            let resized = ui.ask(Ask::Style(Box::new(style.clone())));
            assert!(!resized.found.is_empty() && !resized.highlights.is_empty());
            ui.0.send(Ask::Aloud(Aloud::Start(Box::new(voicing_at(Arc::default(), 10_000))))).unwrap();
            let heard = ui.heard(|_| true);
            assert!(heard.lines[heard.line].starts_with("Observation"));
            ui.until(|t| match t { Tell::Page(p) if !p.spoken.is_empty() => Some(()), Tell::Spoken(r, _) if !r.is_empty() => Some(()), _ => None });
            ui.0.send(Ask::Reflow(None)).unwrap();
            ui.until(|t| matches!(t, Tell::Aloud(None)).then_some(()));
            ui.close();
            std::fs::remove_dir_all(dir).unwrap();
        }
    }
    drop(pdf);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn a_scrolled_pdf_reads_the_current_page_unless_a_selection_was_requested() {
    let path = printed(&[
        vec![(12., 60., 620., "First page.".into())],
        vec![(12., 60., 80., "Second page.".into())],
        vec![(12., 60., 80., "Third page.".into())],
    ]);
    let mut look = style();
    (look.width, look.height, look.settings.scrolled, look.settings.show_footer) = (450., 500., true, false);
    let (ui, dir) = opened(path.to_str().unwrap(), look);
    let sample = || {
        ui.0.send(Ask::Sample(String::new())).unwrap();
        ui.until(|t| if let Tell::Sample { text, .. } = t { Some(text) } else { None })
    };
    let start = |selection| {
        let voice = Voicing { selection, ..voicing_at(Arc::default(), 10_000) };
        ui.0.send(Ask::Aloud(Aloud::Start(Box::new(voice)))).unwrap();
        let heard = ui.heard(|_| true);
        ui.0.send(Ask::Aloud(Aloud::Stop)).unwrap();
        ui.until(|t| matches!(t, Tell::Aloud(None)).then_some(()));
        (heard.section, heard.lines[heard.line].clone())
    };
    ui.page();
    assert_eq!(ui.ask(Ask::Scroll(0., 400.)).number, 1);
    assert_eq!(sample(), "First page.");
    // The 250px midpoint falls in the gap between pages.
    let gap = ui.ask(Ask::Scroll(0., 54.));
    assert_eq!(gap.number, 2);
    assert_eq!(sample(), "Second page.");
    let next = ui.ask(Ask::Scroll(0., 46.));
    assert_eq!((next.tiles.len(), next.number), (2, 2));
    assert_eq!(start(false), (1, "Second page.".into()));
    // An explicit selection on the previous page still takes priority.
    ui.0.send(Ask::SelectWord(65., 115.)).unwrap();
    let word = ui.until(|t| if let Tell::Selection(s) = t { Some(s.unwrap().text) } else { None });
    assert_eq!(word, "First");
    assert_eq!(start(true), (0, "First page.".into()));
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn only_the_text_is_read_aloud() {
    use readest_core::speech::skips::Skips;
    let heard_from = |path: &Path, skips: Skips, page: u64| {
        let (dir, mut shelf) = library();
        let book = library::copy_in(&dir, path).unwrap();
        let hash = book.hash.clone();
        shelf.add(book);
        let ui = open(&mut shelf, &hash, style());
        ui.page();
        if page > 1 {
            assert_eq!(ui.ask(Ask::Number(page)).number, page);
        }
        let asked = Arc::default();
        ui.0.send(Ask::Aloud(Aloud::Start(Box::new(Voicing { skips, ..voicing(Arc::clone(&asked)) })))).unwrap();
        ui.until(|t| matches!(t, Tell::Aloud(None)).then_some(()));
        ui.close();
        drop(shelf);
        std::fs::remove_dir_all(dir).unwrap();
        // It asks for what comes next, sometimes for something once more.
        let mut asked: Vec<String> = std::mem::take(&mut *asked.lock().unwrap()).into_iter().map(|a| a.0).collect();
        let mut seen = std::collections::HashSet::new();
        asked.retain(|a| seen.insert(a.clone()));
        asked
    };
    let heard = |path: &Path, skips: Skips| heard_from(path, skips, 1);
    let all = Skips { furniture: true, marks: true, brackets: Some(true), notes: true };

    // Five pages: the author over the left ones, the chapter over the right ones, which is there only once more; a number
    // at the foot; a note with its mark; and a sentence over the end of each.
    let names = ["one", "two", "three", "four", "five"];
    let pages: Vec<_> = (0..5).map(|i| {
        let mut lines = vec![(9.0, 60.0, 40.0, if i % 2 == 0 { "Jane Austen".to_owned() } else { format!("Of number {}", names[i]) })];
        let mut body = vec![format!("the end of page {}. Here begins the text", names[i]), "of it, and it says that x".into(), "goes on as it did before.".into()];
        body.extend((0..12).map(|k| format!("Line {} of page {} is only there to be read.", names[k % 5], names[i])));
        body.push(format!("From page {} it goes over to", names[i]));
        lines.extend(body.into_iter().enumerate().map(|(k, l)| (11.0, 60.0, 80.0 + 14.0 * k as f32, l)));
        lines.insert(4, (7.0, 180.0, 104.0, "3".into()));
        lines.push((8.0, 60.0, 560.0, format!("3 See the letters of {}, which are", 1800 + i)));
        lines.push((8.0, 60.0, 570.0, "in print.".into()));
        lines.push((9.0, 220.0, 640.0, format!("{}", 17 + i)));
        lines
    }).collect();
    let path = printed(&pages);
    let (plain, clean) = (heard(&path, Skips::default()).join("|"), heard(&path, all).join("|"));
    for gone in ["Jane Austen", "Of number", "See the letters", "in print", "19"] {
        assert!(plain.contains(gone) && !clean.contains(gone), "{gone}: {plain}\n{clean}");
    }
    assert!(clean.contains("|From page two it goes over to the end of page three.|"), "{clean}");
    assert!(clean.starts_with("the end of page one.|Here begins the text of it, and it says that x goes on as it did before.|") && clean.ends_with("|From page five it goes over to"), "{clean}");

    // When playback starts on this page the preceding sentence has not been spoken.
    let direct = heard_from(&path, all, 3).join("|");
    assert!(direct.starts_with("the end of page three.|Here begins"), "{direct}");
    assert_eq!(clean.matches("the end of page three.").count(), 1);

    // Repeated note text above the page number survives when only the running material is skipped.
    let with_notes = heard(&path, Skips { furniture: true, ..Default::default() }).join(" ");
    assert!(with_notes.contains("in print.") && !with_notes.contains("Jane Austen"), "{with_notes}");

    // A short final line, a note reference, and a raised power on otherwise ordinary lines.
    let path = printed(&[vec![
        (12., 60., 80., "The two groups measured the same tempera-".into()),
        (12., 60., 96., "ture.".into()),
        (12., 60., 120., "This is a reliable observation.".into()),
        (7., 202., 116., "17".into()),
        (12., 212., 120., "It was repeated.".into()),
        (12., 60., 140., "A measured value of x".into()),
        (7., 169., 136., "2".into()),
        (12., 173., 140., " appears here.".into()),
        (9., 60., 600., "17 See the original record.".into()),
    ]]);
    for marks in [false, true] {
        for notes in [false, true] {
            let words = heard(&path, Skips { marks, notes, ..Default::default() }).join(" ");
            assert!(words.contains("same temperature.") && words.contains("It was repeated."), "{words}");
            assert_eq!(words.contains("original record"), !notes, "{words}");
            assert_eq!(words.matches("17").count(), usize::from(!marks) + usize::from(!notes), "{words}");
            assert!(words.contains('2'), "{words}");
        }
    }

    // A chapter with what its book says of its parts, and one that was made of printed pages.
    let said = "<p>It was<span epub:type='pagebreak'>12</span> late.<span class='sup'><a href='#n'>[3]</a></span> He said [4] so.¹</p><div class='footnotes'><p id='n'>A note.</p></div>";
    let left = "<p>It was a night on which he</p><p>12</p><p>THE NIGHT</p><p>went out. He sat and</p><p>13</p><p>THE NIGHT</p><p>thought. Then he</p><p>14</p><p>THE NIGHT</p><p>left.</p>";
    let path = made(&[said, left], "");
    assert_eq!(heard(&path, all), ["It was late.", "He said so.", "It was a night on which he went out.", "He sat and thought.", "Then he left."]);
    assert!(heard(&path, Skips::default()).join("|").contains("THE NIGHT"));
    // What is in brackets may be meant to be said, also if it leads somewhere; the small numbers aren't.
    let path = made(&["<p>See <a href='#n'>[1]</a> and [2] too.<sup><a href='#n'>[3]</a></sup><sup>4</sup></p><p id='n'>Notes.</p>"], "");
    assert_eq!(heard(&path, Skips { brackets: Some(false), ..all })[0], "See [1] and [2] too.");
    assert_eq!(heard(&path, all)[0], "See and too.");
}

/// A picture of one color, as a PNG in a chapter.
fn png(color: [u8; 4], size: u32) -> String {
    let mut out = std::io::Cursor::new(Vec::new());
    image::RgbaImage::from_pixel(size, size, image::Rgba(color)).write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner().iter().map(|b| format!("%{b:02x}")).collect()
}

#[test]
fn pictures_are_inverted_in_the_dark() {
    let (red, black) = (png([200, 40, 40, 255], 100), png([0, 0, 0, 255], 20));
    let page = format!("<p>One</p><p><img src='data:image/png,{red}'/></p><p>A <img class='letter' src='data:image/png,{black}'/> in a line</p>");
    let path = made(&[&page], "p { margin: 0 } p, p * { color: #345 }");
    let book = Arc::new(Book::open(&path).unwrap());
    let painted = |change: fn(&mut PageStyle)| {
        let mut style = PageStyle { dark: true, paper: [34; 3], ink: [224; 3], ..style() };
        change(&mut style);
        Section::load(&book, 0, &style, &readest_core::fonts::of(&Settings::default())).unwrap().paint(0).pixels
    };
    // The most colorful pixel there is.
    let middle = |change| painted(change).chunks(4).max_by_key(|p| p[0].abs_diff(p[1])).unwrap().to_vec();
    let has = |change, color: [u8; 4]| painted(change).chunks(4).filter(|p| *p == color).count() > 150;
    assert_eq!(middle(|_| ())[..3], [200, 40, 40]);
    assert_eq!(middle(|s| s.settings.invert_img_color_in_dark = true)[..3], [55, 215, 215]);
    // A letter that is a picture has the ink's color in the dark, and is as it is by day.
    assert!(has(|_| (), [224, 224, 224, 255]) && !has(|_| (), [0, 0, 0, 255]));
    assert!(has(|s| s.dark = false, [0, 0, 0, 255]));
}

#[test]
fn a_pdf_is_inverted_in_the_dark() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(PAPER)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let paper = |change: fn(&mut PageStyle)| {
        let mut style = PageStyle { dark: true, paper: [34; 3], ink: [224; 3], ..style() };
        change(&mut style);
        style
    };
    let ui = open(&mut shelf, &hash, paper(|_| ()));
    let of = |p: &Page<Arc<Image>>| {
        let lightest = p.tiles[0].image.pixels.chunks(4).map(|p| p[0]).max();
        (p.tiles[0].paper.unwrap(), lightest.unwrap() > 200)
    };
    // As it is; then light on black, at once; and in the theme's colors.
    assert_eq!(of(&ui.page()), ([255; 3], false));
    assert_eq!(of(&ui.ask(Ask::Style(Box::new(paper(|s| s.settings.invert_img_color_in_dark = true))))), ([0; 3], true));
    assert_eq!(of(&ui.ask(Ask::Style(Box::new(paper(|s| s.settings.apply_theme_to_p_d_f = true))))), ([34; 3], true));
    ui.close();
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_book_has_settings_of_its_own() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = Some(book.hash.clone());
    let hash = hash.as_deref();
    shelf.add(book.clone());
    let open = shelf.open_book(&book.hash).unwrap();
    // For all books, until the reader says otherwise; but a zoom is one book's.
    shelf.set_in(hash, |s| (s.default_font_size, s.zoom_mode) = (20.0, "fit-width".into()));
    assert_eq!((shelf.settings().default_font_size, shelf.settings().zoom_mode.as_str()), (20.0, "fit-page"));
    shelf.set_in(hash, |s| s.is_global = false);
    shelf.set_in(hash, |s| (s.default_font_size, s.line_height, s.theme_mode) = (24.0, 1.6, "dark".into()));
    let (all, own) = (shelf.settings().clone(), shelf.settings_in(hash));
    assert_eq!((all.default_font_size, all.line_height, all.theme_mode.as_str(), all.is_global), (20.0, 1.4, "dark", true));
    assert_eq!((own.default_font_size, own.line_height, own.zoom_mode.as_str(), own.is_global), (24.0, 1.6, "fit-width", false));
    // As Readest writes it: what is different, and no more. What is the same again is everyone's.
    shelf.set_in(hash, |s| s.default_font_size = 20.0);
    let kept = open.config().rest["viewSettings"].clone();
    assert_eq!(kept, json!({ "isGlobal": false, "lineHeight": 1.6, "zoomMode": "fit-width" }));
    drop(open);
    drop(shelf);
    let mut shelf = Library::open(dir.clone()).unwrap();
    // Something of a newer Readest's, or that is no value for it, does no harm.
    let path = dir.join("Books").join(&book.hash).join("config.json");
    let text = std::fs::read_to_string(&path).unwrap().replace("\"isGlobal\"", "\"gapPercent\": \"wide\", \"newer\": 1, \"isGlobal\"");
    std::fs::write(&path, text).unwrap();
    shelf.open_book(&book.hash).unwrap();
    let own = shelf.settings_in(hash);
    assert_eq!((own.line_height, own.default_font_size, own.gap_percent), (1.6, 20.0, 5.0));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn columns_have_a_gap_and_a_height_of_their_own() {
    let wide = PageStyle { width: 1400.0, height: 900.0, ..style() };
    let g = |change: fn(&mut Settings)| {
        let mut style = wide.clone();
        change(&mut style.settings);
        readest_core::style::Geometry::new(&style)
    };
    let (plain, gap) = (g(|_| ()), g(|s| s.column_gap_px = 60.0));
    let between = |g: &readest_core::style::Geometry| g.tile - g.text_width;
    assert!((between(&gap) - 60.0).abs() < 1.0 && between(&plain) < 50.0, "{} {}", between(&gap), between(&plain));
    // The text's outer edges stay about where they were.
    assert!((gap.beside.0 - plain.beside.0).abs() < 4.0 && (gap.beside.1 - plain.beside.1).abs() < 4.0, "{gap:?} {plain:?}");
    let low = g(|s| s.max_block_size = 500.0);
    assert_eq!((low.text_height, low.text_top), (500.0, 200.0));
    let bare = g(|s| (s.show_header, s.show_footer, s.compact_margin_top_px, s.compact_margin_bottom_px) = (false, false, 0.0, 8.0));
    assert_eq!((bare.text_top, bare.text_height), (0.0, 892.0));
}

#[test]
fn the_footer_counts_what_is_left() {
    let mut own = style();
    own.settings.show_remaining_time = true;
    let (reader, dir) = opened(ALICE, own.clone());
    let first = reader.page();
    let ticks = reader.until(|t| if let Tell::Numbers { ticks, contents } = t { Some((ticks, contents)) } else { None });
    // The page again, now that the time left is known.
    reader.page();
    assert!(ticks.0.len() > 5 && ticks.0.is_sorted() && ticks.0.iter().all(|t| *t > 0.0 && *t < 1.0));
    let page = (1..9).map(|i| reader.ask(Ask::Contents(i))).find(|p| p.left.0 > 3).unwrap();
    let mut left = page.left;
    assert!(left.0 > 3 && left.1 >= 3, "{left:?}");
    // One page less with each turn, down to the chapter's last.
    for _ in 1..left.0 {
        let next = reader.ask(Ask::Turn(1));
        assert_eq!(next.contents, page.contents);
        assert!(next.left.0 + 1 == left.0 && next.left.1 <= left.1, "{:?} after {left:?}", next.left);
        left = next.left;
    }
    assert_eq!((left.0, left.1), (1, 1));
    assert_ne!(reader.ask(Ask::Turn(1)).contents, page.contents);
    // Pages of the window's: the total follows from how long the chapters seen are.
    own.settings.stable_page_numbers = false;
    reader.ask(Ask::Style(Box::new(own.clone())));
    reader.until(|t| if let Tell::Numbers { .. } = t { Some(()) } else { None });
    let screens = reader.page();
    let next = reader.ask(Ask::Turn(1));
    assert_eq!((next.number, next.numbers), (screens.number + 1, screens.numbers));
    assert_ne!(screens.numbers, first.numbers);
    let there = reader.ask(Ask::Number(next.number + 2));
    assert_eq!(there.number, next.number + 2);
    // Of the printed book's, by how many the reader says it has.
    (own.settings.progress_style, own.settings.reference_page_count) = ("reference".into(), 200);
    let printed = reader.ask(Ask::Style(Box::new(own))).printed.unwrap();
    assert!(printed.1 == 200 && (1..200).contains(&printed.0.parse::<u64>().unwrap()), "{printed:?}");
    reader.close();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_place_is_the_first_text_seen_beside_others_too() {
    // A cell that goes on for pages, and many short lines beside it: the cell comes first.
    let (tall, short) = ("Some words of a cell that goes on. ".repeat(400), "<p>Short</p>".repeat(300));
    let path = made(&[&format!("<p>Before</p><table><tr><td style=\"width: 50%\">{tall}</td><td>{short}</td></tr></table>{}", "<p>After it all</p>".repeat(200))], "");
    let mut own = style();
    own.settings.scrolled = true;
    let mut chapter = Section::load(&Arc::new(Book::open(&path).unwrap()), 0, &own, &readest_core::fonts::of(&own.settings)).unwrap();
    let mut first = |tile| {
        let place = chapter.first_on(tile, 0.0).unwrap();
        chapter.text_from(place, 5)
    };
    assert_eq!(first(0), "Befor");
    assert!((1..4).map(&mut first).all(|t| !t.starts_with("Short")), "{:?}", (1..4).map(&mut first).collect::<Vec<_>>());
    let last = chapter.tiles() - 1;
    assert!("After it all".contains(chapter.first_on(last, 0.0).map(|p| chapter.text_from(p, 3)).unwrap().trim()));
}

#[test]
fn a_printed_books_pages_are_read_from_its_list() {
    let nav = r##"<nav xmlns:epub="http://www.idpf.org/2007/ops" epub:type="toc"><ol><li><a href="c0.xhtml">One</a></li></ol></nav>
        <nav xmlns:epub="http://www.idpf.org/2007/ops" epub:type="page-list"><ol><li><a href="c0.xhtml">ix</a></li><li><a href="c0.xhtml#p12">12</a></li><li><a href="c1.xhtml">13</a></li></ol></nav>"##;
    let long = format!("<p>One</p>{}<p id=\"p12\">Twelve</p>{0}", "<p>Some words that fill the page.</p>".repeat(60));
    let path = made_with(&[&long, "<p>Two</p>"], "", Some(nav));
    let (reader, dir) = opened(path.to_str().unwrap(), style());
    assert_eq!(reader.page().printed, Some(("ix".into(), 13)));
    let mut labels = Vec::new();
    for _ in 0..12 {
        labels.push(reader.ask(Ask::Turn(1)).printed.unwrap().0);
        if labels.last().unwrap() == "13" {
            break;
        }
    }
    labels.dedup();
    assert_eq!(labels.iter().filter(|l| *l != "ix").collect::<Vec<_>>(), ["12", "13"]);
    reader.close();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn chapters_can_scroll_one_by_one() {
    let long = "<p>Some words that fill the page.</p>".repeat(60);
    let path = made(&[&long, &long], "");
    let mut own = style();
    (own.settings.scrolled, own.settings.no_continuous_scroll) = (true, true);
    let (reader, dir) = opened(path.to_str().unwrap(), own);
    let first = reader.page();
    let end = reader.ask(Ask::Scroll(0.0, 1e6));
    assert!(end.progress > 0.2 && end.progress < 0.5, "{}", end.progress);
    let next = reader.ask(Ask::Turn(1));
    assert!(next.progress >= 0.5 && next.tiles[0].rect.y == first.tiles[0].rect.y, "{} {:?}", next.progress, next.tiles[0].rect);
    assert_eq!(reader.ask(Ask::Turn(-1)).progress, end.progress);
    reader.close();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn blank_lines_and_publishers_fonts_give_way() {
    let body = "<p>One</p><p> \u{a0} </p><div><br/></div><p>Two<br/><br/><br/>Three</p><p id=\"here\"></p>";
    let high = |change: fn(&mut Settings)| {
        let mut own = style();
        own.settings.scrolled = true;
        change(&mut own.settings);
        let book = Arc::new(Book::open(&made(&[body], "")).unwrap());
        Section::load(&book, 0, &own, &readest_core::fonts::of(&own.settings)).unwrap().strip().0
    };
    let (with, without) = (high(|_| ()), high(|s| s.remove_blank_lines = true));
    // Two empty paragraphs and two line breaks.
    assert!(with - without > 3.0 * 16.0 * 1.4, "{with} {without}");
    let mut own = style();
    let css = "p { font-family: Palatino, serif !important } code { font-family: Monaco, monospace }";
    assert!(readest_core::style::adapt(css, &own, 500.0).contains("Palatino"));
    own.settings.ignore_publisher_fonts = vec!["serif".into()];
    let css = readest_core::style::adapt(css, &own, 500.0);
    assert!(!css.contains("Palatino") && css.contains("var(--serif) !important") && css.contains("Monaco"), "{css}");
}

#[test]
fn the_fonts_on_offer_are_there() {
    use readest_core::fonts;
    let mut own = Settings::default();
    for name in ["Bitter", "Literata", "Merriweather", "Roboto Slab", "Vollkorn", "PT Serif", "Roboto", "Noto Sans", "Open Sans", "PT Sans", "Fira Code", "PT Mono"] {
        own.serif_font = name.into();
        assert!(fonts::has(name) && fonts::of(&own).collection.family_id(name).is_some(), "{name}");
    }
}

#[test]
fn white_of_pictures_goes_and_the_shelf_has_a_look_of_its_own() {
    let mut own = style();
    own.settings.transparent_image_background = true;
    let page = |own: &PageStyle| {
        let mut picture = image::RgbImage::from_pixel(40, 40, image::Rgb([255; 3]));
        (0..20).for_each(|x| (0..40).for_each(|y| picture.put_pixel(x, y, image::Rgb([200, 30, 30]))));
        let mut file = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut file, image::ImageFormat::Png).unwrap();
        let body = format!("<p><img src=\"data:image/png;base64,{}\"/></p>", base64(file.get_ref()));
        let book = Arc::new(Book::open(&made(&[&body], "")).unwrap());
        let image = Section::load(&book, 0, own, &readest_core::fonts::of(&own.settings)).unwrap().paint(0);
        let red = image.pixels.chunks(4).filter(|p| p[3] == 255 && p[0] > 150 && p[1] < 80).count();
        let white = image.pixels.chunks(4).filter(|p| p[3] > 0 && p[0] > 250 && p[1] > 250).count();
        (red, white)
    };
    assert_eq!(page(&own), (800, 0));
    own.settings.transparent_image_background = false;
    assert_eq!(page(&own), (800, 800));
    let mut s = Settings { theme_mode: "dark".into(), background_texture_id: "sand".into(), ..Default::default() };
    assert_eq!((s.theme(true), s.theme(false), s.texture(false).0), (("dark", "default"), ("dark", "default"), "sand"));
    (s.library_theme_mode, s.library_background_texture_id) = (Some("light".into()), Some("none".into()));
    assert_eq!((s.theme(true).0, s.theme(false).0, s.texture(true).0, s.texture(false).0), ("dark", "light", "sand", "none"));
}

fn base64(bytes: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let group = |c: &[u8]| {
        let n = c.iter().fold(0u32, |n, b| n << 8 | u32::from(*b)) << (8 * (3 - c.len()));
        (0..4).map(|i| if i > c.len() { '=' } else { LETTERS[(n >> (18 - 6 * i)) as usize & 63] as char }).collect::<String>()
    };
    bytes.chunks(3).map(group).collect()
}

#[test]
fn a_pdf_loses_its_margins_and_goes_sideways_and_is_painted_in_parts() {
    let paper = Pdf::open(Path::new(PAPER)).unwrap();
    let ((width, height), crop, text) = (paper.size(0), paper.content(0), paper.text(0));
    assert!(crop.x > 30.0 && crop.y > 30.0 && crop.x + crop.width < width - 30.0 && crop.y + crop.height < height - 20.0, "{crop:?}");
    for r in text.rects(&text.find("TITLE OF THE PAPER").unwrap()).iter().chain(&text.rects(&text.find("INTRODUCTION").unwrap())) {
        assert!(r.x >= crop.x - 1.0 && r.x + r.width <= crop.x + crop.width + 1.0 && r.y >= crop.y - 4.0, "{r:?} in {crop:?}");
    }
    // A part is that part of the whole.
    let mut painter = pdf::Painter::new(&paper);
    let whole = painter.paint(0, 2.0, None, &pdf::Look::default());
    let part = painter.paint(0, 2.0, Some(pdf::Part { x: 200, y: 300, width: 400, height: 250 }), &pdf::Look::default());
    let same = (0..250).all(|y| (0..400 * 4).all(|k| part.pixels[y * 1600 + k].abs_diff(whole.pixels[(y + 300) * whole.width as usize * 4 + 800 + k]) < 24));
    assert!(same, "a part of a page is painted differently");

    let of = |change: fn(&mut Settings)| {
        let mut style = style();
        change(&mut style.settings);
        Ask::Style(Box::new(style))
    };
    let (ui, dir) = opened(PAPER, style());
    ui.page();
    let trimmed = ui.ask(of(|s| s.trim_p_d_f_margins = true));
    let seen = trimmed.tiles[0].rect;
    assert!((seen.width / seen.height - crop.width / crop.height).abs() < 0.01 && seen.width > 599.0, "{seen:?}");
    let word = text.rects(&text.find("INTRODUCTION").unwrap())[0].placed(seen.width / crop.width, 0.0, 0.0);
    let (x, y) = (word.x - crop.x * seen.width / crop.width + seen.x, word.y - crop.y * seen.width / crop.width + seen.y + 4.0);
    assert_eq!(ui.select((x + 1.0, y), (x + word.width - 1.0, y)), "INTRODUCTION");

    // Zoomed far in: parts that touch, over all of the window, and more about it once there is time.
    ui.ask(of(|_| ()));
    let mut near = ui.ask(Ask::Zoom(4.0, None));
    near = if near.tiles.len() > 1 { near } else { ui.ask(Ask::Scroll(900.0, 700.0)) };
    let covered: f32 = near.tiles.iter().map(|t| {
        let r = t.rect;
        assert!(t.image.width <= 1300, "a part of {} px", t.image.width);
        ((r.x + r.width).min(600.0) - r.x.max(0.0)).max(0.0) * ((r.y + r.height).min(800.0) - r.y.max(0.0)).max(0.0)
    }).sum();
    assert!((covered - 480_000.0).abs() < 600.0 && near.beyond.0 > 1700.0, "{covered} {:?}", near.beyond);

    ui.ask(Ask::Zoom(1.0, None));
    let across = ui.ask(of(|s| (s.scrolled, s.scrolled_direction) = (true, "horizontal".into())));
    let first = across.tiles[0].rect;
    assert!((first.height - 800.0).abs() < 1.0 && across.sideways, "{first:?}");
    // The wheel goes along it, and stops at its end.
    let on = ui.ask(Ask::Scroll(0.0, 100.0));
    let [a, b] = [on.tiles[0].rect, on.tiles[1].rect];
    assert!((a.x - first.x.min(0.0) + 100.0).abs() < 1.0 && (b.x - a.x - a.width - 8.0).abs() < 1.0 && a.y == b.y, "{a:?} {b:?}");
    let end = ui.ask(Ask::Scroll(9000.0, 0.0));
    assert!(end.end && (end.tiles.last().unwrap().rect.x + a.width + 4.0 - 600.0).abs() < 1.0, "{:?} {}", end.tiles.iter().map(|t| t.rect).collect::<Vec<_>>(), end.end);

    // Each page by itself, with the window's height for each.
    let one = ui.ask(of(|s| (s.scrolled, s.scrolled_zoom_mode) = (true, "fit-page".into())));
    let at = one.number;
    let other = ui.ask(Ask::Turn(if at == 1 { 1 } else { -1 }));
    let r = other.tiles[0].rect;
    assert!(other.number != at && r.y >= 0.0 && r.y + r.height <= 801.0 && other.tiles.len() == 1, "{r:?}");
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_purged_book_leaves_nothing() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    shelf.open_book(&hash).unwrap().config().booknotes = vec![Note { id: "a".into(), ..Note::default() }];
    assert!(shelf.book_dir(&hash).exists());
    shelf.purge(&hash).unwrap();
    let row = shelf.book(&hash).unwrap();
    assert!(!shelf.book_dir(&hash).exists() && row.deleted_at.is_some() && row.reading_status.is_none() && row.progress.is_none());
    // A row from elsewhere names no folder outside the library's own.
    for bad in ["..", "../..", "/etc", "", "a/../.."] {
        assert_eq!(shelf.book_dir(bad).parent().unwrap(), dir.join("Books"), "{bad}");
    }
    // It writes until then.
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_library_is_backed_up_moved_and_cleaned() {
    let (dir, shelf) = library();
    let book = library::copy_in(&dir, Path::new(ALICE)).unwrap();
    let hash = book.hash.clone();
    let shelf = shelf.shared();
    let note = |id: &str, at: u64| Note { id: id.into(), kind: "annotation".into(), cfi: "epubcfi(/6/2!/4)".into(), updated_at: at, ..Note::default() };
    {
        let mut shelf = lock(&shelf);
        shelf.add(book);
        shelf.set(|s| (s.default_font_size, s.tts_rate, s.theme_mode, s.highlight_style) = (21.0, 1.7, "dark".into(), "squiggly".into()));
        let open = shelf.open_book(&hash).unwrap();
        let mut config = open.config();
        (config.progress, config.location) = (Some((5.0, 100.0)), Some("epubcfi(/6/8)".into()));
        config.booknotes = vec![note("a", 5), note("b", 5)];
        lock(&shelf.words).record("Rabbit", "en", readest_core::vocabulary::Occurrence::new("A White Rabbit.".into(), None, None));
    }
    let zip = dir.join("backup.zip");
    keep::back_up(&shelf, &zip, true, true, false, &mut |_, _, _| ()).unwrap();
    // As Readest names what is in it.
    let mut file = zip::ZipArchive::new(std::fs::File::open(&zip).unwrap()).unwrap();
    let mut names: Vec<_> = file.file_names().map(|n| n.unwrap().into_owned()).collect();
    names.sort();
    assert_eq!(names, ["Alice", "config", "cover", "library", "settings", "statistics", "vocabulary"].map(|n| match n {
        "Alice" => format!("{hash}/Alice's Adventures in Wonderland.epub"),
        "config" => format!("{hash}/config.json"),
        "cover" => format!("{hash}/cover.png"),
        _ => format!("{n}.json"),
    }));
    let settings: Value = serde_json::from_reader(file.by_name("settings.json").unwrap()).unwrap();
    assert_eq!((&settings["globalViewSettings"]["defaultFontSize"], &settings["globalReadSettings"]["highlightStyle"]), (&json!(21.0), &json!("squiggly")));
    assert!(settings.get("replicas").is_none() && settings.get("pinCodeHash").is_none());
    drop(file); // Windows deletes no open files

    // Into an empty library, and into one that is further on, where the book was deleted.
    let (other, theirs) = library();
    let theirs = theirs.shared();
    let done = keep::restore(&theirs, &zip, &mut |_, _, _| ()).unwrap();
    assert_eq!(done, keep::Restored { added: 1, updated: 0, damaged: 0, library: true, settings: true });
    {
        let mut theirs = lock(&theirs);
        let row = theirs.book(&hash).unwrap().clone();
        assert!(theirs.book_path(&row).is_file() && theirs.cover_path(&hash).is_file() && row.needs_push());
        assert_eq!((theirs.settings().default_font_size, theirs.settings().tts_rate, theirs.settings().theme_mode.as_str()), (21.0, 1.7, "dark"));
        assert!(lock(&theirs.words).to_push().iter().any(|w| w.id == "en:rabbit" && w.occurrences.len() == 1));
        let open = theirs.open_book(&hash).unwrap();
        assert_eq!(open.config().location.as_deref(), Some("epubcfi(/6/8)"));
        assert_eq!(open.config().booknotes.len(), 2);
        {
            let mut config = open.config();
            (config.progress, config.location) = (Some((9.0, 100.0)), Some("epubcfi(/6/10)".into()));
            config.booknotes = vec![note("b", 9), note("c", 1)];
        }
        theirs.delete(&hash).unwrap();
        assert_eq!(theirs.books().count(), 0);
    }
    let done = keep::restore(&theirs, &zip, &mut |_, _, _| ()).unwrap();
    assert_eq!((done.added, done.updated), (0, 1));
    {
        let mut theirs = lock(&theirs);
        assert_eq!(theirs.books().count(), 1);
        let open = theirs.open_book(&hash).unwrap();
        let mut notes: Vec<_> = open.config().booknotes.iter().map(|n| (n.id.clone(), n.updated_at)).collect();
        notes.sort();
        assert_eq!((open.config().location.as_deref(), notes), (Some("epubcfi(/6/10)"), vec![("a".into(), 5), ("b".into(), 9), ("c".into(), 1)]));
    }

    // One whose book went bad: the rest of it is taken in, and the book is said to be missing.
    let mut bytes = std::fs::read(&zip).unwrap();
    let book = std::fs::read(ALICE).unwrap();
    let at = bytes.windows(64).position(|w| w == &book[..64]).unwrap();
    bytes[at + book.len() / 2] ^= 255;
    std::fs::write(&zip, bytes).unwrap();
    let (third, bare) = library();
    let bare = bare.shared();
    let done = keep::restore(&bare, &zip, &mut |_, _, _| ()).unwrap();
    assert_eq!((done.added, done.damaged), (1, 1));
    assert!(lock(&bare).book(&hash).unwrap().downloaded_at.is_none() && !lock(&bare).book_dir(&hash).join("restored.part").exists());
    drop(bare);
    std::fs::remove_dir_all(third).unwrap();

    // Files nobody needs: of a book that isn't in the library, after a while; and of deleted ones, if asked.
    let stray = other.join("Books").join("0123456789abcdef0123456789abcdef");
    std::fs::create_dir_all(&stray).unwrap();
    std::fs::write(stray.join("book.epub"), "gone").unwrap();
    assert!(keep::leftovers(&theirs, true).unwrap().is_empty(), "one being added right now");
    let old = std::time::SystemTime::now() - Duration::from_secs(3600);
    std::fs::OpenOptions::new().write(true).open(stray.join("book.epub")).unwrap().set_modified(old).unwrap();
    let left = keep::leftovers(&theirs, false).unwrap();
    assert_eq!((left.len(), left[0].size), (1, 4));
    assert_eq!((keep::clear(&theirs, &left, &mut |_, _, _| ()), stray.exists()), (0, false));

    // Moved: used from the next start on, with what changed meanwhile.
    let there = keep::folder_in(&dir.join("elsewhere"));
    keep::move_to(&theirs, &other, &there, &mut |_, _, _| ()).unwrap();
    assert!(keep::move_to(&theirs, &other, &there, &mut |_, _, _| ()).is_err(), "a library is there now");
    lock(&theirs).set(|s| s.default_font_size = 30.0);
    drop(theirs); // it saves
    assert_eq!(keep::place(&other).unwrap(), there);
    assert!(there.join("library.json").is_file() && !other.join("library.json").exists() && !other.join("Books").exists());
    let moved = Library::open(keep::place(&other).unwrap()).unwrap();
    assert!(moved.settings().default_font_size == 30.0 && moved.book_path(moved.book(&hash).unwrap()).is_file());
    // Gone, as a drive may be: nothing is begun anew in its place.
    std::fs::rename(&there, there.with_extension("off")).unwrap();
    assert!(keep::place(&other).is_err());
    drop((moved, shelf));
    [dir, other].iter().for_each(|d| std::fs::remove_dir_all(d).unwrap());
}

#[test]
fn a_cover_in_an_svg_shows() {
    let cover = r#"<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" width="100%" height="100%" viewBox="0 0 40 40"><title>Front</title><image width="40" height="40" xlink:href="p.png"/></svg>"#;
    let book = Arc::new(Book::open(&made(&[cover], "")).unwrap());
    let mut section = Section::load(&book, 0, &style(), &readest_core::fonts::of(&Settings::default())).unwrap();
    // It is black, and most of the page.
    let black = section.paint(0).pixels.chunks(4).filter(|p| *p == [0, 0, 0, 255]).count();
    assert!(black > 10_000, "{black}");
    let [picture] = section.pictures()[..] else { panic!("one picture") };
    assert_eq!((section.picture_path(picture).as_deref(), section.caption(picture).as_str()), (Some("p.png"), "Front"));
}

/// What Readest selects for the same drags over the same page, as it was measured there (window 1000 by 800, its sidebar 240 wide).
#[test]
fn a_pdf_is_selected_as_in_readest() {
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, Path::new(PAPER)).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let mut wide = style();
    (wide.width, wide.height, wide.settings.scrolled) = (760.0, 800.0, true);
    let ui = open(&mut shelf, &hash, wide);
    let sheet = ui.page().tiles[0].rect;
    assert!(sheet.x.abs() < 1.0 && sheet.y.abs() < 1.0 && (sheet.width - 760.0).abs() < 1.0, "{sheet:?}");
    let press = |x: f32, y: f32, by: By| ui.0.send(Ask::Press { at: (x - 240.0, y), by, on: false }).unwrap();
    let said = || ui.until(|t| if let Tell::Selection(Some(s)) = t { Some(s.text) } else { None });
    // By way of some places between, as a mouse goes.
    let at = std::cell::Cell::new((0.0, 0.0));
    let pull = |x: f32, y: f32| {
        let (fx, fy) = at.replace((x, y));
        let mut text = String::new();
        for k in 1..=4 {
            let part = |a: f32, b: f32| a + (b - a) * k as f32 / 4.0;
            ui.0.send(Ask::Pull(part(fx, x) - 240.0, part(fy, y))).unwrap();
            text = said();
        }
        text
    };
    press(400.0, 273.0, By::Letters);
    at.set((400.0, 273.0));
    assert_eq!(pull(500.0, 291.0), "d appear at the top of the left- hand column of text, about 0.5 inch (12 mm) below");
    let inside = pull(500.0, 345.0);
    assert!(inside.ends_with("beginning of the main text. The abstrac"), "{inside}");
    // Beside the text it is level with the pointer: in the line there, between two in the nearer one, and at its end.
    for (x, y, end) in [(500.0, 336.0, "The abstrac"), (270.0, 345.0, "of the abstract and the"), (612.0, 345.0, "The abstract should contain about"), (612.0, 420.0, "One, two, three, four, five")] {
        let text = pull(x, y);
        assert!(text.ends_with(end), "{x} {y}: {text}");
    }
    // On to the text of the other column, just before a heading.
    let beside = pull(700.0, 345.0);
    assert!(beside.ends_with("may require two or more lines for this information."), "{beside}");
    assert_eq!(pull(500.0, 345.0), inside);
    // Scrolled, it begins where it did.
    let page = ui.ask(Ask::Scroll(0.0, 200.0));
    assert_eq!(page.tiles[0].rect.y.round(), -200.0);
    let (rects, lit, shapes) = page.selected.unwrap();
    assert!(rects[0].y < 80.0 && lit.is_empty() && shapes.len() == 1, "it is one shape on the page");
    let further = pull(501.0, 346.0);
    assert!(further.starts_with("d appear at the top") && further.ends_with("proceedings manuscripts. Please follow"), "{further}");
    ui.ask(Ask::Scroll(0.0, -200.0));
    assert_eq!(pull(500.0, 345.0), inside);
    // By words, on both sides of the first.
    press(400.0, 359.0, By::Words);
    assert_eq!(said(), "and");
    at.set((400.0, 359.0));
    assert_eq!(pull(500.0, 359.0), "and should be identical");
    assert_eq!(pull(560.0, 377.0), "and should be identical to the abstract text submitted electronically along with the paper cover sheet");
    assert_eq!(pull(330.0, 359.0), "to 150 words, and");
    assert_eq!(pull(390.0, 323.0), "between the end of the abstract and the beginning of the main text. The abstract should contain about 100 to 150 words, and");
    // By lines.
    press(400.0, 359.0, By::Paragraphs);
    assert_eq!(said(), "100 to 150 words, and should be identical to the abstract text");
    at.set((400.0, 359.0));
    assert!(pull(500.0, 323.0).starts_with("(12 mm) space between"));
    // On to the page after it: to the end of this one, and from the start of that.
    press(400.0, 700.0, By::Letters);
    ui.ask(Ask::Scroll(0.0, 500.0));
    at.set((400.0, 700.0));
    let over = pull(400.0, 700.0);
    assert!(over.contains("on a separate line.") && over.contains("5.1.1. Sub- subheadings"), "{over}");
    let marked = ui.ask(Ask::Highlight("highlight".into(), "yellow".into(), String::new()));
    let pages: std::collections::HashSet<_> = marked.highlights.iter().map(|h| h.id.clone()).collect();
    assert_eq!(pages.len(), 2);
    ui.close();
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn ink_is_painted_in_patches() {
    use readest_core::ink::{Trace, paint, patches};
    let line = |id: &str, marker, y: f64| Trace { id: id.into(), color: "#ff0000".into(), width: 10.0, marker, dots: vec![Dot { x: 20.0, y, force: None }, Dot { x: 180.0, y, force: None }] };
    // The second marker is partly over the first one; the pen is far from both.
    let all = [line("a", true, 20.0), line("pen", false, 80.0), line("b", true, 25.0)];
    let apart = patches(&all);
    let ids: Vec<Vec<&str>> = apart.iter().map(|(_, of)| of.iter().map(|t| &*t.id).collect()).collect();
    assert!(ids.len() == 2 && ids.contains(&vec!["a", "b"]) && ids.contains(&vec!["pen"]), "{ids:?}");
    // In parts, and all in one: the same pixels.
    let page = Rect { x: 0.0, y: 0.0, width: 200.0, height: 100.0 };
    let laid = |parts: Vec<(Image, Rect)>| {
        let mut sheet = vec![[0u8; 4]; 400 * 200];
        for (image, at) in parts {
            for (i, pixel) in image.pixels.as_chunks::<4>().0.iter().enumerate().filter(|p| p.1[3] > 0) {
                let (x, y) = (at.x as usize * 2 + i % image.width as usize, at.y as usize * 2 + i / image.width as usize);
                assert_eq!(std::mem::replace(&mut sheet[y * 400 + x], *pixel), [0; 4], "painted twice at {x}, {y}");
            }
        }
        sheet
    };
    let half = |x| Rect { x, width: 100.0, ..page };
    let parts = apart.iter().flat_map(|(_, of)| [0.0, 100.0].map(|x| paint(of, 200.0, half(x), 2.0))).flatten().collect();
    assert!(laid(parts) == laid(paint(&all, 200.0, page, 2.0).into_iter().collect()));
}

#[test]
fn a_paginated_pdf_keeps_the_zoom_anchor_below_its_header() {
    for show in [true, false] {
        let mut s = style();
        s.settings.show_header = show;
        let (ui, dir) = opened(PAPER, s);
        let before = ui.page().tiles[0].rect;
        let at = (300., 360.);
        for zoom in [1.25, 1.10, 1.0] {
            let page = ui.ask(Ask::Zoom(zoom, Some([at, at])));
            let top = page.tiles[0].rect.y;
            assert!((top + (at.1 - before.y) * zoom - at.1).abs() <= 1., "{show} {zoom} {top}");
        }
        ui.close();
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn a_horizontal_pdf_keeps_the_pinch_point_in_both_directions() {
    for rtl in [false, true] {
        let mut s = style();
        s.settings.scrolled = true;
        s.settings.scrolled_direction = "horizontal".into();
        s.settings.writing_mode = if rtl { "horizontal-rl" } else { "horizontal-tb" }.into();
        let (ui, dir) = opened(PAPER, s);
        ui.page();
        let start = ui.ask(Ask::ScrollTo(160.0)).scrolls.unwrap().0;
        let (from, to) = ((210.0, 460.0), (190.0, 440.0));
        let near = ui.ask(Ask::Zoom(1.25, Some([from, to])));
        let along = |x: f32| if rtl { 600.0 - x } else { x };
        let expected = (start + along(from.0)) * 1.25 - along(to.0);
        let at = near.scrolls.unwrap().0;
        assert!((at - expected).abs() < 1.0, "{rtl} {at} {expected}");
        assert!((near.aside - 135.0).abs() < 1.0, "{}", near.aside);
        let back = ui.ask(Ask::Zoom(1.0, Some([to, from])));
        assert!((back.scrolls.unwrap().0 - start).abs() < 1.0 && back.aside == 0.0);
        ui.close();
        std::fs::remove_dir_all(dir).unwrap();
    }
}

#[test]
fn fingers_that_zoom_find_all_of_the_pages_around() {
    let mut scrolled = style();
    scrolled.settings.scrolled = true;
    scrolled.height = 500.0;
    let (ui, dir) = opened(PAPER, scrolled);
    let there = |page: &Page<Arc<Image>>| page.tiles.iter().all(|t| t.image.width > 1);
    let high = |page: &Page<Arc<Image>>| page.tiles.iter().map(|t| t.rect.y + t.rect.height).fold(0.0, f32::max);
    let page = ui.page();
    assert!(page.tiles.len() == 1 && there(&page), "one page fills the window");
    // Both are there, where they are on the strip, and stay as they were in the window.
    let mut wide = ui.ask(Ask::Spread(true));
    while !there(&wide) {
        wide = ui.page();
    }
    assert_eq!((wide.tiles.len(), wide.tiles[0].rect), (2, page.tiles[0].rect));
    assert!((ui.ask(Ask::Spread(false)).tiles.len(), wide.number) == (1, page.number));
    // Of one zoomed far in only parts are painted at that size, and the rest from a small picture of it, which is there before
    // the fingers are: with them nothing has to be painted, and what there is to draw are a few pictures.
    let near = ui.ask(Ask::Zoom(4.0, None));
    std::thread::sleep(std::time::Duration::from_millis(1500));
    ui.0.send(Ask::Spread(true)).unwrap();
    let wide = ui.until(|t| if let Tell::Page(p) = t { Some(*p) } else { None });
    let sharp = wide.tiles.iter().filter(|t| t.of.is_none()).count();
    assert!(there(&wide) && wide.tiles.len() < 20 && (1..=4).contains(&sharp), "{} tiles, {sharp} sharp", wide.tiles.len());
    let sum = |page: &Page<Arc<Image>>| page.tiles.iter().map(|t| t.rect.width * t.rect.height).sum::<f32>();
    assert!(high(&wide) > 2.0 * high(&near) && sum(&wide) > 4.0 * sum(&near), "{} {}", high(&wide), high(&near));
    assert!(wide.tiles.iter().any(|t| t.of.is_some()) && wide.tiles.iter().any(|t| t.of.is_none()));
    // Once they are gone, it is only what shows.
    let far = ui.ask(Ask::Zoom(0.5, None));
    assert!(there(&far) && far.tiles.iter().all(|t| t.of.is_none()));
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_newer_file_of_a_book_takes_its_place() {
    let (dir, mut shelf) = library();
    let file = |hash: &str, title: &str, uuid: &str| library::Book {
        hash: hash.into(), format: "EPUB".into(), title: title.into(), author: "A".into(), created_at: 9,
        meta_hash: Some(format!("{title}{uuid}")), source_title: Some(title.into()), downloaded_at: Some(9),
        metadata: Some(json!({ "title": title, "author": "A", "identifier": uuid })), ..Default::default()
    };
    shelf.add(file("1", "T", "11111111-1111-1111-1111-111111111111"));
    shelf.add(file("9", "Another", "99999999-9999-9999-9999-999999999999"));
    shelf.update("1", |b| (b.group_name, b.progress, b.reading_status) = (Some("G".into()), Some((5.0, 10.0)), Some("finished".into())));
    {
        let open = shelf.open_book("1").unwrap();
        let mut config = open.config();
        (config.location, config.progress) = (Some("epubcfi(/6/2!/4)".into()), Some((5.0, 10.0)));
        config.booknotes.push(Note { id: "n".into(), cfi: "epubcfi(/6/2!/4)".into(), updated_at: 5, ..Note::default() });
        config.sync.notes.insert("n".into(), 5);
    }
    // The same story, exported once more: another id, and that is all that tells them apart.
    shelf.add(file("2", "T", "22222222-2222-2222-2222-222222222222"));
    let live: Vec<_> = shelf.books().map(|b| b.hash.as_str()).collect();
    assert_eq!(live, ["9", "2"]);
    let book = shelf.book("2").unwrap();
    assert_eq!((book.group_name.as_deref(), book.progress, book.reading_status.as_deref()), (Some("G"), Some((5.0, 10.0)), Some("unread")));
    assert!(shelf.book("1").unwrap().deleted_at.is_some());
    let open = shelf.open_book("2").unwrap();
    let config = open.config().clone();
    assert_eq!((config.location.as_deref(), config.notes_to_push().len()), (Some("epubcfi(/6/2!/4)"), 1));
    // And back to the first: it is the one again, with what was done since.
    shelf.add(file("1", "T", "11111111-1111-1111-1111-111111111111"));
    assert_eq!(shelf.books().filter(|b| b.title == "T").map(|b| b.hash.as_str()).collect::<Vec<_>>(), ["1"]);
    assert_eq!(shelf.open_book("1").unwrap().config().booknotes.len(), 1);
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn reflow_selection_crosses_sections() {
    let path = printed(&["First observation.", "A separate paragraph.", "Final results follow."].map(|line| vec![(12., 60., 130., line.into())]));
    let book = pdf::reflow::book(Arc::new(Pdf::open(&path).unwrap()), Default::default());
    for scrolled in [true, false] {
        let mut style = style();
        style.settings.scrolled = scrolled;
        style.settings.max_column_count = 1;
        let fonts = readest_core::fonts::of(&style.settings);
        let point = |page: &Page<Arc<Image>>, i, word: &str, edge| {
            let mut section = Section::load(&book, i, &style, &fonts).unwrap();
            let (a, b) = section.every(word)[0];
            let r = section.rects(0, a, b)[0];
            let tile = page.tiles[if scrolled { i } else { 0 }].rect;
            (tile.x + r.x + edge * (r.width - 2.) + 1., tile.y + r.y + r.height / 2.)
        };
        let (ui, dir) = opened(path.to_str().unwrap(), style.clone());
        ui.page();
        let first = ui.ask(Ask::Reflow(Some(Default::default())));
        let start = point(&first, 0, "observation", 0.);
        let expected = "observation.\nA separate paragraph.\nFinal";
        let selection = || ui.until(|t| if let Tell::Selection(Some(s)) = t { Some(s) } else { None });
        if scrolled {
            let end = point(&first, 2, "Final", 1.);
            assert_eq!(ui.select(start, end), expected);
            assert_eq!(ui.select(end, start), expected);
            ui.0.send(Ask::Stretch { id: None, end: false, to: point(&first, 1, "paragraph", 0.), words: false, done: true }).unwrap();
            assert_eq!(selection().text, "paragraph.\nFinal");
        }
        let (x, y) = point(&first, 0, "observation", 0.5);
        ui.0.send(Ask::SelectWord(x, y)).unwrap();
        assert_eq!(selection().text, "observation");
        ui.0.send(Ask::Extend { back: false, word: true }).unwrap();
        assert_eq!(selection().text, "observation.\nA");
        let last = if scrolled { first } else {
            let mut page = first;
            for _ in 0..2 {
                page = ui.ask(Ask::TurnSelecting(1));
                selection();
            }
            page
        };
        let end = point(&last, 2, "Final", 0.5);
        ui.0.send(Ask::Stretch { id: None, end: true, to: end, words: true, done: true }).unwrap();
        let selected = selection();
        assert_eq!(selected.text, expected);
        assert!(!selected.cfi.is_empty() && selected.around.0.ends_with("First ") && selected.around.1.starts_with(" results"));
        assert_eq!(selected.rects.len(), if scrolled { 3 } else { 1 });
        ui.0.send(Ask::Extend { back: false, word: true }).unwrap();
        assert_eq!(selection().text, format!("{expected} results"));
        let marked = ui.ask(Ask::Highlight("highlight".into(), "yellow".into(), "group".into()));
        assert_eq!(marked.highlights.len(), 1);
        assert_eq!(marked.highlights[0].rects.len(), selected.rects.len());
        let id = marked.highlights[0].id.clone();
        let shortened = ui.ask(Ask::Stretch { id: Some(id.clone()), end: true, to: point(&last, 2, "Final", 1.), words: false, done: true });
        assert_eq!(shortened.highlights[0].text, expected);
        assert_eq!(shortened.highlights[0].id, id);
        assert_eq!(shortened.highlights[0].note, "group");
        ui.0.send(Ask::SelectMark(id.clone())).unwrap();
        assert_eq!(selection().text, expected);
        let voice = Voicing { selection: true, ..voicing_at(Arc::default(), 10_000) };
        ui.0.send(Ask::Aloud(Aloud::Start(Box::new(voice)))).unwrap();
        let heard = ui.heard(|_| true);
        assert_eq!((heard.section, heard.lines[heard.line].as_str()), (0, "First observation."));
        ui.0.send(Ask::Aloud(Aloud::Stop)).unwrap();
        ui.until(|t| matches!(t, Tell::Aloud(None)).then_some(()));
        assert!(ui.ask(Ask::Remove(vec![id])).highlights.is_empty());
        ui.close();
        std::fs::remove_dir_all(dir).unwrap();
    }
    drop(book);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn reflow_joins_printed_pages_once_for_speech_and_split_footnotes() {
    use pdf::reflow::{Notes, Options, book};
    let path = printed(&[
        vec![
            (12., 60., 180., "This is a reliable observation.".into()),
            (7., 202., 176., "17".into()),
            (12., 212., 180., "It was repeated.".into()),
            (12., 60., 490., "We measured the tempera-".into()),
            (9., 60., 550., "17 See the original record".into()),
        ],
        vec![
            (12., 60., 155., "ture beside the river.".into()),
            (12., 60., 460., "The instrument recorded another change".into()),
            (9., 60., 520., "from the first survey.".into()),
        ],
        vec![
            (12., 60., 175., "in the second week.".into()),
            (12., 60., 285., "Fresh results follow.".into()),
        ],
    ]);
    let options = Options { notes: Notes::Popup, ..Default::default() };
    let book = book(Arc::new(Pdf::open(&path).unwrap()), options);
    let style = style();
    let fonts = readest_core::fonts::of(&style.settings);
    // Request the middle one first, with a continuation on both boundaries.
    let middle = Section::load(&book, 1, &style, &fonts).unwrap();
    assert!(middle.every("river").is_empty() && middle.every("survey").is_empty());
    assert_eq!(middle.every("another change in the second week.").len(), 1);
    let mut first = Section::load(&book, 0, &style, &fonts).unwrap();
    assert_eq!(first.every("temperature beside the river.").len(), 1);
    let link = first.every("17").into_iter().find_map(|(a, b)| {
        first.rects(0, a, b).into_iter().find_map(|r| first.link_at(0, r.x + 2., r.y + 2.))
    }).expect("a native footnote link");
    let Some(Link::Book(_, fragment)) = first.link(link) else { panic!("footnote target") };
    let target = Noted::Link { section: 0, fragment, reference: first.reference(link) };
    let note = Section::note(&book, &target, &style, &fonts, 300.).unwrap().unwrap();
    assert_eq!(note.every("original record from the first survey.").len(), 1);
    let (ui, dir) = opened(path.to_str().unwrap(), style);
    ui.page();
    ui.ask(Ask::Reflow(Some(options)));
    let mut spoken = Vec::new();
    for i in 0..3 {
        let (tx, rx) = mpsc::channel();
        ui.0.send(Ask::Aloud(Aloud::Text(i, tx))).unwrap();
        spoken.extend(rx.recv_timeout(Duration::from_secs(5)).unwrap().into_iter().map(|(_, text, _)| text));
    }
    for sentence in ["We measured the temperature beside the river.", "The instrument recorded another change in the second week.", "Fresh results follow."] {
        assert_eq!(spoken.iter().filter(|s| *s == sentence).count(), 1, "{spoken:?}");
    }
    assert_eq!(spoken.join(" ").matches("river").count(), 1);
    assert_eq!(spoken.join(" ").matches("second week").count(), 1);
    ui.close();
    drop(book);
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn reflow_keeps_a_printed_highlight_on_the_right_search_result() {
    let path = printed(&[
        vec![(12., 60., 105., "The experiment began.".into())],
        vec![
            (12., 60., 105., "The first reading was low.".into()),
            (12., 60., 185., "The next reading was high.".into()),
        ],
    ]);
    let query = search::Query::new("reading", &Default::default()).unwrap();
    let mut hits = Vec::new();
    search::search(&path, &query, None, search::MOST, true, |chapter, _| {
        if let Some(c) = chapter {
            hits.extend(c.found.into_iter().map(|f| (c.section, f.marked())));
        }
        true
    }).unwrap();
    assert_eq!(hits.len(), 2);
    let second = hits[1].1[0].clone();
    let (ui, dir) = opened(path.to_str().unwrap(), style());
    ui.page();
    ui.ask(Ask::Results(Arc::new(hits)));
    let original = ui.ask(Ask::Go(second));
    assert_eq!((original.number, original.results), (2, Some((0, 1))));
    let r = original.found[1];
    ui.0.send(Ask::SelectWord(r.x + r.width / 2., r.y + r.height / 2.)).unwrap();
    let text = ui.until(|t| if let Tell::Selection(Some(s)) = t { Some(s.text) } else { None });
    assert_eq!(text, "reading");
    let marked = ui.ask(Ask::Highlight("highlight".into(), "yellow".into(), "Check units".into()));
    let id = marked.highlights[0].id.clone();
    for options in [Some(Default::default()), None] {
        let page = ui.ask(Ask::Reflow(options));
        assert_eq!((page.number, page.results), (2, Some((0, 1))));
        assert_eq!(page.highlights.len(), 1);
        let mark = &page.highlights[0];
        assert_eq!((&mark.id, mark.note.as_str()), (&id, "Check units"));
        assert!(page.found[0].y < page.found[1].y);
        assert_eq!(mark.rects[0].y, page.found[1].y);
        if options.is_some() {
            ui.0.send(Ask::SelectMark(id.clone())).unwrap();
            let selection = ui.until(|t| if let Tell::Selection(Some(s)) = t { Some(s) } else { None });
            assert_eq!(selection.text, "reading");
            assert!(selection.around.0.ends_with("next "));
        }
    }
    assert_eq!(ui.ask(Ask::Back).number, 1);
    assert_eq!(ui.ask(Ask::Forward).number, 2);
    assert!(ui.ask(Ask::Results(Arc::default())).found.is_empty());
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn reflow_interrupted_task_yields_to_a_newer_cloud_position() {
    use pdf::reflow::{Math, Notes, Options};
    let path = printed(&["The experiment began.", "The results were recorded."].map(|s| vec![(12., 60., 105., s.into())]));
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, &path).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let open_book = shelf.open_book(&hash).unwrap();
    let options = Options { math: Math::Text, notes: Notes::Inline, ..Default::default() };
    let ui = open(&mut shelf, &hash, style());
    ui.page();
    ui.ask(Ask::Reflow(Some(options)));
    let left = ui.ask(Ask::Turn(1));
    ui.close();
    let before = open_book.config().clone();
    assert_eq!(before.sync.pdf_position.as_ref().map(|p| p.1), Some(1));
    let state = reader::Resume { read_at: before.reading_time(), viewport: Some(left.viewport) };
    let saved = serde_json::to_string(&(&hash, state)).unwrap();
    let (task_book, state): (String, reader::Resume) = serde_json::from_str(&saved).unwrap();
    assert_eq!(task_book, hash);
    let ui = reopen(&mut shelf, &hash, style(), Some(state));
    let page = ui.page();
    assert_eq!((page.number, page.viewport.reflow), (2, Some(options)));
    assert_eq!(open_book.config().reading_time(), state.read_at);

    // Deliver the merged config while the restored task is open, then restart
    // from the same stale checkpoint with that config already on disk.
    let at = state.read_at + 1;
    {
        let mut config = open_book.config();
        config.go(&Config { location: Some(reader::page_cfi(0)), progress: Some((1., 2.)), updated_at: at, ..Default::default() });
        config.sync.saw(at);
    }
    open_book.save().unwrap();
    ui.0.send(Ask::RestoreSynced(at)).unwrap();
    ui.until(|t| matches!(t, Tell::Synced).then_some(()));
    let page = ui.page();
    assert_eq!((page.number, page.read_at, page.viewport.reflow), (1, at, Some(options)));
    ui.close();
    drop(open_book);
    drop(shelf);
    let mut shelf = Library::open(dir.clone()).unwrap();
    let ui = reopen(&mut shelf, &hash, style(), Some(state));
    let page = ui.page();
    assert_eq!((page.number, page.read_at, page.viewport.reflow), (1, at, Some(options)));
    assert_eq!(ui.ask(Ask::Reflow(None)).number, 1);
    ui.close();
    let after = shelf.open_book(&hash).unwrap().config().clone();
    assert_eq!((after.reading_time(), after.location.as_deref()), (at, Some(reader::page_cfi(0).as_str())));
    assert!(after.sync.pdf_position.is_none() && !after.position_to_push());
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn reflow_locations_survive_repeated_words_and_a_split_word() {
    let path = printed(&[
        vec![
            (12., 60., 105., "The first reading was low.".into()),
            (12., 60., 185., "The next reading was high.".into()),
            (12., 60., 480., "This measures the tempera-".into()),
        ],
        vec![
            (12., 60., 105., "ture in the glass.".into()),
            (12., 60., 275., "A new experiment began.".into()),
        ],
    ]);
    let (dir, mut shelf) = library();
    let book = library::copy_in(&dir, &path).unwrap();
    let hash = book.hash.clone();
    shelf.add(book);
    let pdf = Pdf::open(&path).unwrap();
    let (first, second) = (pdf.text(0), pdf.text(1));
    let start = first.content.rfind("reading").unwrap();
    let mut style = style();
    style.settings.max_column_count = 1;
    let ui = open(&mut shelf, &hash, style.clone());
    ui.page();
    ui.ask(Ask::Reflow(Some(Default::default())));
    let hit = |i, range| ui.ask(Ask::Go(Spot::Letters(i, range)));
    let mark = |r: Rect, expected: &str| {
        ui.0.send(Ask::SelectWord(r.x + 2., r.y + r.height / 2.)).unwrap();
        let selection = ui.until(|t| if let Tell::Selection(Some(s)) = t { Some(s) } else { None });
        assert_eq!(selection.text, expected);
        ui.ask(Ask::Highlight("highlight".into(), "yellow".into(), expected.into()))
    };
    let earlier = hit(0, first.find("reading").unwrap()).found[0];
    let later = hit(0, start..start+7).found[0];
    assert!(later.y > earlier.y);
    let marked = mark(later, "reading");
    let id = marked.highlights[0].id.clone();
    assert_eq!(marked.highlights[0].rects[0].y, later.y);
    // A search result on sheet two now lives in the previous EPUB section.
    let suffix = second.find("ture").unwrap();
    let found = hit(1, suffix.clone());
    assert_eq!(found.number, 1);
    assert_eq!(mark(found.found[0], "temperature").highlights.len(), 2);
    let open_book = shelf.open_book(&hash).unwrap();
    {
        let cfg = open_book.config();
        let notes = &cfg.booknotes;
        assert_eq!(notes[0].rest["pdfRanges"], json!([[0, start, start+7]]));
        let prefix = first.find("tempera").unwrap();
        assert_eq!(notes[1].rest["pdfRanges"], json!([[0,prefix.start,prefix.end],[1,suffix.start,suffix.end]]));
        assert!(cfg.sync.pdf_position.is_some());
    }
    style.width = 364.;
    style.settings.default_font_size = 22.;
    assert_eq!(ui.ask(Ask::Style(Box::new(style.clone()))).highlights.len(), 2);
    let original = ui.ask(Ask::Reflow(None));
    let original_mark = original.highlights.iter().find(|m| m.id == id).unwrap();
    let sheet = original.tiles[0].rect;
    let expected = first.rects(&(start..start+7))[0].placed(sheet.width / pdf.size(0).0, sheet.x, sheet.y);
    assert!((original_mark.rects[0].y - expected.y).abs() < 1.);
    let next = ui.ask(Ask::Turn(1));
    assert_eq!(next.highlights.len(), 1);
    assert_eq!(next.highlights[0].text, "temperature");
    // Selecting from the second printed page must include the first half, too.
    let split = next.highlights[0].id.clone();
    ui.0.send(Ask::SelectMark(split.clone())).unwrap();
    let selection = ui.until(|t| if let Tell::Selection(Some(s)) = t { Some(s) } else { None });
    assert_eq!(selection.text, "temperature");
    assert!(selection.around.0.ends_with("measures the") && selection.around.1.starts_with("in the glass"));
    let ranges = open_book.config().booknotes[1].rest["pdfRanges"].clone();
    let r = next.highlights[0].rects[0];
    ui.ask(Ask::Stretch { id: Some(split.clone()), end: true, to: (r.x + r.width, r.y), words: false, done: true });
    assert_eq!(open_book.config().booknotes[1].rest["pdfRanges"], ranges);
    // A stale end on a hidden page must not be sliced when selecting this mark.
    open_book.config().booknotes[1].rest["pdfRanges"][0][2] = json!(usize::MAX);
    ui.ask(Ask::NotesChanged);
    ui.0.send(Ask::SelectMark(split)).unwrap();
    assert!(ui.until(|t| if let Tell::Selection(s) = t { Some(s) } else { None }).is_none());
    open_book.config().booknotes[1].rest["pdfRanges"] = ranges;
    ui.close();
    let folder = shelf.book_dir(&hash);
    let source = shelf.book_path(shelf.book(&hash).unwrap());
    assert_eq!(pdf::plans::summary(&folder).unwrap().saved, 2);
    for regenerate in [false, true] {
        if regenerate {
            let location = open_book.config().location.clone();
            pdf::plans::clear(&folder).unwrap();
            assert!(!pdf::plans::available(&folder));
            assert_eq!(library::hash(&source).unwrap(), hash);
            assert_eq!(open_book.config().location, location);
            assert_eq!(open_book.config().booknotes.len(), 2);
            pdf::plans::prepare(&folder, &source, Default::default(), 1, || false).unwrap();
            assert_eq!(pdf::plans::summary(&folder).unwrap().saved, 2);
        }
        let ui = open(&mut shelf, &hash, style.clone());
        ui.page();
        ui.ask(Ask::Reflow(Some(Default::default())));
        let back = ui.ask(Ask::Go(Spot::Note(id.clone())));
        let selected = back.highlights.iter().find(|m| m.id == id).unwrap();
        let found = ui.ask(Ask::Go(Spot::Letters(0, start..start+7)));
        assert_eq!(selected.rects[0].y, found.found[0].y);
        assert_eq!(ui.ask(Ask::Go(Spot::Letters(1, suffix.clone()))).number, 1);
        if regenerate {
            // A rebuild reloads the open quality. Clearing it should keep the
            // same marks in the source without writing another plan.
            let quality = pdf::reflow::Quality::Fast;
            pdf::plans::clear_mode(&folder, quality).unwrap();
            let refreshed = ui.ask(Ask::ReflowChanged { quality, cleared: false });
            assert_eq!(refreshed.highlights.len(), 2);
            assert!(pdf::plans::available(&folder));
            pdf::plans::clear_mode(&folder, quality).unwrap();
            let original = ui.ask(Ask::ReflowChanged { quality, cleared: true });
            assert_eq!(original.number, 1);
            assert!(original.highlights.iter().any(|m| m.id == id));
            assert!(!pdf::plans::available(&folder));
        }
        ui.close();
    }
    drop(shelf);
    std::fs::remove_dir_all(dir).unwrap();
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn reflow_prefers_text_for_prose_around_inline_variables() {
    use pdf::reflow::{Math, Options, book};
    let path = printed(&[vec![
        (12., 60., 95., "The first observation showed".into()),
        (12., 60., 111., "that the value S at m* survives the next test".into()),
        (12., 60., 127., "even after a change of scale.".into()),
        (12., 60., 180., "The value m".into()),
        (8., 120., 177., "*".into()),
        (12., 127., 180., "is used when m* < m.".into()),
    ]]);
    let pdf = Arc::new(Pdf::open(&path).unwrap());
    let options = Options { math: Math::Text, ..Default::default() };
    let flow = book(pdf.clone(), options);
    let page = Section::load(&flow, 0, &style(), &readest_core::fonts::of(&style().settings)).unwrap();
    assert_eq!(page.every("S at m* survives").len(), 1);
    assert_eq!(page.every("The value m* is used when m* < m.").len(), 1);
    let (ui, dir) = opened(path.to_str().unwrap(), style());
    ui.page();
    ui.ask(Ask::Reflow(Some(options)));
    let (tx, rx) = mpsc::channel();
    ui.0.send(Ask::Aloud(Aloud::Text(0, tx))).unwrap();
    let speech = rx.recv_timeout(Duration::from_secs(5)).unwrap().into_iter().map(|(_, s, _)| s).collect::<Vec<_>>().join(" ");
    assert_eq!(speech.matches("survives the next test").count(), 1);
    assert_eq!(speech.matches("is used when").count(), 1);
    ui.close();
    std::fs::remove_dir_all(dir).unwrap();
    drop(flow);
    drop(pdf);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn reflow_separates_only_repeated_isolated_margin_text() {
    let notice = "This is a recurring notice printed outside the body in every copy of this document.";
    let label = "This figure has an independent rotated label which should remain with the diagram.";
    let mut pages = vec![vec![
        (12., 50., 105., "The survey began in the early morning.".into()),
        (12., 50., 205., "The river was still rising in the afternoon.".into()),
        (12., 50., 221., "The current was fast.".into()),
    ]; 5];
    // Additional ink in the same margin makes it unsafe to omit.
    pages[4].push((10., 419., 474., "Fig.".into()));
    let path = printed_with(&pages, |i| {
        let side = if i == 3 { label } else { notice };
        format!("BT /F 8 Tf 0 -1 1 0 422 540 Tm ({side}) Tj ET\n")
    });
    let book = pdf::reflow::book(Arc::new(Pdf::open(&path).unwrap()), Default::default());
    for i in 0..5 {
        let html = String::from_utf8(book.read(&format!("{i}/page.xhtml")).unwrap()).unwrap();
        assert_eq!(html.contains("The river was still rising"), i < 3, "page {i}: {html}");
        assert_eq!(html.contains("<img "), i >= 3);
    }
    drop(book);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn reflow_preserves_printed_ink_under_hidden_notation() {
    use pdf::reflow::{Math, Options, book};
    // Identical selectable text and geometry. The second line is a hidden
    // transcript over a painted region that need not say the same thing.
    let path = printed_with(&[vec![(12., 60., 105., "The value x* was measured again.".into())]], |_| {
        "60 517 165 11 re f BT /F 12 Tf 3 Tr 60 520 Td (The value x* was measured again.) Tj ET\n".into()
    });
    let pdf = Arc::new(Pdf::open(&path).unwrap());
    assert_eq!(pdf.text(0).content.matches("measured again").count(), 2);
    let flow = book(pdf, Options { math: Math::Text, ..Default::default() });
    let html = String::from_utf8(flow.read("0/page.xhtml").unwrap()).unwrap();
    assert_eq!(html.matches("measured again").count(), 1);
    assert_eq!(html.matches("<img ").count(), 1);
    drop(flow);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn printed_region_selection_uses_the_reader() {
    let path = printed_with(&[vec![
        (12., 48., 72., "A regular opening sentence gives the reader a position.".into()),
        (12., 48., 118., "Printed words remain (available), beside the sum x + y.".into()),
        (12., 48., 162., "sin x + cos y = sin z".into()),
        (12., 48., 244., "A regular paragraph follows the source region.".into()),
        (12., 48., 302., "This paragraph also keeps ordinary text.".into()),
        (12., 48., 340., "More readable material to identify the prose.".into()),
    ]], |_| "BT /F 12 Tf 3 Tr 48 490 Td (Invisible counterfeit text must never be spoken.) Tj ET\n".into());
    let book = pdf::reflow::book(Arc::new(Pdf::open(&path).unwrap()), Default::default());
    for scrolled in [true, false] {
        let mut style = style();
        style.settings.scrolled = scrolled;
        style.settings.max_column_count = 1;
        let fonts = readest_core::fonts::of(&style.settings);
        let (ui, dir) = opened(path.to_str().unwrap(), style.clone());
        ui.page();
        let first = ui.ask(Ask::Reflow(Some(Default::default())));
        let tile = first.tiles[0].rect;
        let mut section = Section::load(&book, 0, &style, &fonts).unwrap();
        let mut point = |word: &str, frac: f32| {
            let (a, b) = section.every(word)[0];
            let r = section.rects(0, a, b)[0];
            (tile.x + r.x + r.width * frac, tile.y + r.y + r.height * 0.5)
        };
        let (x, y) = point("available", 0.5);
        ui.0.send(Ask::SelectWord(x, y)).unwrap();
        let text = ui.until(|t| {
            if let Tell::Selection(Some(s)) = t {
                Some(s.text)
            } else {
                None
            }
        });
        assert_eq!(text, "available");
        let a = point("Printed", 0.04);
        let b = point("beside", 0.96);
        for (start, end) in [(a, b), (b, a)] {
            assert_eq!(
                ui.select(start, end),
                "Printed words remain (available), beside"
            );
        }
        let c = point("paragraph", 0.99);
        for (start, end) in [(a, c), (c, a)] {
            let copy = ui.select(start, end);
            assert!(
                copy.starts_with("Printed words remain (available), beside the sum")
                    && copy.ends_with("A regular paragraph"),
                "{copy:?}"
            );
            assert!(!copy.contains("counterfeit") && !copy.contains("sin"));
            assert_eq!(copy.matches('…').count(), 1, "{copy:?}");
            assert!(!copy.contains('\u{fffc}'), "{copy:?}");
        }
        drop(ui);
        let _ = std::fs::remove_dir_all(dir);
    }
    drop(book);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn printed_region_distinguishes_a_tilted_symbol_from_a_rotated_label() {
    let rows = vec![
        (
            12.,
            48.,
            112.,
            "An ordinary opening paragraph starts the page.".into(),
        ),
        (12., 48., 165., "Printed words beside the sum x + y.".into()),
        (
            12.,
            48.,
            228.,
            "A regular paragraph follows the picture.".into(),
        ),
        (
            12.,
            48.,
            274.,
            "Additional body text for the reader.".into(),
        ),
    ];
    let path = printed_with(&[rows.clone(), rows], |i| {
        let mark = if i == 0 { "Z" } else { "Tilted label" };
        format!("BT /F 16 Tf 0.98 -0.2 0.2 0.98 245 535 Tm ({mark}) Tj ET\n")
    });
    let book = pdf::reflow::book(Arc::new(Pdf::open(&path).unwrap()), Default::default());
    for i in 0..2 {
        let html = String::from_utf8(book.read(&format!("{i}/page.xhtml")).unwrap()).unwrap();
        assert!(html.contains("<img "), "{html}");
        assert_eq!(
            html.contains("Printed words beside the sum"),
            i == 0,
            "{html}"
        );
        assert!(!html.contains("Tilted") && !html.contains('Z'));
    }
    drop(book);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}
