//! How book pages look, by Readest's rules: where its columns go (foliate-js's paginator.js), the
//! sheet it adds after a book's own, and what it changes in those (utils/style.ts in Readest).

use crate::library::Settings;
use regex::{Captures, Regex};
use std::sync::LazyLock;

/// The namespace of `epub:type`.
pub const OPS: &str = "http://www.idpf.org/2007/ops";

/// The room for pages, the theme's colors, and what the reader set.
#[derive(Clone, Debug, PartialEq)]
pub struct PageStyle {
    /// The page area in CSS px, and device pixels per CSS px.
    pub width: f32,
    pub height: f32,
    pub scale: f32,
    pub paper: [u8; 3],
    pub ink: [u8; 3],
    pub link: [u8; 3],
    pub dark: bool,
    pub settings: Settings,
}

/// Where the columns are. Each has a tile of the page, as high as the page, with its text in it.
/// Scrolled there is one, a strip as high as the chapter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    pub scrolled: bool,
    /// A note's, over the page.
    pub note: bool,
    pub columns: usize,
    /// Where the first tile starts, and how wide each is.
    pub left: f32,
    pub tile: f32,
    pub text_left: f32,
    pub text_width: f32,
    pub text_top: f32,
    pub text_height: f32,
    /// Room beside the lines above and below the text, on the left and the right.
    pub beside: (f32, f32),
}

impl Geometry {
    pub fn new(style: &PageStyle) -> Self {
        let s = &style.settings;
        // Without the line above or below the page, that margin is small.
        let top = if s.show_header { s.margin_top_px.max(16.0) } else { s.compact_margin_top_px };
        let bottom = if s.show_footer { s.margin_bottom_px } else { s.compact_margin_bottom_px };
        let (left, right) = (s.compact_margin_left_px, s.compact_margin_right_px);
        let width = style.width.floor();
        let gap = (s.gap_percent / 100.0).clamp(0.0, 0.9);
        if s.scrolled {
            let all = (width - left - right).min(s.max_inline_size * s.max_column_count as f32 - gap * width).max(50.0) + left + right;
            let gap = gap / (1.0 - gap) * all;
            let room = (all - left / 2.0 - right / 2.0 - gap).max(50.0);
            let text_width = room.min(s.max_inline_size.max(100.0));
            let text_left = (width - all) / 2.0 + left / 2.0 + gap / 2.0 + (room - text_width) / 2.0;
            let text_height = (style.height - Self::band(s) - s.margin_top_px.max(0.0) - s.margin_bottom_px).max(50.0);
            let beside = ((width - all) / 2.0 + left / 2.0 + gap / 2.0, (width - all) / 2.0 + right / 2.0 + gap / 2.0);
            return Self { scrolled: true, note: false, columns: 1, left: 0.0, tile: width, text_left, text_width, text_top: 0.0, text_height, beside };
        }
        let wide = (width / s.max_inline_size.max(100.0)).ceil().max(1.0) as usize;
        // On a computer there are two only once each gets two thirds of the most: a window goes through every width.
        let one = !crate::phone() && width > s.max_inline_size && width < s.max_inline_size * 4.0 / 3.0;
        let most_columns = if one { 1 } else { s.max_column_count.max(1) };
        let columns = wide.min(most_columns);
        let n = columns as f32;
        let own_gap = Some(s.column_gap_px).filter(|g| *g > 0.0 && columns > 1);
        let quarter = |margin: f32| margin / 4.0 + gap * width / 4.0;
        // Room beside the columns, at least as much as a gap between two takes on each side. With a
        // gap of its own, the text's outer edges stay where they are (foliate-js's getColumnGapHostTracks).
        let outer = |margin: f32| own_gap.map_or((n - 1.0) * quarter(margin), |own| (2.0 * quarter(margin) - own / 2.0).max(0.0));
        let more = own_gap.map_or(0.0, |own| own - quarter(left) - quarter(right));
        let most = s.max_inline_size * if one { 1.0 } else { s.max_column_count as f32 } - gap * width + more;
        let middle = (width - left - right - outer(left) - outer(right)).min(most).max(50.0);
        let all = left + middle + right;
        let spare = ((width - all - outer(left) - outer(right)) / 2.0).max(0.0);
        let gap = gap / (1.0 - gap) * all;
        let side = |margin: f32| own_gap.map_or(if columns > 1 { margin / 4.0 + gap / 4.0 } else { margin / 2.0 + gap / 2.0 }, |own| own / 2.0);
        // On whole device pixels, or the letters of two tiles would be drawn differently.
        let snap = |v: f32| (v * style.scale).round() / style.scale;
        let tile = snap(all / n);
        let first = snap(outer(left) + spare);
        let text_width = (tile - side(left) - side(right)).max(50.0);
        // Text no higher than the reader wants is in the middle, as far as the margins let it.
        let room = (style.height - top - bottom).max(50.0);
        let text_height = room.min(s.max_block_size.max(100.0));
        let text_top = snap(((style.height - text_height) / 2.0).clamp(top, top + room - text_height));
        Self {
            scrolled: false,
            note: false,
            columns,
            left: first,
            tile,
            text_left: side(left),
            text_width,
            text_top,
            text_height,
            beside: (first + side(left), style.width - first - tile * (n - 1.0) - side(left) - text_width),
        }
    }
}

impl Settings {
    /// Whether the line below the page says anything.
    pub fn footer_says(&self) -> bool {
        self.show_remaining_time || self.show_remaining_pages || self.show_progress_info || self.show_current_time || self.show_current_battery_status
    }

    /// Fit Page in a strip that goes down: each page of a PDF is seen whole, by itself.
    pub fn whole_pages(&self) -> bool {
        self.scrolled && self.scrolled_zoom_mode == "fit-page" && self.scrolled_direction != "horizontal" && !self.webtoon_mode
    }

    /// Whether that line has room of its own, and isn't over the text of a strip.
    pub fn footer_band(&self) -> bool {
        self.show_footer && (self.show_sticky_progress_bar || (!self.scrolled || self.solid_scrolled_footer) && self.footer_says())
    }
}

impl Geometry {
    /// A strip for a note, all of it text.
    pub fn note(width: f32, height: f32) -> Self {
        Self { scrolled: true, note: true, columns: 1, left: 0.0, tile: width, text_left: 0.0, text_width: width, text_top: 0.0, text_height: height, beside: (0.0, 0.0) }
    }

    /// How high the line above a strip is, which the strip goes under.
    pub fn band(s: &Settings) -> f32 {
        if s.show_header { s.margin_top_px.max(16.0) } else { 0.0 }
    }

    /// How high the line below a strip is, which the strip ends above: 0 when it is over the strip.
    pub fn band_below(s: &Settings) -> f32 {
        if s.footer_band() { s.margin_bottom_px } else { 0.0 }
    }
}

pub(crate) fn hex(c: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", c[0], c[1], c[2])
}

/// The fonts for text, as the reader chose.
pub fn family(s: &Settings) -> String {
    family_of(s, s.default_font == "Serif")
}

pub fn family_of(s: &Settings, serif: bool) -> String {
    let [with, without, _] = families(s);
    if serif { with.1 } else { without.1 }
}

/// The font a generic name stands for, and what to use for letters it lacks.
fn families(s: &Settings) -> [(&'static str, String); 3] {
    let quoted = |name: &str| format!("\"{}\"", name.replace(['"', '\\', '\n'], ""));
    let list = |first: &str, rest: &[&str], generic: &str| {
        let names = [first].into_iter().chain(rest.iter().copied().filter(|r| *r != first));
        names.map(quoted).chain([generic.to_owned()]).collect::<Vec<_>>().join(", ")
    };
    // Readest's lists: the reader's font, then the one for Chinese, Japanese and Korean, then its others.
    let cjk = s.default_c_j_k_font.as_str();
    [
        ("serif", list(&s.serif_font, &[cjk, "Bitter", "Literata", "Merriweather", "Roboto Slab", "Vollkorn", "PT Serif", "Source Han Serif CN", "Noto Serif", "Georgia", "Times New Roman"], "serif")),
        ("sans-serif", list(&s.sans_serif_font, &[cjk, "Roboto", "Noto Sans", "Open Sans", "PT Sans", "Helvetica", "Noto Sans SC", "Noto Sans TC", "Segoe UI"], "sans-serif")),
        ("monospace", list(&s.monospace_font, &["Fira Code", "Consolas", "Courier New", "Lucida Console", "PT Mono", "Cascadia Mono", "DejaVu Sans Mono"], "monospace")),
    ]
}

/// Rules a browser has and the page engine hasn't, for a book to change as it likes.
const BROWSER: &str = "
    ol[type='a' s], li[type='a' s] { list-style-type: lower-alpha; } ol[type='A' s], li[type='A' s] { list-style-type: upper-alpha; }
    ol[type='i' s], li[type='i' s] { list-style-type: lower-roman; } ol[type='I' s], li[type='I' s] { list-style-type: upper-roman; }
    ol[type='1'], li[type='1'] { list-style-type: decimal; } ul[type='none' i], li[type='none' i] { list-style-type: none; }
    ul[type='disc' i], li[type='disc' i] { list-style-type: disc; } ul[type='circle' i], li[type='circle' i] { list-style-type: circle; }
    ul[type='square' i], li[type='square' i] { list-style-type: square; }
    mark { background-color: yellow; color: black; }
    q::before { content: '\u{201c}'; } q::after { content: '\u{201d}'; } q q::before { content: '\u{2018}'; } q q::after { content: '\u{2019}'; }
    ";

/// The rules nothing in a book may change: what makes it pages.
pub fn frame(g: &Geometry) -> String {
    let (width, height, gap) = (g.text_width, g.text_height, g.tile - g.text_width);
    let (left, top) = (g.text_left, g.text_top);
    if g.scrolled {
        let around = if g.note { "1em" } else { "0" };
        return BROWSER.to_owned() + &format!(
            "html {{ margin: 0 !important; border: 0 !important; box-sizing: content-box !important;
                width: {width}px !important; min-width: 0 !important; max-width: none !important;
                height: auto !important; min-height: 0 !important; max-height: none !important;
                padding: 0 0 0 {left}px !important; position: static !important; }}
            body {{ width: auto !important; min-width: 0 !important; max-width: none !important; height: auto !important;
                max-height: none !important; margin: 0 !important; padding: {around} !important; position: static !important; }}"
        );
    }
    BROWSER.to_owned() + &format!(
        "html {{ margin: 0 !important; border: 0 !important; box-sizing: content-box !important;
            width: {width}px !important; min-width: 0 !important; max-width: none !important;
            height: {height}px !important; min-height: 0 !important; max-height: none !important;
            padding: {top}px 0 0 {left}px !important; overflow: hidden !important; position: static !important;
            column-width: {width}px !important; column-gap: {gap}px !important; column-fill: auto !important; }}
        body {{ width: auto !important; min-width: 0 !important; max-width: none !important; height: auto !important;
            max-height: none !important; margin: 0 !important; padding: 0 !important; position: static !important; }}"
    )
}

/// How much larger letters are than the reader's size for them: that is the same on all their devices.
fn letters() -> f32 {
    if crate::phone() { 1.25 } else { 1.0 }
}

/// Readest's sheet, which comes after the book's own.
pub fn sheet(style: &PageStyle, g: &Geometry) -> String {
    let s = &style.settings;
    let (ink, link) = (hex(style.ink), hex(style.link));
    let (size, least, weight) = (s.default_font_size * letters(), s.minimum_font_size, s.font_weight);
    let families = families(s);
    let default = if s.default_font == "Serif" { "serif" } else { "sans-serif" };
    let (width, height) = (g.text_width, g.text_height);
    let mut css = format!(
        "@namespace epub \"{OPS}\";
        html {{ --serif: {serif}; --sans-serif: {sans}; --monospace: {mono}; --font-weight: {weight}; }}
        html, body {{ font-size: {size}px !important; font-weight: {weight}; color: {ink}; }}
        :where(html) {{ font-family: var(--{default}); overflow-wrap: break-word; }}
        :where(pre, code, kbd) {{ font-family: var(--monospace); }}
        font[size=\"1\"] {{ font-size: {least}px; }} font[size=\"2\"] {{ font-size: {two}px; }}
        font[size=\"3\"] {{ font-size: {size}px; }} font[size=\"4\"] {{ font-size: {four}px; }}
        font[size=\"5\"] {{ font-size: {five}px; }} font[size=\"6\"] {{ font-size: {six}px; }}
        font[size=\"7\"] {{ font-size: {seven}px; }}
        svg:where(:not([width])), img:where(:not([width])) {{ width: auto; }}
        svg:where(:not([height])), img:where(:not([height])) {{ height: auto; }}
        figure > div:has(img) {{ height: auto !important; }}
        div:has(> img, > svg) {{ max-width: 100% !important; }}
        img, svg {{ max-width: 100%; max-height: {height}px; object-fit: contain; }}
        td:has(img), td :has(img) {{ max-height: {cell}px; }}
        table {{ max-width: {width}px; }}
        table:has(> colgroup) {{ table-layout: fixed; }}
        td, th {{ overflow-wrap: break-word; }}
        pre, code {{ white-space: pre-wrap !important; }}
        p {{ display: block; }}
        sup img, img[class*=\"gaiji\"] {{ height: 1em; }}
        a:any-link {{ text-decoration: none; }}
        #pg-header * {{ color: inherit !important; }}
        .calibre {{ color: unset; background-color: unset; }}
        .chapterHeader, .chapterHeader * {{ border-color: unset; background-color: {paper} !important; }}
        aside:is([epub|type~=\"endnote\"], [epub|type~=\"footnote\"], [epub|type~=\"note\"], [epub|type~=\"rearnote\"],
            [epub\\:type~=\"endnote\"], [epub\\:type~=\"footnote\"], [epub\\:type~=\"note\"], [epub\\:type~=\"rearnote\"]),
        .duokan-footnote-content, .duokan-footnote-item {{ display: {hidden}; }}
        .duokan-footnote img:not([class]) {{ width: 0.8em; height: 0.8em; }}
        [data-blank] {{ display: none !important; }}
        img[data-in-line] {{ height: 1em; }} img[data-in-line=\"baseline\"] {{ vertical-align: baseline; }}
        p[data-picture-first] {{ text-indent: initial !important; }}
        :has(> [data-alone]), :has([data-alone]) {{ margin-block-start: 0 !important; }}
        ",
        hidden = if g.note { "block" } else { "none" },
        serif = families[0].1,
        sans = families[1].1,
        mono = families[2].1,
        two = least * 1.5,
        four = size * 1.2,
        five = size * 1.5,
        six = size * 2.0,
        seven = size * 3.0,
        paper = hex(style.paper),
        cell = height * 0.8,
    );
    if s.override_font {
        css += &format!(
            "html body {{ font-family: var(--{default}) !important; }}
            html body :is(pre, code, kbd) {{ font-family: var(--monospace) !important; }}
            body *:not(pre, code, kbd, .code):not(pre *, code *, kbd *, .code *) {{ font-family: revert !important; }}
            p, li, div, pre, dd {{ font-size: max(1rem, {least}px) !important; }}
            "
        );
    }
    if !s.use_book_layout {
        css += &paragraphs(s);
    }
    if style.dark {
        css += "a:any-link { color: lightblue; }
            blockquote { background-color: transparent; }
            ";
    }
    if s.override_color {
        css += &format!(
            "section, aside, blockquote, article, nav, header, footer, main, figure, div, p, font, h1, h2, h3, h4,
            h5, h6, li, span, pre, table, colgroup, col, thead, tbody, tfoot, tr, th, td, caption {{
                background-color: transparent !important; color: {ink} !important; border-color: {ink} !important; }}
            table, th, td {{ background-image: none !important; }}
            a:any-link {{ color: {link} !important; }}
            a:any-link * {{ color: inherit !important; }}
            "
        );
    }
    css += &crate::bilingual::sheet(s);
    css += &crate::marked::sheet(style, &link);
    css += &s.user_stylesheet;
    if g.note {
        css += "\n.duokan-footnote-content, .duokan-footnote-item { display: block !important; }
            a:any-link { text-decoration: none; padding: unset; margin: unset; }
            ol { margin: 0; padding: 0; }
            p, li, blockquote, dd { margin: unset !important; text-indent: unset !important; }
            div { margin: unset !important; padding: unset !important; }
            dt { font-weight: bold; line-height: 1.6; }";
    }
    css
}

/// What a `div` may have in it and still be a paragraph: Readest's `INLINE_FORMATTING_TAGS`. A picture isn't one of them.
const INLINE: &str = "a, b, em, i, strong, u, span, font, sup, sub, small, mark";

/// The Paragraph part of the Layout settings.
fn paragraphs(s: &Settings) -> String {
    let must = if s.override_layout { "!important" } else { "" };
    let align = if s.full_justification { "justify" } else { "start" };
    let hyphens = if s.hyphenation { "auto" } else { "manual" };
    let (margin, line, words, letters, indent) = (s.paragraph_margin, s.line_height, s.word_spacing, s.letter_spacing, s.text_indent);
    // Lists and headings keep the book's spacing.
    let mut css = format!(
        "html {{ orphans: 2; widows: 2; }}
        html, body {{ text-align: {align}; }}
        [align=\"left\"] {{ text-align: left; }} [align=\"right\"] {{ text-align: right; }}
        [align=\"center\"] {{ text-align: center; }} [align=\"justify\"] {{ text-align: justify; }}
        body {{ line-height: unset; }}
        :is(hgroup, header) p {{ text-align: unset; hyphens: unset; }}
        p, blockquote, dd, div:not(:has(*:not({INLINE}))) {{
            line-height: {line} {must}; word-spacing: {words}px {must}; letter-spacing: {letters}px {must}; text-indent: {indent}em {must}; hyphens: {hyphens} {must}; }}
        li {{ line-height: {line} {must}; hyphens: {hyphens} {must}; }}
        blockquote[align=\"center\"], div[align=\"center\"], p[align=\"center\"], dd[align=\"center\"], li p, ol p, ul p, td p {{
            text-indent: initial !important; }}
        [data-aligned=\"center\"] {{ text-indent: initial !important; }}
        p {{ margin: {margin}em 0 {must}; }} p > font:only-child {{ display: flow-root; }}
        :lang(zh), :lang(ja), :lang(ko) {{ widows: 1; orphans: 1; }}
        div.left *, p.left * {{ text-align: left; }} div.right *, p.right * {{ text-align: right; }}
        div.center *, p.center * {{ text-align: center; }} div.justify *, p.justify * {{ text-align: justify; }}
        .nonindent, .noindent {{ text-indent: unset !important; }}
        "
    );
    if s.override_layout {
        css += &format!(
            "[data-aligned=\"center\"] {{ text-align: center !important; }} [data-aligned=\"right\"] {{ text-align: right !important; }}
            [data-aligned=\"{from}\"] {{ text-align: {to} !important; }}
            blockquote:not(:has(*:not({INLINE}))) {{ margin: {margin}em 0 !important; }}
            div {{ margin-top: {margin}em !important; margin-bottom: {margin}em !important; }}
            ul, ol {{ padding-inline-start: min(1.5em, 40px); }} li {{ margin-inline-end: unset !important; }}
            ",
            from = if s.full_justification { "left" } else { "justify" },
            to = if s.full_justification { "justify" } else { "initial" },
        );
    }
    css
}

macro_rules! pattern {
    ($name:ident, $text:expr) => {
        static $name: LazyLock<Regex> = LazyLock::new(|| Regex::new($text).expect("a pattern"));
    };
}
pattern!(RULE, r"([^{}]+)(\{[^{}]*\})");
pattern!(FONT_SIZE, r"(?i)(^|[;{\s])font-size\s*:\s*(xxx-large|xx-large|x-large|xx-small|x-small|large|medium|small|\d*\.?\d+(?:px|pt)\b)");
pattern!(FONT_FAMILY, r"(?i)(^|[;{\s])(font-family\s*:\s*)([^;{}]*)");
pattern!(NORMAL_WEIGHT, r"(?i)(^|[;{\s])font-weight\s*:\s*normal");
pattern!(COLOR, r"(?i)(^|[;{\s])color\s*:\s*(#[0-9a-f]{3,8}\b|rgba?\([^)]*\)|[a-z]+)");
pattern!(BACKGROUND, r"(?i)(^|[;{\s])background(-color)?\s*:\s*(#[0-9a-f]{3,8}\b|rgba?\([^)]*\)|[a-z]+)");
pattern!(WIDTH, r"(?i)(^|[;{\s])width\s*:\s*(\d+(?:\.\d+)?)px");
pattern!(BREAK, r"(?i)(^|[;{\s])(?:-webkit-|-epub-)?(?:page-|column-)?break-(before|after|inside)\s*:\s*([a-z-]+)");
pattern!(MEDIA, r"(?i)@media[^{]*");
pattern!(FEATURE, r"(?i)\(\s*(?:(min|max)-(width|height)\s*:\s*(\d*\.?\d+)(?:px)?|orientation\s*:\s*(landscape|portrait))\s*\)");
pattern!(OF_WINDOW, r"(?i)([\s:,(*/+-])(\d*\.?\d+)(vw|vh)\b");
pattern!(STYLE_ELEMENT, r"(?is)(<style\b[^>]*>)(.*?)(</style\s*>)");
pattern!(STYLE_ATTRIBUTE, r#"(?i)(\sstyle\s*=\s*)("[^"]*"|'[^']*')"#);

/// A CSS color, if it is written as one: none with any transparency.
fn color(text: &str) -> Option<[u8; 3]> {
    let text = text.trim().to_lowercase();
    let named = [
        ("black", [0; 3]), ("white", [255; 3]), ("navy", [0, 0, 128]), ("darkblue", [0, 0, 139]), ("maroon", [128, 0, 0]),
        ("darkred", [139, 0, 0]), ("green", [0, 128, 0]), ("darkgreen", [0, 100, 0]), ("blue", [0, 0, 255]), ("purple", [128, 0, 128]),
        ("indigo", [75, 0, 130]), ("brown", [165, 42, 42]), ("dimgray", [105; 3]), ("dimgrey", [105; 3]), ("darkslategray", [47, 79, 79]),
        ("ivory", [255, 255, 240]), ("snow", [255, 250, 250]), ("whitesmoke", [245; 3]), ("ghostwhite", [248, 248, 255]),
        ("beige", [245, 245, 220]), ("linen", [250, 240, 230]), ("lightgray", [211; 3]), ("lightgrey", [211; 3]), ("lightyellow", [255, 255, 224]),
    ];
    if let Some((_, c)) = named.iter().find(|(name, _)| *name == text) {
        return Some(*c);
    }
    if let Some(digits) = text.strip_prefix('#') {
        let one = |i: usize| u8::from_str_radix(digits.get(i..=i)?, 16).ok().map(|v| v * 17);
        let two = |i: usize| u8::from_str_radix(digits.get(i..i + 2)?, 16).ok();
        return match digits.len() {
            3 => Some([one(0)?, one(1)?, one(2)?]),
            6 => Some([two(0)?, two(2)?, two(4)?]),
            8 if digits.ends_with("ff") => Some([two(0)?, two(2)?, two(4)?]),
            _ => None,
        };
    }
    let parts: Vec<f32> = text.strip_prefix("rgb")?.trim_start_matches(['a', '(']).trim_end_matches(')')
        .split([',', ' ', '/']).filter(|p| !p.is_empty()).map_while(|p| p.parse().ok()).collect();
    let channel = |v: f32| v.clamp(0.0, 255.0) as u8;
    match parts[..] {
        [r, g, b] => Some([channel(r), channel(g), channel(b)]),
        [r, g, b, a] if a >= 0.99 => Some([channel(r), channel(g), channel(b)]),
        _ => None,
    }
}

fn brightness(c: [u8; 3]) -> f32 {
    0.299 * f32::from(c[0]) + 0.587 * f32::from(c[1]) + 0.114 * f32::from(c[2])
}

/// Changes a book's own rules (a sheet's, or an element's) so that the reader's settings apply:
/// sizes are relative to theirs, plain font names mean the fonts they chose, and black is the
/// theme's ink. On a dark page light boxes go, and colors too dark to read are lightened.
pub fn adapt(css: &str, style: &PageStyle, width: f32) -> String {
    let s = &style.settings;
    let least = s.minimum_font_size;
    let css = FONT_SIZE.replace_all(css, |c: &Captures| {
        let size = c[2].to_lowercase();
        let number = |unit: &str| size.strip_suffix(unit).and_then(|n| n.parse::<f32>().ok());
        let rem = match size.as_str() {
            "xx-small" => 0.6,
            "x-small" => 0.75,
            "small" => 0.875,
            "medium" => 1.0,
            "large" => 1.2,
            "x-large" => 1.5,
            "xx-large" => 2.0,
            "xxx-large" => 3.0,
            _ => number("px").map(|n| n / letters() / 16.0).or(number("pt").map(|n| n / letters() / 12.0)).unwrap_or(1.0),
        };
        format!("{}font-size: max({rem}rem, {least}px)", &c[1])
    });
    let css = FONT_FAMILY.replace_all(&css, |c: &Captures| {
        let (list, important) = c[3].split_once('!').map_or((&c[3], ""), |(l, _)| (l, " !important"));
        // A kind of font the reader wants theirs for, whatever names the book gives before it.
        let kinds = list.split(',').map(|n| n.trim().to_lowercase());
        if let Some(kind) = kinds.into_iter().find(|k| !s.override_font && s.ignore_publisher_fonts.contains(k)) {
            return format!("{}{}var(--{kind}){important}", &c[1], &c[2]);
        }
        let names = list.split(',').map(|name| match name.trim().to_lowercase().as_str() {
            generic @ ("serif" | "sans-serif" | "monospace") => format!("var(--{generic})"),
            _ => name.to_owned(),
        });
        format!("{}{}{}{important}", &c[1], &c[2], names.collect::<Vec<_>>().join(","))
    });
    // What a book asks of the window is asked of the page area, not of one column.
    let css = MEDIA.replace_all(&css, |c: &Captures| {
        FEATURE.replace_all(&c[0], |f: &Captures| {
            let holds = match (f.get(4), f.get(3).and_then(|n| n.as_str().parse::<f32>().ok())) {
                (Some(way), _) => way.as_str().eq_ignore_ascii_case("landscape") == (style.width > style.height),
                (_, Some(bound)) => {
                    let room = if f[2].eq_ignore_ascii_case("width") { style.width } else { style.height };
                    if f[1].eq_ignore_ascii_case("min") { room >= bound } else { room <= bound }
                }
                _ => return f[0].to_owned(),
            };
            if holds { "(min-width: 0px)" } else { "(min-width: 999999px)" }.to_owned()
        }).into_owned()
    });
    let css = OF_WINDOW.replace_all(&css, |c: &Captures| {
        let room = if c[3].eq_ignore_ascii_case("vw") { style.width } else { style.height };
        format!("{}{}px", &c[1], c[2].parse::<f32>().unwrap_or(0.0) * room / 100.0)
    });
    // Pages are columns: a break of either is one. Which side it is for doesn't matter there.
    let css = BREAK.replace_all(&css, |c: &Captures| {
        let value = c[3].to_lowercase();
        let value = match value.as_str() {
            "always" | "page" | "column" if &c[2] != "inside" => "page",
            v if v.starts_with("avoid") => "avoid",
            _ => "auto",
        };
        format!("{}break-{}: {value}", &c[1], c[2].to_lowercase())
    });
    let css = NORMAL_WEIGHT.replace_all(&css, "${1}font-weight: var(--font-weight)");
    let css = COLOR.replace_all(&css, |c: &Captures| match color(&c[2]) {
        Some([0, 0, 0]) => format!("{}color: {}", &c[1], hex(style.ink)),
        Some(dark) if style.dark && brightness(dark) < 128.0 => {
            // As bright as it was dark, by the same step for each channel: the hue stays.
            let step = 255.0 - 2.0 * brightness(dark);
            format!("{}color: {}", &c[1], hex(dark.map(|v| (f32::from(v) + step).min(255.0) as u8)))
        }
        _ => c[0].to_owned(),
    });
    let css = BACKGROUND.replace_all(&css, |c: &Captures| match color(&c[3]) {
        Some(light) if style.dark && brightness(light) > 0.85 * 255.0 => format!("{}background-color: transparent", &c[1]),
        _ => c[0].to_owned(),
    });
    // A box wider than the page is as wide as the page.
    let css = WIDTH.replace_all(&css, |c: &Captures| match c[2].parse::<f32>() {
        Ok(px) if px > width => format!("{}width: 100%", &c[1]),
        _ => c[0].to_owned(),
    });
    let css = RULE.replace_all(&css, |c: &Captures| format!("{}{}", &c[1], no_overhang(&c[2])));
    // One plain font for the whole body says no more than that the book has none.
    RULE.replace_all(&css, |c: &Captures| {
        let selector = c[1].trim();
        let is_body = selector.split(',').any(|s| s.trim().eq_ignore_ascii_case("body"));
        if is_body && ["serif", "sans-serif"].iter().any(|g| c[2].contains(&format!("font-family: var(--{g});")) || c[2].contains(&format!("font-family:var(--{g});"))) {
            let block = c[2].replace("var(--serif)", "unset").replace("var(--sans-serif)", "unset");
            return format!("{}{block}", &c[1]);
        }
        c[0].to_owned()
    }).into_owned()
}

/// A chapter's source with the styles in it changed, and Readest's sheet after them.
/// A band with a background and a side margin below 0 is made for the padding of another reader's
/// pages (Duokan's): here it would go over the next column, so it ends where its own does.
fn no_overhang(block: &str) -> String {
    let (mut paints, mut left, mut right) = (false, false, false);
    for part in block.trim_matches(['{', '}']).split(';') {
        let Some((name, value)) = part.split_once(':') else { continue };
        let value = value.split('!').next().unwrap_or_default().trim().to_lowercase();
        let below = |v: Option<&str>| v.is_some_and(|v| v.starts_with('-'));
        match name.trim().to_lowercase().as_str() {
            "background" | "background-color" | "background-image" => paints |= !["none", "transparent", ""].contains(&value.as_str()),
            "margin-left" => left = below(Some(&value)),
            "margin-right" => right = below(Some(&value)),
            "margin" if !value.contains('(') => {
                let sides: Vec<&str> = value.split_whitespace().collect();
                right = below(sides.get(1).or(sides.first()).copied());
                left = below(sides.get(3).or(sides.get(1)).or(sides.first()).copied());
            }
            _ => {}
        }
    }
    if !paints || !(left || right) {
        return block.to_owned();
    }
    let (left, right) = (if left { " margin-left: 0 !important;" } else { "" }, if right { " margin-right: 0 !important;" } else { "" });
    format!("{};{left}{right} }}", block.trim_end_matches('}'))
}

pub fn dress(source: &str, sheet: &str, style: &PageStyle, width: f32) -> String {
    let source = STYLE_ELEMENT.replace_all(source, |c: &Captures| format!("{}{}{}", &c[1], adapt(&c[2], style, width), &c[3]));
    let source = STYLE_ATTRIBUTE.replace_all(&source, |c: &Captures| {
        let (quote, value) = (&c[2][..1], &c[2][1..c[2].len() - 1]);
        // Written into the attribute as it was: what changed has no quotes or signs in it.
        format!("{}{quote}{}{quote}", &c[1], adapt(value, style, width))
    });
    let added = format!("<style type=\"text/css\">/*<![CDATA[*/\n{sheet}\n/*]]>*/</style>");
    let lower = source.to_ascii_lowercase();
    match lower.find("</head").or_else(|| lower.find("<body")) {
        Some(at) => format!("{}{added}{}", &source[..at], &source[at..]),
        None => format!("{added}{source}"),
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn style(width: f32, dark: bool) -> PageStyle {
        PageStyle {
            width, height: 820.0, scale: 1.0, paper: [255; 3], ink: if dark { [224; 3] } else { [23; 3] }, link: [0, 0, 238], dark,
            settings: Settings::default(),
        }
    }

    #[test]
    fn columns_are_where_readest_has_them() {
        // Measured in Readest's nightly at the same size, with its default settings.
        let g = Geometry::new(&style(1180.0, false));
        assert_eq!((g.columns, g.text_top, g.text_height), (2, 44.0, 732.0));
        assert!((g.left + g.text_left - 37.8).abs() < 1.0, "{g:?}");
        assert!((g.text_width - 533.2).abs() < 1.0, "{g:?}");
        assert_eq!(Geometry::new(&style(700.0, false)).columns, 1);
        // Two columns wait until each has two thirds of the most.
        let (one, two) = (Geometry::new(&style(950.0, false)), Geometry::new(&style(970.0, false)));
        assert!(one.columns == 1 && two.columns == 2 && one.text_width <= 720.0, "{one:?}");
    }

    #[test]
    fn books_rules_follow_the_readers() {
        let css = adapt(
            "p{font-size:12pt;font-family:'My Serif',serif;color:#000}body{font-family: serif;}h1{font-size:LARGE;background:#fff url(x)}",
            &style(700.0, false), 500.0,
        );
        assert_eq!(css, "p{font-size: max(1rem, 8px);font-family:'My Serif',var(--serif);color: #171717}body{font-family: unset;}h1{font-size: max(1.2rem, 8px);background:#fff url(x)}");
        let band = adapt("p{margin:0 -2em;background:red}q{margin-left:-1em}", &style(700.0, false), 500.0);
        assert_eq!(band, "p{margin:0 -2em;background:red; margin-left: 0 !important; margin-right: 0 !important; }q{margin-left:-1em}");
        let dark = adapt("p{color:#003300;background-color:white;width:900px}q{color:#0000ff80}", &style(700.0, true), 500.0);
        assert_eq!(dark, "p{color: #c3f6c3;background-color: transparent;width: 100%}q{color:#0000ff80}");
        let page = dress("<html><head><style>p{color:black}</style></head><body><p style=\"color: black\">x</p></body></html>", "S", &style(700.0, false), 500.0);
        assert!(page.contains("p{color: #171717}</style><style") && page.contains("S\n/*]]>*/</style></head>") && page.contains("style=\"color: #171717\""), "{page}");
    }
}
