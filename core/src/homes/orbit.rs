//! BookOrbit, asked as KOReader's plugin for it asks: a note is known by when it was made and where it is, as KOReader writes
//! both. All of a book's keys go there each time, so that one that is missing was deleted here.

use super::{Account, Got, Pass, Went, send};
use crate::{
    Result, cfi,
    dom::Dom,
    epub::Book,
    kosync::Kosync,
    library::{Note, load, lock, now, store},
    section,
    shared::md5,
    xpointer::{self, Layout},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap, HashSet}, path::Path};

const COLORS: [(&str, &str); 9] = [("yellow", "yellow"), ("red", "red"), ("green", "green"), ("blue", "blue"), ("purple", "violet"), ("orange", "#ff8800"), ("cyan", "#00bcd4"), ("olive", "#808000"), ("gray", "#9e9e9e")];
/// Versions before 3.14 take no more than this of a text and of a note.
const SHORT: (usize, usize) = (10_000, 5_000);

pub fn kosync(a: &Account) -> Kosync {
    Kosync {
        enabled: true, server_url: format!("{}/api/v1/koreader", a.server_url), username: a.username.clone(), userkey: a.userkey.clone(), device_id: a.device_id.clone(), device_name: a.device_name.clone(), strategy: a.strategy.clone(),
        custom_headers: a.custom_headers.clone(), allow_self_signed_cert: a.allow_self_signed_cert, ..Kosync::default()
    }
}

/// Always in UTC, which `deviceTime` is, too: then all devices come to the same key.
fn when(ms: u64) -> String {
    jiff::Timestamp::from_millisecond(ms as i64).unwrap_or_default().strftime("%Y-%m-%d %H:%M:%S").to_string()
}

fn ms_of(when: &str) -> Option<u64> {
    format!("{}Z", when.replace(' ', "T")).parse::<jiff::Timestamp>().ok().map(|t| t.as_millisecond().max(0) as u64)
}

fn ask(a: &Account, method: &str, path: &str, body: Option<Value>) -> Result<Got> {
    let body = body.map(|mut b| {
        let name = if a.device_name.is_empty() { "Readest" } else { &a.device_name };
        (b["deviceId"], b["deviceModel"], b["pluginVersion"], b["deviceTime"]) = (a.device_id.clone().into(), name.chars().take(100).collect::<String>().into(), concat!("readest-", env!("CARGO_PKG_VERSION")).into(), when(now()).into());
        b
    });
    send(a, method, &format!("/api/v1/koreader{path}"), &[("x-auth-user", &a.username), ("x-auth-key", &a.userkey)], body.as_ref())
}

fn post(a: &Account, path: &str, body: Value) -> Result<Value> {
    ask(a, "POST", path, Some(body))?.good("BookOrbit")
}

pub fn connect(mut a: Account) -> Result<Account> {
    a.userkey = md5(&a.password);
    let got = ask(&a, "GET", "/users/auth", None)?;
    match got.status {
        200..300 if got.body.is_object() => {}
        200..300 => return Err("Not a BookOrbit server. Check the Server URL.".into()),
        401 => return Err("Invalid credentials.".into()),
        status => return Err(format!("Authorization failed with status: {status}")),
    }
    if a.device_id.is_empty() {
        a.device_id = uuid::Uuid::new_v4().simple().to_string().to_uppercase();
    }
    if a.rest.get("apiKey").and_then(Value::as_str).is_some_and(|k| !k.is_empty()) {
        // The key opens all that the password would.
        a.password.clear();
    }
    Ok(a)
}

/// What each file of the library there goes by.
pub fn hashes(a: &Account) -> Result<HashMap<u64, String>> {
    let (mut all, mut cursor) = (HashMap::new(), String::new());
    loop {
        let more = if cursor.is_empty() { String::new() } else { format!("&cursor={}", crate::web::encoded(&cursor)) };
        let page = ask(a, "GET", &format!("/plugin/catalog/manifest?size=200{more}"), None)?.good("BookOrbit")?;
        let files = page["items"].as_array().into_iter().flatten().flat_map(|i| i["files"].as_array().into_iter().flatten());
        all.extend(files.filter_map(|f| Some((f["id"].as_u64()?, f["fileHash"].as_str().filter(|h| !h.is_empty())?.to_owned()))));
        match page["nextCursor"].as_str().filter(|n| page["hasNext"] == true && **n != cursor) {
            Some(next) => cursor = next.to_owned(),
            None => return Ok(all),
        }
    }
}

/// When a note was made, as the server has it, by the note's id; and until when the changes of each kind are there.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    account: String,
    made: BTreeMap<String, String>,
    until: BTreeMap<String, u64>,
}

/// The book's own places as KOReader has them.
struct Places {
    book: Book,
    layout: Layout,
    open: Option<(usize, blitz_html::HtmlDocument)>,
}

impl Places {
    fn open(path: &Path) -> Result<Self> {
        let book = Book::open(path)?;
        Ok(Self { layout: Layout::of(&book), book, open: None })
    }

    fn with<T>(&mut self, i: usize, does: impl FnOnce(&blitz_html::HtmlDocument, &Layout, &str) -> Option<T>) -> Option<T> {
        if self.open.as_ref().is_none_or(|o| o.0 != i) {
            self.open = Some((i, section::parse(&self.book, i).ok()?));
        }
        does(&self.open.as_ref()?.1, &self.layout, &self.book.spine.get(i)?.cfi)
    }

    fn of(&mut self, cfi: &str) -> Option<(String, Option<String>)> {
        let i = cfi::section(cfi)?;
        self.with(i, |doc, layout, _| {
            let (a, b) = cfi::find(doc, cfi)?;
            let write = |p| xpointer::write(Dom(doc), layout, i, p);
            Some((write(a)?, if a == b { None } else { write(b) }))
        })
    }

    fn find(&mut self, from: &str, to: Option<&str>) -> Option<String> {
        let from = xpointer::plain(from);
        let i = self.layout.section(&from)?;
        self.with(i, |doc, layout, base| {
            let find = |p: &str| xpointer::find(Dom(doc), layout, i, p);
            let a = find(&from)?;
            match to.and_then(|t| find(&xpointer::plain(t))).filter(|b| *b != a) {
                Some(b) => cfi::range(doc, base, a, b),
                None if to.is_some() => None,
                None => cfi::point(doc, base, a),
            }
        })
    }
}

fn at<'a>(n: &'a Note, key: &str) -> Option<&'a str> {
    n.rest.get(key)?.as_str().filter(|p| !p.is_empty())
}

fn short(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

/// What is there, unless it is only the beginning of what is here.
fn full(there: &str, here: &str, most: usize) -> String {
    if !here.is_empty() && there == short(here, most) { here.to_owned() } else { there.to_owned() }
}

/// The same id as KOReader's own Readest plugin gives such a note.
fn id_of(book: &str, kind: &str, from: &str, to: &str) -> String {
    md5(&format!("ko:{book}:{kind}:{from}:{to}"))[..7].to_owned()
}

fn wire(pass: &Pass, n: &Note, made: &str, marks: bool, whole: bool) -> Value {
    let mut out = if marks { json!({ "datetime": made, "pos": at(n, "xpointer0") }) } else {
        let drawer = match n.style.as_deref() { Some("underline") => "underscore", Some("squiggly") => "strikeout", _ => "lighten" };
        json!({ "datetime": made, "drawer": drawer, "posFormat": "xpointer", "pos0": at(n, "xpointer0") })
    };
    if let Some(chapter) = pass.chapter(n) {
        out["chapter"] = chapter.into();
    }
    if marks {
        if let Some(page) = n.page {
            out["pageno"] = (page as u64).into();
        }
        // The words of a bookmark are the page's, not the reader's; but one that came from there goes back as it was.
        let own = n.id == id_of(&pass.book.hash, "bookmark", at(n, "xpointer0").unwrap_or_default(), "");
        let label = if own && n.note.is_empty() { n.text.as_deref().unwrap_or_default() } else { &n.note };
        if !label.is_empty() {
            out["note"] = short(label, 500).into();
        }
        return out;
    }
    if let Some(to) = at(n, "xpointer1") {
        out["pos1"] = to.into();
    }
    if n.updated_at > n.created_at {
        out["datetimeUpdated"] = when(n.updated_at).into();
    }
    if let Some(color) = COLORS.iter().find(|c| Some(c.1) == n.color.as_deref()) {
        out["color"] = color.0.into();
    }
    let most = |text: &str, most| if whole { text.to_owned() } else { short(text, most) };
    for (key, text) in [("text", most(n.text.as_deref().unwrap_or_default(), SHORT.0)), ("note", most(&n.note, SHORT.1))] {
        if !text.is_empty() {
            out[key] = text.into();
        }
    }
    out
}

/// Highlights or bookmarks, both ways.
fn exchange(pass: &Pass, places: &mut Places, kept: &mut Kept, marks: bool, whole: bool, went: &mut Went) -> Result<()> {
    let a = &pass.account;
    let (kind, list) = if marks { ("bookmark", "bookmarks") } else { ("annotation", "annotations") };
    let hash = &pass.book.hash;
    let notes = pass.notes();
    let mut seen: HashMap<String, u64> = notes.iter().map(|n| (n.id.clone(), n.changed_at())).collect();
    let began = now();
    let live: Vec<&Note> = notes.iter().filter(|n| n.kind == kind && n.deleted_at.is_none() && at(n, "xpointer0").is_some()).collect();
    let made = |kept: &Kept, n: &Note| kept.made.get(&n.id).cloned().unwrap_or_else(|| when(n.created_at));
    let key = |made: &str, at: &str| md5(&format!("{made}|{at}"));
    let mut ids: HashMap<String, String> = HashMap::new();
    let mut keys = Vec::new();
    for n in &live {
        let made = made(kept, n);
        let k = key(&made, at(n, "xpointer0").unwrap_or_default());
        keys.push(json!({ "k": k, "dt": made }));
        ids.insert(k, n.id.clone());
    }
    let until = kept.until.get(list).copied().unwrap_or(0);
    let changes: Vec<Value> = live.iter().filter(|n| n.created_at.max(n.updated_at) > until).map(|n| wire(pass, n, &made(kept, n), marks, whole)).collect();
    let mut chunks = changes.chunks(50);
    let (mut first, mut more, mut empty) = (true, false, 0);
    let mut offered = HashSet::new();
    loop {
        let some = chunks.next();
        if some.is_none() && !first && !more {
            break;
        }
        let some = some.unwrap_or_default();
        let body = json!({ "books": [{ "hash": hash, "keys": if first { std::mem::take(&mut keys) } else { Vec::new() }, "keysComplete": first, "changes": some }] });
        first = false;
        let got = post(a, &format!("/plugin/{list}/exchange"), body)?;
        if got["unmatched"].as_array().into_iter().flatten().any(|h| h == hash) {
            went.unmatched = true;
            return Ok(());
        }
        // It has the book, but another file of it, in which it can't place the notes yet.
        let Some(result) = got["results"].as_array().into_iter().flatten().find(|r| r["hash"] == **hash) else { return Ok(()) };
        went.sent += some.len();
        let (mut new, mut applied, mut added) = (Vec::new(), Vec::new(), Vec::new());
        let entries = |what: &str| result["toApply"][what].as_array().cloned().unwrap_or_default();
        for e in entries("add") {
            let text = |k: &str| e[k].as_str().unwrap_or_default().to_owned();
            let (from, to) = if marks { (text("pos"), String::new()) } else { (text("pos0"), text("pos1")) };
            let mut ack = json!({ "serverId": e["serverId"], "version": e["version"], "status": "failed" });
            if let Some(cfi) = places.find(&from, Some(&*to).filter(|t| !t.is_empty())) {
                let id = id_of(hash, kind, &from, &to);
                let mut note = pass.notes().into_iter().find(|n| n.id == id).unwrap_or_default();
                (note.id, note.kind, note.cfi, note.updated_at, note.deleted_at) = (id.clone(), kind.into(), cfi, now(), None);
                note.rest.insert("xpointer0".into(), from.clone().into());
                let when_made = if marks {
                    (note.text, note.note, note.created_at) = (Some(text("title")), String::new(), note.updated_at);
                    note.page = e["pageno"].as_f64().or(note.page);
                    when(note.created_at)
                } else {
                    if !to.is_empty() {
                        note.rest.insert("xpointer1".into(), to.into());
                    }
                    (note.text, note.note, note.created_at) = (Some(text("text")), text("note"), ms_of(&text("datetime")).unwrap_or(note.updated_at));
                    (note.style, note.color) = (Some(style(&text("drawer")).into()), Some(color(&text("color")).unwrap_or("yellow").into()));
                    text("datetime")
                };
                ack["status"] = "applied".into();
                if marks {
                    (ack["key"], ack["datetime"], ack["pos"]) = (key(&when_made, &from).into(), when_made.clone().into(), from.clone().into());
                } else {
                    ack["verified"] = true.into();
                }
                added.push((key(&when_made, &from), id, when_made));
                new.push(note);
            }
            applied.push(ack);
        }
        for e in entries("edit") {
            let mut ack = json!({ "serverId": e["serverId"], "version": e["version"], "status": "failed" });
            let local = e["key"].as_str().and_then(|k| ids.get(k)).and_then(|id| pass.notes().into_iter().find(|n| n.id == *id));
            if let Some(mut n) = local {
                // Not told of, it is offered again once what was changed here is there.
                if seen.get(&n.id).is_some_and(|s| *s != n.changed_at()) {
                    continue;
                }
                n.style = Some(style(e["drawer"].as_str().unwrap_or_default()).into());
                n.color = color(e["color"].as_str().unwrap_or_default()).map(str::to_owned).or(n.color);
                if let Some(text) = e["text"].as_str().filter(|t| !t.is_empty()) {
                    n.text = Some(full(text, n.text.as_deref().unwrap_or_default(), SHORT.0));
                }
                (n.note, n.updated_at) = (full(e["note"].as_str().unwrap_or_default(), &n.note, SHORT.1), now());
                ack["status"] = "applied".into();
                new.push(n);
            }
            applied.push(ack);
        }
        let gone: Vec<Value> = entries("delete");
        let gone_here: Vec<String> = gone.iter().filter_map(|e| ids.get(e["key"].as_str()?).cloned()).collect();
        let deleted: Vec<Value> = gone.iter().map(|e| json!({ "serverId": e["serverId"], "status": "applied" })).collect();
        // It is only told once that is saved: it deletes what it was told of, when a later list lacks it.
        let taken = pass.merge(&mut seen, new, &gone_here)?;
        went.came += taken;
        went.changed |= taken > 0;
        if !applied.is_empty() || !deleted.is_empty() {
            post(a, &format!("/plugin/{list}/exchange-ack"), json!({ "books": [{ "hash": hash, "applied": applied, "deleted": deleted }] }))?;
        }
        for (k, id, made) in added {
            kept.made.insert(id.clone(), made);
            ids.insert(k, id);
        }
        // What can't be taken here is offered each time: only something new makes it worth to go on.
        let known = offered.len();
        let mut none = true;
        for what in ["add", "edit", "delete"] {
            for e in entries(what) {
                none = false;
                offered.insert(format!("{what}:{}:{}", e["serverId"], e["version"]));
            }
        }
        empty = if none { empty + 1 } else { 0 };
        more = result["more"] == true && if none { empty < 10 } else { offered.len() > known };
    }
    kept.until.insert(list.into(), began);
    Ok(())
}

fn style(drawer: &str) -> &'static str {
    match drawer { "underscore" => "underline", "strikeout" => "squiggly", _ => "highlight" }
}

fn color(name: &str) -> Option<&'static str> {
    COLORS.iter().find(|c| c.0 == name).map(|c| c.1)
}

pub fn pass(pass: &Pass) -> Result<Went> {
    let (a, book) = (&pass.account, &pass.book);
    let mut went = Went::default();
    let path = lock(&pass.library).book_path(book);
    if crate::formats::is_fixed(&path) {
        return Ok(went);
    }
    // One that it hasn't got is listed there, for the reader to say which it is.
    let of = json!({ "hash": book.hash, "title": short(&book.title, 500), "authors": short(&book.author, 1000), "lastOpen": now() / 1000, "source": "current_file" });
    let got = post(a, "/plugin/match-check", json!({ "hashes": [book.hash], "books": [of] }))?;
    if !got["matches"].as_array().into_iter().flatten().any(|m| m["hash"] == book.hash) {
        went.unmatched = true;
        return Ok(went);
    }
    if a.sync_notes {
        notes(pass, &path, &mut went)?;
    }
    let status = match book.reading_status.as_deref() { Some("reading") => "reading", Some("finished") => "complete", Some("abandoned") => "abandoned", _ => return Ok(went) };
    if a.sync_book_states {
        let at = book.reading_status_updated_at.unwrap_or_else(now);
        if let Err(e) = post(a, "/plugin/book-states", json!({ "books": [{ "hash": book.hash, "status": status, "statusModified": &when(at)[..10] }] })) {
            eprintln!("BookOrbit: the status wasn't sent: {e}");
        }
    }
    Ok(went)
}

fn notes(pass: &Pass, path: &Path, went: &mut Went) -> Result<()> {
    let mut places = Places::open(path)?;
    // Where a note is as KOReader has it is found out once, and kept with the note.
    let mut found = HashMap::new();
    for n in pass.notes().iter().filter(|n| matches!(n.kind.as_str(), "annotation" | "bookmark") && n.deleted_at.is_none() && !n.cfi.is_empty() && at(n, "xpointer0").is_none()) {
        if let Some(there) = places.of(&n.cfi) {
            found.insert(n.id.clone(), there);
        }
    }
    if !found.is_empty() {
        for n in pass.open.config().booknotes.iter_mut().filter(|n| n.deleted_at.is_none()) {
            if let Some((from, to)) = found.remove(&n.id) {
                n.rest.insert("xpointer0".into(), from.into());
                n.rest.extend(to.map(|t| ("xpointer1".to_owned(), t.into())));
                n.updated_at = now();
            }
        }
        pass.open.save()?;
    }
    let file = pass.file();
    let account = format!("{}|{}", pass.account.server_url, pass.account.username);
    let mut kept: Kept = load(&file).ok().flatten().filter(|k: &Kept| k.account == account).unwrap_or(Kept { account, ..Kept::default() });
    let can = ask(&pass.account, "GET", "/plugin/version", None).and_then(|g| g.good("BookOrbit")).ok().map(|v| v["capabilities"].clone());
    let has = |what: &str| can.as_ref().and_then(Value::as_array).into_iter().flatten().any(|c| c == what);
    let whole = has("annotationExchangeLongText");
    let long = |n: &Note| n.text.as_ref().is_some_and(|t| t.chars().count() > SHORT.0) || n.note.chars().count() > SHORT.1;
    if can.is_none() && pass.notes().iter().any(long) {
        // Cut for a server that takes all of it, the rest would be lost there and on all devices.
        return Err("BookOrbit did not say whether it takes long notes".into());
    }
    let mut done = exchange(pass, &mut places, &mut kept, false, whole, went);
    if done.is_ok() && !went.unmatched && has("bookmarkSync") {
        done = exchange(pass, &mut places, &mut kept, true, whole, went);
    }
    // However it ended, the server knows those that came by when they were made.
    store(&file, &kept)?;
    done
}

/// What was read of all books since the last time.
pub fn stats(pass: &Pass) -> Result<()> {
    let stats = lock(&pass.library).stats.clone();
    let key = format!("bookorbit|{}|{}", pass.account.server_url, pass.account.username);
    let all: Vec<_> = lock(&stats).after(&key).into_iter().filter(|r| r.1.start >= 1 && r.1.pages >= 1).collect();
    let mut rest = &all[..];
    while !rest.is_empty() {
        let mut books = HashSet::new();
        let mut count = rest.iter().take(500).take_while(|r| books.contains(&r.0) || books.len() < 50 && books.insert(&r.0)).count();
        // Those that began at once go together, if they can.
        if let Some(next) = rest.get(count) {
            let whole = rest[..count].iter().rposition(|r| r.1.start != next.1.start).map_or(0, |i| i + 1);
            count = if whole > 0 { whole } else { count };
        }
        let (some, later) = rest.split_at(count);
        let mut by_book: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for (hash, r) in some {
            by_book.entry(hash).or_default().push(json!({ "page": r.page, "startTime": r.start, "durationSeconds": r.duration, "totalPages": r.pages }));
        }
        let books: Vec<Value> = by_book.into_iter().map(|(hash, events)| json!({ "hash": hash, "events": events })).collect();
        post(&pass.account, "/plugin/page-stats", json!({ "books": books }))?;
        let last = some[count - 1].1.start;
        if later.first().is_none_or(|n| n.1.start != last) {
            lock(&stats).sent(&key, last)?;
        }
        rest = later;
    }
    Ok(())
}
