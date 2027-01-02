//! Searching a book, and all of them: Readest's SearchBar, SearchOptions, SearchResultsNav and LibrarySearchResults.

use crate::{
    glass::{Glassy, Kind, glass},
    Menu, Readest,
    field::Typed, motion,
    theme::{self, Theme},
    ui::{self, Fades, Raised, icon},
};
use futures::{StreamExt, channel::mpsc};
use gpui::{Anchor, AnyElement, ClickEvent, Context, Div, Focusable, FontWeight, HighlightStyle, MouseButton, SharedString, Stateful, StyledText, Task, Window, div, prelude::*, px, relative};
use readest_core::{
    cfi,
    library::{Book, lock},
    reader::Ask,
    search::{self, Chapter, Found, MOST, MOST_OF_ONE, Mode, Query, Rules},
};
use std::{collections::HashSet, sync::Arc, time::Duration};

/// What a button of the bar over the page does.
pub type Step = Box<dyn Fn(&mut Readest, &mut Window, &mut Context<Readest>)>;

/// A search in the book that is open.
#[derive(Default)]
pub struct Finding {
    pub chapters: Arc<Vec<Chapter>>,
    // Time results by arrival so scrolling a virtualized list never replays the entrance.
    arrived: Vec<motion::Moment>,
    /// 0 to 1.
    pub progress: f32,
    pub problem: Option<String>,
    /// Ends the search when it is dropped.
    pub task: Option<Task<()>>,
    /// The result gone to last.
    at: usize,
    pub recent: Vec<String>,
}

impl Finding {
    pub fn count(&self) -> usize {
        self.chapters.iter().map(|c| c.found.len()).sum()
    }

    /// The number of a chapter's first result among all.
    pub fn first_of(&self, chapter: usize) -> usize {
        self.chapters[..chapter].iter().map(|c| c.found.len()).sum()
    }

    fn get(&self, mut i: usize) -> Option<(&Chapter, &Found)> {
        self.chapters.iter().find_map(|c| {
            let found = c.found.get(i).map(|f| (c, f));
            i = i.wrapping_sub(c.found.len());
            found.filter(|_| i > usize::MAX / 2)
        })
    }
}

struct Group {
    book: Arc<Book>,
    chapters: Vec<Chapter>,
    count: usize,
    more: bool,
}

/// A search in all books.
#[derive(Default)]
pub struct AllBooks {
    pub on: bool,
    pub rules: Rules,
    groups: Vec<Group>,
    open: HashSet<String>,
    /// Books that aren't on this device, and those that can't be read.
    away: usize,
    issues: Vec<(String, String)>,
    problem: Option<String>,
    now: String,
    progress: Option<f32>,
    stopped: bool,
    /// What the results are of.
    query: String,
    task: Option<Task<()>>,
    /// Whether what was searched for before is listed.
    pub recent: bool,
}

/// Letters of scripts that write words without spaces: one of them is a word.
fn is_word(c: char) -> bool {
    matches!(c, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}' | '\u{ac00}'..='\u{d7af}')
}

fn long_enough(text: &str, rules: &Rules) -> bool {
    let least = if rules.mode == Mode::Regex || text.chars().any(is_word) { 1 } else { 2 };
    text.chars().count() >= least
}

/// The excerpt of a result, with what was found in red. `most` letters are shown before it.
fn excerpt(found: &Found, most: usize, t: &Theme) -> StyledText {
    let letters = found.before.chars().count();
    let mut text = if letters > most { format!("…{}", found.before.chars().skip(letters - most).collect::<String>()) } else { found.before.clone() };
    let look = HighlightStyle { color: (!t.eink).then(|| theme::hsla(0xef4444)), font_weight: Some(if t.eink { FontWeight::BOLD } else { FontWeight::SEMIBOLD }), ..Default::default() };
    let mut marks = Vec::new();
    for (part, wanted) in &found.parts {
        let from = text.len();
        text += part;
        if *wanted {
            marks.push((from..text.len(), look));
        }
    }
    text += &found.after;
    StyledText::new(text).with_highlights(marks)
}

fn option(label: &'static str, on: bool, off: bool, t: &Theme) -> Stateful<Div> {
    let hover = t.base300;
    div()
        .id(label)
        .role(gpui::Role::MenuItem)
        .aria_label(label)
        .p_2()
        .flex()
        .items_center()
        .rounded_md().curved(10.)
        .map(|el| if off { el.opacity(0.4).cursor_not_allowed() } else { el.cursor_pointer().hover(move |s| s.bg(hover)) })
        .child(div().w(px(18.)).flex_none().when(on, |el| el.child(icon("MdCheck", 14., t.text))))
        .child(div().ml_2().whitespace_nowrap().child(label))
}

impl Readest {
    /// How this book is searched: it is kept with it.
    pub fn rules_of_book(&self) -> Rules {
        let Some(r) = &self.reader else { return Rules::default() };
        let open = lock(&self.library).open_book(&r.book.hash).ok();
        let kept = open.and_then(|o| serde_json::from_value::<Rules>(o.config().rest.get("searchConfig")?.clone()).ok());
        kept.unwrap_or_default()
    }

    /// The lines of the menu with the ways to search; `all` is for all books.
    fn render_ways(&self, all: bool, rules: Rules, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let line = |label: &'static str, on: bool, change: fn(&mut Rules), cx: &mut Context<Self>| {
            let rules = rules.clone();
            option(label, on, false, &t).on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                let mut rules = rules.clone();
                change(&mut rules);
                this.search_by(all, rules, window, cx);
            }))
        };
        let mode = rules.mode;
        fn to(rules: &mut Rules, mode: Mode) {
            (rules.mode, rules.match_whole_words) = (mode, mode == Mode::WholeWords);
        }
        let regex = mode == Mode::Regex;
        ui::menu(&t)
            .p_1()
            .rounded_lg().curved(14.)
            .border_1()
            .border_color(t.base200)
            .when(!all, |el| {
                el.child(line("Book", rules.scope != "section", |r| r.scope = "book".into(), cx))
                    .child(line("Chapter", rules.scope == "section", |r| r.scope = "section".into(), cx))
                    .child(ui::rule(&t))
            })
            .child(line("Contains", mode == Mode::Contains, |r| to(r, Mode::Contains), cx))
            .child(line("Whole Words", mode == Mode::WholeWords, |r| to(r, Mode::WholeWords), cx))
            .child(line("Regular Expression", regex, |r| to(r, Mode::Regex), cx))
            .child(line("Nearby Words", mode == Mode::NearbyWords, |r| to(r, Mode::NearbyWords), cx))
            .when(mode == Mode::NearbyWords, |el| {
                let counts = [5usize, 10, 20, 50].map(|n| {
                    let (rules, on) = (rules.clone(), rules.nearby_words == n);
                    div().id(("nearby", n)).px_2().py_1().rounded_md().text_xs().cursor_pointer().hover(move |s| s.bg(t.base300)).when(on, |el| el.bg(t.base300).font_weight(FontWeight::BOLD)).child(n.to_string())
                        .on_click(cx.listener(move |this, _, window, cx| this.search_by(all, Rules { nearby_words: n, ..rules.clone() }, window, cx)))
                });
                el.child(div().pl(px(34.)).pr_2().py_1().child(div().mb_1().text_xs().text_color(t.faint(0.7)).child("Within N words")).child(div().flex().gap_1().children(counts)))
            })
            .when(all, |el| el.child(line("Fuzzy", mode == Mode::Fuzzy, |r| to(r, Mode::Fuzzy), cx)))
            .child(ui::rule(&t))
            .child(line("Match Case", rules.match_case, |r| r.match_case = !r.match_case, cx))
            .child(if regex {
                option("Match Diacritics", false, true, &t).when(!all, |el| el.child(div().ml_2().flex_1().text_right().text_xs().text_color(t.faint(0.5)).child("Not for regex")))
            } else {
                line("Match Diacritics", rules.match_diacritics, |r| r.match_diacritics = !r.match_diacritics, cx)
            })
    }

    /// Searches by other rules from now on.
    fn search_by(&mut self, all: bool, rules: Rules, window: &mut Window, cx: &mut Context<Self>) {
        if rules.mode != Mode::NearbyWords || !all {
            self.menu = None;
        }
        if all {
            self.shelf.all.rules = rules;
            self.shelf.all.query.clear();
            return self.search_books(true, window, cx);
        }
        let Some(r) = &self.reader else { return };
        let text = r.side.field.read(cx).text().to_owned();
        let open = lock(&self.library).open_book(&r.book.hash).ok();
        if let Some(open) = open {
            open.config().rest.insert("searchConfig".into(), serde_json::to_value(&rules).unwrap_or_default());
            if let Err(e) = open.save() {
                self.say(e, true, cx);
            }
        }
        self.search(text, true, window, cx);
    }

    /// What the reader looked for before, the last first.
    fn recent(&self, of: &str) -> Vec<String> {
        lock(&self.library).recent(of)
    }

    fn remember(&mut self, of: &str, text: &str) {
        let text = text.trim();
        if text.is_empty() {
            return;
        }
        let mut all = self.recent(of);
        all.retain(|t| t != text);
        all.insert(0, text.to_owned());
        all.truncate(10);
        lock(&self.library).set_recent(of, all);
    }

    /// Looks for words in the book on another thread, once the typing pauses.
    pub fn search(&mut self, text: String, at_once: bool, window: &mut Window, cx: &mut Context<Self>) {
        let rules = self.rules_of_book();
        let Some(r) = &mut self.reader else { return };
        let recent = std::mem::take(&mut r.side.finding.recent);
        if r.side.finding.count() > 0 {
            r.ask(Ask::Results(Arc::default()));
        }
        r.side.finding = Finding { recent, ..Finding::default() };
        r.side.noted();
        if !long_enough(&text, &rules) {
            return;
        }
        let query = match Query::new(&text, &rules) {
            Ok(query) => query,
            Err(e) => {
                (r.side.finding.problem, r.side.finding.progress) = (Some(e), 1.);
                return;
            }
        };
        let (path, hash) = (r.path.clone(), r.book.hash.clone());
        let here = lock(&self.library).open_book(&hash).ok().and_then(|o| cfi::section(o.config().location.as_deref()?));
        let only = here.filter(|_| rules.scope == "section");
        r.side.finding.task = Some(cx.spawn_in(window, async move |this, cx| {
            if !at_once {
                cx.background_executor().timer(Duration::from_millis(500)).await;
            }
            let (sender, mut told) = mpsc::unbounded();
            let looking = cx.background_spawn(async move {
                // Ends when nothing listens any more.
                search::search(&path, &query, only, MOST, true, |chapter, progress| sender.unbounded_send((chapter, progress)).is_ok())
            });
            while let Some(first) = told.next().await {
                // All there are by now at once: a long book has many chapters.
                let mut some = vec![first];
                while let Ok(more) = told.try_recv() {
                    some.push(more);
                }
                let going = this.update(cx, |this, cx| {
                    if let Some(r) = &mut this.reader {
                        for (chapter, progress) in some {
                            r.side.finding.progress = (progress as f32).min(0.999);
                            if let Some(chapter) = chapter {
                                r.side.finding.arrived.push(motion::Moment::now());
                                Arc::make_mut(&mut r.side.finding.chapters).push(chapter);
                            }
                        }
                    }
                    cx.notify();
                });
                if going.is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(60)).await;
            }
            let result = looking.await;
            let _ = this.update(cx, |this, cx| {
                let Some(r) = &mut this.reader else { return };
                (r.side.finding.task, r.side.finding.progress) = (None, 1.);
                if result.is_err() {
                    r.side.finding.problem = Some("Search failed".into());
                }
                let all: Vec<_> = r.side.finding.chapters.iter().flat_map(|c| c.found.iter().map(|f| (c.section, f.marked()))).collect();
                if !all.is_empty() {
                    r.ask(Ask::Results(Arc::new(all)));
                    this.remember(&hash, &text);
                    this.recall();
                }
                cx.notify();
            });
        }));
    }

    /// Ends the search, and the marks it left.
    pub fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reader {
            if r.side.finding.count() > 0 {
                r.ask(Ask::Results(Arc::default()));
            }
            (r.side.searching, r.side.finding) = (false, Finding::default());
            r.side.field.update(cx, |f, cx| f.set("", cx));
            r.side.notes.find.update(cx, |f, cx| f.set("", cx));
            r.side.noted();
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn go_to_result(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let Some(spot) = r.side.finding.get(i).and_then(|f| f.1.spot.clone()) else { return };
        r.side.finding.at = i;
        self.go(Ask::Go(spot), cx);
    }

    /// Reads what was searched for in this book.
    pub fn recall(&mut self) {
        let Some(hash) = self.reader.as_ref().map(|r| r.book.hash.clone()) else { return };
        let recent = self.recent(&hash);
        if let Some(r) = &mut self.reader {
            r.side.finding.recent = recent;
        }
    }

    pub fn render_search_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let rules = self.rules_of_book();
        let hash = self.reader.as_ref().map(|r| r.book.hash.clone()).unwrap_or_default();
        let side = &self.reader.as_ref().expect("an open book").side;
        let typed = !side.field.read(cx).text().is_empty();
        let hint = match rules.mode {
            Mode::Regex => "Search with regex",
            Mode::NearbyWords => "Words to find near each other",
            _ => "Search...",
        };
        side.field.update(cx, |f, _| f.set_hint(hint));
        let menu: SharedString = "search options".into();
        let open = self.menu == Some(Menu::Choice(menu.clone()));
        let recent = Some(side.finding.recent.clone()).filter(|r| !r.is_empty() && !typed);
        div()
            .flex_none()
            .flex()
            .flex_col()
            .p_2()
            .child(
                div()
                    .h_8()
                    .pl_3()
                    .flex()
                    .items_center()
                    .rounded_lg().capsule()
                    .bg(t.base100)
                    .child(icon("FaSearch", 16., t.faint(0.5)))
                    .child(div().ml_3().flex_1().min_w_0().h_5().text_size(px(14.)).font_weight(FontWeight::LIGHT).child(side.field.clone()))
                    .when(typed, |el| {
                        el.child(ui::button("IoMdCloseCircle", 16., "Clear search", &t).on_click(cx.listener(|this, _, window, cx| this.search_for("", window, cx))))
                    })
                    .child(
                        div()
                            .relative()
                            .child(
                                div().id("Search Options").role(gpui::Role::Button).aria_label("Search Options").tooltip(ui::tip("Search Options", &t)).size_8().flex().items_center().justify_center().rounded_r_lg().cursor_pointer()
                                    .when(!t.eink, |el| el.bg(t.base300))
                                    .child(icon("FaChevronDown", 12., t.faint(0.5)))
                                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.menu = if open { None } else { Some(Menu::Choice(menu.clone())) };
                                        cx.notify();
                                    })),
                            )
                            .when(open, |el| el.child(ui::drop_down(Anchor::TopRight, self.render_ways(false, rules, cx)))),
                    ),
            )
            .children(side.finding.problem.clone().map(|p| div().px_2().pt_3().text_xs().text_color(t.error()).child(p)))
            .child(ui::at_times("recent searches", recent.map(|recent| {
                let terms = recent.into_iter().enumerate().map(|(i, term)| {
                    div().id(("recent", i)).flex_none().max_w(relative(0.6)).px_3().py(px(2.)).rounded_full().bg(t.base100).text_xs().text_color(t.faint(0.7)).cursor_pointer().hover(move |s| s.bg(t.base300.opacity(0.5))).truncate().child(term.clone())
                        .on_click(cx.listener(move |this, _, window, cx| this.search_for(&term, window, cx)))
                }).collect::<Vec<_>>();
                div().pt_3().flex().items_center().child(div().id("recents").flex_1().min_w_0().flex().gap(px(6.)).overflow_x_scroll().children(terms)).child(
                    ui::button("MdDeleteOutline", 16., "Clear search history", &t).h_6().on_click(cx.listener(move |this, _, _, cx| {
                        lock(&this.library).set_recent(&hash, Vec::new());
                        this.recall();
                        cx.notify();
                    })),
                )
            })))
    }

    /// A result in the sidebar.
    pub fn render_found(&self, chapter: usize, k: usize, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let finding = &r.side.finding;
        let Some(found) = finding.chapters.get(chapter).and_then(|c| c.found.get(k)) else { return div().into_any_element() };
        let i = finding.first_of(chapter) + k;
        let here = r.page.as_ref().and_then(|p| p.results).is_some_and(|(a, b)| (a..=b).contains(&i));
        let row = div()
            .id(("found", i))
            .my_1()
            .p_2()
            .rounded_lg()
            .bg(if here { t.base300 } else { t.base100 })
            .cursor_pointer()
            .hover(move |s| s.bg(t.base300))
            .font_weight(FontWeight::LIGHT)
            .child(div().line_clamp(3).text_ellipsis().child(excerpt(found, 20, &t)))
            .on_click(cx.listener(move |this, _, _, cx| this.go_to_result(i, cx)))
            .into_any_element();
        let (Some(&since), Some(speed)) = (finding.arrived.get(chapter), motion::redux()) else { return row };
        let part = move || motion::part(since, k.min(5) as f32 * 18. / speed, 180. / speed);
        if part() >= 1. { return row }
        ui::on_its_way(row, move |_| std::rc::Rc::new(move || {
            let t = part();
            let opacity = motion::curve(motion::EASE_OUT, t);
            (gpui::Motion { opacity, by: gpui::point(px(0.), px(6. * (1. - opacity))), ..Default::default() }, t < 1.)
        })).into_any_element()
    }

    /// The bar over the page with the way to the next result and the one before.
    pub fn render_results_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = self.reader.as_ref().filter(|r| !r.near())?;
        let (finding, page) = (&r.side.finding, r.page.as_ref()?);
        let count = finding.count();
        if count == 0 {
            return None;
        }
        // The page with results before this one, and after it.
        let (first, last) = page.results.unwrap_or((finding.at, finding.at));
        let step = |to: usize| -> Step { Box::new(move |this, _, cx| this.go_to_result(to, cx)) };
        let (before, after) = (first.checked_sub(1).map(step), Some(last + 1).filter(|&i| i < count).map(step));
        let chapter = finding.get(first).map(|f| f.0.label.clone()).unwrap_or_default();
        let title = format!("Search results for '{}'", r.side.field.read(cx).text());
        let list: Step = Box::new(|this, window, cx| this.show_search(window, cx));
        let close: Step = Box::new(|this, window, cx| this.close_search(window, cx));
        Some(self.steps_bar(title.into(), chapter, finding.progress, [("Previous Result", before), ("Next Result", after)], [("Show Search Results", list), ("Close Search", close)], cx))
    }

    /// The same bar for anything that has a list in the sidebar: how to go through it, back to it, and away.
    pub fn steps_bar(
        &self, title: SharedString, chapter: String, progress: f32, [before, after]: [(&'static str, Option<Step>); 2], [list, close]: [(&'static str, Step); 2], cx: &mut Context<Self>,
    ) -> AnyElement {
        let (t, s) = (self.theme, &self.settings);
        let fixed = self.reader.as_ref().is_some_and(|r| r.fixed);
        let line = if s.show_footer && !fixed { s.margin_bottom_px } else { 0. };
        let step = |name: &'static str, (label, to): (&'static str, Option<Step>), cx: &mut Context<Self>| {
            div()
                .id(label)
                .role(gpui::Role::Button)
                .aria_label(label)
                .tooltip(ui::tip(label, &t))
                .size_10()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(t.base200)
                .raised(&t, Styled::shadow_lg)
                .glassy(Kind::Button, &t)
                .fades_in(t, 150.)
                .map(|el| match to {
                    Some(to) => el.cursor_pointer().hover(move |s| s.bg(t.on_glass(Kind::Button).base300)).on_click(cx.listener(move |this, _, window, cx| to(this, window, cx))),
                    None => el.opacity(0.4),
                })
                .child(icon(name, ui::big(20.), t.text))
        };
        let plain = |name: &'static str, size: f32, (label, does): (&'static str, Step), cx: &mut Context<Self>| {
            div().id(label).role(gpui::Role::Button).aria_label(label).tooltip(ui::tip(label, &t)).size_8().flex_none().flex().items_center().justify_center().cursor_pointer().child(icon(name, ui::big(size), t.text))
                .on_click(cx.listener(move |this, _, window, cx| does(this, window, cx)))
        };
        let bar = div()
            .relative()
            .flex_1()
            .min_w_0()
            .flex()
            .items_center()
            .when(!self.slim, |el| el.gap_6())
            .overflow_hidden()
            .rounded_xl().capsule()
            .px_2()
            .py_1()
            .bg(t.base100)
            .raised(&t, Styled::shadow_lg)
            .glassy(Kind::Bar, &t)
            .child(ui::grows("found", progress, 300., div().absolute().top_0().bottom_0().left_0().bg(if glass(Kind::Bar, &t).is_some() { t.text.opacity(0.1) } else { t.base200 }), &t))
            .child(plain("IoIosList", 20., list, cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px_2()
                    .flex()
                    .flex_col()
                    .items_center()
                    .child(div().max_w_full().truncate().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).child(title))
                    .when(!chapter.is_empty() && (self.phone || !s.show_header), |el| el.child(div().max_w_full().truncate().text_xs().line_height(px(16.)).text_color(t.faint(0.7)).child(chapter))),
            )
            .child(plain("IoMdCloseCircle", 16., close, cx));
        div().absolute().left_0().right_0().bottom(px(line)).px_4().flex().justify_center().child(
            div().occlude().h(px(52.)).max_w(px(768.)).min_w_0().flex().items_center().gap_2().child(step("MdChevronLeft", before, cx)).child(bar).child(step("MdChevronRight", after, cx)),
        ).into_any_element()
    }

    /// Something was typed for the library, or Enter was pressed.
    pub fn typed_for_books(&mut self, typed: &Typed, window: &mut Window, cx: &mut Context<Self>) {
        match typed {
            Typed::Changed => {
                self.shelf.all.recent = true;
                if self.shelf.all.on { self.search_books(false, window, cx) } else { self.shelf.queried() }
            }
            Typed::Enter => {
                self.shelf.all.recent = false;
                if self.shelf.all.on {
                    self.search_books(true, window, cx);
                } else {
                    let text = self.shelf.text(cx);
                    self.remember("library-books", &text);
                }
            }
            Typed::Escape if self.shelf.all.recent => self.shelf.all.recent = false,
            Typed::Escape => {
                self.shelf.set_text("", cx);
                self.shelf.all.query.clear();
                self.shelf.all.task = None;
                self.focus.focus(window, cx);
            }
            Typed::Next(_) => {
                self.shelf.all.recent = false;
                self.focus.focus(window, cx);
            }
        }
        cx.notify();
    }

    /// Goes through the books that show, for words in them.
    fn search_books(&mut self, at_once: bool, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.shelf.text(cx).trim().to_owned();
        let all = &mut self.shelf.all;
        if text == all.query && !text.is_empty() {
            return;
        }
        (all.groups, all.open, all.away, all.issues, all.problem) = (Vec::new(), HashSet::new(), 0, Vec::new(), None);
        (all.now, all.progress, all.stopped, all.query, all.task) = (String::new(), None, false, text.clone(), None);
        cx.notify();
        if text.is_empty() {
            return;
        }
        let query = match Query::new(&text, &all.rules) {
            Ok(query) => Arc::new(query),
            Err(e) => return all.problem = Some(e),
        };
        all.progress = Some(0.);
        let scope = self.shelf.search_scope();
        let books: Vec<Arc<Book>> = if scope == Some(false) {
            lock(&self.library).on_shelf().cloned().collect()
        } else {
            // Switching from title search must not inherit its filtered rows.
            if scope == Some(true) {
                self.shelf.arrange(&self.library, &self.settings, cx);
            }
            let hashes = self.shelf.shown_books();
            let library = lock(&self.library);
            hashes.iter().filter_map(|h| library.book(h).cloned().map(Arc::new)).collect()
        };
        let paths: Vec<_> = {
            let library = lock(&self.library);
            books.iter().map(|b| library.book_path(b)).collect()
        };
        self.shelf.all.task = Some(cx.spawn_in(window, async move |this, cx| {
            if !at_once {
                cx.background_executor().timer(Duration::from_millis(250)).await;
            }
            let of = books.len() as f32;
            for (i, (book, path)) in books.into_iter().zip(paths).enumerate() {
                let there = book.downloaded_at.is_some() && path.is_file() && book.can_open();
                if this.update(cx, |this, cx| {
                    let all = &mut this.shelf.all;
                    (all.now, all.away) = (book.title.clone(), all.away + usize::from(!there));
                    cx.notify();
                }).is_err() {
                    return;
                }
                if !there {
                    continue;
                }
                let query = query.clone();
                let (sender, mut told) = mpsc::unbounded();
                let looking = cx.background_spawn(async move { search::search(&path, &query, None, MOST_OF_ONE, false, |chapter, progress| sender.unbounded_send((chapter, progress)).is_ok()) });
                while let Some(first) = told.next().await {
                    let mut some = vec![first];
                    while let Ok(more) = told.try_recv() {
                        some.push(more);
                    }
                    let going = this.update(cx, |this, cx| {
                        let all = &mut this.shelf.all;
                        for (chapter, progress) in some {
                            all.progress = Some((i as f32 + progress as f32) / of);
                            let Some(chapter) = chapter else { continue };
                            if all.groups.last().is_none_or(|g| g.book.hash != book.hash) {
                                all.groups.push(Group { book: book.clone(), chapters: Vec::new(), count: 0, more: false });
                            }
                            if let Some(group) = all.groups.last_mut() {
                                group.count += chapter.found.len();
                                group.chapters.push(chapter);
                            }
                        }
                        cx.notify();
                    });
                    if going.is_err() {
                        return;
                    }
                }
                let result = looking.await;
                let _ = this.update(cx, |this, _| match result {
                    Ok(more) => this.shelf.all.groups.iter_mut().filter(|g| g.book.hash == book.hash).for_each(|g| g.more = more),
                    Err(e) => this.shelf.all.issues.push((book.title.clone(), e)),
                });
            }
            let _ = this.update(cx, |this, cx| {
                let all = &mut this.shelf.all;
                (all.progress, all.task) = (None, None);
                if !all.groups.is_empty() {
                    this.remember("library", &text);
                }
                cx.notify();
            });
        }));
    }

    /// Between searching for books and in them.
    pub(crate) fn search_in_books(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        let all = &mut self.shelf.all;
        (all.on, all.recent, all.query, all.task) = (on, false, String::new(), None);
        self.shelf.queried();
        if on {
            self.search_books(true, window, cx);
        }
        cx.notify();
    }

    /// The glass at the start of the library's search field, which is also the switch to searching in the books.
    pub fn render_target(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let on = self.shelf.all.on;
        let label = if on { "Full Text Search" } else { "Search Books" };
        div().id("target").role(gpui::Role::Button).aria_label(label).tooltip(ui::tip(label, &t)).w_8().h_7().flex_none().flex().items_center().justify_center().rounded_full().cursor_pointer()
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .child(if on { icon("MdManageSearch", 20., t.faint(0.55)) } else { icon("FaSearch", 14., t.faint(0.55)) })
            .on_click(cx.listener(move |this, _, window, cx| this.search_in_books(!on, window, cx)))
    }

    /// The way from the books found by their names to what is in them.
    pub fn render_to_contents(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        div().flex().flex_none().justify_center().px_4().pb_2().child(
            div().id("contents").role(gpui::Role::Button).aria_label("Search in book contents").h_9().px_4().flex().items_center().gap_2().rounded_lg().capsule().border_1()
                .border_color(if t.eink { t.text } else { t.base200 }).bg(t.base100).text_color(t.faint(0.8)).text_size(px(14.)).font_weight(FontWeight::MEDIUM).cursor_pointer()
                .readest_hover(t, move |s| s.border_color(t.base300).bg(t.base300.opacity(0.4)).text_color(t.text)).fades_in(t, 150.)
                .child(icon("MdManageSearch", 20., t.faint(0.8))).child("Search in book contents")
                .on_click(cx.listener(|this, _, window, cx| this.search_in_books(true, window, cx))),
        )
    }

    pub fn render_all_options(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let menu: SharedString = "library search options".into();
        let open = self.menu == Some(Menu::Choice(menu.clone()));
        div()
            .relative()
            .child(
                div().id("Search Options").role(gpui::Role::Button).aria_label("Search Options").tooltip(ui::tip("Search Options", &t)).h_7().w_9().flex().items_center().justify_center().rounded_r_full().cursor_pointer()
                    .when(!t.eink, |el| el.bg(t.base300.opacity(0.7)))
                    .hover(move |s| s.bg(t.base300)).fades(t)
                    .child(icon("FaChevronDown", 12., t.faint(0.5)))
                    .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.menu = if open { None } else { Some(Menu::Choice(menu.clone())) };
                        cx.notify();
                    })),
            )
            .when(open, |el| el.child(ui::drop_down(Anchor::TopRight, self.render_ways(true, self.shelf.all.rules.clone(), cx))))
    }

    /// What was searched for before, under the field.
    pub fn render_recent(&self, window: &Window, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let t = self.theme;
        let on = self.shelf.all.on;
        if !self.shelf.all.recent || !self.shelf.field().focus_handle(cx).is_focused(window) {
            return None;
        }
        let of = if on { "library" } else { "library-books" };
        let typed = self.shelf.text(cx).trim().to_lowercase();
        let terms: Vec<String> = self.recent(of).into_iter().filter(|r| r.to_lowercase().contains(&typed)).collect();
        if terms.is_empty() {
            return None;
        }
        let lines = terms.into_iter().enumerate().map(|(i, term)| {
            let (gone, id) = (term.clone(), SharedString::from(term.clone()));
            let line = div()
                .min_h_11()
                .px_1()
                .flex()
                .items_center()
                .gap_1()
                .child(
                    div().id(("term", i)).min_h_11().flex_1().min_w_0().px_3().flex().items_center().gap_3().rounded_md().cursor_pointer().hover(move |s| s.bg(t.base200)).child(icon("MdHistory", 20., t.faint(0.6))).child(div().flex_1().min_w_0().truncate().child(term.clone()))
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.shelf.set_text(&term, cx);
                            this.typed_for_books(&Typed::Enter, window, cx);
                            this.shelf.queried();
                        })),
                )
                .child(
                    div().id(("forget", i)).role(gpui::Role::Button).aria_label("Remove from history").tooltip(ui::tip("Remove from history", &t)).size_11().flex_none().flex().items_center().justify_center().rounded_full().cursor_pointer().hover(move |s| s.bg(t.base200)).fades(t).child(icon("MdClose", 16., t.text))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let kept = this.recent(of).into_iter().filter(|r| *r != gone).collect();
                            lock(&this.library).set_recent(of, kept);
                            cx.notify();
                        })),
                );
            ui::moved_up(SharedString::from(format!("at {id}")), i as f32 * 44., ui::moves(id, ui::How::Goes, motion::MENU, line))
        });
        let card = div()
            .id("history")
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default())
            .w_full()
            .rounded_lg()
            .border_1()
            .border_color(t.base200)
            .bg(t.base100)
            .raised(&t, Styled::shadow_lg)
            .text_size(px(14.))
            .child(
                div().min_h_11().px_3().flex().items_center().justify_between().border_b_1().border_color(t.base200).child(div().font_weight(FontWeight::MEDIUM).child("Search history")).child(
                    div().id("Clear search history").role(gpui::Role::Button).aria_label("Clear search history").px_2().py_2().rounded_md().text_size(px(12.)).cursor_pointer().hover(move |s| s.bg(t.base200)).child("Clear All").on_click(cx.listener(move |this, _, _, cx| {
                        lock(&this.library).set_recent(of, Vec::new());
                        cx.notify();
                    })),
                ),
            )
            .child(div().id("terms").max_h(px(320.)).overflow_y_scroll().py_1().children(lines))
            .when(!on, |el| el.child(div().px_3().py_2().border_t_1().border_color(t.base200).text_size(px(12.)).text_color(t.faint(0.65)).child("Search by field: author:tolkien or tag:\"science fiction\"")));
        let high = px(if self.search_is_low() { 56. } else if crate::material::library(&t) { 52. } else { 36. });
        Some(gpui::deferred(div().absolute().map(|el| if self.search_is_low() { el.bottom(high) } else { el.top(high) }).left_0().right_0().child(ui::springs(motion::MENU, card))).with_priority(2))
    }

    /// Whether the results of a search in all books are in the place of the shelves.
    pub fn searches_books(&self) -> bool {
        self.shelf.all.on && !self.shelf.all.query.is_empty()
    }

    pub fn render_all_results(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let all = &self.shelf.all;
        let count: usize = all.groups.iter().map(|g| g.count).sum();
        let plural = |n: usize, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
        let status = div().h_6().flex().items_center().gap_2().text_xs().text_color(t.faint(0.6)).map(|el| {
            if all.task.is_some() {
                let text = if all.now.is_empty() { "Searching...".into() } else { format!("Searching {}", all.now) };
                el.child(div().flex_1().min_w_0().truncate().child(text)).child(ui::link("Cancel", t.faint(0.6)).flex_none().font_weight(FontWeight::MEDIUM).on_click(cx.listener(|this, _, _, cx| {
                    let all = &mut this.shelf.all;
                    (all.task, all.progress, all.stopped) = (None, None, true);
                    cx.notify();
                })))
            } else if all.stopped {
                el.child("Search stopped")
            } else if count > 0 {
                let more = all.groups.iter().any(|g| g.more);
                el.child(if more { format!("{count}+ results") } else { plural(count, "result") })
            } else {
                el
            }
        });
        let groups = all.groups.iter().map(|g| self.render_group_of_results(g, cx)).collect::<Vec<_>>();
        let nothing = all.task.is_none() && !all.stopped && count == 0 && all.issues.is_empty() && all.problem.is_none();
        let inside = div()
            .id("all-results")
            .size_full()
            .overflow_y_scroll()
            .px_6()
            .pb_3()
            .children(all.problem.clone().map(|p| div().mb_3().px_4().py_3().rounded_lg().bg(t.base300.opacity(0.4)).text_size(px(14.)).child(p)))
            .child(div().flex().flex_col().gap_3().children(groups))
            .when(all.away > 0, |el| el.child(div().mt_4().text_center().text_xs().text_color(t.faint(0.5)).child(format!("{} unavailable", plural(all.away, "book")))))
            .children(all.issues.iter().map(|(title, e)| div().mt_1().px_1().truncate().text_xs().text_color(t.faint(0.5)).child(format!("{title} · {e}"))))
            .when(nothing, |el| {
                el.child(
                    div().py(px(64.)).flex().flex_col().items_center().gap_1().child(div().text_size(px(14.)).font_weight(FontWeight::MEDIUM).text_color(t.faint(0.7)).child("No results found"))
                        .child(div().text_xs().text_color(t.faint(0.5)).child("Try a different term or search mode")),
                )
            });
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(all.progress.map(|p| div().absolute().top_0().left_0().h(px(2.)).w(relative(p)).bg(t.primary)))
            .child(div().px_6().pt_1().pb_3().child(status))
            .child(ui::scrolls(div().relative().flex_1().min_h_0(), inside))
    }

    fn render_group_of_results(&self, g: &Group, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let hash = g.book.hash.clone();
        let open = self.shelf.all.open.contains(&hash);
        let letter = g.book.title.trim().chars().next().map(String::from).unwrap_or_default();
        let cover = div().relative().h_10().w_7().flex_none().flex().items_center().justify_center().overflow_hidden().rounded_sm().bg(t.base200).text_size(px(10.)).font_weight(FontWeight::SEMIBOLD).text_color(t.faint(0.5)).child(letter)
            .children(self.shelf.covers.get(&hash).map(|p| crate::covers::picture(&p, 28., 40.).absolute().inset_0().size_full().object_fit(gpui::ObjectFit::Cover)));
        let head = div()
            .id(SharedString::from(format!("results of {hash}")))
            .role(gpui::Role::Button)
            .aria_label(format!("{}, {} results", g.book.title, g.count))
            .min_h(px(56.))
            .px_3()
            .py_2()
            .flex()
            .items_center()
            .gap_3()
            .rounded_xl()
            .cursor_pointer()
            .hover(move |s| s.bg(t.base200.opacity(0.6))).fades_in(t, 150.)
            .child(cover)
            .child(
                div().flex_1().min_w_0().child(div().truncate().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::MEDIUM).child(crate::ui::said(g.book.title.clone())))
                    .child(div().mt(px(2.)).truncate().text_xs().line_height(px(16.)).text_color(t.faint(0.55)).child(crate::ui::said(g.book.author.clone()))),
            )
            .child(div().flex_none().px_2().py(px(2.)).rounded_full().bg(t.base200).text_xs().text_color(t.faint(0.6)).child(format!("{}{}", g.count, if g.more { "+" } else { "" })))
            .child(ui::turns("fold", icon("FaChevronDown", 10., t.faint(0.4)), if open { 0.5 } else { 0. }, &t))
            .on_click(cx.listener({
                let hash = hash.clone();
                move |this, _, _, cx| {
                    if !this.shelf.all.open.remove(&hash) {
                        this.shelf.all.open.insert(hash.clone());
                    }
                    cx.notify();
                }
            }));
        let mut lines: Vec<AnyElement> = Vec::new();
        for (c, chapter) in g.chapters.iter().enumerate().filter(|_| open) {
            if !chapter.label.is_empty() {
                lines.push(div().px_4().pt(px(10.)).pb_1().truncate().text_size(px(11.)).font_weight(FontWeight::MEDIUM).text_color(t.faint(0.45)).child(chapter.label.to_uppercase()).into_any_element());
            }
            for (k, found) in chapter.found.iter().enumerate() {
                let (hash, section, range) = (hash.clone(), chapter.section, found.range.clone());
                lines.push(
                    div().id(SharedString::from(format!("{hash} {c} {k}"))).mx(px(6.)).px(px(10.)).py_2().rounded_lg().cursor_pointer().hover(move |s| s.bg(t.base200.opacity(0.6))).fades_in(t, 150.).text_size(px(14.)).line_height(px(22.)).text_color(t.faint(0.75)).child(div().line_clamp(3).text_ellipsis().child(excerpt(found, 60, &t)))
                        .on_click(cx.listener(move |this, _, window, cx| this.open_result(&hash, section, range.clone(), window, cx)))
                        .into_any_element(),
                );
            }
        }
        // ponytail: all lines of an open book are laid out, at most 500 of them.
        div().rounded_xl().border_1().border_color(t.base200).bg(t.base100).child(head)
            .child(ui::at_times(SharedString::from(format!("matches {hash}")), open.then(|| div().pb(px(6.)).children(lines))))
    }

    /// Opens a book at what was found in it.
    fn open_result(&mut self, hash: &str, section: usize, range: std::ops::Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let path = {
            let library = lock(&self.library);
            library.book(hash).map(|b| library.book_path(b))
        };
        let Some(path) = path else { return };
        let hash = hash.to_owned();
        let looking = cx.background_spawn(async move { search::spot_of(&path, section, range) });
        cx.spawn_in(window, async move |this, cx| {
            let spot = looking.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.open_book(&hash, window, cx);
                if let (Some(r), Some(spot)) = (this.reader.as_ref().filter(|r| r.book.hash == hash), spot) {
                    r.ask(Ask::Go(spot));
                }
                cx.notify();
            });
        })
        .detach();
    }
}
