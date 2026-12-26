//! Highlights and notes to a file and from one: Readest's ExportMarkdownDialog and ImportAnnotationsDialog.

use crate::{
    Readest,
    dialogs::Dialog,
    field::{Field, Typed},
    integrations::apart,
    reader::picture,
    settings::options,
    sidebar::Side,
    theme,
    ui::{self, Raised, icon},
};
use gpui::{AnyElement, ClipboardItem, Context, Div, Entity, FontWeight, PathPromptOptions, RenderImage, SharedString, Stateful, Subscription, Task, Window, div, img, prelude::*, px, relative};
use readest_core::{
    cloud::safe_name,
    dictionary::Look,
    fonts,
    library::Settings,
    passing::{self, Export, From, Group, TEMPLATE},
    reader::Ask,
    sheet,
};
use std::{collections::HashMap, sync::Arc};

pub struct Exporting {
    all: Arc<Vec<Group>>,
    advanced: bool,
    source: bool,
    template: Entity<Field>,
    _typed: Subscription,
    /// The sentences around the notes, once they were asked for and are there.
    contexts: Option<Arc<HashMap<String, String>>>,
    reads: bool,
    /// Something was changed since the rest was made.
    stale: bool,
    /// The file, whether it has anything in it, and how it looks: by its first lines, or as pictures.
    out: Arc<str>,
    some: bool,
    // ponytail: the first thousand; all of a long file would be laid out in every frame.
    lines: SharedString,
    look: Vec<Arc<RenderImage>>,
    /// It is being made.
    works: Option<Task<()>>,
    scale: f32,
}

type Part = (&'static str, fn(&mut Export) -> &mut bool);
const PARTS: [Part; 11] = [
    ("Title", |e| &mut e.include_title), ("Author", |e| &mut e.include_author), ("Export Date", |e| &mut e.include_date), ("Cover Image", |e| &mut e.include_cover_image), ("Chapter Titles", |e| &mut e.include_chapter_titles),
    ("Chapter Separator", |e| &mut e.include_chapter_separator), ("Highlights", |e| &mut e.include_quotes), ("Context", |e| &mut e.include_context), ("Notes", |e| &mut e.include_notes), ("Page Number", |e| &mut e.include_page_number),
    ("Note Date", |e| &mut e.include_timestamp),
];

/// What a template can have in it: how far in, the words, and what they are for.
type Help = (&'static str, bool, &'static [(f32, &'static [&'static str], &'static str)]);
const HELP: [Help; 4] = [
    ("Template Syntax:", true, &[
        (0., &["{{ variable }}"], "Insert value"), (0., &["{{ variable | date }}"], "Format date (locale)"), (0., &["{{ variable | date('%Y-%m-%d') }}"], "Format date (custom)"), (0., &["{% if variable %}...{% endif %}"], "Conditional"),
        (0., &["{% for item in list %}...{% endfor %}"], "Loop"),
    ]),
    ("Available Variables:", false, &[
        (0., &["title"], "Book title"), (0., &["author"], "Book author"), (0., &["exportDate"], "Export date"), (0., &["coverImageUrl"], "Public cover image URL (empty if unavailable)"), (0., &["chapters"], "Array of chapters"),
        (16., &["chapter.title"], "Chapter title"), (16., &["chapter.annotations"], "Array of annotations"), (32., &["annotation.text"], "Highlighted text"), (32., &["annotation.context"], "Sentence around the highlight"),
        (32., &["annotation.note"], "Annotation note"), (32., &["annotation.style"], "Annotation style: underline | highlight | squiggly"), (32., &["annotation.color"], "Annotation color: yellow | red | green | blue | violet"),
        (32., &["annotation.page"], "Annotation page number"), (32., &["annotation.timestamp"], "Annotation time"), (32., &["annotation.link"], "Annotation link (follows the selected Link Type)"),
        (32., &["annotation.appLink"], "App deeplink (readest://)"), (32., &["annotation.webLink"], "Universal web link (https://)"),
    ]),
    ("Available Formatters:", true, &[
        (0., &["date", "date('%Y-%m-%d')"], "Format date"), (0., &["blockquote"], "Markdown block quote (> per line)"), (0., &["nl2br"], "Newlines to <br>"), (0., &["upper", "lower", "capitalize", "title"], "Change case"), (0., &["trim"], "Trim whitespace"),
        (0., &["truncate(n)"], "Truncate to n characters"), (0., &["replace('a', 'b')"], "Replace text"), (0., &["default(val)"], "Fallback value"), (0., &["length"], "Get length"), (0., &["first", "last"], "First/last element"), (0., &["join(', ')"], "Join array"),
    ]),
    ("Date Format Tokens:", true, &[(0., &["%Y"], "Year (4 digits)"), (0., &["%m"], "Month (01-12)"), (0., &["%d"], "Day (01-31)"), (0., &["%H"], "Hour (00-23)"), (0., &["%M"], "Minute (00-59)"), (0., &["%S"], "Second (00-59)")]),
];

/// How wide the box is, and the preview in it.
fn wide(window: &Window) -> (f32, f32) {
    let box_ = (f32::from(window.viewport_size().width) * 0.75).min(1024.);
    (box_, box_ - 64.)
}

impl Readest {
    pub fn show_export(&mut self, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        let mut all: Vec<(Option<usize>, Group)> = Vec::new();
        for note in Side::in_order(r).into_iter().map(|i| r.notes[i].clone()).filter(|n| n.kind != "notebook" && n.kind != "form") {
            let of = Side::contents_of(r, &note);
            match all.iter_mut().find(|(i, _)| *i == of) {
                Some((_, g)) => g.notes.push(note),
                None => all.push((of, Group { label: r.chapter(of), notes: vec![note] })),
            }
        }
        if all.is_empty() {
            return self.say("No annotations to export", false, cx);
        }
        all.sort_by_key(|(i, _)| *i);
        let own = self.settings.note_export_config.template().to_owned();
        let template = cx.new(|cx| {
            let mut f = Field::new("", cx).lines();
            f.set(own, cx);
            f
        });
        let _typed = cx.subscribe(&template, |this, field, typed: &Typed, cx| {
            if let Typed::Changed = typed {
                let text = field.read(cx).text().to_owned();
                this.export_as(cx, |e| e.custom_template = if text == TEMPLATE { String::new() } else { text });
            }
        });
        self.menu = None;
        self.dialog = Some(Dialog::Export(Box::new(Exporting { works: None, lines: "".into(), all: Arc::new(all.into_iter().map(|(_, g)| g).collect()), advanced: false, source: false, template, _typed, contexts: None, reads: false, stale: true, out: "".into(), some: false, look: Vec::new(), scale: 1. })));
        cx.notify();
    }

    fn exporting(&mut self) -> Option<&mut Exporting> {
        match &mut self.dialog {
            Some(Dialog::Export(e)) => Some(e),
            _ => None,
        }
    }

    fn export_as(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Export)) {
        self.set(|s| {
            change(&mut s.note_export_config);
            s.note_export_config.export_as_plain_text = s.note_export_config.is_text();
        });
        self.exported_anew(cx);
    }

    fn exported_anew(&mut self, cx: &mut Context<Self>) {
        if let Some(e) = self.exporting() {
            e.stale = true;
        }
        cx.notify();
    }

    /// Makes the file and its preview anew, if they have to be.
    pub fn write_export(&mut self, window: &Window, cx: &mut Context<Self>) {
        let (export, t, scale) = (self.settings.note_export_config.clone(), self.theme, window.scale_factor());
        let (Some(r), Some(Dialog::Export(e))) = (&self.reader, &mut self.dialog) else { return };
        if !std::mem::take(&mut e.stale) {
            return;
        }
        if export.wants_context() && !e.reads {
            e.reads = true;
            let (path, notes) = (r.path.clone(), e.all.iter().flat_map(|g| g.notes.clone()).collect::<Vec<_>>());
            let read = apart(move || passing::contexts(&path, &notes));
            cx.spawn(async move |this, cx| {
                let contexts = read.await.unwrap_or_default();
                let _ = this.update(cx, |this, cx| {
                    if let Some(e) = this.exporting() {
                        e.contexts = Some(contexts.into());
                    }
                    this.exported_anew(cx);
                });
            })
            .detach();
        }
        let color = |c| crate::color::hex(theme::number(c));
        let look = Look { width: wide(window).1 - 32., scale, dark: t.dark, text: color(t.text), primary: color(t.primary), size: 0.875 };
        let looks = !export.is_json() && !export.is_text() && !e.source;
        let (all, book, contexts, library) = (e.all.clone(), r.book.clone(), e.contexts.clone().unwrap_or_default(), self.library.clone());
        // Of thousands of notes that takes a while.
        let made = apart(move || {
            let groups = export.chosen(&all);
            let config = readest_core::library::lock(&library).open_book(&book.hash).map(|o| o.config().clone()).unwrap_or_default();
            let out = export.render(&book, &groups, &contexts, &config);
            let lines = if out.is_empty() { "No content to preview".into() } else { out.lines().take(1000).collect::<Vec<_>>().join("\n") };
            let look = if looks { look.page(&sheet::markdown(&out), &fonts::of(&Settings::default())).parts.into_iter().map(picture).collect() } else { Vec::new() };
            (!groups.is_empty(), Arc::<str>::from(out), SharedString::from(lines), look)
        });
        e.works = Some(cx.spawn(async move |this, cx| {
            let Ok((some, out, lines, look)) = made.await else { return };
            let _ = this.update(cx, |this, cx| {
                if let Some(e) = this.exporting() {
                    (e.some, e.out, e.lines, e.look, e.scale, e.works) = (some, out, lines, look, scale, None);
                }
                cx.notify();
            });
        }));
    }

    pub fn render_export(&self, window: &Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (Some(Dialog::Export(e)), t, export) = (&self.dialog, self.theme, &self.settings.note_export_config) else { return None };
        let bold = |label: &'static str| div().text_size(px(16.)).line_height(px(24.)).font_weight(FontWeight::BOLD).child(label);
        let blue = theme::hsla(0x3b82f6);
        let (custom, json) = (export.use_custom_template, export.is_json());
        let mut body = div().id("export").px_8().py_2().pb_4().flex().flex_col().gap_4().child(
            div().flex().items_center().justify_between().gap_3().child(bold("Format")).child(self.select(
                "Format",
                &export.export_format,
                options([("markdown", "Markdown"), ("text", "Plain Text"), ("json", "JSON (Readest)")]),
                true,
                cx,
                |this, v, cx| this.export_as(cx, move |e| e.export_format = v),
            ).w(px(180.))),
        );
        if json {
            body = body.child(div().text_xs().text_color(t.faint(0.7)).child("A machine-readable file that Readest can import back into any book."));
        } else {
            let parts = PARTS.map(|(label, part)| {
                let on = *part(&mut export.clone());
                let tick = ui::checkbox(label, on, &t);
                div().w(relative(0.333)).pr_6().child(if custom { tick.cursor_default() } else { tick.on_click(cx.listener(move |this, _, _, cx| this.export_as(cx, |e| *part(e) = !on))) })
            });
            body = body.child(
                div().flex().flex_col().gap_3().child(bold("Format Options"))
                    .child(div().flex().flex_wrap().gap_y_3().when(custom, |el| el.opacity(0.5)).children(parts))
                    .child(div().flex().items_center().justify_between().gap_3().child("Annotation Link").child(self.select(
                        "Annotation Link",
                        &export.link_type,
                        options([("app", "App Link"), ("web", "Web Link")]),
                        true,
                        cx,
                        |this, v, cx| this.export_as(cx, move |e| e.link_type = v),
                    ).w(px(180.)))),
            );
        }
        let (colors, styles) = passing::kinds(&e.all);
        if colors.len() > 1 || styles.len() > 1 {
            let flip = |list: &mut Vec<String>, one: &String| match list.iter().position(|v| v == one) {
                Some(i) => drop(list.remove(i)),
                None => list.push(one.clone()),
            };
            let line = |label: &'static str, boxes: Vec<Stateful<Div>>| div().flex().flex_col().gap_2().child(div().font_weight(FontWeight::MEDIUM).child(label)).child(div().flex().flex_wrap().gap_x_6().gap_y_2().children(boxes));
            let mut filter = div().flex().flex_col().gap_3().child(bold("Filter Annotations"));
            if colors.len() > 1 {
                filter = filter.child(line("Colors", colors.into_iter().map(|c| {
                    let own = self.settings.user_highlight_colors.iter().find(|u| u.hex == c.trim().to_lowercase()).and_then(|u| u.label.clone());
                    let label = own.or_else(|| self.settings.default_highlight_labels.get(&c).cloned()).map(|l| l.trim().to_owned()).filter(|l| !l.is_empty()).unwrap_or_else(|| c.clone());
                    let dot = div().size_3().flex_none().rounded_full().border_1().border_color(t.faint(0.2)).bg(theme::highlight(&c));
                    ui::ticked(label, !export.excluded_colors.contains(&c), Some(dot), &t).on_click(cx.listener(move |this, _, _, cx| this.export_as(cx, |e| flip(&mut e.excluded_colors, &c))))
                }).collect()));
            }
            if styles.len() > 1 {
                filter = filter.child(line("Styles", styles.into_iter().map(|s| ui::checkbox(s.clone(), !export.excluded_styles.contains(&s), &t).on_click(cx.listener(move |this, _, _, cx| this.export_as(cx, |e| flip(&mut e.excluded_styles, &s))))).collect()));
            }
            body = body.child(filter);
        }
        if !json {
            let shown = e.advanced;
            body = body.child(
                div().flex().flex_col().gap_3()
                    .child(div().flex().items_center().justify_between().child(bold("Advanced")).child(ui::link(if shown { "Hide" } else { "Show" }, blue).on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(e) = this.exporting() {
                            e.advanced = !shown;
                        }
                        cx.notify();
                    }))))
                    .when(shown, |el| el.child(ui::checkbox("Use Custom Template", custom, &t).font_weight(FontWeight::MEDIUM).on_click(cx.listener(move |this, _, _, cx| this.export_as(cx, |e| e.use_custom_template = !custom)))))
                    .when(shown && custom, |el| el.child(self.render_template(&e.template, blue, cx))),
            );
        }
        let plain = json || export.is_text() || e.source;
        let (sheet, height) = (div().id("export-preview").p_4(), f32::from(window.viewport_size().height));
        let sheet = if plain || e.look.is_empty() {
            let mono = json || e.source;
            sheet.text_xs().line_height(px(16.)).when(mono, |el| el.font_family(ui::MONO)).child(e.lines.clone())
        } else {
            sheet.children(e.look.iter().map(|p| img(p.clone()).w(px(i32::from(p.size(0).width) as f32 / e.scale)).h(px(i32::from(p.size(0).height) as f32 / e.scale)).flex_none()))
        };
        let source = e.source;
        body = body.child(
            div().flex().flex_col().gap_2()
                .child(div().flex().items_center().justify_between().child(bold("Preview")).when(!json, |el| el.child(ui::checkbox("Show Source", source, &t).on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(e) = this.exporting() {
                        e.source = !source;
                    }
                    this.exported_anew(cx);
                })))))
                .child(ui::scrolls(div().rounded_lg().bg(t.base200).lined(&t).max_h(px(height * 0.4)), sheet)),
        );
        let ready = e.some && e.works.is_none() && (!export.wants_context() || e.contexts.is_some());
        let small = |el: Stateful<Div>| el.h_8().px_3();
        let foot = div().mt_4().flex().justify_end().gap_4()
            .child(small(ui::plate("Cancel", t.base100, t.text, &t)).on_click(cx.listener(|this, _, window, cx| {
                this.close_dialog(window, cx);
                cx.notify();
            })))
            .child(small(ui::plate("Export", t.text, t.base100, &t)).map(|el| if ready { el.on_click(cx.listener(|this, _, window, cx| this.save_export(window, cx))) } else { el.opacity(0.5).cursor_default() }));
        Some(self.panel("Export Annotations", wide(window).0, ui::scrolls(div().flex_1(), body.child(foot)), cx))
    }

    fn render_template(&self, template: &Entity<Field>, blue: gpui::Hsla, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let code = |s: &'static str| div().px_1().rounded(px(2.)).bg(t.base300).font_family(ui::MONO).child(s);
        let help = HELP.iter().map(|(title, mono, lines)| {
            div().child(div().mb_2().font_weight(FontWeight::BOLD).child(*title)).child(div().flex().flex_col().gap_1().children(lines.iter().map(|(left, words, what)| {
                let mut line = div().pl(px(*left)).flex().flex_wrap().gap_1().when(*mono, |el| el.font_family(ui::MONO));
                for (i, w) in words.iter().enumerate() {
                    line = line.when(i > 0, |el| el.child("/")).child(code(w));
                }
                line.child(format!("- {what}"))
            })))
        });
        div().flex().flex_col().gap_3()
            .child(
                div().flex().flex_col().gap_2()
                    .child(div().flex().items_center().justify_between().child(div().font_weight(FontWeight::MEDIUM).child("Export Template")).child(ui::link("Reset Template", blue).on_click(cx.listener(|this, _, _, cx| {
                        if let Some(e) = this.exporting() {
                            e.template.clone().update(cx, |f, cx| f.set(TEMPLATE, cx));
                        }
                        this.export_as(cx, |e| e.custom_template.clear());
                    }))))
                    .child(ui::input(template, &t).h(px(208.)).text_xs().line_height(px(16.)).font_family(ui::MONO)),
            )
            .child(div().rounded_lg().p_3().bg(t.base200).lined(&t).flex().flex_col().gap_3().text_xs().line_height(px(16.)).children(help))
    }

    fn save_export(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let export = &self.settings.note_export_config;
        let (json, ending) = (export.is_json(), if export.is_text() { "txt" } else { "md" });
        let (Some(r), Some(Dialog::Export(e))) = (&self.reader, &self.dialog) else { return };
        let (out, name) = (e.out.clone(), safe_name(&r.book.title));
        let name = if json { format!("{name}-annotations.json") } else { format!("{name}.{ending}") };
        if !json {
            cx.write_to_clipboard(ClipboardItem::new_string(out.to_string()));
        }
        self.close_dialog(window, cx);
        let chosen = crate::device::save_path(cx, dirs::document_dir(), &name);
        cx.spawn_in(window, async move |this, cx| {
            let saved = match chosen.await {
                Ok(Some(path)) => std::fs::write(&path, out.as_bytes()).is_ok() && crate::device::put(&path).is_ok(),
                _ => false,
            };
            let (said, failed) = match (saved, json) {
                (true, _) => ("Exported successfully", false),
                (_, true) => ("Failed to export annotations.", true),
                _ => ("Copied to clipboard", false),
            };
            let _ = this.update(cx, |this, cx| this.say(said, failed, cx));
        })
        .detach();
        cx.notify();
    }

    pub fn render_import(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let row = |picture: &'static str, title: &'static str, status: &'static str, from: From| {
            div().id(title).role(gpui::Role::Button).aria_label(title).w_full().py_4().pr_4().flex().items_center().gap_3().cursor_pointer()
                .child(div().size_9().flex_none().flex().items_center().justify_center().rounded_full().bg(t.base200).lined(&t).child(icon(picture, 20., t.faint(0.7))))
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(title).child(div().truncate().text_size(px(ui::em(11.9))).line_height(px(ui::em(17.85))).text_color(t.faint(0.65)).child(status)))
                .child(icon("MdChevronRight", 20., t.faint(0.5)))
                .on_click(cx.listener(move |this, _, window, cx| this.import_notes(from, window, cx)))
                .into_any_element()
        };
        let body = div().px_6().pb_6()
            .child(ui::heading("Import From", &t).mt_0())
            .child(ui::card([
                row("MdDataObject", "Readest", "Readest annotations file (.json)", From::Readest),
                row("MdNightlightRound", "Moon+ Reader", "Moon+ Reader export file (.mrexpt)", From::Moon),
                row("MdMenuBook", "ReadEra", "ReadEra backup file (.bak)", From::ReadEra),
            ], &t))
            .child(div().mt_1().mb_2().pl_4().text_size(px(ui::em(11.2))).line_height(px(ui::em(18.2))).text_color(t.faint(0.65)).child("Import highlights and notes exported from Readest or another reading app."));
        self.panel("Import Annotations", 420., body, cx)
    }

    fn import_notes(&mut self, from: From, window: &mut Window, cx: &mut Context<Self>) {
        let title = match from {
            From::Readest => "Select Readest Annotations File",
            From::Moon => "Select Moon+ Reader Export File",
            From::ReadEra => "Select ReadEra Backup File",
        };
        self.close_dialog(window, cx);
        let chosen = cx.prompt_for_paths(PathPromptOptions { files: true, directories: false, multiple: false, prompt: Some(title.into()) });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(files))) = chosen.await else { return };
            let Some(file) = files.into_iter().next() else { return };
            let _ = this.update(cx, |this, cx| this.import_file(from, file, cx));
        })
        .detach();
        cx.notify();
    }

    pub fn import_file(&mut self, from: From, file: std::path::PathBuf, cx: &mut Context<Self>) {
        let Some(r) = &self.reader else { return };
        let (path, book) = (r.path.clone(), r.book.clone());
        self.say("Importing annotations...", false, cx);
        let read = apart(move || passing::read(from, &file, &path, &book).map_err(|e| e.to_string()));
        cx.spawn(async move |this, cx| {
            let done = read.await.unwrap_or_else(|_| Err("Failed to import annotations.".into()));
            let _ = this.update(cx, |this, cx| {
                let incoming = match done {
                    Ok(incoming) => incoming,
                    Err(e) => return this.say(e, true, cx),
                };
                let Some(r) = &this.reader else { return };
                let count = passing::merge(&mut r.notes.to_vec(), incoming.notes.clone());
                let mut parts = vec![if count > 0 { format!("Imported {count} annotations") } else { "No new annotations to import".into() }];
                if incoming.moved > 0 {
                    parts.push(format!("{} relocated", incoming.moved));
                }
                if incoming.unmatched > 0 {
                    parts.push(format!("{} not found in this book", incoming.unmatched));
                }
                let missing = incoming.unmatched > 0;
                if count > 0 {
                    r.ask(Ask::TakeIn(Box::new(incoming)));
                }
                this.say(parts.join(" · "), missing, cx);
            });
        })
        .detach();
    }
}
