use super::*;
use crate::{library::Library, trackers::tests::site};
use serde_json::json;
use std::{path::Path, sync::{Arc, Mutex}};

fn passing(home: Home, server: &str) -> Pass {
    let dir = std::env::temp_dir().join(format!("readest-home-{}", uuid::Uuid::new_v4()));
    let library = Library::open(dir).unwrap().shared();
    let file = Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sample-alice.epub"));
    let book = crate::library::copy_in(lock(&library).dir(), file).unwrap();
    lock(&library).add(book.clone());
    let open = lock(&library).open_book(&book.hash).unwrap();
    let account = Account { server_url: server.into(), username: "me".into(), password: "p".into(), userkey: "k".into(), sync_stats: false, ..Account::default() };
    Pass { home, account, library, open, book, chapters: vec![(0, "One".into())], colors: [("yellow".to_owned(), "#facc15".to_owned())].into() }
}

fn mark(cfi: &str, text: &str) -> Note {
    let mut n = Note::new("annotation", cfi.into(), text.into());
    (n.color, n.style) = (Some("yellow".into()), Some("highlight".into()));
    n
}

#[test]
fn grimmory_goes_both_ways() {
    let there: Arc<Mutex<Vec<Value>>> = Arc::default();
    let has = there.clone();
    let (server, _) = site(move |method, path, body| {
        let mut has = has.lock().unwrap();
        let id = path.rsplit('/').next().unwrap().parse::<i64>().unwrap_or(0);
        match (method, path) {
            (_, "/api/v1/auth/login") => (200, json!({ "accessToken": "t" })),
            ("GET", "/api/v1/annotations/book/7") => (200, json!(*has)),
            ("GET", _) => (200, json!([])),
            ("POST", "/api/v1/annotations") => {
                let mut new = body.clone();
                new["id"] = (has.len() + 1).into();
                has.push(new.clone());
                (200, new)
            }
            ("PUT", _) => {
                let one = has.iter_mut().find(|n| n["id"] == id).unwrap();
                body.as_object().unwrap().iter().for_each(|(k, v)| one[k] = v.clone());
                (200, one.clone())
            }
            ("DELETE", _) => {
                has.retain(|n| n["id"] != id);
                (200, json!({}))
            }
            other => panic!("{other:?}"),
        }
    });
    let pass = passing(Home::Grimmory, &server);
    std::fs::write(pass.file(), json!({ "account": format!("{server}|me"), "of": { "book": 7, "file": 3 }, "links": [] }).to_string()).unwrap();
    pass.open.config().booknotes = vec![mark("epubcfi(/6/8!/4/2)", "One"), mark("epubcfi(/6/8!/4/4)", "Two")];
    assert_eq!(pass.run().unwrap(), Went { sent: 2, ..Went::default() });
    let all = there.lock().unwrap().clone();
    assert_eq!((&all[0]["color"], &all[0]["chapterTitle"]), (&json!("#FACC15"), &json!("One")));
    assert_eq!(pass.run().unwrap(), Went::default());
    // Changed there, deleted there, and one that is new there.
    {
        let mut there = there.lock().unwrap();
        there[0]["note"] = "Theirs".into();
        there.remove(1);
        there.push(json!({ "id": 9, "cfi": "epubcfi(/6/8!/4/6)", "text": "Three", "color": "#facc15", "style": "strikethrough" }));
    }
    let went = pass.run().unwrap();
    assert_eq!((went.changed, went.came, went.sent), (true, 3, 0));
    let notes = pass.notes();
    assert_eq!((notes[0].note.as_str(), notes[1].deleted_at.is_some(), notes[2].style.as_deref(), notes[2].color.as_deref()), ("Theirs", true, Some("underline"), Some("yellow")));
    // Changed and deleted here.
    std::thread::sleep(std::time::Duration::from_millis(3));
    {
        let mut config = pass.open.config();
        (config.booknotes[0].note, config.booknotes[2].deleted_at) = ("Ours".into(), Some(now()));
        config.booknotes[0].touch();
        config.booknotes[2].touch();
    }
    assert_eq!(pass.run().unwrap().sent, 2);
    let all = there.lock().unwrap().clone();
    assert_eq!((all.len(), &all[0]["note"]), (1, &json!("Ours")));
    assert_eq!(pass.run().unwrap(), Went::default());
}

#[test]
fn bookorbit_is_told_as_koreader_tells_it() {
    let asked: Arc<Mutex<Vec<(String, Value)>>> = Arc::default();
    let had = asked.clone();
    let (server, _) = site(move |_, path, body| {
        had.lock().unwrap().push((path.to_owned(), body.clone()));
        let first = had.lock().unwrap().iter().filter(|a| a.0.ends_with("annotations/exchange")).count() == 1;
        (200, match path.strip_prefix("/api/v1/koreader/plugin/").unwrap() {
            "match-check" => json!({ "matches": [{ "hash": body["hashes"][0] }] }),
            "version" => json!({ "capabilities": ["annotationExchangeLongText"] }),
            "annotations/exchange" => {
                // It gives back what it was told, as one of another device's at the next paragraph.
                let mut new = body["books"][0]["changes"][0].clone();
                (new["serverId"], new["version"], new["text"]) = (5.into(), 1.into(), "Theirs".into());
                new["datetime"] = "2024-01-02 03:04:05".into();
                json!({ "unmatched": [], "results": [{ "hash": body["books"][0]["hash"], "more": false, "toApply": { "add": if first { json!([new]) } else { json!([]) }, "edit": [], "delete": [] } }] })
            }
            _ => json!({}),
        })
    });
    let pass = passing(Home::Orbit, &server);
    // Some words of a chapter.
    let book = crate::epub::Book::open(&lock(&pass.library).book_path(&pass.book)).unwrap();
    let doc = crate::section::parse(&book, 3).unwrap();
    let (node, text) = crate::dom::Dom(&doc).texts(doc.root_element().id).into_iter().find(|t| t.1.len() > 40 && t.1.is_ascii()).unwrap();
    let place = |offset| crate::cfi::Place { node, offset };
    let cfi = crate::cfi::range(&doc, &book.spine[3].cfi, place(5), place(20)).unwrap();
    pass.open.config().booknotes = vec![mark(&cfi, &text[5..20])];
    let went = pass.run().unwrap();
    assert_eq!((went.sent, went.came, went.unmatched), (1, 1, false));
    let notes = pass.notes();
    assert_eq!((notes.len(), notes[1].cfi == cfi, notes[1].text.as_deref(), notes[1].created_at), (2, true, Some("Theirs"), 1_704_164_645_000));
    let last = |what: &str| asked.lock().unwrap().iter().rfind(|a| a.0.ends_with(what)).unwrap().1.clone();
    assert!(last("exchange")["books"][0]["changes"][0]["pos0"].as_str().unwrap().starts_with("/body/DocFragment[4]/body/"));
    assert_eq!(last("exchange-ack")["books"][0]["applied"][0]["status"], "applied");
    // The next time it is known by when it was made there, and is told of since it is new here.
    pass.run().unwrap();
    let keys = last("exchange")["books"][0]["keys"].clone();
    assert_eq!((keys.as_array().unwrap().len(), &keys[1]["dt"]), (2, &json!("2024-01-02 03:04:05")));
}
