//! An open book, on a thread of its own: a UI sends `Ask`s, and gets `Tell`s back. Laying out,
//! painting and saving all happen here, never in the UI. When idle, it lays out and paints the
//! pages around the one shown, so that turning to them only swaps a picture.
//!
//! A book is a strip of tiles: a chapter's columns, or a PDF's pages. A screen shows as many as
//! fit side by side, so a chapter can start beside the end of the last, as in Readest. A jump
//! starts the screen at its target.

use crate::{
    speech::roles::Names,
    fonts,
    Result,
    cfi::{self, Place},
    epub::{Book, TocItem},
    ink::Dot,
    library::{Config, Note, Open, now},
    pdf::{self, By, Last, Painter, Pdf, Text, take_out_paper},
    section::{Image, Link, Noted, Rect, Section, Wide},
    style::{self, Geometry, PageStyle},
    xpointer::Layout,
};
use blitz_dom::FontContext;
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet, VecDeque},
    ops::Range,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, mpsc},
    thread,
    time::{Duration, Instant},
};

mod alone;
mod anchors;
mod aloud;
mod count;
mod ink;
mod media;
mod note;
mod painting;
mod spread;
mod thumbs;
mod timed;
mod translated;
mod upright;

pub use painting::given_up;
pub use alone::{Alone, Flash, Flashes, From as FlashFrom};
pub use aloud::{Aloud, Heard, Timer, Voicing};
pub use ink::{NARROWEST, Picked, Unfolded, Width};
pub use media::{Look, Picture, Table};
pub use note::Popup;

pub enum Ask {
    /// Read the PDF through its generated EPUB spine, or return to the printed pages.
    Reflow(Option<pdf::reflow::Options>),
    /// Reload the affected view after a model download or rebuild. Clearing
    /// returns to the source so opening the page won't immediately save it again.
    ReflowChanged { quality: pdf::reflow::Quality, cleared: bool },
    Style(Box<PageStyle>),
    /// Screens on (1) or back (-1).
    Turn(isize),
    /// So many pages on or back, which is no jump. Of a PDF that is scrolled each begins at the window's top.
    Pages(isize),
    /// The screen after the one shown (1), or before it (-1), for a finger that pulls it into sight.
    Peek(isize),
    /// All highlights go.
    ClearNotes,
    /// Notes of another copy of the book, or of another app.
    TakeIn(Box<crate::passing::Incoming>),
    /// The page is made anew.
    Reload,
    /// About a picture or a table by itself.
    Look(Look),
    /// How many seconds a page of this book takes the reader, as a rule.
    Usual(Option<f64>),
    /// A paragraph by itself; None when that ends.
    Alone(Option<Alone>),
    /// About words that are flashed one by one.
    Flash(Flashes),
    /// These names are underlined wherever the book has them.
    Names(Vec<String>),
    /// What the book's notebook says now; and what is selected goes there.
    Notebook(String),
    Excerpt,
    /// Where it is, for KOReader's sync server; where another app was; and to go there.
    KoWhere,
    KoRemote(crate::kosync::Progress),
    KoGo(crate::kosync::Progress),
    /// The end of what is selected goes on by a letter or a word, or back.
    Extend { back: bool, word: bool },
    /// To a match of Vim's find, which is selected.
    Find(Spot),
    /// A key of Vim's visual mode: the end of what is selected goes on by that.
    Motion(char),
    /// To the start of the next chapter, or of this one or the one before.
    Section(isize),
    /// A contents entry.
    Contents(usize),
    /// What comes next is a jump from here; and that was it.
    Leaves,
    Jumped,
    /// The reader looks at another window: how long the page takes them is not known.
    LooksAway,
    /// Small pictures of these pages, from 0, which are kept in this folder. Those asked for before are no longer wanted.
    Thumbs(PathBuf, Vec<usize>),
    Go(Spot),
    /// So far into a chapter or a page, 0 to 1: a book beside this one went there. That is no jump.
    Along(usize, f64),
    /// It is open twice, and this is the second: where it is isn't kept. It goes on from here, or from where it is.
    Aside(Option<String>),
    /// What a search found, each with its chapter: it is marked on all pages, until there is nothing.
    Results(Arc<Vec<(usize, Vec<Spot>)>>),
    /// 0 to 1 through the book.
    Fraction(f64),
    /// A bookmark reached in the same history gesture as a fractional drag.
    ScrubBookmark(String),
    /// A page number, from 1.
    Number(u64),
    /// Back from a jump, and there again.
    Back,
    Forward,
    /// A PDF larger than the window: moves over it.
    Scroll(f32, f32),
    /// A table that is wider than the page: its section, which it is there, and how far it goes on.
    Slide(usize, usize, (f32, f32)),
    /// To so far from the strip's start.
    ScrollTo(f32),
    /// A PDF's size, 1 where it fits the window. What was at the first of these points is then at the other.
    Zoom(f32, Option<[(f32, f32); 2]>),
    /// Two fingers zoom it, or no more: until then a page has what is around the window, too.
    Spread(bool),
    /// For what this voice is to be tried with.
    Sample(String),
    /// The mouse is pressed, once, twice or three times: what is dragged over from here on is selected by letters, words
    /// or paragraphs. With Shift (`on`) what is selected goes on to here.
    Press { at: (f32, f32), by: By, on: bool },
    /// And moved, with its button down.
    Pull(f32, f32),
    SelectWord(f32, f32),
    /// The text of this highlight is selected.
    SelectMark(String),
    /// A finger rests on a point: the word there is selected, or a picture is seen by itself, or what to do with it is offered.
    Hold(f32, f32),
    /// The end of what is selected (or its start), or of this highlight, is pulled to a point: over whole words when a
    /// finger still rests from selecting the first, on whichever side. `done` once it is let go of.
    Stretch { id: Option<String>, end: bool, to: (f32, f32), words: bool, done: bool },
    /// A turn that what is selected goes on over.
    TurnSelecting(isize),
    Deselect,
    Tap(f32, f32),
    /// The pointer is here, with nothing pressed.
    Point(f32, f32),
    /// Of the note over the page: closes it, moves it, goes back to the one it was opened from, or
    /// to where it is in the book.
    CloseNote,
    ScrollNote(f32),
    NoteBack,
    GoToNote,
    /// Highlights the selection, in a style and color, with a note or none.
    Highlight(String, String, String),
    /// Changes a highlight's style and color, or its note.
    Restyle(String, String, String),
    /// There are other hints over words now: the chapters are laid out with them.
    Hints,
    /// To be wherever its text is in the book, or no more.
    Global(String),
    /// A bookmark's words are what it is called.
    Annotate(String, String),
    Remove(Vec<String>),
    /// Another color for these, in the style that each has.
    Recolor(Vec<String>, String),
    /// Bookmarks the page, or takes its bookmark off.
    Bookmark,
    /// The pen is taken up, or put down.
    Pen(bool),
    /// A line drawn on the page: its dots, whether a marker drew it, in which color, and how many px broad.
    Draw(Vec<Dot>, bool, String, f64),
    /// Takes away the lines that this way comes within so many px of.
    Erase(Vec<Dot>, f64),
    UndoInk,
    RedoInk,
    /// Picks the lines in a box, or none; and gives them a color, or takes them away.
    PickInk(Option<Rect>),
    /// How wide the note in the margin is to be that is picked, and whether that is the end of it.
    WidenNote(f32, bool),
    ColorInk(String),
    RemoveInk,
    /// Read Aloud: begins it, or changes how it goes on.
    Aloud(Aloud),
    /// Another device's place in the book, further on than this one was when it was asked for.
    Synced(Box<Config>),
    /// The sync thread adopted a newer position while restoring. Only follow
    /// if this is still the current reading time when the message arrives.
    RestoreSynced(u64),
    SyncedFraction(f64),
    /// Notes came from the cloud.
    NotesChanged,
    /// These paragraphs were translated, which `bilingual` knows of by now; or not, as that failed.
    Translated(Vec<String>, bool),
}

pub use thumbs::Sheets;

/// Somewhere in a book.
#[derive(Clone, Debug, PartialEq)]
pub enum Spot {
    Cfi(String),
    /// In a PDF: a page and a part of its text.
    Letters(usize, Range<usize>),
    /// A note, by its id.
    Note(String),
}

/// What the pointer is on.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Under {
    #[default]
    Nothing,
    Text,
    Link,
}

pub enum Tell<P> {
    /// `printed`: it says itself where the pages of the printed book are.
    Opened { contents: Vec<TocItem>, sheets: Option<Sheets>, printed: bool, languages: Vec<String>, narrated: bool, sections: usize },
    /// A page as a small picture.
    Thumb(usize, P),
    /// The page number of each contents entry, and how far through the book chapters start.
    Numbers { contents: Vec<u64>, ticks: Vec<f64> },
    /// About what these will be, at once: so there is room for them.
    Guesses(Vec<u64>),
    /// A foreground request is waiting for a reflowed page, independently of prefetch.
    Reflowing(bool),
    Page(Box<Page<P>>),
    /// None where the book ends.
    Peek(isize, Option<Box<Page<P>>>),
    /// The strip is to be moved this far, in a while: a turn, where those are animated.
    Glide(f32),
    /// A picture or a table is to be seen by itself.
    Picture(Box<Picture<P>>),
    Table(Table<P>),
    /// A tap on what is drawn: a note that is folded opens, and anything else can be drawn on.
    Ink(Option<Box<Unfolded<P>>>),
    /// The file of the picture at a point.
    PictureFile { file: Arc<Vec<u8>>, kind: &'static str, at: (f32, f32) },
    /// A click on a picture that takes up the page: in the middle it opens that, and at the sides it turns the page.
    Full(f32, f32),
    /// Pages were read, for so long.
    Read(Vec<crate::stats::Read>),
    /// The paragraph that is seen by itself, which it is in its chapter, and of how many.
    Alone { parts: Vec<P>, height: f32, at: usize, of: usize },
    /// The words of a chapter, and the first to flash. None at the book's end.
    Flashes { words: Vec<Flash>, at: usize },
    /// The voice is at this one of them.
    Flashed(usize),
    /// A place as KOReader has it, and how far through the book.
    KoWhere(String, f64),
    /// Where another app was: whether the place was found, its page and the one shown, of so many; whether that is newer than
    /// the place here, and nothing was read here yet.
    KoRemote { remote: Box<crate::kosync::Progress>, found: bool, there: u64, own: u64, all: u64, newer: bool, fresh: bool },
    /// The page's first sentences and their language, for a voice to be tried with.
    Sample { voice: String, text: String, lang: String },
    Selection(Option<Selection>),
    /// What is selected is to be looked up.
    LookUp,
    /// One of the names that are underlined was tapped, and is selected.
    LookUpName,
    /// The next page was asked for on the last one.
    AtEnd,
    /// A tap on this highlight.
    Highlight(String),
    /// A tap on nothing in particular, at this x.
    Blank(f32),
    /// The pointer came to be on something else.
    Under(Under),
    Web(String),
    /// Paragraphs to be translated.
    Untranslated(Vec<String>),
    /// All there are, for the lists of them.
    Notes(Vec<Note>),
    /// What is heard now is here on the page; and what is hidden until then, whether as a picture.
    Spoken(Vec<Rect>, Vec<(Rect, bool)>),
    /// How the reading aloud goes; none when it is over.
    Aloud(Option<Box<Heard>>),
    SleepEnded(Spot, Spot),
    /// The reader moved to this page of so many, or changed a note: there is something to sync.
    /// And the CFI of the first text there.
    /// And whether the last of the book is in sight: of two pages side by side, the first counts.
    Moved(f64, f64, String, bool, u64),
    /// A page was turned, or a strip scrolled: to so far into this chapter or page, 0 to 1.
    Went(usize, f64),
    /// The book went to where another device was.
    Synced,
    Failed(String),
}

/// The visible area of one book. This stays with the interrupted task, outside
/// its synced reading position. No text, rendered tiles or file paths are kept.
#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Viewport {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reflow: Option<pdf::reflow::Options>,
    section: usize,
    part: f64,
    zoom: f32,
    pan: (f32, f32),
    size: (f32, f32),
    // A screen can straddle two pages. The exact leading tile and scroll
    // offset disambiguate the start of the second from its first visible row.
    strip: Option<(At, f32)>,
}

#[derive(Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Resume {
    pub read_at: u64,
    pub viewport: Option<Viewport>,
}

#[derive(Clone)]
pub struct Page<P> {
    pub viewport: Viewport,
    /// The size used for this layout, which can trail rapid wheel input.
    pub font_size: f32,
    /// Reading timestamp of this frame, independent of pending sync messages.
    pub read_at: u64,
    pub tiles: Vec<Tile<P>>,
    /// As in Readest: 1500 bytes of a book, or this window's pages, or a PDF's page.
    pub number: u64,
    pub numbers: u64,
    /// The printed book's page, and how many it has.
    pub printed: Option<(String, u64)>,
    /// Pages and minutes left in the chapter, or of a PDF.
    pub left: (u64, u64),
    /// 0 to 1 through the book.
    pub progress: f64,
    /// The contents entry this page is under.
    pub contents: Option<usize>,
    pub highlights: Vec<Shown>,
    /// Where what is selected is now, and where it shows.
    pub selected: Option<(Vec<Rect>, Vec<Rect>, Vec<pdf::Shape>)>,
    /// The search result gone to, or all there are here; and the first and the last of those.
    pub found: Vec<Rect>,
    pub results: Option<(usize, usize)>,
    /// What a link led to, to be marked for a moment.
    pub reached: Vec<Rect>,
    /// What is read aloud.
    pub spoken: Vec<Rect>,
    /// What isn't read aloud yet, where that is to be hidden: text, and pictures (`true`).
    pub ahead: Vec<(Rect, bool)>,
    /// Where lines of text are, for a ruler to go by where there is one.
    pub columns: Vec<crate::ruler::Column>,
    /// Tables that scroll in place.
    pub wide: Vec<Wide>,
    /// The note over the page.
    pub note: Option<Popup<P>>,
    /// What is drawn on the page, and where that picture goes; and what is picked of it.
    pub ink: Vec<(P, Rect)>,
    pub picked: Option<Picked>,
    /// How many lines were drawn since the book was opened.
    pub drawn: u32,
    /// Where there is something to draw on, and whether what was drawn there can be undone, or done again.
    pub board: Rect,
    pub undoes: (bool, bool),
    pub bookmarked: bool,
    /// The notes of any kind that are for something on the screen, by their ids.
    pub noted: HashSet<String>,
    /// The contents entry `Back` leads to, if it leads anywhere.
    pub back: Option<Option<usize>>,
    pub can_go_forward: bool,
    /// How often the reader jumped so far, which they may want to undo.
    pub jumps: u32,
    /// The latest jump followed an in-book link, including a PDF destination.
    pub linked: bool,
    pub zoom: f32,
    /// Where the window starts in the page area, when the book is a strip to scroll through.
    pub strip: Option<f32>,
    /// That and how much the window shows of it; how far the strip is scrolled, and how long it is.
    pub strip_seen: Option<(f32, f32)>,
    /// The size of the window it was made for.
    pub size: (f32, f32),
    pub scrolls: Option<(f32, f32)>,
    /// The end of the book is seen.
    pub end: bool,
    /// How much of the page is out of the window across and down, and how much of that above it.
    pub beyond: (f32, f32),
    pub above: f32,
    /// And how much of it is to the left of what is seen.
    pub aside: f32,
    /// That strip goes from left to right.
    pub sideways: bool,
    /// It was turned to: from the page before it (1) or the one after (-1).
    pub turned: isize,
    /// Two pages are beside each other.
    pub spread: bool,
    /// The next page is to the left.
    pub rtl: bool,
    /// Its lines go down, the next to the left of the last.
    pub vertical: bool,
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
    /// How many times its own size it is shown, while fingers zoom it.
    pub ratio: f32,
    /// Where all of its picture is, of one that shows only a part of that.
    pub of: Option<Rect>,
}

/// Where a picture has a background of its own, of a PDF's page or a box in a chapter. What is
/// marked is under the letters, but over such a background, or it wouldn't be seen.
struct Covered {
    /// How wide the picture is at its own size, CSS px.
    wide: f32,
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
        Self { wide: rect_width, columns: width.div_ceil(STEP), step: STEP as f32 * rect_width / width.max(1) as f32, spots }
    }
}

impl<P> Tile<P> {
    /// Whether what is marked in this place (of the page area) goes over the picture.
    pub fn covers(&self, r: &Rect) -> bool {
        let c = &self.covered;
        let at = |v: f32| (v / c.step / self.ratio).round().max(0.0) as usize;
        let from = self.of.as_ref().unwrap_or(&self.rect);
        let (x, y) = (r.x - from.x, r.y - from.y);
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
    /// It is wherever its text is; and this is one of those places.
    pub global: bool,
    pub copy: bool,
    pub rects: Vec<Rect>,
}

impl Shown {
    fn of(note: &Note, rects: Vec<Rect>) -> Option<Self> {
        (!rects.is_empty()).then(|| Self {
            global: note.is_global(),
            copy: false,
            id: note.id.clone(),
            style: note.style.clone().unwrap_or_else(|| "highlight".into()),
            color: note.color.clone().unwrap_or_else(|| "yellow".into()),
            note: note.note.clone(),
            text: note.text.clone().unwrap_or_default(),
            rects,
        })
    }
}

#[derive(Clone, Debug)]
pub struct Selection {
    pub text: String,
    pub rects: Vec<Rect>,
    /// Where it shows as selected: a little on after the end of a line that it goes on from.
    pub lit: Vec<Rect>,
    /// On pages of a PDF it is one shape each instead.
    pub shapes: Vec<pdf::Shape>,
    /// In the note over the page.
    pub in_note: bool,
    /// What is before and after it.
    pub around: (String, String),
    /// The sentence it is in.
    pub sentence: String,
    /// Its place, but not in a PDF.
    pub cfi: String,
}

/// Opens the book at `path`, with its place and notes in `open`. `picture` turns pixels into what
/// the UI draws, and `tell` hands it news; both run on the book's thread, which ends when the
/// sender is dropped, or on that of its pages.
pub fn open<P: Clone + Send + 'static>(
    path: PathBuf,
    open: Open,
    style: PageStyle,
    picture: impl Fn(Image) -> P + Send + Sync + 'static,
    tell: impl Fn(Tell<P>) + Send + 'static,
) -> mpsc::Sender<Ask> {
    open_at(path, open, style, None, picture, tell)
}

/// As `open`, with a task's local viewport applied before painting the first page.
pub fn open_at<P: Clone + Send + 'static>(
    path: PathBuf,
    open: Open,
    style: PageStyle,
    resume: Option<Resume>,
    picture: impl Fn(Image) -> P + Send + Sync + 'static,
    tell: impl Fn(Tell<P>) + Send + 'static,
) -> mpsc::Sender<Ask> {
    let (sender, asks) = mpsc::channel();
    let run = move || {
        let run = || -> Result<()> {
            let pdf = if crate::formats::is_fixed(&path) { Some(Arc::new(crate::timed!(Pdf::open(&path)?, "opens the file"))) } else { None };
            thread::scope(|scope| {
                let painting = painting::Painting::new(scope, pdf.as_deref(), &picture);
                crate::timed!(Reader::new(pdf.as_ref(), path.clone().into(), painting, open, style, resume, &picture, &tell)?, "gets the first page").run(asks);
                Ok(())
            })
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

/// A section, and a tile in it.
type At = (usize, usize);
/// A part of a page to be painted, and where all of the page is.
type Piece = (At, Rect, (Rect, f32));

/// Between two pages of a PDF in a strip, CSS px.
const BETWEEN_PAGES: f32 = 8.0;
/// The id and the kind of the note that is a book's notebook.
pub const NOTEBOOK: &str = "notebook";
/// The id, and the style, of the names that are underlined.
pub const NAMED: &str = "xray-name";
/// How large the parts are that a page zoomed far in is painted in, pixels: as Google's viewer for Android has them.
const PART: f32 = 800.0;
/// From the last scroll to noting the place.
const SETTLED: Duration = Duration::from_millis(250);
/// A strip that is scrolled without a rest has its place noted every so often: an app that is ended meanwhile tells nobody.
const AT_LEAST: Duration = Duration::from_secs(5);
/// From the last new size or look to work for what comes next. While a window is pulled larger there is a new
/// one with every frame, which would wait for that work, and none of it would be used.
const SHAPED: Duration = Duration::from_millis(150);
/// Nor what comes next in a book that was just opened: until then its cover grows on the screen, for which a phone
/// has no time to lose.
const OPENED: Duration = Duration::from_millis(700);

enum Doc<'a> {
    Epub(Arc<Book>),
    Pdf { pdf: &'a Pdf, texts: HashMap<usize, Text> },
}

impl<'a> Doc<'a> {
    fn pdf(pdf: &'a Arc<Pdf>, reflow: Option<pdf::reflow::Options>, open: &Open, file: &std::path::Path) -> Self {
        match reflow {
            Some(options) => {
                let store = open.dir().and_then(|dir| pdf::plans::Store::open(dir, file, pdf.pages(), options).ok());
                Self::Epub(pdf::reflow::stored(pdf.clone(), options, store))
            }
            None => Self::Pdf { pdf, texts: HashMap::new() },
        }
    }

    /// The chapter or page that a place is in.
    fn section_of(&self, cfi: &str) -> Option<usize> {
        match self {
            Self::Epub(book) => book.section_of(cfi),
            Self::Pdf { .. } => cfi::section(cfi),
        }
    }
}

/// Part of the text.
#[derive(Clone, Debug, PartialEq)]
enum Part {
    Epub(usize, Place, Place),
    /// One selection spanning generated EPUB sections, in reading order.
    Sections(Vec<(usize, Place, Place)>),
    Pdf(usize, Range<usize>),
    /// Of more than one page of a PDF.
    Pages(Vec<(usize, Range<usize>)>),
    /// Of the note over the page.
    Note(Place, Place),
}

impl Part {
    fn sections(parts: Vec<(usize, Place, Place)>) -> Option<Self> {
        match parts.as_slice() {
            [] => None,
            &[(i, a, b)] => Some(Self::Epub(i, a, b)),
            _ => Some(Self::Sections(parts)),
        }
    }

    fn epub_ends(&self) -> Option<((usize, Place), (usize, Place))> {
        match self {
            Self::Epub(i, a, b) => Some(((*i, *a), (*i, *b))),
            Self::Sections(parts) => {
                let (&(i, a, _), &(j, _, b)) = (parts.first()?, parts.last()?);
                Some(((i, a), (j, b)))
            }
            _ => None,
        }
    }
}

/// Where the mouse was pressed to select from.
#[derive(Clone)]
struct Press {
    /// The word or paragraph there, or the gap between two letters.
    from: Part,
    by: By,
    /// In a PDF.
    last: Last,
}

/// A note as it is found in a chapter, and the tiles it is on.
struct Mark {
    id: String,
    part: Part,
    tiles: Range<usize>,
    /// The same text at another place than the note's.
    copy: bool,
}

/// A picture, where it has a background, and the paper under it.
type Painted<P> = (P, Arc<Covered>, Option<[u8; 3]>);

#[derive(Clone, Copy, PartialEq)]
enum Run {
    Slider,
    Results,
    Notes,
}

struct Reader<'a, P> {
    doc: Doc<'a>,
    source: Option<&'a Arc<Pdf>>,
    reflow: Option<pdf::reflow::Options>,
    pdf_position: Option<(String, usize, usize)>,
    painting: painting::Painting<P>,
    open: Open,
    // A sync can already have changed the shared config while this reader is
    // showing the previous page. Advance the displayed timestamp only on seek.
    read_at: u64,
    unsaved: bool,
    fonts: std::cell::OnceCell<FontContext>,
    style: PageStyle,
    /// What pages are made by: they are made again only when it changes.
    /// What the pages are laid out by, and what only colors them.
    look: (String, String),
    sections: HashMap<usize, Section>,
    pictures: HashMap<At, Painted<P>>,
    /// What of a PDF's pages is not margin, where those are trimmed.
    crops: RefCell<HashMap<usize, Rect>>,
    /// Notes found in the sections looked at so far.
    marks: HashMap<usize, Vec<Mark>>,
    names: Names,
    at: At,
    zoom: f32,
    /// How far a page larger than the window is moved over.
    over: (f32, f32),
    back: Vec<String>,
    forward: Vec<String>,
    jumps: u32,
    link_jump: u32,
    /// Which way the page about to be shown was turned to.
    turned: isize,
    /// The list the last jump was a step through, if it was: more of them in a row are one jump.
    run: Option<Run>,
    /// Whether the strip was scrolled, and where to isn't noted yet.
    moving: bool,
    /// The reader turned a page or scrolled, which a book beside this one isn't told yet.
    went: bool,
    /// The book is open twice: where this second one is.
    aside: Option<Option<String>>,
    /// Which way it was.
    upward: bool,
    selected: Option<Part>,
    press: Option<Press>,
    /// What is stretched, as it was before that.
    fixed: Option<Part>,
    /// The piece of a PDF's text where the end that is pulled was last.
    dragged: Option<usize>,
    found: Option<Part>,
    /// All that a search found, and where those of a chapter are in it.
    results: Arc<Vec<(usize, Vec<Spot>)>>,
    results_in: HashMap<usize, Vec<(usize, Part, Range<usize>)>>,
    reached: Option<Part>,
    spoken: Option<Part>,
    /// Up to where it has been read aloud, where the rest is hidden.
    heard_to: Option<(usize, crate::speech::text::At)>,
    skips: crate::speech::skips::Skips,
    cast: Arc<crate::speech::roles::Cast>,
    /// The book is read by its own narrator, from this file.
    narrates: bool,
    paired: Option<Arc<crate::speech::paired::Pairing>>,
    file: Arc<PathBuf>,
    aloud: Option<aloud::Reading>,
    alone: alone::State,
    timed: timed::Timed,
    /// The picture that is seen by itself: of which chapter, and which.
    looked_at: Option<(usize, blitz_dom::NodeId)>,
    ko_layout: std::cell::OnceCell<Rc<Layout>>,
    /// The sentence where flashing words was ended.
    ended: Option<Part>,
    over_page: Option<note::Over<P>>,
    beside: translated::Beside,
    under: Under,
    shown: Vec<Shown>,
    ink: ink::Drawing,
    inks: Vec<ink::Sheet<P>>,
    wide: spread::Spread,
    numbered: bool,
    /// Where the contents entries are: chapter and part of it, and Readest's page number.
    parts_of_contents: Vec<(usize, f64)>,
    places_of_contents: Vec<u64>,
    screens: count::Screens,
    /// The last wheel turn at the end of a chapter that is scrolled by itself.
    pulled: Option<Instant>,
    /// The small pictures that are wanted, and where they are kept.
    thumbs: (PathBuf, VecDeque<usize>),
    /// The book itself has its lines go down.
    vertical: bool,
    picture: &'a dyn Fn(Image) -> P,
    tell: &'a dyn Fn(Tell<P>),
}

impl<'a, P: Clone> Reader<'a, P> {
    #[allow(clippy::too_many_arguments)]
    fn new(source: Option<&'a Arc<Pdf>>, file: Arc<PathBuf>, painting: painting::Painting<P>, open: Open, style: PageStyle, resume: Option<Resume>, picture: &'a dyn Fn(Image) -> P, tell: &'a dyn Fn(Tell<P>)) -> Result<Self> {
        let reflow = resume.and_then(|r| r.viewport?.reflow).filter(|_| source.is_some_and(|p| !p.is_comic()));
        let doc = match source {
            Some(pdf) => Doc::pdf(pdf, reflow, &open, &file),
            None => Doc::Epub(Arc::new(crate::timed!(Book::open(&file)?, "opens the file"))),
        };
        tell(Self::opened(&doc, &style));
        // Fixed pages paint without the text layout fonts. Reflow asks for them on first use.
        let fonts = std::cell::OnceCell::new();
        let vertical = source.is_none() && matches!(&doc, Doc::Epub(book) if crate::timed!(Section::vertical(book, &style, fonts.get_or_init(|| fonts::of(&style.settings))), "looks which way the lines go"));
        let style = Self::laid(&doc, vertical, style);
        let look = Self::look(&doc, &style);
        let zoom = if matches!(doc, Doc::Pdf { .. }) { (style.settings.zoom_level / 100.0).clamp(0.5, 5.0) } else { 1.0 };
        let mut reader = Self {
            doc, source, reflow, pdf_position: None, file, narrates: false, paired: None, painting, open, read_at: 0, unsaved: false, fonts, style, look, sections: HashMap::new(), pictures: HashMap::new(), crops: Default::default(),
            marks: HashMap::new(), names: Names::default(), at: (0, 0), zoom, over: (0.0, 0.0), back: Vec::new(), forward: Vec::new(), jumps: 0, link_jump: 0, turned: 0,
            run: None, moving: false, went: false, aside: None, upward: false, selected: None, press: None, fixed: None, dragged: None, found: None, results: Arc::default(), results_in: HashMap::new(), reached: None, spoken: None, heard_to: None, skips: Default::default(), cast: Default::default(), aloud: None, alone: Default::default(), timed: Default::default(), looked_at: None, ko_layout: Default::default(), beside: Default::default(), ended: None, over_page: None, under: Under::Nothing, shown: Vec::new(), ink: Default::default(), inks: Vec::new(), wide: Default::default(), numbered: false,
            parts_of_contents: Vec::new(), places_of_contents: Vec::new(), screens: Default::default(), pulled: None, thumbs: Default::default(), vertical, picture, tell,
        };
        let (location, read_at) = {
            let config = reader.open.config();
            reader.pdf_position = config.sync.pdf_position.clone();
            (config.location.clone(), config.reading_time())
        };
        reader.read_at = read_at;
        // Opening a task or using its CFI fallback leaves updated_at untouched.
        let restored = match resume.filter(|s| s.read_at >= read_at).and_then(|s| s.viewport) {
            Some(view) => reader.restore_view(view)?,
            None => false,
        };
        if !restored && let Some(location) = location {
            reader.go_to_cfi(&location)?;
        }
        // A saved zoom describes scale, not a deliberate pan to the left edge.
        // An interrupted task already has an exact viewport, including its pan.
        if !restored && reader.fixed() && reader.zoom > 1. && !reader.sideways() {
            reader.over.0 = reader.beyond(false)?.max(0.) / 2.;
        }
        reader.show()?;
        reader.tell_notes();
        Ok(reader)
    }

    /// A vertical book's page lies on its side.
    fn laid(doc: &Doc, vertical: bool, style: PageStyle) -> PageStyle {
        let Doc::Epub(book) = doc else { return style };
        let vertical = match style.settings.writing_mode.as_str() {
            "auto" => vertical,
            mode => mode.starts_with("vertical"),
        };
        if !vertical {
            return style;
        }
        let s = &style.settings;
        // As in a printed one, in a window that is wider than high; but not where the book has its pages go the other way.
        let beside = !s.scrolled && style.width > style.height && s.max_column_count > 1 && book.rtl != Some(false);
        PageStyle { vertical: true, beside, width: style.height, height: style.width, ..style }
    }

    fn say(&self, tell: Tell<P>) {
        (self.tell)(if self.style.vertical { tell.upright(self.style.height) } else { tell });
    }

    /// The x on the screen of a point of the page.
    fn across(&self, x: f32, y: f32) -> f32 {
        if self.style.vertical { self.style.height - y } else { x }
    }

    fn opened(doc: &Doc, style: &PageStyle) -> Tell<P> {
        match doc {
            Doc::Epub(book) => {
                let mut contents = book.toc.clone();
                let way = &style.settings.convert_chinese_variant;
                contents.iter_mut().filter(|_| way != "none").for_each(|t| t.label = crate::chinese::convert(&t.label, way));
                Tell::Opened { contents, sheets: None, printed: !book.pages.is_empty(), languages: book.metadata.languages.clone(), narrated: book.has_narrator(), sections: book.spine.len() }
            }
            Doc::Pdf { pdf, .. } => Tell::Opened { contents: pdf.toc.clone(), sheets: Some(Sheets::of(pdf)), printed: true, languages: Vec::new(), narrated: false, sections: pdf.pages() },
        }
    }

    fn run(&mut self, asks: mpsc::Receiver<Ask>) {
        self.guess_contents();
        let (mut queue, mut last, mut shaped, mut kept) = (VecDeque::new(), Instant::now(), Instant::now() + OPENED, Instant::now());
        loop {
            if let Err(e) = self.hear() {
                self.aloud = None;
                self.say(Tell::Failed(e));
                self.say(Tell::Aloud(None));
            }
            queue.extend(asks.try_iter());
            if !self.moving {
                kept = Instant::now();
            } else if kept.elapsed() > AT_LEAST {
                if let Err(e) = self.keep_place() {
                    self.say(Tell::Failed(e));
                }
                self.moving = true;
                kept = Instant::now();
            }
            if queue.is_empty() && matches!(self.collect(false), Ok(true)) && self.painting.missing && let Err(e) = self.pass() {
                self.say(Tell::Failed(e));
            }
            if let Err(e) = self.renew_chapters() {
                self.say(Tell::Failed(e));
            }
            let Some(ask) = queue.pop_front() else {
                // Nothing to do: save, then get ready what is next, one thing at a time; then wait.
                if let Err(e) = self.want_translations() {
                    self.say(Tell::Failed(e));
                }
                let changes = Some(shaped.saturating_duration_since(Instant::now())).filter(|left| !left.is_zero());
                if !crate::timed!(self.save(), "saves") && (changes.is_some() || !crate::timed!(self.paint_ahead(), "looks ahead") && !self.order_thumb() && !crate::timed!(self.number_contents(), "numbers the contents")) {
                    // A strip that lies still for a moment: this is the place to come back to.
                    let wait = if self.moving { SETTLED.saturating_sub(last.elapsed()) } else { Duration::MAX };
                    let wait = if self.aloud.is_some() { wait.min(aloud::LOOK) } else { wait }.min(self.reads_for()).min(changes.unwrap_or(Duration::MAX));
                    // ponytail: looked for, as nothing else could end a wait for the reader.
                    let wait = if self.painting.works() { wait.min(Duration::from_millis(2)) } else { wait };
                    match asks.recv_timeout(wait) {
                        Ok(ask) => queue.push_back(ask),
                        Err(mpsc::RecvTimeoutError::Timeout) if !self.moving || last.elapsed() < SETTLED => self.read_no_more(),
                        Err(mpsc::RecvTimeoutError::Timeout) => {
                            if let Err(e) = self.keep_place() {
                                self.say(Tell::Failed(e));
                            }
                        }
                        Err(mpsc::RecvTimeoutError::Disconnected) => break,
                    }
                }
                continue;
            };
            last = Instant::now();
            if matches!(ask, Ask::Style(_)) {
                shaped = shaped.max(last + SHAPED);
            }
            // Only the last of a run of window sizes, or of a drag's positions, matters.
            if let (Ask::Scroll(x, y), Some(Ask::Scroll(on_x, on_y))) = (&ask, queue.front_mut()) {
                (*on_x, *on_y) = (*on_x + x, *on_y + y);
                continue;
            }
            if let (Ask::Slide(i, k, (x, y)), Some(Ask::Slide(j, l, on))) = (&ask, queue.front_mut()) && (&*j, &*l) == (i, k) {
                *on = (on.0 + x, on.1 + y);
                continue;
            }
            let superseded = queue.front().is_some_and(|next| {
                matches!(
                    (&ask, next),
                    (Ask::Style(_), Ask::Style(_)) | (Ask::Pull(..), Ask::Pull(..)) | (Ask::ScrollTo(_), Ask::ScrollTo(_)) | (Ask::Stretch { done: false, .. }, Ask::Stretch { .. }) | (Ask::Fraction(_) | Ask::ScrubBookmark(_), Ask::Fraction(_) | Ask::ScrubBookmark(_)) | (Ask::Point(..), Ask::Point(..))
                )
            });
            let ask = if self.style.vertical { ask.laid_down(self.style.height, self.zoom > 1.0) } else { ask };
            if superseded { continue }
            let preparing = matches!(ask, Ask::Reflow(Some(_))) || self.reflow.is_some() && matches!(ask,
                Ask::Number(_) | Ask::Fraction(_) | Ask::ScrubBookmark(_) | Ask::Contents(_) | Ask::Go(_) | Ask::Section(_) | Ask::ScrollTo(_)
                | Ask::Turn(_) | Ask::Pages(_) | Ask::Back | Ask::Forward | Ask::Tap(..) | Ask::Along(..));
            if preparing { self.say(Tell::Reflowing(true)); }
            let result = crate::timed!(self.answer(ask), "answers");
            if preparing { self.say(Tell::Reflowing(false)); }
            if let Err(e) = result {
                self.say(Tell::Failed(e));
            }
        }
        if self.moving {
            let _ = self.keep_place();
        }
        self.end_of_reading();
        self.save();
    }

    fn answer(&mut self, ask: Ask) -> Result<()> {
        if let Ask::Point(x, y) = ask {
            return self.point(x, y);
        }
        self.went |= matches!(ask, Ask::Turn(_) | Ask::Pages(_) | Ask::Scroll(..) | Ask::ScrollTo(_));
        if let Ask::Translated(texts, done) = &ask {
            self.translated(texts, *done);
            return Ok(());
        }
        let run = match &ask {
            Ask::Fraction(_) | Ask::ScrubBookmark(_) => Some(Run::Slider),
            Ask::Go(Spot::Note(_)) => Some(Run::Notes),
            Ask::Go(_) => Some(Run::Results),
            _ => None,
        };
        let goes_on = run.is_some() && self.run == run;
        self.run = run;
        match ask {
            Ask::Reflow(_) | Ask::ReflowChanged { .. } => {
                let Some(pdf) = self.source.filter(|pdf| !pdf.is_comic()) else { return Ok(()) };
                let options = match ask {
                    Ask::Reflow(options) if options != self.reflow => options,
                    Ask::ReflowChanged { quality, cleared } if self.reflow.is_some_and(|o| o.quality == quality) => {
                        if cleared { None } else { self.reflow }
                    }
                    _ => return Ok(()),
                };
                if self.moving {
                    self.keep_place()?;
                }
                let here = self.switch_position()?;
                if self.aloud.is_some() {
                    self.aloud(Aloud::Stop)?;
                }
                self.select(None)?;
                (self.press, self.fixed, self.dragged, self.reached) = (None, None, None, None);
                self.alone = Default::default();
                self.wide = Default::default();
                self.take_pen(false);
                self.doc = Doc::pdf(pdf, options, &self.open, &self.file);
                self.reflow = options;
                self.zoom = if self.fixed() { (self.style.settings.zoom_level / 100.).clamp(0.5, 5.) } else { 1. };
                self.say(Self::opened(&self.doc, &self.style));
                self.relayout(self.style.clone(), Some(here))
            }
            Ask::Style(style) => self.restyle(*style),
            Ask::Turn(by) => self.turn(by),
            Ask::Pages(by) => self.pages(by),
            Ask::Peek(by) => self.peek(by),
            Ask::Leaves => {
                self.remember();
                return Ok(());
            }
            Ask::Jumped => {
                self.jumps += 1;
                self.show()
            }
            Ask::Section(by) => {
                let (i, before) = self.stand()?;
                let to = match by {
                    1.. => (i + 1 < self.sections_of_book()).then_some(i + 1),
                    _ if before > 0.0 => Some(i),
                    _ => i.checked_sub(1),
                };
                let Some(to) = to else { return Ok(()) };
                self.go_to_place(to, None)?;
                self.moved()
            }
            Ask::LooksAway => {
                self.look_away();
                return Ok(());
            }
            Ask::Thumbs(folder, pages) => {
                self.thumbs = (folder, pages.into());
                return Ok(());
            }
            Ask::Contents(i) => {
                let Some(item) = self.toc().get(i).cloned() else { return Ok(()) };
                self.jump(item.section, item.fragment.as_deref())
            }
            Ask::ScrubBookmark(id) => self.visit(Spot::Note(id), goes_on),
            Ask::Go(spot) => self.visit(spot, goes_on),
            Ask::Along(section, part) => {
                self.went = false;
                if section >= self.sections_of_book() {
                    return Ok(());
                }
                self.go_to_part(section, part)?;
                self.moved()
            }
            Ask::Aside(place) => {
                self.aside = Some(self.location());
                if let Some(cfi) = place {
                    self.go_to_cfi(&cfi)?;
                }
                self.moved()
            }
            Ask::Results(results) => {
                (self.results, self.found) = (results, None);
                self.results_in.clear();
                self.show()
            }
            Ask::Fraction(fraction) => {
                self.jumps += 1;
                if !goes_on {
                    self.remember();
                }
                self.go_to_fraction(fraction)?;
                self.moved()
            }
            Ask::KoWhere => {
                let all = self.numbers().max(1);
                let progress = match &self.doc {
                    _ if self.reflow.is_some() => (self.stand()?.0 + 1).to_string(),
                    Doc::Pdf { .. } => (self.at.0 + 1).to_string(),
                    Doc::Epub(_) => {
                        let (section, place) = self.first_text()?;
                        let layout = self.layout();
                        place.and_then(|p| self.section(section).ok()?.pointer(&layout, p)).unwrap_or_else(|| format!("/body/DocFragment[{}]/body", section + 1))
                    }
                };
                let through = self.number()? as f64 / all as f64;
                self.say(Tell::KoWhere(progress, through));
                Ok(())
            }
            Ask::KoRemote(remote) => {
                let (here, over, all) = (self.at, self.over, self.numbers().max(1));
                let own = self.number()?;
                let found = self.go_to_ko(&remote)?;
                let there = self.number()?;
                (self.at, self.over) = (here, over);
                let (newer, fresh) = {
                    let config = self.open.config();
                    // What another device says is later than the last page turned here, not than the last setting. This one's
                    // own word always is later than its page.
                    let last = config.sync.turned_at.filter(|_| remote.device_id.as_ref().is_none_or(|id| *id != self.style.settings.kosync.device_id)).unwrap_or(config.updated_at);
                    (remote.timestamp.is_none_or(|t| t * 1000 > last), config.location.is_none())
                };
                self.say(Tell::KoRemote { remote: Box::new(remote), found, there, own, all, newer, fresh });
                Ok(())
            }
            Ask::KoGo(remote) => {
                self.jumps += 1;
                self.remember();
                self.go_to_ko(&remote)?;
                self.moved()
            }
            Ask::Number(n) => {
                self.jumps += 1;
                self.remember();
                self.go_to_number(n)?;
                self.moved()
            }
            Ask::Back => self.through_history(true),
            Ask::Forward => self.through_history(false),
            Ask::Scroll(x, y) => {
                let before = (self.at, self.over);
                let x = if self.sideways() && self.rtl() { -x } else { x };
                self.over.0 += if self.fixed() && self.style.settings.lock_horizontal_pan { 0.0 } else { x };
                if self.sideways() {
                    // The wheel goes along the strip, unless its pages are higher than the window.
                    let higher = self.beyond(true)? > 1.0;
                    self.over.0 = before.1.0 + if higher { y } else { 0.0 };
                    self.scroll(if higher || x.abs() >= y.abs() { x } else { y })?;
                } else if self.flows() {
                    self.scroll(y / self.text_scale())?;
                } else {
                    self.over.1 += y;
                }
                self.keep_over()?;
                if (self.at, self.over) == before {
                    // At the end of a chapter scrolled by itself: wheeling on, after letting go of it there, turns to the next.
                    let rested = self.pulled.replace(Instant::now()).is_some_and(|p| p.elapsed() > SETTLED);
                    return if self.by_chapter() && rested && y != 0.0 { self.turn_chapter(y > 0.0) } else { Ok(()) };
                }
                self.pulled = Some(Instant::now());
                self.moving |= self.flows();
                self.pass()
            }
            Ask::Slide(section, which, by) => {
                let Some(tiles) = self.sections.get_mut(&section).and_then(|s| s.slide(which, by)) else { return Ok(()) };
                self.pictures.retain(|k, _| k.0 != section || !tiles.contains(&k.1));
                self.show()
            }
            Ask::Sample(voice) => self.sample(voice),
            Ask::Spread(on) => {
                self.wide = spread::Spread { on: on && self.fixed(), ..Default::default() };
                self.pass()
            }
            // Magnify the existing layout, keeping the same point under the fingers.
            Ask::Zoom(zoom, held) if !self.fixed() => {
                let zoom = zoom.clamp(1.0, 5.0);
                if let Some([(x, y), (tx, ty)]) = held {
                    let by = zoom / self.zoom;
                    self.over.0 = (x + self.over.0) * by - tx;
                    if self.flows() {
                        let top = self.window().0;
                        self.over.1 += (y - top) / self.zoom - (ty - top) / zoom;
                    } else {
                        self.over.1 = (y + self.over.1) * by - ty;
                    }
                }
                self.zoom = zoom;
                self.keep_over()?;
                self.show()
            }
            Ask::Zoom(zoom, held) => {
                let zoom = zoom.clamp(0.5, 5.0);
                let by = zoom / self.zoom;
                let screen = self.screen(self.at)?;
                let corner = self.places(&screen).first().map(|p| self.cropped(screen[0], p));
                self.paint_larger();
                (self.zoom, self.wide) = (zoom, Default::default());
                self.over.1 *= by;
                if let (Some([(x, y), to]), Some(corner)) = (held, corner) {
                    if self.sideways() {
                        // In a horizontal strip over.0 is the vertical pan. The strip starts on the right in RTL.
                        self.over.0 = by * (y - corner.y) - to.1;
                        let along = |x: f32| if self.rtl() { self.style.width - x } else { x };
                        self.scroll(by * along(x) - along(to.0))?;
                    } else if self.flows() {
                        self.over.0 = by * (x - corner.x) - to.0;
                        let top = self.window().0;
                        self.scroll(by * (y - top) - (to.1 - top))?;
                    } else {
                        self.over.0 = by * (x - corner.x) - to.0;
                        // The pan is relative to the page area, but both fingers are in window coordinates.
                        self.over.1 = self.pdf_header() + by * (y - corner.y) - to.1;
                    }
                }
                self.keep_over()?;
                self.show()
            }
            Ask::Press { at, on: true, .. } if self.press.is_some() => self.pull(at),
            Ask::Press { at, by, .. } => self.press(at, by),
            Ask::Pull(x, y) => self.pull((x, y)),
            Ask::SelectWord(x, y) if self.over_page.is_some() => {
                let word = self.over_page.as_mut().and_then(|over| over.word_at(x, y));
                self.select(word.map(|(a, b)| Part::Note(a, b)))
            }
            Ask::SelectWord(x, y) => {
                let word = self.word_at(x, y)?;
                self.select(word)
            }
            Ask::SelectMark(id) => {
                let part = self.part_of(&id)?;
                // The original words may have been joined across a printed page break.
                let text = if matches!(part, Some(Part::Pages(_))) {
                    self.open.config().booknotes.iter().find(|n| n.id == id).and_then(|n| n.text.clone())
                } else { None };
                self.select_text(part, text)
            }
            Ask::Hold(x, y) => {
                // Between two lines it is at the nearer one.
                for aside in [0.0, -8.0, 8.0] {
                    self.answer(Ask::SelectWord(x, y + aside))?;
                    if self.selected.is_some() || self.over_page.is_some() {
                        return Ok(());
                    }
                }
                self.look_at(if self.style.settings.image_viewer_gesture == "longPress" { Look::At(x, y) } else { Look::File(x, y) })
            }
            Ask::Stretch { id, end, to, words, done } => self.stretch(id, end, to, words, done),
            Ask::TurnSelecting(by) => {
                let kept = self.selected.take();
                self.turn(by)?;
                if kept.is_some() { self.select(kept) } else { Ok(()) }
            }
            Ask::Extend { back, word } => {
                let part = if let Some((start, (i, b))) = self.selected.as_ref().and_then(Part::epub_ends) {
                    let Some(to) = self.step_selection(i, b, back, word)? else { return Ok(()) };
                    self.between_sections(start, to)?
                } else if let Some(Part::Pdf(i, r)) = self.selected.clone() {
                    crate::section::step(&self.text(i).content, r.end, back, word).filter(|&end| end > r.start).map(|end| Part::Pdf(i, r.start..end))
                } else {
                    None
                };
                if part.is_some() { self.select(part) } else { Ok(()) }
            }
            Ask::Find(spot) => {
                self.jumps += 1;
                self.remember();
                self.go(&spot)?;
                self.selected = self.found.take();
                self.moved()?;
                self.select(self.selected.clone())
            }
            Ask::Motion(key) => self.motion(key),
            Ask::Deselect => self.select(None),
            Ask::Tap(x, y) if self.over_page.is_some() => self.tap_note(x, y),
            Ask::Tap(x, y) => self.tap(x, y),
            Ask::Point(..) | Ask::Translated(..) => Ok(()),
            Ask::Hints => {
                self.beside.stale = self.sections.keys().copied().collect();
                Ok(())
            }
            Ask::Names(names) => {
                self.names = Names::of(names.iter().map(|n| (n.as_str(), 0)));
                self.marks.clear();
                self.show()
            }
            Ask::CloseNote => self.close_note(),
            Ask::ScrollTo(to) if let Some((pages, room)) = self.reflow_strip() => {
                // Seek straight to the requested sheet without laying out the intervening ones.
                let position = (to / room).clamp(0., pages as f32);
                let page = (position as usize).min(pages - 1);
                let mut part = position - page as f32;
                if page + 1 == pages {
                    let length = self.section(page)?.strip().0.max(1.);
                    part *= (length - room / self.zoom).max(0.) / length;
                }
                self.go_to_part(page, f64::from(part))?;
                self.moving = true;
                self.show()
            }
            Ask::ScrollTo(to) => match self.scrolled()? {
                Some((at, _)) => self.answer(if self.sideways() { Ask::Scroll(if self.rtl() { at - to } else { to - at }, 0.0) } else { Ask::Scroll(0.0, to - at) }),
                None => Ok(()),
            },
            Ask::ScrollNote(by) => self.scroll_note(by),
            Ask::NoteBack => self.note_back(),
            Ask::GoToNote => self.go_to_note(),
            Ask::Highlight(style, color, note) => self.highlight(style, color, note),
            Ask::Global(id) => self.change(&[id], |n| {
                let on = n.is_global();
                n.rest.insert("global".into(), (!on).into());
            }),
            Ask::Restyle(id, style, color) => self.change(&[id], |n| (n.style, n.color) = (Some(style.clone()), Some(color.clone()))),
            Ask::Annotate(id, text) => self.change(&[id], |n| if n.kind == "bookmark" { n.text = Some(text.clone()) } else { n.note = text.clone() }),
            Ask::Remove(ids) => self.change(&ids, Note::delete),
            Ask::Recolor(ids, color) => self.change(&ids, |n| if n.style.is_some() { n.color = Some(color.clone()) }),
            Ask::Bookmark => self.bookmark(),
            Ask::Notebook(text) => self.write_notebook(text),
            Ask::Excerpt => self.excerpt(),
            Ask::Look(ask) => self.look_at(ask),
            Ask::Usual(usual) => {
                self.timed.usual = usual;
                if self.numbered { self.show() } else { Ok(()) }
            }
            Ask::Alone(Some(ask)) => self.alone(ask),
            Ask::Alone(None) => {
                self.alone = Default::default();
                Ok(())
            }
            Ask::Flash(ask) => self.flash(ask),
            Ask::ClearNotes => {
                self.open.config().booknotes.iter_mut().filter(|n| n.kind == "annotation" && n.is_shown()).for_each(Note::delete);
                self.noted()
            }
            Ask::TakeIn(incoming) => {
                crate::passing::merge(&mut self.open.config().booknotes, incoming.notes);
                self.noted()
            }
            Ask::Reload => {
                self.look.0.clear();
                self.restyle(self.style.clone())
            }
            // A pen gesture may still be queued when the original PDF switches to reflow.
            Ask::Pen(_) | Ask::Draw(..) | Ask::Erase(..) | Ask::UndoInk | Ask::RedoInk | Ask::PickInk(_)
            | Ask::WidenNote(..) | Ask::ColorInk(_) | Ask::RemoveInk if self.reflow.is_some() => self.show(),
            Ask::Draw(dots, marker, color, width) => self.draw(dots, marker, color, width),
            Ask::Erase(way, radius) => self.erase(&way, radius),
            Ask::UndoInk => self.redo_ink(false),
            Ask::RedoInk => self.redo_ink(true),
            Ask::Pen(on) => {
                self.take_pen(on);
                self.show()
            }
            Ask::WidenNote(px, done) => self.widen_note(px, done),
            Ask::PickInk(room) => self.pick_ink(room),
            Ask::ColorInk(color) => self.color_picked(&color),
            Ask::Aloud(ask) => self.aloud(ask),
            Ask::RemoveInk => self.remove_picked(),
            Ask::RestoreSynced(at) => {
                let location = {
                    let config = self.open.config();
                    if self.moving || config.reading_time() != at {
                        return Ok(());
                    }
                    config.location.clone()
                };
                let Some(location) = location else { return Ok(()) };
                // The config already points to the cloud position. Keep the
                // displayed passage in history without recording a page turn.
                if let Ok(here) = self.here() && here != location && self.back.last() != Some(&here) {
                    self.back.push(here);
                    self.forward.clear();
                }
                self.pdf_position = None;
                self.go_to_cfi(&location)?;
                self.read_at = at;
                self.selected = None;
                self.say(Tell::Synced);
                self.show()
            }
            Ask::Synced(theirs) => {
                let here = self.open.config().location.clone();
                let Some(location) = theirs.location.clone().filter(|l| crate::library::is_ahead(l, here.as_deref())) else { return Ok(()) };
                // Back leads here, but nobody asked to go: that is no jump.
                self.remember();
                self.pdf_position = None;
                self.go_to_cfi(&location)?;
                self.open.config().go(&theirs);
                self.read_at = theirs.updated_at;
                self.unsaved = true;
                self.selected = None;
                self.say(Tell::Synced);
                self.show()
            }
            Ask::SyncedFraction(fraction) => {
                self.remember();
                self.go_to_fraction(fraction)?;
                self.say(Tell::Synced);
                self.moved()
            }
            Ask::NotesChanged => {
                self.marks.clear();
        self.results_in.clear();
                self.forget_ink();
                self.tell_notes();
                self.show()
            }
        }
    }

    fn look(doc: &Doc, style: &PageStyle) -> (String, String) {
        let s = &style.settings;
        match doc {
            Doc::Epub(_) => {
                let g = Geometry::new(style);
                let sheet = style::sheet(style, &g);
                // What its pictures are drawn with is in no sheet.
                let colors = (style.vertical, style.paper, style.ink, s.invert_img_color_in_dark, s.override_color, s.transparent_image_background, s.remove_blank_lines, &s.ignore_publisher_fonts);
                let rules: Vec<_> = s.proofread_rules.iter().filter(|r| r.enabled && !r.only_for_tts).collect();
                let beside = (s.translation_enabled.then(|| s.translated_in()), &s.convert_chinese_variant, s.replace_quotation_marks, s.word_lens_enabled.then_some((s.word_lens_level.round() as u8, &s.word_lens_hint_lang)));
                (format!("{g:?} {beside:?} {} {} {} {} {} {colors:?} {rules:?} {sheet}", style.height, style.scale, style.dark, s.hyphenation, s.minimum_font_size), String::new())
            }
            Doc::Pdf { pdf, .. } => (
                format!(
                    "{} {} {} {} {} {} {} {} {} {} {} {} {} {} {}",
                    if pdf.is_comic() { 0.0 } else { Geometry::pdf_header(style) },
                    s.writing_mode, s.split_wide_pages, s.scrolled_direction, s.trim_p_d_f_margins, s.trim_comic_margins, s.webtoon_mode, style.width, style.height, style.scale, s.zoom_mode, s.spread_mode, s.keep_cover_spread, s.scrolled, s.scrolled_zoom_mode,
                ),
                format!("{} {:?}", s.contrast, (s.apply_theme_to_p_d_f.then_some((style.paper, style.ink)), style.dark && s.invert_img_color_in_dark)),
            ),
        }
    }

    fn restyle(&mut self, style: PageStyle) -> Result<()> {
        self.relayout(style, None)
    }

    fn relayout(&mut self, style: PageStyle, switched: Option<String>) -> Result<()> {
        // What is made anew may be one that lies already.
        let style = if style.vertical { PageStyle { vertical: false, beside: false, width: style.height, height: style.width, ..style } } else { style };
        let style = Self::laid(&self.doc, self.vertical, style);
        let look = Self::look(&self.doc, &style);
        self.numbered &= self.style.settings.stable_page_numbers == style.settings.stable_page_numbers;
        if self.style.settings.convert_chinese_variant != style.settings.convert_chinese_variant {
            self.say(Self::opened(&self.doc, &style));
        }
        self.style = style;
        if switched.is_none() && self.look == look {
            self.over_page = None;
            return self.show();
        }
        let moves = switched.is_some() || self.look.0 != look.0;
        self.look = look;
        if !moves {
            // The page stays as it is.
            self.paint_anew();
            return self.show();
        }
        if !self.fixed() && self.zoom > 1.0 {
            self.zoom = 1.0;
            self.over = (0.0, 0.0);
        }
        self.looked_at = None;
        self.fonts.take();
        self.screens = Default::default();
        self.numbered = false;
        self.forget_chapters(|_| false);
        self.beside = Default::default();
        (self.spoken, self.heard_to) = (None, None);
        if let Some(r) = &mut self.aloud {
            (r.stale, r.follows) = (true, true);
        }
        self.untie_ink();
        self.paint_anew();
        self.marks.clear();
        self.results_in.clear();
        (self.selected, self.found, self.over_page, self.ended) = (None, None, None, None);
        // From where the reader last went, not from this page: sizes tried on the way don't add up.
        let location = switched.or_else(|| self.location());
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

    fn fonts(&self) -> &FontContext {
        self.fonts.get_or_init(|| fonts::of(&self.style.settings))
    }

    fn section(&mut self, i: usize) -> Result<&mut Section> {
        if !self.sections.contains_key(&i) {
            self.wait_for_chapter(i)?;
        }
        let Doc::Epub(book) = &self.doc else { return Err("A PDF has no chapters".into()) };
        if !self.sections.contains_key(&i) {
            let section = Section::load(book, i, &self.style, self.fonts())?;
            self.sections.insert(i, section);
        }
        Ok(self.sections.get_mut(&i).unwrap())
    }

    fn text(&mut self, page: usize) -> &Text {
        let Doc::Pdf { pdf, texts, .. } = &mut self.doc else { unreachable!("only PDFs have a page's text") };
        if texts.len() > 32 {
            texts.retain(|&i, _| i.abs_diff(page) < 12);
        }
        texts.entry(page).or_insert_with(|| pdf.text(page))
    }

    fn tiles(&mut self, i: usize) -> Result<usize> {
        match &self.doc {
            Doc::Epub(_) => Ok(self.section(i)?.tiles()),
            Doc::Pdf { .. } => Ok(if self.halved(i) { 2 } else { 1 }),
        }
    }

    /// Whether PDF pages go in pairs.
    fn in_pairs(&self) -> bool {
        let s = &self.style.settings;
        s.spread_mode == "auto" && s.zoom_mode == "fit-page" && self.style.width > self.style.height && self.sections_of_book() > 1
    }

    /// The tiles a screen shows that starts at `at`.
    fn screen(&mut self, at: At) -> Result<Vec<At>> {
        if self.flows() {
            return self.strip(at, if at == self.at { self.over.1 } else { 0.0 });
        }
        if let Doc::Pdf { pdf, .. } = &self.doc {
            // The first page is the cover: it stands alone, and the others lie as they would in print.
            let shift = usize::from(self.style.settings.keep_cover_spread);
            if !self.in_pairs() {
                return Ok(vec![at]);
            }
            if self.halved(at.0) {
                return Ok(vec![(at.0, 0), (at.0, 1)]);
            }
            let first = (at.0 + shift) / 2 * 2 - shift.min(at.0);
            let pair = first..(first + 2).min(pdf.pages());
            if at.0 == 0 && shift == 1 || pair.clone().any(|i| self.halved(i)) {
                return Ok(vec![at]);
            }
            return Ok(pair.map(|i| (i, 0)).collect());
        }
        let mut out = vec![at];
        for _ in 1..Geometry::new(&self.style).columns {
            match self.after(*out.last().unwrap(), 1)? {
                // A page the book has begin anew begins the screen, as it would a sheet in print.
                Some(next) if !self.begins(next)? => out.push(next),
                _ => break,
            }
        }
        Ok(out)
    }

    fn begins(&mut self, (i, tile): At) -> Result<bool> {
        Ok(tile > 0 && self.section(i)?.begins(tile))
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
        let from = at;
        let mut at = at;
        for _ in 0..by.unsigned_abs() {
            let screen = self.screen(at)?;
            let to = if by > 0 {
                self.after(*screen.last().unwrap(), 1)?
            } else if matches!(self.doc, Doc::Pdf { .. }) {
                match self.after(screen[0], -1)? {
                    Some(before) if before != screen[0] => Some(self.screen(before)?[0]),
                    _ => None,
                }
            } else {
                let mut to = at;
                for k in 0..Geometry::new(&self.style).columns {
                    match self.after(to, -1)? {
                        Some(before) if before != to && (k == 0 || !self.begins(to)?) => to = before,
                        _ => break,
                    }
                }
                Some(to).filter(|to| *to != at)
            };
            // Of many it goes as far as there are any.
            let Some(to) = to else { return Ok(Some(at).filter(|at| *at != from)) };
            at = to;
        }
        Ok(Some(at))
    }

    fn fixed(&self) -> bool {
        matches!(self.doc, Doc::Pdf { .. })
    }

    /// Whether the book is a strip to scroll through. `at` is then the first tile to be seen, and
    /// `over` how much of it is gone past.
    fn flows(&self) -> bool {
        self.style.settings.scrolled
    }

    /// Whether the pages go from right to left: as the reader set it, or else as the book says, or its text.
    fn rtl(&self) -> bool {
        match self.style.settings.writing_mode.as_str() {
            _ if self.style.vertical => return true,
            "horizontal-tb" => return false,
            mode if mode.contains("rl") => return true,
            _ => {}
        }
        let said = match &self.doc {
            Doc::Epub(book) => book.rtl,
            Doc::Pdf { pdf, .. } => pdf.rtl(),
        };
        said.unwrap_or_else(|| self.sections.get(&self.at.0).is_some_and(|s| s.is_rtl()))
    }

    /// Whether a PDF's strip goes from left to right.
    fn sideways(&self) -> bool {
        self.flows() && matches!(self.doc, Doc::Pdf { .. }) && self.style.settings.scrolled_direction == "horizontal"
    }

    /// Whether each page of a strip has the window to itself.
    fn whole_pages(&self) -> bool {
        self.fixed() && self.style.settings.whole_pages()
    }

    /// Where a place starts and how long it is, along the strip.
    fn along(&self, r: &Rect) -> (f32, f32) {
        match self.sideways() {
            true if self.rtl() => (self.style.width - r.x - r.width, r.width),
            true => (r.x, r.width),
            false => (r.y, r.height),
        }
    }

    /// How much of the pages is out of the window, down or across.
    fn beyond(&mut self, down: bool) -> Result<f32> {
        if !self.fixed() {
            let side = if down { self.style.height } else { self.style.width };
            return Ok(side * (self.zoom - 1.0));
        }
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        let seen = screen.iter().zip(&places).map(|(at, p)| self.cropped(*at, p));
        let size = if self.flows() || down { seen.map(|r| if down { r.height } else { r.width }).fold(0.0, f32::max) } else { seen.map(|r| r.width).sum() };
        Ok(size - if down { self.style.height - self.pdf_header() } else { self.style.width })
    }

    fn pdf_header(&self) -> f32 {
        if matches!(self.doc, Doc::Pdf { pdf, .. } if !pdf.is_comic()) { Geometry::pdf_header(&self.style) } else { 0.0 }
    }

    /// Where the window on the strip starts in the page area, and how high it is; or how wide, where the strip goes sideways.
    fn window(&self) -> (f32, f32) {
        if self.sideways() {
            return (0.0, self.style.width);
        }
        if self.style.vertical {
            let g = Geometry::new(&self.style);
            return (g.top, g.high);
        }
        let s = &self.style.settings;
        let top = if self.fixed() { self.pdf_header() } else { Geometry::band(s) };
        (top, self.style.height - top - Geometry::band_below(s))
    }

    /// Whether each chapter is a strip of its own.
    fn by_chapter(&self) -> bool {
        self.flows() && self.style.settings.no_continuous_scroll && matches!(self.doc, Doc::Epub(_))
    }

    /// What follows a tile on its strip.
    fn next_on_strip(&mut self, at: At, by: isize) -> Result<Option<At>> {
        let next = self.after(at, by)?;
        Ok(next.filter(|n| n.0 == at.0 || !self.by_chapter()))
    }

    fn turn_chapter(&mut self, forward: bool) -> Result<()> {
        let to = if forward { Some(self.at.0 + 1).filter(|i| *i < self.sections_of_book()) } else { self.at.0.checked_sub(1) };
        let Some(to) = to else { return Ok(()) };
        self.pulled = None;
        // Back into a chapter is to its end.
        self.at = (to, if forward { 0 } else { self.tiles(to)? - 1 });
        self.over = (0.0, if forward { 0.0 } else { self.height_of(self.at)? });
        self.scroll(0.0)?;
        self.moved()
    }

    /// Between two pages of a strip.
    fn between(&self) -> f32 {
        if self.style.settings.webtoon_mode { 0.0 } else { BETWEEN_PAGES * self.zoom }
    }

    /// How large a page of a PDF is in a strip.
    fn strip_scale(&self, page: usize) -> f32 {
        let (crop, s) = (self.crop((page, 0)), &self.style);
        let (width, height) = (crop.width, crop.height);
        let wide = s.width / width;
        if self.sideways() {
            return self.zoom * s.height / height;
        }
        self.zoom * if s.settings.whole_pages() { wide.min(self.window().1 / height) } else { wide }
    }

    /// What of a PDF's page is shown, in points: all of it, or what isn't margin.
    fn crop(&self, (page, half): At) -> Rect {
        let whole = self.crop_of_page(page);
        if !self.splits() || whole.width <= whole.height {
            return whole;
        }
        let width = (whole.width / 2.0).ceil();
        let right = (half == 1) != self.rtl();
        Rect { x: if right { whole.x + whole.width - width } else { whole.x }, width, ..whole }
    }

    /// Whether wide pages are shown as two.
    fn splits(&self) -> bool {
        self.style.settings.split_wide_pages && self.fixed() && !self.sideways()
    }

    fn halved(&self, page: usize) -> bool {
        self.splits() && {
            // A tall page of which only something wide is left once it is trimmed stays whole.
            let Doc::Pdf { pdf, .. } = &self.doc else { return false };
            let (page_wide, whole) = (pdf.size(page), self.crop_of_page(page));
            page_wide.0 > page_wide.1 && whole.width > whole.height
        }
    }

    fn crop_of_page(&self, page: usize) -> Rect {
        let Doc::Pdf { pdf, .. } = &self.doc else { return Rect::default() };
        if !self.trims() {
            let (width, height) = pdf.size(page);
            return Rect { x: 0.0, y: 0.0, width, height };
        }
        *self.crops.borrow_mut().entry(page).or_insert_with(|| pdf.content(page))
    }

    /// The part shown of a page that is in this place.
    fn cropped(&self, at: At, (place, scale): &(Rect, f32)) -> Rect {
        if !self.trims() && !self.halved(at.0) {
            return *place;
        }
        let crop = self.crop(at);
        let snap = |v: f32| (v * self.style.scale).round() / self.style.scale;
        Rect { x: snap(place.x + crop.x * scale), y: snap(place.y + crop.y * scale), width: crop.width * scale, height: crop.height * scale }
    }

    // Text strips keep their vertical offsets in layout units so saved
    // positions survive temporary zoom. PDF strips already use screen pixels.
    fn text_scale(&self) -> f32 {
        if self.fixed() { 1.0 } else { self.zoom }
    }

    /// How much of the strip a tile takes.
    fn height_of(&mut self, at: At) -> Result<f32> {
        match &self.doc {
            Doc::Epub(_) => Ok(self.section(at.0)?.tile_height(at.1)),
            Doc::Pdf { .. } => {
                let crop = self.crop(at);
                let long = if self.sideways() { crop.width } else { crop.height } * self.strip_scale(at.0);
                // One that is to be seen whole has the window to itself.
                // After the last there is half as much room, as in Readest.
                let room = if at.0 + 1 == self.sections_of_book() && !(self.halved(at.0) && at.1 == 0) { self.between() / 2.0 } else { self.between() };
                Ok(if self.whole_pages() { long.max(self.window().1) } else { long } + room)
            }
        }
    }

    /// The tiles seen when the window starts `past` px into one.
    fn strip(&mut self, at: At, past: f32) -> Result<Vec<At>> {
        let room = self.window().1 / self.text_scale() + self.wide.past;
        let (mut out, mut end) = (vec![at], self.height_of(at)? - past);
        while end < room {
            let Some(next) = self.next_on_strip(*out.last().unwrap(), 1)? else { break };
            out.push(next);
            end += self.height_of(next)?;
        }
        Ok(out)
    }

    /// Moves the window on the strip, as far as there is something to see.
    fn scroll(&mut self, by: f32) -> Result<()> {
        self.scroll_on(by)?;
        // The end of the book stays at the end of the window.
        let room = self.window().1 / self.text_scale();
        let (mut at, mut left) = (self.at, self.height_of(self.at)? - self.over.1);
        while left < room {
            let Some(next) = self.next_on_strip(at, 1)? else { return self.scroll_on(left - room) };
            at = next;
            left += self.height_of(at)?;
        }
        Ok(())
    }

    fn scroll_on(&mut self, by: f32) -> Result<()> {
        self.upward = by < 0.0;
        let mut y = self.over.1 + by;
        while y < 0.0 {
            match self.next_on_strip(self.at, -1)? {
                Some(before) if before != self.at => {
                    self.at = before;
                    y += self.height_of(before)?;
                }
                _ => y = 0.0,
            }
        }
        loop {
            let height = self.height_of(self.at)?;
            if y < height {
                break;
            }
            let Some(next) = self.next_on_strip(self.at, 1)? else { break };
            self.at = next;
            y -= height;
        }
        self.over.1 = y;
        Ok(())
    }

    /// The chapter or page the reader is at, and how much of it is before what is seen: of a strip
    /// in px, else in tiles. In a strip it is the one in the middle of the window.
    fn stand(&mut self) -> Result<(usize, f32)> {
        if !self.flows() {
            return Ok((self.at.0, self.at.1 as f32));
        }
        let (top, room) = self.window();
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        let spans: Vec<_> = screen.iter().zip(&places).map(|(at, p)| self.along(&self.cropped(*at, p))).collect();
        let middle = top + room / 2.0;
        let k = if self.fixed() && !self.whole_pages() {
            // Readest assigns a gap under the midpoint to the page after it.
            spans.iter().position(|(start, size)| start + size > middle).unwrap_or(screen.len() - 1)
        } else {
            spans.iter().rposition(|(start, _)| *start <= middle).unwrap_or(0)
        };
        let (i, tile) = screen[k];
        let above = match tile {
            0 => 0.0,
            _ if matches!(self.doc, Doc::Epub(_)) => self.section(i)?.strip().1 * tile as f32,
            _ => self.height_of((i, 0))?,
        };
        Ok((i, (above + (top - spans[k].0) / self.text_scale()).max(0.0)))
    }

    /// The chapter or page the reader is at, and how much of it is before what is seen, 0 to 1.
    fn progress(&mut self) -> Result<(usize, f64)> {
        let (i, before) = self.stand()?;
        let all = match &self.doc {
            _ if !self.flows() => self.tiles(i)? as f32,
            Doc::Epub(_) => self.section(i)?.strip().0,
            Doc::Pdf { .. } => self.height_of_page(i)?,
        };
        Ok((i, f64::from(before / all).clamp(0.0, 1.0)))
    }

    fn height_of_page(&mut self, page: usize) -> Result<f32> {
        (0..self.tiles(page)?).map(|half| self.height_of((page, half))).sum()
    }

    // Every source sheet gets one window of scrollbar travel. The number of
    // generated chapters in memory changes as the reader prepares its neighbors.
    fn reflow_strip(&self) -> Option<(usize, f32)> {
        if self.reflow.is_none() || !self.flows() || self.by_chapter() { return None }
        let pages = self.sections_of_book();
        (pages > 1).then(|| (pages, self.window().1.max(1.)))
    }

    /// How far the strip is scrolled, and how long it is: all of a PDF's, and of a book the chapters around this one
    /// that are laid out, as in Readest.
    fn scrolled(&mut self) -> Result<Option<(f32, f32)>> {
        if !self.flows() {
            return Ok(None);
        }
        let here = self.at.0;
        if let Some((pages, room)) = self.reflow_strip() {
            let (length, tile) = self.section(here)?.strip();
            let travel = if here + 1 == pages { length - room / self.zoom } else { length };
            let before = tile * self.at.1 as f32 + self.over.1;
            let position = if self.at_end()? { pages as f32 } else { here as f32 + (before / travel.max(1.)).clamp(0., 1.) };
            return Ok(Some((position * room, (pages + 1) as f32 * room)));
        }
        let mut around = here..here + 1;
        match &self.doc {
            Doc::Pdf { pdf, .. } => around = 0..pdf.pages(),
            Doc::Epub(_) if !self.by_chapter() => {
                while around.start > 0 && self.sections.contains_key(&(around.start - 1)) {
                    around.start -= 1;
                }
                while self.sections.contains_key(&around.end) {
                    around.end += 1;
                }
            }
            Doc::Epub(_) => {}
        }
        // Where margins are cut off, a page has to be drawn to know them: those not seen yet are taken to be as this one.
        let trims = self.trims();
        let usual = if trims { self.height_of_page(here)? } else { 0.0 };
        let (mut at, mut of) = (self.over.1, 0.0);
        for i in around {
            if i == here {
                at += of + (0..self.at.1).map(|k| self.height_of((i, k))).sum::<Result<f32>>()?;
            }
            of += match &self.doc {
                Doc::Epub(_) => self.section(i)?.strip().0,
                Doc::Pdf { .. } if trims && !self.crops.borrow().contains_key(&i) => usual,
                Doc::Pdf { .. } => self.height_of_page(i)?,
            };
        }
        Ok(Some((at * self.text_scale(), of * self.text_scale())))
    }

    /// Whether the end of the book is seen.
    fn at_end(&mut self) -> Result<bool> {
        let screen = self.screen(self.at)?;
        if self.after(*screen.last().unwrap(), 1)?.is_some() {
            return Ok(false);
        }
        let last = *screen.last().unwrap();
        let end = self.places(&screen).last().map_or(0.0, |p| { let (from, size) = self.along(&self.cropped(last, p)); from + size });
        Ok(if self.flows() { end <= self.window().0 + self.window().1 + 2.0 } else { matches!(self.doc, Doc::Epub(_)) })
    }

    /// Goes to a place in a chapter: its page, or in a strip a little above it, as in Readest.
    fn go_to_place(&mut self, section: usize, place: Option<Place>) -> Result<()> {
        let flows = self.flows();
        let point = match place {
            // The start of a chapter's strip, with whatever room there is before its first words.
            Some(place) if flows && self.section(section)?.first_on(0, 0.0) == Some(place) => None,
            Some(place) => self.section(section)?.point_of_place(place),
            None => None,
        };
        self.go_to_point(section, point)
    }

    fn go_to_point(&mut self, section: usize, point: Option<(f32, f32)>) -> Result<()> {
        self.over = (0.0, 0.0);
        self.at = (section, 0);
        let Some(point) = point else { return if self.flows() { self.scroll(0.0) } else { Ok(()) } };
        if self.flows() {
            return self.scroll((point.1 - self.above()).max(0.0));
        }
        self.at.1 = self.section(section)?.tile_of(point);
        Ok(())
    }

    /// How much of a strip is seen before the place gone to.
    fn above(&self) -> f32 {
        3.0 + if self.style.vertical { Geometry::sides(&self.style.settings).0 } else { self.style.settings.margin_top_px }
    }

    /// How far a turn scrolls: a window, less the line that is cut off where it ends.
    fn window_of_lines(&mut self, forward: bool) -> Result<f32> {
        let (top, room) = self.window();
        let edge = if forward { top + room } else { top };
        let mut cut: Option<f32> = None;
        for k in 1..12 {
            let x = self.style.width * k as f32 / 12.0;
            let Some(((i, tile), across, down)) = self.tile_at(x, edge)? else { continue };
            if matches!(self.doc, Doc::Pdf { .. }) {
                break;
            }
            let Some(line) = self.section(i)?.line_at(tile, across, down) else { continue };
            let start = edge + (line.y - down) * self.zoom;
            let end = start + line.height * self.zoom;
            if start < edge - 1.0 && end > edge + 1.0 {
                cut = Some(if forward { cut.map_or(start, |c| c.min(start)) } else { cut.map_or(end, |c| c.max(end)) });
            }
        }
        let lines = cut.map_or(room, |cut| if forward { cut - top } else { top + room - cut });
        Ok(if lines > room / 2.0 { lines } else { room })
    }

    fn pages(&mut self, by: isize) -> Result<()> {
        if self.fixed() && self.flows() {
            let (i, last) = (self.stand()?.0, self.sections_of_book() - 1);
            let to = i.saturating_add_signed(by).min(last);
            if to == i && by > 0 {
                self.say(Tell::AtEnd);
            }
            self.go_to_place(to, None)?;
            return self.moved();
        }
        if by.abs() == 1 || self.flows() {
            return self.turn(by);
        }
        if let Some(to) = self.turned(self.at, by)? {
            (self.at, self.turned, self.over.1) = (to, by.signum(), 0.0);
            return self.moved();
        }
        if by > 0 {
            self.say(Tell::AtEnd);
        }
        Ok(())
    }

    fn turn(&mut self, by: isize) -> Result<()> {
        if self.whole_pages() && self.zoom <= 1.0 {
            self.upward = by < 0;
            match self.after(self.at, by)? {
                Some(to) => (self.at, self.over.1) = (to, 0.0),
                None if by > 0 => self.say(Tell::AtEnd),
                None => {}
            }
            return self.moved();
        }
        if self.flows() {
            if by > 0 && self.at_end()? {
                self.say(Tell::AtEnd);
            }
            let before = (self.at, self.over);
            let s = &self.style.settings;
            let kept = match &self.doc {
                Doc::Epub(_) => 0.0,
                // On ink nobody can drag a line that is cut at the edge into sight, so one is shown again. How high they are
                // the page doesn't say: a thirtieth of its width has room for one.
                Doc::Pdf { .. } if s.scrolling_overlap == 0.0 && s.is_eink && !self.sideways() => {
                    let at = self.stand()?.0;
                    (self.crop_of_page(at).width * self.strip_scale(at) / 30.0).round()
                }
                Doc::Pdf { .. } => s.scrolling_overlap,
            };
            let far = (self.window_of_lines(by > 0)? - kept).max(20.0);
            self.scroll(far * by as f32 / self.text_scale())?;
            if (self.at, self.over) == before {
                return if self.by_chapter() { self.turn_chapter(by > 0) } else { self.moved() };
            }
            if self.style.settings.animated && !self.style.settings.is_eink {
                (self.at, self.over) = before;
                self.say(Tell::Glide(far * by as f32));
                return Ok(());
            }
            return self.moved();
        }
        // First to the rest of a page that is higher than the window.
        let (before, room) = (self.over, self.style.height * 0.9);
        self.over.1 += room * by as f32;
        self.keep_over()?;
        if (self.over.1 - before.1).abs() > 1.0 {
            return self.show();
        }
        self.over = before;
        let Some(to) = self.turned(self.at, by)? else {
            if by > 0 {
                self.say(Tell::AtEnd);
            }
            return Ok(());
        };
        self.at = to;
        self.turned = by.signum();
        // Back to a page is to its end.
        self.over.1 = if by < 0 { f32::MAX } else { 0.0 };
        self.moved()
    }

    /// Makes the page that a turn would show, and stays here.
    fn peek(&mut self, by: isize) -> Result<()> {
        // A swipe asks for both previews. Never block the real turn on
        // analyzing the page in the opposite direction.
        if self.reflow.is_some() && !self.flows() {
            let columns = Geometry::new(&self.style).columns as isize;
            let edge = if by > 0 { 2 * columns - 1 } else { -columns };
            if !self.reach(self.at, edge).1 {
                self.say(Tell::Peek(by, None));
                return Ok(());
            }
        }
        let page = match self.turned(self.at, by)? {
            Some(to) => {
                let here = (self.at, self.over, std::mem::take(&mut self.shown));
                (self.at, self.over.1) = (to, if by < 0 { f32::MAX } else { 0.0 });
                let page = self.keep_over().and_then(|()| self.page());
                (self.at, self.over, self.shown) = here;
                Some(Box::new(page?))
            }
            None => None,
        };
        self.say(Tell::Peek(by, page));
        Ok(())
    }

    fn go_to_fraction(&mut self, fraction: f64) -> Result<()> {
        let fraction = fraction.clamp(0.0, 1.0);
        let Doc::Epub(book) = &self.doc else {
            let pages = self.sections_of_book();
            let page = ((fraction * pages as f64) as usize).min(pages - 1);
            return self.go_to_part(page, if self.flows() { fraction * pages as f64 - page as f64 } else { 0.0 });
        };
        let book = book.clone();
        let ends = |i: usize| book.progress(i, 1.0);
        let last = book.spine.len() - 1;
        let i = (0..last).find(|&i| fraction < ends(i)).unwrap_or(last);
        let (from, to) = (book.progress(i, 0.0), ends(i));
        self.go_to_part(i, ((fraction - from) / (to - from).max(1e-9)).max(0.0))
    }

    fn restore_view(&mut self, view: Viewport) -> Result<bool> {
        let same_size = view.size == (self.style.width, self.style.height);
        if view.section >= self.sections_of_book() || view.strip.is_some() != self.flows()
            || (!same_size && !self.fixed()) || !(0.0..=1.0).contains(&view.part)
            || !(0.5..=5.0).contains(&view.zoom) || ![view.pan.0, view.pan.1].into_iter().all(|v| (0.0..=1.0).contains(&v)) {
            return Ok(false);
        }
        if let Some((at, offset)) = view.strip.filter(|_| same_size) {
            if at.0 >= self.sections_of_book() || at.1 >= self.tiles(at.0)? || !offset.is_finite() || offset < 0.0 {
                return Ok(false);
            }
            self.zoom = view.zoom;
            self.at = at;
            self.over.1 = offset.min(self.height_of(at)?);
        } else {
            self.zoom = view.zoom;
            self.go_to_part(view.section, view.part)?;
        }
        if self.fixed() {
            self.over.0 = self.beyond(self.sideways())?.max(0.0) * view.pan.0;
            if !self.flows() {
                self.over.1 = self.beyond(true)?.max(0.0) * view.pan.1;
            }
        }
        self.keep_over()?;
        Ok(true)
    }

    /// So far into a chapter or a page, as `progress` tells it.
    fn go_to_part(&mut self, i: usize, part: f64) -> Result<()> {
        (self.over, self.at) = ((0.0, 0.0), (i, 0));
        if self.flows() {
            let length = match &self.doc {
                Doc::Epub(_) => self.section(i)?.strip().0,
                Doc::Pdf { .. } => self.height_of_page(i)?,
            };
            return self.scroll((part * f64::from(length)) as f32);
        }
        // A third of three pages is the second, however it was rounded.
        let tiles = self.tiles(i)?;
        self.at.1 = ((part * tiles as f64 + 1e-4) as usize).min(tiles - 1);
        Ok(())
    }

    fn word_at(&mut self, x: f32, y: f32) -> Result<Option<Part>> {
        Ok(match self.tile_at(x, y)? {
            Some(((i, tile), x, y)) => match &mut self.doc {
                Doc::Epub(_) => self.section(i)?.word_at(tile, x, y).map(|(a, b)| Part::Epub(i, a, b)),
                Doc::Pdf { .. } => self.text(i).word_at(x, y).map(|range| Part::Pdf(i, range)),
            },
            None => None,
        })
    }

    fn go_to_cfi(&mut self, cfi: &str) -> Result<()> {
        if self.source.is_some() && let Some((saved, page, at)) = &self.pdf_position
            && saved == cfi && *page < self.sections_of_book() {
            let (page, at) = (*page, *at);
            let range = at..at.saturating_add(1);
            if self.fixed() {
                return self.go_to_letters(page, &range);
            }
            if let Some((i, a, _)) = self.source_hit(page, &range)? {
                return self.go_to_place(i, Some(a));
            }
            return self.go_to_place(page, None);
        }
        let section = self.doc.section_of(cfi).filter(|&i| i < self.sections_of_book()).unwrap_or(0);
        let place = match &self.doc {
            Doc::Epub(_) => self.section(section)?.find(cfi).map(|found| found.0),
            Doc::Pdf { .. } => None,
        };
        self.go_to_place(section, place)
    }

    /// How KOReader names the book's places; it is found out once.
    fn layout(&self) -> Rc<Layout> {
        self.ko_layout.get_or_init(|| Rc::new(match &self.doc {
            Doc::Epub(book) => Layout::of(book),
            Doc::Pdf { .. } => Layout::Epub,
        })).clone()
    }

    /// Goes to where another app was. False when only about there.
    fn go_to_ko(&mut self, remote: &crate::kosync::Progress) -> Result<bool> {
        let progress = crate::xpointer::plain(&remote.progress.clone().unwrap_or_default());
        if let (Some(pdf), Ok(page)) = (self.source, progress.parse::<usize>()) {
            let page = page.clamp(1, pdf.pages()) - 1;
            self.go_to_place(page, None)?;
            return Ok(true);
        }
        if progress.starts_with("epubcfi(") {
            self.go_to_cfi(&progress)?;
            return Ok(true);
        }
        let layout = self.layout();
        if let Some(section) = layout.section(&progress).filter(|&s| matches!(self.doc, Doc::Epub(_)) && s < self.sections_of_book())
            && let Some(place) = self.section(section)?.of_pointer(&layout, &progress)
        {
            self.go_to_place(section, Some(place))?;
            return Ok(true);
        }
        self.go_to_fraction(remote.percentage.unwrap_or(0.0).clamp(0.0, 1.0))?;
        Ok(false)
    }

    fn visit(&mut self, spot: Spot, goes_on: bool) -> Result<()> {
        self.jumps += 1;
        if !goes_on { self.remember(); }
        self.go(&spot)?;
        self.moved()
    }

    fn go(&mut self, spot: &Spot) -> Result<()> {
        match spot {
            Spot::Cfi(cfi) => {
                self.go_to_cfi(cfi)?;
                // A range is a search result: it is marked.
                let i = self.at.0;
                let found = if matches!(self.doc, Doc::Epub(_)) && cfi.contains(',') { self.section(i)?.find(cfi) } else { None };
                self.found = found.map(|(a, b)| Part::Epub(i, a, b));
            }
            Spot::Letters(page, range) if self.fixed() => {
                self.go_to_letters(*page, range)?;
                self.found = Some(Part::Pdf(*page, range.clone()));
            }
            Spot::Letters(page, range) => {
                if let Some((i, a, b)) = self.source_hit(*page, range)? {
                    self.go_to_place(i, Some(a))?;
                    self.found = Some(Part::Epub(i, a, b));
                } else if *page < self.sections_of_book() {
                    self.go_to_place(*page, None)?;
                }
            }
            Spot::Note(id) => {
                let note = self.open.config().booknotes.iter().find(|n| n.id == *id).cloned();
                let Some(note) = note else { return Ok(()) };
                if self.reflow.is_some() && let Some(&[page, start, end]) = anchors::ranges(&note).first()
                    && page < self.sections_of_book() {
                    if let Some((i, a, _)) = self.source_hit(page, &(start..end))? {
                        return self.go_to_place(i, Some(a));
                    }
                    return self.go_to_place(page, None);
                }
                match (&self.doc, page_of(&note)) {
                    (Doc::Pdf { .. }, Some(page)) => {
                        let page = page.min(self.sections_of_book() - 1);
                        self.find_marks(page)?;
                        let part = self.marks[&page].iter().find(|m| m.id == *id).map(|m| m.part.clone());
                        let letters = match part {
                            Some(Part::Pdf(_, range)) => range,
                            Some(Part::Pages(parts)) => parts[0].1.clone(),
                            _ => 0..0,
                        };
                        self.go_to_letters(page, &letters)?;
                    }
                    (_, Some(page)) if self.reflow.is_some() && note.cfi.is_empty() => {
                        let page = page.min(self.sections_of_book() - 1);
                        self.find_marks(page)?;
                        let place = self.marks[&page].iter().find(|m| m.id == *id).and_then(|m| match m.part {
                            Part::Epub(_, a, _) => Some(a),
                            _ => None,
                        });
                        self.go_to_place(page, place)?;
                    }
                    _ => self.go_to_cfi(&note.cfi)?,
                }
                if note.kind == "ink" {
                    self.show_drawing(id)?;
                }
            }
        }
        Ok(())
    }

    /// To a page of a PDF, and in a strip to where some of its text is.
    fn go_to_letters(&mut self, page: usize, letters: &Range<usize>) -> Result<()> {
        self.go_to_place(page, None)?;
        if !self.flows() && !letters.is_empty() {
            let all = self.rects(&Part::Pdf(page, letters.clone()))?.into_iter().reduce(crate::ink::union);
            return all.map_or(Ok(()), |all| self.have_in_sight(all));
        }
        let first = if self.flows() && !self.sideways() { self.text(page).rects(letters).first().map(|r| r.y) } else { None };
        let Some(y) = first else { return Ok(()) };
        let y = (y - self.crop((page, 0)).y) * self.strip_scale(page) - self.above();
        self.scroll(y.max(0.0))
    }

    /// Moves a strip, or a page larger than the window, so far that this part of the screen is seen: in the middle if
    /// there is room, or from its start.
    fn have_in_sight(&mut self, part: Rect) -> Result<()> {
        let way = |start: f32, size: f32, from: f32, room: f32| match start >= from && start + size <= from + room {
            true => 0.0,
            false => start - from - ((room - size) / 2.0).max(0.0),
        };
        let (width, height) = (self.style.width, self.style.height);
        let (top, room) = if self.sideways() { (0.0, height) } else { self.window() };
        let (x, y) = (way(part.x, part.width, 0.0, width), way(part.y, part.height, top, room));
        if self.sideways() {
            self.scroll(if self.rtl() { -x } else { x })?;
            self.over.0 += y;
        } else if self.flows() {
            self.scroll(y / self.text_scale())?;
            self.over.0 += x;
        } else if self.fixed() || self.zoom > 1.0 {
            self.over = (self.over.0 + x, self.over.1 + y);
        }
        self.keep_over()
    }

    fn jump(&mut self, section: usize, fragment: Option<&str>) -> Result<()> {
        self.jumps += 1;
        self.remember();
        let point = match (&self.doc, fragment) {
            (Doc::Epub(_), Some(f)) => self.section(section)?.point_of_fragment(f),
            _ => None,
        };
        self.go_to_point(section, point)?;
        self.moved()
    }

    /// Notes where the reader is before a jump, to come back to.
    fn remember(&mut self) {
        // A new book has no location until the reader first goes somewhere.
        let location = self.location();
        let from = location.or_else(|| self.here().ok());
        if self.back.last() != from.as_ref() {
            self.back.extend(from);
        }
        self.forward.clear();
    }

    fn through_history(&mut self, back: bool) -> Result<()> {
        let to = if back { self.back.pop() } else { self.forward.pop() };
        let Some(to) = to else { return Ok(()) };
        let here = self.here()?;
        if back { self.forward.push(here) } else { self.back.push(here) }
        self.go_to_cfi(&to)?;
        self.moved()
    }

    /// The first text the reader sees, and its chapter. None when there are only pictures.
    fn first_text(&mut self) -> Result<(usize, Option<Place>)> {
        let (i, before) = self.stand()?;
        let flows = self.flows();
        // Of a strip that starts above the window, that a little below its edge: see `go_to_place`.
        let y = if before < 1.0 { 0.0 } else { before + self.above() - 3.0 };
        let section = self.section(i)?;
        let tile = if flows { section.tile_of((0.0, y)) } else { before as usize };
        let down = if flows { y - section.strip().1 * tile as f32 } else { 0.0 };
        Ok((i, section.first_on(tile, down)))
    }

    /// A CFI for the page shown.
    fn here(&mut self) -> Result<String> {
        if matches!(self.doc, Doc::Pdf { .. }) {
            // As foliate-js numbers sections without a CFI of their own.
            return Ok(page_cfi(self.stand()?.0));
        }
        let (i, place) = self.first_text()?;
        let cfi = match place {
            Some(place) => self.section(i)?.cfi_of(place),
            None => None,
        };
        let Doc::Epub(book) = &self.doc else { unreachable!() };
        let location = cfi.unwrap_or_else(|| format!("epubcfi({}!/4)", book.spine[i].cfi));
        if self.reflow.is_some() {
            self.pdf_position = place.and_then(|p| self.sections.get(&i)?.pdf_position(p))
                .map(|(page, at)| (location.clone(), page, at));
        }
        Ok(location)
    }

    /// After the reader went somewhere: shows it, and notes it as the place to come back to.
    fn moved(&mut self) -> Result<()> {
        if self.fixed() && !self.flows() && !self.wide.on {
            if self.turned != 0 {
                self.upward = self.turned < 0;
            }
            // A burst of turns can leave no idle time for paint_ahead to trim the cache.
            // Keep two screens either way, including both halves of a spread.
            let near = if self.in_pairs() { 5 } else { 2 };
            self.pictures.retain(|key, _| key.0.abs_diff(self.at.0) <= near);
        }
        self.over_page = None;
        self.keep_over()?;
        self.show()?;
        (self.found, self.reached) = (None, None);
        self.keep_place()
    }

    /// Notes what is shown as the place to come back to.
    fn keep_place(&mut self) -> Result<()> {
        self.moving = false;
        let location = self.here()?;
        if self.fixed() {
            self.pdf_position = None;
        }
        let progress = (self.number()? as f64, self.numbers() as f64);
        let aside = self.aside.is_some();
        if let Some(own) = &mut self.aside {
            *own = Some(location);
        } else {
            let mut config = self.open.config();
            config.location = Some(location);
            config.sync.pdf_position = self.pdf_position.clone();
            config.progress = Some(progress);
            config.updated_at = now().max(config.updated_at + 1);
            config.sync.turned_at = None;
            self.read_at = config.updated_at;
        }
        self.unsaved |= !aside;
        self.tell_place(progress)?;
        if std::mem::take(&mut self.went) {
            let (section, part) = self.progress()?;
            self.say(Tell::Went(section, part));
        }
        if aside { Ok(()) } else { self.read_here() }
    }

    /// The place to come back to.
    fn location(&self) -> Option<String> {
        match &self.aside {
            Some(own) => own.clone(),
            None => self.open.config().location.clone(),
        }
    }

    fn tell_place(&mut self, (at, of): (f64, f64)) -> Result<()> {
        let place = self.location().unwrap_or_default();
        let last = at >= of - 1.0 && if self.flows() { self.at_end()? } else {
            let shown = *self.screen(self.at)?.last().unwrap();
            self.after(shown, 1)?.is_none()
        };
        self.say(Tell::Moved(at, of, place, last, self.read_at));
        Ok(())
    }

    fn numbers(&self) -> u64 {
        match &self.doc {
            Doc::Epub(book) => book.locations(),
            Doc::Pdf { pdf, .. } => pdf.pages() as u64,
        }
    }

    fn number(&mut self) -> Result<u64> {
        let (i, part) = self.progress()?;
        let end = self.at_end()?;
        Ok(match &self.doc {
            _ if end => self.numbers(),
            Doc::Epub(book) => book.location(i, part),
            Doc::Pdf { .. } => i as u64 + 1,
        })
    }

    /// Where each tile of a screen goes, and how many times as large as it is it is drawn.
    fn places(&self, screen: &[At]) -> Vec<(Rect, f32)> {
        if self.flows() {
            return self.places_in_strip(screen);
        }
        if matches!(self.doc, Doc::Epub(_)) {
            let g = Geometry::new(&self.style);
            let rect = |k: usize| {
                let (across, down) = if g.stacked { (0.0, k as f32) } else { (k as f32, 0.0) };
                Rect { x: g.left + g.tile * across, y: g.top + g.high * down, width: g.tile, height: g.high }
            };
            // From right to left the first is the last.
            let rtl = self.rtl() && !self.style.vertical;
            return (0..screen.len()).map(|k| {
                let tile = rect(if rtl { g.columns.max(1) - 1 - k } else { k });
                let place = if self.zoom > 1.0 { tile.placed(self.zoom, -self.over.0, -self.over.1) } else { tile };
                (place, self.zoom)
            }).collect();
        }
        let s = &self.style;
        let header = self.pdf_header();
        let room = s.height - header;
        let sizes: Vec<_> = screen.iter().map(|&at| self.crop(at)).collect();
        // Pages of a pair are as high as each other.
        let highest = sizes.iter().map(|s| s.height).fold(1.0, f32::max);
        let even: Vec<_> = sizes.iter().map(|s| (s.width * highest / s.height, highest / s.height)).collect();
        let width: f32 = even.iter().map(|e| e.0).sum();
        let fit = match s.settings.zoom_mode.as_str() {
            "fit-width" => s.width / width,
            "fit-height" => room / highest,
            _ => (s.width / width).min(room / highest),
        };
        let scale = fit * self.zoom;
        let (all_width, all_height) = (width * scale, highest * scale);
        let x = if all_width <= s.width { (s.width - all_width) / 2.0 } else { -self.over.0 };
        let y = header + if all_height <= room + 1.0 { (room - all_height) / 2.0 } else { -self.over.1 };
        let (mut left, rtl) = (x, self.rtl());
        even.iter().zip(screen).map(|(&(width, stretch), &at)| {
            let from = if rtl { 2.0 * x + all_width - left - width * scale } else { left };
            left += width * scale;
            (self.whole_page(at, from, y, scale * stretch), scale * stretch)
        }).collect()
    }

    /// Where all of a page is whose shown part starts here.
    fn whole_page(&self, at: At, x: f32, y: f32, scale: f32) -> Rect {
        let Doc::Pdf { pdf, .. } = &self.doc else { return Rect::default() };
        let ((width, height), crop) = (pdf.size(at.0), self.crop(at));
        let snap = |v: f32| (v * self.style.scale).round() / self.style.scale;
        // On whole pixels, as the part is.
        Rect { x: snap(x) - snap(crop.x * scale), y: snap(y) - snap(crop.y * scale), width: width * scale, height: height * scale }
    }

    /// Those of a strip, one under the other, or beside the other.
    fn places_in_strip(&self, screen: &[At]) -> Vec<(Rect, f32)> {
        let s = &self.style;
        let snap = |v: f32| (v * s.scale).round() / s.scale;
        let (mut top, rtl) = (self.window().0 - self.over.1 * self.text_scale(), self.rtl());
        screen.iter().map(|&(i, tile)| {
            let (width, height, scale, between) = match &self.doc {
                // `screen` laid it out.
                Doc::Epub(_) => (s.width * self.zoom, self.sections.get(&i).map_or(0.0, |section| section.tile_height(tile)) * self.zoom, self.zoom, 0.0),
                Doc::Pdf { .. } => {
                    let (crop, scale) = (self.crop((i, tile)), self.strip_scale(i));
                    let (width, height) = (crop.width * scale, crop.height * scale);
                    if self.sideways() {
                        let y = if height <= s.height + 1.0 { (s.height - height) / 2.0 } else { -self.over.0 };
                        let place = self.whole_page((i, tile), if rtl { s.width - top - width } else { top }, y, scale);
                        top += width + self.between();
                        return (place, scale);
                    }
                    let x = if width <= s.width { (s.width - width) / 2.0 } else { -self.over.0 };
                    let room = if self.whole_pages() { height.max(self.window().1) } else { height };
                    let place = self.whole_page((i, tile), x, top + (room - height) / 2.0, scale);
                    top += room + self.between();
                    return (place, scale);
                }
            };
            let x = if width <= s.width { (s.width - width) / 2.0 } else { -self.over.0 };
            let rect = Rect { x: snap(x), y: snap(top), width, height };
            top += height + between;
            (rect, scale)
        }).collect()
    }

    /// Where a page of a strip is that isn't on the screen: beyond its last or before its first.
    fn place_beyond(&self, screen: &[At], at: At) -> (Rect, f32) {
        let (Doc::Pdf { .. }, Some(first), Some(last)) = (&self.doc, screen.first(), screen.last()) else { return self.places(&[at])[0] };
        // ponytail: a page between them counts as another like it.
        let between = at.0.abs_diff(if at > *last { last.0 } else { first.0 }).max(1) as f32;
        let pair = if at > *last { [*last, at] } else { [at, *first] };
        let (alone, both) = (self.places(screen), self.places(&pair));
        let (known, other) = if at > *last { (alone[screen.len() - 1].0, 1) } else { (alone[0].0, 0) };
        let (was, (rect, scale)) = (both[1 - other].0, both[other]);
        (Rect { x: known.x + (rect.x - was.x) * between, y: known.y + (rect.y - was.y) * between, ..rect }, scale)
    }

    /// Moves back to where there is something to see.
    fn keep_over(&mut self) -> Result<()> {
        if self.flows() {
            let most = self.beyond(self.sideways())?;
            self.over.0 = self.over.0.clamp(0.0, most.max(0.0));
            return self.scroll(0.0);
        }
        let (wide, high) = (self.beyond(false)?, self.beyond(true)?);
        self.over = (self.over.0.clamp(0.0, wide.max(0.0)), self.over.1.clamp(0.0, high.max(0.0)));
        Ok(())
    }

    /// The tile at a point of the page area, and the point in it, in its own units.
    fn tile_at(&mut self, x: f32, y: f32) -> Result<Option<(At, f32, f32)>> {
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        let near = |r: &Rect| (r.x - x).max(x - r.x - r.width).max(0.0) + if self.flows() || self.style.vertical { (r.y - y).max(y - r.y - r.height).max(0.0) } else { 0.0 };
        let seen: Vec<Rect> = screen.iter().zip(&places).map(|(at, p)| self.cropped(*at, p)).collect();
        let nearest = (0..screen.len()).min_by(|&a, &b| near(&seen[a]).total_cmp(&near(&seen[b])));
        Ok(nearest.map(|k| {
            let (rect, scale) = places[k];
            (screen[k], (x - rect.x) / scale, (y - rect.y) / scale)
        }))
    }

    /// Reflowed pages are separate sections only to keep their PDF positions.
    /// Other books keep the selection in its original chapter.
    fn tile_in(&mut self, chapter: usize, (x, y): (f32, f32)) -> Result<Option<(At, f32, f32)>> {
        let Some((at, x, y)) = self.tile_at(x, y)? else { return Ok(None) };
        if self.reflow.is_some() {
            return Ok(Some((at, x, y)));
        }
        Ok(Some(match at.0.cmp(&chapter) {
            std::cmp::Ordering::Equal => (at, x, y),
            std::cmp::Ordering::Less => ((chapter, 0), 0.0, 0.0),
            std::cmp::Ordering::Greater => {
                let (x, y) = if matches!(self.doc, Doc::Epub(_)) { let g = Geometry::new(&self.style); (g.tile, g.high) } else { (f32::MAX / 4.0, f32::MAX / 4.0) };
                ((chapter, self.tiles(chapter)? - 1), x, y)
            }
        }))
    }

    fn between_sections(&mut self, mut start: (usize, Place), mut end: (usize, Place)) -> Result<Option<Part>> {
        if start.0 == end.0 {
            return Ok((start != end).then_some(Part::Epub(start.0, start.1, end.1)));
        }
        if start.0 > end.0 {
            std::mem::swap(&mut start, &mut end);
        }
        let mut parts = Vec::new();
        for i in start.0..=end.0 {
            let Some((first, last)) = self.section(i)?.selectable_bounds() else { continue };
            let a = if i == start.0 { start.1 } else { first };
            let b = if i == end.0 { end.1 } else { last };
            if a != b {
                parts.push((i, a, b));
            }
        }
        Ok(Part::sections(parts))
    }

    fn step_selection(&mut self, i: usize, from: Place, back: bool, word: bool) -> Result<Option<(usize, Place)>> {
        if let Some(to) = self.section(i)?.step(from, back, word) {
            return Ok(Some((i, to)));
        }
        if self.reflow.is_some() && let Some(next) = i.checked_add_signed(if back { -1 } else { 1 })
            && next < self.sections_of_book() && let Some((a, b)) = self.section(next)?.selectable_bounds()
        {
            return Ok(self.section(next)?.step(if back { b } else { a }, back, word).map(|p| (next, p)));
        }
        Ok(None)
    }

    /// Pulls an end of what is selected, or of a highlight, along; the other stays where it is, over pages too.
    fn stretch(&mut self, id: Option<String>, end: bool, to: (f32, f32), words: bool, done: bool) -> Result<()> {
        if self.fixed.is_none() {
            let part = match &id {
                Some(id) => self.part_of(id)?,
                None => self.selected.clone(),
            };
            self.fixed = match part {
                Some(Part::Epub(i, a, b)) => {
                    let (a, b) = self.section(i)?.in_order(a, b);
                    Some(Part::Epub(i, a, b))
                }
                part => part,
            };
        }
        // PDF handles resize a single range. Never replace a multi-range note
        // with just the piece on this page or mark an ignored drag as a change.
        if id.is_some() && self.fixed() && !matches!(self.fixed, Some(Part::Pdf(..))) {
            self.fixed = None;
            return self.show();
        }
        let part = if let Some((a, b)) = self.fixed.as_ref().and_then(Part::epub_ends) {
            if let Some(((i, tile), x, y)) = self.tile_in(a.0, to)?
                && let Some(p) = self.section(i)?.place_at(tile, x, y)
            {
                let section = self.section(i)?;
                let (from, to) = if words { section.word_at(tile, x, y).unwrap_or((p, p)) } else { (p, p) };
                let before = |p, (j, q)| i < j || i == j && section.in_order(p, q).0 == p;
                let (start, stop) = if words {
                    (if before(from, a) { (i, from) } else { a }, if before(to, b) { b } else { (i, to) })
                } else if end { (a, (i, p)) } else { ((i, p), b) };
                self.between_sections(start, stop)?
            } else {
                None
            }
        } else if let Some(Part::Pdf(i, r)) = self.fixed.clone() {
            match self.tile_in(i, to)? {
                Some((_, x, y)) => {
                    // The end that is pulled was here before.
                    let last = self.dragged;
                    let text = self.text(i);
                    let last = last.or(Some(text.piece_of(if end { r.end } else { r.start })));
                    let mut last = last;
                    let place = text.caret(x, y, &mut last);
                    self.dragged = last;
                    let text = self.text(i);
                    place.map(|p| {
                        let word = if words { text.word_at(x, y).unwrap_or(p..p) } else { p..p };
                        if words { r.start.min(word.start)..r.end.max(word.end) } else if end { r.start.min(p)..r.start.max(p) } else { r.end.min(p)..r.end.max(p) }
                    }).filter(|r| !r.is_empty()).map(|r| Part::Pdf(i, r))
                }
                None => None,
            }
        } else {
            None
        };
        if done {
            (self.fixed, self.dragged) = (None, None);
        }
        let Some(id) = id else { return if part.is_some() { self.select(part) } else { Ok(()) } };
        if let Some(part) = part && let Some(new) = self.note_of("annotation", &part)? {
            let mut config = self.open.config();
            if let Some(note) = config.booknotes.iter_mut().find(|n| n.id == id) {
                (note.cfi, note.text, note.page) = (new.cfi, new.text, new.page);
                for key in ["letters", anchors::RANGES] {
                    note.rest.remove(key);
                    if let Some(value) = new.rest.get(key) {
                        note.rest.insert(key.into(), value.clone());
                    }
                }
                // KOReader's places are of the old text; Readest's server is told to forget them.
                for key in ["xpointer0", "xpointer1", "crosspoint"] {
                    note.rest.insert(key.into(), serde_json::Value::Null);
                }
            }
        }
        if done {
            return self.change(&[id], |_| ());
        }
        self.marks.clear();
        self.show()
    }

    /// The mouse is pressed: at the word or paragraph there if `by` them, which is selected at once.
    fn press(&mut self, at: (f32, f32), by: By) -> Result<()> {
        self.press = None;
        let from = match &self.over_page {
            Some(over) => over.place_at(at.0, at.1).map(|p| over.section.unit(p, by)).map(|(a, b)| Part::Note(a, b)),
            None => {
                let Some(((i, tile), x, y)) = self.tile_at(at.0, at.1)? else { return Ok(()) };
                match self.doc {
                    Doc::Epub(_) => {
                        let section = self.section(i)?;
                        section.place_at(tile, x, y).map(|p| section.unit(p, by)).map(|(a, b)| Part::Epub(i, a, b))
                    }
                    Doc::Pdf { .. } => {
                        let text = self.text(i);
                        text.place_at(x, y).map(|p| Part::Pdf(i, text.around(p, by)))
                    }
                }
            }
        };
        let Some(from) = from else { return Ok(()) };
        let last = if let Part::Pdf(i, r) = &from { Last { piece: self.text(*i).piece_of(r.start), back: false } } else { Last::default() };
        self.press = Some(Press { from: from.clone(), by, last });
        if by == By::Letters {
            return Ok(());
        }
        // On a space Readest takes the word beside it.
        if by == By::Words && self.text_of(&from)?.trim().is_empty() {
            return self.answer(Ask::SelectWord(at.0, at.1));
        }
        self.select(Some(from))
    }

    /// It is moved: what is selected goes from there to here, as a browser has it. Where it began is a place in the
    /// text, whatever was scrolled since.
    fn pull(&mut self, to: (f32, f32)) -> Result<()> {
        let Some(Press { from, by, mut last }) = self.press.clone() else { return Ok(()) };
        // The place, word or paragraph here, and all from there to it.
        let through = |section: &Section, (a, b): (Place, Place), p: Place| {
            let (from, to) = section.unit(p, by);
            let first = section.in_order(a, from).0;
            let end = section.in_order(b, to).1;
            if by == By::Letters { (a, p) } else { (first, end) }
        };
        let part = match from {
            Part::Note(a, b) => self.over_page.as_ref().and_then(|over| Some(through(&over.section, (a, b), over.place_at(to.0, to.1)?))).map(|(a, b)| Part::Note(a, b)),
            Part::Epub(i, a, b) => match self.tile_in(i, to)? {
                Some(((j, tile), x, y)) if j != i => {
                    let section = self.section(j)?;
                    let Some(p) = section.place_at(tile, x, y) else { return Ok(()) };
                    let (start, end) = section.unit(p, by);
                    if j < i { self.between_sections((j, start), (i, b))? } else { self.between_sections((i, a), (j, end))? }
                }
                Some((at, x, y)) => {
                    let section = self.section(i)?;
                    section.place_at(at.1, x, y).map(|p| through(section, (a, b), p)).map(|(a, b)| Part::Epub(i, a, b))
                }
                None => None,
            },
            Part::Pdf(i, r) => {
                let Some(((page, _), x, y)) = self.tile_at(to.0, to.1)? else { return Ok(()) };
                if page != i && self.flows() {
                    // Readest's buildCrossDocSegments: to the end of the one page, all of those between, and from the start of the other.
                    let end = self.text(page).place_within(x, y);
                    // A page can be read in another order than its file's.
                    let range = |a: usize, b: usize| a.min(b)..a.max(b);
                    let mut parts = Vec::new();
                    for k in i.min(page)..=i.max(page) {
                        let (first, last) = self.text(k).bounds();
                        parts.push((k, match (k == i, k == page) {
                            (true, _) if page > i => range(r.start, last),
                            (true, _) => range(first, r.end),
                            (_, true) if page > i => range(first, end),
                            (_, true) => range(end, last),
                            _ => range(first, last),
                        }));
                    }
                    parts.retain(|p| !p.1.is_empty());
                    Some(Part::Pages(parts)).filter(|p| !matches!(p, Part::Pages(p) if p.is_empty()))
                } else {
                    // Beside its page it stays at the end of the text it was on.
                    let (x, y) = if page == i { (x, y) } else { (f32::MAX / 4.0, f32::MAX / 4.0) };
                    let to = self.text(i).pulled_to(x, y, r.start, by, &mut last);
                    Some(Part::Pdf(i, r.start.min(to.start)..r.end.max(to.end)))
                }
            }
            Part::Pages(_) | Part::Sections(_) => None,
        };
        if let Some(press) = &mut self.press {
            press.last = last;
        }
        self.select(part.filter(|p| match p {
            Part::Epub(_, a, b) | Part::Note(a, b) => a != b,
            Part::Pdf(_, r) => !r.is_empty(),
            Part::Pages(_) | Part::Sections(_) => true,
        }))
    }

    fn text_of(&mut self, part: &Part) -> Result<String> {
        match part {
            Part::Note(a, b) => Ok(self.over_page.as_ref().map(|over| over.section.text_of(*a, *b)).unwrap_or_default()),
            Part::Epub(i, a, b) => Ok(self.section(*i)?.text_of(*a, *b)),
            Part::Sections(parts) => {
                let mut texts = Vec::new();
                for &(i, a, b) in parts {
                    let text = self.section(i)?.text_of(a, b);
                    if !text.is_empty() { texts.push(text); }
                }
                Ok(texts.join("\n"))
            }
            Part::Pdf(page, range) => Ok(self.text(*page).text_of(range)),
            Part::Pages(parts) => {
                let texts: Vec<String> = parts.iter().map(|(page, range)| self.text(*page).text_of(range)).filter(|t| !t.is_empty()).collect();
                Ok(texts.join(" "))
            }
        }
    }

    /// Where a part is on the screen shown.
    fn rects(&mut self, part: &Part) -> Result<Vec<Rect>> {
        self.boxes(part, false)
    }

    /// Where it shows as selected.
    fn lit(&mut self, part: &Part) -> Result<Vec<Rect>> {
        if self.fixed() { Ok(Vec::new()) } else { self.boxes(part, true) }
    }

    /// And of a PDF.
    fn shapes(&mut self, part: &Part) -> Result<Vec<pdf::Shape>> {
        let parts = match part {
            Part::Pdf(page, range) => std::slice::from_ref(&(*page, range.clone())).to_vec(),
            Part::Pages(parts) => parts.clone(),
            _ => return Ok(Vec::new()),
        };
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        let mut out = Vec::new();
        for (&at, place) in screen.iter().zip(&places) {
            for (_, range) in parts.iter().filter(|p| p.0 == at.0) {
                let mut shape = self.text(at.0).shape(range, place.1);
                shape.apply_affine(hayro::kurbo::Affine::translate((place.0.x.into(), place.0.y.into())));
                if !shape.is_empty() {
                    out.push((self.cropped(at, place), shape));
                }
            }
        }
        Ok(out)
    }

    fn boxes(&mut self, part: &Part, lit: bool) -> Result<Vec<Rect>> {
        if let Part::Note(a, b) = part {
            return Ok(self.over_page.as_mut().map(|over| over.rects(*a, *b, lit)).unwrap_or_default());
        }
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        let mut out = Vec::new();
        for (k, (&(i, tile), &(place, scale))) in screen.iter().zip(&places).enumerate() {
            let mut rects = match part {
                Part::Epub(section, a, b) if *section == i => self.section(i)?.shown(tile, *a, *b, lit),
                Part::Sections(parts) => {
                    let section = self.section(i)?;
                    parts.iter().filter(|p| p.0 == i).flat_map(|&(_, a, b)| section.shown(tile, a, b, lit)).collect()
                }
                Part::Pdf(page, range) if *page == i => self.text(i).rects(range),
                Part::Pages(parts) => {
                    let text = parts.iter().any(|p| p.0 == i).then(|| self.text(i));
                    text.map(|text| parts.iter().filter(|p| p.0 == i).flat_map(|p| text.rects(&p.1)).collect()).unwrap_or_default()
                }
                _ => continue,
            };
            if self.flows() && tile > 0 && k > 0 {
                // A line on two tiles is on the first.
                rects.retain(|r| r.y >= 0.0);
            }
            let mut rects: Vec<Rect> = rects.into_iter().map(|r| r.placed(scale, place.x, place.y)).collect();
            if self.fixed() && self.halved(i) {
                // Only what is on this half.
                let half = self.cropped((i, tile), &(place, scale));
                rects.retain(|r| (half.x..half.x + half.width).contains(&(r.x + r.width / 2.0)));
            }
            out.extend(rects);
        }
        Ok(out)
    }

    /// The lines on the screen, by columns, if the reader has a ruler.
    fn columns(&mut self, screen: &[At], places: &[(Rect, f32)]) -> Result<Vec<crate::ruler::Column>> {
        if !self.style.settings.reading_ruler_enabled || self.fixed() {
            return Ok(Vec::new());
        }
        let mut all: Vec<Vec<Rect>> = Vec::new();
        for (&(i, tile), &(place, scale)) in screen.iter().zip(places) {
            let text = self.section(i)?.after(tile, None).into_iter().filter(|r| !r.1).map(|(r, _)| r.placed(scale, place.x, place.y));
            // A strip is one column, whatever it is cut into.
            match all.last_mut().filter(|_| self.style.settings.scrolled) {
                Some(one) => one.extend(text),
                None => all.push(text.collect()),
            }
        }
        Ok(all.iter().filter_map(|c| crate::ruler::column(c, self.style.height)).collect())
    }

    /// Where on the screen is what wasn't read aloud yet.
    fn ahead(&mut self) -> Result<Vec<(Rect, bool)>> {
        use crate::speech::text::At;
        let Some((section, to)) = self.heard_to else { return Ok(Vec::new()) };
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        let mut out = Vec::new();
        for (&(i, tile), &(place, scale)) in screen.iter().zip(&places).filter(|(s, _)| s.0 >= section) {
            let to = Some(to).filter(|_| i == section);
            let found = match (&self.doc, to) {
                (Doc::Epub(_), Some(At::Epub(from))) => self.section(i)?.after(tile, Some(from)),
                (Doc::Epub(_), _) => self.section(i)?.after(tile, None),
                (Doc::Pdf { .. }, to) => {
                    let from = if let Some(At::Pdf(from)) = to { from } else { 0 };
                    self.text(i).rects(&(from..usize::MAX)).into_iter().map(|r| (r, false)).collect()
                }
            };
            out.extend(found.into_iter().map(|(r, picture)| (r.placed(scale, place.x, place.y), picture)));
        }
        Ok(out)
    }

    fn select(&mut self, part: Option<Part>) -> Result<()> {
        self.select_text(part, None)
    }

    fn select_text(&mut self, part: Option<Part>, text: Option<String>) -> Result<()> {
        self.selected = part;
        let Some(part) = self.selected.clone() else {
            self.say(Tell::Selection(None));
            return Ok(());
        };
        let text = match text { Some(text) => text, None => self.text_of(&part)? };
        let of = |section: &Section, a: Place, b: Place| {
            let (a, b) = section.in_order(a, b);
            (section.around(a, b), section.cfi(a, b).unwrap_or_default(), section.sentence(a, b, &text))
        };
        let (around, cfi, sentence) = match &part {
            Part::Epub(i, a, b) => of(self.section(*i)?, *a, *b),
            Part::Sections(parts) => {
                let ((i, a, b), (j, c, d)) = (parts[0], parts[parts.len() - 1]);
                let first = self.section(i)?;
                let head = first.around(a, b).0;
                let cfi = first.cfi(a, b).unwrap_or_default();
                ((head, self.section(j)?.around(c, d).1), cfi, String::new())
            }
            Part::Note(a, b) => self.over_page.as_ref().map(|o| of(&o.section, *a, *b)).unwrap_or_default(),
            Part::Pdf(page, range) => ((self.text(*page).before(range.start), self.text(*page).after(range.end)), String::new(), String::new()),
            Part::Pages(parts) => {
                let (first, last) = (&parts[0], &parts[parts.len() - 1]);
                ((self.text(first.0).before(first.1.start), self.text(last.0).after(last.1.end)), String::new(), String::new())
            }
        };
        let text = if self.style.vertical { self.lying_quotes(text) } else { text };
        let sentence = if sentence.is_empty() { crate::vocabulary::sentence(&around.0, &text, &around.1) } else { sentence };
        let selection = Selection { text, sentence, rects: self.rects(&part)?, lit: self.lit(&part)?, shapes: self.shapes(&part)?, in_note: matches!(part, Part::Note(..)), around, cfi };
        self.say(Tell::Selection(Some(selection)));
        Ok(())
    }

    /// Pulls the end of what is selected on by a key of Vim's, and the page after it.
    fn motion(&mut self, key: char) -> Result<()> {
        match self.selected.clone() {
            Some(Part::Epub(i, a, b)) if key == 'o' => self.select(Some(Part::Epub(i, b, a))),
            Some(part @ (Part::Epub(..) | Part::Sections(_))) => {
                let Some((start, (section, b))) = part.epub_ends() else { return Ok(()) };
                let (i, to) = match self.section(section)?.motion(b, key) {
                    Some(p) => (section, p),
                    None if self.reflow.is_some() && matches!(key, 'h' | 'l' | 'b' | 'e' | 'w') => {
                        let Some(next) = self.step_selection(section, b, matches!(key, 'h' | 'b'), !matches!(key, 'h' | 'l'))? else { return Ok(()) };
                        next
                    }
                    None => return Ok(()),
                };
                let Some(part) = self.between_sections(start, (i, to))? else { return Ok(()) };
                self.select(Some(part))?;
                let Some(point) = self.section(i)?.point_of_place(to) else { return Ok(()) };
                let tile = (i, self.section(i)?.tile_of(point));
                let screen = self.screen(self.at)?;
                if self.flows() {
                    let off = self.section(i)?.in_chapter(0, 0.0, 0.0);
                    let Some(k) = screen.iter().position(|at| at.0 == i) else { return Ok(()) };
                    let (place, first) = (self.places(&screen)[k].0, self.section(i)?.in_chapter(screen[k].1, 0.0, 0.0));
                    let line = Rect { x: 0.0, y: place.y + point.1 - (first.1 - off.1), width: 1.0, height: 24.0 };
                    self.have_in_sight(line)?;
                    return self.show();
                }
                match (screen.first(), screen.last()) {
                    (Some(first), _) if tile < *first => self.answer(Ask::TurnSelecting(-1)),
                    (_, Some(last)) if tile > *last => self.answer(Ask::TurnSelecting(1)),
                    _ => self.show(),
                }
            }
            Some(Part::Pdf(i, r)) => {
                let end = crate::section::motion(&self.text(i).content, r.end, key).filter(|&end| end > r.start);
                end.map_or(Ok(()), |end| self.select(Some(Part::Pdf(i, r.start..end)))).and_then(|()| self.show())
            }
            _ => Ok(()),
        }
    }

    /// The book's own quotation marks, for those a vertical page has.
    fn lying_quotes(&self, text: String) -> String {
        match &self.doc {
            Doc::Epub(book) if self.style.settings.replace_quotation_marks => crate::chinese::quotes_back(&text, book.language()),
            _ => text,
        }
    }

    /// The book's notebook is one note, by this name.
    fn write_notebook(&mut self, text: String) -> Result<()> {
        let here = self.here()?;
        {
            let mut config = self.open.config();
            let i = match config.booknotes.iter().position(|n| n.id == NOTEBOOK && n.kind == NOTEBOOK) {
                Some(i) => i,
                None => {
                    let mut note = Note::new(NOTEBOOK, here.clone(), String::new());
                    (note.id, note.text) = (NOTEBOOK.into(), None);
                    config.booknotes.push(note);
                    config.booknotes.len() - 1
                }
            };
            let note = &mut config.booknotes[i];
            if note.cfi.is_empty() {
                note.cfi = here;
            }
            (note.note, note.deleted_at) = (text, None);
            note.touch();
        }
        self.noted()
    }

    /// What is selected goes in the notebook.
    fn excerpt(&mut self) -> Result<()> {
        let Some(part) = self.selected.clone() else { return Ok(()) };
        let Some(mut note) = self.note_of("excerpt", &part)? else { return Ok(()) };
        {
            let mut config = self.open.config();
            match config.booknotes.iter_mut().find(|n| n.kind == "excerpt" && n.is_shown() && n.cfi == note.cfi && n.page == note.page && n.text == note.text) {
                Some(old) => old.touch(),
                None => {
                    note.rest.remove("letters");
                    config.booknotes.push(note);
                }
            }
        }
        self.noted()
    }

    fn highlight(&mut self, style: String, color: String, note: String) -> Result<()> {
        let Some(part) = self.selected.take() else { return Ok(()) };
        // One over more than a page is one on each of them.
        let parts = if let Part::Pages(parts) = part { parts.into_iter().map(|(page, range)| Part::Pdf(page, range)).collect() } else { vec![part] };
        let mut id = None;
        for part in parts {
            let Some(mut highlight) = self.note_of("annotation", &part)? else { continue };
            // What is written is with the first.
            let note = if id.is_none() { note.clone() } else { String::new() };
            (highlight.style, highlight.color, highlight.note) = (Some(style.clone()), Some(color.clone()), note);
            id.get_or_insert(highlight.id.clone());
            self.open.config().booknotes.push(highlight);
        }
        let Some(id) = id else { return Ok(()) };
        self.say(Tell::Selection(None));
        self.noted()?;
        self.say(Tell::Highlight(id));
        Ok(())
    }

    /// A note about a part of the book.
    fn note_of(&mut self, kind: &str, part: &Part) -> Result<Option<Note>> {
        let text = self.text_of(part)?;
        let mut highlight = match part {
            Part::Sections(parts) => {
                let Some(&(i, a, b)) = parts.first() else { return Ok(None) };
                let Some(cfi) = self.section(i)?.cfi(a, b) else { return Ok(None) };
                Note::new(kind, cfi, text)
            }
            Part::Epub(_, a, b) | Part::Note(a, b) => {
                let section = match (part, &self.over_page) {
                    (Part::Epub(i, ..), _) => self.section(*i)?,
                    (_, Some(over)) => &over.section,
                    _ => return Ok(None),
                };
                // In reading order, whichever way it was dragged.
                let (a, b) = section.in_order(*a, *b);
                let Some(cfi) = section.cfi(a, b) else { return Ok(None) };
                Note::new(kind, cfi, text)
            }
            Part::Pages(parts) => {
                let mut note = Note::new(kind, String::new(), text);
                note.page = parts.first().map(|p| p.0 as f64 + 1.0);
                note
            }
            Part::Pdf(page, range) => {
                // Readest's CFIs into a PDF count the pieces another program cut its text into. It
                // finds a highlight without one by its page and text, as it does KOReader's.
                let mut note = Note::new(kind, String::new(), text);
                note.page = Some(*page as f64 + 1.0);
                let range = self.text(*page).layout().covered(range);
                note.rest.insert("letters".into(), vec![range.start, range.end].into());
                note
            }
        };
        if let Some(i) = self.doc.section_of(&highlight.cfi).filter(|_| !matches!(part, Part::Pdf(..) | Part::Pages(..))) {
            let tiles = self.tiles(i)? as f64;
            let section = self.section(i)?;
            let tile = section.find(&highlight.cfi).and_then(|(a, _)| section.tile_of_place(a)).unwrap_or(0) as f64;
            if let Doc::Epub(book) = &self.doc {
                highlight.page = Some(book.location(i, tile / tiles) as f64);
            }
        }
        if self.reflow.is_some() {
            self.anchor_note(&mut highlight, part)?;
        }
        Ok(Some(highlight))
    }

    fn change(&mut self, ids: &[String], change: impl Fn(&mut Note)) -> Result<()> {
        for note in self.open.config().booknotes.iter_mut().filter(|n| ids.contains(&n.id)) {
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
        self.results_in.clear();
        self.forget_ink();
        self.tell_notes();
        let progress = (self.number()? as f64, self.numbers() as f64);
        self.tell_place(progress)?;
        self.show()
    }

    fn tell_notes(&self) {
        let config = self.open.config();
        self.say(Tell::Notes(config.booknotes.iter().filter(|n| n.is_shown()).cloned().collect()));
    }

    fn bookmark(&mut self) -> Result<()> {
        let here = self.marks_here("bookmark")?;
        if here.is_empty() {
            let cfi = self.here()?;
            let text = match &self.doc {
                Doc::Epub(_) => {
                    let (i, place) = self.first_text()?;
                    let section = self.section(i)?;
                    place.map(|p| section.text_from(p, 128)).unwrap_or_default()
                }
                Doc::Pdf { .. } => {
                    let page = self.stand()?.0;
                    self.text(page).text_of(&(0..usize::MAX)).chars().take(128).collect()
                }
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
        let marked = |section: &mut Section, id: String, a: Place, b: Place, copy: bool| {
            let first = section.tile_of_place(a).unwrap_or(0);
            let last = if a == b { first } else { section.tile_of_place(b).unwrap_or(first).max(first) };
            Mark { id, part: Part::Epub(i, a, b), tiles: first..last + 1, copy }
        };
        if self.marks.contains_key(&i) {
            return Ok(());
        }
        let is_pdf = matches!(self.doc, Doc::Pdf { .. });
        let adjacent = usize::from(self.reflow.is_some());
        let notes: Vec<_> = self.open.config().booknotes.iter()
            .filter(|n| n.is_shown() && matches!(n.kind.as_str(), "annotation" | "bookmark"))
            .filter_map(|n| {
                let ranges = if self.source.is_some() && (!is_pdf || n.rest.contains_key(anchors::RANGES)) { anchors::ranges(n) } else { Vec::new() };
                let here = if !ranges.is_empty() { ranges.iter().any(|r| r[0].abs_diff(i) <= adjacent) }
                    else if self.source.is_some() { page_of(n) == Some(i) } else { self.doc.section_of(&n.cfi) == Some(i) };
                here.then(|| (n.clone(), ranges))
            }).collect();
        let mut marks = Vec::new();
        for (note, ranges) in notes {
            let mark = if !ranges.is_empty() {
                if is_pdf {
                    self.pdf_part(ranges.into_iter().filter(|r| r[0] == i))
                        .map(|part| Mark { id: note.id, part, tiles: 0..1, copy: false })
                } else {
                    let section = self.section(i)?;
                    section.pdf_places(&ranges).map(|(a, b)| marked(section, note.id, a, b, false))
                }
            } else if is_pdf {
                let text = self.text(i);
                // Its own place, if the page still says there what it said; else where its text is.
                let letters = |k: usize| note.rest.get("letters")?.get(k)?.as_u64().map(|v| v as usize);
                let kept = letters(0).zip(letters(1)).map(|(a, b)| a..b);
                let wanted = note.text.as_deref().unwrap_or_default();
                let range = kept.filter(|r| text.content.get(r.clone()).is_some() && text.text_of(r) == wanted)
                    .or_else(|| if note.kind == "bookmark" { Some(0..0) } else { text.find(wanted) });
                range.map(|range| Mark { id: note.id, part: Part::Pdf(i, range), tiles: 0..1, copy: false })
            } else {
                let from_pdf = self.reflow.is_some() && note.cfi.is_empty();
                let section = self.section(i)?;
                let range = if from_pdf {
                    let matches = section.every(note.text.as_deref().unwrap_or_default());
                    match matches.as_slice() { [only] => Some(*only), _ => None }
                } else {
                    section.find(&note.cfi)
                };
                range.map(|(a, b)| marked(section, note.id, a, b, false))
            };
            marks.extend(mark);
        }
        let everywhere: Vec<(String, String)> = self.open.config().booknotes.iter().filter(|n| !is_pdf && n.is_shown() && n.is_global()).map(|n| (n.id.clone(), n.text.clone().unwrap_or_default())).collect();
        for (id, text) in everywhere {
            let own = marks.iter().find(|m| m.id == id).map(|m| m.part.clone());
            let section = self.section(i)?;
            for (a, b) in section.every(&text) {
                if !matches!(own, Some(Part::Epub(_, from, to)) if (from, to) == (a, b)) {
                    marks.push(marked(section, id.clone(), a, b, true));
                }
            }
        }
        if !is_pdf && !self.names.is_empty() {
            let names = std::mem::take(&mut self.names);
            let section = self.section(i)?;
            marks.extend(section.named(&names).into_iter().map(|(a, b)| marked(section, NAMED.into(), a, b, true)));
            self.names = names;
        }
        self.marks.insert(i, marks);
        self.number_notes(i)
    }

    /// Gives the notes in a chapter their page that came without one, as KOReader's and drawings do.
    // ponytail: only once the chapter was seen; Readest goes through all of the book some seconds after it was opened.
    fn number_notes(&mut self, i: usize) -> Result<()> {
        let Doc::Epub(book) = &self.doc else { return Ok(()) };
        let book = book.clone();
        let bare: Vec<(String, String)> = self.open.config().booknotes.iter().filter(|n| n.is_shown() && n.page.is_none() && book.section_of(&n.cfi) == Some(i)).map(|n| (n.id.clone(), n.cfi.clone())).collect();
        if bare.is_empty() {
            return Ok(());
        }
        let tiles = self.tiles(i)? as f64;
        for (id, cfi) in bare {
            let section = self.section(i)?;
            let tile = section.find(&cfi).and_then(|(a, _)| section.tile_of_place(a)).unwrap_or(0) as f64;
            if let Some(note) = self.open.config().booknotes.iter_mut().find(|n| n.id == id && n.cfi == cfi) {
                note.page = Some(book.location(i, tile / tiles) as f64);
            }
        }
        self.tell_notes();
        Ok(())
    }

    /// The ids of the notes of a kind on the screen shown.
    fn marks_here(&mut self, kind: &str) -> Result<HashSet<String>> {
        let mut ids = self.notes_here()?;
        ids.retain(|id| self.open.config().booknotes.iter().any(|n| n.id == *id && n.kind == kind));
        Ok(ids)
    }

    fn notes_here(&mut self) -> Result<HashSet<String>> {
        let screen = self.screen(self.at)?;
        let mut ids = HashSet::new();
        for (i, tile) in screen {
            self.find_marks(i)?;
            ids.extend(self.marks[&i].iter().filter(|m| m.tiles.contains(&tile)).map(|m| m.id.clone()));
        }
        Ok(ids)
    }

    /// Which of a search's results are on the screen, and where.
    fn results_here(&mut self, screen: &[At]) -> Result<(Vec<Rect>, Option<(usize, usize)>)> {
        let (mut rects, mut ends) = (Vec::new(), None::<(usize, usize)>);
        if self.results.is_empty() {
            return Ok((rects, ends));
        }
        for i in screen.iter().map(|at| at.0).collect::<std::collections::BTreeSet<_>>() {
            if !self.results_in.contains_key(&i) {
                let results = self.results.clone();
                let adjacent = usize::from(self.reflow.is_some());
                let from = results.partition_point(|r| r.0 < i.saturating_sub(adjacent));
                let mut all = Vec::new();
                for (k, (source, spots)) in results.iter().enumerate().skip(from).take_while(|(_, r)| r.0 <= i + adjacent) {
                    for spot in spots {
                        let range = match spot {
                            Spot::Letters(page, range) if self.fixed() => {
                                all.push((k, Part::Pdf(*page, range.clone()), 0..1));
                                continue;
                            }
                            Spot::Letters(page, range) => self.section(i)?.pdf_places(&[[*page, range.start, range.end]]),
                            Spot::Cfi(cfi) if *source == i => self.section(i)?.find(cfi),
                            _ => None,
                        };
                        let Some((a, b)) = range else { continue };
                        let section = self.section(i)?;
                        let first = section.tile_of_place(a).unwrap_or(0);
                        let last = section.tile_of_place(b).unwrap_or(first).max(first);
                        all.push((k, Part::Epub(i, a, b), first..last + 1));
                    }
                }
                self.results_in.insert(i, all);
            }
            let here: Vec<_> = self.results_in[&i].iter().filter(|r| screen.iter().any(|at| at.0 == i && r.2.contains(&at.1))).map(|r| (r.0, r.1.clone())).collect();
            for (k, part) in here {
                let found = self.rects(&part)?;
                if !found.is_empty() {
                    ends = Some(ends.map_or((k, k), |e| (e.0.min(k), e.1.max(k))));
                    rects.extend(found);
                }
            }
        }
        Ok((rects, ends))
    }

    fn highlights(&mut self) -> Result<Vec<Shown>> {
        let mut here = self.marks_here("annotation")?;
        if !self.names.is_empty() {
            here.insert(NAMED.into());
        }
        if here.is_empty() {
            return Ok(Vec::new());
        }
        let mut parts: Vec<(String, Part, bool)> = Vec::new();
        let screen = self.screen(self.at)?;
        for (n, &(i, _)) in screen.iter().enumerate().filter(|(n, at)| !screen[..*n].iter().any(|b| b.0 == at.0)) {
            for mark in self.marks[&i].iter().filter(|m| here.contains(&m.id)) {
                let seen = || screen[n..].iter().any(|at| at.0 == i && mark.tiles.contains(&at.1));
                if seen() {
                    parts.push((mark.id.clone(), mark.part.clone(), mark.copy));
                }
            }
        }
        // What is chosen by its id is the note's own place, where that is in sight.
        parts.sort_by_key(|p| p.2);
        let mut out: Vec<Shown> = Vec::new();
        for (id, part, copy) in parts {
            let rects = self.rects(&part)?;
            if !copy && let Some(previous) = out.iter_mut().find(|h| h.id == id && !h.copy) {
                previous.rects.extend(rects);
                continue;
            }
            if id == NAMED {
                out.push(Shown { id, style: NAMED.into(), color: String::new(), note: String::new(), text: String::new(), global: false, copy: true, rects });
                continue;
            }
            out.extend(self.open.config().booknotes.iter().find(|n| n.id == id).and_then(|n| Shown::of(n, rects)).map(|s| Shown { copy, ..s }));
        }
        Ok(out)
    }

    fn tap(&mut self, x: f32, y: f32) -> Result<()> {
        if let Some(hit) = self.shown.iter().rev().find(|h| h.id != NAMED && h.rects.iter().any(|r| r.contains(x, y))) {
            self.say(Tell::Highlight(hit.id.clone()));
            return Ok(());
        }
        let Some(((i, tile), across, down)) = self.tile_at(x, y)? else { return Ok(()) };
        let (pdf_link, link) = match &self.doc {
            Doc::Epub(_) => (None, self.section(i)?.link_at(tile, across, down)),
            Doc::Pdf { pdf, .. } => (pdf.link_at(i, across, down), None),
        };
        match pdf_link {
            Some(Link::Book(page, _)) => return self.follow(page.parse().unwrap_or(0), None),
            Some(Link::Web(url)) => {
                self.say(Tell::Web(url));
                return Ok(());
            }
            None => {}
        }
        let Doc::Epub(book) = &self.doc else {
            if !self.tapped_ink(x, y)? {
                self.say(Tell::Blank(self.across(x, y)));
            }
            return Ok(());
        };
        let book = book.clone();
        let opens = self.style.settings.image_viewer_gesture != "longPress";
        let section = self.section(i)?;
        // A picture opens by itself, also where it is a link, unless that leads to a note.
        let is_note = link.is_some_and(|l| section.reference(l).is_note()) || section.written_at(tile, across, down).is_some();
        if opens && !is_note && let Some((node, table)) = section.medium_at(tile, across, down).filter(|m| !m.1 || link.is_none()) {
            if section.pages_of(node) >= 0.5 {
                self.say(Tell::Full(x, y));
                return Ok(());
            }
            return if table { self.show_table(&book, i, node) } else { self.show_picture(&book, i, node) };
        }
        let section = self.section(i)?;
        if let Some((a, b)) = section.hinted_at(tile, across, down).filter(|_| link.is_none()) {
            self.select(Some(Part::Epub(i, a, b)))?;
            self.say(Tell::LookUp);
            return Ok(());
        }
        if link.is_none() && !self.names.is_empty() {
            let named: Vec<Part> = self.marks.get(&i).into_iter().flatten().filter(|m| m.id == NAMED && m.tiles.contains(&tile)).map(|m| m.part.clone()).collect();
            for part in named {
                if self.rects(&part)?.iter().any(|r| r.contains(x, y)) {
                    self.select(Some(part))?;
                    self.say(Tell::LookUpName);
                    return Ok(());
                }
            }
        }
        let section = self.section(i)?;
        let Some(link) = link else {
            if let Some((text, by)) = section.written_at(tile, across, down) {
                let by = self.on_page((i, tile), by)?;
                self.open_note(vec![Noted::Text(text)], by)?;
            } else if !self.tapped_ink(x, y)? {
                self.say(Tell::Blank(self.across(x, y)));
            }
            return Ok(());
        };
        match section.link(link) {
            Some(Link::Book(path, fragment)) => {
                let Some(to) = book.spine.iter().position(|s| s.path == path) else {
                    return Err(format!("The link leads to {path}, which isn't a chapter of this book"));
                };
                let (reference, by) = (section.reference(link), section.lines_on(tile, link));
                if reference.is_note() {
                    let by = self.on_page((i, tile), by)?;
                    if self.open_note(vec![Noted::Link { section: to, fragment: fragment.clone(), reference }], by)? {
                        return Ok(());
                    }
                }
                self.follow(to, fragment.as_deref())
            }
            Some(Link::Web(url)) => {
                self.say(Tell::Web(url));
                Ok(())
            }
            None => Ok(()),
        }
    }

    /// Boxes on a tile of the screen, in the page area.
    fn on_page(&mut self, at: At, rects: Vec<Rect>) -> Result<Vec<Rect>> {
        let screen = self.screen(self.at)?;
        let places = self.places(&screen);
        let Some(k) = screen.iter().position(|a| *a == at) else { return Ok(Vec::new()) };
        let (place, scale) = places[k];
        Ok(rects.into_iter().map(|r| r.placed(scale, place.x, place.y)).collect())
    }

    /// Goes where a link leads, and marks that for a moment.
    fn follow(&mut self, section: usize, fragment: Option<&str>) -> Result<()> {
        if let (Doc::Epub(_), Some(f)) = (&self.doc, fragment) {
            self.reached = self.section(section)?.block_of(f).map(|(a, b)| Part::Epub(section, a, b));
        }
        self.link_jump = self.jumps + 1;
        self.jump(section, fragment)
    }

    /// Tells what the pointer is on, when that is something else than before.
    fn point(&mut self, x: f32, y: f32) -> Result<()> {
        let under = if let Some(over) = &mut self.over_page {
            over.under(x, y)
        } else if let Some(((i, tile), x, y)) = self.tile_at(x, y)? {
            if let Doc::Pdf { pdf, .. } = &self.doc {
                if pdf.link_at(i, x, y).is_some() { Under::Link } else if self.text(i).is_on(x, y) { Under::Text } else { Under::Nothing }
            } else {
                let section = self.section(i)?;
                if section.link_at(tile, x, y).is_some() { Under::Link } else if section.is_text(tile, x, y) { Under::Text } else { Under::Nothing }
            }
        } else {
            Under::Nothing
        };
        if std::mem::replace(&mut self.under, under) != under {
            self.say(Tell::Under(under));
        }
        Ok(())
    }

    /// The pictures a tile is shown by, and where each goes: one, or, of a page zoomed far in, those of
    /// its parts within `near` px of the window. A page's parts are numbered from 1.
    fn parts(&self, at: At, place: &(Rect, f32), near: f32) -> Vec<(At, Rect)> {
        let (seen, s) = (self.cropped(at, place), &self.style);
        // One that is zoomed into would come with its neighbors, each as large: of those only what is about to be seen is worth
        // the time and the memory.
        let window = s.width * s.height;
        let most = if self.zoom > 1.01 { 1.5 * window } else { 2.5 * window.max(500_000.0) };
        if matches!(self.doc, Doc::Epub(_)) || seen.width * seen.height <= most {
            return vec![(at, seen)];
        }
        // On whole pixels, so that they meet.
        let one = PART / s.scale;
        let cells = |from: f32, size: f32, room: f32| {
            let first = ((-near - from) / one).floor().max(0.0) as usize;
            let end = ((room + near - from).min(size) / one).ceil().max(0.0) as usize;
            first..end
        };
        let columns = (seen.width / one).ceil() as usize;
        let across = cells(seen.x, seen.width, s.width);
        cells(seen.y, seen.height, s.height).flat_map(|row| across.clone().map(move |column| (row, column))).map(|(row, column)| {
            let (x, y) = (column as f32 * one, row as f32 * one);
            // The parts of a second half are others.
            ((at.0, 2 + at.1 * 100_000 + row * columns + column), Rect { x: seen.x + x, y: seen.y + y, width: one.min(seen.width - x), height: one.min(seen.height - y) })
        }).collect()
    }

    fn is_comic(&self) -> bool {
        matches!(&self.doc, Doc::Pdf { pdf, .. } if pdf.is_comic())
    }

    /// Whether the empty margins of pages are cut off.
    fn trims(&self) -> bool {
        match &self.doc {
            Doc::Epub(_) => false,
            Doc::Pdf { pdf, .. } => if pdf.is_comic() { self.style.settings.trim_comic_margins } else { self.style.settings.trim_p_d_f_margins },
        }
    }

    /// One of those, where `place` is all of the page.
    fn painted(&mut self, key: At, rect: &Rect, place: &(Rect, f32)) -> Result<Painted<P>> {
        if let Some(p) = self.pictures.get(&key) {
            return Ok(p.clone());
        }
        if self.painting.passes {
            self.painting.missing = true;
            return Ok(self.blank());
        }
        if !self.fixed() {
            self.section(key.0)?;
        }
        // Whoever jumps far doesn't wait for what was painted there before.
        self.give_up(|k| k.0.abs_diff(key.0) <= 3);
        loop {
            self.order(&[(key, *rect, *place)]);
            self.collect(true)?;
            if let Some(p) = self.pictures.get(&key) {
                return Ok(p.clone());
            }
        }
    }

    /// Shows the page while it moves, with what is painted of it.
    fn pass(&mut self) -> Result<()> {
        (self.painting.passes, self.painting.missing) = (true, false);
        let shown = self.show();
        self.painting.passes = false;
        shown
    }

    fn show(&mut self) -> Result<()> {
        let mut page = crate::timed!(self.page()?, "puts a page together");
        if self.wide.on {
            self.spread(&mut page)?;
        }
        self.say(Tell::Page(Box::new(page)));
        Ok(())
    }

    fn page(&mut self) -> Result<Page<P>> {
        let screen = self.screen(self.at)?;
        // Where a pair of a PDF's pages starts, whichever of them was asked for.
        self.at = screen[0];
        let places = self.places(&screen);
        let mut tiles = Vec::new();
        let (whose, parts): (Vec<At>, Vec<Piece>) = screen.iter().zip(&places).flat_map(|(&at, place)| self.parts(at, place, 0.0).into_iter().map(move |(key, rect)| (at, (key, rect, *place)))).unzip();
        for (k, (key, rect, place)) in parts.iter().enumerate() {
            // The next ones, too, while this one is waited for.
            self.order(&parts[k..]);
            if self.painting.passes && !self.pictures.contains_key(key) && let Some(tile) = self.beneath(whose[k], *rect, place) {
                self.painting.missing = true;
                tiles.push(tile);
                continue;
            }
            let (image, covered, paper) = self.painted(*key, rect, place)?;
            let ratio = if self.fixed() { 1.0 } else { place.1 };
            tiles.push(Tile { image, covered, paper, rect: *rect, ratio, of: None });
        }
        let beyond = if self.fixed() || self.zoom > 1.0 { (self.beyond(false)?, self.beyond(true)?) } else { (0.0, 0.0) };
        self.shown = self.highlights()?;
        let selected = match self.selected.clone() {
            Some(part) => Some((self.rects(&part)?, self.lit(&part)?, self.shapes(&part)?)),
            None => None,
        };
        let marked = [self.found.clone(), self.reached.clone(), self.spoken.clone()].map(|part| part.map_or(Ok(Vec::new()), |part| self.rects(&part)));
        let [found, reached, spoken] = marked;
        let (found, reached, spoken, ahead) = (found?, reached?, spoken?, self.ahead()?);
        let (all, results) = self.results_here(&screen)?;
        let found = if self.results.is_empty() { found } else { all };
        let columns = self.columns(&screen, &places)?;
        let mut wide = Vec::new();
        if !self.fixed() {
            for (&(i, tile), &(place, scale)) in screen.iter().zip(&places) {
                wide.extend(self.section(i)?.wide(tile).into_iter().map(|w| Wide { rect: w.rect.placed(scale, place.x, place.y), ..w }));
            }
        }
        let ((number, numbers), printed, contents) = (self.told_number()?, self.printed()?, self.contents_entry());
        let left = self.left(contents)?;
        let (i, part) = self.progress()?;
        let progress = match &self.doc {
            Doc::Epub(book) => book.progress(i, part),
            Doc::Pdf { pdf, .. } => (i + 1) as f64 / pdf.pages() as f64,
        };
        let back = self.back.last().cloned().map(|cfi| {
            let section = self.doc.section_of(&cfi).unwrap_or(0);
            self.toc().iter().rposition(|t| t.section <= section)
        });
        let (ink, picked) = self.inked()?;
        let ended = match self.ended.clone() {
            Some(part) => {
                let primary = style::hex(self.style.link);
                Some(Shown { global: false, copy: false, id: String::new(), style: "underline".into(), color: primary, note: String::new(), text: String::new(), rects: self.rects(&part)? }).filter(|s| !s.rects.is_empty())
            }
            None => None,
        };
        let fraction = |n: f32, of: f32| if of > 0.0 { (n / of).clamp(0.0, 1.0) } else { 0.0 };
        let viewport = Viewport {
            reflow: self.reflow, section: i, part, zoom: if self.fixed() { self.zoom } else { 1.0 }, size: (self.style.width, self.style.height),
            strip: self.flows().then_some((self.at, self.over.1)),
            pan: (fraction(self.over.0, if self.sideways() { beyond.1 } else { beyond.0 }), fraction(self.over.1, beyond.1)),
        };
        Ok(Page {
            viewport, font_size: self.style.settings.default_font_size, read_at: self.read_at, selected,
            ink, picked, drawn: self.ink.drawn, board: self.board()?, undoes: (self.next_change(false)?.is_some(), self.next_change(true)?.is_some()), tiles, number, numbers, printed, left, progress, found, results, reached, spoken, ahead, columns, wide, back,
            note: self.popup(),
            contents,
            highlights: self.shown.iter().cloned().chain(ended).collect(),
            bookmarked: !self.marks_here("bookmark")?.is_empty(),
            noted: self.notes_here()?,
            can_go_forward: !self.forward.is_empty(),
            jumps: self.jumps,
            linked: self.jumps != 0 && self.jumps == self.link_jump,
            zoom: self.zoom,
            strip: self.flows().then(|| self.window().0),
            strip_seen: self.flows().then(|| self.window()),
            size: (self.style.width, self.style.height),
            scrolls: self.scrolled()?,
            end: self.at_end()?,
            beyond: (beyond.0.max(0.0), beyond.1.max(0.0)),
            above: if self.flows() { 0.0 } else { self.over.1 },
            aside: self.over.0,
            sideways: self.sideways(),
            turned: std::mem::take(&mut self.turned),
            rtl: self.rtl(),
            vertical: false,
            spread: !self.flows() && if self.fixed() { screen.len() > 1 } else { let g = Geometry::new(&self.style); g.columns == 2 && g.stacked == self.style.vertical },
        })
    }

    /// The last contents entry at or before the page shown.
    fn contents_entry(&mut self) -> Option<usize> {
        let list: Vec<_> = self.toc().iter().map(|t| (t.section, t.fragment.clone())).collect();
        self.last_before(&list)
    }

    /// The chapter that is so many tiles on from one, and whether all up to there are laid out; if not, it is the first that isn't.
    fn reach(&self, (mut i, tile): At, by: isize) -> (usize, bool) {
        if self.fixed() {
            return (i, true);
        }
        let mut tile = tile as isize + by;
        loop {
            let Some(section) = self.sections.get(&i) else { return (i, false) };
            let tiles = section.tiles() as isize;
            if tile >= tiles && i + 1 < self.sections_of_book() {
                (i, tile) = (i + 1, tile - tiles);
            } else if tile < 0 && i > 0 {
                i -= 1;
                tile += self.sections.get(&i).map_or(0, |s| s.tiles() as isize);
            } else {
                return (i, true);
            }
        }
    }

    /// Has the screens around this one painted that aren't yet, and the chapters laid out that come next.
    fn paint_ahead(&mut self) -> bool {
        if self.wide.on {
            self.paint_beyond();
            return false;
        }
        // A chapter that fails to load says so when the reader gets to it.
        let here = self.screen(self.at).unwrap_or_default();
        let mut around = here.clone();
        let (Some(&first), Some(&last)) = (here.first(), here.last()) else { return false };
        // Tiles of a strip are about as high as the window. A long chapter takes as long as it takes to fling through a few.
        let one = if self.flows() || self.fixed() { 1 } else { Geometry::new(&self.style).columns as isize };
        let far = match (self.flows(), self.upward) {
            (true, false) => (-2, 5),
            (true, true) => (-5, 2),
            _ => (-one, 2 * one),
        };
        let mut ends = [self.reach(first, far.0), self.reach(last, far.1)];
        let (from, mut to) = (ends[0].0, ends[1].0);
        if !self.upward {
            ends.reverse();
        }
        for (next, _) in ends.into_iter().filter(|e| !e.1) {
            self.order_chapter(next);
        }
        // One PDF page can fill many screens. Use the same idle worker
        // to keep two source pages ready, nearest first, across turns.
        if self.reflow.is_some() {
            let until = (last.0 + 2).min(self.sections_of_book() - 1);
            to = to.max(until);
            for next in last.0 + 1..=until {
                if !self.sections.contains_key(&next) && self.order_chapter(next) {
                    break;
                }
            }
        }
        // Near the start there is no second page behind us to prepare.
        let backwards = self.upward && (self.flows() || self.fixed() && first.0 > 1);
        for by in if backwards { [-1, 1, -2] } else { [1, -1, 2] } {
            let edge = if by > 0 { last } else { first };
            if !self.reach(edge, by * one).1 {
                continue;
            }
            if self.flows() {
                around.extend(self.after(edge, by).ok().flatten());
            } else if let Some(at) = self.turned(self.at, by).ok().flatten() {
                around.extend(self.screen(at).unwrap_or_default());
            }
        }
        // Of a page zoomed far in, what is seen; then the small pictures, then what is about the window; and nothing of the
        // others, whose place isn't known yet.
        let (mut parts, mut next): (Vec<Piece>, Vec<Piece>) = Default::default();
        for (k, &at) in around.iter().enumerate() {
            let screen = if k < here.len() || self.flows() { here.clone() } else { self.screen(at).unwrap_or_default() };
            let places = self.places(&screen);
            let place = match screen.iter().position(|a| *a == at) {
                Some(k) => places[k],
                None => self.place_beyond(&here, at),
            };
            let there = self.parts(at, &place, if k < here.len() || self.flows() { self.border() } else { 0.0 });
            if k < here.len() {
                parts.extend(self.parts(at, &place, 0.0).into_iter().map(|(key, rect)| (key, rect, place)));
            }
            if k < here.len() || self.flows() || there.first().is_some_and(|p| p.0 == at) {
                next.extend(there.into_iter().map(|(key, rect)| (key, rect, place)));
            }
        }
        if parts.iter().any(|p| !here.contains(&p.0)) {
            parts.extend(self.all_under().unwrap_or_default());
        }
        parts.append(&mut next);
        self.pictures.retain(|key, _| parts.iter().any(|p| p.0 == *key));
        self.give_up(|key| parts.iter().any(|p| p.0 == *key));
        let i = self.at.0;
        self.forget_chapters(|k| k.abs_diff(i) <= 1 || (from..=to).contains(&k));
        self.marks.retain(|&k, _| k.abs_diff(i) <= 1 || around.iter().any(|a| a.0 == k));
        self.order(&parts);
        parts.iter().all(|p| self.pictures.contains_key(&p.0)) && self.ink_ahead(&around)
    }

    /// False when there was nothing to save.
    fn save(&mut self) -> bool {
        if !std::mem::take(&mut self.unsaved) {
            return false;
        }
        if let Err(e) = self.open.save() {
            self.say(Tell::Failed(e));
        }
        true
    }
}

/// The page of a note in a PDF, from 0: by its CFI, or the number beside it.
fn page_of(note: &Note) -> Option<usize> {
    if let Some(p) = note.rest.get(anchors::RANGES).and_then(|v| v.get(0)?.get(0)?.as_u64()) {
        return Some(p as usize);
    }
    if !note.cfi.is_empty() {
        return cfi::section(&note.cfi);
    }
    note.page.filter(|p| *p >= 1.0).map(|p| p as usize - 1)
}

pub fn page_cfi(page: usize) -> String {
    format!("epubcfi(/6/{})", 2 * (page + 1))
}
