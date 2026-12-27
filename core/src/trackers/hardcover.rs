//! Hardcover, asked in GraphQL. After Readest's HardcoverClient.ts.

use super::{Account, Answer, Done, Fail, Found, Job, There, highlights, send, text};
use crate::library::{Note, load, store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap}, sync::{LazyLock, Mutex}, time::{Duration, Instant}};

const SITE: &str = "https://api.hardcover.app/v1/graphql";
/// Longer than this isn't waited.
const PATIENCE: Duration = Duration::from_secs(60);

const ME: &str = "query GetUserId { me { id username account_privacy_setting_id } }";
const SEARCH: &str = "query SearchBooks($query: String!) { search(query: $query, query_type: \"Book\", per_page: 20, page: 1) { ids } }";
const EDITION: &str = "query GetEdition($isbn: [String!]!, $user_id: Int!) { editions( where: { _or: [ { asin: { _in: $isbn } }, { isbn_10: { _in: $isbn } }, { isbn_13: { _in: $isbn } } ] } limit: 1 ) { id pages reading_format_id book { id title pages user_books(where: { user_id: { _eq: $user_id } }) { id status_id edition { id pages reading_format_id audio_seconds } user_book_reads( where: { finished_at: { _is_null: true } } order_by: { started_at: desc } limit: 1 ) { id started_at progress_pages progress_seconds edition { id pages reading_format_id audio_seconds } } } } } }";
const BOOKS: &str = "query GetBooks($ids: [Int!]!, $user_id: Int!) { books(where: { id: { _in: $ids } }) { id title pages release_year users_read_count cached_image cached_contributors editions( where: { _or: [{ reading_format_id: { _is_null: true } }, { reading_format_id: { _neq: 2 } }] } order_by: { users_count: desc_nulls_last } limit: 1 ) { id pages reading_format_id } user_books(where: { user_id: { _eq: $user_id } }) { id status_id edition { id pages reading_format_id audio_seconds } user_book_reads( where: { finished_at: { _is_null: true } } order_by: { started_at: desc } limit: 1 ) { id started_at progress_pages progress_seconds edition { id pages reading_format_id audio_seconds } } } } }";
const ADD_BOOK: &str = "mutation InsertUserBook($object: UserBookCreateInput!) { insert_user_book(object: $object) { error user_book { id user_book_reads( where: { finished_at: { _is_null: true } } order_by: { started_at: desc } limit: 1 ) { id started_at } } } }";
const SET_BOOK: &str = "mutation UpdateUserBook($user_book_id: Int!, $object: UserBookUpdateInput!) { update_user_book(id: $user_book_id, object: $object) { id error user_book { user_book_reads( where: { finished_at: { _is_null: true } } order_by: { started_at: desc } limit: 1 ) { id started_at } } } }";
const ADD_ENTRY: &str = "mutation InsertReadingJournal( $book_id: Int!, $edition_id: Int, $event: String!, $entry: String!, $action_at: date, $page: Int!, $possible: Int!, $percent: Float!, $privacy_setting_id: Int! ) { insert_reading_journal( object: { book_id: $book_id edition_id: $edition_id event: $event privacy_setting_id: $privacy_setting_id entry: $entry tags: { category: \"\", spoiler: false, tag: \"\" } action_at: $action_at metadata: { position: { type: pages, value: $page, possible: $possible, percent: $percent } } } ) { errors id } }";
const SET_ENTRY: &str = "mutation UpdateReadingJournal( $id: Int!, $event: String!, $entry: String!, $action_at: date, $page: Int!, $possible: Int!, $percent: Float! ) { update_reading_journal( id: $id object: { event: $event entry: $entry tags: { category: \"\", spoiler: false, tag: \"\" } action_at: $action_at metadata: { position: { type: pages, value: $page, possible: $possible, percent: $percent } } } ) { errors id } }";
const ENTRIES: &str = "query GetJournalEntries($user_id: Int!, $book_id: Int!, $limit: Int!, $offset: Int!) { reading_journals( where: { user_id: { _eq: $user_id } book_id: { _eq: $book_id } event: { _in: [\"note\", \"quote\"] } } order_by: { id: asc } limit: $limit offset: $offset ) { id event entry metadata } }";
const ADD_READ: &str = "mutation InsertRead($user_book_id: Int!, $edition_id: Int, $FIELD: Int!, $started_at: date!) { insert_user_book_read( user_book_id: $user_book_id user_book_read: { edition_id: $edition_id FIELD: $FIELD started_at: $started_at } ) { id error } }";
const SET_READ: &str = "mutation UpdateRead($id: Int!, $FIELD: Int!, $edition_id: Int, $started_at: date!) { update_user_book_read( id: $id object: { edition_id: $edition_id started_at: $started_at FIELD: $FIELD } ) { id error } }";

/// Until when nothing is to be asked, and how much may be asked at once. By the token.
static LIMITS: LazyLock<Mutex<HashMap<String, (Option<Instant>, usize)>>> = LazyLock::new(Mutex::default);

struct Client {
    token: String,
    user: i64,
    privacy: i64,
}

/// Which book it is there.
struct Context {
    book: i64,
    title: String,
    book_pages: Option<f64>,
    /// Never the book's own number, which is refused.
    edition: Option<i64>,
    pages: Option<f64>,
    /// The audiobook that the reader has it as there, and how long that is.
    audio: Option<(i64, f64)>,
    /// The reader's: its number, status and the read that isn't finished.
    own: Option<(i64, i64, Value)>,
}

/// What was made of a note here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Entry {
    journal: i64,
    hash: String,
}

type Kept = BTreeMap<String, Entry>;

fn first(v: &Value) -> Option<&Value> {
    v.as_array()?.first()
}

fn readable(edition: &Value) -> bool {
    edition["id"].is_i64() && edition["reading_format_id"] != 2
}

/// `"Free";r=8;t=42, "daily";r=4231;t=51234`: how many are left, and in how many seconds there are more.
fn limits(header: &str) -> (Option<usize>, Option<u64>) {
    let (mut left, mut wait): (Option<usize>, Option<u64>) = (None, None);
    for part in header.split(',') {
        let get = |key: &str| part.split(';').find_map(|p| p.trim().strip_prefix(key)?.parse::<u64>().ok());
        if let (Some(r), Some(t)) = (get("r="), get("t=")) {
            left = Some(left.map_or(r as usize, |l| l.min(r as usize)));
            if r == 0 {
                wait = wait.max(Some(t));
            }
        }
    }
    (left, wait)
}

impl Client {
    fn new(account: &Account) -> Answer<Self> {
        let raw = account.access_token.trim();
        let token = if raw.starts_with("Bearer ") { raw.to_owned() } else { format!("Bearer {raw}") };
        let mut it = Self { token, user: 0, privacy: 3 };
        let data = it.ask(ME, json!({}))?;
        let me = if data["me"].is_array() { &data["me"][0] } else { &data["me"] };
        it.user = me["id"].as_i64().ok_or(Fail::Refused)?;
        // Until it is known, only the reader sees an entry.
        it.privacy = me["account_privacy_setting_id"].as_i64().unwrap_or(3);
        Ok(it)
    }

    fn limit(&self, change: impl FnOnce(&mut (Option<Instant>, usize))) {
        change(LIMITS.lock().unwrap_or_else(|e| e.into_inner()).entry(self.token.clone()).or_default());
    }

    fn block(&self, long: Duration) {
        self.limit(|l| l.0 = l.0.max(Some(Instant::now() + long)));
    }

    fn at_once(&self) -> usize {
        let mut n = 0;
        self.limit(|l| n = l.1);
        // As many as are free of charge, until it says otherwise.
        if n == 0 { 10 } else { n }
    }

    fn post(&self, body: &Value) -> Answer<Value> {
        let mut pause = Duration::from_secs(2);
        for left in (0..4).rev() {
            let mut until = None;
            self.limit(|l| until = l.0);
            if let Some(wait) = until.and_then(|u| u.checked_duration_since(Instant::now())) {
                if wait > PATIENCE {
                    return Err(Fail::Other("Hardcover rate limit reached, try again later".into()));
                }
                std::thread::sleep(wait);
                self.block(Duration::from_secs(1));
            }
            let got = send("POST", SITE, &[("authorization", &self.token)], Some(body))?;
            let (free, wait) = got.header("ratelimit").map(limits).unwrap_or_default();
            if let Some(free) = free {
                self.limit(|l| l.1 = free);
            }
            if let Some(wait) = wait {
                self.block(Duration::from_secs(wait));
            }
            match got.status {
                200..300 => return Ok(got.body),
                401 => return Err(Fail::Refused),
                429 | 503 if left > 0 => {
                    let wait = got.header("retry-after").and_then(|h| h.parse().ok()).map_or(pause, Duration::from_secs);
                    if wait > PATIENCE {
                        return Err(Fail::Other("Hardcover rate limit reached, try again later".into()));
                    }
                    std::thread::sleep(wait);
                    pause *= 2;
                }
                status => {
                    let said: Vec<&str> = ["error", "error_description", "scope"].iter().filter_map(|k| got.body[*k].as_str()).collect();
                    return Err(Fail::Other(format!("Hardcover API Error: {status} {}", said.join(" — ")).trim().to_owned()));
                }
            }
        }
        Err(Fail::Other("Hardcover rate limit reached, try again later".into()))
    }

    fn ask(&self, query: &str, variables: Value) -> Answer<Value> {
        let mut got = self.post(&json!({ "query": query, "variables": variables }))?;
        if !got["errors"].is_null() {
            return Err(Fail::Other(got["errors"][0]["message"].as_str().map_or_else(|| got["errors"].to_string(), str::to_owned)));
        }
        Ok(got["data"].take())
    }

    /// The books for some words, in the order in which they fit.
    fn find(&self, words: &str) -> Answer<Vec<Value>> {
        let found = self.ask(SEARCH, json!({ "query": words }))?;
        let number = |v: &Value| v.as_i64().or_else(|| v.as_str()?.parse().ok());
        self.books(&found["search"]["ids"].as_array().into_iter().flatten().filter_map(number).collect::<Vec<_>>())
    }

    fn books(&self, ids: &[i64]) -> Answer<Vec<Value>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut got = self.ask(BOOKS, json!({ "ids": ids, "user_id": self.user }))?;
        let mut all = got["books"].as_array_mut().map(std::mem::take).unwrap_or_default();
        all.sort_by_key(|b| ids.iter().position(|i| b["id"] == *i));
        Ok(all)
    }

    /// `edition` is the one that the ISBN is of, or the one most people read.
    fn context(book: &Value, edition: Option<&Value>) -> Context {
        let own = first(&book["user_books"]);
        let read = own.and_then(|o| first(&o["user_book_reads"]));
        let chosen = [read.map(|r| &r["edition"]), own.map(|o| &o["edition"]), edition].into_iter().flatten().find(|e| readable(e)).or(edition);
        let heard = read.map(|r| &r["edition"]).filter(|e| !e.is_null()).or(own.map(|o| &o["edition"]));
        let pages = book["pages"].as_f64();
        Context {
            book: book["id"].as_i64().unwrap_or_default(),
            title: book["title"].as_str().unwrap_or_default().to_owned(),
            book_pages: pages,
            edition: chosen.and_then(|e| e["id"].as_i64()),
            pages: chosen.and_then(|e| e["pages"].as_f64()).or(pages),
            audio: heard.filter(|e| e["reading_format_id"] == 2).and_then(|e| Some((e["id"].as_i64()?, e["audio_seconds"].as_f64().filter(|s| *s > 0.)?))),
            own: own.and_then(|o| Some((o["id"].as_i64()?, o["status_id"].as_i64().unwrap_or(0), read.cloned().unwrap_or_default()))),
        }
    }

    fn which(&self, job: &Job) -> Answer<Context> {
        let none = || Fail::Unmatched("Unable to resolve this book in Hardcover".into());
        if let Some(id) = job.link.as_ref().and_then(|l| l["bookId"].as_i64()) {
            return self.books(&[id])?.first().map(|b| Self::context(b, first(&b["editions"]))).ok_or_else(none);
        }
        if let Some(isbn) = job.book.metadata.as_ref().and_then(isbn) {
            let got = self.ask(EDITION, json!({ "isbn": [isbn], "user_id": self.user }))?;
            if let Some(e) = first(&got["editions"]) {
                return Ok(Self::context(&e["book"], Some(e)));
            }
        }
        if job.book.title.is_empty() || job.book.author.is_empty() {
            return Err(none());
        }
        let rows = self.find(&format!("{} {}", job.book.title, job.book.author))?;
        // One that is only an audiobook is never meant.
        let fits = |b: &&Value| first(&b["editions"]).is_some();
        let book = rows.iter().filter(fits).find(|b| first(&b["user_books"]).is_some()).or_else(|| rows.iter().find(fits)).ok_or_else(none)?;
        Ok(Self::context(book, first(&book["editions"])))
    }

    /// The same, on the reader's shelf.
    fn shelved(&self, job: &Job) -> Answer<Context> {
        let mut c = self.which(job)?;
        if c.own.is_none() {
            let mut object = json!({ "book_id": c.book, "status_id": 2 });
            if let Some(e) = c.edition {
                object["edition_id"] = e.into();
            }
            let got = &self.ask(ADD_BOOK, json!({ "object": object }))?["insert_user_book"];
            let id = got["user_book"]["id"].as_i64().ok_or_else(|| Fail::Other(format!("Hardcover insert_user_book failed: {}", got["error"])))?;
            c.own = Some((id, 2, first(&got["user_book"]["user_book_reads"]).cloned().unwrap_or_default()));
        }
        Ok(c)
    }

    fn set_status(&self, c: &mut Context, status: i64) -> Answer<()> {
        let Some(own) = c.own.as_mut().filter(|o| o.1 != status) else { return Ok(()) };
        let got = self.ask(SET_BOOK, json!({ "user_book_id": own.0, "object": { "status_id": status } }))?;
        (own.1, own.2) = (status, first(&got["update_user_book"]["user_book"]["user_book_reads"]).cloned().unwrap_or_default());
        Ok(())
    }
}

impl Context {
    fn link(&self) -> Value {
        json!({ "bookId": self.book, "title": self.title })
    }

    fn long(&self) -> f64 {
        self.audio.map(|a| a.1).or(self.pages).or(self.book_pages).unwrap_or(0.)
    }
}

fn isbn(metadata: &Value) -> Option<String> {
    let bare = |s: &str| s.chars().filter(|c| !c.is_whitespace() && *c != '-').collect::<String>();
    let is = |s: &String| matches!(s.len(), 10 | 13) && s.bytes().all(|b| b.is_ascii_digit());
    if let Some(isbn) = metadata["isbn"].as_str().map(bare).filter(is) {
        return Some(isbn);
    }
    let all = ["identifier", "altIdentifier"].into_iter().flat_map(|k| match &metadata[k] { Value::Array(all) => all.iter().collect::<Vec<_>>(), Value::Null => Vec::new(), one => vec![one] });
    all.filter_map(|i| Some((i["scheme"].as_str().unwrap_or_default().to_lowercase(), i.as_str().or(i["value"].as_str())?))).find_map(|(scheme, value)| {
        let last = if value.contains("urn:") { value.rsplit(':').next().unwrap_or_default() } else { value.split_once(':').map_or(value, |v| v.1) };
        Some(bare(last)).filter(|n| scheme == "isbn" || value.to_lowercase().contains("isbn") || is(n))
    })
}

fn day(ms: u64) -> String {
    jiff::Timestamp::from_millisecond(ms as i64).unwrap_or_default().to_string()[..10].to_owned()
}

pub fn connect(account: Account) -> Answer<Account> {
    Client::new(&account)?;
    Ok(account)
}

pub fn progress(job: &Job) -> Answer<Value> {
    let client = Client::new(job.account)?;
    let mut c = client.shelved(job)?;
    client.set_status(&mut c, 2)?;
    let (now, of) = job.progress.unwrap_or((0., c.pages.unwrap_or(0.)));
    if of <= 0. {
        return Ok(c.link());
    }
    let (now, long) = (now.clamp(0., of), c.long());
    if long <= 0. {
        return Err(Fail::Unmatched("Hardcover has no page count for this book".into()));
    }
    let at = if now <= 0. { 0. } else { (now / of * long).round().clamp(1., long) };
    let field = if c.audio.is_some() { "progress_seconds" } else { "progress_pages" };
    let (own, _, read) = c.own.as_ref().expect("on the shelf");
    let since = read["started_at"].as_str().map_or_else(|| day(if job.book.created_at > 0 { job.book.created_at } else { crate::library::now() }), str::to_owned);
    let mut variables = json!({ "edition_id": c.audio.map(|a| a.0).or(c.edition), "started_at": since });
    variables[field] = (at as i64).into();
    let query = if let Some(id) = read["id"].as_i64() {
        variables["id"] = id.into();
        SET_READ
    } else {
        variables["user_book_id"] = (*own).into();
        ADD_READ
    };
    client.ask(&query.replace("FIELD", field), variables)?;
    if now >= of {
        client.set_status(&mut c, 3)?;
    }
    Ok(c.link())
}

pub fn pull(job: &Job) -> Answer<(Value, Option<There>)> {
    let c = Client::new(job.account)?.which(job)?;
    let read = c.own.as_ref().map(|o| &o.2);
    let now = read.and_then(|r| r[if c.audio.is_some() { "progress_seconds" } else { "progress_pages" }].as_f64()).unwrap_or(0.);
    if now <= 0. {
        return Ok((c.link(), None));
    }
    let of = c.long();
    if of <= 0. {
        return Err(Fail::Unmatched("Hardcover has no page count for this book".into()));
    }
    Ok((c.link(), Some(There { now: now.min(of), of, is_pages: c.audio.is_none() })))
}

struct Write {
    journal: Option<i64>,
    says: Value,
    hash: String,
    notes: Vec<String>,
}

fn entry(n: &Note, job: &Job, c: &Context) -> Value {
    let (at, of) = job.progress.unwrap_or((0., 0.));
    let of = if of > 0. { of } else { c.pages.unwrap_or(0.) };
    let page = n.page.filter(|p| *p > 0.).unwrap_or(at).clamp(0., if of > 0. { of } else { f64::MAX });
    let entry: Vec<&str> = [text(n), &n.note].into_iter().filter(|t| !t.is_empty()).collect();
    json!({
        "event": if n.note.is_empty() { "quote" } else { "note" },
        "entry": entry.join("\n\n━━━\n\n").trim(),
        "page": page as i64,
        "possible": if of > 0. { of } else { page.max(1.) } as i64,
        "percent": if of > 0. { page / of * 100. } else { 0. },
        "action_at": jiff::Timestamp::from_millisecond(n.updated_at.max(n.created_at) as i64).unwrap_or_default().strftime("%Y-%m-%dT%H:%M:%S+00:00").to_string(),
    })
}

/// A passage may be kept as a quote and as a note on it: then the note is enough.
fn told_once(notes: &[Note]) -> Vec<&Note> {
    static AT: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r":\d+").expect("a pattern of ours"));
    let key = |n: &Note| format!("{}|{}", AT.replace_all(&n.cfi, ""), text(n));
    let all: Vec<&Note> = highlights(notes).filter(|n| n.deleted_at.is_none()).collect();
    let noted: Vec<String> = all.iter().filter(|n| n.kind == "annotation" && !n.note.trim().is_empty()).map(|n| key(n)).collect();
    all.into_iter().filter(|n| n.kind == "annotation" && !n.note.trim().is_empty() || !noted.contains(&key(n))).collect()
}

pub fn notes(job: &Job) -> Answer<Done> {
    let all = told_once(job.notes);
    if all.is_empty() {
        return Ok(Done { says: "No annotations or excerpts to sync for this book.".into(), ..Done::default() });
    }
    let client = Client::new(job.account)?;
    let c = client.shelved(job)?;
    let file = job.dir.join("hardcover.json");
    let mut kept: Kept = load(&file).ok().flatten().unwrap_or_default();
    let mut writes: Vec<Write> = Vec::new();
    let (mut new, mut updated, mut same) = (0, 0, 0);
    for n in all {
        let says = entry(n, job, &c);
        if says["entry"] == "" {
            same += 1;
            continue;
        }
        let hash = crate::shared::md5(&says.to_string());
        let journal = kept.get(&n.id).map(|e| e.journal);
        if kept.get(&n.id).is_some_and(|e| e.hash == hash) {
            same += 1;
        } else if let Some(e) = kept.values().find(|e| journal.is_none() && e.hash == hash).cloned() {
            kept.insert(n.id.clone(), e);
            same += 1;
        } else if let Some(w) = writes.iter_mut().find(|w| journal.is_none() && w.journal.is_none() && w.hash == hash) {
            w.notes.push(n.id.clone());
            same += 1;
        } else {
            writes.push(Write { journal, says, hash, notes: vec![n.id.clone()] });
        }
    }
    let keep = |kept: &mut Kept, w: &Write, journal: i64| {
        w.notes.iter().for_each(|n| drop(kept.insert(n.clone(), Entry { journal, hash: w.hash.clone() })));
        let _ = store(&file, &*kept);
    };
    // One from another device looks new here: its entry is taken over. By the page first, as a passage may be marked twice.
    if writes.iter().any(|w| w.journal.is_none()) {
        let there = entries(&client, c.book)?;
        for by_page in [true, false] {
            writes.retain(|w| {
                let known: Vec<i64> = kept.values().map(|e| e.journal).collect();
                let twin = there.iter().find(|t| w.journal.is_none() && !known.contains(&t.0) && t.1 == w.says["event"] && t.2 == w.says["entry"] && (!by_page || t.3 == w.says["page"].as_f64()));
                if let Some(t) = twin {
                    keep(&mut kept, w, t.0);
                    same += 1;
                }
                twin.is_none()
            });
        }
    }
    while !writes.is_empty() {
        let some: Vec<Write> = writes.drain(..client.at_once().min(writes.len())).collect();
        let asked: Vec<Value> = some.iter().map(|w| {
            let mut v = w.says.clone();
            match w.journal {
                Some(id) => v["id"] = id.into(),
                None => (v["book_id"], v["edition_id"], v["privacy_setting_id"]) = (c.book.into(), json!(c.edition), client.privacy.into()),
            }
            json!({ "query": if w.journal.is_some() { SET_ENTRY } else { ADD_ENTRY }, "variables": v })
        }).collect();
        let got = client.post(&asked.into())?;
        let mut failed = None;
        for (i, w) in some.into_iter().enumerate() {
            let one = &got[i];
            let error = one["errors"].to_string().to_lowercase();
            match w.journal.or(one["data"]["insert_reading_journal"]["id"].as_i64()) {
                Some(id) if one["errors"].is_null() => {
                    if w.journal.is_some() { updated += 1 } else { new += 1 }
                    keep(&mut kept, &w, id);
                }
                // Deleted there: it is made anew.
                Some(_) if ["not found", "does not exist", "null value"].iter().any(|e| error.contains(e)) => writes.push(Write { journal: None, ..w }),
                _ => failed = Some(Fail::Other(one["errors"][0]["message"].as_str().unwrap_or("Hardcover insert_reading_journal returned no id").to_owned())),
            }
        }
        if let Some(failed) = failed {
            return Ok(Done { link: Some(c.link()), failed: Some(failed), ..Done::default() });
        }
    }
    let says = if new + updated == 0 { "No new Hardcover note changes to sync.".into() } else { format!("Hardcover synced: {new} new, {updated} updated, {same} unchanged") };
    Ok(Done { link: Some(c.link()), says, failed: None })
}

/// The reader's notes and quotes of a book: the entry's number, its kind, words and page.
fn entries(client: &Client, book: i64) -> Answer<Vec<(i64, Value, Value, Option<f64>)>> {
    let mut all = Vec::new();
    loop {
        let got = match client.ask(ENTRIES, json!({ "user_id": client.user, "book_id": book, "limit": 100, "offset": all.len() })) {
            // A token that may not read them: then only this device knows what it sent.
            Err(Fail::Other(e)) if e.contains("insufficient_scope") => return Ok(all),
            got => got?,
        };
        let rows = got["reading_journals"].as_array().map(Vec::len).unwrap_or(0);
        all.extend(got["reading_journals"].as_array().into_iter().flatten().map(|r| (r["id"].as_i64().unwrap_or(0), r["event"].clone(), Value::from(r["entry"].as_str().unwrap_or_default().trim()), r["metadata"]["position"]["value"].as_f64())));
        if rows < 100 {
            return Ok(all);
        }
    }
}

pub fn search(account: &Account, words: &str) -> Answer<Vec<Found>> {
    let rows = Client::new(account)?.find(words.trim())?;
    Ok(rows.iter().map(|b| {
        let all: Vec<(&str, &str)> = b["cached_contributors"].as_array().into_iter().flatten().filter_map(|c| Some((c["author"]["name"].as_str()?.trim(), c["contribution"].as_str().unwrap_or_default()))).collect();
        let author = |c: &&(&str, &str)| c.1.is_empty() || c.1.eq_ignore_ascii_case("author");
        let mut names: Vec<&str> = if all.iter().any(|c| author(&c)) { all.iter().filter(author).map(|c| c.0).collect() } else { all.iter().map(|c| c.0).collect() };
        names.dedup();
        let about = [Some(names.join(", ")), b["release_year"].as_i64().map(|y| y.to_string()), b["pages"].as_i64().map(|p| format!("{p} pages")), first(&b["editions"]).is_none().then(|| "Audiobook".to_owned())];
        Found {
            title: b["title"].as_str().unwrap_or_default().to_owned(),
            about: about.into_iter().flatten().filter(|t| !t.is_empty()).collect::<Vec<_>>().join(" · "),
            cover: b["cached_image"]["url"].as_str().map(str::to_owned),
            link: json!({ "bookId": b["id"], "title": b["title"] }),
        }
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_book_is_told_of_as_it_is_there() {
        assert_eq!(limits(r#""Free";r=8;t=42, "daily";r=0;t=51234"#), (Some(0), Some(51234)));
        assert_eq!(isbn(&json!({ "identifier": "urn:isbn:978-0-306-40615-7" })).as_deref(), Some("9780306406157"));
        assert_eq!(isbn(&json!({ "identifier": "urn:uuid:12", "altIdentifier": [{ "scheme": "ISBN", "value": "0306406152" }] })).as_deref(), Some("0306406152"));
        // The reader has it as an audiobook: how far goes there as time, and notes to the edition with pages.
        let book = json!({ "id": 5, "title": "T", "pages": 300, "user_books": [{ "id": 9, "status_id": 2, "edition": { "id": 71, "reading_format_id": 2, "audio_seconds": 3600 }, "user_book_reads": [{ "id": 3, "progress_seconds": 60 }] }] });
        let c = Client::context(&book, Some(&json!({ "id": 70, "pages": 280 })));
        assert_eq!((c.edition, c.pages, c.audio, c.long()), (Some(70), Some(280.), Some((71, 3600.)), 3600.));
        let note = |kind: &str, note: &str, cfi: &str| Note { id: note.into(), kind: kind.into(), cfi: cfi.into(), text: Some("Same".into()), note: note.into(), ..Note::default() };
        assert_eq!(told_once(&[note("excerpt", "", "epubcfi(/6/2!/4/2,/1:0,/1:9)"), note("annotation", "mine", "epubcfi(/6/2!/4/2,/1:0,/1:8)"), note("excerpt", "", "epubcfi(/6/4!/4)")]).len(), 2);
    }
}
