//! The shelves the library is made of, Readest's own and the reader's: which books each has, how
//! it shows them, and in what order they stand (Readest's services/bookshelves). They are kept
//! as shared rows, so that every device has the same.

use crate::{
    library::{Book, Settings, group_id, now},
    replica::{Replicas, Row, SHELF, read_stamp},
    shelf::{Item, Section, authors, pages},
};
use jiff::{Span, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{collections::{BTreeSet, HashMap, HashSet}, sync::Arc};
use unicode_normalization::UnicodeNormalization;

/// Readest's own shelves, where they stand unless moved, and their names.
pub const BUILT_IN: [(&str, f64, &str); 5] = [
    ("recent", 0., "Recently read"),
    ("audiobooks", 256., "Audiobooks"),
    ("podcasts", 512., "Podcasts"),
    ("default", 1024., "Default"),
    ("finished", 2048., "Finished books"),
];
pub const DEFAULT: &str = "default";

/// Conditions, all of which must hold, or any. What a newer Readest adds to one is kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Filters {
    r#type: String,
    /// `all` or `any`.
    pub r#match: String,
    pub children: Vec<Node>,
    #[serde(flatten)]
    rest: Map<String, Value>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Node {
    Group(Filters),
    Rule(Rule),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    r#type: String,
    pub field: String,
    /// `text`, `collection`, `number`, `date` or `boolean`.
    pub kind: String,
    pub operator: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    /// `days`, `months` or `years`, for `withinLast`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unit: Option<String>,
    #[serde(flatten)]
    rest: Map<String, Value>,
}

impl Filters {
    pub fn new(r#match: &str) -> Self {
        Self { r#type: "group".into(), r#match: r#match.into(), children: Vec::new(), rest: Map::new() }
    }
}

impl Rule {
    /// The first question that can be asked of a field.
    pub fn new(field: &Field) -> Self {
        let value = match (field.kind, field.choices.first()) {
            ("boolean", _) => json!(true),
            (_, Some(first)) => json!(first.0),
            _ => json!(""),
        };
        Self {
            r#type: "rule".into(), field: field.id.into(), kind: field.kind.into(), operator: operators(field.id, field.kind)[0].into(),
            value: (!matches!(field.kind, "number" | "date")).then_some(value), unit: None, rest: Map::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sort {
    pub by: String,
    pub ascending: bool,
    pub then_by: String,
    pub then_ascending: bool,
    #[serde(flatten)]
    rest: Map<String, Value>,
}

impl Sort {
    pub fn new(by: &str, ascending: bool) -> Self {
        Self { by: by.into(), ascending, then_by: "none".into(), then_ascending: true, rest: Map::new() }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Definition {
    pub id: String,
    /// Empty for one of Readest's own that wasn't renamed.
    pub name: String,
    pub enabled: bool,
    /// `carousel`, or `grid` or `list`, which stand for what the View menu says.
    pub layout: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hide_covers: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_fit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub skeuomorphic_covers: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub show_page_count: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plain_placeholder_covers: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover_only: Option<bool>,
    pub filters: Filters,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub use_global_grouping: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group_by: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub use_global_sort: Option<bool>,
    pub sort: Sort,
    /// Its books are on no other shelf.
    pub exclusive: bool,
    pub include_exclusive_books: bool,
    #[serde(flatten)]
    rest: Map<String, Value>,
}

impl Definition {
    pub fn new(id: &str, name: &str) -> Self {
        let sort = Sort::new("updated", false);
        Self {
            id: id.into(), name: name.into(), enabled: true, layout: "carousel".into(), hide_covers: Some(false), cover_fit: Some("crop".into()),
            skeuomorphic_covers: Some(false), show_page_count: None, plain_placeholder_covers: None, cover_only: None, filters: Filters::new("all"),
            use_global_grouping: Some(true), group_by: Some("group".into()), use_global_sort: Some(true), sort, exclusive: false,
            include_exclusive_books: false, rest: Map::new(),
        }
    }

    pub fn title(&self) -> &str {
        if !self.name.is_empty() {
            return &self.name;
        }
        BUILT_IN.iter().find(|b| b.0 == self.id).map_or("Default", |b| b.2)
    }

    pub fn is_built_in(&self) -> bool {
        is_built_in(&self.id)
    }

    /// Why it can't be saved, in Readest's words. Its server takes no shelf that breaks these rules.
    pub fn problem(&self) -> Option<&'static str> {
        const COMPLETE: &str = "Complete every filter condition.";
        fn is_whole(filters: &Filters, depth: usize) -> bool {
            let fine = |node: &Node| match node {
                Node::Group(g) => depth < 6 && !g.children.is_empty() && is_whole(g, depth + 1),
                Node::Rule(r) => r.is_whole(),
            };
            ["all", "any"].contains(&&*filters.r#match) && filters.children.len() <= 50 && filters.children.iter().all(fine)
        }
        let known = |by: &str| SORT_LABELS.iter().any(|s| s.0 == by && by != "custom");
        if !is_built_in(&self.id) && self.name.trim().is_empty() || self.name.chars().count() > 120 {
            Some("Enter a bookshelf name.")
        } else if !is_whole(&self.filters, 0) {
            Some(COMPLETE)
        } else if self.exclusive && (self.filters.children.is_empty() || self.include_exclusive_books) {
            Some("Exclusive shelves need a complete filter and cannot include other exclusive shelves.")
        } else if json!(self).to_string().len() > 60_000 {
            Some("This bookshelf has too many or too long filter conditions.")
        } else if !["carousel", "grid", "list"].contains(&&*self.layout)
            || !known(&self.sort.by)
            || !(self.sort.then_by == "none" || known(&self.sort.then_by))
            || self.group_by.as_ref().is_some_and(|by| !GROUP_LABELS.iter().any(|g| g.0 == by))
        {
            Some("Failed to save bookshelves.")
        } else {
            None
        }
    }
}

fn is_built_in(id: &str) -> bool {
    BUILT_IN.iter().any(|b| b.0 == id)
}

/// What books are grouped by, in Readest's order.
pub const GROUP_LABELS: [(&str, &str); 7] = [
    ("author", "Authors"), ("none", "Books"), ("group", "Groups"), ("series", "Series"), ("tag", "Tags"), ("subject", "Subjects"), ("status", "Status"),
];

pub const SORT_LABELS: [(&str, &str); 12] = [
    ("custom", "Custom"), ("title", "Title"), ("author", "Author"), ("updated", "Date Read"), ("created", "Date Added"), ("series", "Series"),
    ("size", "Size"), ("format", "Format"), ("pages", "Pages"), ("published", "Date Published"), ("progress", "Progress Read"),
    ("timeRemaining", "Time Remaining"),
];

/// Something of a book that can be asked for.
pub struct Field {
    pub id: &'static str,
    pub label: &'static str,
    pub kind: &'static str,
    pub choices: &'static [(&'static str, &'static str)],
}

const fn field(id: &'static str, label: &'static str, kind: &'static str) -> Field {
    Field { id, label, kind, choices: &[] }
}

pub const FIELDS: [Field; 29] = [
    field("title", "Title", "text"),
    field("author", "Author", "text"),
    field("subtitle", "Subtitle", "text"),
    field("publisher", "Publisher", "text"),
    field("editor", "Editor", "text"),
    field("description", "Description", "text"),
    field("isbn", "ISBN", "text"),
    field("group", "Group", "text"),
    field("tags", "Tags", "collection"),
    field("subjects", "Subjects", "collection"),
    field("series", "Series", "text"),
    field("seriesIndex", "Series index", "number"),
    field("seriesTotal", "Books in series", "number"),
    field("language", "Language", "collection"),
    field("format", "Format", "text"),
    Field {
        choices: &[("unread", "Unread"), ("reading", "Reading"), ("finished", "Finished"), ("abandoned", "On hold")],
        ..field("status", "Reading status", "text")
    },
    field("progress", "Reading progress (%)", "number"),
    field("currentlyReading", "Currently reading", "boolean"),
    field("pages", "Pages", "number"),
    field("created", "Date Added", "date"),
    field("updated", "Date Read", "date"),
    field("published", "Publication date", "date"),
    field("narration", "Recorded narration", "boolean"),
    field("audio", "Audiobook", "boolean"),
    Field { choices: &[("ebook", "Ebook"), ("audiobook", "Audiobook"), ("podcast", "Podcast")], ..field("mediaType", "Media type", "text") },
    Field {
        choices: &[("local", "On this device"), ("cloud", "In Readest Cloud"), ("streaming", "Streaming"), ("unavailable", "Unavailable")],
        ..field("availability", "Availability", "text")
    },
    field("downloaded", "Downloaded", "boolean"),
    field("uploaded", "In Readest Cloud", "boolean"),
    Field {
        choices: &[("localOnly", "Local only"), ("downloaded", "Downloaded"), ("cloudOnly", "Cloud only")],
        ..field("downloadStatus", "Download status", "text")
    },
];

/// Fields of Readest's that this app knows nothing of a book for.
const UNKNOWN_HERE: [(&str, &str); 2] = [("duration", "number"), ("episodes", "number")];

pub fn field_of(id: &str) -> Option<&'static Field> {
    FIELDS.iter().find(|f| f.id == id)
}

pub const OPERATOR_LABELS: [(&str, &str); 12] = [
    ("contains", "Contains"), ("notContains", "Does not contain"), ("equals", "Is"), ("notEquals", "Is not"), ("startsWith", "Starts with"),
    ("gt", "Greater than / after"), ("gte", "At least / on or after"), ("lt", "Less than / before"), ("lte", "At most / on or before"),
    ("withinLast", "Within the last"), ("set", "Is set"), ("unset", "Is not set"),
];

/// What can be asked of a field.
pub fn operators(id: &str, kind: &str) -> &'static [&'static str] {
    match kind {
        _ if field_of(id).is_some_and(|f| !f.choices.is_empty()) => &["equals", "notEquals", "set", "unset"],
        "collection" => &["contains", "notContains", "set", "unset"],
        "number" => &["equals", "notEquals", "gt", "gte", "lt", "lte", "set", "unset"],
        "date" => &["equals", "notEquals", "gt", "gte", "lt", "lte", "withinLast", "set", "unset"],
        "boolean" => &["equals", "set", "unset"],
        _ => &["contains", "notContains", "equals", "notEquals", "startsWith", "set", "unset"],
    }
}

impl Rule {
    fn is_whole(&self) -> bool {
        let known = match self.field.strip_prefix("calibre:") {
            Some(column) => !column.is_empty(),
            None => field_of(&self.field).map(|f| f.kind).or(UNKNOWN_HERE.iter().find(|u| u.0 == self.field).map(|u| u.1)) == Some(&*self.kind),
        };
        let value = self.value.as_ref();
        known && operators(&self.field, &self.kind).contains(&&*self.operator) && match (&*self.operator, &*self.kind) {
            ("withinLast", _) => {
                ["days", "months", "years"].contains(&self.unit.as_deref().unwrap_or_default())
                    && value.and_then(Value::as_f64).is_some_and(|n| n > 0. && n.fract() == 0. && n < 9e15)
            }
            _ if self.unit.is_some() => false,
            ("set" | "unset", _) => true,
            (_, "number") => value.is_some_and(Value::is_number),
            (_, "boolean") => value.is_some_and(Value::is_boolean),
            (_, "date") => value.and_then(Value::as_str).is_some_and(|d| d.len() == 10 && d.parse::<Date>().is_ok()),
            _ => value.and_then(Value::as_str).is_some_and(|t| !t.trim().is_empty() && t.len() <= 4000),
        }
    }
}

/// What a book has in a field.
#[derive(Debug, PartialEq)]
enum Has {
    Nothing,
    Text(String),
    List(Vec<String>),
    Number(f64),
    Day(Date),
    Is(bool),
}

fn text_list(value: &Value) -> Vec<String> {
    match value {
        Value::Array(all) => all.iter().flat_map(text_list).collect(),
        Value::String(one) => vec![one.clone()],
        Value::Object(o) => o.get("name").map(text_list).unwrap_or_default(),
        _ => Vec::new(),
    }
}

pub fn subjects(book: &Book) -> Vec<String> {
    book.meta("subject").map(text_list).unwrap_or_default()
}

fn day(millis: u64) -> Has {
    let at = jiff::Timestamp::from_millisecond(millis as i64).ok();
    at.map_or(Has::Nothing, |at| Has::Day(at.to_zoned(TimeZone::UTC).date()))
}

/// "1984", "1984-06" or a date, with or without a time.
// ponytail: not "June 8, 1984", which a browser reads too.
fn read_day(text: &str) -> Option<Date> {
    let date = text.trim().get(..10).unwrap_or(text.trim());
    [date.to_owned(), format!("{date}-01"), format!("{date}-01-01")].iter().find_map(|d| d.parse().ok())
}

const STREAMED: [&str; 3] = ["ABS", "OPDSAUDIO", "BOOKORBIT"];

/// A shelf book is being read when it was begun, and is not finished, on hold or marked unread.
fn is_being_read(book: &Book) -> bool {
    book.progress.is_some() && !["unread", "finished", "abandoned"].contains(&book.reading_status.as_deref().unwrap_or_default())
}

/// Where grouping by status puts a book.
pub fn status(book: &Book) -> (&str, &str) {
    let status = if is_being_read(book) { "reading" } else { book.reading_status.as_deref().filter(|s| !s.is_empty()).unwrap_or("unread") };
    let label = field_of("status").and_then(|f| f.choices.iter().find(|c| c.0 == status));
    (status, label.map_or(status, |l| l.1))
}

fn read(book: &Book, field: &str, kind: &str) -> Has {
    let text = |t: Option<&str>| t.filter(|t| !t.is_empty()).map_or(Has::Nothing, |t| Has::Text(t.to_owned()));
    let list = |all: Vec<String>| if all.is_empty() { Has::Nothing } else { Has::List(all) };
    let number = |n: Option<f64>| n.map_or(Has::Nothing, Has::Number);
    let one = |key: &str| text_list(book.meta(key).unwrap_or(&Value::Null)).into_iter().next();
    let as_number = |key: &str| book.meta(key).and_then(|v| v.as_f64().or_else(|| v.as_str()?.trim().parse().ok()));
    let streamed = STREAMED.contains(&&*book.format);
    let audio = streamed || book.format == "M4B";
    let media = book.meta("absMediaType").and_then(Value::as_str);
    let (here, there) = (book.downloaded_at.is_some(), book.uploaded_at.is_some());
    match field {
        "title" => text(Some(&book.title)),
        "author" => text(Some(&book.author)),
        "subtitle" | "publisher" | "editor" | "description" | "isbn" => text(one(field).as_deref()),
        "group" => text(book.group_name.as_deref()),
        "tags" => list(book.tags.clone().unwrap_or_default()),
        "subjects" => list(subjects(book)),
        "series" => text(book.series().map(|s| s.0).as_deref()),
        "seriesIndex" => number(book.series().and_then(|s| s.1?.trim().parse().ok())),
        "seriesTotal" => number(as_number(field)),
        "language" => list(book.meta(field).map(text_list).unwrap_or_default()),
        "format" => text(Some(&book.format)),
        "status" => text(book.reading_status.as_deref().filter(|s| !s.is_empty()).or(Some(if book.progress.is_some() { "reading" } else { "unread" }))),
        "progress" => number(book.progress.filter(|p| p.1 > 0.).map(|p| p.0 / p.1 * 100.)),
        "currentlyReading" => Has::Is(is_being_read(book)),
        "pages" => number(pages(book)),
        "created" => day(book.created_at),
        "updated" => day(book.updated_at),
        "published" => one(field).and_then(|d| read_day(&d)).map_or(Has::Nothing, Has::Day),
        "narration" => Has::Is(false),
        "audio" => Has::Is(audio && media.is_none()),
        "mediaType" => text(media.or(Some(if audio { "audiobook" } else { "ebook" }))),
        "availability" => text(Some(if here { "local" } else if streamed { "streaming" } else if there { "cloud" } else { "unavailable" })),
        "downloaded" => Has::Is(here),
        "uploaded" => Has::Is(there),
        "downloadStatus" => text(match (here, there) {
            (true, false) => Some("localOnly"),
            (true, true) => Some("downloaded"),
            (false, true) => Some("cloudOnly"),
            _ => None,
        }),
        _ => {
            // A column of Calibre's, of the kind it had when it was asked for.
            let columns = book.meta("calibreColumns").and_then(Value::as_array).map_or(&[][..], |c| c);
            let label = field.strip_prefix("calibre:").unwrap_or_default();
            let value = columns.iter().find(|c| !label.is_empty() && c["label"] == *label).map_or(&Value::Null, |c| &c["value"]);
            match (kind, value) {
                ("collection", v) => list(text_list(v)),
                ("number", v) => number(v.as_f64()),
                ("boolean", Value::Bool(on)) => Has::Is(*on),
                ("date", v) => v.as_str().and_then(read_day).map_or(Has::Nothing, Has::Day),
                (_, v) => text(v.as_str()),
            }
        }
    }
}

fn folded(text: &str) -> String {
    if text.is_ascii() {
        return text.to_ascii_lowercase();
    }
    text.nfkc().flat_map(char::to_lowercase).collect()
}

impl Rule {
    fn holds(&self, book: &Book, today: Date) -> bool {
        let has = read(book, &self.field, &self.kind);
        let value = self.value.as_ref().unwrap_or(&Value::Null);
        let want = folded(value.as_str().unwrap_or_default());
        let equal = || match &has {
            Has::Text(t) => folded(t) == want,
            Has::Number(n) => value.as_f64() == Some(*n),
            Has::Is(is) => value.as_bool() == Some(*is),
            Has::Day(d) => want.parse().ok() == Some(*d),
            _ => false,
        };
        let contains = || match &has {
            Has::List(all) => all.iter().any(|t| folded(t) == want),
            Has::Text(t) => folded(t).contains(&want),
            _ => false,
        };
        let order = || match &has {
            Has::Number(n) => n.partial_cmp(&value.as_f64()?),
            Has::Day(d) => Some(d.cmp(&want.parse().ok()?)),
            _ => None,
        };
        match &*self.operator {
            "set" => has != Has::Nothing,
            "unset" => has == Has::Nothing,
            // A book without tags doesn't have the tag asked for.
            "equals" => equal(),
            "notEquals" => !equal(),
            "contains" => contains(),
            "notContains" => !contains(),
            "startsWith" => matches!(&has, Has::Text(t) if folded(t).starts_with(&want)),
            "gt" => order().is_some_and(|o| o.is_gt()),
            "gte" => order().is_some_and(|o| o.is_ge()),
            "lt" => order().is_some_and(|o| o.is_lt()),
            "lte" => order().is_some_and(|o| o.is_le()),
            "withinLast" => {
                let n = value.as_i64().or(value.as_f64().map(|n| n as i64)).unwrap_or(0);
                let span = match self.unit.as_deref() {
                    Some("years") => Span::new().try_years(n),
                    Some("months") => Span::new().try_months(n),
                    _ => Span::new().try_days(n),
                };
                // Longer than there are dates: every day that was.
                let from = span.and_then(|span| today.checked_sub(span)).unwrap_or(Date::MIN);
                matches!(has, Has::Day(d) if (from..=today).contains(&d))
            }
            _ => false,
        }
    }
}

impl Filters {
    fn hold(&self, book: &Book, today: Date) -> bool {
        let holds = |node: &Node| match node {
            Node::Group(g) => g.hold(book, today),
            Node::Rule(r) => r.holds(book, today),
        };
        self.children.is_empty() || if self.r#match == "all" { self.children.iter().all(holds) } else { self.children.iter().any(holds) }
    }
}

type Orders = HashMap<String, (Vec<String>, u64)>;

/// A shelf as it stands: its definition, and the order its books were put in by hand.
#[derive(Clone, Debug, PartialEq)]
pub struct Shelf {
    pub definition: Definition,
    /// By what is shown (`group:`, or `group:Fiction` in a folder): the items, and when that was.
    orders: Orders,
    /// Whether it is in that order.
    pub by_hand: bool,
}

fn with_rule(mut shelf: Definition, field: &str, operator_value: Value) -> Definition {
    let rule = Rule { value: Some(operator_value), operator: "equals".into(), ..Rule::new(field_of(field).expect("one of the fields")) };
    shelf.filters.children.push(Node::Rule(rule));
    shelf
}

/// Readest's shelves as they come.
pub fn defaults(settings: &Settings) -> [Definition; 5] {
    let fit = Some(settings.library_cover_fit.clone());
    let new = |id: &str| Definition::new(id, "");
    [
        with_rule(
            Definition { cover_fit: fit.clone(), include_exclusive_books: true, use_global_grouping: Some(false), group_by: Some("none".into()), enabled: false, ..new("recent") },
            "currentlyReading",
            json!(true),
        ),
        with_rule(Definition { exclusive: true, ..new("audiobooks") }, "audio", json!(true)),
        with_rule(Definition { exclusive: true, ..new("podcasts") }, "mediaType", json!("podcast")),
        Definition { cover_fit: fit.clone(), layout: if settings.library_view_mode == "list" { "list" } else { "grid" }.into(), ..new(DEFAULT) },
        with_rule(Definition { cover_fit: fit, exclusive: true, enabled: false, ..new("finished") }, "status", json!("finished")),
    ]
}

/// The id of the row for something about a shelf, the same on every device.
fn row_id(about: Value) -> String {
    uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, about.to_string().as_bytes()).to_string()
}

fn position(replicas: &Replicas, id: &str) -> f64 {
    let moved = replicas.rows.get(id).and_then(|r| r.get("position")?.as_f64());
    moved.or(BUILT_IN.iter().find(|b| b.0 == id).map(|b| b.1)).unwrap_or(1024.)
}

fn definition(row: &Row) -> Option<Definition> {
    Definition::deserialize(row.get("definition")?).ok().filter(|d| d.id == row.replica_id && d.problem().is_none())
}

/// The orders made by hand, by shelf and then by what is shown. An order is in parts, which count
/// only when all of them are here.
fn orders(replicas: &Replicas) -> HashMap<String, Orders> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Part { shelf_id: String, scope: String, chunk: usize, chunks: usize, ids: Vec<String>, ordered_at: Option<u64> }
    let mut whole: HashMap<(String, String), Vec<(&str, Part)>> = HashMap::new();
    for row in replicas.rows.values().filter(|r| r.kind == SHELF && r.deleted_at_ts.is_none()) {
        let (Some(part), Some(stamp)) = (row.get("itemOrder").and_then(|v| Part::deserialize(v).ok()), row.stamp("itemOrder")) else { continue };
        if row.replica_id == row_id(json!(["item-order", part.shelf_id, part.scope, part.chunk])) {
            whole.entry((part.shelf_id.clone(), part.scope.clone())).or_default().push((stamp, part));
        }
    }
    let mut out: HashMap<_, HashMap<_, _>> = HashMap::new();
    for ((shelf, scope), mut parts) in whole {
        parts.sort_by(|a, b| b.0.cmp(a.0).then(a.1.chunk.cmp(&b.1.chunk)));
        let newest = parts.chunk_by(|a, b| a.0 == b.0).find(|p| p.len() == p[0].1.chunks);
        if let Some(parts) = newest {
            let at = parts[0].1.ordered_at.or(read_stamp(parts[0].0).map(|s| s.0)).unwrap_or(0);
            out.entry(shelf).or_default().insert(scope, (parts.iter().flat_map(|p| p.1.ids.clone()).collect(), at));
        }
    }
    out
}

/// All the shelves, in their order.
pub fn shelves(settings: &Settings) -> Vec<Shelf> {
    let replicas = &settings.replicas;
    let mut all: Vec<Definition> = defaults(settings).into();
    for row in replicas.rows.values().filter(|r| r.kind == SHELF) {
        if row.deleted_at_ts.is_some() && !is_built_in(&row.replica_id) {
            continue;
        }
        if let Some(mut d) = definition(row) {
            d.cover_fit.get_or_insert_with(|| settings.library_cover_fit.clone());
            all.retain(|s| s.id != d.id);
            all.push(d);
        }
    }
    all.sort_by(|a, b| position(replicas, &a.id).total_cmp(&position(replicas, &b.id)).then_with(|| a.id.cmp(&b.id)));
    let mut orders = orders(replicas);
    let by_hand = |d: &Definition| {
        let mode = replicas.rows.get(&row_id(json!(["item-order-mode", d.id]))).filter(|r| r.deleted_at_ts.is_none()).and_then(|r| r.get("itemOrderMode"));
        let of = replicas.rows.get(&d.id).and_then(|r| r.stamp("definition"));
        // Set aside by a later change to how the shelf is sorted.
        mode.is_some_and(|m| m["active"] == true && m["definitionStamp"].as_str() == of) && d.use_global_sort == Some(false)
    };
    all.into_iter().map(|d| Shelf { by_hand: by_hand(&d), orders: orders.remove(&d.id).unwrap_or_default(), definition: d }).collect()
}

/// Saves a shelf that has no `problem`: a new one, or one changed.
pub fn save(replicas: &mut Replicas, definition: &Definition, by_hand: bool) {
    let at = replicas.write(SHELF, &definition.id, [("definition", json!(definition))], false);
    let mode = row_id(json!(["item-order-mode", definition.id]));
    if by_hand || replicas.rows.get(&mode).and_then(|r| r.get("itemOrderMode")).is_some_and(|m| m["active"] == true) {
        // The order by hand goes with the definition as it was; it has to be told of the new one.
        let value = json!({ "shelfId": definition.id, "active": by_hand, "definitionStamp": at });
        replicas.write(SHELF, &mode, [("itemOrderMode", value)], false);
    }
}

/// A new shelf, after "Recently read".
pub fn add(settings: &mut Settings) -> String {
    let all = shelves(settings);
    let name = (1..).map(|n| format!("New bookshelf {n}")).find(|n| all.iter().all(|s| s.definition.name != *n)).unwrap_or_default();
    let id = uuid::Uuid::new_v4().to_string();
    save(&mut settings.replicas, &Definition::new(&id, &name), false);
    let after = all.iter().position(|s| s.definition.id == "recent").map_or(0, |i| i + 1);
    put(settings, &id, after);
    id
}

pub fn delete(replicas: &mut Replicas, id: &str) {
    if !is_built_in(id) {
        replicas.write(SHELF, id, [], true);
    }
}

/// Moves a shelf to be the `at`th.
pub fn put(settings: &mut Settings, id: &str, at: usize) {
    let others: Vec<String> = shelves(settings).into_iter().map(|s| s.definition.id).filter(|s| s != id).collect();
    let place = |s: &String| position(&settings.replicas, s);
    let before = at.checked_sub(1).and_then(|i| others.get(i)).map(place);
    let after = others.get(at).map(place);
    let crowded = |lo: f64, hi: f64| { let mid = (lo + hi) / 2.; mid == lo || mid == hi };
    let mut moves = Vec::new();
    match (before, after) {
        (Some(lo), Some(hi)) if crowded(lo, hi) => {
            // No number fits between: those that stand on one spot move apart.
            let (tied, rest): (Vec<_>, Vec<_>) = others[at..].iter().partition(|s| crowded(lo, place(s)));
            let step = (rest.first().map_or(lo + 1024., |s| place(s)) - lo) / (tied.len() + 2) as f64;
            moves.extend(tied.into_iter().enumerate().map(|(i, s)| (s.clone(), lo + step * (i + 2) as f64)));
            moves.push((id.to_owned(), lo + step));
        }
        (Some(lo), Some(hi)) => moves.push((id.to_owned(), (lo + hi) / 2.)),
        (Some(lo), None) => moves.push((id.to_owned(), lo + 1024.)),
        (None, hi) => moves.push((id.to_owned(), hi.unwrap_or(0.) - 1024.)),
    }
    for (id, position) in moves {
        settings.replicas.write(SHELF, &id, [("position", json!(position))], false);
    }
}

/// A shelf's books: all that match, and those on it, which leaves out what an exclusive shelf has.
pub struct Found {
    pub books: Vec<Arc<Book>>,
    pub matching: usize,
}

/// Shares the books out. What is found is by shelf, in the order given; nothing for one that is off.
pub fn share(books: &[Arc<Book>], shelves: &[Definition]) -> Vec<Found> {
    let today = jiff::Timestamp::from_millisecond(now() as i64).unwrap_or_default().to_zoned(TimeZone::UTC).date();
    let matches: Vec<Vec<Arc<Book>>> = shelves.iter()
        .map(|d| if !d.enabled || d.problem().is_some() { Vec::new() } else { books.iter().filter(|b| d.filters.hold(b, today)).cloned().collect() })
        .collect();
    let mut owners: HashMap<&str, usize> = HashMap::new();
    for (i, d) in shelves.iter().enumerate().filter(|(_, d)| d.enabled && d.exclusive) {
        for book in &matches[i] {
            // A finished book is on that shelf, whichever comes first.
            let owner = owners.entry(&book.hash).or_insert(i);
            if d.id == "finished" {
                *owner = i;
            }
        }
    }
    shelves.iter().zip(&matches).enumerate().map(|(i, (d, all))| {
        let here = |b: &&Arc<Book>| match owners.get(&*b.hash) {
            Some(owner) => d.exclusive && *owner == i || d.include_exclusive_books,
            None => true,
        };
        Found { books: all.iter().filter(here).cloned().collect(), matching: all.len() }
    }).collect()
}

/// What an order made by hand is of: a shelf as it is grouped, or a group on it.
fn scope(group_by: &str, group: &str) -> String {
    let group = if group_by == "group" || group.is_empty() { group.to_owned() } else { group_id(&format!("{group_by}:{group}")) };
    format!("{group_by}:{group}")
}

/// Items as they stand, among those of an order that aren't here.
fn merged(items: &[Item], group_by: &str, order: &[String]) -> Vec<String> {
    let here: Vec<String> = items.iter().map(|i| item_id(i, group_by)).collect();
    let (known, mut once, mut next) = (here.iter().collect::<HashSet<_>>(), HashSet::new(), here.iter());
    let kept: Vec<&String> = order.iter().map(|id| if known.contains(id) { next.next().unwrap_or(id) } else { id }).collect();
    kept.into_iter().chain(next).filter(|id| once.insert(*id)).cloned().collect()
}

/// Keeps an order made by hand, in parts that a row has room for.
fn write_order(replicas: &mut Replicas, shelf: &str, scope: &str, order: &[String], at: Option<u64>) {
    let stamp = replicas.stamp();
    let at = at.or(read_stamp(&stamp).map(|s| s.0)).unwrap_or(0);
    let parts: Vec<&[String]> = if order.is_empty() { vec![order] } else { order.chunks(256).collect() };
    for (i, ids) in parts.iter().enumerate() {
        let value = json!({ "shelfId": shelf, "scope": scope, "chunk": i, "chunks": parts.len(), "ids": ids, "orderedAt": at });
        replicas.write_at(&stamp, SHELF, &row_id(json!(["item-order", shelf, scope, i])), [("itemOrder", value)], false);
    }
}

/// Puts an item of a shelf before or after another; the ids are `item_id`'s. The shelf has an order of its own then.
pub fn reorder(settings: &mut Settings, section: &Section, group: &str, item: &str, beside: &str, after: bool) {
    let Some(shelf) = shelves(settings).into_iter().find(|s| s.definition.id == section.shelf.id) else { return };
    let scope = scope(&section.group_by, group);
    let mut order = merged(&section.items, &section.group_by, shelf.orders.get(&scope).map_or(&[], |o| &o.0));
    if item != beside && order.iter().any(|i| i == item) {
        order.retain(|i| i != item);
        let Some(at) = order.iter().position(|i| i == beside) else { return };
        order.insert(at + usize::from(after), item.to_owned());
    }
    begin_order(settings, shelf.definition, shelf.by_hand);
    write_order(&mut settings.replicas, &section.shelf.id, &scope, &order, Some(now()));
}

fn begin_order(settings: &mut Settings, mut definition: Definition, by_hand: bool) {
    if !by_hand {
        (definition.use_global_sort, definition.sort) = (Some(false), Sort::new("updated", false));
        save(&mut settings.replicas, &definition, true);
    }
}

/// The folder for a book and the one it is dropped on: a new one in the folder they are in.
pub fn untitled(folders: &[String], parent: &str) -> String {
    let base = if parent.is_empty() { "Untitled Group".to_owned() } else { format!("{parent}/Untitled Group") };
    (1..).map(|n| format!("{base} {n}")).find(|n| !folders.contains(n)).unwrap_or(base)
}

/// The folder a book went to has the place of what it was dropped on.
pub fn reorder_grouped(settings: &mut Settings, section: &Section, group: &str, item: &str, onto: &str, folder: &str) {
    let Some(shelf) = shelves(settings).into_iter().find(|s| s.definition.id == section.shelf.id) else { return };
    let scope = scope(&section.group_by, group);
    let Some((order, at)) = shelf.orders.get(&scope) else { return };
    let folder = format!("g:{}", group_id(folder));
    let mut order = merged(&section.items, &section.group_by, order);
    order.retain(|i| i != item);
    order.iter_mut().filter(|i| *i == onto).for_each(|i| *i = folder.clone());
    let at = *at;
    begin_order(settings, shelf.definition, shelf.by_hand);
    write_order(&mut settings.replicas, &section.shelf.id, &scope, &order, Some(at));
}

/// The folder a book or folder is in once it is out of the one it was in; its own new name, if it is a folder.
pub fn moved_up(item: &Item, folder: &str, folders: &[String]) -> Option<String> {
    let parent = folder.rsplit_once('/').map_or("", |p| p.0);
    let Item::Group { name, .. } = item else { return Some(parent.to_owned()).filter(|p| !p.is_empty()) };
    let leaf = name.strip_prefix(folder).unwrap_or(name).trim_start_matches('/');
    let base = if parent.is_empty() { leaf.to_owned() } else { format!("{parent}/{leaf}") };
    [base.clone()].into_iter().chain((2..).map(|n| format!("{base} ({n})"))).find(|n| !folders.contains(n))
}

/// What came out of a folder stands right after it. `above` is what the shelf shows of the folder that one is in.
pub fn reorder_moved_up(settings: &mut Settings, section: &Section, above: &[Item], folder: &str, item: &Item, to: Option<&str>, folders: &[String]) {
    let parent = folder.rsplit_once('/').map_or("", |p| p.0);
    let was = item_id(item, "group");
    let (is, renamed) = match item {
        Item::Group { name, .. } => (format!("g:{}", group_id(to.unwrap_or(name))), Some((name.as_str(), to.unwrap_or(name)))),
        Item::Book(_) => (was.clone(), None),
    };
    for shelf in shelves(settings) {
        let mut orders = shelf.orders.clone();
        if let Some((from, to)) = renamed {
            orders = renamed_orders(orders, from, to, folders);
        }
        if shelf.definition.id == section.shelf.id {
            if let Some((order, _)) = orders.get_mut(&scope("group", folder)) {
                *order = merged(&section.items, "group", order);
                order.retain(|i| *i != was && *i != is);
            }
            let (order, _) = orders.entry(scope("group", parent)).or_insert((Vec::new(), 0));
            *order = merged(above, "group", order);
            order.retain(|i| *i != is);
            let out_of = format!("g:{}", group_id(folder));
            let at = order.iter().position(|i| *i == out_of).map_or(order.len(), |i| i + 1);
            order.insert(at, is.clone());
        }
        write_changed(&mut settings.replicas, &shelf, &orders);
    }
}

/// `a/b/c`, once `a/b` has another name.
pub fn renamed(name: &str, from: &str, to: &str) -> Option<String> {
    name.strip_prefix(from).filter(|rest| rest.is_empty() || rest.starts_with('/')).map(|rest| format!("{to}{rest}"))
}

/// A folder that has another name is another one to every order, and so are those in it.
fn renamed_orders(orders: Orders, from: &str, to: &str, folders: &[String]) -> Orders {
    let ids: HashMap<String, String> = folders.iter().filter_map(|f| Some((format!("g:{}", group_id(f)), format!("g:{}", group_id(&renamed(f, from, to)?))))).collect();
    orders.into_iter().map(|(scope, (order, at))| {
        let Some(folder) = scope.strip_prefix("group:").map(str::to_owned) else { return (scope, (order, at)) };
        (renamed(&folder, from, to).map_or(scope, |f| format!("group:{f}")), (order.into_iter().map(|id| ids.get(&id).cloned().unwrap_or(id)).collect(), at))
    }).collect()
}

fn write_changed(replicas: &mut Replicas, shelf: &Shelf, orders: &Orders) {
    let all: BTreeSet<&String> = shelf.orders.keys().chain(orders.keys()).collect();
    for scope in all {
        let (old, new) = (shelf.orders.get(scope), orders.get(scope));
        if old.map(|o| &o.0) != new.map(|o| &o.0) {
            let at = new.or(old).map(|o| o.1).filter(|at| *at > 0);
            write_order(replicas, &shelf.definition.id, scope, new.map_or(&[], |o| &o.0), at);
        }
    }
}

/// Every order made by hand goes along with a folder's new name.
pub fn rename_in_orders(settings: &mut Settings, from: &str, to: &str, folders: &[String]) {
    for shelf in shelves(settings) {
        let orders = renamed_orders(shelf.orders.clone(), from, to, folders);
        write_changed(&mut settings.replicas, &shelf, &orders);
    }
}

/// An item's name in an order made by hand.
pub fn item_id(item: &Item, group_by: &str) -> String {
    match item {
        Item::Book(b) => format!("b:{}", b.hash),
        Item::Group { name, .. } if group_by == "group" => format!("g:{}", group_id(name)),
        Item::Group { name, .. } => format!("g:{}", group_id(&format!("{group_by}:{name}"))),
    }
}

impl Shelf {
    /// Puts items in the order made by hand. What was read since comes first, as in Readest.
    pub fn arrange_by_hand(&self, items: &mut [Item], group_by: &str, group: &str) {
        let (order, at) = self.orders.get(&scope(group_by, group)).cloned().unwrap_or((Vec::new(), u64::MAX));
        let rank: HashMap<&str, usize> = order.iter().enumerate().map(|(i, id)| (&**id, i)).collect();
        items.sort_by_cached_key(|item| {
            let read = match item {
                Item::Book(b) => b.updated_at,
                Item::Group { books, .. } => books.iter().map(|b| b.updated_at).max().unwrap_or(0),
            };
            if read > at { (0, u64::MAX - read) } else { (1, rank.get(&*item_id(item, group_by)).map_or(u64::MAX, |r| *r as u64)) }
        });
    }
}

/// What the books here have in a field that a person would pick from rather than type.
pub fn suggestions<'a>(books: impl Iterator<Item = &'a Book>, field: &str) -> Vec<String> {
    if !["author", "publisher", "editor", "group", "tags", "subjects", "series", "language", "format"].contains(&field) {
        return Vec::new();
    }
    let mut all: Vec<String> = books.flat_map(|b| match read(b, field, "") {
        Has::Text(t) if field == "author" => { let mut names = authors(b); names.push(t); names }
        Has::Text(t) => vec![t],
        Has::List(all) => all,
        _ => Vec::new(),
    }).collect();
    all.sort_by_cached_key(|t| (folded(t), t.clone()));
    all.dedup();
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shelf::tests::shared;
    use crate::shelf::{Pace, sections};

    fn book(title: &str, status: &str, progress: Option<(f64, f64)>, tags: &[&str], updated_at: u64) -> Book {
        Book {
            hash: title.into(), title: title.into(), format: "EPUB".into(), updated_at, progress, created_at: updated_at,
            reading_status: Some(status.to_owned()).filter(|s| !s.is_empty()), tags: Some(tags.iter().map(|t| t.to_string()).collect()), ..Default::default()
        }
    }

    fn show(all: &[Section]) -> Vec<String> {
        let name = |i: &Item| match i { Item::Book(b) => b.title.clone(), Item::Group { label, books, .. } => format!("{label}({})", books.len()) };
        all.iter().map(|s| format!("{}: {}", s.heading.as_deref().unwrap_or("-"), s.items.iter().map(name).collect::<Vec<_>>().join(" "))).collect()
    }

    fn rule(field: &str, operator: &str, value: Value) -> Node {
        Node::Rule(Rule { operator: operator.into(), value: Some(value), ..Rule::new(field_of(field).unwrap()) })
    }

    #[test]
    fn shelves_are_readests() {
        let books = [
            book("Dune", "", Some((3., 10.)), &["SciFi", "Loved"], now()),
            book("Emma", "finished", Some((10., 10.)), &["Loved"], now() - 1000),
            book("Solaris", "", None, &["scifi"], 1000),
        ];
        let mut s = Settings { library_group_by: "none".into(), ..Settings::default() };
        assert_eq!(show(&sections(shared(&books).iter(), &s, "", None, &Pace::new())), ["-: Dune Emma Solaris"]);
        let recent = Definition { enabled: true, ..defaults(&s)[0].clone() };
        save(&mut s.replicas, &recent, false);
        assert_eq!(show(&sections(shared(&books).iter(), &s, "", None, &Pace::new())), ["Recently read: Dune", "-: Dune Emma Solaris"]);

        // One of the reader's own, second; its books are nowhere else but on shelves that take them.
        let id = add(&mut s);
        let mut mine = shelves(&s)[1].definition.clone();
        assert_eq!((&*mine.id, &*mine.name), (&*id, "New bookshelf 1"));
        mine.name = "Space".into();
        mine.filters.children = vec![rule("tags", "contains", json!("SCIFI"))];
        mine.exclusive = true;
        save(&mut s.replicas, &mine, false);
        assert_eq!(show(&sections(shared(&books).iter(), &s, "", None, &Pace::new())), ["Recently read: Dune", "Space: Dune Solaris", "-: Emma"]);

        // Finished books go to the shelf of that name first of all.
        let finished = Definition { enabled: true, ..defaults(&s)[4].clone() };
        save(&mut s.replicas, &finished, false);
        mine.filters = Filters { children: vec![rule("tags", "contains", json!("loved"))], ..Filters::new("any") };
        save(&mut s.replicas, &mine, false);
        assert_eq!(show(&sections(shared(&books).iter(), &s, "", None, &Pace::new())), ["Recently read: Dune", "Space: Dune", "-: Solaris", "Finished books: Emma"]);

        // Its own sorting and grouping.
        (mine.exclusive, mine.use_global_grouping, mine.group_by) = (false, Some(false), Some("tag".into()));
        (mine.use_global_sort, mine.sort.by, mine.sort.ascending) = (Some(false), "title".into(), true);
        mine.filters.children = vec![rule("updated", "withinLast", json!(1))];
        assert!(mine.problem().is_some(), "days, months or years?");
        let Node::Rule(r) = &mut mine.filters.children[0] else { unreachable!() };
        r.unit = Some("months".into());
        mine.include_exclusive_books = true;
        save(&mut s.replicas, &mine, false);
        assert_eq!(show(&sections(shared(&books).iter(), &s, "", None, &Pace::new()))[1], "Space: Loved(2) SciFi(1)");
        assert_eq!(show(&sections(shared(&books).iter(), &s, "", Some((&id, "Loved")), &Pace::new())), ["Space: Dune Emma"]);

        put(&mut s, &id, 0);
        assert_eq!(show(&sections(shared(&books).iter(), &s, "", None, &Pace::new()))[0], "Space: Loved(2) SciFi(1)");
        put(&mut s, &id, 4);
        assert_eq!(shelves(&s).iter().map(|s| s.definition.title().to_owned()).collect::<Vec<_>>(), ["Recently read", "Audiobooks", "Podcasts", "Default", "Space", "Finished books"]);
        delete(&mut s.replicas, &id);
        assert_eq!(shelves(&s).len(), 5);
    }

    #[test]
    fn a_shelf_made_by_readest_is_read_whole_and_keeps_what_is_new_in_it() {
        let id = "0b1f1d3e-6a53-4c39-9a9a-0c5a4c5b1f11";
        let definition = json!({ "id": id, "name": "Mine", "enabled": true, "layout": "grid", "coverOnly": true, "shine": 3,
            "filters": { "type": "group", "match": "all", "children": [
                { "type": "rule", "field": "calibre:mood", "kind": "text", "operator": "contains", "value": "dark" },
                { "type": "group", "match": "any", "children": [{ "type": "rule", "field": "pages", "kind": "number", "operator": "gt", "value": 300 }] } ] },
            "sort": { "by": "updated", "ascending": false, "thenBy": "none", "thenAscending": true }, "exclusive": false, "includeExclusiveBooks": false });
        let at = "019b0000000aa-00000000-web";
        let row = |id: &str, field: &str, v: &Value| serde_json::from_value::<Row>(json!({ "user_id": "me", "kind": "bookshelf", "replica_id": id,
            "fields_jsonb": { field: { "v": v, "t": at, "s": "web" } }, "deleted_at_ts": null, "updated_at_ts": at, "schema_version": 1 })).unwrap();
        let mut s = Settings { library_group_by: "none".into(), ..Settings::default() };
        s.replicas.merge(vec![row(id, "definition", &definition)]);
        let all = shelves(&s);
        let mine = all.iter().find(|s| s.definition.id == id).unwrap();
        assert_eq!(json!(mine.definition), json!({ "coverFit": "crop" }).as_object().unwrap().iter().fold(definition.clone(), |mut d, (k, v)| { d[k] = v.clone(); d }));

        // An order made by hand counts while the definition is the one it was made for.
        let mut by_hand = definition.clone();
        (by_hand["useGlobalSort"], by_hand["filters"]["children"]) = (json!(false), json!([]));
        s.replicas = Replicas::default();
        let order = json!(["item-order", id, "none:", 0]);
        s.replicas.merge(vec![
            row(id, "definition", &by_hand),
            row(&row_id(json!(["item-order-mode", id])), "itemOrderMode", &json!({ "shelfId": id, "active": true, "definitionStamp": at })),
            row(&row_id(order), "itemOrder", &json!({ "shelfId": id, "scope": "none:", "chunk": 0, "chunks": 1, "ids": ["b:C", "b:A"], "orderedAt": 50 })),
        ]);
        let books = [book("A", "", None, &[], 9), book("B", "", None, &[], 60), book("C", "", None, &[], 3)];
        assert_eq!(show(&sections(shared(&books).iter(), &s, "", None, &Pace::new()))[0], "Mine: B C A");
        let mut mine = shelves(&s).iter().find(|s| s.definition.id == id).unwrap().definition.clone();
        mine.enabled = true;
        save(&mut s.replicas, &mine, true);
        assert!(shelves(&s).iter().any(|s| s.by_hand));
        save(&mut s.replicas, &mine, false);
        assert_eq!(show(&sections(shared(&books).iter(), &s, "", None, &Pace::new()))[0], "Mine: B A C");
    }

    #[test]
    fn items_are_put_in_order_by_hand() {
        let mut books: Vec<Book> = ["A", "B", "C", "D"].iter().enumerate().map(|(i, t)| book(t, "", None, &[], 100 - i as u64)).collect();
        books[3].group_name = Some("Math".into());
        let mut s = Settings { library_sort_custom: true, ..Settings::default() };
        let one = |books: &[Book], s: &Settings, open: &str| sections(shared(&books).iter(), s, "", Some(open).filter(|o| !o.is_empty()).map(|o| (DEFAULT, o)), &Pace::new()).into_iter().find(|s| s.shelf.id == DEFAULT).unwrap();
        let shown = |books: &[Book], s: &Settings, open: &str| show(&[one(books, s, open)]).remove(0);
        assert_eq!(shown(&books, &s, ""), "-: A B C Math(1)");
        let math = format!("g:{}", group_id("Math"));
        let section = one(&books, &s, "");
        assert!(section.by_hand);
        reorder(&mut s, &section, "", "b:C", "b:A", false);
        assert_eq!(shown(&books, &s, ""), "-: C A B Math(1)");
        let section = one(&books, &s, "");
        reorder(&mut s, &section, "", &math, "b:A", false);
        assert_eq!(shown(&books, &s, ""), "-: C Math(1) A B");
        // That is the shelf's own order, whatever the menu says.
        s.library_sort_custom = false;
        assert_eq!(shown(&books, &s, ""), "-: C Math(1) A B");

        // A book on a book makes a folder where that one was.
        let section = one(&books, &s, "");
        let name = untitled(&["Math".into(), "Untitled Group 1".into()], "");
        assert_eq!((&*name, &*untitled(&[], "Math")), ("Untitled Group 2", "Math/Untitled Group 1"));
        reorder_grouped(&mut s, &section, "", "b:B", "b:A", &name);
        (books[0].group_name, books[1].group_name) = (Some(name.clone()), Some(name.clone()));
        assert_eq!(shown(&books, &s, ""), "-: C Math(1) Untitled Group 2(2)");

        // Out of a folder, right after it.
        let (section, above) = (one(&books, &s, &name), one(&books, &s, ""));
        let item = Item::Book(Arc::new(books[0].clone()));
        assert_eq!(moved_up(&item, &name, &[]), None);
        reorder_moved_up(&mut s, &section, &above.items, &name, &item, None, &[]);
        books[0].group_name = None;
        assert_eq!(shown(&books, &s, ""), "-: C Math(1) Untitled Group 2(1) A");

        // A folder takes the order in it along.
        books[2].group_name = Some("Math/Sub".into());
        books[0].group_name = Some("Math/Sub".into());
        let section = one(&books, &s, "Math/Sub");
        reorder(&mut s, &section, "Math/Sub", "b:C", "b:A", false);
        assert_eq!(shown(&books, &s, "Math/Sub"), "-: C A");
        let folders = ["Math".to_owned(), "Math/Sub".into(), name.clone()];
        let (section, above) = (one(&books, &s, "Math"), one(&books, &s, ""));
        let sub = section.items.iter().find(|i| matches!(i, Item::Group { .. })).unwrap().clone();
        let to = moved_up(&sub, "Math", &folders).unwrap();
        assert_eq!((&*to, moved_up(&sub, "Math", &["Sub".into()]).unwrap()), ("Sub", "Sub (2)".into()));
        reorder_moved_up(&mut s, &section, &above.items, "Math", &sub, Some(&to), &folders);
        (books[0].group_name, books[2].group_name) = (Some(to.clone()), Some(to));
        assert_eq!((shown(&books, &s, ""), shown(&books, &s, "Sub")), ("-: Math(1) Sub(2) Untitled Group 2(1)".into(), "-: C A".into()));
    }

    #[test]
    fn ids_are_those_other_devices_make() {
        // From Readest's own function, in Node.
        assert_eq!(row_id(json!(["item-order-mode", "default"])), "3bd2b442-e56b-50fa-b514-6c9a711de226");
    }
}
