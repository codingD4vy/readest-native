//! Word Lens in the app: which hints the open book needs, and its page in Settings (Readest's WordLensPanel.tsx).

use crate::{Readest, dialogs::bytes, glass::Glassy, theme, ui::{self, card, heading}, words};
use gpui::{AnyElement, Context, Div, FontWeight, Role, div, prelude::*, px};
use readest_core::{lens::{self, LEVELS, Marks, Offer}, library::lock, reader::Ask, vocabulary::State};
use std::path::PathBuf;

/// What was last looked for, and what there is.
#[derive(Default)]
pub struct Lens {
    /// The book, its language and that of the hints, whether they may be fetched, and the vocabulary as it was.
    asked: Option<(String, String, String, bool, u64)>,
    offers: Option<Vec<Offer>>,
    asking: bool,
    fetching: bool,
}

/// Those that hints can be in.
fn languages() -> Vec<(&'static str, &'static str)> {
    readest_core::translate::LANGS.to_vec()
}

impl Readest {
    fn lens_root(&self) -> PathBuf {
        lock(&self.library).dir().to_owned()
    }

    /// The language that hints are in: chosen, or the app's.
    pub fn hint_lang(&self) -> String {
        let own = &self.settings.word_lens_hint_lang;
        if own.is_empty() { words::own_tag() } else { own.clone() }
    }

    fn lens_source(&self) -> Option<String> {
        self.reader.as_ref().filter(|r| !r.fixed).and_then(|r| r.languages.first()).map(|l| lens::base(l)).filter(|l| !l.is_empty())
    }

    /// Gets what the open book needs for its hints, once; called as the window is drawn.
    pub fn look_for_hints(&mut self, cx: &mut Context<Self>) {
        if self.sub == Some(crate::settings::Sub::Lens) && self.lens.offers.is_none() && !std::mem::replace(&mut self.lens.asking, true) {
            let root = self.lens_root();
            let work = cx.background_spawn(async move { lens::offers(&root) });
            cx.spawn(async move |this, cx| {
                let offers = work.await;
                let _ = this.update(cx, |this, cx| {
                    this.lens.offers = Some(offers);
                    cx.notify();
                });
            })
            .detach();
        }
        if !self.settings.word_lens_enabled {
            self.lens.asked = None;
            return;
        }
        let Some(source) = self.lens_source().filter(|s| lens::reads(s)) else { return };
        let hash = self.reader.as_ref().map(|r| r.book.hash.clone()).unwrap_or_default();
        let words = lock(&self.library).words.clone();
        let now = Some((hash, source.clone(), lens::base(&self.hint_lang()), self.settings.word_lens_auto_download, lock(&words).version));
        if self.lens.asked == now {
            return;
        }
        let before = std::mem::replace(&mut self.lens.asked, now.clone());
        let mut marks = Marks::default();
        for word in lock(&words).all().values().filter(|w| w.is_here() && lens::base(&w.lang) == source) {
            match word.state {
                State::Learning => _ = marks.learning.insert(word.key.clone(), word.hint.clone()),
                State::Mastered => _ = marks.mastered.insert(word.key.clone()),
                State::None => {}
            }
        }
        if lens::mark(&source, marks) {
            self.reader.as_ref().inspect(|r| r.ask(Ask::Hints));
        }
        // Only the vocabulary is another.
        if before.zip(now).is_some_and(|(a, b)| (a.0, a.1, a.2, a.3) == (b.0, b.1, b.2, b.3)) {
            return;
        }
        self.fetch_hints(self.settings.word_lens_auto_download, false, cx);
    }

    /// Reads the hints for the open book, and fetches them first where that is wanted.
    fn fetch_hints(&mut self, fetches: bool, says: bool, cx: &mut Context<Self>) {
        let (Some(source), target, root) = (self.lens_source(), lens::base(&self.hint_lang()), self.lens_root()) else { return };
        self.lens.fetching = fetches;
        let work = cx.background_spawn(async move {
            let offers = lens::offers(&root);
            let Some(offer) = offers.iter().find(|o| o.source == source && o.target == target).cloned() else { return (offers, Ok(false)) };
            let got = if lens::is_here(&root, &offer) { Ok(()) } else if fetches { lens::download(&root, &offer) } else { return (offers, Ok(false)) };
            (offers, got.and_then(|()| lens::load(&root, &offer)).map(|()| true))
        });
        cx.spawn(async move |this, cx| {
            let (offers, got) = work.await;
            let _ = this.update(cx, |this, cx| {
                (this.lens.offers, this.lens.fetching) = (Some(offers), false);
                match got {
                    Ok(true) => {
                        this.reader.as_ref().inspect(|r| r.ask(Ask::Hints));
                        if says {
                            this.say("Word Lens data downloaded", crate::Said::Done, cx);
                        }
                    }
                    Ok(false) => {}
                    Err(e) => {
                        eprintln!("Word Lens: {e}");
                        this.say("Failed to download Word Lens data", true, cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub fn lens_page(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (self.theme, &self.settings);
        let (on, source) = (s.word_lens_enabled, self.lens_source());
        let offered: Vec<&str> = self.lens.offers.iter().flatten().filter(|o| Some(&o.source) == source.as_ref()).map(|o| &*o.target).collect();
        let mut langs: Vec<_> = languages().into_iter().filter(|l| offered.is_empty() || offered.contains(&&*lens::base(l.0))).map(|l| (l.0.into(), l.1.into())).collect();
        langs.sort_by_key(|l: &(gpui::SharedString, gpui::SharedString)| l.1.to_lowercase());
        langs.insert(0, ("".into(), "Auto".into()));
        let level = (s.word_lens_level.round().clamp(1., 6.)) as usize;
        let slide = div().flex().items_center().gap_2()
            .child(div().w(px(128.)).h_6().child(self.slider("Vocabulary level", (level - 1) as f32 / 5., 0.2, cx, |this, to| this.set(|s| s.word_lens_level = (to * 5.).round() + 1.))))
            .child(div().w_6().flex().justify_end().text_sm().text_color(t.faint(0.7)).child(LEVELS[level - 1]));
        let color = theme::read(&s.word_lens_gloss_color);
        let plain = color.is_some().then(|| ui::plate("Default", t.base200, t.text, &t).on_click(cx.listener(|this, _, _, cx| {
            this.set(|s| s.word_lens_gloss_color.clear());
            cx.notify();
        })));
        let swatch = self.color_adder("hint color", "Hint color", color.unwrap_or(0x808080), cx, |this, color, _| this.set(|s| s.word_lens_gloss_color = crate::color::hex(color)));
        let sizes = crate::settings::options([("0.4", "Small"), ("0.5", "Default"), ("0.65", "Large"), ("0.8", "Extra Large")]);
        let main = [
            self.toggle("Enable Word Lens", on, cx, |s, on| s.word_lens_enabled = on),
            ui::noted("Level", "CEFR level", slide, &t),
            self.choice("Language", &s.word_lens_hint_lang, langs, cx, |s, v| s.word_lens_hint_lang = v),
            self.choice("Hint size", &s.word_lens_gloss_font_size.to_string(), sizes, cx, |s, v| s.word_lens_gloss_font_size = v.parse().unwrap_or(0.5)),
            ui::noted("Hint color", if color.is_some() { s.word_lens_gloss_color.clone() } else { "Default".into() }, div().flex().items_center().gap_2().children(plain).child(swatch), &t),
        ];
        let data = [self.lens_data(source.as_deref(), cx), self.toggle("Auto-download", s.word_lens_auto_download, cx, |s, on| s.word_lens_auto_download = on)];
        div()
            .child(self.trail("Language", "Word Lens", cx))
            .child(self.about("Show a short native-language hint above difficult words. Words above your level get a hint."))
            .child(heading("Word Lens", &t).mt_0()).child(card(main, &t))
            .child(heading("Data", &t)).child(card(data, &t))
    }

    /// The file for the open book: how large it is, and to fetch or delete it.
    fn lens_data(&self, source: Option<&str>, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let says = |text: &'static str| ui::noted("Data pack", text, div(), &t);
        let Some(source) = source else { return says("Open a book to manage its data pack.") };
        let Some(offers) = &self.lens.offers else { return ui::row("Data pack", ui::spinner(18., t.faint(0.6), &t)) };
        let target = lens::base(&self.hint_lang());
        let Some(offer) = offers.iter().find(|o| o.source == source && o.target == target).cloned() else { return says("No data available for this language pair yet.") };
        let (root, size) = (self.lens_root(), bytes(offer.bytes));
        if self.lens.fetching {
            return ui::noted("Data pack", size, ui::spinner(18., t.faint(0.6), &t), &t);
        }
        if lens::is_here(&root, &offer) {
            return ui::noted("Data pack", format!("{} · {size}", words::said("Downloaded")), ui::plate("Delete", t.base200, t.text, &t).on_click(cx.listener(move |this, _, _, cx| {
                lens::delete(&this.lens_root(), &offer);
                this.reader.as_ref().inspect(|r| r.ask(Ask::Hints));
                this.say("Word Lens data removed", false, cx);
                cx.notify();
            })), &t);
        }
        let get = div().id("Download").role(Role::Button).aria_label("Download").flex_none().h_8().px_3().flex().items_center().rounded_lg().capsule().text_sm().font_weight(FontWeight::SEMIBOLD).bg(t.text).text_color(t.base100).cursor_pointer().child("Download")
            .on_click(cx.listener(|this, _, _, cx| {
                this.fetch_hints(true, true, cx);
                cx.notify();
            }));
        ui::noted("Data pack", size, get, &t)
    }
}
