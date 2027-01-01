//! A book's details as the reader changes them, and what they replaced (Readest's utils/metadataEdits.ts, utils/validation.ts,
//! useMetadataEdit.ts and services/bookMetadataEdit.ts).

use crate::{
    Result, dictionary,
    library::{Book, Shared, about, lock, now, save_cover},
};
use serde::Deserialize;
use serde_json::{Map, Value};
use std::{fs, path::Path};

pub type Meta = Map<String, Value>;

const LANGUAGES: &str = "aa ab ae af ak am an ar as av ay az ba be bg bh bi bm bn bo br bs ca ce ch co cr cs cu cv cy da de dv dz ee el en eo es et eu fa ff fi fj fo fr fy ga gd gl gn gu gv ha he hi ho hr ht hu hy hz ia id ie ig ii ik io is it iu ja jv ka kg ki kj kk kl km kn ko kr ks ku kv kw ky la lb lg li ln lo lt lu lv mg mh mi mk ml mn mr ms mt my na nb nd ne ng nl nn no nr nv ny oc oj om or os pa pi pl ps pt qu rm rn ro ru rw sa sc sd se sg si sk sl sm sn so sq sr ss st su sv sw ta te tg th ti tk tl tn to tr ts tt tw ty ug uk ur uz ve vi vo wa wo xh yi yo za zh zu";

/// What can be changed of a book's metadata. A series' place and length are its own: they stay and are reset with it.
pub const FIELDS: [&str; 13] = ["title", "subtitle", "author", "series", "seriesIndex", "seriesTotal", "publisher", "published", "language", "isbn", "identifier", "subject", "description"];
const SERIES: [&str; 3] = ["series", "seriesIndex", "seriesTotal"];

/// One of the languages a text is in, or the name of someone.
fn one(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Object(o) if o.contains_key("name") => one(&o["name"]),
        Value::Object(o) if o.contains_key("value") => one(&o["value"]),
        Value::Object(o) => o.get("en").or(o.values().next()).map(one).unwrap_or_default(),
        _ => String::new(),
    }
}

/// The names or words a field has.
pub fn all_of(value: Option<&Value>) -> Vec<String> {
    let all: Vec<String> = match value {
        Some(Value::Array(all)) => all.iter().map(one).collect(),
        Some(v) => vec![one(v)],
        None => Vec::new(),
    };
    let mut out: Vec<String> = Vec::new();
    for v in all.iter().map(|v| v.trim()).filter(|v| !v.is_empty()) {
        if !out.iter().any(|o| o == v) {
            out.push(v.to_owned());
        }
    }
    out
}

/// A field as the form shows it. It is saved as plain text, where a file can say more, so only the text tells an edit.
pub fn text_of(field: &str, meta: &Meta) -> String {
    match meta.get(field) {
        Some(Value::Array(all)) if field == "author" => {
            let all: Vec<String> = all.iter().map(one).collect();
            match &all[..] {
                [] => String::new(),
                [one] => one.clone(),
                [a, b] => format!("{a} and {b}"),
                [most @ .., last] => format!("{}, and {last}", most.join(", ")),
            }
        }
        Some(Value::Array(all)) => all.iter().map(one).collect::<Vec<_>>().join(", "),
        Some(v) => one(v),
        None => String::new(),
    }
}

fn same(field: &str, a: &Meta, b: &Meta) -> bool {
    text_of(field, a) == text_of(field, b)
}

pub(crate) fn original(meta: &Meta) -> Meta {
    meta.get("original").and_then(Value::as_object).cloned().unwrap_or_default()
}

/// Whether a saved edit of this field can be undone.
pub fn is_edited(meta: &Meta, field: &str) -> bool {
    let original = original(meta);
    original.contains_key(field) && !(["title", "author"].contains(&field) && text_of(field, &original).trim().is_empty()) && !same(field, meta, &original)
}

/// Puts into `original` what an edit replaced. A field that has its old value back is no longer an edit.
fn mark(before: &Meta, mut after: Meta) -> Meta {
    let mut original = original(&after);
    after.remove("original");
    for field in FIELDS.into_iter().filter(|f| !same(f, before, &after)) {
        if !original.contains_key(field) {
            original.insert(field.to_owned(), before.get(field).cloned().unwrap_or(Value::Null));
        } else if same(field, &after, &original) {
            original.remove(field);
        }
    }
    if !original.is_empty() {
        after.insert("original".into(), original.into());
    }
    after
}

/// What was newly read, with the edits kept, and what they replace now that.
pub(crate) fn keep(edited: &Meta, source: Meta) -> Meta {
    let mut fields: Vec<String> = original(edited).keys().cloned().collect();
    if fields.is_empty() {
        return source;
    }
    if fields.iter().any(|f| f == "series") {
        fields.extend(SERIES.iter().filter(|f| !same(f, edited, &source)).map(|f| (*f).to_owned()));
    }
    let of = |from: &Meta| fields.iter().map(|f| (f.clone(), from.get(f).cloned().unwrap_or(Value::Null))).collect::<Meta>();
    let (original, edits) = (of(&source), of(edited));
    let mut out = source;
    out.extend(edits);
    out.retain(|_, v| !v.is_null());
    out.insert("original".into(), original.into());
    out
}

/// A field with what was typed into it.
pub fn put(meta: &mut Meta, field: &str, typed: &str) {
    let value = match field {
        "subject" => Value::from(words(typed)),
        "seriesIndex" | "seriesTotal" => leading(typed).map_or(Value::Null, |n| if n.fract() == 0.0 { Value::from(n as i64) } else { Value::from(n) }),
        _ => Value::from(typed),
    };
    // A file's own form of it stays while it says the same.
    let mut new = Meta::new();
    new.insert(field.to_owned(), value);
    if !same(field, meta, &new) {
        match new.remove(field) {
            None | Some(Value::Null) => drop(meta.remove(field)),
            Some(v) => drop(meta.insert(field.to_owned(), v)),
        }
    }
}

fn leading(s: &str) -> Option<f64> {
    let s = s.trim();
    let end = s.char_indices().find(|(i, c)| !(c.is_ascii_digit() || *c == '.' || *c == '-' && *i == 0)).map_or(s.len(), |(i, _)| i);
    s[..end].parse().ok()
}

/// What is typed as one text with commas; the empty ones are dropped only when it is saved.
pub fn words(typed: &str) -> Vec<String> {
    if typed.is_empty() { Vec::new() } else { typed.split([',', ';', '，', '、']).map(|w| w.trim().to_owned()).collect() }
}

/// Gives a field the value back that an earlier edit replaced. The fields that changed.
pub fn undo(meta: &mut Meta, saved: &Meta, field: &str, locked: impl Fn(&str) -> bool) -> Vec<&'static str> {
    let mut source = saved.clone();
    source.extend(original(saved));
    let fields: Vec<&str> = if field == "series" { SERIES.to_vec() } else { FIELDS.into_iter().filter(|f| *f == field).collect() };
    let fields: Vec<&str> = fields.into_iter().filter(|f| !locked(f)).collect();
    let mut old = original(meta);
    for f in &fields {
        // One that already has its source's value doesn't change, so it is forgotten here.
        if same(f, saved, &source) {
            old.remove(*f);
        }
        match source.get(*f).filter(|v| !v.is_null()) {
            Some(v) => drop(meta.insert((*f).to_owned(), v.clone())),
            None => drop(meta.remove(*f)),
        }
    }
    meta.insert("original".into(), old.into());
    fields
}

/// What is wrong with what was typed.
pub fn check(field: &str, typed: &str) -> Option<String> {
    let text = typed.trim();
    if text.is_empty() {
        return ["title", "author"].contains(&field).then(|| "This field is required".into());
    }
    match field {
        "published" => check_date(text),
        "language" => {
            let lower = text.to_lowercase();
            let (code, rest) = (lower.get(..2).unwrap_or_default(), lower.get(2..).unwrap_or_default());
            let letters = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase());
            if !letters(code) || !(rest.is_empty() || rest.strip_prefix('-').is_some_and(|r| letters(r) && (2..=4).contains(&r.len()))) {
                return Some("Invalid language format. Use ISO 639-1 codes (e.g., en, zh-CN)".into());
            }
            (!LANGUAGES.split(' ').any(|l| l == code)).then(|| format!("Invalid language code: {code}. Must be a valid ISO 639-1 code"))
        }
        "subject" => {
            let all: Vec<&str> = typed.split(',').map(str::trim).collect();
            if all.len() > 20 {
                return Some("Too many subjects (max 20)".into());
            }
            all.iter().find(|s| s.encode_utf16().count() > 100).map(|s| format!("Subject too long (max 100 characters): {s}"))
        }
        "isbn" => check_isbn(text).err().map(str::to_owned),
        _ => None,
    }
}

fn check_date(text: &str) -> Option<String> {
    let parts: Vec<&str> = text.split('-').collect();
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    if parts.len() > 3 || !digits(parts[0], 4) || !parts[1..].iter().all(|p| digits(p, 2)) {
        return Some("Invalid date format. Use YYYY, YYYY-MM, or YYYY-MM-DD".into());
    }
    let get = |i: usize| parts.get(i).map_or(1, |p| p.parse::<i16>().unwrap_or(0));
    if jiff::civil::Date::new(get(0), get(1) as i8, get(2) as i8).is_err() {
        return Some("Invalid date".into());
    }
    let most = jiff::Zoned::now().year() + 10;
    (get(0) < 1000 || get(0) > most).then(|| format!("Year must be between 1000 and {most}"))
}

/// Its digits alone, if they add up.
pub fn check_isbn(text: &str) -> std::result::Result<String, &'static str> {
    let clean: String = text.chars().filter(|c| *c != '-' && !c.is_whitespace()).collect();
    let digit = |i: usize| clean[i..].chars().next().and_then(|c| c.to_digit(10));
    if !clean.is_ascii() || ![10, 13].contains(&clean.len()) {
        return Err("ISBN must be 10 or 13 digits");
    }
    if clean.len() == 10 {
        let last = if clean.ends_with('X') { Some(10) } else { digit(9) };
        let sum = (0..9).map(|i| Some(digit(i)? * (10 - i as u32))).sum::<Option<u32>>().zip(last).map(|(s, l)| s + l);
        return if sum.is_some_and(|s| s % 11 == 0) { Ok(clean) } else { Err("Invalid ISBN-10 checksum") };
    }
    let sum = (0..13).map(|i| Some(digit(i)? * if i % 2 == 0 { 1 } else { 3 })).sum::<Option<u32>>();
    if sum.is_some_and(|s| s % 10 == 0) { Ok(clean) } else { Err("Invalid ISBN-13 checksum") }
}

/// What Readest's server found of a book, and how sure it is, up to 100.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    #[serde(default)]
    pub provider_name: String,
    #[serde(default)]
    pub provider_label: String,
    #[serde(default)]
    pub confidence: f64,
    #[serde(default)]
    pub metadata: Meta,
}

pub fn doi(value: &str) -> Option<&str> {
    let value = value.trim();
    let value = ["https://doi.org/", "http://doi.org/", "https://dx.doi.org/", "doi:"].iter()
        .find_map(|prefix| value.get(..prefix.len()).filter(|part| part.eq_ignore_ascii_case(prefix)).map(|_| value[prefix.len()..].trim()))
        .unwrap_or(value);
    let (issuer, work) = value.strip_prefix("10.")?.split_once('/')?;
    ((4..=9).contains(&issuer.len()) && issuer.bytes().all(|c| c.is_ascii_digit()) && !work.is_empty()
        && value.len() <= 512 && !work.chars().any(|c| c.is_whitespace() || c.is_control())).then_some(value)
}

/// Only the identifier goes to each provider, and only after an explicit lookup.
pub fn doi_source(value: &str) -> Result<Source> {
    let id = doi(value).ok_or("Enter a DOI in Identifier")?;
    let path = crate::web::encoded(id);
    let agent = crate::web::agent(false);
    let get = |url: String| -> Result<Value> {
        let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
        if response.status() != 200 { return Err("DOI lookup failed".into()) }
        response.body_mut().with_config().limit(4 << 20).read_json().map_err(|e| e.to_string())
    };
    let crossref = get(format!("https://api.crossref.org/works/{path}"));
    let mut metadata = crossref.as_ref().map(|data| crossref_fields(&data["message"], id)).unwrap_or_default();
    let mut providers = Vec::new();
    if !metadata.is_empty() { providers.push("Crossref") }
    if metadata.len() < 2 {
        let alex = get(format!("https://api.openalex.org/works/https://doi.org/{path}?select=doi,abstract_inverted_index,keywords"));
        if crossref.is_err() && alex.is_err() { return Err("Could not retrieve this DOI from Crossref or OpenAlex".into()) }
        if let Ok(record) = alex && supplement(&mut metadata, &record, id) {
            providers.push("OpenAlex");
        }
    }
    if metadata.is_empty() { return Err("No abstract or keywords found for this DOI".into()) }
    let provider_name = providers.join(" + ");
    Ok(Source { provider_label: format!("{provider_name} · {id}"), provider_name, confidence: 100., metadata })
}

fn crossref_fields(record: &Value, id: &str) -> Meta {
    let mut metadata = Meta::new();
    if !record["DOI"].as_str().is_some_and(|v| v.eq_ignore_ascii_case(id)) { return metadata }
    if let Some(text) = record["abstract"].as_str().filter(|v| !v.trim().is_empty()) {
        let clean = crate::formats::html::sanitized_abstract(text);
        if !clean.is_empty() { metadata.insert("description".into(), clean.into()); }
    }
    let tags = all_of(record.get("subject"));
    if !tags.is_empty() { metadata.insert("tags".into(), tags.into()); }
    metadata
}

fn supplement(metadata: &mut Meta, record: &Value, id: &str) -> bool {
    if !record["doi"].as_str().and_then(doi).is_some_and(|v| v.eq_ignore_ascii_case(id)) { return false }
    let before = metadata.len();
    if !metadata.contains_key("tags") && let Some(keywords) = record["keywords"].as_array() {
        let mut tags = Vec::new();
        for name in keywords.iter().filter_map(|k| k["display_name"].as_str()).map(str::trim).filter(|s| !s.is_empty()).take(12) {
            if !tags.contains(&name) { tags.push(name); }
        }
        if !tags.is_empty() { metadata.insert("tags".into(), serde_json::json!(tags)); }
    }
    if !metadata.contains_key("description") && let Some(index) = record["abstract_inverted_index"].as_object() {
        // OpenAlex lists the positions of each word. Never allocate by an untrusted position.
        let mut words = Vec::new();
        let mut bytes = 0;
        for (word, positions) in index {
            for at in positions.as_array().into_iter().flatten().filter_map(Value::as_u64) {
                bytes += word.len() + 1;
                if bytes > 512 * 1024 { return metadata.len() != before }
                words.push((at, word.as_str()));
            }
        }
        words.sort_unstable_by_key(|w| w.0);
        if !words.is_empty() && words.iter().enumerate().all(|(i, w)| w.0 == i as u64) {
            let text = words.into_iter().map(|w| w.1).collect::<Vec<_>>().join(" ");
            // An inverted index usually contains plain words, including literal comparison signs.
            let clean = if text.contains("</") { crate::formats::html::sanitized_abstract(&text) } else { crate::formats::html::escape(&text) };
            if !clean.is_empty() { metadata.insert("description".into(), clean.into()); }
        }
    }
    metadata.len() != before
}

#[test]
fn doi_lookup_only_suggests_abstract_and_subjects_of_the_matching_work() {
    let id = doi("https://doi.org/10.1234/Some.Thing").unwrap();
    assert!(doi("https://example.org/10.1234/a").is_none() && doi("10.1234/").is_none());
    let work = serde_json::json!({"DOI":"10.1234/some.thing","title":"Ignore","subject":["Logic","Logic"],"abstract":"<jats:p>Text</jats:p>"});
    let fields = crossref_fields(&work, id);
    assert_eq!(text_of("tags", &fields), "Logic");
    assert!(text_of("description", &fields).contains("Text"));
    assert_eq!(fields.len(), 2);
    assert!(crossref_fields(&work, "10.1234/different").is_empty());
    let alex = serde_json::json!({"doi":"https://doi.org/10.1234/some.thing","keywords":[{"display_name":"Science"}],"abstract_inverted_index":{"θ":[0,2],"<":[1]}});
    let mut extra = Meta::new();
    assert!(!supplement(&mut extra, &alex, "10.1234/different"));
    assert!(supplement(&mut extra, &alex, id));
    assert_eq!(text_of("tags", &extra), "Science");
    assert_eq!(description(&text_of("description", &extra)).text.trim(), "θ < θ");
    assert!(!supplement(&mut extra, &alex, id));
}

#[test]
fn doi_abstract_keeps_nested_emphasis_in_the_description() {
    let id = "10.1234/article";
    let work = serde_json::json!({"DOI":id, "abstract":"<jats:p>A <jats:italic onclick='bad()'>β <jats:bold>θ</jats:bold></jats:italic><jats:break/>B</jats:p><script>bad()</script>"});
    let saved = text_of("description", &crossref_fields(&work, id));
    assert_eq!(saved, "<p>A <i>β <b>θ</b></i><br/>B</p>");
    let shown = description(&saved);
    assert_eq!(shown.text.trim(), "A β θ\nB");
    assert_eq!(shown.emphasis, [(2..5, false, true), (5..7, true, true)]);

    let alex = serde_json::json!({"doi":id, "abstract_inverted_index":{"<em>two":[0], "words</em>":[1]}});
    let mut extra = Meta::new();
    assert!(supplement(&mut extra, &alex, id));
    assert_eq!(text_of("description", &extra), "<em>two words</em>");
}

#[derive(Debug, Default)]
pub struct Description {
    pub text: String,
    pub emphasis: Vec<(std::ops::Range<usize>, bool, bool)>,
}

/// Convert book markup into native text runs without loading images or executing markup.
pub fn description(value: &str) -> Description {
    use crate::{dom::Dom, formats::html};
    use blitz_dom::{NodeId, node::NodeData};
    fn visit(d: &mut Description, dom: Dom, id: NodeId, bold: bool, italic: bool, depth: usize) {
        if depth > 96 { return }
        let tag = dom.tag(id);
        if matches!(tag, "script" | "style" | "iframe" | "object" | "template" | "head") { return }
        let line = matches!(tag, "p" | "div" | "blockquote" | "li" | "h1" | "h2" | "h3" | "jats:p");
        if tag == "br" || line && !d.text.is_empty() && !d.text.ends_with('\n') { d.text.push('\n') }
        if tag == "li" { d.text.push_str("• ") }
        if let Some(NodeData::Text(t)) = dom.0.get_node(id).map(|n| &n.data) {
            let start = d.text.len();
            d.text.push_str(&t.content);
            if (bold || italic) && start < d.text.len() { d.emphasis.push((start..d.text.len(), bold, italic)) }
        }
        for &child in dom.nodes(id) {
            visit(d, dom, child, bold || matches!(tag, "b" | "strong" | "h1" | "h2" | "h3"), italic || matches!(tag, "i" | "em"), depth + 1);
        }
        if line && !d.text.ends_with('\n') { d.text.push('\n') }
    }
    let doc = html::parse(value);
    let dom = Dom(&doc);
    let mut result = Description::default();
    if let Some(body) = html::body(dom) { visit(&mut result, dom, body, false, false, 0); }
    result
}

#[test]
fn description_preserves_nested_emphasis_without_script_text() {
    let d = description("<p>A &amp; <b><em>θ</em></b></p><script>bad</script><li>B</li>");
    assert_eq!(d.text.trim(), "A & θ\n• B");
    assert_eq!(d.emphasis, [(4..6, true, true)]);
}

/// Puts what was found where nothing is locked. The fields that have it.
pub fn take(meta: &mut Meta, source: &Source, locked: impl Fn(&str) -> bool) -> Vec<String> {
    let mut taken = Vec::new();
    for (key, value) in &source.metadata {
        let is_empty = value.is_null() || *value == Value::Bool(false) || *value == "" || value.as_f64() == Some(0.0);
        if is_empty || locked(key) {
            continue;
        }
        let key = if key == "identifier" && !locked("isbn") && check_isbn(&one(value)).is_ok() { "isbn" } else { key };
        meta.insert(key.to_owned(), value.clone());
        taken.push(key.to_owned());
    }
    taken
}

/// What becomes of a book's cover.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Cover {
    #[default]
    Same,
    Gone,
    New(Vec<u8>),
}

/// Keeps what the reader changed. True if the cloud is to have the new cover: the others are told of it once it is there.
pub fn save(library: &Shared, hash: &str, mut meta: Meta, tags: Vec<String>, cover: &Cover, signed_in: bool) -> bool {
    let mut library = lock(library);
    let Some(book) = library.book(hash) else { return false };
    let before = book.metadata.as_ref().and_then(Value::as_object).cloned().unwrap_or_default();
    let dir = library.book_dir(hash);
    let new = match cover {
        Cover::Same => None,
        // As in Readest, the other devices keep theirs until there is a new one.
        Cover::Gone => {
            let _ = fs::remove_file(dir.join("cover.png"));
            let _ = fs::remove_file(dir.join("cover.jpg"));
            None
        }
        Cover::New(bytes) => fs::create_dir_all(&dir).ok().and_then(|()| save_cover(&dir, bytes)).filter(|h| book.cover_hash.as_ref() != Some(h)),
    };
    let upload = signed_in && new.is_some() && book.uploaded_at.is_some();
    meta = mark(&before, meta);
    for key in ["coverImageUrl", "coverImageFile", "coverImageBlobUrl"] {
        meta.remove(key);
    }
    let mut kept: Vec<String> = Vec::new();
    for tag in tags.iter().map(|t| t.trim()).filter(|t| !t.is_empty()) {
        if !kept.iter().any(|k| k == tag) {
            kept.push(tag.to_owned());
        }
    }
    library.update(hash, |b| {
        (b.title, b.author) = (text_of("title", &meta), text_of("author", &meta));
        b.metadata = Some(meta.into());
        b.tags = Some(kept);
        b.metadata_updated_at = Some(now().max(b.metadata_updated_at.unwrap_or(0) + 1));
        if let Some(cover) = new.filter(|_| !upload) {
            (b.cover_hash, b.cover_updated_at) = (Some(cover), Some(now()));
        }
    });
    upload
}

/// Reads again what the file says, and keeps the reader's edits.
pub(crate) fn reread(book: &mut Book, path: &Path) -> Result<()> {
    let mut fresh = Book { format: book.format.clone(), original_filename: book.original_filename.clone(), ..Book::default() };
    about(&mut fresh, path, book.original_filename.as_deref().unwrap_or_default())?;
    let before = book.metadata.as_ref().and_then(Value::as_object).cloned().unwrap_or_default();
    let mut source = fresh.metadata.as_ref().and_then(Value::as_object).cloned().unwrap_or_default();
    for key in ["kosyncFilename", "stableHash", "opds"] {
        if let Some(v) = before.get(key) {
            source.insert(key.to_owned(), v.clone());
        }
    }
    let meta = keep(&before, source);
    if !original(&meta).contains_key("title") {
        book.title = fresh.title.clone();
    }
    if !original(&meta).contains_key("author") {
        book.author = fresh.author.clone();
    }
    book.metadata = Some(meta.into());
    book.page_count = fresh.page_count.or(book.page_count);
    // That of a PDF is made of its first name, too, which only Readest may know.
    if !["PDF", "HTML"].contains(&&*book.format) || book.meta_hash.is_none() {
        book.meta_hash = fresh.meta_hash;
    }
    Ok(())
}

/// The same for one book, whose details are open.
pub fn refresh(library: &Shared, hash: &str) -> Result<()> {
    let (mut book, path) = found(library, hash)?;
    reread(&mut book, &path)?;
    lock(library).update(hash, |b| {
        (b.title, b.author, b.metadata, b.page_count, b.meta_hash) = (book.title, book.author, book.metadata, book.page_count, book.meta_hash);
        b.metadata_updated_at = Some(now().max(b.metadata_updated_at.unwrap_or(0) + 1));
    });
    Ok(())
}

/// The cover that is in a book's file.
pub fn cover_in(library: &Shared, hash: &str) -> Result<Vec<u8>> {
    let (mut book, path) = found(library, hash)?;
    about(&mut book, &path, "")?.ok_or("No cover found in the book file".into())
}

fn found(library: &Shared, hash: &str) -> Result<(Book, std::path::PathBuf)> {
    let library = lock(library);
    let book = library.book(hash).cloned().ok_or("The book is gone")?;
    let path = library.book_path(&book);
    Ok((book, path))
}

/// Where covers are looked for: Google, Bing, DuckDuckGo.
pub const ENGINES: [(&str, &str); 3] =
    [("Google", "https://www.google.com/search?udm=2&q=%WORD%"), ("Bing", "https://www.bing.com/images/search?q=%WORD%"), ("DuckDuckGo", "https://duckduckgo.com/?q=%WORD%&iax=images&ia=images")];

pub fn is_engine(template: &str) -> bool {
    let has = template.to_uppercase();
    let host = template.split_once("://").filter(|(s, _)| ["http", "https"].contains(&&*s.to_lowercase())).map(|(_, rest)| rest.split(['/', '?', '#']).next().unwrap_or_default());
    (has.contains("%WORD%") || has.contains("%25WORD%25")) && host.is_some_and(|h| !h.is_empty() && !h.contains(['@', ' ', '%'])) && !dictionary::address(template, "book cover").contains(' ')
}

/// One of Calibre's columns, as text. `date` writes one.
pub fn column(column: &Value, date: impl Fn(&str) -> String) -> String {
    let value = &column["value"];
    if let Some(all) = value.as_array() {
        return all.iter().map(one).collect::<Vec<_>>().join(", ");
    }
    match column["datatype"].as_str().unwrap_or_default() {
        "rating" => {
            let half = value.as_f64().unwrap_or(0.0) as usize;
            "★".repeat(half / 2) + if half % 2 == 1 { "½" } else { "" }
        }
        "series" if !column["extra"].is_null() => format!("{} [{}]", one(value), column["extra"]),
        "datetime" => date(&one(value)),
        "comments" => {
            let (mut out, mut inside) = (String::new(), false);
            for c in one(value).chars() {
                match c {
                    '<' => inside = true,
                    '>' if inside => {
                        inside = false;
                        out.push(' ');
                    }
                    c if !inside => out.push(c),
                    _ => {}
                }
            }
            out.split_whitespace().collect::<Vec<_>>().join(" ")
        }
        "bool" => if *value == Value::Bool(false) { "✗" } else { "✓" }.into(),
        _ => one(value),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn meta(v: Value) -> Meta {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn what_an_edit_replaced_is_kept_until_it_is_back() {
        let before = meta(json!({ "title": "A", "author": [{ "name": "B" }, "C"], "series": "S", "seriesIndex": 2, "subject": ["x"] }));
        let mut after = before.clone();
        put(&mut after, "author", "B and C");
        put(&mut after, "title", "New");
        put(&mut after, "seriesIndex", "3.5");
        put(&mut after, "subject", "x, y");
        let saved = mark(&before, after);
        assert_eq!(saved["original"], json!({ "title": "A", "seriesIndex": 2, "subject": ["x"] }));
        assert_eq!((saved["seriesIndex"].as_f64(), &saved["author"]), (Some(3.5), &before["author"]));
        assert!(is_edited(&saved, "title") && !is_edited(&saved, "author"));
        // A file that now says something else leaves the edits.
        let again = keep(&saved, meta(json!({ "title": "A2", "author": "B", "series": "S", "seriesIndex": 2 })));
        assert_eq!((&again["title"], &again["original"]["title"], &again["author"]), (&json!("New"), &json!("A2"), &json!("B")));
        let mut undone = saved.clone();
        undo(&mut undone, &saved, "title", |_| false);
        assert_eq!(undone["title"], "A");
        assert_eq!(mark(&saved, undone)["original"], json!({ "seriesIndex": 2, "subject": ["x"] }));
    }

    #[test]
    fn what_is_typed_is_checked() {
        for (field, text, is) in [
            ("title", " ", false), ("published", "1897", true), ("published", "1897-13", false), ("published", "2023-02-29", false), ("published", "2024-02-29", true), ("published", "0999", false), ("published", "97", false), ("language", "en", true),
            ("language", "zh-CN", true), ("language", "eng", false), ("language", "xx", false), ("isbn", "978-0-306-40615-7", true), ("isbn", "9780306406158", false), ("isbn", "080442957X", true), ("isbn", "0804429570", false), ("isbn", "12", false),
        ] {
            assert_eq!(check(field, text).is_none(), is, "{field}: {text}");
        }
        assert!(is_engine("https://example.com/images?q=%WORD%") && !is_engine("https://example.com/") && !is_engine("ftp://x/%WORD%") && !is_engine("https://me:it@x/%WORD%"));
    }
}
