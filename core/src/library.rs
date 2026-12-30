//! Books on this device and what the reader did in them. Books, notes and settings have the
//! fields and names Readest gives them, so that syncing with its cloud is a merge.
//!
//!   library.json   the shelf
//!   settings.json
//!   Books/HASH/    book.epub or .pdf, cover.png as the cloud has it, cover.jpg small, config.json

use crate::{Result, cfi, dictionary::{Dictionaries, Imported}, epub, fonts::CustomFont, formats, ink::merge, pdf, proofread, shared};
use md5::{Digest, Md5};
use serde::{Deserialize, Deserializer, Serialize, de::DeserializeOwned};
use crate::replica::{Replicas, Row};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, HashMap},
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, mpsc},
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};
use unicode_normalization::UnicodeNormalization;

/// The cloud sends null for what it doesn't have.
pub(crate) fn or_default<'de, D: Deserializer<'de>, T: Default + Deserialize<'de>>(d: D) -> std::result::Result<T, D::Error> {
    Ok(Option::deserialize(d)?.unwrap_or_default())
}

/// Readest's `Book`. Times are milliseconds since 1970.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Book {
    #[serde(deserialize_with = "or_default")]
    pub hash: String,
    /// The same for every edition of a book: Readest carries progress between those.
    pub meta_hash: Option<String>,
    #[serde(deserialize_with = "or_default")]
    pub format: String,
    #[serde(deserialize_with = "or_default")]
    pub title: String,
    /// The title when it was added, which names its file in the cloud.
    pub source_title: Option<String>,
    pub original_filename: Option<String>,
    #[serde(deserialize_with = "or_default")]
    pub author: String,
    pub group_id: Option<String>,
    pub group_name: Option<String>,
    pub group_updated_at: Option<u64>,
    pub tags: Option<Vec<String>>,
    /// Page and pages, from 1.
    pub progress: Option<(f64, f64)>,
    /// `unread`, `reading`, `finished` or `abandoned`.
    pub reading_status: Option<String>,
    pub reading_status_updated_at: Option<u64>,
    pub cover_hash: Option<String>,
    pub cover_updated_at: Option<u64>,
    pub page_count: Option<f64>,
    /// Of an audiobook, in seconds; its progress is in those, too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration: Option<f64>,
    pub metadata: Option<Value>,
    pub metadata_updated_at: Option<u64>,
    #[serde(deserialize_with = "or_default")]
    pub created_at: u64,
    #[serde(deserialize_with = "or_default")]
    pub updated_at: u64,
    pub deleted_at: Option<u64>,
    /// The same, where the book's file is to go from the reader's own server, too.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub file_sync_deletion_requested_at: Option<u64>,
    pub uploaded_at: Option<u64>,
    /// These are this device's, and not sent: whether the file is here,
    pub downloaded_at: Option<u64>,
    /// the `changed_at` the cloud last had,
    #[serde(deserialize_with = "or_default")]
    pub synced: u64,
    /// and whether its config.json has something the cloud doesn't.
    pub unsynced: bool,
    /// The reader's own file, of a book that is read where it is. Never written to, and never deleted.
    pub file_path: Option<String>,
    /// Others that turned out to be the same book.
    pub alt_file_paths: Option<Vec<String>>,
}

impl Book {
    pub fn changed_at(&self) -> u64 {
        self.stamps().into_iter().max().unwrap_or(0)
    }

    fn stamps(&self) -> [u64; 6] {
        let some = Option::unwrap_or_default;
        [
            self.updated_at,
            some(self.deleted_at),
            some(self.group_updated_at),
            some(self.metadata_updated_at),
            some(self.cover_updated_at),
            some(self.reading_status_updated_at),
        ]
    }

    /// Marks the row changed, later than the cloud's copy even if that is from a clock ahead of this one.
    pub fn touch(&mut self) {
        self.updated_at = now().max(self.updated_at + 1);
    }

    pub fn needs_push(&self) -> bool {
        self.synced != self.changed_at() && !(self.synced == 0 && self.uploaded_at.is_none() && crate::homes::books::is_theirs(self))
    }

    /// A feed has no file, here or in the cloud: every device makes the book itself.
    pub fn is_feed(&self) -> bool {
        crate::feeds::address(self).is_some()
    }

    /// It is listened to in the player, not read.
    pub fn is_audiobook(&self) -> bool {
        self.format == "M4B" || self.is_distant() || self.is_streamed() && crate::abs::media(self) != "ebook"
    }

    /// An audiobook that is played from a catalog or from BookOrbit.
    fn is_distant(&self) -> bool {
        [crate::opds::AUDIO, crate::homes::books::AUDIO].contains(&&*self.format)
    }

    /// It is on an Audiobookshelf server.
    pub fn is_streamed(&self) -> bool {
        self.format == "ABS"
    }

    /// Readest's cloud has no file of it, and doesn't get one.
    pub fn has_no_file(&self) -> bool {
        self.is_feed() || self.is_streamed() || self.is_distant() || crate::homes::books::is_theirs(self)
    }

    /// Of an audiobook, in seconds.
    pub fn lasts(&self) -> Option<f64> {
        self.duration.or(self.meta("absDuration").and_then(Value::as_f64)).or(self.progress.map(|p| p.1)).filter(|d| *d > 0.0)
    }

    pub fn file_name(&self) -> String {
        if self.is_feed() {
            return crate::feeds::FILE.into();
        }
        format!("book.{}", formats::ending(&self.format))
    }

    pub fn can_open(&self) -> bool {
        formats::NAMES.contains(&&*self.format) || self.is_streamed() || self.is_distant()
    }

    /// 0 to 1.
    pub fn fraction(&self) -> Option<f64> {
        self.progress.filter(|p| p.1 > 0.0).map(|(at, of)| (at / of).clamp(0.0, 1.0))
    }

    pub fn meta(&self, key: &str) -> Option<&Value> {
        self.metadata.as_ref()?.get(key).filter(|v| !v.is_null())
    }

    /// Series and place in it.
    pub fn series(&self) -> Option<(String, Option<String>)> {
        let text = |v: &Value| v.as_str().map(str::to_owned).or_else(|| v.as_f64().map(|n| n.to_string()));
        if let Some(name) = self.meta("series").and_then(text).filter(|s| !s.is_empty()) {
            return Some((name, self.meta("seriesIndex").and_then(text)));
        }
        let series = self.meta("belongsTo")?.get("series")?;
        let series = series.get(0).unwrap_or(series);
        Some((series.get("name").and_then(text)?, series.get("position").and_then(text)))
    }

    /// This row and the cloud's as one. The later row wins, but status, cover, metadata and group
    /// each have a clock of their own, as in Readest: a page turned elsewhere undoes no edit here.
    fn merged(&self, cloud: Book) -> Book {
        let here = self.clone();
        let cloud_wins = cloud.updated_at >= here.updated_at;
        let mut book = if cloud_wins { cloud.clone() } else { here.clone() };
        (book.downloaded_at, book.unsynced) = (here.downloaded_at, here.unsynced);
        (book.file_path, book.alt_file_paths) = (here.file_path.clone(), here.alt_file_paths.clone());
        let later = |a: Option<u64>, b: Option<u64>| a.unwrap_or(0) > b.unwrap_or(0);

        let status = if later(cloud.reading_status_updated_at, here.reading_status_updated_at) { &cloud } else { &here };
        book.reading_status = status.reading_status.clone();
        book.reading_status_updated_at = status.reading_status_updated_at;

        let cover = if later(cloud.cover_updated_at, here.cover_updated_at) { &cloud } else { &here };
        (book.cover_hash, book.cover_updated_at) = (cover.cover_hash.clone(), cover.cover_updated_at);

        let edited = [(&cloud, &here), (&here, &cloud)].into_iter().find(|(a, b)| later(a.metadata_updated_at, b.metadata_updated_at));
        if let Some((edited, _)) = edited {
            (book.title, book.author, book.tags) = (edited.title.clone(), edited.author.clone(), edited.tags.clone());
            (book.metadata, book.metadata_updated_at) = (edited.metadata.clone(), edited.metadata_updated_at);
        }

        let grouped = |b: &Book| [&b.group_id, &b.group_name].into_iter().flatten().any(|s| !s.is_empty());
        let clock = |b: &Book| b.group_updated_at.unwrap_or(0);
        let group = match clock(&cloud).cmp(&clock(&here)) {
            std::cmp::Ordering::Greater => &cloud,
            std::cmp::Ordering::Less => &here,
            // Neither was moved since: a group says more than none.
            _ if grouped(&cloud) != grouped(&here) => if grouped(&cloud) { &cloud } else { &here },
            _ => if cloud_wins { &cloud } else { &here },
        };
        book.group_id = group.group_id.clone();
        book.group_name = group.group_name.clone();
        book.group_updated_at = group.group_updated_at;

        book.file_sync_deletion_requested_at = here.file_sync_deletion_requested_at.or(cloud.file_sync_deletion_requested_at).filter(|_| book.deleted_at.is_some());
        let other = if cloud_wins { &here } else { &cloud };
        book.metadata = book.metadata.or(other.metadata.clone());
        book.meta_hash = book.meta_hash.or(other.meta_hash.clone());
        book.page_count = book.page_count.or(other.page_count);
        book.source_title = book.source_title.or(other.source_title.clone());
        book.original_filename = book.original_filename.or(other.original_filename.clone());
        // Something of this device's won: the cloud hasn't got it yet.
        book.synced = if book.stamps() == cloud.stamps() { book.changed_at() } else { 0 };
        book
    }

    /// This one with what is newer in another, which isn't the cloud's.
    pub fn with(&self, other: &Book) -> Book {
        Book { synced: self.synced, uploaded_at: self.uploaded_at.or(other.uploaded_at), ..self.merged(other.clone()) }
    }

    /// Whether something of another row of the same book is newer than here.
    pub fn lacks(&self, other: &Book) -> bool {
        other.stamps().iter().zip(self.stamps()).any(|(a, b)| *a > b)
    }

    /// As the cloud takes it.
    pub fn to_push(&self) -> Value {
        let mut row = serde_json::to_value(self).unwrap_or_default();
        if let Some(row) = row.as_object_mut() {
            for key in ["downloadedAt", "synced", "unsynced"] {
                row.remove(key);
            }
        }
        row
    }
}

/// Readest's `BookNote`: a highlight, with a note or none, or a bookmark.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Note {
    #[serde(deserialize_with = "or_default")]
    pub id: String,
    /// `annotation` or `bookmark`; the rest are kept but not shown.
    #[serde(rename = "type", deserialize_with = "or_default")]
    pub kind: String,
    /// Empty where only the page and text are known.
    #[serde(deserialize_with = "or_default")]
    pub cfi: String,
    pub page: Option<f64>,
    pub text: Option<String>,
    /// `highlight`, `underline` or `squiggly`.
    pub style: Option<String>,
    /// `red`, `yellow`, `green`, `blue`, `violet` or `#rrggbb`.
    pub color: Option<String>,
    #[serde(deserialize_with = "or_default")]
    pub note: String,
    #[serde(deserialize_with = "or_default")]
    pub created_at: u64,
    #[serde(deserialize_with = "or_default")]
    pub updated_at: u64,
    pub deleted_at: Option<u64>,
    /// What else came with it (a KOReader position, ink), to give back as it was.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Note {
    /// It is for its text wherever that is in the book.
    pub fn is_global(&self) -> bool {
        self.kind == "annotation" && self.style.is_some() && self.rest.get("global").is_some_and(|g| g == true)
    }

    pub fn new(kind: &str, cfi: String, text: String) -> Self {
        let created_at = now();
        Self {
            id: id(),
            kind: kind.into(),
            cfi,
            text: Some(text),
            created_at,
            updated_at: created_at,
            ..Self::default()
        }
    }

    pub fn changed_at(&self) -> u64 {
        self.updated_at.max(self.deleted_at.unwrap_or(0))
    }

    /// Later than its last change, wherever that was made.
    pub fn touch(&mut self) {
        self.updated_at = now().max(self.changed_at() + 1);
    }

    pub fn delete(&mut self) {
        self.deleted_at = Some(now().max(self.changed_at() + 1));
    }

    pub fn is_shown(&self) -> bool {
        self.deleted_at.is_none()
    }

    /// This copy of a note, with what only an older one says.
    pub fn over(&self, older: &Note) -> Note {
        let mut all = self.clone();
        if all.cfi.is_empty() {
            all.cfi.clone_from(&older.cfi);
        }
        all.page = all.page.or(older.page);
        all.text = all.text.or_else(|| older.text.clone());
        all.style = all.style.or_else(|| older.style.clone());
        all.color = all.color.or_else(|| older.color.clone());
        for (key, value) in &older.rest {
            all.rest.entry(key.clone()).or_insert_with(|| value.clone());
        }
        all
    }
}

/// Readest's `BookConfig`: where the reader is in a book, and the notes made in it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub progress: Option<(f64, f64)>,
    pub location: Option<String>,
    #[serde(deserialize_with = "or_default")]
    pub updated_at: u64,
    #[serde(deserialize_with = "or_default")]
    pub booknotes: Vec<Note>,
    /// This device's, and not sent.
    pub sync: Synced,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// What the cloud is known to have of a book's config.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Synced {
    /// `updated_at` of the positions seen there or sent, the last few. The cloud keeps a position
    /// that isn't among them: it is another device's, and this one hasn't seen it.
    pub configs: Vec<u64>,
    /// `changed_at` of each note.
    pub notes: HashMap<String, u64>,
    /// Of the settings that go with the place, some are others here than there.
    pub view: bool,
    /// When the page was turned, if `updated_at` says since when such settings are others instead.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub turned_at: Option<u64>,
    /// The printed page and text byte matching this local reflow position.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pdf_position: Option<(String, usize, usize)>,
}

impl Synced {
    pub fn saw(&mut self, updated_at: u64) {
        if updated_at != 0 && !self.configs.contains(&updated_at) {
            self.configs.push(updated_at);
            let extra = self.configs.len().saturating_sub(8);
            self.configs.drain(..extra);
        }
    }
}

impl Config {
    /// A view-only update can advance the cloud row's timestamp without a page turn.
    pub fn reading_time(&self) -> u64 {
        self.sync.turned_at.unwrap_or(self.updated_at)
    }

    /// Unlike an ordinary forward jump, an interrupted read can resume
    /// earlier in the book. Ignore an echo of this device's view-only write.
    pub(crate) fn take_newer_position(&mut self, theirs: &Config) {
        if theirs.updated_at > self.reading_time()
            && !(self.updated_at == theirs.updated_at && self.location == theirs.location)
            && theirs.location.as_deref().and_then(cfi::section).is_some() {
            self.go(theirs);
        }
    }

    pub fn notes_to_push(&self) -> Vec<Note> {
        let is_new = |n: &&Note| self.sync.notes.get(&n.id) != Some(&n.changed_at());
        self.booknotes.iter().filter(is_new).cloned().collect()
    }

    pub fn position_to_push(&self) -> bool {
        self.location.is_some() && self.updated_at != 0 && (self.sync.view || !self.sync.configs.contains(&self.updated_at))
    }

    pub fn needs_push(&self) -> bool {
        self.position_to_push() || !self.notes_to_push().is_empty()
    }

    /// Takes over another device's place, as that device's: there is nothing to send back.
    pub fn go(&mut self, theirs: &Config) {
        self.sync.pdf_position = None;
        self.location = theirs.location.clone();
        self.progress = theirs.progress.or(self.progress);
        (self.updated_at, self.sync.turned_at) = (theirs.updated_at, None);
    }

    /// Takes in what goes with a book from device to device of its settings: words replaced, its pages
    /// in print, and its own CSS (Readest's useProgressSync.ts). True if any was new.
    pub fn merge_view(&mut self, theirs: &Config) -> bool {
        let view = |c: &Config| c.rest.get(OWN).and_then(Value::as_object).cloned().unwrap_or_default();
        let (before, theirs, later) = (view(self), view(theirs), theirs.updated_at > self.updated_at);
        let mut own = before.clone();
        let rules = |v: &Map<String, Value>| v.get(proofread::RULES).cloned().map(proofread::own).unwrap_or_default();
        let (ours, others) = (rules(&before), rules(&theirs));
        let all = proofread::merge(&ours, others.clone());
        self.sync.view |= all.iter().any(|r| !others.contains(r));
        if all != ours {
            own.insert(proofread::RULES.into(), serde_json::to_value(all).unwrap_or_default());
        }
        let number = |v: &Map<String, Value>, key: &str| v.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        let (pages, css) = ("referencePageCount", "userStylesheetsUpdatedAt");
        if number(&theirs, pages) > 0.0 && (later || number(&own, pages) <= 0.0) {
            own.insert(pages.into(), theirs[pages].clone());
        }
        self.sync.view |= number(&own, pages) != number(&theirs, pages) || number(&own, css) > number(&theirs, css);
        // Who speaks in it goes as a whole, too, on its own clock.
        let (roles, none) = ("ttsRoles", json!(0));
        let changed = |v: &Map<String, Value>| v.get(roles).map(|r| r.get("updatedAt").unwrap_or(&none).as_u64().unwrap_or(0));
        self.sync.view |= changed(&own) > changed(&theirs);
        if changed(&theirs) > changed(&own) {
            own.insert(roles.into(), theirs[roles].clone());
        }
        if number(&theirs, css) > number(&own, css) {
            for key in ["userStylesheet", "userUIStylesheet", css] {
                // Without its own, it has everyone's.
                match theirs.get(key) {
                    Some(v) => drop(own.insert(key.into(), v.clone())),
                    None => drop(own.remove(key)),
                }
            }
        }
        let new = own != before;
        if new {
            self.rest.insert(OWN.into(), own.into());
        }
        new
    }

    /// Takes in notes from the cloud: the latest change to each wins, and a tie goes to a deletion.
    /// True if any was new.
    pub fn merge_notes(&mut self, cloud: Vec<Note>) -> bool {
        let mut changed = false;
        for note in cloud {
            if note.id.is_empty() {
                continue;
            }
            self.sync.notes.insert(note.id.clone(), note.changed_at());
            let Some(here) = self.booknotes.iter_mut().find(|n| n.id == note.id) else {
                self.booknotes.push(note);
                changed = true;
                continue;
            };
            if here.kind == merge::INK {
                let both = merge::merge(here, &note);
                changed |= both != *here;
                *here = both;
            } else if merge::wins(here, &note) {
                *here = note.over(here);
                changed = true;
            }
        }
        changed
    }
}

/// An open book's config. The reader's thread and the one that syncs both change it.
#[derive(Clone)]
pub struct Open {
    pub hash: String,
    path: PathBuf,
    config: Arc<Mutex<Config>>,
    saving: Arc<Mutex<()>>,
}

/// As `Library::open_book`, for other threads than the window's, which needn't wait while a config with thousands of notes is read.
pub fn open_book(library: &Shared, hash: &str) -> Result<Open> {
    let (dir, book) = {
        let library = lock(library);
        if let Some(open) = library.open.get(hash) {
            return Ok(open.clone());
        }
        (library.book_dir(hash), library.book(hash).cloned())
    };
    if let Some(book) = book {
        crate::feeds::begin(&dir, &book)?;
    }
    let config = load(&dir.join("config.json"))?.unwrap_or_default();
    Ok(lock(library).opened(hash, config))
}

impl Open {
    /// A read-only preview has no book directory.
    pub(crate) fn dir(&self) -> Option<&Path> {
        self.path.parent().filter(|p| !p.as_os_str().is_empty())
    }

    /// Don't take the library while holding this.
    pub fn config(&self) -> MutexGuard<'_, Config> {
        self.config.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn save(&self) -> Result<()> {
        if self.path.as_os_str().is_empty() {
            return Ok(());
        }
        let _one_at_a_time = self.saving.lock();
        let config = self.config().clone();
        store(&self.path, &config)
    }
}

/// How far along the room it has a bar is: from 0 at the left or the top to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BarPlace {
    pub x: f32,
    pub y: f32,
}

/// A picture of the reader's to lie under pages. The file is under `Images` in the library's folder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CustomTexture {
    pub id: String,
    pub name: String,
    pub path: String,
    pub bundle_dir: String,
    pub byte_size: u64,
    /// What it goes by on every device.
    pub content_id: String,
    /// Its file is still in the cloud.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unavailable: bool,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// A color the reader added for highlights.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct UserColor {
    pub hex: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
}

impl Settings {
    /// Read Aloud can continue on the shelf, or be paused with a book open.
    pub fn keeps_screen_awake(&self, reading: bool, speaking: bool) -> bool {
        (self.screen_wake_lock && reading) || (self.tts_screen_wake_lock && speaking)
    }

    /// Whether it is light or dark, and the theme, of the books or of the shelf.
    pub fn theme(&self, reading: bool) -> (&str, &str) {
        let mode = self.library_theme_mode.as_deref().filter(|_| !reading).unwrap_or(&self.theme_mode);
        (mode, self.library_theme_color.as_deref().filter(|_| !reading).unwrap_or(&self.theme_color))
    }

    /// The picture under the pages or the shelf, how much of it shows, and its size.
    pub fn texture(&self, reading: bool) -> (&str, f32, &str) {
        (
            self.library_background_texture_id.as_deref().filter(|_| !reading).unwrap_or(&self.background_texture_id),
            self.library_background_opacity.filter(|_| !reading).unwrap_or(self.background_opacity),
            self.library_background_size.as_deref().filter(|_| !reading).unwrap_or(&self.background_size),
        )
    }
}

use crate::phone;

/// Keys of the reader's own for turning pages: `pagePrev`, `pageNext`, `sectionPrev`, `sectionNext`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PageTurner {
    pub enabled: bool,
    pub bindings: std::collections::BTreeMap<String, Option<KeyBinding>>,
}

/// A key as the web knows it: the place it has on a keyboard (`KeyA`), and what is written on it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct KeyBinding {
    /// `dom`, or `native` and `gamepad` for what other devices have.
    pub source: String,
    pub id: String,
    pub label: String,
    pub ctrl_key: bool,
    pub alt_key: bool,
    pub shift_key: bool,
    pub meta_key: bool,
}

impl KeyBinding {
    pub fn same(&self, other: &Self) -> bool {
        Self { label: String::new(), ..self.clone() } == Self { label: String::new(), ..other.clone() }
    }

    /// `Ctrl + Page Up`
    pub fn shown(&self) -> String {
        let before = [(self.ctrl_key, "Ctrl + "), (self.alt_key, "Alt + "), (self.shift_key, "Shift + "), (self.meta_key, "Meta + ")];
        before.iter().filter(|b| b.0).map(|b| b.1).collect::<String>() + &self.label
    }
}

/// One of the things books are sorted by, and which way.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Criterion {
    pub by: String,
    pub ascending: bool,
}

macro_rules! settings {
    ($($(#[$doc:meta])* $name:ident: $type:ty = $default:expr,)*) => {
        /// Settings under Readest's names, with its defaults.
        #[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
        #[serde(default, rename_all = "camelCase")]
        pub struct Settings {
            $($(#[$doc])* pub $name: $type,)*
        }
        impl Default for Settings {
            fn default() -> Self {
                Self { $($name: $default,)* }
            }
        }
        /// One by one, as writing down and reading all of them takes a phone longer than two frames.
        impl Settings {
            /// The names of those that are others in `than`, but for what is shared by rows.
            pub fn others(&self, than: &Self) -> Vec<String> {
                let mut all = Vec::new();
                $(if stringify!($name) != "replicas" && self.$name != than.$name { all.push(camel(stringify!($name)).collect()); })*
                all
            }

            pub(crate) fn field(&self, name: &str) -> Option<Value> {
                // By way of text, so that 0.6 is 0.6.
                $(if camel(stringify!($name)).eq(name.chars()) { return serde_json::to_string(&self.$name).ok().and_then(|t| serde_json::from_str(&t).ok()); })*
                None
            }

            /// What isn't a value for it changes nothing.
            pub(crate) fn put(&mut self, name: &str, value: &Value) {
                $(if camel(stringify!($name)).eq(name.chars()) {
                    if let Ok(value) = <$type as Deserialize>::deserialize(value) { self.$name = value; }
                    return;
                })*
            }

            pub(crate) fn take(&mut self, name: &str, from: &Self) {
                $(if camel(stringify!($name)).eq(name.chars()) { self.$name = from.$name.clone(); return; })*
            }
        }
    };
}

/// A field's name as serde has it.
fn camel(name: &str) -> impl Iterator<Item = char> + '_ {
    let mut large = false;
    name.chars().filter_map(move |c| {
        if c == '_' { large = true; return None; }
        Some(if std::mem::take(&mut large) { c.to_ascii_uppercase() } else { c })
    })
}

settings! {
    // Fonts
    /// `Serif` or `Sans-serif`: which of the two a book gets.
    default_font: String = if phone() { "Sans-serif" } else { "Serif" }.into(),
    serif_font: String = "Bitter".into(),
    sans_serif_font: String = "Roboto".into(),
    monospace_font: String = "Consolas".into(),
    default_font_size: f32 = 16.0,
    minimum_font_size: f32 = 8.0,
    font_weight: f32 = 400.0,
    override_font: bool = false,
    /// `serif`, `sans-serif`, `monospace`: a book's own font of that kind gives way to the reader's.
    ignore_publisher_fonts: Vec<String> = Vec::new(),
    default_c_j_k_font: String = "LXGW WenKai GB Screen".into(),
    /// The reader's own font files.
    custom_fonts: Vec<CustomFont> = Vec::new(),
    /// These settings are for all books, or else for the one that is open.
    is_global: bool = true,
    // Layout
    use_book_layout: bool = false,
    override_layout: bool = false,
    paragraph_margin: f32 = 0.6,
    line_height: f32 = 1.4,
    word_spacing: f32 = 0.0,
    letter_spacing: f32 = 0.0,
    text_indent: f32 = 0.0,
    full_justification: bool = !phone(),
    hyphenation: bool = true,
    margin_top_px: f32 = 44.0,
    margin_bottom_px: f32 = 44.0,
    margin_left_px: f32 = 16.0,
    margin_right_px: f32 = 16.0,
    /// In place of those above where there is no header or footer: always at the sides.
    compact_margin_top_px: f32 = 16.0,
    compact_margin_bottom_px: f32 = 16.0,
    compact_margin_left_px: f32 = 16.0,
    compact_margin_right_px: f32 = 16.0,
    /// The gap between columns, in percent of the window.
    gap_percent: f32 = 5.0,
    /// In place of that; 0 for none.
    column_gap_px: f32 = 0.0,
    remove_blank_lines: bool = false,
    max_column_count: usize = 2,
    /// The widest a column gets.
    max_inline_size: f32 = 720.0,
    max_block_size: f32 = 1440.0,
    show_header: bool = true,
    show_footer: bool = true,
    show_remaining_time: bool = false,
    show_remaining_pages: bool = false,
    show_progress_info: bool = true,
    /// `fraction`, `percentage` or `reference`.
    progress_style: String = "fraction".into(),
    /// The pages of the printed book, for one that doesn't say where they are.
    reference_page_count: u64 = 0,
    show_sticky_progress_bar: bool = false,
    solid_scrolled_footer: bool = false,
    show_current_time: bool = false,
    use24_hour_clock: bool = false,
    show_current_battery_status: bool = false,
    show_battery_percentage: bool = true,
    header_footer_font_size: f32 = 12.0,
    /// A color, or nothing for the theme's.
    header_footer_text_color: String = String::new(),
    /// `auto`, `none` or a color.
    header_footer_background: String = "auto".into(),
    header_footer_bg_opacity: f32 = 0.85,
    // Color
    /// `auto`, `light` or `dark`.
    theme_mode: String = "auto".into(),
    theme_color: String = "default".into(),
    override_color: bool = false,
    invert_img_color_in_dark: bool = false,
    transparent_image_background: bool = false,
    /// The shelf's own, where the reader set one apart from the books'.
    library_theme_mode: Option<String> = None,
    library_theme_color: Option<String> = None,
    /// A picture under the pages, `none`, one of Readest's or one of the reader's, and `cover`, `contain` or `auto`.
    background_texture_id: String = "none".into(),
    background_opacity: f32 = 0.6,
    background_size: String = "cover".into(),
    library_background_texture_id: Option<String> = None,
    library_background_opacity: Option<f32> = None,
    library_background_size: Option<String> = None,
    custom_textures: Vec<CustomTexture> = Vec::new(),
    /// Other colors for the five, their names, and colors of the reader's own.
    custom_highlight_colors: HashMap<String, String> = HashMap::new(),
    default_highlight_labels: HashMap<String, String> = HashMap::new(),
    user_highlight_colors: Vec<UserColor> = Vec::new(),
    apply_theme_to_p_d_f: bool = false,
    highlight_opacity: f32 = 0.4,
    /// The style picked last, and the color picked last for each.
    highlight_style: String = "highlight".into(),
    highlight_styles: HashMap<String, String> = [("highlight", "yellow"), ("underline", "green"), ("squiggly", "blue")]
        .map(|(style, color)| (style.into(), color.into()))
        .into(),
    // Drawing
    /// `pen` or `marker`, and each one's color, and its width as a part of the page's.
    handwriting_tool: String = "pen".into(),
    handwriting_color: String = "#1a1a1a".into(),
    handwriting_width: f64 = 0.006,
    handwriting_marker_color: String = "#facc15".into(),
    handwriting_marker_width: f64 = 0.03,
    /// Where the tools were dragged to: on a wide book they stand `upright`, on a phone they lie `flat`.
    handwriting_tools_places: HashMap<String, BarPlace> = HashMap::new(),
    // Behavior
    /// A book is a strip to scroll through, not pages.
    scrolled: bool = false,
    no_continuous_scroll: bool = false,
    /// What of a fixed page stays when the strip moves on by a window, CSS px.
    scrolling_overlap: f32 = 0.0,
    hide_scrollbar: bool = false,
    disable_click: bool = false,
    disable_swipe: bool = false,
    disable_pull_down_to_bookmark: bool = false,
    fullscreen_click_area: bool = false,
    swap_click_area: bool = false,
    disable_double_click: bool = phone(),
    /// A picture opens by itself on a click, or (`longPress`) as the button is held.
    image_viewer_gesture: String = "tap".into(),
    show_pagination_buttons: bool = false,
    /// Pages are 1500 bytes of a book, or else this window's.
    stable_page_numbers: bool = true,
    enable_annotation_quick_actions: bool = true,
    /// What happens to text once it is selected.
    annotation_quick_action: Option<String> = None,
    show_instant_draw_button: bool = true,
    copy_with_citation: bool = false,
    animated: bool = phone(),
    page_turn_style: String = "push".into(),
    /// `fit-page`, `fit-width` or `fit-height`, for PDFs, and for those scrolled through.
    zoom_mode: String = "fit-page".into(),
    scrolled_zoom_mode: String = "fit-width".into(),
    /// `auto` or `none`: two pages side by side where they fit.
    spread_mode: String = if phone() { "none" } else { "auto" }.into(),
    /// In percent of what fits.
    zoom_level: f32 = 100.0,
    contrast: f32 = 100.0,
    /// What it was before it was put back.
    last_contrast: Option<f32> = None,
    /// The pages of a strip lie on each other with nothing between.
    webtoon_mode: bool = false,
    /// Which way that strip goes: `vertical` or `horizontal`.
    scrolled_direction: String = "vertical".into(),
    trim_p_d_f_margins: bool = false,
    trim_comic_margins: bool = false,
    lock_horizontal_pan: bool = false,
    /// In percent of 20 px a second.
    auto_scroll_speed: f32 = 100.0,
    keep_cover_spread: bool = true,
    /// "auto", "horizontal-tb", "horizontal-rl" or "vertical-rl".
    writing_mode: String = "auto".into(),
    /// Around the text of a vertical book.
    double_border: bool = false,
    /// "red" or "black".
    border_color: String = "red".into(),
    split_wide_pages: bool = false,
    always_on_top: bool = false,
    /// For screens of electronic ink: no shades, shadows or washes; and, unless in color, highlights
    /// as the page's negative.
    is_eink: bool = false,
    is_color_eink: bool = false,
    user_stylesheet: String = String::new(),
    // Sidebar
    is_side_bar_pinned: bool = !phone(),
    is_side_bar_visible: bool = true,
    /// In percent of the window, as Readest has it.
    side_bar_width: String = if phone() { "25%" } else { "15%" }.into(),
    notebook_width: String = "25%".into(),
    is_notebook_pinned: bool = false,
    /// `notes`, `ai` or `dictionary`.
    notebook_active_tab: String = "notes".into(),
    /// What is copied goes there too.
    copy_to_notebook: bool = false,
    keep_selection_after_lookup: bool = false,
    // Library
    /// `grid`, `masonry` or `list`.
    library_view_mode: String = "grid".into(),
    library_auto_columns: bool = true,
    library_columns: usize = if phone() { 3 } else { 6 },
    /// `crop` or `fit`.
    library_cover_fit: String = "crop".into(),
    /// `none`, `group`, `series`, `author`, `tag`, `subject` or `status`.
    library_group_by: String = "group".into(),
    /// One of `shelf::SORTS`.
    library_sort_by: String = "updated".into(),
    library_sort_ascending: bool = false,
    /// Series are in their order without being asked.
    library_sort_by_auto: bool = true,
    /// As put by hand instead, a shelf at a time.
    library_sort_custom: bool = false,
    /// For what is the same by the first, or `none`.
    library_then_sort_by: String = "none".into(),
    library_then_sort_ascending: bool = true,
    /// Every sort, the one that counts most first; empty until the reader has put them in order.
    library_sort_order: Vec<Criterion> = Vec::new(),
    /// Whether these parts of the shelf's menu are unfolded.
    library_group_by_expanded: bool = false,
    library_sort_by_expanded: bool = false,
    hide_bookshelf_page_buttons: bool = true,
    // Device
    screen_wake_lock: bool = false,
    tts_screen_wake_lock: bool = false,
    /// `auto`, `portrait` or `landscape`, for books.
    screen_orientation: String = "auto".into(),
    always_show_status_bar: bool = false,
    /// In percent, or -1 where none was chosen; and the system's own is wanted.
    screen_brightness: f32 = -1.0,
    auto_screen_brightness: bool = true,
    swipe_brightness_gesture: bool = true,
    volume_keys_to_flip: bool = false,
    autohide_cursor: bool = true,
    reverse_wheel_paging: bool = false,
    gamepad_enabled: bool = true,
    auto_check_updates: bool = true,
    // Read Aloud
    tts_rate: f32 = 1.3,
    /// By the book's own narrator, where it has one.
    tts_use_narration: bool = true,
    tts_sentence_gap: f32 = 0.15,
    tts_paragraph_gap: f32 = 0.3,
    /// By language, as `en`.
    tts_preferred_voices: std::collections::BTreeMap<String, String> = Default::default(),
    /// As Readest keeps them: `edge-tts:en-US-AriaNeural`.
    tts_favorite_voices: Vec<String> = Vec::new(),
    /// `word` or `sentence`.
    tts_highlight_granularity: String = "word".into(),
    tts_highlight_style: String = "highlight".into(),
    tts_highlight_color: String = "#808080".into(),
    custom_tts_highlight_colors: Vec<String> = Vec::new(),
    /// `full` or `minimal`.
    tts_player_style: String = "full".into(),
    tts_hide_text_ahead: bool = false,
    /// Not said: readings in brackets after a word.
    tts_skip_inline_annotations: bool = false,
    /// So many seconds, in place of a paragraph, where the book is read by its narrator.
    tts_narration_skip_seconds: Option<u32> = None,
    /// Empty for the reader's own language, or as `en`.
    translate_target_lang: String = "EN".into(),
    translate_source_lang: String = "AUTO".into(),
    /// What the app itself speaks, as `pt-BR`; empty for the system's.
    ui_language: String = String::new(),
    // Books beside their translation
    translation_enabled: bool = false,
    ai_settings: crate::chat::Ways = Default::default(),
    obsidian: crate::obsidian::Vault = Default::default(),
    /// The cover of the last book goes among the phone's pictures, for its lock screen: empty for no, or the book it is of.
    saved_book_cover_for_lock_screen: String = String::new(),
    /// Its X-Ray keeps to what was read of the book.
    xray_spoiler_free: bool = true,
    word_lens_enabled: bool = false,
    word_lens_level: f32 = 3.,
    /// Empty: the app's own.
    word_lens_hint_lang: String = String::new(),
    word_lens_gloss_font_size: f32 = 0.5,
    word_lens_gloss_color: String = String::new(),
    word_lens_auto_download: bool = true,
    /// `deepl`, or `custom:` and the id of a service of the reader's own.
    translation_provider: String = "deepl".into(),
    translation_prompt_id: String = "default".into(),
    /// The same for the popup, which is another's in Readest, too.
    translate_provider: String = "deepl".into(),
    /// Empty for the reader's own language, `book` for the book's. Readest calls it as it does that of the popup, in another group.
    translation_target_lang: String = String::new(),
    show_translate_source: bool = true,
    /// What of it is read aloud: `both`, `translated` or `source`.
    tts_read_aloud_text: String = "both".into(),
    /// Empty for the book's, or `serif`, `sans-serif` or `monospace`.
    translation_font: String = String::new(),
    /// `normal`, `italic`, `bold` or `bold-italic`.
    translation_font_style: String = "normal".into(),
    translation_font_size: f32 = 1.0,
    translation_color: String = String::new(),
    translation_opacity: f32 = 1.0,
    /// Those a bilingual book has of its own.
    hide_embedded_translation: bool = false,
    /// One of `chinese::WAYS`.
    convert_chinese_variant: String = "none".into(),
    replace_quotation_marks: bool = true,
    /// The tools for what is selected, in order; `separator` is a line between two.
    annotation_toolbar_items: Vec<String> = ["copy", "highlight", "annotate", "search", "dictionary", "translate", "tts", "proofread"].map(Into::into).into(),
    /// Keys the reader chose, by Readest's names of what they do.
    custom_shortcuts: std::collections::BTreeMap<String, Vec<String>> = Default::default(),
    hardware_page_turner: PageTurner = Default::default(),
    /// What was last taken from the Command Palette, the last first.
    recent_commands: Vec<String> = Vec::new(),
    code_highlighting: bool = false,
    code_language: String = "auto-detect".into(),
    /// What is said is set apart: by what is behind it, its color, its weight.
    dialogue_highlight: bool = false,
    dialogue_highlight_custom_color: bool = false,
    dialogue_highlight_color: String = "#facc15".into(),
    dialogue_highlight_custom_text_color: bool = false,
    dialogue_highlight_text_color: String = String::new(),
    dialogue_highlight_italic: bool = false,
    /// `normal`, `slightly-heavier` or `bold`.
    dialogue_highlight_weight: String = "normal".into(),
    reading_ruler_enabled: bool = false,
    reading_ruler_lines: f32 = 2.0,
    /// Where it was let go of last, in percent of the page's height.
    reading_ruler_position: f32 = 33.0,
    reading_ruler_opacity: f32 = 0.5,
    reading_ruler_color: String = "transparent".into(),
    /// `band` or `line`.
    reading_ruler_style: String = "band".into(),
    reading_ruler_line_color: String = "#808080".into(),
    reading_ruler_line_thickness: f32 = 2.0,
    /// The contents by their pages.
    sorted_t_o_c: bool = false,
    /// A PDF's and a comic's pages in small, in the contents.
    show_t_o_c_thumbnails: bool = true,
    /// Words replaced in every book.
    proofread_rules: Vec<crate::proofread::Rule> = Vec::new(),
    cover_search_engines: Vec<CoverEngine> = Vec::new(),
    /// Sites books are got from, in the browser.
    web_sources: Vec<WebSource> = Vec::new(),
    library_book_details_pinned: bool = false,
    library_book_details_width: f32 = 480.0,
    note_export_config: crate::passing::Export = crate::passing::Export::default(),
    /// How many times the book's letters those of a paragraph seen by itself are.
    paragraph_font_scale: f32 = 1.0,
    flashing: crate::flash::Flashing = Default::default(),
    kosync: crate::kosync::Kosync = Default::default(),
    readwise: crate::readwise::Readwise = Default::default(),
    bookorbit: crate::homes::Account = Default::default(),
    grimmory: crate::homes::Account = Default::default(),
    anki_profiles: crate::anki::Profiles = Default::default(),
    hardcover: crate::trackers::Account = Default::default(),
    neodb: crate::trackers::Account = Default::default(),
    pagebound: crate::trackers::Account = Default::default(),
    anilist: crate::trackers::Account = Default::default(),
    notion: crate::trackers::Account = Default::default(),
    webdav: crate::folder::WebDav = Default::default(),
    s3: crate::folder::S3 = Default::default(),
    google_drive: crate::folder::drives::Drive = Default::default(),
    onedrive: crate::folder::drives::Drive = Default::default(),
    dropbox: crate::folder::drives::Drive = Default::default(),
    opds_catalogs: Vec<crate::opds::Catalog> = Vec::new(),
    abs_servers: Vec<crate::abs::Server> = Vec::new(),
    custom_translators: Vec<crate::services::Service> = Vec::new(),
    translation_prompts: Vec<crate::services::Prompt> = Vec::new(),
    custom_tts_services: Vec<crate::speech::served::Service> = Vec::new(),
    /// `grid` or `list`.
    opds_view_mode: String = "grid".into(),
    /// How many of the next unread books of a series are to be on this device.
    keep_offline: std::collections::BTreeMap<String, usize> = Default::default(),
    /// Discord shows the book that is open.
    discord_rich_presence_enabled: bool = false,
    dictionary_settings: Dictionaries = Dictionaries::default(),
    custom_dictionaries: Vec<Imported> = Vec::new(),
    /// When the system is told what is read: `sentence`, `paragraph` or `chapter`.
    tts_media_metadata: String = "sentence".into(),
    /// What was said is kept for the next time, up to so many megabytes.
    tts_cache: bool = true,
    tts_cache_megabytes: u32 = 200,
    tts_pause_after_sentence: bool = false,
    /// Those who speak in a book, each with a voice of their own.
    tts_roles: crate::speech::roles::Roles = Default::default(),
    /// The AI service that finds who speaks.
    speaker_translator_id: String = String::new(),
    /// The shelves and custom themes, and what of them the cloud hasn't got.
    replicas: Replicas = Replicas::default(),
    /// Asked for as the app starts: its hash, and the salt of that.
    pin_code_enabled: bool = false,
    pin_code_hash: Option<String> = None,
    pin_code_salt: Option<String> = None,
    /// Whether this device takes in what was sent to the reader's address, and how it is called there.
    send_drain_enabled: bool = true,
    send_device_id: String = Default::default(),
    /// Nearby BookDrop: whether other devices in the network see this one, and by which name.
    localsend_enabled: bool = true,
    localsend_sounds: bool = true,
    /// After so many pages an e-ink screen is drawn anew by itself: 0 for never.
    eink_auto_refresh_interval: u32 = 0,
    localsend_alias: String = Default::default(),
    localsend_paired: Vec<crate::nearby::Paired> = Vec::new(),
    /// On a phone: its reader's finger or face will do instead.
    biometric_unlock_enabled: bool = false,
    open_last_books: bool = false,
    open_book_in_new_window: bool = true,
    /// Folders whose books are read where they are; those of them that are looked through for new ones; and those of these whose books
    /// make no groups. And the endings and the size in KB that each was chosen with.
    external_library_folders: Vec<String> = Vec::new(),
    auto_import_folders: Vec<String> = Vec::new(),
    auto_import_flatten_folders: Vec<String> = Vec::new(),
    auto_import_folder_formats: BTreeMap<String, Vec<String>> = BTreeMap::new(),
    auto_import_folder_min_sizes: BTreeMap<String, u64> = BTreeMap::new(),
    /// Original and current group paths, by watched folder on this device.
    auto_import_folder_groups: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new(),
    folder_choice: crate::folders::Choice = Default::default(),
    last_open_book: Option<String> = None,
    /// A book opened as a file goes into the library.
    auto_import_books_on_open: bool = phone(),
    /// Of what syncs: the books.
    sync_books: bool = true,
    sync_stats: bool = true,
    /// The rest of what may sync, by Readest's names, where the reader chose.
    sync_categories: BTreeMap<String, bool> = BTreeMap::new(),
    metadata_series_collapsed: bool = false,
    metadata_others_collapsed: bool = false,
    metadata_description_collapsed: bool = false,
    metadata_stats_collapsed: bool = false,
    /// The end of the cloud's changes this device has.
    last_synced_at_books: u64 = 0,
    /// When a sync last went through.
    synced_at: u64 = 0,
}

/// A site books are got from.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WebSource {
    pub id: String,
    pub name: String,
    pub url: String,
}

/// Where covers are looked for, besides those that are always there.
#[derive(Clone, Debug, PartialEq, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CoverEngine {
    pub id: String,
    pub name: String,
    pub url_template: String,
}

/// Readest's `ViewSettings`: those a book may have of its own, under `viewSettings` in its config.
const VIEW: &[&str] = &[
    "defaultFont", "serifFont", "sansSerifFont", "monospaceFont", "defaultFontSize", "minimumFontSize", "fontWeight", "overrideFont",
    "ignorePublisherFonts", "defaultCJKFont", "useBookLayout", "overrideLayout", "paragraphMargin", "lineHeight", "wordSpacing", "letterSpacing",
    "textIndent", "fullJustification", "hyphenation", "marginTopPx", "marginBottomPx", "marginLeftPx", "marginRightPx", "compactMarginTopPx",
    "compactMarginBottomPx", "compactMarginLeftPx", "compactMarginRightPx", "gapPercent", "columnGapPx", "maxColumnCount", "maxInlineSize",
    "maxBlockSize", "showHeader", "showFooter", "showRemainingTime", "showRemainingPages", "showProgressInfo", "progressStyle",
    "showStickyProgressBar", "solidScrolledFooter", "showCurrentTime", "use24HourClock", "showCurrentBatteryStatus", "showBatteryPercentage",
    "headerFooterFontSize", "headerFooterTextColor", "headerFooterBackground", "headerFooterBgOpacity", "overrideColor", "invertImgColorInDark", "transparentImageBackground", "backgroundTextureId", "backgroundOpacity", "backgroundSize",
    "highlightOpacity", "scrolled", "noContinuousScroll", "scrollingOverlap", "hideScrollbar", "disableClick", "disableSwipe", "disablePullDownToBookmark", "fullscreenClickArea",
    "swapClickArea", "disableDoubleClick", "showPaginationButtons", "stablePageNumbers", "enableAnnotationQuickActions", "annotationQuickAction",
    "showInstantDrawButton", "copyWithCitation", "screenOrientation", "volumeKeysToFlip", "animated", "pageTurnStyle", "isEink", "isColorEink", "einkAutoRefreshInterval", "userStylesheet", "ttsHighlightGranularity",
    "ttsUseNarration", "ttsPlayerStyle", "ttsMediaMetadata", "wordLensEnabled", "wordLensLevel", "wordLensHintLang", "wordLensGlossFontSize", "wordLensGlossColor", "ttsHideTextAhead", "ttsSkipInlineAnnotations", "keepSelectionAfterLookup", "annotationToolbarItems", "translateSourceLang", "codeHighlighting", "codeLanguage", "dialogueHighlight", "dialogueHighlightCustomColor", "dialogueHighlightColor",
    "dialogueHighlightCustomTextColor", "dialogueHighlightTextColor", "dialogueHighlightItalic", "dialogueHighlightWeight", "readingRulerEnabled", "readingRulerLines", "readingRulerPosition",
    "readingRulerOpacity", "readingRulerColor", "readingRulerStyle", "readingRulerLineColor", "readingRulerLineThickness", "webtoonMode", "autoScrollSpeed", "sortedTOC", "showTOCThumbnails", "noteExportConfig",
    "translationProvider", "translationPromptId", "translationTargetLang", "showTranslateSource", "ttsReadAloudText", "translationFont", "translationFontStyle", "translationFontSize", "translationColor", "translationOpacity", "hideEmbeddedTranslation",
    "convertChineseVariant", "replaceQuotationMarks",
];

/// Those that are only ever the book's.
const BOOK: &[&str] = &["isGlobal", "translationEnabled", "xraySpoilerFree", "imageViewerGesture", "removeBlankLines", "referencePageCount", "applyThemeToPDF", "zoomMode", "scrolledZoomMode", "spreadMode", "keepCoverSpread", "writingMode", "splitWidePages", "zoomLevel", "contrast", "lastContrast", "lockHorizontalPan", "scrolledDirection", "trimPDFMargins", "trimComicMargins", "ttsRoles"];

pub(crate) const VIEW_KEYS: [&[&str]; 2] = [VIEW, BOOK];

const OWN: &str = "viewSettings";

pub(crate) fn fields(settings: &Settings) -> Map<String, Value> {
    // By way of text, so that 0.6 is 0.6.
    let text = serde_json::to_string(&Settings { replicas: Replicas::default(), ..settings.clone() });
    text.ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// The shelf in memory. A thread writes it to disk, so that no call waits for that; `flush`
/// before the app ends.
pub struct Library {
    dir: PathBuf,
    /// Whoever shows or saves them all shares them with the library.
    books: Vec<Arc<Book>>,
    settings: Settings,
    open: HashMap<String, Open>,
    writer: Option<(mpsc::Sender<Save>, JoinHandle<()>)>,
    failed: Arc<Mutex<Option<String>>>,
    /// How long what was read.
    pub stats: Arc<Mutex<crate::stats::Stats>>,
    /// What was looked up. Don't take the library while holding this.
    pub words: Arc<Mutex<crate::vocabulary::Words>>,
}

enum Save {
    Books(Vec<Arc<Book>>),
    Settings(Settings),
    Config(Open),
    Words,
    /// Nothing: this is let go of once all before it is on disk.
    Settled(#[expect(dead_code)] mpsc::Sender<()>),
}

/// The library as the app's threads share it.
pub type Shared = Arc<Mutex<Library>>;

#[cfg(not(feature = "report"))]
pub fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    of.lock().unwrap_or_else(|e| e.into_inner())
}

/// Says who waited for whom.
#[cfg(feature = "report")]
#[track_caller]
pub fn lock<T>(of: &Mutex<T>) -> MutexGuard<'_, T> {
    if !crate::timeline::on() {
        return of.lock().unwrap_or_else(|e| e.into_inner());
    }
    static HELD: Mutex<Vec<(usize, &std::panic::Location<'static>)>> = Mutex::new(Vec::new());
    let (here, id) = (std::panic::Location::caller(), std::ptr::from_ref(of) as usize);
    let held = || HELD.lock().unwrap_or_else(|e| e.into_inner());
    let got = of.try_lock().unwrap_or_else(|_| {
        let (by, at) = (held().iter().find(|h| h.0 == id).map(|h| h.1), std::time::Instant::now());
        let got = of.lock().unwrap_or_else(|e| e.into_inner());
        if at.elapsed().as_millis() > 0 {
            crate::timeline::did(format_args!("{here} waited for {}", by.map_or(String::new(), |b| b.to_string())), at);
        }
        got
    });
    let mut all = held();
    all.retain(|h| h.0 != id);
    all.push((id, here));
    drop(all);
    got
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

/// Seven letters and digits, as Readest makes them.
pub fn id() -> String {
    (0..7).map(|_| fastrand::char(if fastrand::bool() { 'a'..='z' } else { '0'..='9' })).collect()
}

impl Library {
    pub fn open(dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(dir.join("Books")).map_err(|e| format!("Can't use {}: {e}", dir.display()))?;
        let books_path = dir.join("library.json");
        let settings_path = dir.join("settings.json");
        let books = match load::<Value>(&books_path)? {
            Some(old @ Value::Object(_)) => upgrade(&dir, &old, &settings_path)?,
            Some(books) => serde_json::from_value(books).map_err(|e| format!("{} is damaged: {e}", books_path.display()))?,
            None => Vec::new(),
        };
        let mut settings: Settings = match load::<Value>(&settings_path)? {
            Some(mut all) => {
                // It was a number once.
                if let Some(all) = all.as_object_mut() {
                    all.retain(|key, value| key != "sideBarWidth" || value.is_string());
                }
                serde_json::from_value(all).map_err(|e| format!("{} is damaged: {e}", settings_path.display()))?
            }
            None => Settings::default(),
        };
        // What is only ever a book's was everyone's in early versions.
        let (mut all, fresh) = (fields(&settings), fields(&Settings::default()));
        for key in BOOK {
            all.insert((*key).into(), fresh[*key].clone());
        }
        if let Ok(s) = serde_json::from_value::<Settings>(Value::Object(all)) {
            settings = Settings { replicas: settings.replicas, ..s };
        }
        let (sender, saves) = mpsc::channel::<Save>();
        let words = Arc::new(Mutex::new(crate::vocabulary::Words::at(dir.join("vocabulary.json"))));
        let kept = words.clone();
        let failed = Arc::new(Mutex::new(None));
        let failure = failed.clone();
        let writer = thread::spawn(move || {
            while let Ok(save) = saves.recv() {
                let (mut books, mut settings, mut configs, mut said) = (None, None, Vec::<Open>::new(), false);
                let mut waiting = Vec::new();
                for save in [save].into_iter().chain(saves.try_iter()) {
                    match save {
                        Save::Books(b) => books = Some(b),
                        Save::Settings(s) => settings = Some(s),
                        Save::Config(open) => configs.push(open),
                        Save::Words => said = true,
                        waits @ Save::Settled(_) => waiting.push(waits),
                    }
                }
                configs.dedup_by(|a, b| a.hash == b.hash);
                let saved = books.map_or(Ok(()), |b| store(&books_path, &b))
                    .and(settings.map_or(Ok(()), |s| store(&settings_path, &s)))
                    .and(configs.iter().try_for_each(Open::save))
                    .and(if said { crate::vocabulary::save(&kept) } else { Ok(()) });
                *failure.lock().unwrap() = saved.err();
            }
        });
        let stats = Arc::new(Mutex::new(crate::stats::Stats::at(dir.join("statistics.jsonl"))));
        Ok(Self { dir, books: books.into_iter().map(Arc::new).collect(), settings, open: HashMap::new(), writer: Some((sender, writer)), failed, stats, words })
    }

    pub fn shared(self) -> Shared {
        Arc::new(Mutex::new(self))
    }

    /// Waits until everything is on disk.
    pub fn flush(&mut self) {
        if let Some((sender, writer)) = self.writer.take() {
            drop(sender);
            let _ = writer.join();
        }
    }

    /// Why the last save failed, if it did.
    pub fn failure(&self) -> Option<String> {
        self.failed.lock().unwrap().clone()
    }

    fn save(&self, save: Save) {
        if let Some((sender, _)) = &self.writer {
            let _ = sender.send(save);
        }
    }

    /// They were changed.
    pub fn save_words(&self) {
        self.save(Save::Words);
    }

    fn save_books(&self) {
        self.save(Save::Books(self.books.clone()));
    }

    /// Everything on the shelf: books that were deleted are gone from it, but not from `rows`.
    pub fn books(&self) -> impl Iterator<Item = &Book> {
        self.on_shelf().map(|b| &**b)
    }

    pub fn on_shelf(&self) -> impl Iterator<Item = &Arc<Book>> {
        // What is on a server that this device doesn't know can't be opened: it isn't shown, as in Readest.
        let servers = &self.settings.abs_servers;
        let is_there = move |b: &Book| !b.is_streamed() || crate::abs::Source::of(b).is_some_and(|s| servers.iter().any(|o| o.id == s.server));
        self.books.iter().filter(move |b| b.deleted_at.is_none() && is_there(b))
    }

    /// Rows of an Audiobookshelf server that are new or others, and those that are gone from it.
    pub(crate) fn put_streamed(&mut self, new: Vec<Book>, gone: &[String]) {
        for book in new {
            match self.row(&book.hash) {
                Some(row) => *row = book,
                None => self.books.push(book.into()),
            }
        }
        for hash in gone {
            if let Some(row) = self.row(hash) {
                row.deleted_at = Some(now());
                row.touch();
            }
        }
        self.save_books();
    }

    pub fn rows(&self) -> &[Arc<Book>] {
        &self.books
    }

    fn row(&mut self, hash: &str) -> Option<&mut Book> {
        self.books.iter_mut().find(|b| b.hash == hash).map(Arc::make_mut)
    }

    pub fn book(&self, hash: &str) -> Option<&Book> {
        self.books.iter().find(|b| b.hash == hash).map(|b| &**b)
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn set(&mut self, change: impl FnOnce(&mut Settings)) {
        let before = self.settings.clone();
        change(&mut self.settings);
        if self.settings != before {
            self.settings.note_shared(&before);
            self.save(Save::Settings(self.settings.clone()));
        }
    }

    /// Changes what isn't news for the other devices.
    pub(crate) fn set_quietly(&mut self, change: impl FnOnce(&mut Settings)) {
        let before = self.settings.clone();
        change(&mut self.settings);
        if self.settings != before {
            self.save(Save::Settings(self.settings.clone()));
        }
    }

    /// Takes in what the cloud has of the shelves and settings. True if any was new.
    pub fn merge_rows(&mut self, rows: Vec<Row>) -> bool {
        let before = self.settings.clone();
        self.set_quietly(|s| s.take_rows(rows));
        self.clear_files(&before);
        self.settings.replicas.rows != before.replicas.rows
    }

    /// The settings in force while a book is open: its own, and for the rest everyone's.
    pub fn settings_in(&self, hash: Option<&str>) -> Settings {
        let mut settings = self.settings.clone();
        if let Some(open) = hash.and_then(|h| self.open.get(h)) {
            let config = open.config();
            let own = config.rest.get(OWN).and_then(Value::as_object).into_iter().flatten();
            own.filter(|(k, _)| VIEW.contains(&k.as_str()) || BOOK.contains(&k.as_str())).for_each(|(k, v)| settings.put(k, v));
        }
        settings
    }

    /// Something else that a book has of its own among its settings.
    pub fn of_book(&self, hash: &str, key: &str) -> Option<Value> {
        self.open.get(hash)?.config().rest.get(OWN)?.get(key).cloned()
    }

    /// What a book's config has besides, as Readest calls it.
    pub fn of_config(&self, hash: &str, key: &str) -> Option<Value> {
        self.open.get(hash)?.config().rest.get(key).cloned()
    }

    pub fn set_of_book(&mut self, hash: &str, key: &str, value: Value) {
        let Some(open) = self.open.get(hash).cloned() else { return };
        {
            let mut config = open.config();
            let own = config.rest.entry(OWN).or_insert_with(|| Value::Object(Map::new()));
            if let Some(own) = own.as_object_mut() {
                own.insert(key.into(), value);
            }
        }
        self.save(Save::Config(open));
    }

    /// Something of a book's settings that other devices take over was changed.
    pub(crate) fn travels(&mut self, hash: &str) {
        let Some(open) = self.open.get(hash).cloned() else { return };
        open.config().sync.view = true;
        self.save(Save::Config(open));
        self.update(hash, |b| b.unsynced = true);
    }

    /// Changes settings while a book is open: for all books, or for that one if the reader said so
    /// or if it is a thing of one book, as its zoom.
    pub fn set_in(&mut self, hash: Option<&str>, change: impl FnOnce(&mut Settings)) {
        let Some(open) = hash.and_then(|h| self.open.get(h)).cloned() else { return self.set(change) };
        let before = self.settings_in(hash);
        let mut after = before.clone();
        change(&mut after);
        let others = after.others(&before);
        if others.is_empty() && after.replicas == before.replicas {
            return;
        }
        let mut all = self.settings.clone();
        let mut config = open.config();
        let had = config.rest.get(OWN).and_then(Value::as_object).cloned().unwrap_or_default();
        let (mut own, mut travels) = (had.clone(), false);
        for key in others {
            travels |= matches!(key.as_str(), "referencePageCount" | "ttsRoles");
            if key == "userStylesheet" && !before.is_global {
                own.insert("userStylesheetsUpdatedAt".into(), now().into());
                travels = true;
            }
            if !BOOK.contains(&key.as_str()) && (before.is_global || !VIEW.contains(&key.as_str())) {
                all.take(&key, &after);
            }
            if let Some(value) = after.field(&key) {
                own.insert(key, value);
            }
        }
        // Only what is different is the book's.
        own.retain(|key, value| all.field(key).as_ref() != Some(value));
        let other = own != had;
        if other {
            config.rest.insert(OWN.into(), Value::Object(own));
        }
        drop(config);
        // Writing it holds it for a moment, for which the window would wait.
        if other {
            self.save(Save::Config(open));
        }
        all.replicas = after.replicas;
        self.set(|s| *s = all);
        if travels && let Some(hash) = hash {
            self.travels(hash);
        }
    }

    /// Copies a font file into the library, for pages to be set in it.
    pub fn add_font(&mut self, path: &Path) -> Result<CustomFont> {
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let family = crate::fonts::add(path)?;
        let bundle = id();
        let to = self.dir.join("Fonts").join(&bundle);
        let byte_size = fs::create_dir_all(&to).and_then(|()| fs::copy(path, to.join(&file))).map_err(|e| format!("Can't keep {file}: {e}"))?;
        let content_id = shared::content_id(path, &mut [file.clone()]).map_err(|e| e.to_string())?;
        let font = CustomFont { id: group_id(&name), name, path: format!("{bundle}/{file}"), family, bundle_dir: bundle, byte_size, content_id, rest: [("downloadedAt".to_owned(), now().into())].into_iter().collect(), ..Default::default() };
        // The same file again takes the place of the one there was, also where that is still in the cloud: then it is called as there.
        let listed = self.settings.custom_fonts.iter().find(|f| f.content_id == font.content_id).cloned();
        let font = match listed {
            Some(f) if f.unavailable => CustomFont { id: f.id, name: f.name, family: f.family, ..font },
            _ => font,
        };
        self.remove_fonts(|f| f.id == font.id || f.content_id == font.content_id);
        self.set(|s| s.custom_fonts.push(font.clone()));
        Ok(font)
    }

    /// Copies a picture into the library, for pages to lie on.
    pub fn add_texture(&mut self, path: &Path) -> Result<CustomTexture> {
        let file = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        image::image_dimensions(path).map_err(|e| format!("{file} isn't a picture this app can use: {e}"))?;
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let bundle = id();
        let to = self.dir.join("Images").join(&bundle);
        let byte_size = fs::create_dir_all(&to).and_then(|()| fs::copy(path, to.join(&file))).map_err(|e| format!("Can't keep {file}: {e}"))?;
        let content_id = shared::content_id(path, &mut [file.clone()]).map_err(|e| e.to_string())?;
        let texture = CustomTexture { id: group_id(&name), name, path: format!("{bundle}/{file}"), bundle_dir: bundle, byte_size, content_id, ..Default::default() };
        // One that is still in the cloud is this one. Pages that lie on it go on doing so.
        let texture = match self.settings.custom_textures.iter().find(|t| t.content_id == texture.content_id) {
            Some(t) => CustomTexture { id: t.id.clone(), ..texture },
            None => texture,
        };
        self.remove_texture(&texture.id);
        self.set(|s| s.custom_textures.push(texture.clone()));
        Ok(texture)
    }

    pub fn remove_texture(&mut self, id: &str) {
        for t in self.settings.custom_textures.iter().filter(|t| t.id == id) {
            // Its own folder, whose name is of this app's making.
            if !t.bundle_dir.is_empty() && t.bundle_dir.chars().all(|c| c.is_ascii_alphanumeric()) {
                let _ = fs::remove_dir_all(self.dir.join("Images").join(&t.bundle_dir));
            }
        }
        self.set(|s| s.custom_textures.retain(|t| t.id != id));
    }

    pub fn remove_fonts(&mut self, which: impl Fn(&CustomFont) -> bool) {
        for f in self.settings.custom_fonts.iter().filter(|f| which(f)) {
            // Its own folder, whose name is of this app's making.
            if !f.bundle_dir.is_empty() && f.bundle_dir.chars().all(|c| c.is_ascii_alphanumeric()) {
                let _ = fs::remove_dir_all(self.dir.join("Fonts").join(&f.bundle_dir));
            }
        }
        self.set(|s| s.custom_fonts.retain(|f| !which(f)));
    }

    pub fn font_paths(&self) -> Vec<PathBuf> {
        self.settings.custom_fonts.iter().filter(|f| !f.unavailable).map(|f| self.dir.join("Fonts").join(&f.path)).collect()
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn book_dir(&self, hash: &str) -> PathBuf {
        book_dir(&self.dir, hash)
    }

    /// The library's copy of a book, or the reader's own file where there is none.
    pub fn book_path(&self, book: &Book) -> PathBuf {
        let copy = self.copy_path(book);
        match &book.file_path {
            Some(own) if !copy.exists() => own.into(),
            _ => copy,
        }
    }

    fn copy_path(&self, book: &Book) -> PathBuf {
        self.book_dir(&book.hash).join(book.file_name())
    }

    pub fn cover_path(&self, hash: &str) -> PathBuf {
        cover_path(&self.dir, hash)
    }

    /// Changes a book's row.
    pub fn update(&mut self, hash: &str, change: impl FnOnce(&mut Book)) {
        if let Some(b) = self.row(hash) {
            change(b);
            self.save_books();
        }
    }

    /// Only where this is so: nothing is written otherwise.
    pub fn update_if(&mut self, hash: &str, is: impl Fn(&Book) -> bool, change: impl FnOnce(&mut Book)) {
        if self.book(hash).is_some_and(is) {
            self.update(hash, change);
        }
    }

    /// A row from the reader's own server: a new book, or what is newer of one that is here.
    pub fn take_in(&mut self, theirs: Book) {
        match self.row(&theirs.hash) {
            Some(own) if own.deleted_at.is_some() && theirs.deleted_at.is_none() => *own = Book { synced: 0, downloaded_at: None, unsynced: true, ..theirs },
            Some(own) => *own = own.with(&theirs),
            None => self.books.push(Book { synced: 0, downloaded_at: None, unsynced: true, ..theirs }.into()),
        }
        self.save_books();
    }

    /// The cloud has these now, as they are here.
    pub fn sent(&mut self, books: &[Book]) {
        let sent: HashMap<&str, u64> = books.iter().map(|b| (&*b.hash, b.changed_at())).collect();
        for book in &mut self.books {
            if let Some(at) = sent.get(&*book.hash) {
                Arc::make_mut(book).synced = *at;
            }
        }
        self.save_books();
    }

    /// A comic gets the pages of its folder as they are now: its place, notes and bookmarks stay on theirs. `moved` says where
    /// each page went.
    pub fn move_pages(&mut self, hash: &str, moved: &[usize], count: usize) -> Result<()> {
        let page_of = |cfi: &str| {
            let rest = cfi.strip_prefix("epubcfi(/6/")?;
            let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            let old = (rest[..end].parse::<usize>().ok()? / 2).checked_sub(1)?;
            Some((*moved.get(old)?, format!("epubcfi(/6/{}{}", (moved.get(old)? + 1) * 2, &rest[end..])))
        };
        let open = self.open_book(hash)?;
        {
            let mut config = open.config();
            if let Some((_, cfi)) = config.location.as_deref().and_then(page_of) {
                config.location = Some(cfi);
            }
            if let Some(page) = config.progress.and_then(|p| moved.get((p.0 as usize).checked_sub(1)?)) {
                config.progress = Some(((page + 1) as f64, count as f64));
            }
            for note in config.booknotes.iter_mut().filter(|n| n.deleted_at.is_none()) {
                let Some((page, cfi)) = page_of(&note.cfi).filter(|n| n.1 != note.cfi) else { continue };
                (note.cfi, note.page) = (cfi, note.page.map(|_| (page + 1) as f64));
                // Newer than what the cloud has of it, which is of the old page.
                note.updated_at = now().max(note.updated_at + 1);
            }
        }
        open.save()
    }

    /// Puts a book `copy_in` copied on the shelf; one that was there stays as it is, but has its file.
    /// Puts a book there. One that is there in another file is the same one: the last file is what it is read from.
    /// Returns those whose other files are still in the cloud.
    pub fn add(&mut self, mut book: Book) -> Vec<String> {
        let mut left = Vec::new();
        let known = told_apart(&book);
        let is_same = |b: &&Arc<Book>| b.hash != book.hash && b.deleted_at.is_none() && b.format == book.format && (b.meta_hash.is_some() && b.meta_hash == book.meta_hash || known.is_some() && told_apart(b) == known);
        let others: Vec<Book> = self.books.iter().filter(is_same).map(|b| (**b).clone()).collect();
        // With a place or notes that can't be read, both stay.
        if !others.is_empty() && self.carry_over(&others, &book.hash).is_ok() {
            if !self.books.iter().any(|b| b.hash == book.hash) {
                self.take_place(&others[0], &book);
            }
            for old in &others {
                let _ = self.delete(&old.hash); // At worst a file is left, which Manage Cache finds.
                if old.uploaded_at.is_some() {
                    left.push(old.hash.clone());
                }
            }
        }
        match self.row(&book.hash) {
            Some(here) => {
                here.downloaded_at = book.downloaded_at;
                // Where it was read from before is known from here on, and so is another file that is the same.
                let known = here.file_path.take().into_iter().chain(here.alt_file_paths.take().unwrap_or_default()).chain(book.alt_file_paths.take().unwrap_or_default());
                let others: Vec<String> = known.filter(|p| Some(p) != book.file_path.as_ref()).collect::<std::collections::BTreeSet<_>>().into_iter().collect();
                (here.file_path, here.alt_file_paths) = (book.file_path, (!others.is_empty()).then_some(others));
                here.page_count = here.page_count.or(book.page_count);
                here.metadata = here.metadata.take().or(book.metadata);
                if here.deleted_at.take().is_some() {
                    here.created_at = book.created_at;
                }
                here.touch();
            }
            None => {
                book.synced = 0;
                self.books.push(book.into());
            }
        }
        self.save_books();
        left
    }

    /// The place that is furthest on, and the notes of all of these, for the file they are read from now.
    fn carry_over(&mut self, from: &[Book], to: &str) -> Result<()> {
        let mut all = self.open_book(to)?.config().clone();
        for old in from {
            crate::keep::join(&mut all, self.open_book(&old.hash)?.config().clone());
        }
        // The cloud knows none of it by this file.
        all.sync = Synced::default();
        for (key, value) in [("bookHash", Some(to)), ("metaHash", from[0].meta_hash.as_deref())] {
            if let (Some(own), Some(value)) = (all.rest.get_mut(key), value) {
                *own = value.into();
            }
        }
        let open = self.open_book(to)?;
        *open.config() = all;
        open.save()
    }

    /// The row of a book for a newer file of it: what the reader did stays, and what the file says is new.
    fn take_place(&mut self, old: &Book, new: &Book) {
        let mut row = Book { hash: new.hash.clone(), meta_hash: new.meta_hash.clone(), source_title: new.source_title.clone(), page_count: new.page_count, ..old.clone() };
        (row.uploaded_at, row.downloaded_at, row.synced, row.unsynced) = (None, new.downloaded_at, 0, true);
        let object = |b: &Book| b.metadata.as_ref().and_then(Value::as_object).cloned().unwrap_or_default();
        let (edited, fresh) = (object(old), object(new));
        let is_own = |field: &str| crate::edits::original(&edited).contains_key(field);
        // A PDF goes by its file's name, or what it was called instead.
        if !is_own("title") && row.format != "PDF" {
            row.title = new.title.clone();
        }
        if !is_own("author") {
            row.author = new.author.clone();
        }
        row.metadata = Some(crate::edits::keep(&edited, fresh).into());
        if row.reading_status.as_deref() == Some("finished") {
            // It was the other file that was read to its end.
            row.reading_status = Some("unread".into());
            row.reading_status_updated_at = Some(now().max(row.reading_status_updated_at.unwrap_or(0) + 1));
        }
        row.cover_hash = new.cover_hash.clone();
        if old.cover_updated_at.is_some() {
            for name in ["cover.png", "cover.jpg"] {
                let _ = fs::copy(self.book_dir(&old.hash).join(name), self.book_dir(&new.hash).join(name));
            }
            row.cover_hash = old.cover_hash.clone();
        }
        row.created_at = new.created_at;
        self.books.push(row.into());
    }

    /// Puts a book there to be read, but in no library, as Readest does with a file that is only opened.
    pub fn add_passing(&mut self, mut book: Book) {
        // One that is there stays as it is, in the library or not.
        if let Some(here) = self.row(&book.hash) {
            here.downloaded_at = book.downloaded_at;
        } else {
            book.deleted_at = Some(now());
            book.synced = book.changed_at();
            self.books.push(book.into());
        }
        self.save_books();
    }

    /// Takes a book in from a backup, by Readest's rules. Whether it is new here.
    pub(crate) fn put_back(&mut self, mut backup: Book) -> bool {
        backup.unsynced = true;
        let new = match self.row(&backup.hash) {
            None => {
                backup.synced = 0;
                self.books.push(backup.into());
                true
            }
            Some(here) => {
                let was = here.clone();
                let (updated, created) = (was.updated_at.max(backup.updated_at), was.created_at.min(backup.created_at));
                let file = backup.downloaded_at.or(was.downloaded_at);
                *here = if backup.updated_at > was.updated_at { backup.clone() } else { was.clone() };
                (here.updated_at, here.created_at, here.downloaded_at, here.synced, here.unsynced) = (updated, created, file, was.synced, true);
                // Only deleted where both say so. One that comes back is newer than its end, so that it does everywhere.
                here.deleted_at = was.deleted_at.zip(backup.deleted_at).map(|(a, b)| a.max(b));
                if let Some(end) = was.deleted_at.filter(|_| backup.deleted_at.is_none()) {
                    here.updated_at = now().max(end + 1);
                    here.synced = 0;
                }
                false
            }
        };
        self.save_books();
        new
    }

    /// Of the books that are open, by their hash.
    pub(crate) fn open_configs(&self) -> HashMap<String, Open> {
        self.open.clone()
    }

    /// The config of a book, one for all who have it open.
    pub fn open_book(&mut self, hash: &str) -> Result<Open> {
        if let Some(open) = self.open.get(hash) {
            return Ok(open.clone());
        }
        let dir = self.book_dir(hash);
        if let Some(book) = self.book(hash) {
            crate::feeds::begin(&dir, book)?;
        }
        let config = load(&dir.join("config.json"))?.unwrap_or_default();
        Ok(self.opened(hash, config))
    }

    /// One that is open already stays as it is.
    fn opened(&mut self, hash: &str, config: Config) -> Open {
        let path = self.book_dir(hash).join("config.json");
        self.open.entry(hash.into()).or_insert_with(|| Open { hash: hash.into(), path, config: Arc::new(Mutex::new(config)), saving: Arc::default() }).clone()
    }

    /// The same to look into the book with only: nothing is kept of what is done there.
    pub fn peek_book(&self, hash: &str) -> Open {
        let known = self.open.get(hash).map(|o| o.config().clone());
        let config = known.or_else(|| load(&self.book_dir(hash).join("config.json")).ok().flatten()).unwrap_or_default();
        Open { hash: hash.into(), path: PathBuf::new(), config: Arc::new(Mutex::new(config)), saving: Arc::default() }
    }

    /// What was searched for before in a book, or for all of them: the last first.
    pub fn recent(&self, of: &str) -> Vec<String> {
        let mut all: HashMap<String, Vec<String>> = load(&self.dir.join("searches.json")).ok().flatten().unwrap_or_default();
        all.remove(of).unwrap_or_default()
    }

    pub fn set_recent(&self, of: &str, terms: Vec<String>) {
        let path = self.dir.join("searches.json");
        let mut all: HashMap<String, Vec<String>> = load(&path).ok().flatten().unwrap_or_default();
        if terms.is_empty() { all.remove(of) } else { all.insert(of.to_owned(), terms) };
        let _ = store(&path, &all); // then it is only shorter
    }

    /// Forgets the configs nobody has open.
    pub fn close_books(&mut self) {
        self.open.retain(|_, open| Arc::strong_count(&open.config) > 1);
    }

    /// Notes that a book was read, and how far: `progress` is the page and pages.
    /// `last`: the end of it is in sight.
    pub fn read(&mut self, hash: &str, progress: (f64, f64), last: bool) {
        self.update(hash, |b| {
            let status = b.reading_status.as_deref();
            let finished = last || progress.0 >= progress.1 && progress.1 > 0.0;
            if finished && status != Some("finished") {
                b.reading_status = Some("finished".into());
                b.reading_status_updated_at = Some(now().max(b.reading_status_updated_at.unwrap_or(0) + 1));
            } else if status == Some("unread") {
                b.reading_status = None;
                b.reading_status_updated_at = Some(now().max(b.reading_status_updated_at.unwrap_or(0) + 1));
            }
            b.progress = Some(progress);
            b.unsynced = true;
            b.touch();
        });
    }

    /// Deletes a book's file from this device. Its place and notes stay, for when it is back.
    pub fn delete_file(&mut self, hash: &str) -> Result<()> {
        let Some(book) = self.book(hash) else { return Ok(()) };
        // The library's own copy: the file of a book that is read where it is stays there.
        let path = self.copy_path(book);
        match fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("Can't delete the book: {e}")),
            _ => {}
        }
        let _ = fs::remove_file(self.book_dir(hash).join(crate::search::TEXTS));
        let _ = crate::pdf::plans::clear(&self.book_dir(hash));
        let _ = fs::remove_dir_all(self.book_dir(hash).join("abs-offline"));
        self.update(hash, |b| b.downloaded_at = b.is_feed().then(now));
        Ok(())
    }

    /// Takes a book off the shelf here, and wherever else the cloud tells of it.
    pub fn delete(&mut self, hash: &str) -> Result<()> {
        self.delete_file(hash)?;
        let _ = fs::remove_file(self.cover_path(hash));
        let _ = fs::remove_file(self.book_dir(hash).join("cover.png"));
        self.update(hash, |b| {
            b.deleted_at = Some(now());
            b.file_sync_deletion_requested_at = b.deleted_at;
            b.touch();
        });
        Ok(())
    }

    /// Deletes a book with all that was read of it and noted in it, and not only its file.
    pub fn purge(&mut self, hash: &str) -> Result<()> {
        self.delete(hash)?;
        self.open.remove(hash);
        // What is still to be written there would come back, or be in the way.
        let (told, settled) = mpsc::channel();
        self.save(Save::Settled(told));
        let _ = settled.recv();
        match fs::remove_dir_all(self.book_dir(hash)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("Can't delete the book: {e}")),
            _ => {}
        }
        self.update(hash, |b| {
            // The status has a clock of its own: without a later time the cloud gives it back.
            let at = b.reading_status_updated_at.map_or(now(), |t| now().max(t + 1));
            (b.progress, b.reading_status, b.reading_status_updated_at) = (None, None, Some(at));
            b.unsynced = false;
        });
        Ok(())
    }

    /// Takes in rows from the cloud. Returns the books whose cover is there and not here, or newer.
    pub fn merge_books(&mut self, cloud: Vec<Book>) -> Vec<String> {
        let mut covers = Vec::new();
        let known: HashMap<String, usize> = self.books.iter().enumerate().map(|(i, b)| (b.hash.clone(), i)).collect();
        for row in cloud {
            if row.hash.is_empty() {
                continue;
            }
            match known.get(&row.hash).map(|&i| Arc::make_mut(&mut self.books[i])) {
                Some(here) => {
                    let newer = row.cover_updated_at > here.cover_updated_at && row.cover_hash != here.cover_hash;
                    if row.deleted_at.is_none() && row.uploaded_at.is_some() && newer {
                        covers.push(row.hash.clone());
                    }
                    *here = here.merged(row);
                }
                // One that never was in the cloud can't be read here: it isn't shown, as in Readest.
                None if (row.uploaded_at.is_some() || row.has_no_file()) && row.deleted_at.is_none() => {
                    covers.push(row.hash.clone());
                    let synced = row.changed_at();
                    self.books.push(Book { synced, downloaded_at: row.is_feed().then(now), unsynced: false, ..row }.into());
                }
                None => {}
            }
        }
        self.save_books();
        covers
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        self.flush();
    }
}

/// For whoever knows where the library is and doesn't need the rest of it.
pub fn cover_path(library: &Path, hash: &str) -> PathBuf {
    book_dir(library, hash).join("cover.jpg")
}

/// The hash may come from a cloud or a backup: whatever it says, this is a folder in `Books`.
fn book_dir(library: &Path, hash: &str) -> PathBuf {
    library.join("Books").join(Path::new(hash).file_name().unwrap_or("none".as_ref()))
}

/// Version 0.1 kept the shelf and settings in one file, and highlights in notes.json.
fn upgrade(dir: &Path, old: &Value, settings_path: &Path) -> Result<Vec<Book>> {
    let mut books = Vec::new();
    for row in old["books"].as_array().into_iter().flatten() {
        let mut book: Book = serde_json::from_value(json!({
            "hash": row["hash"], "title": row["title"], "author": row["author"], "format": "EPUB",
            "createdAt": row["updatedAt"], "updatedAt": row["updatedAt"], "downloadedAt": row["updatedAt"],
        })).unwrap_or_default();
        let dir = book_dir(dir, &book.hash);
        if let Ok(epub) = epub::Book::open(&dir.join("book.epub")) {
            describe(&mut book, &epub.metadata, None);
            book.page_count = Some(epub.locations() as f64);
            let pages = epub.locations() as f64;
            book.progress = row["progress"].as_f64().filter(|p| *p > 0.0).map(|p| ((p * pages).ceil().max(1.0), pages));
        }
        if let Some(notes) = load::<Value>(&dir.join("notes.json"))? {
            let mut config = Config { location: notes["location"].as_str().map(str::to_owned), progress: book.progress, updated_at: book.updated_at, ..Config::default() };
            for h in notes["highlights"].as_array().into_iter().flatten() {
                let text = |key: &str| h[key].as_str().unwrap_or_default().to_owned();
                let mut note = Note::new("annotation", text("cfi"), text("text"));
                note.created_at = h["createdAt"].as_u64().unwrap_or(note.created_at);
                (note.updated_at, note.style, note.color) = (note.created_at, Some("highlight".into()), Some(text("color")));
                config.booknotes.push(note);
            }
            store(&dir.join("config.json"), &config)?;
            book.unsynced = true;
        }
        books.push(book);
    }
    let mut settings = Settings::default();
    if let Some(size) = old["settings"]["fontSize"].as_f64() {
        settings.default_font_size = size as f32;
    }
    store(settings_path, &settings)?;
    store(&dir.join("library.json"), &books)?;
    Ok(books)
}

/// Fills in what the file itself says about a book.
fn describe(book: &mut Book, m: &epub::Metadata, salt: Option<&str>) {
    book.meta_hash = Some(meta_hash(&m.title, &m.authors, &m.identifiers, salt));
    book.source_title = Some(book.title.clone());
    let mut metadata = m.to_json();
    let series = match metadata["belongsTo"]["series"].clone() {
        Value::Null if book.format == "CBZ" => book.original_filename.as_deref().and_then(formats::comic::series_in),
        Value::Null => None,
        series => Some(series),
    };
    if let Some(series) = series {
        metadata["series"] = series["name"].clone();
        if let Some(n) = series["position"].as_str().and_then(leading_number) {
            metadata["seriesIndex"] = n.into();
        }
        metadata["belongsTo"]["series"] = series;
    }
    book.metadata = Some(metadata);
}

/// As JavaScript's parseFloat: "012a" is 12.
fn leading_number(s: &str) -> Option<f64> {
    let s = s.trim();
    let end = s.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || *i == 0 && *c == '-')).map_or(s.len(), |(i, _)| i);
    s[..end].trim_end_matches('.').parse().ok()
}

/// Fills in what a book's file says about it. `name` is what the file is called, which is what the book is where it says nothing.
/// Returns the cover.
pub(crate) fn about(book: &mut Book, path: &Path, name: &str) -> Result<Option<Vec<u8>>> {
    let stem = name.rsplit_once('.').map_or(name, |n| n.0);
    if book.format == "PDF" {
        let info = pdf::info(path)?;
        book.title = stem.to_owned();
        book.author = info.authors.join(", ");
        // Titles of PDFs often say nothing, so Readest adds the file's name to what tells them apart.
        let title = if info.title.trim().is_empty() { stem.to_owned() } else { info.title.clone() };
        book.meta_hash = Some(meta_hash(&title, &info.authors, &[], Some(stem)));
        book.source_title = Some(title.clone());
        book.page_count = Some(info.pages as f64);
        book.metadata = Some(json!({ "title": title, "author": info.authors.join(", ") }));
        return Ok(info.cover);
    }
    let named = |m: &mut epub::Metadata, of: &str| {
        if m.title.trim().is_empty() || m.title == name || m.title == of {
            m.title = stem.to_owned();
        }
    };
    if book.format == "M4B" {
        let said = crate::audiobook::about(path)?;
        book.title = if said.title.is_empty() { stem.to_owned() } else { said.title };
        book.author = said.author;
        // The parts of one book share those, so the file's name tells them apart.
        book.meta_hash = Some(meta_hash(&book.title, &[book.author.clone()], &[], Some(stem)));
        book.source_title = Some(book.title.clone());
        book.duration = Some(said.duration);
        book.metadata = Some(json!({ "title": book.title, "author": book.author, "language": "" }));
        return Ok(said.cover);
    }
    if book.format == "CBZ" {
        let mut comic = formats::comic::Comic::open(path)?;
        named(&mut comic.metadata, &formats::name_of(path));
        (book.title, book.author) = (comic.metadata.title.clone(), comic.metadata.authors.join(", "));
        describe(book, &comic.metadata, None);
        book.page_count = Some(comic.pages() as f64);
        return Ok(comic.cover());
    }
    let mut epub = match formats::open(path, &book.format, Some(name))? {
        Some(made) => made.into(),
        None => epub::Book::open(path)?,
    };
    named(&mut epub.metadata, name);
    (book.title, book.author) = (epub.metadata.title.clone(), epub.author.clone());
    describe(book, &epub.metadata, (book.format == "HTML").then_some(stem));
    book.page_count = Some(epub.locations() as f64);
    Ok(epub.cover.as_ref().and_then(|c| epub.read(c).ok()))
}

/// Copies a book into a library's folder, unless it is there. Slow: not for a UI's thread.
pub fn copy_in(library: &Path, path: &Path) -> Result<Book> {
    take_in(library, path, false)
}

/// The same, or it stays where it is and is read from there: then the library only has its cover.
pub fn take_in(library: &Path, path: &Path, in_place: bool) -> Result<Book> {
    let io = |e: std::io::Error| format!("Can't add {}: {e}", path.display());
    let file_name = path.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let format = formats::format(path)?;
    if format == "TXT" {
        // It is an EPUB from here on.
        let name = formats::name_of(path);
        let made = library.join(format!("text-{}.part", uuid::Uuid::new_v4()));
        let id = hash(path).map_err(io)?;
        let book = formats::plain::to_epub(path, &name, &id).and_then(|bytes| fs::write(&made, bytes).map_err(io)).and_then(|()| copy_in(library, &made));
        let _ = fs::remove_file(&made);
        return book.map(|b| Book { original_filename: Some(file_name), alt_file_paths: in_place.then(|| vec![path.to_string_lossy().into_owned()]), ..b });
    }
    let mut book = Book { created_at: now(), original_filename: Some(file_name), ..Book::default() };
    (book.updated_at, book.downloaded_at) = (book.created_at, Some(book.created_at));
    book.format = format.into();
    let cover = about(&mut book, path, &formats::name_of(path))?;
    book.hash = hash(path).map_err(io)?;
    let dir = book_dir(library, &book.hash);
    fs::create_dir_all(&dir).map_err(io)?;
    let to = dir.join(book.file_name());
    let own = (in_place && !path.starts_with(library)).then(|| path.to_string_lossy().into_owned());
    if to.exists() {
        book.alt_file_paths = own.map(|p| vec![p]);
    } else if own.is_some() {
        book.file_path = own;
    } else {
        fs::copy(path, dir.join("book.part")).map_err(io)?;
        fs::rename(dir.join("book.part"), &to).map_err(io)?;
    }
    if let Some(cover) = cover {
        book.cover_hash = save_cover(&dir, &cover);
    }
    Ok(book)
}

/// Keeps a cover as it came, for the cloud, and a small one for the shelf. Its hash, if it is a picture.
pub(crate) fn save_cover(dir: &Path, cover: &[u8]) -> Option<String> {
    let small = thumbnail(cover)?;
    fs::write(dir.join("cover.png"), cover).ok()?;
    // Half a cover, should the app end now, would be taken for one.
    fs::write(dir.join("cover.part"), small).ok()?;
    fs::rename(dir.join("cover.part"), dir.join("cover.jpg")).ok()?;
    hash(&dir.join("cover.png")).ok()
}

/// None when there is no file. A file that can't be read is an error: writing over it would lose it.
pub(crate) fn load<T: DeserializeOwned>(path: &Path) -> Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map(Some).map_err(|e| format!("{} is damaged: {e}", path.display())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("Can't read {}: {e}", path.display())),
    }
}

/// Through a synced temporary file, so that a crash leaves the old file or the new one.
pub(crate) fn store(path: &Path, value: &impl Serialize) -> Result<()> {
    store_text(path, &serde_json::to_vec_pretty(value).map_err(|e| format!("Can't save {}: {e}", path.display()))?)
}

pub(crate) fn store_text(path: &Path, text: &[u8]) -> Result<()> {
    let part = path.with_extension("part");
    let write = || {
        fs::create_dir_all(path.parent().unwrap_or(path))?;
        let mut file = File::create(&part)?;
        file.write_all(text)?;
        file.sync_all()?;
        fs::rename(&part, path)
    };
    write().map_err(|e: std::io::Error| format!("Can't save {}: {e}", path.display()))
}

fn thumbnail(bytes: &[u8]) -> Option<Vec<u8>> {
    let cover = crate::picture(bytes)?.thumbnail(400, 600).into_rgb8();
    let mut out = std::io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&cover).ok()?;
    Some(out.into_inner())
}

/// A folder's id, as Readest makes it of its name.
pub(crate) fn group_id(name: &str) -> String {
    let mut md5 = Md5::new();
    md5.update(name);
    hex(md5)[..7].to_owned()
}

/// Where the parts begin that a file of this length is known by.
pub(crate) fn sampled(len: u64) -> impl Iterator<Item = u64> {
    (-1i32..=10).map(|i| u64::from(1024i32.wrapping_shl((2 * i) as u32 & 31).max(0) as u32)).take_while(move |s| *s < len)
}

/// Readest's book hash (its utils/md5.ts `partialMD5`): the MD5 of 1 KB at 0, 1K, 4K, 16K, ... 1G.
/// JavaScript's shift wraps the first and last offsets, which come out as 0 or as these.
pub fn hash(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut md5 = Md5::new();
    for start in sampled(len) {
        file.seek(SeekFrom::Start(start))?;
        let mut chunk = Vec::with_capacity(1024);
        Read::by_ref(&mut file).take(1024).read_to_end(&mut chunk)?;
        md5.update(&chunk);
    }
    Ok(hex(md5))
}

fn hex(md5: Md5) -> String {
    md5.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// What Readest knows the editions of one book by (its utils/book.ts `getMetadataHash`).
pub fn meta_hash(title: &str, authors: &[String], identifiers: &[epub::Identifier], file: Option<&str>) -> String {
    let ids = preferred(identifiers);
    let mut source = format!("{title}|{}|{}", authors.join(","), ids.join(","));
    if let Some(file) = file {
        source += &format!("|{file}");
    }
    let mut md5 = Md5::new();
    md5.update(source.nfc().collect::<String>());
    hex(md5)
}

/// What the exports of one book have in common where each has an id of its own (Readest's `getStableMetadataHash`).
fn told_apart(book: &Book) -> Option<String> {
    static ID: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap());
    if ["PDF", "HTML", "FB2", "FBZ", "M4B"].contains(&&*book.format) {
        return None;
    }
    let meta = book.metadata.as_ref()?.as_object()?;
    let mut source = meta.clone();
    source.extend(crate::edits::original(meta));
    let all = match source.get("altIdentifier").or(source.get("identifier"))? {
        Value::Array(all) => all.clone(),
        one => vec![one.clone()],
    };
    let ids: Vec<epub::Identifier> = all.iter().map(|v| epub::Identifier { scheme: v["scheme"].as_str().map(str::to_owned), value: v.as_str().or(v["value"].as_str()).unwrap_or_default().to_owned() }).collect();
    let passing = |id: &epub::Identifier| ID.is_match(&if id.scheme.is_some() { id.value.clone() } else { id.normalized() });
    let lasting: Vec<epub::Identifier> = ids.iter().filter(|id| !passing(id)).cloned().collect();
    (lasting.len() < ids.len()).then(|| meta_hash(&crate::edits::text_of("title", &source), &crate::edits::all_of(source.get("author")), &lasting, None))
}

/// What `meta_hash` is made of: the title, the authors and the identifiers.
pub fn told_by(book: &Book) -> (String, Vec<String>, Vec<String>) {
    let all: Vec<&Value> = match book.meta("altIdentifier").or(book.meta("identifier")) {
        Some(Value::Array(all)) => all.iter().collect(),
        one => one.into_iter().collect(),
    };
    let ids: Vec<epub::Identifier> = all.iter().map(|v| epub::Identifier { scheme: v["scheme"].as_str().map(str::to_owned), value: v.as_str().or(v["value"].as_str()).unwrap_or_default().to_owned() }).collect();
    let title = book.metadata.as_ref().and_then(Value::as_object).map(|m| crate::edits::text_of("title", m)).unwrap_or_default();
    (title, crate::edits::all_of(book.meta("author")), preferred(&ids))
}

/// One that is surely the book's own, or all of them.
fn preferred(identifiers: &[epub::Identifier]) -> Vec<String> {
    let one = ["uuid", "calibre", "isbn"].iter().find_map(|scheme| {
        identifiers.iter().find(|id| match &id.scheme {
            Some(s) => s.to_lowercase() == *scheme,
            None => id.value.to_lowercase().contains(scheme),
        })
    });
    match one {
        Some(id) => vec![id.normalized()],
        None => identifiers.iter().map(|id| id.normalized()).filter(|v| !v.is_empty()).collect(),
    }
}

/// Whether a position from the cloud is further on than this one. Pages are cut differently
/// everywhere, so only where they start counts.
pub(crate) fn is_ahead(cloud: &str, here: Option<&str>) -> bool {
    here.is_none_or(|here| cfi::compare(&cfi::start(here), &cfi::start(cloud)).is_lt())
}

#[test]
fn read_aloud_screen_lock_is_independent_of_the_book_lock() {
    let mut settings: Settings = serde_json::from_str("{}").unwrap();
    assert!(!settings.keeps_screen_awake(true, true));
    settings.put("ttsScreenWakeLock", &Value::Bool(true));
    assert!(settings.keeps_screen_awake(true, true));
    assert!(settings.keeps_screen_awake(false, true));
    assert!(!settings.keeps_screen_awake(true, false));
    settings.screen_wake_lock = true;
    assert!(settings.keeps_screen_awake(true, false));
    assert!(!settings.keeps_screen_awake(false, false));
    settings.tts_screen_wake_lock = false;
    assert!(settings.keeps_screen_awake(true, false));
    assert!(!settings.keeps_screen_awake(false, true));
}

#[test]
fn restored_progress_uses_page_turn_time_even_with_pending_settings() {
    let position = |page: usize, at| Config {
        location: Some(crate::reader::page_cfi(page)), progress: Some((page as f64 + 1., 10.)), updated_at: at, ..Default::default()
    };
    let mut local = position(4, 100);
    for stale in [position(7, 90), position(3, 100), Config { updated_at: 101, ..Default::default() }] {
        local.take_newer_position(&stale);
        assert_eq!(local, position(4, 100));
    }
    local.sync.turned_at = Some(100);
    local.sync.view = true;
    local.updated_at = 500;
    local.take_newer_position(&position(4, 500)); // the local view update echoed back
    assert_eq!(local.reading_time(), 100);
    for (page, at) in [(2, 110), (2, 120), (7, 130)] {
        let remote = position(page, at);
        local.take_newer_position(&remote);
        assert_eq!((local.reading_time(), local.progress, &local.location), (at, remote.progress, &remote.location));
        assert!(local.sync.view);
    }
}
