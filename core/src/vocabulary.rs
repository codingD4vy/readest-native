//! The words the reader looked up, with the sentences they were in, as Readest's vocabulary builder has
//! them (its services/vocabulary): what is kept of each, how two devices' copies become one, and what is
//! exported.

use crate::{Result, library::{lock, now, store_text}, shelf::fold};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{collections::{BTreeMap, HashMap, HashSet}, path::PathBuf, sync::LazyLock};
use unicode_normalization::UnicodeNormalization;

/// So many sentences are kept for a word.
const SENTENCES: usize = 20;
/// The longest sentence, in letters.
const LONGEST: usize = 300;

/// `none`: it was only looked up.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    #[default]
    None,
    Learning,
    Mastered,
}

/// A sentence that a word was looked up in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Occurrence {
    pub sentence: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub book_hash: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub book_title: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub book_author: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cfi: Option<String>,
    /// When, in milliseconds.
    pub at: u64,
    #[serde(flatten)]
    rest: Map<String, Value>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Entry {
    /// The language and the key: the same on every device.
    pub id: String,
    /// `en`, or `und` where it isn't known.
    pub lang: String,
    pub key: String,
    /// As it was first looked up.
    pub word: String,
    pub state: State,
    /// What the reader wants to be told of it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hint: Option<String>,
    /// The newest first.
    pub occurrences: Vec<Occurrence>,
    pub created_at: u64,
    /// When its state or its hint were changed last, on any device; 0 for one that was only looked up.
    pub modified_at: u64,
    pub deleted_at: Option<u64>,
    /// The cloud doesn't know of it yet.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub dirty: bool,
}

impl Entry {
    /// When it was last looked up, or came here.
    pub fn seen(&self) -> u64 {
        self.occurrences.first().map_or(self.created_at, |o| o.at)
    }

    pub fn is_here(&self) -> bool {
        self.deleted_at.is_none_or(|at| at == 0)
    }

    fn deleted(&self) -> Option<u64> {
        self.deleted_at.filter(|at| *at != 0)
    }
}

pub(crate) fn without_edges(word: &str) -> std::borrow::Cow<'_, str> {
    static EDGES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[^\p{L}\p{M}\p{N}]+|[^\p{L}\p{M}\p{N}]+$").unwrap());
    EDGES.replace_all(word, "")
}

/// Without what stands around it, in small letters.
pub fn key(word: &str) -> String {
    without_edges(&word.replace(['’', '‘'], "'")).to_lowercase()
}

pub fn id(lang: &str, key: &str) -> String {
    format!("{lang}:{key}")
}

/// The language that a book's words go by.
pub fn lang(tag: Option<&str>) -> String {
    tag.and_then(|t| t.split('-').next()).filter(|l| !l.is_empty()).map_or("und".into(), str::to_lowercase)
}

/// The sentence around a word, given what is before and after it. Of a very long one only what is near it.
pub fn sentence(before: &str, word: &str, after: &str) -> String {
    let ends = |c: char| matches!(c, '.' | '!' | '?' | '。' | '！' | '？' | '…');
    let start = before.rfind(ends).map_or(0, |i| i + before[i..].chars().next().map_or(0, char::len_utf8));
    let end = after.find(ends).unwrap_or(after.len());
    let end = after[end..].find(|c| !ends(c)).map_or(after.len(), |i| end + i);
    let collapse = |s: &str| {
        let mut out = String::new();
        for c in s.chars() {
            match c.is_whitespace() || c == '\u{feff}' {
                true if out.ends_with(' ') => {}
                true => out.push(' '),
                false => out.push(c),
            }
        }
        out
    };
    let (mut pre, word, mut post) = (collapse(&before[start..]).trim_start().to_owned(), collapse(word), collapse(&after[..end]).trim_end().to_owned());
    let long = word.chars().count();
    if long >= LONGEST {
        return word.chars().take(LONGEST).collect::<String>().trim_end().to_owned() + "…";
    }
    let half = (LONGEST - long) / 2;
    let (many, more) = (pre.chars().count(), post.chars().count());
    if many > half {
        pre = if half == 0 { String::new() } else { format!("…{}", pre.chars().skip(many - half).collect::<String>().trim_start()) };
    }
    if more > half {
        post = if half == 0 { String::new() } else { format!("{}…", post.chars().take(half).collect::<String>().trim_end()) };
    }
    format!("{pre}{word}{post}").trim().to_owned()
}

/// The newest first, each sentence of a book once.
fn in_order(mut all: Vec<Occurrence>) -> Vec<Occurrence> {
    all.sort_by_key(|o| std::cmp::Reverse(o.at));
    let mut seen = HashSet::new();
    all.retain(|o| seen.insert(format!("{}|{}", o.book_hash.as_ref().or(o.book_title.as_ref()).map_or("", |b| b), o.sentence.replace('\0', ""))));
    all.truncate(SENTENCES);
    all
}

/// Two devices' copies as one: what was changed last has its state and its hint; the sentences are those of both,
/// without those from before it was deleted.
pub fn merge(a: &Entry, b: &Entry) -> Entry {
    let tie = |e: &Entry| (e.deleted().is_some(), format!("{}|{}|{}", match e.state { State::None => "none", State::Learning => "learning", State::Mastered => "mastered" }, e.hint.as_deref().unwrap_or_default(), e.word));
    let first = if a.modified_at != b.modified_at { a.modified_at > b.modified_at } else { tie(a) >= tie(b) };
    let (winner, loser) = if first { (a, b) } else { (b, a) };
    let base = Entry { dirty: false, ..winner.clone() };
    if let Some(gone) = winner.deleted() {
        // A device that missed that may have looked it up since: then it is back, unmarked.
        let after: Vec<_> = loser.occurrences.iter().filter(|o| o.at > gone).cloned().collect();
        return match after.is_empty() {
            true => Entry { occurrences: Vec::new(), ..base },
            false => Entry { hint: None, state: State::None, deleted_at: None, occurrences: in_order(after), ..base },
        };
    }
    let gone = loser.deleted().unwrap_or(0);
    let all = winner.occurrences.iter().chain(&loser.occurrences).filter(|o| o.at > gone).cloned().collect();
    Entry { created_at: a.created_at.min(b.created_at), deleted_at: None, occurrences: in_order(all), ..base }
}

/// How far the cloud's words were taken in, and whose those are.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Cursor {
    pub user_id: String,
    pub ts: String,
    pub id: String,
}

/// As in Readest's vocabulary.json, and how far it was synced.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Kept {
    entries: Vec<Entry>,
    cursor: Option<Cursor>,
}

/// Writes them if they changed. Nobody has to wait for the file.
pub fn save(words: &std::sync::Mutex<Words>) -> Result<()> {
    let (path, text) = { let mut words = lock(words); (words.path.clone(), words.unsaved()) };
    let Some(text) = text else { return Ok(()) };
    store_text(&path, &text).inspect_err(|_| lock(words).unsaved = true)
}

/// All words of the library. They are read when they are first needed.
pub struct Words {
    path: PathBuf,
    all: Option<BTreeMap<String, Entry>>,
    pub cursor: Option<Cursor>,
    unsaved: bool,
    /// Grows with every change.
    pub version: u64,
}

impl Words {
    pub fn at(path: PathBuf) -> Self {
        Self { path, all: None, cursor: None, unsaved: false, version: 0 }
    }

    pub fn all(&mut self) -> &mut BTreeMap<String, Entry> {
        if self.all.is_none() {
            let text = std::fs::read(&self.path).ok();
            let kept = text.as_ref().map(|t| serde_json::from_slice::<Kept>(t));
            if let Some(Err(e)) = &kept {
                eprintln!("{}: {e}", self.path.display());
                let _ = std::fs::copy(&self.path, self.path.with_extension("json.bak"));
            }
            let kept = kept.and_then(|k| k.ok()).unwrap_or_default();
            self.cursor = kept.cursor.filter(|_| !kept.entries.is_empty());
            self.all = Some(kept.entries.into_iter().map(|e| (e.id.clone(), e)).collect());
        }
        self.all.as_mut().expect("just read")
    }

    fn put(&mut self, entry: Entry) {
        self.all().insert(entry.id.clone(), entry);
        self.changed();
    }

    pub fn changed(&mut self) {
        self.unsaved = true;
        self.version += 1;
    }

    /// How far it was synced is another; the words are what they were.
    pub fn moved(&mut self) {
        self.unsaved = true;
    }

    /// What is to be written, if anything changed.
    fn unsaved(&mut self) -> Option<Vec<u8>> {
        #[derive(Serialize)]
        struct Keeps<'a> {
            version: u32,
            entries: Vec<&'a Entry>,
            cursor: Option<Cursor>,
        }
        if !std::mem::take(&mut self.unsaved) {
            return None;
        }
        let cursor = self.cursor.clone();
        serde_json::to_vec(&Keeps { version: 1, entries: self.all().values().collect(), cursor }).ok()
    }

    /// What a backup has: Readest's file.
    pub fn to_backup(&mut self) -> Option<Value> {
        let entries: Vec<&Entry> = self.all().values().collect();
        (!entries.is_empty()).then(|| json!({ "version": 1, "entries": entries }))
    }

    pub fn from_backup(&mut self, backup: &[u8]) -> Result<()> {
        let kept: Kept = serde_json::from_slice(backup).map_err(|e| e.to_string())?;
        for theirs in kept.entries {
            let merged = self.all().get(&theirs.id).map_or_else(|| theirs.clone(), |own| merge(own, &theirs));
            self.put(Entry { dirty: true, ..merged });
        }
        Ok(())
    }

    fn here(&mut self, word: &str, lang: &str) -> Option<Entry> {
        let key = key(word);
        if key.is_empty() {
            return None;
        }
        let id = id(lang, &key);
        // One that was only looked up says nothing about its state: it never outranks what another device says.
        let fresh = || Entry { id: id.clone(), lang: lang.into(), key: key.clone(), word: word.trim().into(), created_at: now(), ..Entry::default() };
        Some(self.all().get(&id).filter(|e| e.is_here()).cloned().unwrap_or_else(fresh))
    }

    /// It was looked up.
    pub fn record(&mut self, word: &str, lang: &str, at: Occurrence) {
        if let Some(mut entry) = self.here(word, lang) {
            entry.occurrences.insert(0, at);
            entry.occurrences = in_order(entry.occurrences);
            self.put(Entry { dirty: true, ..entry });
        }
    }

    pub fn state(&mut self, word: &str, lang: &str) -> (State, Option<String>) {
        self.all().get(&id(lang, &key(word))).filter(|e| e.is_here()).map_or((State::None, None), |e| (e.state, e.hint.clone()))
    }

    /// Changes it as the reader wants; it comes here if it isn't yet.
    pub fn edit(&mut self, word: &str, lang: &str, change: impl FnOnce(&mut Entry)) {
        if let Some(mut entry) = self.here(word, lang) {
            change(&mut entry);
            entry.hint = entry.hint.map(|h| h.trim().to_owned()).filter(|h| !h.is_empty());
            self.put(Entry { modified_at: now(), dirty: true, ..entry });
        }
    }

    pub fn remove(&mut self, id: &str) {
        if let Some(entry) = self.all().get(id).cloned() {
            let at = now();
            self.put(Entry { hint: None, state: State::None, occurrences: Vec::new(), deleted_at: Some(at), modified_at: at, dirty: true, ..entry });
        }
    }

    pub fn to_push(&mut self) -> Vec<Entry> {
        self.all().values().filter(|e| e.dirty).cloned().collect()
    }

    /// The cloud has these, unless they were changed meanwhile.
    pub fn pushed(&mut self, sent: &[Entry]) {
        for e in sent {
            if let Some(own) = self.all().get_mut(&e.id).filter(|own| *own == e) {
                own.dirty = false;
            }
        }
        self.unsaved = true;
    }

    /// Takes in what the cloud has.
    pub fn pull(&mut self, rows: Vec<Entry>) {
        for theirs in rows {
            let merged = match self.all().get(&theirs.id) {
                Some(own) => Entry { dirty: own.dirty, ..merge(own, &theirs) },
                None => theirs,
            };
            if self.all().get(&merged.id) != Some(&merged) {
                self.put(merged);
            }
        }
    }
}

/// A word as the cloud has it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Row {
    id: String,
    lang: String,
    word_key: String,
    word: String,
    state: State,
    hint: Option<String>,
    #[serde(default)]
    occurrences: Vec<Occurrence>,
    created_at: u64,
    modified_at: u64,
    deleted_at: Option<u64>,
    #[serde(default, skip_serializing)]
    pub updated_at: Option<String>,
}

impl From<&Entry> for Row {
    fn from(e: &Entry) -> Self {
        Self {
            id: e.id.clone(), lang: e.lang.clone(), word_key: e.key.clone(), word: e.word.clone(), state: e.state, hint: e.hint.clone(),
            occurrences: e.occurrences.clone(), created_at: e.created_at, modified_at: e.modified_at, deleted_at: e.deleted(), updated_at: None,
        }
    }
}

impl From<Row> for Entry {
    fn from(r: Row) -> Self {
        Self {
            id: r.id, lang: r.lang, key: r.word_key, word: r.word, state: r.state, hint: r.hint.filter(|h| !h.is_empty()),
            occurrences: r.occurrences, created_at: r.created_at, modified_at: r.modified_at, deleted_at: r.deleted_at, dirty: false,
        }
    }
}

impl Row {
    pub fn id(&self) -> &str {
        &self.id
    }
}

/// Names in order: of two that differ in nothing else, the one in small letters comes first.
fn by_name(text: &str) -> (String, String) {
    let other = |c: char| if c.is_lowercase() { c.to_uppercase().next() } else { c.to_lowercase().next() };
    (fold(text), text.chars().map(|c| other(c).unwrap_or(c)).collect())
}

/// Which of the words are shown, and in which order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    pub state: Option<State>,
    pub books: Option<HashSet<String>>,
    pub lang: String,
    pub text: String,
}

pub const SORTS: [(&str, &str); 6] = [
    ("recent", "Last Looked Up"), ("occurrences", "Most Saved Sentences"), ("newest", "Newest Added"), ("oldest", "Oldest Added"), ("az", "Alphabetical A-Z"), ("za", "Alphabetical Z-A"),
];

pub fn filter<'a>(all: impl Iterator<Item = &'a Entry>, by: &Filter, sort: &str) -> Vec<&'a Entry> {
    let text = by.text.trim().to_lowercase();
    let has = |s: &str| s.to_lowercase().contains(&text);
    let mut out: Vec<&Entry> = all
        .filter(|e| e.is_here() && by.state.is_none_or(|s| s == e.state) && (by.lang.is_empty() || by.lang == e.lang))
        .filter(|e| by.books.as_ref().is_none_or(|b| e.occurrences.iter().any(|o| o.book_hash.as_ref().is_some_and(|h| b.contains(h)))))
        .filter(|e| text.is_empty() || has(&e.word) || e.hint.as_deref().is_some_and(has))
        .collect();
    let name = |e: &&Entry| by_name(&e.word);
    match sort {
        "occurrences" => out.sort_by_key(|e| std::cmp::Reverse((e.occurrences.len(), e.seen()))),
        "newest" => out.sort_by_cached_key(|e| (std::cmp::Reverse(e.created_at), name(e))),
        "oldest" => out.sort_by_cached_key(|e| (e.created_at, name(e))),
        "az" => out.sort_by_cached_key(name),
        "za" => out.sort_by_cached_key(|e| std::cmp::Reverse(name(e))),
        _ => out.sort_by_key(|e| std::cmp::Reverse(e.seen())),
    }
    out
}

/// The books that words are from. Editions of one are one here.
#[derive(Clone, Debug, PartialEq)]
pub struct Source {
    pub id: String,
    pub label: String,
    pub hashes: HashSet<String>,
}

pub fn books<'a>(all: impl Iterator<Item = &'a Entry>) -> Vec<Source> {
    fn text(t: &Option<String>) -> Option<&str> {
        t.as_deref().map(str::trim).filter(|t| !t.is_empty())
    }
    let (mut order, mut found) = (Vec::new(), HashMap::<&str, (&str, Option<&str>)>::new());
    for o in all.filter(|e| e.is_here()).flat_map(|e| &e.occurrences) {
        let Some(hash) = o.book_hash.as_deref().filter(|h| !h.is_empty()) else { continue };
        let (title, author) = (text(&o.book_title), text(&o.book_author));
        let known = found.get(hash);
        if known.is_some_and(|k| k.1.is_some() || title.is_none() || author.is_none()) {
            continue;
        }
        if known.is_none() {
            order.push(hash);
        }
        found.insert(hash, (title.unwrap_or(hash), author.filter(|_| title.is_some())));
    }
    order.sort_by_cached_key(|h| by_name(found[h].0));
    let plain = |t: &str| t.nfc().collect::<String>().to_lowercase();
    let (mut groups, mut at, mut titled) = (Vec::<(Source, String, Option<&str>)>::new(), HashMap::new(), HashMap::<String, usize>::new());
    for hash in order {
        let (title, author) = found[hash];
        let name = plain(title);
        let id = author.map_or(hash.to_owned(), |a| json!([name, plain(a)]).to_string());
        let k = *at.entry(id.clone()).or_insert_with(|| {
            *titled.entry(name.clone()).or_default() += 1;
            groups.push((Source { id, label: title.to_owned(), hashes: HashSet::new() }, name, author));
            groups.len() - 1
        });
        groups[k].0.hashes.insert(hash.to_owned());
    }
    groups.into_iter().map(|(source, name, author)| match author {
        Some(author) if titled[&name] > 1 => Source { label: format!("{} · {author}", source.label), ..source },
        _ => source,
    }).collect()
}

/// Where a word is in a sentence, in whichever letters.
pub fn found_in(sentence: &str, word: &str) -> Vec<std::ops::Range<usize>> {
    let re = regex::RegexBuilder::new(&regex::escape(word)).case_insensitive(true).build();
    re.map(|re| re.find_iter(sentence).map(|m| m.range()).filter(|r| !r.is_empty()).collect()).unwrap_or_default()
}

pub(crate) fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

fn one_line(s: &str) -> String {
    static BREAKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\t\r\n]+").unwrap());
    BREAKS.replace_all(s, " ").into_owned()
}

/// What is written without spaces.
pub(crate) static UNSPACED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{Han}\p{Hiragana}\p{Katakana}\p{Thai}]").unwrap());

/// The word in bold in a sentence that is HTML already.
fn bold(sentence: &str, word: &str) -> String {
    let w = regex::escape(&escape(word));
    if UNSPACED.is_match(word) {
        return Regex::new(&format!("(?i){w}")).map_or(sentence.into(), |re| re.replace_all(sentence, "<b>$0</b>").into_owned());
    }
    let re = fancy_regex::Regex::new(&format!(r"(?i)(^|[^\p{{L}}\p{{M}}\p{{N}}])({w})(?![\p{{L}}\p{{M}}\p{{N}}])"));
    re.map_or(sentence.into(), |re| re.replace_all(sentence, "$1<b>$2</b>").into_owned())
}

/// What a card says of a word, as HTML: the word, its last sentence with it in bold, the hint, the book and its author.
pub(crate) fn parts(e: &Entry) -> [String; 5] {
    let at = e.occurrences.first();
    let own = |t: Option<&str>| escape(&one_line(t.unwrap_or_default()));
    [
        own(Some(&e.word)), at.map(|o| bold(&own(Some(&o.sentence)), &one_line(&e.word))).unwrap_or_default(), own(e.hint.as_deref()),
        own(at.and_then(|o| o.book_title.as_deref())), own(at.and_then(|o| o.book_author.as_deref())),
    ]
}

/// The card of a word: the word, both sides, and its tags.
pub(crate) fn card(e: &Entry) -> (String, String, String, Vec<String>) {
    let [word, sentence, hint, book, author] = parts(e);
    let front = format!("<div style=\"font-size:1.6em\">{word}</div>{}", if sentence.is_empty() { sentence } else { format!("<div>{sentence}</div>") });
    let source: Vec<String> = [book, author].into_iter().filter(|s| !s.is_empty()).collect();
    let small = (!source.is_empty()).then(|| format!("<small>{}</small>", source.join(" — ")));
    let back: Vec<String> = Some(hint).filter(|h| !h.is_empty()).into_iter().chain(small).collect();
    let title = e.occurrences.first().and_then(|o| o.book_title.as_deref()).unwrap_or_default();
    let tags = ["readest".to_owned(), title.split_whitespace().collect::<Vec<_>>().join("_")].into_iter().filter(|t| !t.is_empty()).collect();
    (word, front, back.join("<br>"), tags)
}

/// A file that Anki imports, a card for each word. `entries`: what a dictionary has of them, by their ids.
pub fn to_anki(all: &[&Entry], entries: &HashMap<String, String>) -> String {
    let mut out = "#separator:tab\n#html:true\n#notetype:Basic\n#deck:Readest Vocabulary\n#tags column:3\n".to_owned();
    for e in all {
        let (_, front, back, tags) = card(e);
        let entry = entries.get(&e.id).filter(|t| !t.is_empty()).map(|t| format!("<hr><div style=\"text-align:start;font-size:0.85em\">{}</div>", one_line(t))).unwrap_or_default();
        out += &format!("{front}\t{back}{entry}\t{}\n", tags.join(" "));
    }
    out
}

/// A table for other programs.
pub fn to_csv(all: &[&Entry]) -> String {
    let field = |v: &str| {
        // A program must take none of it for a formula.
        let v = if v.starts_with(['=', '+', '-', '@', '\t', '\r']) { format!("'{v}") } else { v.to_owned() };
        if v.contains(['"', ',', '\r', '\n']) { format!("\"{}\"", v.replace('"', "\"\"")) } else { v }
    };
    let day = |ms: u64| crate::stats::day(ms / 1000).to_string();
    let mut out = "\u{feff}word,state,hint,latest sentence,all sentences,book,author,first looked up,last looked up,lookup count,language\r\n".to_owned();
    for e in all {
        let at = e.occurrences.first();
        let says = |f: fn(&Occurrence) -> Option<&String>| at.and_then(f).cloned().unwrap_or_default();
        let times = || e.occurrences.iter().map(|o| o.at);
        let row = [
            e.word.clone(),
            match e.state { State::None => "none", State::Learning => "learning", State::Mastered => "mastered" }.into(),
            e.hint.clone().unwrap_or_default(),
            says(|o| Some(&o.sentence)),
            e.occurrences.iter().map(|o| &*o.sentence).collect::<Vec<_>>().join("\n"),
            says(|o| o.book_title.as_ref()),
            says(|o| o.book_author.as_ref()),
            day(times().min().unwrap_or(e.created_at)),
            day(times().max().unwrap_or(e.created_at)),
            e.occurrences.len().to_string(),
            e.lang.clone(),
        ];
        out += &(row.iter().map(|v| field(v)).collect::<Vec<_>>().join(",") + "\r\n");
    }
    out
}

/// Said in a sentence, for what an entry is about.
impl Occurrence {
    pub fn new(sentence: String, book: Option<&crate::library::Book>, cfi: Option<String>) -> Self {
        let text = |s: &str| Some(s.to_owned()).filter(|s| !s.is_empty());
        Self { sentence, book_hash: book.map(|b| b.hash.clone()), book_title: book.and_then(|b| text(&b.title)), book_author: book.and_then(|b| text(&b.author)), cfi: cfi.filter(|c| !c.is_empty()), at: now(), rest: Map::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(v: &Value) -> Entry {
        serde_json::from_value(v.clone()).unwrap()
    }

    /// What Readest's own code makes of thousands of words: `VOCABULARY=FILE`, made by it.
    #[test]
    fn words_are_readests() {
        let Some(file) = std::env::var_os("VOCABULARY") else { return };
        let all: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
        let list = |k: &str| all[k].as_array().unwrap().clone();
        for m in list("merges") {
            assert_eq!(merge(&read(&m["a"]), &read(&m["b"])), read(&m["ab"]), "{m}");
        }
        for m in list("adds") {
            let mut e = read(&m["e"]);
            e.occurrences.insert(0, serde_json::from_value(m["o"].clone()).unwrap());
            e.occurrences = in_order(e.occurrences);
            assert_eq!(e, read(&m["out"]), "{m}");
        }
        for c in list("cuts") {
            let s = |k: &str| c[k].as_str().unwrap();
            assert_eq!(sentence(s("before"), s("word"), s("after")), s("out"), "{c}");
        }
        for k in list("keys") {
            assert_eq!(key(k[0].as_str().unwrap()), k[1].as_str().unwrap());
        }
        for l in list("lists") {
            let words: Vec<Entry> = l["all"].as_array().unwrap().iter().map(read).collect();
            let groups = books(words.iter());
            let shown: Vec<Value> = groups.iter().map(|g| {
                let mut hashes: Vec<_> = g.hashes.iter().collect();
                hashes.sort();
                json!([g.id, g.label, hashes])
            }).collect();
            assert_eq!(json!(shown), l["groups"], "{l}");
            let ids = |f: Filter, sort: &str| json!(filter(words.iter(), &f, sort).iter().map(|e| &e.id).collect::<Vec<_>>());
            assert_eq!(ids(Filter { text: l["q"].as_str().unwrap().into(), ..Filter::default() }, "recent"), l["recent"]);
            assert_eq!(ids(Filter { state: Some(State::Learning), books: groups.first().map(|g| g.hashes.clone()), lang: "en".into(), ..Filter::default() }, "occurrences"), l["state"]);
            let here = filter(words.iter(), &Filter::default(), "recent");
            assert_eq!(to_csv(&here), l["csv"].as_str().unwrap());
            assert_eq!(to_anki(&here, &HashMap::new()), l["anki"].as_str().unwrap());
        }
    }

    #[test]
    fn a_word_is_found_in_its_sentences() {
        assert_eq!(found_in("Über alles: über", "über"), [0..5, 13..18]);
        assert_eq!(found_in("a+b, a+B", "a+b"), [0..3, 5..8]);
        assert!(found_in("abc", "").is_empty());
    }

    #[test]
    fn a_word_is_looked_up_marked_and_deleted() {
        let dir = std::env::temp_dir().join(format!("readest-words-{}", std::process::id()));
        let path = dir.join("vocabulary.json");
        let mut words = Words::at(path.clone());
        let at = |s: &str, at: u64| Occurrence { at, ..Occurrence::new(s.into(), None, None) };
        words.record("“Whale”,", "en", at("A whale!", 5));
        words.record("whale", "en", at("The whale.", 9));
        words.record("whale", "en", at("A whale!", 12));
        words.record("--", "en", at("Nothing.", 9));
        assert_eq!(words.all().len(), 1);
        let whale = words.all()["en:whale"].clone();
        assert_eq!((&*whale.word, whale.modified_at, whale.occurrences.iter().map(|o| &*o.sentence).collect::<Vec<_>>()), ("“Whale”,", 0, vec!["A whale!", "The whale."]));
        words.edit("Whale", "en", |e| (e.state, e.hint) = (State::Learning, Some(" big ".into())));
        assert_eq!(words.state("whale", "en"), (State::Learning, Some("big".into())));
        // What was sent and then changed again is still to be sent.
        let sent = words.to_push();
        words.edit("whale", "en", |e| e.state = State::Mastered);
        words.pushed(&sent);
        assert_eq!(words.to_push().len(), 1);
        let words = std::sync::Mutex::new(words);
        save(&words).unwrap();
        let mut words = words.into_inner().unwrap();
        let mut again = Words::at(path.clone());
        assert_eq!(again.all(), words.all());
        // Another device's row, older: it only adds its sentence.
        again.pull(vec![Entry { state: State::Learning, occurrences: vec![at("Whale oil.", 3)], modified_at: 2, dirty: false, ..whale }]);
        assert!(again.state("whale", "en").0 == State::Mastered && again.all()["en:whale"].occurrences.len() == 3 && again.all()["en:whale"].dirty);
        again.remove("en:whale");
        assert_eq!(filter(again.all().values(), &Filter::default(), "recent").len(), 0);
        // A damaged file is kept beside.
        std::fs::write(&path, "{").unwrap();
        assert!(Words::at(path.clone()).all().is_empty() && path.with_extension("json.bak").exists());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
