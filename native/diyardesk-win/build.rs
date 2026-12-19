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
