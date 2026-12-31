use super::*;

pub fn begin(cx: &mut App, dir: PathBuf) {
    cx.spawn(async move |cx| {
        let mut last = String::new();
        loop {
            cx.background_executor()
                .timer(Duration::from_millis(100))
                .await;
            let Ok(request) = std::fs::read_to_string(dir.join("scene")) else {
                continue;
            };
            if last == request {
                continue;
            }
            let Some(w) = cx.update(|cx| windows::all(cx).first().copied()) else {
                continue;
            };
            let label = request.trim();
            let ready = w
                .update(cx, |t, w, cx| {
                    if label == "reading" && !t.reader.as_ref().is_some_and(|r| r.page.is_some()) {
                        return false;
                    }
                    eprintln!(
                        "STATE {label} room={:?} phone={} slim={} reader={} page={} glass={}",
                        t.room,
                        t.phone,
                        t.slim,
                        t.reader.is_some(),
                        t.reader.as_ref().is_some_and(|r| r.page.is_some()),
                        mods::mods().liquid_glass
                    );
                    if label != "repeat" {
                        if t.dialog.is_some() {
                            t.close_dialog(w, cx);
                        }
                        t.dialog = None;
                        t.menu = None;
                        t.tray = None;
                        if let Some(r) = &mut t.reader {
                            r.hide_bars();
                            r.bars = matches!(
                                label,
                                "bars"
                                    | "page-menu"
                                    | "font-tray"
                                    | "color-tray"
                                    | "progress-tray"
                                    | "reader-settings"
                                    | "font-category"
                            );
                        }
                        match label {
                            "page-menu" => t.menu = Some(Menu::Page),
                            "font-tray" => t.tray = Some(slim::Tray::Font),
                            "color-tray" => t.tray = Some(slim::Tray::Color),
                            "progress-tray" => t.tray = Some(slim::Tray::Progress),
                            "font-category" | "library-category" => {
                                t.tab = settings::Tab::Font;
                                t.open_settings(cx);
                                t.menu = Some(Menu::Choice("Font Category".into()));
                            }
                            "reader-settings" | "library-settings" => {
                                t.tab = settings::Tab::Font;
                                t.open_settings(cx);
                            }
                            "contents" => t.show_tab(sidebar::Tab::Contents, cx),
                            "notes" => t.show_tab(sidebar::Tab::Notes, cx),
                            "reflow" => {
                                t.settings.is_side_bar_visible = false;
                                t.reflow_options(cx);
                            }
                            "library" => t.close_book(),
                            "view-menu" => t.menu = Some(Menu::View),
                            "app-menu" => t.menu = Some(Menu::App),
                            "mods" => {
                                t.tab = settings::Tab::Mods;
                                t.open_settings(cx);
                            }
                            "about" => t.dialog = Some(Dialog::About),
                            _ => {}
                        }
                    }
                    w.refresh();
                    cx.notify();
                    true
                })
                .unwrap_or(false);
            if ready {
                let _ = std::fs::write(dir.join("ready"), label);
                last = request;
            }
        }
    })
    .detach();
}
