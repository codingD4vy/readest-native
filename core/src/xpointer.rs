//! Places as KOReader has them (`/body/DocFragment[3]/body/div/p[2]/text().17`), made of ours and
//! found again: after Readest's utils/xcfi.ts. White space in a row counts as one letter there, and
//! one tag among its like has no number.

use crate::{cfi::{Place, children}, dom::Dom};
use blitz_dom::{NodeId, node::NodeData};

fn text<'a>(dom: Dom<'a>, n: NodeId) -> Option<&'a str> {
    match &dom.0.get_node(n)?.data {
        NodeData::Text(t) => Some(&t.content),
        _ => None,
    }
}

fn body(dom: Dom) -> Option<NodeId> {
    dom.children(dom.0.root_element().id).find(|&n| dom.tag(n) == "body")
}

/// White space is as it is in these.
fn is_kept(dom: Dom, n: NodeId) -> bool {
    dom.up(n).any(|n| ["pre", "code", "listing", "plaintext", "xmp", "textarea"].contains(&dom.tag(n)))
}

const BLOCKS: [&str; 24] = [
    "body", "div", "p", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "dl", "dt", "dd", "blockquote", "pre", "section", "article", "aside", "figure", "table", "td", "th",
];

/// The texts of an element, those with nothing between them as one. White space before the first element isn't one.
fn runs(dom: Dom, n: NodeId) -> Vec<Vec<NodeId>> {
    let (mut out, mut open): (Vec<Vec<NodeId>>, bool) = (Vec::new(), false);
    let mut leading = false;
    for (i, c) in children(dom.0, n).into_iter().enumerate() {
        match text(dom, c) {
            Some("") => {}
            Some(_) if open => out.last_mut().expect("an open run").push(c),
            Some(_) => {
                leading |= i == 0;
                out.push(vec![c]);
                open = true;
            }
            None => open = false,
        }
    }
    let blank = |run: &Vec<NodeId>| run.iter().all(|&t| text(dom, t).unwrap_or_default().chars().all(|c| c.is_ascii_whitespace()));
    if leading && BLOCKS.contains(&dom.tag(n)) && !is_kept(dom, n) && out.first().is_some_and(blank) {
        out.remove(0);
    }
    out
}

/// How many letters KOReader counts in a text up to a byte of it.
fn count(text: &str, upto: usize, kept: bool) -> usize {
    let mut before = false;
    text.char_indices().take_while(|(i, _)| *i < upto).filter(|(_, c)| {
        let space = c.is_ascii_whitespace();
        !(std::mem::replace(&mut before, space) && space && !kept)
    }).count()
}

/// The byte where so many letters are before.
fn byte(text: &str, letters: usize, kept: bool) -> usize {
    let (mut before, mut seen) = (false, 0);
    for (i, c) in text.char_indices() {
        let space = c.is_ascii_whitespace();
        if std::mem::replace(&mut before, space) && space && !kept {
            continue;
        }
        if seen == letters {
            return i;
        }
        seen += 1;
    }
    text.len()
}

fn path(dom: Dom, section: usize, mut n: NodeId) -> Option<String> {
    let (body, mut parts) = (body(dom)?, Vec::new());
    while n != body {
        let mut parent = dom.0.get_node(n)?.parent?;
        while dom.attr(parent, crate::marked::SKIP).is_some() {
            parent = dom.0.get_node(parent)?.parent?;
        }
        if dom.attr(n, crate::marked::SKIP).is_none() {
            let tag = dom.tag(n);
            let alike: Vec<NodeId> = children(dom.0, parent).into_iter().filter(|&c| dom.tag(c) == tag).collect();
            let tag = tag.to_lowercase();
            parts.push(if alike.len() == 1 { tag } else { format!("{tag}[{}]", alike.iter().position(|&c| c == n)? + 1) });
        }
        n = parent;
    }
    parts.push(format!("/body/DocFragment[{}]/body", section + 1));
    parts.reverse();
    Some(parts.join("/"))
}

pub fn write(dom: Dom, section: usize, place: Place) -> Option<String> {
    let Some(_) = text(dom, place.node) else { return path(dom, section, place.node) };
    let mut parent = dom.0.get_node(place.node)?.parent?;
    while dom.attr(parent, crate::marked::SKIP).is_some() {
        parent = dom.0.get_node(parent)?.parent?;
    }
    let base = path(dom, section, parent)?;
    let runs = runs(dom, parent);
    let Some(k) = runs.iter().position(|r| r.contains(&place.node)) else { return Some(base) };
    let before: usize = runs[k].iter().take_while(|&&t| t != place.node).map(|&t| text(dom, t).map_or(0, str::len)).sum();
    let all: String = runs[k].iter().filter_map(|&t| text(dom, t)).collect();
    let at = count(&all, before + place.offset, is_kept(dom, parent));
    Some(if runs.len() == 1 { format!("{base}/text().{at}") } else { format!("{base}/text()[{}].{at}", k + 1) })
}

/// Which chapter a place is in, from 0.
pub fn section(pointer: &str) -> Option<usize> {
    let rest = pointer.strip_prefix("/body/DocFragment")?;
    match rest.strip_prefix('[') {
        Some(n) => n.split(']').next()?.parse::<usize>().ok()?.checked_sub(1),
        None => Some(0),
    }
}

pub fn find(dom: Dom, pointer: &str) -> Option<Place> {
    let rest = pointer.strip_prefix("/body/DocFragment")?;
    let rest = rest.split_once(']').map_or(rest, |r| if rest.starts_with('[') { r.1 } else { rest });
    let mut at = body(dom)?;
    let mut end = None;
    for part in rest.split('/').filter(|p| !p.is_empty()).skip(1) {
        // `p[2]`, `p`, `text()[2].17`, `p[2].17`.
        let (name, offset) = part.rsplit_once('.').and_then(|(n, o)| Some((n, Some(o.parse::<usize>().ok()?)))).unwrap_or((part, None));
        let (tag, number) = match name.split_once('[') {
            Some((tag, n)) => (tag, n.strip_suffix(']')?.parse::<usize>().ok()?.max(1)),
            None => (name, 0),
        };
        if tag == "text()" {
            end = Some((number, offset.unwrap_or(0)));
            break;
        }
        at = children(dom.0, at).into_iter().filter(|&c| dom.tag(c).eq_ignore_ascii_case(tag)).nth(number.saturating_sub(1))?;
        if let Some(offset) = offset {
            // In all of its text.
            let mut left = offset;
            for (n, t) in dom.texts(at) {
                let long = t.chars().count();
                if left <= long {
                    return Some(Place { node: n, offset: byte(t, left, true) });
                }
                left -= long;
            }
        }
    }
    let Some((number, letters)) = end else { return Some(Place { node: at, offset: 0 }) };
    let runs = runs(dom, at);
    let said = |r: &&Vec<NodeId>| r.iter().any(|&t| !text(dom, t).unwrap_or_default().trim().is_empty());
    let run = if number > 0 { runs.get(number - 1)? } else { runs.iter().find(said).or(runs.first())? };
    let all: String = run.iter().filter_map(|&t| text(dom, t)).collect();
    let mut left = byte(&all, letters, is_kept(dom, at));
    for &t in run {
        let long = text(dom, t)?.len();
        if left <= long {
            return Some(Place { node: t, offset: left });
        }
        left -= long;
    }
    run.last().map(|&t| Place { node: t, offset: text(dom, t).map_or(0, str::len) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use blitz_dom::DocumentConfig;
    use blitz_html::HtmlDocument;

    #[test]
    fn places_go_and_come_back() {
        let html = "<html><body>\n <div>\n  <p>One  two</p>\n  <p>Three <b>four</b> five\n   six é seven</p></div><h1>End</h1></body></html>";
        let doc = HtmlDocument::from_html(html, DocumentConfig::default());
        let dom = Dom(&doc);
        for (word, pointer) in [("two", "/div/p[1]/text().4"), ("Three", "/div/p[2]/text()[1].0"), ("four", "/div/p[2]/b/text().0"), ("seven", "/div/p[2]/text()[2].12"), ("End", "/h1/text().0")] {
            let (node, text) = dom.texts(doc.root_element().id).into_iter().find(|t| t.1.contains(word)).unwrap();
            let place = Place { node, offset: text.find(word).unwrap() };
            let own = format!("/body/DocFragment[7]/body{pointer}");
            assert_eq!(write(dom, 6, place).unwrap(), own);
            assert_eq!((section(&own), find(dom, &own)), (Some(6), Some(place)), "{word}");
        }
        assert!(find(dom, "/body/DocFragment[7]/body/div/p[9]/text().1").is_none());
    }
}
