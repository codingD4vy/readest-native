//! The window in which Readest Native shows web pages: the system's own browser (WebKitGTK, WebView2 or WKWebView), in a
//! process of its own that is only there once a page is wanted (Readest's src-tauri/src/web_browser.rs and clip_url.rs).
//!
//! `readest-browser FOLDER` keeps cookies in the folder and reads what to do from its input, a line of JSON each: `browse` a
//! page in the window, show a `status` in it, or `render` a page unseen. It ends with its input. What happened goes to its
//! output the same way: `download`, `open`, `page`, `image`, `closed` and `rendered`.
#![cfg_attr(windows, windows_subsystem = "windows")]

use serde_json::{Value, json};
use std::{cell::RefCell, collections::{HashMap, VecDeque}, io::{BufRead, Write}, path::{Path, PathBuf}, rc::Rc, sync::Arc, time::{Duration, Instant}};
use tao::{dpi::LogicalSize, event::{Event, WindowEvent}, event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget}, window::{Window, WindowBuilder}};
use wry::{NewWindowResponse, PageLoadEvent, WebContext, WebView, WebViewBuilder};

/// As Readest says it: some sites turn others away.
const AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0.0.0 Safari/537.36";
/// Where the buttons in the page lead: nowhere, but here it is known what they mean.
const BUTTONS: &str = "https://readest-browser.invalid/";
const LOOK: Duration = Duration::from_millis(400);
const LONGEST: Duration = Duration::from_secs(20);
const MEASURE: &str = "document.readyState + ' ' + (document.body ? document.body.textContent.length : 0)";

enum Said {
    Line(Value),
    End,
    /// It is time to look at the unseen page.
    Tick,
    /// A button in the page.
    Pressed(String),
    /// A link that would have opened another window.
    Load(String),
    Title(String),
    Status(Value),
    Captured(Value),
    Loaded,
    /// The state of the unseen page, and how much text it has; and then all of it.
    Measured(u64, String),
    Rendered(u64, Value),
}

struct Page {
    // The view goes before its window.
    view: WebView,
    window: Window,
}

struct Render {
    id: u64,
    url: String,
    since: Instant,
    /// It isn't the page before it any more.
    loaded: bool,
    /// How often it was the same.
    last: String,
    same: u8,
    done: bool,
    /// The clock runs while this is here.
    _clock: Arc<()>,
}

fn tell(what: Value) {
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "{what}").and_then(|()| out.flush());
}

/// Ticks as long as someone has it. GTK's loop doesn't wake by itself at the time it is asked to.
fn clock(to: &EventLoopProxy<Said>) -> Arc<()> {
    let clock = Arc::new(());
    let (runs, to) = (Arc::downgrade(&clock), to.clone());
    std::thread::spawn(move || while runs.strong_count() > 0 && to.send_event(Said::Tick).is_ok() {
        std::thread::sleep(LOOK);
    });
    clock
}

fn status(what: &Value) -> String {
    format!("window.__readestBrowser && window.__readestBrowser.setStatus({what});")
}

fn is_web(url: &str) -> bool {
    ["http:", "https:", "about:", "blob:", "data:"].iter().any(|s| url.starts_with(s))
}

/// A name the folder has no file of yet.
fn free(dir: &Path, name: &str) -> PathBuf {
    let clean: String = name.chars().map(|c| if c.is_control() || r#"/\:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    let clean = match clean.trim().trim_matches('.') { "" => "download", c => c };
    let (stem, end) = clean.rsplit_once('.').filter(|s| !s.0.is_empty()).map_or((clean, String::new()), |(s, e)| (s, format!(".{e}")));
    (0..).map(|n| dir.join(if n == 0 { clean.to_owned() } else { format!("{stem} ({n}){end}") })).find(|p| !p.exists()).expect("numbers don't end")
}

fn builder<'a>(context: &'a mut WebContext, to: &EventLoopProxy<Said>) -> WebViewBuilder<'a> {
    let to = to.clone();
    WebViewBuilder::new_with_web_context(context).with_user_agent(AGENT).with_new_window_req_handler(move |url, _| {
        let _ = to.send_event(Said::Load(url));
        NewWindowResponse::Deny
    })
}

fn build(builder: WebViewBuilder, window: Window) -> Option<Page> {
    #[cfg(target_os = "linux")]
    let view = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox()?)
    };
    #[cfg(not(target_os = "linux"))]
    let view = builder.build(&window);
    match view {
        Ok(view) => Some(Page { view, window }),
        Err(e) => {
            eprintln!("{e}");
            None
        }
    }
}

/// The window the reader sees, with that page.
fn browse(wish: &Value, context: &mut WebContext, target: &EventLoopWindowTarget<Said>, to: &EventLoopProxy<Said>) -> Option<Page> {
    let text = |name: &str| wish[name].as_str().unwrap_or_default().to_owned();
    let window = WindowBuilder::new().with_title("Readest").with_inner_size(LogicalSize::new(1100., 800.)).with_min_inner_size(LogicalSize::new(480., 360.)).build(target).ok()?;
    let (dir, picks) = (PathBuf::from(text("dir")), wish["picks"] == true);
    let _ = std::fs::create_dir_all(&dir);
    // A Mac doesn't say where a file went.
    let going: Rc<RefCell<HashMap<String, PathBuf>>> = Rc::default();
    let gone = going.clone();
    let [pressed, titled, starts] = std::array::from_fn(|_| to.clone());
    let page = builder(context, to)
        .with_initialization_script(text("script"))
        .with_navigation_handler(move |url| match url.strip_prefix(BUTTONS) {
            Some(button) => {
                let _ = pressed.send_event(Said::Pressed(button.to_owned()));
                false
            }
            None => is_web(&url),
        })
        .with_document_title_changed_handler(move |title| drop(titled.send_event(Said::Title(title))))
        .with_download_started_handler(move |url, place| {
            if picks {
                return false;
            }
            let of_url = url.split(['?', '#']).next().and_then(|u| u.rsplit('/').next()).unwrap_or_default().to_owned();
            let name = place.file_name().map(|n| n.to_string_lossy().into_owned()).filter(|n| !n.is_empty()).unwrap_or(of_url);
            *place = free(&dir, &name);
            let _ = starts.send_event(Said::Status(json!({ "state": "downloading", "filename": place.file_name().unwrap_or_default().to_string_lossy() })));
            going.borrow_mut().insert(url, place.clone());
            true
        })
        .with_download_completed_handler(move |url, place, good| {
            let Some(place) = gone.borrow_mut().remove(&url).or(place) else { return };
            if !good {
                let _ = std::fs::remove_file(&place);
            }
            tell(json!({ "download": { "path": place, "filename": place.file_name().unwrap_or_default().to_string_lossy(), "success": good } }));
        })
        .with_url(text("url"));
    build(page, window)
}

/// A window nobody sees, for pages that are only read.
fn unseen(url: &str, context: &mut WebContext, target: &EventLoopWindowTarget<Said>, to: &EventLoopProxy<Said>) -> Option<Page> {
    let window = WindowBuilder::new().with_visible(false).with_focused(false).with_inner_size(LogicalSize::new(1100., 800.)).build(target).ok()?;
    let loads = to.clone();
    let page = builder(context, to).with_new_window_req_handler(|_, _| NewWindowResponse::Deny).with_navigation_handler(|url| is_web(&url)).with_download_started_handler(|_, _| false).with_on_page_load_handler(move |event, _| if let PageLoadEvent::Finished = event {
            let _ = loads.send_event(Said::Loaded);
        }).with_url(url);
    build(page, window)
}

/// What a script answered with is JSON; text in it is quoted once more.
fn read(json: &str) -> Value {
    serde_json::from_str(json).unwrap_or_default()
}

fn main() {
    let folder = std::env::args_os().nth(1).map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join("readest-browser"));
    let mut events = EventLoopBuilder::<Said>::with_user_event().build();
    #[cfg(target_os = "macos")]
    {
        use tao::platform::macos::{ActivationPolicy, EventLoopExtMacOS};
        events.set_activation_policy(ActivationPolicy::Accessory);
    }
    let _ = &mut events;
    let to = events.create_proxy();
    let lines = events.create_proxy();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            if let Ok(line) = serde_json::from_str(&line) {
                let _ = lines.send_event(Said::Line(line));
            }
        }
        let _ = lines.send_event(Said::End);
    });
    let mut context = WebContext::new(Some(folder));
    let (mut capture, mut waiting, mut render) = (String::new(), VecDeque::<(u64, String)>::new(), None::<Render>);
    // Once a page was shown it stays, unseen and empty: a sign-in that lasts for a session does as long as there is a page.
    let (mut shown, mut reads): (Option<Page>, Option<Page>) = (None, None);
    events.run(move |event, target, flow| {
        let close = |shown: &Option<Page>| if let Some(page) = shown {
            page.window.set_visible(false);
            let _ = page.view.load_url("about:blank");
        };
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(Said::End) => {
                *flow = ControlFlow::Exit;
                return;
            }
            Event::UserEvent(Said::Tick) => if let (Some(r), Some(page)) = (render.as_ref().filter(|r| !r.done && (r.loaded || r.since.elapsed() > LONGEST)), &reads) {
                let (id, to) = (r.id, to.clone());
                let _ = page.view.evaluate_script_with_callback(MEASURE, move |state| drop(to.send_event(Said::Measured(id, read(&state).as_str().unwrap_or_default().to_owned()))));
            },
            Event::UserEvent(Said::Line(line)) => {
                if let Some(wish) = line.get("browse") {
                    capture = wish["capture"].as_str().unwrap_or_default().to_owned();
                    let new = browse(wish, &mut context, target, &to);
                    if new.is_none() {
                        tell(json!({ "closed": true }));
                    }
                    shown = new.or(shown.take());
                } else if let (Some(what), Some(page)) = (line.get("status"), &shown) {
                    let _ = page.view.evaluate_script(&status(what));
                } else if let Some(wish) = line.get("render") {
                    waiting.push_back((wish["id"].as_u64().unwrap_or(0), wish["url"].as_str().unwrap_or_default().to_owned()));
                }
            }
            Event::UserEvent(Said::Load(url)) => if let Some(page) = shown.as_ref().filter(|_| is_web(&url)) {
                let _ = page.view.load_url(&url);
            },
            Event::UserEvent(Said::Title(title)) => if let Some(page) = shown.as_ref().filter(|_| !title.trim().is_empty()) {
                page.window.set_title(&title);
            },
            Event::UserEvent(Said::Status(what)) => if let Some(page) = &shown {
                let _ = page.view.evaluate_script(&status(&what));
            },
            Event::UserEvent(Said::Pressed(button)) => match (button.split(['/', '?']).next().unwrap_or_default(), &shown) {
                ("capture", Some(page)) => {
                    let to = to.clone();
                    let _ = page.view.evaluate_script_with_callback(&capture, move |page| drop(to.send_event(Said::Captured(read(&page)))));
                }
                ("open", _) => {
                    close(&shown);
                    tell(json!({ "open": button.trim_start_matches("open/") }));
                }
                ("image", _) => {
                    close(&shown);
                    tell(json!({ "image": button.trim_start_matches("image?") }));
                }
                ("close", _) => {
                    close(&shown);
                    tell(json!({ "closed": true }));
                }
                _ => {}
            },
            Event::UserEvent(Said::Captured(page)) => {
                if page["html"].as_str().is_some_and(|h| !h.is_empty()) {
                    close(&shown);
                    tell(json!({ "page": page }));
                } else if let Some(page) = &shown {
                    let _ = page.view.evaluate_script(&status(&json!({ "state": "failed", "filename": "" })));
                }
            }
            Event::UserEvent(Said::Loaded) => if let Some(r) = &mut render {
                r.loaded = true;
            },
            Event::UserEvent(Said::Measured(id, state)) => if let (Some(r), Some(page)) = (render.as_mut().filter(|r| r.id == id && !r.done), &reads) {
                let long = state.split(' ').nth(1).and_then(|n| n.parse::<usize>().ok()).unwrap_or(0);
                r.same = if state == r.last && state.starts_with("complete") { r.same + 1 } else { 0 };
                r.last = state;
                // A page with little on it may still be getting its text, or asking whether this is a person.
                if r.same >= if long > 1500 { 2 } else { 10 } || r.since.elapsed() > LONGEST {
                    r.done = true;
                    let to = to.clone();
                    let _ = page.view.evaluate_script_with_callback("({ url: location.href, html: document.documentElement.outerHTML })", move |page| drop(to.send_event(Said::Rendered(id, read(&page)))));
                }
            },
            Event::UserEvent(Said::Rendered(id, page)) => if render.take_if(|r| r.id == id).is_some() {
                tell(json!({ "rendered": { "id": id, "url": page["url"], "html": page["html"] } }));
            },
            Event::WindowEvent { event: WindowEvent::CloseRequested, window_id, .. } if shown.as_ref().is_some_and(|p| p.window.id() == window_id) => {
                close(&shown);
                tell(json!({ "closed": true }));
            }
            _ => {}
        }
        if let Some(r) = render.take_if(|r| r.since.elapsed() > LONGEST * 3 / 2) {
            tell(json!({ "rendered": { "id": r.id, "url": r.url, "html": "" } }));
        }
        if render.is_none() && let Some((id, url)) = waiting.pop_front() {
            match &reads {
                Some(page) => drop(page.view.load_url(&url)),
                None => reads = unseen(&url, &mut context, target, &to),
            }
            render = Some(Render { id, url, since: Instant::now(), loaded: false, last: String::new(), same: 0, done: false, _clock: clock(&to) });
        }
    });
}
