use super::*;
use crate::{homes::Account, library::Library, trackers::tests::site};

fn account(server: &str) -> Account {
    Account { enabled: true, server_url: server.into(), username: "me".into(), password: "p".into(), userkey: "k".into(), rest: json!({ "syncLibrary": true }).as_object().unwrap().clone(), ..Account::default() }
}

fn wait(until: impl Fn() -> bool) {
    (0..200).any(|_| until() || { thread::sleep(std::time::Duration::from_millis(10)); false }).then_some(()).expect("it never came");
}

#[test]
fn an_audiobook_goes_on_where_the_server_has_it() {
    let sent: Arc<Mutex<Vec<Value>>> = Arc::default();
    let has = sent.clone();
    let (server, said) = site(move |method, path, body| match (method, path) {
        (_, "/api/v1/auth/login") => (200, json!({ "accessToken": "t" })),
        (_, "/api/v1/audiobooks/7/manifest") => (200, json!({
            "schema": "bookorbit.audiobook-manifest", "schemaVersion": 2, "revision": "r", "book": { "id": 7, "title": "Hills", "authors": ["Ann", "Bo"], "narrators": ["Cy"] },
            "assets": [{ "assetId": "b", "sequence": 2, "format": "MP3", "durationMs": 50_000 }, { "assetId": "a", "sequence": 1, "format": "mp3", "durationMs": 100_000 }],
            "chapters": [{ "id": "c1", "title": "One", "sequence": 1, "startMs": 0, "endMs": 100_000 }, { "id": "c2", "title": "Two", "sequence": 2, "startMs": 100_000, "endMs": 150_000 }],
        })),
        ("GET", "/api/v1/audiobooks/7/playback-state") => (200, json!({ "assetId": "b", "positionMs": 5000, "revision": 3 })),
        ("PUT", _) => { has.lock().unwrap().push(body); (200, json!({ "revision": 4 })) }
        _ => (404, json!({})),
    });
    let a = account(&server);
    let hrefs = [format!("{server}/api/v1/opds/7/download?fileId=1"), format!("{server}/api/v1/opds/7/download?fileId=2")];
    assert_eq!((number(&a, &hrefs), number(&a, &["https://other.example/api/v1/opds/7/download".into()])), (Some(7), None));
    let book = own(&a, Book { hash: "x".into(), format: "OPDSAUDIO".into(), title: "Hills".into(), ..Book::default() }, &hrefs);
    assert!(book.is_audiobook() && book.has_no_file() && book.can_open() && !book.is_streamed());

    let dir = std::env::temp_dir().join(format!("readest-orbit-{}", uuid::Uuid::new_v4()));
    let library = Library::open(dir.clone()).unwrap().shared();
    lock(&library).set(|s| s.bookorbit = a);
    lock(&library).add(book.clone());
    let mut tape = open(&library, &book).unwrap();
    assert_eq!((tape.at, tape.duration, &*tape.author, &*tape.paths[1], tape.chapters.len()), (105.0, 150.0, "Ann & Bo", "/api/v1/audiobooks/7/assets/b/content", 2));
    (tape.teller)(99.5, false, false);
    wait(|| sent.lock().unwrap().len() == 1);
    let one = sent.lock().unwrap()[0].clone();
    assert_eq!((&one["assetId"], &one["positionMs"], &one["baseRevision"], &one["manifestRevision"]), (&json!("a"), &json!(99_500), &json!(3), &json!("r")));
    (tape.teller)(120.0, false, true);
    wait(|| sent.lock().unwrap().len() == 2);
    assert_eq!(sent.lock().unwrap()[1]["baseRevision"], 4);
    assert_eq!(said.lock().unwrap().iter().filter(|s| s.contains("/login")).count(), 0, "a site that asks for nothing is not signed in to");
    drop(library); // Wait for the library writer before removing its directory.
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn a_recording_is_paired_past_the_first_pages() {
    let ids: Vec<String> = ["cover.xhtml", "p-toc-001.xhtml", "one.xhtml", "two.xhtml", "copyright.html"].map(str::to_owned).into();
    assert_eq!(aligned(&ids, 2), &ids[2..4]);
    assert_eq!((aligned(&ids, 5).len(), aligned(&ids, 3).len(), aligned(&ids, 9).len()), (5, 0, 0));
}

#[test]
fn the_shelf_has_what_the_library_there_has() {
    let cards: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(vec![
        json!({ "id": 1, "title": "Hills", "authors": ["Ann"], "seriesIndex": "2", "seriesName": "S", "readStatus": { "status": "skimmed" }, "files": [{ "id": 10, "format": "m4b", "role": "content" }, { "id": 11, "format": "epub", "role": "primary" }] }),
        json!({ "id": 2, "title": "Only heard", "files": [{ "id": 20, "format": "mp3", "role": "content" }] }),
        json!({ "id": 3, "title": "Mine, too", "files": [{ "id": 30, "format": "pdf", "role": "content", "fileHash": "mine" }] }),
    ]));
    let has = cards.clone();
    let (server, _) = site(move |_, path, _| match path {
        "/api/v1/libraries" => (200, json!([{ "id": 5, "name": "Books" }])),
        "/api/v1/libraries/5/books" => { let all = has.lock().unwrap().clone(); (200, json!({ "total": all.len(), "items": all })) }
        "/api/v1/koreader/plugin/catalog/manifest?size=200" => (200, json!({ "items": [{ "files": [{ "id": 11, "fileHash": "hills" }] }] })),
        _ => (404, json!({})),
    });
    let dir = std::env::temp_dir().join(format!("readest-orbit-{}", uuid::Uuid::new_v4()));
    let library = Library::open(dir.clone()).unwrap().shared();
    lock(&library).set(|s| s.bookorbit = account(&server));
    lock(&library).add(Book { hash: "mine".into(), format: "PDF".into(), title: "Mine".into(), downloaded_at: Some(1), ..Book::default() });
    sync(&library).unwrap();
    let get = |hash: &str| lock(&library).book(hash).cloned().unwrap();
    let hills = get("hills");
    assert_eq!((&*hills.title, &*hills.format, hills.reading_status.as_deref(), hills.meta("seriesIndex"), hills.meta(HEARD)), ("Hills", "EPUB", Some("finished"), Some(&json!(2.0)), Some(&json!(true))));
    assert!(is_theirs(&hills) && !hills.needs_push() && lock(&library).books().count() == 2);
    // Nothing is new: nothing changes.
    let was = lock(&library).rows().to_vec();
    sync(&library).unwrap();
    assert_eq!(lock(&library).rows(), was);
    // What is gone there goes here, but not what the reader has.
    cards.lock().unwrap().clear();
    sync(&library).unwrap();
    assert!(get("hills").deleted_at.is_some());
    let mine = get("mine");
    assert!(mine.deleted_at.is_none() && !is_theirs(&mine));
    drop(library); // still writing until then
    std::fs::remove_dir_all(dir).unwrap();
}
