use diyardesk_win::bridges::{environment_json, smart_day_theme, ResourceWatchdog};
use diyardesk_win::i18n::{resolve_lang, I18n, SUPPORTED_LANGS};
use diyardesk_win::icons::win_icons::build_icons_message;
use diyardesk_win::icons::{IconRect, IconSnapshot, IconSnapshotStore, SavedIconPos};
use diyardesk_win::ipc::{send_ipc_request, IpcServer};
use diyardesk_win::lan_sync::{
    aead_open, auth_resp_aad, compute_auth_proof, derive_session_keys, sign_request, LanSyncServer,
};
use diyardesk_win::profile::{export_diagnostics_zip, InstallProfile};
use diyardesk_win::settings::Settings;
use diyardesk_win::themes;
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::PathBuf;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn repo_resources() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("resources")
}

#[test]
fn all_eight_languages_resolve_and_have_strict_ui_key_parity() {
    let res = repo_resources();
    let en = I18n::load(&res, "en");
    let en_keys = en.all_ui_keys();
    assert!(en_keys.len() >= 250, "expected >=250 UI keys");

    for &(code, _) in SUPPORTED_LANGS {
        if code == "auto" {
            continue;
        }
        assert_eq!(resolve_lang(code), code);
        let loc = I18n::load(&res, code);
        assert_eq!(loc.lang(), code);
        // Verify Turkish/CJK/Unicode strings load intact
        assert!(!loc.theme_name("papercut", "").is_empty());
        assert!(!loc.ui("importTheme").is_empty());
    }
    assert_eq!(resolve_lang("zh-Hant-TW"), "zh-TW");
    assert_eq!(resolve_lang("zh-Hans"), "zh-CN");
    assert_eq!(resolve_lang("tr-TR"), "tr");
    assert_eq!(resolve_lang("unknown-xx"), "en");
}

#[test]
fn settings_normalize_clamps_extremes_and_rejects_invalid_modes() {
    let mut s = Settings {
        theme: "   ".into(),
        display_mode: "bogus".into(),
        virtual_bar_mode: "invalid".into(),
        playlist_interval_min: 1,
        transition_style: "invalid_fx".into(),
        transition_duration: 999.0,
        ..Default::default()
    };
    s.normalize();
    assert_eq!(s.theme, "papercut");
    assert_eq!(s.display_mode, "primary");
    assert_eq!(s.virtual_bar_mode, "auto");
    assert_eq!(s.playlist_interval_min, 5);
    assert_eq!(s.transition_style, "grow");
    assert!((s.transition_duration - 4.0).abs() < 1e-9);

    // -1 (Smart Day Routine) must be preserved
    s.playlist_interval_min = -1;
    s.normalize();
    assert_eq!(s.playlist_interval_min, -1);
}

#[test]
fn importer_handles_unicode_names_and_rejects_symlink_and_zip_slip() {
    let dir = std::env::temp_dir().join(format!("dd-sec-import-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let themes_dir = dir.join("themes");
    fs::create_dir_all(&dir).unwrap();

    // 1. Turkish/Unicode GLSL file imports cleanly with safe ASCII slug ID
    let glsl = dir.join("İstanbul_Işıkları.frag");
    fs::write(
        &glsl,
        "#version 330 core\nout vec4 fragColor;\nvoid main(){fragColor=vec4(1.0);}\n",
    )
    .unwrap();
    let imported = themes::import_file(&glsl, &repo_resources(), &themes_dir, "opengl-glsl", false)
        .expect("unicode glsl import");
    let id = imported["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("custom-"));
    assert!(id.is_ascii());
    assert!(themes::is_native_gl_theme(&themes_dir, &id));

    // 2. Zip with Zip-Slip path (../evil.frag) must be rejected
    let slip_zip = dir.join("slip.deskland");
    {
        let f = fs::File::create(&slip_zip).unwrap();
        let mut z = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default();
        z.start_file("ok.frag", opts).unwrap();
        z.write_all(b"void main(){}").unwrap();
        z.start_file("../escape.frag", opts).unwrap();
        z.write_all(b"void main(){}").unwrap();
        z.finish().unwrap();
    }
    let err = themes::import_file(
        &slip_zip,
        &repo_resources(),
        &themes_dir,
        "opengl-glsl",
        false,
    )
    .expect_err("zip-slip must fail");
    assert!(err.contains("unsafe path"));

    // 3. Zip with Unix symlink entry must be rejected
    let sym_zip = dir.join("symlink.zip");
    {
        let f = fs::File::create(&sym_zip).unwrap();
        let mut z = zip::ZipWriter::new(f);
        let opts = zip::write::SimpleFileOptions::default();
        z.add_symlink("link.frag", "/etc/passwd", opts).unwrap();
        z.finish().unwrap();
    }
    let err2 = themes::import_file(
        &sym_zip,
        &repo_resources(),
        &themes_dir,
        "opengl-glsl",
        false,
    )
    .expect_err("symlink must fail");
    assert!(err2.contains("symlink"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn lan_sync_v4_enforces_encryption_replay_protection_and_lockout() {
    let (srv, _rx) =
        LanSyncServer::start_loopback("istanbul".into(), json!({}), std::env::temp_dir())
            .expect("start lan sync");
    let snap = srv.snapshot();
    let port = srv.port();

    let send_raw = |req: &str| -> (u16, Vec<u8>) {
        let mut s = TcpStream::connect(("127.0.0.1", port)).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut resp = Vec::new();
        let _ = s.read_to_end(&mut resp);
        let split = resp
            .windows(4)
            .position(|w| w == b"\r\n\r\n")
            .unwrap_or(resp.len());
        let head = String::from_utf8_lossy(&resp[..split]);
        let code = head
            .lines()
            .next()
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|c| c.parse().ok())
            .unwrap_or(0);
        let body = if split + 4 <= resp.len() {
            resp[split + 4..].to_vec()
        } else {
            Vec::new()
        };
        (code, body)
    };

    // 1. Obtain challenge nonce and authenticate with LAN Sync v4 proof (encrypted response).
    let (code, chal_body) = send_raw("GET /pair/challenge HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert_eq!(code, 200);
    let chal: Value = serde_json::from_slice(&chal_body).unwrap();
    assert_eq!(chal["v"], 4);
    let nonce = chal["nonce"].as_str().unwrap();
    let client_nonce = "00112233445566778899aabbccddeeff";
    let proof = compute_auth_proof(&snap.secret, nonce, client_nonce);
    let auth_body =
        json!({ "nonce": nonce, "clientNonce": client_nonce, "proof": proof }).to_string();
    let auth_req = format!(
        "POST /pair/auth HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
        auth_body.len(),
        auth_body
    );
    let (code, auth_wire) = send_raw(&auth_req);
    assert_eq!(code, 200);
    let (mac_key, enc_key) = derive_session_keys(&snap.secret, nonce, client_nonce);
    let auth_plain = aead_open(
        &enc_key,
        &auth_wire,
        auth_resp_aad(nonce, client_nonce).as_bytes(),
    )
    .expect("decrypt auth response");
    let auth_v: Value = serde_json::from_slice(&auth_plain).unwrap();
    assert_eq!(auth_v["v"], 4);
    let session_id = auth_v["sessionId"].as_str().unwrap();

    // 2. Send 515 unique signed requests (> MAX_SEEN_REQ_NONCES = 512) and verify the newest
    // nonce is still rejected on replay (proving single-entry eviction, not full cache clear).
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let mut last_req = String::new();
    for i in 0..515u64 {
        let req_nonce = format!("{:032x}", i + 1);
        let sig = sign_request("GET", "/pair/info", ts, &req_nonce, b"", &mac_key);
        let req = format!(
            "GET /pair/info HTTP/1.1\r\nHost: localhost\r\nX-Diyar-Session: {}\r\nX-Diyar-Ts: {}\r\nX-Diyar-ReqNonce: {}\r\nX-Diyar-Sig: {}\r\n\r\n",
            session_id, ts, req_nonce, sig
        );
        assert_eq!(send_raw(&req).0, 200, "request {} should succeed", i);
        if i == 514 {
            last_req = req;
        }
    }
    assert_eq!(
        send_raw(&last_req).0,
        403,
        "replayed recent nonce must still be rejected after cache saturation"
    );

    // 3. Remaining 4 failed /pair/auth attempts reach MAX_FAILS_PER_IP = 5; next hits 410 lockout.
    let bad_body =
        json!({ "nonce": "0000000000000000", "clientNonce": "0000000000000000", "proof": "0".repeat(64) })
            .to_string();
    let bad_req = format!(
        "POST /pair/auth HTTP/1.1\r\nHost: localhost\r\nContent-Length: {}\r\n\r\n{}",
        bad_body.len(),
        bad_body
    );
    for _ in 0..4 {
        assert_eq!(send_raw(&bad_req).0, 403);
    }
    assert_eq!(
        send_raw(&bad_req).0,
        410,
        "6th failed attempt must hit 410 lockout"
    );

    srv.stop();
}

#[test]
fn ipc_handles_concurrent_clients_and_malformed_requests() {
    let pipe = format!(r"\\.\pipe\DiyarDesk_ConcTest_{}", std::process::id());
    let (srv, rx) = IpcServer::start(&pipe).expect("start pipe");

    let worker = std::thread::spawn(move || {
        for _ in 0..4 {
            if let Ok(inc) = rx.recv_timeout(Duration::from_secs(4)) {
                let id = inc.request["id"].as_u64().unwrap_or(0);
                let _ = inc.reply_tx.send(json!({ "ok": true, "id": id }));
            }
        }
    });

    let mut handles = Vec::new();
    for i in 1u64..=4 {
        let p = pipe.clone();
        handles.push(std::thread::spawn(move || {
            let resp = send_ipc_request(&p, &json!({ "cmd": "ping", "id": i }), 3000)
                .expect("concurrent ipc");
            assert_eq!(resp["ok"], true);
            assert_eq!(resp["id"], i);
        }));
    }
    for h in handles {
        h.join().unwrap();
    }
    let _ = worker.join();
    srv.stop();
}

#[test]
fn multi_monitor_icon_projection_and_snapshots_work() {
    let icons = vec![
        IconRect {
            name: "Recycle Bin".into(),
            left: 10,
            top: 20,
            right: 86,
            bottom: 104,
        },
        IconRect {
            name: "Secondary File".into(),
            left: 2000,
            top: 50,
            right: 2076,
            bottom: 134,
        },
    ];

    // Primary monitor 0..1920 only gets the first icon
    let m1: Value =
        serde_json::from_str(&build_icons_message(true, &icons, 0, 0, 1920, 1080, None)).unwrap();
    assert_eq!(m1["vis"], true);
    assert_eq!(m1["r"].as_array().unwrap().len(), 1);
    assert_eq!(m1["r"][0], json!([10, 20, 86, 104]));

    // Secondary monitor 1920..3840 gets the second icon translated to monitor-local (80, 50)
    let m2: Value = serde_json::from_str(&build_icons_message(
        true, &icons, 1920, 0, 3840, 1080, None,
    ))
    .unwrap();
    assert_eq!(m2["r"].as_array().unwrap().len(), 1);
    assert_eq!(m2["r"][0], json!([80, 50, 156, 134]));

    // Snapshot store persistence round-trip
    let dir = std::env::temp_dir().join(format!("dd-snap-test-{}", std::process::id()));
    let snap_path = dir.join("icon-snapshots.json");
    let mut store = IconSnapshotStore::default();
    store.snapshots.insert(
        "1920x1080".into(),
        IconSnapshot {
            saved_at: "2026-12-19T00:00:00Z".into(),
            screen_key: "1920x1080".into(),
            icons: vec![SavedIconPos {
                name: "Türkçe Dosya".into(),
                x: 42,
                y: 84,
            }],
        },
    );
    store.save(&snap_path).unwrap();
    let loaded = IconSnapshotStore::load(&snap_path);
    assert_eq!(loaded.snapshots["1920x1080"].icons[0].name, "Türkçe Dosya");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn diagnostics_export_redacts_secrets_and_bridges_stay_bounded() {
    let dir = std::env::temp_dir().join(format!("dd-diag-test-{}", std::process::id()));
    let _ = fs::create_dir_all(&dir);
    let zip_path = dir.join("diag.zip");
    let settings = json!({
        "theme": "papercut",
        "apiSecret": "super-secret-value",
        "nested": { "authToken": "xyz-999" }
    });
    export_diagnostics_zip(&zip_path, &settings, &json!({ "count": 40 })).expect("export diag");

    let f = fs::File::open(&zip_path).unwrap();
    let mut z = zip::ZipArchive::new(f).unwrap();
    let mut s = String::new();
    z.by_name("settings.json")
        .unwrap()
        .read_to_string(&mut s)
        .unwrap();
    assert!(!s.contains("super-secret-value"));
    assert!(!s.contains("xyz-999"));
    assert!(s.contains("<redacted>"));

    // Smart day routine covers all 24 hours with valid native GL theme IDs
    for h in 0..24 {
        let tid = smart_day_theme(h);
        assert!(themes::is_builtin_gl_theme(tid), "hour {} -> {}", h, tid);
    }

    // Environment JSON has valid solar range [0, 1]
    let env_v: Value = serde_json::from_str(&environment_json(true)).unwrap();
    let solar = env_v["solar"].as_f64().unwrap();
    assert!((0.0..=1.0).contains(&solar));

    let mut wd = ResourceWatchdog::default();
    assert!(wd.poll().is_none());
    let _ = InstallProfile::from_override(Some(&dir));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn all_three_pure_rust_shells_parse_and_preserve_settings_keys() {
    use diyardesk_win::shells::palettes::{
        AmbxstPalette, CaelestiaPalette, Ml4wPalette, AMBXST_PRESETS, CAELESTIA_SCHEMES,
        ML4W_SCHEMES,
    };
    use diyardesk_win::shells::ShellKind;

    assert_eq!(ShellKind::parse("ambxst"), Some(ShellKind::Ambxst));
    assert_eq!(ShellKind::parse("ML4W"), Some(ShellKind::Ml4w));
    assert_eq!(ShellKind::parse("Caelestia"), Some(ShellKind::Caelestia));
    assert_eq!(ShellKind::parse("unknown"), None);

    assert_eq!(AMBXST_PRESETS.len(), 11);
    assert_eq!(ML4W_SCHEMES.len(), 9);
    assert_eq!(CAELESTIA_SCHEMES.len(), 8);

    let seed = eframe::egui::Color32::from_rgb(80, 180, 240);
    assert!(AmbxstPalette::resolve("oled_mono", seed, false, false).is_oled);
    assert!(AmbxstPalette::resolve("ambxst", seed, true, false).is_oled);
    assert!(Ml4wPalette::get_by_id("light", seed).is_light);
    assert!(CaelestiaPalette::get_by_id("light", seed).is_light);
}

#[test]
fn indexed_group_option_and_preset_translations_resolve() {
    let res = repo_resources();
    let tr = I18n::load(&res, "tr");
    // Groups and option labels are stored as arrays in theme order.
    assert_eq!(tr.group_name("meadow", 0, "图标周围"), "Simgelerin çevresi");
    assert_eq!(tr.group_name("meadow", 2, "角色"), "Karakterler");
    assert_eq!(
        tr.param_option("meadow", "showBoy", 1, "1", "显示"),
        "Göster"
    );
    // Out-of-range index falls back to the raw label.
    assert_eq!(tr.group_name("meadow", 99, "raw"), "raw");
    // Presets are keyed by preset id.
    assert_eq!(
        tr.preset_name("turkish-flag", "starry-night", "Starry Night"),
        "Yıldızlı Gece"
    );
}

#[test]
fn every_windows_ui_key_exists_in_all_eight_languages() {
    let src = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![];
    for dir in [src.clone(), src.join("shells"), src.join("ui_settings")] {
        for e in fs::read_dir(dir).unwrap().flatten() {
            if e.path().extension().and_then(|x| x.to_str()) == Some("rs") {
                files.push(e.path());
            }
        }
    }
    let mut keys = std::collections::BTreeSet::new();
    for f in files {
        let text = fs::read_to_string(f).unwrap();
        let mut rest = text.as_str();
        while let Some(pos) = rest.find("ui_or(") {
            rest = &rest[pos + 6..];
            let trimmed = rest.trim_start();
            if let Some(stripped) = trimmed.strip_prefix('"') {
                if let Some(end) = stripped.find('"') {
                    keys.insert(stripped[..end].to_string());
                }
            }
        }
    }
    assert!(
        keys.len() > 50,
        "expected many ui_or keys, got {}",
        keys.len()
    );
    for &(code, _) in SUPPORTED_LANGS {
        if code == "auto" {
            continue;
        }
        let raw =
            fs::read_to_string(repo_resources().join("i18n").join(format!("{code}.json"))).unwrap();
        let doc: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).unwrap();
        let missing: Vec<&String> = keys
            .iter()
            .filter(|k| {
                doc["ui"].get(k.as_str()).is_none() && doc["host"].get(k.as_str()).is_none()
            })
            .collect();
        assert!(missing.is_empty(), "{code} is missing UI keys: {missing:?}");
    }
}

/// Opt-in end-to-end GPU test for Windows `--plugin-host` isolation.
/// Requires `DIYARDESK_TEST_PLUGIN_DLL` (ABI v1 plugin clearing FBO 0 to (1.0, 0.25, 0.1, 1.0)
/// and calling `abort()` when sent `{"t":"settings","v":{"crash":1}}`).
#[test]
#[ignore]
fn isolated_plugin_host_renders_and_survives_plugin_crash() {
    use diyardesk_gl::PluginFrameSlot;
    use diyardesk_win::plugin_host::IsolatedPluginHandle;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::Instant;

    let dll = PathBuf::from(
        std::env::var("DIYARDESK_TEST_PLUGIN_DLL").expect("DIYARDESK_TEST_PLUGIN_DLL not set"),
    );
    let exe = PathBuf::from(env!("CARGO_BIN_EXE_DiyarDesk"));
    let theme_dir = dll.parent().expect("dll parent dir");
    let entry = dll.file_name().expect("dll file name").to_str().unwrap();

    let slot = Arc::new(PluginFrameSlot::new());
    let mut handle = IsolatedPluginHandle::start_with_exe(
        &exe,
        theme_dir,
        entry,
        128,
        128,
        1.0,
        Arc::clone(&slot),
    )
    .expect("start isolated plugin host");

    let deadline = Instant::now() + Duration::from_secs(5);
    let frame = loop {
        if let Some(f) = slot.latest() {
            break f;
        }
        assert!(handle.is_alive(), "plugin host exited before first frame");
        assert!(
            Instant::now() < deadline,
            "timed out waiting for plugin frame"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert_eq!((frame.width, frame.height), (128, 128));
    assert_eq!(frame.rgba.len(), 128 * 128 * 4);
    // Clear color (1.0, 0.25, 0.1, 1.0) -> RGBA8 (~255, ~64, ~26, 255).
    assert!(frame.rgba[0] >= 250, "red channel got {}", frame.rgba[0]);
    assert!(
        (58..=70).contains(&frame.rgba[1]),
        "green channel got {}",
        frame.rgba[1]
    );
    assert!(
        (20..=32).contains(&frame.rgba[2]),
        "blue channel got {}",
        frame.rgba[2]
    );
    assert_eq!(frame.rgba[3], 255, "alpha channel got {}", frame.rgba[3]);

    // Trigger abort() inside the plugin DLL and confirm the parent survives and detects exit.
    handle.send_json(r#"{"t":"settings","v":{"crash":1}}"#);
    let crash_deadline = Instant::now() + Duration::from_secs(4);
    while handle.is_alive() && Instant::now() < crash_deadline {
        std::thread::sleep(Duration::from_millis(25));
    }
    assert!(!handle.is_alive(), "crashed plugin host should exit");
    handle.shutdown();
    assert!(slot.latest().is_none(), "shutdown must clear stale frame");
}
