//! Wi-Fi / Bluetooth quick toggles: they open (and close) the Windows quick settings
//! flyouts, like the buttons in the Windows 11 quick settings, and show the real radio state
//! read through `Windows.Devices.Radios`.
//!
//! WinRT calls block, so radio reads run on a short-lived worker thread; the UI only reads
//! the cached [`RadioStates`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RadioKind {
    Wifi,
    Bluetooth,
}

/// `None` = no such radio on this machine (or not read yet).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RadioStates {
    pub wifi: Option<bool>,
    pub bluetooth: Option<bool>,
    /// Last read failure.
    pub error: Option<String>,
}

impl RadioStates {
    pub fn get(&self, kind: RadioKind) -> Option<bool> {
        match kind {
            RadioKind::Wifi => self.wifi,
            RadioKind::Bluetooth => self.bluetooth,
        }
    }

    #[cfg(test)]
    fn set(&mut self, kind: RadioKind, on: bool) {
        match kind {
            RadioKind::Wifi => self.wifi = Some(on),
            RadioKind::Bluetooth => self.bluetooth = Some(on),
        }
    }
}

const POLL_EVERY: Duration = Duration::from_secs(3);

pub struct Radios {
    state: Arc<Mutex<RadioStates>>,
    busy: Arc<AtomicBool>,
    last_poll: Option<Instant>,
}

impl Default for Radios {
    fn default() -> Self {
        Self::new()
    }
}

impl Radios {
    pub fn new() -> Self {
        Self {
            state: Arc::new(Mutex::new(RadioStates::default())),
            busy: Arc::new(AtomicBool::new(false)),
            last_poll: None,
        }
    }

    pub fn states(&self) -> RadioStates {
        self.state.lock().map(|s| s.clone()).unwrap_or_default()
    }

    /// Re-reads the radios at most every few seconds (call while the toggles are visible,
    /// so changes made from Windows itself show up too).
    pub fn poll(&mut self) {
        let now = Instant::now();
        if self
            .last_poll
            .is_some_and(|t| now.duration_since(t) < POLL_EVERY)
        {
            return;
        }
        self.last_poll = Some(now);
        self.spawn();
    }

    fn spawn(&self) {
        if self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let state = Arc::clone(&self.state);
        let busy = Arc::clone(&self.busy);
        let _ = std::thread::Builder::new()
            .name("dd-radios".into())
            .spawn(move || {
                let fresh = imp::read_radios().unwrap_or_else(|e| RadioStates {
                    error: Some(e),
                    ..Default::default()
                });
                if let Ok(mut s) = state.lock() {
                    *s = fresh;
                }
                busy.store(false, Ordering::Release);
            });
    }
}

/// Windows quick settings page a toggle opens.
pub fn flyout_uri(kind: RadioKind) -> &'static str {
    match kind {
        // Wi-Fi network list page of the quick settings flyout.
        RadioKind::Wifi => "ms-availablenetworks:",
        // Bluetooth device list page of the quick settings flyout (Windows 11).
        RadioKind::Bluetooth => "ms-actioncenter:controlcenter/bluetooth",
    }
}

/// The flyout closes itself as soon as anything else is clicked, so by the time a toggle's
/// click lands it is already gone. A click within this long after the flyout was last seen
/// counts as "close it" and must not open it again.
const CLOSE_GRACE: Duration = Duration::from_millis(700);

/// Open/close state of the quick settings flyout opened by a toggle.
#[derive(Default)]
pub struct QuickFlyout {
    open: Option<RadioKind>,
    last_seen: Option<Instant>,
}

impl QuickFlyout {
    /// Call every frame while the toggles are on screen.
    pub fn track(&mut self) {
        if self.open.is_some() && imp::flyout_in_front() {
            self.last_seen = Some(Instant::now());
        }
    }

    /// Kind whose flyout is open (for the button highlight).
    pub fn is_open(&self, kind: RadioKind) -> bool {
        self.open == Some(kind) && self.last_seen.is_some_and(|t| t.elapsed() < CLOSE_GRACE)
    }

    /// Whether any toggle's flyout is (or is about to be) open.
    pub fn any_open(&self) -> bool {
        self.open.is_some_and(|k| self.is_open(k))
    }

    /// Toggle button clicked: open its flyout, or treat it as closing the open one.
    pub fn toggle(&mut self, kind: RadioKind) {
        let was_open = self.is_open(kind);
        if was_open {
            self.open = None;
            self.last_seen = None;
            return;
        }
        self.open = Some(kind);
        // Give the flyout a moment to come up before `track` must see it.
        self.last_seen = Some(Instant::now() + Duration::from_millis(800));
        let uri = flyout_uri(kind);
        if !crate::shells::launcher::shell_execute_open(uri) {
            let _ = std::process::Command::new("cmd")
                .args(["/C", "start", "", uri])
                .spawn();
        }
    }
}

#[cfg(windows)]
mod imp {
    use super::RadioStates;
    use windows::Devices::Radios::{Radio, RadioKind as WinKind, RadioState};

    pub fn read_radios() -> Result<RadioStates, String> {
        let radios = Radio::GetRadiosAsync()
            .and_then(|op| op.get())
            .map_err(|e| e.message().to_string())?;
        let mut out = RadioStates::default();
        for r in radios {
            let (Ok(kind), Ok(state)) = (r.Kind(), r.State()) else {
                continue;
            };
            let on = state == RadioState::On;
            // Several adapters of one kind: "on" if any of them is.
            if kind == WinKind::WiFi {
                out.wifi = Some(out.wifi.unwrap_or(false) || on);
            } else if kind == WinKind::Bluetooth {
                out.bluetooth = Some(out.bluetooth.unwrap_or(false) || on);
            }
        }
        Ok(out)
    }

    /// True when the foreground window belongs to the Windows shell host that draws the
    /// quick settings flyout.
    pub fn flyout_in_front() -> bool {
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };
        let mut pid = 0u32;
        unsafe {
            let h = GetForegroundWindow();
            if h.0.is_null() {
                return false;
            }
            GetWindowThreadProcessId(h, Some(&mut pid));
        }
        crate::shells::sys::process_exe_path(pid)
            .and_then(|p| p.file_stem().map(|s| s.to_string_lossy().to_lowercase()))
            .is_some_and(|n| n == "shellexperiencehost" || n == "shellhost")
    }
}

#[cfg(not(windows))]
mod imp {
    use super::RadioStates;
    pub fn read_radios() -> Result<RadioStates, String> {
        Ok(RadioStates::default())
    }
    pub fn flyout_in_front() -> bool {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn states_set_and_get_per_kind() {
        let mut s = RadioStates::default();
        assert_eq!(s.get(RadioKind::Wifi), None);
        s.set(RadioKind::Bluetooth, true);
        assert_eq!(s.get(RadioKind::Bluetooth), Some(true));
        assert_eq!(s.get(RadioKind::Wifi), None);
        s.set(RadioKind::Wifi, false);
        assert_eq!(s.get(RadioKind::Wifi), Some(false));
    }
}
