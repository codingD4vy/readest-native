//! Keeps this device and Readest's cloud the same, on threads of its own. The UI and the open
//! book say what happened (`Do`); what changed because of it comes back (`News`). What the cloud
//! doesn't have yet is marked so on disk, so that being offline, or closing the app, loses nothing.

use crate::flow::{self, What};
use crate::{
    Result, folder,
    cloud::{Account, Cloud, Code, Devices, Error, Of},
    ink::merge,
    library::{self, Book, Shared, lock, now},
    reader::Ask,
    replica::Row,
    shared::Keys,
};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{Arc, Condvar, Mutex, atomic::{AtomicBool, Ordering}, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const DAY: u64 = 24 * 60 * 60 * 1000;
/// From the last change to telling the cloud, but no longer than the second from the first.
const SETTLE: Duration = Duration::from_secs(3);
const UNSETTLED: Duration = Duration::from_secs(15);
/// How often another device's changes to the open book are asked for while it is read.
const ASK_AGAIN: Duration = Duration::from_secs(60);
/// Between looks at what other devices did.
const LOOK: Duration = Duration::from_secs(5 * 60);

pub enum Do {
    /// Signs in with a code to approve in a browser.
    SignInByCode,
    SignIn { email: String, password: String },
    CancelSignIn,
    /// Signs out one of the devices `News::TooManyDevices` listed, to make room for this one.
    SignOutDevice(String),
    SignOut,
    /// Now.
    Library,
    /// A book was opened: `Ask`s go to its thread.
    Opened(String, mpsc::Sender<Ask>),
    /// Android recreated a task. The last argument is the reading time when it started opening.
    Resumed(String, mpsc::Sender<Ask>, u64),
    /// An open book, now: its window is back in front, or the reader asked.
    Book(String),
    /// The place in a book that is on its way here, so that it opens there. It says when it is known.
    Place(String, mpsc::Sender<()>),
    Closed(String),
    /// The place or notes in the open book changed, or a row on the shelf.
    Changed,
    /// All books with this server of the reader's own.
    Folder(folder::Kind),
    /// What is known of a book beyond its text: its X-Ray, and who speaks in it.
    BookData(String),
    Upload(String),
    Download(String),
    /// A book of the cloud has another cover.
    Cover(String),
    /// Takes a book out of the cloud: its file, and its row if the book was deleted.
    Remove(String),
    /// Deletes a book here and in the cloud with all that was read of it and noted in it: in the cloud first, so that
    /// nothing is lost here if that fails.
    Purge(String),
    /// What was read on other devices, now.
    Stats,
    /// The reader's passphrase for sign-ins: the first of the account, or the one another device has.
    Unlock(String),
    /// How it stands with that; and all that was encrypted by it goes.
    Keys,
    ForgetKeys,
    /// The statistics of these books go: from here and from the cloud. Or they become another's.
    Forget(Vec<crate::stats::Total>, Option<crate::stats::Total>),
    Quit,
}

#[derive(Clone, Debug)]
pub enum News {
    /// What is known of this book beyond its text is other than it was.
    BookData(String),
    Account(Option<Account>),
    /// Waiting for this code to be approved.
    Code(Code),
    TooManyDevices(Devices),
    SignInFailed(String),
    Syncing(bool),
    /// The shelf changed.
    Shelf,
    /// A book's cover is here.
    Cover(String),
    /// The library was synced: this many books were new or changed.
    Synced(usize),
    /// A book's file on its way: how much of it, 0 to 1. None when that ended.
    Transfer { hash: String, done: Option<f32> },
    Downloaded(String),
    /// Notes that arrived between a download and registration of its reader.
    DownloadedNotes(String),
    Failed(String),
    /// The reader's own server: what is done there just now, and then how many books went or came, or what went wrong.
    Folder(folder::Kind, String),
    FolderDone(folder::Kind, std::result::Result<usize, String>),
    /// There are other statistics of what was read.
    Stats,
    /// Words of the vocabulary changed.
    Words,
    /// The passphrase is needed for sign-ins.
    Locked { first: bool },
    /// How it stands with it.
    Keys { there: bool, here: bool },
    /// It isn't the one, or can't be tried.
    WrongKeys(String),
    /// The file of a font, a background or a dictionary is here.
    File(String),
}

type Tell = Arc<dyn Fn(News) + Send + std::marker::Sync>;

/// A book's hash, and whether its file goes up. Or `font/` and an id, and so on.
type File = (String, bool);
/// Asks for that, unless it is on its way.
type Move = Arc<dyn Fn(File) + Send + std::marker::Sync>;
/// A book's hash, and when its cover was changed.
type Cover = (String, Option<u64>);

/// What the thread that sees to the reader's own servers is asked.
enum Share {
    /// Of this kind, asked for by the reader; or all that are on.
    All(Option<folder::Kind>),
    /// The place and notes of a book that is read.
    Book(String),
    /// Its X-Ray, and who speaks in it.
    Data(String),
}

/// What the log calls Readest's cloud.
const CLOUD: &str = "readest-cloud";

fn ways_of(library: &Shared, kind: folder::Kind) -> folder::Ways {
    kind.ways(lock(library).settings()).clone()
}

type Readers = Arc<Mutex<HashMap<String, mpsc::Sender<Ask>>>>;

/// The books in folders of the reader's own servers, on a thread of its own: a first time can take long.
struct Shares {
    library: Shared,
    cloud: Arc<Cloud>,
    tell: Tell,
    readers: Readers,
    known: HashMap<folder::Kind, ([String; 2], folder::Known)>,
}

impl Shares {
    /// Syncs what is known of a book with everywhere that it is.
    fn data(&mut self, hash: &str) {
        use crate::book_data::{Depot, InCloud, InFolder, sync_speakers, sync_xray};
        let (settings, dir, in_cloud) = {
            let library = lock(&self.library);
            (library.settings().clone(), library.book_dir(hash), library.book(hash).is_some_and(|b| b.uploaded_at.is_some()))
        };
        if !settings.syncs("book_data") || !dir.is_dir() {
            return;
        }
        let places: Vec<_> = folder::Kind::ALL.into_iter().filter(|k| self.cloud.is_premium() && k.ways(&settings).enabled).map(|k| k.place(&settings)).collect();
        let known = folder::Known::default();
        let folders: Vec<_> = places.iter().map(|p| folder::Folder { place: &**p, library: &self.library, known: &known, reading: &|_| None }).collect();
        let cloud = InCloud { cloud: &self.cloud, hash };
        let in_folders: Vec<_> = folders.iter().map(|folder| InFolder { folder, hash }).collect();
        let mut depots: Vec<&dyn Depot> = in_folders.iter().map(|f| f as &dyn Depot).collect();
        if in_cloud && settings.syncs("book") && self.cloud.account().is_some() {
            depots.push(&cloud);
        }
        if depots.is_empty() {
            return;
        }
        let done = [sync_xray(&dir, &depots), sync_speakers(&dir, &depots)];
        done.iter().filter_map(|d| d.as_ref().err()).for_each(|e| eprintln!("{hash}: {e}"));
        if done.contains(&Ok(true)) {
            (self.tell)(News::BookData(hash.to_owned()));
        }
    }

    fn run(&mut self, asks: mpsc::Receiver<Share>) {
        while let Ok(first) = asks.recv() {
            // What was asked for several times meanwhile is done once.
            let (mut kinds, mut all, mut books, mut data) = (HashSet::new(), false, HashSet::new(), HashSet::new());
            for ask in [first].into_iter().chain(asks.try_iter()) {
                match ask {
                    Share::All(Some(kind)) => _ = kinds.insert(kind),
                    Share::All(None) => all = true,
                    Share::Book(hash) => _ = books.insert(hash),
                    Share::Data(hash) => _ = data.insert(hash),
                }
            }
            data.iter().for_each(|hash| self.data(hash));
            if books.is_empty() && kinds.is_empty() && !all {
                continue;
            }
            if !self.cloud.is_premium() {
                continue;
            }
            for kind in folder::Kind::ALL {
                let settings = lock(&self.library).settings().clone();
                if !kind.ways(&settings).enabled {
                    continue;
                }
                let (place, asked) = (kind.place(&settings), kinds.contains(&kind));
                let at = kind.whereabouts(&settings);
                if self.known.get(&kind).is_none_or(|k| k.0 != at) {
                    self.known.insert(kind, (at, folder::Known::default()));
                }
                let readers = self.readers.clone();
                let reading = move |hash: &str| lock(&readers).get(hash).cloned();
                let here = folder::Folder { place: &*place, library: &self.library, known: &self.known[&kind].1, reading: &reading };
                if ways_of(&self.library, kind).device_id.is_empty() {
                    lock(&self.library).set(|s| kind.ways_mut(s).device_id = uuid::Uuid::new_v4().to_string());
                }
                let ways = ways_of(&self.library, kind);
                for hash in &books {
                    match here.book(hash, &ways) {
                        Ok(true) => (self.tell)(News::Shelf),
                        Ok(false) => {}
                        Err(e) => eprintln!("{}: {e}", kind.name()),
                    }
                }
                if !all && !asked {
                    continue;
                }
                let step = |what: &str, n: usize, of: usize| (self.tell)(News::Folder(kind, format!("{what} {n} / {of}")));
                let done = here.all(&ways, asked && ways.full_sync, &step);
                if asked && ways.sync_fonts && done.is_ok() {
                    match here.fonts(&ways) {
                        Ok(there) => {
                            lock(&self.library).set(|s| kind.ways_mut(s).fonts = there);
                            (self.tell)(News::Shelf);
                        }
                        // Books don't wait for them.
                        Err(e) => eprintln!("{}: {e}", kind.name()),
                    }
                }
                let of = flow::id_of(kind);
                match &done {
                    Ok(done) => {
                        if ways.strategy != "receive" {
                            flow::log(of, false, What::Progress, None, Ok(done.synced.saturating_sub(done.changed.len())));
                            flow::log(of, false, What::Books, None, if done.no_index { Err("Failed to upload the library index".into()) } else { Ok(0) });
                        }
                        if ways.strategy != "send" {
                            flow::log(of, true, What::Progress, None, Ok(done.changed.len()));
                        }
                        done.failed.iter().for_each(|(title, why)| flow::log(of, false, What::Books, Some(title), Err(why.clone())));
                    }
                    Err(e) => [true, false].into_iter().for_each(|pulls| flow::log(of, pulls, What::Books, None, Err(e.to_string()))),
                }
                let result = match done {
                    Ok(done) => {
                        if done.synced > 0 {
                            (self.tell)(News::Shelf);
                        }
                        match done.trouble() {
                            Some(why) => Err(why),
                            None => {
                                lock(&self.library).set(|s| kind.ways_mut(s).last_synced_at = now());
                                Ok(done.synced)
                            }
                        }
                    }
                    Err(e) => Err(e.to_string()),
                };
                folder::keep_tokens(&self.library);
                (self.tell)(News::FolderDone(kind, result));
            }
        }
    }
}

pub struct Sync {
    asks: mpsc::Sender<Do>,
    moves: Move,
    files: Arc<Files>,
    thread: Mutex<Option<JoinHandle<()>>>,
    pub cloud: Arc<Cloud>,
    queue: Arc<Mutex<Queue>>,
}

/// The covers that are still to come, and the books that are in sight.
#[derive(Default)]
struct Queue {
    waiting: Vec<Cover>,
    seen: Vec<String>,
}

impl Queue {
    /// The next few for one thread: of the books in sight, a pair at a time so that they come side by side.
    fn next(&mut self) -> Vec<Cover> {
        let of = |hash: &String| self.waiting.iter().position(|c| c.0 == *hash);
        let mut seen: Vec<_> = self.seen.iter().filter_map(of).take(2).collect();
        if seen.is_empty() {
            return self.waiting.drain(..self.waiting.len().min(8)).collect();
        }
        seen.sort_unstable();
        seen.dedup();
        seen.into_iter().rev().map(|i| self.waiting.remove(i)).collect()
    }
}

impl Sync {
    pub fn start(library: Shared, tell: impl Fn(News) + Send + std::marker::Sync + 'static) -> Result<Self> {
        let cloud = Arc::new(Cloud::open(lock(&library).dir())?);
        let tell: Tell = Arc::new(tell);
        let (asks, inbox) = mpsc::channel();
        let files: Arc<Files> = Arc::default();
        let moves: Move = {
            let files = files.clone();
            Arc::new(move |file: File| files.add(file))
        };
        let (shares, share_asks) = mpsc::channel();
        let readers = Readers::default();
        let mut sharer = Shares { library: library.clone(), cloud: cloud.clone(), tell: tell.clone(), readers: readers.clone(), known: HashMap::new() };
        thread::Builder::new().name("folders".into()).spawn(move || sharer.run(share_asks)).map_err(|e| e.to_string())?;
        let transfers = Arc::new(Transfers { library: library.clone(), cloud: cloud.clone(), tell: tell.clone(), asks: asks.clone(), files: files.clone() });
        // Two books at a time, as in Readest.
        for _ in 0..2 {
            let transfers = transfers.clone();
            thread::spawn(move || transfers.run());
        }
        let (covers, cover_asks) = mpsc::channel();
        let covered = Arc::new(Mutex::new(HashSet::new()));
        let queue: Arc<Mutex<Queue>> = Default::default();
        let getter = Covers { library: library.clone(), cloud: cloud.clone(), tell: tell.clone(), asked: covered.clone(), queue: queue.clone() };
        thread::spawn(move || getter.run(cover_asks));
        let mut worker = Worker {
            library, cloud: cloud.clone(), tell, asks: asks.clone(), open: Vec::new(), shares, readers,
            waiting: Arc::default(), pending: Arc::default(), changed: None, push_at: None,
            look_at: Instant::now(), failures: 0, refused: HashSet::new(), covers, covered,
            moves: moves.clone(), moved: HashSet::new(), keys: cloud.keys(), asked_keys: false,
        };
        let thread = thread::Builder::new().name("sync".into()).spawn(move || worker.run(inbox)).map_err(|e| e.to_string())?;
        Ok(Self { asks, moves, files, thread: Mutex::new(Some(thread)), cloud, queue })
    }

    /// These books are in sight: their covers come first.
    pub fn sees<'a>(&self, books: impl Iterator<Item = &'a str>) {
        self.queue.lock().unwrap().seen = books.map(Into::into).collect();
    }

    /// For a thread that has something to say to this one.
    pub fn asks(&self) -> mpsc::Sender<Do> {
        self.asks.clone()
    }

    pub fn ask(&self, ask: Do) {
        // A book doesn't wait for whatever the shelf is waiting for.
        let file = match ask {
            Do::Upload(hash) => (hash, true),
            Do::Download(hash) => (hash, false),
            ask => {
                let _ = self.asks.send(ask);
                return;
            }
        };
        (self.moves)(file);
    }

    /// Whether this file is on its way here.
    pub fn is_coming(&self, of: &str) -> bool {
        self.files.0.lock().unwrap().all.contains(&(of.to_owned(), false))
    }

    /// The books whose files wait for others, and whether they go up; and whether they all do.
    pub fn waiting(&self) -> (Vec<(String, bool)>, bool) {
        let files = self.files.0.lock().unwrap();
        (files.waiting.iter().filter(|f| !f.0.contains('/')).cloned().collect(), files.paused)
    }

    /// Nothing more begins until this is said again; what is on its way gets there.
    pub fn pause(&self, on: bool) {
        self.files.0.lock().unwrap().paused = on;
        self.files.1.notify_all();
    }

    /// This one, or none that waits, is moved after all.
    pub fn leave(&self, file: Option<&(String, bool)>) {
        let files = &mut *self.files.0.lock().unwrap();
        let gone = |f: &File| file.map_or(!f.0.contains('/'), |file| file == f);
        files.all.retain(|f| !(files.waiting.contains(f) && gone(f)));
        files.waiting.retain(|f| !gone(f));
    }

    pub fn sender(&self) -> mpsc::Sender<Do> {
        self.asks.clone()
    }

    /// Sends what is left to send, for a few seconds at most: what isn't sent by then is next time.
    pub fn stop(&self) {
        self.ask(Do::Quit);
        let thread = self.thread.lock().unwrap().take();
        if let Some(thread) = thread {
            let end = Instant::now() + Duration::from_secs(4);
            while !thread.is_finished() && Instant::now() < end {
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

/// A book that is read, one in each window.
struct OpenBook {
    hash: String,
    asks: mpsc::Sender<Ask>,
    /// Its notes are asked for from then on.
    since: u64,
    /// When its changes elsewhere were last asked for.
    asked: Option<Instant>,
    /// Until this interrupted session has successfully checked the cloud.
    resuming: Option<u64>,
}

struct Worker {
    library: Shared,
    cloud: Arc<Cloud>,
    tell: Tell,
    asks: mpsc::Sender<Do>,
    open: Vec<OpenBook>,
    shares: mpsc::Sender<Share>,
    readers: Readers,
    /// Set to stop waiting for a code.
    waiting: Arc<AtomicBool>,
    /// A sign-in that waits for a device to be signed out.
    pending: Arc<Mutex<Option<Account>>>,
    /// The first change not told yet, and when they will be.
    changed: Option<Instant>,
    push_at: Option<Instant>,
    look_at: Instant,
    failures: u32,
    /// Changed shelves and themes the cloud wouldn't take, and as of when: not sent again as they are.
    refused: HashSet<(String, String)>,
    covers: mpsc::Sender<Vec<Cover>>,
    /// The covers asked for. Many books have none: each is asked for once, until it changes.
    covered: Arc<Mutex<HashSet<Cover>>>,
    moves: Move,
    /// The files of fonts and the like that went or came by themselves, or failed to: each is tried once.
    moved: HashSet<File>,
    /// What encrypts sign-ins, once the reader gave the passphrase; and whether it was asked for.
    keys: Option<Keys>,
    asked_keys: bool,
}

/// A time of the database, a minute earlier.
fn back_a_minute(ts: &str) -> Option<String> {
    let at: jiff::Timestamp = ts.parse().ok()?;
    Some((at - jiff::SignedDuration::from_mins(1)).to_string())
}

type Answer<T> = std::result::Result<T, Error>;

impl Worker {
    fn run(&mut self, asks: mpsc::Receiver<Do>) {
        loop {
            let next = self.push_at.unwrap_or(self.look_at).min(self.look_at);
            match asks.recv_timeout(next.saturating_duration_since(Instant::now())) {
                Ok(Do::Quit) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    self.give_up_sign_in();
                    if self.push_at.is_some() {
                        let _ = self.push();
                    }
                    return;
                }
                Ok(ask) => self.answer(ask),
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if self.push_at.is_some_and(|at| at <= Instant::now()) {
                        let open: Vec<_> = self.open.iter().map(|o| Share::Book(o.hash.clone())).collect();
                        for share in if open.is_empty() { vec![Share::All(None)] } else { open } {
                            let _ = self.shares.send(share);
                        }
                        let pushed = self.push();
                        self.settle(pushed, false);
                    }
                    if self.look_at <= Instant::now() {
                        self.look(false);
                    }
                }
            }
        }
    }

    fn answer(&mut self, ask: Do) {
        match ask {
            Do::SignInByCode => self.sign_in_by_code(),
            Do::SignIn { email, password } => {
                let signed_in = self.cloud.sign_in(&email, &password);
                self.signed_in(signed_in);
            }
            Do::CancelSignIn => self.give_up_sign_in(),
            Do::SignOutDevice(id) => {
                let account = self.pending.lock().unwrap().take();
                if let Some(account) = account {
                    let signed_in = self.cloud.sign_out_device(account.clone(), &id);
                    if signed_in.is_err() {
                        *self.pending.lock().unwrap() = Some(account);
                    }
                    self.signed_in(signed_in);
                }
            }
            Do::SignOut => {
                self.cloud.sign_out();
                self.keep_keys(None);
                // The next account may be another one: nothing here is known to be in its cloud.
                lock(&self.library).set(|s| (s.last_synced_at_books, s.synced_at) = (0, 0));
                (self.tell)(News::Account(None));
            }
            Do::Library => self.look(true),
            Do::Stats => {
                let _ = self.pull_stats(); // they are there, if not the newest
            }
            Do::Unlock(passphrase) => match self.unlock(&passphrase) {
                Ok(()) => {
                    (self.tell)(News::Keys { there: true, here: true });
                    self.look(true);
                }
                Err(e) => (self.tell)(News::WrongKeys(e.to_string())),
            },
            Do::Keys => match self.cloud.salts() {
                Ok(salts) => (self.tell)(News::Keys { there: !salts.is_empty(), here: self.keys.is_some() }),
                Err(e) => (self.tell)(News::WrongKeys(e.to_string())),
            },
            Do::ForgetKeys => match self.cloud.forget_salts() {
                Ok(()) => {
                    self.keep_keys(None);
                    self.asked_keys = true;
                    (self.tell)(News::Keys { there: false, here: false });
                    self.look(true);
                }
                Err(e) => (self.tell)(News::WrongKeys(e.to_string())),
            },
            Do::Forget(books, into) => {
                if let Err(e) = self.forget(&books, into.as_ref()) {
                    let what = if into.is_some() { "merge" } else { "delete" };
                    eprintln!("{e}");
                    (self.tell)(News::Failed(format!("Failed to {what} reading statistics")));
                }
                (self.tell)(News::Stats);
            }
            Do::Opened(hash, asks) => self.opened(hash, asks, None),
            Do::Resumed(hash, asks, at) => self.opened(hash, asks, Some(at)),
            Do::Folder(kind) => _ = self.shares.send(Share::All(Some(kind))),
            Do::BookData(hash) => _ = self.shares.send(Share::Data(hash)),
            Do::Book(hash) => {
                let _ = self.shares.send(Share::Book(hash.clone()));
                self.open.iter_mut().filter(|o| o.hash == hash).for_each(|o| o.asked = None);
                let synced = self.open_book(&hash, None);
                self.settle(synced, false);
            }
            Do::Place(hash, known) => {
                let synced = self.open_book(&hash, Some(known));
                self.settle(synced, false);
            }
            Do::Closed(hash) => {
                self.open.retain(|o| o.hash != hash);
                lock(&self.readers).remove(&hash);
                let _ = self.shares.send(Share::All(None));
                let pushed = self.push();
                lock(&self.library).close_books();
                self.settle(pushed, false);
            }
            Do::Changed => {
                let first = *self.changed.get_or_insert(Instant::now());
                self.push_at = Some((Instant::now() + SETTLE).min(first + UNSETTLED));
            }
            Do::Cover(hash) => {
                let dir = lock(&self.library).book_dir(&hash);
                let sent = self.cloud.upload_cover(&hash, &dir);
                if sent.is_ok() && let Ok(cover) = crate::library::hash(&dir.join("cover.png")) {
                    lock(&self.library).update(&hash, |b| (b.cover_hash, b.cover_updated_at) = (Some(cover), Some(crate::library::now())));
                }
                let pushed = sent.and_then(|()| self.push());
                self.settle(pushed, false);
            }
            // `Sync::ask` sees to them.
            Do::Upload(_) | Do::Download(_) => {}
            Do::Purge(hash) => {
                let Some(book) = lock(&self.library).book(&hash).cloned() else { return };
                // With a hash of its own only: the notes of other editions stay.
                let of = Of { hash: &book.hash, meta_hash: None };
                let done = self.cloud.purge(of).map_err(|e| e.to_string()).and_then(|()| lock(&self.library).purge(&hash));
                match done {
                    Ok(()) => {
                        (self.tell)(News::Shelf);
                        self.answer(Do::Remove(hash));
                    }
                    Err(e) => (self.tell)(News::Failed(format!("Failed to purge book data: {}. {e}", book.title))),
                }
            }
            Do::Remove(hash) => {
                let book = lock(&self.library).book(&hash).cloned();
                if let Some(book) = book {
                    match self.cloud.delete_files(&book) {
                        Ok(()) => lock(&self.library).update(&hash, |b| {
                            b.uploaded_at = None;
                            b.touch();
                        }),
                        Err(e) if self.cloud.account().is_some() => (self.tell)(News::Failed(format!("Failed to delete cloud backup of the book: {}. {e}", book.title))),
                        Err(_) => {}
                    }
                    let pushed = self.push();
                    self.settle(pushed, true);
                }
            }
            Do::Quit => {}
        }
    }

    fn give_up_sign_in(&mut self) {
        self.waiting.store(false, Ordering::Relaxed);
        let held = self.pending.lock().unwrap().take();
        if let Some(account) = held {
            self.cloud.end(&account);
        }
    }

    fn signed_in(&mut self, result: Answer<std::result::Result<(), (Account, Devices)>>) {
        match result {
            Ok(Ok(())) => {
                (self.tell)(News::Account(self.cloud.account()));
                self.look(true);
            }
            Ok(Err((account, devices))) => {
                *self.pending.lock().unwrap() = Some(account);
                (self.tell)(News::TooManyDevices(devices));
            }
            Err(e) => (self.tell)(News::SignInFailed(e.to_string())),
        }
    }

    /// Waits on a thread of its own, so that a sign-in can take minutes and be given up.
    fn sign_in_by_code(&mut self) {
        let code = match self.cloud.device_code() {
            Ok(code) => code,
            Err(e) => return (self.tell)(News::SignInFailed(e.to_string())),
        };
        (self.tell)(News::Code(code.clone()));
        self.waiting.store(false, Ordering::Relaxed);
        self.waiting = Arc::new(AtomicBool::new(true));
        let (waiting, pending) = (self.waiting.clone(), self.pending.clone());
        let (cloud, tell, asks) = (self.cloud.clone(), self.tell.clone(), self.asks.clone());
        thread::spawn(move || {
            let end = Instant::now() + Duration::from_secs(code.expires_in);
            loop {
                let next = Instant::now() + Duration::from_secs(code.interval.max(1));
                while Instant::now() < next {
                    if !waiting.load(Ordering::Relaxed) {
                        return;
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                match cloud.poll(&code) {
                    Ok(None) if Instant::now() < end => {}
                    Ok(None) => return tell(News::SignInFailed("The code expired. Please try again.".into())),
                    Err(e) => return tell(News::SignInFailed(e.to_string())),
                    Ok(Some(Ok(()))) => {
                        tell(News::Account(cloud.account()));
                        let _ = asks.send(Do::Library);
                        return;
                    }
                    // Given up meanwhile.
                    Ok(Some(Err((account, _)))) if !waiting.load(Ordering::Relaxed) => return cloud.end(&account),
                    Ok(Some(Err((account, devices)))) => {
                        *pending.lock().unwrap() = Some(account);
                        return tell(News::TooManyDevices(devices));
                    }
                }
            }
        });
    }

    fn look(&mut self, asked: bool) {
        self.look_at = Instant::now() + LOOK;
        if self.cloud.account().is_none() {
            return;
        }
        let _ = self.shares.send(Share::All(None));
        (self.tell)(News::Syncing(true));
        let synced = self.library(asked);
        (self.tell)(News::Syncing(false));
        flow::told(CLOUD, true, What::Books, None, &synced.as_ref().map(|_| ()).map_err(|e| e.to_string()));
        if let Ok(count) = synced {
            (self.tell)(News::Synced(count));
        }
        self.settle(synced.map(|_| ()), asked);
    }

    /// After a sync: again soon if it failed, and says why if the reader should know.
    fn settle(&mut self, result: Answer<()>, asked: bool) {
        match result {
            Ok(()) => self.failures = 0,
            Err(Error::SignedOut) if self.cloud.account().is_none() => {
                // Only the first time: nothing is asked of the cloud after it.
                if self.failures != u32::MAX && lock(&self.library).settings().synced_at != 0 {
                    (self.tell)(News::Account(None));
                    (self.tell)(News::Failed(Error::SignedOut.to_string()));
                }
                self.failures = u32::MAX;
            }
            Err(e) => {
                self.failures = self.failures.saturating_add(1).min(6);
                self.look_at = Instant::now() + Duration::from_secs(15 << self.failures);
                if asked || e != Error::Offline {
                    (self.tell)(News::Failed(e.to_string()));
                }
            }
        }
    }

    /// Everything but the open book: pulls the shelf, pushes what is new here, and asks for covers.
    fn library(&mut self, asked: bool) -> Answer<usize> {
        let (last, empty) = {
            let library = lock(&self.library);
            (library.settings().last_synced_at_books, library.books().next().is_none())
        };
        // Looks back a day, in case a device's changes arrived late, and at everything once in a while.
        let everything = asked || empty || now().saturating_sub(last) > 3 * DAY;
        let mut since = if everything { 0 } else { last.saturating_sub(DAY) };
        // The shelves come before the books that go on them, so that those are at their places from the first on.
        // Books don't wait for a cloud that has trouble with these.
        let shared = self.get_shared();
        let (mut newer, mut count) = (HashSet::new(), 0);
        let books_too = lock(&self.library).settings().sync_books;
        while books_too {
            let (books, next, more) = self.cloud.books(since)?;
            count += books.iter().filter(|b| b.deleted_at.is_none() && b.uploaded_at.is_some()).count();
            {
                let mut library = lock(&self.library);
                newer.extend(library.merge_books(books));
                library.set(|s| s.last_synced_at_books = next.max(s.last_synced_at_books));
            }
            (self.tell)(News::Shelf);
            if !more {
                break;
            }
            since = next;
        }
        // Nothing else has to be done before the covers are asked for. Those of the books read last come first, after those in sight.
        let rows: Vec<_> = {
            let library = lock(&self.library);
            library.books().filter(|b| b.uploaded_at.is_some()).map(|b| (b.updated_at, (b.hash.clone(), b.cover_updated_at), library.cover_path(&b.hash))).collect()
        };
        let mut wanted: Vec<_> = rows.into_iter().filter(|(_, (hash, _), path)| newer.contains(hash) || !path.exists()).collect();
        wanted.sort_by_key(|(read, ..)| std::cmp::Reverse(*read));
        let list: Vec<_> = {
            let mut covered = self.covered.lock().unwrap();
            wanted.into_iter().map(|(_, cover, _)| cover).filter(|cover| covered.insert(cover.clone())).collect()
        };
        let _ = self.covers.send(list);
        self.push()?;
        self.pull_stats()?;
        self.pull_words();
        shared?;
        // Only now it is known what the cloud lacks.
        lock(&self.library).set(|s| s.synced_at = now());
        self.share()?;
        Ok(count)
    }

    /// Sends what this device has and the cloud hasn't.
    fn push(&mut self) -> Answer<()> {
        (self.changed, self.push_at) = (None, None);
        if self.cloud.account().is_none() {
            return Ok(());
        }
        // A restore attempted offline still needs its first position even
        // when there's no local change. Use the regular sync retry for both.
        let unsynced: Vec<Book> = lock(&self.library).rows().iter()
            .filter(|b| b.unsynced || self.open.iter().any(|o| o.resuming.is_some() && o.hash == b.hash))
            .map(|b| (**b).clone()).collect();
        for book in unsynced {
            self.book(&book, None)?;
        }
        // The open book's row changes with every page; its position says the same. It goes when it closes.
        let books_too = lock(&self.library).settings().sync_books;
        let books: Vec<Book> = lock(&self.library).rows().iter()
            .filter(|_| books_too)
            .filter(|b| b.needs_push() && !self.open.iter().any(|o| o.hash == b.hash))
            .map(|b| (**b).clone()).collect();
        if !books.is_empty() {
            let kept = self.cloud.push_books(&books)?;
            let mut library = lock(&self.library);
            library.sent(&books);
            library.merge_books(kept);
        }
        if lock(&self.library).settings().sync_stats {
            let stats = lock(&self.library).stats.clone();
            loop {
                let new = lock(&stats).to_push();
                let Some((rows, to)) = new else { break };
                self.cloud.push_stats(&rows)?;
                lock(&stats).pushed(to).map_err(Error::Other)?;
            }
        }
        self.push_words();
        self.share()
    }

    /// Without them all else still goes on.
    fn push_words(&mut self) {
        if !lock(&self.library).settings().syncs("vocabulary") {
            return;
        }
        let words = lock(&self.library).words.clone();
        let new = lock(&words).to_push();
        // Half of what a request may have, as those with many sentences are long.
        for batch in new.chunks(50) {
            match self.cloud.push_words(&batch.iter().map(Into::into).collect::<Vec<_>>()) {
                Ok(kept) => {
                    let mut words = lock(&words);
                    // Those that the cloud refused aren't sent again either.
                    words.pushed(batch);
                    words.pull(kept.into_iter().map(Into::into).collect());
                }
                Err(e) => {
                    eprintln!("vocabulary: {e}");
                    break;
                }
            }
        }
        if !new.is_empty() {
            lock(&self.library).save_words();
        }
    }

    fn pull_words(&mut self) {
        let Some(account) = self.cloud.account().filter(|_| lock(&self.library).settings().syncs("vocabulary")) else { return };
        let words = lock(&self.library).words.clone();
        let cursor = {
            let mut words = lock(&words);
            words.all();
            words.cursor.clone().filter(|c| c.user_id == account.id)
        };
        // From a minute before: a slow device's row may have come behind the last one that was seen.
        let mut since = cursor.as_ref().and_then(|c| Some((back_a_minute(&c.ts)?, String::new())));
        let mut changed = false;
        loop {
            let rows = match self.cloud.words(since.as_ref().map(|s| (&*s.0, &*s.1))) {
                Ok(rows) => rows,
                Err(e) => {
                    eprintln!("vocabulary: {e}");
                    break;
                }
            };
            let Some(last) = rows.last().and_then(|r| Some((r.updated_at.clone()?, r.id().to_owned()))) else { break };
            let more = rows.len() >= crate::cloud::PAGE;
            let mut words = lock(&words);
            let before = words.version;
            words.pull(rows.into_iter().map(Into::into).collect());
            let next = Some(crate::vocabulary::Cursor { user_id: account.id.clone(), ts: last.0.clone(), id: last.1.clone() });
            if words.cursor != next {
                words.cursor = next;
                words.moved();
            }
            changed |= words.version != before;
            since = Some(last);
            if !more {
                break;
            }
        }
        lock(&self.library).save_words();
        if changed {
            (self.tell)(News::Words);
        }
    }

    fn pull_stats(&mut self) -> Answer<()> {
        if self.cloud.account().is_none() || !lock(&self.library).settings().sync_stats {
            return Ok(());
        }
        let stats = lock(&self.library).stats.clone();
        loop {
            let since = lock(&stats).pulled();
            let rows = self.cloud.stats(since)?;
            if rows.stat_books.is_empty() && rows.stat_pages.is_empty() {
                return Ok(());
            }
            let more = lock(&stats).pull(&rows).map_err(Error::Other)?;
            (self.tell)(News::Stats);
            if !more {
                return Ok(());
            }
        }
    }

    /// First in the cloud: if that fails, all is as it was.
    fn forget(&mut self, books: &[crate::stats::Total], into: Option<&crate::stats::Total>) -> Answer<()> {
        let stats = lock(&self.library).stats.clone();
        if self.cloud.account().is_some() && lock(&self.library).settings().sync_stats {
            if let Some(to) = into {
                self.pull_stats()?;
                for book in books {
                    let rows = lock(&stats).as_rows(&book.hash, to);
                    rows.iter().try_for_each(|r| self.cloud.push_stats(r))?;
                }
            }
            self.cloud.push_stats(&crate::stats::Rows { stat_books: books.iter().map(crate::stats::BookRow::deleted).collect(), ..Default::default() })?;
        }
        let mut stats = lock(&stats);
        for book in books {
            match into {
                Some(to) => stats.merge(&book.hash, to),
                None => stats.delete(&book.hash),
            }
            .map_err(Error::Other)?;
        }
        Ok(())
    }

    /// Takes in the shelves and settings of the reader's other devices.
    fn get_shared(&mut self) -> Answer<()> {
        let kinds = {
            let mut library = lock(&self.library);
            library.name_imports();
            crate::shared::kinds(library.settings())
        };
        if kinds.is_empty() {
            return Ok(());
        }
        self.mind_secrets();
        let rows = match self.cloud.replicas(&kinds) {
            // A server of the reader's own may be older than these.
            Err(Error::Other(e)) if e.contains("allowlist") => return Ok(()),
            rows => rows?,
        };
        self.merge_shared(rows);
        self.mind_secrets();
        if self.keys.is_none() && !self.asked_keys && lock(&self.library).settings().needs_keys() {
            self.asked_keys = true;
            (self.tell)(News::Locked { first: self.cloud.salts()?.is_empty() });
        }
        self.move_files();
        Ok(())
    }

    /// The files of fonts, backgrounds and dictionaries follow their rows, up and down.
    fn move_files(&mut self) {
        let files = lock(&self.library).files_to_move();
        for file in files {
            if self.moved.insert(file.clone()) {
                (self.moves)(file);
            }
        }
    }

    fn mind_secrets(&mut self) {
        let mut library = lock(&self.library);
        if let Some(keys) = &self.keys && library.settings().syncs("credentials") {
            library.set_quietly(|s| s.mind_secrets(keys));
        }
    }

    fn keep_keys(&mut self, keys: Option<Keys>) {
        self.cloud.keep_keys(keys.as_ref());
        self.keys = keys;
    }

    fn unlock(&mut self, passphrase: &str) -> Answer<()> {
        let mut salts = self.cloud.salts()?;
        if salts.is_empty() {
            salts.push(self.cloud.new_salt()?);
        }
        let keys = Keys::of(passphrase, &salts);
        // Any passphrase makes a key: only what is encrypted tells whether it is the one.
        let sample = lock(&self.library).settings().sample();
        if sample.is_some_and(|s| s["s"].as_str().is_some_and(|salt| keys.keys.contains_key(salt)) && keys.open(&s).is_none()) {
            return Err(Error::Other("Incorrect passphrase. Please try again.".into()));
        }
        self.keep_keys(Some(keys));
        Ok(())
    }

    fn merge_shared(&self, rows: Vec<Row>) {
        let changed = lock(&self.library).merge_rows(rows);
        if changed {
            (self.tell)(News::Shelf);
        }
    }

    /// Sends the shelves and settings changed here.
    fn share(&mut self) -> Answer<()> {
        let Some(user) = self.cloud.account().map(|a| a.id) else { return Ok(()) };
        self.mind_secrets();
        let mut rows = Vec::new();
        lock(&self.library).set(|s| rows = s.replicas.unsent(&user));
        let name = |r: &Row| (r.replica_id.clone(), r.updated_at_ts.clone());
        rows.retain(|(row, _)| !self.refused.contains(&name(row)));
        if rows.is_empty() {
            return Ok(());
        }
        let all: Vec<_> = rows.iter().map(|r| r.1.clone()).collect();
        let (mut taken, mut kept, mut failed) = (Vec::new(), Vec::new(), Ok(()));
        match self.cloud.push_replicas(&all) {
            Ok(theirs) => (taken, kept) = (rows.into_iter().map(|r| r.0).collect(), theirs),
            // One of them is at fault: the others go without it.
            Err(Error::Other(_)) => for (row, sent) in rows {
                match self.cloud.push_replicas(&[sent]) {
                    Ok(theirs) => { kept.extend(theirs); taken.push(row); }
                    Err(Error::Other(e)) if e.contains("allowlist") => return Ok(()),
                    Err(Error::Other(e)) => {
                        self.refused.insert(name(&row));
                        let clock = "Some changes didn't sync because this device's clock is off. Set the date and time automatically, then try again.";
                        failed = Err(Error::Other(if e.contains("outside") { clock.into() } else { e }));
                    }
                    Err(e) => return Err(e),
                }
            },
            Err(e) => return Err(e),
        }
        lock(&self.library).set(|s| taken.iter().for_each(|row| s.replicas.sent(row)));
        self.merge_shared(kept);
        for row in taken.iter().filter(|r| !r.is_alive()) {
            if let Some(files) = &row.manifest_jsonb && let Err(e) = self.cloud.delete_replica(&format!("{}/{}", row.kind, row.replica_id), files) {
                failed = Err(e);
            }
        }
        // Imported again, it goes up again.
        self.moved.retain(|(of, up)| !(*up && taken.iter().any(|r| r.files_changed && of.ends_with(&r.replica_id))));
        self.move_files();
        failed
    }

    fn opened(&mut self, hash: String, asks: mpsc::Sender<Ask>, resuming: Option<u64>) {
        self.open.retain(|o| o.hash != hash);
        lock(&self.readers).insert(hash.clone(), asks.clone());
        let _ = self.shares.send(Share::Book(hash.clone()));
        self.open.push(OpenBook { hash: hash.clone(), asks, since: 0, asked: None, resuming });
        let synced = self.open_book(&hash, None);
        self.settle(synced, false);
    }

    fn open_book(&mut self, hash: &str, known: Option<mpsc::Sender<()>>) -> Answer<()> {
        if self.cloud.account().is_none() {
            return Ok(());
        }
        let Some(book) = lock(&self.library).book(hash).cloned() else { return Ok(()) };
        self.book(&book, known)
    }

    /// One book's place and notes, both ways. The cloud's come first: what another device did
    /// since is taken in before this one's go.
    fn book(&mut self, book: &Book, known: Option<mpsc::Sender<()>>) -> Answer<()> {
        let here = self.open.iter().position(|o| o.hash == book.hash);
        let is_open = here.is_some();
        let local = |e: String| Error::Other(e);
        let open = library::open_book(&self.library, &book.hash).map_err(local)?;
        let of = Of { hash: &book.hash, meta_hash: book.meta_hash.as_deref() };
        let reader = here.map(|k| self.open[k].asks.clone());
        let tell_reader = |ask: Ask| {
            if let Some(reader) = &reader {
                let _ = reader.send(ask);
            } else if known.is_some() && matches!(ask, Ask::NotesChanged) {
                (self.tell)(News::DownloadedNotes(book.hash.clone()));
            }
        };

        let resuming = here.and_then(|k| self.open[k].resuming);
        let ask = resuming.is_some() || here.is_none_or(|k| self.open[k].asked.is_none_or(|at| at.elapsed() > ASK_AGAIN));
        let (places, notes_too) = {
            let library = lock(&self.library);
            (library.settings().syncs("progress"), library.settings().syncs("note"))
        };
        let mut positions = if ask && places { crate::timed!(self.cloud.positions(of), "fetches reading position")? } else { Vec::new() };
        positions.retain(|(hash, _)| {
            *hash == book.hash || lock(&self.library).book(hash).is_none_or(|b| b.deleted_at.is_none())
        });
        let (mut place, mut fraction, mut restored) = (None, None, None);
        // Of this very file, or else of another edition.
        let view = positions.iter().find(|(hash, _)| *hash == book.hash).or(positions.first()).map(|p| p.1.clone());
        if view.is_some_and(|theirs| open.config().merge_view(&theirs)) {
            (self.tell)(News::Shelf);
        }
        {
            let mut config = open.config();
            for (hash, theirs) in positions {
                if hash == book.hash {
                    // The startup library push can run before the restored reader registers.
                    // Resolve any pending position before acknowledging the remote version
                    // or advancing the timestamp to upload a view change.
                    let by_time = resuming.is_some() || (!is_open && book.unsynced);
                    if by_time {
                        config.take_newer_position(&theirs);
                        if resuming.is_some_and(|at| theirs.updated_at > at && config.reading_time() == theirs.updated_at)
                            && config.location.is_some() && config.location == theirs.location {
                            restored = Some(theirs.updated_at);
                        }
                    }
                    if !config.sync.configs.contains(&theirs.updated_at) {
                        config.sync.saw(theirs.updated_at);
                        if let Some(v) = theirs.rest.get("rsvpPosition").filter(|v| v.is_object()) {
                            config.rest.insert("rsvpPosition".into(), v.clone());
                        }
                        let ahead = |l: &String| library::is_ahead(l, config.location.as_deref());
                        if !by_time && theirs.location.as_ref().is_some_and(ahead) {
                            place = Some(theirs);
                        }
                    }
                } else if resuming.is_none() && theirs.updated_at > config.updated_at {
                    // Another edition: only how far through it is means anything here.
                    let of = |p: Option<(f64, f64)>| p.filter(|p| p.1 > 0.0).map_or(0.0, |p| p.0 / p.1);
                    let far = of(theirs.progress);
                    if far > of(config.progress) + 0.002 && fraction.is_none_or(|f| far > f) {
                        fraction = Some(far);
                    }
                }
            }
            if let Some(theirs) = place.as_ref().filter(|_| !is_open) {
                config.go(theirs);
            }
        }
        if let Some(at) = restored {
            // Don't leave the reader on the stale page if fetching notes fails.
            tell_reader(Ask::RestoreSynced(at));
            open.save().map_err(local)?;
        }
        // The reader shares this config. It can open at the merged position
        // while the same sync worker finishes the notes and outgoing changes.
        if let Some(known) = &known {
            let _ = known.send(());
        }
        let since = here.map_or(0, |k| self.open[k].since);
        let (notes, latest) = if ask && notes_too { crate::timed!(self.cloud.notes(of, since), "fetches book notes")? } else { (Vec::new(), 0) };
        let news = open.config().merge_notes(notes);
        open.save().map_err(local)?;
        if let Some(open) = here.map(|k| &mut self.open[k]) {
            if ask {
                open.asked = Some(Instant::now());
            }
            // From here on only what is new, with a day for changes that arrive late.
            open.since = open.since.max(latest.saturating_sub(DAY));
        }
        if restored.is_some() || place.is_some() || fraction.is_some() {
            flow::log(CLOUD, true, What::Progress, Some(&book.title), Ok(1));
        }
        if news {
            flow::log(CLOUD, true, What::Notes, Some(&book.title), Ok(1));
        }
        // The reader goes there if it is still behind, which then is its place to send.
        let moves = place.is_some() || fraction.is_some();
        match (place, fraction) {
            (Some(theirs), _) => tell_reader(Ask::Synced(Box::new(theirs))),
            (None, Some(fraction)) => tell_reader(Ask::SyncedFraction(fraction)),
            _ => {}
        }
        if news {
            tell_reader(Ask::NotesChanged);
        }

        let (notes, position) = {
            let mut config = open.config();
            // The cloud takes only what is later than what it has.
            if places && config.sync.view && config.location.is_some() && !(moves && is_open) {
                let turned = config.updated_at;
                config.sync.turned_at.get_or_insert(turned);
                config.updated_at = now().max(config.updated_at + 1);
            }
            (if notes_too { config.notes_to_push() } else { Vec::new() }, (places && config.position_to_push() && !(moves && is_open)).then(|| config.clone()))
        };
        if !notes.is_empty() {
            let kept = self.cloud.push_notes(of, &notes);
            flow::log(CLOUD, false, What::Notes, Some(&book.title), kept.as_ref().map(|_| notes.len()).map_err(|e| e.to_string()));
            let kept = kept?;
            let mut config = open.config();
            for note in &notes {
                config.sync.notes.insert(note.id.clone(), note.changed_at());
                // Changed again while it was on its way: what comes back is what was sent, with a time
                // of the cloud's that can be ahead of this one's.
                let Some(reply) = kept.iter().find(|k| k.id == note.id && k.is_shown()) else { continue };
                if let Some(own) = config.booknotes.iter_mut().find(|n| n.id == note.id && n.changed_at() > note.changed_at() && merge::wins(n, reply)) {
                    own.updated_at = now().max(reply.changed_at() + 1);
                }
            }
            // Another device's lines on the same page can come back with these.
            if config.merge_notes(kept) {
                tell_reader(Ask::NotesChanged);
            }
        }
        if let Some(sent) = position {
            let kept = self.cloud.push_position(of, &sent);
            flow::told(CLOUD, false, What::Progress, Some(&book.title), &kept.as_ref().map_err(|e| e.to_string()));
            let kept = kept?;
            let mut config = open.config();
            let refused = kept.iter().any(|(hash, c)| *hash == book.hash && c.updated_at != sent.updated_at && !config.sync.configs.contains(&c.updated_at));
            if refused {
                // Another device got there in between: its place is asked for in a moment.
                if let Some(k) = here {
                    self.open[k].asked = None;
                }
                let _ = self.asks.send(Do::Changed);
            } else {
                config.sync.saw(sent.updated_at);
                config.sync.view &= config.rest.get("viewSettings") != sent.rest.get("viewSettings");
            }
        }
        open.save().map_err(local)?;
        let left = {
            let config = open.config();
            places && config.position_to_push() || notes_too && !config.notes_to_push().is_empty()
        };
        if let Some(k) = here.filter(|_| !left) {
            self.open[k].resuming = None;
        }
        lock(&self.library).update(&book.hash, |b| b.unsynced = left);
        if left {
            let _ = self.asks.send(Do::Changed);
        }
        Ok(())
    }
}

/// The files that are to be moved, and what tells of more.
#[derive(Default)]
struct Files(Mutex<Moving>, Condvar);

#[derive(Default)]
struct Moving {
    waiting: VecDeque<File>,
    /// Those, and the ones on their way: none is asked for twice.
    all: HashSet<File>,
    paused: bool,
}

impl Files {
    fn add(&self, file: File) {
        let mut files = self.0.lock().unwrap();
        if files.all.insert(file.clone()) {
            files.waiting.push_back(file);
            self.1.notify_one();
        }
    }

    fn next(&self) -> File {
        let files = self.0.lock().unwrap();
        self.1.wait_while(files, |f| f.paused || f.waiting.is_empty()).unwrap().waiting.pop_front().expect("one waits")
    }

    fn is_done(&self, file: &File) {
        self.0.lock().unwrap().all.remove(file);
    }
}

#[test]
fn files_wait_their_turn() {
    let files = Files::default();
    let of = |name: &str| (name.to_owned(), true);
    ["a", "b", "a", "c"].into_iter().for_each(|n| files.add(of(n)));
    assert_eq!(files.next(), of("a"));
    // It is still on its way.
    files.add(of("a"));
    assert_eq!(files.0.lock().unwrap().waiting, [of("b"), of("c")]);
    files.is_done(&of("a"));
    files.add(of("a"));
    assert_eq!([files.next(), files.next(), files.next()], [of("b"), of("c"), of("a")]);
}

/// Book files, on threads of their own, so that a large one keeps nothing else waiting.
struct Transfers {
    library: Shared,
    cloud: Arc<Cloud>,
    tell: Tell,
    asks: mpsc::Sender<Do>,
    files: Arc<Files>,
}

impl Transfers {
    fn run(&self) {
        loop {
            let file = self.files.next();
            self.transfer(&file.0, file.1);
            self.files.is_done(&file);
        }
    }

    /// The files of a font, a background or a dictionary.
    fn transfer_files(&self, of: &str, up: bool) {
        let Some((name, files)) = lock(&self.library).files_of(of) else { return };
        let moved = if up {
            self.cloud.upload_files(of, &files, &|_, _| {}).map(|list| lock(&self.library).files_went(of, list))
        } else {
            self.cloud.download_files(of, &files, &|_, _| {}).or_else(|e| if self.font_from_folder(of) { Ok(()) } else { Err(e) }).map(|()| {
                if of.starts_with(crate::shared::FONT) {
                    files.iter().for_each(|f| drop(crate::fonts::add(&f.path)));
                }
                lock(&self.library).files_came(of);
            })
        };
        self.files.is_done(&(of.to_owned(), up));
        match moved {
            Ok(()) if up => drop(self.asks.send(Do::Changed)),
            Ok(()) => (self.tell)(News::File(of.to_owned())),
            Err(e) => (self.tell)(News::Failed(format!("{name}: {e}"))),
        }
    }

    /// What Readest's cloud hasn't got may be on the reader's own server.
    fn font_from_folder(&self, of: &str) -> bool {
        let settings = lock(&self.library).settings().clone();
        let Some(font) = of.strip_prefix("font/").and_then(|id| settings.custom_fonts.iter().find(|f| f.content_id == id)) else { return false };
        self.cloud.is_premium() && folder::Kind::ALL.into_iter().filter(|k| k.ways(&settings).enabled).any(|kind| {
            let (place, known) = (kind.place(&settings), folder::Known::default());
            let got = folder::Folder { place: &*place, library: &self.library, known: &known, reading: &|_| None }.font(font);
            got.inspect_err(|e| eprintln!("{}: {e}", kind.name())).unwrap_or(false)
        })
    }

    fn transfer(&self, hash: &str, up: bool) {
        if hash.contains('/') {
            return self.transfer_files(hash, up);
        }
        let (book, dir) = {
            let library = lock(&self.library);
            let Some(book) = library.book(hash) else { return };
            (book.clone(), library.book_dir(hash))
        };
        let tell = |done| (self.tell)(News::Transfer { hash: hash.to_owned(), done });
        let told = std::cell::Cell::new(0.0f32);
        let progress = |done: u64, of: u64| {
            let done = if of == 0 { 0.0 } else { done as f32 / of as f32 };
            // Not for every packet.
            if done >= 1.0 || done - told.get() > 0.01 {
                told.set(done);
                tell(Some(done));
            }
        };
        // Meanwhile it is asked where another device is in it.
        let (says, place) = mpsc::channel();
        if !up {
            let _ = self.asks.send(Do::Place(hash.to_owned(), says));
        }
        tell(Some(0.0));
        let mut moved = if up { self.cloud.upload_book(&book, &dir, &progress) } else { self.cloud.download_book(&book, &dir, &progress) };
        flow::told(CLOUD, !up, What::Books, Some(&book.title), &moved.as_ref().map(|_| ()).map_err(|e| e.to_string()));
        // What Readest's cloud hasn't got, or has no room for, may be on the reader's own server.
        if moved.is_err() && self.cloud.is_premium() {
            let settings = lock(&self.library).settings().clone();
            for kind in folder::Kind::ALL.into_iter().filter(|k| k.ways(&settings).enabled) {
                let (place, known) = (kind.place(&settings), folder::Known::default());
                let there = folder::Folder { place: &*place, library: &self.library, known: &known, reading: &|_| None };
                let done = if up { there.send(&book).map(|sent| sent.is_some()) } else { there.get(&book, &progress) };
                if done != Ok(false) {
                    flow::told(flow::id_of(kind), !up, What::Books, Some(&book.title), &done.as_ref().map_err(|e| e.to_string()));
                }
                match done {
                    Ok(true) => { moved = Ok(()); break }
                    Ok(false) => {}
                    Err(e) => eprintln!("{}: {e}", kind.name()),
                }
            }
        }
        // Mostly that is known long before the book is here; a slow answer isn't waited for.
        if !up && moved.is_ok() {
            let _ = crate::timed!(place.recv_timeout(Duration::from_secs(2)), "waits for position after download");
        }
        if moved.is_ok() {
            lock(&self.library).update(hash, |b| {
                if up {
                    b.uploaded_at = Some(now());
                    b.touch();
                } else {
                    b.downloaded_at = Some(now());
                }
            });
            if up {
                let _ = self.asks.send(Do::Changed);
            }
        }
        tell(None);
        match moved {
            Ok(()) if !up => (self.tell)(News::Downloaded(hash.to_owned())),
            Ok(()) => {}
            Err(e) => (self.tell)(News::Failed(format!("{}: {e}", book.title))),
        }
    }
}

/// Covers, several at a time, on threads of their own: neither the shelf nor a book waits for them.
struct Covers {
    library: Shared,
    cloud: Arc<Cloud>,
    tell: Tell,
    asked: Arc<Mutex<HashSet<Cover>>>,
    queue: Arc<Mutex<Queue>>,
}

impl Covers {
    fn run(&self, lists: mpsc::Receiver<Vec<Cover>>) {
        for list in lists {
            self.queue.lock().unwrap().waiting = list;
            let offline = &AtomicBool::new(false);
            let next = || Some(self.queue.lock().unwrap().next()).filter(|b| !b.is_empty());
            thread::scope(|scope| {
                for _ in 0..8 {
                    scope.spawn(move || {
                        while let Some(batch) = next() {
                            let hashes: Vec<_> = batch.iter().map(|c| c.0.clone()).collect();
                            if offline.load(Ordering::Relaxed) || self.cloud.covers(&hashes, |hash, cover| self.keep(hash, &cover)).is_err() {
                                // Another time.
                                offline.store(true, Ordering::Relaxed);
                                let mut asked = self.asked.lock().unwrap();
                                for cover in &batch {
                                    asked.remove(cover);
                                }
                            }
                        }
                    });
                }
            });
        }
    }

    fn keep(&self, hash: &str, cover: &[u8]) {
        let dir = lock(&self.library).book_dir(hash);
        let _ = std::fs::create_dir_all(&dir);
        let Some(cover) = library::save_cover(&dir, cover) else { return };
        {
            // The row says what the cloud has; only a row that says nothing learns it here.
            let mut library = lock(&self.library);
            if library.book(hash).is_some_and(|b| b.cover_hash.is_none()) {
                library.update(hash, |b| b.cover_hash = Some(cover));
            }
        }
        (self.tell)(News::Cover(hash.to_owned()));
    }
}

#[test]
fn covers_in_sight_come_first() {
    let mut queue = Queue { waiting: ["a", "b", "c", "d", "e"].map(|h| (h.into(), None)).into(), seen: ["x", "d", "b", "d", "c"].map(Into::into).into() };
    let mut next = || queue.next().into_iter().map(|c| c.0).collect::<String>();
    assert_eq!([next(), next(), next(), next()], ["db", "c", "ae", ""]);
}
