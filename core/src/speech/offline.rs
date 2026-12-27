//! Chapters whose sound is fetched ahead and stays (Readest's ttsDownloadManager and downloadChapters): one after the other,
//! by a thread that asks the open book for the text. What is left to do is remembered with the sound.

use super::{Say, Trouble, base, kept, spoken, voice_for};
use crate::{epub::TocItem, library::lock};
use serde::{Deserialize, Serialize};
use std::{collections::{BTreeMap, HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::{Arc, Condvar, Mutex}, thread, time::Duration};

/// So often it is tried again by itself, each time after 10 seconds more.
const TRIES: u32 = 3;

/// The sections from one title of the contents to the next.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Chapter {
    pub label: String,
    pub depth: usize,
    pub from: usize,
    pub to: usize,
}

pub fn chapters(toc: &[TocItem], sections: usize) -> Vec<Chapter> {
    let mut seen = HashSet::new();
    let mut out: Vec<Chapter> = toc.iter().filter(|c| c.section < sections && seen.insert(c.section)).map(|c| Chapter { label: c.label.clone(), depth: c.depth, from: c.section, to: sections }).collect();
    if out.is_empty() {
        return (0..sections).map(|i| Chapter { label: format!("Section {}", i + 1), depth: 0, from: i, to: i + 1 }).collect();
    }
    out.sort_by_key(|c| c.from);
    for i in 1..out.len() {
        out[i - 1].to = out[i].from;
    }
    out
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum State {
    None,
    Partial,
    Whole,
    Waits,
    Runs { done: usize, all: usize },
    Failed,
}

/// The sentences of a section, each with its language. None once the book is closed.
pub type Lines = Box<dyn Fn(usize) -> Option<Vec<(String, String, Option<String>)>> + Send + Sync>;

/// What is remembered: how many sentences of a section a voice has said, of how many; and the chapters still to come.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Known {
    done: HashMap<String, BTreeMap<usize, (usize, usize)>>,
    waits: Vec<Chapter>,
}

struct Now {
    known: Known,
    runs: Option<(usize, usize, usize)>,
    failed: HashSet<usize>,
    voices: BTreeMap<String, String>,
    /// Another one, and what is under way is of no use any more.
    turn: u64,
    tries: u32,
    bytes: u64,
    quit: bool,
}

struct Shared {
    now: Mutex<Now>,
    changed: Condvar,
    dir: PathBuf,
    /// The language of the book: by its voice it is told what is there.
    lang: String,
    tell: Box<dyn Fn() + Send + Sync>,
}

pub struct Downloads(Arc<Shared>);

impl Drop for Downloads {
    fn drop(&mut self) {
        lock(&self.0.now).quit = true;
        self.0.changed.notify_all();
    }
}

fn voice(now: &Now, lang: &str) -> &'static str {
    voice_for(lang, now.voices.get(base(lang)).map(|v| &**v), true)
}

impl Shared {
    fn save(&self, now: &Now) {
        let _ = fs::create_dir_all(&self.dir).and_then(|()| fs::write(self.dir.join("chapters.json"), serde_json::to_vec(&now.known).unwrap_or_default()));
    }
}

/// The books that have chapters still to come.
pub fn waiting(root: &Path) -> Vec<String> {
    let of = |dir: fs::DirEntry| {
        let known: Known = serde_json::from_slice(&fs::read(dir.path().join("chapters.json")).ok()?).ok()?;
        (!known.waits.is_empty()).then(|| dir.file_name().to_string_lossy().into_owned())
    };
    fs::read_dir(kept::stays(root, "")).into_iter().flatten().flatten().filter_map(of).collect()
}

impl Downloads {
    /// `say` asks the voices' service, `root` is where `kept` has the sound, and `tell` is called whenever something changed.
    pub fn new(say: Say, root: &Path, book: &str, lang: String, voices: BTreeMap<String, String>, lines: Lines, tell: impl Fn() + Send + Sync + 'static) -> Self {
        let dir = kept::stays(root, book);
        let known = fs::read(dir.join("chapters.json")).ok().and_then(|k| serde_json::from_slice(&k).ok()).unwrap_or_default();
        let now = Now { known, runs: None, failed: HashSet::new(), voices, turn: 0, tries: 0, bytes: 0, quit: false };
        let shared = Arc::new(Shared { now: Mutex::new(now), changed: Condvar::new(), dir, lang, tell: Box::new(tell) });
        let (own, dirs, say) = (Arc::clone(&shared), [root.join(book), shared.dir.clone()], kept::fetched(say, root, book));
        thread::spawn(move || work(&own, &say, &lines, &dirs));
        Self(shared)
    }

    pub fn state(&self, c: &Chapter) -> State {
        let now = lock(&self.0.now);
        if let Some((_, done, all)) = now.runs.filter(|r| r.0 == c.from) {
            return State::Runs { done, all };
        }
        if now.known.waits.iter().any(|w| w.from == c.from) {
            return State::Waits;
        }
        if now.failed.contains(&c.from) {
            return State::Failed;
        }
        let Some(said) = now.known.done.get(voice(&now, &self.0.lang)) else { return State::None };
        if (c.from..c.to).all(|s| said.get(&s).is_some_and(|(done, all)| done == all)) { State::Whole }
        else if (c.from..c.to).any(|s| said.get(&s).is_some_and(|s| s.0 > 0)) { State::Partial } else { State::None }
    }

    /// How many are still to come, whether anything was fetched at all, and how much sound of the book there is.
    pub fn sum(&self) -> (usize, bool, u64) {
        let now = lock(&self.0.now);
        (now.known.waits.len() + now.failed.len(), !now.known.done.is_empty() || !now.known.waits.is_empty(), now.bytes)
    }

    fn change(&self, does: impl FnOnce(&mut Now)) {
        let mut now = lock(&self.0.now);
        does(&mut now);
        now.tries = 0;
        self.0.save(&now);
        drop(now);
        self.0.changed.notify_all();
    }

    pub fn fetch(&self, chapters: impl IntoIterator<Item = Chapter>) {
        self.change(|now| for c in chapters {
            now.failed.remove(&c.from);
            if !now.known.waits.iter().any(|w| w.from == c.from) {
                now.known.waits.push(c);
            }
        });
    }

    /// This one no more; or none.
    pub fn cancel(&self, from: Option<usize>) {
        self.change(|now| {
            now.known.waits.retain(|w| from.is_some_and(|f| f != w.from));
            if from.is_none() {
                now.failed.clear();
            }
            if now.runs.is_some_and(|r| from.is_none_or(|f| f == r.0)) {
                (now.turn, now.runs) = (now.turn + 1, None);
            }
        });
    }

    pub fn clear(&self) {
        self.cancel(None);
        let mut now = lock(&self.0.now);
        now.known.done.clear();
        let _ = fs::remove_dir_all(&self.0.dir);
        now.bytes = kept::size(&self.0.dir);
        drop(now);
        self.0.changed.notify_all();
    }

    /// Other voices are chosen: what is under way begins anew.
    pub fn speak(&self, voices: &BTreeMap<String, String>) {
        if lock(&self.0.now).voices != *voices {
            self.change(|now| (now.voices, now.turn, now.runs, now.failed) = (voices.clone(), now.turn + 1, None, HashSet::new()));
        }
    }
}

enum End {
    Whole,
    /// It isn't wanted any more.
    Stale,
    Closed,
    Failed,
}

fn work(shared: &Shared, say: &Say, lines: &Lines, dirs: &[PathBuf]) {
    loop {
        let bytes = dirs.iter().map(|d| kept::size(d)).sum();
        let mut now = lock(&shared.now);
        now.bytes = bytes;
        (shared.tell)();
        while !now.quit && now.known.waits.is_empty() {
            now = shared.changed.wait(now).unwrap_or_else(|e| e.into_inner());
        }
        if now.quit {
            return;
        }
        let (chapter, turn) = (now.known.waits[0].clone(), now.turn);
        now.runs = Some((chapter.from, 0, 0));
        drop(now);
        (shared.tell)();
        let end = chapter_of(shared, say, lines, &chapter, turn);
        let mut now = lock(&shared.now);
        if now.quit || matches!(end, End::Closed) {
            return shared.save(&now);
        }
        if now.turn != turn {
            continue;
        }
        now.runs = None;
        match end {
            End::Failed if now.tries < TRIES => {
                now.tries += 1;
                shared.save(&now);
                let wait = Duration::from_secs(10 * now.tries as u64);
                drop(now);
                (shared.tell)();
                let now = lock(&shared.now);
                // Whatever is pressed meanwhile goes on at once.
                drop(shared.changed.wait_timeout_while(now, wait, |n| !n.quit && n.turn == turn && n.tries > 0));
                continue;
            }
            End::Failed => drop(now.failed.insert(chapter.from)),
            _ => {}
        }
        now.tries = 0;
        now.known.waits.retain(|w| w.from != chapter.from);
        shared.save(&now);
    }
}

fn chapter_of(shared: &Shared, say: &Say, lines: &Lines, chapter: &Chapter, turn: u64) -> End {
    let (mut done, mut all) = (0, 0);
    for section in chapter.from..chapter.to {
        let Some(lines) = lines(section) else { return End::Closed };
        all += lines.len();
        for i in 0..=lines.len() {
            let mut now = lock(&shared.now);
            if now.turn != turn || now.quit {
                return End::Stale;
            }
            now.runs = Some((chapter.from, done, all));
            let main = voice(&now, &shared.lang);
            now.known.done.entry(main.into()).or_default().insert(section, (i, lines.len()));
            let Some((lang, text, own)) = lines.get(i) else { break };
            let voice = own.as_deref().filter(|v| super::find(v).is_some()).unwrap_or(voice(&now, lang));
            drop(now);
            (shared.tell)();
            // What can't be said at all is passed over, as it is when it is read.
            if let Err(Trouble::Offline(_) | Trouble::Stop(_)) = spoken::say(say, text, lang, voice) {
                return End::Failed;
            }
            done += 1;
        }
    }
    End::Whole
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::speech::Said;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[test]
    fn chapters_are_fetched_and_stay() {
        let _alone = lock(&crate::speech::tests::ALONE);
        let item = |label: &str, section, depth| TocItem { label: label.into(), section, fragment: None, depth };
        let all = chapters(&[item("One", 0, 0), item("Part of it", 0, 1), item("Two", 2, 0), item("Gone", 9, 0)], 5);
        assert_eq!(all.iter().map(|c| (&*c.label, c.from, c.to)).collect::<Vec<_>>(), [("One", 0, 2), ("Two", 2, 5)]);
        assert_eq!(chapters(&[], 2)[1].label, "Section 2");

        let root = std::env::temp_dir().join(format!("readest-offline-{}", std::process::id())).join("tts");
        let online = Arc::new(AtomicBool::new(true));
        let answers = online.clone();
        let say: Say = Arc::new(move |text, _, _| if answers.load(Ordering::Relaxed) { Ok(Said { sound: text.into(), words: Vec::new() }) } else { Err(Trouble::Offline("".into())) });
        let begin = || {
            let (tell, told) = std::sync::mpsc::channel();
            let lines: Lines = Box::new(|section| Some((0..section).map(|i| ("en-US".to_owned(), format!("Sentence {i} of {section}"), None)).collect()));
            (Downloads::new(say.clone(), &root, "book", "en-US".into(), BTreeMap::new(), lines, move || _ = tell.send(())), told)
        };
        let until = |d: &Downloads, told: &std::sync::mpsc::Receiver<()>, c: &Chapter, state: State| while d.state(c) != state { told.recv_timeout(Duration::from_secs(5)).expect("it goes on") };
        let (d, told) = begin();
        assert_eq!(d.state(&all[0]), State::None);
        d.fetch(all.clone());
        until(&d, &told, &all[1], State::Whole);
        assert_eq!((d.state(&all[0]), d.sum().0), (State::Whole, 0));
        // Without a connection it is still heard; and another voice has said nothing yet.
        online.store(false, Ordering::Relaxed);
        let heard = kept::kept(say.clone(), root.clone(), "book", 1);
        assert_eq!(heard("Sentence 3 of 4", "en-US", "en-US-AriaNeural").unwrap().sound, b"Sentence 3 of 4");
        assert!(heard("Something else", "en-US", "en-US-AriaNeural").is_err());
        d.speak(&[("en".to_owned(), "en-US-GuyNeural".to_owned())].into());
        assert_eq!(d.state(&all[0]), State::None);
        d.fetch([all[1].clone()]);
        until(&d, &told, &all[1], State::Waits);
        // The next time it goes on by itself.
        drop(d);
        online.store(true, Ordering::Relaxed);
        let (d, told) = begin();
        until(&d, &told, &all[1], State::Whole);
        d.clear();
        assert_eq!((d.state(&all[1]), d.sum().1), (State::None, false));
        drop(d);
        fs::remove_dir_all(root.parent().unwrap()).unwrap();
    }
}
