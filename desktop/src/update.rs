//! Looking for a newer version, and what it brings (Readest's UpdaterWindow.tsx). Android previews use the system installer after confirmation.

use crate::{Readest, dialogs::Dialog, ui};
use gpui::{AnyElement, Context, FontWeight, div, prelude::*, px};
use readest_core::{library::lock, updates::{self, Release}};
use std::time::Duration;

#[derive(Default)]
pub enum Update {
    #[default]
    Unknown,
    Checking,
    None,
    Failed,
    Found(Release),
    Preview(String, String),
    Downloading,
}

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn check() -> Update {
    if cfg!(target_os = "android") {
        let answer = crate::device::ask("check-preview", "");
        match answer.as_str() {
            "official" => {}
            "current" => return Update::None,
            _ => return match answer.split_once('\n') {
                Some((title, data)) if !title.starts_with('!') => Update::Preview(title.into(), data.into()),
                _ => Update::Failed,
            },
        }
    }
    match updates::newer_than(VERSION) {
        Ok(Some(release)) => Update::Found(release),
        Ok(None) => Update::None,
        Err(_) => Update::Failed,
    }
}

impl Readest {
    /// As the app starts or is come back to, at most once a day; or since the reader asked.
    pub fn look_for_update(&mut self, asked: bool, cx: &mut Context<Self>) {
        if matches!(self.update, Update::Downloading) || !asked && !self.settings.auto_check_updates {
            return;
        }
        let dir = lock(&self.library).dir().to_owned();
        if asked {
            self.update = Update::Checking;
        }
        let found = cx.background_spawn(async move { (asked || updates::is_due(&dir)).then(check) });
        cx.spawn(async move |this, cx| {
            let Some(found) = found.await else { return };
            // Preview branches can advance again while the app stays open.
            let retry = matches!(found, Update::Failed) || cfg!(target_os = "android") && matches!(found, Update::None);
            let _ = this.update(cx, |this, cx| {
                if matches!(this.update, Update::Downloading) { return }
                if matches!(found, Update::Found(_) | Update::Preview(..))
                    && (this.dialog.is_none() || asked && matches!(this.dialog, Some(Dialog::About))) {
                    this.dialog = Some(Dialog::Update);
                }
                this.update = found;
                cx.notify();
            });
            if retry {
                cx.background_executor().timer(Duration::from_secs(5)).await;
                let _ = this.update(cx, |this, cx| {
                    if matches!(this.update, Update::Failed | Update::None) {
                        this.update = Update::Unknown;
                    }
                    cx.notify();
                });
            }
        })
        .detach();
        cx.notify();
    }

    fn install_preview(&mut self, cx: &mut Context<Self>) {
        let Update::Preview(_, data) = &self.update else { return };
        let data = data.clone();
        self.update = Update::Downloading;
        let download = cx.background_spawn(async move { crate::device::ask("install-preview", &data) });
        cx.spawn(async move |this, cx| {
            let result = download.await;
            let _ = this.update(cx, |this, cx| {
                this.update = Update::Unknown;
                if matches!(this.dialog, Some(Dialog::Update)) {
                    this.dialog = None;
                }
                match result.as_str() {
                    "installer" => {}
                    "older" => this.say("The preview has no newer Android version code.", false, cx),
                    _ => this.say("Could not download or verify this preview. Please try again.", true, cx),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    /// In About.
    pub fn update_line(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        let line = |text: &'static str| div().text_size(px(12.)).text_color(t.quiet).child(text).into_any_element();
        div().mt_2().h_8().flex().items_center().child(match &self.update {
            Update::Unknown | Update::Found(_) | Update::Preview(..) => ui::plate("Check Update", t.primary, t.on_primary(), &t).h_8().px_3().text_size(px(12.)).on_click(cx.listener(|this, _, _, cx| this.look_for_update(true, cx))).into_any_element(),
            Update::Downloading => line("Downloading and verifying preview…"),
            Update::Checking => line("Checking for updates..."),
            Update::None => line("Already the latest version"),
            Update::Failed => div().text_size(px(12.)).text_color(t.error()).child("Error checking for updates").into_any_element(),
        }).into_any_element()
    }

    pub fn render_update(&self, cx: &mut Context<Self>) -> AnyElement {
        let t = self.theme;
        if let Update::Preview(title, _) = &self.update {
            let body = div().px_6().pb_6().text_sm().flex().flex_col().gap_2()
                .child(ui::said(title.clone()))
                .child("Download this preview? Android will ask you to confirm installation.")
                .child(ui::plate("Download and install", t.primary, t.on_primary(), &t).h_10().px_6()
                    .on_click(cx.listener(|this, _, _, cx| this.install_preview(cx))));
            return self.panel("Software Update", 512., body, cx);
        }
        if matches!(self.update, Update::Downloading) {
            return self.panel("Software Update", 512., div().px_6().pb_6().child("Downloading and verifying preview…"), cx);
        }
        let Update::Found(release) = &self.update else { return self.panel("Software Update", 512., div(), cx) };
        let page = release.page.clone();
        let notes = release.notes.iter().map(|n| div().flex().gap_2().child("•").child(div().flex_1().min_w_0().child(ui::said(n.clone()))));
        let body = div().px_6().pb_6().text_sm().flex().flex_col().gap_2()
            .child(div().font_weight(FontWeight::BOLD).child("A new version of Readest is available!"))
            .child(crate::words::said(&format!("Readest {} is available (installed version {VERSION}).", release.version)))
            .child(div().flex().justify_end().child(ui::plate("Download", t.primary, t.on_primary(), &t).h_10().px_6().on_click(move |_, _, cx| cx.open_url(&page))))
            .child(div().font_weight(FontWeight::BOLD).child("Changelog"))
            .child(ui::scrolls(div().max_h(px(300.)), div().id("changes").p_4().rounded_lg().bg(t.base200).flex().flex_col().gap_1()
                .child(div().font_weight(FontWeight::BOLD).child(ui::said(format!("{} ({})", release.version, release.date))))
                .children(notes)));
        self.panel("Software Update", 512., body, cx)
    }
}
