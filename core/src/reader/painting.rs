//! Pages are painted, and an EPUB's chapters laid out, on threads of their own, so that what is
//! read goes on moving meanwhile.

use super::*;
use crate::{library::lock, section::Drawn};
use std::sync::{LazyLock, Mutex, atomic::Ordering::Relaxed};

/// How many are painted at once: more than three pages are hardly seen together, and small devices
/// have other things to do. Each painter keeps the letters of a PDF it has painted, up to about 10 MB.
static PAINTERS: LazyLock<usize> = LazyLock::new(|| thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(2, 3));

/// How many pages were given up while they were painted, for reports.
static GIVEN_UP: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

pub fn given_up() -> usize {
    GIVEN_UP.load(Relaxed)
}

enum What {
    /// Of a PDF, with pixels to a point of the page.
    Page { scale: f32, part: pdf::Part, look: pdf::Look, comic: bool },
    Tile(Drawn),
}

enum Job {
    /// With pixels to a point of the screen.
    Paint { key: At, made: u32, screen: f32, what: What, stop: pdf::Stop },
    LayOut { book: Arc<Book>, chapter: usize, made: u32, style: Box<PageStyle>, fonts: FontContext },
    Contents(Arc<Book>),
    Thumb(usize, PathBuf),
    /// To take apart a long one takes milliseconds, too.
    Forget(Vec<Section>),
}

/// For which place, and by which look.
enum Done<P> {
    /// None: it was given up.
    Picture(At, u32, Option<Painted<P>>),
    /// None: it can't be laid out.
    Chapter(usize, u32, Option<Box<Section>>),
    /// Where the entries of the contents are.
    Contents(Vec<(usize, f64)>),
    Thumb(usize, P),
}

pub(super) struct Painting<P> {
    jobs: mpsc::Sender<Job>,
    done: mpsc::Receiver<Done<P>>,
    /// What is being painted, and by which look: no more than there are painters, so that what shows
    /// by then comes next.
    busy: Vec<(At, u32, pdf::Stop)>,
    /// The chapter that is being laid out: one at a time, so that pages go on being painted.
    laying: Option<(usize, u32)>,
    /// Chapters that can't be.
    broken: Vec<usize>,
    /// The contents' entries are being found.
    finding: bool,
    /// A small picture is being made.
    pub thumbs: bool,
    /// Counts the looks: a page painted by the last one is of no use.
    made: u32,
    /// A page that shows is still to come.
    pub missing: bool,
    /// The strip moves, and doesn't wait for a page.
    pub passes: bool,
}

impl<P: Clone + Send + 'static> Painting<P> {
    /// Its threads end when this does.
    pub fn new<'s>(scope: &'s thread::Scope<'s, '_>, pdf: Option<&'s Pdf>, picture: &'s (impl Fn(Image) -> P + Sync)) -> Self {
        let (jobs, to_do) = mpsc::channel::<Job>();
        let (did, done) = mpsc::channel();
        let to_do = Arc::new(Mutex::new(to_do));
        let run = move || {
            crate::give_way();
            let mut painter = pdf.map(Painter::new);
            loop {
                let Ok(job) = lock(&to_do).recv() else { break };
                let done = match job {
                    Job::Paint { key, made, .. } if matches!(&job, Job::Paint { stop, .. } if stop.load(Relaxed)) => Done::Picture(key, made, None),
                    Job::Paint { key, made, screen, what, stop } => {
                        let (image, paper) = match what {
                            What::Tile(drawn) => {
                                let image = crate::timed!(drawn.paint(), "paints {key:?}");
                                let paper = image.opaque.then(|| [image.pixels[0], image.pixels[1], image.pixels[2]]);
                                (image, paper)
                            }
                            What::Page { scale, part, look, comic } => {
                                let painted = crate::timed!(painter.as_mut().expect("a PDF").paint_until(key.0, scale, Some(part), &look, Some(&stop)), "paints page {key:?}, {} x {}", part.width, part.height);
                                let Some(mut image) = painted else {
                                    GIVEN_UP.fetch_add(1, Relaxed);
                                    if did.send(Done::Picture(key, made, None)).is_err() {
                                        break;
                                    }
                                    continue;
                                };
                                let paper = paper(&look);
                                if !comic {
                                    crate::timed!(take_out_paper(&mut image, paper), "takes out paper of {key:?}");
                                }
                                (image, Some(paper))
                            }
                        };
                        let covered = crate::timed!(Arc::new(Covered::of(&image, image.width as f32 / screen)), "finds what is covered on {key:?}");
                        Done::Picture(key, made, Some((crate::timed!(picture(image), "makes a picture of {key:?}"), covered, paper)))
                    }
                    Job::LayOut { book, chapter, made, style, fonts } => {
                        let lay_out = || Section::load(&book, chapter, &style, &fonts).map(Box::new);
                        // One that is too much for it is met again when the reader gets there, if ever.
                        let section = crate::timed!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(lay_out)), "lays out chapter {chapter}");
                        Done::Chapter(chapter, made, section.ok().and_then(|s| s.ok()))
                    }
                    Job::Thumb(page, file) => {
                        let make = || super::thumbs::make(painter.as_mut().expect("a PDF"), pdf.expect("a PDF"), page, &file);
                        let image = crate::timed!(std::panic::catch_unwind(std::panic::AssertUnwindSafe(make)), "makes a small picture of {page}");
                        Done::Thumb(page, picture(image.unwrap_or(Image { width: 1, height: 1, opaque: true, pixels: vec![255; 4] })))
                    }
                    Job::Contents(book) => Done::Contents(book.parts_of_contents()),
                    Job::Forget(sections) => {
                        drop(sections);
                        continue;
                    }
                };
                if did.send(done).is_err() {
                    break;
                }
            }
        };
        for _ in 0..*PAINTERS {
            // Layout recurses through a page's elements; some books nest them deep.
            thread::Builder::new().name("pages".into()).stack_size(32 << 20).spawn_scoped(scope, run.clone()).expect("a thread for the pages");
        }
        Self { jobs, done, busy: Vec::new(), laying: None, broken: Vec::new(), finding: false, thumbs: false, made: 0, missing: false, passes: false }
    }
}

impl<P> Painting<P> {
    /// Something is still to come from there.
    pub fn works(&self) -> bool {
        !self.busy.is_empty() || self.laying.is_some() || self.finding || self.thumbs
    }

    pub fn paints(&self) -> bool {
        !self.busy.is_empty()
    }

    pub fn make_thumb(&mut self, page: usize, file: PathBuf) {
        self.thumbs = self.jobs.send(Job::Thumb(page, file)).is_ok();
    }

    pub fn find_contents(&mut self, book: &Arc<Book>) {
        self.finding = self.finding || self.jobs.send(Job::Contents(book.clone())).is_ok();
    }
}

fn paper(look: &pdf::Look) -> [u8; 3] {
    look.colors.map_or([if look.invert { 0 } else { 255 }; 3], |c| c.0)
}

impl<P: Clone> Reader<'_, P> {
    fn page_look(&self) -> pdf::Look {
        let s = &self.style.settings;
        pdf::Look { colors: (s.apply_theme_to_p_d_f && !self.is_comic()).then_some((self.style.paper, self.style.ink)), invert: self.style.dark && s.invert_img_color_in_dark, contrast: s.contrast }
    }

    /// Has the first of these painted that aren't yet, as many as go at once.
    pub(super) fn order(&mut self, parts: &[Piece]) {
        let (look, comic, screen) = (self.page_look(), self.is_comic(), self.style.scale);
        let painting = &mut self.painting;
        let pixels = |v: f32| (v * screen).round();
        for (key, rect, place) in parts {
            if painting.busy.len() == *PAINTERS {
                break;
            }
            if self.pictures.contains_key(key) || painting.busy.iter().any(|b| (b.0, b.1) == (*key, painting.made)) {
                continue;
            }
            let what = match &self.doc {
                Doc::Epub(_) => {
                    let Some(section) = self.sections.get_mut(&key.0) else { continue };
                    What::Tile(section.drawn(key.1))
                }
                Doc::Pdf { .. } => {
                    let part = pdf::Part {
                        x: pixels(rect.x - place.0.x) as i32,
                        y: pixels(rect.y - place.0.y) as i32,
                        width: pixels(rect.width).min(8192.0) as u16,
                        height: pixels(rect.height).min(8192.0) as u16,
                    };
                    What::Page { scale: place.1 * screen, part, look: look.clone(), comic }
                }
            };
            let stop = pdf::Stop::default();
            if painting.jobs.send(Job::Paint { key: *key, made: painting.made, screen, what, stop: stop.clone() }).is_ok() {
                painting.busy.push((*key, painting.made, stop));
            }
        }
    }

    /// What is being painted and isn't `wanted` any more makes room for what is: a hard page can take a second.
    pub(super) fn give_up(&self, wanted: impl Fn(&At) -> bool) {
        for (key, made, stop) in &self.painting.busy {
            if *made != self.painting.made || !wanted(key) {
                stop.store(true, Relaxed);
            }
        }
    }

    /// Has a chapter laid out, if none is.
    pub(super) fn order_chapter(&mut self, chapter: usize) -> bool {
        let (Doc::Epub(book), painting) = (&self.doc, &self.painting) else { return false };
        if painting.laying.is_some() || painting.broken.contains(&chapter) {
            return false;
        }
        let job = Job::LayOut { book: book.clone(), chapter, made: painting.made, style: Box::new(self.style.clone()), fonts: self.fonts().clone() };
        let sent = painting.jobs.send(job).is_ok();
        if sent {
            self.painting.laying = Some((chapter, painting.made));
        }
        sent
    }

    /// Waits for a chapter if it is being laid out.
    pub(super) fn wait_for_chapter(&mut self, chapter: usize) -> Result<()> {
        while self.painting.laying == Some((chapter, self.painting.made)) {
            self.collect(true)?;
        }
        Ok(())
    }

    pub(super) fn let_go(&self, chapter: Option<Section>) {
        let _ = self.painting.jobs.send(Job::Forget(chapter.into_iter().collect()));
    }

    /// Lets go of chapters that aren't `kept`.
    pub(super) fn forget_chapters(&mut self, kept: impl Fn(usize) -> bool) {
        let gone: Vec<_> = self.sections.extract_if(|i, _| !kept(*i)).map(|(_, s)| s).collect();
        if !gone.is_empty() {
            let _ = self.painting.jobs.send(Job::Forget(gone));
        }
    }

    /// Takes in what was painted or laid out, if anything; `waits` for it.
    pub(super) fn collect(&mut self, waits: bool) -> Result<bool> {
        let painting = &mut self.painting;
        let done = match (waits, painting.done.try_recv()) {
            (_, Ok(done)) => done,
            (true, Err(mpsc::TryRecvError::Empty)) => painting.done.recv().map_err(|e| e.to_string())?,
            (true, Err(e)) => return Err(e.to_string()),
            (false, Err(e)) => {
                if e == mpsc::TryRecvError::Disconnected {
                    (painting.busy, painting.laying, painting.finding, painting.thumbs) = (Vec::new(), None, false, false);
                }
                return Ok(false);
            }
        };
        match done {
            Done::Picture(key, made, picture) => {
                painting.busy.retain(|b| (b.0, b.1) != (key, made));
                if let Some(picture) = picture && made == painting.made {
                    self.pictures.insert(key, picture);
                }
            }
            Done::Chapter(chapter, made, section) => {
                painting.laying = None;
                let anew = self.beside.making == Some(chapter);
                if anew {
                    self.beside.making = None;
                }
                match section {
                    Some(section) if anew => self.beside.fresh = Some((chapter, *section)),
                    _ if made != painting.made => {}
                    Some(section) => drop(self.sections.entry(chapter).or_insert(*section)),
                    None => painting.broken.push(chapter),
                }
            }
            Done::Thumb(page, picture) => {
                painting.thumbs = false;
                self.say(Tell::Thumb(page, picture));
            }
            Done::Contents(parts) => {
                painting.finding = false;
                (self.parts_of_contents, self.numbered) = (parts, false);
            }
        }
        Ok(true)
    }

    /// Nothing that was painted fits any more.
    pub(super) fn paint_anew(&mut self) {
        self.pictures.clear();
        self.painting.made += 1;
        self.give_up(|_| false);
        self.painting.broken.clear();
    }

    /// The pages are to be painted larger or smaller. What is under them stays, and becomes one that is as large as the window.
    pub(super) fn paint_larger(&mut self) {
        let (old, fits) = (std::mem::take(&mut self.pictures), self.fixed() && (0.7..1.1).contains(&self.zoom));
        self.paint_anew();
        for (key, picture) in old {
            if spread::is_under(key) {
                self.pictures.insert(key, picture);
            } else if fits && key.1 < 2 {
                self.pictures.entry(spread::under(key)).or_insert(picture);
            }
        }
    }

    /// Paper alone, for a page that is still to come.
    pub(super) fn blank(&self) -> Painted<P> {
        let image = Image { width: 1, height: 1, opaque: false, pixels: vec![0; 4] };
        let covered = Arc::new(Covered::of(&image, 1.0));
        ((self.picture)(image), covered, self.fixed().then(|| paper(&self.page_look())))
    }
}
