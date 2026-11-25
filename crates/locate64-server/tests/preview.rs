#![cfg(unix)]
//! Previews (`GET /api/v1/databases/{db}/preview`) over real HTTP: real
//! fixture files in a Root, seeded Users, an in-process Server.
#[path = "../../locate64-core/tests/common/mod.rs"]
#[allow(unexpected_cfgs)]
mod common;

mod support;

use locate64_server::AuditRecord;
use locate64_server::{
    ContentSettings, Effect, Permission, Seed, SeedDatabase, SeedRoot, SeedRule, SeedUser, Server,
    ServerOptions,
};
use serde_json::Value;
use std::path::Path;
use std::sync::{Arc, Mutex};

const LIMIT: usize = 100;
const ARCHIVE_LIMIT: usize = 3;

struct Harness {
    _server: locate64_server::RunningServer,
    _state: tempfile::TempDir,
    _fixtures: tempfile::TempDir,
    http: reqwest::Client,
    base: String,
    meta: String,
    reader: String,
    partial: String,
    audit: Arc<Mutex<Vec<AuditRecord>>>,
}

fn user(name: &str, rules: Vec<(Option<&str>, Effect, Permission)>) -> SeedUser {
    SeedUser {
        name: name.into(),
        password: Some(format!("{name}-pw")),
        disabled: None,
        rules: Some(
            rules
                .into_iter()
                .map(|(path, effect, permission)| SeedRule {
                    database: "main".into(),
                    path: path.map(str::to_string),
                    effect,
                    permission,
                })
                .collect(),
        ),
    }
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

fn utf16_with_bom(text: &str, big_endian: bool) -> Vec<u8> {
    let mut bytes = if big_endian {
        vec![0xFE, 0xFF]
    } else {
        vec![0xFF, 0xFE]
    };
    for unit in text.encode_utf16() {
        bytes.extend(if big_endian {
            unit.to_be_bytes()
        } else {
            unit.to_le_bytes()
        });
    }
    bytes
}

/// `names` ending in `/` are directories; file `n` holds `n.len()` bytes.
fn zip_of(names: &[&str], encrypted: bool) -> Vec<u8> {
    use std::io::Write;
    use zip::unstable::write::FileOptionsExt;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Stored)
        .last_modified_time(zip::DateTime::from_date_and_time(2023, 11, 14, 22, 13, 20).unwrap());
    for name in names {
        if name.ends_with('/') {
            w.add_directory(*name, opts).unwrap();
        } else if encrypted {
            w.start_file(*name, opts.with_deprecated_encryption(b"pw").unwrap())
                .unwrap();
            w.write_all(name.as_bytes()).unwrap();
        } else {
            w.start_file(*name, opts).unwrap();
            w.write_all(name.as_bytes()).unwrap();
        }
    }
    w.finish().unwrap().into_inner()
}

fn tar_gz_of(names: &[&str]) -> Vec<u8> {
    let mut b = tar::Builder::new(flate2::write::GzEncoder::new(
        Vec::new(),
        flate2::Compression::fast(),
    ));
    for name in names {
        let mut h = tar::Header::new_gnu();
        h.set_mtime(1_700_000_000);
        if name.ends_with('/') {
            h.set_entry_type(tar::EntryType::Directory);
            h.set_size(0);
            b.append_data(&mut h, name, std::io::empty()).unwrap();
        } else {
            h.set_size(name.len() as u64);
            b.append_data(&mut h, name, name.as_bytes()).unwrap();
        }
    }
    b.into_inner().unwrap().finish().unwrap()
}

fn sevenz_of(names: &[&str]) -> Vec<u8> {
    use sevenz_rust2::{ArchiveEntry, ArchiveWriter};
    let mut w = ArchiveWriter::new(std::io::Cursor::new(Vec::new())).unwrap();
    for name in names {
        if name.ends_with('/') {
            w.push_archive_entry::<&[u8]>(ArchiveEntry::new_directory(name), None)
                .unwrap();
        } else {
            w.push_archive_entry(ArchiveEntry::new_file(name), Some(name.as_bytes()))
                .unwrap();
        }
    }
    w.finish().unwrap().into_inner()
}

async fn harness() -> Harness {
    use common::{dir, file, link};
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let scan = fixtures.path().join("scan-root");
    write(&scan.join("utf8.txt"), "héllo wörld\n".as_bytes());
    write(
        &scan.join("utf16.txt"),
        &utf16_with_bom("añb€ utf16", false),
    );
    write(
        &scan.join("utf16be.txt"),
        &utf16_with_bom("añb€ utf16", true),
    );
    write(&scan.join("latin1.txt"), b"caf\xe9 au lait");
    write(
        &scan.join("binary.dat"),
        b"\x00\x01\x02\x03 not text \xff\xfe",
    );
    write(&scan.join("long.txt"), "0123456789".repeat(20).as_bytes());
    write(&scan.join("exact.txt"), "x".repeat(LIMIT).as_bytes());
    write(&scan.join("pic.png"), b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR");
    write(&scan.join("renamed.dat"), b"\xff\xd8\xff\xe0JFIF");
    write(&scan.join("doc.pdf"), b"%PDF-1.7\n");
    write(&scan.join("song.mp3"), b"ID3\x03\0\0\0\0\0\0");
    write(&scan.join("clip.mp4"), b"\0\0\0\x18ftypmp42\0\0\0\0");
    write(&scan.join("page.html"), b"<b>hi</b>");
    let archives = [
        ("small.zip", zip_of(&["a.txt", "dir/"], false)),
        ("big.zip", zip_of(&["1", "2", "3", "4", "5"], false)),
        ("secret.zip", zip_of(&["a.txt"], true)),
        ("small.tar.gz", tar_gz_of(&["a.txt", "dir/"])),
        ("small.7z", sevenz_of(&["a.txt", "dir/"])),
        ("broken.zip", b"PK\x03\x04 this is not a zip".to_vec()),
        ("notes.rar", b"Rar!\x1a\x07\0 old format".to_vec()),
    ];
    for (name, bytes) in &archives {
        write(&scan.join(name), bytes);
    }
    write(&scan.join("folder/a.txt"), b"aaaaaaaaaa");
    write(&scan.join("folder/sub/b.txt"), b"b");
    write(&scan.join("folder/secret/s.txt"), b"s");
    std::os::unix::fs::symlink(scan.join("utf8.txt"), scan.join("link")).unwrap();

    let tree = vec![
        dir("/pub", 1),
        file("/pub/utf8.txt", 14, 1),
        file("/pub/utf16.txt", 22, 1),
        file("/pub/utf16be.txt", 22, 1),
        file("/pub/latin1.txt", 12, 1),
        file("/pub/binary.dat", 15, 1),
        file("/pub/long.txt", 200, 1),
        file("/pub/exact.txt", LIMIT as u64, 1),
        file("/pub/pic.png", 16, 1),
        file("/pub/renamed.dat", 8, 1),
        file("/pub/doc.pdf", 9, 1),
        file("/pub/song.mp3", 10, 1),
        file("/pub/clip.mp4", 16, 1),
        file("/pub/page.html", 9, 1),
        file("/pub/small.zip", 1, 1),
        file("/pub/big.zip", 1, 1),
        file("/pub/secret.zip", 1, 1),
        file("/pub/small.tar.gz", 1, 1),
        file("/pub/small.7z", 1, 1),
        file("/pub/broken.zip", 1, 1),
        file("/pub/notes.rar", 1, 1),
        file("/pub/gone.txt", 3, 1),
        link("/pub/link", 1),
        dir("/pub/folder", 1),
        file("/pub/folder/a.txt", 10, 1),
        dir("/pub/folder/sub", 1),
        file("/pub/folder/sub/b.txt", 20, 1),
        dir("/pub/folder/secret", 1),
        file("/pub/folder/secret/s.txt", 40, 1),
    ];
    let index = fixtures.path().join("main.l64");
    std::fs::write(&index, common::bytes_of(tree, None)).unwrap();
    let seed = Seed {
        admin_password: Some("pw".into()),
        databases: vec![SeedDatabase {
            name: "main".into(),
            index_source: Some(index),
            roots: vec![SeedRoot {
                scan_path: scan,
                published_path: "/pub".into(),
                exclude: vec![],
            }],
            ..SeedDatabase::default()
        }],
        users: vec![
            user("meta", vec![(None, Effect::Allow, Permission::Metadata)]),
            user("reader", vec![(None, Effect::Allow, Permission::Content)]),
            user(
                "partial",
                vec![
                    (Some("/pub"), Effect::Allow, Permission::Content),
                    (
                        Some("/pub/folder/secret"),
                        Effect::Deny,
                        Permission::Content,
                    ),
                ],
            ),
        ],
    };
    let mut options = ServerOptions::new(state.path().to_path_buf(), seed);
    options.content = ContentSettings {
        text_preview_bytes: LIMIT,
        archive_listing_entries: ARCHIVE_LIMIT,
        ..ContentSettings::default()
    };
    let (audit, sink) = support::audit_capture();
    options.audit = Some(sink);
    let server = Server::start(options).await.unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}", server.addr());
    let meta = support::api_token_for(&http, &base, "meta", "meta-pw", "t").await;
    let reader = support::api_token_for(&http, &base, "reader", "reader-pw", "t").await;
    let partial = support::api_token_for(&http, &base, "partial", "partial-pw", "t").await;
    Harness {
        _server: server,
        _state: state,
        _fixtures: fixtures,
        http,
        base,
        meta,
        reader,
        partial,
        audit,
    }
}

impl Harness {
    fn previews(&self) -> Vec<AuditRecord> {
        let all = self.audit.lock().unwrap();
        all.iter()
            .filter(|r| r.action == "content.preview")
            .cloned()
            .collect()
    }

    async fn preview_as(&self, token: &str, path: &str) -> (u16, Value) {
        let mut url =
            url::Url::parse(&format!("{}/api/v1/databases/main/preview", self.base)).unwrap();
        url.query_pairs_mut().append_pair("path", path);
        let r = self.http.get(url).bearer_auth(token).send().await.unwrap();
        (r.status().as_u16(), r.json().await.unwrap())
    }

    async fn preview(&self, path: &str) -> Value {
        let (status, body) = self.preview_as(&self.reader, path).await;
        assert_eq!(status, 200, "{path}: {body}");
        body
    }
}

#[tokio::test]
async fn text_files_decode_as_utf8_utf16_with_a_bom_and_latin_1() {
    let h = harness().await;
    for (path, text, encoding) in [
        ("/pub/utf8.txt", "héllo wörld\n", "utf-8"),
        ("/pub/utf16.txt", "añb€ utf16", "utf-16le"),
        ("/pub/utf16be.txt", "añb€ utf16", "utf-16be"),
        ("/pub/latin1.txt", "café au lait", "latin-1"),
    ] {
        let p = h.preview(path).await;
        assert_eq!(p["kind"], "text", "{path}");
        assert_eq!(p["text"], text, "{path}");
        assert_eq!(p["encoding"], encoding, "{path}");
        assert_eq!(p["truncated"], false, "{path}");
    }
}

#[tokio::test]
async fn a_binary_file_has_no_preview_and_says_binary() {
    let h = harness().await;
    let p = h.preview("/pub/binary.dat").await;
    assert_eq!(p["kind"], "none");
    assert_eq!(p["reason"], "binary");
}

#[tokio::test]
async fn text_is_cut_at_the_configured_limit_and_flagged() {
    let h = harness().await;
    let p = h.preview("/pub/long.txt").await;
    assert_eq!(p["kind"], "text");
    assert_eq!(p["text"].as_str().unwrap().len(), LIMIT);
    assert_eq!(p["truncated"], true);
    // exactly the limit is not truncated
    let p = h.preview("/pub/exact.txt").await;
    assert_eq!(p["text"].as_str().unwrap().len(), LIMIT);
    assert_eq!(p["truncated"], false);
}

#[tokio::test]
async fn images_pdfs_and_media_point_at_the_content_url() {
    let h = harness().await;
    for (path, kind) in [
        ("/pub/pic.png", "image"),
        ("/pub/renamed.dat", "image"),
        ("/pub/doc.pdf", "pdf"),
        ("/pub/song.mp3", "audio"),
        ("/pub/clip.mp4", "video"),
    ] {
        let p = h.preview(path).await;
        assert_eq!(p["kind"], kind, "{path}");
        let url = p["content_url"].as_str().unwrap();
        // the URL works as given, with the same credentials
        let r = h
            .http
            .get(format!("{}{url}", h.base))
            .bearer_auth(&h.reader)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200, "{path}: {url}");
        assert_eq!(
            r.bytes().await.unwrap().len(),
            std::fs::metadata(
                h._fixtures
                    .path()
                    .join("scan-root")
                    .join(path.trim_start_matches("/pub/"))
            )
            .unwrap()
            .len() as usize
        );
    }
}

#[tokio::test]
async fn a_folder_shows_its_entry_count_and_folder_size_from_the_callers_view() {
    let h = harness().await;
    // a.txt, sub, sub/b.txt, secret, secret/s.txt
    let p = h.preview("/pub/folder").await;
    assert_eq!(p["kind"], "folder");
    assert_eq!(p["entry_count"], 5);
    assert_eq!(p["folder_size"], 70);
    // `secret` is hidden from this User, so it is not counted
    let (status, p) = h.preview_as(&h.partial, "/pub/folder").await;
    assert_eq!(status, 200);
    assert_eq!(
        (p["entry_count"].as_u64(), p["folder_size"].as_u64()),
        (Some(3), Some(30))
    );
}

#[tokio::test]
async fn a_symlink_has_no_preview() {
    let h = harness().await;
    let p = h.preview("/pub/link").await;
    assert_eq!(p["kind"], "none");
    assert_eq!(p["reason"], "symlink");
}

#[tokio::test]
async fn a_file_deleted_since_the_update_is_no_longer_there() {
    let h = harness().await;
    let (status, body) = h.preview_as(&h.reader, "/pub/gone.txt").await;
    assert_eq!((status, body["code"].as_str()), (404, Some("file_missing")));
}

#[tokio::test]
async fn without_the_content_permission_the_preview_is_forbidden() {
    let h = harness().await;
    for path in ["/pub/utf8.txt", "/pub/folder"] {
        let (status, body) = h.preview_as(&h.meta, path).await;
        assert_eq!(
            (status, body["code"].as_str()),
            (403, Some("no_content_permission")),
            "{path}"
        );
    }
    // hidden entries, unknown paths and traversal are plain 404s
    for path in [
        "/pub/folder/secret/s.txt",
        "/pub/nope",
        "/pub/../etc/passwd",
        "relative",
    ] {
        let (status, _) = h.preview_as(&h.partial, path).await;
        assert_eq!(status, 404, "{path}");
    }
    let r = h
        .http
        .get(format!(
            "{}/api/v1/databases/main/preview?path=/pub/utf8.txt",
            h.base
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn html_is_previewed_as_text_never_rendered() {
    let h = harness().await;
    let p = h.preview("/pub/page.html").await;
    assert_eq!(
        (p["kind"].as_str(), p["text"].as_str()),
        (Some("text"), Some("<b>hi</b>"))
    );
}

#[tokio::test]
async fn no_response_mentions_a_scan_path() {
    let h = harness().await;
    for path in [
        "/pub/utf8.txt",
        "/pub/pic.png",
        "/pub/folder",
        "/pub/gone.txt",
        "/pub/binary.dat",
    ] {
        let (_, body) = h.preview_as(&h.reader, path).await;
        assert!(!body.to_string().contains("scan-root"), "{path}: {body}");
    }
}

#[test]
fn the_text_preview_limit_has_a_setting_and_a_variable_and_a_ceiling() {
    let none = |_: &str| None;
    let o = ServerOptions::resolve(None, &none).unwrap();
    assert_eq!(o.content.text_preview_bytes, 64 * 1024);
    let o = ServerOptions::resolve(Some("text_preview_bytes = 4096\n"), &none).unwrap();
    assert_eq!(o.content.text_preview_bytes, 4096);
    let env = |k: &str| (k == "LOCATE64_TEXT_PREVIEW_BYTES").then(|| "2048".to_string());
    let o = ServerOptions::resolve(Some("text_preview_bytes = 4096\n"), &env).unwrap();
    assert_eq!(o.content.text_preview_bytes, 2048);
    for bad in ["0", "16777217", "lots"] {
        let env = |k: &str| (k == "LOCATE64_TEXT_PREVIEW_BYTES").then(|| bad.to_string());
        assert!(ServerOptions::resolve(None, &env).is_err(), "{bad}");
    }
    let o = ServerOptions::resolve(Some("text_preview_bytes = 16777216\n"), &none).unwrap();
    assert_eq!(o.content.text_preview_bytes, 16 * 1024 * 1024);
    assert!(ServerOptions::resolve(Some("text_preview_bytes = 0\n"), &none).is_err());
}

#[test]
fn the_archive_listing_limit_has_a_setting_and_a_variable_and_a_ceiling() {
    let none = |_: &str| None;
    let o = ServerOptions::resolve(None, &none).unwrap();
    assert_eq!(o.content.archive_listing_entries, 1000);
    let o = ServerOptions::resolve(Some("archive_listing_entries = 50\n"), &none).unwrap();
    assert_eq!(o.content.archive_listing_entries, 50);
    let env = |k: &str| (k == "LOCATE64_ARCHIVE_LISTING_ENTRIES").then(|| "20".to_string());
    let o = ServerOptions::resolve(Some("archive_listing_entries = 50\n"), &env).unwrap();
    assert_eq!(o.content.archive_listing_entries, 20);
    for bad in ["0", "100001", "many"] {
        let env = |k: &str| (k == "LOCATE64_ARCHIVE_LISTING_ENTRIES").then(|| bad.to_string());
        assert!(ServerOptions::resolve(None, &env).is_err(), "{bad}");
    }
    let o = ServerOptions::resolve(Some("archive_listing_entries = 100000\n"), &none).unwrap();
    assert_eq!(o.content.archive_listing_entries, 100_000);
    assert!(ServerOptions::resolve(Some("archive_listing_entries = 100001\n"), &none).is_err());
}

#[tokio::test]
async fn zip_tar_gz_and_7z_archives_show_their_listing() {
    let h = harness().await;
    for path in ["/pub/small.zip", "/pub/small.tar.gz", "/pub/small.7z"] {
        let p = h.preview(path).await;
        assert_eq!(p["kind"], "archive", "{path}: {p}");
        let entries = p["entries"].as_array().unwrap();
        let names: Vec<_> = entries
            .iter()
            .map(|e| e["name"].as_str().unwrap().trim_end_matches('/'))
            .collect();
        assert_eq!(names, ["a.txt", "dir"], "{path}");
        assert_eq!(entries[0]["size"], 5, "{path}");
        assert_eq!(entries[0]["is_dir"], false, "{path}");
        assert_eq!(entries[1]["is_dir"], true, "{path}");
        assert_eq!(p["truncated"], false, "{path}");
        assert_eq!(p["remaining"], 0, "{path}");
    }
    let p = h.preview("/pub/small.zip").await;
    assert_eq!(p["entries"][0]["mtime"], 1_700_000_000);
}

#[tokio::test]
async fn a_long_listing_is_cut_at_the_configured_limit_with_the_rest_counted() {
    let h = harness().await;
    let p = h.preview("/pub/big.zip").await;
    assert_eq!(p["kind"], "archive");
    assert_eq!(p["entries"].as_array().unwrap().len(), ARCHIVE_LIMIT);
    assert_eq!(p["truncated"], true);
    assert_eq!(p["remaining"], 2);
    assert_eq!(p["remaining_exact"], true);
}

#[tokio::test]
async fn encrypted_corrupt_and_unsupported_archives_say_why_there_is_no_listing() {
    let h = harness().await;
    for (path, reason) in [
        ("/pub/secret.zip", "archive_encrypted"),
        ("/pub/broken.zip", "archive_corrupt"),
        ("/pub/notes.rar", "archive_unsupported"),
    ] {
        let p = h.preview(path).await;
        assert_eq!(p["kind"], "none", "{path}: {p}");
        assert_eq!(p["reason"], reason, "{path}");
    }
}

#[tokio::test]
async fn every_preview_response_carries_the_safety_headers() {
    let h = harness().await;
    for (token, path, status) in [
        (&h.reader, "/pub/utf8.txt", 200),
        (&h.meta, "/pub/utf8.txt", 403),
        (&h.reader, "/pub/nope", 404),
        (&h.reader, "", 404),
    ] {
        let mut url =
            url::Url::parse(&format!("{}/api/v1/databases/main/preview", h.base)).unwrap();
        url.query_pairs_mut().append_pair("path", path);
        let r = h.http.get(url).bearer_auth(token).send().await.unwrap();
        assert_eq!(r.status(), status, "{path}");
        support::assert_safe_headers(&r, path);
    }
}

#[tokio::test]
async fn previews_are_audited_with_user_database_path_and_kind() {
    let h = harness().await;
    h.preview("/pub/utf8.txt").await;
    let previews = h.previews();
    assert_eq!(previews.len(), 1, "{previews:?}");
    let line: Value = serde_json::from_str(&previews[0].to_json_line()).unwrap();
    assert_eq!(line["actor"], "reader");
    assert_eq!(line["target"], "/pub/utf8.txt");
    assert_eq!(line["outcome"], "success");
    assert_eq!(line["detail"], "database=main");
    // not a visible Entry: nothing to audit
    h.preview_as(&h.reader, "/pub/nope").await;
    assert_eq!(h.previews().len(), 1);
}

#[tokio::test]
async fn a_preview_refused_for_lack_of_permission_is_a_failure_audited_once_a_minute() {
    let h = harness().await;
    for _ in 0..3 {
        let (status, _) = h.preview_as(&h.meta, "/pub/utf8.txt").await;
        assert_eq!(status, 403);
    }
    let previews = h.previews();
    assert_eq!(previews.len(), 1, "{previews:?}");
    let line: Value = serde_json::from_str(&previews[0].to_json_line()).unwrap();
    assert_eq!(
        (line["actor"].as_str(), line["outcome"].as_str()),
        (Some("meta"), Some("failure"))
    );
}
