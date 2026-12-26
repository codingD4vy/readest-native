//! The open book beside its translation: what shows, and a little around it, is asked for, and a chapter is laid out anew with
//! what came while the one there was still shows.

use super::*;

/// So many paragraphs before and after those that show, as Readest's translateInRange has it.
const BEFORE: usize = 2;
const AFTER: usize = 5;
/// After a translation that failed it isn't asked again for so long.
const FAILED: Duration = Duration::from_secs(20);

#[derive(Default)]
pub(super) struct Beside {
    /// They are on their way, or came.
    asked: HashSet<String>,
    /// What was looked through last: the tiles that show, and whether there is a chapter after them.
    looked: Option<(At, At, bool)>,
    failed: Option<Instant>,
    /// Chapters that lack what is known by now, the one that is being laid out with it, and one that was.
    stale: Vec<usize>,
    pub making: Option<usize>,
    pub fresh: Option<(usize, Section)>,
}

impl<P: Clone> Reader<'_, P> {
    /// Asks for what isn't translated yet of what shows.
    pub(super) fn want_translations(&mut self) -> Result<()> {
        if !self.style.settings.translation_enabled || self.fixed() || self.beside.failed.is_some_and(|t| t.elapsed() < FAILED) {
            return Ok(());
        }
        let screen = self.screen(self.at)?;
        let (Some(&first), Some(&last)) = (screen.first(), screen.last()) else { return Ok(()) };
        let here = Some((first, last, self.sections.contains_key(&(last.0 + 1))));
        if std::mem::replace(&mut self.beside.looked, here) == here {
            return Ok(());
        }
        // Each with whether it shows, and what it says if that is still to be translated.
        let mut all: Vec<(bool, Option<String>)> = Vec::new();
        for i in first.0..=(last.0 + 1).min(self.sections_of_book() - 1) {
            if i > last.0 && !self.sections.contains_key(&i) {
                break;
            }
            all.extend(self.section(i)?.sources().iter().map(|s| ((i, *s.tiles.end()) >= first && (i, *s.tiles.start()) <= last, (!s.done).then(|| s.text.clone()))));
        }
        let (Some(from), Some(to)) = (all.iter().position(|a| a.0), all.iter().rposition(|a| a.0)) else { return Ok(()) };
        let around = from.saturating_sub(BEFORE)..(to + AFTER + 1).min(all.len());
        let mut wanted: Vec<String> = Vec::new();
        for text in all.drain(around).filter_map(|a| a.1) {
            if self.beside.asked.insert(text.clone()) {
                wanted.push(text);
            }
        }
        if !wanted.is_empty() {
            (self.tell)(Tell::Untranslated(wanted));
        }
        Ok(())
    }

    /// These were translated, or that failed.
    pub(super) fn translated(&mut self, texts: &[String], done: bool) {
        self.beside.failed = (!done).then(Instant::now);
        if !done {
            self.beside.asked.retain(|t| !texts.contains(t));
            self.beside.looked = None;
        } else {
            let texts: HashSet<&String> = texts.iter().collect();
            let lacks = |s: &mut Section| s.sources().iter().any(|s| !s.done && texts.contains(&s.text));
            let stale: Vec<usize> = self.sections.iter_mut().filter_map(|(&i, s)| lacks(s).then_some(i)).collect();
            self.beside.stale.extend(stale);
        }
    }

    /// Has the next stale chapter laid out, the one that shows first, and takes in the one that was.
    pub(super) fn renew_chapters(&mut self) -> Result<()> {
        // What is held on to is of the chapters as they are.
        let held = self.selected.is_some() || self.over_page.is_some() || self.looked_at.is_some() || self.alone.here.is_some();
        if self.beside.fresh.is_some() && !held {
            self.take_fresh()?;
        }
        if self.beside.making.is_none() && self.beside.fresh.is_none() && !self.beside.stale.is_empty() {
            let here = self.at.0;
            self.beside.stale.sort_by_key(|i| std::cmp::Reverse(i.abs_diff(here)));
            self.beside.stale.dedup();
            let next = self.beside.stale[self.beside.stale.len() - 1];
            if self.order_chapter(next) {
                self.beside.stale.pop();
                self.beside.making = Some(next);
            }
        }
        Ok(())
    }

    /// Puts a chapter in the place of the one there was, with what shows where it is.
    fn take_fresh(&mut self) -> Result<()> {
        let Some((i, fresh)) = self.beside.fresh.take() else { return Ok(()) };
        if !self.sections.contains_key(&i) {
            return Ok(());
        }
        // Of a strip, the first text in the window and how far down that is; of pages, where the reader last went.
        let (top, flows) = (self.at, self.flows());
        let (mut down, mut by, mut cfi) = (0.0, 0.0, None);
        if flows {
            let (over, section) = (self.over.1, self.section(top.0)?);
            down = section.strip().1 * top.1 as f32 + over;
            if let Some(place) = section.first_on(top.1, over) {
                cfi = section.cfi_of(place);
                by = section.point_of_place(place).map_or(0.0, |p| p.1);
            }
        }
        self.beside.looked = None;
        let old = self.sections.insert(i, fresh);
        self.let_go(old);
        self.marks.remove(&i);
        self.results_in.clear();
        self.untie_ink();
        self.paint_anew();
        (self.spoken, self.heard_to, self.found, self.reached, self.ended, self.press) = (None, None, None, None, None, None);
        if let Some(r) = &mut self.aloud {
            r.stale = true;
        }
        if flows {
            let section = self.section(top.0)?;
            let now = cfi.and_then(|c| section.find(&c)).and_then(|(place, _)| section.point_of_place(place)).map_or(by, |p| p.1);
            (self.at, self.over) = ((top.0, 0), (0.0, 0.0));
            self.scroll(down + now - by)?;
        } else {
            let location = self.open.config().location.clone().filter(|l| self.doc.section_of(l) == Some(top.0));
            match location {
                Some(cfi) => self.go_to_cfi(&cfi)?,
                None => self.at.1 = self.at.1.min(self.tiles(top.0)? - 1),
            }
        }
        self.show()
    }

    /// What of these sentences is to be read of a book beside its translation.
    pub(super) fn chosen_lines(&mut self, section: usize, lines: Vec<Arc<crate::speech::text::Line>>) -> Result<Vec<Arc<crate::speech::text::Line>>> {
        let s = &self.style.settings;
        let translated = match s.tts_read_aloud_text.as_str() {
            _ if !s.translation_enabled => return Ok(lines),
            "translated" => true,
            "source" => false,
            _ => return Ok(lines),
        };
        let dom = self.section(section)?.dom();
        let is = |l: &Arc<crate::speech::text::Line>| matches!(l.whole(), Some((crate::speech::text::At::Epub(p), _)) if crate::bilingual::is_translation(dom, p.node));
        let chosen: Vec<_> = lines.iter().filter(|l| is(l) == translated).cloned().collect();
        // A chapter of which nothing is translated yet is read as it is, not passed over.
        Ok(if chosen.is_empty() { lines } else { chosen })
    }
}
