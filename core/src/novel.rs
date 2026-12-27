//! A novel on the web as a book: the list of its chapters on a page, and what each of them says (Readest's services/novel).
//! Pages are asked for as they are; those that only a script fills, or that need a sign-in, the browser has to show first.

use crate::{
    Result,
    dom::{self, Dom},
    feeds::{Pack, digest, letters, packed, picture, unescaped, with_pictures},
    formats::{html::{body, escape, inner, parse, readable, sanitized}, language_of},
    library::lock,
    web,
};
use blitz_dom::NodeId;
use regex::Regex;
use std::{collections::{HashMap, HashSet}, path::PathBuf, sync::{LazyLock, Mutex, atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}}, thread::sleep, time::Duration};
use url::{Host, Url};

/// Fewer links than this are no list of chapters.
const LEAST: usize = 5;
/// What has to be in one place of the page of all links that look like chapters: "Latest chapters" beside it hasn't.
const TOGETHER: f64 = 0.8;
/// More aren't asked for: a list this long is no novel's.
const MOST: usize = 2000;
/// A chapter with fewer letters isn't one: the page has something else for us.
const PROSE: usize = 100;
/// So much is fetched of pictures for a book.
const PICTURES: usize = 30 << 20;

macro_rules! pattern {
    ($name:ident, $text:expr) => { static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a pattern")); };
}
pattern!(CHAPTER, r"(?i)第\s*[0-9０-９零〇一二三四五六七八九十百千万萬两兩]+\s*[章节節回卷集部篇话話页頁]|\bchapter\s*[0-9]+|\bch\.?\s*[0-9]+\b|\bepisode\s*[0-9]+|^[0-9]+\s*[、.．:：\-]");
pattern!(DIGITS, "[0-9]+");
pattern!(SPACE, r"\s+");
// Where a blog has a post, as `/2025/03/14/epilogue-2/`: what comes last is a name, or it were a day.
pattern!(POST, r"^/[0-9]{4}/[0-9]{2}/(?:[0-9]{2}/)?[^/]*[^/0-9][^/]*/?$");
pattern!(NUMERAL, "第\\s*([0-9]+|[零〇一二三四五六七八九十百千万萬两兩]+)");
pattern!(NUMBERED, r"(?i)(?:\bchapter|\bch\.?|\bepisode)\s*([0-9]+)|^([0-9]+)\s*[、.．:：\-]");
pattern!(LAST_DIGITS, "([0-9]+)[^0-9]*$");
pattern!(SPLIT, r"\s*[|_｜]\s*|\s+[-–—]\s+");
pattern!(SAID_OF_LISTS, "(最新章节列表|最新章节|章节列表|章节目录|全文阅读|无弹窗)+$");
pattern!(BY, r"(?:作者|著者)\s*[:：]\s*");
// What stands right after a name, without anything between.
pattern!(NEXT, r"(?:日期|时间|更新|状态|字数|分类|类别|类型|标签|来源|最新)\s*[:：]");
pattern!(TAG, "<[^>]*>");
pattern!(HEADING, r"(?s)<h([1-3])(?: [^>]*)?>(.*?)</h[1-3]>");
pattern!(HIDDEN, r"(?i)\.([\w-]+)\s*\{[^}]*\bdisplay\s*:\s*none\b");

#[derive(Clone, Debug, PartialEq)]
pub struct Chapter {
    pub title: String,
    pub url: String,
}

/// What a page with a list of chapters says of the novel.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Novel {
    pub title: String,
    pub author: String,
    cover: Option<Url>,
    pub chapters: Vec<Chapter>,
    /// Whether the title and the author are only what the page, or the site, is called.
    guessed: (bool, bool),
}

/// A link on the page.
struct Link {
    el: NodeId,
    text: String,
    url: Url,
    /// The address with the same for any number in it.
    kind: String,
}

fn tidy(text: &str) -> String {
    SPACE.replace_all(text.trim(), " ").into_owned()
}

fn links(dom: Dom, root: NodeId, at: &Url) -> Vec<Link> {
    let host = at.host_str().unwrap_or_default().to_lowercase();
    dom.links(root).into_iter().filter_map(|el| {
        let href = dom.attr(el, "href")?.trim();
        if href.is_empty() || href.starts_with('#') {
            return None;
        }
        // One that names the page's own site without `https://` means that, and no folder of this name.
        let whole = if !host.is_empty() && href.to_lowercase().starts_with(&format!("{host}/")) { format!("//{href}") } else { href.to_owned() };
        let url = at.join(&whole).ok().filter(|u| ["http", "https"].contains(&u.scheme()))?;
        let text = tidy(&dom.text(el));
        let kind = format!("{}{}", url.origin().ascii_serialization(), DIGITS.replace_all(url.path(), "#"));
        (!text.is_empty()).then_some(Link { el, text, url, kind })
    }).collect()
}

/// What most of them have, the first of those that are as many.
fn most<'a, T: PartialEq + 'a>(all: impl Iterator<Item = T>) -> Option<(T, usize)> {
    let mut counts: Vec<(T, usize)> = Vec::new();
    for it in all {
        match counts.iter_mut().find(|c| c.0 == it) {
            Some(c) => c.1 += 1,
            None => counts.push((it, 1)),
        }
    }
    counts.into_iter().reduce(|best, c| if c.1 > best.1 { c } else { best })
}

fn is_post(url: &Url) -> bool {
    url.query().is_none() && POST.is_match(url.path())
}

/// 第一百零一 is 101, and 第一萬零二 10002.
fn chinese(numeral: &str) -> u64 {
    let (mut total, mut part, mut digit) = (0, 0, 0);
    for c in numeral.chars() {
        match c {
            '十' | '百' | '千' => {
                part += digit.max(1) * match c { '十' => 10, '百' => 100, _ => 1000 };
                digit = 0;
            }
            '万' | '萬' => {
                total += (part + digit) * 10_000;
                (part, digit) = (0, 0);
            }
            '两' | '兩' => digit = 2,
            '〇' => digit = 0,
            _ => digit = "零一二三四五六七八九".chars().position(|d| d == c).unwrap_or(0) as u64,
        }
    }
    total + part + digit
}

/// The number of a chapter by its title, or by its address: only to tell which way the list goes.
fn number(link: &Link, by_address: bool) -> Option<u64> {
    let text: String = link.text.chars().map(|c| if ('０'..='９').contains(&c) { char::from(b'0' + (c as u32 - '０' as u32) as u8) } else { c }).collect();
    if let Some(n) = NUMERAL.captures_iter(&text).last() {
        return Some(n[1].parse().unwrap_or_else(|_| chinese(&n[1])));
    }
    if let Some(n) = NUMBERED.captures(&text) {
        return n.get(1).or(n.get(2))?.as_str().parse().ok();
    }
    LAST_DIGITS.captures(link.url.path()).filter(|_| by_address)?[1].parse().ok()
}

fn meta(dom: Dom, all: &[NodeId], wanted: &[(&str, &str)]) -> Option<String> {
    wanted.iter().find_map(|(name, value)| {
        let n = all.iter().find(|&&n| dom.tag(n) == "meta" && dom.attr(n, name) == Some(value))?;
        dom.attr(*n, "content").map(|c| c.trim().to_owned()).filter(|c| !c.is_empty())
    })
}

const TITLES: [(&str, &str); 3] = [("property", "og:novel:book_name"), ("property", "og:title"), ("name", "twitter:title")];
const AUTHORS: [(&str, &str); 2] = [("property", "og:novel:author"), ("property", "books:author")];

/// "斗破苍穹最新章节_笔趣阁" is 斗破苍穹, and "Title - Read Online" is Title.
fn title_of(dom: Dom, all: &[NodeId]) -> String {
    let whole = all.iter().find(|&&n| dom.tag(n) == "title").map(|&n| dom.text(n)).unwrap_or_default();
    let first = SPLIT.split(&whole).next().map(str::trim).filter(|t| !t.is_empty()).unwrap_or(whole.trim());
    SAID_OF_LISTS.replace(first, "").trim().to_owned()
}

/// Who wrote it, where the page says so in its text.
fn said_author(dom: Dom, root: NodeId) -> Option<String> {
    let name = |text: &str| -> String {
        let field = text.trim().split(|c: char| c.is_whitespace() || "，,。；;、|/".contains(c)).next().unwrap_or("");
        NEXT.split(field).next().unwrap_or("").chars().take(32).collect()
    };
    let texts = dom.texts(body(dom).unwrap_or(root));
    texts.iter().enumerate().find_map(|(i, (_, text))| {
        let here = name(&text[BY.find(text)?.end()..]);
        // The name may be in a link of its own; anything after the first text there is something else.
        let name = if here.is_empty() { texts[i + 1..].iter().find(|t| !t.1.trim().is_empty()).map(|t| name(t.1)).unwrap_or_default() } else { here };
        (!name.is_empty()).then_some(name)
    })
}

/// The novel whose chapters a page lists, in the order they are read in. None for a page that has no such list.
fn listed(html: &str, at: &Url) -> Option<Novel> {
    let doc = parse(html);
    let (dom, root) = (Dom(&doc), doc.root_element().id);
    let links = links(dom, root, at);
    // Those that are called chapters; or, if they only have names, what most links lead to.
    let mut like: Vec<bool> = links.iter().map(|l| CHAPTER.is_match(&l.text)).collect();
    if like.iter().filter(|l| **l).count() < LEAST {
        let (kind, _) = most(links.iter().map(|l| &l.kind)).filter(|m| m.1 >= LEAST)?;
        like = links.iter().map(|l| l.kind == *kind).collect();
    }
    let chosen = || links.iter().zip(&like).filter(|l| *l.1).map(|l| l.0);

    // The innermost place that has nearly all.
    let mut counts: HashMap<NodeId, usize> = HashMap::new();
    let mut order = Vec::new();
    for l in chosen() {
        for n in dom.up(l.el).skip(1) {
            *counts.entry(n).or_insert_with(|| { order.push(n); 0 }) += 1;
        }
    }
    let least = LEAST.max((TOGETHER * chosen().count() as f64).ceil() as usize);
    let place = order.into_iter().filter(|n| counts[n] >= least).map(|n| (n, dom.up(n).count())).reduce(|best, n| if n.1 > best.1 { n } else { best })?.0;
    let within = |l: &Link| dom.up(l.el).any(|n| n == place);

    // Those in it, with a "Prologue" that leads to the same kind of page, and what else a blog has posted.
    let kind = most(chosen().map(|l| &l.kind)).map(|m| m.0);
    let blog = most(chosen().filter(|l| within(l) && is_post(&l.url)).map(|l| l.url.origin())).filter(|m| m.1 >= LEAST).map(|m| m.0);
    let mut seen = HashSet::new();
    let mut found: Vec<(&Link, bool)> = links.iter().zip(&like).filter_map(|(l, like)| {
        let sure = *like || Some(&l.kind) == kind;
        let there = within(l) && (sure || is_post(&l.url) && blog.as_ref() == Some(&l.url.origin()));
        (there && seen.insert(l.url.as_str())).then_some((l, sure))
    }).collect();
    if found.len() < LEAST {
        return None;
    }
    // The newest first is the wrong way round. The numbers of a blog's address are a day's.
    let numbers: Vec<u64> = found.iter().filter_map(|(l, sure)| number(l, *sure)).collect();
    let count = |down: bool| numbers.windows(2).filter(|n| if down { n[1] < n[0] } else { n[1] > n[0] }).count();
    if count(true) > count(false) {
        found.reverse();
    }

    let all = dom.inside(root);
    let (title, author) = (meta(dom, &all, &TITLES), meta(dom, &all, &AUTHORS));
    let guessed = (title.is_none(), author.is_none());
    Some(Novel {
        title: title.unwrap_or_else(|| Some(title_of(dom, &all)).filter(|t| !t.is_empty()).unwrap_or_else(|| at.host_str().unwrap_or_default().to_owned())),
        author: author.or_else(|| meta(dom, &all, &[("name", "author")])).or_else(|| said_author(dom, root)).unwrap_or_default(),
        cover: meta(dom, &all, &[("property", "og:image")]).and_then(|c| at.join(&c).ok()).filter(|u| ["http", "https"].contains(&u.scheme())),
        chapters: found.into_iter().map(|(l, _)| Chapter { title: l.text.clone(), url: l.url.to_string() }).collect(),
        guessed,
    })
}

/// The title and the author as the page of a chapter has them, which often says more than the list.
fn said_by_chapter(html: &str) -> (Option<String>, Option<String>) {
    let doc = parse(html);
    let dom = Dom(&doc);
    let all = dom.inside(doc.root_element().id);
    let class = |n: NodeId, part: &str| dom.attr(n, "class").is_some_and(|c| c.contains(part));
    let heading = |fits: &[&dyn Fn(NodeId) -> bool]| fits.iter().find_map(|fits| {
        let text = tidy(&dom.text(*all.iter().find(|&&n| fits(n))?));
        // What names the chapter doesn't name the novel.
        (!text.is_empty() && !CHAPTER.is_match(&text)).then_some(text)
    });
    let title = meta(dom, &all, &TITLES)
        .or_else(|| heading(&[&|n| dom.tag(n) == "h1" && class(n, "title"), &|n| dom.tag(n) == "h2" && class(n, "title")]))
        .or_else(|| Some(title_of(dom, &all)).filter(|t| !t.is_empty() && !CHAPTER.is_match(t)));
    let author = meta(dom, &all, &AUTHORS).or_else(|| {
        let by = heading(&[&|n| class(n, "byline"), &|n| dom.attr(n, "rel") == Some("author"), &|n| class(n, "author") && !class(n, "author-note")])?;
        Some(if by.get(..3).is_some_and(|b| b.eq_ignore_ascii_case("by ")) { by[3..].trim().to_owned() } else { by })
    });
    (title, author)
}

/// Whether it is a page anyone can see, and none of the reader's own network.
fn is_public(url: &Url) -> bool {
    let v4 = |ip: std::net::Ipv4Addr| {
        let [a, b, ..] = ip.octets();
        !(ip.is_private() || ip.is_loopback() || ip.is_link_local() || a == 0 || a >= 224 || a == 100 && (64..128).contains(&b))
    };
    ["http", "https"].contains(&url.scheme()) && match url.host() {
        Some(Host::Domain(host)) => {
            let host = host.trim_end_matches('.').to_lowercase();
            host.contains('.') && ![".localhost", ".local", ".internal", ".lan"].iter().any(|end| host.ends_with(end))
        }
        Some(Host::Ipv4(ip)) => v4(ip),
        Some(Host::Ipv6(ip)) => ip.to_ipv4().map_or(!(ip.is_multicast() || ip.is_unique_local() || ip.is_unicast_link_local() || ip.is_loopback() || ip.is_unspecified()), v4),
        None => false,
    }
}

/// Why there is no page, and whether there may be one in a moment.
type Failed = (String, bool);
type Page = std::result::Result<(String, Url), Failed>;

fn ask(url: &Url) -> Page {
    if !is_public(url) {
        return Err(("Cannot import from a private or unsupported URL".into(), false));
    }
    let lost = |e: ureq::Error| match e {
        ureq::Error::Timeout(_) => ("The site took too long to respond. Try again in a moment.".into(), true),
        e => (e.to_string(), false),
    };
    let mut answer = web::agent(false).get(url.as_str()).header("accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8").config().timeout_global(Some(Duration::from_secs(15))).build().call().map_err(lost)?;
    match answer.status().as_u16() {
        200..=299 => {}
        n @ (502 | 504 | 520..=527) => return Err((format!("The site is temporarily unavailable (HTTP {n}). Try again in a moment."), true)),
        n @ (401 | 403 | 429 | 503) => return Err((format!("The site blocked the request (HTTP {n}). Try again later."), false)),
        n => return Err((format!("Could not fetch the page (HTTP {n})."), false)),
    }
    let at = Url::parse(&ureq::ResponseExt::get_uri(&answer).to_string()).unwrap_or_else(|_| url.clone());
    let said = answer.headers().get("content-type").and_then(|t| t.to_str().ok()).unwrap_or_default().to_owned();
    let bytes = answer.body_mut().with_config().limit(16 << 20).read_to_vec().map_err(lost)?;
    if !is_public(&at) {
        return Err(("Cannot import from a private or unsupported URL".into(), false));
    }
    // What says nothing of its letters and isn't Unicode is nearly always an old Chinese page.
    let html = match letters(&said, &bytes) {
        Some(letters) => letters.decode(&bytes).0.into_owned(),
        None if std::str::from_utf8(&bytes).is_ok() || bytes.starts_with(&[0xFF, 0xFE]) || bytes.starts_with(&[0xFE, 0xFF]) => crate::epub::decode(&bytes),
        None => encoding_rs::GB18030.decode(&bytes).0.into_owned(),
    };
    Ok((html, at))
}

/// A page, asked for again if the site is only out of breath.
fn page(url: &str, stop: &AtomicBool) -> Page {
    let url = Url::parse(url).map_err(|_| ("Enter a URL starting with http:// or https://".to_owned(), false))?;
    let mut tries = 0;
    loop {
        match ask(&url) {
            Err((_, true)) if tries < 2 && !stop.load(Relaxed) => tries += 1,
            done => return done,
        }
        sleep(Duration::from_secs(tries));
    }
}

/// The novel at this address.
pub fn find(url: &str) -> Result<Novel> {
    let (html, at) = page(url, &AtomicBool::new(false)).map_err(|e| e.0)?;
    find_in(&html, &at)
}

/// That of a page the browser has.
pub fn find_shown(html: &str, at: &str) -> Result<Novel> {
    let at = Url::parse(at).ok().filter(is_public).ok_or("Cannot import from a private or unsupported URL")?;
    find_in(html, &at)
}

fn find_in(html: &str, at: &Url) -> Result<Novel> {
    let go_on = AtomicBool::new(false);
    let mut novel = listed(html, at).ok_or("No chapter list found on this page. Open the novel’s table-of-contents page and try again.")?;
    novel.chapters.truncate(MOST);
    if (novel.guessed.0 || novel.guessed.1) && let Ok((html, _)) = page(&novel.chapters[0].url, &go_on) {
        let (title, author) = said_by_chapter(&html);
        novel.title = title.filter(|_| novel.guessed.0).unwrap_or(novel.title);
        novel.author = author.filter(|_| novel.guessed.1).unwrap_or(novel.author);
    }
    Ok(novel)
}

fn letters_in(html: &str) -> usize {
    unescaped(TAG.replace_all(html, " ").trim()).chars().count()
}

/// What a page has of the chapter, cleaned.
fn prose(html: &str, title: &str, at: &Url) -> Option<String> {
    let enough = |html: &String| letters_in(html) >= PROSE;
    let of_site = at.host_str().is_some_and(|h| h == "royalroad.com" || h.ends_with(".royalroad.com"));
    let within = |fits: &dyn Fn(Dom, NodeId) -> bool| {
        let mut doc = parse(html);
        let all = Dom(&doc).inside(doc.root_element().id);
        if of_site {
            // It puts notices into its stories, which its own style hides.
            let text = |n: &NodeId| Dom(&doc).text(*n);
            let hidden: Vec<String> = all.iter().filter(|&&n| Dom(&doc).tag(n) == "style").flat_map(|n| HIDDEN.captures_iter(&text(n)).map(|c| c[1].to_owned()).collect::<Vec<_>>()).collect();
            let gone: Vec<NodeId> = all.iter().copied().filter(|&n| hidden.iter().any(|h| Dom(&doc).has(n, "class", &[h]))).collect();
            gone.into_iter().for_each(|n| dom::set(&mut doc, n, "class", "sf-hidden"));
        }
        let dom = Dom(&doc);
        all.iter().filter(|&&n| fits(dom, n)).map(|&n| inner(dom, n)).find(enough)
    };
    let known: [&dyn Fn(Dom, NodeId) -> bool; 8] = [
        &|d, n| d.attr(n, "id") == Some("chaptercontent"), &|d, n| d.attr(n, "id") == Some("chapter-content"), &|d, n| d.has(n, "class", &["chapter-content"]), &|d, n| d.attr(n, "id") == Some("booktxt"),
        &|d, n| d.attr(n, "id") == Some("content"), &|d, n| d.has(n, "class", &["read-content"]), &|d, n| d.tag(n) == "article", &|d, n| d.has(n, "class", &["content"]),
    ];
    let content = Some(()).filter(|_| of_site).and_then(|_| within(&|d, n| d.has(n, "class", &["chapter-inner"])))
        .or_else(|| readable(html, Some(at.as_str())).map(|r| r.2).filter(enough))
        .or_else(|| known.iter().find_map(|fits| within(*fits)))?;
    let mut clean = sanitized(&content);
    // The list's own name for it stands above it already.
    let same = |a: &str, b: &str| tidy(a).to_lowercase() == tidy(b).to_lowercase();
    if let Some(heading) = HEADING.captures(&clean).filter(|h| same(&unescaped(&TAG.replace_all(&h[2], "")), title)).map(|h| h.get(0).expect("it was found").range()) {
        clean.replace_range(heading, "");
    }
    Some(clean)
}

/// How far a download is, and whether it is to stop.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicUsize,
    pub stop: AtomicBool,
}

/// Those chapters as a book, in a file that is only there until it is one, and how many couldn't be had: each of these has a
/// page that says so. None if it was stopped.
///
/// `shown` is what the browser makes of a page, and where it ended up; `always` where the reader signed in, since others may
/// only get the beginning of a chapter.
pub fn download(novel: &Novel, title: &str, chapters: &[Chapter], from: &str, told: &Progress, shown: Fetch<Option<(String, String)>>, always: bool) -> Result<Option<(PathBuf, usize)>> {
    made(novel, title, chapters, from, told, (&|url| page(url, &told.stop), &|url| shown(url), always), &picture)
}

type Pages<'a> = (Fetch<'a, Page>, Fetch<'a, Option<(String, String)>>, bool);

type Fetch<'a, T> = &'a (dyn Fn(&str) -> T + Sync);

fn made(novel: &Novel, title: &str, chapters: &[Chapter], from: &str, told: &Progress, (page, shown, always): Pages, picture: &(dyn Fn(&Url) -> Option<Vec<u8>> + Sync)) -> Result<Option<(PathBuf, usize)>> {
    let (next, failed, room) = (AtomicUsize::new(0), AtomicUsize::new(0), Mutex::new(PICTURES));
    let pages: Mutex<Vec<Option<String>>> = Mutex::new(vec![None; chapters.len()]);
    let pictures: Mutex<Vec<(String, Option<Vec<u8>>)>> = Mutex::default();
    let one = |chapter: &Chapter| {
        let stopped = || told.stop.load(Relaxed);
        let by_browser = |url: &str| {
            Url::parse(url).ok().filter(|u| is_public(u) && !stopped())?;
            let (html, at) = shown(url)?;
            let at = Url::parse(&at).ok().filter(is_public)?;
            Some((prose(&html, &chapter.title, &at)?, at))
        };
        let (clean, at) = if always { by_browser(&chapter.url)? } else {
            match page(&chapter.url).or_else(|e| if e.1 || stopped() { Err(e) } else { page(&chapter.url) }) {
                Ok((html, at)) => match prose(&html, &chapter.title, &at) {
                    Some(clean) => (clean, at),
                    None => by_browser(at.as_str())?,
                },
                Err((_, true)) => return None,
                Err(_) => by_browser(&chapter.url)?,
            }
        };
        Some(with_pictures(&clean, at.as_str(), |u| {
            let name = digest(u.as_str());
            let known = lock(&pictures).iter().find(|p| p.0 == name).map(|p| p.1.is_some());
            let there = known.unwrap_or_else(|| {
                let got = if is_public(&u) && !told.stop.load(Relaxed) { picture(&u) } else { None };
                let got = got.filter(|p| {
                    let mut room = lock(&room);
                    room.checked_sub(p.len()).map(|left| *room = left).is_some()
                });
                let mut all = lock(&pictures);
                // Another chapter may have had it meanwhile.
                if !all.iter().any(|p| p.0 == name) {
                    all.push((name.clone(), got));
                }
                all.iter().any(|p| p.0 == name && p.1.is_some())
            });
            there.then(|| format!("images/{name}"))
        }))
    };
    // Four at a time, which no site minds.
    std::thread::scope(|s| (0..chapters.len().min(4)).for_each(|_| drop(s.spawn(|| while !told.stop.load(Relaxed) && let i = next.fetch_add(1, Relaxed) && let Some(chapter) = chapters.get(i) {
        let name = escape(&chapter.title);
        let page = one(chapter).unwrap_or_else(|| {
            failed.fetch_add(1, Relaxed);
            let url = escape(&chapter.url);
            format!("<p>This chapter could not be downloaded.</p><p><a href=\"{url}\">{url}</a></p>")
        });
        lock(&pages)[i] = Some(format!("<h1>{name}</h1>{page}"));
        told.done.fetch_add(1, Relaxed);
    }))));
    if told.stop.load(Relaxed) {
        return Ok(None);
    }
    let failed = failed.into_inner();
    if failed == chapters.len() {
        return Err("No chapters could be downloaded.".into());
    }
    let cover = novel.cover.as_ref().filter(|u| is_public(u)).and_then(picture).filter(|c| image::guess_format(c).is_ok());
    let pages: Vec<(String, String)> = chapters.iter().zip(lock(&pages).drain(..)).map(|(c, page)| (escape(&c.title), page.unwrap_or_default())).collect();
    let mut sample = title.to_owned();
    for (_, page) in &pages {
        sample += &unescaped(&TAG.replace_all(page, " "));
        if sample.len() > 2048 { break }
    }
    let pictures: Vec<_> = lock(&pictures).drain(..).filter_map(|(name, bytes)| Some((name, bytes?))).collect();
    // The same chapters of a novel are the same book.
    let about = if chapters.len() == novel.chapters.len() { from.to_owned() } else { [from].into_iter().chain(chapters.iter().map(|c| &*c.url)).collect::<Vec<_>>().join("\n") };
    let points = pages.iter().enumerate().map(|(i, p)| (p.0.clone(), format!("chapter{}.xhtml", i + 1))).collect();
    let book = packed(&Pack { title: &escape(title), by: &escape(&novel.author), id: &digest(&about), language: &language_of(&sample), pages: &pages, points, pictures: &pictures, cover: cover.as_deref() }).map_err(|e| e.to_string())?;
    let file = crate::folders::written(&format!("{}.epub", crate::folders::safe(title).unwrap_or("Novel".into())), &book).map_err(|e| e.to_string())?;
    Ok(Some((file, failed)))
}

/// What a book of these chapters is called.
pub fn named(title: &str, picked: &[usize]) -> String {
    match picked {
        [] => title.to_owned(),
        [one] => format!("{title} Chapter {}", one + 1),
        [first, .., last] if last - first + 1 == picked.len() => format!("{title} Chapters {} - {}", first + 1, last + 1),
        _ => format!("{title} ({} chapters)", picked.len()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(html: &str) -> Option<Novel> {
        listed(html, &Url::parse("https://novel.test/book/7/").unwrap())
    }

    #[test]
    fn a_list_of_chapters_is_found() {
        // The newest first, beside a few in another place; one that has only a name; and one twice.
        let rows: String = (1..=12).rev().map(|i| format!("<li><a href='/book/7/{}.html'>第{}章 名</a></li>", 100 + i, ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九", "十", "十一", "十二"][i])).collect();
        let page = format!("<title>斗破苍穹最新章节_笔趣阁</title><meta name=author content=站长><div class=new><a href='/book/7/112.html'>第十二章 名</a><a href=/login>登录</a></div><p>作者：<a href=/a/1>天蚕</a>日期：2026</p><ul>{rows}<li><a href='100.html'>楔子</a></li></ul>");
        let novel = of(&page).unwrap();
        assert_eq!((novel.title.as_str(), novel.author.as_str(), novel.chapters.len()), ("斗破苍穹", "站长", 13));
        assert_eq!((novel.chapters[0].title.as_str(), novel.chapters[1].title.as_str(), novel.chapters[12].url.as_str()), ("楔子", "第一章 名", "https://novel.test/book/7/112.html"));
        assert_eq!(of(&page.replace("<meta name=author content=站长>", "")).unwrap().author, "天蚕");
        assert_eq!(of("<a href=1>Chapter 1</a><a href=2>Chapter 2</a><a href=about>About</a>"), None);
        assert_eq!((chinese("一百零一"), chinese("一萬零二"), chinese("两千三百")), (101, 10002, 2300));
    }

    #[test]
    fn a_blog_has_chapters_without_numbers() {
        let posts = ["01/01/gestation-1-1/'>1.1", "01/04/gestation-1-2/'>1.2", "01/08/gestation-1-3/'>1.3", "02/01/interlude/'>Interlude", "02/09/insinuation-2-1/'>2.1", "02/12/insinuation-2-2/'>2.2", "03/01/epilogue/'>Epilogue", "03/05/e-1/'>E.1"];
        let page = format!("<meta property='og:title' content='Worm'><div>{}<a href='https://novel.test/2013/02/01/interlude/?share=x'>Share</a></div>", posts.map(|p| format!("<a href='novel.test/2013/{p}</a>")).concat());
        let novel = of(&page).unwrap();
        assert_eq!((novel.title.as_str(), novel.chapters.len(), novel.chapters[7].url.as_str()), ("Worm", 8, "https://novel.test/2013/03/05/e-1/"));
    }

    #[test]
    fn chapters_make_a_book() {
        let chapters: Vec<Chapter> = (1..=6).map(|i| Chapter { title: format!("Chapter {i}: A & B"), url: format!("https://novel.test/{i}") }).collect();
        let novel = Novel { title: "The Tale".into(), author: "Ann".into(), chapters: chapters.clone(), ..Default::default() };
        let fetch = |url: &str| match url.rsplit('/').next().unwrap() {
            "4" => Err(("gone".to_owned(), false)),
            "5" => Ok(("<div id=content>Loading</div>".to_owned(), Url::parse(url).unwrap())),
            n => Ok((format!("<title>t</title><nav><a href=/>Home</a></nav><div id=content><h2>Chapter {n}:  A &amp; B</h2>{}<img src=/p.png><script>no()</script></div>", format!("<p>Said {n} times, as it was a long and quiet evening in the house by the sea, where nobody spoke.</p>").repeat(4)), Url::parse(url).unwrap())),
        };
        // What only a script fills, the browser has; and what it was sent to at home, nobody.
        let shown = |url: &str| match url.rsplit('/').next().unwrap() {
            "5" => Some((format!("<div id=content>{}</div>", "<p>Written by a script, five times over, and quite long.</p>".repeat(5)), url.to_owned())),
            _ => Some(("<div id=content>".to_owned() + &"home ".repeat(99), "http://192.168.0.1/".to_owned())),
        };
        let picture = |_: &Url| Some(b"png".to_vec());
        let told = Progress::default();
        let (file, failed) = made(&novel, "The Tale", &chapters, "https://novel.test/", &told, (&fetch, &shown, false), &picture).unwrap().unwrap();
        assert_eq!((failed, told.done.load(Relaxed), file.file_name().unwrap().to_str()), (1, 6, Some("The Tale.epub")));
        let mut zip = zip::ZipArchive::new(std::fs::File::open(&file).unwrap()).unwrap();
        let mut read = |name: &str| std::io::read_to_string(zip.by_name(name).unwrap()).unwrap();
        assert!(read("OEBPS/chapter5.xhtml").contains("Written by a script"));
        let (two, four, contents) = (read("OEBPS/chapter2.xhtml"), read("OEBPS/chapter4.xhtml"), read("toc.ncx"));
        assert_eq!((two.matches("Chapter 2").count(), two.matches("Said 2").count(), two.contains("no()"), two.contains("src=\"images/")), (2, 4, false, true), "{two}");
        assert!(four.contains("could not be downloaded") && four.contains("https://novel.test/4") && contents.matches("<navPoint").count() == 6 && contents.contains("A &amp; B"));
        let book = crate::library::copy_in(&file.with_file_name("lib"), &file).unwrap();
        assert_eq!((book.title.as_str(), book.author.as_str()), ("The Tale", "Ann"));
        told.stop.store(true, Relaxed);
        assert!(made(&novel, "The Tale", &chapters, "", &told, (&fetch, &shown, false), &picture).unwrap().is_none());
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }

    #[test]
    fn only_public_pages_are_asked_for() {
        for (url, public) in [("https://a.com/x", true), ("http://localhost/", false), ("http://10.0.0.1/", false), ("http://[::1]/", false), ("http://[::ffff:192.168.0.1]/", false), ("http://nas.local/", false), ("http://router/", false), ("file:///etc/passwd", false), ("http://8.8.8.8/", true)] {
            assert_eq!(is_public(&Url::parse(url).unwrap()), public, "{url}");
        }
    }

    #[test]
    fn some_chapters_are_named() {
        let of = |picked: &[usize]| named("T", picked);
        assert_eq!([of(&[]), of(&[2]), of(&[0, 1, 2]), of(&[0, 2])], ["T", "T Chapter 3", "T Chapters 1 - 3", "T (2 chapters)"]);
    }
}
