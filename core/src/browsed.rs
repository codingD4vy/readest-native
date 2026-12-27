//! What the browser gives that the reader gets books with (Readest's services/webBrowser and web_browser.rs).

use crate::{Result, formats::ENDINGS};
use std::{fs::{self, File}, io::Read, path::{Path, PathBuf}};
use url::Url;
use zip::ZipArchive;

/// So many times its size an archive may grow, and so many books may be in it: any more is a trap.
const GROWS: u64 = 20;
const MOST: usize = 100;

/// What was typed as the address of a site, `https://` where nothing else is said.
pub fn address(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let web = |t: &str| ["http://", "https://"].iter().any(|s| t.to_lowercase().starts_with(s));
    let scheme = typed.split_once(':').is_some_and(|(s, rest)| s.starts_with(|c: char| c.is_ascii_alphabetic()) && s.chars().all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)) && !rest.starts_with(|c: char| c.is_ascii_digit()));
    let whole = if web(typed) { typed.to_owned() } else if typed.is_empty() || scheme { return None } else { format!("https://{typed}") };
    Url::parse(&whole).ok().filter(|u| u.host_str().is_some_and(|h| !h.is_empty())).map(String::from)
}

pub fn host(url: &str) -> String {
    Url::parse(url).ok().and_then(|u| Some(u.host_str()?.to_owned())).unwrap_or_else(|| url.to_owned())
}

pub fn is_book(name: &str) -> bool {
    name.rsplit_once('.').is_some_and(|(_, end)| ENDINGS.contains(&&*end.to_lowercase()))
}

/// The image that was picked, of `url=…&pageUrl=…`.
pub fn picked(query: &str) -> Option<String> {
    let url = url::form_urlencoded::parse(query.as_bytes()).find(|(k, _)| k == "url")?.1.into_owned();
    Url::parse(&url).ok().filter(|u| ["http", "https"].contains(&u.scheme()) && u.host_str().is_some())?;
    Some(url)
}

/// The books in a file that was downloaded: itself, or those of an archive with books in it, which is gone then. Some servers
/// give each book so, with its cover beside it.
pub fn books_in(file: &Path) -> Result<Vec<PathBuf>> {
    let name = file.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    let own = || Ok(vec![file.to_owned()]);
    if !name.ends_with(".zip") || name.ends_with(".fb2.zip") || name.ends_with(".fb.zip") {
        return own();
    }
    let io = |e: std::io::Error| e.to_string();
    let mut room = fs::metadata(file).map_err(io)?.len().saturating_mul(GROWS);
    let Ok(mut zip) = ZipArchive::new(File::open(file).map_err(io)?) else { return own() };
    if zip.index_for_name("META-INF/container.xml").is_some() {
        return own();
    }
    let dir = file.with_extension("books");
    let mut books = Vec::new();
    let mut all = || -> Result<()> {
        for i in 0..zip.len() {
            let entry = zip.by_index(i).map_err(|e| e.to_string())?;
            let Some(name) = entry.enclosed_name().and_then(|p| Some(p.file_name()?.to_str()?.to_owned())) else { continue };
            // Notes stand beside books as text.
            if !entry.is_file() || name.starts_with('.') || !is_book(&name) || [".zip", ".txt", ".md"].iter().any(|e| name.to_lowercase().ends_with(e)) {
                continue;
            }
            if books.len() == MOST {
                return Err("Archive holds too many books".into());
            }
            fs::create_dir_all(dir.join(i.to_string())).map_err(io)?;
            let path = dir.join(i.to_string()).join(name);
            let mut out = File::create(&path).map_err(io)?;
            books.push(path);
            let size = std::io::copy(&mut entry.take(room + 1), &mut out).map_err(io)?;
            room = room.checked_sub(size).ok_or("Archive expands too much to hold books")?;
        }
        Ok(())
    };
    if let Err(e) = all() {
        let _ = fs::remove_dir_all(dir);
        return Err(e);
    }
    if books.is_empty() {
        return own();
    }
    let _ = fs::remove_file(file);
    Ok(books)
}

#[test]
fn books_come_out_of_an_archive() {
    use std::io::Write;
    assert_eq!([address(" calibre.test/x "), address("http://a.test"), address("nas.test:8080"), address("ftp://a.test"), address("javascript:alert(1)"), address("")], [Some("https://calibre.test/x".into()), Some("http://a.test/".into()), Some("https://nas.test:8080/".into()), None, None, None]);
    assert_eq!((picked("url=https%3A%2F%2Fa.test%2Fc.jpg%3Fx%3D1&pageUrl=y"), picked("url=file%3A%2F%2F%2Fetc")), (Some("https://a.test/c.jpg?x=1".into()), None));
    let dir = std::env::temp_dir().join(format!("browsed-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).unwrap();
    let make = |name: &str, all: &[(&str, &[u8])]| {
        let mut zip = zip::ZipWriter::new(File::create(dir.join(name)).unwrap());
        for (name, bytes) in all {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap();
        dir.join(name)
    };
    let books = books_in(&make("a.zip", &[("Title/Title.epub", b"book"), ("Title/desc.txt", b"no"), ("__MACOSX/._Title.epub", b"no"), ("../Other.pdf", b"pdf"), ("Title/cover.jpg", b"no")])).unwrap();
    assert_eq!(books.iter().map(|b| b.file_name().unwrap().to_str().unwrap()).collect::<Vec<_>>(), ["Title.epub"]);
    assert!(fs::read(&books[0]).unwrap() == b"book" && !dir.join("a.zip").exists());
    let kept = make("b.zip", &[("META-INF/container.xml", b""), ("x.epub", b"")]);
    assert_eq!(books_in(&kept).unwrap(), [kept]);
    assert!(books_in(&make("c.zip", &[("big.epub", &vec![0; 9 << 20])])).is_err());
    fs::remove_dir_all(dir).unwrap();
}
