//! Raw content (`GET /api/v1/databases/{db}/content`) over real HTTP: real
//! fixture files in a Root, seeded Users, an in-process Server.
use crate::common;

use crate::support;

use locate64_server::AuditRecord;
use locate64_server::{
    Effect, Permission, Seed, SeedDatabase, SeedRoot, SeedRule, SeedUser, Server, ServerOptions,
};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const BIG_LEN: usize = 1000;

struct Harness {
    _server: locate64_server::RunningServer,
    _state: tempfile::TempDir,
    _fixtures: tempfile::TempDir,
    /// The Root's Scan path; Published as `/pub`.
    scan: PathBuf,
    http: reqwest::Client,
    base: String,
    admin: String,
    meta: String,
    meta2: String,
    reader: String,
    partial: String,
    audit: Arc<Mutex<Vec<AuditRecord>>>,
    /// Whether the fixture could create file and folder symlinks (always on
    /// Unix; on Windows only with Developer Mode or as an administrator).
    symlinks: bool,
}

fn big() -> Vec<u8> {
    (0..BIG_LEN).map(|i| (i % 251) as u8).collect()
}

fn user(name: &str, rules: Vec<(Option<&str>, Effect, Permission)>) -> SeedUser {
    SeedUser {
        name: name.into(),
        // tokens come from `support::api_tokens_without_sign_in`
        password: None,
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

/// The tree indexed for Database `main`. On disk, `new.txt` and `excluded.txt`
/// exist but are not indexed; `gone.txt` is indexed but missing; `escape.txt`
/// and `linkdir` are symlinks leading out of the Root.
fn tree() -> Vec<locate64_core::Entry> {
    use common::{dir, file, link};
    vec![
        dir("/pub", 1),
        file("/pub/hello.txt", 11, 1_700_000_000),
        file("/pub/big.bin", BIG_LEN as u64, 1_700_000_000),
        dir("/pub/folder", 1),
        link("/pub/link", 1),
        file("/pub/escape.txt", 6, 1),
        file("/pub/gone.txt", 3, 1),
        file("/pub/ünï cödé.txt", 2, 1_700_000_000),
        file("/pub/page.html", 12, 1_700_000_000),
        file("/pub/drawing.svg", 73, 1_700_000_000),
        dir("/pub/linkdir", 1),
        file("/pub/linkdir/inner.txt", 5, 1),
        dir("/pub/secret", 1),
        file("/pub/secret/s.txt", 6, 1),
        // nested Roots: the Root at /pub holds deep/x.key and indexes it
        dir("/pub/deep", 1),
        file("/pub/deep/x.key", 7, 1),
        file("/pub/deep/only.txt", 4, 1),
        file("/pub/deep/stale.key", 5, 1),
        file("/pub/deep/\u{e9}.kx", 5, 1),
        // on disk the name is NFD (or one of several non-NFC spellings)
        file("/pub/café.txt", 3, 1),
        file("/pub/\u{1ec7}.txt", 3, 1),
        file("/pub/fifo", 0, 1),
        // Windows fixtures: a junction and a folder symlink indexed as if
        // they were a file or a folder with a file in it, an alternate data
        // stream, and a name that only differs in case from an exclusion
        file("/pub/junction-as-file", 1, 1),
        dir("/pub/symdir", 1),
        file("/pub/symdir/inner.txt", 5, 1),
        dir("/pub/junction", 1),
        file("/pub/junction/inner.txt", 5, 1),
        file("/pub/hello.txt:stream", 6, 1),
        file("/pub/deep/UPPER.KEY", 5, 1),
        // indexed names that only the Windows path check refuses before the
        // lookup: a backslash, and a drive letter
        file("/pub/back\\slash.txt", 1, 1),
        dir("/C:foo", 1),
        file("/C:foo/x", 1, 1),
    ]
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

/// Creates the fixture's links and the FIFO. On Unix all of them are
/// symlinks; on Windows `linkdir` and the junctions are junctions (which
/// need no privilege) and the rest are symlinks, created only when the
/// account may. Returns whether the symlinks were made.
#[cfg(unix)]
fn make_links(scan: &Path, outside: &Path) -> bool {
    let fifo = std::ffi::CString::new(scan.join("fifo").to_str().unwrap()).unwrap();
    assert_eq!(unsafe { libc::mkfifo(fifo.as_ptr(), 0o644) }, 0);
    std::os::unix::fs::symlink(scan.join("hello.txt"), scan.join("link")).unwrap();
    std::os::unix::fs::symlink(outside.join("passwd"), scan.join("escape.txt")).unwrap();
    std::os::unix::fs::symlink(outside, scan.join("linkdir")).unwrap();
    true
}

#[cfg(windows)]
fn make_links(scan: &Path, outside: &Path) -> bool {
    junction(&scan.join("linkdir"), outside);
    junction(&scan.join("junction-as-file"), outside);
    junction(&scan.join("junction"), outside);
    let made = std::os::windows::fs::symlink_file(scan.join("hello.txt"), scan.join("link"))
        .and_then(|()| {
            std::os::windows::fs::symlink_file(outside.join("passwd"), scan.join("escape.txt"))
        })
        .and_then(|()| std::os::windows::fs::symlink_dir(outside, scan.join("symdir")));
    match made {
        Ok(()) => true,
        Err(e) => {
            // a CI job must not pass by skipping what it exists to check
            assert!(
                std::env::var_os("CI").is_none(),
                "symlinks must be creatable on CI: {e}"
            );
            eprintln!("skipping the symlink cases: cannot create symlinks here ({e})");
            false
        }
    }
}

/// A junction at `link` to the folder `target`: needs no privilege.
#[cfg(windows)]
fn junction(link: &Path, target: &Path) {
    let out = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(link)
        .arg(target)
        .output()
        .unwrap();
    assert!(out.status.success(), "mklink /J: {out:?}");
}

async fn harness() -> Harness {
    harness_at("").await
}

/// A Server serving under `base_path`.
async fn harness_at(base_path: &str) -> Harness {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let scan = fixtures.path().join("scan-root");
    let outside = fixtures.path().join("outside");
    write(&scan.join("hello.txt"), b"hello world");
    write(&scan.join("big.bin"), &big());
    std::fs::create_dir_all(scan.join("folder")).unwrap();
    write(&scan.join("ünï cödé.txt"), b"ok");
    write(&scan.join("page.html"), b"<b>hi</b>\n\n\n");
    write(
        &scan.join("drawing.svg"),
        b"<svg xmlns=\"http://www.w3.org/2000/svg\"><script>alert(1)</script></svg>",
    );
    write(&scan.join("new.txt"), b"new");
    write(&scan.join("excluded.txt"), b"excl");
    write(&scan.join("secret/s.txt"), b"secret");
    write(&outside.join("passwd"), b"root:x");
    write(&outside.join("inner.txt"), b"inner");
    write(&scan.join("deep/x.key"), b"shallow");
    let deep = fixtures.path().join("scan-deep");
    write(&deep.join("x.key"), b"deeper");
    write(&deep.join("only.txt"), b"only");
    write(&deep.join("stale.key"), b"stale");
    write(&deep.join("e\u{301}.kx"), b"nfd-excluded");
    write(&scan.join("cafe\u{301}.txt"), b"nfd");
    write(&scan.join("e\u{323}\u{302}.txt"), b"one");
    write(&scan.join("\u{ea}\u{323}.txt"), b"two");
    write(&scan.join("hello.txt:stream"), b"hidden");
    write(&deep.join("UPPER.KEY"), b"upper");
    let symlinks = make_links(&scan, &outside);

    let index = fixtures.path().join("main.l64");
    std::fs::write(&index, common::bytes_of(tree(), None)).unwrap();
    // the order must match the tokens destructured below
    let users = [
        user("meta", vec![(None, Effect::Allow, Permission::Metadata)]),
        user("meta2", vec![(None, Effect::Allow, Permission::Metadata)]),
        user("reader", vec![(None, Effect::Allow, Permission::Content)]),
        user(
            "partial",
            vec![
                (Some("/pub"), Effect::Allow, Permission::Content),
                (Some("/pub/secret"), Effect::Deny, Permission::Content),
            ],
        ),
    ];
    let seed = Seed {
        databases: vec![SeedDatabase {
            name: "main".into(),
            index_source: Some(index),
            roots: vec![
                SeedRoot {
                    scan_path: scan.clone(),
                    published_path: "/pub".into(),
                    exclude: vec![],
                    global_exclude: true,
                },
                SeedRoot {
                    scan_path: deep,
                    published_path: "/pub/deep".into(),
                    exclude: vec!["*.key".into(), "e\u{301}.kx".into()],
                    global_exclude: true,
                },
            ],
            ..SeedDatabase::default()
        }],
        users: users.to_vec(),
        ..Seed::default()
    };
    let (audit, sink) = support::audit_capture();
    let mut options = ServerOptions::new(state.path().to_path_buf(), seed);
    options.audit = Some(sink);
    options.base_path = locate64_server::BasePath::parse(base_path).unwrap();
    let server = Server::start(options).await.unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://{}{base_path}", server.addr());
    let support::ApiTokens {
        admin,
        users: [meta, meta2, reader, partial],
    } = support::api_tokens_without_sign_in(state.path(), &users);
    Harness {
        _server: server,
        _state: state,
        _fixtures: fixtures,
        scan,
        symlinks,
        http,
        base,
        admin,
        meta,
        meta2,
        reader,
        partial,
        audit,
    }
}

impl Harness {
    fn records(&self, action: &str) -> Vec<AuditRecord> {
        let all = self.audit.lock().unwrap();
        all.iter().filter(|r| r.action == action).cloned().collect()
    }

    async fn get(
        &self,
        token: &str,
        query: &[(&str, &str)],
        headers: &[(&str, &str)],
    ) -> reqwest::Response {
        let mut r = self
            .http
            .get(content_url(&self.base, "main", query))
            .bearer_auth(token);
        for (k, v) in headers {
            r = r.header(*k, *v);
        }
        r.send().await.unwrap()
    }

    async fn fetch(&self, path: &str) -> reqwest::Response {
        self.get(&self.admin, &[("path", path)], &[]).await
    }
}

/// The content URL with `query` percent-encoded.
fn content_url(base: &str, database: &str, query: &[(&str, &str)]) -> String {
    let mut url = url::Url::parse(&format!("{base}/api/v1/databases/{database}/content")).unwrap();
    url.query_pairs_mut().extend_pairs(query);
    url.to_string()
}

async fn code_of(r: reqwest::Response) -> (u16, String) {
    let status = r.status().as_u16();
    let v: Value = r.json().await.unwrap();
    (status, v["code"].as_str().unwrap_or_default().to_string())
}

#[tokio::test]
async fn a_content_user_gets_the_full_body_with_validators_and_safety_headers() {
    let h = harness().await;
    let r = h.get(&h.reader, &[("path", "/pub/hello.txt")], &[]).await;
    assert_eq!(r.status(), 200);
    let headers = r.headers().clone();
    assert_eq!(headers["content-length"], "11");
    assert_eq!(headers["accept-ranges"], "bytes");
    assert_eq!(headers["x-content-type-options"], "nosniff");
    assert_eq!(
        headers["content-security-policy"],
        "sandbox; default-src 'none'"
    );
    assert!(headers["etag"].to_str().unwrap().starts_with('"'));
    // 1_700_000_000 is Tue, 14 Nov 2023 22:13:20 GMT, the file's mtime in the Index
    assert!(headers.contains_key("last-modified"));
    assert_eq!(r.text().await.unwrap(), "hello world");
}

#[tokio::test]
async fn without_credentials_the_endpoint_answers_401() {
    let h = harness().await;
    let r = h
        .http
        .get(content_url(&h.base, "main", &[("path", "/pub/hello.txt")]))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 401);
}

#[tokio::test]
async fn a_metadata_only_user_gets_403_on_a_visible_entry() {
    let h = harness().await;
    let r = h.get(&h.meta, &[("path", "/pub/hello.txt")], &[]).await;
    assert_eq!(code_of(r).await, (403, "no_content_permission".into()));
}

#[tokio::test]
async fn paths_that_are_not_visible_entries_of_the_current_index_get_404() {
    let h = harness().await;
    // hidden from this User by a deny rule
    let r = h
        .get(&h.partial, &[("path", "/pub/secret/s.txt")], &[])
        .await;
    assert_eq!(r.status(), 404);
    // on disk but excluded, outside every Root, or created after the Update
    for path in [
        "/pub/excluded.txt",
        "/pub/new.txt",
        "/outside/passwd",
        "/etc/passwd",
        "/unknown/database/path",
    ] {
        assert_eq!(h.fetch(path).await.status(), 404, "{path}");
    }
    // traversal and separators, however they are spelled
    for path in [
        "/pub/../pub/hello.txt",
        "/pub/folder/../hello.txt",
        "/pub/../../etc/passwd",
        "/pub/./hello.txt",
        "/pub//hello.txt",
        "pub/hello.txt",
        "/pub/hello.txt/",
        "/pub/hello.txt\0",
        "/pub\\hello.txt",
        "",
    ] {
        assert_eq!(h.fetch(path).await.status(), 404, "{path:?}");
    }
    // the same, percent-encoded by hand on the wire
    for raw in [
        "path=%2Fpub%2F..%2Fpub%2Fhello.txt",
        "path=%2Fpub%2F%2E%2E%2Fpub%2Fhello.txt",
        "path=%2Fpub%2F%252E%252E%2Fhello.txt",
        "path=%2Fpub%2Fhello.txt%00",
    ] {
        let r = h
            .http
            .get(format!("{}/api/v1/databases/main/content?{raw}", h.base))
            .bearer_auth(&h.admin)
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404, "{raw}");
    }
    // a missing `path`, or an unknown or hidden Database
    let r = h.get(&h.admin, &[], &[]).await;
    assert_eq!(r.status(), 400);
    let r = h
        .http
        .get(content_url(&h.base, "nope", &[("path", "/pub/hello.txt")]))
        .bearer_auth(&h.admin)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
}

#[tokio::test]
async fn symlink_entries_yield_no_content_and_escaping_symlinks_are_never_followed() {
    let h = harness().await;
    // indexed beneath a directory that is on disk a link out of the Root
    // (a symlink on Unix, a junction on Windows)
    assert_eq!(h.fetch("/pub/linkdir/inner.txt").await.status(), 404);
    if !h.symlinks {
        return;
    }
    // a symlink Entry: typed error, nothing served
    assert_eq!(
        code_of(h.fetch("/pub/link").await).await,
        (409, "not_downloadable".into())
    );
    // indexed as a file, but on disk a symlink out of the Root
    assert_eq!(h.fetch("/pub/escape.txt").await.status(), 404);
}

/// A junction or a folder symlink on the way to the file, or as the file
/// itself, is never followed: 404, and nothing outside the Root is read.
#[cfg(windows)]
#[tokio::test]
async fn windows_junctions_and_folder_symlinks_are_never_followed() {
    let h = harness().await;
    // `junction-as-file` is indexed as a file but is a junction on disk: it
    // is opened as itself, and refused as a link (or, at the latest, as a
    // folder)
    for path in ["/pub/junction/inner.txt", "/pub/junction-as-file"] {
        let r = h.fetch(path).await;
        assert_eq!(r.status(), 404, "{path}");
        let body = r.text().await.unwrap();
        // refused by the open (not merely missing), nothing of the target read
        assert!(body.contains("\"not_found\""), "{path}: {body}");
        assert!(!body.contains("inner"), "{path}: {body}");
    }
    if h.symlinks {
        let r = h.fetch("/pub/symdir/inner.txt").await;
        assert_eq!(r.status(), 404);
        assert!(r.text().await.unwrap().contains("\"not_found\""));
    }
}

#[cfg(windows)]
#[tokio::test]
async fn windows_alternate_data_streams_get_404() {
    let h = harness().await;
    let r = h.fetch("/pub/hello.txt:stream").await;
    assert_eq!(r.status(), 404);
    let (status, code) = code_of(r).await;
    assert_eq!((status, code.as_str()), (404, "not_found"));
    // the data stream of a served file is not reachable either
    assert_eq!(h.fetch("/pub/hello.txt::$DATA").await.status(), 404);
    // indexed, so only the request path check refuses these: a drive letter
    // would otherwise be looked up (and be a missing file), not be refused
    let (status, code) = code_of(h.fetch("/C:foo/x").await).await;
    assert_eq!((status, code.as_str()), (404, "not_found"));
    // `\` is no separator in a Published path
    let (status, code) = code_of(h.fetch(r"/pub/back\slash.txt").await).await;
    assert_eq!((status, code.as_str()), (404, "not_found"));
    // the file itself is still served
    assert_eq!(h.fetch("/pub/hello.txt").await.status(), 200);
}

#[cfg(windows)]
#[tokio::test]
async fn windows_exclusions_ignore_case() {
    let h = harness().await;
    // `*.key` excludes UPPER.KEY on disk, which is only indexed
    assert_eq!(h.fetch("/pub/deep/UPPER.KEY").await.status(), 404);
}

#[cfg(unix)]
#[tokio::test]
async fn a_name_containing_a_colon_is_served_on_unix() {
    let h = harness().await;
    let r = h.fetch("/pub/hello.txt:stream").await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.text().await.unwrap(), "hidden");
}

#[tokio::test]
async fn folders_return_the_typed_not_downloadable_error() {
    let h = harness().await;
    let r = h.fetch("/pub/folder").await;
    assert_eq!(r.status(), 409);
    let v: Value = r.json().await.unwrap();
    assert_eq!(v["code"], "not_downloadable");
    assert_eq!(v["message_id"], "error-not-downloadable");
    assert_eq!(v["args"]["kind"], "dir");
}

#[tokio::test]
async fn an_indexed_file_that_is_gone_from_disk_is_404() {
    let h = harness().await;
    assert_eq!(
        code_of(h.fetch("/pub/gone.txt").await).await,
        (404, "file_missing".into())
    );
}

#[tokio::test]
async fn a_single_range_answers_206_with_its_bytes() {
    let h = harness().await;
    let expected = big();
    let get = |range: &'static str| {
        let h = &h;
        async move {
            h.get(&h.admin, &[("path", "/pub/big.bin")], &[("range", range)])
                .await
        }
    };
    let r = get("bytes=10-19").await;
    assert_eq!(r.status(), 206);
    assert_eq!(r.headers()["content-range"], "bytes 10-19/1000");
    assert_eq!(r.headers()["content-length"], "10");
    assert_eq!(r.bytes().await.unwrap().as_ref(), &expected[10..20]);

    let r = get("bytes=990-").await;
    assert_eq!(r.status(), 206);
    assert_eq!(r.headers()["content-range"], "bytes 990-999/1000");
    assert_eq!(r.bytes().await.unwrap().as_ref(), &expected[990..]);

    let r = get("bytes=-5").await;
    assert_eq!(r.status(), 206);
    assert_eq!(r.bytes().await.unwrap().as_ref(), &expected[995..]);

    // an end past the file is clamped
    let r = get("bytes=995-5000").await;
    assert_eq!(r.status(), 206);
    assert_eq!(r.headers()["content-range"], "bytes 995-999/1000");
}

#[tokio::test]
async fn unsatisfiable_ranges_answer_416_and_malformed_ones_are_ignored() {
    let h = harness().await;
    for range in ["bytes=1000-", "bytes=2000-3000", "bytes=-0"] {
        let r = h
            .get(&h.admin, &[("path", "/pub/big.bin")], &[("range", range)])
            .await;
        assert_eq!(r.status(), 416, "{range}");
        assert_eq!(r.headers()["content-range"], "bytes */1000", "{range}");
    }
    for range in ["bytes=5-2", "bytes=abc", "items=0-1", "bytes=0-1,5-6"] {
        let r = h
            .get(&h.admin, &[("path", "/pub/big.bin")], &[("range", range)])
            .await;
        assert_eq!(r.status(), 200, "{range}");
        assert_eq!(r.bytes().await.unwrap().len(), BIG_LEN, "{range}");
    }
}

#[tokio::test]
async fn if_range_resumes_only_while_the_file_is_unchanged() {
    let h = harness().await;
    let first = h.fetch("/pub/big.bin").await;
    let etag = first.headers()["etag"].to_str().unwrap().to_string();
    let modified = first.headers()["last-modified"]
        .to_str()
        .unwrap()
        .to_string();

    for validator in [etag.as_str()] {
        let r = h
            .get(
                &h.admin,
                &[("path", "/pub/big.bin")],
                &[("range", "bytes=500-"), ("if-range", validator)],
            )
            .await;
        assert_eq!(r.status(), 206, "{validator}");
        assert_eq!(r.bytes().await.unwrap().len(), 500);
    }
    // only a strong ETag resumes; the date form, even a matching one, restarts
    let weak = format!("W/{etag}");
    for validator in [
        "\"other\"",
        "Mon, 01 Jan 1990 00:00:00 GMT",
        modified.as_str(),
        weak.as_str(),
    ] {
        let r = h
            .get(
                &h.admin,
                &[("path", "/pub/big.bin")],
                &[("range", "bytes=500-"), ("if-range", validator)],
            )
            .await;
        assert_eq!(r.status(), 200, "{validator}");
        assert_eq!(r.bytes().await.unwrap().len(), BIG_LEN);
    }

    // a changed file has another ETag, so an old validator restarts the download
    let path = h.scan.join("big.bin");
    let mut bytes = big();
    bytes.extend_from_slice(b"more");
    std::fs::write(&path, bytes).unwrap();
    let r = h
        .get(
            &h.admin,
            &[("path", "/pub/big.bin")],
            &[("range", "bytes=500-"), ("if-range", &etag)],
        )
        .await;
    assert_eq!(r.status(), 200);
    assert_ne!(r.headers()["etag"].to_str().unwrap(), etag);
    assert_eq!(r.bytes().await.unwrap().len(), BIG_LEN + 4);
}

#[tokio::test]
async fn download_keeps_the_original_name_including_non_ascii_ones() {
    let h = harness().await;
    let r = h
        .get(
            &h.admin,
            &[("path", "/pub/ünï cödé.txt"), ("download", "1")],
            &[],
        )
        .await;
    assert_eq!(r.status(), 200);
    let disposition = r.headers()["content-disposition"].to_str().unwrap();
    assert!(disposition.starts_with("attachment;"), "{disposition}");
    assert!(
        disposition.contains("filename*=UTF-8''%C3%BCn%C3%AF%20c%C3%B6d%C3%A9.txt"),
        "{disposition}"
    );
    assert!(disposition.is_ascii());
    assert_eq!(r.text().await.unwrap(), "ok");

    let plain = h.fetch("/pub/hello.txt").await;
    assert!(!plain.headers().contains_key("content-disposition"));
}

#[tokio::test]
async fn types_a_browser_could_execute_are_always_attachments() {
    let h = harness().await;
    let r = h.fetch("/pub/page.html").await;
    assert_eq!(r.status(), 200);
    assert!(
        r.headers()["content-disposition"]
            .to_str()
            .unwrap()
            .starts_with("attachment;")
    );
}

#[tokio::test]
async fn no_response_leaks_the_scan_path() {
    let h = harness().await;
    let scan = h.scan.to_str().unwrap().to_string();
    for path in [
        "/pub/hello.txt",
        "/pub/gone.txt",
        "/pub/folder",
        "/pub/link",
        "/pub/escape.txt",
        "/pub/new.txt",
    ] {
        let r = h.fetch(path).await;
        let mut text = format!("{:?}", r.headers());
        text.push_str(&r.text().await.unwrap());
        assert!(!text.contains(&scan), "{path}: {text}");
        assert!(!text.contains("scan-root"), "{path}: {text}");
    }
}

#[cfg(unix)]
#[tokio::test]
async fn read_only_roots_work() {
    use std::os::unix::fs::PermissionsExt;
    let h = harness().await;
    for entry in std::fs::read_dir(&h.scan).unwrap().flatten() {
        if entry.metadata().unwrap().is_file() {
            std::fs::set_permissions(entry.path(), std::fs::Permissions::from_mode(0o444)).unwrap();
        }
    }
    std::fs::set_permissions(&h.scan, std::fs::Permissions::from_mode(0o555)).unwrap();
    assert_eq!(h.fetch("/pub/hello.txt").await.status(), 200);
    // restore so the temp dir can be removed
    std::fs::set_permissions(&h.scan, std::fs::Permissions::from_mode(0o755)).unwrap();
}

#[tokio::test]
async fn nested_roots_resolve_as_the_scan_does_and_apply_the_chosen_roots_exclusions() {
    let h = harness().await;
    // both Roots hold x.key: the shallower Root's Entry wins, although the
    // deeper Root excludes `*.key`
    let r = h.fetch("/pub/deep/x.key").await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.text().await.unwrap(), "shallow");
    // only the deeper Root holds this one
    let r = h.fetch("/pub/deep/only.txt").await;
    assert_eq!(r.text().await.unwrap(), "only");
    // indexed (say before the exclusion was added) but excluded by the only
    // Root that has it
    assert_eq!(h.fetch("/pub/deep/stale.key").await.status(), 404);
    // excluded by a glob that matches only the on-disk (NFD) spelling
    assert_eq!(h.fetch("/pub/deep/\u{e9}.kx").await.status(), 404);
}

#[tokio::test]
async fn unicode_spellings_are_matched_by_nfc_and_ambiguity_is_refused() {
    let h = harness().await;
    // NFC request, NFD name on disk
    let r = h.fetch("/pub/caf\u{e9}.txt").await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.text().await.unwrap(), "nfd");
    // an NFD request names the same Entry
    let r = h.fetch("/pub/cafe\u{301}.txt").await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.text().await.unwrap(), "nfd");
    // two on-disk spellings of the one NFC name: neither is guessed. A
    // normalizing filesystem (ZFS `normalization=formD`, APFS) cannot hold
    // both, and its one file is served.
    let spellings = std::fs::read_dir(&h.scan)
        .unwrap()
        .flatten()
        .filter(|e| locate64_core::nfc(e.file_name().to_str().unwrap_or("")) == "\u{1ec7}.txt")
        .count();
    let expected = if spellings > 1 { 404 } else { 200 };
    assert_eq!(h.fetch("/pub/\u{1ec7}.txt").await.status(), expected);
}

#[cfg(unix)]
#[tokio::test]
async fn a_fifo_is_refused_without_blocking() {
    let h = harness().await;
    let r = tokio::time::timeout(std::time::Duration::from_secs(10), h.fetch("/pub/fifo"))
        .await
        .expect("the request does not block on the FIFO");
    assert_eq!(r.status(), 404);
}

#[tokio::test]
async fn error_responses_carry_the_safety_headers_too() {
    let h = harness().await;
    let r = h.fetch("/pub/nope").await;
    assert_eq!(r.status(), 404);
    support::assert_safe_headers(&r, "404");
    let r = h.get(&h.meta, &[("path", "/pub/hello.txt")], &[]).await;
    assert_eq!(r.status(), 403);
    support::assert_safe_headers(&r, "403");
    let r = h.fetch("/pub/folder").await;
    support::assert_safe_headers(&r, "folder");
    let r = h.get(&h.admin, &[], &[]).await;
    assert_eq!(r.status(), 400);
    support::assert_safe_headers(&r, "400");
    let r = h
        .get(
            &h.admin,
            &[("path", "/pub/big.bin")],
            &[("range", "bytes=5000-")],
        )
        .await;
    assert_eq!(r.status(), 416);
    support::assert_safe_headers(&r, "416");
    let r = h.get("bad-token", &[("path", "/pub/hello.txt")], &[]).await;
    assert_eq!(r.status(), 401);
    support::assert_safe_headers(&r, "401");
    let r = h
        .http
        .head(content_url(&h.base, "main", &[("path", "/pub/hello.txt")]))
        .bearer_auth(&h.reader)
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    support::assert_safe_headers(&r, "HEAD");
}

#[tokio::test]
async fn the_safety_headers_hold_under_a_base_path() {
    let h = harness_at("/locate64").await;
    let r = h.get(&h.reader, &[("path", "/pub/hello.txt")], &[]).await;
    assert_eq!(r.status(), 200);
    support::assert_safe_headers(&r, "base path 200");
    let r = h.get(&h.reader, &[("path", "/pub/nope")], &[]).await;
    assert_eq!(r.status(), 404);
    support::assert_safe_headers(&r, "base path 404");
}

#[tokio::test]
async fn html_and_svg_are_attachments_even_without_download_and_ranges_too() {
    let h = harness().await;
    for path in ["/pub/page.html", "/pub/drawing.svg"] {
        let r = h.fetch(path).await;
        assert_eq!(r.status(), 200, "{path}");
        assert!(
            r.headers()["content-disposition"]
                .to_str()
                .unwrap()
                .starts_with("attachment;"),
            "{path}"
        );
        support::assert_safe_headers(&r, path);
        let r = h
            .get(&h.admin, &[("path", path)], &[("range", "bytes=0-3")])
            .await;
        assert_eq!(r.status(), 206, "{path}");
        assert!(r.headers().contains_key("content-disposition"), "{path}");
    }
}

#[tokio::test]
async fn content_requests_are_audited_with_user_database_path_and_kind() {
    let h = harness().await;
    let r = h.get(&h.reader, &[("path", "/pub/hello.txt")], &[]).await;
    assert_eq!(r.status(), 200);
    let records = h.audit.lock().unwrap().clone();
    let reads: Vec<_> = records
        .iter()
        .filter(|r| r.action == "content.read")
        .collect();
    assert_eq!(reads.len(), 1, "{records:?}");
    let line: Value = serde_json::from_str(&reads[0].to_json_line()).unwrap();
    assert_eq!(line["actor"], "reader");
    assert_eq!(line["actor_kind"], "user");
    assert_eq!(line["target"], "/pub/hello.txt");
    assert_eq!(line["outcome"], "success");
    assert_eq!(line["detail"], "database=main");
    // a Range request is still one request, one record
    h.get(
        &h.reader,
        &[("path", "/pub/big.bin")],
        &[("range", "bytes=0-3")],
    )
    .await;
    assert_eq!(h.records("content.read").len(), 2);
    // not a visible Entry: nothing to audit
    h.fetch("/pub/nope").await;
    assert_eq!(h.records("content.read").len(), 2);
}

#[tokio::test]
async fn a_refusal_for_lack_of_permission_is_audited_as_a_failure_once_a_minute() {
    let h = harness().await;
    for _ in 0..3 {
        let r = h.get(&h.meta, &[("path", "/pub/hello.txt")], &[]).await;
        assert_eq!(r.status(), 403);
    }
    let refused = h.records("content.read");
    assert_eq!(refused.len(), 1, "{refused:?}");
    let line: Value = serde_json::from_str(&refused[0].to_json_line()).unwrap();
    assert_eq!(line["actor"], "meta");
    assert_eq!(line["outcome"], "failure");
    assert_eq!(line["target"], "/pub/hello.txt");
    assert_eq!(line["detail"], "database=main");
    // another User is throttled on their own
    h.get(&h.meta2, &[("path", "/pub/hello.txt")], &[]).await;
    let refused = h.records("content.read");
    assert_eq!(refused.len(), 2, "{refused:?}");
    assert_eq!(refused[1].actor, "meta2");
    // and so is each kind of request
    let mut url = url::Url::parse(&format!("{}/api/v1/databases/main/preview", h.base)).unwrap();
    url.query_pairs_mut().append_pair("path", "/pub/hello.txt");
    let r = h.http.get(url).bearer_auth(&h.meta).send().await.unwrap();
    assert_eq!(r.status(), 403);
    assert_eq!(h.records("content.preview").len(), 1);
    assert_eq!(h.records("content.read").len(), 2);
}

/// A drive Root published by default as `/C:/...`: a User with a content
/// Access rule on that form downloads the file, one with a rule written in
/// another case does too, and a rule elsewhere does not.
#[cfg(windows)]
#[tokio::test]
async fn a_user_with_an_access_rule_on_a_drive_root_downloads_its_content() {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let scan = fixtures.path().join("tree");
    write(&scan.join("sub/a.txt"), b"drive content");
    let published = locate64_core::canonical_published_path(scan.to_str().unwrap());
    let b = published.as_bytes();
    assert!(
        b[0] == b'/' && b[1].is_ascii_uppercase() && &published[2..4] == ":/",
        "{published}"
    );
    let file_path = format!("{published}/sub/a.txt");

    let index = fixtures.path().join("main.l64");
    let entries = vec![
        common::dir(&published, 1),
        common::dir(&format!("{published}/sub"), 1),
        common::file(&file_path, 13, 1_700_000_000),
    ];
    std::fs::write(&index, common::bytes_of(entries, None)).unwrap();
    let users = [
        user(
            "exact",
            vec![(Some(&published), Effect::Allow, Permission::Content)],
        ),
        user(
            "shouting",
            vec![(
                Some(&published.to_ascii_uppercase()),
                Effect::Allow,
                Permission::Content,
            )],
        ),
        user(
            "elsewhere",
            vec![(Some("/D:/other"), Effect::Allow, Permission::Content)],
        ),
    ];
    let seed = Seed {
        databases: vec![SeedDatabase {
            name: "main".into(),
            index_source: Some(index),
            roots: vec![SeedRoot {
                scan_path: scan,
                published_path: published,
                exclude: vec![],
                global_exclude: true,
            }],
            ..SeedDatabase::default()
        }],
        users: users.to_vec(),
        ..Seed::default()
    };
    let server = Server::start(ServerOptions::new(state.path().to_path_buf(), seed))
        .await
        .unwrap();
    let base = format!("http://{}", server.addr());
    let support::ApiTokens {
        users: [exact, shouting, elsewhere],
        ..
    } = support::api_tokens_without_sign_in(state.path(), &users);
    let http = reqwest::Client::new();
    let get = |token: String| {
        let url = content_url(&base, "main", &[("path", &file_path)]);
        let http = http.clone();
        async move { http.get(url).bearer_auth(token).send().await.unwrap() }
    };
    for token in [exact, shouting] {
        let r = get(token).await;
        assert_eq!(r.status(), 200);
        assert_eq!(r.text().await.unwrap(), "drive content");
    }
    assert_eq!(get(elsewhere).await.status(), 404);
}

/// A Root at a UNC path (the admin share of the local drive, which needs
/// Administrator rights; the test is skipped without them) publishes as
/// `//localhost/C$/...`: a User with a content Access rule on a folder
/// under it downloads the file there, and not one elsewhere under the Root,
/// and the search shows only the Entries under that folder. Without access to
/// the admin share the test prints "skipped" and passes.
#[cfg(windows)]
#[tokio::test]
async fn a_user_with_an_access_rule_under_a_unc_root_downloads_its_content() {
    let fixtures = tempfile::tempdir().unwrap();
    let state = tempfile::tempdir().unwrap();
    let local = fixtures.path().join("tree");
    write(&local.join("sub/a.txt"), b"unc content");
    write(&local.join("other/b.txt"), b"other content");
    let local = local.to_str().unwrap().trim_start_matches(r"\\?\");
    let (drive, rest) = local.split_at(2);
    let scan = std::path::PathBuf::from(format!(r"\\localhost\{}${rest}", &drive[..1]));
    if std::fs::read(scan.join("sub/a.txt")).is_err() {
        eprintln!("skipped: no access to the admin share {}", scan.display());
        return;
    }
    let published = locate64_core::canonical_published_path(scan.to_str().unwrap());
    assert!(published.starts_with("//localhost/"), "{published}");
    let file_path = format!("{published}/sub/a.txt");
    let other_path = format!("{published}/other/b.txt");

    let index = fixtures.path().join("main.l64");
    let entries = vec![
        common::dir(&published, 1),
        common::dir(&format!("{published}/sub"), 1),
        common::file(&file_path, 11, 1_700_000_000),
        common::dir(&format!("{published}/other"), 1),
        common::file(&other_path, 13, 1_700_000_000),
    ];
    std::fs::write(&index, common::bytes_of(entries, None)).unwrap();
    let users = [user(
        "kid",
        vec![(
            Some(&format!("{published}/sub")),
            Effect::Allow,
            Permission::Content,
        )],
    )];
    let seed = Seed {
        databases: vec![SeedDatabase {
            name: "main".into(),
            index_source: Some(index),
            roots: vec![SeedRoot {
                scan_path: scan,
                published_path: published,
                exclude: vec![],
                global_exclude: true,
            }],
            ..SeedDatabase::default()
        }],
        users: users.to_vec(),
        ..Seed::default()
    };
    let server = Server::start(ServerOptions::new(state.path().to_path_buf(), seed))
        .await
        .unwrap();
    let base = format!("http://{}", server.addr());
    let support::ApiTokens { users: [kid], .. } =
        support::api_tokens_without_sign_in(state.path(), &users);
    let http = reqwest::Client::new();
    let get = |path: String| {
        let url = content_url(&base, "main", &[("path", &path)]);
        let (http, token) = (http.clone(), kid.clone());
        async move { http.get(url).bearer_auth(token).send().await.unwrap() }
    };
    let r = get(file_path.clone()).await;
    assert_eq!(r.status(), 200);
    assert_eq!(r.text().await.unwrap(), "unc content");
    assert_eq!(get(other_path.clone()).await.status(), 404);
    let search = http
        .post(format!("{base}/api/v1/search"))
        .bearer_auth(&kid)
        .json(&serde_json::json!({"query": "txt"}))
        .send()
        .await
        .unwrap();
    assert_eq!(search.status(), 200);
    let body: Value = search.json().await.unwrap();
    let mut seen: Vec<&str> = body["hits"]
        .as_array()
        .unwrap()
        .iter()
        .map(|h| h["path"].as_str().unwrap())
        .collect();
    seen.sort();
    assert!(seen.contains(&file_path.as_str()), "{seen:?}");
    assert!(!seen.contains(&other_path.as_str()), "{seen:?}");
}
