//! Which key does what: Readest's shortcuts (helpers/shortcuts.ts), and those the reader chose instead.

use crate::{
    glass::Glassy, mods::hides_action,
    Menu, Readest,
    dialogs::Dialog,
    settings::{Sub, Tab},
    ui::{self, Fades, card, heading, icon},
};
use readest_core::library::KeyBinding;
use gpui::{AnyElement, Context, Div, FontWeight, KeyDownEvent, Keystroke, MouseButton, MouseDownEvent, NavigationDirection, Role, Window, div, prelude::*, px};
use std::{collections::BTreeMap, time::{Duration, Instant}};

/// One of the things keys do.
pub struct Action {
    pub id: &'static str,
    keys: &'static [&'static str],
    label: &'static str,
    section: &'static str,
}

const fn action(id: &'static str, keys: &'static [&'static str], label: &'static str, section: &'static str) -> Action {
    Action { id, keys, label, section }
}

const SECTIONS: [&str; 7] = ["General", "Navigation", "Text to Speech", "Selection", "Zoom", "Window", "Notes"];

/// In the order they are asked: the first that has something to do does it.
pub const ACTIONS: [Action; 62] = [
    action("onSwitchSideBar", &["ctrl+Tab", "alt+Tab"], "Switch Sidebar Tab", "General"),
    action("onToggleSideBar", &["s"], "Toggle Sidebar", "General"),
    action("onOpenTableOfContents", &[], "Toggle Table of Contents", "General"),
    action("onToggleNotebook", &["n"], "Toggle Notebook", "General"),
    action("onShowSearchBar", &["ctrl+f"], "Search in Book", "General"),
    action("onToggleScrollMode", &["shift+j"], "Toggle Scroll Mode", "General"),
    action("onToggleSelectMode", &["shift+s"], "Toggle Select Mode", "General"),
    action("onToggleBookmark", &["ctrl+b"], "Toggle Bookmark", "General"),
    action("onToggleTTS", &["t"], "Toggle Text to Speech", "Text to Speech"),
    action("onTTSPlayPause", &[" "], "Play / Pause TTS", "Text to Speech"),
    action("onTTSGoNextSentence", &["ctrl+]"], "Next Sentence", "Text to Speech"),
    action("onTTSGoPreviousSentence", &["ctrl+["], "Previous Sentence", "Text to Speech"),
    action("onTTSGoNextParagraph", &["ctrl+shift+}"], "Next Paragraph", "Text to Speech"),
    action("onTTSGoPreviousParagraph", &["ctrl+shift+{"], "Previous Paragraph", "Text to Speech"),
    action("onTTSHighlightSentence", &["shift+m"], "Highlight Current Sentence", "Text to Speech"),
    action("onTTSHighlightParagraph", &[], "Highlight Current Paragraph", "Text to Speech"),
    action("onToggleParagraphMode", &["shift+p"], "Toggle Paragraph Mode", "General"),
    action("onToggleAutoScroll", &["shift+a"], "Toggle Auto Scroll", "General"),
    action("onStartRSVP", &["shift+v"], "Speed Reading Mode", "General"),
    action("onToggleEmbeddedTranslation", &["shift+t"], "Show / Hide Embedded Translation", "General"),
    action("onIncreaseTranslationOpacity", &["alt+shift+ArrowUp"], "Increase Translation Opacity", "General"),
    action("onDecreaseTranslationOpacity", &["alt+shift+ArrowDown"], "Decrease Translation Opacity", "General"),
    action("onToggleToolbar", &["Enter"], "Toggle Toolbar", "General"),
    action("onHighlightSelection", &["ctrl+h"], "Highlight Selection", "Selection"),
    action("onUnderlineSelection", &["ctrl+u"], "Underline Selection", "Selection"),
    action("onAnnotateSelection", &["ctrl+n"], "Annotate Selection", "Selection"),
    action("onSearchSelection", &["ctrl+f"], "Search Selection", "Selection"),
    action("onCopySelection", &["ctrl+c", "y"], "Copy Selection", "Selection"),
    action("onTranslateSelection", &["ctrl+t"], "Translate Selection", "Selection"),
    action("onDictionarySelection", &["ctrl+d"], "Dictionary Lookup", "Selection"),
    action("onReadAloudSelection", &["ctrl+r"], "Read Aloud Selection", "Selection"),
    action("onProofreadSelection", &["ctrl+p", "alt+p"], "Proofread Selection", "Selection"),
    action("onAdjustTextSelection", &["shift+ArrowLeft", "shift+ArrowRight", "ctrl+shift+ArrowLeft", "ctrl+shift+ArrowRight"], "Adjust Text Selection", "Selection"),
    action("onVimFind", &["/"], "Find on Page", "Selection"),
    action("onVimNextMatch", &["n"], "Next Match", "Selection"),
    action("onVimPrevMatch", &["shift+n"], "Previous Match", "Selection"),
    action("onVimExtendSelection", &["h", "l", "w", "b", "e", "j", "k", "0", "shift+$", "shift+(", "shift+)", "shift+{", "shift+}", "o"], "Extend Selection", "Selection"),
    action("onOpenFontLayoutSettings", &["shift+f", "ctrl+,"], "Open Settings", "General"),
    action("onOpenCommandPalette", &["ctrl+shift+p", "cmd+shift+p"], "Open Command Palette", "General"),
    action("onOpenShortcutsHelp", &["shift+?"], "Show Keyboard Shortcuts", "General"),
    action("onOpenBooks", &["ctrl+o"], "Open Books", "General"),
    action("onReloadPage", &["shift+r"], "Reload Page", "General"),
    action("onToggleFullscreen", &["F11"], "Toggle Fullscreen", "Window"),
    action("onCloseWindow", &["ctrl+w"], "Close Window", "Window"),
    action("onQuitApp", &["ctrl+q"], "Quit App", "Window"),
    action("onGoLeft", &["ArrowLeft", "h", "shift+ "], "Go Left / Previous Page", "Navigation"),
    action("onGoRight", &["ArrowRight", "l", " "], "Go Right / Next Page", "Navigation"),
    action("onGoUp", &["ArrowUp", "k"], "Go Up", "Navigation"),
    action("onGoDown", &["ArrowDown", "j"], "Go Down", "Navigation"),
    action("onGoNext", &["shift+ArrowRight", "shift+ArrowDown", "PageDown"], "Next Page", "Navigation"),
    action("onGoPrev", &["shift+k", "shift+ArrowLeft", "shift+ArrowUp", "PageUp"], "Previous Page", "Navigation"),
    action("onGoPrevSection", &["alt+ArrowLeft", "alt+ArrowUp"], "Previous Chapter", "Navigation"),
    action("onGoNextSection", &["alt+ArrowRight", "alt+ArrowDown"], "Next Chapter", "Navigation"),
    action("onGoHalfPageDown", &["d"], "Scroll Half Page Down", "Navigation"),
    action("onGoHalfPageUp", &["u"], "Scroll Half Page Up", "Navigation"),
    action("onGoBookStart", &["Home"], "Start of Book", "Navigation"),
    action("onGoBookEnd", &["End"], "End of Book", "Navigation"),
    action("onGoBack", &["shift+h"], "Go Back", "Navigation"),
    action("onGoForward", &["shift+l"], "Go Forward", "Navigation"),
    action("onZoomIn", &["ctrl+=", "shift+="], "Zoom In", "Zoom"),
    action("onZoomOut", &["ctrl+-", "shift+-"], "Zoom Out", "Zoom"),
    action("onResetZoom", &["ctrl+0"], "Reset Zoom", "Zoom"),
];

/// Escape does what it does everywhere, whatever else is chosen.
pub const ESCAPE: &str = "Escape";

/// Names of keys as browsers have them, and as GPUI does.
const NAMES: [(&str, &str); 15] = [
    ("ArrowLeft", "left"), ("ArrowRight", "right"), ("ArrowUp", "up"), ("ArrowDown", "down"), (" ", "space"), ("PageUp", "pageup"), ("PageDown", "pagedown"),
    ("Escape", "escape"), ("Enter", "enter"), ("Tab", "tab"), ("Home", "home"), ("End", "end"), ("Backspace", "backspace"), ("Delete", "delete"), ("Insert", "insert"),
];

/// The same for a shortcut however it is written: `shift+=` is `+`, as that is what the keyboard says.
fn plain(shortcut: &str) -> String {
    let lower = shortcut.to_lowercase();
    // The last may be a plus itself.
    let (before, key) = match lower.strip_suffix("++") {
        Some(before) => (before.to_owned() + "+", "+"),
        None => lower.rfind('+').filter(|&i| i + 1 < lower.len()).map_or((String::new(), &*lower), |i| (lower[..=i].to_owned(), &lower[i + 1..])),
    };
    let has = |m: &str| before.split('+').any(|b| b == m);
    let (ctrl, alt, meta) = (has("ctrl"), has("alt") || has("opt"), has("meta") || has("cmd"));
    let mut shift = has("shift");
    let mut key = NAMES.iter().find(|n| n.0.to_lowercase() == key).map_or(key, |n| n.1);
    if shift {
        key = match key { "=" => "+", "-" => "_", k => k };
    }
    let mut letters = key.chars();
    // On a sign the shift is what makes it that sign.
    if let (Some(c), None) = (letters.next(), letters.next())
        && c.to_lowercase().eq(c.to_uppercase())
    {
        shift = false;
    }
    let key = if key == "plus" { "+" } else { key };
    [(ctrl, "ctrl+"), (alt, "alt+"), (shift, "shift+"), (meta, "meta+")].iter().filter(|m| m.0).map(|m| m.1).collect::<String>() + key
}

/// What was pressed, as Readest writes it. None for a modifier alone.
fn written(k: &Keystroke) -> Option<String> {
    if k.key.is_empty() || ["shift", "control", "alt", "platform", "function", "capslock"].contains(&&*k.key) {
        return None;
    }
    let key = NAMES.iter().find(|n| n.1 == k.key).map_or_else(|| if k.key.len() > 1 { k.key.to_uppercase() } else { k.key.clone() }, |n| n.0.to_owned());
    let m = k.modifiers;
    let key = if key == "+" { "plus".into() } else { key };
    Some([(m.control, "ctrl+"), (m.alt, "alt+"), (m.shift, "shift+"), (m.platform, "meta+")].iter().filter(|m| m.0).map(|m| m.1).collect::<String>() + &key)
}

/// What a page turner's keys can do, by Readest's names.
pub const TURNS: [(&str, &str); 4] = [("pagePrev", "Previous Page"), ("pageNext", "Next Page"), ("sectionPrev", "Previous Section"), ("sectionNext", "Next Section")];

/// What was pressed, as Readest keeps it for a page turner. None for a modifier alone.
// ponytail: Readest takes a modifier alone, too; GPUI doesn't tell of it here.
fn binding(k: &Keystroke) -> Option<KeyBinding> {
    const SIGNS: [(&str, &str); 21] = [
        ("-_", "Minus"), ("=+", "Equal"), ("[{", "BracketLeft"), ("]}", "BracketRight"), ("\\|", "Backslash"), (";:", "Semicolon"), ("'\"", "Quote"), ("`~", "Backquote"), (",<", "Comma"), (".>", "Period"), ("/?", "Slash"),
        ("1!", "Digit1"), ("2@", "Digit2"), ("3#", "Digit3"), ("4$", "Digit4"), ("5%", "Digit5"), ("6^", "Digit6"), ("7&", "Digit7"), ("8*", "Digit8"), ("9(", "Digit9"), ("0)", "Digit0"),
    ];
    const OTHERS: [(&str, &str, &str); 11] = [
        ("space", "Space", "Space"), ("left", "ArrowLeft", "Arrow Left"), ("right", "ArrowRight", "Arrow Right"), ("up", "ArrowUp", "Arrow Up"), ("down", "ArrowDown", "Arrow Down"), ("pageup", "PageUp", "Page Up"), ("pagedown", "PageDown", "Page Down"), ("enter", "Enter", "Enter"),
        ("xf86audionext", "MediaTrackNext", "Media Next"), ("xf86audioprev", "MediaTrackPrevious", "Media Previous"), ("xf86audioplay", "MediaPlayPause", "Media Play/Pause"),
    ];
    written(k)?;
    let key = &*k.key;
    let (id, label) = if let Some(o) = OTHERS.iter().find(|o| o.0 == key) {
        (o.1.to_owned(), o.2.to_owned())
    } else if key.chars().count() == 1 {
        let id = SIGNS.iter().find(|s| s.0.contains(key)).map_or_else(|| format!("Key{}", key.to_uppercase()), |s| s.1.to_owned());
        (id, key.to_uppercase())
    } else {
        let id = NAMES.iter().find(|n| n.1 == key).map_or_else(|| key.to_uppercase(), |n| n.0.to_owned());
        (id.clone(), id)
    };
    let m = k.modifiers;
    Some(KeyBinding { source: "dom".into(), id, label, ctrl_key: m.control, alt_key: m.alt, shift_key: m.shift, meta_key: m.platform })
}

/// For the reader's eyes: `Ctrl+Shift+→`.
fn shown(shortcut: &str) -> String {
    let (before, key) = shortcut.strip_suffix("++").map(|b| (format!("{b}+"), "+")).unwrap_or_else(|| {
        shortcut.rfind('+').filter(|&i| i + 1 < shortcut.len()).map_or((String::new(), shortcut), |i| (shortcut[..=i].to_owned(), &shortcut[i + 1..]))
    });
    let key = match key.to_lowercase().as_str() {
        "arrowleft" => "←".into(),
        "arrowright" => "→".into(),
        "arrowup" => "↑".into(),
        "arrowdown" => "↓".into(),
        "escape" => "Esc".into(),
        "pagedown" => "PgDn".into(),
        "pageup" => "PgUp".into(),
        " " => "Space".into(),
        "plus" => "+".into(),
        "mousex1" => "Mouse X1".into(),
        "mousex2" => "Mouse X2".into(),
        k if k.len() == 1 => k.to_uppercase(),
        _ => key.to_owned(),
    };
    let name = |m: &str| match m { "ctrl" => "Ctrl", "alt" | "opt" => "Alt", "shift" => "Shift", _ => "Win" };
    before.split('+').filter(|m| !m.is_empty()).map(|m| name(&m.to_lowercase()).to_owned() + "+").collect::<String>() + &key
}

pub type Chosen = BTreeMap<String, Vec<String>>;

fn keys_of(a: &Action, chosen: &Chosen) -> Vec<String> {
    chosen.get(a.id).cloned().unwrap_or_else(|| a.keys.iter().map(|&k| k.to_owned()).collect())
}

/// What a pressed key is for, in the order to ask.
pub fn found(pressed: &str, chosen: &Chosen) -> Vec<&'static str> {
    let pressed = plain(pressed);
    let mut all: Vec<_> = ACTIONS.iter().filter(|a| !hides_action(a.id) && keys_of(a, chosen).iter().any(|k| plain(k) == pressed)).map(|a| a.id).collect();
    // Vim's have something to do only while it finds, and then the others wait.
    all.sort_by_key(|id| !id.starts_with("onVim"));
    all
}

/// Others that have this key, too.
fn conflicts(id: &str, key: &str, chosen: &Chosen) -> Vec<&'static Action> {
    ACTIONS.iter().filter(|a| a.id != id && keys_of(a, chosen).iter().any(|k| plain(k) == plain(key))).collect()
}

/// Gives a key to an action, and takes it from the others; in place of another, or besides them.
fn bind(chosen: &mut Chosen, id: &str, key: &str, instead: Option<&str>) {
    for other in conflicts(id, key, chosen) {
        let left = keys_of(other, chosen).into_iter().filter(|k| plain(k) != plain(key)).collect();
        chosen.insert(other.id.into(), left);
    }
    let Some(a) = ACTIONS.iter().find(|a| a.id == id) else { return };
    let mut keys = keys_of(a, chosen);
    match instead.and_then(|i| keys.iter().position(|k| k == i)) {
        Some(at) => keys[at] = key.into(),
        None => keys.push(key.into()),
    }
    let mut seen = Vec::new();
    keys.retain(|k| {
        let new = !seen.contains(&plain(k));
        seen.push(plain(k));
        new
    });
    chosen.insert(id.into(), keys);
    tidy(chosen);
}

/// Only what isn't as it was at first is kept.
fn tidy(chosen: &mut Chosen) {
    chosen.retain(|id, keys| ACTIONS.iter().find(|a| a.id == id).is_none_or(|a| a.keys != keys.as_slice()));
}

fn reset(chosen: &mut Chosen, id: &str) {
    let Some(a) = ACTIONS.iter().find(|a| a.id == id) else { return };
    chosen.remove(id);
    // Those it had at first come back to it, but from an action that has them at first, too.
    for other in ACTIONS.iter().filter(|o| o.id != id) {
        if let Some(keys) = chosen.get_mut(other.id) {
            keys.retain(|k| !a.keys.iter().any(|d| plain(d) == plain(k)) || other.keys.iter().any(|d| plain(d) == plain(k)));
        }
    }
    tidy(chosen);
}

/// A key is waited for: for which action, and instead of which.
pub struct Learning {
    pub id: &'static str,
    instead: Option<String>,
    since: Instant,
    /// One that others have.
    asks: Option<String>,
}

impl Readest {
    pub fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let pressed = written(&event.keystroke);
        if pressed.as_deref().is_some_and(|p| found(p, &self.settings.custom_shortcuts).contains(&"onQuitApp")) && self.learning.is_none() {
            return cx.quit();
        }
        if self.pin_key(event, window, cx) {
            return;
        }
        if let Some(l) = &self.learning {
            if TURNS.iter().any(|t| t.0 == l.id) {
                if let Some(key) = binding(&event.keystroke).filter(|_| !event.is_held) {
                    self.learn_turner(&key);
                }
                cx.stop_propagation();
                return cx.notify();
            }
            if !event.is_held && l.asks.is_none() {
                match pressed {
                    Some(p) if p == ESCAPE => self.learning = None,
                    Some(p) => self.learn(p),
                    None => {}
                }
            } else if pressed.as_deref() == Some(ESCAPE) {
                self.learning = None;
            }
            return cx.notify();
        }
        // A phone's Back. What nobody takes leaves the app, as the system has it.
        if crate::phone() && pressed.as_deref() == Some(ESCAPE) {
            if self.leaves(window, cx) {
            } else if self.reader.is_some() {
                self.close_book();
            } else {
                return;
            }
            cx.stop_propagation();
            return cx.notify();
        }
        if self.palette_key(pressed.as_deref().unwrap_or_default(), cx) || self.turner_key(event, window) {
            cx.stop_propagation();
            return cx.notify();
        }
        self.act_on(pressed.unwrap_or_default(), Some(event), window, cx);
    }

    /// The key that is waited for, for the page turner. False if none is.
    pub fn learn_turner(&mut self, key: &KeyBinding) -> bool {
        let Some(id) = self.learning.as_ref().map(|l| l.id).filter(|id| TURNS.iter().any(|t| t.0 == *id)) else { return false };
        self.learning = None;
        self.set(|s| {
            // It does only one thing.
            s.hardware_page_turner.bindings.values_mut().filter(|b| b.as_ref().is_some_and(|b| b.same(key))).for_each(|b| *b = None);
            s.hardware_page_turner.bindings.insert(id.into(), Some(key.clone()));
        });
        true
    }

    fn turner_key(&mut self, event: &KeyDownEvent, window: &mut Window) -> bool {
        binding(&event.keystroke).is_some_and(|key| self.turn_by(&key, event.is_held, window))
    }

    /// A key of a page turner. Held down it turns no more, but it does nothing else either.
    pub fn turn_by(&mut self, key: &KeyBinding, held: bool, window: &mut Window) -> bool {
        let turner = &self.settings.hardware_page_turner;
        if !turner.enabled || self.menu.is_some() || self.dialog.is_some() || self.cover.is_some() || !self.focus.is_focused(window) || self.reader.as_ref().is_some_and(|r| r.near()) {
            return false;
        }
        let Some(does) = turner.bindings.iter().find(|b| b.1.as_ref().is_some_and(|b| b.same(key))).map(|b| b.0.clone()) else { return false };
        let (by, section) = (if does.ends_with("Next") { 1 } else { -1 }, does.starts_with("section"));
        match self.reader.is_some() {
            // Only a book has parts.
            false if section => return false,
            _ if held => {}
            true if section => self.ask(readest_core::reader::Ask::Section(by)),
            true => self.turn(by),
            false => self.turn_shelf(by > 0, window),
        }
        true
    }

    /// The buttons at a mouse's side are keys, too.
    pub fn mouse_key(&mut self, event: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        crate::motion::pressed(event.position);
        let MouseButton::Navigate(way) = event.button else { return };
        let m = event.modifiers;
        let name = match way { NavigationDirection::Back => "MouseX1", NavigationDirection::Forward => "MouseX2" };
        let pressed = [(m.control, "ctrl+"), (m.alt, "alt+"), (m.shift, "shift+"), (m.platform, "meta+")].iter().filter(|m| m.0).map(|m| m.1).collect::<String>() + name;
        if self.learning.as_ref().is_some_and(|l| l.asks.is_none()) {
            self.learn(pressed);
        } else if !m.modified() && self.focus.is_focused(window) && self.learning.is_none()
            && self.reader.is_none() && self.browser.is_none() && self.podcast.is_none() && !self.on_player()
            && self.lock.is_none() && self.cover.is_none() && self.dialog.is_none() && self.menu.is_none()
            && self.pull.is_none() && found(&pressed, &self.settings.custom_shortcuts).is_empty() {
            self.navigate_group(way, cx);
        } else {
            self.act_on(pressed, None, window, cx);
        }
        cx.notify();
    }

    fn act_on(&mut self, pressed: String, event: Option<&KeyDownEvent>, window: &mut Window, cx: &mut Context<Self>) {
        let held = event.is_some_and(|e| e.is_held);
        if pressed == ESCAPE && self.step_back(window, cx) {
            return cx.notify();
        }
        if (self.cover.is_some() || self.menu.is_none() && self.dialog.is_none()) && self.viewer_key(&pressed, window, cx) {
            return cx.notify();
        }
        if self.menu.is_none() && self.dialog.is_none() && self.focus.is_focused(window) && self.solo_key(&pressed, event, cx) {
            return cx.notify();
        }
        for id in found(&pressed, &self.settings.custom_shortcuts) {
            let done = match id {
                "onToggleFullscreen" => {
                    window.toggle_fullscreen();
                    true
                }
                "onOpenCommandPalette" => {
                    self.toggle_palette(window, cx);
                    true
                }
                "onOpenShortcutsHelp" if matches!(self.dialog, Some(Dialog::Shortcuts)) => {
                    self.close_dialog(window, cx);
                    true
                }
                _ if self.menu.is_some() || self.dialog.is_some() || !self.focus.is_focused(window) && !["onOpenFontLayoutSettings", "onCloseWindow"].contains(&id) => false,
                "onOpenFontLayoutSettings" => {
                    self.open_settings(cx);
                    true
                }
                "onOpenShortcutsHelp" => {
                    self.dialog = Some(Dialog::Shortcuts);
                    true
                }
                _ if self.reader.is_some() => self.reader_action(id, &pressed, held, window, cx),
                "onCloseWindow" => {
                    if !held {
                        self.stays(window, cx);
                        if !crate::windows::hides(window, cx) {
                            window.remove_window();
                        }
                    }
                    true
                }
                "onOpenBooks" => {
                    self.choose_files(false, window, cx);
                    true
                }
                _ => self.shelf_action(id, window, cx),
            };
            if done {
                return cx.notify();
            }
        }
        if let Some(event) = event.filter(|_| self.menu.is_none() && self.dialog.is_none()) {
            if self.reader.is_some() { self.reader_key(event, window, cx) } else { self.shelf_key(event, window, cx) }
        }
        cx.notify();
    }

    /// Leaves what is on top, one after the other. False if nothing is.
    pub fn step_back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.menu.is_some() {
            self.menu = None;
        } else if self.theme_editor.is_some() {
            self.theme_editor = None;
        } else if self.naming.is_some() {
            self.end_naming(cx);
        } else if matches!(self.dialog, Some(Dialog::Stats)) && self.stats_back(cx) {
        } else if matches!(self.dialog, Some(Dialog::Vocabulary)) && self.leave_word() {
        } else if self.sub.is_some() && matches!(self.dialog, Some(Dialog::Settings(_))) {
            self.sub = None;
        } else if let Some(Dialog::Listen(view)) = self.dialog && view != crate::aloud::View::Main {
            self.listen_back(view);
        } else if self.dialog.is_some() {
            self.close_dialog(window, cx);
        } else if self.reader.is_none() && (self.leave_picks() || self.leave_player()) {
        } else {
            return false;
        }
        true
    }

    fn learn(&mut self, key: String) {
        let Some(l) = &mut self.learning else { return };
        if !conflicts(l.id, &key, &self.settings.custom_shortcuts).is_empty() {
            l.asks = Some(key);
            return;
        }
        let (id, instead) = (l.id, l.instead.take());
        self.learning = None;
        self.set(|s| bind(&mut s.custom_shortcuts, id, &key, instead.as_deref()));
    }

    pub fn listen_for_key(&mut self, id: &'static str, instead: Option<String>, cx: &mut Context<Self>) {
        self.learning = Some(Learning { id, instead, since: Instant::now(), asks: None });
        // It doesn't wait forever.
        let long = Duration::from_secs(if TURNS.iter().any(|t| t.0 == id) { 8 } else { 15 });
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(long).await;
            let _ = this.update(cx, |this, cx| {
                if this.learning.as_ref().is_some_and(|l| l.asks.is_none() && l.since.elapsed() >= long) {
                    this.learning = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    pub fn shortcuts_page(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let chosen = &self.settings.custom_shortcuts;
        let any = !chosen.is_empty();
        let all = div().id("reset-all").role(Role::Button).h_8().px_2().flex().items_center().rounded_md().capsule().text_sm().font_weight(FontWeight::SEMIBOLD).child("Reset all")
            .map(|el| if any { el.cursor_pointer().hover(move |s| s.bg(t.base300)).fades(t).on_click(cx.listener(|this, _, _, cx| {
                this.learning = None;
                this.set(|s| s.custom_shortcuts.clear());
                cx.notify();
            })) } else { el.text_color(t.faint(0.2)) });
        let mut page = div().child(self.trail("Behavior", "Keyboard Shortcuts", cx).mt(px(-16.)).child(all)).child(self.about("Choose the keyboard keys or mouse buttons that control Readest."));
        for section in SECTIONS {
            let rows: Vec<AnyElement> = ACTIONS.iter().filter(|a| a.section == section && !hides_action(a.id)).map(|a| self.shortcut_row(a, cx)).collect();
            if !rows.is_empty() {
                page = page.child(heading(section, &t)).child(card(rows, &t));
            }
        }
        page
    }

    fn shortcut_row(&self, a: &'static Action, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let (id, keys) = (a.id, keys_of(a, &self.settings.custom_shortcuts));
        let own = self.settings.custom_shortcuts.contains_key(id);
        let listens = self.learning.as_ref().filter(|l| l.id == id);
        let listening = || {
            div().id("listening").role(Role::Button).h_8().px_3().flex().items_center().rounded_lg().capsule().bg(t.text).text_color(t.solid).text_sm().font_weight(FontWeight::SEMIBOLD).cursor_pointer().child("Listening…")
                .on_click(cx.listener(|this, _, _, cx| {
                    this.learning = None;
                    cx.notify();
                })).into_any_element()
        };
        let quiet = |name: &'static str, label: &'static str| {
            let el = ui::button(name, 16., label, &t).size_8();
            if t.eink { el } else { el.invisible().group_hover("shortcut", |s| s.visible()) }
        };
        let mut items: Vec<AnyElement> = Vec::new();
        if own && listens.is_none() {
            items.push(quiet("MdRestartAlt", "Reset").on_click(cx.listener(move |this, _, _, cx| {
                this.set(|s| reset(&mut s.custom_shortcuts, id));
                cx.notify();
            })).into_any_element());
        }
        if !keys.is_empty() && listens.is_none() {
            items.push(quiet("MdAdd", "Add").on_click(cx.listener(move |this, _, _, cx| this.listen_for_key(id, None, cx))).into_any_element());
        }
        for (i, key) in keys.iter().enumerate() {
            if listens.is_some_and(|l| l.instead.as_ref() == Some(key)) {
                items.push(listening());
                continue;
            }
            let (for_key, gone, group) = (key.clone(), key.clone(), gpui::SharedString::from(format!("key{i}")));
            let remove = div().id("remove").role(Role::Button).aria_label("Remove").h_full().w_6().flex().items_center().justify_center().cursor_pointer().child(icon("MdClose", 14., t.text))
                .on_click(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.set(|s| {
                        let left = keys_of(a, &s.custom_shortcuts).into_iter().filter(|k| *k != gone).collect();
                        s.custom_shortcuts.insert(id.into(), left);
                        tidy(&mut s.custom_shortcuts);
                    });
                    cx.notify();
                }));
            items.push(div().id(("key", i)).role(Role::Button).group(group.clone()).relative().h_7().flex().items_center().rounded_md().border_1().border_color(if t.eink { t.text } else { t.base300 }).pl_2().pr(px(if t.eink { 0. } else { 8. })).text_size(px(11.2)).cursor_pointer().hover(move |s| s.bg(t.base200.opacity(0.6))).fades_in(t, 150.)
                .child(shown(key))
                .when(listens.is_none(), |el| el.child(div().h_full().overflow_hidden().map(|el| if t.eink { el.w_6() } else { el.w_0().group_hover(group, |s| s.w_6()) }).child(remove)))
                .on_click(cx.listener(move |this, _, _, cx| this.listen_for_key(id, Some(for_key.clone()), cx))).into_any_element());
        }
        if listens.is_some_and(|l| l.instead.is_none()) {
            items.push(listening());
        } else if keys.is_empty() {
            items.push(div().id("set").role(Role::Button).h_8().px_2().flex().items_center().rounded_md().capsule().text_size(px(11.2)).cursor_pointer().hover(move |s| s.bg(t.base200.opacity(0.6))).fades_in(t, 150.).child("Set key").on_click(cx.listener(move |this, _, _, cx| this.listen_for_key(id, None, cx))).into_any_element());
        }
        div().id(id).group("shortcut").w_full().flex().items_center().gap_4().child(div().flex_1().min_w_0().child(a.label)).child(div().max_w(gpui::relative(0.6)).flex().flex_wrap().justify_end().items_center().gap_1().children(items)).into_any_element()
    }

    /// One that others have is taken only when the reader says so.
    pub fn render_replacing(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let l = self.learning.as_ref()?;
        let key = l.asks.clone()?;
        let others = conflicts(l.id, &key, &self.settings.custom_shortcuts).iter().map(|a| a.label).collect::<Vec<_>>().join(", ");
        let body = div().px_5().pb_5().flex().flex_col()
            .child(div().text_color(t.faint(0.7)).child(format!("The shortcut {} is already assigned to {others}.", shown(&key))))
            .child(div().mt_5().flex().justify_end().gap_2()
                .child(ui::plate("Cancel", t.base200, t.text, &t).on_click(cx.listener(|this, _, _, cx| {
                    this.learning = None;
                    cx.notify();
                })))
                .child(ui::plate("Replace", t.text, t.base100, &t).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(l) = this.learning.take() {
                        this.set(|s| bind(&mut s.custom_shortcuts, l.id, &key, l.instead.as_deref()));
                    }
                    cx.notify();
                }))));
        Some(self.panel("Replace shortcut?", 420., body, cx))
    }

    /// All of them to read, in two columns.
    pub fn render_shortcuts(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let chosen = &self.settings.custom_shortcuts;
        let sections: Vec<(&str, Vec<(&str, Vec<String>)>)> = SECTIONS.iter().map(|&section| {
            let items = ACTIONS.iter().filter(|a| a.section == section && !hides_action(a.id)).map(|a| (a.label, keys_of(a, chosen))).filter(|i| !i.1.is_empty()).collect::<Vec<_>>();
            (section, items)
        }).filter(|s| !s.1.is_empty()).collect();
        // One column where there is no room for two.
        let two = f32::from(self.room.width) >= 768.;
        let half = if two { sections.iter().map(|s| s.1.len() + 1).sum::<usize>() as f32 / 2. } else { f32::MAX };
        let (mut left, mut right, mut count) = (Vec::new(), Vec::new(), 0);
        for (section, items) in sections {
            let many = items.len() + 1;
            let rows = items.into_iter().map(|(label, keys)| {
                let keys = keys.into_iter().map(|k| div().h(px(22.)).min_w(px(22.)).px(px(6.)).flex().items_center().justify_center().rounded(px(4.)).border_1().border_color(t.base300).bg(t.base200).text_xs().font_family("monospace").child(shown(&k)));
                div().py(px(6.)).flex().items_center().justify_between().gap_4().border_b_1().border_color(t.base200).child(div().text_sm().child(label)).child(div().flex().flex_none().gap_1().children(keys))
            });
            let block = div().mb_4().child(div().mb_2().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(t.faint(0.7)).child(section.to_uppercase())).children(rows);
            if count as f32 <= half {
                left.push(block);
                count += many;
            } else {
                right.push(block);
            }
        }
        let columns = div().flex().gap_6().child(div().flex_1().min_w_0().children(left)).when(two, |el| el.child(div().flex_1().min_w_0().children(right)));
        let more = div().mt_2().pt_3().border_t_1().border_color(t.base200).flex().justify_center().child(
            div().id("more").role(gpui::Role::Link).text_sm().text_color(t.primary).underline().cursor_pointer().child("View all keyboard shortcuts").on_click(|_, _, cx| cx.open_url("https://github.com/readest/readest/wiki/Keyboard-Shortcuts-Reference-Guide")),
        );
        let body = div().id("shortcuts").px_6().pb_6().child(columns).child(more);
        let body = if self.slim { body.into_any_element() } else { ui::scrolls(div().max_h(px(560.)), body.max_h(px(560.))).into_any_element() };
        self.panel("Keyboard Shortcuts", if two { 780. } else { 560. }, body, cx)
    }

    /// The row that leads to them, in Settings.
    pub fn open_shortcuts(&mut self, cx: &mut Context<Self>) {
        (self.tab, self.sub, self.menu) = (Tab::Behavior, Some(Sub::Shortcuts), None::<Menu>);
        self.dialog = Some(Dialog::Settings(Tab::Behavior));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_shortcut_however_it_is_written() {
        assert_eq!(["ctrl+shift+}", "shift+=", "ctrl+=", "opt+ArrowLeft", " ", "shift+?", "ctrl+plus"].map(plain), ["ctrl+}", "+", "ctrl+=", "alt+left", "space", "?", "ctrl++"]);
        assert_eq!(["ctrl+shift+ArrowRight", " ", "y", "F11", "shift+plus"].map(shown), ["Ctrl+Shift+→", "Space", "Y", "F11", "Shift++"]);
    }

    #[test]
    fn a_page_turners_keys_are_kept_as_readest_keeps_them() {
        let key = |k: &'static str| binding(&Keystroke::parse(k).unwrap()).unwrap();
        let of = |k: &'static str| (key(k).id, key(k).shown());
        assert_eq!(["b", "ctrl-pageup", "shift-1", "f5", "xf86audionext"].map(of), [("KeyB", "B"), ("PageUp", "Ctrl + Page Up"), ("Digit1", "Shift + 1"), ("F5", "F5"), ("MediaTrackNext", "Media Next")].map(|(a, b)| (a.to_owned(), b.to_owned())));
        assert!(key("b").same(&key("b")) && !key("b").same(&key("ctrl-b")));
        let kept = r#"{"enabled":true,"bindings":{"pageNext":{"source":"dom","id":"KeyB","label":"B"},"refresh":null}}"#;
        assert!(serde_json::from_str::<readest_core::library::PageTurner>(kept).unwrap().bindings["pageNext"].as_ref().unwrap().same(&key("b")));
    }

    #[test]
    fn keys_are_given_and_taken_back() {
        let mut chosen = Chosen::new();
        assert_eq!(found("ctrl+f", &chosen), ["onShowSearchBar", "onSearchSelection"]);
        bind(&mut chosen, "onToggleTTS", "s", Some("t"));
        assert_eq!((found("s", &chosen), found("t", &chosen).len()), (vec!["onToggleTTS"], 0));
        assert_eq!(chosen["onToggleSideBar"], Vec::<String>::new());
        reset(&mut chosen, "onToggleSideBar");
        // It has its key again, and the other none.
        assert_eq!((found("s", &chosen), chosen["onToggleTTS"].len()), (vec!["onToggleSideBar"], 0));
        reset(&mut chosen, "onToggleTTS");
        assert!(chosen.is_empty() && found("t", &chosen) == ["onToggleTTS"]);
    }
}
