//! Send to Readest: what was mailed to the reader's own address there, or sent by the browser extension, becomes a book
//! (Readest's services/send). Each thing is taken in by one of their devices, which leases it for a quarter of an hour.

use crate::{cloud::{Answer, Cloud, Error}, feeds, folders, library::{self, Shared, lock}};
use serde::Deserialize;
use serde_json::json;
use std::{fs, path::{Path, PathBuf}};

/// So many at once, that a sync doesn't take forever.
const MOST: usize = 5;

#[derive(Clone, Debug, Deserialize)]
pub struct Sender {
    pub id: String,
    pub email: String,
    /// `approved`, or `pending` until the reader says so.
    pub status: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Item {
    pub id: String,
    /// `file`, `html` or `url`.
    pub kind: String,
    pub url: Option<String>,
    pub filename: Option<String>,
    pub subject_tag: Option<String>,
    /// `pending`, `claimed`, `done` or `failed`.
    pub status: String,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct Inbox {
    pub address: String,
    pub senders: Vec<Sender>,
    pub items: Vec<Item>,
}

/// The part of an address the reader chose, and the rest, which is fixed.
pub fn slug(address: &str) -> (&str, &str) {
    let local = address.split('@').next().unwrap_or_default();
    address.split_at(local.rfind('-').filter(|&i| i > 0).unwrap_or(local.len()))
}

fn read<T: serde::de::DeserializeOwned>(mut answer: serde_json::Value, key: &str) -> Answer<T> {
    serde_json::from_value(answer[key].take()).map_err(|e| Error::Other(e.to_string()))
}

impl Cloud {
    pub fn inbox(&self) -> Answer<Inbox> {
        Ok(Inbox {
            address: read(self.call("GET", "send/address", None)?, "address")?,
            senders: read(self.call("GET", "send/senders", None)?, "senders")?,
            items: read(self.call("GET", "send/inbox", None)?, "items")?,
        })
    }

    /// Another address, with this name in it: what was sent to the old one is lost.
    pub fn new_address(&self, name: &str) -> Answer<String> {
        read(self.call("POST", "send/address", Some(&json!({ "slug": name })))?, "address")
    }

    pub fn add_sender(&self, email: &str) -> Answer<Sender> {
        read(self.call("POST", "send/senders", Some(&json!({ "email": email })))?, "sender")
    }

    /// Lets one send that asked to, or no longer.
    pub fn change_sender(&self, id: &str, may: bool) -> Answer<()> {
        self.call(if may { "PATCH" } else { "DELETE" }, "send/senders", Some(&json!({ "id": id }))).map(drop)
    }

    fn settle(&self, id: &str, device: &str, how: serde_json::Value) -> Answer<()> {
        let mut body = how;
        body["device"] = device.into();
        self.call("POST", &format!("send/inbox/{id}/transition"), Some(&body)).map(drop)
    }

    /// The book it is, as a file.
    fn sent(&self, item: &Item) -> crate::Result<PathBuf> {
        let url = item.url.as_deref().filter(|u| !u.is_empty());
        if let ("url", Some(url)) = (&*item.kind, url) {
            return feeds::clip(url);
        }
        let failed = |e: Error| format!("Payload download failed ({e})");
        let from: String = self.call("GET", &format!("send/inbox/{}/payload", item.id), None).and_then(|a| read(a, "downloadUrl")).map_err(failed)?;
        let name = item.filename.as_deref().unwrap_or("document");
        let (name, end) = name.rsplit_once('.').unwrap_or((name, if item.kind == "html" { "html" } else { "" }));
        let path = folders::written(&format!("{}.{}", folders::safe(name).unwrap_or("document".into()), folders::safe(end).unwrap_or_default()), &[]).map_err(|e| e.to_string())?;
        self.fetch(&from, &mut fs::File::create(&path).map_err(|e| e.to_string())?, &|_, _| {}).map_err(failed)?;
        match url.filter(|_| item.kind == "html") {
            // A page as the browser had it: only its article.
            Some(url) => feeds::clip_page(&crate::epub::decode(&fs::read(&path).map_err(|e| e.to_string())?), url),
            None => Ok(path),
        }
    }
}

/// Takes in what there is. The new books, which belong in the cloud.
pub fn drain(cloud: &Cloud, device: &str, library: &Shared) -> Answer<Vec<String>> {
    let done = drained(cloud, device, library);
    crate::flow::log("send", true, crate::flow::What::Books, None, done.as_ref().map(Vec::len).map_err(|e| e.to_string()));
    done
}

fn drained(cloud: &Cloud, device: &str, library: &Shared) -> Answer<Vec<String>> {
    let mut new = Vec::new();
    for _ in 0..MOST {
        let Some(item) = read::<Option<Item>>(cloud.call("POST", "send/inbox/claim", Some(&json!({ "device": device })))?, "item")? else { break };
        let dir = lock(library).dir().to_owned();
        match cloud.sent(&item).and_then(|file| take_in(library, &dir, &file, item.subject_tag.as_deref())) {
            Ok(hash) => {
                cloud.settle(&item.id, device, json!({ "action": "complete" }))?;
                new.push(hash);
            }
            // The server has it tried again, three times in all.
            Err(e) => cloud.settle(&item.id, device, json!({ "action": "fail", "error": e.chars().take(500).collect::<String>() }))?,
        }
    }
    Ok(new)
}

fn take_in(library: &Shared, dir: &Path, file: &Path, tag: Option<&str>) -> crate::Result<String> {
    let mut book = library::copy_in(dir, file)?;
    if let Some(tag) = tag.filter(|t| !t.is_empty()) {
        book.tags.get_or_insert_default().push(tag.to_owned());
    }
    let hash = book.hash.clone();
    lock(library).add(book);
    Ok(hash)
}

#[test]
fn an_address_has_a_name_and_a_part_that_is_fixed() {
    assert_eq!(slug("my-name-x7k2@send.readest.com"), ("my-name", "-x7k2@send.readest.com"));
    assert_eq!(slug("x7k2@send.readest.com"), ("x7k2", "@send.readest.com"));
    let item: Item = serde_json::from_str(r#"{"id":"1","kind":"file","url":null,"filename":"A.epub","subject_tag":null,"status":"pending","byte_size":3,"error":null}"#).unwrap();
    assert_eq!((item.filename.as_deref(), item.url), (Some("A.epub"), None));
}
