//! Settings: Layout.

use super::options;
use crate::{
    Readest, theme,
    ui::{self, card, heading, row},
};
use gpui::{AnyElement, Context, Div, div, prelude::*};
use readest_core::library::Settings;

impl Readest {
    pub fn layout_tab(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (&self.theme, &self.settings);
        let reader = self.reader.as_ref();
        let own = !s.use_book_layout;
        let chinese = reader.is_some_and(|r| r.languages.iter().any(|l| l.to_lowercase().starts_with("zh")));
        let mut paragraph = vec![
            self.toggle("Use Book Layout", s.use_book_layout, cx, |s, on| s.use_book_layout = on),
            self.number_if(own, "Paragraph Margin", s.paragraph_margin, 0.1, (0., 4.), cx, |s, v| s.paragraph_margin = v),
            self.number_if(own, "Line Spacing", s.line_height, 0.1, (1., 3.), cx, |s, v| s.line_height = v),
        ];
        if !chinese {
            paragraph.push(self.number_if(own, "Word Spacing", s.word_spacing, 0.5, (-4., 8.), cx, |s, v| s.word_spacing = v));
        }
        paragraph.extend([
            self.number_if(own, "Letter Spacing", s.letter_spacing, 0.5, (-2., 4.), cx, |s, v| s.letter_spacing = v),
            self.number_if(own, "Text Indent", s.text_indent, 1., (-2., 4.), cx, |s, v| s.text_indent = v),
            self.toggle_if(own, "Full Justification", s.full_justification, cx, |s, on| s.full_justification = on),
            self.toggle_if(own, "Hyphenation", s.hyphenation, cx, |s, on| s.hyphenation = on),
            self.toggle_noted(reader.is_some_and(|r| !r.fixed), "Remove Blank Lines", "Hide empty lines between paragraphs in this book.", s.remove_blank_lines, cx, |s, on| s.remove_blank_lines = on),
        ]);
        // Beside a header or a footer the margin has to have room for it.
        // Beside a camera there is room for the line already.
        fn least(line: f32) -> f32 {
            ((line - f32::from(crate::device::around().cutout.top)) / 4.).round().max(0.) * 4.
        }
        // A vertical book has its header and footer at its sides.
        let vertical = reader.is_some_and(|r| r.vertical());
        let (over, under) = (s.show_header && !vertical, s.show_footer && !vertical);
        let top = if over {
            self.number("Top Margin (px)", s.margin_top_px, 4., (least(16.) - f32::from(crate::device::around().cutout.top), 144.), cx, |s, v| s.margin_top_px = v)
        } else {
            self.number("Top Margin (px)", s.compact_margin_top_px, 4., (0., 144.), cx, |s, v| s.compact_margin_top_px = v)
        };
        let bottom = if under {
            self.number("Bottom Margin (px)", s.margin_bottom_px, 4., (16., 144.), cx, |s, v| s.margin_bottom_px = v)
        } else {
            self.number("Bottom Margin (px)", s.compact_margin_bottom_px, 4., (0., 144.), cx, |s, v| s.compact_margin_bottom_px = v)
        };
        let page = [
            top,
            bottom,
            if vertical && s.show_footer {
                self.number("Left Margin (px)", s.margin_left_px, 4., (0., 144.), cx, |s, v| s.margin_left_px = v)
            } else {
                self.number("Left Margin (px)", s.compact_margin_left_px, 4., (0., 144.), cx, |s, v| s.compact_margin_left_px = v)
            },
            if vertical && s.show_header {
                self.number("Right Margin (px)", s.margin_right_px, 4., (0., 144.), cx, |s, v| s.margin_right_px = v)
            } else {
                self.number("Right Margin (px)", s.compact_margin_right_px, 4., (0., 144.), cx, |s, v| s.compact_margin_right_px = v)
            },
            self.number("Additional Margin (%)", s.gap_percent, 1., (0., 30.), cx, |s, v| s.gap_percent = v),
            self.number_if(!vertical, "Column Gap (px)", s.column_gap_px, 4., (0., 200.), cx, |s, v| s.column_gap_px = v),
            self.number("Maximum Number of Columns", s.max_column_count as f32, 1., (1., 4.), cx, |s, v| s.max_column_count = v.round() as usize),
            self.number(if vertical { "Maximum Column Height" } else { "Maximum Column Width" }, s.max_inline_size, 50., (200., 9999.), cx, |s, v| s.max_inline_size = v),
            self.number(if vertical { "Maximum Column Width" } else { "Maximum Column Height" }, s.max_block_size, 50., (400., 9999.), cx, |s, v| s.max_block_size = v),
        ];
        let foot = s.show_footer;
        let styles = options([("fraction", "Page Number"), ("percentage", "Percentage"), ("reference", "Reference Pages")]);
        let mut around = vec![
            self.toggle("Show Header", s.show_header, cx, |s, on| {
                s.show_header = on;
                // The line needs its room.
                s.margin_top_px = if on { s.margin_top_px.max(least(44.)) } else { s.margin_top_px };
            }),
            self.toggle("Show Footer", foot, cx, |s, on| {
                s.show_footer = on;
                s.margin_bottom_px = if on { s.margin_bottom_px.max(44.) } else { s.margin_bottom_px };
            }),
            self.toggle_if(foot, "Remaining Time", s.show_remaining_time, cx, |s, on| s.show_remaining_time = on),
            self.toggle_if(foot, "Remaining Pages", s.show_remaining_pages, cx, |s, on| s.show_remaining_pages = on),
            self.toggle_if(foot, "Reading Progress", s.show_progress_info, cx, |s, on| s.show_progress_info = on),
            self.choice_if(s.show_progress_info, "Reading Progress Style", &s.progress_style, styles, cx, |s, v| s.progress_style = v),
        ];
        if s.progress_style == "reference" && reader.is_none_or(|r| !r.printed) {
            around.push(self.number_if(s.show_progress_info, "Reference Page Count", s.reference_page_count as f32, 1., (0., 10000.), cx, |s, v| s.reference_page_count = v.round() as u64));
        }
        around.extend([
            self.toggle_if(foot, "Progress Bar", s.show_sticky_progress_bar, cx, |s, on| s.show_sticky_progress_bar = on),
            self.toggle_if(foot, "Solid Footer in Scrolled Mode", s.solid_scrolled_footer, cx, |s, on| s.solid_scrolled_footer = on),
            self.toggle_if(foot, "Current Time", s.show_current_time, cx, |s, on| s.show_current_time = on),
        ]);
        if s.show_current_time {
            around.push(self.toggle_if(foot, "Use 24 Hour Clock", s.use24_hour_clock, cx, |s, on| s.use24_hour_clock = on));
        }
        around.extend([
            self.toggle_if(foot, "Battery Status", s.show_current_battery_status, cx, |s, on| s.show_current_battery_status = on),
            self.toggle_if(foot && s.show_current_battery_status, "Battery Percentage", s.show_battery_percentage, cx, |s, on| s.show_battery_percentage = on),
            self.number("Font Size", s.header_footer_font_size, 1., (8., 24.), cx, |s, v| s.header_footer_font_size = v),
            self.colored("Text Color", &s.header_footer_text_color, "#808080", false, cx, |s, v| s.header_footer_text_color = v),
            self.colored("Background Color", &s.header_footer_background, "#808080", true, cx, |s, v| s.header_footer_background = v),
        ]);
        if theme::read(&s.header_footer_background).is_some() {
            around.push(self.number("Opacity", s.header_footer_bg_opacity, 0.05, (0.1, 1.), cx, |s, v| s.header_footer_bg_opacity = v));
        }
        div()
            .child(div().px_4().child(self.toggle("Override Book Layout", s.override_layout, cx, |s, on| s.override_layout = on)))
            .children(self.writing_mode(cx))
            .when(vertical, |el| el.child(heading("Border Frame", t)).child(card([
                self.toggle("Double Border", s.double_border, cx, |s, on| s.double_border = on),
                row("Border Color", div().flex().gap_4().children([("red", 0xef4444, 1.), ("black", 0, 0.5)].map(|(name, color, part)| {
                    let (on, color) = (s.border_color == name, theme::hsla(color));
                    let el = div().id(name).role(gpui::Role::RadioButton).aria_label(name).size_8().rounded_full().cursor_pointer().bg(if on { color } else { color.opacity(0.5) }).when(on && part < 1., |el| el.bg(color));
                    el.hover(move |s| s.bg(color)).on_click(cx.listener(move |this, _, _, cx| {
                        this.set(|s| s.border_color = name.into());
                        cx.notify();
                    }))
                }))),
            ], t)))
            .child(heading("Paragraph", t))
            .child(card(paragraph, t))
            .child(heading("Page", t))
            .child(card(page, t))
            .child(heading("Header & Footer", t))
            .child(card(around, t))
    }

    /// A color of the theme's, or none, or one of the reader's choice, which is then shown beside.
    fn colored(&self, label: &'static str, now: &str, first: &'static str, none: bool, cx: &mut Context<Self>, set: fn(&mut Settings, String)) -> AnyElement {
        let color = theme::read(now);
        let auto = if none { "auto" } else { "" };
        let kinds = if none { options([("auto", "Auto"), ("none", "None"), ("custom", "Custom")]) } else { options([("auto", "Auto"), ("custom", "Custom")]) };
        let kind = if color.is_some() { "custom" } else if now == "none" { "none" } else { "auto" };
        let value = self.value(true, label, kind, kinds, cx, move |this, kind, _| {
            this.set(|s| set(s, match kind.as_str() {
                "custom" => first.into(),
                "none" => "none".into(),
                _ => auto.into(),
            }));
        });
        let swatch = color.map(|c| self.color_input(format!("{label} color"), label, c, false, cx, move |this, color, _| this.set(|s| set(s, crate::color::hex(color)))));
        row(label, div().flex().items_center().gap_3().children(swatch).child(value))
    }

    /// Which way the text and the pages go, for a book in a language where that may be another.
    fn writing_mode(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        const MAY: [&str; 11] = ["zh", "ja", "ko", "ar", "he", "fa", "ur", "dv", "ps", "sd", "yi"];
        let (t, r) = (&self.theme, self.reader.as_ref()?);
        let languages = readest_core::edits::all_of(r.book.meta("language"));
        let first = languages.first()?.split(['-', '_']).next()?.to_lowercase();
        if r.fixed || !MAY.contains(&&*first) {
            return None;
        }
        let modes = [("MdOutlineAutoMode", "Default", "auto"), ("MdOutlineTextRotationNone", "Horizontal Direction", "horizontal-tb"), ("MdTextRotateVertical", "Vertical Direction", "vertical-rl"), ("TbTextDirectionRtl", "RTL Direction", "horizontal-rl")];
        let now = self.settings.writing_mode.clone();
        Some(div().px_4().py_2().flex().items_center().justify_between().child("Writing Mode").child(div().flex().gap_4().children(modes.map(|(name, label, mode)| {
            ui::button(name, 20., label, t).rounded_full().when(now == mode, |el| el.bg(t.base300)).on_click(cx.listener(move |this, _, _, cx| {
                this.set(|s| s.writing_mode = mode.into());
                cx.notify();
            }))
        }))))
    }
}
