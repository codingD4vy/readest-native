//! The shelf's covers. Each is read and made as large as it is shown away from the window's thread, so that the
//! screen's side gets no more than it draws; a frame hands it only a few; and of a large library, those that were
//! seen longest ago are let go of.

use gpui::{App, Asset, ImageCacheError, Img, RenderImage, Window, img};
use std::{cell::RefCell, collections::HashMap, path::{Path, PathBuf}, sync::Arc, time::Instant};

/// So many are kept: about 150 MB of them on a phone.
// ponytail: counted, not weighed; by their bytes should a window ever show very large ones
const MOST: usize = 300;
/// So many new ones a frame has the time for.
const PER_FRAME: usize = 2;

/// A picture, and how large the box is that it fills, in the screen's pixels.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Sized {
    path: PathBuf,
    wide: u32,
    high: u32,
}

enum Cover {}

impl Asset for Cover {
    type Source = Sized;
    type Output = Option<Arc<RenderImage>>;

    fn load(of: Sized, _: &mut App) -> impl Future<Output = Self::Output> + Send + 'static {
        async move { read(&of) }
    }
}

fn read(of: &Sized) -> Option<Arc<RenderImage>> {
    let picture = image::ImageReader::open(&of.path).ok()?.with_guessed_format().ok()?.decode().ok()?;
    let part = (of.wide as f32 / picture.width() as f32).max(of.high as f32 / picture.height() as f32);
    let size = |all: u32| ((all as f32 * part).round() as u32).max(1);
    let mut picture = if part < 1. { picture.resize_exact(size(picture.width()), size(picture.height()), image::imageops::Triangle) } else { picture }.into_rgba8();
    // Its colors are the other way round there.
    picture.pixels_mut().for_each(|p| p.0.swap(0, 2));
    Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(picture)])))
}

#[derive(Default)]
struct Kept {
    /// When each was drawn last, and whether it ever was.
    all: HashMap<Sized, (Instant, bool)>,
    /// The frame that is drawn, and how many it was given that hadn't been drawn before.
    frame: Option<Instant>,
    new: usize,
}

thread_local! {
    static KEPT: RefCell<Kept> = Default::default();
}

/// Lets go of what a book's cover was, wherever it is shown.
pub fn forget(path: &Path, cx: &mut App) {
    let old: Vec<_> = KEPT.with_borrow_mut(|kept| kept.all.extract_if(|of, _| of.path == path).collect());
    for (of, _) in old {
        cx.remove_asset::<Cover>(&of);
    }
}

/// A cover for a box of this size.
pub fn picture(path: &Path, wide: f32, high: f32) -> Img {
    let path = path.to_owned();
    img(move |window: &mut Window, cx: &mut App| {
        let size = |v: f32| (v * window.scale_factor()).ceil().max(1.) as u32;
        let of = Sized { path: path.clone(), wide: size(wide), high: size(high) };
        let (frame, there) = (window.frame_time(), window.use_asset::<Cover>(&of, cx));
        let old = KEPT.with_borrow_mut(|kept| {
            if kept.frame.replace(frame) != Some(frame) {
                kept.new = 0;
            }
            let drawn = kept.all.get(&of).is_some_and(|k| k.1);
            let waits = matches!(there, Some(Some(_))) && !drawn;
            let goes = waits && kept.new >= PER_FRAME;
            kept.new += (waits && !goes) as usize;
            kept.all.insert(of.clone(), (frame, drawn || waits && !goes));
            if goes {
                return None;
            }
            if kept.all.len() <= MOST {
                return Some(Vec::new());
            }
            let mut by_age: Vec<_> = kept.all.iter().map(|(of, k)| (k.0, of.clone())).collect();
            by_age.sort_unstable_by_key(|k| k.0);
            by_age.truncate(MOST / 8);
            // What this frame shows stays, however much that is.
            by_age.retain(|k| k.0 != frame && kept.all.remove(&k.1).is_some());
            Some(by_age)
        });
        let Some(old) = old else {
            window.request_animation_frame();
            return None;
        };
        for (_, of) in old {
            if let Some(Some(picture)) = cx.fetch_asset::<Cover>(&of) {
                cx.drop_image(picture, Some(window));
            }
            cx.remove_asset::<Cover>(&of);
        }
        there.map(|p| p.ok_or_else(|| ImageCacheError::Asset("no picture".into())))
    })
}

#[test]
fn a_cover_is_as_large_as_its_box() {
    let path = std::env::temp_dir().join(format!("readest-cover-{}.png", std::process::id()));
    image::RgbaImage::from_pixel(400, 600, image::Rgba([10, 20, 30, 255])).save(&path).unwrap();
    let of = |wide, high| read(&Sized { path: path.clone(), wide, high }).unwrap();
    let size = |p: &RenderImage| (p.size(0).width.0, p.size(0).height.0);
    assert_eq!((size(&of(290, 425)), size(&of(800, 1200))), ((290, 435), (400, 600)));
    assert_eq!(of(290, 425).as_bytes(0).unwrap()[..4], [30, 20, 10, 255]);
    std::fs::remove_file(&path).unwrap();
    assert!(read(&Sized { path, wide: 1, high: 1 }).is_none());
}
