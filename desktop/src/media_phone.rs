//! The phone's media controls, in the words of `souvlaki`, which has them for the other systems. `VoiceService.java` does the rest.

#![allow(unused)] // What only others say or ask.

use crate::device::ask;
use std::time::Duration;

pub struct PlatformConfig<'a> {
    pub display_name: &'a str,
    pub dbus_name: &'a str,
    pub hwnd: Option<*mut std::ffi::c_void>,
}

pub struct MediaMetadata<'a> {
    pub title: Option<&'a str>,
    pub artist: Option<&'a str>,
    pub album: Option<&'a str>,
    pub cover_url: Option<&'a str>,
    pub duration: Option<Duration>,
}

pub struct MediaPosition(pub Duration);

pub enum MediaPlayback {
    Playing { progress: Option<MediaPosition> },
    Paused { progress: Option<MediaPosition> },
}

pub enum SeekDirection {
    Forward,
    Backward,
}

pub enum MediaControlEvent {
    Play,
    Pause,
    Stop,
    Toggle,
    Next,
    Previous,
    Seek(SeekDirection),
    SeekBy(SeekDirection, Duration),
    SetPosition(MediaPosition),
}

impl MediaControlEvent {
    /// As the service says it.
    pub fn read(key: &str) -> Option<Self> {
        Some(match key {
            "play" => Self::Play,
            "pause" => Self::Pause,
            "next" => Self::Next,
            "previous" => Self::Previous,
            _ => Self::SetPosition(MediaPosition(Duration::from_millis(key.strip_prefix("to ")?.parse().ok()?))),
        })
    }
}

pub struct MediaControls;

impl MediaControls {
    pub fn new(_: PlatformConfig) -> Result<Self, String> {
        #[cfg(target_os = "ios")]
        return Err("iOS lock-screen controls are not available".into());
        #[cfg(target_os = "android")]
        Ok(Self)
    }

    /// Its keys come with all else that the phone says.
    pub fn attach(&mut self, _: impl Fn(MediaControlEvent)) -> Result<(), String> {
        Ok(())
    }

    pub fn set_metadata(&mut self, m: MediaMetadata) -> Result<(), String> {
        let line = |s: Option<&str>| s.unwrap_or_default().replace('\n', " ");
        let cover = line(m.cover_url);
        ask("says", &[line(m.title), line(m.artist), line(m.album), cover, m.duration.unwrap_or_default().as_millis().to_string()].join("\n"));
        Ok(())
    }

    pub fn set_playback(&mut self, p: MediaPlayback) -> Result<(), String> {
        let (plays, at) = match p {
            MediaPlayback::Playing { progress } => (1, progress),
            MediaPlayback::Paused { progress } => (0, progress),
        };
        ask("plays", &format!("{plays} {}", at.map_or(0, |p| p.0.as_millis())));
        Ok(())
    }
}

impl Drop for MediaControls {
    fn drop(&mut self) {
        ask("ends", "");
    }
}
