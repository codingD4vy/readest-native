//! Settings: Behavior.

use super::options;
use crate::{
    Readest,
    ui::{card, heading},
};
use gpui::{Context, Div, div, prelude::*};

/// What can happen to text as soon as it is selected, by Readest's names: its label, its icon, and
/// what a message says when it is chosen.
pub const QUICK: [(&str, &str, &str, &str); 4] = [
    ("copy", "Copy", "FiCopy", "Copy text after selection"),
    ("highlight", "Highlight", "PiHighlighterFill", "Highlight text after selection"),
    ("search", "Search", "FiSearch", "Search text after selection"),
    ("tts", "Speak", "FaHeadphones", "Read text aloud after selection"),
];

impl Readest {
    pub fn behavior_tab(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (&self.theme, &self.settings);
        let fixed = self.reader.as_ref().is_some_and(|r| r.fixed);
        let mut scroll = vec![
            self.toggle("Scrolled Mode", s.scrolled, cx, |s, on| s.scrolled = on),
            self.toggle_if(s.scrolled, "Single Section Scroll", s.no_continuous_scroll, cx, |s, on| s.no_continuous_scroll = on),
        ];
        if fixed {
            scroll.push(self.number_if(s.scrolled, "Overlap Pixels", s.scrolling_overlap, 10., (0., 200.), cx, |s, v| s.scrolling_overlap = v));
        }
        let quick = s.enable_annotation_quick_actions;
        let mut actions = options([("", "None")]);
        actions.extend(QUICK.map(|q| (q.0.into(), q.1.into())));
        div()
            .child(heading("Scroll", t).mt_3())
            .child(card(scroll, t))
            .child(heading("Pagination", t))
            .child(card([
                self.toggle("Click to Paginate", !s.disable_click, cx, |s, on| s.disable_click = !on),
                self.toggle_if(!s.disable_click, "Click Both Sides", s.fullscreen_click_area, cx, |s, on| s.fullscreen_click_area = on),
                self.toggle_if(!s.disable_click && !s.fullscreen_click_area, "Swap Click Sides", s.swap_click_area, cx, |s, on| s.swap_click_area = on),
                self.toggle("Disable Double Click", s.disable_double_click, cx, |s, on| s.disable_double_click = on),
                self.toggle("Show Page Navigation Buttons", s.show_pagination_buttons, cx, |s, on| s.show_pagination_buttons = on),
                self.toggle_noted(true, "Stable Page Numbers", "Turn off to count pages by the screens of this device", s.stable_page_numbers, cx, |s, on| s.stable_page_numbers = on),
            ], t))
            .child(heading("Annotation Tools", t))
            .child(card([
                self.toggle("Enable Quick Actions", quick, cx, |s, on| s.enable_annotation_quick_actions = on),
                self.choice_if(quick, "Quick Action", s.annotation_quick_action.as_deref().unwrap_or_default(), actions, cx, |s, v| {
                    s.annotation_quick_action = Some(v).filter(|v| !v.is_empty());
                }),
                self.toggle("Show Instant Draw Button", s.show_instant_draw_button, cx, |s, on| s.show_instant_draw_button = on),
                self.toggle("Copy with Citation", s.copy_with_citation, cx, |s, on| s.copy_with_citation = on),
            ], t))
            .child(heading("Animation", t))
            .child(card([
                self.toggle_if(!s.is_eink, "Paging Animation", s.animated && !s.is_eink, cx, |s, on| s.animated = on),
                self.choice_if(s.animated && !s.is_eink, "Animation Style", &s.page_turn_style, options(crate::turn::STYLES), cx, |s, v| s.page_turn_style = v),
            ], t))
            .child(heading("Device", t))
            .child(card([
                self.toggle("E-Ink Mode", s.is_eink, cx, |s, on| s.is_eink = on),
                self.toggle_if(s.is_eink, "Color E-Ink Mode", s.is_color_eink, cx, |s, on| s.is_color_eink = on),
                self.toggle_noted(s.is_eink, "Hide Bookshelf Buttons", "Previous and Next in the library", s.hide_bookshelf_page_buttons, cx, |s, on| s.hide_bookshelf_page_buttons = on),
                self.toggle("Keep Screen Awake", s.screen_wake_lock, cx, |s, on| s.screen_wake_lock = on),
                self.toggle("Auto-hide Cursor", s.autohide_cursor, cx, |s, on| s.autohide_cursor = on),
                self.toggle("Reverse Mouse Wheel", s.reverse_wheel_paging, cx, |s, on| s.reverse_wheel_paging = on),
            ], t))
    }
}
