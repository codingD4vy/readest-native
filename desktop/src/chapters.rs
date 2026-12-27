//! In Read Aloud's player: the chapters whose sound is to be there without a connection, which only Premium has
//! (Readest's TTSChaptersView and DownloadBadge).

use crate::{Menu, Readest, aloud::View, dialogs::{Dialog, bytes}, glass::Kind, ui::{self, Raised, icon}};
use futures::{StreamExt, channel::mpsc};
use gpui::{AnyElement, Context, Div, FontWeight, Role, SharedString, Task, Window, div, prelude::*, px};
use readest_core::{
    reader::{Aloud, Ask, Heard},
    speech::{self, narrated::NARRATOR, offline::{Chapter, Downloads, State, chapters}},
};
use std::{sync::Arc, time::Duration};

/// Those of the open book, which go on while it is open.
pub struct Fetched {
    of: Downloads,
    all: Vec<Chapter>,
    _news: Task<()>,
}

impl Readest {
    /// Whether the voice's sound can be fetched ahead: a phone's own voices need no connection, nor does a recording.
    fn fetches(&self, heard: &Heard) -> bool {
        self.settings.tts_cache && heard.voice != NARRATOR && speech::find(heard.voice).is_some_and(|v| !v.is_phones())
    }

    /// Goes on with what is still to come, or with another voice; called as something is heard.
    pub fn fetch_chapters(&mut self, cx: &mut Context<Self>) {
        let Some(heard) = self.listens().filter(|h| self.sync.cloud.is_premium() && self.fetches(h)) else { return };
        let (lang, sections) = (heard.lang.clone(), heard.sections);
        if let Some(f) = &self.reader.as_ref().expect("something is heard").listening.fetched {
            return f.of.speak(&self.settings.tts_preferred_voices);
        }
        let Some(root) = cx.try_global::<crate::windows::Common>().map(|c| c.root.join("Cache").join("tts")) else { return };
        let cloud = self.sync.cloud.clone();
        let say = self.as_said(Arc::new(move |text, lang, voice| cloud.say(text, lang, voice)));
        let r = self.reader.as_ref().expect("something is heard");
        let (asks, (sender, mut told)) = (r.asks.clone(), mpsc::unbounded());
        let lines = Box::new(move |section| {
            let (to, from) = std::sync::mpsc::channel();
            asks.send(Ask::Aloud(Aloud::Text(section, to))).ok()?;
            from.recv().ok()
        });
        let of = Downloads::new(say, &root, &r.book.hash, lang, self.settings.tts_preferred_voices.clone(), lines, move || _ = sender.unbounded_send(()));
        let _news = cx.spawn(async move |this, cx| {
            while told.next().await.is_some() {
                while told.try_recv().is_ok() {}
                if this.update(cx, |this, cx| if matches!(this.dialog, Some(Dialog::Listen(View::Main | View::Chapters))) { cx.notify() }).is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(200)).await;
            }
        });
        let all = chapters(&r.contents, sections);
        self.reader.as_mut().expect("something is heard").listening.fetched = Some(Fetched { of, all, _news });
    }

    fn fetched(&self) -> Option<&Fetched> {
        self.reader.as_ref()?.listening.fetched.as_ref()
    }

    /// Leads to the chapters.
    pub fn offline_tile(&self, heard: &Heard, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        if !self.fetches(heard) {
            return None;
        }
        let (t, premium) = (self.theme, self.sync.cloud.is_premium());
        let says = match self.fetched().filter(|_| premium) {
            Some(f) => format!("{} of {} downloaded", f.all.iter().filter(|c| f.of.state(c) == State::Whole).count(), f.all.len()),
            None => "Download chapters for offline playback".into(),
        };
        Some(div().id("Offline Audio").role(Role::Button).aria_label("Offline Audio").w_full().px_3().py(px(10.)).flex().items_center().gap_3().rounded(px(12.)).bg(t.base200).lined(&t).cursor_pointer()
            .child(icon("MdOutlineFileDownload", 24., t.text))
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().text_sm().line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).child("Offline Audio"))
                .child(div().truncate().text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child(says)))
            .when(!premium, |el| el.child(div().flex_none().h_5().px_2().flex().items_center().rounded_full().text_xs().bg(t.base100).child("Premium")))
            .child(icon("MdChevronRight", 24., t.text))
            .on_click(cx.listener(|this, _, window, cx| {
                if this.sync.cloud.is_premium() {
                    this.fetch_chapters(cx);
                    this.dialog = Some(Dialog::Listen(View::Chapters));
                } else if this.account.is_none() {
                    this.close_dialog(window, cx);
                    this.sign_in(window, cx);
                } else {
                    this.say("Offline audio is a Premium feature of Readest.", true, cx);
                }
                cx.notify();
            })))
    }

    pub fn listen_chapters(&self, heard: &Heard, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let Some(f) = self.fetched() else { return div() };
        let (left, any, size) = f.of.sum();
        let done = f.all.iter().filter(|c| f.of.state(c) == State::Whole).count();
        let says = format!("{done} of {} chapters offline", f.all.len());
        let says = if size > 0 { format!("{} · {}", crate::words::said(&says), bytes(size)) } else { says };
        let more = SharedString::from("More actions");
        let open = self.menu == Some(Menu::Choice(more.clone()));
        let act = |label: String, name, on: bool, cx: &mut Context<Self>, does: fn(&Fetched)| {
            if on { self.pick(label, name, cx, move |this, _, _| _ = this.fetched().map(does)) } else { ui::item(label, name, &t).opacity(0.4).cursor_default() }
        };
        let actions = div().relative().flex_none()
            .child(ui::button("PiDotsThreeVerticalBold", 18., more.clone(), &t).on_click(cx.listener(move |this, _, _, cx| {
                this.menu = Some(Menu::Choice(more.clone()));
                cx.notify();
            })))
            .when(open, |el| {
                let menu = ui::menu(&t).bg(t.on_glass(Kind::Menu).base200)
                    .child(if left > 0 {
                        act(format!("Cancel all ({left})"), "MdStop", true, cx, |f| f.of.cancel(None))
                    } else {
                        act("Download all".into(), "MdOutlineFileDownload", done < f.all.len(), cx, |f| f.of.fetch(f.all.iter().filter(|c| f.of.state(c) != State::Whole).cloned()))
                    })
                    .when(any, |el| el.child(act("Clear all".into(), "LuTrash2", true, cx, |f| f.of.clear())));
                el.child(ui::drop_from(4., gpui::Anchor::TopRight, 0., menu))
            });
        let rows: Vec<_> = f.all.iter().enumerate().map(|(i, c)| self.chapter_row(i, c, f.of.state(c), (c.from..c.to).contains(&heard.section), cx)).collect();
        // It opens at what is read now.
        let at = window.use_keyed_state("chapters at", cx, |_, _| (gpui::ScrollHandle::new(), false));
        let (scroll, there) = at.read(cx).clone();
        if !there {
            let here = f.all.iter().position(|c| (c.from..c.to).contains(&heard.section)).unwrap_or(0);
            scroll.scroll_to_top_of_item(here);
            at.update(cx, |a, _| a.1 = true);
        }
        div().size_full().flex().flex_col()
            .child(div().flex_none().px_2().flex().items_center().justify_between().gap_2()
                .child(div().min_w_0().truncate().text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child(says)).child(actions))
            .child(ui::scrolls(div().flex_1(), div().id("chapters").pb_4().children(rows)).at(Some(scroll)))
    }

    fn chapter_row(&self, i: usize, c: &Chapter, state: State, plays: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let under: Option<String> = match state {
            State::Runs { done, all } => Some(format!("Downloading {done}/{all}")),
            State::Waits => Some("Waiting…".into()),
            State::Failed => Some("Download failed".into()),
            State::Whole => Some("Downloaded".into()),
            State::Partial => Some("Partly downloaded".into()),
            State::None => None,
        };
        let ink = if t.eink { t.text } else { t.primary };
        let (picture, says): (AnyElement, &str) = match state {
            State::Runs { done, all } => {
                let part = done as f32 / all.max(1) as f32;
                (div().relative().size(px(26.)).flex().items_center().justify_center().child(crate::player::ring(part, 2., &t)).child(icon("MdStop", 11., t.text)).into_any_element(), "Stop downloading")
            }
            State::Waits => (icon("MdOutlineSchedule", 26., t.faint(0.7)).into_any_element(), "Remove from queue"),
            State::Whole => (icon("MdOfflinePin", 26., ink).into_any_element(), "Downloaded"),
            State::Failed | State::Partial => (icon("MdDownloadForOffline", 26., t.faint(0.7)).into_any_element(), "Resume download"),
            State::None => (icon("MdOutlineFileDownload", 26., t.faint(0.7)).into_any_element(), "Download chapter"),
        };
        let chapter = c.clone();
        let badge = div().id(("chapter", i)).role(Role::Button).aria_label(format!("{}: {}", crate::words::said(says), c.label)).flex_none().size(px(34.)).m(px(-4.)).flex().items_center().justify_center().rounded_full()
            .when(state != State::Whole, |el| {
                el.cursor_pointer().when(!t.eink, |el| el.hover(move |s| s.bg(t.base200))).on_click(cx.listener(move |this, _, _, cx| {
                    let Some(f) = this.fetched() else { return };
                    match state {
                        State::Runs { .. } | State::Waits => f.of.cancel(Some(chapter.from)),
                        _ => f.of.fetch([chapter.clone()]),
                    }
                    cx.notify();
                }))
            })
            .child(picture);
        div().w_full().pl(px(8. + 14. * c.depth as f32)).pr_2().py_2().flex().items_center().gap_3()
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().flex().items_center().gap(px(6.)).when(plays, |el| el.child(icon("MdGraphicEq", 16., ink)))
                    .child(div().min_w_0().truncate().text_sm().line_height(px(20.)).when(plays, |el| el.font_weight(FontWeight::SEMIBOLD)).child(ui::said(c.label.clone()))))
                .children(under.map(|u| div().truncate().text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child(u))))
            .child(badge)
    }
}
