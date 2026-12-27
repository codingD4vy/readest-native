//! Audiobookshelf: its audiobooks, podcasts and ebooks on this shelf, played from there or downloaded, with one place on
//! both sides (Readest's services/audiobookshelf).

pub mod remote;

use crate::{
    Result,
    audiobook::{Chapter, player::Track},
    flow::{self, What},
    kosync::Progress,
    library::{Book, Shared, lock, now},
    shared::md5,
    web::{self, encoded},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{collections::{HashMap, HashSet}, fs, io::{Read, Write}, path::{Path, PathBuf}, sync::{Arc, Mutex}, thread};

/// What the log calls it.
const FLOW: &str = "audiobookshelf";
const PAGE: usize = 100;
const AT_ONCE: usize = 8;
const PLAYS: [&str; 6] = ["audio/mpeg", "audio/mp4", "audio/aac", "audio/ogg", "audio/flac", "audio/webm"];
/// More than this wasn't listened to at one stretch between two reports.
const LISTENED: f64 = 60.0;

/// What the reader's BookOrbit goes by, which is asked the same way (`homes::books`).
pub const ORBIT: &str = "bookorbit";

/// Readest's settings of a server.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Server {
    pub id: String,
    pub name: String,
    pub url: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    pub server_version: Option<String>,
    /// Those that are on the shelf; all without it.
    pub library_ids: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_synced_at: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub disabled: bool,
    pub allow_self_signed_cert: bool,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            id: String::new(), name: String::new(), url: String::new(), username: None, password: None, access_token: None, refresh_token: None, server_version: None, library_ids: None, last_synced_at: None,
            disabled: false, allow_self_signed_cert: true, rest: Map::new(),
        }
    }
}

/// What a server goes by on every device.
pub fn id_of(url: &str) -> String {
    md5(&format!("abs:{}", url.trim().to_lowercase()))
}

/// Where a book of the shelf is: on which server, what it is there, and whether it is the ebook beside an audiobook.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub server: String,
    pub item: String,
    pub beside: bool,
}

impl Source {
    pub fn of(book: &Book) -> Option<Self> {
        let at = book.meta("absSource")?.as_str()?;
        let beside = at.strip_prefix("abs-ebook://");
        let (server, item) = beside.or_else(|| at.strip_prefix("abs://"))?.split_once('/')?;
        (!server.is_empty() && !item.is_empty()).then(|| Self { server: server.into(), item: item.into(), beside: beside.is_some() })
    }

    fn told(&self) -> String {
        format!("{}://{}/{}", if self.beside { "abs-ebook" } else { "abs" }, self.server, self.item)
    }
}

/// `podcast`, `ebook`, or nothing for an audiobook.
pub fn media(book: &Book) -> &str {
    book.meta("absMediaType").and_then(Value::as_str).unwrap_or_default()
}

/// How many episodes a podcast has.
pub fn episodes(book: &Book) -> u64 {
    book.meta("absEpisodeCount").and_then(Value::as_u64).unwrap_or(0)
}

/// One that asks a server, and keeps the tokens it gets.
pub struct Client {
    pub server: Mutex<Server>,
    library: Option<Shared>,
    /// One of them asks for new tokens, the others wait for it.
    anew: Mutex<()>,
}

struct Got {
    status: u16,
    body: Value,
}

impl Client {
    /// With no library what it learns isn't kept.
    pub fn new(server: Server, library: Option<Shared>) -> Self {
        Self { server: Mutex::new(server), library, anew: Mutex::new(()) }
    }

    pub fn of(book: &Book, library: &Shared) -> Result<(Self, Source)> {
        let missing = "Audiobookshelf server not found";
        let source = Source::of(book).ok_or(missing)?;
        let server = lock(library).settings().abs_servers.iter().find(|s| s.id == source.server).cloned().ok_or(missing)?;
        Ok((Self::new(server, Some(library.clone())), source))
    }

    fn now(&self) -> Server {
        self.server.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn keep(&self, change: impl Fn(&mut Server)) {
        let id = {
            let mut own = self.server.lock().unwrap_or_else(|e| e.into_inner());
            change(&mut own);
            own.id.clone()
        };
        if let Some(library) = &self.library {
            lock(library).set(|s| s.abs_servers.iter_mut().filter(|s| s.id == id).for_each(change));
        }
    }

    fn answer(&self, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&Value>) -> Result<ureq::http::Response<ureq::Body>> {
        let s = self.now();
        let mut request = ureq::http::Request::builder().method(method).uri(format!("{}{path}", s.url.trim_end_matches('/')));
        if let Some(token) = &s.access_token {
            request = request.header("authorization", format!("Bearer {token}"));
        }
        let own = s.rest.get("customHeaders").and_then(Value::as_object).into_iter().flatten().filter_map(|(k, v)| Some((k.as_str(), v.as_str()?)));
        let request = own.chain(headers.iter().copied()).fold(request, |r, (k, v)| r.header(k, v));
        let agent = web::agent(s.allow_self_signed_cert);
        match body {
            Some(body) => agent.run(request.header("content-type", "application/json").body(body.to_string()).map_err(|e| e.to_string())?),
            None => agent.run(request.body(()).map_err(|e| e.to_string())?),
        }.map_err(|e| e.to_string())
    }

    /// A file of the server that is read as if it were here.
    pub fn file(self: &Arc<Self>, path: String) -> Result<remote::Remote> {
        let own = self.clone();
        remote::Remote::open(Arc::new(move |range| own.good("GET", &path, &[("range", range)], None)))
    }

    /// The same, signed in anew where that is asked for.
    fn good(&self, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&Value>) -> Result<ureq::http::Response<ureq::Body>> {
        let was = self.now().access_token;
        let mut got = self.answer(method, path, headers, body)?;
        if got.status() == 401 {
            {
                let _one = self.anew.lock().unwrap_or_else(|e| e.into_inner());
                if self.now().access_token == was {
                    self.sign_in_again()?;
                }
            }
            got = self.answer(method, path, headers, body)?;
        }
        match got.status().as_u16() {
            200..300 => Ok(got),
            status => Err(format!("{} request to {path} failed with status {status}", self.name())),
        }
    }

    fn read(mut got: ureq::http::Response<ureq::Body>) -> Got {
        let text = got.body_mut().with_config().limit(256 << 20).read_to_string().unwrap_or_default();
        Got { status: got.status().as_u16(), body: serde_json::from_str(&text).unwrap_or_default() }
    }

    fn name(&self) -> &'static str {
        if self.now().id == ORBIT { "BookOrbit" } else { "Audiobookshelf" }
    }

    pub(crate) fn ask(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        self.good(method, path, &[("accept", "application/json")], body).map(|got| Self::read(got).body)
    }

    fn sign_in_again(&self) -> Result<()> {
        let s = self.now();
        if let Some(token) = s.refresh_token.as_deref().filter(|t| !t.is_empty())
            && let Ok(got) = self.answer("POST", "/auth/refresh", &[("x-refresh-token", token)], None).map(Self::read)
            && got.status == 200 && let Some(new) = got.body["user"]["accessToken"].as_str() {
            let refresh = got.body["user"]["refreshToken"].as_str().map(str::to_owned);
            self.keep(|s| {
                s.access_token = Some(new.to_owned());
                s.refresh_token = refresh.clone().or(s.refresh_token.take());
            });
            return Ok(());
        }
        self.sign_in()
    }

    pub fn sign_in(&self) -> Result<()> {
        let s = self.now();
        let (Some(name), Some(password)) = (&s.username, &s.password) else { return Err(format!("Sign in to {} again", self.name())) };
        // Not with the old token.
        self.server.lock().unwrap_or_else(|e| e.into_inner()).access_token = None;
        let got = Self::read(self.answer("POST", if s.id == ORBIT { "/api/v1/auth/login" } else { "/login" }, &[], Some(&json!({ "username": name, "password": password })))?);
        if got.status != 200 {
            return Err(format!("{} refused the username or password (status {})", self.name(), got.status));
        }
        let text = |v: &Value| v.as_str().map(str::to_owned);
        let user = &got.body["user"];
        let (token, refresh, version) = (text(&user["accessToken"]).or(text(&user["token"])).or(text(&got.body["accessToken"])), text(&user["refreshToken"]), text(&got.body["serverSettings"]["version"]));
        self.keep(|s| (s.access_token, s.refresh_token, s.server_version) = (token.clone(), refresh.clone(), version.clone()));
        Ok(())
    }

    /// The libraries whose books can be here: what each is called by, and its name.
    pub fn libraries(&self) -> Result<Vec<(String, String)>> {
        let all = self.ask("GET", "/api/libraries", None)?;
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        Ok(all["libraries"].as_array().into_iter().flatten().filter(|l| matches!(l["mediaType"].as_str(), Some("book" | "podcast"))).map(|l| (text(&l["id"]), text(&l["name"]))).collect())
    }

    pub fn item(&self, id: &str) -> Result<Value> {
        self.ask("GET", &format!("/api/items/{}?expanded=1", encoded(id)), None)
    }

    fn items(&self, library: &str) -> Result<Vec<Value>> {
        let mut all: Vec<Value> = Vec::new();
        for page in 0.. {
            let got = self.ask("GET", &format!("/api/libraries/{library}/items?limit={PAGE}&page={page}"), None)?;
            let some = got["results"].as_array().cloned().unwrap_or_default();
            let (empty, total) = (some.is_empty(), got["total"].as_u64().unwrap_or(0) as usize);
            all.extend(some);
            if all.len() >= total {
                break;
            }
            if empty {
                return Err(format!("Audiobookshelf library {library} returned empty page {page} ({}/{total})", all.len()));
            }
        }
        // What the list leaves out of some of them.
        let wanting: Mutex<Vec<usize>> = Mutex::new((0..all.len()).filter(|&i| {
            let item = &all[i];
            item["mediaType"] == "book" && (tracks(item) == 0 && item["media"]["ebookFile"].is_null() || item["media"]["metadata"]["seriesName"].as_str().is_some_and(|s| s.contains(", ")))
        }).collect());
        let ids: Vec<String> = all.iter().map(|i| i["id"].as_str().unwrap_or_default().to_owned()).collect();
        let whole = Mutex::new(Vec::new());
        thread::scope(|scope| for _ in 0..AT_ONCE {
            scope.spawn(|| loop {
                let Some(i) = wanting.lock().unwrap().pop() else { break };
                let got = self.item(&ids[i]);
                whole.lock().unwrap().push((i, got));
            });
        });
        for (i, got) in whole.into_inner().unwrap() {
            all[i] = got?;
        }
        Ok(all)
    }

    /// How far everything there is heard and read.
    pub fn progress(&self) -> Result<Vec<Value>> {
        Ok(self.ask("GET", "/api/me", None)?["mediaProgress"].as_array().cloned().unwrap_or_default())
    }

    fn cover(&self, id: &str) -> Option<Vec<u8>> {
        self.picture(&format!("/api/items/{}/cover", encoded(id)))
    }

    pub(crate) fn picture(&self, path: &str) -> Option<Vec<u8>> {
        let mut got = self.good("GET", path, &[("accept", "image/*")], None).ok()?;
        got.body_mut().with_config().limit(32 << 20).read_to_vec().ok()
    }

    /// Puts a file of the server here. `told` hears how much of it came, and stops it by saying false.
    pub(crate) fn fetch(&self, path: &str, to: &Path, told: &mut dyn FnMut(u64) -> bool) -> Result<()> {
        let bad = |e: std::io::Error| format!("The download broke off: {e}");
        let mut got = self.good("GET", path, &[], None)?;
        let all: Option<u64> = got.headers().get("content-length").and_then(|v| v.to_str().ok()?.parse().ok());
        let part = to.with_extension("part");
        let mut file = fs::File::create(&part).map_err(bad)?;
        let mut from = got.body_mut().with_config().limit(u64::MAX).reader();
        let (mut buffer, mut sum) = (vec![0; 1 << 16], 0u64);
        loop {
            let n = from.read(&mut buffer).map_err(bad)?;
            if n == 0 { break }
            file.write_all(&buffer[..n]).map_err(bad)?;
            sum += n as u64;
            if !told(sum) {
                return Err("Download cancelled".into());
            }
        }
        if all.is_some_and(|all| sum < all) {
            return Err("The download broke off".into());
        }
        fs::rename(&part, to).map_err(bad)
    }
}

fn tracks(item: &Value) -> u64 {
    let m = &item["media"];
    m["numAudioFiles"].as_u64().or(m["numTracks"].as_u64()).or(m["tracks"].as_array().map(|t| t.len() as u64)).unwrap_or(0)
}

fn words(all: &Value) -> Vec<String> {
    let mut seen = HashSet::new();
    all.as_array().into_iter().flatten().filter_map(Value::as_str).map(|s| s.trim().to_owned()).filter(|s| !s.is_empty() && seen.insert(s.clone())).collect()
}

fn series(item: &Value) -> (Option<String>, Option<f64>) {
    let meta = &item["media"]["metadata"];
    let number = |v: Option<&str>| {
        let digits: String = v?.trim().chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
        digits.parse::<f64>().ok()
    };
    let all: Vec<&Value> = match &meta["series"] { Value::Array(all) => all.iter().collect(), Value::Object(_) => vec![&meta["series"]], _ => Vec::new() };
    if let Some(first) = all.into_iter().find(|s| s["name"].as_str().is_some_and(|n| !n.trim().is_empty())) {
        return (first["name"].as_str().map(|n| n.trim().to_owned()), number(first["sequence"].as_str()));
    }
    let Some(raw) = meta["seriesName"].as_str().map(str::trim).filter(|s| !s.is_empty()) else { return (None, None) };
    // "Name #2, Other Name #5"
    if let Some((name, rest)) = raw.split_once(" #") && let Some(n) = number(rest.split([',', ' ']).next()) {
        return (Some(name.trim().to_owned()), Some(n));
    }
    (Some(raw.to_owned()), None)
}

/// When a book, or an episode, was last heard here: by its hash, and the episode's id after a colon.
#[derive(Default)]
struct Played(HashMap<String, u64>);

impl Played {
    fn file(library: &Shared) -> PathBuf {
        lock(library).dir().join("audiobookshelf.json")
    }

    fn open(library: &Shared) -> Self {
        Self(crate::library::load(&Self::file(library)).ok().flatten().unwrap_or_default())
    }

    fn at(&self, key: &str) -> u64 {
        self.0.get(key).copied().unwrap_or(0)
    }

    fn note(library: &Shared, key: &str) {
        static ONE: Mutex<()> = Mutex::new(());
        let _one = ONE.lock();
        let mut all = Self::open(library);
        all.0.insert(key.to_owned(), now());
        if let Err(e) = crate::library::store(&Self::file(library), &all.0) {
            eprintln!("{e}");
        }
    }
}

/// The rows of the shelf that are new or others, and which are gone from the server.
fn compared(server: &str, items: &[Value], progress: &[Value], shelf: &[Arc<Book>], played: &Played) -> (Vec<Book>, Vec<String>) {
    let heard: HashMap<&str, &Value> = progress.iter().filter_map(|p| Some((p["libraryItemId"].as_str()?, p))).collect();
    let here: HashMap<String, &Arc<Book>> = shelf.iter().filter_map(|b| Some((Source::of(b).filter(|s| s.server == server)?.told(), b))).collect();
    let (mut new, mut seen) = (Vec::new(), HashSet::new());
    for item in items {
        let Some(id) = item["id"].as_str() else { continue };
        let podcast = item["mediaType"] == "podcast";
        let audio = !podcast && tracks(item) > 0;
        let has_ebook = !item["media"]["ebookFile"].is_null() || item["media"]["ebookFormat"].as_str().is_some_and(|f| !f.is_empty());
        if !podcast && !audio && item["media"]["ebookFile"].is_null() {
            continue;
        }
        let at = |beside| Source { server: server.into(), item: id.into(), beside }.told();
        let rows = if podcast { vec![(at(false), "podcast")] } else if audio {
            [Some((at(false), "")), has_ebook.then(|| (at(true), "ebook"))].into_iter().flatten().collect()
        } else {
            // Its audio is gone, the ebook that was beside it stays that row.
            let beside = here.get(&at(true)).is_some_and(|b| b.deleted_at.is_none());
            vec![(at(beside), "ebook")]
        };
        for (path, kind) in rows {
            seen.insert(path.clone());
            let meta = &item["media"]["metadata"];
            let text = |key: &str| meta[key].as_str().unwrap_or_default().to_owned();
            let old = here.get(&path);
            let mut b = old.map_or_else(|| Book { hash: md5(&path), format: "ABS".into(), created_at: now(), ..Book::default() }, |b| (***b).clone());
            let mut all = b.metadata.as_ref().and_then(Value::as_object).cloned().unwrap_or_default();
            // What the reader wrote themselves stays.
            if b.metadata_updated_at.is_none() {
                b.title = Some(text("title")).filter(|t| !t.is_empty()).unwrap_or("Untitled".into());
                b.author = text(if podcast { "author" } else { "authorName" });
                b.source_title = Some(b.title.clone());
                b.tags = Some(words(&item["media"]["tags"])).filter(|t| !t.is_empty());
                let (name, index) = if podcast { (None, None) } else { series(item) };
                let subjects = words(&meta["genres"]);
                for (key, value) in [("title", Some(json!(b.title))), ("author", Some(json!(b.author))), ("series", name.map(Value::from)), ("seriesIndex", index.map(Value::from)), ("subject", (!subjects.is_empty()).then(|| json!(subjects)))] {
                    match value { Some(v) => all.insert(key.into(), v), None => all.remove(key) };
                }
                all.insert("language".into(), text("language").into());
            }
            let duration = item["media"]["duration"].as_f64().filter(|_| kind.is_empty());
            let count = podcast.then(|| item["media"]["numEpisodes"].as_u64().or(item["media"]["episodes"].as_array().map(|e| e.len() as u64)).unwrap_or(0));
            for (key, value) in [("absSource", Some(json!(path))), ("absMediaType", (!kind.is_empty()).then(|| json!(kind))), ("absEpisodeCount", count.map(Value::from)), ("absDuration", duration.map(Value::from))] {
                match value { Some(v) => all.insert(key.into(), v), None => all.remove(key) };
            }
            (b.metadata, b.duration, b.deleted_at) = (Some(all.into()), duration, None);
            if let Some(p) = heard.get(id).filter(|_| kind.is_empty()) && played.at(&b.hash) <= p["lastUpdate"].as_u64().unwrap_or(0) {
                b.progress = Some((p["currentTime"].as_f64().unwrap_or(0.0).round(), p["duration"].as_f64().unwrap_or(0.0).round()));
            }
            if old.is_none_or(|old| **old != b.clone().into()) {
                b.touch();
                new.push(b);
            }
        }
    }
    let gone = here.iter().filter(|(path, b)| !seen.contains(*path) && b.deleted_at.is_none()).map(|(_, b)| b.hash.clone()).collect();
    (new, gone)
}

/// Has the shelf show what is on a server.
pub fn sync(library: &Shared, server: &Server) -> Result<()> {
    let done = synced(library, server);
    flow::log(FLOW, true, What::Books, None, done.clone().map(|()| 0));
    done
}

fn synced(library: &Shared, server: &Server) -> Result<()> {
    let client = Client::new(server.clone(), Some(library.clone()));
    let mut items = Vec::new();
    for (id, _) in client.libraries()?.into_iter().filter(|l| server.library_ids.as_ref().is_none_or(|of| of.contains(&l.0))) {
        items.extend(client.items(&id)?);
    }
    let progress = client.progress()?;
    let compare = || {
        let played = Played::open(library);
        let shelf = lock(library).rows().to_vec();
        compared(&server.id, &items, &progress, &shelf, &played)
    };
    let (new, gone) = compare();
    // The covers first, so that no book comes without its own.
    let shelf = lock(library).rows().to_vec();
    let of_it = shelf.iter().map(|b| &**b).filter(|b| b.deleted_at.is_none()).chain(&new).filter_map(|b| Some((b.hash.clone(), Source::of(b).filter(|s| s.server == server.id)?.item)));
    let wanted = Mutex::new(of_it.filter(|b| !lock(library).cover_path(&b.0).exists()).collect::<HashMap<_, _>>().into_iter().collect::<Vec<_>>());
    let covers = Mutex::new(HashMap::new());
    thread::scope(|scope| for _ in 0..AT_ONCE {
        scope.spawn(|| loop {
            let Some((hash, item)) = wanted.lock().unwrap().pop() else { break };
            let Some(cover) = client.cover(&item) else { continue };
            let dir = lock(library).book_dir(&hash);
            if fs::create_dir_all(&dir).is_ok() && let Some(id) = crate::library::save_cover(&dir, &cover) {
                covers.lock().unwrap().insert(hash, id);
            }
        });
    });
    let covers = covers.into_inner().unwrap();
    // Something may have been heard meanwhile.
    let (new, gone) = if new.is_empty() && gone.is_empty() { (new, gone) } else { compare() };
    for (hash, id) in &covers {
        lock(library).update(hash, |b| b.cover_hash = Some(id.clone()));
    }
    let mut all = lock(library);
    all.put_streamed(new.into_iter().map(|b| Book { cover_hash: covers.get(&b.hash).cloned().or(b.cover_hash.clone()), ..b }).collect(), &gone);
    all.set(|s| s.abs_servers.iter_mut().filter(|s| s.id == server.id).for_each(|s| s.last_synced_at = Some(now())));
    Ok(())
}

/// The books of a server that is no longer wanted leave the shelf.
pub fn forget(library: &Shared, id: &str) {
    let mut all = lock(library);
    let gone: Vec<String> = all.rows().iter().filter(|b| b.deleted_at.is_none() && Source::of(b).is_some_and(|s| s.server == id)).map(|b| b.hash.clone()).collect();
    all.put_streamed(Vec::new(), &gone);
}

/// An episode of a podcast.
#[derive(Clone, Debug, PartialEq)]
pub struct Episode {
    pub id: String,
    pub title: String,
    pub published_at: Option<u64>,
    pub duration: f64,
    /// How much of it was heard, from 0 to 1.
    pub heard: f64,
}

/// The newest first.
pub fn episodes_of(library: &Shared, book: &Book) -> Result<Vec<Episode>> {
    let (client, source) = Client::of(book, library)?;
    let (item, progress) = (client.item(&source.item)?, client.progress()?);
    let mut all: Vec<Episode> = item["media"]["episodes"].as_array().into_iter().flatten().filter_map(|e| {
        let id = e["id"].as_str()?.to_owned();
        let heard = progress.iter().find(|p| p["libraryItemId"] == source.item && p["episodeId"] == *id).map_or(0.0, |p| {
            let part = p["currentTime"].as_f64().unwrap_or(0.0) / p["duration"].as_f64().filter(|d| *d > 0.0).unwrap_or(f64::MAX);
            if p["isFinished"] == true || part >= 0.99 { 1.0 } else { part }
        });
        Some(Episode { title: e["title"].as_str().unwrap_or_default().into(), published_at: e["publishedAt"].as_u64(), duration: e["duration"].as_f64().or(e["audioTrack"]["duration"].as_f64()).unwrap_or(0.0), id, heard })
    }).collect();
    all.sort_by_key(|e| std::cmp::Reverse(e.published_at.unwrap_or(0)));
    Ok(all)
}

/// Tells the server what is heard: up to where, whether it was jumped there and not listened to, and whether nothing more comes.
pub type Teller = Box<dyn FnMut(f64, bool, bool) + Send>;

/// What is needed to play something of a server.
pub struct Tape {
    pub title: String,
    pub author: String,
    pub tracks: Vec<Track>,
    /// Where each is: an address on the server, or a file here.
    pub paths: Vec<String>,
    pub here: bool,
    pub chapters: Vec<Chapter>,
    pub duration: f64,
    pub at: f64,
    pub teller: Teller,
    pub client: Arc<Client>,
}

fn folder(library: &Shared, hash: &str) -> PathBuf {
    lock(library).book_dir(hash).join("abs-offline")
}

fn chapters(all: &Value) -> Vec<Chapter> {
    let mut all: Vec<Chapter> = all.as_array().into_iter().flatten().map(|c| Chapter { title: c["title"].as_str().unwrap_or_default().into(), start: c["start"].as_f64().unwrap_or(0.0), end: c["end"].as_f64().unwrap_or(0.0) }).collect();
    all.sort_by(|a, b| a.start.total_cmp(&b.start));
    all
}

fn tapes(all: &Value) -> (Vec<Track>, Vec<String>) {
    let ending = |t: &Value| {
        let name = t["metadata"]["filename"].as_str().or(t["title"].as_str()).unwrap_or_default();
        name.rsplit_once('.').map_or_else(|| match t["mimeType"].as_str() { Some("audio/mpeg") => "mp3", Some("audio/flac") => "flac", Some("audio/ogg") => "ogg", _ => "m4b" }.to_owned(), |n| n.1.to_lowercase())
    };
    let mut all: Vec<(Track, String)> = all.as_array().into_iter().flatten().map(|t| {
        (Track { start: t["startOffset"].as_f64().unwrap_or(0.0), duration: t["duration"].as_f64().unwrap_or(0.0), ending: ending(t) }, t["contentUrl"].as_str().unwrap_or_default().to_owned())
    }).collect();
    all.sort_by(|a, b| a.0.start.total_cmp(&b.0.start));
    all.into_iter().unzip()
}

/// Opens a book, or an episode of it. What is downloaded plays also when the server can't be reached.
pub fn open(library: &Shared, book: &Book, episode: Option<&str>) -> Result<Tape> {
    let (client, source) = Client::of(book, library)?;
    let client = Arc::new(client);
    let kept: Option<Value> = episode.is_none().then(|| crate::library::load(&folder(library, &book.hash).join("manifest.json")).ok().flatten()).flatten();
    let (mut title, mut author) = (book.title.clone(), book.author.clone());
    let here = kept.is_some();
    let of = match (kept, episode) {
        (Some(kept), _) => kept,
        (None, Some(id)) => {
            let item = client.item(&source.item)?;
            let e = item["media"]["episodes"].as_array().into_iter().flatten().find(|e| e["id"] == id && !e["audioTrack"].is_null()).cloned().ok_or("Episode not found")?;
            title = e["title"].as_str().unwrap_or_default().into();
            author = item["media"]["metadata"]["title"].as_str().unwrap_or(&book.title).into();
            json!({ "duration": e["duration"].as_f64().or(e["audioTrack"]["duration"].as_f64()), "chapters": e["chapters"], "tracks": [e["audioTrack"]] })
        }
        (None, None) => client.item(&source.item)?["media"].clone(),
    };
    let (tracks, mut paths) = tapes(&of["tracks"]);
    if tracks.is_empty() {
        return Err("There is nothing to play".into());
    }
    if here {
        paths.iter_mut().for_each(|p| *p = folder(library, &book.hash).join(&*p).to_string_lossy().into_owned());
    }
    let duration = of["duration"].as_f64().filter(|d| *d > 0.0).unwrap_or_else(|| tracks.iter().map(|t| t.duration).sum());
    let key = episode.map_or(book.hash.clone(), |e| format!("{}:{e}", book.hash));
    let own = if episode.is_none() { book.progress.map_or(0.0, |p| p.0) } else { 0.0 };
    let teller = Session { client: client.clone(), library: library.clone(), key: key.clone(), session: Arc::default(), last: own, duration };
    let mut at = own;
    match teller.begin(&source.item, episode) {
        Ok((theirs, since)) => if episode.is_some() || Played::open(library).at(&key) <= since { at = theirs },
        Err(_) if here => {}
        Err(e) => return Err(e),
    }
    Ok(Tape { title, author, tracks, paths, here, chapters: chapters(&of["chapters"]), duration, at, teller: { let mut own = Session { last: at, ..teller }; Box::new(move |at, jumped, ends| own.tell(at, jumped, ends)) }, client })
}

/// Tells the server what is heard, as its own apps do.
struct Session {
    client: Arc<Client>,
    library: Shared,
    key: String,
    session: Arc<Mutex<Option<String>>>,
    last: f64,
    duration: f64,
}

impl Session {
    /// Where the server has it, and since when.
    fn begin(&self, item: &str, episode: Option<&str>) -> Result<(f64, u64)> {
        // The same for this device each time.
        let device = md5(&lock(&self.library).dir().to_string_lossy());
        let path = format!("/api/items/{}/play{}", encoded(item), episode.map(|e| format!("/{}", encoded(e))).unwrap_or_default());
        let got = self.client.ask("POST", &path, Some(&json!({ "deviceInfo": { "clientName": "Readest", "deviceId": device }, "supportedMimeTypes": PLAYS, "mediaPlayer": "html5" })))?;
        *self.session.lock().unwrap() = got["id"].as_str().map(str::to_owned);
        let since = self.client.progress()?.iter().find(|p| p["libraryItemId"] == item && p["episodeId"].as_str().filter(|e| !e.is_empty()) == episode).and_then(|p| p["lastUpdate"].as_u64()).unwrap_or(0);
        Ok((got["currentTime"].as_f64().unwrap_or(0.0), since))
    }

    /// `jumped`: it wasn't listened to up to there. `ends`: nothing more comes.
    fn tell(&mut self, at: f64, jumped: bool, ends: bool) {
        let listened = if jumped { 0.0 } else { (at - self.last).clamp(0.0, LISTENED) };
        self.last = at;
        let session = if ends { self.session.lock().unwrap().take() } else { self.session.lock().unwrap().clone() };
        let (client, library, key, duration) = (self.client.clone(), self.library.clone(), self.key.clone(), self.duration);
        let title = lock(&library).book(key.split(':').next().unwrap_or_default()).map(|b| b.title.clone()).unwrap_or_default();
        thread::spawn(move || {
            Played::note(&library, &key);
            let Some(id) = session else { return };
            let said = json!({ "currentTime": at, "timeListened": listened, "duration": duration });
            let done = client.ask("POST", &format!("/api/session/{id}/{}", if ends { "close" } else { "sync" }), Some(&said));
            flow::told(FLOW, false, What::Progress, Some(&title), &done);
            if let Err(e) = done {
                eprintln!("{e}");
            }
        });
    }
}

/// Gets a book here whole, to be heard or read without the server. `told` hears how much of it is there, from 0 to 1.
pub fn download(library: &Shared, book: &Book, told: &mut dyn FnMut(f32) -> bool) -> Result<()> {
    let done = downloaded(library, book, told);
    flow::told(FLOW, true, What::Books, Some(&book.title), &done);
    done
}

fn downloaded(library: &Shared, book: &Book, told: &mut dyn FnMut(f32) -> bool) -> Result<()> {
    let (client, source) = Client::of(book, library)?;
    if media(book) == "ebook" {
        let (dir, to) = { let l = lock(library); (l.book_dir(&book.hash), l.book_path(book)) };
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let all = client.item(&source.item)?["media"]["ebookFile"]["metadata"]["size"].as_u64().unwrap_or(0).max(1);
        client.fetch(&format!("/api/items/{}/ebook", encoded(&source.item)), &to, &mut |n| told((n as f32 / all as f32).min(1.0)))?;
    } else {
        let item = client.item(&source.item)?;
        let mut all = item["media"]["tracks"].as_array().cloned().filter(|t| !t.is_empty()).ok_or("Nothing to download")?;
        let dir = folder(library, &book.hash);
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let size = |t: &Value| t["metadata"]["size"].as_u64().unwrap_or(0);
        let (whole, mut done) = (all.iter().map(size).sum::<u64>().max(1), 0);
        for (i, t) in all.iter_mut().enumerate() {
            let name = t["metadata"]["filename"].as_str().or(t["title"].as_str()).unwrap_or("track");
            let name = format!("{}-{}", i + 1, crate::cloud::safe_name(name));
            if !dir.join(&name).exists() {
                client.fetch(t["contentUrl"].as_str().unwrap_or_default(), &dir.join(&name), &mut |n| told(((done + n) as f32 / whole as f32).min(1.0)))?;
            }
            done += size(t);
            t["contentUrl"] = name.into();
        }
        let sum: f64 = all.iter().filter_map(|t| t["duration"].as_f64()).sum();
        crate::library::store(&dir.join("manifest.json"), &json!({ "itemId": source.item, "duration": item["media"]["duration"].as_f64().unwrap_or(sum), "chapters": item["media"]["chapters"], "tracks": all }))?;
    }
    lock(library).update(&book.hash, |b| b.downloaded_at = Some(now()));
    Ok(())
}

/// Where the server has an ebook: a CFI, or only how much of it is read.
pub fn place(library: &Shared, book: &Book) -> Result<Option<Progress>> {
    let (client, source) = Client::of(book, library)?;
    let all = client.progress()?;
    let Some(p) = all.iter().find(|p| p["libraryItemId"] == source.item && p["episodeId"].as_str().is_none_or(str::is_empty)) else { return Ok(None) };
    let part = p["ebookProgress"].as_f64().filter(|p| *p > 0.0).map(|p| p.min(1.0));
    let cfi = p["ebookLocation"].as_str().filter(|l| l.starts_with("epubcfi(")).map(str::to_owned);
    if cfi.is_none() && part.is_none() {
        return Ok(None);
    }
    Ok(Some(Progress { progress: cfi, percentage: part, timestamp: p["lastUpdate"].as_u64().map(|t| t / 1000), device: Some("Audiobookshelf".into()), device_id: None }))
}

pub fn put(library: &Shared, book: &Book, cfi: &str, part: f64) -> Result<()> {
    let (client, source) = Client::of(book, library)?;
    let part = part.clamp(0.0, 1.0);
    let mut said = json!({ "ebookLocation": cfi, "ebookProgress": part });
    // Beside an audiobook that is how far that is heard.
    if !source.beside {
        said["progress"] = part.into();
    }
    client.ask("PATCH", &format!("/api/me/progress/{}", encoded(&source.item)), Some(&said)).map(drop)
}

#[cfg(test)]
mod tests;
