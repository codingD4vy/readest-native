//! Plain text becomes an EPUB, by the headings of its chapters: Readest's txt.ts.

use super::language_of;
use crate::Result;
use fancy_regex::{Regex, RegexBuilder};
use std::{collections::{BTreeMap, BTreeSet, HashMap}, io::{Cursor, Write}, path::Path};
use zip::{ZipWriter, write::SimpleFileOptions};

const DIGITS: &str = "零〇一二两兩三四五六七八九十壹贰貳叁叄參肆伍陆陸柒捌玖拾0-9";
const UNITS: &str = "百千万萬佰仟";
const PREFACES: &str = "Prologue|Epilogue|Introduction|Foreword|Preface|Afterword";
const KO_WORDS: &str = r"프롤로그|에필로그|(?:외전|번외)편?|작가[ \t　]*후기";
const JA_WORDS: &str = "プロローグ|エピローグ|序章|終章|幕間|間章|断章|閑話|番外編?|外伝|まえがき|はしがき|あとがき";
/// Paragraphs to a chapter, where there are no headings.
const PARAGRAPHS: usize = 100;

pub(super) struct Chapter {
    pub title: String,
    pub content: String,
    pub volume: bool,
    /// Its title is a heading of the text.
    found: bool,
}

fn regex(pattern: &str, any_case: bool) -> Regex {
    // The limit is for patterns that go on for ever: these don't, but a text without headings is one long search.
    // Told in the pattern: the builder's own switch is only for its simpler parts.
    RegexBuilder::new(&format!("{}{pattern}", if any_case { "(?i)" } else { "" })).backtrack_limit(usize::MAX).build().expect("a pattern that is right")
}

/// As JavaScript splits by a pattern with one group: what was between, and the group, in turns.
fn split(re: &Regex, text: &str) -> Vec<String> {
    let (mut out, mut at) = (Vec::new(), 0);
    for c in re.captures_iter(text).map_while(|c| c.ok()) {
        let Some(whole) = c.get(0).filter(|m| m.end() > m.start()) else { continue };
        out.push(text[at..whole.start()].to_owned());
        out.extend(c.get(1).map(|g| g.as_str().to_owned()));
        at = whole.end();
    }
    out.push(text[at..].to_owned());
    out
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&apos;")
}

fn good(parts: &[String]) -> bool {
    let full = || parts.iter().filter(|p| !p.trim().is_empty());
    full().count() > 1 && full().all(|p| p.len() <= 100_000 || p.encode_utf16().count() <= 100_000)
}

pub(super) fn decode(bytes: &[u8]) -> String {
    let head = &bytes[..bytes.len().min(64 * 1024)];
    let mid = (bytes.len() > head.len() * 2).then(|| &bytes[(bytes.len() - 8192) / 2..][..8192]);
    let encoding = if encoding_rs::Encoding::for_bom(bytes).is_some() || is_utf8(head) && mid.is_none_or(is_utf8) { encoding_rs::UTF_8 } else { guess(head) };
    encoding.decode(bytes).0.trim().to_owned()
}

/// But for a letter cut in two at either end.
fn is_utf8(sample: &[u8]) -> bool {
    (0..4.min(sample.len().max(1))).any(|from| match std::str::from_utf8(&sample[from..]) {
        Ok(_) => true,
        Err(e) => e.error_len().is_none() && sample.len() - from - e.valid_up_to() < 4,
    })
}

fn guess(head: &[u8]) -> &'static encoding_rs::Encoding {
    let size = head.len().min(10_000);
    let (mut checked, mut wrong) = (0, 0);
    while checked < size && wrong * 5 < size + 99 {
        if std::str::from_utf8(&head[checked..(checked + 100).min(head.len())]).is_ok() {
            checked += 100;
        } else {
            wrong += 1;
            checked += 1;
        }
    }
    if wrong * 5 < checked {
        return encoding_rs::UTF_8;
    }
    let sample = &head[..head.len().min(1024)];
    let high = sample.iter().filter(|b| **b >= 0x80).count() as f32;
    if high > sample.len() as f32 * 0.3 {
        return encoding_rs::GBK;
    }
    if high <= sample.len() as f32 * 0.1 {
        return encoding_rs::UTF_8;
    }
    let japanese = sample.windows(2).any(|w| matches!(w[0], 0x81..=0x9f | 0xe0..=0xfc) && matches!(w[1], 0x40..=0x7e | 0x80..=0xfc));
    if japanese { encoding_rs::SHIFT_JIS } else { encoding_rs::GB18030 }
}

fn bare(s: &str) -> String {
    s.trim().trim_matches(|c: char| !c.is_alphanumeric()).to_owned()
}

/// `《Title》作者：Name`, or the whole name.
fn title_of(name: &str) -> (String, Option<String>) {
    let labeled = |s: &str| regex(r"作者\s*[：:\s]\s*(.+)$", false).captures(s).ok().flatten().map(|c| bare(&c[1])).filter(|a| !a.is_empty());
    let Ok(Some(c)) = regex("《([^》]+)》(.*)", false).captures(name) else { return (name.to_owned(), labeled(name)) };
    let rest = c[2].trim().to_owned();
    let bracketed = || regex(r"[\[(（【［]\s*([^\])）】］]+?)\s*[\])）】］]", false).captures(&rest).ok().flatten().map(|c| bare(&c[1]));
    let author = if rest.is_empty() { None } else { labeled(&rest).or_else(bracketed).or_else(|| Some(bare(&rest))) };
    (c[1].trim().to_owned(), author.filter(|a| !a.is_empty()))
}

fn author_in(text: &str) -> Option<String> {
    let head: String = text.chars().take(1024).collect();
    let found = [r"[【\[]?作者[】\]]?[:：\s]\s*(.+)\r?\n", r"[【\[]?\s*(.+)\s+著\s*[】\]]?\r?\n"].iter().find_map(|r| regex(r, false).captures(&head).ok().flatten().map(|c| c[1].trim().to_owned()))?;
    let name = found.trim_matches(|c: char| !c.is_alphanumeric() && !c.is_whitespace()).to_owned();
    // Some have much else in that line.
    let plausible = !name.is_empty() && name.encode_utf16().count() <= 20 && !name.contains([':', '：']) && !regex("[0-9]{4,}", false).is_match(&name).unwrap_or(true);
    plausible.then_some(name)
}

/// What headings look like in a language: the first that split the text well are taken.
fn headings(language: &str) -> Vec<Regex> {
    let mut all = Vec::new();
    if language == "zh" {
        let number = format!("第[ 　{DIGITS}][ 　{DIGITS}{UNITS}]*");
        let chapter = r"[章节節回讲講篇话話](?:[：:、 　\(\)0-9]*[^\n]{0,36})";
        let volume = r"[卷本册冊部封](?:[：:、 　\(\)][：:、 　\(\)0-9]*[^\n]{0,36})?";
        all.push(regex(&format!(
            r"(?:^|\n)\s*({number}(?:{chapter}|{volume})(?!\S)|(?:楔子|前言|简介|引言|序言|序章|总论|概论|后记|番外篇|番外|外传)(?:[：: 　][^\n]{{0,36}})?(?!\S)|chapter[\s.]*[0-9]+(?:[：:. 　]+[^\n]{{0,50}})?(?!\S))"
        ), true));
        all.push(regex(r"(?:^|\n)\s*([一二三四五六七八九十][零〇一二三四五六七八九十百千万]?[：:、 　][^\n]{0,36}(?=\n|$)|[0-9]+[^\n]{0,16}(?=\n|$))", false));
        return all;
    }
    let title = r"[^\n]{0,50}";
    let chapters = ["Chapter", "Part", "Section", "Book", "Volume", "Act"].map(|k| format!(r"{k}\s*(?:(?:[0-9]+|(?:[IVXLCDM]{{2,}}|V|X|L|C|D|M)\b)|\.[0-9]{{1,4}})(?:[:.\-–—]?\s*{title})?")).join("|");
    let prefaces = PREFACES.split('|').map(|k| format!(r"{k}(?:[:.\-–—]?\s*{title})?")).collect::<Vec<_>>().join("|");
    let line = |all: &[String]| format!(r"(?=[^\r\n]{{1,60}}\r?(?:\n|$))(?![^\n]*(?:[^.\n]\.|。)[ \t　]*\r?(?:\n|$))(?:{})(?=\r?\n|$)", all.join("|"));
    let english = format!(r"(?:{PREFACES})(?:[ \t　:.\-–—][^\n\r]*)?");
    let mut tiers = |first: Vec<String>, mut second: Vec<String>| {
        second.push(english.clone());
        all.push(regex(&format!(r"(?:^|\n)[ \t　]*({}|(?:{chapters}|{prefaces})(?=\s|$))", line(&first)), true));
        all.push(regex(&format!(r"(?:^|\n)[ \t　]*({})", line(&second)), true));
    };
    let episode = r"episode[ \t　]*[0-9]{1,4}";
    match language {
        "ko" => {
            let title = r"(?:[ \t　.:\-–—)\]][^\n\r]*)?";
            let text = r#"[^\n\r"'“”‘’「」『』:：\[\]【】]"#;
            let prefix = format!(r"{text}{{1,30}}?[ \t　]+");
            let volume = format!(r"{text}{{0,30}}?[0-9]{{1,4}}[ \t　]*(?:권|부)[ \t　]*[:：][ \t　]*");
            let special = format!("(?:{KO_WORDS}){title}");
            tiers(
                vec![format!(r"(?:{prefix}|{volume})?#?(?:제[ \t　]*)?[0-9]{{1,4}}[ \t　]*(?:회차|화|장|회|편){title}"), format!("{episode}{title}"), special.clone()],
                vec![r"#?[0-9]{1,4}(?:[ \t　.:)\]]+(?![ \t　.:)\]0-9])[^\n\r]*)?".into(), format!(r"-[ \t　]*[0-9]{{1,4}}[ \t　]*-{title}"), format!(r"(?![0-9#-]){prefix}[0-9]{{1,4}}"), special],
            );
        }
        "ja" => {
            let numeral = "[0-9０-９〇零一二三四五六七八九十百千]";
            let title = r"(?:[ \t　.．:：・、,，「『（(【\-－―—~〜][^\n\r]*)?";
            let special = format!("(?:{JA_WORDS})(?:{numeral}{{1,6}})?{title}");
            tiers(
                vec![
                    format!(r"(?:第[ \t　]*{numeral}{{1,6}}|[0-9０-９]{{1,4}})[ \t　]*(?:章|話|回|節|部|巻|幕|編|篇|夜){title}"),
                    format!(r"第{numeral}{{1,6}}の[^\n\r]{{1,4}}"), format!("{episode}{title}"), special.clone(),
                ],
                vec![format!(r"{numeral}{{1,6}}(?:[ \t　.．:：、,，)）]+(?![ \t　.．:：、,，)）]|{numeral})[^\n\r]*)?"), format!("[（(【［]{numeral}{{1,6}}[）)】］]{title}"), special],
            );
        }
        _ => all.push(regex(&format!(r"(?:^|\n)({chapters}|{prefaces})(?=\s|$)"), true)),
    }
    all.push(regex(r"(?:^|\n)([0-9]+\.[0-9]+(?:\.[0-9]+)* ?[A-Z][^\n]{0,80}|[0-9]+[A-Z][^\n]{0,80})", false));
    all
}

/// "12", "１２", "十二" or "一二" as 12.
fn number(text: &str) -> u64 {
    let unit = |c| match c { '十' => 10, '百' => 100, '千' => 1000, _ => 0 };
    let digit = |c: char| match c {
        '0'..='9' => c as u64 - '0' as u64,
        '０'..='９' => c as u64 - '０' as u64,
        _ => "〇一二三四五六七八九".chars().position(|d| d == c).unwrap_or(0) as u64,
    };
    if !text.chars().any(|c| unit(c) > 0) {
        return text.chars().take(18).fold(0, |n, c| n * 10 + digit(c));
    }
    let (mut total, mut now) = (0, 0);
    for c in text.chars() {
        match unit(c) {
            0 => now = digit(c),
            u => {
                total += now.max(1) * u;
                now = 0;
            }
        }
    }
    total + now
}

/// The number that a heading counts by, and what it is of: what is beside the number.
fn series(heading: &str, language: &str) -> Option<(String, u64)> {
    let words = if language == "ko" { KO_WORDS } else { JA_WORDS };
    if regex(&format!("^(?:{words}|{PREFACES})"), true).is_match(heading).unwrap_or(false) {
        return None;
    }
    let found = regex("[0-9０-９]+|[〇零一二三四五六七八九十百千]+", false).find(heading).ok()??;
    let before: String = heading[..found.start()].trim_end().chars().next_back().into_iter().collect();
    let after = regex(r"^(?:(\p{L})|[ \t　]+([화장회편章話回節部巻幕編篇夜])차?(?!\p{L}))", false).captures(&heading[found.end()..]).ok().flatten().and_then(|c| c.get(1).or(c.get(2)).map(|m| m.as_str().to_owned()));
    Some((before + &after.unwrap_or_default(), number(found.as_str())))
}

/// Korean and Japanese chapters count up: a heading with none of its kind one apart near it is a line that looks like one.
/// None when no two of a kind follow each other, which leaves nothing to judge by.
fn in_sequence(parts: &[String], language: &str) -> Option<Vec<String>> {
    let titled: BTreeMap<usize, (String, u64)> = (1..parts.len()).step_by(2).filter_map(|i| Some((i, series(parts[i].trim(), language)?))).collect();
    let mut kinds: HashMap<&str, Vec<(usize, u64)>> = HashMap::new();
    for (i, (key, n)) in &titled {
        kinds.entry(key).or_default().push((*i, *n));
    }
    let mut kept = BTreeSet::new();
    for (i, heading) in &titled {
        // Parts of a chapter: "5화 (1)", "5화 (2)".
        if titled.get(&(i + 2)) == Some(heading) && parts[*i].trim() != parts[i + 2].trim() {
            kept.extend([*i, i + 2]);
        }
    }
    let mut follows = false;
    for list in kinds.values() {
        let mut runs: Vec<(u64, Vec<usize>)> = Vec::new();
        for (i, n) in list {
            match runs.last_mut().filter(|r| r.0 == *n) {
                Some(run) => run.1.push(*i),
                None => runs.push((*n, vec![*i])),
            }
        }
        for (r, run) in runs.iter().enumerate() {
            if runs[r.saturating_sub(3)..r].iter().any(|o| o.0 + 1 == run.0) || runs[r + 1..].iter().take(3).any(|o| o.0 == run.0 + 1) {
                follows = true;
                kept.extend(&run.1);
            }
        }
    }
    if !follows {
        return None;
    }
    let mut out = vec![parts[0].clone()];
    for i in (1..parts.len()).step_by(2) {
        let content = parts.get(i + 1).cloned().unwrap_or_default();
        if kept.contains(&i) || !titled.contains_key(&i) {
            out.extend([parts[i].clone(), content]);
        } else if let Some(last) = out.last_mut() {
            *last += &format!("\n{}\n{content}", parts[i]);
        }
    }
    Some(out)
}

struct Rules {
    language: String,
    headings: Vec<Regex>,
    volume: Regex,
}

impl Rules {
    fn new(language: &str) -> Self {
        let volume = if language == "zh" { regex(&format!("第[ 　]*[{DIGITS}{UNITS}][ 　{DIGITS}{UNITS}]*(卷|本|册|冊|部)"), false) } else { regex(r"\b(Part|Volume|Book)\b", true) };
        Self { language: language.to_owned(), headings: headings(language), volume }
    }

    /// Text and headings in turns. Empty where there are no headings.
    fn parts(&self, segment: &str) -> Vec<String> {
        let mut out_of_order = None;
        for re in &self.headings {
            let parts = split(re, segment);
            if !good(&parts) {
                continue;
            }
            if !matches!(&*self.language, "ko" | "ja") {
                return parts;
            }
            if let Some(kept) = in_sequence(&parts, &self.language).filter(|k| good(k)) {
                return kept;
            }
            if out_of_order.is_some() {
                continue;
            }
            // One that opens with a numbered heading is a chapter by itself: a list in it is no sequence.
            let alone = parts[0].trim().is_empty() && series(parts[1].trim(), &self.language).is_some();
            out_of_order = Some(parts);
            if alone {
                break;
            }
        }
        out_of_order.unwrap_or_default()
    }

    fn chapters(&self, text: &str, lines_between: usize) -> Vec<Chapter> {
        let comments = regex(r"(?s)<!--.*?-->", false);
        let mut all: Vec<Chapter> = Vec::new();
        for segment in regex(&format!(r"(?:\r?\n){{{lines_between},}}|-{{8,}}\r?\n"), false).split(text).map_while(|s| s.ok()) {
            let segment = comments.replace_all(segment, "");
            let segment = segment.trim();
            if segment.is_empty() {
                continue;
            }
            let parts = self.parts(segment);
            let mut found = Vec::new();
            if parts.is_empty() {
                let lines: Vec<&str> = segment.split('\n').filter(|l| !l.is_empty()).collect();
                for some in lines.chunks(PARAGRAPHS) {
                    // Nothing says what it is called; the number is for the contents.
                    let title = (all.len() + found.len() + 1).to_string();
                    found.push(Chapter { title, content: format!("<p>{}</p>", paragraphs(&some.join("\n"))), volume: false, found: false });
                }
            } else {
                let before = parts[0].trim();
                if !before.is_empty() {
                    let first = before.split('\n').next().unwrap_or_default().trim();
                    let short = if first.encode_utf16().count() > 16 { before.split(|c: char| c.is_whitespace() || !c.is_alphanumeric() && !c.is_control() && !is_symbol(c)).next().unwrap_or_default().trim() } else { first };
                    let title = if short.is_empty() { before.chars().take(16).collect() } else { short.to_owned() };
                    found.push(Chapter { title: escape(&title), content: format!("<h3></h3><p>{}</p>", paragraphs(before)), volume: false, found: false });
                }
                for pair in parts[1..].chunks(2) {
                    let title = pair[0].trim();
                    let volume = self.volume.is_match(title).unwrap_or(false);
                    let h = if volume { "h1" } else { "h2" };
                    let content = format!("<{h}>{}</{h}><p>{}</p>", escape(title), paragraphs(pair.get(1).map_or("", |c| c.trim())));
                    found.push(Chapter { title: escape(title), content, volume, found: true });
                }
            }
            for chapter in found {
                // What follows a line of dashes within a chapter is still that chapter.
                match all.last_mut().filter(|last| !chapter.found && last.found) {
                    Some(last) => last.content += chapter.content.strip_prefix("<h3></h3>").unwrap_or(&chapter.content),
                    None => all.push(chapter),
                }
            }
        }
        all
    }
}

fn is_symbol(c: char) -> bool {
    "$+<=>^`|~¢£¤¥¦¨©¬®¯°±´¸×÷".contains(c)
}

fn paragraphs(text: &str) -> String {
    regex("-{8,}|_{8,}", false).replace_all(&escape(text), "\n").split('\n').map(str::trim).filter(|l| !l.is_empty()).collect::<Vec<_>>().join("</p><p>")
}

/// The EPUB that a text file makes. `id` tells it apart from others: a hash of the file.
pub fn to_epub(path: &Path, name: &str, id: &str) -> Result<Vec<u8>> {
    let text = decode(&super::whole(path)?);
    make(&text, name, id)
}

pub fn make(text: &str, name: &str, id: &str) -> Result<Vec<u8>> {
    let (chapters, title, author, language) = chapters_of(text, name);
    if chapters.is_empty() {
        return Err("There is no text in this file".into());
    }
    epub(&chapters, &title, &author, &language, id).map_err(|e| format!("Can't make a book of this text: {e}"))
}

/// And the title, author and language.
pub(super) fn chapters_of(text: &str, name: &str) -> (Vec<Chapter>, String, String, String) {
    let (title, named) = title_of(name.rsplit_once('.').map_or(name, |n| n.0));
    let author = author_in(text).or(named).unwrap_or_default();
    let language = language_of(text);
    let rules = Rules::new(&language);
    let mut chapters = rules.chapters(text, 8);
    if chapters.len() == 1 {
        let closer = rules.chapters(text, 7);
        chapters = if closer.len() > 1 { closer } else { rules.chapters(text, 6) };
    }
    (chapters, title, author, language)
}

fn epub(chapters: &[Chapter], title: &str, author: &str, language: &str, id: &str) -> zip::result::ZipResult<Vec<u8>> {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    // The same text makes the same book: no times in it.
    let packed = SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
    let mut add = |name: &str, text: &str| {
        let how = if name == "mimetype" { packed.compression_method(zip::CompressionMethod::Stored) } else { packed };
        zip.start_file(name, how).and_then(|()| zip.write_all(text.as_bytes()).map_err(Into::into))
    };
    add("mimetype", "application/epub+zip")?;
    add("META-INF/container.xml", r#"<?xml version="1.0" encoding="UTF-8"?>
<container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#)?;
    // Chapters are in the volume before them.
    let (mut points, mut inside) = (String::new(), false);
    for (i, c) in chapters.iter().enumerate() {
        let n = i + 1;
        if c.volume && inside {
            points += "</navPoint>\n";
            inside = false;
        }
        points += &format!("<navPoint id=\"navPoint-chapter{n}\" playOrder=\"{n}\">\n<navLabel><text>{}</text></navLabel>\n<content src=\"./OEBPS/chapter{n}.xhtml\" />\n", c.title);
        if c.volume && !inside {
            inside = true;
        } else {
            points += "</navPoint>\n";
        }
    }
    if inside {
        points += "</navPoint>";
    }
    add("toc.ncx", &format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<ncx xmlns="http://www.daisy.org/z3986/2005/ncx/" version="2005-1"><head><meta name="dtb:uid" content="book-id" /><meta name="dtb:depth" content="1" /><meta name="dtb:totalPageCount" content="0" /><meta name="dtb:maxPageNumber" content="0" /></head>
<docTitle><text>{}</text></docTitle><docAuthor><text>{}</text></docAuthor><navMap>{points}</navMap></ncx>"#, escape(title), escape(author)))?;
    add("style.css", "\n      body { line-height: 1.6; font-size: 1em; font-family: 'Arial', sans-serif; text-align: justify; }\n      p { text-indent: 2em; margin: 0; }\n    ")?;
    for (i, c) in chapters.iter().enumerate() {
        add(&format!("OEBPS/chapter{}.xhtml", i + 1), &format!(r#"<?xml version="1.0" encoding="UTF-8"?>
        <!DOCTYPE html PUBLIC "-//W3C//DTD XHTML 1.1//EN" "http://www.w3.org/TR/xhtml11/DTD/xhtml11.dtd">
        <html xmlns="http://www.w3.org/1999/xhtml" lang="{language}" xml:lang="{language}">
          <head>
            <title>{}</title>
            <link rel="stylesheet" type="text/css" href="../style.css"/>
          </head>
          <body>{}</body>
        </html>"#, c.title, c.content))?;
    }
    let each = |f: &dyn Fn(usize) -> String| (1..=chapters.len()).map(f).collect::<String>();
    add("content.opf", &format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<package xmlns="http://www.idpf.org/2007/opf" unique-identifier="book-id" version="2.0">
<metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{}</dc:title><dc:language>{language}</dc:language><dc:creator>{}</dc:creator><dc:identifier id="book-id">{id}</dc:identifier></metadata>
<manifest>{}<item id="ncx" href="toc.ncx" media-type="application/x-dtbncx+xml"/><item id="css" href="style.css" media-type="text/css"/></manifest>
<spine toc="ncx">{}</spine></package>"#, escape(title), escape(author),
        each(&|n| format!("<item id=\"chap{n}\" href=\"OEBPS/chapter{n}.xhtml\" media-type=\"application/xhtml+xml\"/>\n")), each(&|n| format!("<itemref idref=\"chap{n}\"/>\n"))))?;
    Ok(zip.finish()?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn titles(text: &str) -> Vec<String> {
        let language = language_of(text);
        Rules::new(&language).chapters(text, 8).into_iter().map(|c| c.title).collect()
    }

    #[test]
    fn chapters_are_found_by_their_headings() {
        let some = "It was a quiet morning and nothing at all happened in the village that day.\n".repeat(4);
        assert_eq!(titles(&format!("CHAPTER 1 The Start\n{some}Chapter II\n{some}Epilogue\n{some}")), ["CHAPTER 1 The Start", "Chapter II\nIt was a quiet morning and nothing at all happened", "Epilogue\nIt was a quiet morning and nothing at all happened"]);
        let zh = "他慢慢地走在路上，看着远处的山和树，心里想着很多事情。\n".repeat(4);
        assert_eq!(titles(&format!("第一卷 开始\n第一章 天地初开\n{zh}第二章 出发\n{zh}")), ["第一卷 开始", "第一章 天地初开", "第二章 出发"]);
        let ko = "그는 천천히 길을 걸으며 먼 산과 나무를 바라보고 많은 생각을 했다.\n".repeat(4);
        assert_eq!(titles(&format!("1화 재회\n{ko}남은 기회 9회\n{ko}2화 출발\n{ko}3화 끝\n{ko}")), ["1화 재회", "2화 출발", "3화 끝"]);
        assert_eq!(number("百二十三"), 123);
        assert_eq!(title_of("《书名》作者：张三"), ("书名".into(), Some("张三".into())));
        assert_eq!(titles(&some), ["1"]);
    }

    #[test]
    fn a_text_becomes_a_book() {
        let bytes = make("Chapter 1\nA & B.\n\nMore.\n\nChapter 2\nThe end of it all, and nothing but the end.", "Tale (1).txt", "id").unwrap();
        let path = std::env::temp_dir().join(format!("readest-plain-{}.epub", std::process::id()));
        std::fs::write(&path, &bytes).unwrap();
        let book = crate::epub::Book::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!((book.title.as_str(), book.spine.len(), book.toc.len()), ("Tale (1)", 2, 2));
        let first = String::from_utf8(book.read(&book.spine[0].path).unwrap()).unwrap();
        assert!(first.contains("<h2>Chapter 1\nA &amp; B.</h2><p>More.</p>"), "{first}");
        assert_eq!(decode(&encoding_rs::GBK.encode(&"第一章 中文文字".repeat(40)).0), "第一章 中文文字".repeat(40));
    }
}
