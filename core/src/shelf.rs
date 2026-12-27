//! What the shelf shows: books and groups of them, found, grouped and ordered as in Readest's library.

use crate::{
    bookshelves::{self, Definition, Found, Shelf},
    library::{self, Book, Criterion, Library, Settings},
};
use regex::RegexBuilder;
use std::{cmp::Ordering, collections::HashMap, sync::Arc};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

#[derive(Clone, Debug)]
pub enum Item {
    Book(Arc<Book>),
    /// A folder, a series or an author. The name is a folder's whole path; the label its last part.
    Group { name: String, label: String, books: Vec<Arc<Book>> },
}

impl Item {
    pub fn books(&self) -> &[Arc<Book>] {
        match self {
            Item::Book(b) => std::slice::from_ref(b),
            Item::Group { books, .. } => books,
        }
    }
}

/// What books can be sorted by, in Readest's order, and whether each goes up by itself.
pub const SORTS: [(&str, &str, bool); 10] = [
    ("title", "Title", true),
    ("author", "Author", true),
    ("format", "Format", true),
    ("pages", "Pages", true),
    ("series", "Series", true),
    ("updated", "Date Read", false),
    ("created", "Date Added", false),
    ("published", "Date Published", false),
    ("progress", "Progress Read", false),
    ("timeRemaining", "Time Remaining", true),
];

/// The seconds a page takes the reader, by book, where that is known.
pub type Pace = HashMap<String, f64>;

/// What the library is sorted by, and then by, with what goes without saying: a series is in its order,
/// and so are the series of an author.
pub fn sorted_by(s: &Settings) -> ((&str, bool), Option<(&str, bool)>) {
    let by = if s.library_sort_by_auto && s.library_group_by == "series" { "series" } else { &s.library_sort_by };
    let then = match &*s.library_then_sort_by {
        "none" if s.library_group_by == "author" => "series",
        then => then,
    };
    ((by, s.library_sort_ascending), (then != "none").then_some((then, s.library_then_sort_ascending)))
}

/// Those that go without saying.
pub fn auto_sorts(s: &Settings) -> Vec<&str> {
    let ((by, _), then) = sorted_by(s);
    let first = (!s.library_sort_custom && by != s.library_sort_by).then_some(by);
    first.into_iter().chain(then.map(|t| t.0).filter(|_| s.library_then_sort_by == "none")).collect()
}

/// Every sort in the order it counts.
pub fn sort_order(s: &Settings) -> Vec<(&str, bool)> {
    let known = |by: &str| SORTS.iter().any(|s| s.0 == by);
    let mut all: Vec<(&str, bool)> = Vec::new();
    let (first, then) = sorted_by(s);
    let stored = s.library_sort_order.iter().map(|c| (&*c.by, c.ascending));
    let picked = [Some(first), then].into_iter().flatten().filter(|_| s.library_sort_order.is_empty());
    for sort in stored.chain(picked).chain(SORTS.iter().map(|s| (s.0, s.2))) {
        if known(sort.0) && all.iter().all(|s| s.0 != sort.0) {
            all.push(sort);
        }
    }
    all
}

/// Sorts by these from now on, which ends an order made by hand.
pub fn set_sort_order(s: &mut Settings, order: Vec<Criterion>) {
    let Some(first) = order.first().cloned() else { return };
    let then = order.get(1).cloned().unwrap_or(Criterion { by: "none".into(), ascending: true });
    (s.library_sort_custom, s.library_sort_by_auto) = (false, false);
    (s.library_sort_by, s.library_sort_ascending) = (first.by, first.ascending);
    (s.library_then_sort_by, s.library_then_sort_ascending) = (then.by, then.ascending);
    s.library_sort_order = order;
}

/// "45m left", "1.6h left" or "12h left".
pub fn left(minutes: u64) -> String {
    match minutes as f64 / 60.0 {
        ..1.0 => format!("{minutes}m left"),
        hours @ ..10.0 => format!("{}h left", (hours * 10.0).round() / 10.0),
        hours => format!("{}h left", hours.round()),
    }
}

/// Whether time is what some shelf goes by first or second. Then books say how much of it they still take.
pub fn is_timed(settings: &Settings) -> bool {
    let time = |by: &str| by == "timeRemaining";
    let (first, then) = sorted_by(settings);
    let global = !settings.library_sort_custom && (time(first.0) || then.is_some_and(|t| time(t.0)));
    bookshelves::shelves(settings).iter().map(|s| &s.definition).any(|d| {
        d.enabled && if d.use_global_sort == Some(false) { time(&d.sort.by) || time(&d.sort.then_by) } else { global }
    })
}

/// The minutes a book still takes, unless it says something else in that place.
pub fn time_left(book: &Book, pace: Option<f64>) -> Option<u64> {
    let read = book.is_audiobook() || matches!(book.reading_status.as_deref(), Some("finished" | "abandoned" | "unread"));
    let left = book.progress.map(|(at, of)| of - at).filter(|left| !read && *left != 0.)?;
    Some(crate::stats::minutes(left, pace))
}

#[derive(PartialEq, PartialOrd)]
enum Key {
    Text(String),
    Number(f64),
    /// Comes last, whichever way the rest goes.
    Missing,
}

/// For comparing names: case and accents aside, and with numbers by their value.
// ponytail: not the full Unicode collation Readest gets from the browser; Chinese titles go by code point, not pinyin.
pub(crate) fn fold(text: &str) -> String {
    let mut out = String::new();
    let mut digits = String::new();
    let mut add = |c: char| {
        if c.is_ascii_digit() {
            return digits.push(c);
        }
        if !digits.is_empty() {
            out += &format!("{:0>12}", digits.trim_start_matches('0'));
            digits.clear();
        }
        out.push(c);
    };
    let text = text.trim();
    match text.is_ascii() {
        true => text.chars().map(|c| c.to_ascii_lowercase()).for_each(&mut add),
        false => text.nfkd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).for_each(&mut add),
    }
    add('\0');
    out.pop();
    out
}

/// A title without its article: "The Expanse" is under E.
fn title(text: &str) -> &str {
    let text = text.trim_start();
    let rest = |article: &str| {
        let (a, rest) = text.split_at_checked(article.len())?;
        let rest = rest.strip_prefix(char::is_whitespace)?.trim_start();
        (a.eq_ignore_ascii_case(article) && !rest.is_empty()).then_some(rest)
    };
    ["the", "an", "a"].into_iter().find_map(rest).unwrap_or(text)
}

/// "Carroll, Lewis" is one name; "Neil Gaiman, Terry Pratchett" are two.
fn is_last_name_first(name: &str) -> bool {
    let parts: Vec<usize> = name.split(',').map(|p| p.split_whitespace().count()).collect();
    matches!(parts[..], [last, given] if (1..=3).contains(&last) && (1..=3).contains(&given) && (last == 1 || given == 1))
}

pub fn authors(book: &Book) -> Vec<String> {
    if let Some(list) = book.meta("author").and_then(|a| a.as_array()) {
        let names: Vec<_> = list.iter().filter_map(|a| Some(a.as_str()?.trim().to_owned())).filter(|a| !a.is_empty()).collect();
        if !names.is_empty() {
            return names;
        }
    }
    if is_last_name_first(&book.author) {
        return vec![book.author.trim().to_owned()];
    }
    let names = book.author.replace(" and ", ",").replace(['&', ';', '、', '，'], ",");
    names.split(',').map(|n| n.trim().trim_start_matches("and ").to_owned()).filter(|n| !n.is_empty()).collect()
}

fn last_name_first(name: &str) -> String {
    match name.trim().rsplit_once(' ') {
        Some((given, last)) if !name.contains(',') => format!("{last}, {given}"),
        _ => name.to_owned(),
    }
}

pub fn pages(book: &Book) -> Option<f64> {
    if book.is_audiobook() {
        return None;
    }
    book.page_count.or(book.progress.map(|p| p.1)).filter(|n| *n > 0.0)
}

fn text(book: &Book, key: &str) -> String {
    book.meta(key).and_then(|v| v.as_str()).unwrap_or_default().to_owned()
}

fn key(book: &Book, by: &str, pace: &Pace) -> Key {
    match by {
        "title" => Key::Text(fold(title(&book.title))),
        "author" => Key::Text(fold(&last_name_first(authors(book).first().map_or("", |a| a)))),
        "format" => Key::Text(book.format.clone()),
        "pages" => Key::Number(pages(book).unwrap_or(0.0)),
        "series" => Key::Text(fold(&book.series().map(|s| s.0).unwrap_or_default())),
        "created" => Key::Number(book.created_at as f64),
        "published" => Key::Text(text(book, "published")),
        "progress" => Key::Number(book.fraction().unwrap_or(0.0)),
        "timeRemaining" => time_left(book, pace.get(&book.hash).copied()).map_or(Key::Missing, |t| Key::Number(t as f64)),
        _ => Key::Number(book.updated_at as f64),
    }
}

fn place_in_series(book: &Book) -> Option<f64> {
    book.series()?.1?.trim().parse().ok()
}

fn compare(a: &Key, b: &Key, up: bool) -> Ordering {
    let order = a.partial_cmp(b).unwrap_or(Ordering::Equal);
    if up || (*a == Key::Missing) != (*b == Key::Missing) { order } else { order.reverse() }
}

/// How books are grouped and sorted.
struct View<'a> {
    group_by: &'a str,
    /// The sort picked, then others for what is the same by that; and the same inside a group.
    sorts: Vec<(&'a str, bool)>,
    inside: Vec<(&'a str, bool)>,
    /// They are put in an order by hand after that.
    by_hand: bool,
    pace: &'a Pace,
}

impl<'a> View<'a> {
    /// As the View menu says.
    fn of(settings: &'a Settings, pace: &'a Pace) -> Self {
        let mut view = Self { group_by: &settings.library_group_by, sorts: vec![("updated", false)], inside: vec![("updated", false)], by_hand: settings.library_sort_custom, pace };
        let (first, then) = sorted_by(settings);
        match () {
            () if view.by_hand => {}
            () if settings.library_sort_order.is_empty() => view.sorted(first, then),
            () => (view.sorts, view.inside) = (sort_order(settings), sort_order(settings)),
        }
        view
    }

    /// Within a group it is the second that counts first.
    fn sorted(&mut self, first: (&'a str, bool), then: Option<(&'a str, bool)>) {
        self.sorts = [first].into_iter().chain(then).collect();
        self.inside = then.into_iter().chain([first]).collect();
    }

    /// As a shelf says, which may be the same.
    fn on(settings: &'a Settings, shelf: &'a Shelf, definition: &'a Definition, pace: &'a Pace) -> Self {
        let mut view = Self::of(settings, pace);
        if definition.use_global_grouping == Some(false) {
            view.group_by = definition.group_by.as_deref().unwrap_or("group");
        }
        if definition.use_global_sort == Some(false) {
            let s = &definition.sort;
            view.sorted((&s.by, s.ascending), (s.then_by != "none").then_some((&*s.then_by, s.then_ascending)));
            view.by_hand = shelf.by_hand;
        }
        view
    }
}

/// What a book or a group goes by when it is sorted, worked out once.
struct Keys {
    all: Vec<Key>,
    /// Where a book is in its series.
    place: Option<f64>,
}

impl Keys {
    fn of(book: &Book, sorts: &[(&str, bool)], pace: &Pace) -> Self {
        Self { all: sorts.iter().map(|s| key(book, s.0, pace)).collect(), place: place_in_series(book) }
    }

    /// `same` tells apart what is equal by its series.
    fn compare(&self, other: &Self, sorts: &[(&str, bool)], same: impl Fn() -> Ordering) -> Ordering {
        for (i, &(by, up)) in sorts.iter().enumerate() {
            let order = compare(&self.all[i], &other.all[i], up);
            if order.is_ne() {
                return order;
            }
            let order = if by == "series" { same() } else { order };
            if order.is_ne() {
                return if up { order } else { order.reverse() };
            }
        }
        Ordering::Equal
    }

    fn compare_books(&self, other: &Self, sorts: &[(&str, bool)]) -> Ordering {
        self.compare(other, sorts, || self.place.unwrap_or(0.0).total_cmp(&other.place.unwrap_or(0.0)))
    }
}

fn group_key(label: &str, books: &[Arc<Book>], by: &str, group_by: &str, pace: &Pace) -> Key {
    let most = |of: &dyn Fn(&Book) -> f64| Key::Number(books.iter().map(|b| of(b)).fold(0.0, f64::max));
    match by {
        "title" => Key::Text(fold(title(label))),
        "author" if group_by == "author" => Key::Text(fold(&last_name_first(label))),
        "author" if group_by == "series" => books.first().map_or(Key::Text(String::new()), |b| key(b, "author", pace)),
        "author" | "series" | "format" => Key::Text(fold(label)),
        "pages" => Key::Number(books.iter().filter_map(|b| pages(b)).sum()),
        "created" => most(&|b| b.created_at as f64),
        "published" => Key::Text(books.iter().map(|b| text(b, "published")).max().unwrap_or_default()),
        "progress" => most(&|b| b.fraction().unwrap_or(0.0)),
        "timeRemaining" => books.iter().filter_map(|b| time_left(b, pace.get(&b.hash).copied())).min().map_or(Key::Missing, |t| Key::Number(t as f64)),
        _ => most(&|b| b.updated_at as f64),
    }
}

/// Whether a book is one looked for: by title, author, format, group, description, tags or subjects.
// ponytail: no `author:herbert and tags:scifi`, which Readest also takes.
fn finder(query: &str) -> impl Fn(&Book) -> bool {
    let query = query.trim().to_owned();
    let pattern = RegexBuilder::new(&query).case_insensitive(true).build();
    // An unfinished pattern is plain text.
    let pattern = pattern.or_else(|_| RegexBuilder::new(&regex::escape(&query)).case_insensitive(true).build());
    move |book| {
        let Some(pattern) = pattern.as_ref().ok().filter(|_| !query.is_empty()) else { return true };
        let subjects = book.meta("subject").map(|s| s.to_string()).unwrap_or_default();
        let tags = book.tags.as_ref().map(|t| t.join(" ")).unwrap_or_default();
        let group = book.group_name.as_deref().unwrap_or_default();
        [&book.title, &book.author, &book.format, group, &text(book, "description"), &tags, &subjects]
            .into_iter()
            .any(|t| !t.is_empty() && pattern.is_match(t))
    }
}

/// What is in `group`, or at the top when that is empty.
fn arrange(books: Vec<Arc<Book>>, view: &View, group: &str) -> Vec<Item> {
    let group_by = view.group_by;
    let (mut single, mut groups) = (Vec::new(), HashMap::<String, (String, Vec<Arc<Book>>)>::new());
    for book in books {
        let mut names = match group_by {
            "series" => Vec::from_iter(book.series().map(|s| s.0.trim().to_owned()).filter(|s| !s.is_empty())),
            "author" => authors(&book),
            "tag" => book.tags.clone().unwrap_or_default(),
            "subject" => bookshelves::subjects(&book),
            "status" => vec![bookshelves::status(&book).0.to_owned()],
            "none" => Vec::new(),
            _ => {
                let path = book.group_name.clone().unwrap_or_default();
                let below = match group {
                    "" => Some(path.as_str()),
                    group => path.strip_prefix(group).and_then(|p| if p.is_empty() { Some(p) } else { p.strip_prefix('/') }),
                };
                match below {
                    None => {}
                    Some("") => single.push(book),
                    Some(below) => {
                        let label = below.split('/').next().unwrap_or(below).to_owned();
                        let name = if group.is_empty() { label.clone() } else { format!("{group}/{label}") };
                        groups.entry(name).or_insert_with(|| (label, Vec::new())).1.push(book);
                    }
                }
                continue;
            }
        };
        names.iter_mut().for_each(|n| *n = n.trim().to_owned());
        names.retain(|n| !n.is_empty());
        names.sort();
        names.dedup();
        if !group.is_empty() {
            if names.iter().any(|n| n == group) {
                single.push(book);
            }
        } else if names.is_empty() {
            single.push(book);
        } else {
            for name in names {
                let label = if group_by == "status" { bookshelves::status(&book).1.to_owned() } else { name.clone() };
                groups.entry(name).or_insert_with(|| (label, Vec::new())).1.push(book.clone());
            }
        }
    }

    let sorts = &view.sorts;
    let in_group = |books: Vec<Arc<Book>>| -> Vec<Arc<Book>> {
        let mut all: Vec<_> = books.into_iter().map(|b| (Keys::of(&b, &view.inside, view.pace), b)).collect();
        all.sort_by(|(a, _), (b, _)| match (group_by, a.place, b.place) {
            ("series", Some(a), Some(b)) => a.total_cmp(&b),
            ("series", Some(_), None) => Ordering::Less,
            ("series", None, Some(_)) => Ordering::Greater,
            _ => a.compare_books(b, &view.inside),
        });
        all.into_iter().map(|(_, b)| b).collect()
    };
    if !group.is_empty() && group_by == "series" {
        return in_group(single).into_iter().map(Item::Book).collect();
    }
    let mut items: Vec<Item> = single.into_iter().map(Item::Book).collect();
    items.extend(groups.into_iter().map(|(name, (label, books))| Item::Group { name, label, books: in_group(books) }));
    let mut all: Vec<(Keys, bool, Item)> = items.into_iter().map(|item| match &item {
        Item::Book(b) => (Keys::of(b, sorts, view.pace), true, item),
        Item::Group { label, books, .. } => {
            let keys = sorts.iter().map(|s| group_key(label, books, s.0, group_by, view.pace)).collect();
            (Keys { all: keys, place: None }, false, item)
        }
    }).collect();
    let timed = sorts.first().is_some_and(|s| s.0 == "timeRemaining");
    all.sort_by(|(a, a_book, a_item), (b, b_book, b_item)| {
        if *a_book && *b_book {
            return a.compare_books(b, sorts);
        }
        // A group says nothing of the time it takes, so where that counts first it comes after the books that do.
        let says = |i: &Item| matches!(i, Item::Book(b) if time_left(b, None).is_some());
        if timed && says(a_item) != says(b_item) {
            return says(b_item).cmp(&says(a_item));
        }
        // A series comes before its books.
        a.compare(b, sorts, || a_book.cmp(b_book)).then(a_book.cmp(b_book))
    });
    all.into_iter().map(|i| i.2).collect()
}

/// A part of the library as it is shown: a shelf, or what was looked for.
pub struct Section {
    pub shelf: Definition,
    /// What stands above it. The default shelf has nothing there.
    pub heading: Option<String>,
    /// `carousel`, `grid` or `list`.
    pub layout: String,
    pub group_by: String,
    /// It is in an order made by hand, and may be put in another.
    pub by_hand: bool,
    pub items: Vec<Item>,
}

/// What the library shows: every shelf that has books; or one, with the `group` that is open on
/// it; or all that `query` finds.
pub fn sections<'a>(books: impl Iterator<Item = &'a Arc<Book>>, settings: &Settings, query: &str, open: Option<(&str, &str)>, pace: &Pace) -> Vec<Section> {
    let shelves = bookshelves::shelves(settings);
    let mode = &settings.library_view_mode;
    let mut books: Vec<_> = books.cloned().collect();
    // What is the same by every sort: the one read last comes first.
    books.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.hash.cmp(&b.hash)));
    if !query.trim().is_empty() {
        let found = finder(query);
        books.retain(|b| found(b));
        let shelf = shelves.into_iter().map(|s| s.definition).find(|d| d.id == bookshelves::DEFAULT).expect("a default shelf");
        let view = View { group_by: "none", ..View::of(settings, pace) };
        let section = Section { shelf, heading: Some("Search results".into()), layout: mode.clone(), group_by: "none".into(), by_hand: false, items: arrange(books, &view, "") };
        return Vec::from_iter(Some(section).filter(|s| !s.items.is_empty()));
    }
    let mut definitions: Vec<_> = shelves.iter().map(|s| s.definition.clone()).collect();
    if definitions.iter().all(|d| !d.enabled) {
        definitions.iter_mut().filter(|d| d.id == bookshelves::DEFAULT).for_each(|d| d.enabled = true);
    }
    // A group that was opened from a book's details is of the whole library.
    if let Some(("", group)) = open {
        let of = shelves.iter().zip(&definitions).find(|(s, _)| s.definition.id == bookshelves::DEFAULT);
        let whole = |(s, d): (&Shelf, &Definition)| {
            let mut d = d.clone();
            (d.use_global_grouping, d.group_by) = (None, None);
            section(s, d, Found { matching: books.len(), books: books.clone() }, settings, group, pace)
        };
        return of.map(whole).filter(|s| !s.items.is_empty()).into_iter().collect();
    }
    let found = bookshelves::share(&books, &definitions);
    let shown = shelves.iter().zip(definitions).zip(found).filter(|((_, d), _)| d.enabled && open.is_none_or(|o| o.0 == d.id));
    shown.map(|((s, d), found)| section(s, d, found, settings, open.map_or("", |o| o.1), pace)).filter(|s| !s.items.is_empty()).collect()
}

/// Every shelf by itself, also one that isn't shown in the library, as a widget on a phone's home screen has it.
pub fn each(books: &[Arc<Book>], settings: &Settings, pace: &Pace) -> Vec<Section> {
    let mut books = books.to_vec();
    books.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.hash.cmp(&b.hash)));
    let shelves = bookshelves::shelves(settings);
    (0..shelves.len()).map(|i| {
        let mut definitions: Vec<_> = shelves.iter().map(|s| s.definition.clone()).collect();
        definitions[i].enabled = true;
        let found = bookshelves::share(&books, &definitions).swap_remove(i);
        section(&shelves[i], definitions[i].clone(), found, settings, "", pace)
    }).collect()
}

fn section(shelf: &Shelf, definition: Definition, found: Found, settings: &Settings, group: &str, pace: &Pace) -> Section {
    let view = View::on(settings, shelf, &definition, pace);
    let mut items = arrange(found.books, &view, group);
    if view.by_hand {
        shelf.arrange_by_hand(&mut items, view.group_by, group);
    }
    let layout = if definition.layout == "carousel" { &definition.layout } else { &settings.library_view_mode };
    Section {
        heading: (definition.id != bookshelves::DEFAULT).then(|| definition.title().to_owned()),
        layout: layout.clone(), group_by: view.group_by.to_owned(), by_hand: view.by_hand, items, shelf: definition,
    }
}

/// How one shelf looks with these settings, whether it is on or not: what is on it, how many
/// books that is, and how many match.
pub fn preview<'a>(books: impl Iterator<Item = &'a Arc<Book>>, settings: &Settings, of: &Definition, pace: &Pace) -> (Section, usize, usize) {
    let mut books: Vec<_> = books.cloned().collect();
    books.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.hash.cmp(&b.hash)));
    let shelves = bookshelves::shelves(settings);
    let at = shelves.iter().position(|s| s.definition.id == of.id).unwrap_or(0);
    let mut definitions: Vec<_> = shelves.iter().map(|s| s.definition.clone()).collect();
    definitions[at] = of.clone();
    definitions[at].enabled = true;
    let found = bookshelves::share(&books, &definitions).swap_remove(at);
    let (count, matching) = (found.books.len(), found.matching);
    let mut shown = section(&shelves[at], definitions.swap_remove(at), found, settings, "", pace);
    shown.heading.get_or_insert_with(|| of.title().to_owned());
    (shown, count, matching)
}

/// How far a series is read, and the book to go on with.
pub struct SeriesProgress {
    pub finished: usize,
    pub total: usize,
    pub next: Option<Arc<Book>>,
    pub started: bool,
    /// Those still to be read, from the one it goes on with.
    upcoming: Vec<Arc<Book>>,
}

/// Counts one release of a series, that which was read last: one language, and each number once
/// (Readest's `seriesProgress`).
// ponytail: comics go by their number alone; Readest also tells volumes from the chapters in them
pub fn series_progress(books: &[Arc<Book>]) -> SeriesProgress {
    let status = |b: &Book| bookshelves::status(b).0.to_owned();
    let mut series = books.to_vec();
    series.sort_by(|a, b| number(a).total_cmp(&number(b)));
    // An upload moves the time of a finished book; the one of its status stays.
    let read = |b: &Book| if is_finished(b) { b.reading_status_updated_at.unwrap_or(0) } else { b.updated_at };
    let last = series.iter().filter(|b| status(b) == "reading" || is_finished(b)).max_by_key(|b| read(b)).cloned();
    let Some(from) = last.clone().or_else(|| series.first().cloned()) else { return SeriesProgress { finished: 0, total: 0, next: None, started: false, upcoming: Vec::new() } };
    let release = release_of(&from, series);
    let is_last = |b: &Book| last.as_ref().is_some_and(|l| l.hash == b.hash);
    let is_open = |b: &&Arc<Book>| ["unread", "reading"].contains(&&*status(b)) && (number(b).is_finite() || is_last(b));
    let at = release.iter().position(|b| is_last(b)).unwrap_or(0);
    // Those skipped on the way come once nothing is left ahead.
    let upcoming: Vec<_> = release[at..].iter().chain(&release[..at]).filter(is_open).cloned().collect();
    let next = upcoming.first().cloned();
    SeriesProgress { finished: release.iter().filter(|b| is_finished(b)).count(), total: release.len(), next, started: last.is_some(), upcoming }
}

fn is_finished(b: &Book) -> bool {
    bookshelves::status(b).0 == "finished"
}

fn number(b: &Book) -> f64 {
    place_in_series(b).unwrap_or(f64::INFINITY)
}

/// The books that make up one series with this one, of those given in their order: in its language and release, each number once.
fn release_of(from: &Book, series: Vec<Arc<Book>>) -> Vec<Arc<Book>> {
    let tongue = |b: &Book| text(b, "language").split(['-', '_']).next().unwrap_or_default().to_lowercase();
    let same = |b: &Book| [b.format == from.format, text(b, "language") == text(from, "language"), text(b, "translator") == text(from, "translator"), text(b, "publisher") == text(from, "publisher")];
    let rank = |b: &Book| if b.hash == from.hash { usize::MAX } else { same(b).into_iter().filter(|s| *s).count() + if is_finished(b) { 10 } else { 0 } };
    let mut release: Vec<Arc<Book>> = Vec::new();
    for book in series {
        if book.hash != from.hash && !tongue(&book).is_empty() && !tongue(from).is_empty() && tongue(&book) != tongue(from) {
            continue;
        }
        match release.last_mut() {
            Some(before) if number(&book).is_finite() && number(before) == number(&book) => {
                if rank(&book) > rank(before) {
                    *before = book;
                }
            }
            _ => release.push(book),
        }
    }
    release
}

/// The numbered books of a book's series, in their order, and where in them it is.
fn numbered(book: &Book, books: &[Arc<Book>]) -> Option<(usize, Vec<Arc<Book>>)> {
    let name = book.series()?.0;
    place_in_series(book)?;
    let mut series: Vec<_> = books.iter().filter(|b| b.deleted_at.is_none() && b.hash != book.hash && b.series().is_some_and(|s| s.0.trim() == name.trim()) && place_in_series(b).is_some()).cloned().chain([Arc::new(book.clone())]).collect();
    series.sort_by(|a, b| number(a).total_cmp(&number(b)));
    let release = release_of(book, series);
    Some((release.iter().position(|b| b.hash == book.hash)?, release))
}

/// The book that follows this one in its series, read or not; and the first and the last whole number between them that aren't
/// there (Readest's utils/series.ts).
pub fn next_in_series(book: &Book, books: &[Arc<Book>]) -> Option<(Arc<Book>, Option<(i64, i64)>)> {
    let (at, release) = numbered(book, books)?;
    let next = release.get(at + 1)?.clone();
    let (first, last) = (number(book).floor() as i64 + 1, number(&next).ceil() as i64 - 1);
    Some((next, (first <= last).then_some((first, last))))
}

/// The books of a series up to this one, where one before it isn't finished yet.
pub fn unfinished_up_to(book: &Book, books: &[Arc<Book>]) -> Vec<Arc<Book>> {
    let Some((at, mut release)) = numbered(book, books) else { return Vec::new() };
    release.truncate(at + 1);
    if release[..at].iter().any(|b| b.reading_status.as_deref() != Some("finished")) { release } else { Vec::new() }
}

/// What isn't on this device of the next unread books of each series that is to have so many of them there (Readest's
/// useKeepOffline). The one that is being read comes on top.
pub fn to_keep(books: &[Arc<Book>], keep: &std::collections::BTreeMap<String, usize>) -> Vec<String> {
    keep.iter().flat_map(|(series, count)| {
        let of: Vec<_> = books.iter().filter(|b| b.deleted_at.is_none() && b.series().is_some_and(|s| s.0.trim() == series)).cloned().collect();
        let upcoming = series_progress(&of).upcoming;
        let reading = upcoming.first().is_some_and(|b| bookshelves::status(b).0 == "reading") as usize;
        upcoming.into_iter().take(count + reading).filter(|b| b.uploaded_at.is_some() && b.downloaded_at.is_none()).map(|b| b.hash.clone()).collect::<Vec<_>>()
    }).collect()
}

/// The folders there are, and those they are in, by name.
pub fn folders<'a>(books: impl Iterator<Item = &'a Book>) -> Vec<String> {
    let mut all: Vec<String> = Vec::new();
    for path in books.filter_map(|b| b.group_name.as_deref()).filter(|p| !p.is_empty()) {
        all.extend(path.match_indices('/').map(|(i, _)| path[..i].to_owned()).chain([path.to_owned()]));
    }
    all.sort_by_cached_key(|p| fold(p));
    all.dedup();
    all
}

impl Library {
    /// Puts books into a folder, or out of any.
    pub fn set_group(&mut self, hashes: &[String], folder: Option<&str>) {
        for hash in hashes {
            self.update(hash, |b| {
                b.group_id = folder.map(library::group_id);
                b.group_name = folder.map(str::to_owned);
                b.group_updated_at = Some(library::now().max(b.group_updated_at.unwrap_or(0) + 1));
            });
        }
    }

    pub fn set_status(&mut self, hashes: &[String], status: Option<&str>) {
        for hash in hashes {
            self.update(hash, |b| {
                b.reading_status = status.map(str::to_owned);
                b.reading_status_updated_at = Some(library::now().max(b.reading_status_updated_at.unwrap_or(0) + 1));
                b.touch();
            });
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use serde_json::json;

    fn book(title: &str, author: &str, group: &str, updated_at: u64) -> Book {
        let group_name = (!group.is_empty()).then(|| group.to_owned());
        Book { hash: title.into(), title: title.into(), author: author.into(), group_name, updated_at, format: "EPUB".into(), ..Default::default() }
    }

    pub(crate) fn shared(books: &[Book]) -> Vec<Arc<Book>> {
        books.iter().cloned().map(Arc::new).collect()
    }

    fn names(items: &[Item]) -> Vec<&str> {
        items.iter().map(|i| match i { Item::Book(b) => &*b.title, Item::Group { name, .. } => name }).collect()
    }

    #[test]
    fn shelf_is_readests() {
        let mut two = book("Second", "Neil Gaiman, Terry Pratchett", "", 5);
        two.metadata = Some(json!({"series": "Saga", "seriesIndex": 2, "description": "about dragons"}));
        let mut one = book("First", "Carroll, Lewis", "", 1);
        one.metadata = Some(json!({"series": "Saga", "seriesIndex": 1}));
        let books = [
            book("The Zoo", "Ann Bell", "", 9), book("Book 10", "Émile Zola", "Fiction/French", 3), book("Book 9", "Bo Acker", "Fiction", 4), two, one,
        ];
        let mut s = Settings::default();
        let show = |s: &Settings, query: &str, group: &str| {
            let found = finder(query);
            let books = books.iter().filter(|b| found(b)).map(|b| Arc::new(b.clone())).collect();
            names(&arrange(books, &View::of(s, &Pace::new()), group)).into_iter().map(String::from).collect::<Vec<_>>()
        };
        assert_eq!(show(&s, "", ""), ["The Zoo", "Second", "Fiction", "First"]);
        assert_eq!(show(&s, "", "Fiction"), ["Book 9", "Fiction/French"]);
        assert_eq!(show(&s, "", "Fiction/French"), ["Book 10"]);
        assert_eq!(show(&s, "dragon", ""), ["Second"]);
        assert_eq!(show(&s, "book (", ""), Vec::<String>::new());
        (s.library_sort_by, s.library_sort_ascending, s.library_group_by) = ("title".into(), true, "none".into());
        assert_eq!(show(&s, "", ""), ["Book 9", "Book 10", "First", "Second", "The Zoo"]);
        s.library_sort_by = "author".into();
        assert_eq!(show(&s, "", ""), ["Book 9", "The Zoo", "First", "Second", "Book 10"]);
        s.library_group_by = "series".into();
        assert_eq!(show(&s, "", "Saga"), ["First", "Second"]);
        s.library_group_by = "author".into();
        assert_eq!(show(&s, "", ""), ["Bo Acker", "Ann Bell", "Carroll, Lewis", "Neil Gaiman", "Terry Pratchett", "Émile Zola"]);
        assert_eq!(folders(books.iter()), ["Fiction", "Fiction/French"]);
    }

    #[test]
    fn a_series_goes_on_where_it_was_left() {
        let part = |title: &str, n: f64, status: &str, at: u64, lang: &str| Arc::new(Book {
            metadata: Some(json!({"series": "Saga", "seriesIndex": n, "language": lang})), reading_status: (!status.is_empty()).then(|| status.into()),
            reading_status_updated_at: (status == "finished").then_some(at), progress: status.is_empty().then_some((3., 10.)), ..book(title, "", "", at)
        });
        let told = |books: &[Arc<Book>]| { let p = series_progress(books); (p.finished, p.total, p.next.map(|b| b.title.clone()).unwrap_or_default(), p.started) };
        assert_eq!(told(&[part("Two", 2., "unread", 9, "en"), part("One", 1., "unread", 1, "en")]), (0, 2, "One".into(), false));
        let mut books = vec![part("One", 1., "unread", 1, "en"), part("Two", 2., "finished", 5, "en"), part("Three", 3., "unread", 9, "en"), part("Deux", 2., "unread", 3, "fr")];
        assert_eq!(told(&books), (1, 3, "Three".into(), true));
        books[2] = part("Three", 3., "finished", 9, "en");
        assert_eq!(told(&books), (2, 3, "One".into(), true));
        books.push(part("Four", 4., "", 12, "en"));
        assert_eq!(told(&books), (2, 4, "Four".into(), true));
    }

    #[test]
    fn sorts_count_in_their_order() {
        let with = |title: &str, author: &str, at: f64, status: &str| Book { progress: (at > 0.).then_some((at, 100.)), reading_status: (!status.is_empty()).then(|| status.into()), ..book(title, author, "", 1) };
        let mut of_saga = with("Third", "Ann", 90., "");
        of_saga.metadata = Some(json!({"series": "Saga", "seriesIndex": 3}));
        let books = [with("B", "Bo", 50., ""), with("A", "Bo", 0., ""), with("C", "Ann", 10., "finished"), of_saga];
        let mut s = Settings { library_group_by: "none".into(), ..Settings::default() };
        let show = |s: &Settings, pace: &[(&str, f64)]| {
            let pace = pace.iter().map(|p| (p.0.to_owned(), p.1)).collect();
            sections(shared(&books).iter(), s, "", None, &pace).iter().find(|s| s.shelf.id == bookshelves::DEFAULT).map(|s| names(&s.items).join(" ")).unwrap()
        };
        let by = |all: &[(&str, bool)]| all.iter().map(|&(by, ascending)| Criterion { by: by.into(), ascending }).collect();
        // The list starts with what is in use, and holds everything.
        assert_eq!((sort_order(&s)[0], sort_order(&s).len(), auto_sorts(&s)), (("updated", false), 10, vec![]));
        set_sort_order(&mut s, by(&[("author", true), ("title", false)]));
        assert_eq!(show(&s, &[]), "Third C B A");
        assert_eq!((&*s.library_then_sort_by, sort_order(&s)[1]), ("title", ("title", false)));
        // Books that take no time come last both ways, and the reader's own pace counts.
        set_sort_order(&mut s, by(&[("timeRemaining", true), ("title", true)]));
        assert_eq!(show(&s, &[]), "Third B A C");
        assert_eq!(show(&s, &[("Third", 6000.)]), "B Third A C");
        set_sort_order(&mut s, by(&[("timeRemaining", false), ("title", true)]));
        assert_eq!((show(&s, &[]), is_timed(&s)), ("B Third A C".into(), true));
        assert_eq!((time_left(&books[0], None), time_left(&books[2], None)), (Some(47), None));
        assert_eq!([45, 60, 98, 640].map(left), ["45m left", "1h left", "1.6h left", "11h left"]);
        // By series, and an author's books by theirs, without being asked.
        s = Settings { library_group_by: "series".into(), ..Settings::default() };
        assert_eq!((sort_order(&s)[0].0, auto_sorts(&s)), ("series", vec!["series"]));
        s.library_group_by = "author".into();
        assert_eq!((sort_order(&s)[1].0, auto_sorts(&s)), ("series", vec!["series"]));
    }

    #[test]
    fn a_series_goes_on() {
        let book = |hash: &str, n: &str, done: bool| Arc::new(Book { hash: hash.into(), reading_status: done.then(|| "finished".into()), metadata: Some(json!({ "series": "S", "seriesIndex": n })), ..Book::default() });
        let all = [book("a", "1", true), book("b", "2", false), book("d", "5", false)];
        assert_eq!(next_in_series(&all[1], &all).map(|n| (n.0.hash.clone(), n.1)), Some(("d".into(), Some((3, 4)))));
        assert!(next_in_series(&all[2], &all).is_none());
        assert_eq!((unfinished_up_to(&all[1], &all).len(), unfinished_up_to(&all[2], &all).len()), (0, 3));
    }
}
