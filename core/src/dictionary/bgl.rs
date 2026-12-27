//! Babylon's `.bgl`: compressed blocks, some of which are words with their texts. As Readest's bglReader.ts.

use super::{Dictionary, Entry, Imported, no_files};
use crate::{Result, sheet::escape};
use encoding_rs::Encoding;
use regex::Regex;
use std::{collections::HashMap, io::Read, ops::Range, path::Path, sync::LazyLock};

const SETS: [&str; 14] = ["windows-1252", "windows-1252", "windows-1250", "windows-1251", "shift_jis", "big5", "gbk", "windows-1257", "windows-1253", "euc-kr", "windows-1254", "windows-1255", "windows-1256", "windows-874"];
/// What each of Babylon's languages is written in, by the place in `SETS`.
const TONGUES: [u8; 62] = [
    0, 0, 0, 0, 0, 0, 0, 3, 4, 5, 6, 8, 9, 10, 11, 12, 13, 0, 6, 5, 2, 0, 3, 4, 7, 8, 9, 10, 13, 2, 2, 2, 7, 7, 0, 2, 2, 2, 0, 12, 2, 0, 2, 0, 0, 0, 0, 0, 0, 3, 3, 12, 0, 2, 0, 0, 0, 10, 0, 0, 0, 0,
];
const WORDS: [(u8, &str); 20] = [
    (0x30, "noun"), (0x31, "adjective"), (0x32, "verb"), (0x33, "adverb"), (0x34, "interjection"), (0x35, "pronoun"), (0x36, "preposition"), (0x37, "conjunction"), (0x38, "suffix"), (0x39, "prefix"), (0x3a, "article"),
    (0x3c, "abbreviation"), (0x3d, "masculine noun and adjective"), (0x3e, "feminine noun and adjective"), (0x3f, "masculine and feminine noun and adjective"), (0x40, "feminine noun"), (0x41, "masculine and feminine noun"),
    (0x42, "masculine noun"), (0x43, "numeral"), (0x44, "participle"),
];

pub struct Bgl {
    pub name: String,
    data: Vec<u8>,
    entries: Vec<(String, Range<usize>)>,
    index: HashMap<String, Vec<usize>>,
    from: &'static Encoding,
    into: &'static Encoding,
}

fn number(b: &[u8]) -> usize {
    b.iter().fold(0, |n, b| n << 8 | usize::from(*b))
}

fn encoding(name: &str) -> &'static Encoding {
    Encoding::for_label(name.as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252)
}

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a pattern of ours")
}

/// Without the numbers between dollars that tell words of one spelling apart.
fn bare(b: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(b.len());
    let mut rest = b;
    while let Some(at) = rest.iter().position(|c| *c == b'$') {
        out.extend(&rest[..at]);
        let after = &rest[at + 1..];
        let Some(end) = after.iter().position(|c| *c == b'$') else {
            out.extend(&rest[at..]);
            return out;
        };
        if end == 0 {
            rest = &after[after.iter().position(|c| *c != b'$').unwrap_or(after.len())..];
        } else if after[..end].iter().all(u8::is_ascii_digit) {
            rest = &after[end + 1..];
        } else {
            out.extend(&rest[at..=at + end]);
            rest = &after[end..];
        }
    }
    out.extend(rest);
    out
}

/// Characters written by a name or number. Babylon shows names that it doesn't know as they are.
fn entities(text: &str, needs_end: bool, escapes: bool) -> String {
    static LOOSE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(&#x|&#|&)(\w+);?"));
    static STRICT: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)(&#x|&#|&)(\w+);"));
    (if needs_end { &STRICT } else { &LOOSE }).replace_all(text, |c: &regex::Captures| {
        let found = match c[1].len() {
            3 => u32::from_str_radix(&c[2], 16).ok().or(Some(0xfffd)),
            2 => c[2].parse().ok().or(Some(0xfffd)),
            _ => match &*c[2].to_lowercase() { "amp" => Some(38), "lt" => Some(60), "gt" => Some(62), "quot" => Some(34), "apos" => Some(39), "nbsp" => Some(160), _ => None },
        };
        match found {
            None => c[0].to_owned(),
            Some(n) => {
                let one = char::from_u32(n).filter(|c| *c != '\0').unwrap_or('\u{fffd}').to_string();
                if escapes && "&<>".contains(&one) { escape(&one) } else { one }
            }
        }
    }).into_owned()
}

fn clean(text: &str) -> String {
    text.chars().filter(|c| !matches!(c, '\0'..='\x08' | '\x0c' | '\x0e'..='\x1f')).collect()
}

/// What comes after a text, about it.
#[derive(Default)]
struct More<'a> {
    kind: Option<&'static str>,
    title: &'a [u8],
    other: &'a [u8],
    said: Vec<&'a [u8]>,
}

fn parts(b: &[u8]) -> (&[u8], More<'_>) {
    let mut more = More::default();
    let Some(at) = (0..b.len().saturating_sub(1)).find(|&i| b[i] == 0x14 && b[i + 1] != 0x20) else { return (b, more) };
    let mut i = at + 1;
    let byte = |i: usize| b.get(i).copied().map(usize::from);
    while let Some(code) = b.get(i).copied() {
        // How long its head is, and what follows that.
        let (head, long) = match code {
            0x02 => {
                more.kind = b.get(i + 1).and_then(|k| WORDS.iter().find(|w| w.0 == *k)).map(|w| w.1);
                (2, 0)
            }
            0x06 => (2, 0),
            0x07 => (3, 0),
            0x13 | 0x1a | 0x18 => (2, byte(i + 1).unwrap_or(b.len())),
            0x28 => (3, number(b.get(i + 1..i + 3).unwrap_or_default())),
            0x40..=0x4f => (2, usize::from(code) - 0x3f),
            0x50 => (3, byte(i + 2).unwrap_or(b.len())),
            0x60 => (4, number(b.get(i + 2..i + 4).unwrap_or_default())),
            _ => break,
        };
        let text = b.get(i + head..i + head + long).unwrap_or_default();
        match code {
            0x18 => more.title = text,
            0x28 => more.other = text,
            // Any other than this one isn't text.
            0x50 | 0x60 if byte(i + 1) == Some(0x1b) => more.said.push(text),
            _ => {}
        }
        i += head + long;
    }
    (&b[..at], more)
}

impl Bgl {
    pub fn open(it: &Imported, dir: &Path) -> Result<Self> {
        let file = std::fs::read(dir.join(it.file("bgl").ok_or("The bundle is missing the .bgl file")?)).map_err(|e| e.to_string())?;
        if file.len() < 6 || file[..3] != [0x12, 0x34, 0] || !matches!(file[3], 1 | 2) {
            return Err("Not a Babylon glossary (bad magic)".into());
        }
        let mut data = Vec::new();
        // One that is cut off still has its words up to there.
        let got = flate2::read::GzDecoder::new(file.get(number(&file[4..6])..).unwrap_or_default()).read_to_end(&mut data);
        if let (Err(e), true) = (got, data.is_empty()) {
            return Err(e.to_string());
        }
        let (mut about, mut blocks, mut usual) = (HashMap::new(), Vec::new(), None);
        let set = |b: Option<&u8>| SETS.get(usize::from((*b?).checked_sub(0x41)?)).copied();
        let mut at = 0;
        while at < data.len() {
            let (kind, mut long) = (data[at] & 15, usize::from(data[at] >> 4));
            at += 1;
            if long < 4 {
                let head = long + 1;
                let Some(b) = data.get(at..at + head) else { break };
                long = number(b);
                at += head;
            } else {
                long -= 4;
            }
            let Some(b) = data.get(at..at + long) else { break };
            match kind {
                1 | 7 | 10 | 11 | 13 => blocks.push((kind, at..at + long)),
                3 if long >= 2 => _ = about.insert(number(&b[..2]), b[2..].to_vec()),
                0 if b.first() == Some(&8) => usual = set(b.get(1)),
                _ => {}
            }
            at += long;
        }
        let wide = about.get(&0x11).is_some_and(|f| number(f) & 0x8000 != 0);
        let tongue = |code: usize| TONGUES.get(number(about.get(&code)?)).map(|s| SETS[usize::from(*s)]);
        let of = |own: usize, lang: usize| if wide { "utf-8" } else { set(about.get(&own).and_then(|b| b.first())).or(tongue(lang)).or(usual).unwrap_or(SETS[0]) };
        let (from, into) = (encoding(of(0x1a, 7)), encoding(of(0x1b, 8)));
        let name = about.get(&1).map(|n| into.decode(n).0.replace('\0', "").trim().to_owned()).filter(|n| !n.is_empty()).unwrap_or_else(|| it.name.clone());
        let mut it = Self { name, data, entries: Vec::new(), index: HashMap::new(), from, into };
        for (kind, block) in blocks {
            if let Some((words, text)) = it.words(kind == 11, block).filter(|w| !w.0[0].is_empty()) {
                let i = it.entries.len();
                for word in &words {
                    let all = it.index.entry(word.to_lowercase()).or_default();
                    if !word.is_empty() && !all.contains(&i) {
                        all.push(i);
                    }
                }
                it.entries.push((words.into_iter().next().unwrap_or_default(), text));
            }
        }
        Ok(it)
    }

    /// A block's word, those it is also found by, and where its text is.
    fn words(&self, wide: bool, block: Range<usize>) -> Option<(Vec<String>, Range<usize>)> {
        let at = std::cell::Cell::new(block.start);
        let take = |n: usize| {
            let from = at.get();
            let to = from.checked_add(n).filter(|e| *e <= block.end)?;
            at.set(to);
            Some(from..to)
        };
        let count = |n: usize| Some(number(&self.data[take(n)?]));
        let mut words = vec![self.key(&self.data[take(count(if wide { 5 } else { 1 })?)?], false)];
        if wide {
            for _ in 0..count(4)? {
                match count(4)? {
                    0 => break,
                    n => words.push(self.key(&self.data[take(n)?], true)),
                }
            }
            return Some((words, take(count(4)?)?));
        }
        let text = take(count(2)?)?;
        while at.get() < block.end {
            words.push(self.key(&self.data[take(count(1)?)?], true));
        }
        Some((words, text))
    }

    fn key(&self, b: &[u8], other: bool) -> String {
        static TAGS: LazyLock<Regex> = LazyLock::new(|| re(r"(?:<[/a-zA-Z].*?(?:>|$))+"));
        static SLASH: LazyLock<Regex> = LazyLock::new(|| re(r"(^|\s)/(\w)"));
        let text = self.from.decode(&bare(b)).0.into_owned();
        let text = if other { SLASH.replace_all(&text, "$1$2").into_owned() } else { entities(&text, true, false) };
        let text = TAGS.replace_all(&text, " ").into_owned();
        let text = if other { entities(&text, true, false) } else { text };
        clean(&text).split(['\r', '\n']).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ").trim().to_owned()
    }

    /// Bytes as text, parts of which may say that they are written otherwise.
    fn text(&self, b: &[u8], usual: &'static Encoding) -> String {
        static SET: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r#"(?i-u)<charset\s+c=['"]?(\w)['"]?>|</charset>"#).expect("a pattern of ours"));
        #[derive(Clone, Copy)]
        enum As {
            Codes,
            Set(&'static Encoding),
        }
        let read = |b: &[u8], how: As| match how {
            As::Codes => String::from_utf8_lossy(b).split(';').filter(|r| r.len() == 4).filter_map(|r| char::from_u32(u32::from_str_radix(r, 16).ok()?)).collect::<String>(),
            As::Set(set) => {
                static NUMBERED: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r"(?i-u)&#(x?)(\w+);").expect("a pattern of ours"));
                // Such a number is a byte of this set, not one of Unicode's.
                let b = if set == encoding_rs::WINDOWS_1252 {
                    NUMBERED.replace_all(b, |c: &regex::bytes::Captures| {
                        let digits = std::str::from_utf8(&c[2]).unwrap_or_default();
                        let n = if c[1].is_empty() { digits.parse().ok() } else { u32::from_str_radix(digits, 16).ok() };
                        n.filter(|n| (128..256).contains(n)).map_or_else(|| c[0].to_vec(), |n| vec![n as u8])
                    })
                } else {
                    b.into()
                };
                set.decode_without_bom_handling(&b).0.into_owned()
            }
        };
        let (mut out, mut at, mut inside) = (String::new(), 0, Vec::new());
        for m in SET.captures_iter(b) {
            let whole = m.get(0).expect("all of it");
            out += &read(&b[at..whole.start()], *inside.last().unwrap_or(&As::Set(usual)));
            at = whole.end();
            match m.get(1).map(|k| k.as_bytes()[0].to_ascii_lowercase()) {
                None => _ = inside.pop(),
                Some(b't') => inside.push(As::Codes),
                Some(b'u') => inside.push(As::Set(encoding_rs::UTF_8)),
                Some(b'k' | b'e') => inside.push(As::Set(self.from)),
                Some(b'g') => inside.push(As::Set(encoding_rs::GBK)),
                Some(_) => inside.push(As::Set(usual)),
            }
        }
        out + &read(&b[at..], *inside.last().unwrap_or(&As::Set(usual)))
    }

    fn entry(&self, b: &[u8]) -> String {
        let (body, more) = parts(b);
        let shown = |b: &[u8], set| clean(&entities(&self.text(b, set), false, true)).trim().to_owned();
        let mut out = String::new();
        let title = shown(more.title, self.from);
        if more.kind.is_some() || !title.is_empty() {
            let kind = more.kind.map(|k| format!("<span style='color:#007000'>{k}</span> ")).unwrap_or_default();
            out += &format!("{kind}{title}<br>");
        }
        let other = shown(more.other, self.from);
        if !other.is_empty() {
            out += &format!("{other}<br>");
        }
        for said in more.said {
            out += &format!("[{}]<br>", shown(said, self.from));
        }
        out + &shown(body, self.into)
    }
}

impl Dictionary for Bgl {
    fn look_up(&self, word: &str, _: &str) -> Result<Option<Entry>> {
        let Some(all) = self.index.get(&word.trim().to_lowercase()).filter(|a| !a.is_empty()) else { return Ok(None) };
        let html: String = all.iter().enumerate().map(|(i, e)| {
            let (word, text) = &self.entries[*e];
            let tag = if i == 0 { "h1" } else { "h2" };
            format!("<{tag}>{}</{tag}><div class='mt-2 text-sm'>{}</div>", escape(word), self.entry(&self.data[text.clone()]))
        }).collect();
        Ok(Some(Entry { html, source: self.name.clone(), files: no_files() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_glossary_is_read() {
        let block = |kind: u8, b: &[u8]| [&[kind | 0x10][..], &(b.len() as u16).to_be_bytes(), b].concat();
        let mut entry = b"\x07run$12$\x00".to_vec();
        entry.pop();
        entry[0] = entry.len() as u8 - 1;
        // Its text: a part in Cyrillic, a quotation mark by its number, and that it is a verb.
        let text = b"go &#0147;fast <charset c=\"T\">0436;</charset>\x14\x02\x32";
        entry.extend((text.len() as u16).to_be_bytes());
        entry.extend(text);
        entry.extend(b"\x05/runs");
        let data = [block(3, &[&[0, 1][..], b"Little one"].concat()), block(1, &entry)].concat();
        let mut zip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        zip.write_all(&data).unwrap();
        let file = [&[0x12, 0x34, 0, 1, 0, 6][..], &zip.finish().unwrap()].concat();
        let dir = std::env::temp_dir().join(format!("readest-bgl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.bgl"), file).unwrap();
        let bgl = Bgl::open(&Imported { files: [("bgl".to_owned(), "a.bgl".into())].into(), ..Imported::default() }, &dir).unwrap();
        assert_eq!(bgl.name, "Little one");
        for word in ["run", "RUNS"] {
            assert_eq!(bgl.look_up(word, "").unwrap().unwrap().html, "<h1>run</h1><div class='mt-2 text-sm'><span style='color:#007000'>verb</span> <br>go “fast ж</div>");
        }
        assert!(bgl.look_up("walk", "").unwrap().is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
