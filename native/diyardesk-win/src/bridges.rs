use chrono::{Local, Timelike};
use serde_json::json;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

use windows::core::PCWSTR;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Win32::Foundation::{CloseHandle, FILETIME};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ,
};
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::Threading::{GetCurrentProcess, GetSystemTimes};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    keybd_event, KEYEVENTF_KEYUP, VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK,
};

fn to_wide(s: &str) -> Vec<u16> {
    OsStr::new(s).encode_wide().chain(Some(0)).collect()
}

pub fn current_process_ram_mb() -> f64 {
    unsafe {
        let mut pmc = PROCESS_MEMORY_COUNTERS {
            cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
            ..Default::default()
        };
        if K32GetProcessMemoryInfo(
            GetCurrentProcess(),
            &mut pmc,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
        .as_bool()
        {
            (pmc.WorkingSetSize as f64) / (1024.0 * 1024.0)
        } else {
            0.0
        }
    }
}

/// Core Audio output peak meter + CPU/RAM/Battery telemetry bridge.
pub struct SystemBridge {
    meter: Option<IAudioMeterInformation>,
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
}

impl SystemBridge {
    pub fn new() -> Self {
        let mut s = Self {
            meter: None,
            prev_idle: 0,
            prev_kernel: 0,
            prev_user: 0,
        };
        s.init_audio_meter();
        let _ = s.sample_cpu_percent();
        s
    }

    fn init_audio_meter(&mut self) {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let enumerator: Result<IMMDeviceEnumerator, _> =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL);
            if let Ok(en) = enumerator {
                if let Ok(dev) = en.GetDefaultAudioEndpoint(eRender, eConsole) {
                    if let Ok(meter) = dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) {
                        self.meter = Some(meter);
                    }
                }
            }
        }
    }

    pub fn sample_audio_peak(&mut self) -> f32 {
        if self.meter.is_none() {
            self.init_audio_meter();
        }
        if let Some(ref m) = self.meter {
            unsafe {
                match m.GetPeakValue() {
                    Ok(v) => return v.clamp(0.0, 1.0),
                    Err(_) => {
                        // Audio device may have changed; re-acquire on next call.
                        self.meter = None;
                    }
                }
            }
        }
        0.0
    }

    pub fn audio_level_json(&mut self) -> String {
        let peak = self.sample_audio_peak();
        json!({ "t": "audioLevel", "peak": peak }).to_string()
    }

    fn sample_cpu_percent(&mut self) -> f32 {
        unsafe {
            let mut idle = FILETIME::default();
            let mut kernel = FILETIME::default();
            let mut user = FILETIME::default();
            if GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).is_err() {
                return 0.0;
            }
            let ft = |f: FILETIME| ((f.dwHighDateTime as u64) << 32) | (f.dwLowDateTime as u64);
            let i = ft(idle);
            let k = ft(kernel);
            let u = ft(user);
            let di = i.saturating_sub(self.prev_idle);
            let dk = k.saturating_sub(self.prev_kernel);
            let du = u.saturating_sub(self.prev_user);
            self.prev_idle = i;
            self.prev_kernel = k;
            self.prev_user = u;
            let total = dk.saturating_add(du);
            if total == 0 {
                return 0.0;
            }
            let busy = total.saturating_sub(di);
            ((busy as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as f32
        }
    }

    pub fn sample_stats_json(&mut self) -> String {
        let cpu = self.sample_cpu_percent();
        let mut ram_pct = 0.0f32;
        unsafe {
            let mut mem = MEMORYSTATUSEX {
                dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
                ..Default::default()
            };
            if GlobalMemoryStatusEx(&mut mem).is_ok() {
                ram_pct = mem.dwMemoryLoad as f32;
            }
        }
        let mut batt = -1i32;
        let mut charging = false;
        unsafe {
            let mut sps = SYSTEM_POWER_STATUS::default();
            if GetSystemPowerStatus(&mut sps).is_ok() {
                if sps.BatteryLifePercent <= 100 {
                    batt = sps.BatteryLifePercent as i32;
                }
                charging = sps.ACLineStatus == 1;
            }
        }
        json!({
            "t": "systemStats",
            "cpu": (cpu * 10.0).round() / 10.0,
            "ram": ram_pct,
            "battery": batt,
            "charging": charging,
        })
        .to_string()
    }
}

impl Default for SystemBridge {
    fn default() -> Self {
        Self::new()
    }
}

/// WinRT GlobalSystemMediaTransportControls bridge + media key control.
pub struct MediaBridge {
    manager: Option<GlobalSystemMediaTransportControlsSessionManager>,
}

impl MediaBridge {
    pub fn new() -> Self {
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .ok()
            .and_then(|op| op.get().ok());
        Self { manager }
    }

    pub fn poll_state_json(&mut self) -> Option<String> {
        if self.manager.is_none() {
            self.manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .ok()
                .and_then(|op| op.get().ok());
        }
        let mgr = self.manager.as_ref()?;
        let session = mgr.GetCurrentSession().ok()?;
        let playing = session
            .GetPlaybackInfo()
            .ok()
            .and_then(|i| i.PlaybackStatus().ok())
            .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
            .unwrap_or(false);
        let props = session
            .TryGetMediaPropertiesAsync()
            .ok()
            .and_then(|op| op.get().ok());
        let (title, artist, album) = if let Some(p) = props {
            (
                p.Title().map(|s| s.to_string()).unwrap_or_default(),
                p.Artist().map(|s| s.to_string()).unwrap_or_default(),
                p.AlbumTitle().map(|s| s.to_string()).unwrap_or_default(),
            )
        } else {
            (String::new(), String::new(), String::new())
        };
        Some(
            json!({
                "t": "mediaState",
                "playing": playing,
                "title": title,
                "artist": artist,
                "album": album,
            })
            .to_string(),
        )
    }

    pub fn send_media_command(action: &str) {
        let vk = match action {
            "playPause" | "toggle" => VK_MEDIA_PLAY_PAUSE.0 as u8,
            "next" => VK_MEDIA_NEXT_TRACK.0 as u8,
            "prev" | "previous" => VK_MEDIA_PREV_TRACK.0 as u8,
            _ => return,
        };
        unsafe {
            keybd_event(vk, 0, Default::default(), 0);
            keybd_event(vk, 0, KEYEVENTF_KEYUP, 0);
        }
    }
}

impl Default for MediaBridge {
    fn default() -> Self {
        Self::new()
    }
}

/// Detects Windows Dark/Light theme and computes local solar elevation for Solar Sync.
pub fn is_windows_dark_mode() -> bool {
    unsafe {
        let sub = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize");
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(sub.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        )
        .is_err()
        {
            return true;
        }
        let name = to_wide("AppsUseLightTheme");
        let mut val: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let ok = RegQueryValueExW(
            hkey,
            PCWSTR(name.as_ptr()),
            None,
            None,
            Some(&mut val as *mut _ as *mut u8),
            Some(&mut size),
        )
        .is_ok();
        let _ = RegCloseKey(hkey);
        if ok {
            val == 0
        } else {
            true
        }
    }
}

pub fn environment_json(solar_sync: bool) -> String {
    let now = Local::now();
    let hour = now.hour() as f64 + (now.minute() as f64) / 60.0;
    // Smooth solar day curve peaking at 13:00 (0 = midnight, 1 = midday)
    let solar = (0.5 - 0.5 * ((hour - 1.0) / 24.0 * std::f64::consts::TAU).cos()).clamp(0.0, 1.0);
    let dark = if solar_sync {
        !(6.5..19.5).contains(&hour)
    } else {
        is_windows_dark_mode()
    };
    json!({
        "t": "env",
        "dark": dark,
        "hour": (hour * 100.0).round() / 100.0,
        "solar": (solar * 1000.0).round() / 1000.0,
        "solarSync": solar_sync,
    })
    .to_string()
}

pub fn smart_day_theme(hour: u32) -> &'static str {
    match hour {
        6..=10 => "meadow",
        11..=16 => "papercut",
        17..=20 => "istanbul",
        _ => "aurora",
    }
}

/// Checks active mic/webcam ConsentStore capture or user-listed focus apps (OBS/Zoom/Teams/Discord/etc.).
pub fn check_focus_rule(apps_csv: &str) -> Option<String> {
    if is_consent_device_in_use("webcam") {
        return Some("webcam".to_string());
    }
    if is_consent_device_in_use("microphone") {
        return Some("microphone".to_string());
    }
    let targets: Vec<String> = apps_csv
        .split([',', ';', '\n'])
        .map(|s| s.trim().trim_end_matches(".exe").to_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if targets.is_empty() {
        return None;
    }
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return None;
        };
        let mut pe = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut hit = None;
        if Process32FirstW(snap, &mut pe).is_ok() {
            loop {
                let end = pe
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(pe.szExeFile.len());
                let exe = String::from_utf16_lossy(&pe.szExeFile[..end])
                    .trim_end_matches(".exe")
                    .to_lowercase();
                if targets.contains(&exe) {
                    hit = Some(exe);
                    break;
                }
                if Process32NextW(snap, &mut pe).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        hit
    }
}

fn is_consent_device_in_use(device: &str) -> bool {
    let base = format!(
        r"SOFTWARE\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\{}",
        device
    );
    let subpaths = [base.clone(), format!(r"{}\NonPackaged", base)];
    for path in &subpaths {
        unsafe {
            let wpath = to_wide(path);
            let mut hroot = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(wpath.as_ptr()),
                0,
                KEY_READ,
                &mut hroot,
            )
            .is_err()
            {
                continue;
            }
            let mut idx = 0u32;
            let mut name_buf = [0u16; 260];
            loop {
                let mut len = name_buf.len() as u32;
                if RegEnumKeyExW(
                    hroot,
                    idx,
                    windows::core::PWSTR(name_buf.as_mut_ptr()),
                    &mut len,
                    None,
                    windows::core::PWSTR::null(),
                    None,
                    None,
                )
                .is_err()
                {
                    break;
                }
                idx += 1;
                let sub_name = String::from_utf16_lossy(&name_buf[..len as usize]);
                if sub_name.eq_ignore_ascii_case("NonPackaged") {
                    continue;
                }
                let child_path = format!(r"{}\{}", path, sub_name);
                let wchild = to_wide(&child_path);
                let mut hchild = HKEY::default();
                if RegOpenKeyExW(
                    HKEY_CURRENT_USER,
                    PCWSTR(wchild.as_ptr()),
                    0,
                    KEY_READ,
                    &mut hchild,
                )
                .is_ok()
                {
                    let wstop = to_wide("LastUsedTimeStop");
                    let wstart = to_wide("LastUsedTimeStart");
                    let mut stop_val: u64 = 1;
                    let mut start_val: u64 = 0;
                    let mut sz = 8u32;
                    let has_start = RegQueryValueExW(
                        hchild,
                        PCWSTR(wstart.as_ptr()),
                        None,
                        None,
                        Some(&mut start_val as *mut _ as *mut u8),
                        Some(&mut sz),
                    )
                    .is_ok();
                    sz = 8;
                    let has_stop = RegQueryValueExW(
                        hchild,
                        PCWSTR(wstop.as_ptr()),
                        None,
                        None,
                        Some(&mut stop_val as *mut _ as *mut u8),
                        Some(&mut sz),
                    )
                    .is_ok();
                    let _ = RegCloseKey(hchild);
                    if has_start && start_val > 0 && has_stop && stop_val == 0 {
                        let _ = RegCloseKey(hroot);
                        return true;
                    }
                }
            }
            let _ = RegCloseKey(hroot);
        }
    }
    false
}

/// Guards against runaway memory consumption in custom plugins/shaders.
pub struct ResourceWatchdog {
    strikes: u32,
}

impl ResourceWatchdog {
    pub fn new() -> Self {
        Self { strikes: 0 }
    }

    pub fn poll(&mut self) -> Option<String> {
        let mb = current_process_ram_mb();
        if mb > 950.0 {
            self.strikes += 1;
            if self.strikes >= 3 {
                self.strikes = 0;
                return Some(format!("RAM {:.0} MB", mb));
            }
        } else {
            self.strikes = 0;
        }
        None
    }
}

impl Default for ResourceWatchdog {
    fn default() -> Self {
        Self::new()
    }
}
