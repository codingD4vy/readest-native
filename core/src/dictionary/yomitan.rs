//! Yomitan's dictionaries of Japanese (and other languages): a zip with banks of terms in JSON. As Readest's plugins/yomitan.

use super::{Dictionary, Entry, Imported};
use crate::{Result, sheet::escape};
use serde_json::Value;
use std::{collections::{BTreeMap, HashSet}, fs::File, io::{BufReader, Read}, path::Path, sync::{Arc, Mutex}};
use zip::ZipArchive;

type Zip = Arc<Mutex<ZipArchive<BufReader<File>>>>;

pub struct Yomitan {
    pub name: String,
    zip: Zip,
    /// A line for each spelling and reading, in order: the word, its bank, and which it is there.
    index: String,
    tags: BTreeMap<String, String>,
    /// By the word: how often it is met, and how it is said.
    meta: BTreeMap<String, Vec<(String, Value)>>,
}

fn read(zip: &Zip, name: &str) -> Option<Vec<u8>> {
    let mut zip = zip.lock().unwrap_or_else(|e| e.into_inner());
    let mut out = Vec::new();
    zip.by_name(name).ok()?.take(64 << 20).read_to_end(&mut out).ok()?;
    Some(out)
}

fn json(zip: &Zip, name: &str) -> Option<Value> {
    serde_json::from_slice(&read(zip, name)?).ok()
}

/// All the files of a kind, `term_bank_1.json` and so on.
fn banks<'a>(zip: &'a Zip, kind: &'a str) -> impl Iterator<Item = (usize, Value)> + 'a {
    (1..).map(move |n| (n, format!("{kind}_{n}.json"))).map_while(|(n, name)| json(zip, &name).map(|v| (n, v)))
}

impl Yomitan {
    pub fn open(it: &Imported, dir: &Path) -> Result<Self> {
        let file = File::open(dir.join(it.file("zip").ok_or("The bundle is missing its .zip file")?)).map_err(|e| e.to_string())?;
        let zip: Zip = Arc::new(Mutex::new(ZipArchive::new(BufReader::new(file)).map_err(|e| e.to_string())?));
        let about = json(&zip, "index.json").ok_or("Not a Yomitan dictionary")?;
        let version = about["format"].as_u64().or(about["version"].as_u64()).unwrap_or(0);
        if version != 3 {
            return Err(format!("Unsupported Yomitan dictionary format: {version}"));
        }
        // To go through all of it takes seconds, so that is done once.
        let kept = dir.join("words.txt");
        let index = match std::fs::read_to_string(&kept) {
            Ok(index) => index,
            Err(_) => {
                let mut lines = Vec::new();
                for (n, bank) in banks(&zip, "term_bank") {
                    for (i, term) in bank.as_array().into_iter().flatten().enumerate() {
                        let words = [&term[0], &term[1]].map(|w| w.as_str().unwrap_or_default());
                        lines.extend(words.iter().enumerate().filter(|(k, w)| !w.is_empty() && !w.contains(['\t', '\n']) && (*k == 0 || **w != words[0])).map(|(_, w)| format!("{w}\t{n}\t{i}")));
                    }
                }
                lines.sort_unstable();
                let index = lines.join("\n");
                std::fs::write(&kept, &index).map_err(|e| e.to_string())?;
                index
            }
        };
        let tags = banks(&zip, "tag_bank").flat_map(|b| b.1.as_array().cloned().unwrap_or_default()).filter_map(|t| Some((t[0].as_str()?.to_owned(), t[3].as_str()?.to_owned()))).collect();
        let mut meta: BTreeMap<String, Vec<(String, Value)>> = BTreeMap::new();
        for mut one in banks(&zip, "term_meta_bank").flat_map(|b| b.1.as_array().cloned().unwrap_or_default()) {
            if let (Some(word), Some(mode)) = (one[0].as_str().map(str::to_owned), one[1].as_str().map(str::to_owned)) {
                meta.entry(word).or_default().push((mode, one[2].take()));
            }
        }
        if index.is_empty() && meta.is_empty() {
            return Err("The dictionary has no words".into());
        }
        Ok(Self { name: about["title"].as_str().map_or_else(|| it.name.clone(), str::to_owned), zip, index, tags, meta })
    }

    /// Where a word is: its banks, and which it is there.
    fn find(&self, word: &str) -> Vec<(usize, usize)> {
        let key = format!("{word}\t");
        let (all, mut low, mut high) = (self.index.as_bytes(), 0, self.index.len());
        // The start of the line that a place is in.
        let line = |at: usize| all[..at].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        while low < high {
            let from = line((low + high) / 2);
            let end = self.index[from..].find('\n').map_or(all.len(), |i| from + i);
            if &self.index[from..end] < key.as_str() { low = (end + 1).min(all.len()) } else { high = from }
        }
        self.index[low..].lines().map_while(|l| l.strip_prefix(&key)).filter_map(|l| {
            let (bank, i) = l.split_once('\t')?;
            Some((bank.parse().ok()?, i.parse().ok()?))
        }).collect()
    }

    fn heading(&self, term: &Value) -> String {
        let (word, reading) = (term[0].as_str().unwrap_or_default(), term[1].as_str().unwrap_or_default());
        let shown = if reading.is_empty() || reading == word { escape(word) } else { format!("<ruby>{}<rt>{}</rt></ruby>", escape(word), escape(reading)) };
        let mut names: Vec<&str> = Vec::new();
        for name in [&term[2], &term[7]].iter().filter_map(|t| t.as_str()).flat_map(str::split_whitespace) {
            if !names.contains(&name) {
                names.push(name);
            }
        }
        let tag = |n: &&str| format!("<span title=\"{}\" style='border:1px solid;border-radius:.25em;padding:0 .3em;margin-inline-end:.3em;font-size:.75em;opacity:.75'>{}</span>", escape(self.tags.get(*n).map_or("", |t| t)), escape(n));
        let mut out = format!("<h1>{shown}</h1>");
        if !names.is_empty() {
            out += &format!("<p class='mt-2'>{}</p>", names.iter().map(tag).collect::<String>());
        }
        let mut said = Vec::new();
        for (mode, value) in self.meta.get(word).into_iter().flatten() {
            if value["reading"].as_str().is_some_and(|r| !reading.is_empty() && r != reading) {
                continue;
            }
            let plain = |v: &Value| v["displayValue"].as_str().map(str::to_owned).or(v["value"].as_f64().map(|n| n.to_string())).or(v.as_str().map(str::to_owned)).or(v.as_f64().map(|n| n.to_string()));
            match mode.as_str() {
                "freq" => said.extend(plain(value).or_else(|| plain(&value["frequency"]))),
                "pitch" => said.extend(value["pitches"].as_array().into_iter().flatten().filter_map(|p| Some(format!("[{}]", p["position"].as_u64()?)))),
                "ipa" => said.extend(value["transcriptions"].as_array().into_iter().flatten().filter_map(|p| p["ipa"].as_str().map(str::to_owned))),
                _ => {}
            }
        }
        if !said.is_empty() {
            out += &format!("<p class='text-sm faint'>{}</p>", escape(&said.join(" · ")));
        }
        out
    }
}

const TAGS: [&str; 18] = ["p", "span", "div", "ruby", "rt", "rp", "table", "thead", "tbody", "tfoot", "tr", "td", "th", "ol", "ul", "li", "details", "summary"];
const STYLES: [(&str, &str); 5] = [("fontStyle", "font-style"), ("fontWeight", "font-weight"), ("textDecorationLine", "text-decoration"), ("verticalAlign", "vertical-align"), ("textAlign", "text-align")];

/// Yomitan's own way to write what a page has, as a page. What it doesn't know is left out.
fn html(value: &Value, word: &str, out: &mut String) {
    if let Some(text) = value.as_str() {
        *out += &escape(text).replace('\n', "<br>");
        return;
    }
    if let Some(all) = value.as_array() {
        return all.iter().for_each(|v| html(v, word, out));
    }
    let (kind, tag) = (value["type"].as_str().unwrap_or_default(), value["tag"].as_str().unwrap_or_default());
    match (kind, tag) {
        ("text", _) => html(&value["text"], word, out),
        ("structured-content", _) => html(&value["content"], word, out),
        ("image", _) | (_, "img") => {
            let Some(path) = value["path"].as_str().filter(|p| !p.starts_with('/') && !p.contains(':') && !p.split('/').any(|s| s == "..")) else { return };
            let unit = if value["sizeUnits"] == "em" { "em" } else { "px" };
            let size: String = ["width", "height"].iter().filter_map(|k| Some(format!("{k}:{}{unit};", value[*k].as_f64()?))).collect();
            *out += &format!("<img src=\"{}\" alt=\"{}\" style=\"{size}\">", escape(path), escape(value["alt"].as_str().unwrap_or_default()));
        }
        (_, "br") => *out += "<br>",
        (_, "a") => {
            let href = value["href"].as_str().unwrap_or_default();
            let to = match href.strip_prefix('?') {
                Some(query) => {
                    let asked = url::form_urlencoded::parse(query.as_bytes()).find(|q| q.0 == "query" || q.0 == "term").map(|q| q.1.into_owned());
                    format!("entry://{}", crate::web::encoded(&asked.filter(|a| !a.trim().is_empty()).unwrap_or_else(|| word.to_owned())))
                }
                None if href.starts_with("http://") || href.starts_with("https://") => href.to_owned(),
                None => String::new(),
            };
            *out += &format!("<a href=\"{}\">", escape(&to));
            html(&value["content"], word, out);
            *out += "</a>";
        }
        (_, tag) if TAGS.contains(&tag) => {
            let style: String = STYLES.iter().filter_map(|(from, to)| Some(format!("{to}:{};", value["style"][*from].as_str().filter(|v| v.bytes().all(|b| b.is_ascii_alphabetic() || b == b'-'))?))).collect();
            let spans: String = ["colSpan", "rowSpan"].iter().filter_map(|k| Some(format!(" {}=\"{}\"", k.to_lowercase(), value[*k].as_u64()?))).collect();
            // There is nothing to unfold on a picture of a page.
            let open = if tag == "details" { " open" } else { "" };
            *out += &format!("<{tag}{spans}{open} style=\"{style}\">");
            html(&value["content"], word, out);
            *out += &format!("</{tag}>");
        }
        _ => {}
    }
}

const I: &str = "いうきくぎぐしすちつにぬびぶみむりる";
const A: &str = "わうかくがぐさすたつなぬばぶまむらる";
const E: &str = "えうけくげぐせすてつねぬべぶめむれる";

/// With its last sign that of the dictionary's form.
fn last_as(stem: &str, row: &str) -> Option<String> {
    let last = stem.chars().next_back()?;
    let signs: Vec<char> = row.chars().collect();
    let to = signs.chunks(2).find(|p| p[0] == last)?[1];
    Some(format!("{}{to}", &stem[..stem.len() - last.len_utf8()]))
}

fn of_stem(stem: &str, row: &str, out: &mut Vec<(String, &'static str)>) {
    if stem.is_empty() {
        return;
    }
    out.push((format!("{stem}る"), "v1"));
    out.extend(last_as(stem, row).map(|t| (t, "v5")));
    out.extend(stem.strip_suffix('し').map(|s| (format!("{s}する"), "vs")));
    match stem {
        "き" => out.push(("くる".into(), "vk")),
        "来" => out.push(("来る".into(), "vk")),
        _ => {}
    }
}

/// What a form may come from, a step back, and which kind of word that would be.
fn back(term: &str) -> Vec<(String, &'static str)> {
    let mut out = Vec::new();
    let without = |end: &str| term.strip_suffix(end).filter(|s| !s.is_empty());
    for end in ["ませんでした", "ません", "ました", "ます", "ましょう"] {
        without(end).into_iter().for_each(|s| of_stem(s, I, &mut out));
    }
    for end in ["なかった", "ない"] {
        without(end).into_iter().for_each(|s| of_stem(s, A, &mut out));
    }
    for (ends, to) in [(["った", "って"], "うつる"), (["んだ", "んで"], "むぶぬ"), (["いた", "いて"], "く"), (["いだ", "いで"], "ぐ"), (["した", "して"], "す")] {
        for stem in ends.iter().filter_map(|e| without(e)) {
            out.extend(to.chars().map(|c| (format!("{stem}{c}"), "v5")));
        }
    }
    out.extend(["た", "て", "られる"].iter().filter_map(|e| without(e)).map(|s| (format!("{s}る"), "v1")));
    out.extend(without("れる").and_then(|s| last_as(s, A)).map(|t| (t, "v5")));
    out.extend(without("る").and_then(|s| last_as(s, E)).map(|t| (t, "v5")));
    out.extend(["くなかった", "くない", "かった", "くて"].iter().filter_map(|e| without(e)).map(|s| (format!("{s}い"), "adj-i")));
    out
}

/// A word and what it may be a form of, the nearest first.
fn forms(word: &str) -> Vec<(String, &'static str)> {
    let mut out = vec![(word.to_owned(), "")];
    let (mut at, mut ends) = (0, vec![1]);
    while at < out.len() && out.len() < 64 && ends.len() <= 3 {
        for one in back(&out[at].0.clone()) {
            if !out.contains(&one) && out.len() < 64 {
                out.push(one);
            }
        }
        at += 1;
        if at == *ends.last().expect("one at least") {
            ends.push(out.len());
        }
    }
    out
}

impl Dictionary for Yomitan {
    fn look_up(&self, word: &str, _: &str) -> Result<Option<Entry>> {
        let (mut found, mut seen) = (Vec::new(), HashSet::new());
        let mut open: BTreeMap<usize, Value> = BTreeMap::new();
        for (rank, (form, rule)) in forms(word).into_iter().enumerate() {
            for (bank, i) in self.find(&form) {
                let all = open.entry(bank).or_insert_with(|| json(&self.zip, &format!("term_bank_{bank}.json")).unwrap_or_default());
                let term = &all[i];
                let fits = rule.is_empty() || term[3].as_str().is_some_and(|r| r.split_whitespace().any(|r| r == rule));
                if fits && seen.insert((bank, i)) {
                    found.push((rank, std::cmp::Reverse(term[4].as_f64().unwrap_or(0.) as i64), bank, i));
                }
            }
        }
        found.sort_unstable();
        let mut page = String::new();
        let mut before = None;
        for (.., bank, i) in found.into_iter().take(32) {
            let term = &open[&bank][i];
            let head = (term[0].clone(), term[1].clone());
            // What is said of one word stands under it once.
            if before.as_ref() != Some(&head) {
                page += &self.heading(term);
            }
            let word = term[0].as_str().unwrap_or_default();
            let all: Vec<String> = term[5].as_array().into_iter().flatten().map(|g| {
                let mut out = String::new();
                // What a form comes from is told by its word.
                html(g.as_array().filter(|g| g.len() == 2 && g[1].is_array()).map_or(g, |g| &g[0]), word, &mut out);
                out
            }).filter(|t| !t.is_empty()).collect();
            page += &match &all[..] {
                [one] => format!("<div class='mt-2'>{one}</div>"),
                all => format!("<ol class='mt-2'>{}</ol>", all.iter().map(|t| format!("<li>{t}</li>")).collect::<String>()),
            };
            before = Some(head);
        }
        // Some only tell how a word is said, or how often it is met.
        if page.is_empty() && self.meta.contains_key(word) {
            page = self.heading(&serde_json::json!([word, "", "", "", 0, [], 0, ""]));
        }
        let zip = self.zip.clone();
        Ok((!page.is_empty()).then(|| Entry { html: page, source: self.name.clone(), files: Arc::new(move |name| read(&zip, name)) }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_form_leads_to_its_word() {
        let dir = std::env::temp_dir().join(format!("readest-yomitan-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut zip = zip::ZipWriter::new(File::create(dir.join("a.zip")).unwrap());
        for (name, text) in [
            ("index.json", r#"{"title":"Small","format":3,"revision":"1"}"#),
            ("term_bank_1.json", r#"[["食べる","たべる","v1","v1",5,["to eat",{"type":"structured-content","content":{"tag":"span","style":{"fontWeight":"bold"},"content":["<x>",{"tag":"a","href":"?query=飲む","content":"drink"}]}}],1,"P"],["行く","いく","v5","v5",1,["to go"],2,""],["食","しょく","n","",0,["meal"],3,""]]"#),
            ("tag_bank_1.json", r#"[["P","popular",0,"often used",0]]"#),
            ("term_meta_bank_1.json", r#"[["食べる","freq",{"reading":"たべる","frequency":{"value":120,"displayValue":"120㋕"}}],["食べる","pitch",{"reading":"たべる","pitches":[{"position":2}]}]]"#),
        ] {
            zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(text.as_bytes()).unwrap();
        }
        zip.finish().unwrap();
        let it = Yomitan::open(&Imported { files: [("zip".to_owned(), "a.zip".into())].into(), ..Imported::default() }, &dir).unwrap();
        let html = |w: &str| it.look_up(w, "ja").unwrap().map(|e| e.html).unwrap_or_default();
        let eat = html("食べませんでした");
        assert!(eat.starts_with("<h1><ruby>食べる<rt>たべる</rt></ruby></h1>") && eat.contains("120㋕ · [2]") && eat.contains("often used"), "{eat}");
        assert!(eat.contains("<li>to eat</li><li><span style=\"font-weight:bold;\">&lt;x&gt;<a href=\"entry://"), "{eat}");
        assert!(html("行かなかった").contains("to go") && html("たべる").contains("to eat") && html("食").contains("meal"));
        assert_eq!(html("走る"), "");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
