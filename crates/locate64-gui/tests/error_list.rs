//! The Error list window's glue: the row windows it asks the model for, and
//! how it loads a list.

use locate64_core::{ErrorList, ErrorListModel, ErrorRowKind, PathError};
use locate64_gui::error_list_view::{ErrorRows, ListKey, RowsModel, count_label, split_label};
use slint::Model;

fn error(path: impl Into<String>, message: &str) -> PathError {
    PathError {
        path: path.into(),
        message: message.into(),
    }
}

/// One message, 200 folders of 5 errors each below `/r`: the group (open, as
/// the only one), `/r` (closed), and 200 folder rows once that is opened.
fn folders() -> ErrorList {
    let errors = (0..200)
        .flat_map(|d| (0..5).map(move |f| error(format!("/r/d{d:03}/f{f}"), "denied")))
        .collect();
    ErrorList {
        index_version: 1,
        errors,
    }
}

fn rows() -> ErrorRows {
    ErrorRows::new(ErrorListModel::new(folders()))
}

fn label(rows: &ErrorRows, at: usize) -> String {
    rows.row(at).unwrap().label
}

#[test]
fn a_row_is_served_from_a_small_window_around_it() {
    let mut r = rows();
    assert!(r.toggle(1));
    assert_eq!(r.len(), 202);
    assert_eq!(label(&r, 2), "d000");
    let first = r.held();
    assert!(first.contains(&2) && first.len() <= 64, "{first:?}");
    // its neighbours, on both sides, need no other window
    assert_eq!(label(&r, 3), "d001");
    assert_eq!(label(&r, 1), "/r");
    assert_eq!(r.held(), first);
    // a jump does
    assert_eq!(label(&r, 201), "d199");
    let last = r.held();
    assert!(last.contains(&201) && last.len() <= 64, "{last:?}");
    assert!(!last.contains(&100));
    assert_eq!(r.row(202), None);
}

#[test]
fn opening_and_closing_a_row_replaces_the_held_window() {
    let mut r = rows();
    assert_eq!(r.len(), 2);
    assert_eq!(r.row(1).map(|row| row.open), Some(false));
    assert!(r.toggle(1));
    assert_eq!(r.row(1).map(|row| row.open), Some(true));
    assert_eq!(label(&r, 2), "d000");
    assert!(r.toggle(1));
    assert_eq!((r.len(), r.row(2)), (2, None));
    // a row that is not there opens nothing
    assert!(!r.toggle(2));
}

#[test]
fn a_filter_regroups_the_rows_and_counts_what_it_keeps() {
    let mut r = rows();
    assert_eq!(r.error_count(), 1000);
    let _ = r.row(0);
    assert!(r.set_filter("D007"));
    assert_eq!(r.error_count(), 5);
    assert_eq!(label(&r, 1), "/r/d007");
    assert_eq!(r.copy_all().lines().count(), 5);
    // the same filter again changes nothing
    assert!(!r.set_filter("d007"));
    assert!(r.set_filter("no such path"));
    assert_eq!((r.len(), r.error_count()), (0, 0));
}

#[test]
fn the_slint_model_maps_the_rows_it_is_asked_for() {
    let model = RowsModel::new(|row| format!("{} {}", row.count, row.label));
    assert_eq!(model.row_count(), 0);
    model.set(rows());
    assert_eq!(model.row_count(), 2);
    assert_eq!(model.row_data(1).as_deref(), Some("1000 /r"));
    assert!(model.change(|r| r.toggle(1)));
    assert_eq!(model.row_count(), 202);
    assert_eq!(model.row_data(2).as_deref(), Some("5 d000"));
    model.clear();
    assert_eq!((model.row_count(), model.row_data(0)), (0, None));
}

#[test]
fn the_keyboard_moves_the_current_row_and_opens_and_closes() {
    let mut r = rows();
    let mut current = None;
    let mut press = |r: &mut ErrorRows, key| {
        let outcome = r.key(current, key, 10);
        current = outcome.current;
        (current, outcome.changed)
    };
    // nothing is current until a key asks for it
    assert_eq!(press(&mut r, ListKey::Down), (Some(0), false));
    assert_eq!(press(&mut r, ListKey::Up), (Some(0), false));
    assert_eq!(press(&mut r, ListKey::Down), (Some(1), false));
    assert_eq!(press(&mut r, ListKey::Down), (Some(1), false));
    // Right opens `/r`, then goes into it
    assert_eq!(press(&mut r, ListKey::Right), (Some(1), true));
    assert_eq!(press(&mut r, ListKey::Right), (Some(2), false));
    assert_eq!(press(&mut r, ListKey::PageDown), (Some(12), false));
    assert_eq!(press(&mut r, ListKey::PageUp), (Some(2), false));
    assert_eq!(press(&mut r, ListKey::End), (Some(201), false));
    // Left on a closed row goes to its parent, then closes that
    assert_eq!(press(&mut r, ListKey::Left), (Some(1), false));
    assert_eq!(press(&mut r, ListKey::Left), (Some(1), true));
    assert_eq!(r.len(), 2);
    assert_eq!(press(&mut r, ListKey::Home), (Some(0), false));
    // Enter and Space toggle
    assert_eq!(press(&mut r, ListKey::Toggle), (Some(0), true));
    assert_eq!(r.len(), 1);
}

#[test]
fn a_path_row_neither_opens_nor_closes() {
    let mut r = ErrorRows::new(ErrorListModel::new(ErrorList {
        index_version: 1,
        errors: vec![error("/a", "denied")],
    }));
    assert_eq!(r.row(1).map(|row| row.kind), Some(ErrorRowKind::Path));
    for key in [ListKey::Right, ListKey::Toggle] {
        let outcome = r.key(Some(1), key, 10);
        assert_eq!((outcome.current, outcome.changed), (Some(1), false));
    }
    // Left goes to the group it is in
    assert_eq!(r.key(Some(1), ListKey::Left, 10).current, Some(0));
}

#[test]
fn an_empty_list_has_no_current_row() {
    let mut r = rows();
    r.set_filter("nothing");
    for key in [ListKey::Down, ListKey::End, ListKey::Left, ListKey::Toggle] {
        assert_eq!(r.key(Some(3), key, 10).current, None);
    }
}

#[test]
fn a_long_label_is_split_so_that_its_end_stays_readable() {
    assert_eq!(split_label("d000"), ("d000".into(), String::new()));
    let (head, tail) = split_label("/home/x/.cache/thumbnails/large/failed/gnome");
    assert_eq!(head, "/home/x/.cache/thumbnails/large/failed");
    assert_eq!(tail, "/gnome");
    let (head, tail) = split_label(r"C:\Users\somebody\AppData\Local\Temp\a folder");
    assert_eq!((head.len() + tail.len(), tail.as_str()), (45, r"\a folder"));
    // a name longer than the row keeps its end
    let name = "\u{e4}".repeat(300);
    let label = format!("/r/{name}");
    let (head, tail) = split_label(&label);
    assert_eq!(format!("{head}{tail}"), label);
    assert_eq!(tail.chars().count(), 24);
}

#[test]
fn counts_are_written_with_thousands_separators() {
    assert_eq!(count_label(1), "1 error");
    assert_eq!(count_label(171_701), "171,701 errors");
    assert_eq!(count_label(0), "0 errors");
}

mod stored_lists {
    use super::loading::file;
    use crate::support::until;
    use locate64_core::settings_window::{
        FieldId, Platform, SettingsWindow, SettingsWindowEvent as Ev, UpdateResult,
    };
    use locate64_core::{ErrorListHeader, PathError};
    use locate64_core::{error_list_path, index_path};
    use locate64_gui::error_list_view::{ListScanner, Stored, StoredLists, watch_lists};
    use locate64_gui::error_list_view::{error_list_of_row, offer_error_lists};
    use locate64_gui::settings_rows::{RowRef, lines};
    use std::collections::{BTreeMap, HashSet};
    use std::path::Path;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, SystemTime};

    /// A list file of `count` errors (only the header is read), written
    /// `later` seconds after the others, so that its stamp surely differs.
    fn write(dir: &Path, database: &str, version: u64, count: u64, later: u64) {
        let path = error_list_path(dir, database);
        let header = format!("locate64-errors 1 {version} {count}\n");
        std::fs::write(&path, file(&header)).unwrap();
        stamp(&path, later);
    }

    fn stamp(path: &Path, later: u64) {
        let time = SystemTime::UNIX_EPOCH + Duration::from_secs(1_700_000_000 + later);
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    }

    /// The Databases a scan found a list of, with its count.
    fn counts(scan: BTreeMap<String, Stored>) -> BTreeMap<String, u64> {
        scan.into_iter()
            .filter_map(|(name, stored)| Some((name, stored.list?.error_count)))
            .collect()
    }

    fn lists(expected: &[(&str, u64)]) -> BTreeMap<String, u64> {
        expected.iter().map(|(n, c)| (n.to_string(), *c)).collect()
    }

    /// A report on "docs" alone, as a scan asked for by request `epoch`.
    fn report(epoch: u64, index: u64, list: Option<(u64, u64)>) -> StoredLists {
        let list = list.map(|(index_version, error_count)| ErrorListHeader {
            index_version,
            error_count,
        });
        let index = Some(index);
        StoredLists {
            epoch,
            databases: [("docs".to_string(), Stored { index, list })].into(),
        }
    }

    /// What the files in `dir` report.
    fn scanned(dir: &Path) -> StoredLists {
        StoredLists {
            epoch: 0,
            databases: ListScanner::new(dir.into()).scan(),
        }
    }

    /// An Index of `version` with no entries.
    fn index(dir: &Path, database: &str, version: u64) {
        let bytes = locate64_core::IndexBuilder::new()
            .version(version)
            .build()
            .unwrap();
        std::fs::write(index_path(dir, database), bytes).unwrap();
    }

    /// A window on a Database "docs" whose last Update, of Index `version`,
    /// this run saw with one error, or none.
    fn watched(version: u64, errors: usize) -> SettingsWindow {
        let doc = "[databases.docs]\n[[databases.docs.roots]]\nscan_path = \"/data/docs\"\n";
        let mut w = SettingsWindow::new(doc, Platform::default()).unwrap();
        w.send(Ev::LastUpdateReported {
            database: "docs".into(),
            result: UpdateResult {
                finished_at: 1_700_000_000,
                entries: 10,
                duration_ms: 1000,
                errors: vec![
                    PathError {
                        path: "/p".into(),
                        message: "denied".into(),
                    };
                    errors
                ],
                omitted_errors: 0,
                transform_id: None,
                index_version: Some(version),
            },
        });
        w
    }

    /// What the Update block shows: whether its summary, its lines, the link.
    fn shown(w: &SettingsWindow, stored: &StoredLists, requested: u64) -> (bool, String, bool) {
        shown_after(w, stored, requested, &mut HashSet::new())
    }

    /// The same, in a window that has dropped the lines of `left_behind`.
    fn shown_after(
        w: &SettingsWindow,
        stored: &StoredLists,
        requested: u64,
        left_behind: &mut HashSet<u64>,
    ) -> (bool, String, bool) {
        let view = w.view();
        let mut shown = lines(&view);
        offer_error_lists(&mut shown, &view, stored, requested, left_behind);
        let update = shown.into_iter().find_map(|(_, l)| l.update).unwrap();
        (
            !update.last.is_empty(),
            update.last_errors,
            update.show_errors,
        )
    }

    fn kept(link: bool) -> (bool, String, bool) {
        (true, "/p: denied".to_string(), link)
    }

    fn gone() -> (bool, String, bool) {
        (false, String::new(), false)
    }

    #[test]
    fn lines_of_an_update_the_index_has_left_behind_give_way_to_the_stored_list() {
        let dir = tempfile::tempdir().unwrap();
        let w = watched(7, 1);
        let now = |dir: &Path| shown(&w, &scanned(dir), 0);
        write(dir.path(), "docs", 7, 1, 0);
        assert_eq!(now(dir.path()), kept(true), "no Index to tell by");
        index(dir.path(), "docs", 7);
        assert_eq!(now(dir.path()), kept(true), "the same Update");
        index(dir.path(), "docs", 8);
        write(dir.path(), "docs", 8, 3, 1);
        assert_eq!(now(dir.path()), (false, "3 errors".to_string(), true));
        std::fs::remove_file(error_list_path(dir.path(), "docs")).unwrap();
        assert_eq!(now(dir.path()), gone(), "newer, without errors");
        std::fs::write(error_list_path(dir.path(), "docs"), b"not a list").unwrap();
        assert_eq!(now(dir.path()), gone(), "unreadable");
    }

    #[test]
    fn a_stored_count_is_only_that_of_the_update_on_screen() {
        // Update 8 ended clean; the report is still of the Index before
        let w = watched(8, 0);
        let old = report(0, 7, Some((7, 3)));
        assert_eq!(shown(&w, &old, 1), (true, String::new(), false));
    }

    #[test]
    fn watched_lines_stay_until_a_scan_asked_for_after_their_update_reports() {
        let w = watched(8, 1);
        // the scan of request 0 began before Update 8 ended
        let behind = report(0, 7, Some((7, 3)));
        assert_eq!(shown(&w, &behind, 1), kept(false));
        assert_eq!(shown(&w, &report(1, 8, Some((8, 1))), 1), kept(true));
        assert_eq!(shown(&w, &report(1, 9, None), 1), gone());
    }

    #[test]
    fn a_name_being_typed_does_not_hide_the_databases_files() {
        let mut w = watched(7, 1);
        let database = w.view().databases[0].id;
        w.send(Ev::FieldEdited {
            field: FieldId::DatabaseName(database),
            value: "docs2".into(),
        });
        assert_eq!(shown(&w, &report(0, 7, Some((7, 1))), 0), kept(true));
        assert_eq!(shown(&w, &report(0, 8, None), 0), gone());
        let view = w.view();
        let all = lines(&view);
        let at = all
            .iter()
            .position(|(r, _)| matches!(r, RowRef::UpdateTools(_)))
            .unwrap();
        assert_eq!(
            error_list_of_row(&view, &all, at),
            Some((None, "docs".into()))
        );
    }

    #[test]
    fn a_running_update_keeps_the_lines_of_the_one_before() {
        let mut w = watched(7, 1);
        let view = w.view();
        let start = lines(&view)
            .into_iter()
            .find_map(|(row, _)| row.update_now())
            .expect("Update now is offered");
        w.send(start);
        // the running Update has written its Index, and has not ended yet
        let (_, errors, _) = shown(&w, &report(0, 8, Some((8, 3))), 0);
        assert_eq!(errors, "/p: denied");
    }

    #[test]
    fn lines_once_left_behind_stay_gone() {
        let mut w = watched(7, 1);
        let mut left = HashSet::new();
        let newer = report(0, 8, None);
        assert_eq!(shown_after(&w, &newer, 0, &mut left), gone());
        // another Database's Update has ended, and the next scan is awaited
        assert_eq!(shown_after(&w, &newer, 1, &mut left), gone());
        // "Update now": the lines of Update 7 are not those of the running one
        let start = lines(&w.view())
            .into_iter()
            .find_map(|(row, _)| row.update_now())
            .expect("Update now is offered");
        w.send(start);
        assert_eq!(shown_after(&w, &newer, 0, &mut left), gone());
    }

    #[test]
    fn a_scan_reports_the_index_of_a_database_without_a_list() {
        let dir = tempfile::tempdir().unwrap();
        index(dir.path(), "docs", 7);
        let mut scanner = ListScanner::new(dir.path().into());
        let of = |scan: BTreeMap<String, Stored>| scan["docs"];
        let (first, list) = (Some(7), None);
        assert_eq!(of(scanner.scan()), Stored { index: first, list });
    }

    #[test]
    fn a_new_index_and_a_request_are_reported_even_when_no_list_changes() {
        let dir = tempfile::tempdir().unwrap();
        index(dir.path(), "docs", 7);
        let (ask, requests) = std::sync::mpsc::channel();
        let scans = std::cell::Cell::new(0);
        let seen = std::cell::RefCell::new(Vec::new());
        watch_lists(
            ListScanner::new(dir.path().into()),
            Duration::from_millis(200),
            || {
                match scans.replace(scans.get() + 1) {
                    1 => index(dir.path(), "docs", 8),
                    2 => ask.send(1).unwrap(),
                    _ => {}
                }
                scans.get() <= 4
            },
            requests,
            |lists| {
                seen.borrow_mut()
                    .push((lists.epoch, lists.databases["docs"].index))
            },
        );
        assert_eq!(*seen.borrow(), [(0, Some(7)), (0, Some(8)), (1, Some(8))]);
    }

    #[test]
    fn a_scan_finds_the_stored_lists_and_their_counts() {
        let dir = tempfile::tempdir().unwrap();
        let mut scanner = ListScanner::new(dir.path().into());
        assert_eq!(counts(scanner.scan()), lists(&[]));
        write(dir.path(), "docs", 7, 171_701, 0);
        write(dir.path(), "my.media", 7, 2, 0);
        std::fs::write(dir.path().join("broken.errors.zst"), b"text").unwrap();
        std::fs::write(dir.path().join("docs.lock"), b"").unwrap();
        assert_eq!(
            counts(scanner.scan()),
            lists(&[("docs", 171_701), ("my.media", 2)])
        );
        std::fs::remove_file(error_list_path(dir.path(), "docs")).unwrap();
        assert_eq!(counts(scanner.scan()), lists(&[("my.media", 2)]));
    }

    #[test]
    fn a_header_is_read_again_only_when_the_files_time_or_length_changed() {
        let dir = tempfile::tempdir().unwrap();
        let mut scanner = ListScanner::new(dir.path().into());
        write(dir.path(), "docs", 7, 3, 0);
        assert_eq!(counts(scanner.scan()), lists(&[("docs", 3)]));
        // the same length and time: not read
        write(dir.path(), "docs", 7, 4, 0);
        assert_eq!(counts(scanner.scan()), lists(&[("docs", 3)]));
        write(dir.path(), "docs", 7, 4, 1);
        assert_eq!(counts(scanner.scan()), lists(&[("docs", 4)]));
    }

    #[test]
    fn a_list_that_does_not_belong_to_the_current_index_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        let mut scanner = ListScanner::new(dir.path().into());
        write(dir.path(), "docs", 7, 3, 0);
        index(dir.path(), "docs", 8);
        assert_eq!(counts(scanner.scan()), lists(&[]));
        // only the Index changed: the list counts again
        index(dir.path(), "docs", 7);
        assert_eq!(counts(scanner.scan()), lists(&[("docs", 3)]));
    }

    #[test]
    fn a_request_wakes_the_watch_before_its_interval_has_passed() {
        let dir = tempfile::tempdir().unwrap();
        index(dir.path(), "docs", 7);
        let path = dir.path().to_path_buf();
        let answered = Arc::new(AtomicBool::new(false));
        let seen = answered.clone();
        let (ask, requests) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let done = AtomicBool::new(false);
            watch_lists(
                ListScanner::new(path),
                Duration::from_secs(3600),
                || !done.load(Ordering::SeqCst),
                requests,
                |found| {
                    if found.epoch == 1 {
                        done.store(true, Ordering::SeqCst);
                        seen.store(true, Ordering::SeqCst);
                    }
                    // the first asks; the second only ends the wait, to stop
                    let _ = ask.send(found.epoch + 1);
                },
            )
        });
        until("the request is answered", || {
            answered.load(Ordering::SeqCst)
        });
    }

    #[test]
    fn a_watch_reports_the_lists_only_when_they_change() {
        use locate64_gui::error_list_view::watch_lists;
        let dir = tempfile::tempdir().unwrap();
        write(dir.path(), "docs", 7, 3, 0);
        let round = std::cell::Cell::new(0);
        let seen = std::cell::RefCell::new(Vec::new());
        watch_lists(
            ListScanner::new(dir.path().into()),
            Duration::ZERO,
            || {
                round.set(round.get() + 1);
                if round.get() == 4 {
                    std::fs::remove_file(error_list_path(dir.path(), "docs")).unwrap();
                }
                round.get() < 7
            },
            std::sync::mpsc::channel().1,
            |found| seen.borrow_mut().push(counts(found.databases)),
        );
        assert_eq!(seen.into_inner(), [lists(&[("docs", 3)]), lists(&[])]);
    }
}

mod loading {
    use super::error;
    use locate64_core::{ErrorList, TokenStorage, error_list_path, index_path};
    use locate64_gui::error_list_view::{LoadProblem, load_local, load_server};
    use locate64_gui::secrets::SecretStore;
    use locate64_gui::server::{BytesResponse, Request, Response, Transport, TransportError};
    use std::sync::Mutex;

    /// The bytes of an Error list file: a zstd frame of one raw block.
    pub(super) fn file(text: &str) -> Vec<u8> {
        assert!(text.len() < 1024);
        let mut bytes = vec![0x28, 0xB5, 0x2F, 0xFD, 0, 0];
        let header = (text.len() as u32) << 3 | 1;
        bytes.extend_from_slice(&header.to_le_bytes()[..3]);
        bytes.extend_from_slice(text.as_bytes());
        bytes
    }

    pub(super) fn list(version: u64) -> Vec<u8> {
        file(&format!("locate64-errors 1 {version} 1\n  /p: denied\n"))
    }

    fn expected(version: u64) -> ErrorList {
        ErrorList {
            index_version: version,
            errors: vec![error("/p", "denied")],
        }
    }

    #[test]
    fn a_local_list_is_read_from_beside_the_index() {
        let dir = tempfile::tempdir().unwrap();
        let load = || load_local(dir.path(), "docs");
        assert_eq!(load(), Err(LoadProblem::NoList));
        std::fs::write(error_list_path(dir.path(), "docs"), list(7)).unwrap();
        assert_eq!(load(), Ok(expected(7)));
        std::fs::write(error_list_path(dir.path(), "docs"), b"text").unwrap();
        assert_eq!(load(), Err(LoadProblem::Damaged));
        std::fs::write(
            error_list_path(dir.path(), "docs"),
            file("locate64-errors 2 7 0\n"),
        )
        .unwrap();
        assert_eq!(load(), Err(LoadProblem::UnknownVersion));
    }

    #[test]
    fn a_list_left_from_an_older_index_is_no_list() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        let data = dir.path().join("data");
        let config = locate64_core::Config::parse(&format!(
            "[[databases.docs.roots]]\nscan_path = '{}'\n",
            root.display()
        ))
        .unwrap();
        locate64_core::update(&config.databases()[0], &data).unwrap();
        let version = locate64_core::Index::open(index_path(&data, "docs"))
            .unwrap()
            .version();
        std::fs::write(error_list_path(&data, "docs"), list(version)).unwrap();
        assert_eq!(load_local(&data, "docs"), Ok(expected(version)));
        std::fs::write(error_list_path(&data, "docs"), list(version + 1)).unwrap();
        assert_eq!(load_local(&data, "docs"), Err(LoadProblem::NoList));
    }

    /// Answers every request with one reply, and keeps the request.
    struct Answer {
        reply: Result<(u16, Vec<u8>), TransportError>,
        asked: Mutex<Vec<Request>>,
    }

    impl Transport for Answer {
        fn send(&self, _: &Request) -> Result<Response, TransportError> {
            panic!("the list is bytes")
        }

        fn send_bytes(&self, request: &Request) -> Result<BytesResponse, TransportError> {
            self.asked.lock().unwrap().push(request.clone());
            self.reply.clone().map(|(status, body)| BytesResponse {
                status,
                etag: None,
                retry_after: None,
                body,
            })
        }
    }

    const PIN: &str = "aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11aa11";

    fn config() -> String {
        format!(
            "[servers.\"https://nas:26464\"]\nusername = \"a\"\ntoken_id = 3\n\
             token_storage = \"file\"\ntls_fingerprint = \"{PIN}\"\n"
        )
    }

    /// The outcome of asking for `my docs` with a stored token, and the requests.
    fn ask(
        reply: Result<(u16, Vec<u8>), TransportError>,
        signed_in: bool,
    ) -> (Result<ErrorList, LoadProblem>, Vec<Request>) {
        let dir = tempfile::tempdir().unwrap();
        let secrets = SecretStore::new(dir.path().into(), None);
        if signed_in {
            secrets
                .write("https://nas:26464", "secret", TokenStorage::File)
                .unwrap();
        }
        let server = Answer {
            reply,
            asked: Mutex::default(),
        };
        let outcome = load_server(&server, &secrets, &config(), "https://nas:26464", "my docs");
        (outcome, server.asked.into_inner().unwrap())
    }

    #[test]
    fn a_server_list_is_asked_for_with_the_token_and_the_pin() {
        let (outcome, asked) = ask(Ok((200, list(9))), true);
        assert_eq!(outcome, Ok(expected(9)));
        let [request] = &asked[..] else {
            panic!("{}", asked.len())
        };
        assert_eq!(
            request.url,
            "https://nas:26464/api/v1/admin/databases/my%20docs/errors"
        );
        assert_eq!(request.token, "secret");
        assert_eq!(request.pin, locate64_core::Fingerprint::parse(PIN).ok());
        assert!(request.pin.is_some());
    }

    #[test]
    fn what_keeps_a_server_list_from_being_shown_is_told_apart() {
        let status = |status, code: &str| {
            ask(
                Ok((status, format!("{{\"code\":\"{code}\"}}").into_bytes())),
                true,
            )
            .0
        };
        assert_eq!(status(404, "no_error_list"), Err(LoadProblem::NoList));
        // a Database that was deleted meanwhile
        assert_eq!(status(404, "not_found"), Err(LoadProblem::NoList));
        assert_eq!(status(401, "unauthorized"), Err(LoadProblem::SignedOut));
        assert_eq!(status(403, "forbidden"), Err(LoadProblem::NotAllowed));
        assert_eq!(status(500, "x"), Err(LoadProblem::Status(500)));
        assert_eq!(
            ask(Ok((200, b"text".to_vec())), true).0,
            Err(LoadProblem::Damaged)
        );
        assert_eq!(
            ask(Err(TransportError::Failed("refused".into())), true).0,
            Err(LoadProblem::Unreachable)
        );
        assert_eq!(
            ask(Err(TransportError::TooLarge), true).0,
            Err(LoadProblem::TooLarge)
        );
        let (outcome, asked) = ask(Ok((200, list(9))), false);
        assert_eq!(outcome, Err(LoadProblem::SignedOut));
        assert!(asked.is_empty());
    }

    #[test]
    fn every_problem_has_a_message() {
        for problem in [
            LoadProblem::NoList,
            LoadProblem::Damaged,
            LoadProblem::UnknownVersion,
            LoadProblem::TooLarge,
            LoadProblem::Unreadable("denied".into()),
            LoadProblem::SignedOut,
            LoadProblem::NotAllowed,
            LoadProblem::Unreachable,
            LoadProblem::Certificate,
            LoadProblem::Status(500),
        ] {
            assert!(problem.to_string().ends_with('.'), "{problem}");
        }
    }
}

#[test]
fn a_show_all_link_opens_the_list_of_the_database_it_is_under() {
    use locate64_core::settings_window::{Platform, SettingsWindow};
    use locate64_gui::error_list_view::{error_list_of_admin_row, error_list_of_row};
    use locate64_gui::settings_admin_rows::{AdminRef, AdminRow};
    use locate64_gui::settings_rows::{LineKind, lines};
    let config = "[[databases.docs.roots]]\nscan_path = '/a'\n\
                  [[databases.media.roots]]\nscan_path = '/b'\n";
    let view = SettingsWindow::new(config, Platform::default())
        .unwrap()
        .view();
    let shown = lines(&view);
    let opened: Vec<_> = (0..shown.len() + 1)
        .filter(|&i| {
            shown
                .get(i)
                .is_none_or(|(_, l)| l.kind == LineKind::UpdateTools)
        })
        .map(|i| error_list_of_row(&view, &shown, i))
        .collect();
    let local = |name: &str| Some((None, name.to_string()));
    assert_eq!(opened, [local("docs"), local("media"), None]);

    let of = |row| {
        error_list_of_admin_row(&AdminRef {
            server: "https://nas".into(),
            row,
        })
    };
    let remote = Some((Some("https://nas".to_string()), "docs".to_string()));
    assert_eq!(of(AdminRow::Update("docs".into())), remote);
    assert_eq!(of(AdminRow::History("docs".into())), remote);
    assert_eq!(of(AdminRow::Database("docs".into())), None);
}

#[test]
fn copy_all_says_so_instead_of_claiming_success_when_the_clipboard_cannot_hold_it() {
    use locate64_gui::desktop::PlatformError;
    use locate64_gui::error_list_view::copy_text;
    let copy = |text: &str, limit, local, result: Result<(), PlatformError>| {
        let mut copied = None;
        let note = copy_text(text, limit, local, |t| {
            copied = Some(t.to_string());
            result
        });
        (note, copied)
    };
    assert_eq!(
        copy("abcd", Some(4), None, Ok(())),
        ("Copied".into(), Some("abcd".into()))
    );
    assert_eq!(copy("abcd", None, None, Ok(())).0, "Copied");
    assert_eq!(
        copy("abcde", Some(4), None, Ok(())),
        ("Too large to copy. Filter the list first.".into(), None)
    );
    // a local list can also be printed whole
    assert_eq!(
        copy("abcde", Some(4), Some("docs"), Ok(())).0,
        "Too large. Filter, or run: locate64 errors docs"
    );
    assert_eq!(
        copy("abcde", Some(4), Some("my docs"), Ok(())).0,
        "Too large. Filter, or run: locate64 errors \"my docs\""
    );
    assert_eq!(
        copy("a", None, None, Err(PlatformError::Failed)).0,
        "Cannot copy to the clipboard."
    );
}

#[test]
fn a_failed_refresh_keeps_the_list_unless_there_is_none_any_more() {
    use locate64_gui::error_list_view::{Failed, LoadProblem, load_failed};
    let gone = "There is no error list for the last Update.".to_string();
    let unreachable = "The Server cannot be reached.".to_string();
    assert_eq!(
        load_failed(&LoadProblem::Unreachable, true),
        Failed::Note(unreachable.clone())
    );
    assert_eq!(
        load_failed(&LoadProblem::NoList, true),
        Failed::Replace(gone.clone())
    );
    // with nothing shown yet, the problem is all there is to show
    assert_eq!(
        load_failed(&LoadProblem::Unreachable, false),
        Failed::Replace(unreachable)
    );
}

#[test]
fn a_long_path_is_broken_into_lines_for_its_tooltip() {
    use locate64_gui::error_list_view::tooltip_text;
    assert_eq!(tooltip_text("/srv/data/a b"), "/srv/data/a b");
    let path = format!("/{}", ["0123456789abcdef"; 6].join("/"));
    // broken after a separator, at most 48 characters to a line
    assert_eq!(
        tooltip_text(&path),
        "/0123456789abcdef/0123456789abcdef/\n\
         0123456789abcdef/0123456789abcdef/\n\
         0123456789abcdef/0123456789abcdef"
    );
    let name = "\u{e4}".repeat(100);
    let lines: Vec<usize> = tooltip_text(&name)
        .lines()
        .map(|l| l.chars().count())
        .collect();
    assert_eq!(lines, [48, 48, 4]);
    // the longest paths keep their two ends: a tooltip cannot scroll
    let endless = format!("/start/{}/end", "x/".repeat(2000));
    let shown = tooltip_text(&endless);
    assert_eq!(shown.lines().count(), 9);
    assert!(
        shown.starts_with("/start/") && shown.ends_with("/end"),
        "{shown}"
    );
    assert_eq!(shown.lines().nth(4), Some("\u{2026}"));
}
