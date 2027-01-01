//! The library's shelves one below the other. Only the rows in sight are made, so that a library
//! of thousands scrolls like one of ten.

use crate::{
    glass::Glassy, Readest,
    shelf::COVER,
    theme::Theme,
    ui::{Fades, Raised, big, icon, slim},
};
use gpui::{
    AnyElement, Bounds, Context, FontWeight, ScrollHandle, Styled, Window, canvas, div, fill, hsla, point, prelude::*, px
};
use readest_core::{bookshelves::{Definition, item_id}, shelf::{Item, Section}};
use std::ops::Range;

/// How a shelf shows its covers.
#[derive(Clone, Copy, Default)]
pub struct Look {
    pub hide: bool,
    pub fit: bool,
    pub spine: bool,
    /// Books without a cover get a plain panel, not a colored one.
    pub plain: bool,
    pub only: bool,
    pub pages: bool,
    /// Inside a series: the place in it.
    pub number: bool,
    /// A cover has its own proportions, and its tile grows with it.
    pub own: bool,
    /// On a line of a list, or one of a group's.
    pub row: bool,
    pub inside: bool,
}

impl Look {
    pub fn of(shelf: &Definition) -> Self {
        let on = |o: Option<bool>| o == Some(true);
        Self {
            hide: on(shelf.hide_covers), fit: shelf.cover_fit.as_deref() == Some("fit"), spine: on(shelf.skeuomorphic_covers),
            plain: on(shelf.plain_placeholder_covers), only: on(shelf.cover_only), pages: on(shelf.show_page_count), ..Self::default()
        }
    }
}

/// Where an item is shown: on which shelf, what that is grouped by, and how it looks there.
#[derive(Clone, Copy)]
pub struct On<'a> {
    pub shelf: &'a str,
    pub by: &'a str,
    pub look: Look,
    /// Only to be looked at.
    pub inert: bool,
    /// It can be put in another order by hand.
    pub by_hand: bool,
    /// Whether it is the first in a list, and the last.
    pub ends: [bool; 2],
}

enum Line {
    Rule,
    Heading,
    Carousel,
    /// Tiles, and after the last of them one to add books.
    Tiles(Range<usize>, bool),
    /// One of those that stand in columns, each under the last: which, or the one to add books, and in which column.
    Stacked(Option<usize>, usize),
    Item(usize),
}

pub struct Row {
    section: usize,
    line: Line,
    top: f32,
    height: f32,
}

/// What of a page turn's buttons is under a carousel.
const STEPS: f32 = 56.;

/// How wide the cover of a tile is. Tiles have 16 px around them, which the pointer lights up; on a phone they
/// have 8 above and below, and 16 between one and the next.
pub fn cover_in(cell: f32) -> f32 {
    cell - if slim() { 16. } else { 32. }
}

/// How far in the text of the library begins.
pub fn edge() -> f32 {
    if slim() { 16. } else { 24. }
}

/// How far in its tiles do.
fn side() -> f32 {
    if slim() { 16. } else { 8. }
}

/// `under` is how high an item is without its cover: what is written of it. `own` is how high its cover is by itself.
fn rows(sections: &[Section], columns: usize, cell: f32, add: bool, steps: bool, under: &dyn Fn(&Section, &Item) -> f32, own: &dyn Fn(&Section, &Item) -> f32) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut top = 0.;
    for (i, s) in sections.iter().enumerate() {
        let count = s.items.len();
        let mut push = |section, line, height| {
            rows.push(Row { section, line, top, height });
            top += height;
        };
        let around = if slim() { 16. } else { 32. };
        let cover = cover_in(cell) * COVER + around;
        let tile = |of: &[Item]| cover + of.iter().map(|item| under(s, item)).fold(0., f32::max);
        if i > 0 {
            push(i, Line::Rule, if s.heading.is_some() { 9. } else { 13. });
        }
        if s.heading.is_some() {
            push(i, Line::Heading, if slim() { 32. } else { 40. });
        }
        match s.layout.as_str() {
            "carousel" => push(i, Line::Carousel, tile(&s.items) + if steps && count > columns { STEPS } else { 0. }),
            "list" => (0..count).for_each(|n| push(i, Line::Item(n), under(s, &s.items[n]).max(80. * COVER) + 17.)),
            "masonry" => {
                // Each goes under the shortest column.
                let mut ends = vec![top; columns];
                let first = rows.len();
                let add = (add && i + 1 == sections.len()).then_some((None, cover));
                let tiles = s.items.iter().enumerate().map(|(n, item)| (Some(n), own(s, item) + around + under(s, item)));
                for (n, height) in tiles.chain(add) {
                    let column = (0..columns).min_by(|a, b| ends[*a].total_cmp(&ends[*b])).unwrap_or(0);
                    rows.push(Row { section: i, line: Line::Stacked(n, column), top: ends[column], height });
                    ends[column] += height;
                }
                rows[first..].sort_by(|a, b| a.top.total_cmp(&b.top));
                top = ends.into_iter().fold(top, f32::max);
            }
            _ => {
                let add = add && i + 1 == sections.len();
                let all = count + usize::from(add);
                for first in (0..all).step_by(columns) {
                    let end = first + columns;
                    push(i, Line::Tiles(first..end.min(count), add && end > count), tile(&s.items[first.min(count)..end.min(count)]));
                }
            }
        }
    }
    rows
}

/// Where a page further on, or back, begins: at a row, so that none is cut.
pub fn page(rows: &[Row], at: f32, room: f32, forward: bool) -> f32 {
    if forward {
        // Beside one that is higher than the page, it goes on with the next that is cut.
        let mut cut = rows.iter().filter(|r| r.top + r.height > at + room + 0.5).peekable();
        return cut.peek().is_some().then(|| cut.find(|r| r.top > at + 0.5).map_or(at + room, |r| r.top.min(at + room))).unwrap_or(at);
    }
    let end = rows.iter().rfind(|r| r.top + 0.5 < at).map_or(0., |r| r.top + r.height);
    let first = rows.iter().find(|r| end - r.top <= room + 0.5).map_or(0., |r| r.top);
    let back = rows.iter().find(|r| r.top >= at - room - 1. && r.top < at - 1.).filter(|r| matches!(r.line, Line::Stacked(..)));
    let first = back.map_or(first, |r| r.top);
    // One in a column that this page cuts at the top shows whole on the one before.
    let cut = rows.iter().filter(|r| matches!(r.line, Line::Stacked(..)) && r.top < at - 0.5 && r.top + r.height > at + 0.5 && r.height <= room);
    let first = cut.map(|r| r.top + r.height - room).fold(first, f32::max);
    if first < at - 0.5 { first } else { (at - room).max(0.) }
}

/// How far down it all goes.
fn length(rows: &[Row]) -> f32 {
    rows.iter().rev().take(64).map(|r| r.top + r.height).fold(0., f32::max) + 34.
}

/// The fold of a book at the left of its cover, as light and shade: from where, how white, how much.
const SPINE: [(f32, f32, f32); 14] = [
    (0., 0., 0.02), (0.0075, 0., 0.05), (0.01, 1., 0.5), (0.013, 1., 0.6), (0.014, 1., 0.5), (0.015, 1., 0.3), (0.024, 1., 0.3), (0.027, 0., 0.05),
    (0.035, 0., 0.05), (0.04, 1., 0.3), (0.045, 1., 0.3), (0.054, 0.957, 0.1), (0.99, 0.957, 0.1), (1., 0.565, 0.2),
];

/// How white it is there, and how much of that, as browsers mix two colors: by what each adds.
fn shade(at: f32) -> (f32, f32) {
    let k = SPINE.iter().rposition(|s| s.0 <= at).unwrap_or(0).min(SPINE.len() - 2);
    let ((from, a, alpha), (to, z, omega)) = (SPINE[k], SPINE[k + 1]);
    let part = ((at - from) / (to - from)).clamp(0., 1.);
    let mix = |a: f32, z: f32| a + (z - a) * part;
    let much = mix(alpha, omega);
    (mix(a * alpha, z * omega) / much, much)
}

#[test]
fn the_fold_is_mixed_as_browsers_do() {
    // Half way from 5% black to 50% white there is more of the white.
    let (white, much) = shade(0.00875);
    assert!((white - 0.25 / 0.275).abs() < 1e-3 && (much - 0.275).abs() < 1e-3, "{white} {much}");
    assert_eq!((shade(0.), shade(0.5).1, shade(1.)), ((0., 0.02), 0.1, (0.565, 0.2)));
}

/// Over a cover with round corners. Its lines are narrower than a pixel, so each column of those has the color of its middle.
pub fn spine(round: f32) -> impl IntoElement {
    canvas(|_, _, _| (), move |b, _, window, _| {
        let scale = window.scale_factor();
        let pixel = |v: gpui::Pixels| (f32::from(v) * scale).round();
        let (left, columns) = (pixel(b.left()), pixel(b.right()) - pixel(b.left()));
        let (fold, back) = ((columns * 0.054).ceil(), (columns * 0.99).floor());
        let mut from = 0.;
        while from < columns {
            let to = if from == fold && back > fold { back } else { from + 1. };
            let (white, much) = shade(((from + to) / 2. / columns).min(1.));
            let edge = (from + 0.5).min(columns - from - 0.5) / scale;
            let cut = px(if edge < round { round - (round * round - (round - edge).powi(2)).sqrt() } else { 0. });
            let part = Bounds::from_corners(point(px((left + from) / scale), b.top() + cut), point(px((left + to) / scale), b.bottom() - cut));
            window.paint_quad(fill(part, hsla(0., 0., white, much)));
            from = to;
        }
    })
    .absolute()
    .size_full()
}

impl Readest {
    pub fn rows(&self, sections: &[Section], (cell, columns): (f32, usize), add: bool, window: &Window) -> Vec<Row> {
        rows(sections, columns, cell, add, add && self.steps(), &|s, item| self.under_cover(s, item, cover_in(cell), window), &|s, item| match item {
            Item::Book(b) => self.cover_high(b, cover_in(cell), Look { own: true, ..Look::of(&s.shelf) }),
            _ => cover_in(cell) * COVER,
        })
    }

    /// How high what is written of an item is.
    fn under_cover(&self, s: &Section, item: &Item, cover: f32, window: &Window) -> f32 {
        let look = Look::of(&s.shelf);
        match item {
            _ if s.layout == "list" => match item {
                // On a phone a title takes the lines it needs.
                Item::Book(b) if slim() => {
                    let more = b.series().is_some() as u8 as f32 * 24.;
                    self.lines_of(&b.title, 16., crate::ui::wide() - 128., usize::MAX, window) as f32 * 24. + 24. + more + 24. + 4. + big(15.)
                }
                _ => 0.,
            },
            _ if look.only => 0.,
            Item::Book(b) if slim() => 8. + 16. * self.lines_of(&b.title, 12., cover, 2, window) as f32 + if self.says_progress(b, look) { big(15.) } else { 0. },
            _ => 24. + big(15.),
        }
    }

    /// One shelf below the other, in `scroll`.
    pub fn render_stream(&self, id: &'static str, sections: &[Section], rows: &[Row], scroll: &ScrollHandle, (high, cell): (f32, f32), inert: bool, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        // Under a header of glass it begins below that, and goes on behind it.
        let low = if inert { 0. } else { self.floats(cx) };
        // A large name comes first where the field to search in is at the other end.
        let named = low > 0. && self.search_is_low();
        let out = if inert { Default::default() } else { self.goes_out(cx) };
        let low = low + if named { 48. } else { 0. } + f32::from(out.top);
        // The last row has to come clear of the bar over it.
        let length = low + length(rows) + if self.playing.is_some() && !inert { 64. } else { 0. } + if !inert && (named || crate::material::library(&t)) { 60. } else { 0. } + f32::from(out.bottom);
        // It goes on to the edges of the screen; and a finger that goes on at an end has it no further than there, not even
        // until it is laid out: the rows at the other end would be missing for a frame.
        let high = high + f32::from(out.top + out.bottom);
        let room = f32::from(scroll.bounds().size.height);
        if room > 0. {
            let to = scroll.offset();
            scroll.set_offset(point(to.x, to.y.clamp(px((room - length).min(0.)), px(0.))));
        }
        let at = -f32::from(scroll.offset().y);
        // More of what comes next than of what goes: the covers have to be read by the time they are in sight.
        let went = if inert { 0. } else { at - self.shelf.at.replace(at) };
        let offset = at;
        let at = at - low;
        let (above, below) = if went == 0. { (200., 200.) } else if went > 0. { (0., 600.) } else { (600., 0.) };
        crate::covers::rolls(!inert && scroll.is_rolling());
        // Until half of that is gone it is only moved. A header that comes with the first few pixels is drawn, though.
        if !inert {
            let from = if low > 0. { 40. } else { 0. };
            let (least, most) = ((offset - above / 2.).max(from), (offset + below / 2.).min(length - room));
            scroll.is_enough((scroll.is_rolling() && least <= offset && offset <= most && most - least > 1.).then(|| (point(px(0.), px(-most)), point(px(0.), px(-least)))));
        }
        // ponytail: a shelf in an order by hand has its own way to move what is put down (`Standing`), and moves nothing else.
        let flights = if inert { None } else { self.shelf.fly(rows.as_ptr() as usize, f32::from(scroll.offset().y), self.menu.is_some() || self.dialog.is_some()) };
        let flies = |s: &Section, i: usize, el: AnyElement| match flights.as_ref().filter(|_| !s.by_hand) {
            Some(f) => crate::flights::flies(f, format!("{}/{}/{}", self.shelf.opened(), s.shelf.id, item_id(&s.items[i], &s.group_by)), (scroll.clone(), None), el),
            None => el,
        };
        // What isn't a book comes and goes with them.
        let with = |s: &Section, what: &str, el: AnyElement| match flights.as_ref().filter(|_| !s.by_hand) {
            Some(f) => crate::flights::flies(f, format!("{}/{}/{what}", self.shelf.opened(), s.shelf.id), (scroll.clone(), None), el),
            None => el,
        };
        let seen = rows.iter().filter(|r| r.top + r.height > at - above && r.top < at + high + below);
        let shown: Vec<_> = seen.map(|row| {
            let s = &sections[row.section];
            let look = Look { number: s.group_by == "series" && self.shelf.is_open() && s.layout != "list", own: s.layout == "masonry", ..Look::of(&s.shelf) };
            let on = On { shelf: &s.shelf.id, by: &s.group_by, look, inert, by_hand: s.by_hand && !inert && self.shelf.picked.is_none(), ends: [false; 2] };
            let inside: AnyElement = match &row.line {
                Line::Rule => div().mx(px(edge())).mt_1().h(px(1.)).bg(t.tint(t.text, 0.1)).into_any_element(),
                Line::Heading => {
                    let name = s.heading.clone().unwrap_or_default();
                    let name = div().px(px(edge())).pt(px(if slim() { 8. } else { 16. })).truncate().text_size(px(14.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).child(name);
                    with(s, "its name", name.into_any_element())
                }
                Line::Carousel => self.render_carousel(s, on, cell, row.height, flights.as_ref().filter(|_| !s.by_hand).map(|f| (f, scroll)), window, cx).into_any_element(),
                Line::Tiles(range, add) => {
                    let tiles: Vec<_> = range.clone().map(|i| flies(s, i, self.render_cell(s, i, on, Some(cell), cx))).collect();
                    div().pl(px(side())).flex().children(tiles).when(*add, |el| el.child(with(s, "add", self.render_add_tile(cell, cx).into_any_element()))).into_any_element()
                }
                Line::Stacked(i, column) => {
                    let tile = match i {
                        Some(i) => flies(s, *i, self.render_cell(s, *i, on, Some(cell), cx)),
                        None => self.render_add_tile(cell, cx).into_any_element(),
                    };
                    div().absolute().top_0().left(px(side() + cell * *column as f32)).child(tile).into_any_element()
                }
                Line::Item(i) => flies(s, *i, self.render_cell(s, *i, On { ends: [*i == 0, *i + 1 == s.items.len()], ..on }, None, cx)),
            };
            div().absolute().left_0().w_full().top(px(row.top + low)).h(px(row.height)).child(inside)
        }).collect();
        if !inert {
            let items = rows.iter().filter(|r| r.top + r.height > at && r.top < at + high).flat_map(|row| {
                let items = &sections[row.section].items;
                match &row.line {
                    Line::Tiles(range, _) => &items[range.clone()],
                    Line::Carousel => &items[..items.len().min((crate::ui::wide() / cell) as usize + 1)],
                    Line::Stacked(Some(i), _) | Line::Item(i) => &items[*i..=*i],
                    _ => &[],
                }
            });
            self.sync.sees(items.flat_map(|item| match item {
                Item::Book(b) => std::slice::from_ref(b),
                Item::Group { books, .. } => &books[..books.len().min(4)],
            }).map(|b| &*b.hash));
        }
        let whole = div().id(id).size_full().overflow_y_scroll().track_scroll(scroll);
        (if inert { whole } else { self.carries(whole, cx) }).child(div().relative().w_full().h(px(length)).children(shown).when(named, |el| {
            el.child(div().absolute().top(out.top + px(self.header())).left(px(edge())).h(px(41.)).flex().items_center().text_size(px(34.)).line_height(px(41.)).font_weight(FontWeight::BOLD).child("Library"))
        }))
    }

    fn render_carousel(&self, s: &Section, on: On, cell: f32, height: f32, flights: Option<(&std::rc::Rc<std::cell::RefCell<crate::flights::Flights>>, &ScrollHandle)>, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let scroll = self.shelf.along(if on.inert { "preview" } else { on.shelf });
        let (count, across) = (s.items.len(), f32::from(scroll.bounds().size.width));
        // Not known before it is first shown.
        let most = if across > 0. { (cell * count as f32 - across).max(0.) } else { 0. };
        let at = -f32::from(scroll.offset().x);
        let first = ((at / cell) as usize).saturating_sub(4).min(count);
        let end = (((at + if across > 0. { across } else { crate::ui::wide() }) / cell) as usize + 5).min(count);
        // Until those come into sight that aren't there, they are only moved.
        if scroll.is_rolling() {
            crate::covers::rolls(true);
        }
        let least = if first == 0 { 0. } else { cell * (first + 1) as f32 };
        let far = if end == count { most } else { cell * end.saturating_sub(1) as f32 - across };
        scroll.is_enough((scroll.is_rolling() && least <= at && at <= far && far - least > 1.).then(|| (point(px(-far), px(0.)), point(px(-least), px(0.)))));
        let tiles: Vec<_> = (first..end).map(|i| {
            let tile = self.render_cell(s, i, on, Some(cell), cx);
            let tile = match flights {
                Some((f, down)) => crate::flights::flies(f, format!("{}/{}/{}", self.shelf.opened(), s.shelf.id, item_id(&s.items[i], &s.group_by)), (down.clone(), Some(scroll.clone())), tile),
                None => tile,
            };
            div().absolute().top_0().left(px(cell * i as f32)).child(tile)
        }).collect();
        // The arrows and the wheel share one destination, even on repeated clicks.
        let id = gpui::SharedString::from(format!("carousel {}{}", on.shelf, on.inert));
        let roll = window.use_keyed_state(id.clone(), cx, |_, _| crate::motion::Roll::default());
        let redux = crate::motion::redux();
        let step = |forward: bool, by: f32, scroll: &ScrollHandle| {
            let roll = roll.clone();
            let scroll = scroll.clone();
            cx.listener(move |_, _, window, cx| {
                if let Some(speed) = redux {
                    return crate::ui::roll_across(&roll, &scroll, if forward { by } else { -by }, Some(speed), window, cx);
                }
                let to = if forward { (at + by).min(most) } else { (at - by).max(0.) };
                scroll.set_offset(point(px(-to), px(0.)));
                cx.notify();
            })
        };
        let arrow = |forward: bool| {
            let (name, label) = if forward { ("MdChevronRight", "Scroll right") } else { ("MdChevronLeft", "Scroll left") };
            div()
                .id(label)
                .role(gpui::Role::Button)
                .aria_label(label)
                .occlude()
                .absolute()
                .top(px(cover_in(cell) * COVER / 2. + if slim() { -7. } else { 1. }))
                .map(|el| if forward { el.right_2() } else { el.left_2() })
                .p_1()
                .rounded_full()
                .border_1()
                .border_color(t.text.opacity(0.1))
                .bg(t.base100)
                .shadow_xs()
                .cursor_pointer()
                .map(|el| match redux {
                    Some(speed) if !self.phone => el.opacity(0.).group_hover("carousel", |s| s.opacity(1.)).fades_in(t, 200. / speed),
                    _ => el.invisible().group_hover("carousel", |s| s.visible()).fades_in(t, 200.),
                })
                // The arrow occludes its own hover group when the pointer reaches it.
                .hover(move |s| s.visible().opacity(1.).border_color(t.text.opacity(0.3)))
                .child(icon(name, 20., t.text.opacity(0.6)))
                .on_click(step(forward, across * 0.8, &scroll))
        };
        let steps = self.steps() && !on.inert && most > 1.;
        div()
            .group("carousel")
            .relative()
            .px(px(side()))
            .h(px(height))
            .child({
                let strip = div().id(id).h(px(height)).overflow_x_scroll().track_scroll(&scroll);
                strip.when(!t.eink && !cx.reduce_motion(), |el| el.child(crate::ui::carousel_wheel(scroll.clone(), roll.clone())))
                    .child(div().relative().w(px(cell * count as f32)).h_full().children(tiles))
            })
            .when(!t.eink && at > 1., |el| el.child(arrow(false)))
            .when(!t.eink && at < most - 1., |el| el.child(arrow(true)))
            .when(steps, |el| {
                let by = (across / cell).floor().max(1.) * cell;
                el.child(
                    div().absolute().right_6().bottom_3().flex().gap_2()
                        .child(turn("Previous", "Previous books", at > 1., &t).on_click(step(false, by, &scroll)))
                        .child(turn("Next", "Next books", at < most - 1., &t).on_click(step(true, by, &scroll))),
                )
            })
    }

    /// The buttons that turn the library's pages on ink, where scrolling smears.
    pub fn render_turns(&self, rows: std::rc::Rc<Vec<Row>>, room: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let at = -f32::from(self.shelf.scroll.offset().y);
        let length = length(&rows);
        let (back, on) = (page(&rows, at, room, false), page(&rows, at, room, true));
        let go = |to: f32| cx.listener(move |this, _, _, cx| {
            this.shelf.scroll.set_offset(point(px(0.), px(-to)));
            cx.notify();
        });
        div()
            .flex_none()
            .h(px(61.))
            .px_6()
            .flex()
            .items_center()
            .justify_end()
            .gap_2()
            .bg(t.base100)
            .border_t_1()
            .border_color(t.text)
            .child(turn("Previous", "Previous page", at > 1., &t).on_click(go(back)))
            .child(turn("Next", "Next page", at + room < length - 1., &t).on_click(go(on)))
    }

    /// Turns a page of the library, by key.
    pub fn turn_shelf(&mut self, forward: bool, window: &Window) {
        let (scroll, (_, cell, columns)) = (self.shelf.scroll.clone(), self.cells(window));
        let rows = self.shelf_rows((cell, columns), window);
        let to = page(&rows, -f32::from(scroll.offset().y), f32::from(scroll.bounds().size.height), forward);
        scroll.set_offset(point(px(0.), px(-to.min(f32::from(scroll.max_offset().y)))));
    }

    pub fn steps(&self) -> bool {
        self.theme.eink && !self.settings.hide_bookshelf_page_buttons
    }
}

fn turn(label: &'static str, does: &'static str, on: bool, t: &Theme) -> gpui::Stateful<gpui::Div> {
    let el = div().id(does).role(gpui::Role::Button).aria_label(does).h_11().px_4().flex().items_center().rounded_lg().capsule().raised(t, Styled::shadow_none);
    el.font_weight(FontWeight::SEMIBOLD).child(label).map(|el| if on { el.cursor_pointer() } else { el.opacity(0.4) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_of_the_library_begins_and_ends_with_whole_rows() {
        let row = |i: usize| Row { section: 0, line: Line::Item(i), top: i as f32 * 100., height: 100. };
        let rows: Vec<_> = (0..10).map(row).collect();
        assert_eq!((page(&rows, 0., 350., true), page(&rows, 300., 350., true)), (300., 600.));
        assert_eq!((page(&rows, 600., 350., false), page(&rows, 300., 350., false), page(&rows, 50., 350., false)), (300., 0., 0.));
        // A row higher than the window is gone through in parts.
        assert_eq!((page(&rows, 200., 60., true), page(&rows, 260., 60., true), page(&rows, 200., 60., false)), (260., 300., 140.));
        // Two columns: past one that is higher than the page, and back to all of what was cut.
        let tile = |top: f32, height: f32, column: usize| Row { section: 0, line: Line::Stacked(Some(0), column), top, height };
        let rows = [tile(0., 900., 0), tile(0., 200., 1), tile(200., 200., 1), tile(400., 200., 1)];
        assert_eq!((page(&rows, 0., 350., true), page(&rows, 300., 350., false), length(&rows)), (200., 50., 934.));
    }
}
