//! Wiktionary and Wikipedia, in the language of the book.

use super::{Dictionary, Entry, no_files};
use crate::{Result, dom::Dom, sheet::escape};
use blitz_dom::DocumentConfig;
use blitz_html::HtmlDocument;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use serde_json::Value;
use std::{sync::{Arc, LazyLock}, time::Duration};

static AGENT: LazyLock<ureq::Agent> = LazyLock::new(|| {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .user_agent(format!("Readest-Native/{} (https://github.com/codingD4vy/readest-native)", env!("CARGO_PKG_VERSION")))
        .timeout_global(Some(Duration::from_secs(20)))
        .build()
        .into()
});

const PLAIN: AsciiSet = NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');

/// As it goes into an address.
pub fn encoded(word: &str) -> String {
    utf8_percent_encode(word, &PLAIN).to_string()
}

fn get(url: &str) -> Result<Option<Vec<u8>>> {
    let mut answer = AGENT.get(url).call().map_err(|e| e.to_string())?;
    match answer.status().as_u16() {
        200..300 => answer.body_mut().with_config().limit(16 << 20).read_to_vec().map(Some).map_err(|e| e.to_string()),
        404 => Ok(None),
        status => Err(format!("HTTP {status}")),
    }
}

fn json(url: &str) -> Result<Option<Value>> {
    get(url)?.map(|b| serde_json::from_slice(&b).map_err(|e| e.to_string())).transpose()
}

/// What a language calls itself.
const NAMES: [(&str, &str); 44] = [
    ("ar", "العربية"), ("bg", "български"), ("ca", "català"), ("cs", "čeština"), ("da", "dansk"), ("de", "Deutsch"), ("el", "Ελληνικά"), ("eo", "Esperanto"), ("es", "español"),
    ("et", "eesti"), ("eu", "euskara"), ("fa", "فارسی"), ("fi", "suomi"), ("fr", "français"), ("ga", "Gaeilge"), ("gl", "galego"), ("he", "עברית"), ("hi", "हिन्दी"), ("hr", "hrvatski"),
    ("hu", "magyar"), ("hy", "հայերեն"), ("id", "Indonesia"), ("is", "íslenska"), ("it", "italiano"), ("ja", "日本語"), ("ka", "ქართული"), ("ko", "한국어"), ("la", "Latina"), ("lt", "lietuvių"),
    ("lv", "latviešu"), ("nb", "norsk bokmål"), ("nl", "Nederlands"), ("pl", "polski"), ("pt", "português"), ("ro", "română"), ("ru", "русский"), ("sk", "slovenčina"), ("sl", "slovenščina"),
    ("sr", "српски"), ("sv", "svenska"), ("tr", "Türkçe"), ("uk", "українська"), ("vi", "Tiếng Việt"), ("th", "ไทย"),
];

fn base(lang: &str) -> String {
    lang.split(['-', '_']).next().unwrap_or_default().to_lowercase()
}

pub struct Wikipedia;

impl Dictionary for Wikipedia {
    fn look_up(&self, word: &str, lang: &str) -> Result<Option<Entry>> {
        let lang = Some(base(lang)).filter(|l| (2..=3).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_lowercase())).unwrap_or_else(|| "en".into());
        let Some(found) = json(&format!("https://{lang}.wikipedia.org/api/rest_v1/page/summary/{}", encoded(word)))? else { return Ok(None) };
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let picture = found["thumbnail"]["source"].as_str().filter(|s| s.starts_with("https://upload.wikimedia.org/")).and_then(|s| get(s).ok()?);
        let behind = if picture.is_some() { "background-image:linear-gradient(rgba(0,0,0,.4),rgba(0,0,0,.4)),url(picture);" } else { "" };
        let title = found["titles"]["display"].as_str().map_or_else(|| escape(word), str::to_owned);
        let about = found["description"].as_str().map(|d| format!("<p>{}</p>", escape(d))).unwrap_or_default();
        let page = found["content_urls"]["desktop"]["page"].as_str().map_or_else(|| format!("https://{lang}.wikipedia.org/wiki/{}", encoded(word)), str::to_owned);
        let dir = if found["dir"] == "rtl" { "rtl" } else { "ltr" };
        Ok(Some(Entry {
            html: format!(
                "<hgroup style=\"color:white;background-color:rgba(0,0,0,.4);background-size:cover;background-position:center;{behind}border-radius:6px;padding:12px;margin-bottom:12px;min-height:76px\"><h1>{title}</h1>{about}</hgroup><div class='p-2 text-sm' dir='{dir}'>{}</div><p class='mt-3 px-2 text-sm'><a href=\"{}\">Read on Wikipedia →</a></p>",
                text(&found["extract_html"]), escape(&page)
            ),
            source: "Wikipedia (CC BY-SA)".into(),
            files: Arc::new(move |name| picture.clone().filter(|_| name == "picture")),
        }))
    }
}

pub struct Wiktionary;

impl Dictionary for Wiktionary {
    fn look_up(&self, word: &str, lang: &str) -> Result<Option<Entry>> {
        let short = base(lang);
        // ponytail: Chinese words get the English Wiktionary's entry; Readest makes one with pinyin of its source.
        let own = NAMES.iter().find(|n| n.0 == short && short != "zh");
        if let Some(found) = own.and_then(|&(lang, name)| native(word, lang, name).ok()?) {
            return Ok(Some(found));
        }
        english(word, lang)
    }
}

fn entry(html: String) -> Entry {
    Entry { html, source: "Wiktionary (CC BY-SA)".into(), files: no_files() }
}

fn english(word: &str, lang: &str) -> Result<Option<Entry>> {
    let Some(found) = json(&format!("https://en.wiktionary.org/api/rest_v1/page/definition/{}", encoded(word)))? else { return Ok(None) };
    let group = if lang.is_empty() { found.as_object().and_then(|o| o.values().next()) } else { found.get(lang).or_else(|| found.get(base(lang))).or_else(|| found.get("en")) };
    let Some(group) = group.and_then(Value::as_array).filter(|g| !g.is_empty()) else { return Ok(None) };
    // Signs that are of all languages come after the words of this one.
    let (signs, words): (Vec<_>, Vec<_>) = group.iter().partition(|r| r["language"] == "Translingual");
    let all: Vec<&Value> = words.into_iter().chain(signs).collect();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let mut html = format!("<h1>{}</h1><p class='text-sm faint'>{}</p>", escape(word), escape(&text(&all[0]["language"])));
    for part in all {
        html += &format!("<h2>{}</h2><ol>", escape(&text(&part["partOfSpeech"])));
        for d in part["definitions"].as_array().into_iter().flatten().filter(|d| !text(&d["definition"]).is_empty()) {
            html += &format!("<li>{}", text(&d["definition"]));
            if let Some(examples) = d["examples"].as_array() {
                html += "<ul class='text-sm faint'>";
                html.extend(examples.iter().map(|e| format!("<li>{}</li>", text(e))));
                html += "</ul>";
            }
            html += "</li>";
        }
        html += "</ol>";
    }
    Ok(Some(entry(html)))
}

/// The part of a page that is about the word in the page's own language.
fn native(word: &str, lang: &str, name: &str) -> Result<Option<Entry>> {
    let url = format!("https://{lang}.wiktionary.org/w/api.php?action=parse&format=json&formatversion=2&redirects=1&prop=text&disableeditsection=1&disabletoc=1&page={}", encoded(word));
    let Some(found) = json(&url)? else { return Ok(None) };
    let Some(html) = found["parse"]["text"].as_str() else { return Ok(None) };
    let title = found["parse"]["title"].as_str().unwrap_or(word);
    let mut first = name.chars();
    let language: String = first.next().into_iter().flat_map(char::to_uppercase).chain(first).collect();
    Ok(section(html, name).map(|part| entry(format!("<h1>{}</h1><p class='text-sm faint'>{}</p>{part}", escape(title), escape(&language)))))
}

fn section(html: &str, name: &str) -> Option<String> {
    let doc = HtmlDocument::from_html(html, DocumentConfig::default());
    let dom = Dom(&doc);
    let root = dom.inside(doc.root_element().id).into_iter().find(|&n| dom.has(n, "class", &["mw-parser-output"]))?;
    // Words between spaces: `deutsch` is in `Haus (Deutsch)`, not in `Niederdeutsch`.
    let words = |text: &str| format!(" {} ", text.to_lowercase().split(|c: char| !c.is_alphabetic()).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" "));
    let level = |n| {
        let heading = |n| dom.tag(n).strip_prefix('h').and_then(|l| l.parse::<u8>().ok());
        heading(n).or_else(|| dom.has(n, "class", &["mw-heading"]).then(|| dom.children(n).find_map(heading)).flatten())
    };
    let noise = |n| {
        dom.is(n, &["style", "link", "script", "table", "figure", "img", "audio", "video", "meta"]) || dom.has(n, "class", &["mw-references-wrap", "noprint"])
            || dom.is(n, &["sup"]) && dom.has(n, "class", &["reference"]) || dom.parent(n) == Some(root) && dom.has(n, "class", &["mw-collapsible"])
    };
    // What is left of it, as HTML.
    fn write(dom: Dom, n: blitz_dom::NodeId, noise: &dyn Fn(blitz_dom::NodeId) -> bool, out: &mut String) {
        if let Some(blitz_dom::node::NodeData::Text(t)) = dom.0.get_node(n).map(|n| &n.data) {
            return *out += &escape(&t.content);
        }
        let tag = dom.tag(n);
        if tag.is_empty() || noise(n) {
            return;
        }
        let link = (tag == "a").then(|| dom.attr(n, "title").filter(|t| !t.contains(':') && dom.attr(n, "href").is_some_and(|h| h.starts_with("/wiki/")))).flatten();
        let known = ["p", "ol", "ul", "li", "dl", "dt", "dd", "b", "i", "em", "strong", "sub", "sup", "small", "br", "div", "span"].contains(&tag);
        match link {
            Some(title) => *out += &format!("<a rel='mw:WikiLink' title=\"{0}\" href=\"/wiki/{0}\">", escape(title)),
            None if known => *out += &format!("<{tag}>"),
            None => {}
        }
        dom.nodes(n).iter().for_each(|&c| write(dom, c, noise, out));
        if (link.is_some() || known) && tag != "br" {
            *out += &format!("</{tag}>");
        }
    }
    let (mut of, mut inside, mut blocks) = (0, false, Vec::new());
    for n in dom.children(root) {
        match level(n) {
            Some(l) if of == 0 || l <= of => {
                inside = words(&dom.text(n)).contains(&words(name));
                if inside {
                    of = l;
                }
            }
            heading => {
                let mut text = String::new();
                match heading {
                    Some(_) => text = escape(dom.text(n).trim()),
                    None => write(dom, n, &noise, &mut text),
                }
                if inside && (heading.is_some() || !dom.text(n).trim().is_empty() && !text.is_empty()) {
                    blocks.push((heading, text));
                }
            }
        }
    }
    // A heading with nothing under it goes.
    let kept: Vec<_> = (0..blocks.len()).filter(|&i| blocks[i].0.is_none_or(|l| blocks[i + 1..].iter().take_while(|b| b.0.is_none_or(|n| n > l)).any(|b| b.0.is_none()))).collect();
    let top = kept.iter().filter_map(|&i| blocks[i].0).min();
    let out: String = kept.iter().map(|&i| match &blocks[i] {
        (None, text) => text.clone(),
        (l, text) if *l == top => format!("<h2>{text}</h2>"),
        (_, text) => format!("<h3>{text}</h3>"),
    }).collect();
    kept.iter().any(|&i| blocks[i].0.is_none()).then_some(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_part_in_a_language() {
        let page = "<div class='mw-parser-output'><h2>Haus (<a href='x'>Deutsch</a>)</h2><h3>Substantiv, n</h3><table><tr><td>no</td></tr></table><p>Worttrennung:</p>\
            <dl><dd>[1] <a href='/wiki/Geb%C3%A4ude' title='Gebäude'>Gebäude</a><sup class='reference'>[1]</sup> <a href='/wiki/H:x' title='Hilfe:x'>x</a></dd></dl><h4>Leer</h4>\
            <h2>Haus (Niederdeutsch)</h2><p>anders</p></div>";
        let part = super::section(page, "Deutsch").unwrap();
        assert_eq!(part, "<h2>Substantiv, n</h2><p>Worttrennung:</p><dl><dd>[1] <a rel='mw:WikiLink' title=\"Gebäude\" href=\"/wiki/Gebäude\">Gebäude</a> x</dd></dl>");
        assert!(super::section(page, "français").is_none());
    }
}
