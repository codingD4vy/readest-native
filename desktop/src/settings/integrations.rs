//! Settings: Integrations, the services outside of Readest that a reader connects.

use super::{Sub, options};
use crate::{
    glass::Glassy, Readest,
    field::{Field, Typed},
    integrations::apart,
    ui::{self, Fades, card, icon},
};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, Role, SharedString, Subscription, div, prelude::*, px};
use readest_core::{
    abs,
    folder::Kind,
    homes::{self, Home},
    kosync::{self, Kosync},
    readwise::{self, Readwise},
    trackers::{Account, Tracker, notion},
    web,
};

/// What is typed to connect a service, and how that goes.
pub struct Joining {
    fields: Vec<Entity<Field>>,
    pub self_signed: bool,
    pub busy: bool,
    pub error: Option<SharedString>,
    /// What is typed when it is connected is kept as it is typed.
    _typed: Vec<Subscription>,
}

impl Joining {
    pub fn fields(&self) -> &[Entity<Field>] {
        &self.fields
    }

    /// Tells its pages apart: each begins at its top.
    pub fn long(&self) -> usize {
        self.fields.len()
    }
}

pub fn typed(form: &Joining, i: usize, cx: &gpui::App) -> String {
    form.fields.get(i).map(|f| f.read(cx).text().trim().to_owned()).unwrap_or_default()
}

impl Readest {
    pub fn service(&self, picture: &'static str, title: &'static str, status: String, to: Sub, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        div().id(title).group(title).role(Role::Button).aria_label(title).w_full().px_4().py_3().flex().items_center().gap_3().cursor_pointer()
            .child(div().size_9().flex_none().rounded_full().flex().items_center().justify_center().bg(t.base200).group_hover(title, move |s| s.bg(t.base300.opacity(0.7))).child(icon(picture, 20., t.faint(0.7))))
            .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child(title).child(div().truncate().text_size(px(ui::em(11.9))).line_height(px(ui::em(17.85))).text_color(t.faint(0.65)).child(status)))
            .child(icon("MdChevronRight", 20., t.faint(0.5)))
            .on_click(cx.listener(move |this, _, window, cx| {
                if matches!(to, Sub::Server(_)) && !this.may_have_server(window, cx) {
                    return cx.notify();
                }
                this.join(to, cx);
                cx.notify();
            }))
            .into_any_element()
    }

    pub fn integrations_tab(&self, cx: &mut Context<Self>) -> Div {
        let (t, s) = (self.theme, &self.settings);
        let status = |on: bool, name: &str| match (on, name) {
            (false, _) => "Not connected".to_owned(),
            (true, "") => "Connected".to_owned(),
            (true, name) => format!("Connected as {name}"),
        };
        div()
            .child(
                div().mb_6().px_4().child(div().h_8().mb(px(6.)).flex().items_center().justify_between().child(div().font_weight(FontWeight::SEMIBOLD).child(ui::tight("Integrations", 18.))).child(self.flow_button(cx)))
                    .child(div().text_sm().line_height(px(22.75)).text_color(t.faint(0.7)).child("Connect Readest to external services for sync, highlights, and catalogs.")),
            )
            .child(ui::heading("Local Network", &t))
            .child(ui::full_card([self.service("RiWifiLine", "Nearby BookDrop", self.nearby_status(), Sub::Nearby, cx)], &t))
            .child(ui::heading("Cloud Sync", &t))
            .child(ui::full_card(self.server_rows(cx), &t))
            .child(ui::heading("Reading Sync", &t))
            .child(ui::full_card([
                self.service("RiBookOpenLine", "KOReader", status(s.kosync.enabled, &s.kosync.username), Sub::Kosync, cx),
                self.service("RiBookReadLine", "Readwise", status(s.readwise.enabled, ""), Sub::Readwise, cx),
                self.service("RiPlanetLine", "BookOrbit", status(Home::Orbit.is_on(s), &s.bookorbit.username), Sub::Home(Home::Orbit), cx),
                self.service("RiBookShelfLine", "Grimmory", status(Home::Grimmory.is_on(s), &s.grimmory.username), Sub::Home(Home::Grimmory), cx),
                self.service("RiBook3Line", "Hardcover", status(Tracker::Hardcover.is_on(s), ""), Sub::Tracker(Tracker::Hardcover), cx),
                self.service("RiBookmark3Line", "Pagebound", status(Tracker::Pagebound.is_on(s), &s.pagebound.username), Sub::Tracker(Tracker::Pagebound), cx),
                self.service("RiBookMarkedLine", "NeoDB", status(Tracker::NeoDb.is_on(s), &s.neodb.username), Sub::Tracker(Tracker::NeoDb), cx),
                self.service("RiBookletLine", "AniList", status(Tracker::AniList.is_on(s), &s.anilist.username), Sub::Tracker(Tracker::AniList), cx),
                self.service("RiFileList3Line", "Notion", status(Tracker::Notion.is_on(s), ""), Sub::Tracker(Tracker::Notion), cx),
                self.service("RiMarkdownLine", "Obsidian", if s.obsidian.enabled && !s.obsidian.folder.is_empty() { "On" } else { "Off" }.to_owned(), Sub::Obsidian, cx),
            ], &t))
            .child(ui::heading("Content Sources", &t))
            .child(ui::full_card([
                self.service("RiRssLine", "OPDS Catalogs", match s.opds_catalogs.len() { 0 => "No catalogs".into(), 1 => "1 catalog".into(), n => format!("{n} catalogs") }, Sub::Catalogs, cx),
                self.service("RiHeadphoneLine", "Audiobookshelf", match s.abs_servers.len() { 0 => "No servers".into(), 1 => "1 server".into(), n => format!("{n} servers") }, Sub::Shelves(None), cx),
                self.service("RiSendPlaneLine", "Send to Readest", "Email books to your library".into(), Sub::Inbox, cx),
            ], &t))
            .child(ui::heading("AI", &t))
            .child(card([self.ais_row(super::AisFrom::Integrations, cx)], &t))
            .when(!cfg!(target_os = "android"), |el| {
                let on = s.discord_rich_presence_enabled;
                let row = div().w_full().px_4().py_3().flex().items_center().gap_3()
                    .child(div().size_9().flex_none().rounded_full().flex().items_center().justify_center().bg(t.base200).child(icon("RiDiscordLine", 20., t.faint(0.7))))
                    .child(div().flex_1().min_w_0().flex().flex_col().gap(px(2.)).child("Show on Discord").child(div().text_size(px(ui::em(11.9))).line_height(px(ui::em(17.85))).text_color(t.faint(0.65)).child("Display what I'm reading on Discord")))
                    .child(ui::switch("Show on Discord", on, &t).on_click(cx.listener(move |this, _, _, cx| {
                        this.set(|s| s.discord_rich_presence_enabled = !on);
                        this.show_reading();
                        cx.notify();
                    })));
                el.child(ui::heading("Discord", &t)).child(ui::full_card([row.into_any_element()], &t))
            })
    }

    /// Opens the page of a service, with what is typed there.
    pub fn join(&mut self, to: Sub, cx: &mut Context<Self>) {
        if to == Sub::Inbox {
            self.sub = Some(to);
            return self.open_mailbox(cx);
        }
        if matches!(to, Sub::Flow(_)) {
            self.sub = Some(to);
            return self.open_flow(cx);
        }
        if to == Sub::Nearby {
            self.sub = Some(to);
            return self.open_nearby_settings(cx);
        }
        let mut field = |hint: &'static str, text: String, secret: bool, lines: bool| {
            cx.new(|cx| {
                let mut field = Field::new(hint, cx);
                field.set(text, cx);
                field = if secret { field.secret() } else { field };
                if lines { field.lines() } else { field }
            })
        };
        let k = &self.settings.kosync;
        let headers = "CF-Access-Client-Id: your-client-id\nCF-Access-Client-Secret: your-client-secret";
        let fields = match to {
            Sub::Kosync if !k.userkey.is_empty() => vec![field("Readest", if k.device_name.is_empty() { kosync::default_name() } else { k.device_name.clone() }, false, false), field(headers, web::typed(&k.custom_headers), false, true)],
            Sub::Home(home) if home.is_known(home.of(&self.settings)) => {
                let a = home.of(&self.settings);
                vec![field("Readest", if a.device_name.is_empty() { kosync::default_name() } else { a.device_name.clone() }, false, false), field(headers, web::typed(&a.custom_headers), false, true)]
            }
            Sub::Home(home) => {
                let a = home.of(&self.settings);
                vec![field("https://books.example.com", a.server_url.clone(), false, false), field("Your Username", a.username.clone(), false, false), field("Your Password", String::new(), true, false), field(headers, web::typed(&a.custom_headers), false, true)]
                    .into_iter().chain((home == Home::Orbit).then(|| field("bok_…", String::new(), true, false))).collect()
            }
            Sub::Kosync => vec![
                field("https://koreader.sync.server", k.server_url.clone(), false, false),
                field("Your Username", k.username.clone(), false, false),
                field("Your Password", String::new(), true, false),
                field(headers, web::typed(&k.custom_headers), false, true),
            ],
            Sub::Shelves(Some(i)) => self.settings.abs_servers.get(i).map(|s| field("", s.name.clone(), false, false)).into_iter().collect(),
            Sub::Shelves(None) => vec![field("http://audiobookshelf.local:13378", String::new(), false, false), field("Your Username", String::new(), false, false), field("Your Password", String::new(), true, false)],
            Sub::Readwise => vec![field("Paste your Readwise access token", String::new(), true, false), field(readwise::SERVER, self.settings.readwise.base_url.clone().unwrap_or_default(), false, false)],
            Sub::Server(kind) if kind.ways(&self.settings).enabled => Vec::new(),
            Sub::Tracker(Tracker::Notion) if !self.settings.notion.access_token.is_empty() => {
                let own = self.settings.notion.rest.get("customTemplate").and_then(|t| t.as_str()).filter(|t| !t.is_empty()).unwrap_or(notion::TEMPLATE);
                vec![field("", own.to_owned(), false, true)]
            }
            Sub::Tracker(tracker) if !tracker.of(&self.settings).access_token.is_empty() => Vec::new(),
            Sub::Tracker(Tracker::Hardcover) => vec![field("Paste your Hardcover access token", String::new(), true, false)],
            Sub::Tracker(Tracker::NeoDb) => vec![field("neodb.social", self.settings.neodb.server.trim_start_matches("https://").to_owned(), false, false), field("Paste your NeoDB access token", String::new(), true, false)],
            Sub::Tracker(Tracker::Pagebound) => vec![field("Your email address", String::new(), false, false), field("Your Password", String::new(), true, false)],
            Sub::Tracker(Tracker::AniList) => vec![field("The ID of your AniList client", String::new(), false, false), field("Paste your AniList access token", String::new(), true, false)],
            Sub::Tracker(Tracker::Notion) => vec![field("Paste your Notion integration token (secret_...)", String::new(), true, false), field("Paste the Notion database ID to sync into", String::new(), false, false)],
            Sub::Server(Kind::WebDav) => {
                let w = &self.settings.webdav;
                let root = if w.root_path.is_empty() { "/".to_owned() } else { w.root_path.clone() };
                vec![field("https://dav.example.com", w.server_url.clone(), false, false), field("Your Username", w.username.clone(), false, false), field("Your Password", w.password.clone(), true, false), field("/", root, false, false)]
            }
            Sub::Server(Kind::GoogleDrive) => {
                let d = &self.settings.google_drive;
                vec![field("The client ID of your app", d.client_id.clone(), false, false), field("The client secret of your app", d.client_secret.clone(), true, false)]
            }
            Sub::Server(kind) if kind.is_drive() => vec![field(if kind == Kind::Dropbox { "The app key of your app" } else { "The client ID of your app" }, kind.drive(&self.settings).client_id.clone(), false, false), field("Paste the code", String::new(), false, false)],
            Sub::Server(_) => {
                let s = &self.settings.s3;
                let region = if s.region.is_empty() { "auto".to_owned() } else { s.region.clone() };
                vec![field("https://<account-id>.r2.cloudflarestorage.com", s.endpoint.clone(), false, false), field("readest", s.bucket.clone(), false, false), field("auto", region, false, false), field("Your Access Key ID", s.access_key_id.clone(), false, false), field("Your Secret Access Key", s.secret_access_key.clone(), true, false)]
            }
            _ => Vec::new(),
        };
        let connected = to == Sub::Kosync && !k.userkey.is_empty() || matches!(to, Sub::Home(home) if home.is_known(home.of(&self.settings))) || matches!(to, Sub::Shelves(Some(_))) || to == Sub::Tracker(Tracker::Notion) && !self.settings.notion.access_token.is_empty();
        let self_signed = match to { Sub::Home(home) => home.of(&self.settings).allow_self_signed_cert, Sub::Shelves(_) => true, _ => k.allow_self_signed_cert };
        if let Sub::Shelves(Some(i)) = to {
            self.ask_libraries(i, cx);
        }
        if to == Sub::Home(Home::Orbit) {
            self.ask_orbit(cx);
        }
        if !fields.is_empty() {
            Field::ring(&fields, cx);
        }
        let _typed = fields.iter().map(|f| cx.subscribe(f, move |this, _, typed: &Typed, cx| match typed {
            _ if connected => this.keep_typed(cx),
            Typed::Enter => this.connect(cx),
            _ => cx.notify(),
        })).collect();
        // A sign-in that was begun is given up.
        self.servers.signs = None;
        self.joining = Some(Joining { fields, self_signed, busy: false, error: None, _typed });
        self.sub = Some(to);
    }

    fn keep_typed(&mut self, cx: &mut Context<Self>) {
        let Some(form) = &mut self.joining else { return };
        if self.sub == Some(Sub::Tracker(Tracker::Notion)) {
            let own = form.fields[0].read(cx).text().to_owned();
            // One that can't be filled in isn't kept.
            if readest_core::passing::wrong_in(&own).is_none() {
                self.set(|s| drop(s.notion.rest.insert("customTemplate".into(), own.into())));
            }
            return cx.notify();
        }
        if let Some(Sub::Shelves(Some(i))) = self.sub {
            let name = typed(form, 0, cx);
            return self.set(|s| if let Some(s) = s.abs_servers.get_mut(i).filter(|_| !name.is_empty()) { s.name = name });
        }
        let (name, headers) = (typed(form, 0, cx), web::headers(form.fields[1].read(cx).text()));
        form.error = headers.as_ref().err().map(|e| e.clone().into());
        let home = if let Some(Sub::Home(home)) = self.sub { Some(home) } else { None };
        self.set(|s| {
            let (own_name, own_headers) = match home {
                Some(home) => {
                    let a = home.of_mut(s);
                    (&mut a.device_name, &mut a.custom_headers)
                }
                None => (&mut s.kosync.device_name, &mut s.kosync.custom_headers),
            };
            *own_name = name;
            if let Ok(headers) = headers {
                *own_headers = headers;
            }
        });
        cx.notify();
    }

    fn connect(&mut self, cx: &mut Context<Self>) {
        if let Some(Sub::Server(kind)) = self.sub.filter(|_| self.joining.as_ref().is_some_and(|f| !f.busy)) && self.signs_in(kind, cx) {
            return;
        }
        let Some(form) = self.joining.as_mut().filter(|f| !f.busy) else { return };
        let (a, b, c) = (typed(form, 0, cx), typed(form, 1, cx), form.fields.get(2).map(|f| f.read(cx).text().to_owned()).unwrap_or_default());
        type Done = Box<dyn FnOnce(&mut readest_core::library::Settings) + Send>;
        let work: Box<dyn FnOnce() -> Result<Done, String> + Send> = match self.sub {
            Some(Sub::Kosync) if !a.is_empty() && !b.is_empty() && !c.is_empty() => {
                let headers = match web::headers(form.fields[3].read(cx).text()) {
                    Ok(headers) => headers,
                    Err(e) => {
                        form.error = Some(e.into());
                        return cx.notify();
                    }
                };
                let k = Kosync { server_url: a, username: b, custom_headers: headers, allow_self_signed_cert: form.self_signed, ..self.settings.kosync.clone() };
                Box::new(move || {
                    let k = k.connect(&c).map_err(|e| format!("Failed to connect: {e}"))?;
                    Ok(Box::new(move |s| s.kosync = k))
                })
            }
            Some(Sub::Shelves(None)) if !a.is_empty() && !b.is_empty() && !c.is_empty() => {
                let url = a.trim_end_matches('/').to_owned();
                if !url.starts_with("http://") && !url.starts_with("https://") {
                    form.error = Some("Server URL must start with http:// or https://".into());
                    return cx.notify();
                }
                let id = abs::id_of(&url);
                let rest = [("contentId".to_owned(), id.clone().into()), ("addedAt".to_owned(), readest_core::library::now().into())].into_iter().collect();
                let server = abs::Server { id, name: url.split_once("://").map_or(url.clone(), |u| u.1.to_owned()), url, username: Some(b), password: Some(c), allow_self_signed_cert: form.self_signed, rest, ..Default::default() };
                Box::new(move || {
                    let client = abs::Client::new(server, None);
                    let all = client.sign_in().and_then(|()| client.libraries()).map_err(|e| {
                        eprintln!("{e}");
                        "Failed to connect to the Audiobookshelf server. Check the URL and credentials.".to_owned()
                    })?;
                    let server = abs::Server { library_ids: Some(all.into_iter().map(|l| l.0).collect()), ..client.server.into_inner().unwrap_or_else(|e| e.into_inner()) };
                    Ok(Box::new(move |s| match s.abs_servers.iter_mut().find(|o| o.id == server.id) {
                        Some(own) => *own = server,
                        None => s.abs_servers.push(server),
                    }))
                })
            }
            Some(Sub::Readwise) if !a.is_empty() => {
                let r = Readwise { access_token: a, base_url: Some(b).filter(|b| !b.is_empty()), enabled: true, ..self.settings.readwise.clone() };
                Box::new(move || match r.check() {
                    Ok(true) => Ok(Box::new(move |s| s.readwise = r)),
                    Ok(false) => Err("Invalid Readwise access token".into()),
                    Err(_) => Err("Unable to connect to Readwise. Please check your network connection.".into()),
                })
            }
            Some(Sub::Home(home)) if !a.is_empty() && !b.is_empty() && !c.is_empty() => {
                let headers = match web::headers(form.fields[3].read(cx).text()) {
                    Ok(headers) => headers,
                    Err(e) => {
                        form.error = Some(e.into());
                        return cx.notify();
                    }
                };
                let account = homes::Account { server_url: a, username: b, password: c, custom_headers: headers, allow_self_signed_cert: form.self_signed, ..home.of(&self.settings).clone() };
                let account = match form.fields.get(4) {
                    Some(key) => homes::Account { rest: account.rest.clone().into_iter().chain([("apiKey".to_owned(), key.read(cx).text().trim().into())]).collect(), ..account },
                    None => account,
                };
                Box::new(move || {
                    let account = home.connect(account).map_err(|e| format!("Failed to connect: {e}"))?;
                    Ok(Box::new(move |s| *home.of_mut(s) = account))
                })
            }
            Some(Sub::Tracker(tracker)) => {
                let old = tracker.of(&self.settings).clone();
                let account = match tracker {
                    Tracker::Hardcover => Account { access_token: a, ..old },
                    Tracker::NeoDb => Account { server: a, access_token: b, ..old },
                    Tracker::Pagebound => Account { username: a, access_token: b, ..old },
                    Tracker::AniList => Account { access_token: b, ..old },
                    Tracker::Notion => Account { access_token: a, database_id: b, ..old },
                };
                if account.access_token.is_empty() {
                    return;
                }
                Box::new(move || {
                    let account = tracker.connect(account)?;
                    Ok(Box::new(move |s| *tracker.of_mut(s) = account))
                })
            }
            Some(Sub::Server(kind)) => {
                let Some(s) = self.joining.as_ref().and_then(|form| self.typed_server(kind, form, cx)) else { return };
                let asks = self.sync.asks();
                Box::new(move || {
                    let new = super::servers::connect(kind, s)?;
                    Ok(Box::new(move |s: &mut readest_core::library::Settings| {
                        (s.webdav, s.s3, s.google_drive, s.onedrive, s.dropbox) = (new.webdav, new.s3, new.google_drive, new.onedrive, new.dropbox);
                        // Once these are kept.
                        std::thread::spawn(move || {
                            std::thread::sleep(std::time::Duration::from_millis(300));
                            let _ = asks.send(readest_core::sync::Do::Folder(kind));
                        });
                    }))
                })
            }
            _ => return,
        };
        let Some(form) = self.joining.as_mut() else { return };
        (form.busy, form.error) = (true, None);
        let (to, done) = (self.sub, apart(work));
        cx.spawn(async move |this, cx| {
            let done = done.await.unwrap_or_else(|_| Err("Connection error".into()));
            let _ = this.update(cx, |this, cx| {
                match done {
                    Ok(keep) => {
                        this.set(|s| keep(s));
                        if let Some(to) = to.filter(|_| this.sub == to) {
                            this.join(to, cx);
                        }
                        if matches!(to, Some(Sub::Shelves(_))) {
                            this.sync_shelves(cx);
                        }
                        this.pull_place(cx);
                        this.notes_changed(cx);
                    }
                    Err(e) => {
                        if let Some(form) = &mut this.joining {
                            (form.busy, form.error) = (false, Some(e.into()));
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A field under its name.
    pub fn labeled(&self, label: &'static str, field: &Entity<Field>, tall: bool, cx: &gpui::App) -> Div {
        let (t, none) = (&self.theme, field.read(cx).text().is_empty());
        div().flex().flex_col().gap(px(6.))
            .child(div().pl_4().text_size(px(ui::em(11.2))).line_height(px(ui::em(16.8))).font_weight(FontWeight::MEDIUM).text_color(t.faint(0.65)).child(label))
            .child(ui::input(field, t).map(|el| match tall {
                false => el.h_11().py(px(11.)),
                // Written as it is sent; the hint smaller than that.
                true => el.h(px(98.)).font_family(ui::MONO).when(none, |el| el.text_size(px(12.)).line_height(px(16.))),
            }))
    }

    pub fn wrong(&self) -> Option<Div> {
        self.joining.as_ref()?.error.clone().map(|e| div().px_4().text_sm().text_color(self.theme.error()).child(e))
    }

    pub fn connects(&self, ready: bool, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let busy = self.joining.as_ref().is_some_and(|f| f.busy);
        div().flex().justify_end().child({
            let label = "Connect";
            match (busy, ready) {
                (true, _) => ui::busy_plate(label, false, t.faint(0.1), t.faint(0.2), &t).cursor_default(),
                (_, false) => ui::plate(label, t.faint(0.1), t.faint(0.2), &t).cursor_default(),
                _ => ui::plate(label, t.primary, t.on_primary(), &t),
            }
        }.h_10().px_5().on_click(cx.listener(|this, _, _, cx| this.connect(cx))))
    }

    pub fn disconnects(&self, cx: &mut Context<Self>, does: impl Fn(&mut Self) + 'static) -> Div {
        let red = self.theme.error();
        div().flex().justify_end().child(
            div().id("disconnect").role(Role::Button).aria_label("Disconnect").h_10().px_4().flex().items_center().rounded_lg().capsule().text_sm().font_weight(FontWeight::MEDIUM).text_color(red).cursor_pointer().hover(move |s| s.bg(red.opacity(0.1))).fades_in(self.theme, 150.).child("Disconnect")
                .on_click(cx.listener(move |this, _, _, cx| {
                    does(this);
                    if let Some(to) = this.sub {
                        this.join(to, cx);
                    }
                    cx.notify();
                })),
        )
    }

    pub fn self_signed(&self, on: bool, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let knob = ui::switch("Allow Self-Signed Certificate", on, &t).on_click(cx.listener(move |this, _, _, cx| {
            if let Some(form) = &mut this.joining {
                form.self_signed = !on;
            }
            match this.sub {
                Some(Sub::Home(home)) if home.is_known(home.of(&this.settings)) => this.set(|s| home.of_mut(s).allow_self_signed_cert = !on),
                Some(Sub::Shelves(Some(i))) => this.set(|s| if let Some(s) = s.abs_servers.get_mut(i) { s.allow_self_signed_cert = !on }),
                Some(Sub::Kosync) if !this.settings.kosync.userkey.is_empty() => this.set(|s| s.kosync.allow_self_signed_cert = !on),
                _ => {}
            }
            cx.notify();
        }));
        div().child(div().px_4().mb_2().text_xs().line_height(px(ui::em(17.))).text_color(t.faint(0.65)).child("Skips certificate checks for this server. Turn it off if the server has a valid certificate"))
            .child(card([ui::row("Allow Self-Signed Certificate", knob)], &t)).into_any_element()
    }

    pub fn kosync_page(&self, cx: &mut Context<Self>) -> Div {
        let (t, k) = (self.theme, &self.settings.kosync);
        let page = self.trail("Integrations", "KOReader Sync", cx);
        let Some(form) = &self.joining else { return page };
        let headers = |field, cx: &gpui::App| {
            div().flex().flex_col().gap(px(6.)).child(self.labeled("Custom Headers (optional)", field, true, cx)).child(div().pt(px(3.)).text_xs().text_color(t.faint(0.6)).child("Add one header per line using \"Header-Name: value\"."))
        };
        if k.userkey.is_empty() {
            let ready = (0..3).all(|i| !typed(form, i, cx).is_empty());
            return div().child(page).child(self.about("Connect to your KOReader Sync server.")).child(
                div().flex().flex_col().gap_4()
                    .child(self.labeled("Server URL", &form.fields[0], false, cx))
                    .child(self.self_signed(form.self_signed, cx))
                    .child(self.labeled("Username", &form.fields[1], false, cx))
                    .child(self.labeled("Password", &form.fields[2], false, cx))
                    .child(headers(&form.fields[3], cx))
                    .children(self.wrong())
                    .child(self.connects(ready, cx)),
            );
        }
        let by_name = k.checksum_method == "filename";
        let format = k.filename_format.clone().unwrap_or_else(|| "original".into());
        let mut rows = vec![
            self.toggle("Sync Server Connected", k.enabled, cx, |s, on| s.kosync.enabled = on),
            self.choice("Sync Strategy", &k.strategy, options([("prompt", "Ask on conflict"), ("silent", "Always use latest"), ("send", "Send only"), ("receive", "Receive only")]), cx, |s, v| s.kosync.strategy = v),
            self.choice("Checksum Method", &k.checksum_method, options([("binary", "File Content"), ("filename", "File Name")]), cx, |s, v| s.kosync.checksum_method = v),
        ];
        if by_name {
            rows.push(self.choice("File Name Format", &format, options([("original", "Original"), ("author-title", "Author - Title"), ("title-author", "Title - Author")]), cx, |s, v| s.kosync.filename_format = Some(v)));
        }
        rows.push(self.toggle("Send Document Metadata", k.send_metadata, cx, |s, on| s.kosync.send_metadata = on));
        rows.push(ui::row("Device Name", div().w(px(220.)).h_5().child(form.fields[0].clone())));
        div().child(page).child(self.about(format!("Sync as {}", k.username))).child(
            div().flex().flex_col().gap_5()
                .child(card(rows, &t))
                .when(by_name, |el| {
                    el.child(self.tips(&[if format == "original" {
                        "File Name uses the original filename, including its extension."
                    } else {
                        "File Name Format builds the name from the title and authors, like KOReader names OPDS downloads."
                    }]))
                })
                .child(self.self_signed(k.allow_self_signed_cert, cx))
                .child(headers(&form.fields[1], cx))
                .children(self.wrong())
                .child(self.disconnects(cx, |this| {
                    this.set(|s| (s.kosync.userkey, s.kosync.enabled, s.kosync.username) = (String::new(), false, String::new()));
                })),
        )
    }

    /// What unfolds the rest of a form.
    fn advanced(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let t = self.theme;
        let turned = self.unfolded.get("Advanced").map_or(0., |f| f[1].show_now());
        div().id("Advanced").role(Role::Button).aria_label("Advanced").py(px(3.5)).flex().items_center().gap_1().text_sm().line_height(px(20.)).font_weight(FontWeight::MEDIUM).text_color(t.faint(0.7)).cursor_pointer().hover(move |s| s.text_color(t.text)).fades_in(t, 150.)
            .child(icon("MdExpandMore", 16., t.faint(0.7)).with_transformation(gpui::Transformation::rotate(gpui::percentage(turned / 2.)))).child("Advanced")
            .on_click(cx.listener(|this, _, _, cx| {
                let on = !this.is_unfolded("Advanced");
                for fade in this.unfolded.entry("Advanced").or_insert_with(|| crate::motion::Fade::folds(false)) {
                    fade.show(on);
                }
                cx.notify();
            }))
    }

    pub fn obsidian_page(&self, cx: &mut Context<Self>) -> Div {
        let (t, v) = (self.theme, &self.settings.obsidian);
        let choose = ui::plate("Choose Folder", t.base200, t.text, &t).id("Choose Folder").h_8().px_3().on_click(cx.listener(|_, _, _, cx| {
            let chosen = cx.prompt_for_paths(gpui::PathPromptOptions { files: false, directories: true, multiple: false, prompt: Some("Choose Folder".into()) });
            cx.spawn(async move |this, cx| {
                let chosen = chosen.await;
                let _ = this.update(cx, |this, cx| {
                    match chosen {
                        Ok(Ok(Some(paths))) if !paths.is_empty() => this.set(|s| s.obsidian = readest_core::obsidian::Vault { enabled: true, folder: paths[0].to_string_lossy().into_owned() }),
                        Ok(Err(e)) => this.say(format!("Can't show the file picker: {e}"), true, cx),
                        _ => {}
                    }
                    this.notes_changed(cx);
                    cx.notify();
                });
            }).detach();
        }));
        let folder = if v.folder.is_empty() { "Not set".to_owned() } else { v.folder.clone() };
        div().child(self.trail("Integrations", "Obsidian", cx)).child(self.about("Keep a note for each book in your Obsidian vault with its highlights."))
            .child(card([ui::noted("Vault Folder", folder, choose, &t), self.toggle_noted(!v.folder.is_empty(), "Sync Highlights", "", v.enabled, cx, |s, on| s.obsidian.enabled = on)], &t))
            .child(self.tips(&[
                "Choose a folder inside your vault, such as Readest.",
                "A book is synced when you open it and whenever its notes change.",
                "Text you write in a book note is kept. A highlight you edit or delete there is left as you made it.",
            ]).mt_4())
    }

    pub fn readwise_page(&self, cx: &mut Context<Self>) -> Div {
        let (t, r) = (self.theme, &self.settings.readwise);
        let page = self.trail("Integrations", "Readwise", cx);
        let Some(form) = &self.joining else { return page };
        if r.access_token.is_empty() {
            let link = div().id("token-page").text_color(t.primary).cursor_pointer().underline().child("readwise.io/access_token").on_click(cx.listener(|_, _, _, cx| cx.open_url("https://readwise.io/access_token")));
            let about = self.about("Connect your Readwise account to sync highlights. Get your access token at").child(div().flex().child(link).child("."));
            return div().child(page).child(about).child(
                div().flex().flex_col().gap_4()
                    .child(self.labeled("Access Token", &form.fields[0], false, cx))
                    .child(div().child(self.advanced(cx)).when(self.is_unfolded("Advanced"), |el| {
                        el.child(div().pt_3().flex().flex_col().gap_3().child(self.labeled("Custom URL", &form.fields[1], false, cx))
                            .child(self.tips(&["Leave blank to use the official Readwise API. Set a custom URL only to target a self-hosted, Readwise-compatible service."])))
                    }))
                    .children(self.wrong())
                    .child(self.connects(!typed(form, 0, cx).is_empty(), cx)),
            );
        }
        let last = if r.last_synced_at == 0 { "Never".to_owned() } else { crate::dialogs::when(r.last_synced_at) };
        let mut rows = vec![
            self.toggle("Sync Enabled", r.enabled, cx, |s, on| s.readwise.enabled = on),
            self.toggle("Include Book Cover", r.include_cover_image, cx, |s, on| s.readwise.include_cover_image = on),
        ];
        if let Some(url) = &r.base_url {
            rows.push(ui::row("Custom URL", div().max_w(px(260.)).truncate().text_color(t.faint(0.7)).child(url.clone())));
        }
        div().child(page).child(self.about(format!("Connected to Readwise. Last synced {last}."))).child(
            div().flex().flex_col().gap_5().child(card(rows, &t)).child(self.disconnects(cx, |this| {
                this.set(|s| s.readwise = Readwise { base_url: s.readwise.base_url.take(), ..Default::default() });
            })),
        )
    }
}
