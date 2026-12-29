//! The PDF owns text positions. EPUB sections can borrow a continuation from
//! either neighbor, so their numbers alone cannot identify selected words.
use super::*;

pub(super) const RANGES: &str = "pdfRanges";

pub(super) fn ranges(note: &Note) -> Vec<[usize; 3]> {
    if let Some(parts) = note.rest.get(RANGES).and_then(|v| v.as_array()) {
        return parts.iter().map(|p| {
            let [page, start, end]: [usize; 3] = serde_json::from_value(p.clone()).ok()?;
            (start < end).then_some([page, start, end])
        }).collect::<Option<_>>().unwrap_or_default();
    }
    // Original PDF highlights already know their byte range.
    if let Some(p) = note.rest.get("letters") && let Some(page) = page_of(note)
        && let Ok([a, b]) = serde_json::from_value::<[usize; 2]>(p.clone()) && a < b {
        return vec![[page, a, b]];
    }
    Vec::new()
}

impl<P: Clone> Reader<'_, P> {
    pub(super) fn switch_position(&mut self) -> Result<String> {
        if !self.fixed() {
            return self.here();
        }
        let (page, above) = self.stand()?;
        if let Some((cfi, original, _)) = &self.pdf_position && *original == page {
            return Ok(cfi.clone());
        }
        let here = page_cfi(page);
        if self.flows() && !self.sideways() && above > 0. {
            let y = self.crop((page, 0)).y + above / self.strip_scale(page);
            let at = self.text(page).place_within(0., y);
            self.pdf_position = Some((here.clone(), page, at));
            return Ok(here);
        }
        Ok(self.location().filter(|c| c.contains('!') && cfi::section(c) == Some(page)).unwrap_or(here))
    }

    pub(super) fn anchor_note(&mut self, note: &mut Note, part: &Part) -> Result<()> {
        let single;
        let parts = match part {
            Part::Epub(i, a, b) => {
                single = [(*i, *a, *b)];
                &single[..]
            }
            Part::Sections(parts) => parts,
            _ => return Ok(()),
        };
        let mut ranges = Vec::new();
        for &(i, a, b) in parts {
            self.section(i)?.pdf_ranges(a, b, &mut ranges);
        }
        if let Some(first) = ranges.first() {
            note.page = Some(first[0] as f64 + 1.);
            note.rest.insert(RANGES.into(), ranges.into());
        }
        Ok(())
    }

    pub(super) fn source_hit(&mut self, page: usize, range: &Range<usize>) -> Result<Option<(usize, Place, Place)>> {
        let n = self.sections_of_book();
        if page < n {
            for i in [Some(page), page.checked_sub(1), (page + 1 < n).then_some(page + 1)].into_iter().flatten() {
                if let Some((a, b)) = self.section(i)?.pdf_places(&[[page, range.start, range.end]]) {
                    return Ok(Some((i, a, b)));
                }
            }
        }
        Ok(None)
    }

    /// Imported ranges must be safe to slice, even when only one piece is on screen.
    pub(super) fn pdf_part(&mut self, spans: impl IntoIterator<Item = [usize; 3]>) -> Option<Part> {
        let mut parts = Vec::new();
        for [page, a, b] in spans {
            if page >= self.sections_of_book() { return None }
            self.text(page).content.get(a..b)?;
            parts.push((page, a..b));
        }
        match parts.as_slice() {
            [] => None,
            [(page, range)] => Some(Part::Pdf(*page, range.clone())),
            _ => Some(Part::Pages(parts)),
        }
    }

    /// A single editable note can have visible pieces on more than one page.
    pub(super) fn part_of(&mut self, id: &str) -> Result<Option<Part>> {
        if self.source.is_some() {
            let spans = self.open.config().booknotes.iter().find(|n| n.id == id && (self.reflow.is_some() || n.rest.contains_key(RANGES))).map(ranges);
            if self.fixed() && let Some(spans) = spans {
                // A visible fragment alone would replace the complete note on a drag.
                return Ok(self.pdf_part(spans));
            }
            let spans = spans.unwrap_or_default();
            let mut sections = std::collections::BTreeSet::new();
            for &[page, _, _] in &spans {
                if page < self.sections_of_book() {
                    sections.extend(page.saturating_sub(1)..=(page + 1).min(self.sections_of_book() - 1));
                }
            }
            let mut parts = Vec::new();
            for i in sections {
                if let Some((a, b)) = self.section(i)?.pdf_places(&spans) {
                    parts.push((i, a, b));
                }
            }
            if let Some(part) = Part::sections(parts) {
                return Ok(Some(part));
            }
        }
        Ok(self.marks.values().flatten().find(|m| m.id == id && !m.copy).map(|m| m.part.clone()))
    }
}
