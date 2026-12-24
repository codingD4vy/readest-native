//! What the shelf shows: books and groups of them, found, grouped and ordered as in Readest's library.

use crate::{
    bookshelves::{self, Definition, Found, Shelf},
    library::{self, Book, Library, Settings},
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

/// What books can be sorted by, in Readest's order, and whether each goes up by itself.
pub const SORTS: [(&str, &str, bool); 9] = [
    ("title", "Title", true),
    ("author", "Author", true),
    ("format", "Format", true),
    ("pages", "Pages", true),
    ("series", "Series", true),
    ("updated", "Date Read", false),
    ("created", "Date Added", false),
    ("published", "Date Published", false),
    ("progress", "Progress Read", false),
];

#[derive(PartialEq, PartialOrd)]
enum Key {
    Text(String),
    Number(f64),
}

/// For comparing names: case and accents aside, and with numbers by their value.
// ponytail: not the full Unicode collation Readest gets from the browser; Chinese titles go by code point, not pinyin.
fn fold(text: &str) -> String {
    let mut out = String::new();
    let mut digits = String::new();
    for c in text.trim().nfkd().filter(|c| !is_combining_mark(*c)).flat_map(char::to_lowercase).chain(['\0']) {
        if c.is_ascii_digit() {
            digits.push(c);
            continue;
        }
        if !digits.is_empty() {
            out += &format!("{:0>12}", digits.trim_start_matches('0'));
            digits.clear();
        }
        out.push(c);
    }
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
    book.page_count.or(book.progress.map(|p| p.1)).filter(|n| *n > 0.0)
}

fn text(book: &Book, key: &str) -> String {
    book.meta(key).and_then(|v| v.as_str()).unwrap_or_default().to_owned()
}

fn key(book: &Book, by: &str) -> Key {
    match by {
        "title" => Key::Text(fold(title(&book.title))),
        "author" => Key::Text(fold(&last_name_first(authors(book).first().map_or("", |a| a)))),
        "format" => Key::Text(book.format.clone()),
        "pages" => Key::Number(pages(book).unwrap_or(0.0)),
        "series" => Key::Text(fold(&book.series().map(|s| s.0).unwrap_or_default())),
        "created" => Key::Number(book.created_at as f64),
        "published" => Key::Text(text(book, "published")),
        "progress" => Key::Number(book.fraction().unwrap_or(0.0)),
        _ => Key::Number(book.updated_at as f64),
    }
}

fn place_in_series(book: &Book) -> Option<f64> {
    book.series()?.1?.trim().parse().ok()
}

fn compare(a: &Key, b: &Key) -> Ordering {
    a.partial_cmp(b).unwrap_or(Ordering::Equal)
}

/// How books are grouped and sorted.
struct View<'a> {
    group_by: &'a str,
    /// The sort picked, then others for what is the same by that; and the same inside a group.
    sorts: Vec<(&'a str, bool)>,
    inside: Vec<(&'a str, bool)>,
}

impl<'a> View<'a> {
    /// As the View menu says.
    fn of(settings: &'a Settings) -> Self {
        let first = (settings.library_sort_by.as_str(), settings.library_sort_ascending);
        let sorts: Vec<_> = [first].into_iter().chain(SORTS.iter().map(|s| (s.0, s.2)).filter(|s| s.0 != first.0)).collect();
        Self { group_by: &settings.library_group_by, inside: sorts.clone(), sorts }
    }

    /// As a shelf says, which may be the same.
    fn on(settings: &'a Settings, shelf: &'a Definition) -> Self {
        let mut view = Self::of(settings);
        if shelf.use_global_grouping == Some(false) {
            view.group_by = shelf.group_by.as_deref().unwrap_or("group");
        }
        if shelf.use_global_sort == Some(false) {
            let s = &shelf.sort;
            view.sorts = vec![(&*s.by, s.ascending)];
            view.inside = view.sorts.clone();
            if s.then_by != "none" {
                view.sorts.push((&s.then_by, s.then_ascending));
                view.inside.insert(0, (&s.then_by, s.then_ascending));
            }
        }
        view
    }
}

fn compare_books(a: &Book, b: &Book, sorts: &[(&str, bool)]) -> Ordering {
    let by = |&(by, up): &(&str, bool)| {
        let mut order = compare(&key(a, by), &key(b, by));
        if by == "series" && order.is_eq() {
            order = place_in_series(a).unwrap_or(0.0).total_cmp(&place_in_series(b).unwrap_or(0.0));
        }
        if up { order } else { order.reverse() }
    };
    sorts.iter().map(by).find(|o| o.is_ne()).unwrap_or(Ordering::Equal)
}

fn group_key(label: &str, books: &[Arc<Book>], by: &str, group_by: &str) -> Key {
    let most = |of: &dyn Fn(&Book) -> f64| Key::Number(books.iter().map(|b| of(b)).fold(0.0, f64::max));
    match by {
        "title" => Key::Text(fold(title(label))),
        "author" if group_by == "author" => Key::Text(fold(&last_name_first(label))),
        "author" if group_by == "series" => books.first().map_or(Key::Text(String::new()), |b| key(b, "author")),
        "author" | "series" | "format" => Key::Text(fold(label)),
        "pages" => Key::Number(books.iter().filter_map(|b| pages(b)).sum()),
        "created" => most(&|b| b.created_at as f64),
        "published" => Key::Text(books.iter().map(|b| text(b, "published")).max().unwrap_or_default()),
        "progress" => most(&|b| b.fraction().unwrap_or(0.0)),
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
    let in_group = |a: &Arc<Book>, b: &Arc<Book>| match (group_by, place_in_series(a), place_in_series(b)) {
        ("series", Some(a), Some(b)) => a.total_cmp(&b),
        ("series", Some(_), None) => Ordering::Less,
        ("series", None, Some(_)) => Ordering::Greater,
        _ => compare_books(a, b, &view.inside),
    };
    if !group.is_empty() && group_by == "series" {
        single.sort_by(in_group);
        return single.into_iter().map(Item::Book).collect();
    }
    let mut items: Vec<Item> = single.into_iter().map(Item::Book).collect();
    for (name, (label, mut books)) in groups {
        books.sort_by(in_group);
        items.push(Item::Group { name, label, books });
    }
    let value = |item: &Item, by: &str| match item {
        Item::Book(b) => key(b, by),
        Item::Group { label, books, .. } => group_key(label, books, by, group_by),
    };
    items.sort_by(|a, b| {
        if let (Item::Book(a), Item::Book(b)) = (a, b) {
            return compare_books(a, b, sorts);
        }
        let by = |&(by, up): &(&str, bool)| {
            let order = compare(&value(a, by), &value(b, by));
            if up { order } else { order.reverse() }
        };
        // A series comes before the books that are alike in everything.
        let is_book = |i: &Item| matches!(i, Item::Book(_));
        sorts.iter().map(by).find(|o| o.is_ne()).unwrap_or(is_book(a).cmp(&is_book(b)))
    });
    items
}

/// A part of the library as it is shown: a shelf, or what was looked for.
pub struct Section {
    pub shelf: Definition,
    /// What stands above it. The default shelf has nothing there.
    pub heading: Option<String>,
    /// `carousel`, `grid` or `list`.
    pub layout: String,
    pub group_by: String,
    pub items: Vec<Item>,
}

/// What the library shows: every shelf that has books; or one, with the `group` that is open on
/// it; or all that `query` finds.
pub fn sections<'a>(books: impl Iterator<Item = &'a Book>, settings: &Settings, query: &str, open: Option<(&str, &str)>) -> Vec<Section> {
    let shelves = bookshelves::shelves(settings);
    let mode = &settings.library_view_mode;
    let mut books: Vec<_> = books.map(|b| Arc::new(b.clone())).collect();
    // What is the same by every sort: the one read last comes first.
    books.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.hash.cmp(&b.hash)));
    if !query.trim().is_empty() {
        let found = finder(query);
        books.retain(|b| found(b));
        let shelf = shelves.into_iter().map(|s| s.definition).find(|d| d.id == bookshelves::DEFAULT).expect("a default shelf");
        let view = View { group_by: "none", ..View::of(settings) };
        let section = Section { shelf, heading: Some("Search results".into()), layout: mode.clone(), group_by: "none".into(), items: arrange(books, &view, "") };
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
            section(s, d, Found { matching: books.len(), books: books.clone() }, settings, group)
        };
        return of.map(whole).filter(|s| !s.items.is_empty()).into_iter().collect();
    }
    let found = bookshelves::share(&books, &definitions);
    let shown = shelves.iter().zip(definitions).zip(found).filter(|((_, d), _)| d.enabled && open.is_none_or(|o| o.0 == d.id));
    shown.map(|((s, d), found)| section(s, d, found, settings, open.map_or("", |o| o.1))).filter(|s| !s.items.is_empty()).collect()
}

fn section(shelf: &Shelf, definition: Definition, found: Found, settings: &Settings, group: &str) -> Section {
    let view = View::on(settings, &definition);
    let mut items = arrange(found.books, &view, group);
    if shelf.by_hand {
        shelf.arrange_by_hand(&mut items, view.group_by, group);
    }
    let layout = if definition.layout == "carousel" { &definition.layout } else { &settings.library_view_mode };
    Section {
        heading: (definition.id != bookshelves::DEFAULT).then(|| definition.title().to_owned()),
        layout: layout.clone(), group_by: view.group_by.to_owned(), items, shelf: definition,
    }
}

/// How one shelf looks with these settings, whether it is on or not: what is on it, how many
/// books that is, and how many match.
pub fn preview<'a>(books: impl Iterator<Item = &'a Book>, settings: &Settings, of: &Definition) -> (Section, usize, usize) {
    let mut books: Vec<_> = books.map(|b| Arc::new(b.clone())).collect();
    books.sort_by(|a, b| b.updated_at.cmp(&a.updated_at).then_with(|| a.hash.cmp(&b.hash)));
    let shelves = bookshelves::shelves(settings);
    let at = shelves.iter().position(|s| s.definition.id == of.id).unwrap_or(0);
    let mut definitions: Vec<_> = shelves.iter().map(|s| s.definition.clone()).collect();
    definitions[at] = of.clone();
    definitions[at].enabled = true;
    let found = bookshelves::share(&books, &definitions).swap_remove(at);
    let (count, matching) = (found.books.len(), found.matching);
    (section(&shelves[at], definitions.swap_remove(at), found, settings, ""), count, matching)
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
mod tests {
    use super::*;
    use serde_json::json;

    fn book(title: &str, author: &str, group: &str, updated_at: u64) -> Book {
        let group_name = (!group.is_empty()).then(|| group.to_owned());
        Book { hash: title.into(), title: title.into(), author: author.into(), group_name, updated_at, format: "EPUB".into(), ..Default::default() }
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
            names(&arrange(books, &View::of(s), group)).into_iter().map(String::from).collect::<Vec<_>>()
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
}
