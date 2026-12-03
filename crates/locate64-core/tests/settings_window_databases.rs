//! Databases and Roots section of the settings model.

use crate::common::portable_roots;
use locate64_core::Config;
use locate64_core::settings_window::{
    DatabaseRowId, ExcludePreset, FieldId, PickTarget, Platform, RootRowId, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev,
};

const DOC: &str = r#"# my locate64 config
future_key = "kept"

# the media disk
[databases.media]
one_filesystem = false # keep going

[[databases.media.roots]]
scan_path = "/data/media" # the disk
published_path = "/mnt/tank/media"
exclude = ["**/tmp"]

[databases.docs]

[[databases.docs.roots]]
scan_path = "/home/me/docs"
"#;

fn window() -> SettingsWindow {
    SettingsWindow::new(&portable_roots(DOC), Platform::default()).unwrap()
}

fn db(w: &SettingsWindow, name: &str) -> DatabaseRowId {
    w.view()
        .databases
        .iter()
        .find(|d| d.name == name)
        .unwrap()
        .id
}

fn root(w: &SettingsWindow, name: &str, index: usize) -> RootRowId {
    w.view()
        .databases
        .iter()
        .find(|d| d.name == name)
        .unwrap()
        .roots[index]
        .id
}

fn edit(w: &mut SettingsWindow, field: FieldId, value: &str) {
    w.send(Ev::FieldEdited {
        field,
        value: value.into(),
    });
}

fn written(w: &mut SettingsWindow) -> String {
    match w.drain_commands().as_slice() {
        [Cmd::WriteConfig { text, .. }] => text.clone(),
        other => panic!("expected one write, got {other:?}"),
    }
}

fn apply(w: &mut SettingsWindow) -> String {
    assert!(w.view().apply_enabled, "{:#?}", w.view().databases);
    w.send(Ev::Apply);
    written(w)
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[test]
fn picking_a_folder_for_a_new_root_fills_both_paths() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::AddRootByPickingRequested { database: docs });
    assert_eq!(
        w.drain_commands(),
        [Cmd::PickFolder {
            target: PickTarget::NewRoot(docs)
        }]
    );
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(docs),
        path: "/srv/books".into(),
    });
    let view = w.view();
    let added = &view.databases[1].roots[1];
    assert_eq!(added.scan_path, "/srv/books");
    assert_eq!(added.published_path, "/srv/books");
    assert!(added.published_is_default);

    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    let roots = config.database("docs").unwrap().roots();
    assert_eq!(roots[1].scan_path().to_str(), Some("/srv/books"));
    assert_eq!(roots[1].published_path(), "/srv/books");
    // an unedited Published path is not written
    assert!(!text.contains("published_path = \"/srv/books\""));
    // comments and unknown keys survive, the untouched Root is as it was
    assert!(text.contains("# my locate64 config"));
    assert!(text.contains("future_key = \"kept\""));
    assert!(text.contains("scan_path = \"/data/media\" # the disk"));
}

#[test]
fn picking_a_folder_for_an_existing_root_replaces_its_scan_path() {
    let mut w = window();
    let r = root(&w, "docs", 0);
    w.send(Ev::PickFolderRequested { root: r });
    assert_eq!(
        w.drain_commands(),
        [Cmd::PickFolder {
            target: PickTarget::Root(r)
        }]
    );
    w.send(Ev::FolderPicked {
        target: PickTarget::Root(r),
        path: "/home/me/papers".into(),
    });
    let view = w.view();
    assert_eq!(view.databases[1].roots[0].scan_path, "/home/me/papers");
    assert_eq!(view.databases[1].roots[0].published_path, "/home/me/papers");
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[test]
fn editing_the_scan_path_updates_only_an_unedited_published_path() {
    let mut w = window();
    let docs_root = root(&w, "docs", 0);
    edit(&mut w, FieldId::ScanPath(docs_root), "/home/me/docs2");
    let view = w.view();
    assert_eq!(view.databases[1].roots[0].published_path, "/home/me/docs2");
    assert!(view.databases[1].roots[0].published_is_default);

    let media_root = root(&w, "media", 0);
    edit(&mut w, FieldId::ScanPath(media_root), "/data/media2");
    let view = w.view();
    assert_eq!(view.databases[0].roots[0].published_path, "/mnt/tank/media");
    assert!(!view.databases[0].roots[0].published_is_default);

    // editing the Published path stops the following
    edit(&mut w, FieldId::PublishedPath(docs_root), "/pub/docs");
    edit(&mut w, FieldId::ScanPath(docs_root), "/home/me/docs3");
    assert_eq!(w.view().databases[1].roots[0].published_path, "/pub/docs");

    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    let d = config.database("docs").unwrap();
    assert_eq!(d.roots()[0].scan_path().to_str(), Some("/home/me/docs3"));
    assert_eq!(d.roots()[0].published_path(), "/pub/docs");
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[test]
fn adding_a_database_with_a_root_writes_a_new_table() {
    let mut w = window();
    w.send(Ev::AddDatabase);
    let new = w.view().databases[2].clone();
    // no Roots yet: flagged, Apply disabled
    assert_eq!(new.error.as_ref().unwrap().id, "settings-error-no-roots");
    assert!(!w.view().apply_enabled);
    edit(&mut w, FieldId::DatabaseName(new.id), "music");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(new.id),
        path: "/srv/music".into(),
    });
    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    let d = config.database("music").unwrap();
    assert_eq!(d.roots()[0].scan_path().to_str(), Some("/srv/music"));
    assert!(d.one_filesystem());
    assert!(text.contains("# the media disk"));
    assert!(!w.view().dirty);
}

#[test]
fn a_new_database_gets_a_free_name() {
    let mut w = window();
    w.send(Ev::AddDatabase);
    w.send(Ev::AddDatabase);
    let names: Vec<String> = w.view().databases.iter().map(|d| d.name.clone()).collect();
    assert_eq!(names.len(), 4);
    assert_ne!(names[2], names[3]);
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[test]
fn each_invalid_input_is_flagged_on_its_field() {
    let mut w = window();
    let r = root(&w, "media", 0);

    edit(&mut w, FieldId::PublishedPath(r), "relative/path");
    let view = w.view();
    let root_view = &view.databases[0].roots[0];
    assert_eq!(
        root_view.published_path_error.as_ref().unwrap().id,
        "settings-error-published-path-relative"
    );
    assert!(root_view.scan_path_error.is_none());
    assert!(!view.apply_enabled);

    edit(&mut w, FieldId::PublishedPath(r), "/mnt/tank/media");
    edit(&mut w, FieldId::ScanPath(r), "data/media");
    let view = w.view();
    assert_eq!(
        view.databases[0].roots[0]
            .scan_path_error
            .as_ref()
            .unwrap()
            .id,
        "settings-error-scan-path-relative"
    );

    edit(&mut w, FieldId::ScanPath(r), "/data/media");
    edit(&mut w, FieldId::Exclude(r, 0), "[");
    let view = w.view();
    let excludes = &view.databases[0].roots[0].exclude;
    assert_eq!(
        excludes[0].error.as_ref().unwrap().id,
        "settings-error-glob-invalid"
    );
    assert!(!view.apply_enabled);

    edit(&mut w, FieldId::Exclude(r, 0), "**/*.tmp");
    assert!(w.view().apply_enabled);
    edit(&mut w, FieldId::Exclude(r, 0), "**/tmp");

    edit(&mut w, FieldId::ScanPath(r), "");
    let view = w.view();
    assert_eq!(
        view.databases[0].roots[0]
            .scan_path_error
            .as_ref()
            .unwrap()
            .id,
        "settings-error-scan-path-empty"
    );
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[test]
fn a_duplicate_published_path_is_flagged_on_the_later_root() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::AddRoot { database: docs });
    let r = root(&w, "docs", 1);
    edit(&mut w, FieldId::ScanPath(r), "/other");
    edit(&mut w, FieldId::PublishedPath(r), "/home/me/docs");
    let view = w.view();
    assert_eq!(
        view.databases[1].roots[1]
            .published_path_error
            .as_ref()
            .unwrap()
            .id,
        "settings-error-published-path-duplicate"
    );
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[test]
fn overlapping_roots_in_one_database_are_flagged() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(docs),
        path: "/home/me/docs/sub".into(),
    });
    let view = w.view();
    let error = view.databases[1].roots[1].scan_path_error.as_ref().unwrap();
    assert_eq!(error.id, "settings-error-roots-overlap");
    assert!(!view.apply_enabled);
    // a sibling with a common name prefix is not an overlap
    let r = root(&w, "docs", 1);
    edit(&mut w, FieldId::ScanPath(r), "/home/me/docs-old");
    assert!(w.view().databases[1].roots[1].scan_path_error.is_none());
    assert!(w.view().apply_enabled);
    // the same path in two different Databases is fine
    let media_root = root(&w, "media", 0);
    edit(&mut w, FieldId::ScanPath(media_root), "/home/me/docs");
    assert!(w.view().databases[0].roots[0].scan_path_error.is_none());
}

#[test]
fn presets_insert_the_listed_globs_once() {
    let mut w = window();
    let r = root(&w, "docs", 0);
    w.send(Ev::ExcludePresetAdded {
        root: r,
        preset: ExcludePreset::NodeModules,
    });
    w.send(Ev::ExcludePresetAdded {
        root: r,
        preset: ExcludePreset::NodeModules,
    });
    w.send(Ev::ExcludePresetAdded {
        root: r,
        preset: ExcludePreset::Git,
    });
    w.send(Ev::ExcludePresetAdded {
        root: r,
        preset: ExcludePreset::Caches,
    });
    w.send(Ev::ExcludePresetAdded {
        root: r,
        preset: ExcludePreset::Caches,
    });
    let globs: Vec<String> = w.view().databases[1].roots[0]
        .exclude
        .iter()
        .map(|e| e.glob.clone())
        .collect();
    assert_eq!(&globs[..2], ["**/node_modules", "**/.git"]);
    assert!(globs.len() > 3);
    let mut unique = globs.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(unique.len(), globs.len());

    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    assert_eq!(
        config.database("docs").unwrap().roots()[0].exclude(),
        globs.as_slice()
    );
}

#[test]
fn exclusions_can_be_added_edited_and_removed() {
    let mut w = window();
    let r = root(&w, "media", 0);
    w.send(Ev::ExcludeAdded {
        root: r,
        glob: "**/*.tmp".into(),
    });
    w.send(Ev::ExcludeAdded {
        root: r,
        glob: "   ".into(),
    });
    assert_eq!(w.view().databases[0].roots[0].exclude.len(), 2);
    w.send(Ev::ExcludeRemoved { root: r, index: 0 });
    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    assert_eq!(
        config.database("media").unwrap().roots()[0].exclude(),
        ["**/*.tmp"]
    );
}

#[test]
fn a_root_can_be_removed_and_the_others_keep_their_formatting() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::AddRoot { database: docs });
    let r = root(&w, "docs", 1);
    edit(&mut w, FieldId::ScanPath(r), "/extra");
    w.send(Ev::RemoveRoot { root: r });
    assert_eq!(w.view().databases[1].roots.len(), 1);
    assert!(!w.view().dirty);

    let media_root = root(&w, "media", 0);
    w.send(Ev::RemoveRoot { root: media_root });
    assert_eq!(
        w.view().databases[0].error.as_ref().unwrap().id,
        "settings-error-no-roots"
    );
    w.send(Ev::Cancel);
    assert_eq!(w.view().databases[0].roots.len(), 1);
    assert!(!w.view().dirty);
}

#[test]
fn the_option_has_a_default_and_warns_when_changed() {
    let mut w = window();
    let docs = db(&w, "docs");
    let view = w.view();
    assert!(view.databases[1].one_filesystem);
    assert!(view.databases[1].one_filesystem_warning.is_none());
    // media has one_filesystem off by hand: warned
    assert_eq!(
        view.databases[0]
            .one_filesystem_warning
            .as_ref()
            .unwrap()
            .id,
        "settings-databases-warning-one-filesystem-off"
    );

    w.send(Ev::OneFilesystemSet {
        database: docs,
        value: false,
    });
    let view = w.view();
    assert!(view.dirty);
    assert!(view.databases[1].one_filesystem_warning.is_some());

    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    let d = config.database("docs").unwrap();
    assert!(!d.one_filesystem());
    // the hand-written option and its comment are untouched
    assert!(text.contains("one_filesystem = false # keep going"));
}

#[test]
fn turning_an_option_back_updates_the_value_in_place() {
    let mut w = window();
    let media = db(&w, "media");
    w.send(Ev::OneFilesystemSet {
        database: media,
        value: true,
    });
    let text = apply(&mut w);
    assert!(text.contains("one_filesystem = true # keep going"));
}

#[test]
fn removing_a_database_asks_and_deletes_the_index_only_when_chosen() {
    let mut w = window();
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: media });
    assert_eq!(w.view().pending_database_removal, Some(media));
    assert!(w.drain_commands().is_empty());

    // backing out changes nothing
    w.send(Ev::RemoveDatabaseCancelled);
    assert_eq!(w.view().pending_database_removal, None);
    assert_eq!(w.view().databases.len(), 2);

    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    assert!(w.drain_commands().is_empty(), "nothing before Apply");
    assert_eq!(w.view().databases.len(), 1);
    assert!(w.view().dirty);

    w.send(Ev::Apply);
    let cmds = w.drain_commands();
    let [Cmd::WriteConfig { id, text }] = cmds.as_slice() else {
        panic!("expected only the write, got {cmds:?}");
    };
    assert!(Config::parse(text).unwrap().database("media").is_none());
    assert!(text.contains("future_key"));
    // the Index file goes only once the config no longer names the Database
    w.send(Ev::ConfigWritten { id: *id });
    assert_eq!(
        w.drain_commands(),
        [Cmd::DeleteIndex {
            database: "media".into()
        }]
    );
}

#[test]
fn removing_a_database_and_keeping_its_index_emits_no_delete() {
    let mut w = window();
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed {
        delete_index: false,
    });
    w.send(Ev::Apply);
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWritten { id });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn cancel_brings_a_removed_database_back_and_deletes_nothing() {
    let mut w = window();
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    w.send(Ev::Cancel);
    assert_eq!(w.view().databases.len(), 2);
    assert!(!w.view().dirty);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_failed_write_does_not_delete_the_index_and_keeps_the_removal_pending() {
    let mut w = window();
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    w.send(Ev::Apply);
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWriteFailed { id });
    assert!(w.drain_commands().is_empty());
    // taken back to "edited, not applied": Apply can retry, Cancel restores
    assert!(w.view().dirty);
    assert!(w.view().apply_enabled);
    w.send(Ev::Cancel);
    assert_eq!(w.view().databases.len(), 2);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn removing_a_database_that_was_never_applied_just_drops_it() {
    let mut w = window();
    w.send(Ev::AddDatabase);
    let new = w.view().databases[2].id;
    w.send(Ev::RemoveDatabaseRequested { database: new });
    assert_eq!(w.view().pending_database_removal, None);
    assert_eq!(w.view().databases.len(), 2);
    assert!(!w.view().dirty);
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[test]
fn a_removed_database_does_not_clash_with_a_new_one_of_the_same_name() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::RemoveDatabaseRequested { database: docs });
    w.send(Ev::RemoveDatabaseConfirmed {
        delete_index: false,
    });
    w.send(Ev::AddDatabase);
    let new = w.view().databases[1].id;
    edit(&mut w, FieldId::DatabaseName(new), "docs");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(new),
        path: "/srv/docs".into(),
    });
    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    assert_eq!(
        config.database("docs").unwrap().roots()[0]
            .scan_path()
            .to_str(),
        Some("/srv/docs")
    );
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[test]
fn roots_given_as_an_inline_array_can_be_edited() {
    let doc = "[databases.d]\nroots = [{ scan_path = \"/a\" }]\n";
    let mut w = SettingsWindow::new(&portable_roots(doc), Platform::default()).unwrap();
    let r = root(&w, "d", 0);
    edit(&mut w, FieldId::ScanPath(r), "/b");
    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    assert_eq!(
        config.database("d").unwrap().roots()[0]
            .scan_path()
            .to_str(),
        Some("/b")
    );
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[test]
fn inline_roots_stay_inline_and_keep_comments_and_untouched_formatting() {
    // core Config rejects unknown keys inside Roots, so none can exist here
    let doc = "future = 1\n[databases.d]\nroots = [\n  { scan_path = \"/a\" }, # first\n  {scan_path=\"/c\"},\n]\n";
    let mut w = SettingsWindow::new(&portable_roots(doc), Platform::default()).unwrap();
    let r = root(&w, "d", 0);
    edit(&mut w, FieldId::ScanPath(r), "/b");
    let d = db(&w, "d");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(d),
        path: "/e".into(),
    });
    let text = apply(&mut w);
    assert!(text.contains("future = 1"), "{text}");
    assert!(text.contains("# first"), "{text}");
    assert!(text.contains("{scan_path=\"/c\"}"), "{text}");
    assert!(!text.contains("[[databases"), "{text}");
    let config = Config::parse(&text).unwrap();
    let paths: Vec<_> = config
        .database("d")
        .unwrap()
        .roots()
        .iter()
        .map(|r| r.scan_path().to_str().unwrap().to_string())
        .collect();
    assert_eq!(paths, ["/b", "/c", "/e"]);
}

#[test]
fn a_failed_apply_keeps_what_was_typed_while_the_write_was_in_flight() {
    let mut w = window();
    let media = db(&w, "media");
    let docs = db(&w, "docs");
    edit(&mut w, FieldId::DatabaseName(media), "movies");
    w.send(Ev::RemoveDatabaseRequested { database: docs });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    w.send(Ev::Apply);
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    // typed after the Apply, before the host answered
    edit(&mut w, FieldId::DatabaseName(media), "films");
    w.send(Ev::ConfigWriteFailed { id });
    let view = w.view();
    let names: Vec<&str> = view.databases.iter().map(|d| d.name.as_str()).collect();
    // the typed name stays; the removed Database is pending removal again
    assert_eq!(names, ["films"]);
    assert!(view.dirty);
    assert!(view.apply_enabled);
    // Apply retries the whole change, the deletion included
    w.send(Ev::Apply);
    let Cmd::WriteConfig { id, text } = w.drain_commands().remove(0) else {
        panic!()
    };
    let config = Config::parse(&text).unwrap();
    assert!(config.database("films").is_some());
    assert!(config.database("docs").is_none());
    w.send(Ev::ConfigWritten { id });
    assert_eq!(
        w.drain_commands(),
        [Cmd::DeleteIndex {
            database: "docs".into()
        }]
    );
}

#[test]
fn the_published_path_has_a_help_text() {
    let w = window();
    assert_eq!(
        w.view().databases[0].roots[0].published_path_help.id,
        "settings-databases-published-path-help"
    );
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[test]
fn picking_the_same_folder_twice_flags_the_new_root_as_overlapping() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(docs),
        path: "/home/me/docs".into(),
    });
    let view = w.view();
    let first = &view.databases[1].roots[0];
    let second = &view.databases[1].roots[1];
    assert!(first.scan_path_error.is_none());
    assert!(second.published_path_error.is_none());
    let error = second.scan_path_error.as_ref().unwrap();
    assert_eq!(error.id, "settings-error-roots-overlap");
    assert!(error.args.iter().any(|(k, v)| *k == "other"
        && *v == locate64_core::settings_window::MessageArg::Text("/home/me/docs".into())));
    assert!(!view.apply_enabled);
}

#[test]
fn a_reload_that_brings_a_removed_database_back_cancels_its_index_deletion() {
    let mut w = window();
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    w.send(Ev::Apply);
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigReloaded { text: DOC.into() });
    assert_eq!(w.view().databases.len(), 2);
    w.send(Ev::ConfigWritten { id });
    assert!(w.drain_commands().is_empty());
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[test]
fn emptying_the_published_path_goes_back_to_following_the_scan_path() {
    let mut w = window();
    let r = root(&w, "media", 0);
    edit(&mut w, FieldId::PublishedPath(r), "");
    let view = w.view();
    let root_view = &view.databases[0].roots[0];
    assert!(root_view.published_is_default);
    assert_eq!(root_view.published_path, "/data/media");
    assert!(root_view.published_path_error.is_none());
    edit(&mut w, FieldId::ScanPath(r), "/data/media2");
    assert_eq!(
        w.view().databases[0].roots[0].published_path,
        "/data/media2"
    );
    let text = apply(&mut w);
    assert!(!text.contains("published_path"));
}

// --- global exclusions ---

fn global(w: &SettingsWindow) -> Vec<String> {
    w.view().global_exclusions.patterns
}

/// Sends `ev`, which must write the config, and returns the written text
/// (answering the write).
fn written_at_once(w: &mut SettingsWindow, ev: Ev) -> String {
    w.send(ev);
    match w.drain_commands().as_slice() {
        [Cmd::WriteConfig { id, text }] => {
            let (id, text) = (*id, text.clone());
            w.send(Ev::ConfigWritten { id });
            text
        }
        other => panic!("expected one write, got {other:?}"),
    }
}

#[cfg_attr(
    windows,
    ignore = "windows-support/02: fixtures assert or build POSIX paths such as /data that are not absolute on Windows"
)]
#[test]
fn a_valid_global_pattern_is_written_to_the_top_level_list_at_once() {
    let mut w = window();
    let text = written_at_once(
        &mut w,
        Ev::GlobalExcludeAdded {
            pattern: "node_modules/".into(),
        },
    );
    assert_eq!(Config::parse(&text).unwrap().exclude(), ["node_modules/"]);
    assert_eq!(global(&w), ["node_modules/"]);
    assert_eq!(w.view().global_exclusions.error, None);
    // formatting and comments survive
    assert!(text.contains("# my locate64 config"));
    assert!(text.contains("scan_path = \"/data/media\" # the disk"));
    // unapplied edits are not written along
    assert!(!w.view().dirty);
}

#[test]
fn an_invalid_global_pattern_shows_an_inline_error_and_writes_nothing() {
    let mut w = window();
    w.send(Ev::GlobalExcludeAdded {
        pattern: "[".into(),
    });
    assert_eq!(w.drain_commands(), []);
    assert!(global(&w).is_empty());
    let error = w.view().global_exclusions.error.unwrap();
    assert_eq!(error.id, "settings-error-global-exclusion-invalid");
    // a later valid pattern clears it
    written_at_once(
        &mut w,
        Ev::GlobalExcludeAdded {
            pattern: ".git/".into(),
        },
    );
    assert_eq!(w.view().global_exclusions.error, None);
}

#[test]
fn a_blank_or_repeated_global_pattern_changes_nothing() {
    let mut w = window();
    written_at_once(
        &mut w,
        Ev::GlobalExcludeAdded {
            pattern: ".git/".into(),
        },
    );
    w.send(Ev::GlobalExcludeAdded {
        pattern: "  ".into(),
    });
    w.send(Ev::GlobalExcludeAdded {
        pattern: ".git/".into(),
    });
    assert_eq!(w.drain_commands(), []);
    assert_eq!(global(&w), [".git/"]);
}

#[test]
fn a_global_pattern_can_be_removed_and_the_last_removal_drops_the_key() {
    let mut w = window();
    written_at_once(
        &mut w,
        Ev::GlobalExcludeAdded {
            pattern: "a".into(),
        },
    );
    written_at_once(
        &mut w,
        Ev::GlobalExcludeAdded {
            pattern: "b".into(),
        },
    );
    let text = written_at_once(&mut w, Ev::GlobalExcludeRemoved { index: 0 });
    assert_eq!(Config::parse(&text).unwrap().exclude(), ["b"]);
    let text = written_at_once(&mut w, Ev::GlobalExcludeRemoved { index: 0 });
    let doc: toml_edit::DocumentMut = text.parse().unwrap();
    assert!(doc.get("exclude").is_none());
    assert!(Config::parse(&text).unwrap().exclude().is_empty());
    w.send(Ev::GlobalExcludeRemoved { index: 5 });
    assert_eq!(w.drain_commands(), []);
}

#[test]
fn the_preset_appends_missing_entries_in_order_and_is_idempotent() {
    let mut w = window();
    written_at_once(
        &mut w,
        Ev::GlobalExcludeAdded {
            pattern: "mine".into(),
        },
    );
    written_at_once(
        &mut w,
        Ev::GlobalExcludeAdded {
            pattern: ".git/".into(),
        },
    );
    // "node_modules" (no slash) is not the same text as "node_modules/"
    written_at_once(
        &mut w,
        Ev::GlobalExcludeAdded {
            pattern: "node_modules".into(),
        },
    );
    let text = written_at_once(&mut w, Ev::GlobalExcludePresetAdded);
    let list = Config::parse(&text).unwrap().exclude().to_vec();
    assert_eq!(&list[..3], ["mine", ".git/", "node_modules"]);
    assert_eq!(
        &list[3..],
        [
            "node_modules/",
            ".hg/",
            ".svn/",
            "__pycache__/",
            ".venv/",
            ".tox/",
            ".mypy_cache/",
            ".pytest_cache/",
            ".gradle/",
            ".next/",
            ".nuxt/",
            ".terraform/"
        ]
    );
    w.send(Ev::GlobalExcludePresetAdded);
    assert_eq!(w.drain_commands(), []);
    assert_eq!(global(&w), list);
    // a preset entry can be removed again
    written_at_once(&mut w, Ev::GlobalExcludeRemoved { index: 4 });
    assert!(!global(&w).contains(&".hg/".to_string()));
}

#[test]
fn the_block_has_a_hint() {
    let w = window();
    assert_eq!(
        w.view().global_exclusions.hint.id,
        "settings-global-exclusions-hint"
    );
}

#[test]
fn the_root_switch_writes_global_exclude_false_and_removes_it_again() {
    let mut w = window();
    let r = root(&w, "docs", 0);
    assert!(w.view().databases[1].roots[0].global_exclude);
    w.send(Ev::RootGlobalExcludeSet {
        root: r,
        value: false,
    });
    assert!(!w.view().databases[1].roots[0].global_exclude);
    let text = apply(&mut w);
    assert!(
        !Config::parse(&text)
            .unwrap()
            .database("docs")
            .unwrap()
            .roots()[0]
            .global_exclude()
    );
    assert!(text.contains("global_exclude = false"));
    w.send(Ev::RootGlobalExcludeSet {
        root: r,
        value: true,
    });
    let text = apply(&mut w);
    assert!(!text.contains("global_exclude"));
    assert!(
        Config::parse(&text)
            .unwrap()
            .database("docs")
            .unwrap()
            .roots()[0]
            .global_exclude()
    );
}

#[test]
fn a_hand_written_invalid_global_list_is_shown_on_the_block_and_blocks_apply() {
    let doc = format!("exclude = [\"[\"]\n{DOC}");
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let view = w.view();
    assert_eq!(
        view.global_exclusions.error.map(|m| m.id),
        Some("settings-error-global-exclusion-invalid")
    );
    assert!(view.form_errors.is_empty());
    // the pattern can be removed in the block
    written_at_once(&mut w, Ev::GlobalExcludeRemoved { index: 0 });
    assert_eq!(w.view().global_exclusions.error, None);
}

#[test]
fn update_all_starts_every_local_database() {
    let mut w = window();
    w.send(Ev::GlobalExcludeUpdateAllRequested);
    assert_eq!(
        w.drain_commands(),
        [
            Cmd::StartUpdate {
                database: "media".into()
            },
            Cmd::StartUpdate {
                database: "docs".into()
            }
        ]
    );
    // running Updates are not started twice
    assert_eq!(
        w.view().databases[0].update.row.line.as_ref().map(|m| m.id),
        Some("update-queued")
    );
    w.send(Ev::GlobalExcludeUpdateAllRequested);
    assert_eq!(w.drain_commands(), []);
    w.send(Ev::UpdateFinished {
        database: "media".into(),
        now: std::time::UNIX_EPOCH,
        result: Err(locate64_core::settings_window::UpdateFailure::Locked),
    });
    // a failure notifies
    assert!(matches!(
        w.drain_commands().as_slice(),
        [Cmd::NotifyUpdate { .. }]
    ));
    w.send(Ev::GlobalExcludeUpdateAllRequested);
    assert_eq!(
        w.drain_commands(),
        [Cmd::StartUpdate {
            database: "media".into()
        }]
    );
}

#[test]
fn update_all_waits_for_the_config_write() {
    let mut w = window();
    w.send(Ev::GlobalExcludePresetAdded);
    w.drain_commands();
    assert!(!w.view().global_exclusions.update_all_enabled);
    w.send(Ev::GlobalExcludeUpdateAllRequested);
    assert_eq!(w.drain_commands(), []);
}

#[test]
fn editing_the_global_list_keeps_the_comment_and_the_formatting_of_what_stays() {
    let doc = format!("# global exclusions demo\nexclude = ['node_modules/']\n\n{DOC}");
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let text = written_at_once(
        &mut w,
        Ev::GlobalExcludeAdded {
            pattern: "/build".into(),
        },
    );
    assert!(text.starts_with("# global exclusions demo\nexclude = ['node_modules/', \"/build\"]"));
    let text = written_at_once(&mut w, Ev::GlobalExcludeRemoved { index: 1 });
    assert!(text.starts_with("# global exclusions demo\nexclude = ['node_modules/']"));
    let text = written_at_once(&mut w, Ev::GlobalExcludePresetAdded);
    assert!(text.starts_with("# global exclusions demo\nexclude = ['node_modules/', \".git/\""));
}

#[test]
fn the_add_field_keeps_a_refused_pattern_and_empties_after_an_accepted_one() {
    let mut w = window();
    w.send(Ev::GlobalExcludeTextEdited { text: "[".into() });
    assert_eq!(w.view().global_exclusions.add_text, "[");
    w.send(Ev::GlobalExcludeAdded {
        pattern: "[".into(),
    });
    assert_eq!(w.view().global_exclusions.add_text, "[");
    w.send(Ev::GlobalExcludeAdded {
        pattern: "tmp/".into(),
    });
    assert_eq!(w.view().global_exclusions.add_text, "");
}

#[test]
fn a_reload_clears_the_refused_pattern_message() {
    let mut w = window();
    w.send(Ev::GlobalExcludeAdded {
        pattern: "[".into(),
    });
    assert!(w.view().global_exclusions.error.is_some());
    w.send(Ev::ConfigReloaded { text: DOC.into() });
    assert!(w.view().global_exclusions.error.is_none());
}

#[test]
fn update_all_skips_a_database_with_unapplied_edits() {
    let mut w = window();
    let docs = db(&w, "docs");
    edit(&mut w, FieldId::DatabaseName(docs), "papers");
    assert!(w.view().global_exclusions.update_all_enabled);
    w.send(Ev::GlobalExcludeUpdateAllRequested);
    assert_eq!(
        w.drain_commands(),
        [Cmd::StartUpdate {
            database: "media".into()
        }]
    );
    w.send(Ev::UpdateFinished {
        database: "media".into(),
        now: std::time::UNIX_EPOCH,
        result: Err(locate64_core::settings_window::UpdateFailure::Locked),
    });
    w.send(Ev::Cancel);
    let (media, docs) = (db(&w, "media"), db(&w, "docs"));
    edit(&mut w, FieldId::DatabaseName(media), "m2");
    edit(&mut w, FieldId::DatabaseName(docs), "d2");
    assert!(!w.view().global_exclusions.update_all_enabled);
}

#[test]
fn editing_the_add_field_clears_its_own_error_but_not_a_problem_of_the_list() {
    let mut w = window();
    w.send(Ev::GlobalExcludeAdded {
        pattern: "[".into(),
    });
    assert!(w.view().global_exclusions.error.is_some());
    w.send(Ev::GlobalExcludeTextEdited {
        text: String::new(),
    });
    assert_eq!(w.view().global_exclusions.error, None);

    // an invalid pattern already in the file is about the list, not the field
    let mut w = SettingsWindow::new("exclude = [\"[\"]\n", Platform::default()).unwrap();
    let before = w.view().global_exclusions.error.clone();
    assert!(before.is_some());
    w.send(Ev::GlobalExcludeTextEdited { text: "x".into() });
    assert_eq!(w.view().global_exclusions.error, before);
}
