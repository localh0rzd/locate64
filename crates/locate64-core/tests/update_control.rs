use crate::common::*;
use locate64_core::{
    Message, MessageArg, ProgressReport, UpdateAccess, UpdateControl, UpdateOutcome, UpdatePhase,
    UpdateProgress,
};

fn scanning(files: u64, folders: u64) -> UpdateProgress {
    update_snapshot(UpdatePhase::Scanning, files, folders)
}

fn arg(m: &Message, name: &str) -> Option<MessageArg> {
    m.args
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, v)| v.clone())
}

fn running(access: UpdateAccess, p: UpdateProgress, prev: Option<u64>, now: u64) -> UpdateControl {
    let mut c = UpdateControl::new(access);
    c.progress(ProgressReport {
        progress: p,
        previous_entries: prev,
        now: at(now),
    });
    c
}

#[test]
fn an_idle_database_can_start_and_not_stop() {
    let c = UpdateControl::new(UpdateAccess::Local);
    assert!(c.can_start() && !c.can_stop());
    assert_eq!(c.compact_line(), None);
}

#[test]
fn starting_queues_and_stop_on_a_queued_row_returns_it_to_idle() {
    let mut c = UpdateControl::new(UpdateAccess::Local);
    assert!(c.request_start());
    assert_eq!(c.compact_line().unwrap().id, "update-queued");
    assert!(!c.can_start() && c.can_stop());
    assert!(!c.stop_needs_confirmation());
    assert!(c.request_stop());
    assert!(c.can_start() && !c.can_stop());
    assert_eq!(c.compact_line(), None);
    // a second start request while queued is refused
    assert!(c.request_start());
    assert!(!c.request_start());
}

#[test]
fn stop_on_a_running_row_moves_to_stopping_and_ignores_later_snapshots() {
    let mut c = running(UpdateAccess::Local, scanning(10, 1), None, 5);
    assert!(c.can_stop());
    assert!(c.request_stop());
    assert_eq!(c.compact_line().unwrap().id, "update-stopping");
    assert!(!c.can_stop() && !c.can_start());
    c.progress(ProgressReport {
        progress: scanning(20, 2),
        previous_entries: None,
        now: at(6),
    });
    assert_eq!(c.compact_line().unwrap().id, "update-stopping");
    assert!(!c.request_stop());
}

#[test]
fn confirmation_is_asked_only_after_sixty_seconds_of_running() {
    let c = running(UpdateAccess::Local, scanning(10, 1), None, 60);
    assert!(!c.stop_needs_confirmation());
    let c = running(UpdateAccess::Local, scanning(10, 1), None, 61);
    assert!(c.stop_needs_confirmation());
    // a queued row never needs it
    let mut q = UpdateControl::new(UpdateAccess::Local);
    q.request_start();
    assert!(!q.stop_needs_confirmation());
}

#[test]
fn estimate_comes_from_entries_against_the_previous_index() {
    let c = running(UpdateAccess::Local, scanning(380, 40), Some(1000), 10);
    let line = c.compact_line().unwrap();
    assert_eq!(line.id, "update-compact-estimate");
    assert_eq!(arg(&line, "percent"), Some(MessageArg::Number(42)));
    assert_eq!(arg(&line, "entries"), Some(MessageArg::Number(420)));
}

#[test]
fn compact_entries_are_a_number_for_the_renderer() {
    let c = running(
        UpdateAccess::Local,
        scanning(1_100_000, 100_000),
        Some(9_000_000),
        10,
    );
    let line = c.compact_line().unwrap();
    assert_eq!(arg(&line, "entries"), Some(MessageArg::Number(1_200_000)));
}

#[test]
fn estimate_is_capped_at_99_percent() {
    let c = running(UpdateAccess::Local, scanning(5000, 500), Some(1000), 10);
    let line = c.compact_line().unwrap();
    assert_eq!(arg(&line, "percent"), Some(MessageArg::Number(99)));
}

#[test]
fn estimate_is_absent_without_a_previous_index() {
    for prev in [None, Some(0)] {
        let c = running(UpdateAccess::Local, scanning(380, 40), prev, 10);
        assert_eq!(c.compact_line().unwrap().id, "update-phase-scanning");
        assert!(
            c.details()
                .iter()
                .all(|f| f.label.id != "update-field-percent")
        );
        assert!(
            c.details()
                .iter()
                .all(|f| f.label.id != "update-field-time-left")
        );
    }
}

#[test]
fn estimate_is_absent_outside_scanning() {
    for (phase, id) in [
        (UpdatePhase::Building, "update-phase-building"),
        (UpdatePhase::Writing, "update-phase-writing"),
    ] {
        let c = running(
            UpdateAccess::Local,
            update_snapshot(phase, 380, 40),
            Some(1000),
            10,
        );
        assert_eq!(c.compact_line().unwrap().id, id);
        assert!(
            c.details()
                .iter()
                .all(|f| f.label.id != "update-field-percent")
        );
    }
}

#[test]
fn details_list_the_phase_counts_size_directory_errors_elapsed_percent_and_time_left() {
    // 420 of 1000 entries in 42 s: 58 % left at 10 entries a second is 58 s
    let c = running(UpdateAccess::Local, scanning(380, 40), Some(1000), 42);
    let d = c.details();
    let ids: Vec<&str> = d.iter().map(|f| f.label.id).collect();
    assert_eq!(
        ids,
        [
            "update-field-phase",
            "update-field-files",
            "update-field-folders",
            "update-field-size",
            "update-field-recent",
            "update-field-errors",
            "update-field-elapsed",
            "update-field-percent",
            "update-field-time-left",
        ]
    );
    let value = |id: &str| d.iter().find(|f| f.label.id == id).unwrap().value.clone();
    assert_eq!(value("update-field-phase").id, "update-phase-scanning");
    assert_eq!(
        arg(&value("update-field-files"), "value"),
        Some(MessageArg::Number(380))
    );
    assert_eq!(
        arg(&value("update-field-folders"), "value"),
        Some(MessageArg::Number(40))
    );
    assert_eq!(
        arg(&value("update-field-size"), "bytes"),
        Some(MessageArg::Number(2048))
    );
    assert_eq!(
        arg(&value("update-field-recent"), "value"),
        Some(MessageArg::Text("/home/a/docs".into()))
    );
    assert_eq!(
        arg(&value("update-field-errors"), "value"),
        Some(MessageArg::Number(3))
    );
    assert_eq!(
        arg(&value("update-field-elapsed"), "seconds"),
        Some(MessageArg::Number(42))
    );
    assert_eq!(
        arg(&value("update-field-percent"), "value"),
        Some(MessageArg::Number(42))
    );
    assert_eq!(
        arg(&value("update-field-time-left"), "seconds"),
        Some(MessageArg::Number(58))
    );
}

#[test]
fn a_non_admin_server_row_shows_the_phase_and_no_controls() {
    let mut c = UpdateControl::new(UpdateAccess::ServerUser);
    assert!(!c.can_start() && !c.request_start());
    c.phase_only(Some(UpdatePhase::Building), None);
    assert_eq!(c.compact_line().unwrap().id, "update-phase-building");
    assert!(!c.can_stop() && !c.request_stop());
    assert!(!c.stop_needs_confirmation());
    let d = c.details();
    assert_eq!(d.len(), 1);
    assert_eq!(d[0].label.id, "update-field-phase");
}

#[test]
fn an_admin_server_row_has_controls() {
    let mut c = UpdateControl::new(UpdateAccess::ServerAdmin);
    assert!(c.can_start());
    assert!(c.request_start());
    c.progress(ProgressReport {
        progress: scanning(1, 1),
        previous_entries: None,
        now: at(1),
    });
    assert!(c.can_stop());
}

#[test]
fn finished_returns_the_row_to_idle() {
    let mut c = running(UpdateAccess::Local, scanning(1, 1), None, 5);
    c.finished(UpdateOutcome::Succeeded, at(6));
    assert!(c.can_start());
    assert_eq!(c.compact_line(), None);
    assert!(c.details().is_empty());
}

#[test]
fn a_failure_always_notifies() {
    let mut external = running(UpdateAccess::Local, scanning(1, 1), None, 2);
    assert!(external.finished(UpdateOutcome::Failed, at(2)));
    let mut never_ran = UpdateControl::new(UpdateAccess::Local);
    assert!(never_ran.finished(UpdateOutcome::Failed, at(2)));
}

#[test]
fn success_or_cancel_notify_only_for_a_hand_started_update_over_thirty_seconds() {
    for outcome in [UpdateOutcome::Succeeded, UpdateOutcome::Cancelled] {
        let hand = |end: u64| {
            let mut c = UpdateControl::new(UpdateAccess::Local);
            c.request_start();
            c.progress(ProgressReport {
                progress: scanning(1, 1),
                previous_entries: None,
                now: at(1),
            });
            c.finished(outcome, at(end))
        };
        assert!(!hand(30), "30 s is not over 30 s");
        assert!(hand(31));
        // scheduled or timer-started: seen only through progress
        let mut c = running(UpdateAccess::Local, scanning(1, 1), None, 1);
        assert!(!c.finished(outcome, at(500)));
    }
}

#[test]
fn a_new_update_starts_not_by_hand_after_a_hand_started_one() {
    let mut c = UpdateControl::new(UpdateAccess::Local);
    c.request_start();
    c.progress(ProgressReport {
        progress: scanning(1, 1),
        previous_entries: None,
        now: at(1),
    });
    c.finished(UpdateOutcome::Succeeded, at(2));
    c.progress(ProgressReport {
        progress: scanning(1, 1),
        previous_entries: None,
        now: at(100),
    });
    assert!(!c.finished(UpdateOutcome::Succeeded, at(200)));
}

#[test]
fn a_phase_report_keeps_the_detail_of_a_running_row() {
    let mut c = running(UpdateAccess::ServerAdmin, scanning(380, 40), Some(1000), 10);
    c.phase_only(Some(UpdatePhase::Building), Some(at(11)));
    assert_eq!(c.details().len(), 7, "{:?}", c.details());
    assert_eq!(c.compact_line().unwrap().id, "update-phase-building");
    // an unknown phase leaves the running row as it is
    c.phase_only(None, Some(at(12)));
    assert_eq!(c.compact_line().unwrap().id, "update-phase-building");
    // stopping stays stopping
    assert!(c.request_stop());
    c.phase_only(Some(UpdatePhase::Writing), Some(at(13)));
    assert_eq!(c.compact_line().unwrap().id, "update-stopping");
}

#[test]
fn a_row_known_only_to_run_says_so_and_asks_for_confirmation_after_a_minute() {
    let mut c = UpdateControl::new(UpdateAccess::ServerAdmin);
    c.phase_only(None, Some(at(100)));
    assert_eq!(c.compact_line().unwrap().id, "update-running");
    assert!(c.can_stop());
    c.phase_only(None, Some(at(160)));
    assert!(!c.stop_needs_confirmation());
    c.phase_only(None, Some(at(161)));
    assert!(c.stop_needs_confirmation());
}

#[test]
fn a_queued_row_seen_running_becomes_running() {
    let mut c = UpdateControl::new(UpdateAccess::ServerAdmin);
    c.queued();
    c.phase_only(None, Some(at(5)));
    assert_eq!(c.compact_line().unwrap().id, "update-running");
}

#[test]
fn settling_keeps_who_started_the_update_for_the_notice() {
    let mut c = UpdateControl::new(UpdateAccess::ServerAdmin);
    assert!(c.request_start());
    c.phase_only(None, Some(at(1)));
    c.settle();
    assert!(c.can_start());
    assert!(c.finished(UpdateOutcome::Succeeded, at(40)));
}

#[test]
fn a_queued_row_after_a_settled_hand_started_update_has_no_stale_state() {
    let mut c = UpdateControl::new(UpdateAccess::ServerAdmin);
    assert!(c.request_start());
    c.phase_only(None, Some(at(1)));
    c.settle();
    c.queued();
    c.phase_only(None, Some(at(1001)));
    assert!(!c.stop_needs_confirmation());
    assert!(!c.finished(UpdateOutcome::Succeeded, at(1100)));
}

#[test]
fn a_rejected_start_goes_back_to_idle_without_a_notice() {
    let mut c = UpdateControl::new(UpdateAccess::ServerAdmin);
    assert!(c.request_start());
    c.start_rejected();
    assert!(c.can_start());
    c.phase_only(None, Some(at(1)));
    assert!(!c.finished(UpdateOutcome::Succeeded, at(100)));
}

#[test]
fn a_path_error_line_reads_back_as_the_path_and_message_it_was_made_from() {
    let line =
        locate64_core::format_path_error_line("/srv/a b: c", "Permission denied (os error 13)");
    assert_eq!(
        locate64_core::parse_path_error_line(&line),
        Some(("/srv/a b: c", "Permission denied (os error 13)"))
    );
    assert_eq!(locate64_core::parse_path_error_line("error: x: boom"), None);
}
