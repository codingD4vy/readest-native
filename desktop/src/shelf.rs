//! The library: covers in a grid or a list, found, grouped and picked as in Readest.

use crate::{
    glass::{Glassy, Kind, glass},
    Menu, Readest,
    dialogs::Dialog,
    drags_window,
    field::{Field, Typed},
    find::AllBooks,
    carry::{Carry, Places},
    motion::{self, EASE, Fade, Glide},
    theme::{self, Theme},
    stream::{Look, On, Row, cover_in, edge, spine},
    ui::{self, Fades, Raised, Scroll, icon, item, rule},
};
use gpui::{
    Anchor, AnyElement, App, ClickEvent, Context, Div, DragMoveEvent, Entity, Focusable, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent, ObjectFit,
    Pixels, Point, ScrollDelta, ScrollEvent, ScrollHandle, ScrollSource, SharedString, Stateful, TouchPhase, Window, div, point, prelude::*, px,
};
use readest_core::{
    audiobook, bookshelves,
    homes::books,
    library::{Book, Criterion, Settings, Shared, lock},
    shelf::{self, Item, Section},
    sync::Do,
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

/// A cover's height by its width.
pub const COVER: f32 = 41. / 28.;

const REFRESH_AT: f32 = 96.;

/// Only a downward drag begun at the top can refresh. Momentum has no new Started event.
fn pull_to_refresh(pull: &mut Option<f32>, phase: TouchPhase, dy: f32, top: bool) -> bool {
    match phase {
        TouchPhase::Started => *pull = (top && dy > 0.).then_some(dy),
        TouchPhase::Moved if top => *pull = pull.map(|p| p + dy).filter(|p| *p > 0.),
        TouchPhase::Ended => return pull.take().is_some_and(|p| top && p >= REFRESH_AT),
        _ => *pull = None,
    }
    false
}

#[test]
fn library_refresh_needs_one_intentional_pull_at_the_top() {
    use TouchPhase::*;
    let mut pull = None;
    let mut step = |phase, dy, top| pull_to_refresh(&mut pull, phase, dy, top);
    for (top, dy) in [(false, 16.), (true, 0.), (true, -16.)] {
        assert!(!step(Started, dy, top));
        assert!(!step(Moved, 120., true));
        assert!(!step(Ended, 0., true));
    }
    for (dy, phase, expected) in [(30., Ended, false), (100., Cancelled, false), (100., Ended, true)] {
        assert!(!step(Started, 10., true));
        assert!(!step(Moved, dy, true));
        assert_eq!(step(phase, 0., true), expected);
        assert!(!step(Moved, 120., true));
        assert!(!step(Ended, 0., true));
    }
}

/// What the shelf showed, for as long as it is seen to go.
pub struct Was {
    open: Option<Open>,
    sections: Arc<Vec<Section>>,
    scroll: ScrollHandle,
}

/// The folder, series or author that is open.
#[derive(Clone)]
struct Open {
    shelf: String,
    by: String,
    name: String,
    search_here: bool,
    /// How far down the library was, and each folder this one is in.
    from: Vec<Pixels>,
}

/// A return path never holds on to the shelf's books or a rendered screen.
struct Visit {
    shelf: String,
    by: String,
    name: String,
    at: Pixels,
}

impl Visit {
    fn enter(self, current: &mut Option<Open>, scroll: &ScrollHandle) {
        let mut from = current.take().map(|o| o.from).unwrap_or_default();
        from.push(scroll.offset().y);
        *current = Some(Open { shelf: self.shelf, by: self.by, name: self.name, search_here: false, from });
        scroll.set_offset(point(px(0.), self.at));
    }

    fn available(&self, sections: &[Section], settings: &Settings) -> bool {
        // Book details open a group across the whole library, even when its shelf is hidden.
        if self.shelf.is_empty() {
            return self.by == settings.library_group_by;
        }
        sections.iter().any(|s| s.shelf.id == self.shelf && s.group_by == self.by
            && s.items.iter().any(|i| matches!(i, Item::Group { name, .. } if *name == self.name)))
    }
}

impl Open {
    fn leave(current: &mut Option<Self>, scroll: &ScrollHandle, forward: Option<&mut Vec<Visit>>) {
        let Some(open) = current else { return };
        if let Some(forward) = forward {
            forward.push(Visit { shelf: open.shelf.clone(), by: open.by.clone(), name: open.name.clone(), at: scroll.offset().y });
        }
        scroll.set_offset(point(px(0.), open.from.pop().unwrap_or_default()));
        if !open.up() {
            *current = None;
        }
    }

    fn icon(&self) -> &'static str {
        match self.by.as_str() {
            "author" => "PiUserCircle",
            "series" => "MdLibraryBooks",
            "tag" => "MdLabelOutline",
            "subject" => "MdCollectionsBookmark",
            "status" => "MdCheckCircleOutline",
            _ => "MdFolderOpen",
        }
    }

    fn label(&self) -> &str {
        if self.by == "status" && let Some(field) = bookshelves::field_of("status")
            && let Some((_, label)) = field.choices.iter().find(|c| c.0 == self.name) {
            return label;
        }
        &self.name
    }

    fn up(&mut self) -> bool {
        self.search_here = false;
        if self.by == "group" && let Some(up) = self.name.rfind('/') {
            self.name.truncate(up);
            return true;
        }
        false
    }

    // Resolve membership before filtering. Custom shelves may limit or
    // exclude books, and a folder's child groups also contain matches.
    fn search<'a>(&self, books: impl Iterator<Item = &'a Arc<Book>>, settings: &Settings, query: &str, pace: &shelf::Pace) -> Vec<Section> {
        let contents = shelf::sections(books, settings, "", Some((&self.shelf, &self.name)), pace);
        let members = contents.iter().flat_map(|s| &s.items).flat_map(Item::books);
        shelf::sections(members, settings, query, None, pace)
    }
}

#[test]
fn forward_restores_each_folder_and_uses_the_latest_parent_scroll() {
    let scroll = ScrollHandle::new();
    let mut current = None;
    let mut forward = Vec::new();
    let at = |y| scroll.set_offset(point(px(0.), px(y)));
    for (name, y) in [("Physics", -120.), ("Physics/Optics", -60.)] {
        at(y);
        Visit { shelf: "custom".into(), by: "group".into(), name: name.into(), at: px(0.) }.enter(&mut current, &scroll);
    }
    current.as_mut().unwrap().search_here = true;
    at(-25.);
    for y in [-60., -120.] {
        Open::leave(&mut current, &scroll, Some(&mut forward));
        assert_eq!(scroll.offset().y, px(y));
    }
    assert!(current.is_none());
    at(-77.);
    for (name, y) in [("Physics", -60.), ("Physics/Optics", -25.)] {
        forward.pop().unwrap().enter(&mut current, &scroll);
        let open = current.as_ref().unwrap();
        assert_eq!((&*open.shelf, &*open.name, open.search_here), ("custom", name, false));
        assert_eq!(scroll.offset().y, px(y));
        at(-14.);
    }
    for y in [-14., -77.] {
        Open::leave(&mut current, &scroll, None);
        assert_eq!(scroll.offset().y, px(y));
    }
    assert!(forward.is_empty());
}

#[test]
fn forward_checks_shelf_grouping_and_membership_and_keeps_slashes_in_tags() {
    let books = [Arc::new(Book { tags: Some(vec!["A/B".into()]), ..Default::default() })];
    let settings = Settings { library_group_by: "tag".into(), ..Default::default() };
    let sections = shelf::sections(books.iter(), &settings, "", None, &Default::default());
    let mut visit = Visit { shelf: sections[0].shelf.id.clone(), by: "tag".into(), name: "A/B".into(), at: px(-8.) };
    assert!(visit.available(&sections, &settings));
    assert!(!visit.available(&[], &settings));
    visit.by = "group".into();
    assert!(!visit.available(&sections, &settings));
    visit.by = "tag".into();
    visit.shelf = "removed".into();
    assert!(!visit.available(&sections, &settings));
    visit.shelf.clear();
    assert!(visit.available(&[], &settings));
    let (mut current, scroll) = (None, ScrollHandle::new());
    visit.enter(&mut current, &scroll);
    Open::leave(&mut current, &scroll, None);
    assert!(current.is_none());
}

#[test]
fn scoped_search_flattens_descendants_and_respects_the_open_grouping() {
    let member = Book {
        hash: "member".into(), title: "A shared title".into(), group_name: Some("Physics/Optics".into()),
        author: "Neil Gaiman, Terry Pratchett".into(), tags: Some(vec!["Red".into(), "Blue".into()]),
        metadata: Some(serde_json::json!({"series": "Light", "subject": ["Color", "Vision"]})),
        reading_status: Some("finished".into()), ..Default::default()
    };
    let outside = Book {
        hash: "outside".into(), title: member.title.clone(), group_name: Some("Physics II".into()),
        author: "Neil Gaiman".into(), ..Default::default()
    };
    let books = [Arc::new(member), Arc::new(outside)];
    for (by, name) in [("group", "Physics"), ("group", "Physics/Optics"), ("series", "Light"),
        ("author", "Terry Pratchett"), ("subject", "Color"), ("tag", "Blue"), ("status", "finished")] {
        let settings = Settings { library_group_by: by.into(), ..Default::default() };
        let mut open = Open { shelf: String::new(), name: name.into(), by: by.into(), search_here: true, from: Vec::new() };
        let found = open.search(books.iter(), &settings, "shared", &Default::default());
        assert_eq!(found.len(), 1, "{by}");
        assert!(matches!(&found[0].items[..], [Item::Book(b)] if b.hash == "member"), "{by}");
        assert!(open.search(books.iter(), &settings, "missing", &Default::default()).is_empty());
        assert_eq!(open.up(), name == "Physics/Optics");
        assert!(!open.search_here);
        if name == "Physics/Optics" { assert_eq!(open.name, "Physics"); }
        assert_eq!(shelf::sections(books.iter(), &settings, "shared", None, &Default::default())[0].items.len(), 2);
    }
}

/// A line of the menu's sorts that is dragged up or down.
struct Sorting {
    by: String,
    /// Which one it was, and which it would be now.
    from: usize,
    over: usize,
    pressed: Pixels,
    moved: f32,
    /// Where the others are on their way to.
    lines: std::cell::RefCell<HashMap<String, Glide>>,
}

/// What is dragged, for the window to know.
struct SortLine(String, usize);

pub struct Shelf {
    search: Entity<Field>,
    /// The search in the books' texts.
    pub all: AllBooks,
    forward: Vec<Visit>,
    open: Option<Open>,
    pub sections: Arc<Vec<Section>>,
    /// Set when `items` have to be worked out again.
    pub stale: bool,
    /// It is put in order in a while.
    pub settles: Option<gpui::Task<()>>,
    /// The books picked, in select mode.
    pub picked: Option<HashSet<String>>,
    pub covers: Covers,
    pub reflows: crate::reflow::Saved,
    /// The rows of these sections, for as many columns of this width in a window of this one.
    rows: std::cell::RefCell<Option<KeptRows>>,
    /// How wide each letter is in the font of titles, for a size of 1.
    letters: std::cell::OnceCell<[f32; 128]>,
    /// How high they are by their width.
    shapes: std::cell::RefCell<HashMap<PathBuf, f32>>,
    count: usize,
    /// How many books are on the shelves that show, in groups as well.
    shown: usize,
    pub scroll: ScrollHandle,
    refresh_pull: Option<f32>,
    /// Where that was with the last frame.
    pub at: std::cell::Cell<f32>,
    /// How far along the shelves in one row are.
    along: HashMap<String, ScrollHandle>,
    /// The time a page of each book takes, which is worked out where books go by the time they still take.
    pub pace: shelf::Pace,
    timed: bool,
    sorting: Option<Sorting>,
    pub carry: Option<Carry>,
    pub places: std::rc::Rc<std::cell::RefCell<Places>>,
    pub flights: Rc<std::cell::RefCell<crate::flights::Flights>>,
    pub faces: Rc<std::cell::RefCell<crate::flights::Faces>>,
    /// How covers look off the shelves: as on the default one.
    pub look: Look,
    /// How many lines titles take, in letters and a width of these sizes.
    lines: std::cell::RefCell<HashMap<(String, u32, u32), usize>>,
}

type KeptRows = (Arc<Vec<Section>>, (usize, u32, u32, bool, bool), Rc<Vec<Row>>);

/// Which books have a cover, looked for when each is first shown: a library can have thousands.
#[derive(Default)]
pub struct Covers {
    library: PathBuf,
    known: std::cell::RefCell<HashMap<String, Option<PathBuf>>>,
}

impl Covers {
    pub fn get(&self, hash: &str) -> Option<PathBuf> {
        if let Some(known) = self.known.borrow().get(hash) {
            return known.clone();
        }
        let path = Some(readest_core::library::cover_path(&self.library, hash)).filter(|p| p.exists());
        self.known.borrow_mut().insert(hash.to_owned(), path.clone());
        path
    }

    /// Those that weren't there may have come.
    pub fn look_again(&mut self) {
        self.known.get_mut().retain(|_, path| path.is_some());
    }
}

fn title_font() -> gpui::Font {
    gpui::Font { weight: FontWeight::SEMIBOLD, ..gpui::font("Inter") }
}

/// What a book's progress is shown as.
pub fn percent(book: &Book) -> Option<String> {
    if book.is_audiobook() && readest_core::abs::media(book) == "podcast" {
        let n = readest_core::abs::episodes(book);
        return Some(if n == 1 { "1 episode".into() } else { format!("{n} episodes") });
    }
    if book.is_audiobook() {
        let (at, all) = (book.progress.map_or(0., |p| p.0), book.lasts()?);
        let says = audiobook::length(if at > 0. { all - at } else { all });
        return Some(if at > 0. { format!("-{says}") } else { says });
    }
    let (_, of) = book.progress.filter(|p| p.1 > 0.)?;
    Some(if of == 1. { "100%".into() } else { format!("{:.0}%", book.fraction()? * 100.) })
}

impl Shelf {
    pub fn new(window: &mut Window, cx: &mut Context<Readest>) -> Self {
        let search = cx.new(|cx| Field::new("Search Books...", cx).pale(0.5));
        cx.subscribe_in(&search, window, |this, _, typed: &Typed, window, cx| this.typed_for_books(typed, window, cx))
        .detach();
        Self {
            search, all: AllBooks::default(), forward: Vec::new(), open: None, sections: Arc::default(), stale: true, settles: None, picked: None, covers: Covers::default(), rows: Default::default(), letters: Default::default(), shapes: Default::default(), count: 0, shown: 0,
            reflows: Default::default(), refresh_pull: None,
            scroll: ScrollHandle::new(), at: Default::default(), along: HashMap::from([("preview".into(), ScrollHandle::new())]), look: Look::default(), lines: Default::default(),
            pace: Default::default(), timed: false, sorting: None, carry: None, places: Default::default(), flights: Default::default(), faces: Default::default(),
        }
    }

    pub fn field(&self) -> &Entity<Field> {
        &self.search
    }

    pub fn text(&self, cx: &App) -> String {
        self.search.read(cx).text().to_owned()
    }

    pub fn set_text(&mut self, text: &str, cx: &mut App) {
        self.search.update(cx, |f, cx| f.set(text, cx));
        self.queried();
    }

    /// Other books may be asked for.
    pub fn queried(&mut self) {
        self.stale = true;
        self.scroll.set_offset(Point::default());
    }

    /// Books came, went or changed. A cover may be new.
    pub fn changed(&mut self, library: &Shared) {
        self.stale = true;
        let library = lock(library);
        self.count = library.books().count();
        self.covers.library = library.dir().to_owned();
        self.covers.look_again();
    }

    /// A cover came, or another one than there was.
    pub fn cover(&mut self, library: &Shared, hash: String, cx: &mut App) {
        let path = lock(library).cover_path(&hash);
        self.shapes.borrow_mut().remove(&path);
        crate::covers::forget(&path, cx);
        self.covers.known.get_mut().insert(hash, Some(path));
        *self.rows.get_mut() = None;
    }

    pub fn shown_books(&self) -> Vec<String> {
        let mut all: Vec<_> = self.items().flat_map(|i| hashes(i.books())).collect();
        all.sort();
        all.dedup();
        all
    }

    pub fn first_book(&self) -> Option<String> {
        self.items().find_map(|i| match i {
            Item::Book(b) => Some(b.hash.clone()),
            Item::Group { books, .. } => books.first().map(|b| b.hash.clone()),
        })
    }

    /// Opens a group of the library itself.
    pub fn show_group(&mut self, by: &str, name: &str, cx: &mut App) {
        self.set_text("", cx);
        self.forward.clear();
        self.open = Some(Open { search_here: false, shelf: String::new(), by: by.to_owned(), name: name.to_owned(), from: vec![px(0.)] });
        self.stale = true;
        self.scroll.set_offset(Point::default());
    }

    pub fn was(&self) -> Was {
        let scroll = ScrollHandle::new();
        scroll.set_offset(self.scroll.offset());
        Was { open: self.open.clone(), sections: self.sections.clone(), scroll }
    }

    pub fn trade(&mut self, was: &mut Was) {
        std::mem::swap(&mut self.open, &mut was.open);
        std::mem::swap(&mut self.sections, &mut was.sections);
        std::mem::swap(&mut self.scroll, &mut was.scroll);
    }

    /// The folder new books go in: the one that is open.
    pub fn folder(&self) -> Option<String> {
        self.open.as_ref().filter(|o| o.by == "group").map(|o| o.name.clone())
    }

    /// The group that is open, or nothing.
    pub fn opened(&self) -> String {
        self.open.as_ref().map(|o| o.name.clone()).unwrap_or_default()
    }

    pub fn search_scope(&self) -> Option<bool> {
        self.open.as_ref().filter(|_| crate::mods::mods().search_group).map(|o| o.search_here)
    }

    pub fn reset_scope(&mut self) {
        if let Some(o) = &mut self.open { o.search_here = false; }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub fn along(&self, shelf: &str) -> ScrollHandle {
        self.along.get(shelf).cloned().unwrap_or_default()
    }

    fn items(&self) -> impl Iterator<Item = &Item> {
        self.sections.iter().flat_map(|s| &s.items)
    }

    pub fn arrange(&mut self, library: &Shared, settings: &Settings, cx: &App) {
        if !std::mem::take(&mut self.stale) {
            return;
        }
        let library = lock(library);
        self.timed = shelf::is_timed(settings);
        if self.timed {
            self.pace = lock(&library.stats).usual_pages();
        }
        let query = if self.all.on { "" } else { self.search.read(cx).text() };
        self.sections = Arc::new(loop {
            if !query.trim().is_empty() && self.search_scope() == Some(true) && let Some(o) = &self.open {
                break o.search(library.on_shelf(), settings, query, &self.pace);
            }
            let open = self.open.as_ref().map(|o| (&*o.shelf, &*o.name));
            let sections = shelf::sections(library.on_shelf(), settings, query, open, &self.pace);
            if !sections.is_empty() || self.open.is_none() || !query.is_empty() {
                break sections;
            }
            // The last book left the folder: back out of it.
            self.forward.clear();
            Open::leave(&mut self.open, &self.scroll, None);
        });
        self.stale = false;
        self.shown = self.items().flat_map(Item::books).map(|b| &*b.hash).collect::<HashSet<_>>().len();
        for s in self.sections.iter() {
            self.along.entry(s.shelf.id.clone()).or_default();
        }
        let default = bookshelves::shelves(settings).into_iter().find(|s| s.definition.id == bookshelves::DEFAULT);
        self.look = default.map(|s| Look::of(&s.definition)).unwrap_or_default();
        if let Some(picked) = &mut self.picked {
            picked.retain(|hash| library.books().any(|b| b.hash == *hash));
        }
    }

    pub fn picked(&self) -> Vec<String> {
        self.picked.iter().flatten().cloned().collect()
    }
}

fn hashes(books: &[Arc<Book>]) -> Vec<String> {
    books.iter().map(|b| b.hash.clone()).collect()
}

impl Readest {
    pub fn toggle_on_top(&mut self, cx: &mut Context<Self>) {
        let on = !self.settings.always_on_top;
        self.set(|s| s.always_on_top = on);
        cx.defer(move |cx| crate::windows::each(cx, |_, window, _| crate::windows::on_top(window, on)));
    }

    pub fn shelf_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        if !self.focus.is_focused(window) || self.peek_key(key, window, cx) {
            return;
        }
        match key {
            "escape" if self.shelf.carry.take().is_some() => drop(cx.stop_active_drag(window)),
            "escape" => drop(self.shelf_back()),
            "backspace" => self.up_to(None),
            "pageup" | "pagedown" => self.turn_shelf(key == "pagedown", window),
            "home" => self.shelf.scroll.set_offset(Point::default()),
            "end" => self.shelf.scroll.scroll_to_bottom(),
            _ => {}
        }
    }

    /// Out of the group that is open, or as many folders up as it takes to be in only so many.
    /// Readest fades between folders, but not when it leaves a group of another kind.
    fn up_to(&mut self, folders: Option<usize>) {
        let was = self.shelf.was();
        let deep = |shelf: &Shelf| shelf.open.as_ref().map_or(0, |o| 1 + o.name.matches('/').count());
        let shelf = &mut self.shelf;
        loop {
            Open::leave(&mut shelf.open, &shelf.scroll, Some(&mut shelf.forward));
            if folders.is_none_or(|n| deep(shelf) <= n) { break; }
        }
        shelf.stale = true;
        if crate::motion::redux().is_some() || was.open.as_ref().is_some_and(|o| o.by == "group") {
            self.pass = Some(crate::motion::Pass::group(was, true));
        }
    }

    fn enter_group(&mut self, visit: Visit) {
        let was = self.shelf.was();
        visit.enter(&mut self.shelf.open, &self.shelf.scroll);
        self.shelf.stale = true;
        self.pass = Some(crate::motion::Pass::group(was, false));
    }

    pub fn navigate_group(&mut self, way: gpui::NavigationDirection, cx: &App) {
        let shelf = &self.shelf;
        if shelf.picked.is_some() || shelf.carry.is_some() || cx.has_active_drag()
            || self.searches_books() || !shelf.search.read(cx).text().trim().is_empty() {
            return;
        }
        match way {
            gpui::NavigationDirection::Back => { self.shelf_back(); }
            gpui::NavigationDirection::Forward => {
                self.shelf.arrange(&self.library, &self.settings, cx);
                let Some(visit) = self.shelf.forward.pop() else { return };
                if visit.available(&self.shelf.sections, &self.settings) {
                    self.enter_group(visit);
                } else {
                    self.shelf.forward.clear();
                }
            }
        }
    }

    /// Out of picking, or of the folder that is open. False when there is nothing to leave.
    pub fn shelf_back(&mut self) -> bool {
        if self.shelf.picked.is_some() {
            self.pick_mode(false);
        } else if self.shelf.open.is_some() {
            self.up_to(None);
        } else {
            return false;
        }
        true
    }

    pub fn shelf_action(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        match id {
            "onShowSearchBar" => self.shelf.search.focus_handle(cx).focus(window, cx),
            "onToggleSelectMode" => self.pick_mode(self.shelf.picked.is_none()),
            _ => return false,
        }
        true
    }

    pub fn pick_mode(&mut self, on: bool) {
        self.shelf.picked = on.then(HashSet::new);
    }

    /// Picks these, or lets go of them if all are picked.
    fn pick_books(&mut self, hashes: &[String]) {
        if self.shelf.picked.is_none() {
            crate::device::ask("buzz", "medium");
        }
        let picked = self.shelf.picked.get_or_insert_default();
        if hashes.iter().all(|h| picked.contains(h)) {
            picked.retain(|h| !hashes.contains(h));
        } else {
            picked.extend(hashes.iter().cloned());
        }
    }

    pub fn set_status(&mut self, hashes: &[String], status: Option<&str>) {
        lock(&self.library).set_status(hashes, status);
        self.shelf.stale = true;
        self.sync.ask(Do::Changed);
    }

    /// Sends a book to the cloud, or gets it from there.
    pub fn transfer(&mut self, book: &Book, window: &mut Window, cx: &mut Context<Self>) {
        if book.is_streamed() || books::is_theirs(book) {
            return self.keep_streamed(book.clone(), window, cx);
        }
        if self.account.is_none() {
            return self.sign_in(window, cx);
        }
        let hash = book.hash.clone();
        self.sync.ask(if book.downloaded_at.is_some() { Do::Upload(hash) } else { Do::Download(hash) });
        cx.notify();
    }

    fn pull_library(&mut self, e: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ScrollDelta::Pixels(delta) = e.delta else { return };
        if e.source != ScrollSource::Touch {
            return;
        }
        let top = self.shelf.scroll.offset().y >= px(0.) && self.shelf.at.get() <= 0.;
        let before = self.shelf.refresh_pull;
        if pull_to_refresh(&mut self.shelf.refresh_pull, e.touch_phase, delta.y.into(), top) {
            window.prevent_default();
            self.shelf.changed(&self.library);
            self.look_in_folders(window, cx);
            if self.account.is_some() {
                self.sync.ask(Do::Library);
            }
            let local = self.account.is_none() && self.settings.auto_import_folders.is_empty();
            self.say(if local { "Library refreshed" } else { "Refreshing library…" }, false, cx);
        }
        if before != self.shelf.refresh_pull {
            cx.notify();
        }
    }

    pub fn render_shelf(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        if self.shelf.sorting.is_some() && !cx.has_active_drag() {
            self.end_sorting();
        }
        self.carry_on(window, cx);
        readest_core::timed!(self.shelf.arrange(&self.library, &self.settings, cx), "puts the shelf in order");
        let pinned = self.pins_details(window, cx);
        crate::times::arrived();
        window.on_next_frame(|_, _| crate::times::shown());
        let t = self.theme;
        let (high, cell, columns) = self.cells(window);
        let rows = self.shelf_rows((cell, columns), window);
        let scroll = self.shelf.scroll.clone();
        let empty = self.shelf.count == 0;
        let texts = self.searches_books();
        let body = if texts {
            self.render_all_results(cx).into_any_element()
        } else if empty {
            self.render_empty(cx).into_any_element()
        } else if self.shelf.sections.is_empty() {
            // Those that were there go as they do from one search to the next, and come so again.
            let _ = self.shelf.fly(crate::flights::NONE, f32::from(scroll.offset().y), false);
            ui::moves("no books", ui::How::Fades, crate::motion::MENU, div().px(px(edge())).py_8().text_color(t.faint(0.6)).child("No books"))
        } else {
            self.render_stream("shelf", &self.shelf.sections, &rows, &scroll, (high, cell), false, window, cx).into_any_element()
        };
        let searching = !self.shelf.search.read(cx).text().trim().is_empty();
        let refresh = !texts && !searching && !self.syncing && self.shelf.picked.is_none() && self.shelf.carry.is_none()
            && !cx.has_active_drag() && self.dialog.is_none() && self.menu.is_none();
        if !refresh {
            self.shelf.refresh_pull = None;
        }
        let out = self.goes_out(cx);
        let shelf = div()
            .h_full()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .bg(if t.eink { t.base100 } else { t.base200 })
            .relative()
            .children(self.textured(theme::written(t.base200), cx))
            .when(self.floats(cx) == 0., |el| el.child(self.render_shelf_header(window, cx)))
            .when(self.shelf.is_open() && !searching, |el| el.child(self.render_group_header(cx)))
            .when(searching && !self.shelf.all.on, |el| el.child(self.render_to_contents(cx)))
            // Under bars of glass it goes on to the edges of a phone's screen.
            .child(div().relative().flex_1().min_h_0().mt(-out.top).mb(-out.bottom)
                .when(refresh, |el| el.on_scroll(cx.listener(Self::pull_library)))
                .child(body).children(self.render_way_up()).when(!texts, |el| el.child(ui::scroll_bar("shelf-bar", Scroll::Area(scroll.clone()), ui::Bar::Plain))))
            .when_some(self.shelf.refresh_pull, |el, pull| {
                let ready = pull >= REFRESH_AT;
                let part = (pull / REFRESH_AT).min(1.);
                let hint = div().flex().items_center().gap_2().px_3().py_2().rounded_full().shadow_sm().bg(t.base100).text_sm().text_color(t.text)
                    .child(icon("MdSync", 18., t.text).with_transformation(gpui::Transformation::rotate(gpui::percentage(part))))
                    .child(if ready { "Release to refresh" } else { "Pull to refresh" });
                el.child(div().absolute().left_0().right_0().top(px(self.header() + 28. * part)).flex().justify_center().child(hint))
            })
            .when(self.floats(cx) > 0., |el| {
                let fade = |angle: f32| div().absolute().left_0().right_0().bg(gpui::linear_gradient(angle, gpui::linear_color_stop(t.base200.opacity(0.8), 0.), gpui::linear_color_stop(t.base200.opacity(0.), 1.)));
                // What goes under them fades out, as at the edges that Apple's scroll views have there.
                el.child(fade(180.).top(-out.top).h(out.top + px(self.header() + 12.))).when(self.search_is_low() && self.shelf.picked.is_none(), |el| el.child(fade(0.).bottom(-out.bottom).h(out.bottom + px(76.))))
                    .child(div().absolute().top_0().left_0().right_0().child(self.render_shelf_header(window, cx)))
            })
            .when(self.search_is_low() && self.shelf.picked.is_none(), |el| {
                let search = self.render_shelf_search(window, cx);
                el.child(div().absolute().bottom(px(12.)).left_4().right_4().flex().child(search))
            })
            .when(crate::material::library(&t) && self.shelf.picked.is_none() && !empty && !texts, |el| el.child(self.render_adding(cx)))
            .when(self.steps() && !empty && !texts, |el| el.child(self.render_turns(rows, f32::from(scroll.bounds().size.height), cx)))
            .when(self.shelf.picked.is_some() && self.dialog.is_none(), |el| el.child(self.render_pick_bar(cx)))
            .children(self.render_playing(cx))
            .children(match self.menu.clone() {
                Some(Menu::OnBook(hash, at)) => self.book_menu(&hash, cx).map(|m| ui::menu_at(at, m).into_any_element()),
                Some(Menu::OnGroup(books, at)) => Some(ui::menu_at(at, self.group_menu(books, cx)).into_any_element()),
                _ => None,
            });
        div().size_full().flex().child(shelf).children(pinned.map(|wide| self.render_details(Some(wide), cx)))
    }

    /// On a phone the glass one for searching is where the thumb is.
    pub fn search_is_low(&self) -> bool {
        self.slim && crate::glass::library(&self.theme)
    }

    /// How high a header is that floats over the books: one of glass, where nothing else is between.
    pub fn floats(&self, cx: &App) -> f32 {
        let searching = !self.shelf.search.read(cx).text().trim().is_empty();
        let alone = !self.shelf.is_open() && !searching && !self.shelf.all.on && !self.shelf.sections.is_empty();
        if alone && crate::glass::library(&self.theme) { self.header() } else { 0. }
    }

    /// How far the books go on beyond the room that a phone leaves.
    pub fn goes_out(&self, cx: &App) -> gpui::Edges<Pixels> {
        if self.floats(cx) > 0. { self.inset } else { Default::default() }
    }

    pub fn header(&self) -> f32 {
        if crate::material::library(&self.theme) { 64. } else if self.slim || crate::glass::library(&self.theme) { 52. } else { 44. }
    }

    /// To add books, and to pick some.
    fn shelf_actions(&self, faint: gpui::Hsla, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let (t, picking, small) = (self.theme, self.shelf.picked.is_some(), ui::wide() <= 480.);
        let adds = div()
            .relative()
            .child(self.bar_icon("PiPlus", ui::exact(20.), "Import Books", Menu::Import(false), faint, cx).when(!crate::glass::library(&t), |el| el.size_6()))
            .when(self.menu == Some(Menu::Import(false)), |el| el.child(ui::drop_down(Anchor::TopCenter, self.import_menu(cx))));
        let picks = ui::button(if picking { "PiSelectionAllFill" } else { "PiSelectionAll" }, ui::exact(24.), "Select Books", &t)
            .map(|el| if crate::glass::library(&t) { el } else if small { el.ml_2().w(px(30.)) } else { el.ml_4() })
            .rounded_full()
            .opacity(0.6)
            .on_click(cx.listener(move |this, _, _, cx| {
                this.pick_mode(!picking);
                cx.notify();
            }));
        [adds.into_any_element(), picks.into_any_element()]
    }

    /// The field to search in, with the buttons for what is in the library unless those have a place of their own.
    fn render_shelf_search(&self, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let shelf = &self.shelf;
        let typed = !shelf.search.read(cx).text().is_empty();
        let count = if shelf.search_scope() == Some(false) { shelf.count } else { shelf.shown };
        let (apart, material) = (crate::glass::library(&t), t.material.filter(|_| crate::material::library(&t)));
        let all = shelf.all.on;
        // `isPhone`, which is narrower than where its layout begins.
        let (slim, small) = (self.slim, ui::wide() <= 480.);
        let scope = shelf.open.as_ref().filter(|_| crate::mods::mods().search_group);
        let mut hints: Vec<SharedString> = Vec::new();
        if let Some(o) = scope.filter(|o| o.search_here) {
            hints.push(format!("Search in {}…", o.label()).into());
        }
        if all && !small {
            hints.push(format!("Search contents in {count} book{}...", if count == 1 { "" } else { "s" }).into());
        }
        hints.extend(if count > 1 { [format!("Search in {count} books...").into(), format!("{count} books").into()] } else { ["Search Books...".into(), "Search...".into()] });
        shelf.search.update(cx, |f, _| f.set_hints(hints, count));
        let faint = t.faint(if material.is_some() { 0.8 } else { 0.5 });
        div()
            .id("search")
            .occlude()
            .flex_1()
            .min_w_0()
            .h(px(match slim { _ if material.is_some() => 48., true if apart => 48., _ if apart => 36., true => 36., false => 28. }))
            .relative()
            .pl(px(if material.is_some() { 10. } else { 6. }))
            .when(!all, |el| el.pr(px(if small || apart || material.is_some() { 6. } else { 28. })))
            .flex()
            .items_center()
            .rounded_full()
            .map(|el| if t.eink { el.lined(&t) } else { el.bg(material.map_or(t.base300.opacity(0.45), |m| m.high)) })
            .when(apart, |el| el.glassy(Kind::Bar, &t))
            .child(self.render_target(cx))
            .when_some(scope, |el, o| {
                let active = o.search_here;
                let label = if active { "Search entire library".to_owned() } else { format!("Search only in {}", o.label()) };
                el.child(ui::button(o.icon(), 17., label, &t).w_7().h_7().rounded_full()
                    .when(active, |el| el.bg(t.primary.opacity(0.20)).border_1().border_color(t.tint(t.primary, 1.)))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if let Some(open) = &mut this.shelf.open { open.search_here = !active; }
                        this.search_in_books(this.shelf.all.on, window, cx);
                        this.shelf.field().focus_handle(cx).focus(window, cx);
                    })))
            })
            .child(div().ml(px(2.)).flex_1().min_w_0().h_5().font_weight(FontWeight::LIGHT).child(shelf.search.clone()).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.shelf.all.recent = true;
                cx.notify();
            })))
            .when(typed, |el| {
                el.child(
                    div().id("Clear Search").role(gpui::Role::Button).aria_label("Clear Search").flex_none().pr_1().cursor_pointer().child(icon("IoMdCloseCircle", 16., t.faint(0.4))).on_click(cx.listener(|this, _, window, cx| {
                        this.shelf.set_text("", cx);
                        this.typed_for_books(&Typed::Changed, window, cx);
                    })),
                )
            })
            .children(self.render_recent(window, cx))
            .when(all, |el| el.child(self.render_all_options(cx)))
            .when(!all && !apart, |el| {
                let [adds, picks] = self.shelf_actions(faint, cx);
                // Material has a button of its own over the books for the first.
                el.when(material.is_none(), |el| el.child(div().ml_2().mr_3().h_4().w(px(1.)).bg(t.faint(0.35))).child(adds)).child(picks)
            })
    }

    fn render_shelf_header(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (t, slim, shelf) = (self.theme, self.slim, &self.shelf);
        let (picking, apart, low) = (shelf.picked.is_some(), crate::glass::library(&t), self.search_is_low());
        // Buttons that belong together share a capsule.
        let group = move || if apart { crate::glass::group(div(), if slim { 40. } else { 36. }, 32., &t).occlude().gap_2() } else { div().flex().items_center() };
        // Keep the same icons and hit targets while menus and selection
        // change. On iPad the capsule itself already uses UIKit glass.
        let actions = (apart && !shelf.all.on).then(|| group().children(self.shelf_actions(t.text, cx)));
        // The name that was large goes up into the bar as that scrolls away.
        let name = low.then(|| {
            let gone = if self.floats(cx) > 0. { (-f32::from(shelf.scroll.offset().y) / 40.).clamp(0., 1.) } else { 1. };
            div().flex_1().min_w_0().truncate().text_size(px(17.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text.opacity(gone)).child("Library")
        });
        let search = (!low).then(|| self.render_shelf_search(window, cx));
        let all = shelf.picked.as_ref().is_some_and(|p| !p.is_empty() && p.len() == self.shelf.shown);
        drags_window(div().id("header"))
            .h(px(self.header()))
            .flex_none()
            .pl(px(edge()))
            .pr(px(if slim || self.window_buttons(window).is_some() { 16. } else { 24. }))
            .flex()
            .items_center()
            .gap(px(match slim {
                _ if apart => 8.,
                true => if ui::wide() <= 361. { 8. } else { 24. },
                false => 48.,
            }))
            .children(name)
            .children(search)
            .children(actions)
            .child(if picking {
                ui::link(if all { "Deselect" } else { "Select All" }, t.faint(0.85))
                    .occlude()
                    .map(|el| if slim { el.w(px(72.)).text_size(px(16.)) } else { el.w_20() })
                    .text_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let books = if all { HashSet::new() } else { this.shelf.shown_books().into_iter().collect() };
                        this.shelf.picked = Some(books);
                        cx.notify();
                    }))
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .items_center()
                    .gap(px(if slim { 8. } else { 16. }))
                    .when(apart, |el| el.gap_2())
                    .child(group().when(!apart, |el| el.gap(px(if slim { 8. } else { 16. })))
                    .child(
                        div()
                            .relative()
                            .child(self.bar_icon("PiDotsThreeCircle", 18., "View Menu", Menu::View, t.text, cx))
                            .when(self.menu == Some(Menu::View), |el| el.child(ui::drop_down(Anchor::TopRight, self.view_menu(window, cx)))),
                    )
                    .child(
                        div()
                            .relative()
                            .child(self.bar_icon("MdOutlineMenu", 18., "Settings Menu", Menu::App, t.text, cx))
                            .when(self.menu == Some(Menu::App), |el| el.child(ui::drop_down(Anchor::TopRight, self.app_menu(cx)))),
                    ))
                    .children(self.window_buttons(window))
                    .into_any_element()
            })
    }

    /// A button in a title bar that opens a menu.
    pub fn bar_icon(
        &self, name: &'static str, size: f32, label: &'static str, menu: Menu, color: gpui::Hsla, cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let open = self.menu.as_ref() == Some(&menu);
        // On glass it has no edge of its own.
        let glass = glass(Kind::Bar, &t).is_some();
        let button = if open { ui::mute_button(name, size, label.into(), &Theme { text: color, ..t }) } else { ui::button(name, size, label, &Theme { text: color, ..t }) };
        button
            .occlude()
            .border_1()
            .border_color(if open && !glass && t.material.is_none() { t.faint(0.08) } else { gpui::transparent_black() })
            .when(open, |b| b.bg(match t.material { Some(m) => m.picked, None if glass => t.text.opacity(0.1), None => t.base300.opacity(0.5) }))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = Some(menu.clone());
                let s = &this.settings;
                this.unfolded = [("Group by...", s.library_group_by_expanded), ("Sort by...", s.library_sort_by_expanded)].map(|(key, on)| (key, Fade::folds(on))).into();
                cx.notify();
            }))
    }

    fn import_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let mut own = self.imports(cx);
        let far = own.split_off(own.len() - 4);
        ui::menu(&self.theme).children(own).child(ui::rule(&self.theme)).children(far)
    }

    /// The ways to add books: from here, and from the net.
    fn imports(&self, cx: &mut Context<Self>) -> Vec<Stateful<Div>> {
        let mut all = vec![
            self.pick("From Local File", "IoFileTray", cx, |this, window, cx| this.choose_files(false, window, cx)),
            self.pick("From Directory", "IoFileTray", cx, |this, window, cx| this.choose_files(true, window, cx)),
            self.pick("From Pasted Text", "MdContentPaste", cx, |this, window, cx| this.paste_book(window, cx)),
            self.pick("From Web Browser", "MdLanguage", cx, |this, window, cx| this.show_web_sources(window, cx)),
            self.pick("From Web Novel", "MdMenuBook", cx, |this, window, cx| this.ask_for_novel(window, cx)),
            self.pick("From Feed URL", "MdRssFeed", cx, |this, window, cx| this.ask_for_feed(window, cx)),
            self.pick("Online Library", "LuLibrary", cx, |this, _, _| this.show_catalogs()),
        ];
        // A phone's own picker has no folders for that.
        if !crate::phone() {
            all.insert(1, self.pick("From Image Folder", "MdMenuBook", cx, |this, window, cx| this.choose_pictures(window, cx)));
        }
        all
    }

    fn view_menu(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (t, s) = (self.theme, &self.settings);
        let low = px(if self.slim { 4. } else { 6. });
        let mode = |label: &'static str, mode: &'static str, cx: &mut Context<Self>| {
            let on = s.library_view_mode == mode;
            self.choose(label, on, cx, move |this, _, _| this.set(|s| s.library_view_mode = mode.into())).py(low)
        };
        let group = |label: &'static str, by: &'static str, cx: &mut Context<Self>| {
            let on = s.library_group_by == by;
            self.choose(label, on, cx, move |this, _, _| {
                this.set(|s| s.library_group_by = by.into());
                this.shelf.open = None;
                this.shelf.forward.clear();
            })
            .py(low)
        };
        let list = s.library_view_mode == "list";
        let columns = s.library_columns;
        ui::menu(&t)
            .child(self.pick("Bookshelves", "", cx, |this, _, cx| this.open_bookshelves(cx)).min_h(px(44.)))
            .child(rule(&t))
            .child(mode("List", "list", cx))
            .child(mode("Grid", "grid", cx))
            .child(mode("Masonry", "masonry", cx))
            .child(rule(&t))
            .child(div().h_8().flex().items_center().pl(px(12. + ui::big(16.))).text_size(px(if self.slim { 14. } else { 12. })).text_color(t.tint(theme::hsla(0x9ca3af), 1.)).child("Columns"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .when(list, |el| el.opacity(0.4))
                    .child(item("Auto", ui::check(s.library_auto_columns), &t).py_2().min_h(px(40.)).when(!list, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.set(|s| s.library_auto_columns = !s.library_auto_columns);
                            cx.notify();
                        }))
                    }))
                    .child(self.stepped("Columns", div().w_10().text_center().when(s.library_auto_columns, |el| el.opacity(0.5)), columns as f32, 1., match ui::wide() {
                        w if w < 640. => (1., 4.),
                        w if w < 1024. => (2., 6.),
                        _ => (3., 12.),
                    }, cx, move |this, columns, _| {
                        if !list {
                            this.set(|s| (s.library_auto_columns, s.library_columns) = (false, columns as usize));
                        }
                    }).pr_1()),
            )
            .child(rule(&t))
            .child(self.fold("Group by...", "Group by...", "", 4., cx))
            .children(self.unfolds("Group by...", |el| el.children(bookshelves::GROUP_LABELS.map(|(by, label)| group(label, by, cx)))))
            .child(rule(&t))
            .child(self.fold("Sort by...", "Sort by...", "", 4., cx))
            .children(self.unfolds("Sort by...", |el| {
                el.child(item("Custom", ui::check(self.sorted_by_hand()), &t).py(low).on_click(cx.listener(|this, _, _, cx| {
                    let on = !this.sorted_by_hand();
                    this.sort_by_hand(on);
                    cx.notify();
                })))
                .child(rule(&t))
                .child(self.sort_list(window, cx))
            }))
    }

    /// The shelf that the menu is about: the one that is open, or the default one.
    fn menu_shelf(&self) -> bookshelves::Shelf {
        let id = self.shelf.open.as_ref().map(|o| &*o.shelf).filter(|s| !s.is_empty()).unwrap_or(bookshelves::DEFAULT);
        let mut all = bookshelves::shelves(&self.settings);
        let at = all.iter().position(|s| s.definition.id == id).or(all.iter().position(|s| s.definition.id == bookshelves::DEFAULT));
        all.swap_remove(at.expect("a default shelf"))
    }

    fn sorted_by_hand(&self) -> bool {
        self.settings.library_sort_custom || self.menu_shelf().by_hand
    }

    fn sort_by_hand(&mut self, on: bool) {
        if !on {
            let order = self.sort_order();
            return self.sort_by(order);
        }
        self.free_shelf();
        self.set(|s| (s.library_sort_custom, s.library_sort_by_auto) = (true, false));
    }

    /// A shelf in an order of its own goes by the menu again.
    fn free_shelf(&mut self) {
        let mut shelf = self.menu_shelf();
        if shelf.by_hand {
            shelf.definition.use_global_sort = Some(true);
            self.set(|s| bookshelves::save(&mut s.replicas, &shelf.definition, false));
            self.sync.ask(Do::Changed);
        }
    }

    fn sort_order(&self) -> Vec<Criterion> {
        shelf::sort_order(&self.settings).into_iter().map(|(by, ascending)| Criterion { by: by.into(), ascending }).collect()
    }

    fn sort_by(&mut self, order: Vec<Criterion>) {
        self.free_shelf();
        self.set(|s| shelf::set_sort_order(s, order));
    }

    /// Everything to sort by, what counts most at the top. A line is dragged by its handle, and turned round by a press.
    fn sort_list(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        const LINE: f32 = 32.;
        let t = self.theme;
        let order = self.sort_order();
        let (auto, by_hand) = (if self.menu_shelf().by_hand { Vec::new() } else { shelf::auto_sorts(&self.settings) }, self.sorted_by_hand());
        let count = order.len();
        let mut moves = false;
        let mut lines: Vec<_> = order.iter().enumerate().map(|(i, c)| {
            let held = self.shelf.sorting.as_ref().filter(|s| s.by == c.by);
            let away = match &self.shelf.sorting {
                Some(s) if held.is_some() => s.moved,
                Some(s) => {
                    let to = if i > s.from && i <= s.over { -LINE } else if i < s.from && i >= s.over { LINE } else { 0. };
                    let (at, more) = s.lines.borrow_mut().entry(c.by.clone()).or_default().go(to, if t.eink { 1. } else { 200. }, EASE);
                    moves |= more;
                    at
                }
                None => 0.,
            };
            let label = shelf::SORTS.iter().find(|s| s.0 == c.by).map_or("", |s| s.1);
            let shown = if auto.contains(&&*c.by) { format!("{label} (Auto)") } else { label.to_owned() };
            let (this, turned) = (cx.entity().downgrade(), c.by.clone());
            let handle = div()
                .id("handle")
                .relative()
                .h_full()
                .pl_1()
                .pr_2()
                .flex()
                .items_center()
                .cursor_grab()
                .tooltip(ui::tip("Drag to reorder", &t))
                .child(icon("MdDragIndicator", ui::big(16.), t.faint(0.45)))
                .child(ui::finger())
                .on_drag(SortLine(c.by.clone(), i), move |line, _, window, cx| {
                    let (by, from, pressed) = (line.0.clone(), line.1, window.mouse_position().y);
                    let _ = this.update(cx, |this, _| this.shelf.sorting = Some(Sorting { by, from, over: from, pressed, moved: 0., lines: Default::default() }));
                    cx.new(|_| gpui::Empty)
                });
            let line = div()
                .id(SharedString::from(c.by.clone()))
                .absolute()
                .top(px(i as f32 * LINE + away))
                .w_full()
                .h(px(LINE))
                .pr_1()
                .flex()
                .items_center()
                .rounded_md().capsule()
                .when(by_hand, |el| el.opacity(0.5))
                .map(|el| match held {
                    Some(_) => el.bg(t.base300).shadow_sm(),
                    None if self.shelf.sorting.is_none() => el.hover(move |s| s.bg(t.base300)).fades_in(t, 200.),
                    None => el,
                })
                .child(handle)
                .child(
                    div()
                        .id("turn")
                        .role(gpui::Role::MenuItem)
                        .aria_label(format!("{label} ({})", if c.ascending { "Ascending" } else { "Descending" }))
                        .h_full()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .cursor_pointer()
                        .map(|el| if self.slim { el.text_size(px(16.)).line_height(px(24.)) } else { el.text_size(px(14.)).line_height(px(20.)) })
                        .child(div().mr_2().flex_1().min_w_0().child(shown))
                        .child(div().min_w(px(ui::big(16.))).text_center().text_size(px(14.)).text_color(t.faint(0.85)).child(if c.ascending { "↑" } else { "↓" }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let mut order = this.sort_order();
                            order.iter_mut().filter(|c| c.by == turned).for_each(|c| c.ascending = !c.ascending);
                            this.sort_by(order);
                            cx.notify();
                        })),
                );
            (held.is_some(), line)
        }).collect();
        // The one dragged is over the others.
        lines.sort_by_key(|l| l.0);
        if moves {
            window.request_animation_frame();
        }
        div()
            .relative()
            .h(px(count as f32 * LINE))
            .on_drag_move::<SortLine>(cx.listener(move |this, e: &DragMoveEvent<SortLine>, _, cx| {
                if let Some(s) = &mut this.shelf.sorting {
                    s.moved = f32::from(e.event.position.y - s.pressed);
                    s.over = (s.from as f32 + s.moved / LINE).round().clamp(0., count as f32 - 1.) as usize;
                    cx.notify();
                }
            }))
            .children(lines.into_iter().map(|l| l.1))
    }

    /// Puts the line that was dragged where it was let go.
    fn end_sorting(&mut self) {
        let Some(s) = self.shelf.sorting.take().filter(|s| s.from != s.over) else { return };
        let mut order = self.sort_order();
        let line = order.remove(s.from);
        order.insert(s.over, line);
        self.sort_by(order);
    }

    fn app_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let (mode, mode_icon) = self.theme_mode();
        let moving = self.transfers.iter().filter(|t| t.done < 1. && t.failed.is_none()).count();
        let audio = self.audio_queue();
        let (last, windows) = (self.settings.open_last_books, self.settings.open_book_in_new_window);
        let import = self.settings.auto_import_books_on_open;
        ui::menu(&t)
            .min_w(px(215.))
            .map(|el| match &self.account {
                Some(account) => {
                    let name = account.name.as_deref().and_then(|n| n.split(' ').next()).unwrap_or(&account.email);
                    let label = SharedString::from(format!("Logged in as {name}"));
                    el.child(self.keeps_wide()).child(self.fold("account", label, "PiUserCircleCheck", 10., cx)).children(self.unfolds("account", |el| {
                        el.child(self.pick_sync(cx, |this, _, _| this.sync.ask(Do::Library)))
                            .child(self.pick("Account", "", cx, |_, _, cx| cx.open_url("https://web.readest.com/user")))
                            .child(self.pick("Sign Out", "", cx, |this, _, cx| {
                                this.sync.ask(Do::SignOut);
                                this.say("Logged out", false, cx);
                            }))
                            .child(self.pick("Sync Settings", "", cx, |this, _, _| this.show_sync()))
                    }))
                }
                None => el.child(self.pick("Sign In", "PiUserCircle", cx, |this, window, cx| this.sign_in(window, cx))),
            })
            .child(self.pick("Cloud File Transfers", "MdCloudSync", cx, |this, _, _| this.dialog = Some(Dialog::Transfers(0))).when(moving > 0, |el| {
                el.child(div().text_xs().text_color(t.quiet).child(moving.to_string()))
            }))
            .when(audio > 0, |el| el.child(self.pick("Audio Downloads", "TbMusicDown", cx, |this, _, _| this.dialog = Some(Dialog::AudioDownloads))
                .child(div().text_xs().text_color(t.quiet).child(audio.to_string()))))
            .child(self.keeps("Auto Import on File Open", ui::check(import), cx, move |this, _, _| this.set(|s| s.auto_import_books_on_open = !import)))
            .when(cfg!(target_os = "android"), |el| {
                let on = !self.settings.saved_book_cover_for_lock_screen.is_empty();
                el.child(self.keeps("Save Book Cover", ui::check(on), cx, move |this, _, _| this.set(|s| s.saved_book_cover_for_lock_screen = if on { String::new() } else { "default".into() })))
            })
            .child(self.keeps("Open Last Book on Start", ui::check(last), cx, move |this, _, _| this.set(|s| s.open_last_books = !last)))
            .child(rule(&t))
            .when(!crate::phone(), |el| el.child(self.pick("Open Book in New Window", ui::check(windows), cx, move |this, _, _| this.set(|s| s.open_book_in_new_window = !windows)))
            .child(self.pick("Fullscreen", "", cx, |_, window, _| window.toggle_fullscreen()))
            .child(self.pick("Always on Top", ui::check(self.settings.always_on_top), cx, |this, _, cx| this.toggle_on_top(cx))))
            .child(item(mode, mode_icon, &t).on_click(cx.listener(|this, _, _, cx| {
                this.next_theme_mode();
                cx.notify();
            })))
            .child(self.pick("Reading Statistics", "PiChartBar", cx, |this, _, cx| this.open_stats(None, cx)))
            .child(self.pick("Vocabulary", "PiCardsThree", cx, |this, window, cx| this.show_vocabulary(window, cx)))
            .child(self.pick("Settings", "PiGear", cx, |this, _, cx| this.open_settings(cx)))
            .child(rule(&t))
            .child(self.fold("Advanced Settings", "Advanced Settings", "", 10., cx))
            .children(self.unfolds("Advanced Settings", |el| self.advanced_items(el, cx)))
            .child(rule(&t))
            .child(self.pick("About Readest", "", cx, |this, _, _| this.dialog = Some(Dialog::About)))
    }

    /// When the library was last synced.
    pub fn synced(&self) -> String {
        if self.syncing {
            return "Syncing…".into();
        }
        let ago = readest_core::library::now().saturating_sub(self.settings.synced_at) / 60_000;
        match (self.settings.synced_at, ago) {
            (0, _) => "Never synced".into(),
            (_, 0) => "Synced a few seconds ago".into(),
            (_, 1) => "Synced a minute ago".into(),
            (_, 2..60) => format!("Synced {ago} minutes ago"),
            (_, 60..120) => "Synced an hour ago".into(),
            (_, 120..1440) => format!("Synced {} hours ago", ago / 60),
            _ => format!("Synced {} days ago", ago / 1440),
        }
    }

    fn empty_import_action(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        #[cfg(target_os = "ios")]
        if self.use_native_buttons() {
            return native_import().mt_12().h_11().w(px(320.)).max_w_full().into_any_element();
        }
        ui::plate("Import Books", t.primary, t.on_primary(), &t)
            .mt_12()
            .h_11()
            .w(px(320.))
            .max_w_full()
            .on_click(cx.listener(|this, _, window, cx| this.choose_files(false, window, cx)))
            .into_any_element()
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .when(self.slim, |el| el.px(px(40.)))
            .child(icon("PiBooks", 64., t.faint(0.6)))
            .child(
                div().mt_10().text_size(px(36.)).line_height(px(45.)).font_weight(FontWeight::SEMIBOLD).text_color(t.quiet).child("Start your library"),
            )
            .child(
                div()
                    .mt_5()
                    .max_w(px(448.))
                    .text_center()
                    .text_size(px(16.))
                    .line_height(px(26.))
                    .text_color(t.faint(0.7))
                    .child(if crate::phone() {
                        "Pick a book from your device to add it to your library."
                    } else {
                        "Drop a book anywhere on this window, or pick one from your computer."
                    }),
            )
            .child(self.empty_import_action(cx))
            .when(self.account.is_none(), |el| {
                el.child(
                    ui::link("Sign in to sync your library", t.faint(0.7))
                        .mt_6()
                        .font_weight(FontWeight::MEDIUM)
                        .on_click(cx.listener(|this, _, window, cx| this.sign_in(window, cx))),
                )
            })
    }

    /// Where a folder is, or what another kind of group is.
    fn render_group_header(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let Some(open) = &self.shelf.open else { return div().into_any_element() };
        let (by, name) = (&*open.by, &*open.name);
        if by == "group" {
            let folders: Vec<_> = ["All"].into_iter().chain(name.split('/')).map(|n| SharedString::from(n.to_owned())).collect();
            let last = folders.len() - 1;
            return div()
                .flex_none()
                .px_4()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_y_1()
                .text_size(px(16.))
                .line_height(px(24.))
                .children(folders.into_iter().enumerate().flat_map(|(i, name)| {
                    let crumb = div().id(i).max_w_full().truncate().rounded_sm().px_2().py_1().child(name.clone());
                    let crumb = if i == last { crumb } else {
                        crumb.role(gpui::Role::Button).aria_label(name).text_color(t.faint(0.85)).cursor_pointer().hover(move |s| s.bg(t.base300)).on_click(cx.listener(move |this, _, _, cx| {
                            this.up_to(Some(i));
                            cx.notify();
                        }))
                    };
                    [(i > 0).then(|| icon("MdChevronRight", ui::big(18.), t.quiet).into_any_element()), Some(crumb.into_any_element())].into_iter().flatten()
                }))
                .into_any_element();
        }
        let named = name.to_owned();
        let kind = match by {
            "series" => "Series:",
            "author" => "Author:",
            "tag" => "Tag:",
            "subject" => "Subject:",
            "status" => "Status:",
            _ => "Group:",
        };
        let name = open.label().to_owned();
        let books: Vec<_> = self.shelf.items().filter_map(|i| if let Item::Book(b) = i { Some(b.clone()) } else { None }).collect();
        let series = (by == "series").then(|| shelf::series_progress(&books));
        let next = series.as_ref().and_then(|s| {
            let book = s.next.clone()?;
            let number = book.series().and_then(|s| s.1);
            Some((book.hash.clone(), match number {
                None => "Continue".into(),
                Some(n) if s.started => format!("Continue #{n}"),
                Some(n) => format!("Start #{n}"),
            }))
        });
        div()
            .flex_none()
            .px(px(edge()))
            .py_2()
            .flex()
            .items_center()
            .gap_2()
            .child(ui::button("MdArrowBack", 20., "Back to library", &t).w(px(38.)).ml(px(-12.3)).on_click(cx.listener(|this, _, _, cx| {
                this.up_to(None);
                cx.notify();
            })))
            .map(|el| match series {
                Some(s) => el
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(div().line_clamp(2).text_ellipsis().text_size(px(16.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).child(name))
                            .child(div().text_xs().line_height(px(16.)).text_color(t.quiet).child(format!("{} of {} finished", s.finished, s.total))),
                    )
                    .children(self.offline_button(&named, cx))
                    .children(next.map(|(hash, label)| {
                        div()
                            .id("continue")
                            .role(gpui::Role::Button)
                            .aria_label(label.clone())
                            .h_11()
                            .px_4()
                            .flex()
                            .flex_none()
                            .items_center()
                            .rounded(px(8.)).capsule()
                            .bg(t.text)
                            .text_color(t.solid)
                            .text_size(px(14.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .cursor_pointer()
                            .hover(|s| s.opacity(0.9))
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| this.open_book(&hash, window, cx)))
                    })),
                None => el
                    .child(div().text_size(px(14.)).text_color(t.quiet).child(kind))
                    .child(div().min_w_0().truncate().text_size(px(16.)).font_weight(FontWeight::MEDIUM).child(name)),
            })
            .into_any_element()
    }

    pub fn columns(&self, width: f32) -> usize {
        if !self.settings.library_auto_columns {
            return self.settings.library_columns.clamp(1, 12);
        }
        match width {
            1536.0.. => 12,
            1280.0.. => 8,
            768.0.. => 6,
            640.0.. => 4,
            360.0.. => 3,
            _ => 2,
        }
    }

    /// How high the window is; how wide a tile; and how many are in a row.
    pub fn cells(&self, window: &Window) -> (f32, f32, usize) {
        let width = self.shelf_width(window);
        let columns = self.columns(width);
        (f32::from(Self::room(window).height), ((width - 16.) / columns as f32).floor(), columns)
    }

    fn shelf_width(&self, window: &Window) -> f32 {
        let all = f32::from(Self::room(window).width);
        let pinned = self.can_pin && self.settings.library_book_details_pinned && self.reader.is_none();
        if pinned { all - self.settings.library_book_details_width.min(all - crate::details::SHELF).max(crate::details::LEAST) } else { all }
    }

    pub fn render_add_tile(&self, cell: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let width = cover_in(cell);
        let menu = self.menu == Some(Menu::Import(true));
        div().map(|el| if self.slim { el.py_2() } else { el.p_4() }).child(
            div()
                .id("add")
                .role(gpui::Role::Button)
                .aria_label("Import Books")
                .relative()
                .w(px(width))
                .h(px(width * COVER))
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .bg(t.base100.opacity(0.5))
                .lined(&t)
                .hover(move |s| s.bg(t.base300.opacity(0.5)))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = Some(Menu::Import(true));
                    cx.notify();
                }))
                .child(icon("PiPlus", 40., t.faint(0.6)))
                .when(menu, |el| el.child(div().absolute().top_1_2().left_1_2().child(ui::drop_down(Anchor::TopCenter, self.import_menu(cx))))),
        )
    }

    /// Material's floating button, and the choices that come out of it.
    fn render_adding(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (t, slim) = (self.theme, self.slim);
        let m = t.material.expect("Material's colors");
        let open = self.menu == Some(Menu::Import(true));
        let (back, front) = if open { (t.primary, m.on_primary) } else { (m.strong, m.on_strong) };
        let button = div().id("import").role(gpui::Role::Button).aria_label("Import Books").occlude().h(px(56.)).min_w(px(56.)).flex().items_center().justify_center().gap_2().cursor_pointer()
            // It is as large as its name is where there is room, and round as long as it is open.
            .when(!slim && !open, |el| el.pl_4().pr(px(20.)))
            .rounded(px(if open { 28. } else { 16. })).active(|s| s.rounded(px(24.))).shadow_lg().bg(back).text_color(front).fades(&t)
            .child(icon(if open { "MdClose" } else { "PiPlus" }, 24., front)).when(!slim && !open, |el| el.text_size(px(16.)).font_weight(FontWeight::MEDIUM).child("Import"))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = (!open).then_some(Menu::Import(true));
                cx.notify();
            }));
        let lines = open.then(|| {
            let all = self.imports(cx);
            let count = all.len();
            div().flex().flex_col().items_end().gap_1().children(all.into_iter().enumerate().map(|(i, line)| {
                // Those next to it come first.
                let line = line.h(px(if slim { 56. } else { 48. })).px_6().rounded_full().bg(m.strong).shadow_md();
                ui::moves(("import", i), ui::How::Grows, crate::motion::MENU * (1. + 0.25 * (count - 1 - i) as f32), line)
            }))
        });
        let up = if self.playing.is_some() { 72. } else { 0. };
        div().absolute().right(px(edge())).bottom(px(16. + up)).flex().flex_col().items_end().gap_2().children(lines).child(button)
    }

    /// Makes something of the shelf a book or group to press: to open, to pick, or for its menu.
    /// A tile gives way a little.
    fn pressed(&self, name: SharedString, el: Stateful<Div>, item: &Item, on: On, gives: f32, cx: &mut Context<Self>) -> AnyElement {
        if on.inert {
            return el.into_any_element();
        }
        let (shelf, by) = (on.shelf.to_owned(), on.by.to_owned());
        let (all, open) = match item {
            Item::Book(b) => (vec![b.hash.clone()], None),
            Item::Group { name, books, .. } => (hashes(books), Some(name.clone())),
        };
        let (left, right, held, rests) = (all.clone(), all.clone(), all.clone(), all);
        let group = open.is_some();
        // By the time it is let go, what is known of the book is read: with many notes that takes longer than a frame.
        let soon = (!group).then(|| (self.library.clone(), left[0].clone())).map(|(library, hash)| ui::touched(move |_| {
            let (library, hash) = (library.clone(), hash.clone());
            drop(crate::integrations::apart(move || drop(readest_core::library::open_book(&library, &hash))));
        }));
        let this = cx.entity().downgrade();
        // A finger that rests on it picks it.
        let held = if on.by_hand {
            // Or picks it up, where that is how it is carried.
            ui::lifts(Duration::from_millis(350), || drop(crate::device::ask("buzz", "medium"))).into_any_element()
        } else {
            ui::held(move |e, _, cx| {
                e.phase == TouchPhase::Started && this.update(cx, |this, cx| {
                    this.pick_books(&held);
                    cx.notify();
                }).is_ok()
            })
            .into_any_element()
        };
        let el = self.carried(el.cursor_pointer(), item, on, cx)
            .child(held)
            .children(soon)
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if this.shelf.picked.is_some() || e.modifiers().secondary(cx) {
                    this.pick_books(&left);
                } else if let Some(name) = &open {
                    this.shelf.forward.clear();
                    this.enter_group(Visit { shelf: shelf.clone(), by: by.clone(), name: name.clone(), at: px(0.) });
                } else if this.can_pin && this.settings.library_book_details_pinned && e.click_count() < 2 {
                    // Beside the shelf, one press shows the book there, and a second opens it.
                    this.show_details(&left[0], cx);
                } else {
                    this.open_book(&left[0], window, cx);
                }
                cx.notify();
            }))
            // Phones have the selection's bar for that.
            .when(!readest_core::phone(), |el| el.on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.menu = Some(if group { Menu::OnGroup(right.clone(), e.position) } else { Menu::OnBook(right[0].clone(), e.position) });
                    cx.notify();
                }),
            ));
        let (this, picks) = (cx.entity().downgrade(), !on.by_hand);
        ui::presses(SharedString::from(format!("press {name}")), [1., if self.theme.eink { 1. } else { gives }], 200., EASE, el)
            .after(0.1).when(!self.theme.eink, |el| el.shelf())
            // So does a pointer, where that isn't how it is carried.
            .when(!readest_core::phone(), |el| el.held(move |_, cx| {
                let _ = this.update(cx, |this, cx| if picks {
                    this.pick_books(&rests);
                    cx.notify();
                });
            }))
            .into_any_element()
    }

    pub fn render_tile(&self, item: &Item, cell: f32, on: On, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (t, look, slim) = (self.theme, on.look, self.slim);
        let width = cover_in(cell);
        let (id, label) = match item {
            Item::Book(b) => (b.hash.clone(), b.title.clone()),
            Item::Group { name, label, .. } => (format!("group {name}"), label.clone()),
        };
        let name = SharedString::from(format!("{} {id}", on.shelf));
        let tile = div()
            .id(name.clone())
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .group("tile")
            .relative()
            .w(px(cell))
            .flex()
            .flex_col()
            .map(|el| match slim {
                true => el.py_2().pr_4(),
                false => el.p_4().rounded_md().when(crate::material::library(&t), |el| el.rounded(px(28.))).when(!on.inert, |el| el.hover(move |s| s.bg(t.base300.opacity(0.5)))),
            })
            .child(div().relative().child(match item {
                Item::Book(b) => self.cover(b, width, false, look),
                Item::Group { books, .. } => self.render_covers(books, width, look),
            }).children(match item {
                Item::Book(b) if slim && !look.only && !on.inert && self.shelf.picked.is_none() => {
                    let own = self.picture_in(b, (width, self.cover_high(b, width, look)), look).0;
                    self.cloud_badge(b, own, width - own, cx)
                }
                _ => None,
            }));
        if look.only {
            return self.pressed(name, tile.tooltip(ui::tip(label, &t)), item, on, 0.95, cx);
        }
        let two = slim && matches!(item, Item::Book(_));
        let tile = tile
            .child(div().mt_2().map(|el| if two { el.line_clamp(2).text_ellipsis() } else { el.truncate() }).text_xs().line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).child(label))
            .children(match item {
                Item::Book(b) => (!slim || self.says_progress(b, look)).then(|| self.render_status(b, look, false, cx).into_any_element()),
                Item::Group { .. } => Some(div().h(px(ui::big(15.))).into_any_element()),
            });
        self.pressed(name, tile, item, on, 0.95, cx)
    }

    /// The mark of select mode in a cover's corner.
    fn render_pick(&self, books: &[&str], round: f32) -> Option<impl IntoElement + use<>> {
        let picked = self.shelf.picked.as_ref()?;
        let on = books.iter().all(|h| picked.contains(*h));
        let (name, color) = if on { ("MdCheckCircle", self.theme.blue()) } else { ("MdCheckCircleOutline", theme::hsla(0xd1d5db)) };
        Some(
            div()
                .absolute()
                .inset_0()
                .when(on, |el| el.rounded(px(round)).bg(gpui::hsla(0., 0., 0., 0.3)))
                .child(div().absolute().bottom_1().right_1().child(icon(name, 20., color))),
        )
    }

    /// What stands for a cover, whether there is one or not.
    pub fn render_bare_cover(&self, book: &Book, width: f32) -> AnyElement {
        div().w(px(width)).h(px(width * COVER)).rounded(px(4.)).overflow_hidden().child(fallback(book, width, None, &self.theme).draw()).into_any_element()
    }

    /// A cover off the shelves, with a spine if the first of them has those; and one that never has.
    pub fn render_cover(&self, book: &Book, width: f32) -> AnyElement {
        self.cover(book, width, true, Look { fit: false, ..self.shelf.look })
    }

    pub fn render_flat_cover(&self, book: &Book, width: f32) -> AnyElement {
        self.cover(book, width, true, Look { fit: false, spine: false, ..self.shelf.look })
    }

    /// Its picture, or what stands for it.
    pub fn face(&self, book: &Book, (width, high): (f32, f32), round: f32, look: Look) -> AnyElement {
        let instead = Fallback { round, ..fallback(book, width, (look.hide || look.plain).then_some(self.theme), &self.theme) };
        if look.hide { return instead.draw() }
        let Some(path) = self.shelf.covers.get(&book.hash) else { return instead.draw() };
        crate::covers::picture(&path, width, high).size_full().rounded(px(round)).object_fit(ObjectFit::Cover).with_fallback(move || instead.clone().draw()).into_any_element()
    }

    /// How high a book's picture is for its width, if it shows one.
    // ponytail: the pictures' sizes are read as they are first needed, about 20 µs each; on a thread of its own for libraries of many thousands
    fn shape(&self, book: &Book, look: Look) -> Option<f32> {
        if look.hide { return None }
        let path = self.shelf.covers.get(&book.hash)?;
        Some(*self.shelf.shapes.borrow_mut().entry(path.clone()).or_insert_with(move || {
            image::image_dimensions(path).ok().filter(|s| s.0 > 0 && s.1 > 0).map_or(COVER, |(w, h)| h as f32 / w as f32)
        }))
    }

    /// How high a cover is: as high as all of them, or as its picture has it.
    pub fn cover_high(&self, book: &Book, width: f32, look: Look) -> f32 {
        width * look.own.then(|| self.shape(book, look)).flatten().unwrap_or(COVER)
    }

    /// How large its picture is in a place for it: all of that, or as much as it takes to be seen whole.
    fn picture_in(&self, book: &Book, (wide, high): (f32, f32), look: Look) -> (f32, f32) {
        // Its file is only read where that counts.
        match (look.fit && !look.own).then(|| self.shape(book, look)).flatten() {
            Some(shape) if wide * shape > high => (high / shape, high),
            Some(shape) => (wide, wide * shape),
            None => (wide, high),
        }
    }

    pub fn cover(&self, book: &Book, width: f32, small: bool, look: Look) -> AnyElement {
        self.cover_at(book, (width, self.cover_high(book, width, look)), small, look)
    }

    fn cover_at(&self, book: &Book, place: (f32, f32), small: bool, look: Look) -> AnyElement {
        let t = self.theme;
        let series = book.series().and_then(|s| s.1).filter(|_| look.number && !small);
        let width = place.0;
        let round = match crate::material::library(&t) { true if width >= 40. => if look.inside || width < 80. { 8. } else { 12. }, _ if width < 40. || look.inside => 2., _ => 4. };
        let radius = px(round);
        let moving = self.transfers.iter().find(|t| t.hash == book.hash && t.done < 1. && t.failed.is_none() && !look.inside).map(|t| t.done);
        let has_one = !look.hide && self.shelf.covers.get(&book.hash).is_some();
        let picture = self.picture_in(book, place, look);
        // On a grid all that belongs to a cover is on its picture; elsewhere that has a place of the same size as the others'.
        let (whole, loose) = (look.fit && has_one, look.row || look.inside);
        let own = if loose { place } else { picture };
        let face = self.face(book, picture, round, look);
        let face = if look.inside || small { face } else { self.shelf.marks_face(&book.hash, face) };
        let cover = div()
            .relative()
            .flex_none()
            .w(px(own.0))
            .h(px(own.1))
            .rounded(radius)
            .overflow_hidden()
            .when(width > 40. && !whole && !look.inside, |el| el.raised(&t, Styled::shadow_md))
            .child(if own == picture { face } else {
                let at = div().absolute().left_0().map(|el| if look.row { el.top(px((own.1 - picture.1) / 2.)) } else { el.bottom_0() });
                at.w(px(picture.0)).h(px(picture.1)).rounded(radius).raised(&t, Styled::shadow_md).child(face).into_any_element()
            })
            .when(look.spine && has_one, |el| el.child(spine(round)))
            .when(!small && self.has_reflow(book), |el| {
                let label = "Reflow saved on this device";
                el.child(div().id("saved-reflow").aria_label(label).tooltip(ui::tip(label, &t))
                    .absolute().bottom_1().left_1().p_1().rounded_full().lined(&t).bg(t.base100)
                    .child(icon("RiFontSize", 12., t.text)))
            })
            .children(series.map(|n| {
                let tag = div().absolute().top_1().right_1().px_1().rounded(px(2.)).lined(&t).bg(if t.eink { t.base100 } else { t.base100.opacity(0.9) });
                tag.text_size(px(10.)).line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).child(format!("#{n}"))
            }))
            .children(moving.map(|done| {
                let shade = div().absolute().inset_0().flex().items_center().justify_center().font_weight(FontWeight::SEMIBOLD);
                let says = format!("{:.0}%", done * 100.);
                // With Animations Redux the shade comes and goes, and a ring fills up around it.
                if motion::redux().is_some() && !t.eink {
                    let across = (width * 0.5).clamp(28., 56.);
                    let ring = div().absolute().inset_0().child(ui::rings(SharedString::from(format!("ring {}", book.hash)), done, 3., gpui::white(), &t));
                    let ring = div().relative().size(px(across)).flex().items_center().justify_center().text_size(px(across * 0.23)).child(ring).when(across >= 40., |el| el.child(says));
                    let shade = shade.bg(gpui::hsla(0., 0., 0., 0.5)).text_color(gpui::white()).child(ring);
                    return ui::moves(SharedString::from(format!("moving {}", book.hash)), ui::How::Fades, motion::DIALOG, shade);
                }
                let done = says;
                match t.eink {
                    true => shade.child(div().px_2().py_1().rounded(px(2.)).lined(&t).bg(t.base100).child(done)),
                    false => shade.bg(gpui::hsla(0., 0., 0., 0.4)).text_color(gpui::white()).child(done),
                }.into_any_element()
            }))
            .children(self.render_pick(&[&book.hash], round).filter(|_| !small && width > 40.));
        if own == place {
            return cover.into_any_element();
        }
        div().relative().flex_none().w(px(place.0)).h(px(place.1)).child(cover.absolute().left_0().bottom_0()).into_any_element()
    }

    /// A group's first four covers.
    fn render_covers(&self, books: &[Arc<Book>], width: f32, look: Look) -> AnyElement {
        let t = self.theme;
        let small = ((width - 16. - 4. - if t.eink { 2. } else { 0. }) / 2.).floor();
        let all: Vec<&str> = books.iter().map(|b| &*b.hash).collect();
        div()
            .relative()
            .w(px(width))
            .h(px(width * COVER))
            .rounded(px(4.))
            .overflow_hidden()
            .bg(t.base100)
            .when_some(t.material.filter(|_| crate::material::library(&t)), |el, m| el.rounded(px(16.)).bg(m.card))
            .raised(&t, Styled::shadow_md)
            // Each in its place: in a row that wraps, a pixel lost to rounding would have two of them under each other.
            .children(books.iter().take(4).enumerate().map(|(i, b)| {
                let high = (width * COVER - 20.) / 2.;
                let at = div().absolute().left(px(8. + (small + 4.) * (i % 2) as f32)).top(px(8. + (high + 4.) * (i / 2) as f32));
                at.child(self.cover_at(b, (small, high), true, Look { inside: true, own: false, ..look }))
            }))
            .children(self.render_pick(&all, if crate::material::library(&t) { 16. } else { 4. }))
            .into_any_element()
    }

    /// The rows of the shelf, which stay the same while it is scrolled.
    pub fn shelf_rows(&self, (cell, columns): (f32, usize), window: &Window) -> Rc<Vec<Row>> {
        let of = (columns, cell.to_bits(), ui::wide().to_bits(), self.steps(), crate::material::library(&self.theme));
        if let Some((sections, by, rows)) = &*self.shelf.rows.borrow() && Arc::ptr_eq(sections, &self.shelf.sections) && *by == of {
            return rows.clone();
        }
        let rows = Rc::new(readest_core::timed!(self.rows(&self.shelf.sections, (cell, columns), !crate::material::library(&self.theme), window), "makes the shelf's rows"));
        *self.shelf.rows.borrow_mut() = Some((self.shelf.sections.clone(), of, rows.clone()));
        rows
    }

    /// How many lines a title takes, but no more than `most`.
    pub fn lines_of(&self, title: &str, letters: f32, width: f32, most: usize, window: &Window) -> usize {
        self.lines_by_letters(title, letters, width, window).unwrap_or_else(|| self.lines_shaped(title, letters, width, window)).min(most)
    }

    /// As how wide its letters are has it, if that leaves no doubt: shaping takes a while for thousands of titles, and
    /// kerning changes the width by no more than a hundredth or two.
    pub fn lines_by_letters(&self, title: &str, letters: f32, width: f32, window: &Window) -> Option<usize> {
        // Words are cut at their spaces here, so one with a dash or a slash may be cut elsewhere.
        let plain = |b: u8| b.is_ascii_alphanumeric() || b" .,:;'!?()".contains(&b);
        if !title.bytes().all(plain) {
            return None;
        }
        let each = self.shelf.letters.get_or_init(|| {
            let font = window.text_system().resolve_font(&title_font());
            std::array::from_fn(|c| window.text_system().advance(font, px(100.), c as u8 as char).map_or(0., |a| f32::from(a.width) / 100.))
        });
        // How many there are if every letter were a bit wider than that, or narrower.
        let lines = |by: f32| {
            let wide = |word: &str| word.bytes().map(|b| each[b as usize]).sum::<f32>() * letters * by;
            let (mut lines, mut at) = (1, 0f32);
            for word in title.trim_end().split(' ').map(wide) {
                if word > width {
                    return None;
                }
                if at > 0. && at + word > width {
                    (lines, at) = (lines + 1, 0.);
                }
                at += word + each[b' ' as usize] * letters * by;
            }
            Some(lines)
        };
        lines(1.03).filter(|many| lines(0.97) == Some(*many))
    }

    pub fn lines_shaped(&self, title: &str, letters: f32, width: f32, window: &Window) -> usize {
        let key = (title.to_owned(), letters as u32, width as u32);
        if let Some(known) = self.shelf.lines.borrow().get(&key) {
            return *known;
        }
        let title = SharedString::from(title.replace(['\n', '\r'], " "));
        let run = gpui::TextRun { len: title.len(), font: title_font(), color: self.theme.text, background_color: None, underline: None, strikethrough: None };
        let lines = window.text_system().shape_text(title, px(letters), &[run], Some(px(width)), None).map_or(1, |l| l.iter().map(|l| l.wrap_boundaries().len() + 1).sum());
        self.shelf.lines.borrow_mut().insert(key, lines);
        lines
    }

    /// Whether there is anything to say of how far a book is read.
    pub fn says_progress(&self, book: &Book, look: Look) -> bool {
        look.pages && shelf::pages(book).is_some() || match book.reading_status.as_deref() {
            Some("finished" | "abandoned") => true,
            Some("unread") => false,
            _ => percent(book).is_some(),
        }
    }

    /// Where the file of a book isn't, and what brings it there.
    fn cloud(book: &Book) -> Option<(&'static str, &'static str)> {
        match (book.uploaded_at.is_some(), book.downloaded_at.is_some()) {
            (_, false) if books::is_theirs(book) => Some(("LiaCloudDownloadAltSolid", "Download Book")),
            _ if book.has_no_file() => None,
            (false, true) => Some(("LiaCloudUploadAltSolid", "Upload Book")),
            (true, false) => Some(("LiaCloudDownloadAltSolid", "Download Book")),
            _ => None,
        }
    }

    /// On a phone that is in the cover's corner, with room around it for a finger.
    fn cloud_badge(&self, book: &Arc<Book>, cover: f32, beside: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let (name, label) = Self::cloud(book).filter(|_| !self.transfers.iter().any(|x| x.hash == book.hash && x.done < 1. && x.failed.is_none()))?;
        let moved = book.clone();
        let badge = div().size_5().flex().items_center().justify_center().rounded_full().map(|el| if t.eink { el.lined(&t).bg(t.base100) } else { el.shadow_sm().bg(t.base100.opacity(0.9)) }).child(icon(name, 14., t.text));
        Some(
            div().id(label).role(gpui::Role::Button).aria_label(label).absolute().bottom_0().right(px(beside)).h_11().w(px((cover / 2.).min(44.))).p_1().flex().items_end().justify_end().child(badge)
                .on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.transfer(&moved, window, cx);
                }))
                .into_any_element(),
        )
    }

    /// What is under a title: how far it is read, and its buttons.
    fn render_status(&self, book: &Arc<Book>, look: Look, line: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let badge = |text: &'static str, light: [u32; 3], dark: [u32; 3]| {
            let [back, line, front] = if t.eink { [t.base100, t.text, t.text] } else { if t.dark { dark } else { light }.map(theme::hsla) };
            div().h(px(14.)).px(px(3.)).flex().items_center().rounded(px(1.)).border_1().border_color(line).bg(back).text_color(front).text_size(px(8.)).font_weight(FontWeight::BOLD).child(text).into_any_element()
        };
        let read = match book.reading_status.as_deref() {
            Some("finished") => Some(badge("FINISHED", [0xd1fae5, 0xa7f3d0, 0x047857], [0x064e3b, 0x065f46, 0x6ee7b7])),
            Some("abandoned") => Some(badge("ON HOLD", [0xf1f5f9, 0xe2e8f0, 0x334155], [0x1e293b, 0x334155, 0xcbd5e1])),
            Some("unread") => None,
            _ => percent(book).map(|p| match shelf::time_left(book, self.shelf.pace.get(&book.hash).copied()).filter(|_| self.shelf.timed) {
                Some(time) => format!("{p} · {}", shelf::left(time)),
                None => p,
            }).map(|p| div().text_xs().line_height(px(15.)).text_color(t.tint(t.quiet, 0.7)).child(p).into_any_element()),
        };
        let pages = shelf::pages(book).filter(|_| look.pages).map(|n| {
            let label = if n == 1. { "1 page".into() } else { format!("{n:.0} pages") };
            div().truncate().text_xs().line_height(px(15.)).text_color(t.tint(t.quiet, 0.7)).child(label)
        });
        // On a phone the grid has that in the cover's corner.
        let bare = self.slim && !line;
        let cloud = Self::cloud(book).filter(|_| !bare);
        let small = |name: &'static str, label: &'static str| {
            div().id(label).role(gpui::Role::Button).aria_label(label).tooltip(ui::tip(label, &t)).cursor_pointer().hover(|s| s.opacity(0.6)).child(icon(name, ui::big(15.), t.text))
        };
        let (hash, moved) = (book.hash.clone(), book.clone());
        div()
            .h(px(ui::big(15.)))
            .flex()
            .items_center()
            .child(div().flex_1().min_w_0().flex().items_center().gap_2().children(read).children(pages).when(line, |el| {
                // The tags have what room is left.
                let tags = book.tags.iter().flatten().filter(|t| !t.trim().is_empty()).map(|tag| {
                    div().h(px(14.)).flex_none().flex().items_center().px_1().rounded(px(2.)).border_1().border_color(if t.eink { t.text } else { t.faint(0.15) }).text_color(t.tint(t.quiet, 0.7)).text_size(px(10.)).line_height(px(10.)).child(tag.trim().to_owned())
                });
                el.child(div().flex_1().min_w_0().mr_2().flex().items_center().gap(px(6.)).overflow_hidden().children(tags))
            }))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .when(!bare, |el| el.child(
                        small("LiaInfoCircleSolid", "Show Book Details").when(!self.slim, |el| el.invisible()).group_hover("tile", |s| s.visible()).on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.show_details(&hash, cx);
                                cx.notify();
                            },
                        )),
                    ))
                    .when(book.is_audiobook(), |el| el.child(div().id("Audiobook").tooltip(ui::tip("Audiobook", &t)).ml_1().child(icon("LiaHeadphonesSolid", ui::big(15.), t.text))))
                    .children(cloud.map(|(name, label)| {
                        small(name, label).ml(px(44. - ui::big(15.))).on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.transfer(&moved, window, cx);
                        }))
                    })),
            )
    }

    pub fn render_line(&self, item: &Item, on: On, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (t, look) = (self.theme, on.look);
        let (id, inside) = match item {
            Item::Book(b) => {
                let about = b.meta("description").and_then(|d| d.as_str()).map(crate::dialogs::plain).unwrap_or_default();
                let series = b.series().map(|(name, n)| n.map_or(name.clone(), |n| format!("{name} #{n}")));
                let words = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_color(t.quiet)
                    .child(div().when(!self.slim, |el| el.truncate()).text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(crate::ui::said(b.title.clone())))
                    .child(div().truncate().child(crate::ui::said(b.author.clone())))
                    .children(series.map(|s| div().truncate().child(s)))
                    .child(div().flex_1().min_h_0().child(div().truncate().child(SharedString::from(about.lines().next().unwrap_or_default().to_owned()))))
                    .child(self.render_status(b, look, true, cx));
                (b.hash.clone(), div().flex().gap_4().child(self.cover(b, 80., false, Look { row: true, ..look })).child(words))
            }
            Item::Group { name, label, books } => {
                let covers = books.iter().take(12).map(|b| self.cover(b, 77., true, Look { inside: true, ..look }));
                let all: Vec<&str> = books.iter().map(|b| &*b.hash).collect();
                let row = div()
                    .relative()
                    .h(px(80. * COVER))
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(div().flex().gap_2().overflow_hidden().children(covers))
                    .child(div().flex_none().max_w(px(160.)).truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t.faint(0.75)).child(label.clone()))
                    .children(self.render_pick(&all, 4.));
                (format!("group {name}"), row)
            }
        };
        let name = SharedString::from(format!("{} {id}", on.shelf));
        if let Some(m) = t.material.filter(|_| crate::material::library(&t)) {
            // Each is a card of its own, and rounder under the pointer.
            let line = div().id(name.clone()).group("tile").relative().mx(px(edge() - 8.)).mb(px(2.)).p_2().rounded(px(4.))
                .when(on.ends[0], |el| el.rounded_t(px(20.))).when(on.ends[1], |el| el.rounded_b(px(20.))).bg(m.card)
                .when(!on.inert, |el| el.hover(|s| s.rounded(px(12.))).active(|s| s.rounded(px(20.)))).fades(&t).child(inside);
            return self.pressed(name, line, item, on, 1., cx);
        }
        let line = div()
            .id(name.clone())
            .group("tile")
            .relative()
            .w_full()
            .px(px(edge()))
            .when(!on.inert && !self.slim, |el| el.hover(move |s| s.bg(t.base300.opacity(0.5))))
            .child(div().py_2().border_b_1().border_color(t.base300).child(inside));
        self.pressed(name, line, item, on, 1., cx)
    }

    fn book_menu(&self, hash: &str, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let t = self.theme;
        let book = Arc::new(lock(&self.library).book(hash)?.clone());
        let folder = lock(&self.library).book_dir(hash);
        let one = vec![book.hash.clone()];
        let picked = self.shelf.picked.as_ref().is_some_and(|p| p.contains(hash));
        let status = |label: &'static str, status: Option<&'static str>, cx: &mut Context<Self>| {
            let one = one.clone();
            self.pick(label, "", cx, move |this, _, _| this.set_status(&one, status)).py(px(6.))
        };
        let now = book.reading_status.as_deref();
        let line = |label: &'static str, cx: &mut Context<Self>, does: Box<dyn Fn(&mut Self, &str, &mut Window, &mut Context<Self>)>| {
            let hash = book.hash.clone();
            self.pick(label, "", cx, move |this, window, cx| does(this, &hash, window, cx)).py(px(6.))
        };
        let (moved, asked) = (book.clone(), book.clone());
        let reveal = if cfg!(windows) { "Show in File Explorer" } else if cfg!(target_os = "macos") { "Reveal in Finder" } else { "Show in File Manager" };
        Some(
            ui::menu(&t)
                .min_w(px(200.))
                .child(line(if picked { "Deselect Book" } else { "Select Book" }, cx, Box::new(|this, hash, _, _| this.pick_books(&[hash.into()]))))
                .child(line("Group Books", cx, Box::new(|this, hash, window, cx| this.group_books(vec![hash.into()], window, cx))))
                .child(rule(&t))
                .when(now != Some("finished"), |el| el.child(status("Mark as Finished", Some("finished"), cx)))
                .when(now != Some("unread"), |el| el.child(status("Mark as Unread", Some("unread"), cx)))
                .when(now != Some("abandoned"), |el| el.child(status("Mark as On hold", Some("abandoned"), cx)))
                .when(now.is_some(), |el| el.child(status("Clear Status", None, cx)))
                .child(rule(&t))
                .child(line("Show Book Details", cx, Box::new(|this, hash, _, cx| this.show_details(hash, cx))))
                .child(self.pick(reveal, "", cx, move |_, _, cx| cx.reveal_path(&folder)).py(px(6.)))
                .child(self.pick("Search on Goodreads", "", cx, move |_, _, cx| cx.open_url(&crate::dialogs::goodreads(&asked))).py(px(6.)))
                .when(!book.has_no_file() && (book.uploaded_at.is_none() || book.downloaded_at.is_none()), |el| {
                    let label = if book.downloaded_at.is_some() { "Upload Book" } else { "Download Book" };
                    el.child(self.pick(label, "", cx, move |this, window, cx| this.transfer(&moved, window, cx)).py(px(6.)))
                })
                .when(book.is_streamed() && readest_core::abs::media(&book) != "podcast" || books::is_theirs(&book), |el| {
                    let (book, label) = (book.clone(), if book.downloaded_at.is_some() { "Remove Download" } else { "Download Book" });
                    el.child(self.pick(label, "", cx, move |this, window, cx| match book.downloaded_at {
                        Some(_) => {
                            if let Err(e) = lock(&this.library).delete_file(&book.hash) { eprintln!("{e}") }
                            this.shelf.changed(&this.library);
                        }
                        None => this.keep_streamed((*book).clone(), window, cx),
                    }).py(px(6.)))
                })
                .when(self.settings.localsend_enabled && (book.downloaded_at.is_some() || book.file_path.is_some()), |el| {
                    el.child(line("Send to Nearby Device", cx, Box::new(|this, hash, _, cx| this.drop_books(vec![hash.into()], cx))))
                })
                .child(rule(&t))
                .child(line("Delete", cx, Box::new(|this, hash, _, _| this.dialog = Some(Dialog::Delete(vec![hash.into()], crate::dialogs::Way::All))))),
        )
    }

    fn group_menu(&self, books: Vec<String>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (pick, group) = (books.clone(), books.clone());
        ui::menu(&self.theme)
            .min_w(px(200.))
            .child(self.pick("Select Group", "", cx, move |this, _, _| this.pick_books(&pick)).py(px(6.)))
            .child(self.pick("Group Books", "", cx, move |this, window, cx| this.group_books(group.clone(), window, cx)).py(px(6.)))
            .child(self.pick("Delete", "", cx, move |this, _, _| this.dialog = Some(Dialog::Delete(books.clone(), crate::dialogs::Way::All))).py(px(6.)))
    }

    /// What can be done with the books picked.
    fn render_pick_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let picked = self.shelf.picked();
        let (any, one) = (!picked.is_empty(), picked.len() == 1);
        let away = {
            let library = lock(&self.library);
            picked.iter().filter_map(|h| library.book(h)).any(|b| b.uploaded_at.is_some() && b.downloaded_at.is_none())
        };
        // In a narrow window they are in rows of four.
        let few = ui::wide() <= 500.;
        let act = |name: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>, does: fn(&mut Self, Vec<String>, &mut Window, &mut Context<Self>)| {
            let color = if label == "Delete" { theme::hsla(0xef4444) } else { t.material.map_or(t.text, |m| m.on_strong) };
            let el = div().id(label).role(gpui::Role::Button).aria_label(label).when(few, |el| el.whitespace_nowrap()).flex().flex_col().items_center().gap_1().text_color(color).child(icon(name, 20., color)).child(label);
            if !on {
                return el.opacity(0.5);
            }
            el.cursor_pointer().hover(|s| s.opacity(0.7)).on_click(cx.listener(move |this, _, window, cx| {
                let picked = this.shelf.picked();
                does(this, picked, window, cx);
                cx.notify();
            }))
        };
        div().absolute().bottom_4().left_0().right_0().flex().justify_center().child(ui::moves(
            "library selection", ui::How::Rises(1.), motion::MENU, div()
                .occlude()
                .flex()
                .items_center()
                .gap_x_6()
                .gap_y_3()
                .when(few, |el| el.w(px(320.)).grid().grid_cols(4))
                .p_4()
                .rounded_lg().curved(20.)
                .bg(t.base300)
                .text_xs()
                .line_height(px(16.))
                .raised(&t, Styled::shadow_lg)
                .when_some(t.material, |el, m| el.rounded(px(28.)).px_6().bg(m.strong))
                .glassy(Kind::Bar, &t)
                .child(act("MdOpenInNew", "Open", one, cx, |this, picked, window, cx| {
                    this.pick_mode(false);
                    this.open_book(&picked[0], window, cx);
                }))
                .child(act("LuFolderPlus", "Group", any, cx, |this, picked, window, cx| this.group_books(picked, window, cx)))
                .child(act("MdLabelOutline", "Tag", any, cx, |this, picked, _, cx| this.tag_books(picked, cx)))
                .child(act("MdCheckCircleOutline", "Status", any, cx, |this, picked, _, _| this.dialog = Some(Dialog::Status(picked))))
                .child(act("MdInfoOutline", "Details", one, cx, |this, picked, _, cx| this.show_details(&picked[0], cx)))
                .child(act("MdOutlineCloudDownload", "Download", away, cx, |this, picked, window, cx| {
                    if this.account.is_none() {
                        return this.sign_in(window, cx);
                    }
                    picked.into_iter().for_each(|h| this.sync.ask(Do::Download(h)));
                    this.pick_mode(false);
                }))
                .when(!self.can_be_read_aloud(&picked).is_empty(), |el| {
                    el.child(act("TbMusicDown", "Audio", true, cx, |this, picked, window, cx| this.audio_books(picked, window, cx)))
                })
                .when(crate::phone(), |el| el.child(act("IoShareSocialOutline", "Send", one, cx, |this, picked, _, cx| this.send_book(&picked[0], cx))))
                .when(self.settings.localsend_enabled, |el| el.child(act("MdWifiTethering", "Nearby", any, cx, |this, picked, _, cx| this.drop_books(picked, cx))))
                .child(act("MdDelete", "Delete", any, cx, |this, picked, _, _| this.dialog = Some(Dialog::Delete(picked, crate::dialogs::Way::All))))
                .child(act("MdOutlineCancel", "Cancel", true, cx, |this, _, _, _| this.pick_mode(false))),
        ))
    }
}

/// The cover of a book that has none: its title and author, on a color of its own or on a plain panel.
#[derive(Clone)]
struct Fallback {
    title: SharedString,
    author: SharedString,
    format: SharedString,
    back: gpui::Hsla,
    front: gpui::Hsla,
    width: f32,
    round: f32,
    plain: Option<Theme>,
}

fn fallback(book: &Book, width: f32, plain: Option<Theme>, t: &Theme) -> Fallback {
    let text = |s: &str| SharedString::from(s.to_owned());
    let (back, front) = if t.eink { (t.base100, t.text) } else { (theme::cover(&book.hash), theme::hsla(0xfff8e7)) };
    Fallback { title: text(&book.title), author: text(&book.author), format: text(&book.format), back, front, width, round: if width < 40. { 2. } else { 4. }, plain }
}

impl Fallback {
    fn draw(self) -> AnyElement {
        let (front, w) = (self.front, self.width);
        let large = w > 110.;
        let base = div().relative().size_full().rounded(px(self.round)).overflow_hidden().font_family("Bitter Cover").text_center().flex().flex_col();
        if let Some(t) = self.plain {
            let words = |size: f32| div().w_full().text_size(px(size)).line_height(px(size * 1.5));
            return base
                .bg(t.base100)
                .text_color(t.quiet)
                .p(px(w * 0.05))
                .child(div().h(gpui::relative(0.5)).flex().items_center().child(words(if large { 18. } else { 10. }).line_clamp(3).child(ui::said(self.title))))
                .child(div().h(gpui::relative(1. / 6.)))
                .child(div().h(gpui::relative(1. / 3.)).flex().items_center().child(words(if large { 16. } else { 8. }).truncate().text_color(t.tint(t.quiet, 0.5)).child(self.author)))
                .into_any_element();
        }
        base.bg(self.back)
            .text_color(front)
            .items_center()
            .p(px(w * 0.1))
            .pl(px(w * 0.14))
            .child(div().absolute().top_0().bottom_0().left(px(w * 0.04)).w(px(1.)).bg(front.opacity(0.35)))
            .when(large, |el| el.child(div().flex_none().font_family("Inter").text_size(px(10.)).line_height(px(10.)).child(self.format)))
            .when(w >= 40., |el| {
                let size = if large { 18. } else { 12. };
                el.child(
                    div().flex_1().min_h_0().w_full().flex().items_center().justify_center().child(
                        div().w_full().text_size(px(size)).line_height(px(size * 1.25)).line_clamp(3).child(ui::said(self.title)),
                    ),
                )
            })
            .when(large && !self.author.is_empty(), |el| {
                el.child(div().flex_none().w_6().h(px(1.)).mb_2().bg(front.opacity(0.55)))
                    .child(div().flex_none().w_full().text_size(px(12.)).line_height(px(16.5)).line_clamp(2).child(self.author))
            })
            .into_any_element()
    }
}

#[cfg(target_os = "ios")]
unsafe extern "C" {
    fn readest_begin_controls();
    fn readest_place_import(title: *const std::ffi::c_char, x: f32, y: f32, width: f32, height: f32);
}

#[cfg(target_os = "ios")]
pub fn begin_native_controls() {
    // A native child sits above the whole Metal surface, even during a screen transition.
    unsafe { readest_begin_controls() }
}

#[cfg(target_os = "ios")]
impl Readest {
    fn use_native_buttons(&self) -> bool {
        let m = crate::mods::mods();
        m.liquid_glass && m.true_liquid_glass && m.glass_buttons && m.glass_library && !m.material && !self.theme.eink
            && !self.shelf.flights.borrow().rests && self.menu.is_none() && self.dialog.is_none()
            && self.toast.is_none() && self.adding == 0 && self.cover.is_none() && self.going.is_none()
            && self.reader.is_none() && self.lock.is_none() && crate::glass::native_available()
    }
}

#[cfg(target_os = "ios")]
fn native_import() -> impl IntoElement + Styled {
    let title = std::ffi::CString::new(crate::words::label("Import Books")).unwrap_or_default();
    let scale = crate::mods::size();
    // GPUI's interface zoom changes layout units. UIKit still measures in points.
    gpui::canvas(|_, _, _| (), move |bounds, _, _, _| unsafe {
        readest_place_import(title.as_ptr(), f32::from(bounds.origin.x) * scale, f32::from(bounds.origin.y) * scale,
            f32::from(bounds.size.width) * scale, f32::from(bounds.size.height) * scale);
    })
}
