//! Multi-role Narration: a book's characters, each read in a voice of their own (Readest's TTSRolesView.tsx, LyricSpeaker.tsx,
//! saveTTSRoles.ts and useSpeakerSearch.ts).

use crate::{Menu, Readest, aloud::View, dialogs::Dialog, field::{Field, Typed}, glass::Glassy, theme::Theme, ui::{self, Fades, icon}};
use futures::{StreamExt, channel::mpsc};
use gpui::{Context, Div, Entity, FontWeight, Role, SharedString, Subscription, Window, div, prelude::*, px};
use readest_core::{
    library::{id, lock},
    reader::{Aloud, Ask},
    xray::{Entity as Entity_, key},
    speech::{self, roles::{Cast, Character, Known, Offer, Roles, Speech, assign, code, later_than}, speakers::{self, Found, Sum}},
};
use std::{collections::HashMap, path::PathBuf, sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}}};

/// What is seen and done of it in a window.
#[derive(Default)]
pub struct Casting {
    /// What is known of the book's quotes, by its hash.
    known: Option<(String, Known)>,
    /// Who is edited: one of the characters, or someone new.
    one: Character,
    fields: Option<(Entity<Field>, Entity<Field>, [Subscription; 2])>,
    /// What is in the two.
    typed: [String; 2],
    search: Option<Search>,
}

/// An AI that looks for who speaks, in a chapter or in the book.
struct Search {
    book: bool,
    status: SharedString,
    /// Set once it isn't wanted any more; none when it is over.
    stop: Option<Arc<AtomicBool>>,
}

fn one_line(name: &str) -> String {
    name.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A row that leads on, with how things are under its name.
fn leads(title: impl IntoElement, id: impl Into<SharedString>, status: impl Into<SharedString>, own: bool, t: &Theme) -> gpui::Stateful<Div> {
    let (id, status): (SharedString, SharedString) = (id.into(), status.into());
    let under = if own { ui::said(status.clone()).into_any_element() } else { status.clone().into_any_element() };
    div().id(id.clone()).role(Role::Button).aria_label(id).w_full().py(px(14.)).flex().items_center().gap_3().cursor_pointer()
        .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().truncate().child(title)).when(!status.is_empty(), |el| {
            el.child(div().truncate().text_size(px(ui::em(11.9))).line_height(px(ui::em(17.85))).text_color(t.faint(0.65)).child(under))
        }))
        .child(icon("MdChevronRight", 20., t.faint(0.5)))
}

/// What a card is for, under it.
fn about(text: impl Into<SharedString>, t: &Theme) -> Div {
    div().px_4().mt_2().text_size(px(ui::em(11.9))).line_height(px(ui::em(17.85))).text_color(t.faint(0.65)).child(text.into())
}

impl Casting {
    /// What is known of the quotes is read again.
    pub fn forget(&mut self) {
        self.known = None;
    }
}

impl Readest {
    fn book_dir(&self) -> Option<PathBuf> {
        Some(lock(&self.library).dir().join("Books").join(&self.reader.as_ref()?.book.hash))
    }

    fn known(&mut self) -> &mut Known {
        let hash = self.reader.as_ref().map(|r| r.book.hash.clone()).unwrap_or_default();
        if self.casting.known.as_ref().is_none_or(|k| k.0 != hash) {
            self.casting.known = Some((hash, self.book_dir().map(|d| Known::open(&d)).unwrap_or_default()));
        }
        &mut self.casting.known.as_mut().expect("just set").1
    }

    /// Tells who reads the book who speaks in it.
    pub fn tell_cast(&mut self) {
        if self.reader.is_none() {
            return;
        }
        let characters = if self.settings.tts_roles.enabled { self.settings.tts_roles.characters.clone() } else { Vec::new() };
        let known = if characters.is_empty() { Known::default() } else { self.known().clone() };
        self.aloud(Aloud::Cast(Arc::new(Cast { characters, known })));
    }

    fn save_roles(&mut self, change: impl FnOnce(&mut Roles)) {
        let mut roles = self.settings.tts_roles.clone();
        change(&mut roles);
        roles.updated_at = Some(later_than(roles.updated_at));
        self.set(|s| s.tts_roles = roles);
        self.tell_cast();
    }

    fn role_lang(&self) -> String {
        code(&self.listens().map_or_else(|| self.voice_lang(), |h| h.lang.clone()))
    }

    fn role_voice(&self, c: &Character) -> String {
        c.voices.get(&self.role_lang()).map_or("Default", |v| speech::find(v).map_or("Default", |v| v.name().0)).into()
    }

    /// Goes back from a page of the player.
    pub fn listen_back(&mut self, view: View) {
        self.leave_role();
        let to = match view {
            View::Role => View::Roles,
            View::RoleVoice => View::Role,
            View::Roles => View::Voice,
            _ => View::Main,
        };
        self.dialog = Some(Dialog::Listen(to));
    }

    #[cfg(feature = "profiler")]
    pub fn sample_cast(&mut self, one: bool, window: &mut Window, cx: &mut Context<Self>) {
        let someone = |name: &str, alias: &str, gender: &str| Character { id: name.into(), name: name.into(), aliases: vec![alias.into()], gender: Some(gender.into()), ..Default::default() };
        self.save_roles(|r| *r = Roles { enabled: true, characters: vec![someone("Tom", "Mr. Sawyer", "male"), someone("Anna", "Miss Bell", "female")], ..Default::default() });
        if let Some(h) = self.reader.as_mut().and_then(|r| r.listening.heard.as_mut()) {
            let says = |by, quote| Speech { by, paragraph: "sample".into(), quotes: vec![quote] };
            h.told = Arc::new([(h.line, vec![says(Some(0), 0)]), (h.line + 1, vec![says(Some(1), 1), says(None, 2)])].into());
        }
        if one {
            let tom = self.settings.tts_roles.characters[0].clone();
            self.open_role(tom, window, cx);
        }
    }

    pub fn role_name(&self) -> String {
        let name = &self.casting.one.name;
        if name.is_empty() { crate::words::said("Add Character") } else { name.clone() }
    }

    fn open_role(&mut self, one: Character, window: &mut Window, cx: &mut Context<Self>) {
        let mut field = |hint: &'static str, text: String| cx.new(|cx| {
            let mut field = Field::new(hint, cx);
            field.set(text, cx);
            field
        });
        let (name, aliases) = (field("Name", one.name.clone()), field("Also known as", one.aliases.join(", ")));
        let typed = [0, 1].map(|i| cx.subscribe([&name, &aliases][i], move |this, field, typed: &Typed, cx| match typed {
            Typed::Changed => this.casting.typed[i] = field.read(cx).text().to_owned(),
            Typed::Enter => this.save_role(),
            _ => {}
        }));
        self.casting.typed = [one.name.clone(), one.aliases.join(", ")];
        if one.name.is_empty() {
            let focus = gpui::Focusable::focus_handle(name.read(cx), cx);
            focus.focus(window, cx);
        }
        self.casting.one = one;
        self.casting.fields = Some((name, aliases, typed));
        self.dialog = Some(Dialog::Listen(View::Role));
    }

    /// Takes in the names that were typed.
    fn save_role(&mut self) {
        if self.casting.fields.is_none() {
            return;
        }
        let [name, aliases] = &self.casting.typed;
        let mut one = self.casting.one.clone();
        let typed = one_line(name);
        if !typed.is_empty() {
            one.name = typed;
        }
        let mut all: Vec<String> = aliases.split([',', '，', '、', '،', ';', '；']).map(one_line).filter(|a| !a.is_empty() && *a != one.name).collect();
        let mut seen = std::collections::HashSet::new();
        all.retain(|a| seen.insert(a.clone()));
        one.aliases = all;
        if !one.name.is_empty() && one != self.casting.one {
            self.keep_role(one);
        }
    }

    fn keep_role(&mut self, one: Character) {
        self.casting.one = one.clone();
        self.save_roles(|r| match r.characters.iter_mut().find(|c| c.id == one.id) {
            Some(c) => *c = one,
            None => {
                // The first one turns it on.
                r.enabled |= r.characters.is_empty();
                r.characters.push(one);
            }
        });
    }

    /// What was typed isn't lost when its page is left.
    pub fn leave_role(&mut self) {
        self.save_role();
        self.casting.fields = None;
    }

    /// The row in the player's list of voices that leads here.
    pub fn roles_row(&self, cx: &mut Context<Self>) -> Div {
        let roles = &self.settings.tts_roles;
        let names = if roles.enabled { roles.characters.iter().map(|c| &*c.name).collect::<Vec<_>>().join(", ") } else { String::new() };
        ui::card([leads("Multi-role Narration", "Multi-role Narration", names, true, &self.theme).on_click(cx.listener(|this, _, _, cx| {
            this.dialog = Some(Dialog::Listen(View::Roles));
            this.read_xray(cx);
            cx.notify();
        })).into_any_element()], &self.theme)
    }

    fn offers(&self) -> Vec<Offer> {
        let favorites = &self.settings.tts_favorite_voices;
        speech::voices(&self.role_lang()).into_iter().map(|v| Offer {
            id: v.id.into(), gender: v.female.map(|f| if f { "female" } else { "male" }.into()), favorite: favorites.contains(&crate::voices::key(v)),
        }).collect()
    }

    /// Gives those a voice who have none.
    fn assign_voices(&self, characters: &mut [Character], heard: &HashMap<String, usize>) -> bool {
        let lang = self.role_lang();
        let mine = self.listens().map(|h| h.voice).into_iter().chain([speech::voice_for(&lang, None, true)]).collect::<Vec<_>>();
        // When there aren't enough, who is heard most has theirs first.
        let mut order: Vec<usize> = (0..characters.len()).collect();
        order.sort_by_key(|&i| std::cmp::Reverse(heard.get(&characters[i].id).copied().unwrap_or(0)));
        let mut sorted: Vec<Character> = order.iter().map(|&i| characters[i].clone()).collect();
        let changed = assign(&mut sorted, &lang, &self.offers(), &mine);
        order.into_iter().zip(sorted).for_each(|(i, c)| characters[i] = c);
        changed
    }

    pub fn roles_page(&self, cx: &mut Context<Self>) -> Div {
        let (t, roles) = (self.theme, &self.settings.tts_roles);
        let on = roles.enabled;
        let small = |label: &'static str, id: &'static str| ui::plate(label, t.base200, t.text, &t).id(id).aria_label(id).h_8().px_3();
        let switch = ui::row("Multi-role Narration", ui::switch("Multi-role Narration", on, &t).on_click(cx.listener(move |this, _, _, cx| {
            this.save_roles(|r| r.enabled = !on);
            cx.notify();
        })));
        let gives = self.assign_voices(&mut roles.characters.clone(), &HashMap::new()).then(|| {
            let button = small("Assign", "Assign Voices").on_click(cx.listener(|this, _, _, cx| {
                let mut all = this.settings.tts_roles.characters.clone();
                if this.assign_voices(&mut all, &HashMap::new()) {
                    this.save_roles(|r| r.characters = all);
                }
                cx.notify();
            }));
            div().child(ui::card([ui::row("Assign Voices", button)], &t)).child(about("One each for characters without a voice, your favorites first.", &t))
        });
        let cast = (!roles.characters.is_empty()).then(|| {
            let rows = roles.characters.iter().map(|c| {
                let one = c.clone();
                leads(ui::said(c.name.clone()), c.name.clone(), self.role_voice(c), false, &t).on_click(cx.listener(move |this, _, window, cx| {
                    this.open_role(one.clone(), window, cx);
                    cx.notify();
                })).into_any_element()
            });
            div().child(ui::heading("Characters", &t).mt_0()).child(ui::card(rows.collect::<Vec<_>>(), &t))
        });
        let add = div().id("Add Character").role(Role::Button).aria_label("Add Character").w_full().h(px(44.)).flex().flex_none().items_center().justify_center().gap(px(10.)).rounded_lg().capsule().border_1()
            .border_color(if t.eink { t.text } else { t.base200 }).cursor_pointer().hover(move |s| s.border_color(t.base300).bg(t.base300.opacity(0.4))).fades(t)
            .child(div().size_5().rounded_full().flex().items_center().justify_center().bg(t.base200).child(icon("MdAdd", 14., t.faint(0.6)))).child("Add Character")
            .on_click(cx.listener(|this, _, window, cx| {
                this.open_role(Character { id: id(), ..Default::default() }, window, cx);
                cx.notify();
            }));
        div().flex().flex_col().gap_4().pt_1().pb_4()
            .child(div().child(ui::card([switch], &t)).child(about("A quote is read in the voice of the character named next to it. Add everyone who speaks.", &t)))
            .children(gives).children(cast).child(add).children(self.more_from_xray(cx)).children(self.search_card(cx))
    }

    /// Those the book's X-Ray has met who aren't among the characters.
    fn missing(&self) -> Vec<Entity_> {
        let all = self.reader.as_ref().and_then(|r| r.xray.all.clone());
        let same = |e: &Entity_, c: &Character| {
            let (own, other) = (key(&e.name), key(&c.name));
            std::iter::once(&c.name).chain(&c.aliases).any(|n| key(n) == own) || e.aliases.iter().any(|a| key(a) == other)
        };
        all.iter().flat_map(|x| x.entities()).filter(|e| e.kind == "character" && !self.settings.tts_roles.characters.iter().any(|c| same(e, c))).cloned().collect()
    }

    fn more_from_xray(&self, cx: &mut Context<Self>) -> Option<gpui::Stateful<Div>> {
        let t = self.theme;
        if self.missing().is_empty() {
            return None;
        }
        Some(div().id("Add Characters from X-Ray").role(Role::Button).aria_label("Add Characters from X-Ray").w_full().h(px(44.)).flex().flex_none().items_center().justify_center().gap(px(10.)).rounded_lg().capsule().border_1()
            .border_color(if t.eink { t.text } else { t.base200 }).cursor_pointer().hover(move |s| s.border_color(t.base300).bg(t.base300.opacity(0.4))).fades(t)
            .child(icon("LuScanSearch", 16., t.faint(0.6))).child("Add Characters from X-Ray")
            .on_click(cx.listener(|this, _, _, cx| this.add_from_xray(cx))))
    }

    /// Adds them, and gives each a voice: who is mentioned most has theirs first, and an AI is asked who is a woman or a man
    /// where the X-Ray doesn't say.
    fn add_from_xray(&mut self, cx: &mut Context<Self>) {
        let people = self.missing();
        let added: Vec<Character> = people.iter().map(|e| Character { id: id(), name: e.name.clone(), aliases: e.aliases.clone(), gender: e.gender.clone(), ..Default::default() }).collect();
        let who: Vec<String> = added.iter().map(|c| c.id.clone()).collect();
        self.save_roles(|r| {
            r.enabled |= r.characters.is_empty();
            r.characters.extend(added);
        });
        let Some((path, place, hash)) = self.reader.as_ref().map(|r| (r.path.clone(), r.place.clone(), r.book.hash.clone())) else { return };
        let (ais, cast) = (self.xray_ais(), self.settings.tts_roles.characters.clone());
        let unknown: Vec<Entity_> = people.into_iter().filter(|e| e.gender.is_none()).collect();
        let work = crate::integrations::apart(move || {
            let names: Vec<Vec<String>> = cast.iter().map(|c| std::iter::once(&c.name).chain(&c.aliases).cloned().collect()).collect();
            let counts = readest_core::xray::count(&path, &place, &names).unwrap_or_default();
            (readest_core::xray::genders(&ais, &unknown), cast.into_iter().map(|c| c.id).zip(counts).collect::<HashMap<_, _>>())
        });
        cx.spawn(async move |this, cx| {
            let Ok((genders, heard)) = work.await else { return };
            let _ = this.update(cx, |this, cx| {
                if this.reader.as_ref().is_none_or(|r| r.book.hash != hash) {
                    return;
                }
                let mut all = this.settings.tts_roles.characters.clone();
                for c in all.iter_mut().filter(|c| c.gender.is_none()) {
                    c.gender = genders.get(&c.name).cloned();
                }
                // Whoever the reader gave a voice meanwhile keeps it.
                let mut some: Vec<Character> = all.iter().filter(|c| who.contains(&c.id)).cloned().collect();
                this.assign_voices(&mut some, &heard);
                for c in some {
                    if let Some(there) = all.iter_mut().find(|a| a.id == c.id) {
                        *there = c;
                    }
                }
                this.save_roles(|r| r.characters = all);
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    pub fn role_page(&self, cx: &mut Context<Self>) -> Div {
        let (t, one) = (self.theme, &self.casting.one);
        let names = self.casting.fields.as_ref().map(|(name, aliases, _)| {
            div().child(ui::card([ui::row("Name", ui::input(name, &t).w(px(200.))), ui::row("Also known as", ui::input(aliases, &t).w(px(200.)))], &t)).child(about("Separate names with commas", &t))
        });
        let voice = leads("Voice", "Voice", self.role_voice(one), false, &t).on_click(cx.listener(|this, _, window, cx| {
            this.save_role();
            if this.casting.one.name.is_empty() {
                if let Some((name, ..)) = &this.casting.fields {
                    let focus = gpui::Focusable::focus_handle(name.read(cx), cx);
                    focus.focus(window, cx);
                }
                return;
            }
            this.look_at_voices(cx);
            this.dialog = Some(Dialog::Listen(View::RoleVoice));
            cx.notify();
        }));
        let is_kept = self.settings.tts_roles.characters.iter().any(|c| c.id == one.id);
        let delete = is_kept.then(|| div().id("Delete").role(Role::Button).aria_label("Delete").min_h(px(44.)).px_3().flex().items_center().self_center().cursor_pointer().text_sm().text_color(t.error()).child("Delete")
            .on_click(cx.listener(|this, _, _, cx| {
                let id = this.casting.one.id.clone();
                this.casting.fields = None;
                this.save_roles(|r| r.characters.retain(|c| c.id != id));
                this.dialog = Some(Dialog::Listen(View::Roles));
                cx.notify();
            })));
        div().flex().flex_col().gap_4().pt_1().pb_4().children(names).child(ui::card([voice.into_any_element()], &t)).children(delete)
    }

    pub fn role_voices(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (t, lang) = (self.theme, self.role_lang());
        let now = self.casting.one.voices.get(&lang).cloned();
        let take = |this: &mut Self, voice: Option<String>, cx: &mut Context<Self>| {
            let (mut one, lang) = (this.casting.one.clone(), this.role_lang());
            one.assigned.remove(&lang);
            match voice {
                Some(v) => drop(one.voices.insert(lang, v)),
                None => drop(one.voices.remove(&lang)),
            }
            this.keep_role(one);
            this.dialog = Some(Dialog::Listen(View::Role));
            cx.notify();
        };
        let default = div().id("Default").role(Role::Button).aria_label("Default").w_full().min_h(px(56.)).flex().items_center().gap_3().cursor_pointer()
            .child(div().flex_1().child("Default")).when(now.is_none(), |el| el.child(icon("MdCheck", 20., t.text)))
            .on_click(cx.listener(move |this, _, _, cx| take(this, None, cx)));
        div().flex().flex_col().gap_4().pt_1().child(ui::card([default.into_any_element(), self.engine_row(&lang, cx)], &t))
            .child(self.voice_list(&lang, now.as_deref(), window, cx, move |this, v, cx| take(this, Some(v.id.into()), cx)))
    }

    /// Over a sentence in the player: who says it, to pick someone else.
    pub fn tellers(&self, told: &[Speech], line: usize, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        div().w_full().flex().flex_wrap().justify_center().children(told.iter().enumerate().map(|(i, s)| {
            let id = SharedString::from(format!("teller {line} {i}"));
            let name = s.by.and_then(|by| self.settings.tts_roles.characters.get(by)).map(|c| c.name.clone());
            let open = self.menu == Some(Menu::Choice(id.clone()));
            let list = open.then(|| {
                let pick = |name: SharedString, own: bool, by: String, on: bool, cx: &mut Context<Self>| {
                    let said = s.clone();
                    let label = if own { ui::said(name.clone()).into_any_element() } else { name.clone().into_any_element() };
                    div().id(name.clone()).role(Role::MenuItem).aria_label(name).w_full().h_8().px_3().flex().flex_none().items_center().gap_2().rounded_md().cursor_pointer().text_sm().font_weight(FontWeight::NORMAL).text_color(t.text).hover(move |s| s.bg(t.base200))
                        .child(div().w_4().flex_none().when(on, |el| el.child(icon("MdCheck", 16., t.text)))).child(div().truncate().child(label))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.menu = None;
                            this.pick_teller(&said, &by, cx);
                        }))
                };
                let all = self.settings.tts_roles.characters.iter().enumerate().map(|(k, c)| pick(c.name.clone().into(), true, c.id.clone(), s.by == Some(k), cx)).collect::<Vec<_>>();
                let nobody = pick("Reading Voice".into(), false, String::new(), s.by.is_none(), cx);
                let rows = div().id("tellers").max_h(px(288.)).overflow_y_scroll().flex().flex_col().children(all).child(nobody);
                ui::drop_down(gpui::Anchor::TopRight, ui::menu(&t).w(px(200.)).child(rows))
            });
            div().relative().child(div().id(id.clone()).role(Role::ComboBox).aria_label("Change Speaker").relative().my(px(-14.)).h(px(44.)).px_2().flex().items_center().cursor_pointer().text_size(px(11.2)).line_height(px(16.)).font_weight(FontWeight::NORMAL)
                .child(match name { Some(name) => ui::said(name).into_any_element(), None => "Reading Voice".into_any_element() })
                .child(icon("MdArrowDropDown", 16., t.faint(0.7)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.menu = Some(Menu::Choice(id.clone()));
                    cx.notify();
                }))).children(list)
        }))
    }

    fn pick_teller(&mut self, said: &Speech, by: &str, cx: &mut Context<Self>) {
        let Some(section) = self.listens().map(|h| h.section) else { return };
        let dir = self.book_dir();
        let known = self.known();
        known.pick(section, said, by);
        if let Some(Err(e)) = dir.map(|d| known.save(&d)) {
            self.say(e, true, cx);
        }
        self.tell_cast();
        cx.notify();
    }

    fn search_card(&self, cx: &mut Context<Self>) -> Option<Div> {
        let t = self.theme;
        let mut ais = self.settings.ais().filter(|_| self.sync.cloud.is_premium()).peekable();
        let first = ais.peek()?.id.clone();
        let all: crate::settings::Options = ais.map(|a| (a.id.clone().into(), a.name.clone().into())).collect();
        let chosen = Some(self.settings.speaker_translator_id.clone()).filter(|id| all.iter().any(|a| a.0 == *id)).unwrap_or(first);
        let name = all.iter().find(|a| a.0 == chosen).map(|a| a.1.clone()).unwrap_or_default();
        let runs = self.casting.search.as_ref().is_some_and(|s| s.stop.is_some());
        let picks = (all.len() > 1).then(|| ui::row("AI Service", div().w(px(180.)).child(self.select("AI Service", &chosen, all.clone(), false, cx, |this, id, _| this.set(|s| s.speaker_translator_id = id)))));
        let rows = [("Find Speakers in This Chapter", false), ("Find Speakers in the Book", true)].map(|(label, book)| {
            let here = self.casting.search.as_ref().filter(|s| s.book == book);
            let running = here.is_some_and(|s| s.stop.is_some());
            let status = here.map(|s| s.status.clone()).filter(|s| !s.is_empty()).unwrap_or(if book { "Skips chapters already searched".into() } else { SharedString::default() });
            let id = chosen.clone();
            let button = ui::plate(if running { "Cancel" } else { "Find" }, t.base200, t.text, &t).id(label).aria_label(label).h_8().px_3().map(|el| match runs && !running {
                true => el.opacity(0.5).cursor_default(),
                false => el.on_click(cx.listener(move |this, _, _, cx| {
                    match this.casting.search.as_mut().filter(|s| s.stop.is_some()) {
                        Some(s) => {
                            s.stop.take().iter().for_each(|stop| stop.store(true, Relaxed));
                            s.status = SharedString::default();
                        }
                        None => this.find_speakers(&id, book, cx),
                    }
                    cx.notify();
                })),
            });
            ui::noted(label, status, button, &t)
        });
        let says = format!("Adds the people who speak, and finds who says the quotes with no name next to them. Sends the text around those quotes to {name}.");
        Some(div().child(ui::card(picks.into_iter().chain(rows).collect::<Vec<_>>(), &t)).child(about(says, &t)))
    }

    /// Asks the AI, chapter by chapter, and takes in what it finds as it goes.
    fn find_speakers(&mut self, service: &str, book: bool, cx: &mut Context<Self>) {
        let (Some(r), Some(heard)) = (&self.reader, self.listens()) else { return };
        let Some(ai) = self.settings.ais().find(|a| a.id == service).cloned() else { return };
        let sections: Vec<usize> = if book { (0..heard.sections).collect() } else { vec![heard.section] };
        let (asks, title, author, hash) = (r.asks.clone(), r.book.title.clone(), r.book.author.clone(), r.book.hash.clone());
        let stop = Arc::new(AtomicBool::new(false));
        self.casting.search = Some(Search { book, status: SharedString::default(), stop: Some(stop.clone()) });
        /// What the thread tells the window; it goes on once that has answered with the cast there is then.
        enum News {
            Cast(std::sync::mpsc::Sender<Cast>),
            Says(String),
            Found(usize, Found),
            Section(Sum),
            Over(Result<usize, String>),
        }
        let (tell, mut told) = mpsc::unbounded::<News>();
        let ends = stop.clone();
        std::thread::spawn(move || {
            let mut count = 0;
            let mut run = || -> Result<(), String> {
                for (i, &section) in sections.iter().enumerate() {
                    if book {
                        let _ = tell.unbounded_send(News::Says(format!("{i} / {}", sections.len())));
                    }
                    let (to, from) = std::sync::mpsc::channel();
                    let (Ok(()), Ok(text)) = (asks.send(Ask::Aloud(Aloud::Paragraphs(section, to))), from.recv()) else { return Ok(()) };
                    let (to, from) = std::sync::mpsc::channel();
                    let _ = tell.unbounded_send(News::Cast(to));
                    let Ok(cast) = from.recv() else { return Ok(()) };
                    let sum = if book && speakers::is_searched(&text, &cast, section) {
                        Sum { speaking: speakers::speaking(&text, &cast, &cast.known.found(section).unwrap_or_default()), ..Default::default() }
                    } else {
                        speakers::search((&title, &author), &text, &cast, &|system, user| ai.chat(system, user, None), &|found| {
                            !ends.load(Relaxed) && tell.unbounded_send(match found {
                                Found::Goes(..) if book => return true,
                                Found::Goes(done, all) => News::Says(format!("{done} / {all}")),
                                found => News::Found(section, found),
                            }).is_ok()
                        })?
                    };
                    if ends.load(Relaxed) {
                        return Ok(());
                    }
                    count += sum.count;
                    let _ = tell.unbounded_send(News::Section(sum));
                }
                Ok(())
            };
            let over = run().map(|()| count);
            let _ = tell.unbounded_send(News::Over(over));
        });
        cx.spawn(async move |this, cx| {
            while let Some(news) = told.next().await {
                let goes = this.update(cx, |this, cx| {
                    // Another book is open now, or it was stopped.
                    if stop.load(Relaxed) || this.reader.as_ref().is_none_or(|r| r.book.hash != hash) {
                        stop.store(true, Relaxed);
                        return false;
                    }
                    let says = |this: &mut Self, text: String| if let Some(s) = &mut this.casting.search { s.status = text.into() };
                    match news {
                        News::Cast(to) => {
                            let known = this.known().clone();
                            let _ = to.send(Cast { characters: this.settings.tts_roles.characters.clone(), known });
                        }
                        News::Says(text) => says(this, text),
                        News::Found(_, Found::People(new)) => this.save_roles(|r| {
                            r.enabled |= r.characters.is_empty();
                            r.characters.extend(new);
                        }),
                        News::Found(section, Found::Answers(found)) => {
                            let dir = this.book_dir();
                            let known = this.known();
                            known.add(section, found);
                            if let Some(Err(e)) = dir.map(|d| known.save(&d)) {
                                this.say(e, true, cx);
                            }
                            this.tell_cast();
                        }
                        News::Found(..) => {}
                        News::Section(sum) => {
                            let lang = this.role_lang();
                            let mut all = this.settings.tts_roles.characters.clone();
                            for c in &mut all {
                                c.gender = c.gender.take().or_else(|| sum.genders.get(&c.id).cloned());
                            }
                            // Those who speak here and have no voice yet; one the reader chose stays.
                            let mut open: Vec<Character> = all.clone();
                            this.assign_voices(&mut open, &sum.speaking);
                            for (c, given) in all.iter_mut().zip(open) {
                                if sum.speaking.contains_key(&c.id) && !c.voices.contains_key(&lang) {
                                    *c = given;
                                }
                            }
                            if all != this.settings.tts_roles.characters {
                                this.save_roles(|r| r.characters = all);
                            }
                        }
                        News::Over(over) => {
                            let text = match over {
                                Ok(count) => format!("Speakers found: {count}"),
                                Err(e) => e,
                            };
                            says(this, text);
                            this.casting.search.iter_mut().for_each(|s| s.stop = None);
                        }
                    }
                    cx.notify();
                    true
                });
                if !goes.unwrap_or(false) {
                    return;
                }
            }
        }).detach();
    }
}
