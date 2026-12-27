//! Pagebound, by the addresses its own site asks (after Readest's PageboundClient.ts): it has no public API. `access_token` is
//! what a session is renewed with; what a request needs is asked for with that.

use super::{Account, Answer, Fail, Found, Got, Job, words};
use serde_json::{Value, json};
use std::{collections::HashMap, sync::Mutex};

#[cfg(not(test))]
const API: &str = "https://prod-pagebound-api.onrender.com/api/v1";
#[cfg(not(test))]
const SIGN_IN: &str = "https://identitytoolkit.googleapis.com/v1/accounts:signInWithPassword";
#[cfg(not(test))]
const RENEW: &str = "https://securetoken.googleapis.com/v1/token";
/// Pagebound's own, which its site has for everyone to see.
const KEY: &str = "AIzaSyDCfBJ51pRZgHueBfBz0KNDiPNev1ClnGg";
#[cfg(not(test))]
const SEARCH: &str = "https://hztadco4ku1vqi6lp.a1.typesense.net/collections/books/documents/search";
const SEARCH_KEY: &str = "SgSrp2Vx4V4wjJAwnME6uWUufNdi9BxM";

/// What requests are signed with, by what it was got with.
static TOKENS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

/// Where all of it is asked: in tests a server of our own is all three.
struct Site {
    api: String,
    sign_in: String,
    renew: String,
    search: String,
}

fn site(account: &Account) -> Site {
    #[cfg(test)]
    return Site { api: account.server.clone(), sign_in: format!("{}/sign-in", account.server), renew: format!("{}/renew", account.server), search: format!("{}/search", account.server) };
    #[cfg(not(test))]
    {
        let _ = account;
        Site { api: API.into(), sign_in: SIGN_IN.into(), renew: RENEW.into(), search: SEARCH.into() }
    }
}

fn why(got: &Got, what: &str) -> Fail {
    let e = &got.body["error"];
    Fail::Other(e.as_str().or(e["message"].as_str()).map_or_else(|| format!("{what} (HTTP {})", got.status), str::to_owned))
}

fn good(got: Got) -> Answer<Value> {
    if (200..300).contains(&got.status) { Ok(got.body) } else { Err(why(&got, "Pagebound API error")) }
}

fn exchanged(site: &Site, id: &str) -> Answer<String> {
    let got = super::send("POST", &format!("{}/auth/firebase_auth", site.api), &[], Some(&json!({ "id_token": id })))?;
    got.body["token"].as_str().map(str::to_owned).ok_or_else(|| why(&got, "Pagebound sign-in failed"))
}

/// The password is in the place of the token until the session is there; it isn't kept.
pub fn connect(mut account: Account) -> Answer<Account> {
    let site = site(&account);
    let said = json!({ "email": account.username, "password": account.access_token, "returnSecureToken": true });
    let got = super::send("POST", &format!("{}?key={KEY}", site.sign_in), &[], Some(&said))?;
    let (Some(id), Some(again)) = (got.body["idToken"].as_str(), got.body["refreshToken"].as_str()) else { return Err(why(&got, "Pagebound sign-in failed")) };
    let token = exchanged(&site, id)?;
    TOKENS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(again.to_owned(), token);
    account.access_token = again.to_owned();
    Ok(account)
}

/// A session can be had still.
pub fn answers(account: &Account) -> Answer<()> {
    Session::renewed(account, site(account)).map(drop)
}

struct Session {
    site: Site,
    token: String,
}

impl Session {
    fn of(account: &Account) -> Answer<Self> {
        let site = site(account);
        let known = TOKENS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().and_then(|t| t.get(&account.access_token).cloned());
        if let Some(token) = known {
            let new = Self { site, token };
            if new.send("GET", "/auth/get_authed_user", None)?.status < 300 {
                return Ok(new);
            }
            return Self::renewed(account, new.site);
        }
        Self::renewed(account, site)
    }

    fn renewed(account: &Account, site: Site) -> Answer<Self> {
        let got = super::send("POST", &format!("{}?key={KEY}", site.renew), &[], Some(&json!({ "grant_type": "refresh_token", "refresh_token": account.access_token })))?;
        let token = exchanged(&site, got.body["id_token"].as_str().ok_or(Fail::Refused)?)?;
        TOKENS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().insert(account.access_token.clone(), token.clone());
        Ok(Self { site, token })
    }

    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Answer<Got> {
        Ok(super::send(method, &format!("{}{path}", self.site.api), &[("authorization", &format!("Bearer {}", self.token))], body)?)
    }

    fn ask(&self, method: &str, path: &str, body: Option<&Value>) -> Answer<Value> {
        good(self.send(method, path, body)?)
    }

    fn set_status(&self, uuid: &str, status: &str) -> Answer<()> {
        let day = today();
        let when = if status == "current" { "started_reading_at" } else { "finished_reading_at" };
        self.ask("PUT", &format!("/user_books/{}", crate::web::encoded(uuid)), Some(&json!({ "status": status, "date": day, when: day }))).map(drop)
    }
}

fn today() -> String {
    jiff::Zoned::now().strftime("%-m/%-d/%Y").to_string()
}

pub fn search(account: &Account, asked: &str) -> Answer<Vec<Found>> {
    let url = format!("{}?q={}&query_by=title,author_name&limit=10&num_typos=2&sort_by=rating_count:desc", site(account).search, crate::web::encoded(asked.trim()));
    let got = super::send("GET", &url, &[("x-typesense-api-key", SEARCH_KEY)], None)?;
    let hits = got.body["hits"].as_array().ok_or_else(|| Fail::Other(format!("Pagebound search failed (HTTP {})", got.status)))?;
    Ok(hits.iter().filter_map(|h| {
        let d = &h["document"];
        let id = d["id"].as_str().and_then(|i| i.parse::<u64>().ok()).or(d["id"].as_u64())?;
        let text = |k: &str| d[k].as_str().unwrap_or_default().to_owned();
        Some(Found { title: text("title"), about: text("author_name"), cover: Some(text("image_url")).filter(|c| !c.is_empty()), link: json!({ "bookId": id, "uuid": text("uuid"), "title": text("title") }) })
    }).filter(|f| f.link["uuid"] != "").collect())
}

/// Which book it is: one of the same name, by the same author if there is such a one.
fn found(job: &Job) -> Answer<Value> {
    if let Some(link) = &job.link {
        return Ok(link.clone());
    }
    let name = |t: &str| words(t).join(" ");
    // Without what is in brackets at the end, and either side of a colon.
    let title = job.book.title.trim();
    let mut base = title;
    while let Some(cut) = base.strip_suffix([')', ']']).and_then(|b| b.rfind(['(', '['])).filter(|i| *i > 0) {
        base = base[..cut].trim_end();
    }
    let mut asked: Vec<String> = vec![title.to_owned(), base.to_owned()];
    asked.extend([title, base].into_iter().filter(|t| t.contains(':')).flat_map(|t| t.split(':')).map(name).filter(|p| !p.is_empty()));
    let names: Vec<String> = asked.iter().map(|a| name(a)).collect();
    let author = words(&job.book.author).concat();
    asked.dedup();
    for q in asked {
        let mut hits = search(job.account, &q)?;
        hits.retain(|h| names.contains(&name(&h.title)));
        let at = hits.iter().position(|h| words(&h.about).concat() == author).unwrap_or(0);
        if let Some(hit) = hits.into_iter().nth(at) {
            return Ok(hit.link);
        }
    }
    Err(Fail::Unmatched("Unable to find this book on Pagebound. Use Link Book to choose it.".into()))
}

fn number(v: &Value) -> f64 {
    v.as_f64().or(v.as_str().and_then(|s| s.parse().ok())).unwrap_or(0.0)
}

pub fn progress(job: &Job) -> Answer<Value> {
    let session = Session::of(job.account)?;
    let link = found(job)?;
    let path = format!("/books/{}", crate::web::encoded(link["uuid"].as_str().unwrap_or_default()));
    let mut there = session.ask("GET", &path, None)?;
    match there["user_book"]["status"].as_str() {
        Some("finished") => return Err(Fail::Unmatched("This book is already marked as finished on Pagebound".into())),
        Some("current") => {}
        Some(_) => {
            session.set_status(there["user_book"]["uuid"].as_str().unwrap_or_default(), "current")?;
            there = session.ask("GET", &path, None)?;
        }
        None => {
            let (day, pages) = (today(), Some(number(&there["book"]["page_count"])).filter(|p| *p > 0.0));
            session.ask("POST", "/user_books", Some(&json!({
                "user_book": { "book_id": there["book"]["id"], "status": "current", "owned": false, "muted": false }, "shelf_ids": [], "date": day, "started_reading_at": day,
                "finished_reading_at": null, "challenge_year": null, "format": "digital", "tracking_mode": "pages", "total_page_count": pages, "total_minutes": null,
            })))?;
            there = session.ask("GET", &path, None)?;
        }
    }
    let own = &there["user_book"];
    let reading = Some(&own["current_reading_instance"]).filter(|r| r.is_object()).or_else(|| own["reading_instances"].as_array()?.iter().find(|r| r["current"] == true));
    let reading = reading.ok_or_else(|| Fail::Other("No active Pagebound reading session".into()))?;
    let part = job.progress.filter(|p| p.1 > 0.0).map_or(0.0, |p| (p.0 / p.1).clamp(0.0, 1.0));
    let percent = (part * 100.0).floor();
    let pages = [&own["total_page_count"], &there["book"]["page_count"]].into_iter().map(number).find(|p| *p > 0.0);
    let page = pages.map(|p| (part * p).round());
    session.ask("POST", "/reading_updates", Some(&json!({
        "reading_update": { "user_book_id": own["id"], "date": today(), "total_progress": percent, "total_pages_read": page, "reading_instance_id": reading["id"] },
        "user_book": { "current_page": page, "total_page_count": pages, "current_minute": null, "total_minutes": null },
        // Nobody's feed hears of what is sent by itself.
        "no_broadcast": !job.by_hand, "progress_method": if page.is_some() { "pages" } else { "percent" },
    })))?;
    if percent >= 100.0 {
        session.set_status(own["uuid"].as_str().unwrap_or_default(), "finished")?;
    }
    Ok(json!({ "bookId": there["book"]["id"], "uuid": there["book"]["uuid"], "title": there["book"]["title"] }))
}
