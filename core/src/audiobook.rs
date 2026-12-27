//! Audiobooks: what an M4B says of itself (Readest's services/audiobook), and what plays one.

pub mod player;

use crate::Result;
use std::{fs::File, io::{Read, Seek, SeekFrom}, path::Path};

/// The buttons that skip go so far, in seconds.
pub const BACK: f64 = 15.0;
pub const ON: f64 = 30.0;
/// A file's description is never larger.
const MOST: u64 = 128 << 20;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chapter {
    pub title: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Debug, Default)]
pub struct About {
    pub title: String,
    pub author: String,
    pub cover: Option<Vec<u8>>,
    /// In seconds.
    pub duration: f64,
    pub chapters: Vec<Chapter>,
}

/// The boxes in a piece of an MP4: what each is, and what is in it.
fn boxes(mut all: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    std::iter::from_fn(move || {
        let (mut size, kind) = (num(all, 0, 4)? as usize, all.get(4..8)?);
        let mut head = 8;
        match size {
            0 => size = all.len(),
            1 => (size, head) = (num(all, 8, 8)? as usize, 16),
            _ => {}
        }
        let inside = all.get(head..size.min(all.len()))?;
        all = &all[size.min(all.len())..];
        Some((kind, inside))
    })
}

fn num(of: &[u8], at: usize, bytes: usize) -> Option<u64> {
    Some(of.get(at..at + bytes)?.iter().fold(0, |n, b| n << 8 | *b as u64))
}

fn find<'a>(of: &'a [u8], path: &[&[u8; 4]]) -> Option<&'a [u8]> {
    path.iter().try_fold(of, |of, name| boxes(of).find(|b| b.0 == *name).map(|b| b.1))
}

/// How many units make a second in a header, and how many of them it lasts.
fn times(head: &[u8]) -> Option<(f64, f64)> {
    let (at, long) = if *head.first()? == 1 { (20, 8) } else { (12, 4) };
    let units = num(head, at, 4)?.max(1) as f64;
    Some((units, num(head, at + 4, long)? as f64 / units))
}

fn words(bytes: &[u8]) -> String {
    let wide = |of: &[u8], join: fn([u8; 2]) -> u16| String::from_utf16_lossy(&of.chunks_exact(2).map(|c| join([c[0], c[1]])).collect::<Vec<_>>());
    match bytes {
        [0xfe, 0xff, rest @ ..] => wide(rest, u16::from_be_bytes),
        [0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }.trim_matches(['\0', ' ', '\n', '\r', '\t']).to_owned()
}

/// The chapters of the text track that another one names as such: when each begins, and its name.
fn told_in_track(moov: &[u8], read: &mut dyn FnMut(u64, usize) -> Option<Vec<u8>>) -> Option<Vec<(f64, String)>> {
    let tracks: Vec<&[u8]> = boxes(moov).filter(|b| b.0 == b"trak").map(|b| b.1).collect();
    let id = tracks.iter().find_map(|t| num(find(t, &[b"tref", b"chap"])?, 0, 4))?;
    let track = tracks.iter().find(|t| find(t, &[b"tkhd"]).is_some_and(|h| num(h, if h.first() == Some(&1) { 20 } else { 12 }, 4) == Some(id)))?;
    let units = times(find(track, &[b"mdia", b"mdhd"])?)?.0;
    let table = find(track, &[b"mdia", b"minf", b"stbl"])?;
    let list = |name: &[u8; 4]| find(table, &[name]);
    // How long each lasts,
    let stts = list(b"stts")?;
    let lasts = (0..num(stts, 4, 4)? as usize).filter_map(|i| Some((num(stts, 8 + i * 8, 4)?, num(stts, 12 + i * 8, 4)?))).flat_map(|(n, each)| std::iter::repeat_n(each, n.min(100_000) as usize));
    // how large it is,
    let stsz = list(b"stsz")?;
    let same = num(stsz, 4, 4)?;
    let size = |i: usize| if same > 0 { Some(same) } else { num(stsz, 12 + i * 4, 4) };
    // and where: in which piece of the file, after how many others.
    let (offsets, wide) = list(b"stco").map(|o| (o, 4)).or_else(|| Some((list(b"co64")?, 8)))?;
    let stsc = list(b"stsc")?;
    let runs: Vec<(u64, u64)> = (0..num(stsc, 4, 4)? as usize).filter_map(|i| Some((num(stsc, 8 + i * 12, 4)?, num(stsc, 12 + i * 12, 4)?))).collect();
    let mut places = Vec::new();
    for piece in 0..num(offsets, 4, 4)? as usize {
        let mut at = num(offsets, 8 + piece * wide, wide)?;
        let many = runs.iter().rev().find(|r| r.0 <= piece as u64 + 1)?.1;
        for _ in 0..many {
            let Some(size) = size(places.len()).filter(|_| places.len() < num(stsz, 8, 4).unwrap_or(0) as usize) else { break };
            places.push((at, size));
            at += size;
        }
    }
    let mut begins = 0;
    let all: Vec<_> = lasts.zip(places).filter_map(|(lasts, (at, size))| {
        let start = begins as f64 / units;
        begins += lasts;
        let text = read(at, size.min(4096) as usize)?;
        let len = num(&text, 0, 2)? as usize;
        Some((start, words(text.get(2..(2 + len).min(text.len()))?)))
    }).collect();
    (!all.is_empty()).then_some(all)
}

/// Those that Nero's programs, and many since, write down in one list.
fn told_in_list(moov: &[u8]) -> Option<Vec<(f64, String)>> {
    let list = find(moov, &[b"udta", b"chpl"])?;
    let mut at = if *list.first()? > 0 { 9 } else { 5 };
    let all: Vec<_> = (0..*list.get(at - 1)?).map_while(|_| {
        let (start, len) = (num(list, at, 8)? as f64 / 1e7, num(list, at + 8, 1)? as usize);
        let name = words(list.get(at + 9..at + 9 + len)?);
        at += 9 + len;
        Some((start, name))
    }).collect();
    (!all.is_empty()).then_some(all)
}

/// Each ends where the next begins; one that has no length isn't one. Without any the whole is one.
pub fn chapters(told: Vec<(f64, String)>, duration: f64, title: &str) -> Vec<Chapter> {
    let starts: Vec<f64> = told.iter().map(|c| c.0).chain([duration]).collect();
    let all: Vec<_> = told.into_iter().enumerate().filter_map(|(i, (start, title))| {
        let end = starts[i + 1].min(duration);
        let title = if title.is_empty() { format!("Chapter {}", i + 1) } else { title };
        (end > start).then_some(Chapter { title, start, end })
    }).collect();
    if all.is_empty() { vec![Chapter { title: title.to_owned(), start: 0.0, end: duration }] } else { all }
}

/// The same of a recording that needn't be an M4B: one that is no MP4 is one chapter without a name.
// ponytail: chapters and titles in an MP3's tags aren't read; files of a book are mostly one for each chapter.
pub fn about_any(path: &Path) -> Result<About> {
    let ending = path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    if ["m4b", "m4a", "mp4"].contains(&&*ending) {
        return about(path);
    }
    let file = File::open(path).map_err(|e| format!("Can't read {}: {e}", path.display()))?;
    let duration = player::Reel::open(Box::new(file), &ending)?.lasts().filter(|d| *d > 0.0).ok_or_else(|| format!("Could not determine the duration of {}", path.display()))?;
    Ok(About { duration, chapters: chapters(Vec::new(), duration, ""), ..About::default() })
}

pub fn about(path: &Path) -> Result<About> {
    let bad = |e: std::io::Error| format!("Can't read {}: {e}", path.display());
    let mut file = File::open(path).map_err(bad)?;
    let all = file.metadata().map_err(bad)?.len();
    let (mut at, mut moov) = (0, None);
    while at + 8 <= all && moov.is_none() {
        let mut head = [0; 16];
        file.seek(SeekFrom::Start(at)).map_err(bad)?;
        let got = file.read(&mut head).map_err(bad)?;
        let (short, long) = (num(&head, 0, 4).unwrap_or(0), num(&head, 8, 8).unwrap_or(0));
        let (size, skip) = match short { 0 => (all - at, 8), 1 if got == 16 => (long, 16), n => (n, 8) };
        if &head[4..8] == b"moov" {
            let mut bytes = Vec::new();
            file.seek(SeekFrom::Start(at + skip)).map_err(bad)?;
            file.by_ref().take(size.saturating_sub(skip).min(MOST)).read_to_end(&mut bytes).map_err(bad)?;
            moov = Some(bytes);
        }
        at = at.saturating_add(size.max(8));
    }
    let moov = moov.ok_or("This isn't an audiobook, or it is damaged")?;
    let duration = find(&moov, &[b"mvhd"]).and_then(times).map_or(0.0, |t| t.1);
    if duration <= 0.0 {
        return Err("Could not determine the duration of this audiobook".into());
    }
    let tags = find(&moov, &[b"udta", b"meta"]).and_then(|m| find(m.get(4..)?, &[b"ilst"])).unwrap_or_default();
    let tag = |name: &[u8; 4]| find(tags, &[name, b"data"]).and_then(|d| d.get(8..)).filter(|d| !d.is_empty());
    let text = |names: [&[u8; 4]; 2]| names.iter().filter_map(|n| tag(n)).map(words).find(|t| !t.is_empty()).unwrap_or_default();
    let name = tag(b"\xa9nam").map(words).unwrap_or_default();
    let told = told_in_track(&moov, &mut |at, size| {
        let mut bytes = vec![0; size];
        file.seek(SeekFrom::Start(at)).ok()?;
        file.read_exact(&mut bytes).ok()?;
        Some(bytes)
    }).or_else(|| told_in_list(&moov)).unwrap_or_default();
    let title = text([b"\xa9alb", b"\xa9nam"]);
    Ok(About {
        chapters: chapters(told, duration, if name.is_empty() { &title } else { &name }),
        title, author: text([b"\xa9ART", b"aART"]), cover: tag(b"covr").map(<[u8]>::to_vec), duration,
    })
}

/// How long an audiobook is, or how much of it is left, as the shelf says it (Readest's BookItem.tsx).
pub fn length(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    match (s / 3600, s % 3600 / 60) {
        (0, 0) => format!("{s}s"),
        (0, m) => format!("{m}m"),
        (h, m) => format!("{h}h {m}m"),
    }
}

/// Where "next" goes: the beginnings of chapters, or of tracks where there are none.
pub fn next(starts: &[f64], at: f64) -> Option<f64> {
    starts.iter().copied().find(|s| *s > at)
}

/// And "previous": to the beginning of this one, or of the one before within its first three seconds.
pub fn previous(starts: &[f64], at: f64) -> f64 {
    let passed: Vec<f64> = starts.iter().copied().filter(|s| *s <= at).collect();
    let here = passed.last().copied().unwrap_or(0.0);
    if at - here > 3.0 { here } else { passed.iter().rev().nth(1).copied().unwrap_or(0.0) }
}

#[cfg(test)]
pub(crate) fn an_m4b(track: bool) -> Vec<u8> {
    fn made(kind: &[u8; 4], inside: &[u8]) -> Vec<u8> {
        [&(inside.len() as u32 + 8).to_be_bytes(), &kind[..], inside].concat()
    }
    let u = |all: &[u32]| all.iter().flat_map(|n| n.to_be_bytes()).collect::<Vec<u8>>();
    let tag = |name: &[u8; 4], text: &str| made(name, &made(b"data", &[&u(&[1, 0]), text.as_bytes()].concat()));
    let samples = [b"\0\x03One".to_vec(), b"\0\x06\xfe\xff\0T\0o".to_vec()];
    let ftyp = made(b"ftyp", b"M4B ");
    let data = made(b"mdat", &samples.concat());
    let at = ftyp.len() as u32 + 8;
    let text = made(b"trak", &[made(b"tkhd", &u(&[0, 0, 0, 2])), made(b"mdia", &[made(b"mdhd", &u(&[0, 0, 0, 1000, 90_000])), made(b"minf", &made(b"stbl", &[
        made(b"stts", &u(&[0, 2, 1, 60_000, 1, 30_000])), made(b"stsz", &u(&[0, 0, 2, 5, 8])), made(b"stsc", &u(&[0, 1, 1, 2, 1])), made(b"stco", &u(&[0, 1, at])),
    ].concat()))].concat())].concat());
    let sound = made(b"trak", &[made(b"tkhd", &u(&[0, 0, 0, 1])), made(b"tref", &made(b"chap", &u(&[2])))].concat());
    let list = made(b"chpl", &[&[1, 0, 0, 0, 0, 0, 0, 0, 2][..], &0u64.to_be_bytes(), b"\x01A", &300_000_000u64.to_be_bytes(), b"\x00"].concat());
    let tags = made(b"meta", &[u(&[0]), made(b"ilst", &[tag(b"\xa9alb", "A Book"), tag(b"\xa9nam", "Part"), tag(b"\xa9ART", "Someone")].concat())].concat());
    let head = made(b"mvhd", &u(&[0, 0, 0, 1000, 90_000]));
    let moov = made(b"moov", &[head, if track { [sound, text].concat() } else { Vec::new() }, made(b"udta", &[list, tags].concat())].concat());
    [ftyp, data, moov].concat()
}

#[test]
fn an_audiobook_says_what_it_is() {
    let dir = std::env::temp_dir().join(format!("readest-m4b-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let told = |track| {
        std::fs::write(dir.join("a.m4b"), an_m4b(track)).unwrap();
        let a = about(&dir.join("a.m4b")).unwrap();
        assert_eq!((&*a.title, &*a.author, a.duration), ("A Book", "Someone", 90.0));
        a.chapters.iter().map(|c| (c.title.clone(), c.start, c.end)).collect::<Vec<_>>()
    };
    assert_eq!(told(true), [("One".into(), 0.0, 60.0), ("To".into(), 60.0, 90.0)]);
    assert_eq!(told(false), [("A".into(), 0.0, 30.0), ("Chapter 2".into(), 30.0, 90.0)]);
    std::fs::remove_dir_all(dir).unwrap();
    let starts = [0.0, 60.0, 90.0];
    assert_eq!((next(&starts, 60.0), next(&starts, 95.0), previous(&starts, 62.0), previous(&starts, 64.0), previous(&starts, 1.0)), (Some(90.0), None, 0.0, 60.0, 0.0));
    assert_eq!([length(35.0), length(475.0), length(28_500.0)], ["35s", "7m", "7h 55m"]);
}
