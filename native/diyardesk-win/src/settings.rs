use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

pub const MAX_PRESET_BYTES: u64 = 262_144;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_lang")]
    pub lang: String,
    #[serde(default)]
    pub params: BTreeMap<String, Map<String, Value>>,
    #[serde(default)]
    pub virtual_icons: Vec<Value>,
    #[serde(default)]
    pub virtual_bar_collapsed: Option<bool>,
    #[serde(default = "default_auto")]
    pub virtual_bar_mode: String,
    #[serde(default)]
    pub low_mode: bool,
    #[serde(default)]
    pub disable_auto_pause: bool,
    #[serde(default = "default_primary")]
    pub display_mode: String,
    #[serde(default)]
    pub solar_sync: bool,
    #[serde(default)]
    pub window_aware: bool,
    #[serde(default)]
    pub playlist_enabled: bool,
    #[serde(default = "default_playlist_interval")]
    pub playlist_interval_min: i32,
    #[serde(default)]
    pub system_bridge: bool,
    #[serde(default)]
    pub prefer_mpv: bool,
    #[serde(default)]
    pub welcome_dismissed: bool,
    #[serde(default = "default_true")]
    pub focus_rules_enabled: bool,
    #[serde(default = "default_focus_apps")]
    pub focus_rule_apps: String,
    #[serde(default)]
    pub icon_islands: bool,
    #[serde(default = "default_transition_style")]
    pub transition_style: String,
    #[serde(default = "default_transition_duration")]
    pub transition_duration: f64,
    /// Losslessly preserves optional desktop shell settings (caelestia*, ml4w*, ambxst*)
    /// and any forward-compatible user settings.
    #[serde(flatten)]
    pub extra: Map<String, Value>,
}

fn default_version() -> u32 {
    1
}
fn default_theme() -> String {
    "papercut".to_string()
}
fn default_lang() -> String {
    "auto".to_string()
}
fn default_auto() -> String {
    "auto".to_string()
}
fn default_primary() -> String {
    "primary".to_string()
}
fn default_playlist_interval() -> i32 {
    30
}
fn default_true() -> bool {
    true
}
fn default_focus_apps() -> String {
    "obs64,obs32,Zoom,Teams,ms-teams,Discord,blender,Premiere".to_string()
}
fn default_transition_style() -> String {
    "grow".to_string()
}
fn default_transition_duration() -> f64 {
    1.25
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: default_version(),
            theme: default_theme(),
            lang: default_lang(),
            params: BTreeMap::new(),
            virtual_icons: Vec::new(),
            virtual_bar_collapsed: None,
            virtual_bar_mode: default_auto(),
            low_mode: false,
            disable_auto_pause: false,
            display_mode: default_primary(),
            solar_sync: false,
            window_aware: false,
            playlist_enabled: false,
            playlist_interval_min: default_playlist_interval(),
            system_bridge: false,
            prefer_mpv: false,
            welcome_dismissed: false,
            focus_rules_enabled: true,
            focus_rule_apps: default_focus_apps(),
            icon_islands: false,
            transition_style: default_transition_style(),
            transition_duration: default_transition_duration(),
            extra: Map::new(),
        }
    }
}

impl Settings {
    pub fn load_from(path: &Path) -> Self {
        let mut s = Self::try_load_file(path)
            .or_else(|| {
                let bak = path.with_extension("json.bak");
                Self::try_load_file(&bak)
            })
            .unwrap_or_default();
        s.normalize();
        s
    }

    fn try_load_file(path: &Path) -> Option<Self> {
        let raw = fs::read_to_string(path).ok()?;
        let trimmed = raw.trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() {
            return None;
        }
        serde_json::from_str::<Settings>(trimmed).ok()
    }

    pub fn normalize(&mut self) {
        if self.theme.trim().is_empty() {
            self.theme = "papercut".to_string();
        }
        if !matches!(
            self.display_mode.as_str(),
            "primary" | "independent" | "span" | "duplicate"
        ) {
            self.display_mode = "primary".to_string();
        }
        if !matches!(self.virtual_bar_mode.as_str(), "auto" | "show" | "hide") {
            self.virtual_bar_mode = "auto".to_string();
        }
        if self.playlist_interval_min != -1 {
            self.playlist_interval_min = self.playlist_interval_min.clamp(5, 1440);
        }
        if !matches!(
            self.transition_style.as_str(),
            "none" | "fade" | "grow" | "wipe" | "outer" | "wave"
        ) {
            self.transition_style = "grow".to_string();
        }
        self.transition_duration = self.transition_duration.clamp(0.15, 4.0);
    }

    /// Atomic save: writes `.tmp`, copies existing to `.bak`, replaces primary file.
    pub fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let json = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let tmp = path.with_extension("json.tmp");
        let bak = path.with_extension("json.bak");
        fs::write(&tmp, json.as_bytes()).map_err(|e| e.to_string())?;
        if path.exists() {
            let _ = fs::copy(path, &bak);
        }
        if fs::rename(&tmp, path).is_err() {
            // Windows rename can fail if destination exists; copy + remove fallback.
            fs::copy(&tmp, path).map_err(|e| e.to_string())?;
            let _ = fs::remove_file(&tmp);
        }
        Ok(())
    }

    pub fn params_for(&self, theme_id: &str) -> Map<String, Value> {
        self.params.get(theme_id).cloned().unwrap_or_default()
    }

    pub fn params_for_mut(&mut self, theme_id: &str) -> &mut Map<String, Value> {
        self.params.entry(theme_id.to_string()).or_default()
    }

    pub fn settings_message(&self) -> String {
        let mut v = self.params_for(&self.theme);
        v.insert(
            "iconIslands".to_string(),
            Value::from(if self.icon_islands { 1 } else { 0 }),
        );
        serde_json::json!({
            "t": "settings",
            "v": v,
        })
        .to_string()
    }

    pub fn virtual_state_message(&self) -> String {
        serde_json::json!({
            "t": "virtualState",
            "icons": self.virtual_icons,
            "collapsed": self.virtual_bar_collapsed,
            "mode": self.virtual_bar_mode,
        })
        .to_string()
    }

    pub fn transition_message(&self) -> String {
        serde_json::json!({
            "t": "transition",
            "style": self.transition_style,
            "duration": self.transition_duration,
        })
        .to_string()
    }

    pub fn export_preset_json(&self, theme_name: &str) -> String {
        let preset = serde_json::json!({
            "format": "diyardesk-preset",
            "version": 1,
            "name": theme_name,
            "theme": self.theme,
            "params": self.params_for(&self.theme),
            "solarSync": self.solar_sync,
            "windowAware": self.window_aware,
            "lowMode": self.low_mode,
        });
        serde_json::to_string_pretty(&preset).unwrap_or_else(|_| "{}".into())
    }

    pub fn apply_preset_file<F>(
        &mut self,
        path: &Path,
        is_allowed: F,
    ) -> Result<(String, String), String>
    where
        F: Fn(&str) -> bool,
    {
        let meta = fs::metadata(path).map_err(|_| "Preset file not found".to_string())?;
        if meta.len() > MAX_PRESET_BYTES {
            return Err("Preset file too large".to_string());
        }
        let raw = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let val: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}'))
            .map_err(|e| format!("Invalid JSON: {}", e))?;
        let obj = val
            .as_object()
            .ok_or_else(|| "Preset must be a JSON object".to_string())?;
        let tid = obj
            .get("theme")
            .and_then(|v| v.as_str())
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "Missing theme".to_string())?;
        if !is_allowed(tid) {
            return Err(format!("Unknown theme: {}", tid));
        }
        if let Some(p_obj) = obj.get("params").and_then(|v| v.as_object()) {
            let entry = self.params_for_mut(tid);
            for (k, v) in p_obj {
                entry.insert(k.clone(), v.clone());
            }
        }
        if let Some(b) = obj.get("solarSync").and_then(|v| v.as_bool()) {
            self.solar_sync = b;
        }
        if let Some(b) = obj.get("windowAware").and_then(|v| v.as_bool()) {
            self.window_aware = b;
        }
        if let Some(b) = obj.get("lowMode").and_then(|v| v.as_bool()) {
            self.low_mode = b;
        }
        self.theme = tid.to_string();
        let name = obj
            .get("name")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| tid.to_string());
        Ok((tid.to_string(), name))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_atomic_save_and_extra_shell_keys_round_trip() {
        let dir = std::env::temp_dir().join(format!("dd-settings-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join("settings.json");

        let mut s = Settings {
            theme: "aurora".into(),
            lang: "tr".into(),
            low_mode: true,
            icon_islands: true,
            ..Default::default()
        };
        s.params_for_mut("aurora")
            .insert("speed".into(), Value::from(1.4));
        s.extra.insert("caelestiaEnabled".into(), Value::from(true));
        s.extra.insert("ml4wAccent".into(), Value::from("#38bdf8"));

        s.save_to(&file).expect("save settings");
        let loaded = Settings::load_from(&file);
        assert_eq!(loaded.theme, "aurora");
        assert_eq!(loaded.lang, "tr");
        assert!(loaded.low_mode);
        assert!(loaded.icon_islands);
        assert_eq!(
            loaded
                .params_for("aurora")
                .get("speed")
                .and_then(|v| v.as_f64()),
            Some(1.4)
        );
        assert_eq!(
            loaded
                .extra
                .get("caelestiaEnabled")
                .and_then(|v| v.as_bool()),
            Some(true)
        );
        assert_eq!(
            loaded.extra.get("ml4wAccent").and_then(|v| v.as_str()),
            Some("#38bdf8")
        );

        // Corrupt primary and ensure .bak fallback recovers cleanly.
        s.theme = "beach".into();
        s.save_to(&file).expect("second save creates .bak");
        fs::write(&file, "{broken json").unwrap();
        let recovered = Settings::load_from(&file);
        assert_eq!(recovered.theme, "aurora");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn preset_export_and_import_round_trip() {
        let dir = std::env::temp_dir().join(format!("dd-preset-test-{}", std::process::id()));
        let _ = fs::create_dir_all(&dir);
        let preset_path = dir.join("my.deskland-preset");

        let mut src = Settings {
            theme: "istanbul".into(),
            solar_sync: true,
            ..Default::default()
        };
        src.params_for_mut("istanbul")
            .insert("ferryDensity".into(), Value::from(0.8));
        fs::write(&preset_path, src.export_preset_json("Bosphorus Dusk")).unwrap();

        let mut dst = Settings::default();
        let (tid, name) = dst
            .apply_preset_file(&preset_path, |id| id == "istanbul")
            .expect("apply preset");
        assert_eq!(tid, "istanbul");
        assert_eq!(name, "Bosphorus Dusk");
        assert!(dst.solar_sync);
        assert_eq!(
            dst.params_for("istanbul")
                .get("ferryDensity")
                .and_then(|v| v.as_f64()),
            Some(0.8)
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
