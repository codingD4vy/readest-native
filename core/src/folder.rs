//! The library in a folder of the reader's own server: WebDAV, or a bucket that speaks S3. The files there are those that
//! Readest writes (its services/sync/file), so both can share them:
//!
//! ```text
//! Readest/library.json                  the rows of all books, and which of their files are there
//! Readest/books/HASH/config.json        a book's place and notes
//! Readest/books/HASH/cover.png
//! Readest/books/HASH/TITLE.epub
//! Readest/fonts.json                    the reader's own fonts, whose files are in Readest/fonts
//! ```

mod dav;
pub mod drives;
mod fonts;
mod s3;

use crate::{
    cloud::safe_name,
    formats,
    library::{Book, Config, Note, Shared, lock, now},
    reader::Ask,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fs,
    path::Path,
    sync::{Mutex, mpsc, atomic::{AtomicBool, AtomicUsize, Ordering}},
    thread,
};

const HOME: &str = "/Readest";
const INDEX: &str = "library.json";
/// So many books at once.
const AT_ONCE: usize = 4;

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    /// The name or the password isn't right any more.
    Refused,
    Missing,
    /// A folder it was to go into is gone.
    Conflict,
    Offline(String),
    Other(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused => f.write_str("Authentication failed. Reconnect in Settings."),
            Self::Missing => f.write_str("Remote resource not found"),
            Self::Conflict => f.write_str("Sync failed (status 409)"),
            Self::Offline(_) => f.write_str("Network error"),
            Self::Other(why) => f.write_str(why),
        }
    }
}

type Answer<T> = Result<T, Trouble>;

impl Trouble {
    fn of(status: u16) -> Self {
        match status {
            401 | 403 => Self::Refused,
            404 => Self::Missing,
            409 => Self::Conflict,
            408 | 429 | 500.. => Self::Offline(format!("status {status}")),
            _ => Self::Other(format!("Sync failed (status {status})")),
        }
    }
}

/// How large a file there is, and a sign that is another once it changed, where the server gives one.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Head {
    pub size: Option<u64>,
    pub etag: Option<String>,
}

pub struct Entry {
    pub name: String,
    pub is_folder: bool,
}

/// What is asked of a server. A path begins with a slash, at the folder the reader chose.
pub trait Place: Send + Sync {
    /// None where there is no such file.
    fn read(&self, path: &str) -> Answer<Option<Vec<u8>>>;
    fn head(&self, path: &str) -> Answer<Option<Head>>;
    fn list(&self, path: &str) -> Answer<Vec<Entry>>;
    fn write(&self, path: &str, body: &[u8], kind: &str) -> Answer<()>;
    fn make_folder(&self, path: &str) -> Answer<()>;
    fn delete_folder(&self, path: &str) -> Answer<()>;
    /// A whole book, without it being read into memory.
    fn send_file(&self, path: &str, from: &Path) -> Answer<()>;
    fn get_file(&self, path: &str, to: &Path, progress: &dyn Fn(u64, u64)) -> Answer<()>;
}

/// What both kinds have in common of Readest's settings for them.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Ways {
    pub enabled: bool,
    pub sync_books: bool,
    pub full_sync: bool,
    /// `silent` for both ways, `send` or `receive`.
    pub strategy: String,
    pub device_id: String,
    pub last_synced_at: u64,
    pub sync_fonts: bool,
    /// The fonts there were there the last time, and since when.
    pub fonts: BTreeMap<String, u64>,
}

impl Default for Ways {
    fn default() -> Self {
        Self { enabled: false, sync_books: false, full_sync: false, strategy: "silent".into(), device_id: String::new(), last_synced_at: 0, sync_fonts: true, fonts: BTreeMap::new() }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WebDav {
    #[serde(flatten)]
    pub ways: Ways,
    pub server_url: String,
    pub username: String,
    pub password: String,
    pub root_path: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct S3 {
    #[serde(flatten)]
    pub ways: Ways,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub access_key_id: String,
    pub secret_access_key: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    WebDav,
    GoogleDrive,
    S3,
    OneDrive,
    Dropbox,
}

impl Kind {
    pub const ALL: [Self; 5] = [Self::WebDav, Self::GoogleDrive, Self::S3, Self::OneDrive, Self::Dropbox];

    pub fn name(self) -> &'static str {
        match self { Self::WebDav => "WebDAV", Self::S3 => "S3", Self::GoogleDrive => "Google Drive", Self::OneDrive => "OneDrive", Self::Dropbox => "Dropbox" }
    }

    pub fn ways(self, s: &crate::library::Settings) -> &Ways {
        match self { Self::WebDav => &s.webdav.ways, Self::S3 => &s.s3.ways, _ => &self.drive(s).ways }
    }

    pub fn ways_mut(self, s: &mut crate::library::Settings) -> &mut Ways {
        match self { Self::WebDav => &mut s.webdav.ways, Self::S3 => &mut s.s3.ways, _ => &mut self.drive_mut(s).ways }
    }

    pub fn place(self, s: &crate::library::Settings) -> Box<dyn Place> {
        match self { Self::WebDav => Box::new(dav::Dav::new(&s.webdav)), Self::S3 => Box::new(s3::Bucket::new(&s.s3)), _ => Box::new(drives::There::new(self, self.drive(s))) }
    }

    /// Of WebDAV and S3 there is none: only for the other three.
    pub fn drive(self, s: &crate::library::Settings) -> &drives::Drive {
        match self { Self::OneDrive => &s.onedrive, Self::Dropbox => &s.dropbox, _ => &s.google_drive }
    }

    pub fn drive_mut(self, s: &mut crate::library::Settings) -> &mut drives::Drive {
        match self { Self::OneDrive => &mut s.onedrive, Self::Dropbox => &mut s.dropbox, _ => &mut s.google_drive }
    }

    pub fn is_drive(self) -> bool {
        !matches!(self, Self::WebDav | Self::S3)
    }

    /// Which place it is: what is known of one doesn't go for another.
    pub fn whereabouts(self, s: &crate::library::Settings) -> [String; 2] {
        match self { Self::WebDav => [s.webdav.server_url.clone(), s.webdav.root_path.clone()], Self::S3 => [s.s3.endpoint.clone(), s.s3.bucket.clone()], _ => [self.drive(s).client_id.clone(), self.drive(s).account.clone()] }
    }
}

/// Whether what the reader typed leads somewhere.
pub fn try_out(kind: Kind, s: &crate::library::Settings) -> Answer<()> {
    match kind {
        Kind::WebDav => dav::Dav::new(&s.webdav).try_out(),
        // Nothing may be there yet.
        kind => match kind.place(s).list(HOME) { Ok(_) | Err(Trouble::Missing) => Ok(()), Err(e) => Err(e) },
    }
}

/// Keeps the sign-ins that were replaced with new ones meanwhile.
pub fn keep_tokens(library: &Shared) {
    let mut library = lock(library);
    for kind in Kind::ALL.into_iter().filter(|k| k.is_drive()) {
        let old = kind.drive(library.settings()).refresh_token.clone();
        if let Some(new) = drives::renewed(&old).filter(|n| *n != old) {
            library.set(|s| kind.drive_mut(s).refresh_token = new);
        }
    }
}

fn books_path() -> String {
    format!("{HOME}/books")
}

fn folder_of(hash: &str) -> String {
    format!("{HOME}/books/{hash}")
}

/// What a book's file is called there.
fn file_name(book: &Book) -> String {
    let title = book.source_title.as_deref().filter(|t| !t.is_empty()).unwrap_or(&book.title);
    format!("{}.{}", safe_name(if title.is_empty() { &book.hash } else { title }), formats::ending(&book.format))
}

/// The keys of a row that say something of one device's copy only.
const OWN: [&str; 6] = ["filePath", "altFilePaths", "coverImageUrl", "downloadedAt", "coverDownloadedAt", "absDownloadedAt"];

/// A row as it goes there: ours over what others wrote that we know nothing of.
fn row(book: &Book, theirs: Option<&Value>) -> Value {
    let mut row = theirs.and_then(Value::as_object).cloned().unwrap_or_default();
    let ours = book.to_push();
    for (key, value) in ours.as_object().into_iter().flatten() {
        if value.is_null() { drop(row.remove(key)) } else { drop(row.insert(key.clone(), value.clone())) }
    }
    if book.deleted_at.is_none() {
        row.remove("fileSyncDeletionRequestedAt");
    }
    OWN.iter().for_each(|k| drop(row.remove(*k)));
    row.into()
}

fn read_row(row: &Value) -> Option<Book> {
    let mut row = row.clone();
    let map = row.as_object_mut()?;
    OWN.iter().for_each(|k| drop(map.remove(*k)));
    serde_json::from_value::<Book>(row).ok().filter(|b| is_hash(&b.hash))
}

/// The hash names a folder: one that leads elsewhere is none.
fn is_hash(hash: &str) -> bool {
    !hash.is_empty() && hash.chars().all(|c| c.is_ascii_alphanumeric() || "-_".contains(c))
}

#[derive(Clone, Default)]
struct Index {
    /// By their hash, as they are written there.
    books: BTreeMap<String, Value>,
    uploaded: BTreeSet<String>,
    /// Folders that hold no book's file.
    empty: BTreeSet<String>,
    rest: Map<String, Value>,
}

impl Index {
    fn read(text: &[u8]) -> Option<Self> {
        let Value::Object(mut all) = serde_json::from_slice(text).ok()? else { return None };
        if all.get("schemaVersion")? != 1 {
            return None;
        }
        let mut take = |key: &str| match all.remove(key) { Some(Value::Array(v)) => v, _ => Vec::new() };
        let names = |v: Vec<Value>| v.into_iter().filter_map(|v| v.as_str().map(str::to_owned)).collect();
        let books = take("books").into_iter().filter_map(|b| Some((b["hash"].as_str()?.to_owned(), b))).collect();
        Some(Self { books, uploaded: names(take("uploadedHashes")), empty: names(take("emptyDirs")), rest: all })
    }

    fn write(&self) -> Vec<u8> {
        let mut all = self.rest.clone();
        all.insert("schemaVersion".into(), 1.into());
        all.insert("books".into(), self.books.values().cloned().collect());
        all.insert("updatedAt".into(), now().into());
        all.insert("uploadedHashes".into(), self.uploaded.iter().cloned().collect());
        all.insert("emptyDirs".into(), self.empty.iter().cloned().collect());
        serde_json::to_vec(&all).unwrap_or_default()
    }
}

/// What came of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Outcome {
    /// So many books went or came, or changed.
    pub synced: usize,
    pub failed: Vec<(String, String)>,
    /// The list of the books couldn't be written, without which others know nothing of it.
    pub no_index: bool,
    /// Books whose place or notes another device changed.
    pub changed: Vec<String>,
}

impl Outcome {
    pub fn trouble(&self) -> Option<String> {
        if self.no_index {
            return Some("Failed to upload the library index. Please sync again.".into());
        }
        let (title, why) = self.failed.first()?;
        Some(format!("{title}: {why}"))
    }
}

/// What is known of a server from one time to the next.
#[derive(Default)]
pub struct Known {
    last: Mutex<Option<(Option<String>, Vec<u8>)>>,
    folders: Mutex<HashSet<String>>,
}

pub struct Folder<'a> {
    pub place: &'a dyn Place,
    pub library: &'a Shared,
    pub known: &'a Known,
    /// The thread of a book that is read just now.
    pub reading: &'a (dyn Fn(&str) -> Option<mpsc::Sender<Ask>> + Sync),
}

/// What was there of a book's place and notes.
#[derive(Default)]
struct Pulled {
    new: bool,
    /// The reader is told to go there: what is here now isn't what they come to.
    moves: bool,
    theirs: Option<Value>,
}

impl Folder<'_> {
    /// Each is made once, those it is in before it.
    fn make(&self, path: &str) -> Answer<()> {
        let ends = path.char_indices().filter(|(i, c)| *i > 0 && *c == '/').map(|(i, _)| i).chain([path.len()]);
        for end in ends {
            let folder = &path[..end];
            if !lock(&self.known.folders).contains(folder) {
                self.place.make_folder(folder)?;
                lock(&self.known.folders).insert(folder.to_owned());
            }
        }
        Ok(())
    }

    /// Writes into a folder, which another device may have deleted since it was made.
    fn put(&self, folder: &str, write: impl Fn() -> Answer<()>) -> Answer<()> {
        self.make(folder)?;
        match write() {
            Err(Trouble::Conflict | Trouble::Missing) => {
                lock(&self.known.folders).clear();
                self.make(folder)?;
                write()
            }
            done => done,
        }
    }

    /// The files of a kind that go with a book.
    pub fn data_files(&self, hash: &str, kind: &str) -> Answer<HashSet<String>> {
        match self.place.list(&format!("{}/{kind}", folder_of(hash))) {
            Ok(all) => Ok(all.into_iter().filter(|e| !e.is_folder).map(|e| e.name).collect()),
            Err(Trouble::Missing) => Ok(HashSet::new()),
            Err(e) => Err(e),
        }
    }

    pub fn data_file(&self, hash: &str, kind: &str, name: &str) -> Option<Vec<u8>> {
        self.place.read(&format!("{}/{kind}/{name}", folder_of(hash))).ok().flatten()
    }

    pub fn send_data_file(&self, hash: &str, kind: &str, name: &str, body: &[u8]) -> Answer<()> {
        let folder = format!("{}/{kind}", folder_of(hash));
        self.put(&folder, || self.place.write(&format!("{folder}/{name}"), body, "application/json"))
    }

    /// A book's place and notes: those that are there are taken in.
    fn pull_config(&self, book: &Book) -> Answer<Pulled> {
        let Some(text) = self.place.read(&format!("{}/config.json", folder_of(&book.hash)))? else { return Ok(Pulled::default()) };
        let Some(theirs) = serde_json::from_slice::<Value>(&text).ok().filter(|v| v["schemaVersion"] == 1) else { return Ok(Pulled::default()) };
        let open = crate::library::open_book(self.library, &book.hash).map_err(Trouble::Other)?;
        let reader = (self.reading)(&book.hash);
        let (new, place) = take_config(&mut open.config(), &theirs, reader.is_none());
        let moves = place.is_some();
        if let Some(reader) = &reader {
            let _ = new.then(|| reader.send(Ask::NotesChanged));
            place.map(|p| reader.send(Ask::Synced(Box::new(p))));
        }
        if new {
            open.save().map_err(Trouble::Other)?;
            let progress = open.config().progress;
            lock(self.library).update(&book.hash, |b| {
                b.progress = progress.or(b.progress);
                b.unsynced = true;
            });
        }
        Ok(Pulled { new, moves, theirs: Some(theirs) })
    }

    fn push_config(&self, book: &Book, theirs: Option<&Value>, device: &str) -> Answer<()> {
        let config = {
            let open = crate::library::open_book(self.library, &book.hash).map_err(Trouble::Other)?;
            let config = open.config().clone();
            config
        };
        if config.updated_at == 0 && config.booknotes.is_empty() {
            return Ok(());
        }
        let folder = folder_of(&book.hash);
        let body = serde_json::to_vec(&give_config(book, &config, theirs, device)).unwrap_or_default();
        self.put(&folder, || self.place.write(&format!("{folder}/config.json"), &body, "application/json; charset=utf-8"))
    }

    /// The place and notes of one book alone, as it is read. Whether another device had something new.
    pub fn book(&self, hash: &str, ways: &Ways) -> Answer<bool> {
        let Some(book) = lock(self.library).book(hash).filter(|b| b.deleted_at.is_none()).cloned() else { return Ok(false) };
        let Pulled { new, moves, theirs } = if ways.strategy == "send" { Pulled::default() } else { self.pull_config(&book)? };
        if ways.strategy != "receive" && !moves {
            let open = crate::library::open_book(self.library, hash).map_err(Trouble::Other)?;
            let differs = theirs.as_ref().is_none_or(|t| {
                let ours = give_config(&book, &open.config(), Some(t), &ways.device_id);
                ["config", "booknotes", "referencePageCount", "userStylesheets", "ttsRoles"].iter().any(|k| ours[*k] != t[*k])
            });
            if differs {
                self.push_config(&book, theirs.as_ref(), &ways.device_id)?;
            }
        }
        Ok(new)
    }

    fn pull_cover(&self, hash: &str) -> Answer<bool> {
        let Some(cover) = self.place.read(&format!("{}/cover.png", folder_of(hash)))? else { return Ok(false) };
        let dir = lock(self.library).book_dir(hash);
        Ok(fs::create_dir_all(&dir).is_ok() && crate::library::save_cover(&dir, &cover).is_some())
    }

    fn push_cover(&self, hash: &str) -> Answer<bool> {
        let file = lock(self.library).book_dir(hash).join("cover.png");
        let Ok(cover) = fs::read(file) else { return Ok(false) };
        let (folder, path) = (folder_of(hash), format!("{}/cover.png", folder_of(hash)));
        if self.place.head(&path)?.is_some_and(|h| h.size == Some(cover.len() as u64)) {
            return Ok(false);
        }
        self.put(&folder, || self.place.write(&path, &cover, "image/png")).map(|()| true)
    }

    /// Sends a book's file, if it isn't there. None where there is none here.
    pub fn send(&self, book: &Book) -> Answer<Option<bool>> {
        let file = lock(self.library).book_path(book);
        let Some(size) = file.metadata().ok().filter(|m| m.is_file()).map(|m| m.len()) else { return Ok(None) };
        let (folder, path) = (folder_of(&book.hash), format!("{}/{}", folder_of(&book.hash), file_name(book)));
        if self.place.head(&path)?.is_some_and(|h| h.size == Some(size)) {
            return Ok(Some(false));
        }
        self.put(&folder, || self.place.send_file(&path, &file)).map(|()| Some(true))
    }

    /// The name of a book's file in its folder there.
    fn file_in(&self, hash: &str) -> Answer<Option<String>> {
        let known = |n: &str| n == "config.json" || n == "cover.png" || n.starts_with('.');
        Ok(self.place.list(&folder_of(hash))?.into_iter().find(|e| !e.is_folder && !known(&e.name)).map(|e| e.name))
    }

    /// Gets a book's file. False where there is none.
    pub fn get(&self, book: &Book, progress: &dyn Fn(u64, u64)) -> Answer<bool> {
        let Some(name) = self.file_in(&book.hash)? else { return Ok(false) };
        let (dir, to) = {
            let library = lock(self.library);
            (library.book_dir(&book.hash), library.book_dir(&book.hash).join(book.file_name()))
        };
        let io = |e: std::io::Error| Trouble::Other(format!("Can't save the file: {e}"));
        fs::create_dir_all(&dir).map_err(io)?;
        let part = dir.join("book.part");
        self.place.get_file(&format!("{}/{name}", folder_of(&book.hash)), &part, progress)?;
        if crate::library::hash(&part).map_err(io)? != book.hash {
            let _ = fs::remove_file(&part);
            return Err(Trouble::Other("The download was not the file it should be. Please try again.".into()));
        }
        fs::rename(&part, to).map_err(io)?;
        if !lock(self.library).cover_path(&book.hash).exists() {
            let _ = self.pull_cover(&book.hash);
        }
        Ok(true)
    }

    /// All books, both ways (the engine's syncLibrary). What fails for one book leaves the others alone; what fails for all
    /// ends it, before the list of the books is written.
    pub fn all(&self, ways: &Ways, full: bool, step: &(dyn Fn(&str, usize, usize) + Sync)) -> Answer<Outcome> {
        let (pulls, pushes) = (ways.strategy != "send", ways.strategy != "receive");
        let index_path = format!("{HOME}/{INDEX}");
        let etag = if full { None } else {
            match self.place.head(&index_path) {
                Err(Trouble::Refused) => return Err(Trouble::Refused),
                head => head.ok().flatten().and_then(|h| h.etag),
            }
        };
        let last = lock(&self.known.last).clone();
        let same = |e: &Option<(Option<String>, Vec<u8>)>| e.as_ref().is_some_and(|l| etag.is_some() && l.0 == etag);
        let (text, unchanged) = if !full && same(&last) { (last.map(|l| l.1), true) } else {
            // One that can't be read isn't one that isn't there: then all here would seem new, and all deletions forgotten.
            let text = self.place.read(&index_path)?;
            let unchanged = !full && etag.is_none() && text.is_some() && last.as_ref().map(|l| &l.1) == text.as_ref();
            (text, unchanged)
        };
        *lock(&self.known.last) = text.clone().map(|t| (etag, t));
        let before = text.as_deref().and_then(Index::read);
        let mut index = before.clone().unwrap_or_default();
        let theirs: HashMap<String, Book> = index.books.iter().filter_map(|(h, r)| Some((h.clone(), read_row(r)?))).collect();

        let (outcome, touched) = (Mutex::new(Outcome::default()), Mutex::new(BTreeSet::<String>::new()));
        let refused = AtomicBool::new(false);
        let failed = |book: &Book, e: Trouble| {
            refused.fetch_or(e == Trouble::Refused, Ordering::Relaxed);
            lock(&outcome).failed.push((book.title.clone(), match e { Trouble::Offline(why) => format!("Network error ({why})"), e => e.to_string() }));
        };
        let here = |hash: &str| lock(self.library).book(hash).cloned();
        let touch = |hash: &str| _ = lock(&touched).insert(hash.to_owned());

        // What others changed, and what they deleted.
        let mut uploaded = std::mem::take(&mut index.uploaded);
        let mut empty = std::mem::take(&mut index.empty);
        let mut wanted: Vec<Book> = Vec::new();
        if pulls {
            let mut news = Vec::new();
            for row in theirs.values() {
                match (here(&row.hash), row.deleted_at) {
                    (Some(own), None) if own.deleted_at.is_none() => if own.lacks(row) { news.push((own, row.clone())) },
                    // Edited here since it was deleted there: it stays.
                    (Some(own), Some(at)) if own.deleted_at.is_none() && at > own.updated_at => {
                        let mut library = lock(self.library);
                        if library.delete(&row.hash).is_ok() {
                            library.update(&row.hash, |b| {
                                (b.deleted_at, b.file_sync_deletion_requested_at) = (Some(at), row.file_sync_deletion_requested_at);
                                b.updated_at = own.updated_at.max(row.updated_at);
                            });
                            touch(&row.hash);
                        }
                    }
                    (Some(own), None) if own.deleted_at.is_some_and(|at| row.updated_at > at) => wanted.push(row.clone()),
                    (None, None) => wanted.push(row.clone()),
                    _ => {}
                }
            }
            pool(&news, &refused, |_, (own, row)| {
                let clocks = [(row.updated_at, own.updated_at), (row.cover_updated_at.unwrap_or(0), own.cover_updated_at.unwrap_or(0)), (row.metadata_updated_at.unwrap_or(0), own.metadata_updated_at.unwrap_or(0)), (row.reading_status_updated_at.unwrap_or(0), own.reading_status_updated_at.unwrap_or(0))];
                let mut row = row.clone();
                if clocks.iter().any(|c| c.0 > c.1) {
                    if row.cover_updated_at.unwrap_or(0) > own.cover_updated_at.unwrap_or(0) && !self.pull_cover(&row.hash).unwrap_or(false) {
                        // It isn't here: the row would tell of one that this device hasn't got.
                        (row.cover_updated_at, row.cover_hash) = (own.cover_updated_at, own.cover_hash.clone());
                    }
                    match self.pull_config(own) {
                        Ok(p) if p.new => lock(&outcome).changed.push(own.hash.clone()),
                        Ok(_) => {}
                        Err(e) => return failed(own, e),
                    }
                }
                lock(self.library).take_in(row);
                touch(&own.hash);
            });
        }

        // Books that are only there. A folder that nobody told of counts, too, unless its book was deleted.
        let mut folders: Option<BTreeSet<String>> = None;
        if pulls && (!unchanged || full) {
            match self.place.list(&books_path()) {
                Ok(all) => {
                    let all: BTreeSet<String> = all.into_iter().filter(|e| e.is_folder && is_hash(&e.name)).map(|e| e.name).collect();
                    for hash in all.iter().filter(|h| here(h).is_none() && !index.books.contains_key(*h)) {
                        wanted.push(Book { hash: hash.clone(), ..Book::default() });
                    }
                    folders = Some(all);
                }
                Err(Trouble::Refused) => return Err(Trouble::Refused),
                Err(_) => {}
            }
        } else {
            wanted.clear();
        }
        wanted.retain(|b| full || !empty.contains(&b.hash) || uploaded.contains(&b.hash));
        let (none, some, begun) = (Mutex::new(Vec::new()), Mutex::new(Vec::new()), AtomicUsize::new(0));
        pool(&wanted, &refused, |_, book| {
            step("Downloading", begun.fetch_add(1, Ordering::Relaxed) + 1, wanted.len());
            let name = match self.file_in(&book.hash) {
                Ok(Some(name)) => name,
                Ok(None) => return lock(&none).push(book.hash.clone()),
                Err(e) => return failed(book, e),
            };
            let (stem, ending) = name.rsplit_once('.').unwrap_or((&name, "epub"));
            let format = if ending.eq_ignore_ascii_case("zip") { "TEXTBUNDLE".to_owned() } else { ending.to_uppercase() };
            let bare = book.title.is_empty() || book.title.to_lowercase().ends_with(&format!(".{}", ending.to_lowercase()));
            let mut new = Book { format, source_title: Some(stem.to_owned()), uploaded_at: book.uploaded_at.or(Some(now())), ..book.clone() };
            if bare {
                new.title = stem.to_owned();
            }
            if new.author.is_empty() && bare {
                new.author = "Unknown".into();
            }
            for at in [&mut new.created_at, &mut new.updated_at] {
                *at = if *at == 0 { now() } else { *at };
            }
            lock(self.library).take_in(new.clone());
            let _ = self.pull_cover(&new.hash);
            let _ = self.pull_config(&new);
            lock(&some).push(new.hash.clone());
            touch(&new.hash);
        });
        let (none, some) = (none.into_inner().unwrap_or_default(), some.into_inner().unwrap_or_default());
        some.iter().for_each(|h| _ = empty.remove(h));
        uploaded.extend(some.iter().cloned());
        empty.extend(none);

        // What is new here, or was never sent.
        if !pulls {
            // Sent over a deletion, it has to be the later of the two.
            for row in theirs.values().filter(|r| r.deleted_at.is_some()) {
                lock(self.library).update_if(&row.hash, |b| b.deleted_at.is_none() && Some(b.updated_at) <= row.deleted_at, |b| b.updated_at = row.deleted_at.unwrap_or(0) + 1);
            }
        }
        let came: HashSet<&String> = some.iter().collect();
        let own: Vec<Book> = lock(self.library).rows().iter().filter(|b| is_hash(&b.hash) && !b.has_no_file()).map(|b| (**b).clone()).collect();
        let news = |b: &Book| full || theirs.get(&b.hash).is_none_or(|t| t.deleted_at.is_some() || t.lacks(b));
        let file_too = |b: &Book| ways.sync_books && (full || !uploaded.contains(&b.hash) && b.downloaded_at.is_some());
        let sends: Vec<&Book> = own.iter().filter(|b| pushes && b.deleted_at.is_none() && !came.contains(&b.hash) && (news(b) || file_too(b))).collect();
        let (went, unsent, begun) = (Mutex::new(Vec::new()), Mutex::new(HashSet::new()), AtomicUsize::new(0));
        pool(&sends, &refused, |_, book| {
            step("Uploading", begun.fetch_add(1, Ordering::Relaxed) + 1, sends.len());
            if news(book) {
                let sent = (|| {
                    let theirs = if pulls {
                        let pulled = self.pull_config(book)?;
                        if pulled.new {
                            lock(&outcome).changed.push(book.hash.clone());
                        }
                        if pulled.moves {
                            return Ok(());
                        }
                        pulled.theirs
                    } else { None };
                    self.push_config(book, theirs.as_ref(), &ways.device_id)
                })();
                if let Err(e) = sent {
                    lock(&unsent).insert(book.hash.clone());
                    return failed(book, e);
                }
                touch(&book.hash);
                if theirs.get(&book.hash).is_none_or(|t| t.cover_updated_at.unwrap_or(0) <= book.cover_updated_at.unwrap_or(0)) {
                    let _ = self.push_cover(&book.hash);
                }
            }
            if file_too(book) {
                match self.send(book) {
                    Ok(Some(new)) => {
                        lock(&went).push(book.hash.clone());
                        if new { touch(&book.hash) }
                    }
                    Ok(None) => {}
                    Err(e) => failed(book, e),
                }
            }
        });
        if refused.load(Ordering::Relaxed) {
            return Err(Trouble::Refused);
        }
        uploaded.extend(went.into_inner().unwrap_or_default());
        let unsent = unsent.into_inner().unwrap_or_default();
        // A book whose file is there can be had from there: the rest of the app goes by this.
        {
            let mut library = lock(self.library);
            for hash in &uploaded {
                library.update_if(hash, |b| b.uploaded_at.is_none() && b.deleted_at.is_none(), |b| b.uploaded_at = Some(now()));
            }
        }

        if pushes {
            let now_here: Vec<Book> = lock(self.library).rows().iter().filter(|b| is_hash(&b.hash) && !b.has_no_file()).map(|b| (**b).clone()).collect();
            for book in now_here.iter().filter(|b| !unsent.contains(&b.hash)) {
                // One that was deleted before anybody else heard of it is nobody's business.
                if book.deleted_at.is_some() && !index.books.contains_key(&book.hash) {
                    continue;
                }
                let old = theirs.get(&book.hash);
                let late = old.is_some_and(|t| t.deleted_at.is_some() && book.deleted_at.is_some() && t.deleted_at >= book.deleted_at);
                if !late {
                    let all = match old {
                        // What is newer there stays, also where this device takes nothing in.
                        Some(t) if t.deleted_at.is_none() && book.deleted_at.is_none() => book.with(t),
                        _ => book.clone(),
                    };
                    let new = row(&all, index.books.get(&book.hash));
                    index.books.insert(book.hash.clone(), new);
                }
            }
            for hash in folders.iter().flatten() {
                let row = index.books.get(hash);
                // Only where a reader said that the file is to go, too.
                if row.is_some_and(|r| r["deletedAt"].is_u64() && r["fileSyncDeletionRequestedAt"] == r["deletedAt"]) {
                    let _ = self.place.delete_folder(&folder_of(hash));
                    lock(&self.known.folders).remove(&folder_of(hash));
                }
            }
            if let Some(folders) = &folders {
                empty.retain(|h| folders.contains(h));
            }
            uploaded.retain(|h| index.books.get(h).is_some_and(|r| !r["deletedAt"].is_u64()));
            (index.uploaded, index.empty) = (uploaded, empty);
            let differs = before.as_ref().is_none_or(|b| b.books != index.books || b.uploaded != index.uploaded || b.empty != index.empty);
            if differs {
                if full && let Some(fresh) = self.place.read(&index_path).ok().flatten().as_deref().and_then(Index::read) {
                    // It took a while: another device may have written there since.
                    fresh.books.into_iter().for_each(|(h, r)| _ = index.books.entry(h).or_insert(r));
                    index.uploaded.extend(fresh.uploaded);
                }
                let text = index.write();
                match self.put(HOME, || self.place.write(&index_path, &text, "application/json; charset=utf-8")) {
                    Ok(()) => *lock(&self.known.last) = None,
                    Err(Trouble::Refused) => return Err(Trouble::Refused),
                    Err(_) => lock(&outcome).no_index = true,
                }
            }
        }
        let mut outcome = outcome.into_inner().unwrap_or_default();
        outcome.synced = lock(&touched).len();
        Ok(outcome)
    }
}

/// Does this with each, some at once, until it ends.
fn pool<T: Sync>(all: &[T], ends: &AtomicBool, does: impl Fn(usize, &T) + Sync) {
    let next = AtomicUsize::new(0);
    thread::scope(|scope| {
        for _ in 0..AT_ONCE.min(all.len()) {
            scope.spawn(|| while !ends.load(Ordering::Relaxed) {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(one) = all.get(i) else { return };
                does(i, one);
            });
        }
    });
}

/// Takes in a book's place and notes as they are there; whether something is new. The place, too, or else it is given back.
fn take_config(config: &mut Config, theirs: &Value, goes: bool) -> (bool, Option<Config>) {
    let mut of: Config = serde_json::from_value(theirs["config"].clone()).unwrap_or_default();
    if of.updated_at == 0 {
        of.updated_at = theirs["updatedAt"].as_u64().unwrap_or(0);
    }
    let mut view = Map::new();
    if theirs["referencePageCount"].is_number() {
        view.insert("referencePageCount".into(), theirs["referencePageCount"].clone());
    }
    if theirs["ttsRoles"].is_object() {
        view.insert("ttsRoles".into(), theirs["ttsRoles"].clone());
    }
    view.extend(theirs["userStylesheets"].as_object().into_iter().flatten().map(|(k, v)| (k.clone(), v.clone())));
    of.rest.insert("viewSettings".into(), view.into());
    // What Readest's cloud has is kept track of apart from this.
    let cloud = config.sync.clone();
    let before = config.location.clone();
    let mut new = config.merge_view(&of);
    let notes: Vec<Note> = theirs["booknotes"].as_array().into_iter().flatten().filter_map(|n| serde_json::from_value(n.clone()).ok()).collect();
    new |= config.merge_notes(notes);
    config.sync = cloud;
    config.sync.view |= new;
    if of.location.is_some() && of.location != before && (of.updated_at > config.updated_at || config.location.is_none()) {
        if !goes {
            return (new, Some(of));
        }
        config.go(&of);
        new = true;
    }
    (new, None)
}

/// And gives what is here, over what others wrote there.
fn give_config(book: &Book, config: &Config, theirs: Option<&Value>, device: &str) -> Value {
    let mut all = theirs.and_then(Value::as_object).cloned().unwrap_or_default();
    let mut own = all.get("config").and_then(Value::as_object).cloned().unwrap_or_default();
    let ours = json!({ "progress": config.progress, "location": config.location, "xpointer": config.rest.get("xpointer"), "updatedAt": config.updated_at });
    own.extend(ours.as_object().into_iter().flatten().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), v.clone())));
    let view = config.rest.get("viewSettings").and_then(Value::as_object);
    let of = |key: &str| view.and_then(|v| v.get(key)).filter(|v| !v.is_null()).cloned();
    all.extend([
        ("schemaVersion".to_owned(), json!(1)), ("bookHash".into(), json!(book.hash)), ("config".into(), own.into()),
        ("booknotes".into(), json!(config.booknotes)), ("writerDeviceId".into(), json!(device)), ("writerVersion".into(), json!("readest-webdav-1")), ("updatedAt".into(), json!(now())),
    ]);
    if let Some(meta) = &book.meta_hash {
        all.insert("metaHash".into(), json!(meta));
    }
    if let Some(pages) = of("referencePageCount").filter(|p| p.as_f64().is_some_and(|p| p > 0.0)) {
        all.insert("referencePageCount".into(), pages);
    }
    if let Some(roles) = of("ttsRoles") {
        all.insert("ttsRoles".into(), roles);
    }
    if let Some(at) = of("userStylesheetsUpdatedAt") {
        let css: Map<String, Value> = [("userStylesheet", of("userStylesheet")), ("userUIStylesheet", of("userUIStylesheet")), ("userStylesheetsUpdatedAt", Some(at))].into_iter().filter_map(|(k, v)| Some((k.to_owned(), v?))).collect();
        all.insert("userStylesheets".into(), css.into());
    }
    all.into()
}

#[cfg(test)]
mod tests;
