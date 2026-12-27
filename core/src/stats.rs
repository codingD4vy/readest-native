//! How long what was read, and how fast. As Readest has it (services/statistics), which has it from KOReader: each page
//! read is an event of its own that never changes, and all else is reckoned from those.
//!
//! ponytail: a file of lines that is read whole when it is first asked about; a database when that takes too long.

use jiff::{Span, Timestamp, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs::{self, OpenOptions},
    io::Write,
    path::PathBuf,
};

/// Seconds until a page that lies there isn't read any more, and the most it counts for.
pub const IDLE: u64 = 300;
pub const LEAST: u64 = 3;
const MOST_SAMPLE: u64 = 15 * 60_000;

/// How fast a page was read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Speed {
    /// `en`, or nothing if it isn't known.
    #[serde(default)]
    pub lang: String,
    /// `words` or `characters`.
    pub unit: String,
    pub count: u64,
    pub duration_ms: u64,
    pub start_time_ms: u64,
}

impl Speed {
    pub fn is_reading(&self) -> bool {
        if self.duration_ms < LEAST * 1000 || self.duration_ms >= MOST_SAMPLE {
            return false;
        }
        let pace = self.count as f64 * 60_000.0 / self.duration_ms as f64;
        if self.unit == "characters" { (120.0..=2500.0).contains(&pace) } else { (60.0..=1000.0).contains(&pace) }
    }

    fn is_sound(&self) -> bool {
        (self.unit == "words" || self.unit == "characters") && self.count > 0 && self.duration_ms > 0 && self.start_time_ms > 0
    }
}

/// A page that was read: since when, in seconds of the Unix clock, and for how many.
#[derive(Clone, Debug, PartialEq)]
pub struct Read {
    pub page: u64,
    pub start: u64,
    pub duration: u64,
    pub pages: u64,
    pub speed: Vec<Speed>,
}

#[derive(Clone, Debug, Default)]
struct Kept {
    title: String,
    authors: String,
    /// By when they began, and the page.
    reads: BTreeMap<(u64, u64), Read>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
enum Line {
    Book(String, String, String),
    /// Of a book: page, start, duration, pages.
    Read(String, [u64; 4], #[serde(default)] Vec<Speed>),
    /// What a book has from before then is gone.
    Gone(String, u64),
    Pushed(u64),
    Pulled(u64),
    /// Up to where another server has it, by its name.
    Sent(String, u64),
}

#[derive(Default)]
pub struct Stats {
    file: PathBuf,
    loaded: bool,
    books: BTreeMap<String, Kept>,
    /// Up to where the cloud has what is here, by when it began; and how new what came from there is, in ms.
    pushed: u64,
    pulled: u64,
    sent: BTreeMap<String, u64>,
}

/// A book's totals.
#[derive(Clone, Debug, PartialEq)]
pub struct Total {
    pub hash: String,
    pub title: String,
    pub authors: String,
    pub seconds: u64,
    pub pages: usize,
    pub last: u64,
}

/// So many words or characters in so long.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pace {
    pub count: f64,
    pub ms: f64,
}

impl Pace {
    fn add(&mut self, count: f64, ms: f64) {
        self.count += count;
        self.ms += ms;
    }

    /// A minute.
    pub fn a_minute(&self) -> Option<f64> {
        (self.ms > 0.0).then(|| self.count * 60_000.0 / self.ms)
    }
}

pub type Days<T> = BTreeMap<Date, T>;

/// One language read in one unit.
#[derive(Clone, Debug, Default)]
pub struct Tongue {
    pub lang: String,
    pub unit: String,
    pub all: Pace,
    pub days: Days<Pace>,
    /// The books read in it, the last read first: which, and how fast.
    pub books: Vec<(String, Pace)>,
}

pub fn day(seconds: u64) -> Date {
    Timestamp::from_second(seconds as i64).unwrap_or_default().to_zoned(TimeZone::system()).date()
}

pub fn today() -> Date {
    jiff::Zoned::now().date()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Range {
    Week,
    Month,
    Year,
}

impl Range {
    /// The first day of the one that a day is in, or of one so many further on.
    pub fn from(self, day: Date, further: i64) -> Date {
        let to = |d: Date, span: Span| d.checked_add(span).unwrap_or(d);
        match self {
            Range::Week => to(day, Span::new().days(-(day.weekday().to_sunday_zero_offset() as i64) + 7 * further)),
            Range::Month => to(day.first_of_month(), Span::new().months(further)),
            Range::Year => to(day.first_of_year(), Span::new().years(further)),
        }
    }

    /// What a chart has a bar for: the days of a week or a month, or the months of a year. Each with the day after its last.
    pub fn parts(self, day: Date) -> Vec<(Date, Date)> {
        let (mut at, end) = (self.from(day, 0), self.from(day, 1));
        let mut out = Vec::new();
        while at < end {
            let next = if self == Range::Year { Range::Month.from(at, 1) } else { at.tomorrow().unwrap_or(end) };
            out.push((at, next));
            at = next;
        }
        out
    }
}

impl Stats {
    pub fn at(file: PathBuf) -> Self {
        Self { file, ..Self::default() }
    }

    /// Reads what there is, if that hasn't been done.
    pub fn load(&mut self) {
        if std::mem::replace(&mut self.loaded, true) {
            return;
        }
        let text = fs::read_to_string(&self.file).unwrap_or_default();
        // A line that was cut off as the power went is left out.
        for line in text.lines().filter_map(|l| serde_json::from_str(l).ok()) {
            self.take(line);
        }
    }

    fn take(&mut self, line: Line) {
        match line {
            Line::Book(hash, title, authors) => {
                let book = self.books.entry(hash).or_default();
                (book.title, book.authors) = (title, authors);
            }
            Line::Read(hash, [page, start, duration, pages], speed) => {
                let read = self.books.entry(hash).or_default().reads.entry((start, page)).or_insert_with(|| Read { page, start, duration, pages, speed });
                (read.duration, read.pages) = (read.duration.max(duration), pages);
            }
            Line::Gone(hash, before) => {
                if let Some(book) = self.books.get_mut(&hash) {
                    book.reads.retain(|k, _| k.0 >= before);
                    if book.reads.is_empty() {
                        self.books.remove(&hash);
                    }
                }
            }
            Line::Pushed(at) => self.pushed = at,
            Line::Pulled(at) => self.pulled = at,
            Line::Sent(to, at) => _ = self.sent.insert(to, at),
        }
    }

    fn write(&mut self, lines: Vec<Line>) -> crate::Result<()> {
        let text: String = lines.iter().filter_map(|l| serde_json::to_string(l).ok()).map(|l| l + "\n").collect();
        let file = OpenOptions::new().create(true).append(true).open(&self.file);
        file.and_then(|mut f| f.write_all(text.as_bytes())).map_err(|e| format!("The reading statistics can't be saved: {e}"))?;
        if self.loaded {
            lines.into_iter().for_each(|l| self.take(l));
        }
        Ok(())
    }

    fn book_line(&self, hash: &str, title: &str, authors: &str) -> Option<Line> {
        let same = self.books.get(hash).is_some_and(|b| b.title == title && b.authors == authors);
        (!same).then(|| Line::Book(hash.into(), title.into(), authors.into()))
    }

    pub fn record(&mut self, hash: &str, title: &str, authors: &str, reads: Vec<Read>) -> crate::Result<()> {
        if reads.is_empty() {
            return Ok(());
        }
        let mut lines: Vec<Line> = self.book_line(hash, title, authors).into_iter().collect();
        lines.extend(reads.into_iter().map(|r| Line::Read(hash.into(), [r.page, r.start, r.duration, r.pages], r.speed)));
        self.write(lines)
    }

    pub fn delete(&mut self, hash: &str) -> crate::Result<()> {
        self.load();
        self.write(vec![Line::Gone(hash.into(), u64::MAX)])
    }

    /// What was read of one book is of another from now on.
    pub fn merge(&mut self, from: &str, to: &Total) -> crate::Result<()> {
        self.load();
        let Some(book) = self.books.get(from).cloned() else { return Ok(()) };
        self.record(&to.hash, &to.title, &to.authors, book.reads.into_values().collect())?;
        self.delete(from)
    }

    fn reads(&self) -> impl Iterator<Item = (&String, &Read)> {
        self.books.iter().flat_map(|(hash, b)| b.reads.values().map(move |r| (hash, r)))
    }

    /// Seconds read on each day, of all books or of one.
    pub fn days(&mut self, of: Option<&str>) -> Days<u64> {
        self.load();
        let mut out = Days::new();
        for (_, r) in self.reads().filter(|r| of.is_none_or(|h| h == r.0)) {
            *out.entry(day(r.start)).or_default() += r.duration;
        }
        out
    }

    /// Books that were read, the last first.
    pub fn totals(&mut self) -> Vec<Total> {
        self.load();
        let mut all: Vec<_> = self.books.iter().filter(|b| !b.1.reads.is_empty()).map(|(hash, b)| Total {
            hash: hash.clone(), title: b.title.clone(), authors: b.authors.clone(),
            seconds: b.reads.values().map(|r| r.duration).sum(),
            pages: b.reads.values().map(|r| r.page).collect::<HashSet<_>>().len(),
            last: b.reads.values().map(|r| r.start + r.duration).max().unwrap_or(0),
        }).collect();
        all.sort_by_key(|t| std::cmp::Reverse(t.last));
        all
    }

    /// Seconds a page of a book took, on average.
    pub fn a_page(&mut self, hash: &str) -> Option<f64> {
        self.load();
        let reads: Vec<u64> = self.books.get(hash)?.reads.values().map(|r| r.duration).filter(|&d| d > 0).collect();
        (!reads.is_empty()).then(|| reads.iter().sum::<u64>() as f64 / reads.len() as f64)
    }

    /// What a page of a book takes as a rule: of the last fifty, once there are five.
    pub fn usual_page(&mut self, hash: &str) -> Option<f64> {
        self.load();
        let mut last: Vec<u64> = self.books.get(hash)?.reads.values().rev().map(|r| r.duration).filter(|&d| d <= IDLE).take(50).collect();
        if last.len() < 5 {
            return None;
        }
        last.sort();
        let mid = last.len() / 2;
        Some(if last.len() % 2 == 1 { last[mid] as f64 } else { (last[mid - 1] + last[mid]) as f64 / 2.0 })
    }

    /// The same for every book, where it is known.
    pub fn usual_pages(&mut self) -> crate::shelf::Pace {
        self.load();
        let all: Vec<String> = self.books.keys().cloned().collect();
        all.into_iter().filter_map(|b| Some((b.clone(), self.usual_page(&b)?))).collect()
    }

    /// The books read on each day of a month, those read longest first: which, and for how many seconds.
    pub fn readings(&mut self, month: Date) -> Days<Vec<(String, u64)>> {
        self.load();
        let (first, end) = (Range::Month.from(month, 0), Range::Month.from(month, 1));
        let mut days: Days<BTreeMap<&String, u64>> = Days::new();
        for (hash, r) in self.reads().filter(|r| r.1.duration > 0) {
            let day = day(r.start);
            if (first..end).contains(&day) {
                *days.entry(day).or_default().entry(hash).or_default() += r.duration;
            }
        }
        days.into_iter().map(|(day, books)| {
            let mut books: Vec<_> = books.into_iter().map(|(h, s)| (h.clone(), s)).collect();
            books.sort_by_key(|b| std::cmp::Reverse(b.1));
            (day, books)
        }).collect()
    }

    /// How fast each language was read, the most read first.
    pub fn tongues(&mut self) -> Vec<Tongue> {
        self.load();
        let mut all: BTreeMap<(&str, &str), Tongue> = BTreeMap::new();
        let mut last: BTreeMap<(&str, &str, &str), (u64, Pace)> = BTreeMap::new();
        for (hash, r) in self.reads() {
            for s in &r.speed {
                let (count, ms) = (s.count as f64, s.duration_ms as f64);
                let t = all.entry((&s.lang, &s.unit)).or_default();
                t.all.add(count, ms);
                t.days.entry(day(s.start_time_ms / 1000)).or_default().add(count, ms);
                let book = last.entry((&s.lang, &s.unit, hash)).or_default();
                book.0 = book.0.max(s.start_time_ms + s.duration_ms);
                book.1.add(count, ms);
            }
        }
        let mut out: Vec<Tongue> = all.into_iter().map(|((lang, unit), t)| {
            let mut books: Vec<_> = last.iter().filter(|(k, _)| (k.0, k.1) == (lang, unit)).map(|(k, v)| (v.0, k.2.to_owned(), v.1)).collect();
            books.sort_by_key(|b| std::cmp::Reverse(b.0));
            Tongue { lang: lang.into(), unit: unit.into(), books: books.into_iter().map(|b| (b.1, b.2)).collect(), ..t }
        }).collect();
        out.sort_by(|a, b| b.all.ms.total_cmp(&a.all.ms));
        out
    }

    pub fn name(&self, hash: &str) -> (String, String) {
        self.books.get(hash).map(|b| (b.title.clone(), b.authors.clone())).unwrap_or_else(|| (hash.into(), String::new()))
    }

    // What goes between this device and the cloud, in its own terms.

    pub fn pulled(&mut self) -> u64 {
        self.load();
        self.pulled
    }

    pub fn pull(&mut self, rows: &Rows) -> crate::Result<bool> {
        let newest = rows.stat_pages.iter().filter_map(|p| p.updated_at_ms).max().unwrap_or(0);
        let mut lines: Vec<Line> = rows.stat_books.iter().filter_map(|b| self.book_line(&b.book_hash, &b.title, &b.authors)).collect();
        for p in rows.stat_pages.iter().filter(|p| p.deleted_at_ms.is_none_or(|d| d == 0)) {
            let speed = p.ext.get("speed").and_then(|s| s.as_array()).into_iter().flatten().filter_map(|s| serde_json::from_value(s.clone()).ok()).filter(Speed::is_sound).collect();
            if !self.books.contains_key(&p.book_hash) && !rows.stat_books.iter().any(|b| b.book_hash == p.book_hash) {
                lines.push(Line::Book(p.book_hash.clone(), p.book_hash.clone(), String::new()));
            }
            lines.push(Line::Read(p.book_hash.clone(), [p.page, p.start_time, p.duration, p.total_pages], speed));
        }
        lines.extend(rows.stat_books.iter().filter_map(|b| Some(Line::Gone(b.book_hash.clone(), b.deleted_at_ms.filter(|&d| d > 0)?.div_ceil(1000)))));
        let more = newest > self.pulled;
        if more {
            lines.push(Line::Pulled(newest));
        }
        self.write(lines)?;
        Ok(more)
    }

    /// What the cloud hasn't got, five hundred at a time, and up to where that goes. Those that began at once go together.
    pub fn to_push(&mut self) -> Option<(Rows, u64)> {
        self.load();
        let mut new: Vec<(&String, &Read)> = self.reads().filter(|r| r.1.start > self.pushed).collect();
        new.sort_by_key(|r| (r.1.start, r.1.page));
        let last = new.get(new.len().min(500).checked_sub(1)?)?.1.start;
        new.retain(|r| r.1.start <= last);
        let mut rows = Rows::default();
        for (hash, r) in new {
            if !rows.stat_books.iter().any(|b| b.book_hash == *hash) {
                let (title, authors) = self.name(hash);
                rows.stat_books.push(BookRow { book_hash: hash.clone(), title, authors, ..Default::default() });
            }
            rows.stat_pages.push(PageRow::of(hash, r));
        }
        Some((rows, last))
    }

    /// All of it, as a backup of Readest's has it.
    pub fn to_backup(&mut self) -> serde_json::Value {
        self.load();
        let books: Vec<_> = self.books.iter().map(|(hash, b)| serde_json::json!({ "bookMd5": hash, "title": b.title, "authors": b.authors })).collect();
        let events: Vec<_> = self.reads().map(|(hash, r)| {
            let mut event = serde_json::json!({ "bookMd5": hash, "page": r.page, "startTime": r.start, "duration": r.duration, "totalPages": r.pages });
            if !r.speed.is_empty() {
                event["speed"] = serde_json::json!(r.speed);
            }
            event
        }).collect();
        serde_json::json!({ "books": books, "events": events })
    }

    pub fn from_backup(&mut self, all: &serde_json::Value) -> crate::Result<()> {
        self.load();
        let text = |v: &serde_json::Value| v.as_str().unwrap_or_default().to_owned();
        let list = |key: &str| all[key].as_array().map_or(&[][..], |a| a);
        let stat_books = list("books").iter().map(|b| BookRow { book_hash: text(&b["bookMd5"]), title: text(&b["title"]), authors: text(&b["authors"]), ..Default::default() }).collect();
        let stat_pages = list("events").iter().map(|e| {
            let n = |key: &str| e[key].as_u64().unwrap_or(0);
            PageRow { book_hash: text(&e["bookMd5"]), page: n("page"), start_time: n("startTime"), duration: n("duration"), total_pages: n("totalPages"), ext: serde_json::json!({ "speed": e["speed"] }), ..Default::default() }
        }).collect();
        self.pull(&Rows { stat_books, stat_pages }).map(drop)
    }

    pub fn pushed(&mut self, to: u64) -> crate::Result<()> {
        self.write(vec![Line::Pushed(to)])
    }

    /// What another server hasn't got yet, the first first.
    pub fn after(&mut self, server: &str) -> Vec<(String, Read)> {
        self.load();
        let since = self.sent.get(server).copied().unwrap_or(0);
        let mut new: Vec<_> = self.reads().filter(|r| r.1.start > since).map(|(h, r)| (h.clone(), r.clone())).collect();
        new.sort_by_key(|r| (r.1.start, r.1.page));
        new
    }

    /// It has all up to then. That never goes back.
    pub fn sent(&mut self, server: &str, to: u64) -> crate::Result<()> {
        if self.sent.get(server).is_some_and(|s| *s >= to) { Ok(()) } else { self.write(vec![Line::Sent(server.to_owned(), to)]) }
    }

    /// What was read of a book, as another's.
    pub fn as_rows(&mut self, of: &str, to: &Total) -> Vec<Rows> {
        self.load();
        let Some(book) = self.books.get(of) else { return Vec::new() };
        let reads: Vec<_> = book.reads.values().collect();
        let name = BookRow { book_hash: to.hash.clone(), title: to.title.clone(), authors: to.authors.clone(), ..Default::default() };
        reads.chunks(500).map(|c| Rows { stat_books: vec![name.clone()], stat_pages: c.iter().map(|r| PageRow::of(&to.hash, r)).collect() }).collect()
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Rows {
    #[serde(deserialize_with = "crate::library::or_default")]
    pub stat_books: Vec<BookRow>,
    #[serde(deserialize_with = "crate::library::or_default")]
    pub stat_pages: Vec<PageRow>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BookRow {
    pub book_hash: String,
    #[serde(deserialize_with = "crate::library::or_default")]
    pub title: String,
    #[serde(deserialize_with = "crate::library::or_default")]
    pub authors: String,
    #[serde(skip_serializing)]
    pub deleted_at_ms: Option<u64>,
    /// When it was deleted here, as the cloud wants that written.
    #[serde(skip_deserializing, skip_serializing_if = "Option::is_none")]
    pub deleted_at: Option<String>,
}

impl BookRow {
    pub fn deleted(of: &Total) -> Self {
        Self { book_hash: of.hash.clone(), title: of.title.clone(), authors: of.authors.clone(), deleted_at_ms: None, deleted_at: Some(Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string()) }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PageRow {
    pub book_hash: String,
    pub page: u64,
    pub start_time: u64,
    pub duration: u64,
    pub total_pages: u64,
    #[serde(skip_serializing_if = "serde_json::Value::is_null")]
    pub ext: serde_json::Value,
    #[serde(skip_serializing)]
    pub updated_at_ms: Option<u64>,
    #[serde(skip_serializing)]
    pub deleted_at_ms: Option<u64>,
}

impl PageRow {
    fn of(hash: &str, r: &Read) -> Self {
        let ext = if r.speed.is_empty() { serde_json::Value::Null } else { serde_json::json!({ "speed": r.speed }) };
        Self { book_hash: hash.into(), page: r.page, start_time: r.start, duration: r.duration, total_pages: r.pages, ext, ..Self::default() }
    }
}

/// How many days in a row were read on, up to now and at most. A day has a minute of it at least.
pub fn streaks(days: &Days<u64>, today: Date) -> (u32, u32) {
    let read = |d: Date| days.get(&d).is_some_and(|&s| s >= 60);
    let mut now = 0;
    let mut at = if read(today) { today } else { today.yesterday().unwrap_or(today) };
    while read(at) {
        now += 1;
        at = at.yesterday().unwrap_or(Date::MIN);
    }
    let (mut most, mut run, mut last) = (0, 0, None);
    for &day in days.iter().filter(|d| *d.1 >= 60).map(|d| d.0) {
        run = if last == Some(day) { run + 1 } else { 1 };
        most = run.max(most);
        last = day.tomorrow().ok();
    }
    (now, most)
}

/// What was read from a day on, up to another.
pub fn between(days: &Days<Pace>, from: Date, to: Date) -> Pace {
    days.range(from..to).fold(Pace::default(), |mut all, (_, p)| {
        all.add(p.count, p.ms);
        all
    })
}

/// By how much one is faster than the one before.
pub fn change(now: Pace, before: Pace) -> Option<f64> {
    Some(now.a_minute()? / before.a_minute().filter(|&b| b != 0.0)? - 1.0)
}

/// How many words a text has, or characters where words aren't set apart: its unit, count and language.
pub fn count(text: &str, lang: &str) -> (&'static str, u64, String) {
    use unicode_segmentation::UnicodeSegmentation;
    let east = |c: char| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{2ceaf}');
    let base = lang.split(['-', '_']).next().unwrap_or("").to_lowercase();
    let base = if ["und", "mul", "zxx"].contains(&&*base) { String::new() } else { base };
    let letters = || text.chars().filter(|c| c.is_alphabetic());
    let by_letter = ["zh", "ja", "yue"].contains(&&*base) || base.is_empty() && letters().filter(|&c| east(c)).count() * 2 > letters().count();
    if by_letter {
        ("characters", text.chars().filter(|c| c.is_alphanumeric()).count() as u64, base)
    } else {
        ("words", text.unicode_words().count() as u64, base)
    }
}

/// `1h 36m`
pub fn long(minutes: u64) -> String {
    match (minutes / 60, minutes % 60) {
        (0, m) => format!("{m}m"),
        (h, 0) => format!("{h}h"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// Minutes that pages take: at the reader's own pace, or at a usual one.
pub fn minutes(pages: f64, usual: Option<f64>) -> u64 {
    (pages * usual.map_or(1500.0 / 1600.0, |s| s / 60.0)).round().max(1.0) as u64
}

/// Notes since when a page is there, and tells it as one that was read when that ends.
#[derive(Default)]
pub struct Tracker {
    open: Option<(u64, u64, u64)>,
    speed: Vec<Speed>,
}

impl Tracker {
    /// The page that is shown, of so many.
    pub fn page(&mut self, page: u64, pages: u64, now: u64) -> Vec<Read> {
        if self.open.is_some_and(|o| o.0 == page) {
            return Vec::new();
        }
        let read = self.end(now);
        self.open = Some((page, now, pages));
        read
    }

    /// It goes away, or lies there unread.
    pub fn end(&mut self, now: u64) -> Vec<Read> {
        let Some((page, start, pages)) = self.open.take() else { return Vec::new() };
        let duration = now.saturating_sub(start).min(IDLE);
        if duration < LEAST {
            return Vec::new();
        }
        vec![Read { page, start, duration, pages, speed: std::mem::take(&mut self.speed) }]
    }

    pub fn sample(&mut self, speed: Speed) {
        if speed.is_reading() {
            self.speed.push(speed);
        }
    }

    pub fn turns(&self, page: u64) -> bool {
        self.open.is_some_and(|o| o.0 != page)
    }

    pub fn since(&self) -> Option<u64> {
        self.open.map(|o| o.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(day: &str, hour: i8) -> u64 {
        day.parse::<Date>().unwrap().at(hour, 0, 0, 0).to_zoned(TimeZone::system()).unwrap().timestamp().as_second() as u64
    }

    #[test]
    fn reading_is_counted_and_kept() {
        let mut t = Tracker::default();
        assert!(t.page(1, 10, 100).is_empty() && t.page(1, 10, 110).is_empty());
        let read = t.page(2, 10, 140);
        assert_eq!((read[0].page, read[0].start, read[0].duration), (1, 100, 40));
        assert!(t.page(3, 10, 141).is_empty(), "leafed over");
        assert_eq!(t.end(10_000)[0].duration, 300);

        let file = std::env::temp_dir().join(format!("stats-{}.jsonl", std::process::id()));
        let _ = fs::remove_file(&file);
        let read = |page, start, duration| Read { page, start, duration, pages: 10, speed: vec![Speed { lang: "en".into(), unit: "words".into(), count: 200, duration_ms: 60_000, start_time_ms: start * 1000 }] };
        let mut s = Stats::at(file.clone());
        s.record("a", "A", "Ann", vec![read(1, at("2026-12-20", 9), 100), read(2, at("2026-12-20", 10), 50)]).unwrap();
        s.record("b", "B", "", vec![read(1, at("2026-12-21", 9), 300), read(1, at("2026-12-23", 9), 70)]).unwrap();
        let mut s = Stats::at(file.clone());
        let days = s.days(None);
        assert_eq!(days.values().copied().collect::<Vec<_>>(), [150, 300, 70]);
        assert_eq!(streaks(&days, "2026-12-24".parse().unwrap()), (1, 2));
        assert_eq!(s.totals().iter().map(|t| (&*t.title, t.seconds, t.pages)).collect::<Vec<_>>(), [("B", 370, 1), ("A", 150, 2)]);
        let tongues = s.tongues();
        assert_eq!((tongues.len(), tongues[0].all.a_minute(), &*tongues[0].books[0].0), (1, Some(200.0), "b"));
        assert_eq!(s.readings("2026-12-01".parse().unwrap()).len(), 3);

        // To the cloud, and back on another device, where one of them was deleted since.
        let (rows, to) = s.to_push().unwrap();
        s.pushed(to).unwrap();
        assert!(s.to_push().is_none());
        let mut json = serde_json::to_value(&rows).unwrap();
        assert!(json["statPages"][0]["ext"]["speed"][0]["durationMs"] == 60_000 && json["statPages"][0].get("deleted_at_ms").is_none());
        json["statPages"][0]["updated_at_ms"] = 5.into();
        json["statBooks"][0]["deleted_at_ms"] = 9_999_999_999_000u64.into();
        let other = file.with_extension("other");
        let _ = fs::remove_file(&other);
        let mut o = Stats::at(other.clone());
        assert!(o.pull(&serde_json::from_value(json).unwrap()).unwrap());
        assert_eq!((o.pulled(), o.totals().len()), (5, 1));

        let to = s.totals()[0].clone();
        s.merge("a", &to).unwrap();
        assert_eq!((s.totals().len(), s.totals()[0].seconds), (1, 520));
        let mut s = Stats::at(file.clone());
        assert_eq!(s.totals()[0].seconds, 520);
        o.from_backup(&s.to_backup()).unwrap();
        assert_eq!((o.totals()[0].seconds, o.tongues()[0].all), (520, s.tongues()[0].all));
        let _ = (fs::remove_file(file), fs::remove_file(other));
    }

    #[test]
    fn text_is_counted_by_words_or_letters() {
        assert_eq!(count("Well, it’s a rabbit-hole.", "en-US"), ("words", 5, "en".into()));
        assert_eq!(count("東京に行く。", "ja").1, 5);
        assert_eq!(count("東京に行く。", "").0, "characters");
        assert_eq!((long(48), long(120), long(96)), ("48m".into(), "2h".into(), "1h 36m".into()));
        assert_eq!(Range::Month.parts("2026-02-11".parse().unwrap()).len(), 28);
        assert_eq!((Range::Year.parts(today()).len(), Range::Week.parts(today()).len()), (12, 7));
    }
}
