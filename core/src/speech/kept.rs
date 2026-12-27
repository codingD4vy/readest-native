//! What a voice has said is kept, so that it isn't fetched again: a file for each sentence, in a folder
//! for each book. It never gets in the way: whatever can't be kept is said anew.

use super::{Said, Say, Word};
use md5::{Digest, Md5};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, atomic::{AtomicU64, Ordering}},
    time::SystemTime,
};

/// After so many new bytes it is looked again how much there is.
const LOOK: u64 = 8 << 20;

/// Where what was fetched on purpose stays, whatever else comes.
pub fn stays(root: &Path, book: &str) -> PathBuf {
    root.with_file_name("tts-offline").join(book)
}

fn name(text: &str, lang: &str, voice: &str) -> String {
    let mut key = Md5::new();
    let scope = super::served::scope(voice);
    for part in ["1", lang, voice, text, &scope].into_iter().take(if scope.is_empty() { 4 } else { 5 }) {
        key.update(part);
        key.update([0]);
    }
    key.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// `say`, but from the files in `root/book` where they have it. All books together keep to `most` bytes.
pub fn kept(say: Say, root: PathBuf, book: &str, most: u64) -> Say {
    let (dir, stays) = (root.join(book), stays(&root, book));
    // The first one looks, too.
    let new = AtomicU64::new(LOOK);
    Arc::new(move |text, lang, voice| {
        let name = name(text, lang, voice);
        if let Some(said) = fs::read(stays.join(&name)).ok().and_then(read) {
            return Ok(said);
        }
        let path = dir.join(name);
        if let Some(said) = fs::read(&path).ok().and_then(read) {
            // Heard again, it is the last to go.
            let _ = fs::File::options().append(true).open(&path).and_then(|f| f.set_modified(SystemTime::now()));
            return Ok(said);
        }
        let said = say(text, lang, voice)?;
        let bytes = write(&said);
        if put(&path, &bytes).is_ok() && new.fetch_add(bytes.len() as u64, Ordering::Relaxed) >= LOOK {
            new.store(0, Ordering::Relaxed);
            sweep(&root, most);
        }
        Ok(said)
    })
}

/// Has `say` say what isn't there yet, and keeps it for good. What it gives back is empty.
pub fn fetched(say: Say, root: &Path, book: &str) -> Say {
    let (dir, stays) = (root.join(book), stays(root, book));
    Arc::new(move |text, lang, voice| {
        let name = name(text, lang, voice);
        let to = stays.join(&name);
        // What was heard already only moves.
        if to.is_file() || fs::create_dir_all(&stays).and_then(|()| fs::rename(dir.join(&name), &to)).is_ok() {
            return Ok(Said::default());
        }
        put(&to, &write(&say(text, lang, voice)?)).map(|()| Said::default()).map_err(|e| super::Trouble::Stop(e.to_string()))
    })
}

/// How much is in a folder.
pub fn size(dir: &Path) -> u64 {
    fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|f| f.metadata().ok()).map(|m| m.len()).sum()
}

/// Whole or not at all.
fn put(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let half = path.with_extension("part");
    fs::create_dir_all(path.parent().unwrap_or(path))?;
    fs::write(&half, bytes)?;
    fs::rename(&half, path)
}

/// How long the words are, the words, the sound.
fn write(said: &Said) -> Vec<u8> {
    let words: Vec<(f32, &str)> = said.words.iter().map(|w| (w.at, &*w.text)).collect();
    let words = serde_json::to_vec(&words).unwrap_or_default();
    [&(words.len() as u32).to_le_bytes(), &*words, &said.sound].concat()
}

fn read(bytes: Vec<u8>) -> Option<Said> {
    let (long, rest) = bytes.split_first_chunk::<4>()?;
    let (words, sound) = rest.split_at_checked(u32::from_le_bytes(*long) as usize)?;
    let words: Vec<(f32, String)> = serde_json::from_slice(words).ok()?;
    (!sound.is_empty()).then(|| Said { sound: sound.to_vec(), words: words.into_iter().map(|(at, text)| Word { at, text }).collect() })
}

/// Deletes what was heard longest ago, until the rest is small enough.
fn sweep(root: &Path, most: u64) {
    let inside = |dir: &Path| fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).collect::<Vec<_>>();
    let about = |p: PathBuf| fs::metadata(&p).ok().and_then(|m| Some((m.modified().ok()?, m.len(), p)));
    let mut files: Vec<_> = inside(root).iter().flat_map(|d| inside(d)).filter_map(about).collect();
    files.sort_unstable();
    let mut all: u64 = files.iter().map(|f| f.1).sum();
    for (_, size, path) in files {
        if all <= most {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            all -= size;
            let _ = path.parent().map(fs::remove_dir); // if it was the last
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn said_once_and_kept() {
        let dir = std::env::temp_dir().join(format!("readest-kept-{}", std::process::id()));
        let asked = Arc::new(AtomicUsize::new(0));
        let count = asked.clone();
        let say: Say = Arc::new(move |text, _, _| {
            count.fetch_add(1, Ordering::Relaxed);
            Ok(Said { sound: vec![7; 1000], words: vec![Word { at: 0.5, text: text.into() }] })
        });
        let keeps = kept(say.clone(), dir.clone(), "book", 1 << 20);
        for _ in 0..2 {
            let said = keeps("Hello — you", "en", "Ava").unwrap();
            assert_eq!((said.sound.len(), &*said.words[0].text, said.words[0].at), (1000, "Hello — you", 0.5));
        }
        assert_eq!(asked.load(Ordering::Relaxed), 1);
        keeps("Hello — you", "en", "Brian").unwrap();
        assert_eq!(asked.load(Ordering::Relaxed), 2);
        // Half a file is none.
        for file in fs::read_dir(dir.join("book")).unwrap().flatten() {
            fs::write(file.path(), [9, 0, 0, 0, 1]).unwrap();
        }
        keeps("Hello — you", "en", "Ava").unwrap();
        assert_eq!(asked.load(Ordering::Relaxed), 3);
        std::thread::sleep(std::time::Duration::from_millis(50)); // files' dates are coarse
        // Another book's go when there is no more room.
        kept(say, dir.clone(), "other", 1500)("Hi", "en", "Ava").unwrap();
        assert!(dir.join("other").is_dir() && !dir.join("book").is_dir());
        fs::remove_dir_all(dir).unwrap();
    }
}
