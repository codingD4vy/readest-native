//! KOReader's sync server: how far a book is read, for every app that reads the same file. After
//! Readest's KOSyncClient.ts.

use crate::{
    Result,
    library::Book,
    web::{self, Headers},
};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

/// Readest's settings for it. The key is a hash of the password, as KOReader sends it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Kosync {
    pub enabled: bool,
    pub server_url: String,
    pub username: String,
    pub userkey: String,
    pub device_id: String,
    pub device_name: String,
    /// `prompt`, `silent`, `send` or `receive`.
    pub strategy: String,
    /// `binary` or `filename`: by what a book is known there.
    pub checksum_method: String,
    /// Of that name: `original`, `author-title` or `title-author`.
    pub filename_format: Option<String>,
    pub send_metadata: bool,
    pub custom_headers: Headers,
    pub allow_self_signed_cert: bool,
}

impl Default for Kosync {
    fn default() -> Self {
        Self {
            enabled: false, server_url: "https://sync.koreader.rocks/".into(), username: String::new(), userkey: String::new(), device_id: String::new(), device_name: String::new(),
            strategy: "prompt".into(), checksum_method: "binary".into(), filename_format: None, send_metadata: false, custom_headers: Headers::new(), allow_self_signed_cert: false,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Progress {
    /// A place as KOReader writes it, a page's number, or one of Readest's CFIs.
    pub progress: Option<String>,
    pub percentage: Option<f64>,
    /// Seconds since 1970.
    pub timestamp: Option<u64>,
    pub device: Option<String>,
    pub device_id: Option<String>,
}

fn hash(text: &str) -> String {
    Md5::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

impl Kosync {
    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.server_url.trim().trim_end_matches('/'))
    }

    fn ask(&self, method: &str, path: &str, body: Option<Value>, signs: bool) -> Result<(u16, Value)> {
        let failed = |e: ureq::Error| e.to_string();
        let agent = web::agent(self.allow_self_signed_cert);
        let mut head: Vec<(&str, &str)> = self.custom_headers.iter().map(|h| (h.0.as_str(), h.1.as_str())).collect();
        head.push(("accept", "application/vnd.koreader.v1+json"));
        if signs {
            head.extend([("x-auth-user", self.username.as_str()), ("x-auth-key", &self.userkey)]);
        }
        let mut answer = match (method, body) {
            ("GET", _) => head.iter().fold(agent.get(self.url(path)), |r, h| r.header(h.0, h.1)).call(),
            ("PUT", body) => head.iter().fold(agent.put(self.url(path)), |r, h| r.header(h.0, h.1)).send_json(body.unwrap_or_default()),
            (_, body) => head.iter().fold(agent.post(self.url(path)), |r, h| r.header(h.0, h.1)).send_json(body.unwrap_or_default()),
        }.map_err(failed)?;
        let text = answer.body_mut().with_config().limit(1 << 20).read_to_string().unwrap_or_default();
        Ok((answer.status().as_u16(), serde_json::from_str(&text).unwrap_or_default()))
    }

    /// Signs in, or makes an account of a name that nobody has. The key to keep is in what it gives.
    pub fn connect(mut self, password: &str) -> Result<Self> {
        self.userkey = hash(password);
        let not_one = "Not a KOReader Sync server. Check the Server URL.";
        let (status, said) = self.ask("GET", "/users/auth", None, true)?;
        match status {
            200..300 if said.is_object() => {}
            200..300 => return Err(not_one.into()),
            401 => {
                let (status, said) = self.ask("POST", "/users/create", Some(json!({ "username": self.username, "password": self.userkey })), false)?;
                match status {
                    200..300 if said.is_object() => {}
                    200..300 => return Err(not_one.into()),
                    402 => return Err("Invalid credentials.".into()),
                    _ => return Err(said["message"].as_str().unwrap_or("Registration failed.").into()),
                }
            }
            _ => return Err(said["message"].as_str().map_or_else(|| format!("Authorization failed with status: {status}"), str::to_owned)),
        }
        self.enabled = true;
        if self.device_id.is_empty() {
            self.device_id = uuid::Uuid::new_v4().simple().to_string().to_uppercase();
        }
        Ok(self)
    }

    /// Whether it still lets the reader in. Nobody is registered by it.
    pub fn answers(&self) -> Result<()> {
        match self.ask("GET", "/users/auth", None, true)? {
            (200..300, said) if said.is_object() => Ok(()),
            (200..300, _) => Err("Not a KOReader Sync server. Check the Server URL.".into()),
            (401, _) => Err("Invalid credentials.".into()),
            (status, _) => Err(format!("Authorization failed with status: {status}")),
        }
    }

    /// What a book is called there: by what is in its file, or by the file's name.
    pub fn document(&self, book: &Book) -> String {
        if self.checksum_method == "filename" { hash(&self.file_name(book)) } else { book.hash.clone() }
    }

    /// The name of its file there: the one the reader gave it, or that by the format.
    pub fn file_name(&self, book: &Book) -> String {
        let own = book.metadata.as_ref().and_then(|m| m["kosyncFilename"].as_str()).filter(|n| !n.is_empty());
        own.map_or_else(|| Self::named(book, self.filename_format.as_deref()), str::to_owned)
    }

    pub fn named(book: &Book, format: Option<&str>) -> String {
        let kind = crate::formats::ending(&book.format);
        let title = &book.title;
        let name = match format {
            Some("author-title") if !book.author.is_empty() => format!("{} - {title}", book.author),
            Some("title-author") if !book.author.is_empty() => format!("{title} - {}", book.author),
            Some("author-title" | "title-author") => title.clone(),
            _ => return book.original_filename.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| format!("{title}.{kind}")),
        };
        let name = name.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|'], "_");
        format!("{}.{kind}", name.trim_end_matches(|c: char| c == '.' || c.is_whitespace()))
    }

    pub fn get(&self, book: &Book) -> Result<Option<Progress>> {
        let (status, said) = self.ask("GET", &format!("/syncs/progress/{}", self.document(book)), None, true)?;
        match status {
            200..300 => {}
            404 => return Ok(None),
            _ => return Err(format!("HTTP {status}")),
        }
        let found: Progress = serde_json::from_value(said).unwrap_or_default();
        let any = found.progress.as_ref().is_some_and(|p| !p.is_empty()) || found.percentage.is_some_and(f64::is_finite);
        Ok(any.then_some(found))
    }

    pub fn put(&self, book: &Book, progress: &str, percentage: f64) -> Result<()> {
        let name = if self.device_name.is_empty() { default_name() } else { self.device_name.clone() };
        let mut body = json!({ "document": self.document(book), "progress": progress, "percentage": percentage, "device": name, "device_id": self.device_id });
        if self.send_metadata {
            let file = format!("{}.{}", crate::cloud::safe_name(book.source_title.as_ref().unwrap_or(&book.title)), crate::formats::ending(&book.format));
            body["metadata"] = json!({ "filename": file, "title": book.title, "authors": book.author });
        }
        match self.ask("PUT", "/syncs/progress", Some(body), true)?.0 {
            200..300 => Ok(()),
            status => Err(format!("HTTP {status}")),
        }
    }
}

pub fn default_name() -> String {
    format!("Readest ({})", if cfg!(windows) { "Windows" } else if cfg!(target_os = "android") { "Android" } else if cfg!(target_os = "ios") { "iOS" } else if cfg!(target_os = "macos") { "macOS" } else { "Linux" })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::HashMap, io::{Read, Write}, net::TcpListener, sync::{Arc, Mutex}, thread};

    /// A small server of the same kind.
    fn serve() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}", listener.local_addr().unwrap());
        let users: Arc<Mutex<(HashMap<String, String>, HashMap<String, Value>)>> = Arc::default();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let (mut stream, users) = (stream.unwrap(), users.clone());
                thread::spawn(move || {
                    let mut all = Vec::new();
                    let mut buffer = [0; 4096];
                    let (head, body) = loop {
                        let n = stream.read(&mut buffer).unwrap();
                        all.extend_from_slice(&buffer[..n]);
                        let text = String::from_utf8_lossy(&all).into_owned();
                        let Some((head, body)) = text.split_once("\r\n\r\n") else { continue };
                        let head = head.to_lowercase();
                        let long: usize = head.lines().find_map(|l| l.strip_prefix("content-length: ")).map_or(0, |l| l.parse().unwrap());
                        if body.len() >= long {
                            break (head, body.to_owned());
                        }
                    };
                    let of = |name: &str| head.lines().find_map(|l| l.strip_prefix(&format!("{name}: "))).unwrap_or_default().to_owned();
                    let mut state = users.lock().unwrap();
                    let known = state.0.get(&of("x-auth-user")).is_some_and(|k| *k == of("x-auth-key"));
                    let body: Value = serde_json::from_str(&body).unwrap_or_default();
                    let path = head.split(' ').nth(1).unwrap().to_owned();
                    let (status, said) = if path == "/users/create" {
                        let name = body["username"].as_str().unwrap().to_owned();
                        if state.0.contains_key(&name) { (402, json!({ "message": "taken" })) } else { state.0.insert(name, body["password"].as_str().unwrap().into()); (201, json!({ "username": "x" })) }
                    } else if !known {
                        (401, json!({ "message": "Unauthorized" }))
                    } else if path == "/syncs/progress" {
                        state.1.insert(body["document"].as_str().unwrap().into(), body);
                        (200, json!({}))
                    } else if let Some(document) = path.strip_prefix("/syncs/progress/") {
                        (200, state.1.get(document).cloned().unwrap_or(json!({})))
                    } else {
                        (200, json!({ "authorized": "OK" }))
                    };
                    let said = said.to_string();
                    write!(stream, "HTTP/1.1 {status} x\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{said}", said.len()).unwrap();
                });
            }
        });
        address
    }

    #[test]
    fn it_signs_in_and_keeps_a_place() {
        let own = Kosync { server_url: serve(), username: "ann".into(), ..Default::default() };
        // Nobody has the name: it is hers now.
        let ann = own.clone().connect("a pass").unwrap();
        assert!(ann.enabled && ann.userkey.len() == 32 && !ann.device_id.is_empty());
        assert_eq!(own.clone().connect("another").unwrap_err(), "Invalid credentials.");
        let book = Book { hash: "abc".into(), title: "A: Book.".into(), author: "Ann".into(), format: "EPUB".into(), ..Default::default() };
        assert_eq!(ann.get(&book).unwrap(), None);
        ann.put(&book, "/body/DocFragment[2]/body/p/text().3", 0.25).unwrap();
        let found = own.connect("a pass").unwrap().get(&book).unwrap().unwrap();
        assert_eq!((found.progress.as_deref(), found.percentage), (Some("/body/DocFragment[2]/body/p/text().3"), Some(0.25)));
        assert_eq!(Kosync { filename_format: Some("author-title".into()), ..ann }.file_name(&book), "Ann - A_ Book.epub");
    }
}
