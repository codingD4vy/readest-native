//! Books that aren't EPUBs or PDFs. Those of text are taken apart into what an EPUB has, as foliate-js and Readest do it, so
//! that a place in one is the same place there.

pub mod comic;
mod fb2;
pub(crate) mod html;
mod markdown;
pub(crate) mod mobi;
pub mod plain;
pub use mobi::unescape as unescape_html;

use crate::{Result, epub::{Made, decode}};
use regex::Regex;
use std::{fs::File, io::{BufReader, Read, Seek, SeekFrom}, path::Path, sync::LazyLock};
use zip::ZipArchive;

/// The names of files that can be opened, as they end.
pub const ENDINGS: [&str; 19] = ["epub", "pdf", "mobi", "azw", "azw3", "fb2", "fbz", "zip", "cbz", "txt", "md", "markdown", "textpack", "html", "htm", "mhtml", "mht", "prc", "m4b"];
/// What formats are called in the library.
pub const NAMES: [&str; 12] = ["EPUB", "PDF", "MOBI", "AZW", "AZW3", "CBZ", "FB2", "FBZ", "MD", "TEXTBUNDLE", "HTML", "M4B"];
/// Those whose books are pictures of pages.
pub const FIXED: [&str; 2] = ["PDF", "CBZ"];
/// The largest file of text that is read whole.
const MAX: u64 = 256 << 20;

type Zip = ZipArchive<BufReader<File>>;

/// How a file in a format ends.
pub fn ending(format: &str) -> String {
    if format == "TEXTBUNDLE" { "zip".into() } else { format.to_lowercase() }
}

/// A file's name without what a second download of it adds: "novel.epub (1)".
pub fn name_of(path: &Path) -> String {
    static AGAIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\.\w+)\s*\(\d+\)$").unwrap());
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    AGAIN.replace(&name, "$1").into_owned()
}

pub fn can_open(path: &Path) -> bool {
    let name = name_of(path).to_lowercase();
    name.rsplit_once('.').is_some_and(|(_, end)| ENDINGS.contains(&end))
}

/// By what is in it, and its name where that doesn't tell: the order is Readest's.
pub fn format(path: &Path) -> Result<&'static str> {
    let io = |e: std::io::Error| format!("Can't open {}: {e}", path.display());
    let name = name_of(path).to_lowercase();
    let ends = |all: &[&str]| all.iter().any(|e| name.ends_with(e));
    let mut file = File::open(path).map_err(io)?;
    let mut start = Vec::new();
    file.by_ref().take(1024).read_to_end(&mut start).map_err(io)?;
    if start.is_empty() {
        return Err("The file is empty".into());
    }
    if ends(&[".md", ".markdown"]) {
        return Ok("MD");
    }
    if ends(&[".html", ".htm", ".mhtml", ".mht"]) {
        return Ok("HTML");
    }
    if ends(&[".txt"]) {
        return Ok("TXT");
    }
    if ends(&[".m4b"]) {
        return Ok("M4B");
    }
    if start.starts_with(b"PK\x03") || ends_as_zip(&mut file) {
        let Ok(mut zip) = open_zip(path) else { return Ok("EPUB") };
        let packed = ends(&[".fb.zip", ".fb2.zip", ".fbz"]);
        return Ok(match () {
            _ if ends(&[".cbz"]) || !packed && comic::only_pictures(&zip) => "CBZ",
            _ if packed => "FBZ",
            _ if text_of_bundle(&mut zip).is_some() => "TEXTBUNDLE",
            _ => "EPUB",
        });
    }
    if start.windows(5).any(|w| w == b"%PDF-") {
        return Ok("PDF");
    }
    if mobi::is_mobi(&start) {
        return Ok(if ends(&[".azw"]) { "AZW" } else if ends(&[".azw3"]) { "AZW3" } else { "MOBI" });
    }
    if ends(&[".fb2"]) {
        return Ok("FB2");
    }
    Err("This isn't a book that can be opened, or it is damaged".into())
}

/// Its pages are pictures, or drawn.
pub fn is_fixed(path: &Path) -> bool {
    format(path).is_ok_and(|f| FIXED.contains(&f))
}

/// The list at the end of a zip, whose first bytes may be spoiled.
fn ends_as_zip(file: &mut File) -> bool {
    let mut end = Vec::new();
    let length = file.seek(SeekFrom::End(0)).unwrap_or(0);
    let read = file.seek(SeekFrom::Start(length.saturating_sub(65_557))).and_then(|_| file.read_to_end(&mut end));
    read.is_ok() && end.windows(4).any(|w| w == b"PK\x05\x06")
}

fn open_zip(path: &Path) -> Result<Zip> {
    let file = File::open(path).map_err(|e| format!("Can't open {}: {e}", path.display()))?;
    ZipArchive::new(BufReader::new(file)).map_err(|e| format!("It isn't a whole file ({e})."))
}

fn names_in(zip: &Zip) -> Vec<String> {
    zip.file_names().filter_map(|n| n.ok()).filter(|n| !n.ends_with('/')).map(|n| n.to_string()).collect()
}

fn read_in(zip: &mut Zip, name: &str) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    zip.by_name(name).ok()?.take(MAX).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The Markdown in a zip that holds one document with its pictures.
fn text_of_bundle(zip: &mut Zip) -> Option<String> {
    let names = names_in(zip);
    if names.iter().any(|n| n.eq_ignore_ascii_case("META-INF/container.xml")) {
        return None;
    }
    let all: Vec<_> = names.into_iter().filter(|n| !n.starts_with("__MACOSX/") && [".md", ".markdown"].iter().any(|e| n.to_lowercase().ends_with(e))).collect();
    if let [one] = &*all {
        return Some(one.clone());
    }
    let mut text = all.into_iter().filter(|n| ["text.md", "text.markdown"].contains(&&*n.rsplit('/').next().unwrap_or_default().to_lowercase()));
    text.next().filter(|_| text.next().is_none())
}

fn whole(path: &Path) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path).and_then(|f| f.take(MAX).read_to_end(&mut bytes)).map_err(|e| format!("Can't read {}: {e}", path.display()))?;
    Ok(bytes)
}

/// A book of text of one of these formats. None for one that is an EPUB. `name` is what it is called where its file isn't
/// (the library's are all "book").
pub fn open(path: &Path, format: &str, name: Option<&str>) -> Result<Option<Made>> {
    let name = name.map_or_else(|| name_of(path), str::to_owned);
    let made = match format {
        "MOBI" | "AZW" | "AZW3" => mobi::open(path)?,
        "FB2" => fb2::open(&whole(path)?)?,
        "FBZ" => {
            let mut zip = open_zip(path)?;
            let names = names_in(&zip);
            let inside = names.iter().find(|n| n.ends_with(".fb2")).or(names.first()).ok_or("There is no book in this file")?;
            fb2::open(&read_in(&mut zip, inside).ok_or("There is no book in this file")?)?
        }
        "MD" => markdown::open(&decode(&whole(path)?), &name, None),
        "TEXTBUNDLE" => {
            let mut zip = open_zip(path)?;
            let text = text_of_bundle(&mut zip).ok_or("There is no text in this file")?;
            let source = decode(&read_in(&mut zip, &text).unwrap_or_default());
            let name = name.trim_end_matches(".zip").trim_end_matches(".textpack");
            markdown::open(&source, &format!("{name}.md"), Some((zip, text)))
        }
        "HTML" => html::open(&whole(path)?, &name)?,
        _ => return Ok(None),
    };
    Ok(Some(made))
}

/// The language of a text, by its first thousand letters: Readest asks franc, which goes by the same groups of three letters.
pub fn language_of(text: &str) -> String {
    static NOISE: LazyLock<[Regex; 3]> = LazyLock::new(|| [r"(?i)[a-z][a-z0-9+.-]{0,31}://[^\s\u{3000}-\u{303f}\u{ff00}-\u{ffef}]+", r"(?i)\b[0-9a-f]{16,}\b", r"\s+"].map(|r| Regex::new(r).unwrap()));
    let mut head: String = text.chars().take(32_768).collect();
    for noise in &*NOISE {
        head = noise.replace_all(&head, " ").into_owned();
    }
    let sample: String = head.chars().take(1000).collect();
    let by_letters = crate::speech::text::language_of(&sample, "");
    if !by_letters.is_empty() {
        return by_letters;
    }
    if sample.trim().chars().count() < 10 {
        return "en".into();
    }
    use whatlang::Lang::*;
    whatlang::detect(&sample).map_or("en", |found| match found.lang() {
        Rus => "ru", Cmn => "zh", Spa => "es", Por => "pt", Ita => "it", Fra => "fr", Deu => "de", Ukr => "uk", Kat => "ka", Ara => "ar", Hin => "hi", Jpn => "ja", Heb => "he", Yid => "yi", Pol => "pl", Amh => "am",
        Jav => "jv", Kor => "ko", Nob => "nb", Dan => "da", Swe => "sv", Fin => "fi", Tur => "tr", Nld => "nl", Hun => "hu", Ces => "cs", Ell => "el", Bul => "bg", Bel => "be", Mar => "mr", Kan => "kn", Ron => "ro",
        Slv => "sl", Hrv => "hr", Srp => "sr", Mkd => "mk", Lit => "lt", Lav => "lv", Est => "et", Tam => "ta", Vie => "vi", Urd => "ur", Tha => "th", Guj => "gu", Uzb => "uz", Pan => "pa", Aze => "az", Ind => "id",
        Tel => "te", Pes => "fa", Mal => "ml", Ori => "or", Mya => "my", Nep => "ne", Sin => "si", Khm => "km", Tuk => "tk", Aka => "ak", Zul => "zu", Sna => "sn", Afr => "af", Lat => "la", Slk => "sk", Cat => "ca",
        Tgl => "tl", Hye => "hy", Cym => "cy", Ben => "bn", _ => "en",
    }).to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::epub::Book;
    use std::{io::Write, path::PathBuf};

    fn file(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("readest-formats-{}-{:?}", std::process::id(), std::thread::current().id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(name), bytes).unwrap();
        dir.join(name)
    }

    fn zip(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in files {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    fn page(book: &Book, i: usize) -> String {
        String::from_utf8(book.read(&book.spine[i].path).unwrap()).unwrap()
    }

    const FB2: &str = r##"<?xml version="1.0" encoding="utf-8"?>
<FictionBook xmlns="http://www.gribuser.ru/xml/fictionbook/2.0" xmlns:l="http://www.w3.org/1999/xlink">
<description><title-info><author><first-name>Ann</first-name><last-name>Lee</last-name></author><book-title>The  Title</book-title><lang>en</lang><coverpage><image l:href="#c.png"/></coverpage><sequence name="S" number="2"/></title-info><document-info><id>abc</id></document-info></description>
<body><title><p>Top</p></title><section><title><p>One</p></title><p>Text <emphasis>here</emphasis><a l:href="#n1" type="note">1</a>.</p><empty-line/><unknown>gone</unknown></section><section><section><title><p>Part A</p></title><p>x</p></section></section></body>
<body name="notes"><section id="n1"><p>A note &amp; more.</p></section></body>
<binary id="c.png" content-type="image/png">iVBO Rw0K</binary></FictionBook>"##;

    #[test]
    fn a_fiction_book_opens() {
        for (name, bytes) in [("a.fb2", FB2.as_bytes().to_vec()), ("a.fb2.zip", zip(&[("x.fb2", FB2.as_bytes())]))] {
            let path = file(name, &bytes);
            assert_eq!(format(&path).unwrap(), if name.ends_with("zip") { "FBZ" } else { "FB2" });
            let book = Book::open(&path).unwrap();
            assert_eq!((book.title.as_str(), book.author.as_str(), book.spine.len()), ("The Title", "Ann Lee", 4));
            let toc: Vec<_> = book.toc.iter().map(|t| (t.label.as_str(), t.section, t.depth)).collect();
            assert_eq!(toc, [("Top", 0, 0), ("One", 1, 0), ("Part A", 2, 0), ("Part A", 2, 1), ("A note & more.", 3, 0)]);
            assert!(page(&book, 1).contains(r##"<section class="section"><header class="title"><h1 class="p">One</h1></header><p class="p">Text <em class="emphasis">here</em><a class="a" href="part0003.xhtml#n1" xmlns:epub="http://www.idpf.org/2007/ops" epub:type="noteref">1</a>.</p><br class="empty-line"/></section>"##), "{}", page(&book, 1));
            assert_eq!(book.read(book.cover.as_ref().unwrap()).unwrap(), b"\x89PNG\r\n");
            assert_eq!((book.metadata.series.as_str(), book.spine[3].size), ("S", 0));
            // KOReader knows it by its own elements.
            let layout = crate::xpointer::Layout::of(&book);
            for (section, word, pointer) in [(1, "here", "/FictionBook/body[1]/section[1]/p/emphasis/text().0"), (0, "op", "/FictionBook/body[1]/title/p/text().1"), (2, "Part", "/FictionBook/body[1]/section[2]/section/title/p/text().0"), (3, "note", "/FictionBook/body[2]/section/p/text().2")] {
                let doc = crate::section::parse(&book, section).unwrap();
                let dom = crate::dom::Dom(&doc);
                let (node, offset) = dom.texts(doc.root_element().id).into_iter().find_map(|(n, t)| Some((n, t.find(word)?))).unwrap();
                let place = crate::cfi::Place { node, offset };
                assert_eq!(crate::xpointer::write(dom, &layout, section, place).unwrap(), pointer);
                assert_eq!((layout.section(pointer), crate::xpointer::find(dom, &layout, section, pointer)), (Some(section), Some(place)));
            }
        }
    }

    #[test]
    fn markdown_opens() {
        let text = "---\ntitle: \"My Book\"\nauthor: [A, B]\ntags:\n  - x\n---\nBefore.\n\n# One\n\nText[^1] and ^[an inline *one*].\n\n## Deep\n\n![p](assets/p.png)\n\n# Two\n\nAgain[^1]. [Back](#deep)\n\n[^1]: The note.\n";
        let path = file("notes.textpack", &zip(&[("b/text.md", text.as_bytes()), ("b/assets/p.png", b"PIC")]));
        assert_eq!(format(&path).unwrap(), "TEXTBUNDLE");
        let book = Book::open(&path).unwrap();
        assert_eq!((book.title.as_str(), book.author.as_str(), book.spine.len()), ("My Book", "A and B", 3));
        let toc: Vec<_> = book.toc.iter().map(|t| (t.label.as_str(), t.section, t.depth, t.fragment.as_deref())).collect();
        assert_eq!(toc, [("One", 1, 0, Some("one")), ("Deep", 1, 1, Some("deep")), ("Two", 2, 0, Some("two"))]);
        let (one, two) = (page(&book, 1), page(&book, 2));
        assert!(one.contains(r##"Text<sup><a id="fnref-1-1" href="#fn-1-1" role="doc-noteref">1</a></sup> and <sup><a id="fnref-1-2" href="#fn-1-2" role="doc-noteref">2</a></sup>."##), "{one}");
        assert!(one.contains(r##"<p>an inline <em>one</em> <a href="#fnref-1-2" role="doc-backlink" class="footnote-backref">↩</a></p>"##), "{one}");
        assert!(two.contains(r##"href="part0001.xhtml#deep""##) && two.contains("The note."), "{two}");
        assert_eq!(book.read(book.cover.as_ref().unwrap()).unwrap(), b"PIC");
        // One by itself is called as its file is.
        let path = file("Plain name.md", b"# Heading\n\nx");
        let made = open(&path, "MD", Some("Plain name.md")).unwrap().unwrap();
        assert_eq!((made.metadata.title.as_str(), made.spine.len()), ("Plain name", 1));
    }

    #[test]
    fn a_saved_page_opens() {
        let words = "<p>It was a bright cold day in April, and the clocks were striking, and there was much to tell of it, too.</p>".repeat(8);
        let html = format!("<html lang=en><head><title>A Page</title><script>x()</script></head><body><nav><a href=/>Home</a></nav><article><h1>Head</h1><img src=\"http://a.b/i.png\">{words}</article><footer>End</footer></body></html>");
        let plain = Book::open(&file("page.html", html.as_bytes())).unwrap();
        assert!(plain.title.starts_with("A Page") && page(&plain, 0).contains("bright cold day") && !page(&plain, 0).contains("x()"), "{}", page(&plain, 0));
        let saved = format!("From: <Saved>\r\nContent-Type: multipart/related; boundary=\"--B\"\r\n\r\n----B\r\nContent-Type: text/html; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\nContent-Location: http://a.b/\r\n\r\n{}\r\n----B\r\nContent-Type: image/png\r\nContent-Transfer-Encoding: base64\r\nContent-Location: http://a.b/i.png\r\n\r\nUElD\r\n----B--\r\n", html.replace('=', "=3D"));
        let book = Book::open(&file("page.mhtml", saved.as_bytes())).unwrap();
        assert!(page(&book, 0).contains("data:image/png;base64,UElD"), "{}", page(&book, 0));
    }

    #[test]
    fn a_comic_opens() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_fn(40, 60, |x, _| image::Rgba(if x < 20 { [255, 0, 0, 255] } else { [0, 0, 255, 255] })).write_to(&mut png, image::ImageFormat::Png).unwrap();
        let path = file("Saga 012.cbz", &zip(&[("b/10.png", png.get_ref()), ("b/2.png", png.get_ref()), ("ComicInfo.xml", b"<ComicInfo><Writer>W</Writer></ComicInfo>")]));
        assert_eq!(format(&path).unwrap(), "CBZ");
        let pdf = crate::pdf::Pdf::open(&path).unwrap();
        assert_eq!((pdf.pages(), pdf.size(0), pdf.toc.len()), (2, (40.0, 60.0), 3));
        let image = crate::pdf::Painter::new(&pdf).paint(0, 0.5, None, &Default::default());
        assert_eq!((image.width, image.height, &image.pixels[..4], &image.pixels[19 * 4..20 * 4]), (20, 30, &[255, 0, 0, 255][..], &[0, 0, 255, 255][..]));
        let book = crate::library::copy_in(&path.with_file_name("lib"), &path).unwrap();
        assert_eq!((book.title.as_str(), book.author.as_str(), book.series()), ("Saga 012", "W", Some(("Saga".into(), Some("12".into())))));
    }

    #[test]
    fn a_folder_of_pictures_is_a_comic() {
        let folder = std::env::temp_dir().join(format!("readest-pictures-{}/Tom & Co", std::process::id()));
        for name in ["10.png", "2.png", "more/1.png", ".thumbs/2.png", "._2.png", "notes.txt"] {
            std::fs::create_dir_all(folder.join(name).parent().unwrap()).unwrap();
            std::fs::write(folder.join(name), "png").unwrap();
        }
        let pages = comic::pages_in(&folder).unwrap();
        assert_eq!(pages, ["2.png", "10.png", "more/1.png"]);
        let book = comic::pack(&folder, &pages, None).unwrap();
        let comic = comic::Comic::open(&book).unwrap();
        assert_eq!((format(&book).unwrap(), comic.metadata.title.as_str(), comic.toc.len()), ("CBZ", "Tom & Co", 4));
        // Of the same folder again it is the same file; with more pages another one, in which the old ones are elsewhere.
        let was = || Some(("Tom & Co".to_owned(), comic.metadata.identifiers[0].value.clone()));
        let hash = |p: std::path::PathBuf| crate::library::hash(&p).unwrap();
        let before = hash(book.clone());
        assert_eq!(hash(comic::pack(&folder, &pages, was()).unwrap()), before);
        std::fs::write(folder.join("3.png"), "png").unwrap();
        let more = comic::pages_in(&folder).unwrap();
        assert_eq!((comic::moved(&book, &more).unwrap(), comic::moved(&book, &more[1..]).unwrap()), (Some(vec![0, 2, 3]), None));
        assert_ne!(hash(comic::pack(&folder, &more, was()).unwrap()), before);
        std::fs::remove_dir_all(folder.parent().unwrap()).unwrap();
    }

    /// Writes down what is made of the books in a folder, to compare with what Readest's own code makes of them.
    #[test]
    fn told_as_readest_tells() {
        let Ok(dir) = std::env::var("BOOKS_TO_TELL") else { return };
        fn shape(dom: crate::dom::Dom, n: blitz_dom::NodeId, out: &mut String) {
            match dom.0.get_node(n).map(|n| &n.data) {
                Some(blitz_dom::node::NodeData::Text(t)) => *out += &serde_json::to_string(&t.content).unwrap(),
                Some(blitz_dom::node::NodeData::Element(e)) if !["style", "script", "head"].contains(&&*e.name.local) => {
                    *out += &format!("<{}{}>", &*e.name.local, dom.attr(n, "id").filter(|i| !i.is_empty()).map(|i| format!("#{i}")).unwrap_or_default());
                    dom.nodes(n).iter().for_each(|&c| shape(dom, c, out));
                    *out += "</>";
                }
                _ => {}
            }
        }
        for path in std::fs::read_dir(format!("{dir}/in")).unwrap().flatten().map(|f| f.path()) {
            let (name, format) = (name_of(&path), format(&path).unwrap());
            let mut out = Vec::new();
            if format == "TXT" {
                let text = plain::decode(&whole(&path).unwrap());
                let (chapters, title, author, language) = plain::chapters_of(&text, &name);
                out.push(format!("TXT title={title:?} author={author:?} lang={language}"));
                out.extend(chapters.into_iter().flat_map(|c| [format!("{} {}", c.volume, serde_json::to_string(&c.title).unwrap()), c.content]));
            } else if format == "CBZ" {
                let comic = comic::Comic::open(&path).unwrap();
                out.push(format!("CBZ {:?}", comic.metadata));
                out.extend(comic.toc.iter().map(|t| format!("toc {} {} {:?} ", t.depth, t.section, t.label)));
            } else {
                let book = Book::from(open(&path, format, None).unwrap().unwrap());
                let m = &book.metadata;
                out.push(format!("{format} title={:?} author={:?} lang={:?} id={:?} pub={:?} date={:?} desc={:?} subj={:?} series={:?}", m.title, m.authors, m.languages, m.identifiers.iter().map(|i| &i.value).collect::<Vec<_>>(), m.publisher, m.published, m.description, m.subjects, m.series));
                let docs: Vec<_> = (0..book.spine.len()).map(|i| crate::section::parse(&book, i).unwrap()).collect();
                for t in &book.toc {
                    let dom = crate::dom::Dom(&docs[t.section]);
                    let mut at = String::new();
                    let mut n = t.fragment.as_ref().and_then(|f| crate::section::target(&docs[t.section], f));
                    while let Some((parent, _)) = n.and_then(|n| dom.place(n)) {
                        at = format!("/{}{at}", dom.children(parent).filter(|&c| dom.tag(c) != "head").position(|c| Some(c) == n).unwrap() + 1);
                        n = Some(parent);
                    }
                    out.push(format!("toc {} {} {} {at}", t.depth, t.section, serde_json::to_string(&t.label).unwrap()));
                }
                for (i, s) in book.spine.iter().enumerate() {
                    out.push(format!("section {i} size={}", s.size));
                    let dom = crate::dom::Dom(&docs[i]);
                    let mut text = String::new();
                    let body = dom.children(docs[i].root_element().id).find(|&n| dom.tag(n) == "body");
                    shape(dom, body.unwrap(), &mut text);
                    out.push(text);
                }
            }
            std::fs::write(format!("{dir}/rs/{name}.out"), out.join("\n") + "\n").unwrap();
        }
    }
}
