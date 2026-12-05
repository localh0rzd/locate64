//! What the Preview pane shows for a Hit's content (content-access/10):
//! text, images, archive listings and media, from the local file or from a
//! scripted fake Server, and that both read the same.

use locate64_core::EntryKind;
use locate64_core::content::{ThumbnailLimits, thumbnail};
use locate64_core::search_window::SourceKind;
use locate64_gui::preview::{Body, Limits, MediaKind, Notice, Target, body_of};
use locate64_gui::server::TransportError;
use locate64_gui::server::{BytesResponse, Request, Response, ServerContent, Transport};
use serde_json::{Value, json};
use std::path::Path;
use std::sync::{Arc, Mutex};

const SERVER: &str = "http://srv.test";

/// Answers `GET` requests from a script of (path-and-query prefix, answer).
#[derive(Clone, Default)]
struct FakeServer {
    json: Arc<Mutex<Vec<(String, Response)>>>,
    bytes: Arc<Mutex<Vec<(String, BytesResponse)>>>,
    seen: Arc<Mutex<Vec<String>>>,
}

impl FakeServer {
    fn preview(&self, status: u16, body: Value) -> &Self {
        self.json.lock().unwrap().push((
            "/api/v1/databases/media/preview".into(),
            Response {
                status,
                body,
                cookie: None,
                retry_after: None,
            },
        ));
        self
    }
    fn preview_answer(&self, response: Response) -> &Self {
        self.json
            .lock()
            .unwrap()
            .push(("/api/v1/databases/media/preview".into(), response));
        self
    }
    fn thumbnail(&self, status: u16, body: Vec<u8>) -> &Self {
        self.bytes.lock().unwrap().push((
            "/api/v1/databases/media/thumbnail".into(),
            BytesResponse {
                status,
                etag: None,
                retry_after: None,
                body,
            },
        ));
        self
    }
    fn thumbnail_answer(&self, response: BytesResponse) -> &Self {
        self.bytes
            .lock()
            .unwrap()
            .push(("/api/v1/databases/media/thumbnail".into(), response));
        self
    }
    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

impl Transport for FakeServer {
    fn send(&self, request: &Request) -> Result<Response, TransportError> {
        let path = request.url.strip_prefix(SERVER).unwrap_or(&request.url);
        self.seen.lock().unwrap().push(path.to_string());
        assert_eq!(request.token, "tok", "requests carry the API token");
        self.json
            .lock()
            .unwrap()
            .iter()
            .find(|(p, _)| path.starts_with(p.as_str()))
            .map(|(_, r)| r.clone())
            .ok_or_else(|| "connection refused".into())
    }
    fn send_bytes(&self, request: &Request) -> Result<BytesResponse, TransportError> {
        let path = request.url.strip_prefix(SERVER).unwrap_or(&request.url);
        self.seen.lock().unwrap().push(path.to_string());
        self.bytes
            .lock()
            .unwrap()
            .iter()
            .find(|(p, _)| path.starts_with(p.as_str()))
            .map(|(_, r)| r.clone())
            .ok_or_else(|| "connection refused".into())
    }
}

fn content(fake: &FakeServer) -> ServerContent<'_> {
    ServerContent::new(fake, SERVER, "tok", "media")
}

fn target(dir: &Path, name: &str, source: SourceKind) -> Target {
    let path = dir.join(name);
    Target {
        source,
        published_path: format!("/m/{name}"),
        local_path: Some(path.to_string_lossy().into_owned()),
        name: name.into(),
        kind: EntryKind::File,
        size: std::fs::metadata(&path).ok().map(|m| m.len()),
    }
}

fn local(dir: &Path, name: &str) -> Target {
    target(dir, name, SourceKind::Local)
}

/// A Server Hit no Remap rule matches.
fn server_hit(dir: &Path, name: &str) -> Target {
    let mut t = target(dir, name, SourceKind::Server);
    t.local_path = None;
    t
}

/// A Server Hit a Remap rule maps to the fixture file.
fn remapped_hit(dir: &Path, name: &str) -> Target {
    target(dir, name, SourceKind::Server)
}

fn no_thumbnail(_: u32) -> Option<Vec<u8>> {
    None
}

fn local_body(t: &Target) -> Body {
    body_of(t, None, &Limits::default(), &no_thumbnail)
}

fn server_body(t: &Target, fake: &FakeServer) -> Body {
    body_of(t, Some(&content(fake)), &Limits::default(), &no_thumbnail)
}

fn png(dir: &Path, name: &str, width: u32, height: u32) {
    let file = std::fs::File::create(dir.join(name)).unwrap();
    let mut enc = png::Encoder::new(file, width, height);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    let mut w = enc.write_header().unwrap();
    let data: Vec<u8> = (0..width * height)
        .flat_map(|i| [(i % 251) as u8, (i % 13) as u8, 7])
        .collect();
    w.write_image_data(&data).unwrap();
}

/// A one-file ustar archive.
fn tar(name: &str, contents: &[u8]) -> Vec<u8> {
    let mut header = [0u8; 512];
    header[..name.len()].copy_from_slice(name.as_bytes());
    header[100..107].copy_from_slice(b"0000644");
    header[108..115].copy_from_slice(b"0000000");
    header[116..123].copy_from_slice(b"0000000");
    header[124..135].copy_from_slice(format!("{:011o}", contents.len()).as_bytes());
    header[136..147].copy_from_slice(b"14000000000");
    header[156] = b'0';
    header[257..262].copy_from_slice(b"ustar");
    header[148..156].copy_from_slice(b"        ");
    let sum: u32 = header.iter().map(|&b| u32::from(b)).sum();
    header[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    let mut out = header.to_vec();
    out.extend_from_slice(contents);
    out.resize(512 + contents.len().div_ceil(512) * 512 + 1024, 0);
    out
}

fn fixtures() -> tempfile::TempDir {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path();
    std::fs::write(p.join("notes.txt"), "héllo\nworld\n").unwrap();
    std::fs::write(p.join("old.txt"), b"caf\xe9 au lait").unwrap();
    std::fs::write(p.join("blob.dat"), [0u8, 1, 2, 3, 0, 255, 0, 9]).unwrap();
    std::fs::write(p.join("bundle.tar"), tar("docs/readme.txt", b"hello")).unwrap();
    std::fs::write(p.join("paper.pdf"), b"%PDF-1.4\n1 0 obj\n<<>>\nendobj\n").unwrap();
    png(p, "photo.png", 600, 300);
    dir
}

fn thumbnail_bytes(dir: &Path, name: &str) -> Vec<u8> {
    let file = std::fs::File::open(dir.join(name)).unwrap();
    thumbnail(file, 512, &ThumbnailLimits::default())
        .unwrap()
        .bytes
}

mod local_hits {
    use super::*;

    #[test]
    fn text_shows_its_first_bytes_with_the_detected_encoding() {
        let dir = fixtures();
        assert_eq!(
            local_body(&local(dir.path(), "notes.txt")),
            Body::Text {
                text: "héllo\nworld\n".into(),
                encoding: "utf-8".into(),
                truncated: false
            }
        );
        let Body::Text { text, encoding, .. } = local_body(&local(dir.path(), "old.txt")) else {
            panic!("legacy text still shows text");
        };
        assert_eq!(
            (text.as_str(), encoding.as_str()),
            ("café au lait", "latin-1")
        );
    }

    #[test]
    fn the_text_limit_truncates() {
        let dir = fixtures();
        let limits = Limits {
            text_bytes: 4,
            ..Limits::default()
        };
        let body = body_of(
            &local(dir.path(), "notes.txt"),
            None,
            &limits,
            &no_thumbnail,
        );
        assert!(
            matches!(
                body,
                Body::Text {
                    truncated: true,
                    ..
                }
            ),
            "{body:?}"
        );
    }

    #[test]
    fn binary_files_say_so_instead_of_showing_garbage() {
        let dir = fixtures();
        assert_eq!(
            local_body(&local(dir.path(), "blob.dat")),
            Body::Notice(Notice::Binary)
        );
    }

    #[test]
    fn an_archive_lists_its_entries() {
        let dir = fixtures();
        let Body::Archive {
            entries,
            remaining,
            remaining_exact,
        } = local_body(&local(dir.path(), "bundle.tar"))
        else {
            panic!("an archive listing");
        };
        assert_eq!(
            entries
                .iter()
                .map(|e| (e.name.as_str(), e.size))
                .collect::<Vec<_>>(),
            [("docs/readme.txt", 5)]
        );
        assert_eq!((remaining, remaining_exact), (0, true));
    }

    #[test]
    fn a_corrupt_archive_gets_a_clear_notice() {
        let dir = fixtures();
        std::fs::write(dir.path().join("bad.zip"), b"PK\x03\x04 truncated").unwrap();
        assert_eq!(
            local_body(&local(dir.path(), "bad.zip")),
            Body::Notice(Notice::ArchiveCorrupt)
        );
    }

    #[test]
    fn an_image_is_shown_as_a_thumbnail_that_fits() {
        let dir = fixtures();
        assert_eq!(
            local_body(&local(dir.path(), "photo.png")),
            Body::Image(thumbnail_bytes(dir.path(), "photo.png"))
        );
    }

    #[test]
    fn pdf_and_media_carry_the_thumbnail_the_os_or_built_in_generator_made() {
        let dir = fixtures();
        let t = local(dir.path(), "paper.pdf");
        let body = body_of(&t, None, &Limits::default(), &|bucket| {
            assert_eq!(bucket, 512);
            Some(vec![1, 2, 3])
        });
        assert_eq!(
            body,
            Body::Media {
                kind: MediaKind::Pdf,
                thumbnail: Some(vec![1, 2, 3])
            }
        );
        assert_eq!(
            local_body(&t),
            Body::Media {
                kind: MediaKind::Pdf,
                thumbnail: None
            },
            "no thumbnail is still a media preview with Open"
        );
    }

    #[test]
    fn a_file_gone_from_disk_says_the_index_is_stale() {
        let dir = fixtures();
        assert_eq!(
            local_body(&local(dir.path(), "gone.txt")),
            Body::Notice(Notice::FileMissing)
        );
    }

    #[test]
    fn folders_and_links_have_no_body_of_their_own() {
        let dir = fixtures();
        for kind in [EntryKind::Dir, EntryKind::Link] {
            let mut t = local(dir.path(), "notes.txt");
            t.kind = kind;
            assert_eq!(local_body(&t), Body::None);
        }
    }
}

mod server_hits {
    use super::*;

    #[test]
    fn a_text_descriptor_becomes_the_same_text_body() {
        let dir = fixtures();
        let fake = FakeServer::default();
        fake.preview(
            200,
            json!({"kind": "text", "text": "héllo\nworld\n", "encoding": "utf-8", "truncated": false}),
        );
        let t = server_hit(dir.path(), "notes.txt");
        assert_eq!(
            server_body(&t, &fake),
            local_body(&local(dir.path(), "notes.txt"))
        );
        assert_eq!(
            fake.seen(),
            ["/api/v1/databases/media/preview?path=%2Fm%2Fnotes.txt"]
        );
    }

    #[test]
    fn an_archive_descriptor_becomes_the_same_listing() {
        let dir = fixtures();
        let fake = FakeServer::default();
        fake.preview(
            200,
            json!({"kind": "archive", "truncated": false, "remaining": 0, "remaining_exact": true,
                   "entries": [{"name": "docs/readme.txt", "size": 5, "mtime": 1_073_741_824_i64, "is_dir": false}]}),
        );
        let t = server_hit(dir.path(), "bundle.tar");
        let from_server = server_body(&t, &fake);
        let from_disk = local_body(&local(dir.path(), "bundle.tar"));
        let (Body::Archive { entries: a, .. }, Body::Archive { entries: b, .. }) =
            (&from_server, &from_disk)
        else {
            panic!("two listings");
        };
        assert_eq!(
            a.iter()
                .map(|e| (&e.name, e.size, e.is_dir))
                .collect::<Vec<_>>(),
            b.iter()
                .map(|e| (&e.name, e.size, e.is_dir))
                .collect::<Vec<_>>()
        );
    }

    #[test]
    fn an_image_is_fetched_as_the_servers_thumbnail_and_matches_the_local_one() {
        let dir = fixtures();
        let fake = FakeServer::default();
        fake.preview(200, json!({"kind": "image", "content_url": "/x"}));
        fake.thumbnail(200, thumbnail_bytes(dir.path(), "photo.png"));
        let t = server_hit(dir.path(), "photo.png");
        assert_eq!(
            server_body(&t, &fake),
            local_body(&local(dir.path(), "photo.png"))
        );
        assert!(
            fake.seen().contains(
                &"/api/v1/databases/media/thumbnail?path=%2Fm%2Fphoto.png&size=512".to_string()
            ),
            "{:?}",
            fake.seen()
        );
    }

    #[test]
    fn pdf_and_media_show_the_servers_thumbnail_when_it_has_one() {
        let dir = fixtures();
        let fake = FakeServer::default();
        fake.preview(200, json!({"kind": "video", "content_url": "/x"}));
        fake.thumbnail(200, vec![9, 9]);
        let t = server_hit(dir.path(), "clip.mp4");
        assert_eq!(
            server_body(&t, &fake),
            Body::Media {
                kind: MediaKind::Video,
                thumbnail: Some(vec![9, 9])
            }
        );
        let none = FakeServer::default();
        none.preview(200, json!({"kind": "audio", "content_url": "/x"}));
        none.thumbnail(204, vec![]);
        assert_eq!(
            server_body(&t, &none),
            Body::Media {
                kind: MediaKind::Audio,
                thumbnail: None
            }
        );
    }

    #[test]
    fn descriptor_reasons_become_the_same_notices_as_local_ones() {
        let dir = fixtures();
        let t = server_hit(dir.path(), "x.bin");
        for (reason, notice) in [
            ("binary", Notice::Binary),
            ("archive_encrypted", Notice::ArchiveEncrypted),
            ("archive_corrupt", Notice::ArchiveCorrupt),
            ("archive_unsupported", Notice::ArchiveUnsupported),
            ("archive_limit", Notice::ArchiveLimit),
        ] {
            let fake = FakeServer::default();
            fake.preview(200, json!({"kind": "none", "reason": reason}));
            assert_eq!(server_body(&t, &fake), Body::Notice(notice), "{reason}");
        }
    }

    #[test]
    fn a_429_says_when_to_try_again_and_a_401_says_to_sign_in() {
        let dir = fixtures();
        let t = server_hit(dir.path(), "notes.txt");
        let limited = FakeServer::default();
        limited.preview_answer(Response {
            status: 429,
            body: json!({"code": "rate_limited"}),
            cookie: None,
            retry_after: Some(12),
        });
        assert_eq!(
            server_body(&t, &limited),
            Body::Notice(Notice::RateLimited { seconds: 12 })
        );
        // a 429 with no Retry-After still waits a second
        let bare = FakeServer::default();
        bare.preview(429, json!({"code": "too_many_searches"}));
        assert_eq!(
            server_body(&t, &bare),
            Body::Notice(Notice::RateLimited { seconds: 1 })
        );
        let refused = FakeServer::default();
        refused.preview(401, json!({"code": "unauthorized"}));
        assert_eq!(server_body(&t, &refused), Body::Notice(Notice::SignInAgain));
        let pane = |body| locate64_gui::views::preview_content("notes.txt", &body, false).text;
        assert_eq!(
            pane(Body::Notice(Notice::RateLimited { seconds: 12 })),
            "Too many requests, try again in 12 s"
        );
        assert_eq!(
            pane(Body::Notice(Notice::SignInAgain)),
            "You are not signed in to this Server: sign in again."
        );
    }

    #[test]
    fn no_content_permission_is_said_so() {
        let dir = fixtures();
        let fake = FakeServer::default();
        fake.preview(
            403,
            json!({"code": "no_content_permission", "message_id": "x", "args": {}, "status": 403}),
        );
        let t = server_hit(dir.path(), "notes.txt");
        assert_eq!(
            server_body(&t, &fake),
            Body::Notice(Notice::NoContentPermission)
        );
    }

    #[test]
    fn a_remapped_hit_falls_back_to_the_local_file_when_the_server_refuses_or_is_down() {
        let dir = fixtures();
        let refused = FakeServer::default();
        refused.preview(
            403,
            json!({"code": "no_content_permission", "message_id": "x", "args": {}, "status": 403}),
        );
        let t = remapped_hit(dir.path(), "notes.txt");
        let expected = local_body(&local(dir.path(), "notes.txt"));
        assert_eq!(server_body(&t, &refused), expected);
        assert_eq!(
            server_body(&t, &FakeServer::default()),
            expected,
            "unreachable"
        );
        // without a rule there is nothing local to fall back to
        let t = server_hit(dir.path(), "notes.txt");
        assert_eq!(
            server_body(&t, &FakeServer::default()),
            Body::Notice(Notice::Unavailable)
        );
    }

    #[test]
    fn a_remapped_hit_whose_server_answers_does_not_read_the_local_file() {
        let dir = fixtures();
        let fake = FakeServer::default();
        fake.preview(
            200,
            json!({"kind": "text", "text": "from the server", "encoding": "utf-8", "truncated": false}),
        );
        let t = remapped_hit(dir.path(), "notes.txt");
        let Body::Text { text, .. } = server_body(&t, &fake) else {
            panic!("text");
        };
        assert_eq!(text, "from the server");
    }

    /// The pane's body for `t` with a count of the local media thumbnails made
    /// (a local read of the pdf fixture makes one).
    fn counted_body(t: &Target, fake: &FakeServer) -> (Body, u32) {
        let reads = std::cell::Cell::new(0);
        let body = body_of(t, Some(&content(fake)), &Limits::default(), &|_| {
            reads.set(reads.get() + 1);
            None
        });
        (body, reads.get())
    }

    #[test]
    fn a_remapped_hit_whose_server_grants_content_but_has_no_thumbnail_is_not_read_locally() {
        let dir = fixtures();
        let t = remapped_hit(dir.path(), "paper.pdf");
        let pdf = FakeServer::default();
        pdf.preview(200, json!({"kind": "pdf", "content_url": "/x"}));
        pdf.thumbnail(204, vec![]);
        assert_eq!(
            counted_body(&t, &pdf),
            (
                Body::Media {
                    kind: MediaKind::Pdf,
                    thumbnail: None
                },
                0
            )
        );
        // an image's local read is not counted by `media_thumbnail`: the notice
        // (not the local image) is the guard
        let image = FakeServer::default();
        image.preview(200, json!({"kind": "image", "content_url": "/x"}));
        image.thumbnail(204, vec![]);
        let t = remapped_hit(dir.path(), "photo.png");
        assert_eq!(
            counted_body(&t, &image),
            (Body::Notice(Notice::ImageUnreadable), 0)
        );
    }

    #[test]
    fn a_remapped_hit_whose_thumbnail_is_refused_reads_its_file() {
        let dir = fixtures();
        let fake = FakeServer::default();
        fake.preview(200, json!({"kind": "pdf", "content_url": "/x"}));
        fake.thumbnail(403, vec![]);
        let t = remapped_hit(dir.path(), "paper.pdf");
        let (_, reads) = counted_body(&t, &fake);
        assert_eq!(reads, 1);
        // an image: the local read is not counted, the body is the guard
        let image = FakeServer::default();
        image.preview(200, json!({"kind": "image", "content_url": "/x"}));
        image.thumbnail(403, vec![]);
        let t = remapped_hit(dir.path(), "photo.png");
        assert_eq!(
            server_body(&t, &image),
            local_body(&local(dir.path(), "photo.png"))
        );
    }

    #[test]
    fn a_server_error_on_the_thumbnail_leaves_the_remapped_file_to_the_pane() {
        let dir = fixtures();
        for status in [500, 429, 404] {
            let fake = FakeServer::default();
            fake.preview(200, json!({"kind": "pdf", "content_url": "/x"}));
            fake.thumbnail(status, vec![]);
            let t = remapped_hit(dir.path(), "paper.pdf");
            assert_eq!(counted_body(&t, &fake).1, 1, "{status}");
        }
        for status in [500, 429] {
            let fake = FakeServer::default();
            fake.preview(200, json!({"kind": "image", "content_url": "/x"}));
            fake.thumbnail(status, vec![]);
            let t = remapped_hit(dir.path(), "photo.png");
            assert_eq!(
                server_body(&t, &fake),
                local_body(&local(dir.path(), "photo.png")),
                "{status}"
            );
        }
    }

    #[test]
    fn a_429_on_the_thumbnail_keeps_the_servers_retry_after() {
        let dir = fixtures();
        let t = server_hit(dir.path(), "photo.png");
        let fake = FakeServer::default();
        fake.preview(200, json!({"kind": "image", "content_url": "/x"}));
        fake.thumbnail_answer(BytesResponse {
            status: 429,
            etag: None,
            retry_after: Some(7),
            body: vec![],
        });
        assert_eq!(
            server_body(&t, &fake),
            Body::Notice(Notice::RateLimited { seconds: 7 })
        );
    }

    #[test]
    fn a_remapped_hit_whose_preview_fails_reads_its_file_before_any_notice() {
        let dir = fixtures();
        let t = remapped_hit(dir.path(), "notes.txt");
        let expected = local_body(&local(dir.path(), "notes.txt"));
        for (status, body) in [
            (401, json!({"code": "unauthorized"})),
            (404, json!({"code": "not_found"})),
            (404, json!({"code": "file_missing"})),
            (429, json!({"code": "rate_limited"})),
            (500, json!({"code": "internal"})),
        ] {
            let fake = FakeServer::default();
            fake.preview(status, body);
            assert_eq!(server_body(&t, &fake), expected, "{status}");
        }
    }

    #[test]
    fn a_server_error_on_an_images_thumbnail_is_not_a_missing_permission() {
        let dir = fixtures();
        let t = server_hit(dir.path(), "photo.png");
        for (status, notice) in [
            (500, Notice::Unavailable),
            (404, Notice::Unavailable),
            (401, Notice::SignInAgain),
            (429, Notice::RateLimited { seconds: 1 }),
            (403, Notice::NoContentPermission),
        ] {
            let fake = FakeServer::default();
            fake.preview(200, json!({"kind": "image", "content_url": "/x"}));
            fake.thumbnail(status, vec![]);
            assert_eq!(server_body(&t, &fake), Body::Notice(notice), "{status}");
        }
    }

    #[test]
    fn a_remapped_hit_whose_server_is_unreachable_reads_its_file_once() {
        let dir = fixtures();
        let t = remapped_hit(dir.path(), "paper.pdf");
        let (body, reads) = counted_body(&t, &FakeServer::default());
        assert_eq!(
            body,
            Body::Media {
                kind: MediaKind::Pdf,
                thumbnail: None
            }
        );
        assert_eq!(reads, 1);
    }

    #[test]
    fn without_a_server_connection_a_hit_with_no_local_file_is_unavailable() {
        let dir = fixtures();
        let t = server_hit(dir.path(), "notes.txt");
        assert_eq!(
            body_of(&t, None, &Limits::default(), &no_thumbnail),
            Body::Notice(Notice::Unavailable)
        );
    }

    #[test]
    fn a_file_the_server_cannot_find_on_disk_says_the_index_is_stale() {
        let dir = fixtures();
        let fake = FakeServer::default();
        fake.preview(
            404,
            json!({"code": "file_missing", "message_id": "x", "args": {}, "status": 404}),
        );
        let t = server_hit(dir.path(), "notes.txt");
        assert_eq!(server_body(&t, &fake), Body::Notice(Notice::FileMissing));
    }

    #[test]
    fn an_unreachable_server_is_unavailable() {
        let dir = fixtures();
        let t = server_hit(dir.path(), "notes.txt");
        assert_eq!(
            server_body(&t, &FakeServer::default()),
            Body::Notice(Notice::Unavailable)
        );
    }

    #[test]
    fn folders_and_links_never_ask_the_server() {
        let dir = fixtures();
        let fake = FakeServer::default();
        let mut t = server_hit(dir.path(), "notes.txt");
        t.kind = EntryKind::Dir;
        assert_eq!(server_body(&t, &fake), Body::None);
        assert!(fake.seen().is_empty());
    }
}

mod media_thumbnails {
    use super::*;
    use locate64_gui::preview::media_thumbnail;
    use locate64_gui::thumbnails::{
        Backends, Executor, FsInfo, FsKind, FsKindProbe, Image, OsThumbnailer, ThumbnailSettings,
    };

    /// Always the same bytes: `os` makes [7] (when `os_has_one`), the built-in generator [5].
    struct Fake {
        os_has_one: bool,
    }

    impl Backends for Fake {
        fn server(&self, _: &str, _: &str, _: &str, _: u32) -> Option<Image> {
            panic!("the Preview pane never asks the Server through the executor");
        }
        fn os(&self, _: OsThumbnailer, _: &str, _: u32) -> Option<Image> {
            self.os_has_one.then(|| Image { bytes: vec![7] })
        }
        fn built_in(&self, _: &str, _: u32) -> Option<Image> {
            Some(Image { bytes: vec![5] })
        }
    }

    struct OnDisk;
    impl FsKindProbe for OnDisk {
        fn probe(&self, _: &str) -> FsInfo {
            FsInfo {
                kind: FsKind::Local,
                mount: "/".into(),
            }
        }
    }

    fn executor(os_has_one: bool, os: Vec<OsThumbnailer>, cache: &Path) -> Executor<Fake, OnDisk> {
        Executor::new(
            Fake { os_has_one },
            OnDisk,
            ThumbnailSettings::default(),
            os,
            cache.to_path_buf(),
        )
    }

    #[test]
    fn a_local_file_gets_the_os_thumbnail_else_the_built_in_one() {
        let dir = fixtures();
        let cache = tempfile::tempdir().unwrap();
        let pdf = local(dir.path(), "paper.pdf");
        let os = vec![OsThumbnailer::Freedesktop];
        assert_eq!(
            media_thumbnail(&executor(true, os.clone(), cache.path()), &pdf, 128),
            Some(vec![7])
        );
        let cache = tempfile::tempdir().unwrap();
        assert_eq!(
            media_thumbnail(&executor(false, os, cache.path()), &pdf, 128),
            Some(vec![5]),
            "the OS has none: built-in"
        );
        let cache = tempfile::tempdir().unwrap();
        assert_eq!(
            media_thumbnail(&executor(true, vec![], cache.path()), &pdf, 128),
            Some(vec![5]),
            "no OS thumbnailer on this machine"
        );
    }

    #[test]
    fn a_target_without_a_local_path_has_no_local_thumbnail() {
        let dir = fixtures();
        let cache = tempfile::tempdir().unwrap();
        let t = server_hit(dir.path(), "photo.png");
        assert_eq!(
            media_thumbnail(&executor(true, vec![], cache.path()), &t, 128),
            None
        );
    }
}

mod targets {
    use super::*;
    use locate64_core::WireHit;
    use locate64_core::search_window::{
        Platform, SearchWindow, SearchWindowEvent as Ev, Source as WindowSource, SourceId,
    };
    use locate64_gui::preview::target_of;

    fn row() -> locate64_core::search_window::Row {
        let hit: WireHit = serde_json::from_value(json!({
            "database": "media", "path": "/m/a.txt", "type": "file",
            "flags": {"hidden": false, "system": false, "readonly": false, "symlink": false},
            "size": 5, "folder_size": null, "entry_count": null,
            "mtime": 1_700_000_000, "btime": null,
            "name_match_ranges": [], "path_match_ranges": [],
            "folded_name": null, "rank_class": "substring"
        }))
        .unwrap();
        let mut w = SearchWindow::new(
            vec![WindowSource::server("media@srv", SERVER, "media")],
            Platform::default(),
        );
        w.send(Ev::QueryChanged("a".into()));
        w.drain_commands();
        w.send(Ev::DebounceElapsed { generation: 1 });
        w.send(Ev::ServerPauseElapsed { generation: 1 });
        w.send(Ev::ServerPageReceived {
            generation: 1,
            source: SourceId::new("media@srv"),
            offset: 0,
            hits: vec![hit.into()],
            total: 1,
            capped: false,
        });
        w.view().rows.remove(0)
    }

    #[test]
    fn a_server_hit_is_local_only_when_a_rule_remapped_it_even_to_the_same_path() {
        use locate64_core::search_window::SourceKind;
        let mut r = row();
        assert_eq!(r.source_kind, SourceKind::Server);
        let plain = target_of(&r);
        assert_eq!(plain.source, SourceKind::Server);
        assert_eq!(plain.published_path, "/m/a.txt");
        assert_eq!(plain.local_path, None, "no Remap rule matched");
        r.remapped = true;
        r.path = "/mnt/media/a.txt".into();
        let t = target_of(&r);
        assert_eq!(t.local_path.as_deref(), Some("/mnt/media/a.txt"));
        assert_eq!((t.name.as_str(), t.size), ("a.txt", Some(5)));
        r.path = "/m/a.txt".into();
        assert_eq!(target_of(&r).local_path.as_deref(), Some("/m/a.txt"));
    }

    #[test]
    fn a_local_hit_reads_its_own_path() {
        let mut r = row();
        r.source_kind = locate64_core::search_window::SourceKind::Local;
        let t = target_of(&r);
        assert_eq!(t.source, SourceKind::Local);
        assert_eq!(t.local_path.as_deref(), Some("/m/a.txt"));
    }
}

mod rendering {
    use super::*;
    use locate64_gui::views::PreviewContentCell;

    /// The pane for a Hit that has a local file.
    fn preview_content(name: &str, body: &Body) -> PreviewContentCell {
        locate64_gui::views::preview_content(name, body, true)
    }

    #[test]
    fn open_is_offered_only_for_a_hit_with_a_file_on_this_machine() {
        let media = Body::Media {
            kind: MediaKind::Video,
            thumbnail: None,
        };
        assert!(locate64_gui::views::preview_content("a.mp4", &media, true).can_open);
        assert!(!locate64_gui::views::preview_content("a.mp4", &media, false).can_open);
    }

    #[test]
    fn text_shows_its_text_and_a_note_when_truncated() {
        let cell = preview_content(
            "a.txt",
            &Body::Text {
                text: "hi".into(),
                encoding: "utf-8".into(),
                truncated: true,
            },
        );
        assert_eq!(cell.text, "hi");
        assert_eq!(cell.note, "utf-8 \u{b7} first part only");
        assert!(!cell.can_open && cell.image.is_none());
    }

    #[test]
    fn an_archive_lists_names_sizes_and_dates_and_counts_what_is_left() {
        let _pin = locate64_gui::format::pin_date_format("en_US.UTF-8", 0);
        use locate64_core::content::ArchiveEntry;
        let cell = preview_content(
            "a.tar",
            &Body::Archive {
                entries: vec![
                    ArchiveEntry {
                        name: "docs/".into(),
                        size: 0,
                        mtime: Some(1_700_000_000),
                        is_dir: true,
                    },
                    ArchiveEntry {
                        name: "docs/a.txt".into(),
                        size: 2048,
                        mtime: None,
                        is_dir: false,
                    },
                ],
                remaining: 40,
                remaining_exact: false,
            },
        );
        assert_eq!(
            cell.text,
            "docs/ \u{b7} 11/14/2023 10:13 PM\ndocs/a.txt \u{b7} 2.0 KiB"
        );
        assert_eq!(cell.note, "at least 40 more entries");
    }

    #[test]
    fn notices_explain_themselves() {
        let text = |n| preview_content("a", &Body::Notice(n)).text;
        assert_eq!(text(Notice::Binary), "Binary file; no preview");
        assert_eq!(
            text(Notice::NoContentPermission),
            "No `content` Permission on this Database"
        );
        assert!(text(Notice::FileMissing).contains("no longer exists"));
        assert!(text(Notice::ArchiveEncrypted).contains("encrypted"));
        assert!(text(Notice::ArchiveCorrupt).contains("corrupt"));
    }

    #[test]
    fn a_pdf_shows_thumbnail_metadata_and_open() {
        let dir = fixtures();
        let jpeg = thumbnail_bytes(dir.path(), "photo.png");
        let cell = preview_content(
            "paper.pdf",
            &Body::Media {
                kind: MediaKind::Pdf,
                thumbnail: Some(jpeg),
            },
        );
        assert!(
            cell.image.is_some(),
            "the thumbnail is decoded for the window"
        );
        assert!(cell.can_open);
        assert_eq!(cell.meta, ["PDF document", "application/pdf"]);
    }

    #[test]
    fn media_without_a_thumbnail_still_has_metadata_and_open() {
        let cell = preview_content(
            "song.mp3",
            &Body::Media {
                kind: MediaKind::Audio,
                thumbnail: None,
            },
        );
        assert!(cell.image.is_none() && cell.can_open);
        assert_eq!(cell.meta[0], "Audio");
        assert_eq!(cell.meta[1], "audio/mpeg");
    }

    #[test]
    fn an_image_is_decoded_for_the_window_and_a_bad_one_says_so() {
        let dir = fixtures();
        let good = preview_content(
            "p.png",
            &Body::Image(thumbnail_bytes(dir.path(), "photo.png")),
        );
        assert!(good.image.is_some() && good.text.is_empty());
        let bad = preview_content("p.png", &Body::Image(vec![1, 2, 3]));
        assert!(bad.image.is_none());
        assert_eq!(bad.text, "This image cannot be shown");
    }

    #[test]
    fn nothing_to_show_for_a_folder() {
        let cell = preview_content("d", &Body::None);
        assert!(cell.text.is_empty() && cell.image.is_none() && !cell.can_open);
    }
}

mod latest {
    use locate64_gui::latest::Latest;
    use std::sync::mpsc;
    use std::time::Duration;

    const WAIT: Duration = Duration::from_secs(5);

    #[test]
    fn only_the_newest_of_a_burst_of_jobs_runs() {
        let (done_tx, done) = mpsc::channel();
        let latest = Latest::spawn(Duration::from_millis(60), move |job: u32, _| {
            done_tx.send(job).unwrap();
        });
        for job in 1..=5 {
            latest.submit(job);
        }
        assert_eq!(done.recv_timeout(WAIT), Ok(5));
        // Nothing else of the burst runs after it: the next job to run is the
        // next one submitted.
        latest.submit(6);
        assert_eq!(done.recv_timeout(WAIT), Ok(6));
    }

    #[test]
    fn a_running_job_learns_it_is_stale_after_a_submit_or_a_clear() {
        let (started_tx, started) = mpsc::channel();
        let (go_tx, go) = mpsc::channel::<()>();
        let (result_tx, result) = mpsc::channel();
        let go = std::sync::Mutex::new(go);
        let latest = Latest::spawn(Duration::from_millis(10), move |job: u32, current| {
            let before = current();
            started_tx.send(job).unwrap();
            go.lock().unwrap().recv_timeout(WAIT).unwrap();
            result_tx.send((job, before, current())).unwrap();
        });
        latest.submit(1);
        assert_eq!(started.recv_timeout(WAIT), Ok(1));
        latest.clear();
        go_tx.send(()).unwrap();
        assert_eq!(result.recv_timeout(WAIT), Ok((1, true, false)));
        latest.submit(2);
        assert_eq!(started.recv_timeout(WAIT), Ok(2));
        latest.submit(3);
        go_tx.send(()).unwrap();
        assert_eq!(result.recv_timeout(WAIT), Ok((2, true, false)));
        go_tx.send(()).unwrap();
        assert_eq!(started.recv_timeout(WAIT), Ok(3));
        assert_eq!(result.recv_timeout(WAIT), Ok((3, true, true)));
    }
}

/// The real in-process Server over the same fixture files: a Server Hit and
/// a local Hit of the same file preview identically.
mod end_to_end {
    use super::*;
    use locate64_core::{Entry, IndexBuilder};
    use locate64_gui::server::HttpTransport;
    use locate64_server::{
        Effect, Permission, Seed, SeedDatabase, SeedRoot, SeedRule, SeedUser, Server, ServerOptions,
    };

    struct World {
        _runtime: tokio::runtime::Runtime,
        _server: locate64_server::RunningServer,
        _state: tempfile::TempDir,
        dir: tempfile::TempDir,
        base: String,
        token: String,
        transport: HttpTransport,
    }

    fn entry(path: &str, dir: bool) -> Entry {
        Entry {
            published_path: path.into(),
            kind: if dir { EntryKind::Dir } else { EntryKind::File },
            size: 1,
            mtime: 1,
            btime: None,
            flags: Default::default(),
        }
    }

    fn world() -> World {
        let dir = fixtures();
        let state = tempfile::tempdir().unwrap();
        let mut builder = IndexBuilder::new();
        builder.add(entry("/pub", true));
        for name in [
            "notes.txt",
            "old.txt",
            "blob.dat",
            "bundle.tar",
            "photo.png",
        ] {
            builder.add(entry(&format!("/pub/{name}"), false));
        }
        let index = state.path().join("main.l64");
        std::fs::write(&index, builder.build().unwrap()).unwrap();
        let seed = Seed {
            admin_password: Some("pw".into()),
            databases: vec![SeedDatabase {
                name: "main".into(),
                index_source: Some(index),
                roots: vec![SeedRoot {
                    scan_path: dir.path().to_path_buf(),
                    published_path: "/pub".into(),
                    exclude: vec![],
                    global_exclude: true,
                }],
                ..SeedDatabase::default()
            }],
            users: vec![SeedUser {
                name: "reader".into(),
                password: Some("reader-pw".into()),
                disabled: None,
                rules: Some(vec![SeedRule {
                    database: "main".into(),
                    path: None,
                    effect: Effect::Allow,
                    permission: Permission::Content,
                }]),
            }],
            ..Seed::default()
        };
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let server = runtime
            .block_on(Server::start(ServerOptions::new(
                state.path().to_path_buf(),
                seed,
            )))
            .unwrap();
        let base = format!("http://{}", server.addr());
        let token = crate::support::sign_in_token(&base, "reader", "reader-pw");
        World {
            token,
            _runtime: runtime,
            _server: server,
            _state: state,
            dir,
            base,
            transport: HttpTransport::new(),
        }
    }

    fn pair(w: &World, name: &str) -> (Body, Body) {
        let mut remote = server_hit(w.dir.path(), name);
        remote.published_path = format!("/pub/{name}");
        let content = ServerContent::new(&w.transport, &w.base, &w.token, "main");
        let limits = Limits::default();
        (
            body_of(&remote, Some(&content), &limits, &no_thumbnail),
            body_of(&local(w.dir.path(), name), None, &limits, &no_thumbnail),
        )
    }

    #[test]
    fn text_archive_image_and_binary_preview_the_same_from_the_server_and_from_disk() {
        let w = world();
        for name in [
            "notes.txt",
            "old.txt",
            "blob.dat",
            "bundle.tar",
            "photo.png",
        ] {
            let (remote, on_disk) = pair(&w, name);
            assert_eq!(remote, on_disk, "{name}");
            assert!(
                !matches!(remote, Body::Notice(Notice::Unavailable)),
                "{name}: {remote:?}"
            );
        }
    }

    #[test]
    fn the_server_bodies_are_the_expected_ones_not_just_equal_failures() {
        let w = world();
        assert!(matches!(pair(&w, "notes.txt").0, Body::Text { .. }));
        assert!(matches!(pair(&w, "bundle.tar").0, Body::Archive { .. }));
        assert!(matches!(pair(&w, "photo.png").0, Body::Image(_)));
        assert_eq!(pair(&w, "blob.dat").0, Body::Notice(Notice::Binary));
    }
}

mod latest_drop {
    use locate64_gui::latest::Latest;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn dropping_it_ends_the_worker_and_skips_a_job_still_debouncing() {
        let (ran_tx, ran) = mpsc::channel::<u32>();
        let (debouncing_tx, debouncing) = mpsc::channel::<()>();
        let latest = Latest::spawn_observing(
            Duration::from_secs(30),
            move || {
                let _ = debouncing_tx.send(());
            },
            move |job: u32, _| {
                ran_tx.send(job).unwrap();
            },
        );
        latest.submit(1);
        // The worker holds the job and is about to wait out its debounce.
        debouncing.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(latest);
        // the worker ended (its closure, and the sender in it, is gone) without running the job
        assert_eq!(
            ran.recv_timeout(Duration::from_secs(5)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        );
    }
}
