//! Finds what is said: text between quotation marks, and paragraphs that begin with a dash.

use crate::dom::Dom;
use blitz_dom::NodeId;
use std::ops::Range;

/// A paragraph: where its text is, and what it begins with.
#[derive(Clone, Debug, Default)]
pub struct Block {
    pub at: Range<usize>,
    pub first: Option<char>,
}

const BLOCKS: [&str; 22] = [
    "p", "div", "li", "blockquote", "dd", "dt", "h1", "h2", "h3", "h4", "h5", "h6", "td", "th", "caption", "figcaption", "section", "article", "aside", "body", "table", "tr",
];
const QUIET: [&str; 9] = ["pre", "code", "kbd", "samp", "script", "style", "textarea", "rt", "rp"];
/// The most letters between two marks: in a damaged book they may be pages apart.
const MOST: usize = 2048;

/// The texts of a chapter, with a line's end (of node 0) between paragraphs; the paragraphs; and those that begin with a dash.
pub fn texts(dom: Dom) -> (Vec<(NodeId, String)>, Vec<Block>, Vec<NodeId>) {
    let (mut out, mut blocks, mut dashes) = (Vec::new(), Vec::<Block>::new(), Vec::new());
    let (mut at, mut last) = (0, None);
    for (n, text) in dom.texts(dom.0.root_element().id) {
        let up: Vec<NodeId> = dom.0.get_node(n).and_then(|n| n.parent).into_iter().flat_map(|p| dom.up(p)).collect();
        if text.is_empty() || up.iter().all(|&n| dom.tag(n) != "body") {
            continue;
        }
        let quiet = up.iter().any(|&n| QUIET.contains(&dom.tag(n)));
        let block = up.iter().copied().find(|&n| BLOCKS.contains(&dom.tag(n)));
        if last != Some(block) {
            if last.is_some() {
                out.push((NodeId::default(), "\n".to_owned()));
                at += 1;
            }
            blocks.push(Block { at: at..at, first: None });
            last = Some(block);
        }
        let here = blocks.last_mut().expect("a paragraph");
        if here.first.is_none() {
            here.first = text.trim_start().chars().next().map(|c| if quiet { '\0' } else { c });
            let mut letters = text.trim_start().chars();
            let dash = matches!(letters.next(), Some('—' | '–' | '―' | '－')) && letters.next().is_some_and(char::is_whitespace);
            if let Some(b) = block.filter(|&b| dash && !quiet && ["p", "li", "blockquote", "dd", "dt"].contains(&dom.tag(b))) {
                dashes.push(b);
            }
        }
        if !quiet {
            out.push((n, text.to_owned()));
            at += text.len();
            here.at.end = at;
        }
    }
    (out, blocks, dashes)
}

fn is_mark(c: char) -> bool {
    "‘’“”„«»「」『』\"'".contains(c)
}

fn is_punctuation(c: char) -> bool {
    c.is_ascii_punctuation() || "…—–―-。，、！？；：‥·".contains(c) || matches!(c, '\u{2010}'..='\u{2027}' | '\u{3001}'..='\u{3003}' | '\u{ff01}'..='\u{ff0f}')
}

fn is_dash(c: char) -> bool {
    matches!(c, '-' | '\u{2010}'..='\u{2015}' | '－')
}

/// Where the quote that begins at `from` ends; `text[from]` opens it.
fn close(text: &[char], from: usize) -> Option<usize> {
    let open = text[from];
    if open == '‘' {
        return close_single(text, from);
    }
    let (ends, never): (&[char], &str) = match open {
        '“' => (&['”', '"'], "“"),
        '„' => (&['“', '"'], "„"),
        '"' => (&['"'], "\n"),
        '«' => (&['»'], "«"),
        '「' => (&['」'], "「"),
        '『' => (&['』'], "『"),
        _ => return None,
    };
    for (i, &c) in text.iter().enumerate().skip(from + 1).take(MOST) {
        if ends.contains(&c) {
            return (i > from + 1).then_some(i + 1);
        }
        if never.contains(c) {
            break;
        }
    }
    None
}

/// ’ is an apostrophe, too: in a word, and at the end of one where another ’ after a point ends the quote.
fn close_single(text: &[char], from: usize) -> Option<usize> {
    let after = |i: usize| text.get(i + 1).copied();
    for i in from + 1..text.len().min(from + MOST) {
        match text[i] {
            '‘' | '\n' => break,
            '’' if after(i).is_some_and(char::is_alphabetic) => {}
            '’' => {
                let before = text[i - 1];
                if i > from + 1 && is_punctuation(before) && !is_mark(before) {
                    return Some(i + 1);
                }
                if !(before.is_alphabetic() && after(i).is_some_and(|c| c.is_whitespace() || is_dash(c))) {
                    break;
                }
            }
            _ => {}
        }
    }
    for i in from + 1..text.len().min(from + 302) {
        match text[i] {
            '‘' => return None,
            '’' if !after(i).is_some_and(char::is_alphabetic) => return (i > from + 1).then_some(i + 1),
            _ => {}
        }
    }
    None
}

/// A quote with others of its own kind in it, in one paragraph.
fn close_nested(text: &[char], from: usize) -> Option<usize> {
    let end = match text[from] { '“' => '”', '„' => '“', '«' => '»', _ => return None };
    let (mut inner, mut any) = (false, false);
    for (i, &c) in text.iter().enumerate().skip(from + 1).take(MOST) {
        match c {
            '\n' => return None,
            c if c == end && inner => (inner, any) = (false, true),
            c if c == end => return any.then_some(i + 1),
            c if c == text[from] && inner => return None,
            c if c == text[from] => inner = true,
            _ => {}
        }
    }
    None
}

/// What is said, as ranges of the text, in order and beside one another.
pub fn regions(text: &str, blocks: &[Block]) -> Vec<Range<usize>> {
    let letters: Vec<(usize, char)> = text.char_indices().collect();
    let chars: Vec<char> = letters.iter().map(|l| l.1).collect();
    let byte = |i: usize| letters.get(i).map_or(text.len(), |l| l.0);
    let mut raw: Vec<Range<usize>> = Vec::new();
    // A quote goes on in the next paragraph, which begins with the same mark, without being closed in this.
    let paragraphs: Vec<&Block> = blocks.iter().filter(|b| b.first.is_some()).collect();
    for two in paragraphs.windows(2) {
        let content = text[two[0].at.clone()].trim_end();
        let Some(open) = two[1].first.filter(|c| "“„«「『‘".contains(*c)) else { continue };
        let others = match open { '“' => "“”\"", '„' => "„“\"", '«' => "«»", '「' => "「」", '『' => "『』", _ => "‘’" };
        let mut tail = content.char_indices().rev();
        let mut after = None;
        let at = tail.find_map(|(i, c)| {
            let apostrophe = c == '’' && open == '‘' && after.is_some_and(char::is_alphabetic);
            after = Some(c);
            (others.contains(c) && !apostrophe).then_some((i, c))
        });
        let most = if open == '‘' { 301 } else { MOST };
        if let Some((i, c)) = at.filter(|(i, c)| *c == open && i + c.len_utf8() < content.len()) {
            if content[i..].chars().count() <= most {
                raw.push(two[0].at.start + i..two[0].at.start + content.len());
            }
            let _ = c;
        }
    }
    for find in [close, close_nested] {
        let mut i = 0;
        while i < chars.len() {
            match find(&chars, i) {
                Some(end) => {
                    raw.push(byte(i)..byte(end));
                    i = end;
                }
                None => i += 1,
            }
        }
    }
    // Of those over one another the first, and the longest.
    raw.sort_by_key(|r| (r.start, usize::MAX - r.end));
    let mut end = 0;
    raw.retain(|r| {
        let keeps = r.start >= end;
        if keeps {
            end = r.end;
        }
        keeps
    });
    raw
}

#[cfg(test)]
mod tests {
    use super::*;

    fn said(paragraphs: &[&str]) -> Vec<String> {
        let (mut text, mut blocks) = (String::new(), Vec::new());
        for p in paragraphs {
            if !text.is_empty() {
                text.push('\n');
            }
            blocks.push(Block { at: text.len()..text.len() + p.len(), first: p.chars().next() });
            text += p;
        }
        regions(&text, &blocks).into_iter().map(|r| text[r].to_owned()).collect()
    }

    #[test]
    fn quotes_are_found() {
        assert_eq!(said(&["“Hello,” she said. “Don’t go.”"]), ["“Hello,”", "“Don’t go.”"]);
        assert_eq!(said(&["‘It’s the lads’ boots,’ he said, ‘Hello’ and ‘80s"]), ["‘It’s the lads’ boots,’", "‘Hello’"]);
        assert_eq!(said(&["A 5\" screen", "\"Yes\" and 「はい」 and „Ja“ and «oui»"]), ["\"Yes\"", "「はい」", "„Ja“", "«oui»"]);
        assert_eq!(said(&["“my spiritual “children”; my dog” ran"]), ["“my spiritual “children”; my dog”"]);
        // A speech of two paragraphs, of which only the last is closed.
        assert_eq!(said(&["He said: “One.", "“Two,” and left."]), ["“One.", "“Two,”"]);
        assert_eq!(said(&["Never closed “ here", "and nothing"]), Vec::<String>::new());
    }
}
