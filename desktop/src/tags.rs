//! Tags of the books that are picked: Readest's TaggingModal. Nothing changes before Confirm, and only on these books.

use crate::{Readest, dialogs::Dialog, field::{Field, Typed}, theme, groups::{act, acts, cell, cells, names}, ui};
use gpui::{AnyElement, Context, Entity, Focusable, Subscription, Window, div, prelude::*, px};
use readest_core::{library::{Book, lock, now}, sync::Do};

/// Whether all of the books have a tag, or some.
#[derive(Clone, Copy, PartialEq)]
enum On {
    All,
    Some,
    None,
}

pub struct Tagging {
    books: Vec<String>,
    /// Each with how it was, and how it is to be.
    tags: Vec<(String, On, On)>,
    name: Entity<Field>,
    naming: bool,
    _typed: Subscription,
}

fn tags(book: &Book) -> impl Iterator<Item = &str> {
    book.tags.iter().flatten().map(|t| t.trim()).filter(|t| !t.is_empty())
}

impl Readest {
    pub fn tag_books(&mut self, books: Vec<String>, cx: &mut Context<Self>) {
        let library = lock(&self.library);
        let mut all: Vec<String> = library.books().flat_map(tags).map(str::to_owned).collect();
        all.sort_by_key(|t| (t.to_lowercase(), t.clone()));
        all.dedup();
        let picked: Vec<&Book> = books.iter().filter_map(|h| library.book(h)).collect();
        let tags = all.into_iter().map(|tag| {
            let on = match picked.iter().filter(|b| tags(b).any(|t| t == tag)).count() {
                0 => On::None,
                n if n == picked.len() => On::All,
                _ => On::Some,
            };
            (tag, on, on)
        }).collect();
        drop(library);
        let name = cx.new(|cx| Field::new("Tag name", cx));
        let _typed = cx.subscribe(&name, |this, _, typed: &Typed, cx| match typed {
            Typed::Enter => this.new_tag(cx),
            Typed::Escape => {
                if let Some(Dialog::Tags(t)) = &mut this.dialog {
                    t.naming = false;
                }
                cx.notify();
            }
            _ => cx.notify(),
        });
        self.dialog = Some(Dialog::Tags(Box::new(Tagging { books, tags, name, naming: false, _typed })));
    }

    fn new_tag(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Tags(t)) = &mut self.dialog else { return };
        let tag = t.name.read(cx).text().trim().to_owned();
        if tag.is_empty() {
            return;
        }
        match t.tags.iter_mut().find(|x| x.0 == tag) {
            Some(x) => x.2 = On::All,
            None => t.tags.insert(0, (tag, On::None, On::All)),
        }
        t.naming = false;
        cx.notify();
    }

    fn put_tags(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Tags(t)) = &self.dialog else { return };
        let to = |on: On| t.tags.iter().filter(move |x| x.1 != x.2 && x.2 == on).map(|x| x.0.clone()).collect::<Vec<_>>();
        let (add, remove) = (to(On::All), to(On::None));
        let mut library = lock(&self.library);
        for hash in &t.books {
            library.update(hash, |b| {
                let before = b.tags.clone().unwrap_or_default();
                let mut after: Vec<String> = before.iter().filter(|t| !remove.iter().any(|r| r == t.trim())).cloned().collect();
                for tag in &add {
                    if !after.iter().any(|a| a.trim() == tag) {
                        after.push(tag.clone());
                    }
                }
                if after != before {
                    // As with an edit of the metadata, the book isn't one read just now.
                    (b.tags, b.metadata_updated_at) = (Some(after), Some(now().max(b.metadata_updated_at.unwrap_or(0) + 1)));
                }
            });
        }
        drop(library);
        self.sync.ask(Do::Changed);
        self.shelf.changed(&self.library, cx);
        if let Some(d) = &self.details {
            let hash = d.book.hash.clone();
            self.details_again(&hash);
        }
        self.pick_mode(false);
        self.close_dialog(window, cx);
        cx.notify();
    }

    pub fn render_tags(&self, g: &Tagging, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let blue = theme::hsla(0x3b82f6);
        let (some, changed) = (g.tags.iter().any(|x| x.2 != On::None), g.tags.iter().any(|x| x.1 != x.2));
        let can = acts([
            act("MdLabelOff", "Remove All Tags", some).when(some, |el| el.on_click(cx.listener(|this, _, _, cx| {
                if let Some(Dialog::Tags(t)) = &mut this.dialog {
                    t.tags.iter_mut().for_each(|x| x.2 = On::None);
                }
                cx.notify();
            }))),
            act("MdNewLabel", "Create New Tag", true).on_click(cx.listener(|this, _, window, cx| {
                if let Some(Dialog::Tags(t)) = &mut this.dialog {
                    t.naming = true;
                    t.name.update(cx, |f, cx| f.set("", cx));
                    t.name.focus_handle(cx).focus(window, cx);
                }
                cx.notify();
            })),
        ]);
        let naming = g.naming.then(|| {
            let named = !g.name.read(cx).text().trim().is_empty();
            names(&g.name, ui::link("Save", blue).when(!named, |el| el.opacity(0.2)).on_click(cx.listener(|this, _, _, cx| this.new_tag(cx))))
        });
        let shown: Vec<AnyElement> = g.tags.iter().enumerate().map(|(i, (tag, _, on))| {
            let mark = match on { On::All => Some("MdCheck"), On::Some => Some("MdRemove"), On::None => None };
            cell(tag.clone(), "MdLabelOutline", tag.clone(), mark, &t).role(gpui::Role::CheckBox).aria_label(tag.clone()).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(Dialog::Tags(t)) = &mut this.dialog {
                    t.tags[i].2 = if t.tags[i].2 == On::All { On::None } else { On::All };
                }
                cx.notify();
            })).into_any_element()
        }).collect();
        let sure = div().id("Confirm").role(gpui::Role::Button).aria_label("Confirm").text_color(blue).child("Confirm")
            .map(|el| if changed { el.cursor_pointer().on_click(cx.listener(|this, _, window, cx| this.put_tags(window, cx))) } else { el.opacity(0.5) });
        let none = (g.tags.is_empty() && !g.naming).then(|| div().mt_4().text_center().text_size(px(14.)).line_height(px(20.)).text_color(t.quiet).child("No tags yet"));
        self.plain_box("Tag Books", div().child(can).children(naming).children(none).child(cells(shown)), sure, cx)
    }
}
