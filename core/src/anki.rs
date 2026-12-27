//! Words and AnkiDroid's decks in step: notes for the words that are being learned go to a deck of Readest's, and what Anki
//! counts as mature comes back as mastered. After Readest's services/vocabulary/anki.ts and its AnkiDroidLink.kt.

use crate::{
    dictionary::Dictionary,
    vocabulary::{self, Entry, State, UNSPACED, Words, card, escape, id, key},
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap, HashSet}, path::Path, sync::{LazyLock, Mutex}};

/// The deck, and the kind of note that is Readest's own.
pub const DECK: &str = "Readest Vocabulary";
const FIELDS: [&str; 5] = ["Front", "Back", "Word", "Language", "Entry"];
const AUDIO: &str = "{{#Language}}{{#Word}}<br>[anki:tts lang={{Language}}]{{Word}}[/anki:tts]{{/Word}}{{/Language}}";
const ENTRY: &str = "{{#Entry}}<hr><div style=\"text-align:start;font-size:0.85em\">{{Entry}}</div>{{/Entry}}";
const CSS: &str = ".card { font-family: sans-serif; font-size: 20px; text-align: center; }";
const LANG: &str = "readest::lang::";
/// So many words are looked up at once, and an entry is at most so long.
const LOOKUPS: usize = 30;
const LONGEST: usize = 8000;

/// What a field of the reader's own kind of note gets, and what that is called.
pub const SOURCES: [(&str, &str); 9] = [
    ("word", "Word"), ("sentence", "Sentence"), ("hint", "Hint"), ("book", "Book Title"), ("author", "Author"), ("language", "Language"), ("entry", "Dictionary Entry"), ("audio", "Audio"), ("link", "Link to Book"),
];

/// How the words of a language or a book become notes.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Empty for Readest's, by language.
    pub deck: String,
    pub note_type: String,
    pub fields: BTreeMap<String, String>,
    pub tags: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profiles {
    pub profiles: Vec<Profile>,
    /// The profile's id by the language, and by the book, which comes first.
    pub languages: BTreeMap<String, String>,
    pub books: BTreeMap<String, String>,
}

impl Profiles {
    fn of(&self, e: &Entry) -> Option<&Profile> {
        let book = e.occurrences.first().and_then(|o| o.book_hash.as_ref()).and_then(|b| self.books.get(b));
        let id = book.or_else(|| self.languages.get(&e.lang))?;
        self.profiles.iter().find(|p| p.id == *id)
    }

    /// Removes one, and what it was used for.
    pub fn remove(&mut self, id: &str) {
        self.profiles.retain(|p| p.id != id);
        self.languages.retain(|_, p| p != id);
        self.books.retain(|_, p| p != id);
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Trouble {
    Away,
    Permission,
    /// It was never opened.
    NotReady,
    Other(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Away => "AnkiDroid isn't installed.",
            Self::Permission => "Allow Readest to access AnkiDroid in system settings.",
            Self::NotReady => "Open AnkiDroid once, then try again.",
            Self::Other(_) => "Could not reach AnkiDroid.",
        })
    }
}

type Answer<T> = Result<T, Trouble>;

#[derive(Clone, Debug, PartialEq)]
pub struct Deck {
    pub id: i64,
    pub name: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Kind {
    pub id: i64,
    pub name: String,
    pub fields: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
struct Row {
    id: i64,
    kind: i64,
    fields: Vec<String>,
    tags: String,
}

/// What this device remembers of it.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// The words whose mature cards were seen: one that the reader lowered since stays lowered.
    matured: HashSet<String>,
    no_audio: bool,
    /// The last note whose entry was looked up.
    entry_after: i64,
}

/// What came of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Went {
    pub voiced: usize,
    pub entered: usize,
    pub sent: usize,
    pub waiting: usize,
    pub added: usize,
    pub mastered: usize,
    pub skipped: usize,
    /// An older AnkiDroid doesn't say which cards are mature.
    pub cards: bool,
}

impl Went {
    pub fn says(&self) -> String {
        let one = |n: usize, text: &str| (n > 0).then(|| text.replace("{}", &n.to_string()));
        let mut all: Vec<String> = [
            one(self.voiced, "Added audio to {} cards"),
            one(self.entered, "Added dictionary entries to {} cards"),
            one(self.sent, "Added {} words to Anki"),
            one(self.waiting, "{} words not sent: their profile's note type is missing from AnkiDroid or has no Word field"),
            one(self.added, "Imported {} new words"),
            one(self.mastered, "{} now Mastered"),
        ].into_iter().flatten().collect();
        if !self.cards {
            all.push("Update AnkiDroid to bring back mastered words.".into());
        }
        if all.is_empty() { "In sync with Anki".into() } else { all.join(" · ") }
    }
}

/// AnkiDroid, through whoever can ask it.
pub struct Anki<'a> {
    pub ask: &'a dyn Fn(&Value) -> Value,
    pub words: &'a Mutex<Words>,
    pub profiles: &'a Profiles,
    /// Where it is remembered what was done.
    pub file: &'a Path,
    /// A language's name in English.
    pub name: &'a dyn Fn(&str) -> String,
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a pattern of ours")
}

/// The lines that are seen of a field.
fn lines(html: &str) -> Vec<String> {
    static BREAKS: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)<br\s*/?>|</?(?:div|p|li|h[1-6]|tr)\b[^>]*>"));
    static TAGS: LazyLock<Regex> = LazyLock::new(|| re(r"<[^>]*>"));
    static SOUND: LazyLock<Regex> = LazyLock::new(|| re(r"\[sound:[^\]]*\]"));
    let text = TAGS.replace_all(&BREAKS.replace_all(html, "\n"), "").into_owned();
    let text = crate::formats::mobi::unescape(&text);
    SOUND.replace_all(&text, "").lines().map(|l| l.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|l| !l.is_empty()).collect()
}

/// The word a note is for: what its first field asks for, or its first line.
fn headword(fields: &[String]) -> String {
    static CLOZE: LazyLock<Regex> = LazyLock::new(|| re(r"\{\{c\d+::(.*?)(?:::.*?)?\}\}"));
    let all = lines(fields.first().map_or("", String::as_str));
    CLOZE.captures(&all.join("\n")).map(|c| c[1].trim().to_owned()).or_else(|| all.first().cloned()).unwrap_or_default()
}

fn is_word(word: &str) -> bool {
    let long = word.chars().count();
    !word.is_empty() && long <= 40 && word.split(' ').count() <= 5 && !(UNSPACED.is_match(word) && long > 12)
}

fn is_ours(tags: &str) -> bool {
    tags.split_whitespace().any(|t| t == "readest")
}

fn hint_of(fields: &[String], tags: &str) -> Option<String> {
    static REST: LazyLock<Regex> = LazyLock::new(|| re(r"(?is)<hr.*$|<small>.*?</small>"));
    let back = fields.get(1).map_or("", String::as_str);
    // On our own cards the book and the entry follow.
    let back = if is_ours(tags) { REST.replace_all(back, "").into_owned() } else { back.to_owned() };
    lines(&back).first().map(|l| l.chars().take(80).collect())
}

fn lang_of(tags: &str) -> Option<&str> {
    tags.split_whitespace().find(|t| t.len() > LANG.len() && t.to_lowercase().starts_with(LANG)).map(|t| &t[LANG.len()..])
}

fn mark(state: State) -> Option<&'static str> {
    match state { State::Learning => Some("readest::learning"), State::Mastered => Some("readest::mastered"), State::None => None }
}

/// Anki shows any space as one.
fn plain(key: &str) -> String {
    key.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Words by the id that a card of theirs has: those that are here first, then those spelled exactly so.
fn by_card(all: &BTreeMap<String, Entry>) -> HashMap<String, &Entry> {
    let rank = |e: &Entry| (e.deleted_at.is_some(), plain(&e.key) != e.key);
    let mut out: HashMap<String, &Entry> = HashMap::new();
    for e in all.values() {
        let at = out.entry(id(&e.lang, &plain(&e.key))).or_insert(e);
        if rank(e) < rank(at) {
            *at = e;
        }
    }
    out
}

/// The language most words are of.
pub fn usual_lang(all: &BTreeMap<String, Entry>) -> String {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    all.values().filter(|e| e.is_here() && e.lang != "und").for_each(|e| *counts.entry(&e.lang).or_default() += 1);
    counts.into_iter().max_by_key(|c| c.1).map_or("en", |c| c.0).to_owned()
}

/// A language as Anki has it for a voice, `de_DE`: with less AnkiDroid finds none.
fn voice(lang: &str) -> String {
    const REGIONS: [(&str, &str); 46] = [
        ("en", "US"), ("es", "ES"), ("fr", "FR"), ("de", "DE"), ("it", "IT"), ("pt", "BR"), ("ru", "RU"), ("ja", "JP"), ("zh", "CN"), ("ko", "KR"), ("nl", "NL"), ("sv", "SE"), ("pl", "PL"), ("tr", "TR"), ("ar", "EG"), ("he", "IL"),
        ("hi", "IN"), ("el", "GR"), ("cs", "CZ"), ("da", "DK"), ("fi", "FI"), ("uk", "UA"), ("vi", "VN"), ("la", "VA"), ("fa", "IR"), ("th", "TH"), ("id", "ID"), ("ms", "MY"), ("no", "NO"), ("nb", "NO"), ("nn", "NO"), ("hu", "HU"), ("ro", "RO"),
        ("bg", "BG"), ("ca", "ES"), ("hr", "HR"), ("sk", "SK"), ("sl", "SI"), ("sr", "RS"), ("et", "EE"), ("lv", "LV"), ("lt", "LT"), ("ga", "IE"), ("bn", "BD"), ("ta", "IN"), ("is", "IS"),
    ];
    let mut parts = lang.split(['-', '_']);
    let base = parts.next().unwrap_or_default().to_lowercase();
    let own = parts.find(|p| p.len() == 2).map(str::to_uppercase);
    own.or_else(|| REGIONS.iter().find(|r| r.0 == base).map(|r| r.1.to_owned())).map(|r| format!("{base}_{r}")).unwrap_or_default()
}

/// Which fields of a kind of note have the word, the hint and the entry.
#[derive(Clone, Copy)]
struct Layout {
    word: Option<usize>,
    hint: Option<usize>,
    entry: Option<usize>,
}

type Layouts = HashMap<i64, Layout>;

fn layouts(profiles: &Profiles, kinds: &[Kind], ours: Option<&Kind>) -> Layouts {
    let mut out: Layouts = ours.map(|k| (k.id, Layout { word: Some(0), hint: Some(1), entry: k.fields.iter().position(|f| f == "Entry") })).into_iter().collect();
    for p in &profiles.profiles {
        let Some(kind) = kinds.iter().find(|k| !p.note_type.is_empty() && k.name == p.note_type) else { continue };
        let at = |source: &str| kind.fields.iter().position(|f| p.fields.get(f).is_some_and(|s| s == source));
        let l = out.entry(kind.id).or_insert(Layout { word: None, hint: None, entry: None });
        (l.word, l.hint, l.entry) = (l.word.or_else(|| at("word")), l.hint.or_else(|| at("hint")), l.entry.or_else(|| at("entry")));
    }
    out
}

/// With its word and hint first, as they are read.
fn seen(row: &Row, layouts: &Layouts) -> Row {
    let Some(l) = layouts.get(&row.kind).filter(|l| (l.word, l.hint) != (Some(0), Some(1))) else { return row.clone() };
    let get = |i: Option<usize>| i.and_then(|i| row.fields.get(i)).cloned().unwrap_or_default();
    Row { fields: vec![get(l.word), get(l.hint)], ..row.clone() }
}

/// A deck and those in it.
fn family(decks: &[Deck], name: &str) -> Vec<i64> {
    decks.iter().filter(|d| d.name == name || d.name.strip_prefix(name).is_some_and(|r| r.starts_with("::"))).map(|d| d.id).collect()
}

struct Plan {
    /// A word, its language, and what it becomes.
    words: Vec<(String, String, Option<State>, Option<String>)>,
    added: usize,
    mastered: usize,
    skipped: usize,
    matured: HashSet<String>,
}

/// What notes change of the words. New ones are being learned, or mastered; those that are here only go up. Deleted ones stay so.
fn plan(rows: &[Row], mature: &HashSet<i64>, all: &BTreeMap<String, Entry>, lang: &str, applied: &HashSet<String>) -> Plan {
    let mut out = Plan { words: Vec::new(), added: 0, mastered: 0, skipped: 0, matured: HashSet::new() };
    let mut found: Vec<(String, String, String, bool, Option<String>)> = Vec::new();
    for n in rows {
        let word = headword(&n.fields);
        if !is_word(&word) || key(&word).is_empty() {
            out.skipped += 1;
            continue;
        }
        let lang = lang_of(&n.tags).unwrap_or(lang);
        let (at, is_mature, hint) = (id(lang, &key(&word)), mature.contains(&n.id), hint_of(&n.fields, &n.tags));
        match found.iter_mut().find(|f| f.0 == at) {
            Some(f) => {
                f.3 |= is_mature;
                f.4 = f.4.take().or(hint);
            }
            None => found.push((at, word, lang.to_owned(), is_mature, hint)),
        }
    }
    let index = by_card(all);
    for (at, word, lang, mature, hint) in found {
        let now = index.get(&at);
        if now.is_some_and(|e| e.deleted_at.is_some()) {
            out.skipped += 1;
            continue;
        }
        if mature {
            out.matured.insert(now.map_or(at, |e| e.id.clone()));
        }
        match now {
            None => {
                out.added += 1;
                out.mastered += usize::from(mature);
                out.words.push((word, lang, Some(if mature { State::Mastered } else { State::Learning }), hint));
            }
            Some(e) => {
                let rises = mature && !applied.contains(&e.id) && e.state != State::Mastered;
                out.mastered += usize::from(rises);
                let hint = hint.filter(|_| e.hint.as_ref().is_none_or(String::is_empty));
                if rises || hint.is_some() {
                    out.words.push((e.word.clone(), e.lang.clone(), rises.then_some(State::Mastered), hint));
                }
            }
        }
    }
    out
}

/// Those that no note is there for, in their language or in none that is said.
fn missing<'a>(all: &[&'a Entry], there: &[Row]) -> Vec<&'a Entry> {
    let have: HashSet<(Option<String>, String)> = there.iter().map(|n| (lang_of(&n.tags).map(str::to_owned), key(&headword(&n.fields)))).filter(|k| !k.1.is_empty()).collect();
    all.iter().filter(|e| {
        let key = key(&headword(&[card(e).1]));
        !have.contains(&(Some(e.lang.clone()), key.clone())) && !have.contains(&(None, key))
    }).copied().collect()
}

/// An entry as a card can show it: only what forms text, and not longer than it may be.
pub fn entry_html(html: &str) -> String {
    use crate::dom::Dom;
    const KEEP: [&str; 24] = ["p", "div", "br", "hr", "b", "strong", "i", "em", "u", "sup", "sub", "small", "ol", "ul", "li", "dl", "dt", "dd", "blockquote", "table", "tbody", "tr", "td", "th"];
    const DROP: [&str; 16] = ["script", "style", "link", "meta", "template", "noscript", "img", "picture", "svg", "audio", "video", "iframe", "object", "button", "input", "select"];
    let doc = crate::section::parse_text(html);
    let dom = Dom(&doc);
    // True once it is full.
    fn add(dom: Dom, n: blitz_dom::NodeId, out: &mut String) -> bool {
        for &child in dom.nodes(n) {
            let tag = dom.tag(child);
            if out.len() >= LONGEST {
                return true;
            }
            if tag.is_empty() {
                let text = escape(&dom.text(child));
                if out.len() + text.len() > LONGEST && !out.trim().is_empty() {
                    return true;
                }
                out.extend(text.chars().take(LONGEST));
                continue;
            }
            if DROP.contains(&tag) {
                continue;
            }
            let (open, close) = match tag {
                "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => ("<p><b>".to_owned(), "</b></p>".to_owned()),
                "br" | "hr" => (format!("<{tag}>"), String::new()),
                t if KEEP.contains(&t) => (format!("<{t}>"), format!("</{t}>")),
                _ => Default::default(),
            };
            out.push_str(&open);
            let full = add(dom, child, out);
            out.push_str(&close);
            if full {
                return true;
            }
        }
        false
    }
    let mut out = String::new();
    let body = dom.inside(doc.root_element().id).into_iter().find(|n| dom.tag(*n) == "body").unwrap_or(doc.root_element().id);
    add(dom, body, &mut out);
    if lines(&out).is_empty() { String::new() } else { out }
}

/// What a dictionary has of a word, for a card.
pub fn entry(dictionary: &dyn Dictionary, word: &str, lang: &str) -> String {
    let lang = if lang == "und" { "" } else { lang };
    let found = crate::dictionary::candidates(word, lang).iter().find_map(|w| dictionary.look_up(w, lang).transpose());
    match found {
        Some(Ok(e)) => entry_html(&e.html),
        Some(Err(e)) => {
            eprintln!("Anki: no entry of {word}: {e}");
            String::new()
        }
        None => String::new(),
    }
}

impl Anki<'_> {
    fn call(&self, value: Value) -> Answer<Value> {
        let got = (self.ask)(&value);
        match got["error"].as_str() {
            None => Ok(got),
            Some("permission") => Err(Trouble::Permission),
            Some("not_ready") => Err(Trouble::NotReady),
            Some(e) => Err(Trouble::Other(e.to_owned())),
        }
    }

    /// None where it gives no list at all, as for a search that nothing fits.
    fn query(&self, path: &str, columns: &[&str], search: Option<&str>) -> Answer<Option<Vec<Vec<String>>>> {
        let got = self.call(json!({ "do": "query", "path": path, "columns": columns, "where": search }))?;
        let row = |r: &Value| r.as_array().into_iter().flatten().map(|c| c.as_str().unwrap_or_default().to_owned()).collect();
        Ok(got["rows"].as_array().map(|r| r.iter().map(row).collect()))
    }

    fn rows(&self, path: &str, columns: &[&str]) -> Answer<Vec<Vec<String>>> {
        self.query(path, columns, None)?.ok_or_else(|| Trouble::Other("AnkiDroid returned no cursor".into()))
    }

    fn insert(&self, path: &str, values: Value) -> Answer<i64> {
        self.call(json!({ "do": "insert", "path": path, "values": values }))?["id"].as_i64().ok_or_else(|| Trouble::Other(format!("nothing was added to {path}")))
    }

    fn update(&self, path: &str, values: Value) -> Answer<usize> {
        Ok(self.call(json!({ "do": "update", "path": path, "values": values }))?["count"].as_u64().unwrap_or(0) as usize)
    }

    /// Whether it is there, and whether it may be asked.
    pub fn status(&self) -> (bool, bool) {
        let got = (self.ask)(&json!({ "do": "status" }));
        (got["installed"] == true, got["granted"] == true)
    }

    /// Asks the reader whether it may, if that isn't known, and waits for the answer.
    pub fn ready(&self) -> Answer<()> {
        match self.status() {
            (false, _) => return Err(Trouble::Away),
            (_, true) => return Ok(()),
            _ => {}
        }
        self.call(json!({ "do": "permission" }))?;
        for _ in 0..240 {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let got = (self.ask)(&json!({ "do": "status" }));
            if got["granted"] == true {
                return Ok(());
            }
            if got["asked"] == true {
                break;
            }
        }
        Err(Trouble::Permission)
    }

    pub fn decks(&self) -> Answer<Vec<Deck>> {
        let mut all: Vec<Deck> = self.rows("decks", &["deck_id", "deck_name"])?.into_iter().filter_map(|r| Some(Deck { id: r[0].parse().ok()?, name: r[1].clone() })).collect();
        all.sort_by_key(|d| d.name.to_lowercase());
        Ok(all)
    }

    pub fn kinds(&self) -> Answer<Vec<Kind>> {
        Ok(self.rows("models", &["_id", "name", "field_names"])?.into_iter().filter_map(|r| Some(Kind { id: r[0].parse().ok()?, name: r[1].clone(), fields: r[2].split('\x1f').map(str::to_owned).collect() })).collect())
    }

    fn ours(&self) -> Answer<Option<Kind>> {
        Ok(self.kinds()?.into_iter().find(|k| k.name == DECK))
    }

    fn notes(&self, decks: &[i64]) -> Answer<Vec<Row>> {
        if decks.is_empty() {
            return Ok(Vec::new());
        }
        let found = self.query("notes", &["_id", "mid", "flds", "tags"], Some(&within(decks)))?.unwrap_or_default();
        Ok(found.into_iter().filter_map(|r| Some(Row { id: r[0].parse().ok()?, kind: r[1].parse().ok()?, fields: r[2].split('\x1f').map(str::to_owned).collect(), tags: r[3].clone() })).collect())
    }

    /// The notes that have a mature card. None before AnkiDroid 2.24.
    fn mature(&self, decks: &[i64]) -> Answer<Option<HashSet<i64>>> {
        if decks.is_empty() {
            return Ok(Some(HashSet::new()));
        }
        match self.query("cards", &["note_id", "type", "interval"], Some(&format!("({}) prop:ivl>=21", within(decks)))) {
            Ok(found) => Ok(Some(found.unwrap_or_default().into_iter().filter(|r| r[1] == "2" && r[2].parse::<i64>().is_ok_and(|i| i >= 21)).filter_map(|r| r[0].parse().ok()).collect())),
            Err(Trouble::Other(e)) if e == "unsupported" => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn kept(&self) -> Kept {
        crate::library::load(self.file).ok().flatten().unwrap_or_default()
    }

    fn keep(&self, kept: &Kept) {
        if let Err(e) = crate::library::store(self.file, kept) {
            eprintln!("Anki: {e}");
        }
    }

    fn all<T>(&self, does: impl FnOnce(&BTreeMap<String, Entry>) -> T) -> T {
        does(crate::library::lock(self.words).all())
    }

    fn import(&self, plan: &Plan) {
        let mut words = crate::library::lock(self.words);
        for (word, lang, state, hint) in &plan.words {
            words.edit(word, lang, |e| {
                e.state = state.unwrap_or(e.state);
                if hint.is_some() {
                    e.hint = hint.clone();
                }
            });
        }
    }

    /// Reads Readest's deck and those of the profiles, and takes what is new there.
    pub fn pull(&self) -> Answer<(Went, Pulled)> {
        let decks = self.decks()?;
        let kinds = if self.profiles.profiles.iter().any(|p| !p.note_type.is_empty()) { self.kinds()? } else { Vec::new() };
        let layouts = layouts(self.profiles, &kinds, None);
        let own = family(&decks, DECK);
        let mut other: Vec<i64> = self.profiles.profiles.iter().filter(|p| !p.deck.is_empty()).flat_map(|p| family(&decks, &p.deck)).filter(|d| !own.contains(d)).collect();
        other.sort_unstable();
        other.dedup();
        let (notes, others) = (self.notes(&own)?, self.notes(&other)?);
        let mature = match (self.mature(&own)?, self.mature(&other)?) { (Some(a), Some(b)) => Some(&a | &b), _ => None };
        // The reader's own notes of a profile's kind only keep a word from being added again.
        let readers = |n: &Row| !is_ours(&n.tags) && layouts.contains_key(&n.kind);
        let known: Vec<Row> = notes.iter().chain(&others).filter(|n| readers(n)).map(|n| seen(n, &layouts)).collect();
        let mut rows: Vec<Row> = notes.into_iter().filter(|n| !readers(n)).chain(others.into_iter().filter(|n| is_ours(&n.tags))).collect();
        let lang = self.all(usual_lang);
        // Notes that don't say their language are of the word that is here.
        self.all(|all| {
            let rank = |e: &Entry| (e.deleted_at.is_some(), e.lang != lang, plain(&e.key) != e.key);
            let mut best: HashMap<String, &Entry> = HashMap::new();
            for e in all.values() {
                let at = best.entry(plain(&e.key)).or_insert(e);
                if rank(e) < rank(at) {
                    *at = e;
                }
            }
            for n in rows.iter_mut().filter(|n| lang_of(&n.tags).is_none()) {
                let own = best.get(&key(&headword(&seen(n, &layouts).fields))).map_or(&*lang, |e| &*e.lang);
                n.tags = format!("{} {LANG}{own}", n.tags.trim()).trim().to_owned();
            }
        });
        let notes: Vec<Row> = rows.iter().map(|n| seen(n, &layouts)).collect();
        let mut kept = self.kept();
        let plan = self.all(|all| plan(&notes, &mature.clone().unwrap_or_default(), all, &lang, &kept.matured));
        self.import(&plan);
        let cards = mature.is_some();
        if cards && kept.matured != plan.matured {
            kept.matured = plan.matured.clone();
            self.keep(&kept);
        }
        Ok((Went { added: plan.added, mastered: plan.mastered, skipped: plan.skipped, cards, ..Went::default() }, Pulled { notes, rows, known, kinds, lang }))
    }

    /// Whether Readest's kind of note is an older one, without a voice, and the reader wasn't asked about that.
    pub fn asks_for_audio(&self) -> Answer<bool> {
        Ok(!self.kept().no_audio && self.is_outdated()?)
    }

    fn is_outdated(&self) -> Answer<bool> {
        let Some(kind) = self.ours()? else { return Ok(false) };
        let answer = self.rows(&format!("models/{}/templates/0", kind.id), &["answer_format"])?.into_iter().next().and_then(|r| r.into_iter().next()).unwrap_or_default();
        Ok(FIELDS[2..].iter().any(|f| !kind.fields.iter().any(|k| k == f)) || !answer.contains(AUDIO) || !answer.contains(ENTRY))
    }

    pub fn no_audio(&self) {
        self.keep(&Kept { no_audio: true, ..self.kept() });
    }

    fn set_template(&self, id: i64, fields: &[String]) -> Answer<()> {
        let values = json!({ "question_format": format!("{{{{{}}}}}", fields[0]), "answer_format": format!("{{{{FrontSide}}}}<hr id=answer>{{{{{}}}}}{AUDIO}{ENTRY}", fields[1]) });
        self.update(&format!("models/{id}/templates/0"), values).map(drop)
    }

    fn own_kind(&self) -> Answer<Kind> {
        if let Some(kind) = self.ours()? {
            return Ok(kind);
        }
        let id = self.insert("models", json!({ "name": DECK, "field_names": FIELDS.join("\x1f"), "num_cards": 1, "sort_field_index": 0, "css": CSS }))?;
        let kind = Kind { id, name: DECK.into(), fields: FIELDS.map(str::to_owned).to_vec() };
        self.set_template(id, &kind.fields)?;
        Ok(kind)
    }

    /// Gives an older kind its new fields, and fills them on the notes there are.
    fn upgrade(&self, notes: &[Row]) -> Answer<usize> {
        let mut kind = self.own_kind()?;
        for field in &FIELDS[2..] {
            if !kind.fields.iter().any(|f| f == field) {
                self.insert(&format!("models/{}/fields", kind.id), json!({ "field_name": field }))?;
                kind.fields.push((*field).to_owned());
            }
        }
        let mut count = 0;
        for n in notes.iter().filter(|n| n.kind == kind.id) {
            let word = headword(&n.fields);
            let Some(row) = self.rows(&format!("notes/{}", n.id), &["flds"])?.into_iter().next() else { continue };
            if word.is_empty() {
                continue;
            }
            let now: Vec<&str> = row[0].split('\x1f').collect();
            let fields: Vec<String> = kind.fields.iter().enumerate().map(|(i, f)| match now.get(i).copied().unwrap_or_default() {
                "" if f == "Word" => escape(&word),
                "" if f == "Language" => voice(lang_of(&n.tags).unwrap_or_default()),
                was => was.to_owned(),
            }).collect();
            let fields = fields.join("\x1f");
            if fields != row[0] {
                count += self.update(&format!("notes/{}", n.id), json!({ "flds": fields }))?;
            }
        }
        // Last, for this says that it is done.
        self.set_template(kind.id, &kind.fields)?;
        Ok(count)
    }

    fn add(&self, deck: &str, kind: &Kind, notes: &[(Vec<String>, String)]) -> Answer<usize> {
        let id = match self.decks()?.into_iter().find(|d| d.name == deck) { Some(d) => d.id, None => self.insert("decks", json!({ "deck_name": deck }))? };
        let mut count = 0;
        let mut rest = notes;
        while !rest.is_empty() {
            // One go carries a megabyte at most.
            let mut size = 0;
            let some = rest.iter().take(200).take_while(|n| {
                size += n.0.iter().map(String::len).sum::<usize>();
                size <= 256 << 10
            }).count().max(1);
            let (now, later) = rest.split_at(some);
            let rows: Vec<Value> = now.iter().map(|(fields, tags)| json!({ "mid": kind.id, "flds": fields.join("\x1f"), "tags": tags })).collect();
            let added = self.call(json!({ "do": "bulk", "path": format!("notes?deckId={id}"), "rows": rows }))?["count"].as_u64().unwrap_or(0) as usize;
            if added < some {
                return Err(Trouble::Other(format!("AnkiDroid added {added} of {some} notes")));
            }
            count += added;
            rest = later;
        }
        Ok(count)
    }

    /// Takes what is new, adds what is being learned, and tells the notes how their words are marked.
    pub fn sync(&self, audio: bool, dictionary: Option<&dyn Dictionary>) -> Answer<Went> {
        let (mut went, pulled) = self.pull()?;
        if audio {
            went.voiced = self.upgrade(&pulled.notes)?;
        }
        let there: Vec<Row> = pulled.notes.iter().chain(&pulled.known).cloned().collect();
        // Those without a sentence came from there.
        let learning = |all: &BTreeMap<String, Entry>| missing(&all.values().filter(|e| e.is_here() && e.state == State::Learning && !e.occurrences.is_empty()).collect::<Vec<_>>(), &there).into_iter().cloned().collect::<Vec<Entry>>();
        let ours = self.ours()?;
        let kind_of = |p: &Profile| pulled.kinds.iter().find(|k| k.name == p.note_type).filter(|k| k.fields.iter().any(|f| p.fields.get(f).is_some_and(|s| s == "word")));
        let mut entries: HashMap<String, String> = HashMap::new();
        if let Some(dictionary) = dictionary {
            let takes = |e: &Entry| match self.profiles.of(e).filter(|p| !p.note_type.is_empty()) {
                Some(p) => kind_of(p).is_some_and(|k| k.fields.iter().any(|f| p.fields.get(f).is_some_and(|s| s == "entry"))),
                None => ours.as_ref().is_none_or(|k| k.fields.iter().any(|f| f == "Entry")),
            };
            let new: Vec<Entry> = self.all(&learning).into_iter().filter(takes).take(LOOKUPS).collect();
            let looked = new.len();
            for e in new {
                entries.insert(e.id, entry(dictionary, &e.word, &e.lang));
            }
            went.entered += entries.values().filter(|e| !e.is_empty()).count();
            went.entered += self.fill(&pulled, ours.as_ref(), dictionary, LOOKUPS - looked)?;
        }
        // Looking up takes a while: what is sent is what there is now.
        let mut sets: Vec<(String, Kind, Vec<(Vec<String>, String)>)> = Vec::new();
        for e in self.all(&learning) {
            let profile = self.profiles.of(&e);
            let entry = entries.get(&e.id).cloned().unwrap_or_default();
            let (word, front, back, mut tags) = card(&e);
            tags.push(format!("{LANG}{}", e.lang));
            tags.extend(mark(e.state).map(str::to_owned));
            tags.extend(profile.iter().flat_map(|p| p.tags.iter().cloned()));
            let mut once = HashSet::new();
            tags.retain(|t| once.insert(t.clone()));
            let deck = profile.map(|p| p.deck.clone()).filter(|d| !d.is_empty()).unwrap_or_else(|| self.deck_of(&e.lang));
            let (kind, fields) = match profile.filter(|p| !p.note_type.is_empty()) {
                Some(p) => {
                    let Some(kind) = kind_of(p) else {
                        went.waiting += 1;
                        continue;
                    };
                    (kind.clone(), kind.fields.iter().map(|f| filled(p.fields.get(f).map_or("", String::as_str), &e, &entry)).collect())
                }
                None => {
                    let kind = self.own_kind()?;
                    // Its first two are what they were, whatever the reader calls them now.
                    let own = [front, back, word, voice(&e.lang), entry];
                    let fields = kind.fields.iter().enumerate().map(|(i, f)| if i < 2 { own[i].clone() } else { FIELDS.iter().position(|n| n == f).filter(|n| *n > 1).map_or(String::new(), |n| own[n].clone()) }).collect();
                    (kind, fields)
                }
            };
            let note = (fields, tags.join(" "));
            match sets.iter_mut().find(|s| s.0 == deck && s.1.id == kind.id) { Some(s) => s.2.push(note), None => sets.push((deck, kind, vec![note])) }
        }
        for (deck, kind, notes) in sets {
            went.sent += self.add(&deck, &kind, &notes)?;
        }
        for (id, tags) in self.all(|all| tags_to_set(&pulled.notes, all, &pulled.lang)) {
            self.update(&format!("notes/{id}"), json!({ "tags": tags }))?;
        }
        Ok(went)
    }

    /// Entries for notes that have none, going on where the last time ended: words that aren't in the dictionary don't hold up
    /// the others.
    fn fill(&self, pulled: &Pulled, ours: Option<&Kind>, dictionary: &dyn Dictionary, most: usize) -> Answer<usize> {
        let layouts = layouts(self.profiles, &pulled.kinds, ours);
        let mut gaps: Vec<(&Row, usize)> = pulled.rows.iter().filter_map(|n| Some((n, layouts.get(&n.kind)?.entry?))).filter(|(n, at)| n.fields.get(*at).is_none_or(|f| f.trim().is_empty())).collect();
        gaps.sort_by_key(|g| g.0.id);
        let mut kept = self.kept();
        let from = gaps.iter().position(|g| g.0.id > kept.entry_after).unwrap_or(0);
        gaps.rotate_left(from);
        gaps.truncate(most);
        let mut count = 0;
        for (n, at) in &gaps {
            let word = headword(&seen(n, &layouts).fields);
            let html = if word.is_empty() { String::new() } else { entry(dictionary, &word, lang_of(&n.tags).unwrap_or(&pulled.lang)) };
            if html.is_empty() {
                continue;
            }
            let Some(row) = self.rows(&format!("notes/{}", n.id), &["flds"])?.into_iter().next() else { continue };
            let mut now: Vec<&str> = row[0].split('\x1f').collect();
            // An entry the reader wrote meanwhile stays.
            if now.get(*at).is_some_and(|f| f.is_empty()) {
                now[*at] = &html;
                count += self.update(&format!("notes/{}", n.id), json!({ "flds": now.join("\x1f") }))?;
            }
        }
        if let Some(last) = gaps.last() {
            kept.entry_after = last.0.id;
            self.keep(&kept);
        }
        Ok(count)
    }

    fn deck_of(&self, lang: &str) -> String {
        if lang == "und" { DECK.to_owned() } else { format!("{DECK}::{}", (self.name)(lang).split([';', ',']).next().unwrap_or(lang).trim()) }
    }

    /// The words of any deck.
    pub fn take_deck(&self, deck: i64, lang: &str) -> Answer<Went> {
        let decks = self.decks()?;
        let ids = decks.iter().find(|d| d.id == deck).map_or(vec![deck], |d| family(&decks, &d.name));
        let kinds = if self.profiles.profiles.iter().any(|p| !p.note_type.is_empty()) { self.kinds()? } else { Vec::new() };
        let layouts = layouts(self.profiles, &kinds, None);
        let rows: Vec<Row> = self.notes(&ids)?.iter().map(|n| seen(n, &layouts)).collect();
        let mature = self.mature(&ids)?;
        let plan = self.all(|all| plan(&rows, &mature.clone().unwrap_or_default(), all, lang, &HashSet::new()));
        self.import(&plan);
        Ok(Went { added: plan.added, mastered: plan.mastered, skipped: plan.skipped, cards: mature.is_some(), ..Went::default() })
    }
}

/// What was read there: the notes with their word and hint first, and as they are; those that only count as there.
pub struct Pulled {
    notes: Vec<Row>,
    rows: Vec<Row>,
    known: Vec<Row>,
    kinds: Vec<Kind>,
    lang: String,
}

fn within(decks: &[i64]) -> String {
    format!("did:{}", decks.iter().map(i64::to_string).collect::<Vec<_>>().join(","))
}

/// What a field of a profile's kind of note says of a word.
fn filled(source: &str, e: &Entry, entry: &str) -> String {
    let at = e.occurrences.first();
    let [word, sentence, hint, book, author] = vocabulary::parts(e);
    match source {
        "word" => word,
        "sentence" => sentence,
        "hint" => hint,
        "book" => book,
        "author" => author,
        "entry" => entry.to_owned(),
        "language" => e.lang.clone(),
        "audio" => Some(voice(&e.lang)).filter(|v| !v.is_empty()).map(|v| format!("[anki:tts lang={v}]{word}[/anki:tts]")).unwrap_or_default(),
        "link" => at.and_then(|o| Some((o.book_hash.as_ref()?, o.cfi.as_deref()))).map(|(hash, cfi)| {
            let place = cfi.filter(|c| !c.is_empty()).map(|c| format!("?cfi={}", crate::web::encoded(c))).unwrap_or_default();
            format!("<a href=\"{}\">{}</a>", escape(&format!("readest://book/{hash}{place}")), if book.is_empty() { "Readest" } else { &book })
        }).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The notes whose mark isn't their word's any more, with all their tags.
fn tags_to_set(notes: &[Row], all: &BTreeMap<String, Entry>, lang: &str) -> Vec<(i64, String)> {
    let index = by_card(all);
    let is_mark = |t: &str| [State::Learning, State::Mastered].iter().any(|s| mark(*s).is_some_and(|m| m.eq_ignore_ascii_case(t)));
    notes.iter().filter_map(|n| {
        let key = Some(key(&headword(&n.fields))).filter(|k| !k.is_empty())?;
        let e = index.get(&id(lang_of(&n.tags).unwrap_or(lang), &key)).filter(|e| e.deleted_at.is_none())?;
        let (marks, others): (Vec<&str>, Vec<&str>) = n.tags.split_whitespace().partition(|t| is_mark(t));
        let want = mark(e.state);
        let same = marks.len() == usize::from(want.is_some()) && marks.first().map(|m| m.to_lowercase()) == want.map(str::to_owned);
        (!same).then(|| (n.id, others.into_iter().chain(want).collect::<Vec<_>>().join(" ")))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vocabulary::Occurrence;

    /// Some of what AnkiDroid does.
    #[derive(Default)]
    struct Fake {
        decks: Vec<(i64, String)>,
        kinds: Vec<(i64, String, String, String)>,
        notes: Vec<(i64, i64, i64, String, String)>,
        mature: Vec<i64>,
    }

    impl Fake {
        fn ask(&mut self, q: &Value) -> Value {
            let path = q["path"].as_str().unwrap_or_default();
            let parts: Vec<&str> = path.split(['/', '?']).collect();
            let text = |k: &str| q["values"][k].as_str().unwrap_or_default().to_owned();
            let decks = |q: &Value| q["where"].as_str().unwrap_or_default().trim_start_matches('(').trim_start_matches("did:").split(')').next().unwrap().split(',').filter_map(|d| d.parse::<i64>().ok()).collect::<Vec<_>>();
            match (q["do"].as_str().unwrap(), &parts[..]) {
                ("status", _) => json!({ "installed": true, "granted": true }),
                ("query", ["decks"]) => json!({ "rows": self.decks.iter().map(|d| json!([d.0.to_string(), d.1])).collect::<Vec<_>>() }),
                ("query", ["models"]) => json!({ "rows": self.kinds.iter().map(|k| json!([k.0.to_string(), k.1, k.2])).collect::<Vec<_>>() }),
                ("query", ["models", id, "templates", _]) => json!({ "rows": [[self.kinds.iter().find(|k| k.0.to_string() == *id).unwrap().3]] }),
                ("query", ["notes"]) => json!({ "rows": self.notes.iter().filter(|n| decks(q).contains(&n.1)).map(|n| json!([n.0.to_string(), n.2.to_string(), n.3, n.4])).collect::<Vec<_>>() }),
                ("query", ["notes", id]) => json!({ "rows": self.notes.iter().filter(|n| n.0.to_string() == *id).map(|n| json!([n.3])).collect::<Vec<_>>() }),
                ("query", ["cards"]) => json!({ "rows": self.mature.iter().map(|m| json!([m.to_string(), "2", "30"])).collect::<Vec<_>>() }),
                ("insert", ["decks"]) => {
                    self.decks.push((self.decks.len() as i64 + 1, text("deck_name")));
                    json!({ "id": self.decks.len() })
                }
                ("insert", ["models"]) => {
                    self.kinds.push((50, text("name"), text("field_names"), String::new()));
                    json!({ "id": 50 })
                }
                ("update", ["models", ..]) => {
                    self.kinds.iter_mut().filter(|k| k.0 == 50).for_each(|k| k.3 = text("answer_format"));
                    json!({ "count": 1 })
                }
                ("update", ["notes", id]) => {
                    let n = self.notes.iter_mut().find(|n| n.0.to_string() == *id).unwrap();
                    if q["values"]["flds"].is_string() { n.3 = text("flds") } else { n.4 = text("tags") }
                    json!({ "count": 1 })
                }
                ("bulk", ["notes", deck]) => {
                    let deck = deck.strip_prefix("deckId=").unwrap().parse().unwrap();
                    for r in q["rows"].as_array().unwrap() {
                        self.notes.push((100 + self.notes.len() as i64, deck, r["mid"].as_i64().unwrap(), r["flds"].as_str().unwrap().into(), r["tags"].as_str().unwrap().into()));
                    }
                    json!({ "count": q["rows"].as_array().unwrap().len() })
                }
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn words_and_cards_are_in_step() {
        let dir = std::env::temp_dir().join(format!("readest-anki-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let words = Mutex::new(Words::at(dir.join("words.json")));
        let mut at = Occurrence::default();
        (at.sentence, at.book_hash, at.book_title, at.cfi, at.at) = ("Das Haus <ist> alt.".into(), Some("h".into()), Some("Ein Buch".into()), Some("epubcfi(/6/4!/4)".into()), 5);
        {
            let mut w = words.lock().unwrap();
            w.record("Haus", "de", at.clone());
            w.edit("Haus", "de", |e| e.state = State::Learning);
        }
        let fake = Mutex::new(Fake { decks: vec![(1, "Default".into()), (2, "Verbs".into())], kinds: vec![(7, "Mine".into(), "Wort\x1fSatz".into(), String::new())], notes: vec![(10, 2, 7, "<b>gehen</b><br>x\x1fto go".into(), String::new())], mature: vec![10] });
        let ask = |q: &Value| fake.lock().unwrap().ask(q);
        let name = |l: &str| if l == "de" { "German".to_owned() } else { l.to_owned() };
        let file = dir.join("anki.json");
        let mut profiles = Profiles::default();
        let state = |w: &str| words.lock().unwrap().state(w, "de");
        {
            let anki = Anki { ask: &ask, words: &words, profiles: &profiles, file: &file, name: &name };
            assert_eq!(anki.sync(false, None).unwrap(), Went { sent: 1, cards: true, ..Went::default() });
            let note = fake.lock().unwrap().notes[1].clone();
            assert_eq!(note.3.split('\x1f').skip(1).collect::<Vec<_>>(), ["<small>Ein Buch</small>", "Haus", "de_DE", ""]);
            assert!(note.3.contains("Das <b>Haus</b> &lt;ist&gt; alt.") && note.4 == "readest Ein_Buch readest::lang::de readest::learning");
            assert_eq!(fake.lock().unwrap().decks[2].1, "Readest Vocabulary::German");
            assert_eq!(anki.sync(false, None).unwrap().says(), "In sync with Anki");
            // It is mature there: here it is mastered, and the note says so. Lowered here since, it stays so.
            fake.lock().unwrap().mature.push(101);
            assert_eq!(anki.sync(false, None).unwrap().mastered, 1);
            assert!(state("Haus").0 == State::Mastered && fake.lock().unwrap().notes[1].4.ends_with("readest::mastered"));
            words.lock().unwrap().edit("Haus", "de", |e| e.state = State::Learning);
            assert_eq!((anki.sync(false, None).unwrap().mastered, state("Haus").0), (0, State::Learning));
            // Another deck of the reader's.
            assert_eq!((anki.take_deck(2, "de").unwrap().added, state("gehen")), (1, (State::Mastered, Some("to go".into()))));
            assert!(!anki.asks_for_audio().unwrap());
        }
        // Another word, on a card as the reader makes them.
        words.lock().unwrap().record("Baum", "de", at);
        words.lock().unwrap().edit("Baum", "de", |e| e.state = State::Learning);
        profiles.profiles.push(Profile { id: "p".into(), name: "Mine".into(), deck: "Verbs".into(), note_type: "Mine".into(), fields: [("Wort".to_owned(), "word".to_owned()), ("Satz".to_owned(), "link".to_owned())].into(), tags: vec!["own".into()] });
        profiles.languages.insert("de".into(), "p".into());
        let anki = Anki { ask: &ask, words: &words, profiles: &profiles, file: &file, name: &name };
        assert_eq!(anki.sync(false, None).unwrap().sent, 1);
        let note = fake.lock().unwrap().notes.last().unwrap().clone();
        assert_eq!((note.1, note.2, note.3.as_str()), (2, 7, "Baum\x1f<a href=\"readest://book/h?cfi=epubcfi(%2F6%2F4!%2F4)\">Ein Buch</a>"));
        assert_eq!(anki.sync(false, None).unwrap().sent, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_entry_is_made_plain() {
        assert_eq!(entry_html("<style>x{}</style><h1 class=a>Haus</h1><p>a <a href='x'>house</a><img src=y><script>1</script></p>"), "<p><b>Haus</b></p><p>a house</p>");
        assert_eq!(entry_html("<p> </p>"), "");
        assert!(entry_html(&"<p>word word</p>".repeat(2000)).len() < LONGEST + 40);
        assert_eq!(headword(&["{{c1::Haus::x}} &amp; more".into()]), "Haus");
    }
}
