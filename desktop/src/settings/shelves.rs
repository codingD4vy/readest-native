//! Settings, Integrations: Audiobookshelf (Readest's ABSForm.tsx and useABSSync.ts), and its books that are kept on the device.

use super::{Sub, integrations::typed};
use crate::{Readest, Said, Transfer, integrations::apart, ui::{self, card, icon}};
use futures::{StreamExt, channel::mpsc};
use gpui::{AnyElement, Context, Div, FontWeight, Role, Window, div, prelude::*, px};
use readest_core::{abs, homes::{Home, books}, library::{Book, Settings, lock}};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

static BUSY: AtomicBool = AtomicBool::new(false);

impl Readest {
    /// Has the shelf show what is on the servers now.
    pub fn sync_shelves(&mut self, cx: &mut Context<Self>) {
        let servers: Vec<abs::Server> = lock(&self.library).settings().abs_servers.iter().filter(|s| !s.disabled).cloned().collect();
        let orbit = books::syncs(&self.settings.bookorbit);
        if servers.is_empty() && !orbit || BUSY.swap(true, Relaxed) {
            return;
        }
        let library = self.library.clone();
        let done = apart(move || {
            for server in servers {
                if let Err(e) = abs::sync(&library, &server) {
                    eprintln!("{}: {e}", server.name);
                }
            }
            if orbit && let Err(e) = books::sync(&library) {
                eprintln!("BookOrbit: {e}");
            }
        });
        cx.spawn(async move |this, cx| {
            let _ = done.await;
            BUSY.store(false, Relaxed);
            let _ = this.update(cx, |this, cx| {
                this.reset();
                this.shelf.covers.look_again();
                this.shelf.changed(&this.library);
                cx.notify();
            });
        }).detach();
    }

    /// Gets a book of a server here, to be read or heard without it.
    pub fn keep_streamed(&mut self, book: Book, window: &mut Window, cx: &mut Context<Self>) {
        if self.transfers.iter().any(|t| t.hash == book.hash && t.done < 1. && t.failed.is_none()) {
            return;
        }
        self.transfers.retain(|t| t.hash != book.hash);
        self.transfers.push(Transfer { hash: book.hash.clone(), title: book.title.clone(), up: false, done: 0., failed: None });
        let (tell, mut comes) = mpsc::unbounded();
        let (library, hash) = (self.library.clone(), book.hash.clone());
        let done = apart(move || {
            let mut said = 0.;
            let get = if books::is_theirs(&book) { books::download } else { abs::download };
            get(&library, &book, &mut |part| {
                if part - said >= 0.01 {
                    said = part;
                    let _ = tell.unbounded_send(part);
                }
                true
            })
        });
        cx.spawn_in(window, async move |this, cx| {
            while let Some(part) = comes.next().await {
                let _ = this.update(cx, |this, cx| {
                    this.transfers.iter_mut().filter(|t| t.hash == hash).for_each(|t| t.done = part.min(0.99));
                    cx.notify();
                });
            }
            let done = done.await.unwrap_or_else(|_| Err("stopped".into()));
            let _ = this.update_in(cx, |this, window, cx| {
                let opens = this.wanted.take_if(|w| *w == hash).is_some();
                let Some(t) = this.transfers.iter_mut().find(|t| t.hash == hash) else { return };
                let title = t.title.clone();
                match done {
                    Ok(()) => {
                        t.done = 1.;
                        this.shelf.changed(&this.library);
                        if opens && this.reader.is_none() { this.open_book(&hash, window, cx) } else { this.say(format!("Book downloaded: {title}"), Said::Done, cx) }
                    }
                    Err(e) => {
                        t.failed = Some(e.clone());
                        this.say(format!("{title}: {e}"), true, cx);
                    }
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn ask_libraries(&mut self, i: usize, cx: &mut Context<Self>) {
        self.abs_libraries = None;
        let Some(server) = self.settings.abs_servers.get(i).cloned() else { return };
        let (library, id) = (self.library.clone(), server.id.clone());
        let all = apart(move || abs::Client::new(server, Some(library)).libraries());
        cx.spawn(async move |this, cx| {
            let all = all.await.unwrap_or_else(|_| Err("stopped".into())).map_err(|e| eprintln!("{e}"));
            let _ = this.update(cx, |this, cx| {
                if matches!(this.sub, Some(Sub::Shelves(Some(i))) if this.settings.abs_servers.get(i).is_some_and(|s| s.id == id)) {
                    this.abs_libraries = Some(all);
                    cx.notify();
                }
            });
        }).detach();
    }

    /// The same of BookOrbit.
    pub fn ask_orbit(&mut self, cx: &mut Context<Self>) {
        self.abs_libraries = None;
        let account = self.settings.bookorbit.clone();
        if !books::is_open(&account) || !books::syncs(&account) {
            return;
        }
        let all = apart(move || books::client(&account).and_then(|c| books::libraries(&c)));
        cx.spawn(async move |this, cx| {
            let all = all.await.unwrap_or_else(|_| Err("stopped".into())).map_err(|e| eprintln!("{e}"));
            let _ = this.update(cx, |this, cx| {
                if this.sub == Some(Sub::Home(Home::Orbit)) {
                    this.abs_libraries = Some(all.map(|a| a.into_iter().map(|(id, name)| (id.to_string(), name)).collect()));
                    cx.notify();
                }
            });
        }).detach();
    }

    pub fn forget_orbit(&mut self) {
        books::forget(&self.library);
        self.shelf.changed(&self.library);
    }

    /// Which libraries of BookOrbit are on the shelf.
    pub fn orbit_libraries(&self, cx: &mut Context<Self>) -> Div {
        let (t, a) = (self.theme, &self.settings.bookorbit);
        let synced = a.rest.get("lastLibrarySyncAt").and_then(|v| v.as_u64()).map_or("Never synced".to_owned(), |at| format!("Last synced {}", crate::dialogs::when(at)));
        let picked = books::picked(a).map(|p| p.iter().map(u64::to_string).collect());
        div().flex().flex_col().gap_2()
            .child(div().flex().items_center().justify_between().child(ui::heading("Libraries to Sync", &t)).child(ui::plate("Sync Now", t.base100, t.text, &t).on_click(cx.listener(|this, _, _, cx| this.sync_shelves(cx)))))
            .child(div().px_4().text_size(px(ui::em(11.9))).text_color(t.faint(0.65)).child(synced))
            .child(self.libraries(picked, cx, |s, next| drop(s.bookorbit.rest.insert("libraryIds".into(), next.iter().filter_map(|n| n.parse::<u64>().ok()).collect::<Vec<_>>().into()))))
    }

    /// Those that a server has, of which some are picked: all, if it isn't known which.
    fn libraries(&self, picked: Option<Vec<String>>, cx: &mut Context<Self>, set: impl Fn(&mut Settings, Vec<String>) + Clone + 'static) -> AnyElement {
        let t = self.theme;
        let small = |text: &'static str| div().text_size(px(ui::em(11.9))).text_color(t.faint(0.65)).child(text);
        match &self.abs_libraries {
            None => div().py_4().flex().justify_center().child(ui::spinner(20., t.text, &t)).into_any_element(),
            Some(Err(())) => div().px_4().text_sm().text_color(t.error()).child("Failed to load libraries from the server.").into_any_element(),
            Some(Ok(all)) if all.is_empty() => div().px_4().child(small("No book libraries found on this server.")).into_any_element(),
            Some(Ok(all)) => {
                let picked = picked.unwrap_or_else(|| all.iter().map(|l| l.0.clone()).collect());
                let rows: Vec<AnyElement> = all.iter().enumerate().map(|(n, (id, name))| {
                    let (on, id, picked, set) = (picked.contains(id), id.clone(), picked.clone(), set.clone());
                    let knob = ui::switch("Library", on, &t).on_click(cx.listener(move |this, _, _, cx| {
                        let next: Vec<String> = if on { picked.iter().filter(|p| **p != id).cloned().collect() } else { picked.iter().cloned().chain([id.clone()]).collect() };
                        this.set(|s| set(s, next));
                        cx.notify();
                    }));
                    div().id(("library", n)).w_full().min_h(px(56.)).flex().items_center().justify_between().gap_4().child(div().flex_1().min_w_0().truncate().child(ui::said(name.clone()))).child(knob).into_any_element()
                }).collect();
                card(rows, &t).into_any_element()
            }
        }
    }

    pub fn shelves_page(&self, one: Option<usize>, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let Some(form) = &self.joining else { return div() };
        if let Some((i, s)) = one.and_then(|i| Some((i, self.settings.abs_servers.get(i)?))) {
            return self.one_shelf(i, s, form, cx);
        }
        let version = |s: &abs::Server| s.server_version.as_ref().map_or("Not connected".to_owned(), |v| format!("Connected to {v}"));
        let rows: Vec<AnyElement> = self.settings.abs_servers.iter().enumerate().map(|(i, s)| {
            div().id(("server", i)).role(Role::Button).w_full().min_h(px(56.)).flex().items_center().gap_3().cursor_pointer()
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().truncate().child(ui::said(s.name.clone()))).child(div().text_xs().text_color(t.faint(0.65)).child(version(s))))
                .child(icon("MdChevronRight", 20., t.faint(0.5)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.join(Sub::Shelves(Some(i)), cx);
                    cx.notify();
                })).into_any_element()
        }).collect();
        let (any, ready) = (!rows.is_empty(), (0..3).all(|i| !typed(form, i, cx).is_empty()));
        div().child(self.trail("Integrations", "Audiobookshelf", cx)).child(self.about("Sync audiobooks from your Audiobookshelf server into your library.")).child(
            div().flex().flex_col().gap_4()
                .when(any, |el| el.child(div().child(ui::heading("Servers", &t)).child(card(rows, &t))))
                .child(ui::heading(if any { "Add Another Server" } else { "Add Server" }, &t))
                .child(self.labeled("Server URL", &form.fields()[0], false, cx))
                .child(self.self_signed(form.self_signed, cx))
                .child(self.labeled("Username", &form.fields()[1], false, cx))
                .child(self.labeled("Password", &form.fields()[2], false, cx))
                .children(self.wrong())
                .child(self.connects(ready, cx)),
        )
    }

    fn one_shelf(&self, i: usize, s: &abs::Server, form: &super::integrations::Joining, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let small = |text: String| div().text_size(px(ui::em(11.9))).text_color(t.faint(0.65)).child(text);
        let synced = s.last_synced_at.map_or("Never synced".to_owned(), |at| format!("Last synced {}", crate::dialogs::when(at)));
        let libraries = self.libraries(s.library_ids.clone(), cx, move |s, next| if let Some(s) = s.abs_servers.get_mut(i) { s.library_ids = Some(next) });
        let (red, id) = (t.error(), s.id.clone());
        let buttons = div().pt_1().flex().items_center().justify_between()
            .child(ui::plate("Sync Now", t.base100, t.text, &t).on_click(cx.listener(|this, _, _, cx| this.sync_shelves(cx))))
            .child(ui::plate("Remove Server", t.base100, red, &t).font_weight(FontWeight::MEDIUM).on_click(cx.listener(move |this, _, _, cx| {
                if this.audiobook.as_ref().is_some_and(|a| abs::Source::of(&a.book).is_some_and(|s| s.server == id)) {
                    this.end_audiobook(cx);
                }
                abs::forget(&this.library, &id);
                this.set(|s| s.abs_servers.retain(|s| s.id != id));
                this.shelf.changed(&this.library);
                this.join(Sub::Shelves(None), cx);
                cx.notify();
            })));
        div().child(self.trail_to("Audiobookshelf", "Server", cx, |this| this.sub = Some(Sub::Shelves(None)))).child(
            div().flex().flex_col().gap_5()
                .child(self.labeled("Name", &form.fields()[0], false, cx))
                .child(div().px_4().child(small(s.url.clone())))
                .child(self.self_signed(s.allow_self_signed_cert, cx))
                .child(div().px_4().flex().flex_col().gap(px(2.)).children(s.server_version.as_ref().map(|v| small(format!("Connected to {v}")))).child(small(synced)))
                .child(div().child(ui::heading("Libraries to Sync", &t)).child(libraries))
                .child(buttons),
        )
    }
}
