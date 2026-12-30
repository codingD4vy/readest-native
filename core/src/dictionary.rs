//! Looks words up as Readest does: in Wiktionary and Wikipedia, and in dictionaries of the reader's
//! own. What is found is HTML, for a `Sheet`.

mod body;
pub mod context;
mod dict;
pub mod hint;
mod lemma;
mod mdict;
mod online;
mod bgl;
mod slob;
mod stardict;
mod yomitan;

use crate::{Result, sheet::{Files, Sheet}};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path, sync::Arc};
use unicode_normalization::UnicodeNormalization;

pub const WIKTIONARY: &str = "builtin:wiktionary";
pub const WIKIPEDIA: &str = "builtin:wikipedia";
/// Readest's AI, on what is meant in the passage. Only for who has an account.
pub const CONTEXT: &str = "builtin:context";
pub const XRAY: &str = "builtin:xray";
/// The phone's own dictionaries, or the Mac's: words are handed to them.
pub const SYSTEM: &str = "builtin:system";

/// Pages on the web to look a word up on: id, name, address.
pub const WEB: [(&str, &str, &str); 4] = [
    ("web:builtin:google", "Google", "https://www.google.com/search?q=define:%WORD%&hl=en"),
    ("web:builtin:urban", "Urban Dictionary", "https://www.urbandictionary.com/define.php?term=%WORD%"),
    ("web:builtin:merriam-webster", "Merriam-Webster", "https://www.merriam-webster.com/dictionary/%WORD%"),
    ("web:builtin:goodreads", "Goodreads", "https://www.goodreads.com/search?q=%WORD%"),
];

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WebSearch {
    pub id: String,
    pub name: String,
    pub url_template: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<u64>,
}

/// Readest's `dictionarySettings`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Dictionaries {
    pub provider_order: Vec<String>,
    pub provider_enabled: BTreeMap<String, bool>,
    pub web_searches: Vec<WebSearch>,
    pub font_scale: f32,
    /// The AI that is asked: `readest-cloud`, or a service of the reader's own.
    pub context_translator_id: Option<String>,
    /// `custom`, for the reader's own instructions, or one of the prompts for translation.
    pub context_prompt_id: Option<String>,
    pub context_system_prompt: Option<String>,
    pub context_max_output_tokens: Option<u64>,
    /// Who reads a book into its X-Ray; and whether the others take over where that fails.
    pub xray_translator_id: Option<String>,
    pub xray_fallback: bool,
    pub xray_max_output_tokens: Option<u64>,
    pub xray_auto_update: bool,
    /// The names it knows are underlined in the book.
    pub xray_inline: bool,
    /// Every word that is looked up is kept, with its sentence.
    pub save_lookups_to_vocabulary: bool,
    pub auto_play_pronunciation: bool,
    /// Whose entry is on the cards for Anki.
    pub anki_entry_provider_id: Option<String>,
}

impl Default for Dictionaries {
    fn default() -> Self {
        let own = [(WIKTIONARY, true), (WIKIPEDIA, true), (CONTEXT, false), (XRAY, false), (SYSTEM, false)].map(|p| (p.0.to_owned(), p.1));
        let web = WEB.map(|w| (w.0.to_owned(), false));
        Self {
            provider_order: own.iter().chain(&web).map(|p| p.0.clone()).collect(),
            provider_enabled: own.into_iter().chain(web).collect(),
            web_searches: Vec::new(),
            font_scale: 1.0,
            context_translator_id: None,
            context_prompt_id: None,
            context_system_prompt: None,
            context_max_output_tokens: None,
            xray_translator_id: None,
            xray_fallback: false,
            xray_max_output_tokens: None,
            xray_auto_update: false,
            xray_inline: false,
            save_lookups_to_vocabulary: true,
            auto_play_pronunciation: false,
            anki_entry_provider_id: None,
        }
    }
}

impl Dictionaries {
    pub fn is_on(&self, id: &str) -> bool {
        self.provider_enabled.get(id).copied().unwrap_or(id != CONTEXT && id != XRAY && id != SYSTEM)
    }

    /// A page to look words up on: its name and address.
    pub fn web(&self, id: &str) -> Option<(String, String)> {
        let built_in = WEB.iter().find(|w| w.0 == id).map(|w| (w.1.to_owned(), w.2.to_owned()));
        built_in.or_else(|| self.web_searches.iter().find(|w| w.id == id && w.deleted_at.is_none()).map(|w| (w.name.clone(), w.url_template.clone())))
    }
}

/// Files of the reader's, of which one dictionary is made.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Imported {
    pub id: String,
    /// `stardict`, `mdict`, `dict`, `slob`, `bgl` or `yomitan`.
    pub kind: String,
    pub name: String,
    pub bundle_dir: String,
    /// By what they are: `ifo`, `idx`, `dict`, `syn`; `mdx`, `mdd`, `css`; `index`. Of some there are several.
    pub files: BTreeMap<String, serde_json::Value>,
    pub added_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unsupported: bool,
    /// The same as its id, if other devices know it by that.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub content_id: String,
    /// Its files are still in the cloud.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub unavailable: bool,
    #[serde(flatten)]
    pub rest: serde_json::Map<String, serde_json::Value>,
}

/// The address to look a word up at.
pub fn address(template: &str, word: &str) -> String {
    let word = crate::web::encoded(word);
    template.replace("%25WORD%25", &word).replace("%25word%25", &word).replace("%WORD%", &word).replace("%word%", &word)
}

impl Imported {
    fn file(&self, what: &str) -> Option<String> {
        self.files.get(what)?.as_str().map(str::to_owned)
    }

    fn all(&self, what: &str) -> Vec<String> {
        match self.files.get(what) {
            Some(serde_json::Value::Array(all)) => all.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
            Some(serde_json::Value::String(one)) => vec![one.clone()],
            _ => Vec::new(),
        }
    }
}

/// What a dictionary has to say.
pub struct Entry {
    pub html: String,
    /// Whose it is, to be written under it.
    pub source: String,
    pub files: Files,
}

impl Entry {
    /// Something that went wrong.
    pub fn says(why: &str) -> Self {
        Self { html: format!("<p class=\"text-sm\" style=\"color:#ef4444\">{}</p>", crate::sheet::escape(why)), source: "Readest Cloud".into(), files: no_files() }
    }
}

/// How an entry is to look.
#[derive(Clone, PartialEq)]
pub struct Look {
    pub width: f32,
    pub scale: f32,
    pub dark: bool,
    /// As `#rrggbb`: of the text and of links.
    pub text: String,
    pub primary: String,
    /// The reader's size for all entries.
    pub size: f32,
}

impl Entry {
    pub fn sheet(&self, look: &Look, fonts: &blitz_dom::FontContext) -> Sheet {
        crate::sheet::sheet(&look.styled(&self.html), look.width, look.scale, look.dark, fonts, self.files.clone())
    }
}

impl Look {
    /// A page of the reader's own, which has no files.
    pub fn page(&self, html: &str, fonts: &blitz_dom::FontContext) -> Sheet {
        crate::sheet::sheet(&self.styled(html), self.width, self.scale, self.dark, fonts, no_files())
    }

    /// As Tailwind has these, which Readest gives its entries.
    fn styled(&self, html: &str) -> String {
        let look = self;
        let css = format!(
            "body{{margin:0;font:{}px/1.5 Inter,sans-serif;color:{};overflow-wrap:anywhere}}
            h1{{font-size:1.125em;font-weight:700;margin:0;line-height:1.55}} h2{{font-size:1em;font-weight:600;margin:1em 0 0}} h3{{font-size:.875em;font-weight:600;margin:.75em 0 0}}
            p,ul,ol,dl,dd,pre{{margin:0}} ul,ol{{padding-inline-start:2em}} ul{{list-style:disc}} ol{{list-style:decimal}} dd{{padding-inline-start:1em}} pre{{white-space:pre-wrap;font-family:inherit}}
            a{{color:{};text-decoration:underline}} img{{max-width:100%}} .block{{display:block}}
            .text-sm{{font-size:.875em;line-height:1.43}} .faint{{opacity:.75;font-style:italic}} .mt-2{{margin-top:.5rem}} .mt-3{{margin-top:.75rem}} .p-2{{padding:.5rem}} .px-2{{padding:0 .5rem}}",
            16.0 * look.size(), look.text, look.primary,
        );
        format!("<style>{css}</style>{html}")
    }

    fn size(&self) -> f32 {
        if self.size > 0.0 { self.size } else { 1.0 }
    }
}

/// A dictionary that is open. What it looks up may take a while.
pub trait Dictionary: Send + Sync {
    /// None when it doesn't have the word.
    fn look_up(&self, word: &str, lang: &str) -> Result<Option<Entry>>;

    /// A bounded window around a headword in an ordered index, without loading definitions.
    fn nearby(&self, _word: &str, _span: usize) -> Vec<String> {
        Vec::new()
    }
}

/// Offer a few similar spellings, keeping the first capitalization seen.
pub fn closest(word: &str, near: impl IntoIterator<Item = String>) -> Vec<String> {
    let fold = |s: &str| s.nfc().collect::<String>().to_lowercase();
    let wanted: Vec<char> = fold(word).chars().collect();
    if wanted.is_empty() || wanted.len() > 64 {
        return Vec::new();
    }
    let limit = (wanted.len() / 3).max(1);
    let mut seen = std::collections::HashSet::new();
    let mut found = Vec::new();
    for headword in near {
        if headword.len() > 4 * (wanted.len() + limit) {
            continue;
        }
        let key = fold(&headword);
        let n = key.chars().count();
        if n.abs_diff(wanted.len()) > limit || !seen.insert(key.clone()) {
            continue;
        }
        // Levenshtein distance, retaining only the previous row.
        let mut row: Vec<_> = (0..=wanted.len()).collect();
        for (i, c) in key.chars().enumerate() {
            let mut diagonal = std::mem::replace(&mut row[0], i + 1);
            for (j, &other) in wanted.iter().enumerate() {
                let cost = (diagonal + usize::from(c != other)).min(row[j].min(row[j + 1]) + 1);
                diagonal = std::mem::replace(&mut row[j + 1], cost);
            }
        }
        let distance = row[wanted.len()];
        if (1..=limit).contains(&distance) {
            found.push((distance, n, headword));
        }
    }
    found.sort_by_key(|w| (w.0, w.1));
    found.into_iter().take(8).map(|w| w.2).collect()
}

fn no_files() -> Files {
    Arc::new(|_| None)
}

/// Opens one of those built in, or of the reader's, whose files are in `root`.
pub fn open(id: &str, own: &[Imported], root: &Path) -> Result<Box<dyn Dictionary>> {
    match id {
        WIKTIONARY => return Ok(Box::new(online::Wiktionary)),
        WIKIPEDIA => return Ok(Box::new(online::Wikipedia)),
        _ => {}
    }
    let it = own.iter().find(|d| d.id == id).ok_or("No such dictionary")?;
    let dir = root.join(&it.bundle_dir);
    Ok(match it.kind.as_str() {
        "stardict" => Box::new(stardict::StarDict::open(it, &dir)?),
        "mdict" => Box::new(mdict::Mdict::open(it, &dir)?),
        "dict" => Box::new(dict::Dict::open(it, &dir)?),
        "slob" => Box::new(slob::Slob::open(it, &dir)?),
        "bgl" => Box::new(bgl::Bgl::open(it, &dir)?),
        "yomitan" => Box::new(yomitan::Yomitan::open(it, &dir)?),
        kind => return Err(format!("{kind} dictionaries aren't supported yet")),
    })
}

/// The word, and other forms of it that a dictionary may have, in the order to try them in.
pub fn candidates(word: &str, lang: &str) -> Vec<String> {
    let word = word.replace('\u{ad}', "");
    let word = word.trim();
    if word.is_empty() {
        return Vec::new();
    }
    // Try "etc." itself first, but "Running" and "run" before the variants of "Running,".
    let mut out = vec![word.to_owned()];
    let mut add = |spelling: &str| {
        let mut push = |s: String| if !out.contains(&s) { out.push(s) };
        let lower = spelling.to_lowercase();
        let mut rest = lower.chars();
        let first: String = spelling.chars().take(1).flat_map(char::to_uppercase).collect();
        rest.next();
        let variants = [spelling.to_owned(), lower.clone(), first + rest.as_str(), spelling.to_uppercase()];
        variants.iter().for_each(|v| push(v.clone()));
        variants.iter().for_each(|v| push(v.nfc().collect()));
        variants.iter().for_each(|v| push(v.nfd().collect()));
        if lang.is_empty() || lang.starts_with("en") {
            for lemma in lemma::english(&lower.nfc().collect::<String>()) {
                push(lemma.clone());
                push(lemma.nfd().collect());
            }
        }
    };
    let plain = crate::vocabulary::without_edges(word);
    for spelling in [plain.as_ref(), word] {
        if spelling.is_empty() {
            continue;
        }
        add(spelling);
        // Without the marks on Latin letters.
        let mut folded = String::new();
        for c in spelling.nfd() {
            let mark = unicode_normalization::char::is_combining_mark(c);
            if !(mark && folded.chars().last().is_some_and(|l| l.is_ascii_alphabetic())) {
                folded.push(c);
            }
        }
        let folded: String = folded.nfc().collect();
        if folded != spelling.nfc().collect::<String>() {
            add(&folded);
        }
        if spelling == word {
            break;
        }
    }
    out
}

/// Makes dictionaries of files, copied into folders of their own in `root`. Gives them, and the files that are of none.
pub fn import(files: &[std::path::PathBuf], root: &Path) -> Result<(Vec<Imported>, Vec<String>)> {
    let name = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    // `word.dict.dz` and `word.idx` are both of `word`.
    let parts = |p: &Path| {
        let name = name(p);
        let lower = name.to_lowercase();
        let end = ["dict.dz", "dict", "ifo", "idx.gz", "idx", "syn", "index", "mdx", "mdd", "css", "slob", "bgl", "zip"].into_iter().find(|e| lower.ends_with(&format!(".{e}")))?;
        Some((name[..name.len() - end.len() - 1].to_owned(), end))
    };
    let (mut made, mut used) = (Vec::new(), Vec::new());
    for file in files {
        let Some((stem, end)) = parts(file) else { continue };
        let of = |ends: &[&str]| files.iter().find(|f| parts(f).is_some_and(|(s, e)| s == stem && ends.contains(&e) && f.parent() == file.parent()));
        let text = |s: &Path| serde_json::Value::from(name(s));
        let mut bundle: BTreeMap<String, serde_json::Value> = BTreeMap::new();
        let mut own = vec![file.clone()];
        let kind = match end {
            "ifo" => {
                let (Some(idx), Some(dict)) = (of(&["idx"]), of(&["dict.dz", "dict"])) else { continue };
                own.extend([idx.clone(), dict.clone()]);
                bundle.extend([("ifo".into(), text(file)), ("idx".into(), text(idx)), ("dict".into(), text(dict))]);
                if let Some(syn) = of(&["syn"]) {
                    own.push(syn.clone());
                    bundle.insert("syn".into(), text(syn));
                }
                "stardict"
            }
            "mdx" => {
                // More of it is in `word.1.mdd`, and a style sheet has any name.
                let mdd: Vec<_> = files.iter().filter(|f| parts(f).is_some_and(|(s, e)| e == "mdd" && (s == stem || s.strip_prefix(&*stem).is_some_and(|n| n.starts_with('.'))))).cloned().collect();
                let alone = files.iter().filter(|f| parts(f).is_some_and(|p| p.1 == "mdx")).count() == 1;
                let css: Vec<_> = files.iter().filter(|f| parts(f).is_some_and(|(s, e)| e == "css" && (alone || s == stem))).cloned().collect();
                bundle.insert("mdx".into(), text(file));
                for (what, some) in [("mdd", mdd), ("css", css)] {
                    if !some.is_empty() {
                        bundle.insert(what.into(), some.iter().map(|f| text(f)).collect::<Vec<_>>().into());
                        own.extend(some);
                    }
                }
                "mdict"
            }
            "index" => {
                let Some(dict) = of(&["dict.dz", "dict"]) else { continue };
                own.push(dict.clone());
                bundle.extend([("index".into(), text(file)), ("dict".into(), text(dict))]);
                "dict"
            }
            "slob" | "bgl" | "zip" => {
                bundle.insert(end.into(), text(file));
                if end == "zip" { "yomitan" } else { end }
            }
            _ => continue,
        };
        let id = uuid::Uuid::new_v4().simple().to_string()[..12].to_owned();
        let mut it = Imported { id: format!("{kind}:{id}"), kind: kind.into(), name: stem, bundle_dir: id, files: bundle, added_at: crate::library::now(), ..Default::default() };
        let dir = root.join(&it.bundle_dir);
        let copied = fs::create_dir_all(&dir).and_then(|()| own.iter().try_for_each(|f| fs::copy(f, dir.join(name(f))).map(drop))).map_err(|e| e.to_string());
        let named = copied.and_then(|()| match kind {
            "stardict" => stardict::StarDict::open(&it, &dir).map(|d| d.name),
            "mdict" => mdict::Mdict::open(&it, &dir).map(|d| d.name),
            "slob" => slob::Slob::open(&it, &dir).map(|d| d.name),
            "bgl" => bgl::Bgl::open(&it, &dir).map(|d| d.name),
            "yomitan" => yomitan::Yomitan::open(&it, &dir).map(|d| d.name),
            _ => dict::Dict::open(&it, &dir).map(|d| d.name),
        });
        match named {
            Ok(n) if !n.trim().is_empty() => it.name = n.trim().to_owned(),
            Ok(_) => {}
            Err(e) => {
                let _ = fs::remove_dir_all(&dir);
                return Err(format!("{}: {e}", it.name));
            }
        }
        let mut names: Vec<String> = own.iter().map(|f| name(f)).collect();
        let main = if kind == "dict" { &own[1] } else { &own[0] };
        it.id = crate::shared::content_id(main, &mut names).map_err(|e| e.to_string())?;
        it.content_id = it.id.clone();
        used.extend(own);
        made.push(it);
    }
    let left = files.iter().filter(|f| !used.contains(f)).map(|f| name(f)).collect();
    Ok((made, left))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suggestions_rank_nearby_spellings_without_repeating_a_word() {
        let near = |word: &str, list: &[&str]| closest(word, list.iter().map(|s| s.to_string()));
        assert_eq!(near("dispersive", &["dispensary", "dispersion", "disperse", "displace"]), ["disperse", "dispersion"]);
        assert_eq!(near("cafe", &["café", "CAFÉ", "cafe", "cab"]), ["café"]);
        assert_eq!(near("lookup", &["looker", "look-up"])[0], "look-up");
        assert!(near(&"passage ".repeat(100), &["passage"]).is_empty());
    }

    #[test]
    fn selected_spelling_then_the_word_without_surrounding_punctuation() {
        let all = candidates("  “Run\u{ad}ning,” ", "en");
        assert_eq!(&all[..2], ["“Running,”", "Running"]);
        assert!(all.contains(&"run".to_owned()));
        assert_eq!(&candidates("—peut-être…", "fr")[..2], ["—peut-être…", "peut-être"]);
        assert_eq!(&candidates("「図書館」。", "ja")[..2], ["「図書館」。", "図書館"]);
        assert_eq!(candidates("etc.", "fr"), ["etc.", "etc", "Etc", "ETC", "Etc.", "ETC."]);
        assert_eq!(candidates("…", "en"), ["…"]);
        assert!(candidates(" \u{ad}", "en").is_empty());
    }

    #[test]
    fn other_forms_of_a_word() {
        let all = candidates(" Running ", "en");
        assert_eq!(all[..3], ["Running", "running", "RUNNING"]);
        assert!(all.contains(&"run".into()) && !all.contains(&"".into()));
        assert!(candidates("mice", "en").contains(&"mouse".into()));
        assert!(candidates("cities", "").contains(&"city".into()) && !candidates("cities", "de").contains(&"city".into()));
        let cafe = candidates("cafés", "fr");
        assert!(cafe.iter().position(|c| c == "cafés") < cafe.iter().position(|c| c == "cafes"));
        assert!(candidates("  ", "en").is_empty());
    }
}
