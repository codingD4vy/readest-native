//! In Read Aloud's player: the chapters whose sound is to be there without a connection, which only Premium has
//! (Readest's TTSChaptersView and DownloadBadge).

use crate::{Menu, Readest, aloud::View, dialogs::{Dialog, bytes}, glass::Kind, ui::{self, Raised, icon}};
use futures::{StreamExt, channel::mpsc};
use gpui::{AnyElement, Context, Div, FontWeight, Role, SharedString, Task, Window, div, prelude::*, px};
use readest_core::{
    library::lock,
    epub::TocItem,
    style::PageStyle,
    reader::{self, Aloud, Ask, Heard, Tell},
    speech::{self, narrated::NARRATOR, offline::{Chapter, Downloads, State, chapters, waiting}, roles::{Cast, Known, Roles, code}},
};
use std::{collections::HashMap, sync::Arc, time::Duration};

/// Those of the open book, which go on while it is open.
pub struct Fetched {
    of: Downloads,
    lang: String,
    all: Vec<Chapter>,
    _news: Task<()>,
}

/// Books of the library whose chapters are fetched without being opened. They go on as long as the window is there.
#[derive(Default)]
pub struct Audio {
    books: Vec<(SharedString, SharedString)>,
    at: SharedString,
    /// These have chapters that are still to come: it goes on with them as soon as there is a window.
    pub next: Vec<String>,
    style: Option<PageStyle>,
    /// By the book's hash; none while it is looked into, and why that failed.
    of: HashMap<SharedString, Result<Option<Fetched>, String>>,
}

impl Audio {
    /// The window of the library goes on with what was left the last time.
    pub fn begin(library: bool, cx: &gpui::App) -> Self {
        let root = cx.try_global::<crate::windows::Common>().filter(|_| library).map(|c| c.root.join("Cache").join("tts"));
        Self { next: root.map(|r| waiting(&r)).unwrap_or_default(), ..Self::default() }
    }
}

impl Readest {
    /// The dialog of the library, for these books.
    pub fn audio_books(&mut self, books: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        if !self.sync.cloud.is_premium() {
            return self.need_premium(window, cx);
        }
        self.audio.books = self.can_be_read_aloud(&books);
        if let Some((first, _)) = self.audio.books.first().cloned() {
            self.dialog = Some(Dialog::Audio);
            self.audio.style = Some(self.page_style(window));
            self.audio.at = first.clone();
            self.look_into(first, cx);
        }
    }

    /// Goes on with the chapters of books that aren't open any more, and lets go of books where nothing is left to do.
    pub fn go_on_fetching(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.dialog, Some(Dialog::Audio | Dialog::AudioDownloads)) {
            self.audio.of.retain(|_, f| f.as_ref().is_ok_and(|f| f.as_ref().is_none_or(|f| f.of.sum().0 > 0)));
        }
        let next = std::mem::take(&mut self.audio.next);
        if !next.is_empty() && self.settings.tts_cache && self.sync.cloud.is_premium() {
            self.audio.style = Some(self.page_style(window));
            for (hash, _) in self.can_be_read_aloud(&next) {
                self.look_into(hash, cx);
            }
        }
    }

    /// Those of them that are here and have a text.
    pub fn can_be_read_aloud(&self, books: &[String]) -> Vec<(SharedString, SharedString)> {
        let library = lock(&self.library);
        let has = |b: &&readest_core::library::Book| b.format != "CBZ" && !b.is_feed() && b.deleted_at.is_none() && library.book_path(b).is_file();
        books.iter().filter_map(|h| library.book(h)).filter(has).map(|b| (b.hash.clone().into(), b.title.clone().into())).collect()
    }

    /// Opens a book to read its text only: it is on no screen, and nothing of it counts as read.
    fn look_into(&mut self, hash: SharedString, cx: &mut Context<Self>) {
        match self.audio.of.get(&hash) {
            Some(Ok(Some(f))) => return f.of.speak(&self.settings.tts_preferred_voices),
            Some(Ok(None)) => return,
            _ => {}
        }
        let (Some(root), Some(style)) = (cx.try_global::<crate::windows::Common>().map(|c| c.root.join("Cache").join("tts")), &self.audio.style) else { return };
        let (path, open, rules) = {
            let library = lock(&self.library);
            let Some(book) = library.book(&hash) else { return };
            (library.book_path(book), library.peek_book(&hash), library.rules(&hash))
        };
        self.audio.of.insert(hash.clone(), Ok(None));
        let mut style = PageStyle { width: 300., height: 400., scale: 1., ..style.clone() };
        style.settings.proofread_rules = rules.clone();
        let roles: Roles = open.config().rest.get("viewSettings").and_then(|v| v.get("ttsRoles")).and_then(|r| serde_json::from_value(r.clone()).ok()).unwrap_or_default();
        let known = path.parent().map(Known::open).unwrap_or_default();
        let (sender, mut told) = mpsc::unbounded();
        let asks = reader::open(path, open, style, |_| (), move |t: Tell<()>| match t {
            Tell::Opened { contents, languages, sections, .. } => _ = sender.unbounded_send(Ok((contents, languages, sections))),
            Tell::Failed(e) => _ = sender.unbounded_send(Err(e)),
            _ => {}
        });
        if roles.enabled {
            let _ = asks.send(Ask::Aloud(Aloud::Cast(Arc::new(Cast { characters: roles.characters, known }))));
        }
        let cloud = self.sync.cloud.clone();
        let say = crate::aloud::said_by(&rules, self.settings.tts_skip_inline_annotations, Arc::new(move |text, lang, voice| cloud.say(text, lang, voice)));
        cx.spawn(async move |this, cx| {
            let Some(book) = told.next().await else { return };
            let _ = this.update(cx, |this, cx| {
                let new = book.map(|(contents, languages, sections)| {
                    let lang = languages.first().cloned().unwrap_or_else(|| "en".into());
                    Some(this.fetches_of(&hash, &contents, sections, lang, say, &root, asks, cx))
                });
                this.audio.of.insert(hash, new);
                cx.notify();
            });
        })
        .detach();
    }

    pub fn render_audio(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let book = match &self.audio.books[..] {
            [(_, title)] => div().px_2().truncate().font_weight(FontWeight::SEMIBOLD).child(ui::said(title.clone())).into_any_element(),
            books => self.select("Book", &self.audio.at, books.to_vec(), false, cx, |this, hash, cx| {
                (this.menu, this.audio.at) = (None, hash.into());
                this.look_into(this.audio.at.clone(), cx);
            }).into_any_element(),
        };
        let body = match self.audio.of.get(&self.audio.at) {
            Some(Ok(Some(f))) => {
                let voice = speech::find(speech::voice_for(&f.lang, self.settings.tts_preferred_voices.get(&code(&f.lang)).map(|v| &**v), true));
                let says = voice.map(|v| format!("{} · {}", crate::voices::engine(v).1, v.name().0)).unwrap_or_default();
                div().flex_1().min_h_0().flex().flex_col().gap_2().child(div().px_2().text_sm().child(says)).child(self.chapter_list(f, &self.audio.at, None, window, cx))
            }
            Some(Err(e)) => div().px_2().text_sm().text_color(t.error()).child(e.clone()),
            _ => div().px_2().text_sm().child("Loading..."),
        };
        let body = div().flex_1().min_h_0().px_4().pb_2().flex().flex_col().gap_3().child(book).child(body);
        self.audio_dialog("Offline Audio", body, window, cx)
    }

    /// The chapters of all books that are under way, wait, or failed.
    pub fn render_audio_downloads(&self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let mut rows: Vec<AnyElement> = Vec::new();
        for (hash, f, all) in self.queued() {
            let title = lock(&self.library).book(hash).map(|b| SharedString::from(b.title.clone())).unwrap_or_default();
            let book = hash.to_string();
            rows.push(div().id(hash.clone()).role(Role::Button).aria_label(title.clone()).w_full().min_h_11().px_2().flex().items_center().gap_2().cursor_pointer()
                .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::SEMIBOLD).child(ui::said(title))).child(icon("MdChevronRight", 20., self.theme.text))
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.audio_books(vec![book.clone()], window, cx);
                    cx.notify();
                })).into_any_element());
            rows.extend(all.into_iter().map(|(i, state)| self.chapter_row(i, hash, &Chapter { depth: 0, ..f.all[i].clone() }, state, false, cx).into_any_element()));
        }
        let none = rows.is_empty().then(|| div().py_8().text_center().text_sm().text_color(self.theme.faint(0.6)).child("No downloads"));
        let body = ui::scrolls(div().flex_1(), div().id("audio downloads").px_4().pb_4().children(none).children(rows));
        self.audio_dialog("Audio Downloads", body, window, cx)
    }

    /// Of each book, those that are still to come.
    fn queued(&self) -> Vec<(&SharedString, &Fetched, Vec<(usize, State)>)> {
        let of = |f: &Fetched| f.all.iter().map(|c| f.of.state(c)).enumerate().filter(|(_, s)| matches!(s, State::Runs { .. } | State::Waits | State::Failed)).collect::<Vec<_>>();
        self.audio.of.iter().filter_map(|(hash, f)| f.as_ref().ok()?.as_ref().map(|f| (hash, f, of(f)))).filter(|q| !q.2.is_empty()).collect()
    }

    /// How many there are.
    pub fn audio_queue(&self) -> usize {
        self.queued().iter().map(|q| q.2.len()).sum()
    }

    fn audio_dialog(&self, title: &'static str, body: impl IntoElement, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let close = ui::round("MdClose", 24., 16., "Close", &t).bg(t.base300.opacity(0.65)).on_click(cx.listener(|this, _, window, cx| {
            this.close_dialog(window, cx);
            cx.notify();
        }));
        let head = div().relative().flex_none().h(px(44.)).px_1().flex().items_center().justify_center().font_weight(FontWeight::BOLD).child(title).child(div().absolute().right_2().child(close));
        if self.slim {
            return self.sheet_dialog(0.65, t.base100, div().relative().flex_1().min_h_0().flex().flex_col().child(head).child(body), cx);
        }
        let high = window.viewport_size().height * 0.85;
        self.placed(0.65, self.shade(cx), ui::dialog_box(420., &t).h(high).child(head).child(body))
    }

    /// The sound of a book's chapters, as its reader's thread tells what they say.
    #[allow(clippy::too_many_arguments)]
    fn fetches_of(&mut self, hash: &str, contents: &[TocItem], sections: usize, lang: String, say: speech::Say, root: &std::path::Path, asks: std::sync::mpsc::Sender<Ask>, cx: &mut Context<Self>) -> Fetched {
        let (sender, mut told) = mpsc::unbounded();
        let lines = Box::new(move |section| {
            let (to, from) = std::sync::mpsc::channel();
            asks.send(Ask::Aloud(Aloud::Text(section, to))).ok()?;
            from.recv().ok()
        });
        // The open book and this one would both write down what is there.
        self.audio.of.remove(hash);
        let of = Downloads::new(say, root, hash, lang.clone(), self.settings.tts_preferred_voices.clone(), lines, move || _ = sender.unbounded_send(()));
        let _news = cx.spawn(async move |this, cx| {
            while told.next().await.is_some() {
                while told.try_recv().is_ok() {}
                if this.update(cx, |this, cx| if matches!(this.dialog, Some(Dialog::Listen(View::Main | View::Chapters) | Dialog::Audio | Dialog::AudioDownloads)) { cx.notify() }).is_err() {
                    return;
                }
                cx.background_executor().timer(Duration::from_millis(200)).await;
            }
        });
        Fetched { of, lang, all: chapters(contents, sections), _news }
    }

    fn need_premium(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.account.is_none() {
            self.close_dialog(window, cx);
            self.sign_in(window, cx);
        } else {
            self.say("Offline audio is a Premium feature of Readest.", true, cx);
        }
    }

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
        let (hash, contents, asks) = (r.book.hash.clone(), r.contents.clone(), r.asks.clone());
        let fetched = self.fetches_of(&hash, &contents, sections, lang, say, &root, asks, cx);
        self.reader.as_mut().expect("something is heard").listening.fetched = Some(fetched);
    }

    /// Those of a book of the library, by its hash, or of the open one.
    fn fetched_of(&self, book: &str) -> Option<&Fetched> {
        self.audio.of.get(book).and_then(|f| f.as_ref().ok()?.as_ref()).or_else(|| self.fetched())
    }

    /// Whether something of the open book is still to come.
    pub fn still_fetches(&self) -> bool {
        self.fetched().is_some_and(|f| f.of.sum().0 > 0)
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
                } else {
                    this.need_premium(window, cx);
                }
                cx.notify();
            })))
    }

    pub fn listen_chapters(&self, heard: &Heard, window: &mut Window, cx: &mut Context<Self>) -> Div {
        self.fetched().map_or_else(div, |f| self.chapter_list(f, &"".into(), Some(heard.section), window, cx))
    }

    fn chapter_list(&self, f: &Fetched, book: &SharedString, plays: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let here = |c: &Chapter| plays.is_some_and(|s| (c.from..c.to).contains(&s));
        let (left, any, size) = f.of.sum();
        let done = f.all.iter().filter(|c| f.of.state(c) == State::Whole).count();
        let says = format!("{done} of {} chapters offline", f.all.len());
        let says = if size > 0 { format!("{} · {}", crate::words::said(&says), bytes(size)) } else { says };
        let more = SharedString::from("More actions");
        let open = self.menu == Some(Menu::Choice(more.clone()));
        let act = |label: String, name, on: bool, cx: &mut Context<Self>, does: fn(&Fetched)| {
            let book = book.clone();
            if on { self.pick(label, name, cx, move |this, _, _| _ = this.fetched_of(&book).map(does)) } else { ui::item(label, name, &t).opacity(0.4).cursor_default() }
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
        let rows: Vec<_> = f.all.iter().enumerate().map(|(i, c)| self.chapter_row(i, book, c, f.of.state(c), here(c), cx)).collect();
        // It opens at what is read now.
        let at = window.use_keyed_state(SharedString::from(format!("chapters at {book}")), cx, |_, _| (gpui::ScrollHandle::new(), false));
        let (scroll, there) = at.read(cx).clone();
        if !there {
            let here = f.all.iter().position(here).unwrap_or(0);
            scroll.scroll_to_top_of_item(here);
            at.update(cx, |a, _| a.1 = true);
        }
        div().size_full().flex().flex_col()
            .child(div().flex_none().px_2().flex().items_center().justify_between().gap_2()
                .child(div().min_w_0().truncate().text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child(says)).child(actions))
            .child(ui::scrolls(div().flex_1(), div().id("chapters").pb_4().children(rows)).at(Some(scroll)))
    }

    fn chapter_row(&self, i: usize, book: &SharedString, c: &Chapter, state: State, plays: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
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
            State::Whole => (div().size(px(26.)).flex().items_center().justify_center().rounded_full().bg(ink).into_any_element(), "Downloaded"),
            State::Failed | State::Partial => (icon("MdDownloadForOffline", 26., t.faint(0.7)).into_any_element(), "Resume download"),
            State::None => (icon("MdOutlineFileDownload", 26., t.faint(0.7)).into_any_element(), "Download chapter"),
        };
        let (chapter, book) = (c.clone(), book.clone());
        let badge = div().id(SharedString::from(format!("chapter {i} {book}"))).role(Role::Button).aria_label(format!("{}: {}", crate::words::said(says), c.label)).flex_none().size(px(34.)).m(px(-4.)).flex().items_center().justify_center().rounded_full()
            .when(state != State::Whole, |el| {
                el.cursor_pointer().when(!t.eink, |el| el.hover(move |s| s.bg(t.base200))).on_click(cx.listener(move |this, _, _, cx| {
                    let Some(f) = this.fetched_of(&book) else { return };
                    match state {
                        State::Runs { .. } | State::Waits => f.of.cancel(Some(chapter.from)),
                        _ => f.of.fetch([chapter.clone()]),
                    }
                    cx.notify();
                }))
            })
            .relative().child(picture)
            .child(div().absolute().inset_0().flex().items_center().justify_center().child(ui::Check(state == State::Whole, t.base100)));
        div().w_full().pl(px(8. + 14. * c.depth as f32)).pr_2().py_2().flex().items_center().gap_3()
            .child(div().flex_1().min_w_0().flex().flex_col()
                .child(div().flex().items_center().gap(px(6.)).when(plays, |el| el.child(icon("MdGraphicEq", 16., ink)))
                    .child(div().min_w_0().truncate().text_sm().line_height(px(20.)).when(plays, |el| el.font_weight(FontWeight::SEMIBOLD)).child(ui::said(c.label.clone()))))
                .children(under.map(|u| div().truncate().text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child(u))))
            .child(badge)
    }
}
