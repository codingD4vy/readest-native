//! AniList: how many chapters of a manga are read (after Readest's services/anilist). A series is linked, not a book; the
//! links are in the account, by the name of the series.

use super::{Account, Answer, Fail, Found, Job};
use crate::{formats::comic, library::Book};
use serde_json::{Value, json};
use std::sync::Arc;

#[cfg(not(test))]
const SERVER: &str = "https://graphql.anilist.co";
/// AniList shows the token on a page of its own, for apps that nothing can lead back to.
pub const PIN: &str = "https://anilist.co/api/v2/oauth/pin";

pub fn token_page(client: &str) -> String {
    format!("https://anilist.co/api/v2/oauth/authorize?client_id={}&response_type=token", crate::web::encoded(client.trim()))
}

fn ask(account: &Account, query: &str, with: Value) -> Answer<Value> {
    #[cfg(not(test))]
    let server = SERVER;
    #[cfg(test)]
    let server = &*account.server;
    let got = super::send("POST", server, &[("authorization", &format!("Bearer {}", account.access_token))], Some(&json!({ "query": query, "variables": with })))?;
    let says = got.body["errors"][0]["message"].as_str();
    match got.status {
        401 => Err(Fail::Refused),
        _ if says == Some("Invalid token") => Err(Fail::Refused),
        404 => Err(Fail::Unmatched("This manga is no longer on AniList.".into())),
        429 => Err(Fail::Other("AniList is busy. Try again in a minute.".into())),
        200..300 if got.body["data"].is_object() => Ok(got.body["data"].clone()),
        status => Err(Fail::Other(says.map_or_else(|| format!("HTTP {status}"), str::to_owned))),
    }
}

pub fn connect(mut account: Account) -> Answer<Account> {
    account.access_token = account.access_token.trim().to_owned();
    account.username = ask(&account, "{ Viewer { name } }", json!({}))?["Viewer"]["name"].as_str().unwrap_or_default().to_owned();
    // It may be somebody else now.
    for link in account.rest.get_mut("series").and_then(Value::as_object_mut).into_iter().flatten() {
        link.1["progress"] = 0.into();
    }
    account.auto_sync = true;
    Ok(account)
}

/// The series of a comic that is a chapter of it, and which: a whole volume doesn't say.
pub fn chapter_of(book: &Book) -> Option<(String, f64)> {
    let file = book.original_filename.as_deref().or(book.source_title.as_deref()).unwrap_or(&book.title);
    if book.format != "CBZ" || comic::is_volume(file) {
        return None;
    }
    let (series, number) = book.series()?;
    let digits: String = number?.trim().chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
    Some((series.trim().to_owned(), digits.parse().ok()?)).filter(|s| !s.0.is_empty())
}

/// The last chapter of a series that is finished.
pub fn finished(series: &str, books: &[Arc<Book>]) -> f64 {
    books.iter().filter(|b| b.deleted_at.is_none() && b.reading_status.as_deref() == Some("finished")).filter_map(|b| chapter_of(b)).filter(|c| c.0 == series).fold(0.0, |last, c| last.max(c.1.floor()))
}

pub fn link(account: &Account, book: &Book) -> Option<Value> {
    account.rest.get("series")?.get(chapter_of(book)?.0).cloned()
}

pub fn search(account: &Account, asked: &str) -> Answer<Vec<Found>> {
    let got = ask(account, "query ($text: String) { Viewer { options { displayAdultContent } } Page(perPage: 20) { media(search: $text, type: MANGA, format_not: NOVEL) { id isAdult title { userPreferred } startDate { year } coverImage { medium } staff(perPage: 1, sort: RELEVANCE) { nodes { name { userPreferred } } } } } }", json!({ "text": asked }))?;
    let adult = got["Viewer"]["options"]["displayAdultContent"] == true;
    Ok(got["Page"]["media"].as_array().into_iter().flatten().filter(|m| adult || m["isAdult"] != true).map(|m| {
        let title = m["title"]["userPreferred"].as_str().unwrap_or_default().to_owned();
        let about = [m["staff"]["nodes"][0]["name"]["userPreferred"].as_str().map(str::to_owned), m["startDate"]["year"].as_u64().map(|y| y.to_string())];
        Found { about: about.into_iter().flatten().collect::<Vec<_>>().join(" · "), cover: m["coverImage"]["medium"].as_str().map(str::to_owned), link: json!({ "mediaId": m["id"], "title": title, "progress": 0 }), title }
    }).collect())
}

/// Says up to which chapter a series is read, never back. The link as it is then, and what to say.
pub fn progress(job: &Job) -> Answer<(Value, String)> {
    let mut link = job.link.clone().ok_or_else(|| Fail::Unmatched("Link this series first, with Link Series.".into()))?;
    let number = |v: &Value| v.as_f64().unwrap_or(0.0);
    if job.finished <= 0.0 {
        return Err(Fail::Unmatched("No finished chapter to send to AniList yet.".into()));
    }
    let says = |link: &Value, to: f64| format!("AniList: chapter {to} of “{}”", link["title"].as_str().unwrap_or_default());
    if job.finished <= number(&link["progress"]) && !job.by_hand {
        return Ok((link, String::new()));
    }
    let there = ask(job.account, "query ($mediaId: Int) { Media(id: $mediaId, type: MANGA) { chapters mediaListEntry { progress status } } }", json!({ "mediaId": link["mediaId"] }))?;
    let (entry, all) = (&there["Media"]["mediaListEntry"], number(&there["Media"]["chapters"]));
    let mut to = number(&entry["progress"]);
    if !entry.is_object() || to < job.finished && entry["status"] != "COMPLETED" {
        let status = if entry["status"] == "REPEATING" { "REPEATING" } else if all > 0.0 && job.finished >= all { "COMPLETED" } else { "CURRENT" };
        let set = ask(job.account, "mutation ($mediaId: Int, $chapter: Int, $status: MediaListStatus) { SaveMediaListEntry(mediaId: $mediaId, progress: $chapter, status: $status) { progress } }", json!({ "mediaId": link["mediaId"], "chapter": job.finished as u64, "status": status }))?;
        to = number(&set["SaveMediaListEntry"]["progress"]);
    }
    link["progress"] = to.max(job.finished).into();
    Ok((link.clone(), says(&link, to)))
}
