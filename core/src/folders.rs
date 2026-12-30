//! Folders of the reader's own that books come from: read where they are or copied, and looked through again for new ones
//! (Readest's ImportFromFolderDialog, services/bookService.ts and app/library/page.tsx).

use crate::{bookshelves::renamed, library::{Library, Settings}};
use std::{collections::{BTreeMap, HashSet}, fs, path::{Path, PathBuf}};

/// Formats as the dialog has them: an id, what it is called, and the endings.
pub const FORMATS: [(&str, &str, &[&str]); 7] = [
    ("epub", "EPUB", &["epub"]),
    ("pdf", "PDF", &["pdf"]),
    ("mobi", "MOBI/AZW/AZW3", &["mobi", "azw", "azw3"]),
    ("fb2", "FB2", &["fb2"]),
    ("cbz", "CBZ/ZIP", &["cbz", "zip"]),
    ("txt", "TXT/MD", &["txt", "md", "textpack"]),
    ("html", "HTML", &["html", "htm", "mhtml", "mht"]),
];
const DEEPEST: usize = 32;

/// What was chosen the last time.
#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Choice {
    pub folder: String,
    /// Ids of `FORMATS`.
    pub formats: Vec<String>,
    /// Smaller files are passed over.
    pub min_kb: u64,
    /// All go right into the library, without groups made of their folders.
    pub flat: bool,
    pub in_place: bool,
}

impl Default for Choice {
    fn default() -> Self {
        Self { folder: String::new(), formats: vec!["epub".into(), "pdf".into()], min_kb: 20, flat: false, in_place: false }
    }
}

impl Choice {
    pub fn endings(&self) -> Vec<String> {
        FORMATS.iter().filter(|f| self.formats.iter().any(|id| id == f.0)).flat_map(|f| f.2).map(|e| (*e).to_owned()).collect()
    }
}

/// A path to compare with others: with one kind of slash, none at its end, and in small letters where the system knows no others.
fn plain(path: &str) -> String {
    let path = path.replace('\\', "/");
    let path = path.trim_end_matches('/');
    if cfg!(windows) { path.to_lowercase() } else { path.to_owned() }
}

pub fn same(a: &str, b: &str) -> bool {
    plain(a) == plain(b)
}

/// The files in a folder that end so and have at least so many bytes, but none in a hidden folder.
pub fn scan(folder: &Path, endings: &[String], least: u64) -> std::io::Result<Vec<PathBuf>> {
    let (mut out, mut stack) = (Vec::new(), vec![(fs::read_dir(folder)?, 0)]);
    while let Some((entries, depth)) = stack.pop() {
        for entry in entries.flatten() {
            let (path, Ok(kind)) = (entry.path(), entry.file_type()) else { continue };
            if kind.is_dir() {
                let hidden = entry.file_name().to_string_lossy().starts_with('.');
                if !hidden && depth < DEEPEST && let Ok(more) = fs::read_dir(&path) {
                    stack.push((more, depth + 1));
                }
                continue;
            }
            let end = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            // A link leads to a file, too.
            if endings.contains(&end) && fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() >= least) {
                out.push(path);
            }
        }
    }
    out.sort();
    Ok(out)
}

/// The group a file's folder makes: the folder that was chosen, and those in it on the way there.
pub fn group(file: &Path, folder: &Path) -> Option<String> {
    let above = folder.parent().unwrap_or(folder);
    let way = file.parent()?.strip_prefix(above).ok()?;
    let parts: Vec<String> = way.components().map(|c| c.as_os_str().to_string_lossy().into_owned()).collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

/// A file to be added.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    /// `Some(None)`: into no group, whichever it was in.
    pub group: Option<Option<String>>,
    pub in_place: bool,
}

/// Files of a folder, as they are to be added.
pub fn found(folder: &Path, files: Vec<PathBuf>, flat: bool, in_place: bool) -> Vec<Found> {
    files.into_iter().map(|path| Found { group: Some(if flat { None } else { group(&path, folder) }), path, in_place }).collect()
}

/// Find the most specific renamed ancestor. A renamed subfolder can now
/// be outside its former parent, and its own descendants still follow it.
fn mapped_group(names: &BTreeMap<String, String>, original: &str) -> String {
    let mut prefix = original;
    loop {
        if let Some(to) = names.get(prefix) {
            return format!("{to}{}", &original[prefix.len()..]);
        }
        let Some((parent, _)) = prefix.rsplit_once('/') else { return original.to_owned() };
        prefix = parent;
    }
}

impl Settings {
    pub fn rename_watched_group(&mut self, from: &str, to: &str) {
        for folder in &self.auto_import_folders {
            let Some(root) = Path::new(folder).file_name().and_then(|n| n.to_str()) else { continue };
            let mut names = self.auto_import_folder_groups.remove(folder).unwrap_or_default();
            // Reverse the current names to find the original physical subfolder.
            let sources: Vec<_> = names.iter().map(|(a, b)| (a.as_str(), b.as_str())).chain([(root, root)])
                .filter_map(|(source, current)| renamed(from, current, source))
                .filter(|source| mapped_group(&names, source) == from).collect();
            for current in names.values_mut() {
                if let Some(new) = renamed(current, from, to) {
                    *current = new;
                }
            }
            for source in sources {
                names.insert(source, to.to_owned());
            }
            if !names.is_empty() {
                self.auto_import_folder_groups.insert(folder.clone(), names);
            }
        }
    }

    pub fn reads_in_place(&self, folder: &str) -> bool {
        self.external_library_folders.iter().any(|f| same(f, folder))
    }

    pub fn watches(&self, folder: &str) -> bool {
        self.auto_import_folders.iter().any(|f| same(f, folder))
    }

    pub fn is_flat(&self, folder: &str) -> bool {
        self.auto_import_flatten_folders.iter().any(|f| same(f, folder))
    }

    /// Books of a folder are read where they are, or copied from now on.
    pub fn read_in_place(&mut self, folder: &str, on: bool) {
        let all = &mut self.external_library_folders;
        match (on, all.iter().any(|f| same(f, folder))) {
            (true, false) => all.push(folder.into()),
            (false, true) => all.retain(|f| !same(f, folder)),
            _ => {}
        }
    }

    /// A folder is looked through for new books, by the formats and the size it was chosen with; or no longer.
    pub fn watch(&mut self, folder: &str, on: bool, flat: bool, by: Option<&Choice>) {
        let listed = self.auto_import_folders.iter().find(|f| same(f, folder)).cloned();
        let name = listed.clone().unwrap_or_else(|| folder.to_owned());
        self.auto_import_flatten_folders.retain(|f| !same(f, folder));
        if !on {
            self.auto_import_folders.retain(|f| !same(f, folder));
            self.auto_import_folder_formats.remove(&name);
            self.auto_import_folder_min_sizes.remove(&name);
            self.auto_import_folder_groups.remove(&name);
            return;
        }
        if listed.is_none() {
            self.auto_import_folders.push(name.clone());
        }
        if flat {
            self.auto_import_flatten_folders.push(name.clone());
        }
        if let Some(by) = by {
            self.auto_import_folder_formats.insert(name.clone(), by.endings());
            self.auto_import_folder_min_sizes.insert(name, by.min_kb);
        }
    }
}

impl Library {
    /// Every file that is known, also of books that were deleted: they aren't to come back by themselves.
    fn known(&self) -> HashSet<String> {
        self.rows().iter().flat_map(|b| b.file_path.iter().chain(b.alt_file_paths.iter().flatten())).map(|p| plain(p)).collect()
    }
}

/// What is new in the folders that are watched. `failed` are files that couldn't be added before. Slow: not for a UI's thread.
pub fn news(library: &crate::library::Shared, failed: &HashSet<PathBuf>) -> Vec<Found> {
    let (settings, mut known) = {
        let library = crate::library::lock(library);
        (library.settings().clone(), library.known())
    };
    let mut out = Vec::new();
    for folder in &settings.auto_import_folders {
        let endings = settings.auto_import_folder_formats.get(folder).filter(|e| !e.is_empty()).cloned().unwrap_or_else(|| crate::formats::ENDINGS.map(str::to_owned).into());
        let least = settings.auto_import_folder_min_sizes.get(folder).copied().unwrap_or(20) * 1024;
        // One that isn't there now is looked at another time.
        let Ok(mut files) = scan(Path::new(folder), &endings, least) else { continue };
        files.retain(|f| !failed.contains(f) && known.insert(plain(&f.to_string_lossy())));
        let mut books = found(Path::new(folder), files, settings.is_flat(folder), true);
        if let Some(names) = settings.auto_import_folder_groups.get(folder) {
            for book in &mut books {
                if let Some(Some(group)) = &mut book.group {
                    *group = mapped_group(names, group);
                }
            }
        }
        out.extend(books);
    }
    out
}

/// The first line of a text that says something, as a title.
pub fn title_of(text: &str) -> String {
    text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or_default().chars().take(80).collect()
}

const PASTED: &str = "readest-paste-";

/// Takes such a file away, once it was added; no other.
pub fn forget(file: &Path) {
    if let Some(folder) = file.parent().filter(|f| f.file_name().is_some_and(|n| n.to_string_lossy().starts_with(PASTED))) {
        let _ = fs::remove_dir_all(folder);
    }
}

/// A file with this text, which is a book once it is added (utils/txt.ts, `createTextBookFile`). It is in a folder of its own.
pub fn pasted(text: &str, title: &str) -> std::io::Result<PathBuf> {
    let name = if title.trim().is_empty() { title_of(text) } else { title.trim().to_owned() };
    written(&format!("{}.txt", safe(&name).unwrap_or("Pasted Text".into())), text.as_bytes())
}

/// What a file can be called for a title.
pub(crate) fn safe(name: &str) -> Option<String> {
    // "Briefing: today" is "Briefing - today": not every system can have all signs in a file's name.
    static SIGNS: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| regex::Regex::new(r#"\s*[<>:"/\\|?*\x00-\x1f]+\s*"#).expect("a pattern"));
    let name: String = SIGNS.replace_all(name, " - ").chars().take(80).collect();
    let name = name.trim_start_matches(|c: char| c.is_whitespace() || c == '-').trim_end_matches(|c: char| c.is_whitespace() || "-.".contains(c));
    (!name.is_empty()).then(|| name.to_owned())
}

/// A file in a folder of its own, which is only there until it is a book.
pub(crate) fn written(name: &str, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let folder = std::env::temp_dir().join(format!("{PASTED}{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&folder)?;
    let file = folder.join(name);
    fs::write(&file, bytes)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watched_folder_follows_nested_group_renames_until_unwatched() {
        let mut s = Settings::default();
        s.watch("/x/Books", true, false, None);
        s.watch("/x/Bookshelf", true, false, None);
        s.rename_watched_group("Books", "Library");
        s.rename_watched_group("Library/Science", "Library/Research");
        s.rename_watched_group("Library", "Reading");
        s.rename_watched_group("Reading/Research", "Reference");
        let names = &s.auto_import_folder_groups["/x/Books"];
        assert_eq!(mapped_group(names, "Books/Science/New"), "Reference/New");
        assert_eq!(mapped_group(names, "Books/Sciences"), "Reading/Sciences");
        assert_eq!(mapped_group(names, "Books"), "Reading");
        assert!(!s.auto_import_folder_groups.contains_key("/x/Bookshelf"));
        s.watch("/x/Books/", false, false, None);
        assert!(s.auto_import_folder_groups.is_empty());
    }

    #[test]
    fn folders_make_groups_and_hidden_ones_are_passed_over() {
        let root = std::env::temp_dir().join(format!("readest-folders-{}", std::process::id()));
        for (name, size) in [("Books/a.epub", 30), ("Books/SF/New/b.PDF", 30), ("Books/.sync/c.epub", 30), ("Books/d.epub", 1), ("Books/e.jpg", 30)] {
            fs::create_dir_all(root.join(name).parent().unwrap()).unwrap();
            fs::write(root.join(name), vec![0; size]).unwrap();
        }
        let folder = root.join("Books");
        let files = scan(&folder, &Choice::default().endings(), 20).unwrap();
        let named = |flat| found(&folder, files.clone(), flat, true).into_iter().map(|f| (f.path.file_name().unwrap().to_string_lossy().into_owned(), f.group.unwrap())).collect::<Vec<_>>();
        assert_eq!(named(false), [("b.PDF".into(), Some("Books/SF/New".into())), ("a.epub".into(), Some("Books".to_owned()))]);
        assert_eq!(named(true), [("b.PDF".to_owned(), None), ("a.epub".into(), None)]);
        fs::remove_dir_all(root).unwrap();
        let mut s = Settings::default();
        s.watch("/x/Books/", true, true, Some(&Choice::default()));
        assert!(s.watches("/x/Books") && s.is_flat("/x/Books") && s.auto_import_folder_formats["/x/Books/"] == ["epub", "pdf"]);
        s.watch("/x/Books", true, false, None);
        assert!(s.auto_import_folders.len() == 1 && !s.is_flat("/x/Books") && s.auto_import_folder_min_sizes["/x/Books/"] == 20);
        s.watch("/x/Books", false, false, None);
        assert!(!s.watches("/x/Books") && s.auto_import_folder_formats.is_empty());
        let named = |text: &str, title: &str| {
            let file = pasted(text, title).unwrap();
            forget(&file);
            assert!(!file.exists());
            file.file_name().unwrap().to_string_lossy().into_owned()
        };
        assert_eq!([named("\n  Briefing: today. \nx", ""), named("x", " A/B? "), named("...", "")], ["Briefing - today.txt", "A - B.txt", "Pasted Text.txt"]);
    }
}
