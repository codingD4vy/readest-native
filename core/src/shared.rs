//! What of the settings a reader's devices share, and how it goes into rows and comes out of them
//! (Readest's services/sync/adapters and libs/crypto): one row has the settings themselves, and each
//! font, background, dictionary and catalog has its own. The files of these go by `Transfers`.

use crate::{
    library::{Library, Settings, fields, hash, id, now},
    replica::{Row, SETTINGS, SHELF, SINGLETON},
};
use aws_lc_rs::{aead, pbkdf2, rand};
use base64::{Engine, engine::general_purpose::STANDARD as B64};
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{collections::BTreeMap, path::{Path, PathBuf}};

pub const FONT: &str = "font";
const DICTIONARY: &str = "dictionary";
const CATALOG: &str = "opds_catalog";
const SHELVES: &str = "abs_server";
pub const AI: &str = "custom_translator";
pub const PROMPTS: &str = "translation_prompt";
pub const SPEECH: &str = "custom_tts";
const RULES: &str = "globalViewSettings.proofreadRules";
/// What the row of settings has besides themes, by Readest's names: its SETTINGS_WHITELIST, as far as this app has it.
pub(crate) const SHARED: [&str; 24] = [
    RULES, "globalViewSettings.userStylesheet", "globalReadSettings.customHighlightColors", "globalReadSettings.userHighlightColors",
    "globalReadSettings.defaultHighlightLabels", "globalReadSettings.customTtsHighlightColors",
    "dictionarySettings.providerOrder", "dictionarySettings.providerEnabled", "dictionarySettings.webSearches", "dictionarySettings.fontScale",
    "dictionarySettings.contextTranslatorId", "dictionarySettings.contextPromptId", "dictionarySettings.contextSystemPrompt", "dictionarySettings.contextMaxOutputTokens", "dictionarySettings.saveLookupsToVocabulary",
    "kosync.serverUrl", "kosync.allowSelfSignedCert", "readwise.baseUrl", "notion.databaseId",
    "bookorbit.serverUrl", "bookorbit.allowSelfSignedCert", "grimmory.serverUrl", "grimmory.allowSelfSignedCert",
    "ankiProfiles",
];
/// These are encrypted with the reader's passphrase, and only go if that is asked for.
pub(crate) const SECRET: [&str; 13] = [
    "bookorbit.username", "bookorbit.userkey", "bookorbit.password", "bookorbit.customHeaders", "grimmory.username", "grimmory.password", "grimmory.customHeaders",
    "kosync.username", "kosync.userkey", "kosync.customHeaders", "readwise.accessToken", "hardcover.accessToken", "notion.accessToken"];

/// Things that have a row each.
struct Kind {
    name: &'static str,
    /// The setting that lists them.
    list: &'static str,
    fields: &'static [&'static str],
    secret: &'static [&'static str],
    /// Where in the library's folder the files are.
    folder: Option<&'static str>,
}

const KINDS: [Kind; 8] = [
    Kind { name: FONT, list: "customFonts", fields: &["name", "family", "style", "weight", "variable", "byteSize", "downloadedAt"], secret: &[], folder: Some("Fonts") },
    Kind { name: "texture", list: "customTextures", fields: &["name", "byteSize", "downloadedAt"], secret: &[], folder: Some("Images") },
    Kind { name: DICTIONARY, list: "customDictionaries", fields: &["name", "kind", "lang", "addedAt", "unsupported", "unsupportedReason"], secret: &[], folder: Some("Dictionaries") },
    Kind {
        name: CATALOG, list: "opdsCatalogs", secret: &["username", "password"], folder: None,
        fields: &["name", "url", "description", "icon", "customHeaders", "autoDownload", "showNew", "redownloadUpdated", "disabled", "allowSelfSignedCert", "addedAt", "sortOrder"],
    },
    Kind {
        name: SHELVES, list: "absServers", secret: &["username", "password", "accessToken", "refreshToken"], folder: None,
        fields: &["name", "url", "addedAt", "libraryIds", "disabled", "allowSelfSignedCert", "serverVersion"],
    },
    Kind {
        name: AI, list: "customTranslators", secret: &["apiKey"], folder: None,
        fields: &["type", "name", "baseUrl", "model", "temperature", "thinking", "disabled", "addedAt", "updatedAt"],
    },
    Kind { name: PROMPTS, list: "translationPrompts", secret: &[], folder: None, fields: &["name", "systemPrompt", "addedAt", "updatedAt"] },
    Kind {
        name: SPEECH, list: "customTtsServices", secret: &["apiKey"], folder: None,
        fields: &["name", "baseUrl", "model", "instructions", "responseFormat", "voices", "disabled", "addedAt", "updatedAt"],
    },
];

/// The kinds of rows these settings let sync.
pub fn kinds(settings: &Settings) -> Vec<&'static str> {
    [SHELF, SETTINGS].into_iter().chain(KINDS.iter().map(|k| k.name)).filter(|k| settings.syncs(k)).collect()
}

pub(crate) fn md5(text: &str) -> String {
    md5_of(text.as_bytes())
}

pub(crate) fn md5_of(bytes: &[u8]) -> String {
    Md5::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

/// What imported files go by on every device: the main one of them, and all of their names.
pub(crate) fn content_id(main: &Path, names: &mut [String]) -> std::io::Result<String> {
    names.sort_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()));
    Ok(md5(&format!("{}|{}|{}", hash(main)?, main.metadata()?.len(), names.join(","))))
}

pub(crate) fn catalog_id(url: &str) -> String {
    md5(&format!("opds:{}", url.trim().to_lowercase()))
}

/// Where a setting of that row is in this app's: Readest keeps some in groups.
fn place(path: &str) -> (Option<&str>, &str) {
    match path.split_once('.') {
        Some(("globalViewSettings" | "globalReadSettings", name)) => (None, name),
        Some((group, name)) => (Some(group), name),
        None => (None, path),
    }
}

fn read<'a>(all: &'a Map<String, Value>, path: &str) -> Option<&'a Value> {
    match place(path) {
        (None, name) => all.get(name),
        (Some(group), name) => all.get(group)?.get(name),
    }
}

fn write(all: &mut Map<String, Value>, path: &str, value: Value) {
    match place(path) {
        (None, name) => drop(all.insert(name.into(), value)),
        (Some(group), name) => drop(all.entry(group).or_insert_with(|| json!({})).as_object_mut().map(|g| g.insert(name.into(), value))),
    }
}

fn list<'a>(all: &'a Map<String, Value>, kind: &Kind) -> impl Iterator<Item = &'a Value> {
    all.get(kind.list).and_then(Value::as_array).into_iter().flatten()
}

fn text<'a>(item: &'a Value, key: &str) -> &'a str {
    item[key].as_str().unwrap_or_default()
}

/// The names of a dictionary's files, by what they are, or the one file of another kind.
fn names(kind: &Kind, item: &Value) -> Vec<String> {
    if kind.name == DICTIONARY {
        let files = item["files"].as_object().into_iter().flat_map(|f| f.values());
        return files.flat_map(|f| f.as_array().cloned().unwrap_or_else(|| vec![f.clone()])).filter_map(|f| f.as_str().map(str::to_owned)).collect();
    }
    text(item, "path").rsplit('/').next().filter(|n| !n.is_empty()).map(str::to_owned).into_iter().collect()
}

/// The names in a row's list of files, if each is no more than a name.
fn listed(row: &Row) -> Option<Vec<String>> {
    let files: Vec<String> = row.manifest_jsonb.as_ref()?["files"].as_array()?.iter().map(|f| text(f, "filename").to_owned()).collect();
    let plain = |n: &String| !n.is_empty() && !n.starts_with('.') && !n.contains(['/', '\\', ':', '\0']);
    (!files.is_empty() && files.iter().all(plain)).then_some(files)
}

/// What each of a dictionary's files is (Readest's filesFromManifest).
fn sorted(kind: &str, names: &[String]) -> Value {
    let mut files = Map::new();
    for name in names {
        let lower = name.to_lowercase();
        let ends = |all: &[&str]| all.iter().any(|e| lower.ends_with(e));
        let what = match kind {
            _ if ends(&[".offsets"]) => continue,
            "mdict" => if ends(&[".mdx"]) { "mdx" } else if ends(&[".mdd"]) { "mdd" } else if ends(&[".css"]) { "css" } else { continue },
            "stardict" => if ends(&[".ifo"]) { "ifo" } else if ends(&[".idx"]) { "idx" } else if ends(&[".syn"]) { "syn" } else if ends(&[".dict", ".dict.dz"]) { "dict" } else { continue },
            "dict" => if ends(&[".index"]) { "index" } else if ends(&[".dict", ".dict.dz"]) { "dict" } else { continue },
            "slob" | "bgl" if ends(&[&format!(".{kind}")]) => kind,
            _ => continue,
        };
        if matches!(what, "mdd" | "css") {
            files.entry(what).or_insert_with(|| json!([])).as_array_mut().expect("a list").push(name.clone().into());
        } else {
            files.insert(what.into(), name.clone().into());
        }
    }
    files.into()
}

impl Settings {
    /// Whether the reader lets this category sync, by Readest's names of them. Sign-ins only do when asked to.
    pub fn syncs(&self, category: &str) -> bool {
        let is_on = |c: &str, or: bool| self.sync_categories.get(c).copied().unwrap_or(or);
        match category {
            "book" => self.sync_books,
            "stats" => self.sync_stats,
            "credentials" => is_on(category, false),
            // A dictionary's place among the others is in the settings.
            SHELF | "settings" => is_on("settings", true) || is_on(DICTIONARY, true),
            PROMPTS => is_on(AI, true),
            _ => is_on(category, true),
        }
    }

    fn syncs_path(&self, path: &str) -> bool {
        self.syncs(SETTINGS) && (!path.starts_with("dictionarySettings.") || self.syncs(DICTIONARY))
    }

    /// Writes down for the other devices what was changed of it here. As in Readest, that is nothing
    /// before the first sync: what is in the cloud comes first.
    pub(crate) fn note_shared(&mut self, before: &Settings) {
        if self.synced_at == 0 {
            return;
        }
        let names = || SHARED.iter().map(|p| { let (group, name) = place(p); group.unwrap_or(name) }).chain(KINDS.iter().map(|k| k.list));
        let others = self.others(before);
        if !others.iter().any(|o| matches!(o.as_str(), "syncCategories" | "syncedAt") || names().any(|n| n == o)) {
            return;
        }
        let of = |s: &Settings| names().filter_map(|n| Some((n.to_owned(), s.field(n)?))).collect::<Map<_, _>>();
        let (was, is) = (of(before), of(self));
        let new: Vec<_> = SHARED.into_iter().filter(|p| self.syncs_path(p) && read(&was, p) != read(&is, p)).map(|p| (p, read(&is, p).cloned().unwrap_or_default())).collect();
        if !new.is_empty() {
            self.replicas.write(SETTINGS, SINGLETON, new, false);
        }
        for kind in &KINDS {
            if !self.syncs(kind.name) {
                continue;
            }
            let had = |id: &str| list(&was, kind).any(|i| text(i, "contentId") == id);
            for item in list(&is, kind) {
                let id = text(item, "contentId");
                let row = self.replicas.rows.get(id);
                if id.is_empty() || row.is_some_and(|r| r.kind != kind.name) {
                    continue;
                }
                let gone = row.is_some_and(|r| !r.is_alive());
                if gone && had(id) {
                    continue; // on another device, as this one is about to learn
                }
                let known = row.filter(|_| !gone);
                let mut new: Vec<(&'static str, Value)> = Vec::new();
                for &field in kind.fields {
                    let there = known.and_then(|r| r.get(field));
                    match &item[field] {
                        Value::Null if field == "downloadedAt" && known.is_none() => new.push((field, now().into())),
                        Value::Null if there.is_some_and(Value::is_number) => new.push((field, Value::Null)),
                        Value::Null => if there.and_then(Value::as_str).is_some_and(|s| !s.is_empty()) { new.push((field, "".into())) },
                        value => if there != Some(value) { new.push((field, value.clone())) },
                    }
                }
                if new.is_empty() {
                    continue;
                }
                self.replicas.write(kind.name, id, new, false);
                if gone && let Some(row) = self.replicas.rows.get_mut(id) {
                    row.revive();
                }
            }
            for item in list(&was, kind) {
                let id = text(item, "contentId");
                if !list(&is, kind).any(|i| text(i, "contentId") == id) && self.replicas.rows.get(id).is_some_and(Row::is_alive) {
                    self.replicas.write(kind.name, id, [], true);
                }
            }
        }
    }

    /// Takes in rows of the cloud, and puts what is new of the settings in its place.
    pub(crate) fn take_rows(&mut self, rows: Vec<Row>) {
        let stamp = |s: &Self, path: &str| s.replicas.rows.get(SINGLETON).and_then(|r| r.stamp(path)).map(str::to_owned);
        let (before, ours) = (SHARED.map(|path| stamp(self, path)), self.proofread_rules.clone());
        self.replicas.merge(rows);
        for (path, before) in SHARED.into_iter().zip(&before) {
            let there = self.replicas.rows.get(SINGLETON).filter(|_| self.syncs_path(path) && stamp(self, path) != *before);
            let Some(new) = there.and_then(|r| r.get(path)).cloned() else { continue };
            let mut all = fields(self);
            write(&mut all, path, new);
            self.become_these(all);
        }
        if before[0].is_none() {
            // Rules made here before they were shared are not lost for those that come.
            let there = stamp(self, RULES).is_some();
            let more: Vec<_> = ours.into_iter().filter(|r| r.deleted_at.is_none() && !(there && self.proofread_rules.iter().any(|t| t.id == r.id))).collect();
            if !more.is_empty() {
                self.proofread_rules.retain(|_| there);
                self.proofread_rules.extend(more);
                self.replicas.write(SETTINGS, SINGLETON, [(RULES, json!(self.proofread_rules))], false);
            }
        }
        for kind in &KINDS {
            if self.syncs(kind.name) {
                self.take_items(kind);
            }
        }
    }

    /// What can't be is left as it is.
    fn become_these(&mut self, all: Map<String, Value>) {
        if let Ok(with) = serde_json::from_value::<Settings>(all.into()) {
            *self = Settings { replicas: std::mem::take(&mut self.replicas), ..with };
        }
    }

    /// Makes the list of these as the rows have it.
    fn take_items(&mut self, kind: &Kind) {
        let mut all = fields(self);
        let mut items: Vec<Value> = list(&all, kind).cloned().collect();
        let before = items.clone();
        let mut dictionaries = self.dictionary_settings.clone();
        for row in self.replicas.rows.values().filter(|r| r.kind == kind.name) {
            let at = items.iter().position(|i| text(i, "contentId") == row.replica_id);
            if !row.is_alive() {
                let old = at.map(|at| items.remove(at));
                let gone = |id: &str| id == row.replica_id || old.as_ref().is_some_and(|o| text(o, "id") == id);
                dictionaries.provider_order.retain(|o| !gone(o));
                dictionaries.provider_enabled.retain(|o, _| !gone(o));
                continue;
            }
            let mut item = match at {
                Some(at) => items[at].clone(),
                None => json!({ "id": row.replica_id, "contentId": row.replica_id }),
            };
            for &field in kind.fields {
                match row.get(field) {
                    // Cleared elsewhere.
                    Some(Value::Null) if kind.secret == ["apiKey"] => _ = item.as_object_mut().map(|i| i.remove(field)),
                    Some(value) if !value.is_null() => item[field] = value.clone(),
                    _ => {}
                }
            }
            if text(&item, "name").is_empty() || [CATALOG, SHELVES].contains(&kind.name) && text(&item, "url").is_empty() {
                continue;
            }
            if let Some(at) = at {
                items[at] = item;
                continue;
            }
            if kind.folder.is_some() {
                // Without them there is nothing to have yet: they are still on their way up.
                let Some(files) = listed(row) else { continue };
                let bundle = id();
                (item["bundleDir"], item["unavailable"]) = (bundle.clone().into(), true.into());
                if kind.name == DICTIONARY {
                    item["files"] = sorted(text(&item, "kind"), &files);
                    if !dictionaries.provider_order.contains(&row.replica_id) {
                        dictionaries.provider_order.push(row.replica_id.clone());
                    }
                    dictionaries.provider_enabled.entry(row.replica_id.clone()).or_insert(item["unsupported"] != true);
                } else {
                    (item["path"], item["id"]) = (format!("{bundle}/{}", files[0]).into(), bundle.into());
                }
            }
            items.push(item);
        }
        if kind.name == CATALOG {
            // Those that were put in order come last, in that order, and the rest newest first.
            let number = |i: &Value, key: &str| i[key].as_f64();
            items.sort_by(|a, b| match (number(a, "sortOrder"), number(b, "sortOrder")) {
                (None, None) => number(b, "addedAt").unwrap_or(0.).total_cmp(&number(a, "addedAt").unwrap_or(0.)),
                (a, b) => a.unwrap_or(-1.).total_cmp(&b.unwrap_or(-1.)),
            });
        }
        if [AI, PROMPTS, SPEECH].contains(&kind.name) {
            items.sort_by_key(|i| i["addedAt"].as_u64());
        }
        if kind.name == DICTIONARY {
            // An order from elsewhere may lack some that are here: they go before those that come with the app.
            let order = &mut dictionaries.provider_order;
            let first = order.iter().position(|o| o.starts_with("builtin:") || o.starts_with("web:builtin:")).unwrap_or(order.len());
            let lost: Vec<String> = items.iter().map(|i| text(i, "id").to_owned()).filter(|i| !order.contains(i)).collect();
            order.splice(first..first, lost);
            for own in crate::dictionary::Dictionaries::default().provider_order {
                if !order.contains(&own) {
                    order.push(own);
                }
            }
        }
        if items != before || dictionaries != self.dictionary_settings {
            all.insert(kind.list.into(), items.into());
            all.insert("dictionarySettings".into(), json!(dictionaries));
            self.become_these(all);
        }
    }
}

/// A file to go up or down.
pub struct Moving {
    pub name: String,
    pub path: PathBuf,
    /// Its hash, if it is known.
    pub hash: Option<String>,
}

impl Library {
    /// Gives a name that is the same on every device to what was imported before that was needed.
    pub(crate) fn name_imports(&mut self) {
        let mut all = fields(self.settings());
        let mut renamed = BTreeMap::new();
        for kind in &KINDS {
            let Some(items) = all.get_mut(kind.list).and_then(Value::as_array_mut) else { continue };
            for (k, item) in items.iter_mut().enumerate().filter(|(_, i)| text(i, "contentId").is_empty()) {
                let Some(folder) = kind.folder else {
                    if kind.name != CATALOG {
                        item["contentId"] = item["id"].clone();
                        continue;
                    }
                    item["contentId"] = catalog_id(text(item, "url")).into();
                    if item["addedAt"].is_null() {
                        item["addedAt"] = (now() - k as u64).into();
                    }
                    continue;
                };
                let mut names = names(kind, item);
                // What a dictionary goes by is this file of it.
                let main = match text(item, "kind") { "mdict" => "mdx", "stardict" => "ifo", "slob" => "slob", "bgl" => "bgl", _ => "dict" };
                let Some(main) = item["files"][main].as_str().map(str::to_owned).or(names.first().cloned()) else { continue };
                let path = self.dir().join(folder).join(text(item, "bundleDir")).join(&main);
                let Ok(content) = content_id(&path, &mut names) else { continue };
                if kind.name == DICTIONARY {
                    renamed.insert(text(item, "id").to_owned(), content.clone());
                    item["id"] = content.clone().into();
                }
                item["contentId"] = content.into();
            }
        }
        for (old, new) in &renamed {
            let order = all["dictionarySettings"]["providerOrder"].as_array_mut().into_iter().flatten();
            order.filter(|o| *o == old).for_each(|o| *o = new.clone().into());
            if let Some(on) = all["dictionarySettings"]["providerEnabled"].as_object_mut() && let Some(was) = on.remove(old) {
                on.insert(new.clone(), was);
            }
        }
        if let Ok(new) = serde_json::from_value::<Settings>(all.into()) {
            self.set_quietly(|s| *s = Settings { replicas: std::mem::take(&mut s.replicas), ..new });
        }
    }

    /// The things whose files are to go up, or to come here by themselves: fonts only do when they are asked for.
    pub(crate) fn files_to_move(&self) -> Vec<(String, bool)> {
        let (s, all) = (self.settings(), fields(self.settings()));
        let mut found = Vec::new();
        for kind in KINDS.iter().filter(|k| k.folder.is_some() && s.syncs(k.name)) {
            for item in list(&all, kind) {
                let Some(row) = s.replicas.rows.get(text(item, "contentId")).filter(|r| r.is_alive() && !r.unsent) else { continue };
                let here = item["unavailable"] != true;
                if here && (listed(row).is_none() || row.files_changed) || !here && kind.name != FONT && listed(row).is_some() {
                    found.push((format!("{}/{}", kind.name, row.replica_id), here));
                }
            }
        }
        found
    }

    /// The files of one of these, by its kind and id, and what it is called.
    pub(crate) fn files_of(&self, key: &str) -> Option<(String, Vec<Moving>)> {
        let (kind, content) = key.split_once('/')?;
        let (kind, all) = (KINDS.iter().find(|k| k.name == kind)?, fields(self.settings()));
        let item = list(&all, kind).find(|i| text(i, "contentId") == content)?;
        let row = self.settings().replicas.rows.get(content);
        let dir = self.dir().join(kind.folder?).join(text(item, "bundleDir"));
        let hash = |name: &str| row.and_then(|r| r.manifest_jsonb.as_ref()?["files"].as_array()?.iter().find(|f| text(f, "filename") == name)?["partialMd5"].as_str().map(str::to_owned));
        let names = if item["unavailable"] == true { row.and_then(listed).or_else(|| (kind.name == FONT).then(|| names(kind, item)))? } else { names(kind, item) };
        Some((text(item, "name").to_owned(), names.into_iter().map(|name| Moving { path: dir.join(&name), hash: hash(&name), name }).collect()))
    }

    /// The files of this went up.
    pub(crate) fn files_went(&mut self, key: &str, manifest: Value) {
        let content = key.rsplit('/').next().unwrap_or(key).to_owned();
        self.set_quietly(|s| s.replicas.write_files(&content, manifest));
    }

    /// The files of this are here now.
    pub(crate) fn files_came(&mut self, key: &str) {
        let Some((kind, content)) = key.split_once('/') else { return };
        let mut all = fields(self.settings());
        let Some(kind) = KINDS.iter().find(|k| k.name == kind) else { return };
        for item in all.get_mut(kind.list).and_then(Value::as_array_mut).into_iter().flatten().filter(|i| text(i, "contentId") == content) {
            item["unavailable"] = false.into();
        }
        self.set_quietly(|s| s.become_these(all));
    }

    /// Clears away the files of what other devices deleted.
    pub(crate) fn clear_files(&self, before: &Settings) {
        let (was, is) = (fields(before), fields(self.settings()));
        for kind in &KINDS {
            let dirs = |all| list(all, kind).map(|i| text(i, "bundleDir").to_owned()).collect::<Vec<_>>();
            let left = dirs(&is);
            for dir in dirs(&was).into_iter().filter(|d| !left.contains(d)) {
                // Their own folder, whose name is of this app's making.
                if let Some(folder) = kind.folder && !dir.is_empty() && dir.chars().all(|c| c.is_ascii_alphanumeric()) {
                    let _ = std::fs::remove_dir_all(self.dir().join(folder).join(dir));
                }
            }
        }
    }
}

const ALGORITHM: &str = "aes-gcm/pbkdf2-600k-sha256";
pub const SALTED: &str = "pbkdf2-600k-sha256";

/// What the reader's passphrase makes of each salt of the account, in base64: with it sign-ins are
/// encrypted. The passphrase itself is not kept.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Keys {
    /// The newest salt's name: what goes from here is encrypted with its key.
    pub active: String,
    pub keys: BTreeMap<String, String>,
}

impl Keys {
    /// Takes a while, which is its purpose.
    pub fn of(passphrase: &str, salts: &[(String, Vec<u8>)]) -> Self {
        let key = |salt: &[u8]| {
            let mut key = [0; 32];
            pbkdf2::derive(pbkdf2::PBKDF2_HMAC_SHA256, 600_000.try_into().expect("not 0"), salt, passphrase.as_bytes(), &mut key);
            B64.encode(key)
        };
        Self { active: salts.first().map(|s| s.0.clone()).unwrap_or_default(), keys: salts.iter().map(|(name, salt)| (name.clone(), key(salt))).collect() }
    }

    fn key(&self, salt: &str) -> Option<aead::LessSafeKey> {
        let bytes = B64.decode(self.keys.get(salt)?).ok()?;
        aead::UnboundKey::new(&aead::AES_256_GCM, &bytes).ok().map(aead::LessSafeKey::new)
    }

    pub fn seal(&self, text: &str) -> Option<Value> {
        let mut nonce = [0; 12];
        rand::fill(&mut nonce).ok()?;
        let mut sealed = text.as_bytes().to_vec();
        self.key(&self.active)?.seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), aead::Aad::empty(), &mut sealed).ok()?;
        let check = aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, text.as_bytes());
        Some(json!({ "c": B64.encode(sealed), "i": B64.encode(nonce), "s": self.active, "alg": ALGORITHM, "h": B64.encode(check) }))
    }

    /// None if it is by another passphrase, or by a salt that is no more.
    pub fn open(&self, sealed: &Value) -> Option<String> {
        if text(sealed, "alg") != ALGORITHM {
            return None;
        }
        let bytes = |key| B64.decode(text(sealed, key)).ok();
        let (nonce, mut all) = (aead::Nonce::try_assume_unique_for_key(&bytes("i")?).ok()?, bytes("c")?);
        let plain = self.key(text(sealed, "s"))?.open_in_place(nonce, aead::Aad::empty(), &mut all).ok()?;
        String::from_utf8(plain.to_vec()).ok()
    }
}

/// Where a secret is: the kind and id of its row, and the field.
type Secret = (&'static str, String, &'static str);

impl Settings {
    fn secrets(&self, all: &Map<String, Value>) -> Vec<(Secret, String)> {
        let said = |v: Option<&Value>| match v {
            Some(Value::String(s)) => s.clone(),
            Some(Value::Object(o)) if !o.is_empty() => Value::from(o.clone()).to_string(),
            _ => String::new(),
        };
        let mut found: Vec<_> = SECRET.iter().filter(|_| self.syncs(SETTINGS)).map(|&path| ((SETTINGS, SINGLETON.to_owned(), path), said(read(all, path)))).collect();
        for kind in KINDS.iter().filter(|k| self.syncs(k.name)) {
            for item in list(all, kind) {
                found.extend(kind.secret.iter().map(|&field| ((kind.name, text(item, "contentId").to_owned(), field), said(item.get(field)))));
            }
        }
        found
    }

    /// A field of a row that is encrypted, by the text of it.
    fn sealed(&self, (kind, id, field): &Secret) -> Option<&Value> {
        self.replicas.rows.get(id).filter(|r| r.kind == *kind && r.is_alive())?.get(field).filter(|v| v["c"].is_string())
    }

    /// Reads the sign-ins that came from elsewhere since, and encrypts those that were changed here.
    pub(crate) fn mind_secrets(&mut self, keys: &Keys) {
        let mut all = fields(self);
        for (secret, mut here) in self.secrets(&all) {
            let (kind, id, field) = secret.clone();
            let sealed = self.sealed(&secret).cloned();
            let code = |v: &Value| text(v, "c").to_owned();
            let new = sealed.as_ref().is_some_and(|s| self.replicas.rows[&id].opened.get(field) != Some(&code(s)));
            let there = sealed.as_ref().and_then(|s| keys.open(s));
            if let (true, Some(there)) = (new, &there) {
                let value = if field == "kosync.customHeaders" { serde_json::from_str(there).unwrap_or_default() } else { Value::from(there.clone()) };
                if kind == SETTINGS {
                    write(&mut all, field, value);
                } else if let Some(k) = KINDS.iter().find(|k| k.name == kind) {
                    for item in all.get_mut(k.list).and_then(Value::as_array_mut).into_iter().flatten().filter(|i| text(i, "contentId") == id) {
                        item[field] = value.clone();
                    }
                }
                here = there.clone();
            }
            // One by another passphrase than this device has is left alone; a salt that is gone took it along.
            let lost = sealed.as_ref().is_some_and(|s| there.is_none() && keys.keys.contains_key(text(s, "s")));
            let now = if there.as_deref() != Some(&*here) && !here.is_empty() && !lost {
                let Some(sealed) = keys.seal(&here) else { continue };
                self.replicas.write(kind, &id, [(field, sealed.clone())], false);
                Some(sealed)
            } else {
                sealed.filter(|_| there.is_some())
            };
            if let (Some(sealed), Some(row)) = (now, self.replicas.rows.get_mut(&id)) {
                row.opened.insert(field.into(), code(&sealed));
            }
        }
        if all != fields(self) {
            self.become_these(all);
        }
    }

    /// Whether there is a sign-in that needs the passphrase: one to read, or one to send.
    pub(crate) fn needs_keys(&self) -> bool {
        self.syncs("credentials") && self.secrets(&fields(self)).iter().any(|(secret, here)| match self.sealed(secret) {
            Some(s) => self.replicas.rows[&secret.1].opened.get(secret.2).map(String::as_str) != Some(text(s, "c")),
            None => !here.is_empty(),
        })
    }

    /// One of the encrypted fields, to try a passphrase on.
    pub(crate) fn sample(&self) -> Option<Value> {
        self.replicas.rows.values().filter(|r| r.is_alive()).flat_map(|r| r.fields_jsonb.values()).map(|f| &f["v"]).find(|v| v["c"].is_string() && v["s"].is_string()).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{dictionary::Imported, fonts::CustomFont, opds::Catalog};

    fn change(s: &mut Settings, how: &dyn Fn(&mut Settings)) {
        let before = s.clone();
        how(s);
        s.note_shared(&before);
    }

    fn rows(s: &Settings) -> Vec<Row> {
        s.replicas.rows.values().cloned().collect()
    }

    fn two() -> (Settings, Settings) {
        let new = || Settings { synced_at: 1, ..Default::default() };
        (new(), new())
    }

    #[test]
    fn settings_are_shared_and_older_rules_not_lost() {
        let rule = |pattern: &str| crate::proofread::Rule { id: pattern.into(), scope: "library".into(), pattern: pattern.into(), ..Default::default() };
        let patterns = |s: &Settings| s.proofread_rules.iter().map(|r| r.pattern.clone()).collect::<Vec<_>>();
        let (mut a, mut b) = two();
        b.synced_at = 0;
        change(&mut b, &|s| s.proofread_rules = vec![rule("early")]);
        assert!(b.replicas.rows.is_empty(), "nothing goes before what is there was seen");
        b.synced_at = 1;
        change(&mut a, &|s| (s.proofread_rules, s.user_stylesheet) = (vec![rule("one")], "p {}".into()));
        b.take_rows(rows(&a));
        assert_eq!((patterns(&b), &*b.user_stylesheet), (vec!["one".into(), "early".into()], "p {}"));
        a.take_rows(rows(&b));
        assert_eq!(patterns(&a), ["one", "early"]);
        change(&mut a, &|s| drop(s.proofread_rules.remove(0)));
        b.take_rows(rows(&a));
        assert_eq!(patterns(&b), ["early"]);
        let before = b.replicas.clone();
        change(&mut b, &|s| s.theme_mode = "dark".into());
        assert!(b.replicas == before, "what is this device's stays here");
    }

    #[test]
    fn fonts_and_dictionaries_come_with_their_files() {
        let (mut a, mut b) = two();
        let font = CustomFont { id: "f".into(), name: "Mine".into(), family: "Mine".into(), path: "x/Mine.ttf".into(), bundle_dir: "x".into(), content_id: "c1".into(), ..Default::default() };
        let words = Imported { id: "c2".into(), content_id: "c2".into(), kind: "stardict".into(), name: "Words".into(), bundle_dir: "y".into(), ..Default::default() };
        change(&mut a, &|s| {
            s.custom_fonts = vec![font.clone()];
            s.custom_dictionaries = vec![words.clone()];
            s.dictionary_settings.provider_order.insert(0, "c2".into());
        });
        b.take_rows(rows(&a));
        assert!(b.custom_fonts.is_empty() && b.custom_dictionaries.is_empty(), "their files are still to go up");
        a.replicas.write_files("c1", json!({ "files": [{ "filename": "Mine.ttf" }] }));
        a.replicas.write_files("c2", json!({ "files": [{ "filename": "w.ifo" }, { "filename": "w.idx" }, { "filename": "w.dict.dz" }] }));
        b.take_rows(rows(&a));
        let (f, d) = (&b.custom_fonts[0], &b.custom_dictionaries[0]);
        assert_eq!((&*f.family, f.unavailable, f.path == format!("{}/Mine.ttf", f.bundle_dir)), ("Mine", true, true));
        assert_eq!((d.files["dict"].as_str(), d.unavailable, &b.dictionary_settings.provider_order[0]), (Some("w.dict.dz"), true, &"c2".to_owned()));
        // A name changed there comes here, and isn't put back.
        change(&mut b, &|s| s.custom_dictionaries[0].name = "Better words".into());
        a.take_rows(rows(&b));
        change(&mut a, &|s| s.theme_mode = "dark".into());
        assert_eq!(a.custom_dictionaries[0].name, "Better words");
        // Deleted on one, gone on the other; and there again once it is imported again.
        change(&mut b, &|s| s.custom_fonts.clear());
        a.take_rows(rows(&b));
        assert!(a.custom_fonts.is_empty() && !a.replicas.rows["c1"].is_alive());
        change(&mut a, &|s| s.custom_fonts = vec![font.clone()]);
        b.take_rows(rows(&a));
        assert!(b.custom_fonts.len() == 1 && a.replicas.rows["c1"].files_changed);
        // A file's name is not to lead elsewhere.
        a.replicas.write_files("c2", json!({ "files": [{ "filename": "../w.ifo" }] }));
        assert!(listed(&a.replicas.rows["c2"]).is_none());
    }

    #[test]
    fn sign_ins_go_encrypted_and_only_when_asked_to() {
        // As WebCrypto derives and encrypts it.
        let keys = Keys::of("correct horse", &[("s1".into(), b"0123456789abcdef".to_vec())]);
        assert_eq!(keys.open(&keys.seal("grüße").unwrap()).as_deref(), Some("grüße"));
        let (mut a, mut b) = two();
        let catalog = Catalog { id: "1".into(), name: "Home".into(), url: "https://example.com/opds".into(), username: Some("me".into()), password: Some("secret".into()), rest: [("contentId".to_owned(), json!("k"))].into_iter().collect(), ..Default::default() };
        change(&mut a, &|s| (s.opds_catalogs, s.readwise.access_token) = (vec![catalog.clone()], "token".into()));
        assert!(!a.needs_keys());
        for s in [&mut a, &mut b] {
            s.sync_categories.insert("credentials".into(), true);
        }
        assert!(a.needs_keys());
        a.mind_secrets(&keys);
        assert!(!a.needs_keys() && !json!(a.replicas).to_string().contains("secret"));
        b.take_rows(rows(&a));
        assert!(b.needs_keys() && b.opds_catalogs[0].password.is_none());
        b.mind_secrets(&Keys::of("wrong", &[("s1".into(), b"0123456789abcdef".to_vec())]));
        assert!(b.opds_catalogs[0].password.is_none());
        b.mind_secrets(&keys);
        assert_eq!((b.opds_catalogs[0].password.as_deref(), &*b.readwise.access_token), (Some("secret"), "token"));
        change(&mut b, &|s| s.opds_catalogs[0].password = Some("other".into()));
        b.mind_secrets(&keys);
        a.take_rows(rows(&b));
        a.mind_secrets(&keys);
        assert_eq!(a.opds_catalogs[0].password.as_deref(), Some("other"));
    }
}
