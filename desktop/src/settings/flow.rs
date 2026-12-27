//! Settings, Integrations, Data Flow: where reading data comes from and where it goes (Readest's DataFlowPage.tsx). What brings
//! something is on one side, what takes it on the other, the app in the middle; one that does both is on both.

use super::Sub;
use crate::{Readest, integrations::apart, nearby, notes::ago, ui::{self, card, icon}};
use gpui::{AnyElement, Context, Div, FontWeight, PathBuilder, Role, Stateful, canvas, div, point, prelude::*, px};
use readest_core::{flow::{self, Connector, Entry, Health, State, What}, folder::Kind, homes::Home, library::now, trackers::Tracker};

/// Opening the page asks all of them, so going back and forth must not.
const AGAIN: u64 = 5 * 60 * 1000;
const ROWS: usize = 50;
const HIGH: f32 = 48.;
const GAP: f32 = 8.;
const WIDE: f32 = 72.;

/// How many are being asked, and whether the counts are about to go.
#[derive(Default)]
pub struct Flows {
    asks: usize,
    resets: bool,
}

fn picture(id: &str) -> &'static str {
    match id {
        "readest-cloud" => "RiCloudFill", "kosync" => "RiBookOpenLine", "bookorbit" => "RiPlanetLine", "grimmory" => "RiBookShelfLine", "readwise" => "RiBookReadLine", "hardcover" => "RiBook3Line",
        "pagebound" => "RiBookmark3Line", "neodb" => "RiBookMarkedLine", "anilist" => "RiBookletLine", "notion" => "RiFileList3Line", "obsidian" => "RiMarkdownLine", "audiobookshelf" => "RiHeadphoneLine",
        "opds" => "RiRssLine", "localsend" => "RiWifiLine", "send" => "RiSendPlaneLine", "gdrive" => "RiGoogleLine", "s3" => "RiDatabase2Line", "onedrive" => "RiMicrosoftLine", "dropbox" => "RiDropboxLine",
        _ => "RiCloudLine",
    }
}

/// Where one is set up. Readest's cloud is seen to in the library's menu.
fn page_of(id: &str) -> Option<Sub> {
    Some(match id {
        "kosync" => Sub::Kosync,
        "readwise" => Sub::Readwise,
        "obsidian" => Sub::Obsidian,
        "audiobookshelf" => Sub::Shelves(None),
        "opds" => Sub::Catalogs,
        "send" => Sub::Inbox,
        "localsend" => Sub::Nearby,
        _ => Home::ALL.into_iter().find(|h| h.key() == id).map(Sub::Home)
            .or(Tracker::ALL.into_iter().find(|t| t.key() == id).map(Sub::Tracker))
            .or(Kind::ALL.into_iter().find(|k| flow::id_of(*k) == id).map(Sub::Server))?,
    })
}

fn moved(pulls: bool, what: What) -> &'static str {
    match (pulls, what) {
        (true, What::Progress) => "Progress received",
        (true, What::Notes) => "Notes received",
        (true, What::Books) => "Books downloaded",
        (false, What::Progress) => "Progress sent",
        (false, What::Notes) => "Notes sent",
        (false, What::Books) => "Books uploaded",
    }
}

fn middle(i: usize) -> f32 {
    i as f32 * (HIGH + GAP) + HIGH / 2.
}

impl Readest {
    fn flow_connectors(&self) -> Vec<Connector> {
        flow::connectors(&self.settings, self.account.is_some(), self.sync.cloud.is_premium())
    }

    pub fn flow_button(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let (t, state) = (self.theme, flow::state());
        let bad = self.flow_connectors().iter().filter(|c| state.health(c.id, None) == Health::Failed).count();
        div().id("Data Flow").role(Role::Button).aria_label("Data Flow").flex().items_center().cursor_pointer().hover(move |s| s.bg(t.base200)).tooltip(ui::tip("Data Flow", &t)).h_8().px(px(6.)).gap_1().rounded_full().font_weight(FontWeight::NORMAL)
            .child(icon(if bad > 0 { "RiAlertLine" } else { "RiInformationLine" }, 16., t.text)).when(bad > 0, |el| el.child(div().text_sm().child(bad.to_string())))
            .on_click(cx.listener(|this, _, _, cx| {
                this.join(Sub::Flow(None), cx);
                cx.notify();
            }))
    }

    pub fn open_flow(&mut self, cx: &mut Context<Self>) {
        self.flows.resets = false;
        let checks = flow::state().checks;
        let old = self.flow_connectors().into_iter().map(|c| c.id).filter(|id| checks.get(*id).is_none_or(|c| now().saturating_sub(c.at) > AGAIN)).collect();
        self.check_flow(old, cx);
    }

    /// Each on a thread of its own: one that doesn't answer holds up no other.
    fn check_flow(&mut self, ids: Vec<&'static str>, cx: &mut Context<Self>) {
        for id in ids {
            self.flows.asks += 1;
            let (library, cloud, runs) = (self.library.clone(), self.sync.cloud.clone(), nearby::runs());
            let done = apart(move || flow::check(id, &library, &cloud, runs));
            cx.spawn(async move |this, cx| {
                let _ = done.await;
                let _ = this.update(cx, |this, cx| {
                    this.flows.asks -= 1;
                    cx.notify();
                });
            }).detach();
        }
        cx.notify();
    }

    pub fn flow_page(&self, one: Option<&'static str>, cx: &mut Context<Self>) -> Div {
        let (t, state, all) = (self.theme, flow::state(), self.flow_connectors());
        if let Some(c) = one.and_then(|id| all.iter().find(|c| c.id == id)) {
            return self.flow_of(c, &state, cx);
        }
        let page = div().child(self.trail("Integrations", "Data Flow", cx)).child(self.about("See where your reading data comes from and where it goes"));
        if all.is_empty() {
            return page.child(card([ui::row("No integrations are set up yet", div())], &t));
        }
        let (from, to): (Vec<&Connector>, Vec<&Connector>) = (all.iter().filter(|c| !c.pulls.is_empty()).collect(), all.iter().filter(|c| !c.pushes.is_empty()).collect());
        let count = |h: Health| all.iter().filter(|c| state.health(c.id, None) == h).count();
        let ids: Vec<&'static str> = all.iter().map(|c| c.id).collect();
        let small = |label: &'static str| ui::plate(label, gpui::transparent_black(), t.text, &t).h_8().px_3().text_sm();
        let buttons = if self.flows.resets {
            div().flex().flex_wrap().items_center().justify_end().gap_1().child(div().text_sm().child("Reset the counts and sync history on this device?"))
                .child(small("Cancel").on_click(cx.listener(|this, _, _, cx| { this.flows.resets = false; cx.notify() })))
                .child(small("Reset").text_color(t.error()).on_click(cx.listener(|this, _, _, cx| { flow::reset(); this.flows.resets = false; cx.notify() })))
        } else {
            div().flex().items_center().gap_1()
                .child(small("Reset Counts").on_click(cx.listener(|this, _, _, cx| { this.flows.resets = true; cx.notify() })))
                .child(small(if self.flows.asks > 0 { "Checking…" } else { "Check All" }).when(self.flows.asks > 0, |el| el.opacity(0.5)).on_click(cx.listener(move |this, _, _, cx| if this.flows.asks == 0 { this.check_flow(ids.clone(), cx) })))
        };
        page.child(div().flex().flex_col().gap_3()
            .child(div().p_3().rounded_xl().border_1().border_color(t.base200).bg(t.base100)
                .child(div().mb_2().flex().justify_between().text_xs().font_weight(FontWeight::MEDIUM).child("Sources").child("Destinations"))
                .child(div().flex().items_start().child(self.flow_column(&from, true, &state, cx)).child(self.flow_lines(&from, &to, &state)).child(self.flow_column(&to, false, &state, cx))))
            .child(div().px_4().flex().flex_wrap().items_center().justify_between().gap_x_3().gap_y_1()
                .child(div().flex().gap_3().text_sm().child(div().flex().child("Working").child(format!(": {}", count(Health::Ok)))).child(div().flex().child("Needs attention").child(format!(": {}", count(Health::Failed)))))
                .child(buttons)))
    }

    fn flow_column(&self, all: &[&Connector], pulls: bool, state: &State, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        div().flex_1().min_w_0().flex().flex_col().gap(px(GAP)).children(all.iter().map(|c| {
            let (id, health) = (c.id, state.health(c.id, Some(pulls)));
            let sign = match health { Health::Ok => "RiCheckLine", Health::Failed => "RiAlertLine", Health::Unknown => "RiSubtractLine" };
            div().id((id, pulls as usize)).role(Role::Button).aria_label(c.title).w_full().h(px(HIGH)).px_2().flex().items_center().gap_2().rounded_lg().border_1().cursor_pointer()
                .border_color(if health == Health::Failed { t.text } else { t.base200 }).bg(t.base100).hover(move |s| s.bg(t.base200.opacity(0.5)))
                .child(icon(picture(id), 16., t.text))
                .child(div().flex_1().min_w_0().flex().flex_col().child(div().truncate().text_sm().line_height(px(17.5)).child(c.title))
                    .child(div().flex().items_center().gap_1().text_xs().line_height(px(15.)).child(icon(sign, 12., t.text)).child(state.count(id, pulls).to_string())))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.sub = Some(Sub::Flow(Some(id)));
                    cx.notify();
                }))
        }))
    }

    /// From each to the middle: those that need attention are stronger, and broken.
    fn flow_lines(&self, from: &[&Connector], to: &[&Connector], state: &State) -> Div {
        let t = self.theme;
        let rows = from.len().max(to.len()) as f32;
        let high = rows * HIGH + (rows - 1.) * GAP;
        let failed = |c: &&Connector, pulls| state.health(c.id, Some(pulls)) == Health::Failed;
        let ends: Vec<(f32, f32, bool)> = from.iter().enumerate().map(|(i, c)| (0., middle(i), failed(c, true))).chain(to.iter().enumerate().map(|(i, c)| (WIDE, middle(i), failed(c, false)))).collect();
        let lines = canvas(|_, _, _| (), move |b, (), window, _| {
            let at = |x: f32, y: f32| point(b.origin.x + px(x), b.origin.y + px(y));
            for (x, y, failed) in ends {
                let mut path = PathBuilder::stroke(px(if failed { 2. } else { 1.5 }));
                if failed {
                    path = path.dash_array(&[px(4.), px(3.)]);
                }
                path.move_to(at(x, y));
                path.cubic_bezier_to(at(WIDE / 2., high / 2.), at(WIDE / 2., y), at(x, high / 2.));
                if let Ok(path) = path.build() {
                    window.paint_path(path, if failed { t.text } else { t.faint(0.3) });
                }
            }
        });
        div().relative().flex_none().w(px(WIDE)).h(px(high)).child(lines.absolute().size_full())
            .child(div().absolute().left(px(WIDE / 2. - 18.)).top(px(high / 2. - 18.)).size_9().flex().items_center().justify_center().rounded_full().border_1().border_color(t.base200).bg(t.base100).child(icon("RiBookOpenLine", 20., t.primary)))
    }

    fn flow_of(&self, c: &Connector, state: &State, cx: &mut Context<Self>) -> Div {
        let (t, id) = (self.theme, c.id);
        let check = state.checks.get(id);
        let label = check.map_or("Not checked yet", |c| if c.error.is_none() { "Connected" } else { "Not connected" });
        let button = ui::plate(if self.flows.asks > 0 { "Checking…" } else { "Check" }, t.base200, t.text, &t).h_8().px_3().text_sm().on_click(cx.listener(move |this, _, _, cx| if this.flows.asks == 0 { this.check_flow(vec![id], cx) }));
        let connection = match check {
            None => ui::row(label, button),
            Some(c) => ui::noted(label, c.error.clone().unwrap_or_else(|| format!("Checked {}", ago(c.at))), button, &t),
        };
        let number = |n: String| div().flex_none().text_sm().child(n);
        let synced: Vec<AnyElement> = c.pulls.iter().map(|w| (true, *w)).chain(c.pushes.iter().map(|w| (false, *w))).map(|(pulls, what)| {
            let total = state.totals.get(&flow::key(id, pulls, what)).cloned().unwrap_or_default();
            let failed = total.last_failure_at >= total.last_success_at;
            let (at, says) = if failed { (total.last_failure_at, total.last_error.clone()) } else { (total.last_success_at, "Last synced".into()) };
            let count = number(total.count.to_string());
            if at == 0 { ui::row(moved(pulls, what), count) } else { ui::noted(moved(pulls, what), format!("{} · {}", crate::words::said(&says), ago(at)), count, &t) }
        }).collect();
        let row = |e: &Entry| {
            let what = moved(e.pulls, e.what);
            let more = match (&e.error, &e.title) { (Some(why), _) => why.clone(), (_, Some(_)) => crate::words::said(what), _ => String::new() };
            let more = if more.is_empty() { ago(e.at) } else { format!("{more} · {}", ago(e.at)) };
            let count = number(if e.error.is_some() { crate::words::said("Failed") } else { e.count.to_string() });
            let title = e.title.clone().map_or_else(|| div().child(what), |title| div().child(ui::said(title)));
            div().w_full().min_h(px(56.)).py_2().flex().items_center().justify_between().gap_4()
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(title.truncate()).child(div().text_size(px(ui::em(11.9))).text_color(t.faint(0.65)).child(ui::said(more)))).child(count).into_any_element()
        };
        let mut history: Vec<AnyElement> = state.entries.iter().filter(|e| e.of == id).take(ROWS).map(row).collect();
        if history.is_empty() {
            history.push(ui::row("Nothing has synced yet", div()));
        }
        let list = |title: &'static str, rows: Vec<AnyElement>| div().child(ui::heading(title, &t)).child(card(rows, &t));
        div().child(self.trail_to("Data Flow", c.title, cx, |this| this.sub = Some(Sub::Flow(None)))).child(self.about("Whether this integration answers, and what it has synced on this device")).child(
            div().flex().flex_col().gap_6().child(list("Connection", vec![connection])).child(list("Synced", synced)).child(list("Sync History", history))
                .children(page_of(id).map(|to| card([ui::row("Open Settings", icon("MdChevronRight", 20., t.faint(0.5))).into_any_element()], &t).id("Open Settings").role(Role::Button).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                    this.join(to, cx);
                    cx.notify();
                })))),
        )
    }
}
