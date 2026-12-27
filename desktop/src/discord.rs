//! What is read, for the reader's friends on Discord (Readest's discord_rpc.rs): told to the Discord on the same computer, by the
//! pipe it listens on. Only the title and author, never the cover, which would have to be on a server for that.

use serde_json::{Value, json};
use std::{io::{Read, Result, Write}, process, sync::{OnceLock, mpsc::{self, RecvTimeoutError, Sender}}, time::Duration};

/// Readest's own there.
const APP: &str = "1462683110612144348";

/// The title, the author, and since when it is open, in seconds.
pub type Reads = (String, String, u64);

#[cfg(unix)]
type Pipe = std::os::unix::net::UnixStream;
#[cfg(not(unix))]
type Pipe = std::fs::File;

#[cfg(unix)]
fn open() -> Option<Pipe> {
    let dirs = ["XDG_RUNTIME_DIR", "TMPDIR", "TMP", "TEMP"].iter().filter_map(std::env::var_os).chain(["/tmp".into()]);
    // As Flatpak and Snap have it, too.
    let all = dirs.flat_map(|d| ["", "app/com.discordapp.Discord", "snap.discord"].map(|s| std::path::Path::new(&d).join(s)));
    let pipe = all.flat_map(|d| (0..10).map(move |i| d.join(format!("discord-ipc-{i}")))).find_map(|p| Pipe::connect(p).ok())?;
    let _ = (pipe.set_read_timeout(Some(Duration::from_secs(3))), pipe.set_write_timeout(Some(Duration::from_secs(3))));
    Some(pipe)
}

#[cfg(not(unix))]
fn open() -> Option<Pipe> {
    (0..10).find_map(|i| std::fs::OpenOptions::new().read(true).write(true).open(format!(r"\\?\pipe\discord-ipc-{i}")).ok())
}

/// Says something, and hears what it answers, which it always does.
fn say(pipe: &mut (impl Read + Write), op: u32, what: &Value) -> Result<()> {
    let text = what.to_string();
    pipe.write_all(&[&op.to_le_bytes()[..], &(text.len() as u32).to_le_bytes(), text.as_bytes()].concat())?;
    let mut head = [0; 8];
    pipe.read_exact(&mut head)?;
    let long = u32::from_le_bytes(head[4..].try_into().expect("four")).min(1 << 20);
    pipe.read_exact(&mut vec![0; long as usize])
}

fn activity(reads: Option<&Reads>) -> Value {
    let cut = |text: &str| if text.chars().count() > 128 { text.chars().take(125).collect::<String>() + "..." } else { text.to_owned() };
    let what = reads.map(|(title, author, since)| {
        let mut what = json!({
            "details": cut(title), "timestamps": { "start": since }, "assets": { "large_image": "book_icon", "large_text": cut(title) },
            "buttons": [{ "label": "Read on Readest", "url": "https://web.readest.com" }],
        });
        if !author.is_empty() {
            what["state"] = format!("by {}", cut(author)).into();
        }
        what
    });
    json!({ "cmd": "SET_ACTIVITY", "args": { "pid": process::id(), "activity": what }, "nonce": uuid::Uuid::new_v4().to_string() })
}

/// Tells it what is read, from now on until something else is; None for nothing.
fn show(reads: Option<Reads>) {
    static TOLD: OnceLock<Sender<Option<Reads>>> = OnceLock::new();
    if reads.is_some() || TOLD.get().is_some() {
        let _ = TOLD.get_or_init(start).send(reads);
    }
}

impl crate::Readest {
    /// Shows the open book, if the reader wants that.
    pub fn show_reading(&self) {
        let r = self.reader.as_ref().filter(|_| self.settings.discord_rich_presence_enabled);
        show(r.map(|r| (r.book.title.clone(), r.book.author.clone(), readest_core::library::now() / 1000)));
    }
}

fn start() -> Sender<Option<Reads>> {
    let (sender, told) = mpsc::channel::<Option<Reads>>();
    std::thread::spawn(move || {
        let (mut pipe, mut reads) = (None::<Pipe>, None);
        loop {
            // Again every now and then: Discord may be started later.
            match told.recv_timeout(Duration::from_secs(if reads.is_some() { 15 } else { 3600 })) {
                Ok(new) => reads = new,
                Err(RecvTimeoutError::Timeout) if reads.is_none() => continue,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            if pipe.is_none() && reads.is_some() {
                pipe = open().and_then(|mut p| say(&mut p, 0, &json!({ "v": 1, "client_id": APP })).ok().map(|()| p));
            }
            if let Some(p) = &mut pipe && (say(p, 1, &activity(reads.as_ref())).is_err() || reads.is_none()) {
                pipe = None;
            }
        }
    });
    sender
}

#[test]
fn it_is_said_as_discord_wants_it() {
    struct There(Vec<u8>, std::io::Cursor<Vec<u8>>);
    impl Read for There { fn read(&mut self, to: &mut [u8]) -> Result<usize> { self.1.read(to) } }
    impl Write for There { fn write(&mut self, b: &[u8]) -> Result<usize> { self.0.write(b) } fn flush(&mut self) -> Result<()> { Ok(()) } }
    let mut there = There(Vec::new(), std::io::Cursor::new([&1u32.to_le_bytes()[..], &2u32.to_le_bytes(), b"{}"].concat()));
    say(&mut there, 1, &activity(Some(&("é".repeat(200), "A".into(), 5)))).unwrap();
    let sent: Value = serde_json::from_slice(&there.0[8..]).unwrap();
    assert_eq!((there.0[0], there.0[4] as usize + ((there.0[5] as usize) << 8)), (1, there.0.len() - 8));
    let what = &sent["args"]["activity"];
    assert_eq!((what["details"].as_str().unwrap().chars().count(), &what["state"], &what["timestamps"]["start"]), (128, &json!("by A"), &json!(5)));
    assert!(activity(None)["args"]["activity"].is_null());
}
