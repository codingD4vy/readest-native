//! Formulas. A browser lays MathML out by itself; here a sheet does, by boxes in the line, so what is in them stays text that
//! can be found and selected. What a sheet can't tell by the elements alone is noted in `data-` attributes.

use crate::dom::{Dom, set};
use blitz_dom::NodeId;
use blitz_html::HtmlDocument;

pub const SHEET: &str = r#"
math { display: inline-block; font-family: "STIX Two Math", "Cambria Math", "Latin Modern Math", "Noto Sans Math", serif, math; font-style: normal; font-weight: normal; line-height: 1.25; text-indent: 0;
    text-align: left; letter-spacing: normal; white-space: nowrap; max-width: 100%; }
math[display="block"] { display: block; text-align: center; margin: 0.8em 0; font-size: 1.1em; }
annotation, annotation-xml, mprescripts, none { display: none; }
mrow, mstyle, mpadded, merror, semantics, maction, mi, mn, mo, mtext, ms, menclose, mfenced { display: inline; }
mi[data-one] { font-style: italic; }
mi[mathvariant="bold"], mn[mathvariant="bold"], mtext[mathvariant="bold"], mi[mathvariant="bold-italic"] { font-weight: bold; }
mi[mathvariant="bold-italic"], mtext[mathvariant="italic"] { font-style: italic; }
mtext { white-space: pre; }
mo[data-is="infix"] { margin: 0 0.24em; }
mo[data-is="stop"] { margin-right: 0.2em; }
mo[data-is="large"] { font-size: 1.6em; line-height: 1; vertical-align: middle; margin: 0 0.08em; }
mo[data-tall] { font-size: 2.2em; font-weight: 200; line-height: 1; vertical-align: middle; }
mo[data-tall="2"] { font-size: 3.4em; }
mspace { display: inline-block; }
mphantom { visibility: hidden; }
merror { color: #b91c1c; }
msup > :nth-child(2), msub > :nth-child(2), msubsup > :nth-child(n+2), mmultiscripts > :nth-child(n+2) { font-size: 0.7em; line-height: 1.1; }
msup, msub { display: inline; }
msup > :nth-child(2) { display: inline-block; vertical-align: super; }
msub > :nth-child(2) { display: inline-block; vertical-align: sub; }
msubsup { display: inline-grid; grid-template-columns: auto auto; align-items: center; justify-items: start; vertical-align: middle; }
msubsup > :nth-child(1) { grid-column: 1; grid-row: 1 / span 2; }
msubsup > :nth-child(2) { grid-column: 2; grid-row: 2; }
msubsup > :nth-child(3) { grid-column: 2; grid-row: 1; }
mfrac { display: inline-flex; flex-direction: column; align-items: stretch; vertical-align: middle; margin: 0 0.12em; }
mfrac > * { display: block; text-align: center; padding: 0 0.15em; }
mfrac > :nth-child(1) { border-bottom: 1px solid; }
mfrac[linethickness="0"] > :nth-child(1), mfrac[linethickness="0px"] > :nth-child(1) { border-bottom: none; }
math:not([display="block"]) mfrac, mfrac mfrac, msup mfrac, msub mfrac { font-size: 0.8em; line-height: 1.1; }
msqrt, mroot { display: inline-block; position: relative; margin-left: 0.75em; padding: 0.08em 0.1em 0 0.05em; border-top: 1px solid; line-height: 1.15; }
msqrt::before, mroot::before { content: "\221A"; position: absolute; left: -0.72em; top: -0.12em; font-size: 1em; line-height: 1.25; }
msqrt[data-tall]::before, mroot[data-tall]::before { font-size: 2em; left: -0.72em; line-height: 1; }
msqrt[data-tall], mroot[data-tall] { margin-left: 1.44em; }
mroot > :nth-child(2) { position: absolute; left: -1em; top: -0.55em; font-size: 0.55em; }
munder, munderover { display: inline-flex; flex-direction: column; align-items: center; }
munder > *, munderover > *, mover > * { display: block; text-align: center; }
munderover { vertical-align: middle; }
munderover > :nth-child(3) { order: -1; }
munder > :nth-child(2), munderover > :nth-child(n+2), mover > :nth-child(2) { font-size: 0.7em; line-height: 1.1; }
mover { display: inline-block; position: relative; padding-top: 0.55em; }
mover > :nth-child(2) { position: absolute; top: 0; left: 0; width: 100%; line-height: 1; }
mover[data-hat] { padding-top: 0.1em; }
mover[data-hat] > :nth-child(2) { font-size: 1em; top: -0.3em; }
munder mo, munderover mo, mover mo { margin: 0; }
mtable { display: inline-table; vertical-align: middle; border-collapse: separate; border-spacing: 0; }
mtr, mlabeledtr { display: table-row; }
mtd { display: table-cell; text-align: center; padding: 0.15em 0.4em; }
mtable[columnalign="left"] mtd, mtr[columnalign="left"] mtd, mtd[columnalign="left"], mtable[data-ways="lr"] mtd { text-align: left; }
mtd[columnalign="right"], mtable[data-ways="lr"] mtd:nth-child(odd) { text-align: right; }
mfenced::before { content: "("; } mfenced::after { content: ")"; }
mfenced[open]::before { content: attr(open); } mfenced[close]::after { content: attr(close); }
menclose { border: 1px solid; padding: 0.1em 0.2em; }
"#;

const LARGE: &str = "∑∏∐∫∬∭∮∯∰⋀⋁⋂⋃⨀⨁⨂⨄⨆";
const FENCES: &str = "()[]{}|‖⟨⟩⌈⌉⌊⌋∣∥";
const PARTS: [&str; 9] = ["mrow", "mstyle", "mpadded", "semantics", "math", "mphantom", "mtd", "merror", "mfenced"];

/// How many lines high a part is, about.
fn high(dom: Dom, n: NodeId) -> usize {
    let most = || dom.children(n).map(|c| high(dom, c)).max().unwrap_or(1);
    match dom.tag(n) {
        "mfrac" | "munderover" => 1 + most(),
        "mtable" => dom.children(n).count().max(most()),
        "annotation" | "annotation-xml" => 0,
        _ => most(),
    }
}

/// Notes in a chapter's formulas what the sheet goes by.
pub fn mark(doc: &mut HtmlDocument) {
    let mut notes: Vec<(NodeId, &str, String)> = Vec::new();
    let dom = Dom(doc);
    let maths: Vec<NodeId> = dom.inside(doc.root_element().id).into_iter().filter(|&n| dom.tag(n) == "math").collect();
    for n in maths.into_iter().flat_map(|m| dom.inside(m)) {
        match dom.tag(n) {
            "mi" if dom.text(n).trim().chars().count() == 1 && dom.attr(n, "mathvariant") != Some("normal") => notes.push((n, "data-one", String::new())),
            "mspace" => {
                if let Some(w) = dom.attr(n, "width").filter(|w| w.bytes().all(|b| b.is_ascii_alphanumeric() || b".-".contains(&b))) {
                    notes.push((n, "style", format!("width: {w}")));
                }
            }
            "mover" if dom.attr(n, "accent") == Some("true") || dom.children(n).nth(1).is_some_and(|o| ["^", "ˆ", "~", "˜", "¯", "‾", "→", "⃗", "˙", "¨", ".", "ˇ", "´", "`"].contains(&dom.text(o).trim())) => notes.push((n, "data-hat", String::new())),
            "msqrt" | "mroot" if high(dom, n) > 1 => notes.push((n, "data-tall", String::new())),
            "mtable" if dom.attr(n, "columnalign").is_some_and(|c| c.split_whitespace().take(2).eq(["right", "left"])) => notes.push((n, "data-ways", "lr".into())),
            "mo" => {
                let text = dom.text(n);
                let Some(c) = text.trim().chars().next() else { continue };
                let Some((parent, _)) = dom.place(n) else { continue };
                let beside: Vec<NodeId> = dom.children(parent).filter(|&c| !["annotation", "annotation-xml", "mspace"].contains(&dom.tag(c))).collect();
                let at = beside.iter().position(|&b| b == n).unwrap_or(0);
                if FENCES.contains(c) && dom.attr(n, "stretchy") != Some("false") && PARTS.contains(&dom.tag(parent)) {
                    let most = beside.iter().map(|&b| high(dom, b)).max().unwrap_or(1);
                    if most > 1 {
                        notes.push((n, "data-tall", if most > 2 { "2".into() } else { String::new() }));
                    }
                } else if LARGE.contains(c) {
                    notes.push((n, "data-is", "large".into()));
                } else if c == ',' || c == ';' {
                    notes.push((n, "data-is", "stop".into()));
                } else if at > 0 && at + 1 < beside.len() && PARTS.contains(&dom.tag(parent)) && !"()[]{}|!′'.:/⁡⁢⁣⁤\u{2061}\u{2062}\u{2063}\u{2064}".contains(c) && dom.tag(beside[at - 1]) != "mo" {
                    // A sign with something on both of its sides. After another it is that of a number.
                    notes.push((n, "data-is", "infix".into()));
                }
            }
            _ => {}
        }
    }
    for (n, name, value) in notes {
        set(doc, n, name, &value);
    }
}

/// TeX as MathML. What isn't known of it says so in its place.
pub fn from_tex(tex: &str, block: bool) -> String {
    use pulldown_latex::{Parser, RenderConfig, Storage, config::DisplayMode, mathml::push_mathml};
    let (storage, mut out) = (Storage::new(), String::new());
    let config = RenderConfig { display_mode: if block { DisplayMode::Block } else { DisplayMode::Inline }, ..RenderConfig::default() };
    match push_mathml(&mut out, Parser::new(tex, &storage), config) {
        Ok(()) => out.replace("&amp;nbsp;", "\u{a0}").replace("&nbsp;", "\u{a0}"),
        Err(_) => escaped(tex),
    }
}

fn escaped(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

#[test]
fn formulas_are_marked_and_laid_out() {
    let html = format!("<p>{}</p>", from_tex(r"A = \begin{pmatrix} 1 & 2 \\ 3 & \frac{x}{y} \end{pmatrix}\ , -1", true));
    assert!(!html.contains("&nbsp;") && html.contains("<mtable"), "{html}");
    let mut doc = crate::formats::html::parse(&html);
    mark(&mut doc);
    let dom = Dom(&doc);
    let all = dom.inside(doc.root_element().id);
    let signs = |name: &str| all.iter().filter(|&&n| dom.tag(n) == "mo" && dom.attr(n, name).is_some()).map(|&n| dom.text(n)).collect::<String>();
    // The minus is that of the number.
    assert_eq!((&*signs("data-tall"), &*signs("data-is")), ("()", "=,"), "{html}");
    assert!(!from_tex(r"\frac{", false).is_empty());
}
