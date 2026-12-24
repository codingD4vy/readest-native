//! DICT: `.index` has a line for each word, with where its text is in `.dict`, in base 64.

use super::{Dictionary, Entry, Imported, body::Body, no_files};
use crate::{Result, sheet::escape};
use std::{collections::HashMap, fs, path::Path};

pub struct Dict {
    pub name: String,
    words: HashMap<String, Vec<(String, usize, usize)>>,
    body: Body,
}

fn number(text: &str) -> Option<usize> {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    text.trim().bytes().try_fold(0, |all, b| Some(all << 6 | DIGITS.iter().position(|&d| d == b)?))
}

impl Dict {
    pub fn open(it: &Imported, dir: &Path) -> Result<Self> {
        let path = |what: &str| it.file(what).map(|n| dir.join(n)).ok_or("DICT bundle is missing required files");
        let index = fs::read(path("index")?).map_err(|e| e.to_string())?;
        let mut words: HashMap<String, Vec<_>> = HashMap::new();
        for line in String::from_utf8_lossy(&index).lines() {
            let mut parts = line.split('\t');
            if let (Some(word), Some(at), Some(size)) = (parts.next(), parts.next().and_then(number), parts.next().and_then(number)) {
                words.entry(word.to_lowercase()).or_default().push((word.to_owned(), at, size));
            }
        }
        let mut it = Self { name: it.name.clone(), words, body: Body::open(&path("dict")?)? };
        let named = ["00databaseshort", "00-database-short"].iter().find_map(|k| it.words.get(*k)).and_then(|w| it.body.read(w[0].1, w[0].2).ok());
        if let Some(name) = named.and_then(|n| String::from_utf8_lossy(&n).lines().rfind(|l| !l.trim().is_empty()).map(|l| l.trim().to_owned())) {
            it.name = name;
        }
        Ok(it)
    }
}

impl Dictionary for Dict {
    fn look_up(&self, word: &str, _: &str) -> Result<Option<Entry>> {
        let Some(all) = self.words.get(&word.to_lowercase()) else { return Ok(None) };
        let mut html = String::new();
        for (word, at, size) in all {
            let text = self.body.read(*at, *size)?;
            let tag = if html.is_empty() { "h1" } else { "h2" };
            html += &format!("<{tag}>{}</{tag}><pre class='mt-2 text-sm'>{}</pre>", escape(word), escape(&String::from_utf8_lossy(&text)));
        }
        Ok(Some(Entry { html, source: self.name.clone(), files: no_files() }))
    }
}
