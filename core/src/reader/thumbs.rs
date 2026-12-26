//! Small pictures of a PDF's or a comic's pages, for the contents. They stay in a folder, so that
//! each is painted once: Readest's utils/pageThumbnails.ts.

use super::*;
use crate::pdf::Look;
use std::{fs, path::Path};

/// The longer side of one, in pixels.
const SIZE: f32 = 256.0;

/// What a book of pages of a fixed size has.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sheets {
    pub pages: usize,
    /// The first one's width for its height.
    pub shape: f32,
    pub comic: bool,
}

impl Sheets {
    pub(super) fn of(pdf: &Pdf) -> Self {
        let (width, height) = pdf.size(0);
        Self { pages: pdf.pages(), shape: if pdf.is_comic() { 0.75 } else { width / height }, comic: pdf.is_comic() }
    }
}

/// From its file, or painted and put there.
pub(super) fn make(painter: &mut Painter, pdf: &Pdf, page: usize, file: &Path) -> Image {
    let kept = fs::read(file).ok().and_then(|f| image::load_from_memory_with_format(&f, image::ImageFormat::Jpeg).ok());
    if let Some(kept) = kept {
        let kept = kept.into_rgba8();
        return Image { width: kept.width(), height: kept.height(), opaque: true, pixels: kept.into_raw() };
    }
    let (width, height) = pdf.size(page);
    let image = painter.paint(page, SIZE / width.max(height), None, &Look::default());
    // Without it, it is painted another time.
    let _ = keep(&image, file);
    image
}

fn keep(image: &Image, file: &Path) -> std::io::Result<()> {
    let rgb: Vec<u8> = image.pixels.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    let mut out = Vec::new();
    let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90);
    image::ImageEncoder::write_image(encoder, &rgb, image.width, image.height, image::ExtendedColorType::Rgb8).map_err(std::io::Error::other)?;
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    fs::write(file, out)
}

impl<P: Clone> Reader<'_, P> {
    /// Has the next one made that is wanted, one at a time: the pages to read come first.
    pub(super) fn order_thumb(&mut self) -> bool {
        if self.painting.thumbs {
            return false;
        }
        let Some((folder, page)) = self.thumbs.1.pop_front().map(|page| (&self.thumbs.0, page)) else { return false };
        let Doc::Pdf { pdf, .. } = self.doc else { return false };
        if page < pdf.pages() {
            self.painting.make_thumb(page, folder.join(format!("{page}.jpg")));
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_painted_small_once() {
        let pdf = Pdf::open(Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/data/sample-paper.pdf"))).unwrap();
        let folder = std::env::temp_dir().join(format!("readest-thumbs-{}", std::process::id()));
        let file = folder.join("1.jpg");
        let mut painter = Painter::new(&pdf);
        let painted = make(&mut painter, &pdf, 1, &file);
        assert_eq!(painted.width.max(painted.height), 256);
        assert!((painted.width as f32 / painted.height as f32 - Sheets::of(&pdf).shape).abs() < 0.01);
        // Now it comes from the file, whatever is asked for.
        let kept = make(&mut painter, &pdf, 0, &file);
        let off = painted.pixels.iter().zip(&kept.pixels).map(|(a, b)| f64::from(a.abs_diff(*b))).sum::<f64>() / painted.pixels.len() as f64;
        assert!((kept.width, kept.height) == (painted.width, painted.height) && off < 4.0, "{off}");
        // A file that was cut off is made anew.
        fs::write(&file, [0xff, 0xd8]).unwrap();
        assert_eq!(make(&mut painter, &pdf, 1, &file).height, painted.height);
        fs::remove_dir_all(folder).unwrap();
    }
}
