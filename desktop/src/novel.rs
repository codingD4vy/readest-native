//! A novel on the web as a book (Readest's ImportNovelDialog): its address, which of its chapters, and then they are fetched.

use crate::{Readest, dialogs::Dialog, field::{Field, Typed}, ui::{self, Raised, icon}};
use gpui::{AnyElement, Context, Entity, Focusable, FontWeight, Role, Window, div, prelude::*, px, uniform_list};
use readest_core::novel::{self, Novel, Progress};
use std::{collections::BTreeSet, sync::{Arc, atomic::Ordering::Relaxed}, time::Duration};

/// The dialog. What it is waiting for stops once it is gone.
pub struct Fetching {
    url: Entity<Field>,
    title: Entity<Field>,
    /// The reader has written the title.
    own: bool,
    /// The novel, and where it was found.
    found: Option<(Arc<Novel>, String)>,
    picked: BTreeSet<usize>,
    /// Its chapters are being fetched: how many there will be.
    loading: Option<usize>,
    told: Arc<Progress>,
    failed: Option<String>,
    busy: bool,
    /// The reader signed in, so the browser has to show each chapter.
    signed: bool,
}

impl Drop for Fetching {
    fn drop(&mut self) {
        self.told.stop.store(true, Relaxed);
    }
}

impl Fetching {
    /// The title goes by the chapters, unless the reader wrote one.
    fn pick(&mut self, picked: BTreeSet<usize>, cx: &mut gpui::App) {
        self.picked = picked;
        if let Some((novel, _)) = self.found.as_ref().filter(|_| !self.own) {
            let name = novel::named(&novel.title, &self.picked.iter().copied().collect::<Vec<_>>());
            self.title.update(cx, |f, cx| f.set(name, cx));
        }
    }
}

impl Readest {
    pub fn ask_for_novel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let url = cx.new(|cx| Field::new("https://example.com/novel", cx));
        let title = cx.new(|cx| Field::new("Book title", cx));
        cx.subscribe(&url, |this, _, typed: &Typed, cx| match typed {
            Typed::Enter => this.find_novel(cx),
            _ => cx.notify(),
        }).detach();
        cx.subscribe(&title, |this, _, typed: &Typed, cx| {
            if let (Some(f), Typed::Changed) = (this.fetching(), typed) {
                f.own = true;
            }
            cx.notify();
        }).detach();
        url.focus_handle(cx).focus(window, cx);
        self.dialog = Some(Dialog::Novel(Box::new(Fetching { url, title, own: false, found: None, picked: BTreeSet::new(), loading: None, told: Arc::default(), failed: None, busy: false, signed: false })));
        cx.notify();
    }

    fn fetching(&mut self) -> Option<&mut Fetching> {
        match &mut self.dialog {
            Some(Dialog::Novel(f)) => Some(f),
            _ => None,
        }
    }

    /// The browser opens there, so that the reader can sign in and go to the list.
    fn sign_in_for_novel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(url) = self.novel_url(cx) else { return };
        let opened = self.surf(&url, crate::browser::For::Chapters, window, cx, |this, left, _, cx| {
            let Some(f) = this.fetching() else { return };
            f.busy = false;
            if let crate::browser::Left::Page(url, html) = left {
                f.url.clone().update(cx, |f, cx| f.set(url.clone(), cx));
                this.look_for_novel(url, Some(html), cx);
            }
        });
        if let Some(f) = self.fetching() {
            (f.busy, f.failed) = (opened.is_ok(), opened.err());
        }
        cx.notify();
    }

    fn find_novel(&mut self, cx: &mut Context<Self>) {
        if let Some(url) = self.novel_url(cx) {
            self.look_for_novel(url, None, cx);
        }
    }

    /// The address that is typed, unless one is being looked at.
    fn novel_url(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let f = self.fetching()?;
        let url = f.url.read(cx).text().trim().to_owned();
        if f.busy || url.is_empty() {
            return None;
        }
        if !["http://", "https://"].iter().any(|s| url.to_lowercase().starts_with(s)) {
            f.failed = Some("Enter a URL starting with http:// or https://".into());
            cx.notify();
            return None;
        }
        Some(url)
    }

    /// The novel at that address, of this page if the browser has shown it.
    fn look_for_novel(&mut self, url: String, page: Option<String>, cx: &mut Context<Self>) {
        let Some(f) = self.fetching() else { return };
        (f.busy, f.failed) = (true, None);
        let (told, from, signed) = (f.told.clone(), url.clone(), page.is_some());
        let got = cx.background_spawn(async move { page.map_or_else(|| novel::find(&url), |page| novel::find_shown(&page, &url)) });
        cx.spawn(async move |this, cx| {
            let got = got.await;
            let _ = this.update(cx, |this, cx| {
                // Another dialog may be there by now.
                let Some(f) = this.fetching().filter(|f| Arc::ptr_eq(&f.told, &told)) else { return };
                f.busy = false;
                match got {
                    Ok(novel) => {
                        let all = (0..novel.chapters.len()).collect();
                        (f.found, f.own, f.signed) = (Some((Arc::new(novel), from)), false, signed);
                        f.pick(all, cx);
                    }
                    Err(e) => f.failed = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn fetch_novel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Novel(f)) = &mut self.dialog else { return };
        let Some((novel, from)) = f.found.clone() else { return };
        let title = f.title.read(cx).text().trim().to_owned();
        let chapters: Vec<_> = f.picked.iter().filter_map(|&i| novel.chapters.get(i).cloned()).collect();
        if title.is_empty() || chapters.is_empty() {
            return;
        }
        (f.told, f.loading, f.failed) = (Arc::default(), Some(chapters.len()), None);
        let told = f.told.clone();
        let (name, seen, signed) = (title.clone(), told.clone(), f.signed);
        let home = readest_core::library::lock(&self.library).dir().to_owned();
        let got = cx.background_spawn(async move { novel::download(&novel, &title, &chapters, &from, &seen, &|url| crate::browser::shown(url, &home, &|| seen.stop.load(Relaxed)), signed) });
        cx.spawn_in(window, async move |this, cx| {
            let mut got = std::pin::pin!(got);
            let got = loop {
                match futures::future::select(&mut got, cx.background_executor().timer(Duration::from_millis(100))).await {
                    futures::future::Either::Left((got, _)) => break got,
                    _ => drop(this.update(cx, |_, cx| cx.notify())),
                }
            };
            let _ = this.update_in(cx, |this, window, cx| {
                let Some(f) = this.fetching().filter(|f| Arc::ptr_eq(&f.told, &told)) else { return };
                f.loading = None;
                match got {
                    Ok(Some((file, failed))) => {
                        this.close_dialog(window, cx);
                        this.add(vec![file], false, window, cx);
                        this.say(if failed > 0 { format!("{failed} chapters could not be downloaded.") } else { format!("Imported “{name}”") }, false, cx);
                    }
                    Ok(None) => {}
                    Err(e) => f.failed = Some(e),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    pub fn render_novel(&self, f: &Fetching, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let body = div().px_6().pt_2().pb_6().flex().flex_col().gap_4().text_sm();
        let failed = f.failed.clone().map(|e| div().text_color(t.error()).child(e));
        let foot = |buttons: Vec<AnyElement>| div().flex().flex_wrap().justify_end().gap_2().pt_1().children(buttons);
        let button = |label: &'static str, can: bool| ui::plate(label, t.text, t.base100, &t).gap_2().when(!can, |el| el.opacity(0.4));
        let body = match (&f.found, f.loading) {
            (_, Some(of)) => {
                let done = f.told.done.load(Relaxed);
                body.gap_8().py_6()
                    .child(div().flex().items_start().gap_4().child(icon("MdMenuBook", 32., t.faint(0.7)))
                        .child(div().min_w_0().flex().flex_col().gap_1().child(div().text_size(px(18.)).line_height(px(25.)).font_weight(FontWeight::SEMIBOLD).child(ui::said(f.title.read(cx).text().to_owned()))).child(div().text_color(t.faint(0.6)).child("Downloading chapters…"))))
                    .child(div().flex().flex_col().gap_3()
                        .child(div().flex().justify_between().gap_4().child(div().text_color(t.faint(0.7)).child(format!("{done} / {of}"))).child(div().font_weight(FontWeight::MEDIUM).child(format!("{}%", done * 100 / of.max(1)))))
                        .child(self.progress_bar("chapters", done as f32 / of.max(1) as f32))
                        .child(div().text_color(t.faint(0.6)).child(if done == of { "Preparing your book…" } else { "Keep Readest open until the import is complete." })))
                    .child(div().flex().justify_center().child(ui::plate("Cancel", gpui::transparent_black(), t.text, &t).on_click(cx.listener(|this, _, _, cx| {
                        // Back to the chapters.
                        if let Some(f) = this.fetching() {
                            f.told.stop.store(true, Relaxed);
                            (f.told, f.loading) = (Arc::default(), None);
                        }
                        cx.notify();
                    }))))
            }
            (Some((novel, _)), None) => {
                let all = f.picked.len() == novel.chapters.len();
                let can = !f.picked.is_empty() && !f.title.read(cx).text().trim().is_empty();
                let many = novel.chapters.len();
                let small = |text: AnyElement| div().truncate().text_color(t.faint(0.6)).child(text);
                let (listed, picked, this) = (novel.clone(), f.picked.clone(), cx.entity().downgrade());
                let rows = uniform_list("chapters", many, move |shown, _, _| shown.map(|i| {
                    let (this, title) = (this.clone(), listed.chapters[i].title.clone());
                    div().id(i).role(Role::CheckBox).aria_label(title.clone()).h(px(44.)).w_full().px_3().flex().items_center().gap_3().cursor_pointer().when(i + 1 < many, |el| el.border_b_1().border_color(t.base200)).hover(move |s| s.bg(t.base200.opacity(0.6)))
                        .child(ui::tick(picked.contains(&i), &t)).child(div().min_w_0().truncate().child(ui::said(title)))
                        .on_click(move |_, _, cx| drop(this.update(cx, |this, cx| {
                            if let Some(Dialog::Novel(f)) = &mut this.dialog {
                                let mut picked = f.picked.clone();
                                if !picked.remove(&i) { picked.insert(i); }
                                f.pick(picked, cx);
                            }
                            cx.notify();
                        })))
                }).collect::<Vec<_>>());
                body.child(div().p_3().flex().flex_col().gap_1().rounded_lg().bg(t.base200).lined(&t)
                        .child(div().truncate().font_weight(FontWeight::MEDIUM).child(ui::said(novel.title.clone())))
                        .when(!novel.author.is_empty(), |el| el.child(small(ui::said(novel.author.clone()).into_any_element())))
                        .child(small(format!("{many} chapters").into_any_element())))
                    .child(div().flex().flex_col().gap(px(6.)).child(div().text_xs().text_color(t.faint(0.7)).child("Book title")).child(ui::input(&f.title, &t)))
                    .child(div().flex().items_center().justify_between().gap_3().child(div().text_color(t.faint(0.6)).child(format!("{} selected", f.picked.len())))
                        .child(ui::plate(if all { "Deselect all" } else { "Select all" }, gpui::transparent_black(), t.text, &t).h_6().text_xs().on_click(cx.listener(move |this, _, _, cx| {
                            if let Some(Dialog::Novel(f)) = &mut this.dialog {
                                f.pick(if all { BTreeSet::new() } else { (0..many).collect() }, cx);
                            }
                            cx.notify();
                        }))))
                    .child(div().rounded_lg().border_1().border_color(t.base200).bg(t.base100).overflow_hidden().child(rows.h(px((many as f32 * 44.).min(256.)))))
                    .children(failed)
                    .child(foot(vec![
                        ui::plate("Back", gpui::transparent_black(), t.text, &t).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(f) = this.fetching() {
                                (f.found, f.failed) = (None, None);
                            }
                            cx.notify();
                        })).into_any_element(),
                        button("Import", can).when(can, |el| el.on_click(cx.listener(|this, _, window, cx| this.fetch_novel(window, cx)))).into_any_element(),
                    ]))
            }
            _ => {
                let can = !f.busy && !f.url.read(cx).text().trim().is_empty();
                let go = if f.busy { ui::busy_plate("Fetch Chapters", true, t.text, t.base100, &t).into_any_element() } else { button("Fetch Chapters", can).when(can, |el| el.on_click(cx.listener(|this, _, _, cx| this.find_novel(cx)))).into_any_element() };
                body.child(div().text_color(t.faint(0.6)).child("Paste the link to a web novel’s chapter list. For members-only sites, sign in with Browser, open the chapter list, then choose Use Chapter List."))
                    .child(ui::input(&f.url, &t)).children(failed)
                    .child(foot(vec![ui::plate("Cancel", gpui::transparent_black(), t.text, &t).on_click(cx.listener(|this, _, window, cx| {
                        this.close_dialog(window, cx);
                        cx.notify();
                    })).into_any_element(), ui::plate("Sign in with Browser", gpui::transparent_black(), t.text, &t).when(!can, |el| el.opacity(0.4)).when(can, |el| el.on_click(cx.listener(|this, _, window, cx| this.sign_in_for_novel(window, cx)))).into_any_element(), go]))
            }
        };
        self.panel("Import Web Novel", 480., body, cx)
    }
}
