//! EPUB CFIs as Readest (foliate-js) writes them, so positions and highlights can sync with it.
//! Offsets are UTF-16 code units, and a chunk of adjacent text nodes counts as one.

use blitz_dom::{BaseDocument, NodeId, node::NodeData};
use std::cmp::Ordering;

/// A place in a section's text: a text node (or element) and a byte offset in its content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Place {
    pub node: NodeId,
    pub offset: usize,
}

#[derive(Clone, Debug, PartialEq, Default)]
struct Step {
    index: usize,
    id: Option<String>,
    offset: Option<usize>,
}

pub fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if "^[](),;=".contains(c) {
            out.push('^');
        }
        out.push(c);
    }
    out
}

fn text(doc: &BaseDocument, id: NodeId) -> Option<&str> {
    match &doc.get_node(id)?.data {
        NodeData::Text(t) => Some(&t.content),
        _ => None,
    }
}

fn is_element(doc: &BaseDocument, id: NodeId) -> bool {
    doc.get_node(id).is_some_and(|n| n.is_element())
}

/// An element that was put around text here, and that no other app knows of.
fn is_skipped(doc: &BaseDocument, id: NodeId) -> bool {
    crate::dom::Dom(doc).attr(id, crate::marked::SKIP).is_some()
}

/// What is in an element, as if there were no such elements.
pub fn children(doc: &BaseDocument, id: NodeId) -> Vec<NodeId> {
    let mut out = Vec::new();
    for &c in doc.get_node(id).map_or(&[][..], |n| &n.children) {
        if is_skipped(doc, c) {
            out.extend(children(doc, c));
        } else if crate::dom::Dom(doc).attr(c, crate::marked::INERT).is_none() {
            out.push(c);
        }
    }
    out
}

fn utf16(s: &str) -> usize {
    s.encode_utf16().count()
}

/// The byte offset of UTF-16 offset `at` in `s`, clamped to its end.
fn byte_at(s: &str, at: usize) -> usize {
    let mut units = 0;
    for (i, c) in s.char_indices() {
        if units >= at {
            return i;
        }
        units += c.len_utf16();
    }
    s.len()
}

fn steps(doc: &BaseDocument, place: Place) -> Option<Vec<Step>> {
    let html = doc.root_element().id;
    let mut out = Vec::new();
    let mut id = place.node;
    while id != html {
        let node = doc.get_node(id)?;
        let mut parent = node.parent?;
        while is_skipped(doc, parent) {
            parent = doc.get_node(parent)?.parent?;
        }
        let all = children(doc, parent);
        let at = all.iter().position(|&c| c == id)?;
        let before = &all[..at];
        let elements = before.iter().filter(|&&c| is_element(doc, c)).count();
        out.push(if let Some(content) = text(doc, id) {
            let chunk: usize = before
                .iter()
                .rev()
                .take_while(|&&c| !is_element(doc, c))
                .filter_map(|&c| text(doc, c))
                .map(utf16)
                .sum();
            let offset = chunk + utf16(&content[..place.offset.min(content.len())]);
            Step { index: 2 * elements + 1, id: None, offset: Some(offset) }
        } else {
            let id = node.element_data()?.id.as_ref().map(|a| a.to_string());
            Step { index: 2 * (elements + 1), id, offset: None }
        });
        id = parent;
    }
    out.reverse();
    Some(out)
}

fn write(steps: &[Step]) -> String {
    let mut out = String::new();
    for s in steps {
        out += &format!("/{}", s.index);
        if let Some(id) = &s.id {
            out += &format!("[{}]", escape(id));
        }
        if let Some(offset) = s.offset {
            out += &format!(":{offset}");
        }
    }
    out
}

/// The CFI of `start..end` in the section whose package steps are `base` (`/6/4`).
pub fn range(doc: &BaseDocument, base: &str, start: Place, end: Place) -> Option<String> {
    let (a, b) = (steps(doc, start)?, steps(doc, end)?);
    let zero = |s: &Step| s.offset.unwrap_or(0) == 0;
    let shared = a.iter().zip(&b).take_while(|(x, y)| x.index == y.index && zero(x) && zero(y)).count();
    Some(format!("epubcfi({base}!{},{},{})", write(&a[..shared]), write(&a[shared..]), write(&b[shared..])))
}

pub fn point(doc: &BaseDocument, base: &str, place: Place) -> Option<String> {
    Some(format!("epubcfi({base}!{})", write(&steps(doc, place)?)))
}

fn parse_steps(s: &str) -> Vec<Step> {
    let mut out: Vec<Step> = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        let mut number = || {
            let mut n = 0usize;
            while let Some(d) = chars.peek().and_then(|c| c.to_digit(10)) {
                n = n.saturating_mul(10).saturating_add(d as usize);
                chars.next();
            }
            n
        };
        match c {
            '/' => {
                let index = number();
                out.push(Step { index, ..Step::default() });
            }
            ':' => {
                let offset = number();
                if let Some(last) = out.last_mut() {
                    last.offset = Some(offset);
                }
            }
            '[' => {
                let (mut value, mut in_id) = (String::new(), true);
                while let Some(c) = chars.next() {
                    match c {
                        '^' => value.extend(chars.next()),
                        ']' => break,
                        ',' | ';' => in_id = false, // text assertions and side bias
                        _ if in_id => value.push(c),
                        _ => {}
                    }
                }
                // After an offset the brackets hold a text assertion, not an id.
                if let Some(last) = out.last_mut().filter(|l| l.offset.is_none() && !value.is_empty()) {
                    last.id = Some(value);
                }
            }
            _ => {}
        }
    }
    out
}

/// Splits at `at` outside `[...]`, where `^` escapes.
fn split(s: &str, at: char) -> Vec<&str> {
    let (mut out, mut from, mut depth, mut escaped) = (Vec::new(), 0, 0, false);
    for (i, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '^' => escaped = true,
            '[' => depth += 1,
            ']' => depth -= 1,
            c if c == at && depth == 0 => {
                out.push(&s[from..i]);
                from = i + c.len_utf8();
            }
            _ => {}
        }
    }
    out.push(&s[from..]);
    out
}

fn inner(cfi: &str) -> &str {
    cfi.strip_prefix("epubcfi(").and_then(|c| c.strip_suffix(')')).unwrap_or(cfi)
}

/// Which spine item a CFI is in, from 0. Reads the second package step: ids may be left out.
pub fn section(cfi: &str) -> Option<usize> {
    let package = parse_steps(split(split(inner(cfi), ',')[0], '!')[0]);
    (package.get(1)?.index / 2).checked_sub(1)
}

/// Which place comes first in the book; for ranges, by their starts and then their ends.
pub fn compare(a: &str, b: &str) -> Ordering {
    Ends::of(a).compare(&Ends::of(b))
}

/// Where a CFI is, to be compared with many others.
pub struct Ends {
    start: Vec<Vec<Step>>,
    end: Vec<Vec<Step>>,
}

impl Ends {
    pub fn of(cfi: &str) -> Self {
        let parts = split(inner(cfi), ',');
        let whole = |end: Option<&&str>| {
            let cfi = format!("{}{}", parts[0], end.unwrap_or(&""));
            split(&cfi, '!').into_iter().map(parse_steps).collect::<Vec<_>>()
        };
        Self { start: whole(parts.get(1)), end: whole(parts.get(2).or(parts.get(1))) }
    }

    pub fn compare(&self, other: &Self) -> Ordering {
        order(&self.start, &other.start).then_with(|| order(&self.end, &other.end))
    }
}

fn order(a: &[Vec<Step>], b: &[Vec<Step>]) -> Ordering {
    for i in 0..a.len().max(b.len()) {
        let (a, b) = (a.get(i).map_or(&[][..], |s| s), b.get(i).map_or(&[][..], |s| s));
        let by_offset = match (a.last().and_then(|s| s.offset), b.last().and_then(|s| s.offset)) {
            (Some(a), Some(b)) => a.cmp(&b),
            _ => Ordering::Equal,
        };
        let order = a.iter().map(|s| s.index).cmp(b.iter().map(|s| s.index)).then(by_offset);
        if order.is_ne() {
            return order;
        }
    }
    Ordering::Equal
}

/// Where a range starts.
pub fn start(cfi: &str) -> String {
    let parts = split(inner(cfi), ',');
    format!("epubcfi({}{})", parts[0], parts.get(1).unwrap_or(&""))
}

/// The places a CFI names in its section's document. A point is a range of nothing.
pub fn find(doc: &BaseDocument, cfi: &str) -> Option<(Place, Place)> {
    let parts = split(inner(cfi), ',');
    let parent = parse_steps(split(parts[0], '!').get(1)?);
    let join = |more: &str| {
        let steps: Vec<_> = parent.iter().cloned().chain(parse_steps(more)).collect();
        locate(doc, &steps)
    };
    match parts[..] {
        [_, start, end] => Some((join(start)?, join(end)?)),
        _ => join("").map(|p| (p, p)),
    }
}

/// The text between two places.
pub fn between(doc: &BaseDocument, a: Place, b: Place) -> String {
    let (mut out, mut inside) = (String::new(), false);
    let mut stack = vec![doc.root_element().id];
    while let Some(id) = stack.pop() {
        let from = if id == a.node { a.offset } else { 0 };
        inside |= id == a.node;
        if inside && let Some(t) = text(doc, id) {
            let to = if id == b.node { b.offset } else { t.len() };
            out += t.get(from..to).unwrap_or_default();
        }
        if id == b.node {
            break;
        }
        stack.extend(doc.get_node(id).into_iter().flat_map(|n| n.children.iter().rev()));
    }
    out
}

fn locate(doc: &BaseDocument, steps: &[Step]) -> Option<Place> {
    let mut node = doc.root_element().id;
    for (i, step) in steps.iter().enumerate() {
        // An id finds its element even where the book around it has changed.
        if let Some(found) = step.id.as_deref().and_then(|id| doc.get_element_by_id(id)) {
            node = found;
            continue;
        }
        let children = children(doc, node);
        if step.index % 2 == 0 {
            node = *children.iter().filter(|&&c| is_element(doc, c)).nth((step.index / 2).checked_sub(1)?)?;
            continue;
        }
        let mut seen = 0;
        let chunk = children.iter().filter(|&&c| {
            seen += usize::from(is_element(doc, c));
            seen == step.index / 2 && text(doc, c).is_some()
        });
        let mut offset = steps.get(i)?.offset.unwrap_or(0);
        let mut last = None;
        for &id in chunk {
            let content = text(doc, id)?;
            let length = utf16(content);
            if offset <= length {
                return Some(Place { node: id, offset: byte_at(content, offset) });
            }
            offset -= length;
            last = Some(Place { node: id, offset: content.len() });
        }
        return last.or(Some(Place { node, offset: 0 }));
    }
    Some(Place { node, offset: 0 })
}
