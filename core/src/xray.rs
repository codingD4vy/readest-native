//! X-Ray: who and what a book is about, as far as it was read, as an AI finds it in the book's own text. After Readest's
//! services/xray. It is kept in batches, each up to a place in the book, so that a page never shows what comes after it.

mod extract;
mod text;

use crate::{
    Result, cfi,
    library::{load, store},
    sheet::escape,
};
use serde::{Deserialize, Serialize};
use std::{collections::{HashMap, HashSet}, path::Path, sync::Mutex};
use unicode_normalization::UnicodeNormalization;

pub use extract::{Ai, Done, Order, genders, update};
pub use text::{Mention, Mentions, Passage, Story, count, mentions, passages, place_of};

pub const TYPES: [&str; 7] = ["character", "location", "organization", "artifact", "term", "event", "concept"];

/// Its words in the book, and where they are.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Quote {
    pub text: String,
    pub cfi: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Fact {
    pub key: String,
    pub value: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entity {
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub aliases: Vec<String>,
    pub description: String,
    /// Of a character: `female` or `male`, where the book tells.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub gender: Option<String>,
    pub facts: Vec<Fact>,
    pub quotes: Vec<Quote>,
}

impl Entity {
    pub fn names(&self) -> impl Iterator<Item = &String> {
        std::iter::once(&self.name).chain(&self.aliases)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Relationship {
    pub source: String,
    pub target: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub quotes: Vec<Quote>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Event {
    pub summary: String,
    pub quotes: Vec<Quote>,
}

/// What a part of the book tells.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Data {
    pub entities: Vec<Entity>,
    pub relationships: Vec<Relationship>,
    pub events: Vec<Event>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Batch {
    /// Where it ends: in the order of reading, and as a place in the book.
    pub position: u64,
    pub end_cfi: String,
    pub data: Data,
}

/// All that is kept of a book: `xray.json` beside it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// Which X-Ray of the book it is: each time it is cleared another begins.
    pub generation: u64,
    pub batches: Vec<Batch>,
}

/// It is changed by one at a time.
static CHANGES: Mutex<()> = Mutex::new(());

impl Kept {
    pub fn open(book: &Path) -> Self {
        load(&book.join("xray.json")).ok().flatten().unwrap_or_default()
    }

    /// Changes what is kept. Nothing is written where `with` says no.
    pub fn change(book: &Path, with: impl FnOnce(&mut Self) -> bool) -> Result<bool> {
        let _alone = CHANGES.lock().unwrap_or_else(|e| e.into_inner());
        let mut kept = Self::open(book);
        let changed = with(&mut kept);
        if changed {
            store(&book.join("xray.json"), &kept)?;
        }
        Ok(changed)
    }

    /// Forgets it, on all devices it goes to: after any other that did, whatever this one's clock says.
    pub fn clear(book: &Path) -> Result<()> {
        Self::change(book, |k| {
            *k = Self { generation: crate::library::now().max(k.generation + 1), batches: Vec::new() };
            true
        }).map(drop)
    }

    /// Where it ends.
    pub fn end(&self) -> Option<u64> {
        self.batches.last().map(|b| b.position)
    }

    /// How many batches were read by this place, or all.
    pub fn read_by(&self, here: Option<&str>) -> usize {
        let Some(here) = here else { return self.batches.len() };
        let here = cfi::Ends::of(here);
        self.batches.partition_point(|b| cfi::Ends::of(&b.end_cfi).compare(&here).is_le())
    }
}

/// A name without what doesn't tell names apart.
pub fn key(name: &str) -> String {
    name.nfkc().collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// The first, and the last two: where it came up, and where it stands.
fn some_of(mut quotes: Vec<Quote>) -> Vec<Quote> {
    if quotes.len() > 3 {
        quotes.drain(1..quotes.len() - 2);
    }
    quotes
}

/// Batches merged, in the order of reading: one entry for each name.
#[derive(Clone, Debug, Default)]
pub struct XRay {
    entities: Vec<Option<Entity>>,
    pub relationships: Vec<Relationship>,
    pub events: Vec<Event>,
    /// By type and the names that batches gave them; and by type and other names.
    typed: HashMap<(String, String), usize>,
    aliased: HashMap<(String, String), usize>,
    named: HashMap<String, usize>,
    linked: HashMap<(String, String, String), usize>,
    ends: HashMap<String, Vec<usize>>,
}

impl XRay {
    pub fn of<'a>(batches: impl IntoIterator<Item = &'a Data>) -> Self {
        let mut all = Self::default();
        batches.into_iter().for_each(|b| all.add(b));
        all
    }

    pub fn entities(&self) -> impl DoubleEndedIterator<Item = &Entity> {
        self.entities.iter().flatten()
    }

    pub fn is_empty(&self) -> bool {
        self.entities().next().is_none() && self.events.is_empty()
    }

    pub fn add(&mut self, batch: &Data) {
        for entity in &batch.entities {
            let typed: Vec<_> = entity.names().map(|n| (entity.kind.clone(), key(n))).collect();
            // Another name such as "the captain" isn't enough for two to be one.
            let mut known: Vec<usize> = typed.iter().filter_map(|k| self.typed.get(k).copied()).collect::<HashSet<_>>().into_iter().collect();
            known.sort_unstable();
            if known.is_empty() {
                known.extend(self.aliased.get(&typed[0]));
            }
            let into = known.first().copied().unwrap_or_else(|| {
                self.entities.push(Some(Entity { aliases: Vec::new(), facts: Vec::new(), quotes: Vec::new(), ..entity.clone() }));
                self.entities.len() - 1
            });
            // Named apart before this batch named them together.
            for &other in known.iter().skip(1) {
                if let Some(more) = self.entities[other].take() {
                    self.merge(into, more, Some(other));
                }
            }
            self.merge(into, entity.clone(), None);
        }
        for link in &batch.relationships {
            let ends = (key(&link.source), key(&link.target));
            let at = (ends.0.clone(), ends.1.clone(), key(&link.kind));
            if let Some(&known) = self.linked.get(&at) {
                let known = &mut self.relationships[known];
                known.quotes = some_of([std::mem::take(&mut known.quotes), link.quotes.clone()].concat());
                continue;
            }
            let i = self.relationships.len();
            self.linked.insert(at, i);
            self.relationships.push(Relationship { quotes: some_of(link.quotes.clone()), ..link.clone() });
            for end in [ends.0, ends.1] {
                self.ends.entry(end).or_default().push(i);
            }
        }
        self.events.extend(batch.events.iter().map(|e| Event { quotes: some_of(e.quotes.clone()), ..e.clone() }));
    }

    /// `was` is where `more` was until now.
    fn merge(&mut self, into: usize, more: Entity, was: Option<usize>) {
        let Some(entity) = self.entities[into].as_mut() else { return };
        let own = key(&entity.name);
        for name in more.names() {
            let k = key(name);
            if !k.is_empty() && k != own && !entity.aliases.iter().any(|a| key(a) == k) {
                entity.aliases.push(name.clone());
            }
        }
        for fact in &more.facts {
            let same = |f: &Fact| key(&f.key) == key(&fact.key) && key(&f.value) == key(&fact.value);
            if !entity.facts.iter().any(same) {
                entity.facts.push(fact.clone());
            }
        }
        entity.quotes = some_of([std::mem::take(&mut entity.quotes), more.quotes.clone()].concat());
        if more.description.encode_utf16().count() > entity.description.encode_utf16().count() {
            entity.description = more.description.clone();
        }
        entity.gender = entity.gender.take().or(more.gender.clone());
        let kind = entity.kind.clone();
        self.typed.insert((kind.clone(), key(&more.name)), into);
        for name in more.names() {
            let k = key(name);
            let typed = (kind.clone(), k.clone());
            if was.is_some() && self.typed.get(&typed).copied() == was {
                self.typed.insert(typed.clone(), into);
            }
            let there = self.aliased.entry(typed).or_insert(into);
            if Some(*there) == was {
                *there = into;
            }
            let there = self.named.entry(k).or_insert(into);
            if Some(*there) == was {
                *there = into;
            }
        }
    }

    pub fn find(&self, name: &str) -> Option<&Entity> {
        self.entities[*self.named.get(&key(name))?].as_ref()
    }

    /// The relationships an entry is part of, each with who is at its other end, if there is an entry.
    pub fn links_of(&self, entity: &Entity) -> Vec<(&Relationship, Option<&Entity>)> {
        let mut own: Vec<String> = Vec::new();
        for name in entity.names().map(|n| key(n)) {
            if !own.contains(&name) {
                own.push(name);
            }
        }
        own.iter().filter_map(|n| self.ends.get(n)).flatten().filter_map(|&i| {
            let link = &self.relationships[i];
            let from = own.contains(&key(&link.source));
            (from != own.contains(&key(&link.target))).then(|| (link, self.find(if from { &link.target } else { &link.source })))
        }).collect()
    }

    /// This, and then what earlier books of the series tell of names that this book has nothing of. Their quotes and events
    /// point into those books, so they are left out.
    pub fn with_series(&self, earlier: &Data) -> Self {
        let mut all = self.clone();
        // One of them by a name of its own, not by another name that they share.
        let is_own = |e: &Entity| self.find(&e.name).is_some() || e.aliases.iter().any(|a| self.find(a).is_some_and(|o| key(&o.name) == key(a)));
        all.add(&Data { entities: earlier.entities.iter().filter(|e| !is_own(e)).cloned().collect(), relationships: earlier.relationships.clone(), events: Vec::new() });
        all
    }
}

/// What earlier books of a series say, each up to its end, in their order.
pub fn series(books: &[Kept]) -> Option<Data> {
    let all: Vec<Data> = books.iter().flat_map(|k| &k.batches).map(|b| Data {
        entities: b.data.entities.iter().map(|e| Entity { quotes: Vec::new(), ..e.clone() }).collect(),
        relationships: b.data.relationships.iter().map(|r| Relationship { quotes: Vec::new(), ..r.clone() }).collect(),
        events: Vec::new(),
    }).collect();
    let all = XRay::of(&all);
    (!all.is_empty()).then(|| Data { entities: all.entities().cloned().collect(), relationships: all.relationships, events: Vec::new() })
}

/// A quote or a mention in quotation marks, unless it begins with one of its own.
pub fn in_quotes(text: &str) -> String {
    if text.starts_with(QUOTED) { text.to_owned() } else { format!("“{text}”") }
}
const QUOTED: [char; 12] = ['“', '"', '‘', '\'', '«', '»', '„', '‚', '「', '『', '\u{201f}', '\u{201b}'];

/// Where a link in an entry leads: to another entry, or to a place in the book.
pub const TO_ENTRY: &str = "xray-entry:";
pub const TO_PLACE: &str = "xray-place:";

/// An entry as a dictionary shows it.
pub fn entry(xray: &XRay, entity: &Entity, said: impl Fn(&str) -> String) -> String {
    let mut out = format!("<h1>{}</h1>", escape(&entity.name));
    if !entity.aliases.is_empty() {
        out += &format!("<p class=\"text-sm faint\"><i>{}: {}</i></p>", escape(&said("Also known as")), escape(&entity.aliases.join(", ")));
    }
    if !entity.description.is_empty() {
        out += &format!("<p class=\"mt-2\">{}</p>", escape(&entity.description));
    }
    let mut lines: Vec<String> = entity.facts.iter().map(|f| format!("<li>{}: {}</li>", escape(&f.key), escape(&f.value))).collect();
    lines.extend(xray.links_of(entity).into_iter().map(|(link, other)| {
        let text = escape(&format!("{} · {} · {}", link.source, link.kind, link.target));
        match other {
            Some(other) => format!("<li><a href=\"{TO_ENTRY}{}\">{text}</a></li>", escape(&crate::web::encoded(&other.name))),
            None => format!("<li>{text}</li>"),
        }
    }));
    if !lines.is_empty() {
        out += &format!("<ul class=\"mt-2\">{}</ul>", lines.concat());
    }
    for quote in &entity.quotes {
        out += &format!("<p class=\"mt-2 text-sm faint\"><a style=\"color:inherit;text-decoration:none\" href=\"{TO_PLACE}{}\"><i>{}</i></a></p>", escape(&crate::web::encoded(&quote.cfi)), escape(&in_quotes(&quote.text)));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entity(name: &str, aliases: &[&str]) -> Entity {
        Entity { name: name.into(), kind: "character".into(), aliases: aliases.iter().map(|a| (*a).to_owned()).collect(), ..Entity::default() }
    }

    fn link(source: &str, target: &str) -> Relationship {
        Relationship { source: source.into(), target: target.into(), kind: "knows".into(), quotes: Vec::new() }
    }

    #[test]
    fn batches_become_one() {
        let quote = |n: &str| Quote { text: n.into(), cfi: String::new() };
        let first = Data { entities: vec![Entity { quotes: vec![quote("1")], ..entity("Alice", &["the girl"]) }, entity("Dinah", &["the girl"]), entity("Puss", &[])], relationships: vec![link("Alice", "Dinah")], events: vec![Event { summary: "e".into(), quotes: Vec::new() }] };
        let mut all = XRay::of([&first]);
        assert_eq!(all.entities().count(), 3, "a shared other name alone makes nobody one");
        all.add(&Data { entities: vec![Entity { description: "the cat".into(), quotes: vec![quote("9")], ..entity("DINAH", &["Puss"]) }, Entity { quotes: vec![quote("2"), quote("3"), quote("4")], ..entity(" alice ", &[]) }], relationships: vec![link("alice", "Puss"), link("Alice", "dinah")], events: Vec::new() });
        let names: Vec<_> = all.entities().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["Alice", "Dinah"], "named together, they are one");
        assert_eq!(all.find("puss").unwrap().description, "the cat");
        assert_eq!(all.find("Alice").unwrap().quotes.iter().map(|q| q.text.as_str()).collect::<Vec<_>>(), ["1", "3", "4"]);
        assert_eq!(all.links_of(all.find("Dinah").unwrap()).len(), 2);
        assert!(all.links_of(all.find("Dinah").unwrap()).iter().all(|l| l.1.unwrap().name == "Alice"));
        let earlier = Data { entities: vec![entity("Puss", &[]), entity("Hatter", &["the girl"])], ..Data::default() };
        assert_eq!(all.with_series(&earlier).entities().count(), 3);
        let html = entry(&all, all.find("Dinah").unwrap(), str::to_owned);
        assert!(html.contains("<a href=\"xray-entry:Alice\">Alice · knows · Dinah</a>"), "{html}");
    }

    #[test]
    fn only_what_was_read_counts() {
        let batch = |end: &str, position| Batch { position, end_cfi: end.into(), data: Data::default() };
        let kept = Kept { generation: 0, batches: vec![batch("epubcfi(/6/4!/4/2/1:5)", 1), batch("epubcfi(/6/8!/4/2/1:5)", 2)] };
        let by = |here| kept.read_by(here);
        assert_eq!((by(Some("epubcfi(/6/2!/4)")), by(Some("epubcfi(/6/4!/4/2/1:5)")), by(Some("epubcfi(/6/8!/4/2/1:4)")), by(None)), (0, 1, 1, 2));
    }
}
