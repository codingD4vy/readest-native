//! What the system shows of Read Aloud, and its media keys: MPRIS on Linux, the media controls on Windows and Macs, a notification on Android.

use crate::Readest;
use futures::{StreamExt, channel::mpsc};
use gpui::{Context, EntityId, Task, Window};
use readest_core::reader::{Aloud, Heard};
#[cfg(any(target_os = "android", target_os = "ios"))]
use crate::media_phone as souvlaki;
use souvlaki::{MediaControlEvent as Key, MediaControls, MediaMetadata, MediaPlayback, MediaPosition, PlatformConfig, SeekDirection};
use std::{cell::RefCell, time::Duration};

/// There is one for the whole app: the window that began to read last has it.
struct Media {
    of: EntityId,
    controls: MediaControls,
    title: String,
    artist: String,
    album: String,
    cover: Option<String>,
    /// The chapter it was told of last.
    label: Option<String>,
    line: usize,
    seconds: f32,
    /// How far it was when the system was told last.
    told: f32,
    playing: bool,
    _keys: Task<()>,
}

thread_local! {
    static MEDIA: RefCell<Option<Media>> = const { RefCell::new(None) };
}

fn after(seconds: f32) -> Duration {
    Duration::from_secs_f32(seconds.max(0.))
}

impl Readest {
    /// Tells the system what is read now, or that nothing is.
    pub fn show_media(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.as_playing(|this| this.show_media_of(window, cx));
    }

    fn show_media_of(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        MEDIA.with_borrow_mut(|media| {
            let Some(heard) = self.listens() else {
                if self.audiobook.is_none() && media.as_ref().is_some_and(|m| m.of == me) {
                    *media = None;
                }
                return;
            };
            let begins = self.reader.as_ref().is_some_and(|r| r.listening.begins);
            if begins {
                *media = None; // Its name on the bus has to be free first.
                *media = self.reader.as_ref().and_then(|r| self.new_media(&r.book, window, cx));
            }
            if let Some(m) = media.as_mut().filter(|m| m.of == me) {
                self.tell_media(m, heard, begins);
            }
        });
    }

    /// The same for an audiobook: its chapter, and how far that is in the whole.
    pub fn show_audiobook_media(&mut self, begins: bool, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity_id();
        MEDIA.with_borrow_mut(|media| {
            let Some(a) = &self.audiobook else { return };
            if begins {
                *media = None;
                *media = self.new_media(&a.book, window, cx);
            }
            let Some(m) = media.as_mut().filter(|m| m.of == me) else { return };
            let (h, label) = (&a.heard, a.label());
            let (at, all) = (h.at / a.rate, h.all / a.rate);
            if begins || m.label.as_ref() != Some(&label) || (all - m.seconds).abs() >= 1. {
                let (book, author) = (&a.book.title, &a.book.author);
                let named = label.is_empty() || label == *book;
                let title = if label.is_empty() { book.clone() } else { label.clone() };
                let artist = if named { author.clone() } else { [&**book, author].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ") };
                (m.seconds, m.label) = (all, Some(label));
                let _ = m.controls.set_metadata(MediaMetadata { title: Some(&title), artist: Some(&artist), album: Some(book), cover_url: m.cover.as_deref(), duration: Some(after(all)) });
                m.line = usize::MAX;
            }
            // Told again every fifteen seconds, and when it jumped.
            let jumped = (at - m.told).abs() >= 15. || at < m.told;
            if m.line != h.line || m.playing != h.playing || jumped {
                (m.line, m.playing, m.told) = (h.line, h.playing, at);
                let progress = Some(MediaPosition(after(at.min(all))));
                let _ = m.controls.set_playback(if h.playing { MediaPlayback::Playing { progress } } else { MediaPlayback::Paused { progress } });
            }
        });
    }

    fn new_media(&self, book: &readest_core::library::Book, window: &mut Window, cx: &mut Context<Self>) -> Option<Media> {
        let (sender, mut keys) = mpsc::unbounded();
        let mut controls = MediaControls::new(PlatformConfig { display_name: "Readest", dbus_name: "readest", hwnd: handle(window) }).map_err(|e| eprintln!("No media controls: {e:?}")).ok()?;
        controls.attach(move |key| drop(sender.unbounded_send(key))).map_err(|e| eprintln!("No media keys: {e:?}")).ok()?;
        let keys = cx.spawn(async move |this, cx| {
            while let Some(key) = keys.next().await {
                let _ = this.update(cx, |this, cx| this.media_pressed(key, cx));
            }
        });
        let cover = self.shelf.covers.get(&book.hash).map(|p| if cfg!(windows) { format!("file://{}", p.display()) } else if cfg!(target_os = "android") { p.display().to_string() } else { file_url(&p) });
        Some(Media {
            of: cx.entity_id(), controls, title: book.title.clone(), artist: book.author.clone(), album: book.title.clone(), cover, label: None, told: 0.,
            line: usize::MAX, seconds: 0., playing: false, _keys: keys,
        })
    }

    fn tell_media(&self, m: &mut Media, heard: &Heard, begins: bool) {
        let Some(r) = &self.reader else { return };
        let label = r.page.as_ref().map(|p| r.chapter(p.contents)).filter(|l| !l.is_empty()).or(m.label.clone()).unwrap_or_default();
        let (book, author) = (&r.book.title, &r.book.author);
        // As the reader's speed has it: seconds on the clock.
        let rate = self.settings.tts_rate.max(0.1);
        let (at, all) = (heard.at / rate, heard.all / rate);
        let moved = m.line != heard.line;
        let mut anew = begins || (all - m.seconds).abs() >= 1.;
        if moved || begins {
            let (new, said) = match &*self.settings.tts_media_metadata {
                "chapter" => {
                    let names_book = label.is_empty() || label == *book;
                    let by = if names_book { author.clone() } else { [&**book, author].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ") };
                    (m.label.as_ref() != Some(&label), (if label.is_empty() { book.clone() } else { label.clone() }, by, book.clone()))
                }
                often => (often == "sentence" || heard.opens, (heard.lines[heard.line].clone(), if label.is_empty() { book.clone() } else { label.clone() }, author.clone())),
            };
            if new {
                ((m.title, m.artist, m.album), anew) = (said, true);
            }
            m.label = Some(label);
        }
        if anew {
            m.seconds = all;
            let text = |s: &str| (!s.is_empty()).then(|| s.to_owned());
            let (title, artist, album) = (text(&m.title), text(&m.artist), text(&m.album));
            let _ = m.controls.set_metadata(MediaMetadata { title: title.as_deref(), artist: artist.as_deref(), album: album.as_deref(), cover_url: m.cover.as_deref(), duration: Some(after(all)) });
        }
        if anew || moved || m.playing != heard.playing {
            (m.line, m.playing) = (heard.line, heard.playing);
            let progress = Some(MediaPosition(after(at.min(all))));
            let _ = m.controls.set_playback(if heard.playing { MediaPlayback::Playing { progress } } else { MediaPlayback::Paused { progress } });
        }
    }

    /// Nothing plays any more.
    pub fn hide_media(&self, cx: &mut Context<Self>) {
        MEDIA.with_borrow_mut(|media| drop(media.take_if(|m| m.of == cx.entity_id())));
    }

    pub fn media_pressed(&mut self, key: Key, cx: &mut Context<Self>) {
        if self.audiobook.is_some() { self.audiobook_key(key, cx) } else { self.media_key(key) }
    }

    pub fn media_key(&mut self, key: Key) {
        self.as_playing(|this| this.media_key_of(key));
    }

    fn media_key_of(&mut self, key: Key) {
        let Some(playing) = self.listens().map(|h| h.playing) else { return };
        let step = |on, sentence| Aloud::Step { on, sentence };
        self.aloud(match key {
            Key::Play if !playing => Aloud::Toggle,
            Key::Pause | Key::Stop if playing => Aloud::Toggle,
            Key::Toggle => Aloud::Toggle,
            Key::Next => step(true, false),
            Key::Previous => step(false, false),
            Key::Seek(way) | Key::SeekBy(way, _) => step(matches!(way, SeekDirection::Forward), true),
            Key::SetPosition(MediaPosition(to)) => Aloud::Seek(to.as_secs_f32() * self.settings.tts_rate),
            _ => return,
        });
    }
}

/// `file:///home/me/A%20book/cover.png`
fn file_url(path: &std::path::Path) -> String {
    let safe = |b: &u8| b.is_ascii_alphanumeric() || b"/-_.~".contains(b);
    let path: String = path.to_string_lossy().bytes().map(|b| if safe(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
    format!("file://{path}")
}

#[cfg(windows)]
fn handle(window: &Window) -> Option<*mut std::ffi::c_void> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).ok()?.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get() as *mut _),
        _ => None,
    }
}

#[cfg(not(windows))]
fn handle(_: &Window) -> Option<*mut std::ffi::c_void> {
    None
}
