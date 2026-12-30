//! The panel at the page's other side: the book's notebook, and the words that were looked up. After Readest's
//! app/reader/components/notebook.

use crate::{
    glass::Glassy,
    Readest,
    dialogs::Dialog,
    field::{Field, Typed},
    lookup::{Editing, Over},
    reader::picture,
    settings::{Sub, Tab},
    theme,
    ui::{self, Fades, Raised, icon},
};
use gpui::{AnyElement, Context, CursorStyle, Div, Entity, FontWeight, MouseButton, RenderImage, Role, SharedString, Task, Window, div, img, prelude::*, px};
use readest_core::{
    fonts,
    reader::{Ask, NOTEBOOK},
    sheet,
};
use std::{collections::HashSet, ops::Range, sync::Arc, time::Duration};

/// As Readest keeps no more of it.
const MOST: usize = 256 * 1024;
const QUIET: Duration = Duration::from_millis(750);

#[derive(Default)]
pub struct Notebook {
    pub open: bool,
    field: Option<Entity<Field>>,
    _typed: Option<gpui::Subscription>,
    /// What the book has.
    saved: String,
    /// What is written, until that is what the book has.
    unsaved: Option<String>,
    saves: Option<Task<()>>,
    edited: bool,
    /// As it reads, painted: at what width, and of what text.
    preview: Option<(Vec<Arc<RenderImage>>, f32, String)>,
    previews: bool,
    /// The excerpts that are unfolded.
    unfolded: HashSet<String>,
    /// The last word that was looked up while its page was open.
    pub looked_up: Option<Over>,
}

#[derive(Clone, Copy, PartialEq)]
enum Format {
    Bold,
    Underline,
    Bullet,
}

/// What a button makes of what is selected: the part that changes, by what, and where the caret goes.
fn formatted(text: &str, selected: Range<usize>, kind: Format) -> (Range<usize>, String, usize) {
    let (mut start, mut end) = (selected.start, selected.end);
    if kind == Format::Bullet {
        start = text[..start].rfind('\n').map_or(0, |i| i + 1);
        let from = if end > selected.start && text[..end].ends_with('\n') { end - 1 } else { end };
        end = text[from..].find('\n').map_or(text.len(), |i| from + i);
        // Behind its bullet, if a line has one.
        let bare = |line: &str| {
            let rest = line.trim_start();
            let is_one = rest.starts_with(['-', '+', '*']) && rest[1..].starts_with(char::is_whitespace);
            is_one.then(|| format!("{}{}", &line[..line.len() - rest.len()], &rest[2..]))
        };
        let lines: Vec<&str> = text[start..end].split('\n').collect();
        let some = lines.iter().any(|l| !l.trim().is_empty());
        let listed = some && lines.iter().filter(|l| !l.trim().is_empty()).all(|l| bare(l).is_some());
        let out: Vec<String> = lines.iter().map(|l| match bare(l) {
            _ if some && l.trim().is_empty() => (*l).to_owned(),
            Some(bare) if listed => bare,
            Some(_) => (*l).to_owned(),
            None => format!("- {l}"),
        }).collect();
        let out = out.join("\n");
        let caret = start + out.len();
        return (start..end, out, caret);
    }
    let (open, close) = if kind == Format::Bold { ("**", "**") } else { ("<u>", "</u>") };
    let inside = &text[start..end];
    (start, end) = (start + inside.len() - inside.trim_start().len(), end - if inside.trim().is_empty() { 0 } else { inside.len() - inside.trim_end().len() });
    if start >= end {
        (start, end) = (selected.start, selected.start);
    }
    let inside = &text[start..end];
    if text[..start].ends_with(open) && text[end..].starts_with(close) {
        let caret = start - open.len() + inside.len();
        return (start - open.len()..end + close.len(), inside.to_owned(), caret);
    }
    if inside.is_empty() {
        return (start..end, format!("{open}{close}"), start + open.len());
    }
    let wrapped = |s: &str| s.len() > open.len() + close.len() && s.starts_with(open) && s.ends_with(close) && !s[open.len()..s.len() - close.len()].contains(close);
    // A line's own bullet stays outside.
    let parts: Vec<(&str, &str)> = inside.split('\n').map(|line| {
        let rest = line.trim_start();
        let rest = if rest.starts_with(['-', '+', '*']) && rest[1..].starts_with(' ') { rest[1..].trim_start() } else { rest };
        line.split_at(line.len() - rest.len())
    }).collect();
    let unwrap = parts.iter().all(|p| p.1.trim().is_empty() || wrapped(p.1.trim()));
    let out: Vec<String> = parts.iter().map(|(before, body)| match body.trim() {
        "" => format!("{before}{body}"),
        b if unwrap => format!("{before}{}", &b[open.len()..b.len() - close.len()]),
        b if wrapped(b) => format!("{before}{b}"),
        b => format!("{before}{open}{b}{close}"),
    }).collect();
    let out = out.join("\n");
    let caret = start + out.len();
    (start..end, out, caret)
}

impl Readest {
    /// How much of the window the panel takes from the page.
    pub fn beside_end(&self, window: &Window) -> f32 {
        let open = self.reader.as_ref().is_some_and(|r| r.notebook.open);
        if open && self.settings.is_notebook_pinned && !self.slim { self.notebook_width(window) } else { 0. }
    }

    pub fn notebook_width(&self, window: &Window) -> f32 {
        Self::panel_width(&self.settings.notebook_width, window)
    }

    /// Words that are looked up go to the panel, not in a popup.
    pub fn docks(&self) -> bool {
        self.reader.as_ref().is_some_and(|r| r.notebook.open) && self.settings.notebook_active_tab == "dictionary"
    }

    pub fn toggle_notebook(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        if r.notebook.open { self.close_notebook(cx) } else { self.show_notebook("", cx) }
    }

    /// Opens it, at a tab.
    pub fn show_notebook(&mut self, tab: &'static str, cx: &mut Context<Self>) {
        if !tab.is_empty() && self.settings.notebook_active_tab != tab {
            self.set(|s| s.notebook_active_tab = tab.into());
        }
        if let Some(r) = &mut self.reader {
            r.notebook.open = true;
        }
        self.parallel.takes = true;
        self.read_notebook(cx);
        if self.settings.notebook_active_tab == crate::chat::TAB {
            self.show_chat(cx);
        }
        if self.xray_docks() { self.show_xray(cx) } else { self.leave_xray(cx) }
        cx.notify();
    }

    pub fn close_notebook(&mut self, cx: &mut Context<Self>) {
        self.save_notebook();
        if let Some(r) = &mut self.reader {
            r.notebook.open = false;
        }
        self.leave_xray(cx);
        cx.notify();
    }

    /// What the book has now goes in the field, unless something else is being written there.
    pub fn read_notebook(&mut self, cx: &mut Context<Self>) {
        let Some(r) = self.reader.as_mut().filter(|r| r.notebook.open) else { return };
        let text = r.notes.iter().find(|n| n.kind == NOTEBOOK).map(|n| n.note.clone()).unwrap_or_default();
        let n = &mut r.notebook;
        if let Some(field) = &n.field {
            if n.unsaved.is_none() && text != n.saved {
                field.update(cx, |f, cx| f.set(text.clone(), cx));
                n.saved = text;
            }
            return;
        }
        let field = cx.new(|cx| {
            let mut f = Field::new("Start writing about this book…", cx).lines();
            f.set(text.clone(), cx);
            f
        });
        n._typed = Some(cx.subscribe(&field, |this, field, typed: &Typed, cx| {
            if let Typed::Changed = typed && let Some(r) = &mut this.reader {
                r.notebook.unsaved = Some(field.read(cx).text().to_owned());
                r.notebook.edited = true;
                r.notebook.saves = Some(cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(QUIET).await;
                    let _ = this.update(cx, |this, cx| {
                        this.save_notebook();
                        cx.notify();
                    });
                }));
                cx.notify();
            } else if let Typed::Enter = typed {
                this.save_notebook();
                cx.notify();
            }
        }));
        (n.field, n.saved) = (Some(field), text);
    }

    pub fn save_notebook(&mut self) {
        let Some(r) = &mut self.reader else { return };
        r.notebook.saves = None;
        if let Some(text) = r.notebook.unsaved.take_if(|t| t.len() <= MOST) && text != r.notebook.saved {
            r.notebook.saved = text.clone();
            r.ask(Ask::Notebook(text));
        }
    }

    fn format_note(&mut self, kind: Format, window: &mut Window, cx: &mut Context<Self>) {
        let Some(field) = self.reader.as_ref().and_then(|r| r.notebook.field.clone()) else { return };
        field.update(cx, |f, cx| {
            let (range, text, caret) = formatted(f.text(), f.selected(), kind);
            f.put(range, &text, caret, cx);
            gpui::Focusable::focus_handle(f, cx).focus(window, cx);
        });
    }

    /// The panel, and what is under it unless it is pinned.
    pub fn render_notebook(&self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let r = self.reader.as_ref().filter(|r| r.notebook.open)?;
        let t = self.theme;
        let slim = self.slim;
        let (pinned, tab) = (self.settings.is_notebook_pinned && !slim, self.settings.notebook_active_tab.clone());
        // A sheet of glass is a little in from the edges.
        let wide = if slim { f32::from(Self::room(window).width) - if crate::glass::glass(crate::glass::Kind::Menu, &t).is_some() { 16. } else { 0. } } else { self.notebook_width(window) };
        let (words, names, chat) = (tab == "dictionary", tab == crate::xray::TAB, tab == crate::chat::TAB);
        let (title, picture) = if words { ("Dictionary", "LuBookA") } else if names { ("X-Ray", "LuScanSearch") } else if chat { ("AI", "LuSparkles") } else { ("Notebook", "RiQuillPenLine") };
        let more = if chat { self.chat_buttons(cx) } else { names.then(|| self.xray_menu(window, cx)).flatten() };
        let header = div().relative().h_11().flex_none().px_3().flex().items_center().justify_between()
            .child(div().absolute().inset_0().flex().items_center().justify_center().gap_2().child(icon(picture, ui::big(18.), t.text)).child(div().text_sm().font_weight(FontWeight::MEDIUM).child(title)))
            .when(slim, |el| el.child(self.sheet_back("Close", 44., cx, |this, _, cx| this.close_notebook(cx))))
            .when(!slim, |el| el.child(ui::round(if pinned { "MdPushPin" } else { "MdOutlinePushPin" }, 24., ui::big(15.), if pinned { "Unpin Notebook" } else { "Pin Notebook" }, &t).bg(t.base300.opacity(if pinned { 1. } else { 0.65 })).on_click(cx.listener(move |this, _, _, cx| {
                this.set(|s| s.is_notebook_pinned = !pinned);
                if pinned {
                    this.close_notebook(cx);
                }
                cx.notify();
            }))))
            .children(more)
            .when(words, |el| {
                el.child(ui::button("MdSettings", 18., "Manage Dictionaries", &t).on_click(cx.listener(|this, _, _, cx| {
                    (this.tab, this.sub) = (Tab::Language, Some(Sub::Dictionaries(Editing::No)));
                    this.dialog = Some(Dialog::Settings(Tab::Language));
                    cx.notify();
                })))
            });
        let body = if words { self.render_docked(window, cx) } else if names { self.render_xray(window, cx) } else if chat { self.render_chat(window, cx) } else { self.render_pad(r, wide, cx) };
        let track = ui::Track::default();
        let switch = |name: &'static str, label: &'static str, to: &'static str, cx: &mut Context<Self>| {
            let on = tab == to;
            div().id(label).role(Role::Tab).aria_label(label).aria_selected(on).flex_1().m(px(6.)).h_10().flex().items_center().justify_center().rounded_lg().capsule().cursor_pointer().fades_in(t, 200.).when(!on, |el| el.tooltip(ui::tip(label, &t)))
                .when(on, |el| track.here(el, &t, t.base300.opacity(0.85)).lined(&t)).child(icon(name, 20., t.text))
                .on_click(cx.listener(move |this, _, _, cx| this.show_notebook(to, cx)))
        };
        let tabs = div().flex_none().min_h(px(52.)).flex().border_t_1().border_color(if t.eink { t.text } else { t.base300.opacity(0.5) })
            .children(track.mark("notebook tab", if words { 1usize } else if names { 2 } else if chat { 3 } else { 0 }, &t, t.base300.opacity(0.85), 8.)).child(switch("PiNotePencil", "Notes", "notes", cx)).when(chat || self.settings.ai_settings.enabled, |el| el.child(switch("LuSparkles", "AI", crate::chat::TAB, cx))).child(switch("LuBookA", "Dictionary", "dictionary", cx)).when(names || self.xray_shows(), |el| el.child(switch("LuScanSearch", "X-Ray", crate::xray::TAB, cx)));
        let edge = div().id("Resize Notebook").role(Role::Slider).aria_label("Resize Notebook").occlude().absolute().top_0().h_full().left(px(-8.)).w(px(10.)).cursor(CursorStyle::ResizeLeftRight)
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                this.pull = Some(crate::Pull::Notebook);
                cx.notify();
            }))
            .child(ui::finger());
        let back = if t.eink { t.base100 } else { t.base200 };
        let panel = div().id("notebook").when(!pinned && !slim, |el| el.curved(20.)).occlude().map(|el| if slim { el.w_full() } else { el.w(px(wide)).bg(back) }).flex().flex_col().relative().text_color(t.text).text_sm()
            .map(|el| if slim { el.flex_1().min_h_0() } else { el.flex_none().h_full().when(t.eink, |el| el.border_l_1().border_color(t.text)) })
            .children(self.textured(theme::written(back), cx)).child(header).child(body).child(tabs).when(!slim, |el| el.child(edge));
        Some(if slim {
            self.sheet_shade(1.).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_notebook(cx))).child(self.over_sheet(1., back, panel, cx)).into_any_element()
        } else if pinned {
            ui::moves("notes side", ui::How::From(1., 0.), crate::motion::SIDE, panel)
        } else {
            div().absolute().inset_0()
                .child(ui::darkens(div().absolute().inset_0().occlude(), if t.eink { 0. } else { 0.2 }).on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| this.close_notebook(cx))))
                .child(ui::moves("notes side", ui::How::From(1.1, 0.), crate::motion::SIDE, ui::pane(div().absolute().top_0().bottom_0().right_0(), &t).child(panel)))
                .into_any_element()
        })
    }

    fn render_pad(&self, r: &crate::reader::Reader, wide: f32, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let n = &r.notebook;
        let Some(field) = &n.field else { return div().flex_1() };
        // A finger needs more than a pointer.
        let tall = if self.slim { 44. } else { 32. };
        let small = |label: &'static str| div().id(label).role(Role::Button).aria_label(label).h(px(tall)).px_2().flex().items_center().gap_1().rounded_lg().capsule().text_xs().cursor_pointer().hover(move |s| s.bg(t.base300.opacity(0.7))).fades(t).on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default());
        let mut excerpts: Vec<_> = r.notes.iter().filter(|n| n.kind == "excerpt" && n.text.as_ref().is_some_and(|t| !t.is_empty())).cloned().collect();
        excerpts.sort_by_key(|n| n.created_at);
        let lines: Vec<AnyElement> = excerpts.into_iter().map(|e| {
            let open = n.unfolded.contains(&e.id);
            let (id, gone, text) = (e.id.clone(), e.id.clone(), e.text.unwrap_or_default());
            div().mb_2().rounded_lg().border_1().border_color(if t.eink { t.text } else { t.base300 }).bg(t.base100)
                .child(
                    div().id(SharedString::from(e.id.clone())).role(Role::Button).px_3().py_2().flex().items_center().gap_2().cursor_pointer().font_weight(FontWeight::MEDIUM).child(div().flex_1().min_w_0().truncate().child(text.replace('\n', " ")))
                        .child(ui::turns(SharedString::from(format!("fold {}", e.id)), icon("PiCaretDown", 16., t.text), if open { 0.5 } else { 0. }, &t))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(r) = &mut this.reader && !r.notebook.unfolded.remove(&id) {
                                r.notebook.unfolded.insert(id.clone());
                            }
                            cx.notify();
                        })),
                )
                .child(ui::at_times(SharedString::from(format!("excerpt {}", e.id)), open.then(|| {
                    div().px_3().pb_2().text_xs().line_height(px(18.)).child(text)
                        .when(!e.note.is_empty(), |el| el.child(div().mt_1().text_color(t.faint(0.7)).child(crate::ui::said(e.note.clone()))))
                        .child(div().flex().justify_end().child(small("Delete").child("Delete").on_click(cx.listener(move |this, _, _, _| this.ask(Ask::Remove(vec![gone.clone()]))))))
                })))
                .into_any_element()
        }).collect();
        let previews = n.previews;
        let tool = |name: &'static str, label: &'static str, kind: Format, cx: &mut Context<Self>| {
            ui::button(name, ui::exact(18.), label, &t).size(px(tall)).when(previews, |el| el.opacity(0.4).cursor_default()).on_mouse_down(MouseButton::Left, |_, window, _| window.prevent_default()).on_click(cx.listener(move |this, _, window, cx| {
                if !previews {
                    this.format_note(kind, window, cx);
                }
            }))
        };
        let large = field.read(cx).text().len() > MOST;
        let status = if large { "" } else if n.saves.is_some() { "Saving…" } else if n.edited { "Saved" } else { "" };
        let paper = div().flex_1().min_h_0().rounded_lg().border_1().border_color(if t.eink { t.text } else { t.base300 }).bg(t.base100).p_3().overflow_hidden();
        let paper = match n.preview.as_ref().filter(|_| previews) {
            Some((parts, scale, _)) => {
                let parts: Vec<_> = parts.iter().map(|p| img(p.clone()).w(px(i32::from(p.size(0).width) as f32 / scale)).h(px(i32::from(p.size(0).height) as f32 / scale)).flex_none()).collect();
                paper.child(ui::scrolls(div().size_full(), div().id("note-preview").size_full().children(parts)))
            }
            None => paper.line_height(px(22.4)).child(field.clone()),
        };
        div().flex_1().min_h_0().flex().flex_col().gap_2().px_3().pb_2()
            .when(!lines.is_empty(), |el| el.child(div().flex_none().child(div().mb_1().text_size(px(16.)).child("Excerpts")).child(ui::scrolls(div(), div().id("excerpts").max_h(px(192.)).children(lines)))))
            .child(
                div().flex_none().flex().gap_1().child(tool("MdFormatBold", "Bold", Format::Bold, cx)).child(tool("MdFormatUnderlined", "Underline", Format::Underline, cx)).child(tool("MdFormatListBulleted", "Bulleted List", Format::Bullet, cx)).child(div().flex_1())
                    .child(small(if previews { "Edit" } else { "Preview" }).child(if previews { "Edit" } else { "Preview" }).on_click(cx.listener(move |this, _, window, cx| {
                        let scale = window.scale_factor();
                        let look = (this.theme, this.settings.dictionary_settings.clone());
                        if let Some(n) = this.reader.as_mut().map(|r| &mut r.notebook) {
                            n.previews = !previews;
                            if let Some(field) = n.field.as_ref().filter(|_| !previews) {
                                let text = field.read(cx).text().to_owned();
                                let look = readest_core::dictionary::Look { width: wide - 24. - 26., scale, dark: look.0.dark, text: crate::color::hex(theme::number(look.0.text)), primary: crate::color::hex(theme::number(look.0.primary)), size: 0.875 };
                                let it = look.page(&sheet::markdown(&text), &fonts::of(&readest_core::library::Settings::default()));
                                n.preview = Some((it.parts.into_iter().map(picture).collect(), scale, text));
                            }
                        }
                        cx.notify();
                    }))),
            )
            .child(paper)
            .child(
                div().flex_none().min_h_8().flex().items_center().gap_2().text_xs()
                    .child(small("All notes").child(icon("PiNotePencil", 16., t.text)).child("All notes").on_click(cx.listener(|this, _, window, cx| {
                        if let Some(r) = &mut this.reader {
                            r.side.show(crate::sidebar::Tab::Notes, cx);
                        }
                        this.set(|s| s.is_side_bar_visible = true);
                        if !this.settings.is_notebook_pinned || this.slim {
                            this.close_notebook(cx);
                        }
                        this.focus.focus(window, cx);
                        cx.notify();
                    })))
                    .child(div().flex_1().text_color(t.error()).when(large, |el| el.child("Notebook is too large to save. Copy or remove some text to continue.")))
                    .child(div().text_color(t.faint(0.6)).child(status)),
            )
    }

    fn render_docked(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        match self.reader.as_ref().and_then(|r| r.notebook.looked_up.as_ref()) {
            Some(Over::Words(l)) => div().flex_1().min_h_0().text_size(px(16.)).child(self.render_lookup_docked(l, window, cx)),
            _ => div().flex_1().flex().flex_col().items_center().justify_center().gap_3().px_6().text_center()
                .child(icon("LuBookA", 32., t.faint(0.5))).child(div().text_color(t.faint(0.7)).child("Look up a word to see its definitions here.")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn done(text: &str, selected: Range<usize>, kind: Format) -> String {
        let (range, with, _) = formatted(text, selected, kind);
        format!("{}{with}{}", &text[..range.start], &text[range.end..])
    }

    #[test]
    fn a_format_is_put_on_and_taken_off() {
        assert_eq!(done("a word here", 2..6, Format::Bold), "a **word** here");
        assert_eq!(done("a **word** here", 4..8, Format::Bold), "a word here");
        assert_eq!(done("a **word** here", 2..10, Format::Bold), "a word here");
        assert_eq!(formatted("ab", 1..1, Format::Underline), (1..1, "<u></u>".into(), 4));
        assert_eq!(done("- one\n- two", 0..11, Format::Underline), "- <u>one</u>\n- <u>two</u>");
        assert_eq!(done("one\n\ntwo", 1..7, Format::Bullet), "- one\n\n- two");
        assert_eq!(done("- one\n\n- two", 1..11, Format::Bullet), "one\n\ntwo");
        assert_eq!(done("one\n- two", 0..9, Format::Bullet), "- one\n- two");
        assert_eq!(done("", 0..0, Format::Bullet), "- ");
    }
}
