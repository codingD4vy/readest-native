//! Read Aloud in the open book: which sentences are read, marking what is heard, and turning the
//! page after it.

use super::*;
use crate::pdf::furniture::{AROUND, Sheet, cuts};
use crate::speech::{Pace, Say, player::{Open as Device, Player}, roles::{Cast, Speech}, skips::Skips, text::{At as In, Line, across, lines_of_page}};

/// How often it looks where the voice is.
pub(super) const LOOK: Duration = Duration::from_millis(30);

/// Everything a reading needs from the app.
pub struct Voicing {
    pub say: Say,
    pub device: Device,
    pub pace: Pace,
    /// The voice chosen for a language, as `en`.
    pub voices: HashMap<String, String>,
    pub pause_after: bool,
    /// Marks each word, or only the sentence.
    pub by_word: bool,
    /// What wasn't read yet is hidden.
    pub hides: bool,
    /// From what is selected, not from the page's first sentence.
    pub selection: bool,
    /// From where it reads now.
    pub goes_on: bool,
    /// By the book's own narrator, if it has one.
    pub narrated: bool,
    /// What it is paired with, the folder of the books, and what asks its server.
    pub paired: Option<(crate::speech::paired::Paired, PathBuf, Option<Arc<crate::abs::Client>>)>,
    pub skips: Skips,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Timer {
    #[default]
    Off,
    ChapterEnd,
    Minutes(u32),
}

pub enum Aloud {
    Start(Box<Voicing>),
    StartAt(f32, f32, Box<Voicing>),
    Stop,
    Toggle,
    /// On or back by a sentence; or by a paragraph, which in a PDF is a page.
    Step { on: bool, sentence: bool },
    Pace(Pace),
    /// For a language.
    Voice(String, String),
    PauseAfter(bool),
    /// `by_word` and `hides`, as when it began.
    Shows(bool, bool),
    /// The start of what is to be repeated, its end, and no more of it.
    Repeat,
    Timer(Timer),
    SleepBookmarks(bool),
    Fade(bool),
    /// To this second of the chapter, or this sentence of it.
    Seek(f32),
    Line(usize),
    /// What there is to say of a section, each sentence with its language, or the parts of it that have a voice of their own.
    Text(usize, mpsc::Sender<Vec<(String, String, Option<String>)>>),
    /// The paragraphs of a section.
    Paragraphs(usize, mpsc::Sender<Vec<String>>),
    /// Who speaks in the book for themselves; nobody, if that is off.
    Cast(Arc<Cast>),
    /// Shows the page that is read.
    Back,
    /// Highlights what is read: the sentence, or its paragraph.
    Mark { paragraph: bool, style: String, color: String },
}

/// What a player shows.
#[derive(Clone, Debug, PartialEq)]
pub struct Heard {
    pub playing: bool,
    /// It plays, but nothing is heard yet.
    pub waits: bool,
    /// Seconds in the chapter at normal speed: how far it is, how long it is, and up to where it is ready.
    pub at: f32,
    pub all: f32,
    pub ready: f32,
    pub lang: String,
    pub voice: &'static str,
    pub timer: Timer,
    pub seconds_left: Option<u64>,
    /// Nothing is repeated (0), it is from here on (1), or from here to there (2).
    pub repeat: u8,
    /// Another page is shown than the one that is read.
    pub away: bool,
    /// The section that is read, and how many the book has.
    pub section: usize,
    pub sections: usize,
    /// The chapter's sentences, and which of them it is.
    pub lines: Arc<Vec<String>>,
    /// In which of them someone begins to speak.
    pub told: Arc<HashMap<usize, Vec<Speech>>>,
    pub line: usize,
    /// It is the first of its paragraph.
    pub opens: bool,
}

/// A reading that goes on.
pub(super) struct Reading {
    player: Player,
    lines: Vec<Arc<Line>>,
    /// The section to come after them.
    next: usize,
    by_word: bool,
    hides: bool,
    pub follows: bool,
    /// The sentence and word marked, and where the page was then.
    seen: Option<(usize, Option<Range<usize>>)>,
    place: (At, (f32, f32)),
    heard: Option<Heard>,
    sheet: Option<(usize, Arc<Vec<String>>, Arc<HashMap<usize, Vec<Speech>>>)>,
    told: bool,
    began: bool,
    timer: Timer,
    until: Option<Instant>,
    fade: bool,
    // Keep the original clock time until the optional start bookmark is saved.
    timer_start: Option<(Spot, Option<jiff::Zoned>)>,
    sleep_bookmarks: bool,
    chapter: Option<usize>,
    repeat: Option<(usize, Option<usize>)>,
    /// The sections were made anew, so what is in them is elsewhere.
    pub stale: bool,
}

impl Reading {
    /// The sentences of the section one is in.
    fn chapter(&self, line: usize) -> Range<usize> {
        let of = self.lines[line].section;
        let first = self.lines[..line].iter().rposition(|l| l.section != of).map_or(0, |i| i + 1);
        first..line + self.lines[line..].iter().position(|l| l.section != of).unwrap_or(self.lines.len() - line)
    }

    fn part(&self, line: usize, word: Option<Range<usize>>) -> Option<Part> {
        let l = self.lines.get(line)?;
        let of = word.unwrap_or(0..l.text.len());
        let section = l.section_at(of.start);
        match l.places(of.clone())? {
            (In::Epub(a), In::Epub(b)) => Some(Part::Epub(section, a, b)),
            (In::Pdf(a), In::Pdf(b)) => Some(match l.stretches(of) {
                apart if apart.len() > 1 => Part::Pages(apart.into_iter().map(|r| (section, r)).collect()),
                _ => Part::Pdf(section, a..b),
            }),
            _ => None,
        }
    }
}

impl<P: Clone> Reader<'_, P> {
    fn sleep_spot(&mut self, r: &Reading, line: usize, word: Option<Range<usize>>) -> Spot {
        match r.part(line, word) {
            Some(Part::Epub(i, a, b)) => {
                if let Some(cfi) = self.section(i).ok().and_then(|s| s.cfi(a, b)) {
                    return Spot::Cfi(cfi);
                }
            }
            Some(Part::Pdf(i, range)) => return Spot::Letters(i, range),
            Some(Part::Pages(parts)) => if let Some((i, range)) = parts.into_iter().next() { return Spot::Letters(i, range) },
            _ => {}
        }
        Spot::Cfi(page_cfi(r.lines[line].section))
    }

    // The reader may have moved away from the voice. Use the same spot as
    // the sleep dialog, even if bookmarks were enabled partway through.
    fn sleep_bookmark(&mut self, spot: &Spot, label: &str, time: jiff::Zoned) {
        let text = format!("{label} at {}", time.strftime("%b %-d %-I:%M %p"));
        let mut note = match spot {
            Spot::Cfi(cfi) => Note::new("bookmark", cfi.clone(), text),
            Spot::Letters(page, range) => {
                // The label replaces the quotation. Save the source range
                // explicitly so a PDF needn't search for the timestamp.
                let mut note = Note::new("bookmark", page_cfi(*page), text);
                note.page = Some(*page as f64 + 1.);
                note.rest.insert(anchors::RANGES.into(), vec![[*page, range.start, range.end]].into());
                note
            }
            Spot::Note(_) => return,
        };
        if self.reflow.is_some() && let Some(i) = self.doc.section_of(&note.cfi) {
            match self.section(i) {
                Ok(section) => if let Some((a, b)) = section.find(&note.cfi) {
                    if let Err(e) = self.anchor_note(&mut note, &Part::Epub(i, a, b)) {
                        self.say(Tell::Failed(e));
                    }
                },
                Err(e) => self.say(Tell::Failed(e)),
            }
        }
        self.open.config().booknotes.push(note);
        if let Err(e) = self.noted() {
            self.say(Tell::Failed(e));
        }
    }

    pub(super) fn lines_of(&mut self, section: usize) -> Result<Vec<Arc<Line>>> {
        self.sentences(section, false)
    }

    fn sentences(&mut self, section: usize, starts_here: bool) -> Result<Vec<Arc<Line>>> {
        let lines = match &self.doc {
            Doc::Epub(book) if self.narrates && let Some(p) = &self.paired => {
                let (p, lang, skips) = (p.clone(), book.metadata.languages.first().cloned(), self.skips);
                return Ok(p.lines(self.section(section)?, lang.as_deref(), skips).into_iter().map(Arc::new).collect());
            }
            Doc::Epub(book) if self.narrates => {
                let (pieces, lang) = (book.narrated(section), book.metadata.languages.first().cloned());
                if pieces.is_empty() {
                    return Ok(Vec::new());
                }
                let file = self.file.clone();
                return Ok(self.section(section)?.narrated(&pieces, &file, lang.as_deref()).into_iter().map(Arc::new).collect());
            }
            Doc::Epub(book) => {
                let lang = book.metadata.languages.first().cloned();
                let skips = self.skips;
                let lines = self.section(section)?.lines(lang.as_deref(), skips);
                return self.chosen_lines(section, lines.into_iter().map(Arc::new).collect());
            }
            Doc::Pdf { .. } if self.skips == Skips::default() => lines_of_page(section, self.text(section), None, &Default::default()),
            Doc::Pdf { pdf, .. } => {
                // What is on this page and the ones beside it is told by those around them.
                let (from, to) = (section.saturating_sub(AROUND + 1), (section + AROUND + 2).min(pdf.pages()));
                for page in from..to {
                    self.text(page);
                }
                let Doc::Pdf { pdf, texts } = &self.doc else { unreachable!() };
                let sheets: Vec<Sheet> = (from..to).map(|page| Sheet::of(page, pdf.size(page).1, &texts[&page])).collect();
                let of = |page: usize| lines_of_page(page, &texts[&page], None, &cuts(page, &sheets, self.skips));
                // Only a continuing voice has already read the opening fragment on the previous page.
                let before = section.checked_sub(1).filter(|_| !starts_here).map(of);
                across(before, of(section), Some(section + 1).filter(|&p| p < to).map(of))
            }
        };
        Ok(lines.into_iter().map(Arc::new).collect())
    }

    /// A PDF starts on the page reported by the reader. Its first visible tile can belong to the page before.
    fn voice_start(&mut self) -> Result<(usize, Option<In>)> {
        match &self.doc {
            Doc::Pdf { .. } => Ok((self.stand()?.0, None)),
            Doc::Epub(_) => {
                let (section, place) = self.first_text()?;
                Ok((section, place.map(In::Epub)))
            }
        }
    }

    /// Whole sentences from the page's first on: about five seconds of them.
    pub(super) fn sample(&mut self, voice: String) -> Result<()> {
        let (section, place) = self.voice_start()?;
        let lines = self.sentences(section, true)?;
        let from = match place {
            Some(place) if !lines.is_empty() => self.line_at(&lines, section, place)?,
            _ => 0,
        };
        let (mut text, mut lang) = (String::new(), None);
        for line in lines.into_iter().skip(from) {
            let next = line.spoken();
            if text.chars().count() + next.chars().count() > 400 && !text.is_empty() {
                break;
            }
            let few = ["zh", "ja", "ko"].iter().any(|l| line.lang.starts_with(l));
            lang.get_or_insert(line.lang.clone());
            if !text.is_empty() {
                text.push(' ');
            }
            text.extend(next.chars().take(400));
            if text.chars().count() >= if few { 22 } else { 70 } {
                break;
            }
        }
        self.say(Tell::Sample { voice, text, lang: lang.unwrap_or_default() });
        Ok(())
    }

    /// The first sentences at or after a section, and the section to go on with.
    pub(super) fn lines_from(&mut self, section: usize) -> Result<(Vec<Arc<Line>>, usize)> {
        self.readable(section, false)
    }

    fn readable(&mut self, mut section: usize, starts_here: bool) -> Result<(Vec<Arc<Line>>, usize)> {
        while section < self.sections_of_book() {
            let lines = self.sentences(section, starts_here)?;
            section += 1;
            if !lines.is_empty() {
                return Ok((lines, section));
            }
        }
        Ok((Vec::new(), section))
    }

    /// The sentence a place is in: the last to begin at or before it.
    pub(super) fn line_at(&mut self, lines: &[Arc<Line>], section: usize, place: In) -> Result<usize> {
        let order = match place { In::Epub(_) => self.section(section)?.reading_order(), In::Pdf(_) => HashMap::new() };
        let key = |at: In| match at { In::Epub(p) => (order.get(&p.node).copied().unwrap_or(0), p.offset), In::Pdf(at) => (0, at) };
        Ok(lines.iter().rposition(|l| l.section == section && l.whole().is_some_and(|w| key(w.0) <= key(place))).unwrap_or(0))
    }

    pub(super) fn aloud(&mut self, ask: Aloud) -> Result<()> {
        if let Aloud::Start(v) = ask {
            return self.start_reading(*v, None);
        }
        if let Aloud::StartAt(x, y, v) = ask {
            let Some(part) = self.word_at(x, y)? else { return Ok(()) };
            let (section, place) = match part {
                Part::Epub(i, a, _) => (i, In::Epub(a)),
                Part::Pdf(i, range) => (i, In::Pdf(range.start)),
                _ => return Ok(()),
            };
            if let Some(r) = &mut self.aloud && !r.stale
                && let Some((line, offset)) = r.lines.iter().enumerate().find_map(|(i, l)| Some((i, l.offset_of(section, place)?))) {
                r.player.go_word(line, offset);
                r.follows = true;
                r.seen = None;
                self.select(None)?;
                return self.hear();
            }
            return self.start_reading(*v, Some((section, place)));
        }
        if let Aloud::Text(section, to) = ask {
            let narrates = std::mem::take(&mut self.narrates);
            let lines = self.lines_of(section);
            self.narrates = narrates;
            // A chapter that can't be opened has nothing to say.
            let lines = lines.unwrap_or_default();
            let _ = to.send((0..lines.len()).flat_map(|i| {
                let l = &lines[i];
                let parts = if self.cast.characters.is_empty() { Vec::new() } else { self.cast.parts(&lines, i) };
                let one = parts.is_empty().then(|| (l.lang.clone(), l.spoken(), None));
                let single = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
                one.into_iter().chain(parts.into_iter().map(move |(at, voice)| (l.lang.clone(), single(&l.text[at]), voice)))
            }).collect());
            return Ok(());
        }
        if let Aloud::Paragraphs(section, to) = ask {
            let narrates = std::mem::take(&mut self.narrates);
            let lines = self.lines_of(section);
            self.narrates = narrates;
            let _ = to.send(crate::speech::roles::paragraphs(&lines.unwrap_or_default()));
            return Ok(());
        }
        if let Aloud::Cast(cast) = ask {
            self.cast = cast.clone();
            if let Some(r) = &mut self.aloud {
                r.player.cast(cast);
                (r.sheet, r.heard) = (None, None);
            }
            return Ok(());
        }
        let Some(mut r) = self.aloud.take() else { return Ok(()) };
        r.heard = None;
        let line = r.player.now().map_or(0, |n| n.line).min(r.lines.len() - 1);
        match ask {
            Aloud::Start(_) | Aloud::StartAt(..) | Aloud::Text(..) | Aloud::Paragraphs(..) | Aloud::Cast(_) => {}
            Aloud::Stop => return self.end_reading(),
            Aloud::Toggle => r.player.play(!r.player.now().is_some_and(|n| n.playing)),
            Aloud::Pace(pace) => r.player.set(Some(pace), None),
            Aloud::Voice(lang, id) => r.player.set(None, Some((&lang, &id))),
            Aloud::PauseAfter(on) => r.player.pause_after(on),
            Aloud::Shows(by_word, hides) => (r.by_word, r.hides, r.seen) = (by_word, hides, None),
            Aloud::Repeat => {
                r.repeat = match r.repeat {
                    None => Some((line, None)),
                    Some((from, None)) => Some((from.min(line), Some(from.max(line)))),
                    Some(_) => None,
                };
                r.player.repeat(r.repeat.and_then(|(a, b)| Some((a, b?))));
            }
            Aloud::SleepBookmarks(on) => {
                if on && let Some((start, pending)) = &mut r.timer_start && let Some(time) = pending.take() {
                    self.sleep_bookmark(start, "Started sleep timer", time);
                }
                r.sleep_bookmarks = on;
            }
            Aloud::Timer(timer) => {
                if timer == Timer::Off {
                    r.timer_start = None;
                } else if r.timer_start.is_none() {
                    let start = self.sleep_spot(&r, line, r.player.now().and_then(|n| n.word));
                    let time = jiff::Zoned::now();
                    if r.sleep_bookmarks {
                        self.sleep_bookmark(&start, "Started sleep timer", time.clone());
                    }
                    r.timer_start = Some((start, (!r.sleep_bookmarks).then_some(time)));
                }
                (r.timer, r.chapter) = (timer, (timer == Timer::ChapterEnd).then_some(r.lines[line].section));
                r.until = if let Timer::Minutes(m) = timer { Some(Instant::now() + Duration::from_secs(60 * m as u64)) } else { None };
                r.player.sleep(r.until, r.chapter, r.fade);
            }
            Aloud::Fade(on) => {
                r.fade = on;
                r.player.sleep(r.until, r.chapter, on);
            }
            Aloud::Seek(to) => {
                let chapter = r.chapter(line);
                let mut left = to.max(0.0);
                let lengths = r.player.lengths(chapter.clone());
                let k = lengths.iter().position(|l| {
                    let here = left < l.0;
                    left -= if here { 0.0 } else { l.0 };
                    here
                });
                // A guess is no place to begin in the middle of.
                let within = match k {
                    Some(k) if lengths[k].1 => left,
                    None if lengths.last().unwrap().1 => (lengths.last().unwrap().0 - 0.05).max(0.),
                    _ => 0.,
                };
                r.player.go(chapter.start + k.unwrap_or(lengths.len() - 1), within);
                r.follows = true;
            }
            Aloud::Line(i) => {
                let chapter = r.chapter(line);
                r.player.go((chapter.start + i).min(chapter.end - 1), 0.0);
                r.follows = true;
            }
            Aloud::Step { on, sentence } => {
                self.step(&mut r, line, on, sentence)?;
                r.follows = true;
            }
            Aloud::Back => (r.follows, r.seen, self.alone.away) = (true, None, false),
            Aloud::Mark { paragraph, style, color } => {
                let of = |l: &Line| (l.section, l.block);
                let here = of(&r.lines[line]);
                let first = if paragraph { r.lines[..line].iter().rposition(|l| of(l) != here).map_or(0, |i| i + 1) } else { line };
                let last = if paragraph { r.lines[line..].iter().position(|l| of(l) != here).map_or(r.lines.len(), |i| line + i) - 1 } else { line };
                let whole = |line| match r.part(line, None)? {
                    Part::Pages(of) => Some(Part::Pdf(of[0].0, of[0].1.start..of[of.len() - 1].1.end)),
                    part => Some(part),
                };
                let part = match (whole(first), whole(last)) {
                    (Some(Part::Epub(i, a, _)), Some(Part::Epub(_, _, b))) => Some(Part::Epub(i, a, b)),
                    (Some(Part::Pdf(i, a)), Some(Part::Pdf(_, b))) => Some(Part::Pdf(i, a.start..b.end)),
                    _ => None,
                };
                if let Some(part) = part {
                    // What the reader selected stays.
                    let was = self.selected.replace(part);
                    self.highlight(style, color, String::new())?;
                    self.selected = was;
                }
            }
        }
        self.aloud = Some(r);
        self.hear()
    }

    fn step(&mut self, r: &mut Reading, line: usize, on: bool, sentence: bool) -> Result<()> {
        let pdf = matches!(self.doc, Doc::Pdf { .. });
        let block = |l: &Line| (l.section, if pdf { 0 } else { l.block });
        let here = block(&r.lines[line]);
        if on {
            let to = if sentence { Some(line + 1) } else { r.lines[line..].iter().position(|l| block(l) != here).map(|i| line + i) };
            if to.is_none_or(|to| to >= r.lines.len()) {
                let (more, next) = self.lines_from(r.next)?;
                r.next = next;
                if more.is_empty() {
                    return Ok(());
                }
                r.player.go(r.lines.len(), 0.0);
                r.lines.extend(more.iter().cloned());
                r.player.add(more);
            } else if let Some(to) = to {
                r.player.go(to, 0.0);
            }
            return Ok(());
        }
        let mut last = line;
        if line == 0 || !sentence && r.lines.iter().position(|l| block(l) == here) == Some(0) {
            // Those before, back to a section with some.
            let (mut section, mut before) = (r.lines[0].section, Vec::new());
            while section > 0 && before.is_empty() {
                section -= 1;
                before = self.lines_of(section)?;
            }
            if before.is_empty() {
                r.player.go(0, 0.0);
                return Ok(());
            }
            last = line + before.len();
            let playing = r.player.now().is_some_and(|n| n.playing);
            r.lines.splice(0..0, before);
            r.repeat = None;
            r.player.read(r.lines.clone(), last);
            r.player.play(playing);
        }
        let to = if sentence { last - 1 } else {
            // The beginning of the paragraph before.
            let end = r.lines[..last].iter().rposition(|l| block(l) != here).unwrap_or(0);
            let of = block(&r.lines[end]);
            r.lines[..end].iter().rposition(|l| block(l) != of).map_or(0, |i| i + 1)
        };
        r.player.go(to, 0.0);
        Ok(())
    }

    fn start_reading(&mut self, v: Voicing, target: Option<(usize, In)>) -> Result<()> {
        // Where it is now, for a voice that is chosen while it reads.
        let now = self.aloud.take().filter(|_| v.goes_on).and_then(|r| {
            let line = r.lines.get(r.player.now()?.line)?;
            Some((line.section, line.whole()?.0))
        });
        self.skips = v.skips;
        // Its own narrator comes first, then the recording it is paired with.
        let own = matches!(&self.doc, Doc::Epub(book) if book.has_narrator());
        self.paired = match &self.doc {
            Doc::Epub(book) if v.narrated && !own => v.paired.as_ref().and_then(|(p, folder, client)| crate::speech::paired::Pairing::of(book, p, folder, client.clone())).map(Arc::new),
            _ => None,
        };
        self.narrates = v.narrated && (own || self.paired.is_some());
        self.alone.away = false;
        let from = match self.selected.clone().filter(|_| v.selection) {
            _ if target.is_some() => target,
            _ if now.is_some() => now,
            Some(Part::Epub(section, a, _)) => Some((section, In::Epub(a))),
            Some(Part::Sections(parts)) => parts.first().map(|&(i, a, _)| (i, In::Epub(a))),
            Some(Part::Pdf(page, range)) => Some((page, In::Pdf(range.start))),
            Some(Part::Pages(parts)) => parts.first().map(|(page, range)| (*page, In::Pdf(range.start))),
            _ => self.alone.here,
        };
        let (section, place) = match from {
            Some((section, place)) => (section, Some(place)),
            None => self.voice_start()?,
        };
        let (lines, next) = self.readable(section, true)?;
        if lines.is_empty() {
            return Err("No text to read aloud".into());
        }
        let at = match place.filter(|_| lines[0].section == section) {
            Some(place) => self.line_at(&lines, section, place)?,
            None => 0,
        };
        let player = Player::new(v.say, v.device, v.pace, v.voices, v.pause_after)?;
        player.cast(self.cast.clone());
        let word = target.and_then(|(i, place)| lines[at].offset_of(i, place));
        player.read_from(lines.clone(), at, word);
        if v.selection {
            self.select(None)?;
        }
        self.aloud = Some(Reading {
            player, lines, next, by_word: v.by_word, hides: v.hides, follows: true, seen: None, place: (self.at, self.over), heard: None, sheet: None, told: false, began: false,
            timer: Timer::Off, until: None, fade: false, timer_start: None, sleep_bookmarks: false, chapter: None, repeat: None, stale: false,
        });
        self.hear()
    }

    fn end_reading(&mut self) -> Result<()> {
        self.listened(None)?;
        self.aloud = None;
        self.say(Tell::Aloud(None));
        self.heard_to = None;
        if self.spoken.take().is_some() {
            self.say(Tell::Spoken(Vec::new(), Vec::new()));
        }
        Ok(())
    }

    /// Looks where the voice is: marks that, keeps it in sight, and has the next sentences ready.
    pub(super) fn hear(&mut self) -> Result<()> {
        let Some(mut r) = self.aloud.take() else { return Ok(()) };
        if r.stale {
            self.find_lines_again(&mut r)?;
        }
        let Some(now) = r.player.now() else {
            self.aloud = Some(r);
            return Ok(());
        };
        r.began |= now.at > 0.0;
        if let Some(e) = now.trouble.as_ref().filter(|_| !std::mem::replace(&mut r.told, true)) {
            self.say(Tell::Failed(e.clone()));
            if !r.began {
                return self.end_reading();
            }
        }
        r.told &= now.trouble.is_some();
        let over = r.until.is_some_and(|t| t <= Instant::now()) || r.timer == Timer::ChapterEnd && r.chapter != Some(r.lines[now.line].section);
        if now.done || over {
            // A background reader is dropped as soon as it announces that it stopped.
            if let Some((start, _)) = r.timer_start.take() {
                let end = self.sleep_spot(&r, now.line, now.word);
                if r.sleep_bookmarks {
                    self.sleep_bookmark(&end, "Sleep timer ended", jiff::Zoned::now());
                }
                self.say(Tell::SleepEnded(start, end));
            }
            return self.end_reading();
        }
        if now.hungry {
            let (more, next) = self.lines_from(r.next)?;
            r.next = next;
            r.lines.extend(more.iter().cloned());
            r.player.add(more);
        }

        if self.alone.here.is_some() {
            let line = r.lines[now.line].clone();
            let within = now.word.clone().unwrap_or(0..line.text.len());
            if let Some((place, _)) = line.places(within) {
                let through = now.word.is_none().then(|| (&*line, now.at / r.player.lengths(now.line..now.line + 1)[0].0.max(0.1)));
                self.alone_hears(line.section, place, through)?;
            }
        }
        let moved = r.place != (self.at, self.over);
        // A voice that tells its words has them marked, one that doesn't, the sentence; or what of that is on the page that is read.
        let line = r.lines[now.line].clone();
        let word = now.word.clone().filter(|_| r.by_word).or_else(|| line.side(now.word.as_ref().map_or_else(|| {
            let lasts = r.player.lengths(now.line..now.line + 1)[0].0.max(0.1);
            (line.text.len() as f32 * now.at / lasts) as usize
        }, |w| w.start)));
        let seen = (now.line, word.clone());
        if r.seen.as_ref() != Some(&seen) || moved {
            let part = r.part(now.line, word.clone());
            let rects = part.as_ref().map_or(Ok(Vec::new()), |p| self.rects(p))?;
            if moved || !r.follows {
                // The reader went elsewhere, or the voice came to where they are.
                r.follows = !rects.is_empty();
            }
            r.seen = Some(seen);
            // Before its first word is heard, all of a sentence is still to come.
            let begins = r.by_word && now.word.is_none() && now.at < 0.5;
            self.heard_to = r.part(now.line, word).filter(|_| r.hides).and_then(|part| Some(match part {
                Part::Epub(section, a, b) => (section, In::Epub(if begins { a } else { b })),
                Part::Sections(parts) => {
                    let &(i, a, b) = if begins { parts.first()? } else { parts.last()? };
                    (i, In::Epub(if begins { a } else { b }))
                }
                Part::Pdf(page, range) => (page, In::Pdf(if begins { range.start } else { range.end })),
                Part::Pages(of) => (of[0].0, In::Pdf(if begins { of[0].1.start } else { of[of.len() - 1].1.end })),
                Part::Note(..) => return None,
            }));
            self.spoken = part;
            if rects.is_empty() && r.follows && self.over_page.is_none() {
                self.go_after_voice()?;
            } else {
                let ahead = self.ahead()?;
                self.say(Tell::Spoken(rects, ahead));
            }
            r.place = (self.at, self.over);
        }

        self.listened(now.playing.then_some((now.line, &*line)))?;
        let quarter = |t: f32| (t * 4.0).floor() / 4.0;
        let left = r.until.map(|t| t.saturating_duration_since(Instant::now()).as_secs());
        let same = r.heard.as_ref().is_some_and(|h| h.playing == now.playing && h.waits == now.waits && h.seconds_left == left && h.away == !r.follows);
        let chapter = r.chapter(now.line);
        let lengths = r.player.lengths(chapter.clone());
        let before: f32 = lengths[..now.line - chapter.start].iter().map(|l| l.0).sum();
        let at = quarter(before + now.at);
        let index = now.line - chapter.start;
        if !same || r.heard.as_ref().is_some_and(|h| h.at != at || h.line != index) {
            let of = r.lines[now.line].section;
            let sheet = match r.sheet.take().filter(|s| s.0 == of && s.1.len() == chapter.len()) {
                Some(sheet) => sheet,
                None => {
                    let (lines, narrated) = (&r.lines[chapter.clone()], r.lines[now.line].cut.is_some());
                    let told = if self.cast.characters.is_empty() || narrated { HashMap::new() } else { self.cast.told(lines) };
                    (of, Arc::new(lines.iter().map(|l| l.spoken()).collect()), Arc::new(told))
                }
            };
            r.sheet = Some(sheet.clone());
            let lang = r.lines[now.line].lang.clone();
            let heard = Heard {
                playing: now.playing, waits: now.waits, at, all: lengths.iter().map(|l| l.0).sum(),
                ready: before + lengths[now.line - chapter.start..].iter().take_while(|l| l.1).map(|l| l.0).sum::<f32>(),
                voice: if r.lines[now.line].cut.is_some() { crate::speech::narrated::NARRATOR } else { r.player.voice(&lang) }, lang, timer: r.timer, seconds_left: left,
                repeat: r.repeat.map_or(0, |(_, to)| 1 + to.is_some() as u8), away: !r.follows, section: of, sections: self.sections_of_book(), lines: sheet.1, told: sheet.2, line: index,
                opens: index == 0 || r.lines[now.line - 1].block != r.lines[now.line].block,
            };
            self.say(Tell::Aloud(Some(Box::new(heard.clone()))));
            r.heard = Some(heard);
        }
        self.aloud = Some(r);
        Ok(())
    }

    /// Turns to what is heard.
    fn go_after_voice(&mut self) -> Result<()> {
        match self.spoken.clone() {
            Some(Part::Epub(section, a, _)) => self.go_to_place(section, Some(a))?,
            Some(Part::Pdf(page, range)) => self.go_to_letters(page, &range)?,
            Some(Part::Pages(of)) => self.go_to_letters(of[0].0, &of[0].1)?,
            _ => return Ok(()),
        }
        self.moved()
    }

    /// After a change of the text's look, the same sentences are of other elements.
    fn find_lines_again(&mut self, r: &mut Reading) -> Result<()> {
        r.stale = false;
        let mut sections: Vec<usize> = r.lines.iter().map(|l| l.section).collect();
        sections.dedup();
        let mut lines = Vec::new();
        for section in sections {
            lines.extend(self.lines_of(section)?);
        }
        if lines.len() == r.lines.len() {
            r.lines = lines;
        } else if let Some(now) = r.player.now() {
            // Translations came to stand between them. Those up to the one that is heard are found by what they say, and what follows is new.
            let same = |a: &Line, b: &Line| a.section == b.section && a.text == b.text;
            let heard = r.lines[now.line].clone();
            let nth = r.lines[..now.line].iter().filter(|l| same(l, &heard)).count();
            if let Some(at) = lines.iter().enumerate().filter(|(_, l)| same(l, &heard)).nth(nth).map(|(i, _)| i) {
                let mut from = 0;
                for line in &mut r.lines[..=now.line] {
                    if let Some(k) = lines[from..=at].iter().position(|l| same(l, line)) {
                        *line = lines[from + k].clone();
                        from += k + 1;
                    }
                }
                let rest = lines.split_off(at + 1);
                r.lines.truncate(now.line + 1);
                r.lines.extend(rest.iter().cloned());
                r.player.go_on_with(now.line + 1, rest);
                r.sheet = None;
            }
        } else {
            r.stale = true;
        }
        r.seen = None;
        Ok(())
    }
}
