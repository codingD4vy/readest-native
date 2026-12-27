//! The app in the reader's language. Texts are in English all over the code, and GPUI asks here what they are as it draws them.

use gpui::{App, SharedString};
use readest_core::languages::{Words, nearest, words};
use std::{cell::{Cell, RefCell}, collections::HashMap};

thread_local! {
    /// What was chosen: empty for the system's.
    static CHOSEN: RefCell<Option<String>> = const { RefCell::new(None) };
    static WORDS: Cell<Option<&'static Words>> = const { Cell::new(None) };
    /// What was asked for already, also what there is nothing for.
    static SAID: RefCell<HashMap<String, Option<SharedString>>> = RefCell::default();
}

/// Before a window is drawn: from now on all is said in this language.
pub fn speak(chosen: &str, cx: &mut App) {
    if CHOSEN.with_borrow(|c| c.as_deref() == Some(chosen)) {
        return;
    }
    let first = CHOSEN.replace(Some(chosen.to_owned())).is_none();
    WORDS.set(words(nearest(&own())));
    SAID.take();
    gpui::set_other_words(WORDS.get().map(|_| say as fn(&str) -> _));
    if !first {
        cx.refresh_windows();
    }
}

fn say(text: &str) -> Option<SharedString> {
    let words = WORDS.get()?;
    SAID.with_borrow_mut(|said| {
        if let Some(said) = said.get(text) {
            return said.clone();
        }
        // Numbers and names come and go.
        if said.len() > 5000 {
            said.clear();
        }
        let new = words.say(text).map(SharedString::from);
        said.insert(text.to_owned(), new.clone());
        new
    })
}

/// A text for what GPUI doesn't draw.
pub fn said(text: &str) -> String {
    say(text).map_or_else(|| text.to_owned(), |said| said.to_string())
}

/// A label as it is drawn.
pub fn label(text: &'static str) -> &'static str {
    WORDS.get().and_then(|w| w.plain(text)).unwrap_or(text)
}

/// The same for one that may be the reader's own.
pub fn label_of(text: SharedString) -> SharedString {
    WORDS.get().and_then(|w| w.plain(&text)).map_or(text, SharedString::from)
}

/// The reader's language: the one chosen, or their system's.
fn own() -> String {
    CHOSEN.with_borrow(Clone::clone).filter(|c| !c.is_empty()).unwrap_or_else(|| ["LC_ALL", "LANG"].iter().find_map(|v| std::env::var(v).ok().filter(|v| v.len() > 1)).unwrap_or_default())
}

/// The same as `en`.
pub fn own_lang() -> String {
    own().split(['_', '.', '-']).next().map(str::to_lowercase).filter(|l| l.len() == 2).unwrap_or_else(|| "en".into())
}
