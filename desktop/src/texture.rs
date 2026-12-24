//! A picture under the pages and the shelf: Readest's Background Image.

use crate::Readest;
use gpui::{AppContext, Bounds, Context, Corners, IntoElement, Pixels, RenderImage, Styled, canvas, point, px, size};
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

/// The picture, the color it lies on, how much of it shows in percent, and whether it is dark.
type Key = (String, u32, u8, bool);

/// Each is made once for a color; none while it is being made, or where it can't be.
#[derive(Default)]
pub struct Textures(RefCell<HashMap<Key, Option<Arc<RenderImage>>>>);

impl Readest {
    /// What lies over this color here, to be the first thing in what has it.
    pub fn textured(&self, color: u32, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (image, fit) = self.texture_here(color, cx)?;
        Some(canvas(|_, _, _| (), move |b, _, window, _| lay(&image, &fit, b, window)).absolute().inset_0())
    }

    /// That picture, and how it is laid.
    pub fn texture_here(&self, color: u32, cx: &mut Context<Self>) -> Option<(Arc<RenderImage>, String)> {
        let (id, opacity, fit) = self.settings.texture(self.reader.is_some());
        if id == "none" || self.theme.eink && !self.settings.is_color_eink {
            return None;
        }
        let (key, fit) = ((id.to_owned(), color, (opacity * 100.) as u8, self.theme.dark), fit.to_owned());
        Some((self.texture(key, cx)?, fit))
    }

    /// One picture as it is over a color. It is made on another thread the first time.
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
        if all.len() > 24 {
            all.clear();
        }
        all.insert(key.clone(), None);
        drop(all);
        let (_, color, percent, dark) = key;
        let made = cx.background_spawn(async move { blend(&bytes?, color, u32::from(percent), dark) });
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

/// The picture on a color: multiplied with it, or in the dark whichever is lighter, by Readest's
/// blend modes. GPUI has none, so this is done to the pixels.
fn blend(bytes: &[u8], color: u32, percent: u32, dark: bool) -> Option<Arc<RenderImage>> {
    let mut picture = image::load_from_memory(bytes).ok()?.into_rgba8();
    if picture.width().max(picture.height()) > 4096 {
        picture = image::DynamicImage::from(picture).thumbnail(4096, 4096).into_rgba8();
    }
    let under = crate::theme::bytes(color).map(u32::from);
    for p in picture.pixels_mut() {
        let shows = percent * u32::from(p[3]) / 255;
        let on = [0, 1, 2].map(|i| {
            let (b, t) = (under[i], u32::from(p[i]));
            let mixed = if dark { b.max(t) } else { b * t / 255 };
            ((b * (100 - shows) + mixed * shows) / 100) as u8
        });
        // As GPUI wants them: blue first.
        *p = image::Rgba([on[2], on[1], on[0], 255]);
    }
    Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(picture)])))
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
