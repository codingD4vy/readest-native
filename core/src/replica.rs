//! What a reader's devices share besides books: rows whose fields each say when they were last
//! changed, so that of two changes to one field the later wins, whichever arrives first
//! (Readest's libs/crdt.ts). The shelves are such rows, and one more has the custom themes.

use crate::library::{Settings, fields, now};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;

pub const SHELF: &str = "bookshelf";
pub const SETTINGS: &str = "settings";
/// The one row of settings.
pub const SINGLETON: &str = "singleton";
const THEMES: &str = "globalReadSettings.customThemes";
const RULES: &str = "globalViewSettings.proofreadRules";
/// What else that row has, by Readest's names: its SETTINGS_WHITELIST, as far as this app has it.
// ponytail: not yet the dictionaries' order, which means little while the dictionaries themselves stay on
// their device, nor sign-ins to other services, which Readest encrypts with a passphrase.
const SHARED: [&str; 6] = [
    RULES, "globalViewSettings.userStylesheet", "globalReadSettings.customHighlightColors", "globalReadSettings.userHighlightColors",
    "globalReadSettings.defaultHighlightLabels", "globalReadSettings.customTtsHighlightColors",
];
/// The server refuses times further than a minute from its own.
const LEAD: u64 = 60_000;

/// Tells later from earlier across devices, even where their clocks differ a little: a time, a
/// count within it, and the device. As text these sort by time.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Clock {
    physical_ms: u64,
    counter: u32,
    /// The latest the cloud sent.
    observed: String,
}

/// A stamp's time and count.
pub fn read_stamp(stamp: &str) -> Option<(u64, u32)> {
    let mut parts = stamp.splitn(3, '-');
    let (ms, count) = (parts.next()?, parts.next()?);
    let fine = ms.len() == 13 && count.len() == 8 && parts.next().is_some_and(|d| !d.is_empty());
    fine.then(|| Some((u64::from_str_radix(ms, 16).ok()?, u32::from_str_radix(count, 16).ok()?)))?
}

impl Clock {
    pub fn next(&mut self, device: &str) -> String {
        // It was saved while this device's clock was ahead: from there nothing would be taken until then.
        let seen = read_stamp(&self.observed).map_or(0, |s| s.0);
        if self.physical_ms > now().max(seen) + LEAD {
            (self.physical_ms, self.counter) = read_stamp(&self.observed).unwrap_or_default();
        }
        if now() > self.physical_ms {
            (self.physical_ms, self.counter) = (now(), 0);
        } else {
            self.counter += 1;
        }
        format!("{:013x}-{:08x}-{device}", self.physical_ms, self.counter)
    }

    pub fn observe(&mut self, stamp: &str) {
        if let Some(theirs) = read_stamp(stamp) {
            (self.physical_ms, self.counter) = theirs.max((self.physical_ms, self.counter));
            if *stamp > *self.observed {
                self.observed = stamp.to_owned();
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Row {
    /// Whose it is; empty until it is sent for the first time.
    #[serde(default)]
    pub user_id: String,
    pub kind: String,
    pub replica_id: String,
    /// By name: the value `v`, when it was set `t`, and by which device `s`.
    pub fields_jsonb: Map<String, Value>,
    #[serde(default)]
    pub deleted_at_ts: Option<String>,
    pub updated_at_ts: String,
    #[serde(default = "one")]
    pub schema_version: u32,
    /// Changed here, and not sent yet.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unsent: bool,
}

fn one() -> u32 {
    1
}

impl Row {
    pub fn get(&self, field: &str) -> Option<&Value> {
        self.fields_jsonb.get(field)?.get("v")
    }

    pub fn stamp(&self, field: &str) -> Option<&str> {
        self.fields_jsonb.get(field)?.get("t")?.as_str()
    }

    fn is_sound(&self) -> bool {
        let dated = |(_, f): (&String, &Value)| f["t"].as_str().and_then(read_stamp).is_some() && f.get("v").is_some();
        read_stamp(&self.updated_at_ts).is_some() && (self.kind == SETTINGS || self.fields_jsonb.iter().all(dated))
    }

    /// What goes to the cloud, stamped anew: a change may have waited for a day, and the server
    /// takes only what is of this minute. The fields keep their times, which decide who wins.
    pub fn to_push(&self, user: &str, clock: &mut Clock, device: &str) -> Value {
        let at = clock.next(device).max(self.updated_at_ts.clone());
        json!({
            "user_id": user, "kind": self.kind, "replica_id": self.replica_id, "fields_jsonb": self.fields_jsonb,
            "manifest_jsonb": null, "reincarnation": null, "schema_version": self.schema_version,
            "deleted_at_ts": self.deleted_at_ts.is_some().then_some(&at), "updated_at_ts": at,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Replicas {
    device: String,
    clock: Clock,
    pub rows: BTreeMap<String, Row>,
}

/// A theme of the reader's own: text, page and link color, in the light and in the dark.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CustomTheme {
    pub name: String,
    pub label: String,
    pub colors: Modes,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Modes {
    pub light: Colors,
    pub dark: Colors,
}

/// As `#rrggbb`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Colors {
    pub fg: String,
    pub bg: String,
    pub primary: String,
}

impl CustomTheme {
    /// A theme goes by its label: saved under the label of another, it takes that one's place.
    pub fn name(label: &str) -> String {
        crate::library::group_id(label)
    }
}

impl Replicas {
    pub fn device(&mut self) -> String {
        if self.device.is_empty() {
            self.device = uuid::Uuid::new_v4().to_string();
        }
        self.device.clone()
    }

    /// Sets fields of a row, or deletes it. Returns the time of it.
    pub fn write(&mut self, kind: &str, id: &str, fields: impl IntoIterator<Item = (&'static str, Value)>, deleted: bool) -> String {
        let at = self.stamp();
        self.write_at(&at, kind, id, fields, deleted);
        at
    }

    /// The time of what is written next. Rows that count only together are of one time.
    pub fn stamp(&mut self) -> String {
        let device = self.device();
        // Later than all that is here, or it would lose to it; but the clock the cloud is told
        // the time by must not run ahead with a row that does.
        let mut clock = self.clock.clone();
        self.rows.values().for_each(|r| clock.observe(&r.updated_at_ts));
        clock.next(&device)
    }

    pub fn write_at(&mut self, at: &str, kind: &str, id: &str, fields: impl IntoIterator<Item = (&'static str, Value)>, deleted: bool) {
        let device = self.device();
        let row = self.rows.entry(id.to_owned()).or_insert_with(|| Row {
            user_id: String::new(), kind: kind.into(), replica_id: id.into(), fields_jsonb: Map::new(),
            deleted_at_ts: None, updated_at_ts: at.to_owned(), schema_version: 1, unsent: true,
        });
        for (name, value) in fields {
            row.fields_jsonb.insert(name.into(), json!({ "v": value, "t": at, "s": device }));
        }
        if deleted {
            row.deleted_at_ts = Some(at.to_owned());
        }
        (row.updated_at_ts, row.unsent) = (at.to_owned(), true);
    }

    /// Takes in what the cloud has.
    pub fn merge(&mut self, cloud: Vec<Row>) {
        for mut theirs in cloud {
            if theirs.kind == SETTINGS {
                // The rest is for things this app doesn't have, sign-ins to other services among them.
                theirs.fields_jsonb.retain(|name, field| (name == THEMES || SHARED.contains(&&**name)) && field["t"].is_string());
            }
            if ![SHELF, SETTINGS].contains(&&*theirs.kind) || !theirs.is_sound() {
                continue;
            }
            self.clock.observe(&theirs.updated_at_ts);
            // What another account left here is not this one's to mix with.
            let ours = self.rows.get_mut(&theirs.replica_id).filter(|r| r.user_id.is_empty() || r.user_id == theirs.user_id);
            let Some(ours) = ours else {
                self.rows.insert(theirs.replica_id.clone(), theirs);
                continue;
            };
            for (name, field) in theirs.fields_jsonb {
                let at = |f: &Value| (f["t"].as_str().unwrap_or_default().to_owned(), f["s"].as_str().unwrap_or_default().to_owned());
                if ours.fields_jsonb.get(&name).is_none_or(|f| at(f) < at(&field)) {
                    ours.fields_jsonb.insert(name, field);
                }
            }
            ours.user_id = theirs.user_id;
            ours.deleted_at_ts = ours.deleted_at_ts.take().max(theirs.deleted_at_ts);
            ours.updated_at_ts = ours.updated_at_ts.clone().max(theirs.updated_at_ts);
        }
    }

    /// What `user`'s cloud hasn't got yet: the rows as they are here, and as they go.
    pub fn unsent(&mut self, user: &str) -> Vec<(Row, Value)> {
        let device = self.device();
        let rows: Vec<Row> = self.rows.values().filter(|r| r.unsent && (r.user_id.is_empty() || r.user_id == user)).cloned().collect();
        rows.into_iter().map(|r| { let sent = r.to_push(user, &mut self.clock, &device); (r, sent) }).collect()
    }

    /// The cloud took this row; it may have been changed again meanwhile.
    pub fn sent(&mut self, row: &Row) {
        if let Some(ours) = self.rows.get_mut(&row.replica_id).filter(|r| *r == row) {
            ours.unsent = false;
        }
    }

    pub fn themes(&self) -> Vec<CustomTheme> {
        let list = self.rows.get(SINGLETON).and_then(|r| r.get(THEMES)?.as_array());
        list.into_iter().flatten().filter_map(|t| CustomTheme::deserialize(t).ok()).collect()
    }

    /// Adds a theme, puts it in the place of the one of its name, or takes that away.
    pub fn set_theme(&mut self, theme: &CustomTheme, keep: bool) {
        let mut list = self.rows.get(SINGLETON).and_then(|r| r.get(THEMES)?.as_array().cloned()).unwrap_or_default();
        let new = keep.then(|| json!(theme));
        match list.iter().position(|t| t["name"] == *theme.name) {
            Some(at) => drop(list.splice(at..=at, new)),
            None => list.extend(new),
        }
        self.write(SETTINGS, SINGLETON, [(THEMES, list.into())], false);
    }
}

/// What this app calls a setting of that row.
fn own(path: &str) -> &str {
    path.rsplit('.').next().unwrap_or(path)
}

impl Settings {
    /// Writes down for the other devices what was changed of it here. As in Readest, that is nothing
    /// before the first sync: what is in the cloud comes first.
    pub(crate) fn note_shared(&mut self, before: &Settings) {
        if self.synced_at == 0 {
            return;
        }
        let (was, is) = (fields(before), fields(self));
        let new: Vec<_> = SHARED.into_iter().filter(|p| was.get(own(p)) != is.get(own(p))).map(|p| (p, is[own(p)].clone())).collect();
        if !new.is_empty() {
            self.replicas.write(SETTINGS, SINGLETON, new, false);
        }
    }

    /// Takes in rows of the cloud, and puts what is new of the settings in its place.
    pub(crate) fn take_rows(&mut self, rows: Vec<Row>) {
        let stamp = |s: &Self, path: &str| s.replicas.rows.get(SINGLETON).and_then(|r| r.stamp(path)).map(str::to_owned);
        let (before, ours) = (SHARED.map(|path| stamp(self, path)), self.proofread_rules.clone());
        self.replicas.merge(rows);
        for (path, before) in SHARED.into_iter().zip(&before) {
            let Some(new) = self.replicas.rows.get(SINGLETON).filter(|_| stamp(self, path) != *before).and_then(|r| r.get(path)).cloned() else { continue };
            let mut all = fields(self);
            all.insert(own(path).into(), new);
            // What it can't be is left as it is.
            if let Ok(with) = serde_json::from_value::<Settings>(all.into()) {
                *self = Settings { replicas: std::mem::take(&mut self.replicas), ..with };
            }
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn theme(label: &str, bg: &str) -> CustomTheme {
        let colors = Colors { fg: "#111111".into(), bg: bg.into(), primary: "#0000ff".into() };
        CustomTheme { name: CustomTheme::name(label), label: label.into(), colors: Modes { light: colors.clone(), dark: colors } }
    }

    #[test]
    fn the_later_change_wins_on_both_devices() {
        let (mut a, mut b) = (Replicas::default(), Replicas::default());
        a.set_theme(&theme("Paper", "#ffffff"), true);
        let row = |r: &Replicas| r.rows[SINGLETON].clone();
        b.merge(vec![row(&a)]);
        assert_eq!(b.themes(), a.themes());
        b.set_theme(&theme("Paper", "#eeeeee"), true);
        b.set_theme(&theme("Night", "#000000"), true);
        let late = row(&a);
        a.merge(vec![row(&b)]);
        b.merge(vec![late]);
        assert_eq!(a.themes(), b.themes());
        assert_eq!(a.themes().iter().map(|t| &*t.colors.light.bg).collect::<Vec<_>>(), ["#eeeeee", "#000000"]);
        a.set_theme(&theme("Paper", ""), false);
        assert_eq!(a.themes().len(), 1);
    }

    #[test]
    fn settings_are_shared_and_older_rules_not_lost() {
        let rule = |pattern: &str| crate::proofread::Rule { id: pattern.into(), scope: "library".into(), pattern: pattern.into(), ..Default::default() };
        let patterns = |s: &Settings| s.proofread_rules.iter().map(|r| r.pattern.clone()).collect::<Vec<_>>();
        let row = |s: &Settings| vec![s.replicas.rows[SINGLETON].clone()];
        let set = |s: &mut Settings, change: &dyn Fn(&mut Settings)| { let before = s.clone(); change(s); s.note_shared(&before); };
        let (mut a, mut b) = (Settings::default(), Settings::default());
        set(&mut b, &|s| s.proofread_rules = vec![rule("early")]);
        assert!(b.replicas.rows.is_empty(), "nothing goes before what is there was seen");
        (a.synced_at, b.synced_at) = (1, 1);
        set(&mut a, &|s| (s.proofread_rules, s.user_stylesheet) = (vec![rule("one")], "p {}".into()));
        b.take_rows(row(&a));
        assert_eq!((patterns(&b), &*b.user_stylesheet), (vec!["one".into(), "early".into()], "p {}"));
        a.take_rows(row(&b));
        assert_eq!(patterns(&a), ["one", "early"]);
        set(&mut a, &|s| drop(s.proofread_rules.remove(0)));
        b.take_rows(row(&a));
        assert_eq!(patterns(&b), ["early"]);
        let before = b.replicas.clone();
        set(&mut b, &|s| s.theme_mode = "dark".into());
        assert!(b.replicas == before, "what is this device's stays here");
    }

    #[test]
    fn other_settings_are_neither_kept_nor_sent() {
        let mut a = Replicas::default();
        let at = Clock::default().next("other");
        let field = |v: Value| json!({ "v": v, "t": at, "s": "other" });
        let fields = json!({ THEMES: field(json!([])), "kosync.password": { "c": "x", "i": "x", "s": "x", "alg": "x", "h": "x" }, "ankiProfiles": field(json!([])) });
        let row: Row = serde_json::from_value(json!({ "user_id": "me", "kind": "settings", "replica_id": "singleton", "fields_jsonb": fields,
            "manifest_jsonb": null, "deleted_at_ts": null, "reincarnation": null, "updated_at_ts": at, "schema_version": 1 })).unwrap();
        a.merge(vec![row]);
        assert_eq!(a.rows[SINGLETON].fields_jsonb.keys().collect::<Vec<_>>(), [THEMES]);
        assert!(a.unsent("me").is_empty());
        a.set_theme(&theme("Paper", "#ffffff"), true);
        assert_eq!(a.unsent("me").len(), 1);
        assert!(a.unsent("someone else").is_empty(), "one account's settings don't go to another's");
        let (row, sent) = a.unsent("me").remove(0);
        assert!(sent["updated_at_ts"].as_str().unwrap() >= &*row.updated_at_ts);
        a.sent(&row);
        assert!(a.unsent("me").is_empty());
    }
}
