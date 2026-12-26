//! A passage as a picture to share: Readest's quote cards (its utils/quoteCard.ts, quoteCardLayouts.ts and quoteCardRenderer.ts).
//! What is where follows its numbers; the text is set by the page engine.

use crate::section::{self, Image, unseen};
use blitz_dom::{DocumentConfig, FontContext, StyleThreading};
use blitz_html::HtmlDocument;
use blitz_traits::shell::{ColorScheme, Viewport};
use image::{RgbaImage, imageops};

pub const LAYOUTS: [(&str, &str); 4] = [("classic", "Classic"), ("centered", "Centered"), ("cover", "Cover"), ("page", "Page")];
pub const SHAPES: [(&str, &str); 4] = [("fit", "Fit"), ("portrait", "4:5"), ("square", "1:1"), ("wide", "16:9")];
/// The paper, the letters, and what stands out; and what those three are called.
pub const COLORS: [(&str, [[u8; 3]; 3]); 3] = [
    ("Paper", [[0xfb, 0xf8, 0xf1], [0x1f, 0x1d, 0x1a], [0xa0, 0x70, 0x3c]]),
    ("Night", [[0x15, 0x13, 0x0f], [0xe9, 0xdf, 0xc8], [0xc9, 0xa4, 0x5c]]),
    ("Sepia", [[0xf1, 0xe6, 0xcd], [0x4a, 0x3b, 0x2a], [0x9a, 0x6b, 0x3a]]),
];
/// How high the code is, and the cover beside a book's name.
const CODE: f32 = 150.0;

/// What a card says.
#[derive(Clone, Default)]
pub struct Card {
    // ponytail: without what is bold or italic in it, which a selection doesn't tell.
    pub text: String,
    pub title: String,
    pub author: String,
    pub chapter: String,
    pub date: String,
    pub cover: Option<RgbaImage>,
    /// The code that leads to the passage: how many squares it has across, and which are dark.
    pub code: Option<(usize, Vec<bool>)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Looks {
    pub layout: String,
    pub shape: String,
    pub colors: [[u8; 3]; 3],
    /// As CSS has them.
    pub family: String,
    pub info: bool,
    pub code: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Side {
    Start,
    Middle,
    End,
}

/// Something with a place on the card.
struct Piece {
    at: [f32; 4],
    css: String,
    inside: String,
    side: Side,
}

struct Row {
    text: String,
    font: String,
    high: f32,
    accent: bool,
    alpha: f32,
}

/// The passage at a size.
struct Block {
    line: f32,
    height: f32,
    html: String,
    cut: bool,
}

struct Frame<'a> {
    card: &'a Card,
    looks: &'a Looks,
    fonts: &'a FontContext,
    wide: f32,
    high: f32,
    /// As high as it may grow with the passage.
    most: Option<f32>,
    s: f32,
    edge: f32,
    rtl: bool,
    pieces: Vec<Piece>,
    cover: Option<[f32; 5]>,
    code: Option<[f32; 3]>,
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Whether its first letter is of a script from right to left.
fn is_rtl(text: &str) -> bool {
    text.chars().find(|c| c.is_alphabetic()).is_some_and(|c| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}'))
}

/// What isn't only made of signs that nobody sees.
fn clean(text: &str) -> Option<String> {
    let text: String = text.chars().filter(|c| !matches!(c, '\u{200b}'..='\u{200d}' | '\u{2060}' | '\u{feff}')).collect();
    Some(text.trim().to_owned()).filter(|t| !t.is_empty())
}

impl Frame<'_> {
    fn font(&self, size: f32, weight: u32, italic: bool) -> String {
        format!("font-size: {}px; font-weight: {weight}; font-style: {};", size.round(), if italic { "italic" } else { "normal" })
    }

    fn info(&self, text: &str) -> Option<String> {
        clean(text).filter(|_| self.looks.info)
    }

    fn page(&self, inside: &str) -> String {
        let c = self.looks.colors.map(crate::style::hex);
        format!(
            "<html><head><style>html, body {{ margin: 0; padding: 0; background: {}; }} body {{ color: {}; font-family: {}; overflow-wrap: break-word; }} \
            div {{ box-sizing: border-box; }} p {{ margin: 0; }} p + p {{ margin-top: 0.6em; }} .piece {{ position: absolute; white-space: nowrap; }} .text {{ white-space: normal; }}</style></head>\
            <body dir=\"{}\">{inside}</body></html>",
            c[0], c[1], self.looks.family, if self.rtl { "rtl" } else { "ltr" }
        )
    }

    /// Lays something out in this width: how wide and high it is, and its lines, from its top left.
    fn measure(&self, inside: &str, width: f32) -> (f32, f32, Vec<[f32; 4]>) {
        let viewport = Viewport::new(width.ceil().max(1.0) as u32, 100, 1.0, ColorScheme::Light);
        let config = DocumentConfig { viewport: Some(viewport), font_ctx: Some(self.fonts.clone()), style_threading: StyleThreading::Sequential, ..unseen() };
        let mut doc = HtmlDocument::from_html(&self.page(&format!("<div style=\"width: {width}px\"><span id=\"it\" style=\"display: inline-block\">{inside}</span></div>")), config);
        doc.resolve(0.0);
        let Some(node) = doc.query_selector("#it").ok().flatten() else { return (0.0, 0.0, Vec::new()) };
        let Some(at) = doc.get_client_bounding_rect(node) else { return (0.0, 0.0, Vec::new()) };
        let lines = crate::dom::Dom(&doc).texts(node).into_iter().flat_map(|(n, text)| doc.text_rects(n, 0, text.len()))
            .map(|r| [r.x - at.x, r.y - at.y, r.width, r.height].map(|v| v as f32)).filter(|r| r[2] > 0.0).collect();
        (at.width as f32, at.height as f32, lines)
    }

    fn width(&self, text: &str, font: &str) -> f32 {
        self.measure(&format!("<span style=\"white-space: nowrap; {font}\">{}</span>", escape(text)), 20_000.0).0
    }

    /// A text that is cut to be no wider than this.
    fn fitted(&self, text: &str, font: &str, most: f32) -> String {
        if self.width(text, font) <= most {
            return text.to_owned();
        }
        let letters: Vec<char> = text.chars().collect();
        let cut = |n: usize| letters[..n].iter().collect::<String>().trim_end().to_owned() + "…";
        let (mut low, mut high) = (0, letters.len());
        while low < high {
            let middle = (low + high).div_ceil(2);
            if self.width(&cut(middle), font) <= most { low = middle } else { high = middle - 1 }
        }
        cut(low)
    }

    fn set(&self, text: &str, size: f32, line: f32) -> String {
        let paragraphs = text.split('\n').map(|p| p.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|p| !p.is_empty());
        let inside: String = paragraphs.map(|p| format!("<p>{}</p>", escape(&p))).collect();
        format!("<div style=\"{} line-height: {line}\">{inside}</div>", self.font(size, 400, false))
    }

    /// The passage as large as it fits beside so much else, or else cut.
    fn quote(&self, width: f32, chrome: f32, least: f32, most: f32, line: f32) -> Block {
        let at = |text: &str, size: f32| {
            let html = self.set(text, size, line);
            let height = self.measure(&html, width).1;
            Block { line: size * line, height, html, cut: false }
        };
        let (mut low, mut high, room) = ((least * self.s).round(), (most * self.s).round(), self.high - chrome);
        let (smallest, mut best) = (low, None);
        while low <= high {
            let middle = ((low + high) / 2.0).floor();
            let block = at(&self.card.text, middle);
            if block.height <= room {
                best = Some(block);
                low = middle + 1.0;
            } else {
                high = middle - 1.0;
            }
        }
        if let Some(best) = best {
            return best;
        }
        let block = at(&self.card.text, smallest);
        let limit = self.most.map_or(room, |m| room.max(m - chrome));
        if block.height <= limit {
            return block;
        }
        let letters: Vec<char> = self.card.text.chars().collect();
        let cut = |n: usize| letters[..n].iter().collect::<String>().trim_end().to_owned() + "…";
        let (mut low, mut high) = (0, letters.len());
        while low < high {
            let middle = (low + high).div_ceil(2);
            if at(&cut(middle), smallest).height <= limit { low = middle } else { high = middle - 1 }
        }
        Block { cut: true, ..at(&cut(low), smallest) }
    }

    fn put(&mut self, at: [f32; 4], side: Side, css: String, inside: String) {
        self.pieces.push(Piece { at, css, inside, side });
    }

    /// A line of text in a box of this place.
    fn line(&mut self, text: &str, at: [f32; 4], font: &str, side: Side, accent: bool, alpha: f32) {
        let color = crate::style::hex(self.looks.colors[if accent { 2 } else { 1 }]);
        self.put(at, side, format!("{font} line-height: {}px; color: {color}; opacity: {alpha};", at[3]), escape(text));
    }

    fn rule(&mut self, at: [f32; 4], accent: bool, alpha: f32, round: f32) {
        let color = crate::style::hex(self.looks.colors[if accent { 2 } else { 1 }]);
        self.put(at, Side::Start, format!("background: {color}; opacity: {alpha}; border-radius: {round}px;"), String::new());
    }

    fn passage(&mut self, block: &Block, x: f32, y: f32, width: f32, side: Side) {
        self.put([x, y, width, block.height], side, String::new(), format!("<div class=\"text\">{}</div>", block.html));
    }

    fn row(&self, text: String, size: f32, weight: u32, italic: bool, high: f32, accent: bool, alpha: f32) -> Row {
        Row { text, font: self.font(size * self.s, weight, italic), high: high * self.s, accent, alpha }
    }

    fn rows(&mut self, rows: &[Row], x: f32, top: f32, width: f32, side: Side) {
        let mut y = top;
        for row in rows {
            let text = self.fitted(&row.text, &row.font, width);
            self.line(&text, [x, y, width, row.high], &row.font, side, row.accent, row.alpha);
            y += row.high;
        }
    }

    fn signature(&self) -> (&'static str, String, f32, f32) {
        let font = self.font(24.0 * self.s, 400, false);
        let width = self.width("via Readest", &font);
        ("via Readest", font, width, 36.0 * self.s)
    }

    fn has_code(&self) -> bool {
        self.looks.code && self.card.code.is_some()
    }

    /// How wide and high the code is with what is written under it. Nothing without a code.
    fn mark(&self) -> (f32, f32) {
        if !self.has_code() {
            return (0.0, 0.0);
        }
        let (_, _, width, high) = self.signature();
        ((CODE * self.s).max(width), CODE * self.s + 12.0 * self.s + high)
    }

    fn put_mark(&mut self, x: f32, top: f32, side: Side) {
        let (width, _) = self.mark();
        if width == 0.0 {
            return;
        }
        let (text, font, _, high) = self.signature();
        let middle = match side { Side::Start => x + width / 2.0, Side::Middle => x, Side::End => x - width / 2.0 };
        let code = CODE * self.s;
        self.code = Some([middle - code / 2.0, top, code]);
        self.line(text, [middle - width / 2.0, top + code + 12.0 * self.s, width, high], &font, Side::Middle, true, 1.0);
    }

    fn aspect(&self) -> Option<f32> {
        let cover = self.card.cover.as_ref().filter(|c| self.looks.info && c.width() > 0 && c.height() > 0)?;
        Some((cover.width() as f32 / cover.height() as f32).clamp(0.5, 1.0))
    }

    fn classic(&mut self) -> (f32, bool) {
        let (s, p, w) = (self.s, self.edge, self.wide);
        let wide = w - 2.0 * p;
        let sign = 110.0 * s;
        let top = p + sign + 10.0 * s;
        let mut rows = Vec::new();
        rows.extend(self.info(&self.card.title).map(|t| self.row(t, 34.0, 600, false, 48.0, false, 1.0)));
        rows.extend(self.info(&self.card.author).map(|t| self.row(t, 28.0, 400, false, 40.0, false, 0.8)));
        let more: Vec<String> = [self.info(&self.card.chapter), self.info(&self.card.date)].into_iter().flatten().collect();
        if !more.is_empty() {
            rows.push(self.row(more.join(" · "), 24.0, 400, false, 36.0, true, 1.0));
        }
        let cover = self.aspect().map(|a| [150.0 * s * a, 150.0 * s]);
        let code = if self.has_code() { CODE * s } else { 0.0 };
        let has = !rows.is_empty() || cover.is_some();
        let written: f32 = rows.iter().map(|r| r.high).sum();
        let foot = cover.map_or(0.0, |c| c[1]).max(written).max(code);
        let gap = 64.0 * s;
        let below = if has { 48.0 * s + 2.0 * s + gap + foot + gap } else if code > 0.0 { 48.0 * s + foot + p } else { p };
        let chrome = top + below;
        let block = self.quote(wide, chrome, 28.0, 64.0, 1.55);
        let high = if self.most.is_some() { chrome + block.height } else { self.high };
        self.line("“", [p - 6.0 * s, p, wide, sign], &self.font(160.0 * s, 700, false), Side::Start, true, 1.0);
        self.passage(&block, p, top, wide, Side::Start);
        let foot_top = high - if has { gap } else { p } - foot;
        let middle = foot_top + foot / 2.0;
        if has {
            self.rule([p, foot_top - gap - 2.0 * s, wide, 2.0 * s], false, 0.15, 0.0);
        }
        if let Some([width, tall]) = cover {
            self.cover = Some([p, middle - tall / 2.0, width, tall, 6.0 * s]);
        }
        if code > 0.0 {
            self.code = Some([w - p - code, middle - code / 2.0, code]);
        }
        let end = w - p - if code > 0.0 { code + 32.0 * s } else { 0.0 };
        let aside = cover.map_or(0.0, |c| c[0] + 28.0 * s);
        let (room, rows_top) = (end - p - aside, middle - written / 2.0);
        let (text, font, width, tall) = self.signature();
        if let Some(last) = rows.last_mut().filter(|_| code > 0.0) {
            last.text = self.fitted(&last.text, &last.font, room - width - 24.0 * s);
        }
        self.rows(&rows, p + aside, rows_top, room, Side::Start);
        if code > 0.0 {
            let y = rows.last().map_or(middle, |last| rows_top + written - last.high / 2.0);
            self.line(text, [end - width - 4.0, y - tall / 2.0, width + 4.0, tall], &font, Side::End, true, 1.0);
        }
        (high, block.cut)
    }

    fn centered(&mut self) -> (f32, bool) {
        let (s, p, w) = (self.s, self.edge, self.wide);
        let wide = w - 2.0 * p;
        let mut rows = Vec::new();
        rows.extend(self.info(&self.card.author).map(|t| self.row(format!("— {t}"), 30.0, 500, false, 46.0, false, 1.0)));
        rows.extend(self.info(&self.card.title).map(|t| self.row(t, 28.0, 400, true, 42.0, false, 0.8)));
        rows.extend(self.info(&self.card.date).map(|t| self.row(t, 24.0, 400, false, 36.0, true, 1.0)));
        let written: f32 = rows.iter().map(|r| r.high).sum();
        let said = if rows.is_empty() { 0.0 } else { 96.0 * s + written };
        let mark = self.mark().1;
        let chrome = p + said + if mark > 0.0 { 56.0 * s + mark } else { 0.0 } + p;
        let block = self.quote(wide, chrome, 30.0, 68.0, 1.5);
        let high = if self.most.is_some() { chrome + block.height } else { self.high };
        let top = p + (high - chrome - block.height) / 2.0;
        self.passage(&block, p, top, wide, Side::Middle);
        if !rows.is_empty() {
            let y = top + block.height + 56.0 * s;
            self.rule([w / 2.0 - 30.0 * s, y, 60.0 * s, 4.0 * s], true, 1.0, 0.0);
            self.rows(&rows, p, y + 40.0 * s, wide, Side::Middle);
        }
        self.put_mark(w / 2.0, high - p - mark, Side::Middle);
        (high, block.cut)
    }

    fn with_cover(&mut self) -> (f32, bool) {
        let Some(aspect) = self.aspect() else { return self.classic() };
        let (s, p, w) = (self.s, self.edge, self.wide);
        let mut rows = Vec::new();
        rows.extend(self.info(&self.card.title).map(|t| self.row(t, 34.0, 600, false, 48.0, false, 1.0)));
        rows.extend(self.info(&self.card.author).map(|t| self.row(t, 28.0, 400, false, 40.0, false, 0.8)));
        let written: f32 = rows.iter().map(|r| r.high).sum();
        let mark = self.mark().1;
        let below = if mark > 0.0 { 48.0 * s + mark } else { 0.0 };
        if self.looks.shape == "wide" {
            let tall = self.high - 2.0 * p;
            let x = p + tall * aspect + 64.0 * s;
            let wide = w - p - x;
            let chrome = p + if rows.is_empty() { 0.0 } else { 40.0 * s + written } + below + p;
            let block = self.quote(wide, chrome, 24.0, 52.0, 1.55);
            let top = p + (self.high - chrome - block.height) / 2.0;
            self.cover = Some([p, p, tall * aspect, tall, 8.0 * s]);
            self.passage(&block, x, top, wide, Side::Start);
            self.rows(&rows, x, top + block.height + 40.0 * s, wide, Side::Start);
            self.put_mark(x, self.high - p - mark, Side::Start);
            return (self.high, block.cut);
        }
        let wide = w - 2.0 * p;
        let tall = if self.looks.shape == "square" { 300.0 } else { 420.0 } * s;
        let head = tall + 32.0 * s + written + 40.0 * s + 3.0 * s + 40.0 * s;
        let chrome = p + head + below + p;
        let block = self.quote(wide, chrome, 26.0, 52.0, 1.55);
        let high = if self.most.is_some() { chrome + block.height } else { self.high };
        self.cover = Some([(w - tall * aspect) / 2.0, p, tall * aspect, tall, 8.0 * s]);
        self.rows(&rows, p, p + tall + 32.0 * s, wide, Side::Middle);
        self.rule([w / 2.0 - 30.0 * s, p + tall + 32.0 * s + written + 40.0 * s, 60.0 * s, 3.0 * s], true, 1.0, 0.0);
        self.passage(&block, p, p + head, wide, Side::Start);
        self.put_mark(w / 2.0, high - p - mark, Side::Middle);
        (high, block.cut)
    }

    fn page_of_a_book(&mut self) -> (f32, bool) {
        let (s, p, w) = (self.s, self.edge, self.wide);
        let wide = w - 2.0 * p;
        let (chapter, title) = (self.info(&self.card.chapter), self.info(&self.card.title));
        let head = if chapter.is_some() || title.is_some() { 90.0 * s } else { 0.0 };
        let mark = self.mark();
        let foot: Vec<String> = [self.info(&self.card.author).map(|a| format!("— {a}")), self.info(&self.card.date)].into_iter().flatten().collect();
        let foot_high = mark.1.max(if foot.is_empty() { 0.0 } else { 36.0 * s });
        let chrome = p + head + if foot_high > 0.0 { 48.0 * s + foot_high } else { 0.0 } + p;
        let block = self.quote(wide, chrome, 26.0, 52.0, 1.75);
        let high = if self.most.is_some() { chrome + block.height } else { self.high };
        let top = p + head;
        if head > 0.0 {
            let half = wide / 2.0 - 12.0 * s;
            for (text, italic, x, side) in [(chapter, false, p, Side::Start), (title, true, w - p - half, Side::End)] {
                if let Some(text) = text {
                    let font = self.font(24.0 * s, 400, italic);
                    let text = self.fitted(&text, &font, half);
                    self.line(&text, [x, p - 4.0 * s, half, 36.0 * s], &font, side, false, 0.55);
                }
            }
            self.rule([p, p + 40.0 * s, wide, 2.0 * s], false, 0.15, 0.0);
        }
        // Behind each line as a highlighter leaves it.
        for [x, y, width, tall] in self.measure(&block.html, wide).2 {
            let middle = top + y + tall / 2.0;
            let x = if self.rtl { wide - x - width } else { x };
            self.rule([p + x - 8.0 * s, middle - block.line * 0.36, width.min(wide) + 16.0 * s, block.line * 0.72], true, 0.2, 4.0 * s);
        }
        self.passage(&block, p, top, wide, Side::Start);
        let foot_top = high - p - foot_high;
        if !foot.is_empty() {
            let font = self.font(24.0 * s, 400, false);
            let room = wide - if mark.0 > 0.0 { mark.0 + 24.0 * s } else { 0.0 };
            let text = self.fitted(&foot.join(" · "), &font, room);
            self.line(&text, [p, foot_top + foot_high / 2.0 - 18.0 * s, room, 36.0 * s], &font, Side::Start, false, 0.7);
        }
        self.put_mark(w - p, foot_top, Side::End);
        (high, block.cut)
    }

    /// Where something is on a card that goes from right to left.
    fn seen(&self, x: f32, width: f32) -> f32 {
        if self.rtl { self.wide - x - width } else { x }
    }
}

/// Mixes a color over a pixel.
fn mix(pixel: &mut [u8], color: [u8; 3], part: f32) {
    for (p, c) in pixel.iter_mut().zip(color) {
        *p = (f32::from(*p) + (f32::from(c) - f32::from(*p)) * part).round() as u8;
    }
}

/// Draws a card, and says whether the passage had to be cut for it.
pub fn draw(card: &Card, looks: &Looks, fonts: &FontContext) -> (Image, bool) {
    let (wide, high, most) = match looks.shape.as_str() {
        "portrait" => (1080.0, 1350.0, None),
        "square" => (1080.0, 1080.0, None),
        "wide" => (1600.0, 900.0, None),
        _ => (1080.0, 1350.0, Some(6480.0)),
    };
    let s = f32::min(wide, high) / 1080.0;
    let mut f = Frame { card, looks, fonts, wide, high, most, s, edge: (96.0 * s).round(), rtl: is_rtl(&card.text), pieces: Vec::new(), cover: None, code: None };
    let (height, cut) = match looks.layout.as_str() {
        "centered" => f.centered(),
        "cover" => f.with_cover(),
        "page" => f.page_of_a_book(),
        _ => f.classic(),
    };
    if let Some([x, y, size]) = f.code {
        f.rule([x, y, size, size], false, 0.06, size * 0.06);
    }
    let inside: String = f.pieces.iter().map(|p| {
        let [x, y, w, h] = p.at;
        let align = match (p.side, f.rtl) { (Side::Middle, _) => "center", (Side::Start, false) | (Side::End, true) => "left", _ => "right" };
        format!("<div class=\"piece\" style=\"left: {}px; top: {y}px; width: {w}px; height: {h}px; text-align: {align}; {}\">{}</div>", f.seen(x, w), p.css, p.inside)
    }).collect();
    let height = height.round();
    let mut image = section::drawn_with(&f.page(&inside), wide, height, 1.0, fonts.clone());
    let across = image.width as usize;
    if let (Some([x, y, w, h, round]), Some(cover)) = (f.cover, &card.cover) {
        // As large as it fills its place, and what is over cut off on both sides.
        let (left, top, w, h) = (f.seen(x, w).round() as usize, y.round() as usize, w.round() as u32, h.round() as u32);
        let by = (w as f32 / cover.width() as f32).max(h as f32 / cover.height() as f32);
        let (cw, ch) = ((w as f32 / by).round().max(1.0) as u32, (h as f32 / by).round().max(1.0) as u32);
        let part = imageops::crop_imm(cover, (cover.width() - cw.min(cover.width())) / 2, (cover.height() - ch.min(cover.height())) / 2, cw, ch).to_image();
        let small = imageops::resize(&part, w, h, imageops::FilterType::CatmullRom);
        for (px, py, color) in small.enumerate_pixels() {
            // How far it is out of the round corner.
            let out = |v: u32, of: u32| (round - (v as f32 + 0.5)).max(v as f32 + 0.5 - (of as f32 - round)).max(0.0);
            let there = (round + 0.5 - out(px, w).hypot(out(py, h))).clamp(0.0, 1.0);
            let at = ((top + py as usize) * across + left + px as usize) * 4;
            if let Some(pixel) = image.pixels.get_mut(at..at + 3) {
                mix(pixel, [color[0], color[1], color[2]], there * f32::from(color[3]) / 255.0);
            }
        }
    }
    if let (Some([x, y, size]), Some((count, dark))) = (f.code, &card.code) {
        // With four light squares around it, and whole pixels, or it would be harder to read.
        let (x, step) = (f.seen(x, size), size / (*count as f32 + 8.0));
        let edge = |from: f32, i: usize| (from + (i as f32 + 4.0) * step).round() as usize;
        for (i, _) in dark.iter().enumerate().filter(|d| *d.1) {
            let (column, row) = (i % count, i / count);
            for py in edge(y, row)..edge(y, row + 1) {
                for px in edge(x, column)..edge(x, column + 1) {
                    if let Some(pixel) = image.pixels.get_mut((py * across + px) * 4..(py * across + px) * 4 + 3) {
                        pixel.copy_from_slice(&looks.colors[1]);
                    }
                }
            }
        }
    }
    (image, cut)
}

/// A card as a file.
pub fn png(image: &Image) -> Option<Vec<u8>> {
    let mut out = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(&mut out, &image.pixels, image.width, image.height, image::ExtendedColorType::Rgba8, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_are_as_large_as_readests() {
        let fonts = crate::fonts::of(&crate::library::Settings::default());
        let long = "It was the best of times, it was the worst of times. ".repeat(12);
        let card = Card {
            text: "Curiouser and curiouser!".into(), title: "Alice’s Adventures in Wonderland, with a title that is far too long for a line of a card".into(), author: "Lewis Carroll".into(),
            chapter: "The Pool of Tears".into(), date: "Dec 26, 2026".into(), cover: Some(RgbaImage::from_pixel(60, 90, image::Rgba([200, 30, 30, 255]))),
            code: Some((25, (0..625).map(|i| i % 2 == 0).collect())),
        };
        let mut looks = Looks { layout: "classic".into(), shape: "fit".into(), colors: COLORS[0].1, family: "serif".into(), info: true, code: true };
        for (layout, _) in LAYOUTS {
            for (shape, _) in SHAPES {
                (looks.layout, looks.shape) = (layout.into(), shape.into());
                let (image, cut) = draw(&card, &looks, &fonts);
                let size = (image.width, image.height);
                assert!(!cut && match shape { "fit" => size.0 == 1080 && size.1 < 1350, "portrait" => size == (1080, 1350), "square" => size == (1080, 1080), _ => size == (1600, 900) }, "{layout} {shape} {size:?}");
                let has = |color: [u8; 3]| image.pixels.as_chunks::<4>().0.iter().any(|p| p[..3] == color);
                assert!(has(looks.colors[1]) && (layout == "page" || layout == "centered" || has([200, 30, 30])), "{layout} {shape}");
            }
        }
        // A long one makes the card that fits it higher, and is cut only on the others.
        let mut card = Card { text: long.repeat(3), ..card };
        (looks.layout, looks.shape) = ("classic".into(), "fit".into());
        let (image, cut) = draw(&card, &looks, &fonts);
        assert!(!cut && image.height > 1350);
        // However narrow this system's letters are.
        (looks.shape, card.text) = ("wide".into(), long.repeat(12));
        assert!(draw(&card, &looks, &fonts).1);
        assert!(is_rtl("«שלום» a") && !is_rtl("12 a שלום") && png(&image).is_some());
    }
}
