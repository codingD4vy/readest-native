//! render BOOK.epub SECTION PAGE OUT.png [WIDTH HEIGHT COLUMNS dark]   (and how long each step takes)
use readest_core::{epub::Book, section::{PageStyle, Section}};
use std::{sync::Arc, time::Instant};

fn main() {
    let a: Vec<String> = std::env::args().collect();
    let n = |i: usize, or: f32| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(or);
    let t = Instant::now();
    let book = Arc::new(Book::open(a[1].as_ref()).unwrap());
    println!("{} by {}: {} sections, {} contents entries, cover {:?}; opened in {:?}", book.title, book.author, book.spine.len(), book.toc.len(), book.cover, t.elapsed());
    let dark = a.get(8).is_some_and(|v| v == "dark");
    let style = PageStyle {
        width: n(5, 600.0), height: n(6, 800.0), scale: 2.0, columns: n(7, 1.0) as usize, margin: 48.0, gap: 64.0,
        font_size: 18.0, line_height: 1.5, justify: true, dark,
        text: if dark { "#e0e0e0" } else { "#171717" }.into(), link: "#2563eb".into(),
    };
    let t = Instant::now();
    let fonts = blitz_dom::FontContext::default();
    println!("fonts {:?}", t.elapsed());
    for pass in ["first", "again"] {
        let t = Instant::now();
        let mut s = Section::load(&book, n(2, 0.0) as usize, &style, &fonts).unwrap();
        let laid_out = t.elapsed();
        let t = Instant::now();
        let image = s.paint(n(3, 0.0) as usize);
        println!("{pass}: laid out {} pages in {laid_out:?}, painted in {:?}", s.pages(), t.elapsed());
        let t = Instant::now();
        s.paint(n(3, 0.0) as usize + 1);
        println!("       next page painted in {:?}; it starts at {:?}", t.elapsed(), s.page_cfi(n(3, 0.0) as usize));
        let bg = if dark { [26u8; 3] } else { [255; 3] };
        let rgb: Vec<u8> = image.pixels.chunks(4).flat_map(|p| [0, 1, 2].map(|i| (p[i] as u32 + bg[i] as u32 * (255 - p[3] as u32) / 255) as u8)).collect();
        image::RgbImage::from_raw(image.width, image.height, rgb).unwrap().save(&a[4]).unwrap();
    }
}
