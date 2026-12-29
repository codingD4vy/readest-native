//! Device-local analysis, independent of fonts and screen dimensions. The
//! original PDF remains the only copy of the images and math.
use super::{Pdf, reflow::{self, Options}};
use crate::{Result, library};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{fs, io::{self, Read}, path::{Path, PathBuf}, sync::{Mutex, atomic::{AtomicU64, Ordering::Relaxed}}};

const FOLDER: &str = "reflow";
const VERSION: u32 = 2;
static WRITES: Mutex<()> = Mutex::new(());
static REVISION: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize, Deserialize, PartialEq)]
struct Source {
    version: u32,
    options: Options,
    total: usize,
    size: u64,
    modified: std::time::SystemTime,
    hash: String,
}

#[derive(Serialize, Deserialize)]
struct Index {
    source: Source,
    generation: String,
}

#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub saved: usize,
    pub total: usize,
    pub original: usize,
    pub bytes: u64,
}

pub fn revision() -> u64 {
    REVISION.load(Relaxed)
}

fn index(folder: &Path) -> Option<Index> {
    library::load(&folder.join("index.json")).ok().flatten()
}

pub fn available(dir: &Path) -> bool {
    dir.join(FOLDER).join("saved").is_file()
}

pub fn summary(dir: &Path) -> Option<Summary> {
    let folder = dir.join(FOLDER);
    let index = index(&folder)?;
    let mut info = Summary { total: index.source.total, ..Default::default() };
    for entry in fs::read_dir(folder).ok()?.flatten() {
        let path = entry.path();
        info.bytes += entry.metadata().map_or(0, |m| m.len());
        let original = path.extension().is_some_and(|s| s == "original");
        if (original || path.extension().is_some_and(|s| s == "plan"))
            && path.file_stem()?.to_str()?.parse::<usize>().is_ok_and(|n| n < info.total) {
            info.saved += 1;
            info.original += usize::from(original);
        }
    }
    (info.saved > 0).then_some(info)
}

/// Only remove the generated data. Preferences, annotations and positions
/// belong to the book even after every plan is gone.
pub fn clear(dir: &Path) -> io::Result<()> {
    let _guard = library::lock(&WRITES);
    remove(&dir.join(FOLDER))
}

fn remove(folder: &Path) -> io::Result<()> {
    match fs::remove_dir_all(folder) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        other => other?,
    }
    REVISION.fetch_add(1, Relaxed);
    Ok(())
}

#[derive(Clone)]
pub(crate) struct Store {
    folder: PathBuf,
    generation: String,
}

impl Store {
    pub(crate) fn open(dir: &Path, file: &Path, total: usize, options: Options) -> io::Result<Self> {
        let meta = file.metadata()?;
        let source = Source {
            version: VERSION, total, options, size: meta.len(), modified: meta.modified()?,
            hash: library::hash(file)?,
        };
        let folder = dir.join(FOLDER);
        let _guard = library::lock(&WRITES);
        let generation = match index(&folder) {
            Some(old) if old.source == source => old.generation,
            _ => {
                remove(&folder)?;
                let generation = uuid::Uuid::new_v4().to_string();
                library::store(&folder.join("index.json"), &Index { source, generation: generation.clone() }).map_err(io::Error::other)?;
                generation
            }
        };
        Ok(Self { folder, generation })
    }

    // A clear or a change of options invalidates even a worker already painting.
    pub(super) fn is_current(&self) -> bool {
        index(&self.folder).is_some_and(|current| self.generation == current.generation)
    }

    pub(super) fn load<T: DeserializeOwned>(&self, page: usize) -> Option<T> {
        let file = {
            let _guard = library::lock(&WRITES);
            if !self.is_current() { return None }
            fs::File::open(self.folder.join(format!("{page}.plan")))
                .or_else(|_| fs::File::open(self.folder.join(format!("{page}.original")))).ok()?
        };
        // Truncated or damaged entries are ordinary misses.
        let mut data = Vec::new();
        GzDecoder::new(file).take(16 << 20).read_to_end(&mut data).ok()?;
        serde_json::from_slice(&data).ok()
    }

    pub(super) fn save<T: Serialize>(&self, page: usize, plan: &T, original: bool) -> io::Result<()> {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        serde_json::to_writer(&mut encoder, plan)?;
        let compressed = encoder.finish()?;
        let _guard = library::lock(&WRITES);
        if !self.is_current() { return Err(io::Error::other("Saved reflow was cleared or replaced")) }
        let path = self.folder.join(format!("{page}.plan"));
        let other = path.with_extension("original");
        let (wanted, old) = if original { (other, path) } else { (path, other) };
        library::store_text(&wanted, &compressed).map_err(io::Error::other)?;
        let _ = fs::remove_file(old);
        let flag = self.folder.join("saved");
        if !flag.is_file() {
            fs::File::create(flag)?;
            REVISION.fetch_add(1, Relaxed);
        }
        Ok(())
    }
}

fn nearby(start: usize, total: usize) -> impl Iterator<Item = usize> {
    let at = start.min(total.saturating_sub(1));
    (0..total).flat_map(move |distance| {
        [Some(at + distance).filter(|&i| i < total), at.checked_sub(distance).filter(|_| distance != 0)]
            .into_iter().flatten()
    })
}

/// Explicit whole-book preparation runs off the reader thread and can resume.
pub fn prepare(dir: &Path, file: &Path, options: Options, start: usize, cancelled: impl Fn() -> bool) -> Result<()> {
    if cancelled() { return Ok(()) }
    let pdf = Pdf::open(file)?;
    let store = Store::open(dir, file, pdf.pages(), options).map_err(|e| e.to_string())?;
    let pages = nearby(start, pdf.pages()).take_while(|_| !cancelled() && store.is_current());
    reflow::prepare(&pdf, options, &store, pages)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_near_the_reader_and_visits_each_page_once() {
        assert_eq!(nearby(2, 6).collect::<Vec<_>>(), [2, 3, 1, 4, 0, 5]);
        assert_eq!(nearby(17, 3).collect::<Vec<_>>(), [2, 1, 0]);
        assert_eq!(nearby(0, 0).next(), None);
    }

    #[test]
    fn layouts_are_local_replaceable_and_safe_to_clear() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        fs::create_dir(&dir).unwrap();
        let file = dir.join("book.pdf");
        fs::write(&file, "source").unwrap();
        fs::write(dir.join("config.json"), "notes").unwrap();
        let open = || Store::open(&dir, &file, 5, Options::default()).unwrap();
        let store = open();
        assert!(!available(&dir));
        store.save(1, &vec![42; 1000], false).unwrap();
        store.save(4, &vec![5], true).unwrap();
        assert!(available(&dir));
        let info = summary(&dir).unwrap();
        assert_eq!((info.saved, info.total, info.original), (2, 5, 1));
        assert!(info.bytes > 0);
        assert_eq!(open().load::<Vec<u16>>(1).unwrap(), vec![42; 1000]);
        fs::write(store.folder.join("1.plan"), "truncated").unwrap();
        assert!(open().load::<Vec<u16>>(1).is_none());
        fs::write(&file, "source revised").unwrap();
        assert!(open().load::<Vec<u16>>(4).is_none());
        assert!(!store.is_current());
        let fresh = open();
        fresh.save(2, &"temporary", false).unwrap();
        let options = Options { math: reflow::Math::Text, ..Default::default() };
        let changed = Store::open(&dir, &file, 5, options).unwrap();
        assert!(changed.load::<String>(2).is_none());
        assert!(!fresh.is_current());
        changed.save(2, &"new", false).unwrap();
        clear(&dir).unwrap();
        assert!(changed.save(1, &"late", false).is_err());
        assert!(!available(&dir) && summary(&dir).is_none());
        assert_eq!(fs::read_to_string(file).unwrap(), "source revised");
        assert_eq!(fs::read_to_string(dir.join("config.json")).unwrap(), "notes");
        fs::remove_dir_all(dir).unwrap();
    }
}
