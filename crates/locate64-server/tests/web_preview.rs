#![cfg(unix)]
//! The web app's Preview pane in a real browser (content-access/07): an
//! in-process Server serves the built web app (`web/dist`) and real fixture
//! files; `web/tests/browser/smoke.mjs` drives headless Chrome through the
//! page (sign in, search, preview each kind) and checks what the pane shows.
//!
//! Needs `web/dist` (`npm run build` in `web/`), `node` and a Chrome or
//! Chromium (`LOCATE64_CHROME` names one; a Playwright cache is found by
//! itself); the video fixture also needs `ffmpeg`. Without them the test
//! passes without checking anything, as the other web app tests do for a
//! missing bundle; set `LOCATE64_REQUIRE_BROWSER` (and
//! `LOCATE64_REQUIRE_WEB_DIST`) to fail instead, as CI should.
use crate::common;
use crate::web_app::built_bundle;

use locate64_server::{
    Effect, Permission, Seed, SeedDatabase, SeedRoot, SeedRule, SeedUser, Server, ServerOptions,
    WebApp,
};
use serde_json::json;
use std::path::Path;

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn user(name: &str, permission: Permission) -> SeedUser {
    SeedUser {
        name: name.into(),
        password: Some(format!("{name}-pw")),
        disabled: None,
        rules: Some(vec![SeedRule {
            database: "main".into(),
            path: None,
            effect: Effect::Allow,
            permission,
        }]),
    }
}

fn png() -> Vec<u8> {
    let img = image::RgbImage::from_fn(64, 48, |x, y| {
        image::Rgb([(x * 4) as u8, (y * 5) as u8, 90])
    });
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).unwrap();
    out.into_inner()
}

/// A one-page PDF with a black box and a line of Helvetica text.
fn pdf() -> Vec<u8> {
    let content = "0 0 0 rg 20 20 160 80 re f BT /F1 24 Tf 20 140 Td (locate64 pdf) Tj ET";
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 240 200] /Contents 4 0 R \
         /Resources << /Font << /F1 5 0 R >> >> >>"
            .to_string(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = Vec::new();
    for (i, body) in objects.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{body}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objects.len() + 1
        )
        .bytes(),
    );
    out
}

/// One second of 8 kHz mono 8-bit PCM.
fn wav() -> Vec<u8> {
    let samples: Vec<u8> = (0..8000)
        .map(|i| if (i / 20) % 2 == 0 { 100 } else { 156 })
        .collect();
    let mut out = b"RIFF".to_vec();
    out.extend((36 + samples.len() as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes());
    out.extend([1, 0, 1, 0]); // PCM, mono
    out.extend(8000u32.to_le_bytes());
    out.extend(8000u32.to_le_bytes());
    out.extend([1, 0, 8, 0]);
    out.extend(b"data");
    out.extend((samples.len() as u32).to_le_bytes());
    out.extend(samples);
    out
}

fn zip() -> Vec<u8> {
    use std::io::Write;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for name in ["readme.txt", "src/main.rs"] {
        w.start_file(name, opts).unwrap();
        w.write_all(name.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

/// 20 seconds of VP8 noise at a bitrate that makes the file MiBs long,
/// so seeking cannot be served from what the browser already buffered.
/// `None` without ffmpeg (or libvpx); ffmpeg gets no stdin and 60 s.
fn webm(path: &Path) -> Option<()> {
    let mut child = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-f", "lavfi", "-i"])
        .arg("nullsrc=size=320x240:rate=25:duration=20,geq=random(1)*255:128:128")
        .args([
            "-c:v", "libvpx", "-b:v", "8M", "-minrate", "8M", "-maxrate", "8M", "-y",
        ])
        .arg(path)
        .stdin(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match child.try_wait().ok()? {
            Some(status) => return status.success().then_some(()),
            None if std::time::Instant::now() > deadline => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
            None => std::thread::sleep(std::time::Duration::from_millis(50)),
        }
    }
}

#[tokio::test]
async fn the_preview_pane_renders_each_kind_of_fixture_in_a_browser() {
    let Some(files) = built_bundle() else { return };
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/tests/browser/smoke.mjs");

    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let scan = fixtures.path().join("scan-root");
    let markup = "<b>not bold</b> <img src=x onerror=alert(1)> <script>alert(2)</script>\nline two";
    write(&scan.join("zzmarkup.txt"), markup.as_bytes());
    write(&scan.join("zzphoto.png"), &png());
    write(&scan.join("zzpaper.pdf"), &pdf());
    write(&scan.join("zztone.wav"), &wav());
    write(&scan.join("zzbundle.zip"), &zip());
    write(
        &scan.join("zzbinary.dat"),
        b"\0\x01\x02\x03 binary \xff\xfe",
    );
    write(&scan.join("zzfolder/a.txt"), b"aaaaaaaaaa");
    write(&scan.join("zzfolder/sub/b.txt"), b"b");
    let clip = scan.join("zzclip.webm");
    let clip_for_ffmpeg = clip.clone();
    let has_video = tokio::task::spawn_blocking(move || webm(&clip_for_ffmpeg))
        .await
        .unwrap()
        .is_some();
    if !has_video {
        assert!(
            std::env::var_os("LOCATE64_REQUIRE_BROWSER").is_none(),
            "LOCATE64_REQUIRE_BROWSER is set but ffmpeg (with libvpx) is not available"
        );
        eprintln!("no ffmpeg (or no libvpx): the video seeking check is skipped");
    }

    let len = |name: &str| {
        std::fs::metadata(scan.join(name))
            .map(|m| m.len())
            .unwrap_or(1)
    };
    let clip_len = len("zzclip.webm");
    let mut tree = vec![
        common::dir("/pub", 1),
        common::file("/pub/zzmarkup.txt", len("zzmarkup.txt"), 1),
        common::file("/pub/zzphoto.png", len("zzphoto.png"), 1),
        common::file("/pub/zzpaper.pdf", len("zzpaper.pdf"), 1),
        common::file("/pub/zztone.wav", len("zztone.wav"), 1),
        common::file("/pub/zzbundle.zip", len("zzbundle.zip"), 1),
        common::file("/pub/zzbinary.dat", len("zzbinary.dat"), 1),
        common::dir("/pub/zzfolder", 1),
        common::file("/pub/zzfolder/a.txt", 10, 1),
        common::dir("/pub/zzfolder/sub", 1),
        common::file("/pub/zzfolder/sub/b.txt", 1, 1),
    ];
    if has_video {
        tree.push(common::file("/pub/zzclip.webm", len("zzclip.webm"), 1));
    }
    let index = fixtures.path().join("main.l64");
    std::fs::write(&index, common::bytes_of(tree, None)).unwrap();
    let seed = Seed {
        databases: vec![SeedDatabase {
            name: "main".into(),
            index_source: Some(index),
            roots: vec![SeedRoot {
                scan_path: scan,
                published_path: "/pub".into(),
                exclude: vec![],
                global_exclude: true,
            }],
            ..SeedDatabase::default()
        }],
        users: vec![
            user("reader", Permission::Content),
            user("viewer", Permission::Metadata),
        ],
        admin_password: Some("admin-pw".into()),
        ..Seed::default()
    };
    let mut options = ServerOptions::new(state.path().to_path_buf(), seed);
    options.web_app = Some(WebApp::from_files(files));
    let server = Server::start(options).await.unwrap();

    let mut reader = vec![
        json!({"name": "zzmarkup.txt", "kind": "text", "text": markup}),
        json!({"name": "zzphoto.png", "kind": "image"}),
        json!({"name": "zzpaper.pdf", "kind": "pdf"}),
        json!({"name": "zztone.wav", "kind": "audio"}),
        json!({"name": "zzbundle.zip", "kind": "archive", "entries": ["readme.txt", "src/main.rs"]}),
        json!({"name": "zzfolder", "kind": "folder", "prefix": "Folder · 3 Entries · "}),
        json!({"name": "zzbinary.dat", "kind": "none", "reason": "binary file"}),
        json!({"name": "zzphoto.png", "kind": "thumbnails"}),
        json!({"name": "zzfolder", "kind": "phoneRow", "size": " · 11 B · "}),
    ];
    if has_video {
        reader.push(json!({"name": "zzclip.webm", "kind": "video", "size": clip_len}));
    }
    let config = json!({
        "base": format!("http://{}/", server.addr()),
        "sessions": [
            {"user": "reader", "password": "reader-pw", "checks": reader},
            {"user": "viewer", "password": "viewer-pw", "expectRefused": true, "checks": [
                {"name": "zzmarkup.txt", "kind": "none", "reason": "Ask the Admin for access to its content"},
            ]},
        ],
    });

    run_script(script, config.to_string()).await;
}

/// Runs a browser script under node and fails the test with its log unless it
/// passed; exit code 77 (no Chrome) and a missing node skip unless
/// `LOCATE64_REQUIRE_BROWSER` is set. The scripts end themselves after 150 s,
/// so the blocking call cannot hang.
async fn run_script(script: std::path::PathBuf, config: String) {
    let output = tokio::task::spawn_blocking(move || {
        std::process::Command::new("node")
            .arg(script)
            .arg(config)
            .output()
    })
    .await
    .unwrap();
    let output = match output {
        Ok(o) => o,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            assert!(
                std::env::var_os("LOCATE64_REQUIRE_BROWSER").is_none(),
                "node not found"
            );
            eprintln!("node not found; skipping the browser smoke test");
            return;
        }
        Err(e) => panic!("cannot run node: {e}"),
    };
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    if output.status.code() == Some(77) {
        assert!(
            std::env::var_os("LOCATE64_REQUIRE_BROWSER").is_none(),
            "no Chrome found: {log}"
        );
        eprintln!("no Chrome found; skipping the browser smoke test");
        return;
    }
    assert!(output.status.success(), "browser smoke test failed:\n{log}");
    eprintln!("{log}");
}

/// A Server with the Database "main" (four fixture names under /pub) and the Users "syncer" and "other",
/// serving the built web app; the temp dirs live as long as the second value.
async fn local_search_server(
    files: Vec<(String, Vec<u8>)>,
) -> (
    locate64_server::RunningServer,
    (tempfile::TempDir, tempfile::TempDir),
) {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let mut tree = vec![common::dir("/pub", 1)];
    for name in ["alpha.txt", "alpha-two.txt", "beta.txt", "gamma.txt"] {
        tree.push(common::file(&format!("/pub/{name}"), 10, 1));
    }
    let index = fixtures.path().join("main.l64");
    std::fs::write(&index, common::bytes_of(tree, None)).unwrap();
    let seed = Seed {
        databases: vec![SeedDatabase {
            name: "main".into(),
            index_source: Some(index),
            roots: vec![SeedRoot {
                scan_path: fixtures.path().to_path_buf(),
                published_path: "/pub".into(),
                exclude: vec![],
                global_exclude: true,
            }],
            ..SeedDatabase::default()
        }],
        users: vec![
            user("syncer", Permission::Metadata),
            user("other", Permission::Metadata),
        ],
        admin_password: Some("admin-pw".into()),
        ..Seed::default()
    };
    let mut options = ServerOptions::new(state.path().to_path_buf(), seed);
    options.web_app = Some(WebApp::from_files(files));
    let server = Server::start(options).await.unwrap();

    (server, (fixtures, state))
}

#[tokio::test]
async fn the_worker_syncs_a_database_into_opfs_and_searches_it_in_a_browser() {
    let Some(files) = built_bundle() else { return };
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/tests/browser/local-sync.mjs");
    let worker = files
        .iter()
        .map(|(name, _)| name.trim_start_matches('/'))
        .find(|name| name.starts_with("assets/worker-") && name.ends_with(".js"))
        .expect("the bundle has a Worker asset")
        .to_string();

    let (server, _keep) = local_search_server(files).await;

    let config = json!({
        "base": format!("http://{}/", server.addr()),
        "user": "syncer",
        "password": "syncer-pw",
        "database": "main",
        "worker": worker,
        "query": "alpha",
        "expect": ["alpha.txt", "alpha-two.txt"],
        "other": "other",
    });
    run_script(script, config.to_string()).await;
}

#[tokio::test]
async fn search_locally_through_the_window_syncs_restores_and_empties_opfs_in_a_browser() {
    let Some(files) = built_bundle() else { return };
    let script =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../web/tests/browser/local-toggle.mjs");
    let (server, _keep) = local_search_server(files).await;
    let config = json!({
        "base": format!("http://{}/", server.addr()),
        "user": "syncer",
        "password": "syncer-pw",
        "database": "main",
        "query": "alpha",
        "expect": ["alpha.txt", "alpha-two.txt"],
    });
    run_script(script, config.to_string()).await;
}
