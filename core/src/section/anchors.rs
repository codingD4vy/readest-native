//! Translate between the PDF's text bytes and the live text nodes. A run may
//! be split by EPUB markup, and one paragraph can contain two printed pages.
use super::{Dom, Place, Section};
use std::ops::Range;

pub(super) struct Span {
    start: Place,
    page: usize,
    source: Range<usize>,
}

impl Section {
    fn spans(&self) -> &[Span] {
        self.pdf_spans.get_or_init(|| {
            let mut spans = Vec::new();
            let dom = Dom(&self.doc);
            for p in dom.inside(self.doc.root_element().id) {
                let Some(data) = dom.attr(p, "data-pdf") else { continue };
                let Ok(runs) = serde_json::from_str::<Vec<[usize; 4]>>(data) else { continue };
                let mut base = 0;
                for (node, text) in dom.texts(p) {
                    let end = base + text.len();
                    if self.doc.get_node(node).is_some_and(|n| n.inline_root_ancestor().is_some()) {
                        for &[at, page, raw, len] in &runs {
                            let (a, b) = (at.max(base), at.saturating_add(len).min(end));
                            if a >= b || page.abs_diff(self.index) > 1 || !text.is_char_boundary(a - base) || !text.is_char_boundary(b - base) {
                                continue;
                            }
                            let Some(last) = raw.checked_add(b - at) else { continue };
                            let start = Place { node, offset: a - base };
                            spans.push(Span { start, page, source: raw + (a - at)..last });
                        }
                    }
                    base = end;
                }
            }
            spans
        })
    }

    pub(crate) fn pdf_position(&self, place: Place) -> Option<(usize, usize)> {
        let span = self.spans().iter().find(|s| s.start.node == place.node && place.offset < s.start.offset + s.source.len())?;
        Some((span.page, span.source.start + place.offset.saturating_sub(span.start.offset)))
    }

    pub(crate) fn pdf_ranges(&self, a: Place, b: Place, out: &mut Vec<[usize; 3]>) {
        for (node, start, end) in self.text_between(a, b) {
            for span in self.spans().iter().filter(|s| s.start.node == node) {
                let from = start.saturating_sub(span.start.offset);
                let to = end.saturating_sub(span.start.offset).min(span.source.len());
                if from >= to { continue }
                let (a, b) = (span.source.start + from, span.source.start + to);
                if let Some(last) = out.last_mut().filter(|last| last[0] == span.page && last[2] == a) {
                    last[2] = b;
                } else {
                    out.push([span.page, a, b]);
                }
            }
        }
    }

    /// Return just the portion of this source selection in the current section.
    pub(crate) fn pdf_places(&self, ranges: &[[usize; 3]]) -> Option<(Place, Place)> {
        let mut first = None;
        let mut last = None;
        for span in self.spans() {
            for &[page, from, to] in ranges {
                if page != span.page { continue }
                let (a, b) = (from.max(span.source.start), to.min(span.source.end));
                if a >= b { continue }
                let at = |pos| Place { node: span.start.node, offset: span.start.offset + (pos - span.source.start) };
                let text = self.text(span.start.node)?;
                let a = at(a);
                let b = at(b);
                let a = Place { offset: text.floor_char_boundary(a.offset), ..a };
                let b = Place { offset: text.ceil_char_boundary(b.offset), ..b };
                first.get_or_insert(a);
                last = Some(b);
            }
        }
        first.zip(last)
    }
}
