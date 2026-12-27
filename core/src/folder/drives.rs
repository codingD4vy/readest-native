//! Dropbox, OneDrive and Google Drive (Readest's providers/dropbox, onedrive and gdrive), by an app that the reader registers
//! there: a code is typed on their page or copied from it, so none of them has to lead back here.

use super::{Answer, Entry, HOME, Head, Kind, Place, Trouble, Ways, dav::{agent, bytes, save}};
use crate::web::encoded;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{collections::HashMap, fs, io::{Cursor, Read, Seek, SeekFrom}, path::Path, sync::{LazyLock, Mutex}, thread, time::{Duration, Instant}};
use ureq::{SendBody, http::{Request, Response}};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Drive {
    #[serde(flatten)]
    pub ways: Ways,
    pub client_id: String,
    /// Only Google wants one.
    pub client_secret: String,
    pub refresh_token: String,
    /// Whose it is, to be shown.
    pub account: String,
    /// A test's own server, in place of theirs.
    #[serde(skip)]
    pub server: String,
}

type Reply = Response<ureq::Body>;

/// What went wrong the last time isn't tried more often than this.
const TRIES: u32 = 5;
const MIB: u64 = 1 << 20;
const FOLDER: &str = "application/vnd.google-apps.folder";
const GRAPH: &str = "https://graph.microsoft.com/v1.0/me/drive/special/approot";

/// The tokens that open for an hour or so, by the ones that last; and what those were replaced with.
static OPEN: LazyLock<Mutex<HashMap<String, (String, Instant)>>> = LazyLock::new(Default::default);
static RENEWED: LazyLock<Mutex<HashMap<String, String>>> = LazyLock::new(Default::default);

fn held<T>(what: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

/// The one that lasts now, if another took its place.
pub fn renewed(token: &str) -> Option<String> {
    held(&RENEWED).get(token).cloned()
}

/// What the reader has to do to sign in: a page to open, and a code that is typed there, or that comes from there.
#[derive(Clone, Debug)]
pub struct Asked {
    pub address: String,
    pub code: Option<String>,
    secret: String,
    every: Duration,
    until: Instant,
}

pub struct There {
    kind: Kind,
    s: Drive,
    /// Google goes by ids: that of each path, and one at a time that makes folders.
    ids: Mutex<HashMap<String, String>>,
    makes: Mutex<()>,
}

fn json_of(mut reply: Reply) -> Value {
    serde_json::from_slice(&reply.body_mut().with_config().limit(64 << 20).read_to_vec().unwrap_or_default()).unwrap_or_default()
}

fn none() -> Answer<SendBody<'static>> {
    Ok(SendBody::none())
}

fn quoted(name: &str) -> String {
    name.replace('\\', "\\\\").replace('\'', "\\'")
}

/// In a header there is only ASCII.
fn in_header(v: &Value) -> String {
    v.to_string().chars().fold(String::new(), |mut out, c| {
        if (c as u32) < 0x7f { out.push(c) } else { c.encode_utf16(&mut [0; 2]).iter().for_each(|u| out += &format!("\\u{u:04x}")) }
        out
    })
}

impl There {
    pub fn new(kind: Kind, s: &Drive) -> Self {
        Self { kind, s: s.clone(), ids: Mutex::default(), makes: Mutex::default() }
    }

    fn at(&self, address: &str) -> String {
        if self.s.server.is_empty() { address.to_owned() } else { address.replacen("https:/", &self.s.server, 1) }
    }

    fn tokens(&self, address: &str, form: &[(&str, &str)]) -> Answer<(u16, Value)> {
        let secret = (self.kind == Kind::GoogleDrive).then_some(("client_secret", &*self.s.client_secret));
        let body = form.iter().copied().chain([("client_id", &*self.s.client_id)]).chain(secret).map(|(k, v)| format!("{k}={}", encoded(v))).collect::<Vec<_>>().join("&");
        let request = Request::builder().method("POST").uri(self.at(address)).header("Content-Type", "application/x-www-form-urlencoded").body(body).map_err(|e| Trouble::Other(e.to_string()))?;
        let reply = agent().run(request).map_err(|e| Trouble::Offline(e.to_string()))?;
        Ok((reply.status().as_u16(), json_of(reply)))
    }

    fn token_page(&self) -> &'static str {
        match self.kind {
            Kind::Dropbox => "https://api.dropboxapi.com/oauth2/token",
            Kind::OneDrive => "https://login.microsoftonline.com/common/oauth2/v2.0/token",
            _ => "https://oauth2.googleapis.com/token",
        }
    }

    fn token(&self, anew: bool) -> Answer<String> {
        let mut open = held(&OPEN);
        let known = renewed(&self.s.refresh_token).unwrap_or(self.s.refresh_token.clone());
        if let Some((token, until)) = open.get(&known).filter(|_| !anew) && *until > Instant::now() {
            return Ok(token.clone());
        }
        let (status, got) = self.tokens(self.token_page(), &[("grant_type", "refresh_token"), ("refresh_token", &known)])?;
        let token = match status {
            200 => got["access_token"].as_str().ok_or(Trouble::Refused)?.to_owned(),
            400 | 401 => return Err(Trouble::Refused),
            status => return Err(Trouble::of(status)),
        };
        let lasts = match got["refresh_token"].as_str().filter(|t| *t != known) {
            Some(new) => {
                held(&RENEWED).insert(self.s.refresh_token.clone(), new.to_owned());
                new.to_owned()
            }
            None => known,
        };
        open.insert(lasts, (token.clone(), Instant::now() + Duration::from_secs(got["expires_in"].as_u64().unwrap_or(3600).saturating_sub(120))));
        Ok(token)
    }

    /// Asks, again where it may help, and says what each of them calls its troubles.
    fn ask(&self, method: &str, address: &str, headers: &[(&str, String)], body: &dyn Fn() -> Answer<SendBody<'static>>) -> Answer<Reply> {
        let mut anew = false;
        for attempt in 0.. {
            let mut request = Request::builder().method(method).uri(self.at(address)).header("Authorization", format!("Bearer {}", self.token(anew)?));
            for (name, value) in headers {
                request = request.header(*name, value);
            }
            // One with nothing in it would go in pieces otherwise, which not all take.
            if method == "POST" && !headers.iter().any(|h| h.0 == "Content-Length") {
                request = request.header("Content-Length", "0");
            }
            let reply = match agent().run(request.body(body()?).map_err(|e| Trouble::Other(e.to_string()))?) {
                Ok(reply) if reply.status().is_success() || reply.status() == 308 => return Ok(reply),
                Ok(reply) => reply,
                Err(e) if attempt + 1 >= TRIES => return Err(Trouble::Offline(e.to_string())),
                Err(_) => { thread::sleep(self.waits(attempt)); continue }
            };
            let status = reply.status().as_u16();
            if status == 401 && !anew {
                anew = true;
                continue;
            }
            let after = reply.headers().get("retry-after").and_then(|v| v.to_str().ok()?.parse().ok()).map(|s: u64| Duration::from_secs(s.min(60)));
            let said = json_of(reply).to_string();
            let has = |words: &[&str]| words.iter().any(|w| said.contains(w));
            // Some say in words that it is too much at once.
            let busy = [408, 429].contains(&status) || status >= 500 || status == 409 && has(&["too_many_write_operations"])
                || status == 403 && has(&["ateLimitExceeded", "dailyLimitExceeded", "quotaExceeded", "backendError", "activityLimitReached", "quotaLimitReached"]);
            if busy && attempt + 1 < TRIES {
                thread::sleep(after.unwrap_or(self.waits(attempt)));
                continue;
            }
            if status == 404 {
                held(&self.ids).clear();
            }
            return Err(match status {
                _ if busy => Trouble::Offline(format!("status {status}")),
                409 if has(&["not_found/"]) => Trouble::Missing,
                409 if self.kind == Kind::Dropbox && !has(&["conflict"]) => Trouble::Other(format!("Sync failed (status {status})")),
                _ => Trouble::of(status),
            });
        }
        unreachable!()
    }

    fn waits(&self, attempt: u32) -> Duration {
        Duration::from_millis(if self.s.server.is_empty() { 500 << attempt } else { 1 })
    }

    fn sends(&self, method: &str, address: &str, kind: &str, body: &[u8]) -> Answer<Reply> {
        self.ask(method, address, &[("Content-Type", kind.to_owned()), ("Content-Length", body.len().to_string())], &|| Ok(SendBody::from_owned_reader(Cursor::new(body.to_vec()))))
    }

    fn sends_json(&self, method: &str, address: &str, body: &Value) -> Answer<Reply> {
        self.sends(method, address, "application/json", body.to_string().as_bytes())
    }

    /// Who it is that signed in.
    fn who(&self) -> Answer<String> {
        let got = match self.kind {
            Kind::Dropbox => self.ask("POST", "https://api.dropboxapi.com/2/users/get_current_account", &[], &none)?,
            Kind::OneDrive => self.ask("GET", "https://graph.microsoft.com/v1.0/me", &[], &none)?,
            _ => self.ask("GET", "https://www.googleapis.com/drive/v3/about?fields=user(emailAddress)", &[], &none)?,
        };
        let got = json_of(got);
        Ok([&got["email"], &got["userPrincipalName"], &got["user"]["emailAddress"]].into_iter().find_map(Value::as_str).unwrap_or_default().to_owned())
    }

    fn dropbox(&self, what: &str, of: &Value) -> Answer<Value> {
        self.sends_json("POST", &format!("https://api.dropboxapi.com/2/files/{what}"), of).map(json_of)
    }

    fn dropbox_content(&self, what: &str, of: &Value, size: u64, body: &dyn Fn() -> Answer<SendBody<'static>>) -> Answer<Reply> {
        let mut headers = vec![("Dropbox-API-Arg", in_header(of))];
        if what != "download" {
            headers.extend([("Content-Type", "application/octet-stream".to_owned()), ("Content-Length", size.to_string())]);
        }
        self.ask("POST", &format!("https://content.dropboxapi.com/2/files/{what}"), &headers, body)
    }

    /// Google's own folders and files are looked up by name in the one before; of two that were made at once all take the same.
    fn id(&self, path: &str) -> Answer<Option<String>> {
        let (mut id, mut so_far) = ("root".to_owned(), String::new());
        for name in path.split('/').filter(|n| !n.is_empty()) {
            so_far += &format!("/{name}");
            let known = held(&self.ids).get(&so_far).cloned();
            id = match known {
                Some(id) => id,
                None => {
                    let q = format!("name = '{}' and '{id}' in parents and trashed = false", quoted(name));
                    let got = json_of(self.ask("GET", &format!("https://www.googleapis.com/drive/v3/files?q={}&fields=files(id)&spaces=drive&pageSize=100", encoded(&q)), &[], &none)?);
                    let Some(id) = got["files"].as_array().into_iter().flatten().filter_map(|f| f["id"].as_str()).min().map(str::to_owned) else { return Ok(None) };
                    held(&self.ids).insert(so_far.clone(), id.clone());
                    id
                }
            };
        }
        Ok(Some(id))
    }

    /// The name and the folder that a new file has.
    fn new_one(&self, path: &str, kind: Option<&str>) -> Answer<Value> {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let parent = self.id(folder)?.ok_or(Trouble::Missing)?;
        let mut new = json!({ "name": name, "parents": [parent] });
        if let Some(kind) = kind {
            new["mimeType"] = kind.into();
        }
        Ok(new)
    }

    /// Sends what is long in parts, each from where the last ended.
    fn send_long(&self, path: &str, size: u64, body: &dyn Fn(u64, u64) -> Answer<SendBody<'static>>) -> Answer<()> {
        match self.kind {
            Kind::Dropbox => {
                let commit = json!({ "path": path, "mode": "overwrite", "mute": true });
                if size <= 150 * MIB {
                    return self.dropbox_content("upload", &commit, size, &|| body(0, size)).map(|_| ());
                }
                let session = json_of(self.dropbox_content("upload_session/start", &json!({ "close": false }), 0, &none)?)["session_id"].clone();
                let (part, mut at) = (128 * MIB, 0);
                while at < size {
                    let long = part.min(size - at);
                    self.dropbox_content("upload_session/append_v2", &json!({ "cursor": { "session_id": session, "offset": at }, "close": at + long >= size }), long, &|| body(at, long))?;
                    at += long;
                }
                self.dropbox_content("upload_session/finish", &json!({ "cursor": { "session_id": session, "offset": size }, "commit": commit }), 0, &none).map(|_| ())
            }
            Kind::OneDrive => {
                let session = json_of(self.sends_json("POST", &format!("{GRAPH}:{}:/createUploadSession", plain(path)), &json!({ "item": { "@microsoft.graph.conflictBehavior": "replace" } }))?);
                let to = session["uploadUrl"].as_str().ok_or(Trouble::Other("Sync failed (no address to send to)".into()))?;
                let (part, mut at) = (160 * 320 * 1024, 0);
                while at < size {
                    let long = part.min(size - at);
                    // That address opens by itself.
                    let request = Request::builder().method("PUT").uri(to).header("Content-Length", long).header("Content-Range", format!("bytes {at}-{}/{size}", at + long - 1)).body(body(at, long)?).map_err(|e| Trouble::Other(e.to_string()))?;
                    super::dav::good(agent().run(request).map_err(|e| Trouble::Offline(e.to_string()))?)?;
                    at += long;
                }
                Ok(())
            }
            _ => {
                let headers = [("X-Upload-Content-Type", "application/octet-stream".to_owned()), ("X-Upload-Content-Length", size.to_string())];
                let start = |method: &str, address: String, of: Value| {
                    let text = of.to_string();
                    let headers = headers.iter().cloned().chain([("Content-Type", "application/json; charset=UTF-8".to_owned()), ("Content-Length", text.len().to_string())]).collect::<Vec<_>>();
                    self.ask(method, &address, &headers, &|| Ok(SendBody::from_owned_reader(Cursor::new(text.clone().into_bytes()))))
                };
                let reply = match self.id(path)? {
                    Some(id) => start("PATCH", format!("https://www.googleapis.com/upload/drive/v3/files/{id}?uploadType=resumable"), json!({}))?,
                    None => start("POST", "https://www.googleapis.com/upload/drive/v3/files?uploadType=resumable&fields=id".into(), self.new_one(path, None)?)?,
                };
                let to = reply.headers().get("location").and_then(|v| v.to_str().ok()).ok_or(Trouble::Other("Sync failed (no address to send to)".into()))?.to_owned();
                let request = Request::builder().method("PUT").uri(to).header("Content-Length", size).body(body(0, size)?).map_err(|e| Trouble::Other(e.to_string()))?;
                super::dav::good(agent().run(request).map_err(|e| Trouble::Offline(e.to_string()))?).map(|_| ())
            }
        }
    }

    fn get(&self, path: &str) -> Answer<Reply> {
        match self.kind {
            Kind::Dropbox => self.dropbox_content("download", &json!({ "path": path }), 0, &none),
            Kind::OneDrive => self.ask("GET", &format!("{GRAPH}:{}:/content", plain(path)), &[], &none),
            _ => {
                let id = self.id(path)?.ok_or(Trouble::Missing)?;
                self.ask("GET", &format!("https://www.googleapis.com/drive/v3/files/{id}?alt=media"), &[], &none)
            }
        }
    }

    /// The first step of signing in.
    pub fn sign_in(&self) -> Answer<Asked> {
        let hour = Instant::now() + Duration::from_secs(3600);
        if self.kind == Kind::Dropbox {
            use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
            let secret = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
            let challenge = URL_SAFE_NO_PAD.encode(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, secret.as_bytes()));
            let address = format!("https://www.dropbox.com/oauth2/authorize?client_id={}&response_type=code&code_challenge={challenge}&code_challenge_method=S256&token_access_type=offline&scope={}", encoded(&self.s.client_id), encoded("account_info.read files.metadata.read files.content.read files.content.write"));
            return Ok(Asked { address, code: None, secret, every: Duration::ZERO, until: hour });
        }
        let (page, scope) = match self.kind {
            Kind::OneDrive => ("https://login.microsoftonline.com/common/oauth2/v2.0/devicecode", "Files.ReadWrite.AppFolder offline_access User.Read"),
            _ => ("https://oauth2.googleapis.com/device/code", "https://www.googleapis.com/auth/drive.file"),
        };
        let (status, got) = self.tokens(page, &[("scope", scope)])?;
        let text = |key: &str| got[key].as_str().map(str::to_owned);
        match (text("verification_uri").or(text("verification_url")), text("user_code"), text("device_code")) {
            (Some(address), code @ Some(_), Some(secret)) => Ok(Asked { address, code, secret, every: Duration::from_secs(got["interval"].as_u64().unwrap_or(5)), until: Instant::now() + Duration::from_secs(got["expires_in"].as_u64().unwrap_or(900)) }),
            _ => Err(refused(status, &got)),
        }
    }

    /// The second: with the code that was copied, or once the reader typed theirs. `goes_on` says whether it is still wanted.
    pub fn signed_in(mut self, asked: &Asked, code: &str, goes_on: &dyn Fn() -> bool) -> Answer<Drive> {
        let got = loop {
            let (status, got) = match asked.code {
                None => self.tokens(self.token_page(), &[("grant_type", "authorization_code"), ("code", code.trim()), ("code_verifier", &asked.secret)])?,
                Some(_) => {
                    // Looked at often, so that it stops soon.
                    let next = Instant::now() + asked.every;
                    while Instant::now() < next {
                        if !goes_on() {
                            return Err(Trouble::Other("Sign-in was cancelled".into()));
                        }
                        thread::sleep(Duration::from_millis(200));
                    }
                    self.tokens(self.token_page(), &[("grant_type", "urn:ietf:params:oauth:grant-type:device_code"), ("device_code", &asked.secret)])?
                }
            };
            match got["error"].as_str() {
                Some("authorization_pending") if Instant::now() < asked.until => {}
                Some("slow_down") if Instant::now() < asked.until => thread::sleep(Duration::from_secs(5)),
                None if status == 200 => break got,
                _ => return Err(refused(status, &got)),
            }
        };
        self.s.refresh_token = got["refresh_token"].as_str().ok_or(Trouble::Other("No lasting sign-in was given".into()))?.to_owned();
        self.s.account = self.who()?;
        self.list(HOME).or_else(|e| if e == Trouble::Missing { Ok(Vec::new()) } else { Err(e) })?;
        self.s.refresh_token = renewed(&self.s.refresh_token).unwrap_or(self.s.refresh_token);
        Ok(self.s)
    }
}

fn refused(status: u16, got: &Value) -> Trouble {
    // Microsoft's go on with numbers in further lines.
    let said = got["error_description"].as_str().or(got["error"].as_str()).and_then(|t| t.lines().next()).map(str::to_owned);
    Trouble::Other(said.unwrap_or(format!("Unexpected server response (status {status})")))
}

fn plain(path: &str) -> String {
    path.split('/').map(encoded).collect::<Vec<_>>().join("/")
}

/// None for what isn't there.
fn or_none<T>(got: Answer<T>) -> Answer<Option<T>> {
    match got { Ok(v) => Ok(Some(v)), Err(Trouble::Missing) => Ok(None), Err(e) => Err(e) }
}

impl Place for There {
    fn read(&self, path: &str) -> Answer<Option<Vec<u8>>> {
        or_none(self.get(path).and_then(bytes))
    }

    fn head(&self, path: &str) -> Answer<Option<Head>> {
        let got = match self.kind {
            Kind::Dropbox => self.dropbox("get_metadata", &json!({ "path": path })),
            Kind::OneDrive => self.ask("GET", &format!("{GRAPH}:{}?$select=size,cTag,file,folder", plain(path)), &[], &none).map(json_of),
            _ => self.id(path).and_then(|id| id.ok_or(Trouble::Missing)).and_then(|id| self.ask("GET", &format!("https://www.googleapis.com/drive/v3/files/{id}?fields=size,md5Checksum"), &[], &none)).map(json_of),
        };
        Ok(or_none(got)?.map(|v| Head { size: v["size"].as_u64().or(v["size"].as_str().and_then(|s| s.parse().ok())), etag: ["rev", "cTag", "md5Checksum"].iter().find_map(|k| v[*k].as_str()).map(str::to_owned) }))
    }

    fn list(&self, path: &str) -> Answer<Vec<Entry>> {
        let mut out = Vec::new();
        let mut take = |all: &Value| out.extend(all.as_array().into_iter().flatten().filter(|e| e[".tag"] != "deleted").filter_map(|e| Some(Entry { name: e["name"].as_str()?.to_owned(), is_folder: e[".tag"] == "folder" || !e["folder"].is_null() || e["mimeType"] == FOLDER })));
        match self.kind {
            Kind::Dropbox => {
                let mut page = self.dropbox("list_folder", &json!({ "path": path, "limit": 2000 }))?;
                loop {
                    take(&page["entries"]);
                    if page["has_more"] != true { break }
                    page = self.dropbox("list_folder/continue", &json!({ "cursor": page["cursor"] }))?;
                }
            }
            Kind::OneDrive => {
                let mut next = Some(format!("{GRAPH}:{}:/children?$select=name,size,cTag,file,folder&$top=200", plain(path)));
                while let Some(address) = next {
                    let page = json_of(self.ask("GET", &address, &[], &none)?);
                    take(&page["value"]);
                    next = page["@odata.nextLink"].as_str().map(str::to_owned);
                }
            }
            _ => {
                let id = self.id(path)?.ok_or(Trouble::Missing)?;
                let mut next = Some(String::new());
                while let Some(page) = next {
                    let got = json_of(self.ask("GET", &format!("https://www.googleapis.com/drive/v3/files?q={}&fields=nextPageToken,files(name,mimeType)&spaces=drive&pageSize=1000{page}", encoded(&format!("'{id}' in parents and trashed = false"))), &[], &none)?);
                    take(&got["files"]);
                    next = got["nextPageToken"].as_str().map(|t| format!("&pageToken={}", encoded(t)));
                }
            }
        }
        Ok(out)
    }

    fn write(&self, path: &str, body: &[u8], kind: &str) -> Answer<()> {
        let long = |from: u64, n: u64| Ok(SendBody::from_owned_reader(Cursor::new(body[from as usize..(from + n) as usize].to_vec())));
        match self.kind {
            Kind::OneDrive => self.sends("PUT", &format!("{GRAPH}:{}:/content", plain(path)), kind, body).map(|_| ()),
            Kind::GoogleDrive if body.len() as u64 <= 5 * MIB => match self.id(path)? {
                Some(id) => self.sends("PATCH", &format!("https://www.googleapis.com/upload/drive/v3/files/{id}?uploadType=media"), kind, body).map(|_| ()),
                None => {
                    let edge = "readest-3f9a2c17";
                    let whole = [format!("--{edge}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n{}\r\n--{edge}\r\nContent-Type: {kind}\r\n\r\n", self.new_one(path, Some(kind))?).as_bytes(), body, format!("\r\n--{edge}--").as_bytes()].concat();
                    self.sends("POST", "https://www.googleapis.com/upload/drive/v3/files?uploadType=multipart&fields=id", &format!("multipart/related; boundary={edge}"), &whole).map(|_| ())
                }
            },
            _ => self.send_long(path, body.len() as u64, &long),
        }
    }

    /// The others make what a file is to go into.
    fn make_folder(&self, path: &str) -> Answer<()> {
        if self.kind != Kind::GoogleDrive {
            return Ok(());
        }
        let _one = held(&self.makes);
        if self.id(path)?.is_none() {
            let made = json_of(self.sends_json("POST", "https://www.googleapis.com/drive/v3/files?fields=id", &self.new_one(path, Some(FOLDER))?)?);
            // Another device may have made it just now, too.
            if self.id(path)?.is_none() && let Some(id) = made["id"].as_str() {
                held(&self.ids).insert(path.to_owned(), id.to_owned());
            }
        }
        Ok(())
    }

    fn delete_folder(&self, path: &str) -> Answer<()> {
        let done = match self.kind {
            Kind::Dropbox => self.dropbox("delete_v2", &json!({ "path": path })).map(|_| ()),
            Kind::OneDrive => self.ask("DELETE", &format!("{GRAPH}:{}", plain(path)), &[], &none).map(|_| ()),
            _ => match self.id(path)? {
                Some(id) => {
                    let done = self.ask("DELETE", &format!("https://www.googleapis.com/drive/v3/files/{id}"), &[], &none).map(|_| ());
                    held(&self.ids).clear();
                    done
                }
                None => Ok(()),
            },
        };
        or_none(done).map(|_| ())
    }

    fn send_file(&self, path: &str, from: &Path) -> Answer<()> {
        let bad = |e: std::io::Error| Trouble::Other(e.to_string());
        let size = fs::metadata(from).map_err(bad)?.len();
        if size == 0 {
            return self.write(path, b"", "application/octet-stream");
        }
        self.send_long(path, size, &|at, long| {
            let mut file = fs::File::open(from).map_err(bad)?;
            file.seek(SeekFrom::Start(at)).map_err(bad)?;
            Ok(SendBody::from_owned_reader(file.take(long)))
        })
    }

    fn get_file(&self, path: &str, to: &Path, progress: &dyn Fn(u64, u64)) -> Answer<()> {
        save(self.get(path)?, to, progress)
    }
}

#[cfg(test)]
#[path = "drives_tests.rs"]
mod tests;
