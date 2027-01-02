//! What moves in the player of Read Aloud, in the way of each look; and the book's cover as a player of its own: in the
//! page's corner, and in the bar at its foot while that is there.

use crate::{
    Menu, Readest,
    aloud::View,
    dialogs::Dialog,
    glass::{Glassy, Kind, glass},
    mods::{Place, mods},
    motion::{self, Spring},
    theme::Theme,
    ui::{self, Raised, icon},
};
use gpui::{
    Anchor, AnyElement, Bounds, Context, CursorStyle, DispatchPhase, Div, FontWeight, HitboxBehavior, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Pixels, Point,
    Role, SharedString, Stateful, Task, anchored, canvas, deferred, div, fill, point, prelude::*, px, size,
};
use readest_core::{
    reader::{Aloud, Heard},
    section::Rect,
};
use std::{cell::Cell, f32::consts::TAU, rc::Rc, sync::Arc, time::Duration};

/// What pauses and what plays: alone, and on a disc.
const PLAIN: [&str; 2] = ["MdOutlinePause", "MdPlayArrow"];
const ON_DISC: [&str; 2] = ["MdPauseCircleFilled", "MdPlayCircleFilled"];
const STOP: &str = "Stop reading aloud";
/// So far aside the cover is pulled for a sentence, and up for the end; and how long it is held for more.
pub const ASIDE: f32 = 26.;
const UP: f32 = 34.;
pub const REST: Duration = Duration::from_millis(400);
/// How large the cover is over the page, how far from its edges, and what of the page's foot that takes.
const OVER: f32 = 44.;
const EDGE: (f32, f32) = (16., 12.);
/// From the side of the page, where it is in the middle of that.
const BESIDE: f32 = 8.;
pub const KEEPS_CLEAR: f32 = EDGE.1 + OVER + 6.;

/// What a finger on the cover is about to do.
#[derive(Clone, Copy, PartialEq)]
enum Does {
    Opens,
    /// It went off some way that means nothing.
    Nothing,
    /// One on, or back: a sentence, or once it was held a paragraph. Not before it is far enough.
    Skips { on: bool, far: bool, long: bool },
    /// Pulled down: it pauses, or plays again. Not before it is far enough.
    Pauses(bool),
    /// The button that ends it is there; and the finger on it.
    Ends(bool),
}

pub struct Grip {
    from: Point<Pixels>,
    by: Point<Pixels>,
    does: Does,
    _rests: Task<()>,
}

/// What moves as the voice goes on and is told what to do.
pub struct Beat {
    /// From the picture that plays to the one that pauses.
    plays: Spring,
    /// The push that a button gets: how far, and which it is: one on or back, of sentences or paragraphs.
    nudge: (Spring, bool, bool),
    marker: Option<motion::Moment>,
    /// How far it is in the chapter.
    place: Spring,
    /// What was marked, and how far it is on its way from there.
    from: Option<(Vec<Rect>, Spring)>,
    grip: Option<Grip>,
    /// Where the cover is after it was let go of.
    slides: Spring,
    /// That is up, and not aside.
    falls: bool,
    /// How much the button over it says that this is it.
    strong: Cell<Spring>,
    /// Where there is room for it in the bar.
    slot: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Default for Beat {
    fn default() -> Self {
        let still = Spring::at(0.);
        Self { plays: still, nudge: (still, false, false), marker: None, place: still, from: None, grip: None, slides: still, falls: false, strong: Cell::new(still), slot: Rc::default() }
    }
}

fn part_of(heard: &Heard) -> f32 {
    (heard.at / heard.all.max(0.1)).clamp(0., 1.)
}

impl Beat {
    pub fn hears(&mut self, was: Option<&Heard>, now: Option<&Heard>) {
        let plays = now.is_some_and(|h| h.playing) as u8 as f32;
        if self.plays.to != plays {
            // Apple's come up with a little too much, Material's as all of its shapes do.
            if apple() { self.plays.aim(plays, motion::DIALOG, 0.7) } else { self.plays.send(plays, motion::TAB) }
        }
        let Some(now) = now else { return };
        let part = part_of(now);
        // It goes on by itself, a bit at a time. More than that is a jump.
        let jumps = was.is_some_and(|w| Arc::ptr_eq(&w.lines, &now.lines) && !(-0.5..2.).contains(&(now.at - w.at)));
        if motion::redux().is_some() && (jumps || self.place.now().2) { self.place.send(part, motion::DIALOG) } else { self.place = Spring::at(part) }
    }

    pub fn steps(&mut self, on: bool, sentence: bool) {
        if motion::redux().is_some() {
            if (self.nudge.1, self.nudge.2) != (on, sentence) {
                self.nudge = (Spring::at(0.), on, sentence);
            }
            self.nudge.0.push(if on { 1. } else { -1. } * if sentence { 4. } else { 6. }, motion::TAB);
        }
    }

    pub fn highlight(&mut self) {
        self.marker = motion::redux().map(|_| motion::Moment::now());
    }

    /// The cover is held.
    pub fn is_held(&self) -> bool {
        self.grip.is_some()
    }

    pub fn scrubbed(&mut self, part: f32) {
        self.place = Spring::at(part);
    }

    pub fn place(&self) -> f32 {
        self.place.now().0.clamp(0., 1.)
    }

    /// Whether there is another picture to come.
    pub fn moves(&self) -> bool {
        self.plays.now().2 || self.nudge.0.now().2 || self.place.now().2 || self.slides.now().2 || self.strong.get().now().2 || self.from.as_ref().is_some_and(|f| f.1.now().2)
    }

    /// Other words are marked. `goes`: on the page they were on; `strip`: that may only have moved.
    pub fn marks(&mut self, was: &[Rect], now: &[Rect], goes: bool, strip: bool) {
        if was == now {
            return;
        }
        let alike = |(a, b): (&Rect, &Rect)| (a.width - b.width).abs() < 0.5 && (a.height - b.height).abs() < 0.5;
        if strip && was.len() == now.len() && !now.is_empty() && was.iter().zip(now).all(alike) {
            let (x, y) = (now[0].x - was[0].x, now[0].y - was[0].y);
            self.from.iter_mut().flat_map(|f| &mut f.0).for_each(|r| (r.x, r.y) = (r.x + x, r.y + y));
            return;
        }
        let extended = goes && !was.is_empty() && !now.is_empty() && motion::redux().is_some() && mods().more_animations;
        self.from = extended.then(|| {
            let mut way = Spring::at(0.);
            way.send(1., motion::TAB);
            (self.marked(was), way)
        });
    }

    /// What is marked for now, on the way to these.
    pub fn marked(&self, to: &[Rect]) -> Vec<Rect> {
        let Some((from, way)) = self.from.as_ref().filter(|f| f.1.now().2) else { return to.to_vec() };
        between(from, to, way.now().0)
    }
}

/// Lines on their way to others, each to the one in its place. One there is no other for grows from its beginning, or goes
/// to its end.
fn between(from: &[Rect], to: &[Rect], part: f32) -> Vec<Rect> {
    (0..from.len().max(to.len()))
        .filter_map(|i| {
            let (a, b) = match (from.get(i), to.get(i)) {
                (Some(a), Some(b)) => (*a, *b),
                (Some(a), None) => (*a, Rect { x: a.x + a.width, width: 0., ..*a }),
                (None, Some(b)) => (Rect { width: 0., ..*b }, *b),
                (None, None) => return None,
            };
            let on = |a: f32, b: f32| a + (b - a) * part;
            Some(Rect { x: on(a.x, b.x), y: on(a.y, b.y), width: on(a.width, b.width).max(0.), height: on(a.height, b.height).max(0.) })
        })
        .filter(|r| r.width > 0.5)
        .collect()
}

/// Whether it all looks as Apple has it.
fn apple() -> bool {
    mods().liquid_glass && !mods().material
}

/// Asks for the next picture.
fn again() -> impl IntoElement {
    canvas(|_, _, _| (), |_, _, window, _| window.request_animation_frame()).absolute().size_0()
}

/// One of two pictures. With Animations Redux the bars of the one become the halves of the other, or on glass the one gives
/// way to the other.
pub fn picture(beat: &Beat, plays: bool, across: f32, color: Hsla) -> AnyElement {
    // Of a look's own icons, the one that is filled.
    let pause = if apple() || mods().material { "MdPause" } else { PLAIN[0] };
    drawn([pause, PLAIN[1]], beat, plays, across, color)
}

fn drawn(names: [&'static str; 2], beat: &Beat, plays: bool, across: f32, color: Hsla) -> AnyElement {
    let (part, _, moves) = beat.plays.now();
    if !moves || motion::redux().is_none() {
        return icon(names[usize::from(!plays)], across, color).into_any_element();
    }
    let disc = names == ON_DISC;
    if apple() && !disc {
        // What goes gets small and pale first.
        let one = |name: &'static str, there: f32| {
            let large = 0.5 + 0.5 * there;
            icon(name, across, color.opacity((2. * there - 0.6).clamp(0., 1.) * color.a)).absolute().inset_0().with_transformation(gpui::Transformation::scale(size(large, large)))
        };
        return div().relative().size(px(across)).flex_none().child(one(names[0], part)).child(one(names[1], 1. - part)).child(again()).into_any_element();
    }
    ui::drawn(move |b, window| {
        window.request_animation_frame();
        let part = part.clamp(0., 1.);
        // Halfway it is a little smaller.
        let scale = across / 24. * (1. - 0.6 * part * (1. - part));
        let at = |x: f32, y: f32| b.center() + point(px((x - 12.) * scale), px((y - 12.) * scale));
        // In those pictures' own units: each bar from where to where, and how high they begin; the triangle's left side and tip, and its top.
        let (bars, high, (left, tip, top)) = if disc { ([(9., 11.), (13., 15.)], 8., (10., 16., 7.5)) } else { ([(6., 10.), (14., 18.)], 5., (8., 19., 5.)) };
        let middle = ((left + tip) / 2., (top + 12.) / 2.);
        let mut path = gpui::PathBuilder::fill();
        if disc {
            let edge: Vec<_> = (0..64).map(|i| (i as f32 / 64. * TAU).sin_cos()).map(|(y, x)| at(12. + 10. * x, 12. + 10. * y)).collect();
            path.add_polygon(&edge, true);
        }
        for ((from, to), half) in bars.into_iter().zip([((left, top), middle), (middle, (tip, 12.))]) {
            let on = |bar: f32, half: f32| half + (bar - half) * part;
            let (x, y, to, low) = (on(from, half.0.0), on(high, half.0.1), on(to, half.1.0), on(high, half.1.1));
            path.add_polygon(&[at(x, y), at(to, low), at(to, 24. - low), at(x, 24. - y)], true);
        }
        if let Ok(path) = path.build() {
            window.paint_path(path, color);
        }
    }).size(px(across)).flex_none().into_any_element()
}

/// A look's own disc for them: its color, what is on it, and how round it is for how wide. Material's is a circle that
/// becomes a square with round corners while it plays, as the player of Android has it.
pub fn disc(beat: &Beat, plays: bool, t: &Theme) -> Option<(Hsla, Hsla, f32)> {
    match &t.material {
        Some(m) => {
            let part = if motion::redux().is_some() { beat.plays.now().0 } else { plays as u8 as f32 };
            Some((t.primary, m.on_primary, (0.5 - 0.22 * part).clamp(0.2, 0.5)))
        }
        None => (apple() && !t.eink).then_some((t.text, t.solid, 0.5)),
    }
}

/// The same on a disc this wide.
pub fn on_disc(beat: &Beat, plays: bool, across: f32, t: &Theme) -> AnyElement {
    // Readest's own icon has its disc in it.
    let Some((back, ink, round)) = disc(beat, plays, t) else { return drawn(ON_DISC, beat, plays, across * 1.2, t.text) };
    div().size(px(across)).flex_none().rounded(px(across * round)).bg(back).flex().items_center().justify_center().child(picture(beat, plays, (across * 0.6).round(), ink)).into_any_element()
}

/// The picture of a button that skips, which goes that way for a moment when it does.
pub fn step_picture(beat: &Beat, name: &'static str, across: f32, color: Hsla, on: bool, sentence: bool) -> AnyElement {
    let picture = icon(name, across, color);
    let (by, _, moves) = beat.nudge.0.now();
    if !moves || (beat.nudge.1, beat.nudge.2) != (on, sentence) {
        return picture.into_any_element();
    }
    // Apple's get larger more than they go.
    let (large, by) = if apple() { (1. + by.abs() * 0.05, by * 0.5) } else { (1., by) };
    picture.with_transformation(gpui::Transformation::scale(size(large, large)).with_translation(point(px(by), px(0.)))).into_any_element()
}

fn stroke(part: f32) -> (f32, f32) {
    let t = (part / 0.55).clamp(0., 1.);
    let ink = (part * 10.).min(1.) * ((1. - part) / 0.32).clamp(0., 1.);
    (t * t * (3. - 2. * t), ink)
}

#[test]
fn highlight_stroke_finishes_before_it_fades() {
    assert_eq!(stroke(0.), (0., 0.));
    assert_eq!(stroke(0.6), (1., 1.));
    assert_eq!(stroke(1.), (1., 0.));
    for i in 1..=100 {
        let (a, b) = stroke(i as f32 / 100.);
        assert!(a >= stroke((i-1) as f32 / 100.).0 && (0.0..=1.0).contains(&b));
    }
}

/// Draw one highlighter stroke underneath the pencil, then let it dry away.
pub fn marker(beat: &Beat, across: f32, color: Hsla, t: &Theme, window: &mut gpui::Window) -> AnyElement {
    let pencil = |ink| icon("PiPencilSimpleLine", across, ink);
    let Some((since, speed)) = beat.marker.zip(motion::redux()).filter(|_| !t.eink) else { return pencil(color).into_any_element() };
    let part = motion::part(since, 0., 560. / speed);
    if part >= 1. { return pencil(color).into_any_element() }
    window.request_animation_frame();
    let (drawn, strength) = stroke(part);
    let by = (drawn - 0.5) * across * 0.30 * strength;
    let lift = -across * 0.10 * strength;
    let mark = div().absolute().left(px(across * 0.08)).bottom_0().w(px(across * 0.84 * drawn)).h(px(across * 0.16)).rounded_full().bg(t.primary.opacity(0.8 * strength));
    div().relative().size(px(across)).flex_none().child(mark)
        .child(pencil(crate::material::between(color, t.primary, strength)).with_transformation(gpui::Transformation::scale(size(1., 1.)).with_translation(point(px(by), px(lift)))))
        .into_any_element()
}

/// How far the chapter is, around something: from the top on, as a clock goes.
pub fn ring(part: f32, wide: f32, t: &Theme) -> impl IntoElement {
    let (full, rest, gaps) = (if t.eink { t.text } else { t.primary }, t.text.opacity(0.15), t.material.is_some());
    ui::drawn(move |b, window| {
        let (r, middle) = (f32::from(b.size.width) / 2. - wide / 2., b.center());
        let on = |part: f32| { let (y, x) = ((part - 0.25) * TAU).sin_cos(); middle + point(px(r * x), px(r * y)) };
        let mut arc = |from: f32, to: f32, color: Hsla| {
            let mut path = gpui::PathBuilder::stroke(px(wide));
            let steps = ((to - from) * 72.).ceil().max(1.) as usize;
            path.move_to(on(from));
            (1..=steps).for_each(|i| path.line_to(on(from + (to - from) * i as f32 / steps as f32)));
            if let Ok(path) = path.build() {
                window.paint_path(path, color);
            }
            if color.a >= 1. && to - from < 1. {
                for end in [from, to] {
                    window.paint_quad(fill(Bounds::centered_at(on(end), size(px(wide), px(wide))), color).corner_radii(px(wide / 2.)));
                }
            }
        };
        // Material leaves room between what is over and what is to come.
        let gap = if gaps && part > 0. { (wide * 1.6) / (r * TAU) } else { 0. };
        if part + 2. * gap < 1. {
            arc(part + gap, 1. - gap, rest);
        }
        if part > 0. {
            arc(0., part, full);
        }
    })
    .absolute()
    .inset_0()
}

/// How far the cover goes with a finger: less and less.
pub fn gives(by: f32) -> f32 {
    22. * (1. - (-by.abs() / 34.).exp()) * by.signum()
}

/// What is behind the words over a finger, and those: `strong` once it is far enough.
pub fn skip_colors(t: &Theme, strong: bool) -> (Hsla, Hsla) {
    match &t.material {
        Some(m) if strong => (m.strong, m.on_strong),
        Some(m) => (m.menu, t.text),
        _ => (if t.eink { t.base100 } else { t.base200 }, t.text),
    }
}

/// The words over a finger, with a sign before them or `after`.
pub fn bubble(t: &Theme, sign: &'static str, says: SharedString, after: bool, (back, ink): (Hsla, Hsla), lets_through: bool) -> Stateful<Div> {
    let sign = icon(sign, 20., ink);
    div().id("over the cover").occlude().h(px(46.)).px_4().flex().items_center().gap_2().rounded_full().bg(back).text_color(ink).text_sm().font_weight(FontWeight::MEDIUM).whitespace_nowrap().cursor_pointer()
        .raised(t, Styled::shadow_lg)
        .map(|el| if !lets_through || glass(Kind::Menu, t).is_none() { el } else { el.glassy(Kind::Menu, t) })
        .map(|el| if after { el.child(says).child(sign) } else { el.child(sign).child(says) })
}

/// Has it over what the finger is on. What isn't far enough yet is pale; what is it (`there`) gets a little larger.
pub fn over_finger(id: &'static str, pill: Stateful<Div>, there: f32, strong: bool) -> impl IntoElement {
    let seen = if strong { 1. } else { 0.65 + 0.35 * there };
    let pill = ui::aside(pill, move |b, _, _| gpui::Motion { scale: 1. + 0.08 * there, around: point(b.center().x, b.bottom()), opacity: seen.min(1.), ..Default::default() });
    let over = ui::moves(id, ui::How::Tip(0., true), motion::MENU, pill);
    div().absolute().top(px(-4.)).left_1_2().child(deferred(anchored().anchor(Anchor::BottomCenter).snap_to_window_with_margin(px(12.)).child(div().pb(px(12.)).child(over))).with_priority(3))
}

impl Readest {
    /// The cover is the player, instead of a card.
    pub fn has_cover(&self) -> bool {
        mods().cover_button && self.listens().is_some()
    }

    /// It is in the corner, where the page leaves room for it.
    pub fn in_corner(&self) -> bool {
        self.has_cover() && mods().cover_place == Place::Corner
    }

    /// How far the lines at the page's foot end before its right edge, to leave room for it.
    pub fn beside_cover(&self) -> f32 {
        if self.in_corner() { self.cover_edge() + OVER + 8. } else { 0. }
    }

    /// How far it is from the page's right edge: clear of a screen's round corner.
    fn cover_edge(&self) -> f32 {
        let (outer, inset) = (self.outer(), self.inset_here().map(|i| f32::from(*i)));
        let clear = if outer.right && outer.bottom { crate::device::around().clearance(inset.bottom + EDGE.1) - inset.right } else { 0. };
        EDGE.0.max(clear)
    }

    /// What is in the bar for the headphones while the cover is the player: room for it. In a bar that is under more books
    /// than its own, the cover itself.
    pub fn cover_slot(&self, across: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        if !self.has_cover() {
            return None;
        }
        let slot = self.reader.as_ref()?.listening.beat.slot.clone();
        Some(div().flex_none().size(px(across)).map(|el| {
            if self.phone && self.parallel.cell.is_some() { el.children(self.cover_button(across, 0., cx)) } else { el.child(canvas(move |b, _, _| slot.set(Some(b)), |_, _, _, _| ()).size_full()) }
        }).into_any_element())
    }

    /// The cover: over the page's corner, and as the bars come (`shown`) on its way to its room in there.
    pub fn render_cover_player(&mut self, shown: f32, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (edge, place) = (self.cover_edge(), mods().cover_place);
        let r = self.reader.as_ref()?;
        let page = r.area.get();
        let free = match place {
            Place::Corner => point(page.size.width - px(edge + OVER / 2.), page.size.height - px(EDGE.1 + OVER / 2.)),
            // In the middle of the margin beside the text; where that is too narrow for it, at the edge, with room for a finger to
            // pull it either way.
            side => {
                let [left, _, wide, _] = r.text_area();
                let (is_left, all) = (side == Place::Left, f32::from(page.size.width));
                let margin = if is_left { left } else { all - left - wide };
                let x = if margin > OVER + 2. * BESIDE { (margin - OVER) / 2. } else { BESIDE } + OVER / 2.;
                point(px(if is_left { x } else { all - x }), page.size.height / 2.)
            }
        };
        // A finger that goes in from the edge there is the cover's, not the system's.
        let edge = page.origin + free;
        let keeps = [edge.x - px(OVER / 2. + 12.), edge.y - px(OVER / 2.), edge.x + px(OVER / 2. + 12.), edge.y + px(OVER / 2.)].map(|v| f32::from(v).round().to_string()).join(" ");
        crate::device::want("edge", if shown == 0. { keeps } else { String::new() });
        let goes = !(self.phone && self.parallel.cell.is_some());
        let slot = r.listening.beat.slot.get().filter(|_| goes && shown > 0.);
        let (part, to, wide) = slot.map_or((0., free, OVER), |s| (shown, s.center() - page.origin, s.size.width.into()));
        let at = free + (to - free) * part;
        let large = 1. + (wide / OVER - 1.) * part;
        let el = ui::aside(self.cover_button(OVER, 1. - shown, cx)?, move |b, _, _| gpui::Motion { scale: large, around: b.center(), ..Default::default() });
        let el = ui::moves("the cover comes", ui::How::Grows, motion::DIALOG, el);
        Some(div().absolute().left(at.x - px(OVER / 2.)).top(at.y - px(OVER / 2.)).size(px(OVER)).when(!goes, |el| el.opacity(1. - shown)).child(el).into_any_element())
    }

    /// The cover of what is read aloud: a press opens the player; held, or with the right button, it offers to end it; pulled
    /// aside it skips. `alone`: how much it needs something behind it.
    fn cover_button(&self, across: f32, alone: f32, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        let m = mods();
        let r = self.reader.as_ref()?;
        let heard = r.listening.heard.as_deref()?;
        let (t, beat) = (self.theme, &r.listening.beat);
        let (wide, room) = match m.cover_ring { true if t.material.is_some() => (3.5, 5.5), true => (2.5, 4.), false => (0., 0.) };
        let small = across - 2. * room;
        let cover = match self.shelf.covers.get(&r.book.hash) {
            Some(path) => crate::covers::picture(&path, small, small).size_full().rounded_full().object_fit(ObjectFit::Cover).into_any_element(),
            None => div().size_full().rounded_full().bg(t.base300).flex().items_center().justify_center().child(icon("MdMenuBook", small * 0.55, t.faint(0.6))).into_any_element(),
        };
        let held = beat.grip.is_some();
        let by = beat.grip.as_ref().map_or_else(|| beat.slides.now().0, |g| match g.does { Does::Skips { .. } => gives(g.by.x.into()), Does::Pauses(_) => gives(g.by.y.into()).max(0.), _ => 0. });
        let falls = beat.grip.as_ref().map_or(beat.falls, |g| matches!(g.does, Does::Pauses(_)));
        let app = cx.entity().downgrade();
        let hears = canvas(|b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal), move |_, area, window, _| {
            let (down, moved, up) = (app.clone(), app.clone(), app);
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && area.is_hovered(window) {
                    let _ = down.update(cx, |this, cx| match e.button {
                        MouseButton::Left => this.cover_pressed(e.position, cx),
                        MouseButton::Right => this.menu = Some(Menu::Ends),
                        _ => {}
                    });
                    let _ = down.update(cx, |_, cx| cx.notify());
                }
            });
            // Also of a press that is over before the next picture.
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = moved.update(cx, |this, cx| this.cover_pulled((e.pressed_button == Some(MouseButton::Left)).then_some(e.position), cx));
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = up.update(cx, |this, cx| this.cover_let_go(cx));
                }
            });
        });
        let back = t.material.map_or(t.base100, |m| m.high);
        let behind = (alone > 0.).then(|| div().absolute().inset(px(-3.)).rounded_full().bg(back).raised(&t, Styled::shadow_lg).glassy(Kind::Bar, &t).when(alone < 1., |el| el.opacity(alone)));
        let face = div().size_full().relative().children(behind).when(m.cover_ring, |el| el.child(ring(beat.place(), wide, &t)))
            .child(div().absolute().inset(px(room)).rounded_full().when(!heard.playing, |el| el.opacity(0.6)).when(t.eink, |el| el.border_1().border_color(t.text)).child(cover));
        let large = if held { 0.92 } else { 1. };
        Some(div().id("read aloud cover").role(Role::Button).aria_label("Open Read Aloud player").occlude().relative().flex_none().size(px(across)).cursor(CursorStyle::PointingHand)
            .when(self.dialog.is_none() && !held, |el| el.tooltip(ui::tip("Open Read Aloud player", &t)))
            .child(ui::aside(face, move |at, _, _| gpui::Motion { by: if falls { point(px(0.), px(by)) } else { point(px(by), px(0.)) }, scale: large, around: at.center(), ..Default::default() }))
            .child(div().absolute().inset(px(-6.)).child(hears.size_full()).child(ui::finger()))
            .children(self.cover_says(cx)))
    }

    /// What is said over the cover: what letting go of it does, or a button that ends it all.
    fn cover_says(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let (t, beat) = (self.theme, &self.reader.as_ref()?.listening.beat);
        let (name, says, strong, skips) = match beat.grip.as_ref().map(|g| g.does) {
            Some(Does::Ends(on)) => ("MdStop", STOP, on, None),
            Some(Does::Skips { on, far, long }) => {
                let says = match (on, long) { (true, false) => "Next Sentence", (false, false) => "Previous Sentence", (true, true) => "Next Paragraph", (false, true) => "Previous Paragraph" };
                let name = match (on, long) { (true, false) => "MdKeyboardArrowRight", (false, false) => "MdKeyboardArrowLeft", (true, true) => "MdKeyboardDoubleArrowRight", (false, true) => "MdKeyboardDoubleArrowLeft" };
                (name, says, far, Some(on))
            }
            Some(Does::Pauses(far)) => if self.reader.as_ref()?.listening.heard.as_ref()?.playing { ("MdPause", "Pause", far, Some(false)) } else { ("MdPlayArrow", "Play", far, Some(false)) },
            _ if self.menu == Some(Menu::Ends) => ("MdStop", STOP, false, None),
            _ => return None,
        };
        let mut way = beat.strong.get();
        let (there, _) = way.run(strong as u8 as f32, motion::MENU);
        beat.strong.set(way);
        let there = if motion::redux().is_some() { there } else { strong as u8 as f32 };
        let ends = skips.is_none();
        let look = if ends && strong { (t.error(), t.base100) } else { skip_colors(&t, strong && !ends) };
        let pill = bubble(&t, name, says.into(), skips == Some(true), look, !(strong && ends)).on_click(cx.listener(|this, _, _, cx| {
            this.menu = None;
            this.aloud(Aloud::Stop);
            cx.notify();
        }));
        Some(over_finger(if ends { "ends" } else { "skips" }, pill, there, ends))
    }

    /// After a while, what the finger does is another thing.
    fn cover_rests(&self, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(REST).await;
            let _ = this.update(cx, |this, cx| {
                let Some(grip) = this.reader.as_mut().and_then(|r| r.listening.beat.grip.as_mut()) else { return };
                let step = match grip.does {
                    Does::Opens => {
                        grip.does = Does::Ends(false);
                        None
                    }
                    Does::Skips { on, far: true, long: false } => {
                        grip.does = Does::Skips { on, far: true, long: true };
                        Some(on)
                    }
                    _ => return,
                };
                crate::device::ask("buzz", "medium");
                match step {
                    Some(on) => this.aloud(Aloud::Step { on, sentence: false }),
                    None => this.menu = Some(Menu::Ends),
                }
                cx.notify();
            });
        })
    }

    fn cover_pressed(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) {
        let rests = self.cover_rests(cx);
        if let Some(r) = &mut self.reader {
            r.listening.beat.grip = Some(Grip { from: at, by: Point::default(), does: Does::Opens, _rests: rests });
        }
    }

    /// The finger is here now; None when it is gone unheard.
    fn cover_pulled(&mut self, to: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let (page, Some(grip)) = (r.area.get(), &mut r.listening.beat.grip) else { return };
        let Some(to) = to else {
            // Taken away, by the system or as it left the window: that is no press.
            grip.does = Does::Nothing;
            return self.cover_let_go(cx);
        };
        grip.by = to - grip.from;
        let (x, y) = (f32::from(grip.by.x), f32::from(grip.by.y));
        // Beside the page's edge there isn't as much room to pull it.
        let aside = ASIDE.min(0.6 * f32::from(if x < 0. { grip.from.x - page.left() } else { page.right() - grip.from.x }));
        // Nor under it, where it lies in the bar at the screen's foot.
        let below = ASIDE.min(0.6 * f32::from(page.bottom() - grip.from.y).max(20.));
        let was = grip.does;
        grip.does = match was {
            Does::Opens | Does::Nothing if mods().cover_swipes && x.abs() > 8. && x.abs() > y.abs() => Does::Skips { on: x > 0., far: x.abs() > aside, long: false },
            Does::Opens | Does::Nothing if mods().cover_swipes && y > 8. => Does::Pauses(y > below),
            Does::Pauses(_) => Does::Pauses(y > below),
            Does::Opens if x.hypot(y) > 8. => Does::Nothing,
            Does::Skips { long, on, .. } => {
                // It has to be brought back before it skips again.
                let long = long && on == (x > 0.) && x.abs() > aside / 2.;
                Does::Skips { on: x > 0., far: x.abs() > aside || long, long }
            }
            Does::Ends(_) => Does::Ends(y < -UP),
            does => does,
        };
        let now = grip.does;
        if now != was {
            // Held where it is now for a while, it does more.
            if let Does::Skips { far: true, long: false, .. } = now {
                let rests = self.cover_rests(cx);
                if let Some(grip) = self.reader.as_mut().and_then(|r| r.listening.beat.grip.as_mut()) {
                    grip._rests = rests;
                }
            }
            if matches!(now, Does::Ends(true) | Does::Pauses(true) | Does::Skips { far: true, long: false, .. }) {
                crate::device::ask("buzz", "light");
            }
        }
        cx.notify();
    }

    fn cover_let_go(&mut self, cx: &mut Context<Self>) {
        let still = self.theme.eink;
        let Some(beat) = self.reader.as_mut().map(|r| &mut r.listening.beat) else { return };
        let Some(grip) = beat.grip.take() else { return };
        match grip.does {
            Does::Opens => self.dialog = Some(Dialog::Listen(View::Main)),
            Does::Nothing => {}
            Does::Ends(on) => {
                if on {
                    self.menu = None;
                    self.aloud(Aloud::Stop);
                }
            }
            Does::Pauses(far) => {
                beat.falls = true;
                beat.slides = Spring::at(if still { 0. } else { gives(grip.by.y.into()).max(0.) });
                beat.slides.aim(0., motion::TAB, 0.6);
                if far {
                    self.aloud(Aloud::Toggle);
                }
            }
            Does::Skips { on, far, long } => {
                beat.falls = false;
                beat.slides = Spring::at(if still { 0. } else { gives(grip.by.x.into()) });
                beat.slides.aim(0., motion::TAB, 0.6);
                if far && !long {
                    self.aloud(Aloud::Step { on, sentence: true });
                }
            }
        }
        cx.notify();
    }

    /// In the player: a button that ends it.
    pub fn end_button(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let el = div().id("end aloud").role(Role::Button).aria_label(STOP).w_full().h(px(48.)).flex().items_center().justify_center().gap_2().rounded(px(12.)).capsule().text_sm().font_weight(FontWeight::MEDIUM).cursor_pointer()
            .map(|el| match &t.material {
                Some(m) => el.rounded_full().bg(m.picked).text_color(m.on_picked),
                None => el.bg(t.base200).lined(&t),
            });
        let ink = t.material.map_or(t.text, |m| m.on_picked);
        let el = el.child(icon("MdStop", 20., ink)).child(STOP).on_click(cx.listener(|this, _, window, cx| {
            this.aloud(Aloud::Stop);
            this.close_dialog(window, cx);
            cx.notify();
        }));
        mods().player_end.then(|| if t.eink { el.into_any_element() } else { div().w_full().child(ui::presses("end aloud", [1., 0.96], 160., motion::EASE_OUT, el)).into_any_element() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_go_line_by_line() {
        let line = |x: f32, y: f32, width: f32| Rect { x, y, width, height: 10. };
        let (from, to) = ([line(50., 0., 50.), line(0., 20., 30.)], [line(30., 20., 70.)]);
        assert_eq!(between(&from, &to, 0.), from);
        // The one goes to the next, and what was the second's goes to its end.
        assert_eq!(between(&from, &to, 0.5), [line(40., 10., 60.), line(15., 20., 15.)]);
        assert_eq!(between(&from, &to, 1.), to);
        assert_eq!(between(&to, &from, 0.5)[1], line(0., 20., 15.));
    }

    #[test]
    fn a_strip_that_moves_takes_the_marks_along() {
        let line = |y: f32| Rect { x: 0., y, width: 30., height: 10. };
        let mut beat = Beat { from: Some((vec![line(0.)], Spring::at(0.))), ..Default::default() };
        beat.marks(&[line(20.)], &[line(5.)], true, true);
        assert_eq!(beat.from.unwrap().0, [line(-15.)]);
    }
}
