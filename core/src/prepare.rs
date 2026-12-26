//! What Readest changes in a chapter by its computed styles, before it is shown: `applyImageStyle`
//! and `keepTextAlignment` in its utils/style.ts. It is noted in `data-` attributes, which the sheet
//! in `style.rs` goes by.

use crate::{
    dom::{Dom, set},
    style::PageStyle,
};
use blitz_dom::{CopyStyleGetters, NodeId};
use blitz_html::HtmlDocument;
use style::values::specified::box_::DisplayOutside;

const INLINE: [&str; 17] =
    ["span", "rb", "ruby", "rt", "rp", "em", "strong", "b", "i", "u", "s", "small", "sub", "sup", "mark", "cite", "q"];

fn says(dom: Dom, n: NodeId) -> bool {
    !dom.text(n).trim().is_empty()
}

/// Text that isn't shown, or not in the line, like a cover's label for screen readers.
fn off_line(dom: Dom, n: NodeId) -> bool {
    use style::values::specified::box_::PositionProperty::{Absolute, Fixed};
    dom.0.get_node(n).and_then(|n| n.primary_styles()).is_none_or(|s| s.clone_display().is_none() || matches!(s.clone_position(), Absolute | Fixed))
}

/// Whether a node has text beside it, up to a line break.
fn beside_text(dom: Dom, n: NodeId) -> bool {
    let Some((parent, at)) = dom.place(n) else { return false };
    let nodes = dom.nodes(parent);
    let side = |nodes: &mut dyn Iterator<Item = &NodeId>| {
        for &n in nodes {
            let tag = dom.tag(n);
            if tag.is_empty() {
                if says(dom, n) {
                    return true;
                }
            } else if tag == "br" || dom.inside(n).iter().any(|&n| dom.tag(n) == "br") {
                return false;
            } else if INLINE.contains(&tag) && says(dom, n) && !off_line(dom, n) {
                return true;
            }
        }
        false
    };
    side(&mut nodes[..at].iter().rev()) || side(&mut nodes[at + 1..].iter())
}

/// Whether a picture stands in a line of text, as a letter would.
fn in_line(dom: Dom, img: NodeId) -> bool {
    let mut n = img;
    let beside = loop {
        if beside_text(dom, n) {
            break true;
        }
        let Some(parent) = dom.parent(n) else { break false };
        if dom.children(parent).any(|c| dom.tag(c) == "br") || !INLINE.contains(&dom.tag(parent)) {
            break false;
        }
        n = parent;
    };
    // One the book makes a block, floats, or sizes as a share of the line is no letter.
    beside && dom.0.get_node(img).and_then(|n| n.primary_styles()).is_some_and(|s| {
        s.clone_display().outside() == DisplayOutside::Inline && !s.clone_float().is_floating()
            && !is_share(&s.get_position().width)
    })
}

fn is_share(width: &style::values::computed::Size) -> bool {
    matches!(width, style::values::computed::Size::LengthPercentage(v) if v.0.has_percentage())
}

/// Empty paragraphs, and line breaks after another or where a paragraph starts or has ended: the
/// lines Readest's Remove Blank Lines hides (blankLines.ts). One with an id stays, links lead there.
fn blank_lines(doc: &HtmlDocument) -> Vec<NodeId> {
    const BLOCKS: [&str; 19] =
        ["p", "div", "body", "section", "article", "blockquote", "h1", "h2", "h3", "h4", "h5", "h6", "ul", "ol", "li", "table", "figure", "hr", "br"];
    let (dom, plain) = (Dom(doc), |n: NodeId| Dom(doc).attr(n, "id").is_none());
    let empty = |n: NodeId| plain(n) && !says(dom, n) && dom.inside(n).iter().all(|&n| dom.tag(n).is_empty() || ["br", "span"].contains(&dom.tag(n)) && plain(n));
    let spare = |n: NodeId| plain(n) && dom.place(n).is_some_and(|(parent, at)| {
        let before = dom.nodes(parent)[..at].iter().rev().find(|&&n| !dom.tag(n).is_empty() || says(dom, n));
        before.map_or(BLOCKS.contains(&dom.tag(parent)), |&n| BLOCKS.contains(&dom.tag(n)))
    });
    let found = |what: &str| doc.query_selector_all(what).unwrap_or_default().to_vec();
    found("p, div").into_iter().filter(|&n| empty(n)).chain(found("br").into_iter().filter(|&n| spare(n))).collect()
}

/// Changes a chapter whose sheets are loaded. `width` and `height` are the text's on a page.
pub fn prepare(doc: &mut HtmlDocument, style: &PageStyle, width: f32, height: f32) {
    let all = |doc: &HtmlDocument, what: &str| doc.query_selector_all(what).unwrap_or_default().to_vec();
    let (pictures, aligns) = (all(doc, "img, svg"), !style.settings.use_book_layout);
    if style.settings.remove_blank_lines {
        for line in blank_lines(doc) {
            set(doc, line, "data-blank", "");
        }
    }
    if pictures.is_empty() && !aligns {
        return;
    }
    // Sheets ask for more of them.
    if !(0..8).any(|_| doc.resolve_styles()) {
        return;
    }
    let dom = Dom(doc);
    let mut changes: Vec<(NodeId, &str, String)> = Vec::new();
    for &img in pictures.iter().filter(|&&n| dom.tag(n) == "img") {
        if let Some(p) = dom.up(img).find(|&n| dom.tag(n) == "p") {
            let first = dom.up(img).take_while(|&n| n != p).all(|n| {
                dom.place(n).is_none_or(|(parent, at)| dom.nodes(parent)[..at].iter().all(|&n| !says(dom, n)))
            });
            if first {
                changes.push((p, "data-picture-first", String::new()));
            }
        }
        if in_line(dom, img) {
            let plain = dom.0.resolved_style_value(img, "vertical-align") == "baseline";
            changes.push((img, "data-in-line", if plain { "baseline" } else { "" }.into()));
        }
        // A share of the page.
        let share = |name: &str, unit: &str, of: f32| {
            let value = dom.attr(img, name)?;
            let share: f32 = value.strip_suffix('%').or_else(|| value.strip_suffix(unit))?.trim().parse().ok()?;
            Some(format!("{name}: {}px;", share * of / 100.0))
        };
        let (wide, high) = (share("width", "vw", width), share("height", "vh", height));
        if wide.is_some() || high.is_some() {
            let whole = if wide.is_some() && high.is_some() { "object-fit: contain;" } else { "" };
            let own = dom.attr(img, "style").unwrap_or_default().trim_end_matches(';');
            changes.push((img, "style", format!("{own}; {}{}{whole}", wide.unwrap_or_default(), high.unwrap_or_default())));
        }
    }
    // A chapter that is one picture: a cover, or a plate.
    if let [one] = pictures[..] {
        let quiet = ["title", "desc", "metadata", "style", "script"];
        let root = doc.root_element().id;
        let silent = dom.children(root).filter(|&n| dom.tag(n) == "body").flat_map(|body| dom.texts(body)).all(|(n, text)| {
            text.trim().is_empty() || dom.parent(n).is_some_and(|n| dom.up(n).any(|n| quiet.contains(&dom.tag(n))))
        });
        if silent {
            changes.push((one, "data-alone", String::new()));
            // An svg stretched over the page would stretch the picture in it.
            let drawn: Vec<NodeId> = dom.children(one).filter(|&n| !quiet.contains(&dom.tag(n))).collect();
            let stretched = dom.attr(one, "preserveAspectRatio").is_some_and(|v| v.starts_with("none"));
            if stretched && matches!(drawn[..], [only] if dom.tag(only) == "image") {
                changes.push((one, "preserveAspectRatio", "xMidYMid meet".into()));
            }
        }
    }
    if aligns {
        for n in all(doc, "div, p, blockquote, dd") {
            let align = dom.0.resolved_style_value(n, "text-align");
            // Only what is in the middle is told apart where the book's layout stays.
            if align == "center" || style.settings.override_layout && ["left", "right", "justify"].contains(&&*align) {
                changes.push((n, "data-aligned", align));
            }
        }
    }
    for (n, name, value) in changes {
        set(doc, n, name, &value);
    }
}
