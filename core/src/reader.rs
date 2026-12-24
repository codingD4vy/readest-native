//! An open book, on a thread of its own: a UI sends `Ask`s, and gets `Tell`s back. Laying out,
//! painting and saving all happen here, never in the UI. When idle, it lays out and paints the
//! pages around the one shown, so that turning to them only swaps a picture.

use crate::{
    Result,
    cfi::{self, Place},
    epub::{Book, TocItem},
    library::{self, Highlight, Notes},
    section::{Image, Link, PageStyle, Rect, Section},
};
use blitz_dom::FontContext;
use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex, mpsc},
    thread,
};

pub enum Ask {
    Style(PageStyle),
    /// Pages on (1) or back (-1).
    Turn(isize),
    /// A contents entry.
    Contents(usize),
    Cfi(String),
    /// 0 to 1 through the book.
    Fraction(f64),
    /// Back from a link, contents entry or jump.
    Back,
    Select { from: (f32, f32), to: (f32, f32) },
    SelectWord(f32, f32),
    Deselect,
    Tap(f32, f32),
    /// Highlights the selection.
    Highlight(String),
    Recolor(usize, String),
    Remove(usize),
}

pub enum Tell<P> {
    Opened { title: String, contents: Vec<TocItem> },
    Page(Page<P>),
    Selection(Option<Selection>),
    /// A tap on the highlight `Page::highlights` has with this index.
    Highlight(usize),
    /// A tap on nothing in particular, at this x.
    Blank(f32),
    Web(String),
    Failed(String),
}

#[derive(Clone)]
pub struct Page<P> {
    pub image: P,
    /// Highlights and the selection go over the picture, not under it.
    pub opaque: bool,
    /// In its chapter, from 0.
    pub page: usize,
    pub pages: usize,
    /// 0 to 1 through the book.
    pub progress: f64,
    /// The contents entry this page is under.
    pub contents: Option<usize>,
    pub highlights: Vec<Shown>,
    pub can_go_back: bool,
}

/// A highlight on the page shown.
#[derive(Clone)]
pub struct Shown {
    pub index: usize,
    pub color: String,
    pub text: String,
    pub rects: Vec<Rect>,
}

#[derive(Clone)]
pub struct Selection {
    pub text: String,
    pub rects: Vec<Rect>,
}

/// Opens the book in `dir` (Library::book_dir). `picture` turns pixels into what the UI draws,
/// and `tell` hands it news; both run on the book's thread, which ends when the sender is dropped.
pub fn open<P: Clone + 'static>(
    dir: PathBuf,
    style: PageStyle,
    picture: impl Fn(Image) -> P + Send + 'static,
    tell: impl Fn(Tell<P>) + Send + 'static,
) -> mpsc::Sender<Ask> {
    let (sender, asks) = mpsc::channel();
    thread::Builder::new()
        .name("book".into())
        // Layout recurses through a page's elements; some books nest them deep.
        .stack_size(32 << 20)
        .spawn(move || match Reader::new(dir, style, &picture, &tell) {
            Ok(mut reader) => reader.run(asks),
            Err(e) => tell(Tell::Failed(e)),
        })
        .expect("a thread for the book");
    sender
}

/// The system's fonts take tens of ms to list, so once for all books. Ask for them as the app
/// starts, on some thread, and the first book opens faster.
pub fn fonts() -> FontContext {
    static FONTS: LazyLock<Mutex<FontContext>> = LazyLock::new(Mutex::default);
    FONTS.lock().unwrap().clone()
}

struct Reader<'a, P> {
    book: Arc<Book>,
    notes_path: PathBuf,
    notes: Notes,
    unsaved: bool,
    fonts: FontContext,
    style: PageStyle,
    sections: HashMap<usize, Section>,
    pictures: HashMap<(usize, usize), (P, bool)>,
    at: (usize, usize),
    history: Vec<String>,
    selected: Option<(Place, Place)>,
    picture: &'a dyn Fn(Image) -> P,
    tell: &'a dyn Fn(Tell<P>),
}

impl<'a, P: Clone> Reader<'a, P> {
    fn new(dir: PathBuf, style: PageStyle, picture: &'a dyn Fn(Image) -> P, tell: &'a dyn Fn(Tell<P>)) -> Result<Self> {
        let book = Arc::new(Book::open(&dir.join("book.epub"))?);
        tell(Tell::Opened { title: book.title.clone(), contents: book.toc.clone() });
        let notes_path = dir.join("notes.json");
        let notes: Notes = library::load(&notes_path)?.unwrap_or_default();
        let mut reader = Self {
            book, notes_path, notes, unsaved: false, fonts: fonts(), style,
            sections: HashMap::new(), pictures: HashMap::new(), at: (0, 0), history: Vec::new(), selected: None, picture, tell,
        };
        if let Some(cfi) = reader.notes.location.clone() {
            reader.go_to_cfi(&cfi)?;
        }
        reader.show()?;
        Ok(reader)
    }

    fn run(&mut self, asks: mpsc::Receiver<Ask>) {
        let mut queue = VecDeque::new();
        loop {
            queue.extend(asks.try_iter());
            let Some(ask) = queue.pop_front() else {
                // Nothing to do: save, then paint ahead one page at a time, then wait.
                if !self.save() && !self.paint_ahead() {
                    match asks.recv() {
                        Ok(ask) => queue.push_back(ask),
                        Err(_) => break,
                    }
                }
                continue;
            };
            // Only the last of a run of window sizes, or of a drag's positions, matters.
            let superseded = match queue.front() {
                Some(next) => matches!(
                    (&ask, next),
                    (Ask::Style(_), Ask::Style(_)) | (Ask::Select { .. }, Ask::Select { .. })
                ),
                None => false,
            };
            if !superseded && let Err(e) = self.answer(ask) {
                (self.tell)(Tell::Failed(e));
            }
        }
        self.save();
    }

    fn answer(&mut self, ask: Ask) -> Result<()> {
        match ask {
            Ask::Style(style) if style != self.style => {
                self.style = style;
                self.sections.clear();
                self.pictures.clear();
                self.selected = None;
                // From where the reader last went, not from this page: sizes tried on the way don't add up.
                match self.notes.location.clone() {
                    Some(cfi) => self.go_to_cfi(&cfi)?,
                    None => self.at.1 = self.at.1.min(self.section(self.at.0)?.pages() - 1),
                }
                self.show()
            }
            Ask::Style(_) => Ok(()),
            Ask::Turn(by) => {
                if let Some(to) = self.turned(self.at, by)? {
                    self.at = to;
                    self.moved()?;
                }
                Ok(())
            }
            Ask::Contents(i) => {
                let Some(item) = self.book.toc.get(i).cloned() else { return Ok(()) };
                self.jump(item.section, item.fragment.as_deref())
            }
            Ask::Cfi(cfi) => {
                self.remember();
                self.go_to_cfi(&cfi)?;
                self.moved()
            }
            Ask::Fraction(fraction) => {
                self.remember();
                let ends = |i: usize| self.book.progress(i, 1.0);
                let last = self.book.spine.len() - 1;
                let i = (0..last).find(|&i| fraction < ends(i)).unwrap_or(last);
                let (from, to) = (self.book.progress(i, 0.0), ends(i));
                let pages = self.section(i)?.pages();
                let page = (fraction - from) / (to - from).max(1e-9) * pages as f64;
                self.at = (i, (page.max(0.0) as usize).min(pages - 1));
                self.moved()
            }
            Ask::Back => {
                if let Some(cfi) = self.history.pop() {
                    self.go_to_cfi(&cfi)?;
                    self.moved()?;
                }
                Ok(())
            }
            Ask::Select { from, to } => {
                let page = self.at.1;
                let section = self.section(self.at.0)?;
                let places = section.place_at(page, from.0, from.1).zip(section.place_at(page, to.0, to.1));
                self.select(places)
            }
            Ask::SelectWord(x, y) => {
                let page = self.at.1;
                let word = self.section(self.at.0)?.word_at(page, x, y);
                self.select(word)
            }
            Ask::Deselect => self.select(None),
            Ask::Tap(x, y) => self.tap(x, y),
            Ask::Highlight(color) => {
                let Some((start, end)) = self.selected.take() else { return Ok(()) };
                let section = self.section(self.at.0)?;
                // In reading order, whichever way it was dragged.
                let (start, end) = section.in_order(start, end);
                if let Some(cfi) = section.cfi(start, end) {
                    let text = section.text_of(start, end);
                    self.notes.highlights.push(Highlight { cfi, text, color, created_at: library::now() });
                }
                self.unsaved = true;
                (self.tell)(Tell::Selection(None));
                self.show()
            }
            Ask::Recolor(i, color) => {
                if let Some(h) = self.notes.highlights.get_mut(i) {
                    h.color = color;
                    self.unsaved = true;
                }
                self.show()
            }
            Ask::Remove(i) => {
                if i < self.notes.highlights.len() {
                    self.notes.highlights.remove(i);
                    self.unsaved = true;
                }
                self.show()
            }
        }
    }

    fn tap(&mut self, x: f32, y: f32) -> Result<()> {
        let inside = |r: &Rect| r.x <= x && x <= r.x + r.width && r.y <= y && y <= r.y + r.height;
        let page = self.at.1;
        if let Some(hit) = self.highlights()?.iter().rposition(|h| h.rects.iter().any(inside)) {
            (self.tell)(Tell::Highlight(hit));
            return Ok(());
        }
        match self.section(self.at.0)?.link_at(page, x, y) {
            Some(Link::Book(path, fragment)) => {
                match self.book.spine.iter().position(|s| s.path == path) {
                    Some(i) => self.jump(i, fragment.as_deref()),
                    None => Err(format!("The link leads to {path}, which isn't a chapter of this book")),
                }
            }
            Some(Link::Web(url)) => {
                (self.tell)(Tell::Web(url));
                Ok(())
            }
            None => {
                (self.tell)(Tell::Blank(x));
                Ok(())
            }
        }
    }

    fn select(&mut self, places: Option<(Place, Place)>) -> Result<()> {
        self.selected = places.filter(|(a, b)| a != b);
        let Some((a, b)) = self.selected else {
            (self.tell)(Tell::Selection(None));
            return Ok(());
        };
        let page = self.at.1;
        let section = self.section(self.at.0)?;
        let selection = Selection { text: section.text_of(a, b), rects: section.rects(page, a, b) };
        (self.tell)(Tell::Selection(Some(selection)));
        Ok(())
    }

    fn remember(&mut self) {
        // A new book has no location until the reader first goes somewhere.
        let from = self.notes.location.clone().or_else(|| self.here().ok());
        self.history.extend(from);
    }

    /// A CFI for the page shown.
    fn here(&mut self) -> Result<String> {
        let ((i, page), base) = (self.at, self.book.spine[self.at.0].cfi.clone());
        Ok(self.section(i)?.page_cfi(page).unwrap_or_else(|| format!("epubcfi({base}!/4)")))
    }

    fn jump(&mut self, section: usize, fragment: Option<&str>) -> Result<()> {
        self.remember();
        let page = fragment.and_then(|f| self.section(section).ok()?.page_of_fragment(f)).unwrap_or(0);
        self.at = (section, page);
        self.moved()
    }

    fn go_to_cfi(&mut self, cfi: &str) -> Result<()> {
        let section = cfi::section(cfi).filter(|&i| i < self.book.spine.len()).unwrap_or(0);
        let page = self.section(section)?.page_of(cfi).unwrap_or(0);
        self.at = (section, page);
        Ok(())
    }

    /// After the reader went somewhere: shows it, and notes it as the place to come back to.
    fn moved(&mut self) -> Result<()> {
        self.selected = None;
        self.show()?;
        self.notes.location = Some(self.here()?);
        self.unsaved = true;
        Ok(())
    }

    fn section(&mut self, i: usize) -> Result<&mut Section> {
        if !self.sections.contains_key(&i) {
            let section = Section::load(&self.book, i, &self.style, &self.fonts)?;
            self.sections.insert(i, section);
        }
        Ok(self.sections.get_mut(&i).unwrap())
    }

    /// The page `by` pages from one, through chapters. None past either end of the book.
    fn turned(&mut self, (mut i, page): (usize, usize), by: isize) -> Result<Option<(usize, usize)>> {
        let mut page = page as isize + by;
        while page < 0 {
            let Some(before) = i.checked_sub(1) else { return Ok(None) };
            i = before;
            page += self.section(i)?.pages() as isize;
        }
        loop {
            let pages = self.section(i)?.pages() as isize;
            if page < pages {
                return Ok(Some((i, page as usize)));
            }
            if i + 1 == self.book.spine.len() {
                return Ok(None);
            }
            page -= pages;
            i += 1;
        }
    }

    fn painted(&mut self, (i, page): (usize, usize)) -> Result<(P, bool)> {
        if let Some(p) = self.pictures.get(&(i, page)) {
            return Ok(p.clone());
        }
        let image = self.section(i)?.paint(page);
        let opaque = image.opaque;
        let picture = ((self.picture)(image), opaque);
        self.pictures.insert((i, page), picture.clone());
        Ok(picture)
    }

    fn highlights(&mut self) -> Result<Vec<Shown>> {
        let (i, page) = self.at;
        let here: Vec<_> = self.notes.highlights.iter().cloned().enumerate()
            .filter(|(_, h)| cfi::section(&h.cfi) == Some(i))
            .collect();
        let section = self.section(i)?;
        Ok(here.into_iter()
            .filter_map(|(index, h)| {
                let (start, end) = section.find(&h.cfi)?;
                let rects = section.rects(page, start, end);
                (!rects.is_empty()).then_some(Shown { index, color: h.color, text: h.text, rects })
            })
            .collect())
    }

    fn show(&mut self) -> Result<()> {
        let (i, page) = self.at;
        let (image, opaque) = self.painted(self.at)?;
        let highlights = self.highlights()?;
        let pages = self.section(i)?.pages();
        let page = Page {
            image, opaque, page, pages, highlights,
            progress: self.book.progress(i, (page + 1) as f64 / pages as f64),
            contents: self.contents_entry(),
            can_go_back: !self.history.is_empty(),
        };
        (self.tell)(Tell::Page(page));
        Ok(())
    }

    /// The last contents entry at or before the page shown.
    fn contents_entry(&mut self) -> Option<usize> {
        let (i, page) = self.at;
        let toc = self.book.clone();
        let starts_by_now = |reader: &mut Self, t: &TocItem| {
            t.section < i
                || t.section == i
                    && t.fragment.as_deref().is_none_or(|f| {
                        reader.section(i).ok().and_then(|s| s.page_of_fragment(f)).is_none_or(|p| p <= page)
                    })
        };
        (0..toc.toc.len()).rev().find(|&k| starts_by_now(self, &toc.toc[k]))
    }

    /// Paints one of the pages around this one that isn't yet. False when they all are.
    fn paint_ahead(&mut self) -> bool {
        // A chapter that fails to load says so when the reader gets to it.
        let around: Vec<_> = [1, -1, 2].into_iter().filter_map(|by| self.turned(self.at, by).ok()?).collect();
        let near = |at: &(usize, usize)| *at == self.at || around.contains(at);
        self.pictures.retain(|at, _| near(at));
        let i = self.at.0;
        self.sections.retain(|&k, _| k.abs_diff(i) <= 1 || around.iter().any(|a| a.0 == k));
        match around.into_iter().find(|at| !self.pictures.contains_key(at)) {
            Some(at) => self.painted(at).is_ok(),
            None => false,
        }
    }

    /// False when there was nothing to save.
    fn save(&mut self) -> bool {
        if !std::mem::take(&mut self.unsaved) {
            return false;
        }
        if let Err(e) = library::store(&self.notes_path, &self.notes) {
            (self.tell)(Tell::Failed(e));
        }
        true
    }
}
