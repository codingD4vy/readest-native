//! Two copies of a drawing as one, stroke by stroke (Readest's inkMerge.ts and spreadInk.ts). A
//! stroke says when it last changed, and the drawing when a stroke was erased: in whatever order
//! copies meet, here or on the server, they end up the same. A copy without `inkMeta` is from an
//! app that keeps a drawing whole: when it is the later one, what it doesn't have was erased.

use crate::{
    ink::{Dot, bounds, round, union},
    library::{Note, now},
    section::Rect,
};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub const INK: &str = "ink";
pub const META: &str = "inkMeta";

/// Numbers as JavaScript writes them, so that data is the same wherever it was: 1, not 1.0.
fn plain(v: &Value) -> Value {
    match v {
        Value::Number(n) => match n.as_f64() {
            Some(f) if n.is_f64() && f.fract() == 0.0 && f.abs() < 9e15 => (f as i64).into(),
            _ => v.clone(),
        },
        Value::Array(all) => all.iter().map(plain).collect(),
        // A key with nothing is as good as none; which are first doesn't matter.
        Value::Object(all) => all.iter().map(|(k, v)| (k.clone(), plain(v))).collect(),
        _ => v.clone(),
    }
}

fn number(v: Option<&Value>) -> Option<u64> {
    v?.as_f64().filter(|v| *v >= 0.0).map(|v| v as u64)
}

fn id(stroke: &Value) -> &str {
    stroke["id"].as_str().unwrap_or_default()
}

/// When a stroke was drawn or changed; 0 for one from before that was kept.
fn at(stroke: &Value) -> u64 {
    number(stroke.get("t")).unwrap_or(0)
}

fn sorted(stroke: &Value) -> String {
    let all: BTreeMap<&String, &Value> = stroke.as_object().into_iter().flatten().collect();
    json!(all.into_iter().collect::<Vec<_>>()).to_string()
}

fn is_later(a: &Value, b: &Value) -> bool {
    let own_page = |s: &Value| s.get("space").is_some_and(|v| v.as_str().is_some_and(|s| !s.is_empty()));
    match (at(a), at(b), own_page(a), own_page(b)) {
        (x, y, ..) if x != y => x > y,
        // Old ink given its own page isn't changed by that.
        (_, _, x, y) if x != y => x,
        // At the same time: any rule will do, as long as it is this one everywhere.
        _ => a != b && sorted(a) > sorted(b),
    }
}

/// What a drawing keeps beside its strokes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    /// When each erased stroke was erased.
    pub erased: BTreeMap<String, u64>,
    /// When all of it was last deleted; strokes no later are gone.
    pub cleared: u64,
    /// The width a note in the margin is wrapped to, in lines, and when that was set.
    pub wrap: Option<(f64, u64)>,
    /// How high the page is to its width.
    pub ratio: Option<f64>,
}

impl Meta {
    pub fn of(note: &Note) -> Self {
        let Some(meta) = note.rest.get(META) else { return Self::default() };
        let erased = meta.get("erased").and_then(Value::as_object).into_iter().flatten();
        Self {
            erased: erased.filter_map(|(id, at)| Some((id.clone(), number(Some(at))?))).collect(),
            cleared: number(meta.get("cleared")).unwrap_or(0),
            wrap: meta.get("wrap").and_then(|w| Some((w.get("width")?.as_f64()?, number(w.get("t"))?))),
            ratio: meta.get("ratio").and_then(Value::as_f64).filter(|r| *r != 0.0),
        }
    }

    pub fn write(&self) -> Value {
        let mut out = Map::new();
        if let Some((width, t)) = self.wrap {
            out.insert("wrap".into(), json!({ "width": width, "t": t }));
        }
        if let Some(ratio) = self.ratio {
            out.insert("ratio".into(), json!(ratio));
        }
        if !self.erased.is_empty() {
            out.insert("erased".into(), json!(self.erased));
        }
        if self.cleared > 0 {
            out.insert("cleared".into(), json!(self.cleared));
        }
        plain(&out.into())
    }
}

#[derive(Clone, Default, PartialEq)]
struct State {
    ink: Vec<Value>,
    meta: Meta,
}

fn strokes(note: &Note) -> Option<Vec<Value>> {
    note.rest.get(INK)?.as_array().map(|all| all.iter().map(plain).collect())
}

/// A copy as what was done to its strokes. A drawing deleted from a list still has them.
fn state(note: &Note) -> State {
    let (ink, mut meta) = (strokes(note).unwrap_or_default(), Meta::of(note));
    if let Some(at) = note.deleted_at.filter(|_| !has_meta(note) || !ink.is_empty()) {
        meta.cleared = meta.cleared.max(at);
    }
    State { ink, meta }
}

fn has_meta(note: &Note) -> bool {
    note.rest.get(META).is_some_and(|m| !m.is_null())
}

/// The later copy, of an app that keeps a drawing whole, as what it changed in the other one.
fn edits(note: &Note, known: &State) -> State {
    if note.deleted_at.is_some() {
        return state(note);
    }
    let now = note.changed_at();
    let mut left: BTreeMap<&str, &Value> = known.ink.iter().map(|s| (id(s), s)).collect();
    let ink = strokes(note).unwrap_or_else(|| known.ink.clone()).into_iter().map(|mut stroke| {
        let same = match left.remove(id(&stroke)) {
            Some(old) => *old == stroke,
            None => {
                let gone = known.meta.erased.get(id(&stroke)).copied().max(Some(known.meta.cleared).filter(|c| *c > 0));
                number(stroke.get("t")) > gone
            }
        };
        if !same && let Some(s) = stroke.as_object_mut() {
            s.insert("t".into(), now.into());
        }
        stroke
    }).collect();
    let erased = left.into_iter().map(|(id, s)| (id.to_owned(), now.max(at(s)))).collect();
    State { ink, meta: Meta { erased, ..Meta::default() } }
}

fn join(copies: &[&State]) -> State {
    let mut ink: BTreeMap<&str, &Value> = BTreeMap::new();
    let mut meta = Meta::default();
    for copy in copies {
        for stroke in &copy.ink {
            if ink.get(id(stroke)).is_none_or(|other| is_later(stroke, other)) {
                ink.insert(id(stroke), stroke);
            }
        }
        for (id, at) in &copy.meta.erased {
            let known = meta.erased.entry(id.clone()).or_default();
            *known = (*known).max(*at);
        }
        meta.cleared = meta.cleared.max(copy.meta.cleared);
        if let Some(wrap) = copy.meta.wrap.filter(|w| meta.wrap.is_none_or(|k| w.1 > k.1 || w.1 == k.1 && w.0 > k.0)) {
            meta.wrap = Some(wrap);
        }
        meta.ratio = meta.ratio.or(copy.meta.ratio);
    }
    ink.retain(|id, s| meta.erased.get(*id).is_none_or(|e| at(s) > *e) && (meta.cleared == 0 || at(s) > meta.cleared));
    // What the deletion of all covers, or a later change undid, says nothing more.
    let cleared = meta.cleared;
    meta.erased.retain(|id, at| *at > cleared && !ink.contains_key(&**id));
    State { ink: ink.into_values().cloned().collect(), meta }
}

/// Whether the second copy of a note is the later one. A tie goes to a deletion.
pub fn wins(here: &Note, coming: &Note) -> bool {
    let (ours, theirs) = (here.changed_at(), coming.changed_at());
    theirs > ours || theirs == ours && coming.deleted_at.is_some() && here.deleted_at.is_none()
}

/// One drawing out of two copies of it. It keeps the time of a copy that had all of it already,
/// and gets a new one if neither did, so that sync passes it on.
pub fn merge(a: &Note, b: &Note) -> Note {
    let (winner, loser) = if wins(a, b) { (b, a) } else { (a, b) };
    let mut out = winner.over(loser);
    if !has_meta(winner) && !has_meta(loser) {
        return out;
    }
    let at = winner.changed_at();
    let older = join(&[&state(loser)]);
    let newer = if has_meta(winner) || at == loser.changed_at() { state(winner) } else { edits(winner, &older) };
    let all = join(&[&newer, &older]);
    let gone = all.ink.is_empty();
    let whole = [(winner, &newer), (loser, &older)].into_iter().find(|(note, state)| note.changed_at() == at && note.deleted_at.is_some() == gone && join(&[state]) == all).map(|w| w.0);
    let stamp = now().max(at + 1);
    out.updated_at = whole.map_or(stamp, |n| n.updated_at);
    out.deleted_at = gone.then(|| whole.and_then(|n| n.deleted_at).or(winner.deleted_at).unwrap_or(stamp));
    out.rest.insert(INK.into(), all.ink.into());
    out.rest.insert(META.into(), all.meta.write());
    out
}

/// Ink from before strokes said which page they are on, when two pages show side by side: what was
/// drawn on the page being read was over both of them as one, and each stroke of it goes to the page
/// it is over. That of the other page stays as it shows there. Nothing gets a new time, as another
/// device may have erased or moved it since.
pub fn split(notes: &mut [Note], current: usize, pages: &[(usize, Rect)], cfi_of: impl Fn(usize) -> String) -> bool {
    let Some(both) = pages.iter().map(|p| p.1).reduce(union) else { return false };
    let wide = |r: &Rect| (f64::from(r.x), f64::from(r.y), f64::from(r.width), f64::from(r.height));
    let (left, top, width, height) = wide(&both);
    let mut any = false;
    for note in notes.iter_mut().filter(|n| n.kind == INK && n.deleted_at.is_none()) {
        let first = crate::cfi::section(&note.cfi);
        let page_of = |s: &Value| number(s.get("page")).map(|p| p as usize).or(first);
        let is_old = |s: &Value| s.get("space").is_none() && page_of(s).is_some_and(|p| pages.iter().any(|q| q.0 == p));
        let Some(ink) = note.rest.get_mut(INK).and_then(Value::as_array_mut).filter(|ink| ink.iter().any(is_old)) else { continue };
        any = true;
        for stroke in ink.iter_mut().filter(|s| is_old(s)) {
            let page = page_of(stroke);
            let Some(fields) = stroke.as_object_mut() else { continue };
            fields.insert("space".into(), "page".into());
            let dots = fields.get("points").and_then(|p| <Vec<Dot> as serde::Deserialize>::deserialize(p).ok()).filter(|d| !d.is_empty() && page == Some(current));
            let Some(dots) = dots else { continue };
            let b = bounds(&dots);
            let middle = left + f64::from(b.x + b.width / 2.0) * width;
            let off = |r: &Rect| { let (x, _, w, _) = wide(r); (middle - x - w / 2.0).abs() - w / 2.0 };
            let Some((page, rect)) = pages.iter().min_by(|a, b| off(&a.1).total_cmp(&off(&b.1))) else { continue };
            let (x, y, w, h) = wide(rect);
            let dots = dots.into_iter().map(|d| Dot { x: (left + d.x * width - x) / w, y: (top + d.y * height - y) / h, ..d }).collect();
            let pen = fields.get("width").and_then(Value::as_f64).unwrap_or(0.0) * width / w;
            fields.insert("page".into(), (*page).into());
            fields.insert("width".into(), json!(pen));
            fields.insert("points".into(), json!(round(dots)));
        }
        let first = ink.first().and_then(page_of).unwrap_or(current);
        let meta = Meta::of(note).write();
        note.rest.insert(META.into(), meta);
        note.page = Some(first as f64 + 1.0);
        note.cfi = cfi_of(first);
        note.touch();
    }
    any
}

/// The drawings in a backup of Readest's, which has them beside the config in a file of their own,
/// with the points packed as a source map's numbers are.
pub fn unpack(text: &[u8]) -> Option<Vec<Note>> {
    let mut all: Value = serde_json::from_slice(text).ok()?;
    let notes = all.get_mut("notes")?.as_array_mut()?;
    for stroke in notes.iter_mut().filter_map(|n| n.get_mut(INK)?.as_array_mut()).flatten() {
        if let Some(packed) = stroke["points"].as_str() {
            stroke["points"] = json!(dots(packed)?);
        }
    }
    notes.iter().map(|n| <Note as serde::Deserialize>::deserialize(n).ok()).collect()
}

/// Each number is how far it is from that of the dot before, five bits to a letter.
fn dots(packed: &str) -> Option<Vec<Dot>> {
    const LETTERS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let (size, rest) = packed.as_bytes().split_first()?;
    let size = usize::from(size.checked_sub(b'0')?);
    let (mut numbers, mut last) = (Vec::new(), [0_i64; 3]);
    let (mut value, mut shift) = (0_i64, 0);
    for letter in rest {
        let digit = LETTERS.iter().position(|l| l == letter)? as i64;
        value |= (digit & 31) << shift;
        shift += 5;
        if digit & 32 != 0 {
            if shift > 40 { return None }
            continue;
        }
        let axis = numbers.len() % size.clamp(2, 3);
        last[axis] += if value & 1 == 1 { -(value + 1) / 2 } else { value / 2 };
        numbers.push(last[axis] as f64 / [1e4, 1e4, 100.0][axis]);
        (value, shift) = (0, 0);
    }
    ((2..=3).contains(&size) && shift == 0 && numbers.len() % size == 0).then(|| numbers.chunks(size).map(|n| n.to_vec().into()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stroke(id: &str, t: u64, color: &str) -> Value {
        let mut s = json!({ "id": id, "color": color, "width": 0.004, "points": [[0.1, 0.2]] });
        if t > 0 { s["t"] = t.into() }
        s
    }

    fn drawing(ink: Vec<Value>, at: u64, meta: Option<Value>, deleted_at: Option<u64>) -> Note {
        let mut note = Note { id: "ink-1".into(), kind: INK.into(), cfi: "epubcfi(/6/8!/4/2)".into(), created_at: 1, updated_at: at, deleted_at, ..Note::default() };
        note.rest.insert(INK.into(), ink.into());
        note.rest.extend(meta.map(|m| (META.into(), m)));
        note
    }

    fn some(ink: &[(&str, u64)], at: u64) -> Note {
        drawing(ink.iter().map(|(id, t)| stroke(id, *t, "#000")).collect(), at, Some(json!({})), None)
    }

    fn ids(note: &Note) -> Vec<&str> {
        note.rest[INK].as_array().unwrap().iter().map(id).collect()
    }

    /// Those of Readest's inkMerge.test.ts.
    #[test]
    fn two_copies_are_one() {
        let both = merge(&some(&[("s1", 5), ("s2", 10)], 10), &some(&[("s1", 5), ("s3", 12)], 12));
        assert_eq!(ids(&both), ["s1", "s2", "s3"]);
        assert!(both.updated_at > 12, "neither had all of it: it is to be sent");

        let red = drawing(vec![stroke("s1", 20, "#f00")], 20, Some(json!({})), None);
        let green = drawing(vec![stroke("s1", 10, "#0f0")], 30, Some(json!({})), None);
        for both in [merge(&red, &green), merge(&green, &red)] {
            assert_eq!(both.rest[INK][0]["color"], "#f00", "the later change of a stroke");
        }

        let erased = drawing(vec![], 20, Some(json!({ "erased": { "s1": 20, "s2": 20 } })), None);
        assert_eq!(ids(&merge(&erased, &some(&[("s1", 5), ("s2", 25)], 25))), ["s2"], "one came back since");

        // Deleted from a list, it still has its strokes.
        let deleted = Note { deleted_at: Some(20), ..some(&[("s1", 5)], 5) };
        let both = merge(&deleted, &some(&[("s1", 5), ("s2", 25)], 25));
        assert_eq!((ids(&both), both.deleted_at), (vec!["s2"], None));
        assert_eq!(ids(&merge(&both, &some(&[("s0", 3)], 3))), ["s2"]);
        assert_eq!(merge(&some(&[("s1", 5), ("s3", 15)], 15), &deleted).deleted_at, Some(20));

        let half = |left, gone: &str, at: u64| drawing(vec![stroke(left, 1, "#000")], at, Some(json!({ "erased": { gone: at } })), None);
        let both = merge(&half("s2", "s1", 20), &half("s1", "s2", 22));
        assert!(ids(&both).is_empty() && both.deleted_at.is_some(), "each erased a half");

        let all = some(&[("s2", 12), ("s1", 5)], 12);
        assert_eq!(merge(&some(&[("s1", 5)], 10), &all).updated_at, 12, "one had all of it");
        let gone = merge(&all, &Note { deleted_at: Some(30), ..all.clone() });
        assert_eq!((gone.updated_at, gone.deleted_at), (12, Some(30)));

        let wide = |w: u32| drawing(vec![stroke("s1", 5, "#000")], 10, Some(json!({ "wrap": { "width": w, "t": 10 } })), None);
        assert_eq!(merge(&wide(4), &wide(8)).rest[META], merge(&wide(8), &wide(4)).rest[META]);
        // As the cloud gives it back: 1 for 1.0.
        let ours = drawing(vec![json!({ "id": "s1", "points": [[1.0, 0.5]], "t": 5 })], 10, Some(json!({})), None);
        let theirs = drawing(vec![json!({ "id": "s1", "points": [[1, 0.5]], "t": 5 })], 10, Some(json!({})), None);
        assert_eq!(merge(&ours, &theirs).updated_at, 10);
    }

    #[test]
    fn with_an_app_that_keeps_it_whole() {
        let old = |ink: Vec<Value>, at| drawing(ink, at, None, None);
        let both = merge(&old(vec![stroke("s1", 0, "#000")], 10), &old(vec![stroke("s2", 0, "#000")], 12));
        assert_eq!((ids(&both), both.updated_at, both.rest.contains_key(META)), (vec!["s2"], 12, false));

        let mut ours = some(&[("s1", 5), ("s2", 6)], 10);
        ours.rest.insert(META.into(), json!({ "erased": { "s0": 3 } }));
        let both = merge(&ours, &old(vec![stroke("s1", 5, "#f00")], 20));
        assert_eq!(both.rest[INK], json!([stroke("s1", 20, "#f00")]));
        assert_eq!(both.rest[META]["erased"], json!({ "s0": 3, "s2": 20 }));
        assert_eq!(ids(&merge(&some(&[("s1", 5), ("s2", 6), ("s3", 21)], 21), &both)), ["s1", "s3"]);

        let (ours, theirs) = (some(&[("s1", 5)], 10), old(vec![stroke("s2", 0, "#000")], 30));
        let deleted = Note { deleted_at: Some(20), ..ours.clone() };
        assert_eq!(ids(&merge(&merge(&ours, &theirs), &deleted)), ["s2"]);
        assert_eq!(ids(&merge(&merge(&ours, &deleted), &theirs)), ["s2"]);

        let ours = drawing(vec![stroke("s1", 5, "#000")], 20, Some(json!({ "erased": { "s2": 15 } })), None);
        assert_eq!(ids(&merge(&ours, &old(vec![stroke("s2", 0, "#000"), stroke("s3", 0, "#000")], 10))), ["s1", "s3"]);
    }

    #[test]
    fn old_ink_over_two_pages_goes_to_the_page_it_is_over() {
        let old = |id: &str, x: f64, page: usize| json!({ "id": id, "color": "#000", "width": 0.004, "page": page, "points": [[x, 0.5], [x + 0.1, 0.5]] });
        let rect = |x| Rect { x, y: 0.0, width: 500.0, height: 800.0 };
        let mut notes = vec![drawing(vec![old("s1", 0.1, 2), old("s2", 0.7, 2)], 10, None, None), drawing(vec![old("s3", 0.7, 3)], 10, None, None)];
        assert!(split(&mut notes, 2, &[(2, rect(0.0)), (3, rect(500.0))], |i| format!("page {i}")));
        let at = |n: usize, s: usize| { let s = &notes[n].rest[INK][s]; (s["page"].as_u64().unwrap(), s["points"][0][0].as_f64().unwrap(), s["width"].as_f64().unwrap()) };
        assert_eq!((at(0, 0), at(0, 1), at(1, 0)), ((2, 0.2, 0.008), (3, 0.4, 0.008), (3, 0.7, 0.004)));
        assert_eq!((&*notes[0].cfi, notes[0].page, notes[0].rest[INK][0]["space"].as_str()), ("page 2", Some(3.0), Some("page")));
        assert!(!split(&mut notes, 2, &[(2, rect(0.0)), (3, rect(500.0))], |i| format!("page {i}")), "once");
    }

    #[test]
    fn points_packed_by_readest() {
        // Its packPoints of [[0.1, 0.2, 0.5], [0.1001, 0.1999, 0.52], [-0.5, 1, 0]].
        let packed = "3w-Bg9DkDCBEh3Li0PnD";
        let there: Vec<Vec<f64>> = dots(packed).unwrap().into_iter().map(Vec::from).collect();
        assert_eq!(there, [[0.1, 0.2, 0.5], [0.1001, 0.1999, 0.52], [-0.5, 1.0, 0.0]]);
        assert!(dots("2g").is_none() && dots("").is_none() && dots("2A").is_none());
    }

    /// Against its own code: `INK_CASES` is a file of copies and what it makes of them, at the time 1000.
    #[test]
    fn as_readest_merges() {
        let Some(cases) = std::env::var_os("INK_CASES") else { return };
        let cases: Value = serde_json::from_slice(&std::fs::read(cases).unwrap()).unwrap();
        let note = |v: &Value| <Note as serde::Deserialize>::deserialize(v).unwrap();
        for case in cases["merges"].as_array().unwrap() {
            let mut ours = merge(&note(&case["a"]), &note(&case["b"]));
            if ours.updated_at > 1000 { ours.updated_at = 1000 }
            ours.deleted_at = ours.deleted_at.map(|t| t.min(1000));
            ours.rest.iter_mut().for_each(|(_, v)| *v = plain(v));
            assert_eq!(ours, note(&case["out"]), "{case:#}");
        }
    }
}
