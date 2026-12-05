//! Thumbnails (`GET /api/v1/databases/{db}/thumbnail`) over real HTTP: image
//! fixtures built here, seeded Users, an in-process Server with an injected
//! clock for the negative-cache TTL.
use crate::common;

use crate::support;

use locate64_server::AuditRecord;
use locate64_server::{
    ContentSettings, Effect, ManualClock, Permission, Seed, SeedDatabase, SeedRoot, SeedRule,
    SeedUser, Server, ServerOptions,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

const SOURCE_LIMIT: u64 = 100_000;
const TTL: u64 = 60;

struct Harness {
    _server: locate64_server::RunningServer,
    _state: tempfile::TempDir,
    _fixtures: tempfile::TempDir,
    scan: PathBuf,
    clock: Arc<ManualClock>,
    http: reqwest::Client,
    base: String,
    meta: String,
    reader: String,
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

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// A gradient so that the encoded size does not depend on the file name.
fn gradient(width: u32, height: u32) -> image::RgbImage {
    image::RgbImage::from_fn(width, height, |x, y| {
        image::Rgb([
            (x / 3 % 256) as u8,
            (y / 3 % 256) as u8,
            ((x + y) / 5 % 256) as u8,
        ])
    })
}

fn encode(img: &image::RgbImage, format: image::ImageFormat) -> Vec<u8> {
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, format).unwrap();
    out.into_inner()
}

/// The JPEG with an Exif segment that says `orientation`.
fn with_exif_orientation(jpeg: &[u8], orientation: u16) -> Vec<u8> {
    let mut tiff = b"II*\0\x08\0\0\0".to_vec();
    tiff.extend([1, 0]); // one entry
    tiff.extend([0x12, 0x01, 3, 0, 1, 0, 0, 0]); // Orientation, SHORT, count 1
    tiff.extend(orientation.to_le_bytes());
    tiff.extend([0, 0]);
    tiff.extend([0, 0, 0, 0]); // no next IFD
    let mut body = b"Exif\0\0".to_vec();
    body.extend(tiff);
    let mut out = jpeg[..2].to_vec(); // SOI
    out.extend([0xFF, 0xE1]);
    out.extend(((body.len() + 2) as u16).to_be_bytes());
    out.extend(body);
    out.extend(&jpeg[2..]);
    out
}

/// Incompressible bytes, so a PNG of them is as large as its pixels.
fn noise_png(side: u32) -> Vec<u8> {
    let mut state = 0x1234_5678_u32;
    let img = image::RgbImage::from_fn(side, side, |_, _| {
        let mut next = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        };
        image::Rgb([next(), next(), next()])
    });
    encode(&img, image::ImageFormat::Png)
}

const FILES: [&str; 13] = [
    "bomb.svg",
    "logo.svg",
    "evil.svg",
    "clip.mp4",
    "photo.png",
    "small.png",
    "portrait.jpg",
    "notes.txt",
    "broken.png",
    "huge.png",
    "a.png",
    "b.png",
    "c.png",
];

async fn harness_with(configure: impl FnOnce(&mut ContentSettings)) -> Harness {
    harness_full(|o| configure(&mut o.content)).await
}

/// The ffmpeg on this machine, if any (video tests are skipped without it).
fn ffmpeg_present() -> bool {
    std::process::Command::new("ffmpeg")
        .arg("-version")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|s| s.success())
}

/// A two-second 320x240 test pattern, made with ffmpeg's lavfi source.
fn make_clip(path: &Path) {
    if !ffmpeg_present() {
        return;
    }
    let status = std::process::Command::new("ffmpeg")
        .args(["-v", "error", "-f", "lavfi", "-i"])
        .arg("testsrc=size=320x240:rate=10:duration=2")
        .args(["-pix_fmt", "yuv420p"])
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success());
}

async fn harness_full(configure: impl FnOnce(&mut ServerOptions)) -> Harness {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let scan = fixtures.path().join("scan-root");
    write(
        &scan.join("photo.png"),
        &encode(&gradient(600, 300), image::ImageFormat::Png),
    );
    write(
        &scan.join("small.png"),
        &encode(&gradient(40, 20), image::ImageFormat::Png),
    );
    write(
        &scan.join("portrait.jpg"),
        &with_exif_orientation(&encode(&gradient(600, 300), image::ImageFormat::Jpeg), 6),
    );
    write(&scan.join("notes.txt"), b"just words");
    write(
        &scan.join("logo.svg"),
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="400" height="100">
            <rect width="400" height="100" fill="#0000ff"/></svg>"##,
    );
    // a drawing that has a script and points at a file that would show red
    let red = fixtures.path().join("red.svg");
    write(
        &red,
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50">
            <rect width="50" height="50" fill="#ff0000"/></svg>"##,
    );
    write(
        &scan.join("evil.svg"),
        format!(
            r##"<svg xmlns="http://www.w3.org/2000/svg" width="50" height="50" onload="x()">
                <script>throw new Error("ran")</script>
                <image width="50" height="50" href="{}"/>
                <image width="50" height="50" href="http://127.0.0.1:9/x.svg"/>
                <rect width="10" height="10" fill="#0000ff"/></svg>"##,
            red.display()
        )
        .as_bytes(),
    );
    // 30 times the canvas, ten octaves of turbulence and a wide blur
    write(
        &scan.join("bomb.svg"),
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="100" height="100">
            <filter id="f" x="-15" y="-15" width="30" height="30">
              <feTurbulence baseFrequency="0.05" numOctaves="10"/>
              <feGaussianBlur stdDeviation="50"/></filter>
            <rect width="100" height="100" filter="url(#f)"/></svg>"##,
    );
    make_clip(&scan.join("clip.mp4"));
    let mut broken = encode(&gradient(40, 20), image::ImageFormat::Png);
    let middle = broken.len() / 2;
    broken[middle] ^= 0xFF;
    write(&scan.join("broken.png"), &broken);
    write(&scan.join("huge.png"), &noise_png(200));
    for name in ["a.png", "b.png", "c.png"] {
        write(
            &scan.join(name),
            &encode(&gradient(300, 300), image::ImageFormat::Png),
        );
    }
    let mut tree = vec![common::dir("/pub", 1)];
    for name in FILES.into_iter().chain(["gone.png"]) {
        tree.push(common::file(&format!("/pub/{name}"), 1000, 1));
    }
    let index = fixtures.path().join("main.l64");
    std::fs::write(&index, common::bytes_of(tree, None)).unwrap();
    let seed = Seed {
        admin_password: Some("pw".into()),
        databases: vec![SeedDatabase {
            name: "main".into(),
            index_source: Some(index),
            roots: vec![SeedRoot {
                scan_path: scan.clone(),
                published_path: "/pub".into(),
                exclude: vec![],
                global_exclude: true,
            }],
            ..SeedDatabase::default()
        }],
        users: vec![
            user("meta", Permission::Metadata),
            user("reader", Permission::Content),
        ],
        ..Seed::default()
    };
    let mut options = ServerOptions::new(state.path().to_path_buf(), seed);
    options.content = ContentSettings {
        thumbnail_max_source_bytes: SOURCE_LIMIT,
        thumbnail_negative_ttl: Duration::from_secs(TTL),
        ..ContentSettings::default()
    };
    // video tests opt in to the real ffmpeg; nothing else may depend on it
    options.content.ffmpeg_path = "/nonexistent/ffmpeg".to_string();
    options.content.svg_renderer_path = env!("CARGO_BIN_EXE_locate64-svg-render").to_string();
    configure(&mut options);
    let clock = Arc::new(ManualClock::new(1_000_000));
    let server = Server::start_with_clock(options, clock.clone())
        .await
        .unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let meta = support::api_token_for(&http, &base, "meta", "meta-pw", "t").await;
    let reader = support::api_token_for(&http, &base, "reader", "reader-pw", "t").await;
    Harness {
        _server: server,
        _state: state,
        _fixtures: fixtures,
        scan,
        clock,
        http,
        base,
        meta,
        reader,
    }
}

async fn harness() -> Harness {
    harness_with(|_| {}).await
}

/// What a thumbnail request answered: status, content type and body.
struct Answer {
    status: u16,
    content_type: Option<String>,
    body: Vec<u8>,
}

impl Answer {
    fn dimensions(&self) -> (u32, u32) {
        assert_eq!(self.status, 200);
        let img = image::load_from_memory(&self.body).unwrap();
        (img.width(), img.height())
    }
}

impl Harness {
    async fn get_as(&self, token: &str, path: &str, size: Option<&str>) -> Answer {
        let mut url =
            url::Url::parse(&format!("{}/api/v1/databases/main/thumbnail", self.base)).unwrap();
        url.query_pairs_mut().append_pair("path", path);
        if let Some(size) = size {
            url.query_pairs_mut().append_pair("size", size);
        }
        let r = self.http.get(url).bearer_auth(token).send().await.unwrap();
        Answer {
            status: r.status().as_u16(),
            content_type: r
                .headers()
                .get("content-type")
                .map(|v| v.to_str().unwrap().to_string()),
            body: r.bytes().await.unwrap().to_vec(),
        }
    }

    async fn thumb(&self, name: &str, size: u32) -> Answer {
        self.get_as(
            &self.reader,
            &format!("/pub/{name}"),
            Some(&size.to_string()),
        )
        .await
    }

    /// Replaces the file's bytes with `bytes` of the same length, keeping its
    /// modification time, so that only a cached answer can tell the
    /// difference.
    fn swap_in_place(&self, name: &str, bytes: Vec<u8>) {
        let path = self.scan.join(name);
        let mtime = std::fs::metadata(&path).unwrap().modified().unwrap();
        assert_eq!(bytes.len() as u64, std::fs::metadata(&path).unwrap().len());
        std::fs::write(&path, bytes).unwrap();
        std::fs::File::options()
            .write(true)
            .open(&path)
            .unwrap()
            .set_modified(mtime)
            .unwrap();
    }

    fn zeroed(&self, name: &str) -> Vec<u8> {
        vec![0; std::fs::metadata(self.scan.join(name)).unwrap().len() as usize]
    }
}

#[tokio::test]
async fn a_thumbnail_fits_the_bucket_and_keeps_the_aspect_ratio() {
    let h = harness().await;
    for (bucket, expected) in [(128, (128, 64)), (256, (256, 128)), (512, (512, 256))] {
        let a = h.thumb("photo.png", bucket).await;
        assert_eq!(a.status, 200);
        assert_eq!(a.content_type.as_deref(), Some("image/jpeg"));
        assert_eq!(a.dimensions(), expected, "bucket {bucket}");
    }
}

#[tokio::test]
async fn a_small_image_is_not_upscaled() {
    let h = harness().await;
    assert_eq!(h.thumb("small.png", 512).await.dimensions(), (40, 20));
}

#[tokio::test]
async fn exif_orientation_is_applied() {
    let h = harness().await;
    // 600x300 stored, rotated a quarter turn by its Exif: 300x600 shown
    assert_eq!(h.thumb("portrait.jpg", 128).await.dimensions(), (64, 128));
}

#[tokio::test]
async fn only_the_buckets_are_served() {
    let h = harness().await;
    for size in [None, Some("100"), Some("0"), Some("big")] {
        let a = h.get_as(&h.reader, "/pub/photo.png", size).await;
        assert_eq!(a.status, 400, "{size:?}");
    }
}

#[tokio::test]
async fn the_content_permission_and_a_visible_entry_are_required() {
    let h = harness().await;
    let a = h.get_as(&h.meta, "/pub/photo.png", Some("128")).await;
    assert_eq!(a.status, 403);
    let a = h.get_as(&h.reader, "/pub/nothing.png", Some("128")).await;
    assert_eq!(a.status, 404);
    let a = h.get_as(&h.reader, "/pub/gone.png", Some("128")).await;
    assert_eq!(a.status, 404);
}

#[tokio::test]
async fn non_images_and_files_over_the_size_limit_have_no_thumbnail() {
    let h = harness().await;
    assert!(std::fs::metadata(h.scan.join("huge.png")).unwrap().len() > SOURCE_LIMIT);
    for name in ["notes.txt", "huge.png"] {
        let a = h.thumb(name, 128).await;
        assert_eq!(a.status, 204, "{name}");
        assert!(a.body.is_empty());
    }
}

#[tokio::test]
async fn the_second_request_is_a_cache_hit_and_a_new_mtime_regenerates() {
    let h = harness().await;
    assert_eq!(h.thumb("photo.png", 128).await.dimensions(), (128, 64));
    // the file is now unreadable as an image, with the same size and mtime:
    // only the cache can still answer
    h.swap_in_place("photo.png", h.zeroed("photo.png"));
    assert_eq!(h.thumb("photo.png", 128).await.dimensions(), (128, 64));
    // another bucket is another entry
    assert_eq!(h.thumb("photo.png", 256).await.status, 204);
    // a changed mtime is a changed file
    let path = h.scan.join("photo.png");
    let later = std::fs::metadata(&path).unwrap().modified().unwrap() + Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&path)
        .unwrap()
        .set_modified(later)
        .unwrap();
    assert_eq!(h.thumb("photo.png", 128).await.status, 204);
}

#[tokio::test]
async fn a_corrupt_file_is_remembered_as_no_thumbnail_until_the_ttl() {
    let h = harness().await;
    let broken = std::fs::read(h.scan.join("broken.png")).unwrap();
    assert_eq!(h.thumb("broken.png", 128).await.status, 204);
    // repaired in place (same size and mtime): the failure is still remembered
    let mut fixed = broken.clone();
    let middle = fixed.len() / 2;
    fixed[middle] ^= 0xFF;
    h.swap_in_place("broken.png", fixed);
    assert_eq!(h.thumb("broken.png", 128).await.status, 204);
    h.clock.advance(Duration::from_secs(TTL - 1));
    assert_eq!(h.thumb("broken.png", 128).await.status, 204);
    h.clock.advance(Duration::from_secs(1));
    assert_eq!(h.thumb("broken.png", 128).await.dimensions(), (40, 20));
}

#[tokio::test]
async fn a_small_cap_evicts_the_least_recently_used_thumbnail() {
    // all three images give thumbnails of the same size
    let probe = harness().await;
    let one = probe.thumb("a.png", 128).await.body.len() as u64;
    drop(probe);
    let h = harness_with(|c| c.thumbnail_cache_bytes = one * 5 / 2).await;
    for name in ["a.png", "b.png"] {
        assert_eq!(h.thumb(name, 128).await.status, 200);
    }
    // a is used again, so b is the least recently used when c needs room
    assert_eq!(h.thumb("a.png", 128).await.status, 200);
    assert_eq!(h.thumb("c.png", 128).await.status, 200);
    for name in ["a.png", "b.png", "c.png"] {
        h.swap_in_place(name, h.zeroed(name));
    }
    assert_eq!(h.thumb("a.png", 128).await.status, 200, "a stays");
    assert_eq!(h.thumb("c.png", 128).await.status, 200, "c stays");
    assert_eq!(h.thumb("b.png", 128).await.status, 204, "b was evicted");
}

#[test]
fn the_thumbnail_settings_have_defaults_variables_and_ceilings() {
    let none = |_: &str| None;
    let o = ServerOptions::resolve(None, &none).unwrap();
    let c = &o.content;
    assert_eq!(c.thumbnail_cache_bytes, 1 << 30);
    assert_eq!(c.thumbnail_max_source_bytes, 64 << 20);
    assert_eq!(c.thumbnail_concurrency, 2);
    assert_eq!(c.thumbnail_timeout, Duration::from_secs(10));
    assert_eq!(c.thumbnail_negative_ttl, Duration::from_secs(3600));

    let file = "thumbnail_cache_bytes = 5000\nthumbnail_max_source_bytes = 6000\n\
                thumbnail_concurrency = 3\nthumbnail_timeout_seconds = 4\n\
                thumbnail_negative_ttl_seconds = 7\n";
    let c = ServerOptions::resolve(Some(file), &none).unwrap().content;
    assert_eq!(c.thumbnail_cache_bytes, 5000);
    assert_eq!(c.thumbnail_max_source_bytes, 6000);
    assert_eq!(c.thumbnail_concurrency, 3);
    assert_eq!(c.thumbnail_timeout, Duration::from_secs(4));
    assert_eq!(c.thumbnail_negative_ttl, Duration::from_secs(7));

    let env = |k: &str| (k == "LOCATE64_THUMBNAIL_CONCURRENCY").then(|| "5".to_string());
    let c = ServerOptions::resolve(Some(file), &env).unwrap().content;
    assert_eq!(c.thumbnail_concurrency, 5);

    for (key, ok, too_big) in [
        ("thumbnail_cache_bytes", 1u64 << 40, (1u64 << 40) + 1),
        ("thumbnail_max_source_bytes", 4 << 30, (4 << 30) + 1),
        ("thumbnail_concurrency", 16, 17),
        ("thumbnail_timeout_seconds", 600, 601),
        ("thumbnail_negative_ttl_seconds", 2_592_000, 2_592_001),
    ] {
        let seed = |n: u64| format!("{key} = {n}\n");
        assert!(
            ServerOptions::resolve(Some(&seed(ok)), &none).is_ok(),
            "{key}"
        );
        assert!(
            ServerOptions::resolve(Some(&seed(too_big)), &none).is_err(),
            "{key}"
        );
        assert!(
            ServerOptions::resolve(Some(&seed(0)), &none).is_err(),
            "{key}"
        );
    }
}

#[tokio::test]
async fn an_svg_is_rasterized_to_the_bucket() {
    let h = harness().await;
    let a = h.thumb("logo.svg", 256).await;
    // the drawing has transparency support, so it is a lossless WebP
    assert_eq!(a.content_type.as_deref(), Some("image/webp"));
    assert_eq!(a.dimensions(), (256, 64));
    let img = image::load_from_memory(&a.body).unwrap().to_rgba8();
    assert_eq!(img.get_pixel(100, 30).0, [0, 0, 255, 255]);
}

#[tokio::test]
async fn an_svg_with_a_script_and_an_external_image_neither_runs_nor_fetches() {
    let h = harness().await;
    let a = h.thumb("evil.svg", 128).await;
    assert_eq!(a.status, 200);
    let img = image::load_from_memory(&a.body).unwrap().to_rgba8();
    assert!(
        img.pixels().all(|p| p.0[3] == 0 || p.0[0] < 100),
        "the external file was drawn"
    );
}

#[tokio::test]
async fn a_video_yields_a_thumbnail_when_ffmpeg_is_present() {
    if !ffmpeg_present() {
        eprintln!("skipped: ffmpeg is not installed");
        return;
    }
    let h = harness_with(|c| c.ffmpeg_path = "ffmpeg".into()).await;
    let a = h.thumb("clip.mp4", 128).await;
    assert_eq!(a.status, 200);
    assert_eq!(a.content_type.as_deref(), Some("image/jpeg"));
    assert_eq!(a.dimensions(), (128, 96));
    // never enlarged
    assert_eq!(h.thumb("clip.mp4", 512).await.dimensions(), (320, 240));
    // the frame is the test pattern, not a blank
    let img = image::load_from_memory(&a.body).unwrap().to_rgb8();
    let first = img.get_pixel(0, 0);
    assert!(img.pixels().any(|p| p != first));
}

/// A Server whose log lines are collected.
async fn harness_logging(
    configure: impl FnOnce(&mut ContentSettings),
) -> (Harness, Arc<std::sync::Mutex<Vec<String>>>) {
    let lines = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sink = lines.clone();
    let h = harness_full(|o| {
        o.log = Some(Arc::new(move |l: &str| {
            sink.lock().unwrap().push(l.to_string())
        }));
        configure(&mut o.content);
    })
    .await;
    (h, lines)
}

fn ffmpeg_lines(lines: &Arc<std::sync::Mutex<Vec<String>>>) -> usize {
    lines
        .lock()
        .unwrap()
        .iter()
        .filter(|l| l.contains("ffmpeg"))
        .count()
}

#[tokio::test]
async fn without_ffmpeg_a_video_has_no_thumbnail_and_start_up_logs_it_once() {
    let (h, lines) = harness_logging(|_| {}).await;
    // whether or not this machine has ffmpeg, there is a file to ask about
    write(&h.scan.join("clip.mp4"), b"not really a video");
    for _ in 0..3 {
        let a = h.thumb("clip.mp4", 128).await;
        assert_eq!(a.status, 204);
        assert!(a.body.is_empty());
    }
    assert_eq!(ffmpeg_lines(&lines), 1, "{:?}", lines.lock().unwrap());
    // images are unaffected
    assert_eq!(h.thumb("photo.png", 128).await.status, 200);
}

#[cfg(unix)]
#[tokio::test]
async fn a_present_ffmpeg_is_logged_with_its_path_once_at_start_up() {
    let dir = tempfile::tempdir().unwrap();
    let fake = fake_ffmpeg(dir.path(), "exit 1");
    let (_h, lines) = harness_logging(|c| c.ffmpeg_path = fake.clone()).await;
    let lines = lines.lock().unwrap();
    let found: Vec<_> = lines
        .iter()
        .filter(|l| l.contains("ffmpeg found"))
        .collect();
    assert_eq!(found.len(), 1, "{lines:?}");
    assert!(found[0].contains(&fake), "{found:?}");
    assert!(!lines.iter().any(|l| l.contains("not found")), "{lines:?}");
}

/// An executable "ffmpeg" in `dir` that runs `body` for anything but the
/// start-up probe (`-version`), which it answers.
#[cfg(unix)]
fn fake_ffmpeg(dir: &Path, body: &str) -> String {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("ffmpeg");
    std::fs::write(
        &script,
        format!(
            "#!/bin/sh
[ \"$1\" = -version ] && {{ echo 'ffmpeg version fake'; exit 0; }}\n{body}\n"
        ),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    script.display().to_string()
}

/// A fake ffmpeg that hangs, recording its process id.
#[cfg(unix)]
fn hanging_ffmpeg(dir: &Path) -> (String, PathBuf) {
    let pid = dir.join("pid");
    let script = fake_ffmpeg(dir, &format!("echo $$ > {}\nexec sleep 60", pid.display()));
    (script, pid)
}

#[cfg(unix)]
#[tokio::test]
async fn a_hanging_ffmpeg_is_killed_at_the_timeout_and_reaped() {
    let tools = tempfile::tempdir().unwrap();
    let (script, pid_file) = hanging_ffmpeg(tools.path());
    let h = harness_with(|c| {
        c.ffmpeg_path = script;
        c.thumbnail_timeout = Duration::from_secs(1);
        c.thumbnail_concurrency = 1;
    })
    .await;
    // the clip need not be a real video: only the hang matters
    write(&h.scan.join("clip.mp4"), b"not really a video");
    let started = std::time::Instant::now();
    let a = h.thumb("clip.mp4", 128).await;
    assert_eq!(a.status, 204);
    assert!(started.elapsed() < Duration::from_secs(10));
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    // gone, not a zombie waiting to be reaped (a zombie still has a /proc entry)
    support::until(&format!("ffmpeg (pid {pid}) is gone"), || {
        std::future::ready(!Path::new(&format!("/proc/{pid}")).exists())
    })
    .await;
    // the permit is free again
    assert_eq!(h.thumb("photo.png", 128).await.status, 200);
}

#[cfg(unix)]
#[tokio::test]
async fn ffmpeg_does_not_inherit_the_servers_environment() {
    let tools = tempfile::tempdir().unwrap();
    let dump = tools.path().join("env");
    let script = fake_ffmpeg(tools.path(), &format!("env > {}\nexit 1", dump.display()));
    let h = harness_with(|c| c.ffmpeg_path = script).await;
    write(&h.scan.join("clip.mp4"), b"not really a video");
    assert_eq!(h.thumb("clip.mp4", 128).await.status, 204);
    // the Server has a PATH and a HOME (and, in a deployment, secrets); the
    // child has none of them (LD_LIBRARY_PATH is passed on, and a shell adds
    // a few of its own, like PWD)
    let seen = std::fs::read_to_string(&dump).unwrap();
    for name in ["PATH=", "HOME=", "LOCATE64_"] {
        assert!(!seen.lines().any(|l| l.starts_with(name)), "{seen}");
    }
}

#[tokio::test]
async fn a_filter_bomb_is_refused_and_does_not_hold_up_other_thumbnails() {
    let h = harness_with(|c| {
        c.thumbnail_concurrency = 1;
        c.thumbnail_timeout = Duration::from_secs(1);
    })
    .await;
    let started = std::time::Instant::now();
    assert_eq!(h.thumb("bomb.svg", 512).await.status, 204);
    assert_eq!(h.thumb("photo.png", 128).await.status, 200);
    assert!(started.elapsed() < Duration::from_secs(2));
    // remembered as a failure
    assert_eq!(h.thumb("bomb.svg", 512).await.status, 204);
}

#[tokio::test]
async fn a_video_over_the_source_limit_still_gets_a_thumbnail_but_an_image_does_not() {
    if !ffmpeg_present() {
        eprintln!("skipped: ffmpeg is not installed");
        return;
    }
    let h = harness_with(|c| {
        c.ffmpeg_path = "ffmpeg".into();
        c.thumbnail_max_source_bytes = 5_000;
    })
    .await;
    assert!(std::fs::metadata(h.scan.join("clip.mp4")).unwrap().len() > 5_000);
    assert_eq!(h.thumb("clip.mp4", 128).await.status, 200);
    assert!(std::fs::metadata(h.scan.join("photo.png")).unwrap().len() > 5_000);
    assert_eq!(h.thumb("photo.png", 128).await.status, 204);
}

#[test]
fn the_ffmpeg_path_has_a_default_a_variable_and_a_file_setting() {
    let none = |_: &str| None;
    assert_eq!(
        ServerOptions::resolve(None, &none)
            .unwrap()
            .content
            .ffmpeg_path,
        "ffmpeg"
    );
    let c = ServerOptions::resolve(Some("ffmpeg_path = \"/opt/ff\"\n"), &none)
        .unwrap()
        .content;
    assert_eq!(c.ffmpeg_path, "/opt/ff");
    let env = |k: &str| (k == "LOCATE64_FFMPEG_PATH").then(|| "/usr/local/bin/ff".to_string());
    let c = ServerOptions::resolve(Some("ffmpeg_path = \"/opt/ff\"\n"), &env)
        .unwrap()
        .content;
    assert_eq!(c.ffmpeg_path, "/usr/local/bin/ff");
}

/// A fake SVG renderer that hangs, recording its process id.
#[cfg(unix)]
fn hanging_renderer(dir: &Path) -> (String, PathBuf) {
    use std::os::unix::fs::PermissionsExt;
    let script = dir.join("render");
    let pid = dir.join("pid");
    std::fs::write(
        &script,
        format!("#!/bin/sh\necho $$ > {}\nexec sleep 60\n", pid.display()),
    )
    .unwrap();
    std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
    (script.display().to_string(), pid)
}

/// A renderer that burns CPU for ever: a batch file in `dir`.
#[cfg(windows)]
fn spinning_renderer(dir: &Path) -> String {
    let script = dir.join("render.bat");
    std::fs::write(&script, "@echo off\r\n:again\r\ngoto again\r\n").unwrap();
    script.display().to_string()
}

/// On Windows the renderer runs in a Job Object: a real one renders, and
/// one that never ends is stopped and yields no thumbnail, without holding
/// up the next request (the Job's own CPU and memory limits are tested where
/// the Job is made, in `subprocess`).
#[cfg(windows)]
#[tokio::test]
async fn on_windows_the_real_svg_renderer_works_in_its_job_and_a_spinning_one_is_stopped() {
    let tools = tempfile::tempdir().unwrap();
    let script = spinning_renderer(tools.path());
    let h = harness_with(|c| {
        c.svg_renderer_path = script;
        c.thumbnail_timeout = Duration::from_secs(1);
        c.thumbnail_concurrency = 1;
    })
    .await;
    let started = std::time::Instant::now();
    assert_eq!(h.thumb("logo.svg", 128).await.status, 204);
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(h.thumb("photo.png", 128).await.status, 200);
    let real = harness().await;
    assert_eq!(real.thumb("logo.svg", 128).await.status, 200);
}

#[cfg(unix)]
#[tokio::test]
async fn a_slow_svg_renderer_is_killed_at_the_timeout_reaped_and_frees_its_permit() {
    let tools = tempfile::tempdir().unwrap();
    let (script, pid_file) = hanging_renderer(tools.path());
    let h = harness_with(|c| {
        c.svg_renderer_path = script;
        c.thumbnail_timeout = Duration::from_secs(1);
        c.thumbnail_concurrency = 1;
    })
    .await;
    let started = std::time::Instant::now();
    assert_eq!(h.thumb("logo.svg", 128).await.status, 204);
    assert!(started.elapsed() < Duration::from_secs(10));
    let pid: u32 = std::fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    support::until(&format!("the renderer (pid {pid}) is gone"), || {
        std::future::ready(!Path::new(&format!("/proc/{pid}")).exists())
    })
    .await;
    assert_eq!(h.thumb("photo.png", 128).await.status, 200);
}

#[tokio::test]
async fn without_the_svg_renderer_an_svg_has_no_thumbnail_and_start_up_logs_it_once() {
    let (h, lines) = harness_logging(|c| c.svg_renderer_path = "/nonexistent/render".into()).await;
    for _ in 0..3 {
        assert_eq!(h.thumb("logo.svg", 128).await.status, 204);
    }
    let logged = lines
        .lock()
        .unwrap()
        .iter()
        .filter(|l| l.contains("SVG renderer"))
        .count();
    assert_eq!(logged, 1, "{:?}", lines.lock().unwrap());
    assert_eq!(h.thumb("photo.png", 128).await.status, 200);
}

#[test]
fn the_svg_renderer_path_has_a_default_a_variable_and_a_file_setting() {
    let none = |_: &str| None;
    assert_eq!(
        ServerOptions::resolve(None, &none)
            .unwrap()
            .content
            .svg_renderer_path,
        ""
    );
    let file = "svg_renderer_path = \"/opt/render\"\n";
    let c = ServerOptions::resolve(Some(file), &none).unwrap().content;
    assert_eq!(c.svg_renderer_path, "/opt/render");
    let env = |k: &str| (k == "LOCATE64_SVG_RENDERER_PATH").then(|| "/usr/bin/render".to_string());
    let c = ServerOptions::resolve(Some(file), &env).unwrap().content;
    assert_eq!(c.svg_renderer_path, "/usr/bin/render");
}

#[tokio::test]
async fn thumbnail_responses_carry_the_safety_headers() {
    let h = harness().await;
    for (token, path, size, status) in [
        (&h.reader, "/pub/photo.png", "128", 200),
        (&h.reader, "/pub/notes.txt", "128", 204),
        (&h.reader, "/pub/photo.png", "999", 400),
        (&h.meta, "/pub/photo.png", "128", 403),
        (&h.reader, "/pub/nope.png", "128", 404),
    ] {
        let mut url =
            url::Url::parse(&format!("{}/api/v1/databases/main/thumbnail", h.base)).unwrap();
        url.query_pairs_mut()
            .append_pair("path", path)
            .append_pair("size", size);
        let r = h.http.get(url).bearer_auth(token).send().await.unwrap();
        assert_eq!(r.status(), status, "{path} {size}");
        support::assert_safe_headers(&r, path);
    }
}

#[tokio::test]
async fn cache_hits_are_counted_and_only_generations_are_audited() {
    let (audit, sink) = support::audit_capture();
    let h = harness_full(|o| o.audit = Some(sink)).await;
    for _ in 0..3 {
        assert_eq!(h.thumb("photo.png", 128).await.status, 200);
    }
    let thumbnails: Vec<AuditRecord> = audit
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.action == "content.thumbnail")
        .cloned()
        .collect();
    assert_eq!(thumbnails.len(), 1, "one miss, two hits: {thumbnails:?}");
    let line: serde_json::Value = serde_json::from_str(&thumbnails[0].to_json_line()).unwrap();
    assert_eq!(line["actor"], "reader");
    assert_eq!(line["outcome"], "success");
    assert_eq!(line["target"], "/pub/photo.png");
    assert_eq!(line["detail"], "database=main");
    let admin = support::api_token_for(&h.http, &h.base, "admin", "pw", "t").await;
    let m: serde_json::Value = h
        .http
        .get(format!("{}/api/v1/admin/metrics", h.base))
        .bearer_auth(admin)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(m["thumbnail_cache"]["hits"], 2, "{m}");
}

#[tokio::test]
async fn a_miss_that_yields_no_thumbnail_is_audited_as_a_failure_and_a_refusal_too() {
    let (audit, sink) = support::audit_capture();
    let h = harness_full(|o| o.audit = Some(sink)).await;
    assert_eq!(h.thumb("broken.png", 128).await.status, 204);
    assert_eq!(
        h.get_as(&h.meta, "/pub/photo.png", Some("128"))
            .await
            .status,
        403
    );
    let records: Vec<AuditRecord> = audit
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.action == "content.thumbnail")
        .cloned()
        .collect();
    let outcomes: Vec<(String, &str)> = records
        .iter()
        .map(|r| (r.actor.clone(), r.outcome.as_str()))
        .collect();
    assert_eq!(
        outcomes,
        [("reader".into(), "failure"), ("meta".into(), "failure")]
    );
}

#[tokio::test]
async fn a_remembered_failure_is_counted_as_a_cache_hit_and_not_audited() {
    let (audit, sink) = support::audit_capture();
    let h = harness_full(|o| o.audit = Some(sink)).await;
    assert_eq!(h.thumb("broken.png", 128).await.status, 204);
    assert_eq!(h.thumb("broken.png", 128).await.status, 204);
    assert_eq!(h.thumb("broken.png", 128).await.status, 204);
    let generated = audit
        .lock()
        .unwrap()
        .iter()
        .filter(|r| r.action == "content.thumbnail")
        .count();
    assert_eq!(generated, 1);
    let admin = support::api_token_for(&h.http, &h.base, "admin", "pw", "t").await;
    let m: serde_json::Value = h
        .http
        .get(format!("{}/api/v1/admin/metrics", h.base))
        .bearer_auth(admin)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(m["thumbnail_cache"]["hits"], 2, "{m}");
}
