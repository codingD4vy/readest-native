//! Voices of their own for those who speak in a book (Readest's roleVoices.ts and speakerStore.ts): a quote is read in the
//! voice of whoever is named next to it, going by punctuation and names alone, in any language.

use super::text::Line;
use crate::{marked::dialogue::regions, shared::md5};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::{BTreeMap, HashMap}, ops::Range, path::Path, sync::{Arc, LazyLock}};

/// Someone who speaks in a book.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Character {
    pub id: String,
    pub name: String,
    pub aliases: Vec<String>,
    /// `female` or `male`, if that is known.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
    /// By language, as `en`.
    pub voices: BTreeMap<String, String>,
    /// Those of them that were given to them; the reader chose the others.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub assigned: BTreeMap<String, String>,
}

/// A book's, as its settings keep them.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Roles {
    pub enabled: bool,
    pub characters: Vec<Character>,
    /// When they were last changed: they go to other devices as a whole.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<u64>,
}

/// The time of a change: later than what it replaces, even from a device whose clock is ahead.
pub fn later_than(time: Option<u64>) -> u64 {
    crate::library::now().max(time.unwrap_or(0) + 1)
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a pattern of ours")
}

fn is(pattern: &'static LazyLock<Regex>, text: &str) -> bool {
    pattern.is_match(text)
}

/// A title or a word in quotes is not said. What is has punctuation before its opening mark, or inside its closing one.
fn is_speech(text: &str, at: &Range<usize>) -> bool {
    static BEFORE: LazyLock<Regex> = LazyLock::new(|| re(r"(?:^|[\p{Pd}\p{Pe}\p{Pf}\p{Po}])\s*$"));
    static WITHIN: LazyLock<Regex> = LazyLock::new(|| re(r"\p{P}\s*$"));
    let mut within = text[at.clone()].chars();
    (within.next(), within.next_back());
    is(&BEFORE, &text[..at.start]) || is(&WITHIN, within.as_str())
}

/// — Speech, — said Ivan. — More of it. A dash begins the narration after punctuation or before a small letter; any other is
/// part of what is said. The next dash ends it.
fn between_dashes(text: &str, from: usize) -> Vec<Range<usize>> {
    static DASH: LazyLock<Regex> = LazyLock::new(|| re("[—–―－]+"));
    static ENDS: LazyLock<Regex> = LazyLock::new(|| re(r"\p{P}\s*$"));
    static SMALL: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*\p{Ll}"));
    let (mut spans, mut start, mut speaking) = (Vec::new(), from, true);
    for dash in DASH.find_iter(text).filter(|d| d.start() >= from) {
        if !speaking {
            start = dash.end();
        } else if is(&ENDS, &text[start..dash.start()]) || is(&SMALL, &text[dash.end()..]) {
            spans.push(start..dash.start());
        } else {
            continue;
        }
        speaking = !speaking;
    }
    if speaking {
        spans.push(start..text.len());
    }
    spans
}

/// What is said in a paragraph.
fn speech(text: &str) -> Vec<Range<usize>> {
    static OPENS: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*[—–―－]+"));
    match OPENS.find(text) {
        Some(dash) => between_dashes(text, dash.end()),
        None => regions(text, &[]).into_iter().filter(|r| is_speech(text, r)).collect(),
    }
}

fn is_cjk(name: &str) -> bool {
    name.contains(|c| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}'))
}

/// The names of a book's characters, the longest first, and those of a script without spaces before the others.
#[derive(Default)]
pub(crate) struct Names {
    all: Vec<(String, Vec<usize>)>,
    /// By what they begin with, in that order.
    begin: HashMap<char, Vec<usize>>,
}

/// A name in a text, and whose it is.
pub(crate) struct Named<'a> {
    at: Range<usize>,
    of: &'a [usize],
    /// It is no part of another word before it.
    begins: bool,
}

impl Names {
    fn new(characters: &[Character]) -> Self {
        Self::of(characters.iter().enumerate().flat_map(|(i, c)| std::iter::once(&c.name).chain(&c.aliases).map(move |n| (n.as_str(), i))))
    }

    /// Names, and whose they are.
    pub(crate) fn of<'a>(names: impl Iterator<Item = (&'a str, usize)>) -> Self {
        let mut all: Vec<(String, Vec<usize>)> = Vec::new();
        let mut known: HashMap<String, usize> = HashMap::new();
        for (name, i) in names {
            let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
            match known.get(&name).map(|k| &mut all[*k].1) {
                _ if name.is_empty() => {}
                Some(whose) if whose.contains(&i) => {}
                Some(whose) => whose.push(i),
                None => {
                    known.insert(name.clone(), all.len());
                    all.push((name, vec![i]));
                }
            }
        }
        all.sort_by_key(|n| (!is_cjk(&n.0), usize::MAX - n.0.encode_utf16().count()));
        let mut begin: HashMap<char, Vec<usize>> = HashMap::new();
        for (i, name) in all.iter().enumerate() {
            begin.entry(name.0.chars().next().unwrap_or_default()).or_default().push(i);
        }
        Self { all, begin }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.all.is_empty()
    }

    /// Where any of them is in a text, as a word of its own.
    pub(crate) fn places(&self, text: &str) -> Vec<Range<usize>> {
        self.find(text).into_iter().filter(|n| n.begins).map(|n| n.at).collect()
    }

    /// Where one ends that begins here. A line of the book may break it.
    fn ends(name: &str, text: &str) -> Option<usize> {
        let mut rest = text;
        for (i, word) in name.split(' ').enumerate() {
            let begins = rest.trim_start();
            if i > 0 && begins.len() == rest.len() {
                return None;
            }
            rest = if i > 0 { begins } else { rest }.strip_prefix(word)?;
        }
        (is_cjk(name) || !rest.starts_with(char::is_alphanumeric)).then_some(text.len() - rest.len())
    }

    fn find(&self, text: &str) -> Vec<Named<'_>> {
        let (mut out, mut from) = (Vec::new(), 0);
        for (at, c) in text.char_indices() {
            if at < from {
                continue;
            }
            let some = self.begin.get(&c).into_iter().flatten().map(|i| &self.all[*i]);
            if let Some((name, end)) = some.into_iter().find_map(|n| Some((n, Self::ends(&n.0, &text[at..])?))) {
                from = at + end;
                out.push(Named { at: at..from, of: &name.1, begins: is_cjk(&text[at..from]) || !text[..at].ends_with(char::is_alphanumeric) });
            }
        }
        out
    }

    /// Who is named, and for each time whether as the one it is said to: in Chinese that is a name after 向, 问 and the like
    /// (贾母向黛玉道：“…”), and one between any verb and the quote. Who is waited for (不等黛玉说话) says nothing.
    fn named(&self, narrations: &[&str]) -> Vec<(usize, Vec<bool>)> {
        static LISTENS: LazyLock<Regex> = LazyLock::new(|| re("(?:[向对對朝问問叫命劝勸骂罵与與和同跟]|(?:^|[^这這那一两兩几幾])回|告[诉訴]|[指拉携攜][着著了]?)$"));
        static HAN: LazyLock<Regex> = LazyLock::new(|| re(r"\p{Han}$"));
        static QUOTE: LazyLock<Regex> = LazyLock::new(|| re(r"^\s*[:：,，]\s*$"));
        static WAITS: LazyLock<Regex> = LazyLock::new(|| re("[等待]$"));
        static SAYS: LazyLock<Regex> = LazyLock::new(|| re(r"^\p{Han}?[道说說]\s*[:：]\s*$"));
        let mut found: Vec<(usize, Vec<bool>)> = Vec::new();
        for text in narrations {
            // Where the last one waited for ends: 等黛玉、宝玉坐下 waits for both.
            let mut waited = None;
            for name in self.find(text).into_iter().filter(|n| n.begins) {
                let (before, after) = (&text[..name.at.start], &text[name.at.end..]);
                let spoken_to = is(&LISTENS, before) || is(&HAN, before) && is(&QUOTE, after);
                let next = waited.is_some_and(|w| &text[w..name.at.start] == "、");
                if !spoken_to && (next || is(&WAITS, before) && !is(&SAYS, after)) {
                    waited = Some(name.at.end);
                    continue;
                }
                for &who in name.of {
                    match found.iter_mut().find(|f| f.0 == who) {
                        Some(known) => known.1.push(spoken_to),
                        None => found.push((who, vec![spoken_to])),
                    }
                }
            }
        }
        found
    }

    /// A narration's sentences: a full stop in a name (Mr. Baker) ends none.
    fn sentences<'a>(&self, text: &'a str) -> Vec<&'a str> {
        let names = self.find(text);
        let (mut out, mut from) = (Vec::new(), 0);
        for (at, c) in text.char_indices().filter(|(at, c)| ".!?。！？…".contains(*c) && !names.iter().any(|n| n.at.contains(at))) {
            out.push(&text[from..at]);
            from = at + c.len_utf8();
        }
        out.push(&text[from..]);
        out
    }
}

/// The one there is.
fn only(found: &[usize]) -> Option<usize> {
    found.first().copied().filter(|one| found.iter().all(|f| f == one))
}

/// Who says each: the one its tag names, or else the one the paragraph's tags name, or else the one its narration names.
/// Several, or none, is nobody: a line in the wrong voice is worse than one in the reading voice.
fn speakers(text: &str, spans: &[Range<usize>], names: &Names) -> Vec<Option<usize>> {
    static LEADS: LazyLock<Regex> = LazyLock::new(|| re("[:：,，]$"));
    static COLON: LazyLock<Regex> = LazyLock::new(|| re("[:：]$"));
    static STOPS: LazyLock<Regex> = LazyLock::new(|| re(r"\.\P{L}*$"));
    static GOES_ON: LazyLock<Regex> = LazyLock::new(|| re(r"[:：,，]\s*$"));
    if names.all.is_empty() {
        return vec![None; spans.len()];
    }
    let gaps: Vec<&str> = (0..=spans.len()).map(|i| {
        let from = i.checked_sub(1).map_or(0, |b| spans[b].end);
        &text[from..spans.get(i).map_or(text.len(), |s| s.start).max(from)]
    }).collect();
    let mut to_someone = vec![false; spans.len()];
    let tags: Vec<Vec<usize>> = spans.iter().enumerate().map(|(i, span)| {
        let before = gaps[i].trim_end();
        // Tom said: “…”
        let lead = if is(&LEADS, before) { names.sentences(before).pop().unwrap_or("") } else { "" };
        // The name closest to the quote counts (贾母问黛玉，黛玉道：“…”).
        let mut leading = Vec::new();
        for (who, times) in names.named(&[lead]) {
            if times.last() == Some(&true) { to_someone[i] = true } else { leading.push(who) }
        }
        // “…,” said Tom. A full stop before the closing mark ends the sentence, so what follows is another; 。 doesn't.
        if is(&COLON, lead) || is(&STOPS, &text[span.clone()]) {
            return leading;
        }
        let after = gaps[i + 1];
        // Tom said, “…” Anna said, “…”
        if !leading.is_empty() && i + 1 < spans.len() && is(&GOES_ON, after) {
            return leading;
        }
        for (who, times) in names.named(&names.sentences(after)[..1]) {
            if times[0] { to_someone[i] = true } else if !leading.contains(&who) { leading.push(who) }
        }
        leading
    }).collect();
    let about = names.named(&gaps);
    let paragraph = only(&tags.concat()).or(match &about[..] {
        [(who, times)] if !times.contains(&true) => Some(*who),
        _ => None,
    });
    // Said to someone named, by someone who isn't: not by who else is about.
    tags.iter().enumerate().map(|(i, tag)| if !tag.is_empty() || to_someone[i] { only(tag) } else { paragraph }).collect()
}

/// By the text of a paragraph, who says each of its quotes: `""` for the reading voice, null where nobody can tell.
pub type Section = BTreeMap<String, Vec<Option<String>>>;

/// What is known of who speaks in a book beyond the names in its text, as Readest keeps it in `speakers.json` beside the book.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Known {
    /// What the reader picked, by section.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub picked: BTreeMap<String, Section>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    picked_at: BTreeMap<String, BTreeMap<String, Vec<Option<u64>>>>,
    /// What an AI found, by section, and when.
    #[serde(flatten)]
    rest: BTreeMap<String, Value>,
}

impl Known {
    pub fn open(book: &Path) -> Self {
        std::fs::read(book.join("speakers.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, book: &Path) -> crate::Result<()> {
        let to = book.join("speakers.json");
        let next = to.with_extension("json.next");
        serde_json::to_vec(self).map_err(std::io::Error::from).and_then(|all| std::fs::write(&next, all)).and_then(|()| std::fs::rename(next, to)).map_err(|e| e.to_string())
    }

    pub fn found(&self, section: usize) -> Option<Section> {
        serde_json::from_value(self.rest.get(&section.to_string())?.clone()).ok()
    }

    /// What was found in a section.
    pub fn add(&mut self, section: usize, found: Section) {
        let mut all = self.found(section).unwrap_or_default();
        let mut times: BTreeMap<String, BTreeMap<String, Vec<u64>>> = self.rest.get("foundAt").and_then(|t| serde_json::from_value(t.clone()).ok()).unwrap_or_default();
        let at = times.entry(section.to_string()).or_default();
        for (paragraph, who) in found {
            let was = at.get(&paragraph).cloned().unwrap_or_default();
            at.insert(paragraph.clone(), (0..who.len()).map(|i| later_than(was.get(i).copied())).collect());
            all.insert(paragraph, who);
        }
        self.rest.insert(section.to_string(), serde_json::to_value(all).unwrap_or_default());
        self.rest.insert("foundAt".into(), serde_json::to_value(times).unwrap_or_default());
    }

    /// Who the reader says these quotes of a paragraph are by.
    pub fn pick(&mut self, section: usize, said: &Speech, by: &str) {
        let who = self.picked.entry(section.to_string()).or_default().entry(said.paragraph.clone()).or_default();
        let when = self.picked_at.entry(section.to_string()).or_default().entry(said.paragraph.clone()).or_default();
        for &at in &said.quotes {
            who.resize(who.len().max(at + 1), None);
            when.resize(when.len().max(at + 1), None);
            who[at] = Some(by.into());
            when[at] = Some(later_than(when[at]));
        }
    }
}

/// What someone says in a row in a paragraph: nobody is the reading voice.
#[derive(Clone, Debug, PartialEq)]
pub struct Speech {
    pub by: Option<usize>,
    pub paragraph: String,
    pub quotes: Vec<usize>,
}

/// A book's characters and what is known of who speaks.
#[derive(Clone, Default)]
pub struct Cast {
    pub characters: Vec<Character>,
    pub known: Known,
}

/// The language of a voice, as `en`.
pub fn code(lang: &str) -> String {
    let code = lang.split(['-', '_']).next().unwrap_or(lang).to_lowercase();
    if code == "fil" { "tl".into() } else { code }
}

/// The lines of the paragraph that this one is in.
fn paragraph(lines: &[Arc<Line>], at: usize) -> Range<usize> {
    let of = |l: &Line| (l.section, l.block);
    let here = of(&lines[at]);
    let from = lines[..at].iter().rposition(|l| of(l) != here).map_or(0, |i| i + 1);
    from..lines[at..].iter().position(|l| of(l) != here).map_or(lines.len(), |i| at + i)
}

/// Its text, and where each line is in it.
fn joined(lines: &[Arc<Line>]) -> (String, Vec<Range<usize>>) {
    let mut text = String::new();
    let places = lines.iter().map(|l| {
        if !text.is_empty() {
            text.push(' ');
        }
        let from = text.len();
        text += &l.text;
        from..text.len()
    }).collect();
    (text.replace(['\r', '\n'], " "), places)
}

/// The paragraphs of a section's lines.
pub fn paragraphs(lines: &[Arc<Line>]) -> Vec<String> {
    lines.chunk_by(|a, b| (a.section, a.block) == (b.section, b.block)).map(|p| joined(p).0).collect()
}

impl Cast {
    /// Each quote of a paragraph with who says it, going by names alone.
    pub fn named(&self, text: &str) -> Vec<(Range<usize>, Option<usize>)> {
        let spans = speech(text);
        let told = speakers(text, &spans, &Names::new(&self.characters));
        spans.into_iter().zip(told).collect()
    }

    /// Each quote of a paragraph with who says it: whom the reader picked, or else the one a name next to it tells, or else
    /// the one that the AI found.
    fn who(&self, section: usize, text: &str) -> Vec<(Range<usize>, Option<usize>)> {
        let named = self.named(text);
        if named.is_empty() {
            return named;
        }
        let key = md5(text.trim());
        let by = |known: Option<&Section>, i: usize| known?.get(&key)?.get(i)?.clone();
        let of = |id: Option<String>| id.and_then(|id| self.characters.iter().position(|c| c.id == id));
        let (picked, found) = (self.known.picked.get(&section.to_string()), self.known.found(section));
        named.into_iter().enumerate().map(|(i, (span, told))| {
            let pick = by(picked, i);
            let who = if pick.as_deref() == Some("") { None } else { of(pick).or(told).or_else(|| of(by(found.as_ref(), i))) };
            (span, who)
        }).collect()
    }

    /// What of a sentence is read by whom, all of it in order: with a character's voice, or None for the reading voice.
    /// Nothing if that is all of it.
    pub fn parts(&self, lines: &[Arc<Line>], at: usize) -> Vec<(Range<usize>, Option<String>)> {
        let near = paragraph(lines, at);
        let (text, places) = joined(&lines[near.clone()]);
        let (line, place) = (&lines[at], &places[at - near.start]);
        let lang = code(&line.lang);
        let mut parts: Vec<(Range<usize>, Option<String>)> = Vec::new();
        let mut from = 0;
        for (span, who) in self.who(line.section, &text) {
            let (start, end) = (span.start.max(place.start), span.end.min(place.end));
            let Some(voice) = who.and_then(|w| self.characters[w].voices.get(&lang)).filter(|_| start < end) else { continue };
            let (start, end) = (start - place.start, end - place.start);
            parts.extend((from < start).then_some((from..start, None)));
            parts.push((start..end, Some(voice.clone())));
            from = end;
        }
        parts.extend((!parts.is_empty() && from < line.text.len()).then_some((from..line.text.len(), None)));
        // Only signs are said by nobody.
        parts.retain(|p| line.text[p.0.clone()].contains(char::is_alphanumeric));
        parts
    }

    /// For each of these lines, which are of one section, who begins to say something in it.
    pub fn told(&self, lines: &[Arc<Line>]) -> HashMap<usize, Vec<Speech>> {
        let (mut out, mut at) = (HashMap::<usize, Vec<Speech>>::new(), 0);
        while at < lines.len() {
            let near = paragraph(lines, at);
            let (text, places) = joined(&lines[near.clone()]);
            let (section, key) = (lines[at].section, md5(text.trim()));
            let (picked, found) = (self.known.picked.get(&section.to_string()).and_then(|s| s.get(&key)), self.known.found(section).is_some_and(|s| s.contains_key(&key)));
            let mut last: Option<(usize, usize)> = None;
            for (i, (span, by)) in self.who(section, &text).into_iter().enumerate() {
                // Nobody is only shown where that is an answer.
                if by.is_none() && !found && picked.and_then(|p| p.get(i)?.as_deref()) != Some("") {
                    last = None;
                    continue;
                }
                let line = near.start + places.iter().position(|p| p.end > span.start).unwrap_or(0);
                match last.and_then(|(l, s)| out.get_mut(&l)?.get_mut(s)).filter(|s| s.by == by) {
                    Some(goes_on) => goes_on.quotes.push(i),
                    None => {
                        let of = out.entry(line).or_default();
                        of.push(Speech { by, paragraph: key.clone(), quotes: vec![i] });
                        last = Some((line, of.len() - 1));
                    }
                }
            }
            at = near.end;
        }
        out
    }
}

/// A voice to give away: its name, whose voice it sounds like, and whether it is a favorite.
pub struct Offer {
    pub id: String,
    pub gender: Option<String>,
    pub favorite: bool,
}

/// Gives each character without a voice for a language one that nobody else has: of their gender where both are known, never of
/// the other, favorites first. Also in place of one given to them before their gender was known, if it is of the other.
/// Whether anyone got one.
pub fn assign(characters: &mut [Character], lang: &str, offers: &[Offer], reading: &[&str]) -> bool {
    let mut ordered: Vec<&Offer> = offers.iter().filter(|o| !reading.contains(&&*o.id)).collect();
    ordered.sort_by_key(|o| !o.favorite);
    let of = |id: &str| offers.iter().find(|o| o.id == id);
    let mut open: Vec<usize> = (0..characters.len()).filter(|&i| {
        let c = &characters[i];
        let Some(voice) = c.voices.get(lang).and_then(|v| of(v)) else { return true };
        c.assigned.get(lang) == Some(&voice.id) && c.gender.is_some() && voice.gender.is_some() && voice.gender != c.gender
    }).collect();
    open.sort_by_key(|&i| characters[i].gender.is_none());
    let mut changed = false;
    // First those of their gender, twice, as a voice that was replaced suits someone who came before; then any for whom
    // nothing is known.
    for round in 0..4 {
        for &i in &open {
            let c = &characters[i];
            let suits = |o: &Offer| match round {
                0 | 1 => c.gender.is_some() && o.gender == c.gender,
                2 => c.gender.is_some() && o.gender.is_none(),
                _ => c.gender.is_none(),
            };
            let settled = c.voices.get(lang).and_then(|v| of(v)).is_some_and(|v| c.gender.is_none() || v.gender.is_none() || v.gender == c.gender);
            let voice = ordered.iter().find(|o| suits(o) && !characters.iter().any(|c| c.voices.get(lang) == Some(&o.id)));
            if let Some(voice) = voice.filter(|_| !settled) {
                let c = &mut characters[i];
                c.voices.insert(lang.into(), voice.id.clone());
                c.assigned.insert(lang.into(), voice.id.clone());
                changed = true;
            }
        }
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cast(names: &[&str]) -> Vec<Character> {
        names.iter().map(|n| {
            let mut all = n.split('|').map(str::to_owned);
            Character { id: n.to_string(), name: all.next().unwrap(), aliases: all.collect(), voices: [("xx".to_owned(), n.to_string())].into(), ..Default::default() }
        }).collect()
    }

    /// Each quote with who says it, as `Tom: “Go,”`, and nothing for those nobody is known to say.
    fn read(text: &str, names: &[&str]) -> String {
        let characters = cast(names);
        let spans = speech(text);
        let told = speakers(text, &spans, &Names::new(&characters));
        spans.iter().zip(told).filter_map(|(s, w)| Some(format!("{}: {}", characters[w?].name, text[s.clone()].trim()))).collect::<Vec<_>>().join(" / ")
    }

    #[test]
    fn whoever_is_named_says_it() {
        for (text, name, quote) in [
            ("“Let’s go,” said Tom.", "Tom", "“Let’s go,”"), ("\"Let's go,\" said Tom.", "Tom", "\"Let's go,\""), ("‘Let’s go,’ said Tom.", "Tom", "‘Let’s go,’"),
            ("„Wir gehen“, sagte Karl.", "Karl", "„Wir gehen“"), ("« On y va », dit Jean.", "Jean", "« On y va »"), ("«Пойдём», сказал Иван.", "Иван", "«Пойдём»"),
            ("「行こう」と太郎は言った。", "太郎", "「行こう」"), ("“가자.” 철수가 말했다.", "철수", "“가자.”"), ("“走吧。”林岚说。", "林岚", "“走吧。”"),
            ("«هيا بنا»، قال أحمد.", "أحمد", "«هيا بنا»"), ("林岚说道：“走吧。”", "林岚", "“走吧。”"), ("“Tom, wait,” said Anna.", "Anna", "“Tom, wait,”"),
            ("“Go,” said Mary\nJane.", "Mary Jane", "“Go,”"),
        ] {
            assert_eq!(read(text, &[name, "Zoe"]), format!("{name}: {quote}"), "{text}");
        }
        for (text, names, want) in [
            ("“Go,” said Mr. Sawyer. “Stay,” said Anna.", "Tom|Mr. Sawyer Anna", "Tom: “Go,” / Anna: “Stay,”"),
            ("Mr. Sawyer said, “Go!” Anna said, “Stay!”", "Tom|Mr. Sawyer Anna", "Tom: “Go!” / Anna: “Stay!”"),
            ("“Let’s go,” said Tom, “before it rains.”", "Tom Anna", "Tom: “Let’s go,” / Tom: “before it rains.”"),
            ("When Anna came in, “Go!” said Tom.", "Tom Anna", ""),
            ("“Go,” said Tom.", "Tom|Tommy Thomas|Tom", ""),
            ("“Go,” said Tommy.", "Tom|Tommy Thomas|Tom", "Tom: “Go,”"),
            ("Anna looked away. “Go,” said Tom. “Now.”", "Tom Anna", "Tom: “Go,” / Tom: “Now.”"),
            ("“走吧！”林岚说。“不！”苏棠喊。", "林岚 苏棠", "林岚: “走吧！” / 苏棠: “不！”"),
            ("林岚说，“走吧。”苏棠说，“不。”", "林岚 苏棠", "林岚: “走吧。” / 苏棠: “不。”"),
            ("“Go,” Tom told Anna.", "Tom Anna", ""), ("“Go,” said the man.", "Tom Anna", ""), ("“Tom, go.”", "Tom Anna", ""),
            ("“Look,” said the Tomlinsons.", "Tom Anna", ""), ("Tom read “The Times” every day.", "Tom Anna", ""), ("他看着林岚所谓的“帮忙”没有说话。", "林岚", ""),
            ("— Пойдём, — сказал Иван. — Пора.", "Иван Zoe", "Иван: Пойдём, / Иван: Пора."), ("— Я — Иван.", "Иван", ""),
            ("—Vamos —dijo Juan—. Es tarde.", "Juan Zoe", "Juan: Vamos / Juan: . Es tarde."),
            // In Chinese a name can be whom it is said to, or who is waited for.
            ("贾母又问黛玉：“可有玉没有？”", "贾母 黛玉", "贾母: “可有玉没有？”"), ("又问黛玉：“可有玉没有？”众人不解。", "贾母 黛玉", ""),
            ("又问黛玉：“可有玉没有？”黛玉道：“没有。”", "贾母 黛玉", "黛玉: “没有。”"), ("贾母便拉着黛玉的手说：“来。”", "贾母 黛玉", "贾母: “来。”"),
            ("姊妹们告诉黛玉道：“来。”", "贾母 黛玉", ""), ("这回黛玉笑道：“来。”", "贾母 黛玉", "黛玉: “来。”"), ("“来。”贾母向黛玉说。", "贾母 黛玉", "贾母: “来。”"),
            ("贾母问黛玉，黛玉道：“没有。”", "贾母 黛玉", ""), ("姊妹们问黛玉，黛玉道：“没有。”", "贾母 黛玉", "黛玉: “没有。”"),
            ("贾母待黛玉坐下，方道：“来。”", "贾母 黛玉", "贾母: “来。”"), ("不等黛玉说话，忙道：“来。”", "贾母 黛玉", ""),
            ("待黛玉喊道：“快走！”众人才回过神来。", "贾母 黛玉", "黛玉: “快走！”"), ("等黛玉、贾母坐下，有人说道：“来。”", "贾母 黛玉", ""),
            ("黛玉等都笑道：“来。”", "贾母 黛玉", "黛玉: “来。”"),
        ] {
            let names: Vec<&str> = if names.contains("Mr.") { vec!["Tom|Mr. Sawyer", "Anna"] } else { names.split(' ').collect() };
            assert_eq!(read(text, &names), want, "{text}");
        }
    }

    #[test]
    fn a_quote_over_sentences_is_one_voices() {
        let line = |text: &str| Arc::new(Line::plain(3, 7, text, "xx"));
        let lines = [line("“Go."), line("It’s late,” said Tom."), line("“Now,” he added.")];
        let mut cast = Cast { characters: cast(&["Tom", "Anna"]), ..Default::default() };
        let of = |cast: &Cast, i: usize| cast.parts(&lines, i).into_iter().map(|(r, v)| (lines[i].text[r].to_owned(), v.unwrap_or_default())).collect::<Vec<_>>();
        assert_eq!(of(&cast, 0), [("“Go.".to_owned(), "Tom".to_owned())]);
        assert_eq!(of(&cast, 1), [("It’s late,”".to_owned(), "Tom".to_owned()), (" said Tom.".to_owned(), String::new())]);
        let told = cast.told(&lines);
        assert_eq!((told.len(), &told[&0][0].quotes, told[&0][0].by), (1, &vec![0, 1], Some(0)));
        // The reader knows better: the second is Anna's, and then nobody's.
        let second = Speech { quotes: vec![1], ..told[&0][0].clone() };
        cast.known.pick(3, &second, "Anna");
        assert_eq!(of(&cast, 2)[0].1, "Anna");
        cast.known.pick(3, &second, "");
        assert_eq!((of(&cast, 2).len(), cast.told(&lines)[&2][0].by), (0, None));
        // As Readest has it in the file.
        let kept = serde_json::to_value(&cast.known).unwrap();
        assert_eq!(kept["picked"]["3"][&second.paragraph], serde_json::json!([null, ""]));
        assert_eq!(serde_json::from_value::<Known>(kept).unwrap(), cast.known);
    }

    #[test]
    fn voices_are_given_by_gender() {
        let offer = |id: &str, gender: &str, favorite| Offer { id: id.into(), gender: Some(gender.into()).filter(|g: &String| !g.is_empty()), favorite };
        let offers = [offer("Aria", "female", false), offer("Guy", "male", false), offer("Jenny", "female", true), offer("Own", "", false)];
        let someone = |name: &str, gender: Option<&str>| Character { id: name.into(), name: name.into(), gender: gender.map(Into::into), ..Default::default() };
        let mut all = [someone("Tom", Some("male")), someone("Anna", Some("female")), someone("Someone", None), someone("Bob", Some("male"))];
        assert!(assign(&mut all, "en", &offers, &["Aria"]));
        assert_eq!(all.iter().map(|c| c.voices.get("en").map_or("", |v| v)).collect::<Vec<_>>(), ["Guy", "Jenny", "", "Own"]);
        assert!(!assign(&mut all, "en", &offers, &["Aria"]));
    }
}
