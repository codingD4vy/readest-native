//! Catalogs of books on the web (OPDS 1 in XML, OPDS 2 in JSON), read as Readest does (foliate-js/opds.js, app/opds/utils).

use crate::{
    Result,
    web::{self, Headers, encoded},
};
use md5::{Digest, Md5};
use regex::Regex;
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::{BTreeMap, HashSet, VecDeque}, fs, io, path::{Path, PathBuf}, sync::{Arc, LazyLock}};
use url::Url;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Catalog {
    pub id: String,
    pub name: String,
    pub url: String,
    pub description: Option<String>,
    pub icon: Option<String>,
    pub username: Option<String>,
    pub password: Option<String>,
    pub custom_headers: Headers,
    pub allow_self_signed_cert: bool,
    /// What it goes by on every device, when it was added, and what only Readest has.
    #[serde(flatten)]
    pub rest: serde_json::Map<String, Value>,
}

impl Catalog {
    /// With what it goes by on every device, which comes from its address.
    pub fn named(mut self) -> Self {
        self.rest.insert("contentId".into(), crate::shared::catalog_id(&self.url).into());
        self.rest.entry("addedAt").or_insert_with(|| crate::library::now().into());
        self
    }
}

/// Name, address, what it says of itself, and its picture, of those that Readest knows.
pub const POPULAR: [(&str, &str, &str, &str); 6] = [
    ("Project Gutenberg", "https://m.gutenberg.org/ebooks.opds/", "World's largest collection of free ebooks", "🏛️"),
    ("Standard Ebooks", "https://standardebooks.org/feeds/opds", "Free and liberated ebooks, carefully produced for the true book lover", "📚"),
    ("ManyBooks", "https://manybooks.net/opds/index.php", "Over 50,000 free ebooks", "📖"),
    ("Unglue.it", "https://unglue.it/api/opds/", "Free ebooks from authors who have \"unglued\" their books", "🔓"),
    ("Fireside Folio", "https://firesidefolio.com/opds/catalog", "Free public-domain books, comics, magazines and puzzles", "🔥"),
    ("RedLectern", "https://redlectern.com/opds", "Free classic books in 22 languages", "🏮"),
];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link {
    pub rels: Vec<String>,
    /// Whole, not of the page.
    pub href: String,
    pub kind: String,
    pub title: String,
    pub count: Option<u64>,
    facet: String,
    templated: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Nav {
    pub title: String,
    pub says: String,
    pub href: String,
    pub count: Option<u64>,
    /// It has the newest books; and it leads on into the catalog, not back or to the same in another order.
    newest: bool,
    deeper: bool,
}

impl Nav {
    fn new(title: String, says: String, link: &Link) -> Self {
        let deeper = !["http://opds-spec.org/facet", "self", "start", "up", "top", "search"].iter().any(|r| link.is(r)) && (link.kind.is_empty() || link.is_catalog());
        Self { title, says, href: link.href.clone(), count: link.count, newest: link.is("http://opds-spec.org/sort/new"), deeper }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Publication {
    /// What its catalog knows it by.
    id: String,
    pub title: String,
    pub subtitle: String,
    /// Names, and where there is more of them.
    pub authors: Vec<(String, Option<String>)>,
    pub publisher: String,
    pub published: String,
    /// When its catalog last changed it.
    updated: String,
    pub languages: Vec<String>,
    pub identifier: String,
    pub subjects: Vec<String>,
    /// And the place in it.
    pub series: Option<(String, Option<String>)>,
    /// HTML.
    pub about: String,
    pub links: Vec<Link>,
    /// The largest first.
    pub covers: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub title: String,
    pub all: Option<String>,
    pub navigation: Vec<Nav>,
    pub publications: Vec<Publication>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Feed {
    pub title: String,
    pub subtitle: String,
    /// The first is what is in none.
    pub groups: Vec<Group>,
    /// Filters: what of, and their links; the one with the rel `self` is on.
    pub facets: Vec<(String, Vec<Link>)>,
    pub links: Vec<Link>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Page {
    Feed(Feed),
    Book(Publication),
}

const ACQUISITION: &str = "http://opds-spec.org/acquisition";
const COVERS: [&str; 6] = [
    "http://opds-spec.org/image", "http://opds-spec.org/cover", "x-stanza-cover-image",
    "http://opds-spec.org/image/thumbnail", "http://opds-spec.org/thumbnail", "x-stanza-cover-image-thumbnail",
];

impl Link {
    fn is(&self, rel: &str) -> bool {
        self.rels.iter().any(|r| r == rel)
    }

    fn is_catalog(&self) -> bool {
        is_catalog(&self.kind)
    }

    pub fn is_on(&self) -> bool {
        self.is("self")
    }

    /// How a book is got by it.
    pub fn gets(&self) -> Option<&str> {
        self.rels.iter().find(|r| r.starts_with(ACQUISITION) || *r == "preview").map(String::as_str)
    }

    /// The format of what it leads to, as an extension.
    pub fn format(&self) -> &'static str {
        let kind = self.kind.split(';').next().unwrap_or_default().trim().to_lowercase();
        let by_kind = match kind.as_str() {
            "application/epub+zip" => "epub",
            "application/pdf" => "pdf",
            "application/x-mobi8-ebook" => "azw3",
            "application/vnd.amazon.ebook" => "azw",
            "application/x-mobipocket-ebook" => "mobi",
            "application/vnd.comicbook+zip" | "application/x-cbz" => "cbz",
            "application/x-fictionbook+xml" | "application/x-fictionbook" => "fb2",
            "application/x-zip-compressed-fb2" => "fbz",
            "text/plain" => "txt",
            "" | "application/octet-stream" => "",
            _ => return "",
        };
        if !by_kind.is_empty() {
            return by_kind;
        }
        let path = self.href.split(['?', '#']).next().unwrap_or_default().to_lowercase();
        let title = self.title.to_lowercase();
        ["epub", "azw3", "azw", "mobi", "pdf", "cbz", "fb2"].into_iter().find(|e| path.ends_with(&format!(".{e}")) || path.ends_with(".epub3") && *e == "epub" || title.split(|c: char| !c.is_alphanumeric()).any(|w| w == *e)).unwrap_or("")
    }

    /// How its name ends, if it is one of an audiobook's files: those are played from the catalog, not downloaded.
    pub fn sound(&self) -> Option<&'static str> {
        const ALL: [(&str, &[&str]); 7] = [
            ("m4b", &["audio/mp4", "audio/x-m4b"]), ("m4a", &["audio/m4a", "audio/x-m4a"]), ("mp3", &["audio/mpeg", "audio/mp3", "audio/x-mpeg", "audio/x-mpg", "audio/x-mp3"]),
            ("ogg", &["audio/ogg", "audio/vorbis"]), ("flac", &["audio/flac", "audio/x-flac"]), ("aac", &["audio/aac"]), ("wav", &["audio/wav", "audio/x-wav"]),
        ];
        let kind = self.kind.split(';').next().unwrap_or_default().trim().to_lowercase();
        let path = self.href.split(['?', '#']).next().unwrap_or_default().to_lowercase();
        ALL.iter().find(|a| path.ends_with(&format!(".{}", a.0)) && (kind.is_empty() || kind.starts_with("audio/") || kind == "application/octet-stream")).or_else(|| ALL.iter().find(|a| a.1.contains(&&*kind))).map(|a| a.0)
    }

    fn rank(&self) -> usize {
        ["epub", "pdf", "azw3", "azw", "mobi", "fb2", "fbz", "cbz", "txt"].iter().position(|f| *f == self.format()).unwrap_or(9)
    }

    /// What its button says.
    pub fn label(&self) -> String {
        match self.gets().and_then(|r| r.strip_prefix(ACQUISITION)).unwrap_or_default() {
            "/open-access" => "Open Access".into(),
            "/borrow" => "Borrow".into(),
            "/buy" => "Buy".into(),
            "/subscribe" => "Subscribe".into(),
            "/sample" => "Sample".into(),
            _ if self.format().is_empty() => "Download".into(),
            _ => format!("Download {}", self.format().to_uppercase()),
        }
    }
}

impl Publication {
    /// The files that can be had without a word and opened here, and which of them Readest would rather have.
    pub fn files(&self) -> (Vec<&Link>, usize) {
        let all: Vec<&Link> = self.links.iter().filter(|l| (l.is(&format!("{ACQUISITION}/open-access")) || l.is(ACQUISITION)) && !l.href.is_empty() && !l.format().is_empty()).collect();
        let best = (0..all.len()).min_by_key(|&i| all[i].rank()).unwrap_or(0);
        (all, best)
    }

    /// The ways to get it, by kind, each with its best format first.
    pub fn ways(&self) -> Vec<Vec<Link>> {
        let mut out: Vec<Vec<Link>> = Vec::new();
        for link in self.links.iter().filter(|l| !l.href.is_empty() && l.sound().is_none()) {
            let Some(way) = link.gets() else { continue };
            match out.iter_mut().find(|w| w[0].gets() == Some(way)) {
                Some(ways) => ways.push(link.clone()),
                None => out.push(vec![link.clone()]),
            }
        }
        for ways in &mut out {
            if ways.iter().any(|l| l.rank() < 9) {
                ways.retain(|l| l.rank() < 9);
            }
            ways.sort_by_key(Link::rank);
        }
        out
    }

    pub fn by(&self) -> String {
        self.authors.iter().map(|a| a.0.as_str()).collect::<Vec<_>>().join(" & ")
    }
}

impl Feed {
    pub fn to(&self, rel: &str) -> Option<&str> {
        self.links.iter().find(|l| l.is(rel) || rel == "previous" && l.is("prev")).map(|l| l.href.as_str())
    }

    fn search(&self) -> Option<&Link> {
        self.links.iter().find(|l| {
            let kind = l.kind.split(';').next().unwrap_or_default();
            l.is("search") && (matches!(kind, "application/opensearchdescription+xml" | "application/atom+xml") || kind == "application/opds+json" && l.templated)
        })
    }

    pub fn can_search(&self) -> bool {
        self.search().is_some()
    }
}

fn is_catalog(kind: &str) -> bool {
    let mut parts = kind.split(';').map(|p| p.trim().to_lowercase());
    match parts.next().as_deref() {
        Some("application/opds+json") => true,
        Some("application/atom+xml") => parts.any(|p| p.replace('"', "") == "profile=opds-catalog"),
        _ => false,
    }
}

/// An address on a page of a catalog. One of the same server is as safe as the page.
fn whole(href: &str, base: &Url) -> String {
    // A template is no address yet.
    let (href, templated) = (href.trim(), href.contains('{'));
    let Ok(mut url) = base.join(href) else { return href.into() };
    if base.scheme() == "https" && url.scheme() == "http" && url.host() == base.host() && url.port() == base.port() {
        let _ = url.set_scheme("https");
    }
    let url = url.to_string();
    if templated { url.replace("%7B", "{").replace("%7D", "}") } else { url }
}

/// The page at an address of a catalog, which may be one of a site that says where its catalog is.
pub fn open(catalog: &Catalog, address: &str) -> Result<Page> {
    let mut address = address.trim().to_owned();
    for _ in 0..3 {
        let (text, base) = text_at(catalog, &address)?;
        match read(&text, &base)? {
            Read::Page(page) => return Ok(page),
            Read::Elsewhere(to) => address = to,
        }
    }
    Err("Invalid OPDS feed URL".into())
}

/// What a catalog finds.
pub fn search(catalog: &Catalog, feed: &Feed, query: &str) -> Result<Page> {
    let link = feed.search().ok_or("This catalog can't be searched")?;
    let address = if link.kind.starts_with("application/opensearchdescription+xml") {
        let (text, base) = text_at(catalog, &link.href)?;
        let doc = Document::parse(&text).map_err(|_| "Invalid search description")?;
        let urls: Vec<Node> = doc.root_element().children().filter(|n| n.tag_name().name() == "Url" && n.attribute("template").is_some()).collect();
        let best = urls.iter().find(|n| n.attribute("type").is_some_and(is_catalog)).or(urls.iter().find(|n| n.attribute("type").is_some_and(|t| t.contains("atom")))).or(urls.first());
        whole(&best.and_then(|n| n.attribute("template")).ok_or("Invalid search description")?.replace("%7B", "{").replace("%7b", "{").replace("%7D", "}").replace("%7d", "}"), &base)
    } else {
        link.href.clone()
    };
    open(catalog, &filled(&address, query))
}

/// A template with the words in: `{searchTerms}`, `{?query,title}`.
fn filled(template: &str, query: &str) -> String {
    let (mut out, mut rest, mut done) = (String::new(), template, false);
    while let Some((before, after)) = rest.split_once('{') {
        let Some((inside, after)) = after.split_once('}') else { break };
        out += before;
        rest = after;
        let (first, names) = match inside.chars().next() {
            Some(c @ ('?' | '&')) => (Some(c), &inside[1..]),
            _ => (None, inside),
        };
        let names: Vec<&str> = names.split(',').map(|n| n.trim_end_matches('?')).collect();
        let term = names.iter().find(|n| ["query", "searchTerms", "q"].contains(n)).or(names.first().filter(|_| first.is_some()));
        match (term, first) {
            (Some(name), Some(sign)) if !done => out += &format!("{sign}{name}={}", encoded(query)),
            (Some(_), None) => out += &encoded(query),
            _ if ["startPage", "startIndex"].contains(&names[0]) => out.push('1'),
            _ if names[0] == "inputEncoding" || names[0] == "outputEncoding" => out += "UTF-8",
            _ if names[0] == "language" && !inside.ends_with('?') => out.push('*'),
            _ => {}
        }
        done |= term.is_some();
    }
    out + rest
}

/// A picture of a catalog.
pub fn picture(catalog: &Catalog, address: &str) -> Result<Vec<u8>> {
    if let Some(inline) = address.strip_prefix("data:") {
        let url = format!("data:{inline}");
        return data_url::DataUrl::process(&url).ok().and_then(|d| d.decode_to_vec().ok()).map(|d| d.0).ok_or("not a picture".into());
    }
    get(catalog, address)?.body_mut().with_config().limit(20 << 20).read_to_vec().map_err(|e| e.to_string())
}


/// What the format of an audiobook in a catalog is called.
pub const AUDIO: &str = "OPDSAUDIO";
const TRACKS: &str = "opdsAudio";

/// The row of an audiobook that is played from its catalog: it goes by where its files are.
pub fn audiobook(catalog: &Catalog, p: &Publication) -> Option<crate::library::Book> {
    let tracks: Vec<Value> = p.links.iter().filter(|l| l.gets().is_some() && !l.href.is_empty()).filter_map(|l| Some(serde_json::json!({ "href": l.href, "title": l.title, "ending": l.sound()? }))).collect();
    if tracks.is_empty() {
        return None;
    }
    let id = catalog.rest.get("contentId").and_then(Value::as_str).unwrap_or(&catalog.id);
    let hash = crate::shared::md5(&serde_json::json!({ "catalogId": id, "tracks": tracks.iter().map(|t| &t["href"]).collect::<Vec<_>>() }).to_string());
    let author = p.authors.iter().map(|a| a.0.as_str()).collect::<Vec<_>>().join(" & ");
    let now = crate::library::now();
    let metadata = serde_json::json!({ "title": p.title, "author": author, "language": p.languages.first().cloned().unwrap_or_default(), TRACKS: { "catalogId": id, "tracks": tracks } });
    Some(crate::library::Book { hash, format: AUDIO.into(), title: p.title.clone(), source_title: Some(p.title.clone()), author, created_at: now, updated_at: now, metadata: Some(metadata), ..Default::default() })
}

/// Such a book has no cover but the catalog's.
pub fn cover_for(library: &crate::library::Shared, catalog: &Catalog, address: &str, hash: &str) -> Result<()> {
    let bytes = picture(catalog, address)?;
    let dir = crate::library::lock(library).book_dir(hash);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let id = crate::library::save_cover(&dir, &bytes);
    crate::library::lock(library).update(hash, |b| b.cover_hash = id);
    Ok(())
}

/// Its files, each as long as it says itself, and what opens them.
pub fn tape(library: &crate::library::Shared, book: &crate::library::Book) -> Result<(Vec<crate::audiobook::player::Track>, crate::audiobook::player::Files)> {
    use crate::{abs::remote::Remote, audiobook::player::{Files, Reel, Track}};
    let of = book.meta(TRACKS).ok_or("This audiobook has no files")?;
    let id = of["catalogId"].as_str().unwrap_or_default();
    // One that is public plays without its catalog, too.
    let catalog = crate::library::lock(library).settings().opds_catalogs.iter().find(|c| c.id == id || c.rest.get("contentId").and_then(Value::as_str) == Some(id)).cloned().unwrap_or_default();
    let parts: Vec<(String, String)> = of["tracks"].as_array().into_iter().flatten().filter_map(|t| Some((t["href"].as_str()?.to_owned(), t["ending"].as_str().unwrap_or_default().to_owned()))).collect();
    let hrefs: Vec<String> = parts.iter().map(|p| p.0.clone()).collect();
    let files: Files = Arc::new(move |i| {
        let (catalog, href) = (catalog.clone(), hrefs[i].clone());
        Ok(Box::new(Remote::open(Arc::new(move |range| get_part(&catalog, &href, Some(range))))?))
    });
    let (mut tracks, mut start) = (Vec::new(), 0.0);
    for (i, (_, ending)) in parts.iter().enumerate() {
        let duration = Reel::open(files(i)?, ending)?.lasts().filter(|d| *d > 0.0).ok_or("Could not read the length of every track in this audiobook")?;
        tracks.push(Track { start, duration, ending: ending.clone() });
        start += duration;
    }
    Ok((tracks, files))
}

/// Gets a book into a folder. Says how much of it is there, 0 to 1, when that is known.
pub fn download(catalog: &Catalog, link: &Link, title: &str, to: &Path, mut done: impl FnMut(f32)) -> Result<PathBuf> {
    let mut answer = get(catalog, &link.href)?;
    let header = |name: &str| answer.headers().get(name).and_then(|v| v.to_str().ok()).unwrap_or_default().to_owned();
    let all: Option<u64> = header("content-length").parse().ok().filter(|n| *n > 0);
    let kind = Link { kind: header("content-type"), ..link.clone() };
    let format = if link.format().is_empty() { kind.format() } else { link.format() };
    if format.is_empty() {
        return Err("This is not a book that can be opened".into());
    }
    fs::create_dir_all(to).map_err(|e| e.to_string())?;
    let name = crate::cloud::safe_name(title);
    let path = to.join(format!("{}.{format}", if name.is_empty() { "book" } else { &name }));
    let mut file = fs::File::create(&path).map_err(|e| e.to_string())?;
    let mut from = answer.body_mut().with_config().limit(4 << 30).reader();
    let (mut buffer, mut sum) = (vec![0; 1 << 16], 0);
    loop {
        let n = io::Read::read(&mut from, &mut buffer).map_err(|e| format!("The download broke off: {e}"))?;
        if n == 0 {
            break;
        }
        io::Write::write_all(&mut file, &buffer[..n]).map_err(|e| e.to_string())?;
        sum += n as u64;
        if let Some(all) = all {
            done((sum as f32 / all as f32).min(1.0));
        }
    }
    if all.is_some_and(|all| sum < all) {
        return Err("The download broke off".into());
    }
    Ok(path)
}

fn text_at(catalog: &Catalog, address: &str) -> Result<(String, Url)> {
    let mut answer = get(catalog, address)?;
    let base = ureq::ResponseExt::get_uri(&answer).to_string();
    let base = Url::parse(&base).or_else(|_| Url::parse(address)).map_err(|_| "Invalid URL format")?;
    let text = answer.body_mut().with_config().limit(32 << 20).read_to_string().map_err(|_| "Failed to load OPDS feed")?;
    Ok((text, base))
}

fn get(catalog: &Catalog, address: &str) -> Result<ureq::http::Response<ureq::Body>> {
    get_part(catalog, address, None)
}

/// These bytes of it, or all.
fn get_part(catalog: &Catalog, address: &str, range: Option<&str>) -> Result<ureq::http::Response<ureq::Body>> {
    let url = Url::parse(address).map_err(|_| "Invalid URL format")?;
    if !["http", "https"].contains(&url.scheme()) {
        return Err("Invalid URL format".into());
    }
    // Names, passwords and headers are for the catalog's own server alone.
    let own = Url::parse(&catalog.url).is_ok_and(|c| c.origin() == url.origin());
    let ask = |sign: Option<String>| {
        let mut ask = web::agent(catalog.allow_self_signed_cert).get(url.as_str()).header("accept", "application/opds+json, application/atom+xml;q=0.9, */*;q=0.8");
        if own {
            for (name, value) in &catalog.custom_headers {
                ask = ask.header(name, value);
            }
        }
        if let Some(range) = range {
            ask = ask.header("range", range);
        }
        if let Some(sign) = sign {
            ask = ask.header("authorization", sign);
        }
        ask.call().map_err(|e| e.to_string())
    };
    let user = catalog.username.as_deref().filter(|u| own && !u.is_empty());
    let password = catalog.password.as_deref().unwrap_or_default();
    let basic = user.map(|u| format!("Basic {}", base64(format!("{u}:{password}").as_bytes())));
    let mut answer = ask(basic)?;
    if answer.status() == 401 && let Some(user) = user {
        let wants = answer.headers().get_all("www-authenticate").iter().filter_map(|v| v.to_str().ok()).find(|v| v.to_lowercase().starts_with("digest")).map(str::to_owned);
        if let Some(wants) = wants {
            let path = &url[url::Position::BeforePath..url::Position::AfterQuery];
            answer = ask(Some(digest(&wants, user, password, path)))?;
        }
    }
    match answer.status().as_u16() {
        200..300 => Ok(answer),
        401 => Err("Authentication required. Please check your username and password.".into()),
        _ => Err(format!("Failed to load OPDS feed: {}", answer.status())),
    }
}

fn base64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// The answer to a server that wants a password's hash, as calibre's does.
fn digest(wants: &str, user: &str, password: &str, path: &str) -> String {
    let hash = |text: String| Md5::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>();
    let part = |name: &str| {
        let lower = wants.to_lowercase();
        let from = lower.match_indices(&format!("{name}=")).map(|m| m.0).find(|&i| i == 0 || [b' ', b','].contains(&wants.as_bytes()[i - 1]))? + name.len() + 1;
        let rest = &wants[from..];
        Some(match rest.strip_prefix('"') {
            Some(rest) => rest.split('"').next().unwrap_or_default(),
            None => rest.split(',').next().unwrap_or_default().trim(),
        })
    };
    let (realm, nonce) = (part("realm").unwrap_or_default(), part("nonce").unwrap_or_default());
    let own = uuid::Uuid::new_v4().simple().to_string();
    let mut ha1 = hash(format!("{user}:{realm}:{password}"));
    if part("algorithm").is_some_and(|a| a.eq_ignore_ascii_case("md5-sess")) {
        ha1 = hash(format!("{ha1}:{nonce}:{own}"));
    }
    let ha2 = hash(format!("GET:{path}"));
    let by_quality = part("qop").is_some_and(|q| q.split(',').any(|q| q.trim() == "auth"));
    let response = if by_quality { hash(format!("{ha1}:{nonce}:00000001:{own}:auth:{ha2}")) } else { hash(format!("{ha1}:{nonce}:{ha2}")) };
    let mut out = format!("Digest username=\"{user}\", realm=\"{realm}\", nonce=\"{nonce}\", uri=\"{path}\", response=\"{response}\"");
    if by_quality {
        out += &format!(", qop=auth, nc=00000001, cnonce=\"{own}\"");
    }
    for name in ["opaque", "algorithm"] {
        if let Some(value) = part(name) {
            out += &if name == "opaque" { format!(", opaque=\"{value}\"") } else { format!(", algorithm={value}") };
        }
    }
    out
}

enum Read {
    Page(Page),
    Elsewhere(String),
}

fn read(text: &str, base: &Url) -> Result<Read> {
    const NOT_ONE: &str = "Invalid OPDS feed URL";
    let text = text.trim_start_matches('\u{feff}').trim_start();
    if !text.starts_with('<') {
        let v: Value = serde_json::from_str(text).map_err(|_| NOT_ONE)?;
        if ["metadata", "links", "publications", "navigation"].iter().all(|k| v[k].is_null()) {
            return Err(NOT_ONE.into());
        }
        // One book's own page.
        if v["publications"].is_null() && v["navigation"].is_null() && v["groups"].is_null() && links2(&v["links"], base).iter().any(|l| l.gets().is_some()) {
            return Ok(Read::Page(Page::Book(publication2(&v, base))));
        }
        return Ok(Read::Page(Page::Feed(feed2(&v, base))));
    }
    let options = || roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let mended;
    let doc = match Document::parse_with_options(text, options()) {
        Ok(doc) => Some(doc),
        Err(_) => {
            mended = mend(text);
            Document::parse_with_options(&mended, options()).ok()
        }
    };
    let root = doc.as_ref().map(|d| d.root_element());
    match root.map(|r| r.tag_name().name()) {
        Some("feed") => Ok(Read::Page(Page::Feed(feed1(root.unwrap(), base)))),
        Some("entry") => Ok(Read::Page(Page::Book(publication1(root.unwrap(), base)))),
        // A site's page, which may say where its catalog is.
        _ => links_of_html(text).into_iter().find(|l| is_catalog(&l.0)).map(|l| Read::Elsewhere(whole(&l.1, base))).ok_or_else(|| NOT_ONE.into()),
    }
}

/// The kinds and addresses of the `<link>`s of a web page.
fn links_of_html(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for tag in text.split('<').filter(|t| t.get(..5).is_some_and(|t| t.eq_ignore_ascii_case("link "))) {
        let tag = tag.split('>').next().unwrap_or_default();
        let of = |name: &str| {
            let from = tag.to_lowercase().find(&format!("{name}="))? + name.len() + 1;
            let rest = tag.get(from..)?;
            let quote = rest.chars().next().filter(|c| ['"', '\''].contains(c));
            Some(match quote { Some(q) => rest[1..].split(q).next()?, None => rest.split_whitespace().next()? }.replace("&amp;", "&").replace("&quot;", "\""))
        };
        if let (Some(kind), Some(href)) = (of("type"), of("href")) {
            out.push((kind, href));
        }
    }
    out
}

/// XML with signs in it that aren't: `&` for itself, and HTML's names of signs.
fn mend(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        out += before;
        rest = after;
        let name = after.split(';').next().filter(|n| n.len() < 10 && n.len() < after.len()).unwrap_or_default();
        let known = ["amp", "lt", "gt", "quot", "apos"].contains(&name) || name.strip_prefix('#').is_some_and(|n| n.strip_prefix('x').map_or(!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()), |n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_hexdigit())));
        let sign = match name { "nbsp" => "\u{a0}", "mdash" => "—", "ndash" => "–", "hellip" => "…", "rsquo" => "’", "lsquo" => "‘", "rdquo" => "”", "ldquo" => "“", "copy" => "©", "eacute" => "é", _ => "" };
        if known {
            out.push('&');
        } else if !sign.is_empty() {
            out += sign;
            rest = &after[name.len() + 1..];
        } else {
            out += "&amp;";
        }
    }
    (out + rest).chars().filter(|&c| c >= ' ' || ['\n', '\t', '\r'].contains(&c)).collect()
}

fn text(n: Node) -> String {
    n.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect::<String>().trim().to_owned()
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| c.tag_name().name() == name)
}

fn child_text(n: Node, name: &str) -> String {
    child(n, name).map(text).unwrap_or_default()
}

fn link1(n: Node, base: &Url) -> Link {
    let of = |name: &str| n.attributes().find(|a| a.name() == name).map(|a| a.value().to_owned());
    let mut rels: Vec<String> = of("rel").unwrap_or_default().split_whitespace().map(str::to_owned).collect();
    if of("activeFacet").as_deref() == Some("true") {
        rels.push("self".into());
    }
    let href = of("href").map(|h| whole(&h, base)).unwrap_or_default();
    Link { rels, templated: href.contains('{'), href, kind: of("type").unwrap_or_default(), title: of("title").unwrap_or_default(), count: of("count").and_then(|c| c.parse().ok()), facet: of("facetGroup").unwrap_or_default() }
}

fn links1(n: Node, base: &Url) -> Vec<Link> {
    n.children().filter(|c| c.tag_name().name() == "link").map(|l| link1(l, base)).collect()
}

/// What an element says, as HTML.
fn html1(n: Node) -> String {
    match n.attribute("type") {
        Some("xhtml") => {
            let source = n.document().input_text();
            let inside: Vec<_> = n.children().map(|c| c.range()).collect();
            inside.first().zip(inside.last()).map(|(a, b)| source[a.start..b.end].to_owned()).unwrap_or_default()
        }
        Some("html") | Some("text/html") => text(n),
        _ => crate::sheet::escape(&text(n)).replace('\n', "<br/>"),
    }
}

fn covers_of(links: &[Link]) -> Vec<String> {
    COVERS.iter().filter_map(|rel| links.iter().find(|l| l.is(rel))).map(|l| l.href.clone()).collect()
}

/// As it is written: a whole number has no point.
fn place_of(at: Option<f64>) -> Option<String> {
    at.filter(|n| n.is_finite() && *n >= 0.0).map(|n| n.to_string())
}

fn series1(entry: Node) -> Option<(String, Option<String>)> {
    let named = |ns: &str, name: &str| entry.children().find(|c| c.tag_name().name() == name && c.tag_name().namespace() == Some(ns)).map(|c| text(c).trim().to_owned()).filter(|t| !t.is_empty());
    const CALIBRE: &str = "http://calibre.kovidgoyal.net/2009/metadata";
    if let Some(name) = named(CALIBRE, "series") {
        return Some((name, place_of(named(CALIBRE, "series_index").and_then(|n| n.parse().ok()))));
    }
    // Some give an address there.
    named("http://purl.org/dc/terms/", "isPartOf").filter(|n| !["http:", "https:", "urn:", "/"].iter().any(|p| n.to_lowercase().starts_with(p))).map(|n| (n, None))
}

fn publication1(entry: Node, base: &Url) -> Publication {
    let links = links1(entry, base);
    let people = entry.children().filter(|c| c.tag_name().name() == "author").map(|a| {
        let name = child_text(a, "name");
        let uri = child_text(a, "uri");
        // Only one that is of the catalog goes on in it: others are of the web.
        let more = links.iter().find(|l| l.is_catalog() && !l.title.is_empty() && l.title.contains(&name)).map(|l| l.href.clone()).or(Some(uri).filter(|u| u.starts_with('/')).map(|u| whole(&u, base)));
        (name.replace('|', ","), more)
    });
    Publication {
        id: child_text(entry, "id"),
        title: child_text(entry, "title"),
        authors: people.filter(|a| !a.0.is_empty()).collect(),
        publisher: child_text(entry, "publisher"),
        updated: child_text(entry, "updated"),
        published: ["issued", "date", "published"].iter().map(|n| child_text(entry, n)).find(|t| !t.is_empty()).unwrap_or_default(),
        languages: Some(child_text(entry, "language")).filter(|l| !l.is_empty()).into_iter().collect(),
        identifier: child_text(entry, "identifier"),
        subjects: entry.children().filter(|c| c.tag_name().name() == "category").filter_map(|c| c.attribute("label").or(c.attribute("term"))).map(str::to_owned).collect(),
        about: child(entry, "content").or(child(entry, "summary")).map(html1).unwrap_or_default(),
        series: series1(entry),
        covers: covers_of(&links),
        links,
        ..Default::default()
    }
}

fn feed1(root: Node, base: &Url) -> Feed {
    let links = links1(root, base);
    let mut groups = vec![Group::default()];
    for entry in root.children().filter(|c| c.tag_name().name() == "entry") {
        let own = links1(entry, base);
        let is_book = own.iter().any(|l| l.gets().is_some() || l.is("http://vaemendis.net/opds-pse/stream"))
            || !own.iter().any(Link::is_catalog) && own.iter().any(|l| COVERS.iter().any(|c| l.is(c)));
        let of = own.iter().find(|l| l.is("http://opds-spec.org/group")).or(own.iter().find(|l| l.is("collection")));
        let k = match of {
            None => 0,
            Some(of) => groups.iter().position(|g| g.all.as_ref() == Some(&of.href)).unwrap_or_else(|| {
                groups.push(Group { title: of.title.clone(), all: Some(of.href.clone()), ..Default::default() });
                groups.len() - 1
            }),
        };
        if is_book {
            groups[k].publications.push(publication1(entry, base));
        } else if let Some(link) = own.iter().find(|l| l.is_catalog()).or(own.first()) {
            let says = child(entry, "summary").or(child(entry, "content")).filter(|n| n.attribute("type").is_none_or(|t| t == "text")).map(text).unwrap_or_default();
            groups[k].navigation.push(Nav::new(child_text(entry, "title"), says, link));
        }
    }
    let mut facets: Vec<(String, Vec<Link>)> = Vec::new();
    for link in links.iter().filter(|l| l.is("http://opds-spec.org/facet")) {
        match facets.iter_mut().find(|f| f.0 == link.facet) {
            Some(f) => f.1.push(link.clone()),
            None => facets.push((link.facet.clone(), vec![link.clone()])),
        }
    }
    Feed { title: child_text(root, "title"), subtitle: child_text(root, "subtitle"), groups, facets, links }
}

/// A text there, in one language or in several.
fn said(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Object(m) if m.contains_key("name") => said(&m["name"]),
        Value::Object(m) => m.get("en").or(m.values().next()).map(said).unwrap_or_default(),
        _ => String::new(),
    }
}

fn many(v: &Value) -> Vec<&Value> {
    match v {
        Value::Array(all) => all.iter().collect(),
        Value::Null => Vec::new(),
        one => vec![one],
    }
}

fn links2(v: &Value, base: &Url) -> Vec<Link> {
    many(v).into_iter().map(|l| Link {
        rels: many(&l["rel"]).into_iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        href: l["href"].as_str().map(|h| whole(h, base)).unwrap_or_default(),
        kind: l["type"].as_str().unwrap_or_default().into(),
        title: said(&l["title"]),
        count: l["properties"]["numberOfItems"].as_u64(),
        facet: String::new(),
        templated: l["templated"].as_bool().unwrap_or(false),
    }).collect()
}

fn publication2(v: &Value, base: &Url) -> Publication {
    let m = &v["metadata"];
    let names = |v: &Value| many(v).into_iter().map(said).filter(|n| !n.is_empty()).collect::<Vec<_>>();
    let mut images: Vec<(&Value, u64)> = many(&v["images"]).into_iter().map(|i| (i, i["width"].as_u64().unwrap_or(0))).collect();
    images.sort_by_key(|i| std::cmp::Reverse(i.1));
    Publication {
        id: m["identifier"].as_str().or(m["id"].as_str()).unwrap_or_default().into(),
        title: said(&m["title"]),
        subtitle: said(&m["subtitle"]),
        authors: many(&m["author"]).into_iter().map(|a| (said(a), links2(&a["links"], base).into_iter().find(Link::is_catalog).map(|l| l.href))).filter(|a| !a.0.is_empty()).collect(),
        publisher: names(&m["publisher"]).join(", "),
        published: m["published"].as_str().unwrap_or_default().into(),
        updated: m["modified"].as_str().unwrap_or_default().into(),
        languages: many(&m["language"]).into_iter().filter_map(Value::as_str).map(str::to_owned).collect(),
        identifier: m["identifier"].as_str().unwrap_or_default().into(),
        subjects: names(&m["subject"]),
        about: said(&m["description"]),
        series: many(&m["belongsTo"]["series"]).first().map(|s| (said(s).trim().to_owned(), place_of(s["position"].as_f64().or(s["position"].as_str().and_then(|p| p.trim().parse().ok()))))).filter(|s| !s.0.is_empty()),
        links: links2(&v["links"], base),
        covers: images.into_iter().filter_map(|i| i.0["href"].as_str()).map(|h| whole(h, base)).collect(),
    }
}

fn group2(v: &Value, base: &Url) -> Group {
    let links = links2(&v["links"], base);
    Group {
        title: said(&v["metadata"]["title"]),
        all: links.iter().find(|l| l.is("self")).or(links.first()).map(|l| l.href.clone()),
        navigation: many(&v["navigation"]).into_iter().zip(links2(&v["navigation"], base)).map(|(_, l)| Nav::new(l.title.clone(), String::new(), &l)).collect(),
        publications: many(&v["publications"]).into_iter().map(|p| publication2(p, base)).collect(),
    }
}

fn feed2(v: &Value, base: &Url) -> Feed {
    let own = Group { title: String::new(), all: None, ..group2(v, base) };
    Feed {
        title: said(&v["metadata"]["title"]),
        subtitle: said(&v["metadata"]["subtitle"]),
        groups: std::iter::once(own).chain(many(&v["groups"]).into_iter().map(|g| group2(g, base))).collect(),
        facets: many(&v["facets"]).into_iter().map(|f| (said(&f["metadata"]["title"]), links2(&f["links"], base))).collect(),
        links: links2(&v["links"], base),
    }
}

// New books of the catalogs whose reader wants them.

/// What is known of a catalog's books: `OPDS/<id>.json`, as Readest keeps it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Known {
    pub catalog_id: String,
    pub last_checked_at: u64,
    /// Those that were had, or given up.
    known_entry_ids: Vec<String>,
    pub failed_entries: Vec<Missed>,
    /// When its catalog last changed what was had, as of then.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    entry_updated: BTreeMap<String, String>,
    /// Those that were there when the catalog was opened last; none before it was looked at for the first time.
    #[serde(skip_serializing_if = "Option::is_none")]
    seen_entry_ids: Option<Vec<String>>,
    #[serde(rename = "seenURL", skip_serializing_if = "Option::is_none")]
    seen_url: Option<String>,
    pub new_entry_ids: Vec<String>,
    #[serde(flatten)]
    rest: serde_json::Map<String, Value>,
}

/// A book that couldn't be had.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Missed {
    pub entry_id: String,
    pub href: String,
    pub title: String,
    pub attempts: u32,
    pub last_attempt_at: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    updated: Option<String>,
    /// It was had before, and was to be again.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    update: bool,
    #[serde(flatten)]
    rest: serde_json::Map<String, Value>,
}

/// What a catalog does with new books.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum News {
    Off,
    Show,
    Download,
}

impl Catalog {
    pub fn news(&self) -> News {
        let is = |name: &str| self.rest.get(name).and_then(Value::as_bool).unwrap_or(false);
        if is("autoDownload") { News::Download } else if is("showNew") { News::Show } else { News::Off }
    }

    /// Whether a book is had again when the catalog changed it.
    pub fn gets_updates(&self) -> bool {
        self.rest.get("redownloadUpdated").and_then(Value::as_bool).unwrap_or(false)
    }

    pub fn set_updates(&mut self, on: bool) {
        self.rest.insert("redownloadUpdated".into(), on.into());
    }

    pub fn set_news(&mut self, news: News) {
        // Off is written down, too: what isn't there keeps its old value on the server.
        self.rest.insert("autoDownload".into(), (news == News::Download).into());
        self.rest.insert("showNew".into(), (news == News::Show).into());
    }
}

/// This many books are remembered of a catalog; so often one is tried; and so many pages of a feed, deep in it, and in all are read.
const REMEMBERED: usize = 2000;
const TRIES: u32 = 3;
const PAGES: (usize, usize, usize) = (5, 5, 50);

fn known_at(library: &Path, id: &str) -> PathBuf {
    library.join("OPDS").join(format!("{}.json", crate::cloud::safe_name(id)))
}

pub fn known(library: &Path, id: &str) -> Known {
    crate::library::load(&known_at(library, id)).ok().flatten().unwrap_or_default()
}

fn keep(library: &Path, id: &str, mut known: Known) -> Result<()> {
    known.catalog_id = id.to_owned();
    let extra = known.known_entry_ids.len().saturating_sub(REMEMBERED);
    known.known_entry_ids.drain(..extra);
    if known.entry_updated.len() > REMEMBERED {
        let there: HashSet<&String> = known.known_entry_ids.iter().collect();
        known.entry_updated.retain(|id, _| there.contains(id));
    }
    fs::create_dir_all(library.join("OPDS")).map_err(|e| e.to_string())?;
    crate::library::store(&known_at(library, id), &known)
}

/// The reader opened the catalog: what was new there isn't any more.
pub fn saw(library: &Path, id: &str) {
    let mut known = known(library, id);
    if !known.new_entry_ids.is_empty() {
        let new = std::mem::take(&mut known.new_entry_ids);
        known.seen_entry_ids.get_or_insert_default().extend(new);
        let _ = keep(library, id, known); // Else it stays new.
    }
}

/// What failed is tried anew at once, or not at all any more.
pub fn settle(library: &Path, id: &str, again: bool, which: Option<&str>) {
    let mut known = known(library, id);
    let (chosen, mut left): (Vec<Missed>, Vec<Missed>) = std::mem::take(&mut known.failed_entries).into_iter().partition(|m| which.is_none_or(|w| w == m.entry_id));
    if again {
        left.extend(chosen.into_iter().map(|m| Missed { last_attempt_at: 0, ..m }));
    } else {
        known.known_entry_ids.extend(chosen.into_iter().map(|m| m.entry_id));
    }
    known.failed_entries = left;
    let _ = keep(library, id, known); // Else it is still there.
}

/// A book of a catalog, the file it is had by, and when it was changed.
type Offer = (String, String, Link, String);

/// Only what can be had without a word, and opened. One without a name goes by its address.
fn offers(feed: &Feed) -> impl Iterator<Item = Offer> + '_ {
    feed.groups.iter().flat_map(|g| &g.publications).filter_map(|p| {
        let free = |open: bool| p.links.iter().filter(move |l| l.is(&format!("{ACQUISITION}/open-access")) || !open && l.is(ACQUISITION)).filter(|l| !l.href.is_empty() && !l.format().is_empty()).min_by_key(|l| l.rank());
        let link = free(true).or(free(false))?.clone();
        Some((if p.id.is_empty() { link.href.clone() } else { p.id.clone() }, if p.title.is_empty() { "Untitled".into() } else { p.title.clone() }, link, p.updated.clone()))
    })
}

/// Where a catalog has its newest books, if it says so: by what a link is, what it is called, or how its address looks.
fn newest(feed: &Feed) -> Option<String> {
    static TITLE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(newest|new\s+(?:books|titles|releases?|additions?)|recently\s+added|recent|latest|most\s+recent|by\s+date)\b").expect("a pattern"));
    static HREF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)(?:sort_order=release_date|sort=(?:new|date|added|date_added|recent|release_date|release_date_desc)|\b(?:new[-_]?releases?|newest|recently[-_]?added|by[-_]?date)\b|/new(?:[/?#]|$))").expect("a pattern"));
    let ways = || feed.links.iter().map(|l| (l.is("http://opds-spec.org/sort/new"), &l.title, &l.href)).chain(feed.groups.iter().flat_map(|g| &g.navigation).map(|n| (n.newest, &n.title, &n.href))).filter(|w| !w.2.is_empty());
    ways().find(|w| w.0).or_else(|| ways().find(|w| TITLE.is_match(w.1))).or_else(|| ways().find(|w| HREF.is_match(w.2))).map(|w| w.2.clone())
}

/// Whether a book was changed since it was had. One of which that isn't known counts from now on.
fn changed(all: &mut Known, id: &str, updated: &str) -> bool {
    let when = |text: &str| text.parse::<jiff::Timestamp>().ok().or_else(|| text.get(..10)?.parse::<jiff::civil::Date>().ok()?.to_zoned(jiff::tz::TimeZone::UTC).ok().map(|z| z.timestamp()));
    let Some(now) = when(updated) else { return false };
    match all.entry_updated.get(id).and_then(|u| when(u)) {
        Some(before) => now > before,
        None => {
            all.entry_updated.insert(id.to_owned(), updated.to_owned());
            false
        }
    }
}

/// The books of a catalog that are wanted: of its feed of new ones, or of all the folders in it. `whole`: a page that can't be
/// read is no end of the list.
fn look(address: &str, wanted: &mut dyn FnMut(&Offer) -> bool, whole: bool, open: &dyn Fn(&str) -> Result<Feed>) -> Result<Vec<Offer>> {
    let mut start = open(address)?;
    let mut seen = HashSet::from([address.to_owned()]);
    let by_folder = match newest(&start) {
        Some(at) => {
            if seen.insert(at.clone()) {
                match open(&at) {
                    Ok(feed) if feed.groups.iter().any(|g| !g.publications.is_empty()) => start = feed,
                    Err(e) if whole => return Err(e),
                    _ => {}
                }
            }
            false
        }
        None => true,
    };
    let (mut out, mut had, mut asked) = (Vec::new(), HashSet::new(), 1);
    let mut next = VecDeque::from([(Some(start), String::new(), 0, 1)]);
    while let Some((feed, at, depth, page)) = next.pop_front() {
        let feed = match feed {
            Some(feed) => feed,
            None if asked >= PAGES.2 => break,
            None => {
                asked += 1;
                match open(&at) {
                    Ok(feed) => feed,
                    Err(e) if whole && page > 1 => return Err(e),
                    Err(_) => continue,
                }
            }
        };
        out.extend(offers(&feed).filter(|o| !had.contains(&o.0) && wanted(o)).collect::<Vec<_>>());
        had.extend(out.iter().map(|o| o.0.clone()));
        if let Some(more) = feed.to("next").filter(|_| page < PAGES.0) && seen.insert(more.to_owned()) {
            next.push_back((None, more.to_owned(), depth, page + 1));
        }
        if by_folder && depth < PAGES.1 {
            for nav in feed.groups.iter().flat_map(|g| &g.navigation).filter(|n| n.deeper && seen.insert(n.href.clone())) {
                next.push_back((None, nav.href.clone(), depth + 1, 1));
            }
        }
    }
    Ok(out)
}

/// Looks for new books in a catalog. It counts them, or gets them, and gives each to the library before it is known to be there: so
/// none is lost if the app goes meanwhile. How many came.
pub fn check(library: &Path, catalog: &Catalog, mut add: impl FnMut(&Path) -> Result<()>) -> Result<usize> {
    let open = |address: &str| match open(catalog, address)? {
        Page::Feed(feed) => Ok(feed),
        Page::Book(book) => Ok(Feed { groups: vec![Group { publications: vec![book], ..Default::default() }], ..Default::default() }),
    };
    checked(library, catalog, &open, &mut |link, title| {
        let to = std::env::temp_dir().join(format!("readest-{}", crate::library::id()));
        let done = download(catalog, link, title, &to, |_| {}).and_then(|file| add(&file));
        let _ = fs::remove_dir_all(to); // The system clears it at last.
        done
    })
}

fn checked(library: &Path, catalog: &Catalog, open: &dyn Fn(&str) -> Result<Feed>, get: &mut dyn FnMut(&Link, &str) -> Result<()>) -> Result<usize> {
    let mut all = known(library, &catalog.id);
    let now = crate::library::now();
    if catalog.news() != News::Download {
        let there: Vec<String> = look(&catalog.url, &mut |_| true, true, open)?.into_iter().map(|o| o.0).collect();
        // The reader may have opened it meanwhile. What a catalog has when it is first looked at isn't new.
        all = known(library, &catalog.id);
        let before = all.seen_entry_ids.take().filter(|_| all.seen_url.as_deref() == Some(&catalog.url)).unwrap_or_else(|| there.clone());
        let seen: HashSet<&String> = before.iter().chain(&all.known_entry_ids).collect();
        let (old, new): (Vec<String>, Vec<String>) = there.iter().cloned().partition(|id| seen.contains(id));
        let mut gone: Vec<String> = seen.into_iter().filter(|id| !there.contains(id)).cloned().collect();
        gone.sort();
        gone.truncate(REMEMBERED);
        gone.extend(old);
        let count = new.len();
        (all.last_checked_at, all.new_entry_ids, all.seen_entry_ids, all.seen_url) = (now, new, Some(gone), Some(catalog.url.clone()));
        keep(library, &catalog.id, all)?;
        return Ok(count);
    }
    let again = catalog.gets_updates();
    if !again {
        // What failed to come again isn't wanted any more.
        let (dropped, left) = std::mem::take(&mut all.failed_entries).into_iter().partition::<Vec<_>, _>(|m| m.update);
        all.failed_entries = left;
        for m in dropped {
            if !all.known_entry_ids.contains(&m.entry_id) {
                all.known_entry_ids.push(m.entry_id);
            }
        }
    }
    let known: HashSet<String> = all.known_entry_ids.iter().cloned().collect();
    let found = look(&catalog.url, &mut |o| !known.contains(&o.0) || again && changed(&mut all, &o.0, &o.3), false, open);
    let waits = |m: &Missed| m.attempts >= TRIES || now.saturating_sub(m.last_attempt_at) < 60_000 << m.attempts;
    let mut wanted: Vec<Offer> = found.as_ref().map(|f| f.iter().filter(|o| !all.failed_entries.iter().any(|m| m.entry_id == o.0 && waits(m))).cloned().collect()).unwrap_or_default();
    for m in all.failed_entries.iter().filter(|m| !waits(m)) {
        if !wanted.iter().any(|w| w.0 == m.entry_id) {
            wanted.push((m.entry_id.clone(), m.title.clone(), Link { href: m.href.clone(), ..Default::default() }, m.updated.clone().unwrap_or_default()));
        }
    }
    let mut count = 0;
    for (id, title, link, updated) in wanted {
        let before = all.failed_entries.iter().position(|m| m.entry_id == id).map(|i| all.failed_entries.remove(i));
        let (attempts, had) = (before.as_ref().map_or(0, |m| m.attempts) + 1, known.contains(&id) || before.is_some_and(|m| m.update));
        let got = get(&link, &title);
        count += got.is_ok() as usize;
        match got {
            Err(_) if attempts < TRIES => all.failed_entries.push(Missed { entry_id: id, href: link.href, title, attempts, updated: Some(updated).filter(|u| !u.is_empty()), update: had, last_attempt_at: crate::library::now(), ..Default::default() }),
            _ => {
                if !updated.is_empty() {
                    all.entry_updated.insert(id.clone(), updated);
                }
                if !known.contains(&id) {
                    all.known_entry_ids.push(id);
                }
            }
        }
        keep(library, &catalog.id, all.clone())?;
    }
    all.last_checked_at = now;
    keep(library, &catalog.id, all)?;
    found.map(|_| count)
}

#[cfg(test)]
mod tests {
    use super::*;

    const ONE: &str = r#"<feed xmlns="http://www.w3.org/2005/Atom" xmlns:opds="http://opds-spec.org/2010/catalog" xmlns:thr="http://purl.org/syndication/thread/1.0">
      <title>Books &nbsp;&amp; more</title><link rel="next" href="?page=2" type="application/atom+xml"/>
      <link rel="search" type="application/atom+xml" href="/find?q={searchTerms}"/>
      <link rel="http://opds-spec.org/facet" href="/new" title="New" opds:facetGroup="Order" opds:activeFacet="true"/>
      <entry><title>By author</title><link href="authors" type="application/atom+xml;profile=opds-catalog" thr:count="12"/><content type="text">All of them</content></entry>
      <entry><title>Alice</title><author><name>Carroll| Lewis</name></author><content type="xhtml"><div>A <b>girl</b></div></content>
        <link rel="http://opds-spec.org/image/thumbnail" href="/small.png"/><link rel="http://opds-spec.org/image" href="/large.png"/>
        <link rel="http://opds-spec.org/acquisition" type="application/pdf" href="/a.pdf"/><link rel="http://opds-spec.org/acquisition" type="application/epub+zip" href="http://books.test/a.epub"/></entry>
    </feed>"#;

    #[test]
    fn a_catalog_is_read() {
        let base = Url::parse("https://books.test/opds/").unwrap();
        let Ok(Read::Page(Page::Feed(feed))) = read(ONE, &base) else { panic!() };
        assert_eq!((feed.title.as_str(), feed.to("next"), feed.can_search()), ("Books \u{a0}& more", Some("https://books.test/opds/?page=2"), true));
        assert_eq!((feed.facets[0].0.as_str(), feed.facets[0].1[0].is_on()), ("Order", true));
        let main = &feed.groups[0];
        assert_eq!(main.navigation[0], Nav { title: "By author".into(), says: "All of them".into(), href: "https://books.test/opds/authors".into(), count: Some(12), newest: false, deeper: true });
        let alice = &main.publications[0];
        assert_eq!((alice.by().as_str(), alice.about.as_str(), alice.covers[0].as_str()), ("Carroll, Lewis", "<div>A <b>girl</b></div>", "https://books.test/large.png"));
        // The best format first, and as safe as the page.
        let ways = alice.ways();
        assert_eq!((ways.len(), ways[0][0].label().as_str(), ways[0][0].href.as_str(), ways[0].len()), (1, "Download EPUB", "https://books.test/a.epub", 2));
    }

    #[test]
    fn the_newer_kind_is_read_too() {
        let two = r#"{"metadata":{"title":{"en":"Shelf"}},"links":[{"rel":"search","href":"/s{?query,title}","type":"application/opds+json","templated":true}],
          "groups":[{"metadata":{"title":"New"},"links":[{"rel":"self","href":"/new"}],"publications":[{"metadata":{"title":"Emma","author":[{"name":"Austen"}],"language":"en"},
          "links":[{"rel":"http://opds-spec.org/acquisition/open-access","href":"e.epub","type":"application/epub+zip"}],"images":[{"href":"s.jpg","width":10},{"href":"l.jpg","width":90}]}]}]}"#;
        let Ok(Read::Page(Page::Feed(feed))) = read(two, &Url::parse("http://x.test/").unwrap()) else { panic!() };
        assert_eq!((feed.title.as_str(), feed.groups[1].title.as_str(), feed.groups[1].publications[0].covers[0].as_str()), ("Shelf", "New", "http://x.test/l.jpg"));
        assert_eq!(feed.groups[1].publications[0].ways()[0][0].label(), "Open Access");
        assert_eq!(filled(&feed.search().unwrap().href, "a b"), "http://x.test/s?query=a%20b");
        assert_eq!(filled("http://x/?q={searchTerms}&p={startPage?}&l={language?}", "é"), "http://x/?q=%C3%A9&p=1&l=");
        let page = r#"<!DOCTYPE html><html><head><link rel="alternate" type="application/atom+xml;profile=opds-catalog" href="/opds"></head><body>x<br></body></html>"#;
        assert!(matches!(read(page, &Url::parse("http://x.test/").unwrap()), Ok(Read::Elsewhere(to)) if to == "http://x.test/opds"));
    }

    #[test]
    fn a_password_is_only_sent_as_a_hash() {
        let sent = digest(r#"Digest realm="testrealm@host.com", nonce="dcd98b7102dd2f0e8b11d0f600bfb0c093", opaque="5ccc""#, "Mufasa", "Circle Of Life", "/dir/index.html");
        assert!(sent.contains("response=\"670fd8c2df070c60b045671b8b24ff02\""), "{sent}");
        assert!(sent.contains("opaque=\"5ccc\"") && !sent.contains("Circle"));
    }

    /// A shelf of feeds: the first is a root with two folders, the second of which has two pages.
    fn shelf(address: &str, extra: &str) -> Result<Feed> {
        let book = |n: &str| format!(r#"<entry><id>{n}</id><title>Book {n}</title><link rel="http://opds-spec.org/acquisition" type="application/epub+zip" href="/{n}.epub"/></entry>"#);
        let folder = |to: &str, rel: &str| format!(r#"<entry><title>{to}</title><link rel="{rel}" type="application/atom+xml;profile=opds-catalog" href="/{to}"/></entry>"#);
        let inside = match address.rsplit('/').next().unwrap() {
            "root" => folder("a", "subsection") + &folder("root", "up") + &folder("b", "subsection"),
            "a" => book("1") + r#"<entry><id>9</id><title>Dear</title><link rel="http://opds-spec.org/acquisition/buy" type="application/epub+zip" href="/9.epub"/></entry>"#,
            "b" => book("2") + r#"<link rel="next" type="application/atom+xml" href="/c"/>"#,
            "c" => book("3") + extra,
            "gone" => return Err("gone".into()),
            _ => unreachable!("{address}"),
        };
        match read(&format!(r#"<feed xmlns="http://www.w3.org/2005/Atom">{inside}</feed>"#), &Url::parse(address).unwrap())? {
            Read::Page(Page::Feed(feed)) => Ok(feed),
            _ => Err("no feed".into()),
        }
    }

    #[test]
    fn new_books_are_told_and_had() {
        let dir = std::env::temp_dir().join(format!("readest-news-{}", std::process::id()));
        let mut catalog = Catalog { id: "one".into(), url: "https://books.test/root".into(), ..Default::default() };
        assert_eq!(catalog.news(), News::Off);
        // What is there at first isn't new, what comes later is until the catalog is opened.
        catalog.set_news(News::Show);
        let mut none = |_: &Link, _: &str| -> Result<()> { unreachable!() };
        let more = r#"<entry><id>4</id><title>Four</title><link rel="http://opds-spec.org/acquisition/open-access" type="application/epub+zip" href="/4.epub"/></entry>"#;
        assert_eq!(checked(&dir, &catalog, &|a| shelf(a, ""), &mut none), Ok(0));
        assert_eq!(checked(&dir, &catalog, &|a| shelf(a, more), &mut none), Ok(1));
        assert_eq!(known(&dir, "one").new_entry_ids, ["4"]);
        saw(&dir, "one");
        assert_eq!(checked(&dir, &catalog, &|a| shelf(a, more), &mut none), Ok(0));
        // Each is got once; what fails is tried later, and in the end no more.
        catalog.set_news(News::Download);
        let mut asked = Vec::new();
        let mut get = |link: &Link, title: &str| {
            asked.push(title.to_owned());
            if link.href.ends_with("/2.epub") { Err("broken".into()) } else { Ok(()) }
        };
        assert_eq!(checked(&dir, &catalog, &|a| shelf(a, ""), &mut get), Ok(2));
        assert_eq!(checked(&dir, &catalog, &|a| shelf(a, ""), &mut get), Ok(0));
        settle(&dir, "one", true, None);
        assert_eq!(checked(&dir, &catalog, &|a| shelf(a, ""), &mut get), Ok(0));
        settle(&dir, "one", false, Some("2"));
        assert_eq!(checked(&dir, &catalog, &|a| shelf(a, more), &mut get), Ok(1));
        assert_eq!((asked.join(","), known(&dir, "one").failed_entries.len()), ("Book 1,Book 2,Book 3,Book 2,Four".into(), 0));
        // What was changed there since is had again, if that is wanted: counted from when it is first seen with a date.
        let four = |day: &str| more.replace("</id>", &format!("</id><updated>2026-01-{day}T00:00:00Z</updated>"));
        catalog.set_updates(true);
        for (day, count) in [("05", 0), ("05", 0), ("04", 0), ("06", 1), ("06", 0)] {
            assert_eq!(checked(&dir, &catalog, &|a| shelf(a, &four(day)), &mut |_, title| { assert_eq!(title, "Four"); Ok(()) }), Ok(count), "{day}");
        }
        catalog.set_updates(false);
        assert_eq!(checked(&dir, &catalog, &|a| shelf(a, &four("07")), &mut none), Ok(0));
        // A catalog that can't be read says so, and what is known stays.
        catalog.url = "https://books.test/gone".into();
        assert!(checked(&dir, &catalog, &|a| shelf(a, ""), &mut none).is_err() && known(&dir, "one").known_entry_ids.len() == 4);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_feed_of_the_newest_is_taken() {
        let of = |title: &str, href: &str, rel: &str| {
            let feed = format!(r#"<feed xmlns="http://www.w3.org/2005/Atom"><entry><title>All</title><link type="application/atom+xml;profile=opds-catalog" href="/all"/></entry><entry><title>{title}</title><link rel="{rel}" type="application/atom+xml;profile=opds-catalog" href="{href}"/></entry></feed>"#);
            match read(&feed, &Url::parse("https://books.test/").unwrap()) { Ok(Read::Page(Page::Feed(feed))) => newest(&feed), _ => None }
        };
        assert_eq!([of("X", "/x", "http://opds-spec.org/sort/new"), of("Recently Added", "/y", ""), of("Z", "/opds/new", ""), of("News of the world", "/w", "")].map(|a| a.is_some()), [true, true, true, false]);
    }
}
