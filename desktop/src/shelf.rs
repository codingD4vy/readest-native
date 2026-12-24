//! The books, as covers.

use crate::{Readest, theme};
use gpui::{Context, FontWeight, ObjectFit, Window, div, img, prelude::*, px, relative, uniform_list};
use readest_core::library::Entry;

const PAD: f32 = 32.;
const GAP: f32 = 24.;
const COVER: f32 = 150.;

impl Readest {
    /// The books the filter leaves, last read first.
    pub fn shown(&self) -> Vec<Entry> {
        let filter = self.filter.trim().to_lowercase();
        let hit = |b: &&Entry| format!("{} {}", b.title, b.author).to_lowercase().contains(&filter);
        self.books.iter().filter(hit).cloned().collect()
    }

    pub fn render_shelf(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme::of(self.library.settings().dark);
        crate::times::arrived();
        window.on_next_frame(|_, _| crate::times::shown());
        let width = f32::from(window.viewport_size().width) - 2. * PAD;
        let columns = ((width + GAP) / (COVER + GAP)).floor().max(1.) as usize;
        let books = self.shown();
        let count = books.len();
        let heading = if !self.filter.is_empty() {
            format!("“{}”", self.filter)
        } else if count == 1 {
            "1 book".into()
        } else {
            format!("{count} books")
        };
        let hint = if self.filter.is_empty() { "Type to search" } else { "Esc clears" };
        let empty = if self.books.is_empty() { "Drop EPUB files here, or press Add books." } else { "No book matches." };
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .px(px(PAD))
                    .py_4()
                    .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(heading))
                    .child(div().flex_1().text_color(t.quiet).child(hint))
                    .child(self.button("theme", if self.library.settings().dark { "Light" } else { "Dark" }, cx).on_click(
                        cx.listener(|this, _, _, cx| this.change(cx, |s| s.dark = !s.dark)),
                    ))
                    .child(
                        div()
                            .id("add")
                            .px_4()
                            .py_1p5()
                            .rounded_md()
                            .bg(t.text)
                            .text_color(t.page)
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.85))
                            .on_click(cx.listener(|this, _, window, cx| this.choose_files(window, cx)))
                            .child("Add books"),
                    ),
            )
            .child(if count == 0 {
                div().flex_1().flex().items_center().justify_center().text_color(t.quiet).child(empty).into_any_element()
            } else {
                uniform_list(
                    "shelf",
                    count.div_ceil(columns),
                    cx.processor(move |this, rows: std::ops::Range<usize>, _, cx| {
                        rows.map(|row| {
                            let end = ((row + 1) * columns).min(count);
                            let books = books[row * columns..end].iter().map(|b| this.render_book(b, cx)).collect::<Vec<_>>();
                            div().flex().gap(px(GAP)).px(px(PAD)).pb(px(GAP)).children(books)
                        })
                        .collect::<Vec<_>>()
                    }),
                )
                .flex_1()
                .into_any_element()
            })
    }

    fn render_book(&self, book: &Entry, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme::of(self.library.settings().dark);
        let cover = self.library.cover_path(&book.hash);
        let (title, hash) = (book.title.clone(), book.hash.clone());
        let deleting = self.deleting.as_deref() == Some(&book.hash);
        let status = if book.progress > 0. { format!("{:.0}%", book.progress * 100.) } else { "New".into() };
        div()
            .id(gpui::SharedString::from(book.hash.clone()))
            .group("book")
            .w(px(COVER))
            .flex()
            .flex_col()
            .gap_1()
            .cursor_pointer()
            .on_click(cx.listener(move |this, _, window, cx| this.open_book(&hash, window, cx)))
            .child(
                div()
                    .h(px(COVER * 1.5))
                    .relative()
                    .rounded_md()
                    .overflow_hidden()
                    .bg(t.panel)
                    .border_1()
                    .border_color(t.line)
                    .child(
                        img(cover).size_full().object_fit(ObjectFit::Cover).with_fallback(move || {
                            div().size_full().p_3().flex().items_center().child(div().w_full().text_center().child(title.clone())).into_any_element()
                        }),
                    )
                    .when(book.progress > 0., |el| {
                        el.child(div().absolute().bottom_0().left_0().h(px(3.)).w(relative(book.progress as f32)).bg(t.accent))
                    }),
            )
            .child(div().truncate().font_weight(FontWeight::MEDIUM).child(book.title.clone()))
            .child(
                div()
                    .flex()
                    .gap_2()
                    .text_xs()
                    .text_color(t.quiet)
                    .child(div().flex_1().truncate().child(book.author.clone()))
                    .child(if deleting {
                        let hash = book.hash.clone();
                        div().id("sure").text_color(theme::highlight("red", 1.)).child("Delete it?").on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.message = this.library.remove(&hash).err().map(Into::into);
                                this.deleting = None;
                                this.books = this.library.books();
                                cx.notify();
                            },
                        ))
                    } else {
                        let hash = book.hash.clone();
                        div().id("delete").relative().child(div().group_hover("book", |s| s.invisible()).child(status)).child(
                            div().absolute().top_0().right_0().whitespace_nowrap().invisible().group_hover("book", |s| s.visible()).child("Delete"),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.deleting = Some(hash.clone());
                            cx.notify();
                        }))
                    }),
            )
    }
}
