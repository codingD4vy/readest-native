//! The library: covers in a grid or a list, found, grouped and picked as in Readest.

use crate::{
    Menu, Readest,
    dialogs::Dialog,
    drags_window,
    field::{Field, Typed},
    theme::{self, Theme},
    ui::{self, Scroll, icon, item, rule, shadow},
};
use gpui::{
    Anchor, AnyElement, App, ClickEvent, Context, Div, Entity, Focusable, FontWeight, KeyDownEvent, MouseButton, MouseDownEvent,
    ObjectFit, ScrollStrategy, SharedString, Stateful, UniformListScrollHandle, Window, div, img, prelude::*, px, uniform_list,
};
use readest_core::{
    library::{Book, Settings, Shared, lock},
    shelf::{self, Item},
    sync::Do,
};
use std::{
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::Arc,
};

/// A cover's height by its width.
const COVER: f32 = 41. / 28.;

pub struct Shelf {
    search: Entity<Field>,
    /// The folder, series or author that is open; or none.
    group: String,
    items: Arc<Vec<Item>>,
    /// Set when `items` have to be worked out again.
    pub stale: bool,
    /// The books picked, in select mode.
    pub picked: Option<HashSet<String>>,
    covers: HashMap<String, PathBuf>,
    count: usize,
    scroll: UniformListScrollHandle,
}

/// What a book's progress is shown as.
pub fn percent(book: &Book) -> Option<String> {
    let (_, of) = book.progress.filter(|p| p.1 > 0.)?;
    Some(if of == 1. { "100%".into() } else { format!("{:.0}%", book.fraction()? * 100.) })
}

impl Shelf {
    pub fn new(window: &mut Window, cx: &mut Context<Readest>) -> Self {
        let search = cx.new(|cx| Field::new("Search Books...", cx));
        cx.subscribe_in(&search, window, |this, _, typed: &Typed, window, cx| {
            match typed {
                Typed::Changed => {
                    this.shelf.stale = true;
                    this.shelf.scroll.scroll_to_item(0, ScrollStrategy::Top);
                }
                Typed::Escape => {
                    this.shelf.search.update(cx, |f, cx| f.set("", cx));
                    this.shelf.stale = true;
                    this.focus.focus(window, cx);
                }
                Typed::Enter => {
                    let first = this.shelf.items.iter().find_map(|i| if let Item::Book(b) = i { Some(b.hash.clone()) } else { None });
                    if let Some(hash) = first.filter(|_| !this.shelf.search.read(cx).text().is_empty()) {
                        this.open_book(&hash, window, cx);
                    }
                }
                Typed::Next(_) => this.focus.focus(window, cx),
            }
            cx.notify();
        })
        .detach();
        Self {
            search, group: String::new(), items: Arc::default(), stale: true, picked: None, covers: HashMap::new(), count: 0,
            scroll: UniformListScrollHandle::new(),
        }
    }

    /// Books came, went or changed. A cover may be new.
    pub fn changed(&mut self, library: &Shared, cx: &mut App) {
        self.stale = true;
        let library = lock(library);
        self.count = library.books().count();
        for book in library.books() {
            let path = library.cover_path(&book.hash);
            if !self.covers.contains_key(&book.hash) && path.exists() {
                // It may have been looked for before it was there.
                cx.remove_asset::<gpui::ImgResourceLoader>(&path.clone().into());
                self.covers.insert(book.hash.clone(), path);
            }
        }
    }

    /// A cover came, or another one than there was.
    pub fn cover(&mut self, library: &Shared, hash: String, cx: &mut App) {
        let path = lock(library).cover_path(&hash);
        cx.remove_asset::<gpui::ImgResourceLoader>(&path.clone().into());
        self.covers.insert(hash, path);
    }

    /// The folder new books go in: the one that is open.
    pub fn folder(&self, settings: &Settings) -> Option<String> {
        (settings.library_group_by == "group" && !self.group.is_empty()).then(|| self.group.clone())
    }

    fn arrange(&mut self, library: &Shared, settings: &Settings, cx: &App) {
        if !std::mem::take(&mut self.stale) {
            return;
        }
        let library = lock(library);
        let query = self.search.read(cx).text();
        let mut items = shelf::arrange(library.books(), settings, query, &self.group);
        // The last book left the folder: back out of it.
        while items.is_empty() && !self.group.is_empty() && query.is_empty() {
            self.group.truncate(self.group.rfind('/').filter(|_| settings.library_group_by == "group").unwrap_or(0));
            items = shelf::arrange(library.books(), settings, query, &self.group);
        }
        self.items = Arc::new(items);
        if let Some(picked) = &mut self.picked {
            picked.retain(|hash| library.books().any(|b| b.hash == *hash));
        }
    }

    pub fn picked(&self) -> Vec<String> {
        self.picked.iter().flatten().cloned().collect()
    }
}

fn hashes(books: &[Arc<Book>]) -> Vec<String> {
    books.iter().map(|b| b.hash.clone()).collect()
}

impl Readest {
    pub fn shelf_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let (key, m) = (event.keystroke.key.as_str(), event.keystroke.modifiers);
        if !self.focus.is_focused(window) {
            return;
        }
        match key {
            "f" if m.secondary(cx) => self.shelf.search.focus_handle(cx).focus(window, cx),
            "s" if m.shift => self.pick_mode(self.shelf.picked.is_none()),
            "escape" if self.shelf.picked.is_some() => self.pick_mode(false),
            "escape" | "backspace" if !self.shelf.group.is_empty() => self.leave_group(),
            _ => {}
        }
    }

    pub fn pick_mode(&mut self, on: bool) {
        self.shelf.picked = on.then(HashSet::new);
    }

    fn leave_group(&mut self) {
        let up = self.shelf.group.rfind('/').filter(|_| self.settings.library_group_by == "group").unwrap_or(0);
        self.shelf.group.truncate(up);
        self.shelf.stale = true;
    }

    /// Picks these, or lets go of them if all are picked.
    fn pick_books(&mut self, hashes: &[String]) {
        let picked = self.shelf.picked.get_or_insert_default();
        if hashes.iter().all(|h| picked.contains(h)) {
            picked.retain(|h| !hashes.contains(h));
        } else {
            picked.extend(hashes.iter().cloned());
        }
    }

    pub fn set_status(&mut self, hashes: &[String], status: Option<&str>) {
        lock(&self.library).set_status(hashes, status);
        self.shelf.stale = true;
        self.sync.ask(Do::Changed);
    }

    /// Sends a book to the cloud, or gets it from there.
    pub fn transfer(&mut self, book: &Book, window: &mut Window, cx: &mut Context<Self>) {
        if self.account.is_none() {
            return self.sign_in(window, cx);
        }
        let hash = book.hash.clone();
        self.sync.ask(if book.downloaded_at.is_some() { Do::Upload(hash) } else { Do::Download(hash) });
        cx.notify();
    }

    pub fn render_shelf(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        self.shelf.arrange(&self.library, &self.settings, cx);
        crate::times::arrived();
        window.on_next_frame(|_, _| crate::times::shown());
        let t = self.theme;
        let width = f32::from(Self::room(window).width);
        let body = if self.shelf.count == 0 {
            self.render_empty(cx).into_any_element()
        } else if self.settings.library_view_mode == "list" {
            self.render_list(cx).into_any_element()
        } else {
            self.render_grid(width, cx).into_any_element()
        };
        let bar = Scroll::Area(self.shelf.scroll.0.borrow().base_handle.clone());
        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(t.base200)
            .child(self.render_shelf_header(window, cx))
            .when(!self.shelf.group.is_empty(), |el| el.child(self.render_group_header(cx)))
            .child(div().relative().flex_1().min_h_0().child(body).child(ui::scroll_bar("shelf-bar", bar, &t)))
            .when(self.shelf.picked.is_some() && self.dialog.is_none(), |el| el.child(self.render_pick_bar(cx)))
            .children(match self.menu.clone() {
                Some(Menu::OnBook(hash, at)) => self.book_menu(&hash, cx).map(|m| ui::menu_at(at, m).into_any_element()),
                Some(Menu::OnGroup(books, at)) => Some(ui::menu_at(at, self.group_menu(books, cx)).into_any_element()),
                _ => None,
            })
    }

    fn render_shelf_header(&self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let shelf = &self.shelf;
        let typed = !shelf.search.read(cx).text().is_empty();
        let (count, picking) = (shelf.count, shelf.picked.is_some());
        let hint = if count > 1 { format!("Search in {count} books...") } else { "Search Books...".into() };
        shelf.search.update(cx, |f, _| f.set_hint(hint));
        let faint = t.text.opacity(0.5);
        let search = div()
            .id("search")
            .occlude()
            .flex_1()
            .min_w_0()
            .h_7()
            .pl(px(6.))
            .pr(px(28.))
            .flex()
            .items_center()
            .rounded_full()
            .bg(t.base300.opacity(0.45))
            .child(div().w_8().flex().justify_center().child(icon("FaSearch", 14., t.text.opacity(0.55))))
            .child(div().ml(px(2.)).flex_1().min_w_0().h_5().font_weight(FontWeight::LIGHT).child(shelf.search.clone()))
            .when(typed, |el| {
                el.child(
                    ui::button("IoMdCloseCircle", 16., "Clear Search", &t).size_6().child(div()).on_click(cx.listener(|this, _, _, cx| {
                        this.shelf.search.update(cx, |f, cx| f.set("", cx));
                        this.shelf.stale = true;
                        cx.notify();
                    })),
                )
            })
            .child(div().mx_2().h_4().w(px(1.)).bg(t.text.opacity(0.35)))
            .child(
                div()
                    .relative()
                    .child(self.bar_icon("PiPlus", 20., "Import Books", Menu::Import(false), faint, cx).size_6())
                    .when(self.menu == Some(Menu::Import(false)), |el| el.child(ui::drop_down(Anchor::TopCenter, self.import_menu(cx)))),
            )
            .child(
                ui::button(if picking { "PiSelectionAllFill" } else { "PiSelectionAll" }, 24., "Select Books", &t)
                    .ml_3()
                    .rounded_full()
                    .opacity(0.6)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.pick_mode(!picking);
                        cx.notify();
                    })),
            );
        let all = shelf.picked.as_ref().is_some_and(|p| !p.is_empty() && p.len() == self.shown_books().len());
        drags_window(div().id("header"))
            .h_11()
            .flex_none()
            .pl_6()
            .pr(px(if self.window_buttons(window).is_some() { 16. } else { 24. }))
            .flex()
            .items_center()
            .gap(px(48.))
            .child(search)
            .child(if picking {
                ui::link(if all { "Deselect" } else { "Select All" }, t.text.opacity(0.85))
                    .occlude()
                    .w_20()
                    .text_center()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let books = if all { HashSet::new() } else { this.shown_books().into_iter().collect() };
                        this.shelf.picked = Some(books);
                        cx.notify();
                    }))
                    .into_any_element()
            } else {
                div()
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(
                        div()
                            .relative()
                            .child(self.bar_icon("PiDotsThreeCircle", 18., "View Menu", Menu::View, t.text, cx))
                            .when(self.menu == Some(Menu::View), |el| el.child(ui::drop_down(Anchor::TopRight, self.view_menu(window, cx)))),
                    )
                    .child(
                        div()
                            .relative()
                            .child(self.bar_icon("MdOutlineMenu", 18., "Settings Menu", Menu::App, t.text, cx))
                            .when(self.menu == Some(Menu::App), |el| el.child(ui::drop_down(Anchor::TopRight, self.app_menu(cx)))),
                    )
                    .children(self.window_buttons(window))
                    .into_any_element()
            })
    }

    /// A button in a title bar that opens a menu.
    pub fn bar_icon(
        &self, name: &'static str, size: f32, label: &'static str, menu: Menu, color: gpui::Hsla, cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let t = self.theme;
        let open = self.menu.as_ref() == Some(&menu);
        let button = if open { ui::mute_button(name, size, label.into(), &Theme { text: color, ..t }) } else { ui::button(name, size, label, &Theme { text: color, ..t }) };
        button
            .occlude()
            .border_1()
            .border_color(if open { t.text.opacity(0.08) } else { gpui::transparent_black() })
            .when(open, |b| b.bg(t.base300.opacity(0.5)))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.menu = Some(menu.clone());
                this.unfolded.clear();
                cx.notify();
            }))
    }

    fn import_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        ui::menu(&self.theme)
            .child(self.pick("From Local File", "IoFileTray", cx, |this, window, cx| this.choose_files(false, window, cx)))
            .child(self.pick("From Directory", "IoFileTray", cx, |this, window, cx| this.choose_files(true, window, cx)))
    }

    fn view_menu(&self, window: &Window, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (t, s) = (self.theme, &self.settings);
        let low = px(6.);
        let mode = |label: &'static str, mode: &'static str, cx: &mut Context<Self>| {
            let on = s.library_view_mode == mode;
            self.pick(label, ui::check(on), cx, move |this, _, _| this.set(|s| s.library_view_mode = mode.into())).py(low)
        };
        let group = |label: &'static str, by: &'static str, cx: &mut Context<Self>| {
            let on = s.library_group_by == by;
            self.pick(label, ui::check(on), cx, move |this, _, _| {
                this.set(|s| s.library_group_by = by.into());
                this.shelf.group.clear();
            })
            .py(low)
        };
        let list = s.library_view_mode == "list";
        let columns = self.columns(f32::from(Self::room(window).width));
        let sorts = {
            // The one in use is first, as in Readest's list.
            let mut sorts = shelf::SORTS.to_vec();
            sorts.sort_by_key(|x| x.0 != s.library_sort_by);
            sorts
        };
        ui::menu(&t)
            .min_w(px(215.))
            .child(mode("List", "list", cx))
            .child(mode("Grid", "grid", cx))
            .child(rule(&t))
            .child(div().px_1().py(low).pl(px(28.)).text_xs().text_color(theme::hsla(0x9ca3af)).child("Columns"))
            .child(
                div()
                    .flex()
                    .items_center()
                    .when(list, |el| el.opacity(0.4))
                    .child(item("Auto", ui::check(s.library_auto_columns), &t).py_2().mr_4().when(!list, |el| {
                        el.on_click(cx.listener(|this, _, _, cx| {
                            this.set(|s| s.library_auto_columns = !s.library_auto_columns);
                            cx.notify();
                        }))
                    }))
                    .child(div().flex_1())
                    .child(self.stepper("Columns", columns as f32, 1., (2., 12.), cx, move |this, columns, _| {
                        if !list {
                            this.set(|s| (s.library_auto_columns, s.library_columns) = (false, columns as usize));
                        }
                    })),
            )
            .child(rule(&t))
            .child(self.fold("Group by...", "", 4., cx))
            .when(self.unfolded.contains("Group by..."), |el| {
                el.child(group("Books", "none", cx))
                    .child(group("Groups", "group", cx))
                    .child(group("Series", "series", cx))
                    .child(group("Authors", "author", cx))
            })
            .child(rule(&t))
            .child(self.fold("Sort by...", "", 4., cx))
            .when(self.unfolded.contains("Sort by..."), |el| {
                el.children(sorts.into_iter().map(|(by, label, up)| {
                    let on = s.library_sort_by == by;
                    let up = if on { s.library_sort_ascending } else { up };
                    // Pressed again, it turns round.
                    let to = if on { !up } else { up };
                    item(label, ui::check(on), &t)
                        .py(low)
                        .child(div().px_2().text_color(t.text.opacity(0.5)).child(if up { "↑" } else { "↓" }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.set(|s| (s.library_sort_by, s.library_sort_ascending) = (by.into(), to));
                            cx.notify();
                        }))
                }))
            })
    }

    fn app_menu(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let (mode, mode_icon) = self.theme_mode();
        let moving = self.transfers.iter().filter(|t| t.done < 1. && t.failed.is_none()).count();
        let last = self.settings.open_last_books;
        ui::menu(&t)
            .min_w(px(215.))
            .map(|el| match &self.account {
                Some(account) => {
                    let name = account.name.as_deref().and_then(|n| n.split(' ').next()).unwrap_or(&account.email);
                    let label = SharedString::from(format!("Logged in as {name}"));
                    el.child(
                        item(label, "PiUserCircleCheck", &t)
                            .child(icon("FaChevronDown", 10., t.text))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if !this.unfolded.remove("account") {
                                    this.unfolded.insert("account");
                                }
                                cx.notify();
                            })),
                    )
                    .when(self.unfolded.contains("account"), |el| {
                        el.child(self.pick(self.synced(), "MdSync", cx, |this, _, _| this.sync.ask(Do::Library)))
                            .child(self.pick("Account", "", cx, |_, _, cx| cx.open_url("https://web.readest.com/user")))
                            .child(self.pick("Sign Out", "", cx, |this, _, cx| {
                                this.sync.ask(Do::SignOut);
                                this.say("Logged out", false, cx);
                            }))
                    })
                }
                None => el.child(self.pick("Sign In", "PiUserCircle", cx, |this, window, cx| this.sign_in(window, cx))),
            })
            .child(self.pick("Cloud File Transfers", "MdCloudSync", cx, |this, _, _| this.dialog = Some(Dialog::Transfers)).when(moving > 0, |el| {
                el.child(div().text_xs().text_color(t.quiet).child(moving.to_string()))
            }))
            .child(self.pick("Open Last Book on Start", ui::check(last), cx, move |this, _, _| this.set(|s| s.open_last_books = !last)))
            .child(rule(&t))
            .child(self.pick("Fullscreen", "", cx, |_, window, _| window.toggle_fullscreen()))
            .child(item(mode, mode_icon, &t).on_click(cx.listener(|this, _, _, cx| {
                this.next_theme_mode();
                cx.notify();
            })))
            .child(self.pick("Settings", "PiGear", cx, |this, _, cx| this.open_settings(cx)))
            .child(rule(&t))
            .child(self.pick("About Readest", "", cx, |this, _, _| this.dialog = Some(Dialog::About)))
    }

    /// When the library was last synced.
    pub fn synced(&self) -> String {
        if self.syncing {
            return "Syncing…".into();
        }
        let ago = readest_core::library::now().saturating_sub(self.settings.synced_at) / 60_000;
        match (self.settings.synced_at, ago) {
            (0, _) => "Never synced".into(),
            (_, 0) => "Synced a few seconds ago".into(),
            (_, 1) => "Synced a minute ago".into(),
            (_, 2..60) => format!("Synced {ago} minutes ago"),
            (_, 60..120) => "Synced an hour ago".into(),
            (_, 120..1440) => format!("Synced {} hours ago", ago / 60),
            _ => format!("Synced {} days ago", ago / 1440),
        }
    }

    fn render_empty(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .child(icon("PiBooks", 64., t.text.opacity(0.6)))
            .child(
                div().mt_10().text_size(px(36.)).line_height(px(45.)).font_weight(FontWeight::SEMIBOLD).text_color(t.quiet).child("Start your library"),
            )
            .child(
                div()
                    .mt_5()
                    .max_w(px(448.))
                    .text_center()
                    .text_size(px(16.))
                    .line_height(px(26.))
                    .text_color(t.text.opacity(0.7))
                    .child("Drop a book anywhere on this window, or pick one from your computer."),
            )
            .child(
                ui::plate("Import Books", t.primary, t.base100)
                    .mt_12()
                    .h_11()
                    .w(px(320.))
                    .on_click(cx.listener(|this, _, window, cx| this.choose_files(false, window, cx))),
            )
            .when(self.account.is_none(), |el| {
                el.child(
                    ui::link("Sign in to sync your library", t.text.opacity(0.7))
                        .mt_6()
                        .font_weight(FontWeight::MEDIUM)
                        .underline()
                        .on_click(cx.listener(|this, _, window, cx| this.sign_in(window, cx))),
                )
            })
    }

    fn render_group_header(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let kind = match self.settings.library_group_by.as_str() {
            "series" => "Series:",
            "author" => "Author:",
            _ => "Group:",
        };
        div()
            .flex_none()
            .px_6()
            .py_2()
            .flex()
            .items_center()
            .gap_2()
            .child(ui::button("MdArrowBack", 20., "Back to library", &t).ml(px(-6.)).on_click(cx.listener(|this, _, _, cx| {
                this.leave_group();
                cx.notify();
            })))
            .child(div().text_color(t.quiet).child(kind))
            .child(div().min_w_0().truncate().text_size(px(16.)).font_weight(FontWeight::MEDIUM).child(self.shelf.group.replace('/', " / ")))
    }

    fn columns(&self, width: f32) -> usize {
        if !self.settings.library_auto_columns {
            return self.settings.library_columns.clamp(1, 12);
        }
        match width {
            1536.0.. => 12,
            1280.0.. => 8,
            768.0.. => 6,
            640.0.. => 4,
            360.0.. => 3,
            _ => 2,
        }
    }

    fn shown_books(&self) -> Vec<String> {
        let of = |i: &Item| match i {
            Item::Book(b) => vec![b.hash.clone()],
            Item::Group { books, .. } => hashes(books),
        };
        let mut all: Vec<_> = self.shelf.items.iter().flat_map(of).collect();
        all.sort();
        all.dedup();
        all
    }

    fn render_grid(&self, width: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let columns = self.columns(width);
        let cell = ((width - 16.) / columns as f32).floor();
        let items = self.shelf.items.clone();
        // The last tile adds books.
        let count = items.len() + 1;
        uniform_list(
            "shelf",
            count.div_ceil(columns),
            cx.processor(move |this, rows: std::ops::Range<usize>, _, cx| {
                rows.map(|row| {
                    let tiles = (row * columns..((row + 1) * columns).min(count)).map(|i| match items.get(i) {
                        Some(item) => this.render_tile(item, cell, cx).into_any_element(),
                        None => this.render_add_tile(cell, cx).into_any_element(),
                    });
                    div().px_2().flex().children(tiles.collect::<Vec<_>>())
                })
                .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.shelf.scroll)
        .size_full()
    }

    fn render_add_tile(&self, cell: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let width = cell - 32.;
        let menu = self.menu == Some(Menu::Import(true));
        div().p_4().child(
            div()
                .id("add")
                .role(gpui::Role::Button)
                .aria_label("Import Books")
                .relative()
                .w(px(width))
                .h(px(width * COVER))
                .rounded(px(4.))
                .flex()
                .items_center()
                .justify_center()
                .bg(t.base100.opacity(0.5))
                .hover(move |s| s.bg(t.base300.opacity(0.5)))
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.menu = Some(Menu::Import(true));
                    cx.notify();
                }))
                .child(icon("PiPlus", 40., t.text.opacity(0.6)))
                .when(menu, |el| el.child(div().absolute().top_1_2().left_1_2().child(ui::drop_down(Anchor::TopCenter, self.import_menu(cx))))),
        )
    }

    /// Makes something of the shelf a book or group to press: to open, to pick, or for its menu.
    fn pressed(&self, el: Stateful<Div>, item: &Item, cx: &mut Context<Self>) -> Stateful<Div> {
        let (all, open) = match item {
            Item::Book(b) => (vec![b.hash.clone()], None),
            Item::Group { name, books, .. } => (hashes(books), Some(name.clone())),
        };
        let (left, right) = (all.clone(), all);
        let group = open.is_some();
        el.cursor_pointer()
            .on_click(cx.listener(move |this, e: &ClickEvent, window, cx| {
                if this.shelf.picked.is_some() || e.modifiers().secondary(cx) {
                    this.pick_books(&left);
                } else if let Some(name) = &open {
                    this.shelf.group = name.clone();
                    this.shelf.stale = true;
                    this.shelf.scroll.scroll_to_item(0, ScrollStrategy::Top);
                } else {
                    this.open_book(&left[0], window, cx);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                    this.menu = Some(if group { Menu::OnGroup(right.clone(), e.position) } else { Menu::OnBook(right[0].clone(), e.position) });
                    cx.notify();
                }),
            )
    }

    fn render_tile(&self, item: &Item, cell: f32, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let width = cell - 32.;
        let (id, label) = match item {
            Item::Book(b) => (b.hash.clone(), b.title.clone()),
            Item::Group { name, label, .. } => (format!("group {name}"), label.clone()),
        };
        let tile = div()
            .id(SharedString::from(id))
            .role(gpui::Role::Button)
            .aria_label(label.clone())
            .group("tile")
            .w(px(cell))
            .p_4()
            .flex()
            .flex_col()
            .rounded_md()
            .hover(move |s| s.bg(t.base300.opacity(0.5)))
            .child(match item {
                Item::Book(b) => self.render_cover(b, width, false),
                Item::Group { books, .. } => self.render_covers(books, width),
            })
            .child(div().mt_2().truncate().text_xs().line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).child(label))
            .child(match item {
                Item::Book(b) => self.render_status(b, cx).into_any_element(),
                Item::Group { .. } => div().h(px(15.)).into_any_element(),
            });
        self.pressed(tile, item, cx)
    }

    /// The mark of select mode in a cover's corner.
    fn render_pick(&self, books: &[&str]) -> Option<impl IntoElement + use<>> {
        let picked = self.shelf.picked.as_ref()?;
        let on = books.iter().all(|h| picked.contains(*h));
        let (name, color) = if on { ("MdCheckCircle", theme::hsla(0x3b82f6)) } else { ("MdCheckCircleOutline", theme::hsla(0xd1d5db)) };
        Some(
            div()
                .absolute()
                .inset_0()
                .when(on, |el| el.bg(gpui::hsla(0., 0., 0., 0.3)))
                .child(div().absolute().bottom_1().right_1().child(icon(name, 20., color))),
        )
    }

    pub fn render_cover(&self, book: &Book, width: f32, plain: bool) -> AnyElement {
        let path = self.shelf.covers.get(&book.hash).cloned();
        let series = book.series().and_then(|s| s.1).filter(|_| self.settings.library_group_by == "series" && !plain);
        let radius = px(if width < 40. { 2. } else { 4. });
        let moving = self.transfers.iter().find(|t| t.hash == book.hash && t.done < 1. && t.failed.is_none()).map(|t| t.done);
        let crop = self.settings.library_cover_fit != "fit" || plain;
        let t = self.theme;
        div()
            .relative()
            .flex_none()
            .w(px(width))
            .h(px(width * COVER))
            .rounded(radius)
            .overflow_hidden()
            .when(width > 40., |el| el.shadow(shadow(3., 6., 0.13)))
            .child(match path {
                Some(path) => {
                    let instead = fallback(book, width);
                    img(path)
                        .size_full()
                        .rounded(radius)
                        .object_fit(if crop { ObjectFit::Cover } else { ObjectFit::Contain })
                        .with_fallback(move || instead.clone().draw())
                        .into_any_element()
                }
                None => fallback(book, width).draw(),
            })
            .children(series.map(|n| {
                div().absolute().top_1().right_1().px_1().rounded(px(2.)).bg(t.base100.opacity(0.9)).text_size(px(10.)).line_height(px(16.)).font_weight(FontWeight::SEMIBOLD).child(format!("#{n}"))
            }))
            .children(moving.map(|done| {
                let shade = div().absolute().inset_0().flex().items_center().justify_center().bg(gpui::hsla(0., 0., 0., 0.4));
                shade.text_color(gpui::white()).font_weight(FontWeight::SEMIBOLD).child(format!("{:.0}%", done * 100.))
            }))
            .children(self.render_pick(&[&book.hash]).filter(|_| !plain && width > 40.))
            .into_any_element()
    }

    /// A group's first four covers.
    fn render_covers(&self, books: &[Arc<Book>], width: f32) -> AnyElement {
        let t = self.theme;
        let small = ((width - 16. - 4.) / 2.).floor();
        let all: Vec<&str> = books.iter().map(|b| &*b.hash).collect();
        div()
            .relative()
            .w(px(width))
            .h(px(width * COVER))
            .p_2()
            .rounded(px(4.))
            .overflow_hidden()
            .bg(t.base100)
            .shadow(shadow(3., 6., 0.13))
            .flex()
            .flex_wrap()
            .gap_1()
            .children(books.iter().take(4).map(|b| {
                let cover = div().relative().w(px(small)).h(px((width * COVER - 20.) / 2.)).rounded(px(2.)).overflow_hidden();
                cover.child(match self.shelf.covers.get(&b.hash) {
                    Some(path) => img(path.clone()).size_full().rounded(px(2.)).object_fit(ObjectFit::Cover).into_any_element(),
                    None => fallback(b, small).draw(),
                })
            }))
            .children(self.render_pick(&all))
            .into_any_element()
    }

    /// What is under a title: how far it is read, and its buttons.
    fn render_status(&self, book: &Arc<Book>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let badge = |text: &'static str, light: [u32; 3], dark: [u32; 3]| {
            let [back, line, front] = if t.dark { dark } else { light }.map(theme::hsla);
            div().h(px(14.)).px(px(3.)).flex().items_center().rounded(px(1.)).border_1().border_color(line).bg(back).text_color(front).text_size(px(8.)).font_weight(FontWeight::BOLD).child(text).into_any_element()
        };
        let read = match book.reading_status.as_deref() {
            Some("finished") => Some(badge("FINISHED", [0xd1fae5, 0xa7f3d0, 0x047857], [0x064e3b, 0x065f46, 0x6ee7b7])),
            Some("abandoned") => Some(badge("ON HOLD", [0xf1f5f9, 0xe2e8f0, 0x334155], [0x1e293b, 0x334155, 0xcbd5e1])),
            Some("unread") => None,
            _ => percent(book).map(|p| div().text_xs().line_height(px(15.)).text_color(t.quiet.opacity(0.7)).child(p).into_any_element()),
        };
        let cloud = match (book.uploaded_at.is_some(), book.downloaded_at.is_some()) {
            (false, true) => Some(("LiaCloudUploadAltSolid", "Upload Book")),
            (true, false) => Some(("LiaCloudDownloadAltSolid", "Download Book")),
            _ => None,
        };
        let small = |name: &'static str, label: &'static str| {
            div().id(label).role(gpui::Role::Button).aria_label(label).tooltip(ui::tip(label, &t)).cursor_pointer().hover(|s| s.opacity(0.6)).child(icon(name, 15., t.text))
        };
        let (hash, moved) = (book.hash.clone(), book.clone());
        div()
            .h(px(15.))
            .flex()
            .items_center()
            .child(div().flex_1().flex().children(read))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .child(
                        small("LiaInfoCircleSolid", "Show Book Details").invisible().group_hover("tile", |s| s.visible()).on_click(cx.listener(
                            move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.show_details(&hash, cx);
                                cx.notify();
                            },
                        )),
                    )
                    .children(cloud.map(|(name, label)| {
                        small(name, label).ml(px(29.)).on_click(cx.listener(move |this, _, window, cx| {
                            cx.stop_propagation();
                            this.transfer(&moved, window, cx);
                        }))
                    })),
            )
    }

    fn render_list(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let items = self.shelf.items.clone();
        uniform_list(
            "shelf",
            items.len(),
            cx.processor(move |this, rows: std::ops::Range<usize>, _, cx| rows.map(|i| this.render_line(&items[i], cx)).collect::<Vec<_>>()),
        )
        .track_scroll(&self.shelf.scroll)
        .size_full()
    }

    fn render_line(&self, item: &Item, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let (id, inside) = match item {
            Item::Book(b) => {
                let about = b.meta("description").and_then(|d| d.as_str()).map(crate::dialogs::plain).unwrap_or_default();
                let series = b.series().map(|(name, n)| n.map_or(name.clone(), |n| format!("{name} #{n}")));
                let words = div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .text_color(t.quiet)
                    .child(div().truncate().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text).child(b.title.clone()))
                    .child(div().truncate().child(b.author.clone()))
                    .children(series.map(|s| div().truncate().child(s)))
                    .child(div().flex_1().min_h_0().child(div().truncate().child(SharedString::from(about.lines().next().unwrap_or_default().to_owned()))))
                    .child(self.render_status(b, cx));
                (b.hash.clone(), div().flex().gap_4().child(self.render_cover(b, 80., false)).child(words))
            }
            Item::Group { name, label, books } => {
                let covers = books.iter().take(12).map(|b| self.render_cover(b, 77., true));
                let all: Vec<&str> = books.iter().map(|b| &*b.hash).collect();
                let row = div()
                    .relative()
                    .h(px(80. * COVER))
                    .flex()
                    .items_center()
                    .gap_4()
                    .child(div().flex().gap_2().overflow_hidden().children(covers))
                    .child(div().flex_none().max_w(px(160.)).truncate().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).text_color(t.text.opacity(0.75)).child(label.clone()))
                    .children(self.render_pick(&all));
                (format!("group {name}"), row)
            }
        };
        let line = div()
            .id(SharedString::from(id))
            .group("tile")
            .w_full()
            .px_6()
            .hover(move |s| s.bg(t.base300.opacity(0.5)))
            .child(div().py_2().border_b_1().border_color(t.base300).child(inside));
        self.pressed(line, item, cx)
    }

    fn book_menu(&self, hash: &str, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let t = self.theme;
        let book = Arc::new(lock(&self.library).book(hash)?.clone());
        let folder = lock(&self.library).book_dir(hash);
        let one = vec![book.hash.clone()];
        let picked = self.shelf.picked.as_ref().is_some_and(|p| p.contains(hash));
        let status = |label: &'static str, status: Option<&'static str>, cx: &mut Context<Self>| {
            let one = one.clone();
            self.pick(label, "", cx, move |this, _, _| this.set_status(&one, status)).py(px(6.))
        };
        let now = book.reading_status.as_deref();
        let line = |label: &'static str, cx: &mut Context<Self>, does: Box<dyn Fn(&mut Self, &str, &mut Window, &mut Context<Self>)>| {
            let hash = book.hash.clone();
            self.pick(label, "", cx, move |this, window, cx| does(this, &hash, window, cx)).py(px(6.))
        };
        let (moved, asked) = (book.clone(), book.clone());
        let reveal = if cfg!(windows) { "Show in File Explorer" } else { "Show in File Manager" };
        Some(
            ui::menu(&t)
                .min_w(px(200.))
                .child(line(if picked { "Deselect Book" } else { "Select Book" }, cx, Box::new(|this, hash, _, _| this.pick_books(&[hash.into()]))))
                .child(line("Group Books", cx, Box::new(|this, hash, window, cx| this.group_books(vec![hash.into()], window, cx))))
                .child(rule(&t))
                .when(now != Some("finished"), |el| el.child(status("Mark as Finished", Some("finished"), cx)))
                .when(now != Some("unread"), |el| el.child(status("Mark as Unread", Some("unread"), cx)))
                .when(now != Some("abandoned"), |el| el.child(status("Mark as On hold", Some("abandoned"), cx)))
                .when(now.is_some(), |el| el.child(status("Clear Status", None, cx)))
                .child(rule(&t))
                .child(line("Show Book Details", cx, Box::new(|this, hash, _, cx| this.show_details(hash, cx))))
                .child(self.pick(reveal, "", cx, move |_, _, cx| cx.reveal_path(&folder)).py(px(6.)))
                .child(self.pick("Search on Goodreads", "", cx, move |_, _, cx| cx.open_url(&crate::dialogs::goodreads(&asked))).py(px(6.)))
                .when(book.uploaded_at.is_none() || book.downloaded_at.is_none(), |el| {
                    let label = if book.downloaded_at.is_some() { "Upload Book" } else { "Download Book" };
                    el.child(self.pick(label, "", cx, move |this, window, cx| this.transfer(&moved, window, cx)).py(px(6.)))
                })
                .child(rule(&t))
                .child(line("Delete", cx, Box::new(|this, hash, _, _| this.dialog = Some(Dialog::Delete(vec![hash.into()], false))))),
        )
    }

    fn group_menu(&self, books: Vec<String>, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (pick, group) = (books.clone(), books.clone());
        ui::menu(&self.theme)
            .min_w(px(200.))
            .child(self.pick("Select Group", "", cx, move |this, _, _| this.pick_books(&pick)).py(px(6.)))
            .child(self.pick("Group Books", "", cx, move |this, window, cx| this.group_books(group.clone(), window, cx)).py(px(6.)))
            .child(self.pick("Delete", "", cx, move |this, _, _| this.dialog = Some(Dialog::Delete(books.clone(), false))).py(px(6.)))
    }

    /// What can be done with the books picked.
    fn render_pick_bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let t = self.theme;
        let picked = self.shelf.picked();
        let (any, one) = (!picked.is_empty(), picked.len() == 1);
        let away = {
            let library = lock(&self.library);
            picked.iter().filter_map(|h| library.book(h)).any(|b| b.uploaded_at.is_some() && b.downloaded_at.is_none())
        };
        let act = |name: &'static str, label: &'static str, on: bool, cx: &mut Context<Self>, does: fn(&mut Self, Vec<String>, &mut Window, &mut Context<Self>)| {
            let color = if label == "Delete" { theme::hsla(0xef4444) } else { t.text };
            let el = div().id(label).role(gpui::Role::Button).aria_label(label).flex().flex_col().items_center().gap_1().text_color(color).child(icon(name, 20., color)).child(label);
            if !on {
                return el.opacity(0.5);
            }
            el.cursor_pointer().hover(|s| s.opacity(0.7)).on_click(cx.listener(move |this, _, window, cx| {
                let picked = this.shelf.picked();
                does(this, picked, window, cx);
                cx.notify();
            }))
        };
        div().absolute().bottom_4().left_0().right_0().flex().justify_center().child(
            div()
                .occlude()
                .flex()
                .items_center()
                .gap_6()
                .p_4()
                .rounded_lg()
                .bg(t.base300)
                .text_xs()
                .line_height(px(16.))
                .shadow(shadow(10., 15., 0.15))
                .child(act("MdOpenInNew", "Open", one, cx, |this, picked, window, cx| {
                    this.pick_mode(false);
                    this.open_book(&picked[0], window, cx);
                }))
                .child(act("LuFolderPlus", "Group", any, cx, |this, picked, window, cx| this.group_books(picked, window, cx)))
                .child(act("MdCheckCircleOutline", "Status", any, cx, |this, picked, _, _| this.dialog = Some(Dialog::Status(picked))))
                .child(act("MdInfoOutline", "Details", one, cx, |this, picked, _, cx| this.show_details(&picked[0], cx)))
                .child(act("MdOutlineCloudDownload", "Download", away, cx, |this, picked, window, cx| {
                    if this.account.is_none() {
                        return this.sign_in(window, cx);
                    }
                    picked.into_iter().for_each(|h| this.sync.ask(Do::Download(h)));
                    this.pick_mode(false);
                }))
                .child(act("MdDelete", "Delete", any, cx, |this, picked, _, _| this.dialog = Some(Dialog::Delete(picked, false))))
                .child(act("MdOutlineCancel", "Cancel", true, cx, |this, _, _, _| this.pick_mode(false))),
        )
    }
}

/// The cover of a book that has none: its title and author on a color of its own.
#[derive(Clone)]
struct Fallback {
    title: SharedString,
    author: SharedString,
    format: SharedString,
    back: gpui::Hsla,
    width: f32,
}

fn fallback(book: &Book, width: f32) -> Fallback {
    let text = |s: &str| SharedString::from(s.to_owned());
    Fallback { title: text(&book.title), author: text(&book.author), format: text(&book.format), back: theme::cover(&book.hash), width }
}

impl Fallback {
    fn draw(self) -> AnyElement {
        let front = theme::hsla(0xfff8e7);
        let w = self.width;
        let large = w > 110.;
        div()
            .relative()
            .size_full()
            .rounded(px(if w < 40. { 2. } else { 4. }))
            .overflow_hidden()
            .bg(self.back)
            .text_color(front)
            .font_family("Bitter Cover")
            .text_center()
            .flex()
            .flex_col()
            .items_center()
            .p(px(w * 0.1))
            .pl(px(w * 0.14))
            .child(div().absolute().top_0().bottom_0().left(px(w * 0.04)).w(px(1.)).bg(front.opacity(0.35)))
            .when(large, |el| el.child(div().flex_none().font_family("Inter").text_size(px(10.)).line_height(px(10.)).child(self.format)))
            .when(w >= 40., |el| {
                let size = if large { 18. } else { 12. };
                el.child(
                    div().flex_1().min_h_0().w_full().flex().items_center().justify_center().child(
                        div().w_full().text_size(px(size)).line_height(px(size * 1.25)).line_clamp(3).child(self.title),
                    ),
                )
            })
            .when(large && !self.author.is_empty(), |el| {
                el.child(div().flex_none().w_6().h(px(1.)).mb_2().bg(front.opacity(0.55)))
                    .child(div().flex_none().w_full().text_size(px(12.)).line_height(px(16.5)).line_clamp(2).child(self.author))
            })
            .into_any_element()
    }
}
