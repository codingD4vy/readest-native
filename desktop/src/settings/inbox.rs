//! Settings, Integrations, Send to Readest: the reader's own address for books, who may write to it, and what came
//! (Readest's SendToReadestForm.tsx); and taking that in, as useInboxDrainer.ts does.

use crate::{Readest, Said, field::{Field, Typed}, integrations::apart, ui::{self, icon}};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, SharedString, Subscription, Window, div, prelude::*, px};
use readest_core::{inbox::{self, Inbox}, library::lock, sync::Do};
use std::{sync::atomic::{AtomicBool, Ordering::Relaxed}, time::{Duration, Instant}};

/// No more often than this, however often the window is come back to.
const RESTS: Duration = Duration::from_secs(60);
static RUNS: AtomicBool = AtomicBool::new(false);

pub struct Mailbox {
    inbox: Option<Inbox>,
    failed: bool,
    name: Entity<Field>,
    email: Entity<Field>,
    names: bool,
    adds: bool,
    busy: bool,
    _typed: [Subscription; 2],
}

impl Readest {
    pub fn open_mailbox(&mut self, cx: &mut Context<Self>) {
        let (name, email) = (cx.new(|cx| Field::new("your-name", cx)), cx.new(|cx| Field::new("name@example.com", cx)));
        let _typed = [
            cx.subscribe(&name, |this, _, typed: &Typed, cx| if let Typed::Enter = typed { this.save_address(cx) }),
            cx.subscribe(&email, |this, _, typed: &Typed, cx| if let Typed::Enter = typed { this.add_sender(cx) }),
        ];
        self.mailbox = Some(Mailbox { inbox: None, failed: false, name, email, names: false, adds: false, busy: false, _typed });
        if self.account.is_none() || !self.sync.cloud.is_premium() {
            return;
        }
        let cloud = self.sync.cloud.clone();
        let asked = apart(move || cloud.inbox());
        cx.spawn(async move |this, cx| {
            let got = asked.await;
            let _ = this.update(cx, |this, cx| {
                let failed = !matches!(got, Ok(Ok(_)));
                if let Some(m) = &mut this.mailbox {
                    (m.inbox, m.failed) = (got.ok().and_then(Result::ok), failed);
                    let name = m.inbox.as_ref().map(|i| inbox::slug(&i.address).0.to_owned()).unwrap_or_default();
                    m.name.clone().update(cx, |f, cx| f.set(name, cx));
                }
                if failed {
                    this.say("Could not load Send to Readest settings", true, cx);
                }
                cx.notify();
            });
        }).detach();
    }

    /// Asks the server for something, and does something with what it says; or says that it failed.
    fn mail<T: Send + 'static>(&mut self, failed: &'static str, ask: impl FnOnce(&readest_core::cloud::Cloud) -> readest_core::cloud::Answer<T> + Send + 'static, does: impl FnOnce(&mut Self, &mut Mailbox, T, &mut Context<Self>) + 'static, cx: &mut Context<Self>) {
        let Some(m) = self.mailbox.as_mut().filter(|m| !m.busy) else { return };
        m.busy = true;
        let cloud = self.sync.cloud.clone();
        let asked = apart(move || ask(&cloud));
        cx.spawn(async move |this, cx| {
            let got = asked.await;
            let _ = this.update(cx, |this, cx| {
                let Some(mut m) = this.mailbox.take() else { return };
                m.busy = false;
                match got {
                    Ok(Ok(got)) => does(this, &mut m, got, cx),
                    Ok(Err(readest_core::cloud::Error::Other(e))) if failed == "Could not update address" => this.say(e, true, cx),
                    _ => this.say(failed, true, cx),
                }
                this.mailbox = Some(m);
                cx.notify();
            });
        }).detach();
    }

    fn save_address(&mut self, cx: &mut Context<Self>) {
        let Some(name) = self.mailbox.as_ref().map(|m| m.name.read(cx).text().trim().to_owned()) else { return };
        if name.is_empty() {
            return self.say("Enter a name for your address", true, cx);
        }
        self.mail("Could not update address", move |c| c.new_address(&name), |this, m, address, cx| {
            m.names = false;
            m.name.clone().update(cx, |f, cx| f.set(inbox::slug(&address).0.to_owned(), cx));
            m.inbox.get_or_insert_default().address = address;
            this.say("Address updated", false, cx);
        }, cx);
    }

    fn add_sender(&mut self, cx: &mut Context<Self>) {
        let Some(email) = self.mailbox.as_ref().map(|m| m.email.read(cx).text().trim().to_lowercase()) else { return };
        let whole = email.split_once('@').is_some_and(|(a, b)| !a.is_empty() && !b.contains('@') && b.split_once('.').is_some_and(|(a, b)| !a.is_empty() && !b.is_empty())) && !email.contains(char::is_whitespace);
        if !whole {
            return self.say("Enter a valid email address", true, cx);
        }
        self.mail("Could not add sender", move |c| c.add_sender(&email), |_, m, sender, cx| {
            let all = &mut m.inbox.get_or_insert_default().senders;
            all.retain(|s| s.id != sender.id);
            all.push(sender);
            m.adds = false;
            m.email.clone().update(cx, |f, cx| f.set("", cx));
        }, cx);
    }

    fn change_sender(&mut self, id: String, may: bool, cx: &mut Context<Self>) {
        let of = id.clone();
        self.mail(if may { "Could not approve sender" } else { "Could not remove sender" }, move |c| c.change_sender(&of, may), move |_, m, (), _| {
            let all = &mut m.inbox.get_or_insert_default().senders;
            if may { all.iter_mut().filter(|s| s.id == id).for_each(|s| s.status = "approved".into()) } else { all.retain(|s| s.id != id) }
        }, cx);
    }

    pub fn mailbox_page(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let page = div().child(self.trail("Integrations", "Send to Readest", cx))
            .child(div().px_4().mb_6().text_sm().line_height(px(22.75)).text_color(t.faint(0.7)).child("Email books and articles straight into your library."));
        let calls = |title: &'static str, about: &'static str, act: &'static str, cx: &mut Context<Self>, does: fn(&mut Self, &mut Window, &mut Context<Self>)| {
            div().px_6().py_8().flex().flex_col().items_center().gap_3().text_center()
                .child(div().size(px(56.)).rounded_full().flex().items_center().justify_center().bg(t.base200).child(icon("RiSendPlaneLine", 24., t.faint(0.7))))
                .when(!title.is_empty(), |el| el.child(div().font_weight(FontWeight::SEMIBOLD).child(title)))
                .child(div().max_w(px(384.)).text_sm().line_height(px(22.75)).text_color(t.faint(0.7)).child(about))
                .child(ui::plate(act, t.text, t.base100, &t).mt_1().on_click(cx.listener(move |this, _, window, cx| does(this, window, cx))))
        };
        if self.account.is_none() {
            return page.child(calls("", "Sign in to send books and articles to your library.", "Sign in", cx, |this, window, cx| {
                this.close_dialog(window, cx);
                this.sign_in(window, cx);
            }));
        }
        if !self.sync.cloud.is_premium() {
            return page.child(ui::card([calls("Email books straight to your library", "Forward attachments and articles to your private Readest address. Available on the Plus, Pro, and Lifetime plans.", "View plans", cx, |_, _, cx| cx.open_url("https://web.readest.com/user")).into_any_element()], &t));
        }
        let Some(m) = &self.mailbox else { return page };
        let Some(inbox) = &m.inbox else { return page.when(!m.failed, |el| el.child(div().py_8().flex().justify_center().child(ui::spinner(24., t.text, &t)))) };
        let act = |id: SharedString, name: &'static str, cx: &mut Context<Self>, does: Box<dyn Fn(&mut Self, &mut Context<Self>)>| {
            ui::button(name, 16., id, &t).on_click(cx.listener(move |this, _, _, cx| {
                does(this, cx);
                cx.notify();
            }))
        };
        let line = || div().w_full().py_3().flex().items_center().gap_2();
        let types = |field: &Entity<Field>, after: &str, name: &'static str, cx: &mut Context<Self>, does: fn(&mut Self, &mut Context<Self>)| {
            line().child(ui::input(field, &t).flex_1()).when(!after.is_empty(), |el| el.child(div().flex_none().text_xs().text_color(t.faint(0.55)).child(ui::said(after.to_owned()))))
                .child(ui::plate(name, t.text, t.base100, &t).when(m.busy, |el| el.opacity(0.5)).on_click(cx.listener(move |this, _, _, cx| does(this, cx)))).into_any_element()
        };
        let address = inbox.address.clone();
        let mut own = vec![line().child(div().flex_1().min_w_0().text_sm().child(ui::said(address.clone())))
            .child(act("Change address name".into(), "MdRefresh", cx, Box::new(|this, _| if let Some(m) = &mut this.mailbox { m.names = !m.names })))
            .child(act("Copy address".into(), "MdContentCopy", cx, Box::new(move |this, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(address.clone()));
                this.say("Address copied", false, cx);
            }))).into_any_element()];
        if m.names || inbox.address.is_empty() {
            own.push(types(&m.name, inbox::slug(&inbox.address).1, "Save", cx, Self::save_address));
        }
        let quiet = |text: &'static str| line().text_sm().text_color(t.faint(0.6)).child(text).into_any_element();
        let mut senders: Vec<AnyElement> = inbox.senders.iter().map(|s| {
            let (id, of, asks) = (s.id.clone(), s.id.clone(), s.status == "pending");
            line().child(div().flex_1().min_w_0().flex().flex_col().child(div().truncate().text_sm().child(ui::said(s.email.clone()))).when(asks, |el| el.child(div().text_xs().text_color(crate::theme::hsla(crate::theme::WARNING[0])).child("Pending approval"))))
                .when(asks, |el| el.child(act("Approve".into(), "MdCheck", cx, Box::new(move |this, cx| this.change_sender(id.clone(), true, cx)))))
                .child(act("Add a sender".into(), "MdAdd", cx, Box::new(|this, _| if let Some(m) = &mut this.mailbox { m.adds = !m.adds })))
                .child(act("Remove".into(), "MdClose", cx, Box::new(move |this, cx| this.change_sender(of.clone(), false, cx)))).into_any_element()
        }).collect();
        if senders.is_empty() {
            senders.push(quiet("No approved senders yet. Add an email to let it send to your library."));
        }
        if m.adds || inbox.senders.is_empty() {
            senders.push(types(&m.email, "", "Add", cx, Self::add_sender));
        }
        let mut came: Vec<AnyElement> = inbox.items.iter().map(|i| {
            let name = i.filename.clone().or(i.url.clone()).filter(|n| !n.is_empty());
            let says: SharedString = match &*i.status { "done" => "Added to your library".into(), "pending" => "Waiting to be processed".into(), "claimed" => "Processing…".into(), _ => i.error.clone().unwrap_or_else(|| "Failed".into()).into() };
            line().child(div().flex_1().min_w_0().flex().flex_col().child(div().truncate().child(name.map_or_else(|| "Untitled".into_any_element(), |n| ui::said(n).into_any_element())))
                .child(div().truncate().text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child(says))).into_any_element()
        }).collect();
        if came.is_empty() {
            came.push(quiet("Nothing sent yet. Email a book to your address above."));
        }
        let note = |text: &'static str| div().px_4().mt_1().text_xs().line_height(px(18.)).text_color(t.faint(0.65)).child(text);
        page.child(ui::heading("Your inbound address", &t).mt_0()).child(ui::card(own, &t)).child(note("Email a book or document to this address from an approved sender below."))
            .child(ui::heading("Approved senders", &t)).child(ui::card(senders, &t))
            .child(ui::heading("Recent activity", &t)).child(ui::card(came, &t))
            .child(ui::heading("This device", &t)).child(ui::card([self.toggle("Process incoming items on this device", self.settings.send_drain_enabled, cx, |s, on| s.send_drain_enabled = on)], &t))
            .child(note("Download and import books emailed to your address."))
    }

    /// Takes in what came, if anything did.
    pub fn drain_inbox(&mut self, cx: &mut Context<Self>) {
        thread_local!(static LAST: std::cell::Cell<Option<Instant>> = const { std::cell::Cell::new(None) });
        if self.account.is_none() || !self.settings.send_drain_enabled || LAST.get().is_some_and(|l| l.elapsed() < RESTS) || RUNS.swap(true, Relaxed) {
            return;
        }
        LAST.set(Some(Instant::now()));
        if self.settings.send_device_id.is_empty() {
            self.set(|s| s.send_device_id = uuid::Uuid::new_v4().to_string());
        }
        let (cloud, device, library) = (self.sync.cloud.clone(), self.settings.send_device_id.clone(), self.library.clone());
        let done = apart(move || inbox::drain(&cloud, &device, &library));
        cx.spawn(async move |this, cx| {
            let done = done.await;
            RUNS.store(false, Relaxed);
            let _ = this.update(cx, |this, cx| {
                let new = match done { Ok(Ok(new)) if !new.is_empty() => new, _ => return };
                let titles: Vec<_> = { let l = lock(&this.library); new.iter().filter_map(|h| Some(l.book(h)?.title.clone())).collect() };
                this.shelf.changed(&this.library);
                new.into_iter().for_each(|h| this.sync.ask(Do::Upload(h)));
                this.say(if let [one] = &titles[..] { format!("Added to your library: {one}") } else { format!("{} books added to your library", titles.len()) }, Said::Done, cx);
                cx.notify();
            });
        }).detach();
    }
}
