//! A text field: one line or several, with selection, the clipboard and input methods.

use gpui::{
    App, Bounds, ClipboardItem, Context, CursorStyle, ElementInputHandler, EntityInputHandler, EventEmitter, FocusHandle,
    Focusable, Hsla, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString,
    TextAlign, TextRun, UTF16Selection, UnderlineStyle, Window, WrappedLine, canvas, div, fill, point, prelude::*, px, size,
};
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

pub enum Typed {
    Changed,
    Enter,
    Escape,
    /// Tab, or back with shift.
    Next(bool),
}

#[derive(Default)]
struct History {
    undo: Vec<(String, Range<usize>, bool)>,
    redo: Vec<(String, Range<usize>, bool)>,
}

impl History {
    fn record(&mut self, text: &str, selection: Range<usize>, reversed: bool) {
        self.redo.clear();
        let mut bytes = text.len();
        let keep = self.undo.iter().rev().take(63).take_while(|(old, ..)| {
            bytes += old.len();
            bytes <= 1024 * 1024
        }).count();
        self.undo.drain(..self.undo.len() - keep);
        self.undo.push((text.to_owned(), selection, reversed));
    }

    fn step(&mut self, redo: bool, text: &mut String, selection: &mut Range<usize>, reversed: &mut bool) -> bool {
        let (from, to) = if redo { (&mut self.redo, &mut self.undo) } else { (&mut self.undo, &mut self.redo) };
        let Some((old, range, back)) = from.pop() else { return false };
        to.push((std::mem::replace(text, old), std::mem::replace(selection, range), std::mem::replace(reversed, back)));
        true
    }
}

#[test]
fn multiline_history_restores_selection_and_discards_abandoned_redo() {
    let mut history = History::default();
    let (mut text, mut range, mut back) = ("a\nb".to_string(), 1..1, false);
    history.record("aθb", 1..3, true);
    assert!(history.step(false, &mut text, &mut range, &mut back));
    assert_eq!((&*text, range.clone(), back), ("aθb", 1..3, true));
    assert!(history.step(true, &mut text, &mut range, &mut back));
    assert!(history.step(false, &mut text, &mut range, &mut back));
    history.record(&text, range.clone(), back);
    assert!(!history.step(true, &mut text, &mut range, &mut back));
}

pub struct Field {
    focus: FocusHandle,
    text: String,
    hint: SharedString,
    /// Others for less room, the longest first; and the number in them that is never cut.
    hints: (Vec<SharedString>, String),
    /// How much of the color of the text the hint has, where it has that color.
    pale: Option<f32>,
    /// Shown as dots, and not copied.
    secret: bool,
    lines: bool,
    history: Option<Box<History>>,
    drag_at: Option<Point<Pixels>>,
    /// What is in it is at its right end.
    at_end: bool,
    /// The caret is kept in view, until the wheel is turned.
    follows: bool,
    /// In a form: the fields before and after it, where Tab goes. Escape is for the form then.
    ring: Option<[FocusHandle; 2]>,
    /// A caret when empty; `reversed` when the caret is at its start.
    selected: Range<usize>,
    reversed: bool,
    /// What an input method is still composing.
    marked: Option<Range<usize>>,
    dragging: bool,
    /// How far the text is moved to keep the caret in view.
    over: Point<Pixels>,
    laid: Vec<WrappedLine>,
    bounds: Bounds<Pixels>,
    line_height: Pixels,
}

impl EventEmitter<Typed> for Field {}

impl Focusable for Field {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Field {
    pub fn new(hint: impl Into<SharedString>, cx: &mut Context<Self>) -> Self {
        Self {
            focus: cx.focus_handle(), text: String::new(), hint: hint.into(), hints: Default::default(), pale: None, secret: false, lines: false, at_end: false, follows: true, ring: None, selected: 0..0,
            reversed: false, marked: None, dragging: false, over: Point::default(), laid: Vec::new(), bounds: Bounds::default(),
            line_height: px(20.), history: None, drag_at: None,
        }
    }

    pub fn secret(mut self) -> Self {
        self.secret = true;
        self
    }

    pub fn lines(mut self) -> Self {
        self.lines = true;
        self
    }

    pub fn at_end(mut self) -> Self {
        self.at_end = true;
        self
    }

    /// Makes a form of these.
    pub fn ring(fields: &[gpui::Entity<Self>], cx: &mut App) {
        let all: Vec<FocusHandle> = fields.iter().map(|f| f.read(cx).focus.clone()).collect();
        for (i, f) in fields.iter().enumerate() {
            let ring = [all[(i + all.len() - 1) % all.len()].clone(), all[(i + 1) % all.len()].clone()];
            f.update(cx, |f, _| f.ring = Some(ring));
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn pale(mut self, part: f32) -> Self {
        self.pale = Some(part);
        self
    }

    pub fn set_hint(&mut self, hint: impl Into<SharedString>) {
        self.hint = hint.into();
    }

    /// Of these, the first is shown that is seen up to this number.
    pub fn set_hints(&mut self, hints: Vec<SharedString>, number: usize) {
        self.hint = hints[0].clone();
        self.hints = (hints, number.to_string());
    }

    pub fn selected(&self) -> Range<usize> {
        self.selected.clone()
    }

    /// Puts a text where another is, and the caret in it.
    pub fn put(&mut self, range: Range<usize>, text: &str, caret: usize, cx: &mut Context<Self>) {
        self.text.replace_range(range, text);
        (self.selected, self.reversed, self.marked, self.follows) = (caret..caret, false, None, true);
        cx.emit(Typed::Changed);
        cx.notify();
    }

    /// So that typing replaces what is there.
    /// Shows its beginning, however long it is.
    pub fn to_start(&mut self) {
        (self.selected, self.over, self.follows) = (0..0, Point::default(), false);
    }

    pub fn select(&mut self, range: Range<usize>) {
        (self.selected, self.reversed) = (range, false);
    }

    pub fn select_all(&mut self, cx: &mut Context<Self>) {
        (self.selected, self.reversed) = (0..self.text.len(), false);
        cx.notify();
    }

    pub fn set(&mut self, text: impl Into<String>, cx: &mut Context<Self>) {
        self.history = None;
        self.text = text.into();
        self.selected = self.text.len()..self.text.len();
        self.marked = None;
        cx.notify();
    }

    fn shown(&self) -> String {
        if self.secret { "•".repeat(self.text.chars().count()) } else { self.text.clone() }
    }

    /// Between offsets in the text and in what is shown of it.
    fn to_shown(&self, at: usize) -> usize {
        if self.secret { self.text[..at].chars().count() * '•'.len_utf8() } else { at }
    }

    fn of_shown(&self, at: usize) -> usize {
        if !self.secret {
            return at.min(self.text.len());
        }
        self.text.char_indices().nth(at / '•'.len_utf8()).map_or(self.text.len(), |c| c.0)
    }

    fn caret(&self) -> usize {
        if self.reversed { self.selected.start } else { self.selected.end }
    }

    fn move_to(&mut self, at: usize, select: bool, cx: &mut Context<Self>) {
        if select {
            let anchor = if self.reversed { self.selected.end } else { self.selected.start };
            (self.selected, self.reversed) = (at.min(anchor)..at.max(anchor), at < anchor);
        } else {
            (self.selected, self.reversed) = (at..at, false);
        }
        self.follows = true;
        cx.notify();
    }

    fn before(&self, at: usize, word: bool) -> usize {
        let text = &self.text[..at];
        if word {
            return text.split_word_bound_indices().rev().find(|(_, w)| !w.trim().is_empty()).map_or(0, |w| w.0);
        }
        text.grapheme_indices(true).next_back().map_or(0, |g| g.0)
    }

    fn after(&self, at: usize, word: bool) -> usize {
        let text = &self.text[at..];
        let mut parts = if word {
            text.split_word_bound_indices().filter(|(_, w)| !w.trim().is_empty()).map(|(i, w)| i + w.len()).collect::<Vec<_>>()
        } else {
            text.graphemes(true).take(1).map(str::len).collect()
        };
        parts.truncate(1);
        at + parts.pop().unwrap_or(text.len())
    }

    fn replace(&mut self, range: Range<usize>, with: &str, window: &mut Window, cx: &mut Context<Self>) {
        let with = if self.lines { with.replace("\r\n", "\n") } else { with.replace(['\r', '\n'], " ") };
        if self.lines && !self.secret && self.marked.is_none() && self.text[range.clone()] != with {
            self.history.get_or_insert_with(Default::default).record(&self.text, self.selected.clone(), self.reversed);
        }
        self.text.replace_range(range.clone(), &with);
        let end = range.start + with.len();
        (self.selected, self.reversed, self.marked, self.follows) = (end..end, false, None, true);
        window.notify_text_input_changed(&self.focus);
        cx.emit(Typed::Changed);
        cx.notify();
    }

    fn copy(&self, cx: &mut Context<Self>) -> bool {
        if self.secret || self.selected.is_empty() {
            return false;
        }
        cx.write_to_clipboard(ClipboardItem::new_string(self.text[self.selected.clone()].to_owned()));
        true
    }

    /// How far from the left a line begins that is read from the right.
    fn aside(&self, line: &WrappedLine) -> Pixels {
        if self.lines && from_right(&line.text) { (self.bounds.size.width - line.width()).max(px(0.)) } else { px(0.) }
    }

    /// Where an offset of the shown text is, from the text's top left.
    fn position(&self, at: usize) -> Point<Pixels> {
        let (mut from, mut top) = (0, px(0.));
        for line in &self.laid {
            if at <= from + line.len() {
                let p = line.position_for_index(at - from, self.line_height).unwrap_or_default();
                return point(p.x + self.aside(line), p.y + top);
            }
            from += line.len() + 1;
            top += line.size(self.line_height).height;
        }
        point(px(0.), px(0.))
    }

    fn offset_at(&self, p: Point<Pixels>) -> usize {
        let p = point(p.x.max(px(0.)), p.y.max(px(0.)));
        let (mut from, mut top) = (0, px(0.));
        for (i, line) in self.laid.iter().enumerate() {
            let height = line.size(self.line_height).height;
            if p.y < top + height || i + 1 == self.laid.len() {
                let y = (p.y - top).min(height - px(1.));
                let (Ok(at) | Err(at)) = line.closest_index_for_position(point((p.x - self.aside(line)).max(px(0.)), y), self.line_height);
                return self.of_shown(from + at);
            }
            from += line.len() + 1;
            top += height;
        }
        0
    }

    fn at(&self, p: Point<Pixels>) -> usize {
        self.offset_at(p - self.bounds.origin + self.over)
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let m = event.keystroke.modifiers;
        let (command, select) = (m.secondary(cx), m.shift);
        let caret = self.caret();
        match event.keystroke.key.as_str() {
            "left" if !select && !self.selected.is_empty() && !command => self.move_to(self.selected.start, false, cx),
            "right" if !select && !self.selected.is_empty() && !command => self.move_to(self.selected.end, false, cx),
            "left" => self.move_to(self.before(caret, command), select, cx),
            "right" => self.move_to(self.after(caret, command), select, cx),
            "up" | "down" if self.lines => {
                let by = if event.keystroke.key == "up" { -self.line_height } else { self.line_height };
                let p = self.position(self.to_shown(caret));
                self.move_to(self.offset_at(point(p.x, p.y + by + self.line_height / 2.)), select, cx);
            }
            "home" | "end" => {
                let start = if self.lines && !command { self.text[..caret].rfind('\n').map_or(0, |i| i + 1) } else { 0 };
                let end = if self.lines && !command { self.text[caret..].find('\n').map_or(self.text.len(), |i| caret + i) } else { self.text.len() };
                self.move_to(if event.keystroke.key == "home" { start } else { end }, select, cx);
            }
            "backspace" | "delete" => {
                let range = if !self.selected.is_empty() {
                    self.selected.clone()
                } else if event.keystroke.key == "backspace" {
                    self.before(caret, command)..caret
                } else {
                    caret..self.after(caret, command)
                };
                self.replace(range, "", window, cx);
            }
            "enter" if self.lines && !command => self.replace(self.selected.clone(), "\n", window, cx),
            "enter" => cx.emit(Typed::Enter),
            "escape" if self.ring.is_some() => return,
            "escape" => cx.emit(Typed::Escape),
            "tab" if let Some(ring) = &self.ring => window.focus(&ring[usize::from(!select)], cx),
            "tab" => cx.emit(Typed::Next(select)),
            key @ ("z" | "y") if (command || m.control) && self.lines && !self.secret => {
                if self.history.as_mut().is_some_and(|h| h.step(key == "y" || select, &mut self.text, &mut self.selected, &mut self.reversed)) {
                    self.marked = None;
                    self.follows = true;
                    window.notify_text_input_changed(&self.focus);
                    cx.emit(Typed::Changed);
                }
            }
            "a" if command => (self.selected, self.reversed) = (0..self.text.len(), false),
            "c" if command => drop(self.copy(cx)),
            "x" if command => {
                if self.copy(cx) {
                    self.replace(self.selected.clone(), "", window, cx);
                }
            }
            "v" if command => {
                if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    self.replace(self.selected.clone(), &text, window, cx);
                }
            }
            // The rest is for the input method, which hands over text; or is a shortcut of no use here.
            _ => return,
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn press(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        // iPad can dismiss the software keyboard without blurring the field.
        #[cfg(target_os = "ios")]
        window.request_text_keyboard(&self.focus);
        window.focus(&self.focus, cx);
        let at = self.at(event.position);
        if event.click_count == 2 {
            (self.selected, self.reversed) = (self.before(self.after(at, true), true)..self.after(at, true), false);
        } else {
            self.move_to(at, event.modifiers.shift, cx);
            self.dragging = true;
            self.drag_at = None;
        }
        cx.notify();
    }

    fn drag(&mut self, event: &MouseMoveEvent, _: &mut Window, cx: &mut Context<Self>) {
        if self.dragging {
            self.drag_at = (self.lines && (event.position.y < self.bounds.top() || event.position.y > self.bounds.bottom())).then_some(event.position);
            let point = self.drag_at.map_or(event.position, |p| point(p.x, p.y.clamp(self.bounds.top() - px(1.), self.bounds.bottom() + px(1.))));
            self.move_to(self.at(point), true, cx);
        }
    }

    fn release(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.dragging = false;
        self.drag_at = None;
    }

    fn of_utf16(&self, at: usize) -> usize {
        let mut units = 0;
        self.text.char_indices().find(|(_, c)| {
            let here = units >= at;
            units += c.len_utf16();
            here
        }).map_or(self.text.len(), |c| c.0)
    }

    fn range_of_utf16(&self, r: &Range<usize>) -> Range<usize> {
        self.of_utf16(r.start)..self.of_utf16(r.end)
    }

    fn to_utf16(&self, r: &Range<usize>) -> Range<usize> {
        let units = |at: usize| self.text[..at].encode_utf16().count();
        units(r.start)..units(r.end)
    }

    fn paint(&mut self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        let style = window.text_style();
        let font_size = style.font_size.to_pixels(window.rem_size());
        let line_height = window.line_height();
        let shown = self.shown();
        let empty = shown.is_empty();
        let color: Hsla = match self.pale {
            _ if !empty => style.color,
            Some(part) => style.color.opacity(part),
            // As Tailwind has it, light or dark.
            None => crate::theme::hsla(0x9ca3af),
        };
        let run = |len: usize, underline: bool| TextRun {
            len,
            font: style.font(),
            color,
            background_color: None,
            underline: underline.then(|| UnderlineStyle { color: Some(color), thickness: px(1.), wavy: false }),
            strikethrough: None,
        };
        let fits = |hint: &&SharedString| {
            let end = hint.find(&self.hints.1).map(|at| at + self.hints.1.len());
            let part: SharedString = end.map_or((*hint).clone(), |end| format!("{}…", &hint[..end]).into());
            let runs = [run(part.len(), false)];
            window.text_system().shape_line(part, font_size, &runs, None).width() <= bounds.size.width
        };
        let hints: Vec<_> = self.hints.0.iter().cloned().map(gpui::in_other_words).collect();
        let hint = || hints.iter().find(fits).or(hints.last()).cloned().unwrap_or_else(|| gpui::in_other_words(self.hint.clone()));
        let text: SharedString = if empty { hint() } else { shown.into() };
        let runs = match self.marked.as_ref().filter(|_| !empty).map(|m| self.to_shown(m.start)..self.to_shown(m.end)) {
            Some(m) => vec![run(m.start, false), run(m.len(), true), run(text.len() - m.end, false)],
            None => vec![run(text.len(), false)],
        };
        let wrap = self.lines.then_some(bounds.size.width);
        let picked = (self.focus.is_focused(window) && !self.selected.is_empty()).then(|| {
            let white: Vec<TextRun> = runs.iter().map(|r| TextRun { color: gpui::white(), ..r.clone() }).collect();
            window.text_system().shape_text(text.clone(), font_size, &white, wrap, None).unwrap_or_default()
        });
        let laid = window.text_system().shape_text(text, font_size, &runs, wrap, None).unwrap_or_default();
        (self.laid, self.bounds, self.line_height) = (laid.into_vec(), bounds, line_height);

        let caret = if empty { Point::default() } else { self.position(self.to_shown(self.caret())) };
        let keep = |over: Pixels, at: Pixels, length: Pixels, room: Pixels| over.min(at).max(at + length - room).max(px(0.));
        self.over.x = if self.lines { px(0.) } else { keep(self.over.x, caret.x, px(2.), bounds.size.width) };
        if self.at_end || !self.lines && crate::words::from_right() {
            // With room for the caret after it.
            let spare = bounds.size.width - self.laid.first().map_or(px(0.), |l| l.width()) - px(2.);
            self.over.x = if spare > px(0.) { -spare } else { self.over.x };
        }
        let high = self.laid.iter().fold(px(0.), |sum, l| sum + l.size(line_height).height);
        self.over.y = match (self.lines, self.follows) {
            (false, _) => px(0.),
            (_, true) => keep(self.over.y, caret.y, line_height, bounds.size.height),
            _ => self.over.y.min(high - bounds.size.height).max(px(0.)),
        };
        if let Some(p) = self.drag_at {
            let down = p.y > bounds.bottom();
            let at = self.at(point(p.x, if down { bounds.bottom() + px(1.) } else { bounds.top() - px(1.) }));
            if at != self.caret() {
                self.move_to(at, true, cx);
                window.request_animation_frame();
            }
        }
        let origin = bounds.origin - self.over;

        let focused = self.focus.is_focused(window);
        let selected = self.to_shown(self.selected.start)..self.to_shown(self.selected.end);
        window.with_content_mask(Some(gpui::ContentMask { bounds, ..Default::default() }), |window| {
            let asides: Vec<_> = self.laid.iter().map(|l| self.aside(l)).collect();
            let mut write = |lines: &[WrappedLine], window: &mut Window| {
                let mut top = origin;
                for (line, aside) in lines.iter().zip(&asides) {
                    let _ = line.paint(top + point(*aside, px(0.)), line_height, TextAlign::Left, None, window, cx);
                    top.y += line.size(line_height).height;
                }
            };
            write(&self.laid, window);
            // Over what is selected, in the browser's own colors.
            if let Some(white) = picked {
                let (from, to) = (self.position(selected.start), self.position(selected.end));
                let mut y = from.y;
                while y <= to.y + px(1.) {
                    let (first, last) = (y <= from.y, y >= to.y - px(1.));
                    let (left, right) = match self.laid.first().is_some_and(|l| from_right(&l.text)) {
                        false => (if first { from.x } else { px(0.) }, if last { to.x } else { bounds.size.width }),
                        true => (if last { to.x } else { px(0.) }, if first { from.x } else { bounds.size.width }),
                    };
                    let (left, right) = (left.min(right), left.max(right));
                    let row = Bounds::new(origin + point(left, y), size((right - left).max(px(2.)), line_height));
                    window.with_content_mask(Some(gpui::ContentMask { bounds: row, ..Default::default() }), |window| {
                        window.paint_quad(fill(row, crate::theme::selected()));
                        write(&white, window);
                    });
                    y += line_height;
                }
            }
            if focused && self.selected.is_empty() {
                let height = font_size * 1.2;
                let at = origin + caret + point(px(0.), (line_height - height) / 2.);
                window.paint_quad(fill(Bounds::new(at, size(px(1.5), height)), style.color));
            }
        });
    }
}

/// Whether a text is read from right to left, by its first letter.
fn from_right(text: &str) -> bool {
    text.chars().find(|c| c.is_alphabetic()).is_some_and(|c| matches!(c, '\u{590}'..='\u{8ff}' | '\u{fb1d}'..='\u{fdff}' | '\u{fe70}'..='\u{fefc}'))
}

impl Render for Field {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = cx.entity();
        // What is typed is seen as ever, from the side where it begins.
        crate::ui::turned(div()
            .id("field")
            .track_focus(&self.focus)
            .size_full()
            .cursor(CursorStyle::IBeam)
            .on_key_down(cx.listener(Self::key))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::press))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::release))
            .on_mouse_move(cx.listener(Self::drag))
            .when(self.lines, |el| {
                el.on_scroll(cx.listener(|this, e: &gpui::ScrollEvent, _, cx| {
                    let by = e.delta.pixel_delta(this.line_height).y;
                    let high = this.laid.iter().fold(px(0.), |sum, line| sum + line.size(this.line_height).height);
                    let to = (this.over.y - by).clamp(px(0.), (high - this.bounds.size.height).max(px(0.)));
                    // A touch pan, including momentum, stays with the scrollable
                    // field where it began, even after reaching either end.
                    if to != this.over.y || e.source == gpui::ScrollSource::Touch && high > this.bounds.size.height {
                        cx.stop_propagation();
                    }
                    if to != this.over.y {
                        (this.over.y, this.follows) = (to, false);
                        cx.notify();
                    }
                }))
            })
            .child(
                canvas(|_, _, _| (), move |bounds, _, window, cx| {
                    let focus = field.read(cx).focus.clone();
                    window.handle_input(&focus, ElementInputHandler::new(bounds, field.clone()), cx);
                    field.update(cx, |field, cx| field.paint(bounds, window, cx));
                    if field.read(cx).lines && field.read(cx).dragging {
                        // Normal move handlers only receive events inside their hitbox.
                        window.on_mouse_event(move |e: &MouseMoveEvent, phase, window, cx| {
                            if phase == gpui::DispatchPhase::Capture && !bounds.contains(&e.position) {
                                field.update(cx, |f, cx| f.drag(e, window, cx));
                            }
                        });
                    }
                })
                .size_full(),
            ))
    }
}

impl EntityInputHandler for Field {
    fn text_for_range(&mut self, range: Range<usize>, actual: &mut Option<Range<usize>>, _: &mut Window, _: &mut Context<Self>) -> Option<String> {
        let range = self.range_of_utf16(&range);
        actual.replace(self.to_utf16(&range));
        Some(self.text[range].to_owned())
    }

    fn selected_text_range(&mut self, _: bool, _: &mut Window, _: &mut Context<Self>) -> Option<UTF16Selection> {
        Some(UTF16Selection { range: self.to_utf16(&self.selected), reversed: self.reversed })
    }

    fn set_selected_text_range(&mut self, range: Range<usize>, window: &mut Window, cx: &mut Context<Self>) {
        (self.selected, self.reversed) = (self.range_of_utf16(&range), false);
        window.notify_text_selection_changed(&self.focus);
        cx.notify();
    }

    fn text_length_utf16(&mut self, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        Some(self.text.encode_utf16().count())
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        self.marked.as_ref().map(|r| self.to_utf16(r))
    }

    fn unmark_text(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.marked = None;
        window.notify_text_input_changed(&self.focus);
        cx.notify();
    }

    fn replace_text_in_range(&mut self, range: Option<Range<usize>>, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        let range = range.map(|r| self.range_of_utf16(&r)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        self.replace(range, text, window, cx);
    }

    fn replace_and_mark_text_in_range(
        &mut self, range: Option<Range<usize>>, text: &str, selected: Option<Range<usize>>, window: &mut Window, cx: &mut Context<Self>,
    ) {
        let range = range.map(|r| self.range_of_utf16(&r)).or(self.marked.clone()).unwrap_or(self.selected.clone());
        let start = range.start;
        self.replace(range, text, window, cx);
        self.marked = (!text.is_empty()).then(|| start..start + text.len());
        if let Some(s) = selected {
            let from = self.text[..start].encode_utf16().count();
            self.selected = self.range_of_utf16(&(from + s.start..from + s.end));
        }
    }

    fn bounds_for_range(&mut self, range: Range<usize>, bounds: Bounds<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<Bounds<Pixels>> {
        let range = self.range_of_utf16(&range);
        let from = bounds.origin - self.over + self.position(self.to_shown(range.start));
        Some(Bounds::new(from, size(px(2.), self.line_height)))
    }

    fn selection_bounds_for_range(&mut self, range: Range<usize>, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Vec<Bounds<Pixels>> {
        self.bounds_for_range(range, bounds, window, cx).into_iter().collect()
    }

    fn character_index_for_point(&mut self, p: Point<Pixels>, _: &mut Window, _: &mut Context<Self>) -> Option<usize> {
        let at = self.at(p);
        Some(self.text[..at].encode_utf16().count())
    }
}
