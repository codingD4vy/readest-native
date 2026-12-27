//! screen BOOK OUT.png [WIDTH HEIGHT] [dark] [turns=N | at=CFI] [zoom=1.5] [key=value of a setting ...]
//! What the reader shows of a book, as a picture, and how long each step took.
use readest_core::{library::{Library, Settings}, reader::{self, Ask, Page, Tell}, section::Image, style::PageStyle};
use std::{path::Path, sync::{Arc, mpsc}, time::Instant};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let number = |i: usize, or: f32| a.get(i).and_then(|v| v.parse().ok()).unwrap_or(or);
    let (width, height) = (number(2, 1180.0), number(3, 820.0));
    let value = |key: &str| a.iter().find_map(|v| v.strip_prefix(&format!("{key}=")));
    let dark = a.iter().any(|v| v == "dark");
    let mut settings = serde_json::to_value(Settings::default()).unwrap();
    for (key, value) in a.iter().filter_map(|v| v.split_once('=')) {
        if settings.get(key).is_some() {
            settings[key] = serde_json::from_str(value).unwrap_or(value.into());
        }
    }
    let settings = serde_json::from_value(settings).unwrap();
    let scale = value("scale").map_or(1.0, |s| s.parse().unwrap());
    let (paper, ink) = if dark { ([0x22; 3], [0xe0; 3]) } else { ([255; 3], [0x17; 3]) };
    let style = PageStyle { width, height, scale, paper, ink, link: [0, 0x66, 0xcc], dark, settings, vertical: false, beside: false };

    let again = style.clone();
    let t = Instant::now();
    readest_core::fonts::warm();
    println!("fonts {:?}", t.elapsed());
    let dir = std::env::temp_dir().join(format!("readest-screen-{}", std::process::id()));
    let mut library = Library::open(dir.clone()).unwrap();
    let open = library.open_book("screen").unwrap();
    let (tell, told) = mpsc::channel();
    let t = Instant::now();
    let asks = reader::open(Path::new(&a[0]).to_owned(), open, style, Arc::new, move |t| drop(tell.send(t)));
    let next = |what: &str, t: Instant| -> Option<Page<Arc<Image>>> {
        loop {
            match told.recv().unwrap() {
                // Nowhere to turn to: only what was asked after it is answered.
                Tell::Selection(_) => return None,
                Tell::Page(p) => {
                    println!("{what}: {:?}, page {} of {}, {} tiles", t.elapsed(), p.number, p.numbers, p.tiles.len());
                    return Some(*p);
                }
                Tell::Failed(e) => panic!("{e}"),
                _ => {}
            }
        }
    };
    let mut page = next("opened", t).unwrap();
    let ask = |what: &str, ask: Ask| {
        let t = Instant::now();
        asks.send(ask).unwrap();
        asks.send(Ask::Deselect).unwrap();
        let page = next(what, t);
        if page.is_some() {
            while !matches!(told.recv().unwrap(), Tell::Selection(_)) {}
        }
        page
    };
    if let Some(cfi) = value("at") {
        page = ask("went there", Ask::Go(reader::Spot::Cfi(cfi.into()))).unwrap();
    }
    if let Some(zoom) = value("zoom") {
        page = ask("zoomed", Ask::Zoom(zoom.parse().unwrap(), None)).unwrap();
    }
    if let Some(size) = value("then") {
        for n in 0..3 {
            let mut style = again.clone();
            style.settings.default_font_size = size.parse::<f32>().unwrap() + n as f32;
            page = ask("another size", Ask::Style(Box::new(style))).unwrap();
        }
    }
    for _ in 0..value("turns").map_or(0, |n| n.parse().unwrap()) {
        page = ask("turned", Ask::Turn(1)).unwrap_or(page);
    }
    let size = |v: f32| (v * scale).round() as u32;
    let mut out = image::RgbImage::from_pixel(size(width), size(height), image::Rgb(paper));
    for tile in &page.tiles {
        let (x0, y0) = ((tile.rect.x * scale).round() as i64, (tile.rect.y * scale).round() as i64);
        for (k, p) in tile.image.pixels.chunks_exact(4).enumerate() {
            let (x, y) = (x0 + (k as u32 % tile.image.width) as i64, y0 + (k as u32 / tile.image.width) as i64);
            if x >= 0 && y >= 0 && (x as u32) < out.width() && (y as u32) < out.height() {
                let under = out.get_pixel_mut(x as u32, y as u32);
                let on = tile.paper.unwrap_or(under.0);
                for c in 0..3 {
                    under[c] = (u32::from(p[c]) + u32::from(on[c]) * (255 - u32::from(p[3])) / 255).min(255) as u8;
                }
            }
        }
    }
    out.save(&a[1]).unwrap();
    drop(asks);
    let _ = std::fs::remove_dir_all(dir);
}
