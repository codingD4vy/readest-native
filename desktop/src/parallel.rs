//! Parallel Read: more books in the window of a first one, as in Readest. Each of the others is a `Readest` of its own,
//! as it would be in a window; the first one lays them all out, and has the sidebar, the notebook and the keys be for
//! one of them.

use crate::{Menu, Pull, Readest, theme::Theme, ui};
use gpui::{AnyElement, App, Bounds, Context, CursorStyle, DispatchPhase, Edges, Entity, MouseButton, MouseDownEvent, Pixels, Point, WeakEntity, Window, canvas, div, point, prelude::*, px, size};
use readest_core::{cfi, library::lock, reader::Ask};

/// The most books that Readest's grid has room for.
const MOST: usize = 9;

/// The part of the window that a book has beside others.
#[derive(Clone, Copy, PartialEq)]
pub struct Cell {
    pub at: Bounds<Pixels>,
    /// Which of its edges are the window's own.
    pub outer: Edges<bool>,
    /// It becomes larger or smaller under the pointer.
    pub pulled: bool,
}

#[derive(Default)]
pub struct Parallel {
    /// Of a book beside the first: that one.
    pub first: Option<WeakEntity<Readest>>,
    /// Of the first: the others.
    pub others: Vec<Entity<Readest>>,
    /// Whose the sidebar and the notebook are, and whom the keys are for: 0 is the first, then come the others.
    side: usize,
    keys: usize,
    /// Whether the sidebar and the notebook were there when the window was drawn last.
    there: (bool, bool),
    /// The sidebar or the notebook is to be this book's.
    pub takes: bool,
    /// How much of the window the first of two has.
    pub split: Option<f32>,
    pub cell: Option<Cell>,
    /// Its pages go along with those of the others that have this: the chapter it was at when that began.
    synced: Option<isize>,
    /// The book that is opened next is open here already, and doesn't keep its place: where it goes on, if that is known.
    pub aside: Option<String>,
}

/// Where each of so many books is in this room, as Readest's `getGridTemplate` has it.
fn cells(n: usize, room: gpui::Size<Pixels>, stacked: bool, split: Option<f32>, pulled: bool) -> Vec<Cell> {
    let (columns, rows) = match n {
        0 | 1 => (1, 1),
        2 if stacked => (1, 2),
        2 => (2, 1),
        3 | 4 => (2, 2),
        _ => (3, 3),
    };
    let line = |k: usize, of: usize, long: Pixels| match split {
        Some(split) if n == 2 && of == 2 && k == 1 => (long * split).round(),
        _ => (long * (k as f32 / of as f32)).round(),
    };
    (0..n)
        .map(|i| {
            let (row, column) = (i / columns, i % columns);
            let (left, top) = (line(column, columns, room.width), line(row, rows, room.height));
            let at = Bounds::new(point(left, top), size(line(column + 1, columns, room.width) - left, line(row + 1, rows, room.height) - top));
            Cell { at, outer: Edges { top: row == 0, right: column + 1 == columns, bottom: row + 1 == rows, left: column == 0 }, pulled }
        })
        .collect()
}

impl Readest {
    /// The window's first book, which has the others.
    fn first(&self, cx: &Context<Self>) -> Option<Entity<Self>> {
        match &self.parallel.first {
            Some(first) => first.upgrade(),
            None => Some(cx.entity()),
        }
    }

    /// One of the others by its place, unless that is the first's.
    fn other(&self, at: usize) -> Option<Entity<Self>> {
        self.parallel.others.get(at.checked_sub(1)?).cloned()
    }

    /// The book that a key is for, if it isn't this one.
    pub fn hears(&self, cx: &App) -> Option<Entity<Self>> {
        if self.parallel.others.is_empty() || self.lock.is_some() || self.is_busy() {
            return None;
        }
        self.parallel.others.iter().find(|o| o.read(cx).is_busy()).cloned().or_else(|| self.other(self.parallel.keys))
    }

    /// Something is open over all that is to be closed first.
    fn is_busy(&self) -> bool {
        self.dialog.is_some() || self.menu.is_some() || self.cover.is_some() || self.learning.is_some()
    }

    /// Whether the phone is to be as this book wants it.
    pub fn has_keys(&self) -> bool {
        self.parallel.others.is_empty() || self.parallel.keys == 0
    }

    /// Has the books beside this one do something, once nothing is being changed.
    pub fn tell_others(&self, cx: &mut Context<Self>, does: impl Fn(&mut Self, &mut Context<Self>) + 'static) {
        let Some(first) = self.first(cx).filter(|_| self.parallel.cell.is_some()) else { return };
        let me = cx.entity();
        cx.defer(move |cx| {
            let mut all = first.read(cx).parallel.others.clone();
            all.push(first);
            all.iter().filter(|o| **o != me).for_each(|o| o.update(cx, &does));
        });
    }

    /// A page was turned here, or scrolled: the others go to the same part of the chapter as many further on as they were.
    pub fn went(&self, section: usize, part: f64, cx: &mut Context<Self>) {
        let Some(mine) = self.parallel.synced else { return };
        self.tell_others(cx, move |o, _| {
            if let Some(theirs) = o.parallel.synced && let Ok(section) = usize::try_from(section as isize - mine + theirs) {
                o.ask(Ask::Along(section, part));
            }
        });
    }

    /// Opens another book beside those that are open; both go together from the start.
    pub fn read_beside(&mut self, hash: &str, window: &mut Window, cx: &mut Context<Self>) {
        let n = self.parallel.others.len() + 2;
        if n > MOST || self.reader.is_none() {
            return;
        }
        let is = |r: &Self| r.reader.as_ref().is_some_and(|r| r.book.hash == hash);
        let side = self.other(self.parallel.side);
        // The new one is in step with the one that it was opened from.
        let synced = match &side {
            Some(side) => side.update(cx, |s, _| *s.parallel.synced.get_or_insert(0)),
            None => *self.parallel.synced.get_or_insert(0),
        };
        let beside = Parallel {
            first: Some(cx.weak_entity()),
            cell: self.cells_of(n, side.as_ref().map_or(self, |s| s.read(cx)), window, cx).pop(),
            synced: Some(synced),
            aside: (is(self) || self.parallel.others.iter().any(|o| is(o.read(cx)))).then(String::new),
            ..Default::default()
        };
        let there = self.there(side.as_ref(), cx);
        let new = cx.new(|cx| Self::new(Some(hash.to_owned()), Vec::new(), beside, window, cx));
        new.update(cx, |new, _| {
            new.focus = self.focus.clone();
            new.shows_beside(there);
        });
        self.focus.focus(window, cx);
        self.leave_side(cx);
        self.parallel.others.push(new);
        (self.parallel.side, self.parallel.keys, self.parallel.there) = (n - 1, n - 1, there);
        if let Some(new) = self.other(n - 1) {
            new.update(cx, |new, cx| new.read_notebook(cx));
        }
        cx.notify();
    }

    /// Whether the sidebar and the notebook are there.
    fn there(&self, side: Option<&Entity<Self>>, cx: &App) -> (bool, bool) {
        let r = side.map_or(self, |s| s.read(cx));
        (r.settings.is_side_bar_visible, r.reader.as_ref().is_some_and(|r| r.notebook.open))
    }

    fn shows_beside(&mut self, (side, notebook): (bool, bool)) {
        self.settings.is_side_bar_visible = side;
        if let Some(r) = &mut self.reader {
            r.notebook.open = notebook;
        }
    }

    /// What was typed in the notebook is that book's still.
    fn leave_side(&mut self, cx: &mut Context<Self>) {
        match self.other(self.parallel.side) {
            Some(side) => side.update(cx, |s, _| s.save_notebook()),
            None => self.save_notebook(),
        }
    }

    /// Before the window is drawn: lets go of the books that were closed, and finds out whose the sidebar is now.
    pub fn settle_books(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.parallel.others.is_empty() {
            return;
        }
        let mut closed = false;
        for k in (1..=self.parallel.others.len()).rev() {
            let gone = self.parallel.others[k - 1].read(cx).reader.is_none();
            if !gone {
                continue;
            }
            closed = true;
            // The next one has the sidebar then.
            let left = self.parallel.others.len();
            let after = |at: usize| if at == k { if k == left { 0 } else { k } } else { at - usize::from(at > k) };
            (self.parallel.side, self.parallel.keys) = (after(self.parallel.side), after(self.parallel.keys));
            let gone = self.parallel.others.remove(k - 1);
            // Why it isn't there.
            if let Some(why) = gone.update(cx, |g, _| g.toast.take()) {
                self.say(why.message, why.kind, cx);
            }
        }
        if self.reader.is_none() && !self.parallel.others.is_empty() {
            // The window is the first one's: that opens the next book in its own place.
            // ponytail: its bars and what is selected in it are gone then.
            let next = self.parallel.others.remove(0);
            let rest = std::mem::take(&mut self.parallel.others);
            let (at, there) = (|at: usize| at.saturating_sub(1), self.parallel.there);
            let (side, keys) = (at(self.parallel.side), at(self.parallel.keys));
            let was = next.update(cx, |n, _| {
                self.parallel.synced = n.parallel.synced;
                n.end_book()
            });
            if rest.is_empty() {
                self.parallel.cell = None;
            }
            if let Some(was) = was {
                (self.here, self.parallel.aside) = (true, was.aside.then(|| was.place.clone()));
                self.open_book(&was.book.hash, window, cx);
                self.pass = None;
                if let Some(r) = &mut self.reader {
                    // Until there is one as large as its place is now.
                    r.page = was.page.clone();
                }
                self.shows_beside(there);
            }
            (self.parallel.others, self.parallel.side, self.parallel.keys) = (rest, side, keys);
        }
        if closed || self.parallel.others.is_empty() {
            let hash = self.reader.as_ref().map(|r| r.book.hash.clone());
            self.set(|s| s.last_open_book = hash);
        }
        if self.parallel.others.is_empty() {
            self.parallel = Parallel::default();
            return;
        }
        // One that shows or hides them, and hasn't got them, takes them over: then they stay.
        let was = self.parallel.there;
        let mut now = vec![(std::mem::take(&mut self.parallel.takes), self.there(None, cx))];
        for o in self.parallel.others.clone() {
            now.push((o.update(cx, |o, _| std::mem::take(&mut o.parallel.takes)), self.there(Some(&o), cx)));
        }
        let side = self.parallel.side;
        let taker = (0..now.len()).filter(|k| *k != side).find(|k| now[*k].0 || now[*k].1 != was);
        // Only one shows its bars: the one that was pressed last.
        if self.phone {
            let keys = self.parallel.keys;
            let rest = |k: usize, this: &mut Self| if k != keys && let Some(r) = &mut this.reader { r.bars = false };
            rest(0, self);
            self.parallel.others.iter().enumerate().for_each(|(k, o)| o.update(cx, |o, _| rest(k + 1, o)));
        }
        let there = match taker {
            Some(k) => (was.0 || now[k].1.0, was.1 || now[k].1.1),
            None => now[side].1,
        };
        if let Some(k) = taker {
            self.leave_side(cx);
            self.parallel.side = k;
        }
        self.parallel.there = there;
        self.shows_beside(there);
        for (k, o) in self.parallel.others.clone().into_iter().enumerate() {
            o.update(cx, |o, cx| {
                o.shows_beside(there);
                if taker == Some(k + 1) {
                    o.read_notebook(cx);
                }
            });
        }
        if taker == Some(0) {
            self.read_notebook(cx);
        }
    }

    /// The sidebar goes on to the next book.
    pub fn next_side(&mut self, cx: &mut Context<Self>) {
        let Some(first) = self.first(cx) else { return };
        cx.defer(move |cx| first.update(cx, |f, cx| {
            f.leave_side(cx);
            let p = &mut f.parallel;
            p.side = (p.side + 1) % (p.others.len() + 1);
            p.keys = p.side;
            match f.other(f.parallel.side) {
                Some(side) => side.update(cx, |s, cx| s.read_notebook(cx)),
                None => f.read_notebook(cx),
            }
            cx.notify();
        }));
    }

    /// Where so many books are, with the sidebar and the notebook of this one.
    fn cells_of(&self, n: usize, side: &Self, window: &Window, cx: &App) -> Vec<Cell> {
        let room = Self::room(window);
        let keyboard = crate::device::around().keyboard;
        let pulled = self.pull.is_some() || self.parallel.others.iter().any(|o| o.read(cx).pull.is_some());
        let wide = room.width - px(side.beside(window) + side.beside_end(window));
        cells(n, size(wide, room.height), room.width < room.height + keyboard, self.parallel.split, pulled)
    }

    /// The page of the open book, or those of all.
    pub fn render_pages(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let others = self.parallel.others.clone();
        if others.is_empty() {
            return self.render_open(window, cx).into_any_element();
        }
        for (k, o) in others.iter().enumerate() {
            let leads = self.parallel.keys == k + 1;
            o.update(cx, |o, cx| {
                (o.tall, o.room, o.slim, o.phone, o.inset) = (self.tall, self.room, self.slim, self.phone, self.inset);
                o.theme = Theme::of(&o.settings, true, window);
                o.picked(cx);
                o.hush();
                if o.sheet.moves() {
                    window.request_animation_frame();
                }
                if leads {
                    o.settle_phone();
                }
            });
        }
        let side = self.other(self.parallel.side);
        let (pinned, notebook, there) = (self.settings.is_side_bar_pinned && !self.slim, self.settings.is_notebook_pinned && !self.slim, self.parallel.there);
        let cells = self.cells_of(others.len() + 1, side.as_ref().map_or(self, |s| s.read(cx)), window, cx);
        let place = |page: AnyElement, id: gpui::EntityId, cell: &Cell| {
            div().id(("book", id)).absolute().left(cell.at.left()).top(cell.at.top()).w(cell.at.size.width).h(cell.at.size.height).flex().child(page)
        };
        self.parallel.cell = Some(cells[0]);
        let mut pages = vec![place(self.render_open(window, cx).into_any_element(), cx.entity_id(), &cells[0])];
        for (o, cell) in others.iter().zip(&cells[1..]) {
            let page = o.update(cx, |o, cx| {
                o.parallel.cell = Some(*cell);
                o.render_open(window, cx).into_any_element()
            });
            pages.push(place(page, o.entity_id(), cell));
        }
        // The keys are for the book that was pressed last; over the pages, for the one whose the sidebar is.
        let (this, over) = (cx.entity().downgrade(), there.0 && !pinned || there.1 && !notebook);
        let busy = self.is_busy() || others.iter().any(|o| o.read(cx).is_busy());
        // A phone's bar is under all pages.
        let keys = self.other(self.parallel.keys);
        let low = { let r = keys.as_ref().map_or(&*self, |k| k.read(cx)); (r.phone && r.has_bars()).then(|| if r.tray.is_some() { 0. } else { r.tall - crate::slim::high().0 - f32::from(r.inset.bottom + r.over_window().bottom) }) };
        let presses = canvas(|_, _, _| (), {
            let cells = cells.clone();
            move |b, _, window, _| window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && !busy && low.is_none_or(|low| f32::from(e.position.y) < low) {
                    let on = cells.iter().position(|c| (c.at + b.origin).contains(&e.position)).filter(|_| !over);
                    let _ = this.update(cx, |this, _| this.parallel.keys = on.unwrap_or(this.parallel.side));
                }
            })
        });
        let bars = self.has_bars() || others.iter().any(|o| o.read(cx).has_bars());
        let divider = (cells.len() == 2).then(|| self.render_divider(&cells, bars, cx));
        div().id("books").relative().flex_1().min_w_0().h_full().overflow_hidden().child(presses.absolute().size_full()).children(pages).children(divider).into_any_element()
    }

    /// Between two books: drags them wider and narrower.
    fn render_divider(&self, cells: &[Cell], bars: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (upright, seam) = (cells[1].outer.left, cells[1].at.origin);
        let all = if upright { cells[1].at.bottom() } else { cells[1].at.right() };
        let split = self.parallel.split.unwrap_or(0.5);
        let grip = div().rounded_full().bg(self.theme.text.opacity(0.5));
        div()
            .id("Resize Books")
            .role(gpui::Role::Slider)
            .aria_label("Resize Books")
            .occlude()
            .absolute()
            .flex()
            .items_center()
            .justify_center()
            .map(|el| match upright {
                // It gives way to the bars that meet there, or are beside it.
                true => el.left_0().right_0().map(|el| if bars { el.top(seam.y - px(6.)).h(px(12.)) } else { el.top(seam.y - px(16.)).h(px(32.)) }).cursor(CursorStyle::ResizeUpDown).child(grip.h(px(4.)).w(px(40.))),
                false => el.left(seam.x - px(16.)).w(px(32.)).top_0().bottom_0().when(bars, |el| el.top(px(crate::reader::HEADER)).bottom(px(crate::reader::FOOTER))).cursor(CursorStyle::ResizeLeftRight).child(grip.w(px(4.)).h(px(40.))),
            })
            .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                this.pull = Some(Pull::Books { upright, from: f32::from(if upright { e.position.y } else { e.position.x }), split, all: f32::from(all) });
                cx.notify();
            }))
            .child(ui::finger())
    }

    /// The divider is pulled to here.
    pub fn pull_books(&mut self, pull: Pull, to: Point<Pixels>) {
        let Pull::Books { upright, from, split, all } = pull else { return };
        let to = f32::from(if upright { to.y } else { to.x });
        self.parallel.split = Some(((split + (to - from) / all) * 100.).round().clamp(20., 80.) / 100.);
    }

    /// The book whose the sidebar and the notebook are, if it isn't this one.
    pub fn on_side(&self) -> Option<Entity<Self>> {
        self.other(self.parallel.side)
    }

    fn has_bars(&self) -> bool {
        self.menu == Some(Menu::Page) || self.reader.as_ref().is_some_and(|r| r.near())
    }

    /// In the book's menu: the books that can be opened beside it, and whether their pages go together.
    pub fn parallel_items(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        const NAME: &str = "Parallel Read";
        let t = self.theme;
        // This is of the side's book, which another may have been opened from.
        let (more, synced) = (self.parallel.cell.is_some(), self.parallel.synced.is_some());
        let mut out = vec![self.fold(NAME, NAME, ui::check(more && synced), 10., cx).into_any_element()];
        let books: Vec<_> = lock(&self.library).on_shelf().filter(|b| b.downloaded_at.is_some() && b.can_open()).take(20).cloned().collect();
        out.extend(self.unfolds(NAME, |el| el.child(div().id("books beside").max_h(px(240.)).overflow_y_scroll().children(books.iter().map(|book| {
            let hash = book.hash.clone();
            let cover = div().size_full().flex().items_center().justify_center().child(div().flex_none().child(self.render_cover(book, 16.)));
            div().id(gpui::SharedString::from(&hash)).child(
                ui::item_of(book.title.clone().into(), div().max_w(px(144.)).truncate().child(ui::said(book.title.clone())), Some(cover), &t)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.menu = None;
                        let (Some(first), hash) = (this.first(cx), hash.clone()) else { return };
                        window.defer(cx, move |window, cx| first.update(cx, |f, cx| f.read_beside(&hash, window, cx)));
                        cx.notify();
                    })),
            )
        })))).map(IntoElement::into_any_element));
        if more {
            out.push(self.pick(if synced { "Exit Parallel Sync" } else { "Enter Parallel Sync" }, "", cx, move |this, _, cx| this.keep_together(!synced, cx)).into_any_element());
        }
        out
    }

    /// All books go together from the chapters they are at now, or each by itself.
    fn keep_together(&mut self, on: bool, cx: &mut Context<Self>) {
        let does = move |this: &mut Self| this.parallel.synced = on.then(|| this.chapter_here().unwrap_or(0) as isize);
        does(self);
        self.tell_others(cx, move |o, _| does(o));
    }

    /// The chapter, or the page of a PDF, that the reader is at.
    fn chapter_here(&self) -> Option<usize> {
        let r = self.reader.as_ref()?;
        if !r.place.is_empty() {
            return cfi::section(&r.place);
        }
        // It wasn't gone on from where it was opened.
        let open = lock(&self.library).open_book(&r.book.hash).ok()?;
        let place = open.config().location.clone()?;
        cfi::section(&place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn books_share_the_window_as_in_readest() {
        let room = size(px(1001.), px(700.));
        let all = |n, stacked, split| cells(n, room, stacked, split, false).into_iter().map(|c| {
            let b = c.at.map(f32::from);
            (b.origin.x, b.origin.y, b.size.width, b.size.height, [c.outer.top, c.outer.right, c.outer.bottom, c.outer.left])
        }).collect::<Vec<_>>();
        assert_eq!(all(2, false, None), [(0., 0., 501., 700., [true, false, true, true]), (501., 0., 500., 700., [true, true, true, false])]);
        assert_eq!(all(2, true, Some(0.2)), [(0., 0., 1001., 140., [true, true, false, true]), (0., 140., 1001., 560., [false, true, true, true])]);
        // The divider is only between two.
        assert_eq!(all(3, true, Some(0.2))[2], (0., 350., 501., 350., [false, false, true, true]));
        assert_eq!(all(9, false, None)[8], (667., 467., 334., 233., [false, true, true, false]));
    }
}
