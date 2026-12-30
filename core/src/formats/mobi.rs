//! Kindle's books: MOBI, AZW and AZW3 (KF8), taken apart as foliate-js does (mobi.js), so that places in them are the same as
//! Readest's. What comes out is made to look like the files of an EPUB: a page for each section, and what those name.

use crate::{Result, dom::Dom, epub::{Identifier, Kind, Made, MadeItem, Metadata, TocItem}};
use regex::{Captures, Regex, bytes};
use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    io::{Read, Seek, SeekFrom},
    path::Path,
    sync::{LazyLock, Mutex},
};

const NONE: u32 = u32::MAX;

fn number(b: &[u8], at: usize, len: usize) -> Option<u32> {
    Some(b.get(at..at + len)?.iter().fold(0, |n, &b| n << 8 | u32::from(b)))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    number(b, at, 4)
}

fn u16_at(b: &[u8], at: usize) -> Option<usize> {
    number(b, at, 2).map(|n| n as usize)
}

/// A number of up to four bytes, the last of which has its first bit set; and how many there were.
fn varlen(b: &[u8], at: usize) -> (u32, usize) {
    let (mut value, mut length) = (0, 0);
    for &byte in b.iter().skip(at).take(4) {
        value = value << 7 | u32::from(byte & 0x7f);
        length += 1;
        if byte & 0x80 != 0 {
            break;
        }
    }
    (value, length.max(1))
}

/// The same, read from the end.
fn varlen_at_end(b: &[u8]) -> usize {
    b[b.len().saturating_sub(4)..].iter().fold(0, |n, &byte| (if byte & 0x80 != 0 { 0 } else { n }) << 7 | usize::from(byte & 0x7f))
}

/// What a file that was never a Kindle's begins otherwise.
pub fn is_mobi(start: &[u8]) -> bool {
    start.get(60..68) == Some(b"BOOKMOBI")
}

struct Records {
    file: Mutex<File>,
    offsets: Vec<(u64, u64)>,
}

impl Records {
    fn open(path: &Path) -> Result<Self> {
        let io = |e: std::io::Error| format!("Can't read {}: {e}", path.display());
        let mut file = File::open(path).map_err(io)?;
        let length = file.metadata().map_err(io)?.len();
        let mut head = [0; 78];
        file.read_exact(&mut head).map_err(io)?;
        let count = u16_at(&head, 76).unwrap_or(0);
        let mut list = vec![0; count * 8];
        file.read_exact(&mut list).map_err(io)?;
        let starts: Vec<u64> = (0..count).filter_map(|i| u32_at(&list, i * 8)).map(u64::from).collect();
        let offsets = starts.iter().enumerate().map(|(i, &s)| (s.min(length), starts.get(i + 1).copied().unwrap_or(length).clamp(s.min(length), length))).collect();
        Ok(Self { file: Mutex::new(file), offsets })
    }

    fn get(&self, i: usize) -> Result<Vec<u8>> {
        let &(from, to) = self.offsets.get(i).ok_or("This Kindle book is cut off")?;
        let mut file = self.file.lock().unwrap();
        let mut bytes = vec![0; (to - from) as usize];
        file.seek(SeekFrom::Start(from)).and_then(|_| file.read_exact(&mut bytes)).map_err(|e| e.to_string())?;
        Ok(bytes)
    }
}

/// What the first record of a book says of it, or that of the newer book in the same file.
struct Head {
    compression: u32,
    text_records: usize,
    encrypted: bool,
    utf8: bool,
    uid: u32,
    version: u32,
    title: Vec<u8>,
    language: Option<&'static str>,
    resources: usize,
    huff: (usize, usize),
    trailing: u32,
    ncx: u32,
    /// Of KF8: where its parts, fragments and pages are listed.
    fdst: u32,
    frag: u32,
    skel: u32,
    exth: HashMap<u32, Vec<Vec<u8>>>,
}

impl Head {
    fn read(b: &[u8]) -> Result<Self> {
        if b.get(16..20) != Some(b"MOBI") {
            return Err("This Kindle book has no MOBI header".into());
        }
        let n = |at| u32_at(b, at).unwrap_or(NONE);
        let (title, length) = (n(84) as usize, n(88) as usize);
        let mut exth = HashMap::<u32, Vec<Vec<u8>>>::new();
        let from = n(20) as usize + 16;
        if n(128) != NONE && n(128) & 0x40 != 0 && b.get(from..from + 4) == Some(b"EXTH") {
            let mut at = from + 12;
            for _ in 0..n(from + 8) {
                let (Some(kind), Some(length)) = (u32_at(b, at), u32_at(b, at + 4)) else { break };
                let Some(data) = b.get(at + 8..at + (length as usize).max(8)) else { break };
                exth.entry(kind).or_default().push(data.to_vec());
                at += (length as usize).max(8);
            }
        }
        Ok(Self {
            compression: number(b, 0, 2).unwrap_or(1), text_records: u16_at(b, 8).unwrap_or(0), encrypted: number(b, 12, 2).unwrap_or(0) != 0, utf8: n(28) == 65001, uid: n(32), version: n(36),
            title: b.get(title..title.saturating_add(length).min(b.len())).unwrap_or_default().to_vec(),
            language: language(number(b, 95, 1).unwrap_or(0), number(b, 94, 1).unwrap_or(0)),
            resources: n(108) as usize, huff: (n(112) as usize, n(116) as usize), trailing: u32_at(b, 240).unwrap_or(0), ncx: n(244), fdst: n(192), frag: n(248), skel: n(252), exth,
        })
    }

    fn decode(&self, b: &[u8]) -> String {
        let of = if self.utf8 { encoding_rs::UTF_8 } else { encoding_rs::WINDOWS_1252 };
        of.decode_without_bom_handling(b).0.into_owned()
    }

    fn text(&self, kind: u32) -> Option<String> {
        self.exth.get(&kind).and_then(|v| v.last()).map(|v| self.decode(v))
    }

    fn texts(&self, kind: u32) -> Vec<String> {
        self.exth.get(&kind).into_iter().flatten().map(|v| unescape(&self.decode(v))).collect()
    }

    fn uint(&self, kind: u32) -> Option<u32> {
        self.exth.get(&kind).and_then(|v| u32_at(v.last()?, 0))
    }
}

fn language(of: u32, region: u32) -> Option<&'static str> {
    let all: &[&str] = match of {
        1 => &["ar", "ar-SA", "ar-IQ", "ar-EG", "ar-LY", "ar-DZ", "ar-MA", "ar-TN", "ar-OM", "ar-YE", "ar-SY", "ar-JO", "ar-LB", "ar-KW", "ar-AE", "ar-BH", "ar-QA"],
        2 => &["bg"], 3 => &["ca"], 4 => &["zh", "zh-TW", "zh-CN", "zh-HK", "zh-SG"], 5 => &["cs"], 6 => &["da"], 7 => &["de", "de-DE", "de-CH", "de-AT", "de-LU", "de-LI"], 8 => &["el"],
        9 => &["en", "en-US", "en-GB", "en-AU", "en-CA", "en-NZ", "en-IE", "en-ZA", "en-JM", "", "en-BZ", "en-TT", "en-ZW", "en-PH"],
        10 => &["es", "es-ES", "es-MX", "", "es-GT", "es-CR", "es-PA", "es-DO", "es-VE", "es-CO", "es-PE", "es-AR", "es-EC", "es-CL", "es-UY", "es-PY", "es-BO", "es-SV", "es-HN", "es-NI", "es-PR"],
        11 => &["fi"], 12 => &["fr", "fr-FR", "fr-BE", "fr-CA", "fr-CH", "fr-LU", "fr-MC"], 13 => &["he"], 14 => &["hu"], 15 => &["is"], 16 => &["it", "it-IT", "it-CH"], 17 => &["ja"], 18 => &["ko"],
        19 => &["nl", "nl-NL", "nl-BE"], 20 => &["no", "nb", "nn"], 21 => &["pl"], 22 => &["pt", "pt-BR", "pt-PT"], 23 => &["rm"], 24 => &["ro"], 25 => &["ru"], 26 => &["hr", "", "sr"], 27 => &["sk"], 28 => &["sq"],
        29 => &["sv", "sv-SE", "sv-FI"], 30 => &["th"], 31 => &["tr"], 32 => &["ur"], 33 => &["id"], 34 => &["uk"], 35 => &["be"], 36 => &["sl"], 37 => &["et"], 38 => &["lv"], 39 => &["lt"], 41 => &["fa"], 42 => &["vi"],
        43 => &["hy"], 44 => &["az"], 45 => &["eu"], 46 => &["hsb"], 47 => &["mk"], 48 => &["st"], 49 => &["ts"], 50 => &["tn"], 52 => &["xh"], 53 => &["zu"], 54 => &["af"], 55 => &["ka"], 56 => &["fo"], 57 => &["hi"],
        58 => &["mt"], 59 => &["se"], 62 => &["ms"], 63 => &["kk"], 65 => &["sw"], 67 => &["uz", "", "uz-UZ"], 68 => &["tt"], 69 => &["bn"], 70 => &["pa"], 71 => &["gu"], 72 => &["or"], 73 => &["ta"], 74 => &["te"],
        75 => &["kn"], 76 => &["ml"], 77 => &["as"], 78 => &["mr"], 79 => &["sa"], 82 => &["cy", "cy-GB"], 83 => &["gl", "gl-ES"], 87 => &["kok"], 97 => &["ne"], 98 => &["fy"],
        _ => return None,
    };
    all.get(region as usize >> 2).filter(|l| !l.is_empty()).or(all.first()).copied()
}

/// Text that was escaped as HTML is.
pub fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    static ENTITY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"&(?:#(\d+)|#[xX]([0-9a-fA-F]+)|(\w+));").unwrap());
    ENTITY.replace_all(s, |c: &Captures| {
        let code = c.get(1).and_then(|n| n.as_str().parse().ok()).or_else(|| u32::from_str_radix(c.get(2)?.as_str(), 16).ok());
        if let Some(letter) = code.and_then(char::from_u32) {
            return letter.to_string();
        }
        // CommonMark has the full HTML entity table. Only parse the reference,
        // never any surrounding punctuation or markup in the description.
        match c.get(3).map(|n| n.as_str()) {
            Some("amp") => "&".into(),
            Some("lt") => "<".into(),
            Some("gt") => ">".into(),
            Some("quot") => "\"".into(),
            Some("apos") => "'".into(),
            Some("nbsp") => "\u{a0}".into(),
            Some(_) => pulldown_cmark::Parser::new(&c[0]).filter_map(|event| match event {
                pulldown_cmark::Event::Text(text) => Some(text.to_string()),
                _ => None,
            }).collect(),
            None => c[0].to_owned(),
        }
    }).into_owned()
}

enum Packed {
    Plain,
    PalmDoc,
    Huff(Mutex<Huff>),
}

fn palmdoc(b: &[u8]) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::with_capacity(4096);
    let mut i = 0;
    while let Some(&byte) = b.get(i) {
        i += 1;
        match byte {
            1..=8 => {
                out.extend(b.iter().skip(i).take(byte as usize));
                i += byte as usize;
            }
            0 | 9..=0x7f => out.push(byte),
            0x80..=0xbf => {
                let both = usize::from(byte) << 8 | usize::from(b.get(i).copied().unwrap_or(0));
                i += 1;
                let (back, length) = ((both & 0x3fff) >> 3, (both & 7) + 3);
                for _ in 0..length {
                    let c = out.len().checked_sub(back).and_then(|at| out.get(at)).copied().unwrap_or(0);
                    out.push(c);
                }
            }
            _ => out.extend([b' ', byte ^ 0x80]),
        }
    }
    out
}

struct Huff {
    by_byte: Vec<(bool, u32, u32)>,
    by_length: Vec<(u32, u32)>,
    words: Vec<(Vec<u8>, bool)>,
}

impl Huff {
    fn read(records: &Records, base: usize, (first, count): (usize, usize)) -> Result<Self> {
        let bad = || "This Kindle book's text can't be unpacked".to_owned();
        let huff = records.get(base + first)?;
        if huff.get(..4) != Some(b"HUFF") {
            return Err(bad());
        }
        let (one, two) = (u32_at(&huff, 8).ok_or_else(bad)? as usize, u32_at(&huff, 12).ok_or_else(bad)? as usize);
        let by_byte = (0..256).map(|i| u32_at(&huff, one + i * 4).map(|x| (x & 0x80 != 0, x & 0x1f, x >> 8))).collect::<Option<_>>().ok_or_else(bad)?;
        let mut by_length = vec![(0, 0)];
        for i in 0..32 {
            by_length.push((u32_at(&huff, two + i * 8).ok_or_else(bad)?, u32_at(&huff, two + i * 8 + 4).ok_or_else(bad)?));
        }
        let mut words = Vec::new();
        for i in 1..count {
            let record = records.get(base + first + i)?;
            if record.get(..4) != Some(b"CDIC") {
                return Err(bad());
            }
            let n = |at| u32_at(&record, at).unwrap_or(0) as usize;
            let all = record.get(n(4)..).ok_or_else(bad)?;
            for k in 0..(1usize << n(12).min(31)).min(n(8).saturating_sub(words.len())) {
                let at = u16_at(all, k * 2).ok_or_else(bad)?;
                let x = u16_at(all, at).ok_or_else(bad)?;
                words.push((all.get(at + 2..at + 2 + (x & 0x7fff)).ok_or_else(bad)?.to_vec(), x & 0x8000 != 0));
            }
        }
        Ok(Self { by_byte, by_length, words })
    }

    fn unpack(&mut self, b: &[u8], depth: usize) -> Vec<u8> {
        let (mut out, bits, mut i) = (Vec::new(), b.len() * 8, 0);
        while i < bits && depth < 32 {
            // The next 32 bits.
            let window = (0..5).fold(0u64, |n, k| n << 8 | u64::from(b.get(i / 8 + k).copied().unwrap_or(0)));
            let window = (window >> (8 - i % 8)) as u32;
            let (found, mut length, mut value) = self.by_byte[window as usize >> 24];
            if !found {
                while length < 32 && window.checked_shr(32 - length).unwrap_or(0) < self.by_length[length as usize].0 {
                    length += 1;
                }
                value = self.by_length[length as usize].1;
            }
            i += length.max(1) as usize;
            if i > bits {
                break;
            }
            let code = value.wrapping_sub(window.checked_shr(32 - length).unwrap_or(0)) as usize;
            let Some(word) = self.words.get(code) else { break };
            if !word.1 {
                // It is packed itself; and next time it is not.
                let packed = std::mem::take(&mut self.words[code].0);
                let plain = self.unpack(&packed, depth + 1);
                self.words[code] = (plain, true);
            }
            out.extend_from_slice(&self.words[code].0);
        }
        out
    }
}

/// The entries of an index: a name, and numbers by what they are.
type Entries = Vec<(String, BTreeMap<u8, Vec<u32>>)>;

struct Kindle {
    records: Records,
    /// Where the newer book of two in one file begins.
    base: usize,
    /// Pictures are counted from here, whichever of the two is read.
    resources: usize,
    head: Head,
    packed: Packed,
}

impl Kindle {
    fn open(path: &Path) -> Result<Self> {
        let records = Records::open(path)?;
        let mut head = Head::read(&records.get(0)?)?;
        let (resources, mut base) = (head.resources, 0);
        // An older book with a newer one behind it.
        if head.version < 8 && let Some(newer) = head.uint(121).filter(|&b| b != NONE) && let Ok(h) = records.get(newer as usize).and_then(|b| Head::read(&b)) {
            (head, base) = (h, newer as usize);
        }
        if head.encrypted {
            return Err("This book is protected with DRM, which can't be opened".into());
        }
        let packed = match head.compression {
            1 => Packed::Plain,
            2 => Packed::PalmDoc,
            17480 => Packed::Huff(Mutex::new(Huff::read(&records, base, head.huff)?)),
            _ => return Err("This Kindle book is packed in a way that isn't known".into()),
        };
        Ok(Self { records, base, resources, head, packed })
    }

    /// All of its text, as bytes: places in it are counted in those.
    fn text(&self) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        for i in 1..=self.head.text_records {
            let mut b = self.records.get(self.base + i)?;
            for _ in 0..(self.head.trailing >> 1).count_ones() {
                b.truncate(b.len() - varlen_at_end(&b).min(b.len()));
            }
            if self.head.trailing & 1 != 0 && let Some(&last) = b.last() {
                b.truncate(b.len() - (usize::from(last & 3) + 1).min(b.len()));
            }
            match &self.packed {
                Packed::Plain => out.extend(b),
                Packed::PalmDoc => out.extend(palmdoc(&b)),
                Packed::Huff(h) => out.extend(h.lock().unwrap().unpack(&b, 0)),
            }
        }
        Ok(out)
    }

    fn resource(&self, i: usize) -> Option<Vec<u8>> {
        let b = self.records.get(self.resources + i).ok()?;
        match b.get(..4)? {
            b"FONT" => {
                let n = |at| u32_at(&b, at).map(|n| n as usize);
                let (flags, start, length, key) = (n(8)?, n(12)?, n(16)?, n(20)?);
                let mut font = b.get(start..)?.to_vec();
                if flags & 2 != 0 {
                    let key = b.get(key..key + length)?.to_vec();
                    let first = if length == 16 { 1024 } else { 1040 };
                    font.iter_mut().take(first).enumerate().for_each(|(i, c)| *c ^= key.get(i % key.len().max(1)).copied().unwrap_or(0));
                }
                if flags & 1 != 0 {
                    let mut plain = Vec::new();
                    if flate2::read::ZlibDecoder::new(&*font).take(64 << 20).read_to_end(&mut plain).is_ok() {
                        return Some(plain);
                    }
                }
                Some(font)
            }
            b"VIDE" | b"AUDI" => Some(b[12..].to_vec()),
            _ => Some(b),
        }
    }

    fn index(&self, first: u32) -> Result<(Entries, HashMap<u32, String>)> {
        let bad = || "This Kindle book's index is damaged".to_owned();
        let first = self.base + first as usize;
        let head = self.records.get(first)?;
        let n = |b: &[u8], at| u32_at(b, at).unwrap_or(0) as usize;
        if head.get(..4) != Some(b"INDX") {
            return Err(bad());
        }
        let utf8 = n(&head, 28) == 65001;
        let decode = |b: &[u8]| if utf8 { encoding_rs::UTF_8 } else { encoding_rs::WINDOWS_1252 }.decode_without_bom_handling(b).0.into_owned();
        let tagx = head.get(n(&head, 4)..).filter(|t| t.get(..4) == Some(b"TAGX")).ok_or_else(bad)?;
        let controls = n(tagx, 8);
        let tags: Vec<&[u8]> = tagx.get(12..n(tagx, 4)).ok_or_else(bad)?.chunks_exact(4).collect();
        let (count, texts) = (n(&head, 24), n(&head, 52));

        let mut cncx = HashMap::new();
        for i in 0..texts {
            let b = self.records.get(first + count + i + 1)?;
            let mut at = 0;
            while at < b.len() {
                let (length, read) = varlen(&b, at);
                let text = b.get(at + read..(at + read + length as usize).min(b.len())).unwrap_or_default();
                cncx.insert((i as u32) * 0x10000 + at as u32, decode(text));
                at += read + length as usize;
            }
        }
        let mut entries = Entries::new();
        for i in 0..count {
            let b = self.records.get(first + 1 + i)?;
            if b.get(..4) != Some(b"INDX") {
                return Err(bad());
            }
            for j in 0..n(&b, 24) {
                let at = u16_at(&b, n(&b, 20) + 4 + 2 * j).ok_or_else(bad)?;
                let length = *b.get(at).ok_or_else(bad)? as usize;
                let name = String::from_utf8_lossy(b.get(at + 1..at + 1 + length).ok_or_else(bad)?).into_owned();
                let start = at + 1 + length;
                let (mut control, mut pos) = (0, start + controls);
                // How many values each tag has: so many, or as many as are in so many bytes.
                let mut has: Vec<(u8, std::result::Result<usize, usize>)> = Vec::new();
                for tag in &tags {
                    let [tag, each, mask, end] = **tag else { continue };
                    if end & 1 != 0 {
                        control += 1;
                        continue;
                    }
                    let value = b.get(start + control).copied().unwrap_or(0) & mask;
                    let each = usize::from(each);
                    has.push((tag, if value == mask && mask.count_ones() > 1 {
                        let (bytes, read) = varlen(&b, pos);
                        pos += read;
                        Err(bytes as usize)
                    } else if value == mask {
                        Ok(each)
                    } else {
                        Ok((value >> mask.trailing_zeros().min(7)) as usize * each)
                    }));
                }
                let mut map = BTreeMap::new();
                for (tag, many) in has {
                    let (mut values, mut used) = (Vec::new(), 0);
                    while pos < b.len() && match many { Ok(n) => values.len() < n, Err(bytes) => used < bytes } {
                        let (value, read) = varlen(&b, pos);
                        values.push(value);
                        (pos, used) = (pos + read, used + read);
                    }
                    map.insert(tag, values);
                }
                entries.push((name, map));
            }
        }
        Ok((entries, cncx))
    }

    fn metadata(&self) -> Metadata {
        let h = &self.head;
        let one = |kind| h.text(kind).map(|t| unescape(&t)).unwrap_or_default();
        let title = one(503);
        let mut languages = h.texts(524);
        if languages.is_empty() {
            languages.extend(h.language.map(str::to_owned));
        }
        Metadata {
            title: if title.is_empty() { unescape(&h.decode(&h.title)) } else { title },
            authors: h.texts(100),
            identifiers: vec![Identifier { scheme: None, value: h.uid.to_string() }],
            languages,
            publisher: one(101),
            published: h.text(106).unwrap_or_default(),
            description: one(103),
            subjects: h.texts(105),
            ..Metadata::default()
        }
    }

    fn cover(&self) -> Option<usize> {
        [201, 202].into_iter().find_map(|kind| self.head.uint(kind).filter(|&n| n != NONE)).map(|n| n as usize)
    }
}

pub fn open(path: &Path) -> Result<Made> {
    let kindle = Kindle::open(path)?;
    if kindle.head.version >= 8 { newer(kindle) } else { older(kindle) }
}

// The older kind: one long HTML, whose pages are set apart by marks, with links that are places in its bytes.

static BREAK: LazyLock<bytes::Regex> = LazyLock::new(|| bytes::Regex::new(r"(?i-u)<\s*(?:mbp:)?pagebreak[^>]*>").unwrap());
static BREAKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<\s*(?:mbp:)?pagebreak[^>]*>").unwrap());
static FILEPOS: LazyLock<bytes::Regex> = LazyLock::new(|| bytes::Regex::new(r#"(?i-u)<[^<>]+filepos=['"]{0,1}(\d+)[^<>]*>"#).unwrap());
static CLOSED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<(a|div|span|p)\s*/>").unwrap());
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(<[^<>]+?)\sfilepos\s*=\s*['"]?(\d+)['"]?"#).unwrap());
static PICTURE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)(<img\b[^<>]*?)\srecindex\s*=\s*['"]?(\d+)['"]?"#).unwrap());

fn older(kindle: Kindle) -> Result<Made> {
    let text = kindle.text()?;
    let mut starts = vec![0];
    starts.extend(BREAK.find_iter(&text).map(|m| m.start()));
    // Every place that a link leads to, as it is written there.
    let mut places: Vec<(usize, String)> = FILEPOS.captures_iter(&text).filter_map(|c| std::str::from_utf8(&c[1]).ok().and_then(|p| Some((p.parse().ok()?, p.to_owned())))).collect();
    places.sort();
    places.dedup();
    let page = |i: usize| format!("part{i:04}.html");
    let ends: Vec<usize> = starts.iter().skip(1).copied().chain([text.len()]).collect();
    let section_of = {
        let ends = ends.clone();
        move |place: usize| ends.iter().position(|&end| end > place)
    };
    let sizes: Vec<u64> = starts.iter().zip(&ends).map(|(a, b)| (b - a) as u64).collect();
    let source = {
        let (starts, section_of) = (starts.clone(), section_of.clone());
        move |kindle: &Kindle, i: usize, marked: bool| -> Option<String> {
            let (start, end) = (*starts.get(i)?, *ends.get(i)?);
            let mut out = Vec::with_capacity(end - start);
            let mut at = start;
            for (place, name) in places.iter().filter(|p| marked && (start..end).contains(&p.0)) {
                out.extend_from_slice(&text[at..*place]);
                out.extend_from_slice(format!("<a id=\"filepos{name}\"></a>").as_bytes());
                at = *place;
            }
            out.extend_from_slice(&text[at..end]);
            let html = kindle.head.decode(&out);
            let html = CLOSED.replace_all(&BREAKS.replace_all(&html, ""), "<$1></$1>").into_owned();
            let html = LINK.replace_all(&html, |c: &Captures| {
                let to = c[2].parse().ok().and_then(&section_of).map(|i| format!(" href=\"part{i:04}.html#filepos{}\"", &c[2])).unwrap_or_default();
                format!("{} filepos=\"{}\"{to}", &c[1], &c[2])
            });
            let html = PICTURE.replace_all(&html, |c: &Captures| format!("{} recindex=\"{1}\" src=\"picture{1}\"", &c[1], &c[2]));
            Some(html.into_owned())
        }
    };
    // foliate-js reads these two before it knows the places: there are no marks in them.
    let (toc, page_of_toc) = older_contents(&source, &kindle, starts.len(), &section_of);
    let (metadata, cover) = (kindle.metadata(), kindle.cover());
    let spine = sizes.into_iter().enumerate().map(|(i, size)| MadeItem { path: page(i), xhtml: false, size }).collect();
    let read = move |path: &str| -> Option<Vec<u8>> {
        if path == "cover" {
            return kindle.resource(cover?);
        }
        if let Some(n) = path.strip_prefix("picture") {
            return kindle.resource(n.parse::<usize>().ok()?.checked_sub(1)?);
        }
        let i = path.strip_prefix("part")?.strip_suffix(".html")?.parse().ok()?;
        // Many of these books count on how far in a quotation is, as it is the only margin they have.
        let mut html = source(&kindle, i, i != 0 && Some(i) != page_of_toc)?;
        let style = "<style>blockquote{margin-block-start:0;margin-block-end:0;margin-inline-start:1em;margin-inline-end:0}</style>";
        let at = html.to_ascii_lowercase().find("<head>").map_or(0, |i| i + 6);
        html.insert_str(at, style);
        Some(html.into_bytes())
    };
    Ok(Made { metadata, spine, toc, cover: cover.map(|_| "cover".into()), kind: Kind::Mobi, read: Box::new(read) })
}

/// The contents are a page of the book, which its first page names; deeper entries are further in.
fn older_contents(source: &impl Fn(&Kindle, usize, bool) -> Option<String>, kindle: &Kindle, sections: usize, section_of: &impl Fn(usize) -> Option<usize>) -> (Vec<TocItem>, Option<usize>) {
    let parse = |i: usize| source(kindle, i, false).map(|html| super::html::parse(&html));
    let Some(first) = parse(0) else { return (Vec::new(), None) };
    let dom = Dom(&first);
    let place = dom.inside(first.root_element().id).into_iter().filter(|&n| dom.tag(n) == "reference")
        .find(|&n| dom.attr(n, "type").is_some_and(|t| t.contains("toc"))).and_then(|n| dom.attr(n, "filepos")?.parse().ok());
    let at = place.and_then(section_of).filter(|&i| i < sections);
    let Some(page) = at.and_then(parse) else { return (Vec::new(), at) };
    let dom = Dom(&page);
    // Each with the one it is under.
    let mut out: Vec<(TocItem, Option<usize>)> = Vec::new();
    let (mut level, mut indent, mut levels, mut parents) = (0usize, 0.0f32, Vec::<(f32, usize)>::new(), HashMap::<usize, usize>::new());
    for a in dom.inside(page.root_element().id).into_iter().filter(|&n| dom.tag(n) == "a") {
        let Some(name) = dom.attr(a, "filepos") else { continue };
        let Some(section) = name.parse().ok().and_then(section_of) else { continue };
        let here: f32 = dom.up(a).skip(1).map(|n| match dom.tag(n) { "p" => 1.5, "blockquote" => 2.0, _ => 0.0 }).sum();
        let known = levels.iter().find(|l| l.0 == here).map(|l| l.1);
        let now = if here > indent { level + 1 } else if here == indent { level } else { known.unwrap_or(level.saturating_sub(1)) };
        if let Some(last) = out.len().checked_sub(1).filter(|_| now > level) {
            parents.insert(now, last);
        }
        (level, indent) = (now, here);
        levels.retain(|l| l.0 != here);
        levels.push((here, level));
        let item = TocItem { label: dom.text(a).split_whitespace().collect::<Vec<_>>().join(" "), section, fragment: Some(format!("filepos{name}")), depth: 0 };
        out.push((item, parents.get(&level).copied()));
    }
    fn flat(all: &[(TocItem, Option<usize>)], of: Option<usize>, depth: usize, out: &mut Vec<TocItem>) {
        for (i, (item, _)) in all.iter().enumerate().filter(|(i, t)| t.1 == of && of.is_none_or(|o| o < *i)) {
            out.push(TocItem { depth, ..item.clone() });
            flat(all, Some(i), depth + 1, out);
        }
    }
    let mut all = Vec::with_capacity(out.len());
    flat(&out, None, 0, &mut all);
    (all, at)
}

// The newer kind: skeletons of XHTML pages with fragments to put into them, and links that name a fragment and a place in it.

static NAMED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?i)\s(id|name|aid)\s*=\s*['"]([^'"]*)['"]"#).unwrap());
static GOES: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"kindle:pos:fid:(\w+):off:(\w+)").unwrap());
static NEEDS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"kindle:(flow|embed):(\w+)(?:\?mime=(\w+/[-+.\w]+))?").unwrap());
static DRAWN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"<img\b[^<>]*?\ssrc="kindle:flow:(\w+)\?mime=image/svg\+xml"[^<>]*?>"#).unwrap());

struct Fragment {
    insert: usize,
    index: u32,
    offset: usize,
    length: usize,
}

struct Page {
    offset: usize,
    length: usize,
    fragments: Vec<Fragment>,
}

impl Page {
    fn size(&self) -> usize {
        self.length + self.fragments.iter().map(|f| f.length).sum::<usize>()
    }
}

struct Newer {
    kindle: Kindle,
    text: Vec<u8>,
    flows: Vec<(usize, usize)>,
    pages: Vec<Page>,
}

fn base32(s: &str) -> Option<u32> {
    u32::from_str_radix(s, 32).ok()
}

impl Newer {
    /// The text of a page, put together.
    fn page(&self, i: usize) -> Option<String> {
        let page = self.pages.get(i)?;
        let raw = self.text.get(page.offset..(page.offset + page.size()).min(self.text.len()))?;
        let mut out = raw.get(..page.length)?.to_vec();
        for f in &page.fragments {
            let part = raw.get(page.length + f.offset..page.length + f.offset + f.length)?;
            let at = f.insert.saturating_sub(page.offset).min(out.len());
            out.splice(at..at, part.iter().copied());
        }
        Some(self.kindle.head.decode(&out))
    }

    /// The page and the element that a place in a fragment is, by the first name after it.
    fn place(&self, fid: u32, off: usize) -> Option<(usize, Option<String>)> {
        let i = self.pages.iter().position(|p| p.fragments.iter().any(|f| f.index == fid))?;
        let page = &self.pages[i];
        let f = page.fragments.iter().find(|f| f.index == fid)?;
        let from = page.offset + page.length + f.offset;
        let text = self.kindle.head.decode(self.text.get((from + off).min(self.text.len())..(from + f.length).min(self.text.len())).unwrap_or_default());
        let name = NAMED.captures(&text).map(|c| if c[1].eq_ignore_ascii_case("aid") { format!("[aid={}]", &c[2]) } else { c[2].to_owned() });
        Some((i, name))
    }

    /// Links and files as an EPUB would name them.
    fn named(&self, text: &str) -> String {
        let text = GOES.replace_all(text, |c: &Captures| match base32(&c[1]).zip(base32(&c[2])).and_then(|(fid, off)| self.place(fid, off as usize)) {
            Some((i, Some(name))) => format!("part{i:04}.xhtml#{}", percent_encoding::utf8_percent_encode(&name, percent_encoding::NON_ALPHANUMERIC)),
            Some((i, None)) => format!("part{i:04}.xhtml"),
            None => "#".into(),
        });
        NEEDS.replace_all(&text, |c: &Captures| {
            let end = match c.get(3).map(|m| m.as_str()) { Some("text/css") => ".css", Some("image/svg+xml") => ".svg", _ => "" };
            format!("{}{}{end}", &c[1], &c[2])
        }).into_owned()
    }

    fn flow(&self, i: usize) -> Option<&[u8]> {
        let &(from, to) = self.flows.get(i)?;
        self.text.get(from..to.min(self.text.len()))
    }

    fn read(&self, path: &str) -> Option<Vec<u8>> {
        if path == "cover" {
            return self.kindle.resource(self.kindle.cover()?);
        }
        let bare = path.split('.').next()?;
        if let Some(id) = bare.strip_prefix("embed").and_then(base32) {
            return self.kindle.resource((id as usize).checked_sub(1)?);
        }
        if let Some(id) = bare.strip_prefix("flow").and_then(base32) {
            let raw = self.flow(id as usize)?;
            return Some(if path.ends_with(".css") || path.ends_with(".svg") { self.named(&self.kindle.head.decode(raw)).into_bytes() } else { raw.to_vec() });
        }
        let text = self.page(bare.strip_prefix("part")?.parse().ok()?)?;
        // A drawing around a picture is put where it is shown.
        let text = DRAWN.replace_all(&text, |c: &Captures| {
            let svg = base32(&c[1]).and_then(|id| self.flow(id as usize)).map(|raw| self.kindle.head.decode(raw)).unwrap_or_default();
            match svg.find("<svg").filter(|_| svg.contains("<image")) {
                Some(at) => svg[at..].to_owned(),
                None => c[0].to_owned(),
            }
        });
        Some(self.named(&text).into_bytes())
    }
}

fn newer(kindle: Kindle) -> Result<Made> {
    let bad = || "This Kindle book's pages can't be put together".to_owned();
    let text = kindle.text()?;
    let mut flows = Vec::new();
    if let Ok(fdst) = kindle.records.get(kindle.base + kindle.head.fdst as usize) && fdst.get(..4) == Some(b"FDST") {
        flows = (0..u32_at(&fdst, 8).unwrap_or(0) as usize).map_while(|i| Some((u32_at(&fdst, 12 + i * 8)? as usize, u32_at(&fdst, 16 + i * 8)? as usize))).collect();
    }
    let (skeletons, _) = kindle.index(kindle.head.skel)?;
    let (fragments, _) = kindle.index(kindle.head.frag)?;
    let get = |map: &BTreeMap<u8, Vec<u32>>, tag: u8, i: usize| map.get(&tag).and_then(|v| v.get(i)).copied();
    let mut all = fragments.iter().map(|(name, map)| {
        let insert = name.trim().parse().ok()?;
        Some(Fragment { insert, index: get(map, 4, 0)?, offset: get(map, 6, 0)? as usize, length: get(map, 6, 1)? as usize })
    });
    let mut pages = Vec::new();
    for (_, map) in &skeletons {
        let count = get(map, 1, 0).ok_or_else(bad)? as usize;
        let fragments = all.by_ref().take(count).collect::<Option<Vec<_>>>().ok_or_else(bad)?;
        pages.push(Page { offset: get(map, 6, 0).ok_or_else(bad)? as usize, length: get(map, 6, 1).ok_or_else(bad)? as usize, fragments });
    }
    let book = Newer { kindle, text, flows, pages };
    let mut toc = Vec::new();
    if book.kindle.head.ncx != NONE && let Ok((entries, names)) = book.kindle.index(book.kindle.head.ncx) {
        contents(&book, &entries, &names, None, 0, &mut toc);
    }
    let spine = (0..book.pages.len()).map(|i| {
        let page = &book.pages[i];
        // As foliate-js: it is HTML if it isn't good XHTML.
        let xhtml = book.page(i).is_some_and(|t| {
            let options = roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() };
            roxmltree::Document::parse_with_options(t.trim_start(), options).is_ok_and(|d| d.root_element().tag_name().namespace().is_some())
        });
        MadeItem { path: format!("part{i:04}.xhtml"), xhtml, size: if page.fragments.is_empty() { 0 } else { page.size() as u64 } }
    }).collect();
    let (metadata, cover) = (book.kindle.metadata(), book.kindle.cover().map(|_| "cover".to_owned()));
    Ok(Made { metadata, spine, toc, cover, kind: Kind::Epub, read: Box::new(move |path| book.read(path)) })
}

fn contents(book: &Newer, entries: &Entries, names: &HashMap<u32, String>, of: Option<u32>, depth: usize, out: &mut Vec<TocItem>) {
    let get = |map: &BTreeMap<u8, Vec<u32>>, tag: u8| map.get(&tag).and_then(|v| v.first()).copied();
    for (i, (_, map)) in entries.iter().enumerate() {
        let here = match of { Some(parent) => get(map, 21) == Some(parent), None => get(map, 4) == Some(0) };
        if !here || depth > 16 {
            continue;
        }
        let place = map.get(&6).and_then(|p| book.place(*p.first()?, *p.get(1)? as usize));
        if let Some((section, fragment)) = place {
            let label = get(map, 3).and_then(|n| names.get(&n)).map(|l| unescape(l)).unwrap_or_default();
            out.push(TocItem { label: label.split_whitespace().collect::<Vec<_>>().join(" "), section, fragment, depth });
        }
        if get(map, 22).is_some() {
            contents(book, entries, names, Some(i as u32), depth + 1, out);
        }
    }
}
