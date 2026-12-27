//! WebDAV (Readest's providers/webdav/client.ts).

use super::{Answer, Entry, Head, Place, Trouble, WebDav};
use base64::{Engine, engine::general_purpose::STANDARD};
use percent_encoding::percent_decode_str;
use std::{fs, path::Path, thread, time::Duration};
use ureq::http::{Request, Response};

pub struct Dav {
    server: String,
    root: String,
    login: String,
}

type Reply = Response<ureq::Body>;

pub(super) fn agent() -> &'static ureq::Agent {
    static AGENT: std::sync::LazyLock<ureq::Agent> = std::sync::LazyLock::new(|| {
        ureq::Agent::config_builder()
            .http_status_as_error(false)
            .allow_non_standard_methods(true)
            .user_agent(concat!("Readest-Native/", env!("CARGO_PKG_VERSION")))
            .timeout_connect(Some(Duration::from_secs(10)))
            .timeout_recv_response(Some(Duration::from_secs(60)))
            .build()
            .into()
    });
    &AGENT
}

/// A path as it goes into an address. What is encoded already stays as it is.
fn encoded(path: &str) -> String {
    let part = |part: &str| {
        let (mut out, mut rest) = (String::new(), part);
        while let Some(i) = rest.find('%') {
            out += &crate::web::encoded(&rest[..i]);
            let code = rest.get(i..i + 3).filter(|c| c[1..].chars().all(|c| c.is_ascii_hexdigit()));
            out += code.unwrap_or("%25");
            rest = &rest[i + code.map_or(1, str::len)..];
        }
        out + &crate::web::encoded(rest)
    };
    path.split('/').map(part).collect::<Vec<_>>().join("/")
}

pub fn root(path: &str) -> String {
    let path = path.trim().trim_matches('/');
    if path.is_empty() { String::new() } else { format!("/{path}") }
}

impl Dav {
    pub fn new(s: &WebDav) -> Self {
        Self { server: s.server_url.trim().trim_end_matches('/').to_owned(), root: root(&s.root_path), login: format!("Basic {}", STANDARD.encode(format!("{}:{}", s.username, s.password))) }
    }

    fn request(&self, method: &str, path: &str) -> ureq::http::request::Builder {
        Request::builder().method(method).uri(format!("{}{}", self.server, encoded(&format!("{}{path}", self.root)))).header("Authorization", &self.login)
    }

    /// Again a few times where nothing can be done twice by it.
    fn ask(&self, method: &str, path: &str, depth: Option<&str>) -> Answer<Reply> {
        let tries = if method == "MKCOL" { 3 } else { 1 };
        for attempt in 0.. {
            let mut request = self.request(method, path);
            if let Some(depth) = depth {
                request = request.header("Depth", depth);
            }
            let request = request.body(()).map_err(|e| Trouble::Other(e.to_string()))?;
            match agent().run(request) {
                Ok(reply) if attempt + 1 >= tries || !again(reply.status().as_u16()) => return Ok(reply),
                Err(e) if attempt + 1 >= tries => return Err(Trouble::Offline(e.to_string())),
                _ => thread::sleep(Duration::from_millis(250 << attempt)),
            }
        }
        unreachable!()
    }

    pub fn try_out(&self) -> Answer<()> {
        match self.ask("PROPFIND", "", Some("0"))?.status().as_u16() {
            200 | 207 => Ok(()),
            404 => Err(Trouble::Other("Root directory not found".into())),
            401 | 403 => Err(Trouble::Other("Authentication failed".into())),
            status => Err(Trouble::Other(format!("Unexpected server response (status {status})"))),
        }
    }
}

pub(super) fn again(status: u16) -> bool {
    [408, 429, 500, 502, 503, 504].contains(&status)
}

pub(super) fn good(reply: Reply) -> Answer<Reply> {
    if reply.status().is_success() { Ok(reply) } else { Err(Trouble::of(reply.status().as_u16())) }
}

pub(super) fn bytes(mut reply: Reply) -> Answer<Vec<u8>> {
    reply.body_mut().with_config().limit(1 << 30).read_to_vec().map_err(|e| Trouble::Offline(e.to_string()))
}

pub(super) fn head_of(reply: &Reply) -> Head {
    let text = |name: &str| reply.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_owned);
    Head { size: text("content-length").and_then(|l| l.parse().ok()), etag: text("etag").map(|e| e.trim_matches('"').to_owned()).filter(|e| !e.is_empty()) }
}

/// Writes what comes to a file.
pub(super) fn save(reply: Reply, to: &Path, progress: &dyn Fn(u64, u64)) -> Answer<()> {
    use std::io::{Read, Write};
    let io = |e: std::io::Error| Trouble::Other(format!("Can't save the file: {e}"));
    let all = head_of(&reply).size.unwrap_or(0);
    let (mut from, mut file, mut done, mut some) = (reply.into_body().into_reader(), fs::File::create(to).map_err(io)?, 0, vec![0; 1 << 16]);
    loop {
        let n = from.read(&mut some).map_err(|e| Trouble::Offline(e.to_string()))?;
        if n == 0 {
            break;
        }
        file.write_all(&some[..n]).map_err(io)?;
        done += n as u64;
        progress(done, all);
    }
    file.sync_all().map_err(io)
}

impl Place for Dav {
    fn read(&self, path: &str) -> Answer<Option<Vec<u8>>> {
        let reply = self.ask("GET", path, None)?;
        if reply.status() == 404 { Ok(None) } else { bytes(good(reply)?).map(Some) }
    }

    fn head(&self, path: &str) -> Answer<Option<Head>> {
        let reply = self.ask("HEAD", path, None)?;
        if reply.status() == 404 { Ok(None) } else { Ok(Some(head_of(&good(reply)?))) }
    }

    fn list(&self, path: &str) -> Answer<Vec<Entry>> {
        let text = bytes(good(self.ask("PROPFIND", path, Some("1"))?)?)?;
        let own = format!("{}{path}", self.root);
        entries(&String::from_utf8_lossy(&text), &own, &self.server)
    }

    fn write(&self, path: &str, body: &[u8], kind: &str) -> Answer<()> {
        let send = || {
            let request = self.request("PUT", path).header("Content-Type", kind).body(body).map_err(|e| Trouble::Other(e.to_string()))?;
            agent().run(request).map_err(|e| Trouble::Offline(e.to_string())).and_then(good).map(|_| ())
        };
        for attempt in 0..2 {
            match send() {
                Err(Trouble::Offline(_)) => thread::sleep(Duration::from_millis(250 << attempt)),
                done => return done,
            }
        }
        send()
    }

    fn make_folder(&self, path: &str) -> Answer<()> {
        let status = self.ask("MKCOL", path, None)?.status().as_u16();
        // It is there: 405 for most, and others say so in another way.
        if (200..300).contains(&status) || status == 405 || status == 301 {
            return Ok(());
        }
        if status != 401 && self.ask("PROPFIND", path, Some("0"))?.status().is_success() { Ok(()) } else { Err(Trouble::of(status)) }
    }

    fn delete_folder(&self, path: &str) -> Answer<()> {
        let reply = self.ask("DELETE", &format!("{path}/"), None)?;
        if reply.status() == 404 { Ok(()) } else { good(reply).map(|_| ()) }
    }

    fn send_file(&self, path: &str, from: &Path) -> Answer<()> {
        let file = fs::File::open(from).map_err(|e| Trouble::Other(e.to_string()))?;
        // Without its size it would go in pieces, which many servers don't take.
        let size = file.metadata().map_or(0, |m| m.len());
        let request = self.request("PUT", path).header("Content-Type", "application/octet-stream").header("Content-Length", size).body(file).map_err(|e| Trouble::Other(e.to_string()))?;
        good(agent().run(request).map_err(|e| Trouble::Offline(e.to_string()))?).map(|_| ())
    }

    fn get_file(&self, path: &str, to: &Path, progress: &dyn Fn(u64, u64)) -> Answer<()> {
        save(good(self.ask("GET", path, None)?)?, to, progress)
    }
}

/// What a server says is in a folder. Each has its own way to write the names.
fn entries(xml: &str, own: &str, server: &str) -> Answer<Vec<Entry>> {
    let doc = roxmltree::Document::parse(xml.trim_start_matches('\u{feff}')).map_err(|e| Trouble::Other(format!("The server's answer can't be read: {e}")))?;
    let base = url::Url::parse(server).ok().map(|u| u.path().trim_end_matches('/').to_owned()).unwrap_or_default();
    let plain = |path: &str| percent_decode_str(path).decode_utf8_lossy().trim_end_matches('/').to_owned();
    let (base, own) = (plain(&base), plain(own));
    let mut out = Vec::new();
    for one in doc.descendants().filter(|n| n.tag_name().name() == "response") {
        let Some(href) = one.children().find(|n| n.tag_name().name() == "href").and_then(|n| n.text()) else { continue };
        let href = href.trim();
        let path = if href.starts_with("http://") || href.starts_with("https://") { url::Url::parse(href).map(|u| u.path().to_owned()).unwrap_or_default() } else { href.to_owned() };
        let path = plain(&path);
        let path = path.strip_prefix(&base).filter(|p| p.is_empty() || p.starts_with('/')).unwrap_or(&path);
        if path == own || path.is_empty() {
            continue;
        }
        let Some(name) = path.rsplit('/').next().filter(|n| !n.is_empty()) else { continue };
        out.push(Entry { name: name.to_owned(), is_folder: one.descendants().any(|n| n.tag_name().name() == "collection") });
    }
    Ok(out)
}
