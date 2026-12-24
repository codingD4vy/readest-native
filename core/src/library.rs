//! Books on this device and what the reader did in them. A book is known by the same hash as in
//! Readest, and places are CFIs, so that the two can sync.
//!
//!   library.json          the shelf
//!   Books/HASH/book.epub, cover.jpg, notes.json

use crate::{Result, epub::Book};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub hash: String,
    pub title: String,
    pub author: String,
    /// Milliseconds since 1970: when it was last opened, or added.
    pub updated_at: u64,
    /// 0 to 1.
    #[serde(default)]
    pub progress: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Highlight {
    pub cfi: String,
    pub text: String,
    /// `yellow`, `red`, `green`, `blue` or `violet`, as Readest names them.
    pub color: String,
    pub created_at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notes {
    pub location: Option<String>,
    pub highlights: Vec<Highlight>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub font_size: f32,
    pub line_height: f32,
    pub justify: bool,
    pub dark: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { font_size: 18.0, line_height: 1.5, justify: true, dark: false }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Shelf {
    books: Vec<Entry>,
    settings: Settings,
}

/// The shelf in memory. A thread writes it to disk, so that no call waits for that; `flush`
/// before the app ends.
pub struct Library {
    dir: PathBuf,
    shelf: Shelf,
    writer: Option<(mpsc::Sender<Shelf>, JoinHandle<()>)>,
    failed: Arc<Mutex<Option<String>>>,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl Library {
    pub fn open(dir: PathBuf) -> Result<Self> {
        fs::create_dir_all(dir.join("Books")).map_err(|e| format!("Can't use {}: {e}", dir.display()))?;
        let path = dir.join("library.json");
        let shelf = load(&path)?.unwrap_or_default();
        let (sender, shelves) = mpsc::channel::<Shelf>();
        let failed = Arc::new(Mutex::new(None));
        let failure = failed.clone();
        let writer = thread::spawn(move || {
            while let Ok(shelf) = shelves.recv() {
                let latest = shelves.try_iter().last().unwrap_or(shelf);
                *failure.lock().unwrap() = store(&path, &latest).err();
            }
        });
        Ok(Self { dir, shelf, writer: Some((sender, writer)), failed })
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

    fn save(&self) {
        if let Some((sender, _)) = &self.writer {
            let _ = sender.send(self.shelf.clone());
        }
    }

    /// The shelf, last read first.
    pub fn books(&self) -> Vec<Entry> {
        let mut books = self.shelf.books.clone();
        books.sort_by_key(|b| std::cmp::Reverse(b.updated_at));
        books
    }

    pub fn settings(&self) -> &Settings {
        &self.shelf.settings
    }

    pub fn set_settings(&mut self, settings: Settings) {
        self.shelf.settings = settings;
        self.save();
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn book_dir(&self, hash: &str) -> PathBuf {
        book_dir(&self.dir, hash)
    }

    pub fn cover_path(&self, hash: &str) -> PathBuf {
        self.book_dir(hash).join("cover.jpg")
    }

    /// Puts a book `copy_in` copied on the shelf, if it isn't there.
    pub fn add(&mut self, book: Entry) {
        if !self.shelf.books.iter().any(|b| b.hash == book.hash) {
            self.shelf.books.push(book);
            self.save();
        }
    }

    /// Notes that a book was read, and how far.
    pub fn set_progress(&mut self, hash: &str, progress: f64) {
        if let Some(b) = self.shelf.books.iter_mut().find(|b| b.hash == hash) {
            (b.progress, b.updated_at) = (progress, now());
            self.save();
        }
    }

    /// Takes a book off the shelf, with its file and notes.
    pub fn remove(&mut self, hash: &str) -> Result<()> {
        fs::remove_dir_all(self.book_dir(hash)).map_err(|e| format!("Can't delete the book: {e}"))?;
        self.shelf.books.retain(|b| b.hash != hash);
        self.save();
        Ok(())
    }
}

impl Drop for Library {
    fn drop(&mut self) {
        self.flush();
    }
}

fn book_dir(library: &Path, hash: &str) -> PathBuf {
    library.join("Books").join(hash)
}

/// Copies a book into a library's folder, unless it is there. Slow: not for a UI's thread.
pub fn copy_in(library: &Path, path: &Path) -> Result<Entry> {
    let book = Book::open(path)?;
    let io = |e| format!("Can't add {}: {e}", path.display());
    let hash = hash(path).map_err(io)?;
    let dir = book_dir(library, &hash);
    fs::create_dir_all(&dir).map_err(io)?;
    if !dir.join("book.epub").exists() {
        fs::copy(path, dir.join("book.part")).map_err(io)?;
        fs::rename(dir.join("book.part"), dir.join("book.epub")).map_err(io)?;
    }
    if let Some(cover) = book.cover.as_ref().and_then(|c| book.read(c).ok()).and_then(|c| thumbnail(&c)) {
        fs::write(dir.join("cover.jpg"), cover).map_err(io)?;
    }
    let name = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let title = if book.title.is_empty() { name } else { book.title.clone() };
    Ok(Entry { hash, title, author: book.author.clone(), updated_at: now(), progress: 0.0 })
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
    let part = path.with_extension("part");
    let write = || {
        let mut file = File::create(&part)?;
        file.write_all(&serde_json::to_vec_pretty(value)?)?;
        file.sync_all()?;
        fs::rename(&part, path)
    };
    write().map_err(|e| format!("Can't save {}: {e}", path.display()))
}

fn thumbnail(bytes: &[u8]) -> Option<Vec<u8>> {
    let cover = image::load_from_memory(bytes).ok()?.thumbnail(400, 600).into_rgb8();
    let mut out = std::io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85).encode_image(&cover).ok()?;
    Some(out.into_inner())
}

/// Readest's book hash (its utils/md5.ts `partialMD5`): the MD5 of 1 KB at 0, 1K, 4K, 16K, ... 1G.
/// JavaScript's shift wraps the first and last offsets, which come out as 0 or as these.
pub fn hash(path: &Path) -> std::io::Result<String> {
    let mut file = File::open(path)?;
    let len = file.metadata()?.len();
    let mut md5 = Md5::new();
    for i in -1i32..=10 {
        let start = u64::from(1024i32.wrapping_shl((2 * i) as u32 & 31).max(0) as u32).min(len);
        if start >= len {
            break;
        }
        file.seek(SeekFrom::Start(start))?;
        let mut chunk = Vec::with_capacity(1024);
        Read::by_ref(&mut file).take(1024).read_to_end(&mut chunk)?;
        md5.update(&chunk);
    }
    Ok(md5.finalize().iter().map(|b| format!("{b:02x}")).collect())
}
