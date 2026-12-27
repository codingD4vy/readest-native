use super::*;
use crate::library::{self, Library};
use std::{io::{BufRead, BufReader, Read, Write}, net::TcpListener, path::PathBuf, sync::Arc};

type Files = Arc<Mutex<BTreeMap<String, Vec<u8>>>>;

/// A small WebDAV server, whose folders are files that end with a slash.
fn server() -> (String, Files) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/dav", listener.local_addr().unwrap());
    let files: Files = Arc::new(Mutex::new([("/".to_owned(), Vec::new())].into()));
    let all = files.clone();
    thread::spawn(move || for stream in listener.incoming().flatten() {
        let all = all.clone();
        thread::spawn(move || {
            let mut from = BufReader::new(stream);
            loop {
                let mut line = String::new();
                if from.read_line(&mut line).unwrap_or(0) == 0 { return }
                let mut words = line.split(' ');
                let (method, path) = (words.next().unwrap().to_owned(), percent_encoding::percent_decode_str(words.next().unwrap()).decode_utf8().unwrap().strip_prefix("/dav").unwrap().to_owned());
                let (mut size, mut login) = (0, false);
                loop {
                    let mut line = String::new();
                    from.read_line(&mut line).unwrap();
                    let low = line.to_lowercase();
                    if let Some(n) = low.strip_prefix("content-length:") { size = n.trim().parse().unwrap() }
                    login |= line.trim_end().ends_with("Basic bWU6c2VjcmV0");
                    if line.trim().is_empty() { break }
                }
                let mut body = vec![0; size];
                from.read_exact(&mut body).unwrap();
                let mut all = lock(&all);
                let folder = format!("{}/", path.trim_end_matches('/'));
                let parent = format!("{}/", path.trim_end_matches('/').rsplit_once('/').unwrap_or_default().0);
                let (status, etag, answer) = if !login { (401, String::new(), Vec::new()) } else {
                    match &*method {
                        "GET" | "HEAD" => all.get(&path).map_or((404, String::new(), Vec::new()), |f| (200, format!("ETag: \"{:x}\"\r\n", f.iter().fold(7u64, |h, b| h.wrapping_mul(31).wrapping_add(*b as u64))), f.clone())),
                        "PUT" | "MKCOL" if !all.contains_key(&parent) => (409, String::new(), Vec::new()),
                        "PUT" => { all.insert(path.clone(), body); (201, String::new(), Vec::new()) }
                        "MKCOL" if all.contains_key(&folder) => (405, String::new(), Vec::new()),
                        "MKCOL" => { all.insert(folder, Vec::new()); (201, String::new(), Vec::new()) }
                        "DELETE" => { all.retain(|k, _| !k.starts_with(&folder)); (204, String::new(), Vec::new()) }
                        "PROPFIND" if !all.contains_key(&folder) => (404, String::new(), Vec::new()),
                        "PROPFIND" => {
                            let one = |k: &String| format!("<d:response><d:href>/dav{}</d:href><d:propstat><d:prop><d:resourcetype>{}</d:resourcetype></d:prop></d:propstat></d:response>", k.split('/').map(crate::web::encoded).collect::<Vec<_>>().join("/"), if k.ends_with('/') { "<d:collection/>" } else { "" });
                            let near = |k: &&String| **k == folder || k.strip_prefix(&folder).is_some_and(|n| !n.trim_end_matches('/').contains('/'));
                            (207, String::new(), format!("<?xml version=\"1.0\"?><d:multistatus xmlns:d=\"DAV:\">{}</d:multistatus>", all.keys().filter(near).map(one).collect::<String>()).into_bytes())
                        }
                        _ => (400, String::new(), Vec::new()),
                    }
                };
                drop(all);
                let to = from.get_mut();
                write!(to, "HTTP/1.1 {status} X\r\n{etag}Content-Length: {}\r\n\r\n", answer.len()).unwrap();
                if method != "HEAD" { to.write_all(&answer).unwrap() }
                to.flush().unwrap();
            }
        });
    });
    (address, files)
}

struct Device {
    library: Shared,
    known: Known,
    place: Box<dyn Place>,
    ways: Ways,
}

impl Device {
    fn new(name: &str, server: &str) -> Self {
        let dir: PathBuf = std::env::temp_dir().join(format!("readest-folder-{}-{name}", uuid::Uuid::new_v4()));
        let dav = WebDav { server_url: server.into(), username: "me".into(), password: "secret".into(), root_path: "/my books".into(), ..WebDav::default() };
        let place = Box::new(dav::Dav::new(&dav));
        Self { library: Library::open(dir).unwrap().shared(), known: Known::default(), place, ways: Ways { enabled: true, sync_books: true, device_id: name.into(), ..Ways::default() } }
    }

    fn folder(&self) -> Folder<'_> {
        Folder { place: &*self.place, library: &self.library, known: &self.known, reading: &|_| None }
    }

    fn sync(&self) -> Outcome {
        let out = self.folder().all(&self.ways, false, &|_, _, _| ()).unwrap();
        assert_eq!(out.trouble(), None);
        out
    }

    fn book(&self, hash: &str) -> Book {
        lock(&self.library).book(hash).cloned().unwrap()
    }
}

#[test]
fn two_devices_share_a_folder() {
    let (address, files) = server();
    lock(&files).insert("/my books/".into(), Vec::new());
    let (one, two) = (Device::new("one", &address), Device::new("two", &address));
    let file = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sample-alice.epub"));
    let book = library::copy_in(lock(&one.library).dir(), file).unwrap();
    let hash = book.hash.clone();
    lock(&one.library).add(book);
    let open = lock(&one.library).open_book(&hash).unwrap();
    {
        let mut config = open.config();
        (config.location, config.progress, config.updated_at) = (Some("epubcfi(/6/8!/4/2/1:0)".into()), Some((3.0, 9.0)), now());
        config.booknotes.push(Note::new("annotation", "epubcfi(/6/8!/4/2/1:1)".into(), "one's".into()));
    }
    assert_eq!(one.sync().synced, 1);
    let name = format!("/my books/Readest/books/{hash}/{}", file_name(&one.book(&hash)));
    assert_eq!(lock(&files)[&name], fs::read(file).unwrap());
    // Nothing is new: nothing is written.
    let before = lock(&files).clone();
    assert_eq!((one.sync().synced, one.sync().synced), (0, 0));
    assert!(*lock(&files) == before);

    // The other has it on its shelf with its place and notes, and its file once it is asked for.
    assert_eq!(two.sync().synced, 1);
    let there = two.book(&hash);
    assert_eq!((there.title.as_str(), there.downloaded_at, there.uploaded_at.is_some()), (one.book(&hash).title.as_str(), None, true));
    let copy = lock(&two.library).open_book(&hash).unwrap();
    let at = |o: &library::Open| { let c = o.config(); (c.location.clone().unwrap(), c.booknotes.len()) };
    assert_eq!(at(&copy), ("epubcfi(/6/8!/4/2/1:0)".into(), 1));
    assert!(copy.config().position_to_push() && copy.config().notes_to_push().len() == 1, "Readest's cloud hasn't seen them");
    assert!(two.folder().get(&there, &|_, _| ()).unwrap() && lock(&two.library).book_path(&there).is_file());

    // What Readest itself wrote there that this app knows nothing of stays.
    {
        let mut all = lock(&files);
        let index = all.get_mut("/my books/Readest/library.json").unwrap();
        let mut value: Value = serde_json::from_slice(index).unwrap();
        value["books"][0]["primaryLanguage"] = "en".into();
        *index = serde_json::to_vec(&value).unwrap();
    }
    // Both write a note, and one of them reads on.
    copy.config().booknotes.push(Note::new("annotation", "epubcfi(/6/8!/4/2/1:5)".into(), "two's".into()));
    {
        let mut config = copy.config();
        (config.location, config.updated_at) = (Some("epubcfi(/6/10!/4/2/1:0)".into()), now() + 5);
    }
    lock(&two.library).update(&hash, |b| (b.title, b.updated_at, b.metadata_updated_at) = ("Alice".into(), now() + 5, Some(now() + 5)));
    open.config().booknotes.push(Note::new("annotation", "epubcfi(/6/8!/4/2/1:9)".into(), "one's too".into()));
    lock(&one.library).update(&hash, |b| b.touch());
    one.sync();
    two.sync();
    one.sync();
    assert_eq!((at(&open), at(&copy)), (("epubcfi(/6/10!/4/2/1:0)".into(), 3), ("epubcfi(/6/10!/4/2/1:0)".into(), 3)));
    assert_eq!(one.book(&hash).title, "Alice");
    let index: Value = serde_json::from_slice(&lock(&files)["/my books/Readest/library.json"]).unwrap();
    assert_eq!((index["books"][0]["primaryLanguage"].as_str(), index["books"][0]["title"].as_str(), index["books"][0].get("downloadedAt")), (Some("en"), Some("Alice"), None));

    // Deleted on one, it goes from the other and from the server.
    lock(&one.library).update(&hash, |b| b.updated_at += 10);
    one.sync();
    two.sync();
    thread::sleep(std::time::Duration::from_millis(40));
    lock(&one.library).delete(&hash).unwrap();
    one.sync();
    two.sync();
    assert!(two.book(&hash).deleted_at.is_some() && !lock(&two.library).book_path(&there).is_file());
    one.known.last.lock().unwrap().take();
    one.sync();
    assert!(!lock(&files).keys().any(|k| k.contains(&hash)), "{:?}", lock(&files).keys());

    // With another password nothing happens to what is there.
    let before = lock(&files).clone();
    let wrong = Dav { password: "no".into(), ..Dav { server_url: address, username: "me".into(), root_path: "my books".into(), ..Dav::default() } };
    let folder = Folder { place: &dav::Dav::new(&wrong), ..two.folder() };
    assert_eq!(folder.all(&two.ways, true, &|_, _, _| ()), Err(Trouble::Refused));
    assert!(*lock(&files) == before);
}

type Dav = WebDav;

#[test]
fn fonts_go_along() {
    let (address, files) = server();
    lock(&files).insert("/my books/".into(), Vec::new());
    let (mut one, mut two) = (Device::new("one", &address), Device::new("two", &address));
    let sync = |d: &mut Device| d.ways.fonts = d.folder().fonts(&d.ways).unwrap();
    let count = |d: &Device| lock(&d.library).settings().custom_fonts.len();
    let font = lock(&one.library).add_font(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/fonts/Bitter.ttf"))).unwrap();
    sync(&mut one);
    // The other lists it, and gets its file when it is asked for.
    sync(&mut two);
    let there = lock(&two.library).settings().custom_fonts[0].clone();
    assert!(there.unavailable && there.family == font.family && there.content_id == font.content_id);
    assert!(two.folder().font(&there).unwrap() && lock(&two.library).dir().join("Fonts").join(&there.path).metadata().unwrap().len() == font.byte_size);
    // Deleted there, it is gone everywhere.
    lock(&two.library).remove_fonts(|_| true);
    sync(&mut two);
    assert!(!lock(&files).keys().any(|k| k.contains("/fonts/B") || k.ends_with("Bitter.ttf")));
    sync(&mut one);
    sync(&mut two);
    assert_eq!((count(&one), count(&two)), (0, 0));
    // Added again, it is back.
    thread::sleep(std::time::Duration::from_millis(5));
    lock(&one.library).add_font(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/fonts/Bitter.ttf"))).unwrap();
    sync(&mut one);
    sync(&mut two);
    assert_eq!(count(&two), 1);
}
