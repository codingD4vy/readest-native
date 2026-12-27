//! How long a page is read, and how fast: Readest's ReadingStatsTracker, and its TtsStatsRecorder for what is listened to.

use super::*;
use crate::{speech::text::Line, stats::{self, Read, Speed, Tracker}};

#[derive(Default)]
pub(super) struct Timed {
    tracker: Tracker,
    /// Until when the page that is shown counts as read.
    until: Option<Instant>,
    stand: Option<Stand>,
    /// Of a strip that moves: what was read since a screen of it began.
    screen: Option<(Stand, u64)>,
    voice: Option<Voice>,
    /// The word flashed where this page began, and since when.
    flash: Option<(usize, u64)>,
    /// What a page usually takes the reader, in seconds.
    pub usual: Option<f64>,
}

/// What is shown: from where to where.
#[derive(Clone)]
struct Stand {
    section: usize,
    place: Option<Place>,
    /// How far down a strip, and how much of it is seen; or where pages begin, and those after them.
    down: f32,
    high: f32,
    next: Option<At>,
    since: u64,
}

struct Voice {
    line: usize,
    since: u64,
    told: Instant,
    unit: &'static str,
    count: u64,
    lang: String,
    said: Vec<Speed>,
}

fn ms() -> u64 {
    crate::library::now()
}

impl<P: Clone> Reader<'_, P> {
    fn was_read(&self, reads: Vec<Read>) {
        if !reads.is_empty() {
            (self.tell)(Tell::Read(reads));
        }
    }

    /// The page shown is read from now on, and the one before it was, up to now.
    pub(super) fn read_here(&mut self) -> Result<()> {
        if self.timed.voice.is_some() || self.alone.flashes() {
            return Ok(());
        }
        let (page, pages) = (self.number()?, self.numbers());
        self.time_page()?;
        let read = self.timed.tracker.page(page, pages, ms() / 1000);
        self.was_read(read);
        self.timed.until = Some(Instant::now() + Duration::from_secs(stats::IDLE));
        Ok(())
    }

    /// For how long there is nothing to do about it.
    pub(super) fn reads_for(&self) -> Duration {
        self.timed.until.map_or(Duration::MAX, |u| u.saturating_duration_since(Instant::now()))
    }

    /// It lies there too long to be read.
    pub(super) fn read_no_more(&mut self) {
        let over = self.timed.until.is_some_and(|u| u <= Instant::now());
        if over {
            self.end_of_reading();
        }
    }

    pub(super) fn end_of_reading(&mut self) {
        if let Some(v) = self.timed.voice.take() {
            v.said.into_iter().for_each(|s| self.timed.tracker.sample(s));
        }
        self.timed.until = None;
        let read = self.timed.tracker.end(ms() / 1000);
        self.was_read(read);
    }

    /// The page goes on being read, but not how fast.
    pub(super) fn look_away(&mut self) {
        (self.timed.stand, self.timed.screen) = (None, None);
    }

    /// If one page came after the other, that one was read: so many words in so long.
    fn time_page(&mut self) -> Result<()> {
        let Doc::Epub(book) = &self.doc else { return Ok(()) };
        let lang = book.metadata.languages.first().cloned().unwrap_or_default();
        let since = ms();
        let (section, place) = self.first_text()?;
        let (first, down, high, next) = if self.flows() {
            (self.at, self.stand()?.1, self.window().1, None)
        } else {
            let screen = self.screen(self.at)?;
            let last = *screen.last().unwrap_or(&self.at);
            (self.at, 0.0, 0.0, self.after(last, 1)?)
        };
        let flows = self.flows();
        let now = Stand { section, place, down, high, next, since };
        let Some(old) = self.timed.stand.replace(now.clone()) else { return Ok(()) };
        if old.place == now.place && old.section == section {
            // Only its size changed, or it is the same again.
            if let Some(stand) = &mut self.timed.stand {
                stand.since = old.since;
            }
            return Ok(());
        }
        let follows = if !flows {
            old.next == Some(first)
        } else if section == old.section {
            down > old.down && down <= old.down + old.high + 1.0
        } else {
            section == old.section + 1 && down <= high && old.down + old.high + 1.0 >= self.section(old.section)?.strip().0
        };
        if !follows {
            self.timed.screen = None;
            return Ok(());
        }
        let passed = self.passed(&old, &now)?;
        let (unit, count, lang) = stats::count(&passed, &lang);
        let mut sample = Speed { lang, unit: unit.into(), count, duration_ms: since.saturating_sub(old.since), start_time_ms: old.since };
        if flows {
            let (start, so_far) = self.timed.screen.take().unwrap_or((old, 0));
            sample.count += so_far;
            if section == start.section && down < start.down + start.high {
                self.timed.screen = Some((start, sample.count));
                return Ok(());
            }
            (sample.start_time_ms, sample.duration_ms) = (start.since, since.saturating_sub(start.since));
        }
        self.timed.tracker.sample(sample);
        Ok(())
    }

    /// The text from one place shown to the next.
    fn passed(&mut self, old: &Stand, now: &Stand) -> Result<String> {
        let Some(from) = old.place else { return Ok(String::new()) };
        if old.section == now.section {
            return Ok(now.place.map(|to| self.section(old.section).map(|s| s.text_of(from, to))).transpose()?.unwrap_or_default());
        }
        let mut text = {
            let of = self.section(old.section)?;
            let end = of.dom().texts(of.dom().0.root_element().id).last().map(|t| Place { node: t.0, offset: t.1.len() });
            end.map(|to| of.text_of(from, to)).unwrap_or_default()
        };
        if let Some(to) = now.place {
            let of = self.section(now.section)?;
            let start = of.dom().texts(of.dom().0.root_element().id).first().map(|t| Place { node: t.0, offset: 0 });
            text += "\n";
            text += &start.map(|start| of.text_of(start, to)).unwrap_or_default();
        }
        Ok(text)
    }

    /// The voice says a line, or rests.
    pub(super) fn listened(&mut self, says: Option<(usize, &Line)>) -> Result<()> {
        let Some((line, of)) = says else {
            if self.timed.voice.is_some() {
                self.end_of_reading();
                self.timed.stand = None;
                self.read_here()?;
            }
            return Ok(());
        };
        let now = ms();
        let count = |v: &mut Voice, fixed: bool| {
            let (unit, count, lang) = stats::count(&of.text, &of.lang);
            (v.unit, v.count, v.lang, v.line, v.since) = (unit, if fixed { 0 } else { count }, lang, line, now);
        };
        let fixed = self.fixed();
        match &mut self.timed.voice {
            None => {
                self.end_of_reading();
                (self.timed.stand, self.timed.screen, self.timed.flash) = (None, None, None);
                let mut v = Voice { line, since: now, told: Instant::now(), unit: "", count: 0, lang: String::new(), said: Vec::new() };
                count(&mut v, fixed);
                self.timed.voice = Some(v);
            }
            Some(v) if v.line != line => {
                if v.count > 0 {
                    let lasted = now.saturating_sub(v.since);
                    match v.said.last_mut().filter(|s| s.unit == v.unit && s.lang == v.lang) {
                        Some(s) => (s.count, s.duration_ms) = (s.count + v.count, s.duration_ms + lasted),
                        None => v.said.push(Speed { lang: v.lang.clone(), unit: v.unit.into(), count: v.count, duration_ms: lasted, start_time_ms: v.since }),
                    }
                }
                count(v, fixed);
            }
            Some(v) if v.told.elapsed() < Duration::from_secs(30) => return Ok(()),
            Some(_) => {}
        }
        let (page, pages) = (self.number()?, self.numbers());
        let Some(v) = &mut self.timed.voice else { return Ok(()) };
        v.told = Instant::now();
        let since = self.timed.tracker.since();
        let mut read = Vec::new();
        // What was heard is noted each minute, so that none of it is lost.
        if since.is_some_and(|s| now / 1000 >= s + 60) || self.timed.tracker.turns(page) {
            v.said.drain(..).for_each(|s| self.timed.tracker.sample(s));
            read = self.timed.tracker.end(now / 1000);
        }
        read.extend(self.timed.tracker.page(page, pages, now / 1000));
        self.was_read(read);
        Ok(())
    }

    /// A word is shown by itself: which is on a page, too.
    pub(super) fn flash_seen(&mut self, word: usize) -> Result<()> {
        if self.timed.voice.is_some() {
            return Ok(());
        }
        let Some((section, part)) = self.alone.part(word) else { return Ok(()) };
        let page = match &self.doc {
            Doc::Epub(book) => book.location(section, part),
            Doc::Pdf { .. } => section as u64 + 1,
        };
        let (now, pages) = (ms(), self.numbers());
        self.timed.until = Some(Instant::now() + Duration::from_secs(stats::IDLE));
        self.timed.stand = None;
        let late = self.timed.tracker.since().is_some_and(|s| now / 1000 >= s + 60);
        if late || self.timed.tracker.turns(page) {
            if let Some((from, since)) = self.timed.flash.replace((word, now)).filter(|f| f.0 < word) {
                let (unit, count, lang) = self.alone.counted(from..word);
                self.timed.tracker.sample(Speed { lang, unit: unit.into(), count, duration_ms: now.saturating_sub(since), start_time_ms: since });
            }
            let read = self.timed.tracker.end(now / 1000);
            self.was_read(read);
        }
        let read = self.timed.tracker.page(page, pages, now / 1000);
        self.was_read(read);
        Ok(())
    }

    /// Words are flashed no more, or rest.
    pub(super) fn flash_rests(&mut self) {
        self.timed.flash = None;
    }
}
