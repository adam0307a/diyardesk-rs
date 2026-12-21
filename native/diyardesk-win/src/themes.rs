use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::HashSet;
use std::ffi::CString;
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::process::Command;

pub const MAX_ARCHIVE_BYTES: u64 = 150 * 1024 * 1024;
pub const MAX_ARCHIVE_FILES: usize = 2_000;

const IMAGE_EXTS: &[&str] = &[".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp"];
const VIDEO_EXTS: &[&str] = &[".mp4", ".webm", ".mkv", ".mov"];
const GLSL_EXTS: &[&str] = &[".glsl", ".frag"];

const ALLOWED_ARCHIVE_EXTS: &[&str] = &[
    ".glsl", ".frag", ".vert", ".json", ".txt", ".md", ".png", ".jpg", ".jpeg", ".webp", ".gif",
    ".bmp", ".mp4", ".webm", ".mkv", ".mov", ".mp3", ".wav", ".ogg", ".opus", ".flac", ".m4a",
    ".aac", ".ttf", ".otf", ".woff2", ".rs", ".toml", ".lock", ".dll", ".so", ".dylib",
];

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ThemeCatalog {
    #[serde(default)]
    pub themes: Vec<Value>,
}

#[derive(Clone, Debug)]
pub struct ImportScanResult {
    pub kind: String,
    pub name: String,
    pub engines: Vec<String>,
    pub requires_native_trust: bool,
    pub has_rust_source: bool,
    pub has_prebuilt_binary: bool,
}

pub fn is_builtin_gl_theme(theme_id: &str) -> bool {
    let Ok(c) = CString::new(theme_id.trim()) else {
        return false;
    };
    unsafe { diyardesk_gl::ddgl_is_native_theme(c.as_ptr()) != 0 }
}

pub fn load_builtin_themes(resources_dir: &Path) -> Vec<Value> {
    let path = resources_dir.join("themes.json");
    let raw = match fs::read_to_string(&path) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let parsed: ThemeCatalog =
        serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or_default();
    parsed.themes
}

pub fn load_custom_themes(themes_dir: &Path) -> Vec<Value> {
    let reg = themes_dir.join("registry.json");
    let raw = match fs::read_to_string(&reg) {
        Ok(s) => s,
        Err(_) => return Vec::new(),
    };
    let val: Value =
        serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap_or(Value::Null);
    if let Some(arr) = val.as_array() {
        return arr.clone();
    }
    if let Some(arr) = val.get("themes").and_then(|v| v.as_array()) {
        return arr.clone();
    }
    Vec::new()
}

pub fn save_custom_themes(themes_dir: &Path, list: &[Value]) -> Result<(), String> {
    fs::create_dir_all(themes_dir).map_err(|e| e.to_string())?;
    let reg = themes_dir.join("registry.json");
    let tmp = themes_dir.join("registry.json.tmp");
    let text =
        serde_json::to_string_pretty(&json!({ "themes": list })).map_err(|e| e.to_string())?;
    fs::write(&tmp, text.as_bytes()).map_err(|e| e.to_string())?;
    if fs::rename(&tmp, &reg).is_err() {
        fs::copy(&tmp, &reg).map_err(|e| e.to_string())?;
        let _ = fs::remove_file(&tmp);
    }
    Ok(())
}

pub fn load_all_themes(resources_dir: &Path, themes_dir: &Path) -> Vec<Value> {
    let mut all = load_builtin_themes(resources_dir);
    all.extend(load_custom_themes(themes_dir));
    all
}

pub fn find_theme(resources_dir: &Path, themes_dir: &Path, theme_id: &str) -> Option<Value> {
    let target = theme_id.trim();
    if target.is_empty() {
        return None;
    }
    load_all_themes(resources_dir, themes_dir)
        .into_iter()
        .find(|t| {
            t.get("id")
                .and_then(|v| v.as_str())
                .map(|id| id.eq_ignore_ascii_case(target))
                .unwrap_or(false)
        })
}

pub fn find_custom_theme(themes_dir: &Path, theme_id: &str) -> Option<Value> {
    let target = theme_id.trim();
    load_custom_themes(themes_dir).into_iter().find(|t| {
        t.get("id")
            .and_then(|v| v.as_str())
            .map(|id| id.eq_ignore_ascii_case(target))
            .unwrap_or(false)
    })
}

pub fn first_ready_builtin(resources_dir: &Path) -> String {
    for t in load_builtin_themes(resources_dir) {
        let status = t.get("status").and_then(|v| v.as_str()).unwrap_or("");
        let id = t.get("id").and_then(|v| v.as_str()).unwrap_or("");
        if status == "ready" && is_builtin_gl_theme(id) {
            return id.to_string();
        }
    }
    "papercut".to_string()
}

pub fn theme_engine(theme: &Value) -> String {
    theme
        .get("engine")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_lowercase())
        .unwrap_or_default()
}

pub fn is_custom_gl_theme(theme: &Value) -> bool {
    matches!(theme_engine(theme).as_str(), "opengl-glsl" | "opengl-rust")
}

pub fn is_native_video_theme(themes_dir: &Path, theme_id: &str) -> bool {
    find_custom_theme(themes_dir, theme_id)
        .map(|t| theme_engine(&t) == "native-video")
        .unwrap_or(false)
}

pub fn is_native_gl_theme(themes_dir: &Path, theme_id: &str) -> bool {
    if is_builtin_gl_theme(theme_id) {
        return true;
    }
    find_custom_theme(themes_dir, theme_id)
        .map(|t| is_custom_gl_theme(&t))
        .unwrap_or(false)
}

pub fn theme_allowed(resources_dir: &Path, themes_dir: &Path, theme_id: &str) -> bool {
    if let Some(t) = find_theme(resources_dir, themes_dir, theme_id) {
        let status = t.get("status").and_then(|v| v.as_str()).unwrap_or("ready");
        return status == "ready"
            && (is_builtin_gl_theme(theme_id)
                || is_custom_gl_theme(&t)
                || theme_engine(&t) == "native-video");
    }
    false
}

pub fn ready_theme_ids(resources_dir: &Path, themes_dir: &Path) -> Vec<String> {
    load_all_themes(resources_dir, themes_dir)
        .into_iter()
        .filter_map(|t| {
            let status = t.get("status").and_then(|v| v.as_str()).unwrap_or("ready");
            let id = t.get("id").and_then(|v| v.as_str())?.to_string();
            if status == "ready"
                && (is_builtin_gl_theme(&id)
                    || is_custom_gl_theme(&t)
                    || theme_engine(&t) == "native-video")
            {
                Some(id)
            } else {
                None
            }
        })
        .collect()
}

pub fn build_custom_gl_message(themes_dir: &Path, theme_id: &str) -> Option<String> {
    let theme = find_custom_theme(themes_dir, theme_id)?;
    if !is_custom_gl_theme(&theme) {
        return None;
    }
    let engine = theme_engine(&theme);
    let id = theme.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let dir = theme
        .get("themeDir")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| themes_dir.join(id).to_string_lossy().to_string());
    let entry = theme
        .get("entry")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())?;

    let mut msg = Map::new();
    msg.insert("t".into(), json!("customGl"));
    msg.insert("engine".into(), json!(engine));
    msg.insert("dir".into(), json!(dir));
    msg.insert("entry".into(), json!(entry));

    if let Some(vert) = theme
        .get("vert")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        msg.insert("vert".into(), json!(vert));
    }

    if let Some(arr) = theme.get("textures").and_then(|v| v.as_array()) {
        let texs: Vec<Value> = arr
            .iter()
            .filter_map(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .take(4)
            .map(Value::String)
            .collect();
        if !texs.is_empty() {
            msg.insert("textures".into(), Value::Array(texs));
        }
    }

    let mut param_order: Vec<Value> = Vec::new();
    let mut color_order: Vec<Value> = Vec::new();
    if let Some(groups) = theme.get("groups").and_then(|v| v.as_array()) {
        for grp in groups {
            if let Some(params) = grp.get("params").and_then(|v| v.as_array()) {
                for p in params {
                    let Some(key) = p
                        .get("key")
                        .and_then(|v| v.as_str())
                        .map(|s| s.trim())
                        .filter(|s| !s.is_empty())
                    else {
                        continue;
                    };
                    let ptype = p
                        .get("type")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_lowercase();
                    if ptype == "color" {
                        if color_order.len() < 8 {
                            color_order.push(json!(key));
                        }
                    } else if param_order.len() < 16 {
                        param_order.push(json!(key));
                    }
                }
            }
        }
    }
    if !param_order.is_empty() {
        msg.insert("paramOrder".into(), Value::Array(param_order));
    }
    if !color_order.is_empty() {
        msg.insert("colorOrder".into(), Value::Array(color_order));
    }
    Some(Value::Object(msg).to_string())
}

pub fn resolve_custom_video_path(themes_dir: &Path, theme_id: &str) -> Option<PathBuf> {
    let theme = find_custom_theme(themes_dir, theme_id)?;
    if theme_engine(&theme) != "native-video" {
        return None;
    }
    if let Some(vp) = theme
        .get("videoPath")
        .and_then(|v| v.as_str())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
    {
        let p = PathBuf::from(vp);
        if p.exists() {
            return Some(p);
        }
    }
    let id = theme.get("id").and_then(|v| v.as_str())?;
    let entry = theme.get("entry").and_then(|v| v.as_str())?;
    let p = themes_dir.join(id).join(entry);
    if p.exists() {
        Some(p)
    } else {
        None
    }
}

pub fn resolve_custom_file(themes_dir: &Path, rel_url: &str) -> Option<PathBuf> {
    let trimmed = rel_url.trim().strip_prefix("__custom/")?;
    let clean_rel = normalize_archive_rel(trimmed)?;
    let full = themes_dir.join(&clean_rel);
    if is_under_dir(&full, themes_dir) && full.exists() {
        Some(full)
    } else {
        None
    }
}

pub fn resolve_thumb_path(
    resources_dir: &Path,
    themes_dir: &Path,
    theme: &Value,
) -> Option<PathBuf> {
    let id = theme.get("id").and_then(|v| v.as_str()).unwrap_or("");
    let thumb_css = theme.get("thumb").and_then(|v| v.as_str()).unwrap_or("");
    if let Some(url_rel) = extract_css_url(thumb_css) {
        if url_rel.starts_with("__custom/") {
            if let Some(p) = resolve_custom_file(themes_dir, &url_rel) {
                return Some(p);
            }
        } else {
            let cand = resources_dir.join(url_rel.replace('/', std::path::MAIN_SEPARATOR_STR));
            if cand.exists() {
                return Some(cand);
            }
        }
    }
    if !id.is_empty() {
        let fallback = resources_dir.join("thumbs").join(format!("{}.webp", id));
        if fallback.exists() {
            return Some(fallback);
        }
    }
    None
}

pub fn extract_css_url(css: &str) -> Option<String> {
    let lower = css.to_lowercase();
    let idx = lower.find("url(")?;
    let rest = &css[idx + 4..];
    let end = rest.find(')')?;
    let inner = rest[..end].trim().trim_matches(|c| c == '\'' || c == '"');
    let before_q = inner.split('?').next().unwrap_or(inner).trim();
    if before_q.is_empty() {
        None
    } else {
        Some(before_q.to_string())
    }
}

pub fn inspect_import_source(file_path: &Path) -> Result<ImportScanResult, String> {
    if !file_path.exists() {
        return Err("File not found".into());
    }
    let ext = ext_lower(file_path);
    let stem = file_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Theme");
    let pretty = pretty_title(stem);

    if IMAGE_EXTS.contains(&ext.as_str()) {
        return Ok(ImportScanResult {
            kind: "image".into(),
            name: pretty,
            engines: vec!["opengl-glsl".into()],
            requires_native_trust: false,
            has_rust_source: false,
            has_prebuilt_binary: false,
        });
    }
    if VIDEO_EXTS.contains(&ext.as_str()) {
        return Ok(ImportScanResult {
            kind: "video".into(),
            name: pretty,
            engines: vec!["native-video".into()],
            requires_native_trust: false,
            has_rust_source: false,
            has_prebuilt_binary: false,
        });
    }
    if GLSL_EXTS.contains(&ext.as_str()) {
        return Ok(ImportScanResult {
            kind: "glsl".into(),
            name: pretty,
            engines: vec!["opengl-glsl".into()],
            requires_native_trust: false,
            has_rust_source: false,
            has_prebuilt_binary: false,
        });
    }
    if ext == ".zip" || ext == ".deskland" {
        let f = fs::File::open(file_path).map_err(|e| e.to_string())?;
        let mut archive = zip::ZipArchive::new(f).map_err(|e| format!("Invalid ZIP: {}", e))?;
        archive
            .validate_header_consistency()
            .map_err(|e| format!("Archive header mismatch: {}", e))?;
        if archive.len() > MAX_ARCHIVE_FILES {
            return Err(format!("Archive exceeds {} file limit.", MAX_ARCHIVE_FILES));
        }
        let mut has_glsl = false;
        let mut has_video = false;
        let mut has_rust_src = false;
        let mut has_rust_bin = false;
        let mut has_html = false;
        let mut manifest_name = pretty;
        let mut manifest_engine = String::new();

        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            if entry.is_dir() {
                continue;
            }
            let Ok(raw_name) = entry.name() else {
                continue;
            };
            let Some(rel) = normalize_archive_rel(&raw_name) else {
                continue;
            };
            let rel_l = rel.to_lowercase();
            let base = Path::new(&rel_l)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("");
            if base == "manifest.json" || base == "theme.json" || base == "livelyinfo.json" {
                let mut buf = String::new();
                if entry.read_to_string(&mut buf).is_ok() {
                    if let Ok(v) = serde_json::from_str::<Value>(buf.trim_start_matches('\u{feff}'))
                    {
                        if let Some(n) = v
                            .get("name")
                            .or_else(|| v.get("Title"))
                            .and_then(|x| x.as_str())
                            .map(|s| s.trim())
                            .filter(|s| !s.is_empty())
                        {
                            manifest_name = n.to_string();
                        }
                        if let Some(e) = v.get("engine").and_then(|x| x.as_str()) {
                            manifest_engine = e.trim().to_lowercase();
                        }
                    }
                }
            }
            if rel_l.ends_with(".html") || rel_l.ends_with(".htm") {
                has_html = true;
            } else if rel_l.ends_with(".frag") || rel_l.ends_with(".glsl") {
                has_glsl = true;
            } else if VIDEO_EXTS.iter().any(|ve| rel_l.ends_with(ve)) {
                has_video = true;
            } else if base == "cargo.toml" {
                has_rust_src = true;
            } else if rel_l.ends_with(".dll") {
                has_rust_bin = true;
            }
        }

        if manifest_engine == "opengl-rust" || has_rust_src || has_rust_bin {
            return Ok(ImportScanResult {
                kind: "archive".into(),
                name: manifest_name,
                engines: vec!["opengl-rust".into()],
                requires_native_trust: true,
                has_rust_source: has_rust_src,
                has_prebuilt_binary: has_rust_bin,
            });
        }
        if has_glsl {
            return Ok(ImportScanResult {
                kind: "archive".into(),
                name: manifest_name,
                engines: vec!["opengl-glsl".into()],
                requires_native_trust: false,
                has_rust_source: false,
                has_prebuilt_binary: false,
            });
        }
        if has_video {
            return Ok(ImportScanResult {
                kind: "archive".into(),
                name: manifest_name,
                engines: vec!["native-video".into()],
                requires_native_trust: false,
                has_rust_source: false,
                has_prebuilt_binary: false,
            });
        }
        if has_html {
            return Err("HTML/Web themes are not supported in native Rust OpenGL mode. Import a GLSL shader (.glsl/.frag), native theme archive (.deskland/.zip), image, or video.".into());
        }
        return Err(
            "Archive does not contain a supported GLSL shader, Rust plugin, or video.".into(),
        );
    }

    Err(format!("Unsupported file type: {}", ext))
}

pub fn import_file(
    file_path: &Path,
    resources_dir: &Path,
    themes_dir: &Path,
    chosen_engine: &str,
    allow_native: bool,
) -> Result<Value, String> {
    let scan = inspect_import_source(file_path)?;
    if scan.requires_native_trust && !allow_native {
        return Err("Native Rust plugin requires explicit user confirmation.".into());
    }

    let existing_ids: HashSet<String> = load_all_themes(resources_dir, themes_dir)
        .into_iter()
        .filter_map(|t| {
            t.get("id")
                .and_then(|v| v.as_str())
                .map(|s| s.to_lowercase())
        })
        .collect();
    let new_id = unique_id(&scan.name, &existing_ids);
    let dest_dir = themes_dir.join(&new_id);
    fs::create_dir_all(&dest_dir).map_err(|e| e.to_string())?;

    let result = match scan.kind.as_str() {
        "image" => import_image(file_path, &dest_dir, &new_id, &scan.name),
        "video" => import_video(file_path, &dest_dir, &new_id, &scan.name),
        "glsl" => import_glsl(file_path, &dest_dir, &new_id, &scan.name),
        "archive" => import_archive(
            file_path,
            &dest_dir,
            &new_id,
            &scan.name,
            chosen_engine,
            allow_native,
        ),
        other => Err(format!("Unsupported import kind: {}", other)),
    };

    let theme_obj = match result {
        Ok(v) => v,
        Err(e) => {
            let _ = fs::remove_dir_all(&dest_dir);
            return Err(e);
        }
    };

    let mut custom_list = load_custom_themes(themes_dir);
    custom_list.push(theme_obj.clone());
    save_custom_themes(themes_dir, &custom_list)?;
    Ok(theme_obj)
}

pub fn remove_custom_theme(themes_dir: &Path, theme_id: &str) -> Result<bool, String> {
    let mut list = load_custom_themes(themes_dir);
    let before = list.len();
    list.retain(|t| {
        t.get("id")
            .and_then(|v| v.as_str())
            .map(|id| !id.eq_ignore_ascii_case(theme_id))
            .unwrap_or(true)
    });
    if list.len() == before {
        return Ok(false);
    }
    save_custom_themes(themes_dir, &list)?;
    if !theme_id.is_empty()
        && theme_id != "."
        && theme_id != ".."
        && !theme_id.contains('/')
        && !theme_id.contains('\\')
    {
        let folder = themes_dir.join(theme_id);
        if is_under_dir(&folder, themes_dir) && folder.exists() {
            let _ = fs::remove_dir_all(&folder);
        }
    }
    Ok(true)
}

fn import_image(src: &Path, dest_dir: &Path, id: &str, name: &str) -> Result<Value, String> {
    let ext = ext_lower(src);
    let img_name = format!("wallpaper{}", ext);
    fs::copy(src, dest_dir.join(&img_name)).map_err(|e| e.to_string())?;
    fs::write(
        dest_dir.join("wallpaper.frag"),
        image_wallpaper_frag().as_bytes(),
    )
    .map_err(|e| e.to_string())?;

    Ok(json!({
        "id": id,
        "name": name,
        "desc": "Imported image wallpaper (OpenGL 3.3)",
        "category": "custom",
        "status": "ready",
        "custom": true,
        "engine": "opengl-glsl",
        "themeDir": dest_dir.to_string_lossy(),
        "entry": "wallpaper.frag",
        "textures": [img_name],
        "thumb": format!("url(__custom/{}/{})", id, img_name),
        "groups": media_params(false),
    }))
}

fn import_video(src: &Path, dest_dir: &Path, id: &str, name: &str) -> Result<Value, String> {
    let ext = ext_lower(src);
    let vid_name = format!("video{}", ext);
    let dest_vid = dest_dir.join(&vid_name);
    fs::copy(src, &dest_vid).map_err(|e| e.to_string())?;

    Ok(json!({
        "id": id,
        "name": name,
        "desc": "Imported video wallpaper (Native hardware playback)",
        "category": "custom",
        "status": "ready",
        "custom": true,
        "engine": "native-video",
        "themeDir": dest_dir.to_string_lossy(),
        "entry": vid_name,
        "videoPath": dest_vid.to_string_lossy(),
        "thumb": "linear-gradient(135deg,#0f172a,#38bdf8)",
        "groups": media_params(true),
    }))
}

fn import_glsl(src: &Path, dest_dir: &Path, id: &str, name: &str) -> Result<Value, String> {
    let fname = src
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("shader.frag");
    fs::copy(src, dest_dir.join(fname)).map_err(|e| e.to_string())?;
    Ok(json!({
        "id": id,
        "name": name,
        "desc": "Imported OpenGL GLSL fragment shader",
        "category": "custom",
        "status": "ready",
        "custom": true,
        "engine": "opengl-glsl",
        "themeDir": dest_dir.to_string_lossy(),
        "entry": fname,
        "thumb": "linear-gradient(135deg,#1e1b4b,#6366f1,#38bdf8)",
        "groups": [],
    }))
}

fn import_archive(
    src: &Path,
    dest_dir: &Path,
    id: &str,
    default_name: &str,
    chosen_engine: &str,
    allow_native: bool,
) -> Result<Value, String> {
    let f = fs::File::open(src).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(f).map_err(|e| format!("Invalid ZIP: {}", e))?;
    archive
        .validate_header_consistency()
        .map_err(|e| format!("Archive header mismatch: {}", e))?;
    if archive.len() > MAX_ARCHIVE_FILES {
        return Err(format!("Archive exceeds {} file limit.", MAX_ARCHIVE_FILES));
    }

    let mut total_bytes: u64 = 0;
    let mut extracted: Vec<String> = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        // Reject symlinks inside ZIP archives.
        if entry.is_symlink()
            || entry
                .unix_mode()
                .map(|m| (m & 0o170000) == 0o120000)
                .unwrap_or(false)
        {
            return Err("Archive contains forbidden symlink.".into());
        }
        let raw_name = entry
            .name()
            .map_err(|_| "Archive contains invalid entry name.".to_string())?;
        let Some(rel) = normalize_archive_rel(&raw_name) else {
            return Err(format!("Archive contains unsafe path: {}", raw_name));
        };
        let ext = ext_lower(Path::new(&rel));
        if !ALLOWED_ARCHIVE_EXTS.contains(&ext.as_str()) {
            continue; // Safely skip disallowed files (e.g. .html, .js, .exe, .bat)
        }
        let out_path = dest_dir.join(&rel);
        if !is_under_dir(&out_path, dest_dir) {
            return Err("Archive path escapes target directory.".into());
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out_file = fs::File::create(&out_path).map_err(|e| e.to_string())?;
        let mut buf = [0u8; 16384];
        loop {
            let n = entry.read(&mut buf).map_err(|e| e.to_string())?;
            if n == 0 {
                break;
            }
            total_bytes = total_bytes.saturating_add(n as u64);
            if total_bytes > MAX_ARCHIVE_BYTES {
                return Err("Archive extracted size exceeds 150 MB safety limit.".into());
            }
            out_file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        }
        extracted.push(rel);
    }

    if extracted.is_empty() {
        return Err("Archive contained no supported native theme files.".into());
    }

    // Parse optional manifest.json / theme.json / LivelyInfo.json
    let mut manifest = Value::Null;
    for candidate in ["manifest.json", "theme.json", "LivelyInfo.json"] {
        if let Some(rel) = extracted.iter().find(|r| {
            r.eq_ignore_ascii_case(candidate)
                || r.to_lowercase()
                    .ends_with(&format!("/{}", candidate.to_lowercase()))
        }) {
            if let Ok(raw) = fs::read_to_string(dest_dir.join(rel)) {
                if let Ok(v) = serde_json::from_str::<Value>(raw.trim_start_matches('\u{feff}')) {
                    manifest = v;
                    break;
                }
            }
        }
    }

    let name = manifest
        .get("name")
        .or_else(|| manifest.get("Title"))
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| default_name.to_string());
    let desc = manifest
        .get("desc")
        .or_else(|| manifest.get("Desc"))
        .and_then(|v| v.as_str())
        .unwrap_or("Imported native theme package")
        .to_string();

    let thumb = find_archive_thumb(&extracted, id)
        .unwrap_or_else(|| "linear-gradient(135deg,#0f172a,#38bdf8)".to_string());
    let groups = manifest
        .get("groups")
        .and_then(|v| v.as_array())
        .cloned()
        .unwrap_or_default();

    let engine = if !chosen_engine.is_empty() {
        chosen_engine.to_lowercase()
    } else {
        manifest
            .get("engine")
            .and_then(|v| v.as_str())
            .unwrap_or("opengl-glsl")
            .to_lowercase()
    };

    if engine == "opengl-rust" {
        if !allow_native {
            return Err("Rust plugin import requires confirmation.".into());
        }
        let dll_rel = find_or_compile_rust_plugin(dest_dir, &extracted)?;
        return Ok(json!({
            "id": id,
            "name": name,
            "desc": desc,
            "category": "custom",
            "status": "ready",
            "custom": true,
            "engine": "opengl-rust",
            "themeDir": dest_dir.to_string_lossy(),
            "entry": dll_rel,
            "thumb": thumb,
            "groups": groups,
        }));
    }

    if engine == "native-video" {
        let vid_rel = extracted
            .iter()
            .find(|r| VIDEO_EXTS.iter().any(|ve| r.to_lowercase().ends_with(ve)))
            .cloned()
            .ok_or_else(|| "No video file found in archive.".to_string())?;
        let full_vid = dest_dir.join(&vid_rel);
        return Ok(json!({
            "id": id,
            "name": name,
            "desc": desc,
            "category": "custom",
            "status": "ready",
            "custom": true,
            "engine": "native-video",
            "themeDir": dest_dir.to_string_lossy(),
            "entry": vid_rel,
            "videoPath": full_vid.to_string_lossy(),
            "thumb": thumb,
            "groups": if groups.is_empty() { media_params(true) } else { Value::Array(groups) },
        }));
    }

    // Default: OpenGL GLSL archive
    let entry_rel = manifest
        .get("entry")
        .and_then(|v| v.as_str())
        .and_then(normalize_archive_rel)
        .filter(|r| dest_dir.join(r).exists())
        .or_else(|| {
            extracted
                .iter()
                .find(|r| {
                    let l = r.to_lowercase();
                    l.ends_with(".frag") || l.ends_with(".glsl")
                })
                .cloned()
        })
        .ok_or_else(|| "No GLSL fragment shader (.frag / .glsl) found in archive.".to_string())?;

    let mut obj = json!({
        "id": id,
        "name": name,
        "desc": desc,
        "category": "custom",
        "status": "ready",
        "custom": true,
        "engine": "opengl-glsl",
        "themeDir": dest_dir.to_string_lossy(),
        "entry": entry_rel,
        "thumb": thumb,
        "groups": groups,
    });
    if let Some(vert) = manifest
        .get("vert")
        .and_then(|v| v.as_str())
        .and_then(normalize_archive_rel)
        .filter(|r| dest_dir.join(r).exists())
    {
        obj["vert"] = json!(vert);
    }
    if let Some(texs) = manifest.get("textures").and_then(|v| v.as_array()) {
        let valid: Vec<Value> = texs
            .iter()
            .filter_map(|v| v.as_str().and_then(normalize_archive_rel))
            .filter(|r| dest_dir.join(r).exists())
            .take(4)
            .map(Value::String)
            .collect();
        if !valid.is_empty() {
            obj["textures"] = Value::Array(valid);
        }
    }
    Ok(obj)
}

fn find_or_compile_rust_plugin(dest_dir: &Path, extracted: &[String]) -> Result<String, String> {
    if let Some(dll) = extracted
        .iter()
        .find(|r| r.to_lowercase().ends_with(".dll"))
    {
        return Ok(dll.clone());
    }
    let cargo_rel = extracted
        .iter()
        .find(|r| {
            Path::new(r)
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("Cargo.toml"))
                .unwrap_or(false)
        })
        .ok_or_else(|| "No .dll or Cargo.toml found for Rust plugin.".to_string())?;
    let crate_dir = dest_dir
        .join(cargo_rel)
        .parent()
        .unwrap_or(dest_dir)
        .to_path_buf();
    let output = Command::new("cargo")
        .arg("build")
        .arg("--release")
        .current_dir(&crate_dir)
        .output()
        .map_err(|e| format!("Failed to launch cargo: {}", e))?;
    if !output.status.success() {
        let err = String::from_utf8_lossy(&output.stderr);
        return Err(format!(
            "Rust plugin build failed: {}",
            err.chars().take(400).collect::<String>()
        ));
    }
    let rel_dir = crate_dir.join("target").join("release");
    if let Ok(rd) = fs::read_dir(&rel_dir) {
        for entry in rd.flatten() {
            let p = entry.path();
            if p.extension()
                .and_then(|e| e.to_str())
                .map(|e| e.eq_ignore_ascii_case("dll"))
                .unwrap_or(false)
            {
                let dst = dest_dir.join("plugin.dll");
                fs::copy(&p, &dst).map_err(|e| e.to_string())?;
                return Ok("plugin.dll".into());
            }
        }
    }
    Err("Compiled Rust plugin did not produce a .dll binary.".into())
}

fn find_archive_thumb(extracted: &[String], id: &str) -> Option<String> {
    let preferred = [
        "thumb.webp",
        "thumb.png",
        "thumb.jpg",
        "preview.webp",
        "preview.png",
        "preview.jpg",
    ];
    for want in preferred {
        if let Some(rel) = extracted.iter().find(|r| {
            Path::new(r)
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case(want))
                .unwrap_or(false)
        }) {
            return Some(format!("url(__custom/{}/{})", id, rel.replace('\\', "/")));
        }
    }
    extracted
        .iter()
        .find(|r| IMAGE_EXTS.iter().any(|ie| r.to_lowercase().ends_with(ie)))
        .map(|rel| format!("url(__custom/{}/{})", id, rel.replace('\\', "/")))
}

pub fn image_wallpaper_frag() -> &'static str {
    r#"#version 330 core
in vec2 v_uv;
out vec4 fragColor;
uniform vec2 u_res;
uniform float u_time;
uniform int u_adaptive;
uniform int u_icon_count;
uniform vec4 u_icons[64];
uniform float u_brightness;
uniform float u_motion;
uniform float u_dimIcons;
uniform sampler2D u_tex0;
uniform vec2 u_tex0_size;
void main() {
    vec2 res = max(u_res, vec2(1.0));
    vec2 texSz = max(u_tex0_size, vec2(1.0));
    float screenAsp = res.x / res.y;
    float texAsp = texSz.x / texSz.y;
    vec2 uv = vec2(v_uv.x, 1.0 - v_uv.y);
    if (screenAsp > texAsp) {
        float scaleY = texAsp / screenAsp;
        uv.y = (uv.y - 0.5) * scaleY + 0.5;
    } else {
        float scaleX = screenAsp / texAsp;
        uv.x = (uv.x - 0.5) * scaleX + 0.5;
    }
    float amt = clamp(u_motion, 0.0, 1.0);
    if (amt > 0.005) {
        float s = u_time * 0.35;
        float sc = 1.0 + amt * (0.04 + 0.03 * (0.5 + 0.5 * sin(s)));
        vec2 drift = vec2(sin(s * 0.7) * 0.008, cos(s * 0.53) * 0.006) * amt;
        uv = (uv - 0.5) / sc + 0.5 + drift;
    }
    vec3 col = texture(u_tex0, clamp(uv, 0.0, 1.0)).rgb;
    float bright = u_brightness > 0.01 ? clamp(u_brightness, 0.35, 1.5) : 1.0;
    col *= bright;
    float dim = clamp(u_dimIcons, 0.0, 1.0);
    if (u_adaptive != 0 && dim > 0.01 && u_icon_count > 0) {
        vec2 px = vec2(v_uv.x * res.x, (1.0 - v_uv.y) * res.y);
        float halo = 0.0;
        for (int i = 0; i < 64; i++) {
            if (i >= u_icon_count) break;
            vec4 ic = u_icons[i];
            vec2 c = ic.xy + ic.zw * 0.5;
            float rad = max(ic.z, ic.w) * 0.9;
            float d = length(px - c);
            float h = 1.0 - smoothstep(rad * 0.15, rad, d);
            halo = max(halo, h);
        }
        col = mix(col, vec3(0.03, 0.047, 0.07), halo * dim * 0.65);
    }
    fragColor = vec4(col, 1.0);
}
"#
}

fn media_params(is_video: bool) -> Value {
    let second = if is_video {
        json!({
            "key": "speed", "label": "Playback speed",
            "hint": "Speed multiplier for animated video playback",
            "min": 0.25, "max": 2.0, "step": 0.05, "default": 1.0, "format": "times"
        })
    } else {
        json!({
            "key": "motion", "label": "Gentle drift",
            "hint": "Slow ambient zoom and drift across the wallpaper",
            "min": 0.0, "max": 1.0, "step": 0.01, "default": 0.35, "format": "percent"
        })
    };
    json!([{
        "name": "Appearance",
        "params": [
            {
                "key": "brightness", "label": "Brightness",
                "hint": "Overall brightness of the imported wallpaper",
                "min": 0.4, "max": 1.4, "step": 0.01, "default": 1.0, "format": "percent"
            },
            second,
            {
                "key": "dimIcons", "label": "Icon halo",
                "hint": "Soft dark backdrop behind desktop icons for legibility",
                "min": 0.0, "max": 1.0, "step": 0.01, "default": 0.28, "format": "percent"
            }
        ]
    }])
}

pub fn normalize_archive_rel(raw: &str) -> Option<String> {
    let replaced = raw.replace('\\', "/");
    let trimmed = replaced.trim().trim_start_matches("./");
    if trimmed.is_empty() || trimmed.starts_with('/') || trimmed.contains(':') {
        return None;
    }
    let mut parts = Vec::new();
    for comp in Path::new(trimmed).components() {
        match comp {
            Component::Normal(seg) => {
                let s = seg.to_str()?;
                if s.is_empty() || s == "." || s == ".." {
                    return None;
                }
                parts.push(s);
            }
            Component::CurDir => {}
            _ => return None,
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

fn is_under_dir(path: &Path, base: &Path) -> bool {
    let norm = |p: &Path| -> PathBuf {
        let mut out = PathBuf::new();
        for c in p.components() {
            match c {
                Component::ParentDir => {
                    out.pop();
                }
                Component::CurDir => {}
                other => out.push(other),
            }
        }
        out
    };
    let np = norm(path);
    let nb = norm(base);
    np != nb && np.starts_with(&nb)
}

fn ext_lower(p: &Path) -> String {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_lowercase()))
        .unwrap_or_default()
}

fn slugify(raw: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= 32 {
            break;
        }
    }
    let trimmed = out.trim_matches('-').to_string();
    if trimmed.is_empty() {
        "theme".to_string()
    } else {
        trimmed
    }
}

fn unique_id(name: &str, existing: &HashSet<String>) -> String {
    let base = format!("custom-{}", slugify(name));
    if !existing.contains(&base) {
        return base;
    }
    for n in 2..1000 {
        let cand = format!("{}-{}", base, n);
        if !existing.contains(&cand) {
            return cand;
        }
    }
    format!("{}-{}", base, jiff::Timestamp::now().as_second())
}

fn pretty_title(stem: &str) -> String {
    let s = stem.replace(['_', '-'], " ");
    let trimmed = s.trim();
    if trimmed.is_empty() {
        "Custom Theme".into()
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_catalog_loads_and_matches_diyardesk_gl() {
        let repo_res = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("resources");
        let built = load_builtin_themes(&repo_res);
        assert!(
            built.len() >= 39,
            "expected >=39 built-in themes, got {}",
            built.len()
        );
        assert!(is_builtin_gl_theme("papercut"));
        assert!(is_builtin_gl_theme("istanbul"));
        assert!(!is_builtin_gl_theme("nonexistent-theme-xyz"));
    }

    #[test]
    fn archive_rel_rejects_zip_slip_and_absolute_paths() {
        assert_eq!(
            normalize_archive_rel("shaders/main.frag").as_deref(),
            Some("shaders/main.frag")
        );
        assert!(normalize_archive_rel("../evil.frag").is_none());
        assert!(normalize_archive_rel("/etc/passwd").is_none());
        assert!(normalize_archive_rel("C:\\Windows\\system32\\cmd.exe").is_none());
    }

    #[test]
    fn importer_imports_image_and_rejects_html_zip() {
        let dir = std::env::temp_dir().join(format!("dd-import-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let themes_dir = dir.join("themes");
        let repo_res = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("resources");
        fs::create_dir_all(&dir).unwrap();

        // 1. Valid image import generates wallpaper.frag with correct uniforms.
        let img = dir.join("sunset.png");
        fs::write(&img, b"\x89PNG\r\n\x1a\n").unwrap();
        let imported =
            import_file(&img, &repo_res, &themes_dir, "opengl-glsl", false).expect("import image");
        let id = imported["id"].as_str().unwrap().to_string();
        assert_eq!(imported["engine"], "opengl-glsl");
        let msg = build_custom_gl_message(&themes_dir, &id).expect("customGl json");
        assert!(msg.contains("wallpaper.frag"));
        assert!(msg.contains("sunset") || msg.contains("wallpaper.png"));

        // 2. HTML-only ZIP is rejected cleanly.
        let html_zip = dir.join("web.zip");
        {
            let f = fs::File::create(&html_zip).unwrap();
            let mut z = zip::ZipWriter::new(f);
            let opts = zip::write::SimpleFileOptions::default();
            z.start_file("index.html", opts).unwrap();
            z.write_all(b"<html><body>hi</body></html>").unwrap();
            z.finish().unwrap();
        }
        let err = import_file(&html_zip, &repo_res, &themes_dir, "opengl-glsl", false)
            .expect_err("HTML zip must be rejected");
        assert!(err.contains("HTML/Web"));

        // 3. Remove imported theme cleans folder & registry.
        assert!(remove_custom_theme(&themes_dir, &id).unwrap());
        assert!(!themes_dir.join(&id).exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn remove_custom_theme_cannot_delete_base_dir_or_escape() {
        let dir = std::env::temp_dir().join(format!("dd-rm-sec-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let themes_dir = dir.join("themes");
        let keep = themes_dir.join("custom-keep");
        fs::create_dir_all(&keep).unwrap();
        assert!(!is_under_dir(&themes_dir, &themes_dir));
        assert!(!is_under_dir(&themes_dir.join("."), &themes_dir));
        assert!(!is_under_dir(&themes_dir.join(".."), &themes_dir));
        assert!(is_under_dir(&keep, &themes_dir));

        save_custom_themes(
            &themes_dir,
            &[json!({ "id": ".", "name": "evil", "engine": "opengl-glsl" })],
        )
        .unwrap();
        assert!(remove_custom_theme(&themes_dir, ".").unwrap());
        assert!(keep.exists(), "themes_dir must never be wiped by id='.'");
        let _ = fs::remove_dir_all(&dir);
    }
}
