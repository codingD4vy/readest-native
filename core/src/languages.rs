//! What the app says in other languages than English: Readest's own translations, as `data/languages/make.py` takes them.
//! Texts are looked up as they stand in the code, so nothing there has to ask for it.

use crate::library::lock;
use std::{collections::HashMap, io::Read, sync::{LazyLock, Mutex}};

/// As Readest lists them, each in its own words.
pub const NAMES: [(&str, &str); 34] = [
    ("en", "English"), ("fr", "Français"), ("de", "Deutsch"), ("nl", "Nederlands"), ("it", "Italiano"), ("ja", "日本語"), ("ko", "한국어"), ("es", "Español"), ("pt", "Português"),
    ("pt-BR", "Português (Brasil)"), ("ru", "Русский"), ("he", "עברית"), ("ar", "العربية"), ("fa", "فارسی"), ("el", "Ελληνικά"), ("uk", "Українська"), ("pl", "Polski"), ("sl", "Slovenščina"),
    ("tr", "Türkçe"), ("hi", "हिन्दी"), ("id", "Indonesia"), ("vi", "Tiếng Việt"), ("th", "ภาษาไทย"), ("ms", "Melayu"), ("bo", "བོད་སྐད་"), ("bn", "বাংলা"), ("ta", "தமிழ்"), ("si", "සිංහල"),
    ("zh-CN", "简体中文"), ("zh-TW", "正體中文"), ("ro", "Română"), ("hu", "Magyar"), ("uz", "Oʻzbek"), ("ka", "ქართული"),
];

macro_rules! files {
    ($($code:literal)*) => { const FILES: &[(&str, &[u8])] = &[$(($code, include_bytes!(concat!("../data/languages/", $code, ".json.gz")))),*]; };
}
files! { "ar" "bn" "bo" "de" "el" "es" "fa" "fr" "he" "hi" "hu" "id" "it" "ja" "ka" "ko" "ms" "nl" "pl" "pt" "pt-BR" "ro" "ru" "si" "sl" "sv" "ta" "th" "tr" "uk" "uz" "vi" "zh-CN" "zh-TW" }

/// Which of them a system's language is read in, as `de_AT.UTF-8` or `zh-Hant-HK`: Readest's fallbacks (i18n.ts).
pub fn nearest(said: &str) -> &'static str {
    let said = said.split(['.', '@']).next().unwrap_or("").replace('_', "-").to_lowercase();
    let known = |code: &str| FILES.iter().map(|f| f.0).find(|c| c.eq_ignore_ascii_case(code));
    let base = said.split('-').next().unwrap_or("");
    known(&said).or_else(|| match base {
        "zh" if ["hant", "tw", "hk", "mo"].iter().any(|p| said.split('-').any(|s| s == *p)) => Some("zh-TW"),
        "zh" => Some("zh-CN"),
        "kk" | "ky" | "tk" | "ug" | "tt" => Some("ru"),
        _ => known(base),
    }).unwrap_or("en")
}

/// A text around what is put into it: how it begins, and each thing with what comes after it.
struct Form {
    begins: &'static str,
    holes: Vec<(&'static str, &'static str)>,
}

impl Form {
    /// None for one that says too little to be told from any other text, as "As {{alias}}".
    fn new(text: &'static str) -> Option<Self> {
        let mut parts = text.split("{{");
        let begins = parts.next()?;
        let holes: Vec<_> = parts.filter_map(|p| p.split_once("}}")).collect();
        let letters = begins.chars().chain(holes.iter().flat_map(|h| h.1.chars())).filter(|c| c.is_alphabetic()).count();
        (!holes.is_empty() && (letters >= 6 || letters > 0 && holes.iter().all(|h| number(h.0)))).then_some(Self { begins, holes })
    }

    /// What stands in each hole of a text that was made from this one.
    fn fits<'a>(&self, text: &'a str) -> Option<Vec<(&'static str, &'a str)>> {
        let mut left = text.strip_prefix(self.begins)?;
        let mut out = Vec::new();
        for (i, (name, after)) in self.holes.iter().enumerate() {
            let value = if i + 1 == self.holes.len() {
                left.strip_suffix(after)?
            } else {
                let at = left.find(after).filter(|_| !after.is_empty())?;
                let value = &left[..at];
                left = &left[at + after.len()..];
                value
            };
            if value.is_empty() || number(name) && !value.chars().all(|c| c.is_ascii_digit() || ",.".contains(c)) {
                return None;
            }
            out.push((*name, value));
        }
        Some(out)
    }
}

/// Whether what has this name is a number.
fn number(name: &str) -> bool {
    ["count", "number", "n", "total", "hours", "minutes", "seconds", "days", "page", "first", "last", "done", "percent", "percentage", "year", "matched", "current"].contains(&name)
}

/// A language, and all that is said in it.
pub struct Words {
    code: &'static str,
    plain: HashMap<&'static str, &'static str>,
    /// With what goes for each number, or `other` alone.
    forms: Vec<(Form, HashMap<&'static str, &'static str>)>,
}

/// None in English, which the texts are in.
pub fn words(code: &str) -> Option<&'static Words> {
    static MADE: LazyLock<Mutex<HashMap<&'static str, &'static Words>>> = LazyLock::new(Mutex::default);
    let (code, packed) = *FILES.iter().find(|f| f.0 == code)?;
    Some(*lock(&MADE).entry(code).or_insert_with(|| {
        let mut all = String::new();
        flate2::read::GzDecoder::new(packed).read_to_string(&mut all).expect("it is packed whole");
        let (all, counted): (HashMap<String, String>, Vec<(Vec<String>, HashMap<String, String>)>) = serde_json::from_str(&all).expect("it is made well");
        // Kept as long as the app runs.
        let keep = |all: HashMap<String, String>| -> HashMap<&'static str, &'static str> { all.into_iter().map(|(k, v)| (&*k.leak(), &*v.leak())).collect() };
        let (with, plain): (HashMap<_, _>, HashMap<_, _>) = keep(all).into_iter().partition(|(k, _)| k.contains("{{"));
        let mut forms: Vec<_> = with.into_iter().filter_map(|(k, v)| Some((Form::new(k)?, HashMap::from([("other", v)])))).collect();
        for (said, by) in counted {
            let by = keep(by);
            forms.extend(said.into_iter().filter_map(|s| Some((Form::new(s.leak())?, by.clone()))));
        }
        // The one that says the most comes first.
        forms.sort_by_key(|(f, _)| std::cmp::Reverse((f.begins.len() + f.holes.iter().map(|h| h.1.len()).sum::<usize>(), f.begins)));
        Box::leak(Box::new(Words { code, plain, forms }))
    }))
}

impl Words {
    /// A text that is the same each time.
    pub fn plain(&self, text: &str) -> Option<&'static str> {
        self.plain.get(text).copied()
    }

    /// Any of them, also with numbers and names in it. None for what isn't the app's.
    pub fn say(&self, text: &str) -> Option<String> {
        if let Some(said) = self.plain(text) {
            return Some(said.to_owned());
        }
        self.forms.iter().find_map(|(form, by)| {
            let values = form.fits(text)?;
            let count = values.iter().find(|v| v.0 == "count" || by.len() > 1 && number(v.0)).and_then(|v| v.1.replace([',', '.'], "").parse().ok());
            let said = count.and_then(|n| by.get(plural(self.code, n))).or_else(|| by.get("other"))?;
            Some(values.into_iter().fold((*said).to_owned(), |said, (name, value)| {
                let value = if number(name) { value.to_owned() } else { self.say(value).unwrap_or_else(|| value.to_owned()) };
                said.replace(&format!("{{{{{name}}}}}"), &value)
            }))
        })
    }
}

/// Which form goes with a number: CLDR's rules for whole ones.
fn plural(code: &str, n: u64) -> &'static str {
    let (ten, hundred) = (n % 10, n % 100);
    let few = (2..=4).contains(&ten) && !(12..=14).contains(&hundred);
    match code {
        "ar" => match (n, hundred) { (0, _) => "zero", (1, _) => "one", (2, _) => "two", (_, 3..=10) => "few", (_, 11..) => "many", _ => "other" },
        "he" => match n { 1 => "one", 2 => "two", _ => "other" },
        "ru" | "uk" => if ten == 1 && hundred != 11 { "one" } else if few { "few" } else { "many" },
        "pl" => if n == 1 { "one" } else if few { "few" } else { "many" },
        "sl" => match hundred { 1 => "one", 2 => "two", 3 | 4 => "few", _ => "other" },
        "ro" => if n == 1 { "one" } else if n == 0 || (1..=19).contains(&hundred) { "few" } else { "other" },
        "fr" | "es" | "it" | "pt" | "pt-BR" if n > 0 && n % 1_000_000 == 0 => "many",
        "fr" | "pt" | "pt-BR" | "hi" | "bn" | "fa" | "si" if n == 0 => "one",
        _ => if n == 1 { "one" } else { "other" },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_says_what_the_app_does() {
        for (code, _) in NAMES.iter().filter(|n| n.0 != "en") {
            let words = words(code).unwrap_or_else(|| panic!("{code}"));
            for text in ["Cancel", "Settings", "Font", "Delete"] {
                assert!(words.plain(text).is_some() || words.say(text).is_none(), "{code} {text}");
            }
            assert!(words.plain("Cancel").is_some(), "{code}");
            assert!(words.say("3 books").is_some_and(|s| s.contains('3')), "{code}");
        }
        assert!(words("en").is_none());
    }

    #[test]
    fn numbers_and_names_are_put_in() {
        let (de, ru) = (words("de").unwrap(), words("ru").unwrap());
        assert_eq!((de.say("1 book").as_deref(), de.say("12 books").as_deref()), (Some("1 Buch"), Some("12 Bücher")));
        let of = |n: u32| ru.say(&format!("{n} books")).unwrap();
        assert!(of(1) != of(2).replace('2', "1") && of(2).replace('2', "") != of(5).replace('5', "") && of(21).replace("21", "") == of(1).replace('1', ""));
        // A title isn't a text of the app's because it has two of its letters.
        for title in ["The Lord of the Rings", "As You Like It", "Alice in Wonderland", "p. s."] {
            assert_eq!(de.say(title), None, "{title}");
        }
    }

    #[test]
    fn a_system_gets_the_nearest() {
        for (said, code) in [("de_AT.UTF-8", "de"), ("en-US", "en"), ("zh-Hant-HK", "zh-TW"), ("zh_CN", "zh-CN"), ("pt-br", "pt-BR"), ("pt-PT", "pt"), ("kk-KZ", "ru"), ("C.UTF-8", "en"), ("da", "en"), ("", "en")] {
            assert_eq!(nearest(said), code, "{said}");
        }
    }
}
