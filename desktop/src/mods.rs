//! What Readest can't do: all of it is off until the reader wants it, and what they want stays on this device, as
//! Readest's servers know nothing of it.

use crate::{Readest, motion, reflow::{MATH, NOTES, QUALITY}, settings::{Sub, Tab}, theme::Theme, ui, windows};
use gpui::{AnyElement, App, Context, Div, Window, div, prelude::*, px};
use readest_core::{library::{Settings, lock}, speech::skips::Skips};
use serde::{Deserialize, Serialize};
use std::{cell::Cell, path::Path};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Mods {
    /// The first start is over (`welcome`).
    pub welcomed: bool,
    /// Android can reconstruct a task that the OS evicted in the background.
    pub restore_interrupted_session: bool,
    /// Device defaults for books without their own reflow choices.
    pub reflow: readest_core::pdf::reflow::Options,
    /// How large everything but the book's own text is.
    pub interface_size: f32,
    pub animations: bool,
    pub animation_speed: f32,
    /// The whole window goes over into its new look.
    pub more_animations: bool,
    /// Says what took how long as a book opens.
    pub timing_report: bool,
    pub liquid_glass: bool,
    /// Prefer the system material within the Liquid Glass theme on Apple devices.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    pub true_liquid_glass: bool,
    /// Not both.
    pub material: bool,
    pub material_from: Source,
    /// How lively the colors are that are made of it. It was another name until Android's own became what it is at first.
    #[serde(rename = "materialColors")]
    pub material_style: Style,
    /// The library as Material's expressive apps have it.
    pub material_library: bool,
    /// Icons of the look that is on, instead of Readest's.
    pub look_icons: bool,
    pub glass_bars: bool,
    pub glass_menus: bool,
    pub glass_buttons: bool,
    /// The library's bars float over its books in groups.
    pub glass_library: bool,
    /// How much color there is in it, in percents, and how blurred what is behind menus is.
    pub glass_tint: f32,
    pub glass_blur: f32,
    /// Which of `FEATURES` aren't there, a bit for each; written down by their names.
    #[serde(with = "names")]
    pub hidden: u32,
    /// The sidebar isn't there with a book that has no contents, also if it is pinned.
    pub no_empty_sidebar: bool,
    /// Invert Image In Dark Mode is an option of the open book's menu, and none of the settings.
    pub invert_in_menu: bool,
    pub contents: Contents,
    /// Lines down from each chapter to what is under it, and between one entry and the next.
    pub contents_guides: bool,
    pub contents_borders: bool,
    /// How large their letters are, in percents.
    pub contents_size: f32,
    /// A zoom keeps the middle of the window where it is, and not what is under the pointer or the fingers.
    pub zoom_center: bool,
    /// Zooming stops at 100% on its way past it, until it goes on.
    pub zoom_snaps: bool,
    /// Two fingers that quickly make a page smaller than 100% bring it back to that.
    pub zoom_back: bool,
    pub pan_text: bool,
    pub scrub_bookmarks: bool,
    pub search_group: bool,
    pub hide_empty_details: bool,
    /// Read Aloud leaves out what isn't the text, and which of it.
    pub clean_aloud: bool,
    pub aloud_furniture: bool,
    /// The small numbers that lead to notes, and [12].
    pub aloud_marks: bool,
    pub aloud_brackets: bool,
    pub aloud_notes: bool,
    /// While a book is read aloud its cover stands for the headphones in the bar, with how far it is around it; pulled aside
    /// it skips. And the player has a button that ends it.
    pub cover_button: bool,
    pub cover_place: Place,
    pub cover_ring: bool,
    pub cover_swipes: bool,
    pub player_end: bool,
    pub sleep_fade: bool,
    pub sleep_bookmarks: bool,
    pub tap_aloud: bool,
    /// The bar at the bottom of a phone is lower, and of glass or Material no wider than its buttons.
    pub compact_bar: bool,
    pub center_header: bool,
    pub header_in_bar: bool,
    pub move_header: bool,
    pub move_footer: bool,
    pub reflow_button: bool,
    /// Its button for colors is pulled to other themes, and the one for the progress to other pages; and what that does if held.
    pub color_swipes: bool,
    pub page_swipes: bool,
    pub page_holds: Holds,
}

/// Whose list of contents it is like.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Contents {
    Readest,
    Chrome,
    Firefox,
    /// What the look has: Apple's with Liquid Glass, Google's with Material 3 Expressive.
    Themed,
}

const CONTENTS: [(Contents, &str); 4] = [(Contents::Themed, "Theme"), (Contents::Readest, "Readest"), (Contents::Chrome, "Chrome"), (Contents::Firefox, "Firefox")];

/// What it does to hold the button that was pulled to the next page, or the one before.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Holds {
    Five,
    Ten,
    Chapter,
    /// One page after another, until it is let go of.
    Goes,
}

const HOLDS: [(Holds, &str); 4] = [(Holds::Five, "5 Pages"), (Holds::Ten, "10 Pages"), (Holds::Chapter, "A Chapter"), (Holds::Goes, "Keeps Turning")];

/// Where the cover is while the bars aren't seen.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Place {
    Corner,
    Left,
    Right,
}

const PLACES: [(Place, &str); 3] = [(Place::Corner, "Bottom Right"), (Place::Left, "Middle Left"), (Place::Right, "Middle Right")];

/// Where the colors come from.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Source {
    /// The wallpaper.
    System,
    /// Of the book that is open.
    Cover,
    /// The page of the theme color, or its text or accent.
    Theme,
}

/// How everything looks. Only one at a time.
const LOOKS: [&str; 3] = ["Readest", "Material 3 Expressive", "Liquid Glass"];

/// Android's own ways to make colors of one.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Style {
    Tonal,
    Vibrant,
    Expressive,
    Neutral,
}

const STYLES: [(Style, &str); 4] = [(Style::Tonal, "Tonal"), (Style::Vibrant, "Vibrant"), (Style::Expressive, "Expressive"), (Style::Neutral, "Neutral")];

const SOURCES: [(Source, &str); 3] = [(Source::System, "Wallpaper"), (Source::Cover, "Book Cover"), (Source::Theme, "Theme Color")];

/// Something that can be done without.
pub struct Feature {
    pub name: &'static str,
    note: &'static str,
    /// Its buttons, its lines in menus, and what it is called among the tools of a selection.
    labels: &'static [&'static str],
    /// What its keys do.
    actions: &'static [&'static str],
    tab: Option<Tab>,
}

const fn feature(name: &'static str, note: &'static str, labels: &'static [&'static str], actions: &'static [&'static str], tab: Option<Tab>) -> Feature {
    Feature { name, note, labels, actions, tab }
}

/// New ones at the end or anywhere: what is written down are names.
pub const FEATURES: [Feature; 16] = [
    feature("Read Aloud", "", &["Speak"], &["onToggleTTS", "onTTSPlayPause", "onTTSGoNextSentence", "onTTSGoPreviousSentence", "onTTSGoNextParagraph", "onTTSGoPreviousParagraph", "onTTSHighlightSentence", "onTTSHighlightParagraph", "onReadAloudSelection"], Some(Tab::Voice)),
    feature("Notebook", "", &["Notebook"], &["onToggleNotebook"], None),
    feature("Drawing", "", &["Instant Draw"], &[], None),
    feature("Dictionary", "", &["Dictionary", "Context Dictionary"], &["onDictionarySelection"], None),
    feature("Translate", "", &["Translate"], &["onTranslateSelection"], None),
    feature("Vocabulary", "", &["Vocabulary", "Add to Vocabulary"], &[], None),
    feature("Proofread", "", &["Proofread"], &["onProofreadSelection"], None),
    feature("Speed Reading", "And Paragraph Mode", &["Speed Reading Mode", "Paragraph Mode"], &["onStartRSVP", "onToggleParagraphMode"], None),
    feature("Auto Scroll", "", &["Auto Scroll"], &["onToggleAutoScroll"], None),
    feature("Page Thumbnails", "Off, none are drawn", &["Show Page Thumbnails"], &[], None),
    feature("Reading Statistics", "They are still counted", &["Reading Statistics"], &[], None),
    feature("Sharing", "", &["Share Book", "Share", "Share as QR Code"], &[], None),
    feature("Online Library", "", &["Online Library"], &[], None),
    feature("Integrations", "Those you use go on", &[], &[], Some(Tab::Integrations)),
    feature("Cloud File Transfers", "They go on", &["Cloud File Transfers"], &[], None),
    feature("Goodreads", "", &["Search on Goodreads"], &[], None),
];

fn hides_one(of: impl Fn(&Feature) -> bool) -> bool {
    let hidden = mods().hidden;
    hidden != 0 && FEATURES.iter().enumerate().any(|(i, f)| hidden & 1 << i != 0 && of(f))
}

/// Whether what is called this isn't wanted: a button, a line of a menu.
pub fn hides(label: &str) -> bool {
    hides_one(|f| f.labels.contains(&label))
}

pub fn hides_action(id: &str) -> bool {
    hides_one(|f| f.actions.contains(&id))
}

pub fn hides_tab(tab: Tab) -> bool {
    hides_one(|f| f.tab == Some(tab))
}

mod names {
    use super::FEATURES;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(hidden: &u32, to: S) -> Result<S::Ok, S::Error> {
        FEATURES.iter().enumerate().filter(|(i, _)| hidden & 1 << i != 0).map(|(_, f)| f.name).collect::<Vec<_>>().serialize(to)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<u32, D::Error> {
        let names = Vec::<String>::deserialize(from)?;
        Ok(FEATURES.iter().enumerate().filter(|(_, f)| names.iter().any(|n| n == f.name)).map(|(i, _)| 1 << i).sum())
    }
}

#[test]
fn reflow_shortcut_is_opt_in_even_for_existing_compact_bars() {
    let mut old: Mods = serde_json::from_str(r#"{"compactBar":true,"pageSwipes":true}"#).unwrap();
    assert!(old.compact_bar && old.page_swipes && !old.reflow_button && !old.scrub_bookmarks);
    assert!(!old.search_group && !old.hide_empty_details);
    old.hide_empty_details = true;
    old.search_group = true;
    old.reflow_button = true;
    assert!(serde_json::from_str::<Mods>(&serde_json::to_string(&old).unwrap()).unwrap() == old);
}

#[test]
fn reading_labels_default_to_fading_and_save_independently() {
    let old: Mods = serde_json::from_str("{}").unwrap();
    assert!(!old.move_header && !old.move_footer && !old.center_header && !old.header_in_bar);
    for (move_header, header_in_bar) in [(false, false), (true, false), (false, true)] {
        for move_footer in [false, true] {
            let saved = Mods { move_header, move_footer, header_in_bar, center_header: !move_footer, ..old };
            assert!(serde_json::from_str::<Mods>(&serde_json::to_string(&saved).unwrap()).unwrap() == saved);
        }
    }
}

#[test]
fn hidden_features_are_kept_by_name() {
    let some = Mods { hidden: 1 | 1 << 9, ..Default::default() };
    let text = serde_json::to_string(&some).unwrap();
    assert!(text.contains(r#""hidden":["Read Aloud","Page Thumbnails"]"#), "{text}");
    assert!(serde_json::from_str::<Mods>(&text).unwrap() == some && serde_json::from_str::<Mods>("{}").unwrap() == Mods::default());
    MODS.set(Some(some));
    assert!(hides("Speak") && hides_action("onToggleTTS") && hides_tab(Tab::Voice) && !hides("Notebook"));
}

impl Mods {
    pub fn prefers_system_glass(&self) -> bool {
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        { self.true_liquid_glass }
        #[cfg(not(any(target_os = "macos", target_os = "ios")))]
        { false }
    }
}

#[test]
fn hover_feedback_follows_the_window_theme_and_motion_preferences() {
    use crate::ui::{hover_layer, hover_style};
    use std::time::Duration;
    for dark in [false, true] {
        let t = Theme::new(crate::theme::colors("default", &[]), dark);
        MODS.set(Some(Mods::default()));
        assert!(hover_layer(&t).is_none());
        assert_eq!(hover_style(&t, false), (t.primary.opacity(0.12), Duration::from_millis(200)));
        MODS.set(Some(Mods { liquid_glass: true, ..Default::default() }));
        assert!(hover_layer(&t).is_some());
        assert_eq!(hover_style(&t, true).1, Duration::ZERO);
        assert_eq!(hover_style(&t, false), (t.text.opacity(0.11), Duration::from_millis(170)));
        MODS.set(Some(Mods { material: true, ..Default::default() }));
        let m = t.in_material();
        assert!(hover_layer(&m).is_some());
        assert_eq!(hover_style(&m, false), (m.text.opacity(0.08), Duration::from_millis(150)));
        assert_eq!(hover_style(&m, true), (m.text.opacity(0.08), Duration::ZERO));
        assert_eq!(hover_style(&Theme { eink: true, ..t }, false).1, Duration::ZERO);
    }
    MODS.set(None);
}

#[test]
fn true_liquid_glass_is_an_apple_preference_within_the_theme() {
    let apple = cfg!(any(target_os = "macos", target_os = "ios"));
    assert!(!Mods::default().liquid_glass);
    let old: Mods = serde_json::from_str(r#"{"liquidGlass":true}"#).unwrap();
    assert_eq!(old.prefers_system_glass(), apple);
    let saved: Mods = serde_json::from_str(r#"{"liquidGlass":true,"trueLiquidGlass":false}"#).unwrap();
    let json = serde_json::to_value(saved).unwrap();
    assert_eq!(json.get("trueLiquidGlass").is_some(), apple);
    let restored: Mods = serde_json::from_value(json).unwrap();
    assert!(restored.liquid_glass && !restored.prefers_system_glass());
    let enabled: Mods = serde_json::from_str(r#"{"trueLiquidGlass":true}"#).unwrap();
    assert_eq!(enabled.prefers_system_glass(), apple);
    assert!(!enabled.liquid_glass);

    let theme = Theme::new(crate::theme::colors("", &[]), false);
    let selected = |m| {
        MODS.set(Some(m));
        crate::glass::glass(crate::glass::Kind::Bar, &theme).map(|g| g.system > 0.)
    };
    assert_eq!(selected(old), Some(apple));
    assert_eq!(selected(restored), Some(false));
    assert_eq!(selected(enabled), None);
    MODS.set(None);
}

impl Default for Mods {
    fn default() -> Self {
        Self { welcomed: false, restore_interrupted_session: true, reflow: Default::default(), interface_size: 1., animations: false, animation_speed: 1., more_animations: !readest_core::phone(), timing_report: false, liquid_glass: false,
            #[cfg(any(target_os = "macos", target_os = "ios"))]
            true_liquid_glass: true,
            pan_text: false, scrub_bookmarks: false, search_group: false, hide_empty_details: false,
            material: false, material_from: Source::System, material_style: Style::Tonal, material_library: true, look_icons: true, glass_bars: true, glass_menus: true, glass_buttons: true, glass_library: true, glass_tint: 20., glass_blur: 6., hidden: 0, no_empty_sidebar: false, invert_in_menu: false, contents: Contents::Themed, contents_guides: false, contents_borders: false, contents_size: 100., zoom_center: false, zoom_snaps: false, zoom_back: false, clean_aloud: false, aloud_furniture: true, aloud_marks: true, aloud_brackets: true, aloud_notes: true, cover_button: false, cover_place: Place::Corner, cover_ring: true, cover_swipes: true, player_end: false, sleep_fade: false, sleep_bookmarks: false, tap_aloud: false, compact_bar: false, center_header: false, header_in_bar: false, move_header: false, move_footer: false, reflow_button: false, color_swipes: false, page_swipes: false, page_holds: Holds::Five }
    }
}

const FILE: &str = "mods.json";

thread_local! {
    /// The same for every window; none before it was read.
    static MODS: Cell<Option<Mods>> = const { Cell::new(None) };
    static SAVED: Cell<Option<Mods>> = const { Cell::new(None) };
    static EYES: Cell<(f32, bool)> = const { Cell::new((0., false)) };
}

/// What the reader told the system about contrast and transparency (`device::eyes`), for the looks that go by it.
pub fn eyes() -> (f32, bool) {
    EYES.get()
}

pub fn look_around() {
    if mods().material || mods().liquid_glass {
        EYES.set(crate::device::eyes());
        crate::material::look_around();
    }
}

pub fn mods() -> Mods {
    MODS.get().unwrap_or_default()
}

/// Reads them once, and has a window that opens go by them.
pub fn begin(dir: &Path, window: &mut Window, cx: &mut App) {
    readest_core::pdf::model::configure(dir);
    if MODS.get().is_none() {
        let said = std::fs::read_to_string(dir.join(FILE)).ok();
        MODS.set(Some(said.and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()));
        SAVED.set(MODS.get());
        if mods().animations {
            cx.set_reduce_motion(crate::device::is_still());
        }
        look_around();
    }
    window.set_interface_size(size(), cx);
}

pub(crate) fn size() -> f32 {
    mods().interface_size.clamp(0.7, 1.6)
}

impl Readest {
    pub fn change_mods(&mut self, change: impl FnOnce(&mut Mods), cx: &mut Context<Self>) {
        let mut new = mods();
        change(&mut new);
        if new.animations && !mods().animations {
            cx.set_reduce_motion(crate::device::is_still());
        }
        let turned = new.material && !mods().material || new.liquid_glass && !mods().liquid_glass;
        let scope_changed = new.search_group != mods().search_group;
        MODS.set(Some(new));
        if turned {
            look_around();
        }
        if SAVED.replace(Some(new)) == Some(new) {
            return;
        }
        let file = lock(&self.library).dir().join(FILE);
        let next = file.with_extension("new");
        let text = serde_json::to_string_pretty(&new).unwrap_or_default();
        if let Err(e) = std::fs::write(&next, text).and_then(|_| std::fs::rename(&next, &file)) {
            self.say(e.to_string(), true, cx);
        }
        cx.defer(move |cx| windows::each(cx, |this, window, cx| {
            if scope_changed && this.shelf.is_open() {
                this.shelf.reset_scope();
                this.search_in_books(this.shelf.all.on, window, cx);
            }
            if !mods().pan_text && let Some(r) = this.reader.as_mut().filter(|r| !r.fixed && (r.pinch.is_some() || r.zoom() > 1.)) {
                r.pinch = None;
                r.ask(readest_core::reader::Ask::Zoom(1., None));
            }
            window.set_interface_size(size(), cx);
            this.reader.iter().for_each(|r| r.side.measure());
            cx.notify();
        }));
    }

    pub fn reset_mods(&mut self, cx: &mut Context<Self>) {
        self.change_mods(|m| *m = Mods { welcomed: true, ..Default::default() }, cx);
    }

    fn mod_switch(&self, label: &'static str, note: &'static str, on: bool, cx: &mut Context<Self>, set: fn(&mut Mods, bool)) -> AnyElement {
        ui::noted(label, note, ui::switch(label, on, &self.theme).on_click(cx.listener(move |this, _, _, cx| {
            this.change_mods(|m| set(m, !on), cx);
            cx.notify();
        })), &self.theme)
    }

    /// A slider of whole percents or px, written down once it is let go of.
    fn mod_slider(&self, label: &'static str, now: f32, most: f32, unit: &'static str, cx: &mut Context<Self>, set: fn(&mut Mods, f32)) -> AnyElement {
        let slider = self.slider(label, now / most, 1. / most, cx, move |_, to| {
            let mut new = mods();
            set(&mut new, (to * most).round());
            MODS.set(Some(new));
        });
        ui::row(label, self.kept(format!("{now}{unit}"), slider, cx))
    }

    fn kept(&self, says: String, slider: Div, cx: &mut Context<Self>) -> Div {
        div().flex().items_center().gap_3().child(div().text_color(self.theme.faint(0.65)).child(says)).child(slider)
            // What a slider goes through isn't all written down.
            .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.change_mods(|_| (), cx)))
            .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(|this, _, _, cx| this.change_mods(|_| (), cx)))
    }

    /// Whose glass it is, and what they want said of it.
    fn notice(&self, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (t, open) = (self.theme, window.use_keyed_state("notice", cx, |_, _| false));
        let on = *open.read(cx);
        div().mt_2().px_4().text_xs().text_color(t.faint(0.65))
            .child(div().id("Glass by Morphe").role(gpui::Role::Button).cursor_pointer().hover(|s| s.underline()).child("The look of the glass is from Morphe for YouTube (GPL-3.0). Notice").on_click(move |_, _, cx| open.update(cx, |o, cx| {
                *o = !*o;
                cx.notify();
            })))
            .when(on, |el| el.child(div().mt_2().child(crate::glass::NOTICE)))
    }

    /// The page of what can be done without.
    pub fn features_page(&self, cx: &mut Context<Self>) -> Div {
        let hidden = mods().hidden;
        let rows = FEATURES.iter().enumerate().map(|(i, f)| {
            let on = hidden & 1 << i == 0;
            ui::noted(f.name, f.note, ui::switch(f.name, on, &self.theme).on_click(cx.listener(move |this, _, _, cx| {
                this.change_mods(|m| m.hidden ^= 1 << i, cx);
                cx.notify();
            })), &self.theme)
        }).collect::<Vec<_>>();
        div().child(self.trail("Mods", "Features", cx).mt(gpui::px(-16.)))
            .child(self.about("Turn off what you don't use. Its buttons, menu lines, shortcuts and settings go away; nothing you made with it is lost."))
            .child(ui::card(rows, &self.theme))
    }

    /// What there is, by what one is after: how it looks, how it reads, and what one doesn't need.
    pub fn mods_tab(&self, cx: &mut Context<Self>) -> Div {
        let (t, m) = (&self.theme, mods());
        let percent = (m.interface_size * 100.).round();
        // In steps, as a slider would go away from under the pointer as everything grows.
        let size = self.stepped("Interface Size", div().min_w(px(44.)).mr_3().flex().flex_row_reverse().child("%"), percent, 5., (70., 160.), cx, |this, to, cx| this.change_mods(|m| m.interface_size = to / 100., cx));
        let now = if m.material { LOOKS[1] } else if m.liquid_glass { LOOKS[2] } else { LOOKS[0] };
        let mut looks = vec![ui::row("Look", self.value(true, "Look", now, LOOKS.map(|l| (l.into(), l.into())).to_vec(), cx, |this, name, cx| {
            this.change_mods(|m| {
                (m.material, m.liquid_glass) = (name == LOOKS[1], name == LOOKS[2]);
                // Material's own things move.
                m.animations |= m.material;
            }, cx);
        }))];
        if m.material {
            looks.push(self.leads("Material", format!("{}, {}", named(&STYLES, m.material_style), named(&SOURCES, m.material_from)), cx, Sub::Look));
        } else if m.liquid_glass {
            let detail = if m.prefers_system_glass() { "True Liquid Glass".to_owned() } else { format!("{}% tint, {} px blur", m.glass_tint, m.glass_blur) };
            looks.push(self.leads("Glass", detail, cx, Sub::Look));
        }
        looks.push(self.leads("Motion", if m.animations { "Redux" } else { "Readest" }, cx, Sub::Motion));
        looks.push(ui::noted("Interface Size", "Book text stays the same", size, t));
        let header = if m.header_in_bar { "bar" } else if m.move_header { "move" } else { "fade" };
        let choices = [("fade", "Fade out"), ("move", "Move clear")];
        let mut headers = crate::settings::options(choices);
        headers.push(("bar".into(), "Move into toolbar".into()));
        let reads = [
            self.leads("PDF Reflow", format!("{} · Model and saved pages", named(&QUALITY, m.reflow.quality)), cx, Sub::Reflows),
            self.leads("Read Aloud", if m.clean_aloud { "Player and text filtering" } else { "Player and spoken text" }, cx, Sub::Aloud),
            #[cfg(target_os = "android")]
            self.mod_switch("Restore Interrupted Session", "Resume after Android frees memory", m.restore_interrupted_session, cx, |m, on| m.restore_interrupted_session = on),
            self.mod_switch("Center Header", "Center the chapter title on the page", m.center_header, cx, |m, on| m.center_header = on),
            ui::noted("Header", "When controls appear", self.value(true, "Header", header, headers, cx, |this, value, cx| {
                this.change_mods(|m| {
                    m.header_in_bar = value == "bar";
                    m.move_header = value == "move";
                }, cx);
            }), t),
            ui::noted("Footer", "When controls appear", self.value(true, "Footer", if m.move_footer { "move" } else { "fade" }, crate::settings::options(choices), cx, |this, value, cx| {
                this.change_mods(|m| m.move_footer = value == "move", cx);
            }), t),
        ];
        let navigation = [
            self.mod_switch("Search Within Group", "Show a search button for the open group, author, series or other collection", m.search_group, cx, |m, on| m.search_group = on),
            self.leads("Bottom Bar", if m.reflow_button { "PDF Reflow button enabled" } else { "Layout, buttons and swipes" }, cx, Sub::Bar),
            self.leads("Contents", format!("{} · Sidebar and chapter list", named(&CONTENTS, m.contents)), cx, Sub::Contents),
            self.leads("Zoom", "Pan, center, snap and pinch", cx, Sub::Zoom),
        ];
        let off = m.hidden.count_ones();
        let start = ui::plate("Show", t.text.opacity(0.06), t.text, t).on_click(cx.listener(|this, _, _, cx| this.welcome(cx)));
        let customize = [
            self.leads("Features", if off == 0 { "All shown".to_owned() } else { format!("{off} hidden") }, cx, Sub::Features),
            self.mod_switch("Hide Empty Details in Book Detail View", "Only show fields with values. Edit Metadata still shows all fields.", m.hide_empty_details, cx, |m, on| m.hide_empty_details = on),
            self.mod_switch("Invert Image in View Options", "Move the control to the reader menu", m.invert_in_menu, cx, |m, on| m.invert_in_menu = on),
            ui::noted("Essentials", "Revisit the initial setup", start, t),
        ];
        div()
            .child(ui::heading("Reading", t).mt_0()).child(ui::card(reads, t))
            .child(ui::heading("Navigation", t)).child(ui::card(navigation, t))
            .child(ui::heading("Appearance", t)).child(ui::card(looks, t))
            .child(ui::heading("Customization", t)).child(ui::card(customize, t))
    }

    /// A page that the tab leads to.
    pub fn mods_page(&self, sub: Sub, window: &mut Window, cx: &mut Context<Self>) -> Div {
        let (t, m) = (&self.theme, mods());
        let page = |title: &'static str, cx: &mut Context<Self>| div().child(self.trail("Mods", title, cx).mt(px(-16.)));
        let says = |text: &'static str| div().mt_2().pl_4().text_xs().text_color(t.faint(0.65)).child(text);
        match sub {
            Sub::Look if m.material => {
                let from = self.value(true, "Colors From", named(&SOURCES, m.material_from), SOURCES.map(|s| (s.1.into(), s.1.into())).to_vec(), cx, |this, name, cx| {
                    this.change_mods(|m| m.material_from = SOURCES.iter().find(|s| s.1 == name).map_or(Source::System, |s| s.0), cx);
                });
                let style = self.value(true, "Color Style", named(&STYLES, m.material_style), STYLES.map(|s| (s.1.into(), s.1.into())).to_vec(), cx, |this, name, cx| {
                    this.change_mods(|m| m.material_style = STYLES.iter().find(|s| s.1 == name).map_or(Style::Tonal, |s| s.0), cx);
                });
                page("Material", cx)
                    .child(ui::heading("Colors", t).mt_0())
                    .child(ui::card([ui::row("Colors From", from), ui::noted("Color Style", "Tonal is what Android uses by itself", style, t)], t))
                    .child(ui::heading("Parts", t))
                    .child(ui::card([
                        self.mod_switch("Expressive Library", "Large search bar, import button, round shapes", m.material_library, cx, |m, on| m.material_library = on),
                        self.mod_switch("Google's Icons", "Material Symbols, instead of Readest's", m.look_icons, cx, |m, on| m.look_icons = on),
                    ], t))
            }
            Sub::Look if m.liquid_glass => page("Glass", cx)
                .child(ui::heading("Parts", t).mt_0())
                .child(ui::card([
                    #[cfg(any(target_os = "macos", target_os = "ios"))]
                    self.mod_switch("True Liquid Glass", if !m.true_liquid_glass {
                        "Off · Morphe glass on all panels"
                    } else if eyes().1 || eyes().0 > 0. || t.eink {
                        "On · Transparency limited by accessibility or e-ink settings"
                    } else {
                        "On · Apple’s glass on supported panels, Morphe elsewhere"
                    }, m.true_liquid_glass, cx, |m, on| m.true_liquid_glass = on),
                    self.mod_switch("Glass Library", "Search and buttons float over your books", m.glass_library, cx, |m, on| m.glass_library = on),
                    self.mod_switch("Glass Bars", "They float over the page", m.glass_bars, cx, |m, on| m.glass_bars = on),
                    self.mod_switch("Glass Menus and Dialogs", "", m.glass_menus, cx, |m, on| m.glass_menus = on),
                    self.mod_switch("Glass Buttons", "Round, with switches and sliders like Apple's", m.glass_buttons, cx, |m, on| m.glass_buttons = on),
                    self.mod_switch("Rounded Icons", "Ionicons, which look like Apple's", m.look_icons, cx, |m, on| m.look_icons = on),
                ], t))
                .when(cfg!(target_os = "macos"), |el| el.child(crate::glass::sample(t)))
                .child(ui::heading("Morphe Glass", t))
                .when(m.prefers_system_glass(), |el| el.child(says("The system controls the blur and tint of Apple’s glass. These sliders adjust Morphe glass.")))
                .child(ui::card([
                    self.mod_slider("Glass Tint", m.glass_tint, 60., "%", cx, |m, to| m.glass_tint = to),
                    self.mod_slider("Glass Blur", m.glass_blur, 18., " px", cx, |m, to| m.glass_blur = to),
                ], t))
                .child(self.notice(window, cx)),
            Sub::Motion => {
                // From half as fast to twice, what is usual in the middle.
                let speed = self.slider("Animation Speed", (m.animation_speed.log2() + 1.) / 2., 0.05, cx, |_, to| {
                    let speed = (2f32.powf(to * 2. - 1.) * 100.).round() / 100.;
                    let mut new = mods();
                    new.animation_speed = speed;
                    MODS.set(Some(new));
                });
                let mut rows = vec![self.mod_switch("Animations Redux", "Springy menus, dialogs, panels and books", m.animations, cx, |m, on| m.animations = on)];
                if m.animations {
                    rows.push(ui::row("Animation Speed", self.kept(format!("{:.2}×", m.animation_speed), speed, cx)));
                    rows.push(self.mod_switch("Extended Animations", "Themes, sizes and mods change smoothly", m.more_animations, cx, |m, on| m.more_animations = on));
                }
                page("Motion", cx).child(ui::card(rows, t))
                    .when(m.animations && cx.reduce_motion(), |el| el.child(says("Your system asks apps not to animate, so nothing moves.")))
                    .when(m.animations && t.eink && !cx.reduce_motion(), |el| el.child(says("Nothing moves in E-Ink Mode.")))
                    .when(cfg!(feature = "report"), |el| el.child(ui::card([self.mod_switch("Timing Report", "Open a book, and what took how long is copied, to paste where you report that it lags. Nothing of the book is in it", m.timing_report, cx, |m, on| m.timing_report = on)], t)))
            }
            Sub::Zoom => page("Zoom", cx).child(ui::card([
                self.mod_switch("Pan and Zoom in Books", "Pinch or Ctrl-scroll to zoom, then drag to pan in EPUBs, reflowed PDFs and other books", m.pan_text, cx, |m, on| m.pan_text = on),
                self.mod_switch("Zoom Toward the Center", "Keep the page centered as you zoom", m.zoom_center, cx, |m, on| m.zoom_center = on),
                self.mod_switch("Snap to 100%", "Pause at 100% as you zoom past it", m.zoom_snaps, cx, |m, on| m.zoom_snaps = on),
                self.mod_switch("Quick Pinch to 100%", "Pinch quickly below 100% to fit the page", m.zoom_back, cx, |m, on| m.zoom_back = on),
            ], t)),
            Sub::Contents => page("Contents", cx).child(ui::card([
                self.mod_switch("Hide Empty Sidebar", "For books without contents", m.no_empty_sidebar, cx, |m, on| m.no_empty_sidebar = on),
                ui::noted("Contents Style", "Theme: Apple’s own with Liquid Glass, Google’s own with Material 3 Expressive, or else Readest’s", self.value(true, "Contents Style", named(&CONTENTS, m.contents), CONTENTS.map(|s| (s.1.into(), s.1.into())).to_vec(), cx, |this, name, cx| {
                    this.change_mods(|m| m.contents = CONTENTS.iter().find(|s| s.1 == name).map_or(Contents::Readest, |s| s.0), cx);
                }), t),
                ui::row("Contents Text Size", self.stepped("Contents Text Size", div().min_w(px(44.)).mr_3().flex().flex_row_reverse().child("%"), m.contents_size, 5., (70., 160.), cx, |this, to, cx| this.change_mods(|m| m.contents_size = to, cx))),
                self.mod_switch("Indent Lines", "From a chapter down to what is in it", m.contents_guides, cx, |m, on| m.contents_guides = on),
                self.mod_switch("Lines Between Entries", "", m.contents_borders, cx, |m, on| m.contents_borders = on),
            ], t)),
            Sub::Bar => {
                let mut pulls = vec![
                    self.mod_switch("Bookmarks on the Scrubber", "Show markers, snap to nearby bookmarks and preview their text", m.scrub_bookmarks, cx, |m, on| m.scrub_bookmarks = on),
                    self.mod_switch("PDF Reflow", "Tap to switch. Hold for settings.", m.reflow_button, cx, |m, on| m.reflow_button = on),
                    self.mod_switch("Swipe the Sun for Themes", "Theme, and light or dark", m.color_swipes, cx, |m, on| m.color_swipes = on),
                    self.mod_switch("Swipe the Slider for Pages", "By a page, or more if held", m.page_swipes, cx, |m, on| m.page_swipes = on),
                ];
                if m.page_swipes {
                    pulls.push(ui::row("When Held", self.value(true, "When Held", named(&HOLDS, m.page_holds), HOLDS.map(|s| (s.1.into(), s.1.into())).to_vec(), cx, |this, name, cx| {
                        this.change_mods(|m| m.page_holds = HOLDS.iter().find(|s| s.1 == name).map_or(Holds::Five, |s| s.0), cx);
                    })));
                }
                page("Bottom Bar", cx)
                    .child(ui::card([self.mod_switch("Compact Bottom Bar", "Its buttons stand closer together", m.compact_bar, cx, |m, on| m.compact_bar = on)], t))
                    .child(ui::heading("Buttons", t)).child(ui::card(pulls, t)).child(says("The bar under the page on a phone, or in a narrow window. Pull the sun left or right for another theme, and up or down for light, dark or auto. Pull the slider left or right for another page, and hold it there to go further."))
            }
            Sub::Aloud => {
                let clean = self.mod_switch("Clean Read Aloud", "Whole sentences, from page to page", m.clean_aloud, cx, |m, on| m.clean_aloud = on);
                let mut player = vec![self.mod_switch("Cover as the Player", "The book’s cover, over the page and in the bottom bar, instead of the card. Tap it for the player; hold it, then tap the button or swipe up, to stop", m.cover_button, cx, |m, on| m.cover_button = on)];
                if m.cover_button {
                    player.push(ui::row("Place of the Cover", self.value(true, "Place of the Cover", named(&PLACES, m.cover_place), PLACES.map(|s| (s.1.into(), s.1.into())).to_vec(), cx, |this, name, cx| {
                        this.change_mods(|m| m.cover_place = PLACES.iter().find(|s| s.1 == name).map_or(Place::Corner, |s| s.0), cx);
                    })));
                    player.push(self.mod_switch("Progress Ring", "How far the chapter is, around the cover", m.cover_ring, cx, |m, on| m.cover_ring = on));
                    player.push(self.mod_switch("Swipe to Skip or Pause", "Left or right by a sentence, held there by a paragraph; down to pause or play", m.cover_swipes, cx, |m, on| m.cover_swipes = on));
                }
                player.push(self.mod_switch("Stop Button in the Player", "", m.player_end, cx, |m, on| m.player_end = on));
                player.push(self.mod_switch("Double Tap to Read Aloud", "Start or move playback at a word. Replaces double-tap selection on text.", m.tap_aloud, cx, |m, on| m.tap_aloud = on));
                player.push(ui::row("Paragraph Pause (seconds)", self.stepped("Paragraph Pause", div(), self.settings.tts_paragraph_gap, 0.1, (0., 5.), cx, |this, seconds, _| this.set_paragraph_gap(seconds))));
                let page = page("Read Aloud", cx).child(ui::card(player, t)).child(ui::heading("Text", t)).child(ui::card([clean], t)).child(says("It counts from the next time you start it."));
                if !m.clean_aloud {
                    return page;
                }
                page.child(ui::heading("Skip", t)).child(ui::card([
                    self.mod_switch("Page Numbers and Headers", "Author and chapter over each page, too", m.aloud_furniture, cx, |m, on| m.aloud_furniture = on),
                    self.mod_switch("Small Note Numbers", "The raised ones that lead to notes", m.aloud_marks, cx, |m, on| m.aloud_marks = on),
                    self.mod_switch("Numbers in Brackets", "[12], where it is as large as the text", m.aloud_brackets, cx, |m, on| m.aloud_brackets = on),
                    self.mod_switch("Footnotes", "", m.aloud_notes, cx, |m, on| m.aloud_notes = on),
                ], t))
            }
            Sub::Reflows => {
                let reflow = [
                    ui::row("Quality", self.value(true, "Reflow Quality", named(&QUALITY, m.reflow.quality), QUALITY.map(|s| (s.1.into(), s.1.into())).to_vec(), cx, |this, name, cx| {
                        if let Some((quality, _)) = QUALITY.iter().find(|s| s.1 == name) {
                            this.change_mods(|m| m.reflow.quality = *quality, cx);
                        }
                    })),
                    ui::row("Math", self.value(true, "Reflow Math", named(&MATH, m.reflow.math), MATH.map(|s| (s.1.into(), s.1.into())).to_vec(), cx, |this, name, cx| {
                        if let Some((math, _)) = MATH.iter().find(|s| s.1 == name) {
                            this.change_mods(|m| m.reflow.math = *math, cx);
                        }
                    })),
                    ui::row("Footnotes", self.value(true, "Reflow Footnotes", named(&NOTES, m.reflow.notes), NOTES.map(|s| (s.1.into(), s.1.into())).to_vec(), cx, |this, name, cx| {
                        if let Some((notes, _)) = NOTES.iter().find(|s| s.1 == name) {
                            this.change_mods(|m| m.reflow.notes = *notes, cx);
                        }
                    })),
                ];
                page("PDF Reflow", cx)
                    .child(ui::heading("Defaults", t).mt_0()).child(ui::card(reflow, t))
                    .child(says("Applies to PDFs without their own settings."))
                    .child(self.render_reflows(cx))
            }
            Sub::Features => self.features_page(cx),
            // Of a look that isn't on any more.
            _ => self.mods_tab(cx),
        }
    }
}

/// What one of some choices is called.
fn named<T: Copy + PartialEq>(all: &[(T, &'static str)], now: T) -> &'static str {
    all.iter().find(|a| a.0 == now).map_or("", |a| a.1)
}

/// What isn't read aloud.
pub fn skips() -> Skips {
    let m = mods();
    if m.clean_aloud { Skips { furniture: m.aloud_furniture, marks: m.aloud_marks, brackets: Some(m.aloud_brackets), notes: m.aloud_notes } } else { Skips::default() }
}

/// Whether things are to move as they do in here, and how fast.
pub fn moves(eink: bool, cx: &App) -> Option<f32> {
    let m = mods();
    (m.animations && !eink && !cx.reduce_motion()).then_some(m.animation_speed.clamp(0.02, 4.))
}

/// What the whole window looks different by: its colors, and what is of mods in it but for what a slider sets.
#[derive(Clone, PartialEq)]
pub struct Look(Theme, Mods, Option<String>, [bool; 2]);

/// Whether it looks different now, and is to go over into that.
pub fn differs(was: &mut Option<Look>, t: &Theme, s: &Settings, reading: bool) -> bool {
    let m = Mods { welcomed: true, glass_tint: 0., glass_blur: 0., animation_speed: 1., more_animations: true, timing_report: false, ..mods() };
    let behind = if reading { Some(s.background_texture_id.clone()) } else { s.library_background_texture_id.clone() };
    let now = Look(Theme { boxes: 1., ..*t }, m, behind, [s.show_pagination_buttons, s.show_footer]);
    let differs = was.replace(now.clone()).is_some_and(|was| was != now);
    // A whole-window dissolve flattens the scene, tearing down UIKit panels
    // until the last frame. Keep live glass in place and recolor it directly.
    #[cfg(target_os = "ios")]
    if differs {
        unsafe extern "C" { fn readest_glass_visible() -> bool; }
        if unsafe { readest_glass_visible() } {
            return false;
        }
    }
    differs && mods().more_animations && motion::redux().is_some() && !motion::still()
}

/// Tells the clock that things go by.
pub fn tick(eink: bool, still: bool, cx: &App) {
    motion::go_by(moves(eink, cx), still);
    motion::express(mods().material && motion::redux().is_some());
}
