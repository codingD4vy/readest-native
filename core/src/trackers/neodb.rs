//! NeoDB: servers that run the same software, each with books of its own numbering. After Readest's NeoDBClient.ts.

use super::{Account, Answer, Done, Fail, Found, Got, Job, highlights, send, strings, text, words};
use crate::library::Note;
use serde_json::{Map, Value, json};
use std::cell::OnceCell;

const DEFAULT: &str = "https://neodb.social";

struct Server<'a> {
    account: &'a Account,
    visibility: OnceCell<Value>,
}

/// "neodb.social" as "https://neodb.social".
fn origin(typed: &str) -> Option<String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Some(DEFAULT.into());
    }
    let url = if typed.starts_with("http://") || typed.starts_with("https://") { typed.to_owned() } else { format!("https://{typed}") };
    Some(url::Url::parse(&url).ok()?.origin().ascii_serialization())
}

pub fn connect(mut account: Account) -> Answer<Account> {
    account.server = origin(&account.server).ok_or_else(|| "Enter a valid server address".to_owned())?;
    let me = Server::of(&account).ask("GET", "/api/me", None)?;
    account.username = me["username"].as_str().unwrap_or_default().to_owned();
    Ok(account)
}

/// Only the longer kind of ISBN is found.
fn isbn_13(isbn: &str) -> String {
    let digits: String = isbn.chars().filter(|c| !c.is_whitespace() && *c != '-').collect::<String>().to_uppercase();
    if !is_isbn(&digits) || digits.len() != 10 {
        return digits;
    }
    let core = format!("978{}", &digits[..9]);
    let sum: u32 = core.bytes().enumerate().map(|(i, b)| u32::from(b - b'0') * if i % 2 == 1 { 3 } else { 1 }).sum();
    format!("{core}{}", (10 - sum % 10) % 10)
}

fn is_isbn(text: &str) -> bool {
    let b = text.as_bytes();
    b.len() == 13 && b.iter().all(u8::is_ascii_digit) || b.len() == 10 && b[..9].iter().all(u8::is_ascii_digit) && (b[9].is_ascii_digit() || b[9].eq_ignore_ascii_case(&b'X'))
}

/// Whether a name is a whole run of the words of the authors: "J.R.R. Tolkien" is in "JRR Tolkien", and "Ann" isn't in "Joanne".
fn has_author(all: &[String], name: &str) -> bool {
    let target = words(name).concat();
    !target.is_empty() && (0..all.len()).any(|from| {
        let mut run = String::new();
        all[from..].iter().any(|w| {
            run += w;
            run == target
        })
    })
}

/// The passage as a quote, and under it what the reader wrote.
fn content(n: &Note) -> String {
    let quote: Vec<String> = text(n).lines().map(|l| format!("> {l}")).collect();
    let thought = n.note.trim();
    if thought.is_empty() { quote.join("\n") } else { format!("{}\n\n{thought}", quote.join("\n")) }
}

fn same(a: &str, b: &str) -> bool {
    a.replace("\r\n", "\n").trim() == b.replace("\r\n", "\n").trim()
}

impl<'a> Server<'a> {
    fn of(account: &'a Account) -> Self {
        Self { account, visibility: OnceCell::new() }
    }

    fn get(&self, method: &str, path: &str, body: Option<&Value>) -> Answer<Got> {
        Ok(send(method, &format!("{}{path}", self.account.server), &[("authorization", &format!("Bearer {}", self.account.access_token))], body)?)
    }

    fn check(got: Got) -> Answer<Value> {
        match got.status {
            401 => Err(Fail::Refused),
            200..300 => Ok(got.body),
            status => Err(Fail::Other(format!("NeoDB API error (HTTP {status}){}", got.body["message"].as_str().map(|m| format!(": {m}")).unwrap_or_default()))),
        }
    }

    fn ask(&self, method: &str, path: &str, body: Option<&Value>) -> Answer<Value> {
        Self::check(self.get(method, path, body)?)
    }

    /// What is sent is seen by whom the reader chose there.
    fn visibility(&self) -> Answer<Value> {
        if let Some(v) = self.visibility.get() {
            return Ok(v.clone());
        }
        let v = self.ask("GET", "/api/me/preference", None)?["default_visibility"].clone();
        Ok(self.visibility.get_or_init(|| v).clone())
    }

    fn search(&self, words: &str) -> Answer<Vec<Value>> {
        let mut all = self.ask("GET", &format!("/api/catalog/search?category=book&query={}", crate::web::encoded(words)), None)?;
        Ok(all["data"].as_array_mut().map(std::mem::take).unwrap_or_default().into_iter().filter(|i| i["category"] == "book").collect())
    }

    fn linked(&self, item: &Value) -> Value {
        json!({ "server": self.account.server, "uuid": item["uuid"], "title": item["title"] })
    }

    /// An ISBN that it confirms is taken as it is. Otherwise the title and an author must be the same: the reader's notes would
    /// be on someone else's book.
    fn link(&self, job: &Job) -> Answer<Value> {
        if let Some(link) = &job.link {
            return Ok(link.clone());
        }
        let book = job.book;
        let isbn = book.metadata.as_ref().and_then(|m| m["isbn"].as_str()).map(isbn_13).filter(|i| !i.is_empty());
        if let Some(isbn) = isbn
            && let Some(hit) = self.search(&isbn)?.iter().find(|i| i["isbn"].as_str().is_some_and(|i| isbn_13(i) == isbn))
        {
            return Ok(self.linked(hit));
        }
        let (title, authors) = (words(&book.title), words(&book.author));
        for query in [format!("{} {}", book.title, book.author).trim().to_owned(), book.title.clone()] {
            let hits = self.search(&query)?;
            if let Some(hit) = hits.iter().find(|i| words(i["title"].as_str().unwrap_or_default()) == title && strings(&i["author"]).iter().any(|a| has_author(&authors, a))) {
                return Ok(self.linked(hit));
            }
        }
        Err(Fail::Unmatched("Unable to find this book on NeoDB. Use Link Book to choose it.".into()))
    }

    fn notes_of(&self, uuid: &str) -> Answer<Vec<(String, String)>> {
        let mut all = Vec::new();
        for page in 1.. {
            let got = self.ask("GET", &format!("/api/me/note/item/{uuid}/?page={page}"), None)?;
            all.extend(got["data"].as_array().into_iter().flatten().filter_map(|n| Some((n["uuid"].as_str()?.to_owned(), n["content"].as_str().unwrap_or_default().to_owned()))));
            if page >= got["pages"].as_u64().unwrap_or(1) {
                break;
            }
        }
        Ok(all)
    }
}

/// On the shelf of what is being read, or finished at the end, and the part that is read. A book that the reader put among
/// those finished or dropped stays there.
pub fn progress(job: &Job) -> Answer<Value> {
    let server = Server::of(job.account);
    let link = server.link(job)?;
    let uuid = crate::web::encoded(link["uuid"].as_str().unwrap_or_default());
    let path = format!("/api/me/shelf/item/{uuid}");
    let got = server.get("GET", &path, None)?;
    let mark = if got.status == 404 { None } else { Some(Server::check(got)?) };
    let percent = job.progress.filter(|p| p.1 > 0.).map(|p| ((p.0 / p.1).clamp(0., 1.) * 100.).floor() as u32);
    let shelf = if percent == Some(100) { "complete" } else { "progress" };
    let now = mark.as_ref().and_then(|m| m["shelf_type"].as_str());
    if matches!(now, None | Some("wishlist")) || now == Some("progress") && shelf == "complete" {
        // It is replaced as a whole: what else is there goes back as it was.
        let mut body = json!({ "shelf_type": shelf });
        if let Some(m) = &mark {
            let or = |key: &str, other: Value| if m[key].is_null() { other } else { m[key].clone() };
            (body["rating_grade"], body["comment_text"], body["tags"]) = (or("rating_grade", 0.into()), or("comment_text", "".into()), or("tags", json!([])));
        }
        body["visibility"] = match mark.as_ref().map(|m| m["visibility"].clone()).filter(|v| !v.is_null()) {
            Some(v) => v,
            None => server.visibility()?,
        };
        server.ask("POST", &path, Some(&body))?;
    }
    if let Some(percent) = percent {
        server.ask("POST", &format!("{path}/progress"), Some(&json!({ "type": "percentage", "value": percent.to_string() })))?;
    }
    Ok(link)
}

/// Only notes that were sent from here are changed or removed, by what the link remembers of them.
pub fn notes(job: &Job) -> Answer<Done> {
    let server = Server::of(job.account);
    let mut link = server.link(job)?;
    let uuid = crate::web::encoded(link["uuid"].as_str().unwrap_or_default());
    let there = server.notes_of(&uuid)?;
    let mut posted: Map<String, Value> = link["notes"].as_object().cloned().unwrap_or_default();
    let mut taken: Vec<String> = posted.values().filter_map(|v| v.as_str().map(str::to_owned)).collect();
    let (mut new, mut updated, mut deleted) = (0, 0, 0);
    let mut one = |n: &Note| -> Answer<()> {
        let mine = posted.get(&n.id).and_then(Value::as_str).and_then(|id| there.iter().find(|t| t.0 == id));
        let remove = |id: &str| server.ask("DELETE", &format!("/api/me/note/{}", crate::web::encoded(id)), None).map(drop);
        if n.deleted_at.is_some() {
            if let Some((id, _)) = mine {
                remove(id)?;
                deleted += 1;
            }
            posted.remove(&n.id);
            return Ok(());
        }
        let content = content(n);
        if mine.is_some_and(|m| same(&m.1, &content)) {
            return Ok(());
        }
        // Another device may have sent it, which only that one remembers.
        let twin = there.iter().find(|t| !taken.contains(&t.0) && same(&t.1, &content)).map(|t| t.0.clone());
        let had = mine.is_some();
        if let Some((id, _)) = mine {
            remove(id)?;
        }
        let known = twin.is_some();
        let id = match twin {
            Some(id) => id,
            None => server.ask("POST", &format!("/api/me/note/item/{uuid}/"), Some(&json!({ "title": "", "content": content, "visibility": server.visibility()? })))?["uuid"].as_str().unwrap_or_default().to_owned(),
        };
        posted.insert(n.id.clone(), id.clone().into());
        taken.push(id);
        if had { updated += 1 } else if !known { new += 1 }
        Ok(())
    };
    let failed = highlights(job.notes).filter(|n| !text(n).is_empty()).try_for_each(&mut one).err();
    link["notes"] = posted.into();
    let says = if new + updated + deleted == 0 { "No new NeoDB note changes to sync.".into() } else { format!("NeoDB synced: {new} new, {updated} updated, {deleted} deleted") };
    Ok(Done { link: Some(link), says, failed })
}

pub fn search(account: &Account, query: &str) -> Answer<Vec<Found>> {
    let (server, query) = (Server::of(account), query.trim());
    let found = if query.starts_with("http://") || query.starts_with("https://") {
        let got = server.get("GET", &format!("/api/catalog/fetch?url={}", crate::web::encoded(query)), None)?;
        match got.status {
            202 => return Err(Fail::Other("NeoDB is still importing this book. Try again in a minute.".into())),
            422 => return Err(Fail::Other("NeoDB can’t import books from this site.".into())),
            _ => Some(Server::check(got)?).filter(|i| i["category"] == "book").into_iter().collect(),
        }
    } else {
        let bare: String = query.chars().filter(|c| !c.is_whitespace() && *c != '-').collect();
        server.search(&if is_isbn(&bare) { isbn_13(&bare) } else { query.to_owned() })?
    };
    Ok(found.iter().map(|i| {
        let edition = [strings(&i["publisher"]).first().map(|p| (*p).to_owned()), i["pub_year"].as_u64().map(|y| y.to_string())];
        let about: Vec<String> = Some(strings(&i["author"]).join(", ")).into_iter().chain(edition.into_iter().flatten()).filter(|t| !t.is_empty()).collect();
        Found { title: i["title"].as_str().unwrap_or_default().to_owned(), about: about.join(" · "), cover: i["cover_image_url"].as_str().filter(|u| !u.is_empty()).map(str::to_owned), link: server.linked(i) }
    }).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_numbers_are_told_apart() {
        assert!(has_author(&words("JRR Tolkien"), "J.R.R. Tolkien") && has_author(&words("Percy Shelley, Mary Shelley"), "Mary Shelley") && !has_author(&words("Joanne Smith"), "Ann"));
        assert_eq!(isbn_13("0-306-40615-2"), "9780306406157");
        assert_eq!(origin(" neodb.social/ ").as_deref(), Some("https://neodb.social"));
    }
}
