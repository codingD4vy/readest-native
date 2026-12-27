//! Readest's Command Palette: a setting or something to do, found by a few letters of its name.
//! After components/command-palette and services/commandRegistry.ts.

use crate::{
    glass::{Glassy, Kind},
    Readest,
    dialogs::Dialog,
    field::{Field, Typed},
    phone,
    settings::{TABS, Tab},
    ui::{self, Raised, icon},
};
use gpui::{AnyElement, Context, Entity, Focusable, FontWeight, MouseButton, Role, ScrollHandle, SharedString, Styled, Subscription, Window, div, prelude::*, px};
use std::ops::Range;

/// The settings there are here, with the words Readest finds them by.
const SETTINGS: &str = include_str!("../assets/commands.txt");

const ACTIONS: [(&str, &str, &str); 7] = [
    ("action.toggleTheme", "Theme Mode", "theme,dark,light,auto,mode,toggle"),
    ("action.fullscreen", "Fullscreen", "fullscreen,full,screen,maximize,window"),
    ("action.alwaysOnTop", "Always on Top", "always,top,pin,window,float"),
    ("action.screenWakeLock", "Keep Screen Awake", "screen,wake,lock,awake,sleep,display"),
    ("action.reload", "Reload Page", "reload,refresh,page"),
    ("action.openLastBooks", "Open Last Book on Start", "open,last,book,start,resume"),
    ("action.about", "About Readest", "about,readest,version,info"),
];

pub struct Palette {
    query: Entity<Field>,
    /// The line that Enter takes.
    at: usize,
    list: ScrollHandle,
    _typed: Subscription,
}

#[derive(Clone)]
struct Command {
    /// None is something to do.
    tab: Option<Tab>,
    id: String,
    label: &'static str,
    section: &'static str,
    words: &'static str,
}

impl Command {
    fn panel(&self) -> &'static str {
        self.tab.and_then(|tab| TABS.iter().find(|t| t.0 == tab)).map_or("", |t| t.2)
    }

    /// Its name in the reader's language.
    fn said(&self) -> &'static str {
        crate::words::label(self.label)
    }

    /// All it is found by, its name first.
    fn text(&self) -> String {
        // Readest's own name of a page counts, too.
        let panel = if self.tab == Some(Tab::Behavior) { "Control" } else { self.panel() };
        [self.said(), self.said(), crate::words::label(self.panel()), panel, self.panel(), self.label, self.section].into_iter().chain(self.words.split(',')).filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" ")
    }
}

fn commands(book: bool) -> Vec<Command> {
    let settings = SETTINGS.lines().filter_map(|line| {
        let mut parts = line.split('|');
        let (panel, label, section, words) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
        let tab = TABS.iter().find(|t| t.2 == panel)?.0;
        if crate::mods::hides_tab(tab) {
            return None;
        }
        Some(Command { tab: Some(tab), id: format!("{panel} {label}"), label, section, words })
    });
    // What a phone has no window for, and what only a book has.
    let there = |id: &str| match id {
        "action.fullscreen" | "action.alwaysOnTop" | "action.openLastBooks" => !phone(),
        "action.reload" => book,
        _ => true,
    };
    settings.chain(ACTIONS.into_iter().filter(|a| there(a.0)).map(|(id, label, words)| Command { tab: None, id: id.into(), label, section: "", words })).collect()
}

/// How well letters fit in a text, and at which of its letters: fzf's second algorithm, with its scores.
fn fits(text: &str, sought: &str) -> Option<(i32, Vec<usize>)> {
    #[derive(PartialEq, Clone, Copy)]
    enum Class { Sign, Lower, Upper, Digit }
    let class = |c: char| if c.is_lowercase() { Class::Lower } else if c.is_uppercase() { Class::Upper } else if c.is_numeric() { Class::Digit } else if c.is_alphabetic() { Class::Lower } else { Class::Sign };
    // A capital in what is sought means a capital.
    let exact = sought.chars().any(char::is_uppercase);
    let fold = |c: char| if exact { c } else { c.to_lowercase().next().unwrap_or(c) };
    let (own, sought): (Vec<char>, Vec<char>) = (text.chars().collect(), sought.chars().collect());
    let (long, many) = (own.len(), sought.len());
    let mut before = Class::Sign;
    let bonus: Vec<i32> = own.iter().map(|&c| {
        let (was, now) = (std::mem::replace(&mut before, class(c)), class(c));
        if was == Class::Sign && now != Class::Sign { 8 } else if was == Class::Lower && now == Class::Upper || was != Class::Digit && now == Class::Digit { 7 } else if now == Class::Sign { 8 } else { 0 }
    }).collect();
    let (mut score, mut run) = (vec![vec![0i32; long]; many], vec![vec![0usize; long]; many]);
    let (mut first, mut from) = (Vec::with_capacity(many), 0);
    for (i, &want) in sought.iter().enumerate() {
        first.push(from + own[from..].iter().position(|&c| fold(c) == want)?);
        from = first[i] + 1;
        let mut gap = false;
        for j in first[i]..long {
            let past = if j > first[i] { score[i][j - 1] - if gap { 1 } else { 3 } } else { 0 };
            let mut here = 0;
            if fold(own[j]) == want {
                here = if i == 0 { 16 + 2 * bonus[j] } else { score[i - 1][j - 1] + 16 };
                run[i][j] = 1;
                if i > 0 {
                    let mut b = bonus[j];
                    let mut together = run[i - 1][j - 1] + 1;
                    if b == 8 { together = 1 } else if together > 1 { b = b.max(4).max(bonus[j + 1 - together]) }
                    if here + b < past { (here, together) = (here + bonus[j], 0) } else { here += b }
                    run[i][j] = together;
                }
            }
            gap = here < past;
            score[i][j] = here.max(past).max(0);
        }
    }
    let last = &score[many - 1];
    let (mut j, best) = (first[many - 1]..long).fold((0, 0), |best, j| if last[j] > best.1 { (j, last[j]) } else { best });
    // Back from the best end, to where its letters are.
    let (mut i, mut at, mut matched) = (many - 1, Vec::new(), true);
    loop {
        let s = score[i][j];
        let (across, beside) = (if i > 0 && j > first[i - 1] { score[i - 1][j - 1] } else { 0 }, if j > first[i] { score[i][j - 1] } else { 0 });
        let here = s > across && (s > beside || s == beside && matched);
        matched = run[i][j] > 1 || i + 1 < many && j + 1 < long && run[i + 1][j + 1] > 0;
        if here {
            at.push(j);
            if i == 0 { break }
            i -= 1;
        }
        j = j.checked_sub(1)?;
    }
    at.reverse();
    Some((best, at))
}

/// The commands with these letters, the best first; which letters of its name they are; and the other word they are in, if they are in one.
fn found(sought: &str, all: Vec<Command>) -> Vec<(Command, Vec<usize>, Option<&'static str>)> {
    let mut fit: Vec<_> = all.into_iter().filter_map(|c| {
        let text = c.text();
        let (score, at) = fits(&text, sought)?;
        Some((c, score, text, at))
    }).collect();
    fit.sort_by_key(|f| (-f.1, f.2.len()));
    fit.truncate(50);
    fit.into_iter().map(|(c, _, text, at)| {
        let end = c.said().len();
        // These names are plain letters: a place is a byte.
        let in_word = |word: &'static str| text[end..].find(word).map(|i| end + i).is_some_and(|i| at.iter().any(|p| (i..i + word.len()).contains(p)));
        let word = [c.panel(), c.section].into_iter().chain(c.words.split(',')).filter(|w| !w.is_empty()).find(|w| in_word(w));
        (c, at.into_iter().filter(|p| *p < end).collect(), word)
    }).collect()
}

impl Readest {
    /// Opens it, or closes it. It takes the place of the settings.
    pub fn toggle_palette(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = matches!(self.dialog, Some(Dialog::Palette(_)));
        if self.dialog.is_some() {
            self.close_dialog(window, cx);
        }
        if open {
            return;
        }
        let query = cx.new(|cx| Field::new("Search settings and actions...", cx).pale(0.5));
        query.read(cx).focus_handle(cx).focus(window, cx);
        let _typed = cx.subscribe_in(&query, window, |this, _, typed: &Typed, window, cx| {
            match typed {
                Typed::Changed => if let Some(Dialog::Palette(p)) = &mut this.dialog {
                    p.at = 0;
                    p.list.scroll_to_item(0);
                },
                Typed::Enter => this.take_command(None, window, cx),
                Typed::Escape => this.close_dialog(window, cx),
                Typed::Next(_) => {}
            }
            cx.notify();
        });
        self.menu = None;
        self.dialog = Some(Dialog::Palette(Box::new(Palette { query, at: 0, list: ScrollHandle::new(), _typed })));
    }

    /// The lines that show, or without a word the last that were taken.
    fn palette_lines(&self, p: &Palette, cx: &gpui::App) -> Vec<(Command, Vec<usize>, Option<&'static str>)> {
        let (text, all) = (p.query.read(cx).text(), commands(self.reader.is_some()));
        if text.trim().is_empty() {
            return self.settings.recent_commands.iter().take(5).filter_map(|id| all.iter().find(|c| c.id == *id)).map(|c| (c.clone(), Vec::new(), None)).collect();
        }
        let mut lines = found(text, all);
        // As they are shown: the settings, then the rest.
        lines.sort_by_key(|l| l.0.tab.is_none());
        lines
    }

    /// Goes through them by the arrow keys.
    pub fn palette_key(&mut self, key: &str, cx: &mut Context<Self>) -> bool {
        let Some(Dialog::Palette(p)) = &self.dialog else { return false };
        let (count, at) = (self.palette_lines(p, cx).len(), p.at);
        let at = match key {
            "ArrowDown" => (at + 1).min(count.saturating_sub(1)),
            "ArrowUp" => at.saturating_sub(1),
            _ => return false,
        };
        if let Some(Dialog::Palette(p)) = &mut self.dialog {
            p.at = at;
        }
        self.palette_shows(at, cx);
        true
    }

    /// Among its lines are the names of its parts.
    fn palette_shows(&self, at: usize, cx: &gpui::App) {
        let Some(Dialog::Palette(p)) = &self.dialog else { return };
        let lines = self.palette_lines(p, cx);
        let parts = 1 + usize::from(lines.get(at).is_some_and(|l| l.0.tab.is_none()) && lines[0].0.tab.is_some() && !p.query.read(cx).text().trim().is_empty());
        p.list.scroll_to_item(at + parts);
    }

    fn take_command(&mut self, at: Option<usize>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Dialog::Palette(p)) = &self.dialog else { return };
        let Some((command, ..)) = self.palette_lines(p, cx).into_iter().nth(at.unwrap_or(p.at)) else { return };
        self.close_dialog(window, cx);
        let id = command.id.clone();
        self.set(|s| {
            s.recent_commands.retain(|c| *c != id);
            s.recent_commands.insert(0, id);
            s.recent_commands.truncate(10);
        });
        if let Some(tab) = command.tab {
            self.tab = tab;
            self.open_settings(cx);
            ui::seek(command.label, self.theme.primary);
            return cx.notify();
        }
        match command.id.as_str() {
            "action.toggleTheme" => self.next_theme_mode(),
            "action.fullscreen" => window.toggle_fullscreen(),
            "action.alwaysOnTop" => self.toggle_on_top(cx),
            "action.screenWakeLock" => self.set(|s| s.screen_wake_lock = !s.screen_wake_lock),
            "action.reload" => self.ask(readest_core::reader::Ask::Reload),
            "action.openLastBooks" => self.set(|s| s.open_last_books = !s.open_last_books),
            _ => self.dialog = Some(Dialog::About),
        }
        cx.notify();
    }

    pub fn render_palette(&self, p: &Palette, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let text = p.query.read(cx).text().to_owned();
        let typed = !text.trim().is_empty();
        let lines = self.palette_lines(p, cx);
        let head = |name: &'static str| div().px_3().py(px(6.)).text_xs().line_height(px(16.)).font_weight(FontWeight::MEDIUM).text_color(t.faint(0.5)).child(name.to_uppercase()).into_any_element();
        let says = |what: String| div().px_4().py_8().text_center().text_sm().line_height(px(20.)).text_color(t.faint(0.6)).child(what).into_any_element();
        let mut list = Vec::new();
        if lines.is_empty() {
            list.push(says(if typed { format!("No results found for \"{text}\"") } else { "Type to search settings and actions".into() }));
        } else if !typed {
            list.push(head("Recent"));
        }
        let last = lines.len().saturating_sub(1);
        let mut part = None;
        for (i, (command, at, word)) in lines.into_iter().enumerate() {
            let does = command.tab.is_none();
            let begins = typed && part.replace(does) != Some(does);
            if begins {
                list.push(head(if does { "Actions" } else { "Settings" }));
            }
            let on = i == p.at;
            let picture = match command.tab {
                Some(tab) => TABS.iter().find(|t| t.0 == tab).map_or("", |t| t.1),
                None if command.id == "action.reload" => "MdRefresh",
                None => self.theme_mode().1,
            };
            let mark = gpui::HighlightStyle { color: Some(t.primary), background_color: Some(t.primary.opacity(0.3)), ..Default::default() };
            // Letters next to each other are marked as one.
            let mut marks: Vec<Range<usize>> = Vec::new();
            for p in at {
                match marks.last_mut() { Some(m) if m.end == p => m.end += 1, _ => marks.push(p..p + 1) }
            }
            let label = gpui::StyledText::new(command.said()).with_highlights(marks.into_iter().map(|m| (m, mark)));
            let under = [command.panel(), command.section].into_iter().filter(|w| !w.is_empty()).collect::<Vec<_>>().join(" › ");
            let word = word.filter(|w| *w != command.section && *w != command.panel()).map(|w| div().ml_2().italic().child(format!("({w})")));
            list.push(
                div().id(SharedString::from(command.id.clone())).role(Role::Button).aria_label(command.label).aria_selected(on).flex().items_center().gap_3().rounded_lg().px_3().py_2().cursor_pointer().when(i == last, |el| el.mb_1())
                    .when(on, |el| el.bg(t.primary.opacity(0.1)).text_color(t.primary))
                    .child(div().size_8().flex_none().flex().items_center().justify_center().child(icon(picture, 20., t.faint(0.6))))
                    .child(div().flex_1().min_w_0()
                        .child(div().truncate().text_sm().line_height(px(20.)).child(label))
                        .when(!under.is_empty() || word.is_some(), |el| el.child(div().flex().truncate().text_xs().line_height(px(16.)).text_color(t.faint(0.5)).child(under).children(word))))
                    .on_mouse_move(cx.listener(move |this, _, _, cx| if let Some(Dialog::Palette(p)) = &mut this.dialog && p.at != i {
                        p.at = i;
                        cx.notify();
                    }))
                    .on_click(cx.listener(move |this, _, window, cx| this.take_command(Some(i), window, cx)))
                    .into_any_element(),
            );
        }
        let clear = typed.then(|| ui::round("MdClose", 32., 16., "Clear search", &t).bg(gpui::transparent_black()).ml_2().on_click(cx.listener(|this, _, window, cx| {
            if let Some(Dialog::Palette(p)) = &this.dialog {
                p.query.update(cx, |f, cx| f.set("", cx));
                p.query.read(cx).focus_handle(cx).focus(window, cx);
            }
            cx.notify();
        })));
        let key = |name: &'static str| div().h_4().px(px(5.)).flex().items_center().rounded_lg().border_1().border_b_2().border_color(t.faint(0.2)).bg(t.base200).font_family(ui::MONO).text_size(px(10.)).text_color(t.text).child(name);
        let hint = |name: &'static str, does: &'static str| div().flex().items_center().gap(px(3.5)).child(key(name)).child(does);
        let line = if t.eink { t.text } else { t.base300 };
        self.shade(cx).flex().items_start().justify_center().pt(self.room.height * 0.15).px_4().child(ui::springs(crate::motion::DIALOG,
            div().id("palette").role(Role::Dialog).aria_label("Command Palette").occlude().on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .opacity(t.boxes).w_full().max_w(px(512.)).flex().flex_col().overflow_hidden().rounded_xl().bg(t.base100).text_color(t.text).raised(&t, Styled::shadow_2xl).glassy(Kind::Menu, &t)
                .child(div().h(px(49.)).px_4().flex().items_center().border_b_1().border_color(line).child(icon("FiSearch", 20., t.faint(0.5)).mr_3()).child(div().flex_1().h_6().text_size(px(16.)).line_height(px(24.)).child(p.query.clone())).children(clear))
                .child(div().id("commands").max_h(px(320.)).overflow_y_scroll().track_scroll(&p.list).p_2().flex().flex_col().children(list))
                .child(div().px_4().py_2().flex().items_center().gap_3().border_t_1().border_color(line).text_xs().line_height(px(16.7)).text_color(t.faint(0.5)).child(hint("↑↓", "navigate")).child(hint("↵", "select")).child(hint("esc", "close"))),
        )).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The order, the letters and the words that Readest's own search gave.
    #[test]
    fn a_setting_is_found_by_a_few_letters() {
        let of = |sought: &str| found(sought, commands(true)).into_iter().map(|(c, at, word)| (format!("{} › {}", c.panel(), c.label), at, word)).collect::<Vec<_>>();
        let size = of("font si");
        assert_eq!(size.iter().take(3).map(|l| &*l.0).collect::<Vec<_>>(), ["Font › Minimum Font Size", "Font › Default Font Size", "Layout › Font Size"]);
        assert_eq!(size[0].1, (8..15).collect::<Vec<_>>());
        assert_eq!(of("kaleido")[0], ("Behavior › Color E-Ink Mode".into(), vec![], Some("kaleido")));
        assert!(of("xyzzy").is_empty());
    }
}
