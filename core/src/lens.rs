//! Word Lens: over a word that is hard for the reader, what it says in their own language (Readest's services/wordlens and
//! wordlensRuby.ts). The hints of a pair of languages are a file that is fetched once.

use crate::{
    dom::Dom,
    library::{Settings, lock},
    marked::{INERT, SKIP},
    vocabulary::key,
};
use blitz_dom::{Attribute, LocalName, Namespace, NodeId, QualName, ns};
use blitz_html::HtmlDocument;
use regex::Regex;
use serde::Deserialize;
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex},
};

pub const CLASS: &str = "wl-gloss";
pub const LEVELS: [&str; 6] = ["A1", "A2", "B1", "B2", "C1", "C2"];
const HOME: &str = "https://cdn.readest.com/wordlens";
/// So many hints a chapter has at most, and so many letters each.
const MOST: usize = 2000;
const LONG: usize = 24;

/// What a pair of languages has; how rare a word is, and its hint.
#[derive(Default, Deserialize)]
pub struct Pack {
    entries: HashMap<String, Entry>,
    /// The word that one is a form of.
    inflections: HashMap<String, String>,
}

#[derive(Deserialize)]
struct Entry {
    r: u64,
    g: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Offer {
    pub pair: String,
    pub source: String,
    pub target: String,
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
}

#[derive(Deserialize)]
struct Manifest {
    packs: Vec<Offer>,
}

/// The reader's own words: those that are learned always have a hint, their own or the pack's; those that are known never.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    pub learning: BTreeMap<String, Option<String>>,
    pub mastered: HashSet<String>,
}

#[derive(Default)]
struct Known {
    packs: HashMap<(String, String), Arc<Pack>>,
    marks: HashMap<String, Marks>,
}

static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);

/// `en` of `en-US`.
pub fn base(lang: &str) -> String {
    lang.split(['-', '_']).next().unwrap_or_default().to_lowercase()
}

/// Japanese, Korean and Thai have no spaces between words, and nothing here finds them.
pub fn reads(source: &str) -> bool {
    !source.is_empty() && !["ja", "ko", "th"].contains(&source)
}

/// What there is to be fetched: as the server says now, or else as it said last.
pub fn offers(root: &Path) -> Vec<Offer> {
    let file = root.join("wordlens").join("manifest.json");
    let read = |text: &[u8]| serde_json::from_slice::<Manifest>(text).ok().map(|m| m.packs);
    if let Some((text, packs)) = fetch(&format!("{HOME}/manifest.json")).ok().and_then(|t| read(&t).map(|p| (t, p))) {
        let _ = fs::create_dir_all(root.join("wordlens")).and_then(|()| fs::write(&file, text));
        return packs;
    }
    fs::read(file).ok().and_then(|t| read(&t)).unwrap_or_default()
}

fn fetch(url: &str) -> Result<Vec<u8>, String> {
    let mut answer = crate::web::agent(false).get(url).call().map_err(|e| e.to_string())?;
    answer.body_mut().with_config().limit(64 << 20).read_to_vec().map_err(|e| e.to_string())
}

fn paths(root: &Path, offer: &Offer) -> Option<(PathBuf, PathBuf)> {
    let plain = offer.file.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)) && !offer.file.starts_with('.');
    let dir = root.join("wordlens");
    plain.then(|| (dir.join(&offer.file), dir.join(format!("{}.sha", offer.file))))
}

pub fn is_here(root: &Path, offer: &Offer) -> bool {
    paths(root, offer).is_some_and(|(file, sha)| file.is_file() && fs::read_to_string(sha).is_ok_and(|s| s == offer.sha256))
}

pub fn download(root: &Path, offer: &Offer) -> Result<(), String> {
    let (file, sha) = paths(root, offer).ok_or("A strange name")?;
    let data = fetch(&format!("{HOME}/{}?v={}", offer.file, offer.sha256.get(..8).unwrap_or_default()))?;
    if data.len() as u64 != offer.bytes || serde_json::from_slice::<Pack>(&data).is_err() {
        return Err("The Word Lens data is damaged".into());
    }
    let keep = || fs::create_dir_all(root.join("wordlens")).and_then(|()| fs::write(file, data)).and_then(|()| fs::write(sha, &offer.sha256));
    keep().map_err(|e| e.to_string())
}

pub fn delete(root: &Path, offer: &Offer) {
    for file in paths(root, offer).into_iter().flat_map(|p| [p.0, p.1]) {
        let _ = fs::remove_file(file);
    }
    lock(&KNOWN).packs.remove(&(offer.source.clone(), offer.target.clone()));
}

/// Reads one that is here, for chapters to have hints from then on.
pub fn load(root: &Path, offer: &Offer) -> Result<(), String> {
    let pair = (offer.source.clone(), offer.target.clone());
    if lock(&KNOWN).packs.contains_key(&pair) {
        return Ok(());
    }
    let (file, _) = paths(root, offer).ok_or("A strange name")?;
    let read: Pack = serde_json::from_slice(&fs::read(file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    lock(&KNOWN).packs.insert(pair, Arc::new(read.lowered()));
    Ok(())
}

/// Takes in the reader's words of a language; whether that changes something.
pub fn mark(source: &str, marks: Marks) -> bool {
    lock(&KNOWN).marks.insert(source.into(), marks.clone()).unwrap_or_default() != marks
}

impl Pack {
    fn lowered(self) -> Self {
        let low = |s: String| if s.chars().any(char::is_uppercase) { s.to_lowercase() } else { s };
        Self { entries: self.entries.into_iter().map(|(k, v)| (low(k), v)).collect(), inflections: self.inflections.into_iter().map(|(k, v)| (low(k), low(v))).collect() }
    }

    fn look_up(&self, word: &str) -> Option<&Entry> {
        self.entries.get(word).or_else(|| self.entries.get(self.inflections.get(word)?))
    }

    fn lemma(&self, word: &str) -> Option<String> {
        self.inflections.get(word).cloned().or_else(|| self.entries.contains_key(word).then(|| word.to_owned()))
    }

    /// How rare a word is, or the one it plainly comes from: who knows `lazy` knows `lazily`.
    fn rank(&self, word: &str, entry: &Entry) -> u64 {
        let bases = plain_forms(word);
        let known = bases.iter().filter_map(|b| self.look_up(b).filter(|e| share_meaning(&entry.g, &e.g) || mentions(&entry.g, b)));
        known.map(|e| e.r).chain([entry.r]).min().unwrap_or(entry.r)
    }
}

/// From so rare on a word has a hint. Chinese words are ranked by their HSK level.
fn cutoff(source: &str, level: f32) -> u64 {
    let level = (level.round().clamp(1.0, 6.0)) as usize - 1;
    if source == "zh" { [6000, 9000, 12000, 15000, 18000, 24000][level] } else { [1000, 2000, 4000, 8000, 14000, 24000][level] }
}

fn capped(text: &str) -> String {
    if text.chars().count() <= LONG { text.to_owned() } else { text.chars().take(LONG - 1).collect::<String>().trim_end().to_owned() + "…" }
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Of the first two senses the first word each. One in the same language is whole already.
fn clean(gloss: &str, same: bool) -> String {
    static KIND: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(?:[a-zA-Z]{1,6}\.\s*)+").unwrap());
    static ASIDE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[[^\]]*\]").unwrap());
    static COUNTED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bCL:.*$").unwrap());
    if same {
        return capped(&one_line(gloss));
    }
    let mut senses: Vec<String> = Vec::new();
    for sense in gloss.split([';', '；', '/']) {
        let sense = KIND.replace(sense, "");
        let sense = one_line(&COUNTED.replace(&ASIDE.replace_all(&sense, ""), ""));
        let first = sense.split([',', '，', '、']).next().unwrap_or_default().trim().to_owned();
        if !first.is_empty() && !senses.contains(&first) {
            senses.push(first);
        }
    }
    senses.truncate(2);
    capped(&senses.join("；"))
}

/// What an English word may be made from: too many of them, as only those count that there are and that mean the same.
fn plain_forms(word: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let n = word.len();
    let mut add = |s: String| if s.len() >= 2 && s != word && !out.contains(&s) { out.push(s) };
    let cut = |end: &str, least: usize| word.strip_suffix(end).filter(|_| n >= least);
    if let Some(w) = cut("ily", 5) { add(format!("{w}y")); }
    if let Some(w) = cut("ly", 4) { add(w.into()); add(format!("{w}e")); }
    if let Some(w) = cut("ful", 5) {
        add(w.into());
        let mut less = w.chars();
        less.next_back();
        add(format!("{}y", less.as_str()));
    }
    if let Some(w) = cut("wards", 6) { add(format!("{w}ward")); add(w.into()); } else if let Some(w) = cut("ward", 5) { add(w.into()); }
    if let Some(w) = cut("ness", 5) {
        add(w.into());
        let mut less = w.chars();
        less.next_back();
        add(format!("{}y", less.as_str()));
    }
    if let Some(w) = cut("less", 5) { add(w.into()); }
    if let Some(w) = cut("able", 6).or(cut("ible", 6)) { add(w.into()); add(format!("{w}e")); }
    for stem in [word.to_owned()].into_iter().chain(out.clone()) {
        for before in ["un", "in", "im", "ir", "il"] {
            if let Some(rest) = stem.strip_prefix(before).filter(|r| r.len() >= 3 && *r != word && !out.iter().any(|o| o == r)) {
                out.push(rest.to_owned());
            }
        }
    }
    out
}

fn mentions(gloss: &str, word: &str) -> bool {
    word.len() >= 3 && gloss.to_lowercase().split(|c: char| !(c.is_alphanumeric() || c == '_')).any(|w| w == word)
}

fn share_meaning(a: &str, b: &str) -> bool {
    static HAN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Han}").unwrap());
    let particle = |c: char| "的地得了着之吗呢啊".contains(c);
    let han: Vec<&str> = HAN.find_iter(a).map(|m| m.as_str()).filter(|c| !c.contains(particle)).collect();
    if !han.is_empty() {
        return han.iter().any(|c| b.contains(c));
    }
    let words = |s: &str| s.to_lowercase().split(|c: char| !c.is_ascii_lowercase()).filter(|w| w.len() >= 3).map(str::to_owned).collect::<HashSet<_>>();
    !words(a).is_disjoint(&words(b))
}

/// A word in the text, from here to there.
type Token = (usize, usize);

fn tokens(text: &str, source: &str, pack: &Pack) -> Vec<Token> {
    static WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{L}[\p{L}\p{M}’'\u00AD-]*").unwrap());
    let words = WORD.find_iter(text).map(|m| (m.start(), m.end()));
    if source != "zh" {
        return words.collect();
    }
    // ponytail: the longest word there is each time; Readest asks jieba, which weighs whole sentences.
    let mut out = Vec::new();
    for (from, to) in words {
        let ends: Vec<usize> = text[from..to].char_indices().map(|(i, _)| from + i).chain([to]).collect();
        let mut i = 0;
        while i + 1 < ends.len() {
            let long = (1..=8.min(ends.len() - 1 - i)).rev().find(|&l| pack.entries.contains_key(&text[ends[i]..ends[i + l]])).unwrap_or(1);
            out.push((ends[i], ends[i + long]));
            i += long;
        }
    }
    out
}

/// Which words have a hint. `whole` says whether something can be drawn as one.
fn plan(text: &str, source: &str, level: f32, pack: &Pack, same: bool, marks: &Marks, whole: impl Fn(usize, usize) -> bool) -> Vec<(usize, usize, String)> {
    let all = tokens(text, source, pack);
    // By their plain forms, too: who learns `running` learns `run`.
    let (mut learning, mut mastered) = (marks.learning.clone(), marks.mastered.clone());
    for (word, hint) in &marks.learning {
        if let Some(lemma) = pack.lemma(word) {
            learning.entry(lemma).or_insert_with(|| hint.clone());
        }
    }
    mastered.extend(marks.mastered.iter().filter_map(|w| pack.lemma(w)));
    let taught = |hint: &Option<String>, entry: Option<&Entry>| match hint.as_deref().map(one_line).filter(|h| !h.is_empty()) {
        Some(own) => capped(&own),
        None => entry.map(|e| clean(&e.g, same)).unwrap_or_default(),
    };
    let mut phrases: Vec<(usize, usize, String)> = Vec::new();
    for (phrase, hint) in &learning {
        if phrase.split_whitespace().nth(1).is_none() {
            continue;
        }
        let gloss = taught(hint, pack.look_up(phrase));
        if gloss.is_empty() {
            continue;
        }
        let words: Vec<String> = phrase.split_whitespace().map(|w| {
            w.chars().filter(|&c| c != '\u{ad}').map(|c| regex::escape(&c.to_string())).collect::<Vec<_>>().join("\u{ad}?").replace('\'', "['’‘]")
        }).collect();
        let Ok(found) = Regex::new(&format!("(?i){}", words.join(r"\s+"))) else { continue };
        for m in found.find_iter(text) {
            let begins = source == "zh" || all.iter().any(|t| t.0 == m.start());
            let ends = source == "zh" || all.iter().any(|t| t.1 == m.end() || text[t.0..t.1].trim_end_matches(['’', '\'', '-', '\u{ad}']).len() + t.0 == m.end());
            if begins && ends && whole(m.start(), m.end()) {
                phrases.push((m.start(), m.end(), gloss.clone()));
            }
        }
    }
    phrases.sort_by_key(|p| (p.0, std::cmp::Reverse(p.1)));
    let mut last = 0;
    phrases.retain(|p| p.0 >= last && { last = p.1; true });
    let (least, mut out, mut next) = (cutoff(source, level), Vec::new(), 0);
    for (from, to) in all {
        while phrases.get(next).is_some_and(|p| p.1 <= from) {
            next += 1;
        }
        if phrases.get(next).is_some_and(|p| p.0 < to) || !whole(from, to) {
            continue;
        }
        // Keep the original offsets for ruby and CFIs, even in books with discretionary breaks.
        let mut low = text[from..to].to_lowercase();
        low.retain(|c| c != '\u{ad}');
        let entry = pack.look_up(&low);
        let personal = if learning.is_empty() && mastered.is_empty() {
            None
        } else {
            let original = &text[from..to];
            let names = [original.contains('\u{ad}').then(|| key(original)), Some(key(&low)), pack.lemma(&low)];
            let mut names = names.iter().flatten().filter(|n| !n.is_empty());
            if names.clone().any(|n| mastered.contains(n)) {
                continue;
            }
            names.find_map(|name| learning.get(name).map(|hint| taught(hint, entry.or_else(|| pack.look_up(name)))))
        };
        let gloss = if let Some(own) = personal {
            own
        } else if let Some(e) = entry.filter(|e| e.r >= least && (source != "en" || pack.rank(&low, e) >= least)) {
            clean(&e.g, same)
        } else {
            continue;
        };
        if !gloss.is_empty() {
            out.push((from, to, gloss));
        }
    }
    out.extend(phrases);
    out.sort_by_key(|o| o.0);
    out.truncate(MOST);
    out
}

/// The hints' language as it is written there, where that isn't the pack's way: Taiwan's words, Hong Kong's, or only the signs.
fn way(hint: &str) -> Option<&'static str> {
    let low = hint.to_lowercase();
    let mut tags = low.split(['-', '_']);
    (tags.next() == Some("zh")).then_some(())?;
    match tags.clone().next_back()? {
        "tw" => Some("s2twp"),
        "hk" | "mo" => Some("s2hk"),
        _ => tags.any(|t| t == "hant").then_some("s2t"),
    }
}

/// Puts the hints into a chapter of a book in this language. They take no part in places in it.
pub fn hint(doc: &mut HtmlDocument, s: &Settings, lang: &str) {
    let (source, target) = (base(lang), base(&s.word_lens_hint_lang));
    if !s.word_lens_enabled || !reads(&source) || target.is_empty() {
        return;
    }
    let (pack, marks) = {
        let known = lock(&KNOWN);
        (known.packs.get(&(source.clone(), target.clone())).cloned().unwrap_or_default(), known.marks.get(&source).cloned().unwrap_or_default())
    };
    if pack.entries.is_empty() && marks.learning.is_empty() {
        return;
    }
    let texts: Vec<(NodeId, String)> = {
        let dom = Dom(doc);
        let left_out = |n: NodeId| dom.is(n, &["rt", "rp", "ruby", "script", "style", "head", "math", "svg"]) || dom.has(n, "class", &[crate::bilingual::TARGET]);
        dom.texts(dom.0.root_element().id).into_iter().filter(|(n, t)| !t.is_empty() && !dom.up(*n).any(left_out)).map(|(n, t)| (n, t.to_owned())).collect()
    };
    let (mut all, mut starts) = (String::new(), Vec::new());
    for (_, text) in &texts {
        starts.push(all.len());
        all += text;
    }
    let of = |at: usize| starts.partition_point(|&s| s <= at).saturating_sub(1);
    let hints = plan(&all, &source, s.word_lens_level, &pack, source == target, &marks, |a, b| of(a) == of(b - 1));
    let name = |n: &str| QualName::new(None, ns!(html), LocalName::from(n));
    let plain = |n: &str, v: &str| Attribute { name: QualName::new(None, Namespace::default(), LocalName::from(n)), value: v.into() };
    let mut next = hints.iter().peekable();
    for ((node, text), start) in texts.iter().zip(&starts) {
        let (mut new, mut at) = (Vec::new(), 0);
        let mut change = doc.mutate();
        while let Some((from, to, gloss)) = next.next_if(|h| h.0 < start + text.len()) {
            let (from, to) = (from - start, to - start);
            if from > at {
                new.push(change.create_text_node(&text[at..from]));
            }
            let ruby = change.create_element(name("ruby"), vec![plain("class", CLASS), plain(SKIP, "")]);
            let word = change.create_text_node(&text[from..to]);
            let over = change.create_element(name("rt"), vec![plain(INERT, "")]);
            let says = change.create_text_node(&way(&s.word_lens_hint_lang).map_or_else(|| gloss.clone(), |w| crate::chinese::convert(gloss, w)));
            change.append_children(over, &[says]);
            change.append_children(ruby, &[word, over]);
            new.push(ruby);
            at = to;
        }
        if new.is_empty() {
            continue;
        }
        if at < text.len() {
            new.push(change.create_text_node(&text[at..]));
        }
        change.replace_node_with(*node, &new);
    }
}

/// How large and in what color they are.
pub fn sheet(s: &Settings) -> String {
    if !s.word_lens_enabled {
        return String::new();
    }
    let size = s.size_of_hints();
    let color = if s.word_lens_gloss_color.is_empty() { "color: color-mix(in srgb, currentColor 70%, transparent) !important;".to_owned() } else { format!("color: {} !important;", s.word_lens_gloss_color) };
    format!("rt[{INERT}] {{ font-size: {size}em !important; line-height: 1.1 !important; vertical-align: {}em !important; font-weight: normal; {color} }}\n", 0.95 / size)
}

impl Settings {
    pub fn size_of_hints(&self) -> f32 {
        if (0.2..=1.0).contains(&self.word_lens_gloss_font_size) { self.word_lens_gloss_font_size } else { 0.5 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cfi::{self, Place};

    fn pack() -> Pack {
        serde_json::from_str(r#"{"entries": {
            "obscure": {"r": 9000, "g": "a. 模糊的, 晦涩的; 不出名的; 暗"}, "lazy": {"r": 900, "g": "a. 懒惰的"}, "lazily": {"r": 20000, "g": "ad. 懒惰地"},
            "hardly": {"r": 5000, "g": "几乎不"}, "hard": {"r": 100, "g": "硬的"}, "run": {"r": 50, "g": "跑"}}, "inflections": {"running": "run"}}"#).unwrap()
    }

    #[test]
    fn hard_words_have_hints() {
        assert_eq!(clean("vt. 阻止, 监禁, 拘留；隔离, 拘留, 滞留; 第三", false), "阻止；隔离");
        let marks = Marks { learning: [("running".to_owned(), Some("to  move fast".to_owned())), ("the lazy".to_owned(), Some("they".to_owned()))].into(), mastered: ["hardly".to_owned()].into() };
        let text = "Obscure, he lazily hardly runs; run the lazy way.";
        let found = |marks: &Marks| plan(text, "en", 3.0, &pack(), false, marks, |_, _| true).into_iter().map(|(a, b, g)| (text[a..b].to_owned(), g)).collect::<Vec<_>>();
        let own = |all: &[(&str, &str)]| all.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect::<Vec<_>>();
        assert_eq!(found(&Marks::default()), own(&[("Obscure", "模糊的；不出名的"), ("hardly", "几乎不")]));
        assert_eq!(found(&marks), own(&[("Obscure", "模糊的；不出名的"), ("run", "to move fast"), ("the lazy", "they")]));
    }

    #[test]
    fn discretionary_breaks_keep_the_original_word_and_phrase_ranges() {
        let text = "So ob\u{ad}scure, the la\u{ad}zy dog is run\u{ad}ning.";
        let marks = Marks { learning: [("the lazy".into(), Some("phrase".into())), ("run".into(), Some("fast".into()))].into(), ..Marks::default() };
        let hints = |m: &Marks| plan(text, "en", 3.0, &pack(), false, m, |_, _| true).into_iter()
            .map(|(a, b, g)| (&text[a..b], g)).collect::<Vec<_>>();
        assert_eq!(hints(&marks), [("ob\u{ad}scure", "模糊的；不出名的".to_owned()), ("the la\u{ad}zy", "phrase".to_owned()), ("run\u{ad}ning", "fast".to_owned())]);
        for spelling in ["obscure", "ob\u{ad}scure"] {
            assert!(hints(&Marks { mastered: [spelling.to_owned()].into(), ..Marks::default() }).is_empty());
        }
    }

    #[test]
    fn places_stay_what_they_are() {
        let page = "<html><head><title>obscure</title></head><body><p>So obscure <i>a</i> tale</p></body></html>";
        let mut doc = HtmlDocument::from_html(page, Default::default());
        let last = |doc: &HtmlDocument| {
            let node = Dom(doc).texts(doc.root_element().id).into_iter().rfind(|t| t.1.contains("tale")).unwrap().0;
            cfi::point(doc, "/6/2", Place { node, offset: 2 }).unwrap()
        };
        let before = last(&doc);
        lock(&KNOWN).packs.insert(("xx".into(), "zh".into()), Arc::new(pack()));
        let s = Settings { word_lens_enabled: true, word_lens_level: 1.0, word_lens_hint_lang: "zh-CN".into(), ..Default::default() };
        hint(&mut doc, &s, "xx");
        let dom = Dom(&doc);
        let over = doc.query_selector("p ruby rt").unwrap().unwrap();
        assert_eq!((dom.text(over).as_str(), dom.text(doc.query_selector("p").unwrap().unwrap()).as_str()), ("模糊的；不出名的", "So obscure a tale"));
        assert_eq!(last(&doc), before);
        // And one in the word itself is found again.
        let word = dom.texts(doc.root_element().id).into_iter().rfind(|t| t.1 == "obscure").unwrap().0;
        let at = cfi::point(&doc, "/6/2", Place { node: word, offset: 3 }).unwrap();
        assert_eq!((at.as_str(), cfi::find(&doc, &at).map(|p| p.0)), ("epubcfi(/6/2!/4/2/1:6)", Some(Place { node: word, offset: 3 })));
    }
}
