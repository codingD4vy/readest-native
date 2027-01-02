//! Device-local analysis, independent of fonts and screen dimensions. The
//! original PDF remains the only copy of the images and math.
use super::{Pdf, reflow::{self, Options, Quality}};
use crate::{Result, library};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{collections::BTreeSet, fs, io::{self, Read}, path::{Path, PathBuf}, sync::{Mutex, atomic::{AtomicU64, Ordering::Relaxed}}};

// Keep the original directory and schema for previously saved Fast pages.
// High Accuracy plans also depend on the detector and splitting algorithm.
fn folder(dir: &Path, quality: Quality) -> PathBuf {
    dir.join(match quality {
        Quality::Fast => "reflow",
        Quality::HighAccuracy => "reflow-ha-v1",
    })
}
const VERSION: u32 = 3;
// A compatible analysis change should never discard readable offline pages.
fn engine(quality: Quality) -> u32 {
    match quality {
        Quality::Fast => 4,
        Quality::HighAccuracy => 12,
    }
}
static WRITES: Mutex<()> = Mutex::new(());
static REVISION: AtomicU64 = AtomicU64::new(0);
// The shelf only needs the first saved page. The progress slider needs every page.
static SAVES: AtomicU64 = AtomicU64::new(0);

pub fn page_revision() -> u64 {
    revision().wrapping_add(SAVES.load(Relaxed))
}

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
    #[serde(default)]
    engine: u32,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    older: BTreeSet<usize>,
}

#[derive(Clone, Debug, Default)]
pub struct Summary {
    pub options: Options,
    pub saved: usize,
    pub total: usize,
    pub original: usize,
    pub older: BTreeSet<usize>,
    pub bytes: u64,
}

pub fn revision() -> u64 {
    REVISION.load(Relaxed)
}

fn index(folder: &Path) -> Option<Index> {
    library::load(&folder.join("index.json")).ok().flatten()
}

pub fn available(dir: &Path) -> bool {
    [Quality::Fast, Quality::HighAccuracy].iter().any(|&q| folder(dir, q).join("saved").is_file())
}

pub fn summary(dir: &Path) -> Option<Summary> {
    summary_for(dir, Quality::Fast).or_else(|| summary_for(dir, Quality::HighAccuracy))
}

fn saved_page(path: &Path, total: usize) -> Option<(usize, bool)> {
    let original = match path.extension()?.to_str()? {
        "original" => true,
        "plan" => false,
        _ => return None,
    };
    let n = path.file_stem()?.to_str()?.parse::<usize>().ok()?;
    (n < total).then_some((n, original))
}

/// Read file names only, off the UI thread. A saved original is a finished decision too.
pub fn prepared(dir: &Path, options: Options, pages: usize) -> Vec<bool> {
    let folder = folder(dir, options.quality);
    let mut ready = vec![false; pages];
    if index(&folder).is_some_and(|i| i.source.options == options && i.source.total == pages)
        && let Ok(entries) = fs::read_dir(folder) {
        for entry in entries.flatten() {
            if let Some((n, _)) = saved_page(&entry.path(), pages) { ready[n] = true; }
        }
    }
    ready
}

pub fn summary_for(dir: &Path, quality: Quality) -> Option<Summary> {
    let folder = folder(dir, quality);
    let index = index(&folder)?;
    let mut info = Summary { options: index.source.options, total: index.source.total, ..Default::default() };
    for entry in fs::read_dir(folder).ok()?.flatten() {
        info.bytes += entry.metadata().map_or(0, |m| m.len());
        if let Some((n, original)) = saved_page(&entry.path(), info.total) {
            if index.engine < engine(quality) || index.older.contains(&n) {
                info.older.insert(n);
            }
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
    remove(&folder(dir, Quality::Fast))?;
    remove(&folder(dir, Quality::HighAccuracy))
}

pub fn clear_mode(dir: &Path, quality: Quality) -> io::Result<()> {
    let _guard = library::lock(&WRITES);
    remove(&folder(dir, quality))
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
    refresh: bool,
}

impl Store {
    pub(crate) fn open(dir: &Path, file: &Path, total: usize, options: Options) -> io::Result<Self> {
        Self::open_for(dir, file, total, options, false)
    }

    fn open_for(dir: &Path, file: &Path, total: usize, options: Options, refresh: bool) -> io::Result<Self> {
        let meta = file.metadata()?;
        let source = Source {
            version: VERSION, total, options, size: meta.len(), modified: meta.modified()?,
            hash: library::hash(file)?,
        };
        let folder = folder(dir, options.quality);
        let _guard = library::lock(&WRITES);
        let generation = match index(&folder) {
            Some(old) if old.source == source => old.generation,
            _ if refresh => return Err(io::Error::other("The PDF or its reflow settings changed. Rebuild to replace the saved version.")),
            Some(_) if options.quality == Quality::HighAccuracy && !super::model::installed() => {
                return Err(io::Error::other("Install High Accuracy before replacing saved pages."));
            }
            _ => {
                remove(&folder)?;
                let generation = uuid::Uuid::new_v4().to_string();
                library::store(&folder.join("index.json"), &Index { engine: engine(source.options.quality), source, generation: generation.clone(), older: BTreeSet::new() }).map_err(io::Error::other)?;
                generation
            }
        };
        Ok(Self { folder, generation, refresh })
    }

    // A clear or a change of options invalidates even a worker already painting.
    pub(super) fn is_current(&self) -> bool {
        index(&self.folder).is_some_and(|current| self.generation == current.generation)
    }

    pub(super) fn load<T: DeserializeOwned>(&self, page: usize) -> Option<T> {
        if self.refresh { return None }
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
        let mut current = index(&self.folder).filter(|i| i.generation == self.generation)
            .ok_or_else(|| io::Error::other("Saved reflow was cleared or replaced"))?;
        let migrate = current.engine < engine(current.source.options.quality);
        if migrate {
            current.older = summary_for(self.folder.parent().unwrap(), current.source.options.quality)
                .map_or_else(BTreeSet::new, |s| s.older);
            current.engine = engine(current.source.options.quality);
        }
        let path = self.folder.join(format!("{page}.plan"));
        let other = path.with_extension("original");
        let (wanted, old) = if original { (other, path) } else { (path, other) };
        library::store_text(&wanted, &compressed).map_err(io::Error::other)?;
        let _ = fs::remove_file(old);
        // Commit the new analysis first. An interruption can leave a page
        // marked old, but never removes a good page before its replacement.
        if current.older.remove(&page) || migrate {
            library::store(&self.folder.join("index.json"), &current).map_err(io::Error::other)?;
        }
        SAVES.fetch_add(1, Relaxed);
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

/// Replace just the current page or the pages made by an older engine.
pub fn refresh(dir: &Path, file: &Path, options: Options, start: usize, single: bool, cancelled: impl Fn() -> bool) -> Result<()> {
    if cancelled() { return Ok(()) }
    if options.quality == Quality::HighAccuracy && !super::model::installed() {
        return Err("Install High Accuracy before refreshing saved pages.".into());
    }
    let pdf = Pdf::open(file)?;
    let store = Store::open_for(dir, file, pdf.pages(), options, true).map_err(|e| e.to_string())?;
    let older = summary_for(dir, options.quality).ok_or("No saved pages to refresh.")?.older;
    let pages = nearby(start, pdf.pages())
        .take(if single { 1 } else { pdf.pages() })
        .filter(|p| single || older.contains(p))
        .take_while(|_| !cancelled() && store.is_current());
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
    fn preferences_saved_before_quality_default_to_fast() {
        let previous: Options = serde_json::from_str(r#"{"math":"text","notes":"popup"}"#).unwrap();
        assert_eq!(previous.quality, Quality::Fast);
        assert_eq!(previous.math, reflow::Math::Text);
        assert_eq!(previous.notes, reflow::Notes::Popup);
    }

    #[test]
    fn refresh_preserves_other_pages_and_rejects_changed_options() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let file = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/sample-paper.pdf");
        let options = Options::default();
        prepare(&dir, &file, options, 0, || false).unwrap();
        let folder = folder(&dir, Quality::Fast);
        let path = folder.join("index.json");
        let mut old: serde_json::Value = library::load(&path).unwrap().unwrap();
        old.as_object_mut().unwrap().remove("engine");
        library::store(&path, &old).unwrap();
        let pages = summary(&dir).unwrap().older;
        assert!(pages.len() >= 2);
        let changed = Options { math: reflow::Math::Text, ..options };
        assert!(refresh(&dir, &file, changed, 1, true, || false).is_err());
        refresh(&dir, &file, options, 1, true, || true).unwrap();
        assert_eq!(summary(&dir).unwrap().older, pages);
        let other = folder.join("0.plan");
        let other = if other.is_file() { other } else { other.with_extension("original") };
        let bytes = fs::read(&other).unwrap();
        refresh(&dir, &file, options, 1, true, || false).unwrap();
        let info = summary(&dir).unwrap();
        assert_eq!(info.saved, pages.len());
        assert_eq!(info.older.len(), pages.len() - 1);
        assert!(!info.older.contains(&1));
        assert_eq!(bytes, fs::read(other).unwrap());
        refresh(&dir, &file, options, 0, false, || false).unwrap();
        assert!(summary(&dir).unwrap().older.is_empty());
        fs::remove_dir_all(dir).unwrap();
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
        assert_eq!(prepared(&dir, info.options, 5), [false, true, false, false, true]);
        assert_eq!(prepared(&dir, info.options, 3), [false; 3]);
        assert_eq!(prepared(&dir, Options { math: reflow::Math::Text, ..info.options }, 5), [false; 5]);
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
        let high = Options { quality: Quality::HighAccuracy, ..options };
        let guided = Store::open(&dir, &file, 5, high).unwrap();
        guided.save(2, &"guided", false).unwrap();
        assert_eq!(changed.load::<String>(2).as_deref(), Some("new"));
        assert_eq!(guided.load::<String>(2).as_deref(), Some("guided"));
        clear_mode(&dir, Quality::Fast).unwrap();
        assert!(available(&dir) && guided.is_current());
        assert!(summary_for(&dir, Quality::Fast).is_none());
        assert_eq!(summary_for(&dir, Quality::HighAccuracy).unwrap().saved, 1);
        let fast = Store::open(&dir, &file, 5, options).unwrap();
        fast.save(0, &"both", false).unwrap();
        fs::write(dir.join("reflow.json"), "options").unwrap();
        clear(&dir).unwrap();
        assert!(!fast.is_current() && !guided.is_current());
        assert_eq!(fs::read_to_string(dir.join("reflow.json")).unwrap(), "options");
        assert!(changed.save(1, &"late", false).is_err());
        assert!(!available(&dir) && summary(&dir).is_none());
        assert_eq!(fs::read_to_string(file).unwrap(), "source revised");
        assert_eq!(fs::read_to_string(dir.join("config.json")).unwrap(), "notes");
        fs::remove_dir_all(dir).unwrap();
    }
}
