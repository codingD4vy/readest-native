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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_the_service_has_them() {
        assert_eq!(["en-US", "zh-TW", "zh-CN", "AUTO"].map(deepl), ["EN", "ZH-Hant", "ZH-Hans", "AUTO"]);
        assert_eq!(plain("c&#39;est &lt;b&gt; &amp;lt; R&D &#x2014;"), "c'est <b> &lt; R&D \u{2014}");
    }
}
