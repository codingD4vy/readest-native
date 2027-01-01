//! Manage Bookshelves: the shelves as tabs to pick, name and drag into order; what is on the one
//! picked and how it shows; and beside it, that shelf as it will be. Changes are saved as they are
//! made, once they make sense.

use crate::{
    Readest,
    dialogs::Dialog,
    field::{Field, Typed},
    theme::{self, Theme},
    ui::{self, Fades, Raised, card, icon, row},
};
use gpui::{
    AnyElement, Context, Div, Entity, Focusable, FontWeight, MouseButton, ScrollHandle, SharedString, Stateful, Subscription, Window, div, prelude::*, px, relative,
};
use readest_core::{
    bookshelves::{self, Definition, FIELDS, Filters, GROUP_LABELS, Node, OPERATOR_LABELS, Rule, SORT_LABELS, Shelf, Sort},
    library::lock,
    shelf::{self, Section},
    sync::Do,
};
use std::collections::HashMap;

/// Where in the filters something is: which child, and which of that one's.
type Path = Vec<usize>;

pub struct Manager {
    id: String,
    /// Shelves as they were changed to be, that can't be saved like that.
    drafts: HashMap<String, Definition>,
    naming: Option<(Entity<Field>, Subscription)>,
    /// What conditions are typed in, for the shelf picked.
    typed: HashMap<Path, (Entity<Field>, Subscription)>,
    /// Asked whether to delete it, or to reset it.
    asked: Option<bool>,
    saved: bool,
    shown: Option<(Section, usize, usize)>,
    settings: ScrollHandle,
    preview: ScrollHandle,
}

/// A shelf's tab on its way to another place.
#[derive(Clone)]
struct Dragged(String, SharedString, Theme);

impl Render for Dragged {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let t = self.2;
        div().h_11().px_4().flex().items_center().rounded_lg().bg(t.base200).text_color(t.text).text_size(px(14.)).font_family("Inter").font_weight(FontWeight::SEMIBOLD).raised(&t, Styled::shadow_lg).child(self.1.clone())
    }
}

fn group_at<'a>(filters: &'a mut Filters, path: &[usize]) -> Option<&'a mut Filters> {
    let Some((first, rest)) = path.split_first() else { return Some(filters) };
    match filters.children.get_mut(*first)? {
        Node::Group(g) => group_at(g, rest),
        Node::Rule(_) => None,
    }
}

fn rule_at<'a>(filters: &'a mut Filters, path: &[usize]) -> Option<&'a mut Rule> {
    let (last, above) = path.split_last()?;
    match group_at(filters, above)?.children.get_mut(*last)? {
        Node::Rule(r) => Some(r),
        Node::Group(_) => None,
    }
}

/// The conditions with something typed in them.
fn typed(filters: &Filters, path: &Path, out: &mut Vec<(Path, String, bool)>) {
    for (i, node) in filters.children.iter().enumerate() {
        let path: Path = path.iter().copied().chain([i]).collect();
        match node {
            Node::Group(g) => typed(g, &path, out),
            Node::Rule(r) if is_typed(r) => {
                let text = r.value.as_ref().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned)).unwrap_or_default();
                out.push((path, text, r.kind == "date" && r.operator != "withinLast"));
            }
            Node::Rule(_) => {}
        }
    }
}

fn is_typed(rule: &Rule) -> bool {
    let picked = bookshelves::field_of(&rule.field).is_some_and(|f| !f.choices.is_empty());
    !["set", "unset"].contains(&&*rule.operator) && !picked && rule.kind != "boolean"
}

fn labels(all: &[(&'static str, &'static str)]) -> Vec<(SharedString, SharedString)> {
    all.iter().map(|(value, label)| ((*value).into(), (*label).into())).collect()
}

impl Readest {
    pub fn open_bookshelves(&mut self, cx: &mut Context<Self>) {
        let id = bookshelves::shelves(&self.settings)[0].definition.id.clone();
        self.dialog = Some(Dialog::Bookshelves(Box::new(Manager {
            id: String::new(), drafts: HashMap::new(), naming: None, typed: HashMap::new(), asked: None, saved: false, shown: None,
            settings: ScrollHandle::new(), preview: ScrollHandle::new(),
        })));
        self.pick_shelf(id, cx);
    }

    fn manager(&mut self) -> Option<&mut Manager> {
        if let Some(Dialog::Bookshelves(m)) = &mut self.dialog { Some(m) } else { None }
    }

    /// The shelves, those changed as they are now.
    fn all_shelves(&self, m: &Manager) -> Vec<Shelf> {
        let mut all = bookshelves::shelves(&self.settings);
        for s in &mut all {
            if let Some(draft) = m.drafts.get(&s.definition.id) {
                s.definition = draft.clone();
            }
        }
        all
    }

    fn pick_shelf(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(m) = self.manager() else { return };
        if m.id != id {
            m.settings.set_offset(Default::default());
            m.preview.set_offset(Default::default());
        }
        (m.id, m.naming, m.asked) = (id, None, None);
        self.redo_shelf(cx);
        cx.notify();
    }

    /// Works out again what is typed in, and what is on the shelf.
    fn redo_shelf(&mut self, cx: &mut Context<Self>) {
        let Some(Dialog::Bookshelves(m)) = &self.dialog else { return };
        let Some(shelf) = self.all_shelves(m).into_iter().find(|s| s.definition.id == m.id) else { return };
        let mut fields = Vec::new();
        typed(&shelf.definition.filters, &Path::new(), &mut fields);
        let shown = {
            let library = lock(&self.library);
            shelf::preview(library.on_shelf(), &self.settings, &shelf.definition, &self.shelf.pace)
        };
        let mut old = std::mem::take(&mut self.manager().expect("the dialog").typed);
        let mut new = HashMap::new();
        for (path, text, is_date) in fields {
            let kept = old.remove(&path).unwrap_or_else(|| {
                let field = cx.new(|cx| Field::new(if is_date { "YYYY-MM-DD" } else { "" }, cx));
                let at = path.clone();
                let heard = cx.subscribe(&field, move |this, field, typed: &Typed, cx| {
                    if matches!(typed, Typed::Changed) {
                        let text = field.read(cx).text().to_owned();
                        this.type_condition(&at, &text, cx);
                    }
                });
                (field, heard)
            });
            if kept.0.read(cx).text() != text && !matches!(text.parse::<f64>(), Ok(n) if kept.0.read(cx).text().trim().parse() == Ok(n)) {
                kept.0.update(cx, |f, cx| f.set(text, cx));
            }
            new.insert(path, kept);
        }
        let m = self.manager().expect("the dialog");
        (m.typed, m.shown) = (new, Some(shown));
    }

    fn type_condition(&mut self, path: &[usize], text: &str, cx: &mut Context<Self>) {
        let path = path.to_vec();
        let value = |rule: &Rule| match (rule.kind == "number" || rule.operator == "withinLast", text.trim().parse::<f64>()) {
            (true, Ok(n)) if n.is_finite() => Some(if n.fract() == 0. && n.abs() < 1e15 { serde_json::json!(n as i64) } else { serde_json::json!(n) }),
            (true, _) => None,
            _ => Some(serde_json::json!(text)),
        };
        self.edit_shelf(cx, move |d| {
            if let Some(rule) = rule_at(&mut d.filters, &path) {
                rule.value = value(rule);
            }
        });
    }

    /// Changes the shelf picked, and saves it if it makes sense like that.
    fn edit_shelf(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Definition)) {
        let Some(Dialog::Bookshelves(m)) = &self.dialog else { return };
        let all = self.all_shelves(m);
        let Some(shelf) = all.iter().find(|s| s.definition.id == m.id) else { return };
        let mut new = shelf.definition.clone();
        if shelf.by_hand {
            new.sort = Sort::new("custom", true);
        }
        change(&mut new);
        // An order made by hand stands beside the sort it was made from.
        let by_hand = new.sort.by == "custom" && new.use_global_sort == Some(false);
        if new.sort.by == "custom" {
            new.sort = if shelf.by_hand { shelf.definition.sort.clone() } else { Sort::new("updated", false) };
        }
        if new == shelf.definition && by_hand == shelf.by_hand {
            return;
        }
        // The last shelf that shows can't be hidden.
        if !new.enabled && all.iter().all(|s| s.definition.id == new.id || !s.definition.enabled) {
            return;
        }
        let fine = new.problem().is_none();
        if fine {
            self.set(|s| bookshelves::save(&mut s.replicas, &new, by_hand));
            self.sync.ask(Do::Changed);
        }
        let m = self.manager().expect("the dialog");
        m.saved = fine;
        if fine { m.drafts.remove(&new.id); } else { m.drafts.insert(new.id.clone(), new); }
        self.redo_shelf(cx);
        cx.notify();
    }

    fn move_shelf(&mut self, id: &str, to: usize, cx: &mut Context<Self>) {
        self.set(|s| bookshelves::put(s, id, to));
        self.sync.ask(Do::Changed);
        cx.notify();
    }

    fn name_shelf(&mut self, id: &str, name: String, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_shelf(id.to_owned(), cx);
        let field = cx.new(|cx| Field::new("Bookshelf name", cx));
        field.update(cx, |f, cx| f.set(name.clone(), cx));
        let heard = cx.subscribe_in(&field, window, move |this, field, typed: &Typed, window, cx| {
            let done = match typed {
                Typed::Changed => return,
                Typed::Escape => None,
                Typed::Enter | Typed::Next(_) => Some(field.read(cx).text().trim().to_owned()),
            };
            this.named_shelf(done, cx);
            this.focus.focus(window, cx);
        });
        field.focus_handle(cx).focus(window, cx);
        if let Some(m) = self.manager() {
            m.naming = Some((field, heard));
        }
    }

    fn named_shelf(&mut self, name: Option<String>, cx: &mut Context<Self>) {
        if let Some(m) = self.manager() {
            m.naming = None;
        }
        if let Some(name) = name {
            self.edit_shelf(cx, |d| {
                if name != d.title() && (!name.is_empty() || d.is_built_in()) {
                    d.name = name.chars().take(120).collect();
                }
            });
        }
        cx.notify();
    }

    pub fn render_bookshelves(&self, m: &Manager, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let all = self.all_shelves(m);
        let Some(now) = all.iter().find(|s| s.definition.id == m.id) else { return div().into_any_element() };
        let room = Self::room(window);
        let wide = room.width >= px(1024.);
        let left = div()
            .id("shelf-settings")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&m.settings)
            .child(div().pr_4().pb_2().flex().flex_col().gap_4().child(self.render_shelf_settings(now, &all, window, cx)));
        // Its bar has the space beside it.
        let left = div().relative().flex_1().min_w_0().min_h_0().when(wide, |el| el.mr(px(-16.))).child(left).child(ui::scroll_bar("shelf-settings-bar", ui::Scroll::Area(m.settings.clone()), ui::Bar::Pages));
        let across = f32::from(room.width) - 48.;
        let pane = if wide { ((across - 24.) / 2.).floor() } else { across };
        let left = if wide { left } else { left.w(px(across + 16.)) };
        let body = div().flex_1().min_h_0().px_6().pb_2().pt_2().flex().map(|el| if wide { el.gap_6() } else { el.flex_col().gap_4() }).child(left).child(self.render_preview(m, now, pane, room.height.into(), window, cx));
        let asked = m.asked.map(|delete| self.render_ask(delete, now, cx));
        if self.slim {
            let title = now.definition.title().to_owned();
            let inside = div().relative().flex_1().min_h_0().flex().flex_col().child(self.sheet_head(title, 1., cx)).child(self.render_shelf_tabs(m, &all, window, cx)).child(body).children(asked);
            return self.sheet_dialog(1., t.base100, inside, cx);
        }
        let all = div()
            .size_full()
            .occlude()
            .flex()
            .flex_col()
            .bg(t.solid)
            .opacity(t.boxes)
            .child(self.render_shelf_tabs(m, &all, window, cx))
            .child(body)
            .children(asked);
        // Behind it is the shade of any dialog, while it comes and goes.
        div().absolute().inset_0().bg(if t.eink || t.boxes == 1. && t.large == 1. { gpui::transparent_black() } else { gpui::black().opacity(0.5) }).child(ui::springs(crate::motion::DIALOG, ui::zoomed(t.large, all))).into_any_element()
    }

    fn render_shelf_tabs(&self, m: &Manager, all: &[Shelf], window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let (t, slim) = (self.theme, self.slim);
        // Only the one picked says its name when there is no room for all.
        let names: usize = all.iter().map(|s| s.definition.title().chars().count()).sum();
        let track = ui::Track::default();
        let tight = names as f32 * 8. + all.len() as f32 * 62. + 320. > f32::from(Self::room(window).width);
        let tabs: Vec<_> = all.iter().enumerate().map(|(i, s)| {
            let d = &s.definition;
            let on = d.id == m.id;
            let name = SharedString::from(d.title().to_owned());
            let sign = match d.id.as_str() {
                "recent" => "MdHistory",
                "default" => "MdLibraryBooks",
                "audiobooks" => "MdHeadphones",
                "podcasts" => "MdPodcasts",
                "finished" => "MdTaskAlt",
                _ => "MdCollectionsBookmark",
            };
            if let Some((field, _)) = m.naming.as_ref().filter(|_| on) {
                return div().h_11().w(px(208.)).flex().items_center().child(ui::input(field, &t).w_full()).into_any_element();
            }
            let (id, to_name, named) = (d.id.clone(), d.id.clone(), name.to_string());
            let (again, again_named) = (to_name.clone(), named.clone());
            let hint = if d.enabled { format!("{name} · Drag to reorder") } else { format!("{name} (disabled) · Drag to reorder") };
            div()
                .id(SharedString::from(format!("tab {}", d.id)))
                .role(gpui::Role::Tab)
                .aria_label(name.clone())
                .aria_selected(on)
                .h_11()
                .max_w(px(256.))
                .map(|el| if slim { el.w(px(if on { 88. } else { 44. })) } else { el.px_3() })
                .flex()
                .flex_none()
                .items_center()
                .when(!slim, |el| el.gap_2())
                .rounded_lg()
                .lined(&t)
                .cursor_pointer()
                .font_weight(FontWeight::SEMIBOLD)
                .map(|el| if on { track.here(el, &t, t.base200) } else { el.hover(move |s| s.bg(t.base300.opacity(0.6))) }).fades(t)
                .child(div().when(slim, |el| el.w_11()).flex().flex_none().justify_center().child(icon(sign, 20., if d.enabled { t.text } else { t.faint(0.5) })))
                .when(!slim && (on || !tight), |el| el.child(div().min_w_0().truncate().when(on && t.eink, |el| el.underline()).child(name.clone())))
                .when(on, |el| {
                    el.child(ui::button("MdEdit", ui::exact(16.), "Rename bookshelf", &t).size_11().on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.name_shelf(&to_name, named.clone(), window, cx);
                    })))
                })
                .when(!on, |el| el.tooltip(ui::tip(hint, &t)))
                .on_click(cx.listener(move |this, e: &gpui::ClickEvent, window, cx| {
                    if e.click_count() == 2 {
                        this.name_shelf(&again, again_named.clone(), window, cx);
                    } else {
                        this.pick_shelf(again.clone(), cx);
                    }
                }))
                .on_drag(Dragged(id.clone(), name, t), |d, _, _, cx| cx.new(|_| d.clone()))
                .drag_over::<Dragged>(move |s, _, _, _| s.bg(t.base300))
                .on_drop(cx.listener(move |this, d: &Dragged, _, cx| {
                    if d.0 != id {
                        let dragged = d.0.clone();
                        this.move_shelf(&dragged, i, cx);
                    }
                }))
                .map(|el| track.glides(SharedString::from(format!("way of {}", d.id)), el))
        }).collect();
        let picked = SharedString::from(m.id.clone());
        let mark = track.mark("shelf picked", picked, &t, t.base200, 8.);
        let add = ui::button("MdAdd", ui::exact(20.), "Add bookshelf", &t).size_11().rounded_full().border_1().border_color(if t.eink { t.text } else { t.base200 }).on_click(cx.listener(|this, _, _, cx| {
            let mut id = String::new();
            this.set(|s| id = bookshelves::add(s));
            this.sync.ask(Do::Changed);
            this.pick_shelf(id, cx);
            if let Some(m) = this.manager() {
                m.saved = true;
            }
        }));
        let wrong = m.drafts.iter().find_map(|(id, d)| Some(format!("{}: {}", all.iter().find(|s| s.definition.id == *id)?.definition.title(), d.problem()?)));
        let state = match wrong {
            Some(wrong) => div().text_color(if t.eink { t.text } else { t.error() }).child(wrong),
            None => div().text_color(t.faint(0.65)).child(if m.saved { "Saved" } else { "" }),
        };
        if slim {
            return div().flex_none().px_6().py_2().flex().flex_wrap().justify_center().items_center().gap_2().relative().children(mark).children(tabs).child(add).child(state.w_full().min_h_5().text_size(px(14.)).line_height(px(20.)).text_right()).into_any_element();
        }
        crate::drags_window(div().id("shelf-tabs"))
            .flex_none()
            .min_h(px(60.))
            .px_3()
            .pt_3()
            .pb_1()
            .flex()
            .items_center()
            .gap_2()
            .child(div().flex_1().min_w_0())
            .child(div().occlude().flex().flex_wrap().justify_center().items_center().gap_2().relative().children(mark).children(tabs).child(add))
            .child(state.flex_1().min_w(px(64.)).max_w(px(280.)).text_right().line_clamp(2))
            .child(ui::round("MdClose", 24., 16., "Close", &t).occlude().bg(t.base300.opacity(0.65)).on_click(cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                cx.notify();
            })))
            .into_any_element()
    }

    /// Something of the shelf that is on or off.
    fn on_shelf(&self, label: &'static str, on: bool, able: bool, cx: &mut Context<Self>, set: fn(&mut Definition, bool)) -> AnyElement {
        self.on_shelf_noted(label, String::new(), on, able, cx, set)
    }

    fn on_shelf_noted(&self, label: &'static str, note: String, on: bool, able: bool, cx: &mut Context<Self>, set: fn(&mut Definition, bool)) -> AnyElement {
        let control = ui::switch_if(able, false, label, on, &self.theme)
            .map(|el| if able { el.on_click(cx.listener(move |this, _, _, cx| this.edit_shelf(cx, |d| set(d, !on)))) } else { el.cursor_default() });
        let line = ui::noted(label, note, control, &self.theme);
        if able { line } else { div().w_full().opacity(0.5).child(line).into_any_element() }
    }

    fn pick_on_shelf(
        &self, label: &'static str, now: &str, options: Vec<(SharedString, SharedString)>, able: bool, cx: &mut Context<Self>, set: fn(&mut Definition, String),
    ) -> AnyElement {
        let line = row(label, div().max_w(relative(0.6)).child(self.value(able, label, now, options, cx, move |this, value, cx| this.edit_shelf(cx, |d| set(d, value)))));
        if able { line } else { div().w_full().opacity(0.5).child(line).into_any_element() }
    }

    fn render_shelf_settings(&self, now: &Shelf, all: &[Shelf], window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (t, d) = (self.theme, &now.definition);
        let is = |o: Option<bool>| o == Some(true);
        let last = d.enabled && all.iter().filter(|s| s.definition.enabled).count() == 1;
        let boxed = |rows: Vec<AnyElement>| card(rows, &t).border_1().border_color(if t.eink { t.text } else { t.base200 });
        // What is off is left out: a Readest from before these takes no shelf that has them.
        let looks = boxed(vec![
            self.on_shelf("Enabled", d.enabled, !last, cx, |d, on| d.enabled = on),
            self.on_shelf("Carousel layout", d.layout == "carousel", true, cx, |d, on| d.layout = if on { "carousel" } else { "grid" }.into()),
            self.on_shelf("Hide covers", is(d.hide_covers), true, cx, |d, on| d.hide_covers = Some(on)),
            self.pick_on_shelf("Book covers", d.cover_fit.as_deref().unwrap_or("crop"), labels(&[("crop", "Crop"), ("fit", "Fit")]), true, cx, |d, v| d.cover_fit = Some(v)),
            self.on_shelf("Skeuomorphic covers", is(d.skeuomorphic_covers), true, cx, |d, on| d.skeuomorphic_covers = Some(on)),
            self.on_shelf("Plain placeholder covers", is(d.plain_placeholder_covers), true, cx, |d, on| d.plain_placeholder_covers = on.then_some(true)),
            self.on_shelf("Cover only", is(d.cover_only), true, cx, |d, on| d.cover_only = on.then_some(true)),
            self.on_shelf("Show page count", is(d.show_page_count), true, cx, |d, on| d.show_page_count = on.then_some(true)),
        ]);
        let global = d.use_global_grouping != Some(false);
        let by = if global { &self.settings.library_group_by } else { d.group_by.as_ref().unwrap_or(&self.settings.library_group_by) };
        let grouping = framed("Grouping", &t, div().pl_4().child(lines(vec![
            self.on_shelf("Use global grouping", global, true, cx, |d, on| d.use_global_grouping = Some(on)),
            self.pick_on_shelf("Group by", by, labels(&GROUP_LABELS), !global, cx, |d, v| d.group_by = Some(v)),
        ], &t)));
        let global = d.use_global_sort != Some(false);
        let s = &d.sort;
        let ((sort, up), then) = match (global, now.by_hand) {
            (true, _) => shelf::sorted_by(&self.settings),
            (_, true) => (("custom", true), None),
            _ => ((&*s.by, s.ascending), Some((&*s.then_by, s.then_ascending))),
        };
        let sort = if global && self.settings.library_sort_custom { "custom" } else { sort };
        let (then, then_up) = then.unwrap_or(("none", true));
        let known: Vec<_> = SORT_LABELS.into_iter().filter(|s| s.0 != "size").collect();
        let sorts = labels(&known);
        let thens = [("none".into(), "None".into())].into_iter().chain(labels(&known).into_iter().filter(|s| s.0 != "custom")).collect();
        let own = !global && !now.by_hand;
        let sorting = framed("Sorting", &t, div().pl_4().child(lines(vec![
            self.on_shelf("Use global sorting", global, true, cx, |d, on| d.use_global_sort = Some(on)),
            self.pick_on_shelf("Sort by", sort, sorts, !global, cx, |d, v| d.sort.by = v),
            self.on_shelf("Ascending", up, own, cx, |d, on| d.sort.ascending = on),
            self.pick_on_shelf("Then by", then, thens, own, cx, |d, v| d.sort.then_by = v),
            self.on_shelf("Secondary sort ascending", then_up, own && then != "none", cx, |d, on| d.sort.then_ascending = on),
        ], &t)));
        let mut alone = d.clone();
        (alone.exclusive, alone.include_exclusive_books) = (true, false);
        let first = all.iter().find(|s| s.definition.id == "finished" && s.definition.enabled && s.definition.exclusive);
        let about = match first {
            _ if d.id == "finished" => "Matching books take priority over other exclusive shelves".to_owned(),
            Some(f) => format!("“{}” takes priority, then exclusive shelves follow tab order", f.definition.title()),
            None => "Matching books belong to the first enabled exclusive shelf".to_owned(),
        };
        let sharing = boxed(vec![
            self.on_shelf_noted("Exclusive", about, d.exclusive, d.exclusive || alone.problem().is_none(), cx, |d, on| {
                (d.exclusive, d.include_exclusive_books) = (on, d.include_exclusive_books && !on);
            }),
            self.on_shelf("Include books from exclusive shelves", d.include_exclusive_books, !d.exclusive, cx, |d, on| d.include_exclusive_books = on),
        ]);
        let ask = |label: &'static str, delete: bool, color: gpui::Hsla, cx: &mut Context<Self>| {
            ui::link(label, color).h_11().text_size(px(14.)).flex().items_center().on_click(cx.listener(move |this, _, _, cx| {
                if let Some(m) = this.manager() {
                    m.asked = Some(delete);
                }
                cx.notify();
            }))
        };
        let red = if t.eink { t.text } else { t.error() };
        div()
            .flex()
            .flex_col()
            .gap_4()
            .child(looks)
            .child(self.render_filters(&d.filters, Path::new(), window, cx))
            .child(grouping)
            .child(sorting)
            .child(sharing)
            .child(
                div().pr_4().flex().justify_end().gap_8().child(ask("Reset", false, t.text, cx)).when(!d.is_built_in() && !last, |el| el.child(ask("Delete", true, red, cx))),
            )
    }

    fn render_filters(&self, group: &Filters, path: Path, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let deep = path.len();
        let at = path.clone();
        let matching = self.select(
            format!("Match {path:?}"), &group.r#match, labels(&[("all", "All conditions (AND)"), ("any", "Any condition (OR)")]), true, cx,
            move |this, v, cx| this.edit_shelf(cx, |d| if let Some(g) = group_at(&mut d.filters, &at) { g.r#match = v }),
        );
        let help = "Use Add condition to choose a field, a comparison, and a value. All conditions (AND) requires every condition to match. Any condition (OR) requires at least one match. Use Add filter group to nest conditions with their own AND or OR setting.";
        let children: Vec<_> = group.children.iter().enumerate().map(|(i, node)| {
            let own: Path = path.iter().copied().chain([i]).collect();
            let (inside, label) = match node {
                Node::Group(g) => (self.render_filters(g, own, window, cx), "Remove filter group"),
                Node::Rule(r) => (self.render_rule(r, own, window, cx), "Remove condition"),
            };
            let above = path.clone();
            let remove = ui::button("IoMdCloseCircleOutline", 20., label, &t).id(SharedString::from(format!("{label} {above:?} {i}")));
            div().flex().items_start().gap_2().child(div().flex_1().min_w_0().child(inside)).child(remove.mt(px(6.)).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(m) = this.manager() {
                    m.typed.clear();
                }
                this.edit_shelf(cx, |d| if let Some(g) = group_at(&mut d.filters, &above) { drop(g.children.remove(i)) });
            })))
        }).collect();
        let add = |label: &'static str, node: fn() -> Node, cx: &mut Context<Self>| {
            let path = path.clone();
            let el = ui::link(label, t.text).id(SharedString::from(format!("{label} {path:?}")));
            el.h_11().flex().items_center().on_click(cx.listener(move |this, _, _, cx| this.edit_shelf(cx, |d| if let Some(g) = group_at(&mut d.filters, &path) { g.children.push(node()) })))
        };
        let inside = div()
            .px_4()
            .py_3()
            .child(
                div().mb_3().flex().items_center().gap_2().child("Match").child(matching.w(px(230.))).child(div().flex_1()).child(
                    div().id(("help", deep)).size_11().flex().items_center().justify_center().child(icon("MdInfoOutline", 20., t.faint(0.75))).tooltip(ui::tip(help, &t)),
                ),
            )
            .child(div().flex().flex_col().gap_3().children(children))
            .when(group.children.is_empty(), |el| {
                el.child(div().py_2().text_color(t.faint(0.6)).child(if deep > 0 { "Add a condition to this group" } else { "No filters: matches all books" }))
            })
            .child(
                div().mt_2().flex().flex_wrap().gap_6()
                    .child(add("Add condition", || Node::Rule(Rule::new(&FIELDS[0])), cx))
                    .when(deep < 6, |el| el.child(add("Add filter group", || Node::Group(Filters::new("any")), cx))),
            );
        framed(if deep > 0 { "Filter group" } else { "Filters" }, &t, inside)
    }

    fn render_rule(&self, rule: &Rule, path: Path, window: &Window, cx: &mut Context<Self>) -> Div {
        let edit = |change: fn(&mut Rule, String), fresh: bool| {
            let path = path.clone();
            move |this: &mut Self, value: String, cx: &mut Context<Self>| {
                if let Some(m) = this.manager().filter(|_| fresh) {
                    m.typed.remove(&path);
                }
                this.edit_shelf(cx, |d| if let Some(r) = rule_at(&mut d.filters, &path) { change(r, value) });
            }
        };
        let mut fields: Vec<(SharedString, SharedString)> = FIELDS.iter().map(|f| (f.id.into(), f.label.into())).collect();
        if bookshelves::field_of(&rule.field).is_none() {
            // A column of Calibre's, or something newer than this app.
            fields.insert(0, (rule.field.clone().into(), rule.field.trim_start_matches("calibre:").to_owned().into()));
        }
        let field = self.select(format!("Filter field {path:?}"), &rule.field, fields, true, cx, edit(|r, v| if let Some(f) = bookshelves::field_of(&v) { *r = Rule::new(f) }, true));
        let can = bookshelves::operators(&rule.field, &rule.kind);
        let known: Vec<_> = can.iter().filter_map(|o| OPERATOR_LABELS.iter().find(|l| l.0 == *o).copied()).collect();
        let operator = self.select(format!("Filter comparison {path:?}"), &rule.operator, labels(&known), true, cx, edit(|r, v| {
            if v == "withinLast" {
                (r.value, r.unit) = (Some(serde_json::json!(30)), Some("days".into()));
            } else if r.operator == "withinLast" {
                (r.value, r.unit) = (None, None);
            }
            r.operator = v;
        }, true));
        let choices = bookshelves::field_of(&rule.field).map(|f| f.choices).filter(|c| !c.is_empty());
        let value = match (&*rule.operator, choices) {
            ("set" | "unset", _) => div(),
            (_, Some(choices)) => {
                let now = rule.value.as_ref().and_then(|v| v.as_str()).unwrap_or_default().to_owned();
                self.select(format!("Filter value {path:?}"), &now, labels(choices), true, cx, edit(|r, v| r.value = Some(v.into()), false))
            }
            _ if rule.kind == "boolean" => {
                let now = if rule.value == Some(false.into()) { "false" } else { "true" };
                self.select(format!("Filter value {path:?}"), now, labels(&[("true", "Yes"), ("false", "No")]), true, cx, edit(|r, v| r.value = Some((v == "true").into()), false))
            }
            (operator, _) => {
                let input = self.render_typed(rule, &path, window, cx);
                if operator != "withinLast" {
                    input
                } else {
                    let units = labels(&[("days", "Days"), ("months", "Months"), ("years", "Years")]);
                    let unit = self.select(format!("Time unit {path:?}"), rule.unit.as_deref().unwrap_or("days"), units, true, cx, edit(|r, v| r.unit = Some(v), false));
                    div().flex().gap_2().child(input.w(px(64.)).flex_none()).child(unit.flex_1().min_w_0())
                }
            }
        };
        let cell = |el: Div| div().flex_1().min_w_0().child(el.w_full());
        div().flex().gap_2().child(cell(field)).child(cell(operator)).child(cell(value))
    }

    /// The box a condition's value is typed in, and what the library has that begins like that.
    fn render_typed(&self, rule: &Rule, path: &Path, window: &Window, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let Some(Dialog::Bookshelves(m)) = &self.dialog else { return div() };
        let Some((field, _)) = m.typed.get(path) else { return div() };
        let text = field.read(cx).text().to_lowercase();
        let found = if field.focus_handle(cx).is_focused(window) { bookshelves::suggestions(lock(&self.library).books(), &rule.field) } else { Vec::new() };
        let fits: Vec<_> = found.into_iter().filter(|s| s.to_lowercase().contains(&text) && s.to_lowercase() != text).take(8).collect();
        let menu = (!fits.is_empty()).then(|| {
            ui::drop_down(gpui::Anchor::TopLeft, ui::menu(&t).w(px(240.)).children(fits.into_iter().map(|s| {
                let field = field.clone();
                let path = path.clone();
                ui::item(s.clone(), "", &t).py(px(6.)).on_mouse_down(MouseButton::Left, cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    field.update(cx, |f, cx| f.set(s.clone(), cx));
                    this.type_condition(&path, &s, cx);
                }))
            })))
        });
        div().relative().child(ui::input(field, &t).w_full()).children(menu)
    }

    fn render_preview(&self, m: &Manager, now: &Shelf, across: f32, high: f32, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let (books, matching) = m.shown.as_ref().map_or((0, 0), |s| (s.1, s.2));
        let aside = if self.slim { 8. } else { 4. };
        let body = match m.shown.as_ref().filter(|s| !s.0.items.is_empty()) {
            Some((section, ..)) => {
                let wide = (across - 2. - 2. * aside) * 2.;
                let columns = self.columns(wide);
                let cell = ((wide - 16.) / columns as f32).floor();
                let one = std::slice::from_ref(section);
                self.render_stream("preview", one, &self.rows(one, (cell, columns), false, window), &m.preview, (high * 2., cell), true, window, cx).into_any_element()
            }
            None => {
                let title = now.definition.title().to_owned();
                div().size_full().px(px(crate::stream::edge())).text_size(px(14.)).line_height(px(20.))
                    .child(div().h(px(if self.slim { 32. } else { 40. })).pt(px(if self.slim { 8. } else { 16. })).font_weight(FontWeight::SEMIBOLD).child(title.clone()))
                    .child(div().py_8().text_color(t.faint(0.6)).child(format!("No books in {title}"))).into_any_element()
            }
        };
        div()
            .flex_1()
            .min_w_0()
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded_lg()
            .border_1()
            .border_color(if t.eink { t.text } else { t.base200 })
            .child(
                div().flex_none().px_4().pt_4().child(div().text_size(px(ui::em(14.))).line_height(px(ui::em(21.))).font_weight(FontWeight::SEMIBOLD).child("Live preview")).child(
                    div().mt_1().text_size(px(14.)).line_height(px(20.)).text_color(t.faint(0.7)).child(format!("{books} displayed · {matching} matching · {} excluded", matching - books.min(matching))),
                ),
            )
            .child(div().relative().flex_1().min_h_0().px(px(aside)).child(ui::Halved(body)).child(ui::scroll_bar("preview-bar", ui::Scroll::Area(m.preview.clone()), ui::Bar::Pages)))
    }

    fn render_ask(&self, delete: bool, now: &Shelf, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let name = now.definition.title().to_owned();
        let (title, does) = if delete { ("Delete bookshelf?", "Delete") } else { ("Reset bookshelf?", "Reset") };
        let text = if delete {
            format!("Delete “{name}”? Your books will stay in the library.")
        } else {
            format!("Restore the settings for “{name}”? Its name and position will stay the same. Your books will not change.")
        };
        let back = |this: &mut Self| if let Some(m) = this.manager() { m.asked = None };
        div().absolute().inset_0().occlude().flex().items_center().justify_center().when(!t.eink, |el| el.bg(gpui::hsla(0., 0., 0., 0.5))).child(
            ui::dialog_box(448., &t)
                .p_6()
                .child(div().text_center().font_weight(FontWeight::BOLD).child(title))
                .child(div().mt_4().child(text))
                .child(
                    div()
                        .mt_6()
                        .flex()
                        .justify_end()
                        .gap_2()
                        .child(ui::plate("Cancel", t.base200, t.text, &t).on_click(cx.listener(move |this, _, _, cx| {
                            back(this);
                            cx.notify();
                        })))
                        .child(ui::plate(does, if delete { t.error() } else { t.text }, if delete { theme::hsla(theme::ERROR[1]) } else { t.base100 }, &t).on_click(cx.listener(
                            move |this, _, _, cx| if delete { this.delete_shelf(cx) } else { this.reset_shelf(cx) },
                        ))),
                ),
        )
    }

    fn delete_shelf(&mut self, cx: &mut Context<Self>) {
        let Some(id) = self.manager().map(|m| { m.drafts.remove(&m.id); m.id.clone() }) else { return };
        self.set(|s| bookshelves::delete(&mut s.replicas, &id));
        self.sync.ask(Do::Changed);
        self.pick_shelf(bookshelves::DEFAULT.into(), cx);
    }

    /// Back to how it comes. What is on a shelf of the reader's own is what it is: that stays.
    fn reset_shelf(&mut self, cx: &mut Context<Self>) {
        let others = bookshelves::shelves(&self.settings);
        let fresh = bookshelves::defaults(&Default::default());
        if let Some(m) = self.manager() {
            (m.asked, m.typed) = (None, HashMap::new());
        }
        self.edit_shelf(cx, |d| {
            let new = fresh.into_iter().find(|f| f.id == d.id).unwrap_or_else(|| {
                let mut new = Definition::new(&d.id, &d.name);
                (new.filters, new.exclusive, new.include_exclusive_books) = (d.filters.clone(), d.exclusive, d.include_exclusive_books);
                new
            });
            let alone = others.iter().all(|s| s.definition.id == d.id || !s.definition.enabled);
            let (enabled, name) = (new.enabled || alone, std::mem::take(&mut d.name));
            *d = new;
            (d.enabled, d.name) = (enabled, name);
        });
        cx.notify();
    }
}

/// A box with its name on its upper edge.
fn framed(name: &'static str, t: &Theme, inside: Div) -> Div {
    let line = if t.eink { t.text } else { t.base200 };
    let name = div().absolute().top(px(-10.)).left_3().px_1().bg(t.base100).child(name);
    div().relative().mt_2().child(inside.rounded_lg().border_1().border_color(line)).child(name)
}

fn lines(rows: Vec<AnyElement>, t: &Theme) -> Stateful<Div> {
    let line = if t.eink { t.text } else { t.base200 };
    let row = |(i, row): (usize, AnyElement)| div().min_h(px(56.)).pr_4().flex().items_center().when(i > 0, |d| d.border_t_1().border_color(line)).child(row);
    div().id("lines").flex().flex_col().children(rows.into_iter().enumerate().map(row))
}
