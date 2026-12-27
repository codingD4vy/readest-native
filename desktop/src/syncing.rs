//! What syncs, and the passphrase that sign-ins are encrypted with (Readest's SyncCategoriesSection.tsx,
//! SyncPassphraseSection.tsx and PassphrasePrompt.tsx).

use crate::{
    Readest,
    dialogs::Dialog,
    field::{Field, Typed},
    theme, ui,
};
use gpui::{AnyElement, Context, Div, Entity, FontWeight, Subscription, Window, div, prelude::*, px};
use readest_core::sync::{Do, News};

/// The passphrase being typed.
pub struct Passphrase {
    /// The account has none yet: it is typed twice.
    first: bool,
    fields: Vec<Entity<Field>>,
    error: Option<String>,
    busy: bool,
    /// What the box is over.
    back: Option<Dialog>,
    _typed: Vec<Subscription>,
}

/// How it stands with it: whether the account has one, and whether this device knows it; and what is
/// said of the last thing that was done.
#[derive(Default)]
pub struct Locks {
    known: Option<(bool, bool)>,
    said: Option<String>,
}

/// Readest's names of them, and what it says of them, of what this app has.
const MEDIA: [(&str, &str, &str); 5] = [
    ("book", "Books", "Imported book files and library metadata"),
    ("progress", "Reading progress", "Last-read position, bookmarks, and per-book preferences"),
    ("note", "Annotations", "Highlights and notes"),
    ("book_data", "Book Data", "X-Ray, and who speaks for Multi-role Narration"),
    ("font", "Fonts", "Custom font files"),
];
const ACCOUNT: [(&str, &str, &str); 10] = [
    ("dictionary", "Dictionaries", "Imported dictionary bundles and settings"),
    ("texture", "Backgrounds", "Custom background textures"),
    ("opds_catalog", "OPDS catalogs", "Saved catalog URLs and (encrypted) credentials"),
    ("abs_server", "Audiobookshelf Servers", "Saved server URLs and (encrypted) credentials"),
    ("custom_translator", "Translators", "AI services, custom translators, prompts, and (encrypted) API keys"),
    ("custom_tts", "TTS Services", "Custom text-to-speech services and (encrypted) API keys"),
    ("vocabulary", "Vocabulary", "Looked-up words, their sentences, and Learning / Mastered marks"),
    ("settings", "App settings", "Theme, highlight colours, and integrations (KOSync, Readwise)"),
    ("stats", "Reading statistics", "Reading time and pages read, synced across your devices and KOReader."),
    ("credentials", "Credentials", "Tokens, usernames, and passwords for OPDS, KOReader and Readwise. When disabled, credentials remain on this device only and are never uploaded."),
];

impl Readest {
    pub fn show_sync(&mut self) {
        self.dialog = Some(Dialog::Sync);
        self.locks.said = None;
        if self.account.is_some() && self.settings.syncs("credentials") {
            self.sync.ask(Do::Keys);
        }
    }

    pub fn told_locks(&mut self, news: News, window: &mut Window, cx: &mut Context<Self>) {
        match news {
            // Not while a book is read, or over something else.
            News::Locked { first } => if self.dialog.is_none() && self.reader.is_none() {
                self.ask_passphrase(first, window, cx);
            },
            News::Keys { there, here } => {
                let done = self.passphrase.is_some() && here;
                self.locks.known = Some((there, here));
                if done {
                    self.end_passphrase();
                    self.locks.said = Some("Sync passphrase ready".into());
                }
            }
            News::WrongKeys(e) => match &mut self.passphrase {
                Some(p) => (p.busy, p.error) = (false, Some(e)),
                None => self.locks.said = Some(e),
            },
            _ => {}
        }
    }

    fn ask_passphrase(&mut self, first: bool, window: &mut Window, cx: &mut Context<Self>) {
        let mut field = |hint: &'static str| cx.new(|cx| Field::new(hint, cx).secret());
        let mut fields = vec![field("Sync passphrase")];
        if first {
            fields.push(field("Confirm passphrase"));
            Field::ring(&fields, cx);
        }
        let _typed = fields.iter().map(|f| cx.subscribe(f, |this, _, typed: &Typed, cx| if let Typed::Enter = typed { this.send_passphrase(cx) })).collect();
        gpui::Focusable::focus_handle(&fields[0], cx).focus(window, cx);
        self.passphrase = Some(Passphrase { first, fields, error: None, busy: false, back: self.dialog.take(), _typed });
        self.dialog = Some(Dialog::Passphrase);
        cx.notify();
    }

    pub fn end_passphrase(&mut self) {
        if let Some(p) = self.passphrase.take() {
            self.dialog = p.back;
        }
    }

    fn send_passphrase(&mut self, cx: &mut Context<Self>) {
        let Some(p) = self.passphrase.as_mut().filter(|p| !p.busy) else { return };
        let text: Vec<String> = p.fields.iter().map(|f| f.read(cx).text().to_owned()).collect();
        p.error = if text[0].encode_utf16().count() < 8 {
            Some("Passphrase must be at least 8 characters".into())
        } else if text.get(1).is_some_and(|again| *again != text[0]) {
            Some("Passphrases do not match".into())
        } else {
            p.busy = true;
            self.sync.ask(Do::Unlock(text[0].clone()));
            None
        };
        cx.notify();
    }

    pub fn render_passphrase(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (t, p) = (self.theme, self.passphrase.as_ref()?);
        let (title, about, does) = if p.first {
            ("Set sync passphrase", "A sync passphrase encrypts your sensitive fields (like OPDS catalog credentials) before they sync. We never see this passphrase. Pick something memorable — there is no recovery without it.", "Set passphrase")
        } else {
            ("Enter sync passphrase", "Enter the sync passphrase you set on another device to decrypt your synced credentials.", "Unlock")
        };
        let go = if p.busy { ui::busy_plate(does, true, t.text, t.base100, &t) } else { ui::plate(does, t.text, t.base100, &t) };
        let body = div().px_6().pb_6().flex().flex_col().gap(px(10.))
            .child(div().mb(px(10.)).text_sm().line_height(px(22.75)).text_color(t.faint(0.6)).child(about))
            .children(p.fields.iter().map(|f| ui::input(f, &t)))
            .children(p.error.clone().map(|e| div().text_xs().text_color(t.error()).child(e)))
            .child(
                div().pt_4().flex().justify_end().gap_2()
                    .child(ui::plate("Cancel", t.base200, t.text, &t).on_click(cx.listener(|this, _, window, cx| {
                        this.close_dialog(window, cx);
                        cx.notify();
                    })))
                    .child(go.on_click(cx.listener(|this, _, _, cx| this.send_passphrase(cx)))),
            );
        Some(self.panel(title, 448., body, cx))
    }

    /// How it stands with the passphrase, and what can be done about it.
    fn passphrase_part(&self, cx: &mut Context<Self>) -> Option<Div> {
        let t = self.theme;
        let (there, here) = self.locks.known.filter(|_| self.account.is_some() && self.settings.syncs("credentials"))?;
        let (about, does) = match (there, here) {
            (false, _) => ("Sensitive synced fields are encrypted before upload. Set a passphrase now or later when encryption is needed.", "Set passphrase"),
            (_, true) => ("Unlocked on this device. Your synced credentials are being decrypted.", "Re-enter passphrase"),
            _ => ("Set on this account. Enter it on this device to decrypt your synced credentials.", "Enter passphrase"),
        };
        let forget = there.then(|| ui::plate("Forgot passphrase", t.base100, t.error(), &t).border_1().border_color(t.error()).on_click(cx.listener(|this, _, _, cx| {
            this.dialog = Some(Dialog::ForgetPassphrase);
            cx.notify();
        })));
        Some(
            div().mt_4().p_4().rounded(px(8.)).border_1().border_color(t.base300).text_sm()
                .child(div().mb_2().font_weight(FontWeight::SEMIBOLD).child("Sync passphrase"))
                .child(div().mb_3().line_height(px(20.)).text_color(t.faint(0.7)).child(about))
                .children(self.locks.said.clone().map(|s| div().mb_3().text_xs().text_color(t.faint(0.6)).child(s)))
                .child(div().flex().flex_wrap().gap_2().child(ui::plate(does, t.text, t.base100, &t).on_click(cx.listener(move |this, _, window, cx| this.ask_passphrase(!there, window, cx)))).children(forget)),
        )
    }

    pub fn render_forget_passphrase(&self, cx: &mut Context<Self>) -> AnyElement {
        let message = "This permanently deletes the encrypted credentials we sync (e.g., OPDS catalog passwords) on every device. Local copies are preserved. You will need to re-enter the sync passphrase or set a new one. Continue?";
        self.asks("Forgot passphrase", message.into(), ("Confirm", theme::WARNING.map(theme::hsla)), cx, |this, _, _| {
            this.sync.ask(Do::ForgetKeys);
            this.show_sync();
            this.locks.said = Some("Sync passphrase forgotten. All encrypted fields cleared.".into());
        })
    }

    pub fn render_sync(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let row = |&(category, name, about): &(&'static str, &'static str, &'static str), cx: &mut Context<Self>| {
            let on = self.settings.syncs(category);
            // The order of dictionaries is in the settings.
            let locked = category == "settings" && self.settings.syncs("dictionary");
            let switch = ui::switch_if(!locked, true, name, on, &t).when(!locked, |el| el.on_click(cx.listener(move |this, _, _, cx| {
                this.set(|s| match category {
                    "book" => s.sync_books = !on,
                    "stats" => s.sync_stats = !on,
                    _ => drop(s.sync_categories.insert(category.into(), !on).is_some()),
                });
                if category == "credentials" && !on {
                    this.sync.ask(Do::Keys);
                }
                this.sync.ask(if on { Do::Changed } else { Do::Library });
                cx.notify();
            })));
            div().min_h(px(56.)).px_4().py_3().flex().items_center().justify_between().gap_4()
                .child(
                    div().flex_1().min_w_0()
                        .child(div().text_sm().line_height(px(20.)).font_weight(FontWeight::MEDIUM).child(name))
                        .child(div().mt(px(2.)).text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child(if locked { "Required while Dictionaries sync is enabled" } else { about })),
                )
                .child(switch)
        };
        let part = |title: &'static str, about: &'static str, rows: &[(&'static str, &'static str, &'static str)], cx: &mut Context<Self>| {
            let list = div().rounded(px(8.)).border_1().border_color(t.base300).bg(t.base100)
                .children(rows.iter().enumerate().map(|(i, r)| row(r, cx).when(i > 0, |el| el.border_t_1().border_color(t.base200))));
            div().flex().flex_col().gap_2()
                .child(div().child(div().text_sm().line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).child(title)).child(div().mt(px(2.)).text_xs().line_height(px(16.)).text_color(t.faint(0.6)).child(about)))
                .child(list)
        };
        let media = if self.account.is_some() { "Synced to Readest Cloud" } else { "Not syncing — sign in to sync with Readest Cloud" };
        let body = div().px_6().pb_6().flex().flex_col().gap_6()
            .child(div().text_sm().line_height(px(22.75)).text_color(t.faint(0.7)).child("Choose what syncs across your devices. Disabling a category stops this device from sending or receiving rows of that kind. Anything already on the server is left alone, re-enabling resumes from where you stopped."))
            .child(part("Library & Media", media, &MEDIA, cx))
            .child(part("Account & Preferences", "Always synced via Readest Cloud while signed in; turning a category off keeps it on this device", &ACCOUNT, cx))
            .children(self.passphrase_part(cx));
        self.panel("Manage Sync", 512., ui::tall(640.).flex().flex_col().child(ui::scrolls(div().flex_1(), div().id("sync").child(body)).pages()), cx)
    }
}
