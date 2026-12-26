//! A picture or a table of the book by itself, to look at closely: Readest's ImageViewer and TableViewer.

use crate::{Menu, Readest, ui::{self, Fades, icon}};
use gpui::{
    AnyElement, ClickEvent, ClipboardItem, Context, Div, FontWeight, Hsla, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, RenderImage, Role, ScrollDelta, ScrollEvent, ScrollSource, SharedString, Stateful, Task, Window,
    div, hsla, img, prelude::*, px,
};
use readest_core::{phone, reader::{Ask, Look, Picture, Table}};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const LEAST: f32 = 0.5;

enum What {
    Picture(Box<Picture<Arc<RenderImage>>>),
    Table(Table<Arc<RenderImage>>),
}

pub struct Viewer {
    what: What,
    /// The picture as small as it is when all of it is seen: one made for that is finer than one made small by the screen.
    small: Option<Arc<RenderImage>>,
    scale: f32,
    at: (f32, f32),
    held: Option<(Point<Pixels>, (f32, f32))>,
    moved: bool,
    bars: bool,
    until: Instant,
    waits: Option<Task<()>>,
}

/// The file of a picture that was pressed, and where.
pub type File = (Arc<Vec<u8>>, &'static str, Point<Pixels>);

fn shade(alpha: f32) -> Hsla {
    hsla(0., 0., 0., alpha)
}

impl Viewer {
    fn new(what: What) -> Self {
        Self { what, small: None, scale: 1., at: (0., 0.), held: None, moved: false, bars: true, until: Instant::now(), waits: None }
    }

    /// How large it is when all of it is seen, and at which scale a px of it is one of the screen.
    fn fit(&self, view: (f32, f32), dpr: f32) -> ((f32, f32), f32) {
        match &self.what {
            What::Picture(p) => {
                let (w, h) = (p.size.0.max(1) as f32, p.size.1.max(1) as f32);
                let part = (view.0 / w).min(view.1 / h).min(1.);
                ((w * part, h * part), 1. / (part * dpr))
            }
            What::Table(t) => ((t.size.0 + 48., t.size.1 + 48.), 1.),
        }
    }

    fn most(&self, exact: f32) -> f32 {
        if matches!(self.what, What::Table(_)) { 4. } else { (exact * 2.).max(8.) }
    }
}

impl Readest {
    fn viewer(&mut self) -> Option<&mut Viewer> {
        self.cover.as_mut().or(self.reader.as_mut().and_then(|r| r.viewer.as_mut()))
    }

    fn end_viewer(&mut self) {
        if self.cover.take().is_none() && let Some(r) = &mut self.reader {
            r.viewer = None;
        }
    }

    /// A book's cover, as large as it is.
    pub fn view_cover(&mut self, book: &readest_core::library::Book, window: &Window, cx: &mut Context<Self>) {
        let path = readest_core::library::lock(&self.library).book_dir(&book.hash).join("cover.png");
        let Some((file, picture)) = std::fs::read(path).ok().and_then(|f| crate::catalogs::decoded(&f).map(|p| (f, p))) else { return };
        let size = picture.size(0);
        let kind = if file.starts_with(b"\x89PNG") { "png" } else { "jpg" };
        let what = Picture { picture, size: (size.width.0 as u32, size.height.0 as u32), caption: String::new(), at: 0, of: 1, file: Arc::new(file), kind };
        let viewer = self.pictured(Box::new(what), window, cx);
        let waits = viewer.waits.is_some();
        self.cover = Some(viewer);
        if !waits {
            self.viewer_label(cx);
        }
    }

    pub fn view_picture(&mut self, p: Box<Picture<Arc<RenderImage>>>, window: &Window, cx: &mut Context<Self>) {
        let viewer = self.pictured(p, window, cx);
        let waits = viewer.waits.is_some();
        if let Some(r) = &mut self.reader {
            r.close_popups();
            r.viewer = Some(viewer);
        }
        if !waits {
            self.viewer_label(cx);
        }
    }

    fn pictured(&self, p: Box<Picture<Arc<RenderImage>>>, window: &Window, cx: &mut Context<Self>) -> Viewer {
        let view = window.viewport_size();
        let dpr = window.scale_factor();
        let picture = p.picture.clone();
        let mut viewer = Viewer::new(What::Picture(p));
        let ((w, h), exact) = viewer.fit((f32::from(view.width), f32::from(view.height)), dpr);
        if exact > 1.3 {
            let (w, h) = ((w * dpr).round().max(1.) as u32, (h * dpr).round().max(1.) as u32);
            let small = cx.background_spawn(async move {
                let size = picture.size(0);
                let all = image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, picture.as_bytes(0)?.to_vec())?;
                Some(Arc::new(RenderImage::new(smallvec::smallvec![image::Frame::new(image::imageops::resize(&all, w, h, image::imageops::FilterType::Triangle))])))
            });
            viewer.waits = Some(cx.spawn(async move |this, cx| {
                let small = small.await;
                let _ = this.update(cx, |this, cx| {
                    if let Some(v) = this.viewer() {
                        v.small = small;
                    }
                    this.viewer_label(cx);
                    cx.notify();
                });
            }));
        }
        viewer
    }

    pub fn view_table(&mut self, table: Table<Arc<RenderImage>>, cx: &mut Context<Self>) {
        if let Some(r) = &mut self.reader {
            r.close_popups();
            r.viewer = Some(Viewer::new(What::Table(table)));
        }
        self.viewer_label(cx);
    }

    /// How large it is is told for two seconds.
    fn viewer_label(&mut self, cx: &mut Context<Self>) {
        let Some(v) = self.viewer() else { return };
        v.until = Instant::now() + Duration::from_secs(2);
        v.waits = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(2010)).await;
            let _ = this.update(cx, |_, cx| cx.notify());
        }));
    }

    /// Nearer or farther, with what is at a point staying there, or what is in the middle.
    fn viewer_zoom(&mut self, to: impl Fn(f32) -> f32, on: Option<Point<Pixels>>, window: &Window, cx: &mut Context<Self>) {
        let view = window.viewport_size();
        let view = (f32::from(view.width), f32::from(view.height));
        let dpr = window.scale_factor();
        let Some(v) = self.viewer() else { return };
        let to = to(v.scale).clamp(LEAST, v.most(v.fit(view, dpr).1));
        let by = to / v.scale;
        v.at = match on {
            _ if to <= 1. => (0., 0.),
            Some(p) => {
                let (x, y) = (f32::from(p.x) - view.0 / 2., f32::from(p.y) - view.1 / 2.);
                (x - (x - v.at.0) * by, y - (y - v.at.1) * by)
            }
            None => v.at,
        };
        v.scale = to;
        self.viewer_label(cx);
        cx.notify();
    }

    fn viewer_step(&mut self, further: bool, window: &Window, cx: &mut Context<Self>) {
        let table = self.viewer().is_some_and(|v| matches!(v.what, What::Table(_)));
        self.viewer_zoom(move |s| match (table, further) { (true, true) => s + 0.1, (true, false) => s - 0.1, (_, true) => s * 1.2, _ => s / 1.2 }, None, window, cx);
    }

    fn viewer_turn(&mut self, by: isize) {
        let can = self.viewer().is_some_and(|v| matches!(&v.what, What::Picture(p) if p.at.checked_add_signed(by).is_some_and(|to| to < p.of)));
        if can {
            self.ask(Ask::Look(Look::By(by)));
        }
    }

    /// Keys go nowhere else meanwhile.
    pub fn viewer_key(&mut self, pressed: &str, window: &Window, cx: &mut Context<Self>) -> bool {
        if self.viewer().is_none() {
            return false;
        }
        match pressed {
            "Escape" => {
                self.end_viewer();
            }
            "ArrowLeft" => self.viewer_turn(-1),
            "ArrowRight" => self.viewer_turn(1),
            "ctrl+=" | "ctrl+plus" | "ctrl+shift+plus" | "meta+=" => self.viewer_step(true, window, cx),
            "ctrl+-" | "ctrl+_" | "meta+-" => self.viewer_step(false, window, cx),
            "ctrl+0" | "meta+0" => self.viewer_zoom(|_| 1., None, window, cx),
            _ => {}
        }
        true
    }

    /// On a phone it goes to the others in the gallery, or, where that takes none, to a file.
    pub fn save_picture(&mut self, file: Arc<Vec<u8>>, kind: &'static str, name: String, cx: &mut Context<Self>) {
        let own = file.clone();
        let kept = cfg!(target_os = "android").then(|| crate::integrations::apart(move || crate::device::picture(&own, kind).map(|p| crate::device::ask("gallery", &p.to_string_lossy()))));
        cx.spawn(async move |this, cx| {
            if let Some(kept) = kept && matches!(kept.await, Ok(Ok(e)) if e.is_empty()) {
                let _ = this.update(cx, |this, cx| this.say("Image saved to gallery", false, cx));
                return;
            }
            let Ok(chosen) = this.update(cx, |_, cx| crate::device::save_path(cx, dirs::picture_dir(), &name)) else { return };
            let Ok(Some(path)) = chosen.await else { return };
            let saved = cx.background_spawn(async move { std::fs::write(&path, &*file).map_err(|e| e.to_string()).and_then(|()| crate::device::put(&path)) }).await;
            let _ = this.update(cx, |this, cx| {
                this.say(if saved.is_ok() { "Image saved successfully" } else { "Failed to save the image" }, saved.is_err(), cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// The phone asks which app gets it.
    pub fn share_picture(&mut self, file: Arc<Vec<u8>>, kind: &'static str, name: String, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            let sent = match crate::device::picture(&file, kind) {
                Ok(path) => crate::device::send(path, name).await,
                Err(e) => Err(e),
            };
            if sent.is_err() {
                let _ = this.update(cx, |this, cx| this.say("Failed to share the image", true, cx));
            }
        })
        .detach();
    }

    pub fn copy_picture(&mut self, file: Arc<Vec<u8>>, cx: &mut Context<Self>) {
        let made = cx.background_spawn(async move {
            let mut out = std::io::Cursor::new(Vec::new());
            readest_core::picture(&file)?.write_to(&mut out, image::ImageFormat::Png).ok()?;
            Some(out.into_inner())
        });
        cx.spawn(async move |this, cx| {
            let png = made.await;
            let _ = this.update(cx, |this, cx| {
                match png {
                    Some(png) => cx.write_to_clipboard(ClipboardItem::new_image(&gpui::Image::from_bytes(gpui::ImageFormat::Png, png))),
                    None => this.say("Failed to copy the image", true, cx),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What can be done with a picture that was pressed with the right button.
    pub fn render_picture_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let (file, kind, at) = self.reader.as_ref()?.file.clone().filter(|_| self.menu == Some(Menu::OnPicture))?;
        let (copied, saved) = (file.clone(), file);
        let menu = ui::menu(&t).min_w(px(160.));
        let save = self.pick("Save Image", "", cx, move |this, _, cx| this.save_picture(saved.clone(), kind, format!("image.{kind}"), cx));
        let menu = match phone() {
            true => menu.child(save).child(self.pick("Share Image", "", cx, move |this, _, cx| this.share_picture(copied.clone(), kind, format!("image.{kind}"), cx))),
            false => menu.child(self.pick("Copy Image", "", cx, move |this, _, cx| this.copy_picture(copied.clone(), cx))).child(save),
        };
        Some(ui::menu_at(at, menu).into_any_element())
    }

    pub fn render_viewer(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let v = self.cover.as_ref().or(self.reader.as_ref().and_then(|r| r.viewer.as_ref()))?;
        let view = window.viewport_size();
        let view = (f32::from(view.width), f32::from(view.height));
        let ((w, h), exact) = v.fit(view, window.scale_factor());
        let label = v.bars && v.until > Instant::now();
        let (w, h) = (w * v.scale, h * v.scale);
        let (left, top) = ((view.0 - w) / 2. + v.at.0, (view.1 - h) / 2. + v.at.1);
        // It is over all of the window, also where the system has its bars.
        let inset = self.inset;
        let table = matches!(v.what, What::Table(_));
        // A table that is larger than the window starts at its beginning.
        let (left, top) = if table && v.scale <= 1. { ((view.0 - w).max(0.) / 2. + v.at.0, (view.1 - h).max(0.) / 2. + v.at.1) } else { (left, top) };
        let (back, front) = if t.eink { (t.base100, t.text) } else { (shade(0.5), gpui::white()) };
        let circle = |name: &'static str, across: f32, size: f32, tip: &'static str| {
            div().id(tip).role(Role::Button).aria_label(tip).tooltip(ui::tip(tip, &t)).size(px(across)).rounded_full().flex().items_center().justify_center().bg(back).cursor_pointer()
                .map(|el| if t.eink { el.border_1().border_color(t.text) } else { el.hover(|s| s.bg(shade(0.7))) }).fades_in(t, 150.).child(icon(name, size, front))
        };
        let act = |el: Stateful<Div>, cx: &mut Context<Self>, does: fn(&mut Self, &Window, &mut Context<Self>)| {
            el.on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                cx.stop_propagation();
                does(this, window, cx);
                cx.notify();
            }))
        };
        let inside: AnyElement = match &v.what {
            What::Picture(p) => {
                let picture = v.small.clone().filter(|_| v.scale <= 1.).unwrap_or(p.picture.clone());
                img(picture).size_full().into_any_element()
            }
            What::Table(table) => {
                let mut y = 0.;
                let (width, scale) = (table.parts.first().map_or(0., |p| p.size(0).width.0 as f32 / (2. * window.scale_factor())), v.scale);
                let parts = table.parts.iter().map(|part| {
                    let height = part.size(0).height.0 as f32 / (2. * window.scale_factor()) * scale;
                    let top = y;
                    y += height;
                    img(part.clone()).absolute().left_0().top(px(top)).w(px(width * scale)).h(px(height))
                }).collect::<Vec<_>>();
                div().size_full().rounded_lg().overflow_hidden().bg(crate::theme::hsla(if t.dark { 0x1e1e1e } else { 0xffffff })).child(div().absolute().left(px(24. * scale)).top(px(24. * scale)).children(parts)).into_any_element()
            }
        };
        let held = v.held.is_some();
        let picture = div().id("picture").absolute().left(px(left)).top(px(top)).w(px(w)).h(px(h)).child(inside)
            .cursor(match v.scale > 1. { true if held => gpui::CursorStyle::ClosedHand, true => gpui::CursorStyle::OpenHand, false => gpui::CursorStyle::Arrow })
            .on_mouse_down(MouseButton::Left, cx.listener(|this, e: &MouseDownEvent, window, cx| {
                let Some(v) = this.viewer() else { return };
                v.moved = false;
                if e.click_count == 2 && matches!(v.what, What::Picture(_)) {
                    let (scale, view, dpr) = (v.scale, window.viewport_size(), window.scale_factor());
                    let exact = v.fit((f32::from(view.width), f32::from(view.height)), dpr).1;
                    v.moved = true;
                    // The first click of the two did something, too.
                    v.bars = true;
                    this.viewer_zoom(move |_| if scale != 1. { 1. } else if exact > 1. { exact } else { 2. }, Some(e.position), window, cx);
                    return;
                }
                if v.scale > 1. {
                    v.held = Some((e.position, v.at));
                }
                cx.notify();
            }))
            .on_click(cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                let Some(v) = this.viewer() else { return };
                if !std::mem::take(&mut v.moved) {
                    v.bars = !v.bars;
                    if v.bars {
                        this.viewer_label(cx);
                    }
                }
                cx.notify();
            }))
            .on_mouse_down(MouseButton::Right, cx.listener(|this, e: &MouseDownEvent, _, cx| {
                if let Some(r) = &mut this.reader && let Some(Viewer { what: What::Picture(p), .. }) = &r.viewer {
                    r.file = Some((p.file.clone(), p.kind, e.position));
                    this.menu = Some(Menu::OnPicture);
                    cx.notify();
                }
            }));
        let (caption, at, of) = match &v.what { What::Picture(p) => (p.caption.clone(), p.at, p.of), What::Table(_) => (String::new(), 0, 1) };
        let percent = if table { (v.scale * 20.).round() * 5. } else { (v.scale / exact * 100.).round() };
        let controls = v.bars.then(|| {
            div().absolute().right(px(16.) + inset.right).top(px(8.) + inset.top).flex().flex_col().gap_4()
                .child(act(circle("IoClose", 40., 24., "Close"), cx, |this, _, _| this.end_viewer()))
                .when(!table, |el| el.child(act(circle("IoDownloadOutline", 40., 24., "Save Image"), cx, |this, _, cx| {
                    if let Some(Viewer { what: What::Picture(p), .. }) = this.viewer() {
                        let (file, kind) = (p.file.clone(), p.kind);
                        this.save_picture(file, kind, format!("image.{kind}"), cx);
                    }
                })))
                .child(act(circle("IoAdd", 40., 24., "Zoom In"), cx, |this, window, cx| this.viewer_step(true, window, cx)))
                .child(act(circle("IoRemove", 40., 24., "Zoom Out"), cx, |this, window, cx| this.viewer_step(false, window, cx)))
                .child(act(circle("IoExpand", 40., 24., "Reset Zoom"), cx, |this, window, cx| this.viewer_zoom(|_| 1., None, window, cx)))
        });
        let beside = |back: bool, cx: &mut Context<Self>| {
            let (name, tip) = if back { ("IoChevronBack", "Previous Image") } else { ("IoChevronForward", "Next Image") };
            let el = div().absolute().top(px(view.1 / 2. - 24.)).child(act(circle(name, 48., 32., tip), cx, if back { |this, _, _| this.viewer_turn(-1) } else { |this, _, _| this.viewer_turn(1) }));
            if back { el.left_4() } else { el.right_4() }
        };
        Some(
            div().id("viewer").absolute().top(-inset.top).bottom(-inset.bottom).left(-inset.left).right(-inset.right).occlude().overflow_hidden().bg(if t.eink { t.base100 } else { shade(0.5) }).font_weight(FontWeight::NORMAL)
                .on_click(cx.listener(|this, _, _, cx| {
                    if this.viewer().is_some_and(|v| std::mem::take(&mut v.moved)) {
                        return;
                    }
                    this.end_viewer();
                    cx.notify();
                }))
                .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                    let Some(v) = this.viewer() else { return };
                    if let Some((from, at)) = v.held {
                        let by = e.position - from;
                        v.at = (at.0 + f32::from(by.x), at.1 + f32::from(by.y));
                        v.moved = true;
                        cx.notify();
                    }
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(|this, _: &MouseUpEvent, _, cx| {
                    if let Some(v) = this.viewer() {
                        v.held = None;
                        cx.notify();
                    }
                }))
                .on_scroll(cx.listener(move |this, e: &ScrollEvent, window, cx| {
                    cx.stop_propagation();
                    let (x, y) = match e.delta {
                        ScrollDelta::Lines(d) => (d.x * crate::motion::NOTCH, d.y * crate::motion::NOTCH),
                        ScrollDelta::Pixels(d) => (f32::from(d.x), f32::from(d.y)),
                    };
                    let (x, y) = if e.source == ScrollSource::Touch { (f32::from(window.free_scroll().x), f32::from(window.free_scroll().y)) } else { (x, y) };
                    if e.modifiers.secondary(cx) {
                        let by = move |s: f32| if table { s + 0.1 * (y / 10.).clamp(-1., 1.) } else { s * (y * 0.001).exp() };
                        return this.viewer_zoom(by, Some(e.position), window, cx);
                    }
                    if table && let Some(v) = this.viewer() {
                        let within = |at: f32, room: f32, all: f32| at.clamp((room - all).min(0.), 0.);
                        v.at = (within(v.at.0 + x, view.0, w), within(v.at.1 + y, view.1, h));
                        cx.notify();
                    }
                }))
                .on_pinch(cx.listener(|this, e: &gpui::PinchEvent, window, cx| {
                    let by = 1. + e.delta;
                    if let Some(v) = this.viewer() {
                        (v.held, v.moved) = (None, e.phase != gpui::TouchPhase::Ended);
                    }
                    this.viewer_zoom(move |s| s * by, Some(e.position), window, cx);
                }))
                .child(picture.when(v.scale > 1., |el| el.child(crate::ui::finger())))
                .children(controls)
                .when(label && at > 0, |el| el.child(beside(true, cx)))
                .when(label && at + 1 < of, |el| el.child(beside(false, cx)))
                .when(v.bars && !caption.is_empty(), |el| {
                    let wide = (view.0 - 32.).min(672.);
                    el.child(div().id("caption").absolute().bottom(px(16.) + inset.bottom).left(px((view.0 - wide) / 2.)).w(px(wide)).max_h(px(view.1 * 0.3)).overflow_y_scroll().rounded_lg().px_4().py_2().text_sm().text_center().bg(back).text_color(front)
                        .on_click(|_, _, cx| cx.stop_propagation()).child(SharedString::from(caption)))
                })
                .when(label, |el| {
                    el.child(div().absolute().top(px(48.) + inset.top).left_0().right_0().flex().justify_center().child(div().rounded_full().px_3().py_1().text_sm().bg(back).text_color(front).child(format!("{percent:.0}%"))))
                })
                .into_any_element(),
        )
    }
}
