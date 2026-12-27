//! A feed as a book, a chapter for each article (Readest's services/rss). There is no file of it: what was read of the feed is
//! kept beside the book's settings, and every device makes the same book of the feed's address. An article keeps its number
//! for good, so that places and highlights stay where they are as more come.

use crate::{
    Result,
    epub::{self, Kind, Made, MadeItem, Metadata, TocItem},
    formats::{html::{escape, file_as_id, readable, sanitized}, language_of},
    library::{Book, load, lock, now, store},
    web,
};
use md5::{Digest, Md5};
use regex::{Captures, Regex};
use serde::{Deserialize, Serialize};
use std::{collections::{HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::{LazyLock, Mutex}};
use url::Url;

/// What the articles are, in the place of the book's file.
pub const FILE: &str = "feed-manifest.json";
/// An article that is shorter than this in the feed is only the beginning of it.
const WHOLE: usize = 200;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Article {
    id: String,
    slot: u64,
    title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    author: Option<String>,
    link: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    published_at: Option<String>,
    read: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Manifest {
    feed_url: String,
    title: String,
    entries: Vec<Article>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_fetched_at: Option<u64>,
}

/// A feed as it was read: its articles, and what it has of their text.
#[derive(Debug, Default)]
struct Feed {
    title: String,
    items: Vec<(Article, String)>,
}

pub(crate) fn digest(text: &str) -> String {
    Md5::digest(text).iter().map(|b| format!("{b:02x}")).collect()
}

fn get(url: &str) -> Result<(String, Url)> {
    let asked = Url::parse(url).ok().filter(|u| ["http", "https"].contains(&u.scheme())).ok_or_else(|| format!("Invalid URL: {url}"))?;
    let mut answer = web::agent(false).get(asked.as_str()).call().map_err(|e| e.to_string())?;
    if !answer.status().is_success() {
        return Err(format!("Failed to fetch feed: {}", answer.status()));
    }
    let at = Url::parse(&ureq::ResponseExt::get_uri(&answer).to_string()).unwrap_or(asked);
    let said = answer.headers().get("content-type").and_then(|t| t.to_str().ok()).unwrap_or_default().to_owned();
    let bytes = answer.body_mut().with_config().limit(5 << 20).read_to_vec().map_err(|e| e.to_string())?;
    Ok((letters(&said, &bytes).map_or_else(|| epub::decode(&bytes), |l| l.decode(&bytes).0.into_owned()), at))
}

/// Old pages are in the letters of their country, and say so in the answer or at their beginning.
pub(crate) fn letters(said: &str, bytes: &[u8]) -> Option<&'static encoding_rs::Encoding> {
    static LETTERS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)charset\s*=\s*["']?([\w-]+)"#).expect("a pattern"));
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]);
    [said, &*start].iter().find_map(|t| encoding_rs::Encoding::for_label(LETTERS.captures(t)?[1].as_bytes()))
}

/// A picture on the web, if it is there.
/// The same of an address that may be none.
pub fn picture_at(url: &str) -> Option<Vec<u8>> {
    picture(&Url::parse(url).ok()?)
}

pub(crate) fn picture(url: &Url) -> Option<Vec<u8>> {
    let mut answer = web::agent(false).get(url.as_str()).call().ok()?;
    answer.status().is_success().then(|| answer.body_mut().with_config().limit(16 << 20).read_to_vec().ok()).flatten()
}

/// As JavaScript writes a date, if it is one.
fn date(text: &str) -> Option<String> {
    let text = text.trim();
    let at = jiff::fmt::rfc2822::DateTimeParser::new().relaxed_weekday(true).parse_timestamp(text).ok()
        .or_else(|| text.parse::<jiff::Timestamp>().ok())
        .or_else(|| Some(text.parse::<jiff::civil::Date>().ok()?.to_zoned(jiff::tz::TimeZone::UTC).ok()?.timestamp()))?;
    Some(at.strftime("%Y-%m-%dT%H:%M:%S.%3fZ").to_string())
}

type Node<'a> = roxmltree::Node<'a, 'a>;

/// The first one of a name in it, however deep.
fn first<'a>(n: Node<'a>, name: &str) -> Option<Node<'a>> {
    n.descendants().skip(1).find(|d| d.tag_name().name() == name)
}

fn text(n: Option<Node>) -> String {
    n.map(|n| n.descendants().filter(|d| d.is_text()).filter_map(|d| d.text()).collect::<String>().trim().to_owned()).unwrap_or_default()
}

fn parse(raw: &str) -> Result<Feed> {
    let raw = raw.trim_start_matches('\u{feff}').trim_start();
    let strange = || "Unrecognized feed format".to_owned();
    let some = |t: String| Some(t).filter(|t| !t.is_empty());
    let titled = |t: String| if t.is_empty() { "Untitled feed".into() } else { t };
    if raw.starts_with('{') {
        let doc: serde_json::Value = serde_json::from_str(raw).map_err(|_| strange())?;
        let of = |v: &serde_json::Value| v.as_str().map(str::to_owned).unwrap_or_default();
        let items = doc["items"].as_array().ok_or_else(strange)?.iter().map(|i| {
            let link = of(&i["url"]);
            let id = i["id"].as_str().map(str::to_owned).or(i["id"].as_number().map(|n| n.to_string())).unwrap_or_else(|| link.clone());
            let author = some(of(&i["author"]["name"])).or(some(of(&i["authors"][0]["name"])));
            (Article { id, title: of(&i["title"]), link, author, published_at: date(&of(&i["date_published"])), ..Article::default() }, of(&i["content_html"]))
        });
        return Ok(Feed { title: titled(of(&doc["title"])), items: items.collect() });
    }
    let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
    let doc = roxmltree::Document::parse_with_options(raw, options).map_err(|_| strange())?;
    let root = doc.root();
    if let Some(feed) = first(root, "feed") {
        let entries = feed.descendants().filter(|d| d.tag_name().name() == "entry").map(|e| {
            let links: Vec<Node> = e.descendants().filter(|d| d.tag_name().name() == "link").collect();
            let link = links.iter().find(|l| l.attribute("rel").unwrap_or("alternate") == "alternate").or(links.first()).and_then(|l| l.attribute("href")).unwrap_or_default().trim().to_owned();
            let id = some(text(first(e, "id"))).unwrap_or_else(|| link.clone());
            let at = some(text(first(e, "updated"))).unwrap_or_else(|| text(first(e, "published")));
            let author = first(e, "author").and_then(|a| some(text(first(a, "name"))));
            (Article { id, title: text(first(e, "title")), link, author, published_at: date(&at), ..Article::default() }, text(first(e, "content")))
        });
        return Ok(Feed { title: titled(text(first(feed, "title"))), items: entries.collect() });
    }
    let channel = first(root, "channel").ok_or_else(strange)?;
    let items = root.descendants().filter(|d| d.tag_name().name() == "item").map(|i| {
        let link = text(first(i, "link"));
        let encoded = i.descendants().find(|d| d.tag_name().name() == "encoded" && d.tag_name().namespace().is_some_and(|n| n.contains("content")));
        let id = some(text(first(i, "guid"))).unwrap_or_else(|| link.clone());
        let content = some(text(encoded)).unwrap_or_else(|| text(first(i, "description")));
        (Article { id, title: text(first(i, "title")), link, author: some(text(first(i, "author"))), published_at: date(&text(first(i, "pubDate"))), ..Article::default() }, content)
    });
    Ok(Feed { title: titled(text(first(channel, "title"))), items: items.collect() })
}

/// The feed at an address, or the one that the page there names.
fn fetch(url: &str) -> Result<Feed> {
    let (body, at) = get(url)?;
    let feed = parse(&body);
    let start = body.trim_start_matches('\u{feff}').trim_start().get(..14).unwrap_or_default().to_lowercase();
    if feed.is_ok() || !(start.starts_with("<!doctype html") || start.starts_with("<html")) {
        return feed;
    }
    let doc = crate::formats::html::parse(&body);
    let dom = crate::dom::Dom(&doc);
    let kinds = ["application/rss+xml", "application/atom+xml", "application/feed+json", "application/json"];
    let named = dom.inside(doc.root_element().id).into_iter().filter(|&n| dom.tag(n) == "link" && dom.attr(n, "rel") == Some("alternate") && dom.attr(n, "type").is_some_and(|t| kinds.contains(&t)));
    match named.filter_map(|n| at.join(dom.attr(n, "href")?).ok()).next() {
        Some(other) => parse(&get(other.as_str())?.0),
        None => feed,
    }
}

impl Manifest {
    /// Takes in the articles that weren't there. Each device finds the same number for the same one.
    fn take(&mut self, feed: &Feed) {
        let mut known: HashSet<String> = self.entries.iter().map(|e| e.id.clone()).collect();
        let mut taken: HashSet<u64> = self.entries.iter().map(|e| e.slot).collect();
        let slot = |id: &str| u64::from_str_radix(&digest(id)[..12], 16).unwrap_or_default();
        for (article, _) in &feed.items {
            if !known.insert(article.id.clone()) {
                continue;
            }
            let mut own = slot(&article.id);
            for n in 1.. {
                if taken.insert(own) {
                    break;
                }
                own = slot(&format!("{}#{n}", article.id));
            }
            self.entries.push(Article { slot: own, ..article.clone() });
        }
        if !feed.title.is_empty() {
            self.title.clone_from(&feed.title);
        }
    }
}

fn kept(dir: &Path, name: &str) -> PathBuf {
    dir.join("articles").join(name)
}

static PICTURE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#" src="([^"]*)""#).expect("a pattern"));

pub(crate) fn unescaped(text: &str) -> String {
    text.replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&")
}

/// Gives the pictures of a cleaned page that are on the web another address: there is no browser to fetch them when it is read.
pub(crate) fn with_pictures(html: &str, link: &str, mut place: impl FnMut(Url) -> Option<String>) -> String {
    let base = Url::parse(link).ok();
    PICTURE.replace_all(html, |c: &Captures| {
        let src = unescaped(&c[1]);
        let whole = Url::parse(&src).ok().or_else(|| base.as_ref()?.join(&src).ok()).filter(|u| ["http", "https"].contains(&u.scheme()));
        whole.and_then(&mut place).map_or_else(|| c[0].to_owned(), |to| format!(" src=\"{to}\""))
    }).into_owned()
}

/// A web page as an EPUB of its article and the pictures in that, to be added as a book.
pub fn clip(url: &str) -> Result<PathBuf> {
    let (page, at) = get(url)?;
    clip_page(&page, at.as_str())
}

/// The same of a page that is here already, from that address.
pub fn clip_page(page: &str, at: &str) -> Result<PathBuf> {
    let (title, by, content) = readable(page, Some(at)).ok_or("No readable content")?;
    let title = if title.is_empty() { at.to_string() } else { title };
    let mut pictures = Vec::new();
    let content = with_pictures(&sanitized(&content), at, |u| {
        let name = digest(u.as_str());
        if !pictures.iter().any(|(n, _)| *n == name) {
            pictures.push((name.clone(), picture(&u)?));
        }
        Some(format!("images/{name}"))
    });
    let book = article_epub(&title, &by.unwrap_or_default(), &content, &pictures).map_err(|e| e.to_string())?;
    crate::folders::written(&format!("{}.epub", crate::folders::safe(&title).unwrap_or("Article".into())), &book).map_err(|e| e.to_string())
}

/// As Readest's buildEpub.ts and convertToEpub.ts make it, with a line in the contents for each heading. The same article makes the same book.
fn article_epub(title: &str, by: &str, content: &str, pictures: &[(String, Vec<u8>)]) -> zip::result::ZipResult<Vec<u8>> {
    static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<h([1-6])((?: [^>]*)?)>(.*?)</h[1-6]>").expect("a pattern"));
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new("<[^>]*>").expect("a pattern"));
    let (title, by) = (escape(title), escape(by));
    let mut points = vec![(title.clone(), "chapter1.xhtml".to_owned())];
    let content = HEADING.replace_all(content, |c: &Captures| {
        let (words, id) = (TAG.replace_all(&c[3], "").trim().to_owned(), format!("part{}", points.len()));
        if words.is_empty() || words == title {
            return if words.is_empty() { c[0].to_owned() } else { String::new() };
        }
        points.push((words, format!("chapter1.xhtml#{id}")));
        format!("<h{0}{1}><a id=\"{id}\"></a>{2}</h{0}>", &c[1], &c[2], &c[3])
    }).into_owned();
    let language = language_of(&TAG.replace_all(&content, " "));
    let id = digest(&format!("{title}{content}"));
    let who = if by.is_empty() { String::new() } else { format!("<p>{by}</p>") };
    let page = (title.clone(), format!("<h1>{title}</h1>{who}{content}"));
    packed(&Pack { title: &title, by: &by, id: &id, language: &language, pages: &[page], points, pictures, cover: None })
}

/// What a book is made of; its texts are escaped already.
pub(crate) struct Pack<'a> {
    pub title: &'a str,
    pub by: &'a str,
    pub id: &'a str,
    pub language: &'a str,
    /// What each is called, and what it says.
    pub pages: &'a [(String, String)],
    /// The contents, and where each line leads: the pages are `chapter1.xhtml` and so on.
    pub points: Vec<(String, String)>,
    pub pictures: &'a [(String, Vec<u8>)],
    pub cover: Option<&'a [u8]>,
}

pub(crate) fn packed(book: &Pack) -> zip::result::ZipResult<Vec<u8>> {
    use std::io::Write;
    let Pack { title, by, id, language, .. } = book;
    let points: String = book.points.iter().enumerate().map(|(i, (words, at))| format!("<navPoint id=\"point{i}\" playOrder=\"{}\"><navLabel><text>{words}</text></navLabel><content src=\"OEBPS/{at}\"/></navPoint>", i + 1)).collect();
    let kind = |bytes: &[u8]| image::guess_format(bytes).map_or("image/svg+xml", |f| f.to_mime_type());
    let mut items: String = book.pictures.iter().map(|(name, bytes)| format!("<item id=\"p{name}\" href=\"OEBPS/images/{name}\" media-type=\"{}\"/>", kind(bytes))).collect();
    let mut cover = "";
    if let Some(bytes) = book.cover {
        cover = "<meta name=\"cover\" content=\"cover\"/>";
        items += &format!("<item id=\"cover\" href=\"OEBPS/images/cover\" media-type=\"{}\"/>", kind(bytes));
    }
    let numbers = || (1..=book.pages.len()).map(|i| i.to_string());
    let pages: String = numbers().map(|i| format!("<item id=\"chap{i}\" href=\"OEBPS/chapter{i}.xhtml\" media-type=\"application/xhtml+xml\"/>")).collect();
    let spine: String = numbers().map(|i| format!("<itemref idref=\"chap{i}\"/>")).collect();
    let mut files = vec![
        ("mimetype".to_owned(), "application/epub+zip".to_owned()),
        ("META-INF/container.xml".into(), r#"<?xml version="1.0" encoding="UTF-8"?><container xmlns="urn:oasis:names:tc:opendocument:xmlns:container" version="1.0"><rootfiles><rootfile full-path="content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.into()),
        ("toc.ncx".into(), format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\"><head><meta name=\"dtb:uid\" content=\"readest:{id}\"/></head><docTitle><text>{title}</text></docTitle><navMap>{points}</navMap></ncx>")),
    ];
    files.extend(book.pages.iter().zip(numbers()).map(|((name, says), i)| {
        (format!("OEBPS/chapter{i}.xhtml"), format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><html xmlns=\"http://www.w3.org/1999/xhtml\" lang=\"{language}\" xml:lang=\"{language}\"><head><title>{name}</title><style>{}</style></head><body>{says}</body></html>", crate::formats::html::STYLE))
    }));
    files.push(("content.opf".into(), format!("<?xml version=\"1.0\" encoding=\"UTF-8\"?><package xmlns=\"http://www.idpf.org/2007/opf\" unique-identifier=\"book-id\" version=\"2.0\"><metadata xmlns:dc=\"http://purl.org/dc/elements/1.1/\"><dc:title>{title}</dc:title><dc:language>{language}</dc:language><dc:creator>{by}</dc:creator><dc:identifier id=\"book-id\">readest:{id}</dc:identifier>{cover}</metadata><manifest>{pages}{items}<item id=\"ncx\" href=\"toc.ncx\" media-type=\"application/x-dtbncx+xml\"/></manifest><spine toc=\"ncx\">{spine}</spine></package>")));
    let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let packed = zip::write::SimpleFileOptions::default().last_modified_time(zip::DateTime::default());
    let stored = packed.compression_method(zip::CompressionMethod::Stored);
    for (name, text) in &files {
        zip.start_file(name, if name == "mimetype" { stored } else { packed })?;
        zip.write_all(text.as_bytes())?;
    }
    for (name, bytes) in book.pictures.iter().map(|(name, bytes)| (&**name, &**bytes)).chain(book.cover.map(|c| ("cover", c))) {
        zip.start_file(format!("OEBPS/images/{name}"), stored)?;
        zip.write_all(bytes)?;
    }
    Ok(zip.finish()?.into_inner())
}

/// Keeps an article, cleaned, and its pictures.
fn keep(dir: &Path, article: &Article, html: &str) -> Result<()> {
    fs::create_dir_all(kept(dir, "")).map_err(|e| e.to_string())?;
    let html = with_pictures(&sanitized(html), &article.link, |url| {
        let name = digest(url.as_str());
        let file = kept(dir, &name);
        if !file.exists() && let Some(bytes) = picture(&url) {
            let _ = fs::write(file, bytes); // At worst the article is without it.
        }
        Some(name)
    });
    // Last, and whole: one that is there isn't fetched again.
    let part = kept(dir, "part");
    fs::write(&part, html).and_then(|()| fs::rename(&part, kept(dir, &format!("{}.html", digest(&article.id))))).map_err(|e| e.to_string())
}

/// Fetches what is new. Articles that are there already stay as they are, and one that can't be had is tried again the next time.
pub fn refresh(file: &Path) -> Result<()> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = lock(&ONE);
    let dir = file.parent().ok_or("No folder")?;
    let mut all: Manifest = load(file)?.unwrap_or_default();
    // Someone else did just now.
    if all.last_fetched_at.is_some_and(|t| now().saturating_sub(t) < 10_000) {
        return Ok(());
    }
    let feed = fetch(&all.feed_url)?;
    all.take(&feed);
    let had: HashMap<&str, &str> = feed.items.iter().map(|(a, html)| (a.id.as_str(), html.as_str())).collect();
    for article in &all.entries {
        if kept(dir, &format!("{}.html", digest(&article.id))).exists() {
            continue;
        }
        let html = match had.get(article.id.as_str()).filter(|h| h.encode_utf16().count() >= WHOLE) {
            Some(html) => Ok((*html).to_owned()),
            None => get(&article.link).and_then(|(page, at)| {
                let (_, by, content) = readable(&page, Some(at.as_str())).ok_or("No readable content")?;
                Ok(by.map(|by| format!("<p>{}</p>\n", escape(&by))).unwrap_or_default() + &content)
            }),
        };
        let _ = html.and_then(|html| keep(dir, article, &html));
    }
    all.last_fetched_at = Some(now());
    store(file, &all)
}

/// The book of a feed. What is there is shown at once and what is new is there the next time; only the first time it is waited for.
pub fn open(file: &Path) -> Result<epub::Book> {
    let mut all: Manifest = load(file)?.unwrap_or_default();
    if all.entries.is_empty() {
        refresh(file)?;
        all = load(file)?.unwrap_or_default();
    } else {
        let file = file.to_owned();
        std::thread::spawn(move || refresh(&file));
    }
    if all.entries.is_empty() {
        return Err("No articles in this feed.".into());
    }
    Ok(made(file.parent().ok_or("No folder")?.to_owned(), all))
}

fn made(dir: PathBuf, mut all: Manifest) -> epub::Book {
    // The oldest first, and those without a date last.
    all.entries.sort_by(|a, b| (a.published_at.is_none(), &a.published_at).cmp(&(b.published_at.is_none(), &b.published_at)));
    let pages: Vec<String> = all.entries.iter().map(|a| {
        let html = fs::read_to_string(kept(&dir, &format!("{}.html", digest(&a.id)))).unwrap_or_else(|_| "<p>Article content unavailable offline.</p>".into());
        format!("<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<html xmlns=\"http://www.w3.org/1999/xhtml\"><head><meta charset=\"utf-8\"/><style>{}</style></head><body><h1>{}</h1>{html}</body></html>", crate::formats::html::STYLE, escape(&a.title))
    }).collect();
    let language = language_of(&pages.iter().flat_map(|p| p.chars()).take(20_000).collect::<String>());
    let metadata = Metadata { title: all.title.clone(), identifiers: file_as_id(&all.feed_url), languages: vec![language], ..Metadata::default() };
    let spine = pages.iter().enumerate().map(|(i, p)| MadeItem { path: format!("{i}.xhtml"), xhtml: true, size: p.len() as u64 }).collect();
    let toc = all.entries.iter().enumerate().map(|(section, a)| TocItem { label: a.title.clone(), section, fragment: None, depth: 0 }).collect();
    let read = move |path: &str| match path.strip_suffix(".xhtml") {
        Some(i) => pages.get(i.parse::<usize>().ok()?).map(|p| p.clone().into_bytes()),
        None => fs::read(kept(&dir, Path::new(path).file_name()?.to_str()?)).ok(),
    };
    let slots = all.entries.iter().map(|e| e.slot as usize).collect();
    epub::Book::from(Made { metadata, spine, toc, cover: None, kind: Kind::Epub, read: Box::new(read) }).numbered(slots)
}

/// Whether a book is a feed; its address goes along with it to the cloud.
pub fn address(book: &Book) -> Option<&str> {
    book.metadata.as_ref()?.get("feedUrl")?.as_str().filter(|u| !u.is_empty())
}

/// What every device calls the book of a feed.
fn hash(url: &str) -> String {
    digest(&format!("feed://{}", web::encoded(&serde_json::json!({ "feedUrl": url }).to_string())))
}

/// Writes down where a feed is, for a book that has been read nowhere on this device.
pub fn begin(dir: &Path, book: &Book) -> Result<()> {
    let Some(url) = address(book).filter(|_| !dir.join(FILE).exists()) else { return Ok(()) };
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    store(&dir.join(FILE), &Manifest { feed_url: url.into(), title: book.title.clone(), ..Manifest::default() })
}

/// The book for a feed, once it was seen that there is one.
pub fn subscribe(url: &str) -> Result<Book> {
    let title = fetch(url)?.title;
    let at = now();
    Ok(Book {
        hash: hash(url), format: "EPUB".into(), title: title.clone(), created_at: at, updated_at: at, downloaded_at: Some(at),
        metadata: Some(serde_json::json!({ "title": title, "author": "", "language": "", "feedUrl": url })),
        ..Book::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RSS: &str = r#"<?xml version="1.0"?><rss version="2.0" xmlns:content="http://purl.org/rss/1.0/modules/content/" xmlns:atom="http://www.w3.org/2005/Atom"><channel>
        <title>News &amp; more</title><atom:link href="https://a.example/feed" rel="self"/><link>https://a.example/</link>
        <item><title>Second</title><link>https://a.example/2</link><guid>two</guid><pubDate>Sat, 26 Dec 2026 10:00:00 GMT</pubDate><description>Short</description><content:encoded><![CDATA[<p>Whole <img src="p.png"/></p>]]></content:encoded></item>
        <item><title>First</title><link>https://a.example/1</link><pubDate>Fri, 25 Dec 2026 10:00:00 +0200</pubDate><description>&lt;b&gt;Bold&lt;/b&gt;</description></item></channel></rss>"#;

    #[test]
    fn feeds_of_each_kind_are_read() {
        let feed = parse(RSS).unwrap();
        assert_eq!((feed.title.as_str(), feed.items.len()), ("News & more", 2));
        let [(two, whole), (one, bold)] = &feed.items[..] else { panic!() };
        assert_eq!((two.id.as_str(), two.published_at.as_deref(), whole.contains("Whole")), ("two", Some("2026-12-26T10:00:00.000Z"), true));
        assert_eq!((one.id.as_str(), one.published_at.as_deref(), bold.as_str()), ("https://a.example/1", Some("2026-12-25T08:00:00.000Z"), "<b>Bold</b>"));

        let atom = parse(r#"<feed xmlns="http://www.w3.org/2005/Atom"><title>A</title><entry><id>x</id><title>T</title><link rel="edit" href="e"/><link href="https://a.example/x"/><author><name>N</name></author><updated>2026-01-02T03:04:05Z</updated><content type="html">&lt;p&gt;C</content></entry></feed>"#).unwrap();
        let (x, content) = &atom.items[0];
        assert_eq!((x.link.as_str(), x.author.as_deref(), x.published_at.as_deref(), content.as_str()), ("https://a.example/x", Some("N"), Some("2026-01-02T03:04:05.000Z"), "<p>C"));

        let json = parse(r#"{"title":"J","items":[{"id":"1","url":"u","title":"T","content_html":"<p>","date_published":"2026-01-02"}]}"#).unwrap();
        assert_eq!((json.title.as_str(), json.items[0].1.as_str(), json.items[0].0.published_at.as_deref()), ("J", "<p>", Some("2026-01-02T00:00:00.000Z")));
        assert!(parse("<p>no</p>").is_err() && parse("nothing").is_err());
    }

    #[test]
    fn an_article_is_a_book() {
        let picture = ("pic".to_owned(), b"\x89PNG\r\n\x1a\n".to_vec());
        let bytes = article_epub("Lamps & more", "A. Keeper", "<h1>Lamps &amp; more</h1><p>One</p><h2 class=\"x\">Then <i>two</i></h2><p><img src=\"images/pic\"/></p>", &[picture]).unwrap();
        let file = crate::folders::written("a.epub", &bytes).unwrap();
        let book = epub::Book::open(&file).unwrap();
        assert_eq!((book.title.as_str(), book.author.as_str(), book.spine.len()), ("Lamps & more", "A. Keeper", 1));
        assert_eq!(book.toc.iter().map(|t| (t.label.as_str(), t.fragment.as_deref())).collect::<Vec<_>>(), [("Lamps & more", None), ("Then two", Some("part1"))]);
        let text = String::from_utf8(book.read(&book.spine[0].path).unwrap()).unwrap();
        assert!(text.matches("<h1>").count() == 1 && text.contains("<a id=\"part1\"></a>Then <i>two</i></h2>"), "{text}");
        assert!(book.read("OEBPS/images/pic").is_ok());
        crate::folders::forget(&file);
    }

    /// The numbers and the hash were made by Readest's own code (`slotForArticleId`, `feedBookHash`).
    #[test]
    fn articles_keep_their_numbers() {
        assert_eq!(hash("https://a.example/feed?a=1&b=ü"), "034ae8a23979c3c78843960ec4e992fa");
        let mut all = Manifest::default();
        all.take(&parse(RSS).unwrap());
        assert_eq!(all.entries.iter().map(|e| e.slot).collect::<Vec<_>>(), [203040134388662, 230368943231883]);
        let before = all.entries.clone();
        all.take(&parse(&RSS.replace("two", "three")).unwrap());
        assert!(all.entries.len() == 3 && all.entries[..2] == before[..]);

        let dir = std::env::temp_dir().join(format!("feed-{}", crate::library::id()));
        keep(&dir, &all.entries[1], "<p onclick='x()'>First of all<script>bad()</script>").unwrap();
        let book = made(dir.clone(), all);
        // By their dates: the first of them, and then those of the 26th.
        assert_eq!(book.toc.iter().map(|t| t.label.as_str()).collect::<Vec<_>>(), ["First", "Second", "Second"]);
        assert_eq!(book.spine[0].cfi, format!("/6/{}", (230368943231883u64 + 1) * 2));
        assert_eq!(book.section_of(&format!("epubcfi({}!/4/2)", book.spine[1].cfi)), Some(1));
        let first = String::from_utf8(book.read("0.xhtml").unwrap()).unwrap();
        assert!(first.contains("<h1>First</h1><p>First of all</p></body>"), "{first}");
        assert!(String::from_utf8(book.read("1.xhtml").unwrap()).unwrap().contains("unavailable offline"));
        fs::remove_dir_all(dir).unwrap();
    }
}
