//! Nearby BookDrop: books for other devices in the same network, and from them (Readest's LocalSendManager.tsx,
//! DevicePickerDialog.tsx, ReceiveRequestDialog.tsx and LocalSendForm.tsx; the protocol is the core's).

use crate::{Readest, Said, dialogs::{Dialog, bytes}, field::{Field, Typed}, glass::{Glassy, Kind}, ui::{self, Raised, icon}, windows::Common, words};
use futures::{StreamExt, channel::mpsc};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, Role, SharedString, Subscription, Window, div, prelude::*, px, relative};
use readest_core::{flow, library::lock, nearby::{self, Nearby, News, Offer, Paired, Peer}, phone};
use std::{cell::RefCell, net::Ipv4Addr, path::PathBuf, time::Duration};

/// No more of the books of a request are named.
const NAMED: usize = 3;

thread_local! {
    /// The one there is for all windows, with the name it goes by and the network it is in.
    static IT: RefCell<Option<(Nearby, (String, Option<Ipv4Addr>))>> = const { RefCell::new(None) };
}

const TIPS: [&str; 4] = [
    "Incoming books are added to your library after you accept each transfer request.",
    "Only book files are accepted; other file types are declined automatically.",
    "Devices disappear from the list when their screen turns off; keep the screen on to stay visible.",
    "Books from paired devices are accepted automatically, without asking.",
];

pub fn runs() -> bool {
    with(|_| ()).is_some()
}

fn with<R>(does: impl FnOnce(&Nearby) -> R) -> Option<R> {
    IT.with_borrow(|it| it.as_ref().map(|i| does(&i.0)))
}

/// What of it is seen in a window.
#[derive(Default)]
pub struct Drops {
    asks: Option<(String, Paired, Vec<Offer>)>,
    /// Books of who asks are to be taken from now on without asking.
    always: bool,
    /// From whom something comes, and how much of it is there; and how far what is sent is, and to whom.
    comes: Option<(String, f32)>,
    goes: Option<(Peer, f32)>,
    files: Vec<PathBuf>,
    name: Option<(Entity<Field>, Subscription)>,
    /// It sounds when books came.
    cue: Option<readest_core::speech::player::Preview>,
}

fn device_name() -> Option<String> {
    let name = if cfg!(target_os = "android") {
        crate::device::ask("name", "")
    } else if cfg!(windows) {
        std::env::var("COMPUTERNAME").ok()?
    } else if cfg!(target_os = "macos") {
        String::from_utf8(std::process::Command::new("scutil").args(["--get", "ComputerName"]).output().ok()?.stdout).ok()?
    } else {
        std::fs::read_to_string("/etc/hostname").ok()?
    };
    Some(name.trim().to_owned()).filter(|n| !n.is_empty())
}

impl Readest {
    fn drop_name(&self) -> String {
        let own = self.settings.localsend_alias.trim();
        let first = self.account.as_ref().and_then(|a| a.name.as_deref()?.split_whitespace().next());
        match first {
            _ if !own.is_empty() => own.into(),
            Some(first) => words::said(&format!("{first}'s Readest")),
            None => device_name().unwrap_or_else(|| "Readest".into()),
        }
    }

    /// Begins it, ends it, or gives it another name, as the settings say; in another network it begins again.
    pub fn run_nearby(&mut self, cx: &mut Context<Self>) {
        // Not where the app is only looked at, but in a network made for that.
        if std::env::var_os("READEST_NATIVE_DRIVE").is_some() && std::env::var_os("READEST_NATIVE_NEARBY").is_none() || self.drops.comes.is_some() || self.drops.goes.is_some() {
            return;
        }
        let as_what = self.settings.localsend_enabled.then(|| (self.drop_name(), nearby::address()));
        if IT.with_borrow(|it| it.as_ref().map(|i| &i.1) == as_what.as_ref()) {
            return;
        }
        IT.take();
        if phone() {
            crate::device::want("multicast", if as_what.is_some() { "1" } else { "0" });
        }
        let Some(as_what) = as_what else { return cx.notify() };
        let (tell, mut told) = mpsc::unbounded();
        let begun = Nearby::new(&cx.global::<Common>().root, &as_what.0, move |news| _ = tell.unbounded_send(news));
        match begun {
            Ok(it) => IT.set(Some((it, as_what))),
            Err(e) => return eprintln!("Nearby BookDrop: {e}"),
        }
        cx.spawn(async move |_, cx| {
            // It ends with the one that tells.
            while let Some(news) = told.next().await {
                cx.update(|cx| {
                    // In the window that is in front, or else in any.
                    let all = crate::windows::all(cx);
                    let front = all.iter().find(|w| w.update(cx, |_, window, _| window.is_window_active()).unwrap_or(false)).or(all.first()).copied();
                    if let Some(w) = front {
                        let _ = w.update(cx, |this, window, cx| this.nearby_news(news, window, cx));
                    }
                });
            }
        }).detach();
    }

    pub fn shows_nearby(&self, seen: bool) {
        with(|it| it.show(seen));
    }

    fn nearby_news(&mut self, news: News, window: &mut Window, cx: &mut Context<Self>) {
        let share = |done: u64, all: u64| if all == 0 { 0. } else { (done as f64 / all as f64) as f32 };
        let count = |n: usize| if n == 1 { "1 book".to_owned() } else { format!("{n} books") };
        match news {
            News::Peers => {}
            News::Asks { session, from, model, by, books } => {
                let who = Paired { fingerprint: by.unwrap_or_default(), alias: from, device_model: model, paired_at: 0 };
                // The plan is looked at each time: the pairing stays when it ends, but asks again.
                if self.is_paired(&who.fingerprint) && self.sync.cloud.is_premium() {
                    let alias = who.alias.clone();
                    // It may have another name now.
                    self.set(|s| s.localsend_paired.iter_mut().filter(|p| p.fingerprint == who.fingerprint).for_each(|p| (p.alias, p.device_model) = (who.alias.clone(), who.device_model.clone())));
                    crate::device::ask("buzz", "medium");
                    self.drops.asks = Some((session, who, books));
                    self.answer_drop(true, cx);
                    return self.say(format!("Receiving from paired device {alias}"), false, cx);
                }
                crate::device::ask("buzz", "medium");
                (self.drops.asks, self.drops.always) = (Some((session, who, books)), false);
            }
            News::Withdrawn => {
                if let Some((from, _)) = self.drops.comes.take() {
                    self.say(format!("Transfer from {from} cancelled"), false, cx);
                }
                self.drops.asks = None;
            }
            News::Comes { done, all } => if let Some(c) = &mut self.drops.comes { c.1 = share(done, all) },
            News::Got { files, failed } => {
                let from = self.drops.comes.take().map(|c| c.0).unwrap_or_default();
                let n = files.len();
                flow::log("localsend", true, flow::What::Books, None, if failed > 0 { Err(format!("{failed} of {} files failed", n + failed)) } else { Ok(n) });
                match (n, failed) {
                    (0, _) => self.say(format!("Transfer from {from} cancelled"), false, cx),
                    (_, 0) => {
                        if self.settings.localsend_sounds && !self.theme.eink {
                            let sound: readest_core::sheet::Files = std::sync::Arc::new(|_| Some(include_bytes!("../assets/localsend-done.wav").to_vec()));
                            self.drops.cue = Some(readest_core::speech::player::recorded(sound, vec!["done".into()], readest_core::speech::player::device(), |_| ()));
                        }
                        self.say(format!("Received {} from {from}", count(n)), Said::Done, cx)
                    }
                    _ => self.say(format!("Received {} from {from}, {failed} failed", count(n)), Said::Warning, cx),
                }
                self.add_all(files, false, window, cx);
            }
            News::Goes { done, all } => if let Some(g) = &mut self.drops.goes { g.1 = share(done, all) },
            News::Sent(sent) => {
                let to = self.drops.goes.take().map(|g| g.0.info.alias).unwrap_or_default();
                if !matches!(&sent, Err(e) if e == "Declined" || e == "Cancelled") {
                    flow::log("localsend", false, flow::What::Books, None, sent.clone());
                }
                match sent {
                    Ok(n) => self.say(format!("Sent {} to {to}", count(n)), Said::Done, cx),
                    Err(e) if e == "Declined" => self.say(format!("{to} declined the transfer"), false, cx),
                    Err(e) if e == "Cancelled" => self.say("Transfer cancelled", false, cx),
                    Err(e) => self.say(e, true, cx),
                }
                if matches!(self.dialog, Some(Dialog::Nearby)) {
                    self.close_dialog(window, cx);
                }
            }
        }
        cx.notify();
    }

    pub fn answer_drop(&mut self, yes: bool, cx: &mut Context<Self>) {
        let Some((session, who, _)) = self.drops.asks.take() else { return };
        if yes {
            self.drops.comes = Some((who.alias.clone(), 0.));
            if std::mem::take(&mut self.drops.always) && !who.fingerprint.is_empty() && self.sync.cloud.is_premium() {
                self.set(|s| {
                    s.localsend_paired.retain(|p| p.fingerprint != who.fingerprint);
                    s.localsend_paired.push(Paired { paired_at: readest_core::library::now(), ..who });
                });
            }
        }
        with(|it| it.answer(&session, yes));
        cx.notify();
    }

    /// Looks who is there to send these to.
    pub fn drop_books(&mut self, books: Vec<String>, cx: &mut Context<Self>) {
        let files: Vec<PathBuf> = {
            let library = lock(&self.library);
            books.iter().filter_map(|h| library.book(h)).map(|b| library.book_path(b)).filter(|p| p.is_file()).collect()
        };
        let gone = books.len() - files.len();
        if files.is_empty() {
            return self.say("Book file is not available locally", Said::Warning, cx);
        }
        if gone > 0 {
            self.say(format!("{gone} books skipped (not on this device)"), Said::Warning, cx);
        }
        self.drops.files = files;
        self.dialog = Some(Dialog::Nearby);
        cx.spawn(async move |this, cx| {
            for beat in 0.. {
                let Ok(true) = this.update(cx, |this, cx| {
                    let open = matches!(this.dialog, Some(Dialog::Nearby));
                    if open && this.drops.goes.is_none() {
                        // Where nobody is heard of, each address is asked.
                        with(|it| it.look(beat % 10 == 1 && it.peers().is_empty()));
                    }
                    cx.notify();
                    open
                }) else { return };
                cx.background_executor().timer(Duration::from_millis(1500)).await;
            }
        }).detach();
        cx.notify();
    }

    pub fn render_nearby(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let circle = |name: &'static str, across: f32, size: f32| div().relative().flex_none().size(px(across)).rounded_full().flex().items_center().justify_center().bg(t.base100).lined(&t).child(icon(name, size, t.faint(0.7)));
        let sending = self.drops.goes.as_ref();
        let head = div().flex().items_center().gap_3().child(circle(if phone() { "MdSmartphone" } else { "MdComputer" }, 44., 22.))
            .child(div().flex_1().min_w_0().flex().flex_col().child(div().truncate().text_sm().font_weight(FontWeight::SEMIBOLD).child("Nearby BookDrop"))
                .children(with(|it| it.me().alias.clone()).map(|name| div().truncate().text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child(format!("As {name}")))))
            .child(div().flex_none().text_xs().text_color(t.faint(0.6)).child(if self.drops.files.len() == 1 { "1 book".to_owned() } else { format!("{} books", self.drops.files.len()) }));
        let peers = with(|it| it.peers()).unwrap_or_default();
        let list = if with(|_| ()).is_none() {
            div().flex().flex_col().items_start().gap_2().text_sm().child("Enable Nearby BookDrop in Settings to send books.")
                .child(ui::plate("Open Settings", t.text, t.base100, &t).on_click(cx.listener(|this, _, _, cx| {
                    this.open_settings(cx);
                    this.tab = crate::settings::Tab::Integrations;
                    this.dialog = Some(Dialog::Settings(this.tab));
                    this.join(crate::settings::Sub::Nearby, cx);
                    cx.notify();
                })))
        } else if peers.is_empty() && sending.is_none() {
            div().h(px(240.)).flex().flex_col().items_center().justify_center().gap_4().child(ui::spinner(24., t.faint(0.5), &t))
                .child(div().px_6().text_center().text_sm().text_color(t.faint(0.7)).child("No devices found. Make sure Nearby BookDrop or LocalSend is open on the other device."))
        } else {
            let shown = match sending { Some((to, _)) if !peers.iter().any(|p| p.info.fingerprint == to.info.fingerprint) => vec![to.clone()], _ => peers };
            div().h(px(240.)).flex().flex_wrap().content_start().gap_4().px_1().py_3().children(shown.into_iter().enumerate().map(|(i, p)| {
                let part = sending.filter(|s| s.0.info.fingerprint == p.info.fingerprint).map(|s| s.1);
                let picture = match p.info.device_type.as_deref() { Some("mobile") => "MdSmartphone", Some("desktop") => "MdComputer", _ => "MdDevices" };
                let to = p.clone();
                div().id(("peer", i)).role(Role::Button).aria_label(p.info.alias.clone()).w(px(80.)).flex().flex_col().items_center().gap_1()
                    .child(circle(if part.is_some_and(|p| p >= 1.) { "MdCheck" } else { picture }, 64., 28.).children(part.map(|p| crate::player::ring(p, 3., &t)))
                        .when(part.is_none() && self.is_paired(&p.info.fingerprint), |el| el.child(div().absolute().right(px(-2.)).bottom(px(-2.)).size_5().rounded_full().flex().items_center().justify_center().bg(t.base100).lined(&t).child(icon("MdLink", 12., t.faint(0.7))))))
                    .child(div().w_full().truncate().text_center().text_xs().child(ui::said(p.info.alias.clone())))
                    .child(div().w_full().mt(px(-4.)).truncate().text_center().text_size(px(10.)).text_color(t.faint(0.6)).child(p.tag()))
                    .map(|el| match sending {
                        Some(_) => el.when(part.is_none(), |el| el.opacity(0.4)),
                        None => el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                            let files = this.drops.files.clone();
                            this.drops.goes = Some((to.clone(), 0.));
                            with(|it| it.send(to.clone(), files));
                            cx.notify();
                        })),
                    })
            }))
        };
        let foot = match sending {
            Some((to, part)) => div().flex().items_center().justify_between().gap_2().text_sm()
                .child(div().min_w_0().truncate().child(format!("{} · {:.0}%", words::said(&format!("Sending to {}", to.info.alias)), part * 100.)))
                .child(ui::plate("Cancel", t.base100, t.text, &t).on_click(cx.listener(|_, _, _, _| _ = with(|it| it.cancel())))),
            None => div().flex().flex_col().gap_3().child(div().px_1().text_center().text_xs().text_color(t.faint(0.5)).child("Keep this screen on so nearby devices can find you."))
                .child(div().flex().justify_end().child(ui::plate("Close", t.base100, t.text, &t).on_click(cx.listener(|this, _, window, cx| {
                    this.close_dialog(window, cx);
                    cx.notify();
                })))),
        };
        let inside = ui::dialog_box(512., &t).bg(t.base300).p_4().gap_3().child(head).child(list).child(foot);
        self.shade(cx).flex().items_end().justify_center().px_4().pb(px(16. + f32::from(self.inset.bottom))).child(ui::springs(crate::motion::DIALOG, inside)).into_any_element()
    }

    /// Over everything: whether these books are wanted, and how much of them is there.
    pub fn render_drops(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let t = self.theme;
        let low = px(16. + f32::from(self.inset.bottom));
        if let Some((from, part)) = &self.drops.comes {
            let card = div().occlude().w(px(256.)).p_3().flex().flex_col().gap(px(6.)).rounded_lg().bg(t.base300).raised(&t, Styled::shadow_lg).glassy(Kind::Bar, &t).text_sm()
                .child(div().truncate().child(format!("Receiving from {from}")))
                .child(div().w_full().h(px(8.)).rounded_full().overflow_hidden().bg(t.text.opacity(0.2)).child(div().h_full().rounded_full().w(relative(part.clamp(0.02, 1.))).bg(t.text)));
            return Some(div().absolute().right_4().bottom(low).child(card).into_any_element());
        }
        let (_, who, books) = self.drops.asks.as_ref()?;
        let from = &who.alias;
        // Who shows no certificate can't be known again, and is always asked about.
        let always = (!who.fingerprint.is_empty()).then(|| {
            let (may, on) = (self.sync.cloud.is_premium(), self.drops.always);
            div().w_full().mt_2().flex().items_start().justify_between().gap_2().text_sm()
                .child(ui::checkbox(format!("Always accept from {from}"), on && may, &t).on_click(cx.listener(move |this, _, window, cx| {
                    if may { this.drops.always = !on } else if this.account.is_none() { this.sign_in(window, cx) } else { this.say("Pairing devices is a Premium feature of Readest.", true, cx) }
                    cx.notify();
                }))).when(!may, |el| el.child(div().flex_none().px_2().rounded_full().bg(t.base200).text_xs().line_height(px(20.)).child("Premium"))).into_any_element()
        });
        let n = books.len();
        let title = if n == 1 { format!("{from} wants to send you 1 book") } else { format!("{from} wants to send you {n} books") };
        let rows = books.iter().take(NAMED).map(|b| div().pl(px(36.)).flex().items_center().justify_between().gap_3().child(div().min_w_0().truncate().child(ui::said(b.file_name.clone())))
            .child(div().flex_none().text_xs().text_color(t.faint(0.6)).child(bytes(b.size))).into_any_element());
        let more = (n > NAMED).then(|| div().pl(px(36.)).text_xs().text_color(t.faint(0.6)).child(format!("and {} more", n - NAMED)).into_any_element());
        let no = ui::plate("Cancel", t.base100, t.text, &t).on_click(cx.listener(|this, _, _, cx| this.answer_drop(false, cx)));
        let yes = ui::plate("Accept", t.text, t.base100, &t).on_click(cx.listener(|this, _, _, cx| this.answer_drop(true, cx)));
        let alert = ui::alert(title, None, rows.chain(more).chain(always), [no, yes], &t).occlude().raised(&t, Styled::shadow_2xl);
        Some(div().absolute().left_0().right_0().bottom(low).px_4().flex().justify_center().child(ui::moves("a book drops in", ui::How::Rises(1.), crate::motion::DIALOG, alert)).into_any_element())
    }

    /// The page in the settings, with a field for the name.
    pub fn open_nearby_settings(&mut self, cx: &mut Context<Self>) {
        let hint: SharedString = Self::drop_name(self).into();
        let own = self.settings.localsend_alias.clone();
        let field = cx.new(|cx| {
            let mut field = Field::new(hint, cx);
            field.set(own, cx);
            field
        });
        let typed = cx.subscribe(&field, |this, field, typed: &Typed, cx| if let Typed::Changed | Typed::Enter = typed {
            let name = field.read(cx).text().trim().to_owned();
            this.set(|s| s.localsend_alias = name.clone());
            if let Typed::Enter = typed {
                this.run_nearby(cx);
            }
        });
        self.drops.name = Some((field, typed));
    }

    fn is_paired(&self, fingerprint: &str) -> bool {
        !fingerprint.is_empty() && self.settings.localsend_paired.iter().any(|p| p.fingerprint == fingerprint)
    }

    /// Those that needn't ask.
    fn paired_devices(&self, cx: &mut Context<Self>) -> Option<Div> {
        let (t, all) = (self.theme, &self.settings.localsend_paired);
        let rows: Vec<AnyElement> = all.iter().map(|p| {
            let (since, own) = (words::said(&format!("Paired {}", crate::dialogs::when(p.paired_at).split(',').next().unwrap_or_default())), p.fingerprint.clone());
            let note = [p.device_model.clone(), Some(since)].into_iter().flatten().collect::<Vec<_>>().join(" · ");
            div().w_full().min_h(px(56.)).flex().items_center().justify_between().gap_4()
                .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(div().truncate().child(ui::said(p.alias.clone()))).child(div().truncate().text_xs().text_color(t.faint(0.65)).child(ui::said(note))))
                .child(ui::plate("Unpair", gpui::transparent_black(), t.text, &t).h_6().px_2().text_xs().on_click(cx.listener(move |this, _, _, cx| {
                    this.set(|s| s.localsend_paired.retain(|p| p.fingerprint != own));
                    cx.notify();
                }))).into_any_element()
        }).collect();
        (!all.is_empty()).then(|| div().child(ui::heading("Paired Devices", &t)).child(ui::card(rows, &t)))
    }

    pub fn nearby_status(&self) -> String {
        with(|it| it.me().alias.clone()).map_or_else(|| "Off".into(), |name| words::said(&format!("Visible as {name}")))
    }

    pub fn nearby_page(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let on = self.settings.localsend_enabled;
        let switch = ui::noted("Enable Nearby BookDrop", "Receive books while Readest is open", ui::switch("Enable Nearby BookDrop", on, &t).on_click(cx.listener(move |this, _, _, cx| {
            this.set(|s| s.localsend_enabled = !on);
            this.run_nearby(cx);
            cx.notify();
        })), &t);
        let name = self.drops.name.as_ref().map(|(f, _)| ui::row("Device Name", ui::input(f, &t).w(px(200.))));
        let seen = with(|it| it.me().alias.clone()).map(|name| {
            let tag = nearby::address().map(|a| format!(" · #{}", a.octets()[3])).unwrap_or_default();
            div().mt_6().child(ui::card([ui::row("Visible as", div().text_sm().text_color(t.faint(0.7)).child(ui::said(name + &tag)))], &t))
        });
        div().child(self.trail("Integrations", "Nearby BookDrop", cx))
            .child(div().px_4().mb_6().text_sm().line_height(px(22.75)).text_color(t.faint(0.7)).child("Drop books to nearby Readest devices, and to LocalSend apps, over your local network."))
            .child(ui::card([switch].into_iter().chain(name).chain([self.toggle_noted(true, "Transfer Sound", "Play a sound when a transfer finishes", self.settings.localsend_sounds, cx, |s, on| s.localsend_sounds = on)]), &t)).children(self.paired_devices(cx)).children(seen)
            .child(self.tips(&TIPS[..if self.settings.localsend_paired.is_empty() { 3 } else { 4 }]).mt_6())
    }
}
