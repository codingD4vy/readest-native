//! Translation, by the service Readest has for its readers.

/// The languages Readest itself speaks, then others that texts are translated to and from.
pub const LANGS: [(&str, &str); 48] = [
    ("en", "English"),
    ("fr", "Français"),
    ("de", "Deutsch"),
    ("nl", "Nederlands"),
    ("it", "Italiano"),
    ("ja", "日本語"),
    ("ko", "한국어"),
    ("es", "Español"),
    ("pt", "Português"),
    ("pt-BR", "Português (Brasil)"),
    ("ru", "Русский"),
    ("he", "עברית"),
    ("ar", "العربية"),
    ("fa", "فارسی"),
    ("el", "Ελληνικά"),
    ("uk", "Українська"),
    ("pl", "Polski"),
    ("sl", "Slovenščina"),
    ("tr", "Türkçe"),
    ("hi", "हिन्दी"),
    ("id", "Indonesia"),
    ("vi", "Tiếng Việt"),
    ("th", "ภาษาไทย"),
    ("ms", "Melayu"),
    ("bo", "བོད་སྐད་"),
    ("bn", "বাংলা"),
    ("ta", "தமிழ்"),
    ("si", "සිංහල"),
    ("zh-CN", "简体中文"),
    ("zh-TW", "正體中文"),
    ("ro", "Română"),
    ("hu", "Magyar"),
    ("uz", "Oʻzbek"),
    ("ka", "ქართული"),
    ("nb", "Bokmål"),
    ("sv", "Svenska"),
    ("fi", "Suomi"),
    ("da", "Dansk"),
    ("cs", "Čeština"),
    ("km", "ខ្មែរ"),
    ("ro", "Română"),
    ("bg", "Български"),
    ("hr", "Hrvatski"),
    ("lt", "Lietuvių"),
    ("sl", "Slovenščina"),
    ("sk", "Slovenčina"),
    ("fa", "فارسی"),
    ("ur", "اردو"),
];
/// So many of them are Readest's own.
pub const OWN: usize = 34;

/// As DeepL has them: `EN`, `ZH-Hant`.
pub fn deepl(lang: &str) -> String {
    let base = lang.split(['-', '_']).next().unwrap_or_default().to_uppercase();
    if base != "ZH" {
        return base;
    }
    let old = ["TW", "HK", "MO", "HANT"].iter().any(|t| lang.to_uppercase().ends_with(t));
    if old { "ZH-Hant".into() } else { "ZH-Hans".into() }
}

/// The service writes `&#39;` for an apostrophe.
pub fn plain(text: &str) -> String {
    let named = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&nbsp;", "\u{a0}")];
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out += &rest[..at];
        rest = &rest[at..];
        let number = rest.strip_prefix("&#").and_then(|r| r.split_once(';')).filter(|(n, _)| n.len() < 8).and_then(|(n, after)| {
            let code = n.strip_prefix(['x', 'X']).map_or_else(|| n.parse().ok(), |h| u32::from_str_radix(h, 16).ok())?;
            Some((char::from_u32(code)?, after))
        });
        if let Some((c, after)) = number {
            out.push(c);
            rest = after;
        } else if let Some((name, to)) = named.iter().find(|n| rest.starts_with(n.0)) {
            out += to;
            rest = &rest[name.len()..];
        } else {
            out.push('&');
            rest = rest.strip_prefix("&amp;").unwrap_or(&rest[1..]);
        }
    }
    out + rest
}

/// The language a book in these is translated to, if it can be: not one that says no language, nor to its own (Readest's
/// isTranslationAvailable). `chosen` is empty for the reader's own, `book` for the book's.
pub fn target(chosen: &str, book: &[String], own: &str) -> Option<String> {
    let base = |lang: &str| crate::speech::text::tidy(lang).map(|l| l.split('-').next().unwrap_or_default().to_owned());
    let to = if chosen.is_empty() { own } else { chosen };
    let from = base(book.first()?).filter(|l| l != "und")?;
    (chosen != "book" && base(to).is_some_and(|to| to != from)).then(|| to.to_owned())
}

/// What is asked for a heading that would be misread alone (its preprocess.ts).
pub fn given(text: &str) -> &str {
    match text {
        "Cover" => "The Cover",
        "Dedication" => "Dedication Page",
        "Acknowledgements" => "The Acknowledgements",
        text => text,
    }
}

/// A translation with its signs and spaces as that language sets them (its polish.ts).
pub fn polished(text: &str, lang: &str) -> String {
    let change = |text: String, rules: &[(&str, &str)]| rules.iter().fold(text, |text, (what, to)| regex::Regex::new(what).expect("a pattern").replace_all(&text, *to).into_owned());
    let text = change(text.to_owned(), &[(r"\s+", " "), (r"\s+([.,!?;:])", "$1")]).trim().to_owned();
    match lang.split('-').next().unwrap_or_default().to_lowercase().as_str() {
        "zh" => change(text, &[("--", "\u{2e3a}"), (r"\s+([。、！？])", "$1"), (r"([。、！？])\s+", "$1")]),
        "es" => change(text, &[(r"\?([A-ZÁÉÍÓÚÑÜ])", "? $1"), (r"!([A-ZÁÉÍÓÚÑÜ])", "! $1")]),
        "fr" => change(text, &[(r"\s+([!?:;])", " $1"), (r"([!?:;])\s+", "$1 ")]),
        "ja" => change(text, &[(r"\s+([。、！？])", "$1"), (r"([。、！？])\s+", "$1")]),
        _ => text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn books_are_translated_to_another_language_only() {
        let book = |lang: &str| vec![lang.to_owned()];
        assert_eq!(target("", &book("en-US"), "de"), Some("de".into()));
        assert_eq!(target("fr", &book("en"), "en"), Some("fr".into()));
        for (chosen, of) in [("", "de"), ("en", "eng"), ("book", "en"), ("fr", "und")] {
            assert_eq!(target(chosen, &book(of), "de"), None, "{chosen} {of}");
        }
        assert_eq!(target("fr", &[], "de"), None);
        assert_eq!(polished(" Qué ?No  sé . ", "es"), "Qué? No sé.");
        assert_eq!(polished("他说 。 好", "zh-CN"), "他说。好");
    }

    #[test]
    fn as_the_service_has_them() {
        assert_eq!(["en-US", "zh-TW", "zh-CN", "AUTO"].map(deepl), ["EN", "ZH-Hant", "ZH-Hans", "AUTO"]);
        assert_eq!(plain("c&#39;est &lt;b&gt; &amp;lt; R&D &#x2014;"), "c'est <b> &lt; R&D \u{2014}");
    }
}
