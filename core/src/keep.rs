//! What keeps a library: its backups, moving it, what is left behind in it, reading its books' metadata
//! again, and the PIN before it. A backup is Readest's (its services/backupService.ts), and goes both ways.

use crate::folder::Kind;
use crate::{
    formats, homes::Home, ink::merge, kosync::Kosync, opds::Catalog, readwise::Readwise, trackers::Tracker,
    Result,
    cloud::safe_name,
    library::{Book, Config, Library, Note, Settings, Shared, VIEW_KEYS, about, load, lock, now, save_cover, store},
    replica::CustomTheme,
    services::{Prompt, Service},
    speech::served,
};
use aws_lc_rs::{constant_time, pbkdf2, rand};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{BufWriter, Read, Write},
    num::NonZeroU32,
    path::{Path, PathBuf},
    time::Duration,
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

/// Told of each step: how many are done, of how many, and what is next.
pub type Told<'a> = &'a mut dyn FnMut(usize, usize, &str);

const DRIVES: [(&str, Kind); 3] = [("googleDrive", Kind::GoogleDrive), ("onedrive", Kind::OneDrive), ("dropbox", Kind::Dropbox)];
/// Where Readest keeps those of its settings that are neither a view's nor the system's.
const READ: &[&str] = &[
    "sideBarWidth", "isSideBarPinned", "notebookWidth", "isNotebookPinned", "notebookActiveTab", "highlightStyle", "highlightStyles", "customHighlightColors", "userHighlightColors", "defaultHighlightLabels",
    "customTtsHighlightColors", "handwritingColor", "handwritingWidth", "handwritingTool", "handwritingMarkerColor", "handwritingMarkerWidth", "handwritingToolsPlaces", "translateTargetLang",
];
/// A view's there, though here one book can't have its own.
const VIEW_TOO: &[&str] = &["ttsRate", "ttsSentenceGap", "ttsParagraphGap", "ttsPauseAfterSentence"];
/// Only this app has these where it has them.
const OURS: &[&str] = &["themeMode", "themeColor", "libraryThemeMode", "libraryThemeColor", "ttsPreferredVoices", "ttsFavoriteVoices", "syncBooks", "paragraphFontScale", "flashing", "translateProvider"];
/// This device's: neither saved nor taken from a backup. Fonts and pictures have files, which a backup hasn't; and services have keys, which
/// see to themselves.
const DEVICE: &[&str] = &[
    "replicas", "lastOpenBook", "syncedAt", "lastSyncedAtBooks", "customFonts", "customTextures", "pinCodeEnabled", "pinCodeHash", "pinCodeSalt", "isSideBarVisible", "keepOffline", "kosync", "readwise", "bookorbit", "grimmory", "hardcover", "neodb", "notion", "pagebound", "anilist", "opdsCatalogs", "absServers", "customTranslators", "translationPrompts", "customTtsServices",
    "localsendPaired", "webdav", "s3", "googleDrive", "onedrive", "dropbox", "obsidian", "savedBookCoverForLockScreen", "externalLibraryFolders", "autoImportFolders", "autoImportFlattenFolders", "autoImportFolderFormats", "autoImportFolderMinSizes", "autoImportFolderGroups", "folderChoice",
];

fn fields(settings: &Settings) -> Map<String, Value> {
    serde_json::to_value(settings).ok().and_then(|v| v.as_object().cloned()).unwrap_or_default()
}

/// The settings as Readest's settings.json has them.
/// `keys`: with what the reader signs in to services by. Without it, those services aren't in it at all.
fn outward(settings: &Settings, keys: bool) -> Value {
    let (mut top, mut view, mut read, mut ours) = (Map::new(), Map::new(), Map::new(), Map::new());
    for (key, value) in fields(settings) {
        let key_is = |list: &[&str]| list.contains(&&*key);
        if key_is(DEVICE) {
            continue;
        }
        let to = if key_is(READ) { &mut read } else if VIEW_KEYS.iter().any(|v| key_is(v)) || key_is(VIEW_TOO) { &mut view } else if key_is(OURS) { &mut ours } else { &mut top };
        to.insert(key, value);
    }
    let to = view.remove("translationTargetLang").unwrap_or_default();
    view.insert("translateTargetLang".into(), to);
    view.insert("ttsHighlightOptions".into(), json!({ "style": settings.tts_highlight_style, "color": settings.tts_highlight_color }));
    read.insert("customThemes".into(), json!(settings.replicas.themes()));
    if keys {
        top.extend([("kosync".to_owned(), json!(settings.kosync)), ("readwise".to_owned(), json!(settings.readwise))]);
        top.extend(Home::ALL.map(|h| (h.key().to_owned(), json!(h.of(settings)))));
        top.extend(Tracker::ALL.map(|t| (t.key().to_owned(), json!(t.of(settings)))));
        // Which device this is, and when it was there last, is its own.
        let own = |mut v: Value| {
            v.as_object_mut().into_iter().for_each(|o| ["deviceId", "lastSyncedAt"].iter().for_each(|k| drop(o.remove(*k))));
            v
        };
        top.extend([("webdav".to_owned(), own(json!(settings.webdav))), ("s3".to_owned(), own(json!(settings.s3)))]);
        top.extend(DRIVES.map(|(key, kind)| (key.to_owned(), own(json!(kind.drive(settings))))));
    }
    let catalogs = settings.opds_catalogs.iter().map(|c| {
        let mut c = c.clone();
        if !keys {
            (c.username, c.password, c.custom_headers) = (None, None, Default::default());
            c.rest.remove("accessToken");
        }
        c
    });
    top.insert("opdsCatalogs".into(), json!(catalogs.collect::<Vec<_>>()));
    let servers = settings.abs_servers.iter().map(|s| match keys {
        true => s.clone(),
        false => crate::abs::Server { username: None, password: None, access_token: None, refresh_token: None, ..s.clone() },
    });
    top.insert("absServers".into(), json!(servers.collect::<Vec<_>>()));
    // Readest's names of these, without their keys as the catalogs.
    let (mut ais, mut voices) = (settings.custom_translators.clone(), settings.custom_tts_services.clone());
    if !keys {
        ais.iter_mut().for_each(|s| s.api_key.clear());
        voices.iter_mut().for_each(|s| s.api_key.clear());
    }
    top.extend([("customTranslators".to_owned(), json!(ais)), ("translationPrompts".to_owned(), json!(settings.translation_prompts)), ("customTTSServices".to_owned(), json!(voices))]);
    top.extend([("globalViewSettings".to_owned(), view.into()), ("globalReadSettings".to_owned(), read.into()), ("readestNative".to_owned(), ours.into())]);
    top.into()
}

/// Those of a list that are what they should be. Readest writes null for some of what isn't there.
fn listed<T: serde::de::DeserializeOwned>(all: &Value) -> Vec<T> {
    let plain = |v: &Value| v.as_object().map(|o| o.iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k.clone(), v.clone())).collect::<Map<_, _>>());
    all.as_array().into_iter().flatten().filter_map(plain).filter_map(|o| serde_json::from_value(o.into()).ok()).collect()
}

/// Adds one to those there are. One that is there already is only replaced if that is wanted.
fn put<T>(all: &mut Vec<T>, theirs: T, id: fn(&T) -> &str, over: bool) {
    match all.iter_mut().find(|own| id(own) == id(&theirs)) {
        Some(own) => if over { *own = theirs },
        None => all.push(theirs),
    }
}

/// These settings, with what a backup has of them.
fn inward(current: &Settings, backup: &Value) -> Settings {
    let mut all = fields(current);
    let mut settings = current.clone();
    let parts = [backup, &backup["globalViewSettings"], &backup["globalReadSettings"], &backup["readestNative"]];
    let highlight = &backup["globalViewSettings"]["ttsHighlightOptions"];
    let own = [("ttsHighlightStyle", &highlight["style"]), ("ttsHighlightColor", &highlight["color"]), ("translationTargetLang", &backup["globalViewSettings"]["translateTargetLang"])];
    let theirs = parts.iter().filter_map(|p| p.as_object()).flatten().map(|(k, v)| (k.as_str(), v)).chain(own);
    for (key, value) in theirs {
        if DEVICE.contains(&key) || !all.contains_key(key) || value.is_null() && !all[key].is_null() {
            continue;
        }
        // One that isn't what it should be leaves this device's as it is.
        let was = all.insert(key.into(), value.clone()).unwrap_or_default();
        match serde_json::from_value::<Settings>(Value::Object(all.clone())) {
            Ok(with) => settings = with,
            Err(_) => drop(all.insert(key.into(), was)),
        }
    }
    settings.replicas = current.replicas.clone();
    // An account is replaced as a whole, by one that can sign in: keys never go to another server than their own.
    let has = |of: &Value, key: &str| of[key].as_str().is_some_and(|k| !k.is_empty());
    if let Some(theirs) = Some(&backup["kosync"]).filter(|k| has(k, "userkey")).and_then(|k| Kosync::deserialize(k).ok()) {
        settings.kosync = theirs;
    }
    if let Some(theirs) = Some(&backup["readwise"]).filter(|k| has(k, "accessToken")).and_then(|k| Readwise::deserialize(k).ok()) {
        settings.readwise = theirs;
    }
    for h in Home::ALL {
        if let Some(theirs) = crate::homes::Account::deserialize(&backup[h.key()]).ok().filter(|a| h.is_known(a)) {
            *h.of_mut(&mut settings) = theirs;
        }
    }
    for t in Tracker::ALL {
        if let Some(theirs) = Some(&backup[t.key()]).filter(|k| has(k, "accessToken")).and_then(|k| crate::trackers::Account::deserialize(k).ok()) {
            *t.of_mut(&mut settings) = theirs;
            // What was sent may be of another account.
            for link in t.of_mut(&mut settings).rest.get_mut("series").and_then(Value::as_object_mut).into_iter().flatten() {
                link.1["progress"] = 0.into();
            }
        }
    }
    if let Some(mut theirs) = Some(&backup["webdav"]).filter(|k| has(k, "password")).and_then(|k| crate::folder::WebDav::deserialize(k).ok()) {
        (theirs.ways.device_id, theirs.ways.last_synced_at) = (current.webdav.ways.device_id.clone(), 0);
        settings.webdav = theirs;
    }
    if let Some(mut theirs) = Some(&backup["s3"]).filter(|k| has(k, "secretAccessKey")).and_then(|k| crate::folder::S3::deserialize(k).ok()) {
        (theirs.ways.device_id, theirs.ways.last_synced_at) = (current.s3.ways.device_id.clone(), 0);
        settings.s3 = theirs;
    }
    for (key, kind) in DRIVES {
        if let Some(mut theirs) = Some(&backup[key]).filter(|k| has(k, "refreshToken")).and_then(|k| crate::folder::drives::Drive::deserialize(k).ok()) {
            (theirs.ways.device_id, theirs.ways.last_synced_at) = (kind.ways(current).device_id.clone(), 0);
            *kind.drive_mut(&mut settings) = theirs;
        }
    }
    for theirs in backup["opdsCatalogs"].as_array().into_iter().flatten().filter_map(|c| Catalog::deserialize(c).ok()).filter(|c| !c.url.is_empty()) {
        match settings.opds_catalogs.iter_mut().find(|c| c.url == theirs.url) {
            Some(own) if theirs.password.is_some() => *own = theirs,
            Some(_) => {}
            None => settings.opds_catalogs.push(theirs.named()),
        }
    }
    for theirs in listed::<crate::abs::Server>(&backup["absServers"]) {
        let keyed = theirs.password.is_some();
        put(&mut settings.abs_servers, theirs, |s| &s.id, keyed);
    }
    for theirs in listed::<Service>(&backup["customTranslators"]) {
        let keyed = !theirs.api_key.is_empty();
        put(&mut settings.custom_translators, theirs, |s| &s.id, keyed);
    }
    for theirs in listed::<Prompt>(&backup["translationPrompts"]) {
        put(&mut settings.translation_prompts, theirs, |s| &s.id, true);
    }
    for theirs in listed::<served::Service>(&backup["customTTSServices"]) {
        let keyed = !theirs.api_key.is_empty();
        put(&mut settings.custom_tts_services, theirs, |s| &s.id, keyed);
    }
    for theme in backup["globalReadSettings"]["customThemes"].as_array().into_iter().flatten() {
        if let Ok(theme) = CustomTheme::deserialize(theme) {
            settings.replicas.set_theme(&theme, true);
        }
    }
    settings
}

/// Saves the library, the settings, or both to a zip file.
pub fn back_up(library: &Shared, to: &Path, books: bool, settings: bool, keys: bool, told: Told) -> Result<()> {
    let part = to.with_extension("zip.part");
    let made = write_backup(library, &part, books, settings, keys, told).and_then(|()| fs::rename(&part, to).map_err(|e| e.to_string()));
    if made.is_err() {
        let _ = fs::remove_file(&part);
    }
    made
}

fn write_backup(library: &Shared, to: &Path, books: bool, settings: bool, keys: bool, told: Told) -> Result<()> {
    let text = |e: std::io::Error| e.to_string();
    let failed = |e: zip::result::ZipError| e.to_string();
    let mut zip = ZipWriter::new(BufWriter::new(File::create(to).map_err(text)?));
    let small = SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
    let (rows, own, open) = {
        let library = lock(library);
        (library.rows().to_vec(), outward(library.settings(), keys), library.open_configs())
    };
    if books {
        let rows: Vec<Value> = rows.iter().map(|b| {
            let mut row = json!(b);
            if let Some(row) = row.as_object_mut() {
                row.retain(|key, _| key != "synced" && key != "unsynced");
            }
            row
        }).collect();
        zip.start_file("library.json", small).map_err(failed)?;
        zip.write_all(&serde_json::to_vec_pretty(&rows).unwrap_or_default()).map_err(text)?;
    }
    if settings {
        zip.start_file("settings.json", small).map_err(failed)?;
        zip.write_all(&serde_json::to_vec_pretty(&own).unwrap_or_default()).map_err(text)?;
    }
    if books {
        let stats = lock(library).stats.clone();
        let stats = lock(&stats).to_backup();
        zip.start_file("statistics.json", small).map_err(failed)?;
        zip.write_all(&serde_json::to_vec(&stats).unwrap_or_default()).map_err(text)?;
        let words = lock(library).words.clone();
        let words = lock(&words).to_backup();
        if let Some(words) = words {
            zip.start_file("vocabulary.json", small).map_err(failed)?;
            zip.write_all(&serde_json::to_vec(&words).unwrap_or_default()).map_err(text)?;
        }
        let live: Vec<&Book> = rows.iter().map(|b| &**b).filter(|b| b.deleted_at.is_none()).collect();
        let files: Vec<(PathBuf, String)> = live.iter().flat_map(|b| {
            let library = lock(library);
            let name = format!("{}.{}", safe_name(b.source_title.as_deref().unwrap_or(&b.title)), formats::ending(&b.format));
            let dir = library.book_dir(&b.hash);
            [(library.book_path(b), name), (dir.join("cover.png"), "cover.png".into()), (dir.join("config.json"), "config.json".into())].map(|(p, n)| (p, format!("{}/{n}", b.hash)))
        }).filter(|(path, name)| path.is_file() || name.strip_suffix("/config.json").is_some_and(|hash| open.contains_key(hash))).collect();
        for (i, (path, name)) in files.iter().enumerate() {
            told(i + 1, files.len(), name);
            if name.ends_with("/config.json") {
                // One that is read right now is ahead of its file.
                let config = match open.get(name.trim_end_matches("/config.json")) {
                    Some(open) => Ok(open.config().clone()),
                    None => load::<Config>(path).map(Option::unwrap_or_default),
                };
                zip.start_file(name, small).map_err(failed)?;
                // One that can't be read goes in as it is: it isn't nothing.
                let bytes = match config {
                    Ok(config) => serde_json::to_vec(&Config { sync: Default::default(), ..config }).unwrap_or_default(),
                    Err(_) => fs::read(path).map_err(text)?,
                };
                zip.write_all(&bytes).map_err(text)?;
                continue;
            }
            let mut file = File::open(path).map_err(text)?;
            let large = file.metadata().map_err(text)?.len() >= u64::from(u32::MAX);
            // Books and pictures are packed already.
            zip.start_file(name, SimpleFileOptions::default().compression_method(CompressionMethod::Stored).large_file(large)).map_err(failed)?;
            std::io::copy(&mut file, &mut zip).map_err(text)?;
        }
    }
    let file = zip.finish().map_err(failed)?.into_inner().map_err(|e| e.to_string())?;
    file.sync_all().map_err(text)
}

#[derive(Debug, Default, PartialEq)]
pub struct Restored {
    pub added: usize,
    pub updated: usize,
    /// Files of books that are damaged in the backup.
    pub damaged: usize,
    pub library: bool,
    pub settings: bool,
}

/// Takes a backup in beside what is here.
pub fn restore(library: &Shared, from: &Path, told: Told) -> Result<Restored> {
    let mut zip = File::open(from).map_err(|e| e.to_string()).and_then(|f| ZipArchive::new(f).map_err(|e| e.to_string()))?;
    let read = |zip: &mut ZipArchive<File>, name: &str| -> Option<Vec<u8>> {
        let (mut file, mut bytes) = (zip.by_name(name).ok()?, Vec::new());
        file.read_to_end(&mut bytes).ok()?;
        Some(bytes)
    };
    let (books, settings) = (read(&mut zip, "library.json"), read(&mut zip, "settings.json"));
    if books.is_none() && settings.is_none() {
        return Err("Invalid backup file: missing library.json and settings.json".into());
    }
    let mut done = Restored { library: books.is_some(), ..Restored::default() };
    if let Some(books) = books {
        let books: Vec<Book> = serde_json::from_slice(&books).map_err(|e| e.to_string())?;
        restore_books(library, &mut zip, books, &mut done, told)?;
    }
    if let Some(stats) = read(&mut zip, "statistics.json").and_then(|s| serde_json::from_slice(&s).ok()) {
        let here = lock(library).stats.clone();
        lock(&here).from_backup(&stats)?;
    }
    if let Some(backup) = read(&mut zip, "vocabulary.json") {
        let words = lock(library).words.clone();
        // The rest of a backup is worth having without them.
        let _ = lock(&words).from_backup(&backup).inspect_err(|e| eprintln!("vocabulary.json: {e}"));
        lock(library).save_words();
    }
    if let Some(settings) = settings {
        match serde_json::from_slice::<Value>(&settings) {
            Ok(backup) => {
                let mut library = lock(library);
                let with = inward(library.settings(), &backup);
                library.set(|s| *s = with);
                done.settings = true;
            }
            Err(e) if !done.library => return Err(e.to_string()),
            Err(_) => {}
        }
    }
    Ok(done)
}

fn restore_books(library: &Shared, zip: &mut ZipArchive<File>, backup: Vec<Book>, done: &mut Restored, told: Told) -> Result<()> {
    let text = |e: std::io::Error| e.to_string();
    let is_hash = |s: &str| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit());
    // Only what lies right in a book's folder: nothing in the file says where else to write.
    let mut files: HashMap<String, Vec<(usize, String)>> = HashMap::new();
    for i in 0..zip.len() {
        let name = zip.name_for_index(i).and_then(std::result::Result::ok).unwrap_or_default().into_owned();
        if let Some((hash, file)) = name.split_once('/') && is_hash(hash) && !file.is_empty() && !file.contains(['/', '\\']) {
            files.entry(hash.into()).or_default().push((i, file.into()));
        }
    }
    let known: HashSet<&str> = backup.iter().map(|b| b.hash.as_str()).collect();
    let strays: Vec<String> = files.keys().filter(|h| !known.contains(h.as_str())).cloned().collect();
    let total = files.values().map(Vec::len).sum::<usize>();
    let mut at = 0;
    let books = backup.into_iter().filter(|b| is_hash(&b.hash)).map(|b| (b.hash.clone(), Some(b))).chain(strays.into_iter().map(|h| (h, None)));
    for (hash, backup) in books {
        let (dir, here) = {
            let library = lock(library);
            (library.book_dir(&hash), library.book(&hash).cloned())
        };
        // A book of which the backup only has the files is only taken in where there is none.
        if backup.is_none() && here.as_ref().is_some_and(|b| b.deleted_at.is_none()) {
            continue;
        }
        let (mut config, mut has_file, mut drawings) = (None, None, Vec::new());
        for (i, name) in files.remove(&hash).unwrap_or_default() {
            at += 1;
            told(at, total, &format!("{hash}/{name}"));
            let Ok(mut file) = zip.by_index(i) else {
                done.damaged += 1;
                continue;
            };
            let kind = name.rsplit_once('.').map(|n| n.1.to_lowercase()).unwrap_or_default();
            fs::create_dir_all(&dir).map_err(text)?;
            match name.as_str() {
                "config.json" | "cover.png" | "ink.json" => {
                    let mut bytes = Vec::new();
                    let mut whole = file.read_to_end(&mut bytes).is_ok();
                    if name == "config.json" {
                        config = serde_json::from_slice::<Config>(&bytes).ok().filter(|_| whole);
                    } else if name == "ink.json" {
                        // As if the config had them, as one from before there was this file does.
                        whole = merge::unpack(&bytes).filter(|_| whole).map(|notes| drawings = notes).is_some();
                    } else if whole {
                        save_cover(&dir, &bytes);
                    }
                    if !whole || name == "config.json" && config.is_none() {
                        done.damaged += 1;
                    }
                }
                _ if backup.as_ref().map_or(formats::NAMES.iter().any(|f| formats::ending(f) == kind), |b| formats::ending(&b.format) == kind) => {
                    let part = dir.join("restored.part");
                    let mut to = File::create(&part).map_err(text)?;
                    let whole = match std::io::copy(&mut file, &mut to) {
                        // The archive's checksum isn't right, or it ends too early. Anything else is of this disk.
                        Err(e) if matches!(e.kind(), std::io::ErrorKind::InvalidData | std::io::ErrorKind::InvalidInput | std::io::ErrorKind::UnexpectedEof | std::io::ErrorKind::Other) => false,
                        other => other.map(|_| true).map_err(text)?,
                    };
                    if !whole {
                        done.damaged += 1;
                        let _ = fs::remove_file(&part);
                        continue;
                    }
                    fs::rename(&part, dir.join(format!("book.{kind}"))).map_err(text)?;
                    has_file = Some(kind);
                }
                _ => {}
            }
        }
        let mut book = match backup {
            Some(book) => book,
            None => {
                let Some(kind) = &has_file else { continue };
                let path = dir.join(format!("book.{kind}"));
                let Ok(format) = formats::format(&path) else { continue };
                let mut book = Book { hash: hash.clone(), format: format.into(), created_at: now(), updated_at: now(), ..Book::default() };
                if about(&mut book, &path, &hash).is_err() {
                    continue;
                }
                book
            }
        };
        if has_file.is_some() {
            book.downloaded_at = book.downloaded_at.or(Some(now()));
        } else {
            book.downloaded_at = None;
        }
        let mut library = lock(library);
        // Notes and places go first: the row says of them that they are to be sent.
        if !drawings.is_empty() {
            join(config.get_or_insert_default(), Config { booknotes: drawings, ..Config::default() });
        }
        if let Some(theirs) = config {
            let open = library.open_book(&hash)?;
            join(&mut open.config(), theirs);
            open.save()?;
        }
        if library.put_back(book) { done.added += 1 } else { done.updated += 1 }
    }
    Ok(())
}

/// Readest's `mergeBookConfigs`: the place that is further on, and the notes of both.
pub(crate) fn join(ours: &mut Config, theirs: Config) {
    let page = |c: &Config| c.progress.map_or(0.0, |p| p.0);
    let mut notes: HashMap<String, Note> = ours.booknotes.drain(..).map(|n| (n.id.clone(), n)).collect();
    let mut order: Vec<String> = Vec::new();
    for note in &theirs.booknotes {
        match notes.get_mut(&note.id) {
            Some(n) if note.kind == merge::INK => *n = merge::merge(n, note),
            Some(n) if note.updated_at <= n.updated_at => {}
            _ => drop(notes.insert(note.id.clone(), note.clone())),
        }
    }
    order.extend(notes.keys().cloned());
    order.sort_by_key(|id| (notes[id].created_at, id.clone()));
    if page(&theirs) > page(ours) {
        *ours = Config { sync: std::mem::take(&mut ours.sync), ..theirs };
        ours.updated_at = now();
    }
    ours.booknotes = order.iter().filter_map(|id| notes.remove(id)).collect();
}

/// A file nothing needs any more.
pub struct Leftover {
    pub path: PathBuf,
    pub size: u64,
}

/// What Manage Cache deletes: the files of books that aren't in the library, `deleted` ones too if asked.
pub fn leftovers(library: &Shared, deleted: bool) -> Result<Vec<Leftover>> {
    let (dir, live, gone) = {
        let library = lock(library);
        let open = library.open_configs();
        let live: HashSet<String> = library.rows().iter().filter(|b| b.deleted_at.is_none() || open.contains_key(&b.hash)).map(|b| b.hash.clone()).collect();
        let gone: HashSet<String> = library.rows().iter().map(|b| b.hash.clone()).filter(|h| !live.contains(h)).collect();
        (library.dir().join("Books"), live, gone)
    };
    // With no book at all, more likely something is wrong with the list than with all the files.
    if live.is_empty() && gone.is_empty() {
        return Ok(Vec::new());
    }
    let failed = |e: std::io::Error| format!("Can't read {}: {e}", dir.display());
    let mut all = Vec::new();
    for book in fs::read_dir(&dir).map_err(failed)?.flatten() {
        let name = book.file_name().to_string_lossy().into_owned();
        if live.contains(&name) || !book.path().is_dir() || gone.contains(&name) && !deleted {
            continue;
        }
        let files: Vec<_> = fs::read_dir(book.path()).map_err(failed)?.flatten().filter_map(|f| Some((f.path(), f.metadata().ok().filter(|m| m.is_file())?))).collect();
        // One that is just being added isn't in the list yet.
        let recent = |m: &fs::Metadata| m.modified().is_ok_and(|at| at.elapsed().is_ok_and(|e| e < Duration::from_secs(600)));
        if gone.contains(&name) || !files.iter().any(|f| recent(&f.1)) {
            all.extend(files.into_iter().map(|(path, about)| Leftover { path, size: about.len() }));
        }
    }
    Ok(all)
}

/// Deletes these. Returns how many it couldn't.
pub fn clear(library: &Shared, files: &[Leftover], told: Told) -> usize {
    let mut failed = 0;
    for (i, file) in files.iter().enumerate() {
        told(i + 1, files.len(), &file.path.file_name().unwrap_or_default().to_string_lossy());
        let hash = file.path.parent().and_then(Path::file_name).unwrap_or_default().to_string_lossy().into_owned();
        // It may have come back since.
        if lock(library).book(&hash).is_some_and(|b| b.deleted_at.is_none()) {
            continue;
        }
        match fs::remove_file(&file.path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => failed += 1,
            _ => {}
        }
        let _ = file.path.parent().map(fs::remove_dir); // if it is empty
    }
    failed
}

/// Reads again what the files say about their books. Returns how many could be read.
pub fn refresh(library: &Shared, told: Told) -> usize {
    let books: Vec<(Book, PathBuf)> = {
        let library = lock(library);
        library.books().map(|b| (b.clone(), library.book_path(b))).collect()
    };
    let mut read = 0;
    for (i, (book, path)) in books.iter().enumerate() {
        told(i + 1, books.len(), &book.title);
        if !book.can_open() || !path.is_file() {
            continue;
        }
        let mut fresh = book.clone();
        if crate::edits::reread(&mut fresh, path).is_err() {
            continue;
        }
        read += 1;
        lock(library).update(&book.hash, |b| (b.title, b.author, b.metadata, b.page_count, b.meta_hash) = (fresh.title, fresh.author, fresh.metadata, fresh.page_count, fresh.meta_hash));
    }
    read
}

/// Where a library was moved to; and from where, until the old one is gone.
#[derive(Serialize, Deserialize)]
struct Moved {
    to: PathBuf,
    from: Option<PathBuf>,
}

const MOVED: &str = "moved.json";
/// What stays where the app looks first.
const STAYS: [&str; 3] = [MOVED, "lock", "instance"];

/// All files of a library, as paths in it.
fn all_files(dir: &Path) -> std::io::Result<Vec<(PathBuf, fs::Metadata)>> {
    let (mut out, mut folders) = (Vec::new(), vec![PathBuf::new()]);
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(dir.join(&folder))? {
            let entry = entry?;
            let (path, about) = (folder.join(entry.file_name()), entry.metadata()?);
            if about.is_dir() {
                if path != Path::new("Cache") {
                    folders.push(path);
                }
            } else if about.is_file() && !(folder.as_os_str().is_empty() && STAYS.iter().any(|s| path == Path::new(s))) && path.extension().is_none_or(|e| e != "part") {
                out.push((path, about));
            }
        }
    }
    Ok(out)
}

/// How many files a library has, and how large they are.
pub fn size(dir: &Path) -> Result<(usize, u64)> {
    let files = all_files(dir).map_err(|e| format!("Can't read {}: {e}", dir.display()))?;
    Ok((files.len(), files.iter().map(|f| f.1.len()).sum()))
}

/// Copies what is missing there, or older, and sees that all of it arrived.
fn copy_all(from: &Path, to: &Path, told: Told) -> std::io::Result<()> {
    let files = all_files(from)?;
    for (i, (path, about)) in files.iter().enumerate() {
        told(i + 1, files.len(), &path.to_string_lossy());
        let (source, target) = (from.join(path), to.join(path));
        let same = |there: fs::Metadata| there.len() == about.len() && there.modified().is_ok_and(|t| about.modified().is_ok_and(|h| t >= h));
        if fs::metadata(&target).is_ok_and(same) {
            continue;
        }
        fs::create_dir_all(target.parent().unwrap_or(to))?;
        // It keeps no date of its own: the copy is the newer one.
        let mut out = File::create(&target)?;
        let copied = std::io::copy(&mut File::open(&source)?, &mut out)?;
        out.sync_all()?;
        if copied != fs::metadata(&source)?.len() {
            return Err(std::io::Error::other(format!("File {} failed to copy.", path.display())));
        }
    }
    Ok(())
}

/// The folder for a library in one the reader chose.
pub fn folder_in(chosen: &Path) -> PathBuf {
    chosen.join("readest-native")
}

/// Copies the library to a folder of its own there. It is used, and the old one deleted, when the app starts next.
pub fn move_to(library: &Shared, root: &Path, to: &Path, told: Told) -> Result<()> {
    let from = lock(library).dir().to_owned();
    if to == from || to.starts_with(&from) || from.starts_with(to) {
        return Err("The new data directory must be different from the current one.".into());
    }
    if to.join("library.json").exists() {
        return Err(format!("There is a library in {} already.", to.display()));
    }
    fs::create_dir_all(to).and_then(|()| copy_all(&from, to, told)).map_err(|e| e.to_string())?;
    store(&root.join(MOVED), &Moved { to: to.into(), from: Some(from) })
}

/// Where the library is: at `root`, or where it was moved to. Ends a move, before anyone uses it.
pub fn place(root: &Path) -> Result<PathBuf> {
    let Some(moved) = load::<Moved>(&root.join(MOVED))? else { return Ok(root.into()) };
    let there = moved.to.is_dir();
    if let Some(from) = moved.from.filter(|from| from.is_dir()) {
        // What changed since it was copied. The old one is good as long as this fails.
        if !there || copy_all(&from, &moved.to, &mut |_, _, _| ()).is_err() {
            return Ok(from);
        }
        if moved.to == root { fs::remove_file(root.join(MOVED)).map_err(|e| e.to_string())? } else { store(&root.join(MOVED), &Moved { to: moved.to.clone(), from: None })? }
        for (path, _) in all_files(&from).unwrap_or_default() {
            let _ = fs::remove_file(from.join(&path));
        }
        for folder in ["Books", "Fonts", "Images"] {
            for inside in fs::read_dir(from.join(folder)).into_iter().flatten().flatten() {
                let _ = fs::remove_dir(inside.path());
            }
            let _ = fs::remove_dir(from.join(folder));
        }
        let _ = fs::remove_dir(&from); // if nothing else is in it
    }
    if there { Ok(moved.to) } else { Err(format!("Your library is in {}, which isn't there now. Is a drive missing?", moved.to.display())) }
}

const ROUNDS: NonZeroU32 = NonZeroU32::new(100_000).unwrap();

fn hash_pin(pin: &str, salt: &str) -> String {
    let salt: Vec<u8> = (0..salt.len() / 2).filter_map(|i| u8::from_str_radix(salt.get(i * 2..i * 2 + 2)?, 16).ok()).collect();
    let mut out = [0; 32];
    pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, ROUNDS, &salt, pin.as_bytes(), &mut out);
    out.iter().map(|b| format!("{b:02x}")).collect()
}

/// Has the app ask for a PIN when it starts, by Readest's way of keeping it (libs/crypto/applock.ts); or no longer.
/// It is against a look over the shoulder, not against who can read this device's files.
pub fn set_pin(library: &mut Library, pin: Option<&str>) -> Result<()> {
    let mut salt = [0u8; 16];
    rand::fill(&mut salt).map_err(|_| "This device gives no random numbers.".to_owned())?;
    let salt: String = salt.iter().map(|b| format!("{b:02x}")).collect();
    library.set(|s| {
        s.pin_code_hash = pin.map(|p| hash_pin(p, &salt));
        s.pin_code_enabled = pin.is_some();
        s.pin_code_salt = pin.map(|_| salt);
    });
    Ok(())
}

/// Whether this is the PIN.
pub fn is_pin(settings: &Settings, pin: &str) -> bool {
    let (Some(hash), Some(salt)) = (&settings.pin_code_hash, &settings.pin_code_salt) else { return true };
    constant_time::verify_slices_are_equal(hash_pin(pin, salt).as_bytes(), hash.as_bytes()).is_ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_pin_is_kept_as_readest_keeps_it() {
        // Node's crypto.pbkdf2Sync gives this.
        assert_eq!(super::hash_pin("1234", "000102030405060708090a0b0c0d0e0f"), "869e6c8350c5beb0acc399fbaac3b60d220433896b26a647734d0d8f1586e1fa");
    }

    #[test]
    fn keys_are_in_a_backup_only_where_asked() {
        let mut mine = super::Settings::default();
        (mine.kosync.userkey, mine.readwise.access_token) = ("k-secret".into(), "r-secret".into());
        (mine.webdav.password, mine.s3.secret_access_key) = ("w-secret".into(), "s-secret".into());
        let catalog = serde_json::json!({ "id": "c", "name": "C", "url": "https://c.example/opds", "username": "u-secret", "password": "p-secret", "customHeaders": { "X": "h-secret" }, "accessToken": "a-secret" });
        mine.opds_catalogs = vec![serde_json::from_value(catalog).unwrap()];
        let without = super::outward(&mine, false);
        assert!(!without.to_string().contains("secret"), "{without}");
        let with = super::outward(&mine, true);
        let back = super::inward(&super::Settings::default(), &with);
        assert_eq!((&*back.kosync.userkey, &*back.readwise.access_token, back.opds_catalogs[0].password.as_deref()), ("k-secret", "r-secret", Some("p-secret")));
        assert_eq!((&*back.webdav.password, &*back.s3.secret_access_key), ("w-secret", "s-secret"));
        // Services as Readest writes them come in, too, and go out under its names.
        let theirs = serde_json::json!({ "customTranslators": [{ "id": "t", "type": "deepl", "name": "D", "apiKey": "t-secret", "temperature": null }], "customTTSServices": [{ "id": "v", "name": "V", "baseUrl": "u", "model": "m", "voices": null }] });
        let some = super::inward(&mine, &theirs);
        assert_eq!((&*some.custom_translators[0].api_key, &*some.custom_tts_services[0].name), ("t-secret", "V"));
        assert_eq!((super::outward(&some, false)["customTranslators"][0]["apiKey"].as_str(), super::outward(&some, true)["customTTSServices"][0]["model"].as_str()), (Some(""), Some("m")));
        // One without them leaves the keys that are here.
        let kept = super::inward(&mine, &without);
        assert_eq!((&*kept.kosync.userkey, kept.opds_catalogs[0].password.as_deref(), kept.opds_catalogs.len()), ("k-secret", Some("p-secret"), 1));
    }
}
