//! Mods: two buttons of a phone's bottom bar that are pulled as well, as the cover of Read Aloud is. The one for colors goes
//! to the next theme or back, and up and down through the light, the dark and so on; the one for the progress goes through pages.

use crate::{
    Readest,
    mods::{Holds, mods},
    motion::{self, Spring},
    player::{ASIDE, REST, bubble, gives, over_finger, skip_colors},
    theme::{self, THEMES, Theme},
    ui,
};
use gpui::{AnyElement, Context, HitboxBehavior, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, DispatchPhase, Pixels, Point, SharedString, Stateful, Div, Task, Window, canvas, div, point, prelude::*, px};
use readest_core::reader::Ask;
use std::{cell::Cell, time::Duration};

/// From one page to the next, while they go on by themselves.
const PACE: Duration = Duration::from_millis(350);

#[derive(Clone, Copy, PartialEq)]
pub enum Swiped {
    Colors,
    Pages,
}

/// Aside or up and down; to the right or up; far enough; and held there long enough for more.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Does {
    across: bool,
    on: bool,
    far: bool,
    long: bool,
}

struct Grip {
    of: Swiped,
    from: Point<Pixels>,
    by: Point<Pixels>,
    does: Option<Does>,
    _rests: Task<()>,
}

pub struct Pulls {
    grip: Option<Grip>,
    /// The press that ends now was a pull.
    pulled: bool,
    /// The one that was let go of, and where it is on its way back.
    slides: Option<(Swiped, bool)>,
    back: Spring,
    strong: Cell<Spring>,
}

impl Default for Pulls {
    fn default() -> Self {
        Self { grip: None, pulled: false, slides: None, back: Spring::at(0.), strong: Cell::new(Spring::at(0.)) }
    }
}

impl Pulls {
    pub fn is_held(&self) -> bool {
        self.grip.is_some()
    }

    /// Whether the click that comes is none.
    pub fn was_pulled(&mut self) -> bool {
        std::mem::take(&mut self.pulled)
    }
}

/// What a finger does that is this far from where it began.
fn does(of: Swiped, was: Option<Does>, (x, y): (f32, f32)) -> Option<Does> {
    // It keeps to the way it took until it is back.
    let across = was.map_or(x.abs() > y.abs(), |w| w.across);
    let far = if across { x } else { -y };
    if far.abs() <= 8. || !across && of == Swiped::Pages {
        return None;
    }
    // It has to be brought back before it does that again.
    let long = was.is_some_and(|w| w.long && w.on == (far > 0.) && far.abs() > ASIDE / 2.);
    Some(Does { across, on: far > 0., far: far.abs() > ASIDE || long, long })
}

/// The one after this, or before it; after the last comes the first.
pub fn beside<T: PartialEq>(all: &[T], now: impl Fn(&T) -> bool, on: bool) -> usize {
    let at = all.iter().position(now).unwrap_or(0);
    (at + if on { 1 } else { all.len() - 1 }) % all.len()
}

impl Readest {
    /// All theme colors, Readest's and the reader's own: what they are written down as, and called.
    pub fn theme_colors(&self) -> Vec<(String, String)> {
        let own = self.settings.replicas.themes();
        THEMES.iter().map(|t| (t.0.to_owned(), t.1.to_owned())).chain(own.into_iter().map(|o| (o.name, o.label))).collect()
    }

    fn theme_beside(&self, on: bool) -> (String, String) {
        let mut all = self.theme_colors();
        let now = self.settings.theme(true).1;
        all.swap_remove(beside(&all, |t| t.0 == now, on))
    }

    /// A button of the bar that can be pulled.
    pub fn pulls(&self, of: Swiped, button: Stateful<Div>, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        if !match of { Swiped::Colors => mods().color_swipes, Swiped::Pages => mods().page_swipes } {
            return button.into_any_element();
        }
        let h = &self.pulls;
        let (back, _, moves) = h.back.now();
        let (across, by) = match (&h.grip, h.slides) {
            (Some(g), _) if g.of == of => g.does.map_or((true, 0.), |d| (d.across, gives(f32::from(if d.across { g.by.x } else { g.by.y })))),
            (_, Some((one, across))) if one == of => (across, back),
            _ => (true, 0.),
        };
        if moves && by != 0. {
            window.request_animation_frame();
        }
        let app = cx.entity().downgrade();
        let hears = canvas(|b, window, _| window.insert_hitbox(b, HitboxBehavior::Normal), move |_, area, window, _| {
            let (down, moved, up) = (app.clone(), app.clone(), app);
            window.on_mouse_event(move |e: &MouseDownEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble && e.button == MouseButton::Left && area.is_hovered(window) {
                    let _ = down.update(cx, |this, cx| this.pull_pressed(of, e.position, cx));
                }
            });
            // Also of a press that is over before the next picture.
            window.on_mouse_event(move |e: &MouseMoveEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = moved.update(cx, |this, cx| this.pull_moved(of, (e.pressed_button == Some(MouseButton::Left)).then_some(e.position), cx));
                }
            });
            window.on_mouse_event(move |_: &MouseUpEvent, phase, _, cx| {
                if phase == DispatchPhase::Capture {
                    let _ = up.update(cx, |this, cx| this.pull_let_go(of, cx));
                }
            });
        });
        let by = if across { point(px(by), px(0.)) } else { point(px(0.), px(by)) };
        div().relative()
            .child(ui::aside(button, move |_, _, _| gpui::Motion { by, ..Default::default() }))
            .child(div().absolute().inset_0().child(hears.size_full()).child(ui::finger()))
            .children(self.pull_says(of, window))
            .into_any_element()
    }

    /// What letting go of it does, over it.
    fn pull_says(&self, of: Swiped, window: &Window) -> Option<impl IntoElement + use<>> {
        let t = self.theme;
        let d = self.pulls.grip.as_ref().filter(|g| g.of == of)?.does?;
        let mut way = self.pulls.strong.get();
        let (there, _) = way.run(d.far as u8 as f32, motion::MENU);
        self.pulls.strong.set(way);
        let there = if motion::redux().is_some() { there } else { d.far as u8 as f32 };
        let arrow = match (d.on, d.long) { (true, false) => "MdKeyboardArrowRight", (false, false) => "MdKeyboardArrowLeft", (true, true) => "MdKeyboardDoubleArrowRight", (false, true) => "MdKeyboardDoubleArrowLeft" };
        let look = skip_colors(&t, d.far);
        let pill = match (of, d.across) {
            // It looks as what comes.
            (Swiped::Colors, true) => {
                let (name, label) = self.theme_beside(d.on);
                let c = Theme::new(theme::colors(&name, &self.settings.replicas.themes()), theme::is_dark(self.settings.theme(true).0, window));
                bubble(&t, arrow, label.into(), d.on, (c.base100, c.text), false)
            }
            (Swiped::Colors, false) => {
                let (label, picture) = crate::mode_says(self.mode_beside(d.on));
                bubble(&t, picture, label.into(), false, look, true)
            }
            (Swiped::Pages, _) => bubble(&t, arrow, self.pages_say(self.goes_on(d.on), d.long), d.on, look, true),
        };
        Some(over_finger("pulls", pill, there, false))
    }

    /// In a book that is read from right to left, on is to the left.
    fn goes_on(&self, right: bool) -> bool {
        right != self.reader.as_ref().is_some_and(|r| r.rtl())
    }

    fn pages_say(&self, on: bool, long: bool) -> SharedString {
        match (long.then(|| self.held_does()), on) {
            (None, true) => "Next Page",
            (None, false) => "Previous Page",
            (Some(Holds::Five), true) => "5 Pages On",
            (Some(Holds::Five), false) => "5 Pages Back",
            (Some(Holds::Ten), true) => "10 Pages On",
            (Some(Holds::Ten), false) => "10 Pages Back",
            (Some(Holds::Chapter), true) => "Next Chapter",
            (Some(Holds::Chapter), false) => "Previous Chapter",
            (Some(Holds::Goes), true) => "Turning Pages",
            (Some(Holds::Goes), false) => "Turning Back",
        }
        .into()
    }

    /// A PDF without contents has no chapters to go to.
    fn held_does(&self) -> Holds {
        match mods().page_holds {
            Holds::Chapter if self.reader.as_ref().is_some_and(|r| r.fixed && r.contents.is_empty()) => Holds::Ten,
            holds => holds,
        }
    }

    /// Once it was held for a while where it is, it goes further; and on, if that is wanted.
    fn pull_rests(&self, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            let mut wait = REST;
            loop {
                cx.background_executor().timer(wait).await;
                let goes = this.update(cx, |this, cx| {
                    let Some(d) = this.pulls.grip.as_mut().and_then(|g| g.does.as_mut()).filter(|d| d.far && (d.long || wait == REST)) else { return false };
                    let (on, begins, holds) = (d.on, !std::mem::replace(&mut d.long, true), this.held_does());
                    // It leads back here, should it have been a mistake.
                    if begins {
                        crate::device::ask("buzz", "medium");
                        this.press_footer(Ask::Leaves);
                    }
                    let on = this.goes_on(on);
                    let many = |n: isize| Ask::Pages(if on { n } else { -n });
                    let ask = match holds {
                        Holds::Five => many(5),
                        Holds::Ten => many(10),
                        Holds::Chapter => this.chapter_beside(on),
                        Holds::Goes => many(1),
                    };
                    this.press_footer(ask);
                    if holds != Holds::Goes {
                        this.press_footer(Ask::Jumped);
                    }
                    cx.notify();
                    holds == Holds::Goes
                });
                if !goes.unwrap_or(false) {
                    break;
                }
                wait = PACE;
            }
        })
    }

    /// Of a PDF each page is a section: there it goes by the contents.
    fn chapter_beside(&self, on: bool) -> Ask {
        let step = if on { 1 } else { -1 };
        let Some((r, page)) = self.reader.as_ref().filter(|r| r.fixed).and_then(|r| Some((r, r.page.as_ref()?))) else { return Ask::Section(step) };
        let here = (page.number as usize).saturating_sub(1);
        let to = if on { r.contents.iter().position(|c| c.section > here) } else { r.contents.iter().rposition(|c| c.section < here) };
        to.map_or(Ask::Fraction(on as u8 as f64), Ask::Contents)
    }

    fn pull_pressed(&mut self, of: Swiped, at: Point<Pixels>, cx: &mut Context<Self>) {
        self.pulls.pulled = false;
        self.pulls.grip = Some(Grip { of, from: at, by: Point::default(), does: None, _rests: Task::ready(()) });
        cx.notify();
    }

    /// The finger is here now; None when it is gone unheard.
    fn pull_moved(&mut self, of: Swiped, to: Option<Point<Pixels>>, cx: &mut Context<Self>) {
        let Some(grip) = self.pulls.grip.as_mut().filter(|g| g.of == of) else { return };
        let Some(to) = to else {
            grip.does = None;
            return self.pull_let_go(of, cx);
        };
        grip.by = to - grip.from;
        let (x, y) = (f32::from(grip.by.x), f32::from(grip.by.y));
        let was = std::mem::replace(&mut grip.does, None);
        let now = does(of, was, (x, y));
        grip.does = now;
        self.pulls.pulled |= x.hypot(y) > 8.;
        if now != was && now.is_some_and(|d| d.far && !d.long) {
            crate::device::ask("buzz", "light");
            if of == Swiped::Pages {
                let rests = self.pull_rests(cx);
                self.pulls.grip.iter_mut().for_each(|g| g._rests = Task::ready(()));
                if let Some(grip) = &mut self.pulls.grip {
                    grip._rests = rests;
                }
            }
        }
        cx.notify();
    }

    fn pull_let_go(&mut self, of: Swiped, cx: &mut Context<Self>) {
        let Some(grip) = self.pulls.grip.take_if(|g| g.of == of) else { return };
        cx.notify();
        let Some(d) = grip.does else { return };
        self.pulls.slides = Some((of, d.across));
        self.pulls.back = Spring::at(if self.theme.eink { 0. } else { gives(if d.across { grip.by.x } else { grip.by.y }.into()) });
        self.pulls.back.aim(0., motion::TAB, 0.6);
        if d.long && self.held_does() == Holds::Goes {
            self.press_footer(Ask::Jumped);
        }
        if !d.far || d.long {
            return;
        }
        match (of, d.across) {
            (Swiped::Colors, true) => {
                let name = self.theme_beside(d.on).0;
                self.set(|s| s.theme_color = name);
            }
            (Swiped::Colors, false) => self.turn_theme_mode(d.on),
            (Swiped::Pages, _) => self.press_footer(Ask::Pages(if self.goes_on(d.on) { 1 } else { -1 })),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pull_keeps_to_its_way() {
        assert_eq!(does(Swiped::Colors, None, (5., -6.)), None);
        let up = does(Swiped::Colors, None, (5., -30.));
        assert_eq!(up, Some(Does { across: false, on: true, far: true, long: false }));
        // Further aside than up by now, and it is still up; and on its way back it isn't far any more.
        assert_eq!(does(Swiped::Colors, up, (60., -20.)), Some(Does { across: false, on: true, far: false, long: false }));
        assert_eq!(does(Swiped::Pages, None, (5., -30.)), None);
        // What was held goes on until it is halfway back.
        let held = Some(Does { across: true, on: false, far: true, long: true });
        assert_eq!(does(Swiped::Pages, held, (-20., 0.)), held);
        assert_eq!(does(Swiped::Pages, held, (-10., 0.)), Some(Does { across: true, on: false, far: false, long: false }));
    }

    #[test]
    fn after_the_last_comes_the_first() {
        let all = ["auto", "light", "dark"];
        assert_eq!([("dark", true), ("auto", false), ("light", true), ("gone", true)].map(|(now, on)| all[beside(&all, |a| *a == now, on)]), ["auto", "dark", "dark", "light"]);
    }
}
