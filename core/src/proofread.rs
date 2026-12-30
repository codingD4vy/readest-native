//! Words of a book that the reader has replaced: here, in the book, or in every book. After Readest's
//! services/transformers/proofread.ts.

use crate::{
    cfi,
    dom::Dom,
    library::{Library, now},
};
use blitz_dom::NodeId;
use blitz_html::HtmlDocument;
use fancy_regex::Regex;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::ops::Range;

/// Readest's `ProofreadRule`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    /// `selection`, `book` or `library`.
    pub scope: String,
    pub pattern: String,
    pub replacement: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cfi: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub section_href: Option<String>,
    pub enabled: bool,
    pub is_regex: bool,
    /// The lower goes first.
    pub order: f64,
    pub whole_word: bool,
    pub case_sensitive: bool,
    /// Only what is read aloud is changed.
    #[serde(rename = "onlyForTTS")]
    pub only_for_tts: bool,
    pub updated_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<u64>,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            id: String::new(), scope: "book".into(), pattern: String::new(), replacement: String::new(), cfi: None, section_href: None, enabled: true, is_regex: false, order: 1000.0,
            whole_word: true, case_sensitive: true, only_for_tts: false, updated_at: 0, deleted_at: None,
        }
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Of a script that sets no spaces between words.
fn is_unspaced(c: char) -> bool {
    matches!(c, '\u{0e00}'..='\u{0eff}' | '\u{0f00}'..='\u{0fff}' | '\u{1000}'..='\u{109f}' | '\u{1780}'..='\u{17ff}' | '\u{3000}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{ff00}'..='\u{ffef}')
}

impl Rule {
    /// One without an id has it from what it says, so that it is the same one on every device.
    fn named(mut self) -> Self {
        if self.id.is_empty() {
            let flags = if self.is_regex { "r" } else { "" };
            let key = if self.scope == "selection" {
                ["selection", self.section_href.as_deref().unwrap_or(""), self.cfi.as_deref().unwrap_or(""), flags, &self.pattern].join(" ")
            } else {
                [self.scope.as_str(), flags, &self.pattern].join(" ")
            };
            self.id = format!("ph-{}", Md5::digest(key).iter().map(|b| format!("{b:02x}")).collect::<String>());
        }
        self
    }

    /// Whether it can be used. A pattern of the reader's own may be none.
    pub fn is_valid(&self) -> bool {
        !self.pattern.trim().is_empty() && self.regex().is_some()
    }

    fn regex(&self) -> Option<Regex> {
        let p = &self.pattern;
        // Words as JavaScript has them: its `\b` knows only these letters.
        let edge = "(?:(?<![A-Za-z0-9_])(?=[A-Za-z0-9_])|(?<=[A-Za-z0-9_])(?![A-Za-z0-9_]))";
        let source = if self.is_regex {
            if p.contains("\\b") || !p.is_ascii() { p.clone() } else { format!("{edge}{p}{edge}") }
        } else if !p.is_ascii() {
            fancy_regex::escape(p).into_owned()
        } else {
            let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
            let sign = |c: Option<char>| c.is_some_and(|c| !word(c) && !c.is_ascii_whitespace());
            if sign(p.chars().next()) || sign(p.chars().last()) {
                match p.find(word) {
                    None => fancy_regex::escape(p).into_owned(),
                    Some(from) => {
                        let to = p[from..].find(|c| !word(c)).map_or(p.len(), |i| from + i);
                        format!("{}{edge}{}{edge}{}", fancy_regex::escape(&p[..from]), &p[from..to], fancy_regex::escape(&p[to..]))
                    }
                }
            } else {
                format!("{edge}{}{edge}", fancy_regex::escape(p))
            }
        };
        Regex::new(&if self.case_sensitive { source } else { format!("(?i){source}") }).ok()
    }

    /// Where it is found in a text.
    fn finds(&self, regex: &Regex, text: &str) -> Vec<Range<usize>> {
        let all_unspaced = self.pattern.chars().all(is_unspaced);
        regex.find_iter(text).flatten().map(|m| m.start()..m.end()).filter(|m| !m.is_empty()).filter(|m| {
            let found = &text[m.clone()];
            // One that isn't of plain letters has to be a whole word by another way.
            if self.pattern.is_ascii() || all_unspaced || !found.chars().any(is_word) {
                return true;
            }
            let (before, after) = (text[..m.start].chars().next_back(), text[m.end..].chars().next());
            [before, after].iter().flatten().any(|c| is_unspaced(*c)) || ![before, after].iter().flatten().any(|c| is_word(*c))
        }).collect()
    }

    fn change(&self, regex: &Regex, text: &str, left: &mut usize) -> Result<Option<String>, ()> {
        let found = self.finds(regex, text);
        // Readest counts UTF-16 code units. Check before allocating an
        // amplified replacement, including when rules feed each other.
        let removed: usize = found.iter().map(|m| text[m.clone()].encode_utf16().count()).sum();
        let added = self.replacement.encode_utf16().count().checked_mul(found.len()).ok_or(())?;
        let length = (text.encode_utf16().count() - removed).checked_add(added).ok_or(())?;
        *left = left.checked_sub(length).ok_or(())?;
        Ok((!found.is_empty()).then(|| {
            let (mut out, mut at) = (String::new(), 0);
            for m in found {
                out += &text[at..m.start];
                out += &self.replacement;
                at = m.end;
            }
            out + &text[at..]
        }))
    }
}

fn limit(len: usize) -> usize {
    len.saturating_add(len.max(100_000))
}

/// Rules in use, those of one place first and every book's last.
fn in_turn(rules: &[Rule], for_tts: bool) -> impl Iterator<Item = &Rule> {
    let of = move |scope| rules.iter().filter(move |r| r.scope == scope && r.enabled && r.only_for_tts == for_tts && !r.pattern.trim().is_empty());
    ["selection", "book", "library"].into_iter().flat_map(of)
}

/// Two devices' rules of a book: of one that both have, what was changed later (utils/proofread.ts).
pub(crate) fn merge(ours: &[Rule], theirs: Vec<Rule>) -> Vec<Rule> {
    let mut all: Vec<Rule> = ours.iter().cloned().map(Rule::named).collect();
    for theirs in theirs.into_iter().map(Rule::named) {
        match all.iter_mut().find(|r| r.id == theirs.id) {
            Some(r) => if theirs.updated_at > r.updated_at || theirs.deleted_at > r.deleted_at {
                *r = Rule { cfi: theirs.cfi.or(r.cfi.take()), section_href: theirs.section_href.or(r.section_href.take()), deleted_at: theirs.deleted_at.or(r.deleted_at), ..theirs };
            },
            None => all.push(theirs),
        }
    }
    all
}

/// Changes the texts of a chapter before it is laid out.
pub fn apply(doc: &mut HtmlDocument, rules: &[Rule], is_here: impl Fn(&str) -> bool) {
    let mut maximum = None;
    'rules: for rule in in_turn(rules, false) {
        let Some(regex) = rule.regex() else { continue };
        if rule.scope == "selection" {
            let Some(own) = rule.cfi.as_deref().filter(|c| is_here(c)) else { continue };
            let Some((a, b)) = cfi::find(doc, own).filter(|(a, b)| a.node == b.node && a.offset <= b.offset) else { continue };
            let text = Dom(doc).texts(a.node).into_iter().find(|t| t.0 == a.node).map(|t| t.1.to_owned());
            if let Some(text) = text && text.get(a.offset..b.offset).is_some_and(|t| t == rule.pattern) {
                doc.mutate().set_node_text(a.node, &format!("{}{}{}", &text[..a.offset], rule.replacement, &text[b.offset..]));
            }
            continue;
        }
        let root = doc.root_element().id;
        let changed: Vec<(NodeId, String)> = {
            let dom = Dom(doc);
            let in_text = |n: NodeId| !dom.up(n).any(|n| ["script", "style", "head"].contains(&dom.tag(n)));
            let nodes: Vec<_> = dom.texts(root).into_iter().filter(|(n, t)| !t.trim().is_empty() && in_text(*n)).collect();
            let mut left = *maximum.get_or_insert_with(|| limit(nodes.iter().map(|(_, t)| t.encode_utf16().count()).sum()));
            let mut edits = Vec::new();
            for (n, t) in nodes {
                // A rule applies to all its nodes or none of them.
                match rule.change(&regex, t, &mut left) {
                    Ok(Some(s)) => edits.push((n, s)),
                    Ok(None) => {}
                    Err(()) => continue 'rules,
                }
            }
            edits
        };
        let mut change = doc.mutate();
        for (n, text) in changed {
            change.set_node_text(n, &text);
        }
    }
}

/// What is said for a text, by the rules that are only for that.
pub fn said(rules: &[Rule], text: &str) -> String {
    let max = limit(text.encode_utf16().count());
    in_turn(rules, true).fold(text.to_owned(), |text, r| {
        let mut left = max;
        r.regex().and_then(|x| r.change(&x, &text, &mut left).ok()?).unwrap_or(text)
    })
}

pub(crate) const RULES: &str = "proofreadRules";

/// A book's own rules, as its config has them. Every book's are the library's.
pub(crate) fn own(rules: Value) -> Vec<Rule> {
    let mut all: Vec<Rule> = serde_json::from_value(rules).unwrap_or_default();
    all.retain(|r| r.scope != "library");
    all
}

impl Library {
    /// The rules for a book that is open: every book's, and its own.
    pub fn rules(&self, hash: &str) -> Vec<Rule> {
        let own = self.own_rules(hash);
        // Early versions of Readest kept a book's among everyone's, too.
        let of_all = self.settings().proofread_rules.iter().filter(|r| own.iter().all(|o| o.id != r.id));
        let mut all: Vec<Rule> = of_all.chain(&own).filter(|r| r.deleted_at.is_none()).cloned().collect();
        all.sort_by(|a, b| a.order.total_cmp(&b.order));
        all
    }

    fn own_rules(&self, hash: &str) -> Vec<Rule> {
        self.of_book(hash, RULES).map(own).unwrap_or_default()
    }

    /// Changes them. One of a book's that is deleted is still known, so that other devices delete it, too.
    fn change_rules(&mut self, hash: &str, of_all: bool, change: impl FnOnce(&mut Vec<Rule>)) {
        if of_all {
            self.set(|s| {
                change(&mut s.proofread_rules);
                s.proofread_rules.retain(|r| r.deleted_at.is_none());
            });
        } else {
            let mut rules = self.own_rules(hash);
            change(&mut rules);
            self.set_of_book(hash, RULES, serde_json::to_value(rules).unwrap_or_default());
            self.travels(hash);
        }
    }

    pub fn add_rule(&mut self, hash: &str, mut rule: Rule) {
        rule.updated_at = now();
        if rule.id.is_empty() {
            rule = if rule.scope == "selection" { Rule { id: crate::library::id(), ..rule } } else { rule.named() };
        }
        self.change_rules(hash, rule.scope == "library", |all| {
            let same = |r: &&mut Rule| r.deleted_at.is_none() && r.pattern == rule.pattern && r.is_regex == rule.is_regex && r.scope != "selection";
            match all.iter_mut().find(|r| rule.scope != "selection" && same(r)) {
                Some(old) => *old = Rule { id: old.id.clone(), ..rule },
                None => {
                    all.retain(|r| r.id != rule.id);
                    all.push(rule);
                }
            }
        });
    }

    pub fn change_rule(&mut self, hash: &str, id: &str, change: impl Fn(&mut Rule)) {
        for of_all in [false, true] {
            let there = if of_all { self.settings().proofread_rules.iter().any(|r| r.id == id) } else { self.own_rules(hash).iter().any(|r| r.id == id) };
            if there {
                self.change_rules(hash, of_all, |all| {
                    for rule in all.iter_mut().filter(|r| r.id == id) {
                        change(rule);
                        rule.updated_at = now().max(rule.updated_at + 1);
                    }
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blitz_dom::DocumentConfig;

    fn rule(pattern: &str, replacement: &str) -> Rule {
        Rule { pattern: pattern.into(), replacement: replacement.into(), ..Default::default() }
    }

    #[test]
    fn words_are_replaced_as_a_whole() {
        let does = |r: Rule, text: &str| r.change(&r.regex().unwrap(), text, &mut limit(text.len())).unwrap().unwrap_or_else(|| text.into());
        assert_eq!(does(rule("cat", "dog"), "A cat, a concat, the Cat."), "A dog, a concat, the Cat.");
        assert_eq!(does(Rule { case_sensitive: false, ..rule("cat", "dog") }, "Cat cats"), "dog cats");
        assert_eq!(does(rule("“Well,", "“Oh,"), "“Well, well"), "“Oh, well");
        assert_eq!(does(rule("été", "hiver"), "l’été, étés"), "l’hiver, étés");
        assert_eq!(does(rule("猫", "犬"), "黒猫だ"), "黒犬だ");
        assert_eq!(does(Rule { is_regex: true, ..rule(r"\b\d+(?=px)", "9$1") }, "10px 5em"), "10px 5em".replace("10", "9$1"));
        assert_eq!(does(rule("--", "—"), "so--there"), "so—there");
        assert!(!Rule { is_regex: true, ..rule("(", "") }.is_valid() && !rule(" ", "x").is_valid());
        let aloud = Rule { only_for_tts: true, ..rule("Mr", "Mister") };
        assert_eq!((said(&[aloud], "Mr X"), said(&[rule("Mr", "Mister")], "Mr X")), ("Mister X".into(), "Mr X".into()));
    }

    #[test]
    fn rules_of_two_devices_are_merged() {
        let at = |pattern: &str, updated_at, deleted_at| Rule { updated_at, deleted_at, ..rule(pattern, "x") };
        let all = merge(&[at("a", 5, None), at("b", 1, None), at("c", 2, Some(2))], vec![at("a", 4, None), at("b", 3, Some(3)), at("c", 1, None), at("d", 1, None)]);
        assert_eq!(all.iter().map(|r| (&*r.pattern, r.updated_at, r.deleted_at)).collect::<Vec<_>>(), [("a", 5, None), ("b", 3, Some(3)), ("c", 2, Some(2)), ("d", 1, None)]);
    }

    #[test]
    fn oversized_replacements_skip_the_whole_rule_but_keep_later_edits() {
        let mut doc = HtmlDocument::from_html("<p>cat</p><p>cat</p>", DocumentConfig::default());
        let big = rule("cat", &"🐈".repeat(26_000));
        apply(&mut doc, &[big.clone(), rule("cat", "dog")], |_| false);
        assert_eq!(Dom(&doc).text(doc.root_element().id).trim(), "dogdog");
        let voice = Rule { only_for_tts: true, ..big };
        assert_eq!(said(&[voice], "cat cat"), "cat cat");
    }

    #[test]
    fn a_chapter_is_changed() {
        let html = "<html><head><title>One</title></head><body><p>One and One.</p></body></html>";
        let mut doc = HtmlDocument::from_html(html, DocumentConfig::default());
        let one = Rule { scope: "selection".into(), cfi: Some("epubcfi(/6/4!/4/2,/1:8,/1:11)".into()), ..rule("One", "Two") };
        apply(&mut doc, &[one.clone()], |c| cfi::section(c) == Some(0));
        assert!(Dom(&doc).text(doc.root_element().id).ends_with("One and One."));
        apply(&mut doc, &[one, Rule { enabled: false, ..rule("and", "or") }], |c| cfi::section(c) == Some(1));
        assert!(Dom(&doc).text(doc.root_element().id).ends_with("One and Two."));
        apply(&mut doc, &[rule("One", "Three")], |c| cfi::section(c) == Some(1));
        assert!(Dom(&doc).text(doc.root_element().id).ends_with("Three and Two."));
    }
}
