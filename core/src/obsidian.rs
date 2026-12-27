//! One note for each book in an Obsidian vault, kept in step with its highlights, as Readest's services/obsidian does. Each
//! highlight is a quote followed by an id. A quote is rewritten or removed only while it is what this device last wrote; one
//! that the reader edited or deleted there stays so. All else in the note is the reader's.

use crate::{
    Result, cfi,
    library::{Book, Note, load, store},
};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path, sync::LazyLock};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Vault {
    pub enabled: bool,
    pub folder: String,
}

/// Which note is the book's, and what this device wrote for each highlight.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Written {
    file: String,
    written: BTreeMap<String, String>,
}

struct Quote {
    id: String,
    text: String,
    note: String,
    color: String,
    chapter: String,
    url: String,
    day: String,
    deleted: bool,
}

const HEADING: &str = "# Highlights";

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a pattern of ours")
}

fn hash(value: &str) -> String {
    let mut n = value.encode_utf16().fold(2166136261u32, |n, c| (n ^ u32::from(c)).wrapping_mul(16777619));
    let mut out = Vec::new();
    loop {
        out.push(char::from_digit(n % 36, 36).expect("a digit"));
        n /= 36;
        if n == 0 {
            return out.into_iter().rev().collect();
        }
    }
}

fn block_id(id: &str) -> String {
    format!("^rd-{}", id.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '-' }).collect::<String>())
}

fn quoted(text: &str, prefix: &str) -> Vec<String> {
    text.replace("\r\n", "\n").replace('\r', "\n").trim().split('\n').map(|l| if l.is_empty() { prefix.to_owned() } else { format!("{prefix} {l}") }).collect()
}

fn rendered(q: &Quote, day: &str) -> String {
    let color: String = q.color.to_lowercase().chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    let label = q.chapter.split_whitespace().collect::<Vec<_>>().join(" ").replace('\\', "\\\\").replace('[', "\\[").replace(']', "\\]");
    let url = q.url.replace('(', "%28").replace(')', "%29");
    let date = if day.is_empty() { String::new() } else { format!(" · {day}") };
    let mut lines = vec![format!("> [!quote|{}] [{label}]({url}){date}", if color.is_empty() { "yellow" } else { &color })];
    lines.extend(quoted(&q.text, ">"));
    if !q.note.trim().is_empty() {
        lines.extend([">".to_owned(), "> > [!note]".to_owned()]);
        lines.extend(quoted(&q.note, "> >"));
    }
    lines.join("\n")
}

/// Where a highlight's quote is: its first line, that of its id, and what it says.
fn unit(lines: &[String], id: &str) -> Option<(usize, usize, String)> {
    let id = block_id(id);
    let at = lines.iter().position(|l| l.trim_end() == id)?;
    let mut end = at;
    while end > 0 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    let mut start = end;
    while start > 0 && lines[start - 1].starts_with('>') {
        start -= 1;
    }
    Some((start, at, lines[start..end].join("\n")))
}

fn unit_lines(callout: &str, id: &str) -> Vec<String> {
    callout.split('\n').map(str::to_owned).chain([String::new(), block_id(id)]).collect()
}

/// The note with these highlights in it, and how many of them changed it.
fn merged(existing: &str, progress: Option<i64>, quotes: &[Quote], written: &mut BTreeMap<String, String>) -> (String, usize) {
    static FRONT: LazyLock<Regex> = LazyLock::new(|| re(r"\A---\n(?s:.*?)\n---(?:\n|\z)"));
    static PROGRESS: LazyLock<Regex> = LazyLock::new(|| re(r#"(?m)^["']?progress["']?:.*$"#));
    static ID: LazyLock<Regex> = LazyLock::new(|| re("(?m)^readest_book_id:"));
    static DAY: LazyLock<Regex> = LazyLock::new(|| re(r" · (\d{4}-\d{2}-\d{2})$"));
    let text = existing.replace("\r\n", "\n").replace('\r', "\n");
    let cut = FRONT.find(&text).map_or(0, |m| m.end());
    let (mut front, body) = (text[..cut].to_owned(), &text[cut..]);
    if let Some(progress) = progress {
        let line = format!("progress: {progress}");
        front = if PROGRESS.is_match(&front) { PROGRESS.replace(&front, line.as_str()).into_owned() } else { ID.replace(&front, format!("{line}\nreadest_book_id:").as_str()).into_owned() };
    }
    let mut lines: Vec<String> = body.trim_end().split('\n').map(str::to_owned).collect();
    let mut changed = 0;
    for q in quotes.iter().filter(|q| q.deleted) {
        if let Some((start, at, callout)) = unit(&lines, &q.id).filter(|u| written.get(&q.id) == Some(&hash(&u.2))) {
            let _ = callout;
            lines.drain(start..=at);
            let bare = |i: Option<usize>| i.and_then(|i| lines.get(i)).is_none_or(|l| l.trim().is_empty());
            if bare(start.checked_sub(1)) && bare(Some(start)) && start < lines.len() {
                lines.remove(start);
            }
            changed += 1;
        }
        written.remove(&q.id);
    }
    let active: Vec<&Quote> = quotes.iter().filter(|q| !q.deleted).collect();
    let heading = lines.iter().position(|l| l.trim() == HEADING);
    let mut cursor = active.iter().filter_map(|q| unit(&lines, &q.id)).map(|u| u.0).min().unwrap_or(heading.map_or(lines.len(), |h| h + 1));
    for q in active {
        let there = unit(&lines, &q.id);
        let own = there.as_ref().is_some_and(|u| written.get(&q.id) == Some(&hash(&u.2)));
        // One of this device's keeps its day, also in another time zone.
        let day = there.as_ref().filter(|_| own).and_then(|u| DAY.captures(u.2.split('\n').next()?).map(|c| c[1].to_owned())).unwrap_or_else(|| q.day.clone());
        let new = rendered(q, &day);
        if let Some((start, at, callout)) = there {
            // Written before highlights had their days, it is taken over like one that matches.
            let undated = !written.contains_key(&q.id) && callout == rendered(q, "");
            if callout == new {
                written.insert(q.id.clone(), hash(&new));
            } else if undated || own {
                let with = unit_lines(&new, &q.id);
                cursor = start + with.len();
                lines.splice(start..=at, with);
                written.insert(q.id.clone(), hash(&new));
                changed += 1;
                continue;
            }
            cursor = at + 1;
            continue;
        }
        // Written once and not found: the reader deleted it.
        if written.contains_key(&q.id) {
            continue;
        }
        let mut with = unit_lines(&new, &q.id);
        if cursor > 0 && !lines[cursor - 1].trim().is_empty() {
            with.insert(0, String::new());
        }
        let more = cursor < lines.len() && !lines[cursor].trim().is_empty();
        let long = with.len();
        if more {
            with.push(String::new());
        }
        lines.splice(cursor..cursor, with);
        cursor += long;
        written.insert(q.id.clone(), hash(&new));
        changed += 1;
    }
    (format!("{front}{}\n", lines.join("\n").trim_end()), changed)
}

/// Writes a book's highlights into its note, which is made if need be. `dir` is the book's own folder; `chapter` names the one
/// a place is in. Returns how many highlights changed the note.
pub fn sync(vault: &Vault, dir: &Path, book: &Book, notes: &[Note], chapter: impl Fn(&Note) -> Option<String>) -> Result<usize> {
    let folder = Path::new(&vault.folder);
    let failed = |e: std::io::Error| format!("Obsidian sync failed: {e}");
    let kept = dir.join("obsidian.json");
    let mut state: Written = load(&kept).ok().flatten().unwrap_or_default();
    let mut notes: Vec<&Note> = notes.iter().filter(|n| matches!(n.kind.as_str(), "annotation" | "excerpt")).collect();
    notes.sort_by(|a, b| cfi::compare(&a.cfi, &b.cfi));
    let quotes: Vec<Quote> = notes.into_iter().map(|n| Quote {
        id: n.id.clone(),
        text: n.text.clone().unwrap_or_default(),
        note: n.note.clone(),
        color: n.color.clone().unwrap_or_else(|| "yellow".into()),
        chapter: chapter(n).filter(|c| !c.trim().is_empty()).unwrap_or_else(|| book.title.clone()),
        url: crate::readwise::link(&book.hash, n),
        day: jiff::Timestamp::from_millisecond(n.created_at as i64).map(|t| t.to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d").to_string()).unwrap_or_default(),
        deleted: n.deleted_at.is_some() || n.text.as_deref().unwrap_or_default().is_empty(),
    }).collect();
    if state.file.is_empty() && quotes.iter().all(|q| q.deleted) {
        return Ok(0);
    }
    if !folder.is_dir() {
        return Err("Obsidian sync failed: the vault folder isn't there".into());
    }
    let progress = book.progress.filter(|p| p.1 > 0.).map(|p| (p.0 / p.1 * 100.).round() as i64);
    if state.file.is_empty() || !folder.join(&state.file).exists() {
        // One that was renamed, or that another device made, says whose it is.
        let whose = re(&format!(r"(?m)^readest_book_id:\s*{}\s*$", regex::escape(&book.hash)));
        let found = fs::read_dir(folder).map_err(failed)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "md")).find(|p| fs::read_to_string(p).is_ok_and(|t| whose.is_match(&t)));
        state.file = found.and_then(|p| Some(p.file_name()?.to_string_lossy().into_owned())).unwrap_or_default();
    }
    let existing = if state.file.is_empty() {
        let title: String = book.title.chars().filter(|c| !"[]^|".contains(*c)).map(|c| if "<>:%#\"/\\?*".contains(c) || c < ' ' { ' ' } else { c }).collect();
        let title = Some(title.trim()).filter(|t| !t.is_empty()).unwrap_or("Untitled");
        state.file = (1..).map(|n| if n == 1 { format!("{title}.md") } else { format!("{title} {n}.md") }).find(|f| !folder.join(f).exists()).unwrap_or_default();
        state.written.clear();
        let cover = format!("{}.png", book.hash);
        let has_cover = dir.join("cover.png").exists() && fs::create_dir_all(folder.join("covers")).is_ok() && fs::copy(dir.join("cover.png"), folder.join("covers").join(&cover)).is_ok();
        let said = |text: &str| serde_json::to_string(text).unwrap_or_default();
        let mut lines = vec!["---".to_owned(), format!("title: {}", said(&book.title)), format!("author: {}", said(&book.author))];
        lines.extend(has_cover.then(|| format!("cover: {}", said(&format!("[[{cover}]]")))));
        lines.extend(progress.map(|p| format!("progress: {p}")));
        lines.extend([format!("readest_book_id: {}", book.hash), "tags:".into(), "  - readest".into(), "---".into(), String::new(), HEADING.into(), String::new()]);
        lines.join("\n")
    } else {
        fs::read_to_string(folder.join(&state.file)).map_err(failed)?
    };
    let (text, changed) = merged(&existing, progress, &quotes, &mut state.written);
    if text != existing {
        fs::write(folder.join(&state.file), text).map_err(failed)?;
    }
    store(&kept, &state)?;
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_the_reader_wrote_stays() {
        let quote = |id: &str, text: &str, deleted| Quote { id: id.into(), text: text.into(), note: String::new(), color: "yellow".into(), chapter: "One".into(), url: "https://x/(1)".into(), day: "2026-01-02".into(), deleted };
        let note = "---\ntitle: \"T\"\nreadest_book_id: h\n---\n\n# Highlights\n";
        let mut written = BTreeMap::new();
        let (first, n) = merged(note, Some(5), &[quote("a", "first", false), quote("b", "second", false)], &mut written);
        assert_eq!(n, 2);
        assert_eq!(first, "---\ntitle: \"T\"\nprogress: 5\nreadest_book_id: h\n---\n\n# Highlights\n\n> [!quote|yellow] [One](https://x/%281%29) · 2026-01-02\n> first\n\n^rd-a\n\n> [!quote|yellow] [One](https://x/%281%29) · 2026-01-02\n> second\n\n^rd-b\n");
        assert_eq!(merged(&first, Some(5), &[quote("a", "first", false), quote("b", "second", false)], &mut written), (first.clone(), 0));
        // One is edited there, the other one changes here, and a third one goes.
        let edited = first.replace("> first", "> first, as I say");
        let (second, _) = merged(&edited, Some(6), &[quote("a", "changed", false), quote("b", "second", true)], &mut written);
        assert!(second.contains("first, as I say") && !second.contains("second") && second.contains("progress: 6"), "{second}");
    }
}
