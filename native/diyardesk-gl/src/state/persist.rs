use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Serialize, Deserialize)]
pub struct CalEvent {
    pub day: u32,
    pub month: u32,
    pub year: i32,
    pub time: String,
    pub title: String,
    pub color_idx: usize,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct TaskItem {
    pub text: String,
    pub done: bool,
    pub star: bool,
}

pub(super) const PERSIST_SCHEMA_VERSION: u32 = 1;
const MAX_STATE_FILE_BYTES: u64 = 1024 * 1024;
const MAX_PERSIST_EVENTS: usize = 256;
const MAX_PERSIST_TASKS: usize = 256;
const MAX_PERSIST_NOTE_BYTES: usize = 64 * 1024;
const MAX_PERSIST_ITEM_BYTES: usize = 512;
pub(super) const SAVE_DEBOUNCE: Duration = Duration::from_millis(500);

#[derive(Serialize, Deserialize)]
pub(super) struct PersistedImpulse {
    #[serde(default)]
    pub(super) schema_version: u32,
    #[serde(default)]
    pub(super) events: Vec<CalEvent>,
    #[serde(default)]
    pub(super) tasks: Vec<TaskItem>,
    #[serde(default)]
    pub(super) note: String,
    #[serde(default)]
    pub(super) custom_pos: [Option<(f32, f32)>; 5],
}

fn truncate_utf8(s: &mut String, max_bytes: usize) {
    if s.len() <= max_bytes {
        return;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    s.truncate(end);
}

pub(super) fn sanitize_persisted(mut saved: PersistedImpulse) -> PersistedImpulse {
    saved.schema_version = PERSIST_SCHEMA_VERSION;
    saved.events.truncate(MAX_PERSIST_EVENTS);
    for ev in &mut saved.events {
        truncate_utf8(&mut ev.title, MAX_PERSIST_ITEM_BYTES);
        truncate_utf8(&mut ev.time, 32);
    }
    saved.tasks.truncate(MAX_PERSIST_TASKS);
    for t in &mut saved.tasks {
        truncate_utf8(&mut t.text, MAX_PERSIST_ITEM_BYTES);
    }
    truncate_utf8(&mut saved.note, MAX_PERSIST_NOTE_BYTES);
    for pos in &mut saved.custom_pos {
        if let Some((x, y)) = *pos {
            if !x.is_finite() || !y.is_finite() {
                *pos = None;
            }
        }
    }
    saved
}

fn persisted_bak_path(path: &Path) -> PathBuf {
    path.with_extension("json.bak")
}

fn load_persisted_file(path: &Path) -> Option<PersistedImpulse> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_STATE_FILE_BYTES {
        return None;
    }
    let raw = std::fs::read_to_string(path).ok()?;
    let saved: PersistedImpulse = serde_json::from_str(&raw).ok()?;
    if saved.schema_version > PERSIST_SCHEMA_VERSION {
        return None;
    }
    Some(sanitize_persisted(saved))
}

pub(super) fn load_persisted_from(path: &Path) -> Option<PersistedImpulse> {
    load_persisted_file(path).or_else(|| load_persisted_file(&persisted_bak_path(path)))
}

pub(super) fn save_persisted_to(path: &Path, payload: &PersistedImpulse) -> Result<(), String> {
    use std::io::Write;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(payload).map_err(|e| e.to_string())?;
    if json.len() as u64 > MAX_STATE_FILE_BYTES {
        return Err("persisted state exceeds size limit".into());
    }
    let tmp = path.with_extension("json.tmp");
    let bak = persisted_bak_path(path);
    {
        let mut f = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
        f.write_all(json.as_bytes()).map_err(|e| e.to_string())?;
        f.flush().map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
    }
    if path.exists() {
        let _ = std::fs::copy(path, &bak);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    Ok(())
}

pub(super) fn state_save_path() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")?;
    let mut p = PathBuf::from(base);
    p.push("DesklandPreview");
    p.push("impulse-gl-state.json");
    Some(p)
}

#[cfg(test)]
mod persistence_tests {
    use super::*;

    #[test]
    fn atomic_save_backup_fallback_and_caps_work() {
        let dir = std::env::temp_dir().join(format!("dd_state_persist_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let path = dir.join("impulse-gl-state.json");

        // 1. Legacy unversioned file (schema_version omitted -> 0) loads cleanly.
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            &path,
            r#"{"events":[],"tasks":[],"note":"legacy","custom_pos":[null,null,null,null,null]}"#,
        )
        .unwrap();
        let legacy = load_persisted_from(&path).expect("legacy json loads");
        assert_eq!(legacy.schema_version, PERSIST_SCHEMA_VERSION);
        assert_eq!(legacy.note, "legacy");

        // 2. Atomic save writes schema_version=1 and rotates previous file into .bak.
        let payload = sanitize_persisted(PersistedImpulse {
            schema_version: PERSIST_SCHEMA_VERSION,
            events: (0..(MAX_PERSIST_EVENTS + 10))
                .map(|i| CalEvent {
                    day: 1,
                    month: 1,
                    year: 2026,
                    time: "12:00".into(),
                    title: format!("ev-{}-{}", i, "ş".repeat(400)),
                    color_idx: 0,
                })
                .collect(),
            tasks: (0..(MAX_PERSIST_TASKS + 5))
                .map(|i| TaskItem {
                    text: format!("t-{}", i),
                    done: false,
                    star: false,
                })
                .collect(),
            note: "merhaba dünya".into(),
            custom_pos: [Some((10.0, 20.0)), Some((f32::NAN, 5.0)), None, None, None],
        });
        assert_eq!(payload.events.len(), MAX_PERSIST_EVENTS);
        assert_eq!(payload.tasks.len(), MAX_PERSIST_TASKS);
        assert!(payload.events[0].title.len() <= MAX_PERSIST_ITEM_BYTES);
        assert_eq!(payload.custom_pos[1], None);

        save_persisted_to(&path, &payload).expect("atomic save succeeds");
        assert!(!path.with_extension("json.tmp").exists());
        assert!(persisted_bak_path(&path).is_file());

        // 3. Corrupt primary falls back to valid .bak (the legacy note).
        std::fs::write(&path, "{broken json").unwrap();
        let recovered = load_persisted_from(&path).expect("falls back to .bak");
        assert_eq!(recovered.note, "legacy");

        // 4. Future schema_version and oversized files are rejected cleanly.
        let mut oversized = String::from(r#"{"schema_version":1,"note":""#);
        oversized.push_str(&"a".repeat(MAX_STATE_FILE_BYTES as usize + 64));
        oversized.push_str(r#""}"#);
        std::fs::write(&path, oversized).unwrap();
        assert!(load_persisted_file(&path).is_none());
        std::fs::write(&path, r#"{"schema_version":999,"note":"future"}"#).unwrap();
        assert!(load_persisted_file(&path).is_none());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
