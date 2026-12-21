use jiff::{Timestamp, Zoned};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
const CRASH_WINDOW_SECS: i64 = 120;
const MAX_CRASH_STREAK: u32 = 2;

#[derive(Clone, Debug)]
pub struct InstallProfile {
    pub data_dir: PathBuf,
    pub isolated: bool,
    pub instance_suffix: String,
}

static PROFILE: OnceLock<InstallProfile> = OnceLock::new();
static LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

impl InstallProfile {
    pub fn current() -> &'static InstallProfile {
        PROFILE.get_or_init(Self::detect)
    }

    pub fn from_override(override_dir: Option<&Path>) -> InstallProfile {
        if let Some(dir) = override_dir {
            let full = fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
            let clean = full
                .to_string_lossy()
                .trim_end_matches(['\\', '/'])
                .to_uppercase();
            let mut hasher = Sha256::new();
            hasher.update(clean.as_bytes());
            let hex = hex_lower(&hasher.finalize());
            let suffix = format!("_Preview_{}", &hex[..24]);
            InstallProfile {
                data_dir: dir.to_path_buf(),
                isolated: true,
                instance_suffix: suffix,
            }
        } else {
            let local_app_data = std::env::var_os("LOCALAPPDATA")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from("."));
            InstallProfile {
                data_dir: local_app_data.join("DesklandPreview"),
                isolated: false,
                instance_suffix: "_Preview".to_string(),
            }
        }
    }

    fn detect() -> InstallProfile {
        let env_dir = std::env::var("DESKLAND_PROFILE_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        Self::from_override(env_dir.as_deref())
    }

    pub fn mutex_name(&self) -> String {
        format!("DesklandHost_Singleton{}", self.instance_suffix)
    }

    pub fn exit_event_name(&self) -> String {
        format!("DesklandHost_Exit{}", self.instance_suffix)
    }

    pub fn menu_event_name(&self) -> String {
        format!("DesklandHost_Menu{}", self.instance_suffix)
    }

    pub fn settings_event_name(&self) -> String {
        format!("DesklandHost_Settings{}", self.instance_suffix)
    }

    pub fn ipc_pipe_name(&self) -> String {
        format!(r"\\.\pipe\DiyarDesk_IPC{}", self.instance_suffix)
    }

    pub fn log_file(&self) -> PathBuf {
        self.data_dir.join("host.log")
    }

    pub fn settings_file(&self) -> PathBuf {
        self.data_dir.join("settings.json")
    }

    pub fn themes_dir(&self) -> PathBuf {
        self.data_dir.join("themes")
    }

    pub fn audio_dir(&self) -> PathBuf {
        self.data_dir.join("audio")
    }

    pub fn snapshots_file(&self) -> PathBuf {
        self.data_dir.join("icon-snapshots.json")
    }
}

pub fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

/// Resolves the `resources/` directory (containing `themes.json`, `i18n/`, `thumbs/`)
/// and exports `DESKLAND_RESOURCES` into the process environment for `diyardesk_gl`.
pub fn resolve_resources_dir(cli_override: Option<&Path>) -> PathBuf {
    if let Some(p) = cli_override {
        if p.join("themes.json").exists() {
            set_resources_env(p);
            return p.to_path_buf();
        }
    }
    if let Ok(env_path) = std::env::var("DESKLAND_RESOURCES") {
        let p = PathBuf::from(env_path.trim());
        if p.join("themes.json").exists() {
            return p;
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        if let Some(exe_dir) = exe.parent() {
            let candidates = [
                exe_dir.join("resources"),
                exe_dir.join("..").join("resources"),
                exe_dir.join("..").join("..").join("resources"),
                exe_dir.join("..").join("..").join("..").join("resources"),
            ];
            for c in &candidates {
                if c.join("themes.json").exists() {
                    let resolved = fs::canonicalize(c).unwrap_or_else(|_| c.clone());
                    set_resources_env(&resolved);
                    return resolved;
                }
            }
        }
    }
    let cwd_res = PathBuf::from("resources");
    if cwd_res.join("themes.json").exists() {
        let resolved = fs::canonicalize(&cwd_res).unwrap_or(cwd_res);
        set_resources_env(&resolved);
        return resolved;
    }
    // A lone DiyarDesk.exe (copied to the desktop, no `resources/` beside it): unpack the
    // copy built into the executable into the profile folder and use that.
    let unpacked = InstallProfile::current().data_dir.join("resources");
    match unpack_embedded_resources(&unpacked) {
        Ok(()) => {
            set_resources_env(&unpacked);
            unpacked
        }
        Err(e) => {
            log_write(&format!("embedded resources unpack failed: {e}"));
            PathBuf::from("resources")
        }
    }
}

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/embedded_resources.rs"));
}

const EMBED_STAMP_FILE: &str = ".embedded-stamp";

/// Writes the resources built into the executable to `dir`. Skipped when `dir` already holds
/// this build's copy (same content stamp); rewritten after an update changed them.
pub fn unpack_embedded_resources(dir: &Path) -> std::io::Result<()> {
    let stamp_path = dir.join(EMBED_STAMP_FILE);
    let current = fs::read_to_string(&stamp_path).unwrap_or_default();
    if current.trim() == embedded::STAMP && dir.join("themes.json").exists() {
        return Ok(());
    }
    if embedded::FILES.is_empty() {
        return Err(std::io::Error::other("no resources embedded in this build"));
    }
    for (rel, bytes) in embedded::FILES {
        let target = dir.join(rel);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&target, bytes)?;
    }
    // Written last: an interrupted unpack is redone on the next start.
    fs::write(&stamp_path, embedded::STAMP)?;
    Ok(())
}

fn set_resources_env(path: &Path) {
    // Strip Windows extended-length prefix \\?\ so C/Rust code expecting standard paths works cleanly.
    let s = path.to_string_lossy();
    let clean = s.strip_prefix(r"\\?\").unwrap_or(&s);
    std::env::set_var("DESKLAND_RESOURCES", clean);
}

pub fn log_write(msg: &str) {
    let lock = LOG_LOCK.get_or_init(|| Mutex::new(()));
    let _guard = lock.lock().ok();
    let profile = InstallProfile::current();
    let _ = fs::create_dir_all(&profile.data_dir);
    let path = profile.log_file();
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() >= MAX_LOG_BYTES {
            let backup = profile.data_dir.join("host.log.1");
            let _ = fs::remove_file(&backup);
            let _ = fs::rename(&path, &backup);
        }
    }
    let now = Zoned::now();
    let stamp = format!(
        "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
        now.year(),
        now.month(),
        now.day(),
        now.hour(),
        now.minute(),
        now.second(),
        now.millisecond()
    );
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(f, "[{}] {}", stamp, msg);
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct SentinelState {
    #[serde(default)]
    streak: u32,
    #[serde(default)]
    last_start_unix: i64,
    #[serde(default)]
    stable: bool,
}

pub struct StartupCrashSentinel;

impl StartupCrashSentinel {
    fn path_in(data_dir: &Path) -> PathBuf {
        data_dir.join("startup-sentinel.json")
    }

    /// Marks startup begin. Returns `true` if safe mode should be entered due to rapid consecutive crashes.
    pub fn mark_starting_in(data_dir: &Path) -> bool {
        let path = Self::path_in(data_dir);
        let now = Timestamp::now().as_second();
        let mut st: SentinelState = fs::read_to_string(&path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();

        if !st.stable
            && st.last_start_unix > 0
            && (now - st.last_start_unix).abs() <= CRASH_WINDOW_SECS
        {
            st.streak = st.streak.saturating_add(1);
        } else {
            st.streak = 0;
        }
        st.last_start_unix = now;
        st.stable = false;

        let _ = fs::create_dir_all(data_dir);
        if let Ok(json) = serde_json::to_string(&st) {
            let _ = fs::write(&path, json);
        }
        st.streak >= MAX_CRASH_STREAK
    }

    pub fn mark_stable_in(data_dir: &Path) {
        let path = Self::path_in(data_dir);
        let st = SentinelState {
            streak: 0,
            last_start_unix: Timestamp::now().as_second(),
            stable: true,
        };
        let _ = fs::create_dir_all(data_dir);
        if let Ok(json) = serde_json::to_string(&st) {
            let _ = fs::write(&path, json);
        }
    }

    pub fn mark_starting() -> bool {
        Self::mark_starting_in(&InstallProfile::current().data_dir)
    }

    pub fn mark_stable() {
        Self::mark_stable_in(&InstallProfile::current().data_dir);
    }
}

pub fn export_diagnostics_zip(
    dest_zip: &Path,
    settings_json: &serde_json::Value,
    themes_summary: &serde_json::Value,
) -> Result<(), String> {
    let profile = InstallProfile::current();
    let file = fs::File::create(dest_zip).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);

    let sanitized = sanitize_json_for_diagnostics(settings_json);
    zip.start_file("settings.json", opts)
        .map_err(|e| e.to_string())?;
    zip.write_all(
        serde_json::to_string_pretty(&sanitized)
            .unwrap_or_else(|_| "{}".into())
            .as_bytes(),
    )
    .map_err(|e| e.to_string())?;

    zip.start_file("themes-summary.json", opts)
        .map_err(|e| e.to_string())?;
    zip.write_all(
        serde_json::to_string_pretty(themes_summary)
            .unwrap_or_else(|_| "{}".into())
            .as_bytes(),
    )
    .map_err(|e| e.to_string())?;

    let sys_info = serde_json::json!({
        "app": "DiyarDesk",
        "version": crate::APP_VERSION,
        "engine": "rust-native-opengl33",
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "isolated": profile.isolated,
        "timestamp": Zoned::now().strftime("%Y-%m-%dT%H:%M:%S%:z").to_string(),
    });
    zip.start_file("system-info.json", opts)
        .map_err(|e| e.to_string())?;
    zip.write_all(
        serde_json::to_string_pretty(&sys_info)
            .unwrap_or_else(|_| "{}".into())
            .as_bytes(),
    )
    .map_err(|e| e.to_string())?;

    for log_name in ["host.log", "host.log.1"] {
        let lp = profile.data_dir.join(log_name);
        if let Ok(bytes) = fs::read(&lp) {
            zip.start_file(log_name, opts).map_err(|e| e.to_string())?;
            zip.write_all(&bytes).map_err(|e| e.to_string())?;
        }
    }

    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

fn sanitize_json_for_diagnostics(v: &serde_json::Value) -> serde_json::Value {
    match v {
        serde_json::Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, val) in map {
                let kl = k.to_lowercase();
                if kl.contains("token")
                    || kl.contains("secret")
                    || kl.contains("password")
                    || kl.contains("key")
                {
                    out.insert(k.clone(), serde_json::Value::String("<redacted>".into()));
                } else {
                    out.insert(k.clone(), sanitize_json_for_diagnostics(val));
                }
            }
            serde_json::Value::Object(out)
        }
        serde_json::Value::Array(arr) => {
            serde_json::Value::Array(arr.iter().map(sanitize_json_for_diagnostics).collect())
        }
        other => other.clone(),
    }
}

#[cfg(windows)]
pub mod autostart {
    use super::log_write;
    use super::InstallProfile;
    use std::ffi::OsStr;
    use std::fs;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use windows::core::{Interface, HSTRING, PCWSTR};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::System::Registry::{
        RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW,
        RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_OPTION_NON_VOLATILE,
        REG_SZ,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_Startup, IShellLinkW, SHGetKnownFolderPath, ShellLink, KF_FLAG_DEFAULT,
    };

    const RUN_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
    const RUN_NAME: &str = "DesklandPreview";

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(Some(0)).collect()
    }

    fn startup_dir() -> Option<PathBuf> {
        unsafe {
            let ptr = SHGetKnownFolderPath(&FOLDERID_Startup, KF_FLAG_DEFAULT, None).ok()?;
            let s = ptr.to_string().ok();
            windows::Win32::System::Com::CoTaskMemFree(Some(ptr.0 as *const _));
            s.map(PathBuf::from)
        }
    }

    fn shortcut_path() -> Option<PathBuf> {
        startup_dir().map(|d| d.join("DiyarDesk.lnk"))
    }

    fn legacy_shortcut_path() -> Option<PathBuf> {
        startup_dir().map(|d| d.join("Deskland.lnk"))
    }

    fn current_exe_str() -> String {
        std::env::current_exe()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    fn shortcut_points_to_app(lnk: &Path, exe: &str) -> bool {
        if !lnk.exists() {
            return false;
        }
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let res = (|| -> Option<bool> {
                let link: IShellLinkW =
                    CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
                let pf: IPersistFile = link.cast().ok()?;
                let wpath = to_wide(&lnk.to_string_lossy());
                pf.Load(PCWSTR(wpath.as_ptr()), windows::Win32::System::Com::STGM(0))
                    .ok()?;
                let mut target = [0u16; 520];
                let mut fd = Default::default();
                link.GetPath(&mut target, &mut fd, 0).ok()?;
                let target_len = target.iter().position(|&c| c == 0).unwrap_or(target.len());
                let target_str = String::from_utf16_lossy(&target[..target_len]);
                let mut args = [0u16; 260];
                link.GetArguments(&mut args).ok()?;
                let args_len = args.iter().position(|&c| c == 0).unwrap_or(args.len());
                let args_str = String::from_utf16_lossy(&args[..args_len]);
                Some(
                    target_str.eq_ignore_ascii_case(exe)
                        && args_str.to_lowercase().contains("--autostart"),
                )
            })();
            CoUninitialize();
            res.unwrap_or(false)
        }
    }

    fn create_shortcut(lnk: &Path, exe: &str) -> bool {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let ok = (|| -> windows::core::Result<()> {
                let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
                link.SetPath(&HSTRING::from(exe))?;
                link.SetArguments(&HSTRING::from("--autostart"))?;
                if let Some(parent) = Path::new(exe).parent() {
                    link.SetWorkingDirectory(&HSTRING::from(parent.to_string_lossy().as_ref()))?;
                }
                link.SetIconLocation(&HSTRING::from(exe), 0)?;
                link.SetDescription(&HSTRING::from("DiyarDesk"))?;
                let pf: IPersistFile = link.cast()?;
                let wpath = to_wide(&lnk.to_string_lossy());
                pf.Save(PCWSTR(wpath.as_ptr()), true)?;
                Ok(())
            })()
            .is_ok();
            CoUninitialize();
            ok && lnk.exists()
        }
    }

    fn read_run_value() -> String {
        if InstallProfile::current().isolated {
            return String::new();
        }
        unsafe {
            let mut hkey = HKEY::default();
            let sub = to_wide(RUN_SUBKEY);
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub.as_ptr()),
                0,
                KEY_READ,
                &mut hkey,
            )
            .is_err()
            {
                return String::new();
            }
            let name = to_wide(RUN_NAME);
            let mut buf = [0u16; 520];
            let mut byte_len = (buf.len() * 2) as u32;
            let ok = RegQueryValueExW(
                hkey,
                PCWSTR(name.as_ptr()),
                None,
                None,
                Some(buf.as_mut_ptr() as *mut u8),
                Some(&mut byte_len),
            )
            .is_ok();
            let _ = RegCloseKey(hkey);
            if !ok {
                return String::new();
            }
            let chars = (byte_len as usize) / 2;
            let end = buf[..chars.min(buf.len())]
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(chars.min(buf.len()));
            String::from_utf16_lossy(&buf[..end])
        }
    }

    fn delete_run_value() {
        unsafe {
            let mut hkey = HKEY::default();
            let sub = to_wide(RUN_SUBKEY);
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub.as_ptr()),
                0,
                KEY_WRITE,
                &mut hkey,
            )
            .is_ok()
            {
                let name = to_wide(RUN_NAME);
                let _ = RegDeleteValueW(hkey, PCWSTR(name.as_ptr()));
                let _ = RegCloseKey(hkey);
            }
        }
    }

    fn set_run_value(val: &str) {
        unsafe {
            let mut hkey = HKEY::default();
            let sub = to_wide(RUN_SUBKEY);
            if RegCreateKeyExW(
                HKEY_CURRENT_USER,
                PCWSTR(sub.as_ptr()),
                0,
                None,
                REG_OPTION_NON_VOLATILE,
                KEY_WRITE,
                None,
                &mut hkey,
                None,
            )
            .is_ok()
            {
                let name = to_wide(RUN_NAME);
                let wval = to_wide(val);
                let bytes = std::slice::from_raw_parts(wval.as_ptr() as *const u8, wval.len() * 2);
                let _ = RegSetValueExW(hkey, PCWSTR(name.as_ptr()), 0, REG_SZ, Some(bytes));
                let _ = RegCloseKey(hkey);
            }
        }
    }

    pub fn is_enabled() -> bool {
        if InstallProfile::current().isolated {
            return false;
        }
        let exe = current_exe_str();
        if exe.is_empty() {
            return false;
        }
        if let Some(p) = shortcut_path() {
            if shortcut_points_to_app(&p, &exe) {
                return true;
            }
        }
        if let Some(p) = legacy_shortcut_path() {
            if shortcut_points_to_app(&p, &exe) {
                return true;
            }
        }
        read_run_value()
            .to_lowercase()
            .contains(&exe.to_lowercase())
    }

    pub fn set_enabled(on: bool) -> bool {
        if InstallProfile::current().isolated {
            return false;
        }
        let exe = current_exe_str();
        if exe.is_empty() {
            return false;
        }
        if on {
            let shortcut_ok = shortcut_path()
                .map(|p| create_shortcut(&p, &exe))
                .unwrap_or(false);
            if shortcut_ok {
                delete_run_value();
                if let Some(legacy) = legacy_shortcut_path() {
                    let _ = fs::remove_file(legacy);
                }
                log_write("AutoStart enabled via Startup shortcut");
            } else {
                set_run_value(&format!("\"{}\" --autostart", exe));
                log_write("AutoStart enabled via HKCU Run fallback");
            }
        } else {
            delete_run_value();
            if let Some(p) = shortcut_path() {
                let _ = fs::remove_file(p);
            }
            if let Some(p) = legacy_shortcut_path() {
                let _ = fs::remove_file(p);
            }
            log_write("AutoStart disabled");
        }
        is_enabled()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lone exe must still find every built-in theme: the embedded copy unpacks a complete
    /// `themes.json`, i18n and thumbs, and a second start reuses it.
    #[test]
    fn embedded_resources_unpack_with_builtin_themes() {
        let dir = std::env::temp_dir().join(format!("diyardesk-embed-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        unpack_embedded_resources(&dir).expect("unpack");
        let themes = crate::themes::load_builtin_themes(&dir);
        assert!(
            themes.len() >= 40,
            "built-in themes unpacked: {}",
            themes.len()
        );
        assert!(dir.join("i18n").join("tr.json").exists());
        assert!(dir.join("thumbs").is_dir());
        let stamp = fs::read_to_string(dir.join(EMBED_STAMP_FILE)).unwrap();
        assert_eq!(stamp, embedded::STAMP);
        // Already current: left untouched.
        fs::remove_file(dir.join("tokens.json")).unwrap();
        unpack_embedded_resources(&dir).unwrap();
        assert!(!dir.join("tokens.json").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn isolated_profile_generates_deterministic_suffix() {
        let tmp = std::env::temp_dir().join("diyardesk-profile-test");
        let p1 = InstallProfile::from_override(Some(&tmp));
        let p2 = InstallProfile::from_override(Some(&tmp));
        assert!(p1.isolated);
        assert_eq!(p1.instance_suffix, p2.instance_suffix);
        assert!(p1.instance_suffix.starts_with("_Preview_"));
        assert_eq!(p1.instance_suffix.len(), "_Preview_".len() + 24);
        assert!(p1
            .ipc_pipe_name()
            .starts_with(r"\\.\pipe\DiyarDesk_IPC_Preview_"));
    }

    #[test]
    fn default_profile_preserves_legacy_names() {
        let p = InstallProfile::from_override(None);
        assert!(!p.isolated);
        assert_eq!(p.mutex_name(), "DesklandHost_Singleton_Preview");
        assert_eq!(p.exit_event_name(), "DesklandHost_Exit_Preview");
        assert_eq!(p.ipc_pipe_name(), r"\\.\pipe\DiyarDesk_IPC_Preview");
    }

    #[test]
    fn crash_sentinel_triggers_safe_mode_on_rapid_crashes() {
        let dir = std::env::temp_dir().join(format!("dd-sentinel-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        assert!(!StartupCrashSentinel::mark_starting_in(&dir)); // streak 0
        assert!(!StartupCrashSentinel::mark_starting_in(&dir)); // streak 1
        assert!(StartupCrashSentinel::mark_starting_in(&dir)); // streak 2 -> safe mode!
        StartupCrashSentinel::mark_stable_in(&dir);
        assert!(!StartupCrashSentinel::mark_starting_in(&dir)); // reset after stable
        let _ = fs::remove_dir_all(&dir);
    }
}
