//! Signing in to Readest: with a code approved in the browser, or an email and password.

use crate::{
    Readest,
    dialogs::Dialog,
    field::{Field, Typed},
    theme,
    ui,
};
use gpui::{AnyElement, Context, Entity, Focusable, FontWeight, Window, div, prelude::*, px};
use readest_core::{
    cloud::{Code, Device, Devices},
    sync::Do,
};

pub struct SignIn {
    email: Entity<Field>,
    password: Entity<Field>,
    /// Waiting for an answer.
    busy: bool,
    error: Option<String>,
    code: Option<Code>,
    devices: Option<Devices>,
}

fn name(device: &Device) -> String {
    match (&device.client, &device.os) {
        (Some(client), Some(os)) => format!("{client} on {os}"),
        (Some(client), None) => client.clone(),
        _ => "Unknown device".into(),
    }
}

impl Readest {
    pub fn sign_in(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let email = cx.new(|cx| Field::new("Email", cx));
        let password = cx.new(|cx| Field::new("Password", cx).secret());
        for field in [&email, &password] {
            cx.subscribe_in(field, window, |this, field, typed: &Typed, window, cx| {
                let Some(Dialog::SignIn(form)) = &this.dialog else { return };
                match typed {
                    Typed::Changed => {}
                    Typed::Enter if *field == form.email => form.password.focus_handle(cx).focus(window, cx),
                    Typed::Enter => this.send_password(cx),
                    Typed::Escape => this.close_dialog(window, cx),
                    Typed::Next(_) => {
                        let other = if *field == form.email { &form.password } else { &form.email };
                        other.focus_handle(cx).focus(window, cx);
                    }
                }
                cx.notify();
            })
            .detach();
        }
        self.menu = None;
        self.dialog = Some(Dialog::SignIn(SignIn { email, password, busy: false, error: None, code: None, devices: None }));
        cx.notify();
    }

    fn form(&mut self) -> Option<&mut SignIn> {
        if let Some(Dialog::SignIn(form)) = &mut self.dialog { Some(form) } else { None }
    }

    fn send_password(&mut self, cx: &mut Context<Self>) {
        let Some(form) = self.form() else { return };
        let (email, password) = (form.email.read(cx).text().trim().to_owned(), form.password.read(cx).text().to_owned());
        if email.is_empty() || password.is_empty() || form.busy {
            return;
        }
        (form.busy, form.error) = (true, None);
        self.sync.ask(Do::SignIn { email, password });
    }

    pub fn told_code(&mut self, code: Code, cx: &mut Context<Self>) {
        if let Some(form) = self.form() {
            open_page(&code, cx);
            (form.code, form.busy) = (Some(code), false);
        }
    }

    pub fn told_devices(&mut self, devices: Devices, cx: &mut Context<Self>) {
        if let Some(form) = self.form() {
            form.password.update(cx, |f, cx| f.set("", cx));
            (form.devices, form.busy, form.code) = (Some(devices), false, None);
        }
    }

    pub fn told_sign_in_failed(&mut self, error: String) {
        if let Some(form) = self.form() {
            (form.error, form.busy, form.code) = (Some(error), false, None);
        }
    }

    pub fn render_sign_in(&self, form: &SignIn, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let heading = |title: &'static str, about: String| {
            div()
                .flex()
                .flex_col()
                .items_center()
                .text_center()
                .child(div().text_size(px(20.)).line_height(px(28.)).font_weight(FontWeight::SEMIBOLD).child(title))
                .child(div().mt(px(6.)).text_color(t.faint(0.7)).child(about))
        };
        let error = form.error.clone().map(|e| div().text_center().text_color(theme::hsla(0xef4444)).child(e));
        let quiet = |label: &'static str| ui::plate(label, t.base200, t.text, &t);
        let inside = if let Some(devices) = &form.devices {
            let limit = devices.limit.unwrap_or(0);
            let about = format!("The Free plan syncs on up to {limit} devices. Sign out of one of them to sign in on this device.");
            div()
                .child(heading("Device limit reached", about))
                .child(div().rounded_lg().border_1().border_color(t.base300).children(devices.devices.iter().filter(|d| !d.current).enumerate().map(|(i, d)| {
                    let id = d.id.clone();
                    div()
                        .px_4()
                        .py_3()
                        .flex()
                        .items_center()
                        .when(i > 0, |el| el.border_t_1().border_color(t.base300))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().font_weight(FontWeight::MEDIUM).child(name(d)))
                                .child(div().text_xs().text_color(t.faint(0.6)).child(format!("Last active {}", d.last_active_at.get(..10).unwrap_or_default()))),
                        )
                        .child(quiet("Sign Out").id(gpui::SharedString::from(d.id.clone())).h_8().px_3().when(form.busy, |el| el.opacity(0.5)).on_click(cx.listener(
                            move |this, _, _, cx| {
                                if let Some(form) = this.form().filter(|f| !f.busy) {
                                    form.busy = true;
                                    this.sync.ask(Do::SignOutDevice(id.clone()));
                                }
                                cx.notify();
                            },
                        )))
                })))
                .children(error)
        } else if let Some(code) = &form.code {
            let again = code.clone();
            div()
                .child(heading("Approve this sign-in", "Your browser shows Readest's page “Link a Reader”. Check that the code there is this one, and press Link Reader.".into()))
                .child(div().py_3().text_center().rounded_lg().bg(t.base200).text_size(px(28.)).line_height(px(36.)).font_weight(FontWeight::BOLD).child(code.user_code.clone()))
                .child(div().text_center().text_xs().text_color(t.faint(0.7)).child(format!("Or open {} on any device signed in to Readest, and enter the code.", code.verification_uri)))
                .child(quiet("Open the Page Again").on_click(cx.listener(move |_, _, _, cx| open_page(&again, cx))))
        } else {
            let line = || div().flex_1().h(px(1.)).bg(t.base300);
            div()
                .child(heading("Sign in to Readest", "Sync your library, reading progress, and highlights across your devices.".into()))
                .child(ui::plate("Sign in with Your Browser", t.text, t.base100, &t).h_11().when(form.busy, |el| el.opacity(0.5)).on_click(cx.listener(|this, _, _, cx| {
                    if let Some(form) = this.form().filter(|f| !f.busy) {
                        (form.busy, form.error) = (true, None);
                        this.sync.ask(Do::SignInByCode);
                    }
                    cx.notify();
                })))
                .child(div().text_center().text_xs().text_color(t.faint(0.7)).child("For Google, Apple, GitHub and Discord accounts too."))
                .child(div().flex().items_center().gap_3().child(line()).child(div().text_xs().text_color(t.faint(0.5)).child("or continue with email")).child(line()))
                .child(ui::input(&form.email, &t))
                .child(ui::input(&form.password, &t))
                .children(error)
                .child(if form.busy { ui::busy_plate("Sign In", true, t.primary, t.on_primary(), &t).opacity(0.5) } else { ui::plate("Sign In", t.primary, t.on_primary(), &t) }.on_click(cx.listener(|this, _, _, cx| {
                    this.send_password(cx);
                    cx.notify();
                })))
        };
        self.panel("", 448., inside.px_8().pb_8().flex().flex_col().gap_4(), cx)
    }
}

/// The page that approves a code, if it is a web page.
fn open_page(code: &Code, cx: &mut Context<Readest>) {
    let page = &code.verification_uri_complete;
    if page.starts_with("https://") || page.starts_with("http://") {
        cx.open_url(page);
    }
}
