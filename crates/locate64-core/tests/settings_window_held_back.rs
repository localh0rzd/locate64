//! Which events a host keeps from the model while the close question is up
//! (spec `settings-save`): the commits a field makes by itself when the
//! keyboard leaves it.

use locate64_core::settings_window::{
    CloseAnswer, FieldId, Platform, ScheduleRequest, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev, WebLinkScope,
};

const DOC: &str = "[databases.media]\n\n[[databases.media.roots]]\nscan_path = \"/data/media\"\n";

fn commits(database: FieldId) -> Vec<Ev> {
    vec![
        Ev::FieldCommitted { field: database },
        Ev::HistoryLimitCommitted,
        Ev::ThumbnailNetworkLimitCommitted,
        Ev::ThumbnailMountLimitSet {
            mount: "/mnt/a".into(),
            limit: "5".into(),
        },
        Ev::ScheduleSetRequested {
            request: ScheduleRequest::EveryHours { hours: "3".into() },
        },
        Ev::AdminPublicUrlSet {
            server: "http://srv.test".into(),
            url: "https://a.test".into(),
        },
        Ev::RemapRuleEdited {
            server: "http://srv.test".into(),
            index: 0,
            from: "/a".into(),
            to: "/mnt".into(),
        },
        Ev::WebLinkEdited {
            server: "http://srv.test".into(),
            scope: WebLinkScope::Own,
            id: 1,
            prefix: "/a".into(),
            url: "https://f.test".into(),
        },
    ]
}

#[test]
fn a_fields_own_commits_are_held_back_only_while_the_close_question_is_up() {
    let mut w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    let field = FieldId::DatabaseName(w.view().databases[0].id);
    w.send(Ev::FieldEdited {
        field: field.clone(),
        value: "music".into(),
    });
    for commit in commits(field.clone()) {
        assert!(!w.holds_back(&commit), "{commit:?}");
    }
    w.send(Ev::CloseRequested);
    assert!(w.view().close_question.is_some());
    for commit in commits(field.clone()) {
        assert!(w.holds_back(&commit), "{commit:?}");
    }
    // what is typed is still heard, and the answer is
    for heard in [
        Ev::HistoryLimitEdited("4".into()),
        Ev::FieldEdited {
            field,
            value: "films".into(),
        },
        Ev::CloseQuestionAnswered {
            answer: CloseAnswer::Discard,
        },
        Ev::CloseRequested,
    ] {
        assert!(!w.holds_back(&heard), "{heard:?}");
    }
    w.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    let commands = w.drain_commands();
    assert!(
        !commands
            .iter()
            .any(|c| matches!(c, Cmd::WriteConfig { .. })),
        "{commands:?}"
    );
}
