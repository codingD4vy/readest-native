//! The panel's tab to talk with an AI about the book (Readest's AIAssistant.tsx, Thread.tsx and ChatHistoryView.tsx).

use crate::{
    glass::Glassy,
    Readest,
    field::{Field, Typed},
    integrations::apart,
    ui::{self, Fades, icon},
};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, Role, ScrollHandle, SharedString, Window, div, prelude::*, px};
use readest_core::{
    chat::{self, About, Chat, Source},
    library::lock,
    services::CLOUD,
    xray::Ai,
};
use std::sync::Arc;

pub const TAB: &str = "ai";

#[derive(Default)]
pub struct Chats {
    all: Vec<Chat>,
    /// The one that is open: none yet for a new one.
    now: Option<String>,
    /// They are listed.
    lists: bool,
    field: Option<(Entity<Field>, gpui::Subscription)>,
    /// It is thinking, about what was asked last.
    waits: Option<String>,
    wrong: Option<String>,
    sources: Vec<Source>,
    shows_sources: bool,
    scroll: ScrollHandle,
}

impl Readest {
    /// It asks a service of the reader's own: Readest's is for words and X-Ray.
    pub fn chat_ai(&self) -> Option<Ai> {
        let own: Vec<_> = self.ais().into_iter().filter(|a| a.0 != CLOUD).map(|a| a.0).collect();
        let id = self.xray_ai().filter(|a| *a != CLOUD).or_else(|| own.first().cloned())?;
        let service = self.settings.ais().find(|s| *s.id == *id)?.clone();
        Some(Ai { name: service.name.clone(), ask: Arc::new(move |system, user, most| service.chat(system, user, most)) })
    }

    pub fn show_chat(&mut self, cx: &mut Context<Self>) {
        let Some(hash) = self.reader.as_ref().filter(|r| r.chats.field.is_none()).map(|r| r.book.hash.clone()) else { return };
        let all = chat::open(&lock(&self.library).book_dir(&hash));
        let field = cx.new(|cx| Field::new("Ask about this book...", cx));
        let typed = cx.subscribe(&field, |this, _, typed: &Typed, cx| if let Typed::Enter = typed { this.ask_chat(cx) });
        if let Some(r) = &mut self.reader {
            r.chats.now = all.first().map(|c| c.id.clone());
            (r.chats.all, r.chats.field) = (all, Some((field, typed)));
            r.chats.scroll.scroll_to_bottom();
        }
    }

    fn ask_chat(&mut self, cx: &mut Context<Self>) {
        let (ai, ways) = (self.chat_ai(), self.settings.ai_settings.clone());
        let Some(r) = self.reader.as_mut().filter(|r| r.chats.waits.is_none()) else { return };
        let Some(field) = r.chats.field.as_ref().map(|f| f.0.clone()) else { return };
        let question = field.read(cx).text().trim().to_owned();
        let Some(ai) = ai.filter(|_| !question.is_empty()) else { return };
        field.update(cx, |f, cx| f.set(String::new(), cx));
        let before = r.chats.all.iter().find(|c| Some(&c.id) == r.chats.now.as_ref()).map(|c| c.messages.clone()).unwrap_or_default();
        (r.chats.waits, r.chats.wrong, r.chats.lists) = (Some(question.clone()), None, false);
        r.chats.sources.clear();
        r.chats.scroll.scroll_to_bottom();
        let (path, hash, place) = (r.path.clone(), r.book.hash.clone(), Some(r.place.clone()).filter(|p| ways.spoiler_protection && !p.is_empty()));
        let (title, author, page) = (r.book.title.clone(), r.book.author.clone(), r.page.as_ref().map_or(1, |p| p.number));
        let asked = question.clone();
        let work = apart(move || {
            let sources = chat::find(&path, &asked, place.as_deref(), ways.max_context_chunks)?;
            chat::ask(&ai, &About { title: &title, author: &author, page }, &before, &asked, &sources).map(|a| (a, sources))
        });
        cx.spawn(async move |this, cx| {
            let answer = work.await.unwrap_or_else(|_| Err("Failed".into()));
            let _ = this.update(cx, |this, cx| {
                let dir = lock(&this.library).book_dir(&hash);
                let Some(r) = this.reader.as_mut().filter(|r| r.book.hash == hash) else { return };
                let c = &mut r.chats;
                c.waits = None;
                match answer {
                    Ok((answer, sources)) => {
                        if !c.all.iter().any(|a| Some(&a.id) == c.now.as_ref()) {
                            c.all.insert(0, Chat::default());
                            c.now = Some(String::new());
                        }
                        if let Some(one) = c.all.iter_mut().find(|a| Some(&a.id) == c.now.as_ref()) {
                            one.say("user", question);
                            one.say("assistant", answer);
                            c.now = Some(one.id.clone());
                        }
                        (c.sources, c.shows_sources) = (sources, false);
                        c.scroll.scroll_to_bottom();
                        if let Err(e) = chat::save(&dir, &c.all) {
                            this.say(e, true, cx);
                        }
                    }
                    Err(e) => {
                        c.wrong = Some(e);
                        // What was asked can be asked again.
                        if let Some((field, _)) = &c.field {
                            field.update(cx, |f, cx| f.set(question, cx));
                        }
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn new_chat(&mut self, cx: &mut Context<Self>) {
        if let Some(c) = self.reader.as_mut().map(|r| &mut r.chats).filter(|c| c.waits.is_none()) {
            (c.now, c.lists, c.wrong) = (None, false, None);
            c.sources.clear();
        }
        cx.notify();
    }

    fn delete_chat(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(hash) = self.reader.as_ref().map(|r| r.book.hash.clone()) else { return };
        let dir = lock(&self.library).book_dir(&hash);
        if let Some(c) = self.reader.as_mut().map(|r| &mut r.chats) {
            c.all.retain(|a| a.id != id);
            if c.now.as_deref() == Some(id) {
                c.now = None;
                c.sources.clear();
            }
            let _ = chat::save(&dir, &c.all);
        }
        cx.notify();
    }

    /// The chats, and a new one, in the panel's header.
    pub fn chat_buttons(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (t, c) = (self.theme, &self.reader.as_ref()?.chats);
        let lists = c.lists;
        Some(div().flex().gap_1()
            .child(ui::button("MdFormatListBulleted", 18., "Chats", &t).when(lists, |el| el.bg(t.base300.opacity(0.7))).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(r) = &mut this.reader {
                    r.chats.lists = !lists;
                }
                cx.notify();
            })))
            .child(ui::button("MdAdd", 20., "New Chat", &t).on_click(cx.listener(|this, _, _, cx| this.new_chat(cx)))))
    }

    pub fn render_chat(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let around = div().flex_1().min_h_0().flex().flex_col();
        let Some(c) = self.reader.as_ref().map(|r| &r.chats) else { return around };
        let empty = |title: &'static str, about: &'static str| div().size_full().flex().flex_col().items_center().justify_center().gap_2().px_6().text_center()
            .child(icon("LuSparkles", 28., t.faint(0.5))).child(div().font_weight(FontWeight::MEDIUM).child(title)).child(div().text_xs().text_color(t.faint(0.7)).child(about));
        if self.chat_ai().is_none() {
            return around.child(empty("AI Assistant", "Add an OpenAI-compatible service in AI Services to use it."));
        }
        if c.lists {
            let rows: Vec<AnyElement> = c.all.iter().map(|chat| {
                let (id, gone) = (chat.id.clone(), chat.id.clone());
                let on = c.now.as_ref() == Some(&chat.id);
                div().id(SharedString::from(chat.id.clone())).role(Role::Button).px_3().py_2().flex().items_center().gap_2().rounded_lg().capsule().cursor_pointer().fades(t).map(|el| if on { el.bg(t.base300.opacity(0.85)) } else { el.hover(move |s| s.bg(t.base300.opacity(0.5))) })
                    .child(div().flex_1().min_w_0().child(div().truncate().child(ui::said(chat.title.clone()))).child(div().text_xs().text_color(t.faint(0.6)).child(crate::dialogs::when(chat.updated_at))))
                    .child(ui::button("LuTrash2", 15., "Delete", &t).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.delete_chat(&gone, cx);
                    })))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(c) = this.reader.as_mut().map(|r| &mut r.chats) {
                            (c.now, c.lists) = (Some(id.clone()), false);
                            c.sources.clear();
                            c.scroll.scroll_to_bottom();
                        }
                        cx.notify();
                    })).into_any_element()
            }).collect();
            return around.child(if rows.is_empty() { empty("No conversations yet", "Start a new chat to ask questions about this book").into_any_element() } else { ui::scrolls(div().size_full(), div().id("chats").size_full().px_3().py_2().flex().flex_col().gap_1().children(rows)).into_any_element() });
        }
        let messages = c.all.iter().find(|a| Some(&a.id) == c.now.as_ref()).map(|a| &a.messages[..]).unwrap_or_default();
        let bubble = |own: bool, text: String| {
            let said = div().max_w(gpui::relative(if own { 0.85 } else { 1. })).px_3().py_2().rounded_lg().line_height(px(ui::em(21.))).child(ui::said(text));
            div().flex().map(|el| if own { el.justify_end().child(said.bg(t.base300)) } else { el.child(said) })
        };
        let talk: Vec<Div> = messages.iter().map(|m| bubble(m.role == "user", m.content.clone())).chain(c.waits.iter().map(|w| bubble(true, w.clone()))).collect();
        let sources = (!c.sources.is_empty() && c.waits.is_none()).then(|| {
            let open = c.shows_sources;
            div().px_3().text_xs().child(
                div().id("Sources").role(Role::Button).aria_label("Sources").h_8().flex().items_center().gap_1().cursor_pointer().text_color(t.faint(0.7)).child("Sources").child(format!("· {}", c.sources.len())).child(ui::turns("chat sources", icon("FiChevronDown", 14., t.text), if open { 0.5 } else { 0. }, &t))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(r) = &mut this.reader {
                            r.chats.shows_sources = !open;
                        }
                        cx.notify();
                    })),
            ).child(ui::at_times("source list", open.then(|| div().flex().flex_col().gap_1().children(c.sources.iter().enumerate().map(|(i, s)| {
                let to = s.cfi.clone();
                div().id(("source", i)).role(Role::Button).aria_label("Jump to quote").px_2().py_1().rounded_md().cursor_pointer().hover(move |st| st.bg(t.base300.opacity(0.6)))
                    .child(div().font_weight(FontWeight::MEDIUM).truncate().child(ui::said(s.chapter.clone()))).child(div().text_color(t.faint(0.7)).truncate().child(ui::said(s.text.replace('\n', " "))))
                    .on_click(cx.listener(move |this, _, _, cx| this.go_to_quote(to.clone(), cx)))
            })))))
        });
        let body = if talk.is_empty() { empty("Ask about this book", "It knows the book up to your page, unless you turn spoiler protection off in AI Services.").into_any_element() } else {
            ui::scrolls(div().size_full(), div().id("chat").track_scroll(&c.scroll).size_full().px_1().py_2().flex().flex_col().gap_2().children(talk)
                .when(c.waits.is_some(), |el| el.child(div().px_3().child(ui::turning("RiLoader2Line", 18., t.text, window, &t)))).children(sources)).into_any_element()
        };
        let waits = c.waits.is_some();
        around.child(div().flex_1().min_h_0().child(body))
            .children(c.wrong.clone().map(|w| div().flex_none().px_3().text_sm().text_color(t.error()).child(SharedString::from(w))))
            .children(c.field.as_ref().map(|(field, _)| div().flex_none().px_3().py_2().flex().items_center().gap_2().child(div().flex_1().min_w_0().child(ui::input(field, &t)))
                .child(ui::button("MdArrowUpward", 20., "Send", &t).bg(t.base300).when(waits, |el| el.opacity(0.4)).on_click(cx.listener(|this, _, _, cx| this.ask_chat(cx))))))
    }
}
