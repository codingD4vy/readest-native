//! A bucket that speaks S3: Cloudflare's R2, Amazon's, MinIO, Backblaze (Readest's S3Provider.ts). Each request is signed.

use super::{Answer, Entry, Head, Place, S3, Trouble, dav::{agent, again, bytes, good, head_of, save}};
use aws_lc_rs::{digest, hmac};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use std::{fs, path::Path, thread, time::Duration};
use ureq::{AsSendBody, http::{Request, Response}};

const PLAIN: AsciiSet = NON_ALPHANUMERIC.remove(b'-').remove(b'_').remove(b'.').remove(b'~');
/// Of a file that isn't read before it goes.
const UNSIGNED: &str = "UNSIGNED-PAYLOAD";

fn encoded(text: &str) -> String {
    utf8_percent_encode(text, &PLAIN).to_string()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn hash(bytes: &[u8]) -> String {
    hex(digest::digest(&digest::SHA256, bytes).as_ref())
}

pub struct Bucket {
    host: String,
    /// The address up to the bucket, and the bucket.
    origin: String,
    base: String,
    region: String,
    id: String,
    secret: String,
}

impl Bucket {
    pub fn new(s: &S3) -> Self {
        let end = s.endpoint.trim().trim_end_matches('/');
        let end = if end.contains("://") { end.to_owned() } else { format!("https://{end}") };
        let (origin, path) = match end.find("://").and_then(|i| end[i + 3..].find('/').map(|j| i + 3 + j)) {
            Some(i) => (end[..i].to_owned(), end[i..].to_owned()),
            None => (end.clone(), String::new()),
        };
        let host = origin.split("://").nth(1).unwrap_or_default().to_owned();
        let region = if s.region.trim().is_empty() { "auto" } else { s.region.trim() };
        Self { host, origin, base: format!("{path}/{}", encoded(s.bucket.trim())), region: region.to_owned(), id: s.access_key_id.trim().to_owned(), secret: s.secret_access_key.trim().to_owned() }
    }

    fn path(&self, key: &str) -> String {
        let key = key.split('/').filter(|s| !s.is_empty()).map(encoded).collect::<Vec<_>>().join("/");
        format!("{}/{key}", self.base)
    }

    /// AWS' signature, version 4. `query` is encoded and in order.
    fn signature(&self, method: &str, path: &str, query: &str, payload: &str, at: &str) -> String {
        let day = &at[..8];
        let headers = format!("host:{}\nx-amz-content-sha256:{payload}\nx-amz-date:{at}\n", self.host);
        let names = "host;x-amz-content-sha256;x-amz-date";
        let asked = format!("{method}\n{path}\n{query}\n{headers}\n{names}\n{payload}");
        let scope = format!("{day}/{}/s3/aws4_request", self.region);
        let says = format!("AWS4-HMAC-SHA256\n{at}\n{scope}\n{}", hash(asked.as_bytes()));
        let sign = |key: &[u8], text: &str| hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, key), text.as_bytes()).as_ref().to_vec();
        let key = [day, &self.region, "s3", "aws4_request"].iter().fold(format!("AWS4{}", self.secret).into_bytes(), |key, part| sign(&key, part));
        format!("AWS4-HMAC-SHA256 Credential={}/{scope}, SignedHeaders={names}, Signature={}", self.id, hex(&sign(&key, &says)))
    }

    fn ask<B: AsSendBody>(&self, method: &str, path: &str, query: &str, payload: &str, kind: Option<(&str, u64)>, body: impl Fn() -> Answer<B>) -> Answer<Response<ureq::Body>> {
        for attempt in 0.. {
            let at = jiff::Timestamp::now().strftime("%Y%m%dT%H%M%SZ").to_string();
            let address = format!("{}{path}{}{query}", self.origin, if query.is_empty() { "" } else { "?" });
            let mut request = Request::builder().method(method).uri(address).header("x-amz-date", &at).header("x-amz-content-sha256", payload)
                .header("Authorization", self.signature(method, path, query, payload, &at));
            if let Some((kind, size)) = kind {
                request = request.header("Content-Type", kind).header("Content-Length", size);
            }
            let reply = agent().run(request.body(body()?).map_err(|e| Trouble::Other(e.to_string()))?);
            match reply {
                Ok(reply) if attempt == 4 || !again(reply.status().as_u16()) => return Ok(reply),
                Err(e) if attempt == 4 => return Err(Trouble::Offline(e.to_string())),
                _ => thread::sleep(Duration::from_millis(500 << attempt)),
            }
        }
        unreachable!()
    }

    fn plain(&self, method: &str, key: &str) -> Answer<Response<ureq::Body>> {
        self.ask(method, &self.path(key), "", &hash(b""), None, || Ok(()))
    }

    /// The keys that begin with this, page by page; and what is up to the next slash, if that is asked for.
    fn keys(&self, prefix: &str, folders: bool) -> Answer<(Vec<String>, Vec<String>)> {
        let (mut files, mut dirs, mut next) = (Vec::new(), Vec::new(), None::<String>);
        loop {
            let mut query = next.as_ref().map(|t| format!("continuation-token={}&", encoded(t))).unwrap_or_default();
            if folders {
                query += "delimiter=%2F&";
            }
            query += &format!("list-type=2&prefix={}", encoded(prefix));
            let text = bytes(good(self.ask("GET", &format!("{}/", self.base), &query, &hash(b""), None, || Ok(()))?)?)?;
            let text = String::from_utf8_lossy(&text);
            let doc = roxmltree::Document::parse(&text).map_err(|e| Trouble::Other(format!("The server's answer can't be read: {e}")))?;
            let of = |what: &str, part: &str| doc.descendants().filter(|n| n.tag_name().name() == what).filter_map(|n| n.children().find(|c| c.tag_name().name() == part)?.text().map(str::to_owned)).collect::<Vec<_>>();
            files.extend(of("Contents", "Key"));
            dirs.extend(of("CommonPrefixes", "Prefix"));
            next = doc.descendants().find(|n| n.tag_name().name() == "NextContinuationToken").and_then(|n| n.text()).map(str::to_owned);
            if next.is_none() {
                return Ok((files, dirs));
            }
        }
    }
}

fn prefix(path: &str) -> String {
    let path = path.trim_matches('/');
    if path.is_empty() { String::new() } else { format!("{path}/") }
}

impl Place for Bucket {
    fn read(&self, path: &str) -> Answer<Option<Vec<u8>>> {
        let reply = self.plain("GET", path)?;
        if reply.status() == 404 { Ok(None) } else { bytes(good(reply)?).map(Some) }
    }

    fn head(&self, path: &str) -> Answer<Option<Head>> {
        let reply = self.plain("HEAD", path)?;
        if reply.status() == 404 { Ok(None) } else { Ok(Some(head_of(&good(reply)?))) }
    }

    fn list(&self, path: &str) -> Answer<Vec<Entry>> {
        let from = prefix(path);
        let (files, dirs) = self.keys(&from, true)?;
        let name = |key: &String| key.strip_prefix(&from).map(|n| n.trim_end_matches('/').to_owned()).filter(|n| !n.is_empty() && !n.contains('/'));
        Ok(dirs.iter().filter_map(name).map(|name| Entry { name, is_folder: true }).chain(files.iter().filter_map(name).map(|name| Entry { name, is_folder: false })).collect())
    }

    fn write(&self, path: &str, body: &[u8], kind: &str) -> Answer<()> {
        good(self.ask("PUT", &self.path(path), "", &hash(body), Some((kind, body.len() as u64)), || Ok(body))?).map(|_| ())
    }

    /// There are none.
    fn make_folder(&self, _: &str) -> Answer<()> {
        Ok(())
    }

    fn delete_folder(&self, path: &str) -> Answer<()> {
        for key in self.keys(&prefix(path), false)?.0 {
            let reply = self.plain("DELETE", &key)?;
            if reply.status() != 404 {
                good(reply)?;
            }
        }
        Ok(())
    }

    fn send_file(&self, path: &str, from: &Path) -> Answer<()> {
        let open = || fs::File::open(from).map_err(|e| Trouble::Other(e.to_string()));
        let size = from.metadata().map_or(0, |m| m.len());
        good(self.ask("PUT", &self.path(path), "", UNSIGNED, Some(("application/octet-stream", size)), open)?).map(|_| ())
    }

    fn get_file(&self, path: &str, to: &Path, progress: &dyn Fn(u64, u64)) -> Answer<()> {
        save(good(self.plain("GET", path)?)?, to, progress)
    }
}

#[test]
fn requests_are_signed_as_amazon_says() {
    // The example of a list in its documents.
    let s = S3 { endpoint: "https://s3.amazonaws.com".into(), region: "us-east-1".into(), bucket: "x".into(), access_key_id: "AKIAIOSFODNN7EXAMPLE".into(), secret_access_key: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".into(), ..S3::default() };
    let bucket = Bucket { host: "examplebucket.s3.amazonaws.com".into(), ..Bucket::new(&s) };
    let signed = bucket.signature("GET", "/", "max-keys=2&prefix=J", &hash(b""), "20130524T000000Z");
    assert!(signed.ends_with("Signature=34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"), "{signed}");
}
