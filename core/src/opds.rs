//! Catalogs of books on the web (OPDS 1 in XML, OPDS 2 in JSON), read as Readest does (foliate-js/opds.js, app/opds/utils).

use crate::{
    Result,
    web::{self, Headers, encoded},
};
use md5::{Digest, Md5};
use roxmltree::{Document, Node};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{fs, io, path::{Path, PathBuf}};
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
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Publication {
    pub title: String,
    pub subtitle: String,
    /// Names, and where there is more of them.
    pub authors: Vec<(String, Option<String>)>,
    pub publisher: String,
    pub published: String,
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
    /// The ways to get it, by kind, each with its best format first.
    pub fn ways(&self) -> Vec<Vec<Link>> {
        let mut out: Vec<Vec<Link>> = Vec::new();
        for link in self.links.iter().filter(|l| !l.href.is_empty()) {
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
        title: child_text(entry, "title"),
        authors: people.filter(|a| !a.0.is_empty()).collect(),
        publisher: child_text(entry, "publisher"),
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
            groups[k].navigation.push(Nav { title: child_text(entry, "title"), says, href: link.href.clone(), count: link.count });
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
        title: said(&m["title"]),
        subtitle: said(&m["subtitle"]),
        authors: many(&m["author"]).into_iter().map(|a| (said(a), links2(&a["links"], base).into_iter().find(Link::is_catalog).map(|l| l.href))).filter(|a| !a.0.is_empty()).collect(),
        publisher: names(&m["publisher"]).join(", "),
        published: m["published"].as_str().unwrap_or_default().into(),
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
        navigation: many(&v["navigation"]).into_iter().zip(links2(&v["navigation"], base)).map(|(_, l)| Nav { title: l.title, says: String::new(), href: l.href, count: l.count }).collect(),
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
        assert_eq!(main.navigation[0], Nav { title: "By author".into(), says: "All of them".into(), href: "https://books.test/opds/authors".into(), count: Some(12) });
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
}
