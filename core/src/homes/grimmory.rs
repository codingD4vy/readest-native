//! Grimmory: its web reader has the same places as Readest, so notes go as they are. It keeps nothing of what was deleted, so it
//! is remembered here which note is which there: one that is gone there was deleted there.

use super::{Account, Pass, Went, answer, send};
use crate::{
    Result,
    kosync::Progress,
    library::{Book, Note, Shared, load, lock, now, store},
    reader::NOTEBOOK,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, io::Read, sync::{LazyLock, Mutex}, time::{Duration, Instant}};

/// They last two hours. Shared, so that each pass doesn't sign in.
static TOKENS: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Mutex::default);
/// Books that weren't there, and when that was: they are looked for again after a while.
static MISSED: LazyLock<Mutex<HashMap<String, Instant>>> = LazyLock::new(Mutex::default);
const AGAIN: Duration = Duration::from_secs(600);
const TITLE: &str = "Readest Notebook";
/// A pause longer than this ends a sitting.
const PAUSE: u64 = 300;

#[derive(Debug)]
struct Fail(u16, String);

impl From<Fail> for String {
    fn from(e: Fail) -> Self {
        e.1
    }
}

impl From<String> for Fail {
    fn from(e: String) -> Self {
        Self(0, e)
    }
}

type Answer<T> = std::result::Result<T, Fail>;

/// Which book it is there, and which of its files.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Match {
    book: i64,
    file: i64,
    kind: Option<String>,
    status_at: u64,
}

/// Which note is which there, and when the one here was changed last as both were the same.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Link {
    note: String,
    kind: String,
    there: i64,
    at: u64,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    account: String,
    of: Option<Match>,
    links: Vec<Link>,
}

/// One of its notes, in our terms.
struct There {
    id: i64,
    cfi: String,
    text: String,
    note: String,
    color: Option<String>,
    style: Option<String>,
    created_at: Option<u64>,
}

fn key(a: &Account) -> String {
    format!("{}|{}", a.server_url, a.username)
}

fn sign_in(a: &Account) -> Answer<String> {
    let got = send(a, "POST", "/api/v1/auth/login", &[], Some(&json!({ "username": a.username, "password": a.password })))?;
    let status = got.status;
    let body = got.good("Grimmory").map_err(|e| Fail(status, if status == 401 { "Invalid credentials.".into() } else { e }))?;
    let token = body["accessToken"].as_str().filter(|t| !t.is_empty()).ok_or_else(|| Fail(0, "Not a Grimmory server. Check the Server URL.".into()))?;
    lock(&TOKENS).insert(key(a), token.to_owned());
    Ok(token.to_owned())
}

/// Does it with the token there is, and once more with a new one.
fn signed<T>(a: &Account, does: impl Fn(&str) -> Result<(u16, T)>) -> Answer<T> {
    let had = lock(&TOKENS).get(&key(a)).cloned();
    if let Some(token) = &had {
        let (status, got) = does(&format!("Bearer {token}"))?;
        if status != 401 {
            return Ok(got);
        }
    }
    Ok(does(&format!("Bearer {}", sign_in(a)?))?.1)
}

fn ask(a: &Account, method: &str, path: &str, body: Option<Value>) -> Answer<Value> {
    let got = signed(a, |token| send(a, method, path, &[("authorization", token)], body.as_ref()).map(|g| (g.status, g)))?;
    let status = got.status;
    got.good("Grimmory").map_err(|e| Fail(status, e))
}

fn delete(a: &Account, path: &str) -> Answer<()> {
    match ask(a, "DELETE", path, None) {
        Err(Fail(404, _)) | Ok(_) => Ok(()),
        Err(e) => Err(e),
    }
}

pub fn connect(a: Account) -> Result<Account> {
    lock(&TOKENS).remove(&key(&a));
    ask(&a, "GET", "/api/v1/version", None)?;
    Ok(a)
}

/// Bytes of a book's file, and how long all of it is.
fn content(a: &Account, book: i64, file: &Value, from: u64, to: u64) -> Answer<(Vec<u8>, u64)> {
    let kind = file["bookType"].as_str().map(|k| format!("?bookType={}", crate::web::encoded(k))).unwrap_or_default();
    signed(a, |token| {
        let mut got = answer(a, "GET", &format!("/api/v1/books/{book}/content{kind}"), &[("authorization", token), ("range", &format!("bytes={from}-{}", to - 1))], None)?;
        let status = got.status().as_u16();
        if status == 401 {
            return Ok((status, (Vec::new(), 0)));
        }
        if !(200..300).contains(&status) {
            return Err(format!("Content request failed ({status})"));
        }
        let whole = got.headers().get("content-range").and_then(|r| r.to_str().ok()?.rsplit('/').next()?.parse().ok());
        let mut bytes = Vec::new();
        let mut body = got.body_mut().as_reader();
        if status == 206 {
            body.take(to - from).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            return Ok((status, (bytes, whole.unwrap_or(0))));
        }
        // It sends all of it, whatever part is asked for.
        body.read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        let all = bytes.len() as u64;
        let part = bytes.get(from as usize..(to as usize).min(bytes.len())).unwrap_or_default().to_vec();
        Ok((status, (part, all)))
    })
}

/// No one there tells a book by our hash, but it says how large each file is: one of the right size is read in the few places
/// that the hash is made of.
fn look_for(a: &Account, book: &Book, size: u64) -> Answer<Option<Match>> {
    let plain = |t: &str| t.to_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let titles: Vec<String> = [Some(&book.title), book.source_title.as_ref()].into_iter().flatten().map(|t| plain(t)).filter(|t| !t.is_empty()).collect();
    let all = ask(a, "GET", "/api/v1/books", None)?;
    for b in all.as_array().into_iter().flatten() {
        let Some(id) = b["id"].as_i64() else { continue };
        let title = b["metadata"]["title"].as_str().or(b["title"].as_str()).unwrap_or_default();
        for file in std::iter::once(&b["primaryFile"]).chain(b["alternativeFormats"].as_array().into_iter().flatten()).filter(|f| f.is_object()) {
            if file["fileSizeKb"].as_u64() != Some(size / 1024) {
                // It may have written into the file and not say how large that is now.
                if !titles.contains(&plain(title)) || content(a, id, file, 0, 1)?.1 != size {
                    continue;
                }
            }
            let mut bytes = Vec::new();
            for from in crate::library::sampled(size) {
                bytes.extend(content(a, id, file, from, (from + 1024).min(size))?.0);
            }
            if crate::shared::md5_of(&bytes) == book.hash {
                return Ok(Some(Match { book: id, file: file["id"].as_i64().unwrap_or(0), kind: file["bookType"].as_str().map(str::to_owned), status_at: 0 }));
            }
        }
    }
    Ok(None)
}

struct State {
    file: std::path::PathBuf,
    kept: Kept,
}

impl State {
    fn of(a: &Account, library: &Shared, hash: &str) -> Self {
        let file = lock(library).book_dir(hash).join("grimmory.json");
        let kept = load(&file).ok().flatten().filter(|k: &Kept| k.account == key(a)).unwrap_or(Kept { account: key(a), ..Kept::default() });
        Self { file, kept }
    }

    fn save(&self) -> Result<()> {
        store(&self.file, &self.kept)
    }
}

/// The book there. None if it isn't.
fn resolve(a: &Account, library: &Shared, book: &Book) -> Answer<Option<Match>> {
    let mut state = State::of(a, library, &book.hash);
    if state.kept.of.is_some() {
        return Ok(state.kept.of);
    }
    let missed = format!("{}|{}", key(a), book.hash);
    if lock(&MISSED).get(&missed).is_some_and(|t| t.elapsed() < AGAIN) {
        return Ok(None);
    }
    let path = lock(library).book_path(book);
    let Ok(size) = path.metadata().map(|m| m.len()) else { return Ok(None) };
    let found = look_for(a, book, size)?;
    match &found {
        Some(_) => {
            state.kept.of = found.clone();
            state.save()?;
        }
        None => _ = lock(&MISSED).insert(missed, Instant::now()),
    }
    Ok(found)
}

/// Gone from there, it is looked for again.
fn forget<T>(a: &Account, library: &Shared, hash: &str, done: Answer<T>) -> Answer<T> {
    if matches!(done, Err(Fail(404, _))) {
        let mut state = State::of(a, library, hash);
        state.kept.of = None;
        state.save()?;
    }
    done
}

pub fn place(a: &Account, library: &Shared, book: &Book) -> Result<Option<Progress>> {
    let Some(of) = resolve(a, library, book)? else { return Ok(None) };
    let got = match forget(a, library, &book.hash, ask(a, "GET", &format!("/api/v1/books/{}", of.book), None)) {
        Err(Fail(404, _)) => return Ok(None),
        got => got?,
    };
    let fixed = crate::formats::is_fixed(&lock(library).book_path(book));
    let (progress, percentage) = if fixed {
        let p = if got["pdfProgress"].is_object() { &got["pdfProgress"] } else { &got["cbxProgress"] };
        (p["page"].as_u64().map(|p| p.to_string()), p["percentage"].as_f64())
    } else {
        (got["epubProgress"]["cfi"].as_str().filter(|c| !c.is_empty()).map(str::to_owned), got["epubProgress"]["percentage"].as_f64())
    };
    if progress.is_none() && percentage.is_none() {
        return Ok(None);
    }
    let timestamp = got["lastReadTime"].as_str().and_then(|t| t.parse::<jiff::Timestamp>().ok()).map(|t| t.as_second().max(0) as u64);
    Ok(Some(Progress { progress, percentage: Some(percentage.unwrap_or(0.) / 100.), timestamp, device: Some("Grimmory".into()), device_id: None }))
}

fn tenth(part: f64) -> f64 {
    (part * 1000.).round() / 10.
}

pub fn put(a: &Account, library: &Shared, book: &Book, place: &str, percentage: f64) -> Result<()> {
    let Some(of) = resolve(a, library, book)? else { return Ok(()) };
    let body = json!({ "bookId": of.book, "fileProgress": { "bookFileId": of.file, "positionData": place, "progressPercent": tenth(percentage) } });
    Ok(forget(a, library, &book.hash, ask(a, "POST", "/api/v1/books/progress", Some(body))).map(drop)?)
}

fn cut(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

fn hex(pass: &Pass, color: Option<&str>) -> Option<String> {
    let color = color?;
    let hex = pass.colors.get(color).map_or(color, String::as_str);
    (hex.len() == 7 && hex.starts_with('#') && hex[1..].bytes().all(|b| b.is_ascii_hexdigit())).then(|| hex.to_uppercase())
}

/// What can be changed on both sides, as it is there.
fn editable(pass: &Pass, kind: &str, text: &str, note: &str, color: Option<&str>, style: Option<&str>) -> Vec<String> {
    match kind {
        "excerpt" => vec![note.to_owned()],
        "bookmark" => vec![cut(text, 255), cut(note, 2000)],
        _ => vec![cut(note, 5000), hex(pass, color).unwrap_or_default(), style.unwrap_or("highlight").to_owned()],
    }
}

/// Where the notes of a kind are.
fn path_of(kind: &str) -> &'static str {
    match kind { "annotation" => "/api/v1/annotations", "bookmark" => "/api/v1/bookmarks", _ => "/api/v2/book-notes" }
}

fn there(pass: &Pass, kind: &str, v: &Value) -> Option<There> {
    let text = |k: &str| v[k].as_str().unwrap_or_default().to_owned();
    let cfi = Some(text("cfi")).filter(|c| !c.is_empty())?;
    let created_at = v["createdAt"].as_str().and_then(|t| t.parse::<jiff::Timestamp>().or_else(|_| format!("{t}Z").parse()).ok()).map(|t| t.as_millisecond().max(0) as u64);
    let color = v["color"].as_str().filter(|c| c.len() == 7 && c.starts_with('#')).map(|c| {
        let c = c.to_lowercase();
        pass.colors.iter().find(|(_, h)| h.to_lowercase() == c).map_or(c, |(name, _)| name.clone())
    });
    let (own, note) = match kind {
        "annotation" => (text("text"), text("note")),
        "bookmark" => (text("title"), text("notes")),
        _ if text("selectedText").is_empty() => return None,
        // One without a note was sent with its quote as that.
        _ => (text("selectedText"), if text("noteContent") == text("selectedText") { String::new() } else { text("noteContent") }),
    };
    let style = v["style"].as_str().map(|s| if s == "strikethrough" { "underline" } else { s }.to_owned());
    Some(There { id: v["id"].as_i64()?, cfi, text: own, note, color, style, created_at })
}

/// The note here as it is there.
fn taken(kind: &str, t: &There, base: Option<&Note>, id: &str) -> Note {
    let at = now();
    let mut n = base.cloned().unwrap_or_else(|| Note { id: id.to_owned(), kind: kind.into(), cfi: t.cfi.clone(), text: Some(t.text.clone()), created_at: t.created_at.unwrap_or(at), ..Note::default() });
    (n.note, n.updated_at) = (t.note.clone(), at);
    match kind {
        "bookmark" => n.text = Some(t.text.clone()),
        "annotation" => {
            n.style = t.style.clone().or(n.style).or_else(|| Some("highlight".into()));
            n.color = t.color.clone().or(n.color).or_else(|| Some("yellow".into()));
        }
        _ => {}
    }
    n
}

fn sync_kind(pass: &Pass, of: &Match, kind: &str, links: &[Link], went: &mut Went) -> Answer<Vec<Link>> {
    let a = &pass.account;
    let path = path_of(kind);
    let all = ask(a, "GET", &format!("{path}/book/{}", of.book), None)?;
    let remote: Vec<There> = all.as_array().into_iter().flatten().filter_map(|v| there(pass, kind, v)).collect();
    let every = pass.notes();
    let mut seen: HashMap<String, u64> = every.iter().map(|n| (n.id.clone(), n.changed_at())).collect();
    let fits = |n: &&Note| n.kind == kind && !n.cfi.is_empty() && if kind == "bookmark" { n.cfi.len() <= 500 } else {
        n.text.as_ref().is_some_and(|t| !t.is_empty()) && n.cfi.len() <= 1000 && n.rest.get("ink").and_then(Value::as_array).is_none_or(Vec::is_empty)
    };
    let notes: Vec<&Note> = every.iter().filter(fits).collect();
    let (mut create, mut update, mut gone_there, mut new, mut gone_here): (Vec<&Note>, Vec<(&Note, i64)>, Vec<i64>, Vec<Note>, Vec<String>) = Default::default();
    let mut next: Vec<Link> = Vec::new();
    let link = |note: &str, there: i64, at: u64| Link { note: note.to_owned(), kind: kind.to_owned(), there, at };
    let settle = |n: &'_ Note, t: &There, changed: bool, next: &mut Vec<Link>, new: &mut Vec<Note>| -> bool {
        let here = editable(pass, kind, n.text.as_deref().unwrap_or_default(), &n.note, n.color.as_deref(), n.style.as_deref());
        let same = here == editable(pass, kind, &t.text, &t.note, t.color.as_deref(), t.style.as_deref());
        // An excerpt's note is only written there.
        let sends = !same && changed && kind != "excerpt";
        if same || sends {
            // Not known to be there until it is: a pass that is cut short sends it the next time.
            next.push(link(&n.id, t.id, if sends { 0 } else { n.updated_at }));
        } else {
            let n = taken(kind, t, Some(n), &n.id);
            next.push(link(&n.id, t.id, n.updated_at));
            new.push(n);
        }
        sends
    };
    for l in links.iter().filter(|l| l.kind == kind) {
        let (n, t) = (notes.iter().find(|n| n.id == l.note), remote.iter().find(|t| t.id == l.there));
        match (n, t) {
            (Some(n), None) if n.deleted_at.is_none() => gone_here.push(n.id.clone()),
            (_, None) => {}
            (Some(n), Some(t)) if n.deleted_at.is_some() => gone_there.push(t.id),
            (Some(n), Some(t)) => if settle(n, t, n.updated_at > l.at, &mut next, &mut new) { update.push((n, t.id)) },
            // Gone here without having been deleted, as when the book is new here: it comes back.
            (None, Some(t)) => {
                let n = taken(kind, t, None, &l.note);
                next.push(link(&n.id, t.id, n.updated_at));
                new.push(n);
            }
        }
    }
    let known = |id: &str| links.iter().any(|l| l.kind == kind && l.note == id);
    let mut paired: Vec<&str> = Vec::new();
    for t in remote.iter().filter(|t| !links.iter().any(|l| l.kind == kind && l.there == t.id)) {
        let same: Vec<&&Note> = notes.iter().filter(|n| !known(&n.id) && n.cfi == t.cfi && !paired.contains(&&*n.id)).collect();
        if let Some(n) = same.iter().find(|n| n.deleted_at.is_none()) {
            paired.push(&n.id);
            // Seen together for the first time, the one here counts.
            if settle(n, t, true, &mut next, &mut new) {
                update.push((n, t.id));
            }
        } else if let Some(n) = same.iter().find(|n| n.deleted_at.is_some_and(|d| t.created_at.is_none_or(|c| c <= d))) {
            paired.push(&n.id);
            gone_there.push(t.id);
        } else {
            let n = taken(kind, t, None, &uuid::Uuid::new_v4().to_string());
            next.push(link(&n.id, t.id, n.updated_at));
            new.push(n);
        }
    }
    create.extend(notes.iter().filter(|n| n.deleted_at.is_none() && !known(&n.id) && !paired.contains(&&*n.id)));
    let came = pass.merge(&mut seen, new, &gone_here)?;
    went.came += came;
    went.changed |= came > 0;
    let send = || -> Answer<()> {
        for id in gone_there {
            delete(a, &format!("{path}/{id}"))?;
            went.sent += 1;
        }
        let edit = |n: &Note| if kind == "bookmark" { json!({ "title": cut(n.text.as_deref().unwrap_or_default(), 255), "notes": cut(&n.note, 2000) }) } else { json!({ "color": hex(pass, n.color.as_deref()), "style": n.style.as_deref().unwrap_or("highlight"), "note": cut(&n.note, 5000) }) };
        // One that isn't taken leaves the others alone.
        let minor = |e: Fail| if e.0 == 401 || e.0 == 0 { Err(e) } else { eprintln!("Grimmory: {}", e.1); Ok(()) };
        for (n, id) in update {
            match ask(a, "PUT", &format!("{path}/{id}"), Some(edit(n))) {
                Ok(_) => {
                    went.sent += 1;
                    next.iter_mut().filter(|l| l.note == n.id).for_each(|l| l.at = n.updated_at);
                }
                Err(e) => minor(e)?,
            }
        }
        for n in create {
            let text = n.text.as_deref().unwrap_or_default();
            let mut body = match kind {
                "bookmark" => json!({ "bookId": of.book, "cfi": n.cfi, "title": cut(text, 255) }),
                "annotation" => json!({ "bookId": of.book, "cfi": n.cfi, "text": cut(text, 5000), "color": hex(pass, n.color.as_deref()), "style": n.style.as_deref().unwrap_or("highlight"), "note": cut(&n.note, 5000) }),
                _ => json!({ "bookId": of.book, "cfi": n.cfi, "selectedText": cut(text, 5000), "noteContent": if n.note.is_empty() { cut(text, 5000) } else { n.note.clone() } }),
            };
            if let Some(chapter) = pass.chapter(n).filter(|_| kind != "bookmark") {
                body["chapterTitle"] = chapter.into();
            }
            if let Some(o) = body.as_object_mut() {
                o.retain(|_, v| !v.is_null() && v != "");
            }
            match ask(a, "POST", path, Some(body)) {
                Ok(made) => {
                    let id = made["id"].as_i64().unwrap_or(0);
                    if kind == "bookmark" && !n.note.is_empty() {
                        // A new one takes no note.
                        ask(a, "PUT", &format!("{path}/{id}"), Some(edit(n)))?;
                    }
                    next.push(link(&n.id, id, n.updated_at));
                    went.sent += 1;
                }
                Err(e) => minor(e)?,
            }
        }
        Ok(())
    };
    // What was done is remembered, also when it was cut short.
    if let Err(e) = send() {
        let mut state = State::of(a, &pass.library, &pass.book.hash);
        state.kept.links.retain(|l| l.kind != kind);
        state.kept.links.extend(next);
        state.save()?;
        return Err(e);
    }
    Ok(next)
}

/// The notebook is one of its book's notes, by its title.
fn notebook(pass: &Pass, of: &Match, link: Option<&Link>, went: &mut Went) -> Answer<Option<Link>> {
    let a = &pass.account;
    let all = ask(a, "GET", &format!("/api/v1/book-notes/book/{}", of.book), None)?;
    let notes = pass.notes();
    let mut seen: HashMap<String, u64> = notes.iter().map(|n| (n.id.clone(), n.changed_at())).collect();
    let own = notes.iter().find(|n| n.id == NOTEBOOK && n.kind == NOTEBOOK);
    let content = own.filter(|n| n.deleted_at.is_none()).map(|n| n.note.clone()).unwrap_or_default();
    if content.len() > 65_535 {
        return Ok(link.cloned());
    }
    let (has, at) = (!content.trim().is_empty(), own.map_or(0, Note::changed_at));
    let rows = || all.as_array().into_iter().flatten();
    let remote = link.and_then(|l| rows().find(|r| r["id"] == l.there)).or_else(|| rows().find(|r| r["title"] == TITLE));
    let linked = |there: i64, at: u64| Some(Link { note: NOTEBOOK.into(), kind: NOTEBOOK.into(), there, at });
    let mut save = |id: Option<i64>| -> Answer<Option<Link>> {
        let mut body = json!({ "bookId": of.book, "title": TITLE, "content": content });
        if let Some(id) = id {
            body["id"] = id.into();
        }
        let saved = ask(a, "POST", "/api/v1/book-notes", Some(body))?;
        went.sent += 1;
        Ok(linked(saved["id"].as_i64().unwrap_or(0), at))
    };
    let Some(remote) = remote else { return if has { save(None) } else { Ok(None) } };
    let (id, theirs) = (remote["id"].as_i64().unwrap_or(0), remote["content"].as_str().unwrap_or_default());
    if theirs == content {
        return Ok(linked(id, at));
    }
    if link.map_or(has, |l| at > l.at) {
        if has {
            return save(Some(id));
        }
        // It takes no empty one.
        delete(a, &format!("/api/v1/book-notes/{id}"))?;
        went.sent += 1;
        return Ok(None);
    }
    let mut n = own.cloned().unwrap_or_else(|| Note { id: NOTEBOOK.into(), kind: NOTEBOOK.into(), cfi: pass.open.config().location.clone().unwrap_or_default(), created_at: now(), ..Note::default() });
    (n.note, n.updated_at, n.deleted_at) = (theirs.to_owned(), now(), None);
    let at = n.updated_at;
    let came = pass.merge(&mut seen, vec![n], &[])?;
    went.came += came;
    went.changed |= came > 0;
    Ok(if came > 0 { linked(id, at) } else { link.cloned() })
}

pub fn pass(pass: &Pass) -> Result<Went> {
    let (a, book) = (&pass.account, &pass.book);
    let mut went = Went::default();
    let Some(of) = resolve(a, &pass.library, book)? else { return Ok(Went { unmatched: true, ..went }) };
    let fixed = crate::formats::is_fixed(&lock(&pass.library).book_path(book));
    let all = |went: &mut Went| -> Answer<()> {
        let keep = |kind: &str, new: Vec<Link>| {
            let mut state = State::of(a, &pass.library, &book.hash);
            state.kept.links.retain(|l| l.kind != kind);
            state.kept.links.extend(new);
            state.save()
        };
        let links = State::of(a, &pass.library, &book.hash).kept.links;
        if a.sync_notes {
            for kind in ["annotation", "bookmark", "excerpt"].into_iter().filter(|_| !fixed) {
                keep(kind, sync_kind(pass, &of, kind, &links, went)?)?;
            }
            keep(NOTEBOOK, notebook(pass, &of, links.iter().find(|l| l.kind == NOTEBOOK), went)?.into_iter().collect())?;
        }
        let at = book.reading_status_updated_at.unwrap_or(0);
        let status = match book.reading_status.as_deref() { Some("unread") => "UNREAD", Some("reading") => "READING", Some("finished") => "READ", Some("abandoned") => "PAUSED", _ => return Ok(()) };
        if a.sync_book_states && at > of.status_at {
            ask(a, "POST", "/api/v1/books/status", Some(json!({ "bookIds": [of.book], "status": status })))?;
            let mut state = State::of(a, &pass.library, &book.hash);
            state.kept.of = Some(Match { status_at: at, ..of.clone() });
            state.save()?;
        }
        Ok(())
    };
    let done = all(&mut went);
    forget(a, &pass.library, &book.hash, done)?;
    Ok(went)
}

struct Sitting {
    start: u64,
    end: u64,
    long: u64,
    from: f64,
    to: f64,
}

/// What was read since the last time, in sittings, of the books that are there. The one that goes on waits.
pub fn stats(pass: &Pass) -> Result<()> {
    let a = &pass.account;
    let stats = lock(&pass.library).stats.clone();
    let key = format!("grimmory|{}", key(a));
    let all: Vec<_> = lock(&stats).after(&key).into_iter().filter(|r| r.1.start >= 1 && r.1.pages >= 1 && r.1.duration > 0).collect();
    let Some(newest) = all.last().map(|r| r.1.start) else { return Ok(()) };
    let mut by_book: HashMap<&str, Vec<Sitting>> = HashMap::new();
    for (hash, r) in &all {
        let sittings = by_book.entry(hash).or_default();
        let (end, part) = (r.start + r.duration, r.page as f64 / r.pages as f64);
        match sittings.last_mut().filter(|s| r.start <= s.end + PAUSE) {
            Some(s) => (s.end, s.long, s.to) = (s.end.max(end), s.long + r.duration, tenth(part)),
            None => sittings.push(Sitting { start: r.start, end, long: r.duration, from: tenth((r.page as f64 - 1.) / r.pages as f64), to: tenth(part) }),
        }
    }
    let mut until = newest;
    for (hash, mut sittings) in by_book {
        let Some(of) = State::of(a, &pass.library, hash).kept.of else { continue };
        if let Some(s) = sittings.pop_if(|s| hash == pass.book.hash && s.end + PAUSE > now() / 1000) {
            until = until.min(s.start - 1);
        }
        let Some(first) = sittings.first().map(|s| s.start) else { continue };
        let send = || -> Answer<()> {
            let mut there = Vec::new();
            for page in 0.. {
                let got = ask(a, "GET", &format!("/api/v1/reading-sessions/book/{}?page={page}&size=100", of.book), None)?;
                let times: Vec<u64> = got["content"].as_array().into_iter().flatten().filter_map(|s| s["startTime"].as_str()?.parse::<jiff::Timestamp>().ok()).map(|t| t.as_second().max(0) as u64).collect();
                there.extend(&times);
                if times.is_empty() || page + 1 >= got["page"]["totalPages"].as_u64().unwrap_or(1) || times.iter().min() < Some(&first) {
                    break;
                }
            }
            for s in sittings.iter().filter(|s| !there.contains(&s.start)) {
                let time = |t: u64| jiff::Timestamp::from_second(t as i64).unwrap_or_default().to_string();
                let mut body = json!({ "bookId": of.book, "startTime": time(s.start), "endTime": time(s.end), "durationSeconds": s.long, "startProgress": s.from, "endProgress": s.to, "progressDelta": tenth((s.to - s.from) / 100.) });
                if let Some(kind) = &of.kind {
                    body["bookType"] = kind.clone().into();
                }
                ask(a, "POST", "/api/v1/reading-sessions", Some(body))?;
            }
            Ok(())
        };
        // One that is gone from there doesn't hold up the others.
        match send() {
            Err(Fail(404, _)) | Ok(()) => {}
            Err(e) => return Err(e.1),
        }
    }
    lock(&stats).sent(&key, until)
}
