//! Settings: TTS.

use super::options;
use crate::{
    Readest,
    color::hex,
    theme,
    ui::{card, heading, icon, row},
};
use gpui::{Context, Div, div, prelude::*, px};

const QUICK: [u32; 5] = [0xffd700, 0x00ced1, 0xff69b4, 0x90ee90, 0xffa500];

impl Readest {
    pub fn voice_tab(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (self.theme, &self.settings);
        let now = theme::read(&s.tts_highlight_color).unwrap_or(0x808080);
        let own: Vec<u32> = s.custom_tts_highlight_colors.iter().filter_map(|c| theme::read(c)).collect();
        let dots: Vec<_> = QUICK.into_iter().map(|c| (c, false)).chain(own.into_iter().map(|c| (c, true))).map(|(color, own)| {
            let delete = div().id("delete").role(gpui::Role::Button).aria_label("Delete").absolute().top(px(-4.)).right(px(-4.)).p(px(2.)).rounded_full().bg(theme::hsla(0xef4444)).child(icon("MdClose", 12., gpui::white()));
            div()
                .id(("quick", color as usize))
                .role(gpui::Role::Button)
                .aria_label(hex(color))
                .group("dot")
                .relative()
                .size_7()
                .rounded_full()
                .border_2()
                .border_color(if color == now { theme::hsla(0x6366f1) } else { t.base300 })
                .bg(theme::hsla(color))
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| s.tts_highlight_color = hex(color));
                    cx.notify();
                }))
                .when(own, |el| {
                    el.child(delete.invisible().group_hover("dot", |s| s.visible()).on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        this.set(|s| s.custom_tts_highlight_colors.retain(|c| theme::read(c) != Some(color)));
                        cx.notify();
                    })))
                })
        }).collect();
        // Chosen here, a color is kept among the quick ones.
        let color = self.color_adder("tts-color", "Choose color", now, cx, |this, color, _| {
            let known = QUICK.contains(&color) || this.settings.custom_tts_highlight_colors.iter().any(|c| theme::read(c) == Some(color));
            this.set(|s| {
                s.tts_highlight_color = hex(color);
                if !known {
                    s.custom_tts_highlight_colors.push(hex(color));
                }
            });
        });
        let styles = options([("highlight", "Highlighter"), ("underline", "Underline"), ("strikethrough", "Strikethrough"), ("squiggly", "Squiggly"), ("outline", "Outline")]);
        div()
            .child(heading("Voices", &t).mt_0())
            .child(card([self.leads("Voice Library", self.voice_status(), cx, super::Sub::Voices), self.speakers_row(cx)], &t))
            .child(heading("TTS Highlighting", &t))
            .child(card([
                self.choice("Granularity", &s.tts_highlight_granularity, options([("word", "Word"), ("sentence", "Sentence")]), cx, |s, v| s.tts_highlight_granularity = v),
                self.choice("Style", &s.tts_highlight_style, styles, cx, |s, v| s.tts_highlight_style = v),
                row("Color", color),
                row("Quick Colors", div().my_4().max_w(gpui::relative(0.65)).flex().flex_wrap().justify_end().gap_2().children(dots)),
                self.toggle_noted(true, "Hide Text Ahead of Highlight", "Gradually reveal text as Read Aloud reaches it", s.tts_hide_text_ahead, cx, |s, v| s.tts_hide_text_ahead = v),
            ], &t))
            .children(["ja", "ko"].iter().any(|l| crate::words::own_lang().starts_with(l)).then(|| div().child(heading("Speech", &t)).child(card([
                self.toggle_noted(true, "Skip Parenthetical Readings", "Do not speak readings or Hanja glosses in parentheses after a word", s.tts_skip_inline_annotations, cx, |s, v| s.tts_skip_inline_annotations = v),
            ], &t))))
            .child(heading("Media Info", &t))
            .child(card([
                self.choice("Player Style", &s.tts_player_style, options([("full", "Full"), ("minimal", "Minimal")]), cx, |s, v| s.tts_player_style = v),
                self.choice("Update Frequency", &s.tts_media_metadata, options([("sentence", "Every Sentence"), ("paragraph", "Every Paragraph"), ("chapter", "Every Chapter")]), cx, |s, v| s.tts_media_metadata = v),
            ], &t))
            .child(heading("Audio Cache", &t))
            .child(card([
                self.toggle_noted(true, "Cache Synthesized Audio", "Reuse generated speech across sessions without refetching", s.tts_cache, cx, |s, v| s.tts_cache = v),
                self.choice_if(s.tts_cache, "Storage Limit", &s.tts_cache_megabytes.to_string(), options([("50", "50 MB"), ("100", "100 MB"), ("200", "200 MB"), ("500", "500 MB"), ("1024", "1 GB")]), cx, |s, v| s.tts_cache_megabytes = v.parse().unwrap_or(200)),
            ], &t))
    }
}
