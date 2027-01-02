//! What is printed on a PDF's page besides its text: running headers and footers, the page's number, the marks of
//! notes and the notes at its foot. The file doesn't say what is what. It is told by where a line stands and how
//! large it is, and by what the pages around it have in the same place.

use super::text::{Piece, Text};
use crate::speech::skips::{Skips, is_cut, is_mark, letters, marks_after, numbers};
use std::ops::Range;

/// How many pages before and after one tell what it has in common with them: two or more on the same side of the book.
pub const AROUND: usize = 4;

/// A line of the file, on the page.
struct Printed {
    text: Range<usize>,
    left: f32,
    right: f32,
    /// What its letters stand on, and how large they are.
    base: f32,
    em: f32,
    letters: usize,
    /// It runs another way than from the left to the right.
    turned: bool,
}

/// All that stands level on the page.
struct Band {
    lines: Vec<usize>,
    base: f32,
    em: f32,
    words: String,
}

/// A page, as it is compared with others.
pub struct Sheet<'a> {
    page: usize,
    high: f32,
    text: &'a Text,
    lines: Vec<Printed>,
    /// From the top.
    bands: Vec<Band>,
}

/// How large most letters of some pages are, and how far apart their lines.
struct Usual {
    em: f32,
    step: f32,
}

/// What of a page's text is left out, and where a sentence ends or a word goes on though no sign says so.
#[derive(Default)]
pub struct Cuts {
    pub out: Vec<Range<usize>>,
    /// Where lines begin that are of another size than the one before: a chapter's title is no part of its first sentence.
    pub breaks: Vec<usize>,
    /// Where a line begins whose first letter is a large one before it.
    pub glued: Vec<usize>,
}

/// The value in the middle, where each counts as often as it says.
fn middle(mut all: Vec<(f32, usize)>) -> Option<f32> {
    all.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = all.iter().map(|a| a.1).sum::<usize>() / 2;
    let mut sum = 0;
    all.iter().find(|a| { sum += a.1; sum > half }).map(|a| a.0)
}

fn usual<'a>(sheets: impl Iterator<Item = &'a Sheet<'a>> + Clone) -> Usual {
    let em = middle(sheets.clone().flat_map(|s| s.lines.iter().map(|l| (l.em, l.letters))).collect()).unwrap_or(10.0);
    let steps = sheets.flat_map(|s| s.bands.windows(2).map(|b| b[1].base - b[0].base)).filter(|d| (0.8 * em..3.0 * em).contains(d));
    Usual { em, step: middle(steps.map(|d| (d, 1)).collect()).unwrap_or(1.3 * em) }
}

impl<'a> Sheet<'a> {
    pub fn of(page: usize, high: f32, text: &'a Text) -> Self {
        let count = |p: &Piece| text.content[p.text.clone()].chars().filter(|c| c.is_alphanumeric()).count();
        // What the file has on one line may be on two of the page: a number that stands a little under the last.
        let base = |p: &Piece| p.place.as_coeffs()[5];
        let level = |a: &Piece, b: &Piece| a.line == b.line && (base(a) - base(b)).abs() < 0.7 * a.size.max(b.size);
        let lines: Vec<Printed> = text.pieces.chunk_by(level).filter_map(|line| {
            let main = line.iter().max_by_key(|p| count(p)).filter(|p| count(p) > 0)?;
            let [_, sin, _, _, _, base] = main.place.as_coeffs();
            let (left, right) = line.iter().filter(|p| !p.blank(&text.content)).map(|p| p.place.transform_rect_bbox(hayro::kurbo::Rect::new(0.0, 0.0, p.width, 0.1)))
                .fold((f32::INFINITY, f32::NEG_INFINITY), |(l, r), b| (l.min(b.x0 as f32), r.max(b.x1 as f32)));
            Some(Printed { text: line[0].text.start..line[line.len() - 1].text.end, left, right, base: base as f32, em: main.size as f32, letters: line.iter().map(count).sum(), turned: sin.abs() > 0.1 })
        }).collect();
        let mut level: Vec<usize> = (0..lines.len()).filter(|&i| !lines[i].turned).collect();
        level.sort_by(|&a, &b| lines[a].base.total_cmp(&lines[b].base));
        let mut bands: Vec<Band> = Vec::new();
        for i in level {
            let l = &lines[i];
            match bands.last_mut().filter(|b| l.base - b.base < 0.4 * b.em.max(l.em)) {
                Some(b) => b.lines.push(i),
                None => bands.push(Band { lines: vec![i], base: l.base, em: l.em, words: String::new() }),
            }
        }
        for b in &mut bands {
            b.lines.sort_by(|&i, &k| lines[i].left.total_cmp(&lines[k].left));
            b.words = b.lines.iter().map(|&i| text.content[lines[i].text.clone()].trim()).collect::<Vec<_>>().join(" ");
            b.em = b.lines.iter().map(|&i| &lines[i]).max_by_key(|l| l.letters).map_or(b.em, |l| l.em);
        }
        Self { page, high, text, lines, bands }
    }

    /// Small print at the foot of this page. Reflow checks the label and
    /// its reference separately, including Unicode superscript digits.
    pub(super) fn small_print(&self) -> impl Iterator<Item = Range<usize>> + '_ {
        let em = usual(std::iter::once(self)).em;
        self.lines.iter().filter(move |l| {
            !l.turned && l.base > 0.4 * self.high && l.em <= 0.93 * em && l.letters > 1
        }).map(|l| l.text.clone())
    }

    /// Those within a fifth of the page from its top or its foot, no more than a few, the outermost first.
    fn edge(&self, low: bool) -> impl Iterator<Item = usize> {
        let n = self.bands.len();
        (0..n.min(4)).map(move |k| if low { n - 1 - k } else { k }).filter(move |&i| if low { self.bands[i].base > 0.8 * self.high } else { self.bands[i].base < 0.2 * self.high })
    }

    /// Whether more is between one and the text than between two lines of that.
    fn apart(&self, i: usize, low: bool, usual: &Usual) -> bool {
        let next = if low { i.checked_sub(1) } else { Some(i + 1) }.and_then(|k| self.bands.get(k));
        next.is_none_or(|n| (n.base - self.bands[i].base).abs() > 1.35 * usual.step)
    }

    /// The running headers and footers on it, and its number.
    fn furniture(&self, others: &[&Sheet], usual: &Usual) -> Vec<usize> {
        let mut out = Vec::new();
        for low in [false, true] {
            // What isn't one ends them: behind it is the text.
            for i in self.edge(low) {
                if out.contains(&i) || !self.is_furniture(i, low, others, usual) {
                    break;
                }
                out.push(i);
                // A gap below a header or above a page number ends that group.
                // Repeated lines beyond it may be body text or footnotes.
                if self.apart(i, low, usual) {
                    // A separate imprint can stand well above a running
                    // title. Cross this gap only for an independently
                    // confirmed folio, never for repeated body text.
                    if !low && self.edge(false).any(|k| k == i + 1)
                        && self.apart(i + 1, false, usual)
                        && self.bands[i + 1].em <= usual.em
                        && self.aligned_folio(i + 1, others)
                    {
                        out.push(i + 1);
                    }
                    break;
                }
            }
        }
        out
    }

    fn aligned_folio(&self, i: usize, others: &[&Sheet]) -> bool {
        let band = &self.bands[i];
        let (mine, _) = numbers(&band.words);
        let [number] = mine.as_slice() else { return false };
        others.iter().filter(|o| {
            let by = self.page as i64 - o.page as i64;
            o.edge(false).any(|k| {
                let peer = &o.bands[k];
                (peer.base - band.base).abs() < 0.4 * band.em
                    && (peer.em - band.em).abs() < 0.06 * band.em
                    && numbers(&peer.words).0.contains(&(number.0 - by, number.1))
            })
        }).nth(1).is_some()
    }

    fn is_furniture(&self, i: usize, low: bool, others: &[&Sheet], usual: &Usual) -> bool {
        let band = &self.bands[i];
        let (mine, alone) = numbers(&band.words);
        if low && !alone && band.em <= 0.93 * usual.em && self.referenced_note(i, usual) {
            return false;
        }
        // A large chapter numeral may coincide with a section number
        // or a date elsewhere on a nearby page.
        if !low && alone && band.em >= 1.2 * usual.em {
            return self.aligned_folio(i, others);
        }
        // A number that goes up as the pages do, wherever on them it is; by two where the file has two pages of a book on each.
        let counts = |o: &&&Sheet| {
            let by = self.page as i64 - o.page as i64;
            [false, true].into_iter().flat_map(|low| o.edge(low)).any(|k| {
                numbered_peer(&mine, &o.bands[k].words, by)
            })
        };
        if !mine.is_empty() && others.iter().filter(counts).count() >= if alone { 1 } else { 2.min(others.len()) } && (alone || band.em < 1.2 * usual.em) && !others.is_empty() {
            return true;
        }
        if alone {
            // On a page by itself in the way it is numbered: small, at the foot, and away from the text.
            return low && !mine[0].1 && band.em < 1.1 * usual.em && self.apart(i, low, usual) && i + 1 == self.bands.len();
        }
        // A slide's title comes again on the next one, but it is larger than a header.
        if band.em > 1.15 * usual.em {
            return false;
        }
        let own = letters(&band.words);
        let same = |o: &&Sheet| own.is_some() && o.edge(low).any(|k| (o.bands[k].base - band.base).abs() < 0.02 * self.high && letters(&o.bands[k].words) == own);
        if others.iter().any(same) {
            return true;
        }
        // One of its own on each page, as a dictionary has them, or of a chapter that is hardly longer than a page: where
        // and as large as others have something there that is away from their text.
        let alike: Vec<bool> = others.iter().filter_map(|o| {
            let k = o.edge(low).find(|&k| (o.bands[k].base - band.base).abs() < 0.4 * band.em && (o.bands[k].em - band.em).abs() < 0.06 * band.em)?;
            Some(o.apart(k, low, usual))
        }).collect();
        self.apart(i, low, usual) && alike.len() >= 3.max(others.len() * 2 / 5) && alike.iter().filter(|a| **a).count() * 5 >= alike.len() * 4
    }

    /// The notes at its foot: lines in small print with nothing larger under them, from one on that begins with a mark.
    fn notes(&self, furniture: &[usize], usual: &Usual, goes_over: Option<f32>) -> Vec<usize> {
        let own = |i: usize| furniture.iter().any(|&b| self.bands[b].lines.contains(&i)) || self.lines[i].turned;
        let level: Vec<usize> = (0..self.lines.len()).filter(|&i| !own(i)).collect();
        let is_large = |l: &Printed| l.em > 0.93 * usual.em && l.letters > 1;
        let all: usize = level.iter().map(|&i| self.lines[i].letters).sum();
        // A page all in small print is there to be read.
        if level.iter().map(|&i| &self.lines[i]).filter(|l| is_large(l)).map(|l| l.letters).sum::<usize>() * 7 < all {
            return Vec::new();
        }
        let over = |a: &Printed, b: &Printed| a.left < b.right && b.left < a.right;
        let small: Vec<usize> = level.iter().copied().filter(|&i| {
            let l = &self.lines[i];
            !is_large(l) && !level.iter().map(|&k| &self.lines[k]).any(|q| is_large(q) && q.base > l.base && over(q, l))
        }).collect();
        let first: Vec<&Printed> = small.iter().map(|&i| &self.lines[i]).filter(|l| self.note_mark(l).is_some()).collect();
        small.into_iter().filter(|&i| {
            let l = &self.lines[i];
            // ponytail: a note that goes on from the page before is told by that one's last not having ended.
            first.iter().any(|m| over(m, l) && l.base > m.base - 0.3 * l.em) || goes_over.is_some_and(|em| (em - l.em).abs() < 0.04 * em)
        }).collect()
    }

    // A reference in larger text outweighs a number that happens to count
    // up with the pages. Follow wrapped lines back to the start of the note.
    fn referenced_note(&self, i: usize, usual: &Usual) -> bool {
        for k in (0..=i).rev() {
            let band = &self.bands[k];
            if k < i && (!is_cut(&band.words) || self.apart(k + 1, true, usual)
                || (band.em - self.bands[i].em).abs() > 0.06 * band.em) {
                break;
            }
            if let Some(label) = band.lines.iter().find_map(|&n| self.note_mark(&self.lines[n])) {
                let mut marks = Vec::new();
                self.marks(Skips { marks: true, ..Default::default() }, &mut marks);
                return marks.iter().any(|r| self.text.content[r.clone()].trim() == label
                    && self.lines.iter().any(|l| l.base < band.base && l.em > 0.93 * usual.em && l.text.contains(&r.start)));
            }
        }
        false
    }

    fn note_mark(&self, l: &Printed) -> Option<&'a str> {
        let text = self.text.content[l.text.clone()].trim_start();
        let end = text.find(|c: char| c.is_whitespace() || c.is_alphabetic()).unwrap_or(text.len());
        let mark = text[..end].trim_end_matches(['.', ':']);
        (!mark.is_empty() && is_mark(mark) && text[end..].chars().any(char::is_alphabetic)).then_some(mark)
    }

    /// The marks of notes in its text: small, and above the line; or in brackets.
    fn marks(&self, skips: Skips, out: &mut Vec<Range<usize>>) {
        for l in &self.lines {
            let pieces = self.text.pieces.iter().filter(|p| p.text.start >= l.text.start && p.text.end <= l.text.end);
            for p in pieces.filter(|p| skips.marks && !l.turned && p.size < 0.85 * f64::from(l.em) && is_mark(&self.text.content[p.text.clone()])) {
                let up = l.base - p.place.as_coeffs()[5] as f32;
                let before = &self.text.content[l.text.start..p.text.start];
                if up > 0.12 * l.em && (before.trim().is_empty() || marks_after(before)) {
                    out.push(p.text.clone());
                }
            }
            out.extend(skips.marks_in(&self.text.content[l.text.clone()]).map(|r| l.text.start + r.start..l.text.start + r.end));
        }
    }
}

/// Running bands and note lines, before applying the reader's speech preferences.
fn margins(here: &Sheet, sheets: &[Sheet], with_notes: bool) -> (Vec<usize>, Vec<usize>) {
    let page = here.page;
    let near = |page: usize| sheets.iter().filter(move |s| s.page.abs_diff(page) <= AROUND);
    let around = |page: usize| near(page).filter(|s| s.page != page).collect::<Vec<_>>();
    let usual_here = usual(near(page));
    let furniture = here.furniture(&around(page), &usual_here);
    let notes = if with_notes {
        let before = page.checked_sub(1).and_then(|p| sheets.iter().find(|s| s.page == p)).and_then(|b| {
            let last = b.notes(&b.furniture(&around(page - 1), &usual_here), &usual_here, None).into_iter().map(|i| &b.lines[i]).max_by(|a, b| a.base.total_cmp(&b.base))?;
            is_cut(&b.text.content[last.text.clone()]).then_some(last.em)
        });
        here.notes(&furniture, &usual_here, before)
    } else { Vec::new() };
    (furniture, notes)
}

#[derive(Default)]
pub(super) struct Parts {
    pub running: Vec<Range<usize>>,
    pub notes: Vec<Range<usize>>,
    pub marks: Vec<Range<usize>>,
}

/// Repeated print down a margin, as distinct from a rotated label in a figure.
pub(super) fn repeated_side(page: usize, range: &Range<usize>, sheets: &[Sheet]) -> bool {
    let Some(here) = sheets.iter().find(|s| s.page == page) else { return false };
    let Some(line) = here.lines.iter().find(|l| l.turned && l.letters >= 20 && l.text == *range) else { return false };
    let words = &here.text.content[range.clone()];
    sheets.iter().filter(|s| s.page != page && s.lines.iter().any(|l| {
        l.turned && (l.left - line.left).abs() < line.em && (l.base - line.base).abs() < line.em
            && &s.text.content[l.text.clone()] == words
    })).nth(1).is_some()
}

fn numbered_peer(found: &[(i64, bool)], other: &str, by: i64) -> bool {
    numbers(other).0.iter().any(|n| found.iter()
        .any(|m| m.1 == n.1 && (m.0 - n.0 == by || m.0 - n.0 == 2 * by)))
}

#[test]
fn a_repeated_value_in_prose_is_not_a_progressing_folio() {
    let marks = numbers("At this step reduce modulo 4.").0;
    assert!(!numbered_peer(&marks, "A different formula modulo 4.", 2));
    assert!(numbered_peer(&marks, "A running title 2", 2));
    assert!(numbered_peer(&marks, "Another title 6", -1));
}

/// Reflow needs to keep the notes and their markers distinct from page furniture.
pub(super) fn parts(page: usize, sheets: &[Sheet]) -> Parts {
    reflow_parts(page, sheets, false)
}

pub(super) fn reflow_parts(page: usize, sheets: &[Sheet], strict: bool) -> Parts {
    let Some(here) = sheets.iter().find(|s| s.page == page) else { return Parts::default() };
    let (mut furniture, notes) = margins(here, sheets, true);
    if strict && !furniture.is_empty() {
        // A sentence ending in a number can match the sequence of folios
        // on the opposite edge. Require a peer at the same height before
        // discarding numbered prose attached to the body.
        let usual = usual(sheets.iter());
        furniture.retain(|&i| {
            let band = &here.bands[i];
            let (found, alone) = numbers(&band.words);
            let low = band.base > here.high / 2.;
            alone || found.is_empty() || here.apart(i, low, &usual)
                || sheets.iter().any(|s| s.page != page && s.edge(low).any(|j| {
                    let other = &s.bands[j];
                    (other.base - band.base).abs() < band.em
                        && (letters(&other.words) == letters(&band.words)
                            || numbered_peer(&found, &other.words, page as i64 - s.page as i64))
                }))
        });
    }
    let mut marks = Vec::new();
    here.marks(Skips { marks: true, ..Default::default() }, &mut marks);
    Parts {
        running: furniture.iter().flat_map(|&b| &here.bands[b].lines).map(|&i| here.lines[i].text.clone()).collect(),
        notes: notes.into_iter().map(|i| here.lines[i].text.clone()).collect(),
        marks,
    }
}

/// What of the page in the middle of some isn't read.
pub fn cuts(page: usize, sheets: &[Sheet], skips: Skips) -> Cuts {
    let mut cuts = Cuts::default();
    let Some(here) = sheets.iter().find(|s| s.page == page) else { return cuts };
    let (furniture, notes) = margins(here, sheets, skips.notes);
    let mut gone: Vec<usize> = Vec::new();
    if skips.furniture {
        gone.extend(furniture.iter().flat_map(|&b| &here.bands[b].lines));
        // What runs up the margin, or across the page. In a book that is written down the page all of it does.
        let of = |turned: bool| here.lines.iter().filter(|l| l.turned == turned).map(|l| l.letters).sum::<usize>();
        if of(true) * 4 < of(false) {
            gone.extend((0..here.lines.len()).filter(|&i| here.lines[i].turned));
        }
    }
    gone.extend(notes);
    cuts.out.extend(gone.iter().map(|&i| here.lines[i].text.clone()));
    here.marks(skips, &mut cuts.out);
    cuts.out.sort_by_key(|r| r.start);

    let kept: Vec<&Printed> = (0..here.lines.len()).filter(|i| !gone.contains(i)).map(|i| &here.lines[i]).collect();
    for pair in kept.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        let (before, after) = (here.text.content[a.text.clone()].trim(), here.text.content[b.text.clone()].trim());
        if a.letters == 1 && before.chars().count() == 1 && a.em > 1.5 * b.em {
            // The large letter a chapter begins with. A, I and O are words, too.
            let next = after.split(|c: char| !c.is_alphabetic()).next().unwrap_or_default().to_lowercase();
            if before.chars().all(char::is_uppercase) && !next.is_empty() && (!["A", "I", "O"].contains(&before) || ["s", "t", "n", "f", "ll", "nd", "ne", "nce", "fter"].contains(&&*next)) {
                cuts.glued.push(b.text.start);
            }
        } else if (a.em - b.em).abs() > 0.15 * a.em.max(b.em) && a.letters > 2 && b.letters > 2 && !(is_cut(before) && after.starts_with(char::is_lowercase)) {
            cuts.breaks.push(b.text.start);
        }
    }
    cuts
}
