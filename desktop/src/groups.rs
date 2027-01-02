//! Readest's box that puts books into groups: into one there is, a new one, or out of any.

use crate::{
    Readest,
    dialogs::Dialog,
    field::{Field, Typed},
    motion::{PAGE, WAY},
    theme::{self, Theme},
    ui::{self, big, icon},
};
use gpui::{AnyElement, Context, Div, Entity, Focusable, FontWeight, Hsla, Role, SharedString, Stateful, Window, div, prelude::*, px, relative};
use readest_core::{bookshelves, library::{Book, lock}, shelf::{self, Item}, sync::Do};
use std::collections::{HashMap, HashSet};

pub struct Groups {
    books: Vec<String>,
    /// Those there are, the one that was last read in first.
    all: Vec<String>,
    parents: HashSet<String>,
    grouped: bool,
    navigated: bool,
    /// The one picked.
    group: Option<String>,
    /// The groups in this one are shown.
    path: String,
    /// The group that is picked as a whole. It can have another name.
    whole: Option<String>,
    name: Entity<Field>,
    /// A name is typed: that one's, or a new group's.
    naming: Option<bool>,
}

fn parent(name: &str) -> &str {
    name.rsplit_once('/').map_or("", |n| n.0)
}

fn parents(all: &[String]) -> HashSet<String> {
    all.iter().map(|name| parent(name)).filter(|p| !p.is_empty()).map(str::to_owned).collect()
}

/// When a book in a group, or in one in it, was last read.
fn read_at<'a>(books: impl Iterator<Item = &'a Book>) -> HashMap<String, u64> {
    let mut all = HashMap::new();
    for b in books {
        let mut path = b.group_name.as_deref().unwrap_or_default();
        while !path.is_empty() {
            let at = all.entry(path.to_owned()).or_insert(0);
            *at = b.updated_at.max(*at);
            path = parent(path);
        }
    }
    all
}

/// The next of "Untitled Group 1", "Untitled Group 2"…
fn untitled(all: &[String], path: &str) -> String {
    let base = if path.is_empty() { "Untitled Group".to_owned() } else { format!("{path}/Untitled Group") };
    let last = all.iter().filter_map(|n| n.strip_prefix(&base)).filter_map(|n| if n.trim().is_empty() { Some(1) } else { n.trim().parse::<u32>().ok() }).max();
    format!("{base} {}", last.unwrap_or(0) + 1)
}

/// What can be done, as a line with an icon.
pub fn act(name: &'static str, label: &'static str, on: bool) -> Stateful<Div> {
    let color = theme::hsla(if on { 0x3b82f6 } else { 0x9ca3af });
    div().id(label).role(Role::Button).aria_label(label).p_2().flex().items_center().gap_2().text_color(color).when(on, |el| el.cursor_pointer())
        .child(icon(name, big(16.), color)).child(div().min_w_0().truncate().child(label))
}

/// Those lines, in two columns where there is room.
pub fn acts(all: impl IntoIterator<Item = Stateful<Div>>) -> Div {
    let wide = ui::wide() >= 768.;
    div().mt_4().flex().flex_wrap().gap_2().children(all.into_iter().map(|el| if wide { el.w(px(192.)) } else { el.w_full() }))
}

/// The name that is typed, and the word that keeps it.
pub fn names(field: &Entity<Field>, save: Stateful<Div>) -> Div {
    let small = if ui::slim() { 16. } else { 14. };
    div().mt_4().h_12().flex().items_center().gap_2().text_size(px(small)).child(div().flex_1().min_w_0().h_5().px_2().child(field.clone())).child(save.pr_1())
}

/// What there is to pick, two and two.
pub fn cells(all: impl IntoIterator<Item = AnyElement>) -> Div {
    let mut all = all.into_iter().peekable();
    div().when(all.peek().is_some(), |el| el.mb(px(-8.))).flex().flex_wrap().mx(px(-4.)).children(all.map(|el| div().w(relative(0.5)).px_1().pb_2().child(el)))
}

pub fn cell(id: impl Into<SharedString>, name: &'static str, label: impl Into<SharedString>, mark: Option<&'static str>, t: &Theme) -> Stateful<Div> {
    let (size, hover) = (big(16.), t.base300);
    div().id(id.into()).min_w_0().flex_1().p_2().flex().items_center().gap_2().rounded_md().cursor_pointer().hover(move |s| s.bg(hover))
        .child(icon(name, size, t.text))
        .child(div().flex_1().min_w_0().truncate().when(!ui::slim(), |el| el.text_size(px(14.)).line_height(px(20.))).child(label.into()))
        .children(mark.filter(|n| *n != "MdCheck").map(|n| icon(n, size, t.blue()))).child(ui::Check(mark == Some("MdCheck"), t.blue()))
}

impl Readest {
    /// A box in the middle of the window with only its title over it. Esc or a press beside it closes it.
    /// The `list` in it scrolls, between what is above it and the buttons; that of another `page` pushes it out of the way.
    pub fn plain_box(&self, title: &'static str, page: Option<&str>, body: Div, list: Vec<AnyElement>, sure: Stateful<Div>, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let wide = (f32::from(self.room.width) * if self.slim { 0.95 } else { 0.7 }).clamp(256., 440.);
        let high = px(self.tall * 0.85);
        let foot = div().flex_none().mt_6().p_2().flex().justify_end().gap_8()
            .child(div().id("Cancel").role(Role::Button).aria_label("Cancel").cursor_pointer().child("Cancel").on_click(cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                cx.notify();
            })))
            .child(sure);
        let id = SharedString::from(format!("{title} {}", page.unwrap_or_default()));
        // As high as its lines are, with 8 px between.
        let tall = list.len().div_ceil(2) as f32 * if self.slim { 48. } else { 44. } - 8.;
        let turns = page.is_some();
        let listed = (!list.is_empty()).then(|| ui::Tall("list".into(), tall, Box::new(move |around| {
            let rows = ui::scrolls(around.mt_4(), div().id(id.clone()).child(cells(list)));
            if turns { ui::moves(id, ui::How::Turns, PAGE, rows) } else { rows.into_any_element() }
        })));
        let inside = div().max_h(high).p_6().flex().flex_col().text_size(px(16.)).line_height(px(24.))
            .child(div().flex_none().text_center().text_size(px(18.)).line_height(px(28.)).font_weight(FontWeight::BOLD).child(title))
            .child(body.flex_none())
            .children(listed).child(foot);
        self.shade(cx).flex().items_center().justify_center()
            .child(ui::springs(crate::motion::DIALOG, ui::dialog_box(wide, &t).max_h(high).when(!t.eink, |el| el.shadow_xl()).child(inside)))
            .into_any_element()
    }

    pub fn group_books(&mut self, books: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        let library = lock(&self.library);
        let read = read_at(library.books());
        let mut all = shelf::folders(library.books());
        all.sort_by_key(|n| std::cmp::Reverse(read.get(n).copied().unwrap_or(0)));
        let mut of: Vec<String> = books.iter().filter_map(|h| library.book(h)?.group_name.clone()).filter(|g| !g.is_empty()).collect();
        of.sort();
        of.dedup();
        drop(library);
        let grouped = !of.is_empty();
        let selected: HashSet<_> = books.iter().collect();
        let group = if of.len() == 1 { of.pop() } else { None };
        let whole = self.shelf.sections.iter().filter(|s| s.group_by == "group").flat_map(|s| &s.items).find_map(|item| match item {
            Item::Group { name, books: its, .. } if its.len() == books.len() && its.iter().all(|b| selected.contains(&b.hash)) => Some(name.clone()),
            _ => None,
        });
        let name = cx.new(|cx| Field::new("", cx));
        cx.subscribe_in(&name, window, |this, _, typed: &Typed, window, cx| {
            match typed {
                Typed::Enter => this.name_group(window, cx),
                Typed::Escape => if let Some(g) = this.groups() {
                    g.naming = None;
                    this.focus.focus(window, cx);
                },
                _ => {}
            }
            cx.notify();
        })
        .detach();
        self.dialog = Some(Dialog::Groups(Groups { path: group.as_deref().map(parent).unwrap_or_default().into(), books, parents: parents(&all), all, grouped, navigated: false, group, whole, name, naming: None }));
    }

    fn groups(&mut self) -> Option<&mut Groups> {
        if let Some(Dialog::Groups(g)) = &mut self.dialog { Some(g) } else { None }
    }

    /// Asks for a name: the one it has, or the next that is free.
    fn asks_name(&mut self, renames: bool, window: &mut Window, cx: &mut Context<Self>) {
        let folder = self.shelf.folder();
        let Some(g) = self.groups() else { return };
        let now = if renames { g.whole.clone().unwrap_or_default() } else { untitled(&g.all, &folder.unwrap_or_else(|| g.path.clone())) };
        g.naming = Some(renames);
        if !renames {
            g.group = None;
        }
        g.name.update(cx, |f, cx| {
            f.set(now, cx);
            f.select_all(cx);
        });
        g.name.focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    /// The name is typed: there is a new group then, and it is picked; or the old one has it at once.
    fn name_group(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(g) = self.groups() else { return };
        let mut name = g.name.read(cx).text().trim().to_owned();
        let (Some(renames), false) = (g.naming, name.is_empty()) else { return };
        if let (true, Some(was)) = (renames, g.whole.clone()) {
            return self.rename_group(&was, &name, window, cx);
        }
        if !g.path.is_empty() && !name.starts_with(&format!("{}/", g.path)) {
            name = format!("{}/{name}", g.path);
        }
        if !g.all.contains(&name) {
            // First, where it is seen at once.
            g.all.insert(0, name.clone());
            if !parent(&name).is_empty() { g.parents.insert(parent(&name).into()); }
        }
        if !parent(&name).is_empty() {
            WAY.set(2.);
            g.path = parent(&name).into();
        }
        (g.group, g.naming) = (Some(name), None);
        self.focus.focus(window, cx);
        cx.notify();
    }

    fn rename_group(&mut self, was: &str, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        let mut library = lock(&self.library);
        let folders = shelf::folders(library.books());
        let moves: Vec<(String, String)> = library.books().filter_map(|b| Some((b.hash.clone(), bookshelves::renamed(b.group_name.as_deref()?, was, name)?))).collect();
        for (hash, to) in moves {
            library.set_group(&[hash], Some(&to));
        }
        drop(library);
        self.set(|s| {
            bookshelves::rename_in_orders(s, was, name, &folders);
            s.rename_watched_group(was, name);
        });
        self.grouped(window, cx);
    }

    fn put_in_group(&mut self, group: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        let Some(books) = self.groups().map(|g| g.books.clone()) else { return };
        lock(&self.library).set_group(&books, group.as_deref());
        self.grouped(window, cx);
    }

    fn grouped(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.sync.ask(Do::Changed);
        self.shelf.stale = true;
        self.pick_mode(false);
        self.close_dialog(window, cx);
        cx.notify();
    }

    pub fn render_groups(&self, g: &Groups, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let blue: Hsla = t.blue();
        let grouped = g.grouped;
        let can = acts([
            act("HiOutlineFolderRemove", "Remove From Group", grouped).when(grouped, |el| el.on_click(cx.listener(|this, _, window, cx| this.put_in_group(None, window, cx)))),
            act("HiOutlineFolderAdd", "Create New Group", true).on_click(cx.listener(|this, _, window, cx| this.asks_name(false, window, cx))),
            act("MdEdit", "Rename Group", g.whole.is_some()).when(g.whole.is_some(), |el| el.on_click(cx.listener(|this, _, window, cx| this.asks_name(true, window, cx)))),
        ]);
        let goes = |el: Div, id: String, to: String, cx: &mut Context<Self>| {
            el.id(SharedString::from(id)).role(Role::Button).px_2().py_1().rounded(px(4.)).cursor_pointer().hover(move |s| s.bg(t.base300)).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(g) = this.groups() {
                    WAY.set(if to.len() < g.path.len() { -2. } else { 2. });
                    g.navigated = true;
                    g.path = to.clone();
                }
                cx.notify();
            }))
        };
        let way = (!g.path.is_empty()).then(|| {
            let mut way = div().mt_4().flex().flex_wrap().items_center().gap_2()
                .child(goes(div(), "back".into(), parent(&g.path).into(), cx).child(icon("IoMdArrowBack", big(16.), t.text)))
                .child(goes(div(), "all".into(), String::new(), cx).child("All"));
            let ends = g.path.match_indices('/').map(|(i, _)| i).chain([g.path.len()]);
            for end in ends {
                let (path, last) = (&g.path[..end], end == g.path.len());
                let leaf = path.rsplit('/').next().unwrap_or(path).to_owned();
                way = way.child(icon("MdChevronRight", big(16.), t.quiet)).child(match last {
                    true => div().px_2().py_1().child(leaf).into_any_element(),
                    false => goes(div(), path.into(), path.into(), cx).child(leaf).into_any_element(),
                });
            }
            way
        });
        let shown: Vec<AnyElement> = g.all.iter().filter(|n| parent(n) == g.path).map(|name| {
            let (on, picked, into) = (g.group.as_ref() == Some(name), name.clone(), name.clone());
            let leaf = name.rsplit('/').next().unwrap_or(name).to_owned();
            let inner = g.parents.contains(name);
            div().flex().gap_1()
                .child(cell(name.clone(), "HiOutlineFolder", leaf, on.then_some("MdCheck"), &t).max_w(relative(0.9)).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(g) = this.groups() {
                        g.group = (!on).then(|| picked.clone());
                    }
                    cx.notify();
                })))
                .when(inner, |el| {
                    let into = goes(div(), format!("into {into}"), into, cx).px_1().py_0().flex().items_center().rounded_md();
                    el.child(into.child(icon("MdChevronRight", big(16.), t.text)))
                })
                .into_any_element()
        }).collect();
        let naming = g.naming.is_some().then(|| {
            let empty = g.name.read(cx).text().is_empty();
            names(&g.name, ui::link("Save", blue).when(empty, |el| el.opacity(0.2)).on_click(cx.listener(|this, _, window, cx| this.name_group(window, cx))))
        });
        let sure = div().id("Confirm").role(Role::Button).aria_label("Confirm").text_color(blue).child("Confirm").map(|el| match g.group.clone() {
            Some(group) => el.cursor_pointer().on_click(cx.listener(move |this, _, window, cx| this.put_in_group(Some(group.clone()), window, cx))),
            None => el.opacity(0.5),
        });
        self.plain_box("Group Books", g.navigated.then_some(g.path.as_str()), div().child(can).child(ui::at_times("naming", naming)).child(ui::at_times("way", way)), shown, sure, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::{parents, untitled};

    #[test]
    fn group_arrows_belong_to_exact_parents() {
        let all = ["A", "AB", "AB/C", "AB/C/D", "AB/E"].map(String::from);
        let branches = parents(&all);
        assert_eq!(branches.len(), 2);
        assert!(branches.contains("AB") && branches.contains("AB/C"));
        assert!(!branches.contains("A"));
    }

    #[test]
    fn a_new_group_has_the_next_number() {
        let all = ["Untitled Group 1", "Untitled Group 4", "Math", "Math/Untitled Group"].map(String::from);
        assert_eq!(untitled(&all, ""), "Untitled Group 5");
        assert_eq!(untitled(&all, "Math"), "Math/Untitled Group 2");
        assert_eq!(untitled(&[], ""), "Untitled Group 1");
    }
}
