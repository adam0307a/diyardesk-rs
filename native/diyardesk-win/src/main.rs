#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use diyardesk_win::daemon::{run_daemon, DaemonOptions};
use diyardesk_win::ipc::send_ipc_request;
use diyardesk_win::profile::{resolve_resources_dir, InstallProfile};
use diyardesk_win::shells::ShellKind;
use diyardesk_win::tray::{signal_named_event, InstanceGuards};
use diyardesk_win::{ui_settings, ui_switcher};
use serde_json::json;
use std::path::PathBuf;
use std::time::{Duration, Instant};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let profile = InstallProfile::current().clone();

    // Quick flag scans
    let mut cli_res_dir: Option<PathBuf> = None;
    let mut preset_path: Option<PathBuf> = None;
    let mut open_settings = false;
    let mut autostart_launch = false;
    let mut screensaver = false;

    let mut i = 0usize;
    while i < args.len() {
        let a = args[i].as_str();
        let low = a.to_lowercase();
        match low.as_str() {
            "--exit" => {
                signal_named_event(&profile.exit_event_name());
                return;
            }
            "--exit-installed" => {
                let code = handle_exit_installed(&profile);
                std::process::exit(code);
            }
            "--menu" => {
                signal_named_event(&profile.menu_event_name());
                return;
            }
            "--settings" | "/c" => {
                // Hand our user-granted foreground rights to the daemon so it can raise the
                // (new or already open) Settings window instead of flashing the taskbar.
                diyardesk_win::shells::sys::allow_any_foreground();
                if signal_named_event(&profile.settings_event_name()) {
                    return;
                }
                open_settings = true;
            }
            "/p" => {
                // Windows Screen Saver preview dialog — silent no-op.
                return;
            }
            "/s" | "-s" | "--screensaver" => {
                screensaver = true;
            }
            "--autostart" => {
                autostart_launch = true;
            }
            "--ui-settings" => {
                let res_override = args.get(i + 1).map(PathBuf::from);
                let res_dir = resolve_resources_dir(res_override.as_deref());
                if let Err(e) = ui_settings::run_settings_window(res_dir) {
                    diyardesk_win::profile::log_write(&e);
                }
                return;
            }
            "--ui-switcher" => {
                let res_override = args.get(i + 1).map(PathBuf::from);
                let res_dir = resolve_resources_dir(res_override.as_deref());
                if let Err(e) = ui_switcher::run_switcher_window(res_dir) {
                    diyardesk_win::profile::log_write(&e);
                }
                return;
            }
            "--ui-shell" => {
                let kind_s = args.get(i + 1).map(|s| s.as_str()).unwrap_or("ambxst");
                let res_override = args.get(i + 2).map(PathBuf::from);
                let res_dir = resolve_resources_dir(res_override.as_deref());
                if let Some(kind) = ShellKind::parse(kind_s) {
                    if let Err(e) = diyardesk_win::shells::run_shell_window(kind, res_dir) {
                        diyardesk_win::profile::log_write(&e);
                    }
                }
                return;
            }
            "--plugin-host" => {
                let pipe_name = args.get(i + 1).map(|s| s.as_str()).unwrap_or("");
                let shm_name = args.get(i + 2).map(|s| s.as_str()).unwrap_or("");
                let code = diyardesk_win::plugin_host::run_plugin_host_child(pipe_name, shm_name);
                std::process::exit(code);
            }
            "--ctl" => {
                let code = handle_ctl_cli(&profile, &args[i + 1..]);
                std::process::exit(code);
            }
            "--apply-preset" => {
                if let Some(p) = args.get(i + 1) {
                    preset_path = Some(PathBuf::from(p));
                    i += 1;
                }
            }
            "--legacy" | "--defview" | "--debug" => {}
            _ => {
                if low.ends_with(".deskland-preset") {
                    preset_path = Some(PathBuf::from(a));
                } else if !a.starts_with('-') && !a.starts_with('/') {
                    let p = PathBuf::from(a);
                    if p.is_dir() {
                        cli_res_dir = Some(p);
                    }
                }
            }
        }
        i += 1;
    }

    let resources_dir = resolve_resources_dir(cli_res_dir.as_deref());
    let should_open_settings =
        open_settings || (!autostart_launch && !screensaver && preset_path.is_none());
    let code = run_daemon(DaemonOptions {
        resources_dir,
        open_settings_on_start: should_open_settings,
        autostart_launch,
        screensaver,
        preset_to_apply: preset_path,
    });
    std::process::exit(code);
}

fn handle_exit_installed(profile: &InstallProfile) -> i32 {
    signal_named_event(&profile.exit_event_name());
    let deadline = Instant::now() + Duration::from_secs(6);
    while Instant::now() < deadline {
        match InstanceGuards::acquire(profile) {
            Ok(Some(_)) => return 0, // Previous instance released mutex!
            _ => std::thread::sleep(Duration::from_millis(120)),
        }
    }
    3
}

fn handle_ctl_cli(profile: &InstallProfile, rest: &[String]) -> i32 {
    attach_parent_console();
    let mut json_out = false;
    let mut positional: Vec<&str> = Vec::new();
    for arg in rest {
        if arg == "--json" {
            json_out = true;
        } else {
            positional.push(arg.as_str());
        }
    }
    let cmd = positional.first().copied().unwrap_or("status");
    let req = match cmd {
        "set-theme" | "theme" if positional.len() >= 2 => {
            json!({ "cmd": "set-theme", "theme": positional[1] })
        }
        "low-mode" if positional.len() >= 2 => {
            let on = matches!(positional[1], "1" | "true" | "on");
            json!({ "cmd": "low-mode", "value": on })
        }
        "apply-preset" if positional.len() >= 2 => {
            json!({ "cmd": "apply-preset", "path": positional[1] })
        }
        "caelestia" | "ml4w" | "ambxst" => {
            let action = positional.get(1).copied().unwrap_or("status");
            json!({ "cmd": cmd, "action": action })
        }
        other => json!({ "cmd": other }),
    };

    match send_ipc_request(&profile.ipc_pipe_name(), &req, 3000) {
        Ok(resp) => {
            if json_out {
                println!("{}", resp);
            } else {
                println!(
                    "{}",
                    serde_json::to_string_pretty(&resp).unwrap_or_else(|_| resp.to_string())
                );
            }
            if resp.get("ok").and_then(|v| v.as_bool()).unwrap_or(false) {
                0
            } else {
                1
            }
        }
        Err(e) => {
            if json_out {
                println!("{}", json!({ "ok": false, "error": e }));
            } else {
                eprintln!("{}", e);
            }
            2
        }
    }
}

#[cfg(windows)]
fn attach_parent_console() {
    // Allow `--ctl` commands to print stdout/stderr cleanly in PowerShell/CMD even under windows_subsystem = "windows".
    #[link(name = "kernel32")]
    extern "system" {
        fn AttachConsole(dwProcessId: u32) -> i32;
    }
    unsafe {
        let _ = AttachConsole(u32::MAX); // ATTACH_PARENT_PROCESS
    }
}

#[cfg(not(windows))]
fn attach_parent_console() {}
