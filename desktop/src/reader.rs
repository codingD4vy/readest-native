//! An open book: its page, contents, selection and highlights.

use crate::{Readest, theme};
use futures::{StreamExt, channel::mpsc as news};
use gpui::{
    AnyElement, Bounds, ClipboardItem, Context, Corners, CursorStyle, Div, FontWeight, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage, ScrollDelta, ScrollStrategy, ScrollEvent,
    SharedString, Stateful, Task, UniformListScrollHandle, Window, canvas, div, fill, point, prelude::*, px, relative, size,
    uniform_list,
};
use readest_core::{
    epub::TocItem,
    library::{Entry, Settings},
    reader::{self, Ask, Page, Selection, Tell},
    section::{Image, PageStyle, Rect},
};
use std::{
    path::PathBuf,
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};

const BAR: f32 = 44.;
const FOOT: f32 = 32.;
const CONTENTS: f32 = 300.;
/// Two pages side by side from this width.
const SPREAD: f32 = 960.;
/// The widest a page's text gets.
const MEASURE: f32 = 720.;

pub struct Reader {
    pub book: Entry,
    ask: mpsc::Sender<Ask>,
    contents: Arc<Vec<TocItem>>,
    pub page: Option<Page<Arc<RenderImage>>>,
    style: PageStyle,
    show_contents: bool,
    contents_scroll: UniformListScrollHandle,
    selection: Option<Selection>,
    /// The highlight whose menu is open, in the page's list.
    chosen: Option<usize>,
    /// Where a press began, and whether it became a drag.
    press: Option<((f32, f32), bool)>,
    wheel: (f32, Option<Instant>),
    _news: Task<()>,
}

/// A page's pixels as GPUI wants them: BGRA, not premultiplied.
fn picture(image: Image) -> Arc<RenderImage> {
    let mut pixels = image.pixels;
    for p in pixels.as_chunks_mut::<4>().0 {
        p.swap(0, 2);
        let a = u32::from(p[3]);
        if a != 0 && a != 255 {
            for c in &mut p[..3] {
                *c = (u32::from(*c) * 255 / a).min(255) as u8;
            }
        }
    }
    let buffer = image::RgbaImage::from_raw(image.width, image.height, pixels).expect("a page's pixels");
    Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(buffer)]))
}

fn style(settings: &Settings, show_contents: bool, window: &Window) -> PageStyle {
    let t = theme::of(settings.dark);
    let area = window.viewport_size();
    let width = (f32::from(area.width) - if show_contents { CONTENTS } else { 0. }).max(200.);
    let height = (f32::from(area.height) - BAR - FOOT).max(200.);
    let columns = if width >= SPREAD { 2 } else { 1 };
    let each = width / columns as f32;
    PageStyle {
        width,
        height,
        scale: window.scale_factor(),
        columns,
        margin: 20.,
        gap: (each - MEASURE).max(if each < 500. { 40. } else { 88. }),
        font_size: settings.font_size,
        line_height: settings.line_height,
        justify: settings.justify,
        dark: settings.dark,
        text: t.css_text.into(),
        link: t.css_link.into(),
    }
}

impl Reader {
    pub fn open(book: Entry, dir: PathBuf, settings: &Settings, window: &mut Window, cx: &mut Context<Readest>) -> Self {
        let style = style(settings, false, window);
        let (sender, mut told) = news::unbounded();
        let ask = reader::open(dir, style.clone(), picture, move |t| drop(sender.unbounded_send(t)));
        let news = cx.spawn_in(window, async move |this, cx| {
            while let Some(tell) = told.next().await {
                if this.update_in(cx, |this, _, cx| this.told(tell, cx)).is_err() {
                    break;
                }
            }
        });
        Self {
            book, ask, contents: Arc::default(), page: None, style, show_contents: false,
            contents_scroll: UniformListScrollHandle::new(), selection: None, chosen: None, press: None, wheel: (0., None), _news: news,
        }
    }

    fn ask(&self, ask: Ask) {
        let _ = self.ask.send(ask); // a book that failed to open has said so
    }

    /// The page area's left edge and top.
    fn origin(&self) -> Point<Pixels> {
        point(px(if self.show_contents { CONTENTS } else { 0. }), px(BAR))
    }

    fn at(&self, p: Point<Pixels>) -> (f32, f32) {
        let o = self.origin();
        (f32::from(p.x - o.x), f32::from(p.y - o.y))
    }
}

impl Readest {
    fn told(&mut self, tell: Tell<Arc<RenderImage>>, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        match tell {
            Tell::Opened { title, contents } => {
                if !title.is_empty() {
                    r.book.title = title;
                }
                r.contents = Arc::new(contents);
            }
            Tell::Page(page) => {
                crate::times::arrived();
                if let Some(i) = page.contents.filter(|_| r.page.as_ref().and_then(|p| p.contents) != page.contents) {
                    r.contents_scroll.scroll_to_item(i, ScrollStrategy::Nearest);
                }
                (r.page, r.chosen, r.selection) = (Some(page), None, None);
            }
            Tell::Selection(selection) => r.selection = selection,
            Tell::Highlight(i) => r.chosen = Some(i),
            Tell::Blank(x) => {
                // The outer thirds turn the page; the middle does nothing.
                let w = r.style.width;
                if x < w / 3. {
                    r.ask(Ask::Turn(-1));
                } else if x > w * 2. / 3. {
                    r.ask(Ask::Turn(1));
                }
            }
            Tell::Web(url) => cx.open_url(&url),
            Tell::Failed(e) => self.message = Some(e.into()),
        }
        cx.notify();
    }

    pub fn change(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        let mut settings = self.library.settings().clone();
        change(&mut settings);
        settings.font_size = settings.font_size.clamp(10., 40.);
        self.library.set_settings(settings);
        cx.notify();
    }

    pub fn reader_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        crate::times::asked();
        let Some(r) = &mut self.reader else { return };
        let (key, control) = (event.keystroke.key.as_str(), event.keystroke.modifiers.secondary(cx));
        match key {
            "right" | "down" | "pagedown" | "space" if !event.keystroke.modifiers.shift => r.ask(Ask::Turn(1)),
            "left" | "up" | "pageup" | "space" => r.ask(Ask::Turn(-1)),
            "home" => r.ask(Ask::Fraction(0.)),
            "end" => r.ask(Ask::Fraction(1.)),
            "backspace" => r.ask(Ask::Back),
            "c" if control => self.copy(cx),
            "t" => r.show_contents = !r.show_contents,
            "h" if r.selection.is_some() => r.ask(Ask::Highlight("yellow".into())),
            "d" => self.change(cx, |s| s.dark = !s.dark),
            "=" | "+" => self.change(cx, |s| s.font_size += 1.),
            "-" => self.change(cx, |s| s.font_size -= 1.),
            "escape" if r.selection.is_some() || r.chosen.is_some() => {
                r.chosen = None;
                r.ask(Ask::Deselect);
            }
            "escape" => self.close_book(),
            _ => {}
        }
    }

    fn copy(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let chosen = r.chosen.and_then(|i| Some(r.page.as_ref()?.highlights.get(i)?.text.clone()));
        if let Some(text) = r.selection.as_ref().map(|s| s.text.clone()).or(chosen) {
            cx.write_to_clipboard(ClipboardItem::new_string(text));
            r.chosen = None;
            r.ask(Ask::Deselect);
        }
    }

    fn press(&mut self, e: &MouseDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let at = r.at(e.position);
        if e.click_count == 2 {
            r.press = None;
            r.ask(Ask::SelectWord(at.0, at.1));
        } else {
            r.press = Some((at, false));
        }
        cx.notify();
    }

    fn drag(&mut self, e: &MouseMoveEvent, _: &mut Window, _: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let to = r.at(e.position);
        let Some((from, dragging)) = &mut r.press else { return };
        if e.pressed_button != Some(MouseButton::Left) {
            r.press = None;
            return;
        }
        *dragging |= (from.0 - to.0).hypot(from.1 - to.1) > 4.;
        if *dragging {
            let from = *from;
            r.chosen = None;
            r.ask(Ask::Select { from, to });
        }
    }

    fn release(&mut self, _: &MouseUpEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        if let Some((at, false)) = r.press.take() {
            if r.selection.is_some() || r.chosen.is_some() {
                r.chosen = None;
                r.ask(Ask::Deselect);
            } else {
                r.ask(Ask::Tap(at.0, at.1));
            }
        }
        cx.notify();
    }

    fn wheel(&mut self, e: &ScrollEvent, _: &mut Window, _: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let by = match e.delta {
            ScrollDelta::Lines(d) => (d.x + d.y) * 40.,
            ScrollDelta::Pixels(d) => f32::from(d.x + d.y),
        };
        // A touchpad sends a stream: one page per 40 px, and no more than eight pages a second.
        let (sum, last) = &mut r.wheel;
        *sum = if sum.signum() == by.signum() { *sum + by } else { by };
        if sum.abs() >= 40. && last.is_none_or(|l| l.elapsed() > Duration::from_millis(120)) {
            let turn = if *sum < 0. { 1 } else { -1 };
            (*sum, *last) = (0., Some(Instant::now()));
            r.ask(Ask::Turn(turn));
        }
    }

    pub fn button(&self, id: &'static str, label: impl Into<SharedString>, _: &Context<Self>) -> Stateful<Div> {
        let t = theme::of(self.library.settings().dark);
        div().id(id).px_3().py_1().rounded_md().cursor_pointer().hover(|s| s.bg(t.hover)).child(label.into())
    }

    pub fn render_reader(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme::of(self.library.settings().dark);
        let settings = self.library.settings().clone();
        let r = self.reader.as_mut().expect("an open book");
        let style = style(&settings, r.show_contents, window);
        if style != r.style {
            r.style = style.clone();
            r.ask(Ask::Style(style));
        }
        let r = self.reader.as_ref().expect("an open book");
        let page = r.page.clone();
        let chapter = page.as_ref().and_then(|p| r.contents.get(p.contents?)).map(|c| c.label.clone()).unwrap_or_default();
        let place = page.as_ref().map(|p| format!("{} / {}", p.page + 1, p.pages)).unwrap_or_default();
        let progress = page.as_ref().map_or(0., |p| p.progress as f32);
        let back = page.as_ref().is_some_and(|p| p.can_go_back);
        let selecting = r.press.is_some_and(|p| p.1);
        let menu = if selecting { None } else { self.menu(cx) };
        let r = self.reader.as_ref().expect("an open book");
        let selection = r.selection.as_ref().map(|s| s.rects.clone()).unwrap_or_default();
        let shown = (r.show_contents && !r.contents.is_empty()).then(|| self.render_contents(cx));

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .h(px(BAR))
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap_1()
                    .px_2()
                    .child(self.button("shelf", "‹ Books", cx).on_click(cx.listener(|this, _, _, cx| {
                        this.close_book();
                        cx.notify();
                    })))
                    .child(self.button("contents", "Contents", cx).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(r) = &mut this.reader {
                            r.show_contents = !r.show_contents;
                        }
                        cx.notify();
                    })))
                    .when(back, |el| {
                        el.child(self.button("back", "Go back", cx).on_click(cx.listener(|this, _, _, _| {
                            if let Some(r) = &this.reader {
                                r.ask(Ask::Back);
                            }
                        })))
                    })
                    .child(div().flex_1().truncate().text_center().text_color(t.quiet).child(self.reader.as_ref().unwrap().book.title.clone()))
                    .child(self.button("smaller", "A−", cx).on_click(cx.listener(|this, _, _, cx| this.change(cx, |s| s.font_size -= 1.))))
                    .child(self.button("larger", "A+", cx).on_click(cx.listener(|this, _, _, cx| this.change(cx, |s| s.font_size += 1.))))
                    .child(
                        self.button("theme", if settings.dark { "Light" } else { "Dark" }, cx)
                            .on_click(cx.listener(|this, _, _, cx| this.change(cx, |s| s.dark = !s.dark))),
                    ),
            )
            .child(
                div().flex_1().min_h_0().flex().children(shown).child(
                    div()
                        .id("page")
                        .relative()
                        .flex_1()
                        .h_full()
                        .cursor(CursorStyle::Arrow)
                        .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
                        .on_mouse_move(cx.listener(Self::drag))
                        .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
                        .on_scroll(cx.listener(Self::wheel))
                        .child(
                            canvas(|_, _, _| (), move |bounds, _, window, _| {
                                let quad = |r: &Rect| Bounds::new(bounds.origin + point(px(r.x), px(r.y)), size(px(r.width), px(r.height)));
                                let Some(page) = &page else { return };
                                let marks = |window: &mut Window| {
                                    for h in &page.highlights {
                                        for r in &h.rects {
                                            window.paint_quad(fill(quad(r), theme::highlight(&h.color, 0.4)));
                                        }
                                    }
                                    for r in &selection {
                                        window.paint_quad(fill(quad(r), t.selection));
                                    }
                                };
                                if !page.opaque {
                                    marks(window);
                                }
                                // At its own size: while the window is resized the last page stays sharp, not stretched.
                                let pixels = page.image.size(0);
                                let own = |v: gpui::DevicePixels| px(i32::from(v) as f32 / window.scale_factor());
                                let whole = Bounds::new(bounds.origin, size(own(pixels.width), own(pixels.height)));
                                let _ = window.paint_image(whole, whole, Corners::default(), page.image.clone(), 0, false);
                                if page.opaque {
                                    marks(window);
                                }
                                crate::times::shown();
                            })
                            .size_full(),
                        )
                        .children(menu),
                ),
            )
            .child(
                div()
                    .h(px(FOOT))
                    .flex_none()
                    .flex()
                    .flex_col()
                    .text_xs()
                    .text_color(t.quiet)
                    .child(
                        // Taller than its line, so that it can be hit.
                        div()
                            .id("progress")
                            .h(px(10.))
                            .flex()
                            .items_end()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, e: &MouseDownEvent, window, _| {
                                    if let Some(r) = &this.reader {
                                        r.ask(Ask::Fraction(f64::from(e.position.x / window.viewport_size().width)));
                                    }
                                }),
                            )
                            .child(div().h(px(2.)).w_full().bg(t.line).child(div().h_full().w(relative(progress)).bg(t.accent))),
                    )
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap_4()
                            .px_4()
                            .child(div().flex_1().truncate().child(chapter))
                            .child(place)
                            .child(format!("{:.0}%", progress * 100.)),
                    ),
            )
    }

    /// The colors and actions for the selection, or for the highlight tapped.
    fn menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = theme::of(self.library.settings().dark);
        let r = self.reader.as_ref()?;
        let shown = r.chosen.and_then(|i| r.page.as_ref()?.highlights.get(i));
        let rects = shown.map(|h| &h.rects).or(r.selection.as_ref().map(|s| &s.rects))?;
        let index = shown.map(|h| h.index);
        let (first, last) = (rects.first()?, rects.last()?);
        let width = if index.is_some() { 300. } else { 240. };
        // Above the text, or below it at the page's top.
        let top = if first.y > 52. { first.y - 48. } else { last.y + last.height + 8. };
        let left = (first.x + first.width / 2. - width / 2.).clamp(8., (r.style.width - width - 8.).max(8.));
        let dots = theme::HIGHLIGHTS.map(|(name, _)| {
            div()
                .id(name)
                .size_6()
                .rounded_full()
                .cursor_pointer()
                .bg(theme::highlight(name, 1.))
                .border_2()
                .border_color(if shown.is_some_and(|h| h.color == name) { t.text } else { t.panel })
                .hover(|s| s.border_color(t.quiet))
                .on_click(cx.listener(move |this, _, _, _| {
                    if let Some(r) = &this.reader {
                        r.ask(match index {
                            Some(i) => Ask::Recolor(i, name.into()),
                            None => Ask::Highlight(name.into()),
                        });
                    }
                }))
        });
        let menu = div()
            .id("menu")
            .occlude()
            .absolute()
            .left(px(left))
            .top(px(top))
            .w(px(width))
            .h(px(40.))
            .px_2()
            .flex()
            .items_center()
            .justify_between()
            .rounded_lg()
            .bg(t.panel)
            .border_1()
            .border_color(t.line)
            .shadow_md()
            .children(dots)
            .child(self.button("copy", "Copy", cx).on_click(cx.listener(|this, _, _, cx| this.copy(cx))))
            .when_some(index, |el, i| {
                el.child(self.button("remove", "Delete", cx).on_click(cx.listener(move |this, _, _, _| {
                    if let Some(r) = &this.reader {
                        r.ask(Ask::Remove(i));
                    }
                })))
            });
        Some(menu.into_any_element())
    }

    fn render_contents(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = theme::of(self.library.settings().dark);
        let r = self.reader.as_ref().expect("an open book");
        let (items, here) = (r.contents.clone(), r.page.as_ref().and_then(|p| p.contents));
        div().w(px(CONTENTS)).flex_none().h_full().bg(t.panel).border_r_1().border_color(t.line).child(
            uniform_list(
                "contents-list",
                items.len(),
                cx.processor(move |_, range: std::ops::Range<usize>, _, cx| {
                    range
                        .map(|i| {
                            div()
                                .id(i)
                                .h(px(34.))
                                .flex()
                                .items_center()
                                .pl(px(16. + 14. * items[i].depth as f32))
                                .pr_4()
                                .cursor_pointer()
                                .hover(|s| s.bg(t.hover))
                                .when(here == Some(i), |el| el.font_weight(FontWeight::SEMIBOLD).text_color(t.accent))
                                .on_click(cx.listener(move |this, _, _, _| {
                                    if let Some(r) = &this.reader {
                                        r.ask(Ask::Contents(i));
                                    }
                                }))
                                .child(div().flex_1().min_w_0().truncate().child(items[i].label.clone()))
                        })
                        .collect::<Vec<_>>()
                }),
            )
            .track_scroll(&r.contents_scroll)
            .size_full(),
        )
    }
}
