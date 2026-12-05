//! Which tiles ask for thumbnails and how the answers find their tile
//! (content-access/14), with a fake in place of the thumbnail Executor.

use crate::support::until;
use locate64_core::WireHit;
use locate64_core::search_window::{
    Platform, Row, SearchWindow, SearchWindowEvent as Ev, Source, SourceId,
};
use locate64_gui::preview::Target;
use locate64_gui::server::TransportError;
use locate64_gui::server::{
    BytesResponse, Request as ServerRequest, Response, ServerContent, Transport,
};
use locate64_gui::tile_thumbs::{
    Answer, Made, TileJob, TileKey, TileStore, TileThumbnails, make_tile, tile_jobs,
};
use serde_json::{Value, json};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn wire(path: &str, kind: &str) -> WireHit {
    serde_json::from_value(json!({
        "database": "media", "path": path, "type": kind,
        "flags": {"hidden": false, "system": false, "readonly": false, "symlink": false},
        "size": if kind == "file" { json!(5) } else { Value::Null },
        "folder_size": null, "entry_count": null,
        "mtime": 1_700_000_000, "btime": null,
        "name_match_ranges": [], "path_match_ranges": [],
        "folded_name": null, "rank_class": "substring"
    }))
    .unwrap()
}

/// Rows of the given Hits; `remapped` ones have a local path (a Remap rule applied).
fn rows(hits: &[(&str, &str, bool)]) -> Vec<Row> {
    let mut w = SearchWindow::new(
        vec![Source::server("media@srv", "http://srv.test", "media")],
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
        hits: hits.iter().map(|h| wire(h.0, h.1).into()).collect(),
        total: hits.len() as u64,
        capped: false,
    });
    w.send(Ev::ServerSearchFinished {
        generation: 1,
        source: SourceId::new("media@srv"),
    });
    let mut rows: Vec<Row> = w.view().rows.to_vec();
    for row in rows.iter_mut() {
        row.remapped = hits.iter().any(|h| h.2 && h.0 == row.hit.published_path());
    }
    rows.sort_by(|a, b| a.hit.published_path().cmp(b.hit.published_path()));
    rows
}

fn png_bytes() -> Vec<u8> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, 4, 4);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header()
        .unwrap()
        .write_image_data(&[9u8; 4 * 4 * 3])
        .unwrap();
    out
}

fn paths(jobs: &[TileJob]) -> Vec<&str> {
    jobs.iter()
        .map(|j| j.id.hit.published_path.as_str())
        .collect()
}

fn none_known(_: &TileKey) -> bool {
    false
}

#[test]
fn only_files_that_can_have_a_thumbnail_in_view_and_not_yet_answered_are_asked_for() {
    // sorted: a, b.txt, c, d, dir, e, f.jpg
    let rows = rows(&[
        ("/m/a.jpg", "file", true),
        ("/m/b.txt", "file", false), // a Server Hit no Remap rule matches, not a picture
        ("/m/c.jpg", "file", true),
        ("/m/d.jpg", "file", true),
        ("/m/dir", "dir", true),
        ("/m/e.jpg", "file", true),
        ("/m/f.jpg", "file", false), // asked of the Server
    ]);
    let jobs = tile_jobs(&rows, 0..5, 128, &none_known);
    assert_eq!(paths(&jobs), ["/m/a.jpg", "/m/c.jpg", "/m/d.jpg"]);
    assert!(jobs.iter().all(|j| j.bucket == 128));
    // scrolled on: the tiles of the new range only
    let jobs = tile_jobs(&rows, 3..7, 128, &none_known);
    assert_eq!(paths(&jobs), ["/m/d.jpg", "/m/e.jpg", "/m/f.jpg"]);
    // answered ones (a thumbnail, or a refusal) are not asked again
    let known = |k: &TileKey| k.hit.published_path == "/m/d.jpg";
    let jobs = tile_jobs(&rows, 3..7, 128, &known);
    assert_eq!(paths(&jobs), ["/m/e.jpg", "/m/f.jpg"]);
    // a range past the end asks for nothing
    assert!(tile_jobs(&rows, 9..12, 128, &none_known).is_empty());
}

#[test]
fn an_answer_names_its_tile_and_a_refusal_is_an_answer_without_pixels() {
    let rows = rows(&[("/m/a.jpg", "file", true), ("/m/b.jpg", "file", true)]);
    let (tx, rx) = mpsc::channel();
    let png = png_bytes();
    let thumbs = TileThumbnails::spawn(
        Duration::ZERO,
        move |job, _| {
            if job.target.name == "a.jpg" {
                Made::Image(png.clone())
            } else {
                Made::NoThumbnail
            }
        },
        move |result| tx.send(result).unwrap(),
    );
    thumbs.want(tile_jobs(&rows, 0..2, 256, &none_known));
    let got = Arc::new(Mutex::new(Vec::new()));
    let sink = got.clone();
    let rx = Mutex::new(rx);
    until("both tiles answered", || {
        while let Ok(r) = rx.lock().unwrap().try_recv() {
            sink.lock().unwrap().push(r);
        }
        got.lock().unwrap().len() == 2
    });
    let got = got.lock().unwrap();
    let a = got
        .iter()
        .find(|r| r.key.hit.published_path == "/m/a.jpg")
        .unwrap();
    let b = got
        .iter()
        .find(|r| r.key.hit.published_path == "/m/b.jpg")
        .unwrap();
    assert_eq!((a.bucket, b.bucket), (256, 256));
    let Answer::Image(pixels) = &a.answer else {
        panic!("a.jpg has a thumbnail")
    };
    assert_eq!((pixels.width, pixels.height), (4, 4));
    assert!(
        matches!(b.answer, Answer::NoThumbnail),
        "b.jpg keeps its icon"
    );
}

#[test]
fn tiles_scrolled_out_of_view_are_not_started() {
    let rows = rows(&[
        ("/m/a.jpg", "file", true),
        ("/m/b.jpg", "file", true),
        ("/m/c.jpg", "file", true),
    ]);
    let (started_tx, started) = mpsc::channel();
    let (release, released) = mpsc::channel::<()>();
    let released = Mutex::new(released);
    let (done_tx, done) = mpsc::channel();
    let thumbs = TileThumbnails::spawn(
        Duration::ZERO,
        move |job, _| {
            started_tx.send(job.target.name.clone()).unwrap();
            if job.target.name == "a.jpg" {
                released.lock().unwrap().recv().unwrap();
            }
            Made::NoThumbnail
        },
        move |r| done_tx.send(r.key.hit.published_path).unwrap(),
    );
    thumbs.want(tile_jobs(&rows, 0..3, 128, &none_known));
    // a.jpg is running; b.jpg scrolls away, only c.jpg stays in view
    assert_eq!(
        started.recv_timeout(Duration::from_secs(10)).unwrap(),
        "a.jpg"
    );
    thumbs.want(tile_jobs(&rows, 2..3, 128, &none_known));
    release.send(()).unwrap();
    // the running one finishes, then c.jpg
    assert_eq!(
        done.recv_timeout(Duration::from_secs(10)).unwrap(),
        "/m/a.jpg"
    );
    assert_eq!(
        done.recv_timeout(Duration::from_secs(10)).unwrap(),
        "/m/c.jpg"
    );
    // every start was reported before its answer: b.jpg never started
    assert_eq!(started.try_iter().collect::<Vec<_>>(), ["c.jpg"]);
}

#[test]
fn the_list_given_last_is_not_given_again() {
    let rows = rows(&[("/m/a.jpg", "file", true), ("/m/b.jpg", "file", true)]);
    let (started_tx, started) = mpsc::channel();
    let thumbs = TileThumbnails::spawn(
        Duration::ZERO,
        move |job, _| {
            started_tx.send(job.target.name.clone()).unwrap();
            Made::NoThumbnail
        },
        |_| {},
    );
    let jobs = tile_jobs(&rows, 0..2, 128, &none_known);
    thumbs.want(jobs.clone());
    let mut names = Vec::new();
    until("both Hits were made", || {
        names.extend(started.try_iter());
        names.len() >= 2
    });
    // the same list again does nothing; a sentinel list after it is made
    thumbs.want(jobs);
    thumbs.want(tile_jobs(&rows, 0..1, 256, &none_known));
    until("the sentinel was made", || {
        names.extend(started.try_iter());
        names.len() >= 3
    });
    assert_eq!(names, ["a.jpg", "b.jpg", "a.jpg"]);
}

fn key(rows: &[Row], i: usize) -> TileKey {
    TileKey::of(&rows[i])
}

#[test]
fn a_stored_thumbnail_shows_on_its_own_hit_and_a_refusal_keeps_the_icon() {
    let rows = rows(&[
        ("/m/a.jpg", "file", true),
        ("/m/b.jpg", "file", true),
        ("/m/c.jpg", "file", true),
    ]);
    let mut store = TileStore::new(1 << 20, 100);
    store.set_bucket(128);
    assert!(store.insert(key(&rows, 0), 128, Some(7u32), 16));
    assert!(store.insert(key(&rows, 1), 128, None, 0));
    assert_eq!(store.get(&key(&rows, 0)), Some(&7));
    // refused: answered, but no image, so the tile keeps its icon
    assert!(store.contains(&key(&rows, 1)));
    assert_eq!(store.get(&key(&rows, 1)), None);
    // not answered yet
    assert!(!store.contains(&key(&rows, 2)));
    assert_eq!(store.get(&key(&rows, 2)), None);
}

#[test]
fn a_hit_with_another_mtime_or_size_is_another_thumbnail() {
    let rows = rows(&[("/m/a.jpg", "file", true)]);
    let mut store: TileStore<u32> = TileStore::new(1 << 20, 100);
    store.set_bucket(128);
    store.insert(key(&rows, 0), 128, None, 0);
    let mut edited = key(&rows, 0);
    edited.mtime += 1;
    assert!(!store.contains(&edited));
    let mut grown = key(&rows, 0);
    grown.size = Some(99);
    assert!(!store.contains(&grown));
}

#[test]
fn answers_for_another_size_are_dropped_and_a_size_change_forgets_the_old() {
    let rows = rows(&[("/m/a.jpg", "file", true)]);
    let mut store = TileStore::new(1 << 20, 100);
    store.set_bucket(128);
    assert!(!store.insert(key(&rows, 0), 256, Some(1u32), 16));
    assert!(!store.contains(&key(&rows, 0)));
    assert!(store.insert(key(&rows, 0), 128, Some(1), 16));
    store.set_bucket(256);
    assert!(!store.contains(&key(&rows, 0)));
}

#[test]
fn the_least_recently_used_answers_go_first_when_the_bytes_run_out() {
    let rows = rows(&[
        ("/m/a.jpg", "file", true),
        ("/m/b.jpg", "file", true),
        ("/m/c.jpg", "file", true),
    ]);
    let mut store = TileStore::new(100, 100);
    store.set_bucket(128);
    store.insert(key(&rows, 0), 128, Some(0u32), 40);
    store.insert(key(&rows, 1), 128, Some(1), 40);
    // a.jpg is on screen: used again
    assert_eq!(store.get(&key(&rows, 0)), Some(&0));
    store.insert(key(&rows, 2), 128, Some(2), 40);
    assert!(store.contains(&key(&rows, 0)), "the used one stays");
    assert!(!store.contains(&key(&rows, 1)), "the unused one goes");
    assert!(store.contains(&key(&rows, 2)));
}

/// A Server that answers `thumbnail` requests as scripted.
struct FakeServer {
    answer: Result<(u16, Vec<u8>), TransportError>,
    asked: Mutex<Vec<String>>,
}

impl FakeServer {
    fn new(answer: Result<(u16, Vec<u8>), TransportError>) -> Self {
        FakeServer {
            answer,
            asked: Mutex::default(),
        }
    }
}

impl Transport for FakeServer {
    fn send(&self, _: &ServerRequest) -> Result<Response, TransportError> {
        Err("not used".into())
    }
    fn send_bytes(&self, request: &ServerRequest) -> Result<BytesResponse, TransportError> {
        self.asked.lock().unwrap().push(request.url.clone());
        self.answer.clone().map(|(status, body)| BytesResponse {
            status,
            etag: None,
            retry_after: None,
            body,
        })
    }
}

fn server_job(path: &str, remapped: bool) -> TileJob {
    let rows = rows(&[(path, "file", remapped)]);
    tile_jobs(&rows, 0..1, 128, &none_known).remove(0)
}

fn local_file(bytes: &'static [u8]) -> impl Fn(&Target, u32) -> Option<Vec<u8>> {
    move |_, _| Some(bytes.to_vec())
}

fn no_local(_: &Target, _: u32) -> Option<Vec<u8>> {
    None
}

#[test]
fn a_server_answer_wins_over_the_remapped_file() {
    let job = server_job("/m/a.jpg", true);
    assert!(job.ask_server);
    let fake = FakeServer::new(Ok((200, b"from server".to_vec())));
    let server = ServerContent::new(&fake, "http://srv.test", "tok", "media");
    let made = make_tile(&job, Some(&server), false, &local_file(b"from file"));
    assert_eq!(made, Made::Image(b"from server".to_vec()));
}

#[test]
fn a_refusal_falls_back_to_the_remapped_file_and_without_one_keeps_the_icon() {
    let fake = FakeServer::new(Ok((403, Vec::new())));
    let server = ServerContent::new(&fake, "http://srv.test", "tok", "media");
    let remapped = server_job("/m/a.jpg", true);
    assert_eq!(
        make_tile(&remapped, Some(&server), false, &local_file(b"from file")),
        Made::Image(b"from file".to_vec())
    );
    let unmapped = server_job("/m/a.jpg", false);
    assert_eq!(
        make_tile(&unmapped, Some(&server), false, &no_local),
        Made::NoThumbnail
    );
}

#[test]
fn an_unreachable_server_is_not_a_final_answer_unless_the_file_has_one() {
    let fake = FakeServer::new(Err("timed out".into()));
    let server = ServerContent::new(&fake, "http://srv.test", "tok", "media");
    let job = server_job("/m/a.jpg", true);
    assert_eq!(
        make_tile(&job, Some(&server), false, &no_local),
        Made::Unreachable
    );
    assert_eq!(
        make_tile(&job, Some(&server), false, &local_file(b"from file")),
        Made::ImageServerDown(b"from file".to_vec())
    );
    // a Server known to be down is not asked again
    let asked = fake.asked.lock().unwrap().len();
    assert_eq!(
        make_tile(&job, Some(&server), true, &no_local),
        Made::Unreachable
    );
    assert_eq!(fake.asked.lock().unwrap().len(), asked);
}

/// A `local` that counts the Hit's file reads.
fn counting_local(reads: &std::cell::Cell<u32>) -> impl Fn(&Target, u32) -> Option<Vec<u8>> {
    move |_, _| {
        reads.set(reads.get() + 1);
        Some(b"from file".to_vec())
    }
}

#[test]
fn a_remapped_hit_whose_server_grants_content_but_has_no_thumbnail_keeps_its_icon_unread() {
    let fake = FakeServer::new(Ok((204, Vec::new())));
    let server = ServerContent::new(&fake, "http://srv.test", "tok", "media");
    let job = server_job("/m/a.jpg", true);
    let reads = std::cell::Cell::new(0);
    assert_eq!(
        make_tile(&job, Some(&server), false, &counting_local(&reads)),
        Made::NoThumbnail
    );
    assert_eq!(reads.get(), 0, "the local file is not read");
}

#[test]
fn a_remapped_hit_whose_server_refuses_reads_its_file_once() {
    let fake = FakeServer::new(Ok((403, Vec::new())));
    let server = ServerContent::new(&fake, "http://srv.test", "tok", "media");
    let job = server_job("/m/a.jpg", true);
    let reads = std::cell::Cell::new(0);
    assert_eq!(
        make_tile(&job, Some(&server), false, &counting_local(&reads)),
        Made::Image(b"from file".to_vec())
    );
    assert_eq!(reads.get(), 1);
}

#[test]
fn a_remapped_hit_whose_server_is_unreachable_reads_its_file_once() {
    let fake = FakeServer::new(Err("timed out".into()));
    let server = ServerContent::new(&fake, "http://srv.test", "tok", "media");
    let job = server_job("/m/a.jpg", true);
    let reads = std::cell::Cell::new(0);
    assert_eq!(
        make_tile(&job, Some(&server), false, &counting_local(&reads)),
        Made::ImageServerDown(b"from file".to_vec())
    );
    assert_eq!(reads.get(), 1);
}

#[test]
fn a_server_error_is_retried_and_a_remapped_hit_reads_its_file() {
    for status in [500, 429] {
        let fake = FakeServer::new(Ok((status, Vec::new())));
        let server = ServerContent::new(&fake, "http://srv.test", "tok", "media");
        let remapped = server_job("/m/a.jpg", true);
        let reads = std::cell::Cell::new(0);
        assert_eq!(
            make_tile(&remapped, Some(&server), false, &counting_local(&reads)),
            Made::ImageServerDown(b"from file".to_vec()),
            "{status}"
        );
        assert_eq!(reads.get(), 1);
        let unmapped = server_job("/m/a.jpg", false);
        assert_eq!(
            make_tile(&unmapped, Some(&server), false, &no_local),
            Made::Unreachable,
            "{status}"
        );
    }
}

#[test]
fn a_404_is_final_and_never_marks_the_server_down() {
    let fake = FakeServer::new(Ok((404, Vec::new())));
    let server = ServerContent::new(&fake, "http://srv.test", "tok", "media");
    let unmapped = server_job("/m/a.jpg", false);
    assert_eq!(
        make_tile(&unmapped, Some(&server), false, &no_local),
        Made::NoThumbnail
    );
    let remapped = server_job("/m/a.jpg", true);
    let reads = std::cell::Cell::new(0);
    assert_eq!(
        make_tile(&remapped, Some(&server), false, &counting_local(&reads)),
        Made::Image(b"from file".to_vec())
    );
    assert_eq!(reads.get(), 1);
}

/// A Server that answers by path: `/m/a.jpg` is 404, anything else a picture.
struct ByPath(Vec<u8>);

impl Transport for ByPath {
    fn send(&self, _: &ServerRequest) -> Result<Response, TransportError> {
        Err("not used".into())
    }
    fn send_bytes(&self, request: &ServerRequest) -> Result<BytesResponse, TransportError> {
        let (status, body) = if request.url.contains("a.jpg") {
            (404, Vec::new())
        } else {
            (200, self.0.clone())
        };
        Ok(BytesResponse {
            status,
            etag: None,
            retry_after: None,
            body,
        })
    }
}

#[test]
fn a_404_tile_does_not_stop_a_later_tile_of_the_same_server_from_being_asked() {
    let rows = rows(&[("/m/a.jpg", "file", false), ("/m/b.jpg", "file", false)]);
    let transport = Arc::new(ByPath(png_bytes()));
    let (tx, rx) = mpsc::channel();
    let thumbs = TileThumbnails::spawn(
        Duration::ZERO,
        move |job, server_down| {
            let server = ServerContent::new(&*transport, "http://srv.test", "tok", "media");
            make_tile(job, Some(&server), server_down, &no_local)
        },
        move |result| tx.send(result).unwrap(),
    );
    thumbs.want(tile_jobs(&rows, 0..2, 128, &none_known));
    let rx = Mutex::new(rx);
    let mut got = Vec::new();
    until("both tiles answered", || {
        got.extend(rx.lock().unwrap().try_iter());
        got.len() == 2
    });
    assert!(matches!(got[0].answer, Answer::NoThumbnail));
    assert!(matches!(got[1].answer, Answer::Image(_)));
}

#[test]
fn a_failed_server_is_not_asked_again_for_the_rest_of_the_list_though_files_answer() {
    for answer in [
        Ok((500, Vec::new())),
        Err(TransportError::from("timed out")),
    ] {
        let rows = rows(&[("/m/a.jpg", "file", true), ("/m/b.jpg", "file", true)]);
        let fake = Arc::new(FakeServer::new(answer));
        let seen = fake.clone();
        let png = png_bytes();
        let (tx, rx) = mpsc::channel();
        let thumbs = TileThumbnails::spawn(
            Duration::ZERO,
            move |job, server_down| {
                let server = ServerContent::new(&*fake, "http://srv.test", "tok", "media");
                make_tile(job, Some(&server), server_down, &local_file_of(&png))
            },
            move |result| tx.send(result).unwrap(),
        );
        thumbs.want(tile_jobs(&rows, 0..2, 128, &none_known));
        let mut got = Vec::new();
        until("both tiles answered", || {
            got.extend(rx.try_iter());
            got.len() == 2
        });
        assert!(got.iter().all(|r| matches!(r.answer, Answer::Image(_))));
        assert_eq!(
            seen.asked.lock().unwrap().len(),
            1,
            "only the first is asked"
        );
    }
}

fn local_file_of(bytes: &[u8]) -> impl Fn(&Target, u32) -> Option<Vec<u8>> + '_ {
    move |_, _| Some(bytes.to_vec())
}

#[test]
fn an_answer_too_large_to_take_is_a_grant_with_nothing_to_show() {
    let fake = FakeServer::new(Err(TransportError::TooLarge));
    let server = ServerContent::new(&fake, "http://srv.test", "tok", "media");
    let job = server_job("/m/a.jpg", true);
    let reads = std::cell::Cell::new(0);
    assert_eq!(
        make_tile(&job, Some(&server), false, &counting_local(&reads)),
        Made::NoThumbnail
    );
    assert_eq!(reads.get(), 0, "the Server served it: no local read");
}

#[test]
fn only_pictures_videos_and_pdfs_are_asked_of_the_server_remapped_or_not() {
    let rows = rows(&[
        ("/m/a.txt", "file", true),
        ("/m/b.mp4", "file", true),
        ("/m/c.zip", "file", false),
        ("/m/d.pdf", "file", false),
    ]);
    let jobs = tile_jobs(&rows, 0..4, 128, &none_known);
    let flags: Vec<_> = jobs
        .iter()
        .map(|j| (j.id.hit.published_path.as_str(), j.ask_server))
        .collect();
    // c.zip: no file and not askable, so no job at all
    assert_eq!(
        flags,
        [("/m/a.txt", false), ("/m/b.mp4", true), ("/m/d.pdf", true)]
    );
}

#[test]
fn after_an_unreachable_server_its_other_jobs_skip_it_and_the_list_is_given_again() {
    let rows = rows(&[
        ("/m/a.jpg", "file", false),
        ("/m/b.jpg", "file", false),
        ("/m/c.jpg", "file", false),
    ]);
    let (seen_tx, seen) = mpsc::channel();
    let (done_tx, done) = mpsc::channel();
    let thumbs = TileThumbnails::spawn(
        Duration::ZERO,
        move |job, down| {
            seen_tx.send((job.target.name.clone(), down)).unwrap();
            Made::Unreachable
        },
        move |r| {
            done_tx
                .send(matches!(r.answer, Answer::Unreachable))
                .unwrap()
        },
    );
    let jobs = tile_jobs(&rows, 0..3, 128, &none_known);
    thumbs.want(jobs.clone());
    for _ in 0..3 {
        assert!(done.recv_timeout(Duration::from_secs(10)).unwrap());
    }
    assert_eq!(
        seen.try_iter().collect::<Vec<_>>(),
        [
            ("a.jpg".to_string(), false),
            ("b.jpg".to_string(), true),
            ("c.jpg".to_string(), true)
        ]
    );
    // nothing was answered for good, so the same list is made again
    thumbs.want(jobs);
    assert_eq!(
        seen.recv_timeout(Duration::from_secs(10)).unwrap().0,
        "a.jpg"
    );
}
