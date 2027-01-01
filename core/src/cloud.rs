//! Readest's servers: signing in, rows of books, positions and notes, and book files. Calls
//! block: they are for `sync`'s threads.

use crate::{
    Result,
    library::{self, Book, Config, Note, now},
    replica::Row,
    shared::{Keys, Moving, SALTED},
    vocabulary,
};
use crate::speech::{Said, Trouble, Word};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value, json};
use std::{
    fmt, fs,
    io::{Read, Seek, SeekFrom, Write},
    ops::Range,
    path::{Path, PathBuf},
    sync::{Mutex, atomic::{AtomicU64, Ordering}, mpsc},
    thread,
    time::Duration,
};

/// Rows of books in one answer, and in one request.
pub(crate) const PAGE: usize = 1000;
const BATCH: usize = 100;
/// How much of a book one request gets, and how many there are at once. As in Readest's app: the
/// storage is slow for a connection, not for all of them together.
const PART: u64 = 1024 * 1024;
const AT_ONCE: usize = 8;
/// A part or a cover that takes longer is stuck.
const STUCK: Duration = Duration::from_secs(300);

/// Where the servers are: Readest's own, unless a `server.json` in the data folder names another.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Server {
    /// `https://web.readest.com/api`
    pub api: String,
    /// The hosts of the sign-in service: the first that can be reached answers.
    pub auth: Vec<String>,
    /// The sign-in service's public key.
    pub key: String,
    /// `r2` or `s3`, which name files differently.
    #[serde(default)]
    pub storage: Option<String>,
}

impl Default for Server {
    fn default() -> Self {
        Self {
            api: "https://web.readest.com/api".into(),
            // Some networks block the second.
            auth: vec!["https://auth-cf.readest.com".into(), "https://vbsyxfusjjqdxkjqlysc.supabase.co".into()],
            // Public: it is in every copy of Readest, and allows nothing without a sign-in.
            key: include_str!("cloud-key.txt").trim().into(),
            storage: None,
        }
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub email: String,
    pub name: Option<String>,
    /// The address of their picture.
    picture: Option<String>,
    access_token: String,
    refresh_token: String,
    /// Seconds since 1970.
    expires_at: u64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Error {
    /// No answer: worth trying again later.
    Offline,
    /// The sign-in has ended.
    SignedOut,
    Other(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Offline => f.write_str("Can't reach Readest. Is this device online?"),
            Error::SignedOut => f.write_str("Please sign in to Readest again."),
            Error::Other(e) => f.write_str(e),
        }
    }
}

impl From<Error> for String {
    fn from(e: Error) -> Self {
        e.to_string()
    }
}

impl From<ureq::Error> for Error {
    fn from(e: ureq::Error) -> Self {
        use ureq::Error::*;
        match e {
            Timeout(_) | HostNotFound | ConnectionFailed | Io(_) | ConnectProxyFailed(_) => Error::Offline,
            e => Error::Other(e.to_string()),
        }
    }
}

pub type Answer<T> = std::result::Result<T, Error>;

/// A link that others get a book with.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Share {
    pub token: String,
    pub url: String,
    pub expires_at: String,
}

/// A shared book that is the reader's now.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Taken {
    pub book_hash: String,
    /// Where who shared it was in it.
    pub cfi: Option<String>,
    pub already_owned: bool,
}

/// A sign-in to approve in a browser that is signed in to Readest.
#[derive(Clone, Debug, Deserialize)]
pub struct Code {
    device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub verification_uri_complete: String,
    pub interval: u64,
    pub expires_in: u64,
}

/// A device signed in to the account.
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub client: Option<String>,
    pub os: Option<String>,
    pub last_active_at: String,
    pub current: bool,
}

#[derive(Clone, Debug, Deserialize)]
pub struct Devices {
    pub devices: Vec<Device>,
    /// How many the account's plan syncs on.
    pub limit: Option<usize>,
    /// This one is too many: another has to be signed out first.
    pub blocked: bool,
}

/// What of a book is asked for.
#[derive(Clone, Copy)]
pub struct Of<'a> {
    pub hash: &'a str,
    pub meta_hash: Option<&'a str>,
}

pub struct Cloud {
    server: Server,
    custom: bool,
    agent: ureq::Agent,
    /// For files, which take as long as they take.
    files: ureq::Agent,
    path: PathBuf,
    account: Mutex<Option<Account>>,
}

impl Cloud {
    pub fn open(dir: &Path) -> Result<Self> {
        let custom: Option<Server> = library::load(&dir.join("server.json"))?;
        let path = dir.join("account.json");
        // A damaged sign-in is no more than a sign-in to do again.
        let account = library::load(&path).unwrap_or_default();
        let system = if cfg!(windows) { "Windows NT 10.0; Win64; x64" } else if cfg!(target_os = "android") { "Linux; Android" } else if cfg!(target_os = "macos") { "Macintosh; Intel Mac OS X 10_15_7" } else { "X11; Linux x86_64" };
        let config = || {
            ureq::Agent::config_builder()
                .http_status_as_error(false)
                .user_agent(format!("Mozilla/5.0 ({system}) Readest-Native/{}", env!("CARGO_PKG_VERSION")))
                .timeout_connect(Some(Duration::from_secs(10)))
        };
        Ok(Self {
            custom: custom.is_some(),
            server: custom.unwrap_or_default(),
            agent: config().timeout_global(Some(Duration::from_secs(20))).build().into(),
            files: config()
                .timeout_recv_response(Some(Duration::from_secs(60)))
                .max_idle_connections(4 * AT_ONCE)
                .max_idle_connections_per_host(3 * AT_ONCE)
                .build()
                .into(),
            path,
            account: Mutex::new(account),
        })
    }

    pub fn account(&self) -> Option<Account> {
        self.account.lock().unwrap().clone()
    }

    fn keep(&self, account: Option<Account>) {
        // Not kept, the sign-in lasts until the app ends.
        keep(&self.path, account.as_ref());
        *self.account.lock().unwrap() = account;
    }

    /// The reader's own picture, if the account has one. It is fetched once and kept in the library's folder.
    pub fn face(&self, dir: &Path) -> Option<PathBuf> {
        let from = self.account()?.picture.filter(|p| p.starts_with("https://"))?;
        let mut name = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&from, &mut name);
        let path = dir.join("Cache").join(format!("avatar-{:016x}", std::hash::Hasher::finish(&name)));
        if !path.exists() {
            // Without the sign-in: that is nobody's but Readest's.
            let bytes = crate::web::agent(false).get(&from).call().ok()?.body_mut().with_config().limit(4 << 20).read_to_vec().ok()?;
            crate::picture(&bytes)?;
            crate::library::store_text(&path, &bytes).ok()?;
        }
        Some(path)
    }

    /// Asks the sign-in service, by the first of its hosts that answers.
    fn auth(&self, path: &str, token: Option<&str>, body: &Value) -> Answer<Value> {
        let mut last = Error::Offline;
        for host in &self.server.auth {
            let mut request = self.agent.post(format!("{host}/auth/v1/{path}")).header("apikey", &self.server.key);
            if let Some(token) = token {
                request = request.header("Authorization", format!("Bearer {token}"));
            }
            match request.send_json(body).map_err(Error::from) {
                Err(Error::Offline) => last = Error::Offline,
                Err(e) => return Err(e),
                Ok(mut answer) => {
                    let status = answer.status().as_u16();
                    let body: Value = answer.body_mut().read_json().unwrap_or_default();
                    if status < 300 {
                        return Ok(body);
                    }
                    let why = ["msg", "error_description", "message", "error"].iter().find_map(|k| body[k].as_str());
                    return Err(Error::Other(why.map_or(format!("Readest's sign-in answered {status}"), str::to_owned)));
                }
            }
        }
        Err(last)
    }

    fn account_of(session: &Value) -> Answer<Account> {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
        let (user, meta) = (&session["user"], &session["user"]["user_metadata"]);
        let account = Account {
            id: text(&user["id"]),
            email: text(&user["email"]),
            name: ["full_name", "name"].iter().find_map(|k| meta[k].as_str()).map(str::to_owned),
            picture: ["picture", "avatar_url"].iter().find_map(|k| meta[k].as_str()).map(str::to_owned),
            access_token: text(&session["access_token"]),
            refresh_token: text(&session["refresh_token"]),
            expires_at: session["expires_at"].as_u64().unwrap_or(now() / 1000 + session["expires_in"].as_u64().unwrap_or(3600)),
        };
        if account.id.is_empty() || account.access_token.is_empty() {
            return Err(Error::Other("Readest's sign-in answered without an account".into()));
        }
        Ok(account)
    }

    /// Finishes a sign-in, unless the account is on as many devices as its plan has. Then it says
    /// which, and this one stays signed out until one of them is.
    fn admit(&self, account: Account) -> Answer<std::result::Result<(), (Account, Devices)>> {
        // As in Readest, a sign-in is not held up when the devices can't be listed.
        if let Ok(devices) = self.devices(&account)
            && devices.blocked {
                return Ok(Err((account, devices)));
            }
        self.keep(Some(account));
        Ok(Ok(()))
    }

    pub fn sign_in(&self, email: &str, password: &str) -> Answer<std::result::Result<(), (Account, Devices)>> {
        let session = self.auth("token?grant_type=password", None, &json!({ "email": email, "password": password }))?;
        self.admit(Self::account_of(&session)?)
    }

    pub fn device_code(&self) -> Answer<Code> {
        let answer = self.api("POST", "auth/device/code", None, Some(&json!({})))?;
        serde_json::from_value(answer).map_err(|e| Error::Other(format!("Readest's sign-in isn't understood: {e}")))
    }

    /// None until the code is approved.
    pub fn poll(&self, code: &Code) -> Answer<Option<std::result::Result<(), (Account, Devices)>>> {
        match self.api("POST", "auth/device/token", None, Some(&json!({ "device_code": code.device_code, "grant": "session" }))) {
            Ok(session) => self.admit(Self::account_of(&session)?).map(Some),
            Err(Error::Other(e)) if e == "authorization_pending" => Ok(None),
            Err(Error::Offline) => Ok(None),
            Err(Error::Other(e)) if e == "expired_token" => Err(Error::Other("The code expired. Please try again.".into())),
            Err(e) => Err(e),
        }
    }

    fn devices(&self, account: &Account) -> Answer<Devices> {
        let answer = self.api("GET", "auth/sessions", Some(&account.access_token), None)?;
        serde_json::from_value(answer).map_err(|e| Error::Other(e.to_string()))
    }

    /// Signs another device out, and then this one in if that made room.
    pub fn sign_out_device(&self, account: Account, id: &str) -> Answer<std::result::Result<(), (Account, Devices)>> {
        let answer = self.api("DELETE", "auth/sessions", Some(&account.access_token), Some(&json!({ "id": id })))?;
        match serde_json::from_value::<Devices>(answer) {
            Ok(devices) if devices.blocked => Ok(Err((account, devices))),
            _ => {
                self.keep(Some(account));
                Ok(Ok(()))
            }
        }
    }

    pub fn sign_out(&self) {
        if let Some(account) = self.account() {
            self.end(&account);
        }
        self.keep(None);
    }

    /// Ends a sign-in, this one only: until then it counts as one of the account's devices.
    pub fn end(&self, account: &Account) {
        // Without a connection it runs out by itself.
        let _ = self.auth("logout?scope=local", Some(&account.access_token), &json!({}));
    }

    /// A token that lasts a while yet.
    fn token(&self) -> Answer<String> {
        let mut account = self.account.lock().unwrap();
        let Some(old) = account.clone() else { return Err(Error::SignedOut) };
        if old.expires_at > now() / 1000 + 60 {
            return Ok(old.access_token);
        }
        match self.auth("token?grant_type=refresh_token", None, &json!({ "refresh_token": old.refresh_token })) {
            Ok(session) => {
                let new = Self::account_of(&session)?;
                *account = Some(new.clone());
                drop(account);
                let token = new.access_token.clone();
                // The old one works no more: this one must not get lost.
                self.keep(Some(new));
                Ok(token)
            }
            Err(Error::Offline) => Err(Error::Offline),
            Err(_) => {
                drop(account);
                self.keep(None);
                Err(Error::SignedOut)
            }
        }
    }

    fn api(&self, method: &str, path: &str, token: Option<&str>, body: Option<&Value>) -> Answer<Value> {
        let url = format!("{}/{path}", self.server.api);
        let bearer = token.map(|t| format!("Bearer {t}"));
        let request = ureq::http::Request::builder().method(method).uri(&url).header("Content-Type", "application/json");
        let request = bearer.iter().fold(request, |r, b| r.header("Authorization", b));
        let bad = |e: ureq::http::Error| Error::Other(e.to_string());
        let mut answer = match body {
            Some(body) => self.agent.run(request.body(serde_json::to_vec(body).unwrap_or_default()).map_err(bad)?)?,
            None => self.agent.run(request.body(()).map_err(bad)?)?,
        };
        let status = answer.status().as_u16();
        if status == 204 {
            return Ok(Value::Null); // done, and nothing to say
        }
        let body: Value = answer.body_mut().with_config().limit(256 << 20).read_json().map_err(|_| match status {
            // A proxy's or outage's page, not Readest.
            200..300 | 500.. => Error::Offline,
            _ => Error::Other(format!("Readest answered {status}")),
        })?;
        match (status, body["error"].as_str()) {
            (200..300, _) => Ok(body),
            (401 | 403, Some("Not authenticated")) => Err(Error::SignedOut),
            (_, Some(e)) => Err(Error::Other(e.to_owned())),
            _ => Err(Error::Other(format!("Readest answered {status}"))),
        }
    }

    pub(crate) fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Answer<Value> {
        self.api(method, path, Some(&self.token()?), body)
    }

    fn pull<T: DeserializeOwned>(&self, kind: &str, since: u64, of: Option<Of>, limit: Option<usize>) -> Answer<(Vec<T>, u64, usize)> {
        let mut path = format!("sync?since={since}&type={kind}");
        if let Some(of) = of {
            path += &format!("&book={}&meta_hash={}", of.hash, of.meta_hash.unwrap_or_default());
        } else {
            path += "&book=&meta_hash=";
        }
        if let Some(limit) = limit {
            path += &format!("&limit={limit}");
        }
        let answer = self.call("GET", &path, None)?;
        let rows = answer[kind].as_array().map_or(&[][..], |r| r);
        let latest = rows.iter().map(|r| {
            let at = |key: &str| r[key].as_str().and_then(millis).unwrap_or(0);
            if r["synced_at"].is_string() { at("synced_at") } else { at("updated_at").max(at("deleted_at")) }
        });
        // A row this version can't read must not stop the others.
        Ok((rows.iter().filter_map(|r| parse(r)).collect(), latest.max().unwrap_or(0), rows.len()))
    }

    /// Pages read on the reader's other devices, those the cloud has got since then: a thousand at most.
    pub fn stats(&self, since: u64) -> Answer<crate::stats::Rows> {
        let answer = self.call("GET", &format!("sync?since={since}&type=stats&book=&meta_hash=&limit=1000"), None)?;
        serde_json::from_value(answer).map_err(|e| Error::Other(e.to_string()))
    }

    pub fn push_stats(&self, rows: &crate::stats::Rows) -> Answer<()> {
        self.call("POST", "sync", Some(&json!({ "books": [], "configs": [], "notes": [], "statBooks": rows.stat_books, "statPages": rows.stat_pages }))).map(drop)
    }

    /// A sentence said by one of Readest's online voices, through its own server: what its website
    /// asks, too. (Its apps ask Microsoft themselves, in the name of a browser; this one doesn't.)
    /// A voice of the reader's own services speaks by itself.
    pub fn say(&self, text: &str, lang: &str, voice: &str) -> std::result::Result<Said, Trouble> {
        if let Some(said) = crate::speech::served::say(text, voice) {
            return said;
        }
        let offline = || Trouble::Offline("Readest's voices can't be reached".into());
        let token = self.token().map_err(|e| match e {
            Error::SignedOut => Trouble::Stop("Please log in to use advanced TTS features".into()),
            _ => offline(),
        })?;
        let body = json!({ "input": text, "voice": voice, "rate": 1.0, "lang": lang }).to_string();
        let mut answer = self.files.post(format!("{}/tts/edge", self.server.api))
            .header("Content-Type", "application/json")
            .header("Authorization", format!("Bearer {token}"))
            .send(body)
            .map_err(|_| offline())?;
        match answer.status().as_u16() {
            200..300 => {}
            401 | 403 => return Err(Trouble::Stop("Please log in to use advanced TTS features".into())),
            status => {
                let said = answer.body_mut().read_to_string().unwrap_or_default();
                return Err(if status == 400 || said.contains("No audio data") { Trouble::Skip } else { offline() });
            }
        }
        // In ticks of 100 ns; left out by the server when it would be too long.
        let words = answer.headers().get("X-TTS-Word-Boundaries").and_then(|h| h.to_str().ok())
            .and_then(|h| serde_json::from_str::<Vec<Value>>(&percent_encoding::percent_decode_str(h).decode_utf8_lossy()).ok());
        let words = words.unwrap_or_default().iter().filter_map(|w| {
            Some(Word { at: (w["offset"].as_f64()? / 1e7) as f32, text: w["text"].as_str()?.to_owned() })
        }).collect();
        let sound = answer.body_mut().with_config().limit(32 << 20).read_to_vec().map_err(|_| offline())?;
        Ok(Said { sound, words })
    }

    /// These texts in another language, by DeepL, through Readest's server.
    pub fn translate(&self, texts: &[String], from: &str, to: &str) -> Answer<Vec<String>> {
        use crate::translate::{deepl, plain};
        let token = self.token()?;
        let mut body = json!({ "text": texts, "target_lang": deepl(to), "use_cache": true });
        if !from.is_empty() && from != "AUTO" {
            body["source_lang"] = deepl(from).into();
        }
        let mut answer = self.agent.post(format!("{}/deepl/translate", self.server.api)).header("Authorization", format!("Bearer {token}")).send_json(body)?;
        let status = answer.status().as_u16();
        let said: Value = answer.body_mut().read_json().unwrap_or_default();
        if !(200..300).contains(&status) {
            let quota = said["error"] == "Daily Quota Exceeded";
            return Err(Error::Other(if quota { "Daily translation quota reached. Upgrade your plan to continue using AI translations.".into() } else { format!("Translation failed with status {status}") }));
        }
        let all = said["translations"].as_array().ok_or_else(|| Error::Other("Invalid response from translation service".into()))?;
        Ok(texts.iter().enumerate().map(|(i, text)| all.get(i).and_then(|t| t["text"].as_str()).filter(|_| !text.trim().is_empty()).map_or_else(|| text.clone(), plain)).collect())
    }

    /// What Readest's AI answers. It counts against the credits of the reader's week.
    pub fn ask_ai(&self, feature: &str, system: &str, user: &str, most: Option<u64>) -> Answer<String> {
        let token = self.token()?;
        let mut body = json!({ "model": feature, "messages": [{ "role": "system", "content": system }, { "role": "user", "content": user }], "stream": false });
        if let Some(most) = most.filter(|m| *m > 0) {
            body["max_tokens"] = most.into();
        }
        let mut answer = self.agent.post(format!("{}/ai/chat/completions", self.server.api)).header("Authorization", format!("Bearer {token}")).config().timeout_global(Some(Duration::from_secs(300))).build().send_json(body)?;
        let status = answer.status().as_u16();
        let said: Value = answer.body_mut().read_json().unwrap_or_default();
        match status {
            200..300 => said["choices"][0]["message"]["content"].as_str().map(str::to_owned).ok_or_else(|| Error::Other("The AI provider returned an invalid reply.".into())),
            402 => Err(Error::Other("You have used this week's AI credits.".into())),
            _ => Err(Error::Other(said["error"].as_str().map_or_else(|| format!("status {status}"), str::to_owned))),
        }
    }

    /// A page of books changed since; where to go on from; and whether there is more.
    pub fn books(&self, since: u64) -> Answer<(Vec<Book>, u64, bool)> {
        let (books, latest, count) = self.pull("books", since, None, Some(PAGE))?;
        Ok((books, latest.max(since), count >= PAGE && latest > since))
    }

    /// Positions in a book's editions: each with the hash of its book.
    pub fn positions(&self, of: Of) -> Answer<Vec<(String, Config)>> {
        let (rows, ..) = self.pull::<Value>("configs", 0, Some(of), None)?;
        Ok(rows.into_iter().filter_map(position).collect())
    }

    pub fn notes(&self, of: Of, since: u64) -> Answer<(Vec<Note>, u64)> {
        let (rows, latest, _) = self.pull::<Value>("notes", since, Some(of), None)?;
        let rows = rows.into_iter().filter(|r| r["bookHash"].as_str() == Some(of.hash) || of.meta_hash.is_some());
        Ok((rows.filter_map(note).collect(), latest))
    }

    /// Sends changed books, and returns the rows the cloud has after it.
    pub fn push_books(&self, books: &[Book]) -> Answer<Vec<Book>> {
        let mut kept = Vec::new();
        for batch in books.chunks(BATCH) {
            let rows: Vec<_> = batch.iter().map(Book::to_push).collect();
            let answer = self.call("POST", "sync", Some(&json!({ "books": rows, "configs": [], "notes": [] })))?;
            kept.extend(answer["books"].as_array().into_iter().flatten().filter_map(|r| parse(r)));
        }
        Ok(kept)
    }

    /// Sends a position. The cloud answers with another device's instead if that is newer to it.
    pub fn push_position(&self, of: Of, config: &Config) -> Answer<Vec<(String, Config)>> {
        let mut row = json!({
            "bookHash": of.hash, "metaHash": of.meta_hash,
            "progress": config.progress, "location": config.location, "updatedAt": config.updated_at,
            // KOReader's kind of position. Not known here, and an old one would mislead it.
            "xpointer": "",
            "baseUpdatedAts": config.sync.configs,
        });
        // Left out, the cloud keeps what it has of it.
        if let Some(place) = config.rest.get("rsvpPosition") {
            row["rsvpPosition"] = place.clone();
        }
        if let Some(view) = config.rest.get("viewSettings").filter(|v| v.is_object()) {
            row["viewSettings"] = view.clone();
        }
        let answer = self.call("POST", "sync", Some(&json!({ "books": [], "configs": [row], "notes": [] })))?;
        Ok(answer["configs"].as_array().into_iter().flatten().filter_map(|r| position(parse(r)?)).collect())
    }

    /// Has the cloud forget where the reader is in a book and what they noted in it, and the other devices with it: by
    /// later rows that say so, as theirs would come back otherwise.
    pub fn purge(&self, of: Of) -> Answer<()> {
        let (notes, _) = self.notes(of, 0)?;
        let notes: Vec<Note> = notes.into_iter().filter(Note::is_shown).map(|mut n| {
            n.touch();
            n.deleted_at = Some(n.updated_at);
            n
        }).collect();
        if !notes.is_empty() {
            self.push_notes(of, &notes)?;
        }
        if let Some((_, config)) = self.positions(of)?.into_iter().find(|p| p.0 == of.hash) {
            let row = json!({
                "bookHash": of.hash, "metaHash": of.meta_hash, "location": null, "xpointer": null, "progress": null, "rsvpPosition": null, "searchConfig": null, "viewSettings": null,
                "updatedAt": now().max(config.updated_at + 1),
            });
            self.call("POST", "sync", Some(&json!({ "books": [], "configs": [row], "notes": [] })))?;
        }
        Ok(())
    }

    pub fn push_notes(&self, of: Of, notes: &[Note]) -> Answer<Vec<Note>> {
        let mut kept = Vec::new();
        for batch in notes.chunks(BATCH) {
            let rows: Vec<_> = batch.iter().map(|n| {
                let mut row = serde_json::to_value(n).unwrap_or_default();
                (row["bookHash"], row["metaHash"]) = (of.hash.into(), of.meta_hash.into());
                row
            }).collect();
            let answer = self.call("POST", "sync", Some(&json!({ "books": [], "configs": [], "notes": rows })))?;
            kept.extend(answer["notes"].as_array().into_iter().flatten().filter_map(|r| note(parse(r)?)));
        }
        Ok(kept)
    }

    /// The words that changed in the cloud after this row: a page of them, in that order.
    pub fn words(&self, since: Option<(&str, &str)>) -> Answer<Vec<vocabulary::Row>> {
        let since = since.map_or(String::new(), |(ts, id)| format!("&since_ts={}&since_id={}", encode(ts), encode(id)));
        let answer = self.call("GET", &format!("sync/vocabulary?limit={PAGE}{since}"), None)?;
        Ok(answer["rows"].as_array().into_iter().flatten().filter_map(|r| vocabulary::Row::deserialize(r).ok()).collect())
    }

    /// Sends words, and returns them as they are there now: together with what other devices know of them.
    pub fn push_words(&self, words: &[vocabulary::Row]) -> Answer<Vec<vocabulary::Row>> {
        let answer = self.call("POST", "sync/vocabulary", Some(&json!({ "rows": words })))?;
        Ok(answer["rows"].as_array().into_iter().flatten().filter_map(|r| vocabulary::Row::deserialize(r).ok()).collect())
    }

    /// Whether the account's plan has what Readest calls Premium. Who runs a server of their own has all.
    pub fn is_premium(&self) -> bool {
        let claims = || {
            let account = self.account()?;
            let part = account.access_token.split('.').nth(1)?.to_owned();
            serde_json::from_slice::<Value>(&base64::Engine::decode(&base64::engine::general_purpose::URL_SAFE_NO_PAD, part.trim_end_matches('=')).ok()?).ok()
        };
        self.custom || claims().is_some_and(|c| c["customization_purchased"] == true || ["plus", "pro"].contains(&c["plan"].as_str().unwrap_or_default()))
    }

    /// The rows of these kinds. There are a few dozen at most: all of them, every time.
    pub fn replicas(&self, kinds: &[&str]) -> Answer<Vec<Row>> {
        let cursors: Vec<_> = kinds.iter().map(|kind| json!({ "kind": kind, "since": null })).collect();
        let answer = self.call("POST", "sync/replicas", Some(&json!({ "cursors": cursors })))?;
        let kinds = answer["results"].as_array().into_iter().flatten();
        Ok(kinds.flat_map(|k| k["rows"].as_array().into_iter().flatten()).filter_map(|r| Row::deserialize(r).ok()).collect())
    }

    /// Sends changed rows, and returns them as the cloud has them after it.
    pub fn push_replicas(&self, rows: &[Value]) -> Answer<Vec<Row>> {
        let mut kept = Vec::new();
        for batch in rows.chunks(BATCH) {
            let answer = self.call("POST", "sync/replicas", Some(&json!({ "rows": batch })))?;
            kept.extend(answer["rows"].as_array().into_iter().flatten().filter_map(|r| Row::deserialize(r).ok()));
        }
        Ok(kept)
    }

    /// A book's file as the cloud names it.
    fn file(&self, book: &Book) -> String {
        let extension = crate::formats::ending(&book.format);
        let s3 = match self.server.storage.as_deref() {
            Some(kind) => kind == "s3",
            None => self.custom,
        };
        let name = if s3 { book.hash.clone() } else { safe_name(book.source_title.as_deref().unwrap_or(&book.title)) };
        format!("Readest/Books/{}/{name}.{extension}", book.hash)
    }

    fn cover(hash: &str) -> String {
        format!("Readest/Books/{hash}/cover.png")
    }

    /// `of` says what it belongs to.
    fn upload(&self, name: &str, path: &Path, mut of: Value, progress: &dyn Fn(u64, u64)) -> Answer<()> {
        let io = |e: std::io::Error| Error::Other(format!("Can't read {}: {e}", path.display()));
        let file = fs::File::open(path).map_err(io)?;
        let size = file.metadata().map_err(io)?.len();
        (of["fileName"], of["fileSize"]) = (name.into(), size.into());
        let answer = self.call("POST", "storage/upload", Some(&of))?;
        let url = answer["uploadUrl"].as_str().ok_or(Error::Other("Readest gave no place to upload to".into()))?;
        let mut body = Counted { inner: file, done: 0, size, progress };
        let answer = self.files.put(url).header("Content-Length", size.to_string()).send(ureq::SendBody::from_reader(&mut body))?;
        match answer.status().as_u16() {
            200..300 => Ok(()),
            status => Err(Error::Other(format!("The upload was refused ({status})"))),
        }
    }

    /// What others know of a book, by its title, author, ISBN and language.
    pub fn find_metadata(&self, title: &str, author: &str, isbn: Option<&str>, language: &str) -> Answer<Vec<crate::edits::Source>> {
        let mut ask = json!({ "title": title, "author": author, "language": language });
        if let Some(isbn) = isbn {
            ask["isbn"] = isbn.into();
        }
        let mut answer = self.call("POST", "metadata/search", Some(&ask))?;
        if answer["success"] != true {
            return Err(Error::Other(answer["error"].as_str().unwrap_or("Search failed").into()));
        }
        Ok(serde_json::from_value(answer["data"].take()).unwrap_or_default())
    }

    /// A link to a book for others, good for some days; with a place in it, or none.
    pub fn share(&self, book: &Book, days: u32, cfi: Option<&str>) -> Answer<Share> {
        let author = Some(&book.author).filter(|a| !a.is_empty());
        let answer = self.call("POST", "share/create", Some(&json!({ "bookHash": book.hash, "expirationDays": days, "title": book.title, "author": author, "format": book.format, "cfi": cfi })))?;
        serde_json::from_value(answer).map_err(|_| Error::Other("Could not create share link".into()))
    }

    /// Has a book that someone shared put among the reader's own in the cloud.
    pub fn take_share(&self, token: &str) -> Answer<Taken> {
        let answer = self.call("POST", &format!("share/{}/import", encode(token)), Some(&json!({})))?;
        serde_json::from_value(answer).map_err(|_| Error::Other("Could not import shared book".into()))
    }

    /// Gets a shared book's file into `dir`, under the book's name.
    pub fn shared_book(&self, token: &str, dir: &Path) -> Answer<PathBuf> {
        let about = self.api("GET", &format!("share/{}", encode(token)), None, None)?;
        let text = |key: &str| safe_name(about[key].as_str().unwrap_or_default());
        let io = |e: std::io::Error| Error::Other(format!("Can't save the book: {e}"));
        fs::create_dir_all(dir).map_err(io)?;
        let path = dir.join(format!("{}.{}", text("title"), text("format").to_lowercase()));
        self.fetch(&format!("{}/share/{}/download", self.server.api, encode(token)), &mut fs::File::create(&path).map_err(io)?, &|_, _| {})?;
        // It is counted for who shared it.
        let _ = self.api("POST", &format!("share/{}/download/confirm", encode(token)), None, None);
        Ok(path)
    }

    pub fn unshare(&self, share: &Share) -> Answer<()> {
        self.call("POST", &format!("share/{}/revoke", encode(&share.token)), Some(&json!({}))).map(drop)
    }

    /// All that is there of a book, by the names of the files.
    pub fn files_of(&self, hash: &str) -> Answer<Vec<String>> {
        let (mut all, mut page, mut pages) = (Vec::new(), 1, 1);
        while page <= pages {
            let answer = self.call("GET", &format!("storage/list?page={page}&pageSize=1000&sortBy=file_key&sortOrder=asc&bookHash={hash}"), None)?;
            all.extend(answer["files"].as_array().into_iter().flatten().filter_map(|f| f["file_key"].as_str()).map(str::to_owned));
            pages = answer["totalPages"].as_u64().unwrap_or(0);
            page += 1;
        }
        Ok(all)
    }

    /// A small file that goes with a book, as its X-Ray.
    pub fn data_file(&self, hash: &str, kind: &str, name: &str) -> Answer<Vec<u8>> {
        let to = std::env::temp_dir().join(format!("readest-{}", library::id()));
        let got = self.download(&format!("Readest/Books/{hash}/{kind}/{name}"), &to, None, &|_, _| {});
        let body = got.and_then(|()| fs::read(&to).map_err(|e| Error::Other(e.to_string())));
        let _ = fs::remove_file(to);
        body
    }

    pub fn send_data_file(&self, hash: &str, kind: &str, name: &str, body: &[u8]) -> Answer<()> {
        let (from, name) = (std::env::temp_dir().join(format!("readest-{}", library::id())), format!("Readest/Books/{hash}/{kind}/{name}"));
        fs::write(&from, body).map_err(|e| Error::Other(e.to_string()))?;
        let sent = self.upload(&name, &from, json!({ "bookHash": hash }), &|_, _| {});
        let _ = fs::remove_file(from);
        if sent.is_err() {
            // It is said to be there before it is.
            let _ = self.delete(&name);
        }
        sent
    }

    pub fn upload_cover(&self, hash: &str, dir: &Path) -> Answer<()> {
        self.upload(&Self::cover(hash), &dir.join("cover.png"), json!({ "bookHash": hash }), &|_, _| {})
    }

    /// Puts a book's file and cover in the cloud, for the other devices.
    pub fn upload_book(&self, book: &Book, dir: &Path, progress: &dyn Fn(u64, u64)) -> Answer<()> {
        let cover = dir.join("cover.png");
        if cover.exists() {
            self.upload(&Self::cover(&book.hash), &cover, json!({ "bookHash": book.hash }), &|_, _| {})?;
        }
        self.upload(&self.file(book), &dir.join(book.file_name()), json!({ "bookHash": book.hash }), progress)
    }

    /// A file, or some of its bytes.
    fn get(&self, url: &str, bytes: Option<&Range<u64>>, limit: Option<Duration>) -> Answer<ureq::http::Response<ureq::Body>> {
        let mut request = self.files.get(url);
        if let Some(bytes) = bytes {
            request = request.header("Range", format!("bytes={}-{}", bytes.start, bytes.end - 1));
        }
        let answer = request.config().timeout_per_read(Some(STUCK)).timeout_recv_body(limit).build().call()?;
        match answer.status().as_u16() {
            200..300 => Ok(answer),
            status => Err(Error::Other(format!("The download was refused ({status})"))),
        }
    }

    /// Gets a file in parts, several at a time.
    pub(crate) fn fetch(&self, url: &str, file: &mut fs::File, progress: &dyn Fn(u64, u64)) -> Answer<()> {
        // The server may send the entire file. Limit stalls, not the total time
        // it takes to read a large book over a slow connection.
        let first = self.get(url, Some(&(0..PART)), None)?;
        let size = first.headers().get("Content-Range").and_then(|v| v.to_str().ok()?.rsplit('/').next()?.parse::<u64>().ok());
        let Some(size) = size.filter(|_| first.status() == 206) else {
            // A 200 already contains the whole file. Only retry a partial
            // response whose total size we couldn't determine.
            let mut answer = if first.status() == 200 { first } else { self.get(url, None, None)? };
            if answer.status() != 200 {
                return Err(Error::Other("The server did not send the complete file.".into()));
            }
            let size = answer.body().content_length().unwrap_or(0);
            let mut body = Counted { inner: answer.body_mut().with_config().limit(u64::MAX).reader(), done: 0, size, progress };
            return std::io::copy(&mut body, file).map(drop).map_err(|_| Error::Offline);
        };
        let (next, done, first) = (&AtomicU64::new(0), &AtomicU64::new(0), &Mutex::new(Some(first)));
        thread::scope(|scope| {
            // In here, so that when this ends early they do too.
            let (send, parts) = mpsc::sync_channel(AT_ONCE);
            for _ in 0..size.div_ceil(PART).min(AT_ONCE as u64) {
                let send = send.clone();
                scope.spawn(move || {
                    loop {
                        let from = next.fetch_add(PART, Ordering::Relaxed);
                        if from >= size {
                            return;
                        }
                        let bytes = from..(from + PART).min(size);
                        let mut tries = 0;
                        let part = loop {
                            let begun = first.lock().unwrap().take_if(|_| from == 0);
                            match self.part(url, &bytes, begun, done) {
                                Err(Error::Offline) if tries < 3 => {
                                    tries += 1;
                                    thread::sleep(Duration::from_secs(tries));
                                }
                                part => break part.map(|bytes| (from, bytes)),
                            }
                        };
                        let failed = part.is_err();
                        if send.send(part).is_err() || failed {
                            return;
                        }
                    }
                });
            }
            drop(send);
            let mut left = size.div_ceil(PART);
            while left > 0 {
                match parts.recv_timeout(Duration::from_millis(100)) {
                    Ok(part) => {
                        let (from, bytes) = part?;
                        let written = file.seek(SeekFrom::Start(from)).and_then(|_| file.write_all(&bytes));
                        written.map_err(|e| Error::Other(format!("Can't save the book: {e}")))?;
                        left -= 1;
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return Err(Error::Offline),
                }
                progress(done.load(Ordering::Relaxed), size);
            }
            Ok(())
        })
    }

    /// Some bytes of a file, whose request may have been made already. They are counted as they come.
    fn part(&self, url: &str, bytes: &Range<u64>, begun: Option<ureq::http::Response<ureq::Body>>, done: &AtomicU64) -> Answer<Vec<u8>> {
        let mut answer = match begun {
            Some(answer) => answer,
            None => self.get(url, Some(bytes), Some(STUCK))?,
        };
        let size = (bytes.end - bytes.start) as usize;
        let (mut body, mut part, mut some) = (answer.body_mut().as_reader(), Vec::with_capacity(size), [0; 16 * 1024]);
        while let Ok(n @ 1..) = body.read(&mut some) {
            part.extend_from_slice(&some[..n]);
            done.fetch_add(n as u64, Ordering::Relaxed);
        }
        if part.len() == size {
            return Ok(part);
        }
        done.fetch_sub(part.len() as u64, Ordering::Relaxed);
        Err(Error::Offline)
    }

    /// Gets a book's file into `dir`.
    pub fn download_book(&self, book: &Book, dir: &Path, progress: &dyn Fn(u64, u64)) -> Answer<()> {
        self.download(&self.file(book), &dir.join(book.file_name()), Some(&book.hash), progress)
    }

    /// Gets a file, whose hash is this if it is known.
    fn download(&self, name: &str, to: &Path, hash: Option<&str>, progress: &dyn Fn(u64, u64)) -> Answer<()> {
        let account = self.account().ok_or(Error::SignedOut)?;
        let answer = crate::timed!(self.call("GET", &format!("storage/download?fileKey={}", encode(&format!("{}/{name}", account.id))), None), "requests download URL")?;
        let url = answer["downloadUrl"].as_str().ok_or(Error::Other("Readest gave no place to download from".into()))?;
        let io = |e: std::io::Error| Error::Other(format!("Can't save the file: {e}"));
        let dir = to.parent().unwrap_or(to);
        fs::create_dir_all(dir).map_err(io)?;
        let part = dir.join("book.part");
        let mut file = fs::File::create(&part).map_err(io)?;
        crate::timed!(self.fetch(url, &mut file, progress), "downloads file")?;
        crate::timed!(file.sync_all(), "flushes download").map_err(io)?;
        drop(file);
        if let Some(hash) = hash && crate::timed!(library::hash(&part), "checks download").map_err(io)? != hash {
            let _ = fs::remove_file(&part);
            return Err(Error::Other("The download was not the file it should be. Please try again.".into()));
        }
        fs::rename(&part, to).map_err(io)
    }

    /// The files of a font, background or dictionary, `kind/id`, go up; returns the list of them for its row.
    pub fn upload_files(&self, of: &str, files: &[Moving], progress: &dyn Fn(u64, u64)) -> Answer<Value> {
        let (kind, id) = of.split_once('/').unwrap_or((of, ""));
        let size = |f: &Moving| f.path.metadata().map_or(0, |m| m.len());
        let (all, mut done, mut list) = (files.iter().map(size).sum(), 0, Vec::new());
        for f in files {
            self.upload(&format!("Readest/Replicas/{of}/{}", f.name), &f.path, json!({ "replicaKind": kind, "replicaId": id, "temp": false }), &|n, _| progress(done + n, all))?;
            let hash = library::hash(&f.path).map_err(|e| Error::Other(e.to_string()))?;
            list.push(json!({ "filename": f.name, "byteSize": size(f), "partialMd5": hash }));
            done += size(f);
        }
        Ok(json!({ "files": list, "schemaVersion": 1 }))
    }

    /// And come down.
    pub fn download_files(&self, of: &str, files: &[Moving], progress: &dyn Fn(u64, u64)) -> Answer<()> {
        files.iter().try_for_each(|f| self.download(&format!("Readest/Replicas/{of}/{}", f.name), &f.path, f.hash.as_deref(), progress))
    }

    pub fn delete_replica(&self, of: &str, manifest: &Value) -> Answer<()> {
        let names = manifest["files"].as_array().into_iter().flatten().filter_map(|f| f["filename"].as_str());
        names.map(|n| format!("Readest/Replicas/{of}/{n}")).try_for_each(|n| self.delete(&n))
    }

    /// The account's salts for the reader's passphrase, the newest first.
    pub fn salts(&self) -> Answer<Vec<(String, Vec<u8>)>> {
        let answer = self.call("GET", "sync/replica-keys", None)?;
        Ok(answer["rows"].as_array().into_iter().flatten().filter_map(salt).collect())
    }

    /// Makes one, for the first passphrase of the account.
    pub fn new_salt(&self) -> Answer<(String, Vec<u8>)> {
        let answer = self.call("POST", "sync/replica-keys", Some(&json!({ "alg": SALTED })))?;
        salt(&answer["row"]).ok_or(Error::Other("Readest's answer made no sense".into()))
    }

    /// All that is encrypted in the cloud goes, and the salts with it.
    pub fn forget_salts(&self) -> Answer<()> {
        self.call("DELETE", "sync/replica-keys", None).map(drop)
    }

    /// What the reader's passphrase makes of the salts, kept as the sign-in is.
    pub fn keys(&self) -> Option<Keys> {
        library::load(&self.path.with_file_name("sync-keys.json")).unwrap_or_default()
    }

    pub fn keep_keys(&self, keys: Option<&Keys>) {
        keep(&self.path.with_file_name("sync-keys.json"), keys);
    }

    /// The covers of a few books, each as it arrives. Without those that aren't there.
    pub fn covers(&self, hashes: &[String], mut got: impl FnMut(&str, Vec<u8>)) -> Answer<()> {
        let account = self.account().ok_or(Error::SignedOut)?;
        let key = |hash: &str| format!("{}/{}", account.id, Self::cover(hash));
        let keys: Vec<_> = hashes.iter().map(|h| key(h)).collect();
        let answer = self.call("POST", "storage/download", Some(&json!({ "fileKeys": keys })))?;
        for hash in hashes {
            let Some(url) = answer["downloadUrls"][key(hash)].as_str() else { continue };
            match self.get(url, None, Some(STUCK)) {
                Ok(mut cover) => got(hash, cover.body_mut().with_config().limit(64 << 20).read_to_vec()?),
                Err(Error::Offline) => return Err(Error::Offline),
                Err(_) => {}
            }
        }
        Ok(())
    }

    /// Takes a book's cover and file out of the cloud: the file last, as it is what is said to be there.
    pub fn delete_files(&self, book: &Book) -> Answer<()> {
        [Self::cover(&book.hash), self.file(book)].iter().try_for_each(|name| self.delete(name))
    }

    fn delete(&self, name: &str) -> Answer<()> {
        let account = self.account().ok_or(Error::SignedOut)?;
        match self.call("DELETE", &format!("storage/delete?fileKey={}", encode(&format!("{}/{name}", account.id))), None) {
            // Not there: as asked.
            Err(Error::Other(e)) if e == "File not found" => Ok(()),
            other => other.map(drop),
        }
    }
}

/// Stores what opens the reader's account: for this user's eyes only, from before it is in the file.
/// (On Windows its folder is.) Or takes it away.
fn keep(path: &Path, what: Option<&impl Serialize>) {
    let Some(what) = what else {
        let _ = fs::remove_file(path);
        return;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        let part = path.with_extension("part");
        let _ = fs::remove_file(&part);
        let _ = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(part);
    }
    let _ = library::store(path, what);
}

fn salt(row: &Value) -> Option<(String, Vec<u8>)> {
    use base64::{Engine, engine::general_purpose::STANDARD};
    (row["alg"] == SALTED).then_some(())?;
    Some((row["saltId"].as_str()?.to_owned(), STANDARD.decode(row["salt"].as_str()?).ok()?))
}

/// Counts what goes through it.
struct Counted<'a, R> {
    inner: R,
    done: u64,
    size: u64,
    progress: &'a dyn Fn(u64, u64),
}

impl<R: Read> Read for Counted<'_, R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buffer)?;
        self.done += n as u64;
        (self.progress)(self.done, self.size);
        Ok(n)
    }
}

pub(crate) fn encode(s: &str) -> String {
    percent_encoding::utf8_percent_encode(s, percent_encoding::NON_ALPHANUMERIC).to_string()
}

/// A file name as Readest makes it (its utils/misc.ts `makeSafeFilename`).
pub fn safe_name(name: &str) -> String {
    let mut safe: String = name.chars().map(|c| if "<>:%#\"/\\|?*".contains(c) || c < ' ' { '_' } else { c }).collect();
    safe = safe.trim().to_owned();
    let lower = safe.to_lowercase();
    let numbered = |p: &str| lower.strip_prefix(p).is_some_and(|n| n.len() == 1 && ('1'..='9').contains(&n.chars().next().unwrap()));
    if ["con", "prn", "aux", "nul"].contains(&lower.as_str()) || numbered("com") || numbered("lpt") {
        safe.push('_');
    }
    while safe.len() > 250 {
        safe.pop();
    }
    safe
}

/// A time as the database writes it: `2026-12-24T01:02:03.456+00:00`.
fn millis(time: &str) -> Option<u64> {
    let time: jiff::Timestamp = time.parse().ok().or_else(|| format!("{time}Z").parse().ok())?;
    time.as_millisecond().try_into().ok()
}

/// A row of the database, `snake_case`, times as text and some columns as JSON in text, as the
/// `camelCase` object it stands for.
fn parse<T: DeserializeOwned>(row: &Value) -> Option<T> {
    let mut out = Map::new();
    for (key, value) in row.as_object()? {
        let mut parts = key.split('_');
        let mut name = parts.next().unwrap_or_default().to_owned();
        for part in parts {
            let mut letters = part.chars();
            name.extend(letters.next().into_iter().flat_map(char::to_uppercase));
            name += letters.as_str();
        }
        let value = match value {
            Value::String(s) if key.ends_with("_at") => millis(s).map_or(Value::Null, Value::from),
            Value::String(s) if matches!(key.as_str(), "metadata" | "progress" | "rsvp_position" | "search_config" | "view_settings" | "tts_packs") => {
                serde_json::from_str(s).unwrap_or(Value::Null)
            }
            v => v.clone(),
        };
        out.insert(name, value);
    }
    // A book's own key has another name there than in its config and notes.
    if out.contains_key("format") && let Some(hash) = out.remove("bookHash") {
        out.insert("hash".into(), hash);
    }
    out.remove("userId");
    out.remove("syncedAt");
    serde_json::from_value(out.into()).ok()
}

fn position(mut row: Value) -> Option<(String, Config)> {
    let hash = row["bookHash"].as_str()?.to_owned();
    if let Some(row) = row.as_object_mut() {
        row.remove("bookHash");
        row.remove("metaHash");
    }
    Some((hash, serde_json::from_value(row).ok()?))
}

fn note(mut row: Value) -> Option<Note> {
    if let Some(row) = row.as_object_mut() {
        row.remove("bookHash");
        row.remove("metaHash");
    }
    serde_json::from_value(row).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_and_names_are_read_as_readest_writes_them() {
        assert_eq!(millis("2026-12-24T01:02:03.456789+00:00"), Some(1_798_074_123_456));
        assert_eq!(millis("2026-12-24T01:02:03"), Some(1_798_074_123_000));
        let row = json!({
            "user_id": "u", "book_hash": "h", "format": "EPUB", "title": "T", "author": null, "progress": [3, 10],
            "metadata": "{\"publisher\":\"P\"}", "updated_at": "1970-01-01T00:00:01+00:00", "deleted_at": null,
        });
        let book: Book = parse(&row).unwrap();
        assert_eq!((book.hash.as_str(), book.author.as_str(), book.progress, book.updated_at), ("h", "", Some((3.0, 10.0)), 1000));
        assert_eq!(book.meta("publisher"), Some(&json!("P")));
        let row = json!({ "book_hash": "h", "progress": "[3,10]", "location": "epubcfi(/6/4!/4)", "updated_at": "1970-01-01T00:00:01Z" });
        let (hash, config) = position(parse(&row).unwrap()).unwrap();
        assert_eq!((hash.as_str(), config.progress, config.updated_at), ("h", Some((3.0, 10.0)), 1000));
        assert_eq!(safe_name(" What? A/B: \"C\" "), "What_ A_B_ _C_");
        assert_eq!(safe_name("con"), "con_");
        assert_eq!(safe_name(&"é".repeat(200)).len(), 250);
    }

    #[test]
    fn a_server_ignoring_range_only_needs_one_request() {
        use std::{cell::Cell, io::{BufRead, BufReader}, net::TcpListener};

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/file", listener.local_addr().unwrap());
        let server = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            drop(listener);
            stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut lines = BufReader::new(&stream).lines().map(|line| line.unwrap()).take_while(|line| !line.is_empty());
            assert!(lines.by_ref().any(|line| line.to_ascii_lowercase().starts_with("range: bytes=0-")));
            lines.for_each(drop);
            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nbook").unwrap();
        });
        let path = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let cloud = Cloud::open(&path).unwrap();
        let last = Cell::new((0, 0));
        let result = cloud.fetch(&url, &mut fs::File::create(&path).unwrap(), &|done, size| last.set((done, size)));
        let bytes = fs::read(&path).unwrap();
        fs::remove_file(path).unwrap();
        server.join().unwrap();
        result.unwrap();
        assert_eq!(bytes, b"book");
        assert_eq!(last.get(), (4, 4));
    }
}
