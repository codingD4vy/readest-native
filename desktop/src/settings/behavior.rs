//! Settings: Behavior.

use super::options;
use crate::{
    glass::Glassy, Readest,
    page::{Tool, tools},
    ui::{self, Fades, Raised, card, heading},
};
use gpui::{AnyElement, Context, Div, Role, Window, div, prelude::*, px};
use readest_core::phone;

/// What can happen to text as soon as it is selected, by Readest's names: its label, its icon, and
/// what a message says when it is chosen.
const QUICK: [(&str, &str, &str, &str); 7] = [
    ("copy", "Copy", "FiCopy", "Copy text after selection"),
    ("highlight", "Highlight", "PiHighlighterFill", "Highlight text after selection"),
    ("search", "Search", "FiSearch", "Search text after selection"),
    ("dictionary", "Dictionary", "LuBookA", "Look up text in dictionary after selection"),
    ("translate", "Translate", "BsTranslate", "Translate text after selection"),
    ("tts", "Speak", "FaHeadphones", "Read text aloud after selection"),
    ("share", "Share", "FiShare", "Share text after selection"),
];

pub fn quick() -> impl Iterator<Item = &'static (&'static str, &'static str, &'static str, &'static str)> {
    QUICK.iter().filter(|q| q.0 != "share" || crate::phone())
}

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
        scroll.push(self.toggle_if(s.scrolled, "Hide Scrollbar", s.hide_scrollbar, cx, |s, on| s.hide_scrollbar = on));
        let tap = |on_phones: &'static str, else_: &'static str| if phone() { on_phones } else { else_ };
        let mut pages = vec![
            self.toggle(tap("Tap to Paginate", "Click to Paginate"), !s.disable_click, cx, |s, on| s.disable_click = !on),
            self.toggle("Swipe to Paginate", !s.disable_swipe, cx, |s, on| s.disable_swipe = !on),
            self.toggle_if(!s.disable_click, tap("Tap Both Sides", "Click Both Sides"), s.fullscreen_click_area, cx, |s, on| s.fullscreen_click_area = on),
            self.toggle_if(!s.disable_click && !s.fullscreen_click_area, tap("Swap Tap Sides", "Swap Click Sides"), s.swap_click_area, cx, |s, on| s.swap_click_area = on),
            self.toggle(tap("Disable Double Tap", "Disable Double Click"), s.disable_double_click, cx, |s, on| s.disable_double_click = on),
        ];
        if self.reader.is_some() && !fixed {
            pages.push(self.choice("Open Images", &s.image_viewer_gesture, options([("tap", tap("Tap", "Click")), ("longPress", "Long Press")]), cx, |s, v| s.image_viewer_gesture = v));
        }
        pages.extend([
            self.toggle("Show Page Navigation Buttons", s.show_pagination_buttons, cx, |s, on| s.show_pagination_buttons = on),
            self.toggle_noted(true, "Stable Page Numbers", "Turn off to count pages by the screens of this device", s.stable_page_numbers, cx, |s, on| s.stable_page_numbers = on),
        ]);
        let quick = s.enable_annotation_quick_actions;
        let mut actions = options([("", "None")]);
        actions.extend(self::quick().map(|q| (q.0.into(), q.1.into())));
        // What only phones have.
        let mut device = vec![
            self.toggle("E-Ink Mode", s.is_eink, cx, |s, on| s.is_eink = on),
            self.toggle_if(s.is_eink, "Color E-Ink Mode", s.is_color_eink, cx, |s, on| s.is_color_eink = on),
            self.toggle_noted(s.is_eink, "Hide Bookshelf Buttons", "Previous and Next in the library", s.hide_bookshelf_page_buttons, cx, |s, on| s.hide_bookshelf_page_buttons = on),
        ];
        if phone() && !crate::device::ask("eink", "").is_empty() {
            let ways = options([("0", "Off"), ("5", "Every 5 pages"), ("10", "Every 10 pages"), ("15", "Every 15 pages"), ("20", "Every 20 pages")]);
            device.push(self.choice("Auto Full Refresh", &s.eink_auto_refresh_interval.to_string(), ways, cx, |s, v| s.eink_auto_refresh_interval = v.parse().unwrap_or(0)));
        }
        if phone() {
            let ways = [("auto", "MdOutlineScreenRotation", "Auto"), ("portrait", "IoPhonePortraitOutline", "Portrait"), ("landscape", "IoPhoneLandscapeOutline", "Landscape")].map(|(way, name, label)| {
                ui::round(name, 32., ui::em(14.), label, t).bg(if s.screen_orientation == way { t.base300 } else { t.base100 }).on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| s.screen_orientation = way.into());
                    cx.notify();
                }))
            });
            device.extend([
                ui::row("Orientation", div().flex().gap_4().children(ways)),
                self.toggle("Always Show Status Bar", s.always_show_status_bar, cx, |s, on| s.always_show_status_bar = on),
                self.toggle("System Screen Brightness", s.auto_screen_brightness, cx, |s, on| s.auto_screen_brightness = on),
                self.toggle_noted(true, "Swipe for Brightness", "Slide along the left edge", s.swipe_brightness_gesture, cx, |s, on| s.swipe_brightness_gesture = on),
            ]);
        }
        device.push(self.toggle("Gamepad Support", s.gamepad_enabled, cx, |s, on| s.gamepad_enabled = on));
        device.push(self.toggle("Keep Screen Awake", s.screen_wake_lock, cx, |s, on| s.screen_wake_lock = on));
        device.push(self.toggle("Keep Screen Awake During Read Aloud", s.tts_screen_wake_lock, cx, |s, on| s.tts_screen_wake_lock = on));
        if !phone() {
            device.push(self.toggle("Auto-hide Cursor", s.autohide_cursor, cx, |s, on| s.autohide_cursor = on));
        }
        device.push(self.toggle("Reverse Mouse Wheel", s.reverse_wheel_paging, cx, |s, on| s.reverse_wheel_paging = on));
        let turner = &s.hardware_page_turner;
        let mut keys = vec![self.toggle("Custom Page Turner", turner.enabled, cx, |s, on| s.hardware_page_turner.enabled = on)];
        if phone() {
            keys.insert(0, self.toggle("Use Volume Keys", s.volume_keys_to_flip, cx, |s, on| s.volume_keys_to_flip = on));
        }
        keys.extend(crate::keys::TURNS.map(|(id, label)| self.turner_row(id, label, cx)));
        div()
            .child(heading("Scroll", t).mt_0())
            .child(card(scroll, t))
            .child(heading("Pagination", t))
            .child(card(pages, t))
            .child(heading("Page Turner", t))
            .child(card(keys, t))
            .child(div().mt_1().px_4().text_size(px(ui::em(11.2))).line_height(px(ui::em(18.2))).text_color(t.faint(0.65)).child("Press a button on your remote controller or keyboard after tapping \"Set key\"."))
            .child(heading("Shortcuts", t))
            .child(card([self.leads("Keyboard Shortcuts", "Customize keyboard and mouse controls", cx, super::Sub::Shortcuts)], t))
            .child(heading("Annotation Tools", t))
            .child(card([
                self.toggle("Pull-Down to Bookmark", !s.disable_pull_down_to_bookmark, cx, |s, on| s.disable_pull_down_to_bookmark = !on),
                self.toggle("Enable Quick Actions", quick, cx, |s, on| s.enable_annotation_quick_actions = on),
                self.choice_if(quick, "Quick Action", s.annotation_quick_action.as_deref().unwrap_or_default(), actions, cx, |s, v| {
                    s.annotation_quick_action = Some(v).filter(|v| !v.is_empty());
                }),
                self.toggle_if(quick && s.annotation_quick_action.as_deref() == Some("dictionary"), "Keep Text Selected After Lookup", s.keep_selection_after_lookup, cx, |s, on| s.keep_selection_after_lookup = on),
                self.toggle("Show Instant Draw Button", s.show_instant_draw_button, cx, |s, on| s.show_instant_draw_button = on),
                self.toggle("Copy to Notebook", s.copy_to_notebook, cx, |s, on| s.copy_to_notebook = on),
                self.toggle("Copy with Citation", s.copy_with_citation, cx, |s, on| s.copy_with_citation = on),
            ], t).child(ui::low(self.leads("Customize Toolbar", "", cx, super::Sub::Toolbar), t)))
            .child(heading("Animation", t))
            .child(card([
                self.toggle_if(!s.is_eink, "Paging Animation", s.animated && !s.is_eink, cx, |s, on| s.animated = on),
                self.choice_if(s.animated && !s.is_eink, "Animation Style", &s.page_turn_style, options(crate::turn::STYLES), cx, |s, v| s.page_turn_style = v),
            ], t))
            .child(heading("Device", t))
            .child(card(device, t))
            .children(self.with_windows(cx))
            .child(heading("Update", t))
            .child(card([self.toggle("Check Updates on Start", s.auto_check_updates, cx, |s, on| s.auto_check_updates = on)], t))
    }

    /// The icon by the clock, and the start with Windows.
    #[cfg(windows)]
    fn with_windows(&self, cx: &mut Context<Self>) -> Option<Div> {
        use crate::tray::Tray;
        let (t, now) = (self.theme, Tray::read());
        let row = |label: &'static str, note: &'static str, can: bool, on: bool, change: fn(&mut Tray), cx: &mut Context<Self>| {
            let knob = ui::switch_if(can, false, label, on, &t).when(can, |el| el.on_click(cx.listener(move |this, _, _, cx| {
                let mut new = Tray::read();
                change(&mut new);
                if new.keep().is_err() {
                    this.say("Could not update the system tray settings", true, cx);
                }
                crate::windows::tray(cx);
                cx.notify();
            })));
            if note.is_empty() { ui::row(label, knob) } else { ui::noted(label, note, knob, &t) }
        };
        let tray = [
            row("Show Tray Icon", "", true, now.icon, |t| t.icon ^= true, cx),
            row("Close to Tray", "Keep running when the main window is closed", now.icon, now.closes_to_it, |t| t.closes_to_it ^= true, cx),
        ];
        let start = [
            row("Launch at Sign-In", "", true, now.launches, |t| t.launches ^= true, cx),
            row("Start in Tray", "Only when launched at sign-in", now.icon && now.launches, now.starts_in_it, |t| t.starts_in_it ^= true, cx),
        ];
        let covers = crate::explorer::on();
        let covers = ui::noted("Use Readest for File Explorer thumbnails", "Existing thumbnail providers are preserved", ui::switch_if(true, false, "Use Readest for File Explorer thumbnails", covers, &t).on_click(cx.listener(move |this, _, _, cx| {
            if crate::explorer::turn(!covers).is_err() {
                this.say("Could not update File Explorer thumbnails", true, cx);
            }
            cx.notify();
        })), &t);
        Some(gpui::div().child(heading("File Explorer", &t)).child(card([covers], &t)).child(heading("System Tray", &t)).child(card(tray, &t)).child(heading("Startup", &t)).child(card(start, &t)))
    }

    #[cfg(not(windows))]
    fn with_windows(&self, _: &mut Context<Self>) -> Option<Div> {
        None
    }

    /// One thing a page turner does, and the key for it.
    fn turner_row(&self, id: &'static str, label: &'static str, cx: &mut Context<Self>) -> AnyElement {
        let (t, turner) = (self.theme, &self.settings.hardware_page_turner);
        let (can, key) = (turner.enabled, turner.bindings.get(id).cloned().flatten());
        let listens = self.learning.as_ref().is_some_and(|l| l.id == id);
        let word = |name: &'static str, shown: String| {
            div().id(name).role(Role::Button).aria_label(format!("{label}: {shown}")).py_1().text_size(px(ui::em(11.9))).line_height(px(ui::em(17.85))).text_color(t.faint(0.7)).child(shown)
                .when(can, |el| el.cursor_pointer().readest_hover(t, move |s| s.text_color(t.text)))
        };
        let clear = (key.is_some() && !listens).then(|| word("clear", "Clear".into()).when(can, |el| el.on_click(cx.listener(move |this, _, _, cx| {
            this.set(|s| drop(s.hardware_page_turner.bindings.insert(id.into(), None)));
            cx.notify();
        }))));
        let shown = if listens { "Listening…".into() } else { key.map_or("Set key".into(), |k| k.shown()) };
        let set = word("set", shown).when(can, |el| el.on_click(cx.listener(move |this, _, _, cx| {
            if listens { this.learning = None } else { this.listen_for_key(id, None, cx) }
            cx.notify();
        })));
        ui::dim(id, can, ui::row(label, div().id(id).flex().items_center().gap_5().children(clear).child(set)))
    }

    /// The tools as the reader wants them: those in the toolbar, and the others.
    pub fn toolbar_page(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let items = &self.settings.annotation_toolbar_items;
        let known = |id: &str| tools().find(|t| t.id == id);
        // Tools this app hasn't got stay where they are, for the apps that have.
        let shown: Vec<(usize, &String)> = items.iter().enumerate().filter(|(_, i)| *i == "separator" || known(i).is_some()).collect();
        let hidden: Vec<&Tool> = tools().filter(|t| !items.iter().any(|i| i == t.id)).collect();
        let small = |label: &'static str, on: bool| div().id(label).role(Role::Button).h_6().px(px(9.)).flex().items_center().rounded_lg().capsule().text_xs().font_weight(gpui::FontWeight::SEMIBOLD).child(label).map(|el| if on { el.cursor_pointer().hover(move |s| s.bg(t.base300)).fades(t) } else { el.text_color(t.faint(0.2)) });
        let all = small("Add all", !hidden.is_empty()).when(!hidden.is_empty(), |el| el.on_click(cx.listener(|this, _, _, cx| {
            this.set(|s| {
                let others: Vec<String> = s.annotation_toolbar_items.drain(..).filter(|i| i != "separator" && !tools().any(|t| t.id == *i)).collect();
                s.annotation_toolbar_items = tools().map(|t| t.id.to_owned()).chain(others).collect();
            });
            cx.notify();
        })));
        let none = small("Clear all", !shown.is_empty()).when(!shown.is_empty(), |el| el.on_click(cx.listener(|this, _, _, cx| {
            this.set(|s| s.annotation_toolbar_items.retain(|i| i != "separator" && !tools().any(|t| t.id == *i)));
            cx.notify();
        })));
        let line = || div().h_5().w(px(1.)).bg(t.faint(0.25));
        let bar: Vec<_> = shown.iter().map(|&(at, id)| {
            let tool = known(id);
            let label = tool.map_or("Separator", |t| t.label);
            div().id(("chip", at)).role(Role::Button).aria_label(label).tooltip(ui::tip(label, &t)).relative().child(ui::finger()).size_8().flex().items_center().justify_center().rounded_md().capsule().cursor(gpui::CursorStyle::OpenHand).hover(move |s| s.bg(t.base200))
                .child(match tool { Some(tool) => ui::icon(tool.icon, ui::big(20.), t.text).into_any_element(), None => line().into_any_element() })
                .on_drag(Chip(Some(at), id.clone()), |chip, _, _, cx| { let chip = chip.clone(); cx.new(|_| chip) })
                .drag_over::<Chip>(move |s, _, _, _| s.bg(t.base200))
                .on_drop(cx.listener(move |this, chip: &Chip, _, cx| { cx.stop_propagation(); this.move_tool(chip, Some(at), cx) }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| drop(s.annotation_toolbar_items.remove(at)));
                    cx.notify();
                }))
        }).collect();
        let tray = hidden.into_iter().map(|t| (t.id, t.label, Some(t.icon))).chain([("separator", "Separator", None)]).map(|(id, label, name)| {
            div().id(id).role(Role::Button).aria_label(label).relative().child(ui::finger()).flex().items_center().gap(px(6.)).rounded_md().border_1().border_color(if t.eink { t.text } else { t.base300 }).bg(t.base100).px(px(10.)).py(px(6.)).text_sm().cursor(gpui::CursorStyle::OpenHand)
                .child(match name { Some(name) => ui::icon(name, 16., t.text).into_any_element(), None => div().w_4().flex().justify_center().child(line().h_4()).into_any_element() }).child(label)
                .on_drag(Chip(None, id.into()), |chip, _, _, cx| { let chip = chip.clone(); cx.new(|_| chip) })
                .on_click(cx.listener(move |this, _, _, cx| this.move_tool(&Chip(None, id.into()), None, cx)))
        }).collect::<Vec<_>>();
        let zone = || div().min_h_12().flex().flex_wrap().items_center().gap_2().rounded_lg().p_2();
        let name = |text: &'static str| div().mb_2().text_sm().font_weight(gpui::FontWeight::MEDIUM).text_color(t.faint(0.7)).child(text);
        let empty = bar.is_empty();
        div()
            .child(self.trail("Behavior", "Customize Toolbar", cx).mt(px(-16.)).child(div().flex().gap_1().child(all).child(none)))
            .child(self.about("Drag tools between the rows to show or hide them and reorder the toolbar. You can also tap a tool to move it."))
            .child(div().px_4().mb_5().child(name("In toolbar")).child(div().flex().child(
                zone().id("toolbar").border_1().border_color(if t.eink { t.text } else { t.faint(0.2) }).bg(crate::page::popup_color(&t)).raised(&t, Styled::shadow_2xl).children(bar)
                    .when(empty, |el| el.child(div().px_1().text_sm().text_color(t.faint(0.5)).child("No tools, drag one here")))
                    .on_drop(cx.listener(|this, chip: &Chip, _, cx| this.move_tool(chip, None, cx))),
            )))
            .child(div().px_4().child(name("Available")).child(
                zone().id("available").bg(t.base200.opacity(0.6)).children(tray).on_drop(cx.listener(|this, chip: &Chip, _, cx| {
                    if let Some(at) = chip.0 {
                        this.set(|s| drop(s.annotation_toolbar_items.remove(at)));
                    }
                    cx.notify();
                })),
            ))
    }

    /// Puts a tool where another one is, or at the end.
    fn move_tool(&mut self, chip: &Chip, to: Option<usize>, cx: &mut Context<Self>) {
        self.set(|s| {
            let items = &mut s.annotation_toolbar_items;
            if let Some(from) = chip.0.filter(|&f| f < items.len()) {
                items.remove(from);
            }
            let at = to.unwrap_or(items.len()).min(items.len());
            items.insert(at, chip.1.clone());
        });
        cx.notify();
    }
}

/// A tool that is dragged: where it is in the toolbar, if it is there.
#[derive(Clone)]
struct Chip(Option<usize>, String);

impl Render for Chip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let tool = tools().find(|t| t.id == self.1);
        div().size_8().rounded_md().bg(gpui::black().opacity(0.6)).flex().items_center().justify_center()
            .child(match tool { Some(tool) => ui::icon(tool.icon, 16., gpui::white()).into_any_element(), None => div().h_5().w(px(1.)).bg(gpui::white()).into_any_element() })
    }
}
