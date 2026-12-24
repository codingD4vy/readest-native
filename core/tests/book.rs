//! Against a book highlighted in Readest: the same places must come out.
use readest_core::{
    cfi,
    epub::Book,
    library::{self, Library},
    reader::{self, Ask, Page, Tell},
    section::{Image, PageStyle, Section},
};
use serde_json::Value;
use std::{
    path::{Path, PathBuf},
    sync::{Arc, atomic::{AtomicUsize, Ordering}, mpsc},
    time::Duration,
};

const ALICE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sample-alice.epub");

fn style() -> PageStyle {
    PageStyle {
        width: 600.0, height: 800.0, scale: 1.0, columns: 1, margin: 48.0, gap: 64.0, font_size: 18.0,
        line_height: 1.5, justify: true, dark: false, text: "#000000".into(), link: "#0000ff".into(),
    }
}

fn alice() -> (Arc<Book>, impl Fn(usize) -> Section) {
    let book = Arc::new(Book::open(Path::new(ALICE)).unwrap());
    let (b, fonts) = (book.clone(), blitz_dom::FontContext::default());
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
            let page = section.page_of(cfi).unwrap();
            assert!(!section.rects(page, start, end).is_empty(), "{cfi} shows on page {page}");
        }
    }
}

#[test]
fn a_book_has_the_hash_readest_gives_it() {
    assert_eq!(library::hash(Path::new(ALICE)).unwrap(), "32bb20d7452627491831bb64a8d0dd94");
}

#[test]
fn every_page_reopens_where_it_was_left() {
    let (book, load) = alice();
    for i in 0..book.spine.len() {
        let mut section = load(i);
        for page in 0..section.pages() {
            if let Some(cfi) = section.page_cfi(page) {
                assert_eq!(section.page_of(&cfi), Some(page), "section {i}, {cfi}");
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
    assert!(!word.is_empty() && rects.len() == 1, "{word}: {rects:?}");
    let r = rects[0];
    assert!(r.x <= 100.0 && 100.0 <= r.x + r.width && r.y <= 60.0 && 60.0 <= r.y + r.height, "{r:?}");
}

#[test]
fn a_book_that_paints_its_own_page_keeps_it() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sample-table-layout.epub");
    let book = Arc::new(Book::open(Path::new(path)).unwrap());
    let fonts = blitz_dom::FontContext::default();
    // White text on a black page.
    let page = Section::load(&book, 1, &style(), &fonts).unwrap().paint(0);
    assert!(page.opaque && page.pixels[..4] == [0, 0, 0, 255] && page.pixels.chunks(4).any(|p| p[0] > 200), "{:?}", &page.pixels[..4]);
    // In the dark the reader's own colors hold: light text on the clear page.
    let dark = PageStyle { dark: true, text: "#dededa".into(), ..style() };
    let page = Section::load(&book, 1, &dark, &fonts).unwrap().paint(0);
    assert!(!page.opaque && page.pixels.chunks(4).any(|p| p[3] == 255 && p[0] > 200));
}

#[test]
fn contents_lead_to_chapters() {
    let (book, _) = alice();
    let chapter = book.toc.iter().find(|t| t.label.contains("Pool of Tears")).unwrap();
    assert_eq!(chapter.section, 4);
    assert!(book.progress(4, 0.5) > book.progress(4, 0.0) && book.progress(15, 1.0) == 1.0);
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
    shelf.set_progress(&hash, 0.25);
    drop(shelf);

    let shelf = Library::open(dir.clone()).unwrap();
    let books = shelf.books();
    assert_eq!((books.len(), books[0].author.as_str(), books[0].progress), (1, "Lewis Carroll", 0.25));
    assert!(shelf.cover_path(&hash).exists());
    drop(shelf);

    std::fs::write(dir.join("library.json"), "{").unwrap();
    assert!(Library::open(dir.clone()).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}

/// What a UI sees, one `Tell` at a time.
struct Ui(mpsc::Sender<Ask>, mpsc::Receiver<Tell<Arc<Image>>>);

fn open(dir: &Path, hash: &str) -> Ui {
    let (tell, told) = mpsc::channel();
    let ask = reader::open(dir.join("Books").join(hash), style(), Arc::new, move |t| drop(tell.send(t)));
    Ui(ask, told)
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
    fn page(&self) -> Page<Arc<Image>> {
        self.until(|t| if let Tell::Page(p) = t { Some(p) } else { None })
    }
    fn ask(&self, ask: Ask) -> Page<Arc<Image>> {
        self.0.send(ask).unwrap();
        self.page()
    }
}

#[test]
fn a_book_reopens_where_it_was_with_its_highlights() {
    let (dir, _shelf) = library();
    let hash = library::copy_in(&dir, Path::new(ALICE)).unwrap().hash;
    let ui = open(&dir, &hash);
    let first = ui.page();
    assert_eq!(first.page, 0);
    // A jump from the page the book opened on can be undone too.
    assert!(ui.ask(Ask::Contents(4)).can_go_back);
    let back = ui.ask(Ask::Back);
    assert_eq!((back.progress, back.can_go_back), (first.progress, false));
    // Through every page and back: no page is skipped, chapters join up, and the ends hold.
    let (mut turns, mut progress) = (0, first.progress);
    while progress < 1.0 {
        let page = ui.ask(Ask::Turn(1));
        assert!(page.progress > progress);
        (turns, progress) = (turns + 1, page.progress);
    }
    ui.0.send(Ask::Turn(1)).unwrap(); // past the end: nothing
    let mut back = ui.ask(Ask::Turn(-1));
    for _ in 1..turns {
        back = ui.ask(Ask::Turn(-1));
    }
    assert_eq!(back.progress, first.progress);

    let chapter = ui.ask(Ask::Contents(4));
    assert!(chapter.can_go_back && chapter.contents == Some(4));
    ui.ask(Ask::Turn(1));
    // Dragged backwards, it is the same highlight.
    ui.0.send(Ask::Select { from: (300.0, 90.0), to: (100.0, 60.0) }).unwrap();
    let text = ui.until(|t| if let Tell::Selection(Some(s)) = t { Some(s.text) } else { None });
    assert!(text.split(' ').count() > 5 && !text.contains('\n'), "one paragraph: {text}");
    let page = ui.ask(Ask::Highlight("green".into()));
    assert_eq!((page.highlights.len(), page.highlights[0].rects.len()), (1, 2));
    ui.0.send(Ask::Tap(110.0, 85.0)).unwrap();
    assert_eq!(ui.until(|t| if let Tell::Highlight(i) = t { Some(i) } else { None }), 0);
    drop(ui.0);
    while ui.1.recv().is_ok() {} // it saves, then ends

    let again = open(&dir, &hash).page();
    assert_eq!((again.page, again.progress), (page.page, page.progress));
    let h = &again.highlights[0];
    assert_eq!((h.color.as_str(), &h.text), ("green", &text));
    std::fs::remove_dir_all(dir).unwrap();
}
