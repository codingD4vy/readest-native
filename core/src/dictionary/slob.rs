//! Slob, Aard 2's: keys in their order, each with where its text is among compressed parts. As Readest's slobReader.ts.

use super::{Dictionary, Entry, Imported, no_files};
use crate::{Result, sheet::escape};
use flate2::read::ZlibDecoder;
use std::{fs::File, io::{Read, Seek, SeekFrom}, path::Path, sync::Mutex};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

pub struct Slob {
    pub name: String,
    file: Mutex<File>,
    kinds: Vec<String>,
    /// Where each key is, and each part.
    keys: Vec<u64>,
    parts: Vec<u64>,
}

struct Key {
    text: String,
    part: usize,
    item: usize,
}

// Approximate the base-letter order of slob.py's ICU index. This is only for
// positioning the search. "cafe" and "café" still have different definitions.
fn order(word: &str) -> String {
    word.nfd().filter(|&c| !is_combining_mark(c) && c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn read(file: &mut File, at: u64, size: usize) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    file.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
    file.take(size as u64).read_to_end(&mut out).map_err(|e| e.to_string())?;
    Ok(out)
}

fn number(b: &[u8]) -> u64 {
    b.iter().fold(0, |n, b| n << 8 | u64::from(*b))
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).trim_end_matches('\0').to_owned()
}

/// Goes along bytes; what is past their end is nothing.
struct Along<'a>(&'a [u8]);

impl<'a> Along<'a> {
    fn take(&mut self, n: usize) -> &'a [u8] {
        let (some, rest) = self.0.split_at(n.min(self.0.len()));
        self.0 = rest;
        some
    }
    fn number(&mut self, n: usize) -> usize {
        number(self.take(n)) as usize
    }
    fn text(&mut self, n: usize) -> String {
        let long = self.number(n);
        text(self.take(long))
    }
}

/// A count and as many places, which begin after them.
fn places(file: &mut File, at: u64) -> Result<Vec<u64>> {
    let count = number(&read(file, at, 4)?) as usize;
    let all = read(file, at + 4, count * 8)?;
    if all.len() < count * 8 {
        return Err("The Slob file isn't whole".into());
    }
    let from = at + 4 + count as u64 * 8;
    Ok(all.as_chunks::<8>().0.iter().map(|b| from + u64::from_be_bytes(*b)).collect())
}

impl Slob {
    pub fn open(it: &Imported, dir: &Path) -> Result<Self> {
        let mut file = File::open(dir.join(it.file("slob").ok_or("Slob bundle is missing the .slob file")?)).map_err(|e| e.to_string())?;
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        let head = read(&mut file, 0, 64 << 10)?;
        let mut h = Along(&head);
        if h.take(8) != b"!-1SLOB\x1f" {
            return Err("Not a Slob file (bad magic)".into());
        }
        h.take(16);
        let (encoding, compression) = (h.text(1), h.text(1));
        if !encoding.eq_ignore_ascii_case("utf-8") {
            return Err(format!("Unsupported Slob encoding: {encoding}"));
        }
        if compression != "zlib" {
            return Err(format!("Unsupported Slob compression \"{compression}\""));
        }
        let tags: Vec<_> = (0..h.number(1)).map(|_| (h.text(1), h.text(1))).collect();
        let kinds = (0..h.number(1)).map(|_| h.text(2)).collect();
        h.take(4);
        let (store, whole) = (h.number(8) as u64, h.number(8) as u64);
        if whole != size {
            return Err("The Slob file isn't whole".into());
        }
        let at = (head.len() - h.0.len()) as u64;
        let name = tags.into_iter().find(|t| t.0 == "label").map(|t| t.1).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| it.name.clone());
        Ok(Self { name, kinds, keys: places(&mut file, at)?, parts: places(&mut file, store)?, file: Mutex::new(file) })
    }

    fn key(&self, file: &mut File, i: usize) -> Result<Key> {
        let mut bytes = read(file, self.keys[i], 4096)?;
        let long = number(bytes.get(..2).unwrap_or_default()) as usize;
        if long + 8 > bytes.len() {
            bytes = read(file, self.keys[i], long + 8)?;
        }
        let mut b = Along(&bytes);
        Ok(Key { text: b.text(2), part: b.number(4), item: b.number(2) })
    }

    fn start(&self, file: &mut File, asked: &str) -> Result<usize> {
        let (mut low, mut high) = (0, self.keys.len());
        while low < high {
            let middle = (low + high) / 2;
            let key = self.key(file, middle)?;
            if order(&key.text).as_str() < asked { low = middle + 1 } else { high = middle }
        }
        Ok(low)
    }

    fn find(&self, file: &mut File, word: &str) -> Result<Vec<Key>> {
        let (asked, lower) = (order(word), word.to_lowercase());
        let low = self.start(file, &asked)?;
        // Some files use a different locale. Keep looking a few entries either side.
        let mut keys = Vec::new();
        for i in low.saturating_sub(8)..self.keys.len() {
            let key = self.key(file, i)?;
            if i > low + 8 && order(&key.text) != asked {
                break;
            }
            if key.text.to_lowercase() == lower {
                keys.push(key);
            }
        }
        keys.sort_by_key(|k| k.text != word);
        let mut seen = std::collections::HashSet::new();
        keys.retain(|k| seen.insert((k.part, k.item)));
        Ok(keys)
    }

    fn body(&self, file: &mut File, key: &Key) -> Result<(String, Vec<u8>)> {
        let broken = || "The Slob file is broken".to_owned();
        let at = *self.parts.get(key.part).ok_or_else(broken)?;
        let count = number(&read(file, at, 4)?) as usize;
        let head = read(file, at + 4, count + 4)?;
        let mut h = Along(&head);
        let kinds = h.take(count);
        let long = h.number(4);
        let mut raw = Vec::new();
        ZlibDecoder::new(&read(file, at + 8 + count as u64, long)?[..]).read_to_end(&mut raw).map_err(|e| e.to_string())?;
        let from = number(raw.get(key.item * 4..key.item * 4 + 4).ok_or_else(broken)?) as usize + count * 4;
        let size = number(raw.get(from..from + 4).ok_or_else(broken)?) as usize;
        let body = raw.get(from + 4..from + 4 + size).ok_or_else(broken)?.to_vec();
        let kind = kinds.get(key.item).and_then(|k| self.kinds.get(*k as usize)).cloned().unwrap_or_default();
        Ok((kind, body))
    }
}

impl Dictionary for Slob {
    fn nearby(&self, word: &str, span: usize) -> Vec<String> {
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
        let Ok(at) = self.start(&mut file, &order(word)) else { return Vec::new() };
        (at.saturating_sub(span)..(at + span).min(self.keys.len())).filter_map(|i| self.key(&mut file, i).ok().map(|k| k.text))
            .filter(|k| !k.starts_with("~/")).collect()
    }

    fn look_up(&self, word: &str, _: &str) -> Result<Option<Entry>> {
        // These are its own files.
        if word.starts_with("~/") {
            return Ok(None);
        }
        let mut file = self.file.lock().unwrap_or_else(|e| e.into_inner());
        let mut html = String::new();
        for key in self.find(&mut file, word)? {
            let (kind, body) = self.body(&mut file, &key)?;
            let (kind, body) = (kind.split(';').next().unwrap_or_default().trim().to_lowercase(), String::from_utf8_lossy(&body));
            let tag = if html.is_empty() { "h1" } else { "h2" };
            html += &format!("<{tag}>{}</{tag}>", escape(&key.text));
            html += &match kind.as_str() {
                "text/html" => format!("<div class='mt-2 text-sm'>{body}</div>"),
                "text/plain" | "" => format!("<pre class='mt-2 text-sm'>{}</pre>", escape(&body)),
                _ => return Err(format!("Slob content type \"{kind}\" is not supported")),
            };
        }
        Ok((!html.is_empty()).then(|| Entry { html, source: self.name.clone(), files: no_files() }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_word_is_found() {
        let tiny = |t: &str| [&[t.len() as u8][..], t.as_bytes()].concat();
        let list = |items: Vec<Vec<u8>>| {
            let (mut at, mut out) = (0u64, (items.len() as u32).to_be_bytes().to_vec());
            for i in &items {
                out.extend(at.to_be_bytes());
                at += i.len() as u64;
            }
            [out, items.concat()].concat()
        };
        let key = |k: &str, item: u16| [&(k.len() as u16).to_be_bytes()[..], k.as_bytes(), &0u32.to_be_bytes(), &item.to_be_bytes(), &[0]].concat();
        let mut raw = [0u32.to_be_bytes(), 9u32.to_be_bytes()].concat();
        for text in ["<b>1", "one <2"].map(str::as_bytes) {
            raw.extend((text.len() as u32).to_be_bytes());
            raw.extend(text);
        }
        // The first is four letters long, after four bytes that say so.
        raw[4..8].copy_from_slice(&8u32.to_be_bytes());
        let mut zip = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        zip.write_all(&raw).unwrap();
        let zip = zip.finish().unwrap();
        let part = [&2u32.to_be_bytes()[..], &[0, 1], &(zip.len() as u32).to_be_bytes(), &zip].concat();
        let mut keys = vec![key("Apple", 0), key("café", 1), key("Café", 0), key("Café", 0)];
        keys.extend((0..24).map(|i| key(&format!("handball{i:02}"), 0)));
        keys.extend([key("hand over", 1), key("handsome", 0), key("pear", 1)]);
        let (keys, store) = (list(keys), list(vec![part]));
        let kinds = ["text/html;charset=utf-8", "text/plain"].map(|k| [&(k.len() as u16).to_be_bytes()[..], k.as_bytes()].concat()).concat();
        let head = [&b"!-1SLOB\x1f"[..], &[0; 16], &tiny("utf-8"), &tiny("zlib"), &[1], &tiny("label"), &tiny("Fruit\0\0"), &[2], &kinds, &2u32.to_be_bytes()].concat();
        let from = (head.len() + 16 + keys.len()) as u64;
        let all = [&head[..], &from.to_be_bytes(), &(from + store.len() as u64).to_be_bytes(), &keys, &store].concat();
        let dir = std::env::temp_dir().join(format!("readest-slob-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.slob"), all).unwrap();
        let slob = Slob::open(&Imported { files: [("slob".to_owned(), "a.slob".into())].into(), ..Imported::default() }, &dir).unwrap();
        let html = |w: &str| slob.look_up(w, "").unwrap().map(|e| e.html);
        assert_eq!(slob.name, "Fruit");
        assert_eq!(html("apple").unwrap(), "<h1>Apple</h1><div class='mt-2 text-sm'><b>1</div>");
        assert_eq!(html("PEAR").unwrap(), "<h1>pear</h1><pre class='mt-2 text-sm'>one &lt;2</pre>");
        assert_eq!(html("plum"), None);
        assert_eq!(html("cafe"), None);
        assert_eq!(html("Café").unwrap(), "<h1>Café</h1><div class='mt-2 text-sm'><b>1</div><h2>café</h2><pre class='mt-2 text-sm'>one &lt;2</pre>");
        assert!(html("hand over").unwrap().contains("one &lt;2"));
        std::fs::remove_dir_all(dir).unwrap();
    }
}
