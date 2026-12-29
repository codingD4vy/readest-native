//! On-demand PDF reflow in the ordinary reader, with optional links to notes on the page.
use crate::{Readest, mods, ui};
use gpui::{AnyElement, ClickEvent, Context, FontWeight, RenderImage, Role, ScrollHandle, Window, div, img, prelude::*, px};
use readest_core::{library::lock, pdf::reflow::{Math, Notes, Options, Page}, reader::Ask};
use std::{cell::OnceCell, fs, io, path::Path, sync::{Arc, atomic::{AtomicU64, Ordering}}};

type Tiles = Result<Page<Arc<RenderImage>>, String>;
pub const MATH: [(Math, &str); 3] = [(Math::Auto, "Automatic"), (Math::Original, "As printed"), (Math::Text, "Prefer text")];
pub const NOTES: [(Notes, &str); 4] = [(Notes::Auto, "Automatic"), (Notes::Inline, "On the page"), (Notes::Popup, "Pop-ups"), (Notes::None, "No footnotes")];

// Local to this copy of the book. Only the two choices are stored, never the notes.
fn read_options(file: &Path) -> Option<Options> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

fn write_options(file: &Path, options: Option<Options>) -> io::Result<()> {
    let Some(options) = options else {
        return match fs::remove_file(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    };
    let next = file.with_extension("new");
    fs::write(&next, serde_json::to_vec(&options)?)?;
    fs::rename(next, file)
}

#[derive(Clone, Copy, PartialEq)]
struct Layout {
    page: u64,
    width: f32,
    font: f32,
    options: Options,
    revision: u64,
}

/// Only restore a scroll offset when the same page was typeset with the same preferences.
#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub struct Saved {
    page: u64,
    width: f32,
    font: f32,
    offset: f32,
    #[serde(default)]
    options: Options,
}

#[derive(Clone, Copy)]
enum Panel {
    Options,
    Note(usize),
}

pub struct Preview {
    saved: Option<Saved>,
    local: OnceCell<Option<Options>>,
    panel: Option<Panel>,
    revision: u64,
    // A two-page PDF spread can keep reporting its leading page after a turn.
    selected: Option<(u64, u64)>,
    pending: Option<(u64, Layout)>,
    ready: Option<(Layout, Tiles)>,
    scroll: ScrollHandle,
}

impl Preview {
    fn new() -> Self {
        Self { saved: None, local: OnceCell::new(), panel: None, revision: 0, selected: None, pending: None, ready: None, scroll: ScrollHandle::new() }
    }

    pub fn resume(saved: Saved) -> Option<Self> {
        let valid = saved.font.is_finite() && saved.font > 0. && saved.offset.is_finite() && saved.offset <= 0.;
        valid.then(|| Self { saved: Some(saved), ..Self::new() })
    }

    #[cfg(any(test, target_os = "android"))]
    pub fn checkpoint(&self) -> Option<Saved> {
        let Some((layout, _)) = self.ready.as_ref() else { return self.saved };
        Some(Saved { page: layout.page, width: layout.width, font: layout.font, options: layout.options, offset: self.scroll.offset().y.into() })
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
        self.panel = None;
    }

    pub fn restyle(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn accept(&mut self, id: u64, tiles: Tiles) {
        if let Some((_, layout)) = self.pending.take_if(|(request, _)| *request == id) {
            self.scroll = ScrollHandle::new();
            if let Some(saved) = self.saved.take()
                && tiles.is_ok() && saved.page == layout.page && saved.width == layout.width
                && saved.font == layout.font && saved.options == layout.options {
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
        if matches!(self.panel, Some(Panel::Note(_))) {
            self.panel = None;
        }
        Some(id)
    }
}

impl Readest {
    pub fn preview_page(&mut self) {
        let Some(r) = self.reader.as_mut().filter(|r| r.fixed && r.book.format == "PDF") else { return };
        r.bars = false;
        r.auto = None;
        r.reflow = Some(Preview::new());
    }

    pub fn close_preview(&mut self) -> bool {
        let Some(r) = &mut self.reader else { return false };
        if let Some(view) = &mut r.reflow && view.panel.take().is_some() {
            return true;
        }
        r.reflow.take().is_some()
    }

    pub fn reflow_options(&mut self) {
        if let Some(r) = &mut self.reader && let Some(view) = &mut r.reflow {
            r.bars = false;
            view.panel = Some(Panel::Options);
        }
    }

    fn set_reflow_options(&mut self, options: Option<Options>, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let Some(view) = &mut r.reflow else { return };
        let file = lock(&self.library).book_dir(&r.book.hash).join("reflow.json");
        match write_options(&file, options) {
            Ok(()) => view.local = OnceCell::from(options),
            Err(e) => self.say(format!("Could not save reflow options. {e}"), true, cx),
        }
        cx.notify();
    }

    /// A turn always selects one source page, even for a scrolling or two-page PDF.
    pub(crate) fn turn_reflow(&mut self, by: isize) -> bool {
        let Some(r) = &mut self.reader else { return false };
        let Some(view) = &mut r.reflow else { return false };
        if view.panel.is_none() && let Some(p) = &r.page {
            let current = view.source(p.number);
            let page = current.saturating_add_signed(by as i64).clamp(1, p.numbers.max(1));
            if page != current {
                view.selected = Some((p.number, page));
                r.ask(Ask::Number(page));
            }
        }
        true
    }

    pub fn render_reflow(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let over = self.over_page();
        let s = &self.settings;
        let top = self.under_status().max(px(if s.show_header { s.margin_top_px.max(16.) } else { s.compact_margin_top_px }));
        let bottom = over.bottom.max(px(if s.show_footer { s.margin_bottom_px.max(18.) } else { s.compact_margin_bottom_px }));
        let r = self.reader.as_mut()?;
        let view = r.reflow.as_mut()?;
        let page = r.page.as_ref()?;
        let current = view.source(page.number);
        let width = f32::from(px(r.style.width) - over.left - over.right).floor().clamp(1., 800.);
        let local = view.local.get_or_init(|| {
            let file = lock(&self.library).book_dir(&r.book.hash).join("reflow.json");
            read_options(&file)
        });
        let options = local.unwrap_or_else(|| mods::mods().reflow);
        let layout = Layout { page: current, width, font: r.style.settings.default_font_size, options, revision: view.revision };
        if let Some(id) = view.request(layout) {
            let mut style = r.style.clone();
            style.width = width;
            style.height = 600.;
            style.scale = window.scale_factor().clamp(1.5, 2.);
            if r.asks.send(Ask::Reflow(id, current.saturating_sub(1) as usize, Box::new(style), options)).is_err() {
                view.accept(id, Err("The PDF is no longer open.".into()));
            }
        }
        let done = view.ready.as_ref().filter(|(done, _)| *done == layout);
        let body = match done {
            Some((_, Ok(page))) => {
                let pages = page.tiles.iter().map(|tile| {
                    let size = tile.size(0);
                    let height = width * i32::from(size.height) as f32 / (i32::from(size.width) as f32).max(1.);
                    img(tile.clone()).w(px(width)).h(px(height)).flex_none()
                });
                // The note rectangles and tiles share one strip, so scrolling and centering move both together.
                let links = page.links.iter().enumerate().map(|(i, note)| {
                    let b = &note.rect;
                    let (w, h) = (b.width.max(32.), b.height.max(28.));
                    div().id(("reflow-note", i)).role(Role::Button).aria_label(format!("Read footnote {}", note.number))
                        .absolute().left(px((b.x - (w - b.width) / 2.).clamp(0., (width - w).max(0.))))
                        .top(px((b.y - (h - b.height) / 2.).max(0.))).w(px(w)).h(px(h)).cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            if let Some(view) = this.reader.as_mut().and_then(|r| r.reflow.as_mut()) {
                                view.panel = Some(Panel::Note(i));
                            }
                            cx.notify();
                        }))
                });
                let strip = div().relative().w(px(width)).flex_none().flex().flex_col().children(pages).children(links);
                let body = div().id("reflowed-page").w_full().flex().flex_col().items_center().child(strip);
                ui::scrolls(div().size_full(), body).at(Some(view.scroll.clone())).into_any_element()
            }
            Some((_, Err(error))) => div().size_full().flex().flex_col().items_center().justify_center().px_5().gap_3()
                .when(!ui::short(), |el| el.child(ui::icon("PiBookOpenText", 36., t.quiet)))
                .child(div().max_w(px(320.)).text_center().text_color(t.quiet).child(error.clone()))
                .child(ui::plate("View original PDF", t.primary, t.on_primary(), &t).h(px(48.)).on_click(cx.listener(|this, _, _, cx| {
                    cx.stop_propagation();
                    this.close_preview();
                    cx.notify();
                }))).into_any_element(),
            None => div().size_full().flex().items_center().justify_center().gap_3().text_sm().text_color(t.quiet)
                .child(ui::spinner(20., t.primary, &t)).child(format!("Reflowing page {current}…")).into_any_element(),
        };
        let area = r.area.clone();
        Some(div().id("reflow-preview").absolute().inset_0().occlude()
            .pt(top).pb(bottom).pl(over.left).pr(over.right).bg(t.page).text_color(t.text)
            .child(ui::drawn(move |bounds, _| area.set(bounds)).absolute().inset_0())
            .child(body)
            .on_click(cx.listener(|this, e: &ClickEvent, _, cx| {
                cx.stop_propagation();
                if let Some(r) = &this.reader {
                    this.clicked(r.at(e.position()).0, cx);
                    cx.notify();
                }
            })).into_any_element())
    }

    pub fn render_reflow_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let view = self.reader.as_ref()?.reflow.as_ref()?;
        let (title, content) = match view.panel? {
            Panel::Note(index) => {
                let (layout, page) = view.ready.as_ref()?;
                let note = page.as_ref().ok()?.links.get(index)?;
                let size = layout.font.clamp(16., 36.);
                let words = div().text_size(px(size)).line_height(px(size * 1.5)).child(ui::said(note.text.clone()));
                (format!("Footnote {}", note.number), words)
            }
            Panel::Options => {
                let local = view.local.get().copied().flatten();
                let options = local.unwrap_or_else(|| mods::mods().reflow);
                let row = |group: &'static str, label: &'static str, option: Options, cx: &mut Context<Self>| {
                    let on = option == options;
                    div().id(gpui::SharedString::from(format!("{group} {label}"))).role(Role::RadioButton).aria_label(format!("{group}, {label}"))
                        .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                        .min_h(px(46.)).px_3().flex().items_center().justify_between().cursor_pointer()
                        .hover(move |s| s.bg(t.base200)).child(label)
                        .when(on, |el| el.child(ui::icon("MdCheck", 20., t.tint(t.primary, 1.))))
                        .on_click(cx.listener(move |this, _, _, cx| this.set_reflow_options(Some(option), cx))).into_any_element()
                };
                let math = MATH.map(|(math, label)| row("Math", label, Options { math, ..options }, cx));
                let notes = NOTES.map(|(notes, label)| row("Footnotes", label, Options { notes, ..options }, cx));
                let hint = |text: &'static str| div().mt_2().text_sm().text_color(t.quiet).child(text);
                let content = div()
                    .child(hint(if local.is_some() { "Saved for this PDF on this device." } else { "Using defaults from Mods. Changes apply only to this PDF." }))
                    .child(ui::heading("Math", &t).mt_3()).child(ui::full_card(math, &t))
                    .child(hint(match options.math {
                        Math::Auto => "Keep complex formulas as printed and reflow ordinary text.",
                        Math::Original => "Keep lines containing formulas as printed.",
                        Math::Text => "Use the reading font for simple symbols. Preserve complex formulas.",
                    }))
                    .child(ui::heading("Footnotes", &t).mt_3()).child(ui::full_card(notes, &t))
                    .child(hint(match options.notes {
                        Notes::Auto => "Keep detected footnotes on the page.",
                        Notes::Inline => "Group notes below the text with a divider.",
                        Notes::Popup => "Tap a linked number to read its note. Unmatched notes stay on the page.",
                        Notes::None => "Treat possible notes as ordinary text.",
                    }))
                    .when(local.is_some(), |el| el.child(ui::plate("Use Mods defaults", t.base200, t.text, &t)
                        .mt_3().w_full().h(px(48.)).on_click(cx.listener(|this, _, _, cx| this.set_reflow_options(None, cx)))));
                ("Reflow options".to_string(), content)
            }
        };
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            cx.stop_propagation();
            if let Some(view) = this.reader.as_mut().and_then(|r| r.reflow.as_mut()) {
                view.panel = None;
            }
            cx.notify();
        };
        let head = div().flex_none().flex().items_center().justify_between().pl_5().pr_1().py_1().border_b_1().border_color(t.lines())
            .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
            .child(ui::button("MdClose", 18., "Close", &t).size(px(48.)).on_click(cx.listener(move |this, _, _, cx| close(this, cx))));
        let inside = div().id("reflow-panel").px_5().pt_2().pb_5().child(content);
        let body = ui::scrolls(div().max_h(px((ui::high() * 0.85 - 60.).max(72.))), inside);
        let shade = ui::darkens(div().absolute().inset_0().occlude(), if t.eink { 0. } else { 0.36 })
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| close(this, cx)));
        Some(div().absolute().inset_0().flex().items_center().justify_center().p_3()
            .child(shade).child(ui::dialog_box(448., &t).child(head).child(body)).into_any_element())
    }
}

#[cfg(test)]
fn empty_page() -> Tiles {
    Ok(Page { tiles: vec![], links: vec![] })
}

#[test]
fn a_preview_coalesces_requests_and_discards_stale_tiles() {
    let mut view = Preview::new();
    let source = Layout { page: 3, width: 388., font: 18., options: Options::default(), revision: 0 };
    let next = Layout { page: 4, ..source };
    let first = view.request(source).unwrap();
    assert_eq!(view.request(next), None);
    view.accept(first, empty_page());
    let second = view.request(next).unwrap();
    assert!(view.ready.is_none());
    view.accept(first, empty_page());
    assert!(view.ready.is_none());
    view.accept(second, Err("Keep original layout".into()));
    assert!(view.request(next).is_none());
    view.restyle();
    assert!(view.request(Layout { revision: view.revision, ..next }).is_some());
}

#[test]
fn a_cloud_or_source_page_change_resets_the_preview_selection() {
    let mut view = Preview::new();
    view.selected = Some((3, 4));
    assert_eq!(view.source(3), 4);
    assert_eq!(view.source(7), 7);
    view.selected = Some((7, 8));
    view.panel = Some(Panel::Note(0));
    view.synced();
    assert!(view.panel.is_none());
    assert_eq!(view.source(7), 7);
}

#[test]
fn only_the_matching_restored_page_gets_the_scroll_offset() {
    let layout = Layout { page: 3, width: 390., font: 19.5, options: Options::default(), revision: 0 };
    let mut view = Preview::new();
    let id = view.request(layout).unwrap();
    view.accept(id, empty_page());
    view.scroll.set_offset(gpui::point(px(0.), px(-510.)));
    let saved = view.checkpoint().unwrap();
    for (page, width, sync, notes, offset) in [(3, 390., false, Notes::Auto, -510.), (1, 390., false, Notes::Auto, 0.),
        (3, 704., false, Notes::Auto, 0.), (3, 390., true, Notes::Auto, 0.), (3, 390., false, Notes::Popup, 0.)] {
        let mut view = Preview::resume(saved).unwrap();
        if sync { view.synced(); }
        let id = view.request(Layout { page, width, options: Options { notes, ..layout.options }, ..layout }).unwrap();
        view.accept(id, empty_page());
        assert_eq!(view.scroll.offset().y, px(offset));
    }
}

#[test]
fn per_book_preferences_survive_reopening_and_can_follow_mods_again() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&dir).unwrap();
    let file = dir.join("reflow.json");
    let options = Options { math: Math::Original, notes: Notes::Popup };
    assert_eq!(read_options(&file), None);
    write_options(&file, Some(options)).unwrap();
    assert_eq!(read_options(&file), Some(options));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    write_options(&file, None).unwrap();
    assert_eq!(read_options(&file), None);
    fs::remove_dir(dir).unwrap();
}
