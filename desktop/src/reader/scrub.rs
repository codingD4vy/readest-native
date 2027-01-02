use super::*;
use readest_core::pdf::{plans, reflow::Options};

#[derive(Default)]
pub(super) struct Scrub {
    mark: Option<String>,
    previewed: bool,
    version: Option<(Options, u64)>,
    checking: Option<Task<()>>,
    ready: Option<Arc<Vec<bool>>>,
}

impl Scrub {
    // A readiness scan can finish mid-drag. A stationary thumb still needs
    // to navigate on release if its target was never previewed.
    fn dispatch(&mut self, same: bool, ready: bool, done: bool) -> bool {
        let sent = same && self.previewed;
        self.previewed = !done && (sent || ready);
        !sent && (ready || done)
    }
}

impl Readest {
    // Check only while the progress controls are available. Never read or
    // decompress a plan on the UI thread or while the thumb is moving.
    pub(super) fn check_scrubber(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let Some((options, pages)) = r.page.as_ref().and_then(|p| Some((p.viewport.reflow?, p.numbers as usize))) else {
            if r.scrub.version.is_some() { r.scrub = Scrub::default(); }
            return;
        };
        if !r.near() || r.slide.is_some() { return }
        let version = (options, plans::page_revision());
        if r.scrub.version == Some(version) || r.scrub.checking.is_some() { return }
        if r.scrub.version.is_none_or(|v| v.0 != options) { r.scrub.ready = None; }
        r.scrub.version = Some(version);
        let hash = r.book.hash.clone();
        let dir = lock(&self.library).book_dir(&hash);
        let work = cx.background_spawn(async move { plans::prepared(&dir, options, pages) });
        r.scrub.checking = Some(cx.spawn(async move |this, cx| {
            let ready = work.await;
            let _ = this.update(cx, |this, cx| {
                if let Some(r) = &mut this.reader && r.book.hash == hash && r.scrub.version == Some(version) {
                    r.scrub.ready = Some(Arc::new(ready));
                    r.scrub.checking = None;
                    cx.notify();
                }
            });
        }));
    }
}

#[derive(Clone)]
pub(crate) struct TrackMarks {
    thumb: f32,
    ticks: Vec<f32>,
    ready: Option<Arc<Vec<bool>>>,
}

impl TrackMarks {
    pub fn precise(&self) -> bool { self.ready.is_some() || !self.ticks.is_empty() }

    pub fn paint(&self, b: Bounds<Pixels>, inset: Pixels, t: &Theme, window: &mut Window) {
        let width = b.size.width - inset * 2.;
        if width < px(24.) { return }
        if let Some(ready) = &self.ready {
            let count = ready.len().max(1);
            let x = |i| b.left() + inset + width * (i as f32 / count as f32);
            // One grey stroke per gap, including holes inside a prepared run.
            let mut start = 0;
            for end in ready.iter().enumerate().filter_map(|(i, &yes)| yes.then_some(i)).chain([count]) {
                if start < end {
                    let thumb = b.left() + inset + width * self.thumb;
                    for (a, z) in [(x(start), x(end).min(thumb - inset)), (x(start).max(thumb + inset), x(end))] {
                        if a >= z { continue }
                        let band = Bounds::new(point(a, b.center().y - px(2.)), size(z - a, px(4.)));
                        window.paint_quad(fill(band, theme::hsla(if t.dark { 0x666666 } else { 0xaaaaaa })).corner_radii(px(2.)));
                    }
                }
                start = end + 1;
            }
        }
        paint_bookmarks(&self.ticks, self.thumb, b, inset, t, window);
    }
}

// The native PDF reader uses one-based page numbers. A reflow has one
// equally weighted spine item per source sheet.
fn destination(part: f32, count: usize) -> usize {
    ((f64::from(part) * count as f64) as usize).min(count.saturating_sub(1))
}

fn can_preview(ready: &[bool], page: usize) -> bool {
    // A reflow page can borrow a passage from either neighbor. Idle
    // preparation also reaches two sheets ahead.
    !ready.is_empty() && page < ready.len()
        && ready[page.saturating_sub(2)..(page + 3).min(ready.len())].iter().all(|p| *p)
}

// Use distances on the track, not percentages of a book. A slightly wider
// release radius avoids flicker, but a closer neighbor can still take over.
fn snap<'a>(marks: impl Iterator<Item = (f32, &'a Note)>, at: f32, width: f32, held: Option<&str>) -> Option<(f32, &'a Note)> {
    if width < 24. { return None }
    let mut best = None;
    let mut distance = f32::INFINITY;
    for (part, note) in marks {
        let d = (at - part).abs() * width;
        let current = held == Some(note.id.as_str());
        // Keep the very ends reachable even in a book with nearby bookmarks.
        if (at == 0. || at == 1.) && at != part { continue }
        if d > (if current { 8. } else { 5. }) { continue }
        let score = if current { d - 0.75 } else { d };
        if score < distance {
            best = Some((part, note));
            distance = score;
        }
    }
    best
}

impl Reader {
    fn scrub_marks(&self) -> impl Iterator<Item = (f32, &Note)> {
        // Stored locations are independent of the screen count at this font size.
        let total = self.page.as_ref().map_or(0., |p| p.numbers as f64);
        self.notes.iter().rev().filter_map(move |note| {
            let page = note.page?;
            (note.kind == "bookmark" && note.is_shown() && page >= 1. && page <= total && total.is_finite())
                .then(|| ((page / total) as f32, note))
        })
    }

    pub(crate) fn track_marks(&self, thumb: f32) -> TrackMarks {
        let ticks = if crate::mods::mods().scrub_bookmarks { self.scrub_marks().map(|(at, _)| at).collect() } else { Vec::new() };
        let ready = self.page.as_ref().filter(|p| p.viewport.reflow.is_some())
            .map(|_| self.scrub.ready.clone().unwrap_or_default());
        TrackMarks { thumb, ticks, ready }
    }

    pub(crate) fn scrub_to(&mut self, to: f32, width: f32, done: bool) {
        let target = if crate::mods::mods().scrub_bookmarks {
            snap(self.scrub_marks(), to, width, self.scrub.mark.as_deref()).map(|(at, note)| (at, note.id.clone()))
        } else { None };
        let (part, id) = target.map_or((to, None), |(at, id)| (at, Some(id)));
        let same = self.slide == Some(part) && self.scrub.mark == id;
        let reflow = self.page.as_ref().is_some_and(|p| p.viewport.reflow.is_some());
        let preview = !reflow || self.scrub.ready.as_ref().is_some_and(|ready| {
            let page = if id.is_some() {
                ((part * ready.len() as f32).round() as usize).saturating_sub(1)
            } else {
                destination(part, ready.len())
            };
            can_preview(ready, page)
        });
        if self.scrub.dispatch(same, preview, done) {
            self.ask(match &id {
                Some(id) => Ask::ScrubBookmark(id.clone()),
                None => Ask::Fraction(f64::from(part)),
            });
        }
        self.slide = (!done).then_some(part);
        self.scrub.mark = if done { None } else { id };
    }
}

fn paint_bookmarks(marks: &[f32], thumb: f32, b: Bounds<Pixels>, inset: Pixels, t: &Theme, window: &mut Window) {
    let width = b.size.width - inset * 2.;
    if width < px(24.) { return }
    for &at in marks {
        if width * (at - thumb).abs() <= inset { continue }
        let x = b.left() + inset + width * at;
        let y = b.center().y;
        for (w, h, color) in [(4., 12., t.base100), (2., 10., t.text)] {
            let tick = Bounds::new(point(x - px(w / 2.), y - px(h / 2.)), size(px(w), px(h)));
            window.paint_quad(fill(tick, color).corner_radii(px(w / 2.)));
        }
    }
}

impl Readest {
    pub(crate) fn scrub_label(&self) -> Option<Div> {
        let r = self.reader.as_ref()?;
        let id = r.scrub.mark.as_ref()?;
        let mark = r.notes.iter().find(|n| &n.id == id)?;
        let text = mark.text.as_deref().unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
        let t = &self.theme;
        Some(div().min_w_0().max_w(px(360.)).flex().items_center().gap_2().rounded_lg().bg(t.base100).lined(t).px_3().py_1()
            .child(icon("MdBookmark", 16., t.primary))
            .child(div().min_w_0().truncate().text_sm().line_height(px(24.)).text_color(t.text)
                .child(if text.is_empty() { "Bookmark".to_owned() } else { text })))
    }
}

#[test]
fn bookmarks_catch_near_the_thumb_but_let_it_go() {
    let a = Note::new("bookmark", String::new(), "first".into());
    let b = Note::new("bookmark", String::new(), "second".into());
    let marks = [(0.40, &a), (0.43, &b)];
    let choose = |x, held| snap(marks.into_iter(), x, 200., held).map(|v| v.0);
    assert_eq!(choose(0.38, None), Some(0.4));
    assert_eq!(choose(0.37, None), None);
    assert_eq!(choose(0.37, Some(a.id.as_str())), Some(0.4));
    assert_eq!(choose(0.35, Some(a.id.as_str())), None);
    assert_eq!(choose(0.426, Some(a.id.as_str())), Some(0.43));
    assert_eq!(choose(0.401, Some(b.id.as_str())), Some(0.4));
    assert!(snap([(0.99, &b)].into_iter(), 1., 100., None).is_none());
    assert!(snap([(1., &b)].into_iter(), 1., 100., None).is_some());
    assert!(snap(marks.into_iter(), 0.4, 10., None).is_none());
}

#[test]
fn missing_reflow_pages_wait_for_release_including_at_the_ends() {
    assert_eq!(destination(1., 6), 5);
    assert_eq!(destination(0., 6), 0);
    assert_eq!(destination(0.5, 6), 3);
    assert!(!can_preview(&[], 0));
    let ready = [true, true, true, false, false, false];
    assert!(can_preview(&ready, 0));
    assert!(!can_preview(&ready, 1));
    assert!(!can_preview(&ready, 3));
    assert!(!can_preview(&ready, 5));
    assert!(can_preview(&[true; 6], 5));
}

#[test]
fn only_dispatch_a_drag_target_once_even_when_readiness_changes() {
    let mut scrub = Scrub::default();
    assert!(!scrub.dispatch(false, false, false));
    assert!(scrub.dispatch(true, true, true));
    assert!(scrub.dispatch(false, true, false));
    assert!(!scrub.dispatch(true, true, false));
    assert!(!scrub.dispatch(true, true, true));
    assert!(scrub.dispatch(false, true, false));
    assert!(!scrub.dispatch(false, false, false));
    assert!(scrub.dispatch(true, false, true));
}
