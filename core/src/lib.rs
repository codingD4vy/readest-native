//! Opens, lays out, paints and annotates EPUBs and PDFs with no browser and no JavaScript, and
//! keeps the reader's library the same as in Readest's cloud.
pub mod bookshelves;
pub mod cfi;
pub mod cloud;
pub mod dictionary;
mod dom;
pub mod epub;
pub mod flash;
pub mod fonts;
pub mod footnote;
pub mod ink;
pub mod keep;
pub mod kosync;
pub mod library;
pub mod marked;
pub mod opds;
pub mod pdf;
mod prepare;
pub mod proofread;
pub mod reader;
pub mod readwise;
pub mod replica;
pub mod ruler;
pub mod search;
pub mod section;
pub mod sheet;
pub mod shelf;
pub mod speech;
pub mod stats;
pub mod style;
pub mod sync;
mod tint;
pub mod translate;
pub mod turn;
pub mod web;
mod xpointer;

pub type Result<T> = std::result::Result<T, String>;
