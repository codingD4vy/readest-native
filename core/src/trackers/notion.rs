//! Notion: a page for each book in a database of the reader's, with a few blocks for each highlight. After Readest's
//! NotionClient.ts, whose pages these are, too: a link on each of them says whose highlight it is and what it was made of, so
//! that any device can go on where another left off.

use super::{Account, Answer, Done, Fail, Got, Job, highlights, send};
use crate::library::{Note, load, store};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::{BTreeMap, HashMap}, path::PathBuf, time::Duration};

const SITE: &str = "https://api.notion.com/v1";
const VERSION: &str = "2026-03-11";
/// What one text may have, how many of these a block, and how much a request.
const LONGEST: usize = 2000;
const TEXTS: usize = 20;
const BLOCKS: usize = 100;
const BYTES: usize = 450 << 10;

/// What is there of a highlight: what it was made of, its blocks, and older ones that are still to go.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Made {
    hash: String,
    blocks: Vec<String>,
    stale: Vec<String>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    /// The database's source of data, and the page in it.
    target: String,
    page: String,
    title: String,
    notes: BTreeMap<String, Made>,
}

struct Site<'a> {
    account: &'a Account,
    file: PathBuf,
    kept: Kept,
}

struct State<'a> {
    note: &'a Note,
    hash: String,
    blocks: Vec<Value>,
}

struct Group {
    hash: String,
    blocks: Vec<String>,
    whole: bool,
}

/// The last id in what was pasted: an address, a title with an id, or the id.
fn object_id(typed: &str) -> Option<String> {
    let typed = typed.trim();
    let path = url::Url::parse(typed).map(|u| u.path().to_owned()).unwrap_or_else(|_| typed.to_owned());
    let hex = r"[0-9a-fA-F]";
    let find = |pattern: String| regex::Regex::new(&pattern).ok()?.captures_iter(&path).last().map(|c| c[1].replace('-', "").to_lowercase());
    find(format!(r"(?:^|[^0-9a-fA-F])({hex}{{8}}-{hex}{{4}}-{hex}{{4}}-{hex}{{4}}-{hex}{{12}})\b")).or_else(|| find(format!(r"(?:^|[^0-9a-fA-F])({hex}{{32}})\b")))
}

fn ask(account: &Account, method: &str, path: &str, body: Option<&Value>) -> Result<Got, String> {
    let token = format!("Bearer {}", account.access_token.trim());
    for turn in 0.. {
        let got = send(method, &format!("{}{path}", if cfg!(test) { &account.server } else { SITE }), &[("authorization", &token), ("notion-version", VERSION)], body)?;
        if !matches!(got.status, 429 | 529) || turn == 2 {
            return Ok(got);
        }
        let wait = got.header("retry-after").and_then(|h| h.parse::<f64>().ok()).unwrap_or(0.25 * f64::from(1 << turn));
        std::thread::sleep(Duration::from_secs_f64(wait.clamp(0., 60.)));
    }
    unreachable!()
}

fn good(got: Got) -> Answer<Value> {
    match got.status {
        200..300 => Ok(got.body),
        401 => Err(Fail::Refused),
        status => Err(Fail::Other(got.body["message"].as_str().map(str::to_owned).unwrap_or_else(|| if got.text.is_empty() { format!("HTTP {status}") } else { got.text.chars().take(200).collect() }))),
    }
}

fn children(account: &Account, id: &str) -> Answer<Vec<Value>> {
    let (mut all, mut cursor) = (Vec::new(), String::new());
    loop {
        let mut got = good(ask(account, "GET", &format!("/blocks/{id}/children?page_size=100{cursor}"), None)?)?;
        all.extend(got["results"].as_array_mut().map(std::mem::take).unwrap_or_default());
        match got["next_cursor"].as_str().filter(|_| got["has_more"] == true) {
            Some(next) => cursor = format!("&start_cursor={}", crate::web::encoded(next)),
            None => return Ok(all),
        }
    }
}

/// What books are kept in: given as it is, as the database that has it, or as a page with that database on it.
fn target(account: &Account, id: &str) -> Answer<String> {
    let away = || Fail::Other("The Notion database is unavailable or has not been shared with this integration.".into());
    let many = || Fail::Other("This Notion database has multiple data sources. Paste a data source ID instead.".into());
    let compact = |v: &Value| v.as_str().map(|i| object_id(i).unwrap_or_else(|| i.to_owned()));
    let got = ask(account, "GET", &format!("/data_sources/{id}"), None)?;
    if got.status != 404 {
        return good(got).map_err(|_| away()).map(|g| compact(&g["id"]).unwrap_or_else(|| id.to_owned()));
    }
    let of = |got: Got| -> Answer<String> {
        let got = good(got).map_err(|_| away())?;
        let all = got["data_sources"].as_array().cloned().unwrap_or_default();
        if all.len() > 1 { Err(many()) } else { all.first().and_then(|s| compact(&s["id"])).ok_or_else(away) }
    };
    let got = ask(account, "GET", &format!("/databases/{id}"), None)?;
    if got.status != 404 {
        return of(got);
    }
    let inside: Vec<Value> = children(account, id).map_err(|_| away())?.into_iter().filter(|b| b["type"] == "child_database").collect();
    match &inside[..] {
        [one] => of(ask(account, "GET", &format!("/databases/{}", one["id"].as_str().unwrap_or_default()), None)?),
        [] => Err(away()),
        _ => Err(many()),
    }
}

pub fn connect(mut account: Account) -> Answer<Account> {
    let id = object_id(&account.database_id).ok_or_else(|| "Invalid Notion database ID or URL".to_owned())?;
    let got = ask(&account, "GET", "/users/me", None).map_err(|_| "Unable to connect to Notion. Please check your network connection.".to_owned())?;
    if got.status != 200 {
        return Err(Fail::Refused);
    }
    account.database_id = target(&account, &id)?;
    Ok(account)
}

fn texts(text: &str, look: Option<Value>, link: Option<&str>) -> Vec<Value> {
    let all: Vec<char> = text.chars().collect();
    let parts: Vec<String> = if all.is_empty() { vec![String::new()] } else { all.chunks(LONGEST).map(|c| c.iter().collect()).collect() };
    parts.into_iter().map(|content| {
        let mut out = json!({ "type": "text", "text": { "content": content } });
        if let Some(link) = link {
            out["text"]["link"] = json!({ "url": link });
        }
        if let Some(look) = &look {
            out["annotations"] = look.clone();
        }
        out
    }).collect()
}

fn blocks(kind: &str, texts: &[Value], more: Value) -> Vec<Value> {
    texts.chunks(TEXTS).map(|some| {
        let mut inside = more.clone();
        inside["rich_text"] = some.into();
        let mut out = json!({ "object": "block", "type": kind });
        out[kind] = inside;
        out
    }).collect()
}

fn color(n: &Note) -> &'static str {
    match n.color.as_deref() {
        Some("red") => "red_background",
        Some("yellow") => "yellow_background",
        Some("green") => "green_background",
        Some("blue") => "blue_background",
        Some("violet") => "purple_background",
        _ => "default",
    }
}

fn day(ms: u64) -> String {
    jiff::Timestamp::from_millisecond(ms as i64).unwrap_or_default().to_zoned(jiff::tz::TimeZone::system()).strftime("%Y-%m-%d").to_string()
}

/// The same as the blocks without one: what the reader begins with.
pub const TEMPLATE: &str = "{% if chapter.title %}\n### {{ chapter.title }}\n{% endif %}\n{{ annotation.text | blockquote }}\n{% if annotation.note %}\n\n> [!NOTE]\n{{ annotation.note | blockquote }}\n{% endif %}";

/// The reader's own template for a note, and the book it is of.
#[derive(Clone, Copy)]
pub struct Own<'a> {
    source: &'a str,
    book: &'a str,
    title: &'a str,
}

/// What a book says is written as it is: none of it is taken for Markdown.
fn escaped(text: &str) -> String {
    text.chars().fold(String::new(), |mut out, c| {
        if "\\`*_{}[]()#+-.!|<>~:".contains(c) { out.push('\\') }
        out.push(c);
        out
    })
}

fn filled(own: Own, n: &Note, chapter: Option<&str>) -> String {
    let web = crate::readwise::link(own.book, n);
    crate::passing::from_template(own.source, &json!({
        "title": escaped(own.title), "chapter": { "title": escaped(chapter.unwrap_or_default()) },
        "annotation": {
            "id": n.id, "cfi": n.cfi, "bookHash": own.book, "link": web, "webLink": web, "appLink": crate::readwise::app_link(own.book, n), "text": escaped(n.text.as_deref().unwrap_or_default()), "note": escaped(&n.note),
            "style": n.style, "color": n.color, "page": n.page.map(|p| p as u64), "timestamp": n.updated_at, "createdAt": n.created_at, "updatedAt": n.updated_at,
        }
    }))
}

/// Words, their look, and where they lead.
type Said = (String, Option<Value>, Option<String>);

/// Markdown as Notion's blocks. Quotes have the highlight's color, `> [!NOTE]` begins a callout, and a rule is left out: those part the notes.
fn from_markdown(text: &str, color: &str) -> Vec<Value> {
    use pulldown_cmark::{Event, HeadingLevel, Options, Parser, Tag, TagEnd};
    let (mut out, mut line, mut kind, mut more) = (Vec::new(), Vec::<Said>::new(), "paragraph", json!({}));
    let (mut quotes, mut lists, mut link) = (0, Vec::new(), None::<String>);
    let mut looks = [0; 3];
    let mut ends = |line: &mut Vec<Said>, kind: &str, more: &Value| {
        let mut all: Vec<Value> = std::mem::take(line).into_iter().flat_map(|(text, look, link)| texts(&text, look, link.as_deref())).collect();
        if kind != "quote" {
            if !all.is_empty() { out.extend(blocks(kind, &all, more.clone())) }
            return;
        }
        let said: String = all.iter().filter_map(|t| t["text"]["content"].as_str()).collect();
        let alert = said.strip_prefix("[!").and_then(|r| r.split_once(']')).filter(|a| !a.0.is_empty() && a.0.bytes().all(|b| b.is_ascii_alphanumeric())).map(|a| a.0.to_uppercase());
        let Some(alert) = alert else {
            if !all.is_empty() { out.extend(blocks("quote", &all, more.clone())) }
            return;
        };
        // The mark goes, however many texts it came in, and the space after it.
        let mut goes = alert.chars().count() + 3;
        for t in &mut all {
            let own = t["text"]["content"].as_str().unwrap_or_default();
            let n = own.chars().count();
            let left: String = own.chars().skip(goes).collect();
            goes = goes.saturating_sub(n);
            let left = if goes == 0 { left.trim_start().to_owned() } else { left };
            let stop = !left.is_empty();
            t["text"]["content"] = left.into();
            if stop { break }
        }
        all.retain(|t| t["text"]["content"] != "");
        let sign = match &*alert { "TIP" => "💡", "IMPORTANT" => "❗", "WARNING" => "⚠️", "CAUTION" => "🛑", _ => "📝" };
        out.extend(blocks("callout", &all, json!({ "icon": { "type": "emoji", "emoji": sign }, "color": "gray_background" })));
    };
    for event in Parser::new_ext(text, Options::ENABLE_STRIKETHROUGH) {
        let empty = line.is_empty();
        let mut says = |text: &str, code: bool| {
            let look = (code || looks != [0; 3]).then(|| json!({ "bold": looks[0] > 0, "italic": looks[1] > 0, "strikethrough": looks[2] > 0, "code": code }));
            match line.last_mut() {
                Some(last) if last.1 == look && last.2 == link => last.0 += text,
                _ => line.push((text.to_owned(), look, link.clone())),
            }
        };
        match event {
            Event::Text(t) => says(&t, false),
            Event::Code(t) => says(&t, true),
            Event::Html(t) | Event::InlineHtml(t) => says(&t, false),
            Event::SoftBreak | Event::HardBreak => says("\n", false),
            Event::Start(Tag::Strong) => looks[0] += 1,
            Event::End(TagEnd::Strong) => looks[0] -= 1,
            Event::Start(Tag::Emphasis) => looks[1] += 1,
            Event::End(TagEnd::Emphasis) => looks[1] -= 1,
            Event::Start(Tag::Strikethrough) => looks[2] += 1,
            Event::End(TagEnd::Strikethrough) => looks[2] -= 1,
            Event::Start(Tag::Link { dest_url, .. }) => link = Some(dest_url.to_string()).filter(|u| url::Url::parse(u).is_ok()),
            Event::End(TagEnd::Link) => link = None,
            Event::Start(Tag::Heading { level, .. }) if quotes == 0 => kind = match level { HeadingLevel::H1 => "heading_1", HeadingLevel::H2 => "heading_2", _ => "heading_3" },
            Event::Start(Tag::BlockQuote(_)) => {
                if quotes == 0 {
                    ends(&mut line, kind, &more);
                    (kind, more) = ("quote", json!({ "color": color }));
                }
                quotes += 1;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                quotes -= 1;
                if quotes == 0 {
                    ends(&mut line, kind, &more);
                    (kind, more) = ("paragraph", json!({}));
                }
            }
            Event::Start(Tag::Paragraph) if quotes > 0 && !empty => says("\n\n", false),
            Event::Start(Tag::List(first)) => {
                if quotes == 0 { ends(&mut line, kind, &more) }
                lists.push(first.is_some());
            }
            Event::End(TagEnd::List(_)) => _ = lists.pop(),
            Event::Start(Tag::Item) if quotes == 0 => kind = if lists.last() == Some(&true) { "numbered_list_item" } else { "bulleted_list_item" },
            Event::End(TagEnd::Paragraph) if quotes == 0 && lists.is_empty() => ends(&mut line, kind, &more),
            Event::End(TagEnd::Heading(_) | TagEnd::Item | TagEnd::CodeBlock | TagEnd::HtmlBlock) if quotes == 0 => {
                ends(&mut line, kind, &more);
                kind = "paragraph";
            }
            _ => {}
        }
    }
    ends(&mut line, kind, &more);
    out
}

fn blocks_of(n: &Note, chapter: Option<&str>, headed: bool, marker: Option<&str>, own: Option<Own>) -> Vec<Value> {
    let mut out = vec![json!({ "object": "block", "type": "divider", "divider": {} })];
    out.extend(blocks("paragraph", &texts(&format!("Added on {}", day(n.created_at)), Some(json!({ "italic": true, "color": "gray" })), marker), json!({})));
    if let Some(own) = own {
        out.extend(from_markdown(&filled(own, n, chapter), color(n)));
        return out;
    }
    if let Some(chapter) = chapter.filter(|c| headed && !c.is_empty()) {
        out.extend(blocks("heading_3", &texts(chapter, None, None), json!({})));
    }
    out.extend(blocks("quote", &texts(n.text.as_deref().unwrap_or_default(), None, None), json!({ "color": color(n) })));
    if !n.note.is_empty() {
        out.extend(blocks("callout", &texts(&n.note, None, None), json!({ "icon": { "type": "emoji", "emoji": "📝" }, "color": "gray_background" })));
    }
    out
}

/// Of what a highlight's blocks were made, as Readest reckons it: its fields in this order.
fn hash_of(n: &Note, chapter: Option<&str>, headed: bool, own: Option<Own>) -> String {
    // With a template, what came of it: another one has the notes written anew.
    let made = own.map(|o| format!(r#","blocks":{}"#, Value::from(blocks_of(n, chapter, headed, None, Some(o))))).unwrap_or_default();
    let own = |v: Value| v.to_string();
    crate::shared::md5(&format!(
        r#"{{"text":{},"note":{},"color":{},"chapter":{},"createdAt":{},"includeChapterHeading":{headed}{}}}"#,
        own(json!(n.text)), own(json!(n.note)), own(json!(color(n))), own(json!(chapter)), n.created_at, made,
    ))
}

/// The links in a block.
fn links(block: &Value) -> impl Iterator<Item = &str> {
    let kind = block["type"].as_str().unwrap_or_default();
    block[kind]["rich_text"].as_array().into_iter().flatten().filter_map(|t| t["href"].as_str().or(t["text"]["link"]["url"].as_str()))
}

/// Whose highlight a link says that these blocks are, what they were made of and how many there are.
fn marker(link: &str, book: &str) -> Option<(String, String, usize)> {
    let link = url::Url::parse(link).ok()?;
    let parts: Vec<String> = link.path_segments()?.map(|p| percent_encoding::percent_decode_str(p).decode_utf8_lossy().into_owned()).collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let (id, hash, count) = match parts[..] {
        ["o", "book", b, "annotation", id] if b == book => {
            let made = link.query_pairs().find(|q| q.0 == "notion")?.1.into_owned();
            let (hash, count) = made.split_once('.')?;
            (id.to_owned(), hash.to_owned(), count.parse().ok()?)
        }
        // As earlier versions of Readest wrote it.
        ["notion-sync", "note", b, id, hash, count] if b == book => (id.to_owned(), hash.to_owned(), count.parse().ok()?),
        _ => return None,
    };
    (count > 1).then_some((id, hash, count))
}

fn page_link(book: &str) -> String {
    format!("https://web.readest.com/reader/{book}")
}

fn groups(all: &[Value], book: &str) -> HashMap<String, Vec<Group>> {
    let mut out: HashMap<String, Vec<Group>> = HashMap::new();
    for (at, _) in all.iter().enumerate().filter(|b| b.1["type"] == "divider") {
        let end = all[at + 1..].iter().position(|b| b["type"] == "divider").map_or(all.len(), |n| at + 1 + n);
        let Some((id, hash, count)) = all[at + 1..end].iter().flat_map(links).find_map(|l| marker(l, book)) else { continue };
        let blocks: Vec<String> = all[at..end.min(at + count)].iter().filter_map(|b| b["id"].as_str().map(str::to_owned)).collect();
        let whole = blocks.len() == count;
        out.entry(id).or_default().push(Group { hash, blocks, whole });
    }
    out
}

impl Site<'_> {
    fn ask(&self, method: &str, path: &str, body: Option<&Value>) -> Answer<Value> {
        good(ask(self.account, method, path, body)?)
    }

    /// Written at each step, so that one cut short is gone on with.
    fn keep(&mut self, id: &str, made: Made) -> Answer<()> {
        self.kept.notes.insert(id.to_owned(), made);
        store(&self.file, &self.kept).map_err(Fail::Other)
    }

    fn archive(&self, blocks: &[String]) -> Answer<()> {
        for (_, id) in blocks.iter().enumerate().filter(|(i, b)| !blocks[..*i].contains(b)) {
            let got = ask(self.account, "DELETE", &format!("/blocks/{id}"), None)?;
            if got.status != 404 {
                good(got)?;
            }
        }
        Ok(())
    }

    /// The older blocks of one go.
    fn settle(&mut self, id: &str, made: Made) -> Answer<()> {
        let stale = made.stale.clone();
        self.keep(id, made.clone())?;
        if !stale.is_empty() {
            self.archive(&stale)?;
            self.keep(id, Made { stale: Vec::new(), ..made })?;
        }
        Ok(())
    }

    /// The page that says it is this book's, and what is on it.
    fn find(&mut self, book: &str, title: &str) -> Answer<Option<Vec<Value>>> {
        let mut cursor = None;
        loop {
            let mut body = json!({ "page_size": 100, "filter": { "property": "title", "title": { "equals": title } } });
            if let Some(cursor) = cursor {
                body["start_cursor"] = cursor;
            }
            let got = self.ask("POST", &format!("/data_sources/{}/query", self.kept.target), Some(&body))?;
            for page in got["results"].as_array().into_iter().flatten().filter_map(|p| p["id"].as_str()) {
                let all = children(self.account, page)?;
                let old = format!("https://readest.com/notion-sync/book/{book}");
                if all.iter().flat_map(links).any(|l| l == page_link(book) || l == old) {
                    (self.kept.page, self.kept.title) = (page.to_owned(), title.to_owned());
                    return Ok(Some(all));
                }
            }
            cursor = Some(got["next_cursor"].clone()).filter(|c| got["has_more"] == true && c.is_string());
            if cursor.is_none() {
                return Ok(None);
            }
        }
    }

    fn make(&mut self, book: &str, title: &str) -> Answer<()> {
        let mark = blocks("paragraph", &texts("Synced from Readest", Some(json!({ "italic": true, "color": "gray" })), Some(&page_link(book))), json!({}));
        let body = json!({ "parent": { "type": "data_source_id", "data_source_id": self.kept.target }, "properties": { "title": { "title": texts(title, None, None) } }, "children": mark });
        let got = self.ask("POST", "/pages", Some(&body))?;
        self.kept.page = got["id"].as_str().ok_or_else(|| "Notion did not return the created page id".to_owned())?.to_owned();
        self.kept.title = title.to_owned();
        Ok(())
    }

    /// The book's page: true if it is another than was known, and what is on it if that was asked for.
    fn page(&mut self, book: &str, title: &str, makes: bool) -> Answer<Option<(bool, Option<Vec<Value>>)>> {
        let known = !self.kept.page.is_empty();
        if known {
            let got = ask(self.account, "GET", &format!("/pages/{}", self.kept.page), None)?;
            if got.status != 404 {
                let got = good(got)?;
                if got["archived"] != true && got["in_trash"] != true {
                    if self.kept.title != title {
                        self.ask("PATCH", &format!("/pages/{}", self.kept.page), Some(&json!({ "properties": { "title": { "title": texts(title, None, None) } } })))?;
                        self.kept.title = title.to_owned();
                    }
                    return Ok(Some((false, None)));
                }
            }
            self.kept = Kept { target: std::mem::take(&mut self.kept.target), ..Kept::default() };
        }
        if let Some(all) = self.find(book, title)? {
            return Ok(Some((known, Some(all))));
        }
        if !makes {
            return Ok(None);
        }
        self.kept.notes.clear();
        if let Err(e) = self.make(book, title) {
            // It may be there although no answer came: a second one isn't to be made.
            return self.find(book, title)?.map(|all| Some((true, Some(all)))).ok_or(e);
        }
        Ok(Some((true, Some(Vec::new()))))
    }

    /// What the page has of a highlight becomes what is known of it.
    fn reconcile(&mut self, s: &State, there: &[Group]) -> Answer<()> {
        let all_but = |g: &Group| there.iter().filter(|o| !std::ptr::eq(*o, g)).flat_map(|o| o.blocks.clone()).collect::<Vec<_>>();
        let id = &s.note.id;
        if let Some(g) = there.iter().rfind(|g| g.whole && g.hash == s.hash) {
            return self.settle(id, Made { hash: s.hash.clone(), blocks: g.blocks.clone(), stale: all_but(g) });
        }
        let known = self.kept.notes.get(id);
        if there.iter().any(|g| !g.whole && g.hash == s.hash && known.is_some_and(|k| k.hash == format!("pending:{}", s.hash) && k.blocks == g.blocks)) {
            return Ok(());
        }
        if let Some(g) = there.iter().rfind(|g| g.whole) {
            return self.keep(id, Made { hash: g.hash.clone(), blocks: g.blocks.clone(), stale: all_but(g) });
        }
        let stale: Vec<String> = there.iter().flat_map(|g| g.blocks.clone()).collect();
        if stale.is_empty() && known.is_none() {
            return Ok(());
        }
        self.keep(id, Made { hash: "remote-missing".into(), blocks: Vec::new(), stale })
    }

    /// Adds what is missing of these to the page, as much as may be in one go.
    fn append(&mut self, pending: &[&State]) -> Answer<()> {
        let all: Vec<(&str, &str, &Value)> = pending.iter().flat_map(|s| {
            let done = self.kept.notes.get(&s.note.id).map_or(0, |m| m.blocks.len());
            s.blocks.iter().skip(done).map(|b| (&*s.note.id, &*s.hash, b))
        }).collect();
        let mut rest = &all[..];
        while !rest.is_empty() {
            let mut size = 0;
            let count = rest.iter().take(BLOCKS).take_while(|b| {
                size += b.2.to_string().len() + 1;
                size <= BYTES
            }).count().max(1);
            let (some, later) = rest.split_at(count);
            rest = later;
            let body = json!({ "children": some.iter().map(|b| b.2).collect::<Vec<_>>() });
            let got = self.ask("PATCH", &format!("/blocks/{}/children", self.kept.page), Some(&body))?;
            let ids: Vec<&str> = got["results"].as_array().into_iter().flatten().filter_map(|b| b["id"].as_str()).collect();
            if ids.len() != some.len() {
                return Err(Fail::Other("Notion returned an incomplete block list".into()));
            }
            for (block, (note, ..)) in ids.iter().zip(some) {
                if let Some(made) = self.kept.notes.get_mut(*note) {
                    made.blocks.push((*block).to_owned());
                }
            }
            store(&self.file, &self.kept).map_err(Fail::Other)?;
        }
        Ok(())
    }
}

pub fn notes(job: &Job) -> Answer<Done> {
    let (book, title) = (&*job.book.hash, &*job.book.title);
    let file = job.dir.join("notion.json");
    let kept: Kept = load(&file).ok().flatten().filter(|k: &Kept| k.target == job.account.database_id).unwrap_or_else(|| Kept { target: job.account.database_id.clone(), ..Kept::default() });
    let mut site = Site { account: job.account, file, kept };
    let headed = job.account.include_chapter_heading;
    let source = job.account.rest.get("customTemplate").and_then(Value::as_str).filter(|t| !t.is_empty() && job.account.rest.get("useCustomTemplate") == Some(&true.into()));
    let own = source.map(|source| Own { source, book, title });
    let states: Vec<State> = highlights(job.notes).map(|note| {
        if note.deleted_at.is_some() || note.text.as_deref().unwrap_or_default().is_empty() {
            return State { note, hash: crate::shared::md5(r#"{"deleted":true}"#), blocks: Vec::new() };
        }
        let chapter = (job.chapter)(note);
        let chapter = chapter.as_deref();
        let hash = hash_of(note, chapter, headed, own);
        let count = blocks_of(note, chapter, headed, None, own).len();
        let link = crate::readwise::link(book, note);
        let link = format!("{link}{}notion={hash}.{count}", if link.contains('?') { '&' } else { '?' });
        State { note, blocks: blocks_of(note, chapter, headed, Some(&link), own), hash }
    }).collect();
    let said = |changed: usize| Done { says: if changed == 0 { "No new Notion note changes to sync." } else { "Notes synced to Notion" }.into(), ..Done::default() };
    if states.is_empty() {
        return Ok(said(0));
    }
    let known = |site: &Site, s: &State| site.kept.notes.get(&s.note.id).is_some_and(|m| !m.hash.starts_with("pending:") || !m.blocks.is_empty());
    let any = states.iter().any(|s| !s.blocks.is_empty());
    let writes = states.iter().any(|s| !s.blocks.is_empty() && site.kept.notes.get(&s.note.id).is_none_or(|m| m.hash != s.hash));
    let unsure = states.iter().any(|s| !known(&site, s));
    let had_page = !site.kept.page.is_empty();
    let page = if any && (writes || !had_page || site.kept.title != title) || !any && unsure { site.page(book, title, any)? } else { None };
    if let Some((other, all)) = page.as_ref().filter(|p| unsure || !had_page || p.0) {
        let there = match all {
            Some(all) => groups(all, book),
            None => groups(&children(job.account, &site.kept.page)?, book),
        };
        for s in &states {
            if *other || !had_page || !known(&site, s) {
                site.reconcile(s, there.get(&s.note.id).map_or(&[], |g| g))?;
            }
        }
    }
    let (mut pending, mut changed) = (Vec::new(), 0);
    for s in &states {
        let made = site.kept.notes.get(&s.note.id).cloned();
        if let Some(made) = made.clone().filter(|m| m.hash == s.hash) {
            if !made.stale.is_empty() {
                site.settle(&s.note.id, made)?;
            }
            continue;
        }
        let waits = format!("pending:{}", s.hash);
        let old = made.clone().map(|m| [m.blocks, m.stale].concat()).unwrap_or_default();
        if s.blocks.is_empty() {
            if made.is_some() {
                site.settle(&s.note.id, Made { hash: s.hash.clone(), blocks: Vec::new(), stale: old })?;
                changed += 1;
            }
            continue;
        }
        if made.is_none_or(|m| m.hash != waits) {
            site.keep(&s.note.id, Made { hash: waits, blocks: Vec::new(), stale: old })?;
        }
        pending.push(s);
    }
    if !pending.is_empty() {
        site.append(&pending)?;
        for s in &pending {
            let made = site.kept.notes[&s.note.id].clone();
            site.settle(&s.note.id, Made { hash: s.hash.clone(), ..made })?;
            changed += 1;
        }
    }
    Ok(said(changed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_tells_whose_blocks_they_are() {
        assert_eq!(object_id("https://www.notion.so/me/Books-0123456789abcdef0123456789ABCDEF?v=1").as_deref(), Some("0123456789abcdef0123456789abcdef"));
        assert_eq!(object_id("01234567-89ab-cdef-0123-456789abcdef").as_deref(), Some("0123456789abcdef0123456789abcdef"));
        let n = Note { id: "n1".into(), kind: "annotation".into(), cfi: "epubcfi(/6/4!/4)".into(), text: Some("x".repeat(4500)), note: "mine".into(), color: Some("violet".into()), created_at: 1_700_000_000_000, ..Note::default() };
        let link = format!("{}&notion=abc.5", crate::readwise::link("h", &n));
        let mut made = blocks_of(&n, Some("One"), true, Some(&link), None);
        assert_eq!((made.len(), made[3]["quote"]["rich_text"].as_array().unwrap().len(), &made[3]["quote"]["color"]), (5, 3, &json!("purple_background")));
        made.iter_mut().enumerate().for_each(|(i, b)| b["id"] = format!("b{i}").into());
        let there = groups(&made, "h");
        assert!(there["n1"][0].whole && there["n1"][0].hash == "abc" && there["n1"][0].blocks.len() == 5 && groups(&made, "other").is_empty());
        assert!(!groups(&made[..4], "h")["n1"][0].whole);
    }
}

#[test]
fn a_template_becomes_blocks() {
    let note = Note { text: Some("__init__ and # 1".into()), note: "Look *here*".into(), color: Some("yellow".into()), ..Note::new("annotation", "epubcfi(/6/2)".into(), String::new()) };
    let own = |source| Own { source, book: "h", title: "A Book" };
    // The one to begin with says what is said without it.
    assert_eq!(blocks_of(&note, Some("One."), true, None, Some(own(TEMPLATE))), blocks_of(&note, Some("One."), true, None, None));
    assert_ne!(hash_of(&note, None, true, Some(own(TEMPLATE))), hash_of(&note, None, true, None));
    let all = from_markdown("# {{x}}\n\n- **a** b\n- [c](https://example.org/)\n\n---\n\n1. d\n\nplain", "default");
    assert_eq!(all.iter().map(|b| b["type"].as_str().unwrap()).collect::<Vec<_>>(), ["heading_1", "bulleted_list_item", "bulleted_list_item", "numbered_list_item", "paragraph"]);
    assert_eq!((&all[1]["bulleted_list_item"]["rich_text"][0]["annotations"]["bold"], &all[2]["bulleted_list_item"]["rich_text"][0]["text"]["link"]["url"]), (&json!(true), &json!("https://example.org/")));
}
