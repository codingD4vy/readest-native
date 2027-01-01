//! The shelf's covers. Each is read and made as large as it is shown away from the window's thread, so that the
//! screen's side gets no more than it draws; a frame hands it only a few; and of a large library, those that were
//! seen longest ago are let go of.

use gpui::{App, Asset, ImageCacheError, Img, RenderImage, Window, img};
use std::{cell::{Cell, RefCell}, collections::HashMap, path::{Path, PathBuf}, sync::Arc, time::{Duration, Instant}};

/// So many are kept: about 150 MB of them on a phone.
// ponytail: counted, not weighed; by their bytes should a window ever show very large ones
const MOST: usize = 300;
/// And so many while a book is read, for the way back: as many as a few screens show.
const WHILE_READING: usize = 40;
/// So many new ones a frame has the time for.
const PER_FRAME: usize = 3;
/// While the shelf rolls, those that came are looked for only so often: each time all of it is drawn anew.
const ROLLING: Duration = Duration::from_millis(25);
/// For so long a size has to stay before a picture is made for it, if there is one of another size: a window that is
/// pulled larger has another one with every frame.
const SETTLED: Duration = Duration::from_millis(150);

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
    /// Of each cover, the size that was drawn last.
    last: HashMap<PathBuf, Sized>,
    /// Since when a size has been wanted, and until when.
    wanted: HashMap<Sized, (Instant, Instant)>,
    /// When it is looked for whether those stay.
    looks: Option<Instant>,
    rolls: bool,
}

impl Kept {
    /// Takes out so many that were seen longest ago, but none of this frame.
    fn oldest(&mut self, many: usize, but: Option<Instant>) -> Vec<Sized> {
        if many == 0 {
            return Vec::new();
        }
        let mut by_age: Vec<_> = self.all.iter().map(|(of, k)| (k.0, of.clone())).collect();
        by_age.sort_unstable_by_key(|k| k.0);
        by_age.truncate(many);
        by_age.retain(|k| Some(k.0) != but && self.all.remove(&k.1).is_some());
        let Self { all, last, .. } = self;
        last.retain(|_, of| all.contains_key(of));
        by_age.into_iter().map(|k| k.1).collect()
    }

    /// Wait for a stable size only when a previous picture can stand in.
    fn ready(&mut self, of: &Sized, frame: Instant) -> bool {
        self.all.contains_key(of) || !self.last.contains_key(&of.path) || self.stays(of, frame)
    }

    /// Whether a size is wanted for long enough now.
    fn stays(&mut self, of: &Sized, frame: Instant) -> bool {
        self.wanted.retain(|_, w| frame.duration_since(w.1) < SETTLED * 3);
        let wanted = self.wanted.entry(of.clone()).or_insert((frame, frame));
        wanted.1 = frame;
        let stays = frame.duration_since(wanted.0) >= SETTLED;
        if stays {
            self.wanted.remove(of);
        }
        stays
    }
}

fn let_go(old: Vec<Sized>, mut window: Option<&mut Window>, cx: &mut App) {
    for of in old {
        if let Some(Some(picture)) = cx.fetch_asset::<Cover>(&of) {
            cx.drop_image(picture, window.as_deref_mut());
        }
        cx.remove_asset::<Cover>(&of);
    }
}

/// A book is read: the covers of all that was seen of the library would be most of the memory the app has.
pub fn reads(cx: &mut App) {
    let old = KEPT.with_borrow_mut(|kept| kept.oldest(kept.all.len().saturating_sub(WHILE_READING), None));
    let_go(old, None, cx);
}

/// What there is of a cover, as long as there is none of the size that is wanted.
fn meanwhile(of: &Sized, frame: Instant, window: &mut Window, cx: &mut App) -> Option<Arc<RenderImage>> {
    let last = KEPT.with_borrow(|kept| kept.last.get(&of.path).filter(|l| *l != of).cloned())?;
    let picture = cx.fetch_asset::<Cover>(&last)??;
    KEPT.with_borrow_mut(|kept| kept.all.insert(last, (frame, true)));
    // Nothing changes until it is known whether the size stays, so that no frames are drawn for it.
    looks_again(SETTLED, frame, window, cx);
    Some(picture)
}

fn looks_again(after: Duration, frame: Instant, window: &Window, cx: &mut App) {
    if KEPT.with_borrow_mut(|kept| kept.looks.is_none_or(|at| at <= frame || at > frame + after).then(|| kept.looks = Some(frame + after)).is_some()) {
        let view = window.current_view();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(after).await;
            cx.update(|cx| cx.notify(view));
        }).detach();
    }
}

/// Whether the shelf rolls, or something on it.
pub fn rolls(does: bool) {
    KEPT.with_borrow_mut(|kept| kept.rolls = does);
}

thread_local! {
    static KEPT: RefCell<Kept> = Default::default();
    /// Whether what was laid out last has a cover that isn't there yet, for whoever has that come in.
    pub static WAITS: Cell<bool> = const { Cell::new(false) };
}

/// Lets go of what a book's cover was, wherever it is shown.
pub fn forget(path: &Path, cx: &mut App) {
    let old: Vec<_> = KEPT.with_borrow_mut(|kept| {
        kept.last.remove(path);
        kept.all.extract_if(|of, _| of.path == path).collect()
    });
    for (of, _) in old {
        cx.remove_asset::<Cover>(&of);
    }
}

/// A cover for a box of this size.
pub fn picture(path: &Path, wide: f32, high: f32) -> Img {
    let path = path.to_owned();
    img(move |window: &mut Window, cx: &mut App| {
        let picture = drawn(&path, wide, high, window, cx);
        WAITS.set(WAITS.get() || picture.is_none());
        picture
    })
}

type Drawn = Option<Result<Arc<RenderImage>, ImageCacheError>>;

fn drawn(path: &Path, wide: f32, high: f32, window: &mut Window, cx: &mut App) -> Drawn {
    let size = |v: f32| (v * window.scale_factor()).ceil().max(1.) as u32;
    let of = Sized { path: path.to_owned(), wide: size(wide), high: size(high) };
    let frame = window.frame_time();
    let settled = KEPT.with_borrow_mut(|kept| kept.ready(&of, frame));
    if !settled && let Some(picture) = meanwhile(&of, frame, window, cx) {
        return Some(Ok(picture));
    }
    let rolls = KEPT.with_borrow(|kept| kept.rolls);
    let there = if rolls { cx.fetch_asset::<Cover>(&of) } else { window.use_asset::<Cover>(&of, cx) };
    if rolls && there.is_none() {
        looks_again(ROLLING, frame, window, cx);
    }
    let old = KEPT.with_borrow_mut(|kept| {
        if kept.frame.replace(frame) != Some(frame) {
            kept.new = 0;
        }
        let drawn = kept.all.get(&of).is_some_and(|k| k.1);
        let waits = matches!(there, Some(Some(_))) && !drawn;
        let goes = waits && kept.new >= PER_FRAME;
        kept.new += (waits && !goes) as usize;
        kept.all.insert(of.clone(), (frame, drawn || waits && !goes));
        if drawn || waits && !goes {
            kept.last.insert(of.path.clone(), of.clone());
        }
        if goes {
            return None;
        }
        if kept.all.len() <= MOST {
            return Some(Vec::new());
        }
        // What this frame shows stays, however much that is.
        Some(kept.oldest(MOST / 8, Some(frame)))
    });
    let Some(old) = old else {
        if rolls { looks_again(ROLLING, frame, window, cx) } else { window.request_animation_frame() }
        return meanwhile(&of, frame, window, cx).map(Ok);
    };
    let_go(old, Some(window), cx);
    match there {
        None => meanwhile(&of, frame, window, cx).map(Ok),
        Some(p) => Some(p.ok_or_else(|| ImageCacheError::Asset("no picture".into()))),
    }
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

#[test]
fn a_size_has_to_stay() {
    let (mut kept, start) = (Kept::default(), Instant::now());
    let mut ask = |wide, at| kept.stays(&Sized { path: "a".into(), wide, high: 1 }, start + Duration::from_millis(at));
    // A window that is pulled, while the same cover is shown elsewhere, too.
    assert!((0..40).all(|k| !ask(100 + k as u32, k * 16) && ask(7, k * 16) == (k == 10 || k == 21 || k == 32)));
}

#[test]
fn covers_only_wait_during_a_resize() {
    let mut kept = Kept::default();
    let now = Instant::now();
    let small = Sized { path: "book".into(), wide: 120, high: 180 };
    let large = Sized { path: small.path.clone(), wide: 140, high: 210 };
    assert!(kept.ready(&small, now));
    assert!(kept.wanted.is_empty());
    kept.all.insert(small.clone(), (now, true));
    kept.last.insert(small.path.clone(), small.clone());
    assert!(!kept.ready(&large, now));
    assert!(kept.ready(&large, now + SETTLED));
    assert!(kept.oldest(0, None).is_empty());
    assert!(kept.ready(&small, now + SETTLED));
    assert!(kept.wanted.is_empty());
    assert_eq!(kept.oldest(1, None).len(), 1);
    assert!(kept.last.is_empty());
}
