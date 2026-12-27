//! Text that is set apart in a chapter before it is laid out: what is said in it, after Readest's
//! utils/dialogueHighlight.ts, and the words of a program. The marks take no part in CFIs.

mod code;
pub mod dialogue;
pub use code::LANGUAGES;

use crate::{dom::Dom, library::Settings, style::PageStyle};
use blitz_dom::{Attribute, LocalName, Namespace, NodeId, QualName, ns};
use blitz_html::HtmlDocument;
use std::ops::Range;

/// An attribute of elements that a CFI doesn't count, as foliate-js has it.
pub const SKIP: &str = "cfi-skip";
/// And of those that are none of the book's text at all.
pub const INERT: &str = "cfi-inert";

/// Whether any of the settings asks for what is said to be found.
pub fn finds_dialogue(s: &Settings) -> bool {
    s.dialogue_highlight || s.dialogue_highlight_custom_text_color || s.dialogue_highlight_weight != "normal"
}

pub fn mark(doc: &mut HtmlDocument, style: &PageStyle) {
    let s = &style.settings;
    if s.code_highlighting {
        let blocks = doc.query_selector_all("pre").unwrap_or_default().to_vec();
        for block in blocks {
            let texts: Vec<(NodeId, String)> = Dom(doc).texts(block).into_iter().map(|(n, t)| (n, t.to_owned())).collect();
            let all: String = texts.iter().map(|t| &*t.1).collect();
            let found = code::tokens(&all, &s.code_language);
            wrap(doc, &texts, &found, "hljs-");
            let class = format!("{} hljs", Dom(doc).attr(block, "class").unwrap_or_default());
            crate::dom::set(doc, block, "class", class.trim());
        }
    }
    if finds_dialogue(s) {
        let (texts, blocks, dashes) = dialogue::texts(Dom(doc));
        let found: Vec<_> = dialogue::regions(&texts.iter().map(|t| &*t.1).collect::<String>(), &blocks).into_iter().map(|r| (r, "dialogue")).collect();
        wrap(doc, &texts, &found, "readest-");
        for n in dashes {
            let class = format!("{} readest-dialogue-block", Dom(doc).attr(n, "class").unwrap_or_default());
            crate::dom::set(doc, n, "class", class.trim());
        }
    }
}

/// Puts elements of these classes around parts of the texts, which follow one another. A text of no node (0) is only between them.
fn wrap(doc: &mut HtmlDocument, texts: &[(NodeId, String)], parts: &[(Range<usize>, &str)], prefix: &str) {
    let name = |n: &str| QualName::new(None, ns!(html), LocalName::from(n));
    let plain = |n: &str| QualName::new(None, Namespace::default(), LocalName::from(n));
    let (mut start, mut next) = (0, 0);
    for (node, text) in texts {
        let here = start..start + text.len();
        start = here.end;
        while parts.get(next).is_some_and(|p| p.0.end <= here.start) {
            next += 1;
        }
        let of: Vec<(Range<usize>, &str)> = parts[next..].iter().take_while(|p| p.0.start < here.end).map(|(r, class)| (r.start.max(here.start) - here.start..r.end.min(here.end) - here.start, *class)).filter(|p| !p.0.is_empty()).collect();
        if of.is_empty() || *node == NodeId::default() {
            continue;
        }
        let mut change = doc.mutate();
        let (mut new, mut at) = (Vec::new(), 0);
        for (r, class) in of {
            if r.start > at {
                new.push(change.create_text_node(&text[at..r.start]));
            }
            let attributes = [("class", format!("{prefix}{class}")), (SKIP, String::new())].map(|(k, v)| Attribute { name: plain(k), value: v }).to_vec();
            let span = change.create_element(name("span"), attributes);
            let inside = change.create_text_node(&text[r.clone()]);
            change.append_children(span, &[inside]);
            new.push(span);
            at = r.end;
        }
        if at < text.len() {
            new.push(change.create_text_node(&text[at..]));
        }
        change.replace_node_with(*node, &new);
    }
}

/// The marks' colors, for the end of the style sheet.
pub fn sheet(style: &PageStyle, primary: &str) -> String {
    let s = &style.settings;
    let mut css = String::new();
    if finds_dialogue(s) {
        let own = s.dialogue_highlight_custom_color && !s.dialogue_highlight_color.is_empty();
        let base = s.dialogue_highlight.then(|| if own { s.dialogue_highlight_color.as_str() } else { primary });
        let back = |percent: u32| base.map(|c| format!("background-color: color-mix(in srgb, {c} {percent}%, transparent) !important;")).unwrap_or_default();
        let text = if s.dialogue_highlight_custom_text_color && !s.dialogue_highlight_text_color.is_empty() { format!("color: {} !important;", s.dialogue_highlight_text_color) } else { String::new() };
        // Readest draws an outline for a little heavier; here the font does it.
        let weight = match s.dialogue_highlight_weight.as_str() { "slightly-heavier" => "font-weight: 500 !important;", "bold" => "font-weight: bold !important;", _ => "" };
        css += &format!(".readest-dialogue {{ {}{text}{weight} border-radius: 0.2em; }} .readest-dialogue-block {{ {}{text}{weight} border-radius: 0.3em; }}\n", back(22), back(12));
        if s.dialogue_highlight_italic {
            css += &format!(":is(i, em) {{ {}{text}{weight} border-radius: 0.2em; }} :is(i, em) :is(i, em, .readest-dialogue), .readest-dialogue :is(i, em) {{ background-color: transparent !important; }}\n", back(22));
        }
        if s.dialogue_highlight_weight == "bold" {
            css += ".readest-dialogue-block *, .readest-dialogue * { font-weight: bold !important; }\n";
        }
    }
    if s.code_highlighting {
        // GitHub's colors, as highlight.js has them.
        let c = if style.dark {
            ["#c9d1d9", "#0d1117", "#ff7b72", "#d2a8ff", "#79c0ff", "#a5d6ff", "#ffa657", "#8b949e", "#7ee787", "#aff5b4;background-color:#033a16", "#ffdcd7;background-color:#67060c"]
        } else {
            ["#24292e", "#fff", "#d73a49", "#6f42c1", "#005cc5", "#032f62", "#e36209", "#6a737d", "#22863a", "#22863a;background-color:#f0fff4", "#b31d28;background-color:#ffeef0"]
        };
        css += &format!(".hljs {{ color: {}; background: {}; }}", c[0], c[1]);
        for (class, color) in ["keyword", "title", "number", "string", "built_in", "comment", "name", "addition", "deletion"].iter().zip(&c[2..]) {
            css += &format!(" .hljs-{class} {{ color: {color}; }}");
        }
        css += "\n";
    }
    css
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cfi::{self, Place};
    use blitz_dom::DocumentConfig;

    #[test]
    fn marks_change_no_place() {
        let html = "<html><head></head><body><p>He said, “Go <i>now</i>, please.” Then “No.” And left.</p><p>— Oui.</p><pre>def f(x):\n    return x</pre></body></html>";
        let mut style = crate::style::tests::style(600.0, false);
        (style.settings.dialogue_highlight, style.settings.code_highlighting) = (true, true);
        let (plain, mut marked) = (HtmlDocument::from_html(html, DocumentConfig::default()), HtmlDocument::from_html(html, DocumentConfig::default()));
        mark(&mut marked, &style);
        assert_eq!(marked.query_selector_all(".readest-dialogue").unwrap().len(), 4);
        for (what, count) in [(".readest-dialogue-block", 1), (".hljs", 1), (".hljs-keyword", 2)] {
            assert_eq!(marked.query_selector_all(what).unwrap().len(), count, "{what}");
        }
        let of = |doc: &HtmlDocument, word: &str| {
            let dom = Dom(doc);
            let (node, text) = dom.texts(doc.root_element().id).into_iter().find(|t| t.1.contains(word)).unwrap();
            cfi::point(doc, "/6/4", Place { node, offset: text.find(word).unwrap() }).unwrap()
        };
        for word in ["said", "Go", "now", "please", "Then", "No.", "left", "Oui", "return", "x"] {
            let own = of(&plain, word);
            assert_eq!(own, of(&marked, word), "{word}");
            let (at, _) = cfi::find(&marked, &own).unwrap();
            let text = Dom(&marked).texts(marked.root_element().id).into_iter().find(|t| t.0 == at.node).unwrap().1;
            // The end of one text is the beginning of the next.
            assert!(text[at.offset..].starts_with(word) || at.offset == text.len(), "{word}: {text}");
        }
    }
}
