//! A controller: its buttons and sticks are keys, as in Readest's hooks/useGamepad.ts, unless the page turner has them.
//! They are numbered as browsers number them. On Android the activity tells of them.

use crate::{Readest, dialogs::Dialog, keys::ESCAPE};
use gpui::{Context, Keystroke, Window};
use readest_core::library::KeyBinding;

/// By its number: what it is called, and the key it is.
const ALL: [(&str, &str, &str); 24] = [
    ("Button0", "Button A", "enter"), ("Button1", "Button B", ""), ("Button2", "Button X", "s"), ("Button3", "Button Y", "n"), ("Button4", "Left Bumper", "left"), ("Button5", "Right Bumper", "right"),
    ("Button6", "Left Trigger", "alt-left"), ("Button7", "Right Trigger", "alt-right"), ("Button8", "Select Button", ""), ("Button9", "Start Button", "shift-f"), ("Button10", "Left Stick Press", ""), ("Button11", "Right Stick Press", ""),
    ("Button12", "D-pad Up", "up"), ("Button13", "D-pad Down", "down"), ("Button14", "D-pad Left", "left"), ("Button15", "D-pad Right", "right"),
    ("Axis0-", "Left Stick Left", "left"), ("Axis0+", "Left Stick Right", "right"), ("Axis1-", "Left Stick Up", "up"), ("Axis1+", "Left Stick Down", "down"),
    ("Axis2-", "Right Stick Left", "left"), ("Axis2+", "Right Stick Right", "right"), ("Axis3-", "Right Stick Up", "up"), ("Axis3+", "Right Stick Down", "down"),
];

#[cfg(not(any(target_os = "android", target_os = "ios")))]
mod heard {
    use futures::channel::mpsc::{UnboundedReceiver, unbounded};
    use gilrs::{Axis, Button, EventType, Gilrs};

    /// How far a stick goes before it is a press.
    const FAR: f32 = 0.5;

    fn name(b: Button) -> Option<&'static str> {
        Some(match b {
            Button::South => "Button0", Button::East => "Button1", Button::West => "Button2", Button::North => "Button3", Button::LeftTrigger => "Button4", Button::RightTrigger => "Button5",
            Button::LeftTrigger2 => "Button6", Button::RightTrigger2 => "Button7", Button::Select => "Button8", Button::Start => "Button9", Button::LeftThumb => "Button10", Button::RightThumb => "Button11",
            Button::DPadUp => "Button12", Button::DPadDown => "Button13", Button::DPadLeft => "Button14", Button::DPadRight => "Button15",
            _ => return None,
        })
    }

    /// Each press, on a thread that sleeps in between.
    pub fn presses() -> UnboundedReceiver<String> {
        let (tell, told) = unbounded();
        std::thread::spawn(move || {
            let Ok(mut all) = Gilrs::new() else { return };
            // Which way each stick is held.
            let mut held = [0i8; 4];
            while !tell.is_closed() {
                let Some(event) = all.next_event_blocking(Some(std::time::Duration::from_secs(60))) else { continue };
                let said = match event.event {
                    EventType::ButtonPressed(b, _) => name(b).map(str::to_owned),
                    EventType::AxisChanged(axis, value, _) => {
                        // Here up is more; in browsers it is less.
                        let (i, value) = match axis { Axis::LeftStickX => (0, value), Axis::LeftStickY => (1, -value), Axis::RightStickX => (2, value), Axis::RightStickY => (3, -value), _ => continue };
                        let way = if value > FAR { 1 } else if value < -FAR { -1 } else { 0 };
                        let was = std::mem::replace(&mut held[i], way);
                        (way != was && way != 0).then(|| format!("Axis{i}{}", if way > 0 { '+' } else { '-' }))
                    }
                    EventType::Disconnected => {
                        held = [0; 4];
                        None
                    }
                    _ => None,
                };
                if said.is_some_and(|s| tell.unbounded_send(s).is_err()) {
                    return;
                }
            }
        });
        told
    }
}

impl Readest {
    /// Listens for as long as the window is there. Only the one in front heeds it.
    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    pub fn hear_pad(window: &mut Window, cx: &mut Context<Self>) {
        if cfg!(feature = "profiler") {
            return;
        }
        let mut all = heard::presses();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(id) = futures::StreamExt::next(&mut all).await {
                let heeds = this.update_in(cx, |this, window, cx| if window.is_window_active() { this.pad_pressed(&id, window, cx) });
                if heeds.is_err() {
                    return;
                }
            }
        }).detach();
    }

    pub fn pad_pressed(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(&(id, label, key)) = ALL.iter().find(|a| a.0 == id).filter(|_| self.settings.gamepad_enabled) else { return };
        let turner = KeyBinding { source: "gamepad".into(), id: id.into(), label: label.into(), ..KeyBinding::default() };
        if self.learn_turner(&turner) {
            return cx.notify();
        }
        // What lies over the book has the controller.
        let over = self.menu.is_some() || self.dialog.is_some() || self.cover.is_some();
        if !over && self.turn_by(&turner, false, window) {
            return cx.notify();
        }
        match id {
            // As a phone's Back does; what was open last goes first.
            "Button1" => {
                if self.leaves(window, cx) {
                } else if self.reader.is_some() {
                    self.close_book();
                }
            }
            "Button8" => if !over && let Some(r) = &mut self.reader {
                r.bars = !r.bars;
            },
            "Button2" | "Button3" | "Button9" if over && !matches!(self.dialog, Some(Dialog::Shortcuts)) => {}
            _ => if let Ok(key) = Keystroke::parse(key) {
                // Once this is done: the key comes back here.
                window.defer(cx, move |window, cx| _ = window.dispatch_keystroke(key, cx));
            },
        }
        cx.notify();
    }

    /// Closes what is on top, one after the other. False if there is only a book or the shelf.
    pub fn leaves(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        self.step_back(window, cx) || self.viewer_key(ESCAPE, window, cx) || self.solo_key(ESCAPE, None, cx) || self.reader_back(cx) || self.reader.is_none() && self.shelf_back()
    }
}
