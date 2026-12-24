//! Opens, lays out, paints and annotates EPUBs and PDFs with no browser and no JavaScript, and
//! keeps the reader's library the same as in Readest's cloud.
pub mod cfi;
pub mod cloud;
pub mod epub;
pub mod library;
pub mod pdf;
pub mod reader;
pub mod search;
pub mod section;
pub mod shelf;
pub mod style;
pub mod sync;

pub type Result<T> = std::result::Result<T, String>;
