//! A PDF's pages are painted on threads of their own, so that a strip goes on moving meanwhile.

use super::*;
use crate::library::lock;
use std::sync::{LazyLock, Mutex};

/// How many are painted at once: more than three pages are hardly seen together, and small devices
/// have other things to do. Each painter keeps the letters it has painted, up to about 10 MB.
static PAINTERS: LazyLock<usize> = LazyLock::new(|| thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(2, 3));

pub(super) struct Job {
    key: At,
    /// Pixels to a point of the page, and to one of the screen's.
    scale: f32,
    screen: f32,
    part: pdf::Part,
    look: pdf::Look,
    comic: bool,
    made: u32,
}

/// A picture painted, for which place, and by which look.
type Done<P> = (At, u32, Painted<P>);

pub(super) struct Painting<P> {
    jobs: mpsc::Sender<Job>,
    done: mpsc::Receiver<Done<P>>,
    /// What is being painted, and by which look: no more than there are painters, so that what shows
    /// by then comes next.
    pub busy: Vec<(At, u32)>,
    /// Counts the looks: a page painted by the last one is of no use.
    pub made: u32,
    /// A page that shows is still to come.
    pub missing: bool,
    /// The strip moves, and doesn't wait for a page.
    pub passes: bool,
}

impl<P: Clone + Send + 'static> Painting<P> {
    /// Its threads end when this does.
    pub fn new<'s>(scope: &'s thread::Scope<'s, '_>, pdf: &'s Pdf, picture: &'s (impl Fn(Image) -> P + Sync)) -> Self {
        let (jobs, to_do) = mpsc::channel::<Job>();
        let (did, done) = mpsc::channel();
        let to_do = Arc::new(Mutex::new(to_do));
        let run = move || {
            let mut painter = Painter::new(pdf);
            loop {
                let Ok(job) = lock(&to_do).recv() else { break };
                let mut image = painter.paint(job.key.0, job.scale, Some(job.part), &job.look);
                let paper = paper(&job.look);
                if !job.comic {
                    take_out_paper(&mut image, paper);
                }
                let covered = Arc::new(Covered::of(&image, image.width as f32 / job.screen));
                if did.send((job.key, job.made, (picture(image), covered, Some(paper)))).is_err() {
                    break;
                }
            }
        };
        for _ in 0..*PAINTERS {
            thread::Builder::new().name("pages".into()).stack_size(32 << 20).spawn_scoped(scope, run.clone()).expect("a thread for the pages");
        }
        Self { jobs, done, busy: Vec::new(), made: 0, missing: false, passes: false }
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
        let Some(painting) = &mut self.painting else { return };
        let pixels = |v: f32| (v * screen).round();
        for (key, rect, place) in parts {
            if painting.busy.len() == *PAINTERS {
                break;
            }
            let this = (*key, painting.made);
            if self.pictures.contains_key(key) || painting.busy.contains(&this) {
                continue;
            }
            let part = pdf::Part {
                x: pixels(rect.x - place.0.x) as i32,
                y: pixels(rect.y - place.0.y) as i32,
                width: pixels(rect.width).min(8192.0) as u16,
                height: pixels(rect.height).min(8192.0) as u16,
            };
            if painting.jobs.send(Job { key: *key, scale: place.1 * screen, screen, part, look: look.clone(), comic, made: painting.made }).is_ok() {
                painting.busy.push(this);
            }
        }
    }

    /// Takes in what was painted, if anything; `waits` for it.
    pub(super) fn collect(&mut self, waits: bool) -> Result<bool> {
        let Some(painting) = &mut self.painting else { return Ok(false) };
        let (key, made, picture) = match (waits, painting.done.try_recv()) {
            (_, Ok(done)) => done,
            (true, Err(mpsc::TryRecvError::Empty)) => painting.done.recv().map_err(|e| e.to_string())?,
            (true, Err(e)) => return Err(e.to_string()),
            (false, Err(e)) => {
                if e == mpsc::TryRecvError::Disconnected {
                    painting.busy.clear();
                }
                return Ok(false);
            }
        };
        painting.busy.retain(|b| *b != (key, made));
        if made == painting.made {
            self.pictures.insert(key, picture);
        }
        Ok(true)
    }

    /// Nothing that was painted fits any more.
    pub(super) fn paint_anew(&mut self) {
        self.pictures.clear();
        if let Some(p) = &mut self.painting {
            p.made += 1;
        }
    }

    /// Paper alone, for a page that is still to come.
    pub(super) fn blank(&self) -> Painted<P> {
        let image = Image { width: 1, height: 1, opaque: false, pixels: vec![0; 4] };
        let covered = Arc::new(Covered::of(&image, 1.0));
        ((self.picture)(image), covered, Some(paper(&self.page_look())))
    }
}
