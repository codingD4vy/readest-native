//! A page's text in the pieces pdf.js cuts it into for Readest (its getTextContent), each laid over the page as its
//! TextLayer does: what is under the pointer, what is selected and where that shows all follow from those pieces.

use super::*;
use std::hash::{Hash, Hasher};
use unicode_normalization::UnicodeNormalization;

/// A letter, or a few that are one glyph: where in the text, and from where to where along its piece's line, in points.
pub(super) struct Letter {
    text: Range<usize>,
    from: f64,
    to: f64,
}

/// A piece of the text, which has an element of its own in Readest: a part of a line, or a wide space.
pub(super) struct Piece {
    pub face: Option<u64>,
    reflow: ReflowFace,
    pub text: Range<usize>,
    letters: Range<usize>,
    /// From along its line, and below it, to the page. In points.
    pub place: Affine,
    pub size: f64,
    pub width: f64,
    stand_in: &'static StandIn,
    pub line: usize,
    /// Searchable text that the PDF does not actually paint, often an OCR layer.
    pub invisible: bool,
    /// Of a tall bracket, which math fonts hang from the line, how far it goes up from there and down, in ems.
    ink: Option<(f64, f64)>,
}

/// Hints for reflow only. The ordinary PDF text and its face IDs stay unchanged.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ReflowFace {
    pub math: bool,
    pub bold: bool,
    pub italic: bool,
    /// A single verified Computer Modern calligraphic capital.
    pub script: Option<char>,
    cmsy: bool,
}

impl ReflowFace {
    fn from_font(program: Option<&str>, declared: &str, weight: Option<u32>, italic: bool) -> Self {
        let name = program.unwrap_or(declared);
        let name = name.split_once('+').filter(|(tag, _)| tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()))
            .map_or(name, |(_, family)| family).to_ascii_lowercase();
        let family = name.trim_end_matches(|c: char| c.is_ascii_digit());
        let math = symbol_font(&name) || matches!(family,
            "cmbsy" | "msam" | "msbm" | "mtmi" | "mtmiz" | "rmtmi" | "mtsy" | "mtsyn" | "mtex" | "lcircle"
        ) || name.contains("chemicalpi");
        let bold = weight.is_some_and(|w| w >= 600) || name.contains("bold")
            || matches!(family, "cmbx" | "cmbxti" | "cmbxsl" | "cmbsy" | "cmmib" | "cmssbx");
        let italic = italic || name.contains("italic") || name.contains("oblique") || name.ends_with("-it")
            || matches!(family, "cmti" | "cmsl" | "cmssi" | "cmbxti" | "cmbxsl" | "cmmi" | "cmmib" | "mtmi" | "mtmiz" | "rmtmi");
        // A PDF's declared font name alone cannot establish a script alphabet.
        let cmsy = program.is_some() && family == "cmsy" && family.len() < name.len();
        Self { math, bold, italic, script: None, cmsy }
    }

    fn script_capital(self, text: &str, code: u32, glyph: Option<&str>) -> Option<char> {
        // A PDF may remap any slot or give it unrelated replacement text.
        let [letter @ b'A'..=b'Z'] = *text.as_bytes() else { return None };
        if !self.cmsy || code != u32::from(letter) || glyph != Some(text) {
            return None;
        }
        "𝒜ℬ𝒞𝒟ℰℱ𝒢ℋℐ𝒥𝒦ℒℳ𝒩𝒪𝒫𝒬ℛ𝒮𝒯𝒰𝒱𝒲𝒳𝒴𝒵".chars().nth(usize::from(letter - b'A'))
    }
}

/// The clear letters Readest lays over the page, by the kind of font there: where in its box pdf.js takes their line to
/// be, how far they go up and down from it, in ems, and how wide those from the space to the tilde are, in thousandths.
/// They are Arial, Times New Roman and Consolas.
pub(super) struct StandIn {
    line: f64,
    up: f64,
    down: f64,
    widths: &'static [u16],
}

static SANS: StandIn = StandIn { line: 27.0 / 33.0, up: 0.9053, down: 0.2119, widths: &[
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556,
    1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556,
    333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334, 584,
] };
static SERIF: StandIn = StandIn { line: 27.0 / 33.0, up: 0.8911, down: 0.2163, widths: &[
    250, 333, 408, 500, 500, 833, 778, 180, 333, 333, 500, 564, 250, 333, 250, 278, 500, 500, 500, 500, 500, 500, 500, 500, 500, 500, 278, 278, 564, 564, 564, 444,
    921, 722, 667, 667, 722, 611, 556, 722, 722, 333, 389, 722, 611, 889, 722, 722, 556, 722, 667, 556, 611, 722, 722, 944, 722, 722, 611, 333, 278, 333, 469, 500,
    333, 444, 500, 444, 500, 444, 333, 500, 500, 278, 278, 500, 278, 778, 500, 500, 500, 500, 333, 389, 278, 500, 500, 722, 500, 500, 444, 480, 200, 480, 541,
] };
static MONO: StandIn = StandIn { line: 28.0 / 36.0, up: 0.92, down: 0.251, widths: &[] };

impl StandIn {
    fn of(&self, c: char) -> f64 {
        let usual = if self.widths.is_empty() { 550 } else { 556 };
        f64::from((c as usize).checked_sub(32).and_then(|i| self.widths.get(i)).copied().unwrap_or(usual)) / 1000.0
    }

    /// How far above and below its line a letter's box goes, in points: a browser has it in whole pixels, `scale` of
    /// them a point, around the middle of a line that is as high as the letters are large.
    fn box_of(&self, size: f64, scale: f64) -> (f64, f64) {
        let (up, down) = ((self.up * size * scale).round(), (self.down * size * scale).round());
        let above = self.line * size - ((size * scale - up - down) / 2.0).floor() / scale;
        (above, (up + down) / scale - above)
    }
}

impl Piece {
    pub(super) fn blank(&self, content: &str) -> bool {
        content[self.text.clone()].trim().is_empty()
    }

    /// From how far along its line to where, and from how far above to how far below it.
    fn rect(&self, from: f64, to: f64, (up, down): (f64, f64)) -> Rect {
        let r = self.place.transform_rect_bbox(kurbo::Rect::new(from, -up, to, down));
        Rect { x: r.x0 as f32, y: r.y0 as f32, width: r.width() as f32, height: r.height() as f32 }
    }

    /// Its box as it is shown when all of it is selected.
    fn frame(&self) -> kurbo::Rect {
        let (up, down) = self.stand_in.box_of(self.size, 100.0);
        kurbo::Rect::new(0.0, -up, self.width, down)
    }

    /// The box of the text laid over it, which is as high as its letters are large, or that of its ink.
    pub fn run_frame(&self, from: f64, to: f64) -> kurbo::Rect {
        let (up, down) = self.ink.unwrap_or((self.stand_in.line, 1.0 - self.stand_in.line));
        self.place.transform_rect_bbox(kurbo::Rect::new(from, -up * self.size, to, down * self.size))
    }

    fn at(&self, x: f32, y: f32) -> Point {
        self.place.inverse() * Point::new(x.into(), y.into())
    }
}

/// How what is dragged over moves along: by letters, or by whole words or lines after a double or triple click.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum By {
    Letters,
    Words,
    Paragraphs,
}

/// Which piece of the text the pointer was last on, and whether that was before where it was pressed.
#[derive(Clone, Copy, Debug, Default)]
pub struct Last {
    pub piece: usize,
    pub back: bool,
}

/// A page's text in the order it was written, which for nearly all books is reading order.
#[derive(Default)]
pub struct Text {
    /// With a space where a gap shows one, and a line break after each line.
    pub content: String,
    letters: Vec<Letter>,
    pub(super) pieces: Vec<Piece>,
    /// Printed symbols that selectable text cannot faithfully describe.
    pub(super) protected: Vec<Point>,
    /// Byte positions of visible capitals printed with a small-cap glyph.
    pub(super) small_caps: Vec<usize>,
    /// ASCII digit positions where the font explicitly draws a raised digit.
    pub(super) superior_digits: Vec<usize>,
    /// Discretionary breaks and the end of their glyph, outside selection offsets.
    pub(super) soft_breaks: Vec<(usize, Point)>,
    /// Found when something is selected.
    pub(super) layout: std::cell::OnceCell<super::layout::Layout>,
}

impl Text {
    pub(super) fn reflow_face(&self, piece: &Piece) -> ReflowFace {
        piece.reflow
    }

    /// The piece at a point, the last of those that lie over each other.
    fn piece_at(&self, x: f32, y: f32) -> Option<usize> {
        self.pieces.iter().rposition(|p| p.size > 0.0 && p.frame().contains(p.at(x, y)))
    }

    /// Whether there is text at a point, not just a space.
    pub fn is_on(&self, x: f32, y: f32) -> bool {
        self.piece_at(x, y).is_some_and(|i| !self.pieces[i].blank(&self.content))
    }

    /// The gap between a piece's letters nearest to a point.
    fn gap_in(&self, piece: usize, x: f32, y: f32) -> usize {
        let piece = &self.pieces[piece];
        let along = piece.at(x, y).x;
        // The parts of a glyph that is more than one letter are as wide as each other.
        let gaps = self.letters[piece.letters.clone()].iter().flat_map(|l| {
            let text = &self.content[l.text.clone()];
            let part = (l.to - l.from) / text.chars().count().max(1) as f64;
            text.char_indices().enumerate().map(move |(k, (i, _))| (l.text.start + i, l.from + part * k as f64))
        }).chain([(piece.text.end, piece.width)]);
        gaps.min_by(|a, b| (a.1 - along).abs().total_cmp(&(b.1 - along).abs())).map_or(piece.text.start, |g| g.0)
    }

    /// The gap between letters nearest to a point, as a place in `content`: in the piece there, or else on the line level
    /// with it (Readest's getPdfCaretPosition).
    pub fn place_at(&self, x: f32, y: f32) -> Option<usize> {
        self.caret(x, y, &mut None)
    }

    /// While something is dragged there: in the column that was in, by the piece it was last on.
    pub fn caret(&self, x: f32, y: f32, last: &mut Option<usize>) -> Option<usize> {
        let layout = self.layout();
        let piece = self.piece_at(x, y).or_else(|| Some(layout.runs[layout.beside((x.into(), y.into()), *last)?].piece))?;
        *last = Some(piece);
        Some(self.gap_in(piece, x, y))
    }

    /// The letters, word or line at a point that a selection from `base` on is pulled to. By words or lines it stays, beside
    /// all text, at the end of the piece it was last in, or before that if it goes back: Readest spreads `.endOfContent` over
    /// the gaps, right next to that piece.
    pub fn pulled_to(&self, x: f32, y: f32, base: usize, by: By, last: &mut Last) -> Range<usize> {
        if by == By::Letters {
            let mut piece = Some(last.piece);
            let place = self.caret(x, y, &mut piece).unwrap_or(base);
            *last = Last { piece: piece.unwrap_or_default(), back: place < base };
            return place..place;
        }
        let Some(piece) = self.piece_at(x, y) else {
            let place = self.pieces.get(last.piece).map_or(base, |p| if last.back { p.text.start } else { p.text.end });
            return place..place;
        };
        let place = self.gap_in(piece, x, y);
        // An end before the first letter of a piece belongs to the text before it.
        let before = place > base && place == self.pieces[piece].text.start;
        *last = Last { piece: if before { piece.saturating_sub(1) } else { piece }, back: place < base };
        self.around_in(piece, place, by)
    }

    /// The place for a point on a page that a selection comes to from another: above all text it is its start, and below
    /// all its end (Readest's getCaretPositionInText).
    pub fn place_within(&self, x: f32, y: f32) -> usize {
        let frames = || self.pieces.iter().filter(|p| !p.blank(&self.content)).map(|p| p.place.transform_rect_bbox(p.frame()));
        let (first, last) = self.bounds();
        if frames().all(|f| f64::from(y) < f.y0) {
            first
        } else if frames().all(|f| f64::from(y) > f.y1) {
            last
        } else {
            self.place_at(x, y).unwrap_or(0)
        }
    }

    /// Where the page's text begins, and ends, as it is read.
    pub fn bounds(&self) -> (usize, usize) {
        self.layout().bounds().unwrap_or_default()
    }

    /// The text before a place, and after one: enough to look words up by.
    pub fn before(&self, place: usize) -> String {
        let from = (place.saturating_sub(1000)..=place).find(|&i| self.content.is_char_boundary(i)).unwrap_or(place);
        self.text_of(&(from..place))
    }

    pub fn after(&self, place: usize) -> String {
        let to = (place..=(place + 1000).min(self.content.len())).rev().find(|&i| self.content.is_char_boundary(i)).unwrap_or(place);
        self.text_of(&(place..to))
    }

    /// The piece that a place is in.
    pub fn piece_of(&self, place: usize) -> usize {
        self.pieces.partition_point(|p| p.text.end < place).min(self.pieces.len().saturating_sub(1))
    }

    /// The letters, the word or the line around a place, as a browser takes them: at the end of one it is in the next.
    pub fn around(&self, place: usize, by: By) -> Range<usize> {
        if self.pieces.is_empty() {
            return place..place;
        }
        // Where one piece ends right where another begins, it is in the latter.
        let i = self.piece_of(place);
        let next = self.pieces.get(i + 1).is_some_and(|p| p.text.start == place);
        self.around_in(i + usize::from(next), place, by)
    }

    fn around_in(&self, piece: usize, place: usize, by: By) -> Range<usize> {
        let text = &self.pieces[piece].text;
        match by {
            By::Letters => place..place,
            By::Words => {
                let words = self.content[text.clone()].split_word_bound_indices().map(|(i, w)| text.start + i..text.start + i + w.len());
                words.take_while(|w| w.start <= place).last().unwrap_or(place..place)
            }
            By::Paragraphs => {
                let from = self.content[..place].rfind('\n').map_or(0, |i| i + 1);
                from..self.content[place..].find('\n').map_or(self.content.len(), |i| place + i)
            }
        }
    }

    /// The word at a point that is on it.
    pub fn word_at(&self, x: f32, y: f32) -> Option<Range<usize>> {
        let piece = self.piece_at(x, y)?;
        let place = self.gap_in(piece, x, y);
        let word = self.around(place, By::Words);
        // Readest takes the nearest word where there is only a space.
        let blank = |r: &Range<usize>| self.content[r.clone()].trim().is_empty();
        if !blank(&word) {
            return Some(word);
        }
        let before = self.content[..place].char_indices().next_back().map(|(i, _)| self.around(i, By::Words));
        before.filter(|w| !blank(w))
    }

    /// A box for each line of a range.
    pub fn rects(&self, range: &Range<usize>) -> Vec<Rect> {
        let mut out: Vec<(usize, Rect)> = Vec::new();
        for (piece, l) in self.within(range).filter(|(_, l)| !self.content[l.text.clone()].trim().is_empty()) {
            // From a little under the line to the top of its tall letters.
            let r = piece.rect(l.from, l.to, (0.78 * piece.size, 0.22 * piece.size));
            match out.last_mut().filter(|(line, all)| *line == piece.line && r.x - all.x - all.width < all.height * 3.0) {
                Some((_, all)) => {
                    let (right, bottom) = ((all.x + all.width).max(r.x + r.width), (all.y + all.height).max(r.y + r.height));
                    (all.x, all.y) = (all.x.min(r.x), all.y.min(r.y));
                    (all.width, all.height) = (right - all.x, bottom - all.y);
                }
                None => out.push((piece.line, r)),
            }
        }
        out.into_iter().map(|(_, r)| r).collect()
    }

    pub(super) fn dotted_letters(&self, piece: &Piece) -> impl Iterator<Item = kurbo::Rect> {
        self.letters[piece.letters.clone()].iter()
            .filter(|l| matches!(&self.content[l.text.clone()], "i" | "j"))
            .map(|l| piece.run_frame(l.from, l.to))
    }

    /// How far along its piece a place is.
    pub(super) fn along(&self, p: &Piece, place: usize) -> f64 {
        let letter = self.letters[p.letters.clone()].iter().find(|l| l.text.end > place);
        letter.map_or(p.width, |l| {
            let text = &self.content[l.text.clone()];
            let before = text.char_indices().filter(|(i, _)| l.text.start + i < place).count();
            l.from + (l.to - l.from) * before as f64 / text.chars().count().max(1) as f64
        })
    }

    fn within(&self, range: &Range<usize>) -> impl Iterator<Item = (&Piece, &Letter)> {
        let (from, to) = (range.start, range.end);
        self.pieces.iter().filter(move |p| p.text.start < to && p.text.end > from)
            .flat_map(move |p| self.letters[p.letters.clone()].iter().filter(move |l| l.text.start < to && l.text.end > from).map(move |l| (p, l)))
    }

    /// The text of a range, its lines joined into paragraphs again (Readest's pdfText.ts).
    pub fn text_of(&self, range: &Range<usize>) -> String {
        if let Some(sorted) = &self.layout().sorted {
            return self.sorted_text(range, sorted);
        }
        let mut rows: Vec<(Row, &str)> = Vec::new();
        for line in self.pieces.chunk_by(|a, b| a.line == b.line) {
            rows.push((Row::of(line.iter(), self), ""));
            let (from, to) = (line[0].text.start.max(range.start), line[line.len() - 1].text.end.min(range.end));
            if from < to {
                rows.last_mut().unwrap().1 = &self.content[from..to];
            }
        }
        let pitch = pitch(&rows);
        let (mut out, mut between) = (String::new(), "");
        for i in 0..rows.len() {
            let text = rows[i].1;
            if !text.is_empty() {
                if !out.is_empty() {
                    out += between;
                }
                between = "";
                out += text;
            }
            // The break after the line counts if it is within, too.
            let end = rows[i].0.end;
            if range.start > end || range.end < end {
                continue;
            }
            between = match rows.get(i + 1).map_or(Break::Paragraph, |next| break_between(&rows[i].0, &next.0, &rows, pitch)) {
                Break::Paragraph => "\n",
                Break::Space => " ",
                Break::Join => "",
                Break::Whole => {
                    let kept = out.trim_end().trim_end_matches(HYPHENS).len();
                    if kept < out.trim_end().len() {
                        out.truncate(out.trim_end().len() - out.trim_end().chars().next_back().map_or(0, char::len_utf8));
                    }
                    ""
                }
            };
        }
        out.trim().to_owned()
    }

    /// The same of a page that is read in another order than its file's: its printed lines are the rows.
    fn sorted_text(&self, range: &Range<usize>, sorted: &[usize]) -> String {
        let layout = self.layout();
        let slices = layout.slices(range);
        let part = |run: usize| slices.iter().find(|s| s.run == run).map(|s| &self.content[s.text.clone()]);
        let rows: Vec<(Row, &str)> = sorted.iter().map(|&l| (Row::of(layout.lines[l].runs.iter().map(|&r| &self.pieces[layout.runs[r].piece]), self), "")).collect();
        let on = |k: usize| sorted.get(k).is_some_and(|&l| layout.lines[l].runs.iter().any(|&r| part(r).is_some()));
        let pitch = pitch(&rows);
        let mut out = String::new();
        for k in (0..sorted.len()).filter(|&k| on(k)) {
            let mut last: Option<kurbo::Rect> = None;
            for &r in &layout.lines[sorted[k]].runs {
                let Some(text) = part(r) else { continue };
                let frame = layout.runs[r].frame;
                let apart = last.is_some_and(|l| -super::layout::overlap_x(&frame, &l) > 0.15 * frame.height());
                if apart && !out.ends_with(char::is_whitespace) && !text.starts_with(char::is_whitespace) {
                    out.push(' ');
                }
                out += text;
                last = Some(frame);
            }
            if !on(k + 1) {
                continue;
            }
            match break_between(&rows[k].0, &rows[k + 1].0, &rows, pitch) {
                Break::Paragraph => {
                    out.truncate(out.trim_end().len());
                    out.push('\n');
                }
                Break::Space => out.push(' '),
                Break::Join => {}
                Break::Whole => out.truncate(out.trim_end().trim_end_matches(HYPHENS).len()),
            }
        }
        out.trim().to_owned()
    }

    /// Where a highlight's text is on the page. Programs space and hyphenate the same text
    /// differently, so only the letters are compared, as Readest does (its pageTextAnchor.ts).
    pub fn find(&self, text: &str) -> Option<Range<usize>> {
        let letters = |s: &str| {
            let mut out: Vec<(char, Range<usize>)> = Vec::new();
            for (i, c) in s.char_indices() {
                let skip = c.is_whitespace() || c.is_control() || "\u{ad}\u{2010}\u{2011}-*•‣⁃∙■○●◦".contains(c);
                if !skip {
                    out.extend(c.to_lowercase().map(|l| (l, i..i + c.len_utf8())));
                }
            }
            out
        };
        let (page, wanted) = (letters(&self.content), letters(&plain(text)));
        if wanted.is_empty() || wanted.len() > page.len() {
            return None;
        }
        let at = page.windows(wanted.len()).position(|w| w.iter().zip(&wanted).all(|(a, b)| a.0 == b.0))?;
        Some(page[at].1.start..page[at + wanted.len() - 1].1.end)
    }
}

/// pdf.js's normalizeUnicode: ligatures and other forms of letters are the letters themselves.
fn plain(text: &str) -> String {
    let form = |c: char| matches!(c, '\u{a0}' | '\u{b5}' | '\u{37e}' | '\u{eb3}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{2126}' | '\u{fb00}'..='\u{fb06}' | '\u{fb20}'..='\u{fdfb}' | '\u{fe70}'..='\u{fefc}');
    text.chars().fold(String::new(), |mut out, c| {
        if c == '\u{fb05}' { out += "ſt" } else if form(c) { out.extend(std::iter::once(c).nfkc()) } else { out.push(c) }
        out
    })
}

const HYPHENS: [char; 3] = ['-', '\u{ad}', '\u{2010}'];

/// A line of a page as pdfText.ts measures it.
#[derive(Default)]
struct Row {
    text: String,
    left: f32,
    right: f32,
    top: f32,
    em: f32,
    first: f32,
    /// Where its line break is in the page's text.
    end: usize,
}

impl Row {
    fn of<'a>(line: impl Iterator<Item = &'a Piece>, page: &Text) -> Self {
        let mut row = Row { left: f32::INFINITY, right: f32::NEG_INFINITY, ..Self::default() };
        let mut longest = 0;
        for piece in line {
            row.end = piece.text.end;
            let text = &page.content[piece.text.clone()];
            row.text += text;
            let letters = text.trim().chars().count();
            if letters == 0 {
                continue;
            }
            let r = piece.rect(0.0, piece.width, (0.8 * piece.size, 0.2 * piece.size));
            (row.left, row.right) = (row.left.min(r.x), row.right.max(r.x + r.width));
            if letters > longest {
                (longest, row.top, row.em) = (letters, r.y, r.height);
            }
            if row.first == 0.0 {
                row.first = r.width * text.split_whitespace().next().map_or(0, |w| w.chars().count()) as f32 / letters as f32;
            }
        }
        row
    }

    fn is_measured(&self) -> bool {
        self.em > 0.0 && self.right > self.left
    }
}

enum Break {
    Paragraph,
    Space,
    Join,
    /// A word cut at the end of the line is whole again.
    Whole,
}

/// How far apart lines usually are.
fn pitch(rows: &[(Row, &str)]) -> Option<f32> {
    let mut steps: Vec<f32> = rows.windows(2).filter(|w| w[0].0.is_measured() && w[1].0.is_measured())
        .map(|w| (w[1].0.top - w[0].0.top, w[0].0.em.max(w[1].0.em)))
        .filter(|(step, em)| *step > 0.5 * em).map(|s| s.0).collect();
    steps.sort_by(f32::total_cmp);
    steps.get(steps.len().checked_sub(1)? / 2).copied()
}

fn joined(a: &str, b: &str) -> Break {
    let unspaced = |c: char| matches!(c, '\u{3000}'..='\u{30ff}' | '\u{3130}'..='\u{318f}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}' | '\u{f900}'..='\u{faff}' | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}');
    let (end, start) = (a.trim_end(), b.trim_start());
    if end.ends_with('\u{ad}') {
        Break::Whole
    } else if end.ends_with(HYPHENS) {
        if start.starts_with(char::is_lowercase) { Break::Whole } else { Break::Join }
    } else if end != a || start != b || end.chars().next_back().is_some_and(unspaced) || start.chars().next().is_some_and(unspaced) {
        Break::Join
    } else {
        Break::Space
    }
}

fn break_between(a: &Row, b: &Row, rows: &[(Row, &str)], pitch: Option<f32>) -> Break {
    if !a.is_measured() || !b.is_measured() {
        return Break::Paragraph;
    }
    let (em, down) = (a.em.max(b.em), b.top - a.top);
    // Two pieces of one printed line.
    if down.abs() < 0.5 * em && b.left >= a.right - 0.5 * em {
        return joined(&a.text, &b.text);
    }
    let centred = (a.left - b.left).abs() > em && (a.left + a.right - b.left - b.right).abs() < 0.5 * em;
    if down > 1.3 * pitch.unwrap_or(1.2 * em) || (a.em - b.em).abs() > 0.2 * em || centred {
        return Break::Paragraph;
    }
    // The column's edges, by the lines like this one.
    let like: Vec<&Row> = rows.iter().map(|r| &r.0).filter(|l| l.is_measured() && (l.left - a.left).abs() <= 4.0 * em && (l.em - a.em).abs() <= 0.2 * em).collect();
    let mut rights: Vec<f32> = like.iter().map(|l| l.right).collect();
    rights.sort_by(f32::total_cmp);
    let right = rights.get(((0.85 * rights.len() as f32).ceil() as usize).wrapping_sub(1)).copied().unwrap_or(a.right);
    let mut bins: std::collections::BTreeMap<i32, Vec<f32>> = Default::default();
    like.iter().for_each(|l| bins.entry((l.left / em).round() as i32).or_default().push(l.left));
    let edge = bins.values().max_by_key(|b| b.len()).map_or(a.left, |b| b.iter().sum::<f32>() / b.len() as f32);
    let indent = b.left - edge;
    if indent > em && indent < 4.0 * em && a.left - edge < em || right - a.right > b.first + 0.3 * em {
        return Break::Paragraph;
    }
    joined(&a.text, &b.text)
}

/// Notes down letters where a page would have painted them, and cuts them into pieces as pdf.js does. Its units are the
/// page's own, which grow upward.
pub struct TextReader {
    pub text: Text,
    /// To points from the page's top left corner.
    page: Affine,
    view: kurbo::Rect,
    line: usize,
    /// Whether each of the last two characters was a space, and which was the earlier.
    last: ([bool; 2], usize),
    /// Where the letter before this one ended.
    end: Option<Affine>,
    /// The piece that letters are added to, or the last one if it isn't `open`.
    now: Now,
    open: bool,
    font: Font,
    /// By what a font's letters are known by.
    fonts: HashMap<u64, Font>,
    /// How far up and down the ink of those goes that hang from their line, by what they are known by.
    inks: HashMap<u64, Option<(f64, f64)>>,
    /// Only reflow asks for glyph names. A glyph ID is local to its font.
    variants: Option<HashMap<(u128, u32), Option<Variant>>>,
}

#[derive(Clone, Copy)]
enum Variant { SmallCap, Superior }

fn variant(name: &str) -> Option<Variant> {
    if name.ends_with(".sc") {
        Some(Variant::SmallCap)
    } else if name.ends_with(".superior") || name.ends_with(".sups") {
        Some(Variant::Superior)
    } else {
        None
    }
}

/// What a font is told from others by, and what stands in for its letters.
type Font = (u64, &'static StandIn, bool, ReflowFace);

fn symbol_font(name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    ["dingbat", "wingding", "webding", "symbol", "math", "cmsy", "cmex", "cmmi"]
        .iter().any(|kind| name.contains(kind))
}

#[derive(Default)]
struct Now {
    invisible: bool,
    script: Option<char>,
    text: usize,
    letters: usize,
    place: Affine,
    /// How wide an em is, and how high.
    em: f64,
    height: f64,
    width: f64,
    ink: Option<(f64, f64)>,
}

/// What a font is known by: the first thing its letters' names begin with.
#[derive(Default)]
struct First(Option<u64>);

impl Hasher for First {
    fn write(&mut self, bytes: &[u8]) {
        self.0.get_or_insert_with(|| bytes.iter().take(8).fold(0, |n, b| n << 8 | u64::from(*b)));
    }
    fn finish(&self) -> u64 {
        self.0.unwrap_or_default()
    }
}

impl TextReader {
    pub fn new(page: Affine, view: kurbo::Rect, reflow: bool) -> Self {
        Self { text: Text::default(), page, view, line: 0, last: ([true; 2], 0), end: None, now: Now::default(), open: false, font: (0, &SANS, true, ReflowFace::default()), fonts: HashMap::new(), inks: HashMap::new(), variants: reflow.then(HashMap::new) }
    }

    fn remember(&mut self, space: bool) -> bool {
        let (last, at) = &mut self.last;
        let next = 1 - *at;
        let was = !last[*at] && last[next];
        last[*at] = space;
        *at = next;
        was
    }

    fn forget(&mut self) {
        self.last = ([true; 2], 0);
    }

    fn push(&mut self, text: &str, from: f64, to: f64) {
        let start = self.text.content.len();
        self.text.content += text;
        self.text.letters.push(Letter { text: start..self.text.content.len(), from, to });
    }

    /// Ends the piece there is.
    pub fn flush(&mut self) {
        if !std::mem::take(&mut self.open) {
            return;
        }
        let (now, stand_in) = (&self.now, self.font.1);
        let text = now.text..self.text.content.len();
        let mut width = now.width.max(0.0);
        // One letter by itself isn't stretched.
        let mut chars = self.text.content[text.clone()].chars();
        if let (Some(only), None) = (chars.next(), chars.next()) {
            width = stand_in.of(only) * now.height;
            self.text.letters[now.letters].to = width;
        }
        let mut reflow = self.font.3;
        if !now.invisible && now.letters + 1 == self.text.letters.len() {
            reflow.script = now.script;
        }
        self.text.pieces.push(Piece { face: (!self.font.2).then_some(self.font.0), reflow, text, letters: now.letters..self.text.letters.len(), place: self.placed(now.place), size: now.height, width, stand_in, line: self.line, invisible: now.invisible, ink: now.ink });
    }

    /// From along and below the line that starts at `at` to the page, in points.
    fn placed(&self, at: Affine) -> Affine {
        let [a, b, _, _, x, y] = (self.page * at).as_coeffs();
        Affine::translate((x, y)) * Affine::rotate(b.atan2(a))
    }

    fn space(&mut self, at: Option<Affine>) {
        let Some(at) = at else { return };
        let (from, letters, width) = (self.text.content.len(), self.text.letters.len(), self.font.1.of(' ') * self.now.height);
        self.push(" ", 0.0, width);
        self.text.pieces.push(Piece { face: (!self.font.2).then_some(self.font.0), reflow: self.font.3, text: from..from + 1, letters: letters..letters + 1, place: self.placed(at), size: self.now.height, width, stand_in: self.font.1, line: self.line, invisible: self.now.invisible, ink: None });
    }

    fn end_line(&mut self) {
        self.forget();
        self.flush();
        self.text.content.push('\n');
        self.line += 1;
    }

    /// pdf.js's compareWithLastPosition: what is between the last letter and one at `at`, whose unit is an em. False
    /// for one that isn't on the page. `height` and all else is of the piece before.
    fn compare(&mut self, at: Affine, advance: f64, vertical: bool) -> bool {
        let [a, b, c, d, x, y] = at.as_coeffs();
        let view = self.view;
        let on = if vertical { x >= view.x0 && x <= view.x1 && y + advance >= view.y0 && y <= view.y1 } else { x + advance >= view.x0 && x <= view.x1 && y >= view.y0 && y <= view.y1 };
        if !on {
            return false;
        }
        let Some(end) = self.end else { return true };
        let [ea, eb, ec, ed, ex, ey] = end.as_coeffs();
        if (ex, ey) == (x, y) {
            return true;
        }
        let turned = |x: f64, y: f64, [a, b, c, d]: [f64; 4]| {
            let scale = a.hypot(b);
            ((a * x + b * y) / scale, (c * x + d * y) / scale)
        };
        let ((x, y), (ex, ey)) = if a != 0.0 && b == 0.0 && c == 0.0 {
            if a > 0.0 { ((x, y), (ex, ey)) } else { ((-x, -y), (-ex, -ey)) }
        } else if b != 0.0 && a == 0.0 && d == 0.0 {
            if b > 0.0 { ((y, x), (ey, ex)) } else { ((-y, -x), (-ey, -ex)) }
        } else {
            (turned(x, y, [a, b, c, d]), turned(ex, ey, [ea, eb, ec, ed]))
        };
        // How far on along the line, and how far off it.
        let (on, off) = if vertical { (ey - y, (x - ex).abs()) } else { (x - ex, (y - ey).abs()) };
        let (em, height) = (self.now.em, self.now.height);
        if on < -0.2 * em {
            if off > 0.5 * height {
                self.end_line();
            } else {
                self.forget();
                self.flush();
            }
            return true;
        }
        if off > height {
            self.end_line();
            return true;
        }
        if on <= 0.03 * em {
            self.forget();
        }
        let was = self.end;
        if on <= 0.102 * em {
            // A space that was written, but is hardly wide.
            if !self.last.0[self.last.1] && self.last.0[1 - self.last.1] {
                self.forget();
                self.flush();
                self.space(was);
            }
        } else if on <= 0.6 * em {
            self.forget();
            if self.open {
                self.push(" ", self.now.width, self.now.width + on);
            } else {
                self.space(was);
            }
        } else {
            self.flush();
            self.forget();
            self.space(was);
        }
        if off > 0.25 * height {
            self.flush();
        }
        true
    }

    /// A letter at `at`, whose unit is an em, that takes `advance` ems.
    fn letter(&mut self, text: &str, at: Affine, advance: f64, vertical: bool) {
        let [a, b, c, d, ..] = at.as_coeffs();
        let (em, height) = (a.hypot(b), c.hypot(d));
        if !(em > 0.0 && height > 0.0 && at.is_finite() && advance.is_finite()) {
            return;
        }
        // ponytail: pieces also end where a marked part or a form does in the file, which hayro doesn't tell.
        if self.open && (self.now.em - em).abs() > 0.001 * em {
            self.flush();
        }
        let mark = text.chars().any(unicode_normalization::char::is_combining_mark);
        if text.chars().next().is_some_and(char::is_whitespace) {
            self.remember(true);
            return;
        }
        if !mark && !self.compare(at, advance * em, vertical) {
            return;
        }
        if !self.open {
            // Down the page, a line starts at the top of its first letter.
            let place = if vertical { at * Affine::rotate(-std::f64::consts::FRAC_PI_2) } else { at };
            self.now = Now { invisible: false, script: None, text: self.text.content.len(), letters: self.text.letters.len(), place, em, height, width: 0.0, ink: None };
            self.open = true;
        }
        let end = at * Affine::translate(if vertical { (0.0, -advance) } else { (advance, 0.0) });
        // Along the piece's line.
        let [pa, pb, .., px, py] = self.now.place.as_coeffs();
        let along = |p: Point| ((p.x - px) * pa + (p.y - py) * pb) / pa.hypot(pb);
        let (from, to) = (along(at * Point::ORIGIN), along(end * Point::ORIGIN));
        if self.remember(false) {
            self.push(" ", self.now.width, from);
        }
        let to = if mark { from } else { to };
        self.push(text, from, to);
        self.now.width = self.now.width.max(to);
        if to > from {
            self.end = Some(end);
        }
    }
}

impl<'a> Device<'a> for TextReader {
    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        let vertical = matches!(run.writing_mode(), WritingMode::Vertical);
        // All of them are in one font.
        let font = match run.glyphs().first().map(|g| &**g) {
            Some(Glyph::Outline(g)) => {
                let mut program = First::default();
                g.identifier().hash(&mut program);
                *self.fonts.entry(program.finish()).or_insert_with(|| {
                    let data = g.font_data();
                    let mut id = std::hash::DefaultHasher::new();
                    // Two by one name are one font.
                    let name = data.as_ref().and_then(|d| d.postscript_name.clone()).unwrap_or_else(|| program.finish().to_string());
                    name.hash(&mut id);
                    let reflow = if self.variants.is_some() {
                        // Standalone Type 1 and CFF programs have no SFNT font_data.
                        ReflowFace::from_font(g.postscript_name(), &name, data.as_ref().and_then(|d| d.weight), data.as_ref().is_some_and(|d| d.is_italic))
                    } else { ReflowFace::default() };
                    (id.finish(), if data.as_ref().is_some_and(|d| d.is_monospace) { &MONO } else if data.is_some_and(|d| d.is_serif) { &SERIF } else { &SANS }, symbol_font(&name), reflow)
                })
            }
            _ => (0, &SANS, true, ReflowFace::default()),
        };
        if font.0 != self.font.0 {
            // A piece ends in the font it was in.
            self.flush();
            self.font = font;
        }
        for glyph in run.glyphs() {
            let text = match glyph.as_unicode() {
                Some(BfString::Char(c)) => c.to_string(),
                Some(BfString::String(s)) => s,
                None => String::new(),
            };
            // A PDF can paint a shape while mapping it to a space, control
            // or ordinary letter. Preserve its position for reflow.
            let at = props.transform * glyph.transform() * Affine::scale(1000.0);
            if font.2 || text.is_empty() || text.chars().any(char::is_control)
                || text.chars().all(char::is_whitespace) && matches!(&**glyph, Glyph::Outline(g) if !g.outline().is_empty()) {
                self.text.protected.push(self.page * at * Point::new(0.25, 0.35));
            }
            if text == "\u{ad}" && self.variants.is_some() && !vertical && !matches!(mode, DrawMode::Invisible)
                && let Glyph::Outline(g) = &**glyph
                && let Some(width) = g.advance_width()
                && !g.outline().is_empty()
            {
                let end = self.page * at * Point::new(f64::from(width) / 1000., 0.35);
                self.text.soft_breaks.push((self.text.content.len(), end));
            }
            let text: String = plain(&text).chars().filter(|c| !c.is_control() && !matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}')).collect();
            if text.is_empty() {
                continue;
            }
            let advance = match &**glyph {
                Glyph::Outline(g) => g.advance_width(),
                Glyph::Type3(g) => g.advance_width(),
            };
            // Glyphs are 1000 units to the em. One down the page is as high as that.
            let advance = if vertical { 1.0 } else { f64::from(advance.unwrap_or(500.0)) / 1000.0 };
            let pieces = (self.open, self.text.pieces.len());
            let before = self.text.content.len();
            self.letter(&text, at, advance, vertical);
            self.now.invisible |= matches!(mode, DrawMode::Invisible);
            if font.3.cmsy && !self.now.invisible && self.text.content.len() > before
                && matches!(text.as_bytes(), [b'A'..=b'Z'])
                && let Glyph::Outline(g) = &**glyph
            {
                self.now.script = font.3.script_capital(&text, g.char_code(), g.glyph_name().as_deref());
            }
            if let Some(variants) = &mut self.variants
                && !self.now.invisible && !font.2 && self.text.content.len() > before
                && matches!(text.as_bytes(), [b'A'..=b'Z' | b'0'..=b'9'])
                && let Glyph::Outline(g) = &**glyph
            {
                let form = variants.entry((g.identifier().font_key(), g.glyph_id().to_u32()))
                    .or_insert_with(|| g.glyph_name().as_deref().and_then(variant));
                let at = self.text.content.len() - 1;
                match (*form, text.as_bytes()[0]) {
                    (Some(Variant::SmallCap), b'A'..=b'Z') => self.text.small_caps.push(at),
                    (Some(Variant::Superior), b'0'..=b'9') => self.text.superior_digits.push(at),
                    _ => {}
                }
            }
            // The first of a piece, set straight.
            let [a, b, c, d, ..] = (self.page * at).as_coeffs();
            if self.open && (!pieces.0 || pieces.1 != self.text.pieces.len()) && b == 0.0 && c == 0.0 && a > 0.0 && d < 0.0 && let Glyph::Outline(g) = &**glyph {
                let mut id = std::hash::DefaultHasher::new();
                g.identifier().hash(&mut id);
                self.now.ink = *self.inks.entry(id.finish()).or_insert_with(|| {
                    let ink = kurbo::Shape::bounding_box(&g.outline());
                    (ink.y0 < -600.0).then_some((ink.y1 / 1000.0, -ink.y0 / 1000.0))
                });
            }
        }
    }
    fn draw_path(&mut self, _: &BezPath, _: DrawProps<'a>, _: &DrawMode) {}
    fn draw_image(&mut self, _: PdfImage<'a, '_>, _: ImageDrawProps<'a>) {}
    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn push_transparency_group(&mut self, _: f32, _: Option<SoftMask<'a>>, _: BlendMode, _: bool, _: bool) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}

#[cfg(test)]
mod reflow_faces {
    use super::ReflowFace;

    #[test]
    fn embedded_and_declared_styles() {
        let face = |name| ReflowFace::from_font(Some(name), "", None, false);
        assert!(face("ABCDEF+CMBX12").bold && face("CMTI10").italic);
        assert!(face("CMMI7").math && face("MSBM10").math && face("STIXMath-Regular").math);
        assert!(!face("STIX-Italic").math && !face("CMR10").math);
        let styled = ReflowFace::from_font(None, "Book", Some(700), true);
        assert!(styled.bold && styled.italic && !styled.math);
    }

    #[test]
    fn script_needs_matching_program_code_text_and_glyph() {
        let cmsy = ReflowFace::from_font(Some("ABCDEF+CMSY10"), "", None, false);
        assert_eq!(cmsy.script_capital("A", 65, Some("A")), Some('𝒜'));
        assert_eq!(cmsy.script_capital("B", 66, Some("B")), Some('ℬ'));
        assert_eq!(cmsy.script_capital("A", 66, Some("A")), None);
        assert_eq!(cmsy.script_capital("A", 65, Some("B")), None);
        assert_eq!(cmsy.script_capital("A", 65, None), None);
        let declared = ReflowFace::from_font(None, "CMSY10", None, false);
        assert_eq!(declared.script_capital("A", 65, Some("A")), None);
    }
}
