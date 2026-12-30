//! Opens, lays out, paints and annotates EPUBs and PDFs with no browser and no JavaScript, and
//! keeps the reader's library the same as in Readest's cloud.
pub mod abs;
pub mod anki;
pub mod audiobook;
pub mod bilingual;
pub mod book_data;
pub mod bookshelves;
pub mod cfi;
pub mod chinese;
pub mod chat;
pub mod cloud;
pub mod dictionary;
pub mod css;
mod dom;
pub mod edits;
pub mod epub;
pub mod feeds;
pub mod flash;
pub mod flow;
pub mod folders;
pub mod fonts;
pub mod formats;
pub mod footnote;
pub mod homes;
pub mod inbox;
pub mod ink;
pub mod keep;
pub mod kosync;
pub mod languages;
pub mod folder;
pub mod lens;
pub mod library;
pub mod links;
pub mod marked;
mod maths;
pub mod nearby;
pub mod novel;
pub mod obsidian;
pub mod opds;
pub mod passing;
pub mod pdf;
mod prepare;
pub mod proofread;
pub mod quote;
pub mod reader;
pub mod readwise;
pub mod replica;
pub mod ruler;
pub mod search;
pub mod section;
pub mod services;
pub mod shared;
pub mod sheet;
pub mod shelf;
pub mod speech;
pub mod stats;
pub mod style;
pub mod sync;
mod tint;
pub mod trackers;
pub mod translate;
pub mod turn;
pub mod vocabulary;
pub mod browsed;
pub mod updates;
pub mod web;
pub mod xray;
mod xpointer;

pub type Result<T> = std::result::Result<T, String>;

/// Whether this is a phone or a tablet, where Readest starts with other settings and has larger letters.
/// `READEST_NATIVE_PHONE` makes any computer one, to look at that.
pub fn phone() -> bool {
    static PHONE: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| cfg!(any(target_os = "android", target_os = "ios")) || std::env::var_os("READEST_NATIVE_PHONE").is_some());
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

/// What other threads do meanwhile, beside the frames of desktop/src/sweep.rs: printed with READEST_NATIVE_FRAMES=1, or kept for a report.
#[cfg(feature = "report")]
pub mod timeline {
    use std::{sync::{Mutex, atomic::{AtomicU8, Ordering::Relaxed}}, time::Instant};

    const PRINTED: u8 = 1;
    const KEPT: u8 = 2;
    static ON: AtomicU8 = AtomicU8::new(0);
    static SINCE: Mutex<Option<(Instant, Vec<String>)>> = Mutex::new(None);

    pub fn on() -> bool {
        ON.load(Relaxed) != 0
    }

    pub fn begin(at: Instant, keeps: bool) {
        *SINCE.lock().unwrap_or_else(|e| e.into_inner()) = Some((at, Vec::new()));
        ON.store(if keeps { KEPT } else if std::env::var_os("READEST_NATIVE_FRAMES").is_some() { PRINTED } else { 0 }, Relaxed);
    }

    /// What was kept, and no more of it.
    pub fn end() -> Vec<String> {
        ON.store(0, Relaxed);
        SINCE.lock().unwrap_or_else(|e| e.into_inner()).take().map_or_else(Vec::new, |s| s.1)
    }

    pub fn did(what: std::fmt::Arguments, from: Instant) {
        let (on, now) = (ON.load(Relaxed), Instant::now());
        if on == 0 || on == KEPT && (now - from).as_secs_f64() < 0.0003 {
            return;
        }
        if let Some((since, kept)) = &mut *SINCE.lock().unwrap_or_else(|e| e.into_inner()) {
            let ms = |t: Instant| t.saturating_duration_since(*since).as_secs_f64() * 1000.;
            let line = format!("      {:7.1} to {:7.1}  [{}] {what}", ms(from), ms(now), std::thread::current().name().unwrap_or("?"));
            if on == KEPT { kept.push(line) } else { eprintln!("{line}") }
        }
    }
}

/// Notes down how long something took, for the profiler and reports alone.
#[macro_export]
macro_rules! timed {
    ($what:expr, $($says:tt)*) => {{
        #[cfg(feature = "report")]
        let from = std::time::Instant::now();
        let out = $what;
        #[cfg(feature = "report")]
        $crate::timeline::did(format_args!($($says)*), from);
        out
    }};
}

/// Before anything else is started.
pub fn begin() {
    give_way();
    // Those that share the work of a chapter are started now: later they would be by the thread that reads it.
    let _ = rayon::ThreadPoolBuilder::new().build_global();
}

/// How many pixels a picture has across and down, seen as `picture` gives it.
pub fn picture_size(file: &[u8]) -> Option<(u32, u32)> {
    use image::{ImageDecoder, metadata::Orientation::*};
    let mut found = image::ImageReader::new(std::io::Cursor::new(file)).with_guessed_format().ok()?.into_decoder().ok()?;
    let (w, h) = found.dimensions();
    Some(if matches!(found.orientation(), Ok(Rotate90 | Rotate270 | Rotate90FlipH | Rotate270FlipH)) { (h, w) } else { (w, h) })
}

/// A picture, turned the way its EXIF says, as browsers do: a phone's photos lie on their side otherwise.
pub fn picture(file: &[u8]) -> Option<image::DynamicImage> {
    use image::ImageDecoder;
    let mut found = image::ImageReader::new(std::io::Cursor::new(file)).with_guessed_format().ok()?.into_decoder().ok()?;
    let way = found.orientation().unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut picture = image::DynamicImage::from_decoder(found).ok()?;
    picture.apply_orientation(way);
    Some(picture)
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_photo_on_its_side_is_seen_upright() {
        let photo = image::RgbImage::from_fn(12, 8, |x, _| image::Rgb(if x < 6 { [220, 20, 20] } else { [20, 20, 220] }));
        let mut file = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut file).encode_image(&photo).unwrap();
        // "Turn me a quarter to the right."
        file.splice(2..2, *b"\xff\xe1\x00\x22Exif\0\0II*\0\x08\0\0\0\x01\0\x12\x01\x03\0\x01\0\0\0\x06\0\0\0\0\0\0\0");
        assert_eq!(super::picture_size(&file), Some((8, 12)));
        let seen = super::picture(&file).unwrap().into_rgb8();
        assert!(seen.dimensions() == (8, 12) && seen.get_pixel(4, 1)[0] > 150 && seen.get_pixel(4, 10)[2] > 150);
    }
}
