//! One paragraph at a time, or one word: what Readest's paragraph mode (utils/paragraph.ts) and its speed reading
//! (services/rsvp) take from a chapter.

use super::*;
use crate::{dom::Dom, sheet, speech::text::At as In};
use blitz_dom::NodeId;
use unicode_segmentation::UnicodeSegmentation;

/// What is asked of a paragraph that is seen alone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Alone {
    /// The one at the page's start, in so wide a window; with letters so many times the book's.
    Here { width: f32, size: f32 },
    By(isize),
}

/// Where words begin to be flashed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum From {
    Page,
    Chapter,
    /// Where one left off, if that is in this chapter; else at its start.
    Saved,
    Selection,
    /// The next chapter that has any.
    Next,
    Section(usize),
}

/// What is asked about words that are flashed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Flashes {
    Start(From),
    /// Letter by letter, where words have no spaces between them.
    Letters(bool),
    /// It is at that word.
    At(usize),
    /// That word is seen; and then none is, for a rest.
    Seen(usize),
    Rests,
    /// These words are marked on their page, which is gone to; or none are.
    Mark(Option<(usize, usize)>),
    /// Over: the page goes there, the sentence is marked, and next time one can go on from it.
    End(usize),
}

/// A word to flash.
#[derive(Clone, Debug, PartialEq)]
pub struct Flash {
    pub text: String,
    /// The last of its paragraph.
    pub ends: bool,
}

#[derive(Default)]
pub(super) struct State {
    /// The chapter, which paragraph of it, and how it is to look.
    paragraph: Option<(usize, usize, f32, f32)>,
    /// The chapter whose words are flashed, and where they are.
    words: Option<(usize, Vec<In>)>,
    /// And where each ends.
    ends: Vec<In>,
    letters: bool,
    /// How many words or letters each counts for, and in which unit and language.
    counts: (Vec<u32>, &'static str, String),
    /// Where one is, for the voice to begin; and whether one went elsewhere than it since.
    pub here: Option<(usize, In)>,
    pub away: bool,
}

impl State {
    pub fn flashes(&self) -> bool {
        self.words.is_some()
    }

    /// How far through its chapter a word is.
    pub fn part(&self, word: usize) -> Option<(usize, f64)> {
        let (section, all) = self.words.as_ref()?;
        Some((*section, word as f64 / all.len().max(1) as f64))
    }

    pub fn counted(&self, of: Range<usize>) -> (&'static str, u64, String) {
        let (all, unit, lang) = &self.counts;
        (unit, all.get(of).into_iter().flatten().map(|&n| n as u64).sum(), lang.clone())
    }
}

/// Where what a book's config calls so was left, and at which word.
const SAVED: &str = "rsvpPosition";

impl crate::library::Library {
    /// Whether a book has a place where flashing its words was left off.
    pub fn has_flashed(&self, hash: &str) -> bool {
        self.of_config(hash, SAVED).is_some_and(|v| v["cfi"].is_string())
    }
}

const BLOCKS: &[&str] = &[
    "article", "aside", "blockquote", "caption", "details", "div", "dl", "dt", "dd", "figure", "footer", "figcaption", "h1", "h2", "h3", "h4", "h5", "h6", "header", "hgroup", "li",
    "main", "nav", "ol", "p", "pre", "section", "tr",
];
const MEDIA: &[&str] = &["img", "svg", "video", "audio", "canvas", "math", "hr"];

fn says(text: &str) -> bool {
    text.chars().any(|c| !(c.is_whitespace() || matches!(c, '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2060}' | '\u{feff}')))
}

/// The paragraphs of a chapter: elements with text of their own, or a picture.
pub(super) fn paragraphs(dom: Dom) -> Vec<NodeId> {
    let is_block = |n: NodeId| BLOCKS.contains(&dom.tag(n));
    let own_text = |n: NodeId| dom.nodes(n).iter().any(|&c| dom.tag(c).is_empty() && says(&dom.text(c)));
    let block_within = |n: NodeId| dom.children(n).any(is_block);
    let root = dom.0.root_element().id;
    let Some(body) = dom.children(root).find(|&n| dom.tag(n) == "body") else { return Vec::new() };
    let all: Vec<NodeId> = dom.inside(body).into_iter().filter(|&n| is_block(n) && (!block_within(n) || own_text(n))).collect();
    let filled = |&n: &NodeId| says(&dom.text(n)) || dom.inside(n).into_iter().any(|m| MEDIA.contains(&dom.tag(m)));
    let all: Vec<NodeId> = all.into_iter().filter(filled).collect();
    if all.is_empty() && filled(&body) { vec![body] } else { all }
}

/// A paragraph by itself. What is a paragraph of its own in it is left out.
fn html_of(dom: Dom, n: NodeId) -> String {
    let node = |n: NodeId| dom.0.get_node(n).map(|n| n.outer_html()).unwrap_or_default();
    if !dom.children(n).any(|c| BLOCKS.contains(&dom.tag(c))) {
        return if dom.tag(n) == "body" { dom.nodes(n).iter().map(|&c| node(c)).collect() } else { node(n) };
    }
    let own: String = dom.nodes(n).iter().filter(|&&c| !BLOCKS.contains(&dom.tag(c))).map(|&c| node(c)).collect();
    format!("<div>{own}</div>")
}

/// The words of a text as they are flashed: by spaces, a long dash ending one; letter by letter's words where there are none.
fn words(text: &str, letters: bool) -> Vec<Range<usize>> {
    let unspaced = |c: char| matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{ac00}'..='\u{d7af}');
    let mut out: Vec<Range<usize>> = Vec::new();
    let base = text.as_ptr() as usize;
    for token in text.split_whitespace() {
        let from = token.as_ptr() as usize - base;
        if token.chars().any(unspaced) {
            // What is no word goes with the one before.
            let start = out.len();
            let parts: Vec<(usize, &str)> = if letters { token.grapheme_indices(true).collect() } else { token.split_word_bound_indices().collect() };
            for (i, part) in parts {
                let range = from + i..from + i + part.len();
                let first = out.len() == start;
                match out.last_mut() {
                    Some(last) if !first && last.end == range.start && !part.chars().any(char::is_alphanumeric) => last.end = range.end,
                    _ => out.push(range),
                }
            }
            continue;
        }
        let mut at = 0;
        for (i, dash) in token.match_indices(['–', '—']) {
            let end = i + dash.len();
            // A dash by itself goes with what is before it.
            match out.last_mut().filter(|l| at > 0 && i == at && l.end == from + at) {
                Some(last) => last.end = from + end,
                None => out.push(from + at..from + end),
            }
            at = end;
        }
        if at < token.len() {
            out.push(from + at..from + token.len());
        }
    }
    out
}

impl<P: Clone> Reader<'_, P> {
    pub(super) fn alone(&mut self, ask: Alone) -> Result<()> {
        if matches!(self.doc, Doc::Pdf { .. }) {
            return Ok(());
        }
        self.alone.away |= matches!(ask, Alone::By(_));
        let (section, i, width, size) = match (ask, self.alone.paragraph) {
            (Alone::Here { width, size }, now) => {
                // Only the look changes, if one is seen already.
                let (section, i) = match now {
                    Some((section, i, ..)) => (section, i),
                    None => {
                        let (section, place) = self.first_text()?;
                        let of = self.section(section)?;
                        let (dom, order) = (of.dom(), of.reading_order());
                        let first = place.and_then(|p| order.get(&p.node)).copied().unwrap_or(0);
                        let all = paragraphs(dom);
                        // The one the page starts in.
                        let begins = |n: &NodeId| dom.texts(*n).first().and_then(|t| order.get(&t.0)).copied();
                        (section, all.iter().rposition(|n| begins(n).is_some_and(|b| b <= first)).unwrap_or(0))
                    }
                };
                (section, i, width, size)
            }
            (Alone::By(_), None) => return Ok(()),
            (Alone::By(by), Some((mut section, i, width, size))) => {
                let count = paragraphs(self.section(section)?.dom()).len();
                let to = i as isize + by;
                let mut to = if (0..count as isize).contains(&to) { Some(to as usize) } else { None };
                while to.is_none() {
                    // On in the next chapter that has any.
                    let Some(next) = section.checked_add_signed(by.signum()).filter(|&s| s < self.sections_of_book()) else {
                        return Ok(());
                    };
                    section = next;
                    let count = paragraphs(self.section(section)?.dom()).len();
                    to = (count > 0).then(|| if by > 0 { 0 } else { count - 1 });
                }
                (section, to.unwrap_or(0), width, size)
            }
        };
        self.see(section, i, width, size, ask != (Alone::Here { width, size }))
    }

    /// Shows a paragraph, and lets the page behind go along, which is where one is when this ends.
    fn see(&mut self, section: usize, i: usize, width: f32, size: f32, goes: bool) -> Result<()> {
        self.alone.paragraph = Some((section, i, width, size));
        let (html, place, count) = {
            let of = self.section(section)?;
            let dom = of.dom();
            let all = paragraphs(dom);
            let Some(&n) = all.get(i) else {
                self.alone.paragraph = None;
                return Err("There are no paragraphs here".into());
            };
            let place = dom.texts(n).into_iter().find(|t| says(t.1)).map(|t| Place { node: t.0, offset: t.1.len() - t.1.trim_start().len() });
            (html_of(dom, n), place, all.len())
        };
        let Doc::Epub(book) = &self.doc else { return Ok(()) };
        let (book, s) = (book.clone(), &self.style.settings);
        let letters = s.default_font_size * size;
        let space = |name: &str, v: f32| if v == 0.0 { String::new() } else { format!("{name}:{v}px;") };
        let css = format!(
            "html,body{{margin:0;background:transparent}} body{{font:{} {letters}px/{} {};color:{};{}{}overflow-wrap:break-word}}
            #frame{{box-sizing:border-box;max-width:66ch;margin:0 auto;padding:clamp(16px,{}px,28px) clamp(16px,{}px,32px)}}
            #frame>*{{margin:0}} #frame :is(h1,h2,h3,h4,h5,h6),#frame:is(h1,h2,h3,h4,h5,h6){{line-height:1.2}} h1{{font-size:2em}} h2{{font-size:1.5em}} h3{{font-size:1.17em}}
            img,svg{{max-width:100%;height:auto}} a{{color:{};text-decoration:none}} pre{{white-space:pre-wrap}}",
            s.font_weight, s.line_height, style::family(s), style::hex(self.style.ink), space("letter-spacing", s.letter_spacing), space("word-spacing", s.word_spacing),
            self.style.height * 0.03, width * 0.04, style::hex(self.style.link),
        );
        let path = book.spine[section].path.clone();
        let files: sheet::Files = Arc::new(move |path| book.read(path).ok());
        let it = sheet::sheet_of(&path, &format!("<style>{css}</style><div id=\"frame\">{html}</div>"), width, self.style.scale, self.style.dark, self.fonts(), files);
        let parts = it.parts.into_iter().map(self.picture).collect();
        (self.tell)(Tell::Alone { parts, height: it.height, at: i, of: count });
        self.alone.here = place.map(|p| (section, In::Epub(p)));
        if goes {
            self.go_to_place(section, place)?;
            self.moved()?;
        }
        Ok(())
    }

    pub(super) fn flash(&mut self, ask: Flashes) -> Result<()> {
        match ask {
            Flashes::Start(from) => self.flash_from(from),
            Flashes::Letters(on) => {
                self.alone.letters = on;
                let Some((section, place)) = self.alone.here else { return Ok(()) };
                self.words_of(section, Some(place))
            }
            Flashes::Seen(word) => self.flash_seen(word),
            Flashes::Rests => {
                self.flash_rests();
                Ok(())
            }
            Flashes::Mark(words) => self.mark_words(words),
            Flashes::At(word) => {
                self.alone.here = self.word(word);
                self.alone.away = true;
                Ok(())
            }
            Flashes::End(word) => self.left_off(word),
        }
    }

    fn word(&self, word: usize) -> Option<(usize, In)> {
        let (section, places) = self.alone.words.as_ref()?;
        Some((*section, *places.get(word)?))
    }

    fn flash_from(&mut self, from: From) -> Result<()> {
        let here = match &self.doc {
            Doc::Pdf { .. } => (self.at.0, None),
            Doc::Epub(_) => self.first_text()?,
        };
        let (section, place) = match from {
            From::Page => (here.0, here.1.map(In::Epub)),
            From::Chapter => (here.0, None),
            From::Section(section) => (section, None),
            From::Next => (self.alone.words.as_ref().map_or(here.0, |w| w.0) + 1, None),
            From::Saved => {
                let cfi = self.open.config().rest.get(SAVED).and_then(|v| v["cfi"].as_str().map(str::to_owned));
                let there = cfi.filter(|c| self.doc.section_of(c) == Some(here.0));
                let place = match (&self.doc, there) {
                    (Doc::Epub(_), Some(cfi)) => self.section(here.0)?.find(&cfi).map(|p| In::Epub(p.0)),
                    _ => None,
                };
                (here.0, place)
            }
            From::Selection => match self.selected.take() {
                Some(Part::Epub(section, a, b)) => (section, Some(In::Epub(self.section(section)?.in_order(a, b).0))),
                Some(Part::Sections(parts)) => (parts[0].0, Some(In::Epub(parts[0].1))),
                Some(Part::Pdf(page, range)) => (page, Some(In::Pdf(range.start))),
                Some(Part::Pages(parts)) => (parts[0].0, Some(In::Pdf(parts[0].1.start))),
                _ => (here.0, here.1.map(In::Epub)),
            },
        };
        self.ended = None;
        self.selected = None;
        self.words_of(section, place)?;
        // The page behind is of the same chapter.
        if self.word(0).is_some_and(|w| w.0 != here.0) {
            let section = self.word(0).map_or(0, |w| w.0);
            self.go_to_place(section, None)?;
            self.moved()?;
        } else {
            self.show()?;
        }
        Ok(())
    }

    /// Tells the words of a chapter, or of the next one that has any, and which begins at a place or after it.
    fn words_of(&mut self, from: usize, place: Option<In>) -> Result<()> {
        let (lines, after) = self.lines_from(from)?;
        if lines.is_empty() {
            (self.tell)(Tell::Flashes { words: Vec::new(), at: 0 });
            return Ok(());
        }
        let section = after - 1;
        let (mut all, mut places, mut stops) = (Vec::new(), Vec::new(), Vec::new());
        // By the first of them: a chapter is hardly ever in two languages that are counted apart.
        let (unit, _, lang) = crate::stats::count(&lines[0].text, &lines[0].lang);
        let mut counts = Vec::new();
        for (k, line) in lines.iter().enumerate() {
            let ends = lines.get(k + 1).is_none_or(|n| n.block != line.block);
            let found = words(&line.text, self.alone.letters);
            for (w, range) in found.iter().enumerate() {
                let Some((place, stop)) = line.places(range.clone()) else { continue };
                stops.push(stop);
                all.push(Flash { text: line.text[range.clone()].to_owned(), ends: ends && w + 1 == found.len() });
                places.push(place);
                counts.push(crate::stats::count(&line.text[range.clone()], &line.lang).1 as u32);
            }
        }
        let at = match place.filter(|_| section == from) {
            Some(place) => {
                let key = self.keys(section, place)?;
                // One that begins before the page does is on the page before.
                places.iter().position(|p| key(p) >= key(&place)).unwrap_or(0)
            }
            None => 0,
        };
        self.alone.here = places.get(at).map(|p| (section, *p));
        self.alone.words = Some((section, places));
        self.alone.ends = stops;
        self.alone.counts = (counts, unit, lang);
        self.flash_rests();
        (self.tell)(Tell::Flashes { words: all, at });
        Ok(())
    }

    /// What places of a chapter are to be sorted by.
    fn keys(&mut self, section: usize, of: In) -> Result<impl Fn(&In) -> (usize, usize) + use<P>> {
        let order = match of {
            In::Epub(_) => self.section(section)?.reading_order(),
            In::Pdf(_) => HashMap::new(),
        };
        Ok(move |at: &In| match at {
            In::Epub(p) => (order.get(&p.node).copied().unwrap_or(0), p.offset),
            In::Pdf(at) => (0, *at),
        })
    }

    fn mark_words(&mut self, words: Option<(usize, usize)>) -> Result<()> {
        let of = words.and_then(|(from, to)| {
            let (section, begins) = self.alone.words.as_ref()?;
            Some((*section, *begins.get(from)?, *self.alone.ends.get(to)?))
        });
        let part = match of {
            Some((section, In::Epub(a), In::Epub(b))) => Part::Epub(section, a, b),
            Some((section, In::Pdf(a), In::Pdf(b))) => Part::Pdf(section, a..b),
            _ => {
                self.spoken = None;
                self.say(Tell::Spoken(Vec::new(), Vec::new()));
                return Ok(());
            }
        };
        self.spoken = Some(part.clone());
        let mut rects = self.rects(&part)?;
        if rects.is_empty() {
            match &part {
                Part::Epub(section, a, _) => self.go_to_place(*section, Some(*a))?,
                Part::Pdf(section, _) => self.go_to_place(*section, None)?,
                _ => {}
            }
            self.moved()?;
            rects = self.rects(&part)?;
        }
        self.say(Tell::Spoken(rects, Vec::new()));
        Ok(())
    }

    fn left_off(&mut self, word: usize) -> Result<()> {
        if self.spoken.take().is_some() {
            self.say(Tell::Spoken(Vec::new(), Vec::new()));
        }
        let there = self.word(word);
        self.alone = Default::default();
        let Some((section, place)) = there else { return Ok(()) };
        let lines = self.lines_of(section)?;
        let line = self.line_at(&lines, section, place)?;
        let sentence = lines.get(line).and_then(|l| l.whole());
        let cfi = match place {
            In::Epub(place) => {
                self.go_to_place(section, Some(place))?;
                self.section(section)?.cfi_of(place)
            }
            In::Pdf(_) => {
                self.go_to_place(section, None)?;
                Some(page_cfi(section))
            }
        };
        self.ended = match sentence {
            Some((In::Epub(a), In::Epub(b))) => Some(Part::Epub(section, a, b)),
            Some((In::Pdf(a), In::Pdf(b))) => Some(Part::Pdf(section, a..b)),
            _ => None,
        };
        if let Some(cfi) = cfi {
            self.open.config().rest.insert(SAVED.into(), serde_json::json!({ "cfi": cfi, "wordText": "" }));
        }
        self.moved()
    }

    /// What is seen alone goes along with the voice: `through` tells how much of its sentence was said.
    pub(super) fn alone_hears(&mut self, section: usize, place: In, through: Option<(&crate::speech::text::Line, f32)>) -> Result<()> {
        if self.alone.away {
            return Ok(());
        }
        if let Some((of, i, width, size)) = self.alone.paragraph {
            let In::Epub(at) = place else { return Ok(()) };
            let order = self.section(section)?.reading_order();
            let dom = self.section(section)?.dom();
            let first = order.get(&at.node).copied().unwrap_or(0);
            let begins = |n: &NodeId| dom.texts(*n).first().and_then(|t| order.get(&t.0)).copied();
            let to = paragraphs(dom).iter().rposition(|n| begins(n).is_some_and(|b| b <= first)).unwrap_or(0);
            if (of, i) != (section, to) {
                self.see(section, to, width, size, true)?;
            }
            return Ok(());
        }
        let Some((of, _)) = &self.alone.words else { return Ok(()) };
        if *of != section {
            self.words_of(section, None)?;
        }
        // A voice that doesn't tell its words is taken to be as far in them as in its sentence.
        let place = through.and_then(|(line, part)| {
            let mut to = (line.text.len() as f32 * part.clamp(0.0, 1.0)) as usize;
            while !line.text.is_char_boundary(to) {
                to -= 1;
            }
            line.places(to..to + 1).map(|p| p.0)
        }).unwrap_or(place);
        let key = self.keys(section, place)?;
        let Some((_, places)) = &self.alone.words else { return Ok(()) };
        let Some(word) = places.iter().rposition(|p| key(p) <= key(&place)) else { return Ok(()) };
        let here = Some((section, places[word]));
        if std::mem::replace(&mut self.alone.here, here) != here {
            (self.tell)(Tell::Flashed(word));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use blitz_dom::DocumentConfig;
    use blitz_html::HtmlDocument;

    #[test]
    fn a_text_has_words_to_flash() {
        let of = |t: &str| words(t, false).into_iter().map(|r| t[r].to_owned()).collect::<Vec<_>>();
        assert_eq!(of("Well—she  said, “No.”"), ["Well—", "she", "said,", "“No.”"]);
        assert_eq!(of("1914–18 — then"), ["1914–", "18", "—", "then"]);
        assert_eq!(of("東京に行く。 OK").last().unwrap(), "OK");
        assert!(of("東京に行く。").last().unwrap().ends_with('。'));
        assert_eq!(of("   "), Vec::<String>::new());
        assert_eq!(words("東京に行く。", true).len(), 5);
    }

    #[test]
    fn a_chapter_has_paragraphs() {
        let html = "<html><head><title>x</title></head><body><div><h1>One</h1><p>A <b>b</b> c.</p><div>Loose <i>text</i><p>In it</p></div><p>&nbsp;</p><figure><img src='a.png'/></figure></div></body></html>";
        let doc = HtmlDocument::from_html(html, DocumentConfig::default());
        let dom = Dom(&doc);
        let all: Vec<String> = paragraphs(dom).into_iter().map(|n| html_of(dom, n)).collect();
        assert_eq!(all.len(), 5, "{all:?}");
        assert!(all[0].contains("<h1>One</h1>") && all[1].contains("<b>b</b>") && all[2].contains("Loose") && !all[2].contains("In it") && all[3].contains("In it") && all[4].contains("img"), "{all:?}");
    }
}
