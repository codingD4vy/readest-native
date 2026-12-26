//! A few words about a word, out of what a dictionary says of it: Readest's services/vocabulary/hintSources.ts.

use super::{Entry, WIKTIONARY};
use crate::dom::Dom;
use blitz_dom::{DocumentConfig, NodeId, node::NodeData};
use blitz_html::HtmlDocument;
use regex::Regex;
use std::sync::LazyLock;

const LONGEST: usize = 40;
const BLOCKS: [&str; 24] = [
    "p", "div", "li", "ol", "ul", "dl", "dt", "dd", "h1", "h2", "h3", "h4", "h5", "h6", "hgroup", "section", "article", "header", "blockquote", "table", "tr", "br", "body", "pre",
];

fn whole_words(s: &str) -> String {
    if s.chars().count() <= LONGEST {
        return s.to_owned();
    }
    let cut: String = s.chars().take(LONGEST).collect();
    cut.rfind(' ').filter(|i| *i > 0).map_or(&*cut, |i| &cut[..i]).trim().to_owned()
}

/// The first of a word's meanings in a dictionary's text.
fn first_sense(text: &str, word: &str) -> String {
    // Pronunciations alone, with nothing but signs between and after them.
    static SOUNDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:(?:/[^/]*/|\[[^\]]*\])[^\p{L}\p{N}/\[]*)+$").unwrap());
    static BEFORE: LazyLock<[Regex; 3]> = LazyLock::new(|| [r"^(?:\d+[.)]|\[\d+\])\s*", r"^\([^)]*\)\s*", r"^(?i:[a-z]{1,6})\.\s+"].map(|r| Regex::new(r).unwrap()));
    static ENDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[;；]|\.(?:\s|$)").unwrap());
    let head = word.trim().to_lowercase();
    for line in text.lines() {
        let mut line = line.trim();
        if line.to_lowercase().starts_with(&head) {
            line = line.char_indices().nth(head.chars().count()).map_or("", |(i, _)| &line[i..]).trim();
        }
        if line.is_empty() || SOUNDS.is_match(line) {
            continue;
        }
        let line = BEFORE.iter().fold(line.to_owned(), |l, r| r.replace(&l, "").into_owned());
        let sense = ENDS.split(&line).next().unwrap_or_default().trim();
        if !sense.is_empty() {
            return whole_words(sense);
        }
    }
    String::new()
}

/// Its text, with a line for each block.
fn lines(dom: Dom, n: NodeId, plain: bool, out: &mut String) {
    if ["style", "script", "head"].contains(&dom.tag(n)) {
        return;
    }
    if let Some(NodeData::Text(t)) = dom.0.get_node(n).map(|n| &n.data) {
        // Line breaks in HTML are spaces.
        match plain {
            true => *out += &t.content,
            false => t.content.chars().for_each(|c| match c.is_whitespace() {
                true if out.ends_with(char::is_whitespace) => {}
                true => out.push(' '),
                false => out.push(c),
            }),
        }
        return;
    }
    for &c in dom.nodes(n) {
        lines(dom, c, plain || dom.tag(n) == "pre", out);
    }
    if BLOCKS.contains(&dom.tag(n)) {
        out.push('\n');
    }
}

/// The first item of a list without the lists in it. Wiktionary's senses are numbered; what isn't is examples and notes.
fn first_item(dom: Dom, root: NodeId, numbered: bool) -> Option<String> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*\[\d+\]").unwrap());
    let all = dom.inside(root);
    let is_sense = |n: NodeId| match dom.tag(n) {
        "li" => dom.parent(n).is_some_and(|p| dom.tag(p) == "ol"),
        "dd" => NUMBER.is_match(&dom.text(n)) || {
            let before = dom.parent(n).and_then(|p| dom.children(p).take_while(|&c| c != n).last());
            before.is_some_and(|b| dom.tag(b) == "dt" && dom.text(b).trim_start().starts_with(|c: char| c.is_ascii_digit()))
        },
        _ => false,
    };
    let item = all.iter().copied().find(|&n| numbered && is_sense(n)).or_else(|| all.iter().copied().find(|&n| dom.tag(n) == "li"))?;
    let own = |n: NodeId| dom.up(n).take_while(|&u| u != item).all(|u| !["ul", "ol", "style", "script"].contains(&dom.tag(u)));
    let text: String = dom.texts(item).into_iter().filter(|t| own(t.0)).map(|t| t.1).collect();
    Some(text.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|t| !t.is_empty())
}

/// What this dictionary's entry has for a hint; nothing where it says too little.
pub fn hint(id: &str, entry: &Entry, word: &str) -> String {
    let doc = HtmlDocument::from_html(&entry.html, DocumentConfig::default());
    let (dom, root) = (Dom(&doc), doc.root_element().id);
    let text = first_item(dom, root, id == WIKTIONARY).unwrap_or_else(|| {
        let mut out = String::new();
        lines(dom, root, false, &mut out);
        out
    });
    first_sense(&text, word)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Readest's hintSources.test.ts has these.
    #[test]
    fn hints_are_readests() {
        for (text, word, sense) in [
            ("serendipity\n/ˌserənˈdɪpəti/\nn. the occurrence of events by chance; luck", "serendipity", "the occurrence of events by chance"),
            ("Serendipity [ˌserənˈdɪpəti]\nn. 意外发现，机缘巧合；运气", "serendipity", "意外发现，机缘巧合"),
            ("1. (noun) good fortune.", "luck", "good fortune"),
            ("the faculty of making fortunate discoveries of things", "x", "the faculty of making fortunate"),
            ("originate\n[ә'ridʒineit] - ★★\nvt. 创始, 发明, 发起", "originate", "创始, 发明, 发起"),
            ("[计] 发自", "originate", "[计] 发自"),
            ("[数学] 区间 [0, 1]。", "interval", "[数学] 区间 [0, 1]。"),
            ("happy\n/ˈhæpi/ /ˈhæpi/\nadj. feeling pleasure", "happy", "feeling pleasure"),
            ("serendipity", "serendipity", ""),
        ] {
            assert_eq!(first_sense(text, word), sense);
        }
        let of = |id: &str, html: &str, word: &str| hint(id, &Entry { html: html.into(), source: String::new(), files: super::super::no_files() }, word);
        assert_eq!(of("d", "<pre>luck\nn. good fortune</pre>", "luck"), "good fortune");
        assert_eq!(of("d", "<h1>x</h1><h2>Noun</h2><ol><li>An unsought, unintended discovery<ul><li>A happy example.</li></ul></li></ol>", "x"), "An unsought, unintended discovery");
        assert_eq!(of("d", "<ul><li>good fortune<ol><li>She had good luck.</li></ol></li></ul>", "luck"), "good fortune");
        assert_eq!(of("d", "<style>a{}</style><div>luck</div><div>n. good\n fortune</div>", "luck"), "good fortune");
        assert_eq!(of(WIKTIONARY, "<ul><li>A note</li></ul><dl><dt>1</dt><dd>Suerte.</dd></dl>", "x"), "Suerte");
    }
}
