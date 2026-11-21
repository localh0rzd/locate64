#![cfg(unix)]
//! Thumbnails (`GET /api/v1/databases/{db}/thumbnail`) over real HTTP: image
//! fixtures built here, seeded Users, an in-process Server with an injected
//! clock for the negative-cache TTL.
#[path = "../../locate64-core/tests/common/mod.rs"]
#[allow(unexpected_cfgs)]
mod common;

mod support;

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

const FILES: [&str; 9] = [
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
            }],
            ..SeedDatabase::default()
        }],
        users: vec![
            user("meta", Permission::Metadata),
            user("reader", Permission::Content),
        ],
    };
    let mut options = ServerOptions::new(state.path().to_path_buf(), seed);
    options.content = ContentSettings {
        thumbnail_max_source_bytes: SOURCE_LIMIT,
        thumbnail_negative_ttl: Duration::from_secs(TTL),
        ..ContentSettings::default()
    };
    configure(&mut options.content);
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
