//! The file a dictionary's texts are in, compressed or not: `.dict` and `.dict.dz`, which is a gzip
//! that was made in pieces, so that one can be read without those before it.

use crate::Result;
use flate2::{Decompress, FlushDecompress, read::MultiGzDecoder};
use memmap2::Mmap;
use std::{fs::File, io::Read, path::Path};

pub enum Body {
    Plain(Mmap),
    /// How much is in a piece, and where each of them is in the file.
    Pieces(Mmap, usize, Vec<(usize, usize)>),
    /// A gzip like any other.
    Whole(Vec<u8>),
}

pub fn map(path: &Path) -> Result<Mmap> {
    let file = File::open(path).map_err(|e| format!("Can't open {}: {e}", path.display()))?;
    // Safety: the file is the app's own copy, which nothing changes while the app runs.
    unsafe { Mmap::map(&file) }.map_err(|e| e.to_string())
}

impl Body {
    pub fn open(path: &Path) -> Result<Self> {
        let file = map(path)?;
        if !file.starts_with(&[0x1f, 0x8b]) {
            return Ok(Self::Plain(file));
        }
        if let Some((piece, all)) = pieces(&file) {
            return Ok(Self::Pieces(file, piece, all));
        }
        let mut all = Vec::new();
        MultiGzDecoder::new(&file[..]).read_to_end(&mut all).map_err(|e| e.to_string())?;
        Ok(Self::Whole(all))
    }

    pub fn read(&self, from: usize, size: usize) -> Result<Vec<u8>> {
        let to = from.checked_add(size).ok_or("damaged")?;
        match self {
            Self::Plain(file) => Ok(file.get(from..to).ok_or("damaged")?.to_vec()),
            Self::Whole(all) => Ok(all.get(from..to).ok_or("damaged")?.to_vec()),
            Self::Pieces(file, piece, all) => {
                let first = from / piece;
                let mut out = Vec::new();
                for &(at, long) in all.get(first..to.div_ceil(*piece).max(first)).ok_or("damaged")? {
                    let mut one = Vec::with_capacity(*piece);
                    Decompress::new(false).decompress_vec(file.get(at..at + long).ok_or("damaged")?, &mut one, FlushDecompress::Sync).map_err(|e| e.to_string())?;
                    out.extend(one);
                }
                let skip = from - first * piece;
                Ok(out.get(skip..skip + size).ok_or("damaged")?.to_vec())
            }
        }
    }
}

/// From a gzip's extra field `RA`.
fn pieces(file: &[u8]) -> Option<(usize, Vec<(usize, usize)>)> {
    let flags = *file.get(3)?;
    let short = |at: usize| Some(usize::from(u16::from_le_bytes([*file.get(at)?, *file.get(at + 1)?])));
    if flags & 4 == 0 {
        return None;
    }
    let (mut at, end) = (12, 12 + short(10)?);
    let mut sizes = None;
    while at + 4 <= end {
        let long = short(at + 2)?;
        if file.get(at..at + 2)? == b"RA" {
            let (piece, count) = (short(at + 6)?, short(at + 8)?);
            sizes = Some((piece, (0..count).map(|i| short(at + 10 + 2 * i)).collect::<Option<Vec<_>>>()?));
        }
        at += 4 + long;
    }
    let (piece, sizes) = sizes.filter(|s| s.0 > 0)?;
    // The file's name, a comment, a checksum.
    at = end;
    for flag in [8, 16] {
        if flags & flag != 0 {
            at += file.get(at..)?.iter().position(|&b| b == 0)? + 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    let place = |s| {
        at += s;
        (at - s, s)
    };
    Some((piece, sizes.into_iter().map(place).collect()))
}
