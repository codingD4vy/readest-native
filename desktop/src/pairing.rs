//! Pairs an ebook with a recording of it, so that Read Aloud is its narrator (Readest's AudiobookPairingDialog.tsx).

use crate::{
    Readest, Said,
    aloud::clock,
    dialogs::Dialog,
    field::{Field, Typed},
    integrations::apart,
    ui::{self, Fades, card, icon},
};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, PathPromptOptions, Role, SharedString, Subscription, Task, div, prelude::*, px};
use readest_core::{
    abs,
    audiobook::player::Player,
    library::{Book, lock},
    reader::Aloud,
    speech::paired::{self, Chapter, Pair, Paired, TextChapter},
};
use std::{collections::{HashMap, HashSet}, path::PathBuf, sync::Arc, time::Duration};

#[derive(Clone, Copy, PartialEq)]
enum Step {
    Summary,
    Select,
    Server,
    Align,
    Review,
}

pub struct Pairing {
    hash: String,
    title: String,
    step: Step,
    /// What the book is paired with, and what was picked now: instead of that, or beside it.
    old: Option<Paired>,
    new: Option<Paired>,
    adds: bool,
    chapters: Vec<TextChapter>,
    pairs: HashMap<String, String>,
    /// The two that are said to be the same.
    one: (String, String),
    /// Those after one that is changed change with it.
    later: bool,
    busy: Option<&'static str>,
    error: Option<SharedString>,
    asks: bool,
    shelf: Vec<Arc<Book>>,
    search: Entity<Field>,
    _typed: Subscription,
    /// The chapter that is heard now, to tell which it is.
    plays: Option<(String, Player, Task<()>)>,
}

impl Pairing {
    pub fn hush(&mut self) {
        self.plays = None;
    }

    /// The recording as it will be.
    fn whole(&self) -> Option<Paired> {
        match (&self.old, &self.new) {
            (Some(old), Some(new)) if self.adds => Some(paired::added(old, new.clone())),
            (_, Some(new)) => Some(new.clone()),
            (old, None) => old.clone(),
        }
    }
}

fn pairs_of(p: Option<&Paired>) -> HashMap<String, String> {
    p.into_iter().flat_map(|p| &p.mappings).map(|m| (m.ebook_chapter_id.clone(), m.audio_chapter_id.clone())).collect()
}

/// What a button does that leads to another step.
fn step_to(to: Step, app: Entity<Readest>) -> impl Fn(&gpui::ClickEvent, &mut gpui::Window, &mut gpui::App) + 'static {
    move |_, _, cx| app.update(cx, |this, cx| {
        if let Some(p) = &mut this.pairing {
            (p.step, p.error, p.plays) = (to, None, None);
            if to == Step::Summary {
                (p.new, p.adds, p.asks) = (None, false, false);
            }
        }
        cx.notify();
    })
}

impl Readest {
    /// None where the open book can't have a recording; else whether it has one.
    pub fn pairs(&self) -> Option<bool> {
        let r = self.reader.as_ref().filter(|r| !r.fixed && !r.contents.is_empty() && ["EPUB", "ABS"].contains(&&*r.book.format))?;
        Some(lock(&self.library).of_config(&r.book.hash, paired::KEY).is_some())
    }

    /// What Read Aloud needs to be the recording.
    pub fn paired_with(&self) -> Option<(Paired, PathBuf, Option<Arc<abs::Client>>)> {
        let hash = &self.reader.as_ref()?.book.hash;
        let p: Paired = serde_json::from_value(lock(&self.library).of_config(hash, paired::KEY)?).ok()?;
        let client = p.source.as_ref().and_then(|s| paired::client(&self.library, s));
        let folder = lock(&self.library).book_dir(hash).parent()?.to_owned();
        Some((p, folder, client))
    }

    pub fn show_pairing(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        let (hash, title, path) = (r.book.hash.clone(), r.book.title.clone(), r.path.clone());
        let old = paired::of(&self.library, &hash);
        let search = cx.new(|cx| Field::new("Search audiobooks", cx));
        let _typed = cx.subscribe(&search, |_, _, _: &Typed, cx| cx.notify());
        let mut shelf: Vec<Arc<Book>> = lock(&self.library).on_shelf().filter(|b| b.is_streamed() && b.is_audiobook() && abs::media(b) != "podcast").cloned().collect();
        shelf.sort_by_cached_key(|b| b.title.to_lowercase());
        self.pairing = Some(Box::new(Pairing {
            hash, title, step: if old.is_some() { Step::Summary } else { Step::Select }, pairs: pairs_of(old.as_ref()), old, new: None, adds: false, chapters: Vec::new(), one: Default::default(), later: false,
            busy: None, error: None, asks: false, shelf, search, _typed, plays: None,
        }));
        (self.menu, self.dialog) = (None, Some(Dialog::Pairing));
        let chapters = apart(move || readest_core::epub::Book::open(&path).map(|b| paired::text_chapters(&b.toc, &b.spine.iter().map(|s| s.path.clone()).collect::<Vec<_>>())));
        cx.spawn(async move |this, cx| {
            let chapters = chapters.await.unwrap_or_else(|_| Err("stopped".into()));
            let _ = this.update(cx, |this, cx| {
                let Some(p) = &mut this.pairing else { return };
                match chapters { Ok(all) => p.chapters = all, Err(e) => p.error = Some(e.into()) }
                cx.notify();
            });
        }).detach();
    }

    fn pick_sounds(&mut self, adds: bool, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: true, prompt: Some("Select Audio Files".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = chosen.await else { return };
            let _ = this.update(cx, |this, cx| {
                let Some(p) = &mut this.pairing else { return };
                let there: HashSet<String> = p.old.iter().filter(|_| adds).flat_map(|o| &o.files).map(|f| f.name.clone()).collect();
                let first = if adds { p.old.as_ref().map_or(0, |o| o.files.iter().filter_map(|f| f.id.rsplit('-').next()?.parse::<usize>().ok()).max().map_or(0, |n| n + 1)) } else { 0 };
                let is_sound = |f: &PathBuf| f.extension().is_some_and(|e| paired::ENDINGS.contains(&&*e.to_string_lossy().to_lowercase()));
                let paths: Vec<PathBuf> = paths.into_iter().filter(|f| is_sound(f) && !there.contains(&*f.file_name().unwrap_or_default().to_string_lossy())).collect();
                if paths.is_empty() {
                    p.error = Some(if adds { "These audio files are already in the audiobook." } else { "No playable audio chapters were found." }.into());
                    return cx.notify();
                }
                this.prepare("Reading audio metadata", adds, move || paired::read(paths, first), cx);
            });
        }).detach();
    }

    /// Finds out what a recording is made of.
    fn prepare(&mut self, says: &'static str, adds: bool, read: impl FnOnce() -> Result<Paired, String> + Send + 'static, cx: &mut Context<Self>) {
        let Some(p) = &mut self.pairing else { return };
        if p.chapters.is_empty() {
            p.error = Some("This book has no table of contents to map to audio chapters.".into());
            return cx.notify();
        }
        (p.busy, p.error, p.plays) = (Some(says), None, None);
        let done = apart(read);
        cx.spawn(async move |this, cx| {
            let done = done.await.unwrap_or_else(|_| Err("stopped".into()));
            let _ = this.update(cx, |this, cx| {
                let Some(p) = &mut this.pairing else { return };
                p.busy = None;
                match done {
                    Ok(new) => {
                        p.adds = adds;
                        if adds {
                            (p.pairs, p.step) = (pairs_of(p.old.as_ref()), Step::Review);
                        } else {
                            p.one = (p.chapters[0].id.clone(), new.chapters.first().map(|c| c.id.clone()).unwrap_or_default());
                            (p.pairs, p.step) = (HashMap::new(), Step::Align);
                        }
                        p.new = Some(new);
                    }
                    Err(e) => p.error = Some(e.into()),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn keep_pairing(&mut self, removes: bool, cx: &mut Context<Self>) {
        self.aloud(Aloud::Stop);
        let Some(p) = &mut self.pairing else { return };
        let new = if removes { None } else {
            let Some(whole) = p.whole() else { return };
            let mappings = p.chapters.iter().filter_map(|c| Some(Pair { ebook_chapter_id: c.id.clone(), audio_chapter_id: p.pairs.get(&c.id)?.clone() })).collect();
            Some(Paired { mappings, ..whole })
        };
        let streamed = p.old.as_ref().is_some_and(|o| o.source.is_some());
        (p.busy, p.error, p.plays) = (Some(if removes { "Removing audiobook" } else { "Saving audiobook" }), None, None);
        let (library, hash) = (self.library.clone(), p.hash.clone());
        let done = apart(move || paired::keep(&library, &hash, new));
        cx.spawn(async move |this, cx| {
            let done = done.await.unwrap_or_else(|_| Err("stopped".into()));
            let _ = this.update(cx, |this, cx| {
                match done {
                    Ok(()) => {
                        (this.pairing, this.dialog) = (None, None);
                        if !removes {
                            this.set(|s| s.tts_use_narration = true);
                        }
                        this.say(if !removes { "Audiobook paired successfully." } else if streamed { "Audiobook unpaired." } else { "Audiobook removed from this device." }, Said::Done, cx);
                    }
                    Err(e) => if let Some(p) = &mut this.pairing { (p.busy, p.error) = (None, Some(e.into())) },
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// Lets a chapter be heard, or ends that.
    fn try_chapter(&mut self, c: Chapter, cx: &mut Context<Self>) {
        self.aloud(Aloud::Stop);
        let library = self.library.clone();
        let was = self.pairing.as_mut().and_then(|p| p.plays.take());
        self.end_audiobook(cx);
        let Some(p) = &mut self.pairing else { return };
        if was.is_some_and(|q| q.0 == c.id) {
            return cx.notify();
        }
        let opened = p.whole().and_then(|w| paired::sound_of(&library, &w, &c)).ok_or_else(|| "Audiobookshelf server not found".to_owned())
            .and_then(|r| Player::new(r.tracks.clone(), r.files.clone(), crate::audiobook::device(), c.start));
        match opened {
            Ok(player) => {
                let ends = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(Duration::from_secs_f64((c.end - c.start).max(0.1))).await;
                    let _ = this.update(cx, |this, cx| {
                        this.pairing.iter_mut().for_each(|p| p.plays = None);
                        cx.notify();
                    });
                });
                p.plays = Some((c.id, player, ends));
            }
            Err(e) => {
                eprintln!("{e}");
                p.error = Some("Failed to preview the audiobook.".into());
            }
        }
        cx.notify();
    }

    pub fn render_pairing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (t, p) = (self.theme, self.pairing.as_deref()?);
        let step = |n: usize| {
            div().mb_5().flex().items_center().justify_center().gap_4().children(["Files", "Align", "Review"].into_iter().enumerate().map(|(i, name)| {
                let on = i < n;
                div().flex().items_center().gap_2()
                    .child(div().size_6().rounded_full().flex().items_center().justify_center().text_xs().font_weight(FontWeight::SEMIBOLD).map(|el| if on { el.bg(t.text).text_color(t.base100) } else { el.bg(t.base200).text_color(t.faint(0.6)) }).child((i + 1).to_string()))
                    .child(div().text_sm().text_color(if on { t.text } else { t.faint(0.6) }).child(name))
            }))
        };
        let head = |title: &'static str, says: String| div().mb_5().child(div().text_size(px(18.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).child(title)).child(div().mt_1().text_sm().line_height(px(20.)).text_color(t.faint(0.7)).child(says));
        let quiet = |label: &'static str| ui::plate(label, t.base100, t.text, &t);
        let strong = |label: &'static str| ui::plate(label, t.text, t.base100, &t);
        let to = |to: Step, cx: &mut Context<Self>| step_to(to, cx.entity());
        let whole = p.whole();
        let sounds: Vec<Chapter> = whole.as_ref().map(|w| w.chapters.clone()).unwrap_or_default();
        let hear = |id: &str, cx: &mut Context<Self>| {
            let c = sounds.iter().find(|c| c.id == id)?.clone();
            let on = p.plays.as_ref().is_some_and(|q| q.0 == c.id);
            Some(div().id(SharedString::from(format!("hear {id}"))).flex_none().child(ui::button(if on { "MdStop" } else { "MdPlayArrow" }, 20., if on { "Stop audio preview" } else { "Preview selected audio chapter" }, &t).on_click(cx.listener(move |this, _, _, cx| this.try_chapter(c.clone(), cx)))))
        };
        let long = |c: &Chapter| SharedString::from(format!("{} · {}", c.label, clock((c.end - c.start) as f32, false)));
        let body: Div = match p.step {
            Step::Summary => {
                let old = p.old.as_ref()?;
                let all = clock(old.files.iter().map(|f| f.duration).sum::<f64>() as f32, false);
                let server = old.source.as_ref().map(|s| if s.kind == "bookorbit" { "BookOrbit".to_owned() } else { self.settings.abs_servers.iter().find(|o| o.id == s.server_id).map_or("Audiobookshelf".into(), |o| o.name.clone()) });
                let says = match &server {
                    Some(server) => format!("{} audio chapters · {all} · Streamed from {server}", old.chapters.len()),
                    None => format!("{} files · {} audio chapters · {all}", old.files.len(), old.chapters.len()),
                };
                let row = div().w_full().min_h(px(56.)).py_3().flex().items_center().gap_3()
                    .child(div().size_9().flex_none().rounded_full().bg(t.base200).flex().items_center().justify_center().child(icon(if server.is_some() { "MdHeadphones" } else { "MdAudiotrack" }, 20., t.text)))
                    .child(div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::MEDIUM).child(ui::said(old.title.clone().unwrap_or(p.title.clone())))).child(div().text_sm().text_color(t.faint(0.65)).child(says)));
                let buttons = if p.asks {
                    div().p_4().rounded_lg().border_1().border_color(t.error().opacity(0.5))
                        .child(div().font_weight(FontWeight::MEDIUM).child(if server.is_some() { "Unpair this audiobook?" } else { "Remove audiobook files from this device?" }))
                        .child(div().mt_1().text_sm().text_color(t.faint(0.7)).child("The ebook, notes, and reading progress will be kept."))
                        .child(div().mt_4().flex().justify_end().gap_2()
                            .child(quiet("Cancel").on_click(to(Step::Summary, cx)))
                            .child(ui::plate("Remove", t.error(), t.base100, &t).on_click(cx.listener(|this, _, _, cx| this.keep_pairing(true, cx)))))
                } else {
                    div().flex().flex_wrap().justify_end().gap_2()
                        .child(ui::plate("Remove", t.base100, t.error(), &t).on_click(cx.listener(|this, _, _, cx| {
                            this.pairing.iter_mut().for_each(|p| p.asks = true);
                            cx.notify();
                        })))
                        .child(quiet("Replace Audio").on_click(to(Step::Select, cx)))
                        .when(server.is_none(), |el| el.child(quiet("Add Audio").on_click(cx.listener(|this, _, _, cx| this.pick_sounds(true, cx)))))
                        .child(strong("Edit Mapping").on_click(to(Step::Review, cx)))
                };
                div().child(head("Paired Audiobook", if server.is_some() { "Manage the streamed audiobook paired with this ebook." } else { "Manage the local recording paired with this ebook." }.into())).child(card([row.into_any_element()], &t)).child(div().h_5()).child(buttons)
            }
            Step::Select => {
                let tile = |id: &'static str, picture: &'static str, note: &'static str| {
                    div().id(id).role(Role::Button).aria_label(id).w_full().min_h(px(112.)).px_6().py_5().flex().flex_col().items_center().justify_center().gap_3().rounded_lg().border_1().border_color(if t.eink { t.text } else { t.base200 }).bg(t.base100).cursor_pointer()
                        .hover(move |s| s.bg(t.base200.opacity(0.6))).fades_in(t, 150.)
                        .child(div().size_10().rounded_full().bg(t.base200).flex().items_center().justify_center().child(icon(picture, 24., t.text)))
                        .child(div().font_weight(FontWeight::MEDIUM).child(id)).child(div().text_sm().text_color(t.faint(0.65)).child(note))
                };
                div().child(step(1)).child(head("Pair Audiobook", format!("Pair a local recording with “{}”. Select one M4B file or a set of MP3 or M4A tracks in playback order.", p.title)))
                    .child(tile("Select Audio Files", "MdFolderOpen", "MP3 · M4A · M4B").on_click(cx.listener(|this, _, _, cx| this.pick_sounds(false, cx))))
                    .when(!p.shelf.is_empty(), |el| el.child(div().h_4()).child(tile("Choose from Audiobookshelf", "MdHeadphones", "Streamed from your server, nothing to download").on_click(to(Step::Server, cx))))
                    .when(p.old.is_some(), |el| el.child(div().mt_5().flex().child(quiet("Back").on_click(to(Step::Summary, cx)))))
            }
            Step::Server => {
                let asked = p.search.read(cx).text().trim().to_lowercase();
                let rows: Vec<AnyElement> = p.shelf.iter().filter(|b| asked.is_empty() || b.title.to_lowercase().contains(&asked) || b.author.to_lowercase().contains(&asked)).enumerate().map(|(i, b)| {
                    let (book, says) = (b.clone(), [Some(b.author.clone()).filter(|a| !a.is_empty()), b.lasts().map(|d| clock(d as f32, false))].into_iter().flatten().collect::<Vec<_>>().join(" · "));
                    div().id(("audiobook", i)).role(Role::Button).w_full().min_h(px(56.)).flex().items_center().gap_3().cursor_pointer()
                        .child(div().size_9().flex_none().rounded_full().bg(t.base200).flex().items_center().justify_center().child(icon("MdHeadphones", 20., t.text)))
                        .child(div().flex_1().min_w_0().child(div().truncate().font_weight(FontWeight::MEDIUM).child(ui::said(b.title.clone()))).child(div().truncate().text_sm().text_color(t.faint(0.65)).child(says)))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let (library, book) = (this.library.clone(), book.clone());
                            this.prepare("Loading audiobook chapters", false, move || paired::read_streamed(&library, &book), cx);
                        })).into_any_element()
                }).collect();
                let none = rows.is_empty();
                div().child(step(1)).child(head("Choose Audiobook", format!("Pick the Audiobookshelf audiobook to pair with “{}”.", p.title)))
                    .child(ui::input(&p.search, &t).mb_4())
                    .map(|el| if none { el.child(div().py_5().text_center().text_sm().text_color(t.faint(0.65)).child("No matching audiobooks")) } else { el.child(card(rows, &t)) })
                    .child(div().mt_5().flex().child(quiet("Back").on_click(to(Step::Select, cx))))
            }
            Step::Align => {
                let texts = p.chapters.iter().map(|c| (c.id.clone().into(), c.label.clone().into())).collect();
                let audio = sounds.iter().map(|c| (c.id.clone().into(), long(c))).collect();
                let row = |label: &'static str, pick: Div, more: Option<gpui::Stateful<Div>>| div().w_full().min_h(px(64.)).py_3().flex().items_center().justify_between().gap_3().child(div().font_weight(FontWeight::MEDIUM).child(label)).child(div().w(px(300.)).max_w(gpui::relative(0.6)).flex().items_center().gap_1().child(pick.flex_1().min_w_0()).children(more)).into_any_element();
                div().child(step(2)).child(head("Align One Chapter", "Choose one known match. Readest will map the remaining chapters sequentially from it.".into()))
                    .child(card([
                        row("Ebook chapter", self.select("Ebook chapter", &p.one.0, texts, false, cx, |this, id, cx| { this.pairing.iter_mut().for_each(|p| p.one.0 = id.clone()); cx.notify() }), None),
                        row("Audio chapter or track", self.select("Audio chapter or track", &p.one.1, audio, false, cx, |this, id, cx| { this.pairing.iter_mut().for_each(|p| p.one.1 = id.clone()); cx.notify() }), hear(&p.one.1, cx)),
                    ], &t))
                    .child(div().mt_5().flex().justify_between().child(quiet("Back").on_click(to(Step::Select, cx))).child(strong("Continue").on_click(cx.listener(|this, _, _, cx| {
                        if let Some(p) = &mut this.pairing {
                            let texts: Vec<String> = p.chapters.iter().map(|c| c.id.clone()).collect();
                            let audio: Vec<String> = p.new.iter().flat_map(|n| &n.chapters).map(|c| c.id.clone()).collect();
                            p.pairs = paired::sequential(&texts, &audio, (&p.one.0, &p.one.1)).into_iter().map(|p| (p.ebook_chapter_id, p.audio_chapter_id)).collect();
                            (p.step, p.plays) = (Step::Review, None);
                        }
                        cx.notify();
                    }))))
            }
            Step::Review => {
                let mapped = p.chapters.iter().filter(|c| p.pairs.contains_key(&c.id)).count();
                let used: HashSet<&String> = p.pairs.values().collect();
                let (without, unused) = (p.chapters.len() - mapped, sounds.iter().filter(|c| !used.contains(&c.id)).count());
                let options: crate::settings::Options = [("".into(), "No audio".into())].into_iter().chain(sounds.iter().map(|c| (c.id.clone().into(), long(c)))).collect();
                let rows: Vec<AnyElement> = p.chapters.iter().enumerate().map(|(i, c)| {
                    let (id, now) = (c.id.clone(), p.pairs.get(&c.id).cloned().unwrap_or_default());
                    let pick = self.select(format!("Audio for {} {i}", c.label), &now, options.clone(), false, cx, move |this, to, cx| {
                        if let Some(p) = &mut this.pairing {
                            if p.later {
                                let texts: Vec<String> = p.chapters.iter().map(|c| c.id.clone()).collect();
                                let audio: Vec<String> = p.whole().iter().flat_map(|w| &w.chapters).map(|c| c.id.clone()).collect();
                                p.pairs = paired::realigned(std::mem::take(&mut p.pairs), &texts, &audio, &id, &to);
                            } else if to.is_empty() { p.pairs.remove(&id); } else { p.pairs.insert(id.clone(), to); }
                        }
                        cx.notify();
                    });
                    div().id(("pair", i)).w_full().min_h(px(64.)).py_3().flex().items_center().justify_between().gap_3()
                        .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(ui::said(c.label.clone())))
                        .child(div().w(px(300.)).max_w(gpui::relative(0.6)).flex().items_center().gap_1().child(pick.flex_1().min_w_0()).children(hear(&now, cx))).into_any_element()
                }).collect();
                let later = p.later;
                let realign = ui::row("Realign Later Chapters", ui::switch("Realign Later Chapters", later, &t).on_click(cx.listener(move |this, _, _, cx| {
                    this.pairing.iter_mut().for_each(|p| p.later = !later);
                    cx.notify();
                })));
                let back = if p.new.is_some() && !p.adds { Step::Align } else { Step::Summary };
                let save = if p.old.is_some() { "Save Changes" } else { "Pair Audiobook" };
                div().child(step(3)).child(head("Review Chapter Mapping", "Adjust any row, reuse an audio chapter, or leave an ebook chapter without audio.".into()))
                    .when(without + unused > 0, |el| el.child(div().mb_4().px_4().py_3().rounded_lg().bg(t.base200.opacity(0.6)).text_sm().text_color(t.faint(0.7)).child(format!("{mapped} mapped · {without} ebook chapters without audio · {unused} unused audio chapters"))))
                    .child(card([realign], &t)).child(div().mt_1().mb_4().px_4().text_xs().text_color(t.faint(0.6)).child("Each later chapter takes the next track."))
                    .child(card(rows, &t))
                    .child(div().mt_5().flex().justify_between().child(quiet("Back").on_click(to(back, cx)))
                        .child(if mapped == 0 { ui::plate(save, t.faint(0.1), t.faint(0.3), &t).cursor_default() } else { strong(save).on_click(cx.listener(|this, _, _, cx| this.keep_pairing(false, cx))) }))
            }
        };
        let all = div().px_6().pb_6().pt_2()
            .children(p.busy.map(|says| div().mb_4().px_4().py_3().flex().items_center().gap_3().rounded_lg().bg(t.base200.opacity(0.6)).child(ui::spinner(18., t.text, &t)).child(says)))
            .children(p.error.clone().map(|e| div().mb_4().px_4().py_3().rounded_lg().border_1().border_color(t.error().opacity(0.5)).text_color(t.error()).child(e)))
            .child(div().when(p.busy.is_some(), |el| el.opacity(0.5)).child(body));
        let body = ui::tall(640.).flex().flex_col().child(ui::scrolls(div().flex_1(), div().id("pairing").child(all)).pages());
        Some(self.panel(if p.old.is_some() { "Manage Audiobook" } else { "Pair Audiobook" }, 640., body, cx))
    }
}
