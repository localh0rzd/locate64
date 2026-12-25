//! Schedules of the settings model: the OS timer is driven through
//! register / unregister / query commands.

use locate64_core::settings_window::{
    CloseAnswer, FooterButton, MessageArg, Platform, ScheduleFailure, ScheduleParseError,
    ScheduleRequest, ScheduleSetting, ScheduleState, ScheduleStatus, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev, parse_daily, parse_every,
};

const DOC: &str = "[databases.docs]\n\n[[databases.docs.roots]]\nscan_path = \"/home/me/docs\"\n";

/// As a host does: the text is typed, then committed.
fn set(w: &mut SettingsWindow, commit: Ev) {
    if let Ev::ScheduleSetRequested { request } = &commit {
        w.send(Ev::ScheduleTextEdited {
            request: request.clone(),
        });
    }
    w.send(commit);
}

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
    set(&mut w, daily("03:30"));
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
    set(&mut w, every("6"));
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
        set(&mut w, ev.clone());
        assert!(w.drain_commands().is_empty(), "{ev:?}");
        let v = w.view().schedule;
        assert!(!v.busy);
        assert!(v.error.is_some(), "{ev:?}");
    }
    let mut w = window();
    set(&mut w, daily("25:00"));
    assert_eq!(
        w.view().schedule.error.unwrap().id,
        "settings-schedule-error-invalid-time"
    );
    set(&mut w, every("x"));
    assert_eq!(
        w.view().schedule.error.unwrap().id,
        "settings-schedule-error-invalid-interval"
    );
    // a valid request clears it
    set(&mut w, every("6"));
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
    set(&mut w, daily("03:00"));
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
    set(&mut w, daily("03:00"));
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
    set(&mut w, daily("03:00"));
    set(&mut w, every("6"));
    w.send(Ev::ScheduleStatusRequested);
    assert_eq!(w.drain_commands().len(), 1);
}

#[test]
fn without_a_backend_the_section_says_why_it_is_disabled() {
    let mut w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    let v = w.view().schedule;
    assert!(!v.available);
    assert!(!v.remove_enabled);
    assert_eq!(
        v.unavailable_reason.unwrap().id,
        "settings-schedule-unavailable"
    );
    set(&mut w, daily("03:00"));
    w.send(Ev::ScheduleSetRequested {
        request: ScheduleRequest::Off,
    });
    w.send(Ev::ScheduleStatusRequested);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn with_a_backend_there_is_no_unavailable_reason() {
    let v = window().view().schedule;
    assert!(v.available);
    assert!(v.unavailable_reason.is_none());
}

#[test]
fn schedules_do_not_touch_the_config_document() {
    let mut w = window();
    set(&mut w, daily("03:00"));
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    assert!(!w.drain_commands().iter().any(|c| matches!(
        c,
        locate64_core::settings_window::SettingsWindowCommand::WriteConfig { .. }
    )));
}

#[test]
fn an_interval_that_does_not_divide_24_lists_the_allowed_ones() {
    let mut w = window();
    set(&mut w, every("5"));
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
    set(&mut w, daily("03:00"));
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
        set(&mut w, every(typed));
        assert_eq!(
            w.drain_commands(),
            vec![Cmd::InstallSchedule {
                schedule: ScheduleSetting::EveryHours(6)
            }],
            "{typed:?}"
        );
    }
}

// ---- committing the typed text (settings-save/03) ----

fn typed_daily(time: &str) -> Ev {
    Ev::ScheduleTextEdited {
        request: ScheduleRequest::Daily { time: time.into() },
    }
}

fn typed_every(hours: &str) -> Ev {
    Ev::ScheduleTextEdited {
        request: ScheduleRequest::EveryHours {
            hours: hours.into(),
        },
    }
}

fn daily_at(hour: u32, minute: u32) -> Cmd {
    Cmd::InstallSchedule {
        schedule: ScheduleSetting::Daily { hour, minute },
    }
}

/// A window whose timer is installed for every day at 03:00.
fn installed() -> SettingsWindow {
    let mut w = window();
    w.send(Ev::ScheduleStatusRequested);
    w.send(Ev::ScheduleStatusReported {
        result: Ok(Some(status())),
    });
    w.drain_commands();
    w
}

#[test]
fn typing_is_pending_and_committing_installs_once() {
    let mut w = installed();
    w.send(typed_daily("04:00"));
    assert_eq!(w.view().footer.button, FooterButton::Save);
    assert!(w.drain_commands().is_empty(), "nothing is set while typing");
    w.send(daily("04:00"));
    w.send(daily("04:00")); // the blur after Return
    assert_eq!(w.drain_commands(), vec![daily_at(4, 0)]);
    assert_eq!(w.view().footer.button, FooterButton::Close);
}

#[test]
fn leaving_the_field_unchanged_does_nothing() {
    let mut w = installed();
    w.send(daily("03:00"));
    w.send(typed_daily("03:00"));
    assert_eq!(w.view().footer.button, FooterButton::Close);
    w.send(daily("03:00"));
    let mut fresh = window();
    fresh.send(daily(""));
    assert!(w.drain_commands().is_empty());
    assert!(fresh.drain_commands().is_empty());
    assert_eq!(fresh.view().schedule.error, None);
}

#[test]
fn an_invalid_time_shows_its_error_installs_nothing_and_is_pending() {
    let mut w = installed();
    w.send(typed_daily("25:00"));
    w.send(daily("25:00"));
    assert!(w.drain_commands().is_empty());
    assert_eq!(
        w.view().schedule.error.unwrap().id,
        "settings-schedule-error-invalid-time"
    );
    assert_eq!(w.view().footer.button, FooterButton::Save);
    w.send(Ev::FooterPressed);
    assert!(w.drain_commands().is_empty(), "stays open");
    // back to what is installed: nothing left
    w.send(typed_daily("03:00"));
    w.send(daily("03:00"));
    assert_eq!(w.view().schedule.error, None);
    assert_eq!(w.view().footer.button, FooterButton::Close);
}

#[test]
fn a_mode_change_moves_the_typed_text_to_the_new_mode() {
    let mut w = installed();
    w.send(typed_daily("6"));
    w.send(Ev::ScheduleModeChosen {
        request: ScheduleRequest::EveryHours { hours: "6".into() },
    });
    w.send(Ev::FooterPressed);
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::InstallSchedule {
            schedule: ScheduleSetting::EveryHours(6)
        }]
    );
}

#[test]
fn the_footers_save_waits_for_the_timer_and_closes() {
    let mut w = installed();
    w.send(typed_daily("04:00"));
    w.send(Ev::FooterPressed);
    assert_eq!(w.drain_commands(), vec![daily_at(4, 0)]);
    assert!(w.view().footer.saving.is_some());
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

#[test]
fn a_failed_install_keeps_the_text_pending_and_the_window_open() {
    let mut w = installed();
    w.send(typed_daily("04:00"));
    w.send(Ev::FooterPressed);
    w.drain_commands();
    w.send(Ev::ScheduleChanged {
        result: Err(ScheduleFailure {
            problem: "no systemd".into(),
        }),
    });
    assert!(w.drain_commands().is_empty());
    assert_eq!(w.view().footer.button, FooterButton::Save);
    assert_eq!(w.view().footer.saving, None);
    assert!(w.view().schedule.error.is_some());
    assert!(w.view().schedule.typed.is_some());
    // leaving the field again asks nothing; Return (typed, then committed) does
    w.send(daily("04:00"));
    assert!(w.drain_commands().is_empty());
    set(&mut w, daily("04:00"));
    assert_eq!(w.drain_commands(), vec![daily_at(4, 0)]);
    w.send(failed());
    // and the footer's Save retries
    w.send(Ev::FooterPressed);
    assert_eq!(w.drain_commands(), vec![daily_at(4, 0)]);
}

#[test]
fn a_commit_while_the_timer_is_busy_follows_it() {
    let mut w = installed();
    w.send(typed_daily("04:00"));
    w.send(daily("04:00"));
    w.send(typed_daily("05:00"));
    w.send(daily("05:00"));
    assert_eq!(w.drain_commands(), vec![daily_at(4, 0)]);
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    assert_eq!(w.drain_commands(), vec![daily_at(5, 0)]);
}

#[test]
fn an_answer_after_more_typing_keeps_the_typing() {
    let mut w = installed();
    w.send(typed_daily("04:00"));
    w.send(daily("04:00"));
    w.send(typed_daily("05"));
    w.send(Ev::ScheduleChanged {
        result: Err(ScheduleFailure {
            problem: "no systemd".into(),
        }),
    });
    assert_eq!(
        w.view().schedule.typed,
        Some(ScheduleRequest::Daily { time: "05".into() })
    );
}

#[test]
fn discard_drops_the_typed_schedule() {
    let mut w = installed();
    w.send(typed_every("5"));
    w.send(Ev::CloseRequested);
    assert_eq!(
        w.view().close_question.unwrap().pending[0].id,
        "settings-pending-schedule"
    );
    w.drain_commands();
    w.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    assert_eq!(w.drain_commands(), vec![Cmd::CloseWindow]);
}

// ---- review fixes ----

fn failed() -> Ev {
    Ev::ScheduleChanged {
        result: Err(ScheduleFailure {
            problem: "no".into(),
        }),
    }
}

#[test]
fn a_second_close_asks_about_a_queued_schedule() {
    for (answer, then) in [
        (CloseAnswer::Discard, Vec::new()),
        (CloseAnswer::Save, vec![daily_at(5, 0)]),
    ] {
        let mut w = installed();
        set(&mut w, daily("04:00"));
        set(&mut w, daily("05:00"));
        w.drain_commands();
        w.send(Ev::CloseRequested); // waits
        w.send(Ev::CloseRequested); // stops waiting
        assert_eq!(
            w.view().close_question.unwrap().pending[0].id,
            "settings-pending-schedule"
        );
        w.send(Ev::CloseQuestionAnswered { answer });
        w.send(Ev::ScheduleChanged { result: Ok(()) });
        let mut cmds = w.drain_commands();
        cmds.retain(|c| matches!(c, Cmd::InstallSchedule { .. }));
        assert_eq!(cmds, then, "{answer:?}");
    }
}

#[test]
fn choosing_a_mode_drops_the_old_error() {
    let mut w = installed();
    set(&mut w, daily("25:00"));
    w.send(Ev::ScheduleModeChosen {
        request: ScheduleRequest::EveryHours {
            hours: "25:00".into(),
        },
    });
    assert_eq!(w.view().schedule.error, None);
}

#[test]
fn a_status_keeps_the_error_of_a_text_that_is_still_invalid() {
    let mut w = installed();
    set(&mut w, daily("25:00"));
    w.send(Ev::ScheduleStatusRequested);
    assert!(w.view().schedule.error.is_some(), "while asking");
    w.send(Ev::ScheduleStatusReported {
        result: Ok(Some(status())),
    });
    assert!(w.view().schedule.error.is_some());
}

#[test]
fn a_failure_a_queued_change_replaces_does_not_keep_the_window_open() {
    let mut w = installed();
    set(&mut w, daily("04:00"));
    set(&mut w, daily("05:00"));
    w.send(Ev::FooterPressed);
    w.send(failed());
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    assert!(w.drain_commands().contains(&Cmd::CloseWindow));
}

#[test]
fn the_field_shows_what_was_typed_or_is_on_its_way_until_it_is_installed() {
    let shown = |w: &SettingsWindow| w.view().schedule.typed;
    let at = |time: &str| Some(ScheduleRequest::Daily { time: time.into() });
    let mut w = installed();
    w.send(typed_daily("04:0"));
    w.send(typed_daily("03:00"));
    assert_eq!(shown(&w), at("03:00"), "typed back to what is installed");
    set(&mut w, daily("04:00"));
    assert_eq!(shown(&w), at("04:00"));
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    assert_eq!(shown(&w), None);
}

#[test]
fn during_the_query_after_a_change_the_last_status_stays() {
    let mut w = installed();
    set(&mut w, daily("04:00"));
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    assert!(w.view().schedule.busy);
    assert_eq!(w.view().schedule.state, ScheduleState::Installed(status()));
}

#[test]
fn return_after_removing_the_timer_installs_the_text_again() {
    let mut w = installed();
    w.send(Ev::ScheduleSetRequested {
        request: ScheduleRequest::Off,
    });
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    w.send(Ev::ScheduleStatusReported { result: Ok(None) });
    w.drain_commands();
    w.send(daily("03:00")); // the blur: nothing typed
    assert!(w.drain_commands().is_empty());
    set(&mut w, daily("03:00")); // Return
    w.send(daily("03:00"));
    assert_eq!(w.drain_commands(), vec![daily_at(3, 0)]);
}

#[test]
fn a_failure_followed_by_a_queued_change_back_is_not_one() {
    let mut w = installed();
    set(&mut w, daily("04:00"));
    set(&mut w, daily("03:00"));
    w.send(Ev::FooterPressed);
    w.drain_commands();
    w.send(failed());
    assert_eq!(w.view().schedule.error, None);
    assert_eq!(w.drain_commands(), vec![Cmd::CloseWindow]);
}

#[test]
fn an_unreported_install_the_timer_turns_out_to_have_is_no_longer_typed() {
    let mut w = installed();
    set(&mut w, daily("04:00"));
    w.send(failed());
    let mut at_four = status();
    at_four.schedule = Some(ScheduleSetting::Daily { hour: 4, minute: 0 });
    w.send(Ev::ScheduleStatusRequested);
    w.send(Ev::ScheduleStatusReported {
        result: Ok(Some(at_four)),
    });
    assert_eq!(w.view().schedule.typed, None);
    // another change of the timer is taken over, not overwritten by Save
    w.send(Ev::ScheduleStatusRequested);
    w.send(Ev::ScheduleStatusReported {
        result: Ok(Some(status())),
    });
    assert_eq!(w.view().footer.button, FooterButton::Close);
}

#[test]
fn a_failed_install_does_not_replace_the_error_of_an_invalid_text() {
    let mut w = installed();
    set(&mut w, daily("04:00"));
    set(&mut w, daily("9"));
    w.send(failed());
    assert_eq!(
        w.view().schedule.error.unwrap().id,
        "settings-schedule-error-invalid-time"
    );
}

#[test]
fn the_timer_can_be_removed_as_soon_as_its_first_install_succeeded() {
    let mut w = window();
    w.send(Ev::ScheduleStatusRequested);
    w.send(Ev::ScheduleStatusReported { result: Ok(None) });
    set(&mut w, daily("03:00"));
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    w.drain_commands();
    assert!(w.view().schedule.remove_enabled);
    w.send(Ev::ScheduleSetRequested {
        request: ScheduleRequest::Off,
    });
    w.send(Ev::ScheduleStatusReported {
        result: Ok(Some(status())),
    });
    assert_eq!(w.drain_commands(), vec![Cmd::RemoveSchedule]);
}

// ---- the mode is a choice of its own ----

fn window_with_timer(installed: Option<ScheduleSetting>) -> SettingsWindow {
    let mut w = window();
    w.send(Ev::ScheduleStatusRequested);
    w.send(Ev::ScheduleStatusReported {
        result: Ok(installed.map(|schedule| ScheduleStatus {
            schedule: Some(schedule),
            ..status()
        })),
    });
    w.drain_commands();
    w
}

/// As a host does: the mode chosen, with the text the field has at that time.
fn choose_every(w: &mut SettingsWindow, text: &str) {
    w.send(Ev::ScheduleModeChosen {
        request: ScheduleRequest::EveryHours { hours: text.into() },
    });
}

fn choose_daily(w: &mut SettingsWindow, text: &str) {
    w.send(Ev::ScheduleModeChosen {
        request: ScheduleRequest::Daily { time: text.into() },
    });
}

fn shown_every(hours: &str) -> Option<ScheduleRequest> {
    Some(ScheduleRequest::EveryHours {
        hours: hours.into(),
    })
}

fn shown_daily(time: &str) -> Option<ScheduleRequest> {
    Some(ScheduleRequest::Daily { time: time.into() })
}

#[test]
fn a_mode_chosen_alone_is_pending_and_the_footer_sets_it() {
    for (timer, text) in [
        (Some(ScheduleSetting::Daily { hour: 3, minute: 0 }), "03:00"),
        (None, ""),
    ] {
        let mut w = window_with_timer(timer);
        choose_every(&mut w, text);
        assert!(w.drain_commands().is_empty(), "nothing is set unasked");
        assert_eq!(w.view().footer.button, FooterButton::Save);
        assert_eq!(w.view().schedule.typed, shown_every("6"));
        w.send(Ev::FooterPressed);
        assert_eq!(
            w.drain_commands(),
            vec![Cmd::InstallSchedule {
                schedule: ScheduleSetting::EveryHours(6)
            }]
        );
        w.send(Ev::ScheduleChanged { result: Ok(()) });
        assert!(w.drain_commands().contains(&Cmd::CloseWindow));
    }
}

#[test]
fn closing_after_a_mode_change_asks() {
    let mut w = window_with_timer(Some(ScheduleSetting::EveryHours(4)));
    choose_daily(&mut w, "4");
    assert_eq!(w.view().schedule.typed, shown_daily("03:00"));
    w.send(Ev::CloseRequested);
    assert_eq!(
        w.view().close_question.unwrap().pending[0].id,
        "settings-pending-schedule"
    );
    assert!(w.drain_commands().is_empty());
}

#[test]
fn choosing_the_old_mode_again_leaves_nothing_to_save() {
    let mut w = window_with_timer(Some(ScheduleSetting::EveryHours(4)));
    choose_daily(&mut w, "4");
    choose_every(&mut w, "03:00");
    assert_eq!(w.view().schedule.typed, shown_every("4"));
    assert_eq!(w.view().footer.button, FooterButton::Close);

    let mut w = window_with_timer(None);
    choose_every(&mut w, "");
    choose_daily(&mut w, "6");
    assert_eq!(w.view().schedule.typed, shown_daily(""));
    assert_eq!(w.view().footer.button, FooterButton::Close);
}

#[test]
fn choosing_the_mode_that_is_shown_keeps_the_text() {
    let mut w = window_with_timer(Some(ScheduleSetting::Daily { hour: 3, minute: 0 }));
    choose_daily(&mut w, "03:00");
    assert_eq!(w.view().footer.button, FooterButton::Close);
    w.send(typed_daily("04:"));
    choose_daily(&mut w, "04:");
    assert_eq!(w.view().schedule.typed, shown_daily("04:"));
}
