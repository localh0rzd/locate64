//! Servers section, per-Database sync options: the Databases of a signed-in
//! Server with their Export size and the toggles "keep a Synced index",
//! "include Folded names" and "sync automatically", writing the config keys
//! of `[servers."<url>".synced.<database>]`.

use locate64_core::settings_window::Secret;
use locate64_core::settings_window::{
    Platform, ServerListFailure as Failure, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev, SyncDatabaseInfo, SyncDatabaseView, SyncOption,
};
use locate64_core::{Config, Fingerprint, SyncedDatabaseDef, TokenStorage};

const SRV: &str = "http://srv.test";
const DOC: &str = "# my config\nfuture_key = \"kept\"\n\n[servers.\"http://srv.test\"]\nusername = \"alice\" # me\ntoken_id = 7\ntoken_storage = \"file\"\nextra = \"kept\"\n";

fn window(doc: &str) -> SettingsWindow {
    SettingsWindow::new(doc, Platform::default()).unwrap()
}

fn info(name: &str, size: Option<u64>, folded: Option<bool>, transform: bool) -> SyncDatabaseInfo {
    SyncDatabaseInfo {
        name: name.into(),
        export_size: size,
        has_folded_names: folded,
        has_transform: transform,
    }
}

/// The number of the request for `SRV`'s Databases among the commands.
fn fetched(w: &mut SettingsWindow) -> u64 {
    let commands = w.drain_commands();
    commands
        .iter()
        .find_map(|c| match c {
            Cmd::FetchSyncDatabases {
                server, request, ..
            } if server == SRV => Some(*request),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no FetchSyncDatabases in {commands:?}"))
}

fn report(w: &mut SettingsWindow, request: u64, databases: Vec<SyncDatabaseInfo>) {
    w.send(Ev::SyncDatabasesReported {
        server: SRV.into(),
        request,
        result: Ok(databases),
    });
}

/// A model of `doc` that listed `databases` for `SRV`.
fn listed(doc: &str, databases: Vec<SyncDatabaseInfo>) -> SettingsWindow {
    let mut w = window(doc);
    w.send(Ev::Opened);
    let request = fetched(&mut w);
    report(&mut w, request, databases);
    w.drain_commands();
    w
}

fn names(w: &SettingsWindow) -> Vec<String> {
    w.view()
        .sync
        .into_iter()
        .find(|s| s.url == SRV)
        .map(|s| s.databases.into_iter().map(|d| d.name).collect())
        .unwrap_or_default()
}

fn confirm(w: &mut SettingsWindow, database: &str) {
    w.send(Ev::SyncIndexDeletionConfirmed {
        server: SRV.into(),
        database: database.into(),
    });
}

fn sign_in(w: &mut SettingsWindow, username: &str, token_id: i64) {
    w.send(Ev::SignInSubmitted {
        url: SRV.into(),
        username: username.into(),
        password: Secret::new("pw"),
    });
    w.drain_commands();
    w.send(Ev::SignInSucceeded {
        url: SRV.into(),
        username: username.into(),
        token_id,
        token: Secret::new("t"),
    });
}

fn sign_out(w: &mut SettingsWindow) {
    w.send(Ev::SignOutRequested { url: SRV.into() });
    w.send(Ev::TokenRevoked {
        url: SRV.into(),
        token_id: 7,
        result: Ok(()),
    });
}

fn db(w: &SettingsWindow, name: &str) -> SyncDatabaseView {
    w.view()
        .sync
        .into_iter()
        .find(|s| s.url == SRV)
        .unwrap()
        .databases
        .into_iter()
        .find(|d| d.name == name)
        .unwrap()
}

fn toggle(w: &mut SettingsWindow, database: &str, option: SyncOption, on: bool) {
    w.send(Ev::SyncOptionToggled {
        server: SRV.into(),
        database: database.into(),
        option,
        on,
    });
}

/// Takes the commands and answers every config write as done, so no write is
/// in flight when the file is reloaded.
fn settle(w: &mut SettingsWindow) {
    for c in w.drain_commands() {
        if let Cmd::WriteConfig { id, .. } = c {
            w.send(Ev::ConfigWritten { id });
        }
    }
    w.drain_commands();
}

fn written(w: &mut SettingsWindow) -> String {
    match w.drain_commands().as_slice() {
        [Cmd::WriteConfig { text, .. }] => text.clone(),
        other => panic!("expected one write, got {other:?}"),
    }
}

fn synced(text: &str) -> Vec<SyncedDatabaseDef> {
    Config::parse(text).unwrap().servers()[0].synced.clone()
}

fn def(database: &str, folded_names: bool, automatic: bool) -> SyncedDatabaseDef {
    SyncedDatabaseDef {
        database: database.into(),
        folded_names,
        automatic,
    }
}

#[test]
fn a_signed_in_server_is_asked_for_its_databases_when_the_window_opens() {
    let mut w = window(DOC);
    w.send(Ev::Opened);
    let commands = w.drain_commands();
    assert!(
        commands.iter().any(|c| matches!(
            c,
            Cmd::FetchSyncDatabases { server, storage: TokenStorage::File, pin: None, .. }
                if server == SRV
        )),
        "{commands:?}"
    );
    let server = &w.view().sync[0];
    assert!(server.loading);
    assert!(server.databases.is_empty());
}

#[test]
fn refreshing_asks_again_under_a_new_request_number() {
    let mut w = window(DOC);
    w.send(Ev::Opened);
    let first = fetched(&mut w);
    w.send(Ev::SyncOptionsRequested { server: SRV.into() });
    let second = fetched(&mut w);
    assert_ne!(first, second);
    // the first answer is out of date
    report(&mut w, first, vec![info("old", None, None, false)]);
    assert!(w.view().sync[0].loading);
    assert_eq!(names(&w), Vec::<String>::new());
    report(&mut w, second, vec![info("new", None, None, false)]);
    assert_eq!(names(&w), ["new"]);
}

#[test]
fn signing_in_asks_for_the_databases() {
    let mut w = window("");
    sign_in(&mut w, "alice", 7);
    fetched(&mut w);
}

#[test]
fn a_guest_server_has_no_sync_options() {
    let doc = "[servers.\"http://srv.test\"]\nguest = true\n";
    let mut w = window(doc);
    assert!(w.view().sync.is_empty());
    w.send(Ev::Opened);
    w.send(Ev::SyncOptionsRequested { server: SRV.into() });
    assert!(w.drain_commands().is_empty());
    toggle(&mut w, "docs", SyncOption::Keep, true);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_server_that_is_not_in_the_config_is_not_asked() {
    let mut w = window(DOC);
    w.send(Ev::SyncOptionsRequested {
        server: "http://other.test".into(),
    });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn the_databases_show_their_export_size_and_what_is_kept() {
    let doc = format!(
        "{DOC}\n[servers.\"http://srv.test\".synced.docs]\nautomatic = true\nfolded_names = false\n"
    );
    let w = listed(
        &doc,
        vec![
            info("media", None, None, false),
            info("docs", Some(1536), Some(true), true),
        ],
    );
    let server = &w.view().sync[0];
    assert!(!server.loading);
    assert_eq!(server.error, None);
    let names: Vec<_> = server.databases.iter().map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["docs", "media"]);

    let docs = db(&w, "docs");
    assert_eq!(docs.export_size, Some(1536));
    assert_eq!(docs.export_size_text, "1.5 KiB");
    assert!(docs.keep);
    assert_eq!(docs.folded_names, Some(false));
    assert!(docs.automatic);
    assert!(docs.options_enabled);

    let media = db(&w, "media");
    assert_eq!(media.export_size, None);
    assert_eq!(media.export_size_text, "");
    assert!(!media.keep);
    assert!(!media.options_enabled);
}

#[test]
fn a_failed_listing_says_why() {
    let mut w = window(DOC);
    w.send(Ev::Opened);
    let request = fetched(&mut w);
    w.send(Ev::SyncDatabasesReported {
        server: SRV.into(),
        request,
        result: Err(Failure::Unreachable),
    });
    let server = &w.view().sync[0];
    assert!(!server.loading);
    assert_eq!(
        server.error.as_ref().unwrap().id,
        "settings-remap-error-suggestions-unreachable"
    );
}

#[test]
fn keeping_a_synced_index_writes_the_mark_and_nothing_else_changes() {
    let mut w = listed(DOC, vec![info("docs", None, None, false)]);
    toggle(&mut w, "docs", SyncOption::Keep, true);
    let text = written(&mut w);
    assert_eq!(
        text,
        format!("{DOC}\n[servers.\"http://srv.test\".synced.docs]\n")
    );
    assert_eq!(synced(&text), [def("docs", true, false)]);
    assert!(db(&w, "docs").keep);
}

#[test]
fn the_options_write_their_keys_of_a_kept_index() {
    let mut w = listed(DOC, vec![info("docs", None, Some(true), true)]);
    toggle(&mut w, "docs", SyncOption::Keep, true);
    w.drain_commands();
    toggle(&mut w, "docs", SyncOption::Automatic, true);
    let text = written(&mut w);
    assert_eq!(synced(&text), [def("docs", true, true)]);
    toggle(&mut w, "docs", SyncOption::FoldedNames, false);
    let text = written(&mut w);
    assert_eq!(synced(&text), [def("docs", false, true)]);
    assert!(text.starts_with(DOC), "{text}");
    let docs = db(&w, "docs");
    assert_eq!(docs.folded_names, Some(false));
    assert!(docs.automatic);
}

#[test]
fn an_option_of_a_database_that_is_not_kept_is_ignored() {
    let mut w = listed(DOC, vec![info("docs", None, Some(true), true)]);
    toggle(&mut w, "docs", SyncOption::Automatic, true);
    toggle(&mut w, "docs", SyncOption::FoldedNames, false);
    assert!(w.drain_commands().is_empty());
    assert!(!db(&w, "docs").automatic);
}

#[test]
fn include_folded_names_is_hidden_without_a_folded_name_stream() {
    let w = listed(
        DOC,
        vec![
            info("plain", None, None, false),
            info("transformed", None, None, true),
            info("built", Some(10), Some(true), true),
            info("built-without", Some(10), Some(false), true),
        ],
    );
    assert_eq!(db(&w, "plain").folded_names, None);
    assert_eq!(db(&w, "transformed").folded_names, Some(true));
    assert_eq!(db(&w, "built").folded_names, Some(true));
    assert_eq!(db(&w, "built-without").folded_names, None);
}

#[test]
fn turning_keep_off_removes_the_mark_and_offers_to_delete_the_index() {
    let doc = format!("{DOC}\n[servers.\"http://srv.test\".synced.docs]\nautomatic = true\n");
    let mut w = listed(&doc, vec![info("docs", None, None, false)]);
    toggle(&mut w, "docs", SyncOption::Keep, false);
    let text = written(&mut w);
    assert_eq!(synced(&text), []);
    assert!(text.starts_with(DOC), "{text}");
    let offer = w.view().pending_sync_index_deletions.remove(0);
    assert_eq!(
        (offer.server.as_str(), offer.database.as_str()),
        (SRV, "docs")
    );
}

#[test]
fn the_index_is_deleted_only_after_confirmation() {
    let doc = format!("{DOC}\n[servers.\"http://srv.test\".synced.docs]\n");
    let mut w = listed(&doc, vec![info("docs", None, None, false)]);
    toggle(&mut w, "docs", SyncOption::Keep, false);
    w.drain_commands();
    assert!(w.drain_commands().is_empty());
    confirm(&mut w, "docs");
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::DeleteSyncedIndex {
            url: SRV.into(),
            username: "alice".into(),
            pin: None,
            database: "docs".into(),
        }]
    );
    assert_eq!(w.view().pending_sync_index_deletions, []);
    // nothing is left to confirm
    confirm(&mut w, "docs");
    assert!(w.drain_commands().is_empty());
}

#[test]
fn declining_keeps_the_synced_index() {
    let doc = format!("{DOC}\n[servers.\"http://srv.test\".synced.docs]\n");
    let mut w = listed(&doc, vec![info("docs", None, None, false)]);
    toggle(&mut w, "docs", SyncOption::Keep, false);
    w.drain_commands();
    w.send(Ev::SyncIndexDeletionDeclined {
        server: SRV.into(),
        database: "docs".into(),
    });
    assert!(w.drain_commands().is_empty());
    assert_eq!(w.view().pending_sync_index_deletions, []);
}

#[test]
fn turning_keep_off_when_it_is_off_offers_nothing() {
    let mut w = listed(DOC, vec![info("docs", None, None, false)]);
    toggle(&mut w, "docs", SyncOption::Keep, false);
    assert!(w.drain_commands().is_empty());
    assert_eq!(w.view().pending_sync_index_deletions, []);
}

#[test]
fn a_marked_database_the_server_no_longer_lists_stays_switchable() {
    let doc = format!("{DOC}\n[servers.\"http://srv.test\".synced.gone]\n");
    let w = listed(&doc, vec![info("docs", None, None, false)]);
    let gone = db(&w, "gone");
    assert!(gone.keep);
    assert_eq!(gone.export_size, None);
}

fn kept_docs() -> String {
    format!("{DOC}\n[servers.\"http://srv.test\".synced.docs]\n")
}

#[test]
fn turning_keep_on_again_drops_the_offer_to_delete_the_index() {
    let mut w = listed(&kept_docs(), vec![info("docs", None, None, false)]);
    toggle(&mut w, "docs", SyncOption::Keep, false);
    toggle(&mut w, "docs", SyncOption::Keep, true);
    w.drain_commands();
    assert_eq!(w.view().pending_sync_index_deletions, []);
    confirm(&mut w, "docs");
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_mark_that_came_back_meanwhile_stops_the_deletion() {
    let mut w = listed(&kept_docs(), vec![info("docs", None, None, false)]);
    toggle(&mut w, "docs", SyncOption::Keep, false);
    settle(&mut w);
    // the file is edited by hand: the mark is there again
    w.send(Ev::ConfigReloaded { text: kept_docs() });
    w.drain_commands();
    assert!(db(&w, "docs").keep);
    confirm(&mut w, "docs");
    assert!(w.drain_commands().is_empty());
}

#[test]
fn two_offers_wait_side_by_side_and_are_answered_by_name() {
    let doc = format!(
        "{}\n[servers.\"http://srv.test\".synced.more]\n",
        kept_docs()
    );
    let mut w = listed(
        &doc,
        vec![
            info("docs", None, None, false),
            info("more", None, None, false),
        ],
    );
    toggle(&mut w, "docs", SyncOption::Keep, false);
    toggle(&mut w, "more", SyncOption::Keep, false);
    w.drain_commands();
    let offers: Vec<_> = w
        .view()
        .pending_sync_index_deletions
        .iter()
        .map(|o| o.database.clone())
        .collect();
    assert_eq!(offers, ["docs", "more"]);
    confirm(&mut w, "docs");
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::DeleteSyncedIndex { database, .. }] if database == "docs"
    ));
    w.send(Ev::SyncIndexDeletionDeclined {
        server: SRV.into(),
        database: "more".into(),
    });
    assert_eq!(w.view().pending_sync_index_deletions, []);
}

#[test]
fn names_the_server_made_up_are_not_listed_and_cannot_be_kept() {
    let mut w = listed(
        DOC,
        vec![
            info("a/b", None, None, false),
            info("../x", None, None, false),
            info("ok", None, None, false),
        ],
    );
    assert_eq!(names(&w), ["ok"]);
    toggle(&mut w, "a/b", SyncOption::Keep, true);
    toggle(&mut w, "../x", SyncOption::Keep, true);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_late_report_after_signing_out_is_ignored() {
    let mut w = window(DOC);
    w.send(Ev::Opened);
    let old = fetched(&mut w);
    sign_out(&mut w);
    w.drain_commands();
    report(&mut w, old, vec![info("docs", None, None, false)]);
    assert_eq!(names(&w), Vec::<String>::new());
    // signing in again asks anew, and the old answer still does not count
    sign_in(&mut w, "alice", 8);
    let new = fetched(&mut w);
    assert_ne!(old, new);
    report(&mut w, old, vec![info("docs", None, None, false)]);
    assert_eq!(names(&w), Vec::<String>::new());
    assert!(w.view().sync[0].loading);
}

#[test]
fn what_one_user_listed_is_not_shown_to_the_next() {
    let mut w = listed(DOC, vec![info("alices", None, None, false)]);
    sign_in(&mut w, "bob", 9);
    assert_eq!(names(&w), Vec::<String>::new());
    let request = fetched(&mut w);
    assert!(w.view().sync[0].loading);
    report(&mut w, request, vec![info("bobs", None, None, false)]);
    assert_eq!(names(&w), ["bobs"]);
}

#[test]
fn a_removed_and_added_server_is_asked_again() {
    let mut w = listed(DOC, vec![info("docs", None, None, false)]);
    w.send(Ev::RemoveServerRequested { url: SRV.into() });
    w.send(Ev::RemoveServerConfirmed {
        delete_synced_indexes: false,
    });
    w.send(Ev::TokenRevoked {
        url: SRV.into(),
        token_id: 7,
        result: Ok(()),
    });
    w.drain_commands();
    assert!(w.view().sync.is_empty());
    sign_in(&mut w, "alice", 10);
    fetched(&mut w);
    assert_eq!(names(&w), Vec::<String>::new());
}

fn changed_certificate(w: &mut SettingsWindow) {
    let fp = |b: u8| Fingerprint::parse(&format!("{b:02x}").repeat(32)).unwrap();
    w.send(Ev::CertificateChanged {
        url: SRV.into(),
        pinned: fp(1),
        presented: fp(2),
    });
}

const PINNED: &str = "[servers.\"http://srv.test\"]\nusername = \"alice\"\ntoken_id = 7\ntoken_storage = \"file\"\ntls_fingerprint = \"0101010101010101010101010101010101010101010101010101010101010101\"\n";

#[test]
fn a_server_with_a_changed_certificate_is_not_asked_and_its_listing_ends() {
    let mut w = window(PINNED);
    w.send(Ev::Opened);
    fetched(&mut w);
    changed_certificate(&mut w);
    assert!(!w.view().sync[0].loading);
    w.send(Ev::SyncOptionsRequested { server: SRV.into() });
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::FetchSyncDatabases { .. }))
    );
    let mut again = window(PINNED);
    changed_certificate(&mut again);
    again.send(Ev::Opened);
    assert!(
        !again
            .drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::FetchSyncDatabases { .. }))
    );
}

#[test]
fn a_marked_database_the_server_does_not_list_keeps_its_stored_folded_names() {
    let doc = format!("{DOC}\n[servers.\"http://srv.test\".synced.gone]\nfolded_names = false\n");
    let w = listed(&doc, vec![info("docs", None, None, false)]);
    assert_eq!(db(&w, "gone").folded_names, None);
}

#[test]
fn entries_written_inline_get_inline_marks_and_stay_intact() {
    let doc = "servers = { \"http://srv.test\" = { username = \"alice\", token_id = 7, token_storage = \"file\" } }\n";
    let mut w = listed(doc, vec![info("docs", None, Some(true), true)]);
    toggle(&mut w, "docs", SyncOption::Keep, true);
    let text = written(&mut w);
    assert_eq!(synced(&text), [def("docs", true, false)]);
    toggle(&mut w, "docs", SyncOption::Automatic, true);
    assert_eq!(synced(&written(&mut w)), [def("docs", true, true)]);
    toggle(&mut w, "docs", SyncOption::Keep, false);
    let text = written(&mut w);
    assert_eq!(synced(&text), []);
    assert_eq!(Config::parse(&text).unwrap().servers()[0].username, "alice");
}

#[test]
fn inline_synced_tables_are_edited_in_place() {
    let doc = format!("{DOC}synced = {{ docs = {{ automatic = true }}, keep = {{}} }}\n");
    let mut w = listed(
        &doc,
        vec![
            info("docs", None, None, false),
            info("keep", None, None, false),
        ],
    );
    toggle(&mut w, "docs", SyncOption::Keep, false);
    let text = written(&mut w);
    assert_eq!(synced(&text), [def("keep", true, false)]);
}

#[test]
fn removing_a_mark_leaves_its_siblings_unknown_keys_and_comments() {
    let doc = format!(
        "{DOC}\n# the docs\n[servers.\"http://srv.test\".synced.docs]\nautomatic = true\n\n# the rest\n[servers.\"http://srv.test\".synced.more]\nfuture = 1 # kept\n"
    );
    let mut w = listed(
        &doc,
        vec![
            info("docs", None, None, false),
            info("more", None, None, false),
        ],
    );
    toggle(&mut w, "docs", SyncOption::Keep, false);
    let text = written(&mut w);
    assert_eq!(synced(&text), [def("more", true, false)]);
    assert!(text.contains("future = 1 # kept"), "{text}");
    assert!(text.contains("# the rest"), "{text}");
    assert!(text.contains("extra = \"kept\""), "{text}");
    assert!(text.contains("future_key = \"kept\""), "{text}");
}

#[test]
fn the_last_mark_removed_is_what_the_cli_leaves_behind() {
    let doc = kept_docs();
    let mut w = listed(&doc, vec![info("docs", None, None, false)]);
    toggle(&mut w, "docs", SyncOption::Keep, false);
    let text = written(&mut w);
    assert_eq!(text, Config::without_synced(&doc, SRV, "docs").unwrap());
}

#[test]
fn a_name_with_a_dot_is_quoted() {
    let mut w = listed(DOC, vec![info("a.b", None, None, false)]);
    toggle(&mut w, "a.b", SyncOption::Keep, true);
    let text = written(&mut w);
    assert!(text.contains("synced.\"a.b\""), "{text}");
    assert_eq!(synced(&text), [def("a.b", true, false)]);
}

#[test]
fn a_failed_deletion_is_shown_until_the_next_try() {
    let mut w = listed(&kept_docs(), vec![info("docs", None, None, false)]);
    w.send(Ev::SyncIndexDeletionFailed {
        server: SRV.into(),
        database: "docs".into(),
    });
    let error = w.view().sync[0].deletion_error.clone().unwrap();
    assert_eq!(error.id, "settings-servers-sync-delete-failed");
    w.send(Ev::SyncOptionsRequested { server: SRV.into() });
    assert_eq!(w.view().sync[0].deletion_error, None);
}

#[test]
fn the_mark_may_come_back_under_another_spelling_of_the_url() {
    let respelled = kept_docs().replace("http://srv.test", "http://SRV.test/");
    let mut w = listed(&kept_docs(), vec![info("docs", None, None, false)]);
    toggle(&mut w, "docs", SyncOption::Keep, false);
    w.drain_commands();
    w.send(Ev::AddDatabase);
    w.send(Ev::ConfigReloaded { text: respelled });
    assert_eq!(w.view().pending_sync_index_deletions, []);
    confirm(&mut w, "docs");
    assert!(!w.drain_commands().iter().any(|c| matches!(
        c,
        locate64_core::settings_window::SettingsWindowCommand::DeleteSyncedIndex { .. }
            | locate64_core::settings_window::SettingsWindowCommand::DeleteSyncedIndexes { .. }
    )));
}

#[test]
fn a_mark_that_returns_takes_its_offer_off_the_screen() {
    let mut w = listed(&kept_docs(), vec![info("docs", None, None, false)]);
    toggle(&mut w, "docs", SyncOption::Keep, false);
    settle(&mut w);
    w.send(Ev::ConfigReloaded { text: kept_docs() });
    assert_eq!(w.view().pending_sync_index_deletions, []);
}

#[test]
fn keeping_off_again_after_the_mark_returned_offers_once() {
    let mut w = listed(&kept_docs(), vec![info("docs", None, None, false)]);
    toggle(&mut w, "docs", SyncOption::Keep, false);
    settle(&mut w);
    w.send(Ev::ConfigReloaded { text: kept_docs() });
    w.drain_commands();
    toggle(&mut w, "docs", SyncOption::Keep, false);
    assert_eq!(w.view().pending_sync_index_deletions.len(), 1);
}

#[test]
fn a_server_a_reload_brings_is_asked_for_its_databases() {
    let mut w = window("");
    w.send(Ev::Opened);
    w.drain_commands();
    w.send(Ev::ConfigReloaded { text: DOC.into() });
    fetched(&mut w);
}

#[test]
fn a_reload_that_changes_the_user_asks_again() {
    let mut w = listed(DOC, vec![info("docs", None, None, false)]);
    w.send(Ev::ConfigReloaded {
        text: DOC.replace("alice", "bob"),
    });
    fetched(&mut w);
    assert_eq!(names(&w), Vec::<String>::new());
}

#[test]
fn a_reload_that_changes_nothing_for_the_server_does_not_ask_again() {
    let mut w = listed(DOC, vec![info("docs", None, None, false)]);
    w.send(Ev::ConfigReloaded {
        text: format!("{DOC}\n# touched\n"),
    });
    assert!(
        !w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::FetchSyncDatabases { .. }))
    );
    assert_eq!(names(&w), ["docs"]);
}

fn failed_deletion(w: &mut SettingsWindow) {
    toggle(w, "docs", SyncOption::Keep, false);
    confirm(w, "docs");
    w.drain_commands();
    w.send(Ev::SyncIndexDeletionFailed {
        server: SRV.into(),
        database: "docs".into(),
    });
    assert!(w.view().sync[0].deletion_error.is_some());
}

#[test]
fn a_failed_deletion_is_not_shown_once_the_database_is_kept_again() {
    let mut w = listed(&kept_docs(), vec![info("docs", None, None, false)]);
    failed_deletion(&mut w);
    toggle(&mut w, "docs", SyncOption::Keep, true);
    assert_eq!(w.view().sync[0].deletion_error, None);
}

#[test]
fn a_failed_deletion_is_not_shown_once_a_later_deletion_is_confirmed() {
    let mut w = listed(&kept_docs(), vec![info("docs", None, None, false)]);
    failed_deletion(&mut w);
    toggle(&mut w, "docs", SyncOption::Keep, true);
    toggle(&mut w, "docs", SyncOption::Keep, false);
    w.send(Ev::SyncIndexDeletionFailed {
        server: SRV.into(),
        database: "docs".into(),
    });
    confirm(&mut w, "docs");
    assert_eq!(w.view().sync[0].deletion_error, None);
}

fn written_id(w: &mut SettingsWindow) -> u64 {
    w.drain_commands()
        .into_iter()
        .find_map(|c| match c {
            Cmd::WriteConfig { id, .. } => Some(id),
            _ => None,
        })
        .expect("a write")
}

#[test]
fn a_refused_write_keeps_the_offer_to_delete_the_synced_index() {
    let mut w = listed(&kept_docs(), vec![info("docs", None, None, false)]);
    toggle(&mut w, "docs", SyncOption::Keep, false);
    assert_eq!(w.view().pending_sync_index_deletions.len(), 1);
    let id = written_id(&mut w);
    w.send(Ev::ConfigWriteRefused {
        id,
        current: format!("outside_key = 1\n{}", kept_docs()),
    });
    assert_eq!(w.view().pending_sync_index_deletions.len(), 1);
}

#[test]
fn a_refused_write_keeps_the_listing_of_a_server_only_the_write_has() {
    let mut w = window("");
    w.send(Ev::Opened);
    w.drain_commands();
    sign_in(&mut w, "alice", 7);
    let commands = w.drain_commands();
    let request = commands
        .iter()
        .find_map(|c| match c {
            Cmd::FetchSyncDatabases { request, .. } => Some(*request),
            _ => None,
        })
        .expect("fetch");
    let id = commands
        .iter()
        .find_map(|c| match c {
            Cmd::WriteConfig { id, .. } => Some(*id),
            _ => None,
        })
        .expect("write");
    report(&mut w, request, vec![info("docs", None, None, false)]);
    w.send(Ev::ConfigWriteRefused {
        id,
        current: "outside_key = 1\n".into(),
    });
    assert_eq!(names(&w), ["docs"]);
}
