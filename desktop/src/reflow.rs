//! PDF-specific preferences. The generated chapters use the regular EPUB reader.
use crate::{Readest, mods, ui};
use gpui::{AnyElement, Context, FontWeight, Role, div, prelude::*, px};
use readest_core::{library::lock, pdf::reflow::{Math, Notes, Options}, reader::Ask};
use std::{fs, io, path::Path};

pub const MATH: [(Math, &str); 3] = [(Math::Auto, "Automatic"), (Math::Original, "As printed"), (Math::Text, "Prefer text")];
pub const NOTES: [(Notes, &str); 4] = [(Notes::Auto, "Automatic"), (Notes::Inline, "On the page"), (Notes::Popup, "Pop-ups"), (Notes::None, "No footnotes")];

// Local to this copy of the book. Only the two choices are stored, never the notes.
fn read_options(file: &Path) -> Option<Options> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

fn write_options(file: &Path, options: Option<Options>) -> io::Result<()> {
    let Some(options) = options else {
        return match fs::remove_file(file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    };
    let next = file.with_extension("new");
    fs::write(&next, serde_json::to_vec(&options)?)?;
    fs::rename(next, file)
}

pub struct Panel {
    local: Option<Options>,
}

impl Readest {
    pub fn switch_reflow(&mut self, enabled: bool) {
        let Some(r) = self.reader.as_mut() else { return };
        r.bars = false;
        r.auto = None;
        r.close_popups();
        let options = enabled.then(|| {
            let file = lock(&self.library).book_dir(&r.book.hash).join("reflow.json");
            read_options(&file).unwrap_or_else(|| mods::mods().reflow)
        });
        r.ask(Ask::Reflow(options));
    }

    pub fn reflow_options(&mut self) {
        if let Some(r) = &mut self.reader {
            let file = lock(&self.library).book_dir(&r.book.hash).join("reflow.json");
            r.bars = false;
            r.reflow_panel = Some(Panel { local: read_options(&file) });
        }
    }

    fn set_reflow_options(&mut self, options: Option<Options>, cx: &mut Context<Self>) {
        let Some(r) = &mut self.reader else { return };
        let file = lock(&self.library).book_dir(&r.book.hash).join("reflow.json");
        match write_options(&file, options) {
            Ok(()) => {
                r.reflow_panel = Some(Panel { local: options });
                r.ask(Ask::Reflow(Some(options.unwrap_or_else(|| mods::mods().reflow))));
            }
            Err(e) => self.say(format!("Could not save reflow options. {e}"), true, cx),
        }
        cx.notify();
    }

    pub fn render_reflow_panel(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let local = self.reader.as_ref()?.reflow_panel.as_ref()?.local;
        let options = local.unwrap_or_else(|| mods::mods().reflow);
        let row = |group: &'static str, label: &'static str, option: Options, cx: &mut Context<Self>| {
            let on = option == options;
            div().id(gpui::SharedString::from(format!("{group} {label}"))).role(Role::RadioButton).aria_label(format!("{group}, {label}"))
                .aria_toggled(if on { gpui::Toggled::True } else { gpui::Toggled::False })
                .min_h(px(46.)).px_3().flex().items_center().justify_between().cursor_pointer()
                .hover(move |s| s.bg(t.base200)).child(label)
                .when(on, |el| el.child(ui::icon("MdCheck", 20., t.tint(t.primary, 1.))))
                .on_click(cx.listener(move |this, _, _, cx| this.set_reflow_options(Some(option), cx))).into_any_element()
        };
        let math = MATH.map(|(math, label)| row("Math", label, Options { math, ..options }, cx));
        let notes = NOTES.map(|(notes, label)| row("Footnotes", label, Options { notes, ..options }, cx));
        let hint = |text: &'static str| div().mt_2().text_sm().text_color(t.quiet).child(text);
        let content = div()
            .child(hint(if local.is_some() { "Saved for this PDF on this device." } else { "Using defaults from Mods. Changes apply only to this PDF." }))
            .child(ui::heading("Math", &t).mt_3()).child(ui::full_card(math, &t))
            .child(hint(match options.math {
                Math::Auto => "Keep complex formulas as printed and reflow ordinary text.",
                Math::Original => "Keep lines containing formulas as printed.",
                Math::Text => "Use the reading font for simple symbols. Preserve complex formulas.",
            }))
            .child(ui::heading("Footnotes", &t).mt_3()).child(ui::full_card(notes, &t))
            .child(hint(match options.notes {
                Notes::Auto => "Keep detected footnotes on the page.",
                Notes::Inline => "Group notes below the text with a divider.",
                Notes::Popup => "Tap a linked number to read its note. Unmatched notes stay on the page.",
                Notes::None => "Treat possible notes as ordinary text.",
            }))
            .when(local.is_some(), |el| el.child(ui::plate("Use Mods defaults", t.base200, t.text, &t)
                .mt_3().w_full().h(px(48.)).on_click(cx.listener(|this, _, _, cx| this.set_reflow_options(None, cx)))));
        let close = |this: &mut Self, cx: &mut Context<Self>| {
            cx.stop_propagation();
            if let Some(r) = &mut this.reader {
                r.reflow_panel = None;
            }
            cx.notify();
        };
        let head = div().flex_none().flex().items_center().justify_between().pl_5().pr_1().py_1().border_b_1().border_color(t.lines())
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Reflow options"))
            .child(ui::button("MdClose", 18., "Close", &t).size(px(48.)).on_click(cx.listener(move |this, _, _, cx| close(this, cx))));
        let inside = div().id("reflow-panel").px_5().pt_2().pb_5().child(content);
        let body = ui::scrolls(div().max_h(px((ui::high() * 0.85 - 60.).max(72.))), inside);
        let shade = ui::darkens(div().absolute().inset_0().occlude(), if t.eink { 0. } else { 0.36 })
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(move |this, _, _, cx| close(this, cx)));
        Some(div().absolute().inset_0().flex().items_center().justify_center().p_3()
            .child(shade).child(ui::dialog_box(448., &t).child(head).child(body)).into_any_element())
    }
}

#[test]
fn per_book_preferences_survive_reopening_and_can_follow_mods_again() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    fs::create_dir(&dir).unwrap();
    let file = dir.join("reflow.json");
    let options = Options { math: Math::Original, notes: Notes::Popup };
    assert_eq!(read_options(&file), None);
    write_options(&file, Some(options)).unwrap();
    assert_eq!(read_options(&file), Some(options));
    assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
    write_options(&file, None).unwrap();
    assert_eq!(read_options(&file), None);
    fs::remove_dir(dir).unwrap();
}
