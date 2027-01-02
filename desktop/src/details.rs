//! A book's details, in a dialog or pinned beside the shelf, and changing them: Readest's components/metadata.

use crate::{
    glass::Glassy, Menu, Readest,
    dialogs::{Dialog, bytes, date, goodreads, language, published},
    field::{Field, Typed},
    integrations::apart,
    theme,
    ui::{self, Fades, Raised, icon},
};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, MouseButton, PathPromptOptions, RenderImage, SharedString, Subscription, Window, div, img, prelude::*, px, relative};
use readest_core::{
    edits::{self, Cover, Meta, Source},
    library::{Book, CoverEngine, id, lock},
    opds, shelf,
    sync::Do,
};
use std::{collections::{HashMap, HashSet}, sync::Arc};

// Test presence before adding a placeholder or formatting a missing Calibre boolean as a check mark.
fn detail(value: Option<String>, hide: bool) -> Option<String> {
    if hide { value.filter(|v| !v.trim().is_empty()) } else { Some(value.unwrap_or_else(|| "Unknown".into())) }
}

fn custom_detail(column: &serde_json::Value, hide: bool) -> Option<String> {
    let value = &column["value"];
    if hide && !value.is_boolean() && edits::all_of(Some(value)).is_empty() {
        return None;
    }
    detail(Some(edits::column(column, published)), hide)
}

#[test]
fn empty_details_distinguish_missing_from_actual_values() {
    use serde_json::json;
    assert_eq!(detail(None, false).as_deref(), Some("Unknown"));
    assert_eq!(detail(Some("Unknown".into()), true).as_deref(), Some("Unknown"));
    assert_eq!(detail(Some("  ".into()), true), None);
    assert_eq!(custom_detail(&json!({"datatype":"bool","value":null}), true), None);
    assert_eq!(custom_detail(&json!({"datatype":"bool","value":false}), true).as_deref(), Some("✗"));
    assert_eq!(custom_detail(&json!({"value":0}), true).as_deref(), Some("0"));
    assert_eq!(custom_detail(&json!({"value":[" ", ""]}), true), None);
    assert_eq!(custom_detail(&json!({"datatype":"comments","value":"<p> </p>"}), true), None);
}

fn description(d: &edits::Description) -> gpui::StyledText {
    gpui::StyledText::new(d.text.clone()).with_highlights(d.emphasis.iter().cloned().map(|(range, bold, italic)| (range, gpui::HighlightStyle {
        font_weight: bold.then_some(FontWeight::BOLD),
        font_style: italic.then_some(gpui::FontStyle::Italic),
        ..Default::default()
    })))
}

/// The least the panel beside the shelf takes, and what the shelf keeps.
pub const LEAST: f32 = 400.;
pub const SHELF: f32 = 440.;

pub struct Details {
    pub book: Book,
    size: Option<u64>,
    description: std::cell::OnceCell<edits::Description>,
    /// All subjects are shown, not three.
    subjects: bool,
    busy: bool,
    edit: Option<Edit>,
}

struct Edit {
    saved: Meta,
    meta: Meta,
    tags: String,
    description_lines: usize,
    preview: Option<edits::Description>,
    fields: Vec<(&'static str, Entity<Field>)>,
    _typed: Vec<Subscription>,
    locked: HashSet<String>,
    errors: HashMap<&'static str, String>,
    /// Who said so, and how surely.
    sources: HashMap<String, (String, f64)>,
    cover: Cover,
    picture: Option<Arc<RenderImage>>,
    lookup: Option<&'static str>,
    found: Option<Vec<Suggestion>>,
    search: Option<Search>,
}

/// Prepare the rich text once, on the same worker as the lookup.
struct Suggestion {
    source: Source,
    picture: Option<Arc<RenderImage>>,
    doi: Option<String>,
    summary: Option<edits::Description>,
}

impl Suggestion {
    fn new(source: Source, picture: Option<Arc<RenderImage>>, doi: Option<String>) -> Self {
        let text = edits::text_of("description", &source.metadata);
        let summary = (!text.is_empty()).then(|| edits::description(&text));
        Self { source, picture, doi, summary }
    }
}

/// Looking for a cover on the web, and a new place to look at.
struct Search {
    name: Entity<Field>,
    template: Entity<Field>,
    adding: bool,
    /// An image the browser came back with, which is only taken once the reader says so here: pages can say anything.
    picked: Option<String>,
    error: &'static str,
}

/// A field, what it is called, and what stands in it while it is empty.
type Shown = (&'static str, &'static str, &'static str);
const HEAD: [Shown; 3] = [("title", "Title", "Enter book title"), ("subtitle", "Subtitle", "Enter book subtitle"), ("author", "Author", "Enter author name")];
const GROUPS: [&[Shown]; 4] = [
    &[("series", "Series", "Enter series name"), ("seriesIndex", "Series Index", "Enter series index"), ("seriesTotal", "Total in Series", "Enter total books in series")],
    &[("publisher", "Publisher", "Enter publisher"), ("published", "Publication Date", "YYYY or YYYY-MM-DD"), ("language", "Language", "en, zh, fr")],
    &[("isbn", "ISBN", "9780123456789"), ("identifier", "Identifier", "Identifier or DOI")],
    &[("subject", "Subjects", "Fiction, Science, History"), ("tags", "Tags", "Favorites, To Read")],
];
const DESCRIPTION: Shown = ("description", "Description", "Enter book description");
const COVER: &str = "coverImageUrl";

fn shown() -> impl Iterator<Item = Shown> {
    HEAD.into_iter().chain(GROUPS.into_iter().flatten().copied()).chain([DESCRIPTION])
}

fn sure(confidence: f64) -> gpui::Hsla {
    theme::hsla(if confidence >= 90. { 0x22c55e } else if confidence >= 70. { 0xeab308 } else { theme::ERROR[0] })
}

impl Readest {
    fn details_of(&self, hash: &str) -> Option<Details> {
        let library = lock(&self.library);
        let book = library.book(hash).cloned()?;
        let size = std::fs::metadata(library.book_path(&book)).ok().map(|m| m.len());
        Some(Details { book, size, description: Default::default(), subjects: false, busy: false, edit: None })
    }

    pub fn show_details(&mut self, hash: &str, cx: &mut Context<Self>) {
        self.details = self.details_of(hash);
        if self.reader.is_some() || !self.settings.library_book_details_pinned || !self.can_pin {
            self.dialog = self.details.is_some().then_some(Dialog::Details);
        }
        self.stats_changed(cx);
        cx.notify();
    }

    /// The book changed, or is gone.
    pub fn details_again(&mut self, hash: &str) {
        let Some(d) = self.details.as_ref().filter(|d| d.book.hash == hash) else { return };
        let (subjects, busy) = (d.subjects, d.busy);
        let Some(new) = self.details_of(hash) else { return };
        let edit = self.details.take().and_then(|d| d.edit);
        self.details = Some(Details { subjects, busy, edit, ..new });
    }

    /// Whether the details are beside the shelf; and then whose they are: those of the shelf's first book if none was picked.
    pub fn pins_details(&mut self, window: &Window, cx: &mut Context<Self>) -> Option<f32> {
        let all = f32::from(window.viewport_size().width);
        self.can_pin = all >= LEAST + SHELF;
        if !self.can_pin || !self.settings.library_book_details_pinned || self.reader.is_some() {
            return None;
        }
        let there = self.details.as_ref().is_some_and(|d| lock(&self.library).book(&d.book.hash).is_some_and(|b| b.deleted_at.is_none()));
        if !there && let Some(first) = self.shelf.first_book() {
            self.details = self.details_of(&first);
            self.stats_changed(cx);
        }
        Some(self.settings.library_book_details_width.min(all - SHELF).max(LEAST))
    }

    fn pin_details(&mut self, cx: &mut Context<Self>) {
        let pinned = self.settings.library_book_details_pinned;
        self.set(|s| s.library_book_details_pinned = !pinned);
        // An edit in progress stays, as the dialog.
        let edits = self.details.as_ref().is_some_and(|d| d.edit.is_some());
        self.dialog = (pinned && edits).then_some(Dialog::Details);
        if pinned && !edits {
            self.details = None;
        }
        cx.notify();
    }

    pub fn render_details(&self, pinned: Option<f32>, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let edits = self.details.as_ref().is_some_and(|d| d.edit.is_some());
        let title = if edits { "Edit Metadata" } else { "Book Details" };
        let can_pin = self.can_pin && self.reader.is_none();
        let head = div().h_11().flex_none().relative().flex().items_center().map(|el| if pinned.is_some() { el.pl_2().pr_3() } else { el.px_3() })
            .child(div().absolute().inset_0().flex().items_center().justify_center().font_weight(FontWeight::BOLD).text_size(px(16.)).child(title))
            .when(can_pin, |el| {
                let (name, label) = if pinned.is_some() { ("MdPushPin", "Unpin Book Details") } else { ("MdOutlinePushPin", "Pin Book Details") };
                el.child(ui::round(name, 24., 15., label, &t).on_click(cx.listener(|this, _, _, cx| this.pin_details(cx))))
            })
            .child(div().flex_1())
            .when(pinned.is_none(), |el| el.child(ui::round("MdClose", 24., 16., "Close", &t).on_click(cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                cx.notify();
            }))));
        let body = match &self.details {
            None => div().mt_8().text_center().child("Select a book to see its details").into_any_element(),
            Some(d) => match &d.edit {
                Some(e) => self.render_edit(d, e, pinned.unwrap_or(f32::from(self.room.width).min(600.)) - 48., cx),
                None => self.render_about_book(d, cx),
            },
        };
        let inside = div().id(if edits { "edit-details" } else { "details" }).px_6().py_4()
            .child(ui::moves(if edits { "edit metadata" } else { "book details" }, ui::How::Fades, crate::motion::MENU, body));
        if self.slim {
            let inside = div().flex_1().min_h_0().flex().flex_col().child(self.sheet_head(title, 1., cx)).child(ui::scrolls(div().my_2().flex_1().min_h_0(), inside));
            return self.sheet_dialog(1., t.base100, inside, cx);
        }
        if let Some(wide) = pinned {
            let edge = div().id("Resize Book Details").role(gpui::Role::Slider).aria_label("Resize Book Details").occlude().absolute().top_0().h_full().left(px(-8.)).w(px(18.)).cursor(gpui::CursorStyle::ResizeLeftRight)
                .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                    this.pull = Some(crate::Pull::Details);
                    cx.notify();
                }))
                .child(ui::finger());
            return div().w(px(wide)).h_full().flex_none().relative().flex().flex_col().bg(t.base100).text_color(t.text).text_size(px(14.)).line_height(px(21.)).border_l_1().border_color(if t.eink { t.text } else { t.base300 })
                .child(crate::drags_window(div().id("details-head")).child(head)).child(ui::scrolls(div().flex_1(), inside)).child(edge).into_any_element();
        }
        self.placed(1., self.shade(cx), ui::dialog_box(if edits { 600. } else { 480. }, &t).max_h(relative(0.9)).child(head).child(ui::scrolls(div().flex_1(), inside)))
    }

    /// What is over the form that changes them.
    pub fn render_over_details(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let e = self.details.as_ref()?.edit.as_ref()?;
        match (&e.found, &e.search) {
            (Some(found), _) => Some(self.render_sources(found, cx)),
            (_, Some(search)) => Some(self.render_cover_search(e, search, cx)),
            _ => None,
        }
    }

    /// Who wrote it or what it is about, each to press for the books they have.
    fn chips(&self, kind: &'static str, values: Vec<String>, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        if values.is_empty() {
            return div().mt_1().text_color(t.quiet).child("Unknown");
        }
        let live = self.reader.is_none();
        div().mt_1().flex().flex_wrap().gap_x_1().gap_y_2().when(live, |el| el.pb_1()).children(values.into_iter().map(|v| {
            let chip = div().id(SharedString::from(format!("{kind} {v}"))).max_w_full().px_2().py(px(3.)).rounded_full().border_1().border_color(t.text).text_xs().line_height(px(16.)).child(v.clone());
            if live { chip.role(gpui::Role::Button).cursor_pointer().hover(move |s| s.bg(t.base200)).on_click(cx.listener(move |this, _, _, cx| this.show_books_of(kind, &v, cx))) } else { chip }
        }))
    }

    /// The books someone wrote, or with this subject or tag, as a group of the library.
    fn show_books_of(&mut self, by: &str, name: &str, cx: &mut Context<Self>) {
        let there = lock(&self.library).books().any(|b| match by {
            "author" => shelf::authors(b),
            "subject" => readest_core::bookshelves::subjects(b),
            _ => b.tags.clone().unwrap_or_default(),
        }.iter().any(|n| n.trim() == name));
        if !there {
            return;
        }
        if !(self.settings.library_book_details_pinned && self.can_pin) {
            (self.dialog, self.details) = (None, None);
        }
        self.set(|s| s.library_group_by = by.to_owned());
        let was = self.shelf.was();
        self.shelf.show_group(by, name, cx);
        self.pass = Some(crate::motion::Pass::group(was, false));
        cx.notify();
    }

    fn render_about_book(&self, d: &Details, cx: &mut Context<Self>) -> AnyElement {
        let (t, book) = (self.theme, &d.book);
        let empty = Meta::new();
        let meta = book.metadata.as_ref().and_then(|m| m.as_object()).unwrap_or(&empty);
        let get = |key: &str| Some(edits::text_of(key, meta)).filter(|v| !v.trim().is_empty());
        let hide = crate::mods::mods().hide_empty_details;
        let bold = |name: &'static str| div().font_weight(FontWeight::BOLD).child(name);
        // Two in a row on a phone, the second at its end; three else.
        let slim = self.slim;
        let small = |el: Div| el.text_size(px(14.)).line_height(px(20.)).text_color(t.quiet);
        let cell = |i: usize, name: SharedString, value: String| {
            div().overflow_hidden().mb_4().map(|el| if slim { el.w_1_2() } else { el.w(relative(0.333)) }).map(|el| match i % 2 {
                1 if slim => el.pl_2().pr_1().text_right(),
                _ if slim => el.pr_2(),
                _ => el.pr_4(),
            }).child(div().font_weight(FontWeight::BOLD).child(name)).child(small(div()).mt(px(2.)).child(value))
        };
        let (here, there) = (book.downloaded_at.is_some(), book.uploaded_at.is_some());
        let hash = book.hash.clone();
        let removal = |label: &'static str, on: bool, way: crate::dialogs::Way, cx: &mut Context<Self>| {
            let hash = hash.clone();
            if on { self.pick(label, "", cx, move |this, _, _| this.dialog = Some(Dialog::Delete(vec![hash.clone()], way))) } else { ui::item(label, "", &t).opacity(0.4).cursor_default() }
        };
        let (delete, more) = (self.menu == Some(Menu::Delete), self.menu == Some(Menu::More));
        // In the reader, there is only what is done to the metadata.
        let shelf_side = self.reader.is_none();
        let (moved, query, shared) = (book.clone(), goodreads(book), book.hash.clone());
        let doing = |label: &'static str, on: bool, cx: &mut Context<Self>, does: fn(&mut Self, &mut Context<Self>)| {
            if on { self.pick(label, "", cx, move |this, _, cx| does(this, cx)) } else { ui::item(label, "", &t).opacity(0.4).cursor_default() }
        };
        let act = |name: &'static str, label: &'static str| ui::button(name, 20., label, &t);
        let row = div().flex().ml(px(-6.)).gap_2()
            .child(act("MdOutlineEdit", "Edit Metadata").on_click(cx.listener(|this, _, _, cx| this.edit_details(cx))))
            .children(shelf_side.then(|| if there { Some(("MdOutlineCloudDownload", "Download from Cloud", true)) } else { None }).flatten().into_iter().chain((shelf_side && here && !book.has_no_file()).then_some(("MdOutlineCloudUpload", "Upload to Cloud", false))).map(|(name, label, down)| {
                let moved = moved.clone();
                act(name, label).on_click(cx.listener(move |this, _, window, cx| {
                    this.dialog = None;
                    // Down again takes the place of what is here.
                    let moved = if down { Book { downloaded_at: None, ..moved.clone() } } else { moved.clone() };
                    this.transfer(&moved, window, cx);
                }))
            }))
            .when(shelf_side, |el| el.child(
                div().relative()
                    .child(ui::button("MdOutlineDelete", 20., "Delete Book Options", &theme::Theme { text: theme::hsla(0xef4444), ..t }).on_click(cx.listener(|this, _, _, cx| {
                        this.menu = Some(Menu::Delete);
                        cx.notify();
                    })))
                    .when(delete, |el| {
                        let menu = ui::menu(&t).bg(t.on_glass(crate::glass::Kind::Menu).base200).child(removal("Remove from Cloud & Device", true, crate::dialogs::Way::All, cx)).child(removal("Remove from Device Only", here && there, crate::dialogs::Way::Device, cx));
                        el.child(ui::drop_down(gpui::Anchor::TopCenter, menu))
                    }),
            ))
            .child(
                div().relative()
                    .child(act("MdMenu", "More Actions").on_click(cx.listener(|this, _, _, cx| {
                        this.menu = Some(Menu::More);
                        cx.notify();
                    })))
                    .when(more, |el| {
                        let local = d.size.is_some() && !d.busy;
                        let (comic, peeked) = (d.book.format.eq_ignore_ascii_case("CBZ"), d.book.hash.clone());
                        let menu = ui::menu(&t).bg(t.on_glass(crate::glass::Kind::Menu).base200)
                            .child(self.pick("Search on Goodreads", "", cx, move |_, _, cx| cx.open_url(&query)))
                            .when(d.size.is_some() && comic, |el| el.child(self.pick("Private Preview", "", cx, move |this, window, cx| this.peek_at(&peeked, window, cx))))
                            .child(doing("Refresh Metadata", local, cx, Self::reread_details))
                            .child(doing("Refresh Cover", local, cx, Self::refresh_cover))
                            .child(match (d.size.is_some(), self.account.is_some()) {
                                (true, true) => self.pick("Share Book", "", cx, move |this, window, cx| this.share_book(&shared, window, cx)),
                                _ => ui::item("Share Book", "", &t).opacity(0.4).cursor_default().tooltip(ui::tip("Sign in and make the book available to share it", &t)),
                            })
                            .child(doing("Export Book", local, cx, Self::export_book));
                        el.child(ui::drop_down(gpui::Anchor::TopCenter, menu))
                    }),
            );
        let cover = book.clone();
        let head = div().h(px(128.)).mb_6().map(|el| if self.slim { el.gap_6() } else { el.mr_4().gap_10() }).flex()
            .child(div().id("View Book Cover").role(gpui::Role::Button).aria_label("View Book Cover").cursor_pointer().child(self.render_cover(book, 87.4)).on_click(cx.listener(move |this, _, window, cx| this.view_cover(&cover, window, cx))))
            .child(
                div().flex_1().min_w_0().flex().flex_col()
                    .child(div().line_clamp(2).text_size(px(18.)).line_height(px(28.)).font_weight(FontWeight::BOLD).child(if book.title.is_empty() { "Untitled".into_any_element() } else { ui::said(book.title.clone()).into_any_element() }))
                    .when_some(detail((!book.author.is_empty()).then(|| book.author.clone()), hide), |el, author| el.child(div().mt_2().truncate().text_color(t.quiet).child(author)))
                    .child(div().flex_1()).child(row),
            );
        // A part that folds.
        let part = |name: &'static str, folded: bool, cx: &mut Context<Self>, set: fn(&mut readest_core::library::Settings, bool), inside: Div| {
            div().w_full()
                .child(div().id(name).role(gpui::Role::Button).aria_label(name).px_4().py_3().flex().items_center().justify_between().rounded_lg().cursor_pointer().when(folded, |el| el.hover(move |s| s.bg(t.base200))).fades_in(t, 150.)
                    .child(div().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::SEMIBOLD).text_color(t.tint(t.quiet, 0.85)).child(name)).child(ui::turns("fold", icon("MdExpandMore", 20., t.text), if folded { 0. } else { 0.5 }, &t))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set(|s| set(s, !folded));
                        cx.notify();
                    })))
                .child(ui::at_times(SharedString::from(format!("details {name}")), (!folded).then(|| inside.px_4().py_1())))
        };
        let authors = shelf::authors(book);
        let subjects = edits::all_of(meta.get("subject"));
        let (many, all) = (subjects.len() > 3, d.subjects);
        let some: Vec<_> = subjects.into_iter().take(if all { usize::MAX } else { 3 }).collect();
        let wide = || div().w_full().mb_4().overflow_hidden();
        let fields = [
            ("Publisher", get("publisher")),
            ("Published", get("published").map(|p| published(&p))),
            ("Updated", (!hide || book.updated_at != 0).then(|| date(book.updated_at))),
            ("Added", (!hide || book.created_at != 0).then(|| date(book.created_at))),
            ("Language", Some(edits::all_of(meta.get("language")).iter().map(|l| language(l)).collect::<Vec<_>>().join(", ")).filter(|l| !l.is_empty())),
            ("Format", Some(if self.has_reflow(book) { "PDF · Reflow saved".into() } else { book.format.clone() })),
            ("File Size", d.size.map(bytes)),
            ("Pages", shelf::pages(book).map(|n| n.to_string())),
        ];
        let fields = fields.into_iter().filter_map(|(name, v)| detail(v, hide).map(|v| (name, v))).collect::<Vec<_>>();
        let identifier = detail(get("identifier"), hide);
        let columns = meta.get("calibreColumns").and_then(|c| c.as_array()).into_iter().flatten()
            .filter_map(|c| custom_detail(c, hide).map(|v| (c["name"].as_str().unwrap_or_default(), v))).collect::<Vec<_>>();
        let mut tags = book.tags.clone().unwrap_or_default();
        if hide { tags.retain(|v| !v.trim().is_empty()); }
        let has_metadata = !fields.is_empty() || identifier.is_some() || !columns.is_empty() || !authors.is_empty() || !some.is_empty() || !tags.is_empty();
        // A full-width identifier starts the following custom fields on a fresh phone row.
        let offset = if identifier.is_some() { 0 } else { fields.len() };
        let others = div().flex().flex_wrap()
            .children(fields.into_iter().enumerate().map(|(i, (name, v))| cell(i, name.into(), v)))
            .when_some(identifier, |el, v| el.child(div().map(|el| if slim { el.w_full() } else { el.w(relative(0.333)).pr_4() }).mb_4().overflow_hidden().child(bold("Identifier")).child(small(div()).mt(px(2.)).truncate().child(v))))
            .children(columns.into_iter().enumerate().map(|(i, (name, v))| cell(offset + i, name.to_owned().into(), v)))
            .when(!hide || !authors.is_empty(), |el| el.child(wide().child(bold(if authors.len() > 1 { "Authors" } else { "Author" })).child(self.chips("author", authors, cx))))
            .when(!hide || !some.is_empty(), |el| el.child(wide().child(div().flex().items_center().gap_1().child(bold("Subjects")).when(many, |el| el.child(div().id("All Subjects").role(gpui::Role::Button).aria_label("Subjects").cursor_pointer().child(ui::turns("fold", icon("MdExpandMore", 16., t.text), if all { 0.5 } else { 0. }, &t)).on_click(cx.listener(move |this, _, _, cx| {
                if let Some(d) = &mut this.details {
                    d.subjects = !all;
                }
                cx.notify();
            }))))).child(self.chips("subject", some, cx))))
            .when(!hide || !tags.is_empty(), |el| el.child(wide().child(bold("Tags")).child(self.chips("tag", tags, cx))));
        let (series, place) = book.series().map_or((None, None), |(s, n)| (Some(s), n));
        let total = meta.get("seriesTotal").and_then(|n| n.as_f64()).filter(|n| *n > 0.);
        let series = detail(series, hide);
        let place = detail(place.filter(|p| !hide || !p.trim().is_empty()).map(|p| total.map_or(p.clone(), |n| format!("{p} / {n}"))), hide);
        let has_series = series.is_some() || place.is_some();
        let series = div().flex().mb_4()
            .when_some(series, |el, v| el.child(div().map(|el| if place.is_none() { el.w_full() } else if slim { el.w_1_2() } else { el.w(relative(0.667)) }).pr_4().child(bold("Series")).child(small(div()).mt(px(2.)).child(v))))
            .when_some(place, |el, v| el.child(div().flex_1().pr_1().text_right().child(bold("Series Index")).child(small(div()).mt(px(2.)).child(v))));
        let summary = d.description.get_or_init(|| edits::description(&get("description").unwrap_or_default()));
        let s = &self.settings;
        div().child(head)
            .when(has_metadata, |el| el.child(part("Metadata", s.metadata_others_collapsed, cx, |s, v| s.metadata_others_collapsed = v, others)))
            .when(has_series, |el| el.child(part("Series", s.metadata_series_collapsed, cx, |s, v| s.metadata_series_collapsed = v, series)))
            .when(!hide || self.total.as_ref().is_some_and(|t| t.hash == book.hash), |el| el.child(div().px_4().child(self.render_book_stats(book, cx))))
            .when(!hide || !summary.text.trim().is_empty(), |el| {
                let body = div().text_color(t.quiet).map(|el| if summary.text.trim().is_empty() { el.child("No description available") } else { el.child(description(summary)) });
                el.child(part("Description", s.metadata_description_collapsed, cx, |s, v| s.metadata_description_collapsed = v, body))
            })
            .into_any_element()
    }

    /// Does something with the book whose details are open that takes a while, and tells what went wrong.
    fn with_book(&mut self, cx: &mut Context<Self>, failed: &'static str, does: impl FnOnce(&readest_core::library::Shared, &str) -> readest_core::Result<bool> + Send + 'static) {
        let Some(d) = &mut self.details else { return };
        d.busy = true;
        let (library, hash) = (self.library.clone(), d.book.hash.clone());
        let work = apart({
            let hash = hash.clone();
            move || does(&library, &hash)
        });
        cx.spawn(async move |this, cx| {
            let done = work.await.unwrap_or_else(|_| Err(String::new()));
            let _ = this.update(cx, |this, cx| {
                if let Some(d) = this.details.as_mut().filter(|d| d.book.hash == hash) {
                    d.busy = false;
                }
                match done {
                    Ok(upload) => this.book_changed(&hash, upload, cx),
                    Err(_) => this.say(failed, true, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// After its details were: on the shelf, here and in the cloud.
    fn book_changed(&mut self, hash: &str, upload: bool, cx: &mut Context<Self>) {
        self.shelf.cover(&self.library, hash.to_owned(), cx);
        self.shelf.changed(&self.library);
        self.details_again(hash);
        if let Some(book) = lock(&self.library).book(hash).cloned() && let Some(r) = self.reader.as_mut().filter(|r| r.book.hash == hash) {
            r.book = book;
        }
        if self.account.is_some() {
            self.sync.ask(if upload { Do::Cover(hash.to_owned()) } else { Do::Changed });
        }
    }

    fn reread_details(&mut self, cx: &mut Context<Self>) {
        self.with_book(cx, "Failed to refresh metadata", |library, hash| edits::refresh(library, hash).map(|()| false));
    }

    fn refresh_cover(&mut self, cx: &mut Context<Self>) {
        let signed_in = self.account.is_some();
        self.with_book(cx, "Failed to refresh cover", move |library, hash| {
            let cover = Cover::New(edits::cover_in(library, hash)?);
            let (meta, tags) = lock(library).book(hash).map(|b| (b.metadata.as_ref().and_then(|m| m.as_object()).cloned().unwrap_or_default(), b.tags.clone().unwrap_or_default())).unwrap_or_default();
            Ok(edits::save(library, hash, meta, tags, &cover, signed_in))
        });
    }

    fn export_book(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &self.details else { return };
        let (from, name) = (lock(&self.library).book_path(&d.book), format!("{}.{}", readest_core::cloud::safe_name(&d.book.title), d.book.file_name().rsplit('.').next().unwrap_or_default()));
        let chosen = crate::device::save_path(cx, dirs::document_dir(), &name);
        cx.spawn(async move |this, cx| {
            let Ok(Some(to)) = chosen.await else { return };
            let done = apart(move || std::fs::copy(from, &to).is_ok() && crate::device::put(&to).is_ok()).await.unwrap_or(false);
            let _ = this.update(cx, |this, cx| this.say(if done { "Book exported successfully." } else { "Failed to export the book." }, !done, cx));
        })
        .detach();
    }

    // Changing them.

    fn edit_details(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &self.details else { return };
        let mut saved = d.book.metadata.as_ref().and_then(|m| m.as_object()).cloned().unwrap_or_default();
        for (key, own) in [("title", &d.book.title), ("author", &d.book.author)] {
            if edits::text_of(key, &saved).is_empty() {
                saved.insert(key.into(), own.clone().into());
            }
        }
        let tags = d.book.tags.clone().unwrap_or_default().join(", ");
        let (mut fields, mut _typed) = (Vec::new(), Vec::new());
        for (key, _, hint) in shown() {
            let text = if key == "tags" { tags.clone() } else { edits::text_of(key, &saved) };
            let field = cx.new(|cx| {
                let mut f = Field::new(hint, cx);
                if key == "description" {
                    f = f.lines();
                }
                f.set(text, cx);
                f.to_start();
                f
            });
            _typed.push(cx.subscribe(&field, move |this, field, typed: &Typed, cx| {
                if let Typed::Changed = typed {
                    let text = field.read(cx).text().to_owned();
                    this.typed_detail(key, &text);
                    cx.notify();
                }
            }));
            fields.push((key, field));
        }
        let all: Vec<_> = fields.iter().map(|f| f.1.clone()).collect();
        Field::ring(&all, cx);
        let edit = Edit { meta: saved.clone(), saved, tags, description_lines: 4, preview: None, fields, _typed, locked: HashSet::new(), errors: HashMap::new(), sources: HashMap::new(), cover: Cover::Same, picture: None, lookup: None, found: None, search: None };
        if let Some(d) = &mut self.details {
            d.edit = Some(edit);
        }
        cx.notify();
    }

    fn edit(&mut self) -> Option<&mut Edit> {
        self.details.as_mut()?.edit.as_mut()
    }

    fn typed_detail(&mut self, key: &'static str, text: &str) {
        let Some(e) = self.edit() else { return };
        if key == "tags" {
            e.tags = text.to_owned();
            return;
        }
        if edits::text_of(key, &e.meta) == text && !e.errors.contains_key(key) {
            return;
        }
        edits::put(&mut e.meta, key, text);
        match edits::check(key, text) {
            Some(error) => drop(e.errors.insert(key, error)),
            None => drop(e.errors.remove(key)),
        }
        e.sources.remove(key);
    }

    /// Writes into the fields what the metadata has now.
    fn fill_details(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.edit() else { return };
        let all: Vec<_> = e.fields.iter().map(|(key, f)| (f.clone(), if *key == "tags" { e.tags.clone() } else { edits::text_of(key, &e.meta) })).collect();
        for (field, text) in all {
            if field.read(cx).text() != text {
                field.update(cx, |f, cx| {
                    f.set(text, cx);
                    f.to_start();
                });
            }
        }
        cx.notify();
    }

    fn undo_detail(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(e) = self.edit() else { return };
        if key == "description" { e.preview = None; }
        let locked = e.locked.clone();
        for f in edits::undo(&mut e.meta, &e.saved, key, |f| locked.contains(f)) {
            e.errors.remove(f);
            e.sources.remove(f);
        }
        self.fill_details(cx);
    }

    fn lock_detail(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(e) = self.edit() && !e.locked.remove(key) {
            e.locked.insert(key.to_owned());
        }
        cx.notify();
    }

    fn save_details(&mut self, cx: &mut Context<Self>) {
        let Some(d) = &mut self.details else { return };
        let Some(e) = d.edit.take() else { return };
        let signed_in = self.account.is_some();
        self.with_book(cx, "Failed to save", move |library, hash| Ok(edits::save(library, hash, e.meta, edits::words(&e.tags), &e.cover, signed_in)));
    }

    fn choose_cover(&mut self, cx: &mut Context<Self>) {
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some("Select Image".into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(files))) = chosen.await else { return };
            let read = apart(move || files.first().and_then(|f| std::fs::read(f).ok()));
            let Some(bytes) = read.await.ok().flatten() else { return };
            let _ = this.update(cx, |this, cx| this.new_cover(bytes, cx));
        })
        .detach();
    }

    /// Looks for a cover there, in the browser, where one can be picked.
    fn browse_covers(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        let opened = self.surf(url, crate::browser::For::Cover, window, cx, |this, left, _, cx| {
            let crate::browser::Left::Image(url) = left else { return };
            if let Some(s) = this.edit().and_then(|e| e.search.as_mut()) {
                s.picked = Some(url);
            }
            cx.notify();
        });
        // Without one the reader's own has to do.
        if opened.is_err() {
            cx.open_url(url);
        }
    }

    fn take_picked(&mut self, cx: &mut Context<Self>) {
        let Some(url) = self.edit().and_then(|e| e.search.as_mut()).and_then(|s| s.picked.take()) else { return };
        let read = apart(move || readest_core::feeds::picture_at(&url));
        cx.spawn(async move |this, cx| {
            let bytes = read.await.ok().flatten().unwrap_or_default();
            let _ = this.update(cx, |this, cx| {
                let good = crate::catalogs::decoded(&bytes).is_some();
                this.new_cover(bytes, cx);
                if let Some(e) = this.edit().filter(|_| good) {
                    e.search = None;
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn new_cover(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        match crate::catalogs::decoded(&bytes) {
            Some(picture) => {
                if let Some(e) = self.edit() {
                    (e.cover, e.picture) = (Cover::New(bytes), Some(picture));
                }
            }
            None => self.say("Could not load the cover image. Try another image or download it and use Replace.", true, cx),
        }
        cx.notify();
    }

    fn find_doi(&mut self, cx: &mut Context<Self>) {
        let Some(e) = self.edit() else { return };
        let id = edits::text_of("identifier", &e.meta);
        let requested = id.clone();
        let owner = e.fields[0].1.entity_id();
        e.lookup = Some("Look up DOI");
        let asked = apart(move || edits::doi_source(&id).map(|s| Suggestion::new(s, None, edits::doi(&id).map(str::to_owned))));
        cx.spawn(async move |this, cx| {
            let result = asked.await.unwrap_or_else(|_| Err("DOI lookup failed".into()));
            let _ = this.update(cx, |this, cx| {
                let Some(e) = this.edit().filter(|e| e.fields[0].1.entity_id() == owner) else { return };
                e.lookup = None;
                if edits::text_of("identifier", &e.meta) != requested {
                    return cx.notify();
                }
                match result {
                    Ok(source) => e.found = Some(vec![source]),
                    Err(message) => this.say(message, true, cx),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn find_details(&mut self, cx: &mut Context<Self>) {
        if self.account.is_none() {
            return self.say("Please log in to continue", true, cx);
        }
        let cloud = self.sync.cloud.clone();
        let Some(e) = self.edit() else { return };
        e.lookup = Some("Auto-Retrieve");
        let get = |key: &str| edits::text_of(key, &e.meta);
        let (title, author, isbn) = (get("title"), get("author"), edits::check_isbn(&get("isbn")).ok());
        let language = edits::all_of(e.meta.get("language")).first().and_then(|l| l.split(['-', '_']).next().map(str::to_lowercase)).filter(|l| l.len() >= 2).unwrap_or_else(|| "en".into());
        let asked = apart(move || {
            cloud.find_metadata(&title, &author, isbn.as_deref(), &language).map(|found| {
                found.into_iter().map(|s| {
                    let cover = s.metadata.get(COVER).and_then(|u| u.as_str()).filter(|u| u.starts_with("https://")).and_then(|u| opds::picture(&Default::default(), u).ok());
                    Suggestion::new(s, cover.and_then(|c| crate::catalogs::decoded(&c)), None)
                }).collect::<Vec<_>>()
            })
        });
        cx.spawn(async move |this, cx| {
            let found = asked.await;
            let _ = this.update(cx, |this, cx| {
                let Some(e) = this.edit() else { return };
                e.lookup = None;
                match found {
                    Ok(Ok(found)) => e.found = Some(found),
                    _ => this.say("Failed to retrieve metadata", true, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn take_source(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(e) = self.edit() else { return };
        let Some(Suggestion { mut source, picture, .. }) = e.found.take().and_then(|mut f| (i < f.len()).then(|| f.swap_remove(i))) else { return };
        e.preview = None;
        let locked = e.locked.clone();
        if let Some(values) = source.metadata.remove("tags").filter(|_| !locked.contains("tags")) {
            let mut tags = edits::words(&e.tags);
            for tag in edits::all_of(Some(&values)) {
                if !tags.contains(&tag) { tags.push(tag); }
            }
            e.tags = tags.join(", ");
        }
        for key in edits::take(&mut e.meta, &source, |f| locked.contains(f)) {
            e.sources.insert(key, (source.provider_name.clone(), source.confidence));
        }
        let address = e.meta.remove(COVER).and_then(|u| u.as_str().map(str::to_owned));
        if let (Some(address), Some(picture)) = (address, picture) {
            e.picture = Some(picture);
            let got = apart(move || opds::picture(&Default::default(), &address).ok());
            cx.spawn(async move |this, cx| {
                let Some(bytes) = got.await.ok().flatten() else { return };
                let _ = this.update(cx, |this, cx| this.new_cover(bytes, cx));
            })
            .detach();
        }
        self.fill_details(cx);
    }

    fn render_edit(&self, d: &Details, e: &Edit, wide: f32, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let square = |name: &'static str, label: SharedString, on: bool| {
            div().id(label.clone()).role(gpui::Role::Button).aria_label(label.clone()).tooltip(ui::tip(label, &t)).size_8().flex_none().flex().items_center().justify_center().rounded_md().capsule().cursor_pointer()
                .map(|el| if on { el.bg(if t.eink { t.text } else { t.base300 }) } else { el.hover(move |s| s.bg(t.base200)) }).fades_in(t, 150.).child(icon(name, 16., if on && t.eink { t.base100 } else { t.text }))
        };
        let field = |(key, label, _): Shown, cx: &mut Context<Self>| {
            let locked = e.locked.contains(key);
            let input = e.fields.iter().find(|f| f.0 == key).map(|f| f.1.clone());
            let required = ["title", "author"].contains(&key);
            let below = match (e.errors.get(key), e.sources.get(key)) {
                (Some(error), _) => Some(div().pt_1().flex().items_center().gap_1().text_size(px(11.2)).child(icon("MdError", 14., t.error())).child(error.clone())),
                (_, Some((name, sure_))) => Some(div().pt_1().flex().items_center().gap_1().text_size(px(11.2)).child(icon("MdOutlineInfo", 12., sure(*sure_))).child(format!("{}{} ({sure_}%)", name[..1.min(name.len())].to_uppercase(), name.get(1..).unwrap_or_default()))),
                _ => None,
            };
            div().w_full().py_2().flex().flex_col()
                .child(
                    div().min_h_8().flex().items_center().gap_2()
                        .child(div().flex_1().min_w_0().truncate().text_size(px(11.9)).text_color(t.faint(0.85)).child(if required { format!("{label} *") } else { label.to_owned() }))
                        .when(key == "description", |el| {
                            let resize = |delta: isize| move |this: &mut Self, _: &gpui::ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                                if let Some(e) = this.edit() {
                                    e.description_lines = e.description_lines.saturating_add_signed(delta).clamp(4, 24);
                                    cx.notify();
                                }
                            };
                            el.child(square(if e.preview.is_some() { "MdEdit" } else { "MdVisibility" }, "Preview description".into(), e.preview.is_some())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    if let Some(e) = this.edit() && e.preview.take().is_none() {
                                        e.preview = e.fields.iter().find(|f| f.0 == "description").map(|f| edits::description(f.1.read(cx).text()));
                                    }
                                    cx.notify();
                                })))
                                .child(square("MdRemove", "Shrink description".into(), false).on_click(cx.listener(resize(-4))))
                                .child(square("MdAdd", "Expand description".into(), false).on_click(cx.listener(resize(4))))
                        })
                        .when(edits::is_edited(&e.meta, key) && !locked, |el| el.child(square("MdRestartAlt", format!("Reset {label}").into(), false).on_click(cx.listener(move |this, _, _, cx| this.undo_detail(key, cx)))))
                        .child(square(if locked { "MdLock" } else { "MdLockOpen" }, format!("{} {label}", if locked { "Unlock" } else { "Lock" }).into(), locked).mr(px(-8.)).on_click(cx.listener(move |this, _, _, cx| this.lock_detail(key, cx)))),
                )
                .children(input.map(|f| {
                    if key == "description" && let Some(d) = &e.preview {
                        return div().text_color(t.quiet).child(description(d));
                    }
                    let height = if key == "description" { 21. * e.description_lines as f32 } else { 24. };
                    div().relative().h(px(height)).line_height(px(21.)).when(!(locked && f.read(cx).text().is_empty()), |el| el.child(f.clone())).when(locked, |el| el.opacity(0.5).child(div().absolute().inset_0().occlude().cursor_default()))
                }))
                .children(below)
                .into_any_element()
        };
        let boxed = |all: &[Shown], cx: &mut Context<Self>| ui::card(all.iter().map(|f| field(*f, cx)).collect::<Vec<_>>(), &t);
        let locked = e.locked.contains(COVER);
        let across = (wide * 0.3).min(128.);
        let face = match (&e.picture, &e.cover) {
            (Some(p), _) => div().relative().w(px(across)).h(px(across * 41. / 28.)).child(img(p.clone()).size_full().object_fit(gpui::ObjectFit::Cover)).when(self.shelf.look.spine, |el| el.child(crate::stream::spine(0.))).into_any_element(),
            (_, Cover::Gone) => self.render_bare_cover(&d.book, across),
            _ => self.render_cover(&d.book, across),
        };
        let tool = |name: &'static str, label: &'static str, on: bool, off: bool| {
            div().id(label).role(gpui::Role::Button).aria_label(label).tooltip(ui::tip(label, &t)).w(px((across - 4.) / 2.)).h_9().flex().items_center().justify_center().rounded_md().capsule().lined(&t).bg(if on { t.base300 } else { t.base200 })
                .map(|el| if off { el.opacity(0.5).cursor_default() } else { el.cursor_pointer().hover(move |s| s.bg(t.base300)).fades_in(t, 150.) }).child(icon(name, 16., t.text))
        };
        let cover = div().w(px(across)).flex_none().flex().flex_col().justify_between().gap_2()
            .child(div().id("cover-face").when(!locked, |el| el.cursor_pointer().on_click(cx.listener(|this, _, _, cx| this.choose_cover(cx)))).child(face))
            .child(
                div().flex().flex_wrap().gap_1()
                    .child(tool("MdEdit", "Change cover image", false, locked).when(!locked, |el| el.on_click(cx.listener(|this, _, _, cx| this.choose_cover(cx)))))
                    .child(tool("MdOutlineSearch", "Search Book Covers", false, locked).when(!locked, |el| el.on_click(cx.listener(|this, _, _, cx| {
                        let (name, template) = (cx.new(|cx| Field::new("", cx)), cx.new(|cx| Field::new("https://example.com/images?q=%WORD%", cx)));
                        if let Some(e) = this.edit() {
                            e.search = Some(Search { name, template, adding: false, picked: None, error: "" });
                        }
                        cx.notify();
                    }))))
                    .child(tool("MdDelete", "Remove cover image", false, locked).when(!locked, |el| el.on_click(cx.listener(|this, _, _, cx| {
                        if let Some(e) = this.edit() {
                            (e.cover, e.picture) = (Cover::Gone, None);
                        }
                        cx.notify();
                    }))))
                    .child(tool(if locked { "MdLock" } else { "MdLockOpen" }, if locked { "Unlock cover" } else { "Lock cover" }, locked, false).on_click(cx.listener(|this, _, _, cx| this.lock_detail(COVER, cx)))),
            );
        let all = shown().count() + 1;
        let bare = |name: &'static str, label: &'static str, off: bool| {
            div().id(label).role(gpui::Role::Button).aria_label(label).h_10().px_3().flex().items_center().gap(px(6.)).rounded_md().capsule().child(icon(name, 16., t.text)).child(label).map(|el| if off { el.opacity(0.5).cursor_default() } else { el.cursor_pointer().hover(move |s| s.bg(t.base200)).fades_in(t, 150.) })
        };
        let (none, every, asks) = (e.locked.is_empty(), e.locked.len() == all, e.lookup.is_some());
        let retrieve = |label: &'static str| {
            let glyph = if e.lookup == Some(label) { ui::spinner(16., t.text, &t).into_any_element() } else { icon("MdOutlineSearch", 16., t.text).into_any_element() };
            div().id(label).role(gpui::Role::Button).aria_label(label).h_10().px_3().flex().items_center().gap_2().rounded_md().capsule().lined(&t).bg(t.base200).child(glyph).child(label)
                .map(|el| if asks { el.opacity(0.5).cursor_default() } else { el.cursor_pointer().hover(move |s| s.bg(t.base300)).fades_in(t, 150.) })
        };
        let wrong = !e.errors.is_empty();
        let half = px((wide - 16.) / 2.);
        div().flex().flex_col().gap_4()
            .child(div().flex().gap_4().child(cover).child(div().flex_1().min_w_0().child(boxed(&HEAD, cx))))
            .child(div().flex().flex_wrap().gap_4().children(GROUPS.map(|g| div().when(wide >= 500., |el| el.w(half)).when(wide < 500., |el| el.w_full()).child(boxed(g, cx)))))
            .child(boxed(&[DESCRIPTION], cx))
            .child(
                div().mt_2().flex().flex_wrap().items_center().gap_2()
                    .when(edits::doi(&edits::text_of("identifier", &e.meta)).is_some(), |el| el.child(retrieve("Look up DOI")
                        .tooltip(ui::tip("Look up this DOI on Crossref and OpenAlex", &t))
                        .when(!asks, |el| el.on_click(cx.listener(|this, _, _, cx| this.find_doi(cx))))))
                    .child(retrieve("Auto-Retrieve").when(!asks, |el| el.on_click(cx.listener(|this, _, _, cx| this.find_details(cx)))))
                    .child(
                        div().flex().items_center().gap_1().border_l_1().border_color(t.base300).pl_2()
                            .child(bare("MdLockOpen", "Unlock All", none).on_click(cx.listener(|this, _, _, cx| {
                                if let Some(e) = this.edit() {
                                    e.locked.clear();
                                }
                                cx.notify();
                            })))
                            .child(bare("MdLock", "Lock All", every).on_click(cx.listener(|this, _, _, cx| {
                                if let Some(e) = this.edit() {
                                    e.locked = shown().map(|s| s.0.to_owned()).chain([COVER.to_owned()]).collect();
                                }
                                cx.notify();
                            }))),
                    ),
            )
            .child(
                div().flex().justify_between().gap_2()
                    .child(ui::plate("Reset", t.base100, t.text, &t).on_click(cx.listener(|this, _, _, cx| this.edit_details(cx))))
                    .child(
                        div().flex().gap_2()
                            .child(ui::plate("Cancel", t.base100, t.text, &t).on_click(cx.listener(|this, _, _, cx| {
                                if let Some(d) = &mut this.details {
                                    d.edit = None;
                                }
                                cx.notify();
                            })))
                            .child(ui::plate("Save", t.text, t.base100, &t).map(|el| if wrong { el.opacity(0.5).cursor_default() } else { el.on_click(cx.listener(|this, _, _, cx| this.save_details(cx))) })),
                    ),
            )
            .into_any_element()
    }

    /// What is over the form: its shade closes only this.
    fn over_edit(&self, inside: impl IntoElement, wide: f32, cx: &mut Context<Self>) -> AnyElement {
        ui::darkens(div().absolute().inset_0().occlude(), 0.5).flex().items_center().justify_center().p_4()
            .on_mouse_down(MouseButton::Left, cx.listener(|this, _, _, cx| {
                cx.stop_propagation();
                if let Some(e) = this.edit() {
                    (e.found, e.search) = (None, None);
                }
                cx.notify();
            }))
            .child(ui::springs(crate::motion::DIALOG, ui::dialog_box(wide, &self.theme).max_h(relative(0.8)).child(inside)))
            .into_any_element()
    }

    fn render_sources(&self, found: &[Suggestion], cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            if let Some(e) = this.edit() {
                e.found = None;
            }
            cx.notify();
        };
        let row = |id: SharedString| div().id(id).role(gpui::Role::Button).w_full().p_3().rounded_md().bg(t.base200).lined(&t).cursor_pointer().hover(move |s| s.bg(t.base300.opacity(0.75))).fades_in(t, 150.);
        let all = found.iter().enumerate().map(|(i, Suggestion { source: s, picture, doi, summary })| {
            let get = |key: &str| edits::text_of(key, &s.metadata);
            let about = [edits::all_of(s.metadata.get("language")).first().cloned().unwrap_or_default(), get("publisher"), get("published")].into_iter().filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" • ");
            let number = Some(get("isbn")).filter(|v| !v.is_empty()).unwrap_or_else(|| get("identifier"));
            let doi = doi.as_deref();
            let label = if doi.is_some() || s.provider_label.is_empty() { &s.provider_name } else { &s.provider_label };
            let tags = get("tags");
            let across = 128.;
            let bare = Book { title: get("title"), author: get("author"), ..Book::default() };
            row(format!("source {i}").into()).flex().items_start().gap_4()
                .when(picture.is_some() || !bare.title.is_empty(), |el| el.child(div().w(px(across)).h(px(across * 41. / 28.)).flex_none().map(|el| match picture {
                    Some(p) => el.child(img(p.clone()).size_full().object_fit(gpui::ObjectFit::Cover)),
                    None => el.child(self.render_bare_cover(&bare, across)),
                })))
                .child(
                    div().flex_1().min_w_0()
                        .child(div().flex().items_center().gap_2()
                            .child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(label.clone()))
                            .child(div().flex_none().flex().items_center().gap_1().text_sm()
                                .child(if s.confidence >= 90. { icon("MdOutlineCheck", 16., sure(s.confidence)).into_any_element() } else { div().text_color(sure(s.confidence)).child(if s.confidence >= 70. { "⚠" } else { "?" }).into_any_element() })
                                .child(format!("{}%", s.confidence))))
                        .when_some(doi, |el, id| el.child(div().mt_1().text_xs().text_color(t.quiet).truncate().child(format!("DOI {id}"))))
                        .when(!bare.title.is_empty(), |el| el.child(div().mt_2().font_weight(FontWeight::MEDIUM).child(bare.title)))
                        .when(!bare.author.is_empty(), |el| el.child(bare.author))
                        .when(!about.is_empty(), |el| el.child(about))
                        .when(!number.is_empty(), |el| el.child(format!("ISBN: {number}")))
                        .when(!tags.is_empty(), |el| el.child(div().mt_2().text_sm().text_color(t.quiet).child(tags)))
                        .when_some(summary.as_ref(), |el, d| el.child(div().mt_2().text_sm().when(doi.is_none(), |el| el.line_clamp(3)).child(description(d)))),
                )
                .on_click(cx.listener(move |this, _, _, cx| this.take_source(i, cx)))
        }).collect::<Vec<_>>();
        let body = div().id("sources").p_6()
            .child(div().mb_4().text_size(px(18.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).child("Select Metadata Source"))
            .child(div().flex().flex_col().gap_3().children(all).child(row("Keep manual input".into()).flex().items_center().gap_2().child(icon("MdOutlineEdit", 16., t.text)).child(div().font_weight(FontWeight::MEDIUM).child("Keep manual input")).on_click(cx.listener(move |this, _, _, cx| close(this, cx)))))
            .child(div().mt_6().flex().justify_end().child(ui::plate("Cancel", t.base100, t.text, &t).on_click(cx.listener(move |this, _, _, cx| close(this, cx)))));
        self.over_edit(ui::scrolls(div().flex_1(), body), 448., cx)
    }

    fn render_cover_search(&self, e: &Edit, s: &Search, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let query = [edits::text_of("title", &e.meta), edits::text_of("author", &e.meta)].into_iter().filter(|v| !v.is_empty()).collect::<Vec<_>>().join(" ");
        let none = query.trim().is_empty();
        let to = |template: &str| readest_core::dictionary::address(template, query.trim());
        let tile = |name: &'static str, label: &'static str| {
            div().id(label).role(gpui::Role::Button).aria_label(label).w(relative(0.485)).min_h_24().px_3().py_4().flex().flex_col().items_center().justify_center().gap_2().rounded_lg().border_1().border_color(if t.eink { t.text } else { t.base200 }).cursor_pointer()
                .child(div().id("round").size_10().rounded_full().flex().items_center().justify_center().bg(t.base200).hover(move |s| s.bg(t.base300)).fades_in(t, 150.).child(icon(name, 20., t.text))).child(label)
        };
        let engines = edits::ENGINES.into_iter().zip(["SiGoogle", "TbBrandBing", "SiDuckduckgo"]).map(|((label, template), name)| {
            let address = to(template);
            tile(name, label).when(none, |el| el.opacity(0.5)).when(!none, |el| el.on_click(cx.listener(move |this, _, window, cx| this.browse_covers(&address, window, cx))))
        }).collect::<Vec<_>>();
        let own = self.settings.cover_search_engines.iter().map(|engine| {
            let (address, gone) = (to(&engine.url_template), engine.id.clone());
            div().w_full().flex().items_center().gap_2().pr_1()
                .child(div().id(SharedString::from(engine.id.clone())).role(gpui::Role::Button).aria_label(engine.name.clone()).flex_1().min_w_0().min_h_11().flex().items_center().gap_3().cursor_pointer().child(icon("MdLanguage", 20., t.text)).child(div().truncate().child(crate::ui::said(engine.name.clone()))).when(!none, |el| el.on_click(cx.listener(move |this, _, window, cx| this.browse_covers(&address, window, cx)))))
                .child(ui::button("MdClose", 16., format!("Remove {}", engine.name), &t).on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| s.cover_search_engines.retain(|e| e.id != gone));
                    cx.notify();
                })))
                .into_any_element()
        }).collect::<Vec<_>>();
        let body = div().id("cover-search").px_6().pb_6().flex().flex_col().gap_4()
            .child(div().pt_3().text_center().font_weight(FontWeight::BOLD).child("Search Book Covers"))
            .child(div().text_color(t.quiet).child("Browse for an image, choose the cover, then confirm it in the cover panel."))
            .children(s.picked.clone().map(|url| div().p_4().flex().flex_col().gap_3().rounded_lg().border_1().border_color(t.base300)
                .child("Use this image as the book cover?").child(div().text_sm().text_color(t.quiet).line_clamp(3).child(crate::ui::said(url)))
                .child(div().flex().flex_wrap().justify_end().gap_2()
                    .child(ui::plate("Cancel", t.base100, t.text, &t).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(s) = this.edit().and_then(|e| e.search.as_mut()) {
                            s.picked = None;
                        }
                        cx.notify();
                    })))
                    .child(ui::plate("Use this cover", t.text, t.base100, &t).on_click(cx.listener(|this, _, _, cx| this.take_picked(cx)))))))
            .child(div().flex().flex_wrap().gap_3().children(engines).child(tile("MdAdd", "Add Search Engine").on_click(cx.listener(|this, _, _, cx| {
                if let Some(s) = this.edit().and_then(|e| e.search.as_mut()) {
                    s.adding = true;
                }
                cx.notify();
            }))))
            .when(!own.is_empty(), |el| el.child(ui::card(own, &t)))
            .when(s.adding, |el| el.child(
                div().flex().flex_col().gap_3()
                    .child(div().flex().flex_col().gap_1().child("Name").child(ui::input(&s.name, &t)))
                    .child(div().flex().flex_col().gap_1().child("URL Template").child(ui::input(&s.template, &t)))
                    .child(div().text_color(t.quiet).child("Use %WORD% where the cover search query should appear"))
                    .child(div().flex().justify_end().gap_2()
                        .child(ui::plate("Cancel", t.base100, t.text, &t).on_click(cx.listener(|this, _, _, cx| {
                            if let Some(s) = this.edit().and_then(|e| e.search.as_mut()) {
                                (s.adding, s.error) = (false, "");
                            }
                            cx.notify();
                        })))
                        .child(ui::plate("Save", t.text, t.base100, &t).on_click(cx.listener(|this, _, _, cx| this.add_engine(cx))))),
            ))
            .when(!s.error.is_empty(), |el| el.child(div().text_color(t.error()).child(s.error)));
        self.over_edit(ui::scrolls(div().flex_1(), body), 480., cx)
    }

    fn add_engine(&mut self, cx: &mut Context<Self>) {
        let Some(s) = self.edit().and_then(|e| e.search.as_mut()) else { return };
        let (name, template) = (s.name.read(cx).text().trim().to_owned(), s.template.read(cx).text().trim().to_owned());
        if name.is_empty() || !edits::is_engine(&template) {
            s.error = "Enter a name and an http(s) URL template containing %WORD%";
            return cx.notify();
        }
        (s.adding, s.error) = (false, "");
        for field in [s.name.clone(), s.template.clone()] {
            field.update(cx, |f, cx| f.set("", cx));
        }
        self.set(|s| s.cover_search_engines.push(CoverEngine { id: id(), name, url_template: template }));
        cx.notify();
    }
}
