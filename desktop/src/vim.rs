//! Vim's way to find something in the book (Readest's VimCommandLine): `/` opens a line to type in, Enter searches and selects
//! the first match from this page on, `n` and `N` go on to the others, and the keys of Vim's visual mode pull the end of what
//! is selected, until Escape.

use crate::{
    Readest,
    field::{Field, Typed},
};
use futures::{StreamExt, channel::mpsc};
use gpui::{AnyElement, Context, Entity, Focusable, Subscription, Task, Window, div, prelude::*, px};
use readest_core::{
    cfi,
    reader::{Ask, Spot},
    search::{self, Query},
};
use std::cmp::Ordering;

pub struct Vim {
    /// None once it was searched for.
    field: Option<(Entity<Field>, Subscription)>,
    term: String,
    found: Vec<Spot>,
    at: Option<usize>,
    searching: bool,
    problem: Option<String>,
    /// Ends the search when it is dropped.
    _task: Option<Task<()>>,
}

/// Whether a match is at a place or after it.
fn from_here(spot: &Spot, here: &Here) -> bool {
    match (spot, here) {
        (Spot::Cfi(c), Here::Cfi(at)) => cfi::compare(c, at) != Ordering::Less,
        (Spot::Letters(page, _), Here::Page(at)) => page >= at,
        _ => true,
    }
}

enum Here {
    Cfi(String),
    Page(usize),
}

impl Readest {
    pub fn open_vim(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let field = cx.new(|cx| Field::new("", cx));
        let heard = cx.subscribe_in(&field, window, |this, field, typed: &Typed, window, cx| match typed {
            Typed::Enter => {
                let term = field.read(cx).text().to_owned();
                this.vim_find(term, window, cx);
            }
            Typed::Escape | Typed::Next(_) => _ = this.close_vim(window, cx),
            Typed::Changed => {}
        });
        field.focus_handle(cx).focus(window, cx);
        if let Some(r) = &mut self.reader {
            r.vim = Some(Vim { field: Some((field, heard)), term: String::new(), found: Vec::new(), at: None, searching: false, problem: None, _task: None });
        }
        cx.notify();
    }

    /// Whether there was one.
    pub fn close_vim(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(r) = &mut self.reader else { return false };
        let Some(vim) = r.vim.take() else { return false };
        if vim.field.is_none() {
            r.close_popups();
        }
        self.focus.focus(window, cx);
        cx.notify();
        true
    }

    fn vim_find(&mut self, term: String, window: &mut Window, cx: &mut Context<Self>) {
        let rules = self.rules_of_book();
        self.focus.focus(window, cx);
        let Some(r) = &mut self.reader else { return };
        if term.trim().is_empty() {
            r.vim = None;
            return cx.notify();
        }
        let here = if r.fixed { Here::Page(r.page.as_ref().map_or(0, |p| p.number.saturating_sub(1) as usize)) } else { Here::Cfi(r.place.clone()) };
        let path = r.path.clone();
        let Some(vim) = &mut r.vim else { return };
        (vim.field, vim.term) = (None, term.clone());
        let query = match Query::new(&term, &rules) {
            Ok(query) => query,
            Err(e) => {
                vim.problem = Some(e);
                return cx.notify();
            }
        };
        vim.searching = true;
        vim._task = Some(cx.spawn(async move |this, cx| {
            let (sender, mut told) = mpsc::unbounded();
            let looking = cx.background_spawn(async move {
                // Ends when nothing listens any more.
                search::search(&path, &query, None, search::MOST, true, |chapter, _| chapter.is_none_or(|c| sender.unbounded_send(c).is_ok()))
            });
            while let Some(chapter) = told.next().await {
                let going = this.update(cx, |this, cx| {
                    let Some(vim) = this.reader.as_mut().and_then(|r| r.vim.as_mut()) else { return };
                    vim.found.extend(chapter.found.into_iter().filter_map(|f| f.spot));
                    if vim.at.is_none() && let Some(i) = vim.found.iter().position(|s| from_here(s, &here)) {
                        this.vim_go(i);
                    }
                    cx.notify();
                });
                if going.is_err() {
                    return;
                }
            }
            let result = looking.await;
            let _ = this.update(cx, |this, cx| {
                let Some(vim) = this.reader.as_mut().and_then(|r| r.vim.as_mut()) else { return };
                vim.searching = false;
                vim.problem = match result {
                    Err(_) => Some("Search failed".into()),
                    Ok(_) if vim.found.is_empty() => Some(format!("Pattern not found: {}", vim.term)),
                    Ok(_) => None,
                };
                // Nothing from this page on: the first of all, as Vim does.
                if vim.at.is_none() && !vim.found.is_empty() {
                    this.vim_go(0);
                }
                cx.notify();
            });
        }));
        cx.notify();
    }

    fn vim_go(&mut self, i: usize) {
        let Some(r) = &mut self.reader else { return };
        let Some(spot) = r.vim.as_mut().and_then(|v| {
            v.at = Some(i);
            v.found.get(i).cloned()
        }) else { return };
        r.ask(Ask::Find(spot));
    }

    /// To the next match or the one before. False where nothing was searched for.
    pub fn vim_step(&mut self, on: bool) -> bool {
        let Some(vim) = self.reader.as_ref().and_then(|r| r.vim.as_ref()).filter(|v| v.field.is_none()) else { return false };
        let (all, now) = (vim.found.len() as isize, vim.at.unwrap_or(0) as isize);
        let to = now + if on { 1 } else { -1 };
        // It goes around only once all are known.
        if all > 0 && !(vim.searching && !(0..all).contains(&to)) {
            self.vim_go(to.rem_euclid(all) as usize);
        }
        true
    }

    pub fn vim_pulls(&mut self, pressed: &str) -> bool {
        let Some(r) = self.reader.as_ref().filter(|r| r.vim.as_ref().is_some_and(|v| v.field.is_none()) && r.selection.is_some()) else { return false };
        let Some(key) = pressed.chars().last() else { return false };
        r.ask(Ask::Motion(key));
        true
    }

    /// The line at the page's foot.
    pub fn render_vim(&self) -> Option<AnyElement> {
        let (t, r) = (self.theme, self.reader.as_ref()?);
        let vim = r.vim.as_ref()?;
        let count = match vim.at {
            Some(i) => format!("[{}/{}{}]", i + 1, vim.found.len(), if vim.searching { "+" } else { "" }),
            None => if vim.searching { "…" } else { "" }.to_owned(),
        };
        let line = div().absolute().left_0().right_0().bottom(self.inset_here().bottom * 0.33 + px(if r.bars { 52. } else { 0. })).occlude()
            .h_8().px_3().flex().items_center().gap_1().border_t_1().border_color(if t.eink { t.text } else { t.base300 }).bg(t.base100).text_color(t.text)
            .font_family(crate::ui::MONO).text_sm().child("/");
        let line = match &vim.field {
            Some((field, _)) => line.child(div().flex_1().min_w_0().h_5().child(field.clone())),
            None => line.child(div().flex_1().min_w_0().truncate().child(crate::ui::said(vim.term.clone()))),
        };
        Some(match &vim.problem {
            Some(problem) => line.child(div().truncate().text_color(t.error()).child(problem.clone())),
            None => line.child(count),
        }.into_any_element())
    }
}
