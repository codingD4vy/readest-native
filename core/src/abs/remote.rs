//! A file on a server that is read as if it were here: piece by piece, where the server gives pieces.

use crate::web::Answer;
use std::{io::{self, Read, Seek, SeekFrom}, sync::Arc};
use symphonia::core::io::MediaSource;

const PIECE: u64 = 512 << 10;

pub struct Remote {
    /// Asks for these bytes, as a Range header says it.
    ask: Arc<dyn Fn(&str) -> Answer + Send + Sync>,
    all: u64,
    at: u64,
    /// What is here of it, and from where on.
    some: (u64, Vec<u8>),
}

impl Remote {
    pub fn open(ask: Arc<dyn Fn(&str) -> Answer + Send + Sync>) -> Result<Self, String> {
        let mut new = Self { ask, all: 0, at: 0, some: (0, Vec::new()) };
        new.fetch(0)?;
        Ok(new)
    }

    fn fetch(&mut self, from: u64) -> Result<(), String> {
        let range = format!("bytes={from}-{}", from + PIECE - 1);
        let mut got = (self.ask)(&range)?;
        // "bytes 0-524287/104857600"
        if !(200..300).contains(&got.status().as_u16()) {
            return Err(format!("The server answered with status {}", got.status().as_u16()));
        }
        let whole = got.headers().get("content-range").and_then(|v| v.to_str().ok()?.rsplit_once('/')?.1.parse::<u64>().ok());
        // ponytail: one that gives no pieces is held in memory whole; a file once such a server turns up.
        let bytes = got.body_mut().with_config().limit(2 << 30).read_to_vec().map_err(|e| e.to_string())?;
        self.all = whole.unwrap_or(bytes.len() as u64);
        self.some = (if whole.is_some() { from } else { 0 }, bytes);
        Ok(())
    }
}

impl Read for Remote {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.all {
            return Ok(0);
        }
        if self.at < self.some.0 || self.at >= self.some.0 + self.some.1.len() as u64 {
            self.fetch(self.at).map_err(io::Error::other)?;
        }
        let from = (self.at - self.some.0) as usize;
        let n = self.some.1.get(from..).map_or(0, |s| s.len()).min(out.len());
        out[..n].copy_from_slice(&self.some.1[from..from + n]);
        self.at += n as u64;
        Ok(n)
    }
}

impl Seek for Remote {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let to = match to { SeekFrom::Start(n) => n as i64, SeekFrom::End(n) => self.all as i64 + n, SeekFrom::Current(n) => self.at as i64 + n };
        self.at = u64::try_from(to).map_err(io::Error::other)?;
        Ok(self.at)
    }
}

impl MediaSource for Remote {
    fn is_seekable(&self) -> bool {
        true
    }

    fn byte_len(&self) -> Option<u64> {
        Some(self.all)
    }
}
