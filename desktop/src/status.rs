//! What the footer says of the device: the time and the battery. And what keeps its screen on.

/// The time as the reader has it: 09:05, or 09:05 AM.
pub fn clock(whole_day: bool) -> String {
    jiff::Zoned::now().strftime(if whole_day { "%H:%M" } else { "%I:%M %p" }).to_string()
}

/// How full the battery is, in percent. None where there is no battery.
#[cfg(target_os = "linux")]
pub fn battery() -> Option<u32> {
    let read = |path: std::path::PathBuf| std::fs::read_to_string(path).ok().map(|s| s.trim().to_owned());
    let batteries = std::fs::read_dir("/sys/class/power_supply").ok()?.flatten().map(|e| e.path());
    // Not the one of a mouse or a headset.
    let own = batteries.filter(|p| read(p.join("type")).as_deref() == Some("Battery") && read(p.join("scope")).as_deref() != Some("Device"));
    own.filter_map(|p| read(p.join("capacity"))?.parse::<u32>().ok()).next().map(|c| c.min(100))
}

#[cfg(windows)]
pub fn battery() -> Option<u32> {
    // SYSTEM_POWER_STATUS: 12 bytes, the percentage in the third, 255 when unknown.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetSystemPowerStatus(status: *mut [u32; 3]) -> i32;
    }
    let mut status = [0u32; 3];
    let known = unsafe { GetSystemPowerStatus(&mut status) } != 0;
    let percent = status[0].to_le_bytes()[2];
    (known && percent <= 100).then_some(percent.into())
}

/// Asked for once a minute, as a program has to say it.
#[cfg(target_os = "macos")]
pub fn battery() -> Option<u32> {
    use std::{cell::Cell, process::Command, time::{Duration, Instant}};
    thread_local! {
        static SAID: Cell<Option<(Instant, Option<u32>)>> = const { Cell::new(None) };
    }
    if let Some((_, percent)) = SAID.get().filter(|s| s.0.elapsed() < Duration::from_secs(60)) {
        return percent;
    }
    let said = Command::new("pmset").args(["-g", "batt"]).output().map(|o| String::from_utf8_lossy(&o.stdout).into_owned()).unwrap_or_default();
    let percent = said.split_once('%').and_then(|(before, _)| before.rsplit(|c: char| !c.is_ascii_digit()).next()?.parse().ok());
    SAID.set(Some((Instant::now(), percent)));
    percent
}

#[cfg(target_os = "android")]
pub fn battery() -> Option<u32> {
    // It is asked for with each drawing of a page, and takes the phone a part of a frame.
    thread_local! {
        static SAID: std::cell::Cell<Option<(std::time::Instant, Option<u32>)>> = const { std::cell::Cell::new(None) };
    }
    if let Some((_, percent)) = SAID.get().filter(|s| s.0.elapsed().as_secs() < 60) {
        return percent;
    }
    let percent = crate::device::ask("battery", "").parse().ok().filter(|p| *p <= 100);
    SAID.set(Some((std::time::Instant::now(), percent)));
    percent
}

/// The screen stays on while there is one of these.
pub struct Awake {
    /// The desktop lets go of the screen when this ends.
    #[cfg(target_os = "linux")]
    _bus: zbus::blocking::Connection,
    /// The Mac's own program for that, which ends with this app at the latest.
    #[cfg(target_os = "macos")]
    keeps: std::process::Child,
}

impl Awake {
    #[cfg(target_os = "linux")]
    pub fn new() -> Result<Self, String> {
        let ask = || {
            let bus = zbus::blocking::Connection::session()?;
            bus.call_method(Some("org.freedesktop.ScreenSaver"), "/org/freedesktop/ScreenSaver", Some("org.freedesktop.ScreenSaver"), "Inhibit", &("Readest", "Reading"))?;
            Ok::<_, zbus::Error>(Self { _bus: bus })
        };
        ask().map_err(|e| format!("Can't keep the screen awake: {e}"))
    }

    #[cfg(target_os = "macos")]
    pub fn new() -> Result<Self, String> {
        let keeps = std::process::Command::new("caffeinate").args(["-d", "-i", "-w", &std::process::id().to_string()]).spawn();
        Ok(Self { keeps: keeps.map_err(|e| format!("Can't keep the screen awake: {e}"))? })
    }

    #[cfg(target_os = "android")]
    pub fn new() -> Result<Self, String> {
        crate::device::want("awake", "1");
        Ok(Self {})
    }

    #[cfg(windows)]
    pub fn new() -> Result<Self, String> {
        execution_state(0x8000_0003); // ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
        Ok(Self {})
    }
}

#[cfg(target_os = "macos")]
impl Drop for Awake {
    fn drop(&mut self) {
        let _ = self.keeps.kill();
        let _ = self.keeps.wait();
    }
}

#[cfg(target_os = "android")]
impl Drop for Awake {
    fn drop(&mut self) {
        crate::device::want("awake", "0");
    }
}

#[cfg(windows)]
impl Drop for Awake {
    fn drop(&mut self) {
        execution_state(0x8000_0000);
    }
}

/// Holds for the thread that calls it, which is the app's own.
#[cfg(windows)]
fn execution_state(flags: u32) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }
    unsafe { SetThreadExecutionState(flags) };
}

#[cfg(target_os = "ios")]
unsafe extern "C" {
    fn readest_battery() -> i32;
    fn readest_awake(enabled: bool);
}

#[cfg(target_os = "ios")]
pub fn battery() -> Option<u32> {
    u32::try_from(unsafe { readest_battery() }).ok().filter(|v| *v <= 100)
}

#[cfg(target_os = "ios")]
impl Awake {
    pub fn new() -> Result<Self, String> {
        unsafe { readest_awake(true) };
        Ok(Self {})
    }
}

#[cfg(target_os = "ios")]
impl Drop for Awake {
    fn drop(&mut self) {
        unsafe { readest_awake(false) };
    }
}
