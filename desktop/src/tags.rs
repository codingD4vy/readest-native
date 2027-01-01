//! Tags of the books that are picked: Readest's TaggingModal. Nothing changes before Confirm, and only on these books.

use crate::{Readest, dialogs::Dialog, field::{Field, Typed}, groups::{act, acts, cell, names}, ui};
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

/// Count a tag at most once per chosen book, even after importing duplicate tags.
fn selected_tags<'a>(books: impl Iterator<Item = &'a Book>) -> std::collections::HashMap<&'a str, On> {
    let mut counts = std::collections::HashMap::new();
    let mut total = 0;
    let mut seen = std::collections::HashSet::new();
    for book in books {
        total += 1;
        seen.clear();
        for tag in tags(book).filter(|t| seen.insert(*t)) {
            *counts.entry(tag).or_insert(0) += 1;
        }
    }
    counts.into_iter().map(|(tag, count)| (tag, if count == total { On::All } else { On::Some })).collect()
}

#[test]
fn tag_counts_are_per_book() {
    let a = Book { tags: Some(["A", " A ", "B", " "].map(str::to_owned).into()), ..Book::default() };
    let b = Book { tags: Some(vec!["B".into()]), ..Book::default() };
    let selected = selected_tags([&a, &b].into_iter());
    assert!(selected.len() == 2 && selected["A"] == On::Some && selected["B"] == On::All);
    assert!(selected_tags(std::iter::empty()).is_empty());
}

impl Readest {
    pub fn tag_books(&mut self, books: Vec<String>, cx: &mut Context<Self>) {
        let library = lock(&self.library);
        let distinct: std::collections::HashSet<_> = library.books().flat_map(tags).collect();
        let mut all: Vec<_> = distinct.into_iter().map(str::to_owned).collect();
        all.sort_by_cached_key(|t| (t.to_lowercase(), t.clone()));
        let picked = selected_tags(books.iter().filter_map(|h| library.book(h)));
        let tags = all.into_iter().map(|tag| {
            let on = picked.get(tag.as_str()).copied().unwrap_or(On::None);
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
        self.shelf.changed(&self.library);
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
        let blue = t.blue();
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
        self.plain_box("Tag Books", None, div().child(can).child(ui::at_times("naming", naming)).children(none), shown, sure, cx)
    }
}
