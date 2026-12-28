//! Putting a shelf in an order by hand: what is on it is carried before or after another, onto another to
//! be in a folder with it, or out of the folder that is open (Readest's `BookshelfDragDrop`).

use crate::{
    Readest,
    motion::{Bezier, Glide, Moment, curve, part},
    shelf::COVER,
    stream::{Look, On, cover_in},
    ui::{Raised, icon, slim},
};
use gpui::{
    AnyElement, App, Bounds, Context, DragMoveEvent, Element, ElementId, Entity, FontWeight, GlobalElementId, InspectorElementId, LayoutId, Pixels, Point,
    Render, Stateful, WeakEntity, Window, div, point, prelude::*, px,
};
use readest_core::{
    bookshelves::{self, item_id},
    library::lock,
    shelf::{self, Item, Section},
    sync::Do,
};
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc, time::Instant};

/// How things move out of the way, and how they come to rest.
const AWAY: Bezier = (0.2, 0., 0., 1.);
const REST: Bezier = (0.2, 0.8, 0.2, 1.);
const LINEAR: Bezier = (0., 0., 1., 1.);
/// How long a book has to be held over another, in ms, to go into a folder with it.
const RIPE: f32 = 450.;
/// Where the way out of a folder is, among the places.
const UP: &str = "up";

/// What is being carried.
pub struct Carry {
    /// The shelf it is on, and what that is grouped by.
    on: String,
    by: String,
    item: Item,
    id: String,
    from: Point<Pixels>,
    /// Where the pointer was last.
    at: Point<Pixels>,
    /// Where in it the pointer has it.
    hold: Point<Pixels>,
    aim: Option<Aim>,
    since: Moment,
    seen: Cell<Instant>,
    glides: RefCell<HashMap<String, Glide>>,
}

#[derive(Clone, Copy, PartialEq)]
enum To {
    Before,
    After,
    Onto,
    /// Out of the folder that is open.
    Up,
}

struct Aim {
    id: String,
    to: To,
    since: Moment,
    /// The finger felt that it goes in.
    felt: bool,
}

impl Aim {
    /// It will go into something.
    fn goes_in(&self) -> bool {
        self.to == To::Up || self.to == To::Onto && part(self.since, 0., RIPE) >= 1.
    }
}

/// Where everything is on the window, and where it was before the last change to the order.
#[derive(Default)]
pub struct Places {
    now: HashMap<String, Bounds<Pixels>>,
    was: HashMap<String, Point<Pixels>>,
    since: Option<Moment>,
}

fn key(shelf: &str, id: &str) -> String {
    format!("{shelf}/{id}")
}

/// What the window knows of it.
struct Held;

impl Readest {
    /// Makes something of the shelf that can be carried.
    pub fn carried(&self, el: Stateful<gpui::Div>, item: &Item, on: On, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        if !on.by_hand {
            return el;
        }
        let (this, item, shelf, by, look) = (cx.entity().downgrade(), item.clone(), on.shelf.to_owned(), on.by.to_owned(), on.look);
        el.cursor_grab().on_drag(Held, move |_, hold, window, cx| {
            let (app, item) = (this.clone(), item.clone());
            let now = Instant::now();
            let carry = Carry {
                on: shelf.clone(), id: item_id(&item, &by), by: by.clone(), item: item.clone(), from: window.mouse_position(), at: window.mouse_position(), hold,
                aim: None, since: Moment::now(), seen: Cell::new(now), glides: Default::default(),
            };
            let _ = this.update(cx, |this, _| this.shelf.carry = Some(carry));
            cx.new(|_| Lifted { app, item, look, since: Moment::now(), shrinks: Glide::default() })
        })
    }

    /// An item of a shelf where it stands, or out of the way of what is carried. `cell` is how wide a tile is; a list has none.
    pub fn render_cell(&self, s: &Section, i: usize, on: On, cell: Option<f32>, cx: &mut Context<Self>) -> AnyElement {
        let (t, item) = (self.theme, &s.items[i]);
        if !on.by_hand {
            return match cell {
                Some(cell) => self.render_tile(item, cell, on, cx).into_any_element(),
                None => self.render_line(item, on, cx).into_any_element(),
            };
        }
        let id = item_id(item, on.by);
        let carry = self.shelf.carry.as_ref().filter(|c| c.on == on.shelf);
        let aim = carry.and_then(|c| c.aim.as_ref());
        let source = carry.is_some_and(|c| c.id == id);
        let aimed = aim.filter(|a| a.id == id);
        // Those on both sides of where it would go make a bit of room.
        let room = aim.filter(|a| !source && matches!(a.to, To::Before | To::After)).map_or(0., |a| {
            let step = if a.to == To::Before { 1 } else { -1 };
            let beside = |j: i64| usize::try_from(i as i64 + j).ok().and_then(|j| s.items.get(j)).is_some_and(|x| item_id(x, on.by) == a.id);
            if a.id == id { 8. * step as f32 } else if beside(step) { -8. * step as f32 } else { 0. }
        });
        let glide = |name: &str, to: f32, lasts: f32, curve: Bezier| match carry {
            Some(c) => c.glides.borrow_mut().entry(format!("{name} {id}")).or_default().go(to, if t.eink { 1. } else { lasts }, curve).0,
            None => 0.,
        };
        let room = glide("room", room, 200., AWAY);
        let less = match aimed.filter(|a| a.to == To::Onto) {
            _ if t.eink => 0.,
            Some(a) if a.goes_in() => glide("size", 0.1, 200., AWAY),
            Some(_) => glide("size", 0.05, RIPE, LINEAR),
            None => glide("size", 0., 200., AWAY),
        };
        let inside = match cell {
            Some(cell) => div().w(px(cell)).pl(px(cell * less / 2.)).pt(px(self.cover_shape(item, cover_in(cell), on.look) * less / 2.)).child(self.render_tile(item, cell * (1. - less), on, cx)),
            None => div().w_full().child(self.render_line(item, on, cx)),
        };
        let (at, width) = cover_at(cell);
        let high = self.cover_shape(item, width, on.look);
        let ink = t.eink;
        let inside = div()
            .relative()
            .child(inside.when(source, |el| el.opacity(0.)))
            .when(source, |el| {
                let slot = div().absolute().left(at.x).top(at.y).w(px(width)).h(px(high)).rounded(px(4.));
                el.child(if ink { slot.border_1().border_dashed().border_color(t.text) } else { slot.bg(t.faint(0.07)) })
            })
            .children(aimed.filter(|a| matches!(a.to, To::Before | To::After)).map(|a| {
                let line = div().absolute().rounded_full().bg(t.text).when(!ink, |el| el.opacity(0.8 * part(a.since, 0., 150.)));
                match (cell, a.to) {
                    (Some(_), To::Before) => line.w(px(3.)).top_4().bottom_4().left(px(-4.)),
                    (Some(_), _) => line.w(px(3.)).top_4().bottom_4().right(px(-4.)),
                    (None, To::Before) => line.h(px(3.)).left_3().right_3().top(px(-1.)),
                    (None, _) => line.h(px(3.)).left_3().right_3().bottom(px(-1.)),
                }
            }))
            .children(aimed.filter(|a| a.to == To::Onto).map(|a| {
                let frame = div().absolute().inset_1().rounded(px(12.)).border_1();
                match (ink, a.goes_in()) {
                    (true, true) => frame.border_2().border_color(t.text),
                    (true, false) => frame.border_dashed().border_color(t.text),
                    (_, true) => frame.border_color(t.faint(0.7)).bg(t.faint(0.07)),
                    _ => frame.border_color(t.faint(0.2)).bg(t.faint(0.03)).opacity(part(a.since, 0., RIPE)),
                }
            }));
        let shift = if cell.is_some() { point(px(room), px(0.)) } else { point(px(0.), px(room)) };
        Standing { inside: inside.into_any_element(), key: key(on.shelf, &id), shift, places: self.shelf.places.clone(), still: ink }.into_any_element()
    }

    /// Hears what is carried move over the shelf.
    pub fn carries(&self, el: Stateful<gpui::Div>, cx: &mut Context<Self>) -> Stateful<gpui::Div> {
        el.on_drag_move::<Held>(cx.listener(|this, e: &DragMoveEvent<Held>, _, cx| {
            this.aim(e.event.position);
            cx.notify();
        }))
    }

    fn cover_shape(&self, item: &Item, width: f32, look: Look) -> f32 {
        if let Item::Book(b) = item { self.cover_high(b, width, look) } else { width * COVER }
    }

    fn aim(&mut self, at: Point<Pixels>) {
        let Some(carry) = &mut self.shelf.carry else { return };
        if at.x >= px(0.) {
            carry.at = at;
        }
        let places = self.shelf.places.borrow();
        let of_shelf = format!("{}/", carry.on);
        let own = key(&carry.on, &carry.id);
        let over = places.now.iter().find(|(k, b)| k.starts_with(&of_shelf) && **k != own && b.contains(&at)).map(|(k, b)| (k[of_shelf.len()..].to_owned(), *b));
        let next = if places.now.get(UP).is_some_and(|b| b.contains(&at)) && (at - carry.from).magnitude() > 10. {
            Some((String::new(), To::Up))
        } else {
            over.map(|(id, b)| {
                let part = |v: Pixels, from: Pixels, all: Pixels| (v - from) / all;
                let (x, y) = (part(at.x, b.origin.x, b.size.width), part(at.y, b.origin.y, b.size.height));
                let list = self.shelf.sections.iter().any(|s| s.shelf.id == carry.on && s.layout == "list");
                let middle = x > 0.25 && x < 0.75 && y > 0.2 && y < 0.8;
                let to = if middle && carry.by == "group" && matches!(carry.item, Item::Book(_)) {
                    To::Onto
                } else if (if list { y } else { x }) > 0.5 {
                    To::After
                } else {
                    To::Before
                };
                (id, to)
            })
        };
        if next.as_ref().map(|n| (&n.0, n.1)) != carry.aim.as_ref().map(|a| (&a.id, a.to)) {
            carry.aim = next.map(|(id, to)| Aim { id, to, since: Moment::now(), felt: false });
        }
    }

    /// Before the shelf is drawn: what was carried is put down once it is let go, and the shelf turns where it is held at an edge.
    pub fn carry_on(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.shelf.carry.is_some() && !cx.has_active_drag() {
            self.put_down();
        }
        self.shelf.places.borrow_mut().now.clear();
        let Some(carry) = &mut self.shelf.carry else { return };
        if let Some(aim) = carry.aim.as_mut().filter(|a| a.to == To::Onto && !a.felt && a.goes_in()) {
            aim.felt = true;
            crate::device::ask("buzz", "light");
        }
        let at = carry.at;
        let (scroll, room) = (&self.shelf.scroll, self.shelf.scroll.bounds());
        let edge = room.size.height * 0.2;
        let (above, below) = ((room.top() + edge - at.y) / edge, (at.y - room.bottom() + edge) / edge);
        // Ten pixels each 5 ms at the very edge, less further in, as dnd-kit has it.
        let speed = if below > 0. && at.y > carry.from.y { below.min(1.) } else if above > 0. && at.y < carry.from.y { -above.min(1.) } else { 0. };
        let time = carry.seen.replace(Instant::now()).elapsed().as_secs_f32().min(0.05);
        let to = (scroll.offset().y - px(speed * 2000. * time)).clamp(-scroll.max_offset().y, px(0.));
        scroll.set_offset(point(scroll.offset().x, to));
        window.request_animation_frame();
    }

    fn put_down(&mut self) {
        let Some(carry) = self.shelf.carry.take() else { return };
        {
            // Everything goes to its new place from where it is seen now, and so does what was carried.
            let mut places = self.shelf.places.borrow_mut();
            let mut was: HashMap<_, _> = places.now.iter().map(|(k, b)| (k.clone(), b.origin)).collect();
            was.insert(key(&carry.on, &carry.id), carry.at - carry.hold);
            (places.was, places.since) = (was, Some(Moment::now()));
        }
        let (Some(aim), Some(at)) = (&carry.aim, self.shelf.sections.iter().position(|s| s.shelf.id == carry.on)) else { return };
        let (sections, open) = (self.shelf.sections.clone(), self.shelf.opened());
        let (section, id) = (&sections[at], &carry.id);
        let folders = shelf::folders(lock(&self.library).books());
        match (aim.to, &carry.item) {
            (to @ (To::Before | To::After), _) => self.set(|s| bookshelves::reorder(s, section, &open, id, &aim.id, to == To::After)),
            (To::Onto, _) if !aim.goes_in() => return,
            (To::Onto, Item::Book(book)) => {
                let Some(onto) = section.items.iter().find(|i| item_id(i, &section.group_by) == aim.id) else { return };
                let (name, books) = match onto {
                    Item::Group { name, .. } => (name.clone(), vec![book.hash.clone()]),
                    Item::Book(other) => (bookshelves::untitled(&folders, &open), vec![other.hash.clone(), book.hash.clone()]),
                };
                lock(&self.library).set_group(&books, Some(&name));
                self.set(|s| bookshelves::reorder_grouped(s, section, &open, id, &aim.id, &name));
            }
            (To::Onto, _) => return,
            (To::Up, item) => {
                let parent = open.rsplit_once('/').map_or("", |p| p.0);
                let above = {
                    let library = lock(&self.library);
                    let open = Some((&*carry.on, parent)).filter(|_| !parent.is_empty());
                    shelf::sections(library.on_shelf(), &self.settings, "", open, &self.shelf.pace).into_iter().find(|s| s.shelf.id == carry.on)
                };
                let to = bookshelves::moved_up(item, &open, &folders);
                self.set(|s| bookshelves::reorder_moved_up(s, section, above.as_ref().map_or(&[], |a| &a.items), &open, item, to.as_deref(), &folders));
                let mut library = lock(&self.library);
                match item {
                    Item::Book(b) => library.set_group(std::slice::from_ref(&b.hash), to.as_deref()),
                    Item::Group { name, .. } => {
                        let inside: Vec<_> = library.books().filter_map(|b| Some((b.hash.clone(), b.group_name.as_deref()?.strip_prefix(name.as_str())?.to_owned()))).filter(|b| b.1.is_empty() || b.1.starts_with('/')).collect();
                        for (hash, rest) in inside {
                            library.set_group(&[hash], Some(&format!("{}{rest}", to.as_deref().unwrap_or(name))));
                        }
                    }
                }
            }
        }
        self.shelf.stale = true;
        self.sync.ask(Do::Changed);
    }

    /// The way out of the folder that is open, for what is carried.
    pub fn render_way_up(&self) -> Option<AnyElement> {
        let t = self.theme;
        let carry = self.shelf.carry.as_ref().filter(|c| c.by == "group")?;
        let open = self.shelf.opened();
        let parent = open.rsplit_once('/').map(|p| p.0.rsplit('/').next().unwrap_or(p.0).to_owned()).unwrap_or("Library".into());
        let over = carry.aim.as_ref().is_some_and(|a| a.to == To::Up);
        let (back, front) = if over { (t.text, t.solid) } else { (t.base100, t.text) };
        let come = if t.eink { 1. } else { curve(AWAY, part(carry.since, 0., 200.)) };
        let pill = div()
            .h_11()
            .px_4()
            .flex()
            .items_center()
            .gap_2()
            .rounded_full()
            .border_1()
            .border_color(if t.eink || over { t.text } else { t.faint(0.15) })
            .when(!t.eink, |el| el.shadow(vec![gpui::BoxShadow { color: gpui::hsla(0., 0., 0., 0.12), offset: point(px(0.), px(4.)), blur_radius: px(16.), spread_radius: px(0.), inset: false }]))
            .bg(back)
            .text_color(front)
            .text_size(px(14.))
            .child(icon("MdArrowUpward", 16., front))
            .child(div().flex_none().font_weight(FontWeight::MEDIUM).child("Move to parent group"))
            .child(div().min_w_0().truncate().when(!t.eink, |el| el.opacity(0.6)).child(parent))
            .into_any_element();
        let place = Standing { inside: pill, key: UP.into(), shift: Point::default(), places: self.shelf.places.clone(), still: true };
        (!open.is_empty()).then(|| div().absolute().top(px(12. - 8. * (1. - come))).left_4().right_4().flex().justify_center().opacity(come).child(place).into_any_element())
    }
}

/// Where the cover is in a tile, or in a line of a list, and how wide.
fn cover_at(cell: Option<f32>) -> (Point<Pixels>, f32) {
    match cell {
        Some(cell) if slim() => (point(px(0.), px(8.)), cover_in(cell)),
        Some(cell) => (point(px(16.), px(16.)), cover_in(cell)),
        None => (point(px(crate::stream::edge()), px(8.)), 80.),
    }
}

/// The cover that goes with the pointer.
struct Lifted {
    app: WeakEntity<Readest>,
    item: Item,
    look: Look,
    since: Moment,
    shrinks: Glide,
}

impl Render for Lifted {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app) = self.app.upgrade() else { return div() };
        let app: &Entity<Readest> = &app;
        let app = app.read(cx);
        let t = app.theme;
        let Some(carry) = &app.shelf.carry else { return div() };
        let list = app.shelf.sections.iter().any(|s| s.shelf.id == carry.on && s.layout == "list");
        let cell = (!list).then(|| app.cells(window).1);
        let (at, whole) = cover_at(cell);
        let small = self.shrinks.go(if carry.aim.as_ref().is_some_and(Aim::goes_in) { 1. } else { 0. }, 200., AWAY).0;
        let lift = curve(AWAY, part(self.since, 0., 200.));
        let (small, lift) = if t.eink { (0., 0.) } else { (small, lift) };
        let width = whole * (1. + 0.04 * lift) * (1. - 0.2 * small);
        let (in_by, high) = ((whole - width) / 2., app.cover_shape(&self.item, whole, self.look) / whole);
        let look = Look { number: false, only: false, fit: false, spine: false, ..self.look };
        let cover = match &self.item {
            Item::Book(b) => app.cover(b, width, true, look),
            Item::Group { books, .. } => {
                let (across, down) = ((width - 12.) / 2., (width * COVER - 12.) / 2.);
                let covers = books.iter().take(4).enumerate().map(|(i, b)| {
                    let at = div().absolute().left(px(4. + (across + 4.) * (i % 2) as f32)).top(px(4. + (down + 4.) * (i / 2) as f32));
                    at.w(px(across)).h(px(down)).rounded(px(2.)).overflow_hidden().child(app.face(b, (across, down), 2., look))
                });
                div().relative().size_full().bg(t.base200).children(covers).into_any_element()
            }
        };
        let shadow = |y: f32, blur: f32, dark: f32| gpui::BoxShadow { color: gpui::hsla(0., 0., 0., dark), offset: point(px(0.), px(y)), blur_radius: px(blur), spread_radius: px(0.), inset: false };
        let lifted = div()
            .absolute()
            .left(at.x + px(in_by))
            .top(at.y + px(in_by * high))
            .w(px(width))
            .h(px(width * high))
            .rounded(px(4.))
            .bg(t.base100)
            .lined(&t)
            .when(!t.eink, |el| el.shadow(vec![shadow(14. * lift, 32. * lift, 0.22), shadow(1. + 2. * lift, 3. + 5. * lift, 0.12)]))
            .opacity(1. - 0.15 * small)
            .child(cover);
        div().relative().w(px(whole + 32.)).h(px(whole * high + 32.)).cursor_grabbing().child(lifted)
    }
}

/// Something at its place, which it tells, and to which it goes from where it was before.
struct Standing {
    inside: AnyElement,
    key: String,
    shift: Point<Pixels>,
    places: Rc<RefCell<Places>>,
    still: bool,
}

impl Element for Standing {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.inside.request_layout(window, cx), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, at: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        let mut shift = self.shift;
        {
            let mut places = self.places.borrow_mut();
            places.now.insert(self.key.clone(), at);
            let gone = places.since.map_or(1., |s| part(s, 0., 180.));
            if let Some(was) = places.was.get(&self.key).filter(|_| gone < 1. && !self.still) {
                shift = shift + (*was - at.origin) * (1. - curve(REST, gone));
                window.request_animation_frame();
            }
        }
        window.with_element_offset(shift, |window| self.inside.prepaint(window, cx));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.inside.paint(window, cx);
    }
}
