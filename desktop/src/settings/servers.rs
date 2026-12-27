//! Settings, Integrations: the library on a server of the reader's own (Readest's WebDAVForm, S3Form and FileSyncForm).

use super::{Sub, integrations::{Joining, typed}, options};
use crate::{Readest, Said, ui::{self, card, icon}, words};
use gpui::{AnyElement, Context, Div, Window, div, prelude::*};
use readest_core::{folder::{self, Kind, S3, WebDav}, library::Settings, sync::Do};

/// What each does just now, or what went wrong the last time.
#[derive(Default)]
pub struct Servers {
    does: [Option<String>; 2],
    wrong: [Option<String>; 2],
    asked: [bool; 2],
}

fn configured(kind: Kind, s: &Settings) -> bool {
    match kind {
        Kind::WebDav => !s.webdav.server_url.is_empty(),
        Kind::S3 => !s.s3.endpoint.is_empty(),
    }
}

impl Readest {
    pub fn server_rows(&self, cx: &mut Context<Self>) -> [AnyElement; 2] {
        let premium = self.sync.cloud.is_premium();
        Kind::ALL.map(|kind| {
            let (ways, k) = (kind.ways(&self.settings), kind as usize);
            let status = match () {
                () if !premium => "Premium".to_owned(),
                () if !ways.enabled => if configured(kind, &self.settings) { "Configured" } else { "Not connected" }.to_owned(),
                () => match (&self.servers.does[k], &self.servers.wrong[k]) {
                    (Some(does), _) => does.clone(),
                    (_, Some(wrong)) => wrong.clone(),
                    _ if ways.sync_books => "Active".into(),
                    _ => "Active · Book file uploads off".into(),
                },
            };
            let (picture, title) = match kind { Kind::WebDav => ("MdCloudSync", "WebDAV"), Kind::S3 => ("RiDatabase2Line", "S3-Compatible Storage") };
            self.service(picture, title, status, Sub::Server(kind), cx)
        })
    }

    pub fn told_server(&mut self, kind: Kind, said: Result<String, Result<usize, String>>, cx: &mut Context<Self>) {
        let k = kind as usize;
        match said {
            Ok(step) => self.servers.does[k] = Some(step),
            Err(done) => {
                let asked = std::mem::take(&mut self.servers.asked[k]);
                self.servers.does[k] = None;
                self.servers.wrong[k] = done.as_ref().err().cloned();
                // When it was is in the settings.
                self.reset();
                match done {
                    Ok(n) if asked => self.say(if n == 1 { "1 book synced".to_owned() } else { format!("{n} books synced") }, Said::Done, cx),
                    Err(e) if asked => self.say(e, true, cx),
                    _ => {}
                }
            }
        }
    }

    /// Whether the page of one can be opened; or it says what is missing.
    pub fn may_have_server(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let may = self.sync.cloud.is_premium();
        if !may && self.account.is_none() {
            self.close_dialog(window, cx);
            self.sign_in(window, cx);
        } else if !may {
            self.say("Your own services are a Premium feature of Readest.", true, cx);
        }
        may
    }

    /// The settings with what is typed.
    pub fn typed_server(&self, kind: Kind, form: &Joining, cx: &gpui::App) -> Option<Settings> {
        let mut s = self.settings.clone();
        let of = |i| typed(form, i, cx);
        match kind {
            Kind::WebDav => s.webdav = WebDav { server_url: of(0), username: of(1), password: of(2), root_path: of(3), ..s.webdav },
            Kind::S3 => s.s3 = S3 { endpoint: of(0), bucket: of(1), region: of(2), access_key_id: of(3), secret_access_key: of(4), ..s.s3 },
        }
        let ready = match kind {
            Kind::WebDav => !of(0).is_empty() && !of(1).is_empty(),
            Kind::S3 => [0, 1, 3, 4].into_iter().all(|i| !of(i).is_empty()),
        };
        ready.then_some(s)
    }

    pub fn server_page(&self, kind: Kind, cx: &mut Context<Self>) -> Div {
        let (t, ways, k) = (self.theme, kind.ways(&self.settings), kind as usize);
        let (title, about) = match kind {
            Kind::WebDav => ("WebDAV", "Sync your library, reading progress, and highlights with a WebDAV server."),
            Kind::S3 => ("S3-Compatible Storage", "Sync your library, reading progress, and highlights with an S3-compatible bucket such as Cloudflare R2, AWS S3, or MinIO."),
        };
        let page = div().child(self.trail("Integrations", title, cx)).child(self.about(about));
        if !ways.enabled {
            let Some(form) = &self.joining else { return page };
            let ready = self.typed_server(kind, form, cx).is_some();
            let names: &[&'static str] = match kind {
                Kind::WebDav => &["Server URL", "Username", "Password", "Root Directory"],
                Kind::S3 => &["Endpoint", "Bucket", "Region", "Access Key ID", "Secret Access Key"],
            };
            let fields: Vec<_> = names.iter().zip(form.fields()).map(|(name, field)| self.labeled(name, field, false, cx)).collect();
            let forget = configured(kind, &self.settings).then(|| ui::plate("Forget", gpui::transparent_black(), t.error(), &t).on_click(cx.listener(move |this, _, _, cx| {
                this.set(|s| match kind { Kind::WebDav => s.webdav = WebDav::default(), Kind::S3 => s.s3 = S3::default() });
                this.join(Sub::Server(kind), cx);
                cx.notify();
            })));
            return page.child(div().flex().flex_col().gap_4().children(fields).children(self.wrong()).child(div().flex().items_center().justify_between().child(div().children(forget)).child(self.connects(ready, cx))));
        }
        let busy = self.servers.does[k].clone();
        let when = match (&busy, ways.last_synced_at) {
            (Some(does), _) => does.clone(),
            (_, 0) => "Never synced".into(),
            (_, at) => format!("Synced {}", crate::notes::ago(at)),
        };
        let now = if busy.is_some() { ui::spinner(18., t.faint(0.6), &t).into_any_element() } else {
            div().id("Sync now").role(gpui::Role::Button).aria_label("Sync now").h_8().px_2().flex().items_center().gap_1().rounded_lg().text_sm().cursor_pointer().hover(move |s| s.bg(t.base200))
                .child(icon("MdCloudSync", 16., t.text)).child("Sync now")
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.servers.asked[k] = true;
                    this.servers.does[k] = Some(words::said("Syncing…"));
                    this.sync.ask(Do::Folder(kind));
                    cx.notify();
                })).into_any_element()
        };
        let wrong = self.servers.wrong[k].clone().filter(|_| busy.is_none()).unwrap_or_default();
        let rows = [
            self.toggle_noted(true, "Upload Book Files", "Uploads book files to your other devices", ways.sync_books, cx, move |s, on| kind.ways_mut(s).sync_books = on),
            self.toggle_noted(true, "Sync Fonts", "Custom fonts you imported, downloaded on this device when picked", ways.sync_fonts, cx, move |s, on| kind.ways_mut(s).sync_fonts = on),
            self.toggle_noted(true, "Full Sync", "Re-check every book instead of only changed ones", ways.full_sync, cx, move |s, on| kind.ways_mut(s).full_sync = on),
            self.choice("Sync Strategy", &ways.strategy, options([("silent", "Send and receive"), ("send", "Send only"), ("receive", "Receive only")]), cx, move |s, v| kind.ways_mut(s).strategy = v),
            if wrong.is_empty() { ui::row(when, now) } else { ui::noted(when, wrong, now, &t) },
        ];
        page.child(card(rows, &t)).child(div().mt_5().child(self.disconnects(cx, move |this| this.set(|s| kind.ways_mut(s).enabled = false))))
    }
}

/// Tries what was typed; then it is on, and syncs.
pub fn connect(kind: Kind, mut s: Settings) -> Result<Settings, String> {
    folder::try_out(kind, &s).map_err(|e| format!("Failed to connect: {e}"))?;
    kind.ways_mut(&mut s).enabled = true;
    Ok(s)
}
