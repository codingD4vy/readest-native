use super::*;
use serde_json::json;
use std::{io::{BufRead, BufReader, Read, Write}, net::TcpListener, sync::{Arc, Mutex}};

pub type Said = Arc<Mutex<Vec<String>>>;

/// Answers as it is told to, and keeps what was asked.
pub fn site(answer: impl Fn(&str, &str, Value) -> (u16, Value) + Send + Sync + 'static) -> (String, Said) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let (address, said) = (format!("http://{}", listener.local_addr().unwrap()), Said::default());
    let (keeps, answer) = (said.clone(), Arc::new(answer));
    std::thread::spawn(move || for stream in listener.incoming().flatten() {
        let (keeps, answer) = (keeps.clone(), answer.clone());
        std::thread::spawn(move || {
            let mut from = BufReader::new(stream);
            loop {
                let mut line = String::new();
                if from.read_line(&mut line).unwrap_or(0) == 0 { return }
                let mut parts = line.split(' ');
                let (method, path, mut size) = (parts.next().unwrap().to_owned(), parts.next().unwrap().to_owned(), 0);
                loop {
                    let mut line = String::new();
                    from.read_line(&mut line).unwrap();
                    if let Some(n) = line.to_lowercase().strip_prefix("content-length:") { size = n.trim().parse().unwrap() }
                    if line.trim().is_empty() { break }
                }
                let mut body = vec![0; size];
                from.read_exact(&mut body).unwrap();
                keeps.lock().unwrap().push(format!("{method} {path}"));
                let (status, body) = answer(&method, &path, serde_json::from_slice(&body).unwrap_or_default());
                let body = body.to_string();
                write!(from.get_mut(), "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{body}", body.len()).unwrap();
            }
        });
    });
    (address, said)
}

fn note(id: &str, text: &str) -> Note {
    Note { id: id.into(), kind: "annotation".into(), cfi: "epubcfi(/6/4!/4)".into(), text: Some(text.into()), created_at: 1_700_000_000_000, ..Note::default() }
}

fn dir() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("readest-tracked-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn neodb_gets_a_book_and_its_notes() {
    let there: Arc<Mutex<Vec<(String, String)>>> = Arc::default();
    let has = there.clone();
    let (server, said) = site(move |method, path, body| {
        let mut has = has.lock().unwrap();
        match (method, path) {
            ("GET", p) if p.starts_with("/api/catalog/search") => (200, json!({ "data": [{ "uuid": "x", "category": "book", "title": "Other" }, { "uuid": "u1", "category": "book", "title": "The Book!", "author": ["Ann B. Cee"] }] })),
            ("GET", "/api/me/preference") => (200, json!({ "default_visibility": 2 })),
            ("GET", "/api/me/shelf/item/u1") => (404, json!({})),
            ("GET", "/api/me/note/item/u1/?page=1") => (200, json!({ "pages": 1, "data": has.iter().map(|n| json!({ "uuid": n.0, "content": n.1 })).collect::<Vec<_>>() })),
            ("POST", "/api/me/note/item/u1/") => {
                assert_eq!(body["visibility"], 2);
                let id = format!("n{}", uuid::Uuid::new_v4());
                has.push((id.clone(), body["content"].as_str().unwrap().into()));
                (200, json!({ "uuid": id }))
            }
            ("DELETE", p) => {
                has.retain(|n| !p.ends_with(&n.0));
                (200, json!({}))
            }
            ("POST", _) => (200, json!({})),
            other => panic!("{other:?}"),
        }
    });
    let account = Account { server, access_token: "t".into(), ..Account::default() };
    let book = Book { hash: "h".into(), title: "The Book".into(), author: "Ann B Cee".into(), ..Book::default() };
    let dir = dir();
    let job = |notes: &[Note], link: Option<Value>, notes_too: bool| {
        let job = Job { account: &account, book: &book, notes, progress: Some((25., 200.)), link, dir: &dir, chapter: &|_| None };
        if notes_too { Tracker::NeoDb.notes(&job).unwrap() } else { Tracker::NeoDb.progress(&job).unwrap() }
    };
    let link = job(&[], None, false).link.unwrap();
    assert_eq!((&link["uuid"], said.lock().unwrap().contains(&"POST /api/me/shelf/item/u1/progress".to_owned())), (&json!("u1"), true));
    let mut one = note("a", "Two\nlines");
    let done = job(&[one.clone(), note("b", "Else")], Some(link), true);
    assert_eq!((done.says.as_str(), there.lock().unwrap()[0].1.as_str()), ("NeoDB synced: 2 new, 0 updated, 0 deleted", "> Two\n> lines"));
    one.note = "Mine".into();
    let gone = Note { deleted_at: Some(1), ..note("b", "Else") };
    let done = job(&[one.clone(), gone.clone()], done.link, true);
    assert_eq!((done.says.as_str(), there.lock().unwrap().len()), ("NeoDB synced: 0 new, 1 updated, 1 deleted", 1));
    // Another device knows of no notes yet: it finds that they are there.
    let other = json!({ "server": account.server, "uuid": "u1", "title": "" });
    assert_eq!(job(&[one, gone], Some(other), true).says, "No new NeoDB note changes to sync.");
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn notion_has_a_page_for_a_book() {
    let page: Arc<Mutex<Vec<Value>>> = Arc::default();
    let has = page.clone();
    let (server, _) = site(move |method, path, body| {
        let mut has = has.lock().unwrap();
        let mut add = |all: &Value| {
            let new: Vec<Value> = all.as_array().unwrap().iter().map(|b| {
                let mut b = b.clone();
                b["id"] = uuid::Uuid::new_v4().to_string().into();
                b
            }).collect();
            has.extend(new.clone());
            new
        };
        match (method, path.split('?').next().unwrap()) {
            ("POST", "/data_sources/d/query") => (200, json!({ "results": if has.is_empty() { json!([]) } else { json!([{ "id": "p" }]) } })),
            ("POST", "/pages") => {
                add(&body["children"]);
                (200, json!({ "id": "p" }))
            }
            ("GET", "/pages/p") => (200, json!({ "id": "p" })),
            ("GET", "/blocks/p/children") => (200, json!({ "results": *has })),
            ("PATCH", "/blocks/p/children") => (200, json!({ "results": add(&body["children"]) })),
            ("DELETE", p) => {
                has.retain(|b| !p.ends_with(b["id"].as_str().unwrap()));
                (200, json!({}))
            }
            other => panic!("{other:?}"),
        }
    });
    let account = Account { server, access_token: "t".into(), database_id: "d".into(), ..Account::default() };
    let book = Book { hash: "h".into(), title: "The Book".into(), ..Book::default() };
    let sync = |dir: &Path, notes: &[Note]| Tracker::Notion.notes(&Job { account: &account, book: &book, notes, progress: None, link: None, dir, chapter: &|_| Some("One".into()) }).unwrap().says;
    let (here, there) = (dir(), dir());
    let (none, some) = ("No new Notion note changes to sync.", "Notes synced to Notion");
    let mut notes = vec![note("a", "First"), note("b", "Second")];
    assert_eq!((sync(&here, &notes), page.lock().unwrap().len()), (some.into(), 9));
    assert_eq!(sync(&here, &notes), none);
    // Another device finds what is there, and changes only what is other.
    assert_eq!((sync(&there, &notes), page.lock().unwrap().len()), (none.into(), 9));
    notes[0].note = "Mine".into();
    notes[1].deleted_at = Some(1);
    assert_eq!((sync(&there, &notes), page.lock().unwrap().len()), (some.into(), 6));
    std::fs::remove_dir_all(here).unwrap();
    std::fs::remove_dir_all(there).unwrap();
}
