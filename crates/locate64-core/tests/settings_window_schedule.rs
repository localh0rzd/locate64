//! Schedules of the settings model: the OS timer is driven through
//! register / unregister / query commands.

use locate64_core::settings_window::{
    MessageArg, Platform, ScheduleFailure, ScheduleParseError, ScheduleRequest, ScheduleSetting,
    ScheduleState, ScheduleStatus, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev, parse_daily, parse_every,
};

const DOC: &str = "[databases.docs]\n\n[[databases.docs.roots]]\nscan_path = \"/home/me/docs\"\n";

fn window() -> SettingsWindow {
    SettingsWindow::new(
        DOC,
        Platform {
            schedule_backend: true,
            ..Platform::default()
        },
    )
    .unwrap()
}

fn daily(time: &str) -> Ev {
    Ev::ScheduleSetRequested {
        request: ScheduleRequest::Daily { time: time.into() },
    }
}

fn every(hours: &str) -> Ev {
    Ev::ScheduleSetRequested {
        request: ScheduleRequest::EveryHours {
            hours: hours.into(),
        },
    }
}

fn status() -> ScheduleStatus {
    ScheduleStatus {
        schedule: Some(ScheduleSetting::Daily { hour: 3, minute: 0 }),
        timer: Some("enabled, active".into()),
        last_run: Some("2026-11-20 03:00:01".into()),
        next_run: Some("2026-11-21 03:00:00".into()),
        last_result: Some("ok: 1200 entries".into()),
    }
}

#[test]
fn setting_a_daily_schedule_emits_install_with_it() {
    let mut w = window();
    w.send(daily("03:30"));
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::InstallSchedule {
            schedule: ScheduleSetting::Daily {
                hour: 3,
                minute: 30
            }
        }]
    );
    assert!(w.view().schedule.busy);
}

#[test]
fn setting_every_n_hours_emits_install_with_it() {
    let mut w = window();
    w.send(every("6"));
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::InstallSchedule {
            schedule: ScheduleSetting::EveryHours(6)
        }]
    );
}

#[test]
fn off_emits_remove() {
    let mut w = window();
    w.send(Ev::ScheduleSetRequested {
        request: ScheduleRequest::Off,
    });
    assert_eq!(w.drain_commands(), vec![Cmd::RemoveSchedule]);
}

#[test]
fn an_invalid_time_or_interval_is_shown_and_emits_nothing() {
    for ev in [
        daily("25:00"),
        daily("3:00"),
        daily("noon"),
        every("5"),
        every("0"),
        every("25"),
        every("x"),
        every(""),
    ] {
        let mut w = window();
        w.send(ev.clone());
        assert!(w.drain_commands().is_empty(), "{ev:?}");
        let v = w.view().schedule;
        assert!(!v.busy);
        assert!(v.error.is_some(), "{ev:?}");
    }
    let mut w = window();
    w.send(daily("25:00"));
    assert_eq!(
        w.view().schedule.error.unwrap().id,
        "settings-schedule-error-invalid-time"
    );
    w.send(every("x"));
    assert_eq!(
        w.view().schedule.error.unwrap().id,
        "settings-schedule-error-invalid-interval"
    );
    // a valid request clears it
    w.send(every("6"));
    assert!(w.view().schedule.error.is_none());
}

#[test]
fn status_events_render_installed_state_last_run_and_result() {
    let mut w = window();
    assert_eq!(w.view().schedule.state, ScheduleState::Unknown);
    w.send(Ev::ScheduleStatusRequested);
    assert_eq!(w.drain_commands(), vec![Cmd::QuerySchedule]);
    assert_eq!(w.view().schedule.state, ScheduleState::Checking);

    w.send(Ev::ScheduleStatusReported {
        result: Ok(Some(status())),
    });
    let v = w.view().schedule;
    assert_eq!(v.state, ScheduleState::Installed(status()));
    assert!(v.remove_enabled);

    w.send(Ev::ScheduleStatusRequested);
    w.drain_commands();
    w.send(Ev::ScheduleStatusReported { result: Ok(None) });
    let v = w.view().schedule;
    assert_eq!(v.state, ScheduleState::NotInstalled);
    assert!(!v.remove_enabled);
}

#[test]
fn a_failed_status_query_is_shown() {
    let mut w = window();
    w.send(Ev::ScheduleStatusRequested);
    w.drain_commands();
    w.send(Ev::ScheduleStatusReported {
        result: Err(ScheduleFailure {
            problem: "cannot run systemctl".into(),
        }),
    });
    let v = w.view().schedule;
    assert_eq!(v.state, ScheduleState::Unknown);
    let e = v.error.unwrap();
    assert_eq!(e.id, "settings-schedule-error-failed");
    assert_eq!(e.args[0].1, MessageArg::Text("cannot run systemctl".into()));
}

#[test]
fn after_install_or_remove_succeeds_the_status_is_queried_again() {
    let mut w = window();
    w.send(daily("03:00"));
    w.drain_commands();
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    assert_eq!(w.drain_commands(), vec![Cmd::QuerySchedule]);
    assert!(w.view().schedule.busy, "still busy until the status is in");
    w.send(Ev::ScheduleStatusReported {
        result: Ok(Some(status())),
    });
    assert!(!w.view().schedule.busy);
}

#[test]
fn a_failed_install_shows_the_problem_and_ends_busy() {
    let mut w = window();
    w.send(daily("03:00"));
    w.drain_commands();
    w.send(Ev::ScheduleChanged {
        result: Err(ScheduleFailure {
            problem: "systemctl --user enable failed".into(),
        }),
    });
    assert!(w.drain_commands().is_empty());
    let v = w.view().schedule;
    assert!(!v.busy);
    assert_eq!(v.error.unwrap().id, "settings-schedule-error-failed");
}

#[test]
fn no_second_request_while_one_is_running() {
    let mut w = window();
    w.send(daily("03:00"));
    w.send(every("6"));
    w.send(Ev::ScheduleStatusRequested);
    assert_eq!(w.drain_commands().len(), 1);
}

#[test]
fn without_a_backend_the_section_says_why_it_is_disabled() {
    let mut w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    let v = w.view().schedule;
    assert!(!v.available);
    assert!(!v.set_enabled && !v.remove_enabled);
    assert_eq!(
        v.unavailable_reason.unwrap().id,
        "settings-schedule-unavailable"
    );
    w.send(daily("03:00"));
    w.send(Ev::ScheduleSetRequested {
        request: ScheduleRequest::Off,
    });
    w.send(Ev::ScheduleStatusRequested);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn with_a_backend_there_is_no_unavailable_reason() {
    let v = window().view().schedule;
    assert!(v.available && v.set_enabled);
    assert!(v.unavailable_reason.is_none());
}

#[test]
fn schedules_do_not_touch_the_config_document() {
    let mut w = window();
    w.send(daily("03:00"));
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    assert!(!w.drain_commands().iter().any(|c| matches!(
        c,
        locate64_core::settings_window::SettingsWindowCommand::WriteConfig { .. }
    )));
}

#[test]
fn an_interval_that_does_not_divide_24_lists_the_allowed_ones() {
    let mut w = window();
    w.send(every("5"));
    let e = w.view().schedule.error.unwrap();
    assert_eq!(e.id, "settings-schedule-error-interval-not-divisor");
    assert_eq!(
        e.args,
        vec![(
            "allowed",
            MessageArg::List(
                ["1", "2", "3", "4", "6", "8", "12", "24"]
                    .map(String::from)
                    .to_vec()
            )
        )]
    );
}

#[test]
fn a_successful_requery_clears_an_earlier_error() {
    let mut w = window();
    w.send(Ev::ScheduleStatusRequested);
    w.drain_commands();
    w.send(Ev::ScheduleStatusReported {
        result: Err(ScheduleFailure {
            problem: "boom".into(),
        }),
    });
    assert!(w.view().schedule.error.is_some());
    w.send(Ev::ScheduleStatusRequested);
    assert!(w.view().schedule.error.is_none(), "cleared when re-asking");
    w.send(Ev::ScheduleStatusReported { result: Ok(None) });
    assert!(w.view().schedule.error.is_none());
    assert_eq!(w.view().schedule.state, ScheduleState::NotInstalled);
}

#[test]
fn an_unsolicited_status_does_not_end_a_running_install() {
    let mut w = window();
    w.send(daily("03:00"));
    w.drain_commands();
    w.send(Ev::ScheduleStatusReported { result: Ok(None) });
    assert!(w.view().schedule.busy);
    assert_eq!(w.view().schedule.state, ScheduleState::Unknown);
    // the install's answer is still taken
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    assert_eq!(w.drain_commands(), vec![Cmd::QuerySchedule]);
}

#[test]
fn an_unsolicited_change_answer_is_ignored() {
    let mut w = window();
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    assert!(!w.drain_commands().iter().any(|c| matches!(
        c,
        locate64_core::settings_window::SettingsWindowCommand::WriteConfig { .. }
    )));
}

#[test]
fn off_is_refused_when_the_timer_is_known_missing_and_agrees_with_remove_enabled() {
    let mut w = window();
    w.send(Ev::ScheduleStatusRequested);
    w.drain_commands();
    w.send(Ev::ScheduleStatusReported { result: Ok(None) });
    assert!(!w.view().schedule.remove_enabled);
    w.send(Ev::ScheduleSetRequested {
        request: ScheduleRequest::Off,
    });
    assert!(w.drain_commands().is_empty());

    w.send(Ev::ScheduleStatusRequested);
    w.drain_commands();
    w.send(Ev::ScheduleStatusReported {
        result: Ok(Some(status())),
    });
    assert!(w.view().schedule.remove_enabled);
    w.send(Ev::ScheduleSetRequested {
        request: ScheduleRequest::Off,
    });
    assert_eq!(w.drain_commands(), vec![Cmd::RemoveSchedule]);
}

#[test]
fn schedule_texts_parse_display_and_read_back() {
    assert_eq!(
        parse_daily(" 03:05 "),
        Ok(ScheduleSetting::Daily { hour: 3, minute: 5 })
    );
    assert_eq!(parse_daily("3:05"), Err(ScheduleParseError::BadFormat));
    assert_eq!(parse_daily("24:00"), Err(ScheduleParseError::BadFormat));
    assert_eq!(parse_every(" 6h "), Ok(ScheduleSetting::EveryHours(6)));
    assert_eq!(parse_every("6"), Err(ScheduleParseError::BadFormat));
    assert_eq!(parse_every("0h"), Err(ScheduleParseError::BadFormat));
    assert_eq!(parse_every("5h"), Err(ScheduleParseError::NotADivisorOf24));
    assert_eq!(parse_every("25h"), Err(ScheduleParseError::NotADivisorOf24));

    let daily = ScheduleSetting::Daily { hour: 3, minute: 0 };
    assert_eq!(daily.to_string(), "daily 03:00");
    assert_eq!(ScheduleSetting::EveryHours(6).to_string(), "every 6h");
    assert_eq!(ScheduleSetting::from_display("daily 03:00"), Some(daily));
    assert_eq!(
        ScheduleSetting::from_display("every 6h"),
        Some(ScheduleSetting::EveryHours(6))
    );
    assert_eq!(ScheduleSetting::from_display("-"), None);
    assert_eq!(ScheduleSetting::from_display("weekly"), None);
}

#[test]
fn an_interval_typed_with_a_trailing_h_is_accepted() {
    for typed in ["6h", " 6H ", "6"] {
        let mut w = window();
        w.send(every(typed));
        assert_eq!(
            w.drain_commands(),
            vec![Cmd::InstallSchedule {
                schedule: ScheduleSetting::EveryHours(6)
            }],
            "{typed:?}"
        );
    }
}
