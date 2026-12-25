//! The Servers section's per-Database sync options as flat lines, and the
//! model events their controls stand for.

use locate64_core::settings_window::{
    Platform, ServerListFailure, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev, SyncDatabaseInfo, SyncOption,
};
use locate64_gui::settings_prompt::Answer;
use locate64_gui::settings_sync_rows::{
    SyncAct, SyncKind, SyncLine, SyncRef, event, lines, removal_prompt,
};

const SRV: &str = "http://srv.test";
const DOC: &str = "[servers.\"http://srv.test\"]\nusername = \"ann\"\ntoken_id = 7\ntoken_storage = \"file\"\n\n[servers.\"http://srv.test\".synced.docs]\nautomatic = true\n";

fn info(name: &str, size: Option<u64>, transform: bool) -> SyncDatabaseInfo {
    SyncDatabaseInfo {
        name: name.into(),
        export_size: size,
        has_folded_names: None,
        has_transform: transform,
    }
}

/// The number of the request for the Server's Databases.
fn requested(w: &mut SettingsWindow) -> u64 {
    w.drain_commands()
        .into_iter()
        .find_map(|c| match c {
            Cmd::FetchSyncDatabases { request, .. } => Some(request),
            _ => None,
        })
        .expect("the Databases were asked for")
}

fn listed() -> SettingsWindow {
    let mut w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    w.send(Ev::Opened);
    let request = requested(&mut w);
    w.send(Ev::SyncDatabasesReported {
        server: SRV.into(),
        request,
        result: Ok(vec![
            info("docs", Some(2048), true),
            info("media", None, false),
        ]),
    });
    w.drain_commands();
    w
}

fn shown(w: &SettingsWindow) -> Vec<(SyncRef, SyncLine)> {
    lines(&w.view())
}

fn database(w: &SettingsWindow, name: &str) -> (SyncRef, SyncLine) {
    shown(w)
        .into_iter()
        .find(|(r, _)| r.database.as_deref() == Some(name))
        .unwrap()
}

#[test]
fn a_server_lists_its_databases_with_size_and_toggles() {
    let w = listed();
    let rows = shown(&w);
    let kinds: Vec<_> = rows.iter().map(|(_, l)| l.kind).collect();
    assert_eq!(
        kinds,
        [SyncKind::Server, SyncKind::Database, SyncKind::Database]
    );
    assert_eq!(rows[0].1.text, SRV);
    let (_, docs) = database(&w, "docs");
    assert_eq!(docs.text, "docs");
    assert_eq!(docs.size, "2.0 KiB");
    assert!(docs.keep && docs.automatic && docs.options_enabled);
    assert!(docs.show_folded && docs.folded);
    let (_, media) = database(&w, "media");
    assert_eq!(media.size, "");
    assert!(!media.keep && !media.options_enabled);
    assert!(!media.show_folded);
}

#[test]
fn a_failed_listing_shows_the_reason() {
    let mut w = SettingsWindow::new(DOC, Platform::default()).unwrap();
    w.send(Ev::Opened);
    let request = requested(&mut w);
    assert_eq!(shown(&w)[1].1.kind, SyncKind::Loading);
    w.send(Ev::SyncDatabasesReported {
        server: SRV.into(),
        request,
        result: Err(ServerListFailure::Status(503)),
    });
    let rows = shown(&w);
    assert_eq!(rows[1].1.kind, SyncKind::Error);
    assert_eq!(rows[1].1.error, "The Server answered with status 503.");
}

#[test]
fn controls_send_the_toggle_and_refresh_events() {
    let w = listed();
    let (docs_ref, _) = database(&w, "docs");
    let toggled = |option, on| Ev::SyncOptionToggled {
        server: SRV.into(),
        database: "docs".into(),
        option,
        on,
    };
    assert_eq!(
        event(&docs_ref, SyncAct::Keep(false)),
        Some(toggled(SyncOption::Keep, false))
    );
    assert_eq!(
        event(&docs_ref, SyncAct::Folded(false)),
        Some(toggled(SyncOption::FoldedNames, false))
    );
    assert_eq!(
        event(&docs_ref, SyncAct::Automatic(true)),
        Some(toggled(SyncOption::Automatic, true))
    );
    let server_ref = shown(&w)[0].0.clone();
    assert_eq!(
        event(&server_ref, SyncAct::Refresh),
        Some(Ev::SyncOptionsRequested { server: SRV.into() })
    );
    // a Server line has no toggles
    assert_eq!(event(&server_ref, SyncAct::Keep(true)), None);
}

#[test]
fn a_guest_server_is_not_listed_or_asked() {
    let w = SettingsWindow::new(
        "[servers.\"http://srv.test\"]\nguest = true\n",
        Platform::default(),
    )
    .unwrap();
    assert!(lines(&w.view()).is_empty());
}

#[test]
fn turning_keep_off_asks_first() {
    let mut w = listed();
    assert_eq!(removal_prompt(&w.view()), None);
    let (docs_ref, _) = database(&w, "docs");
    w.send(event(&docs_ref, SyncAct::Keep(false)).unwrap());
    let prompt = removal_prompt(&w.view()).unwrap();
    assert!(
        prompt.text.contains("docs") && prompt.text.contains(SRV),
        "{prompt:?}"
    );
    assert!(database(&w, "docs").1.keep, "kept until the answer");
    // the answers name the Synced index
    for (answer, delete_index) in [(Answer::Action, false), (Answer::Alt, true)] {
        assert_eq!(
            prompt.answer(answer),
            Ev::SyncIndexRemovalConfirmed {
                server: SRV.into(),
                database: "docs".into(),
                delete_index,
            }
        );
    }
    assert_eq!(
        prompt.answer(Answer::Cancel),
        Ev::SyncIndexRemovalCancelled {
            server: SRV.into(),
            database: "docs".into()
        }
    );
}
