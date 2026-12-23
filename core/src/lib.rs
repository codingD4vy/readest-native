//! Opens, lays out, paints and annotates EPUBs with no browser and no JavaScript.
pub mod cfi;
pub mod epub;
pub mod library;
pub mod section;

pub type Result<T> = std::result::Result<T, String>;
