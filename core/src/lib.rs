//! Opens, lays out, paints and annotates EPUBs and PDFs with no browser and no JavaScript, and
//! keeps the reader's library the same as in Readest's cloud.
pub mod bilingual;
pub mod bookshelves;
pub mod cfi;
pub mod chinese;
pub mod cloud;
pub mod dictionary;
mod dom;
pub mod edits;
pub mod epub;
pub mod feeds;
pub mod flash;
pub mod folders;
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
pub mod quote;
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
pub mod vocabulary;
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
