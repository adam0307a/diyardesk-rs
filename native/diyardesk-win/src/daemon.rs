use crate::bridges::{
    check_focus_rule, current_process_ram_mb, environment_json, smart_day_theme, MediaBridge,
    ResourceWatchdog, SystemBridge,
};
use crate::i18n::I18n;
use crate::icons::parse_move_icons;
use crate::icons::win_icons::{
    build_icons_message, read_desktop_icons, restore_icon_snapshot, save_icon_snapshot,
    OrbitalIconMover,
};
use crate::ipc::IpcServer;
use crate::lan_sync::{LanHandoffPayload, LanSyncServer};
use crate::memory::trim_working_set;
use crate::profile::{autostart, log_write, InstallProfile, StartupCrashSentinel};
use crate::settings::Settings;
use crate::shells::ShellKind;
use crate::themes;
use crate::tray::{InstanceGuards, TrayEvent, TrayHost};
use crate::wallpaper::{
    check_auto_pause_reason, cursor_pos, enable_per_monitor_dpi, enumerate_monitors,
    monitor_work_insets, poll_windows_json, virtual_desktop_span, DesktopInputEvent,
    DesktopInputHook, MonitorRect, WallpaperWindow,
};

use jiff::Zoned;
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, SetPriorityClass, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, PeekMessageW, TranslateMessage, MSG, PM_REMOVE, WM_QUIT,
};

struct ChildJob {
    handle: HANDLE,
}

impl ChildJob {
    fn new() -> Option<Self> {
        unsafe {
            let h = CreateJobObjectW(None, None).ok()?;
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let _ = SetInformationJobObject(
                h,
                JobObjectExtendedLimitInformation,
                &info as *const _ as *const _,
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            );
            Some(Self { handle: h })
        }
    }

    fn assign(&self, child: &Child) {
        unsafe {
            let raw = child.as_raw_handle();
            let _ = AssignProcessToJobObject(self.handle, HANDLE(raw as *mut _));
        }
    }
}

impl Drop for ChildJob {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.handle);
        }
    }
}

pub struct DaemonOptions {
    pub resources_dir: PathBuf,
    pub open_settings_on_start: bool,
    pub autostart_launch: bool,
    pub screensaver: bool,
    pub preset_to_apply: Option<PathBuf>,
}

/// Delays before trimming the working set: long enough for the theme's shaders, textures
/// and first frames to settle, so the trim drops load-time pages rather than live ones.
const TRIM_AFTER_START: Duration = Duration::from_secs(12);
const TRIM_AFTER_THEME: Duration = Duration::from_secs(6);
const TRIM_AFTER_PAUSE: Duration = Duration::from_secs(2);

pub fn run_screensaver(resources_dir: PathBuf) -> i32 {
    enable_per_monitor_dpi();
    let profile = InstallProfile::current().clone();
    let settings = Settings::load_from(&profile.settings_file());
    let themes_dir = profile.themes_dir();
    let monitors = enumerate_monitors();
    let mut windows = Vec::new();
    let settings_msg = settings.settings_message();
    let trans_msg = settings.transition_message();
    let vid_rate = settings
        .params_for(&settings.theme)
        .get("speed")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0) as f32;

    for mon in monitors {
        if let Ok(mut w) = WallpaperWindow::create(mon, true, settings.low_mode, false) {
            w.load_theme(
                &settings.theme,
                &themes_dir,
                &settings_msg,
                &trans_msg,
                settings.prefer_mpv,
                vid_rate,
            );
            windows.push(w);
        }
    }

    let (_hook, input_rx) = DesktopInputHook::start(true);
    let start_pos = cursor_pos();
    let start_time = Instant::now();
    let mut msg = MSG::default();

    'ss: loop {
        unsafe {
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    break 'ss;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        while let Ok(ev) = input_rx.try_recv() {
            if start_time.elapsed() < Duration::from_millis(750) {
                continue;
            }
            match ev {
                DesktopInputEvent::Key { .. } => break 'ss,
                DesktopInputEvent::Mouse {
                    kind,
                    screen_x,
                    screen_y,
                } => {
                    if kind != 0 {
                        break 'ss;
                    }
                    let dx = (screen_x - start_pos.0).abs();
                    let dy = (screen_y - start_pos.1).abs();
                    if dx > 12 || dy > 12 {
                        break 'ss;
                    }
                }
            }
        }
        for w in &windows {
            w.tick_video();
        }
        std::thread::sleep(Duration::from_millis(20));
    }

    let _ = resources_dir;
    for w in &mut windows {
        w.shutdown();
    }
    0
}

pub fn run_daemon(opts: DaemonOptions) -> i32 {
    if opts.screensaver {
        return run_screensaver(opts.resources_dir);
    }

    enable_per_monitor_dpi();
    let profile = InstallProfile::current().clone();
    let _ = std::fs::create_dir_all(&profile.data_dir);

    let guards = match InstanceGuards::acquire(&profile) {
        Ok(Some(g)) => g,
        Ok(None) => {
            // Already running: signal Settings or apply preset and exit cleanly.
            if let Some(ref preset) = opts.preset_to_apply {
                let _ = crate::ipc::send_ipc_request(
                    &profile.ipc_pipe_name(),
                    &json!({ "cmd": "apply-preset", "path": preset.to_string_lossy() }),
                    2000,
                );
            } else {
                crate::tray::signal_named_event(&profile.settings_event_name());
            }
            return 0;
        }
        Err(e) => {
            log_write(&format!("Mutex acquisition failed: {}", e));
            return 1;
        }
    };

    log_write(&format!(
        "DiyarDesk Rust Host v{} starting (resources={})",
        crate::APP_VERSION,
        opts.resources_dir.display()
    ));

    let mut settings = Settings::load_from(&profile.settings_file());
    if StartupCrashSentinel::mark_starting() {
        log_write("Safe Mode activated due to rapid startup crash loop -> papercut + lowMode");
        settings.theme = "papercut".to_string();
        settings.low_mode = true;
        let _ = settings.save_to(&profile.settings_file());
    }

    let themes_dir = profile.themes_dir();
    if let Some(ref preset_path) = opts.preset_to_apply {
        let _ = settings.apply_preset_file(preset_path, |id| {
            themes::theme_allowed(&opts.resources_dir, &themes_dir, id)
        });
        let _ = settings.save_to(&profile.settings_file());
    }

    if !themes::theme_allowed(&opts.resources_dir, &themes_dir, &settings.theme) {
        settings.theme = themes::first_ready_builtin(&opts.resources_dir);
        let _ = settings.save_to(&profile.settings_file());
    }

    let mut i18n = I18n::load(&opts.resources_dir, &settings.lang);
    let (mut tray, tray_rx) = match TrayHost::create() {
        Ok(t) => t,
        Err(e) => {
            log_write(&format!("TrayHost init failed: {}", e));
            return 1;
        }
    };

    let (ipc_server, ipc_rx) = match IpcServer::start(&profile.ipc_pipe_name()) {
        Ok((srv, rx)) => (Some(srv), Some(rx)),
        Err(e) => {
            log_write(&format!("IPC server failed to start: {}", e));
            (None, None)
        }
    };
    let _ipc_guard = ipc_server;

    let (input_hook, input_rx) = DesktopInputHook::start(false);
    let job = ChildJob::new();
    let mut sys_bridge = SystemBridge::new();
    let mut media_bridge = MediaBridge::new();
    let mut watchdog = ResourceWatchdog::new();
    let mut orbital_mover = OrbitalIconMover::new();

    let mut lan_server: Option<LanSyncServer> = None;
    let mut lan_handoff_rx: Option<mpsc::Receiver<LanHandoffPayload>> = None;

    let mut settings_child: Option<Child> = None;
    let mut switcher_child: Option<Child> = None;
    let mut active_shell: Option<(ShellKind, Child)> = None;

    for kind in [ShellKind::Ambxst, ShellKind::Ml4w, ShellKind::Caelestia] {
        if settings
            .extra
            .get(kind.settings_enabled_key())
            .and_then(|v| v.as_bool())
            .unwrap_or(false)
        {
            launch_shell(&mut active_shell, kind, &opts.resources_dir, job.as_ref());
            break;
        }
    }

    let mut wallpapers = spawn_wallpapers(&settings, &themes_dir);
    let mut manual_pause = false;
    let mut session_locked = false;
    let mut rule_pause = false;
    let mut auto_paused = false;
    let mut last_effective_paused = false;
    // Working-set trim once start-up / a theme switch has settled, and soon after pausing.
    let mut trim_due: Option<Instant> = Some(Instant::now() + TRIM_AFTER_START);
    let mut trim_theme = settings.theme.clone();

    let mut last_icons_json = String::new();
    // Last `hostCaps` posted to each wallpaper engine (re-sent when language, work area or
    // the wallpaper window changes).
    let mut host_caps_sent: Vec<String> = Vec::new();
    let mut last_preview_icons_json = String::new();
    let mut save_due: Option<Instant> = None;
    let startup_time = Instant::now();
    let mut marked_stable = false;
    let mut restart_times: VecDeque<Instant> = VecDeque::new();

    let mut last_icon_poll = Instant::now() - Duration::from_secs(10);
    let mut last_occ_poll = Instant::now() - Duration::from_secs(10);
    let mut last_win_poll = Instant::now() - Duration::from_secs(10);
    let mut last_env_poll = Instant::now() - Duration::from_secs(60);
    let mut last_rule_poll = Instant::now() - Duration::from_secs(10);
    let mut last_stats_poll = Instant::now() - Duration::from_secs(10);
    let mut last_audio_poll = Instant::now();
    let mut last_playlist_switch = Instant::now();
    let mut last_z_guard = Instant::now();
    let mut last_video_tick = Instant::now();
    let mut last_blocked_ev_log: Option<Instant> = None;

    // Show welcome balloon once on first interactive run
    if !opts.autostart_launch {
        show_welcome_once(&profile, &tray, &i18n);
    }
    if opts.open_settings_on_start {
        spawn_ui_child(
            &mut settings_child,
            "--ui-settings",
            &opts.resources_dir,
            job.as_ref(),
        );
    }

    let mut running = true;
    let mut msg = MSG::default();

    while running {
        // 1. Pump Win32 messages (tray, hotkeys, WM_DISPLAYCHANGE, WTS lock/unlock)
        unsafe {
            while PeekMessageW(&mut msg, HWND::default(), 0, 0, PM_REMOVE).as_bool() {
                if msg.message == WM_QUIT {
                    running = false;
                    break;
                }
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        if !running {
            break;
        }

        // 2. Poll named Win32 cross-process wake events
        if guards.poll_exit() {
            break;
        }
        if guards.poll_menu() {
            if let Some(ev) = tray.popup_menu(
                &i18n,
                manual_pause,
                settings.low_mode,
                autostart::is_enabled(),
            ) {
                handle_tray_event(
                    ev,
                    &opts.resources_dir,
                    &profile,
                    &mut settings,
                    &mut i18n,
                    &mut wallpapers,
                    &mut manual_pause,
                    &mut session_locked,
                    &mut running,
                    &mut save_due,
                    &mut settings_child,
                    &mut switcher_child,
                    job.as_ref(),
                    &mut orbital_mover,
                );
            }
        }
        if guards.poll_settings() {
            spawn_ui_child(
                &mut settings_child,
                "--ui-settings",
                &opts.resources_dir,
                job.as_ref(),
            );
        }

        // 3. Process Tray / Hotkey / Display / Session events
        while let Ok(ev) = tray_rx.try_recv() {
            if matches!(ev, TrayEvent::ShowMenu) {
                if let Some(chosen) = tray.popup_menu(
                    &i18n,
                    manual_pause,
                    settings.low_mode,
                    autostart::is_enabled(),
                ) {
                    handle_tray_event(
                        chosen,
                        &opts.resources_dir,
                        &profile,
                        &mut settings,
                        &mut i18n,
                        &mut wallpapers,
                        &mut manual_pause,
                        &mut session_locked,
                        &mut running,
                        &mut save_due,
                        &mut settings_child,
                        &mut switcher_child,
                        job.as_ref(),
                        &mut orbital_mover,
                    );
                }
            } else {
                handle_tray_event(
                    ev,
                    &opts.resources_dir,
                    &profile,
                    &mut settings,
                    &mut i18n,
                    &mut wallpapers,
                    &mut manual_pause,
                    &mut session_locked,
                    &mut running,
                    &mut save_due,
                    &mut settings_child,
                    &mut switcher_child,
                    job.as_ref(),
                    &mut orbital_mover,
                );
            }
        }

        // 4. Process IPC requests from `--ctl`, `--ui-settings`, `--ui-switcher`
        if let Some(ref rx) = ipc_rx {
            while let Ok(inc) = rx.try_recv() {
                let resp = handle_ipc_request(
                    &inc.request,
                    &opts.resources_dir,
                    &profile,
                    &mut settings,
                    &mut i18n,
                    &mut wallpapers,
                    &mut manual_pause,
                    &mut running,
                    &mut save_due,
                    &mut settings_child,
                    &mut switcher_child,
                    &mut active_shell,
                    job.as_ref(),
                    &mut lan_server,
                    &mut lan_handoff_rx,
                    &last_preview_icons_json,
                    &mut orbital_mover,
                );
                let _ = inc.reply_tx.send(resp);
            }
        }

        // 5. Process LAN Sync handoff
        if let Some(ref hrx) = lan_handoff_rx {
            while let Ok(payload) = hrx.try_recv() {
                if themes::theme_allowed(&opts.resources_dir, &themes_dir, &payload.active_theme) {
                    {
                        let pmap = settings.params_for_mut(&payload.active_theme);
                        for (k, v) in payload.params {
                            pmap.insert(k, v);
                        }
                    }
                    switch_theme(
                        &payload.active_theme,
                        &themes_dir,
                        &mut settings,
                        &mut wallpapers,
                        &mut orbital_mover,
                        &mut save_due,
                    );
                    let tname = i18n.theme_name(&payload.active_theme, &payload.active_theme);
                    tray.show_balloon(
                        "DiyarDesk",
                        &format!(
                            "{} ({})",
                            i18n.ui_or("lanSyncDone", "Synced from LAN"),
                            tname
                        ),
                    );
                }
            }
        }

        // 6. Forward low-level desktop mouse/key events to active wallpaper GL engine
        while let Ok(ev) = input_rx.try_recv() {
            match ev {
                DesktopInputEvent::Mouse {
                    kind,
                    screen_x,
                    screen_y,
                } => {
                    for w in &wallpapers {
                        if screen_x >= w.monitor.left
                            && screen_x < w.monitor.right
                            && screen_y >= w.monitor.top
                            && screen_y < w.monitor.bottom
                        {
                            if let Some(ref gl) = w.gl {
                                let css_x = ((screen_x - w.monitor.left) as f32)
                                    / w.monitor.dpi_scale.max(0.5);
                                let css_y = ((screen_y - w.monitor.top) as f32)
                                    / w.monitor.dpi_scale.max(0.5);
                                let _ = gl.send_mouse(kind, css_x, css_y);
                            }
                            break;
                        }
                    }
                }
                DesktopInputEvent::Key { kind, vk } => {
                    if let Some(w) = wallpapers.first() {
                        if let Some(ref gl) = w.gl {
                            gl.send_key(kind, vk, "");
                        }
                    }
                }
            }
        }

        // 7. Drain engine outbox events (scoped by per-theme host capabilities)
        for (wi, w) in wallpapers.iter().enumerate() {
            if let Some(ref gl) = w.gl {
                let caps = ThemeCapabilities::for_theme(&settings.theme, wi == 0);
                for ev_json in gl.poll_events() {
                    if let Ok(v) = serde_json::from_str::<Value>(&ev_json) {
                        let ev_type = v.get("t").and_then(|x| x.as_str()).unwrap_or("");
                        match classify_outbox_event(ev_type, caps, wi == 0) {
                            OutboxAction::MoveIcons => match parse_move_icons(&v) {
                                Some(targets) => {
                                    let m = &w.monitor;
                                    orbital_mover
                                        .move_icons(&targets, (m.left, m.top, m.right, m.bottom));
                                }
                                None => orbital_mover.restore(),
                            },
                            OutboxAction::RestoreIcons => {
                                orbital_mover.restore();
                                if !themes::is_builtin_gl_theme(&settings.theme)
                                    && last_blocked_ev_log
                                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
                                {
                                    last_blocked_ev_log = Some(Instant::now());
                                    log_write(&format!(
                                        "[THEME] Blocked 'moveIcons' from restricted theme '{}'",
                                        settings.theme
                                    ));
                                }
                            }
                            OutboxAction::TextFocus => {
                                let focused = v.get("v").and_then(|x| x.as_bool()).unwrap_or(false);
                                input_hook.set_text_focused(focused);
                            }
                            OutboxAction::MediaCmd => {
                                if let Some(act) = v.get("action").and_then(|x| x.as_str()) {
                                    MediaBridge::send_media_command(act);
                                }
                            }
                            OutboxAction::AudioPlay => {
                                let play = v.get("v").and_then(|x| x.as_bool()).unwrap_or(false);
                                let tid = settings.theme.clone();
                                settings.params_for_mut(&tid).insert(
                                    "audioPlay".into(),
                                    Value::from(if play { 1 } else { 0 }),
                                );
                                save_due = Some(Instant::now() + Duration::from_millis(600));
                            }
                            OutboxAction::VirtualIcons => {
                                if let Some(arr) = v.get("v").and_then(|x| x.as_array()) {
                                    settings.virtual_icons = arr.clone();
                                    save_due = Some(Instant::now() + Duration::from_millis(600));
                                }
                            }
                            OutboxAction::VirtualBarCollapsed => {
                                settings.virtual_bar_collapsed =
                                    v.get("v").and_then(|x| x.as_bool());
                                save_due = Some(Instant::now() + Duration::from_millis(600));
                            }
                            OutboxAction::Blocked(kind) => {
                                if last_blocked_ev_log
                                    .is_none_or(|t| t.elapsed() >= Duration::from_secs(5))
                                {
                                    last_blocked_ev_log = Some(Instant::now());
                                    log_write(&format!(
                                        "[THEME] Blocked '{}' from restricted theme '{}'",
                                        kind, settings.theme
                                    ));
                                }
                            }
                            OutboxAction::Ignore => {}
                        }
                    }
                }
            }
        }

        // 8. Explorer restart recovery + Win11 24H2 Z-order defense
        if last_z_guard.elapsed() >= Duration::from_millis(750) {
            last_z_guard = Instant::now();
            let any_dead = wallpapers.is_empty() || wallpapers.iter().any(|w| !w.is_alive());
            if any_dead {
                let now = Instant::now();
                restart_times.push_back(now);
                while let Some(&front) = restart_times.front() {
                    if now.duration_since(front) > Duration::from_secs(60) {
                        restart_times.pop_front();
                    } else {
                        break;
                    }
                }
                if restart_times.len() > 5 {
                    log_write("Wallpaper destroyed >5 times in 60s; exiting safely");
                    break;
                }
                log_write("Explorer rebuilt desktop surface; re-attaching wallpaper");
                wallpapers = spawn_wallpapers(&settings, &themes_dir);
                last_icons_json.clear();
            } else {
                for w in &mut wallpapers {
                    w.ensure_z_order();
                    w.poll_plugin_health();
                }
            }
        }

        // 9. Mark healthy after 12s uptime
        if !marked_stable && startup_time.elapsed() >= Duration::from_secs(12) {
            marked_stable = true;
            StartupCrashSentinel::mark_stable();
        }

        // 10. Periodic desktop icon polling (~800 ms)
        if last_icon_poll.elapsed() >= Duration::from_millis(800) {
            last_icon_poll = Instant::now();
            let (vis, live_icons) = read_desktop_icons();
            // While icons orbit, the engine keeps getting their home layout (see
            // `OrbitalIconMover::frozen_icons`).
            let icons = orbital_mover
                .frozen_icons(vis, &live_icons)
                .unwrap_or(live_icons);
            for (idx, w) in wallpapers.iter().enumerate() {
                let theme_caps = ThemeCapabilities::for_theme(&settings.theme, idx == 0);
                let caps = host_caps_json(w, theme_caps.allow_move_icons, i18n.lang());
                if host_caps_sent.get(idx) != Some(&caps) {
                    w.post_json(&caps);
                    host_caps_sent.resize(wallpapers.len(), String::new());
                    host_caps_sent[idx] = caps;
                }
            }
            host_caps_sent.truncate(wallpapers.len());
            let primary_origin = wallpapers.first().map(|w| (w.monitor.left, w.monitor.top));
            for (idx, w) in wallpapers.iter().enumerate() {
                let dup = if w.duplicate_icons && idx > 0 {
                    primary_origin
                } else {
                    None
                };
                let msg = build_icons_message(
                    vis,
                    &icons,
                    w.monitor.left,
                    w.monitor.top,
                    w.monitor.right,
                    w.monitor.bottom,
                    dup,
                );
                if idx == 0 {
                    if msg != last_icons_json {
                        last_icons_json = msg.clone();
                        w.post_json(&msg);
                    }
                    // Monitor-relative physical icon rects + monitor size/DPI for the Settings
                    // live preview, which rescales them to its own FBO resolution.
                    let rel: Vec<[i32; 4]> = icons
                        .iter()
                        .filter(|ic| {
                            let cx = (ic.left + ic.right) / 2;
                            let cy = (ic.top + ic.bottom) / 2;
                            cx >= w.monitor.left
                                && cx < w.monitor.right
                                && cy >= w.monitor.top
                                && cy < w.monitor.bottom
                        })
                        .map(|ic| {
                            [
                                ic.left - w.monitor.left,
                                ic.top - w.monitor.top,
                                ic.right - w.monitor.left,
                                ic.bottom - w.monitor.top,
                            ]
                        })
                        .collect();
                    last_preview_icons_json = json!({
                        "w": w.monitor.width(),
                        "h": w.monitor.height(),
                        "dpi": w.monitor.dpi_scale,
                        "vis": vis,
                        "r": rel,
                    })
                    .to_string();
                } else {
                    w.post_json(&msg);
                }
            }
        }

        // 11. Auto-pause & Focus Rules
        if last_rule_poll.elapsed() >= Duration::from_secs(3) {
            last_rule_poll = Instant::now();
            rule_pause = if settings.focus_rules_enabled && !settings.disable_auto_pause {
                check_focus_rule(&settings.focus_rule_apps).is_some()
            } else {
                false
            };
        }
        if last_occ_poll.elapsed() >= Duration::from_secs(1) {
            last_occ_poll = Instant::now();
            if settings.disable_auto_pause {
                auto_paused = false;
            } else if let Some(first) = wallpapers.first() {
                let own_hwnds: Vec<isize> = wallpapers.iter().map(|w| w.hwnd.0 as isize).collect();
                auto_paused =
                    check_auto_pause_reason(&first.monitor, &own_hwnds, settings.low_mode)
                        .is_some();
            }
            if let Some(trip) = watchdog.poll() {
                log_write(&format!(
                    "Resource watchdog triggered ({}); reloading wallpaper",
                    trip
                ));
                reload_all_wallpapers(&settings, &themes_dir, &mut wallpapers);
            }
        }

        let effective_paused = manual_pause || session_locked || rule_pause || auto_paused;
        if effective_paused != last_effective_paused {
            last_effective_paused = effective_paused;
            for w in &mut wallpapers {
                w.set_paused(effective_paused);
            }
            if effective_paused {
                trim_due = Some(Instant::now() + TRIM_AFTER_PAUSE);
            }
            unsafe {
                let prio = if settings.low_mode && effective_paused {
                    IDLE_PRIORITY_CLASS
                } else {
                    NORMAL_PRIORITY_CLASS
                };
                let _ = SetPriorityClass(GetCurrentProcess(), prio);
            }
        }

        if !trim_theme.eq_ignore_ascii_case(&settings.theme) {
            trim_theme = settings.theme.clone();
            input_hook.set_text_focused(false);
            trim_due = Some(Instant::now() + TRIM_AFTER_THEME);
        }
        if trim_due.is_some_and(|t| Instant::now() >= t) {
            trim_due = None;
            trim_working_set();
        }

        // 12. Window-Aware, Environment/Solar, Audio & System Bridge, Playlist, Video Loop
        if !effective_paused {
            if settings.window_aware && last_win_poll.elapsed() >= Duration::from_millis(500) {
                last_win_poll = Instant::now();
                let own_hwnds: Vec<isize> = wallpapers.iter().map(|w| w.hwnd.0 as isize).collect();
                for w in &wallpapers {
                    let msg = poll_windows_json(&w.monitor, &own_hwnds);
                    w.post_json(&msg);
                }
            }
            if settings.system_bridge && last_audio_poll.elapsed() >= Duration::from_millis(60) {
                last_audio_poll = Instant::now();
                let msg = sys_bridge.audio_level_json();
                for w in &wallpapers {
                    w.post_json(&msg);
                }
            }
            if settings.system_bridge && last_stats_poll.elapsed() >= Duration::from_secs(2) {
                last_stats_poll = Instant::now();
                let stats = sys_bridge.sample_stats_json();
                let media = media_bridge.poll_state_json();
                for w in &wallpapers {
                    w.post_json(&stats);
                    if let Some(ref m) = media {
                        w.post_json(m);
                    }
                }
            }
            if last_env_poll.elapsed() >= Duration::from_secs(30) {
                last_env_poll = Instant::now();
                let env_msg = environment_json(settings.solar_sync);
                for w in &wallpapers {
                    w.post_json(&env_msg);
                }
            }
            if last_video_tick.elapsed() >= Duration::from_millis(250) {
                last_video_tick = Instant::now();
                for w in &wallpapers {
                    w.tick_video();
                }
            }
        }

        // 13. Playlist / Smart Day Routine
        if settings.playlist_enabled && !manual_pause {
            if settings.playlist_interval_min == -1 {
                let target = smart_day_theme(Zoned::now().hour() as u32);
                if !settings.theme.eq_ignore_ascii_case(target)
                    && themes::theme_allowed(&opts.resources_dir, &themes_dir, target)
                {
                    switch_theme(
                        target,
                        &themes_dir,
                        &mut settings,
                        &mut wallpapers,
                        &mut orbital_mover,
                        &mut save_due,
                    );
                }
            } else if last_playlist_switch.elapsed()
                >= Duration::from_secs((settings.playlist_interval_min.max(5) as u64) * 60)
            {
                last_playlist_switch = Instant::now();
                let ids = themes::ready_theme_ids(&opts.resources_dir, &themes_dir);
                if ids.len() > 1 {
                    let cur_i = ids
                        .iter()
                        .position(|id| id.eq_ignore_ascii_case(&settings.theme))
                        .unwrap_or(0);
                    let next = ids[(cur_i + 1) % ids.len()].clone();
                    switch_theme(
                        &next,
                        &themes_dir,
                        &mut settings,
                        &mut wallpapers,
                        &mut orbital_mover,
                        &mut save_due,
                    );
                }
            }
        }

        // 14. Debounced atomic settings save
        if let Some(due) = save_due {
            if Instant::now() >= due {
                save_due = None;
                let _ = settings.save_to(&profile.settings_file());
                if let Some(ref srv) = lan_server {
                    srv.update_active_theme(
                        &settings.theme,
                        Value::Object(settings.params_for(&settings.theme)),
                    );
                }
            }
        }

        std::thread::sleep(Duration::from_millis(25));
    }

    // Clean shutdown
    StartupCrashSentinel::mark_stable();
    orbital_mover.restore();
    if save_due.is_some() {
        let _ = settings.save_to(&profile.settings_file());
    }
    if let Some(ref mut c) = settings_child {
        let _ = c.kill();
    }
    if let Some(ref mut c) = switcher_child {
        let _ = c.kill();
    }
    stop_active_shell(&mut active_shell);
    if let Some(srv) = lan_server {
        srv.stop();
    }
    input_hook.stop();
    tray.shutdown();
    for w in &mut wallpapers {
        w.shutdown();
    }
    log_write("DiyarDesk Rust Host exited cleanly");
    0
}

/// Per-theme host-event capability policy (mirrors the legacy `ThemeCapabilities` boundary).
/// Built-in themes may drive host bridges (`moveIcons` remains scoped to `solar-system` on the
/// primary/span wallpaper); custom/imported and unknown theme IDs are denied all privileged events.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ThemeCapabilities {
    allow_move_icons: bool,
    allow_text_focus: bool,
    allow_media_cmd: bool,
    allow_audio_play: bool,
    allow_virtual_icons: bool,
}

impl ThemeCapabilities {
    fn for_builtin(theme_id: &str, owns_icons: bool) -> Self {
        Self {
            allow_move_icons: owns_icons && theme_id.eq_ignore_ascii_case("solar-system"),
            allow_text_focus: true,
            allow_media_cmd: true,
            allow_audio_play: true,
            allow_virtual_icons: true,
        }
    }

    const fn for_custom() -> Self {
        Self {
            allow_move_icons: false,
            allow_text_focus: false,
            allow_media_cmd: false,
            allow_audio_play: false,
            allow_virtual_icons: false,
        }
    }

    fn for_theme(theme_id: &str, owns_icons: bool) -> Self {
        if themes::is_builtin_gl_theme(theme_id) {
            Self::for_builtin(theme_id, owns_icons)
        } else {
            Self::for_custom()
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OutboxAction {
    MoveIcons,
    RestoreIcons,
    TextFocus,
    MediaCmd,
    AudioPlay,
    VirtualIcons,
    VirtualBarCollapsed,
    Blocked(&'static str),
    Ignore,
}

fn classify_outbox_event(ev_type: &str, caps: ThemeCapabilities, is_primary: bool) -> OutboxAction {
    match ev_type {
        "moveIcons" if is_primary => {
            if caps.allow_move_icons {
                OutboxAction::MoveIcons
            } else {
                OutboxAction::RestoreIcons
            }
        }
        "moveIcons" => OutboxAction::Ignore,
        "textFocus" | "uiTextFocus" => {
            if caps.allow_text_focus {
                OutboxAction::TextFocus
            } else {
                OutboxAction::Blocked("textFocus")
            }
        }
        "mediaCmd" => {
            if caps.allow_media_cmd {
                OutboxAction::MediaCmd
            } else {
                OutboxAction::Blocked("mediaCmd")
            }
        }
        "audioPlay" => {
            if caps.allow_audio_play {
                OutboxAction::AudioPlay
            } else {
                OutboxAction::Blocked("audioPlay")
            }
        }
        "virtualIcons" => {
            if caps.allow_virtual_icons {
                OutboxAction::VirtualIcons
            } else {
                OutboxAction::Blocked("virtualIcons")
            }
        }
        "virtualBarCollapsed" => {
            if caps.allow_virtual_icons {
                OutboxAction::VirtualBarCollapsed
            } else {
                OutboxAction::Blocked("virtualBarCollapsed")
            }
        }
        _ => OutboxAction::Ignore,
    }
}

/// What this host lets the engine do: move desktop icons and show the in-wallpaper
/// "Pause icons" button (first wallpaper only, which owns the desktop icons), the UI language,
/// and the monitor's work-area insets (taskbar / docked shells) so the button stays visible.
fn host_caps_json(w: &WallpaperWindow, owns_icons: bool, lang: &str) -> String {
    json!({
        "t": "hostCaps",
        "moveIcons": owns_icons,
        "orbitUi": owns_icons,
        "lang": lang,
        "workInsets": monitor_work_insets(&w.monitor),
        "hwnd": w.hwnd.0 as isize,
    })
    .to_string()
}

fn spawn_wallpapers(settings: &Settings, themes_dir: &Path) -> Vec<WallpaperWindow> {
    let monitors = enumerate_monitors();
    let targets: Vec<(MonitorRect, bool)> = match settings.display_mode.as_str() {
        "span" if monitors.len() > 1 => vec![(virtual_desktop_span(), false)],
        "independent" => monitors.into_iter().map(|m| (m, false)).collect(),
        "duplicate" => monitors.into_iter().map(|m| (m, true)).collect(),
        _ => monitors.into_iter().take(1).map(|m| (m, false)).collect(),
    };

    let settings_msg = settings.settings_message();
    let trans_msg = settings.transition_message();
    let virt_msg = settings.virtual_state_message();
    let env_msg = environment_json(settings.solar_sync);
    let vid_rate = settings
        .params_for(&settings.theme)
        .get("speed")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0) as f32;

    let mut out = Vec::new();
    for (mon, dup) in targets {
        match WallpaperWindow::create(mon, false, settings.low_mode, dup) {
            Ok(mut w) => {
                w.load_theme(
                    &settings.theme,
                    themes_dir,
                    &settings_msg,
                    &trans_msg,
                    settings.prefer_mpv,
                    vid_rate,
                );
                w.post_json(&virt_msg);
                w.post_json(&env_msg);
                out.push(w);
            }
            Err(e) => log_write(&format!("Wallpaper spawn failed: {}", e)),
        }
    }
    out
}

fn reload_all_wallpapers(
    settings: &Settings,
    themes_dir: &Path,
    wallpapers: &mut [WallpaperWindow],
) {
    let settings_msg = settings.settings_message();
    let trans_msg = settings.transition_message();
    let vid_rate = settings
        .params_for(&settings.theme)
        .get("speed")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0) as f32;
    for w in wallpapers.iter_mut() {
        w.load_theme(
            &settings.theme,
            themes_dir,
            &settings_msg,
            &trans_msg,
            settings.prefer_mpv,
            vid_rate,
        );
    }
}

fn switch_theme(
    new_theme: &str,
    themes_dir: &Path,
    settings: &mut Settings,
    wallpapers: &mut [WallpaperWindow],
    orbital_mover: &mut OrbitalIconMover,
    save_due: &mut Option<Instant>,
) {
    if !new_theme.eq_ignore_ascii_case("solar-system") {
        orbital_mover.restore();
    }
    settings.theme = new_theme.to_string();
    *save_due = Some(Instant::now() + Duration::from_millis(600));
    reload_all_wallpapers(settings, themes_dir, wallpapers);
}

/// Switches to the next/previous ready theme and shows the self-fading OSD toast.
/// Returns the new theme id (`None` when fewer than two themes are available).
#[allow(clippy::too_many_arguments)]
fn cycle_theme(
    forward: bool,
    resources_dir: &Path,
    themes_dir: &Path,
    settings: &mut Settings,
    i18n: &I18n,
    wallpapers: &mut [WallpaperWindow],
    orbital_mover: &mut OrbitalIconMover,
    save_due: &mut Option<Instant>,
) -> Option<String> {
    let ids = themes::ready_theme_ids(resources_dir, themes_dir);
    if ids.len() < 2 {
        return None;
    }
    let idx = ids
        .iter()
        .position(|id| id.eq_ignore_ascii_case(&settings.theme))
        .unwrap_or(0);
    let next_idx = if forward {
        (idx + 1) % ids.len()
    } else {
        (idx + ids.len() - 1) % ids.len()
    };
    let next_id = ids[next_idx].clone();
    switch_theme(
        &next_id,
        themes_dir,
        settings,
        wallpapers,
        orbital_mover,
        save_due,
    );
    let loc = i18n.theme_name(&next_id, &next_id);
    // Quick, self-fading native OSD instead of a notification-center balloon.
    crate::osd::show_osd(&loc, &format!("‹  {} / {}  ›", next_idx + 1, ids.len()));
    Some(next_id)
}

#[allow(clippy::too_many_arguments)]
fn handle_tray_event(
    ev: TrayEvent,
    resources_dir: &Path,
    profile: &InstallProfile,
    settings: &mut Settings,
    i18n: &mut I18n,
    wallpapers: &mut Vec<WallpaperWindow>,
    manual_pause: &mut bool,
    session_locked: &mut bool,
    running: &mut bool,
    save_due: &mut Option<Instant>,
    settings_child: &mut Option<Child>,
    switcher_child: &mut Option<Child>,
    job: Option<&ChildJob>,
    orbital_mover: &mut OrbitalIconMover,
) {
    let themes_dir = profile.themes_dir();
    match ev {
        TrayEvent::OpenSettings => {
            spawn_ui_child(settings_child, "--ui-settings", resources_dir, job);
        }
        TrayEvent::OpenSwitcher => {
            spawn_ui_child(switcher_child, "--ui-switcher", resources_dir, job);
        }
        TrayEvent::NextTheme | TrayEvent::PrevTheme => {
            let _ = cycle_theme(
                matches!(ev, TrayEvent::NextTheme),
                resources_dir,
                &themes_dir,
                settings,
                i18n,
                wallpapers,
                orbital_mover,
                save_due,
            );
        }
        TrayEvent::TogglePause => {
            *manual_pause = !*manual_pause;
            // Ctrl+Alt+P has no window of its own: confirm the new state on screen.
            let (key, fb) = if *manual_pause {
                ("wallpaperPausedOsd", "Wallpaper paused")
            } else {
                ("wallpaperResumedOsd", "Wallpaper resumed")
            };
            crate::osd::show_osd(&i18n.ui_or(key, fb), "Ctrl+Alt+P");
        }
        TrayEvent::ToggleLowMode => {
            settings.low_mode = !settings.low_mode;
            for w in wallpapers.iter_mut() {
                w.set_low_mode(settings.low_mode);
            }
            *save_due = Some(Instant::now() + Duration::from_millis(600));
        }
        TrayEvent::ToggleAutoStart => {
            let cur = autostart::is_enabled();
            let _ = autostart::set_enabled(!cur);
        }
        TrayEvent::Reload => {
            reload_all_wallpapers(settings, &themes_dir, wallpapers);
        }
        TrayEvent::DisplayChanged => {
            log_write("Display geometry changed; rebuilding wallpaper windows");
            *wallpapers = spawn_wallpapers(settings, &themes_dir);
        }
        TrayEvent::SessionLocked(locked) => {
            *session_locked = locked;
        }
        TrayEvent::Exit => {
            *running = false;
        }
        TrayEvent::ShowMenu => {}
    }
    let _ = i18n;
}

#[allow(clippy::too_many_arguments)]
fn handle_ipc_request(
    req: &Value,
    resources_dir: &Path,
    profile: &InstallProfile,
    settings: &mut Settings,
    i18n: &mut I18n,
    wallpapers: &mut Vec<WallpaperWindow>,
    manual_pause: &mut bool,
    running: &mut bool,
    save_due: &mut Option<Instant>,
    settings_child: &mut Option<Child>,
    switcher_child: &mut Option<Child>,
    active_shell: &mut Option<(ShellKind, Child)>,
    job: Option<&ChildJob>,
    lan_server: &mut Option<LanSyncServer>,
    lan_handoff_rx: &mut Option<mpsc::Receiver<LanHandoffPayload>>,
    preview_icons_json: &str,
    orbital_mover: &mut OrbitalIconMover,
) -> Value {
    let cmd = req.get("cmd").and_then(|v| v.as_str()).unwrap_or("");
    let themes_dir = profile.themes_dir();

    match cmd {
        "status" => json!({
            "shell": running_shell_name(active_shell),
            "ok": true,
            "app": "DiyarDesk",
            "version": crate::APP_VERSION,
            "engine": "rust-native-opengl33",
            "theme": settings.theme,
            "lang": settings.lang,
            "paused": *manual_pause,
            "lowMode": settings.low_mode,
            "displayMode": settings.display_mode,
            "monitors": wallpapers.len(),
            "ramMb": (current_process_ram_mb() * 10.0).round() / 10.0,
        }),
        "themes" => {
            let ids = themes::ready_theme_ids(resources_dir, &themes_dir);
            json!({ "ok": true, "active": settings.theme, "themes": ids })
        }
        "set-theme" | "theme" => {
            let tid = req
                .get("theme")
                .or_else(|| req.get("id"))
                .and_then(|v| v.as_str())
                .unwrap_or("");
            if !themes::theme_allowed(resources_dir, &themes_dir, tid) {
                return json!({ "ok": false, "error": format!("Unknown theme: {}", tid) });
            }
            switch_theme(
                tid,
                &themes_dir,
                settings,
                wallpapers,
                orbital_mover,
                save_due,
            );
            json!({ "ok": true, "theme": settings.theme })
        }
        "next" | "prev" => {
            let ids = themes::ready_theme_ids(resources_dir, &themes_dir);
            if ids.len() > 1 {
                let idx = ids
                    .iter()
                    .position(|id| id.eq_ignore_ascii_case(&settings.theme))
                    .unwrap_or(0);
                let next_idx = if cmd == "next" {
                    (idx + 1) % ids.len()
                } else {
                    (idx + ids.len() - 1) % ids.len()
                };
                let next_id = ids[next_idx].clone();
                switch_theme(
                    &next_id,
                    &themes_dir,
                    settings,
                    wallpapers,
                    orbital_mover,
                    save_due,
                );
            }
            json!({ "ok": true, "theme": settings.theme })
        }
        "pause" => {
            *manual_pause = true;
            json!({ "ok": true, "paused": true })
        }
        "resume" => {
            *manual_pause = false;
            json!({ "ok": true, "paused": false })
        }
        "toggle-pause" => {
            *manual_pause = !*manual_pause;
            json!({ "ok": true, "paused": *manual_pause })
        }
        "low-mode" => {
            let v = req
                .get("value")
                .and_then(|x| x.as_bool())
                .unwrap_or(!settings.low_mode);
            settings.low_mode = v;
            for w in wallpapers.iter_mut() {
                w.set_low_mode(v);
            }
            *save_due = Some(Instant::now() + Duration::from_millis(600));
            json!({ "ok": true, "lowMode": v })
        }
        "set-param" => {
            let tid = req
                .get("theme")
                .and_then(|v| v.as_str())
                .unwrap_or(&settings.theme)
                .to_string();
            let Some(key) = req.get("key").and_then(|v| v.as_str()) else {
                return json!({ "ok": false, "error": "missing key" });
            };
            let val = req.get("value").cloned().unwrap_or(Value::Null);
            settings
                .params_for_mut(&tid)
                .insert(key.to_string(), val.clone());
            *save_due = Some(Instant::now() + Duration::from_millis(600));
            if tid.eq_ignore_ascii_case(&settings.theme) {
                if key == "speed" {
                    if let Some(r) = val.as_f64() {
                        for w in wallpapers.iter_mut() {
                            w.video.set_rate(r as f32);
                        }
                    }
                }
                let msg = settings.settings_message();
                for w in wallpapers.iter() {
                    w.post_json(&msg);
                }
            }
            json!({ "ok": true })
        }
        "reset-params" => {
            let tid = req
                .get("theme")
                .and_then(|v| v.as_str())
                .unwrap_or(&settings.theme)
                .to_string();
            settings.params.remove(&tid);
            *save_due = Some(Instant::now() + Duration::from_millis(600));
            if tid.eq_ignore_ascii_case(&settings.theme) {
                for w in wallpapers.iter() {
                    w.post_json(r#"{"t":"reset"}"#);
                    w.post_json(&settings.settings_message());
                }
            }
            json!({ "ok": true })
        }
        "set-setting" => {
            let key = req.get("key").and_then(|v| v.as_str()).unwrap_or("");
            let val = req.get("value").cloned().unwrap_or(Value::Null);
            match key {
                "lang" => {
                    if let Some(s) = val.as_str() {
                        settings.lang = s.to_string();
                        i18n.set_lang(s);
                    }
                }
                "displayMode" => {
                    if let Some(s) = val.as_str() {
                        settings.display_mode = s.to_string();
                        settings.normalize();
                        *wallpapers = spawn_wallpapers(settings, &themes_dir);
                    }
                }
                "transitionStyle" => {
                    if let Some(s) = val.as_str() {
                        settings.transition_style = s.to_string();
                        settings.normalize();
                        let tmsg = settings.transition_message();
                        for w in wallpapers.iter() {
                            w.post_json(&tmsg);
                        }
                    }
                }
                "transitionDuration" => {
                    if let Some(f) = val.as_f64() {
                        settings.transition_duration = f;
                        settings.normalize();
                        let tmsg = settings.transition_message();
                        for w in wallpapers.iter() {
                            w.post_json(&tmsg);
                        }
                    }
                }
                "lowMode" => {
                    if let Some(b) = val.as_bool() {
                        settings.low_mode = b;
                        for w in wallpapers.iter_mut() {
                            w.set_low_mode(b);
                        }
                    }
                }
                "disableAutoPause" => {
                    if let Some(b) = val.as_bool() {
                        settings.disable_auto_pause = b;
                    }
                }
                "solarSync" => {
                    if let Some(b) = val.as_bool() {
                        settings.solar_sync = b;
                        let emsg = environment_json(b);
                        for w in wallpapers.iter() {
                            w.post_json(&emsg);
                        }
                    }
                }
                "windowAware" => {
                    if let Some(b) = val.as_bool() {
                        settings.window_aware = b;
                    }
                }
                "iconIslands" => {
                    if let Some(b) = val.as_bool() {
                        settings.icon_islands = b;
                        let smsg = settings.settings_message();
                        for w in wallpapers.iter() {
                            w.post_json(&smsg);
                        }
                    }
                }
                "systemBridge" => {
                    if let Some(b) = val.as_bool() {
                        settings.system_bridge = b;
                    }
                }
                "preferMpv" => {
                    if let Some(b) = val.as_bool() {
                        settings.prefer_mpv = b;
                    }
                }
                "focusRulesEnabled" => {
                    if let Some(b) = val.as_bool() {
                        settings.focus_rules_enabled = b;
                    }
                }
                "focusRuleApps" => {
                    if let Some(s) = val.as_str() {
                        settings.focus_rule_apps = s.to_string();
                    }
                }
                "playlistEnabled" => {
                    if let Some(b) = val.as_bool() {
                        settings.playlist_enabled = b;
                    }
                }
                "playlistIntervalMin" => {
                    if let Some(n) = val.as_i64() {
                        settings.playlist_interval_min = n as i32;
                        settings.normalize();
                    }
                }
                _ => {
                    settings.extra.insert(key.to_string(), val);
                }
            }
            *save_due = Some(Instant::now() + Duration::from_millis(600));
            json!({ "ok": true })
        }
        "next-theme" | "prev-theme" => {
            match cycle_theme(
                cmd == "next-theme",
                resources_dir,
                &themes_dir,
                settings,
                i18n,
                wallpapers,
                orbital_mover,
                save_due,
            ) {
                Some(id) => json!({ "ok": true, "theme": id }),
                None => json!({ "ok": false, "error": "no other theme available" }),
            }
        }
        "reload" => {
            reload_all_wallpapers(settings, &themes_dir, wallpapers);
            json!({ "ok": true })
        }
        "settings" => {
            spawn_ui_child(settings_child, "--ui-settings", resources_dir, job);
            json!({ "ok": true })
        }
        "switcher" => {
            spawn_ui_child(switcher_child, "--ui-switcher", resources_dir, job);
            json!({ "ok": true })
        }
        "get-icons" => json!({
            "ok": true,
            "preview": serde_json::from_str::<Value>(preview_icons_json).unwrap_or(Value::Null),
        }),
        "save-icons" => {
            let key = wallpapers
                .first()
                .map(|w| w.monitor.resolution_key())
                .unwrap_or_else(|| "1920x1080".into());
            match save_icon_snapshot(&profile.snapshots_file(), &key) {
                Ok(count) => json!({ "ok": true, "count": count, "screen": key }),
                Err(e) => json!({ "ok": false, "error": e }),
            }
        }
        "restore-icons" => {
            let key = wallpapers
                .first()
                .map(|w| w.monitor.resolution_key())
                .unwrap_or_else(|| "1920x1080".into());
            match restore_icon_snapshot(&profile.snapshots_file(), &key) {
                Ok(count) => json!({ "ok": true, "count": count, "screen": key }),
                Err(e) => json!({ "ok": false, "error": e }),
            }
        }
        "apply-preset" => {
            let Some(p) = req.get("path").and_then(|v| v.as_str()) else {
                return json!({ "ok": false, "error": "missing path" });
            };
            match settings.apply_preset_file(Path::new(p), |id| {
                themes::theme_allowed(resources_dir, &themes_dir, id)
            }) {
                Ok((tid, name)) => {
                    switch_theme(
                        &tid,
                        &themes_dir,
                        settings,
                        wallpapers,
                        orbital_mover,
                        save_due,
                    );
                    json!({ "ok": true, "theme": tid, "name": name })
                }
                Err(e) => json!({ "ok": false, "error": e }),
            }
        }
        "lan-status" => {
            if let Some(ref srv) = lan_server {
                let s = srv.snapshot();
                json!({
                    "ok": true,
                    "active": s.active,
                    "url": s.url,
                    "pin": s.pin,
                    "pairUri": s.pair_uri,
                    "remainingSecs": s.remaining_secs,
                })
            } else {
                json!({ "ok": true, "active": false })
            }
        }
        "lan-start" => {
            if let Some(old) = lan_server.take() {
                old.stop();
            }
            match LanSyncServer::start(
                settings.theme.clone(),
                Value::Object(settings.params_for(&settings.theme)),
                themes_dir,
            ) {
                Ok((srv, hrx)) => {
                    let s = srv.snapshot();
                    *lan_server = Some(srv);
                    *lan_handoff_rx = Some(hrx);
                    json!({
                        "ok": true,
                        "active": s.active,
                        "url": s.url,
                        "pin": s.pin,
                        "pairUri": s.pair_uri,
                        "remainingSecs": s.remaining_secs,
                    })
                }
                Err(e) => json!({ "ok": false, "error": e }),
            }
        }
        "lan-stop" => {
            if let Some(old) = lan_server.take() {
                old.stop();
            }
            *lan_handoff_rx = None;
            json!({ "ok": true, "active": false })
        }
        "caelestia" | "ml4w" | "ambxst" => {
            let kind = ShellKind::parse(cmd).unwrap();
            let action = req
                .get("action")
                .and_then(|v| v.as_str())
                .unwrap_or("status")
                .to_lowercase();
            let currently_running = is_shell_running(active_shell, kind);
            let want_on = match action.as_str() {
                "on" | "enable" | "show" | "start" => Some(true),
                "off" | "disable" | "hide" | "stop" => Some(false),
                "toggle" => Some(!currently_running),
                _ => None,
            };
            if action == "restart" {
                // Shells read their options once at start-up: persist pending changes first,
                // then relaunch the running shell so new settings take effect.
                if currently_running {
                    let _ = settings.save_to(&profile.settings_file());
                    *save_due = None;
                    stop_active_shell(active_shell);
                    launch_shell(active_shell, kind, resources_dir, job);
                }
            } else if let Some(enable) = want_on {
                for k in [ShellKind::Ambxst, ShellKind::Ml4w, ShellKind::Caelestia] {
                    settings.extra.insert(
                        k.settings_enabled_key().to_string(),
                        json!(enable && k == kind),
                    );
                }
                if enable {
                    launch_shell(active_shell, kind, resources_dir, job);
                } else if is_shell_running(active_shell, kind) {
                    stop_active_shell(active_shell);
                }
                *save_due = Some(Instant::now() + Duration::from_millis(400));
            }
            json!({
                "ok": true,
                "shell": kind.as_str(),
                "active": is_shell_running(active_shell, kind),
            })
        }
        "quit" | "exit" => {
            *running = false;
            json!({ "ok": true })
        }
        other => json!({ "ok": false, "error": format!("unknown command: {}", other) }),
    }
}

fn spawn_ui_child(
    slot: &mut Option<Child>,
    flag: &str,
    resources_dir: &Path,
    job: Option<&ChildJob>,
) {
    if let Some(ref mut existing) = slot {
        if let Ok(None) = existing.try_wait() {
            // Already open: restore and bring the existing window to the foreground.
            crate::shells::sys::bring_process_to_front(existing.id());
            return;
        }
    }
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if let Ok(child) = Command::new(exe).arg(flag).arg(resources_dir).spawn() {
        if let Some(j) = job {
            j.assign(&child);
        }
        *slot = Some(child);
    }
}

/// Name of the desktop shell child that is currently alive (`None` if none / it exited).
fn running_shell_name(slot: &mut Option<(ShellKind, Child)>) -> Option<&'static str> {
    if let Some((k, ref mut child)) = slot {
        if let Ok(None) = child.try_wait() {
            return Some(k.as_str());
        }
        *slot = None;
    }
    None
}

fn is_shell_running(slot: &mut Option<(ShellKind, Child)>, kind: ShellKind) -> bool {
    if let Some((k, ref mut child)) = slot {
        if let Ok(None) = child.try_wait() {
            return *k == kind;
        }
        *slot = None;
    }
    false
}

fn stop_active_shell(slot: &mut Option<(ShellKind, Child)>) {
    if let Some((_, mut child)) = slot.take() {
        // Close gracefully first so the shell restores a hidden taskbar, removes window gaps
        // and releases its AppBar reservation; force-kill only if it does not exit in time.
        if crate::shells::sys::request_close_process_window(child.id()) {
            let deadline = Instant::now() + Duration::from_millis(1500);
            while Instant::now() < deadline {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(30));
            }
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

fn launch_shell(
    slot: &mut Option<(ShellKind, Child)>,
    kind: ShellKind,
    resources_dir: &Path,
    job: Option<&ChildJob>,
) {
    if is_shell_running(slot, kind) {
        return;
    }
    stop_active_shell(slot);
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    if let Ok(child) = Command::new(exe)
        .arg("--ui-shell")
        .arg(kind.as_str())
        .arg(resources_dir)
        .spawn()
    {
        if let Some(j) = job {
            j.assign(&child);
        }
        log_write(&format!(
            "Launched pure-Rust desktop shell: {}",
            kind.as_str()
        ));
        *slot = Some((kind, child));
    }
}

fn show_welcome_once(profile: &InstallProfile, tray: &TrayHost, i18n: &I18n) {
    let flag = profile.data_dir.join("welcome.shown");
    if flag.exists() {
        return;
    }
    let hotkey_str = if tray.hotkeys_ok {
        i18n.host("welcomeHotkey")
    } else {
        String::new()
    };
    let title = i18n.host("welcomeTitle");
    let body = i18n.fmt_host("welcomeBody", &[("hotkey", &hotkey_str)]);
    tray.show_balloon(&title, &body);
    let _ = std::fs::write(
        &flag,
        Zoned::now().strftime("%Y-%m-%d %H:%M:%S").to_string(),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn theme_capabilities_gate_custom_and_builtin_outbox_events() {
        let solar_primary = ThemeCapabilities::for_theme("solar-system", true);
        assert!(solar_primary.allow_move_icons);
        assert_eq!(
            classify_outbox_event("moveIcons", solar_primary, true),
            OutboxAction::MoveIcons
        );
        assert_eq!(
            classify_outbox_event("moveIcons", solar_primary, false),
            OutboxAction::Ignore
        );

        let solar_secondary = ThemeCapabilities::for_theme("solar-system", false);
        assert!(!solar_secondary.allow_move_icons);
        assert_eq!(
            classify_outbox_event("moveIcons", solar_secondary, false),
            OutboxAction::Ignore
        );

        let other_builtin = ThemeCapabilities::for_theme("lull-focus", true);
        assert!(!other_builtin.allow_move_icons);
        assert_eq!(
            classify_outbox_event("moveIcons", other_builtin, true),
            OutboxAction::RestoreIcons
        );
        assert_eq!(
            classify_outbox_event("mediaCmd", other_builtin, true),
            OutboxAction::MediaCmd
        );
        assert_eq!(
            classify_outbox_event("textFocus", other_builtin, true),
            OutboxAction::TextFocus
        );
        assert_eq!(
            classify_outbox_event("uiTextFocus", other_builtin, true),
            OutboxAction::TextFocus
        );
        assert_eq!(
            classify_outbox_event("audioPlay", other_builtin, true),
            OutboxAction::AudioPlay
        );
        assert_eq!(
            classify_outbox_event("virtualIcons", other_builtin, true),
            OutboxAction::VirtualIcons
        );
        assert_eq!(
            classify_outbox_event("virtualBarCollapsed", other_builtin, true),
            OutboxAction::VirtualBarCollapsed
        );

        let custom = ThemeCapabilities::for_theme("custom-shader", true);
        assert_eq!(custom, ThemeCapabilities::for_custom());
        assert_eq!(
            classify_outbox_event("moveIcons", custom, true),
            OutboxAction::RestoreIcons
        );
        assert_eq!(
            classify_outbox_event("textFocus", custom, true),
            OutboxAction::Blocked("textFocus")
        );
        assert_eq!(
            classify_outbox_event("uiTextFocus", custom, true),
            OutboxAction::Blocked("textFocus")
        );
        assert_eq!(
            classify_outbox_event("mediaCmd", custom, true),
            OutboxAction::Blocked("mediaCmd")
        );
        assert_eq!(
            classify_outbox_event("audioPlay", custom, true),
            OutboxAction::Blocked("audioPlay")
        );
        assert_eq!(
            classify_outbox_event("virtualIcons", custom, true),
            OutboxAction::Blocked("virtualIcons")
        );
        assert_eq!(
            classify_outbox_event("virtualBarCollapsed", custom, true),
            OutboxAction::Blocked("virtualBarCollapsed")
        );
        assert_eq!(
            classify_outbox_event("unknownEvent", custom, true),
            OutboxAction::Ignore
        );

        // Unknown non-builtin IDs fail closed to custom policy.
        assert_eq!(
            ThemeCapabilities::for_theme("unregistered-theme", true),
            ThemeCapabilities::for_custom()
        );
    }
}
