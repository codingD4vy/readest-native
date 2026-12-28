//! With Animations Redux: books go to where they belong when their shelf is put in another order or has other columns,
//! and a cover becomes the book it is of, which goes back into it.

use crate::{Readest, motion::{self, Moment, Spring, draws, part}, shelf::Shelf, ui};
use gpui::{AnyElement, Bounds, IntoElement, Motion, Pixels, Point, SharedString, Styled, point, px, size};
use readest_core::{library::Book, section::Rect};
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc};

/// In place of its rows: there is no book on the shelf.
pub const NONE: usize = 1;

/// How long a book that is gone is seen going, in ms.
const GOES: f32 = 140.;
/// How long a cover takes to be as large as the window.
const GROWS: f32 = 420.;

struct Seen {
    /// The last time it was drawn, as `motion::draws` counts.
    when: u32,
    middle: Point<Pixels>,
    /// Where its middle is on the shelf, however far that is scrolled, and how wide it is.
    x: Spring,
    y: Spring,
    wide: Spring,
    there: Spring,
}

#[derive(Default)]
pub struct Flights {
    seen: HashMap<SharedString, Seen>,
    /// The rows they stand in, how far down that was, and since when those are others.
    rows: usize,
    scrolled: f32,
    changed: Option<(Moment, u32)>,
    /// Something is over the shelf, on which what goes would be seen.
    covered: bool,
    /// The whole shelf comes or goes: nothing on it moves.
    pub rests: bool,
}

/// Whether that was drawn just before, by the count of now.
fn just(when: u32, now: u32) -> bool {
    now.wrapping_sub(when) < 4
}

impl Flights {
    /// The shelf is about to be drawn.
    fn begin(&mut self, rows: usize, scrolled: f32, covered: bool) {
        let was = std::mem::replace(&mut self.rows, rows);
        let down = std::mem::replace(&mut self.scrolled, scrolled) - scrolled;
        self.covered = covered;
        if self.rests || motion::still() || was != NONE && !self.seen.values().any(|s| just(s.when, draws())) {
            self.changed = None;
            // While one shelf fades into another both are drawn: neither is the other in a new order, nor is the one that stays.
            if self.rests {
                self.rows = 0;
            }
        } else if was != rows && was != 0 {
            self.changed = Some((Moment::now(), draws()));
            // On the window each is still where it was.
            self.seen.values_mut().for_each(|s| s.y.shift(down));
        }
        self.seen.retain(|_, s| draws().wrapping_sub(s.when) < 30);
    }

    /// How one is seen that belongs here, and whether that changes still.
    fn row(&mut self, key: &SharedString, at: Bounds<Pixels>, scrolled: f32) -> (Motion, bool) {
        let (middle, wide) = (at.center(), f32::from(at.size.width).max(1.));
        let to = [f32::from(middle.x), f32::from(middle.y) - scrolled, wide];
        let fresh = self.changed.is_some_and(|c| c.0.past() < 0.001);
        let known = self.seen.get(key).is_some_and(|s| just(s.when, draws()));
        if !known {
            let mut there = Spring::at(if fresh { 0. } else { 1. });
            if fresh {
                there.aim(1., motion::TAB, 1.);
            }
            self.seen.insert(key.clone(), Seen { when: draws(), middle, x: Spring::at(to[0]), y: Spring::at(to[1]), wide: Spring::at(to[2]), there });
        }
        let s = self.seen.get_mut(key).expect("it is there now");
        (s.when, s.middle) = (draws(), middle);
        for (spring, to) in [&mut s.x, &mut s.y, &mut s.wide].into_iter().zip(to) {
            // A window that is pulled larger takes its books along; one that comes to another row or column flies there.
            if (to - spring.to).abs() > 12. && !self.rests { spring.send(to, motion::TAB) } else { spring.shift(to - spring.to) }
        }
        let [(x, _, a), (y, _, b), (w, _, c), (there, _, d)] = [s.x.now(), s.y.now(), s.wide.now(), s.there.now()];
        (Motion { by: point(px(x - to[0]), px(y - to[1])), scale: w / wide * (0.9 + 0.1 * there), around: middle, opacity: there.min(1.), ..Default::default() }, a || b || c || d)
    }

    /// How one is seen that isn't on the shelf any more, but not one that was only scrolled away.
    fn leaves(&self, key: &SharedString) -> Option<Motion> {
        let ((since, changed), s) = (self.changed.filter(|_| !self.covered)?, self.seen.get(key)?);
        let gone = part(since, 0., GOES);
        (gone < 1. && just(s.when, changed)).then(|| Motion { opacity: 1. - gone, scale: 1. - 0.08 * gone, around: s.middle, ..Default::default() })
    }
}

/// Where the covers are that show, and the book that goes back into one.
#[derive(Default)]
pub struct Faces {
    seen: HashMap<String, (u32, Bounds<Pixels>)>,
    back: Option<(String, Spring)>,
}

impl Faces {
    fn of(&self, hash: &str) -> Option<Bounds<Pixels>> {
        self.seen.get(hash).filter(|s| just(s.0, draws())).map(|s| s.1)
    }

    /// How a book is seen that was closed.
    fn leaves(&self, screen: Bounds<Pixels>, place: &Place) -> Option<Motion> {
        let (hash, way) = self.back.as_ref()?;
        let (part, _, moves) = way.now();
        moves.then(|| match self.of(hash) {
            Some(cover) => page_in(cover, place.of(cover, screen), 1. - part),
            None => Motion { scale: 1. - 0.08 * part, around: screen.center(), opacity: (1. - 1.6 * part).max(0.), ..Default::default() },
        })
    }
}

/// What of the window a cover becomes.
#[derive(Clone)]
pub struct Place {
    /// Its pages are pictures, as the cover is, which is mostly of the first of them.
    fixed: bool,
    /// Where the one page is that is seen, in the part of the window that pages have.
    page: Option<Rect>,
    area: Rc<Cell<Bounds<Pixels>>>,
}

impl Place {
    /// A page of a PDF has its place, and as good as that as long as there is none. A text is as high as the window.
    fn of(&self, cover: Bounds<Pixels>, screen: Bounds<Pixels>) -> Bounds<Pixels> {
        if let Some(p) = self.page {
            let area = Some(self.area.get()).filter(|a| a.size.width > px(0.)).unwrap_or(screen);
            return Bounds::new(area.origin + point(px(p.x), px(p.y)), size(px(p.width), px(p.height)));
        }
        let (across, down) = (screen.size.width / cover.size.width, screen.size.height / cover.size.height);
        Bounds::centered_at(screen.center(), cover.size.map(|s| s * if self.fixed { across.min(down) } else { down }))
    }
}

/// The page on its way out of a cover: what of it the cover becomes is where that is all the while.
fn page_in(cover: Bounds<Pixels>, place: Bounds<Pixels>, part: f32) -> Motion {
    let small = cover.size.width / place.size.width;
    Motion { scale: small + (1. - small) * part, around: place.center(), by: (cover.center() - place.center()) * (1. - part), opacity: ((part - 0.08) / 0.4).clamp(0., 1.), ..Default::default() }
}

/// A cover on its way to being the page, and the book in it.
pub struct Grows {
    book: Book,
    cover: Bounds<Pixels>,
    way: Spring,
    /// Since when there is a page to be seen.
    ready: Option<Moment>,
    screen: Rc<Cell<Bounds<Pixels>>>,
}

/// Out of which cover the page comes, how far it is, and where it noted down how large the window is.
type Way = (Bounds<Pixels>, Spring, Rc<Cell<Bounds<Pixels>>>);

impl Grows {
    pub fn way(&self) -> Way {
        (self.cover, self.way, self.screen.clone())
    }

    /// How far it is; none when the page is all there is.
    pub fn now(&mut self, ready: bool) -> Option<f32> {
        if ready {
            self.ready.get_or_insert_with(Moment::now);
        }
        let (part, _, moves) = self.way.now();
        (moves || self.ready.is_none_or(|r| motion::part(r, 0., 200.) < 1.)).then_some(part)
    }
}

impl Shelf {
    /// Has a cover grow into its book, if it is seen.
    pub fn grows(&self, book: &Book) -> Option<Grows> {
        motion::redux()?;
        let cover = self.faces.borrow().of(&book.hash)?;
        let mut way = Spring::at(0.);
        way.aim(1., GROWS, 1.);
        Some(Grows { book: book.clone(), cover, way, ready: None, screen: Default::default() })
    }

    /// The book that was read goes back into its cover. False if nothing moves.
    pub fn takes_back(&self, hash: &str) -> bool {
        if motion::redux().is_none() {
            return false;
        }
        let mut way = Spring::at(0.);
        way.aim(1., GROWS * 0.85, 1.);
        self.faces.borrow_mut().back = Some((hash.to_owned(), way));
        true
    }

    /// Notes where a book's cover is.
    pub fn marks_face(&self, hash: &str, face: AnyElement) -> AnyElement {
        if motion::redux().is_none() {
            return face;
        }
        let (faces, hash) = (self.faces.clone(), hash.to_owned());
        ui::aside(face, move |at, _, _| {
            faces.borrow_mut().seen.insert(hash, (draws(), at));
            Motion::default()
        }).into_any_element()
    }

    /// Has the books of these rows fly.
    pub fn fly(&self, rows: usize, scrolled: f32, covered: bool) -> Option<Rc<RefCell<Flights>>> {
        motion::redux()?;
        self.flights.borrow_mut().begin(rows, scrolled, covered);
        Some(self.flights.clone())
    }
}

pub fn flies(flights: &Rc<RefCell<Flights>>, key: String, scroll: gpui::ScrollHandle, el: AnyElement) -> AnyElement {
    let (then, key) = (flights.clone(), SharedString::from(key));
    let (flights, own) = (flights.clone(), key.clone());
    ui::aside(el, move |at, window, _| {
        let (seen, moves) = flights.borrow_mut().row(&own, at, f32::from(scroll.offset().y));
        if moves {
            window.request_animation_frame();
        }
        seen
    }).leaves(key.clone(), move || then.borrow().leaves(&key)).into_any_element()
}

impl Readest {
    /// The open book, which can go back into its cover; and come out of it, over the shelf that is still there.
    pub fn out_of_cover(&self, page: AnyElement, grows: Option<Way>) -> AnyElement {
        let faces = self.shelf.faces.clone();
        let last = Rc::new(Cell::new(Bounds::default()));
        let (seen, place) = (last.clone(), self.place());
        let there = place.clone();
        ui::on_its_way(page, move |at| {
            seen.set(at);
            if let Some((.., screen)) = &grows {
                screen.set(at);
            }
            Rc::new(move || grows.as_ref().map_or((Motion::default(), false), |(cover, way, _)| {
                let (part, _, moves) = way.now();
                (page_in(*cover, there.of(*cover, at), part), moves)
            }))
        }).leaves("book", move || faces.borrow().leaves(last.get(), &place)).into_any_element()
    }

    fn place(&self) -> Place {
        let Some(r) = &self.reader else { return Place { fixed: false, page: None, area: Rc::default() } };
        let fixed = readest_core::formats::FIXED.contains(&&*r.book.format);
        let page = r.page.as_ref().filter(|p| fixed && p.tiles.len() == 1 && p.strip.is_none()).map(|p| p.tiles[0].of.unwrap_or(p.tiles[0].rect));
        Place { fixed, page, area: r.area.clone() }
    }

    /// The cover over it, until there is a page.
    pub fn growing_cover(&self, grows: &Grows) -> AnyElement {
        let ((cover, way, screen), ready, place) = (grows.way(), grows.ready, self.place());
        let face = self.face(&grows.book, (cover.size.width.into(), cover.size.height.into()), 4., self.shelf.look);
        let face = gpui::ParentElement::child(gpui::div().absolute().left(px(0.)).top(px(0.)).w(cover.size.width).h(cover.size.height).shadow_lg(), face);
        ui::on_its_way(face, move |at| Rc::new(move || {
            let ((part, _, moves), place) = (way.now(), place.of(cover, screen.get()));
            let opacity = 1. - ((part - 0.3) / 0.45).clamp(0., 1.).min(ready.map_or(0., |r| motion::part(r, 0., 160.)));
            // It is laid out in the corner, and seen where the cover on the shelf is.
            let by = cover.center() - at.center() + (place.center() - cover.center()) * part;
            let seen = Motion { scale: 1. + (place.size.width / cover.size.width - 1.) * part, around: at.center(), by, opacity, ..Default::default() };
            (seen, moves || ready.is_some_and(|r| motion::part(r, 0., 200.) < 1.))
        })).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cover_is_where_its_page_is_all_the_way() {
        let (cover, screen) = (Bounds::new(point(px(100.), px(40.)), size(px(80.), px(118.))), Bounds::new(point(px(0.), px(0.)), size(px(411.), px(860.))));
        let page = Rect { x: 0., y: 140., width: 411., height: 581. };
        let place = Place { fixed: true, page: Some(page), area: Rc::default() }.of(cover, screen);
        for part in [0., 0.4, 1.] {
            let seen = page_in(cover, place, part);
            let wide = f32::from(place.size.width) * seen.scale;
            assert!((wide - (80. + (411. - 80.) * part)).abs() < 0.01);
            assert!((f32::from((place.center() + seen.by).y) - (99. + (430.5 - 99.) * part)).abs() < 0.01);
        }
        // Before there is a page it goes to about the same place; a text gets the whole height.
        let to = |fixed| Place { fixed, page: None, area: Rc::default() }.of(cover, screen).size;
        assert_eq!((f32::from(to(true).width), f32::from(to(false).height)), (411., 860.));
    }

    use gpui::bounds;
    use std::time::{Duration, Instant};

    #[test]
    fn books_fly_when_the_shelf_changes_and_not_when_it_is_scrolled() {
        let mut now = Instant::now();
        let mut tick = || { now += Duration::from_millis(8); motion::draw(now) };
        motion::go_by(Some(1.), false);
        motion::go_by(Some(1.), false);
        let mut f = Flights::default();
        let at = |x: f32, y: f32| bounds(point(px(x), px(y)), size(px(100.), px(150.)));
        let (a, b, c) = (SharedString::from("a"), SharedString::from("b"), SharedString::from("c"));
        tick();
        f.begin(1, 0., false);
        assert_eq!((f.row(&a, at(0., 0.), 0.).0.opacity, f.row(&b, at(100., 0.), 0.).1), (1., false));
        // Scrolled: it is where it is.
        tick();
        f.begin(1, -50., false);
        assert_eq!(f.row(&a, at(0., -50.), -50.).0.by, point(px(0.), px(0.)));
        assert!(f.leaves(&b).is_none(), "it was only scrolled away");
        f.row(&b, at(100., -50.), -50.);
        // Another order, back at the top: it is still seen where it was, and on its way.
        tick();
        f.begin(2, 0., false);
        let (seen, moves) = f.row(&a, at(100., 0.), 0.);
        assert!(moves && (f32::from(seen.by.x) + 100.).abs() < 1. && (f32::from(seen.by.y) + 50.).abs() < 1., "{seen:?}");
        assert!(f.row(&c, at(0., 0.), 0.).0.opacity < 0.1 && f.leaves(&b).is_some(), "one comes, one goes");
        for _ in 0..100 {
            tick();
            f.begin(2, 0., false);
            f.row(&a, at(100., 0.), 0.);
        }
        let rests = (Motion { around: at(100., 0.).center(), ..Default::default() }, false);
        assert_eq!((f.row(&a, at(100., 0.), 0.), f.leaves(&b)), (rests, None));
        // Into a group: both shelves are there for a while, one of them scrolled far down, and nothing moves when only one is left.
        for resting in [true, true, false, false] {
            tick();
            f.rests = resting;
            f.begin(3, 0., false);
            assert_eq!(f.row(&a, at(100., 0.), 0.), rests);
            if resting {
                f.begin(2, -900., false);
                f.row(&b, at(0., -400.), -900.);
            }
            assert!(f.leaves(&b).is_none());
        }
    }
}
