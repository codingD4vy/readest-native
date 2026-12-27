//! Sites on which readers keep what they read: Hardcover, NeoDB and Notion. How far a book is read and its highlights go
//! there, as Readest's services/hardcover, neodb and notion send them.

pub mod anilist;
mod hardcover;
mod neodb;
pub mod notion;
mod pagebound;

use crate::{
    library::{Book, Note, Settings},
    web,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::path::Path;

/// What is kept of a connection. Not all of them need all of it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Account {
    pub enabled: bool,
    pub access_token: String,
    pub auto_sync: bool,
    pub last_synced_at: u64,
    pub server: String,
    pub username: String,
    /// Notion's data source that the books' pages are in.
    pub database_id: String,
    pub include_chapter_heading: bool,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Default for Account {
    fn default() -> Self {
        Self { enabled: false, access_token: String::new(), auto_sync: false, last_synced_at: 0, server: String::new(), username: String::new(), database_id: String::new(), include_chapter_heading: true, rest: Map::new() }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tracker {
    Hardcover,
    NeoDb,
    Notion,
    Pagebound,
    AniList,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fail {
    /// The token isn't taken any more.
    Refused,
    /// This book isn't there, or can't be told of. The connection itself is fine.
    Unmatched(String),
    Other(String),
}

impl std::fmt::Display for Fail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self { Self::Refused => "Authentication failed. Reconnect in Settings.", Self::Unmatched(e) | Self::Other(e) => e })
    }
}

impl From<String> for Fail {
    fn from(e: String) -> Self {
        Self::Other(e)
    }
}

type Answer<T> = Result<T, Fail>;

/// A book to tell of.
pub struct Job<'a> {
    pub account: &'a Account,
    pub book: &'a Book,
    pub notes: &'a [Note],
    pub progress: Option<(f64, f64)>,
    /// Which book it is there, as the book's config keeps it.
    pub link: Option<Value>,
    /// The book's own folder, for what is remembered of its notes.
    pub dir: &'a Path,
    /// The reader asked for it just now.
    pub by_hand: bool,
    /// The last chapter that is finished of the series it is of.
    pub finished: f64,
    pub chapter: &'a dyn Fn(&Note) -> Option<String>,
}

#[derive(Default)]
pub struct Done {
    pub link: Option<Value>,
    pub says: String,
    /// It stopped early. What was done until then is in `link`.
    pub failed: Option<Fail>,
}

/// One of the books that may be meant.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub title: String,
    pub about: String,
    pub cover: Option<String>,
    pub link: Value,
}

/// How far a book is read there: pages, or seconds that were listened to.
pub struct There {
    pub now: f64,
    pub of: f64,
    pub is_pages: bool,
}

impl Tracker {
    pub const ALL: [Self; 5] = [Self::Notion, Self::Hardcover, Self::Pagebound, Self::NeoDb, Self::AniList];

    pub fn name(self) -> &'static str {
        match self { Self::Hardcover => "Hardcover", Self::NeoDb => "NeoDB", Self::Notion => "Notion", Self::Pagebound => "Pagebound", Self::AniList => "AniList" }
    }

    /// What Readest calls it in its settings and in a book's config.
    pub fn key(self) -> &'static str {
        match self { Self::Hardcover => "hardcover", Self::NeoDb => "neodb", Self::Notion => "notion", Self::Pagebound => "pagebound", Self::AniList => "anilist" }
    }

    pub fn of(self, s: &Settings) -> &Account {
        match self { Self::Hardcover => &s.hardcover, Self::NeoDb => &s.neodb, Self::Notion => &s.notion, Self::Pagebound => &s.pagebound, Self::AniList => &s.anilist }
    }

    pub fn of_mut(self, s: &mut Settings) -> &mut Account {
        match self { Self::Hardcover => &mut s.hardcover, Self::NeoDb => &mut s.neodb, Self::Notion => &mut s.notion, Self::Pagebound => &mut s.pagebound, Self::AniList => &mut s.anilist }
    }

    pub fn is_on(self, s: &Settings) -> bool {
        self.of(s).enabled && !self.of(s).access_token.is_empty()
    }

    /// The link of a book, unless it is of another server.
    pub fn link(self, account: &Account, kept: Option<&Value>, book: &Book) -> Option<Value> {
        if self == Self::AniList {
            return anilist::link(account, book);
        }
        kept.filter(|l| self != Self::NeoDb || l["server"] == account.server).cloned()
    }

    /// Whether what was typed is an account: with what else is to be known of it.
    pub fn connect(self, account: Account) -> Result<Account, String> {
        let done = match self {
            Self::Hardcover => hardcover::connect(account),
            Self::NeoDb => neodb::connect(account),
            Self::Notion => notion::connect(account),
            Self::Pagebound => pagebound::connect(account),
            Self::AniList => anilist::connect(account),
        };
        done.map(|a| Account { enabled: true, ..a }).map_err(|e| match e { Fail::Refused => format!("Invalid {} access token", self.name()), e => e.to_string() })
    }

    pub fn progress(self, job: &Job) -> Answer<Done> {
        let link = match self {
            Self::Hardcover => hardcover::progress(job)?,
            Self::NeoDb => neodb::progress(job)?,
            Self::Pagebound => pagebound::progress(job)?,
            Self::AniList => {
                let (link, says) = anilist::progress(job)?;
                return Ok(Done { link: Some(link), says, failed: None });
            }
            Self::Notion => return Ok(Done::default()),
        };
        Ok(Done { link: Some(link), says: format!("Reading progress synced to {}", self.name()), failed: None })
    }

    pub fn notes(self, job: &Job) -> Answer<Done> {
        match self { Self::Hardcover => hardcover::notes(job), Self::NeoDb => neodb::notes(job), Self::Notion => notion::notes(job), Self::Pagebound | Self::AniList => Ok(Done::default()) }
    }

    pub fn search(self, account: &Account, words: &str) -> Answer<Vec<Found>> {
        match self { Self::Hardcover => hardcover::search(account, words), Self::NeoDb => neodb::search(account, words), Self::Notion => Ok(Vec::new()), Self::Pagebound => pagebound::search(account, words), Self::AniList => anilist::search(account, words) }
    }

    /// Where the book is there, and which it is.
    pub fn pull(self, job: &Job) -> Answer<(Value, Option<There>)> {
        match self { Self::Hardcover => hardcover::pull(job), _ => Err(Fail::Other("not there".into())) }
    }

    /// What is remembered of a book's notes belongs to the book that it was there before.
    pub fn forget(self, dir: &Path) {
        if self == Self::Hardcover {
            let _ = std::fs::remove_file(dir.join("hardcover.json"));
        }
    }

    pub fn answers(self, account: &Account) -> Answer<()> {
        if self == Self::Pagebound { pagebound::answers(account) } else { self.connect(account.clone()).map(drop).map_err(Fail::Other) }
    }

    /// It has the notes of a book, too.
    pub fn has_notes(self) -> bool {
        matches!(self, Self::Hardcover | Self::NeoDb | Self::Notion)
    }
}

struct Got {
    status: u16,
    headers: ureq::http::HeaderMap,
    body: Value,
    text: String,
}

impl Got {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name)?.to_str().ok()
    }
}

fn send(method: &str, url: &str, headers: &[(&str, &str)], body: Option<&Value>) -> Result<Got, String> {
    let request = headers.iter().fold(ureq::http::Request::builder().method(method).uri(url), |r, (k, v)| r.header(*k, *v));
    let agent = web::agent(false);
    let answer = match body {
        Some(body) => agent.run(request.header("content-type", "application/json").body(body.to_string()).map_err(|e| e.to_string())?),
        None => agent.run(request.body(()).map_err(|e| e.to_string())?),
    };
    let mut answer = answer.map_err(|e| format!("Network error ({e})"))?;
    let text = answer.body_mut().with_config().limit(32 << 20).read_to_string().unwrap_or_default();
    Ok(Got { status: answer.status().as_u16(), headers: answer.headers().clone(), body: serde_json::from_str(&text).unwrap_or_default(), text })
}

/// Highlights, of which those deleted are said to be so.
fn highlights<'a>(notes: &'a [Note]) -> impl Iterator<Item = &'a Note> {
    notes.iter().filter(|n| matches!(n.kind.as_str(), "annotation" | "excerpt"))
}

fn text(n: &Note) -> &str {
    n.text.as_deref().unwrap_or_default().trim()
}

fn words(text: &str) -> Vec<String> {
    text.to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_owned).collect()
}

fn strings(v: &Value) -> Vec<&str> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).collect()
}

#[cfg(test)]
pub(crate) mod tests;
