//! The sidebar of an open book: its contents, highlights and bookmarks, and the search in it.

use crate::{
    Menu, Readest,
    drags_window,
    field::{Field, Typed},
    find::Finding,
    motion::Fade,
    notes::Notes,
    reader::Reader,
    theme,
    ui::{self, Fades, Raised, Scroll, icon},
};
use gpui::{Anchor, AnyElement, Context, Entity, Focusable, FontWeight, ListAlignment, ListState, SharedString, Window, div, list, prelude::*, px};
use readest_core::{
    cfi,
    epub::TocItem,
    library::Note,
    reader::Ask,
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
    /// The rows of the search results.
    rows: ListState,
    pub searching: bool,
    pub field: Entity<Field>,
    pub finding: Finding,
    /// Chapters of results that are closed.
    closed: HashSet<usize>,
    pub notes: Notes,
    /// Another tab comes in.
    comes: Fade,
}

enum Row {
    Chapter(usize, String, usize),
    Found(usize, usize),
    Count(usize),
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
                Typed::Escape => this.close_search(window, cx),
                Typed::Next(_) => this.focus.focus(window, cx),
            }
            cx.notify();
        })
        .detach();
        let list = || ListState::new(0, ListAlignment::Top, px(400.));
        Self { tab: Tab::Contents, list: list(), listed: Vec::new(), unfolded: HashSet::new(), sorted: false, rows: list(), searching: false, field, finding: Finding::default(), closed: HashSet::new(), notes: Notes::new(window, cx), comes: Fade::eased(0., true) }
    }

    /// The one after this.
    pub fn next_tab(&mut self, cx: &mut gpui::App) {
        self.show(match self.tab { Tab::Contents => Tab::Notes, Tab::Notes => Tab::Bookmarks, Tab::Bookmarks => Tab::Contents }, cx);
    }

    /// False if something else was shown.
    pub fn show_contents(&mut self, cx: &mut gpui::App) -> bool {
        let there = self.tab == Tab::Contents && !self.searching;
        self.show(Tab::Contents, cx);
        there
    }

    pub fn show(&mut self, tab: Tab, cx: &mut gpui::App) {
        if self.tab != tab {
            // Without the time that Readest takes to have the last one go first.
            self.comes = Fade::new(300.);
            self.comes.show(true);
            self.notes.leave(cx);
        }
        (self.tab, self.searching) = (tab, false);
        self.noted();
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

    /// The lists are of something else now.
    pub fn noted(&mut self) {
        self.rows.reset(0);
        self.notes.stale();
    }

    /// The notes in the book's order: which of the reader's each is.
    pub fn in_order(r: &Reader) -> Vec<usize> {
        let mut order: Vec<usize> = (0..r.notes.len()).collect();
        order.sort_by(|&a, &b| match (&r.notes[a], &r.notes[b]) {
            (a, b) if !r.fixed && !a.cfi.is_empty() && !b.cfi.is_empty() => cfi::compare(&a.cfi, &b.cfi),
            (a, b) => a.page.unwrap_or(0.).total_cmp(&b.page.unwrap_or(0.)),
        });
        order
    }

    /// The contents entry a note is under.
    /// ponytail: of entries that share a file, by their page numbers; a note on the page where one starts may be of the one before.
    pub fn contents_of(r: &Reader, note: &Note) -> Option<usize> {
        let section = if r.fixed || note.cfi.is_empty() { note.page.map(|p| p as usize - 1) } else { cfi::section(&note.cfi) }?;
        let last = r.contents.iter().rposition(|c| c.section <= section)?;
        let first = (0..last).rev().take_while(|&k| r.contents[k].section == section).last().unwrap_or(last);
        let starts = |k: &usize| note.page.is_none_or(|p| r.numbers.get(*k).is_none_or(|n| *n as f64 <= p));
        Some((first..=last).rev().find(starts).unwrap_or(first))
    }

    fn rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        for (i, c) in self.finding.chapters.iter().enumerate() {
            rows.push(Row::Chapter(i, c.label.clone(), c.found.len()));
            if !self.closed.contains(&i) {
                rows.extend((0..c.found.len()).map(|k| Row::Found(i, k)));
            }
        }
        let count = self.finding.count();
        if count > 0 && self.finding.task.is_none() {
            rows.push(Row::Count(count));
        }
        rows
    }
}

impl Readest {
    pub fn show_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.set(|s| s.is_side_bar_visible = true);
        let Some(r) = &mut self.reader else { return };
        r.side.searching = true;
        if r.side.tab == Tab::Notes {
            r.side.notes.find.focus_handle(cx).focus(window, cx);
            return cx.notify();
        }
        r.side.closed = HashSet::new();
        r.side.rows.reset(0);
        r.side.field.focus_handle(cx).focus(window, cx);
        r.side.field.update(cx, |f, cx| f.select_all(cx));
        self.recall();
        cx.notify();
    }

    pub fn search_for(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        // The notes have a search of their own.
        if let Some(r) = self.reader.as_mut().filter(|r| r.side.tab == Tab::Notes) {
            r.side.show(Tab::Contents, cx);
        }
        self.show_search(window, cx);
        let Some(r) = &self.reader else { return };
        r.side.field.update(cx, |f, cx| f.set(text, cx));
        self.search(text.to_owned(), true, window, cx);
    }

    pub fn render_side(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let search = self.reader.as_ref().is_some_and(|r| r.side.searching && r.side.tab != Tab::Notes).then(|| self.render_search_bar(cx).into_any_element());
        let r = self.reader.as_ref().expect("an open book");
        let side = &r.side;
        let pinned = self.settings.is_side_bar_pinned;
        let searching = side.searching;
        let menu = self.menu == Some(Menu::Book);
        let slim = self.slim;
        // A phone on its side leaves the contents little height: the card gives way. A keyboard doesn't lay it down.
        let high = self.tall + f32::from(crate::device::around().keyboard);
        let short = high < 640. && (!readest_core::phone() || f32::from(self.room.width) > high);
        let first = match slim {
            true => self.sheet_back("Close", 24., cx, |this, _, _| this.set(|s| s.is_side_bar_visible = false)),
            false => self.side_button(cx).occlude(),
        };
        let header = drags_window(div().id("side-header")).h_11().flex_none().pl(px(if slim { 6. } else { 12. })).pr_2().flex().items_center().child(first).child(div().flex_1()).child(
            div()
                .flex()
                .items_center()
                .gap(px(if slim { 32. } else { 16. }))
                .child(ui::button("FiSearch", 18., if searching { "Hide Search Bar" } else { "Show Search Bar" }, &t).occlude().when(searching, |b| b.bg(t.base300.opacity(0.7))).on_click(cx.listener(
                    move |this, _, window, cx| if searching { this.close_search(window, cx) } else { this.show_search(window, cx) },
                )))
                .child(div().relative().child(self.bar_icon("MdOutlineMenu", 20., "Book Menu", Menu::Book, t.text, cx)).when(menu, |el| {
                    let hash = r.book.hash.clone();
                    let marked = r.notes.iter().filter(|n| n.kind == "annotation").count();
                    let clear = match marked {
                        0 => ui::item("Clear Annotations", "", &t).opacity(0.4).cursor_default(),
                        _ => self.pick("Clear Annotations", "", cx, move |this, _, _| this.dialog = Some(crate::dialogs::Dialog::Clear(marked))),
                    };
                    let sorted = self.settings.sorted_t_o_c;
                    let mut top: Vec<AnyElement> = short.then(|| self.pick("Book Details", "", cx, move |this, _, cx| this.show_details(&hash, cx)).into_any_element()).into_iter().collect();
                    // Each part but the first begins with a line.
                    let links = self.link_items(cx).into_iter().skip(usize::from(!short));
                    top.extend(links);
                    if !top.is_empty() {
                        top.push(ui::rule(&t).into_any_element());
                    }
                    el.child(ui::drop_by(
                        4.,
                        if slim { Anchor::TopRight } else { Anchor::TopCenter },
                        ui::menu(&t)
                            .min_w(px(220.))
                            .children(top)
                            .child(self.pick("Proofread", "", cx, |this, _, cx| this.show_rules(cx)))
                            .child(ui::rule(&t))
                            .child(self.pick("Export Annotations", "", cx, |this, _, cx| this.show_export(cx)))
                            .child(self.pick("Import Annotations", "", cx, |this, _, _| this.dialog = Some(crate::dialogs::Dialog::Import)))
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
                .when(!slim, |el| el.child(
                    ui::round(if pinned { "MdPushPin" } else { "MdOutlinePushPin" }, 24., ui::big(15.), if pinned { "Unpin Sidebar" } else { "Pin Sidebar" }, &t)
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
                )),
        );
        let (hash, cover) = (r.book.hash.clone(), r.book.clone());
        let wide = if slim { f32::from(Self::room(window).width) } else { Self::panel_width(&self.settings.side_bar_width, window) };
        let card = div()
            .h(px(81.))
            .flex_none()
            .px_3()
            .flex()
            .items_center()
            .border_b_1()
            .border_color(t.base300.opacity(0.6))
            .child(
                // Cut off a bit above and below, where it is higher than its place.
                div().id("View Book Cover").role(gpui::Role::Button).aria_label("View Book Cover").mr_4().flex_none().max_h_16().flex().items_center().overflow_hidden().rounded(px(2.)).raised(&t, Styled::shadow_md).cursor_pointer()
                    .child(self.render_cover(&r.book, ((wide - 24.) * 0.15).min(48.)))
                    .on_click(cx.listener(move |this, _, window, cx| this.view_cover(&cover, window, cx))),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(div().w(gpui::relative(0.9)).line_clamp(2).text_ellipsis().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).child(r.book.title.clone()))
                    .child(div().truncate().text_xs().line_height(px(16.)).opacity(0.75).child(r.book.author.clone())),
            )
            .child(ui::round("MdInfoOutline", 24., ui::big(18.), "Show Book Details", &t).bg(gpui::transparent_black()).on_click(cx.listener(move |this, _, _, cx| {
                this.show_details(&hash, cx);
                cx.notify();
            })));
        // Until something is looked for, the contents stay.
        let results = searching && side.tab != Tab::Notes && (side.finding.count() > 0 || side.finding.progress > 0. || side.finding.task.is_some());
        let body = match side.tab {
            _ if results => self.render_rows(cx).into_any_element(),
            Tab::Contents => self.render_contents(cx).into_any_element(),
            _ => self.render_notes(cx).into_any_element(),
        };
        let comes = if t.eink { 1. } else { side.comes.show_now() };
        if comes < 1. {
            window.request_animation_frame();
        }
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
                .h(px(if slim { 52. } else { 40. }))
                .flex()
                .items_center()
                .justify_center()
                .rounded_lg()
                .cursor_pointer()
                .when(on, |el| el.bg(t.base300.opacity(0.85)))
                .when(!on, |el| el.hover(move |s| s.bg(t.base300.opacity(0.5)))).fades_in(t, 200.)
                .child(icon(name, ui::big(20.), t.text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if on && slim {
                        // Back to the page, with its bars.
                        this.set(|s| s.is_side_bar_visible = false);
                    }
                    if let Some(r) = &mut this.reader {
                        r.bars |= on && slim;
                        r.side.show(tab, cx);
                    }
                    cx.notify();
                }))
        };
        div()
            .id("sidebar")
            .occlude()
            .w(px(wide))
            .map(|el| if slim { el.flex_1().min_h_0().text_size(px(16.)).line_height(px(24.)) } else { el.flex_none().h_full() })
            .flex()
            .flex_col()
            .bg(t.base200)
            .relative()
            .children(self.textured(theme::written(t.base200), cx))
            .child(header)
            .children(search)
            .when(!short, |el| el.child(card))
            .child(div().relative().flex_1().min_h_0().when(comes < 1., |el| el.opacity(comes)).child(body))
            .when(!results, |el| {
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
        let (t, slim) = (self.theme, self.slim);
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
                        .child(ui::turns(("fold", i), icon("Triangle", 8., t.text), if open { 0.25 } else { 0. }, &t))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(r) = &mut this.reader {
                                let (all, numbers) = (r.contents.clone(), r.numbers.clone());
                                r.side.fold(i, &all, &numbers);
                            }
                            cx.notify();
                        }))
                });
                // One above the other, with a line between them where there is no pointer to say which it is on.
                let rowed = || div().w_full().pt(px(1.)).pl_2().map(|el| if slim { el.pr_4().border_b_1().border_color(t.base300) } else { el.pr_2() });
                let number = |n: Option<u64>| div().flex_none().pl(px(2.)).pr(px(if slim { 0. } else { 4. })).text_xs().line_height(px(16.)).text_color(t.faint(0.5)).children(n.map(|n| n.to_string()));
                let line = div()
                    .id(i)
                    .w_full()
                    .child(rowed().child(
                        div()
                            .id(SharedString::from(entry.label.clone()))
                            .role(gpui::Role::Button)
                            .aria_label(entry.label.clone())
                            .pl(inset)
                            .py(px(if slim { 16. } else { 8. }))
                            .flex()
                            .items_center()
                            .rounded_md()
                            .cursor_pointer()
                            .when(!slim, |el| el.hover(move |s| s.bg(t.base300.opacity(0.75))))
                            .children(more)
                            .child(div().ml_2().flex_1().min_w_0().mr(px(-3.)).child(entry.label.clone()))
                            .child(number(r.numbers.get(i).copied()))
                            .on_click(cx.listener(move |this, _, _, cx| this.go(Ask::Contents(i), cx))),
                    ))
                    .when(here, |el| {
                        let color = if slim && !t.eink { theme::hsla(0x3b82f6) } else { t.text };
                        el.child(rowed().child(
                            div()
                                .pl(px(12. * (entry.depth as f32 + 1.) + 8.))
                                .py(px(if slim { 16. } else { 8. }))
                                .flex()
                                .items_center()
                                .rounded_md()
                                .text_color(color)
                                .when(!slim, |el| el.bg(t.base300.opacity(0.65)))
                                .child(icon("FiBookOpen", 16., color))
                                .child(div().ml_2().flex_1().child("Current position"))
                                .child(number(page.map(|p| p.number))),
                        ))
                    });
                line.into_any_element()
            }),
        );
        div().size_full().child(lines.size_full()).child(ui::scroll_bar("contents-bar", Scroll::List(state), ui::Bar::Plain))
    }

    /// What was found.
    fn render_rows(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let side = &self.reader.as_ref().expect("an open book").side;
        let rows = Arc::new(side.rows());
        let state = side.rows.clone();
        if state.item_count() != rows.len() {
            state.splice(state.item_count().min(rows.len())..state.item_count(), rows.len().saturating_sub(state.item_count()));
        }
        if rows.is_empty() {
            let text = if side.finding.task.is_some() || side.finding.problem.is_some() { "" } else { "No results found" };
            return div().size_full().px_4().pt_8().text_center().text_color(t.faint(0.6)).child(text);
        }
        let lines = list(
            state.clone(),
            cx.processor(move |this, i: usize, _, cx| match rows.get(i) {
                Some(row) => div().w_full().px_4().child(this.render_row(row, cx)).into_any_element(),
                None => div().into_any_element(),
            }),
        );
        div().relative().size_full().child(lines.size_full()).child(ui::scroll_bar("rows-bar", Scroll::List(state), ui::Bar::Plain))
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
                    .child(ui::turns("fold", icon("Triangle", 10., t.text), if open { 0.25 } else { 0. }, &t))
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
            Row::Found(i, k) => self.render_found(*i, *k, cx),
            Row::Count(n) => div().px_2().py_2().text_center().text_xs().text_color(t.faint(0.6)).child(if *n == 1 { "1 result".into() } else { format!("{n} results") }).into_any_element(),
        }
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
