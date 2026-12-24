//! The sidebar of an open book: its contents, highlights and bookmarks, and the search in it.

use crate::{
    Menu, Readest,
    drags_window,
    field::{Field, Typed},
    reader::Reader,
    theme,
    ui::{self, Scroll, icon},
};
use futures::{StreamExt, channel::mpsc};
use gpui::{
    Anchor, AnyElement, ClipboardItem, Context, Div, Entity, Focusable, FontWeight, HighlightStyle, ListAlignment, ListState, SharedString,
    StyledText, Task, Window, div, list, prelude::*, px,
};
use readest_core::{
    cfi,
    epub::TocItem,
    library::Note,
    reader::{Ask, Spot},
    search::{self, Found},
};
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Contents,
    Notes,
    Bookmarks,
}

pub struct Side {
    pub tab: Tab,
    /// The rows of the contents, and which entries those are: some are folded away.
    pub list: ListState,
    listed: Vec<usize>,
    unfolded: HashSet<usize>,
    sorted: bool,
    /// The rows of the notes, bookmarks or search results.
    rows: ListState,
    searching: bool,
    field: Entity<Field>,
    found: Arc<Vec<(usize, Vec<Found>)>>,
    /// Chapters of results that are closed.
    closed: HashSet<usize>,
    /// Still looking; ends the search when it is dropped.
    task: Option<Task<()>>,
}

#[derive(Clone)]
enum Row {
    Chapter(usize, String, usize),
    Found(usize, usize),
    Note(Box<Note>),
}

/// The entries of the contents that this one is under.
fn around(all: &[TocItem], of: Option<usize>) -> HashSet<usize> {
    let mut out = HashSet::new();
    if let Some(mut i) = of.filter(|&i| i < all.len()) {
        while let Some(up) = (0..i).rev().find(|&k| all[k].depth < all[i].depth) {
            out.insert(up);
            i = up;
        }
    }
    let one = all.iter().filter(|c| c.depth == 0).count() == 1 && all.len() > 1;
    if out.is_empty() && one {
        out.insert(0);
    }
    out
}

/// The entries that are seen, in their order: those under one that is open; by their pages, if those are given.
fn listed(all: &[TocItem], open: &HashSet<usize>, by: Option<&[u64]>) -> Vec<usize> {
    fn go(all: &[TocItem], open: &HashSet<usize>, by: Option<&[u64]>, from: usize, to: usize, out: &mut Vec<usize>) {
        // Each with what is under it.
        let mut parts: Vec<(usize, usize)> = Vec::new();
        for i in from..to {
            match parts.last_mut() {
                Some(p) if all[i].depth > all[p.0].depth => p.1 = i + 1,
                _ => parts.push((i, i + 1)),
            }
        }
        if let Some(by) = by {
            parts.sort_by_key(|p| by.get(p.0).copied().unwrap_or(0));
        }
        for (i, end) in parts {
            out.push(i);
            if open.contains(&i) {
                go(all, open, by, i + 1, end, out);
            }
        }
    }
    let mut out = Vec::new();
    go(all, open, by, 0, all.len(), &mut out);
    out
}

impl Side {
    pub fn new(window: &mut Window, cx: &mut Context<Readest>) -> Self {
        let field = cx.new(|cx| Field::new("Search...", cx));
        cx.subscribe_in(&field, window, |this, field, typed: &Typed, window, cx| {
            match typed {
                Typed::Changed | Typed::Enter => {
                    let text = field.read(cx).text().trim().to_owned();
                    this.search(text, matches!(typed, Typed::Enter), window, cx);
                }
                Typed::Escape => this.leave_search(window, cx),
                Typed::Next(_) => this.focus.focus(window, cx),
            }
            cx.notify();
        })
        .detach();
        let list = || ListState::new(0, ListAlignment::Top, px(400.));
        Self { tab: Tab::Contents, list: list(), listed: Vec::new(), unfolded: HashSet::new(), sorted: false, rows: list(), searching: false, field, found: Arc::default(), closed: HashSet::new(), task: None }
    }

    /// The one after this.
    pub fn next_tab(&mut self) {
        self.show(match self.tab { Tab::Contents => Tab::Notes, Tab::Notes => Tab::Bookmarks, Tab::Bookmarks => Tab::Contents });
    }

    /// False if something else was shown.
    pub fn show_contents(&mut self) -> bool {
        let there = self.tab == Tab::Contents && !self.searching;
        self.show(Tab::Contents);
        there
    }

    pub fn show(&mut self, tab: Tab) {
        (self.tab, self.searching) = (tab, false);
        self.rows.reset(0);
    }

    /// The page turned; into another chapter, that comes into view.
    pub fn turned(&mut self, contents: Option<usize>, chapter: bool, all: &[TocItem], numbers: &[u64]) {
        if !chapter && contents.is_some() {
            return;
        }
        self.unfolded = around(all, contents);
        self.lists(all, numbers);
        if let Some(row) = contents.and_then(|i| self.listed.iter().position(|&l| l == i)) {
            // The row for where the reader is moved.
            self.list.scroll_to(gpui::ListOffset { item_ix: row.saturating_sub(4), offset_in_item: px(0.) });
        }
    }

    /// The rows of the contents anew.
    fn lists(&mut self, all: &[TocItem], numbers: &[u64]) {
        self.listed = listed(all, &self.unfolded, self.sorted.then_some(numbers));
        self.list.reset(self.listed.len());
    }

    /// Opens an entry of the contents that has others under it, or closes it.
    fn fold(&mut self, i: usize, all: &[TocItem], numbers: &[u64]) {
        if !self.unfolded.remove(&i) {
            self.unfolded.insert(i);
        }
        let at = self.list.logical_scroll_top();
        self.lists(all, numbers);
        self.list.scroll_to(at);
    }

    /// By page, or as the book has them.
    pub fn sort(&mut self, sorted: bool, all: &[TocItem], numbers: &[u64]) {
        if self.sorted != sorted || self.listed.is_empty() {
            self.sorted = sorted;
            self.lists(all, numbers);
        }
    }

    pub fn noted(&mut self) {
        self.rows.reset(0);
    }

    /// The notes in the book's order.
    pub fn in_order(&self, r: &Reader) -> Vec<Note> {
        let mut notes: Vec<Note> = r.notes.to_vec();
        notes.sort_by(|a, b| match (a.cfi.is_empty(), b.cfi.is_empty()) {
            (false, false) if !r.fixed => cfi::compare(&a.cfi, &b.cfi),
            _ => a.page.unwrap_or(0.).total_cmp(&b.page.unwrap_or(0.)),
        });
        notes
    }

    /// The contents entry a note is under.
    pub fn contents_of(&self, r: &Reader, note: &Note) -> Option<usize> {
        let section = if r.fixed || note.cfi.is_empty() { note.page.map(|p| p as usize - 1) } else { cfi::section(&note.cfi) };
        section.and_then(|s| self.entry(r, s))
    }

    fn entry(&self, r: &Reader, section: usize) -> Option<usize> {
        r.contents.iter().rposition(|c| c.section <= section)
    }

    fn rows(&self, r: &Reader) -> Vec<Row> {
        let mut rows = Vec::new();
        if self.searching {
            let mut last = None;
            for (i, (section, found)) in self.found.iter().enumerate() {
                let of = self.entry(r, *section).unwrap_or(usize::MAX);
                if last != Some(of) {
                    let count = self.found.iter().filter(|f| self.entry(r, f.0).unwrap_or(usize::MAX) == of).map(|f| f.1.len()).sum();
                    let title = r.contents.get(of).map_or_else(|| format!("Page {}", section + 1), |c| c.label.clone());
                    rows.push(Row::Chapter(of, title, count));
                    last = Some(of);
                }
                if !self.closed.contains(&of) {
                    rows.extend((0..found.len()).map(|k| Row::Found(i, k)));
                }
            }
            return rows;
        }
        let kind = if self.tab == Tab::Notes { "annotation" } else { "bookmark" };
        let mut last = None;
        let notes = self.in_order(r);
        let notes: Vec<_> = notes.into_iter().filter(|n| n.kind == kind || kind == "annotation" && n.kind == "ink").collect();
        for note in &notes {
            let of = self.contents_of(r, note).unwrap_or(usize::MAX);
            if last != Some(of) {
                let count = notes.iter().filter(|n| self.contents_of(r, n).unwrap_or(usize::MAX) == of).count();
                rows.push(Row::Chapter(of, r.contents.get(of).map(|c| c.label.clone()).unwrap_or_default(), count));
                last = Some(of);
            }
            if !self.closed.contains(&of) {
                rows.push(Row::Note(Box::new(note.clone())));
            }
        }
        rows
    }
}

impl Readest {
    pub fn show_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set(|s| s.is_side_bar_visible = true);
        let Some(r) = &mut self.reader else { return };
        (r.side.searching, r.side.closed) = (true, HashSet::new());
        r.side.rows.reset(0);
        r.side.field.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    pub fn search_for(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.show_search(window, cx);
        let Some(r) = &self.reader else { return };
        r.side.field.update(cx, |f, cx| f.set(text, cx));
        self.search(text.to_owned(), true, window, cx);
    }

    fn leave_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reader {
            (r.side.searching, r.side.task) = (false, None);
            r.side.rows.reset(0);
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Looks for words in the book on another thread, once the typing pauses.
    fn search(&mut self, text: String, at_once: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        (r.side.found, r.side.task) = (Arc::default(), None);
        r.side.rows.reset(0);
        // One letter is in every line, except in scripts where it is a word.
        if text.is_empty() || (text.len() == 1 && !at_once) {
            return;
        }
        let path = r.path.clone();
        r.side.task = Some(cx.spawn_in(window, async move |this, cx| {
            if !at_once {
                cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
            }
            let (sender, mut found) = mpsc::unbounded();
            let looking = cx.background_spawn(async move {
                // Ends when nothing listens any more.
                search::search(&path, &text, |section, results| sender.unbounded_send((section, results)).is_ok())
            });
            while let Some(results) = found.next().await {
                let going = this.update(cx, |this, cx| {
                    if let Some(r) = &mut this.reader {
                        Arc::make_mut(&mut r.side.found).push(results);
                    }
                    cx.notify();
                });
                if going.is_err() {
                    return;
                }
            }
            let result = looking.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(r) = &mut this.reader {
                    r.side.task = None;
                }
                if let Err(e) = result {
                    this.say(e, true, cx);
                }
                cx.notify();
            });
        }));
    }

    pub fn render_side(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let side = &r.side;
        let pinned = self.settings.is_side_bar_pinned;
        let searching = side.searching;
        let menu = self.menu == Some(Menu::Book);
        let header = drags_window(div().id("side-header")).h_11().flex_none().pl_3().pr_2().flex().items_center().child(self.side_button(cx).occlude()).child(div().flex_1()).child(
            div()
                .flex()
                .items_center()
                .gap_4()
                .child(ui::button("FiSearch", 18., "Search", &t).occlude().when(searching, |b| b.bg(t.base300.opacity(0.7))).on_click(cx.listener(
                    move |this, _, window, cx| if searching { this.leave_search(window, cx) } else { this.show_search(window, cx) },
                )))
                .child(div().relative().child(self.bar_icon("MdOutlineMenu", 20., "Book Menu", Menu::Book, t.text, cx)).when(menu, |el| {
                    let hash = r.book.hash.clone();
                    let some = r.notes.iter().any(|n| n.kind == "annotation");
                    let export = if some {
                        self.pick("Export Annotations", "", cx, |this, window, cx| this.export_notes(window, cx))
                    } else {
                        ui::item("Export Annotations", "", &t).opacity(0.4).cursor_default()
                    };
                    let marked = r.notes.iter().filter(|n| n.kind == "annotation").count();
                    let clear = match marked {
                        0 => ui::item("Clear Annotations", "", &t).opacity(0.4).cursor_default(),
                        _ => self.pick("Clear Annotations", "", cx, move |this, _, _| this.dialog = Some(crate::dialogs::Dialog::Clear(marked))),
                    };
                    let sorted = self.settings.sorted_t_o_c;
                    el.child(ui::drop_down(
                        Anchor::TopCenter,
                        ui::menu(&t)
                            .min_w(px(220.))
                            .child(self.pick("Book Details", "", cx, move |this, _, cx| this.show_details(&hash, cx)))
                            .children(self.link_items(cx))
                            .child(ui::rule(&t))
                            .child(self.pick("Proofread", "", cx, |this, _, cx| this.show_rules(cx)))
                            .child(ui::rule(&t))
                            .child(export)
                            .child(clear)
                            .child(self.pick("Sort TOC by Page", ui::check(sorted), cx, move |this, _, _| {
                                this.set(|s| s.sorted_t_o_c = !sorted);
                                if let Some(r) = &mut this.reader {
                                    let (all, numbers) = (r.contents.clone(), r.numbers.clone());
                                    r.side.sort(!sorted, &all, &numbers);
                                }
                            }))
                            .child(self.pick("Reload Page", "", cx, |this, _, _| this.ask(Ask::Reload)).child(div().text_xs().text_color(t.faint(0.6)).child("Shift+R")))
                            .child(ui::rule(&t))
                            .child(self.pick("About Readest", "", cx, |this, _, _| this.show_about())),
                    ))
                }))
                .child(
                    ui::round(if pinned { "MdPushPin" } else { "MdOutlinePushPin" }, 24., 15., if pinned { "Unpin Sidebar" } else { "Pin Sidebar" }, &t)
                        .occlude()
                        .ml_1()
                        .mr_1()
                        .when(pinned, |b| b.bg(t.base300))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.set(|s| {
                                s.is_side_bar_pinned = !s.is_side_bar_pinned;
                                s.is_side_bar_visible = s.is_side_bar_pinned;
                            });
                            cx.notify();
                        })),
                ),
        );
        let hash = r.book.hash.clone();
        let card = div()
            .h(px(81.))
            .flex_none()
            .px_3()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(t.base300.opacity(0.6))
            .child(div().mr_4().child(self.render_cover(&r.book, 32.4)))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().line_clamp(2).font_weight(FontWeight::SEMIBOLD).child(r.book.title.clone()))
                    .child(div().truncate().text_xs().line_height(px(16.)).child(r.book.author.clone())),
            )
            .child(ui::button("MdInfoOutline", 18., "Show Book Details", &t).mr(px(-4.)).on_click(cx.listener(move |this, _, _, cx| {
                this.show_details(&hash, cx);
                cx.notify();
            })));
        let typed = !side.field.read(cx).text().is_empty();
        let search = searching.then(|| {
            div().h_12().flex_none().p_2().child(
                div()
                    .h_8()
                    .px_3()
                    .flex()
                    .items_center()
                    .gap_2()
                    .rounded_lg()
                    .bg(t.base100)
                    .child(icon("FaSearch", 14., t.faint(0.5)))
                    .child(div().flex_1().min_w_0().h_5().font_weight(FontWeight::LIGHT).child(side.field.clone()))
                    .when(typed, |el| {
                        el.child(div().id("clear").cursor_pointer().child(icon("IoMdCloseCircle", 16., t.faint(0.6))).on_click(cx.listener(|this, _, window, cx| {
                            this.search_for("", window, cx);
                        })))
                    }),
            )
        });
        let body = match side.tab {
            Tab::Contents if !searching => self.render_contents(cx).into_any_element(),
            _ => self.render_rows(window, cx).into_any_element(),
        };
        let tab = |name: &'static str, label: &'static str, tab: Tab, cx: &mut Context<Self>| {
            let on = side.tab == tab;
            div()
                .id(label)
                .role(gpui::Role::Tab)
                .aria_label(label)
                .aria_selected(on)
                .when(!on, |el| el.tooltip(ui::tip(label, &t)))
                .flex_1()
                .m(px(6.))
                .h_10()
                .flex()
                .items_center()
                .justify_center()
                .rounded_lg()
                .cursor_pointer()
                .when(on, |el| el.bg(t.base300.opacity(0.85)))
                .when(!on, |el| el.hover(move |s| s.bg(t.base300.opacity(0.5))))
                .child(icon(name, 20., t.text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(r) = &mut this.reader {
                        r.side.show(tab);
                    }
                    cx.notify();
                }))
        };
        div()
            .id("sidebar")
            .occlude()
            .w(px(Self::panel_width(&self.settings.side_bar_width, window)))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .bg(t.base200)
            .relative()
            .children(self.textured(theme::written(t.base200), cx))
            .child(header)
            .children(search)
            .child(card)
            .child(div().relative().flex_1().min_h_0().child(body))
            .when(!searching, |el| {
                el.child(
                    div()
                        .flex_none()
                        .flex()
                        .border_t_1()
                        .border_color(t.base300.opacity(0.5))
                        .child(tab("IoIosList", "TOC", Tab::Contents, cx))
                        .child(tab("PiNotePencil", "Annotate", Tab::Notes, cx))
                        .child(tab("MdBookmarkBorder", "Bookmark", Tab::Bookmarks, cx)),
                )
            })
    }

    fn render_contents(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let state = r.side.list.clone();
        let lines = list(
            state.clone(),
            cx.processor(move |this, row: usize, _, cx| {
                let Some(r) = &this.reader else { return div().into_any_element() };
                let Some(&i) = r.side.listed.get(row) else { return div().into_any_element() };
                let Some(entry) = r.contents.get(i) else { return div().into_any_element() };
                let page = r.page.as_ref();
                let here = page.is_some_and(|p| p.contents == Some(i));
                let inset = px(12. * (entry.depth as f32 + 1.));
                let more = r.contents.get(i + 1).is_some_and(|c| c.depth > entry.depth).then(|| {
                    let open = r.side.unfolded.contains(&i);
                    div().id("fold").role(gpui::Role::Button).aria_label(if open { "Collapse" } else { "Expand" }).flex_none().p_3().m(px(-12.)).cursor_pointer()
                        .child(icon("Triangle", 8., t.text).when(open, |el| el.with_transformation(gpui::Transformation::rotate(gpui::percentage(0.25)))))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(r) = &mut this.reader {
                                let (all, numbers) = (r.contents.clone(), r.numbers.clone());
                                r.side.fold(i, &all, &numbers);
                            }
                            cx.notify();
                        }))
                });
                let number = |n: Option<u64>| div().flex_none().pl(px(2.)).pr_1().text_xs().line_height(px(16.)).text_color(t.faint(0.5)).children(n.map(|n| n.to_string()));
                let line = div()
                    .id(i)
                    .w_full()
                    .px_2()
                    .pt(px(1.))
                    .child(
                        div()
                            .id(SharedString::from(entry.label.clone()))
                            .role(gpui::Role::Button)
                            .aria_label(entry.label.clone())
                            .pl(inset)
                            .py_2()
                            .flex()
                            .items_center()
                            .rounded_md()
                            .cursor_pointer()
                            .hover(move |s| s.bg(t.base300.opacity(0.75)))
                            .children(more)
                            .child(div().ml_2().flex_1().min_w_0().mr(px(-3.)).child(entry.label.clone()))
                            .child(number(r.numbers.get(i).copied()))
                            .on_click(cx.listener(move |this, _, _, cx| this.go(Ask::Contents(i), cx))),
                    )
                    .when(here, |el| {
                        el.child(
                            div()
                                .mt(px(1.))
                                .pl(px(12. * (entry.depth as f32 + 1.) + 8.))
                                .py_2()
                                .flex()
                                .items_center()
                                .rounded_md()
                                .bg(t.base300.opacity(0.85))
                                .child(icon("FiBookOpen", 16., t.text))
                                .child(div().ml_2().flex_1().child("Current position"))
                                .child(number(page.map(|p| p.number))),
                        )
                    });
                line.into_any_element()
            }),
        );
        div().size_full().child(lines.size_full()).child(ui::scroll_bar("contents-bar", Scroll::List(state), ui::Bar::Plain))
    }

    fn render_rows(&self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let side = &r.side;
        let rows = Arc::new(side.rows(r));
        let state = side.rows.clone();
        if state.item_count() != rows.len() {
            state.splice(state.item_count().min(rows.len())..state.item_count(), rows.len().saturating_sub(state.item_count()));
        }
        if rows.is_empty() {
            return div().size_full().child(self.render_nothing(cx));
        }
        let count = rows.iter().filter(|r| matches!(r, Row::Note(_))).count();
        let notes = side.tab == Tab::Notes && !side.searching;
        let lines = list(
            state.clone(),
            cx.processor(move |this, i: usize, _, cx| match rows.get(i) {
                Some(row) => div().w_full().px_4().child(this.render_row(row, cx)).into_any_element(),
                None => div().into_any_element(),
            }),
        );
        div()
            .size_full()
            .flex()
            .flex_col()
            .when(notes, |el| {
                el.child(div().h_10().flex_none().px_3().flex().items_center().text_xs().text_color(t.faint(0.6)).child(if count == 1 { "1 Annotation".into() } else { format!("{count} Annotations") }))
            })
            .child(div().relative().flex_1().min_h_0().child(lines.size_full()).child(ui::scroll_bar("rows-bar", Scroll::List(state), ui::Bar::Plain)))
    }

    fn render_nothing(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let side = &r.side;
        let middle = || div().size_full().px_4().flex().flex_col().items_center().justify_center().text_center();
        if side.searching {
            let text = if side.task.is_some() {
                "Searching…"
            } else if side.field.read(cx).text().is_empty() {
                ""
            } else {
                "No results found"
            };
            return middle().justify_start().pt_8().text_color(t.faint(0.6)).child(text).into_any_element();
        }
        let (name, title) = if side.tab == Tab::Notes { ("PiHighlighterFill", "No Annotations") } else { ("RiBookmark3Line", "No Bookmarks") };
        middle()
            .child(icon(name, 96., t.faint(0.5)))
            .child(div().mt_4().font_weight(FontWeight::SEMIBOLD).child(title))
            .map(|el| {
                if side.tab == Tab::Notes {
                    el.child(div().mt_2().text_xs().text_color(t.faint(0.6)).child("Select text to highlight it."))
                } else {
                    el.child(ui::plate("Bookmark This Page", t.text, t.base100, &t).mt_4().h_9().on_click(cx.listener(|this, _, _, _| this.ask(Ask::Bookmark))))
                }
            })
            .into_any_element()
    }

    fn render_row(&self, row: &Row, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        match row {
            Row::Chapter(of, title, count) => {
                let (of, open) = (*of, !r.side.closed.contains(of));
                div()
                    .id(("chapter", of))
                    .mt_1()
                    .p_1()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded_sm()
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.base300))
                    .child(icon("Triangle", 10., t.text).with_transformation(gpui::Transformation::rotate(gpui::percentage(if open { 0.25 } else { 0. }))))
                    .child(div().flex_1().min_w_0().truncate().child(title.clone()))
                    .child(div().text_xs().text_color(t.faint(0.6)).child(count.to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(r) = &mut this.reader {
                            if !r.side.closed.remove(&of) {
                                r.side.closed.insert(of);
                            }
                            r.side.rows.reset(0);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            }
            Row::Found(i, k) => {
                let Some(found) = r.side.found.get(*i).and_then(|f| f.1.get(*k)) else { return div().into_any_element() };
                let before = found.before.trim_start();
                // A few words of it, so that what was found is on the first line.
                let cut = before.char_indices().rev().nth(24).map_or(0, |c| c.0);
                let cut = before[cut..].find(' ').filter(|_| cut > 0).map_or(cut, |s| cut + s + 1);
                let before = format!("…{}", &before[cut..]);
                let text = format!("{before}{}{}", found.text, found.after);
                let red = HighlightStyle { color: Some(theme::hsla(0xef4444)), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
                let text = StyledText::new(text).with_highlights([(before.len()..before.len() + found.text.len(), red)]);
                let spot = found.spot.clone();
                div()
                    .id(SharedString::from(format!("found {i} {k}")))
                    .my_1()
                    .p_2()
                    .rounded_lg()
                    .bg(t.base100)
                    .cursor_pointer()
                    .hover(move |s| s.bg(t.base300))
                    .font_weight(FontWeight::LIGHT)
                    .child(div().line_clamp(3).text_ellipsis().child(text))
                    .on_click(cx.listener(move |this, _, _, cx| this.go(Ask::Go(spot.clone()), cx)))
                    .into_any_element()
            }
            Row::Note(note) => self.render_note(note, cx),
        }
    }

    fn render_note(&self, note: &Note, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (style, color) = (note.style.as_deref().unwrap_or("highlight"), theme::highlight(note.color.as_deref().unwrap_or("yellow")));
        let (marked, drawn) = (note.kind == "annotation", note.kind == "ink");
        let text = note.text.clone().filter(|t| !drawn || !t.is_empty()).unwrap_or_else(|| if drawn { "Drawing".into() } else { String::new() });
        let whole = 0..text.len();
        let look = match style {
            "highlight" => HighlightStyle { background_color: Some(color.opacity(self.settings.highlight_opacity)), ..Default::default() },
            _ => HighlightStyle {
                underline: Some(gpui::UnderlineStyle { thickness: px(2.), color: Some(color.opacity(0.8)), wavy: style == "squiggly" }),
                ..Default::default()
            },
        };
        let words = if marked && !text.is_empty() { StyledText::new(text.clone()).with_highlights([(whole, look)]).into_any_element() } else { text.clone().into_any_element() };
        let act = |name: &'static str, label: &'static str, color: gpui::Hsla| div().id(label).role(gpui::Role::Button).aria_label(label).tooltip(ui::tip(label, &t)).cursor_pointer().hover(|s| s.opacity(0.6)).child(icon(name, 18., color));
        let (go, id) = (note.id.clone(), note.id.clone());
        let page = note.page.map(|p| format!("p {p:.0}")).unwrap_or_default();
        let card: Div = div()
            .flex()
            .gap_2()
            .child(div().size_5().flex_none().flex().items_center().justify_center().rounded_full().bg(t.text.opacity(0.1)).child(icon(
                if drawn { "PiScribbleLoop" } else if !marked { "MdBookmarkBorder" } else if note.note.is_empty() { "PiHighlighterFill" } else { "PiNotePencil" },
                12.,
                t.faint(0.6),
            )))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .when(!note.note.is_empty(), |el| el.child(div().mb_1().child(note.note.clone())))
                    .child(div().line_clamp(3).text_ellipsis().when(!note.note.is_empty(), |el| el.pl_2().border_l_2().border_color(t.base300).text_xs()).child(words)),
            );
        div()
            .id(SharedString::from(note.id.clone()))
            .group("note")
            .my_2()
            .p_2()
            .rounded_lg()
            .bg(t.base100)
            .cursor_pointer()
            .hover(move |s| s.bg(t.base300.opacity(0.55)))
            .child(card)
            .child(
                div()
                    .mt_2()
                    .h_5()
                    .flex()
                    .items_center()
                    .gap_4()
                    .text_xs()
                    .text_color(theme::hsla(0x6b7280))
                    .child(div().flex_1().truncate().child(page))
                    .child(
                        div()
                            .flex()
                            .gap_4()
                            .invisible()
                            .group_hover("note", |s| s.visible())
                            .when(marked, |el| {
                                el.child(act("MdContentCopy", "Copy", t.text).on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                                    this.say("Copied to clipboard", false, cx);
                                })))
                            })
                            .child(act("MdDelete", "Delete", theme::hsla(0xef4444)).on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.ask(Ask::Remove(id.clone()));
                                cx.notify();
                            }))),
                    ),
            )
            .on_click(cx.listener(move |this, _, _, cx| this.go(Ask::Go(Spot::Note(go.clone())), cx)))
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contents_fold() {
        let all: Vec<TocItem> = [0, 1, 2, 1, 0, 1].into_iter().map(|depth| TocItem { label: String::new(), section: 0, fragment: None, depth }).collect();
        assert_eq!(around(&all, Some(2)), HashSet::from([0, 1]));
        assert_eq!(listed(&all, &around(&all, Some(2)), None), [0, 1, 2, 3, 4]);
        assert_eq!(listed(&all, &HashSet::new(), None), [0, 4]);
        assert_eq!(listed(&all, &HashSet::from([0]), Some(&[5, 9, 9, 6, 1, 2])), [4, 0, 3, 1]);
        assert_eq!(around(&all[..4], None), HashSet::from([0]));
    }
}
