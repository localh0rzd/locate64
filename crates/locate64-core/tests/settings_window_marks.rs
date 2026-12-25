//! "Saved" and "Saving" marks of the settings model (spec `settings-save`,
//! "Saving").

use locate64_core::search_window::Language;
use locate64_core::settings_window::{
    AdminCall, AdminFailure, AdminOutcome, FieldId, Platform, SaveMark, SavedKey, ScheduleRequest,
    Secret, ServerDatabaseAction, ServerGlobalExclusions, SettingsCategory, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev, SyncDatabaseInfo, SyncOption, Theme,
    WebLinkScope, WebLinkText, WebLinksFailure,
};
use locate64_core::{Fingerprint, TransformPreset};

fn native(doc: &str) -> SettingsWindow {
    SettingsWindow::new(
        doc,
        Platform {
            native_thumbnails: true,
            ..Platform::default()
        },
    )
    .unwrap()
}

fn writes(w: &mut SettingsWindow) -> Vec<u64> {
    w.drain_commands()
        .iter()
        .filter_map(|c| match c {
            Cmd::WriteConfig { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

fn mark(w: &SettingsWindow, key: SavedKey) -> Option<SaveMark> {
    w.view().mark(&key)
}

fn seq(mark: Option<SaveMark>) -> u64 {
    match mark {
        Some(SaveMark::Saved { seq }) => seq,
        other => panic!("not saved: {other:?}"),
    }
}

#[test]
fn a_choice_is_marked_saved_once_the_file_has_it() {
    let mut w = native("");
    w.send(Ev::ThemeChosen(Theme::Dark));
    let id = writes(&mut w)[0];
    assert_eq!(mark(&w, SavedKey::Theme), None);
    w.send(Ev::ConfigWritten { id });
    seq(mark(&w, SavedKey::Theme));
    assert_eq!(mark(&w, SavedKey::Language), None);
}

/// Sends the event, then answers every write it made.
fn save(w: &mut SettingsWindow, ev: Ev) {
    w.send(ev);
    land(w);
}

fn land(w: &mut SettingsWindow) {
    for id in writes(w) {
        w.send(Ev::ConfigWritten { id });
    }
}

const DB: &str = "[databases.d]\n\n[[databases.d.roots]]\nscan_path = \"/a\"\nexclude = [\"x/\"]\n";

fn scan_path(w: &SettingsWindow) -> FieldId {
    FieldId::ScanPath(w.view().databases[0].roots[0].id)
}

fn type_in(w: &mut SettingsWindow, field: FieldId, value: &str) {
    w.send(Ev::FieldEdited {
        field,
        value: value.into(),
    });
}

#[test]
fn a_second_save_of_a_field_gives_a_new_mark() {
    let mut w = native("");
    save(&mut w, Ev::ThemeChosen(Theme::Dark));
    let first = seq(mark(&w, SavedKey::Theme));
    save(&mut w, Ev::ThemeChosen(Theme::Light));
    assert!(seq(mark(&w, SavedKey::Theme)) > first);
    // choosing what is there saves nothing
    let second = seq(mark(&w, SavedKey::Theme));
    w.send(Ev::ThemeChosen(Theme::Light));
    assert_eq!(seq(mark(&w, SavedKey::Theme)), second);
}

#[test]
fn a_committed_field_is_marked_and_the_ones_beside_it_are_not() {
    let mut w = native(DB);
    let field = scan_path(&w);
    type_in(&mut w, field.clone(), "/b");
    w.send(Ev::FieldCommitted {
        field: field.clone(),
    });
    land(&mut w);
    seq(mark(&w, SavedKey::Field(field)));
    assert_eq!(w.view().marks.len(), 1);
}

#[test]
fn a_failed_write_gives_no_mark_until_a_later_write_lands_with_the_change() {
    let mut w = native(DB);
    let field = scan_path(&w);
    let key = SavedKey::Field(field.clone());
    type_in(&mut w, field.clone(), "/b");
    w.send(Ev::FieldCommitted {
        field: field.clone(),
    });
    let id = writes(&mut w)[0];
    w.send(Ev::ConfigWriteFailed { id });
    assert_eq!(mark(&w, key.clone()), None);
    save(&mut w, Ev::FieldCommitted { field });
    seq(mark(&w, key));
}

#[test]
fn a_change_carried_by_the_next_write_is_marked_when_that_one_lands() {
    let mut w = native("");
    w.send(Ev::ThemeChosen(Theme::Dark));
    let first = writes(&mut w)[0];
    w.send(Ev::LanguageChosen(Some(Language::De)));
    let second = writes(&mut w)[0];
    w.send(Ev::ConfigWriteFailed { id: first });
    assert_eq!(w.view().marks.len(), 0);
    w.send(Ev::ConfigWritten { id: second });
    seq(mark(&w, SavedKey::Theme));
    seq(mark(&w, SavedKey::Language));
}

#[test]
fn a_refused_write_marks_when_the_write_that_replaces_it_lands() {
    let mut w = native("");
    w.send(Ev::ThemeChosen(Theme::Dark));
    let first = writes(&mut w)[0];
    w.send(Ev::ConfigWriteRefused {
        id: first,
        current: "other = 1\n".into(),
    });
    assert_eq!(mark(&w, SavedKey::Theme), None);
    land(&mut w);
    seq(mark(&w, SavedKey::Theme));
}

#[test]
fn an_outside_change_is_not_marked_and_takes_a_mark_away() {
    let mut w = native(DB);
    w.send(Ev::ConfigReloaded {
        text: format!("[appearance]\ntheme = \"dark\"\n{DB}"),
    });
    assert_eq!(w.view().marks.len(), 0);
    save(&mut w, Ev::ThemeChosen(Theme::Light));
    seq(mark(&w, SavedKey::Theme));
    w.send(Ev::ConfigReloaded { text: DB.into() });
    assert_eq!(mark(&w, SavedKey::Theme), None);
}

#[test]
fn typing_again_takes_the_mark_away_and_it_stays_away() {
    let mut w = native(DB);
    let field = scan_path(&w);
    let key = SavedKey::Field(field.clone());
    type_in(&mut w, field.clone(), "/b");
    w.send(Ev::FieldCommitted {
        field: field.clone(),
    });
    let id = writes(&mut w)[0];
    // typed before the answer
    type_in(&mut w, field.clone(), "/c");
    w.send(Ev::ConfigWritten { id });
    assert_eq!(mark(&w, key.clone()), None);
    type_in(&mut w, field, "/b");
    assert_eq!(mark(&w, key), None);
}

#[test]
fn a_refused_value_is_not_marked() {
    let mut w = native(DB);
    let database = w.view().databases[0].id;
    let field = FieldId::DatabaseName(database);
    type_in(&mut w, field.clone(), "");
    save(
        &mut w,
        Ev::FieldCommitted {
            field: field.clone(),
        },
    );
    assert_eq!(mark(&w, SavedKey::Field(field)), None);
}

#[test]
fn a_new_exclusion_is_marked_on_its_row() {
    let mut w = native(DB);
    let root = w.view().databases[0].roots[0].id;
    let key = |glob: &str| SavedKey::Exclusion {
        root,
        glob: glob.into(),
    };
    save(
        &mut w,
        Ev::ExcludeAdded {
            root,
            glob: "y/".into(),
        },
    );
    seq(mark(&w, key("y/")));
    assert_eq!(mark(&w, key("x/")), None);
    save(&mut w, Ev::ExcludeRemoved { root, index: 1 });
    assert_eq!(w.view().marks.len(), 0);
}

#[test]
fn check_boxes_choices_and_the_general_page_are_marked() {
    let mut w = native(DB);
    let database = w.view().databases[0].id;
    let root = w.view().databases[0].roots[0].id;
    save(
        &mut w,
        Ev::OneFilesystemSet {
            database,
            value: false,
        },
    );
    save(
        &mut w,
        Ev::TransformChosen {
            database,
            choice: TransformPreset::AccentFolding,
        },
    );
    save(&mut w, Ev::RootGlobalExcludeSet { root, value: false });
    save(
        &mut w,
        Ev::GlobalExcludeAdded {
            pattern: "z/".into(),
        },
    );
    save(&mut w, Ev::ThumbnailSlowLinkToggled(true));
    w.send(Ev::HistoryLimitEdited("7".into()));
    save(&mut w, Ev::HistoryLimitCommitted);
    w.send(Ev::ThumbnailNetworkLimitEdited("8".into()));
    save(&mut w, Ev::ThumbnailNetworkLimitCommitted);
    save(
        &mut w,
        Ev::ThumbnailMountLimitSet {
            mount: "/mnt".into(),
            limit: "9".into(),
        },
    );
    for key in [
        SavedKey::OneFilesystem(database),
        SavedKey::Transform(database),
        SavedKey::RootGlobalExclude(root),
        SavedKey::GlobalExclusions,
        SavedKey::SlowLink,
        SavedKey::Field(FieldId::HistoryLimit),
        SavedKey::Field(FieldId::NetworkLimit),
        SavedKey::MountLimit("/mnt".into()),
    ] {
        seq(mark(&w, key));
    }
}

#[test]
fn a_new_database_marks_the_field_that_was_typed_not_the_whole_row() {
    let mut w = native("");
    w.send(Ev::AddDatabase);
    let database = w.view().databases[0].id;
    w.send(Ev::AddRoot { database });
    land(&mut w);
    let field = scan_path(&w);
    type_in(&mut w, field.clone(), "/a");
    w.send(Ev::FieldCommitted {
        field: field.clone(),
    });
    land(&mut w);
    seq(mark(&w, SavedKey::Field(field)));
    assert_eq!(w.view().marks.len(), 1);
}

const SRV: &str = "http://srv.test";
const SERVER: &str =
    "[servers.\"http://srv.test\"]\nusername = \"admin\"\ntoken_id = 1\ntoken_storage = \"file\"\n";

#[test]
fn a_remap_rule_is_marked_when_added_edited_and_moved() {
    let mut w = native(SERVER);
    let key = |from: &str| SavedKey::RemapRule {
        server: SRV.into(),
        from: from.into(),
        to: "/t".into(),
    };
    for from in ["/a", "/b"] {
        save(
            &mut w,
            Ev::RemapRuleAdded {
                server: SRV.into(),
                from: from.into(),
                to: "/t".into(),
            },
        );
    }
    let first = seq(mark(&w, key("/a")));
    save(
        &mut w,
        Ev::RemapRuleMoved {
            server: SRV.into(),
            index: 0,
            to_index: 1,
        },
    );
    assert!(seq(mark(&w, key("/a"))) > first);
    save(
        &mut w,
        Ev::RemapRuleEdited {
            server: SRV.into(),
            index: 0,
            from: "/c".into(),
            to: "/t".into(),
        },
    );
    seq(mark(&w, key("/c")));
}

#[test]
fn the_web_marks_a_preference_at_once() {
    let mut w = SettingsWindow::new(
        "",
        Platform {
            web: true,
            ..Platform::default()
        },
    )
    .unwrap();
    w.send(Ev::ThemeChosen(Theme::Dark));
    seq(mark(&w, SavedKey::Theme));
}

fn admin() -> SettingsWindow {
    SettingsWindow::new(
        "",
        Platform {
            web: true,
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap()
}

fn call(w: &mut SettingsWindow) -> AdminCall {
    w.drain_commands()
        .iter()
        .find_map(|c| match c {
            Cmd::AdminRequest { action, .. } => Some(action.call()),
            _ => None,
        })
        .expect("an admin call")
}

fn respond(w: &mut SettingsWindow, call: AdminCall, result: Result<AdminOutcome, AdminFailure>) {
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call,
        result,
    });
}

fn public_url(url: &str) -> AdminOutcome {
    AdminOutcome::PublicUrl {
        url: Some(url.into()),
        locked: false,
        warning_http: false,
    }
}

fn set_url(w: &mut SettingsWindow, url: &str) -> AdminCall {
    w.send(Ev::AdminPublicUrlEdited {
        server: SRV.into(),
        url: url.into(),
    });
    w.send(Ev::AdminPublicUrlSet {
        server: SRV.into(),
        url: url.into(),
    });
    call(w)
}

#[test]
fn a_server_write_is_saving_until_answered_then_saved_or_not() {
    let mut w = admin();
    let key = || SavedKey::PublicUrl { server: SRV.into() };
    let set = set_url(&mut w, "https://a.test");
    assert_eq!(mark(&w, key()), Some(SaveMark::Saving));
    respond(&mut w, set, Ok(public_url("https://a.test")));
    let first = seq(mark(&w, key()));
    let set = set_url(&mut w, "https://b.test");
    assert_eq!(mark(&w, key()), Some(SaveMark::Saving));
    respond(&mut w, set, Err(AdminFailure::ServerError));
    assert_eq!(mark(&w, key()), None);
    // the address is read again
    w.drain_commands();
    let set = set_url(&mut w, "https://c.test");
    respond(&mut w, set, Ok(public_url("https://c.test")));
    assert!(seq(mark(&w, key())) > first);
}

#[test]
fn the_guest_switch_and_a_users_disabled_box_are_marked() {
    let mut w = admin();
    w.send(Ev::AdminGuestAccessSet {
        server: SRV.into(),
        enabled: true,
    });
    let guest = call(&mut w);
    let key = SavedKey::GuestAccess { server: SRV.into() };
    assert_eq!(mark(&w, key.clone()), Some(SaveMark::Saving));
    respond(
        &mut w,
        guest,
        Ok(AdminOutcome::GuestAccess {
            enabled: true,
            locked: false,
            has_access: None,
        }),
    );
    seq(mark(&w, key));
    w.send(Ev::AdminUserDisabledSet {
        server: SRV.into(),
        name: "bob".into(),
        disabled: true,
    });
    let disable = call(&mut w);
    let key = SavedKey::UserDisabled {
        server: SRV.into(),
        name: "bob".into(),
    };
    assert_eq!(mark(&w, key.clone()), Some(SaveMark::Saving));
    respond(&mut w, disable, Ok(AdminOutcome::Done));
    seq(mark(&w, key));
}

fn links(w: &mut SettingsWindow) {
    w.send(Ev::CategoryChosen(SettingsCategory::WebLinks));
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: Vec::new(),
        own: vec![WebLinkText::new("/a", "https://a.test")],
    });
    w.drain_commands();
}

fn stored(w: &mut SettingsWindow, result: Result<(), WebLinksFailure>) {
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: WebLinkScope::Own,
        result,
    });
}

#[test]
fn a_web_link_row_is_saving_until_stored() {
    let mut w = SettingsWindow::new(
        "",
        Platform {
            web: true,
            remap_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    links(&mut w);
    let id = w.view().web_links.unwrap().servers[0].own.rows[0].id;
    let row = SavedKey::WebLink {
        server: SRV.into(),
        scope: WebLinkScope::Own,
        id,
    };
    let list = SavedKey::WebLinks {
        server: SRV.into(),
        scope: WebLinkScope::Own,
    };
    let edit = |w: &mut SettingsWindow, url: &str| {
        w.send(Ev::WebLinkEdited {
            server: SRV.into(),
            scope: WebLinkScope::Own,
            id,
            prefix: "/a".into(),
            url: url.into(),
        })
    };
    edit(&mut w, "https://b.test");
    assert_eq!(mark(&w, row.clone()), Some(SaveMark::Saving));
    assert_eq!(mark(&w, list.clone()), Some(SaveMark::Saving));
    stored(&mut w, Ok(()));
    seq(mark(&w, row.clone()));
    assert_eq!(mark(&w, list), None);
    edit(&mut w, "https://c.test");
    stored(&mut w, Err(WebLinksFailure::Failed));
    assert_eq!(mark(&w, row), None);
}

#[test]
fn the_schedule_is_saving_until_the_timer_has_it() {
    let mut w = SettingsWindow::new(
        "",
        Platform {
            schedule_backend: true,
            ..Platform::default()
        },
    )
    .unwrap();
    let request = ScheduleRequest::Daily {
        time: "03:00".into(),
    };
    w.send(Ev::ScheduleTextEdited {
        request: request.clone(),
    });
    w.send(Ev::ScheduleSetRequested { request });
    assert_eq!(mark(&w, SavedKey::Schedule), Some(SaveMark::Saving));
    w.send(Ev::ScheduleChanged { result: Ok(()) });
    seq(mark(&w, SavedKey::Schedule));
}

#[test]
fn closing_the_window_drops_the_marks() {
    let mut w = native("");
    save(&mut w, Ev::ThemeChosen(Theme::Dark));
    w.send(Ev::SettingsClosed);
    assert_eq!(w.view().marks.len(), 0);
}

#[test]
fn of_two_server_writes_of_one_box_only_the_last_answer_counts() {
    let mut w = admin();
    let key = SavedKey::UserDisabled {
        server: SRV.into(),
        name: "bob".into(),
    };
    let toggle = |w: &mut SettingsWindow, disabled| {
        w.send(Ev::AdminUserDisabledSet {
            server: SRV.into(),
            name: "bob".into(),
            disabled,
        });
        call(w)
    };
    let off = toggle(&mut w, true);
    let on = toggle(&mut w, false);
    respond(&mut w, off, Ok(AdminOutcome::Done));
    assert_eq!(mark(&w, key.clone()), Some(SaveMark::Saving));
    respond(&mut w, on, Err(AdminFailure::ServerError));
    assert_eq!(mark(&w, key), None);
}

#[test]
fn a_server_that_is_signed_out_of_has_no_marks() {
    let mut w = admin();
    let set = set_url(&mut w, "https://a.test");
    respond(&mut w, set, Err(AdminFailure::NotSignedIn));
    assert_eq!(w.view().marks.len(), 0);
}

#[test]
fn a_servers_global_exclusions_are_saving_until_answered() {
    let mut w = admin();
    w.send(Ev::ServerDatabasesRequested { server: SRV.into() });
    let exclusions = |patterns: &[&str]| {
        AdminOutcome::ServerExclusions(ServerGlobalExclusions {
            patterns: patterns.iter().map(|p| p.to_string()).collect(),
            managed_by: None,
        })
    };
    respond(
        &mut w,
        AdminCall::Databases(ServerDatabaseAction::GetExclude),
        Ok(exclusions(&[])),
    );
    w.drain_commands();
    w.send(Ev::ServerGlobalExcludeAdded {
        server: SRV.into(),
        pattern: "a/".into(),
    });
    let set = call(&mut w);
    let key = SavedKey::ServerExclusions { server: SRV.into() };
    assert_eq!(mark(&w, key.clone()), Some(SaveMark::Saving));
    respond(&mut w, set, Ok(exclusions(&["a/"])));
    seq(mark(&w, key));
}

#[test]
fn a_sync_option_is_marked_on_its_check_box() {
    let mut w = native(SERVER);
    w.send(Ev::SyncOptionsRequested { server: SRV.into() });
    let request = w
        .drain_commands()
        .iter()
        .find_map(|c| match c {
            Cmd::FetchSyncDatabases { request, .. } => Some(*request),
            _ => None,
        })
        .unwrap();
    w.send(Ev::SyncDatabasesReported {
        server: SRV.into(),
        request,
        result: Ok(vec![SyncDatabaseInfo {
            name: "m".into(),
            export_size: None,
            has_folded_names: None,
            has_transform: false,
        }]),
    });
    save(
        &mut w,
        Ev::SyncOptionToggled {
            server: SRV.into(),
            database: "m".into(),
            option: SyncOption::Keep,
            on: true,
        },
    );
    let key = |option| SavedKey::SyncOption {
        server: SRV.into(),
        database: "m".into(),
        option,
    };
    seq(mark(&w, key(SyncOption::Keep)));
    assert_eq!(mark(&w, key(SyncOption::Automatic)), None);
}

#[test]
fn the_ids_hosts_build_by_hand() {
    assert_eq!(SavedKey::Field(FieldId::HistoryLimit).id(), "history-limit");
    let key = SavedKey::WebLink {
        server: SRV.into(),
        scope: WebLinkScope::Admin,
        id: 3,
    };
    assert_eq!(key.id(), "web-link\nhttp://srv.test\nadmin\n3");
}

/// A window with the sync options of the Database `m`, kept and automatic.
fn synced() -> SettingsWindow {
    let mut w = native(&format!(
        "{SERVER}\n[servers.\"{SRV}\".synced.m]\nautomatic = true\n"
    ));
    w.send(Ev::SyncOptionsRequested { server: SRV.into() });
    let request = w
        .drain_commands()
        .iter()
        .find_map(|c| match c {
            Cmd::FetchSyncDatabases { request, .. } => Some(*request),
            _ => None,
        })
        .unwrap();
    w.send(Ev::SyncDatabasesReported {
        server: SRV.into(),
        request,
        result: Ok(vec![SyncDatabaseInfo {
            name: "m".into(),
            export_size: None,
            has_folded_names: Some(true),
            has_transform: false,
        }]),
    });
    w.drain_commands();
    w
}

#[test]
fn only_the_check_box_that_was_clicked_is_marked() {
    let mut w = synced();
    w.send(Ev::SyncOptionToggled {
        server: SRV.into(),
        database: "m".into(),
        option: SyncOption::Keep,
        on: false,
    });
    assert_eq!(w.view().marks.len(), 0, "only asked so far");
    save(
        &mut w,
        Ev::SyncIndexRemovalConfirmed {
            server: SRV.into(),
            database: "m".into(),
            delete_index: false,
        },
    );
    let keep = SavedKey::SyncOption {
        server: SRV.into(),
        database: "m".into(),
        option: SyncOption::Keep,
    };
    seq(mark(&w, keep));
    assert_eq!(w.view().marks.len(), 1);
}

#[test]
fn a_transform_choice_marks_the_choice_and_not_the_id_field() {
    let mut w = native(&DB.replace("[databases.d]", "[databases.d]\ntransform = \"Lower\""));
    let database = w.view().databases[0].id;
    save(
        &mut w,
        Ev::TransformChosen {
            database,
            choice: TransformPreset::AccentFolding,
        },
    );
    seq(mark(&w, SavedKey::Transform(database)));
    assert_eq!(w.view().marks.len(), 1);
}

#[test]
fn opening_the_window_again_shows_no_mark_that_arrived_while_it_was_closed() {
    for open in [
        Ev::SettingsOpened { category: None },
        Ev::CategoryChosen(SettingsCategory::General),
        Ev::WindowStateRestored {
            state: "cat=general".into(),
        },
    ] {
        let mut w = admin();
        w.send(Ev::SettingsOpened { category: None });
        let set = set_url(&mut w, "https://a.test");
        w.send(Ev::SettingsClosed);
        respond(&mut w, set, Ok(public_url("https://a.test")));
        w.send(open.clone());
        assert_eq!(w.view().marks.len(), 0, "{open:?}");
        // one that is open keeps them
        let set = set_url(&mut w, "https://b.test");
        respond(&mut w, set, Ok(public_url("https://b.test")));
        w.send(open);
        seq(mark(&w, SavedKey::PublicUrl { server: SRV.into() }));
    }
}

#[test]
fn an_exclusion_is_found_by_its_field_id_too() {
    let mut w = native(DB);
    let root = w.view().databases[0].roots[0].id;
    save(
        &mut w,
        Ev::ExcludeAdded {
            root,
            glob: "y/".into(),
        },
    );
    let by_field = SavedKey::Field(FieldId::Exclude(root, 1));
    seq(mark(&w, by_field));
    assert_eq!(mark(&w, SavedKey::Field(FieldId::Exclude(root, 0))), None);
}

/// A window with the own Web link `/a` to `https://a.test`, and its row.
fn with_a_link() -> (SettingsWindow, u64) {
    let mut w = SettingsWindow::new(
        "",
        Platform {
            web: true,
            remap_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    links(&mut w);
    let id = w.view().web_links.unwrap().servers[0].own.rows[0].id;
    (w, id)
}

#[test]
fn a_link_put_back_after_a_lost_answer_is_saving_and_then_saved() {
    let (mut w, id) = with_a_link();
    let row = SavedKey::WebLink {
        server: SRV.into(),
        scope: WebLinkScope::Own,
        id,
    };
    let edit = |w: &mut SettingsWindow, url: &str| {
        w.send(Ev::WebLinkEdited {
            server: SRV.into(),
            scope: WebLinkScope::Own,
            id,
            prefix: "/a".into(),
            url: url.into(),
        })
    };
    edit(&mut w, "https://b.test");
    stored(&mut w, Err(WebLinksFailure::Failed));
    edit(&mut w, "https://a.test");
    assert_eq!(mark(&w, row.clone()), Some(SaveMark::Saving));
    stored(&mut w, Ok(()));
    seq(mark(&w, row));
}

#[test]
fn a_change_found_while_signing_in_leaves_nothing_saving() {
    let mut w = SettingsWindow::new(
        SERVER,
        Platform {
            admin_servers: vec![SRV.into()],
            ..Platform::default()
        },
    )
    .unwrap();
    let pin = Fingerprint::parse(&"01".repeat(32)).unwrap();
    w.send(Ev::SignInSubmitted {
        url: SRV.into(),
        username: "admin".into(),
        password: Secret::new("x"),
    });
    w.send(Ev::CertificateUntrusted {
        url: SRV.into(),
        fingerprint: pin.clone(),
    });
    w.send(Ev::TrustCertificateConfirmed {
        url: SRV.into(),
        fingerprint: pin.clone(),
    });
    // the file has that pin meanwhile
    w.send(Ev::ConfigReloaded {
        text: format!("{SERVER}tls_fingerprint = \"{pin}\"\n"),
    });
    w.drain_commands();
    set_url(&mut w, "https://a.test");
    w.send(Ev::CertificateChanged {
        url: SRV.into(),
        pinned: pin,
        presented: Fingerprint::parse(&"02".repeat(32)).unwrap(),
    });
    assert_eq!(w.view().marks.len(), 0);
}
