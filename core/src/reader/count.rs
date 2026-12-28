//! What the footer says of where the reader is: pages and time left, the printed book's page, and
//! pages as this window has them. By the rules of Readest's ProgressBar.tsx and chapterScreens.ts.

use super::*;

/// Bytes Readest takes to be read in a minute, and to be on a page.
const A_PAGE: f64 = 1500.0;

/// How many screens the chapters laid out so far take: what is counted stays as it is within a
/// chapter, so the total doesn't move while one reads.
#[derive(Default)]
pub(super) struct Screens {
    seen: HashMap<usize, usize>,
    counted: Option<(usize, HashMap<usize, usize>)>,
}

impl<P: Clone> Reader<'_, P> {
    /// The last of these places at or before the end of what is shown.
    pub(super) fn last_before(&mut self, list: &[(usize, Option<String>)]) -> Option<usize> {
        let (i, before) = self.stand().ok()?;
        let (flows, above) = (self.flows(), self.above());
        // In the book's order, which a list of contents needn't have.
        let mut order: Vec<usize> = (0..list.len()).collect();
        order.sort_by_key(|&k| list[k].0);
        order.into_iter().rev().find(|&k| match &list[k] {
            (section, _) if *section != i => *section < i,
            (_, None) => true,
            (_, Some(f)) => self.section(i).ok().and_then(|s| s.point_of_fragment(f).map(|at| {
                if flows { at.1 <= before + above + 1.0 } else { s.tile_of(at) as f32 <= before }
            })).unwrap_or(true),
        })
    }

    /// The screen the reader is at in the chapter, from 0, and how many it has.
    fn screen_of(&mut self) -> Result<(usize, usize)> {
        let (i, before) = self.stand()?;
        if self.flows() {
            let room = self.window().1.max(1.0);
            let all = match &self.doc {
                Doc::Epub(_) => self.section(i)?.strip().0,
                Doc::Pdf { .. } => self.height_of_page(i)?,
            };
            return Ok(((before / room) as usize, (all / room).ceil().max(1.0) as usize));
        }
        let columns = Geometry::new(&self.style).columns;
        Ok((self.at.1 / columns, self.tiles(i)?.div_ceil(columns)))
    }

    /// How many pages are left in the chapter, or of a PDF, and how many minutes they take.
    pub(super) fn left(&mut self, entry: Option<usize>) -> Result<(u64, u64)> {
        let (i, part) = self.progress()?;
        let Doc::Epub(book) = &self.doc else {
            let left = (self.sections_of_book() - i) as u64;
            return Ok((left, self.minutes(left as f64)));
        };
        let book = book.clone();
        let (here, total) = (book.location(i, part) - 1, book.locations());
        let (screen, screens) = self.screen_of()?;
        let rest = ((screens - screen.min(screens)).max(1) as u64).min(total - here);
        let at = |k: usize| self.places_of_contents.get(k).copied();
        let Some(from) = entry.and_then(at) else { return Ok((rest, self.minutes(rest as f64))) };
        // Contents entries that share a chapter's file end where the next one starts.
        let end = (entry.unwrap_or(0) + 1..self.places_of_contents.len()).filter_map(at).find(|n| *n > from).map_or(total, |n| n - 1);
        let (first, next) = (book.location(i, 0.0) - 1, book.location(i, 1.0) - 1);
        let share = book.progress(i, 1.0) - book.progress(i, 0.0);
        let on_a_screen = share * total as f64 / screens as f64;
        if on_a_screen <= 0.0 {
            return Ok((rest, self.minutes(rest as f64)));
        }
        let ends_on = if end >= next { screens as f64 + (end - next) as f64 / on_a_screen } else { end.saturating_sub(first) as f64 / on_a_screen };
        let pages = (ends_on.round() - screen as f64).max(1.0) as u64;
        Ok((pages, self.minutes(end.saturating_sub(here).max(1) as f64)))
    }

    fn minutes(&self, pages: f64) -> u64 {
        crate::stats::minutes(pages, self.timed.usual)
    }

    /// The page of the printed book, and how many it has: by the book's own list, or by the number
    /// the reader gave.
    pub(super) fn printed(&mut self) -> Result<Option<(String, u64)>> {
        let s = &self.style.settings;
        let given = if s.progress_style == "reference" { s.reference_page_count } else { 0 };
        let estimate = |part: f64, of: u64| ((part * of as f64).ceil() as u64).clamp(1, of).to_string();
        let part = self.number()? as f64 / self.numbers().max(1) as f64;
        let Doc::Epub(book) = &self.doc else {
            let of = self.sections_of_book() as u64;
            return Ok(Some((self.number()?.to_string(), of)));
        };
        let book = book.clone();
        if book.pages.is_empty() {
            return Ok((given > 0).then(|| (estimate(part, given), given)));
        }
        let highest = book.pages.iter().filter_map(|p| p.label.parse::<u64>().ok()).max();
        let of = highest.unwrap_or(book.pages.len() as u64);
        let list: Vec<_> = book.pages.iter().map(|p| (p.section, p.fragment.clone())).collect();
        let label = self.last_before(&list).map(|k| book.pages[k].label.clone()).filter(|l| !l.is_empty());
        Ok(Some((label.unwrap_or_else(|| estimate(part, of)), of)))
    }

    /// Whether pages are this window's, not 1500 bytes of the book each.
    fn counts_screens(&self) -> bool {
        let s = &self.style.settings;
        !s.stable_page_numbers && s.progress_style == "fraction" && !self.flows() && matches!(self.doc, Doc::Epub(_))
    }

    /// How many screens each chapter takes. Those not seen yet are taken to be like those that were.
    fn screens_of_all(&mut self) -> Vec<usize> {
        let Doc::Epub(book) = &self.doc else { return Vec::new() };
        let book = book.clone();
        let here = self.at.0;
        if self.screens.counted.as_ref().is_none_or(|c| c.0 != here) {
            let columns = Geometry::new(&self.style).columns;
            let laid: Vec<_> = self.sections.iter().map(|(i, s)| (*i, s.tiles().div_ceil(columns))).collect();
            self.screens.seen.extend(laid);
            self.screens.counted = Some((here, self.screens.seen.clone()));
            self.numbered = false;
        }
        let seen = &self.screens.counted.as_ref().unwrap().1;
        let bytes: f64 = seen.keys().map(|&i| book.spine[i].size as f64).sum();
        let screens: f64 = seen.values().map(|&n| n as f64 - 0.5).sum();
        let on_one = if screens > 0.0 && bytes > 0.0 { bytes / screens } else { A_PAGE };
        let count = |(i, s): (usize, &crate::epub::SpineItem)| match seen.get(&i) {
            _ if s.size == 0 => 0,
            Some(n) => *n,
            None => (s.size as f64 / on_one) as usize + 1,
        };
        book.spine.iter().enumerate().map(count).collect()
    }

    /// The page the reader is told they are on, and how many there are.
    pub(super) fn told_number(&mut self) -> Result<(u64, u64)> {
        if !self.counts_screens() {
            return Ok((self.number()?, self.numbers()));
        }
        let counts = self.screens_of_all();
        let (i, (screen, _)) = (self.at.0, self.screen_of()?);
        let here = (counts[..i].iter().sum::<usize>() + screen + 1) as u64;
        let all = (counts.iter().sum::<usize>() as u64).max(here);
        Ok((if self.at_end()? { all } else { here }, all))
    }

    /// Goes to a page by the number the reader is told.
    pub(super) fn go_to_number(&mut self, n: u64) -> Result<()> {
        if self.counts_screens() {
            let (counts, mut left) = (self.screens_of_all(), n.max(1) as usize - 1);
            let last = counts.iter().rposition(|c| *c > 0).unwrap_or(0);
            for (i, count) in counts.into_iter().enumerate() {
                if left < count || i == last {
                    let columns = Geometry::new(&self.style).columns;
                    // How many it takes was a guess until now.
                    let tiles = self.tiles(i)?;
                    let screen = left.min(count.saturating_sub(1)) * tiles.div_ceil(columns) / count.max(1);
                    (self.at, self.over) = ((i, screen * columns), (0.0, 0.0));
                    return Ok(());
                }
                left -= count;
            }
            return Ok(());
        }
        let n = n.clamp(1, self.numbers());
        match &self.doc {
            Doc::Pdf { .. } => self.go_to_place(n as usize - 1, None),
            // To the middle of what the number stands for, which no rounding misses.
            Doc::Epub(book) => {
                let bytes: u64 = book.spine.iter().map(|s| s.size).sum();
                self.go_to_fraction((n as f64 - 0.5) * A_PAGE / bytes.max(1) as f64)
            }
        }
    }

    /// The same before that, as if each entry was where its chapter begins. A PDF says at once where they are.
    pub(super) fn guess_contents(&mut self) {
        let Doc::Epub(book) = &self.doc else {
            self.number_contents();
            return;
        };
        let (screens, all) = (self.counts_screens(), self.numbers() as f64);
        let guess = |i: usize| if screens { (book.progress(i, 0.0) * all) as u64 + 1 } else { book.location(i, 0.0) };
        (self.tell)(Tell::Guesses(book.toc.iter().map(|t| guess(t.section)).collect()));
    }

    /// Works out the page numbers in the contents, once, and again when pages are counted anew.
    pub(super) fn number_contents(&mut self) -> bool {
        if std::mem::replace(&mut self.numbered, true) {
            return false;
        }
        let (numbers, ticks) = match &self.doc {
            Doc::Pdf { pdf, .. } => {
                let of = pdf.pages() as f64;
                (pdf.toc.iter().map(|t| t.section as u64 + 1).collect(), pdf.toc.iter().map(|t| (t.section, t.section as f64 / of)).collect::<Vec<_>>())
            }
            Doc::Epub(book) => {
                let book = book.clone();
                if self.parts_of_contents.len() != book.toc.len() {
                    // Goes on once they are found.
                    self.painting.find_contents(&book);
                    return false;
                }
                self.places_of_contents = self.parts_of_contents.iter().map(|&(i, part)| book.location(i, part)).collect();
                let numbers = if self.counts_screens() {
                    let counts = self.screens_of_all();
                    self.numbered = true;
                    let page = |&(i, part): &(usize, f64)| counts[..i].iter().sum::<usize>() + ((part * counts[i] as f64) as usize).min(counts[i].saturating_sub(1)) + 1;
                    self.parts_of_contents.iter().map(|p| page(p) as u64).collect()
                } else {
                    self.places_of_contents.clone()
                };
                (numbers, book.toc.iter().map(|t| (t.section, book.progress(t.section, 0.0))).collect())
            }
        };
        // Where chapters start, but for the first and the last, which would crowd the bar's ends.
        let last = self.sections_of_book() - 1;
        let mut ticks: Vec<f64> = ticks.into_iter().filter(|(i, _)| *i >= 1 && *i < last).map(|t| t.1).collect();
        ticks.sort_by(f64::total_cmp);
        ticks.dedup();
        let ticks = if ticks.len() > 2 { ticks[1..ticks.len() - 1].to_vec() } else { Vec::new() };
        (self.tell)(Tell::Numbers { contents: numbers, ticks });
        // The time left in the chapter can be told now.
        if self.style.settings.show_remaining_time || self.style.settings.show_remaining_pages {
            let _ = self.show();
        }
        true
    }
}

