//! Simplified Chinese as traditional and back, as Readest does it with simplecc-wasm: OpenCC's dictionaries, of which the longest
//! words that fit are taken, one dictionary after the other. `data/chinese.gz` has them at the version of Readest's
//! (BYVoid/OpenCC e0d41d7), each under its name, with those turned around that OpenCC's build makes.

use crate::{dom::Dom, library::{Settings, lock}};
use blitz_dom::NodeId;
use blitz_html::HtmlDocument;
use std::{collections::HashMap, io::Read, sync::{LazyLock, Mutex}};

/// Readest's ways, and what they are called.
pub const WAYS: [(&str, &str); 9] = [
    ("none", "No Conversion"),
    ("s2t", "Simplified to Traditional"),
    ("t2s", "Traditional to Simplified"),
    ("s2tw", "Simplified to Traditional (Taiwan)"),
    ("s2hk", "Simplified to Traditional (Hong Kong)"),
    ("s2twp", "Simplified to Traditional (Taiwan), with phrases"),
    ("tw2s", "Traditional (Taiwan) to Simplified"),
    ("hk2s", "Traditional (Hong Kong) to Simplified"),
    ("tw2sp", "Traditional (Taiwan) to Simplified, with phrases"),
];

type Names = &'static [&'static str];

const S2T: Names = &["STCharacters", "STPhrases"];
const T2S: Names = &["TSCharacters", "TSPhrases"];

fn steps(way: &str) -> &'static [Names] {
    match way {
        "s2t" => &[S2T],
        "t2s" => &[T2S],
        "s2tw" => &[S2T, &["TWVariants"]],
        "s2hk" => &[S2T, &["HKVariants"]],
        "s2twp" => &[S2T, &["TWVariants", "TWPhrasesIT", "TWPhrasesName", "TWPhrasesOther"]],
        "hk2s" => &[&["HKVariantsRev", "HKVariantsRevPhrases"], T2S],
        "tw2s" => &[&["TWVariantsRev", "TWVariantsRevPhrases"], T2S],
        "tw2sp" => &[&["TWPhrasesRev", "TWVariantsRev"], T2S],
        _ => &[],
    }
}

/// By the first letter of what they are for: the rest of it, the longest first, and what is said for it.
type Words = HashMap<char, Vec<(&'static str, &'static str)>>;

fn words(names: Names) -> &'static Words {
    static ALL: LazyLock<&'static str> = LazyLock::new(|| {
        let mut all = String::new();
        flate2::read::GzDecoder::new(&include_bytes!("../data/chinese.gz")[..]).read_to_string(&mut all).expect("it is packed whole");
        all.leak()
    });
    static MADE: LazyLock<Mutex<HashMap<Names, &'static Words>>> = LazyLock::new(Mutex::default);
    lock(&MADE).entry(names).or_insert_with(|| {
        // Of two that are for the same the last one is taken.
        let mut said = HashMap::new();
        for part in names.iter().filter_map(|name| ALL.split("# ").find_map(|p| p.strip_prefix(name)?.strip_prefix('\n'))) {
            said.extend(part.lines().filter_map(|l| l.split_once('\t')));
        }
        let mut words = Words::new();
        for (from, to) in said {
            let mut letters = from.chars();
            if let Some(first) = letters.next() {
                words.entry(first).or_default().push((letters.as_str(), to));
            }
        }
        words.values_mut().for_each(|w| w.sort_by_key(|(rest, _)| std::cmp::Reverse(rest.len())));
        Box::leak(Box::new(words))
    })
}

pub fn convert(text: &str, way: &str) -> String {
    steps(way).iter().fold(text.to_owned(), |text, names| {
        let words = words(names);
        let (mut out, mut left) = (String::with_capacity(text.len()), text.as_str());
        while let Some(c) = left.chars().next() {
            left = &left[c.len_utf8()..];
            match words.get(&c).and_then(|w| w.iter().find(|(rest, _)| left.starts_with(rest))) {
                Some((rest, to)) => {
                    out += to;
                    left = &left[rest.len()..];
                }
                None => out.push(c),
            }
        }
        out
    })
}

/// What the book itself has for something that is read converted: that is what is searched.
pub fn unconverted(text: &str, way: &str) -> String {
    convert(text, match way { "s2t" => "t2s", "t2s" => "s2t", "s2tw" => "tw2s", "s2hk" => "hk2s", "s2twp" => "tw2sp", "tw2s" => "s2tw", "hk2s" => "s2hk", "tw2sp" => "s2twp", _ => "none" })
}

/// The quotation marks of a vertical page for those of other pages. Corner brackets have another form there by themselves.
fn quotes(language: &str) -> [(char, char); 4] {
    let hant = ["zh-hant", "zh-tw", "zh_tw"].iter().any(|l| language.eq_ignore_ascii_case(l));
    if hant { [('“', '﹁'), ('”', '﹂'), ('‘', '﹃'), ('’', '﹄')] } else { [('“', '﹃'), ('”', '﹄'), ('‘', '﹁'), ('’', '﹂')] }
}

pub fn stand_quotes(doc: &mut HtmlDocument, language: &str) {
    let marks = quotes(language);
    let stand = |t: &str| t.chars().map(|c| marks.iter().find(|m| m.0 == c).map_or(c, |m| m.1)).collect::<String>();
    let all = Dom(doc).texts(doc.root_element().id);
    let changed: Vec<(NodeId, String)> = all.into_iter().filter(|(_, t)| t.contains(['“', '”', '‘', '’'])).map(|(n, t)| (n, stand(t))).collect();
    let mut change = doc.mutate();
    for (n, text) in changed {
        change.set_node_text(n, &text);
    }
}

pub fn quotes_back(text: &str, language: &str) -> String {
    let marks = quotes(language);
    text.chars().map(|c| marks.iter().find(|m| m.1 == c).map_or(c, |m| m.0)).collect()
}

/// A chapter's texts, before anything else is done to them.
pub fn apply(doc: &mut HtmlDocument, s: &Settings) {
    let way = s.convert_chinese_variant.as_str();
    if steps(way).is_empty() {
        return;
    }
    let quotes = |text: String| {
        let marks = [("“", "「"), ("”", "」"), ("‘", "『"), ("’", "』")];
        marks.iter().filter(|_| s.replace_quotation_marks).fold(text, |text, (hans, hant)| if way.contains("2s") { text.replace(hant, hans) } else { text.replace(hans, hant) })
    };
    let changed: Vec<(NodeId, String)> = {
        let dom = Dom(doc);
        let in_text = |n: NodeId| !dom.up(n).any(|n| ["script", "style"].contains(&dom.tag(n)));
        dom.texts(doc.root_element().id).into_iter().filter(|(n, t)| !t.trim().is_empty() && in_text(*n)).map(|(n, t)| (n, convert(&quotes(t.to_owned()), way))).collect()
    };
    let mut change = doc.mutate();
    for (n, text) in changed {
        change.set_node_text(n, &text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `tests/data/chinese.json` is what Readest's simplecc-wasm (5e5b56f) makes of OpenCC's test cases, and of two lines more.
    #[test]
    fn chinese_is_converted_as_in_readest() {
        let all: serde_json::Value = serde_json::from_str(include_str!("../tests/data/chinese.json")).unwrap();
        for (way, said) in all["out"].as_object().unwrap() {
            assert_eq!(convert(all["all"].as_str().unwrap(), way), said.as_str().unwrap(), "{way}");
        }
        assert_eq!(all["out"].as_object().unwrap().len(), WAYS.len() - 1);
        assert_eq!((convert("头发", "none").as_str(), unconverted("頭髮", "s2t").as_str()), ("头发", "头发"));
        let mut doc = HtmlDocument::from_html("<title>发</title><p>“头<b>发</b>”</p>", Default::default());
        apply(&mut doc, &Settings { convert_chinese_variant: "s2t".into(), replace_quotation_marks: true, ..Default::default() });
        let dom = Dom(&doc);
        assert_eq!(dom.text(doc.root_element().id), "發「頭發」");
    }
}
