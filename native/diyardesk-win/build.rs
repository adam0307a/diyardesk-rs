use std::fs;
use std::path::PathBuf;

fn main() {
    let manifest_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let repo_root = manifest_dir.join("..").join("..");
    let icon_path = repo_root.join("host").join("DesklandPreview.ico");
    let manifest_path = repo_root.join("host").join("app.manifest");
    let version_path = repo_root.join("tools").join("version.json");

    println!("cargo:rerun-if-changed={}", icon_path.display());
    println!("cargo:rerun-if-changed={}", manifest_path.display());
    println!("cargo:rerun-if-changed={}", version_path.display());

    let app_version = fs::read_to_string(&version_path)
        .ok()
        .and_then(|s| extract_version(&s))
        .unwrap_or_else(|| "0.6.1".to_string());
    println!("cargo:rustc-env=DIYARDESK_VERSION={}", app_version);

    embed_resources(&repo_root.join("resources"));

    #[cfg(target_os = "windows")]
    {
        let mut res = winresource::WindowsResource::new();
        if icon_path.exists() {
            res.set_icon(icon_path.to_str().unwrap());
        }
        if manifest_path.exists() {
            res.set_manifest_file(manifest_path.to_str().unwrap());
        }
        res.set("ProductName", "DiyarDesk");
        res.set("FileDescription", "DiyarDesk");
        res.set("LegalCopyright", "Copyright 2026 DiyarDesk contributors");
        res.set("FileVersion", &format!("{}.0", app_version));
        res.set("ProductVersion", &format!("{}.0", app_version));
        if let Err(e) = res.compile() {
            panic!("Failed to compile Windows resources: {}", e);
        }
    }
}

/// Generates `$OUT_DIR/embedded_resources.rs`: every file under `resources/` as
/// `(relative/path, include_bytes!(..))` plus a content stamp, so a lone `DiyarDesk.exe`
/// (copied to the desktop, run from a download folder) still has its themes, i18n and thumbs.
fn embed_resources(res_dir: &std::path::Path) {
    println!("cargo:rerun-if-changed={}", res_dir.display());
    let mut files = Vec::new();
    collect_files(res_dir, res_dir, &mut files);
    files.sort();

    // FNV-1a over paths and contents: changes whenever any embedded file changes.
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut feed = |bytes: &[u8]| {
        for b in bytes {
            hash ^= *b as u64;
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    };
    let mut body = String::from("pub static FILES: &[(&str, &[u8])] = &[\n");
    for (rel, abs) in &files {
        feed(rel.as_bytes());
        feed(&fs::read(abs).unwrap_or_default());
        body.push_str(&format!(
            "    ({:?}, include_bytes!({:?})),\n",
            rel,
            abs.to_string_lossy()
        ));
    }
    body.push_str("];\n");
    body.push_str(&format!("pub const STAMP: &str = \"{:016x}\";\n", hash));

    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("embedded_resources.rs");
    fs::write(out, body).expect("write embedded_resources.rs");
}

fn collect_files(root: &std::path::Path, dir: &std::path::Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_dir() {
            collect_files(root, &path, out);
        } else if ft.is_file() {
            if let Ok(rel) = path.strip_prefix(root) {
                let rel = rel.to_string_lossy().replace('\\', "/");
                out.push((rel, path.clone()));
            }
        }
    }
}

fn extract_version(raw: &str) -> Option<String> {
    let idx = raw.find("\"version\"")?;
    let rest = &raw[idx + 9..];
    let colon = rest.find(':')?;
    let after = rest[colon + 1..].trim_start();
    let after = after.strip_prefix('"')?;
    let end = after.find('"')?;
    let v = after[..end].trim();
    if v.is_empty() {
        None
    } else {
        Some(v.to_string())
    }
}
