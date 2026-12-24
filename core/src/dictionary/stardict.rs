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

    /// Whichever way its letters are written; the same way is better.
    fn find(&self, word: &str) -> Option<(usize, &[u8])> {
        let key = |s: &str| s.to_lowercase();
        let (asked, all) = (key(word), self.starts().len());
        let first = {
            let (mut low, mut high) = (0, all);
            while low < high {
                let middle = (low + high) / 2;
                if self.at(middle).is_some_and(|w| key(w.0) < asked) { low = middle + 1 } else { high = middle }
            }
            low
        };
        let alike = || (first..all).map_while(|i| self.at(i).filter(|w| key(w.0) == asked).map(|w| (i, w)));
        alike().find(|(_, w)| w.0 == word).or_else(|| alike().next()).map(|(i, w)| (i, w.1))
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
    fn look_up(&self, word: &str, _: &str) -> Result<Option<Entry>> {
        let synonym = || self.words.at(number(self.synonyms.as_ref()?.find(word)?.1)).map(|w| (w.0, w.1));
        let own = self.words.find(word).and_then(|(i, _)| self.words.at(i));
        let Some((word, place)) = own.or_else(synonym) else { return Ok(None) };
        let text = self.body.read(number(&place[..4]), number(&place[4..]))?;
        if text.is_empty() {
            return Ok(None);
        }
        let text = String::from_utf8_lossy(&text);
        let text = match self.kind {
            'h' | 'x' => format!("<div class='mt-2 text-sm'>{text}</div>"),
            't' => format!("<em class='mt-2 block text-sm faint'>{}</em>", escape(&text)),
            _ => format!("<pre class='mt-2 text-sm'>{}</pre>", escape(&text)),
        };
        Ok(Some(Entry { html: format!("<h1>{}</h1>{text}", escape(word)), source: self.name.clone(), files: no_files() }))
    }
}
