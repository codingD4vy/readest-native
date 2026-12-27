//! Where reading data comes from and where it goes, on this device: what each integration moved, when, and whether it answers
//! (Readest's services/sync/dataFlow).

use crate::{Result, abs, cloud::Cloud, folder, homes::Home, library::{Settings, Shared, load, lock, now, store}, opds, trackers::Tracker};
use serde::{Deserialize, Serialize};

use std::{collections::BTreeMap, path::{Path, PathBuf}, sync::Mutex, thread, time::Duration};

const MOST: usize = 300;
/// A session of reading would fill the list with one book.
const MERGES: u64 = 10 * 60 * 1000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum What {
    Progress,
    Notes,
    Books,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Total {
    pub count: usize,
    pub last_success_at: u64,
    pub last_failure_at: u64,
    pub last_error: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub of: String,
    pub pulls: bool,
    pub what: What,
    pub count: usize,
    pub title: Option<String>,
    pub error: Option<String>,
    pub at: u64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Check {
    pub error: Option<String>,
    pub at: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub totals: BTreeMap<String, Total>,
    /// The newest first.
    pub entries: Vec<Entry>,
    pub checks: BTreeMap<String, Check>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Health {
    Ok,
    Failed,
    Unknown,
}

pub fn key(of: &str, pulls: bool, what: What) -> String {
    format!("{of}:{}:{what:?}", if pulls { "pull" } else { "push" })
}

impl State {
    fn log(&mut self, of: &str, pulls: bool, what: What, title: Option<&str>, done: std::result::Result<usize, String>) {
        let at = now();
        let total = self.totals.entry(key(of, pulls, what)).or_default();
        let (count, error) = match done { Ok(n) => (n, None), Err(e) => (0, Some(e)) };
        match &error {
            None => (total.count, total.last_success_at) = (total.count + count, at),
            Some(e) => (total.last_failure_at, total.last_error) = (at, e.clone()),
        }
        if error.is_none() && count == 0 {
            return;
        }
        match self.entries.first_mut() {
            Some(e) if at.saturating_sub(e.at) < MERGES && (&*e.of, e.pulls, e.what, e.title.as_deref(), &e.error) == (of, pulls, what, title, &error) => (e.count, e.at) = (e.count + count, at),
            _ => self.entries.insert(0, Entry { of: of.into(), pulls, what, count, title: title.map(str::to_owned), error, at }),
        }
        self.entries.truncate(MOST);
    }

    fn sums<'a>(&'a self, of: &'a str, pulls: Option<bool>) -> impl Iterator<Item = &'a Total> {
        let from = format!("{of}:{}", match pulls { None => "", Some(true) => "pull", Some(false) => "push" });
        self.totals.iter().filter(move |t| t.0.starts_with(&from)).map(|t| t.1)
    }

    pub fn count(&self, of: &str, pulls: bool) -> usize {
        self.sums(of, Some(pulls)).map(|t| t.count).sum()
    }

    /// Failed as long as the last attempt at anything of it did: one that works doesn't hide another that never does.
    pub fn health(&self, of: &str, pulls: Option<bool>) -> Health {
        let check = self.checks.get(of).map(|c| c.error.is_none());
        let failed = self.sums(of, pulls).any(|t| t.last_failure_at > 0 && t.last_failure_at >= t.last_success_at);
        match check {
            _ if failed => Health::Failed,
            Some(false) => Health::Failed,
            Some(true) => Health::Ok,
            None if self.sums(of, pulls).any(|t| t.last_success_at > 0) => Health::Ok,
            None => Health::Unknown,
        }
    }
}

/// Where it is kept, what it is, and whether it is about to be written.
struct Log {
    path: PathBuf,
    state: State,
    waits: bool,
}

static LOG: Mutex<Option<Log>> = Mutex::new(None);

fn with<T>(does: impl FnOnce(&mut Log) -> T) -> Option<T> {
    LOG.lock().unwrap_or_else(|e| e.into_inner()).as_mut().map(does)
}

/// From here on it is kept, in the folder of the library.
pub fn begin(dir: &Path) {
    let path = dir.join("data-flow.json");
    let state = load(&path).ok().flatten().unwrap_or_default();
    *LOG.lock().unwrap_or_else(|e| e.into_inner()) = Some(Log { path, state, waits: false });
}

pub fn state() -> State {
    with(|l| l.state.clone()).unwrap_or_default()
}

fn change(does: impl FnOnce(&mut State)) {
    let begins = with(|l| {
        does(&mut l.state);
        !std::mem::replace(&mut l.waits, true)
    });
    if begins == Some(true) {
        // Written once for all that come together.
        thread::spawn(|| {
            thread::sleep(Duration::from_secs(1));
            if let Some((path, state)) = with(|l| { l.waits = false; (l.path.clone(), l.state.clone()) }) && let Err(e) = store(&path, &state) {
                eprintln!("{e}");
            }
        });
    }
}

/// One attempt: how many went, or why none did.
pub fn log(of: &str, pulls: bool, what: What, title: Option<&str>, done: std::result::Result<usize, String>) {
    change(|s| s.log(of, pulls, what, title, done));
}

/// The same of what came of something, however much it was.
pub fn told<T, E: ToString>(of: &str, pulls: bool, what: What, title: Option<&str>, done: &std::result::Result<T, E>) {
    log(of, pulls, what, title, done.as_ref().map(|_| 1).map_err(E::to_string));
}

/// The counts and the history go; whether they answer is of now.
pub fn reset() {
    change(|s| (s.totals, s.entries) = Default::default());
}

/// An integration that is set up here, what it brings and what it takes.
#[derive(Clone, Debug, PartialEq)]
pub struct Connector {
    pub id: &'static str,
    pub title: &'static str,
    pub pulls: Vec<What>,
    pub pushes: Vec<What>,
}

pub fn id_of(kind: folder::Kind) -> &'static str {
    use folder::Kind::*;
    match kind { WebDav => "webdav", GoogleDrive => "gdrive", S3 => "s3", OneDrive => "onedrive", Dropbox => "dropbox" }
}

/// All that carry something. `signed_in`: to Readest's cloud; `premium`: its plan has the reader's own servers.
pub fn connectors(s: &Settings, signed_in: bool, premium: bool) -> Vec<Connector> {
    use What::*;
    let mut all = Vec::new();
    let mut add = |id, title, pulls: &[What], pushes: &[What]| if !(pulls.is_empty() && pushes.is_empty()) { all.push(Connector { id, title, pulls: pulls.to_vec(), pushes: pushes.to_vec() }) };
    fn ways<'a>(strategy: &str, all: &'a [What]) -> (&'a [What], &'a [What]) {
        (if strategy == "send" { &[] } else { all }, if strategy == "receive" { &[] } else { all })
    }
    if s.kosync.enabled && !s.kosync.username.is_empty() {
        let (a, b) = ways(&s.kosync.strategy, &[Progress]);
        add("kosync", "KOReader", a, b);
    }
    for home in Home::ALL.into_iter().filter(|h| h.is_on(s)) {
        let a = home.of(s);
        let (from, to) = if a.sync_progress { ways(&a.strategy, &[Progress]) } else { (&[][..], &[][..]) };
        let notes: &[What] = if a.sync_notes { &[Notes] } else { &[] };
        add(home.key(), home.name(), &[from, notes].concat(), &[to, notes].concat());
    }
    if s.readwise.enabled && !s.readwise.access_token.is_empty() {
        add("readwise", "Readwise", &[], &[Notes]);
    }
    for t in Tracker::ALL.into_iter().filter(|t| t.is_on(s)) {
        let to: &[What] = match t { Tracker::Hardcover | Tracker::NeoDb => &[Progress, Notes], Tracker::Notion => &[Notes], Tracker::Pagebound | Tracker::AniList => &[Progress] };
        add(t.key(), t.name(), if t == Tracker::Hardcover { &[Progress] } else { &[] }, to);
    }
    if s.obsidian.enabled && !s.obsidian.folder.is_empty() {
        add("obsidian", "Obsidian", &[], &[Notes]);
    }
    if signed_in {
        let kinds: Vec<What> = [("progress", Progress), ("note", Notes), ("book", Books)].into_iter().filter(|k| s.syncs(k.0)).map(|k| k.1).collect();
        add("readest-cloud", "Readest Cloud", &kinds, &kinds);
    }
    for kind in folder::Kind::ALL.into_iter().filter(|k| premium && k.ways(s).enabled) {
        let w = kind.ways(s);
        let (a, b) = ways(&w.strategy, if w.sync_books { &[Progress, Notes, Books] } else { &[Progress, Notes] });
        add(id_of(kind), kind.name(), a, b);
    }
    if s.abs_servers.iter().any(|s| !s.disabled) {
        add("audiobookshelf", "Audiobookshelf", &[Books, Progress], &[Progress]);
    }
    if !s.opds_catalogs.is_empty() {
        add("opds", "OPDS Catalogs", &[Books], &[]);
    }
    if signed_in && s.send_drain_enabled {
        add("send", "Send to Readest", &[Books], &[]);
    }
    if s.localsend_enabled {
        add("localsend", "Nearby BookDrop", &[Books], &[Books]);
    }
    all
}

/// Asks one whether it answers, without anything being changed there. `runs`: Nearby BookDrop does.
pub fn check(id: &str, library: &Shared, cloud: &Cloud, runs: bool) {
    let s = &lock(library).settings().clone();
    let good = |ok: bool, why: &str| if ok { Ok(()) } else { Err(why.to_owned()) };
    let done: Result<()> = match id {
        "kosync" => s.kosync.answers(),
        "bookorbit" | "grimmory" => Home::ALL.into_iter().find(|h| h.key() == id).map_or(Ok(()), |h| h.answers(h.of(s))),
        "readwise" => match s.readwise.check() { Ok(ok) => good(ok, "Sign-in expired"), Err(_) => Err("Server unreachable".into()) },
        "obsidian" => good(Path::new(&s.obsidian.folder).is_dir(), "Folder not available"),
        "readest-cloud" => cloud.books(now()).map(|_| ()).map_err(|e| e.to_string()),
        "audiobookshelf" => s.abs_servers.iter().filter(|s| !s.disabled).try_for_each(|s| abs::Client::new(s.clone(), Some(library.clone())).progress().map(|_| ())),
        "opds" => good(s.opds_catalogs.iter().all(|c| opds::open(c, &c.url).is_ok()), "Server unreachable"),
        "send" => cloud.call("GET", "send/inbox", None).map(|_| ()).map_err(|e| e.to_string()),
        "localsend" => good(runs, "Not running"),
        _ => match (Tracker::ALL.into_iter().find(|t| t.key() == id), folder::Kind::ALL.into_iter().find(|k| id_of(*k) == id)) {
            (Some(t), _) => t.answers(t.of(s)).map_err(|e| e.to_string()),
            (_, Some(kind)) => folder::try_out(kind, s).map_err(|e| e.to_string()),
            _ => return,
        },
    };
    change(|s| _ = s.checks.insert(id.to_owned(), Check { error: done.err(), at: now() }));
}

#[test]
fn what_moved_is_counted_and_failures_show() {
    let mut s = State::default();
    assert_eq!(s.health("kosync", None), Health::Unknown);
    s.log("kosync", false, What::Progress, Some("A"), Ok(1));
    s.log("kosync", false, What::Progress, Some("A"), Ok(1));
    s.log("kosync", true, What::Progress, Some("A"), Ok(0));
    assert_eq!((s.entries.len(), s.entries[0].count, s.count("kosync", false), s.count("kosync", true)), (1, 2, 2, 0));
    s.log("kosync", true, What::Progress, None, Err("no".into()));
    assert_eq!((s.health("kosync", Some(true)), s.health("kosync", Some(false)), s.health("kosync", None)), (Health::Failed, Health::Ok, Health::Failed));
    (0..400).for_each(|i| s.log("opds", true, What::Books, Some(&i.to_string()), Ok(1)));
    assert_eq!((s.entries.len(), s.count("opds", true)), (MOST, 400));
    let back: State = serde_json::from_str(&serde_json::to_string(&s).unwrap()).unwrap();
    assert_eq!(back, s);
}
