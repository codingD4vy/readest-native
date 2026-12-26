//! Links that open something in Readest, from other apps and pages.

use percent_encoding::percent_decode_str;

#[derive(Debug, PartialEq)]
pub enum Link {
    /// A book of the reader's, and a place in it.
    Book { hash: String, cfi: Option<String> },
    /// A book that someone shared, by its token.
    Share(String),
}

/// `readest://book/{hash}`, with `/annotation/{id}` or not, `readest://annotation/{hash}/{id}`,
/// `readest://share/{token}`, and those of Readest's site: `/o/book/…` and `/s/{token}`.
pub fn read(link: &str) -> Option<Link> {
    let (scheme, rest) = link.trim().split_once("://")?;
    let (path, query) = rest.split_once('#').map_or(rest, |r| r.0).split_once('?').unwrap_or((rest, ""));
    let mut parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
    let site = match scheme.to_ascii_lowercase().as_str() {
        "readest" => false,
        "http" | "https" => true,
        _ => return None,
    };
    if site {
        let host = parts.first()?.to_ascii_lowercase();
        parts.remove(0);
        match parts.first().copied() {
            Some("s") if host.ends_with(".readest.com") => parts[0] = "share",
            Some("o") if host == "web.readest.com" => drop(parts.remove(0)),
            _ => return None,
        }
    }
    let text = |s: &str| percent_decode_str(s).decode_utf8_lossy().into_owned();
    let cfi = query.split('&').find_map(|q| q.strip_prefix("cfi=")).map(text).filter(|c| !c.is_empty());
    match parts[..] {
        ["book", hash] | ["book", hash, "annotation", _] | ["annotation", hash, _] => Some(Link::Book { hash: text(hash), cfi }),
        ["share", token] if token.len() == 22 && token.bytes().all(|b| b.is_ascii_alphanumeric()) => Some(Link::Share(token.to_owned())),
        _ => None,
    }
}

/// The web page in what was shared: some apps put its title before its address. Readest's own pages are none, but for the one
/// that names another.
pub fn page(shared: &str) -> Option<String> {
    let is_web = |t: &&str| ["http://", "https://"].iter().any(|s| t.get(..s.len()).is_some_and(|h| h.eq_ignore_ascii_case(s)));
    let own = shared.split_whitespace().find(|t| is_web(t) || t.starts_with("readest://clip"))?;
    let rest = own.split_once("://")?.1;
    if own.starts_with("readest://") || rest.starts_with("web.readest.com") {
        let (path, query) = rest.split_once('?')?;
        let named = query.split('&').find_map(|q| q.strip_prefix("url=")).filter(|_| path.trim_end_matches('/').ends_with("clip"))?;
        return Some(percent_decode_str(named).decode_utf8_lossy().into_owned()).filter(|u| is_web(&u.as_str()));
    }
    Some(own.to_owned())
}

#[test]
fn links_are_read() {
    assert_eq!(page("A title https://a.example/x?y=1").as_deref(), Some("https://a.example/x?y=1"));
    assert_eq!(page("https://web.readest.com/clip?url=https%3A%2F%2Fa.example%2F").as_deref(), Some("https://a.example/"));
    assert!(["words", "https://web.readest.com/link?code=1", "readest://clip?url=file%3A%2F%2Fx"].iter().all(|t| page(t).is_none()));
    let book = |hash: &str, cfi: Option<&str>| Some(Link::Book { hash: hash.into(), cfi: cfi.map(Into::into) });
    assert_eq!(read("readest://book/h1"), book("h1", None));
    assert_eq!(read("readest://book/h1/annotation/n?cfi=epubcfi(%2F6%2F4!%2F4)"), book("h1", Some("epubcfi(/6/4!/4)")));
    assert_eq!(read("https://web.readest.com/o/book/h1/annotation/n?a=b&cfi=x#y"), book("h1", Some("x")));
    assert_eq!(read("readest://annotation/h1/n"), book("h1", None));
    let token = "abcdefghijABCDEFGHIJ12";
    assert_eq!(read(&format!("https://web.readest.com/s/{token}")), Some(Link::Share(token.into())));
    assert_eq!(read(&format!("readest://share/{token}/")), Some(Link::Share(token.into())));
    for other in ["https://readest.com.evil.org/s/abcdefghijABCDEFGHIJ12", "https://web.readest.com/s/short", "https://example.org/o/book/h1", "readest://auth-callback", "file:///book/h1", "words"] {
        assert_eq!(read(other), None, "{other}");
    }
}
