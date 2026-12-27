//! BookOrbit's own books: its audiobooks played from there with one place on both sides, its library on this shelf, and a
//! book's own recording found by itself (Readest's services/bookorbit). They are asked for as Audiobookshelf's are, signed in
//! with the password or a key.

use super::{Account, orbit};
use crate::{
    Result,
    abs::{self, Client, Server, Tape},
    audiobook::player::Track,
    epub,
    flow::{self, What},
    library::{Book, Shared, lock, now, save_cover},
    shared::md5,
    speech::paired::{self, Chapter, Paired, Sound, Source},
    web::encoded,
};
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, fs, sync::{Arc, Mutex, atomic::{AtomicU64, Ordering}}, thread};

/// What the format of an audiobook there is called.
pub const AUDIO: &str = "BOOKORBIT";
/// What the log calls it.
const FLOW: &str = "bookorbit";
const ID: &str = "bookOrbitBook";
const SOURCE: &str = "bookOrbitSource";
const HASH: &str = "bookOrbitFileHash";
const HEARD: &str = "bookOrbitHasAudiobook";
const SOUNDS: [&str; 6] = ["m4b", "mp3", "m4a", "opus", "ogg", "flac"];
const BOOKS: [&str; 8] = ["epub", "pdf", "mobi", "azw3", "azw", "cbz", "fb2", "txt"];

fn text<'a>(a: &'a Account, key: &str) -> &'a str {
    a.rest.get(key).and_then(Value::as_str).unwrap_or_default()
}

/// Its books can be asked for: that needs more than the hash of a password.
pub fn is_open(a: &Account) -> bool {
    !a.server_url.is_empty() && !(a.password.is_empty() && text(a, "apiKey").is_empty())
}

pub fn syncs(a: &Account) -> bool {
    a.enabled && is_open(a) && a.rest.get("syncLibrary") == Some(&true.into())
}

/// Those that are on the shelf; all without it.
pub fn picked(a: &Account) -> Option<Vec<u64>> {
    Some(a.rest.get("libraryIds")?.as_array()?.iter().filter_map(Value::as_u64).collect())
}

pub fn client(a: &Account) -> Result<Client> {
    if !is_open(a) {
        return Err("BookOrbit server not found".into());
    }
    let some = |s: &str| Some(s.to_owned()).filter(|s| !s.is_empty());
    let rest = [("customHeaders".to_owned(), json!(a.custom_headers))].into_iter().collect();
    Ok(Client::new(Server {
        id: abs::ORBIT.into(), url: a.server_url.clone(), username: some(&a.username), password: some(&a.password), access_token: some(text(a, "apiKey")), allow_self_signed_cert: a.allow_self_signed_cert, rest, ..Server::default()
    }, None))
}

fn of(library: &Shared) -> Result<Arc<Client>> {
    client(&lock(library).settings().bookorbit).map(Arc::new)
}

/// The number that an audiobook of a catalog has on the reader's own server, if it is from there.
pub fn number(a: &Account, hrefs: &[String]) -> Option<u64> {
    let own = url::Url::parse(&a.server_url).ok().filter(|_| is_open(a))?;
    let one = |href: &String| {
        let at = url::Url::parse(href).ok().filter(|u| u.origin() == own.origin())?;
        let (_, rest) = at.path().split_once("/api/v1/opds/")?;
        rest.strip_suffix("/download")?.parse::<u64>().ok()
    };
    let first = one(hrefs.first()?)?;
    hrefs.iter().all(|h| one(h) == Some(first)).then_some(first)
}

/// An audiobook of a catalog is played by what its own server says of it, where that is known.
pub fn own(a: &Account, book: Book, hrefs: &[String]) -> Book {
    let Some(n) = number(a, hrefs) else { return book };
    let metadata = json!({ "title": book.title, "author": book.author, ID: n });
    Book { hash: md5(&format!("bookorbit://{n}")), format: AUDIO.into(), metadata: Some(metadata), ..book }
}

fn manifest(client: &Client, id: u64) -> Result<Value> {
    let all = client.ask("GET", &format!("/api/v1/audiobooks/{id}/manifest"), None)?;
    if all["schema"] != "bookorbit.audiobook-manifest" || all["schemaVersion"] != 2 || !all["assets"].is_array() || !all["chapters"].is_array() {
        return Err(format!("unsupported BookOrbit manifest: {} v{}", all["schema"], all["schemaVersion"]));
    }
    Ok(all)
}

fn in_order(all: &Value) -> Vec<&Value> {
    let mut all: Vec<&Value> = all.as_array().into_iter().flatten().collect();
    all.sort_by_key(|a| a["sequence"].as_i64());
    all
}

fn seconds(ms: &Value) -> f64 {
    ms.as_f64().unwrap_or(0.0) / 1000.0
}

/// Its files, where each is, and what each is called.
fn tracks(all: &Value) -> (Vec<Track>, Vec<String>, Vec<String>) {
    let (mut tracks, mut paths, mut ids, mut start) = (Vec::new(), Vec::new(), Vec::new(), 0.0);
    for a in in_order(&all["assets"]) {
        let (id, duration) = (a["assetId"].as_str().unwrap_or_default(), seconds(&a["durationMs"]));
        tracks.push(Track { start, duration, ending: a["format"].as_str().unwrap_or_default().to_lowercase() });
        paths.push(format!("/api/v1/audiobooks/{}/assets/{}/content", all["book"]["id"], encoded(id)));
        ids.push(id.to_owned());
        start += duration;
    }
    (tracks, paths, ids)
}

/// Opens an audiobook that is there.
pub fn open(library: &Shared, book: &Book) -> Result<Tape> {
    let id = book.meta(ID).and_then(Value::as_u64).ok_or("BookOrbit server not found")?;
    let client = of(library)?;
    let all = manifest(&client, id)?;
    let (tracks, paths, ids) = tracks(&all);
    if tracks.is_empty() {
        return Err("There is nothing to play".into());
    }
    let duration = tracks.iter().map(|t| t.duration).sum();
    let place = format!("/api/v1/audiobooks/{id}/playback-state");
    let state = client.ask("GET", &place, None).unwrap_or_default();
    let theirs = ids.iter().position(|i| Some(&**i) == state["assetId"].as_str()).map_or(0.0, |i| tracks[i].start + seconds(&state["positionMs"]));
    let at = if theirs > 0.0 { theirs } else { book.progress.map_or(0.0, |p| p.0) };
    lock(library).update(&book.hash, |b| b.duration = Some(duration));
    let words = |v: &Value, or: &str| v.as_str().filter(|t| !t.is_empty()).unwrap_or(or).to_owned();
    let authors: Vec<&str> = all["book"]["authors"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let chapters = in_order(&all["chapters"]).into_iter().map(|c| crate::audiobook::Chapter { title: words(&c["title"], ""), start: seconds(&c["startMs"]), end: seconds(&c["endMs"]) }).collect();
    // One is sent at a time, and of those that wait only the last.
    let (revision, last) = (Arc::new(Mutex::new(state["revision"].as_u64().unwrap_or(0))), Arc::new(AtomicU64::new(0)));
    let title = book.title.clone();
    let (sends, pieces, of) = (client.clone(), tracks.clone(), all["revision"].clone());
    let teller: abs::Teller = Box::new(move |at, _, _| {
        let i = pieces.iter().rposition(|t| t.start <= at.max(0.0)).unwrap_or(0);
        let within = (at.max(0.0) - pieces[i].start).min(pieces[i].duration);
        let mut said = json!({ "assetId": ids[i], "positionMs": (within * 1000.0).round() as u64, "capturedAt": jiff::Timestamp::now().to_string(), "operationId": uuid::Uuid::new_v4().to_string(), "manifestRevision": of });
        let mine = last.fetch_add(1, Ordering::Relaxed) + 1;
        let title = title.clone();
        let (client, revision, last, place) = (sends.clone(), revision.clone(), last.clone(), place.clone());
        thread::spawn(move || {
            let mut revision = revision.lock().unwrap_or_else(|e| e.into_inner());
            if last.load(Ordering::Relaxed) != mine {
                return;
            }
            said["baseRevision"] = (*revision).into();
            let done = client.ask("PUT", &place, Some(&said));
            flow::told(FLOW, false, What::Progress, Some(&title), &done);
            *revision = match done {
                Ok(done) => done["revision"].as_u64().unwrap_or(*revision + 1),
                Err(e) => {
                    eprintln!("BookOrbit: {e}");
                    client.ask("GET", &place, None).ok().and_then(|s| s["revision"].as_u64()).unwrap_or(*revision)
                }
            };
        });
    });
    Ok(Tape { title: words(&all["book"]["title"], &book.title), author: words(&authors.join(" & ").into(), &book.author), tracks, paths, here: false, chapters, duration, at, teller, client })
}

/// Pages that a recording leaves out.
fn is_matter(id: &str) -> bool {
    const MATTER: [&str; 18] = ["titlepage", "title-page", "halftitle", "half-title", "cover", "imprint", "colophon", "uncopyright", "copyright", "dedication", "epigraph", "acknowledgements", "acknowledgments", "toc", "contents", "fmatter", "caution", "ad"];
    let name = id.split('#').next().unwrap_or_default().rsplit('/').next().unwrap_or_default().to_lowercase();
    let name = [".xhtml", ".html", ".xhtm", ".htm"].iter().find_map(|e| name.strip_suffix(e)).unwrap_or(&name);
    let name = name.strip_prefix("p-").unwrap_or(name);
    let bare = name.rsplit_once('-').filter(|n| !n.1.is_empty() && n.1.bytes().all(|b| b.is_ascii_digit())).map_or(name, |n| n.0);
    MATTER.contains(&bare)
}

/// The book's chapters, where there are as many as the recording has.
fn aligned(ids: &[String], audio: usize) -> &[String] {
    if audio == 0 || ids.len() < audio {
        return &[];
    }
    if ids.len() == audio {
        return ids;
    }
    let from = ids.iter().position(|i| !is_matter(i)).unwrap_or(ids.len());
    let to = ids.iter().rposition(|i| !is_matter(i)).map_or(from, |i| i + 1);
    if to - from == audio { &ids[from..to] } else { &[] }
}

fn pairing(all: &Value, ids: &[String]) -> Paired {
    let (tracks, paths, _) = tracks(all);
    let duration = tracks.iter().map(|t| t.duration).sum();
    let title = all["book"]["title"].as_str().unwrap_or_default().to_owned();
    let words = |v: &Value| v.as_str().map_or(v.to_string(), str::to_owned);
    let chapters: Vec<Chapter> = in_order(&all["chapters"]).into_iter().map(|c| Chapter { id: words(&c["id"]), file_id: "bookorbit".into(), label: c["title"].as_str().unwrap_or_default().into(), start: seconds(&c["startMs"]), end: seconds(&c["endMs"]) }).collect();
    let audio: Vec<String> = chapters.iter().map(|c| c.id.clone()).collect();
    let ids = aligned(ids, audio.len());
    Paired {
        version: 1, title: Some(title.clone()), narrator: all["book"]["narrators"][0].as_str().map(str::to_owned),
        files: vec![Sound { id: "bookorbit".into(), name: title, path: format!("bookorbit://{}", all["book"]["id"]), duration }],
        mappings: ids.first().map(|first| paired::sequential(ids, &audio, (first, &audio[0]))).unwrap_or_default(), chapters, created_at: now(),
        source: Some(Source {
            kind: abs::ORBIT.into(), rest: [("bookId".to_owned(), all["book"]["id"].clone())].into_iter().collect(),
            tracks: tracks.iter().zip(paths).enumerate().map(|(i, (t, p))| json!({ "index": i, "startOffset": t.start, "duration": t.duration, "contentUrl": p })).collect(), ..Source::default()
        }),
    }
}

/// The server knew how long all of it is.
fn is_whole(p: &Paired) -> bool {
    p.files.iter().all(|f| f.duration > 0.0) && p.source.as_ref().is_some_and(|s| !s.tracks.is_empty() && s.tracks.iter().all(|t| t["duration"].as_f64().is_some_and(|d| d > 0.0)))
}

/// Pairs a book with its own recording there. What the reader chose stays. `mends`: only one that the server couldn't give whole.
pub fn pair(library: &Shared, hash: &str, id: u64, mends: bool) -> Result<bool> {
    let old = paired::of(library, hash);
    let of_there = |p: &Paired| p.source.as_ref().is_some_and(|s| s.kind == abs::ORBIT);
    if old.as_ref().is_some_and(|o| !of_there(o)) || mends && old.as_ref().is_none_or(is_whole) {
        return Ok(false);
    }
    let path = { let l = lock(library); l.book(hash).map(|b| l.book_path(b)).ok_or("The book is gone")? };
    let book = epub::Book::open(&path)?;
    let spine: Vec<String> = book.spine.iter().map(|s| s.path.clone()).collect();
    let ids = |toc: &[epub::TocItem]| paired::text_chapters(toc, &spine).into_iter().map(|c| c.id).collect::<Vec<_>>();
    let (top, all) = (ids(&book.toc.iter().filter(|t| t.depth == 0).cloned().collect::<Vec<_>>()), ids(&book.toc));
    let maps = |p: &[paired::Pair]| p.iter().any(|m| all.contains(&m.ebook_chapter_id));
    if top.is_empty() || old.as_ref().is_some_and(|o| is_whole(o) && maps(&o.mappings)) {
        return Ok(false);
    }
    let client = of(library)?;
    let mut new = pairing(&manifest(&client, id)?, &top);
    if new.chapters.is_empty() || mends && !is_whole(&new) {
        return Ok(false);
    }
    let whole = is_whole(&new);
    if let Some(old) = &old {
        if !whole {
            return Ok(false);
        }
        let kept: Vec<_> = old.mappings.iter().filter(|m| new.chapters.iter().any(|c| c.id == m.audio_chapter_id)).cloned().collect();
        if maps(&kept) || new.mappings.is_empty() {
            new.mappings = kept;
        }
    } else if !whole {
        new.mappings.clear();
    }
    put(library, hash, &new, old.is_none())?;
    Ok(true)
}

/// Not as news for other devices, which find it themselves.
fn put(library: &Shared, hash: &str, p: &Paired, speaks: bool) -> Result<()> {
    let open = lock(library).open_book(hash)?;
    {
        let mut config = open.config();
        config.rest.insert(paired::KEY.into(), serde_json::to_value(p).map_err(|e| e.to_string())?);
        if speaks {
            config.rest.entry("viewSettings").or_insert_with(|| json!({}))["ttsUseNarration"] = true.into();
        }
    }
    open.save()
}

/// Which book there, and which file of it, a book of the shelf is.
fn source(book: &Book) -> Option<(u64, u64)> {
    let (id, file) = book.meta(SOURCE)?.as_str()?.strip_prefix("bookorbit:ebook:")?.split_once(':')?;
    Some((id.parse().ok()?, file.parse().ok()?))
}

/// It is on the shelf as it is in BookOrbit's library, whose copy it is.
pub fn is_theirs(book: &Book) -> bool {
    source(book).is_some()
}

/// Nothing but BookOrbit has it.
fn only_theirs(b: &Book) -> bool {
    b.downloaded_at.is_none() && b.uploaded_at.is_none() && b.synced == 0
}

pub fn libraries(client: &Client) -> Result<Vec<(u64, String)>> {
    let all = client.ask("GET", "/api/v1/libraries", None)?;
    let all = [&all, &all["items"], &all["libraries"]].into_iter().find_map(Value::as_array).ok_or("Unexpected response shape from BookOrbit /api/v1/libraries")?;
    Ok(all.iter().filter_map(|l| Some((l["id"].as_u64().filter(|n| *n > 0)?, l["name"].as_str()?.to_owned()))).collect())
}

fn books(client: &Client, library: u64) -> Result<Vec<Value>> {
    let (mut seen, mut all) = (HashSet::new(), Vec::new());
    for page in 0..500 {
        let got = client.ask("POST", &format!("/api/v1/libraries/{library}/books"), Some(&json!({ "pagination": { "page": page, "size": 100 } })))?;
        let items = got["items"].as_array().ok_or_else(|| format!("Unexpected response from BookOrbit /api/v1/libraries/{library}/books"))?;
        let (was, total) = (all.len(), got["total"].as_u64());
        all.extend(items.iter().filter(|b| b["id"].as_u64().is_some_and(|id| seen.insert(id))).cloned());
        match total {
            Some(n) if all.len() as u64 >= n => return Ok(all),
            None if items.len() < got["size"].as_u64().filter(|s| *s > 0).unwrap_or(100).min(100) as usize => return Ok(all),
            _ if all.len() == was => break,
            _ => {}
        }
    }
    // A part of it would take the others from the shelf.
    Err(format!("BookOrbit library {library} didn't come whole"))
}

/// The file of a book there that is read.
fn file(card: &Value) -> Option<(&Value, String)> {
    let all: Vec<(&Value, String)> = card["files"].as_array()?.iter().filter(|f| f["id"].as_u64().is_some_and(|n| n > 0)).filter_map(|f| {
        let format = f["format"].as_str()?.trim().to_lowercase();
        BOOKS.contains(&&*format).then(|| (f, format.to_uppercase()))
    }).collect();
    all.iter().find(|f| f.0["role"] == "primary").or(all.first()).cloned()
}

/// What of the shelf is new or others, what is gone, and which took the place of which.
#[allow(clippy::type_complexity)]
fn compared(cards: &[Value], hashes: &HashMap<u64, String>, shelf: &[Arc<Book>]) -> (Vec<Book>, Vec<String>, Vec<(String, String)>) {
    let words = |v: &Value| v.as_str().map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
    let list = |all: &[&Value]| {
        let mut out: Vec<String> = Vec::new();
        all.iter().flat_map(|v| v.as_array().into_iter().flatten()).filter_map(words).for_each(|t| if !out.contains(&t) { out.push(t) });
        Some(out).filter(|o| !o.is_empty())
    };
    let strip = |b: &Book| {
        let mut new = b.clone();
        if let Some(m) = new.metadata.as_mut().and_then(Value::as_object_mut) {
            [SOURCE, HASH, HEARD].iter().for_each(|k| drop(m.remove(*k)));
        }
        new.touch();
        new
    };
    let mut by_id: HashMap<u64, &Book> = HashMap::new();
    for b in shelf {
        if let Some((id, _)) = source(b) && by_id.get(&id).is_none_or(|o| o.deleted_at.is_some()) {
            by_id.insert(id, b);
        }
    }
    let by_hash: HashMap<&str, &Book> = shelf.iter().filter(|b| b.deleted_at.is_none()).map(|b| (&*b.hash, &**b)).collect();
    let (mut new, mut gone, mut swaps) = (Vec::new(), Vec::new(), Vec::new());
    let (mut seen, mut claimed, mut matched, mut replaced) = (HashSet::new(), HashSet::new(), HashSet::new(), Vec::new());
    for card in cards {
        let (Some(id), Some((f, format))) = (card["id"].as_u64(), file(card)) else { continue };
        seen.insert(id);
        let file_id = f["id"].as_u64().unwrap_or(0);
        let from = format!("bookorbit:ebook:{id}:{file_id}");
        let file_hash = words(&f["fileHash"]).or(hashes.get(&file_id).cloned());
        let hash = file_hash.clone().unwrap_or_else(|| md5(&from));
        let same = by_id.get(&id).copied();
        let other = same.filter(|b| b.hash != hash && (only_theirs(b) || source(b).is_some_and(|s| s.1 != file_id)));
        replaced.extend(other.filter(|b| b.deleted_at.is_none()));
        if !claimed.insert(hash.clone()) {
            continue;
        }
        let old = if other.is_some() { None } else { same }.or(by_hash.get(&*hash).copied());
        let mut b = old.cloned().unwrap_or_else(|| Book { hash, created_at: now(), updated_at: now(), ..Book::default() });
        matched.insert(b.hash.clone());
        let keeps = b.metadata_updated_at.is_some();
        if b.downloaded_at.is_none() {
            b.format = format;
        }
        let mut meta = b.metadata.as_ref().and_then(Value::as_object).cloned().unwrap_or_default();
        let mut put = |key: &str, v: Value| if v.is_null() { drop(meta.remove(key)) } else { drop(meta.insert(key.into(), v)) };
        put(SOURCE, from.into());
        put(HASH, json!(file_hash));
        put(HEARD, if card["files"].as_array().into_iter().flatten().any(|f| ["content", "primary"].contains(&f["role"].as_str().unwrap_or_default()) && f["format"].as_str().is_some_and(|k| SOUNDS.contains(&&*k.trim().to_lowercase()))) { true.into() } else { Value::Null });
        if !keeps {
            b.title = words(&card["title"]).unwrap_or("Untitled".into());
            b.author = list(&[&card["authors"]]).unwrap_or_default().join(", ");
            b.tags = list(&[&card["tags"]]);
            put("series", json!(words(&card["seriesName"])));
            put("seriesIndex", json!(card["seriesIndex"].as_f64().or_else(|| card["seriesIndex"].as_str()?.trim().parse().ok())));
            put("subject", json!(list(&[&card["genres"], &card["tags"]])));
            if let Some(language) = words(&card["language"]) {
                put("language", language.into());
            }
        }
        b.metadata = Some(Value::Object(meta));
        b.source_title = b.source_title.or(Some(old.map_or(&b.title, |o| &o.title).clone()));
        b.progress = b.progress.or(card["readingProgress"].as_f64().filter(|p| *p > 0.0).map(|p| (p.min(100.0).round(), 100.0)));
        b.reading_status = b.reading_status.or(card["readStatus"]["status"].as_str().map(|s| match s { "reading" | "rereading" => "reading", "read" | "skimmed" => "finished", "abandoned" => "abandoned", _ => "unread" }.to_owned()));
        b.deleted_at = None;
        if let Some(o) = other.filter(|o| o.deleted_at.is_none()) {
            swaps.push((o.hash.clone(), b.hash.clone()));
        }
        if old != Some(&b) {
            if old.is_some() { b.touch() }
            new.push(b);
        }
    }
    let left = by_id.iter().filter(|(id, b)| !seen.contains(id) && b.deleted_at.is_none()).map(|(_, b)| *b);
    for b in replaced.into_iter().chain(left).filter(|b| !matched.contains(&b.hash)) {
        if only_theirs(b) { gone.push(b.hash.clone()) } else { new.push(strip(b)) }
    }
    swaps.retain(|(from, to)| !matched.contains(from) && from != to);
    (new, gone, swaps)
}

/// Has the shelf show the books of the chosen libraries.
pub fn sync(library: &Shared) -> Result<()> {
    let done = synced(library);
    flow::log(FLOW, true, What::Books, None, done.clone().map(|()| 0));
    done
}

fn synced(library: &Shared) -> Result<()> {
    let a = lock(library).settings().bookorbit.clone();
    if !syncs(&a) {
        return Ok(());
    }
    let (client, picked) = (client(&a)?, picked(&a));
    let mut cards = Vec::new();
    for (id, _) in libraries(&client)?.into_iter().filter(|l| picked.as_ref().is_none_or(|p| p.contains(&l.0))) {
        cards.extend(books(&client, id)?);
    }
    let shelf = lock(library).rows().to_vec();
    let mut hashes: HashMap<u64, String> = shelf.iter().filter_map(|b| Some((source(b)?.1, b.meta(HASH)?.as_str()?.to_owned()))).collect();
    if cards.iter().filter_map(file).any(|(f, _)| f["fileHash"].as_str().is_none_or(str::is_empty) && !f["id"].as_u64().is_some_and(|id| hashes.contains_key(&id))) {
        hashes.extend(orbit::hashes(&a)?);
    }
    // The covers first, so that no book comes without its own.
    let mut covers = HashMap::new();
    for b in compared(&cards, &hashes, &shelf).0 {
        let Some((id, _)) = source(&b).filter(|_| !lock(library).cover_path(&b.hash).exists()) else { continue };
        let Some(cover) = client.picture(&format!("/api/v1/books/{id}/cover")) else { continue };
        let dir = lock(library).book_dir(&b.hash);
        if fs::create_dir_all(&dir).is_ok() && let Some(id) = save_cover(&dir, &cover) {
            covers.insert(b.hash, id);
        }
    }
    let swaps = {
        let mut all = lock(library);
        // It may have been turned off meanwhile.
        if !syncs(&all.settings().bookorbit) {
            return Ok(());
        }
        let (new, gone, swaps) = compared(&cards, &hashes, all.rows());
        all.put_streamed(new.into_iter().map(|b| Book { cover_hash: covers.get(&b.hash).cloned().or(b.cover_hash.clone()), ..b }).collect(), &gone);
        all.set(|s| drop(s.bookorbit.rest.insert("lastLibrarySyncAt".into(), now().into())));
        swaps
    };
    for (from, to) in swaps {
        if let Some(p) = paired::of(library, &from).filter(|p| p.source.as_ref().is_some_and(|s| s.kind == abs::ORBIT) && is_whole(p)) && paired::of(library, &to).is_none_or(|p| !is_whole(&p) && p.source.is_some()) {
            put(library, &to, &p, true)?;
        }
    }
    let shelf = lock(library).rows().to_vec();
    for b in shelf.iter().filter(|b| b.deleted_at.is_none() && b.downloaded_at.is_some() && b.meta(HEARD).is_some()) {
        if let Some((id, _)) = source(b) && let Err(e) = pair(library, &b.hash, id, true) {
            eprintln!("BookOrbit: {e}");
        }
    }
    Ok(())
}

/// Gets such a book here, and its recording with it.
pub fn download(library: &Shared, book: &Book, told: &mut dyn FnMut(f32) -> bool) -> Result<()> {
    let done = downloaded(library, book, told);
    flow::told(FLOW, true, What::Books, Some(&book.title), &done);
    done
}

fn downloaded(library: &Shared, book: &Book, told: &mut dyn FnMut(f32) -> bool) -> Result<()> {
    let (id, file) = source(book).ok_or("BookOrbit server not found")?;
    let (dir, to) = { let l = lock(library); (l.book_dir(&book.hash), l.book_path(book)) };
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    // It doesn't say beforehand how long it is.
    of(library)?.fetch(&format!("/api/v1/books/files/{file}/download"), &to, &mut |_| told(0.5))?;
    lock(library).update(&book.hash, |b| {
        b.downloaded_at = Some(now());
        b.touch();
    });
    if book.format == "EPUB" && book.meta(HEARD).is_some() && let Err(e) = pair(library, &book.hash, id, false) {
        eprintln!("BookOrbit: {e}");
    }
    Ok(())
}

/// Its library is no longer wanted here: what only it has goes, the rest stays as the reader's own.
pub fn forget(library: &Shared) {
    let mut all = lock(library);
    let (new, gone, _) = compared(&[], &HashMap::new(), all.rows());
    all.put_streamed(new, &gone);
}

#[cfg(test)]
#[path = "books_tests.rs"]
mod tests;
