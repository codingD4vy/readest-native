//! Against a book highlighted in Readest: the same places must come out.
use readest_core::{
    cfi,
    epub::Book,
    library::{self, Highlight, Library, Notes},
    section::{PageStyle, Section},
};
use serde_json::Value;
use std::{path::Path, sync::Arc};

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
fn contents_lead_to_chapters() {
    let (book, _) = alice();
    let chapter = book.toc.iter().find(|t| t.label.contains("Pool of Tears")).unwrap();
    assert_eq!(chapter.section, 4);
    assert!(book.progress(4, 0.5) > book.progress(4, 0.0) && book.progress(15, 1.0) == 1.0);
}

#[test]
fn the_library_keeps_books_and_notes_and_never_writes_over_a_damaged_file() {
    let dir = std::env::temp_dir().join(format!("readest-native-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut library = Library::open(dir.clone()).unwrap();
    let hash = library.import(Path::new(ALICE)).unwrap();
    assert_eq!(library.import(Path::new(ALICE)).unwrap(), hash, "a second import finds the first");
    let highlight = Highlight { cfi: "epubcfi(/6/4!/4/2/6,/1:0,/1:13)".into(), text: "Lewis Carroll".into(), color: "yellow".into(), created_at: 1 };
    let notes = Notes { location: Some("epubcfi(/6/10!/4)".into()), highlights: vec![highlight] };
    library.set_notes(&hash, &notes).unwrap();
    library.set_progress(&hash, 0.25).unwrap();

    let library = Library::open(dir.clone()).unwrap();
    let books = library.books();
    assert_eq!((books.len(), books[0].author.as_str(), books[0].progress), (1, "Lewis Carroll", 0.25));
    assert_eq!(library.notes(&hash).unwrap(), notes);
    assert!(library.cover_path(&hash).exists());

    std::fs::write(dir.join("library.json"), "{").unwrap();
    assert!(Library::open(dir.clone()).is_err());
    std::fs::remove_dir_all(dir).unwrap();
}
