use super::*;
use crate::{library::Library, trackers::tests::site};

fn library(url: &str) -> Shared {
    let mut library = Library::open(std::env::temp_dir().join(format!("readest-abs-{}", uuid::Uuid::new_v4()))).unwrap();
    library.set(|s| s.abs_servers = vec![Server { id: "s".into(), name: "Home".into(), url: url.into(), username: Some("me".into()), password: Some("p".into()), ..Server::default() }]);
    library.shared()
}

#[test]
fn a_server_is_on_the_shelf_and_knows_what_is_heard() {
    let there: Arc<Mutex<(Vec<Value>, Value, bool)>> = Arc::new(Mutex::new((
        vec![
            json!({ "id": "a", "mediaType": "book", "media": { "numAudioFiles": 2, "duration": 100.4, "ebookFormat": "epub", "tags": ["x", " x "], "metadata": { "title": "Sound", "authorName": "Ann", "seriesName": "Hills #2", "genres": ["Fiction"] } } }),
            json!({ "id": "e", "mediaType": "book", "media": { "ebookFile": { "ebookFormat": "epub" }, "metadata": { "title": "Words", "authorName": "Bo" } } }),
            json!({ "id": "p", "mediaType": "podcast", "media": { "numEpisodes": 2, "metadata": { "title": "Talk", "author": "Cy" } } }),
        ],
        json!([{ "libraryItemId": "a", "currentTime": 40.2, "duration": 100.4, "lastUpdate": 5 }]), false)));
    let has = there.clone();
    let (server, said) = site(move |method, path, body| {
        let mut has = has.lock().unwrap();
        // The first token is an old one.
        if path == "/login" {
            has.2 = true;
            return (200, json!({ "user": { "accessToken": "t", "refreshToken": "r" }, "serverSettings": { "version": "2.30.0" } }));
        }
        if !has.2 {
            return (401, json!({}));
        }
        match (method, path.split('?').next().unwrap()) {
            (_, "/api/libraries") => (200, json!({ "libraries": [{ "id": "l", "name": "All", "mediaType": "book" }, { "id": "m", "name": "Songs", "mediaType": "music" }] })),
            (_, "/api/libraries/l/items") => (200, json!({ "total": has.0.len(), "results": has.0 })),
            (_, "/api/items/a") => (200, json!({ "id": "a", "media": { "duration": 100.4, "chapters": [{ "start": 60, "end": 100.4, "title": "Two" }, { "start": 0, "end": 60, "title": "One" }], "tracks": [
                { "startOffset": 60, "duration": 40.4, "contentUrl": "/api/items/a/file/2", "metadata": { "filename": "b.MP3" } }, { "startOffset": 0, "duration": 60, "contentUrl": "/api/items/a/file/1", "metadata": { "filename": "a.mp3" } }] } })),
            (_, "/api/items/p") => (200, json!({ "id": "p", "media": { "episodes": [{ "id": "1", "title": "Old", "publishedAt": 1, "duration": 10 }, { "id": "2", "title": "New", "publishedAt": 2, "audioTrack": { "duration": 20, "startOffset": 0, "contentUrl": "/f" } }] } })),
            (_, "/api/me") => (200, json!({ "mediaProgress": has.1 })),
            ("POST", "/api/items/a/play") => (200, json!({ "id": "session", "currentTime": 40.2 })),
            ("POST", "/api/session/session/sync" | "/api/session/session/close") => {
                has.1 = json!([{ "libraryItemId": "a", "currentTime": body["currentTime"], "duration": 100.4, "lastUpdate": now() }]);
                (200, json!({}))
            }
            _ => (404, json!({})),
        }
    });
    let library = library(&server);
    let first = lock(&library).settings().abs_servers[0].clone();
    sync(&library, &first).unwrap();
    assert_eq!(lock(&library).settings().abs_servers[0].access_token.as_deref(), Some("t"));
    let shelf = || lock(&library).books().cloned().collect::<Vec<_>>();
    let all = shelf();
    assert_eq!(all.iter().map(|b| (&*b.title, media(b), b.is_audiobook(), b.progress)).collect::<Vec<_>>(), [("Sound", "", true, Some((40.0, 100.0))), ("Sound", "ebook", false, None), ("Words", "ebook", false, None), ("Talk", "podcast", true, None)]);
    let sound = all[0].clone();
    assert_eq!((sound.tags.clone().unwrap(), sound.series(), episodes(&all[3])), (vec!["x".to_owned()], Some(("Hills".into(), Some("2".into()))), 2));
    // Nothing new: no row changes.
    sync(&library, &first).unwrap();
    assert_eq!(shelf(), all);

    let mut tape = open(&library, &sound, None).unwrap();
    assert_eq!((tape.at, tape.paths.clone(), tape.tracks[1].ending.clone(), tape.chapters[1].title.clone()), (40.2, vec!["/api/items/a/file/1".to_owned(), "/api/items/a/file/2".into()], "mp3".into(), "Two".into()));
    tape.teller.tell(70.0, false, true);
    for _ in 0..100 {
        if said.lock().unwrap().iter().any(|s| s.contains("/close")) { break }
        thread::sleep(std::time::Duration::from_millis(20));
    }
    assert_eq!(episodes_of(&library, &all[3]).unwrap().iter().map(|e| (&*e.title, e.duration)).collect::<Vec<_>>(), [("New", 20.0), ("Old", 10.0)]);

    // One is gone there.
    there.lock().unwrap().0.remove(1);
    sync(&library, &first).unwrap();
    assert_eq!(shelf().len(), 3);
    forget(&library, "s");
    assert!(shelf().is_empty());
}
