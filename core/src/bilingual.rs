//! A book beside its translation: under each paragraph what it says in another language, as the reader gets there (Readest's
//! useTextTranslation.ts). What was translated is kept, so that it is asked for once.

use crate::{
    dom::{Dom, set},
    library::{Settings, lock},
    marked::SKIP,
};
use blitz_dom::{Attribute, LocalName, Namespace, NodeId, QualName, ns};
use blitz_html::HtmlDocument;
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::PathBuf,
    sync::{LazyLock, Mutex},
};

/// The class of what holds a translation, as in Readest.
pub const TARGET: &str = "translation-target";
/// On a paragraph that can be translated: `done` where it is.
const MARK: &str = "data-translation";
const HIDDEN: &str = "translation-source-hidden";

/// What texts say in other languages: by the language, and then the text.
#[derive(Default)]
struct Known {
    folder: Option<PathBuf>,
    said: HashMap<String, HashMap<String, String>>,
}

static KNOWN: LazyLock<Mutex<Known>> = LazyLock::new(Mutex::default);

impl Known {
    fn file(&self, lang: &str) -> Option<PathBuf> {
        let plain = |c: char| c.is_ascii_alphanumeric() || c == '-';
        self.folder.as_ref().filter(|_| lang.chars().all(plain)).map(|f| f.join(format!("{lang}.jsonl")))
    }

    /// Those in a language, with what is on disk of them.
    fn of(&mut self, lang: &str) -> &mut HashMap<String, String> {
        if !self.said.contains_key(lang) {
            let kept = self.file(lang).and_then(|f| fs::read_to_string(f).ok()).unwrap_or_default();
            self.said.insert(lang.into(), kept.lines().filter_map(|l| serde_json::from_str::<(String, String)>(l).ok()).collect());
        }
        self.said.get_mut(lang).expect("just put there")
    }
}

/// Where they are kept, a file for each language.
pub fn keep_in(folder: PathBuf) {
    lock(&KNOWN).folder.get_or_insert(folder);
}

/// Takes in what these texts say in a language, by `Settings::translated_in`.
pub fn learn(lang: &str, pairs: Vec<(String, String)>) {
    let mut known = lock(&KNOWN);
    let lines: String = pairs.iter().filter_map(|p| Some(serde_json::to_string(p).ok()? + "\n")).collect();
    known.of(lang).extend(pairs);
    let Some(file) = known.file(lang) else { return };
    // At worst it is asked for again some day.
    let _ = fs::create_dir_all(file.parent().expect("in a folder")).and_then(|()| fs::OpenOptions::new().create(true).append(true).open(file)?.write_all(lines.as_bytes()));
}

/// The elements that are translated each as one: Readest's walkTextNodes.
fn sources(dom: Dom) -> Vec<NodeId> {
    fn walk(dom: Dom, n: NodeId, depth: usize, out: &mut Vec<NodeId>) {
        if depth > 15 {
            return;
        }
        let says = |n: NodeId| !dom.text(n).trim().is_empty();
        for c in dom.children(n).filter(|&c| !dom.is(c, &["style", "link", "script", "pre", "code", "math", "rt", "rp"])) {
            let holds = dom.children(c).next().is_some();
            if dom.nodes(c).iter().any(|&n| ["", "span"].contains(&dom.tag(n)) && says(n)) || !holds && says(c) {
                out.push(c);
            } else if holds {
                walk(dom, c, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    for body in dom.children(dom.0.root_element().id).filter(|&n| dom.tag(n) == "body") {
        walk(dom, body, 0, &mut out);
    }
    out
}

/// What is sent of a paragraph: its text on one line, without how its signs are read, the marks of its notes, or its translation.
fn text(dom: Dom, n: NodeId) -> String {
    let left_out = |e: NodeId| {
        dom.is(e, &["rt", "rp"]) || dom.has(e, "class", &[TARGET])
            || dom.is(e, &["a"]) && dom.declared(e, &["noteref"]) && dom.text(e).trim().chars().count() < 8
    };
    let of_it = |t: NodeId| !dom.parent(t).is_some_and(|p| dom.up(p).take_while(|&e| e != n).any(left_out));
    let all: String = dom.texts(n).into_iter().filter(|t| of_it(t.0)).map(|t| t.1).collect();
    all.replace('\n', "").trim().to_owned()
}

/// Puts under each paragraph what is known of its translation, and marks those that have one to come.
pub fn insert(doc: &mut HtmlDocument, s: &Settings) {
    if !s.translation_enabled {
        return;
    }
    let lang = s.translation_target_lang.as_str();
    let found: Vec<(NodeId, String, Option<String>)> = {
        let (dom, mut known) = (Dom(doc), lock(&KNOWN));
        let known = known.of(&s.translated_in());
        sources(dom).into_iter().map(|n| (n, text(dom, n))).filter(|(_, t)| !t.is_empty()).map(|(n, t)| {
            let said = known.get(&t).cloned();
            (n, t, said)
        }).collect()
    };
    let rtl = ["ar", "he", "fa", "ur", "dv", "ps", "sd", "yi"].contains(&lang.split('-').next().unwrap_or_default());
    let font = |attributes: &[(&str, &str)]| {
        let attributes = attributes.iter().map(|(k, v)| Attribute { name: QualName::new(None, Namespace::default(), LocalName::from(*k)), value: (*v).into() });
        (QualName::new(None, ns!(html), LocalName::from("font")), attributes.collect::<Vec<_>>())
    };
    for (n, text, said) in found {
        set(doc, n, MARK, if said.is_some() { "done" } else { "" });
        let Some(said) = said.filter(|s| !s.is_empty() && *s != text) else { continue };
        let nodes = Dom(doc).nodes(n).to_vec();
        let mut change = doc.mutate();
        if !s.show_translate_source {
            // Wrapped, not taken out: places in it stay what they are.
            let (name, attributes) = font(&[("class", HIDDEN), (SKIP, "")]);
            let hider = change.create_element(name, attributes);
            nodes.iter().for_each(|&n| change.remove_node(n));
            change.append_children(hider, &nodes);
            change.append_children(n, &[hider]);
        }
        let class = format!("{TARGET} translation-target-block");
        let (name, attributes) = font(&[("class", &class), ("translation-element-mark", "1"), ("lang", lang), ("dir", if rtl { "rtl" } else { "ltr" })]);
        let target = change.create_element(name, attributes);
        let said = change.create_text_node(&said);
        change.append_children(target, &[said]);
        change.append_children(n, &[target]);
    }
}

/// The paragraphs that `insert` marked: each with its text, and whether its translation is there.
pub(crate) fn marked(doc: &HtmlDocument) -> Vec<(NodeId, String, bool)> {
    let dom = Dom(doc);
    dom.inside(doc.root_element().id).into_iter().filter_map(|n| dom.attr(n, MARK).map(|m| (n, text(dom, n), m == "done"))).collect()
}

/// Whether a text is a translation's.
pub(crate) fn is_translation(dom: Dom, n: NodeId) -> bool {
    dom.parent(n).is_some_and(|p| dom.up(p).any(|e| dom.has(e, "class", &[TARGET])))
}

/// How translations look: Readest's getTranslationStyles, for those bilingual books bring along, too.
pub fn sheet(s: &Settings) -> String {
    let mut look = String::new();
    if !s.translation_font.is_empty() {
        look += &format!("font-family: var(--{}) !important;", s.translation_font);
    }
    if s.translation_font_style.contains("italic") {
        look += "font-style: italic !important;";
    }
    if s.translation_font_style.contains("bold") {
        look += "font-weight: bold !important;";
    }
    if s.translation_font_size != 1.0 {
        look += &format!("font-size: {}em !important;", s.translation_font_size);
    }
    if !s.translation_color.is_empty() {
        look += &format!("color: {} !important;", s.translation_color);
    }
    if s.translation_opacity < 1.0 {
        look += &format!("opacity: {} !important;", s.translation_opacity);
    }
    let room = if s.show_translate_source { "margin: 0.5em 0 !important;" } else { "" };
    let hidden = if s.hide_embedded_translation { ".immersive-translate-target-wrapper { display: none !important; }" } else { "" };
    format!(
        ".{HIDDEN} {{ display: none !important; }} .translation-target-block {{ display: block !important; {room} {look} }}
        .immersive-translate-target-inner {{ {look} }} {hidden}\n"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cfi::{self, Place};
    use blitz_dom::DocumentConfig;

    #[test]
    fn translations_change_no_place() {
        let html = "<html><head></head><body><h1>One</h1><div><p>Go <i>now</i>,\n please<a role=\"doc-noteref\">1</a>.</p><pre>let x</pre><p>Oui.</p></div></body></html>";
        let mut s = Settings { translation_enabled: true, translation_target_lang: "xx".into(), ..Settings::default() };
        learn("xx", vec![("Go now, please.".into(), "Va, je te prie.".into()), ("Oui.".into(), "Oui.".into())]);
        let plain = HtmlDocument::from_html(html, DocumentConfig::default());
        for shows in [true, false] {
            s.show_translate_source = shows;
            let mut doc = HtmlDocument::from_html(html, DocumentConfig::default());
            insert(&mut doc, &s);
            let found: Vec<_> = marked(&doc).into_iter().map(|m| (m.1, m.2)).collect();
            assert_eq!(found, [("One".to_owned(), false), ("Go now, please.".into(), true), ("Oui.".into(), true)]);
            // One that says the same isn't put there.
            assert_eq!(doc.query_selector_all(".translation-target").unwrap().len(), 1);
            assert_eq!(doc.query_selector_all(".translation-source-hidden").unwrap().len(), usize::from(!shows));
            let of = |doc: &HtmlDocument, word: &str| {
                let dom = Dom(doc);
                let (node, text) = dom.texts(doc.root_element().id).into_iter().find(|t| t.1.contains(word)).unwrap();
                cfi::point(doc, "/6/4", Place { node, offset: text.find(word).unwrap() }).unwrap()
            };
            for word in ["One", "Go", "now", "please", "let", "Oui"] {
                assert_eq!(of(&plain, word), of(&doc, word), "{word}");
            }
        }
    }
}
