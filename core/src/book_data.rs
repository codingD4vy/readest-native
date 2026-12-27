//! What is known of a book beyond its text, on its way to the reader's other devices: its X-Ray, and who speaks in it. As
//! Readest's services/sync/bookData, services/xray/sync.ts and services/tts/speakerSync.ts have it: files beside the book, in
//! Readest's cloud and on the reader's own servers, whose names say what is in them. None is ever changed.

use crate::{
    Result,
    cloud::Cloud,
    folder,
    library::{load, store},
    shared::md5,
    xray::{Batch, Data, Kept},
};
use serde_json::{Map, Value, json};
use std::{collections::{BTreeMap, BTreeSet, HashMap, HashSet}, path::Path};

/// One of the places where a book's files are.
pub trait Depot {
    /// The files of a kind; none where the book itself isn't there.
    fn list(&self, kind: &str) -> Result<Option<HashSet<String>>>;
    fn read(&self, kind: &str, name: &str) -> Option<Vec<u8>>;
    fn write(&self, kind: &str, name: &str, body: &[u8]) -> Result<()>;
}

pub struct InCloud<'a> {
    pub cloud: &'a Cloud,
    pub hash: &'a str,
}

impl Depot for InCloud<'_> {
    fn list(&self, kind: &str) -> Result<Option<HashSet<String>>> {
        let files = self.cloud.files_of(self.hash).map_err(|e| e.to_string())?;
        let folder = format!("/{}/{kind}/", self.hash);
        let is_data = |key: &str| key.split_once("/Books/").is_some_and(|k| k.1.matches('/').count() == 2);
        let is_picture = |key: &str| key.rsplit_once('.').is_some_and(|e| ["png", "jpg", "jpeg", "webp", "gif"].contains(&&*e.1.to_lowercase()));
        let has_book = files.iter().any(|f| !is_data(f) && !is_picture(f));
        Ok(has_book.then(|| files.iter().filter_map(|f| f.split_once(&folder)).map(|f| f.1.to_owned()).filter(|f| !f.is_empty() && !f.contains('/')).collect()))
    }

    fn read(&self, kind: &str, name: &str) -> Option<Vec<u8>> {
        self.cloud.data_file(self.hash, kind, name).ok()
    }

    fn write(&self, kind: &str, name: &str, body: &[u8]) -> Result<()> {
        self.cloud.send_data_file(self.hash, kind, name, body).map_err(|e| e.to_string())
    }
}

pub struct InFolder<'a> {
    pub folder: &'a folder::Folder<'a>,
    pub hash: &'a str,
}

impl Depot for InFolder<'_> {
    fn list(&self, kind: &str) -> Result<Option<HashSet<String>>> {
        self.folder.data_files(self.hash, kind).map(Some).map_err(|e| e.to_string())
    }

    fn read(&self, kind: &str, name: &str) -> Option<Vec<u8>> {
        self.folder.data_file(self.hash, kind, name)
    }

    fn write(&self, kind: &str, name: &str, body: &[u8]) -> Result<()> {
        self.folder.send_data_file(self.hash, kind, name, body).map_err(|e| e.to_string())
    }
}

type Listed = Vec<Option<HashSet<String>>>;

fn listed(depots: &[&dyn Depot], kind: &str) -> Listed {
    depots.iter().map(|d| match d.list(kind) {
        Ok(files) => files,
        Err(e) => {
            eprintln!("{kind}: {e}");
            None
        }
    }).collect()
}

/// Sends each what it lacks. After one that fails the rest would, too.
fn send(depots: &[&dyn Depot], kind: &str, there: &Listed, files: &[(String, String)]) {
    for (depot, there) in depots.iter().zip(there) {
        let Some(there) = there else { continue };
        if let Some(e) = files.iter().filter(|f| !there.contains(&f.0)).find_map(|f| depot.write(kind, &f.0, f.1.as_bytes()).err()) {
            eprintln!("{kind}: {e}");
        }
    }
}

fn read(depots: &[&dyn Depot], kind: &str, there: &Listed, name: &str) -> Option<Vec<u8>> {
    depots.iter().zip(there).filter(|d| d.1.as_ref().is_some_and(|f| f.contains(name))).find_map(|d| d.0.read(kind, name))
}

#[derive(Clone)]
struct Link {
    start: u64,
    end: u64,
    before: String,
    hash: String,
    batch: Option<Batch>,
    file: String,
    body: String,
}

/// Batches as files: `<generation>-<start>-<end>-<the one before>-<hash>.json`. Each was read knowing what those before it found.
fn links(generation: u64, batches: &[Batch]) -> Vec<Link> {
    let (mut before, mut start) = ("0".to_owned(), 0);
    batches.iter().map(|batch| {
        let body = format!("{{\"endCfi\":{},\"data\":{}}}", json!(batch.end_cfi), serde_json::to_string(&batch.data).unwrap_or_default());
        let hash = md5(&format!("{before}\n{body}"))[..7].to_owned();
        let file = format!("{generation}-{start}-{}-{before}-{hash}.json", batch.position);
        let link = Link { start, end: batch.position, before: std::mem::replace(&mut before, hash.clone()), hash, batch: Some(batch.clone()), file, body };
        start = batch.position;
        link
    }).collect()
}

/// A file's generation and link; one that only says it was cleared has none.
fn named(file: &str) -> Option<(u64, Option<Link>)> {
    let parts: Vec<&str> = file.strip_suffix(".json")?.split('-').collect();
    match parts[..] {
        [generation] => Some((generation.parse().ok()?, None)),
        [generation, start, end, before, hash] => {
            let link = Link { start: start.parse().ok()?, end: end.parse().ok()?, before: before.into(), hash: hash.into(), batch: None, file: file.into(), body: String::new() };
            Some((generation.parse().ok()?, Some(link).filter(|l| l.end > l.start)))
        }
        _ => None,
    }
}

/// Those that read furthest from the start of the book; the first met where several do.
fn furthest(links: &[Link], at: u64, before: &str, known: &mut HashMap<(u64, String), Vec<usize>>) -> Vec<usize> {
    let key = (at, before.to_owned());
    if let Some(path) = known.get(&key) {
        return path.clone();
    }
    let mut best: Vec<usize> = Vec::new();
    for (i, link) in links.iter().enumerate().filter(|l| l.1.start == at && l.1.before == before) {
        let path: Vec<usize> = std::iter::once(i).chain(furthest(links, link.end, &link.hash, known)).collect();
        if links[*path.last().expect("one at least")].end > best.last().map_or(at, |b| links[*b].end) {
            best = path;
        }
    }
    known.insert(key, best.clone());
    best
}

/// Brings a book's X-Ray up to what is elsewhere: another that begins anew, or one that read further. Then sends what is
/// lacking there. Whether what is kept here changed.
pub fn sync_xray(dir: &Path, depots: &[&dyn Depot]) -> Result<bool> {
    const KIND: &str = "xray";
    let there = listed(depots, KIND);
    let remote: BTreeSet<&String> = there.iter().flatten().flatten().collect();
    let kept = Kept::open(dir);
    let mut now = kept.clone();
    if let Some(newer) = remote.iter().filter_map(|f| named(f)).map(|n| n.0).max().filter(|g| *g > now.generation) {
        now = Kept { generation: newer, batches: Vec::new() };
    }
    let mut all = links(now.generation, &now.batches);
    all.extend(remote.iter().filter_map(|f| named(f)).filter(|n| n.0 == now.generation).filter_map(|n| n.1));
    let chain = furthest(&all, 0, "0", &mut HashMap::new());
    if chain.last().map_or(0, |l| all[*l].end) > now.end().unwrap_or(0) {
        let of = |link: &Link| link.batch.clone().or_else(|| {
            let body: Value = serde_json::from_slice(&read(depots, KIND, &there, &link.file)?).ok()?;
            Some(Batch { position: link.end, end_cfi: body["endCfi"].as_str()?.into(), data: serde_json::from_value::<Data>(body["data"].clone()).ok()? })
        });
        // All or none: a gap would read as if the book never said it.
        if let Some(batches) = chain.iter().map(|l| of(&all[*l])).collect::<Option<Vec<_>>>() {
            now.batches = batches;
        }
    }
    let changed = now != kept && Kept::change(dir, |k| {
        // Unless it went on here meanwhile.
        let same = *k == kept;
        if same {
            *k = now.clone();
        }
        same
    })?;
    let clears = (now.generation > 0).then(|| (format!("{}.json", now.generation), "{}".to_owned()));
    let files: Vec<_> = clears.into_iter().chain(links(now.generation, &now.batches).into_iter().map(|l| (l.file, l.body))).collect();
    send(depots, KIND, &there, &files);
    Ok(changed)
}

/// So many chapters are in a file about who speaks.
const CHAPTERS: u64 = 32;

type Answers = BTreeMap<String, Vec<Option<(String, u64)>>>;

fn answers(ids: &Value, times: &Value) -> Answers {
    ids.as_object().into_iter().flatten().map(|(paragraph, ids)| {
        let of = |(i, id): (usize, &Value)| Some((id.as_str()?.to_owned(), times[paragraph][i].as_u64().unwrap_or(0)));
        (paragraph.clone(), ids.as_array().into_iter().flatten().enumerate().map(of).collect())
    }).collect()
}

/// What is known as the chapters of each file, by its name: the same for two devices that know the same.
fn speaker_files(known: &Map<String, Value>) -> BTreeMap<String, String> {
    let none = Value::Null;
    let of = |key: &str| known.get(key).unwrap_or(&none);
    let mut parts: BTreeMap<u64, BTreeMap<u64, [Answers; 2]>> = BTreeMap::new();
    for section in known.keys().chain(of("picked").as_object().into_iter().flat_map(Map::keys)).filter_map(|k| k.parse::<u64>().ok()) {
        let key = section.to_string();
        let both = [answers(of(&key), &of("foundAt")[&key]), answers(&of("picked")[&key], &of("pickedAt")[&key])];
        parts.entry(section / CHAPTERS).or_default().insert(section, both);
    }
    parts.into_iter().map(|(part, sections)| {
        let latest = sections.values().flatten().flat_map(|a| a.values()).flatten().flatten().map(|a| a.1).max().unwrap_or(0);
        // Written out, as its name goes by it.
        let text = |a: &Answers| serde_json::to_string(a).unwrap_or_default();
        let body: Vec<String> = sections.iter().map(|(n, [found, picked])| format!("\"{n}\":{{\"found\":{},\"picked\":{}}}", text(found), text(picked))).collect();
        let body = format!("{{{}}}", body.join(","));
        (format!("{part}-{latest}-{}.json", md5(&body)), body)
    }).collect()
}

/// Adds another device's: somebody over nobody, then the later, and on both the same one if neither is.
fn merge(known: &mut Map<String, Value>, (ids, times): ([&str; 2], [&str; 2]), theirs: &Value) {
    fn at<'a>(known: &'a mut Map<String, Value>, path: [&str; 2]) -> &'a mut Map<String, Value> {
        let mut here = known;
        for step in path.into_iter().filter(|s| !s.is_empty()) {
            let next = here.entry(step.to_owned()).or_insert_with(|| json!({}));
            if !next.is_object() {
                *next = json!({});
            }
            here = next.as_object_mut().expect("just made");
        }
        here
    }
    for (paragraph, said) in theirs.as_object().into_iter().flatten() {
        for (i, answer) in said.as_array().into_iter().flatten().enumerate() {
            let list = |all: &mut Map<String, Value>, or: Value| -> Vec<Value> {
                let mut list = all.get(paragraph).and_then(Value::as_array).cloned().unwrap_or_default();
                list.resize(list.len().max(i + 1), or);
                list
            };
            let mut who = list(at(known, ids), Value::Null);
            let mut when = list(at(known, times), Value::Null);
            if let (Some(id), Some(time)) = (answer[0].as_str(), answer[1].as_u64()) {
                let mine = when[i].as_u64().unwrap_or(0);
                if who[i].as_str().is_none_or(|w| time > mine || time == mine && id > w) {
                    (who[i], when[i]) = (id.into(), time.into());
                }
            }
            at(known, ids).insert(paragraph.clone(), who.into());
            at(known, times).insert(paragraph.clone(), when.into());
        }
    }
}

/// Takes in who speaks in a book by other devices, and sends what is lacking there. Whether something came in.
pub fn sync_speakers(dir: &Path, depots: &[&dyn Depot]) -> Result<bool> {
    const KIND: &str = "speakers";
    let file = dir.join("speakers.json");
    let open = || load::<Map<String, Value>>(&file).ok().flatten().unwrap_or_default();
    let names = |known: &Map<String, Value>| -> BTreeSet<String> { known.get("synced").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect() };
    let there = listed(depots, KIND);
    let mut synced = names(&open());
    let mut remote: Vec<(u64, u64, &String)> = there.iter().flatten().flatten().filter(|f| !synced.contains(*f)).filter_map(|f| {
        let mut parts = f.strip_suffix(".json")?.split('-');
        Some((parts.next()?.parse().ok()?, parts.next()?.parse().ok()?, f))
    }).collect();
    // The latest first: it may have the others in it.
    remote.sort_by(|a, b| a.0.cmp(&b.0).then(b.1.cmp(&a.1)).then(a.2.cmp(b.2)));
    let mut taken = Vec::new();
    for (.., name) in remote {
        if synced.contains(name) {
            continue;
        }
        let Some(part) = read(depots, KIND, &there, name).and_then(|b| serde_json::from_slice::<Value>(&b).ok()).filter(|p| p["sections"].is_object()) else { continue };
        synced.insert(name.clone());
        synced.extend(part["synced"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned));
        taken.push(part);
    }
    let mut known = open();
    for (section, both) in taken.iter().flat_map(|p| p["sections"].as_object().into_iter().flatten()) {
        merge(&mut known, ([section, ""], ["foundAt", section]), &both["found"]);
        merge(&mut known, (["picked", section], ["pickedAt", section]), &both["picked"]);
    }
    let files = speaker_files(&known);
    let before = names(&known);
    let all: BTreeSet<String> = before.iter().chain(&synced).chain(files.keys()).cloned().collect();
    let bodies: Vec<(String, String)> = files.iter().map(|(name, sections)| {
        let part = name.split_inclusive('-').next().unwrap_or_default();
        let others: Vec<&String> = all.iter().filter(|o| *o != name && o.starts_with(part)).collect();
        (name.clone(), format!("{{\"sections\":{sections},\"synced\":{}}}", json!(others)))
    }).collect();
    if all.len() != before.len() {
        known.insert("synced".into(), json!(all));
        store(&file, &known)?;
    }
    send(depots, KIND, &there, &bodies);
    Ok(!taken.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xray::Entity;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Shelf(Mutex<HashMap<String, Vec<u8>>>);

    impl Depot for Shelf {
        fn list(&self, kind: &str) -> Result<Option<HashSet<String>>> {
            Ok(Some(self.0.lock().unwrap().keys().filter_map(|k| k.strip_prefix(&format!("{kind}/"))).map(str::to_owned).collect()))
        }
        fn read(&self, kind: &str, name: &str) -> Option<Vec<u8>> {
            self.0.lock().unwrap().get(&format!("{kind}/{name}")).cloned()
        }
        fn write(&self, kind: &str, name: &str, body: &[u8]) -> Result<()> {
            self.0.lock().unwrap().insert(format!("{kind}/{name}"), body.into());
            Ok(())
        }
    }

    fn homes(name: &str) -> [std::path::PathBuf; 2] {
        [1, 2].map(|n| {
            let dir = std::env::temp_dir().join(format!("readest-data-{name}-{}-{n}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            dir
        })
    }

    #[test]
    fn an_xray_goes_on_where_another_device_left_off() {
        let (shelf, [one, two]) = (Shelf::default(), homes("xray"));
        let batch = |position, name: &str| Batch { position, end_cfi: "epubcfi(/6/2!/4)".into(), data: Data { entities: vec![Entity { name: name.into(), ..Entity::default() }], ..Data::default() } };
        let put = |dir: &Path, b: Batch| Kept::change(dir, |k| { k.batches.push(b); true }).unwrap();
        put(&one, batch(10, "Alice"));
        assert!(!sync_xray(&one, &[&shelf]).unwrap());
        assert!(sync_xray(&two, &[&shelf]).unwrap());
        put(&two, batch(20, "Dinah"));
        put(&one, batch(15, "Hatter"));
        sync_xray(&one, &[&shelf]).unwrap();
        assert!(!sync_xray(&two, &[&shelf]).unwrap(), "the other read less far");
        assert!(sync_xray(&one, &[&shelf]).unwrap());
        assert_eq!(Kept::open(&one), Kept::open(&two));
        Kept::clear(&two).unwrap();
        sync_xray(&two, &[&shelf]).unwrap();
        assert!(sync_xray(&one, &[&shelf]).unwrap() && Kept::open(&one).batches.is_empty());
        [one, two].iter().for_each(|d| std::fs::remove_dir_all(d).unwrap());
    }

    #[test]
    fn who_speaks_is_agreed_on() {
        let (shelf, [one, two]) = (Shelf::default(), homes("speakers"));
        let put = |dir: &Path, v: Value| std::fs::write(dir.join("speakers.json"), v.to_string()).unwrap();
        put(&one, json!({ "3": { "p": ["a", null] }, "foundAt": { "3": { "p": [5, 5] } } }));
        put(&two, json!({ "3": { "p": ["b", "c"] }, "foundAt": { "3": { "p": [4, 4] } }, "picked": { "40": { "q": [""] } }, "pickedAt": { "40": { "q": [9] } } }));
        sync_speakers(&one, &[&shelf]).unwrap();
        assert!(sync_speakers(&two, &[&shelf]).unwrap());
        assert!(sync_speakers(&one, &[&shelf]).unwrap());
        let known = |dir: &Path| load::<Value>(&dir.join("speakers.json")).unwrap().unwrap();
        assert_eq!((&known(&one)["3"]["p"], &known(&one)["picked"]["40"]["q"]), (&json!(["a", "c"]), &json!([""])));
        assert_eq!(known(&one)["3"], known(&two)["3"]);
        assert!(!sync_speakers(&two, &[&shelf]).unwrap() || known(&two)["3"] == known(&one)["3"]);
        [one, two].iter().for_each(|d| std::fs::remove_dir_all(d).unwrap());
    }
}
