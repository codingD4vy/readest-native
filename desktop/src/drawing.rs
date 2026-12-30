//! Drawing on the page: the tools, which float over it, and what the pointer does while they are there
//! (Readest's components/handwriting).

use crate::{
    glass::Glassy, Pull, Readest,
    theme::{self, Theme},
    ui::{self, Raised, icon, tip},
};
use gpui::{
    AnyElement, Bounds, Context, DispatchPhase, Div, HitboxBehavior, Hsla, LineCap, LineJoin, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, PathStyle, Pixels,
    Point, Stateful, StrokeOptions, TouchEvent, TouchId, TouchPhase, Window, canvas, div, fill, point, prelude::*, px, relative, size,
};
use readest_core::{
    ink::{self, Dot, MARKER_COLORS, MARKER_WIDTHS, PEN_COLORS, PEN_WIDTHS},
    library::{BarPlace, Settings},
    reader::{Ask, NARROWEST},
    section::Rect,
};
use std::{collections::HashMap, time::Instant};

/// How thick a bar is, and how far it is from the edge and from what it opens.
const BAR: f32 = 48.;
const GAP: f32 = 8.;
/// The widths at hand; the slider has the rest.
const PENS: [f64; 3] = [0.002, 0.006, 0.012];
const MARKERS: [f64; 3] = [0.02, 0.03, 0.045];
/// How wide the handle is that makes a note wider.
const GRIP: f32 = 32.;

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Mode {
    #[default]
    Draw,
    Erase,
    Pick,
}

/// A line as it is on the screen before the page has it.
#[derive(Clone)]
pub struct Line {
    dots: Vec<Dot>,
    color: Hsla,
    width: f32,
}

#[derive(Default)]
pub struct Drawing {
    mode: Mode,
    /// Where the pointer went since it was pressed.
    way: Vec<Dot>,
    /// Lines drawn, and which they are, until a page comes that has them.
    waiting: Vec<(u32, Line)>,
    sent: u32,
    options: bool,
    /// Where the tools are dragged to right now.
    dragged: Option<BarPlace>,
    contacts: Contacts,
}

/// The fingers and the pen on the page (Readest's pointerBackend). Once a pen was seen, fingers don't draw: they turn the page.
#[derive(Default)]
struct Contacts {
    pen: bool,
    fingers: HashMap<TouchId, Point<Pixels>>,
    /// Where the first of them came down, and when; how many there were; and whether they moved, or were a hand in the way.
    first: Option<(Point<Pixels>, Instant)>,
    most: usize,
    moved: bool,
    blocked: bool,
    /// What draws: whether it is a pen, and whether it is one that rubs out.
    draws: Option<(TouchId, bool, bool)>,
}

/// How the bars fit a book's size: a phone's is narrow, or low when it lies on its side.
struct Fit {
    width: f32,
    height: f32,
    /// What the system has of the top.
    top: f32,
    /// The tools stand at the side, and don't lie along the bottom.
    upright: bool,
    /// The color and width in use stand for all of them.
    compact: bool,
}

impl Fit {
    fn name(&self) -> &'static str {
        if self.upright { "upright" } else { "flat" }
    }

    /// Where the tools may go: below what goes for all of the page.
    fn room(&self) -> Rect {
        let top = self.top + BAR + GAP * 2.;
        Rect { x: GAP, y: top, width: self.width - GAP * 2., height: self.height - top - GAP }
    }

    /// The room between the bars for what is beside the ink: left, top, right and bottom.
    fn inside(&self) -> (f32, f32, f32, f32) {
        let (side, below) = if self.upright { (BAR + GAP, 0.) } else { (0., BAR + GAP) };
        (side, self.top + BAR + GAP, self.width - side, self.height - below)
    }
}

/// The color and width of the tool in use.
fn tool(s: &Settings) -> (bool, &str, f64) {
    match s.handwriting_tool.as_str() {
        "marker" => (true, &s.handwriting_marker_color, s.handwriting_marker_width),
        _ => (false, &s.handwriting_color, s.handwriting_width),
    }
}

impl Line {
    pub fn paint(&self, origin: Point<Pixels>, window: &mut Window) {
        let at = |d: &Dot| origin + point(px(d.x as f32), px(d.y as f32));
        // As broad as the pen was pressed, in parts that are about as broad all along.
        let broad = |d: &Dot| (ink::pressed(d.force) * 12.).round() as f32 / 12.;
        if self.dots.iter().any(|d| d.force.is_some()) && self.dots.len() > 1 {
            let mut from = 0;
            for to in 1..self.dots.len() {
                if to + 1 == self.dots.len() || broad(&self.dots[to]) != broad(&self.dots[from]) {
                    let dots = self.dots[from..=to].iter().map(|d| Dot { force: None, ..*d }).collect();
                    Line { dots, width: self.width * broad(&self.dots[from]), color: self.color }.paint(origin, window);
                    from = to;
                }
            }
            return;
        }
        let mut path = PathBuilder::stroke(px(self.width)).with_style(PathStyle::Stroke(StrokeOptions {
            line_width: px(self.width).into(), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default()
        }));
        if let [one] = self.dots[..] {
            let r = px(self.width * broad(&one) / 2.);
            window.paint_quad(fill(Bounds::new(at(&one) - point(r, r), size(r * 2., r * 2.)), self.color).corner_radii(r));
            return;
        }
        let Some(first) = self.dots.first() else { return };
        path.move_to(at(first));
        for pair in self.dots.windows(2).skip(1) {
            let (via, to) = (at(&pair[0]), at(&pair[1]));
            path.curve_to(point((via.x + to.x) / 2., (via.y + to.y) / 2.), via);
        }
        path.line_to(at(&self.dots[self.dots.len() - 1]));
        if let Ok(path) = path.build() {
            window.paint_path(path, self.color);
        }
    }
}

impl Drawing {
    fn mode(&self) -> Mode {
        if self.contacts.draws.is_some_and(|d| d.2) { Mode::Erase } else { self.mode }
    }

    /// A page came that has this many lines.
    pub fn arrived(&mut self, drawn: u32) {
        self.waiting.retain(|w| w.0 > drawn);
        self.sent = self.sent.max(drawn);
    }

    /// What isn't in the page yet: the lines drawn last, and the one being drawn; and the box that is.
    pub fn over(&self, s: &Settings, page: f32) -> (Vec<Line>, Option<Rect>) {
        let mut lines: Vec<Line> = self.waiting.iter().map(|w| w.1.clone()).collect();
        match self.mode() {
            Mode::Draw if !self.way.is_empty() => lines.push(self.line(s, page)),
            Mode::Pick => return (lines, self.room()),
            _ => {}
        }
        (lines, None)
    }

    fn line(&self, s: &Settings, page: f32) -> Line {
        let (marker, color, width) = tool(s);
        let color = theme::hsla(theme::read(color).unwrap_or(0x1a1a1a));
        let width = ink::width_on(page.into(), width, marker) as f32 * page;
        let dots = self.way.iter().map(|d| if marker { Dot { force: None, ..*d } } else { *d }).collect();
        Line { dots, color: if marker { color.opacity(ink::MARKER_ALPHA) } else { color }, width }
    }

    fn room(&self) -> Option<Rect> {
        self.way.first().zip(self.way.last()).map(|(a, b)| ink::bounds(&[*a, *b]))
    }

    /// How near to a line the eraser takes it.
    fn reach(s: &Settings, page: f32) -> f64 {
        let (marker, _, width) = tool(s);
        (width * if marker { 1. } else { 3. }).max(0.012) * f64::from(page)
    }
}

/// A place of the pointer on what there is to draw on.
fn dot(at: (f32, f32), force: Option<f32>, on: Rect) -> Dot {
    Dot { force: force.map(|f| f.abs().into()), ..Dot::new(at.0.clamp(on.x, on.x + on.width).into(), at.1.clamp(on.y, on.y + on.height).into()) }
}

impl Readest {
    pub fn toggle_drawing(&mut self, cx: &mut Context<Self>) {
        if self.reflow_mode() == Some(true) { return }
        let Some(r) = &mut self.reader else { return };
        r.close_popups();
        r.bars = false;
        let on = r.drawing.is_none();
        r.drawing = on.then(|| Drawing { sent: r.page.as_ref().map_or(0, |p| p.drawn), ..Drawing::default() });
        r.ask(Ask::Pen(on));
        cx.notify();
    }

    /// Where there is something to draw on.
    fn board(&self) -> Rect {
        self.reader.as_ref().map_or(Rect::default(), |r| r.page.as_ref().map_or(Rect { x: 0., y: 0., width: r.style.width, height: r.style.height }, |p| p.board))
    }

    pub fn draw_from(&mut self, at: (f32, f32), force: Option<f32>, cx: &mut Context<Self>) {
        let on = self.board();
        let Some(d) = self.reader.as_mut().and_then(|r| r.drawing.as_mut()) else { return };
        d.options = false;
        d.way = vec![dot(at, force, on)];
        cx.notify();
    }

    pub fn draw_to(&mut self, at: (f32, f32), force: Option<f32>, cx: &mut Context<Self>) {
        let on = self.board();
        let reach = Drawing::reach(&self.settings, on.width);
        let Some(r) = &mut self.reader else { return };
        let Some(d) = r.drawing.as_mut().filter(|d| !d.way.is_empty()) else { return };
        let dot = dot(at, force, on);
        let last = d.way[d.way.len() - 1];
        if last == dot {
            return;
        }
        d.way.push(dot);
        if d.mode() == Mode::Erase {
            r.ask(Ask::Erase(vec![last, dot], reach));
        }
        cx.notify();
    }

    /// A finger or a pen on the page: it draws, or it is one of several that take back what was drawn, or one that turns the page.
    fn draw_touched(&mut self, e: &TouchEvent, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let (at, rtl) = (r.at(e.position), r.rtl());
        let along = r.page.as_ref().is_some_and(|p| p.strip.is_some() && !p.sideways);
        let Some(d) = &mut r.drawing else { return };
        let (c, pen) = (&mut d.contacts, e.force.is_some());
        let (rubs, draws) = (e.force.is_some_and(|f| f < 0.), c.draws.filter(|d| d.0 == e.id));
        match e.phase {
            TouchPhase::Started => {
                if pen {
                    c.pen = true;
                    c.blocked |= !c.fingers.is_empty();
                } else {
                    if c.fingers.is_empty() {
                        (c.first, c.most, c.moved) = (Some((e.position, Instant::now())), 0, false);
                        c.blocked = c.draws.is_some_and(|d| d.1);
                    }
                    c.fingers.insert(e.id, e.position);
                    c.most = c.most.max(c.fingers.len());
                }
                // A finger that drew was one of two, or the hand with the pen.
                if c.draws.is_some_and(|d| !d.1) && (pen || c.fingers.len() > 1) {
                    c.draws = None;
                    d.way.clear();
                    cx.notify();
                }
                if !pen && (c.pen || c.most > 1 || c.blocked) || c.draws.is_some() {
                    return;
                }
                c.draws = Some((e.id, pen, rubs));
                self.draw_from(at, e.force, cx);
            }
            TouchPhase::Moved => {
                c.moved |= c.fingers.get(&e.id).is_some_and(|from| (e.position - *from).magnitude() > 12.);
                let Some((id, _, rubbed)) = draws else { return };
                if rubs != rubbed {
                    self.draw_done(cx);
                    if let Some(d) = self.reader.as_mut().and_then(|r| r.drawing.as_mut()) {
                        d.contacts.draws = Some((id, pen, rubs));
                    }
                    return self.draw_from(at, e.force, cx);
                }
                self.draw_to(at, e.force, cx);
            }
            TouchPhase::Ended => {
                if c.fingers.remove(&e.id).is_some() && c.fingers.is_empty() && !c.blocked && let Some((from, since)) = c.first {
                    let (by, turns) = (e.position - from, c.most == 1 && c.pen);
                    let (x, y) = (f32::from(by.x), f32::from(by.y));
                    let ask = if turns && by.magnitude() >= 40. {
                        let to = if along { -y } else if rtl { x } else { -x };
                        ((y.abs() > x.abs()) == along).then_some(Ask::Turn(to.signum() as isize))
                    } else if !c.moved && since.elapsed().as_millis() < 300 {
                        match c.most { 2 => Some(Ask::UndoInk), 3 => Some(Ask::RedoInk), _ => None }
                    } else {
                        None
                    };
                    ask.into_iter().for_each(|ask| r.ask(ask));
                }
                if draws.is_some() {
                    self.draw_done(cx);
                    if let Some(d) = self.reader.as_mut().and_then(|r| r.drawing.as_mut()) {
                        d.contacts.draws = None;
                    }
                }
            }
            TouchPhase::Cancelled => {
                c.blocked |= c.fingers.remove(&e.id).is_some();
                if draws.is_some() {
                    c.draws = None;
                    d.way.clear();
                    cx.notify();
                }
            }
        }
    }

    /// Where fingers and a pen draw.
    pub fn draws_touched(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let app = cx.entity();
        canvas(|b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal), move |_, hitbox, window, _| {
            window.on_mouse_event(move |e: &TouchEvent, phase, window, cx| {
                let known = |this: &Self| this.reader.as_ref().and_then(|r| r.drawing.as_ref()).is_some_and(|d| d.contacts.fingers.contains_key(&e.id) || d.contacts.draws.is_some_and(|d| d.0 == e.id));
                if phase == DispatchPhase::Bubble && if e.phase == TouchPhase::Started { hitbox.is_hovered(window) } else { known(app.read(cx)) } {
                    window.prevent_default();
                    cx.stop_propagation();
                    app.update(cx, |this, cx| this.draw_touched(e, cx));
                }
            });
        })
        .absolute()
        .inset_0()
    }

    pub fn draw_done(&mut self, cx: &mut Context<Self>) {
        let (s, page) = (self.settings.clone(), self.board().width);
        let Some(r) = &mut self.reader else { return };
        let Some(d) = r.drawing.as_mut().filter(|d| !d.way.is_empty()) else { return };
        let ask = match d.mode() {
            Mode::Draw => {
                let line = d.line(&s, page);
                let broad = line.width.into();
                d.sent += 1;
                d.waiting.push((d.sent, line));
                let (marker, color, _) = tool(&s);
                Ask::Draw(std::mem::take(&mut d.way), marker, color.to_owned(), broad)
            }
            Mode::Erase => Ask::Erase(std::mem::take(&mut d.way), Drawing::reach(&s, page)),
            Mode::Pick => Ask::PickInk(d.room()),
        };
        d.way.clear();
        r.ask(ask);
        cx.notify();
    }

    fn draw_with(&mut self, mode: Mode, tool: Option<&'static str>, cx: &mut Context<Self>) {
        if let Some(tool) = tool {
            self.set(|s| s.handwriting_tool = tool.into());
        }
        if let Some(d) = self.reader.as_mut().and_then(|r| r.drawing.as_mut()) {
            (d.mode, d.options) = (mode, false);
        }
        self.ask(Ask::PickInk(None));
        cx.notify();
    }

    fn fit(&self) -> Option<Fit> {
        let r = self.reader.as_ref()?;
        let (width, height) = (r.style.width, r.style.height);
        Some(Fit { width, height, top: self.under_status().into(), upright: width >= 600., compact: width < 600. || height < 520. })
    }

    /// The colors of a tool: all, or so many with the one in use among them. Ink has none to offer.
    fn ink_colors(&self, marker: bool, now: Option<&str>, count: usize, cx: &mut Context<Self>, set: fn(&mut Self, &'static str)) -> Vec<AnyElement> {
        if self.theme.negative {
            return Vec::new();
        }
        let all = if marker { MARKER_COLORS } else { PEN_COLORS };
        let mut some = all[..count].to_vec();
        if let Some(own) = all.iter().find(|c| now == Some(**c)).filter(|c| !some.contains(c)) {
            some[count - 1] = own;
        }
        some.into_iter().map(|color| {
            let swatch = div().size(px(ui::big(20.))).rounded_full().bg(theme::hsla(theme::read(color).unwrap_or_default())).flex().items_center().justify_center();
            div()
                .id(color)
                .role(gpui::Role::Button)
                .aria_label(format!("Ink Color {color}"))
                .size_8()
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(swatch.when(now == Some(color), |el| el.child(icon("FaCheck", ui::big(10.), gpui::white()))))
                .on_click(cx.listener(move |this, _, _, cx| {
                    set(this, color);
                    cx.notify();
                }))
                .into_any_element()
        }).collect()
    }

    /// The tools, what goes for all of the page, and what is beside the ink that is picked.
    pub fn render_dock(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        self.reader.as_ref()?.drawing.as_ref()?;
        let fit = self.fit()?;
        let (tools, picked, actions) = (self.render_tools(&fit, cx), self.render_picked(&fit, cx), self.render_actions(&fit, cx));
        Some(div().absolute().inset_0().children(tools).children(picked).children(actions).into_any_element())
    }

    fn render_tools(&self, fit: &Fit, cx: &mut Context<Self>) -> Option<Div> {
        let (t, s) = (self.theme, &self.settings);
        let d = self.reader.as_ref()?.drawing.as_ref()?;
        let (marker, color, width) = tool(s);
        let ink = theme::hsla(theme::read(color).unwrap_or(0x1a1a1a));
        let drawn = |width: f64| div().w_5().h(px((width * if marker { 300. } else { 600. }).round().max(1.) as f32)).rounded_full().bg(t.text);
        let pen = |name: &'static str, label: &'static str, is: &'static str, cx: &mut Context<Self>| {
            let on = d.mode == Mode::Draw && marker == (is == "marker");
            pill(label, on, true, &t).child(icon(name, 18., t.text)).on_click(cx.listener(move |this, _, _, cx| {
                if on { this.ink_options(cx) } else { this.draw_with(Mode::Draw, Some(is), cx) }
            }))
        };
        let mode = |name: &'static str, label: &'static str, is: Mode, cx: &mut Context<Self>| {
            let on = d.mode == is;
            pill(label, on, true, &t).child(icon(name, 18., t.text)).on_click(cx.listener(move |this, _, _, cx| this.draw_with(if on { Mode::Draw } else { is }, None, cx)))
        };
        let rule = || div().flex_none().bg(t.base300).map(|el| if fit.upright { el.h(px(1.)).w_7() } else { el.h_7().w(px(1.)) });
        let set = |this: &mut Self, color: &'static str| {
            this.set(|s| if tool(s).0 { s.handwriting_marker_color = color.into() } else { s.handwriting_color = color.into() });
            if let Some(d) = this.reader.as_mut().and_then(|r| r.drawing.as_mut()) {
                d.options = false;
            }
        };
        let handle = div()
            .id("Drag to move")
            .role(gpui::Role::Button)
            .aria_label("Drag to move")
            .tooltip(tip("Drag to move", &t))
            .flex_none()
            .flex()
            .items_center()
            .justify_center()
            .map(|el| if fit.upright { el.h_8().w_10() } else { el.h_10().w_8() })
            .cursor(gpui::CursorStyle::OpenHand)
            .child(ui::finger())
            .child(icon("MdDragIndicator", 20., if t.eink { t.text } else { t.faint(0.6) }).when(fit.upright, |i| i.with_transformation(gpui::Transformation::rotate(gpui::percentage(0.25)))));
        let mut items: Vec<AnyElement> = vec![
            pen("RiPencilLine", "Pen", "pen", cx).into_any_element(),
            pen("RiMarkPenLine", "Marker", "marker", cx).into_any_element(),
            mode("RiEraserLine", "Eraser", Mode::Erase, cx).into_any_element(),
            mode(if d.mode == Mode::Pick { "PiSelectionAllFill" } else { "PiSelectionAll" }, "Select", Mode::Pick, cx).into_any_element(),
            rule().into_any_element(),
        ];
        // How long the bar is: what is in it, with 2 px between, and 4 at each end.
        let mut long = 32. + 4. * 40. + 1.;
        if fit.compact {
            long += 40.;
            let dot = div().size_3p5().rounded_full().bg(ink);
            items.push(pill("Pen Size", false, true, &t).child(div().flex().flex_col().items_center().gap_1().child(dot).child(drawn(width))).on_click(cx.listener(|this, _, _, cx| this.ink_options(cx))).into_any_element());
        } else {
            let colors = self.ink_colors(marker, Some(color), 3, cx, set);
            long += 32. * colors.len() as f32 + 1. + 3. * 40.;
            items.extend(colors);
            items.push(rule().into_any_element());
            items.extend(if marker { MARKERS } else { PENS }.into_iter().zip(["Pen Size 1", "Pen Size 2", "Pen Size 3"]).map(|(w, label)| {
                pill(label, w == width, true, &t).child(drawn(w)).on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| if tool(s).0 { s.handwriting_marker_width = w } else { s.handwriting_width = w });
                    cx.notify();
                })).into_any_element()
            }));
        }
        long += 2. * items.len() as f32 + 8.;
        let bar = if fit.upright { (BAR, long) } else { (long, BAR) };
        let place = d.dragged.or(s.handwriting_tools_places.get(fit.name()).copied());
        let room = fit.room();
        let (left, top) = match place {
            // A book too low for the bar has it at the bottom, not beyond.
            Some(p) => (room.x + (room.width - bar.0) * p.x, room.y + ((room.height - bar.1) * p.y).min(room.height - bar.1)),
            None if fit.upright => (GAP, (fit.height - bar.1) / 2.),
            None => ((fit.width - bar.0) / 2., fit.height - GAP - bar.1),
        };
        let corner = (left, top);
        let handle = handle.on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
            cx.stop_propagation();
            let Some(r) = &mut this.reader else { return };
            let at = r.at(e.position);
            if let Some(d) = &mut r.drawing {
                d.options = false;
            }
            this.pull = Some(Pull::Tools { off: (corner.0 - at.0, corner.1 - at.1), bar });
            cx.notify();
        }));
        let options = d.options.then(|| {
            const WIDE: f32 = 5. * 32. + 26.;
            let widths = if marker { MARKER_WIDTHS } else { PEN_WIDTHS };
            let at = ((width as f32 - widths.0) / (widths.1 - widths.0)).clamp(0., 1.);
            let colors = self.ink_colors(marker, Some(color), 5, cx, set);
            floats(&t).absolute().w(px(WIDE)).rounded(px(16.)).px_3().py_2().flex().flex_col().gap_3()
                // Towards the middle of the page.
                .map(|el| match place {
                    Some(p) if fit.upright && p.x > 0.5 => el.top_0().right(relative(1.)).mr_2(),
                    _ if fit.upright => el.top_0().left(relative(1.)).ml_2(),
                    Some(p) if p.y < 0.5 => el.top(relative(1.)).mt_2().left(px((bar.0 - WIDE) / 2.)),
                    _ => el.bottom(relative(1.)).mb_2().left(px((bar.0 - WIDE) / 2.)),
                })
                .when(!colors.is_empty(), |el| el.child(div().flex().children(colors)))
                .child(if marker {
                    // One whose end is reached stays there to be pressed.
                    let step = |name: &'static str, label: &'static str, by: f64, cx: &mut Context<Self>| {
                        let to = ((width + by) * 2000.).round() / 2000.;
                        let can = to >= f64::from(widths.0) - 1e-6 && to <= f64::from(widths.1) + 1e-6;
                        ui::mute_button(name, 16., label.into(), &t).size(px(44.)).flex_none().rounded_full().when(!can, |el| el.opacity(0.4)).on_click(cx.listener(move |this, _, _, cx| {
                            if can {
                                this.set(|s| s.handwriting_marker_width = to);
                                cx.notify();
                            }
                        }))
                    };
                    div().flex().items_center().justify_between().mx(px(-8.))
                        .child(step("FiMinus", "Decrease", -0.0005, cx))
                        .child(self.width_slider(at, 84., cx))
                        .child(step("FiPlus", "Increase", 0.0005, cx))
                } else {
                    div().child(self.width_slider(at, 160., cx))
                })
        });
        Some(
            floats(&t).absolute().left(px(left)).top(px(top)).w(px(bar.0)).h(px(bar.1)).rounded(px(24.)).p(px(3.)).flex().items_center().gap(px(2.))
                .when(fit.upright, |el| el.flex_col())
                .child(handle)
                .children(items)
                .children(options),
        )
    }

    fn ink_options(&mut self, cx: &mut Context<Self>) {
        if let Some(d) = self.reader.as_mut().and_then(|r| r.drawing.as_mut()) {
            d.options = !d.options;
        }
        cx.notify();
    }

    /// The tools go along with the pointer, `done` once it lets go of them.
    pub fn drag_tools(&mut self, off: (f32, f32), bar: (f32, f32), to: Point<Pixels>, done: bool) {
        let Some(fit) = self.fit() else { return };
        let Some(r) = &mut self.reader else { return };
        let (at, room) = (r.at(to), fit.room());
        let share = |at: f32, room: f32| if room > 0. { (at / room).clamp(0., 1.) } else { 0. };
        let place = BarPlace { x: share(at.0 + off.0 - room.x, room.width - bar.0), y: share(at.1 + off.1 - room.y, room.height - bar.1) };
        let Some(d) = &mut r.drawing else { return };
        d.dragged = (!done).then_some(place);
        if done {
            self.set(|s| { s.handwriting_tools_places.insert(fit.name().into(), place); });
        }
    }

    /// What goes for all of the page: paging, taking back, and to be done.
    fn render_actions(&self, fit: &Fit, cx: &mut Context<Self>) -> Option<Div> {
        let t = self.theme;
        let r = self.reader.as_ref()?;
        let (undo, redo) = r.page.as_ref()?.undoes;
        let act = |name: &'static str, label: &'static str, on: bool, ask: Box<dyn Fn() -> Ask>, cx: &mut Context<Self>| {
            pill(label, false, on, &t).child(icon(name, 18., t.text)).when(on, |el| el.on_click(cx.listener(move |this, _, _, _| this.ask(ask()))))
        };
        // Pages turn by the side they are on, as by the reader's own buttons.
        let (left, right) = if r.rtl() { (("Next Page", 1), ("Previous Page", -1)) } else { (("Previous Page", -1), ("Next Page", 1)) };
        Some(
            floats(&t).absolute().top(px(fit.top + GAP)).right(px(GAP)).h(px(BAR)).rounded(px(24.)).p(px(3.)).flex().items_center().gap(px(2.))
                .when(!r.drawing.as_ref().is_some_and(|d| d.contacts.pen), |el| el.child(div().flex().child(act("RiArrowLeftSLine", left.0, true, Box::new(move || Ask::Turn(left.1)), cx)).child(act("RiArrowRightSLine", right.0, true, Box::new(move || Ask::Turn(right.1)), cx))))
                .child(act("RiArrowGoBackLine", "Undo", undo, Box::new(|| Ask::UndoInk), cx))
                .child(act("RiArrowGoForwardLine", "Redo", redo, Box::new(|| Ask::RedoInk), cx))
                .child(
                    div().id("Done").role(gpui::Role::Button).aria_label("Done").h_10().flex_none().px_4().flex().items_center().rounded_full().bg(t.text).text_color(t.solid).text_sm().font_weight(gpui::FontWeight::SEMIBOLD).cursor_pointer()
                        .hover(|s| s.opacity(0.9)).child("Done").on_click(cx.listener(|this, _, _, cx| this.toggle_drawing(cx))),
                ),
        )
    }

    /// The lines picked: a box round them, their colors, and a way to take them away; and a handle on a note in the
    /// margin, for how wide it is.
    fn render_picked(&self, fit: &Fit, cx: &mut Context<Self>) -> Option<Div> {
        const HIGH: f32 = 42.;
        let t = self.theme;
        let r = self.reader.as_ref()?;
        let d = r.drawing.as_ref()?;
        let being_drawn = d.room().filter(|_| d.mode == Mode::Pick);
        let picked = r.page.as_ref()?.picked.clone().filter(|_| being_drawn.is_none());
        let room = being_drawn.or(picked.as_ref().map(|p| p.room))?;
        let frame = div().absolute().left(px(room.x)).top(px(room.y)).w(px(room.width)).h(px(room.height)).border_1().border_dashed();
        let frame = if t.eink { frame.border_color(t.text) } else { frame.border_color(t.primary).bg(t.primary.opacity(0.1)) };
        // Beside the note, or over its edge where the page ends.
        let grip = picked.as_ref().and_then(|p| p.width).map(|w| {
            let beside = if w.left { room.x - GRIP } else { room.x + room.width };
            div().id("Note Width").role(gpui::Role::Slider).aria_label("Note Width").occlude().absolute().left(px(beside.clamp(0., fit.width - GRIP))).top(px(room.y + ((room.height - 44.) / 2.).min(0.))).w(px(GRIP)).h(px(room.height.max(44.)))
                .flex().items_center().justify_center().cursor(gpui::CursorStyle::ResizeLeftRight)
                .child(ui::finger())
                .child(div().h_8().w(px(6.)).rounded_full().bg(t.text))
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    this.pull = Some(Pull::Note { from: e.position.x.into(), width: w.now, left: w.left });
                    cx.notify();
                }))
        });
        let bar = picked.map(|p| {
            let colors = self.ink_colors(p.marker, p.color.as_deref(), 5, cx, |this, color| this.ask(Ask::ColorInk(color.into())));
            let wide = 32. * colors.len() as f32 + if colors.is_empty() { 0. } else { 8. } + 32. + 26.;
            // Over the ink, or under it near the top.
            let (left, top, right, bottom) = fit.inside();
            let x = (room.x + (room.width - wide) / 2.).min(right - wide - GAP).max(left + GAP);
            let above = room.y - HIGH - GAP;
            let y = if above >= top + GAP { above } else { room.y + room.height + GAP }.min(bottom - HIGH - GAP).max(top + GAP);
            floats(&t).absolute().left(px(x.round())).top(px(y.round())).h(px(HIGH)).px_3().flex().items_center().rounded(px(16.))
                .child(div().flex().children(colors))
                .child(delete(&t).when(!t.negative, |el| el.ml_2()).on_click(cx.listener(|this, _, _, _| this.ask(Ask::RemoveInk))))
        });
        Some(div().absolute().inset_0().child(frame).children(grip).children(bar))
    }

    /// The note picked is made as wide as its handle is dragged.
    pub fn widen_note(&mut self, from: f32, width: f32, left: bool, to: Pixels, done: bool) {
        let by = (f32::from(to) - from) * if left { -1. } else { 1. };
        self.ask(Ask::WidenNote((width + by).max(NARROWEST), done));
    }

    /// A note from a margin that had no room for it, as it was written, over the text until the next tap.
    pub fn render_unfolded(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let fit = self.fit()?;
        let note = self.reader.as_ref()?.unfolded.as_ref()?;
        let (below, upper) = (note.mark.y + note.mark.height + GAP, note.mark.y < fit.height / 2.);
        let most = if upper { fit.height - below - GAP } else { note.mark.y - fit.top - GAP * 2. } - GAP * 2.;
        let by = (most / note.size.1).min((fit.width - GAP * 2. - 14.) / note.size.0).clamp(0.05, 1.);
        let paper = on_paper(&t).absolute().p(px(6.)).child(gpui::img(note.picture.clone()).w(px(note.size.0 * by)).h(px(note.size.1 * by))).when(!t.eink, |el| el.shadow_lg())
            .map(|el| if upper { el.top(px(below)) } else { el.bottom(px(fit.height - note.mark.y + GAP)) })
            .map(|el| if note.left { el.left(px(GAP)) } else { el.right(px(GAP)) });
        let close = cx.listener(|this: &mut Self, _: &MouseDownEvent, _, cx| {
            if let Some(r) = &mut this.reader {
                r.unfolded = None;
            }
            cx.stop_propagation();
            cx.notify();
        });
        Some(div().absolute().inset_0().occlude().on_any_mouse_down(close).child(paper).into_any_element())
    }

    fn width_slider(&self, at: f32, wide: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let this = cx.entity().downgrade();
        let line = canvas(|_, _, _| (), move |b, _, window, cx| {
            let held = window.use_keyed_state("pen size", cx, |_, _| false);
            let bar = Bounds::new(b.origin + point(px(0.), px(6.)), size(b.size.width, px(4.)));
            window.paint_quad(fill(bar, t.text.opacity(0.2)).corner_radii(px(2.)));
            let x = (b.size.width - px(16.)) * at;
            window.paint_quad(fill(Bounds::new(bar.origin, size(x + px(8.), px(4.))), t.text).corner_radii(px(2.)));
            window.paint_quad(fill(Bounds::new(b.origin + point(x, px(0.)), size(px(16.), px(16.))), t.text).corner_radii(px(8.)));
            let go = move |p: Point<Pixels>, cx: &mut gpui::App| {
                let at = f64::from(((p.x - b.origin.x - px(8.)) / (b.size.width - px(16.))).clamp(0., 1.));
                let _ = this.update(cx, |this, cx| {
                    this.set(|s| {
                        let marker = tool(s).0;
                        let (least, most) = if marker { MARKER_WIDTHS } else { PEN_WIDTHS };
                        // In steps of a two-thousandth of the page.
                        let to = ((f64::from(least) + at * f64::from(most - least)) * 2000.).round() / 2000.;
                        if marker { s.handwriting_marker_width = to } else { s.handwriting_width = to }
                    });
                    cx.notify();
                });
            };
            let (press, drag, moved) = (held.clone(), held.clone(), go.clone());
            window.on_mouse_event(move |e: &MouseDownEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && e.button == MouseButton::Left && b.contains(&e.position) {
                    press.update(cx, |held, _| *held = true);
                    go(e.position, cx);
                }
            });
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && *drag.read(cx) {
                    moved(e.position, cx);
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture && *held.read(cx) {
                    held.update(cx, |held, _| *held = false);
                }
            });
        });
        div().id("pen-size").role(gpui::Role::Slider).aria_label("Pen Size").relative().w(px(wide)).h_4().cursor_pointer().child(line.size_full()).child(crate::ui::finger())
    }
}

/// Ink is dark in every theme, so what it is on by itself is light in every one.
pub fn on_paper(t: &Theme) -> Div {
    div().rounded_md().border_1().border_color(if t.eink { t.text } else { t.base300 }).bg(gpui::white())
}

/// Something that floats over the page, and that no line is drawn under.
fn floats(t: &Theme) -> Div {
    let el = div().occlude().bg(t.base100).border_1();
    if t.eink { el.border_color(t.text) } else { el.border_color(t.base300.opacity(0.5)).shadow_md() }
}

/// A round button of a bar; `active` is a choice that stays on.
fn pill(label: &'static str, active: bool, on: bool, t: &Theme) -> Stateful<Div> {
    let hover = t.base200;
    div()
        .id(label)
        .role(gpui::Role::Button)
        .aria_label(label)
        .tooltip(tip(label, t))
        .size_10()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .when(active, |el| el.bg(t.base300).lined(t))
        .when(!on, |el| el.opacity(0.4))
        .when(on, |el| el.cursor_pointer())
        .when(on && !active && !t.eink, |el| el.hover(move |s| s.bg(hover)))
}

fn delete(t: &Theme) -> Stateful<Div> {
    let red = if t.eink { t.text } else { t.error() };
    div().id("delete-ink").role(gpui::Role::Button).aria_label("Delete").tooltip(tip("Delete", t)).size_8().flex().items_center().justify_center().rounded_md().capsule().cursor_pointer().map(|el| { let hover = t.base200; if t.eink { el } else { el.hover(move |s| s.bg(hover)) } }).child(icon("RiDeleteBinLine", 16., red))
}
