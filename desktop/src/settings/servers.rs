//! Settings, Integrations: the library on a server of the reader's own (Readest's WebDAVForm, S3Form and FileSyncForm).

use super::{Sub, integrations::{Joining, typed}, options};
use crate::{Readest, Said, integrations::apart, ui::{self, card, icon}, words};
use gpui::{AnyElement, ClipboardItem, Context, Div, FontWeight, Window, div, prelude::*, px};
use std::sync::Arc;
use readest_core::{folder::{self, Kind, S3, WebDav, drives::{self, Asked, Drive, There}}, library::Settings, sync::Do};

/// What each does just now, or what went wrong the last time.
#[derive(Default)]
pub struct Servers {
    does: [Option<String>; N],
    wrong: [Option<String>; N],
    asked: [bool; N],
    /// What the reader has to do to sign in to a drive. It goes on for as long as this is here.
    pub signs: Option<(Kind, Arc<Asked>)>,
}

const N: usize = Kind::ALL.len();

/// The reader's own app at each: where it is made, and how.
fn app(kind: Kind) -> (&'static str, &'static str) {
    match kind {
        Kind::Dropbox => ("https://www.dropbox.com/developers/apps", "Create an app with scoped access and an app folder, tick files.metadata.read, files.content.read and files.content.write under Permissions, and enter its app key here."),
        Kind::OneDrive => ("https://entra.microsoft.com/#view/Microsoft_AAD_RegisteredApps/ApplicationsListBlade", "Register an app for personal and work accounts, allow public client flows under Authentication, and enter its client ID here."),
        _ => ("https://console.cloud.google.com/apis/credentials", "Turn on the Google Drive API, create an OAuth client for TVs and limited input devices, and enter its client ID and secret here."),
    }
}

fn configured(kind: Kind, s: &Settings) -> bool {
    match kind {
        Kind::WebDav => !s.webdav.server_url.is_empty(),
        Kind::S3 => !s.s3.endpoint.is_empty(),
        _ => !kind.drive(s).refresh_token.is_empty(),
    }
}

impl Readest {
    pub fn server_rows(&self, cx: &mut Context<Self>) -> [AnyElement; N] {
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
            let (picture, title) = match kind { Kind::WebDav => ("MdCloudSync", "WebDAV"), Kind::S3 => ("RiDatabase2Line", "S3-Compatible Storage"), Kind::GoogleDrive => ("RiGoogleLine", "Google Drive"), Kind::OneDrive => ("RiMicrosoftLine", "OneDrive"), Kind::Dropbox => ("RiDropboxLine", "Dropbox") };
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
            _ => {
                let (id, secret) = (of(0), if kind == Kind::GoogleDrive { of(1) } else { String::new() });
                let d = kind.drive_mut(&mut s);
                if (&d.client_id, &d.client_secret) != (&id, &secret) {
                    // Another app can't use that sign-in.
                    (d.refresh_token, d.account) = (String::new(), String::new());
                }
                (d.client_id, d.client_secret) = (id, secret);
            }
        }
        let ready = match kind {
            Kind::WebDav => !of(0).is_empty() && !of(1).is_empty(),
            Kind::S3 => [0, 1, 3, 4].into_iter().all(|i| !of(i).is_empty()),
            Kind::GoogleDrive => !of(0).is_empty() && !of(1).is_empty(),
            _ => !of(0).is_empty(),
        };
        ready.then_some(s)
    }

    pub fn server_page(&self, kind: Kind, cx: &mut Context<Self>) -> Div {
        let (t, ways, k) = (self.theme, kind.ways(&self.settings), kind as usize);
        let (title, about) = match kind {
            Kind::WebDav => ("WebDAV", "Sync your library, reading progress, and highlights with a WebDAV server."),
            Kind::S3 => ("S3-Compatible Storage", "Sync your library, reading progress, and highlights with an S3-compatible bucket such as Cloudflare R2, AWS S3, or MinIO."),
            Kind::GoogleDrive => ("Google Drive", "Sync your library, reading progress, and highlights with your Google Drive."),
            Kind::OneDrive => ("OneDrive", "Sync your library, reading progress, and highlights with your OneDrive."),
            Kind::Dropbox => ("Dropbox", "Sync your library, reading progress, and highlights with your Dropbox."),
        };
        let account = if kind.is_drive() && ways.enabled { kind.drive(&self.settings).account.clone() } else { String::new() };
        let about = if account.is_empty() { about.to_owned() } else { format!("Sync as {account}") };
        let page = div().child(self.trail("Integrations", title, cx)).child(self.about(about));
        if !ways.enabled {
            let Some(form) = &self.joining else { return page };
            let ready = self.typed_server(kind, form, cx).is_some();
            let names: &[&'static str] = match kind {
                Kind::WebDav => &["Server URL", "Username", "Password", "Root Directory"],
                Kind::S3 => &["Endpoint", "Bucket", "Region", "Access Key ID", "Secret Access Key"],
                Kind::GoogleDrive => &["Client ID", "Client Secret"],
                Kind::OneDrive => &["Client ID"],
                Kind::Dropbox if self.signs(kind).is_some() => &["App Key", "Code"],
                Kind::Dropbox => &["App Key"],
            };
            let fields: Vec<_> = names.iter().zip(form.fields()).map(|(name, field)| self.labeled(name, field, false, cx)).collect();
            let signing = kind.is_drive().then(|| self.signing(kind, cx));
            let forget = configured(kind, &self.settings).then(|| ui::plate("Forget", gpui::transparent_black(), t.error(), &t).on_click(cx.listener(move |this, _, _, cx| {
                this.set(|s| match kind { Kind::WebDav => s.webdav = WebDav::default(), Kind::S3 => s.s3 = S3::default(), _ => *kind.drive_mut(s) = Drive::default() });
                this.join(Sub::Server(kind), cx);
                cx.notify();
            })));
            return page.child(div().flex().flex_col().gap_4().children(fields).children(signing).children(self.wrong()).child(div().flex().items_center().justify_between().child(div().children(forget)).child(self.connects(ready, cx))));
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
            self.toggle_noted(true, "Sync Custom Fonts", "Syncs custom font files with this provider", ways.sync_fonts, cx, move |s, on| kind.ways_mut(s).sync_fonts = on),
            self.toggle_noted(true, "Full Sync", "Re-check every book instead of only changed ones", ways.full_sync, cx, move |s, on| kind.ways_mut(s).full_sync = on),
            self.choice("Sync Strategy", &ways.strategy, options([("silent", "Send and receive"), ("send", "Send only"), ("receive", "Receive only")]), cx, move |s, v| kind.ways_mut(s).strategy = v),
            if wrong.is_empty() { ui::row(when, now) } else { ui::noted(when, wrong, now, &t) },
        ];
        page.child(card(rows, &t)).child(div().mt_5().child(self.disconnects(cx, move |this| this.set(|s| kind.ways_mut(s).enabled = false))))
    }
}

impl Readest {
    fn signs(&self, kind: Kind) -> Option<&Arc<Asked>> {
        self.servers.signs.as_ref().filter(|s| s.0 == kind).map(|s| &s.1)
    }

    /// How the reader gets an app of their own, or the code that opens the drive to it.
    fn signing(&self, kind: Kind, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let small = |text: &'static str| div().text_sm().text_color(t.faint(0.7)).child(text);
        let (page, how) = app(kind);
        let page = self.signs(kind).map_or(page.to_owned(), |a| a.address.clone());
        let shown = page.split('?').next().unwrap_or_default().split('#').next().unwrap_or_default().to_owned();
        let link = ui::link(shown, t.primary).on_click(cx.listener(move |_, _, _, cx| cx.open_url(&page)));
        let el = div().px_4().flex().flex_col().gap_2();
        match self.signs(kind) {
            None => el.child(small(how)).child(link).child(small("The folder is one of that app: it is shared by all devices with Readest Native where you enter the same, but not with Readest itself.")),
            Some(asked) => match asked.code.clone() {
                None => el.child(small("Allow the app on the page that opened, and paste the code it shows here.")).child(link),
                Some(code) => {
                    let copied = code.clone();
                    el.child(small("Enter this code on the page that opened. This goes on by itself once you did.")).child(link).child(
                        div().flex().items_center().gap_3().child(div().text_size(px(ui::em(28.))).font_weight(FontWeight::SEMIBOLD).font_family(ui::MONO).child(ui::said(code)))
                            .child(ui::plate("Copy", t.base100, t.text, &t).on_click(cx.listener(move |_, _, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()))))))
                }
            },
        }
    }

    /// Whether a sign-in to a drive comes first; it is begun, or goes on.
    pub fn signs_in(&mut self, kind: Kind, cx: &mut Context<Self>) -> bool {
        let Some(s) = self.joining.as_ref().and_then(|form| self.typed_server(kind, form, cx)).filter(|s| kind.is_drive() && kind.drive(s).refresh_token.is_empty()) else { return false };
        let (asked, code) = (self.signs(kind).cloned(), self.joining.as_ref().map(|f| typed(f, 1, cx)).unwrap_or_default());
        let there = There::new(kind, kind.drive(&s));
        let Some(form) = &mut self.joining else { return true };
        (form.busy, form.error) = (true, None);
        cx.notify();
        if let Some(asked) = asked {
            self.goes_on_signing(kind, there, asked, code, cx);
            return true;
        }
        let begun = apart(move || there.sign_in().map(|a| (there, Arc::new(a))));
        cx.spawn(async move |this, cx| {
            let begun = begun.await;
            let _ = this.update(cx, |this, cx| {
                if this.sub != Some(Sub::Server(kind)) {
                    return;
                }
                match begun {
                    Ok(Ok((there, asked))) => {
                        cx.open_url(&asked.address);
                        this.servers.signs = Some((kind, asked.clone()));
                        if asked.code.is_some() {
                            this.goes_on_signing(kind, there, asked, String::new(), cx);
                        } else if let Some(form) = &mut this.joining {
                            form.busy = false;
                        }
                    }
                    Ok(Err(e)) => this.not_signed(e.to_string(), cx),
                    Err(_) => this.not_signed("Connection error".into(), cx),
                }
                cx.notify();
            });
        }).detach();
        true
    }

    fn not_signed(&mut self, why: String, cx: &mut Context<Self>) {
        self.servers.signs = None;
        if let Some(form) = &mut self.joining {
            (form.busy, form.error) = (false, Some(format!("Failed to connect: {why}").into()));
        }
        cx.notify();
    }

    fn goes_on_signing(&mut self, kind: Kind, there: There, asked: Arc<Asked>, code: String, cx: &mut Context<Self>) {
        let one = Arc::as_ptr(&asked) as usize;
        // It is still wanted while the page has it, too.
        let done = apart(move || there.signed_in(&asked, &code, &|| Arc::strong_count(&asked) > 1));
        cx.spawn(async move |this, cx| {
            let done = done.await;
            let _ = this.update(cx, |this, cx| {
                if this.signs(kind).is_none_or(|a| Arc::as_ptr(a) as usize != one) {
                    return;
                }
                match done {
                    Ok(Ok(drive)) => {
                        this.set(|s| {
                            *kind.drive_mut(s) = drive;
                            kind.ways_mut(s).enabled = true;
                        });
                        this.join(Sub::Server(kind), cx);
                        this.sync.ask(Do::Folder(kind));
                    }
                    Ok(Err(e)) => this.not_signed(e.to_string(), cx),
                    Err(_) => this.not_signed("Connection error".into(), cx),
                }
                cx.notify();
            });
        }).detach();
    }
}

/// Tries what was typed; then it is on, and syncs.
pub fn connect(kind: Kind, mut s: Settings) -> Result<Settings, String> {
    folder::try_out(kind, &s).map_err(|e| format!("Failed to connect: {e}"))?;
    kind.ways_mut(&mut s).enabled = true;
    if kind.is_drive() && let Some(new) = drives::renewed(&kind.drive(&s).refresh_token) {
        kind.drive_mut(&mut s).refresh_token = new;
    }
    Ok(s)
}
