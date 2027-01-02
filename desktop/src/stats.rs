//! Reading Statistics, as Readest shows them (components/stats).

use crate::{
    glass::Glassy, Menu, Readest,
    dialogs::{Dialog, language},
    lock,
    motion::{PAGE, WAY},
    theme,
    ui::{self, Fades, Raised, heading, icon, row},
};
use gpui::{AnyElement, ClickEvent, Context, Div, FontWeight, Hsla, PathBuilder, Role, SharedString, Stateful, Window, canvas, div, point, prelude::*, px, relative};
use jiff::civil::Date;
use readest_core::{
    fonts, quote,
    library::Book,
    stats::{Days, Pace, Range, Tongue, Total, between, change, day, long, streaks, today},
    sync::Do,
};
use std::{collections::HashSet, sync::Arc};

#[derive(Clone, PartialEq)]
enum Page {
    All,
    Calendar,
    Books,
    Speed,
    Book(Total),
}

struct Figures {
    days: Days<u64>,
    totals: Vec<Total>,
    tongues: Vec<Tongue>,
    /// Of the book looked at: its days, and how long a page of it took.
    book: (Days<u64>, Option<f64>),
    readings: Days<Vec<(String, u64)>>,
}

enum Asked {
    Delete(Vec<Total>),
    /// Which of these is to be kept.
    Keep(Vec<Total>, String),
    /// Which of these go into that one.
    Into(Total, Vec<Total>, HashSet<String>),
}

pub struct Showing {
    page: Page,
    have: Option<Arc<Figures>>,
    chart: (Range, Date, Option<usize>),
    year: i16,
    marked: Option<Date>,
    month: Date,
    day: Date,
    tongue: usize,
    pace: (Range, Date, Option<usize>),
    selecting: bool,
    checked: HashSet<String>,
    asked: Option<Asked>,
}

impl Page {
    /// How far in it is.
    fn deep(&self) -> u8 {
        match self {
            Self::All => 0,
            Self::Calendar | Self::Books | Self::Speed => 1,
            Self::Book(_) => 2,
        }
    }
}

/// What is turned through on a page, a week or a year of it: one comes after the other.
fn leaf(name: &str, at: impl std::fmt::Display, el: Div) -> AnyElement {
    ui::moves(SharedString::from(format!("{name} {at}")), ui::How::Leafs, PAGE, el)
}

fn number(n: f64) -> String {
    let digits = format!("{:.0}", n.abs());
    let mut out = if n < 0. { "-".to_owned() } else { String::new() };
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn time(seconds: u64) -> String {
    long(seconds / 60)
}

fn unit(of: &str) -> &'static str {
    if of == "characters" { "characters/min" } else { "words/min" }
}

fn pace(of: Option<f64>, u: &str) -> String {
    of.map_or("—".into(), |p| format!("{} {}", number(p), unit(u)))
}

/// `+3.5%`
fn percent(change: Option<f64>) -> String {
    let Some(c) = change else { return "—".into() };
    let text = format!("{:.1}", (c * 100.).abs());
    let text = text.strip_suffix(".0").unwrap_or(&text);
    let sign = if text == "0" { "" } else if c > 0. { "+" } else { "-" };
    format!("{sign}{text}%")
}

fn named(lang: &str) -> String {
    if lang.is_empty() { "Unknown".into() } else { language(lang) }
}

fn months_of(range: Range, start: Date) -> String {
    match range {
        Range::Year => start.year().to_string(),
        Range::Month => start.strftime("%B %Y").to_string(),
        Range::Week => {
            let end = range.from(start, 1).yesterday().unwrap_or(start);
            if start.year() != end.year() {
                format!("{} – {}", start.strftime("%b %-d, %Y"), end.strftime("%b %-d, %Y"))
            } else if start.month() != end.month() {
                format!("{} – {}", start.strftime("%b %-d"), end.strftime("%b %-d, %Y"))
            } else {
                format!("{} – {}, {}", start.strftime("%b %-d"), end.day(), end.year())
            }
        }
    }
}

/// Use the chart's calendar dates and totals. No book titles or account details
/// leave the library with a recap.
fn weekly_recap(start: Date, read: &[u64]) -> quote::Card {
    let days = read.iter().filter(|&&s| s > 0).count();
    let total = read.iter().sum::<u64>();
    let duration = if total < 60 { format!("{total}s") } else { time(total) };
    let unit = if days == 1 { "day" } else { "days" };
    quote::Card {
        text: format!("{duration} of reading\n{days} {unit} read"),
        title: "Weekly Reading Recap".into(),
        date: months_of(Range::Week, start),
        ..quote::Card::default()
    }
}

#[test]
fn weekly_recap_matches_the_displayed_week_across_new_year() {
    let start = Date::new(2024, 12, 29).unwrap();
    let card = weekly_recap(start, &[0, 3600, 0, 1800, 0, 0, 0]);
    assert_eq!(card.text, "1h 30m of reading\n2 days read");
    assert_eq!(card.date, "Dec 29, 2024 – Jan 4, 2025");
    assert_eq!(weekly_recap(start, &[0, 0, 45, 0, 0, 0, 0]).text, "45s of reading\n1 day read");
}

fn named_part(range: Range, date: Date) -> String {
    date.strftime(if range == Range::Year { "%B %Y" } else { "%a, %b %-d" }).to_string()
}

/// Below a bar: a letter for the day or month, or each week's first day.
fn under(range: Range, date: Date, i: usize) -> String {
    match range {
        Range::Week => date.strftime("%a").to_string()[..1].into(),
        Range::Year => date.strftime("%b").to_string()[..1].into(),
        Range::Month if i % 7 == 0 => date.day().to_string(),
        Range::Month => String::new(),
    }
}

/// On this dialog's ground a card shows by the line around it.
fn card(rows: impl IntoIterator<Item = AnyElement>, t: &theme::Theme) -> Div {
    ui::card(rows, t)
}

fn numeric() -> Div {
    div().flex_none()
}

impl Readest {
    /// Opens them, or those of one book.
    /// How wide its cards are: in the box, or on a phone's sheet.
    fn stats_room(&self) -> f32 {
        if self.slim { f32::from(self.room.width) - 32. } else { 560. - 48. }
    }

    pub fn open_stats(&mut self, book: Option<Total>, cx: &mut Context<Self>) {
        let now = today();
        self.stats = Some(Box::new(Showing {
            page: book.map_or(Page::All, Page::Book), have: None, chart: (Range::Week, now, None), year: now.year(), marked: None, month: now.first_of_month(), day: now, tongue: 0, pace: (Range::Month, now, None),
            selecting: false, checked: HashSet::new(), asked: None,
        }));
        self.dialog = Some(Dialog::Stats);
        self.stats_changed(cx);
        self.sync.ask(Do::Stats);
        cx.notify();
    }

    /// Reckons anew what is shown, if something is.
    pub fn stats_changed(&mut self, cx: &mut Context<Self>) {
        let all = lock(&self.library).stats.clone();
        if let Some(d) = &self.details {
            let hash = d.book.hash.clone();
            self.total = lock(&all).totals().into_iter().find(|t| t.hash == hash);
        }
        let Some(s) = &self.stats else { return cx.notify() };
        let (page, month) = (s.page.clone(), s.month);
        let figures = cx.background_spawn(async move {
            let mut all = lock(&all);
            let book = if let Page::Book(b) = &page { (all.days(Some(&b.hash)), all.a_page(&b.hash)) } else { Default::default() };
            Figures { days: all.days(None), totals: all.totals(), tongues: all.tongues(), book, readings: all.readings(month) }
        });
        cx.spawn(async move |this, cx| {
            let figures = figures.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(s) = &mut this.stats {
                    s.have = Some(Arc::new(figures));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn stats_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if let Some(s) = &mut self.stats {
            WAY.set(if page.deep() < s.page.deep() { -2. } else { 2. });
            (s.page, s.selecting) = (page.clone(), false);
            s.checked.clear();
            if let Page::Book(b) = &page {
                (s.year, s.marked) = (day(b.last).year(), None);
            }
        }
        if matches!(page, Page::Book(_) | Page::Calendar) {
            self.stats_changed(cx);
        }
        cx.notify();
    }

    /// Back from a page of it. False if it is at its first.
    pub fn stats_back(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(s) = &mut self.stats else { return false };
        if s.asked.take().is_some() {
            return true;
        }
        let to = match s.page {
            Page::All => return false,
            Page::Book(_) => Page::Books,
            _ => Page::All,
        };
        self.stats_page(to, cx);
        true
    }

    /// A button that changes what is shown.
    fn on_stats(&self, el: Stateful<Div>, cx: &mut Context<Self>, does: impl Fn(&mut Showing) + 'static) -> Stateful<Div> {
        el.cursor_pointer().on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
            if let Some(s) = &mut this.stats {
                does(s);
            }
            cx.stop_propagation();
            cx.notify();
        }))
    }

    pub fn render_stats(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let Some(s) = &self.stats else { return div().into_any_element() };
        let high = f32::from(window.viewport_size().height) * 0.85;
        let none = |text: &'static str| div().w_full().py_10().flex().justify_center().text_color(t.faint(0.7)).child(text).into_any_element();
        let body = match (&s.have, &s.page) {
            (None, _) => div().into_any_element(),
            (Some(f), Page::All) => self.stats_all(s, f, cx),
            (Some(f), Page::Calendar) => self.stats_calendar(s, f, cx),
            (Some(f), Page::Books) if f.totals.is_empty() => div().child(self.stats_trail("Reading Statistics", "Statistics by Book".into(), "Each book’s reading time, most recently read first".into(), None, cx)).child(none("No reading statistics yet")).into_any_element(),
            (Some(f), Page::Books) => self.stats_books(s, f, cx),
            (Some(f), Page::Speed) => self.stats_speed(s, f, cx),
            (Some(f), Page::Book(b)) => self.stats_book(s, f, b, cx),
        };
        let id = match &s.page {
            Page::All => "stats".to_owned(),
            Page::Book(b) => format!("stats {}", b.hash),
            Page::Calendar => "stats calendar".into(),
            Page::Books => "stats books".into(),
            Page::Speed => "stats speed".into(),
        };
        let asked = s.asked.as_ref().map(|a| self.stats_ask(a, high, cx));
        let deep = s.page != Page::All;
        let bar = div().h_12().flex_none().px_3().flex().items_center()
            .child(div().size_6().when(deep, |el| {
                el.child(ui::moves("to the last", ui::How::Fades, PAGE, ui::round("MdArrowBackIosNew", 24., 14., "Back", &t).on_click(cx.listener(|this, _, _, cx| {
                    this.stats_back(cx);
                }))))
            }))
            .child(div().flex_1().text_center().font_weight(FontWeight::BOLD).child("Reading Statistics"))
            .child(ui::round("MdClose", 24., 16., "Close", &t).on_click(cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                cx.notify();
            })));
        if self.slim {
            let id = SharedString::from(id);
            let body = ui::moves(id.clone(), ui::How::Turns, PAGE, ui::scrolls(div().my_2().flex_1().min_h_0(), div().id(id).size_full().px_4().child(body)));
            let head = self.sheet_head("Reading Statistics", 1., cx).when(deep, |el| {
                // Over the way out, there is one page to go back first.
                el.child(ui::moves("to the last", ui::How::Fades, PAGE, div().absolute().left_2().bg(t.base100).child(self.sheet_back("Back", 32., cx, |this, _, cx| { this.stats_back(cx); }))))
            });
            return self.sheet_dialog(1., t.base100, div().relative().flex_1().min_h_0().flex().flex_col().child(head).child(body).children(asked), cx);
        }
        let id = SharedString::from(id);
        let inside = div().id(id.clone()).px_6().child(body);
        let inside = ui::dialog_box(560., &t).relative().h(px(high)).child(bar).child(ui::moves(id, ui::How::Turns, PAGE, ui::scrolls(div().flex_1(), inside))).children(asked);
        self.placed(1., self.shade(cx), inside)
    }

    fn stats_trail(&self, from: &'static str, title: SharedString, about: SharedString, right: Option<AnyElement>, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        div().mb_6().px_4()
            .child(
                div().mb(px(6.)).w_full().flex().items_center().justify_between().gap_2()
                    .child(
                        div().min_w_0().flex_1().flex().items_center().gap_2().text_size(px(18.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD)
                            .child(div().id("back").role(Role::Button).aria_label(from).flex_none().cursor_pointer().readest_hover(t, move |s| s.text_color(t.primary)).fades_in(t, 150.).child(from).on_click(cx.listener(|this, _, _, cx| {
                                this.stats_back(cx);
                            })))
                            .child(icon("MdChevronRight", 20., t.faint(0.4)))
                            .child(div().min_w_0().truncate().text_color(t.faint(0.7)).child(title)),
                    )
                    .children(right),
            )
            .when(!about.is_empty(), |el| el.child(div().text_color(t.faint(0.7)).line_height(px(22.75)).child(about)))
    }

    /// The week, month or year, with a way to those before and after.
    fn stats_turn(&self, label: String, back: Option<Date>, on: Option<Date>, names: [&'static str; 2], cx: &mut Context<Self>, go: fn(&mut Showing, Date)) -> Div {
        let t = self.theme;
        let turn = |name: &'static str, tip: &'static str, to: Option<Date>, cx: &mut Context<Self>| {
            let el = ui::button(name, 20., tip, &t).rounded_full().size_8().p_0();
            match to {
                Some(to) => self.on_stats(el, cx, move |s| {
                    WAY.set(if name == "MdChevronLeft" { -1. } else { 1. });
                    go(s, to)
                }),
                None => el.opacity(0.3).cursor_default(),
            }
        };
        div().flex().items_center().justify_between()
            .child(div().font_weight(FontWeight::MEDIUM).child(label))
            .child(div().flex().items_center().gap_1().child(turn("MdChevronLeft", names[0], back, cx)).child(turn("MdChevronRight", names[1], on, cx)))
    }

    fn stats_ranges(&self, now: Range, cx: &mut Context<Self>, set: fn(&mut Showing, Range)) -> Div {
        let t = self.theme;
        ui::joins(div().w_full().flex().rounded_lg().p(px(2.)).bg(t.base200).lined(&t), &t).children([(0, Range::Week, "Week"), (1, Range::Month, "Month"), (2, Range::Year, "Year")].map(|(i, range, label)| {
            let on = range == now;
            let el = div().id(label).role(Role::RadioButton).aria_label(label).flex_1().flex().justify_center().rounded_md().capsule().px_3().py_1().text_sm().font_weight(FontWeight::MEDIUM).child(label)
                .map(|el| if on { el.bg(if t.dark { t.base300 } else { t.base100 }).raised(&t, Styled::shadow_xs) } else { el.text_color(t.faint(0.7)).readest_hover(t, move |s| s.text_color(t.text)) }).fades_in(t, 150.);
            self.on_stats(ui::joined(el, (i, 3), on, &t), cx, move |s| if !on {
                WAY.set(if range == Range::Week || now == Range::Year { -1. } else { 1. });
                set(s, range)
            })
        }))
    }

    fn stats_all(&self, s: &Showing, f: &Figures, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let now = today();
        let plain = |label: &'static str, value: String| row(label, numeric().child(value));
        let days = |n: u32| format!("{n} days");
        let speeds = |all: Vec<(&str, &str, Option<f64>)>| {
            let all: Vec<_> = all.into_iter().filter(|a| a.2.is_some_and(|p| p > 0.)).collect();
            let named_ones = all.iter().any(|a| !a.0.is_empty());
            div().flex_none().flex().flex_col().items_end().gap_1().py_3().when(all.is_empty(), |el| el.child("—")).children(all.into_iter().map(|(lang, unit, p)| {
                div().flex().gap_2().when(named_ones, |el| el.child(div().text_color(t.faint(0.7)).child(named(lang)))).child(pace(p, unit))
            }).collect::<Vec<_>>())
        };
        let (current, longest) = streaks(&f.days, now);
        let leads = |name: &'static str, title: &'static str, to: Page, cx: &mut Context<Self>| self.stats_lead(Some(name), title.into(), None, cx, move |this, cx| this.stats_page(to.clone(), cx));
        let all: u64 = f.days.values().sum();
        div().pb_6()
            .child(heading("Reading Time", &t).mt_0())
            .child(card([div().w_full().py_4().child(self.stats_chart(s, &f.days, cx)).into_any_element()], &t))
            .child(heading("Activity", &t))
            .child(card([div().w_full().py_4().child(self.stats_map(s, &f.days, cx)).into_any_element(), leads("MdCalendarMonth", "Reading Calendar", Page::Calendar, cx)], &t))
            .when(!f.tongues.is_empty(), |el| {
                let details = div().id("Details").role(Role::Button).aria_label("Details").cursor_pointer().flex().items_center().text_size(px(11.2)).text_color(t.faint(0.7)).readest_hover(t, move |s| s.text_color(t.text)).fades_in(t, 150.).child("Details").child(icon("MdChevronRight", 16., t.faint(0.7)))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(s) = &mut this.stats {
                            s.tongue = 0;
                        }
                        this.stats_page(Page::Speed, cx);
                    }));
                el.child(div().flex().items_center().justify_between().child(heading("Reading Speed", &t)).child(details.mt_4()))
                    .child(card(f.tongues.iter().enumerate().map(|(i, of)| self.stats_tongue(i, of, cx)).collect::<Vec<_>>(), &t))
            })
            .child(heading("Overview", &t))
            .child(card([
                plain("Today", time(f.days.get(&now).copied().unwrap_or(0))),
                row("Reading Speed Today", speeds(f.tongues.iter().filter_map(|o| Some((&*o.lang, &*o.unit, o.days.get(&now)?.a_minute()))).collect())),
                plain("Current Streak", days(current)),
                plain("Longest Streak", days(longest)),
            ], &t))
            .child(heading("All Time", &t))
            .child(card([
                plain("Reading Time", time(all)),
                row("Reading Speed", speeds(f.tongues.iter().map(|o| (&*o.lang, &*o.unit, o.all.a_minute())).collect())),
                plain("Books", number(f.totals.len() as f64)),
                plain("Pages", number(f.totals.iter().map(|t| t.pages).sum::<usize>() as f64)),
                leads("MdMenuBook", "Statistics by Book", Page::Books, cx),
            ], &t))
            .into_any_element()
    }

    fn stats_lead(&self, name: Option<&'static str>, title: SharedString, about: Option<String>, cx: &mut Context<Self>, does: impl Fn(&mut Self, &mut Context<Self>) + 'static) -> AnyElement {
        let t = self.theme;
        div().id(title.clone()).role(Role::Button).aria_label(title.clone()).w_full().py(px(if about.is_some() { 8. } else { 10. })).flex().items_center().gap_3().cursor_pointer()
            .children(name.map(|n| div().size_9().flex_none().rounded_full().bg(t.base200).flex().items_center().justify_center().child(icon(n, 20., t.faint(0.7)))))
            .child(div().flex_1().min_w_0().child(div().truncate().child(title)).children(about.map(|a| div().truncate().text_size(px(11.9)).line_height(px(17.)).text_color(t.faint(0.65)).child(a))))
            .child(icon("MdChevronRight", 20., t.faint(0.5)))
            .on_click(cx.listener(move |this, _, _, cx| does(this, cx)))
            .into_any_element()
    }

    fn save_weekly_recap(&mut self, start: Date, card: quote::Card, cx: &mut Context<Self>) {
        let settings = self.settings.clone();
        let image = cx.background_spawn(async move {
            let looks = quote::Looks {
                layout: "centered".into(), shape: "square".into(), colors: quote::COLORS[0].1,
                family: readest_core::style::family_of(&settings, false), info: true, code: false,
            };
            let (image, cut) = quote::draw(&card, &looks, &fonts::of(&settings));
            if cut { None } else { quote::png(&image) }
        });
        cx.spawn(async move |this, cx| {
            let png = image.await;
            let _ = this.update(cx, |this, cx| {
                let Some(png) = png else { return this.say("Could not create the weekly recap", true, cx) };
                let name = format!("Readest-week-{start}.png");
                if crate::phone() {
                    this.share_picture(Arc::new(png), "png", name, cx);
                } else {
                    this.save_picture(Arc::new(png), "png", name, cx);
                }
            });
        }).detach();
    }

    fn stats_chart(&self, s: &Showing, days: &Days<u64>, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let now = today();
        let (range, period, selected) = s.chart;
        let parts = range.parts(period);
        let (start, end) = (range.from(period, 0), range.from(period, 1));
        let current = end > now;
        let first = days.keys().next().copied().unwrap_or(now).min(now);
        let read: Vec<u64> = parts.iter().map(|p| days.range(p.0..p.1).filter(|d| *d.0 <= now).map(|d| d.1).sum()).collect();
        let last = parts.iter().filter(|p| p.0 <= now).count().max(1) - 1;
        let to = if current { now.tomorrow().unwrap_or(now) } else { end };
        let count = (to - start).get_days().max(1) as u64;
        let (total, most) = (read.iter().sum::<u64>(), read.iter().copied().max().unwrap_or(0).max(60));
        let names = match range { Range::Week => ["Previous Week", "Next Week"], Range::Month => ["Previous Month", "Next Month"], Range::Year => ["Previous Year", "Next Year"] };
        let gap = 4.;
        let bars = parts.iter().zip(&read).enumerate().map(|(i, (p, &seconds))| {
            let on = selected == Some(i);
            let high = if seconds > 0 { (seconds as f32 / most as f32).max(0.02) } else { 0. };
            let bar = div().w_full().max_w(px(40.)).h(relative(high)).rounded_t(px(2.)).bg(if on { t.text } else { t.faint(0.55) }).when(!on, |el| el.group_hover("bar", move |s| s.bg(t.faint(0.8))));
            let el = div().id(("bar", i)).group("bar").h_full().flex_1().min_w_0().flex().items_end().justify_center().child(bar);
            if i > last {
                return el;
            }
            let el = el.tooltip(ui::tip(format!("{} · {}", named_part(range, p.0), time(seconds)), &t));
            self.on_stats(el, cx, move |s| s.chart.2 = if on { None } else { Some(i) })
        }).collect::<Vec<_>>();
        let (big, small) = match selected {
            Some(i) => (read[i], named_part(range, parts[i].0)),
            None => (total, format!("Daily average {}", time(total / count))),
        };
        div().flex().flex_col().gap_4()
            .child(self.stats_ranges(range, cx, |s, r| s.chart = (r, today(), None)))
            .child(self.stats_turn(months_of(range, start), (start > first).then(|| range.from(start, -1)), (!current).then_some(end), names, cx, |s, to| (s.chart.1, s.chart.2) = (to, None)))
            .child(leaf("read", format!("{range:?} {start}"), div().flex().flex_col().gap_4().child(div().child(div().text_size(px(24.)).line_height(px(32.)).font_weight(FontWeight::SEMIBOLD).child(time(big))).child(div().text_size(px(11.9)).text_color(t.faint(0.7)).child(small)))
            .child(
                div()
                    .child(div().h_32().flex().items_end().gap(px(gap)).border_b_1().border_color(t.base300).children(bars))
                    .child(div().mt_1().flex().gap(px(gap)).text_size(px(10.5)).line_height(px(15.)).text_color(t.faint(0.7)).children(parts.iter().enumerate().map(|(i, p)| div().flex_1().min_w_0().flex().justify_center().whitespace_nowrap().child(under(range, p.0, i))).collect::<Vec<_>>())),
            )))
            .when(range == Range::Week && total > 0, |el| {
                let label = if crate::phone() { "Share Weekly Recap" } else { "Save Weekly Recap as Image" };
                el.child(ui::link(label, t.primary).on_click(cx.listener(move |this, _, _, cx| {
                    this.save_weekly_recap(start, weekly_recap(start, &read), cx);
                })))
            })
    }

    /// A year's days, each as dark as it was read long.
    fn stats_map(&self, s: &Showing, days: &Days<u64>, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let now = today();
        let first = days.keys().next().map_or(now.year(), |d| d.year()).min(now.year());
        let mut long_ones: Vec<u64> = days.iter().filter(|d| d.0.year() == s.year && *d.1 > 0).map(|d| *d.1).collect();
        let total: u64 = long_ones.iter().sum();
        long_ones.sort();
        let quarter = [0.25, 0.5, 0.75].map(|q| long_ones.get((q * long_ones.len() as f32) as usize).copied().unwrap_or(0));
        let shades: [Hsla; 5] = [t.base200, t.faint(0.2), t.faint(0.4), t.faint(0.65), t.text];
        let shade = |seconds: u64| shades[if seconds == 0 { 0 } else { 1 + quarter.iter().filter(|q| seconds >= **q).count() }];
        let cell = ((self.stats_room() - 34. - 27. * 3.) / 28.).floor();
        let step = cell + 3.;
        let half = |from: i8, cx: &mut Context<Self>| {
            let start = jiff::civil::date(s.year, from, 1);
            let blank = start.weekday().to_sunday_zero_offset() as usize;
            let all: Vec<Date> = start.series(jiff::Span::new().days(1)).take_while(|d| d.month() < from + 6 && d.year() == s.year).collect();
            let place = |i: usize| ((i + blank) / 7, (i + blank) % 7);
            let names = all.iter().enumerate().filter(|d| d.1.day() == 1).map(|(i, d)| div().absolute().left(px(place(i).0 as f32 * step)).whitespace_nowrap().child(d.strftime("%b").to_string())).collect::<Vec<_>>();
            let squares = all.iter().enumerate().map(|(i, &d)| {
                let (x, y) = place(i);
                let seconds = days.get(&d).copied().unwrap_or(0);
                let on = s.marked == Some(d);
                let el = div().id(("day", d.day_of_year() as usize)).absolute().left(px(x as f32 * step)).top(px(y as f32 * step)).size(px(cell)).rounded(px(2.)).bg(shade(seconds)).when(d > now, |el| el.opacity(0.4))
                    .when(on, |el| el.border_1().border_color(t.text)).when(!on, |el| el.hover(move |s| s.border_1().border_color(t.faint(0.4)))).fades_in(t, 150.)
                    .tooltip(ui::tip(format!("{} · {}", d.strftime("%a, %b %-d"), time(seconds)), &t));
                self.on_stats(el, cx, move |s| s.marked = if on { None } else { Some(d) })
            }).collect::<Vec<_>>();
            div().flex().flex_col().gap_1().child(div().relative().h(px(15.)).text_size(px(10.5)).line_height(px(15.)).text_color(t.faint(0.7)).children(names)).child(div().relative().h(px(7. * step - 3.)).children(squares))
        };
        let year = |y: i16| jiff::civil::date(y, 1, 1);
        let says = match s.marked {
            Some(d) => format!("{} · {}", d.strftime("%a, %b %-d"), time(days.get(&d).copied().unwrap_or(0))),
            None => format!("{} in {}", time(total), s.year),
        };
        div().flex().flex_col().gap_3()
            .child(self.stats_turn(s.year.to_string(), (s.year > first).then(|| year(s.year - 1)), (s.year < now.year()).then(|| year(s.year + 1)), ["Previous Year", "Next Year"], cx, |s, to| (s.year, s.marked) = (to.year(), None)))
            .child(leaf("map", s.year, div().flex().flex_col().gap_3().child(half(1, cx)).child(half(7, cx))))
            .child(
                div().flex().items_center().justify_between().gap_2().text_size(px(11.9)).text_color(t.faint(0.7)).child(div().min_w_0().truncate().child(says)).child(
                    div().flex_none().flex().items_center().gap_1().text_size(px(10.1)).child("Less").children(shades.map(|c| div().size(px(10.)).rounded(px(2.)).bg(c))).child("More"),
                ),
            )
    }

    fn stats_tongue(&self, i: usize, of: &Tongue, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let now = today();
        let (month, week) = (Range::Month.from(now, 0), Range::Week.from(now, 0));
        let by = change(between(&of.days, month, Range::Month.from(month, 1)), between(&of.days, Range::Month.from(month, -1), month));
        let trend: Vec<Option<f64>> = (0..12).map(|i| {
            let from = Range::Week.from(week, i - 11);
            between(&of.days, from, Range::Week.from(from, 1)).a_minute()
        }).collect();
        div().id(("tongue", i)).role(Role::Button).aria_label(named(&of.lang)).w_full().py(px(6.)).flex().items_center().gap_3().cursor_pointer()
            .child(div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::MEDIUM).child(named(&of.lang))).children(by.map(|b| div().text_size(px(11.2)).text_color(t.faint(0.7)).child(format!("{} this month", percent(Some(b)))))))
            .child(div().flex_none().flex().flex_col().items_end().child(div().font_weight(FontWeight::MEDIUM).child(of.all.a_minute().map_or("—".into(), number))).child(div().text_size(px(11.2)).line_height(px(14.)).text_color(t.faint(0.7)).child(unit(&of.unit))))
            .child(div().flex_none().w(px(56.)).h_7().child(sparkline(trend, t.faint(0.8), t.text)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(s) = &mut this.stats {
                    (s.tongue, s.pace) = (i, (Range::Month, today(), None));
                }
                this.stats_page(Page::Speed, cx);
            }))
            .into_any_element()
    }

    fn stats_speed(&self, s: &Showing, f: &Figures, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let head = self.stats_trail("Reading Statistics", "Reading Speed".into(), "How fast you read in each language, and how it changes over time".into(), None, cx);
        let Some(of) = f.tongues.get(s.tongue).or(f.tongues.first()) else { return head.into_any_element() };
        let now = today();
        let options = f.tongues.iter().enumerate().map(|(i, o)| (SharedString::from(i.to_string()), SharedString::from(if o.lang.is_empty() { format!("Unknown · {}", unit(&o.unit)) } else { named(&o.lang) }))).collect();
        let pick = self.value(true, "Language", &s.tongue.to_string(), options, cx, |this, v, _| {
            if let Some(s) = &mut this.stats {
                (s.tongue, s.pace) = (v.parse().unwrap_or(0), (Range::Month, today(), None));
            }
        });
        let of_range = |r: Range| pace(between(&of.days, r.from(now, 0), r.from(now, 1)).a_minute(), &of.unit);
        let mut months: Days<Pace> = Days::new();
        for (day, p) in &of.days {
            let m = months.entry(day.first_of_month()).or_default();
            (m.count, m.ms) = (m.count + p.count, m.ms + p.ms);
        }
        let best = months.values().filter_map(|p| p.a_minute()).max_by(f64::total_cmp);
        let plain = |label: &'static str, value: String| row(label, numeric().child(value));
        div().pb_6().child(head)
            .child(card([row("Language", pick)], &t))
            .child(div().h_6())
            .child(card([div().w_full().py_4().child(self.stats_paces(s, of, cx)).into_any_element()], &t))
            .child(heading("Overview", &t))
            .child(card([
                plain("Today", pace(of.days.get(&now).and_then(|p| p.a_minute()), &of.unit)), plain("This Week", of_range(Range::Week)), plain("This Month", of_range(Range::Month)), plain("Highest Monthly Average", pace(best, &of.unit)),
            ], &t))
            .child(heading("Reading Speed by Book", &t))
            .child(card(of.books.iter().map(|(hash, p)| {
                let (title, authors) = f.totals.iter().find(|t| t.hash == *hash).map(|t| (t.title.clone(), t.authors.clone())).unwrap_or_default();
                row_about(title, authors, numeric().child(pace(p.a_minute(), &of.unit)), &t)
            }).collect::<Vec<_>>(), &t))
            .into_any_element()
    }

    fn stats_paces(&self, s: &Showing, of: &Tongue, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let now = today();
        let (range, period, selected) = s.pace;
        let parts = range.parts(period);
        let (start, end) = (range.from(period, 0), range.from(period, 1));
        let paces: Vec<Option<f64>> = parts.iter().map(|p| between(&of.days, p.0, p.1).a_minute()).collect();
        let measured: Vec<usize> = (0..parts.len()).filter(|&i| paces[i].is_some()).collect();
        let shown = selected.or(measured.last().copied());
        let first = of.days.keys().next().copied().unwrap_or(now).min(now);
        let total = between(&of.days, start, end);
        let by = change(total, between(&of.days, range.from(start, -1), start));
        let scale = scale(&measured.iter().filter_map(|&i| paces[i]).collect::<Vec<_>>());
        let names = match range { Range::Week => ["Previous Week", "Next Week"], Range::Month => ["Previous Month", "Next Month"], Range::Year => ["Previous Year", "Next Year"] };
        let small = |text: &'static str| div().text_size(px(11.9)).text_color(t.faint(0.7)).child(text);
        let big = |text: String| div().text_size(px(24.)).line_height(px(32.)).font_weight(FontWeight::SEMIBOLD).child(text);
        let average = total.a_minute();
        let y = |v: f64| scale.as_ref().map_or(0., |s| (1. - (v - s.0) / (s.1 - s.0)) as f32);
        let ticks = scale.as_ref().map(|s| s.2.clone()).unwrap_or_default();
        let count = parts.len() as f32;
        let points: Vec<(f32, f32)> = measured.iter().filter_map(|&i| Some(((i as f32 + 0.5) / count, y(paces[i]?)))).collect();
        let (fill, line) = (t.faint(0.1), t.faint(0.8));
        let eink = t.eink;
        let drawn = canvas(|_, _, _| (), move |b, _, window, _| {
            let at = |p: &(f32, f32)| point(b.origin.x + b.size.width * p.0, b.origin.y + b.size.height * p.1);
            let (Some(a), Some(z)) = (points.first(), points.last()) else { return };
            if points.len() < 2 {
                return;
            }
            if !eink {
                let mut path = PathBuilder::fill();
                path.move_to(at(&(a.0, 1.)));
                points.iter().for_each(|p| path.line_to(at(p)));
                path.line_to(at(&(z.0, 1.)));
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, fill);
                }
            }
            let mut path = PathBuilder::stroke(px(2.));
            path.move_to(at(a));
            points[1..].iter().for_each(|p| path.line_to(at(p)));
            if let Ok(path) = path.build() {
                window.paint_path(path, line);
            }
        });
        let dots = measured.iter().filter_map(|&i| {
            let on = shown == Some(i);
            let across = if on { 12. } else { 8. };
            Some(div().absolute().left(relative((i as f32 + 0.5) / count)).top(relative(y(paces[i]?))).ml(px(-across / 2.)).mt(px(-across / 2.)).size(px(across)).rounded_full().border_2().border_color(t.text).bg(if on { t.text } else { t.base100 }))
        }).collect::<Vec<_>>();
        let columns = parts.iter().enumerate().map(|(i, p)| {
            let el = div().id(("pace", i)).h_full().flex_1().min_w_0();
            match paces[i] {
                Some(v) => self.on_stats(el.tooltip(ui::tip(format!("{} · {}", named_part(range, p.0), pace(Some(v), &of.unit)), &t)), cx, move |s| s.pace.2 = Some(i)),
                None => el,
            }
        }).collect::<Vec<_>>();
        let two = |a: &'static str, b: String| div().flex().justify_between().gap_3().child(div().text_color(t.faint(0.7)).child(a)).child(b);
        div().flex().flex_col().gap_4()
            .child(self.stats_ranges(range, cx, |s, r| s.pace = (r, today(), None)))
            .child(self.stats_turn(months_of(range, start), (start > first).then(|| range.from(start, -1)), (end <= now).then_some(end), names, cx, |s, to| (s.pace.1, s.pace.2) = (to, None)))
            .child(leaf("pace", format!("{range:?} {start}"), div().flex().flex_col().gap_4().child(
                div().flex().rounded_lg().border_1().border_color(if eink { t.text } else { t.base200 })
                    .child(div().flex_1().p_3().flex().flex_col().justify_between().gap_1().child(small("Average Speed")).child(div().flex().items_end().gap_1().child(big(average.map_or("—".into(), number))).when(average.is_some(), |el| el.child(small(unit(&of.unit)).pb(px(5.))))))
                    .child(div().flex_1().p_3().border_l_1().border_color(t.base200).flex().flex_col().justify_between().gap_1().child(small("Change from Previous Period")).child(big(percent(by)))),
            )
            .child(
                div().text_size(px(10.5)).line_height(px(15.))
                    .child(div().mb_2().text_color(t.faint(0.7)).child(unit(&of.unit)))
                    .child(
                        div().flex().gap_2()
                            .child(div().relative().h(px(144.)).w(px(28.)).flex_none().text_color(t.faint(0.7)).children(ticks.iter().map(|&v| div().absolute().right_0().top(relative(y(v))).mt(px(-7.5)).child(number(v))).collect::<Vec<_>>()))
                            .child(
                                div().relative().h(px(144.)).flex_1().border_b_1().border_color(t.base300)
                                    .children(ticks.iter().map(|&v| div().absolute().left_0().right_0().top(relative(y(v))).h(px(1.)).bg(t.base200)).collect::<Vec<_>>())
                                    .when(measured.is_empty(), |el| el.child(div().absolute().inset_0().flex().items_center().justify_center().text_size(px(11.9)).text_color(t.faint(0.7)).child("No reading speed measured")))
                                    .child(drawn.absolute().size_full())
                                    .children(dots)
                                    .child(div().absolute().inset_0().flex().children(columns)),
                            ),
                    )
                    .child(div().mt_1().pl(px(36.)).flex().text_color(t.faint(0.7)).children(parts.iter().enumerate().map(|(i, p)| div().flex_1().min_w_0().flex().justify_center().whitespace_nowrap().child(under(range, p.0, i))).collect::<Vec<_>>())),
            )
            .children(shown.and_then(|i| Some((i, paces[i]?))).map(|(i, v)| {
                let read = between(&of.days, parts[i].0, parts[i].1);
                div().rounded_lg().border_1().border_color(if eink { t.text } else { t.base200 }).p_3().flex().flex_col().gap_1()
                    .child(div().font_weight(FontWeight::MEDIUM).child(named_part(range, parts[i].0)))
                    .child(two("Average Speed", pace(Some(v), &of.unit)))
                    .child(two("Measured Reading Time", long((read.ms / 60_000.).round().max(1.) as u64)))
            }))))
    }

    fn stats_calendar(&self, s: &Showing, f: &Figures, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let now = today();
        let head = self.stats_trail("Reading Statistics", "Reading Calendar".into(), "See which books you read each day and for how long".into(), None, cx);
        let book = |hash: &str| {
            let here = lock(&self.library).book(hash).filter(|b| b.deleted_at.is_none()).cloned();
            here.unwrap_or_else(|| {
                let of = f.totals.iter().find(|t| t.hash == hash);
                Book { hash: hash.into(), title: of.map(|t| t.title.clone()).unwrap_or_default(), author: of.map(|t| t.authors.clone()).unwrap_or_default(), format: "EPUB".into(), ..Book::default() }
            })
        };
        // Seven beside each other, with 4 px between.
        let cell = ((self.stats_room() - 34. - 8. - 24.) / 7.).floor();
        let go = |this: &mut Self, to: Date, cx: &mut Context<Self>| {
            let Some(s) = &mut this.stats else { return };
            let month = to.first_of_month();
            s.day = to;
            let was = std::mem::replace(&mut s.month, month);
            if was != month {
                WAY.set(if month < was { -1. } else { 1. });
                this.stats_changed(cx);
            }
            cx.notify();
        };
        let turn = |name: &'static str, tip: &'static str, to: Option<Date>, cx: &mut Context<Self>| {
            let el = ui::button(name, 20., tip, &t).rounded_full().size_11().p_0();
            match to {
                Some(to) => el.on_click(cx.listener(move |this, _, _, cx| go(this, to, cx))),
                None => el.opacity(0.3).cursor_default(),
            }
        };
        let blank = s.month.weekday().to_sunday_zero_offset() as usize;
        let days = Range::Month.parts(s.month);
        let square = |i: usize, cx: &mut Context<Self>| {
            let Some(&(day, _)) = i.checked_sub(blank).and_then(|i| days.get(i)) else { return div().id(("pad", i)).w(px(cell)).flex_none() };
            let read = f.readings.get(&day).map_or(&[][..], |r| r);
            let (on, wide) = (s.day == day, cell - 10.);
            let covers = read.iter().take(3).enumerate().map(|(i, (hash, _))| {
                let (x, w) = if read.len() == 1 { (0., wide) } else { (i as f32 * 0.17 * wide, 0.66 * wide) };
                div().absolute().left(px(x)).top_0().bottom_0().flex().items_center().child(self.render_flat_cover(&book(hash), w))
            }).collect::<Vec<_>>();
            let more = read.len().saturating_sub(3);
            div().id(("date", day.day() as usize)).role(Role::Button).aria_label(day.strftime("%A, %B %-d, %Y").to_string()).w(px(cell)).flex_none().min_h_20().p_1().flex().flex_col().gap_1().rounded(px(4.)).border_1().text_xs()
                .border_color(if on { t.text } else { t.base200 }).when(on, |el| el.bg(t.base200)).when(!on, |el| el.hover(move |s| s.bg(t.base200)).fades_in(t, 150.))
                .child(div().flex().justify_center().when(day == now, |el| el.font_weight(FontWeight::BOLD).underline()).child(day.day().to_string()))
                .child(div().relative().w_full().h(px(wide * 1.5)).children(covers).when(more > 0, |el| el.child(div().absolute().bottom_0().right_0().rounded(px(2.)).border_1().border_color(t.base200).bg(t.base100).px(px(2.)).text_size(px(10.)).line_height(px(13.)).child(format!("+{more}")))))
                .map(|el| if day > now { el.opacity(0.4) } else { el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| go(this, day, cx))) })
        };
        let weeks = (0..(blank + days.len()).div_ceil(7)).map(|w| div().flex().gap_1().children((0..7).map(|d| square(w * 7 + d, cx)).collect::<Vec<_>>())).collect::<Vec<_>>();
        let read = f.readings.get(&s.day).cloned().unwrap_or_default();
        let speeds: Vec<_> = f.tongues.iter().filter_map(|o| Some((named(&o.lang), pace(Some(o.days.get(&s.day)?.a_minute()?), &o.unit)))).collect();
        let current = s.month >= now.first_of_month();
        let grid = div().flex().flex_col().gap_3()
            .child(
                div().flex().items_center().justify_between().child(div().font_weight(FontWeight::MEDIUM).child(s.month.strftime("%B %Y").to_string())).child(
                    div().flex().items_center()
                        .child(turn("MdChevronLeft", "Previous Month", Some(Range::Month.from(s.month, -1)), cx))
                        .child(turn("MdChevronRight", "Next Month", (!current).then(|| Range::Month.from(s.month, 1)), cx))
                        .child(div().id("Today").role(Role::Button).aria_label("Today").h_11().px_3().flex().items_center().rounded_lg().capsule().text_sm().font_weight(FontWeight::SEMIBOLD).cursor_pointer().hover(move |s| s.bg(t.faint(0.1))).fades(t).child("Today").on_click(cx.listener(move |this, _, _, cx| go(this, now, cx)))),
                ),
            )
            .child(
                div().p_1()
                    .child(div().mb_2().flex().gap_1().text_xs().text_color(t.faint(0.7)).children(["S", "M", "T", "W", "T", "F", "S"].map(|d| div().w(px(cell)).flex().justify_center().child(d))))
                    .child(leaf("month", s.month, div().flex().flex_col().gap_1().children(weeks))),
            )
            .child(
                div().border_t_1().border_color(t.base200).pt_3()
                    .child(div().text_sm().font_weight(FontWeight::MEDIUM).child(s.day.strftime("%A, %B %-d, %Y").to_string()))
                    .child(div().mt_1().text_sm().text_color(t.faint(0.7)).map(|el| match (read.is_empty(), speeds.is_empty()) {
                        (true, true) => el.child("No reading activity on this day"),
                        (true, false) => el,
                        _ => el.child(time(read.iter().map(|r| r.1).sum())),
                    }).when(!speeds.is_empty(), |el| {
                        el.child(div().flex().gap_2().child("Reading Speed").child(div().flex().flex_col().children(speeds.into_iter().map(|(lang, p)| div().flex().gap_2().child(lang).child(div().text_color(t.text).child(p))))))
                    }))
                    .when(!read.is_empty(), |el| {
                        el.child(div().mt_3().flex().flex_col().gap_3().children(read.iter().map(|(hash, seconds)| {
                            let b = book(hash);
                            div().flex().items_center().gap_3()
                                .child(div().flex_none().w_11().child(self.render_flat_cover(&b, 43.)))
                                .child(div().flex_1().min_w_0().child(div().line_clamp(2).text_sm().font_weight(FontWeight::MEDIUM).child(crate::ui::said(b.title.clone()))).child(div().truncate().text_xs().text_color(t.faint(0.7)).child(crate::ui::said(b.author.clone()))))
                                .child(numeric().text_sm().child(time(*seconds)))
                        }).collect::<Vec<_>>()))
                    }),
            );
        div().pb_6().child(head).child(div().rounded(px(16.)).bg(t.base100).border_1().border_color(if t.eink { t.text } else { t.base200 }).px_4().py_3().child(grid)).into_any_element()
    }

    fn stats_about(&self, of: &Total) -> String {
        let gone = lock(&self.library).book(&of.hash).is_none_or(|b| b.deleted_at.is_some());
        let mut about = format!("{} · {}", time(of.seconds), day(of.last).strftime("%B %-d, %Y"));
        if gone {
            about += " · Not in Library";
        }
        about
    }

    fn stats_books(&self, s: &Showing, f: &Figures, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let selecting = s.selecting;
        let flat = |id: &'static str| div().id(id).role(Role::Button).aria_label(id).h_8().px_3().flex().items_center().gap_2().rounded_lg().capsule().text_sm().font_weight(FontWeight::SEMIBOLD).cursor_pointer().hover(move |s| s.bg(t.faint(0.1))).fades(t);
        let select = self.on_stats(if selecting { flat("Cancel").child("Cancel") } else { flat("Select").child(icon("MdChecklist", 16., t.text)).child("Select") }, cx, |s| {
            s.selecting = !s.selecting;
            s.checked.clear();
        });
        let head = self.stats_trail("Reading Statistics", "Statistics by Book".into(), "Each book’s reading time, most recently read first".into(), Some(select.into_any_element()), cx);
        let picked: Vec<Total> = f.totals.iter().filter(|t| s.checked.contains(&t.hash)).cloned().collect();
        let all = picked.len() == f.totals.len();
        let hashes: HashSet<String> = if all { HashSet::new() } else { f.totals.iter().map(|t| t.hash.clone()).collect() };
        let able = |el: Stateful<Div>, on: bool, ask: Asked, cx: &mut Context<Self>| {
            if !on {
                return el.opacity(0.4).cursor_default();
            }
            let ask = std::cell::RefCell::new(Some(ask));
            self.on_stats(el, cx, move |s| s.asked = ask.borrow_mut().take())
        };
        let bar = selecting.then(|| {
            let keep = picked.iter().find(|b| lock(&self.library).book(&b.hash).is_some_and(|b| b.deleted_at.is_none())).or(picked.first()).map(|b| b.hash.clone()).unwrap_or_default();
            div().mb_2().py_2().flex().items_center().gap_2()
                .child(div().px_1().text_sm().text_color(t.faint(0.7)).child(format!("{} selected", picked.len())))
                .child(self.on_stats(flat("all").px_2().child(if all { "Deselect" } else { "Select All" }), cx, move |s| s.checked = hashes.clone()))
                .child(div().flex_1())
                .child(able(flat("Merge").px_2().gap_1().child(icon("MdCallMerge", 20., t.text)).child("Merge"), picked.len() > 1, Asked::Keep(picked.clone(), keep), cx))
                .child(able(flat("Delete").px_2().gap_1().child(icon("MdOutlineDelete", 20., t.error())).child("Delete"), !picked.is_empty(), Asked::Delete(picked.clone()), cx))
        });
        let rows = f.totals.iter().map(|b| {
            if !selecting {
                let to = b.clone();
                return self.stats_lead(None, b.title.clone().into(), Some(self.stats_about(b)), cx, move |this, cx| this.stats_page(Page::Book(to.clone()), cx));
            }
            let (on, hash) = (s.checked.contains(&b.hash), b.hash.clone());
            self.on_stats(self.stats_pick(b, tick(on, &t)), cx, move |s| {
                if !s.checked.remove(&hash) {
                    s.checked.insert(hash.clone());
                }
            })
            .into_any_element()
        }).collect::<Vec<_>>();
        div().pb_6().child(head).children(bar).child(card(rows, &t)).into_any_element()
    }

    /// A book with something to tick beside it.
    fn stats_pick(&self, b: &Total, control: Div) -> Stateful<Div> {
        div().id(SharedString::from(format!("pick {}", b.hash))).w_full().py_2().child(row_about(b.title.clone(), self.stats_about(b), control, &self.theme))
    }

    fn stats_book(&self, s: &Showing, f: &Figures, b: &Total, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let have = f.totals.iter().find(|t| t.hash == b.hash);
        let of = have.unwrap_or(b);
        let head = self.stats_trail("Statistics by Book", of.title.clone().into(), of.authors.clone().into(), None, cx);
        let plain = |label: &'static str, value: String| row(label, numeric().child(value));
        let act = |name: &'static str, title: &'static str, color: Hsla, ask: Asked, cx: &mut Context<Self>| {
            let ask = std::cell::RefCell::new(Some(ask));
            let el = div().id(title).role(Role::Button).aria_label(title).w_full().py_3().flex().items_center().gap_3().child(div().size_9().flex_none().rounded_full().bg(t.base200).flex().items_center().justify_center().child(icon(name, 20., color))).child(title);
            self.on_stats(el, cx, move |s| s.asked = ask.borrow_mut().take()).into_any_element()
        };
        let others: Vec<Total> = f.totals.iter().filter(|t| t.hash != b.hash).cloned().collect();
        let mut acts = vec![act("MdCallMerge", "Merge Statistics", t.text, Asked::Into(of.clone(), others, HashSet::new()), cx)];
        if have.is_some() {
            acts.push(act("MdOutlineDelete", "Delete Statistics", t.error(), Asked::Delete(vec![of.clone()]), cx));
        }
        div().pb_6().child(head)
            .map(|el| match have {
                None => el.child(div().px_4().text_color(t.faint(0.7)).child("No reading statistics yet")),
                Some(b) => {
                    let mut rows = vec![plain("Reading Time", time(b.seconds)), plain("Pages Read", number(b.pages as f64))];
                    rows.extend(f.book.1.map(|p| {
                        let m = format!("{:.1}", p / 60.);
                        plain("Average Pace", format!("{} min/page", m.strip_suffix(".0").unwrap_or(&m)))
                    }));
                    rows.extend([plain("Days Read", number(f.book.0.values().filter(|s| **s > 0).count() as f64)), plain("Last Read", day(b.last).strftime("%B %-d, %Y").to_string())]);
                    el.child(card(rows, &t)).child(heading("Reading Days", &t)).child(card([div().w_full().pt_4().pb_1().mb_3().child(self.stats_map(s, &f.book.0, cx)).into_any_element()], &t))
                }
            })
            .child(div().h_6())
            .child(card(acts, &t))
            .into_any_element()
    }

    fn stats_ask(&self, asked: &Asked, high: f32, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let synced = self.account.is_some() && self.settings.sync_stats;
        let place = if synced { "all your devices" } else { "this device" };
        let cancel = self.on_stats(ui::plate("Cancel", t.base200, t.text, &t), cx, |s| s.asked = None);
        let shade = div().absolute().inset_0().occlude().flex().items_center().justify_center().p_4().when(!t.eink, |el| el.bg(gpui::hsla(0., 0., 0., 0.5)));
        let end = |label: &'static str, color: (Hsla, Hsla), books: Vec<Total>, into: Option<Total>, cx: &mut Context<Self>| {
            let el = ui::plate(label, color.0, color.1, &t);
            if books.is_empty() {
                return el.opacity(0.4).cursor_default();
            }
            el.on_click(cx.listener(move |this, _, _, cx| {
                this.sync.ask(Do::Forget(books.clone(), into.clone()));
                if let Some(s) = &mut this.stats {
                    (s.asked, s.selecting) = (None, false);
                    s.checked.clear();
                }
                // What is deleted has no page of its own any more.
                if into.is_none() && this.stats.as_ref().is_some_and(|s| matches!(s.page, Page::Book(_))) {
                    this.stats_page(Page::Books, cx);
                }
                cx.notify();
            }))
        };
        if let Asked::Delete(books) = asked {
            let many = books.len() > 1;
            let title = if many { format!("Delete the reading statistics of {} books?", books.len()) } else { format!("Delete the reading statistics of “{}”?", books.first().map_or("", |b| &b.title)) };
            let text = format!("{} reading time is removed from {place}. This can’t be undone.", if many { "Their" } else { "Its" });
            let no = self.on_stats(ui::cancel(&t), cx, |s| s.asked = None);
            return shade.child(ui::alert(title, Some(text.into()), [], [no, end("Delete", theme::ERROR.map(theme::hsla).into(), books.clone(), None, cx).h_8().px_3()], &t));
        }
        let line = |b: &Total, control: Div, cx: &mut Context<Self>, does: Box<dyn Fn(&mut Showing)>| self.on_stats(self.stats_pick(b, control), cx, does).into_any_element();
        let (about, lists, sources, into) = match asked {
            Asked::Keep(books, keep) => {
                let rows = books.iter().map(|b| {
                    let hash = b.hash.clone();
                    line(b, dot(b.hash == *keep, &t), cx, Box::new(move |s| if let Some(Asked::Keep(_, keep)) = &mut s.asked { *keep = hash.clone() }))
                }).collect::<Vec<_>>();
                let (into, sources): (Vec<_>, Vec<_>) = books.iter().cloned().partition(|b| b.hash == *keep);
                ("Pick the entry to keep. The others merge into it.", div().child(heading("Merge Into", &t).mt_0()).child(card(rows, &t)), sources, into.into_iter().next())
            }
            Asked::Into(into, others, checked) => {
                let same = |b: &&Total| b.title.trim().to_lowercase() == into.title.trim().to_lowercase();
                let rows = |books: Vec<&Total>, cx: &mut Context<Self>| {
                    books.into_iter().map(|b| {
                        let hash = b.hash.clone();
                        line(b, tick(checked.contains(&b.hash), &t), cx, Box::new(move |s| if let Some(Asked::Into(_, _, checked)) = &mut s.asked && !checked.remove(&hash) {
                            checked.insert(hash.clone());
                        }))
                    }).collect::<Vec<_>>()
                };
                let (alike, rest): (Vec<_>, Vec<_>) = others.iter().partition(same);
                let about = if into.seconds > 0 { self.stats_about(into) } else { "No reading statistics yet".into() };
                let lists = div()
                    .child(heading("Merge Into", &t).mt_0())
                    .child(card([div().w_full().py_2().child(row_about(into.title.clone(), about, div(), &t)).into_any_element()], &t))
                    .when(!alike.is_empty(), |el| el.child(heading("Same Title", &t)).child(card(rows(alike.clone(), cx), &t)))
                    .when(!rest.is_empty(), |el| el.child(heading("Other Books", &t)).child(card(rows(rest.clone(), cx), &t)))
                    .when(others.is_empty(), |el| el.child(div().mt_4().px_1().text_color(t.faint(0.7)).child("No other books have reading statistics")));
                ("Pick entries to merge into this one, such as the same book read from another file.", lists, others.iter().filter(|b| checked.contains(&b.hash)).cloned().collect(), Some(into.clone()))
            }
            Asked::Delete(_) => return shade,
        };
        let warns = (!sources.is_empty()).then(|| div().text_color(t.faint(0.7)).child(format!("{} reading time moves to the other book on {place}. This can’t be undone.", if sources.len() > 1 { "Their" } else { "Its" })));
        shade.child(
            ui::dialog_box(448., &t).max_h(px(high * 0.85))
                .child(div().px_5().pt_5().child(div().text_size(px(16.1)).font_weight(FontWeight::SEMIBOLD).child("Merge Statistics")).child(div().mt_1().text_color(t.faint(0.7)).child(about)))
                .child(ui::scrolls(div().flex_1(), div().id("merge").px_5().py_4().child(lists)))
                .child(div().flex_none().px_5().pb_5().flex().flex_col().gap_3().children(warns).child(div().flex().justify_end().gap_2().child(cancel).child(end("Merge", (t.text, t.solid), sources, into, cx)))),
        )
    }

    /// Among a book's details: how long it was read.
    pub fn render_book_stats(&self, book: &Book, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let folded = self.settings.metadata_stats_collapsed;
        let total = self.total.clone().filter(|t| t.hash == book.hash);
        let cell = |name: &'static str, value: String| div().w(relative(0.333)).pr_4().overflow_hidden().child(div().font_weight(FontWeight::BOLD).child(name)).child(div().truncate().text_color(t.quiet).child(value));
        let to = total.clone().unwrap_or_else(|| Total { hash: book.hash.clone(), title: book.title.clone(), authors: book.author.clone(), seconds: 0, pages: 0, last: 0 });
        div().w_full()
            .child(
                div().id("Book Statistics").role(Role::Button).aria_label("Reading Statistics").py_3().flex().items_center().justify_between().cursor_pointer()
                    .child(div().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(t.tint(t.quiet, 0.85)).child("Reading Statistics"))
                    .child(ui::turns("fold", icon("MdExpandMore", 20., t.text), if folded { 0. } else { 0.5 }, &t))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set(|s| s.metadata_stats_collapsed = !folded);
                        cx.notify();
                    })),
            )
            .child(ui::at_times("book statistics", (!folded).then(|| {
                div().map(|el| match total {
                    Some(b) => el.child(div().flex().child(cell("Reading Time", time(b.seconds))).child(cell("Pages Read", number(b.pages as f64))).child(cell("Last Read", day(b.last).strftime("%B %-d, %Y").to_string()))),
                    None => el.child(div().text_color(t.quiet).child("No reading statistics yet")),
                })
                .child(
                    div().flex().child(
                        div().id("More Statistics").role(Role::Button).aria_label("More Statistics").ml(px(-12.)).mt_2().h_8().px_3().flex().items_center().gap_1().rounded_lg().capsule().text_sm().cursor_pointer().hover(move |s| s.bg(t.faint(0.1))).fades_in(t, 150.).child("More Statistics").child(icon("MdChevronRight", 20., t.text))
                            .on_click(cx.listener(move |this, _, _, cx| this.open_stats(Some(to.clone()), cx))),
                    ),
                )
            })))
    }

    pub fn end_stats(&mut self) {
        self.stats = None;
        if matches!(self.menu, Some(Menu::Choice(_))) {
            self.menu = None;
        }
    }
}

fn row_about(title: String, about: String, control: Div, t: &theme::Theme) -> AnyElement {
    div().w_full().flex().items_center().gap_3()
        .child(div().flex_1().min_w_0().child(div().truncate().child(title)).when(!about.is_empty(), |el| el.child(div().truncate().text_size(px(11.2)).line_height(px(15.4)).text_color(t.faint(0.65)).child(about))))
        .child(control.flex_none())
        .into_any_element()
}

fn tick(on: bool, t: &theme::Theme) -> Div {
    div().size_5().flex().items_center().justify_center().rounded(px(4.)).border_1().border_color(t.text.opacity(if on { 1. } else { 0.2 })).when(on, |el| el.bg(t.text).child(icon("MdCheck", 14., t.solid)))
}

fn dot(on: bool, t: &theme::Theme) -> Div {
    div().size_5().flex().items_center().justify_center().rounded_full().border_1().border_color(t.text.opacity(if on { 1. } else { 0.2 })).when(on, |el| el.child(div().size(px(10.)).rounded_full().bg(t.text)))
}

/// How it went, a point for each week.
fn sparkline(paces: Vec<Option<f64>>, line: Hsla, dot: Hsla) -> impl IntoElement {
    canvas(|_, _, _| (), move |b, _, window, _| {
        let have = || paces.iter().flatten().copied();
        let (low, high) = (have().fold(f64::MAX, f64::min), have().fold(0., f64::max));
        let spread = if high > low { high - low } else { 1. };
        let points: Vec<_> = paces.iter().enumerate().filter_map(|(i, p)| {
            let y = 0.9 - ((*p)? - low) / spread * 0.8;
            Some(point(b.origin.x + b.size.width * (i as f32 / (paces.len() - 1) as f32), b.origin.y + b.size.height * y as f32))
        }).collect();
        if points.len() > 1 {
            let mut path = PathBuilder::stroke(px(1.5));
            path.move_to(points[0]);
            points[1..].iter().for_each(|p| path.line_to(*p));
            if let Ok(path) = path.build() {
                window.paint_path(path, line);
            }
        }
        for p in points {
            window.paint_quad(gpui::fill(gpui::Bounds::new(p - point(px(2.), px(2.)), gpui::size(px(4.), px(4.))), dot).corner_radii(px(2.)));
        }
    })
    .size_full()
}

/// Where the chart of speeds begins and ends, and its lines.
fn scale(paces: &[f64]) -> Option<(f64, f64, Vec<f64>)> {
    let (low, high) = (paces.iter().copied().reduce(f64::min)?, paces.iter().copied().reduce(f64::max)?);
    let rough = ((high - low) / 3.).max(high / 20.).max(1.);
    let power = 10f64.powf(rough.log10().floor());
    let step = [1., 2., 5., 10.].map(|m| m * power).into_iter().find(|s| *s >= rough).unwrap_or(power * 10.);
    let (mut min, mut max) = ((low / step).floor() * step, (high / step).ceil() * step);
    if min == max {
        (min, max) = ((min - step).max(0.), max + step);
    }
    let lines = (0..).map(|i| max - i as f64 * step).take_while(|v| *v >= min).collect();
    Some((min, max, lines))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn figures_are_written_as_in_readest() {
        assert_eq!((percent(Some(0.0351)), percent(Some(-0.2)), percent(None), percent(Some(0.0001))), ("+3.5%".into(), "-20%".into(), "—".into(), "0%".into()));
        assert_eq!((number(1234567.), pace(Some(251.6), "words")), ("1,234,567".into(), "252 words/min".into()));
        assert_eq!(scale(&[210., 260.]).unwrap(), (200., 260., vec![260., 240., 220., 200.]));
        assert_eq!(scale(&[200.]).unwrap().2, [210., 200., 190.]);
        assert_eq!(months_of(Range::Week, "2026-12-20".parse().unwrap()), "Dec 20 – 26, 2026");
        assert_eq!(months_of(Range::Week, "2026-12-27".parse().unwrap()), "Dec 27, 2026 – Jan 2, 2027");
    }
}
