//! Keeps this device and Readest's cloud the same, on threads of its own. The UI and the open
//! book say what happened (`Do`); what changed because of it comes back (`News`). What the cloud
//! doesn't have yet is marked so on disk, so that being offline, or closing the app, loses nothing.

use crate::{
    Result,
    cloud::{Account, Cloud, Code, Devices, Error, Of},
    library::{self, Book, Shared, lock, now},
    reader::Ask,
};
use std::{
    collections::HashSet,
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc},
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
    /// The open book, now: the window is back in front, or the reader asked.
    Book,
    Closed,
    /// The place or notes in the open book changed, or a row on the shelf.
    Changed,
    Upload(String),
    Download(String),
    /// Takes a book out of the cloud: its file, and its row if the book was deleted.
    Remove(String),
    Quit,
}

#[derive(Clone, Debug)]
pub enum News {
    Account(Option<Account>),
    /// Waiting for this code to be approved.
    Code(Code),
    TooManyDevices(Devices),
    SignInFailed(String),
    Syncing(bool),
    /// The shelf changed.
    Shelf,
    /// The library was synced: this many books were new or changed.
    Synced(usize),
    /// A book's file on its way: how much of it, 0 to 1. None when that ended.
    Transfer { hash: String, done: Option<f32> },
    Downloaded(String),
    Failed(String),
}

type Tell = Arc<dyn Fn(News) + Send + std::marker::Sync>;

pub struct Sync {
    asks: mpsc::Sender<Do>,
    thread: Option<JoinHandle<()>>,
    pub cloud: Arc<Cloud>,
}

impl Sync {
    pub fn start(library: Shared, tell: impl Fn(News) + Send + std::marker::Sync + 'static) -> Result<Self> {
        let cloud = Arc::new(Cloud::open(lock(&library).dir())?);
        let tell: Tell = Arc::new(tell);
        let (asks, inbox) = mpsc::channel();
        let (files, file_asks) = mpsc::channel();
        let transfers = Transfers { library: library.clone(), cloud: cloud.clone(), tell: tell.clone(), asks: asks.clone() };
        thread::spawn(move || transfers.run(file_asks));
        let mut worker = Worker {
            library, cloud: cloud.clone(), tell, files, asks: asks.clone(), open: None,
            asked: None, waiting: Arc::default(), pending: Arc::default(), changed: None, push_at: None,
            look_at: Instant::now(), failures: 0, covers: HashSet::new(),
        };
        let thread = thread::Builder::new().name("sync".into()).spawn(move || worker.run(inbox)).map_err(|e| e.to_string())?;
        Ok(Self { asks, thread: Some(thread), cloud })
    }

    pub fn ask(&self, ask: Do) {
        let _ = self.asks.send(ask);
    }

    pub fn sender(&self) -> mpsc::Sender<Do> {
        self.asks.clone()
    }

    /// Sends what is left to send, for a few seconds at most: what isn't sent by then is next time.
    pub fn stop(&mut self) {
        self.ask(Do::Quit);
        if let Some(thread) = self.thread.take() {
            let end = Instant::now() + Duration::from_secs(4);
            while !thread.is_finished() && Instant::now() < end {
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

struct Worker {
    library: Shared,
    cloud: Arc<Cloud>,
    tell: Tell,
    files: mpsc::Sender<(String, bool)>,
    asks: mpsc::Sender<Do>,
    /// The open book, its thread, and since when its notes were asked for.
    open: Option<(String, mpsc::Sender<Ask>, u64)>,
    /// When its changes elsewhere were last asked for.
    asked: Option<Instant>,
    /// Set to stop waiting for a code.
    waiting: Arc<AtomicBool>,
    /// A sign-in that waits for a device to be signed out.
    pending: Arc<Mutex<Option<Account>>>,
    /// The first change not told yet, and when they will be.
    changed: Option<Instant>,
    push_at: Option<Instant>,
    look_at: Instant,
    failures: u32,
    /// The covers asked for, and when each was changed.
    covers: HashSet<(String, Option<u64>)>,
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
                // The next account may be another one: nothing here is known to be in its cloud.
                lock(&self.library).set(|s| (s.last_synced_at_books, s.synced_at) = (0, 0));
                (self.tell)(News::Account(None));
            }
            Do::Library => self.look(true),
            Do::Opened(hash, asks) => {
                self.open = Some((hash, asks, 0));
                self.asked = None;
                let synced = self.open_book();
                self.settle(synced, false);
            }
            Do::Book => {
                self.asked = None;
                let synced = self.open_book();
                self.settle(synced, false);
            }
            Do::Closed => {
                self.open = None;
                let pushed = self.push();
                lock(&self.library).close_books();
                self.settle(pushed, false);
            }
            Do::Changed => {
                let first = *self.changed.get_or_insert(Instant::now());
                self.push_at = Some((Instant::now() + SETTLE).min(first + UNSETTLED));
            }
            Do::Upload(hash) => {
                let _ = self.files.send((hash, true));
            }
            Do::Download(hash) => {
                let _ = self.files.send((hash, false));
            }
            Do::Remove(hash) => {
                let book = lock(&self.library).book(&hash).cloned();
                if let Some(book) = book {
                    let removed = self.cloud.delete_files(&book).and_then(|()| self.push());
                    self.settle(removed, true);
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
        (self.tell)(News::Syncing(true));
        let synced = self.library(asked);
        (self.tell)(News::Syncing(false));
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

    /// Everything but the open book: pulls the shelf, pushes what is new here, and gets covers.
    fn library(&mut self, asked: bool) -> Answer<usize> {
        let (last, empty) = {
            let library = lock(&self.library);
            (library.settings().last_synced_at_books, library.books().next().is_none())
        };
        // Looks back a day, in case a device's changes arrived late, and at everything once in a while.
        let everything = asked || empty || now().saturating_sub(last) > 3 * DAY;
        let mut since = if everything { 0 } else { last.saturating_sub(DAY) };
        let (mut covers, mut count) = (Vec::new(), 0);
        loop {
            let (books, next, more) = self.cloud.books(since)?;
            count += books.iter().filter(|b| b.deleted_at.is_none() && b.uploaded_at.is_some()).count();
            {
                let mut library = lock(&self.library);
                covers.extend(library.merge_books(books));
                library.set(|s| s.last_synced_at_books = next.max(s.last_synced_at_books));
            }
            (self.tell)(News::Shelf);
            if !more {
                break;
            }
            since = next;
        }
        self.push()?;
        // Many books have no cover: each is asked for once, until it changes.
        {
            let library = lock(&self.library);
            covers.retain(|hash| {
                let changed = library.book(hash).and_then(|b| b.cover_updated_at);
                self.covers.insert((hash.clone(), changed))
            });
        }
        let mut arrived = false;
        let covered = self.cloud.covers(&covers, |hash, bytes| {
            let mut library = lock(&self.library);
            let dir = library.book_dir(hash);
            let _ = std::fs::create_dir_all(&dir);
            if let Some(cover) = library::save_cover(&dir, &bytes) {
                // The row says what the cloud has; only a row that says nothing learns it here.
                library.update(hash, |b| b.cover_hash = b.cover_hash.take().or(Some(cover)));
                arrived = true;
            }
        });
        if arrived {
            (self.tell)(News::Shelf);
        }
        if covered.is_err() {
            self.covers.clear();
        }
        covered?;
        lock(&self.library).set(|s| s.synced_at = now());
        Ok(count)
    }

    /// Sends what this device has and the cloud hasn't.
    fn push(&mut self) -> Answer<()> {
        (self.changed, self.push_at) = (None, None);
        if self.cloud.account().is_none() {
            return Ok(());
        }
        let open = self.open.as_ref().map(|o| o.0.clone());
        let unsynced: Vec<Book> = lock(&self.library).rows().iter().filter(|b| b.unsynced).cloned().collect();
        for book in unsynced {
            self.book(&book, open.as_ref() == Some(&book.hash))?;
        }
        // The open book's row changes with every page; its position says the same. It goes when it closes.
        let books: Vec<Book> = lock(&self.library).rows().iter()
            .filter(|b| b.needs_push() && Some(&b.hash) != open.as_ref())
            .cloned().collect();
        if !books.is_empty() {
            let kept = self.cloud.push_books(&books)?;
            let mut library = lock(&self.library);
            for book in &books {
                let sent = book.changed_at();
                library.update(&book.hash, |b| b.synced = sent);
            }
            library.merge_books(kept);
        }
        Ok(())
    }

    fn open_book(&mut self) -> Answer<()> {
        let Some((hash, ..)) = &self.open else { return Ok(()) };
        if self.cloud.account().is_none() {
            return Ok(());
        }
        let Some(book) = lock(&self.library).book(hash).cloned() else { return Ok(()) };
        self.book(&book, true)
    }

    /// One book's place and notes, both ways. The cloud's come first: what another device did
    /// since is taken in before this one's go.
    fn book(&mut self, book: &Book, is_open: bool) -> Answer<()> {
        let local = |e: String| Error::Other(e);
        let open = lock(&self.library).open_book(&book.hash).map_err(local)?;
        let of = Of { hash: &book.hash, meta_hash: book.meta_hash.as_deref() };
        let reader = self.open.as_ref().filter(|_| is_open).map(|o| o.1.clone());
        let tell_reader = |ask: Ask| {
            if let Some(reader) = &reader {
                let _ = reader.send(ask);
            }
        };

        let ask = !is_open || self.asked.is_none_or(|at| at.elapsed() > ASK_AGAIN);
        let mut positions = if ask { self.cloud.positions(of)? } else { Vec::new() };
        positions.retain(|(hash, _)| {
            *hash == book.hash || lock(&self.library).book(hash).is_none_or(|b| b.deleted_at.is_none())
        });
        let (mut place, mut fraction) = (None, None);
        {
            let mut config = open.config();
            for (hash, theirs) in positions {
                if hash == book.hash {
                    // Seen before: the reader has been there, and is where they are now for a reason.
                    if !config.sync.configs.contains(&theirs.updated_at) {
                        config.sync.saw(theirs.updated_at);
                        let ahead = |l: &String| library::is_ahead(l, config.location.as_deref());
                        if theirs.location.as_ref().is_some_and(ahead) {
                            place = Some(theirs);
                        }
                    }
                } else if theirs.updated_at > config.updated_at {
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
        let since = self.open.as_ref().filter(|_| is_open).map_or(0, |o| o.2);
        let (notes, latest) = if ask { self.cloud.notes(of, since)? } else { (Vec::new(), 0) };
        let news = open.config().merge_notes(notes);
        open.save().map_err(local)?;
        if is_open && ask {
            self.asked = Some(Instant::now());
        }
        if let Some(open) = self.open.as_mut().filter(|_| is_open) {
            // From here on only what is new, with a day for changes that arrive late.
            open.2 = open.2.max(latest.saturating_sub(DAY));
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
            let config = open.config();
            (config.notes_to_push(), (config.position_to_push() && !(moves && is_open)).then(|| config.clone()))
        };
        if !notes.is_empty() {
            let kept = self.cloud.push_notes(of, &notes)?;
            let mut config = open.config();
            for note in &notes {
                config.sync.notes.insert(note.id.clone(), note.changed_at());
            }
            config.merge_notes(kept);
        }
        if let Some(sent) = position {
            let kept = self.cloud.push_position(of, &sent)?;
            let mut config = open.config();
            let refused = kept.iter().any(|(hash, c)| *hash == book.hash && c.updated_at != sent.updated_at && !config.sync.configs.contains(&c.updated_at));
            if refused {
                // Another device got there in between: its place is asked for in a moment.
                self.asked = None;
                let _ = self.asks.send(Do::Changed);
            } else {
                config.sync.saw(sent.updated_at);
            }
        }
        open.save().map_err(local)?;
        let left = open.config().needs_push();
        lock(&self.library).update(&book.hash, |b| b.unsynced = left);
        if left {
            let _ = self.asks.send(Do::Changed);
        }
        Ok(())
    }
}

/// Book files, one at a time, so that a large one keeps nothing else waiting.
struct Transfers {
    library: Shared,
    cloud: Arc<Cloud>,
    tell: Tell,
    asks: mpsc::Sender<Do>,
}

impl Transfers {
    fn run(&self, files: mpsc::Receiver<(String, bool)>) {
        for (hash, up) in files {
            let Some((book, dir)) = ({
                let library = lock(&self.library);
                library.book(&hash).map(|b| (b.clone(), library.book_dir(&hash)))
            }) else { continue };
            let told = std::cell::Cell::new(0.0f32);
            let progress = |done: u64, of: u64| {
                let done = if of == 0 { 0.0 } else { done as f32 / of as f32 };
                // Not for every packet.
                if done >= 1.0 || done - told.get() > 0.01 {
                    told.set(done);
                    (self.tell)(News::Transfer { hash: hash.clone(), done: Some(done) });
                }
            };
            progress(0, 1);
            (self.tell)(News::Transfer { hash: hash.clone(), done: Some(0.0) });
            let moved = if up { self.cloud.upload_book(&book, &dir, &progress) } else { self.cloud.download_book(&book, &dir, &progress) };
            if moved.is_ok() {
                lock(&self.library).update(&hash, |b| {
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
            (self.tell)(News::Transfer { hash: hash.clone(), done: None });
            match moved {
                Ok(()) if !up => (self.tell)(News::Downloaded(hash)),
                Ok(()) => {}
                Err(e) => (self.tell)(News::Failed(format!("{}: {e}", book.title))),
            }
        }
    }
}
