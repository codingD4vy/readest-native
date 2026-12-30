//! StarDict: `.ifo` says what it is, `.idx` has the words in order, `.dict` the texts, `.syn` other words for them.

use super::{Dictionary, Entry, Imported, body::{Body, map}, no_files};
use crate::{Result, sheet::escape};
use memmap2::Mmap;
use std::{collections::HashMap, fs, path::Path, sync::OnceLock};

pub struct StarDict {
    pub name: String,
    kind: char,
    words: Words,
    synonyms: Option<Words>,
    body: Body,
}

/// Words in order, each with some bytes after it.
struct Words {
    file: Mmap,
    /// Bytes after a word.
    more: usize,
    starts: OnceLock<Vec<u32>>,
}

impl Words {
    fn starts(&self) -> &[u32] {
        self.starts.get_or_init(|| {
            let (mut out, mut at) = (Vec::new(), 0);
            while at < self.file.len() {
                out.push(at as u32);
                let Some(end) = self.file[at..].iter().position(|&b| b == 0) else { break };
                at += end + 1 + self.more;
            }
            out
        })
    }

    fn at(&self, i: usize) -> Option<(&str, &[u8])> {
        let from = *self.starts().get(i)? as usize;
        let end = from + self.file[from..].iter().position(|&b| b == 0)?;
        Some((std::str::from_utf8(&self.file[from..end]).unwrap_or_default(), self.file.get(end + 1..end + 1 + self.more)?))
    }

    fn start(&self, asked: &str, key: fn(&str) -> String) -> usize {
        let (mut low, mut high) = (0, self.starts().len());
        while low < high {
            let middle = (low + high) / 2;
            if self.at(middle).is_some_and(|w| key(w.0).as_str() < asked) { low = middle + 1 } else { high = middle }
        }
        low
    }

    /// StarDict folds only ASCII before comparing UTF-8. Some writers fold all letters instead.
    fn find(&self, word: &str) -> Vec<(&str, &[u8])> {
        let mut out = Vec::new();
        for key in [str::to_ascii_lowercase as fn(&str) -> String, str::to_lowercase] {
            let asked = key(word);
            let first = self.start(&asked, key);
            out.extend((first..self.starts().len()).map_while(|i| self.at(i).filter(|w| key(w.0) == asked)));
        }
        // look_up deduplicates the two searches by article offset and length.
        out.sort_by_key(|w| w.0 != word);
        out
    }
}

fn number(bytes: &[u8]) -> usize {
    bytes.iter().fold(0, |all, &b| all << 8 | usize::from(b))
}

impl StarDict {
    pub fn open(it: &Imported, dir: &Path) -> Result<Self> {
        let path = |what: &str| it.file(what).map(|n| dir.join(n)).ok_or("StarDict bundle is missing required files");
        let about = fs::read(path("ifo")?).map_err(|e| e.to_string())?;
        let about = String::from_utf8_lossy(&about);
        let about: HashMap<&str, &str> = about.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.trim(), v.trim())).collect();
        if about.get("idxoffsetbits").is_some_and(|b| *b != "32") {
            return Err("StarDict idxoffsetbits not supported (only 32)".into());
        }
        // As Readest: one kind of text for all, and no other than these.
        let kind = about.get("sametypesequence").and_then(|s| s.chars().next().filter(|c| s.len() == 1 && "mhxt".contains(*c))).ok_or("StarDict format outside v1 support")?;
        let words = |what: &str, more| Ok::<_, String>(Words { file: map(&path(what)?)?, more, starts: OnceLock::new() });
        Ok(Self {
            name: about.get("bookname").unwrap_or(&"").to_string(), kind, words: words("idx", 8)?,
            synonyms: it.file("syn").map(|_| words("syn", 4)).transpose()?, body: Body::open(&path("dict")?)?,
        })
    }
}

impl Dictionary for StarDict {
    fn nearby(&self, word: &str, span: usize) -> Vec<String> {
        let at = self.words.start(&word.to_ascii_lowercase(), str::to_ascii_lowercase);
        (at.saturating_sub(span)..(at + span).min(self.words.starts().len())).filter_map(|i| Some(self.words.at(i)?.0.to_owned())).collect()
    }

    fn look_up(&self, word: &str, _: &str) -> Result<Option<Entry>> {
        let mut found = self.words.find(word);
        if found.is_empty() && let Some(synonyms) = &self.synonyms {
            found = synonyms.find(word).into_iter().filter_map(|w| self.words.at(number(w.1))).collect();
        }
        let (mut html, mut shown) = (String::new(), Vec::new());
        for (word, place) in found {
            // Two words may have one text.
            if shown.contains(&place) {
                continue;
            }
            shown.push(place);
            let text = self.body.read(number(&place[..4]), number(&place[4..]))?;
            if text.is_empty() {
                continue;
            }
            let text = String::from_utf8_lossy(&text);
            let tag = if html.is_empty() { "h1" } else { "h2" };
            html += &format!("<{tag}>{}</{tag}>", escape(word));
            html += &match self.kind {
                'h' | 'x' => format!("<div class='mt-2 text-sm'>{text}</div>"),
                't' => format!("<em class='mt-2 block text-sm faint'>{}</em>", escape(&text)),
                _ => format!("<pre class='mt-2 text-sm'>{}</pre>", escape(&text)),
            };
        }
        Ok((!html.is_empty()).then(|| Entry { html, source: self.name.clone(), files: no_files() }))
    }
}

#[test]
fn every_entry_of_a_word_is_shown() {
    let dir = std::env::temp_dir().join(format!("readest-stardict-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let texts = ["to make bright", "of Poland", "a shine", "calx"];
    let place = |i: usize| [texts[..i].iter().map(|t| t.len() as u32).sum::<u32>().to_be_bytes(), (texts[i].len() as u32).to_be_bytes()].concat();
    let line = |word: &str, more: Vec<u8>| [word.as_bytes(), &[0], &more].concat();
    // "lime" stands for the fourth, which has another name.
    fs::write(dir.join("w.idx"), [line("chalk", place(3)), line("Polish", place(1)), line("polish", place(0)), line("polish", place(2)), line("polish", place(0)),
        line("Éclat", place(2)), line("à", place(0)), line("éclat", place(1))].concat()).unwrap();
    fs::write(dir.join("w.syn"), line("lime", 0u32.to_be_bytes().to_vec())).unwrap();
    fs::write(dir.join("w.dict"), texts.concat()).unwrap();
    fs::write(dir.join("w.ifo"), "StarDict's dict ifo file\nversion=2.4.2\nbookname=W\nsametypesequence=m\n").unwrap();
    let files = ["ifo", "idx", "dict", "syn"].map(|e| dir.join(format!("w.{e}")));
    let (made, left) = super::import(&files, &dir.join("own")).unwrap();
    assert!(left.is_empty() && made.len() == 1, "{left:?}");
    let it = super::open(&made[0].id, &made, &dir.join("own")).unwrap();
    let texts = |word: &str| it.look_up(word, "en").unwrap().map(|e| e.html.split("<pre").skip(1).map(|p| p.split(['>', '<']).nth(1).unwrap().to_owned()).collect::<Vec<_>>()).unwrap_or_default();
    assert_eq!(texts("polish"), ["to make bright", "a shine", "of Poland"]);
    assert_eq!(texts("Éclat"), ["a shine", "of Poland"]);
    assert_eq!(texts("à"), ["to make bright"]);
    assert_eq!((texts("Polish")[0].as_str(), texts("lime"), texts("none").len()), ("of Poland", vec!["calx".to_owned()], 0));
    fs::remove_dir_all(dir).unwrap();
}
