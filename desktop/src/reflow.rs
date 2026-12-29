//! A preview of a single PDF page. Keep the PDF reader open underneath it.
use crate::{Readest, ui};
use gpui::{AnyElement, Context, RenderImage, ScrollHandle, Window, div, img, prelude::*, px};
use readest_core::reader::Ask;
use std::sync::{Arc, atomic::{AtomicU64, Ordering}};

type Tiles = Result<Vec<Arc<RenderImage>>, String>;

#[derive(Clone, Copy, PartialEq)]
struct Layout {
    page: u64,
    width: f32,
    font: f32,
    dark: bool,
}

/// Only restore a scroll offset on the same source page at the same width.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Saved {
    page: u64,
    width: f32,
    font: f32,
    offset: f32,
}

pub struct Preview {
    saved: Option<Saved>,
    font: f32,
    // A two-page PDF spread can keep reporting its leading page after a turn.
    selected: Option<(u64, u64)>,
    pending: Option<(u64, Layout)>,
    ready: Option<(Layout, Tiles)>,
    scroll: ScrollHandle,
}

impl Preview {
    fn new(font: f32) -> Self {
        Self { saved: None, font, selected: None, pending: None, ready: None, scroll: ScrollHandle::new() }
    }

    pub fn resume(saved: Saved) -> Option<Self> {
        let valid = (8.0..=120.).contains(&saved.font) && saved.offset.is_finite() && saved.offset <= 0.;
        valid.then(|| Self { saved: Some(saved), ..Self::new(saved.font) })
    }

    #[cfg(any(test, target_os = "android"))]
    pub fn checkpoint(&self) -> Option<Saved> {
        let Some((layout, _)) = self.ready.as_ref() else { return self.saved };
        Some(Saved { page: layout.page, width: layout.width, font: layout.font, offset: self.scroll.offset().y.into() })
    }

    fn source(&mut self, visible: u64) -> u64 {
        if let Some((from, selected)) = self.selected {
            if visible == from {
                return selected;
            }
            self.selected = None;
        }
        visible
    }

    pub fn synced(&mut self) {
        self.saved = None;
        self.selected = None;
    }

    pub fn accept(&mut self, id: u64, tiles: Tiles) {
        if let Some((_, layout)) = self.pending.take_if(|(request, _)| *request == id) {
            self.scroll = ScrollHandle::new();
            if let Some(saved) = self.saved.take()
                && tiles.is_ok() && saved.page == layout.page && saved.width == layout.width && saved.font == layout.font {
                self.scroll.set_offset(gpui::point(px(0.), px(saved.offset)));
            }
            self.ready = Some((layout, tiles));
        }
    }

    // At most one layout is queued. Rapid changes go straight to the most
    // recent request after the worker completes, with no stale frames.
    fn request(&mut self, layout: Layout) -> Option<u64> {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        if self.pending.is_some() || self.ready.as_ref().is_some_and(|(done, _)| *done == layout) {
            return None;
        }
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.pending = Some((id, layout));
        self.ready = None;
        Some(id)
    }
}

impl Readest {
    pub fn preview_page(&mut self) {
        let Some(r) = self.reader.as_mut().filter(|r| r.fixed && r.book.format == "PDF") else { return };
        r.bars = false;
        r.auto = None;
        r.reflow = Some(Preview::new(r.style.settings.default_font_size));
    }

    pub fn close_preview(&mut self) -> bool {
        self.reader.as_mut().and_then(|r| r.reflow.take()).is_some()
    }

    pub fn render_reflow(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let over = self.over_window();
        let top = self.under_status().max(px(0.));
        let width = f32::from(Self::room(window).width - over.left - over.right).floor().clamp(1., 800.);
        let r = self.reader.as_mut()?;
        let view = r.reflow.as_mut()?;
        let page = r.page.as_ref()?;
        let (visible, total) = (page.number, page.numbers);
        let current = view.source(visible);
        let layout = Layout { page: current, width, font: view.font, dark: r.style.dark };
        if let Some(id) = view.request(layout) {
            let mut style = r.style.clone();
            style.width = width;
            style.height = 600.;
            style.scale = window.scale_factor().clamp(1.5, 2.);
            style.settings.default_font_size = view.font;
            if r.asks.send(Ask::Reflow(id, current.saturating_sub(1) as usize, Box::new(style))).is_err() {
                view.accept(id, Err("The PDF is no longer open.".into()));
            }
        }
        let done = view.ready.as_ref().filter(|(done, _)| *done == layout);
        let body = match done {
            Some((_, Ok(tiles))) => {
                let pages = tiles.iter().map(|tile| {
                    let size = tile.size(0);
                    let height = width * i32::from(size.height) as f32 / (i32::from(size.width) as f32).max(1.);
                    img(tile.clone()).w(px(width)).h(px(height)).flex_none()
                });
                let body = div().id("reflowed-page").w_full().flex().flex_col().items_center().children(pages);
                ui::scrolls(div().size_full(), body).at(Some(view.scroll.clone())).into_any_element()
            }
            Some((_, Err(error))) => div().size_full().flex().flex_col().items_center().justify_center().p_5().gap_4()
                .child(div().text_center().child(error.clone()))
                .child(ui::plate("Keep original layout", t.primary, t.solid, &t).on_click(cx.listener(|this, _, _, cx| {
                    this.close_preview();
                    cx.notify();
                }))).into_any_element(),
            None => div().size_full().flex().items_center().justify_center().gap_2()
                .child(ui::spinner(20., t.text, &t)).child("Reflowing page…").into_any_element(),
        };
        let button = |icon: &'static str, label: &'static str, allowed: bool| {
            ui::round(icon, 40., 20., label, &t).when(!allowed, |el| el.opacity(0.35))
        };
        let turn = |forward: bool, cx: &mut Context<Self>| {
            let allowed = if forward { current < total } else { current > 1 };
            let (icon, label) = if forward { ("MdChevronRight", "Next PDF page") } else { ("MdChevronLeft", "Previous PDF page") };
            button(icon, label, allowed).when(allowed, |el| el.on_click(cx.listener(move |this, _, _, cx| {
                let page = if forward { current + 1 } else { current - 1 };
                if let Some(view) = this.reader.as_mut().and_then(|r| r.reflow.as_mut()) {
                    view.selected = Some((visible, page));
                    this.ask(Ask::Number(page));
                }
                cx.notify();
            })))
        };
        let font = view.font;
        let size = self.stepper("Reflow Font Size", font, 1., (8., 120.), cx, |this, to, _| {
            if let Some(view) = this.reader.as_mut().and_then(|r| r.reflow.as_mut()) {
                view.font = to;
            }
        });
        let header = div().flex_none().flex().items_center().justify_between().px_2().py_1().bg(t.base100)
            .child(ui::plate("Original", t.base200, t.text, &t).on_click(cx.listener(|this, _, _, cx| {
                this.close_preview();
                cx.notify();
            })))
            .child(size);
        let footer = div().flex_none().flex().items_center().justify_center().py_1().gap_3().bg(t.base100)
            .child(turn(false, cx)).child(format!("PDF {current} / {total}")).child(turn(true, cx));
        Some(div().id("reflow-preview").absolute().inset_0().occlude()
            .pt(top).pb(over.bottom).pl(over.left).pr(over.right).flex().flex_col().bg(t.page).text_color(t.text)
            .child(header).child(div().flex_1().min_h_0().child(body)).child(footer).into_any_element())
    }
}

#[test]
fn a_preview_coalesces_requests_and_discards_stale_tiles() {
    let mut view = Preview::new(18.);
    let source = Layout { page: 3, width: 388., font: 18., dark: false };
    let next = Layout { page: 4, ..source };
    let first = view.request(source).unwrap();
    assert_eq!(view.request(next), None);
    view.accept(first, Ok(vec![]));
    let second = view.request(next).unwrap();
    assert!(view.ready.is_none());
    view.accept(first, Ok(vec![]));
    assert!(view.ready.is_none());
    view.accept(second, Err("Keep original layout".into()));
    assert!(view.request(next).is_none());
    assert!(view.request(Layout { width: 490., ..next }).is_some());
}

#[test]
fn a_cloud_or_source_page_change_resets_the_preview_selection() {
    let mut view = Preview::new(18.);
    view.selected = Some((3, 4));
    assert_eq!(view.source(3), 4);
    assert_eq!(view.source(7), 7);
    view.selected = Some((7, 8));
    view.synced();
    assert_eq!(view.source(7), 7);
}

#[test]
fn only_the_matching_restored_page_gets_the_scroll_offset() {
    let layout = Layout { page: 3, width: 390., font: 19.5, dark: false };
    let mut view = Preview::new(layout.font);
    let id = view.request(layout).unwrap();
    view.accept(id, Ok(Vec::new()));
    view.scroll.set_offset(gpui::point(px(0.), px(-510.)));
    let saved = view.checkpoint().unwrap();
    for (page, width, sync, offset) in [(3, 390., false, -510.), (1, 390., false, 0.), (3, 704., false, 0.), (3, 390., true, 0.)] {
        let mut view = Preview::resume(saved).unwrap();
        if sync { view.synced(); }
        let id = view.request(Layout { page, width, ..layout }).unwrap();
        view.accept(id, Ok(Vec::new()));
        assert_eq!(view.scroll.offset().y, px(offset));
    }
}
