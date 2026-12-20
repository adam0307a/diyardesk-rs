use chrono::{Local, Timelike};
use serde_json::json;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use windows::core::{Interface, PCWSTR};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession, GlobalSystemMediaTransportControlsSessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Storage::Streams::DataReader;
use windows::Win32::Foundation::{CloseHandle, BOOL, FILETIME, HWND, LPARAM, S_OK};
use windows::Win32::Media::Audio::Endpoints::IAudioMeterInformation;
use windows::Win32::Media::Audio::{
    eConsole, eRender, AudioSessionStateActive, IAudioSessionControl2, IAudioSessionManager2,
    IMMDeviceEnumerator, MMDeviceEnumerator,
};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_MULTITHREADED,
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
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GetWindowTextW, GetWindowThreadProcessId, IsWindowVisible,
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
    enumerator: Option<IMMDeviceEnumerator>,
    meter: Option<IAudioMeterInformation>,
    meter_device_id: String,
    last_meter_verify: Instant,
    prev_idle: u64,
    prev_kernel: u64,
    prev_user: u64,
}

impl SystemBridge {
    pub fn new() -> Self {
        let mut s = Self {
            enumerator: None,
            meter: None,
            meter_device_id: String::new(),
            last_meter_verify: Instant::now() - Duration::from_secs(10),
            prev_idle: 0,
            prev_kernel: 0,
            prev_user: 0,
        };
        s.init_audio_meter();
        let _ = s.sample_cpu_percent();
        s
    }

    fn init_audio_meter(&mut self) {
        self.last_meter_verify = Instant::now();
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            if self.enumerator.is_none() {
                self.enumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok();
            }
            let Some(ref en) = self.enumerator else {
                return;
            };
            if let Ok(dev) = en.GetDefaultAudioEndpoint(eRender, eConsole) {
                let cur_id = dev
                    .GetId()
                    .ok()
                    .map(|pw| {
                        let s = pw.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(pw.0 as *const _));
                        s
                    })
                    .unwrap_or_default();
                if self.meter.is_some()
                    && !cur_id.is_empty()
                    && cur_id.eq_ignore_ascii_case(&self.meter_device_id)
                {
                    return;
                }
                if let Ok(meter) = dev.Activate::<IAudioMeterInformation>(CLSCTX_ALL, None) {
                    self.meter = Some(meter);
                    self.meter_device_id = cur_id;
                }
            }
        }
    }

    pub fn sample_audio_peak(&mut self) -> f32 {
        if self.meter.is_none() || self.last_meter_verify.elapsed() >= Duration::from_secs(2) {
            self.init_audio_meter();
        }
        if let Some(ref m) = self.meter {
            unsafe {
                match m.GetPeakValue() {
                    Ok(v) => return v.clamp(0.0, 1.0),
                    Err(_) => {
                        // Audio device may have changed; re-acquire on next call.
                        self.meter = None;
                        self.meter_device_id.clear();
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

/// Snapshot of the currently playing (or paused) media session from Windows SMTC or WASAPI.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaSnapshot {
    pub active: bool,
    pub playing: bool,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub source: String,
    pub art_key: String,
    pub art_bytes: Option<Vec<u8>>,
}

enum MediaCmd {
    Action(String),
    Stop,
}

/// WinRT GlobalSystemMediaTransportControls bridge + WASAPI active audio fallback + media control.
///
/// Runs all WinRT SMTC async calls on a dedicated `COINIT_MULTITHREADED` (MTA) worker thread so
/// `IAsyncOperation::get()` works reliably even when `MediaBridge` is owned by an STA `eframe`/
/// `winit` GUI thread, and never stalls UI rendering.
pub struct MediaBridge {
    shared: Arc<Mutex<MediaSnapshot>>,
    cmd_tx: mpsc::Sender<MediaCmd>,
    join: Option<JoinHandle<()>>,
}

impl MediaBridge {
    pub fn new() -> Self {
        let shared = Arc::new(Mutex::new(MediaSnapshot::default()));
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let worker_shared = Arc::clone(&shared);

        let join = thread::Builder::new()
            .name("diyardesk-media-smtc".into())
            .spawn(move || {
                let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
                let mut mgr: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
                let mut cached_art_key = String::new();
                let mut cached_art_bytes: Option<Vec<u8>> = None;

                loop {
                    let snap = poll_media_mta(&mut mgr, &mut cached_art_key, &mut cached_art_bytes);
                    if let Ok(mut g) = worker_shared.lock() {
                        *g = snap;
                    }

                    match cmd_rx.recv_timeout(Duration::from_millis(650)) {
                        Ok(MediaCmd::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => break,
                        Ok(MediaCmd::Action(act)) => {
                            execute_media_command_mta(&mut mgr, &act);
                            // Brief settle delay before immediately re-polling SMTC for crisp UI feedback.
                            thread::sleep(Duration::from_millis(140));
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }

                drop(mgr);
                if com_ok {
                    unsafe { CoUninitialize() };
                }
            })
            .ok();

        Self {
            shared,
            cmd_tx,
            join,
        }
    }

    /// Returns the latest non-blocking media snapshot (always sub-microsecond).
    pub fn snapshot(&self) -> MediaSnapshot {
        self.shared.lock().map(|g| g.clone()).unwrap_or_default()
    }

    /// Returns JSON payload for the live wallpaper engine / shell telemetry.
    pub fn poll_state_json(&mut self) -> Option<String> {
        let s = self.snapshot();
        Some(
            json!({
                "t": "mediaState",
                "active": s.active,
                "playing": s.playing,
                "title": s.title,
                "artist": s.artist,
                "album": s.album,
                "source": s.source,
            })
            .to_string(),
        )
    }

    /// Dispatches Play/Pause, Next, or Previous directly to the active SMTC session on the MTA
    /// worker thread, falling back to hardware media keys if no SMTC session exists.
    pub fn send_command(&self, action: &str) {
        if self
            .cmd_tx
            .send(MediaCmd::Action(action.to_string()))
            .is_err()
        {
            Self::send_media_command(action);
        }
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

impl Drop for MediaBridge {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(MediaCmd::Stop);
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
    }
}

impl Default for MediaBridge {
    fn default() -> Self {
        Self::new()
    }
}

fn ensure_smtc_manager(
    mgr: &mut Option<GlobalSystemMediaTransportControlsSessionManager>,
) -> Option<&GlobalSystemMediaTransportControlsSessionManager> {
    if mgr.is_none() {
        *mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .ok()
            .and_then(|op| op.get().ok());
    }
    mgr.as_ref()
}

fn pick_best_smtc_session(
    mgr: &GlobalSystemMediaTransportControlsSessionManager,
) -> Option<GlobalSystemMediaTransportControlsSession> {
    let mut best_playing: Option<(i32, GlobalSystemMediaTransportControlsSession)> = None;
    let mut best_paused: Option<(i32, GlobalSystemMediaTransportControlsSession)> = None;

    if let Ok(list) = mgr.GetSessions() {
        let count = list.Size().unwrap_or(0);
        for i in 0..count {
            let Ok(s) = list.GetAt(i) else { continue };
            let status = s
                .GetPlaybackInfo()
                .ok()
                .and_then(|info| info.PlaybackStatus().ok());
            let is_playing =
                status == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
            let is_paused =
                status == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Paused);
            let has_meta = s
                .TryGetMediaPropertiesAsync()
                .ok()
                .and_then(|op| op.get().ok())
                .map(|p| {
                    !p.Title()
                        .map(|t| t.to_string())
                        .unwrap_or_default()
                        .trim()
                        .is_empty()
                        || !p
                            .Artist()
                            .map(|a| a.to_string())
                            .unwrap_or_default()
                            .trim()
                            .is_empty()
                })
                .unwrap_or(false);
            let score = i32::from(has_meta) * 2 + i32::from(is_paused);
            if is_playing {
                if best_playing
                    .as_ref()
                    .map(|(sc, _)| score > *sc)
                    .unwrap_or(true)
                {
                    best_playing = Some((score, s));
                }
            } else if (has_meta || is_paused)
                && best_paused
                    .as_ref()
                    .map(|(sc, _)| score > *sc)
                    .unwrap_or(true)
            {
                best_paused = Some((score, s));
            }
        }
    }

    if let Some((_, s)) = best_playing {
        return Some(s);
    }
    if let Ok(cur) = mgr.GetCurrentSession() {
        return Some(cur);
    }
    best_paused.map(|(_, s)| s)
}

fn execute_media_command_mta(
    mgr: &mut Option<GlobalSystemMediaTransportControlsSessionManager>,
    action: &str,
) {
    if let Some(m) = ensure_smtc_manager(mgr) {
        if let Some(session) = pick_best_smtc_session(m) {
            let handled = match action {
                "playPause" | "toggle" => session
                    .TryTogglePlayPauseAsync()
                    .ok()
                    .and_then(|op| op.get().ok())
                    .unwrap_or(false),
                "next" => session
                    .TrySkipNextAsync()
                    .ok()
                    .and_then(|op| op.get().ok())
                    .unwrap_or(false),
                "prev" | "previous" => session
                    .TrySkipPreviousAsync()
                    .ok()
                    .and_then(|op| op.get().ok())
                    .unwrap_or(false),
                _ => false,
            };
            if handled {
                return;
            }
        }
    }
    MediaBridge::send_media_command(action);
}

fn poll_media_mta(
    mgr: &mut Option<GlobalSystemMediaTransportControlsSessionManager>,
    cached_art_key: &mut String,
    cached_art_bytes: &mut Option<Vec<u8>>,
) -> MediaSnapshot {
    if let Some(m) = ensure_smtc_manager(mgr) {
        if let Some(session) = pick_best_smtc_session(m) {
            let playing = session
                .GetPlaybackInfo()
                .ok()
                .and_then(|i| i.PlaybackStatus().ok())
                .map(|st| st == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
                .unwrap_or(false);
            let source_raw = session
                .SourceAppUserModelId()
                .map(|s| s.to_string())
                .unwrap_or_default();
            let source = friendly_app_name(&source_raw);

            let props = session
                .TryGetMediaPropertiesAsync()
                .ok()
                .and_then(|op| op.get().ok());
            let (title, artist, album) = if let Some(ref p) = props {
                (
                    p.Title()
                        .map(|s| s.to_string())
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                    p.Artist()
                        .map(|s| s.to_string())
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                    p.AlbumTitle()
                        .map(|s| s.to_string())
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                )
            } else {
                (String::new(), String::new(), String::new())
            };

            let active = playing || !title.is_empty() || !artist.is_empty();
            if active {
                let art_key = format!("{}|{}|{}|{}", source, title, artist, album);
                if *cached_art_key != art_key {
                    *cached_art_key = art_key.clone();
                    *cached_art_bytes = props
                        .as_ref()
                        .and_then(|p| p.Thumbnail().ok())
                        .and_then(read_smtc_thumbnail_bytes);
                }
                return MediaSnapshot {
                    active: true,
                    playing,
                    title: if title.is_empty() {
                        source.clone()
                    } else {
                        title
                    },
                    artist: if artist.is_empty() {
                        source.clone()
                    } else {
                        artist
                    },
                    album,
                    source,
                    art_key,
                    art_bytes: cached_art_bytes.clone(),
                };
            }
        }
    }

    // Fallback when SMTC has no active session (e.g. browsers with hardware media keys disabled,
    // mpv, older VLC/foobar2000): inspect active WASAPI audio sessions and match their window title.
    if let Some(fb) = poll_wasapi_audio_fallback() {
        return fb;
    }

    cached_art_key.clear();
    *cached_art_bytes = None;
    MediaSnapshot::default()
}

fn read_smtc_thumbnail_bytes(
    thumb: windows::Storage::Streams::IRandomAccessStreamReference,
) -> Option<Vec<u8>> {
    let stream = thumb.OpenReadAsync().ok()?.get().ok()?;
    let size = stream.Size().ok()?;
    if size == 0 || size > 512 * 1024 {
        return None;
    }
    let len = size as u32;
    let reader = DataReader::CreateDataReader(&stream).ok()?;
    let loaded = reader.LoadAsync(len).ok()?.get().ok()?;
    if loaded == 0 {
        return None;
    }
    let mut buf = vec![0u8; loaded as usize];
    reader.ReadBytes(&mut buf).ok()?;
    Some(buf)
}

/// Fallback media detection via Core Audio `IAudioSessionManager2`: finds an actively playing
/// audio stream (`AudioSessionStateActive` + live peak > 0.001) and extracts a clean title/artist
/// from the owning process's window title.
fn poll_wasapi_audio_fallback() -> Option<MediaSnapshot> {
    unsafe {
        let enumerator: IMMDeviceEnumerator =
            CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let dev = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        let smgr: IAudioSessionManager2 = dev.Activate(CLSCTX_ALL, None).ok()?;
        let list = smgr.GetSessionEnumerator().ok()?;
        let count = list.GetCount().ok()?;
        let self_pid = std::process::id();

        let mut best: Option<(f32, u32, String)> = None;
        for i in 0..count {
            let Ok(ctrl) = list.GetSession(i) else {
                continue;
            };
            if ctrl.GetState().ok() != Some(AudioSessionStateActive) {
                continue;
            }
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            if ctrl2.IsSystemSoundsSession() == S_OK {
                continue;
            }
            let pid = ctrl2.GetProcessId().unwrap_or(0);
            if pid == 0 || pid == self_pid {
                continue;
            }
            let peak = ctrl
                .cast::<IAudioMeterInformation>()
                .ok()
                .and_then(|m| m.GetPeakValue().ok())
                .unwrap_or(0.0);
            if peak <= 0.001 {
                continue;
            }
            let disp = ctrl
                .GetDisplayName()
                .ok()
                .map(|pw| {
                    let s = pw.to_string().unwrap_or_default();
                    CoTaskMemFree(Some(pw.0 as *const _));
                    s
                })
                .unwrap_or_default();
            if best.as_ref().map(|(bp, _, _)| peak > *bp).unwrap_or(true) {
                best = Some((peak, pid, disp));
            }
        }

        let (_, pid, disp) = best?;
        let proc_name = process_name_for_pid(pid).unwrap_or_default();
        let win_title = find_best_window_title_for_pid(pid);
        let fallback_source = if !proc_name.is_empty() {
            friendly_app_name(&proc_name)
        } else {
            friendly_app_name(&disp)
        };
        let (title, artist) = parse_media_window_title(&win_title, &fallback_source);
        if title.is_empty() {
            return None;
        }
        Some(MediaSnapshot {
            active: true,
            playing: true,
            title,
            artist,
            album: String::new(),
            source: fallback_source,
            art_key: String::new(),
            art_bytes: None,
        })
    }
}

fn process_name_for_pid(target_pid: u32) -> Option<String> {
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut out = None;
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                if entry.th32ProcessID == target_pid {
                    let len = entry
                        .szExeFile
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(entry.szExeFile.len());
                    out = Some(String::from_utf16_lossy(&entry.szExeFile[..len]));
                    break;
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = CloseHandle(snap);
        out
    }
}

fn find_best_window_title_for_pid(target_pid: u32) -> String {
    struct Ctx {
        pid: u32,
        best: String,
    }
    let mut ctx = Ctx {
        pid: target_pid,
        best: String::new(),
    };
    unsafe extern "system" fn cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam.0 as *mut Ctx);
        if !IsWindowVisible(hwnd).as_bool() {
            return BOOL(1);
        }
        let mut wpid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut wpid));
        if wpid != ctx.pid {
            return BOOL(1);
        }
        let mut buf = [0u16; 256];
        let n = GetWindowTextW(hwnd, &mut buf) as usize;
        if n > 0 {
            let s = String::from_utf16_lossy(&buf[..n.min(buf.len())])
                .trim()
                .to_string();
            if s.len() > ctx.best.len() {
                ctx.best = s;
            }
        }
        BOOL(1)
    }
    unsafe {
        let _ = EnumWindows(Some(cb), LPARAM(&mut ctx as *mut _ as isize));
    }
    ctx.best
}

pub(crate) fn friendly_app_name(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Windows SMTC".to_string();
    }
    let low = trimmed.to_ascii_lowercase();
    if low.contains("spotify") {
        return "Spotify".into();
    }
    if low.contains("brave") {
        return "Brave".into();
    }
    if low.contains("chrome") {
        return "Chrome".into();
    }
    if low.contains("msedge") || low.contains("edge") {
        return "Edge".into();
    }
    if low.contains("firefox") {
        return "Firefox".into();
    }
    if low.contains("opera") {
        return "Opera".into();
    }
    if low.contains("vivaldi") {
        return "Vivaldi".into();
    }
    if low.contains("vlc") {
        return "VLC".into();
    }
    if low.contains("applemusic") || low.contains("itunes") {
        return "Apple Music".into();
    }
    if low.contains("zunemusic") || low.contains("mediaplayer") {
        return "Media Player".into();
    }
    if low.contains("youtube") {
        return "YouTube Music".into();
    }
    if low.contains("mpv") {
        return "mpv".into();
    }
    if low.contains("foobar") {
        return "foobar2000".into();
    }
    if low.contains("discord") {
        return "Discord".into();
    }
    let tail = trimmed.rsplit(['\\', '/', '!']).next().unwrap_or(trimmed);
    let stem = tail
        .strip_suffix(".exe")
        .or_else(|| tail.strip_suffix(".EXE"))
        .unwrap_or(tail)
        .trim();
    if stem.is_empty() {
        "Windows SMTC".into()
    } else {
        stem.to_string()
    }
}

pub(crate) fn parse_media_window_title(win_title: &str, source: &str) -> (String, String) {
    let mut s = win_title.trim().to_string();
    if s.is_empty() {
        return (
            if source == "Windows SMTC" {
                String::new()
            } else {
                source.to_string()
            },
            source.to_string(),
        );
    }
    // Strip common browser / player suffixes from window titles.
    let mut site = String::new();
    for suffix in [
        " - Brave",
        " - Google Chrome",
        " - Microsoft\u{200b} Edge",
        " - Microsoft Edge",
        " — Mozilla Firefox",
        " - Mozilla Firefox",
        " - Opera",
        " - Vivaldi",
        " - VLC media player",
        " - mpv",
    ] {
        if let Some(rest) = s.strip_suffix(suffix) {
            s = rest.trim().to_string();
        }
    }
    for service in [
        (" - YouTube Music", "YouTube Music"),
        (" - YouTube", "YouTube"),
        (" - SoundCloud", "SoundCloud"),
        (" - Spotify", "Spotify"),
        (" • Spotify", "Spotify"),
    ] {
        if let Some(rest) = s.strip_suffix(service.0) {
            s = rest.trim().to_string();
            site = service.1.to_string();
        }
    }
    // Strip leading YouTube notification count like "(3) Song Name"
    if s.starts_with('(') {
        if let Some(close) = s.find(')') {
            if close > 1 && s[1..close].chars().all(|c| c.is_ascii_digit()) {
                s = s[close + 1..].trim().to_string();
            }
        }
    }
    // Split "Artist - Track" if present
    if let Some((left, right)) = s.split_once(" - ") {
        let l = left.trim();
        let r = right.trim();
        if !l.is_empty() && !r.is_empty() {
            return (r.to_string(), l.to_string());
        }
    }
    let artist = if !site.is_empty() {
        site
    } else {
        source.to_string()
    };
    (s, artist)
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

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::COINIT_APARTMENTTHREADED;

    #[test]
    fn friendly_app_name_cleans_aumids_and_paths() {
        assert_eq!(friendly_app_name("Spotify.exe"), "Spotify");
        assert_eq!(
            friendly_app_name("SpotifyAB.SpotifyMusic_zpdnekdrzrea0!Spotify"),
            "Spotify"
        );
        assert_eq!(
            friendly_app_name(
                r"C:\Program Files\BraveSoftware\Brave-Browser\Application\brave.exe"
            ),
            "Brave"
        );
        assert_eq!(
            friendly_app_name("Microsoft.ZuneMusic_8wekyb3d8bbwe!Microsoft.ZuneMusic"),
            "Media Player"
        );
        assert_eq!(friendly_app_name(""), "Windows SMTC");
    }

    #[test]
    fn parse_media_window_title_extracts_artist_and_track() {
        assert_eq!(
            parse_media_window_title("(2) Daft Punk - Instant Crush - YouTube - Brave", "Brave"),
            ("Instant Crush".to_string(), "Daft Punk".to_string())
        );
        assert_eq!(
            parse_media_window_title("Lofi Beats Radio - YouTube - Google Chrome", "Chrome"),
            ("Lofi Beats Radio".to_string(), "YouTube".to_string())
        );
        assert_eq!(
            parse_media_window_title("Track 01 - VLC media player", "VLC"),
            ("Track 01".to_string(), "VLC".to_string())
        );
    }

    #[test]
    fn media_bridge_initializes_cleanly_from_sta_thread() {
        // Verify SMTC manager actually acquires on the MTA thread.
        let mta_ok = std::thread::spawn(|| {
            let com_ok = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).is_ok() };
            let mut mgr = None;
            let acquired = ensure_smtc_manager(&mut mgr).is_some();
            drop(mgr);
            if com_ok {
                unsafe { CoUninitialize() };
            }
            acquired
        })
        .join()
        .expect("MTA probe thread");
        assert!(
            mta_ok,
            "WinRT SMTC session manager must acquire cleanly on MTA thread"
        );

        // Simulates eframe/winit STA UI thread: MediaBridge runs SMTC on its own MTA worker thread
        // so creating, polling, and dropping never deadlocks or blocks the STA thread.
        let handle = std::thread::spawn(|| {
            let sta = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() };
            let mut bridge = MediaBridge::new();
            std::thread::sleep(Duration::from_millis(120));
            let json_str = bridge.poll_state_json().expect("mediaState JSON");
            let parsed: serde_json::Value = serde_json::from_str(&json_str).expect("valid JSON");
            assert_eq!(parsed["t"], "mediaState");
            assert!(parsed["playing"].is_boolean());
            drop(bridge);
            if sta {
                unsafe { CoUninitialize() };
            }
        });
        handle.join().expect("STA MediaBridge test thread");
    }
}
