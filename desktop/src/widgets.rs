//! What the widgets on a phone's home screen show, told to `Widgets.java`: after Readest's bookshelfWidget.ts and readingWidget.ts.

use crate::{Readest, words};
use readest_core::{bookshelves, library::{Book, lock}, shelf::{self, Item}};
use serde_json::{Map, Value, json};
use std::sync::Arc;

/// Five rows of five.
const MOST: usize = 25;

impl Readest {
    /// Tells them, which is kept there for when the app isn't.
    pub fn tell_widgets(&self) {
        let books: Vec<Arc<Book>> = lock(&self.library).rows().iter().filter(|b| b.deleted_at.is_none()).cloned().collect();
        let cover = |b: &Book| self.shelf.covers.get(&b.hash).map(|p| p.display().to_string()).unwrap_or_default();
        let percent = |b: &Book| b.progress.filter(|p| p.1 > 0.).map_or(0, |(at, of)| (at / of * 100.).round().clamp(0., 100.) as u32);
        let about = |b: &Book| json!({ "hash": b.hash, "title": b.title, "author": b.author, "percent": percent(b), "reads": bookshelves::status(b).0 == "reading", "cover": cover(b) });
        let shelves: Vec<Value> = shelf::each(&books, &self.settings, &self.shelf.pace).into_iter().map(|s| {
            let name = if s.shelf.is_built_in() { words::said(s.shelf.title()) } else { s.shelf.title().to_owned() };
            let items: Vec<Value> = s.items.iter().take(MOST).map(|i| match i {
                Item::Book(b) => json!({ "books": [about(b)] }),
                Item::Group { label, books, .. } => json!({ "name": label, "books": books.iter().take(4).map(|b| about(b)).collect::<Vec<_>>() }),
            }).collect();
            json!({ "id": s.shelf.id, "name": name, "items": items })
        }).collect();
        // The one read last.
        let now = shelf::each(&books, &readest_core::library::Settings::default(), &self.shelf.pace).into_iter().find(|s| s.shelf.id == "recent").and_then(|s| s.items.first()?.books().first().cloned()).map(|b| {
            let mut now = about(&b);
            let (at, of) = b.progress.unwrap_or_default();
            let time = shelf::time_left(&b, self.shelf.pace.get(&b.hash).copied()).map(|m| words::said(&shelf::left(m)));
            now["read"] = words::said(&format!("{}% Read", percent(&b))).into();
            now["time"] = time.unwrap_or_default().into();
            now["left"] = if of > at { words::said(&format!("{} pages left", of - at)) } else { String::new() }.into();
            now["page"] = if of > 0. { format!("{at} / {of}") } else { String::new() }.into();
            now
        });
        let labels: Map<String, Value> = ["Bookshelf", "Currently Reading", "Show Header", "Header Size", "Rows", "Columns", "Book Title", "Font Size", "Reading Progress", "Remaining Time", "Remaining Pages", "Page Number", "Text to Speech", "Cancel", "Save"]
            .into_iter().map(|l| (l.to_owned(), words::label(l).into())).collect();
        let told = json!({
            "labels": labels, "shelves": shelves, "now": now, "eink": self.theme.eink, "reading": words::label("Currently Reading"),
            "empty": words::label("Your books will appear here"), "nothing": words::label("Nothing being read right now"),
        });
        crate::device::ask("widgets", &told.to_string());
    }
}
