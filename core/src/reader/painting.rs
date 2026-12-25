//! A PDF's pages are painted on a thread of their own, so that a strip goes on moving meanwhile.

use super::*;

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
    /// Whether one is being painted: never more, so that what shows by then comes next.
    pub busy: bool,
    /// Counts the looks: a page painted by the last one is of no use.
    pub made: u32,
    /// A page that shows is still to come.
    pub missing: bool,
    /// The strip moves, and doesn't wait for a page.
    pub passes: bool,
}

impl<P: Clone + Send + 'static> Painting<P> {
    /// Its thread ends when this does.
    pub fn new<'s>(scope: &'s thread::Scope<'s, '_>, pdf: &'s Pdf, picture: &'s (impl Fn(Image) -> P + Sync)) -> Self {
        let (jobs, to_do) = mpsc::channel::<Job>();
        let (did, done) = mpsc::channel();
        let run = move || {
            let mut painter = Painter::new(pdf);
            for job in to_do {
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
        thread::Builder::new().name("pages".into()).stack_size(32 << 20).spawn_scoped(scope, run).expect("a thread for the pages");
        Self { jobs, done, busy: false, made: 0, missing: false, passes: false }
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

    /// Has a part of a page painted, unless another one is; `place` is all of the page.
    pub(super) fn order(&mut self, key: At, rect: &Rect, place: &(Rect, f32)) {
        let (look, comic, screen) = (self.page_look(), self.is_comic(), self.style.scale);
        let Some(painting) = self.painting.as_mut().filter(|p| !p.busy) else { return };
        let pixels = |v: f32| (v * screen).round();
        let part = pdf::Part {
            x: pixels(rect.x - place.0.x) as i32,
            y: pixels(rect.y - place.0.y) as i32,
            width: pixels(rect.width).min(8192.0) as u16,
            height: pixels(rect.height).min(8192.0) as u16,
        };
        painting.busy = painting.jobs.send(Job { key, scale: place.1 * screen, screen, part, look, comic, made: painting.made }).is_ok();
    }

    /// Takes in what was painted, if anything; `waits` for it.
    pub(super) fn collect(&mut self, waits: bool) -> Result<bool> {
        let Some(painting) = &mut self.painting else { return Ok(false) };
        let (key, made, picture) = match (waits, painting.done.try_recv()) {
            (_, Ok(done)) => done,
            (true, Err(mpsc::TryRecvError::Empty)) => painting.done.recv().map_err(|e| e.to_string())?,
            (true, Err(e)) => return Err(e.to_string()),
            (false, Err(e)) => {
                painting.busy &= e == mpsc::TryRecvError::Empty;
                return Ok(false);
            }
        };
        painting.busy = false;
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
