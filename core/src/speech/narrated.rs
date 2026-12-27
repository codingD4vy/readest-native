//! A book's own narrator: the recording that EPUB 3's Media Overlays bring along, which say of each piece of the text what part
//! of a sound file it is (Readest's services/tts/mediaOverlay).

use super::sound;
use crate::epub::{Book, resolve};
use roxmltree::{Document, Node};
use std::{io::Cursor, path::PathBuf, sync::Arc};

/// The narrator among the voices, by Readest's name for it.
pub const NARRATOR: &str = "media-overlay";

/// A piece of the text, by the id of its element, and the sound of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub id: String,
    pub path: String,
    pub from: f64,
    pub to: f64,
}

/// Part of a sound file in a book.
#[derive(Clone, Debug, PartialEq)]
pub struct Cut {
    pub book: Arc<PathBuf>,
    pub path: Arc<str>,
    pub from: f64,
    pub to: f64,
    /// Or it is of a recording that the book is paired with.
    pub of: Option<Arc<crate::audiobook::player::Recording>>,
}

/// `hh:mm:ss.mmm`, `mm:ss.mmm`, or a number of hours, minutes, seconds or milliseconds.
fn clock(text: &str) -> Option<f64> {
    let text = text.trim();
    if text.contains(':') {
        let parts: Vec<f64> = text.split(':').map(|p| p.parse().ok()).collect::<Option<_>>()?;
        return matches!(parts.len(), 2 | 3).then(|| parts.iter().fold(0.0, |all, p| all * 60.0 + p));
    }
    let (number, unit) = text.split_at(text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len()));
    Some(number.parse::<f64>().ok()? * match unit { "h" => 3600.0, "min" => 60.0, "" | "s" => 1.0, "ms" => 0.001, _ => return None })
}

/// What the SMIL file at this path pairs, in the order it is read.
pub fn pieces(smil: &str, at: &str) -> Vec<Piece> {
    let Ok(doc) = Document::parse_with_options(smil, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }) else { return Vec::new() };
    let one = |n: Node| {
        let child = |name: &str| n.children().find(|c| c.tag_name().name() == name);
        let (text, audio) = (child("text")?, child("audio")?);
        let id = resolve(at, text.attribute("src")?).1?;
        let from = audio.attribute("clipBegin").and_then(clock).unwrap_or(0.0);
        let to = audio.attribute("clipEnd").and_then(clock).filter(|to| *to > from)?;
        Some(Piece { id, path: resolve(at, audio.attribute("src")?).0, from, to })
    };
    doc.descendants().filter(|n| n.tag_name().name() == "par").filter_map(one).collect()
}

/// The sound file that was needed last, and the book it is from.
#[derive(Default)]
pub struct Tape {
    book: Option<(Arc<PathBuf>, Book)>,
    file: Option<(Arc<str>, Arc<[u8]>)>,
    paired: crate::audiobook::player::Cutter,
}

impl Tape {
    /// The samples of a part, and how many there are to a second.
    pub fn play(&mut self, cut: &Cut) -> Result<(Vec<f32>, u32), String> {
        if cut.of.is_some() {
            return super::paired::play(&mut self.paired, cut);
        }
        if self.book.as_ref().is_none_or(|b| b.0 != cut.book) {
            (self.book, self.file) = (Some((cut.book.clone(), Book::open(&cut.book)?)), None);
        }
        if self.file.as_ref().is_none_or(|f| f.0 != cut.path) {
            let book = &self.book.as_ref().expect("just opened").1;
            self.file = Some((cut.path.clone(), book.read(&cut.path)?.into()));
        }
        sound::part(Cursor::new(self.file.as_ref().expect("just read").1.clone()), &cut.path, cut.from, cut.to)
    }
}

#[test]
fn what_is_read_is_paired_with_its_sound() {
    let smil = r#"<smil xmlns="http://www.w3.org/ns/SMIL"><body><seq><par><text src="../text/one%20a.xhtml#p1"/><audio src="../audio/1.mp3" clipBegin="0:01:02.5" clipEnd="63s"/></par>
        <seq><par><text src="../text/one%20a.xhtml#p2"/><audio src="../audio/1.mp3" clipBegin="63000ms" clipEnd="1.1min"/></par></seq>
        <par><text src="../text/one%20a.xhtml"/><audio src="../audio/1.mp3" clipEnd="5"/></par><par><text src="x#a"/><audio src="b" clipBegin="5" clipEnd="5"/></par></seq></body></smil>"#;
    let all = pieces(smil, "OPS/smil/one.smil");
    assert_eq!(all.iter().map(|p| (&*p.id, &*p.path, p.from, (p.to * 10.0).round())).collect::<Vec<_>>(), [("p1", "OPS/audio/1.mp3", 62.5, 630.0), ("p2", "OPS/audio/1.mp3", 63.0, 660.0)]);
    assert_eq!((clock("1:2:3"), clock("2h"), clock("a"), clock("1:2:3:4")), (Some(3723.0), Some(7200.0), None, None));
}
