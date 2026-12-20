use serde_json::Value;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const SUPPORTED_LANGS: &[(&str, &str)] = &[
    ("auto", "Auto"),
    ("tr", "Türkçe"),
    ("en", "English"),
    ("zh-CN", "简体中文"),
    ("zh-TW", "繁體中文"),
    ("de", "Deutsch"),
    ("fr", "Français"),
    ("ja", "日本語"),
    ("ko", "한국어"),
];

#[derive(Clone, Debug)]
pub struct I18n {
    resources_dir: PathBuf,
    lang: String,
    cur: Value,
    en: Value,
    zh: Value,
}

impl I18n {
    pub fn load(resources_dir: &Path, pref: &str) -> Self {
        let lang = resolve_lang(pref);
        let en = load_json(resources_dir, "en");
        let zh = load_json(resources_dir, "zh-CN");
        let cur = if lang == "en" {
            en.clone()
        } else if lang == "zh-CN" {
            zh.clone()
        } else {
            load_json(resources_dir, &lang)
        };
        Self {
            resources_dir: resources_dir.to_path_buf(),
            lang,
            cur,
            en,
            zh,
        }
    }

    pub fn set_lang(&mut self, pref: &str) {
        let resolved = resolve_lang(pref);
        if resolved == self.lang {
            return;
        }
        self.lang = resolved.clone();
        self.cur = if resolved == "en" {
            self.en.clone()
        } else if resolved == "zh-CN" {
            self.zh.clone()
        } else {
            load_json(&self.resources_dir, &resolved)
        };
    }

    pub fn lang(&self) -> &str {
        &self.lang
    }

    /// Looks up a key inside `host` first, then `ui`, with `cur -> en -> zh-CN` fallback.
    pub fn host(&self, key: &str) -> String {
        self.lookup(&["host", key])
            .or_else(|| self.lookup(&["ui", key]))
            .unwrap_or_else(|| key.to_string())
    }

    pub fn ui(&self, key: &str) -> String {
        self.lookup(&["ui", key])
            .or_else(|| self.lookup(&["host", key]))
            .unwrap_or_else(|| key.to_string())
    }

    pub fn ui_or(&self, key: &str, fallback: &str) -> String {
        self.lookup(&["ui", key])
            .or_else(|| self.lookup(&["host", key]))
            .unwrap_or_else(|| fallback.to_string())
    }

    pub fn fmt_ui(&self, key: &str, vars: &[(&str, &str)]) -> String {
        let mut s = self.ui(key);
        for (k, v) in vars {
            s = s.replace(&format!("{{{}}}", k), v);
        }
        s
    }

    pub fn fmt_host(&self, key: &str, vars: &[(&str, &str)]) -> String {
        let mut s = self.host(key);
        for (k, v) in vars {
            s = s.replace(&format!("{{{}}}", k), v);
        }
        s
    }

    pub fn theme_name(&self, theme_id: &str, fallback: &str) -> String {
        self.lookup(&["themes", theme_id, "name"])
            .unwrap_or_else(|| fallback.to_string())
    }

    pub fn theme_desc(&self, theme_id: &str, fallback: &str) -> String {
        self.lookup(&["themes", theme_id, "desc"])
            .unwrap_or_else(|| fallback.to_string())
    }

    /// Localized group title. Translation files store groups as an array in theme order;
    /// a name-keyed object is also accepted.
    pub fn group_name(&self, theme_id: &str, index: usize, raw_group: &str) -> String {
        let idx = index.to_string();
        self.lookup(&["themes", theme_id, "groups", &idx])
            .or_else(|| self.lookup(&["themes", theme_id, "groups", raw_group]))
            .unwrap_or_else(|| raw_group.to_string())
    }

    pub fn param_label(&self, theme_id: &str, key: &str, fallback: &str) -> String {
        self.lookup(&["themes", theme_id, "params", key, "label"])
            .unwrap_or_else(|| fallback.to_string())
    }

    pub fn param_hint(&self, theme_id: &str, key: &str, fallback: &str) -> String {
        self.lookup(&["themes", theme_id, "params", key, "hint"])
            .unwrap_or_else(|| fallback.to_string())
    }

    /// Localized option label for the option at `index` (array form), falling back to an
    /// object keyed by the option value.
    pub fn param_option(
        &self,
        theme_id: &str,
        key: &str,
        index: usize,
        opt_val: &str,
        fallback: &str,
    ) -> String {
        let idx = index.to_string();
        self.lookup(&["themes", theme_id, "params", key, "options", &idx])
            .or_else(|| self.lookup(&["themes", theme_id, "params", key, "options", opt_val]))
            .unwrap_or_else(|| fallback.to_string())
    }

    /// Localized preset name, keyed by preset id (falls back to the raw name as key).
    pub fn preset_name(&self, theme_id: &str, preset_id: &str, raw_name: &str) -> String {
        self.lookup(&["themes", theme_id, "presets", preset_id])
            .or_else(|| self.lookup(&["themes", theme_id, "presets", raw_name]))
            .unwrap_or_else(|| raw_name.to_string())
    }

    fn lookup(&self, path: &[&str]) -> Option<String> {
        for doc in [&self.cur, &self.en, &self.zh] {
            if let Some(s) = dig_str(doc, path) {
                return Some(s.to_string());
            }
        }
        None
    }

    pub fn all_ui_keys(&self) -> HashMap<String, String> {
        let mut out = HashMap::new();
        for doc in [&self.zh, &self.en, &self.cur] {
            if let Some(obj) = doc.get("ui").and_then(|v| v.as_object()) {
                for (k, v) in obj {
                    if let Some(s) = v.as_str() {
                        out.insert(k.clone(), s.to_string());
                    }
                }
            }
        }
        out
    }
}

fn dig_str<'a>(root: &'a Value, path: &[&str]) -> Option<&'a str> {
    let mut cur = root;
    for seg in path {
        cur = match cur {
            Value::Array(arr) => arr.get(seg.parse::<usize>().ok()?)?,
            _ => cur.get(*seg)?,
        };
    }
    cur.as_str().filter(|s| !s.is_empty())
}

fn load_json(resources_dir: &Path, code: &str) -> Value {
    let path = resources_dir.join("i18n").join(format!("{}.json", code));
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str(raw.trim_start_matches('\u{feff}')).ok())
        .unwrap_or(Value::Null)
}

pub fn resolve_lang(pref: &str) -> String {
    let p = pref.trim();
    if p.is_empty() || p.eq_ignore_ascii_case("auto") {
        return detect_system_lang();
    }
    for &(code, _) in SUPPORTED_LANGS {
        if code != "auto" && code.eq_ignore_ascii_case(p) {
            return code.to_string();
        }
    }
    let low = p.to_lowercase();
    if low.starts_with("zh") {
        if low.contains("tw") || low.contains("hk") || low.contains("hant") {
            return "zh-TW".to_string();
        }
        return "zh-CN".to_string();
    }
    for code in ["tr", "de", "fr", "ja", "ko", "en"] {
        if low.starts_with(code) {
            return code.to_string();
        }
    }
    "en".to_string()
}

#[cfg(windows)]
fn detect_system_lang() -> String {
    unsafe {
        let lang_id = windows::Win32::Globalization::GetUserDefaultUILanguage();
        let primary = lang_id & 0x3FF;
        let sub = (lang_id >> 10) & 0x3F;
        match primary {
            0x1F => "tr".to_string(),
            0x04 => match sub {
                0x01 | 0x03 | 0x05 => "zh-TW".to_string(),
                _ => "zh-CN".to_string(),
            },
            0x07 => "de".to_string(),
            0x0C => "fr".to_string(),
            0x11 => "ja".to_string(),
            0x12 => "ko".to_string(),
            _ => "en".to_string(),
        }
    }
}

#[cfg(not(windows))]
fn detect_system_lang() -> String {
    "en".to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_repo_i18n_and_translates_turkish_and_english() {
        let repo_res = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("resources");
        let tr = I18n::load(&repo_res, "tr");
        assert_eq!(tr.lang(), "tr");
        assert_ne!(tr.ui("importTheme"), "importTheme");
        assert_ne!(tr.theme_name("papercut", "fallback"), "fallback");

        let en = I18n::load(&repo_res, "en");
        assert_eq!(en.lang(), "en");
        assert_ne!(en.ui("importTheme"), "importTheme");
    }
}
