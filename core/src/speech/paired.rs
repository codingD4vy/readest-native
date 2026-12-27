//! A recording of a book that isn't in its file: which of its chapters is which of the book's, and what is heard of a sentence
//! (Readest's services/audiobook/mapping.ts and services/tts/pairedAudiobook.ts).

use super::narrated::Cut;
use crate::{abs, audiobook::{self, player::{Cutter, Files, Recording, Track}}, epub::{Book as Epub, TocItem}, library::{Book, Shared, lock, now}, section::Section, speech::{skips::Skips, text::{At, Line}}};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::Arc};

/// What it is called in a book's config.
pub const KEY: &str = "audiobook";
const FOLDER: &str = "audiobook";
/// What can be taken for a recording.
pub const ENDINGS: [&str; 6] = ["m4b", "m4a", "mp3", "ogg", "wav", "aac"];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Paired {
    pub version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub narrator: Option<String>,
    pub files: Vec<Sound>,
    pub chapters: Vec<Chapter>,
    pub mappings: Vec<Pair>,
    pub created_at: u64,
    /// Where it is, if it is on a server.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<Source>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Sound {
    pub id: String,
    pub name: String,
    /// In the folder of the books; of one that isn't kept yet, where it is.
    pub path: String,
    pub duration: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Chapter {
    pub id: String,
    pub file_id: String,
    pub label: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Pair {
    pub ebook_chapter_id: String,
    pub audio_chapter_id: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Source {
    pub kind: String,
    pub server_id: String,
    pub item_id: String,
    pub tracks: Vec<Value>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// A chapter of the book that something can be paired with: by what it goes, and its name.
#[derive(Clone, Debug, PartialEq)]
pub struct TextChapter {
    pub id: String,
    pub label: String,
    section: usize,
    fragment: Option<String>,
}

/// Those that the contents lead to, each place once.
pub fn text_chapters(toc: &[TocItem], spine: &[String]) -> Vec<TextChapter> {
    let mut seen = HashSet::new();
    toc.iter().filter_map(|t| {
        let path = spine.get(t.section)?;
        let id = t.fragment.as_ref().map_or(path.clone(), |f| format!("{path}#{f}"));
        let label = if t.label.trim().is_empty() { id.clone() } else { t.label.trim().to_owned() };
        seen.insert(id.clone()).then(|| TextChapter { id, label, section: t.section, fragment: t.fragment.clone() })
    }).collect()
}

/// From the two that are said to be the same, each has the one that comes as much later or earlier.
pub fn sequential(ebook: &[String], audio: &[String], one: (&str, &str)) -> Vec<Pair> {
    let (Some(e), Some(a)) = (ebook.iter().position(|i| i == one.0), audio.iter().position(|i| i == one.1)) else { return Vec::new() };
    audio.iter().enumerate().filter_map(|(i, id)| {
        let ebook_chapter_id = ebook.get((i + e).checked_sub(a)?)?.clone();
        Some(Pair { ebook_chapter_id, audio_chapter_id: id.clone() })
    }).collect()
}

/// One chapter gets another recording, and all after it those that come next; or none, and the next one gets what it had.
pub fn realigned(mut pairs: HashMap<String, String>, ebook: &[String], audio: &[String], of: &str, to: &str) -> HashMap<String, String> {
    let Some(at) = ebook.iter().position(|i| i == of) else { return pairs };
    if to.is_empty() {
        let had = pairs.remove(of);
        return match (had, ebook.get(at + 1)) {
            (Some(had), Some(next)) => realigned(pairs, ebook, audio, next, &had),
            _ => pairs,
        };
    }
    ebook[at..].iter().for_each(|id| drop(pairs.remove(id)));
    pairs.extend(sequential(&ebook[at..], audio, (of, to)).into_iter().map(|p| (p.ebook_chapter_id, p.audio_chapter_id)));
    pairs
}

/// What of the recording belongs to a stretch of the book.
#[derive(Clone, Debug, PartialEq)]
struct Entry {
    section: usize,
    /// Where it begins, and what the last chapter in it is.
    first: usize,
    last: usize,
    file: String,
    audio: String,
    from: f64,
    to: f64,
}

/// Chapters of the recording that nothing is paired with go on with the one before.
fn spans(p: &Paired) -> HashMap<&str, (f64, f64)> {
    let paired: HashSet<&str> = p.mappings.iter().map(|m| &*m.audio_chapter_id).collect();
    let (mut spans, mut owner) = (HashMap::new(), HashMap::<&str, &str>::new());
    for c in &p.chapters {
        if paired.contains(&*c.id) {
            spans.insert(&*c.id, (c.start, c.end));
            owner.insert(&c.file_id, &c.id);
        } else if let Some(span) = owner.get(&*c.file_id).and_then(|o| spans.get_mut(o)) {
            span.1 = span.1.max(c.end);
        }
    }
    spans
}

fn entries(chapters: &[TextChapter], p: &Paired) -> Vec<Entry> {
    let audio: HashMap<&str, &Chapter> = p.chapters.iter().map(|c| (&*c.id, c)).collect();
    let pairs: HashMap<&str, &str> = p.mappings.iter().map(|m| (&*m.ebook_chapter_id, &*m.audio_chapter_id)).collect();
    let spans = spans(p);
    let all: Vec<(usize, &Chapter)> = chapters.iter().enumerate().filter_map(|(i, c)| {
        let a = audio.get(pairs.get(&*c.id)?)?;
        p.files.iter().any(|f| f.id == a.file_id).then_some((i, *a))
    }).collect();
    let mut out: Vec<Entry> = Vec::new();
    // Some in a row that have the same recording share it.
    for run in all.chunk_by(|a, b| a.1.id == b.1.id && b.0 == a.0 + 1) {
        let (start, end) = spans[&*run[0].1.id];
        let part = |k: usize| start + (end - start) * k as f64 / run.len() as f64;
        for (k, (i, a)) in run.iter().enumerate() {
            let section = chapters[*i].section;
            match out.last_mut() {
                Some(last) if k > 0 && last.section == section && last.audio == a.id => (last.last, last.to) = (*i, part(k + 1)),
                _ => out.push(Entry { section, first: *i, last: *i, file: a.file_id.clone(), audio: a.id.clone(), from: part(k), to: part(k + 1) }),
            }
        }
    }
    out
}

/// A pairing that can be heard.
pub struct Pairing {
    chapters: Vec<TextChapter>,
    entries: Vec<Entry>,
    sounds: HashMap<String, Arc<Recording>>,
}

impl Pairing {
    /// None where the book has none, or nothing of it is paired.
    pub fn of(book: &Epub, paired: &Paired, folder: &Path, client: Option<Arc<abs::Client>>) -> Option<Self> {
        let spine: Vec<String> = book.spine.iter().map(|s| s.path.clone()).collect();
        let chapters = text_chapters(&book.toc, &spine);
        let entries = entries(&chapters, paired);
        let sounds = paired.files.iter().filter_map(|f| Some((f.id.clone(), recording(f, paired.source.as_ref(), folder, client.clone())?))).collect();
        (!entries.is_empty()).then_some(Self { chapters, entries, sounds })
    }

    /// The sentences of a section that are heard, each with the part of the recording that it should be at: by the letters before it.
    pub fn lines(&self, section: &Section, book: Option<&str>, skips: Skips) -> Vec<Line> {
        let mut all = section.lines(book, skips);
        let order = section.reading_order();
        let begins = |i: usize| self.chapters[i].fragment.as_deref().and_then(|f| section.first_text_of(f)).and_then(|n| order.get(&n).copied()).unwrap_or(0);
        let mut out = Vec::new();
        for e in self.entries.iter().filter(|e| e.section == section.index) {
            let Some(sound) = self.sounds.get(&e.file) else { continue };
            let from = begins(e.first);
            let to = self.chapters.get(e.last + 1..).into_iter().flatten().zip(e.last + 1..).find(|(c, _)| c.section == e.section).map_or(usize::MAX, |(_, i)| begins(i));
            let (mine, rest): (Vec<Line>, Vec<Line>) = all.into_iter().partition(|l| match l.whole() {
                Some((At::Epub(p), _)) => (from..to).contains(&order.get(&p.node).copied().unwrap_or(0)),
                _ => false,
            });
            all = rest;
            let letters = |l: &Line| l.text.chars().count().max(1) as f64;
            let (sum, mut before) = (mine.iter().map(letters).sum::<f64>(), 0.0);
            let at = |n: f64| e.from + (e.to - e.from) * n / sum;
            for mut l in mine {
                let (a, n) = (before, letters(&l));
                before += n;
                l.cut = Some(Cut { book: Default::default(), path: "".into(), from: at(a), to: at(before), of: Some(sound.clone()) });
                out.push(l);
            }
        }
        out
    }
}

fn recording(f: &Sound, source: Option<&Source>, folder: &Path, client: Option<Arc<abs::Client>>) -> Option<Arc<Recording>> {
    if let Some(s) = source {
        let client = client?;
        let mut tracks: Vec<(Track, String)> = s.tracks.iter().map(|t| {
            let url = t["contentUrl"].as_str().unwrap_or_default().to_owned();
            (Track { start: t["startOffset"].as_f64().unwrap_or(0.0), duration: t["duration"].as_f64().unwrap_or(0.0), ending: String::new() }, url)
        }).collect();
        tracks.sort_by(|a, b| a.0.start.total_cmp(&b.0.start));
        let (tracks, urls): (Vec<_>, Vec<_>) = tracks.into_iter().unzip();
        let files: Files = Arc::new(move |i| Ok(Box::new(client.file(urls[i].clone())?)));
        return Some(Arc::new(Recording { tracks, files }));
    }
    let path = folder.join(&f.path);
    let ending = path.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
    let files: Files = Arc::new(move |_| Ok(Box::new(fs::File::open(&path).map_err(|e| format!("Can't read {}: {e}", path.display()))?)));
    Some(Arc::new(Recording { tracks: vec![Track { start: 0.0, duration: f.duration, ending }], files }))
}

/// To hear a chapter of it by itself, also before it is kept.
pub fn sound_of(library: &Shared, p: &Paired, chapter: &Chapter) -> Option<Arc<Recording>> {
    let f = p.files.iter().find(|f| f.id == chapter.file_id)?;
    let client = p.source.as_ref().and_then(|s| client(library, s));
    let folder = books(library);
    recording(f, p.source.as_ref(), &folder, client)
}

pub fn client(library: &Shared, s: &Source) -> Option<Arc<abs::Client>> {
    if s.kind == abs::ORBIT {
        return crate::homes::books::client(&lock(library).settings().bookorbit).ok().map(Arc::new);
    }
    let server = lock(library).settings().abs_servers.iter().find(|o| o.id == s.server_id).cloned()?;
    Some(Arc::new(abs::Client::new(server, Some(library.clone()))))
}

/// The folder that the books' own are in.
fn books(library: &Shared) -> PathBuf {
    lock(library).book_dir("x").parent().map(Path::to_path_buf).unwrap_or_default()
}

/// What the files the reader picked are, one after the other as they are numbered.
pub fn read(mut paths: Vec<PathBuf>, first: usize) -> Result<Paired, String> {
    paths.sort_by_cached_key(|p| crate::shelf::fold(&name(p)));
    let mut new = Paired { version: 1, ..Paired::default() };
    for (i, path) in paths.iter().enumerate() {
        let id = format!("audio-{}", first + i);
        let said = audiobook::about_any(path)?;
        new.title = new.title.or(Some(said.title).filter(|t| !t.is_empty()));
        new.narrator = new.narrator.or(Some(said.author).filter(|t| !t.is_empty()));
        let stem = name(path).rsplit_once('.').map(|n| n.0.to_owned()).unwrap_or(name(path));
        new.chapters.extend(said.chapters.into_iter().enumerate().map(|(k, c)| Chapter { id: format!("{id}:{k}"), file_id: id.clone(), label: if c.title.is_empty() { stem.clone() } else { c.title }, start: c.start, end: c.end }));
        new.files.push(Sound { id, name: name(path), path: path.to_string_lossy().into_owned(), duration: said.duration });
    }
    Ok(new)
}

fn name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// The same of an audiobook on a server.
pub fn read_streamed(library: &Shared, book: &Book) -> Result<Paired, String> {
    let (client, at) = abs::Client::of(book, library)?;
    let item = client.item(&at.item)?;
    let m = &item["media"];
    let mut tracks = m["tracks"].as_array().cloned().filter(|t| !t.is_empty()).ok_or("This audiobook has no audio tracks.")?;
    let number = |v: &Value| v.as_f64().unwrap_or(0.0);
    tracks.sort_by(|a, b| number(&a["startOffset"]).total_cmp(&number(&b["startOffset"])));
    let duration = tracks.iter().map(|t| number(&t["startOffset"]) + number(&t["duration"])).fold(0.0, f64::max);
    let one = |id: String, label: &str, i: usize, start: f64, end: f64| Chapter { id, file_id: "abs".into(), label: if label.trim().is_empty() { format!("Chapter {}", i + 1) } else { label.trim().into() }, start, end };
    let mut chapters: Vec<Chapter> = m["chapters"].as_array().into_iter().flatten().enumerate()
        .map(|(i, c)| one(format!("abs:{}", c["id"]), c["title"].as_str().unwrap_or_default(), i, number(&c["start"]), number(&c["end"]).min(duration))).filter(|c| c.end > c.start).collect();
    if chapters.is_empty() {
        chapters = tracks.iter().enumerate().map(|(i, t)| {
            let title = t["title"].as_str().unwrap_or_default();
            one(format!("abs:track:{}", t["index"]), title.rsplit_once('.').map_or(title, |n| n.0), i, number(&t["startOffset"]), number(&t["startOffset"]) + number(&t["duration"]))
        }).collect();
    }
    let names: Vec<&str> = m["metadata"]["narrators"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    let kept = tracks.iter().map(|t| serde_json::json!({ "index": t["index"], "startOffset": t["startOffset"], "duration": t["duration"], "contentUrl": t["contentUrl"] })).collect();
    Ok(Paired {
        version: 1, title: Some(book.title.clone()), narrator: Some(names.join(", ")).filter(|n| !n.is_empty()).or(m["metadata"]["narratorName"].as_str().map(str::to_owned)),
        files: vec![Sound { id: "abs".into(), name: book.title.clone(), path: format!("abs://{}/{}", at.server, at.item), duration }], chapters,
        source: Some(Source { kind: "audiobookshelf".into(), server_id: at.server, item_id: at.item, tracks: kept, rest: Map::new() }), ..Paired::default()
    })
}

/// What a book is paired with.
pub fn of(library: &Shared, hash: &str) -> Option<Paired> {
    serde_json::from_value(lock(library).open_book(hash).ok()?.config().rest.get(KEY)?.clone()).ok()
}

/// Keeps a pairing with the book, and copies of the files that aren't there yet. Those that are no longer wanted go; `None` for all.
pub fn keep(library: &Shared, hash: &str, new: Option<Paired>) -> Result<(), String> {
    let folder = books(library);
    let old = of(library, hash);
    let bad = |e: std::io::Error| format!("The audiobook can't be kept: {e}");
    let new = match new {
        None => None,
        Some(mut p) => {
            p.created_at = now().max(old.as_ref().map_or(0, |o| o.created_at) + 1);
            for f in p.files.iter_mut().filter(|f| Path::new(&f.path).is_absolute()) {
                let to = format!("{hash}/{FOLDER}/{}-{}-{}", p.created_at, f.id, crate::cloud::safe_name(&f.name));
                fs::create_dir_all(folder.join(hash).join(FOLDER)).map_err(bad)?;
                fs::copy(&f.path, folder.join(&to)).map_err(bad)?;
                f.path = to;
            }
            Some(p)
        }
    };
    let open = lock(library).open_book(hash)?;
    {
        let mut config = open.config();
        match &new {
            Some(p) => config.rest.insert(KEY.into(), serde_json::to_value(p).map_err(|e| e.to_string())?),
            None => config.rest.remove(KEY),
        };
        config.updated_at = now().max(config.updated_at + 1);
    }
    open.save()?;
    let own = format!("{hash}/{FOLDER}/");
    for f in old.into_iter().flat_map(|o| o.files).filter(|f| f.path.starts_with(&own) && !new.as_ref().is_some_and(|n| n.files.iter().any(|k| k.path == f.path))) {
        let _ = fs::remove_file(folder.join(&f.path));
    }
    Ok(())
}

/// Files that are added to those there are, in the order of their names.
pub fn added(old: &Paired, new: Paired) -> Paired {
    let mut all = Paired { files: [old.files.clone(), new.files].concat(), chapters: Vec::new(), ..old.clone() };
    all.files.sort_by_cached_key(|f| crate::shelf::fold(&f.name));
    let chapters = [old.chapters.clone(), new.chapters].concat();
    all.chapters = all.files.iter().flat_map(|f| chapters.iter().filter(|c| c.file_id == f.id).cloned()).collect();
    all
}

/// The samples of a part of a recording. One that goes on where the last ended is read on.
pub fn play(cutter: &mut Cutter, cut: &Cut) -> Result<(Vec<f32>, u32), String> {
    cutter.cut(cut.of.as_ref().ok_or("There is no recording")?, cut.from, cut.to)
}

#[test]
fn chapters_find_their_recordings() {
    let ids = |all: &[&str]| all.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
    let toc = |section, fragment: Option<&str>| TocItem { label: format!("{section}{fragment:?}"), section, fragment: fragment.map(str::to_owned), depth: 0 };
    let chapters = text_chapters(&[toc(0, None), toc(1, Some("a")), toc(1, Some("b")), toc(1, Some("b")), toc(2, None)], &ids(&["t.html", "u.html", "v.html"]));
    let names: Vec<String> = chapters.iter().map(|c| c.id.clone()).collect();
    assert_eq!(names, ["t.html", "u.html#a", "u.html#b", "v.html"]);
    let audio = ids(&["x", "y", "z"]);
    let pairs = sequential(&names, &audio, ("u.html#a", "y"));
    assert_eq!(pairs.iter().map(|p| (&*p.ebook_chapter_id, &*p.audio_chapter_id)).collect::<Vec<_>>(), [("t.html", "x"), ("u.html#a", "y"), ("u.html#b", "z")]);
    let map: HashMap<String, String> = pairs.into_iter().map(|p| (p.ebook_chapter_id, p.audio_chapter_id)).collect();
    // The first is only a heading: what it had goes to the next.
    let moved = realigned(map, &names, &audio, "t.html", "");
    assert_eq!((moved.get("t.html"), moved["u.html#a"].as_str(), moved["u.html#b"].as_str(), moved["v.html"].as_str()), (None, "x", "y", "z"));
    let c = |id: &str, start, end| Chapter { id: id.into(), file_id: "f".into(), start, end, ..Chapter::default() };
    let pair = |e: &str, a: &str| Pair { ebook_chapter_id: e.into(), audio_chapter_id: a.into() };
    let p = Paired { files: vec![Sound { id: "f".into(), duration: 100.0, ..Sound::default() }], chapters: vec![c("x", 0.0, 10.0), c("y", 10.0, 50.0), c("z", 50.0, 90.0)], mappings: vec![pair("t.html", "x"), pair("u.html#a", "y"), pair("u.html#b", "y"), pair("v.html", "y")], ..Paired::default() };
    // One recording for three chapters, with what follows it; two of them are in one section.
    assert_eq!(entries(&chapters, &p).iter().map(|e| (e.section, e.first, e.last, e.from.round(), e.to.round())).collect::<Vec<_>>(), [(0, 0, 0, 0.0, 10.0), (1, 1, 2, 10.0, 63.0), (2, 3, 3, 63.0, 90.0)]);
}
