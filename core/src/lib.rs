//! Opens, lays out, paints and annotates EPUBs and PDFs with no browser and no JavaScript, and
//! keeps the reader's library the same as in Readest's cloud.
pub mod bookshelves;
pub mod cfi;
pub mod cloud;
pub mod dictionary;
mod dom;
pub mod edits;
pub mod epub;
pub mod flash;
pub mod fonts;
pub mod formats;
pub mod footnote;
pub mod ink;
pub mod keep;
pub mod kosync;
pub mod library;
pub mod links;
pub mod marked;
pub mod opds;
pub mod passing;
pub mod pdf;
mod prepare;
pub mod proofread;
pub mod reader;
pub mod readwise;
pub mod replica;
pub mod ruler;
pub mod search;
pub mod section;
pub mod shared;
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

/// Whether this is a phone or a tablet, where Readest starts with other settings and has larger letters.
/// `READEST_NATIVE_PHONE` makes any computer one, to look at that.
pub fn phone() -> bool {
    static PHONE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| cfg!(target_os = "android") || std::env::var_os("READEST_NATIVE_PHONE").is_some());
    *PHONE
}

/// Android has the thread that draws go before others, and one that it starts would, too. What works for
/// longer than a frame gives way to it.
#[cfg(target_os = "android")]
pub fn give_way() {
    unsafe extern "C" {
        fn setpriority(which: i32, who: u32, to: i32) -> i32;
    }
    // SAFETY: a plain call about the thread itself.
    unsafe { setpriority(0, 0, 0) };
}
#[cfg(not(target_os = "android"))]
pub fn give_way() {}

/// Before anything else is started.
pub fn begin() {
    give_way();
    // Those that share the work of a chapter are started now: later they would be by the thread that reads it.
    let _ = rayon::ThreadPoolBuilder::new().build_global();
}
