//! Private Preview: a look at a comic that leaves nothing behind, no place, time or history (Readest's ComicPreview.tsx).

use crate::{Readest, dialogs::Dialog, integrations::apart, ui};
use gpui::{AnyElement, Context, ObjectFit, RenderImage, Window, div, img, prelude::*, relative};
use readest_core::{formats::comic::Comic, library::{lock, now}, pdf::Part};
use std::sync::Arc;

#[derive(Default)]
pub struct Peek {
    hash: String,
    title: String,
    comic: Option<Arc<Comic>>,
    page: usize,
    /// The page as a picture, once it is made.
    seen: Option<(usize, Arc<RenderImage>)>,
    failed: bool,
}

impl Peek {
    pub fn seen(self) -> Option<(usize, Arc<RenderImage>)> {
        self.seen
    }
}

/// At most this large, in the screen's own pixels.
fn picture(comic: &Comic, page: usize, room: (f32, f32)) -> Option<Arc<RenderImage>> {
    let (w, h) = comic.size(page);
    let scale = (room.0 / w).min(room.1 / h).min(4.);
    let part = Part { x: 0, y: 0, width: (w * scale).round().max(1.) as u16, height: (h * scale).round().max(1.) as u16 };
    let mut picture = image::RgbaImage::from_raw(part.width.into(), part.height.into(), comic.paint(page, scale, part))?;
    picture.pixels_mut().for_each(|p| p.0.swap(0, 2));
    Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(picture)])))
}

impl Readest {
    pub fn peek_at(&mut self, hash: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (path, title) = {
            let library = lock(&self.library);
            let Some(book) = library.book(hash) else { return };
            (library.book_path(book), book.title.clone())
        };
        self.peek = Some(Peek { hash: hash.to_owned(), title, ..Peek::default() });
        self.dialog = Some(Dialog::Peek);
        self.menu = None;
        cx.spawn_in(window, async move |this, cx| {
            let comic = apart(move || Comic::open(&path)).await.ok().and_then(Result::ok).map(Arc::new);
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(p) = &mut this.peek else { return };
                (p.failed, p.comic) = (comic.is_none(), comic);
                this.peek_to(0, window, cx);
            });
        }).detach();
        cx.notify();
    }

    fn peek_to(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) {
        let k = window.scale_factor();
        let room = ((f32::from(self.room.width).min(960.) * k).max(1.), (f32::from(self.room.height) * k).max(1.));
        let Some(p) = &mut self.peek else { return };
        let Some(comic) = p.comic.clone().filter(|c| page < c.pages()) else { return cx.notify() };
        p.page = page;
        cx.spawn(async move |this, cx| {
            let made = apart(move || picture(&comic, page, room)).await.ok().flatten();
            let _ = this.update(cx, |this, cx| {
                let old = match &mut this.peek {
                    Some(p) if p.page == page => std::mem::replace(&mut p.seen, made.map(|m| (page, m))),
                    _ => made.map(|m| (page, m)),
                };
                if let Some((_, old)) = old {
                    cx.drop_image(old, None);
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn peek_turn(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(page) = self.peek.as_ref().and_then(|p| if on { Some(p.page + 1) } else { p.page.checked_sub(1) }) {
            self.peek_to(page, window, cx);
        }
    }

    /// The keys to the left and right are its own while it is open.
    pub fn peek_key(&mut self, key: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = self.peek.as_ref().filter(|_| matches!(self.dialog, Some(Dialog::Peek)) && ["left", "right"].contains(&key)) else { return false };
        let rtl = p.comic.as_ref().is_some_and(|c| c.rtl);
        self.peek_turn((key == "right") != rtl, window, cx);
        true
    }

    fn read_from_here(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Peek { hash, page, comic: Some(comic), .. }) = self.peek.take() else { return };
        self.dialog = None;
        let open = lock(&self.library).open_book(&hash);
        if let Ok(open) = open {
            {
                let mut c = open.config();
                (c.location, c.progress, c.updated_at) = (Some(format!("epubcfi(/6/{})", (page + 1) * 2)), Some(((page + 1) as f64, comic.pages() as f64)), now());
            }
            if let Err(e) = open.save() {
                eprintln!("can't keep the page: {e}");
            }
        }
        self.open_book(&hash, window, cx);
    }

    pub fn render_peek(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (t, p) = (self.theme, self.peek.as_ref()?);
        let pages = p.comic.as_ref().map_or(0, |c| c.pages());
        let button = |label: &'static str, on: bool, cx: &mut Context<Self>, does: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            let el = ui::plate(label, gpui::transparent_black(), t.text, &t).h_11();
            if on { el.on_click(cx.listener(move |this, _, window, cx| does(this, window, cx))) } else { el.opacity(0.4).cursor_default() }
        };
        let page = div().flex_1().min_h_0().flex().items_center().justify_center().map(|el| match &p.seen {
            _ if p.failed => el.child("Unable to open book"),
            Some((_, seen)) => el.child(img(seen.clone()).size_full().object_fit(ObjectFit::Contain)),
            None => el.child(ui::spinner(24., t.text, &t)),
        });
        let bar = (pages > 0).then(|| div().flex_none().p_2().flex().flex_wrap().items_center().justify_center().gap_2()
            .child(button("Previous", p.page > 0, cx, |this, w, cx| this.peek_turn(false, w, cx)))
            .child(format!("{} / {pages}", p.page + 1))
            .child(button("Next", p.page + 1 < pages, cx, |this, w, cx| this.peek_turn(true, w, cx)))
            .child(ui::plate("Read from Here", t.text, t.base100, &t).h_11().on_click(cx.listener(|this, _, window, cx| this.read_from_here(window, cx)))));
        let title = format!("{} · {}", crate::words::said("Private Preview"), p.title);
        let inside = div().id("peek").flex_1().min_h_0().flex().flex_col().child(page).children(bar);
        if self.slim {
            return Some(self.sheet_dialog(1., t.base100, div().flex_1().min_h_0().flex().flex_col().child(self.sheet_head(title, 1., cx)).child(inside), cx));
        }
        let head = div().h_11().flex_none().relative().px_3().flex().items_center().justify_end()
            .child(div().absolute().inset_0().px_12().flex().items_center().justify_center().child(div().truncate().font_weight(gpui::FontWeight::BOLD).child(title)))
            .child(ui::round("MdClose", 24., 16., "Close", &t).on_click(cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                cx.notify();
            })));
        Some(self.placed(1., self.shade(cx), ui::dialog_box((f32::from(self.room.width) * 0.95).min(960.), &t).h(relative(0.9)).child(head).child(inside)))
    }
}
