//! An open book, on a thread of its own: a UI sends `Ask`s, and gets `Tell`s back. Laying out,
//! painting and saving all happen here, never in the UI. When idle, it lays out and paints the
//! pages around the one shown, so that turning to them only swaps a picture.
//!
//! A book is a strip of tiles: a chapter's columns, or a PDF's pages. A screen shows as many as
//! fit side by side, so a chapter can start beside the end of the last, as in Readest. A jump
//! starts the screen at its target.

use crate::{
    Result,
    cfi::{self, Place},
    epub::{Book, TocItem},
    library::{Config, Note, Open, now},
    pdf::{Painter, Pdf, Text, take_out_paper},
    section::{Image, Link, Rect, Section},
    style::{self, Geometry, PageStyle},
};
use blitz_dom::FontContext;
use std::{
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex, mpsc},
    thread,
};

pub enum Ask {
    Style(Box<PageStyle>),
    /// Screens on (1) or back (-1).
    Turn(isize),
    /// To the start of the next chapter, or of this one or the one before.
    Section(isize),
    /// A contents entry.
    Contents(usize),
    Go(Spot),
    /// 0 to 1 through the book.
    Fraction(f64),
    /// A page number, from 1.
    Number(u64),
    /// Back from a jump, and there again.
    Back,
    Forward,
    /// A PDF larger than the window: moves over it.
    Scroll(f32, f32),
    /// A PDF's size, 1 where it fits the window.
    Zoom(f32),
    Select { from: (f32, f32), to: (f32, f32) },
    SelectWord(f32, f32),
    Deselect,
    Tap(f32, f32),
    /// Highlights the selection, in a style and color, with a note or none.
    Highlight(String, String, String),
    /// Changes a highlight's style and color, or its note.
    Restyle(String, String, String),
    Annotate(String, String),
    Remove(String),
    /// Bookmarks the page, or takes its bookmark off.
    Bookmark,
    /// Another device's place in the book, further on than this one was when it was asked for.
    Synced(Box<Config>),
    SyncedFraction(f64),
    /// Notes came from the cloud.
    NotesChanged,
}

/// Somewhere in a book.
#[derive(Clone, Debug, PartialEq)]
pub enum Spot {
    Cfi(String),
    /// In a PDF: a page and a part of its text.
    Letters(usize, Range<usize>),
    /// A note, by its id.
    Note(String),
}

pub enum Tell<P> {
    Opened { contents: Vec<TocItem>, fixed: bool },
    /// The page number of each contents entry.
    Numbers(Vec<u64>),
    Page(Box<Page<P>>),
    Selection(Option<Selection>),
    /// A tap on this highlight.
    Highlight(String),
    /// A tap on nothing in particular, at this x.
    Blank(f32),
    Web(String),
    /// All there are, for the lists of them.
    Notes(Vec<Note>),
    /// The reader moved to this page of so many, or changed a note: there is something to sync.
    Moved(f64, f64),
    /// The book went to where another device was.
    Synced,
    Failed(String),
}

#[derive(Clone)]
pub struct Page<P> {
    pub tiles: Vec<Tile<P>>,
    /// As in Readest: 1500 bytes of a book, or a PDF's page.
    pub number: u64,
    pub numbers: u64,
    /// 0 to 1 through the book.
    pub progress: f64,
    /// The contents entry this page is under.
    pub contents: Option<usize>,
    pub highlights: Vec<Shown>,
    /// The search result gone to.
    pub found: Vec<Rect>,
    pub bookmarked: bool,
    /// The contents entry `Back` leads to, if it leads anywhere.
    pub back: Option<Option<usize>>,
    pub can_go_forward: bool,
    /// Whether the last thing done was a jump, which the reader may want to undo.
    pub jumped: bool,
    pub zoom: f32,
}

#[derive(Clone)]
pub struct Tile<P> {
    pub image: P,
    covered: Arc<Covered>,
    /// The color under the picture: of a PDF's page, or of a chapter that paints its own page and
    /// has it beside it too.
    pub paper: Option<[u8; 3]>,
    /// In the page area, CSS px. Outside of it when larger.
    pub rect: Rect,
}

/// Where a picture has a background of its own, of a PDF's page or a box in a chapter. What is
/// marked is under the letters, but over such a background, or it wouldn't be seen.
struct Covered {
    columns: usize,
    /// CSS px between the spots looked at.
    step: f32,
    spots: Vec<bool>,
}

impl Covered {
    fn of(image: &Image, rect_width: f32) -> Self {
        const STEP: usize = 8;
        let (width, height) = (image.width as usize, image.height as usize);
        let spot = |x: usize, y: usize| image.pixels[(y * width + x) * 4 + 3] == 255;
        let spots = (0..height).step_by(STEP).flat_map(|y| (0..width).step_by(STEP).map(move |x| spot(x, y))).collect();
        Self { columns: width.div_ceil(STEP), step: STEP as f32 * rect_width / width.max(1) as f32, spots }
    }
}

impl<P> Tile<P> {
    /// Whether what is marked in this place (of the page area) goes over the picture.
    pub fn covers(&self, r: &Rect) -> bool {
        let c = &self.covered;
        let at = |v: f32| (v / c.step).round().max(0.0) as usize;
        let (x, y) = (r.x - self.rect.x, r.y - self.rect.y);
        let row = |y: usize| c.spots.chunks(c.columns.max(1)).nth(y).unwrap_or_default();
        let spots = (at(y)..=at(y + r.height)).flat_map(|y| row(y).iter().take(at(x + r.width) + 1).skip(at(x)));
        // Letters cover some of it anyway, a background most.
        let (on, all) = spots.fold((0, 0), |(on, all), spot| (on + usize::from(*spot), all + 1));
        on * 2 > all
    }
}

/// A highlight on the page shown.
#[derive(Clone, Debug)]
pub struct Shown {
    pub id: String,
    pub style: String,
    pub color: String,
    pub note: String,
    pub text: String,
    pub rects: Vec<Rect>,
}

#[derive(Clone, Debug)]
pub struct Selection {
    pub text: String,
    pub rects: Vec<Rect>,
}

/// Opens the book at `path`, with its place and notes in `open`. `picture` turns pixels into what
/// the UI draws, and `tell` hands it news; both run on the book's thread, which ends when the
/// sender is dropped.
pub fn open<P: Clone + 'static>(
    path: PathBuf,
    open: Open,
    style: PageStyle,
    picture: impl Fn(Image) -> P + Send + 'static,
    tell: impl Fn(Tell<P>) + Send + 'static,
) -> mpsc::Sender<Ask> {
    let (sender, asks) = mpsc::channel();
    let run = move || {
        let run = || -> Result<()> {
            let pdf;
            let doc = if crate::pdf::is_pdf(&path) {
                pdf = Pdf::open(&path)?;
                Doc::Pdf { pdf: &pdf, painter: Painter::new(&pdf), texts: HashMap::new() }
            } else {
                Doc::Epub(Arc::new(Book::open(&path)?))
            };
            Reader::new(doc, open, style, &picture, &tell)?.run(asks);
            Ok(())
        };
        if let Err(e) = run() {
            tell(Tell::Failed(e));
        }
    };
    thread::Builder::new()
        .name("book".into())
        // Layout recurses through a page's elements; some books nest them deep.
        .stack_size(32 << 20)
        .spawn(run)
        .expect("a thread for the book");
    sender
}

/// The fonts of the system, which take tens of ms to list, and those that come with the app; once
/// for all books. Ask for them as the app starts, on some thread, and the first book opens faster.
pub fn fonts() -> FontContext {
    static FONTS: LazyLock<Mutex<FontContext>> = LazyLock::new(|| {
        let mut fonts = FontContext::default();
        for font in [&include_bytes!("../fonts/Bitter.ttf")[..], &include_bytes!("../fonts/Bitter-Italic.ttf")[..]] {
            fonts.collection.register_fonts(font.to_vec().into(), None);
        }
        Mutex::new(fonts)
    });
    FONTS.lock().unwrap().clone()
}

/// The names of the fonts there are, in order. The bundled Bitter also goes by its lightest weight.
pub fn font_names() -> Vec<String> {
    let mut names: Vec<_> = fonts().collection.family_names().filter(|n| !n.starts_with('.') && *n != "Bitter Thin").map(str::to_owned).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

/// A section, and a tile in it.
type At = (usize, usize);

enum Doc<'a> {
    Epub(Arc<Book>),
    Pdf { pdf: &'a Pdf, painter: Painter<'a>, texts: HashMap<usize, Text> },
}

/// Part of the text.
#[derive(Clone, Debug, PartialEq)]
enum Part {
    Epub(usize, Place, Place),
    Pdf(usize, Range<usize>),
}

/// A note as it is found in a chapter, and the tiles it is on.
struct Mark {
    id: String,
    part: Part,
    tiles: Range<usize>,
}

/// A picture, where it has a background, and the paper under it.
type Painted<P> = (P, Arc<Covered>, Option<[u8; 3]>);

struct Reader<'a, P> {
    doc: Doc<'a>,
    open: Open,
    unsaved: bool,
    fonts: FontContext,
    style: PageStyle,
    /// What pages are made by: they are made again only when it changes.
    look: String,
    sections: HashMap<usize, Section>,
    pictures: HashMap<At, Painted<P>>,
    /// Notes found in the sections looked at so far.
    marks: HashMap<usize, Vec<Mark>>,
    at: At,
    zoom: f32,
    /// How far a page larger than the window is moved over.
    over: (f32, f32),
    back: Vec<String>,
    forward: Vec<String>,
    jumped: bool,
    /// Whether the last thing asked for was a place on the slider.
    sliding: bool,
    selected: Option<Part>,
    found: Option<Part>,
    shown: Vec<Shown>,
    numbered: bool,
    picture: &'a dyn Fn(Image) -> P,
    tell: &'a dyn Fn(Tell<P>),
}

impl<'a, P: Clone> Reader<'a, P> {
    fn new(doc: Doc<'a>, open: Open, style: PageStyle, picture: &'a dyn Fn(Image) -> P, tell: &'a dyn Fn(Tell<P>)) -> Result<Self> {
        let (contents, fixed) = match &doc {
            Doc::Epub(book) => (book.toc.clone(), false),
            Doc::Pdf { pdf, .. } => (pdf.toc.clone(), true),
        };
        tell(Tell::Opened { contents, fixed });
        let look = Self::look(&doc, &style);
        let mut reader = Self {
            doc, open, unsaved: false, fonts: fonts(), style, look, sections: HashMap::new(), pictures: HashMap::new(),
            marks: HashMap::new(), at: (0, 0), zoom: 1.0, over: (0.0, 0.0), back: Vec::new(), forward: Vec::new(), jumped: false,
            sliding: false, selected: None, found: None, shown: Vec::new(), numbered: false, picture, tell,
        };
        let location = reader.open.config().location.clone();
        let shown = location.map_or(Ok(()), |l| reader.go_to_cfi(&l)).and_then(|()| reader.show());
        shown?;
        reader.tell_notes();
        Ok(reader)
    }

    fn run(&mut self, asks: mpsc::Receiver<Ask>) {
        let mut queue = VecDeque::new();
        loop {
            queue.extend(asks.try_iter());
            let Some(ask) = queue.pop_front() else {
                // Nothing to do: save, then get ready what is next, one thing at a time; then wait.
                if !self.save() && !self.paint_ahead() && !self.number_contents() {
                    match asks.recv() {
                        Ok(ask) => queue.push_back(ask),
                        Err(_) => break,
                    }
                }
                continue;
            };
            // Only the last of a run of window sizes, or of a drag's positions, matters.
            let superseded = queue.front().is_some_and(|next| {
                matches!(
                    (&ask, next),
                    (Ask::Style(_), Ask::Style(_)) | (Ask::Select { .. }, Ask::Select { .. }) | (Ask::Fraction(_), Ask::Fraction(_))
                )
            });
            if !superseded && let Err(e) = self.answer(ask) {
                (self.tell)(Tell::Failed(e));
            }
        }
        self.save();
    }

    fn answer(&mut self, ask: Ask) -> Result<()> {
        if !matches!(ask, Ask::Style(_) | Ask::Synced(_) | Ask::SyncedFraction(_) | Ask::NotesChanged | Ask::Scroll(..) | Ask::Select { .. }) {
            self.jumped = false;
        }
        let sliding = std::mem::replace(&mut self.sliding, matches!(ask, Ask::Fraction(_)));
        match ask {
            Ask::Style(style) => self.restyle(*style),
            Ask::Turn(by) => self.turn(by),
            Ask::Section(by) => {
                let (i, tile) = self.at;
                let to = match by {
                    1.. => (i + 1 < self.sections_of_book()).then_some((i + 1, 0)),
                    _ if tile > 0 => Some((i, 0)),
                    _ => i.checked_sub(1).map(|i| (i, 0)),
                };
                let Some(to) = to else { return Ok(()) };
                self.move_to(to)
            }
            Ask::Contents(i) => {
                let Some(item) = self.toc().get(i).cloned() else { return Ok(()) };
                self.jump(item.section, item.fragment.as_deref())
            }
            Ask::Go(spot) => {
                self.remember();
                self.go(&spot)?;
                self.moved()
            }
            Ask::Fraction(fraction) => {
                // A slider being dragged is one jump, not one for each place it passes.
                if sliding { self.jumped = true } else { self.remember() }
                self.go_to_fraction(fraction)?;
                self.moved()
            }
            Ask::Number(n) => {
                self.remember();
                let of = self.numbers();
                let n = n.clamp(1, of);
                match &self.doc {
                    Doc::Pdf { .. } => self.at = (n as usize - 1, 0),
                    // To the middle of what the number stands for, which no rounding misses.
                    Doc::Epub(book) => {
                        let bytes: u64 = book.spine.iter().map(|s| s.size).sum();
                        self.go_to_fraction((n as f64 - 0.5) * 1500.0 / bytes.max(1) as f64)?;
                    }
                }
                self.moved()
            }
            Ask::Back => self.through_history(true),
            Ask::Forward => self.through_history(false),
            Ask::Scroll(x, y) => {
                let before = self.over;
                self.over = (before.0 + x, before.1 + y);
                self.keep_over();
                if self.over != before { self.show() } else { Ok(()) }
            }
            Ask::Zoom(zoom) => {
                self.zoom = zoom.clamp(0.25, 5.0);
                self.pictures.clear();
                self.keep_over();
                self.show()
            }
            Ask::Select { from, to } => {
                let part = self.part_between(from, to)?;
                self.select(part)
            }
            Ask::SelectWord(x, y) => {
                let word = match self.tile_at(x, y)? {
                    Some(((i, tile), x, y)) => match &mut self.doc {
                        Doc::Epub(_) => self.section(i)?.word_at(tile, x, y).map(|(a, b)| Part::Epub(i, a, b)),
                        Doc::Pdf { .. } => self.text(i).word_at(x, y).map(|range| Part::Pdf(i, range)),
                    },
                    None => None,
                };
                self.select(word)
            }
            Ask::Deselect => self.select(None),
            Ask::Tap(x, y) => self.tap(x, y),
            Ask::Highlight(style, color, note) => self.highlight(style, color, note),
            Ask::Restyle(id, style, color) => self.change(&id, |n| (n.style, n.color) = (Some(style), Some(color))),
            Ask::Annotate(id, text) => self.change(&id, |n| n.note = text),
            Ask::Remove(id) => self.change(&id, |n| n.delete()),
            Ask::Bookmark => self.bookmark(),
            Ask::Synced(theirs) => {
                let here = self.open.config().location.clone();
                let Some(location) = theirs.location.clone().filter(|l| crate::library::is_ahead(l, here.as_deref())) else { return Ok(()) };
                self.remember();
                // Back leads here still, but nobody asked to go.
                self.jumped = false;
                self.go_to_cfi(&location)?;
                self.open.config().go(&theirs);
                self.unsaved = true;
                self.selected = None;
                (self.tell)(Tell::Synced);
                self.show()
            }
            Ask::SyncedFraction(fraction) => {
                self.remember();
                self.jumped = false;
                self.go_to_fraction(fraction)?;
                (self.tell)(Tell::Synced);
                self.moved()
            }
            Ask::NotesChanged => {
                self.marks.clear();
                self.tell_notes();
                self.show()
            }
        }
    }

    fn look(doc: &Doc, style: &PageStyle) -> String {
        let s = &style.settings;
        match doc {
            Doc::Epub(_) => {
                let g = Geometry::new(style);
                let sheet = style::sheet(style, &g);
                format!("{g:?} {} {} {} {} {} {sheet}", style.height, style.scale, style.dark, s.hyphenation, s.minimum_font_size)
            }
            Doc::Pdf { .. } => format!(
                "{} {} {} {} {} {} {:?}",
                style.width, style.height, style.scale, s.zoom_mode, s.spread_mode, s.keep_cover_spread,
                s.apply_theme_to_p_d_f.then_some((style.paper, style.ink)),
            ),
        }
    }

    fn restyle(&mut self, style: PageStyle) -> Result<()> {
        let look = Self::look(&self.doc, &style);
        self.style = style;
        if self.look == look {
            return self.show();
        }
        self.look = look;
        self.sections.clear();
        self.pictures.clear();
        self.marks.clear();
        self.selected = None;
        self.found = None;
        // From where the reader last went, not from this page: sizes tried on the way don't add up.
        let location = self.open.config().location.clone();
        match location {
            Some(cfi) => self.go_to_cfi(&cfi)?,
            None => self.at.1 = self.at.1.min(self.tiles(self.at.0)? - 1),
        }
        self.show()
    }

    fn toc(&self) -> &[TocItem] {
        match &self.doc {
            Doc::Epub(book) => &book.toc,
            Doc::Pdf { pdf, .. } => &pdf.toc,
        }
    }

    fn sections_of_book(&self) -> usize {
        match &self.doc {
            Doc::Epub(book) => book.spine.len(),
            Doc::Pdf { pdf, .. } => pdf.pages(),
        }
    }

    fn section(&mut self, i: usize) -> Result<&mut Section> {
        let Doc::Epub(book) = &self.doc else { return Err("A PDF has no chapters".into()) };
        if !self.sections.contains_key(&i) {
            let section = Section::load(book, i, &self.style, &self.fonts)?;
            self.sections.insert(i, section);
        }
        Ok(self.sections.get_mut(&i).unwrap())
    }

    fn text(&mut self, page: usize) -> &Text {
        let Doc::Pdf { pdf, texts, .. } = &mut self.doc else { unreachable!("only PDFs have a page's text") };
        if texts.len() > 32 {
            texts.retain(|&i, _| i.abs_diff(page) < 8);
        }
        texts.entry(page).or_insert_with(|| pdf.text(page))
    }

    fn tiles(&mut self, i: usize) -> Result<usize> {
        match &self.doc {
            Doc::Epub(_) => Ok(self.section(i)?.tiles()),
            Doc::Pdf { .. } => Ok(1),
        }
    }

    /// Whether PDF pages go in pairs.
    fn in_pairs(&self) -> bool {
        let s = &self.style.settings;
        s.spread_mode == "auto" && s.zoom_mode == "fit-page" && self.style.width > self.style.height && self.sections_of_book() > 1
    }

    /// The tiles a screen shows that starts at `at`.
    fn screen(&mut self, at: At) -> Result<Vec<At>> {
        if let Doc::Pdf { pdf, .. } = &self.doc {
            // The first page is the cover: it stands alone, and the others lie as they would in print.
            let shift = usize::from(self.style.settings.keep_cover_spread);
            if !self.in_pairs() || at.0 == 0 && shift == 1 {
                return Ok(vec![at]);
            }
            let first = (at.0 + shift) / 2 * 2 - shift;
            return Ok((first..(first + 2).min(pdf.pages())).map(|i| (i, 0)).collect());
        }
        let mut out = vec![at];
        for _ in 1..Geometry::new(&self.style).columns {
            match self.after(*out.last().unwrap(), 1)? {
                Some(next) => out.push(next),
                None => break,
            }
        }
        Ok(out)
    }

    /// The tile `by` on from one, through chapters. None past the end of the book; before its
    /// start there is its start.
    fn after(&mut self, (mut i, tile): At, by: isize) -> Result<Option<At>> {
        let mut tile = tile as isize + by;
        while tile < 0 {
            let Some(before) = i.checked_sub(1) else { return Ok(Some((0, 0))) };
            i = before;
            tile += self.tiles(i)? as isize;
        }
        loop {
            let tiles = self.tiles(i)? as isize;
            if tile < tiles {
                return Ok(Some((i, tile as usize)));
            }
            if i + 1 == self.sections_of_book() {
                return Ok(None);
            }
            tile -= tiles;
            i += 1;
        }
    }

    /// Where the screen `by` on from one starts.
    fn turned(&mut self, at: At, by: isize) -> Result<Option<At>> {
        let mut at = at;
        for _ in 0..by.unsigned_abs() {
            let screen = self.screen(at)?;
            let to = if by > 0 {
                self.after(*screen.last().unwrap(), 1)?
            } else if matches!(self.doc, Doc::Pdf { .. }) {
                match screen[0].0.checked_sub(1) {
                    Some(before) => Some(self.screen((before, 0))?[0]),
                    None => None,
                }
            } else {
                self.after(at, -(Geometry::new(&self.style).columns as isize))?.filter(|to| *to != at)
            };
            let Some(to) = to else { return Ok(None) };
            at = to;
        }
        Ok(Some(at))
    }

    fn turn(&mut self, by: isize) -> Result<()> {
        // First to the rest of a page that is higher than the window.
        let (before, room) = (self.over, self.style.height * 0.9);
        self.over.1 += room * by as f32;
        self.keep_over();
        if (self.over.1 - before.1).abs() > 1.0 {
            return self.show();
        }
        self.over = before;
        let Some(to) = self.turned(self.at, by)? else { return Ok(()) };
        self.at = to;
        // Back to a page is to its end.
        self.over.1 = if by < 0 { f32::MAX } else { 0.0 };
        self.moved()
    }

    fn move_to(&mut self, at: At) -> Result<()> {
        self.at = at;
        self.over = (0.0, 0.0);
        self.moved()
    }

    fn go_to_fraction(&mut self, fraction: f64) -> Result<()> {
        self.over = (0.0, 0.0);
        let fraction = fraction.clamp(0.0, 1.0);
        let Doc::Epub(book) = &self.doc else {
            let pages = self.sections_of_book();
            self.at = (((fraction * pages as f64) as usize).min(pages - 1), 0);
            return Ok(());
        };
        let book = book.clone();
        let ends = |i: usize| book.progress(i, 1.0);
        let last = book.spine.len() - 1;
        let i = (0..last).find(|&i| fraction < ends(i)).unwrap_or(last);
        let (from, to) = (book.progress(i, 0.0), ends(i));
        let tiles = self.tiles(i)?;
        let tile = (fraction - from) / (to - from).max(1e-9) * tiles as f64;
        self.at = (i, (tile.max(0.0) as usize).min(tiles - 1));
        Ok(())
    }

    fn go_to_cfi(&mut self, cfi: &str) -> Result<()> {
        self.over = (0.0, 0.0);
        let section = cfi::section(cfi).filter(|&i| i < self.sections_of_book()).unwrap_or(0);
        let tile = match &self.doc {
            Doc::Epub(_) => self.section(section)?.tile_of(cfi).unwrap_or(0),
            Doc::Pdf { .. } => 0,
        };
        self.at = (section, tile);
        Ok(())
    }

    fn go(&mut self, spot: &Spot) -> Result<()> {
        self.over = (0.0, 0.0);
        match spot {
            Spot::Cfi(cfi) => {
                self.go_to_cfi(cfi)?;
                // A range is a search result: it is marked.
                let i = self.at.0;
                let found = if matches!(self.doc, Doc::Epub(_)) && cfi.contains(',') { self.section(i)?.find(cfi) } else { None };
                self.found = found.map(|(a, b)| Part::Epub(i, a, b));
            }
            Spot::Letters(page, range) => {
                self.at = (*page, 0);
                self.found = Some(Part::Pdf(*page, range.clone()));
            }
            Spot::Note(id) => {
                let note = self.open.config().booknotes.iter().find(|n| n.id == *id).cloned();
                let Some(note) = note else { return Ok(()) };
                match (&self.doc, page_of(&note)) {
                    (Doc::Pdf { .. }, Some(page)) => self.at = (page.min(self.sections_of_book() - 1), 0),
                    _ => self.go_to_cfi(&note.cfi)?,
                }
            }
        }
        Ok(())
    }

    fn jump(&mut self, section: usize, fragment: Option<&str>) -> Result<()> {
        self.remember();
        let tile = match (&self.doc, fragment) {
            (Doc::Epub(_), Some(f)) => self.section(section)?.tile_of_fragment(f).unwrap_or(0),
            _ => 0,
        };
        self.move_to((section, tile))
    }

    /// Notes where the reader is before a jump, to come back to.
    fn remember(&mut self) {
        // A new book has no location until the reader first goes somewhere.
        let location = self.open.config().location.clone();
        let from = location.or_else(|| self.here().ok());
        if self.back.last() != from.as_ref() {
            self.back.extend(from);
        }
        self.forward.clear();
        self.jumped = true;
    }

    fn through_history(&mut self, back: bool) -> Result<()> {
        let to = if back { self.back.pop() } else { self.forward.pop() };
        let Some(to) = to else { return Ok(()) };
        let here = self.here()?;
        if back { self.forward.push(here) } else { self.back.push(here) }
        self.go_to_cfi(&to)?;
        self.moved()
    }

    /// A CFI for the page shown.
    fn here(&mut self) -> Result<String> {
        let (i, tile) = self.at;
        let base = match &self.doc {
            Doc::Epub(book) => book.spine[i].cfi.clone(),
            // As foliate-js numbers sections without a CFI of their own.
            Doc::Pdf { .. } => return Ok(page_cfi(i)),
        };
        Ok(self.section(i)?.cfi_of(tile).unwrap_or_else(|| format!("epubcfi({base}!/4)")))
    }

    /// After the reader went somewhere: shows it, and notes it as the place to come back to.
    fn moved(&mut self) -> Result<()> {
        self.selected = None;
        self.keep_over();
        self.show()?;
        let location = self.here()?;
        let progress = (self.number()? as f64, self.numbers() as f64);
        {
            let mut config = self.open.config();
            config.location = Some(location);
            config.progress = Some(progress);
            config.updated_at = now().max(config.updated_at + 1);
        }
        self.unsaved = true;
        self.found = None;
        (self.tell)(Tell::Moved(progress.0, progress.1));
        Ok(())
    }

    fn numbers(&self) -> u64 {
        match &self.doc {
            Doc::Epub(book) => book.locations(),
            Doc::Pdf { pdf, .. } => pdf.pages() as u64,
        }
    }

    fn number(&mut self) -> Result<u64> {
        let (i, tile) = self.at;
        let tiles = self.tiles(i)? as f64;
        Ok(match &self.doc {
            Doc::Epub(book) => book.location(i, tile as f64 / tiles),
            Doc::Pdf { .. } => i as u64 + 1,
        })
    }

    /// Where each tile of a screen goes, and how many times as large as it is it is drawn.
    fn places(&self, screen: &[At]) -> Vec<(Rect, f32)> {
        let Doc::Pdf { pdf, .. } = &self.doc else {
            let g = Geometry::new(&self.style);
            let rect = |k: usize| Rect { x: g.left + g.tile * k as f32, y: 0.0, width: g.tile, height: self.style.height };
            return (0..screen.len()).map(|k| (rect(k), 1.0)).collect();
        };
        let s = &self.style;
        // As high as the window, as in Readest.
        let room = s.height;
        let sizes: Vec<_> = screen.iter().map(|&(i, _)| pdf.size(i)).collect();
        // Pages of a pair are as high as each other.
        let highest = sizes.iter().map(|s| s.1).fold(1.0, f32::max);
        let even: Vec<_> = sizes.iter().map(|s| (s.0 * highest / s.1, highest / s.1)).collect();
        let width: f32 = even.iter().map(|e| e.0).sum();
        let fit = if s.settings.zoom_mode == "fit-width" { s.width / width } else { (s.width / width).min(room / highest) };
        let scale = fit * self.zoom;
        let (all_width, all_height) = (width * scale, highest * scale);
        let x = if all_width <= s.width { (s.width - all_width) / 2.0 } else { -self.over.0 };
        let y = if all_height <= room + 1.0 { (room - all_height) / 2.0 } else { -self.over.1 };
        let snap = |v: f32| (v * s.scale).round() / s.scale;
        let mut left = x;
        even.iter().map(|&(width, stretch)| {
            let rect = Rect { x: snap(left), y: snap(y), width: width * scale, height: all_height };
            left += width * scale;
            (rect, scale * stretch)
        }).collect()
    }

    /// Keeps a page larger than the window from being moved out of it.
    fn keep_over(&mut self) {
        if !matches!(self.doc, Doc::Pdf { .. }) {
            self.over = (0.0, 0.0);
            return;
        }
        let Ok(screen) = self.screen(self.at) else { return };
        let over = std::mem::take(&mut self.over);
        let places = self.places(&screen);
        let width: f32 = places.iter().map(|p| p.0.width).sum();
        let height = places.iter().map(|p| p.0.height).fold(0.0, f32::max);
        self.over = (
            over.0.clamp(0.0, (width - self.style.width).max(0.0)),
            over.1.clamp(0.0, (height - self.style.height).max(0.0)),
        );
    }

    /// The tile at a point of the page area, and the point in it, in its own units.
    fn tile_at(&mut self, x: f32, y: f32) -> Result<Option<(At, f32, f32)>> {
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        let near = |r: &Rect| (r.x - x).max(x - r.x - r.width).max(0.0);
        let nearest = (0..screen.len()).min_by(|&a, &b| near(&places[a].0).total_cmp(&near(&places[b].0)));
        Ok(nearest.map(|k| {
            let (rect, scale) = places[k];
            (screen[k], (x - rect.x) / scale, (y - rect.y) / scale)
        }))
    }

    fn part_between(&mut self, from: (f32, f32), to: (f32, f32)) -> Result<Option<Part>> {
        let Some((a, ax, ay)) = self.tile_at(from.0, from.1)? else { return Ok(None) };
        let Some((mut b, mut bx, mut by)) = self.tile_at(to.0, to.1)? else { return Ok(None) };
        if a.0 != b.0 {
            // Selections stay in the chapter they start in: to its end, or from its start.
            let (first, last) = (a.0 < b.0, self.tiles(a.0)? - 1);
            b = (a.0, if first { last } else { 0 });
            (bx, by) = if first { (f32::MAX / 4.0, f32::MAX / 4.0) } else { (0.0, 0.0) };
            if matches!(self.doc, Doc::Epub(_)) {
                (bx, by) = if first { (Geometry::new(&self.style).tile, self.style.height) } else { (0.0, 0.0) };
            }
        }
        Ok(match &self.doc {
            Doc::Epub(_) => {
                let section = self.section(a.0)?;
                let places = section.place_at(a.1, ax, ay).zip(section.place_at(b.1, bx, by));
                places.filter(|(a, b)| a != b).map(|(x, y)| Part::Epub(a.0, x, y))
            }
            Doc::Pdf { .. } => {
                let text = self.text(a.0);
                let places = text.place_at(ax, ay).zip(text.place_at(bx, by));
                places.filter(|(a, b)| a != b).map(|(x, y)| Part::Pdf(a.0, x.min(y)..x.max(y)))
            }
        })
    }

    fn text_of(&mut self, part: &Part) -> Result<String> {
        match part {
            Part::Epub(i, a, b) => Ok(self.section(*i)?.text_of(*a, *b)),
            Part::Pdf(page, range) => Ok(self.text(*page).text_of(range)),
        }
    }

    /// Where a part is on the screen shown.
    fn rects(&mut self, part: &Part) -> Result<Vec<Rect>> {
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        let mut out = Vec::new();
        for (&(i, tile), &(place, scale)) in screen.iter().zip(&places) {
            let rects = match part {
                Part::Epub(section, a, b) if *section == i => self.section(i)?.rects(tile, *a, *b),
                Part::Pdf(page, range) if *page == i => self.text(i).rects(range),
                _ => continue,
            };
            out.extend(rects.into_iter().map(|r| r.placed(scale, place.x, place.y)));
        }
        Ok(out)
    }

    fn select(&mut self, part: Option<Part>) -> Result<()> {
        self.selected = part;
        let Some(part) = self.selected.clone() else {
            (self.tell)(Tell::Selection(None));
            return Ok(());
        };
        let selection = Selection { text: self.text_of(&part)?, rects: self.rects(&part)? };
        (self.tell)(Tell::Selection(Some(selection)));
        Ok(())
    }

    fn highlight(&mut self, style: String, color: String, note: String) -> Result<()> {
        let Some(part) = self.selected.take() else { return Ok(()) };
        let text = self.text_of(&part)?;
        let mut highlight = match &part {
            Part::Epub(i, a, b) => {
                let section = self.section(*i)?;
                // In reading order, whichever way it was dragged.
                let (a, b) = section.in_order(*a, *b);
                let Some(cfi) = section.cfi(a, b) else { return Ok(()) };
                Note::new("annotation", cfi, text)
            }
            Part::Pdf(page, range) => {
                // Readest's CFIs into a PDF count the pieces another program cut its text into. It
                // finds a highlight without one by its page and text, as it does KOReader's.
                let mut note = Note::new("annotation", String::new(), text);
                note.page = Some(*page as f64 + 1.0);
                note.rest.insert("letters".into(), vec![range.start, range.end].into());
                note
            }
        };
        if let Part::Epub(i, a, _) = &part {
            let tiles = self.tiles(*i)? as f64;
            let place = *a;
            let tile = self.section(*i)?.tile_of_place(place).unwrap_or(0) as f64;
            if let Doc::Epub(book) = &self.doc {
                highlight.page = Some(book.location(*i, tile / tiles) as f64);
            }
        }
        (highlight.style, highlight.color, highlight.note) = (Some(style), Some(color), note);
        let id = highlight.id.clone();
        self.open.config().booknotes.push(highlight);
        (self.tell)(Tell::Selection(None));
        self.noted()?;
        (self.tell)(Tell::Highlight(id));
        Ok(())
    }

    fn change(&mut self, id: &str, change: impl FnOnce(&mut Note)) -> Result<()> {
        {
            let mut config = self.open.config();
            let Some(note) = config.booknotes.iter_mut().find(|n| n.id == id) else { return Ok(()) };
            change(note);
            if note.is_shown() {
                note.touch();
            }
        }
        self.noted()
    }

    /// After a note changed.
    fn noted(&mut self) -> Result<()> {
        self.unsaved = true;
        self.marks.clear();
        self.tell_notes();
        let progress = (self.number()? as f64, self.numbers() as f64);
        (self.tell)(Tell::Moved(progress.0, progress.1));
        self.show()
    }

    fn tell_notes(&self) {
        let config = self.open.config();
        (self.tell)(Tell::Notes(config.booknotes.iter().filter(|n| n.is_shown()).cloned().collect()));
    }

    fn bookmark(&mut self) -> Result<()> {
        let here = self.marks_here("bookmark")?;
        if here.is_empty() {
            let cfi = self.here()?;
            let (i, tile) = self.at;
            let text = match &self.doc {
                Doc::Epub(_) => {
                    let section = self.section(i)?;
                    section.first_on(tile).map(|p| section.text_from(p, 128)).unwrap_or_default()
                }
                Doc::Pdf { .. } => self.text(i).text_of(&(0..usize::MAX)).chars().take(128).collect(),
            };
            let number = self.number()?;
            let text = match text.chars().count() {
                0 => number.to_string(),
                128 => text + "...",
                _ => text,
            };
            let mut config = self.open.config();
            // The same bookmark again is the one that was there, undeleted.
            match config.booknotes.iter_mut().find(|n| n.kind == "bookmark" && n.cfi == cfi) {
                Some(old) => {
                    old.touch();
                    (old.deleted_at, old.text, old.page) = (None, Some(text), Some(number as f64));
                }
                None => {
                    let mut note = Note::new("bookmark", cfi, text);
                    note.page = Some(number as f64);
                    config.booknotes.push(note);
                }
            }
        } else {
            let mut config = self.open.config();
            config.booknotes.iter_mut().filter(|n| here.contains(&n.id)).for_each(Note::delete);
        }
        self.noted()
    }

    /// Finds the notes in a section, once.
    fn find_marks(&mut self, i: usize) -> Result<()> {
        if self.marks.contains_key(&i) {
            return Ok(());
        }
        let is_pdf = matches!(self.doc, Doc::Pdf { .. });
        let notes: Vec<Note> = self.open.config().booknotes.iter()
            .filter(|n| n.is_shown() && matches!(n.kind.as_str(), "annotation" | "bookmark"))
            .filter(|n| if is_pdf { page_of(n) == Some(i) } else { cfi::section(&n.cfi) == Some(i) })
            .cloned().collect();
        let mut marks = Vec::new();
        for note in notes {
            let mark = if is_pdf {
                let text = self.text(i);
                // Its own place, if the page still says there what it said; else where its text is.
                let letters = |k: usize| note.rest.get("letters")?.get(k)?.as_u64().map(|v| v as usize);
                let kept = letters(0).zip(letters(1)).map(|(a, b)| a..b);
                let wanted = note.text.as_deref().unwrap_or_default();
                let range = kept.filter(|r| text.text_of(r) == wanted)
                    .or_else(|| if note.kind == "bookmark" { Some(0..0) } else { text.find(wanted) });
                range.map(|range| Mark { id: note.id, part: Part::Pdf(i, range), tiles: 0..1 })
            } else {
                let section = self.section(i)?;
                section.find(&note.cfi).map(|(a, b)| {
                    let first = section.tile_of_place(a).unwrap_or(0);
                    let last = if a == b { first } else { section.tile_of_place(b).unwrap_or(first).max(first) };
                    Mark { id: note.id, part: Part::Epub(i, a, b), tiles: first..last + 1 }
                })
            };
            marks.extend(mark);
        }
        self.marks.insert(i, marks);
        Ok(())
    }

    /// The ids of the notes of a kind on the screen shown.
    fn marks_here(&mut self, kind: &str) -> Result<HashSet<String>> {
        let screen = self.screen(self.at)?;
        let mut ids = HashSet::new();
        for (i, tile) in screen {
            self.find_marks(i)?;
            ids.extend(self.marks[&i].iter().filter(|m| m.tiles.contains(&tile)).map(|m| m.id.clone()));
        }
        ids.retain(|id| self.open.config().booknotes.iter().any(|n| n.id == *id && n.kind == kind));
        Ok(ids)
    }

    fn highlights(&mut self) -> Result<Vec<Shown>> {
        let here = self.marks_here("annotation")?;
        if here.is_empty() {
            return Ok(Vec::new());
        }
        let mut parts: Vec<(String, Part)> = Vec::new();
        for (i, _) in self.screen(self.at)? {
            for mark in self.marks[&i].iter().filter(|m| here.contains(&m.id)) {
                if !parts.iter().any(|p| p.0 == mark.id) {
                    parts.push((mark.id.clone(), mark.part.clone()));
                }
            }
        }
        let mut out = Vec::new();
        for (id, part) in parts {
            let rects = self.rects(&part)?;
            let config = self.open.config();
            let Some(note) = config.booknotes.iter().find(|n| n.id == id).filter(|_| !rects.is_empty()) else { continue };
            out.push(Shown {
                style: note.style.clone().unwrap_or_else(|| "highlight".into()),
                color: note.color.clone().unwrap_or_else(|| "yellow".into()),
                note: note.note.clone(),
                text: note.text.clone().unwrap_or_default(),
                id,
                rects,
            });
        }
        Ok(out)
    }

    fn tap(&mut self, x: f32, y: f32) -> Result<()> {
        if let Some(hit) = self.shown.iter().rev().find(|h| h.rects.iter().any(|r| r.contains(x, y))) {
            (self.tell)(Tell::Highlight(hit.id.clone()));
            return Ok(());
        }
        let link = match self.tile_at(x, y)? {
            Some(((i, tile), x, y)) => match &self.doc {
                Doc::Epub(_) => self.section(i)?.link_at(tile, x, y),
                Doc::Pdf { pdf, .. } => pdf.link_at(i, x, y),
            },
            None => None,
        };
        match (link, &self.doc) {
            (Some(Link::Book(page, _)), Doc::Pdf { .. }) => self.jump(page.parse().unwrap_or(0), None),
            (Some(Link::Book(path, fragment)), Doc::Epub(book)) => match book.spine.iter().position(|s| s.path == path) {
                Some(i) => self.jump(i, fragment.as_deref()),
                None => Err(format!("The link leads to {path}, which isn't a chapter of this book")),
            },
            (Some(Link::Web(url)), _) => {
                (self.tell)(Tell::Web(url));
                Ok(())
            }
            (None, _) => {
                (self.tell)(Tell::Blank(x));
                Ok(())
            }
        }
    }

    fn painted(&mut self, at: At) -> Result<Painted<P>> {
        if let Some(p) = self.pictures.get(&at) {
            return Ok(p.clone());
        }
        let screen = self.screen(at)?;
        let scale = self.places(&screen).get(screen.iter().position(|a| *a == at).unwrap_or(0)).map_or(1.0, |p| p.1) * self.style.scale;
        let colors = self.style.settings.apply_theme_to_p_d_f.then_some((self.style.paper, self.style.ink));
        let (image, paper) = match &mut self.doc {
            Doc::Epub(_) => {
                let image = self.section(at.0)?.paint(at.1);
                let paper = image.opaque.then(|| [image.pixels[0], image.pixels[1], image.pixels[2]]);
                (image, paper)
            }
            Doc::Pdf { painter, .. } => {
                let mut image = painter.paint(at.0, scale, colors);
                let paper = colors.map_or([255; 3], |c| c.0);
                take_out_paper(&mut image, paper);
                (image, Some(paper))
            }
        };
        let covered = Arc::new(Covered::of(&image, image.width as f32 / self.style.scale));
        let picture = ((self.picture)(image), covered, paper);
        self.pictures.insert(at, picture.clone());
        Ok(picture)
    }

    fn show(&mut self) -> Result<()> {
        let screen = self.screen(self.at)?;
        // Where a pair of a PDF's pages starts, whichever of them was asked for.
        self.at = screen[0];
        let places = self.places(&screen);
        let mut tiles = Vec::new();
        for (&at, (rect, _)) in screen.iter().zip(places) {
            let (image, covered, paper) = self.painted(at)?;
            tiles.push(Tile { image, covered, paper, rect });
        }
        self.shown = self.highlights()?;
        let found = match self.found.clone() {
            Some(part) => self.rects(&part)?,
            None => Vec::new(),
        };
        let (number, numbers) = (self.number()?, self.numbers());
        let (i, tile) = self.at;
        let count = self.tiles(i)? as f64;
        let progress = match &self.doc {
            Doc::Epub(book) => book.progress(i, tile as f64 / count),
            Doc::Pdf { .. } => number as f64 / numbers as f64,
        };
        let back = self.back.last().cloned().map(|cfi| {
            let section = cfi::section(&cfi).unwrap_or(0);
            self.toc().iter().rposition(|t| t.section <= section)
        });
        let page = Page {
            tiles, number, numbers, progress, found, back,
            contents: self.contents_entry(),
            highlights: self.shown.clone(),
            bookmarked: !self.marks_here("bookmark")?.is_empty(),
            can_go_forward: !self.forward.is_empty(),
            jumped: self.jumped,
            zoom: self.zoom,
        };
        (self.tell)(Tell::Page(Box::new(page)));
        Ok(())
    }

    /// The last contents entry at or before the page shown.
    fn contents_entry(&mut self) -> Option<usize> {
        let (i, tile) = self.at;
        let toc: Vec<(usize, Option<String>)> = self.toc().iter().map(|t| (t.section, t.fragment.clone())).collect();
        (0..toc.len()).rev().find(|&k| match &toc[k] {
            (section, _) if *section != i => *section < i,
            (_, None) => true,
            (_, Some(f)) => self.section(i).ok().and_then(|s| s.tile_of_fragment(f)).is_none_or(|t| t <= tile),
        })
    }

    /// Paints a tile of one of the screens around this one that isn't yet. False when they all are.
    fn paint_ahead(&mut self) -> bool {
        // A chapter that fails to load says so when the reader gets to it.
        let mut around: Vec<At> = self.screen(self.at).unwrap_or_default();
        for by in [1, -1, 2] {
            if let Some(at) = self.turned(self.at, by).ok().flatten() {
                around.extend(self.screen(at).unwrap_or_default());
            }
        }
        self.pictures.retain(|at, _| around.contains(at));
        let i = self.at.0;
        self.sections.retain(|&k, _| k.abs_diff(i) <= 1 || around.iter().any(|a| a.0 == k));
        self.marks.retain(|&k, _| k.abs_diff(i) <= 1 || around.iter().any(|a| a.0 == k));
        match around.into_iter().find(|at| !self.pictures.contains_key(at)) {
            Some(at) => self.painted(at).is_ok(),
            None => false,
        }
    }

    /// Works out the page numbers in the contents, once.
    fn number_contents(&mut self) -> bool {
        if std::mem::replace(&mut self.numbered, true) {
            return false;
        }
        let numbers = match &self.doc {
            Doc::Pdf { pdf, .. } => pdf.toc.iter().map(|t| t.section as u64 + 1).collect(),
            Doc::Epub(book) => book.toc.iter().map(|t| book.location(t.section, t.fragment.as_deref().map_or(0.0, |f| book.fragment_at(t.section, f)))).collect(),
        };
        (self.tell)(Tell::Numbers(numbers));
        true
    }

    /// False when there was nothing to save.
    fn save(&mut self) -> bool {
        if !std::mem::take(&mut self.unsaved) {
            return false;
        }
        if let Err(e) = self.open.save() {
            (self.tell)(Tell::Failed(e));
        }
        true
    }
}

/// The page of a note in a PDF, from 0: by its CFI, or the number beside it.
fn page_of(note: &Note) -> Option<usize> {
    if !note.cfi.is_empty() {
        return cfi::section(&note.cfi);
    }
    note.page.filter(|p| *p >= 1.0).map(|p| p as usize - 1)
}

pub fn page_cfi(page: usize) -> String {
    format!("epubcfi(/6/{})", 2 * (page + 1))
}
