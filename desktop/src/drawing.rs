//! Drawing on the page: the tools in place of the footer, and what the pointer does while they are there.

use crate::{
    Readest,
    reader::FOOTER,
    theme::{self, Theme},
    ui::{self, Raised, icon, tip},
};
use gpui::{
    AnyElement, Bounds, Context, DispatchPhase, Div, Hsla, LineCap, LineJoin, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PathBuilder, PathStyle, Pixels,
    Point, Stateful, StrokeOptions, Window, canvas, div, fill, point, prelude::*, px, size,
};
use readest_core::{
    ink::{self, Dot, MARKER_COLORS, MARKER_WIDTHS, PEN_COLORS, PEN_WIDTHS},
    library::Settings,
    reader::Ask,
    section::Rect,
};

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
        let mut path = PathBuilder::stroke(px(self.width)).with_style(PathStyle::Stroke(StrokeOptions {
            line_width: px(self.width).into(), line_cap: LineCap::Round, line_join: LineJoin::Round, ..Default::default()
        }));
        if let [one] = self.dots[..] {
            let r = px(self.width / 2.);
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
    /// A page came that has this many lines.
    pub fn arrived(&mut self, drawn: u32) {
        self.waiting.retain(|w| w.0 > drawn);
        self.sent = self.sent.max(drawn);
    }

    /// What isn't in the page yet: the lines drawn last, and the one being drawn; and the box that is.
    pub fn over(&self, s: &Settings, page: f32) -> (Vec<Line>, Option<Rect>) {
        let mut lines: Vec<Line> = self.waiting.iter().map(|w| w.1.clone()).collect();
        match self.mode {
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
        Line { dots: self.way.clone(), color: if marker { color.opacity(ink::MARKER_ALPHA) } else { color }, width }
    }

    fn room(&self) -> Option<Rect> {
        self.way.first().zip(self.way.last()).map(|(a, b)| ink::bounds(&[*a, *b]))
    }

    /// How near to a line the eraser takes it.
    fn reach(s: &Settings, page: f32) -> f64 {
        let (marker, _, width) = tool(s);
        (width * if marker { 1. } else { 3. }).max(0.012) * f64::from(page.min(1200.))
    }
}

impl Readest {
    pub fn toggle_drawing(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        r.close_popups();
        r.bars = false;
        r.drawing = match r.drawing.take() {
            Some(_) => {
                r.ask(Ask::PickInk(None));
                None
            }
            None => {
                r.ask(Ask::NewDrawing);
                Some(Drawing { sent: r.page.as_ref().map_or(0, |p| p.drawn), ..Drawing::default() })
            }
        };
        cx.notify();
    }

    pub fn draw_from(&mut self, at: (f32, f32), cx: &mut Context<Self>) {
        let Some(d) = self.reader.as_mut().and_then(|r| r.drawing.as_mut()) else { return };
        d.options = false;
        d.way = vec![Dot::new(at.0.into(), at.1.into())];
        cx.notify();
    }

    pub fn draw_to(&mut self, at: (f32, f32), cx: &mut Context<Self>) {
        let reach = |page: f32| Drawing::reach(&self.settings, page);
        let Some(r) = &mut self.reader else { return };
        let page = r.style.width;
        let Some(d) = r.drawing.as_mut().filter(|d| !d.way.is_empty()) else { return };
        let dot = Dot::new(at.0.into(), at.1.into());
        let last = d.way[d.way.len() - 1];
        if last == dot {
            return;
        }
        d.way.push(dot);
        if d.mode == Mode::Erase {
            r.ask(Ask::Erase(vec![last, dot], reach(page)));
        }
        cx.notify();
    }

    pub fn draw_done(&mut self, cx: &mut Context<Self>) {
        let s = self.settings.clone();
        let Some(r) = &mut self.reader else { return };
        let page = r.style.width;
        let Some(d) = r.drawing.as_mut().filter(|d| !d.way.is_empty()) else { return };
        let ask = match d.mode {
            Mode::Draw => {
                let line = d.line(&s, page);
                d.sent += 1;
                d.waiting.push((d.sent, line));
                let (marker, color, width) = tool(&s);
                Ask::Draw(std::mem::take(&mut d.way), marker, color.to_owned(), width)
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

    /// The colors of a tool.
    fn ink_colors(&self, marker: bool, now: Option<&str>, cx: &mut Context<Self>, set: fn(&mut Self, &'static str)) -> Div {
        let t = self.theme;
        div().flex().items_center().gap_2().children(if marker { MARKER_COLORS } else { PEN_COLORS }.map(|color| {
            let on = now == Some(color);
            div()
                .id(color)
                .role(gpui::Role::Button)
                .aria_label(format!("Color {color}"))
                .size_7()
                .rounded_full()
                .border_2()
                .border_color(if on { t.text } else { gpui::transparent_black() })
                .p(px(2.))
                .cursor_pointer()
                .child(div().size_full().rounded_full().bg(theme::hsla(theme::read(color).unwrap_or_default())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    set(this, color);
                    cx.notify();
                }))
        }))
    }

    /// The tools, where the footer is otherwise.
    pub fn render_dock(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (t, s) = (self.theme, &self.settings);
        let d = self.reader.as_ref()?.drawing.as_ref()?;
        let (marker, color, width) = tool(s);
        let ink = theme::hsla(theme::read(color).unwrap_or(0x1a1a1a));
        let button = |name: &'static str, label: &'static str, on: bool| ui::button(name, 20., label, &t).when(on, |b| b.bg(t.base300).lined(&t));
        let pen = |name: &'static str, label: &'static str, is: &'static str, cx: &mut Context<Self>| {
            let on = d.mode == Mode::Draw && marker == (is == "marker");
            let under = on.then(|| div().absolute().bottom(px(3.)).left(px(9.)).w(px(14.)).h(px(2.)).rounded_full().bg(ink));
            button(name, label, on).relative().children(under).on_click(cx.listener(move |this, _, _, cx| {
                if !on {
                    return this.draw_with(Mode::Draw, Some(is), cx);
                }
                if let Some(d) = this.reader.as_mut().and_then(|r| r.drawing.as_mut()) {
                    d.options = !d.options;
                }
                cx.notify();
            }))
        };
        let mode = |name: &'static str, label: &'static str, is: Mode, cx: &mut Context<Self>| {
            let on = d.mode == is;
            button(name, label, on).on_click(cx.listener(move |this, _, _, cx| this.draw_with(if on { Mode::Draw } else { is }, None, cx)))
        };
        let act = |name: &'static str, label: &'static str, ask: fn() -> Ask, cx: &mut Context<Self>| button(name, label, false).on_click(cx.listener(move |this, _, _, _| this.ask(ask())));
        let options = d.options.then(|| {
            let widths = if marker { MARKER_WIDTHS } else { PEN_WIDTHS };
            let at = ((width as f32 - widths.0) / (widths.1 - widths.0)).clamp(0., 1.);
            let colors = self.ink_colors(marker, Some(color), cx, |this, color| {
                this.set(|s| if tool(s).0 { s.handwriting_marker_color = color.into() } else { s.handwriting_color = color.into() });
                if let Some(d) = this.reader.as_mut().and_then(|r| r.drawing.as_mut()) {
                    d.options = false;
                }
            });
            div().occlude().absolute().bottom(px(FOOTER + 8.)).left_3().px_3().py_2().rounded(px(16.)).bg(t.base100).raised(&t, Styled::shadow_md).flex().flex_col().gap_3()
                .when(!t.negative, |el| el.child(colors))
                .child(self.width_slider(at, cx))
        });
        let dock = div()
            .id("dock")
            .occlude()
            .absolute()
            .bottom_0()
            .left_0()
            .right_0()
            .h(px(FOOTER))
            .px_3()
            .bg(t.base100)
            .border_t_1()
            .border_color(if t.eink { t.text } else { t.base300.opacity(0.5) })
            .flex()
            .items_center()
            .justify_between()
            .child(
                div().flex().items_center().gap_2()
                    .child(pen("RiPencilLine", "Pen", "pen", cx))
                    .child(pen("RiMarkPenLine", "Marker", "marker", cx))
                    .child(mode("RiEraserLine", "Eraser", Mode::Erase, cx))
                    .child(mode(if d.mode == Mode::Pick { "PiSelectionAllFill" } else { "PiSelectionAll" }, "Select", Mode::Pick, cx))
                    .child(act("RiArrowGoBackLine", "Undo", || Ask::UndoInk, cx))
                    .child(act("RiArrowGoForwardLine", "Redo", || Ask::RedoInk, cx)),
            )
            .child(
                div().flex().items_center().gap_2()
                    .child(act("RiArrowLeftSLine", "Previous Page", || Ask::Turn(-1), cx))
                    .child(act("RiArrowRightSLine", "Next Page", || Ask::Turn(1), cx))
                    .child(button("RiSave3Line", "Save", false).on_click(cx.listener(|this, _, _, cx| {
                        // It is kept as it is drawn: this ends the drawing, and begins another one.
                        this.ask(Ask::NewDrawing);
                        this.say("Drawing saved", false, cx);
                    })))
                    .child(button("RiCloseLine", "Close", false).on_click(cx.listener(|this, _, _, cx| this.toggle_drawing(cx)))),
            );
        Some(div().absolute().inset_0().children(options).children(self.render_picked(cx)).child(dock).into_any_element())
    }

    /// The lines picked: a box round them, their colors, and a way to take them away.
    fn render_picked(&self, cx: &mut Context<Self>) -> Option<Div> {
        const WIDE: f32 = 244.;
        let t = self.theme;
        let r = self.reader.as_ref()?;
        let d = r.drawing.as_ref()?;
        let being_drawn = d.room().filter(|_| d.mode == Mode::Pick);
        let picked = r.page.as_ref()?.picked.clone().filter(|_| being_drawn.is_none());
        let room = being_drawn.or(picked.as_ref().map(|p| p.room))?;
        let frame = div().absolute().left(px(room.x)).top(px(room.y)).w(px(room.width)).h(px(room.height)).border_1().border_dashed();
        let frame = if t.eink { frame.border_color(t.text) } else { frame.border_color(t.primary).bg(t.primary.opacity(0.1)) };
        let bar = picked.map(|p| {
            let left = (room.x + (room.width - WIDE) / 2.).clamp(8., (r.style.width - WIDE - 8.).max(8.));
            let above = room.y - 44. - 8.;
            let top = if above >= 8. { above } else { room.y + room.height + 8. }.min(r.style.height - FOOTER - 60.).max(8.);
            div().occlude().absolute().left(px(left)).top(px(top)).h(px(44.)).px_3().flex().items_center().gap_2().rounded(px(16.)).bg(t.base100).raised(&t, Styled::shadow_md)
                .when(!t.negative, |el| el.child(self.ink_colors(p.marker, p.color.as_deref(), cx, |this, color| this.ask(Ask::ColorInk(color.into())))))
                .child(delete(&t).on_click(cx.listener(|this, _, _, _| this.ask(Ask::RemoveInk))))
        });
        Some(div().absolute().inset_0().child(frame).children(bar))
    }

    fn width_slider(&self, at: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
        div().id("pen-size").role(gpui::Role::Slider).aria_label("Pen Size").relative().w(px(172.)).h_4().cursor_pointer().child(line.size_full()).child(crate::ui::finger())
    }
}

fn delete(t: &Theme) -> Stateful<Div> {
    let red = if t.eink { t.text } else { theme::hsla(0xef4444) };
    div().id("delete-ink").role(gpui::Role::Button).aria_label("Delete").tooltip(tip("Delete", t)).size_8().flex().items_center().justify_center().rounded_md().cursor_pointer().hover(|s| s.opacity(0.7)).child(icon("RiDeleteBinLine", 20., red))
}
