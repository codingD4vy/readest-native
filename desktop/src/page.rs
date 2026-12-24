//! What is on the page: its picture, highlights and notes, and the popup for what is selected.

use crate::{
    Readest,
    field::{Field, Typed},
    theme::{self, COLORS},
    ui::{self, icon, shadow},
};
use gpui::{
    AnyElement, Bounds, Context, Corners, Div, Focusable, FontWeight, Hsla, PathBuilder, Pixels, Window, canvas, div, fill, point,
    prelude::*, px, size,
};
use readest_core::{
    reader::{Ask, Tile},
    section::Rect,
};

const WIDE: f32 = 300.;
const HIGH: f32 = 44.;
const EDITOR: f32 = 180.;

/// A highlight as it is on the page.
fn mark(style: &str, color: Hsla, opacity: f32, r: Bounds<Pixels>, window: &mut Window) {
    let bottom = r.origin.y + r.size.height;
    match style {
        "underline" => window.paint_quad(fill(Bounds::new(point(r.origin.x, bottom - px(1.)), size(r.size.width, px(2.))), color)),
        "squiggly" => {
            let (step, up) = (px(3.), px(3.));
            let mut line = PathBuilder::stroke(px(1.6));
            line.move_to(point(r.origin.x, bottom + px(1.)));
            for i in 1..=(r.size.width / step) as usize {
                line.line_to(point(r.origin.x + step * i as f32, bottom + px(1.) - if i % 2 == 1 { up } else { px(0.) }));
            }
            if let Ok(line) = line.build() {
                window.paint_path(line, color);
            }
        }
        _ => window.paint_quad(fill(r, color.opacity(opacity))),
    }
}

/// The bookmark at the page's top right.
pub fn ribbon() -> impl IntoElement {
    canvas(
        |_, _, _| (),
        |b, _, window, _| {
            let at = |x: f32, y: f32| b.origin + point(b.size.width * x, b.size.height * y);
            let mut path = PathBuilder::fill();
            path.move_to(at(0., 0.));
            for (x, y) in [(1., 0.), (1., 1.), (0.5, 0.78), (0., 1.)] {
                path.line_to(at(x, y));
            }
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, theme::hsla(0xf44336));
            }
        },
    )
    .absolute()
    .top_0()
    .right_0()
    .w(px(25.))
    .h(px(44.))
}

impl Readest {
    pub fn render_page(&self) -> impl IntoElement + use<> {
        let t = self.theme;
        let r = self.reader.as_ref().expect("an open book");
        let (page, area, fixed) = (r.page.clone(), r.area.clone(), r.fixed);
        let selection = r.selection.as_ref().map(|s| s.rects.clone()).unwrap_or_default();
        let opacity = self.settings.highlight_opacity;
        canvas(|_, _, _| (), move |bounds, _, window, _| {
            area.set(bounds);
            let Some(page) = &page else { return };
            let quad = |r: &Rect| Bounds::new(bounds.origin + point(px(r.x), px(r.y)), size(px(r.width), px(r.height)));
            let marks = |tile: &Tile<_>, over: bool, window: &mut Window| {
                let here = |r: &&Rect| tile.rect.contains(r.x + r.width / 2., r.y + r.height / 2.) && tile.covers(r) == over;
                for h in &page.highlights {
                    for r in h.rects.iter().filter(here) {
                        mark(&h.style, theme::highlight(&h.color), opacity, quad(r), window);
                    }
                }
                for r in selection.iter().filter(here) {
                    window.paint_quad(fill(quad(r), t.text.opacity(0.25)));
                }
                for r in page.found.iter().filter(here) {
                    let red = theme::hsla(0xff0000);
                    window.paint_quad(fill(quad(r), red.opacity(0.)).corner_radii(px(3.)).border_widths(px(2.)).border_color(red));
                }
            };
            // A strip goes under the line above it.
            let top = px(page.strip.unwrap_or(0.));
            let seen = Bounds::new(bounds.origin + point(px(0.), top), size(bounds.size.width, bounds.size.height - top));
            window.with_content_mask(Some(gpui::ContentMask { bounds: seen, ..Default::default() }), |window| {
                let last = page.tiles.len().saturating_sub(1);
                for (i, tile) in page.tiles.iter().enumerate() {
                    // At its own size: while the window is resized the last page stays sharp, not stretched.
                    let pixels = tile.image.size(0);
                    let own = |v: gpui::DevicePixels| px(i32::from(v) as f32 / window.scale_factor());
                    let whole = Bounds::new(quad(&tile.rect).origin, size(own(pixels.width), own(pixels.height)));
                    if let Some(paper) = tile.paper {
                        let left = if i == 0 { 0. } else { tile.rect.x };
                        let right = if i == last { f32::from(bounds.size.width) } else { tile.rect.x + tile.rect.width };
                        let [r, g, b] = paper.map(u32::from);
                        let beside = match page.strip {
                            Some(_) => tile.rect,
                            None => Rect { x: left, y: 0., width: right - left, height: f32::from(bounds.size.height) },
                        };
                        window.paint_quad(fill(if fixed { whole } else { quad(&beside) }, theme::hsla(r << 16 | g << 8 | b)));
                    }
                    marks(tile, false, window);
                    // The last tile of a chapter's strip ends before its picture does.
                    let part = if page.strip.is_some() && !fixed { quad(&tile.rect) } else { whole };
                    window.with_content_mask(Some(gpui::ContentMask { bounds: part, ..Default::default() }), |window| {
                        let _ = window.paint_image(whole, whole, Corners::default(), tile.image.clone(), 0, false);
                    });
                    marks(tile, true, window);
                }
            });
            crate::times::shown();
        })
        .size_full()
    }

    /// A bubble at each highlight with a note.
    pub fn render_bubbles(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let Some(page) = self.reader.as_ref().and_then(|r| r.page.as_ref()) else { return Vec::new() };
        let bubble = |h: &readest_core::reader::Shown, cx: &mut Context<Self>| {
            let first = h.rects.first()?;
            let id = h.id.clone();
            Some(
                div()
                    .id(gpui::SharedString::from(format!("note {}", h.id)))
                    .role(gpui::Role::Button)
                    .aria_label("Note")
                    .occlude()
                    .absolute()
                    .left(px(first.x + first.width - 10.))
                    .top(px(first.y - 10.))
                    .cursor_pointer()
                    .child(icon("MdComment", 20., theme::hsla(0xfbbf24).opacity(0.9)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(r) = &mut this.reader {
                            r.close_popups();
                            (r.chosen, r.reading) = (Some(id.clone()), true);
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
            )
        };
        page.highlights.iter().filter(|h| !h.note.is_empty()).filter_map(|h| bubble(h, cx)).collect()
    }

    /// Highlights the selection, in a style and the color last used with it.
    pub fn highlight(&mut self, style: &str, cx: &mut Context<Self>) {
        let color = self.settings.highlight_styles.get(style).cloned().unwrap_or_else(|| "yellow".into());
        self.set(|s| s.highlight_style = style.into());
        self.ask(Ask::Highlight(style.into(), color, String::new()));
        cx.notify();
    }

    fn restyle(&mut self, style: &str, color: &str, cx: &mut Context<Self>) {
        self.set(|s| {
            s.highlight_style = style.into();
            s.highlight_styles.insert(style.into(), color.into());
        });
        let Some(r) = &self.reader else { return };
        r.ask(match &r.chosen {
            Some(id) => Ask::Restyle(id.clone(), style.into(), color.into()),
            None => Ask::Highlight(style.into(), color.into(), String::new()),
        });
        cx.notify();
    }

    /// Opens a box for a note on the selection or the highlight pressed.
    pub fn write_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        let note = r.shown().map(|h| h.note.clone()).unwrap_or_default();
        let field = cx.new(|cx| Field::new("Add your notes here...", cx).lines());
        field.update(cx, |f, cx| f.set(note, cx));
        cx.subscribe_in(&field, window, |this, _, typed: &Typed, window, cx| match typed {
            Typed::Enter => this.save_note(window, cx),
            Typed::Escape => this.leave_note(window, cx),
            _ => {}
        })
        .detach();
        field.focus_handle(cx).focus(window, cx);
        if let Some(r) = &mut self.reader {
            r.writing = Some(field);
        }
        cx.notify();
    }

    fn leave_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reader {
            r.close_popups();
        }
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn save_note(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let style = self.settings.highlight_style.clone();
        let color = self.settings.highlight_styles.get(&style).cloned().unwrap_or_else(|| "yellow".into());
        let Some(r) = &mut self.reader else { return };
        let Some(field) = r.writing.take() else { return };
        let note = field.read(cx).text().trim().to_owned();
        match r.chosen.take() {
            Some(id) => r.ask(Ask::Annotate(id, note)),
            None if !note.is_empty() => {
                r.ask(Ask::Highlight(style, color, note));
                // The popup for it isn't wanted: the note was all.
                (r.selection, r.silent) = (None, true);
            }
            None => r.close_popups(),
        }
        r.reading = false;
        self.focus.focus(window, cx);
        cx.notify();
    }

    pub fn search_selection(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let text = r.selection.as_ref().map(|s| s.text.clone()).or(r.shown().map(|h| h.text.clone())).unwrap_or_default();
        r.close_popups();
        self.search_for(text.lines().next().unwrap_or_default(), window, cx);
    }

    /// The popup for the selection, or for the highlight pressed.
    pub fn render_popup(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let r = self.reader.as_ref()?;
        let shown = r.shown();
        let rects = shown.map(|h| &h.rects).or(r.selection.as_ref().map(|s| &s.rects))?;
        let (first, last) = (rects.first()?, rects.last()?);
        let (width, height) = (r.style.width, r.style.height);
        // By the end with more room beside it, 12 px off the text.
        let above = first.y - 12.;
        let below = last.y + last.height + 6.;
        let up = above > height - below;
        let anchor = if up { first } else { last };
        let middle = (anchor.x + anchor.width / 2.).clamp(16., (width - 16.).max(16.));
        let left = (middle - WIDE / 2.).clamp(10., (width - WIDE - 10.).max(10.));
        let back = if t.dark { t.base100 } else { t.base300 };
        let line = t.text.opacity(0.2);
        let reading = shown.filter(|h| r.reading && !h.note.is_empty());
        let inside = if let Some(field) = &r.writing {
            let blue = theme::hsla(0x3b82f6);
            card(back, line)
                .h(px(EDITOR))
                .p_4()
                .flex()
                .flex_col()
                .child(div().flex_1().min_h_0().line_height(px(17.5)).child(field.clone()))
                .child(
                    div()
                        .mt_2()
                        .flex()
                        .justify_end()
                        .gap_3()
                        .child(ui::link("Cancel", blue).on_click(cx.listener(|this, _, window, cx| this.leave_note(window, cx))))
                        .child(ui::link("Save", blue).on_click(cx.listener(|this, _, window, cx| this.save_note(window, cx)))),
                )
        } else if let Some(h) = reading {
            card(back, line)
                .p_4()
                .child(div().id("note").max_h(px(220.)).overflow_y_scroll().child(h.note.clone()))
                .child(
                    div()
                        .mt_3()
                        .flex()
                        .justify_end()
                        .gap_3()
                        .child(ui::link("Edit", theme::hsla(0x3b82f6)).on_click(cx.listener(|this, _, window, cx| this.write_note(window, cx)))),
                )
        } else {
            let marked = shown.is_some();
            let act = |name: &'static str, label: &'static str| ui::button(name, 20., label, &t).rounded_md();
            card(back, line)
                .h(px(HIGH))
                .px_2()
                .flex()
                .items_center()
                .justify_around()
                .child(act("FiCopy", "Copy").on_click(cx.listener(|this, _, _, cx| this.copy(cx))))
                .child(if marked {
                    act("RiDeleteBinLine", "Delete Highlight").bg(t.base200).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(r) = &mut this.reader
                            && let Some(id) = r.chosen.take()
                        {
                            r.ask(Ask::Remove(id));
                        }
                        cx.notify();
                    }))
                } else {
                    act("PiHighlighterFill", "Highlight").on_click(cx.listener(|this, _, _, cx| {
                        let style = this.settings.highlight_style.clone();
                        this.highlight(&style, cx);
                    }))
                })
                .child(act("BsPencilSquare", "Annotate").on_click(cx.listener(|this, _, window, cx| this.write_note(window, cx))))
                .child(act("FiSearch", "Search").on_click(cx.listener(|this, _, window, cx| this.search_selection(window, cx))))
        };
        let options = (r.writing.is_none() && reading.is_none()).then(|| {
            // For a new highlight, what was picked last.
            let style = shown.map_or(&self.settings.highlight_style, |h| &h.style).clone();
            let color = shown.map(|h| &h.color).or(self.settings.highlight_styles.get(&style)).cloned().unwrap_or_default();
            self.render_options(&style, &color, back, line, cx)
        });
        let triangle = canvas(
            |_, _, _| (),
            move |b, _, window, _| {
                let (tip, base) = if up { (1., 0.) } else { (0., 1.) };
                let at = |x: f32, y: f32| b.origin + point(b.size.width * x, b.size.height * y);
                let mut path = PathBuilder::fill();
                path.move_to(at(0., base));
                path.line_to(at(0.5, tip));
                path.line_to(at(1., base));
                path.close();
                if let Ok(path) = path.build() {
                    window.paint_path(path, back);
                }
            },
        );
        let triangle = triangle.absolute().left(px(middle - left - 7.)).w(px(14.)).h(px(7.));
        let popup = div().absolute().left(px(left)).w(px(WIDE)).flex().flex_col().gap(px(7.));
        Some(if up {
            popup.bottom(px(height - above)).children(options).child(inside).child(triangle.bottom(px(-6.))).into_any_element()
        } else {
            popup.top(px((below + 6.).min((height - HIGH - 10.).max(0.)))).child(inside).children(options).child(triangle.top(px(-6.))).into_any_element()
        })
    }

    /// The styles and colors under the popup of a highlight.
    fn render_options(&self, style: &str, color: &str, back: Hsla, line: Hsla, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let styles = ["highlight", "underline", "squiggly"].map(|name| {
            let on = name == style;
            let own = if on { color.to_owned() } else { self.settings.highlight_styles.get(name).cloned().unwrap_or_else(|| "yellow".into()) };
            let shade = theme::highlight(&own);
            let letter = div().size_4().flex().items_center().justify_center().text_size(px(16.)).line_height(px(16.)).child("A");
            div()
                .id(name)
                .role(gpui::Role::Button)
                .aria_label(match name {
                    "highlight" => "Highlight",
                    "underline" => "Underline",
                    _ => "Squiggly",
                })
                .size(px(30.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(back)
                .when(on, |el| el.border_2().border_color(t.text))
                .when(!on, |el| el.border_1().border_color(line))
                .cursor_pointer()
                .child(if name == "highlight" {
                    letter.rounded(px(2.)).bg(shade).text_color(theme::hsla(0x1f2937))
                } else {
                    let under = canvas(|_, _, _| (), move |b, _, window, _| mark(name, shade, 1., b, window));
                    letter.relative().child(under.absolute().inset_0())
                })
                .on_click(cx.listener(move |this, _, _, cx| this.restyle(name, &own, cx)))
        });
        let style = style.to_owned();
        let colors = COLORS.map(|(name, value)| {
            let (on, style) = (name == color, style.clone());
            div()
                .id(name)
                .role(gpui::Role::Button)
                .aria_label(name)
                .size_4()
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .bg(theme::hsla(value))
                .cursor_pointer()
                .when(on, |el| el.child(icon("FaCheck", 9., theme::hsla(0x171717))))
                .on_click(cx.listener(move |this, _, _, cx| this.restyle(&style, name, cx)))
        });
        div()
            .occlude()
            .flex()
            .items_center()
            .justify_between()
            .child(div().flex().gap_2().children(styles))
            .child(div().h(px(30.)).px_2().flex().items_center().gap(px(6.)).rounded_full().border_1().border_color(line).bg(back).children(colors))
    }
}

fn card(back: Hsla, line: Hsla) -> Div {
    div()
        .occlude()
        .rounded_lg()
        .border_1()
        .border_color(line)
        .bg(back)
        .shadow(shadow(18., 40., 0.25))
        .text_size(px(14.))
        .font_weight(FontWeight::NORMAL)
}
