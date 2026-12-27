//! A picture under the pages and the shelf: Readest's Background Image.

use crate::Readest;
use gpui::{AppContext, Bounds, Context, Corners, IntoElement, ParentElement, Pixels, RenderImage, Styled, canvas, div, point, px, size};
use readest_core::{fonts, library::lock};
use std::{borrow::Cow, cell::RefCell, collections::HashMap, sync::Arc};

/// Readest's own: its name for each, and the file.
pub const GIVEN: [(&str, &[u8]); 8] = [
    ("concrete", include_bytes!("../assets/textures/concrete-texture.png")),
    ("paper", include_bytes!("../assets/textures/paper-texture.png")),
    ("sand", include_bytes!("../assets/textures/sand-texture.jpg")),
    ("parchment", include_bytes!("../assets/textures/parchment-paper.jpg")),
    ("scrapbook", include_bytes!("../assets/textures/scrapbook-texture.jpg")),
    ("leaves", include_bytes!("../assets/textures/leaves-pattern.jpg")),
    ("moon", include_bytes!("../assets/textures/moon-sky.jpg")),
    ("night-sky", include_bytes!("../assets/textures/night-sky.jpg")),
];

/// What a picture is made for.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub enum Look {
    /// To lie on a color, in the light or the dark. How much of it shows is only decided as it is drawn.
    On(u32, bool),
    /// To cover a card of so many dots. GPUI only looks at the four dots nearest to a place, so a
    /// picture much larger than its card would be grainy there.
    Card(u32, u32),
}

type Key = (String, Look);

/// Each is made once for a color; none while it is being made, or where it can't be.
#[derive(Default)]
pub struct Textures(RefCell<HashMap<Key, Option<Arc<RenderImage>>>>);

impl Textures {
    pub fn clear(&self) {
        self.0.borrow_mut().clear();
    }
}

impl Readest {
    /// What lies over this color here, to be the first thing in what has it.
    pub fn textured(&self, color: u32, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (image, fit, opacity) = self.texture_here(color, cx)?;
        Some(div().absolute().inset_0().opacity(opacity).child(canvas(|_, _, _| (), move |b, _, window, _| lay(&image, &fit, b, window)).size_full()))
    }

    /// That picture, how it is laid, and how much of it shows.
    pub fn texture_here(&self, color: u32, cx: &mut Context<Self>) -> Option<(Arc<RenderImage>, String, f32)> {
        let (id, opacity, fit) = self.settings.texture(self.reader.is_some());
        if id == "none" || self.theme.eink && !self.settings.is_color_eink {
            return None;
        }
        let made = self.texture((id.to_owned(), Look::On(color, self.theme.dark)), cx).or_else(|| {
            // For a new color it stays as it was until it is made for that.
            let all = self.textures.0.borrow();
            all.iter().find(|((of, look), made)| of == id && matches!(look, Look::On(..)) && made.is_some()).and_then(|t| t.1.clone())
        });
        Some((made?, fit.to_owned(), opacity))
    }

    /// One picture as it is wanted. It is made on another thread the first time.
    pub fn texture(&self, key: Key, cx: &mut Context<Self>) -> Option<Arc<RenderImage>> {
        if let Some(made) = self.textures.0.borrow().get(&key) {
            return made.clone();
        }
        let given = GIVEN.iter().find(|g| g.0 == key.0).map(|g| Cow::Borrowed(g.1));
        let own = || {
            let library = lock(&self.library);
            let path = library.settings().custom_textures.iter().find(|t| t.id == key.0).map(|t| library.dir().join("Images").join(&t.path))?;
            fonts::read(&path).map(Cow::Owned)
        };
        let bytes = given.or_else(own);
        let mut all = self.textures.0.borrow_mut();
        if all.len() > 40 {
            // Those of the other kind are still seen, and those that are made for the same.
            let on = |l: &Look| matches!(l, Look::On(..));
            all.retain(|k, _| on(&k.1) != on(&key.1) || k.1 == key.1);
        }
        all.insert(key.clone(), None);
        drop(all);
        let look = key.1;
        let made = cx.background_spawn(async move {
            match look {
                Look::On(color, dark) => blend(&bytes?, color, dark),
                Look::Card(w, h) => card(&bytes?, w, h),
            }
        });
        cx.spawn(async move |this, cx| {
            let made = made.await;
            let _ = this.update(cx, |this, cx| {
                this.textures.0.borrow_mut().insert(key, made);
                cx.notify();
            });
        })
        .detach();
        None
    }
}

/// The picture in the size in which it covers so much, if it is larger.
fn card(bytes: &[u8], w: u32, h: u32) -> Option<Arc<RenderImage>> {
    let picture = readest_core::picture(bytes)?;
    let by = (w as f32 / picture.width() as f32).max(h as f32 / picture.height() as f32).min(1.);
    let mut picture = picture.resize_exact((picture.width() as f32 * by).ceil() as u32, (picture.height() as f32 * by).ceil() as u32, image::imageops::FilterType::Triangle).into_rgba8();
    // As GPUI wants them: blue first.
    picture.pixels_mut().for_each(|p| p.0.swap(0, 2));
    Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(picture)])))
}

/// The picture on a color: multiplied with it, or in the dark whichever is lighter, by Readest's
/// blend modes. GPUI has none, so this is done to the pixels.
fn blend(bytes: &[u8], color: u32, dark: bool) -> Option<Arc<RenderImage>> {
    let mut picture = readest_core::picture(bytes)?.into_rgba8();
    if picture.width().max(picture.height()) > 4096 {
        picture = image::DynamicImage::from(picture).thumbnail(4096, 4096).into_rgba8();
    }
    let under = crate::theme::bytes(color).map(u32::from);
    for p in picture.pixels_mut() {
        let on = [0, 1, 2].map(|i| {
            let (b, t) = (under[i], u32::from(p[i]));
            (if dark { b.max(t) } else { b * t / 255 }) as u8
        });
        // As GPUI wants them: blue first.
        *p = image::Rgba([on[2], on[1], on[0], p[3]]);
    }
    Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(picture)])))
}

/// Covers a card with rounded corners: from its top, and as much of it at either side.
pub fn cover(image: &Arc<RenderImage>, b: Bounds<Pixels>, round: Pixels, window: &mut gpui::Window) {
    let own = image.size(0);
    let (w, h) = (i32::from(own.width) as f32, i32::from(own.height) as f32);
    let scale = (f32::from(b.size.width) / w).max(f32::from(b.size.height) / h);
    let (w, h) = (px(w * scale), px(h * scale));
    let place = Bounds::new(b.origin + point((b.size.width - w) / 2., px(0.)), size(w, h));
    // Its line lies over the edge, and nothing is to show past that.
    let _ = window.paint_image(b.dilate(px(-1.)), place, Corners::all(round - px(1.)), image.clone(), 0, false);
}

/// Lays it as CSS lays a background: `cover` and `contain` by the box, else at its own size; and again beside itself.
pub fn lay(image: &Arc<RenderImage>, fit: &str, b: Bounds<Pixels>, window: &mut gpui::Window) {
    let own = image.size(0);
    let (w, h) = (i32::from(own.width) as f32, i32::from(own.height) as f32);
    window.with_content_mask(Some(gpui::ContentMask { bounds: b, ..Default::default() }), |window| {
        places(image, fit, (f32::from(b.size.width), f32::from(b.size.height)), |(x, y), scale| {
            let place = Bounds::new(b.origin + point(px(x), px(y)), size(px(w * scale), px(h * scale)));
            let _ = window.paint_image(place, place, Corners::default(), image.clone(), 0, false);
        });
    });
}

/// Where each copy of it starts in a box of this size, and how many times its own size it is.
pub fn places(image: &RenderImage, fit: &str, (room_w, room_h): (f32, f32), mut at: impl FnMut((f32, f32), f32)) {
    let own = image.size(0);
    let (w, h) = (i32::from(own.width) as f32, i32::from(own.height) as f32);
    let scale = match fit {
        "cover" => (room_w / w).max(room_h / h),
        "contain" => (room_w / w).min(room_h / h),
        _ => 1.,
    }.max(8. / w.min(h));
    for row in 0..(room_h / (h * scale)).ceil() as usize {
        for column in 0..(room_w / (w * scale)).ceil() as usize {
            at((w * scale * column as f32, h * scale * row as f32), scale);
        }
    }
}
