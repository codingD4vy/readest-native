//! MDict: `.mdx` has the texts, `.mdd` the pictures and style sheets that go with them. Both are
//! blocks of words and blocks of what they are for, each compressed on its own.

use super::{Dictionary, Entry, Imported, body::map};
use crate::{Result, sheet::escape};
use encoding_rs::{Encoding, UTF_8, UTF_16LE};
use flate2::read::ZlibDecoder;
use memmap2::Mmap;
use ripemd::{Digest, Ripemd128};
use std::{collections::HashMap, fs, io::Read, path::{Path, PathBuf}, sync::Arc};

const DAMAGED: &str = "This MDict file is damaged";

/// Reads numbers one after the other.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (one, rest) = self.0.split_at_checked(n).ok_or(DAMAGED)?;
        self.0 = rest;
        Ok(one)
    }

    /// The first byte is the largest.
    fn number(&mut self, n: usize) -> Result<usize> {
        Ok(self.take(n)?.iter().fold(0, |all, &b| all << 8 | usize::from(b)))
    }
}

struct Texts {
    file: Mmap,
    encoding: &'static Encoding,
    attributes: HashMap<String, String>,
    /// The words one after the other, and of each where it ends there and where its text begins. In order.
    letters: String,
    words: Vec<(u32, u32, u64)>,
    /// Of each block: where it is in the file, its size there, and where its texts begin and end.
    blocks: Vec<(usize, usize, u64, u64)>,
}

fn unpack(block: &[u8], size: usize) -> Result<Vec<u8>> {
    let packed = block.get(8..).ok_or(DAMAGED)?;
    match block[0] {
        0 => Ok(packed.to_vec()),
        1 => {
            let mut out = vec![0; size];
            lzokay::decompress::decompress(packed, &mut out).map_err(|_| DAMAGED)?;
            Ok(out)
        }
        2 => {
            // No more than it says, whatever is in it.
            let mut out = Vec::new();
            ZlibDecoder::new(packed).take(size as u64).read_to_end(&mut out).map_err(|_| DAMAGED)?;
            Ok(out)
        }
        _ => Err("This MDict file is compressed in a way that isn't known".into()),
    }
}

/// The index of the words is scrambled in many of them, with a key that is in it.
fn unscramble(block: &mut [u8]) {
    let key = Ripemd128::new().chain_update(&block[4..8]).chain_update([0x95, 0x36, 0, 0]).finalize();
    let mut before = 0x36;
    for (i, b) in block[8..].iter_mut().enumerate() {
        let was = std::mem::replace(b, b.rotate_left(4) ^ before ^ i as u8 ^ key[i % key.len()]);
        before = was;
    }
}

impl Texts {
    fn open(path: &Path) -> Result<Self> {
        let file = map(path)?;
        let resources = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("mdd"));
        let mut b = Bytes(&file);
        let long = b.number(4)?;
        let (header, _) = UTF_16LE.decode_without_bom_handling(b.take(long)?);
        let attributes = attributes(&header);
        b.take(4)?;
        let get = |name: &str| attributes.get(name).map_or("", |v| &**v);
        let version: f32 = get("GeneratedByEngineVersion").parse().unwrap_or(1.0);
        if version >= 3.0 {
            return Err("MDict 3 files aren't supported".into());
        }
        let encoding = match get("Encoding").to_uppercase().as_str() {
            _ if resources => UTF_16LE,
            "" | "UTF-8" => UTF_8,
            "UTF-16" => UTF_16LE,
            // The largest of the family reads the smaller ones, too.
            "GBK" | "GB2312" => encoding_rs::GB18030,
            other => Encoding::for_label(other.as_bytes()).ok_or("This MDict file has letters of a kind that isn't known")?,
        };
        let encrypted = match get("Encrypted") { "Yes" => 1, "" | "No" => 0, n => n.parse().unwrap_or(0) };
        if encrypted & 1 != 0 {
            return Err("This MDict file is locked to its buyer".into());
        }
        let (n, letter) = (if version >= 2.0 { 8 } else { 4 }, if encoding == UTF_16LE { 2 } else { 1 });
        let blocks = b.number(n)?;
        let count = b.number(n)?;
        let unpacked = if version >= 2.0 { b.number(n)? } else { 0 };
        let (about, long) = (b.number(n)?, b.number(n)?);
        if version >= 2.0 {
            b.take(4)?;
        }
        // How large the blocks of words are.
        let mut about = b.take(about)?.to_vec();
        if version >= 2.0 {
            if about.len() < 8 {
                return Err(DAMAGED.into());
            }
            if encrypted & 2 != 0 {
                unscramble(&mut about);
            }
            about = unpack(&about, unpacked)?;
        }
        let mut a = Bytes(&about);
        let mut sizes = Vec::new();
        for _ in 0..blocks {
            a.number(n)?;
            for _ in 0..2 {
                let name = a.number(n / 4)?;
                a.take((name + usize::from(version >= 2.0)) * letter)?;
            }
            sizes.push((a.number(n)?, a.number(n)?));
        }
        let mut packed = Bytes(b.take(long)?);
        let (mut letters, mut words) = (String::new(), Vec::with_capacity(count.min(1 << 22)));
        for (size, unpacked) in sizes {
            let block = unpack(packed.take(size)?, unpacked)?;
            let mut k = Bytes(&block);
            while k.0.len() > n {
                let at = k.number(n)? as u64;
                let end = k.0.chunks(letter).position(|c| c.iter().all(|&b| b == 0)).ok_or(DAMAGED)? * letter;
                let (word, _) = encoding.decode_without_bom_handling(k.take(end)?);
                k.take(letter.min(k.0.len()))?;
                let from = letters.len() as u32;
                letters += word.trim();
                words.push((from, letters.len() as u32, at));
            }
        }
        let word = |w: &(u32, u32, u64)| &letters[w.0 as usize..w.1 as usize];
        words.sort_by(|a, b| word(a).cmp(word(b)));
        // How large the blocks of texts are.
        let blocks = b.number(n)?;
        b.number(n)?;
        let about = b.number(n)?;
        b.number(n)?;
        let mut a = Bytes(b.take(about)?);
        let (mut at, mut text, mut all) = (file.len() - b.0.len(), 0, Vec::with_capacity(blocks.min(1 << 20)));
        for _ in 0..blocks {
            let (size, unpacked) = (a.number(n)?, a.number(n)? as u64);
            all.push((at, size, text, text + unpacked));
            (at, text) = (at + size, text + unpacked);
        }
        Ok(Self { encoding, attributes, letters, words, blocks: all, file })
    }

    fn word(&self, i: usize) -> &str {
        self.words.get(i).map_or("", |w| &self.letters[w.0 as usize..w.1 as usize])
    }

    /// All there is for a word, one after the other.
    fn find(&self, word: &str) -> Result<Vec<Vec<u8>>> {
        let first = self.words.partition_point(|w| &self.letters[w.0 as usize..w.1 as usize] < word);
        (first..self.words.len()).take_while(|&i| self.word(i) == word).map(|i| self.text(self.words[i].2)).collect()
    }

    fn text(&self, mut at: u64) -> Result<Vec<u8>> {
        let first = self.blocks.partition_point(|b| b.3 <= at);
        let next = self.words.iter().map(|w| w.2).filter(|&n| n > at).min().unwrap_or(self.blocks.last().ok_or(DAMAGED)?.3);
        // A record (even one UTF-8 letter) can straddle compressed blocks. Join before decoding.
        let mut out = Vec::new();
        for &(place, size, begin, end) in &self.blocks[first..] {
            let block = unpack(self.file.get(place..place + size).ok_or(DAMAGED)?, (end - begin) as usize)?;
            out.extend_from_slice(block.get((at - begin) as usize..(next.min(end) - begin) as usize).ok_or(DAMAGED)?);
            if next <= end {
                return Ok(out);
            }
            at = end;
        }
        Err(DAMAGED.into())
    }
}

/// `Name="value"`, as many as there are.
fn attributes(header: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut rest = header;
    while let Some((before, after)) = rest.split_once("=\"") {
        let Some((value, after)) = after.split_once('"') else { break };
        let name = before.rsplit(|c: char| c.is_whitespace() || c == '<').next().unwrap_or_default();
        let value = [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#13;", "\r"), ("&#10;", "\n"), ("&amp;", "&")].iter().fold(value.to_owned(), |v, (a, b)| v.replace(a, b));
        out.insert(name.to_owned(), value);
        rest = after;
    }
    out
}

pub struct Mdict {
    pub name: String,
    texts: Texts,
    more: Arc<Vec<Texts>>,
    /// Style sheets that came with it.
    css: Vec<PathBuf>,
    /// What stands for a number in backticks: before the text after it, and behind that.
    styles: HashMap<String, (String, String)>,
}

impl Mdict {
    pub fn open(it: &Imported, dir: &Path) -> Result<Self> {
        let texts = Texts::open(&dir.join(it.file("mdx").ok_or("MDict bundle is missing its .mdx file")?))?;
        let more = it.all("mdd").iter().filter_map(|n| Texts::open(&dir.join(n)).ok()).collect();
        let title = texts.attributes.get("Title").filter(|t| !t.trim().is_empty() && !t.starts_with("Title (No HTML code")).cloned();
        let lines: Vec<&str> = texts.attributes.get("StyleSheet").map_or(Vec::new(), |s| s.lines().collect());
        let styles = lines.chunks_exact(3).map(|l| (l[0].trim().to_owned(), (l[1].to_owned(), l[2].to_owned()))).collect();
        Ok(Self { name: title.unwrap_or_else(|| it.name.clone()), css: it.all("css").iter().map(|n| dir.join(n)).collect(), texts, more: Arc::new(more), styles })
    }

    fn styled(&self, text: &str) -> String {
        if self.styles.is_empty() {
            return text.to_owned();
        }
        let (mut out, mut open) = (String::new(), "");
        let mut parts = text.split('`');
        out += parts.next().unwrap_or_default();
        while let Some(number) = parts.next() {
            let Some((begin, end)) = self.styles.get(number) else {
                out += "`";
                out += number;
                continue;
            };
            out += std::mem::replace(&mut open, end);
            out += begin;
            out += parts.next().unwrap_or_default();
        }
        out + open
    }

    fn html(&self, word: &str, hops: usize) -> Result<String> {
        let mut out = String::new();
        for text in self.texts.find(word)? {
            let (text, _) = self.texts.encoding.decode_without_bom_handling(&text);
            let text = text.trim_end_matches(['\0', '\r', '\n']);
            // The same as for another word.
            out += &match text.strip_prefix("@@@LINK=") {
                // To the end of the line: "take off" is one.
                Some(to) if hops > 0 => self.html(to.split(['\r', '\n', '\0']).next().unwrap_or_default().trim(), hops - 1)?,
                Some(_) => String::new(),
                None => self.styled(text),
            };
        }
        Ok(out)
    }
}

impl Dictionary for Mdict {
    fn nearby(&self, word: &str, span: usize) -> Vec<String> {
        let t = &self.texts;
        let at = t.words.partition_point(|w| &t.letters[w.0 as usize..w.1 as usize] < word);
        (at.saturating_sub(span)..(at + span).min(t.words.len())).map(|i| t.word(i).to_owned()).collect()
    }

    fn look_up(&self, word: &str, _: &str) -> Result<Option<Entry>> {
        let html = self.html(word, 5)?;
        if html.trim().is_empty() {
            return Ok(None);
        }
        let css: String = self.css.iter().filter_map(|p| fs::read(p).ok()).map(|c| format!("<style>{}</style>", String::from_utf8_lossy(&c))).collect();
        let (more, dir) = (self.more.clone(), self.css.first().and_then(|p| p.parent()).map(Path::to_owned));
        let files = Arc::new(move |name: &str| {
            let name = name.split(['?', '#']).next()?.trim_start_matches("file://").trim_start_matches(['/', '\\', '.']);
            let key = format!("\\{}", name.replace('/', "\\"));
            let found = |key: &str| more.iter().find_map(|m| m.find(key).ok()?.into_iter().next());
            found(&key).or_else(|| found(&key.to_lowercase())).or_else(|| fs::read(dir.as_ref()?.join(Path::new(name).file_name()?)).ok())
        });
        Ok(Some(Entry { html: format!("{css}<h1>{}</h1><div class='mt-2 text-sm'>{html}</div>", escape(word)), source: self.name.clone(), files }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{Compression, write::ZlibEncoder};
    use std::io::Write;

    fn pack(data: &[u8]) -> Vec<u8> {
        let mut out = vec![2, 0, 0, 0, 1, 2, 3, 4];
        let mut z = ZlibEncoder::new(&mut out, Compression::default());
        z.write_all(data).unwrap();
        z.finish().unwrap();
        out
    }

    fn wide(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    /// A file as MdxBuilder makes it.
    fn build(words: &[(&str, &[u8])], resources: bool, scrambled: bool) -> Vec<u8> {
        let big = |n: usize| (n as u64).to_be_bytes().to_vec();
        let header = format!("<Dictionary GeneratedByEngineVersion=\"2.0\" Encrypted=\"{}\" Encoding=\"{}\" Title=\"A &amp; B\" StyleSheet=\"1&#10;&lt;b&gt;&#10;&lt;/b&gt;&#10;\"/>\r\n", if scrambled { 2 } else { 0 }, if resources { "" } else { "UTF-8" });
        let name = |s: &str| if resources { wide(s) } else { s.as_bytes().to_vec() };
        let end = if resources { 2 } else { 1 };
        let (mut keys, mut texts) = (Vec::new(), Vec::new());
        for (word, text) in words {
            keys.extend([big(texts.len()), name(word), vec![0; end]].concat());
            texts.extend_from_slice(text);
        }
        let keys_packed = pack(&keys);
        let mut blocks = Vec::new();
        let mut texts_packed = Vec::new();
        for block in texts.chunks(7) {
            let packed = pack(block);
            blocks.extend(big(packed.len()));
            blocks.extend(big(block.len()));
            texts_packed.extend(packed);
        }
        let ends = [words[0].0, words[words.len() - 1].0].map(|w| [((w.chars().count()) as u16).to_be_bytes().to_vec(), name(w), vec![0; end]].concat());
        let about = [big(words.len()), ends.concat(), big(keys_packed.len()), big(keys.len())].concat();
        let mut about_packed = pack(&about);
        if scrambled {
            let key = Ripemd128::new().chain_update(&about_packed[4..8]).chain_update([0x95, 0x36, 0, 0]).finalize();
            let mut before = 0x36;
            for (i, b) in about_packed[8..].iter_mut().enumerate() {
                *b = (*b ^ before ^ i as u8 ^ key[i % 16]).rotate_left(4);
                before = *b;
            }
        }
        let header = wide(&header);
        [
            (header.len() as u32).to_be_bytes().to_vec(), header, vec![0; 4],
            big(1), big(words.len()), big(about.len()), big(about_packed.len()), big(keys_packed.len()), vec![0; 4], about_packed, keys_packed,
            big(blocks.len() / 16), big(words.len()), big(blocks.len()), big(texts_packed.len()), blocks, texts_packed,
        ].concat()
    }

    #[test]
    fn words_links_and_files() {
        let dir = std::env::temp_dir().join(format!("readest-mdict-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        for scrambled in [false, true] {
            fs::write(dir.join("w.mdx"), build(&[("Alice", b"a `1`girl\r\n\0"), ("alices", b"@@@LINK=take off\r\n\0"), ("take off", b"@@@LINK=Alice\r\n\0"), ("zebra", "ein Ze\u{df}bra\0".as_bytes()), ("zebra", b"another sense\0")], false, scrambled)).unwrap();
            fs::write(dir.join("w.mdd"), build(&[("\\img\\a.png", b"PNG")], true, false)).unwrap();
            let files = ["mdx", "mdd"].map(|e| dir.join(format!("w.{e}")));
            let (made, left) = super::super::import(&files, &dir.join("own")).unwrap();
            assert!(left.is_empty() && made.len() == 1 && made[0].name == "A & B", "{made:?} {left:?}");
            let it = super::super::open(&made[0].id, &made, &dir.join("own")).unwrap();
            let found = it.look_up("alices", "en").unwrap().unwrap();
            assert_eq!(it.nearby("alices", 2), ["Alice", "alices", "take off"]);
            assert!(found.html.contains("a <b>girl</b>"), "{}", found.html);
            assert_eq!((found.files)("img/a.png").unwrap(), b"PNG");
            let zebra = it.look_up("zebra", "").unwrap().unwrap().html;
            assert!(zebra.contains("ein Zeßbra") && zebra.contains("another sense"));
            assert!(it.look_up("Zebra", "").unwrap().is_none());
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
