//! CSS that is typed in the settings: whether it can be right, and how it is laid out (Readest's utils/css.ts, to the letter).

use regex::Regex;
use std::sync::LazyLock;

macro_rules! pattern {
    ($name:ident, $text:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a pattern"));
    };
}
pattern!(COMMENT, r"(?s)/\*.*?\*/");
pattern!(AT_RULE, r"@[-\w]+[^{]*\{");
pattern!(PROPERTY, r"^\s*[-0-9A-Za-z_]+\s*:\s*[^;]+;?$");

/// What is wrong with it. Nothing at all is right, too.
pub fn wrong(css: &str) -> Option<String> {
    if css.trim().is_empty() { None } else { check(css).err() }
}

fn check(css: &str) -> Result<(), String> {
    let css = COMMENT.replace_all(css, "");
    let css = css.trim();
    if css.is_empty() {
        return Err("Empty CSS".into());
    }
    if css.matches('{').count() != css.matches('}').count() {
        return Err("Unbalanced curly braces".into());
    }
    let (mut rest, mut last, mut from) = (String::new(), 0, 0);
    while let Some(rule) = AT_RULE.find_at(css, from) {
        if let Some(head) = css.get(last..rule.start()).map(str::trim).filter(|h| !h.is_empty()) {
            rest += head;
            rest.push('\n');
        }
        let mut depth = 1;
        let end = css[rule.end()..].char_indices().find(|(_, c)| {
            depth += match c { '{' => 1, '}' => -1, _ => 0 };
            depth == 0
        });
        let Some((end, _)) = end else { return Err("Unbalanced curly braces in at-rule".into()) };
        check(&css[rule.end()..rule.end() + end])?;
        (last, from) = (rule.end() + end + 1, rule.end());
    }
    rest += css[last..].trim();
    for block in rest.split('}').map(str::trim).filter(|b| !b.is_empty()) {
        let parts: Vec<&str> = block.split('{').map(str::trim).collect();
        let [selector, inside] = parts[..] else { return Err("Invalid CSS structure".into()) };
        if selector.is_empty() {
            return Err("Missing selector".into());
        }
        if inside.is_empty() {
            return Err(format!("Missing declarations for selector: {selector}"));
        }
        let all: Vec<&str> = inside.split(';').map(str::trim).filter(|p| !p.is_empty()).collect();
        if all.is_empty() {
            return Err(format!("No valid properties for selector: {selector}"));
        }
        for one in all {
            let mut parts = one.split(':').map(str::trim);
            let (name, Some(value)) = (parts.next().unwrap_or_default(), parts.next()) else { return Err(format!("Missing property or value: {one}")) };
            if name.is_empty() {
                return Err(format!("Missing property name: {one}"));
            }
            if value.is_empty() {
                return Err(format!("Missing property value: {one}"));
            }
            if !PROPERTY.is_match(one) {
                return Err(format!("Invalid property: {one}"));
            }
        }
    }
    Ok(())
}

pattern!(BREAKS, r"\s*\n\s*");
pattern!(SPACES, r"\s{2,}");
pattern!(LAST, r"([^\s{};][^{};]*:[^{};]+)\s*\}");
pattern!(EMPTY, r"\n([ \t]*\n)+");
pattern!(BLANKS, r"[ ]{2,}");

/// With each property on a line of its own.
pub fn formatted(css: &str) -> String {
    let css = BREAKS.replace_all(css, "");
    let css = SPACES.replace_all(&css, " ");
    let css: Vec<char> = LAST.replace_all(css.trim(), "$1;}").chars().collect();
    let (mut out, mut depth, mut comment, mut i) = (String::new(), 0usize, false, 0);
    let line = |out: &mut String, depth: usize| {
        out.push('\n');
        out.extend(std::iter::repeat_n('\t', depth));
    };
    while i < css.len() {
        let (c, next) = (css[i], css.get(i + 1).copied());
        if c == '/' && next == Some('*') {
            comment = true;
            line(&mut out, depth);
            out += "/*";
            i += 1;
        } else if comment && c == '*' && next == Some('/') {
            comment = false;
            out += "*/";
            line(&mut out, depth);
            i += 1;
        } else if comment {
            out.push(c);
        } else if c == '{' {
            depth += 1;
            out += " {";
            line(&mut out, depth);
        } else if c == '}' {
            depth = depth.saturating_sub(1);
            line(&mut out, depth);
            out.push('}');
            line(&mut out, depth);
        } else if c == ';' {
            out.push(';');
            line(&mut out, depth);
            while matches!(css.get(i + 1), Some(' ' | ';')) {
                i += 1;
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    let out = EMPTY.replace_all(&out, "\n");
    BLANKS.replace_all(&out, " ").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn css_is_told_from_what_is_none() {
        for right in ["", " ", "p { color: red }", "/* a */ p, a:hover { margin: 0 0; color: red; }", "@media (min-width: 3px) { p { color: red } } i { top: 1px }"] {
            assert_eq!(wrong(right), None, "{right}");
        }
        for (css, says) in [
            ("p { color: red", "Unbalanced curly braces"), ("hello", "Invalid CSS structure"), ("{ a: b }", "Missing selector"), ("p {}", "Missing declarations for selector: p"),
            ("p { color }", "Missing property or value: color"), ("p { color: }", "Missing property value: color:"), ("p { :red }", "Missing property name: :red"), ("p { co lor: red }", "Invalid property: co lor: red"),
            ("@media x { p { color } }", "Missing property or value: color"),
        ] {
            assert_eq!(wrong(css).as_deref(), Some(says), "{css}");
        }
    }

    #[test]
    fn css_is_laid_out() {
        assert_eq!(formatted("p{color:red;margin:0}\n\ni {top: 1px}"), "p {\n\tcolor:red;\n\tmargin:0;\n}\ni {\n\ttop: 1px;\n}");
        let once = formatted("p{color:red;margin:0}");
        assert_eq!(formatted(&once), once);
    }
}
