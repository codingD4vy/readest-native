//! The sidebar of an open book: its contents, highlights and bookmarks, and the search in it.

use crate::{
    glass::{Glassy, Kind, glass, group}, Menu, Readest,
    drags_window,
    field::{Field, Typed},
    find::Finding,
    mods::{Contents, mods},
    motion::{self, Fade, Spring},
    notes::Notes,
    reader::Reader,
    theme::{self, Theme},
    ui::{self, Fades, Raised, Scroll, icon},
};
use gpui::{Anchor, AnyElement, Context, Div, Entity, Focusable, FontWeight, ListAlignment, ListState, SharedString, Stateful, Window, div, list, prelude::*, px};
use readest_core::{
    cfi,
    epub::TocItem,
    library::Note,
    reader::{Ask, Sheets},
};
use std::{cell::{Cell, RefCell}, collections::{HashMap, HashSet, VecDeque}, ops::Range, rc::Rc, sync::Arc, time::{Duration, Instant}};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Contents,
    Notes,
    Bookmarks,
}

pub struct Side {
    pub tab: Tab,
    /// The rows of the contents, and what those are: some are folded away.
    pub list: ListState,
    listed: Vec<Line>,
    folds: Rc<RefCell<Folds>>,
    unfolded: HashSet<usize>,
    sorted: bool,
    small: Small,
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

/// A row of the contents.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    Entry(usize),
    /// Pages in small, from this one up to that.
    Pages { depth: usize, from: usize, to: usize },
}

impl Line {
    fn key(&self) -> usize {
        match self {
            Self::Entry(i) => *i,
            Self::Pages { from, .. } => (1 << 31) + from,
        }
    }
}

/// How the rows of a list get to where they are when others come between them or go, with Animations Redux.
#[derive(Default)]
pub struct Folds {
    /// How high up each row was seen last, and before the last change.
    seen: HashMap<usize, f32>,
    before: HashMap<usize, f32>,
    /// How far from its place each comes from since then; none for what wasn't there.
    from: HashMap<usize, Option<f32>>,
    /// What isn't there any more.
    gone: HashSet<usize>,
    changed: bool,
    /// Of a list that isn't always the same one: which it is, and its rows.
    list: Option<(Tab, Arc<Vec<usize>>)>,
    here: Option<usize>,
    way: Option<Spring>,
    /// How far the row above the next one comes.
    last: f32,
}

impl Folds {
    /// The row that says where the reader is.
    const HERE: usize = usize::MAX;

    /// The rows are about to be drawn.
    fn begin(&mut self, here: Option<usize>) {
        let changed = std::mem::take(&mut self.changed) | (std::mem::replace(&mut self.here, here) != here);
        let seen = std::mem::take(&mut self.seen);
        self.last = 0.;
        // One that had no rows yet has its first come, too.
        if changed && (!seen.is_empty() || self.list.is_some()) && !motion::still() {
            (self.before, self.from) = (seen, HashMap::new());
            let mut way = Spring::at(0.);
            way.aim(1., motion::TAB, 1.);
            self.way = Some(way);
        }
    }

    /// These are about to be drawn, of the list of that tab.
    pub fn follow(&mut self, tab: Tab, rows: &Arc<Vec<usize>>) {
        match self.list.replace((tab, rows.clone())) {
            Some((of, was)) if of == tab => if !Arc::ptr_eq(&was, rows) && was != *rows {
                let now: HashSet<usize> = rows.iter().copied().collect();
                self.gone = was.iter().copied().filter(|k| !now.contains(k)).collect();
                self.changed = true;
            },
            _ => {
                self.seen.clear();
                (self.way, self.changed) = (None, false);
            }
        }
        self.begin(None);
    }

    /// A row on its way.
    pub fn slides(all: &Rc<RefCell<Self>>, key: usize, row: AnyElement) -> AnyElement {
        let (folds, then) = (all.clone(), all.clone());
        ui::aside(row, move |at, window, _| {
            let (seen, moves) = folds.borrow_mut().row(key, f32::from(at.origin.y));
            if moves {
                window.request_animation_frame();
            }
            seen
        }).leaves(("row", key), move || then.borrow().leaves(key)).into_any_element()
    }

    /// How this one is seen that belongs here, and whether that changes still.
    fn row(&mut self, key: usize, y: f32) -> (gpui::Motion, bool) {
        let mut seen = gpui::Motion::default();
        let (part, _, moves) = self.way.map_or((1., 0., false), |w| w.now());
        if !moves {
            self.way = None;
        } else {
            // What came into sight from below comes as far as what is above it.
            let last = self.last;
            let from = *self.from.entry(key).or_insert_with(|| self.before.get(&key).map(|was| was - y).or((last > 0.).then_some(last)));
            self.last = from.unwrap_or(self.last);
            match from {
                Some(from) => seen.by.y = px(from * (1. - part)),
                // What goes is gone before this shows: they may be in the same place.
                None => seen.opacity = (1.6 * part - 0.6).max(0.),
            }
        }
        self.seen.insert(key, y + f32::from(seen.by.y));
        (seen, moves)
    }

    /// How one is seen that was folded away.
    fn leaves(&self, key: usize) -> Option<gpui::Motion> {
        let (part, _, moves) = self.way.filter(|_| self.gone.contains(&key))?.now();
        (moves && part < 0.3).then(|| gpui::Motion { opacity: 1. - part / 0.3, ..Default::default() })
    }
}

/// The pages of a PDF or a comic, in small.
#[derive(Default)]
struct Small {
    /// None where they aren't shown.
    of: Option<Sheets>,
    /// Which entries have some, of which contents.
    owns: RefCell<(usize, Option<usize>, Rc<HashSet<usize>>)>,
    /// How many are side by side.
    across: usize,
    /// Those that are here, and in which order they came.
    pictures: HashMap<usize, Arc<gpui::RenderImage>>,
    /// How wide the rows are.
    wide: f32,
    came: VecDeque<usize>,
    /// Those that are in sight and aren't here; and what was asked for last.
    sought: RefCell<Vec<usize>>,
    asked: Vec<usize>,
    asks: Option<gpui::Task<()>>,
    /// The page that is read.
    here: usize,
    /// When the reader scrolled the contents last: they stay where they are for a while.
    scrolled: Rc<Cell<Option<Instant>>>,
}

impl Small {
    /// So many pictures stay: 12 MB. Others are read from their files again.
    const MOST: usize = 64;

    /// Which entries have pages under them: each up to where the next begins. Of those that begin
    /// on the same page the first has them.
    fn pages(&self, all: &[TocItem]) -> HashMap<usize, Range<usize>> {
        let Some(of) = self.of.filter(|of| !of.comic) else { return HashMap::new() };
        let mut starts = std::collections::BTreeMap::new();
        for (i, entry) in all.iter().enumerate().filter(|(_, e)| e.section < of.pages) {
            starts.entry(entry.section).or_insert(i);
        }
        let ends = starts.keys().skip(1).copied().chain([of.pages]).collect::<Vec<_>>();
        starts.into_iter().zip(ends).map(|((from, i), to)| (i, from..to)).collect()
    }

    /// Which these are; asked for with each drawing of the contents.
    fn owns(&self, all: &Arc<Vec<TocItem>>) -> Rc<HashSet<usize>> {
        let of = (Arc::as_ptr(all) as usize, self.of.map(|of| of.pages));
        let mut owns = self.owns.borrow_mut();
        if (owns.0, owns.1) != of {
            *owns = (of.0, of.1, Rc::new(self.pages(all).into_keys().collect()));
        }
        owns.2.clone()
    }

    fn rows(&self, pages: Range<usize>, depth: usize) -> impl Iterator<Item = Line> {
        let across = self.across.max(1);
        pages.clone().step_by(across).map(move |from| Line::Pages { depth, from, to: (from + across).min(pages.end) })
    }

    /// The rows of the contents, with those of pages in them.
    fn lines(&self, all: &[TocItem], open: &HashSet<usize>, by: Option<&[u64]>) -> Vec<Line> {
        let mut out = Vec::new();
        match self.of {
            // A comic has an entry for each of its pages: only its folders stay.
            Some(of) if of.comic => {
                let mut start = 0;
                for (i, folder) in all.iter().enumerate().filter(|(i, e)| e.depth == 0 && all.get(i + 1).is_some_and(|n| n.depth > 0)) {
                    let end = folder.section + all[i + 1..].iter().take_while(|e| e.depth > 0).count();
                    out.extend(self.rows(start..folder.section, 0));
                    out.push(Line::Entry(i));
                    if open.contains(&i) {
                        out.extend(self.rows(folder.section..end, 1));
                    }
                    start = end;
                }
                out.extend(self.rows(start..of.pages, 0));
            }
            Some(of) if all.is_empty() => out.extend(self.rows(0..of.pages, 0)),
            _ => {
                let pages = self.pages(all);
                for i in listed(all, open, by) {
                    out.push(Line::Entry(i));
                    if let Some(pages) = pages.get(&i).filter(|_| open.contains(&i)) {
                        out.extend(self.rows(pages.clone(), all[i].depth + 1));
                    }
                }
            }
        }
        out
    }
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

/// How the contents are laid out, in px: Readest's, or one of the lists that browsers show beside a PDF, by their stylesheets
/// (Chromium's viewer_bookmark.css and text_defaults_md.css, pdf.js's tree.css).
#[derive(Clone, Copy)]
struct Look {
    of: Contents,
    /// How far each level is from the one before, and where the first one's arrow is.
    level: f32,
    arrow: f32,
    text: f32,
    line: f32,
    guides: bool,
    borders: bool,
    larger: f32,
}

/// Whose contents these are, where the reader wants what the look has of its own: Apple's lists, or Google's.
#[derive(Clone, Copy, PartialEq)]
pub enum Own {
    Apple,
    Google,
}

pub fn own(t: &Theme) -> Option<Own> {
    match mods().contents {
        Contents::Themed if t.material.is_some() => Some(Own::Google),
        Contents::Themed if glass(Kind::Menu, t).is_some() => Some(Own::Apple),
        _ => None,
    }
}

/// How high the tabs are that float over Apple's contents on a phone, and how far from its end.
const TABS: (f32, f32) = (58., 8.);

impl Look {
    fn now(slim: bool) -> Self {
        let m = mods();
        let larger = m.contents_size / 100.;
        let (level, arrow, text, line) = match m.contents {
            Contents::Readest | Contents::Themed => (12., 24., if slim { 16. } else { 14. }, if slim { 24. } else { 20. }),
            Contents::Chrome => (20., 14., ui::em(13.), ui::em(20.)),
            Contents::Firefox => (20., 8., ui::em(13.), ui::em(15.)),
        };
        Self { of: m.contents, level, arrow, text: text * larger, line: line * larger, guides: m.contents_guides, borders: m.contents_borders || slim, larger }
    }

    /// Lines from the arrows of all that a row is in.
    fn guides(self, depth: usize, t: &Theme) -> impl Iterator<Item = Div> + use<> {
        let color = if t.eink { t.text } else { t.text.opacity(0.18) };
        (0..if self.guides { depth } else { 0 }).map(move |k| div().absolute().top_0().bottom_0().left(px((self.arrow + self.level * k as f32).round())).w(px(1.)).bg(color))
    }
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
        let (small, contents) = (Small::default(), list());
        let scrolled = small.scrolled.clone();
        contents.set_scroll_handler(move |_, _, _| scrolled.set(Some(Instant::now())));
        Self { tab: Tab::Contents, list: contents, listed: Vec::new(), folds: Rc::default(), unfolded: HashSet::new(), sorted: false, small, rows: list(), searching: false, field, finding: Finding::default(), closed: HashSet::new(), notes: Notes::new(window, cx), comes: Fade::eased(0., true) }
    }

    /// Its rows are as high as they are now.
    pub fn measure(&self) {
        self.list.remeasure();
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

    /// The page turned; another chapter comes into view, and so does the page, where those are shown.
    pub fn turned(&mut self, contents: Option<usize>, chapter: bool, page: u64, all: &[TocItem], numbers: &[u64]) {
        let page = (page as usize).saturating_sub(1);
        let other = self.small.of.is_some() && self.small.here != page;
        self.small.here = page;
        if !chapter && contents.is_some() && !other || self.small.scrolled.get().is_some_and(|at| at.elapsed() < Duration::from_secs(10)) {
            return;
        }
        self.unfolded = around(all, contents);
        self.lists(all, numbers);
        self.to_here(contents);
    }

    /// Brings the row into the middle where the reader is.
    fn to_here(&self, contents: Option<usize>) {
        let page = self.listed.iter().position(|l| matches!(l, Line::Pages { from, to, .. } if (*from..*to).contains(&self.small.here)));
        let Some(mut row) = page.or_else(|| self.listed.iter().position(|l| Some(l) == contents.map(Line::Entry).as_ref())) else { return };
        let view = self.list.viewport_bounds().size;
        // By how high rows are as a rule: those out of sight weren't measured.
        let high = |line: &Line| match line {
            Line::Entry(_) => px(if ui::slim() { 57. } else { 38. }),
            Line::Pages { .. } => px(self.small.wide) / self.small.across.max(1) as f32 / self.small.of.map_or(0.75, |of| of.shape) + px(20.),
        };
        let mut above = (if view.height > px(0.) { view.height } else { px(400.) } - high(&self.listed[row])) / 2.;
        while row > 0 && above > px(0.) {
            row -= 1;
            above -= high(&self.listed[row]);
        }
        self.list.scroll_to(gpui::ListOffset { item_ix: row, offset_in_item: (-above).max(px(0.)) });
    }

    /// The pages of this book are shown in small, or not; and as many side by side as there is room for.
    /// As Readest's tocTree.ts has it.
    pub fn show_pages(&mut self, of: Option<Sheets>, width: f32, contents: Option<usize>, all: &[TocItem], numbers: &[u64]) {
        self.small.sought.borrow_mut().clear();
        self.small.wide = width;
        let across = (((width - 24.) / 72.).floor() as usize).clamp(2, 4);
        if (self.small.of, self.small.across) != (of, across) {
            let shown = of.is_some() || self.small.of.is_some();
            (self.small.of, self.small.across) = (of, across);
            if shown {
                self.lists(all, numbers);
                self.to_here(contents);
            }
        }
    }

    /// One came. What is no longer kept is to be let go of by the window, too.
    pub fn page_came(&mut self, page: usize, picture: Arc<gpui::RenderImage>) -> Vec<Arc<gpui::RenderImage>> {
        let small = &mut self.small;
        let mut gone: Vec<_> = small.pictures.insert(page, picture).into_iter().collect();
        small.came.retain(|p| *p != page);
        small.came.push_back(page);
        while small.came.len() > Small::MOST {
            gone.extend(small.came.pop_front().and_then(|p| small.pictures.remove(&p)));
        }
        gone
    }

    /// The rows of the contents anew.
    fn lists(&mut self, all: &[TocItem], numbers: &[u64]) {
        let was = std::mem::replace(&mut self.listed, self.small.lines(all, &self.unfolded, self.sorted.then_some(numbers)));
        if motion::redux().is_some() {
            let now: HashSet<_> = self.listed.iter().map(Line::key).collect();
            let mut folds = self.folds.borrow_mut();
            folds.gone = was.iter().map(Line::key).filter(|k| !now.contains(k)).collect();
            folds.changed = true;
        }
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
        let ends: Vec<_> = r.notes.iter().map(|n| (!r.fixed && !n.cfi.is_empty()).then(|| cfi::Ends::of(&n.cfi))).collect();
        order.sort_by(|&a, &b| match (&ends[a], &ends[b]) {
            (Some(a), Some(b)) => a.compare(b),
            _ => r.notes[a].page.unwrap_or(0.).total_cmp(&r.notes[b].page.unwrap_or(0.)),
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
        self.parallel.takes = true;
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
        let own = own(&t).filter(|_| slim);
        let actions = 
            div()
                .flex()
                .items_center()
                .gap(px(match own { Some(Own::Apple) => 8., Some(Own::Google) => 12., _ if slim => 32., _ => 16. }))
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
                    if short {
                        top.push(ui::rule(&t).into_any_element());
                    }
                    top.extend(self.parallel_items(cx));
                    top.extend(self.link_items(cx));
                    top.push(ui::rule(&t).into_any_element());
                    el.child(ui::drop_by(
                        4.,
                        if slim { Anchor::TopRight } else { Anchor::TopCenter },
                        ui::menu(&t)
                            .min_w(px(220.))
                            .children(top)
                            .child(self.pick("Proofread", "", cx, |this, _, cx| this.show_rules(cx)))
                            .when_some(self.pairs(), |el, has| el.child(self.pick(if has { "Manage Audiobook" } else { "Pair Audiobook" }, "", cx, |this, _, cx| this.show_pairing(cx))))
                            .when(!crate::mods::hides("Proofread") || self.pairs().is_some(), |el| el.child(ui::rule(&t)))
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
                            .when(r.sheets.is_some(), |el| {
                                let on = self.settings.show_t_o_c_thumbnails;
                                el.child(self.pick("Show Page Thumbnails", ui::check(on), cx, move |this, _, _| this.set(|s| s.show_t_o_c_thumbnails = !on)))
                            })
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
                ));
        let title = || {
            let (all, short) = match side.tab { Tab::Contents => ("Table of Contents", "Contents"), Tab::Notes => ("Annotations", "Annotations"), Tab::Bookmarks => ("Bookmarks", "Bookmarks") };
            // In English there is a shorter word for it.
            match crate::words::label(all) { said if said == all => short, said => said }
        };
        let header = match own {
            // The way out and what else there is each have glass of their own, with the title between them.
            Some(Own::Apple) => {
                let close = cx.listener(|this, _, _, cx| {
                    this.set(|s| s.is_side_bar_visible = false);
                    cx.notify();
                });
                div().id("side-header").relative().h(px(52.)).flex_none().px_4().flex().items_center()
                    .child(div().absolute().inset_0().flex().items_center().justify_center().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).child(title()))
                    .child(group(div(), 44., 44., &t).child(div().id("Close").role(gpui::Role::Button).aria_label("Close").size_11().flex().items_center().justify_center().rounded_full().cursor_pointer().child(icon("MdClose", 24., t.text)).on_click(close)))
                    .child(div().flex_1())
                    .child(group(actions, 44., 32., &t))
            }
            Some(Own::Google) => div().id("side-header").h_16().flex_none().pl_1().pr_2().flex().items_center().gap_1()
                .child(div().size_12().flex().items_center().justify_center().child(first))
                .child(div().flex_1().min_w_0().truncate().text_size(px(22.)).line_height(px(28.)).child(title()))
                .child(actions),
            None => drags_window(div().id("side-header")).h_11().flex_none().pl(px(if slim { 6. } else { 12. })).pr_2().flex().items_center().child(first).child(div().flex_1()).child(actions),
        };
        let (hash, cover) = (r.book.hash.clone(), r.book.clone());
        let wide = if slim { f32::from(Self::room(window).width) } else { Self::panel_width(&self.settings.side_bar_width, window) };
        let card = div()
            .h(px(81.))
            .flex_none()
            .px_3()
            .flex()
            .items_center()
            .when(own.is_none(), |el| el.border_b_1().border_color(t.base300.opacity(0.6)))
            .when(own.is_some(), |el| el.px_5())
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
                    .child(div().w(gpui::relative(0.9)).line_clamp(2).text_ellipsis().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).child(crate::ui::said(r.book.title.clone())))
                    .child(div().truncate().text_xs().line_height(px(16.)).opacity(0.75).when(!r.book.author.is_empty(), |el| el.child(crate::ui::said(r.book.author.clone())))),
            )
            .child(ui::round("MdInfoOutline", 24., ui::big(18.), "Show Book Details", &t).bg(gpui::transparent_black()).on_click(cx.listener(move |this, _, _, cx| {
                this.show_details(&hash, cx);
                cx.notify();
            })));
        // Until something is looked for, the contents stay.
        let results = searching && side.tab != Tab::Notes && (side.finding.count() > 0 || side.finding.progress > 0. || side.finding.task.is_some());
        let body = match side.tab {
            _ if results => self.render_rows(cx).into_any_element(),
            // As the book is read.
            Tab::Contents if self.reader.as_ref().is_some_and(|r| !r.rtl()) => ui::turned(self.render_contents(cx)),
            Tab::Contents => self.render_contents(cx).into_any_element(),
            _ => self.render_notes(cx).into_any_element(),
        };
        let comes = if t.eink { 1. } else { side.comes.show_now() };
        if comes < 1. {
            window.request_animation_frame();
        }
        let track = ui::Track::default();
        let tab = |name: &'static str, label: &'static str, tab: Tab, cx: &mut Context<Self>| {
            let on = side.tab == tab;
            let picture = match own {
                // Under each its name; what is picked is tinted, or lies on a pill.
                Some(own) => {
                    let apple = own == Own::Apple;
                    let color = if on { if apple { t.blue() } else { t.material.map_or(t.text, |m| m.on_picked) } } else if apple { t.text } else { t.faint(0.8) };
                    let name = div().h(px(if apple { 26. } else { 32. })).w(px(56.)).flex().items_center().justify_center().when(on && !apple, |el| track.here(el, &t, t.base300)).child(icon(name, 24., color));
                    let words = match label { "TOC" => match crate::words::label("Table of Contents") { "Table of Contents" => "Contents", said => said }, "Annotate" => "Annotations", _ => "Bookmarks" };
                    div().w_full().min_w_0().flex().flex_col().items_center().gap(px(if apple { 1. } else { 4. })).child(name)
                        .child(div().max_w_full().truncate().text_size(px(if apple { 10. } else { 12. })).line_height(px(if apple { 12. } else { 16. })).font_weight(FontWeight::MEDIUM).text_color(if apple || on { if apple { color } else { t.text } } else { color }).child(words))
                }
                None => div().child(icon(name, ui::big(20.), t.text)),
            };
            div()
                .id(label)
                .role(gpui::Role::Tab)
                .aria_label(label)
                .aria_selected(on)
                .when(!on, |el| el.tooltip(ui::tip(label, &t)))
                .flex_1()
                .m(px(if own.is_some() { 0. } else { 6. }))
                .h(px(match own { Some(Own::Apple) => TABS.0 - 8., Some(Own::Google) => 64., _ if slim => 52., _ => 40. }))
                .flex()
                .items_center()
                .justify_center()
                .rounded_lg().capsule()
                .cursor_pointer()
                .when(on && own != Some(Own::Google), |el| track.here(el, &t, t.base300.opacity(0.85)))
                .when(!on && own.is_none(), |el| el.hover(move |s| s.bg(t.base300.opacity(0.5)))).fades_in(t, 200.)
                .child(picture)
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
            .when(!slim && self.side_pins < 1., |el| el.curved(20. * (1. - self.side_pins)))
            .occlude()
            .w(px(wide))
            .map(|el| if slim { el.flex_1().min_h_0().text_size(px(16.)).line_height(px(24.)) } else { el.flex_none().h_full() })
            .flex()
            .flex_col()
            .bg(t.base200)
            .relative()
            .children(self.textured(theme::written(t.base200), cx))
            .child(header)
            .child(ui::at_times("search bar", search))
            .when(!short, |el| el.child(card))
            // What is in it comes in a bit after it.
            .child(ui::moves("side inside", ui::How::From(if slim { 0. } else { -0.1 }, 0.), motion::SIDE * 1.3, div().relative().flex_1().min_h_0()
                // The contents go on under the tabs that float over them; other lists end above.
                .when(own == Some(Own::Apple) && !results && side.tab != Tab::Contents, |el| el.pb(px(TABS.0 + TABS.1))).when(comes < 1., |el| el.opacity(comes)).child(ui::moves(("side body", results as usize), if results { ui::How::Fades } else { ui::How::Goes }, motion::MENU, body))))
            .when(!results && own == Some(Own::Apple), |el| {
                let clear = gpui::linear_gradient(180., gpui::linear_color_stop(t.base200.opacity(0.), 0.), gpui::linear_color_stop(t.base200, 0.8));
                el.child(div().absolute().left_0().right_0().bottom_0().h(px(TABS.0 + TABS.1 + 16.)).bg(clear)).child(
                    div().absolute().left(px((wide - 304.) / 2.)).w(px(304.)).bottom(px(TABS.1)).h(px(TABS.0)).occlude().p_1().flex().rounded_full().glassy(Kind::Bar, &t)
                        .children(track.mark("side tab", side.tab as usize, &t, t.base300, TABS.0 / 2. - 4.))
                        .child(tab("IoIosList", "TOC", Tab::Contents, cx))
                        .child(tab("PiNotePencil", "Annotate", Tab::Notes, cx))
                        .child(tab("MdBookmarkBorder", "Bookmark", Tab::Bookmarks, cx)),
                )
            })
            .when(!results && own != Some(Own::Apple), |el| {
                el.child(
                    div()
                        .flex_none()
                        .flex()
                        .when(own.is_none(), |el| el.border_t_1().border_color(t.base300.opacity(0.5)))
                        .children(track.mark("side tab", side.tab as usize, &t, t.base300.opacity(0.85), 8.))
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
        let owns = r.side.small.owns(&r.contents);
        let folds = motion::redux().map(|_| r.side.folds.clone());
        if let Some(folds) = &folds {
            folds.borrow_mut().begin(r.page.as_ref().and_then(|p| p.contents));
        }
        // Where a row is seen until it is where it belongs.
        let slides = move |key: usize, row: AnyElement| {
            match &folds {
                Some(folds) => Folds::slides(folds, key, row),
                None => row,
            }
        };
        let (look, own) = (Look::now(slim), own(&t));
        // As long as the numbers are a guess they only keep the room for those that come.
        let counts = r.counted.is_on().then(|| if t.eink { 1. } else { r.counted.show_now() }).unwrap_or(0.);
        let counting = counts < 1. && r.counted.is_on();
        let lines = list(
            state.clone(),
            cx.processor(move |this, row: usize, window, cx| {
                let Some(r) = &this.reader else { return div().into_any_element() };
                if counting {
                    window.request_animation_frame();
                }
                let i = match r.side.listed.get(row) {
                    Some(&Line::Entry(i)) => i,
                    Some(&Line::Pages { depth, from, to }) => {
                        let row = this.render_small(depth, from..to, cx);
                        let row = if look.guides { div().relative().children(look.guides(depth, &t)).child(row).into_any_element() } else { row };
                        this.seek_small(cx);
                        return slides(Line::Pages { depth, from, to }.key(), row);
                    }
                    None => return div().into_any_element(),
                };
                let Some(entry) = r.contents.get(i) else { return div().into_any_element() };
                let page = r.page.as_ref();
                let here = page.is_some_and(|p| p.contents == Some(i));
                let inset = px(12. * (entry.depth as f32 + 1.));
                let within = r.contents.get(i + 1).is_some_and(|c| c.depth > entry.depth) || owns.contains(&i);
                if let Some(own) = own {
                    let open = within.then(|| r.side.unfolded.contains(&i));
                    return slides(i, this.own_row(own, look, i, entry, here, (row == 0, row + 1 == r.side.listed.len()), r.numbers.get(i).copied().map(|n| (n, counts)), open, 1. / window.scale_factor(), cx));
                }
                let more = within.then(|| {
                    let open = r.side.unfolded.contains(&i);
                    let fold = div().id("fold").role(gpui::Role::Button).aria_label(if open { "Collapse" } else { "Expand" }).flex_none().cursor_pointer();
                    let arrow = |name, size: f32, color| ui::turns(("fold", i), icon(name, size, color), if open { 0.25 } else { 0. }, &t);
                    let fold = match look.of {
                        Contents::Readest | Contents::Themed => fold.p_3().m(px(-12.)).child(div().mx(px(-1.5)).child(arrow("Triangle", 11., t.text))),
                        Contents::Chrome => fold.absolute().top(px((look.line - 28.) / 2.)).left_0().size_7().flex().items_center().justify_center().rounded_full().hover(move |s| s.bg(t.text.opacity(0.08))).child(arrow("MdChevronRight", 16., t.text)),
                        Contents::Firefox => fold.absolute().left(px(-22.)).top_0().bottom_0().w(px(20.)).pl(px(2.)).pt(px(((look.line + 4. - 16.) / 2.).max(0.))).child(arrow("TreeItem", 16., t.text.opacity(0.8))),
                    };
                    fold.on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(r) = &mut this.reader {
                                let (all, numbers) = (r.contents.clone(), r.numbers.clone());
                                r.side.fold(i, &all, &numbers);
                            }
                            cx.notify();
                        }))
                });
                // One above the other, with a line between them where there is no pointer to say which it is on.
                let rowed = |depth: usize| div().relative().w_full().pt(px(1.)).pl_2().map(|el| if slim { el.pr_4() } else { el.pr_2() }).when(look.borders, |el| el.border_b_1().border_color(t.base300))
                    .when(look.larger != 1., |el| el.text_size(px(look.text)).line_height(px(look.line))).children(look.guides(depth, &t));
                if matches!(look.of, Contents::Chrome | Contents::Firefox) {
                    return slides(i, this.browser_row(look, i, entry, here, more, cx));
                }
                let number = |n: Option<u64>, shows: f32| div().opacity(shows).flex_none().pl(px(2.)).pr(px(if slim { 0. } else { 4. })).text_xs().line_height(px(16.)).text_color(t.faint(0.5)).children(n.map(|n| n.to_string()));
                let line = div()
                    .id(i)
                    .w_full()
                    .child(slides(i, rowed(entry.depth).child(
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
                            .child(div().ml_2().flex_1().min_w_0().mr(px(-3.)).child(crate::ui::said(entry.label.clone())))
                            .child(number(r.numbers.get(i).copied(), counts))
                            .on_click(cx.listener(move |this, _, _, cx| this.go(Ask::Contents(i), cx))),
                    ).into_any_element()))
                    .when(here, |el| {
                        let color = if slim && !t.eink { t.blue() } else { t.text };
                        el.child(slides(Folds::HERE, rowed(entry.depth + 1).child(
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
                                .child(number(page.map(|p| p.number), 1.)),
                        ).into_any_element()))
                    });
                line.into_any_element()
            }),
        );
        div().size_full().child(lines.size_full()).child(ui::scroll_bar("contents-bar", Scroll::List(state), ui::Bar::Plain))
    }

    /// An entry as the look itself has lists. Apple's: hairlines between the rows, what unfolds one at its end on a phone and at its
    /// beginning on a computer, and a shade behind the picked one. Google's: its segmented list, by its ListTokens.
    #[allow(clippy::too_many_arguments)]
    fn own_row(&self, own: Own, look: Look, i: usize, entry: &TocItem, here: bool, (first, last): (bool, bool), number: Option<(u64, f32)>, open: Option<bool>, hair: f32, cx: &mut Context<Self>) -> AnyElement {
        let (t, slim, large) = (self.theme, self.slim, look.larger);
        let label = SharedString::from(entry.label.clone());
        let depth = entry.depth as f32;
        let text = |size: f32, line: f32| move |el: Div| el.text_size(px(size * large)).line_height(px(line * large));
        let fold = |name: &'static str, size: f32, color, to: f32, cx: &mut Context<Self>| {
            div().id("fold").role(gpui::Role::Button).aria_label(if open == Some(true) { "Collapse" } else { "Expand" }).flex_none().size(px(size + 12.)).m(px(-6.)).flex().items_center().justify_center().cursor_pointer()
                .child(ui::turns(("fold", i), icon(name, size, color), if open == Some(true) { to } else { 0. }, &t))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    if let Some(r) = &mut this.reader {
                        let (all, numbers) = (r.contents.clone(), r.numbers.clone());
                        r.side.fold(i, &all, &numbers);
                    }
                    cx.notify();
                }))
        };
        let item = div().id(i).role(gpui::Role::Button).aria_label(label.clone()).relative().w_full().flex().items_center().cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.go(Ask::Contents(i), cx)));
        let name = div().flex_1().min_w_0().child(ui::said(label));
        let number = div().flex_none().opacity(number.map_or(1., |n| n.1)).children(number.map(|n| n.0.to_string()));
        match (own, t.material) {
            (Own::Google, Some(m)) => {
                // Round at the ends of the list, and all around what is picked or pressed.
                let (round, side) = (|end: bool| px(if end || here { 16. } else { 4. }), px(if slim { 16. } else { 8. }));
                let (ink, quiet) = if here { (m.on_picked, m.on_picked) } else { (t.text, t.faint(0.75)) };
                let pad = if slim { 16. } else { 12. };
                div().w_full().px(side).pb(px(2.)).when(first, |el| el.pt_2()).when(last, |el| el.pb_4()).child(
                    item.min_h(px(if slim { 56. } else { 40. })).pl(px(pad + 16. * depth)).pr(px(pad)).py(px(if slim { 10. } else { 6. })).gap_3().text_color(ink)
                        .bg(if here { m.picked } else { m.card }).rounded_t(round(first)).rounded_b(round(last)).active(|s| s.rounded(px(16.))).when(!slim && !here, |el| el.hover(|s| s.rounded(px(12.))))
                        .child(name.map(text(if slim { 16. } else { 14. }, if slim { 24. } else { 20. })))
                        .child(number.map(text(11., 16.)).font_weight(FontWeight::MEDIUM).text_color(quiet))
                        .children(open.map(|_| fold("MdExpandMore", 20., quiet, 0.5, cx))),
                ).into_any_element()
            }
            _ if slim => {
                let left = 20. + 16. * depth;
                let ink = if here { t.blue() } else { t.text };
                div().relative().w_full().when(last, |el| el.pb(px(TABS.0 + TABS.1 + 16.)))
                    .when(here, |el| el.child(div().absolute().top(px(1.)).left_2().right_2().h(px(50. * large.max(1.))).rounded_full().bg(t.text.opacity(0.08))))
                    .child(
                        item.min_h(px(52. * large.max(1.))).pl(px(left)).pr_5().py(px(10.)).gap_3().text_color(ink)
                            .child(name.map(text(17., 22.)).when(here, |el| el.font_weight(FontWeight::SEMIBOLD)))
                            .child(number.map(text(17., 22.)).text_color(if here { ink } else { t.faint(0.55) }))
                            .children(open.map(|_| fold("MdChevronRight", 18., t.blue(), 0.25, cx))),
                    )
                    .when(!last && !here, |el| el.child(div().absolute().bottom_0().left(px(left)).right_5().h(px(hair)).bg(t.text.opacity(0.2))))
                    .into_any_element()
            }
            _ => div().w_full().px(px(10.)).when(first, |el| el.pt_2()).when(last, |el| el.pb_2()).child(
                item.min_h(px(28.)).pl(px(26. + 14. * depth)).pr_2().py(px(5.)).gap_2().rounded(px(10.)).map(|el| if here { el.bg(t.text.opacity(0.1)) } else { el.hover(move |s| s.bg(t.text.opacity(0.05))) })
                    .children(open.map(|_| div().absolute().left(px(8. + 14. * depth)).top(px(8. * large)).child(fold("MdChevronRight", 13., t.faint(0.6), 0.25, cx))))
                    .child(name.map(text(13., 18.)).when(here, |el| el.font_weight(FontWeight::MEDIUM)))
                    .child(number.map(text(11., 16.)).text_color(t.faint(0.55))),
            ).into_any_element(),
        }
    }

    /// An entry as a browser has it: only its name, and where the reader is has another color. A finger gets more room.
    fn browser_row(&self, look: Look, i: usize, entry: &TocItem, here: bool, more: Option<Stateful<Div>>, cx: &mut Context<Self>) -> AnyElement {
        let (t, slim) = (self.theme, self.slim);
        let (room, left) = (if slim { 9. } else { 0. }, look.level * entry.depth as f32);
        let label = SharedString::from(entry.label.clone());
        let item = div().id(i).role(gpui::Role::Button).aria_label(label.clone()).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| this.go(Ask::Contents(i), cx)));
        let row = div().relative().w_full().text_size(px(look.text)).line_height(px(look.line)).when(look.borders, |el| el.border_b_1().border_color(t.base300)).children(look.guides(entry.depth, &t));
        let row = match look.of {
            Contents::Chrome => row.child(
                item.w_full().pl(px(left)).pr(px(20.)).py(px(5. + room)).flex().items_start().when(!slim, |el| el.hover(move |s| s.bg(t.base300))).fades_in(t, 100.)
                    .child(div().relative().flex_none().w(px(28.)).h(px(look.line)).children(more))
                    .child(div().flex_1().min_w_0().when(here, |el| el.text_color(if t.eink { t.text } else { t.blue() }).font_weight(FontWeight::MEDIUM)).child(ui::said(label))),
            ),
            _ => row.pl(px(left + look.level)).pr_1().child(
                item.relative().w_full().mb(px(1.)).pl_1().pt(px(2. + room)).pb(px(5. + room)).rounded(px(2.)).text_color(t.text.opacity(if here { 0.9 } else { 0.8 }))
                    .map(|el| if here { el.bg(t.text.opacity(0.25)) } else { el.when(!slim, |el| el.hover(move |s| s.bg(t.text.opacity(0.15)).text_color(t.text.opacity(0.9)))) })
                    .children(more.map(|m| m.when(slim, |m| m.mt(px(room)))))
                    .child(ui::said(label)),
            ),
        };
        row.into_any_element()
    }

    /// A row of pages in small.
    fn render_small(&self, depth: usize, pages: Range<usize>, cx: &mut Context<Self>) -> AnyElement {
        let (t, slim) = (self.theme, self.slim);
        let r = self.reader.as_ref().expect("an open book");
        let small = &r.side.small;
        let Some(of) = small.of else { return div().into_any_element() };
        let (left, right) = (depth as f32 * 12. + 8., if slim { 16. } else { 8. });
        let room = small.wide - left - right;
        let across = small.across as f32;
        let wide = (room - 4. * (across - 1.)) / across;
        let blue = t.blue();
        let mut row = div().w_full().flex().gap_1().pb_1().pl(px(left)).pr(px(right));
        for page in pages {
            let here = page == small.here;
            let picture = small.pictures.get(&page).cloned();
            if picture.is_none() {
                small.sought.borrow_mut().push(page);
            }
            let ring = if t.eink { t.text } else { blue };
            let edge = if t.eink { t.text } else if here { gpui::transparent_black() } else { t.base300 };
            row = row.child(
                div().id(("page", page)).role(gpui::Role::Button).aria_label(format!("Page {}", page + 1)).w(px(wide)).flex_none().flex().flex_col().items_center().gap_1().rounded_md().p_1().cursor_pointer()
                    .when(!slim, |el| el.hover(move |s| s.bg(t.base300.opacity(0.75))))
                    .child(
                        // As high as the first page, so that rows keep their height when the pictures come.
                        div().relative().w_full().h(px((wide - 8.) / of.shape)).rounded_sm().bg(t.base100).border_1().border_color(edge)
                            .when(here, |el| el.child(div().absolute().inset(px(-3.)).rounded(px(6.)).border_2().border_color(ring)))
                            .child(div().size_full().rounded_sm().overflow_hidden().children(picture.map(|p| gpui::img(p).size_full().object_fit(gpui::ObjectFit::Contain)))),
                    )
                    .child(div().text_xs().line_height(px(16.)).text_color(if here && !t.eink { blue } else { t.faint(0.5) }).child((page + 1).to_string()))
                    .on_click(cx.listener(move |this, _, _, cx| this.go(Ask::Number(page as u64 + 1), cx))),
            );
        }
        row.into_any_element()
    }

    /// Asks for the pages that are still in sight in a while, so that none is painted for those that only pass.
    fn seek_small(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let small = &mut r.side.small;
        if small.asks.is_some() || *small.sought.borrow() == small.asked || small.sought.borrow().is_empty() {
            return;
        }
        small.asks = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(150)).await;
            let _ = this.update(cx, |this, cx| {
                let folder = cx.global::<crate::windows::Common>().root.join("Cache").join("page-thumbnails");
                let Some(r) = &mut this.reader else { return };
                let small = &mut r.side.small;
                (small.asks, small.asked) = (None, small.sought.borrow().clone());
                let asked = small.asked.clone();
                r.ask(Ask::Thumbs(folder.join(&r.book.hash), asked));
                cx.notify();
            });
        }));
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
        if rows.is_empty() && side.finding.task.is_some() {
            let line = |width| div().h_2().w(gpui::relative(width)).rounded_full().bg(t.faint(0.14));
            return div().size_full().px_4().pt_3().overflow_hidden()
                .child(div().mb_3().px_1().child(line(0.52)))
                .children([0.64, 0.42, 0.75, 0.53, 0.38].map(|end| {
                    div().mb_2().p_2().rounded_lg().bg(t.base100).flex().flex_col().gap_2()
                        .child(line(0.94)).child(line(0.86)).child(line(end))
                }));
        }
        if rows.is_empty() {
            let text = if side.finding.problem.is_some() { "" } else { "No results found" };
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
                    .child(div().flex_1().min_w_0().truncate().child(ui::said(title.clone())))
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

    /// As Readest's tocTree.test.ts has it.
    #[test]
    fn pages_are_under_the_entries_they_belong_to() {
        let toc = |all: &[(usize, usize)]| all.iter().map(|&(depth, section)| TocItem { label: String::new(), section, fragment: None, depth }).collect::<Vec<_>>();
        let small = |pages, comic| Small { of: Some(Sheets { pages, shape: 0.75, comic }), across: 3, ..Small::default() };
        let row = |depth, from, to| Line::Pages { depth, from, to };
        // A part and its first chapter begin on the same page: the part has it.
        let all = toc(&[(0, 0), (1, 0), (1, 4), (0, 6)]);
        let pdf = small(8, false);
        assert_eq!(pdf.pages(&all), HashMap::from([(0, 0..4), (2, 4..6), (3, 6..8)]));
        assert_eq!(pdf.lines(&all, &HashSet::from([0, 3]), None), [Line::Entry(0), row(1, 0, 3), row(1, 3, 4), Line::Entry(1), Line::Entry(2), Line::Entry(3), row(1, 6, 8)]);
        assert_eq!(small(4, false).lines(&[], &HashSet::new(), None), [row(0, 0, 3), row(0, 3, 4)]);
        // A comic: a page, a folder of two that is closed or open, and another page.
        let all = toc(&[(0, 0), (0, 1), (1, 1), (1, 2), (0, 3)]);
        assert_eq!(small(4, true).lines(&all, &HashSet::new(), None), [row(0, 0, 1), Line::Entry(1), row(0, 3, 4)]);
        assert_eq!(small(4, true).lines(&all, &HashSet::from([1]), None), [row(0, 0, 1), Line::Entry(1), row(1, 1, 3), row(0, 3, 4)]);
    }
}
