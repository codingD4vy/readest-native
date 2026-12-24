//! Colors for programs, in few words: comments, strings, numbers, names and what each language
//! keeps for itself. highlight.js, which Readest has, knows far more of each language.

use std::ops::Range;

/// Those Readest lets one choose from.
pub const LANGUAGES: [&str; 37] = [
    "auto-detect", "bash", "c", "cpp", "csharp", "css", "diff", "go", "graphql", "ini", "java", "javascript", "json", "kotlin", "less", "lua", "makefile", "markdown", "objectivec", "perl", "php", "php-t",
    "python", "python-r", "r", "ruby", "rust", "scss", "shell", "sql", "swift", "typescript", "vbnet", "wasm", "xml", "yaml", "plaintext",
];

struct Language {
    names: &'static [&'static str],
    /// To the end of the line; and from one to the other.
    line: &'static [&'static str],
    block: Option<(&'static str, &'static str)>,
    quotes: &'static str,
    keywords: &'static str,
    values: &'static str,
}

type Comments = (&'static [&'static str], Option<(&'static str, &'static str)>);

const SLASHES: Comments = (&["//"], Some(("/*", "*/")));
const HASH: Comments = (&["#"], None);

macro_rules! language {
    ($names:expr, $comments:expr, $quotes:expr, $keywords:expr, $values:expr) => {
        Language { names: &$names, line: { const C: Comments = $comments; C.0 }, block: { const C: Comments = $comments; C.1 }, quotes: $quotes, keywords: $keywords, values: $values }
    };
}

const ALL: [Language; 21] = [
    language!(["python", "python-r"], HASH, "\"'", "and as assert async await break class continue def del elif else except finally for from global if import in is lambda nonlocal not or pass raise return try while with yield match case", "True False None self print len range str int float list dict set open super isinstance enumerate zip"),
    language!(["javascript", "typescript"], SLASHES, "\"'`", "abstract as async await break case catch class const continue debugger default delete do else enum export extends finally for from function get if implements import in instanceof interface let namespace new of private protected public readonly return set static super switch throw try type typeof var void while with yield", "true false null undefined NaN Infinity this console window document Promise Object Array Math JSON require module string number boolean any"),
    language!(["java"], SLASHES, "\"'", "abstract assert boolean break byte case catch char class const continue default do double else enum extends final finally float for if implements import instanceof int interface long native new package private protected public return short static strictfp super switch synchronized this throw throws transient try void volatile while var record", "true false null String System Integer List Map Object"),
    language!(["c", "cpp", "objectivec"], SLASHES, "\"'", "alignas auto bool break case catch char class const constexpr continue default delete do double else enum explicit extern final float for friend goto if inline int long mutable namespace new noexcept operator override private protected public register return short signed sizeof static struct switch template this throw try typedef typename union unsigned using virtual void volatile while", "true false nullptr NULL std cout cin endl string vector printf malloc free size_t uint8_t uint32_t int64_t"),
    language!(["csharp"], SLASHES, "\"'", "abstract as async await base bool break byte case catch char checked class const continue decimal default delegate do double else enum event explicit extern finally fixed float for foreach get if implicit in int interface internal is lock long namespace new object operator out override params private protected public readonly ref return sealed set short sizeof static string struct switch this throw try typeof uint ulong using var virtual void volatile where while yield", "true false null Console String List Task"),
    language!(["rust"], SLASHES, "\"", "as async await box break const continue crate dyn else enum extern fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait type unsafe use where while", "true false None Some Ok Err Option Result String Vec Box i32 i64 u8 u32 u64 usize f32 f64 bool str char println vec"),
    language!(["go"], SLASHES, "\"'`", "break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var", "true false nil iota string int int64 byte rune error bool float64 make len append cap panic fmt"),
    language!(["kotlin"], SLASHES, "\"'", "abstract as break by catch class companion const constructor continue data do else enum final finally for fun get if import in init inline interface internal is lateinit object open override package private protected public return sealed set super suspend this throw try typealias val var when where while", "true false null String Int Boolean List Map println it"),
    language!(["swift"], SLASHES, "\"", "as associatedtype break case catch class continue default defer deinit do else enum extension fallthrough fileprivate for func guard if import in init inout internal is let mutating open operator private protocol public repeat rethrows return self static struct subscript super switch throw throws try typealias var where while", "true false nil String Int Bool Double Array print"),
    language!(["php", "php-t"], (&["//", "#"], Some(("/*", "*/"))), "\"'", "abstract and array as break callable case catch class clone const continue declare default do echo else elseif empty endfor endforeach endif enddeclare extends final finally fn for foreach function global goto if implements include instanceof interface isset list match namespace new or print private protected public require return static switch throw trait try unset use var while xor yield", "true false null this php strlen count"),
    language!(["ruby"], HASH, "\"'", "alias and begin break case class def defined do else elsif end ensure for if in module next not or redo rescue retry return self super then undef unless until when while yield", "true false nil puts require attr_accessor attr_reader new raise lambda proc"),
    language!(["perl"], HASH, "\"'", "and cmp continue do else elsif eq for foreach ge gt if last le local lt my ne next no not or our package redo require return sub unless until use while xor", "print push pop shift keys values split join open close die scalar defined"),
    language!(["lua"], (&["--"], Some(("--[[", "]]"))), "\"'", "and break do else elseif end for function goto if in local not or repeat return then until while", "true false nil print pairs ipairs require table string math self"),
    language!(["r"], HASH, "\"'", "break else for function if in next repeat return while", "TRUE FALSE NULL NA Inf NaN c library print data frame list length mean sum"),
    language!(["sql"], (&["--"], Some(("/*", "*/"))), "'\"", "add all alter and as asc begin between by case check column commit constraint create cross database default delete desc distinct drop else end exists foreign from full group having in index inner insert into is join key left like limit not null offset on or order outer primary references right rollback select set table then transaction union unique update values view when where with", "int integer varchar text char date timestamp boolean decimal count sum avg min max coalesce"),
    language!(["bash", "shell", "makefile"], HASH, "\"'`", "case do done elif else esac fi for function if in select then until while return export local", "echo cd ls cat grep sed awk sudo apt git mkdir rm cp mv chmod printf read exit set source test true false"),
    language!(["css", "scss", "less"], SLASHES, "\"'", "important import media font-face keyframes include mixin extend charset supports", "color background margin padding border width height display position font-size font-family flex grid none auto block inline absolute relative"),
    language!(["yaml", "ini"], HASH, "\"'", "", "true false null yes no on off"),
    language!(["graphql"], HASH, "\"", "query mutation subscription type input enum interface union scalar fragment on schema extend implements directive", "true false null String Int Float Boolean ID"),
    language!(["vbnet"], (&["'"], None), "\"", "And As Boolean ByRef ByVal Case Catch Class Const Dim Do Each Else ElseIf End Exit False Finally For Function Get If Imports In Inherits Integer Is Loop Me Module New Next Not Nothing Of Or Private Property Public Return Select Set Shared String Sub Then Throw Try Until While With", "True False Nothing Console"),
    language!(["wasm"], (&[";;"], Some(("(;", ";)"))), "\"", "module func param result local export import memory table global data elem type start block loop if then else end br br_if call return drop mut offset", "i32 i64 f32 f64 funcref"),
];

type Found = Vec<(Range<usize>, &'static str)>;

/// The parts of a program to be colored, in order: their places and classes.
pub fn tokens(text: &str, language: &str) -> Found {
    let guessed = if language == "auto-detect" || language.is_empty() { guess(text) } else { language };
    match guessed {
        "diff" => lines(text, |l| if l.starts_with('+') { Some("addition") } else if l.starts_with('-') { Some("deletion") } else if l.starts_with("@@") { Some("number") } else { None }),
        "xml" => tags(text),
        "json" => {
            let mut all = words(text, &language!(["json"], (&[], None), "\"", "", "true false null"));
            // A name is before a colon.
            for (r, class) in &mut all {
                if *class == "string" && text[r.end..].trim_start().starts_with(':') {
                    *class = "number";
                }
            }
            all
        }
        "markdown" => lines(text, |l| if l.starts_with('#') { Some("number") } else if l.starts_with('>') { Some("name") } else { None }),
        name => ALL.iter().find(|l| l.names.contains(&name)).map(|l| {
            let mut all = words(text, l);
            if ["yaml", "ini", "css", "scss", "less"].contains(&name) {
                keys(text, &mut all, name);
            }
            all
        }).unwrap_or_default(),
    }
}

/// The language whose words there are the most of.
fn guess(text: &str) -> &'static str {
    let start = text.trim_start();
    let first = |s: &str| start.starts_with(s);
    if first("<?php") {
        return "php";
    }
    if first("<") && start.contains("</") || first("<?xml") || first("<!DOCTYPE") {
        return "xml";
    }
    if (first("{") || first("[")) && start.contains("\":") {
        return "json";
    }
    if first("#!") || first("$ ") {
        return "bash";
    }
    if first("diff ") || first("--- ") || text.lines().any(|l| l.starts_with("@@ ")) {
        return "diff";
    }
    let own = |l: &Language| -> usize {
        let (mut all, mut seen) = (0, Vec::new());
        for word in text.split(|c: char| !(c.is_alphanumeric() || c == '_')).filter(|w| w.len() > 1) {
            let is = |list: &str| list.split(' ').any(|k| if l.names[0] == "sql" { k.eq_ignore_ascii_case(word) } else { k == word });
            // One word again and again says less than several.
            let (kind, worth) = if is(l.keywords) { (true, 3) } else { (is(l.values), 1) };
            if kind && !seen.contains(&word) {
                seen.push(word);
                all += worth;
            }
        }
        // Where its comments are not.
        let hints: &[(&str, &str)] = &[("python", "def "), ("python", "    self"), ("python", "elif "), ("c", "#include"), ("c", "std::"), ("rust", "fn "), ("rust", "let mut"), ("go", ":= "), ("go", "func "), ("javascript", "=> "), ("javascript", "==="), ("javascript", "console."), ("java", "System.out"), ("java", "public static void"), ("csharp", "using System"), ("ruby", "puts "), ("ruby", "end\n"), ("css", "px;"), ("css", "{\n  "), ("lua", "local "), ("perl", "my $"), ("php", "$this"), ("r", "<- "), ("swift", "func "), ("kotlin", "fun "), ("sql", "SELECT ")];
        all + hints.iter().filter(|h| l.names.contains(&h.0) && text.contains(h.1)).count() * 4
    };
    ALL.iter().map(|l| (own(l), l.names[0])).rev().max_by_key(|l| l.0).filter(|l| l.0 >= 4).map_or("", |l| l.1)
}

fn lines(text: &str, class: impl Fn(&str) -> Option<&'static str>) -> Found {
    let mut at = 0;
    text.split_inclusive('\n').filter_map(|l| {
        let from = at;
        at += l.len();
        class(l).map(|c| (from..from + l.trim_end_matches('\n').len(), c))
    }).collect()
}

/// Names before a colon or an equals sign, at the beginning of a line.
fn keys(text: &str, all: &mut Found, name: &str) {
    let sign = if name == "ini" { '=' } else { ':' };
    let mut at = 0;
    for l in text.split_inclusive('\n') {
        let from = at;
        at += l.len();
        let start = l.len() - l.trim_start_matches([' ', '\t', '-']).len();
        let Some(end) = l[start..].find(sign).map(|e| e + start) else { continue };
        let key = l[start..end].trim_end();
        if !key.is_empty() && key.chars().all(|c| c.is_alphanumeric() || "_-. $@".contains(c)) {
            let r = from + start..from + start + key.len();
            all.retain(|f| f.0.end <= r.start || f.0.start >= r.end);
            all.push((r, "number"));
        }
    }
    all.sort_by_key(|f| f.0.start);
}

fn words(text: &str, l: &Language) -> Found {
    let (mut out, bytes, mut i): (Found, _, _) = (Vec::new(), text.as_bytes(), 0);
    let mut before = "";
    while i < bytes.len() {
        let rest = &text[i..];
        let c = rest.chars().next().unwrap_or(' ');
        if let Some((_, close)) = l.block.filter(|b| rest.starts_with(b.0)) {
            let end = rest[2..].find(close).map_or(text.len(), |e| i + 2 + e + close.len());
            out.push((i..end, "comment"));
            i = end;
        } else if l.line.iter().any(|m| rest.starts_with(m)) {
            let end = rest.find('\n').map_or(text.len(), |e| i + e);
            out.push((i..end, "comment"));
            i = end;
        } else if l.quotes.contains(c) {
            let three = ["\"\"\"", "'''"].into_iter().find(|t| rest.starts_with(t));
            let mut escaped = false;
            let end = match three {
                Some(t) => rest[3..].find(t).map_or(text.len(), |e| i + e + 6),
                None => rest[1..].char_indices().find(|&(_, d)| {
                    let ends = !escaped && (d == c || d == '\n' && c != '`');
                    escaped = !escaped && d == '\\';
                    ends
                }).map_or(text.len(), |(e, d)| i + 1 + e + usize::from(d != '\n')),
            };
            out.push((i..end, "string"));
            i = end;
        } else if c.is_ascii_digit() {
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '_')).map_or(text.len(), |e| i + e);
            out.push((i..end, "number"));
            i = end;
        } else if c.is_alphabetic() || c == '_' {
            let end = rest.find(|c: char| !(c.is_alphanumeric() || c == '_')).map_or(text.len(), |e| i + e);
            let word = &text[i..end];
            let is = |list: &str| list.split(' ').any(|k| k == word || l.names[0] == "sql" && k.eq_ignore_ascii_case(word));
            let called = text[end..].starts_with('(');
            let class = if is(l.keywords) {
                Some("keyword")
            } else if ["def", "fn", "func", "function", "class", "struct", "enum", "trait", "interface", "impl", "fun", "sub", "type", "module"].contains(&before) || called && !is(l.values) {
                Some("title")
            } else if is(l.values) {
                Some(if ["true", "false", "null", "None", "True", "False", "nil", "NULL", "undefined", "TRUE", "FALSE"].contains(&word) { "number" } else { "built_in" })
            } else {
                None
            };
            out.extend(class.map(|class| (i..end, class)));
            before = word;
            i = end;
        } else {
            i += c.len_utf8();
        }
    }
    out
}

/// Of XML and HTML: comments, names of tags and of what they have, and strings in them.
fn tags(text: &str) -> Found {
    let (mut out, mut i): (Found, usize) = (Vec::new(), 0);
    while let Some(from) = text[i..].find('<').map(|f| f + i) {
        if text[from..].starts_with("<!--") {
            i = text[from..].find("-->").map_or(text.len(), |e| from + e + 3);
            out.push((from..i, "comment"));
            continue;
        }
        let end = text[from..].find('>').map_or(text.len(), |e| from + e + 1);
        let name = from + 1 + usize::from(text[from + 1..].starts_with(['/', '?', '!']));
        let until = text[name..end].find(|c: char| !(c.is_alphanumeric() || "-_:.".contains(c))).map_or(end, |e| name + e);
        out.push((name..until, "name"));
        let mut at = until;
        while at < end {
            let c = text[at..].chars().next().unwrap_or('>');
            let to = if c == '"' || c == '\'' {
                let to = text[at + 1..end].find(c).map_or(end, |e| at + e + 2);
                out.push((at..to, "string"));
                to
            } else if c.is_alphabetic() {
                let to = text[at..end].find(|c: char| !(c.is_alphanumeric() || "-_:".contains(c))).map_or(end, |e| at + e);
                out.push((at..to, "number"));
                to
            } else {
                at + c.len_utf8()
            };
            at = to;
        }
        i = end;
    }
    out.retain(|f| !f.0.is_empty());
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_told_apart_and_colored() {
        let python = "def area(r):\n    # round\n    return 3.14 * r ** 2 if r else None\n";
        let rust = "fn main() {\n    let mut x = \"a\\\"b\"; // hi\n    println!(\"{x}\");\n}";
        let (c, js) = ("#include <stdio.h>\nint main(void) { printf(\"hi\"); return 0; }", "const f = async (x) => { await x; console.log(`a`) }");
        assert_eq!([python, rust, c, js, "<a href='x'>b</a>", "{\"a\": 1}", "SELECT name FROM users WHERE id = 1", "just some words here"].map(guess), ["python", "rust", "c", "javascript", "xml", "json", "sql", ""]);
        let of = |text: &'static str| tokens(text, "auto-detect").into_iter().map(|(r, c)| (&text[r], c)).collect::<Vec<_>>();
        assert_eq!(of(python)[..4], [("def", "keyword"), ("area", "title"), ("# round", "comment"), ("return", "keyword")]);
        assert!(of(rust).contains(&("\"a\\\"b\"", "string")) && of(rust).contains(&("// hi", "comment")));
        assert_eq!(of("<a href='x'>b</a>"), [("a", "name"), ("href", "number"), ("'x'", "string"), ("a", "name")]);
    }
}
