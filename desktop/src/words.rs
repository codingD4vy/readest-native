//! The app in the reader's language. Texts are in English all over the code, and GPUI asks here what they are as it draws them.

use gpui::{App, SharedString};
use readest_core::languages::{Words, nearest, words};
use std::{cell::{Cell, RefCell}, collections::HashMap};

thread_local! {
    /// What was chosen: empty for the system's.
    static CHOSEN: RefCell<Option<String>> = const { RefCell::new(None) };
    static WORDS: Cell<Option<&'static Words>> = const { Cell::new(None) };
    static FROM_RIGHT: Cell<bool> = const { Cell::new(false) };
    /// What was asked for already, also what there is nothing for.
    static SAID: RefCell<HashMap<String, Option<SharedString>>> = RefCell::default();
}

/// Before a window is drawn: from now on all is said in this language.
pub fn speak(chosen: &str, cx: &mut App) {
    if CHOSEN.with_borrow(|c| c.as_deref() == Some(chosen)) {
        return;
    }
    let first = CHOSEN.replace(Some(chosen.to_owned())).is_none();
    let nearest = nearest(&own());
    FROM_RIGHT.set(["ar", "fa", "he"].contains(&nearest));
    WORDS.set(words(nearest));
    SAID.take();
    gpui::set_other_words(WORDS.get().map(|_| say as fn(&str) -> _));
    if !first {
        cx.refresh_windows();
    }
}

/// Whether the app is read from right to left: then the window is seen from the other side, see [`crate::ui::turned`].
pub fn from_right() -> bool {
    FROM_RIGHT.get()
}

/// The icons that are seen from the other side with it, as arrows are.
pub fn turns(icon: &str) -> bool {
    let name = icon.rsplit('/').next().unwrap_or(icon);
    ["Chevron", "ArrowBack", "ArrowLeft", "ArrowRight", "ArrowGo", "chevron", "arrow_back", "arrow_forward", "arrow_left", "arrow_right", "arrow-back", "arrow-forward"].iter().any(|w| name.contains(w))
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
        let mut new = words.say(text).map(SharedString::from);
        // One that begins with a name in other letters is still read from the right.
        if let Some(text) = new.as_mut().filter(|t| from_right() && t.chars().find(|c| c.is_alphabetic()).is_some_and(|c| c < '\u{590}')) {
            *text = format!("\u{200f}{text}").into();
        }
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

/// The same as `pt-BR`.
pub fn own_tag() -> String {
    own().split(['.', '@']).next().map(|l| l.replace('_', "-")).filter(|l| l.len() >= 2 && l != "POSIX").unwrap_or_else(|| "en".into())
}

/// The same as `en`.
pub fn own_lang() -> String {
    own().split(['_', '.', '-']).next().map(str::to_lowercase).filter(|l| l.len() == 2).unwrap_or_else(|| "en".into())
}
