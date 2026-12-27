//! Library servers of one's own that the open book is kept in step with: BookOrbit, which speaks as KOReader's plugin does, and
//! Grimmory. Highlights, notes and bookmarks go both ways; the status and what was read go there. After Readest's
//! services/bookorbit and services/grimmory.

pub mod books;
mod grimmory;
mod orbit;

use crate::{
    Result,
    kosync::{Kosync, Progress},
    library::{Book, Config, Note, Open, Settings, Shared, lock, now},
    web::{self, Headers},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::{HashMap, HashSet}, path::PathBuf};

/// Readest's settings for either.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Account {
    pub enabled: bool,
    pub server_url: String,
    pub username: String,
    /// BookOrbit's: a hash of the password.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub userkey: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub password: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub device_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub device_name: String,
    /// `prompt`, `silent`, `send` or `receive`.
    pub strategy: String,
    pub sync_progress: bool,
    pub sync_notes: bool,
    pub sync_stats: bool,
    pub sync_book_states: bool,
    pub auto_sync: bool,
    pub custom_headers: Headers,
    pub allow_self_signed_cert: bool,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

impl Default for Account {
    fn default() -> Self {
        Self {
            enabled: false, server_url: String::new(), username: String::new(), userkey: String::new(), password: String::new(), device_id: String::new(), device_name: String::new(), strategy: "prompt".into(),
            sync_progress: true, sync_notes: true, sync_stats: true, sync_book_states: true, auto_sync: true, custom_headers: Headers::new(), allow_self_signed_cert: false, rest: Map::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Home {
    Orbit,
    Grimmory,
}

/// What came of a pass.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Went {
    /// Notes here are others than before.
    pub changed: bool,
    /// The server hasn't got the book.
    pub unmatched: bool,
    pub sent: usize,
    pub came: usize,
}

/// The book that is open, to be brought in step.
pub struct Pass {
    pub home: Home,
    pub account: Account,
    pub library: Shared,
    pub open: Open,
    pub book: Book,
    /// The chapters: in which section each begins, and what it is called.
    pub chapters: Vec<(usize, String)>,
    /// The colors that the reader's highlights have, by name.
    pub colors: HashMap<String, String>,
}

impl Home {
    pub const ALL: [Self; 2] = [Self::Orbit, Self::Grimmory];

    pub fn name(self) -> &'static str {
        match self { Self::Orbit => "BookOrbit", Self::Grimmory => "Grimmory" }
    }

    pub fn key(self) -> &'static str {
        match self { Self::Orbit => "bookorbit", Self::Grimmory => "grimmory" }
    }

    pub fn of(self, s: &Settings) -> &Account {
        match self { Self::Orbit => &s.bookorbit, Self::Grimmory => &s.grimmory }
    }

    pub fn of_mut(self, s: &mut Settings) -> &mut Account {
        match self { Self::Orbit => &mut s.bookorbit, Self::Grimmory => &mut s.grimmory }
    }

    /// Whether there is an account to sign in with.
    pub fn is_known(self, a: &Account) -> bool {
        !a.server_url.is_empty() && !a.username.is_empty() && !match self { Self::Orbit => &a.userkey, Self::Grimmory => &a.password }.is_empty()
    }

    pub fn is_on(self, s: &Settings) -> bool {
        self.of(s).enabled && self.is_known(self.of(s))
    }

    pub fn connect(self, account: Account) -> Result<Account> {
        let account = Account { server_url: account.server_url.trim().trim_end_matches('/').to_owned(), ..account };
        let done = match self { Self::Orbit => orbit::connect(account), Self::Grimmory => grimmory::connect(account) }?;
        Ok(Account { enabled: true, ..done })
    }

    pub fn answers(self, a: &Account) -> Result<()> {
        match self { Self::Orbit => orbit::kosync(a).answers(), Self::Grimmory => grimmory::connect(a.clone()).map(drop) }
    }

    /// How far the book is read there.
    pub fn place(self, a: &Account, library: &Shared, book: &Book) -> Result<Option<Progress>> {
        match self { Self::Orbit => orbit::kosync(a).get(book), Self::Grimmory => grimmory::place(a, library, book) }
    }

    /// `place` is as KOReader has it for BookOrbit, and a CFI or a page's number for Grimmory.
    pub fn put(self, a: &Account, library: &Shared, book: &Book, place: &str, percentage: f64) -> Result<()> {
        match self { Self::Orbit => orbit::kosync(a).put(book, place, percentage).map(drop), Self::Grimmory => grimmory::put(a, library, book, place, percentage) }
    }

    pub fn kosync(self, a: &Account) -> Kosync {
        orbit::kosync(a)
    }
}

impl Pass {
    /// Brings the book in step, and sends what was read of any.
    pub fn run(&self) -> Result<Went> {
        let went = match self.home { Home::Orbit => orbit::pass(self), Home::Grimmory => grimmory::pass(self) };
        // A book that isn't there says nothing of how it goes.
        if self.account.sync_notes && !went.as_ref().is_ok_and(|w| w.unmatched) {
            for pulls in [true, false] {
                crate::flow::log(self.home.key(), pulls, crate::flow::What::Notes, Some(&self.book.title), went.as_ref().map(|w| if pulls { w.came } else { w.sent }).map_err(Clone::clone));
            }
        }
        let went = went?;
        if self.account.sync_stats {
            let sent = match self.home { Home::Orbit => orbit::stats(self), Home::Grimmory => grimmory::stats(self) };
            if let Err(e) = sent {
                eprintln!("{}: the statistics weren't sent: {e}", self.home.name());
            }
        }
        Ok(went)
    }

    /// What is remembered of the book's notes there.
    fn file(&self) -> PathBuf {
        lock(&self.library).book_dir(&self.book.hash).join(format!("{}.json", self.home.key()))
    }

    fn chapter(&self, n: &Note) -> Option<String> {
        let section = crate::cfi::section(&n.cfi)?;
        self.chapters.iter().rev().find(|c| c.0 <= section).map(|c| c.1.chars().take(500).collect::<String>()).filter(|c| !c.is_empty())
    }

    fn notes(&self) -> Vec<Note> {
        self.open.config().booknotes.clone()
    }

    /// These are as they are there now, and those gone. One that was changed here since `seen` stays: that goes there next.
    /// Gives how many were taken.
    fn merge(&self, seen: &mut HashMap<String, u64>, new: Vec<Note>, gone: &[String]) -> Result<usize> {
        if new.is_empty() && gone.is_empty() {
            return Ok(0);
        }
        let mut count = 0;
        {
            let mut config = self.open.config();
            let changed_here = |config: &Config, seen: &HashMap<String, u64>, id: &str| {
                let now = config.booknotes.iter().find(|n| n.id == id).map(Note::changed_at);
                seen.contains_key(id) && now != seen.get(id).copied()
            };
            let kept: HashSet<String> = new.iter().map(|n| &n.id).chain(gone).filter(|id| changed_here(&config, seen, id)).cloned().collect();
            // Those deleted go first: one deleted and made anew at the same place has the same id.
            for note in config.booknotes.iter_mut().filter(|n| n.deleted_at.is_none() && gone.contains(&n.id) && !kept.contains(&n.id)) {
                (note.deleted_at, note.updated_at) = (Some(now()), now());
                count += 1;
            }
            for note in new.into_iter().filter(|n| !kept.contains(&n.id)) {
                match config.booknotes.iter_mut().find(|n| n.id == note.id) {
                    Some(n) => *n = note,
                    None => config.booknotes.push(note),
                }
                count += 1;
            }
            seen.extend(config.booknotes.iter().filter(|n| !kept.contains(&n.id)).map(|n| (n.id.clone(), n.changed_at())));
        }
        self.open.save()?;
        Ok(count)
    }
}

struct Got {
    status: u16,
    body: Value,
}

impl Got {
    fn good(self, name: &str) -> Result<Value> {
        match self.status {
            200..300 => Ok(self.body),
            status => Err(self.body["message"].as_str().filter(|m| !m.is_empty()).map_or_else(|| format!("{name} request failed with status {status}"), str::to_owned)),
        }
    }
}

fn answer(a: &Account, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&Value>) -> Result<ureq::http::Response<ureq::Body>> {
    let agent = web::agent(a.allow_self_signed_cert);
    let own = a.custom_headers.iter().map(|h| (h.0.as_str(), h.1.as_str()));
    let request = own.chain([("accept", "application/json")]).chain(headers.iter().copied()).fold(ureq::http::Request::builder().method(method).uri(format!("{}{path}", a.server_url)), |r, (k, v)| r.header(k, v));
    match body {
        Some(body) => agent.run(request.header("content-type", "application/json").body(body.to_string()).map_err(|e| e.to_string())?),
        None => agent.run(request.body(()).map_err(|e| e.to_string())?),
    }.map_err(|e| e.to_string())
}

fn send(a: &Account, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&Value>) -> Result<Got> {
    let mut got = answer(a, method, path, headers, body)?;
    let text = got.body_mut().with_config().limit(64 << 20).read_to_string().unwrap_or_default();
    Ok(Got { status: got.status().as_u16(), body: serde_json::from_str(&text).unwrap_or_default() })
}

#[cfg(test)]
mod tests;
