//! On the last page: the next book of the series (Readest's NextBookCard.tsx). And the cover of the book that is read, for the
//! phone's lock screen (useAutoSaveBookCover.ts).

use crate::{Readest, glass::{Glassy, Kind}, ui::{self, Raised}};
use gpui::{AnyElement, Context, FontWeight, Role, Window, div, prelude::*, px};
use readest_core::{library::{Book, lock}, shelf};
use std::{sync::Arc, time::{Duration, Instant}};

pub struct Next {
    book: Arc<Book>,
    missing: Option<(i64, i64)>,
    since: Instant,
    /// When the next page was asked for last: a key held down asks all the time.
    asked: Instant,
    /// Where the page was.
    place: String,
}

impl Readest {
    /// The next page is asked for, and there is none. Once more opens the book.
    pub fn offer_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.parallel.others.is_empty() || self.parallel.first.is_some() {
            return;
        }
        let now = Instant::now();
        let Some(r) = self.reader.as_mut().filter(|r| r.drawing.is_none()) else { return };
        if let Some(next) = &mut r.next {
            let held = now - std::mem::replace(&mut next.asked, now) < Duration::from_millis(200);
            if !held && now - next.since > Duration::from_millis(600) {
                self.open_next(window, cx);
            }
            return;
        }
        let books: Vec<Arc<Book>> = lock(&self.library).books().cloned().map(Arc::new).collect();
        if let Some((book, missing)) = shelf::next_in_series(&r.book, &books) {
            r.next = Some(Next { book, missing, since: now, asked: now, place: r.place.clone() });
            r.hide_bars();
            cx.notify();
        }
    }

    fn open_next(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(next) = self.reader.as_mut().and_then(|r| r.next.take()) {
            self.open_book(&next.book.hash, window, cx);
        }
        cx.notify();
    }

    /// The page is another one.
    pub fn next_leaves(&mut self) {
        if let Some(r) = self.reader.as_mut().filter(|r| r.next.as_ref().is_some_and(|n| n.place != r.place)) {
            r.next = None;
        }
    }

    pub fn render_next(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let next = self.reader.as_ref()?.next.as_ref()?;
        let (series, number) = next.book.series()?;
        let in_cloud = next.book.downloaded_at.is_none();
        let missing = next.missing.map(|(a, b)| if a == b { format!("#{a} isn't in your library") } else { format!("#{a}–#{b} aren't in your library") });
        let words = div().flex_1().min_w_0().flex().flex_col()
            .child(div().truncate().text_sm().text_color(t.faint(0.7)).child(format!("Next in {series}")))
            .child(div().truncate().font_weight(FontWeight::SEMIBOLD).child(ui::said(format!("#{} {}", number.unwrap_or_default(), next.book.title))))
            .children(missing.into_iter().chain(in_cloud.then(|| "In the cloud".to_owned())).map(|n| div().text_sm().text_color(t.faint(0.7)).child(n)));
        let card = div().id("next book").occlude().w_full().max_w(px(415.)).flex().items_center().gap_3().p_3().rounded_2xl().border_1().border_color(if t.eink { t.text } else { t.base300 }).bg(t.base100).raised(&t, Styled::shadow_lg).glassy(Kind::Menu, &t)
            .child(div().flex_none().child(self.render_flat_cover(&next.book, 52.))).child(words)
            .child(ui::plate(if in_cloud { "Download" } else { "Read" }, t.text, t.base100, &t).id("Open next").role(Role::Button).flex_none().h_11().px_5().on_click(cx.listener(|this, _, window, cx| this.open_next(window, cx))))
            .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                if let Some(r) = &mut this.reader {
                    r.next = None;
                }
                cx.notify();
            }));
        Some(div().absolute().left_0().right_0().bottom(px(16. + if self.slim { 24. } else { 8. })).px_4().flex().justify_center().child(card).into_any_element())
    }

    /// For one book whose series isn't finished up to it: what to mark all of them is called, and which these are.
    pub fn unfinished_range(&self, hash: &str) -> Option<(String, Vec<String>)> {
        let library = lock(&self.library);
        let books: Vec<Arc<Book>> = library.books().cloned().map(Arc::new).collect();
        let range = shelf::unfinished_up_to(library.book(hash)?, &books);
        let number = |b: &Arc<Book>| b.series().and_then(|s| s.1).unwrap_or_default();
        let (first, last) = (number(range.first()?), number(range.last()?));
        let open = range.iter().filter(|b| b.reading_status.as_deref() != Some("finished")).map(|b| b.hash.clone()).collect();
        Some((format!("Mark #{first}–#{last} as Finished"), open))
    }

    /// Puts the cover of the book among the phone's pictures, a little after it was opened.
    pub fn save_cover(&mut self, cx: &mut Context<Self>) {
        let kept = &self.settings.saved_book_cover_for_lock_screen;
        let Some(r) = self.reader.as_mut().filter(|r| cfg!(target_os = "android") && !kept.is_empty() && *kept != r.book.hash) else { return };
        let hash = r.book.hash.clone();
        let library = self.library.clone();
        r.cover_goes = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let of = hash.clone();
            let saved = crate::integrations::apart(move || {
                let cover = readest_core::edits::cover_in(&library, &of).or_else(|_| std::fs::read(lock(&library).cover_path(&of)).map_err(|e| e.to_string()))?;
                // Lock screens can show a PNG; what it was in a book may be anything.
                let picture = image::load_from_memory(&cover).map_err(|e| e.to_string())?;
                // An app may put pictures of its own there without being allowed to see any other file.
                let dir = std::path::Path::new("/storage/emulated/0/Pictures/Readest");
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
                picture.save(dir.join("last-book-cover.png")).map_err(|e| e.to_string())
            }).await.unwrap_or_else(|_| Err("stopped".into()));
            let _ = this.update(cx, |this, cx| match saved {
                Ok(()) => this.set(|s| s.saved_book_cover_for_lock_screen = hash),
                Err(e) => this.say(format!("Failed to auto-save book cover for lock screen: {e}"), true, cx),
            });
        }));
    }
}
