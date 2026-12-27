//! The sidebar's lists of notes and of bookmarks: Readest's cards, what they are narrowed down by, and what can
//! be done with many of them at once; and the bar on the page that goes from one to the next.

use crate::{
    glass::Glassy, Menu, Readest,
    field::{Field, Typed},
    find::Step,
    motion::{self, Fade},
    sidebar::{Folds, Side, Tab},
    theme::{self, COLORS},
    ui::{self, Fades, Scroll, big, icon},
};
use gpui::{
    Anchor, AnyElement, Bounds, ClipboardItem, Context, Div, Entity, Focusable, FontWeight, HighlightStyle, Hsla, ListAlignment, ListOffset, ListState, SharedString,
    Stateful, StyledText, TouchPhase, Window, canvas, div, fill, list, point, prelude::*, px, size,
};
use readest_core::{
    cfi,
    library::{Note, now},
    passing,
    reader::{Ask, Spot},
};
use std::{
    cell::{OnceCell, RefCell},
    collections::{HashMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    sync::Arc,
};

const GRAY: u32 = 0x6b7280;
const RED: u32 = 0xef4444;
const STYLES: [&str; 3] = ["highlight", "underline", "squiggly"];

pub struct Notes {
    pub find: Entity<Field>,
    /// Only highlights with a note; and none of these colors and styles.
    noted: bool,
    without: HashSet<String>,
    /// Some are picked to be copied, deleted or given a color; and whether to delete them is asked.
    picked: Option<HashSet<String>>,
    asks: bool,
    /// The one that shows its buttons, and how far those have come out of each.
    over: Option<String>,
    out: HashMap<String, Fade>,
    writing: Option<(String, Entity<Field>)>,
    /// What each drawing looks like, as it was at a time; none while that is painted, or where there is nothing to see.
    sketches: HashMap<String, (u64, Option<Sketch>)>,
    /// What the bar on the page goes through, once one was gone to from its list; and which it went to last.
    pub steps: Option<(Tab, Vec<String>, usize)>,
    list: ListState,
    lines: OnceCell<Arc<Vec<Line>>>,
    /// Which row is which, also once others come or go.
    keys: OnceCell<Arc<Vec<usize>>>,
    /// The one that was brought into view last.
    at: RefCell<Option<String>>,
    /// How the others make room for a new one.
    folds: Rc<RefCell<Folds>>,
}

/// A drawing's picture, and how large it is.
type Sketch = (Arc<gpui::RenderImage>, (f32, f32));

/// One of the list's rows: a chapter's name, or what is under it: which of the book's notes.
pub enum Line {
    Chapter(SharedString),
    Note(usize),
}

impl Notes {
    pub fn new(window: &mut Window, cx: &mut Context<Readest>) -> Self {
        let find = cx.new(|cx| Field::new("Search annotations...", cx));
        cx.subscribe_in(&find, window, |this, _, typed: &Typed, window, cx| {
            match typed {
                Typed::Escape => this.close_search(window, cx),
                Typed::Next(_) => this.focus.focus(window, cx),
                _ => this.reader.iter_mut().for_each(|r| r.side.notes.stale()),
            }
            cx.notify();
        })
        .detach();
        Self {
            find, noted: false, without: HashSet::new(), picked: None, asks: false, over: None, out: HashMap::new(), writing: None, sketches: HashMap::new(), steps: None,
            list: ListState::new(0, ListAlignment::Top, px(500.)), lines: OnceCell::new(), keys: OnceCell::new(), at: RefCell::default(), folds: Rc::default(),
        }
    }

    /// The list isn't seen any more: it comes back as it was at first.
    pub fn leave(&mut self, cx: &mut gpui::App) {
        (self.noted, self.picked, self.over, self.writing) = (false, None, None, None);
        self.without.clear();
        self.out.clear();
        self.at.take();
        self.folds.take();
        self.stale();
        if !self.find.read(cx).text().is_empty() {
            self.find.update(cx, |f, cx| f.set("", cx));
        }
    }

    /// What it has is to be looked up again.
    pub fn stale(&mut self) {
        self.lines.take();
        self.keys.take();
    }

    fn narrows(&self, cx: &gpui::App) -> bool {
        self.noted || !self.without.is_empty() || !self.find.read(cx).text().trim().is_empty()
    }

    fn lets(&self, n: &Note, query: &str) -> bool {
        let out = |of: &Option<String>| of.as_ref().is_some_and(|of| self.without.contains(of));
        let says = |text: &str| text.to_lowercase().contains(query);
        !(self.noted && n.note.is_empty() || out(&n.color) || out(&n.style)) && (query.is_empty() || n.text.as_deref().is_some_and(says) || says(&n.note))
    }
}

fn keys_of(lines: &[Line], notes: &[Note]) -> Arc<Vec<usize>> {
    let mut chapters = HashMap::new();
    Arc::new(lines.iter().map(|line| {
        let mut key = DefaultHasher::new();
        match line {
            Line::Chapter(name) => {
                let before = chapters.entry(name.clone()).or_insert(0);
                *before += 1;
                (name, *before).hash(&mut key);
            }
            Line::Note(i) => notes[*i].id.hash(&mut key),
        }
        key.finish() as usize
    }).collect())
}

fn is_note(n: &Note) -> bool {
    n.kind == "annotation" || n.kind == "ink"
}

/// How long ago that was, as `dayjs` says it.
/// ponytail: a month is 30.44 days here, where it counts the calendar's.
pub fn ago(at: u64) -> String {
    let seconds = now().saturating_sub(at) as f64 / 1000.;
    let of = |unit: f64| (seconds / unit).round() as u64;
    let (minutes, hours, days, months, years) = (of(60.), of(3600.), of(86_400.), of(86_400. * 30.44), of(86_400. * 365.25));
    match () {
        _ if of(1.) <= 44 => "a few seconds ago".into(),
        _ if of(1.) <= 89 || minutes <= 1 => "a minute ago".into(),
        _ if minutes <= 44 => format!("{minutes} minutes ago"),
        _ if minutes <= 89 || hours <= 1 => "an hour ago".into(),
        _ if hours <= 21 => format!("{hours} hours ago"),
        _ if hours <= 35 || days <= 1 => "a day ago".into(),
        _ if days <= 25 => format!("{days} days ago"),
        _ if days <= 45 || months <= 1 => "a month ago".into(),
        _ if months <= 10 => format!("{months} months ago"),
        _ if months <= 17 || years <= 1 => "a year ago".into(),
        _ => format!("{years} years ago"),
    }
}

/// Words as they are marked in the book, in at most three lines. A highlight lies on each line by itself.
fn marked(text: &str, style: Option<&str>, color: Hsla, opacity: f32) -> Div {
    let drawn = match style {
        Some(style @ ("underline" | "squiggly")) => Some(HighlightStyle {
            underline: Some(gpui::UnderlineStyle { thickness: px(2.), color: Some(color.opacity(0.8)), wavy: style == "squiggly" }),
            ..Default::default()
        }),
        _ => None,
    };
    let words = StyledText::new(text.to_owned()).with_highlights(drawn.map(|d| (0..text.len(), d)));
    // Where each letter ends; not the spaces, which a line may end with.
    let (laid, ends) = (words.layout().clone(), text.char_indices().filter(|c| c.1 != ' ').map(|c| (c.0, c.0 + c.1.len_utf8())).collect::<Vec<_>>());
    let under = canvas(|_, _, _| (), move |b, _, window, _| {
        let high = laid.line_height();
        let mut lines: Vec<(gpui::Pixels, gpui::Pixels)> = Vec::new();
        for (at, end) in ends.iter().map_while(|&(from, to)| Some((laid.position_for_index(from)?, laid.position_for_index(to)?))).take_while(|at| at.0.y + high <= b.bottom() + px(1.)) {
            let right = if end.y == at.y { end.x } else { at.x };
            match lines.last_mut() {
                Some(line) if line.0 == at.y => line.1 = line.1.max(right),
                _ => lines.push((at.y, right)),
            }
        }
        // The letters' own height, and a bit around them.
        let (tall, last) = (window.text_style().font_size.to_pixels(window.rem_size()) * 1.21 + px(2.), lines.len().saturating_sub(1));
        for (i, (y, right)) in lines.into_iter().enumerate() {
            let (before, after) = (if i == 0 { px(2.) } else { px(0.) }, if i == last { px(2.) } else { px(0.) });
            let on = Bounds::new(point(b.left() - before, y + (high - tall) / 2.), size(right - b.left() + before + after, tall));
            let round = |on: gpui::Pixels| if on > px(0.) { px(4.) } else { px(0.) };
            window.paint_quad(fill(on, color.opacity(opacity)).corner_radii(gpui::Corners { top_left: round(before), bottom_left: round(before), top_right: round(after), bottom_right: round(after) }));
        }
    });
    div().relative().when(style == Some("highlight"), |el| el.child(under.absolute().inset_0())).child(div().line_clamp(3).text_ellipsis().child(words))
}

/// About how high a row is, before it is drawn.
/// ponytail: a letter is taken to be half as wide as it is high; that only decides how near the middle the list opens.
fn high(line: &Line, notes: &[Note], wide: f32) -> f32 {
    let letters = ui::content() * 0.875;
    let rows = |text: &str, size: f32| (text.chars().count() as f32 * size * 0.5 / (wide - 60.)).ceil().max(1.);
    match line {
        Line::Chapter(_) => 32.,
        Line::Note(i) => {
            let (note, text) = (&notes[*i], notes[*i].text.as_deref().unwrap_or_default());
            24. + match note.note.is_empty() {
                true => rows(text, letters).min(3.) * letters * 1.5,
                false => 8. + (rows(&note.note, letters) + rows(text, letters * 0.75).min(3.)) * letters * 1.25,
            }
        }
    }
}

impl Readest {
    /// The rows of the list, narrowed down as the reader wants it.
    fn note_lines(&self, cx: &gpui::App) -> Arc<Vec<Line>> {
        let Some(r) = &self.reader else { return Arc::default() };
        let (side, notes) = (&r.side, &r.side.notes);
        notes.lines.get_or_init(|| {
            let (mut lines, mut last) = (Vec::new(), None);
            let query = notes.find.read(cx).text().trim().to_lowercase();
            for i in Side::in_order(r) {
                let note = &r.notes[i];
                if !if side.tab == Tab::Bookmarks { note.kind == "bookmark" } else { is_note(note) && notes.lets(note, &query) } {
                    continue;
                }
                let of = Side::contents_of(r, note);
                if last != Some(of) {
                    lines.push(Line::Chapter(r.chapter(of).into()));
                    last = Some(of);
                }
                lines.push(Line::Note(i));
            }
            Arc::new(lines)
        }).clone()
    }

    /// The row of the note that the reader is at, or came by last.
    fn nearest_note(&self, lines: &[Line]) -> Option<usize> {
        let r = self.reader.as_ref()?;
        let before = |n: &Note| match r.fixed {
            true => n.page.unwrap_or(0.) <= r.page.as_ref().map_or(0., |p| p.number as f64),
            false => !r.place.is_empty() && cfi::compare(&n.cfi, &r.place).is_le(),
        };
        let notes: Vec<_> = lines.iter().enumerate().filter_map(|(k, l)| if let Line::Note(i) = l { Some((k, &r.notes[*i])) } else { None }).filter(|n| r.fixed || !n.1.cfi.is_empty()).collect();
        // They are in the book's order.
        let after = notes.partition_point(|n| before(n.1));
        Some(notes.get(after.saturating_sub(1))?.0)
    }

    /// The list of a tab, with what is above it.
    pub fn render_notes(&self, cx: &mut Context<Self>) -> Div {
        let r = self.reader.as_ref().expect("an open book");
        let (notes, marks, lines) = (&r.side.notes, r.side.tab == Tab::Bookmarks, self.note_lines(cx));
        let around = div().size_full().flex().flex_col().when(!marks, |el| el.child(self.notes_bar(&lines, cx)));
        let inside = div().relative().flex_1().min_h_0();
        let keys = notes.keys.get_or_init(|| keys_of(&lines, &r.notes)).clone();
        let folds = motion::redux().map(|_| notes.folds.clone());
        folds.iter().for_each(|f| f.borrow_mut().follow(r.side.tab, &keys));
        if lines.is_empty() {
            return around.child(inside.child(ui::moves("no notes", ui::How::Fades, motion::TAB, self.no_notes(cx))));
        }
        let rows = notes.list.clone();
        if rows.item_count() != lines.len() {
            let at = rows.logical_scroll_top();
            rows.reset(lines.len());
            rows.scroll_to(at);
        }
        let nearest = self.nearest_note(&lines);
        // That one comes to the middle, unless it is seen, or the list is of something else than where the reader is.
        let narrowed = !marks && notes.narrows(cx);
        let id = nearest.and_then(|k| if let Line::Note(i) = lines[k] { Some(r.notes[i].id.clone()) } else { None });
        let to = nearest.filter(|_| !narrowed && notes.picked.is_none() && *notes.at.borrow() != id);
        if narrowed || to.is_some() {
            notes.at.replace(id.filter(|_| !narrowed));
        }
        let (all, those, there) = (r.notes.clone(), lines.clone(), rows.clone());
        let middle = canvas(
            move |b, _, _| {
                let Some(k) = to.filter(|&k| !there.bounds_for_item(k).is_some_and(|row| row.top() >= b.top() && row.bottom() <= b.bottom())) else { return };
                let high = |k: usize| high(&those[k], &all, f32::from(b.size.width));
                let (mut top, mut above) = (k, (f32::from(b.size.height) - high(k)) / 2.);
                while above > 0. && top > 0 {
                    top -= 1;
                    above -= high(top);
                }
                there.scroll_to(ListOffset { item_ix: top, offset_in_item: px((-above).max(0.)) });
            },
            |_, _, _, _| (),
        );
        let count = lines.len();
        let drawn = list(
            rows.clone(),
            cx.processor(move |this, k: usize, window, cx| match lines.get(k) {
                Some(line) => {
                    let row = div().w_full().when(k > 0 && matches!(line, Line::Chapter(_)), |el| el.pt_2()).when(k + 1 == count, |el| el.pb_2()).child(this.note_row(line, nearest == Some(k), window, cx)).into_any_element();
                    match &folds {
                        Some(folds) => Folds::slides(folds, keys[k], row),
                        None => row,
                    }
                }
                None => div().into_any_element(),
            }),
        );
        around.child(inside.child(middle.absolute().inset_0()).child(drawn.size_full()).child(ui::scroll_bar("notes-bar", Scroll::List(rows), ui::Bar::Plain)))
    }

    /// Above the list: how many there are, the search in them, and what else narrows them down.
    fn notes_bar(&self, lines: &[Line], cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let (side, notes) = (&r.side, &r.side.notes);
        let all: Vec<&Note> = r.notes.iter().filter(|n| is_note(n)).collect();
        let words = match (notes.narrows(cx), all.len()) {
            (true, all) => format!("{} of {all}", lines.iter().filter(|l| matches!(l, Line::Note(_))).count()),
            (_, 1) => "1 Annotation".into(),
            (_, all) => format!("{all} Annotations"),
        };
        let small = |name: &'static str, size: f32, label: &'static str| ui::round(name, 24., size, label, &t).bg(gpui::transparent_black());
        let (open, active) = (self.menu == Some(Menu::Notes), notes.noted || !notes.without.is_empty());
        let filter = small("MdFilterList", big(20.), "Filter Annotations").when(active, |b| b.bg(t.base300)).when(open, |b| b.bg(t.base300.opacity(0.5))).on_click(cx.listener(|this, _, _, cx| {
            this.menu = Some(Menu::Notes);
            cx.notify();
        }));
        let find = || {
            let clear = div().id("Clear").role(gpui::Role::Button).aria_label("Clear").size_8().flex_none().flex().items_center().justify_center().rounded_r_lg().cursor_pointer().hover(move |s| s.bg(t.base300)).fades(t).child(icon("FaTimes", big(12.), t.faint(0.5)));
            div().h_8().min_w_0().flex_1().flex().items_center().rounded_lg().bg(t.base100).when(t.eink, |el| el.border_1().border_color(t.text)).child(div().pl_3().child(icon("FaSearch", big(14.), t.faint(0.5))))
                .child(div().flex_1().min_w_0().px_2().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::LIGHT).child(notes.find.clone()))
                .child(clear.on_click(cx.listener(|this, _, window, cx| this.close_search(window, cx))))
        };
        let picks = notes.picked.is_none() && all.iter().any(|n| n.kind == "annotation");
        let bar = div().px_3().py_2().flex().items_center().justify_end().gap_2()
            .when(!side.searching && !all.is_empty(), |el| el.child(div().h_8().min_w_0().flex_1().flex().items_center().text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child(words)))
            .when(side.searching, |el| el.child(find()))
            .when(picks, |el| {
                el.child(small("MdChecklist", big(20.).min(22.), "Select Annotations").tooltip(ui::tip("Select Annotations", &t)).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(r) = &mut this.reader {
                        r.side.notes.picked = Some(HashSet::new());
                    }
                    cx.notify();
                })))
            })
            .child(div().relative().child(filter).when(open, |el| el.child(div().absolute().inset_0().right(px(-12.)).child(ui::drop_by(4., Anchor::TopRight, self.note_filters(&all, cx))))));
        div().flex_none().child(bar).child(ui::at_times("picked notes", notes.picked.as_ref().map(|picked| self.picked_notes(picked, lines, cx))))
    }

    fn note_filters(&self, all: &[&Note], cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let notes = &self.reader.as_ref().expect("an open book").side.notes;
        let has = |of: fn(&Note) -> &Option<String>, name: &str| all.iter().any(|n| of(n).as_deref() == Some(name));
        let mut colors: Vec<String> = COLORS.iter().map(|c| c.0.to_owned()).filter(|c| has(|n| &n.color, c)).collect();
        for c in all.iter().filter_map(|n| n.color.clone()) {
            if !colors.contains(&c) {
                colors.push(c);
            }
        }
        let styles: Vec<&str> = STYLES.into_iter().filter(|s| has(|n| &n.style, s)).collect();
        let change = |el: Stateful<Div>, cx: &mut Context<Self>, does: Box<dyn Fn(&mut Notes)>| {
            el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                if let Some(r) = &mut this.reader {
                    does(&mut r.side.notes);
                    r.side.notes.stale();
                }
                cx.notify();
            }))
        };
        let toggle = |name: String| -> Box<dyn Fn(&mut Notes)> {
            Box::new(move |n| if !n.without.remove(&name) { n.without.insert(name.clone()); })
        };
        let chip = |label: &'static str| div().id(label).role(gpui::Role::Button).aria_label(label).h_7().px_3().flex().items_center().rounded_full().text_xs().line_height(px(16.)).when(t.eink, |el| el.border_1().border_color(t.text)).fades(t).child(label);
        let kind = |label, noted: bool, cx: &mut Context<Self>| {
            let on = notes.noted == noted;
            change(chip(label).bg(if on { t.base300 } else { t.base200.opacity(0.6) }), cx, Box::new(move |n| n.noted = noted))
        };
        let part = |label: &'static str, inside: Vec<AnyElement>| div().mt_3().child(div().mb(px(6.)).text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child(label)).child(div().flex().flex_wrap().items_center().gap(px(6.)).children(inside));
        let letters = |cx: &mut Context<Self>| styles.iter().map(|&s| {
            let line = |wavy| gpui::UnderlineStyle { thickness: px(2.), color: Some(t.text), wavy };
            let look = match s {
                "highlight" => HighlightStyle::default(),
                s => HighlightStyle { underline: Some(line(s == "squiggly")), ..Default::default() },
            };
            let letter = div().w_4().text_center().text_size(px(14.)).line_height(px(16.)).when(s == "highlight", |el| el.bg(t.text.opacity(0.3))).child(StyledText::new("A").with_highlights([(0..1, look)]));
            let el = div().id(s).role(gpui::Role::Button).aria_label(s).size_7().flex().items_center().justify_center().rounded_full().bg(t.base200.opacity(0.6)).when(notes.without.contains(s), |el| el.opacity(0.4)).child(letter);
            change(el, cx, toggle(s.into())).into_any_element()
        }).collect::<Vec<_>>();
        let dots = |cx: &mut Context<Self>| colors.iter().map(|c| {
            let (color, out) = (theme::highlight(c), notes.without.contains(c));
            let dot = div().size(px(14.)).rounded_full().border_2().border_color(color).map(|el| if out { el.opacity(0.5) } else { el.bg(color) });
            change(div().id(SharedString::from(c.clone())).role(gpui::Role::Button).aria_label(c.clone()).size_6().flex().items_center().justify_center().rounded_full().hover(move |s| s.bg(t.base300)).fades_in(t, 150.).child(dot), cx, toggle(c.clone())).into_any_element()
        }).collect::<Vec<_>>();
        let active = notes.noted || !notes.without.is_empty();
        let reset = chip("Reset").when(!active, |el| el.opacity(0.2));
        let reset = if active { change(reset, cx, Box::new(|n| { n.noted = false; n.without.clear(); })) } else { reset };
        ui::menu(&t).w(px(224.))
            .child(div().flex().flex_wrap().gap(px(6.)).child(kind("All", false, cx)).child(kind("With notes", true, cx)))
            .when(styles.len() > 1, |el| el.child(part("Styles", letters(cx))))
            .when(colors.len() > 1, |el| el.child(part("Colors", dots(cx))))
            .child(div().mt_3().flex().justify_end().child(reset))
            .into_any_element()
    }

    /// What can be done with those that are picked.
    fn picked_notes(&self, picked: &HashSet<String>, lines: &[Line], cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        // Some may be hidden, or gone, by now.
        let notes: Vec<&Note> = lines.iter().filter_map(|l| if let Line::Note(i) = l { Some(&r.notes[*i]) } else { None }).filter(|n| picked.contains(&n.id)).collect();
        let ids: Vec<String> = notes.iter().map(|n| n.id.clone()).collect();
        let act = |name: &'static str, label: &'static str, color: Hsla, on: bool| {
            div().id(label).role(gpui::Role::Button).aria_label(label).tooltip(ui::tip(label, &t)).size_8().flex_none().flex().items_center().justify_center().rounded_full()
                .when(on, |el| el.cursor_pointer().hover(move |s| s.bg(t.base300))).fades(t).child(icon(name, big(16.), color))
        };
        let said: Vec<String> = notes.iter().map(|n| [n.text.as_deref().unwrap_or_default(), &n.note].into_iter().filter(|s| !s.trim().is_empty()).collect::<Vec<_>>().join("\n\n")).filter(|s| !s.is_empty()).collect();
        let (text, some) = (said.join("\n\n---\n\n"), !said.is_empty());
        // Its color fades, as each button's does.
        let copy = act("FiCopy", "Copy", t.text, some).opacity(if some { 1. } else { 0.2 }).when(some, |el| {
            el.on_click(cx.listener(move |this, _, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
                this.say("Copied to clipboard", false, cx);
            }))
        });
        let end = |this: &mut Self| this.reader.iter_mut().for_each(|r| (r.side.notes.picked, r.side.notes.asks) = (None, false));
        let button = |label: &'static str| div().id(label).role(gpui::Role::Button).aria_label(label).h_8().px_2().flex().items_center().rounded_lg().capsule().text_size(px(14.)).line_height(px(20.)).cursor_pointer().fades(t).child(label);
        let colored = notes.iter().any(|n| n.style.is_some());
        let own = self.settings.user_highlight_colors.iter().map(|c| c.hex.clone());
        let dots = COLORS.iter().map(|c| c.0.to_owned()).chain(own).map(|c| {
            let (ids, color) = (ids.clone(), c.clone());
            div().id(SharedString::from(c.clone())).role(gpui::Role::Button).aria_label(c.clone()).size_6().flex().items_center().justify_center().rounded_full()
                .child(div().size(px(14.)).rounded_full().bg(theme::highlight(&c)))
                .when(colored, |el| {
                    el.cursor_pointer().hover(move |s| s.bg(t.base300)).fades(t).on_click(cx.listener(move |this, _, _, cx| {
                        this.ask(Ask::Recolor(ids.clone(), color.clone()));
                        end(this);
                        cx.notify();
                    }))
                })
        }).collect::<Vec<_>>();
        let gone = ids.clone();
        let asks = |el: Stateful<Div>, on: bool, cx: &mut Context<Self>| {
            el.on_click(cx.listener(move |this, _, _, cx| {
                this.reader.iter_mut().for_each(|r| r.side.notes.asks = on);
                cx.notify();
            }))
        };
        div().px_3().pb_2().flex().flex_col().gap(px(6.))
            .child(
                div().h_8().flex().items_center().gap_1()
                    .child(div().flex_1().min_w_0().truncate().text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child(format!("{} selected", ids.len())))
                    .child(copy)
                    .child(act("RiDeleteBinLine", "Delete", t.error(), !ids.is_empty()).when(!ids.is_empty(), |el| asks(el, true, cx)))
                    .child(button("Done").hover(move |s| s.bg(t.base300)).on_click(cx.listener(move |this, _, _, cx| {
                        end(this);
                        cx.notify();
                    }))),
            )
            .child(div().flex().flex_wrap().items_center().gap(px(6.)).children(dots))
            .when(r.side.notes.asks && !ids.is_empty(), |el| {
                el.child(
                    div().p_2().flex().flex_col().gap_1().rounded(px(4.)).border_1().border_color(if t.eink { t.text } else { t.base300 }).text_xs().line_height(px(16.)).child("Delete Selected Annotations?").child(
                        div().flex().flex_wrap().justify_end().gap_1().font_weight(FontWeight::SEMIBOLD)
                            .child(asks(button("Cancel").hover(move |s| s.bg(t.base300)), false, cx))
                            .child(button("Confirm Delete").bg(t.text).text_color(t.solid).on_click(cx.listener(move |this, _, _, cx| {
                                this.ask(Ask::Remove(gone.clone()));
                                end(this);
                                cx.notify();
                            }))),
                    ),
                )
            })
    }

    fn note_row(&mut self, line: &Line, nearest: bool, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        match line {
            Line::Chapter(name) => {
                let (letters, high) = if self.slim { (16., 24.) } else { (14., 21.) };
                div().w_full().px_4().pt_2().child(div().truncate().text_size(px(letters)).line_height(px(high)).child(name.clone())).into_any_element()
            }
            Line::Note(i) => match self.reader.as_ref().and_then(|r| r.notes.get(*i).cloned()) {
                Some(note) => div().w_full().px_2().pt_2().child(self.note_card(&note, nearest, window, cx)).into_any_element(),
                None => div().into_any_element(),
            },
        }
    }

    fn note_card(&mut self, note: &Note, nearest: bool, window: &mut Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let (t, opacity) = (self.theme, self.settings.highlight_opacity);
        let r = self.reader.as_mut().expect("an open book");
        let current = nearest || r.page.as_ref().is_some_and(|p| p.noted.contains(&note.id));
        // The letters are larger where the window is small, as a book's are.
        let letters = ui::content() * 0.875;
        let (id, bookmark) = (note.id.clone(), note.kind == "bookmark");
        let card = div().id(SharedString::from(format!("note {id}"))).p_2().rounded_lg().bg(if current { t.base300.opacity(0.85) } else { t.base100 }).when(t.eink, |el| el.border_1().border_color(t.text)).text_size(px(letters));
        if let Some((_, field)) = r.side.notes.writing.as_ref().filter(|w| w.0 == id) {
            let blank = bookmark && field.read(cx).text().is_empty();
            let link = |label: &'static str, on: bool| ui::link(label, t.blue().opacity(if on { 1. } else { 0.4 })).line_height(px(letters * 1.3));
            return card.child(
                div().p_2().flex().flex_col().gap_2().child(
                    // As high as its lines, which are there a second time for that.
                    div().relative().min_h(px(letters * 1.5)).line_height(px(letters * 1.5)).child(div().invisible().child(SharedString::from(format!("{}\u{200b}", field.read(cx).text())))).child(div().absolute().inset_0().child(field.clone())),
                ).child(
                    div().flex().justify_end().gap_3()
                        .child(link("Cancel", true).on_click(cx.listener(|this, _, window, cx| this.end_line(false, window, cx))))
                        .child(link("Save", !blank).when(!blank, |el| el.on_click(cx.listener(|this, _, window, cx| this.end_line(true, window, cx))))),
                ),
            );
        }
        let picking = r.side.notes.picked.as_ref().filter(|_| note.kind == "annotation").map(|p| p.contains(&id));
        let shows = r.side.notes.over.as_ref() == Some(&id) && picking.is_none();
        let fade = r.side.notes.out.entry(id.clone()).or_insert_with(|| Fade::new(300.));
        let (out, moves) = fade.show(shows);
        let out = if t.eink { shows as u8 as f32 } else { out };
        if moves && !t.eink {
            window.request_animation_frame();
        } else if !shows {
            r.side.notes.out.remove(&id);
        }
        let noted = !note.note.is_empty();
        let kind = match () {
            _ if bookmark => "PiBookmarkSimple",
            _ if note.kind == "ink" => "PiScribbleLoop",
            _ if noted => "PiNotePencil",
            _ => "PiHighlighter",
        };
        let lead = match picking {
            Some(on) => ui::tick(on, &t).into_any_element(),
            None => div().size_5().flex_none().flex().items_center().justify_center().rounded_full().bg(t.faint(0.1)).child(icon(kind, big(12.), t.faint(0.6))).into_any_element(),
        };
        // On one line, as a web page has it.
        let text = note.text.as_deref().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        let text = if text.is_empty() && note.kind == "ink" { "Drawing".into() } else { text };
        let words = marked(&text, note.style.as_deref(), theme::highlight(note.color.as_deref().unwrap_or("yellow")), opacity);
        let line = letters * 1.25;
        // ponytail: a note's Markdown shows as it was typed; `dictionary::Look` could draw it, as it does the notebook's preview.
        let said = div().flex_1().min_w_0().map(|el| match noted {
            false => el.line_height(px(letters * 1.5)).child(words),
            true => el.child(div().min_h(px(line)).line_height(px(line)).text_color(t.faint(0.8)).child(crate::ui::said(note.note.clone()))).child(
                div().flex().child(div().mt(px(10.)).mr_2().w(px(big(3.))).flex_none().rounded_full().bg(theme::hsla(0xd1d5db))).child(div().relative().top(px(letters * 0.09)).mt_2().flex_1().min_w_0().min_h(px(line)).text_size(px(letters * 0.75)).line_height(px(line)).child(words)),
            ),
        });
        let said = said.when(note.kind == "ink", |el| {
            let changed = note.changed_at();
            if r.side.notes.sketches.get(&id).is_none_or(|s| s.0 != changed) {
                let old = r.side.notes.sketches.remove(&id).and_then(|s| s.1);
                r.side.notes.sketches.insert(id.clone(), (changed, old));
                let (note, scale, id) = (note.clone(), window.scale_factor(), id.clone());
                let painted = cx.background_executor().spawn(async move { readest_core::ink::sketch(&note, 80., scale) });
                cx.spawn(async move |this, cx| {
                    let sketch = painted.await.map(|(image, size)| (crate::reader::picture(image), size));
                    let _ = this.update(cx, |this, cx| {
                        if let Some(r) = &mut this.reader {
                            r.side.notes.sketches.insert(id, (changed, sketch));
                        }
                        cx.notify();
                    });
                }).detach();
            }
            let sketch = r.side.notes.sketches.get(&id).and_then(|s| s.1.clone());
            el.children(sketch.map(|(picture, (wide, high))| {
                div().flex().child(crate::drawing::on_paper(&t).p(px(6.)).min_w_0().max_w_full().child(gpui::img(picture).w(px(wide)).max_w_full().h(px(high)).object_fit(gpui::ObjectFit::Contain)))
            }))
        });
        let editable = noted || bookmark || note.kind == "annotation";
        let act = |name: &'static str, label: &'static str, color: Hsla| {
            div().id(label).role(gpui::Role::Button).aria_label(label).h_6().w(px(big(18.) + 2.)).flex().items_center().justify_center().cursor_pointer().child(icon(name, big(18.), color))
        };
        let (gone, edited, said_now) = (id.clone(), id.clone(), if bookmark { note.text.clone().unwrap_or_default() } else { note.note.clone() });
        let copied = passing::copied(&r.book.hash, note, &self.settings.note_export_config.link_type);
        let when = div().w_full().flex().gap_1().text_color(theme::hsla(GRAY)).map(|el| if self.slim { el.text_size(px(14.)).line_height(px(20.)) } else { el.text_xs().line_height(px(16.)) })
            .child(div().children(note.page.filter(|p| *p > 0.).map(|p| format!("p {p:.0} · ")))).child(ago(note.created_at));
        let buttons = div().flex().justify_end().gap_4().opacity(out)
            .child(act("MdContentCopy", "Copy", t.text).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
                this.say("Copied to clipboard", false, cx);
            })))
            .child(act("MdDelete", "Delete", theme::hsla(RED)).on_click(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.ask(Ask::Remove(vec![gone.clone()]));
                cx.notify();
            })))
            .when(editable, |el| {
                el.child(act("MdEdit", if noted || bookmark { "Edit" } else { "Add Note" }, t.blue()).on_click(cx.listener(move |this, _, window, cx| {
                    cx.stop_propagation();
                    this.edit_line(edited.clone(), said_now.clone(), bookmark, window, cx);
                })))
            });
        let foot = (out > 0.).then(|| {
            // It takes less room than it has, and reaches over the card's edge.
            let room = if editable { 48. } else { 32. };
            div().relative().h(px(room * out)).when(out < 1., |el| el.overflow_hidden()).child(
                div().absolute().top_0().left_0().right_0().py_2().map(|el| if editable { el.child(when).child(buttons) } else { el.flex().items_center().child(when.flex_1()).child(buttons) }),
            )
        });
        let (go, over, held, this) = (id.clone(), id.clone(), id, cx.entity().downgrade());
        card.cursor_pointer()
            .hover(move |s| s.bg(t.base300.opacity(if current { 1. } else { 0.55 }))).fades_in(t, 300.)
            .child(div().flex().items_start().gap_2().child(lead).child(said))
            .children(foot)
            .child(ui::held(move |e, _, cx| {
                // A finger that rests on it has its buttons come.
                e.phase == TouchPhase::Started && this.update(cx, |this, cx| {
                    if let Some(r) = &mut this.reader {
                        r.side.notes.over = Some(held.clone());
                    }
                    cx.notify();
                }).is_ok()
            }))
            .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                if let Some(r) = &mut this.reader {
                    let now = &mut r.side.notes.over;
                    if *on { *now = Some(over.clone()) } else if now.as_ref() == Some(&over) { *now = None }
                }
                cx.notify();
            }))
            .on_click(cx.listener(move |this, _, _, cx| match this.reader.as_mut().and_then(|r| r.side.notes.picked.as_mut()) {
                Some(picked) => {
                    if picking.is_some() && !picked.remove(&go) {
                        picked.insert(go.clone());
                    }
                    if let Some(r) = &mut this.reader {
                        r.side.notes.asks = false;
                    }
                    cx.notify();
                }
                None => this.go_to_note(&go, cx),
            }))
    }

    /// Goes there from its list; the bar on the page leads to the others from then on.
    fn go_to_note(&mut self, id: &str, cx: &mut Context<Self>) {
        let lines = self.note_lines(cx);
        if let Some(r) = &mut self.reader {
            let ids: Vec<String> = lines.iter().filter_map(|l| if let Line::Note(i) = l { Some(r.notes[*i].id.clone()) } else { None }).collect();
            let at = ids.iter().position(|i| i == id).unwrap_or(0);
            r.side.notes.steps = Some((r.side.tab, ids, at));
        }
        self.go(Ask::Go(Spot::Note(id.into())), cx);
    }

    fn edit_line(&mut self, id: String, text: String, bookmark: bool, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| {
            let mut f = Field::new(if bookmark { "" } else { "Add Note" }, cx).lines();
            f.set(text, cx);
            f
        });
        cx.subscribe_in(&field, window, |this, _, typed: &Typed, window, cx| match typed {
            Typed::Enter => this.end_line(true, window, cx),
            Typed::Escape => this.end_line(false, window, cx),
            _ => cx.notify(),
        })
        .detach();
        field.focus_handle(cx).focus(window, cx);
        if let Some(r) = &mut self.reader {
            r.side.notes.writing = Some((id, field));
        }
        cx.notify();
    }

    fn end_line(&mut self, keeps: bool, window: &mut Window, cx: &mut Context<Self>) {
        let written = self.reader.as_mut().and_then(|r| r.side.notes.writing.take());
        if let Some((id, field)) = written.filter(|_| keeps) {
            self.ask(Ask::Annotate(id, field.read(cx).text().to_owned()));
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    /// Instead of a list with nothing in it.
    pub fn no_notes(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let marks = r.side.tab == Tab::Bookmarks;
        let (name, title) = match () {
            _ if marks => ("RiBookmark3Line", "No Bookmarks"),
            _ if r.side.notes.narrows(cx) => ("PiMagnifyingGlass", "No Matching Annotations"),
            _ => ("PiNotePencil", "No Annotations"),
        };
        div().size_full().px_6().flex().flex_col().items_center().justify_center().gap_2().text_center().text_size(px(14.)).line_height(px(20.))
            .child(div().mb_3().child(icon(name, 128., t.faint(0.55))))
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .when(title == "No Annotations", |el| el.child(div().text_color(t.faint(0.45)).child("Select some text to highlight")))
            .when(marks, |el| {
                let mark = ui::plate("", t.text, t.solid, &t).h_9().gap(px(6.)).font_weight(FontWeight::MEDIUM).child(icon("RiBookmarkLine", 16., t.solid)).child("Bookmark This Page");
                el.child(div().mt_2().child(mark.id("Bookmark This Page").aria_label("Bookmark This Page").on_click(cx.listener(|this, _, _, _| this.ask(Ask::Bookmark)))))
            })
    }

    /// The bar on the page that leads from one of the notes in a list to the next.
    pub fn render_notes_steps(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = self.reader.as_ref().filter(|r| !r.near())?;
        let (tab, ids, at) = r.side.notes.steps.as_ref()?;
        let here = r.page.as_ref()?;
        let on = |id: &String| here.noted.contains(id);
        let (first, last) = (ids.iter().position(on).unwrap_or(*at), ids.iter().rposition(on).unwrap_or(*at));
        let chapter = r.notes.iter().find(|n| n.id == ids[first]).map(|n| r.chapter(Side::contents_of(r, n))).unwrap_or_default();
        let (title, tab) = (if *tab == Tab::Bookmarks { "Bookmarks" } else { "Annotations" }, *tab);
        let step = |to: usize| -> Step {
            Box::new(move |this, _, cx| {
                let Some((_, ids, at)) = this.reader.as_mut().and_then(|r| r.side.notes.steps.as_mut()) else { return };
                *at = to;
                let id = ids[to].clone();
                this.ask(Ask::Go(Spot::Note(id)));
                cx.notify();
            })
        };
        let list: Step = Box::new(move |this, _, cx| {
            this.show_tab(tab, cx);
            cx.notify();
        });
        let close: Step = Box::new(|this, _, cx| {
            this.reader.iter_mut().for_each(|r| r.side.notes.steps = None);
            cx.notify();
        });
        let (before, after) = (first.checked_sub(1).map(step), Some(last + 1).filter(|&i| i < ids.len()).map(step));
        Some(self.steps_bar(title.into(), chapter, 1., [("Previous", before), ("Next", after)], [(title, list), ("Close", close)], cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_said_as_dayjs_does() {
        let at = |seconds: u64| ago(now() - seconds * 1000);
        let (minute, hour, day) = (60, 3600, 86_400);
        let said = [10, 60, 5 * minute, 50 * minute, 5 * hour, 24 * hour, 5 * day, 30 * day, 90 * day, 400 * day, 800 * day].map(at);
        assert_eq!(said, ["a few seconds ago", "a minute ago", "5 minutes ago", "an hour ago", "5 hours ago", "a day ago", "5 days ago", "a month ago", "3 months ago", "a year ago", "2 years ago"]);
    }
}
