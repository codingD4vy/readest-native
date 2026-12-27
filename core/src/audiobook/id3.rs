//! What an MP3 says of itself: its name, whose it is, the cover, and the chapters (ID3v2 and its chapter frames).

use super::{About, num};
use std::{fs::File, io::Read, path::Path};

/// A length of which each byte has seven bits.
fn seven(of: &[u8], at: usize) -> Option<usize> {
    Some(of.get(at..at + 4)?.iter().fold(0, |n, b| n << 7 | (*b & 0x7f) as usize))
}

fn words(of: &[u8]) -> String {
    let wide = |of: &[u8], join: fn([u8; 2]) -> u16| String::from_utf16_lossy(&of.chunks_exact(2).map(|c| join([c[0], c[1]])).collect::<Vec<_>>());
    let text = match of {
        [1, 0xff, 0xfe, rest @ ..] => wide(rest, u16::from_le_bytes),
        [1, 0xfe, 0xff, rest @ ..] | [2, rest @ ..] => wide(rest, u16::from_be_bytes),
        [3, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        [_, rest @ ..] => rest.iter().map(|b| *b as char).collect(),
        [] => String::new(),
    };
    // Several are apart by a zero: the first is meant.
    text.split('\0').next().unwrap_or_default().trim().to_owned()
}

/// The frames in it: what each is, and what is in it. The second version has shorter names.
fn frames(mut of: &[u8], version: u8) -> Vec<(&[u8], &[u8])> {
    let (name, head) = if version == 2 { (3, 6) } else { (4, 10) };
    let mut all = Vec::new();
    while let Some(id) = of.get(..name).filter(|id| id[0] != 0) {
        let Some(size) = (match version { 2 => num(of, 3, 3).map(|n| n as usize), 4 => seven(of, 4), _ => num(of, 4, 4).map(|n| n as usize) }) else { break };
        let Some(inside) = of.get(head..head + size) else { break };
        all.push((id, inside));
        of = &of[head + size..];
    }
    all
}

/// The picture in a frame, after its kind and its name.
fn picture(of: &[u8], version: u8) -> Option<Vec<u8>> {
    let encoding = *of.first()?;
    let kind = if version == 2 { 4 } else { of.iter().skip(1).position(|b| *b == 0)? + 2 };
    let named = of.get(kind + 1..)?;
    let data = if matches!(encoding, 1 | 2) { named.chunks_exact(2).position(|c| c == [0, 0])? * 2 + 2 } else { named.iter().position(|b| *b == 0)? + 1 };
    Some(named.get(data..)?.to_vec()).filter(|d| !d.is_empty())
}

/// All but the length; the chapters as they begin.
pub fn about(path: &Path) -> Option<(About, Vec<(f64, String)>)> {
    let mut file = File::open(path).ok()?;
    let mut head = [0; 10];
    file.read_exact(&mut head).ok()?;
    if &head[..3] != b"ID3" {
        return None;
    }
    let (version, flags) = (head[3], head[5]);
    let mut all = Vec::new();
    file.take(seven(&head, 6)? as u64).read_to_end(&mut all).ok()?;
    if flags & 0x80 != 0 && version < 4 {
        // A zero after each 255 is only there for old players.
        let mut was = 0;
        all.retain(|b| std::mem::replace(&mut was, *b) != 0xff || *b != 0);
    }
    let skip = if flags & 0x40 == 0 { 0 } else if version == 4 { seven(&all, 0)? } else { num(&all, 0, 4)? as usize + 4 };
    let frames = |of| frames(of, version);
    let top = frames(all.get(skip..)?);
    let text = |names: [&[u8]; 2]| top.iter().find(|f| names.contains(&f.0)).map(|f| words(f.1)).unwrap_or_default();
    let mut chapters: Vec<(f64, String)> = top.iter().filter(|f| f.0 == b"CHAP").filter_map(|f| {
        let at = f.1.iter().position(|b| *b == 0)? + 1;
        let title = f.1.get(at + 16..).and_then(|more| frames(more).into_iter().find(|f| f.0 == b"TIT2")).map(|f| words(f.1)).unwrap_or_default();
        Some((num(f.1, at, 4)? as f64 / 1000.0, title))
    }).collect();
    chapters.sort_by(|a, b| a.0.total_cmp(&b.0));
    let said = About { title: text([b"TIT2", b"TT2"]), author: text([b"TPE1", b"TP1"]), cover: top.iter().find(|f| [&b"APIC"[..], b"PIC"].contains(&f.0)).and_then(|f| picture(f.1, version)), ..About::default() };
    Some((said, chapters))
}

#[test]
fn an_mp3_says_what_it_is() {
    let frame = |id: &str, inside: &[u8]| [id.as_bytes(), &(inside.len() as u32).to_be_bytes(), &[0, 0], inside].concat();
    let chapter = |id: &str, from: u32, name: &str| frame("CHAP", &[id.as_bytes(), &[0], &from.to_be_bytes()[..], &[0; 12], &frame("TIT2", &[&[3], name.as_bytes()].concat())].concat());
    let title: Vec<u8> = [1, 0xff, 0xfe].into_iter().chain("Émile".encode_utf16().flat_map(u16::to_le_bytes)).collect();
    let body = [frame("TIT2", &title), frame("TPE1", b"\0Ann\0Bo"), frame("APIC", b"\0image/png\0\x03\0picture"), chapter("b", 60_000, "Two"), chapter("a", 0, "One"), vec![0; 20]].concat();
    let size = body.len();
    let file = std::env::temp_dir().join(format!("readest-id3-{}.mp3", std::process::id()));
    std::fs::write(&file, [b"ID3\x03\0\0", &[0, 0, (size >> 7) as u8, (size & 0x7f) as u8][..], &body].concat()).unwrap();
    let (said, chapters) = about(&file).unwrap();
    std::fs::remove_file(file).unwrap();
    assert_eq!((&*said.title, &*said.author, said.cover.as_deref()), ("Émile", "Ann", Some(&b"picture"[..])));
    assert_eq!(chapters, [(0.0, "One".into()), (60.0, "Two".into())]);
}
