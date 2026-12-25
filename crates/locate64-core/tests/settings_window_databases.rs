//! Databases and Roots section of the settings model.

use crate::common::{self, portable_roots};
use locate64_core::settings_window::{
    CloseAnswer, DatabaseRowId, ExcludePreset, FieldId, PickTarget, Platform, RootRowId,
    SettingsWindow, SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev, Theme,
};
use locate64_core::{Config, TransformPreset};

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

fn root_id(w: &SettingsWindow, name: &str, index: usize) -> RootRowId {
    w.view()
        .databases
        .iter()
        .find(|d| d.name == name)
        .unwrap()
        .roots[index]
        .id
}

/// Types into the field, without leaving it.
fn type_into(w: &mut SettingsWindow, field: FieldId, value: &str) {
    w.send(Ev::FieldEdited {
        field,
        value: value.into(),
    });
}

/// Types into the field and leaves it (focus loss or Return).
fn edit(w: &mut SettingsWindow, field: FieldId, value: &str) {
    type_into(w, field.clone(), value);
    w.send(Ev::FieldCommitted { field });
}

fn written(w: &mut SettingsWindow) -> String {
    match w.drain_commands().as_slice() {
        [Cmd::WriteConfig { text, .. }] => text.clone(),
        other => panic!("expected one write, got {other:?}"),
    }
}

/// The config text of the last write the edits so far have made.
fn apply(w: &mut SettingsWindow) -> String {
    w.drain_commands()
        .into_iter()
        .rev()
        .find_map(|c| match c {
            Cmd::WriteConfig { text, .. } => Some(text),
            _ => None,
        })
        .unwrap_or_else(|| panic!("nothing written: {:#?}", w.view().databases))
}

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
        path: common::root("/srv/books"),
    });
    let view = w.view();
    let added = &view.databases[1].roots[1];
    assert_eq!(added.scan_path, common::root("/srv/books"));
    assert_eq!(
        added.published_path,
        if cfg!(windows) {
            "/C:/srv/books"
        } else {
            "/srv/books"
        }
    );
    assert!(added.published_is_default);

    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    let roots = config.database("docs").unwrap().roots();
    assert_eq!(
        roots[1].scan_path().to_str(),
        Some(common::root("/srv/books").as_str())
    );
    assert_eq!(
        roots[1].published_path(),
        locate64_core::canonical_published_path(&common::root("/srv/books"))
    );
    // an unedited Published path is not written
    assert!(!text.contains(&format!(
        "published_path = \"{}\"",
        common::root("/srv/books")
    )));
    // comments and unknown keys survive, the untouched Root is as it was
    assert!(text.contains("# my locate64 config"));
    assert!(text.contains("future_key = \"kept\""));
    assert!(text.contains(&format!(
        "scan_path = \"{}\" # the disk",
        common::root("/data/media")
    )));
}

#[test]
fn picking_a_folder_for_an_existing_root_replaces_its_scan_path() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    w.send(Ev::PickFolderRequested { root: r });
    assert_eq!(
        w.drain_commands(),
        [Cmd::PickFolder {
            target: PickTarget::Root(r)
        }]
    );
    w.send(Ev::FolderPicked {
        target: PickTarget::Root(r),
        path: common::root("/home/me/papers"),
    });
    let view = w.view();
    assert_eq!(
        view.databases[1].roots[0].scan_path,
        common::root("/home/me/papers")
    );
    assert_eq!(
        view.databases[1].roots[0].published_path,
        published("/home/me/papers")
    );
}

#[test]
fn editing_the_scan_path_updates_only_an_unedited_published_path() {
    let mut w = window();
    let docs_root = root_id(&w, "docs", 0);
    edit(
        &mut w,
        FieldId::ScanPath(docs_root),
        &common::root("/home/me/docs2"),
    );
    let view = w.view();
    assert_eq!(
        view.databases[1].roots[0].published_path,
        published("/home/me/docs2")
    );
    assert!(view.databases[1].roots[0].published_is_default);

    let media_root = root_id(&w, "media", 0);
    edit(
        &mut w,
        FieldId::ScanPath(media_root),
        &common::root("/data/media2"),
    );
    let view = w.view();
    assert_eq!(view.databases[0].roots[0].published_path, "/mnt/tank/media");
    assert!(!view.databases[0].roots[0].published_is_default);

    // editing the Published path stops the following
    edit(&mut w, FieldId::PublishedPath(docs_root), "/pub/docs");
    edit(
        &mut w,
        FieldId::ScanPath(docs_root),
        &common::root("/home/me/docs3"),
    );
    assert_eq!(w.view().databases[1].roots[0].published_path, "/pub/docs");

    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    let d = config.database("docs").unwrap();
    assert_eq!(
        d.roots()[0].scan_path().to_str(),
        Some(common::root("/home/me/docs3").as_str())
    );
    assert_eq!(d.roots()[0].published_path(), "/pub/docs");
}

#[test]
fn adding_a_database_with_a_root_writes_a_new_table() {
    let mut w = window();
    w.send(Ev::AddDatabase);
    let new = w.view().databases[2].clone();
    // no Roots yet: flagged, and not written until it is valid
    assert_eq!(new.error.as_ref().unwrap().id, "settings-error-no-roots");
    assert!(w.drain_commands().is_empty());
    edit(&mut w, FieldId::DatabaseName(new.id), "music");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(new.id),
        path: common::root("/srv/music"),
    });
    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    let d = config.database("music").unwrap();
    assert_eq!(
        d.roots()[0].scan_path().to_str(),
        Some(common::root("/srv/music").as_str())
    );
    assert!(d.one_filesystem());
    assert!(text.contains("# the media disk"));
    // written once, when it became valid; nothing more to write
    assert!(w.drain_commands().is_empty());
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

#[test]
fn each_invalid_input_is_flagged_on_its_field() {
    let mut w = window();
    let r = root_id(&w, "media", 0);

    edit(&mut w, FieldId::PublishedPath(r), "relative/path");
    let view = w.view();
    let root_view = &view.databases[0].roots[0];
    assert_eq!(
        root_view.published_path_error.as_ref().unwrap().id,
        "settings-error-published-path-relative"
    );
    assert!(root_view.scan_path_error.is_none());
    assert_eq!(view.databases[0].roots[0].published_path, "relative/path");
    assert!(
        w.drain_commands().is_empty(),
        "an invalid value is not written"
    );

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

    edit(&mut w, FieldId::ScanPath(r), &common::root("/data/media"));
    edit(&mut w, FieldId::Exclude(r, 0), "[");
    let view = w.view();
    let excludes = &view.databases[0].roots[0].exclude;
    assert_eq!(
        excludes[0].error.as_ref().unwrap().id,
        "settings-error-glob-invalid"
    );
    assert!(w.drain_commands().is_empty());

    edit(&mut w, FieldId::Exclude(r, 0), "**/*.tmp");
    assert!(written(&mut w).contains("**/*.tmp"));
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

#[test]
fn a_duplicate_published_path_is_flagged_on_the_later_root() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::AddRoot { database: docs });
    let r = root_id(&w, "docs", 1);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/other"));
    edit(
        &mut w,
        FieldId::PublishedPath(r),
        &common::root("/home/me/docs"),
    );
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

#[test]
fn overlapping_roots_in_one_database_are_flagged() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(docs),
        path: common::root("/home/me/docs/sub"),
    });
    let view = w.view();
    let error = view.databases[1].roots[1].scan_path_error.as_ref().unwrap();
    assert_eq!(error.id, "settings-error-roots-overlap");
    assert!(w.drain_commands().is_empty());
    // a sibling with a common name prefix is not an overlap
    let r = root_id(&w, "docs", 1);
    edit(
        &mut w,
        FieldId::ScanPath(r),
        &common::root("/home/me/docs-old"),
    );
    assert!(w.view().databases[1].roots[1].scan_path_error.is_none());
    assert!(written(&mut w).contains("docs-old"));
    // the same path in two different Databases is fine
    let media_root = root_id(&w, "media", 0);
    edit(
        &mut w,
        FieldId::ScanPath(media_root),
        &common::root("/home/me/docs"),
    );
    assert!(w.view().databases[0].roots[0].scan_path_error.is_none());
}

#[test]
fn presets_insert_the_listed_globs_once() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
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
    let r = root_id(&w, "media", 0);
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
    let r = root_id(&w, "docs", 1);
    // a Root without a path is not written
    assert!(w.drain_commands().is_empty());
    w.send(Ev::RemoveRoot { root: r });
    assert_eq!(w.view().databases[1].roots.len(), 1);
    assert!(w.drain_commands().is_empty());

    // the last Root of a Database cannot go: it is flagged and written nowhere
    let media_root = root_id(&w, "media", 0);
    w.send(Ev::RemoveRoot { root: media_root });
    assert_eq!(
        w.view().databases[0].error.as_ref().unwrap().id,
        "settings-error-no-roots"
    );
    assert!(w.drain_commands().is_empty());
}

#[test]
fn removing_a_root_writes_at_once() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::AddRoot { database: docs });
    let r = root_id(&w, "docs", 1);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/extra"));
    assert!(written(&mut w).contains("/extra"));
    w.send(Ev::RemoveRoot { root: r });
    let config = Config::parse(&written(&mut w)).unwrap();
    assert_eq!(config.database("docs").unwrap().roots().len(), 1);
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
    assert_eq!(w.view().databases.len(), 1);
    // the answer to the question writes at once
    let cmds = w.drain_commands();
    let [Cmd::WriteConfig { id, text, .. }] = cmds.as_slice() else {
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
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWritten { id });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_failed_write_does_not_delete_the_index_and_brings_the_database_back() {
    let mut w = window();
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWriteFailed { id });
    assert!(w.drain_commands().is_empty());
    assert_eq!(w.view().databases.len(), 2);
    assert!(w.view().config_write_error.is_some());
}

#[test]
fn removing_a_database_that_was_never_applied_just_drops_it() {
    let mut w = window();
    w.send(Ev::AddDatabase);
    let new = w.view().databases[2].id;
    w.send(Ev::RemoveDatabaseRequested { database: new });
    assert_eq!(w.view().pending_database_removal, None);
    assert_eq!(w.view().databases.len(), 2);
    assert!(w.drain_commands().is_empty());
}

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
        path: common::root("/srv/docs"),
    });
    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    assert_eq!(
        config.database("docs").unwrap().roots()[0]
            .scan_path()
            .to_str(),
        Some(common::root("/srv/docs").as_str())
    );
}

#[test]
fn roots_given_as_an_inline_array_can_be_edited() {
    let doc = "[databases.d]\nroots = [{ scan_path = \"/a\" }]\n";
    let mut w = SettingsWindow::new(&portable_roots(doc), Platform::default()).unwrap();
    let r = root_id(&w, "d", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/b"));
    let text = apply(&mut w);
    let config = Config::parse(&text).unwrap();
    assert_eq!(
        config.database("d").unwrap().roots()[0]
            .scan_path()
            .to_str(),
        Some(common::root("/b").as_str())
    );
}

#[test]
fn inline_roots_stay_inline_and_keep_comments_and_untouched_formatting() {
    // core Config rejects unknown keys inside Roots, so none can exist here
    let doc = "future = 1\n[databases.d]\nroots = [\n  { scan_path = \"/a\" }, # first\n  {scan_path=\"/c\"},\n]\n";
    let mut w = SettingsWindow::new(&portable_roots(doc), Platform::default()).unwrap();
    let r = root_id(&w, "d", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/b"));
    let d = db(&w, "d");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(d),
        path: common::root("/e"),
    });
    let text = apply(&mut w);
    assert!(text.contains("future = 1"), "{text}");
    assert!(text.contains("# first"), "{text}");
    assert!(
        text.contains(&format!("{{scan_path=\"{}\"}}", common::root("/c"))),
        "{text}"
    );
    assert!(!text.contains("[[databases"), "{text}");
    let config = Config::parse(&text).unwrap();
    let paths: Vec<_> = config
        .database("d")
        .unwrap()
        .roots()
        .iter()
        .map(|r| r.scan_path().to_str().unwrap().to_string())
        .collect();
    assert_eq!(
        paths,
        [common::root("/b"), common::root("/c"), common::root("/e")]
    );
}

#[test]
fn a_failed_write_keeps_what_was_typed_while_the_write_was_in_flight() {
    let mut w = window();
    let media = db(&w, "media");
    let docs = db(&w, "docs");
    edit(&mut w, FieldId::DatabaseName(media), "movies");
    w.drain_commands();
    w.send(Ev::RemoveDatabaseRequested { database: docs });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    // typed after the write, before the host answered
    type_into(&mut w, FieldId::DatabaseName(media), "films");
    w.send(Ev::ConfigWriteFailed { id });
    let view = w.view();
    let names: Vec<&str> = view.databases.iter().map(|d| d.name.as_str()).collect();
    // the typed name stays; the removed Database is back
    assert_eq!(names, ["films", "docs"]);
    assert!(view.config_write_error.is_some());
    // leaving the field writes what is committed: the rename, the Database
    // that was removed stays (it has to be removed again)
    w.send(Ev::FieldCommitted {
        field: FieldId::DatabaseName(media),
    });
    let Cmd::WriteConfig { text, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    let config = Config::parse(&text).unwrap();
    assert!(config.database("films").is_some());
    assert!(config.database("docs").is_some());
}

#[test]
fn the_published_path_has_a_help_text() {
    let w = window();
    assert_eq!(
        w.view().databases[0].roots[0].published_path_help.id,
        "settings-databases-published-path-help"
    );
}

#[test]
fn picking_the_same_folder_twice_flags_the_new_root_as_overlapping() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(docs),
        path: common::root("/home/me/docs"),
    });
    let view = w.view();
    let first = &view.databases[1].roots[0];
    let second = &view.databases[1].roots[1];
    assert!(first.scan_path_error.is_none());
    assert!(second.published_path_error.is_none());
    let error = second.scan_path_error.as_ref().unwrap();
    assert_eq!(error.id, "settings-error-roots-overlap");
    assert!(error.args.iter().any(|(k, v)| *k == "other"
        && *v == locate64_core::settings_window::MessageArg::Text(common::root("/home/me/docs"))));
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_reload_while_a_removal_is_pending_keeps_the_removal_and_writes_it_again() {
    let mut w = window();
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    // the file holds the Database as it was, or changed by hand
    let theirs = portable_roots(DOC).replace("[databases.docs]", "[databases.docs]\n# by hand");
    w.send(Ev::ConfigReloaded {
        text: theirs.clone(),
    });
    assert_eq!(w.view().databases.len(), 1, "the confirmed removal stands");
    let (second, base, text) = one_write(&mut w);
    assert_eq!(base, theirs);
    assert!(
        !text.contains("media") && text.contains("# by hand"),
        "{text}"
    );
    // the first write was refused: the second one removes it and deletes the Index
    refuse(&mut w, id, &theirs);
    assert!(w.drain_commands().is_empty());
    w.send(Ev::ConfigWritten { id: second });
    assert_eq!(
        w.drain_commands(),
        [Cmd::DeleteIndex {
            database: "media".into()
        }]
    );
}

#[test]
fn emptying_the_published_path_goes_back_to_following_the_scan_path() {
    let mut w = window();
    let r = root_id(&w, "media", 0);
    edit(&mut w, FieldId::PublishedPath(r), "");
    let view = w.view();
    let root_view = &view.databases[0].roots[0];
    assert!(root_view.published_is_default);
    assert_eq!(root_view.published_path, published("/data/media"));
    assert!(root_view.published_path_error.is_none());
    edit(&mut w, FieldId::ScanPath(r), &common::root("/data/media2"));
    assert_eq!(
        w.view().databases[0].roots[0].published_path,
        published("/data/media2")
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
        [Cmd::WriteConfig { id, text, .. }] => {
            let (id, text) = (*id, text.clone());
            w.send(Ev::ConfigWritten { id });
            text
        }
        other => panic!("expected one write, got {other:?}"),
    }
}

#[test]
fn a_valid_global_pattern_is_written_to_the_top_level_list_at_once() {
    let mut w = window();
    // text still being typed is not written along
    let media = db(&w, "media");
    type_into(&mut w, FieldId::DatabaseName(media), "movies");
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
    assert!(text.contains(&format!(
        "scan_path = \"{}\" # the disk",
        common::root("/data/media")
    )));
    assert!(text.contains("[databases.media]"));
    assert_eq!(w.view().databases[0].name, "movies");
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
    let r = root_id(&w, "docs", 0);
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
fn a_hand_written_invalid_global_list_is_shown_on_the_block_and_holds_nothing_back() {
    let doc = format!("exclude = [\"[\"]\n{DOC}");
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let view = w.view();
    assert_eq!(
        view.global_exclusions.error.map(|m| m.id),
        Some("settings-error-global-exclusion-invalid")
    );
    assert!(view.form_errors.is_empty());
    // Database edits are still saved
    let media = db(&w, "media");
    edit(&mut w, FieldId::DatabaseName(media), "movies");
    assert!(written(&mut w).contains("[databases.movies]"));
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
    w.send(Ev::ConfigReloaded {
        text: portable_roots(DOC),
    });
    assert!(w.view().global_exclusions.error.is_none());
}

#[test]
fn update_all_skips_a_database_with_a_name_being_typed() {
    let mut w = window();
    let docs = db(&w, "docs");
    type_into(&mut w, FieldId::DatabaseName(docs), "papers");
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
    w.send(Ev::FieldCommitted {
        field: FieldId::DatabaseName(docs),
    });
    let cmds = w.drain_commands();
    let Some(Cmd::WriteConfig { id, .. }) =
        cmds.iter().find(|c| matches!(c, Cmd::WriteConfig { .. }))
    else {
        panic!("{cmds:?}")
    };
    w.send(Ev::ConfigWritten { id: *id });
    // saved, it is idle again and can be started; typing in both stops both
    assert!(w.view().global_exclusions.update_all_enabled);
    let media = db(&w, "media");
    type_into(&mut w, FieldId::DatabaseName(media), "m2");
    type_into(&mut w, FieldId::DatabaseName(docs), "d2");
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

/// The Published path a Root with this POSIX-looking Scan path gets by
/// default: the Windows form `/C:/...` on Windows, the path itself elsewhere.
fn published(path: &str) -> String {
    if cfg!(windows) {
        format!("/C:{path}")
    } else {
        path.to_string()
    }
}

#[test]
fn an_invalid_field_does_not_hold_back_a_valid_one_in_the_same_database() {
    let mut w = window();
    let media = db(&w, "media");
    let r = root_id(&w, "media", 0);
    edit(&mut w, FieldId::ScanPath(r), "relative");
    assert!(w.drain_commands().is_empty());
    edit(&mut w, FieldId::Exclude(r, 0), "[");
    assert!(w.drain_commands().is_empty());
    edit(&mut w, FieldId::DatabaseName(media), "movies");
    let text = written(&mut w);
    let config = Config::parse(&text).unwrap();
    let d = config.database("movies").unwrap();
    assert_eq!(
        d.roots()[0].scan_path().to_str(),
        Some(common::root("/data/media").as_str())
    );
    assert_eq!(d.roots()[0].exclude(), ["**/tmp"]);
    // the refused values and their errors are still on screen
    let view = w.view();
    let root = &view.databases[0].roots[0];
    assert_eq!(root.scan_path, "relative");
    assert!(root.scan_path_error.is_some());
    assert_eq!(root.exclude[0].glob, "[");
    assert!(root.exclude[0].error.is_some());
}

#[test]
fn a_new_database_is_written_once_when_it_becomes_valid() {
    let mut w = window();
    w.send(Ev::AddDatabase);
    let new = w.view().databases[2].id;
    edit(&mut w, FieldId::DatabaseName(new), "music");
    assert!(w.drain_commands().is_empty());
    w.send(Ev::AddRoot { database: new });
    assert!(w.drain_commands().is_empty());
    let r = w.view().databases[2].roots[0].id;
    edit(&mut w, FieldId::ScanPath(r), &common::root("/srv/music"));
    let text = written(&mut w);
    assert!(Config::parse(&text).unwrap().database("music").is_some());
    // a further edit of the written Database is one more write
    edit(&mut w, FieldId::DatabaseName(new), "songs");
    let text = written(&mut w);
    let config = Config::parse(&text).unwrap();
    assert!(config.database("songs").is_some() && config.database("music").is_none());
}

#[test]
fn an_outside_change_to_a_field_being_edited_offers_both_values() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    type_into(&mut w, FieldId::ScanPath(r), &common::root("/mine"));
    let theirs =
        portable_roots(DOC).replace(&common::root("/home/me/docs"), &common::root("/theirs"));
    w.send(Ev::ConfigReloaded { text: theirs });
    let view = w.view();
    let root = &view.databases[1].roots[0];
    assert_eq!(root.scan_path, common::root("/mine"));
    assert_eq!(
        root.scan_path_conflict.as_deref(),
        Some(common::root("/theirs").as_str())
    );
    // the other roots are not marked
    assert_eq!(view.databases[0].roots[0].scan_path_conflict, None);
    w.send(Ev::FieldFileValueUsed {
        field: FieldId::ScanPath(r),
    });
    assert_eq!(
        w.view().databases[1].roots[0].scan_path,
        common::root("/theirs")
    );
    assert!(w.drain_commands().is_empty());
}

#[test]
fn keeping_mine_in_a_conflict_writes_my_value() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    type_into(&mut w, FieldId::ScanPath(r), &common::root("/mine"));
    let theirs =
        portable_roots(DOC).replace(&common::root("/home/me/docs"), &common::root("/theirs"));
    w.send(Ev::ConfigReloaded { text: theirs });
    w.send(Ev::FieldMineKept {
        field: FieldId::ScanPath(r),
    });
    let text = written(&mut w);
    assert!(text.contains(&common::root("/mine")) && !text.contains("/theirs"));
    assert_eq!(w.view().databases[1].roots[0].scan_path_conflict, None);
}

#[test]
fn an_outside_change_elsewhere_in_the_database_keeps_what_is_typed() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    type_into(&mut w, FieldId::ScanPath(r), &common::root("/mine"));
    // the file turns a Database option: another field, not touched here
    let theirs = portable_roots(DOC).replace(
        "[databases.docs]\n",
        "[databases.docs]\none_filesystem = false\n",
    );
    w.send(Ev::ConfigReloaded { text: theirs });
    let view = w.view();
    assert_eq!(view.databases[1].roots[0].scan_path, common::root("/mine"));
    assert_eq!(view.databases[1].roots[0].scan_path_conflict, None);
    assert!(
        !view.databases[1].one_filesystem,
        "the file's value shows live"
    );
    w.send(Ev::FieldCommitted {
        field: FieldId::ScanPath(r),
    });
    let text = written(&mut w);
    let config = Config::parse(&text).unwrap();
    let d = config.database("docs").unwrap();
    assert!(!d.one_filesystem());
    assert_eq!(
        d.roots()[0].scan_path().to_str(),
        Some(common::root("/mine").as_str())
    );
}

#[test]
fn save_on_closing_writes_what_is_valid_and_stays_open_for_the_rest() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    let media = db(&w, "media");
    type_into(&mut w, FieldId::ScanPath(r), "relative");
    type_into(&mut w, FieldId::DatabaseName(media), "movies");
    w.send(Ev::FooterPressed);
    // the window stays until the host has written
    let cmds = w.drain_commands();
    assert_eq!(cmds.len(), 1, "{cmds:?}");
    let Cmd::WriteConfig { id, text, .. } = &cmds[0] else {
        panic!("{cmds:?}")
    };
    assert!(text.contains("[databases.movies]"));
    assert!(text.contains(&common::root("/home/me/docs")));
    w.send(Ev::ConfigWritten { id: *id });
    assert!(w.drain_commands().is_empty());
    assert!(w.view().databases[1].roots[0].scan_path_error.is_some());
}

#[test]
fn closing_waits_for_the_write_and_the_index_deletion_is_queued_first() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::RemoveDatabaseRequested { database: docs });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::CloseRequested);
    assert!(w.drain_commands().is_empty());
    w.send(Ev::ConfigWritten { id });
    assert_eq!(
        w.drain_commands(),
        [
            Cmd::DeleteIndex {
                database: "docs".into()
            },
            Cmd::CloseWindow
        ]
    );
}

#[test]
fn a_failed_write_keeps_the_window_open_and_discard_closes_it() {
    let mut w = window();
    let media = db(&w, "media");
    type_into(&mut w, FieldId::DatabaseName(media), "movies");
    w.send(Ev::FooterPressed);
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWriteFailed { id });
    assert!(w.drain_commands().is_empty());
    assert!(w.view().config_write_error.is_some());
    w.send(Ev::CloseRequested);
    assert!(w.drain_commands().is_empty());
    assert!(w.view().close_question.is_some());
    w.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
}

#[test]
fn a_second_save_waits_for_the_write_so_a_confirmed_index_deletion_still_happens() {
    let mut w = window();
    let media = db(&w, "media");
    let other = db(&w, "docs");
    type_into(&mut w, FieldId::DatabaseName(other), "others");
    w.send(Ev::FooterPressed);
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWriteFailed { id });
    assert!(w.drain_commands().is_empty());
    // the removal is written at once; pressing Save again must not leave
    // before that write is answered
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::FooterPressed);
    assert!(w.drain_commands().is_empty());
    w.send(Ev::ConfigWritten { id });
    assert_eq!(
        w.drain_commands(),
        [
            Cmd::DeleteIndex {
                database: "media".into()
            },
            Cmd::CloseWindow
        ]
    );
}

#[test]
fn text_typed_after_a_failed_save_is_written_by_the_next_one() {
    let mut w = window();
    let media = db(&w, "media");
    type_into(&mut w, FieldId::DatabaseName(media), "movies");
    w.send(Ev::FooterPressed);
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWriteFailed { id });
    w.drain_commands();
    type_into(&mut w, FieldId::DatabaseName(media), "films");
    w.send(Ev::FooterPressed);
    let commands = w.drain_commands();
    assert!(
        matches!(commands.as_slice(), [Cmd::WriteConfig { text, .. }] if text.contains("films")),
        "{commands:?}"
    );
    let Cmd::WriteConfig { id, .. } = &commands[0] else {
        unreachable!()
    };
    w.send(Ev::ConfigWritten { id: *id });
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
}

fn database_names(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Config::parse(text)
        .unwrap()
        .databases()
        .iter()
        .map(|d| d.name().to_string())
        .collect();
    names.sort();
    names
}

#[test]
fn a_rename_refused_for_its_new_name_still_holds_its_old_name_against_another_rename() {
    let mut w = window();
    let (media, docs) = (db(&w, "media"), db(&w, "docs"));
    edit(&mut w, FieldId::DatabaseName(media), "bad name");
    w.drain_commands();
    // media goes back to "media" in the file, so docs cannot take that name
    edit(&mut w, FieldId::DatabaseName(docs), "media");
    let commands = w.drain_commands();
    for c in &commands {
        if let Cmd::WriteConfig { text, .. } = c {
            assert_eq!(database_names(text), ["docs", "media"]);
            assert!(text.contains("/home/me/docs"));
            assert!(text.contains("/data/media"));
        }
    }
    let view = w.view();
    assert!(view.databases.iter().all(|d| d.error.is_some()));
}

#[test]
fn removing_a_database_does_not_release_a_refused_rename_in_the_same_write() {
    let mut w = window();
    let (media, docs) = (db(&w, "media"), db(&w, "docs"));
    edit(&mut w, FieldId::DatabaseName(media), "docs");
    assert!(w.drain_commands().is_empty());
    w.send(Ev::RemoveDatabaseRequested { database: docs });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    let commands = w.drain_commands();
    let text = commands
        .iter()
        .find_map(|c| match c {
            Cmd::WriteConfig { text, .. } => Some(text.clone()),
            _ => None,
        })
        .expect("the removal is written");
    assert_eq!(database_names(&text), ["media"]);
    let id = commands
        .iter()
        .find_map(|c| match c {
            Cmd::WriteConfig { id, .. } => Some(*id),
            _ => None,
        })
        .unwrap();
    w.send(Ev::ConfigWritten { id });
    let commands = w.drain_commands();
    // the file is known not to have "docs": its Index goes first, so the
    // renamed Database does not pick it up, then the rename is written
    let delete = commands
        .iter()
        .position(|c| matches!(c, Cmd::DeleteIndex { database } if database == "docs"))
        .expect("the Index of the removed docs is deleted");
    let write = commands
        .iter()
        .position(|c| matches!(c, Cmd::WriteConfig { .. }))
        .expect("the rename is written");
    assert!(delete < write, "{commands:?}");
    // the name is free now: the rename is written as soon as the removal landed
    assert_eq!(w.view().databases[0].name, "docs");
    let text = commands
        .iter()
        .find_map(|c| match c {
            Cmd::WriteConfig { text, .. } => Some(text.clone()),
            _ => None,
        })
        .expect("the rename is written after the removal");
    assert_eq!(database_names(&text), ["docs"]);
}

#[test]
fn after_two_failed_writes_the_next_commit_still_writes_a_valid_config() {
    let mut w = window();
    let media = db(&w, "media");
    w.send(Ev::OneFilesystemSet {
        database: media,
        value: true,
    });
    let Cmd::WriteConfig { id: first, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    // while it is in flight: a new Database with a folder (a second write)
    w.send(Ev::AddDatabase);
    let new = w.view().databases.last().unwrap().id;
    w.send(Ev::AddRootByPickingRequested { database: new });
    w.drain_commands();
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(new),
        path: common::root("/srv/books"),
    });
    let Cmd::WriteConfig { id: second, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWriteFailed { id: first });
    w.send(Ev::ConfigWriteFailed { id: second });
    edit(&mut w, FieldId::DatabaseName(media), "movies");
    let text = apply(&mut w);
    let config = Config::parse(&text).expect("what is written is a valid config");
    assert!(config.database("movies").is_some());
    assert_eq!(
        config.database("database").unwrap().roots()[0]
            .scan_path()
            .to_str(),
        Some(common::root("/srv/books").as_str())
    );
}

#[test]
fn a_hand_edit_that_restores_an_older_text_of_ours_is_an_outside_change() {
    let mut w = window();
    let media = db(&w, "media");
    let mut texts = Vec::new();
    for value in [true, false] {
        w.send(Ev::OneFilesystemSet {
            database: media,
            value,
        });
        let Cmd::WriteConfig { id, text, .. } = w.drain_commands().remove(0) else {
            panic!()
        };
        w.send(Ev::ConfigWritten { id });
        texts.push(text);
    }
    // the watcher reports the newest write, which retires the older ones
    w.send(Ev::ConfigReloaded {
        text: texts[1].clone(),
    });
    assert!(!w.view().databases[0].one_filesystem);
    // a hand edit turns it back to what the first write said
    w.send(Ev::ConfigReloaded {
        text: texts[0].clone(),
    });
    assert!(w.view().databases[0].one_filesystem);
}

#[test]
fn a_poll_that_finds_the_file_as_we_wrote_it_retires_the_older_texts_of_ours() {
    let mut w = window();
    let media = db(&w, "media");
    let mut texts = Vec::new();
    for value in [true, false] {
        w.send(Ev::OneFilesystemSet {
            database: media,
            value,
        });
        let Cmd::WriteConfig { id, text, .. } = w.drain_commands().remove(0) else {
            panic!()
        };
        w.send(Ev::ConfigWritten { id });
        texts.push(text);
    }
    // the watcher saw the file only at its end state (the same as before
    // the toggles) and reported nothing, but says the file is steady
    w.send(Ev::ConfigObserved {
        text: texts[1].clone(),
    });
    w.send(Ev::ConfigReloaded {
        text: texts[0].clone(),
    });
    assert!(w.view().databases[0].one_filesystem);
}

#[test]
fn a_poll_that_finds_the_file_as_one_of_our_older_texts_takes_it_as_a_hand_edit() {
    let mut w = window();
    let media = db(&w, "media");
    let mut texts = Vec::new();
    for value in [true, false] {
        w.send(Ev::OneFilesystemSet {
            database: media,
            value,
        });
        let Cmd::WriteConfig { id, text, .. } = w.drain_commands().remove(0) else {
            panic!()
        };
        w.send(Ev::ConfigWritten { id });
        texts.push(text);
    }
    // a hand edit put the file back to our first text: the report of the
    // change looks like an echo, the poll that finds it so does not
    w.send(Ev::ConfigReloaded {
        text: texts[0].clone(),
    });
    w.send(Ev::ConfigObserved {
        text: texts[0].clone(),
    });
    assert!(w.view().databases[0].one_filesystem);
}

#[test]
fn an_edit_whose_write_failed_is_not_shown_as_saved_after_another_write_succeeds() {
    use locate64_core::settings_window::Theme;
    let mut w = window();
    let media = db(&w, "media");
    edit(&mut w, FieldId::DatabaseName(media), "movies");
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWriteFailed { id });
    assert!(w.view().config_write_error.is_some());
    // an unrelated write goes through meanwhile
    w.send(Ev::ThemeChosen(Theme::Dark));
    let Cmd::WriteConfig { id, text, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    assert!(!text.contains("movies"));
    w.send(Ev::ConfigWritten { id });
    // the rename was not written: it is tried again
    let retried = apply(&mut w);
    assert!(retried.contains("movies"));
}

#[test]
fn when_both_writes_fail_a_change_outside_the_databases_is_not_lost() {
    use locate64_core::settings_window::Theme;
    let mut w = window();
    let media = db(&w, "media");
    edit(&mut w, FieldId::DatabaseName(media), "movies");
    let Cmd::WriteConfig { id: first, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ThemeChosen(Theme::Dark));
    let Cmd::WriteConfig { id: second, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWriteFailed { id: first });
    w.send(Ev::ConfigWriteFailed { id: second });
    assert_eq!(w.view().appearance.theme, Theme::Dark);
    // the next write has both
    w.send(Ev::FieldCommitted {
        field: FieldId::DatabaseName(media),
    });
    let text = apply(&mut w);
    assert!(text.contains("movies"));
    assert!(text.contains("dark"));
}

fn excludes_of(w: &SettingsWindow) -> Vec<(String, Option<String>)> {
    w.view().databases[0].roots[0]
        .exclude
        .iter()
        .map(|g| (g.glob.clone(), g.conflict.clone()))
        .collect()
}

const GLOBS: &str = "[databases.media]\n[[databases.media.roots]]\nscan_path = \"/data/media\"\nexclude = [\"a/\", \"b/\"]\n";

#[test]
fn a_glob_being_typed_follows_its_value_when_the_file_inserts_one_before_it() {
    let mut w = SettingsWindow::new(&portable_roots(GLOBS), Platform::default()).unwrap();
    let root = root_id(&w, "media", 0);
    type_into(&mut w, FieldId::Exclude(root, 1), "mine/");
    w.send(Ev::ConfigReloaded {
        text: portable_roots(&GLOBS.replace("[\"a/\"", "[\"new/\", \"a/\"")),
    });
    // "new/" is the file's, "mine/" is still where "b/" went, and no conflict
    assert_eq!(
        excludes_of(&w),
        [
            ("new/".to_string(), None),
            ("a/".to_string(), None),
            ("mine/".to_string(), None)
        ]
    );
    w.send(Ev::FieldCommitted {
        field: FieldId::Exclude(root, 2),
    });
    let text = apply(&mut w);
    assert!(text.contains("\"new/\", \"a/\", \"mine/\""), "{text}");
}

#[test]
fn a_glob_being_typed_that_the_file_dropped_is_kept() {
    let mut w = SettingsWindow::new(&portable_roots(GLOBS), Platform::default()).unwrap();
    let root = root_id(&w, "media", 0);
    type_into(&mut w, FieldId::Exclude(root, 1), "mine/");
    w.send(Ev::ConfigReloaded {
        text: portable_roots(&GLOBS.replace(", \"b/\"", "")),
    });
    let globs: Vec<String> = excludes_of(&w).into_iter().map(|g| g.0).collect();
    assert_eq!(globs, ["a/", "mine/"]);
}

#[test]
fn a_root_being_edited_stays_when_the_file_adds_one_and_renames_it() {
    let mut w = window();
    let root = root_id(&w, "docs", 0);
    type_into(
        &mut w,
        FieldId::ScanPath(root),
        &common::root("/home/me/mine"),
    );
    let outside = portable_roots(DOC).replace(
        "scan_path = \"/home/me/docs\"",
        "scan_path = \"/home/me/theirs\"\n\n[[databases.docs.roots]]\nscan_path = \"/home/me/more\"",
    );
    w.send(Ev::ConfigReloaded { text: outside });
    assert!(w.drain_commands().is_empty());
    let view = w.view();
    let docs = view.databases.iter().find(|d| d.name == "docs").unwrap();
    let paths: Vec<&str> = docs.roots.iter().map(|r| r.scan_path.as_str()).collect();
    assert!(
        paths.contains(&common::root("/home/me/mine").as_str()),
        "{paths:?}"
    );
    assert!(paths.contains(&common::root("/home/me/theirs").as_str()));
    assert!(paths.contains(&common::root("/home/me/more").as_str()));
}

#[test]
fn a_database_already_invalid_in_the_file_still_takes_an_unrelated_valid_edit() {
    let text = portable_roots(
        "[databases.docs]\n[[databases.docs.roots]]\nscan_path = \"/data/docs\"\n[[databases.docs.roots]]\nscan_path = \"rel\"\n",
    );
    let mut w = SettingsWindow::new(&text, Platform::default()).unwrap();
    let root = root_id(&w, "docs", 0);
    type_into(
        &mut w,
        FieldId::ScanPath(root),
        &common::root("/data/other"),
    );
    w.send(Ev::FieldCommitted {
        field: FieldId::ScanPath(root),
    });
    let written = w.drain_commands().into_iter().find_map(|c| match c {
        Cmd::WriteConfig { text, .. } => Some(text),
        _ => None,
    });
    let written = written.expect("the valid edit is written");
    assert!(written.contains(&common::root("/data/other")), "{written}");
}

fn globs_written(text: &str) -> Vec<String> {
    Config::parse(text).unwrap().database("g").unwrap().roots()[0]
        .exclude()
        .to_vec()
}

fn globs_window(list: &str) -> SettingsWindow {
    let text = portable_roots(&format!(
        "[databases.g]\n[[databases.g.roots]]\nscan_path = \"/data/g\"\nexclude = {list}\n"
    ));
    SettingsWindow::new(&text, Platform::default()).unwrap()
}

#[test]
fn a_refused_glob_goes_back_to_the_glob_it_replaced_when_another_is_removed() {
    let mut w = globs_window("[\"a/\", \"b/\", \"c/\"]");
    let r = root_id(&w, "g", 0);
    edit(&mut w, FieldId::Exclude(r, 2), "[");
    w.drain_commands();
    w.send(Ev::ExcludeRemoved { root: r, index: 0 });
    assert_eq!(globs_written(&apply(&mut w)), ["b/", "c/"]);
}

#[test]
fn a_refused_new_glob_is_dropped_not_written_as_a_copy_of_another() {
    let mut w = globs_window("[\"a/\"]");
    let r = root_id(&w, "g", 0);
    w.send(Ev::ExcludeAdded {
        root: r,
        glob: "[".into(),
    });
    w.drain_commands();
    w.send(Ev::ExcludeAdded {
        root: r,
        glob: "c/".into(),
    });
    assert_eq!(globs_written(&apply(&mut w)), ["a/", "c/"]);
}

#[test]
fn the_glob_a_refused_one_replaced_is_still_known_after_earlier_writes() {
    let mut w = globs_window("[\"a/\", \"b/\", \"c/\"]");
    let r = root_id(&w, "g", 0);
    w.send(Ev::ExcludeRemoved { root: r, index: 0 });
    let cmds = w.drain_commands();
    let [Cmd::WriteConfig { id, text, .. }] = cmds.as_slice() else {
        panic!("expected one write, got {cmds:?}");
    };
    assert_eq!(globs_written(text), ["b/", "c/"]);
    w.send(Ev::ConfigWritten { id: *id });
    edit(&mut w, FieldId::Exclude(r, 1), "[");
    w.drain_commands();
    w.send(Ev::ExcludeRemoved { root: r, index: 0 });
    assert_eq!(globs_written(&apply(&mut w)), ["c/"]);
}

fn two_roots(a: &str, b: &str) -> SettingsWindow {
    let text = portable_roots(&format!(
        "[databases.g]\n[[databases.g.roots]]\nscan_path = \"{a}\"\n[[databases.g.roots]]\nscan_path = \"{b}\"\n"
    ));
    SettingsWindow::new(&text, Platform::default()).unwrap()
}

fn root_errors(w: &SettingsWindow) -> Vec<bool> {
    w.view().databases[0]
        .roots
        .iter()
        .map(|r| r.scan_path_error.is_some())
        .collect()
}

#[test]
fn an_overlap_is_shown_on_the_root_that_was_changed() {
    let mut w = two_roots("/d", "/e");
    let r = root_id(&w, "g", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/e/sub"));
    assert_eq!(root_errors(&w), [true, false]);
    let mut w = two_roots("/d", "/e");
    let r = root_id(&w, "g", 1);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/d/sub"));
    assert_eq!(root_errors(&w), [false, true]);
}

#[test]
fn a_duplicate_published_path_is_shown_on_the_root_that_was_changed() {
    let text = portable_roots(
        "[databases.g]\n[[databases.g.roots]]\nscan_path = \"/d\"\npublished_path = \"/p1\"\n[[databases.g.roots]]\nscan_path = \"/e\"\npublished_path = \"/p2\"\n",
    );
    let mut w = SettingsWindow::new(&text, Platform::default()).unwrap();
    let r = root_id(&w, "g", 0);
    edit(&mut w, FieldId::PublishedPath(r), &common::root("/p2"));
    let errors: Vec<bool> = w.view().databases[0]
        .roots
        .iter()
        .map(|r| r.published_path_error.is_some())
        .collect();
    assert_eq!(errors, [true, false]);
}

#[test]
fn fixing_one_of_two_relative_roots_is_written_and_the_other_keeps_its_own_error() {
    let mut w = two_roots("rel1", "rel2");
    let r = root_id(&w, "g", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/x"));
    assert_eq!(root_errors(&w), [false, true]);
    let text = apply(&mut w);
    assert!(text.contains(&common::root("/x")), "{text}");
}

/// Every config text a window asks to write must load.
fn assert_writes_load(commands: &[Cmd]) {
    for c in commands {
        if let Cmd::WriteConfig { text, .. } = c {
            assert!(Config::parse(text).is_ok(), "unloadable write:\n{text}");
        }
    }
}

#[test]
fn a_refused_root_sharing_a_scan_path_is_not_written_with_the_next_edit() {
    let doc = format!(
        "[databases.d]\n\n[[databases.d.roots]]\nscan_path = \"{a}\"\n\n[[databases.d.roots]]\nscan_path = \"{b}\"\n",
        a = common::root("/a"),
        b = common::root("/b")
    );
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let second = root_id(&w, "d", 1);
    // /b becomes /a: refused
    edit(&mut w, FieldId::ScanPath(second), &common::root("/a"));
    assert_writes_load(&w.drain_commands());
    // a change to the same Root, valid in itself, must not carry it along
    edit(
        &mut w,
        FieldId::PublishedPath(second),
        &common::root("/foo"),
    );
    assert_writes_load(&w.drain_commands());
    assert!(w.view().databases[0].roots[1].scan_path_error.is_some());
}

#[test]
fn a_root_picked_on_a_scan_path_already_used_is_not_written_with_its_next_edit() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(docs),
        path: common::root("/home/me/docs"),
    });
    assert_writes_load(&w.drain_commands());
    let added = root_id(&w, "docs", 1);
    w.send(Ev::ExcludeAdded {
        root: added,
        glob: "[".into(),
    });
    assert_writes_load(&w.drain_commands());
    edit(&mut w, FieldId::PublishedPath(added), &common::root("/x"));
    assert_writes_load(&w.drain_commands());
}

#[test]
fn a_published_path_that_differs_only_by_a_trailing_slash_is_a_duplicate() {
    let mut w = window();
    let docs = db(&w, "docs");
    w.send(Ev::AddRoot { database: docs });
    let r = root_id(&w, "docs", 1);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/other"));
    w.drain_commands();
    edit(
        &mut w,
        FieldId::PublishedPath(r),
        &format!("{}/", common::root("/home/me/docs")),
    );
    let view = w.view();
    assert_eq!(
        view.databases[1].roots[1]
            .published_path_error
            .as_ref()
            .map(|e| e.id),
        Some("settings-error-published-path-duplicate")
    );
    assert_writes_load(&w.drain_commands());
}

#[test]
fn removing_a_glob_after_a_failed_edit_and_an_outside_change_elsewhere_removes_the_right_one() {
    let doc = format!(
        "[databases.d]\n\n[[databases.d.roots]]\nscan_path = \"{a}\"\nexclude = [\"**/x\"]\n",
        a = common::root("/a")
    );
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let r = root_id(&w, "d", 0);
    // a failed write leaves the Root edited and unsaved
    edit(&mut w, FieldId::ScanPath(r), &common::root("/a2"));
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWriteFailed { id });
    w.drain_commands();
    // the file changes elsewhere, not in this Root's globs
    w.send(Ev::ConfigReloaded {
        text: format!(
            "{doc}\n[[databases.d.roots]]\nscan_path = \"{b}\"\n",
            b = common::root("/b")
        ),
    });
    w.drain_commands();
    w.send(Ev::ExcludeRemoved { root: r, index: 0 });
    assert!(w.view().databases[0].roots[0].exclude.is_empty());
}

#[test]
fn a_refused_glob_and_a_failed_removal_are_not_doubled_by_the_files_own_change() {
    let doc = format!(
        "[databases.d]\n\n[[databases.d.roots]]\nscan_path = \"{a}\"\nexclude = [\"x\", \"y\", \"z\"]\n",
        a = common::root("/a")
    );
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let r = root_id(&w, "d", 0);
    w.send(Ev::ExcludeAdded {
        root: r,
        glob: "[".into(),
    });
    w.send(Ev::ExcludeAdded {
        root: r,
        glob: "good".into(),
    });
    let text = apply(&mut w);
    // the file adds a glob of its own meanwhile
    let reloaded = text.replace("\"good\"", "\"good\", \"n\"");
    w.send(Ev::ConfigReloaded { text: reloaded });
    let globs: Vec<String> = w.view().databases[0].roots[0]
        .exclude
        .iter()
        .map(|g| g.glob.clone())
        .collect();
    assert_eq!(
        globs.iter().filter(|g| *g == "good").count(),
        1,
        "{globs:?}"
    );
    assert!(globs.contains(&"n".to_string()), "{globs:?}");
    assert!(
        globs.contains(&"[".to_string()),
        "the refused glob stays: {globs:?}"
    );
    // a failed removal, then an outside append
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let r = root_id(&w, "d", 0);
    w.send(Ev::ExcludeRemoved { root: r, index: 1 });
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigReloaded {
        text: doc.replace("\"z\"]", "\"z\", \"n\"]"),
    });
    w.send(Ev::ConfigWriteFailed { id });
    let globs: Vec<String> = w.view().databases[0].roots[0]
        .exclude
        .iter()
        .map(|g| g.glob.clone())
        .collect();
    assert_eq!(globs.iter().filter(|g| *g == "z").count(), 1, "{globs:?}");
}

#[test]
fn a_removal_a_reload_makes_valid_is_written() {
    // the only Root of a Database is removed (refused: no Roots), then the
    // file gives it another one: the removal is valid now and is written
    let doc = format!(
        "[databases.d]\n\n[[databases.d.roots]]\nscan_path = \"{a}\"\n",
        a = common::root("/a")
    );
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let r = root_id(&w, "d", 0);
    w.send(Ev::RemoveRoot { root: r });
    assert!(w.drain_commands().is_empty());
    let more = format!(
        "{doc}\n[[databases.d.roots]]\nscan_path = \"{b}\"\n",
        b = common::root("/b")
    );
    w.send(Ev::ConfigReloaded { text: more });
    let text = apply(&mut w);
    assert!(!text.contains(&common::root("/a")), "{text}");
    assert!(text.contains(&common::root("/b")), "{text}");
}

#[test]
fn a_write_that_would_not_load_is_refused_while_the_applied_config_loads() {
    use locate64_core::settings_window::refused_write;
    let good = format!(
        "[databases.d]\n\n[[databases.d.roots]]\nscan_path = \"{}\"\n",
        common::root("/a")
    );
    let bad = good.replace("exclude", "x") + "exclude = [\"[\"]\n";
    assert!(refused_write(&good, &bad).is_some());
    assert!(refused_write(&good, &good).is_none());
    // a file that did not load to begin with is not ours to judge
    assert!(refused_write(&bad, &bad).is_none());
}

#[test]
fn a_preset_added_over_a_refused_glob_does_not_write_the_taken_back_glob_twice() {
    let doc = format!(
        "[databases.d]\n\n[[databases.d.roots]]\nscan_path = \"{}\"\nexclude = [\"**/.git\"]\n",
        common::root("/a")
    );
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let r = root_id(&w, "d", 0);
    // the glob is edited to something refused (it is taken back to **/.git)
    edit(&mut w, FieldId::Exclude(r, 0), "[");
    w.drain_commands();
    w.send(Ev::ExcludePresetAdded {
        root: r,
        preset: ExcludePreset::Git,
    });
    for c in w.drain_commands() {
        if let Cmd::WriteConfig { text, .. } = c {
            assert_eq!(text.matches("**/.git").count(), 1, "{text}");
        }
    }
}

#[test]
fn a_glob_of_ours_the_file_now_has_too_is_not_doubled() {
    let doc = format!(
        "[databases.d]\n\n[[databases.d.roots]]\nscan_path = \"{a}\"\nexclude = [\"x\"]\n",
        a = common::root("/a")
    );
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let r = root_id(&w, "d", 0);
    w.send(Ev::ExcludeAdded {
        root: r,
        glob: "good".into(),
    });
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigWriteFailed { id });
    // somebody adds the same glob by hand
    w.send(Ev::ConfigReloaded {
        text: doc.replace("[\"x\"]", "[\"x\", \"good\"]"),
    });
    let globs: Vec<String> = w.view().databases[0].roots[0]
        .exclude
        .iter()
        .map(|g| g.glob.clone())
        .collect();
    assert_eq!(globs, ["x", "good"]);
}

#[test]
fn a_second_click_on_a_glob_that_is_already_removed_does_nothing() {
    let doc = format!(
        "[databases.d]\n\n[[databases.d.roots]]\nscan_path = \"{a}\"\nexclude = [\"**/x\"]\n",
        a = common::root("/a")
    );
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let r = root_id(&w, "d", 0);
    w.send(Ev::ExcludeRemoved { root: r, index: 0 });
    w.send(Ev::ExcludeRemoved { root: r, index: 0 });
    assert!(w.view().databases[0].roots[0].exclude.is_empty());
}

#[test]
fn a_glob_the_file_inserts_before_ours_does_not_double_a_refused_glob_or_a_failed_removal() {
    let doc = format!(
        "[databases.d]\n\n[[databases.d.roots]]\nscan_path = \"{a}\"\nexclude = [\"x\", \"y\", \"z\"]\n",
        a = common::root("/a")
    );
    let globs = |w: &SettingsWindow| -> Vec<String> {
        w.view().databases[0].roots[0]
            .exclude
            .iter()
            .map(|g| g.glob.clone())
            .collect()
    };
    // a refused glob and a good one, then the file inserts one in front
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let r = root_id(&w, "d", 0);
    w.send(Ev::ExcludeAdded {
        root: r,
        glob: "[".into(),
    });
    w.send(Ev::ExcludeAdded {
        root: r,
        glob: "good".into(),
    });
    let text = apply(&mut w);
    w.send(Ev::ConfigReloaded {
        text: text.replace("[\"x\"", "[\"n\", \"x\""),
    });
    let g = globs(&w);
    assert_eq!(g.iter().filter(|g| *g == "good").count(), 1, "{g:?}");
    assert_eq!(g.iter().filter(|g| *g == "[").count(), 1, "{g:?}");
    assert_eq!(g.iter().filter(|g| *g == "n").count(), 1, "{g:?}");
    // a removal in flight that fails, while the file inserts one in front
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let r = root_id(&w, "d", 0);
    w.send(Ev::ExcludeRemoved { root: r, index: 1 });
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::ConfigReloaded {
        text: doc.replace("[\"x\"", "[\"n\", \"x\""),
    });
    // the removal is carried by a new write on the file's text
    assert_eq!(globs(&w), ["n", "x", "z"]);
    let Cmd::WriteConfig { id: second, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    // the first one's failure settles nothing: the second decides
    w.send(Ev::ConfigWriteFailed { id });
    assert_eq!(globs(&w), ["n", "x", "z"]);
    w.send(Ev::ConfigWriteFailed { id: second });
    // the removal stays shown, unsaved, until the next commit tries again
    let g = globs(&w);
    assert_eq!(g.iter().filter(|g| *g == "y").count(), 0, "{g:?}");
    assert_eq!(g.iter().filter(|g| *g == "n").count(), 1, "{g:?}");
    assert_eq!(g.len(), 3, "{g:?}");
}

// What a reload must never write: text that is only typed in a field, and the
// glob or Root the file dropped meanwhile.

const KEPT_GLOBS: &str = "[databases.g]\n[[databases.g.roots]]\nscan_path = \"/data/g\"\nexclude = [\"x\", \"y\", \"z\"]\n[[databases.g.roots]]\nscan_path = \"/data/h\"\n";
const KEPT_ROOTS: &str = "[databases.g]\n[[databases.g.roots]]\nscan_path = \"/data/a\"\n[[databases.g.roots]]\nscan_path = \"/data/b\"\n";

/// A window where something is typed in and the file then drops it: the
/// window, the held field, and the typed text.
fn dropped_while_typed(scenario: usize) -> (SettingsWindow, FieldId, String) {
    let text = |t: &str| portable_roots(t);
    let globs_doc = |list: &str| text(&KEPT_GLOBS.replace("[\"x\", \"y\", \"z\"]", list));
    let (mut w, typed_in, typed, outside) = match scenario {
        // a glob typed in, the file drops it
        0 => {
            let w = SettingsWindow::new(&globs_doc("[\"x\", \"y\", \"z\"]"), Platform::default())
                .unwrap();
            (w, 1usize, "**", globs_doc("[\"x\", \"z\"]"))
        }
        // the file changes it past recognition and adds one
        1 => {
            let w = SettingsWindow::new(&globs_doc("[\"x\", \"y\", \"z\"]"), Platform::default())
                .unwrap();
            (w, 1, "**", globs_doc("[\"x\", \"y2\", \"z\", \"n\"]"))
        }
        // already in conflict, and then the file drops it
        2 => {
            let mut w =
                SettingsWindow::new(&globs_doc("[\"x\", \"y\", \"z\"]"), Platform::default())
                    .unwrap();
            let r = root_id(&w, "g", 0);
            type_into(&mut w, FieldId::Exclude(r, 1), "**");
            w.send(Ev::ConfigReloaded {
                text: globs_doc("[\"x\", \"y2\", \"z\"]"),
            });
            assert!(w.drain_commands().is_empty());
            assert_eq!(
                excludes_of(&w)[1],
                ("**".to_string(), Some("y2".to_string()))
            );
            (w, 1, "**", globs_doc("[\"x\", \"z\"]"))
        }
        _ => unreachable!(),
    };
    let r = root_id(&w, "g", 0);
    if scenario != 2 {
        type_into(&mut w, FieldId::Exclude(r, typed_in), typed);
    }
    w.send(Ev::ConfigReloaded { text: outside });
    assert!(w.drain_commands().is_empty(), "the reload wrote");
    let held = excludes_of(&w)
        .iter()
        .position(|(g, c)| g == typed && c.as_deref() == Some(""))
        .expect("the typed glob stays, marked: the file has no value now");
    (w, FieldId::Exclude(r, held), typed.to_string())
}

fn dropped_root_while_typed(scenario: usize) -> (SettingsWindow, FieldId, String) {
    let doc = |t: &str| portable_roots(t);
    let mut w = SettingsWindow::new(&doc(KEPT_ROOTS), Platform::default()).unwrap();
    let first = root_id(&w, "g", 0);
    let (typed, outside) = match scenario {
        // the file removes the Root
        0 => (
            common::root("/data/a2"),
            doc(&KEPT_ROOTS.replace("[[databases.g.roots]]\nscan_path = \"/data/a\"\n", "")),
        ),
        // the file changes it past recognition and adds one
        _ => (
            common::root("/data/old"),
            doc(&KEPT_ROOTS.replace(
                "/data/a\"",
                "/data/theirs\"\n[[databases.g.roots]]\nscan_path = \"/data/more\"",
            )),
        ),
    };
    type_into(&mut w, FieldId::ScanPath(first), &typed);
    w.send(Ev::ConfigReloaded { text: outside });
    assert!(w.drain_commands().is_empty(), "the reload wrote");
    let view = w.view();
    let held = view.databases[0]
        .roots
        .iter()
        .find(|r| r.scan_path == typed && r.scan_path_conflict.as_deref() == Some(""))
        .expect("the typed Root stays, marked: the file has no value now");
    (w, FieldId::ScanPath(held.id), typed)
}

type Scenario = Box<dyn Fn() -> (SettingsWindow, FieldId, String)>;

fn all_dropped() -> Vec<(&'static str, Scenario)> {
    vec![
        ("glob dropped", Box::new(|| dropped_while_typed(0))),
        (
            "glob changed past recognition",
            Box::new(|| dropped_while_typed(1)),
        ),
        (
            "glob in conflict dropped",
            Box::new(|| dropped_while_typed(2)),
        ),
        ("root removed", Box::new(|| dropped_root_while_typed(0))),
        (
            "root changed past recognition",
            Box::new(|| dropped_root_while_typed(1)),
        ),
    ]
}

fn written_texts(w: &mut SettingsWindow) -> Vec<String> {
    w.drain_commands()
        .into_iter()
        .filter_map(|c| match c {
            Cmd::WriteConfig { text, .. } => Some(text),
            _ => None,
        })
        .collect()
}

#[test]
fn typed_text_the_file_dropped_is_not_written_by_an_unrelated_save_a_blur_or_close() {
    use locate64_core::settings_window::Theme;
    for (name, make) in all_dropped() {
        // an unrelated save
        let (mut w, _, typed) = make();
        w.send(Ev::ThemeChosen(Theme::Dark));
        for text in written_texts(&mut w) {
            assert!(!text.contains(&typed), "{name}: {text}");
            assert!(
                !text.contains("/data/a\"") || !name.starts_with("root"),
                "{name}: {text}"
            );
        }
        assert!(
            !excludes_or_roots_gone(&w, &typed),
            "{name}: the held item went from the view"
        );
        // the focus leaves the field
        let (mut w, field, typed) = make();
        w.send(Ev::FieldCommitted { field });
        assert!(written_texts(&mut w).is_empty(), "{name}: blur wrote");
        assert!(!excludes_or_roots_gone(&w, &typed), "{name}");
        // closing
        let (mut w, _, typed) = make();
        w.send(Ev::FooterPressed);
        for text in written_texts(&mut w) {
            assert!(!text.contains(&typed), "{name}: close wrote {text}");
        }
    }
}

fn excludes_or_roots_gone(w: &SettingsWindow, typed: &str) -> bool {
    let view = w.view();
    !view.databases[0]
        .roots
        .iter()
        .any(|r| r.scan_path == typed || r.exclude.iter().any(|g| g.glob == typed))
}

#[test]
fn keep_mine_on_what_the_file_dropped_adds_it_back_with_the_typed_text() {
    for (name, make) in all_dropped() {
        let (mut w, field, typed) = make();
        w.send(Ev::FieldMineKept { field });
        let texts = written_texts(&mut w);
        let text = texts
            .last()
            .unwrap_or_else(|| panic!("{name}: nothing written"));
        assert!(text.contains(&typed), "{name}: {text}");
        assert!(
            w.view().databases[0]
                .roots
                .iter()
                .all(|r| r.scan_path_conflict.is_none())
        );
    }
}

#[test]
fn use_the_files_value_on_what_it_dropped_removes_it_and_writes_nothing() {
    for (name, make) in all_dropped() {
        let (mut w, field, typed) = make();
        w.send(Ev::FieldFileValueUsed { field });
        assert!(written_texts(&mut w).is_empty(), "{name}");
        assert!(excludes_or_roots_gone(&w, &typed), "{name}: still shown");
        // and nothing brings it back
        w.send(Ev::FooterPressed);
        for text in written_texts(&mut w) {
            assert!(!text.contains(&typed), "{name}: {text}");
        }
    }
}

#[test]
fn a_close_request_while_saving_does_not_wait_for_the_write_any_further() {
    let mut w = window();
    let media = db(&w, "media");
    type_into(&mut w, FieldId::DatabaseName(media), "movies");
    w.send(Ev::FooterPressed);
    let Cmd::WriteConfig { id, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    w.send(Ev::CloseRequested);
    assert_eq!(w.drain_commands(), [Cmd::CloseWindow]);
    // the late answer closes nothing again
    w.send(Ev::ConfigWritten { id });
    assert!(w.drain_commands().is_empty());
}

fn globs_in_write(w: &mut SettingsWindow) -> Vec<String> {
    globs_written(&apply(w))
}

#[test]
fn a_refused_glob_a_written_one_and_a_glob_the_file_appends_are_all_kept_in_place() {
    let mut w = globs_window("[\"a\", \"z\"]");
    let r = root_id(&w, "g", 0);
    edit(&mut w, FieldId::Exclude(r, 0), "[");
    w.drain_commands();
    w.send(Ev::ExcludeAdded {
        root: r,
        glob: "good".into(),
    });
    let written = apply(&mut w);
    assert_eq!(globs_written(&written), ["a", "z", "good"]);
    // the file appends one while the write is out
    w.send(Ev::ConfigReloaded {
        text: written.replace("\"good\"", "\"good\", \"n\""),
    });
    w.drain_commands();
    // the refused glob is fixed: it is written where it was
    edit(&mut w, FieldId::Exclude(r, 0), "fixed");
    assert_eq!(globs_in_write(&mut w), ["fixed", "z", "good", "n"]);
}

#[test]
fn a_failed_removal_is_written_again_with_a_glob_the_file_appended_meanwhile() {
    let mut w = globs_window("[\"x\", \"y\", \"z\"]");
    let r = root_id(&w, "g", 0);
    w.send(Ev::ExcludeRemoved { root: r, index: 1 });
    let Cmd::WriteConfig { id, text, .. } = w.drain_commands().remove(0) else {
        panic!()
    };
    assert_eq!(globs_written(&text), ["x", "z"]);
    w.send(Ev::ConfigWriteFailed { id });
    w.send(Ev::ConfigReloaded {
        text: portable_roots(
            "[databases.g]\n[[databases.g.roots]]\nscan_path = \"/data/g\"\nexclude = [\"x\", \"y\", \"z\", \"n\"]\n",
        ),
    });
    assert_eq!(globs_in_write(&mut w), ["x", "z", "n"]);
}

// A write carries the text it was planned on and the host refuses it when the
// file holds something else (native-ui-overhaul/17).

const URL: &str = "http://srv.test";

/// `DOC` with a signed-in Server.
fn doc_with_server() -> String {
    format!(
        "{}\n[servers.\"{URL}\"]\nusername = \"alice\"\ntoken_id = 7\ntoken_storage = \"file\"\n",
        portable_roots(DOC)
    )
}

/// The writes among the commands, as (id, base, text).
fn writes(w: &mut SettingsWindow) -> Vec<(u64, String, String)> {
    w.drain_commands()
        .into_iter()
        .filter_map(|c| match c {
            Cmd::WriteConfig { id, text, base } => Some((id, base, text)),
            _ => None,
        })
        .collect()
}

fn one_write(w: &mut SettingsWindow) -> (u64, String, String) {
    let mut all = writes(w);
    assert_eq!(all.len(), 1, "expected one write, got {all:#?}");
    all.remove(0)
}

fn refuse(w: &mut SettingsWindow, id: u64, current: &str) {
    w.send(Ev::ConfigWriteRefused {
        id,
        current: current.into(),
    });
}

#[test]
fn a_save_with_no_outside_edit_writes_once_on_the_text_it_was_based_on() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/mine"));
    let (id, base, text) = one_write(&mut w);
    assert_eq!(base, portable_roots(DOC));
    assert!(text.contains(&common::root("/mine")));
    w.send(Ev::ConfigWritten { id });
    assert!(w.drain_commands().is_empty());
    assert!(w.view().config_write_error.is_none());
}

#[test]
fn an_outside_edit_in_the_gap_survives_a_save_of_another_field() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/mine"));
    let (id, _, _) = one_write(&mut w);
    // the file was edited by hand (a Database option and a key of its own)
    // and the watcher has not reported it yet
    let theirs = format!(
        "outside_key = 5\n{}",
        portable_roots(DOC).replace(
            "[databases.docs]\n",
            "[databases.docs]\none_filesystem = false\n"
        )
    );
    refuse(&mut w, id, &theirs);
    let (id2, base, text) = one_write(&mut w);
    assert_eq!(base, theirs);
    assert!(text.contains("outside_key = 5"), "{text}");
    let config = Config::parse(&text).unwrap();
    assert!(!config.database("docs").unwrap().one_filesystem());
    assert_eq!(
        config.database("docs").unwrap().roots()[0]
            .scan_path()
            .to_str(),
        Some(common::root("/mine").as_str())
    );
    // what the view shows is the merge, with nothing marked
    let view = w.view();
    assert_eq!(view.databases[1].roots[0].scan_path, common::root("/mine"));
    assert_eq!(view.databases[1].roots[0].scan_path_conflict, None);
    assert!(!view.databases[1].one_filesystem);
    w.send(Ev::ConfigWritten { id: id2 });
    assert!(w.drain_commands().is_empty());
    assert!(w.view().config_write_error.is_none());
    // the watcher reports the outside text later: it is known already
    w.send(Ev::ConfigReloaded { text: theirs });
    w.send(Ev::ConfigReloaded { text });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_field_changed_on_both_sides_in_the_gap_is_marked_and_not_written() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/mine"));
    let (id, _, _) = one_write(&mut w);
    let theirs =
        portable_roots(DOC).replace(&common::root("/home/me/docs"), &common::root("/theirs"));
    refuse(&mut w, id, &theirs);
    assert!(
        writes(&mut w).is_empty(),
        "the marked field is not written over the file's value"
    );
    let root = &w.view().databases[1].roots[0];
    assert_eq!(root.scan_path, common::root("/mine"));
    assert_eq!(
        root.scan_path_conflict.as_deref(),
        Some(common::root("/theirs").as_str())
    );
    w.send(Ev::FieldMineKept {
        field: FieldId::ScanPath(r),
    });
    let (_, base, text) = one_write(&mut w);
    assert_eq!(base, theirs);
    assert!(text.contains(&common::root("/mine")) && !text.contains("/theirs"));
}

#[test]
fn changes_outside_the_databases_are_put_back_on_the_new_file() {
    let doc = doc_with_server();
    let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
    w.send(Ev::ThemeChosen(Theme::Dark));
    w.send(Ev::GlobalExcludeAdded {
        pattern: "*.bak".into(),
    });
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    let first = writes(&mut w);
    assert_eq!(first.len(), 3, "{first:#?}");
    // each write is planned on the text of the one before
    assert_eq!(first[0].1, doc);
    assert_eq!(first[1].1, first[0].2);
    assert_eq!(first[2].1, first[1].2);
    // someone edited the file before any of them landed
    let theirs = format!("outside_key = 5\n{doc}");
    refuse(&mut w, first[0].0, &theirs);
    let (id, base, text) = one_write(&mut w);
    assert_eq!(base, theirs);
    assert!(text.contains("outside_key = 5"), "{text}");
    assert!(text.contains("theme = \"dark\""), "{text}");
    assert!(text.contains("*.bak"), "{text}");
    assert!(!text.contains("token_id"), "signed out: {text}");
    assert!(text.contains("alice"), "{text}");
    // the other two come back refused too: nothing more is written
    refuse(&mut w, first[1].0, &theirs);
    refuse(&mut w, first[2].0, &theirs);
    assert!(writes(&mut w).is_empty());
    w.send(Ev::ConfigWritten { id });
    assert!(writes(&mut w).is_empty());
    assert!(w.view().config_write_error.is_none());
    assert_eq!(w.view().appearance.theme, Theme::Dark);
}

#[test]
fn several_own_writes_in_flight_are_not_outside_edits() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/one"));
    edit(&mut w, FieldId::ScanPath(r), &common::root("/two"));
    let all = writes(&mut w);
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].1, portable_roots(DOC));
    assert_eq!(all[1].1, all[0].2, "planned on the write before it");
    // the watcher reports them late and in any order
    w.send(Ev::ConfigReloaded {
        text: all[1].2.clone(),
    });
    w.send(Ev::ConfigReloaded {
        text: all[0].2.clone(),
    });
    assert!(w.drain_commands().is_empty());
    assert_eq!(
        w.view().databases[1].roots[0].scan_path,
        common::root("/two")
    );
    w.send(Ev::ConfigWritten { id: all[0].0 });
    w.send(Ev::ConfigWritten { id: all[1].0 });
    assert!(w.drain_commands().is_empty());
}

#[test]
fn the_first_save_with_no_config_file_works() {
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    w.send(Ev::ThemeChosen(Theme::Light));
    let (id, base, text) = one_write(&mut w);
    assert_eq!(base, "", "no file yet is the empty text");
    assert!(text.contains("light"));
    w.send(Ev::ConfigWritten { id });
    assert!(w.view().config_write_error.is_none());
}

#[test]
fn an_outside_change_loaded_while_a_write_is_pending_does_not_turn_the_value_back() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/mine"));
    let (id, _, _) = one_write(&mut w);
    // the poller reports an outside edit that was made before the write landed
    let theirs = format!("outside_key = 5\n{}", portable_roots(DOC));
    w.send(Ev::ConfigReloaded {
        text: theirs.clone(),
    });
    assert_eq!(
        w.view().databases[1].roots[0].scan_path,
        common::root("/mine"),
        "the shown value stays ours"
    );
    let (id2, base, text) = one_write(&mut w);
    assert_eq!(base, theirs);
    assert!(text.contains("outside_key = 5") && text.contains(&common::root("/mine")));
    // the host refuses the first write (the file is the outside text)
    refuse(&mut w, id, &theirs);
    assert!(writes(&mut w).is_empty());
    assert_eq!(
        w.view().databases[1].roots[0].scan_path,
        common::root("/mine")
    );
    w.send(Ev::ConfigWritten { id: id2 });
    assert!(writes(&mut w).is_empty());
}

#[test]
fn an_outside_change_loaded_while_a_theme_write_is_pending_does_not_turn_it_back() {
    let mut w = SettingsWindow::new("a = 1\n", Platform::default()).unwrap();
    w.send(Ev::ThemeChosen(Theme::Dark));
    let (_, _, _) = one_write(&mut w);
    w.send(Ev::ConfigReloaded {
        text: "a = 2\n".into(),
    });
    assert_eq!(w.view().appearance.theme, Theme::Dark);
    let (_, base, text) = one_write(&mut w);
    assert_eq!(base, "a = 2\n");
    assert!(text.contains("a = 2") && text.contains("dark"), "{text}");
}

#[test]
fn a_file_that_keeps_changing_is_given_up_after_a_few_tries_and_the_edit_stays() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/mine"));
    let (mut id, _, _) = one_write(&mut w);
    let mut tries = 0;
    loop {
        tries += 1;
        assert!(tries < 20, "the window never gives up");
        let current = format!("outside_key = {tries}\n{}", portable_roots(DOC));
        refuse(&mut w, id, &current);
        match writes(&mut w).as_slice() {
            [(next, _, _)] => id = *next,
            [] => break,
            other => panic!("{other:?}"),
        }
    }
    assert!(tries <= 6, "{tries} writes");
    let view = w.view();
    assert!(view.config_write_error.is_some());
    assert_eq!(view.databases[1].roots[0].scan_path, common::root("/mine"));
    // the next commit tries again, on the file as last seen
    edit(&mut w, FieldId::ScanPath(r), &common::root("/mine2"));
    let (_, base, text) = one_write(&mut w);
    assert!(base.starts_with("outside_key"));
    assert!(text.contains(&common::root("/mine2")));
}

#[test]
fn a_refusal_with_an_unreadable_file_writes_nothing_over_it() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/mine"));
    let (id, _, _) = one_write(&mut w);
    refuse(&mut w, id, "this is [not toml");
    assert!(writes(&mut w).is_empty());
    let view = w.view();
    assert!(view.external_config_error.is_some());
    assert_eq!(view.databases[1].roots[0].scan_path, common::root("/mine"));
}

// ---- review of ticket 17 ----

fn no_index_deleted(w: &mut SettingsWindow) {
    let cmds = w.drain_commands();
    assert!(
        !cmds.iter().any(|c| matches!(c, Cmd::DeleteIndex { .. })),
        "an Index is deleted: {cmds:?}"
    );
}

fn remove_with_index(w: &mut SettingsWindow, name: &str) {
    let database = db(w, name);
    w.send(Ev::RemoveDatabaseRequested { database });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
}

fn media_flipped() -> String {
    portable_roots(DOC).replace("one_filesystem = false", "one_filesystem = true")
}

fn rename_media(w: &mut SettingsWindow) {
    let media = db(w, "media");
    edit(w, FieldId::DatabaseName(media), "films");
    for (id, _, _) in writes(w) {
        w.send(Ev::ConfigWritten { id });
    }
}

#[test]
fn a_removal_the_file_undid_by_a_refusal_never_deletes_its_index_later() {
    let mut w = window();
    remove_with_index(&mut w, "media");
    let (id, _, _) = one_write(&mut w);
    refuse(&mut w, id, &media_flipped());
    assert!(w.view().databases.iter().any(|d| d.name == "media"));
    w.drain_commands();
    rename_media(&mut w);
    no_index_deleted(&mut w);
}

#[test]
fn a_removal_the_file_undid_by_a_reload_never_deletes_its_index_after_the_refusal() {
    let mut w = window();
    remove_with_index(&mut w, "media");
    let (id, _, _) = one_write(&mut w);
    w.send(Ev::ConfigReloaded {
        text: media_flipped(),
    });
    let all = writes(&mut w);
    assert!(
        w.view().databases.iter().any(|d| d.name == "media"),
        "{all:#?}"
    );
    refuse(&mut w, id, &media_flipped());
    for (id, _, _) in &all {
        refuse(&mut w, *id, &media_flipped());
    }
    w.drain_commands();
    rename_media(&mut w);
    no_index_deleted(&mut w);
}

#[test]
fn a_removal_the_file_undid_by_a_failed_write_never_deletes_its_index_later() {
    let mut w = window();
    remove_with_index(&mut w, "media");
    let (id, _, _) = one_write(&mut w);
    w.send(Ev::ConfigReloaded {
        text: media_flipped(),
    });
    let all = writes(&mut w);
    w.send(Ev::ConfigWriteFailed { id });
    for (id, _, _) in &all {
        w.send(Ev::ConfigWriteFailed { id: *id });
    }
    w.drain_commands();
    rename_media(&mut w);
    no_index_deleted(&mut w);
}

#[test]
fn a_failed_earlier_write_does_not_drop_the_removal_a_later_write_carried() {
    let mut w = window();
    let docs = db(&w, "docs");
    edit(&mut w, FieldId::DatabaseName(docs), "papers");
    let (w1, _, _) = one_write(&mut w);
    remove_with_index(&mut w, "media");
    let (w2, _, _) = one_write(&mut w);
    w.send(Ev::ConfigWriteFailed { id: w1 });
    refuse(
        &mut w,
        w2,
        &format!("outside_key = 1\n{}", portable_roots(DOC)),
    );
    let (_, _, text) = one_write(&mut w);
    assert!(
        !text.contains("[databases.media]"),
        "the removal stands: {text}"
    );
}

#[test]
fn a_choice_outside_the_databases_survives_giving_up_on_an_unreadable_file() {
    let mut w = window();
    w.send(Ev::ThemeChosen(Theme::Dark));
    let (id, _, _) = one_write(&mut w);
    refuse(&mut w, id, "this is [not toml");
    assert!(writes(&mut w).is_empty());
    let repaired = format!("outside_key = 1\n{}", portable_roots(DOC));
    w.send(Ev::ConfigReloaded { text: repaired });
    assert_eq!(w.view().appearance.theme, Theme::Dark);
    let all = writes(&mut w);
    assert!(
        all.iter().all(|(_, _, t)| t.contains("theme = \"dark\"")),
        "{all:#?}"
    );
}

#[test]
fn a_choice_outside_the_databases_survives_a_failed_write_and_a_reload() {
    let mut w = window();
    w.send(Ev::ThemeChosen(Theme::Dark));
    let (id, _, _) = one_write(&mut w);
    w.send(Ev::ConfigWriteFailed { id });
    w.send(Ev::ConfigReloaded {
        text: format!("outside_key = 1\n{}", portable_roots(DOC)),
    });
    assert_eq!(w.view().appearance.theme, Theme::Dark);
    let (_, _, text) = one_write(&mut w);
    assert!(text.contains("theme = \"dark\""), "{text}");
}

#[test]
fn a_choice_outside_the_databases_survives_giving_up_after_many_refusals() {
    let mut w = window();
    w.send(Ev::ThemeChosen(Theme::Dark));
    let (mut id, _, _) = one_write(&mut w);
    for tries in 1..20 {
        let current = format!("outside_key = {tries}\n{}", portable_roots(DOC));
        refuse(&mut w, id, &current);
        match writes(&mut w).as_slice() {
            [(next, _, _)] => id = *next,
            _ => break,
        }
    }
    w.send(Ev::ConfigReloaded {
        text: format!("outside_key = 99\n{}", portable_roots(DOC)),
    });
    assert_eq!(w.view().appearance.theme, Theme::Dark);
}

#[test]
fn a_server_added_outside_in_an_inline_table_is_not_overwritten_by_the_retry() {
    let doc = format!(
        "servers = {{ \"{URL}\" = {{ username = \"alice\", token_id = 7, token_storage = \"file\" }} }}\n{}",
        portable_roots(DOC)
    );
    let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
    w.send(Ev::SignOutRequested { url: URL.into() });
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    let (id, _, _) = writes(&mut w).remove(0);
    let theirs = doc.replace(
        "token_storage = \"file\" } }",
        "token_storage = \"file\" }, \"http://other.test\" = { username = \"bob\", token_id = 1, token_storage = \"file\" } }",
    );
    refuse(&mut w, id, &theirs);
    let all = writes(&mut w);
    let text = &all.last().expect("a retry").2;
    assert!(text.contains("http://other.test"), "{text}");
}

#[test]
fn a_key_added_outside_in_an_inline_table_survives_a_choice_in_it() {
    let doc = format!(
        "appearance = {{ theme = \"light\", extra = 5 }}\n{}",
        portable_roots(DOC)
    );
    let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
    w.send(Ev::ThemeChosen(Theme::Dark));
    let (id, _, _) = one_write(&mut w);
    refuse(&mut w, id, &doc.replace("extra = 5", "extra = 5, more = 6"));
    let (_, _, text) = one_write(&mut w);
    assert!(
        text.contains("more = 6") && text.contains("extra = 5"),
        "{text}"
    );
    assert!(text.contains("\"dark\""), "{text}");
}

#[test]
fn a_rename_to_a_name_the_removal_freed_is_saved_after_the_retry_lands() {
    let mut w = window();
    remove_with_index(&mut w, "media");
    let (w1, _, _) = one_write(&mut w);
    let docs = db(&w, "docs");
    edit(&mut w, FieldId::DatabaseName(docs), "media");
    let second = writes(&mut w);
    let theirs = format!("outside_key = 1\n{}", portable_roots(DOC));
    refuse(&mut w, w1, &theirs);
    for (id, _, _) in &second {
        refuse(&mut w, *id, &theirs);
    }
    let mut all = writes(&mut w);
    let mut saved = false;
    for _ in 0..4 {
        let Some((id, _, text)) = all.pop() else {
            break;
        };
        saved = text.contains("[databases.media]") && !text.contains("[databases.docs]");
        if saved {
            break;
        }
        w.send(Ev::ConfigWritten { id });
        all = writes(&mut w);
    }
    assert!(saved, "the rename is never written");
}

#[test]
fn a_file_with_crlf_or_a_bom_is_not_rewritten_without_a_change() {
    for doc in [
        portable_roots(DOC).replace('\n', "\r\n"),
        format!("\u{feff}{}", portable_roots(DOC)),
    ] {
        let Ok(mut w) = SettingsWindow::new(&doc, Platform::default()) else {
            continue;
        };
        let r = root_id(&w, "docs", 0);
        edit(&mut w, FieldId::ScanPath(r), &common::root("/home/me/docs"));
        assert!(writes(&mut w).is_empty(), "rewritten: {doc:?}");
    }
}

#[test]
fn giving_up_brings_a_removed_database_back_like_a_failed_write() {
    let mut w = window();
    remove_with_index(&mut w, "media");
    let (mut id, _, _) = one_write(&mut w);
    for tries in 1..20 {
        let current = format!("outside_key = {tries}\n{}", portable_roots(DOC));
        refuse(&mut w, id, &current);
        match writes(&mut w).as_slice() {
            [(next, _, _)] => id = *next,
            _ => break,
        }
    }
    assert!(w.view().config_write_error.is_some());
    assert!(w.view().databases.iter().any(|d| d.name == "media"));
}

#[test]
fn saving_with_a_refusal_that_became_a_conflict_stays_open() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/mine"));
    let (id, _, _) = one_write(&mut w);
    w.send(Ev::FooterPressed);
    let theirs =
        portable_roots(DOC).replace(&common::root("/home/me/docs"), &common::root("/theirs"));
    refuse(&mut w, id, &theirs);
    let cmds = w.drain_commands();
    assert!(!cmds.contains(&Cmd::CloseWindow), "{cmds:?}");
    assert!(w.view().databases[1].roots[0].scan_path_conflict.is_some());
    // the conflict is the user's to decide: Save leaves it, Discard closes
    w.send(Ev::FooterPressed);
    assert!(!w.drain_commands().contains(&Cmd::CloseWindow));
    w.send(Ev::CloseRequested);
    w.send(Ev::CloseQuestionAnswered {
        answer: CloseAnswer::Discard,
    });
    let cmds = w.drain_commands();
    assert!(cmds.contains(&Cmd::CloseWindow), "{cmds:?}");
}

#[test]
fn a_removed_server_leaves_the_servers_the_file_has_in_an_empty_inline_table() {
    let doc = format!("servers = {{}}\n{}", portable_roots(DOC));
    let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
    w.send(Ev::SignInSubmitted {
        url: URL.into(),
        username: "alice".into(),
        password: locate64_core::settings_window::Secret::new("pw"),
    });
    w.send(Ev::SignInSucceeded {
        url: URL.into(),
        username: "alice".into(),
        token_id: 7,
        token: locate64_core::settings_window::Secret::new("t"),
    });
    let first = writes(&mut w);
    for (id, _, _) in &first {
        w.send(Ev::ConfigWritten { id: *id });
    }
    w.send(Ev::RemoveServerRequested { url: URL.into() });
    w.send(Ev::RemoveServerConfirmed {
        delete_synced_indexes: false,
    });
    w.send(Ev::TokenRevoked {
        url: URL.into(),
        token_id: 7,
        result: Ok(()),
    });
    let (id, _, text) = writes(&mut w).remove(0);
    let theirs = doc.replace(
        "servers = {}",
        "servers = { \"http://other.test\" = { username = \"bob\", token_id = 1, token_storage = \"file\" } }",
    );
    refuse(&mut w, id, &theirs);
    // the file has what the removal wanted: nothing is written over it
    let all = writes(&mut w);
    assert!(
        all.iter().all(|(_, _, t)| t.contains("http://other.test")),
        "{text}\n---\n{all:?}"
    );
}

// ---- second review of ticket 17 ----

fn with_top(extra: &str) -> String {
    format!("{extra}{}", portable_roots(DOC))
}

/// Every write among the commands loads, and none deletes an Index.
fn writes_that_load(w: &mut SettingsWindow) -> Vec<(u64, String, String)> {
    let cmds = w.drain_commands();
    assert_writes_load(&cmds);
    assert!(
        !cmds.iter().any(|c| matches!(c, Cmd::DeleteIndex { .. })),
        "an Index is deleted: {cmds:?}"
    );
    cmds.into_iter()
        .filter_map(|c| match c {
            Cmd::WriteConfig { id, text, base } => Some((id, base, text)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_choice_taken_back_after_a_failed_write_is_not_written_again_by_a_retry() {
    let doc = format!("[appearance]\ntheme = \"light\"\n{}", portable_roots(DOC));
    let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
    w.send(Ev::ThemeChosen(Theme::Dark));
    let (id, _, _) = one_write(&mut w);
    w.send(Ev::ConfigWriteFailed { id });
    w.drain_commands();
    w.send(Ev::ThemeChosen(Theme::Light));
    let (id2, _, _) = one_write(&mut w);
    // someone edited the file before the write landed
    refuse(&mut w, id2, &format!("outside_key = 5\n{doc}"));
    for (_, _, text) in writes(&mut w) {
        assert!(!text.contains("dark"), "{text}");
        assert!(text.contains("outside_key = 5"), "{text}");
    }
    assert_eq!(w.view().appearance.theme, Theme::Light);
}

#[test]
fn an_exclusion_added_and_taken_back_around_a_failed_write_is_not_written_by_a_retry() {
    let mut w = window();
    w.send(Ev::GlobalExcludeAdded {
        pattern: "*.bak".into(),
    });
    let (id, _, _) = one_write(&mut w);
    w.send(Ev::ConfigWriteFailed { id });
    w.drain_commands();
    w.send(Ev::GlobalExcludeRemoved { index: 0 });
    let (id2, _, _) = one_write(&mut w);
    refuse(&mut w, id2, &with_top("outside_key = 5\n"));
    for (_, _, text) in writes(&mut w) {
        assert!(!text.contains("*.bak"), "{text}");
    }
    assert!(global(&w).is_empty());
}

#[test]
fn an_exclusion_removed_and_added_back_around_a_failed_write_is_still_there_after_a_retry() {
    let doc = with_top("exclude = [\"*.bak\"]\n");
    let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
    w.send(Ev::GlobalExcludeRemoved { index: 0 });
    let (id, _, _) = one_write(&mut w);
    w.send(Ev::ConfigWriteFailed { id });
    w.drain_commands();
    w.send(Ev::GlobalExcludeAdded {
        pattern: "*.bak".into(),
    });
    let all = writes(&mut w);
    let id2 = all.last().map(|w| w.0).expect("a write");
    refuse(&mut w, id2, &format!("outside_key = 5\n{doc}"));
    for (_, _, text) in writes(&mut w) {
        assert!(text.contains("*.bak"), "{text}");
    }
    assert_eq!(global(&w), ["*.bak"]);
}

#[test]
fn a_remap_rule_for_a_server_the_file_dropped_meanwhile_is_not_written_as_a_bare_entry() {
    let doc = doc_with_server();
    let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
    w.send(Ev::RemapRuleAdded {
        server: URL.into(),
        from: "/mnt/a".into(),
        to: "/a".into(),
    });
    let (id, _, _) = one_write(&mut w);
    // a hand edit removed the Server
    refuse(&mut w, id, &with_top("outside_key = 5\n"));
    let after = writes_that_load(&mut w);
    for (_, _, text) in &after {
        assert!(!text.contains("remap"), "{text}");
    }
    // a later choice writes a config that loads, without the Server
    w.send(Ev::ThemeChosen(Theme::Dark));
    let more = writes_that_load(&mut w);
    let (_, _, text) = more.last().expect("a write");
    assert!(text.contains("dark") && !text.contains("servers"), "{text}");
}

#[test]
fn the_first_exclusion_added_outside_and_by_us_are_both_kept() {
    let mut w = window();
    w.send(Ev::GlobalExcludeAdded {
        pattern: "ours".into(),
    });
    let (id, _, _) = one_write(&mut w);
    refuse(&mut w, id, &with_top("exclude = [\"theirs\"]\n"));
    let (_, _, text) = one_write(&mut w);
    assert!(
        text.contains("\"theirs\"") && text.contains("\"ours\""),
        "{text}"
    );
}

#[test]
fn the_last_exclusion_removed_by_us_leaves_what_the_file_added() {
    let mut w = SettingsWindow::new(&with_top("exclude = [\"a\"]\n"), Platform::default()).unwrap();
    w.send(Ev::GlobalExcludeRemoved { index: 0 });
    let (id, _, _) = one_write(&mut w);
    refuse(&mut w, id, &with_top("exclude = [\"a\", \"theirs\"]\n"));
    let (_, _, text) = one_write(&mut w);
    assert!(
        text.contains("\"theirs\"") && !text.contains("\"a\""),
        "{text}"
    );
}

#[test]
fn the_first_remap_rule_of_a_server_and_one_added_by_hand_are_both_kept() {
    let doc = doc_with_server();
    let mut w = SettingsWindow::new(&doc, Platform::default()).unwrap();
    w.send(Ev::RemapRuleAdded {
        server: URL.into(),
        from: "/mnt/ours".into(),
        to: "/ours".into(),
    });
    let (id, _, _) = one_write(&mut w);
    let theirs =
        format!("{doc}\n[[servers.\"{URL}\".remap]]\nfrom = \"/mnt/theirs\"\nto = \"/theirs\"\n");
    refuse(&mut w, id, &theirs);
    let (_, _, text) = one_write(&mut w);
    assert!(
        text.contains("/mnt/theirs") && text.contains("/mnt/ours"),
        "{text}"
    );
}

// a removal that landed, then the file puts the Database back and the write
// that carries our other edit fails: the Index stays
#[test]
fn an_index_deletion_that_landed_before_a_failure_is_not_done_after_a_later_keep() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/mine"));
    let (a, _, _) = one_write(&mut w);
    remove_with_index(&mut w, "media");
    let (b, _, _) = one_write(&mut w);
    w.send(Ev::ConfigReloaded {
        text: media_flipped(),
    });
    let c = writes_that_load(&mut w);
    assert_eq!(c.len(), 1, "{c:#?}");
    w.send(Ev::ConfigWritten { id: b });
    let _ = a;
    w.send(Ev::ConfigWriteFailed { id: c[0].0 });
    no_index_deleted(&mut w);
    assert!(w.view().databases.iter().any(|d| d.name == "media"));
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed {
        delete_index: false,
    });
    let d = writes_that_load(&mut w);
    assert_eq!(d.len(), 1, "{d:#?}");
    w.send(Ev::ConfigWritten { id: d[0].0 });
    no_index_deleted(&mut w);
}

#[test]
fn an_index_deletion_in_a_write_still_in_flight_is_not_done_after_a_later_keep() {
    let mut w = window();
    remove_with_index(&mut w, "media");
    let (a, _, _) = one_write(&mut w);
    // the file has the Database again, changed; the answer to the first
    // write is late
    w.send(Ev::ConfigReloaded {
        text: media_flipped(),
    });
    let c = writes_that_load(&mut w);
    assert!(w.view().databases.iter().any(|d| d.name == "media"));
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed {
        delete_index: false,
    });
    let d = writes_that_load(&mut w);
    assert_eq!(d.len(), 1, "{d:#?}");
    w.send(Ev::ConfigWritten { id: a });
    for (id, _, _) in &c {
        w.send(Ev::ConfigWritten { id: *id });
    }
    w.send(Ev::ConfigWritten { id: d[0].0 });
    no_index_deleted(&mut w);
}

#[test]
fn a_confirmed_index_deletion_is_done_when_the_last_write_fails_and_the_window_closes() {
    let mut w = window();
    remove_with_index(&mut w, "media");
    let (a, _, _) = one_write(&mut w);
    w.send(Ev::ThemeChosen(Theme::Dark));
    let (b, _, _) = one_write(&mut w);
    w.send(Ev::ConfigWritten { id: a });
    w.send(Ev::FooterPressed);
    w.send(Ev::ConfigWriteFailed { id: b });
    let mut cmds = w.drain_commands();
    w.send(Ev::FooterPressed);
    cmds.extend(w.drain_commands());
    let writes_now: Vec<u64> = cmds
        .iter()
        .filter_map(|c| match c {
            Cmd::WriteConfig { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    for id in writes_now {
        w.send(Ev::ConfigWriteFailed { id });
    }
    cmds.extend(w.drain_commands());
    let delete = cmds
        .iter()
        .position(|c| matches!(c, Cmd::DeleteIndex { database } if database == "media"));
    let close = cmds.iter().position(|c| matches!(c, Cmd::CloseWindow));
    assert!(delete.is_some(), "{cmds:?}");
    assert!(close.is_none() || delete < close, "{cmds:?}");
}

#[test]
fn a_refusal_of_a_superseded_write_answered_late_does_not_turn_the_view_back() {
    let mut w = window();
    let r = root_id(&w, "docs", 0);
    edit(&mut w, FieldId::ScanPath(r), &common::root("/mine"));
    let (first, _, _) = one_write(&mut w);
    // the file changed by hand: the watcher reports it before the answer
    let y = with_top("outside_key = 5\n");
    w.send(Ev::ConfigReloaded { text: y.clone() });
    let (second, base, _) = one_write(&mut w);
    assert_eq!(base, y);
    // the late refusal of the first write carries an older text
    let x = portable_roots(DOC).replace(
        "[databases.docs]\n",
        "[databases.docs]\none_filesystem = false\n",
    );
    refuse(&mut w, first, &x);
    assert!(writes(&mut w).is_empty());
    assert!(w.view().databases[1].one_filesystem, "turned back to X");
    w.send(Ev::ConfigWritten { id: second });
    assert!(writes(&mut w).is_empty());
    assert!(w.view().config_write_error.is_none());
    assert!(w.view().databases[1].one_filesystem);
}

#[test]
fn an_index_deletion_carried_by_a_refused_write_is_still_made() {
    let mut w = window();
    let docs = db(&w, "docs");
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: docs });
    w.send(Ev::RemoveDatabaseConfirmed {
        delete_index: false,
    });
    let first = w.drain_commands();
    let [Cmd::WriteConfig { id: one, .. }] = first.as_slice() else {
        panic!("{first:?}");
    };
    let one = *one;
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    let second = w.drain_commands();
    let [Cmd::WriteConfig { id: two, text, .. }] = second.as_slice() else {
        panic!("{second:?}");
    };
    let (two, text) = (*two, text.clone());
    // the file as it was, before either write is answered: one write again
    w.send(Ev::ConfigReloaded {
        text: portable_roots(DOC),
    });
    let third = w.drain_commands();
    let [Cmd::WriteConfig { id: three, .. }] = third.as_slice() else {
        panic!("{third:?}");
    };
    let three = *three;
    w.send(Ev::ConfigWritten { id: one });
    w.send(Ev::ConfigWritten { id: two });
    w.drain_commands();
    w.send(Ev::ConfigWriteRefused {
        id: three,
        current: format!("{text}\n# edited outside\n"),
    });
    let cmds = w.drain_commands();
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::DeleteIndex { database } if database == "media")),
        "{cmds:?}"
    );
}

/// Two writes in flight, a hand edit of the file replaces both by a third; the first of them
/// carried the Index of "media" to delete. Returns the window and the ids (first, third).
fn a_superseded_write_that_owes_an_index() -> (SettingsWindow, u64, u64) {
    let mut w = window();
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    let first = w.drain_commands();
    let [Cmd::WriteConfig { id: one, .. }] = first.as_slice() else {
        panic!("{first:?}");
    };
    let one = *one;
    w.send(Ev::ConfigReloaded {
        text: format!("{}\n# edited outside\n", portable_roots(DOC)),
    });
    let second = w.drain_commands();
    let [Cmd::WriteConfig { id: two, .. }] = second.as_slice() else {
        panic!("{second:?}");
    };
    (w, one, *two)
}

#[test]
fn the_index_a_superseded_write_owed_is_deleted_when_the_write_that_replaced_it_lands() {
    let (mut w, one, two) = a_superseded_write_that_owes_an_index();
    w.send(Ev::ConfigWriteRefused {
        id: one,
        current: portable_roots(DOC),
    });
    w.drain_commands();
    w.send(Ev::ConfigWritten { id: two });
    let cmds = w.drain_commands();
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::DeleteIndex { database } if database == "media")),
        "{cmds:?}"
    );
}

#[test]
fn the_index_a_superseded_write_owed_is_deleted_when_it_is_answered_after_the_one_that_replaced_it()
{
    let (mut w, one, two) = a_superseded_write_that_owes_an_index();
    let landed = {
        w.send(Ev::ConfigWritten { id: two });
        w.drain_commands()
    };
    w.send(Ev::ConfigWriteRefused {
        id: one,
        current: portable_roots(DOC),
    });
    let cmds: Vec<Cmd> = landed.into_iter().chain(w.drain_commands()).collect();
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::DeleteIndex { database } if database == "media")),
        "{cmds:?}"
    );
}

/// The host refused a write because the text it was based on is not the file's,
/// but the file holds what the write wanted (an earlier one left it there). The
/// write planned on it goes through: the refusal must not bring back the
/// Database that one removes.
#[test]
fn a_refused_write_whose_text_the_file_already_has_counts_as_written() {
    let mut w = window();
    let media = db(&w, "media");
    edit(&mut w, FieldId::DatabaseName(media), "movies");
    let first = write_of(&mut w);
    let touched = format!("# touched\n{}", portable_roots(DOC));
    w.send(Ev::ConfigReloaded {
        text: touched.clone(),
    });
    let second = write_of(&mut w);
    let docs = db(&w, "docs");
    w.send(Ev::RemoveDatabaseRequested { database: docs });
    w.send(Ev::RemoveDatabaseConfirmed {
        delete_index: false,
    });
    let third = write_of(&mut w);
    w.send(Ev::ConfigWriteRefused {
        id: first.0,
        current: touched,
    });
    w.send(Ev::ConfigWriteRefused {
        id: second.0,
        current: second.1,
    });
    assert_eq!(w.drain_commands(), []);
    w.send(Ev::ConfigWritten { id: third.0 });
    let shown: Vec<String> = w.view().databases.into_iter().map(|d| d.name).collect();
    assert_eq!(shown, ["movies"]);
}

/// The id and text of the one write just made.
fn write_of(w: &mut SettingsWindow) -> (u64, String) {
    match w.drain_commands().as_slice() {
        [Cmd::WriteConfig { id, text, .. }] => (*id, text.clone()),
        other => panic!("expected one write, got {other:?}"),
    }
}

/// A removal lands after a later write was planned on the older text, and that
/// write fails: the Database is back in the window, but not in the file. The
/// deletion of its Index stays owed until the file has shown that.
#[test]
fn an_index_deletion_stays_owed_while_a_failed_write_shows_the_removed_database_again() {
    let mut w = window();
    let media = db(&w, "media");
    w.send(Ev::RemoveDatabaseRequested { database: media });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    let removal = write_of(&mut w);
    // the file as it still is, with a hand edit: the removal is planned again
    w.send(Ev::ConfigReloaded {
        text: format!("# touched\n{}", portable_roots(DOC)),
    });
    let again = write_of(&mut w);
    // the first write lands all the same, the second one fails
    w.send(Ev::ConfigWritten { id: removal.0 });
    w.send(Ev::ConfigWriteFailed { id: again.0 });
    assert_eq!(w.drain_commands(), []);

    w.send(Ev::GlobalExcludeAdded {
        pattern: "**/next".into(),
    });
    let retry = write_of(&mut w);
    w.send(Ev::ConfigWriteRefused {
        id: retry.0,
        current: removal.1,
    });
    let last = write_of(&mut w);
    assert!(!last.1.contains("databases.media"), "{}", last.1);
    w.send(Ev::ConfigWritten { id: last.0 });
    assert!(w.drain_commands().contains(&Cmd::DeleteIndex {
        database: "media".into()
    }));
}

/// `change` to a Database, a hand edit of the file that has the window plan it
/// again, then the Database's removal (its Index too). The removal's write is
/// refused: the file holds our change, landed all the same, and a line someone
/// else added. Returns what is written then, having answered it.
fn removed_after_our_own_change_landed(
    change: impl FnOnce(&mut SettingsWindow),
    gone: &str,
) -> (String, Vec<Cmd>) {
    let mut w = window();
    change(&mut w);
    let first = write_of(&mut w);
    let touched = format!("# touched\n{}", portable_roots(DOC));
    w.send(Ev::ConfigReloaded {
        text: touched.clone(),
    });
    let second = write_of(&mut w);
    let database = db(&w, gone);
    w.send(Ev::RemoveDatabaseRequested { database });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    write_of(&mut w);
    w.send(Ev::ConfigWriteRefused {
        id: first.0,
        current: touched,
    });
    w.send(Ev::ConfigWriteRefused {
        id: second.0,
        current: format!("# other\n{}", second.1),
    });
    let again = write_of(&mut w);
    assert!(again.1.starts_with("# other\n"), "{}", again.1);
    w.send(Ev::ConfigWritten { id: again.0 });
    (again.1, w.drain_commands())
}

#[test]
fn a_removal_after_our_rename_goes_through_when_the_file_holds_the_rename() {
    let (text, cmds) = removed_after_our_own_change_landed(
        |w| {
            let media = db(w, "media");
            edit(w, FieldId::DatabaseName(media), "movies");
        },
        "movies",
    );
    assert!(!text.contains("movies"), "{text}");
    assert!(
        cmds.contains(&Cmd::DeleteIndex {
            database: "movies".into()
        }),
        "{cmds:?}"
    );
}

#[test]
fn a_removal_after_our_published_path_edit_goes_through_when_the_file_holds_the_edit() {
    let (text, cmds) = removed_after_our_own_change_landed(
        |w| {
            let root = root_id(w, "docs", 0);
            edit(w, FieldId::PublishedPath(root), "/srv/d");
        },
        "docs",
    );
    assert!(!text.contains("databases.docs"), "{text}");
    assert!(
        cmds.contains(&Cmd::DeleteIndex {
            database: "docs".into()
        }),
        "{cmds:?}"
    );
}

/// The same, but the other program changed the Database that was removed: that
/// change is not lost to the removal.
#[test]
fn a_database_changed_outside_after_our_rename_stays_though_it_was_removed() {
    let mut w = window();
    let media = db(&w, "media");
    edit(&mut w, FieldId::DatabaseName(media), "movies");
    let first = write_of(&mut w);
    let touched = format!("# touched\n{}", portable_roots(DOC));
    w.send(Ev::ConfigReloaded {
        text: touched.clone(),
    });
    let second = write_of(&mut w);
    let movies = db(&w, "movies");
    w.send(Ev::RemoveDatabaseRequested { database: movies });
    w.send(Ev::RemoveDatabaseConfirmed { delete_index: true });
    write_of(&mut w);
    w.send(Ev::ConfigWriteRefused {
        id: first.0,
        current: touched,
    });
    let theirs = second
        .1
        .replace("one_filesystem = false", "one_filesystem = true");
    assert_ne!(theirs, second.1);
    w.send(Ev::ConfigWriteRefused {
        id: second.0,
        current: theirs,
    });
    let cmds = w.drain_commands();
    assert!(
        !cmds.iter().any(|c| matches!(c, Cmd::DeleteIndex { .. })),
        "{cmds:?}"
    );
    assert!(w.view().databases.iter().any(|d| d.name == "movies"));
}

/// A Database that was never written has no write to carry its removal: going
/// back to the state before an unanswered write must not bring it back.
#[test]
fn a_removed_new_database_stays_removed_when_an_unanswered_write_is_planned_again() {
    let mut w = window();
    w.send(Ev::AddDatabase);
    let docs = db(&w, "docs");
    w.send(Ev::OneFilesystemSet {
        database: docs,
        value: false,
    });
    write_of(&mut w);
    let new = db(&w, "database");
    w.send(Ev::RemoveDatabaseRequested { database: new });
    w.send(Ev::RemoveDatabaseConfirmed {
        delete_index: false,
    });
    w.send(Ev::ConfigReloaded {
        text: format!("# touched\n{}", portable_roots(DOC)),
    });
    let shown: Vec<String> = w.view().databases.into_iter().map(|d| d.name).collect();
    assert_eq!(shown, ["media", "docs"]);
}

/// `one`, then `two`, each written and neither answered; the refusal of the
/// second holds the first, landed all the same, and a line someone else added.
/// Returns the window and what it writes then.
fn refused_on_our_first_change_from(
    doc: &str,
    one: impl FnOnce(&mut SettingsWindow),
    two: impl FnOnce(&mut SettingsWindow),
) -> (SettingsWindow, String) {
    let mut w = SettingsWindow::new(&portable_roots(doc), Platform::default()).unwrap();
    one(&mut w);
    let first = one_write(&mut w);
    two(&mut w);
    let second = one_write(&mut w);
    refuse(&mut w, second.0, &format!("# other\n{}", first.2));
    let again = writes(&mut w);
    assert_eq!(again.len(), 1, "the second change is written: {again:#?}");
    let text = again[0].2.clone();
    assert!(text.starts_with("# other\n"), "{text}");
    (w, text)
}

fn refused_on_our_first_change(
    one: impl FnOnce(&mut SettingsWindow),
    two: impl FnOnce(&mut SettingsWindow),
) -> (SettingsWindow, String) {
    refused_on_our_first_change_from(DOC, one, two)
}

fn view_of(w: &SettingsWindow, name: &str) -> locate64_core::settings_window::DatabaseView {
    let view = w.view();
    view.databases
        .iter()
        .find(|d| d.name == name)
        .unwrap_or_else(|| panic!("no {name}"))
        .clone()
}

fn flag(w: &mut SettingsWindow, value: bool) {
    let database = db(w, "media");
    w.send(Ev::OneFilesystemSet { database, value });
}

fn publish(w: &mut SettingsWindow, path: &str) {
    let root = root_id(w, "docs", 0);
    edit(w, FieldId::PublishedPath(root), path);
}

#[test]
fn a_flag_turned_back_stays_so_when_the_file_holds_our_first_change() {
    let (w, text) = refused_on_our_first_change(|w| flag(w, true), |w| flag(w, false));
    let config = Config::parse(&text).unwrap();
    assert!(
        !config.database("media").unwrap().one_filesystem(),
        "{text}"
    );
    assert!(!view_of(&w, "media").one_filesystem);
}

#[test]
fn a_transform_taken_back_stays_so_when_the_file_holds_our_first_change() {
    let choose = |w: &mut SettingsWindow, choice| {
        let database = db(w, "media");
        w.send(Ev::TransformChosen { database, choice });
    };
    let (w, text) = refused_on_our_first_change(
        |w| choose(w, TransformPreset::AccentFolding),
        |w| choose(w, TransformPreset::None),
    );
    assert!(!text.contains("transform"), "{text}");
    assert_eq!(view_of(&w, "media").transform, TransformPreset::None);
}

#[test]
fn a_second_published_path_is_no_conflict_with_our_first_one() {
    let (w, text) = refused_on_our_first_change(|w| publish(w, "/srv/a"), |w| publish(w, "/srv/b"));
    assert!(
        text.contains("/srv/b") && !text.contains("/srv/a"),
        "{text}"
    );
    assert_eq!(view_of(&w, "docs").roots[0].published_path_conflict, None);
}

#[test]
fn a_second_rename_is_no_conflict_with_our_first_one() {
    let rename = |w: &mut SettingsWindow, from: &str, to: &str| {
        let database = db(w, from);
        edit(w, FieldId::DatabaseName(database), to);
    };
    let (w, text) = refused_on_our_first_change(
        |w| rename(w, "media", "movies"),
        |w| rename(w, "movies", "films"),
    );
    assert!(
        text.contains("databases.films") && !text.contains("movies"),
        "{text}"
    );
    assert_eq!(view_of(&w, "films").name_conflict, None);
}

#[test]
fn a_root_removed_after_our_edit_of_it_does_not_come_back() {
    let doc = format!("{DOC}\n[[databases.docs.roots]]\nscan_path = \"/home/me/more\"\n");
    let (w, text) = refused_on_our_first_change_from(
        &doc,
        |w| publish(w, "/srv/a"),
        |w| {
            let root = root_id(w, "docs", 0);
            w.send(Ev::RemoveRoot { root });
        },
    );
    assert!(!text.contains("/srv/a"), "{text}");
    assert_eq!(view_of(&w, "docs").roots.len(), 1);
}

/// What another program changes on top of our first change still counts.
#[test]
fn a_change_made_by_hand_on_our_first_one_conflicts_or_is_taken() {
    let mut w = window();
    publish(&mut w, "/srv/a");
    let first = one_write(&mut w);
    publish(&mut w, "/srv/b");
    let second = one_write(&mut w);
    let theirs = first
        .2
        .replace("/srv/a", "/srv/theirs")
        .replace("one_filesystem = false", "one_filesystem = true");
    refuse(&mut w, second.0, &theirs);
    assert_eq!(writes(&mut w), [], "nothing is written over it");
    assert_eq!(
        view_of(&w, "docs").roots[0].published_path_conflict,
        Some("/srv/theirs".into())
    );
    assert!(view_of(&w, "media").one_filesystem);
}

/// Once a later write of ours is confirmed, the file holding an earlier one is
/// somebody else's doing.
#[test]
fn an_older_state_of_ours_set_again_by_hand_conflicts() {
    let mut w = window();
    publish(&mut w, "/srv/a");
    let first = one_write(&mut w);
    publish(&mut w, "/srv/b");
    let second = one_write(&mut w);
    publish(&mut w, "/srv/c");
    let third = one_write(&mut w);
    w.send(Ev::ConfigWritten { id: first.0 });
    w.send(Ev::ConfigWritten { id: second.0 });
    refuse(&mut w, third.0, &format!("# other\n{}", first.2));
    assert_eq!(
        view_of(&w, "docs").roots[0].published_path_conflict,
        Some("/srv/a".into())
    );
}

#[test]
fn a_second_history_limit_is_no_conflict_with_our_first_one() {
    let limit = |w: &mut SettingsWindow, value: &str| {
        w.send(Ev::HistoryLimitEdited(value.into()));
        w.send(Ev::HistoryLimitCommitted);
    };
    let (_, text) = refused_on_our_first_change(|w| limit(w, "200"), |w| limit(w, "300"));
    assert!(text.contains("limit = 300"), "{text}");
}

/// The removed Database's old name belongs to a new one now: what the file has
/// under it is not the removed one.
#[test]
fn a_removal_does_not_take_the_new_database_that_has_its_old_name() {
    for older_confirmed in [false, true] {
        let mut w = window();
        flag(&mut w, true);
        let mut older = vec![one_write(&mut w).0];
        let docs = db(&w, "docs");
        edit(&mut w, FieldId::DatabaseName(docs), "movies");
        older.push(one_write(&mut w).0);
        w.send(Ev::AddDatabase);
        let new = w.view().databases[2].id;
        edit(&mut w, FieldId::DatabaseName(new), "docs");
        w.send(Ev::FolderPicked {
            target: PickTarget::NewRoot(new),
            path: common::root("/home/me/docs"),
        });
        older.push(one_write(&mut w).0);
        remove_with_index(&mut w, "movies");
        let removal = one_write(&mut w);
        if older_confirmed {
            for id in older {
                w.send(Ev::ConfigWritten { id });
            }
        }
        w.send(Ev::ConfigReloaded {
            text: format!("# other\n{}", removal.2),
        });
        let mut deleted = Vec::new();
        let mut file = format!("# other\n{}", removal.2);
        let mut answered = 0;
        let mut pending = vec![];
        loop {
            for c in w.drain_commands() {
                match c {
                    Cmd::WriteConfig { id, text, .. } => pending.push((id, text)),
                    Cmd::DeleteIndex { database } => deleted.push(database),
                    _ => {}
                }
            }
            if answered == 0 {
                // the removal's write, then what was planned on the report
                w.send(Ev::ConfigWritten { id: removal.0 });
            } else if let Some((id, text)) = pending.get(answered - 1).cloned() {
                file = text;
                w.send(Ev::ConfigWritten { id });
            } else {
                break;
            }
            answered += 1;
        }
        assert_eq!(deleted, ["movies"], "confirmed: {older_confirmed}");
        assert!(
            file.contains("databases.docs") && !file.contains("movies"),
            "{file}"
        );
        let shown: Vec<String> = w.view().databases.into_iter().map(|d| d.name).collect();
        assert_eq!(shown, ["media", "docs"], "confirmed: {older_confirmed}");
    }
}

/// The removal of the old `media` and the rename of `docs` to that name are
/// both unanswered: what the file has as `media` is the renamed one, not the
/// removed one changed by someone.
#[test]
fn a_database_renamed_to_a_removed_ones_name_stays_when_the_file_holds_the_rename() {
    let mut w = window();
    remove_with_index(&mut w, "media");
    one_write(&mut w);
    let docs = db(&w, "docs");
    edit(&mut w, FieldId::DatabaseName(docs), "media");
    let rename = one_write(&mut w);
    refuse(&mut w, rename.0, &format!("# other\n{}", rename.2));
    let shown: Vec<(DatabaseRowId, String)> = w
        .view()
        .databases
        .into_iter()
        .map(|d| (d.id, d.name))
        .collect();
    assert_eq!(shown, [(docs, "media".to_string())]);
    no_index_deleted(&mut w);
}

/// Removing a new Database frees the name another one was waiting for.
#[test]
fn removing_a_new_database_saves_the_rename_it_held_back() {
    let mut w = window();
    w.send(Ev::AddDatabase);
    let new = w.view().databases[2].clone();
    let media = db(&w, "media");
    edit(&mut w, FieldId::DatabaseName(media), &new.name);
    assert_eq!(writes(&mut w), []);
    w.send(Ev::RemoveDatabaseRequested { database: new.id });
    let text = one_write(&mut w).2;
    assert!(text.contains(&format!("databases.{}", new.name)), "{text}");
}

/// The file is known to hold a new Database under the removed one's name,
/// though the window, taken back after a failed write, shows none: the Index
/// is not deleted.
#[test]
fn an_index_is_kept_while_the_file_is_known_to_have_a_database_of_that_name() {
    let mut w = window();
    remove_with_index(&mut w, "docs");
    let removal = one_write(&mut w);
    w.send(Ev::AddDatabase);
    let new = w.view().databases[1].id;
    edit(&mut w, FieldId::DatabaseName(new), "docs");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(new),
        path: common::root("/srv/new"),
    });
    let added = one_write(&mut w);
    // the removal landed, and someone else wrote a line: all is planned again
    refuse(&mut w, removal.0, &format!("# other\n{}", removal.2));
    let again = one_write(&mut w);
    // the file has the new one all the same, and the last write fails
    w.send(Ev::ConfigWritten { id: added.0 });
    w.send(Ev::ConfigWriteFailed { id: again.0 });
    no_index_deleted(&mut w);
}

fn reloaded(w: &mut SettingsWindow, text: &str) {
    w.send(Ev::ConfigReloaded { text: text.into() });
}

/// A refusal that leaves nothing to write: what our writes gave the file is
/// then history, and a hand edit that brings it back is one like any other.
#[test]
fn a_flag_set_by_hand_after_a_refusal_left_nothing_to_write_stays() {
    let mut w = window();
    flag(&mut w, true);
    let first = one_write(&mut w);
    let on = format!("# other\n{}", first.2);
    refuse(&mut w, first.0, &on);
    assert_eq!(writes(&mut w), []);
    reloaded(&mut w, &format!("# other\n{}", portable_roots(DOC)));
    assert!(!view_of(&w, "media").one_filesystem);
    reloaded(&mut w, &on);
    assert_eq!(writes(&mut w), []);
    assert!(view_of(&w, "media").one_filesystem);
}

#[test]
fn a_published_path_set_by_hand_after_the_files_value_was_taken_stays() {
    let mut w = window();
    publish(&mut w, "/srv/a");
    let first = one_write(&mut w);
    refuse(&mut w, first.0, &first.2.replace("/srv/a", "/srv/theirs"));
    assert_eq!(writes(&mut w), []);
    let root = root_id(&w, "docs", 0);
    w.send(Ev::FieldFileValueUsed {
        field: FieldId::PublishedPath(root),
    });
    reloaded(&mut w, &first.2);
    assert_eq!(writes(&mut w), []);
    assert_eq!(view_of(&w, "docs").roots[0].published_path, "/srv/a");
}

/// A flag set by hand and set back while a write of ours is on its way: the
/// file is not back at our older text, it has moved on twice.
#[test]
fn a_flag_set_and_set_back_by_hand_beside_a_write_of_ours_stays_as_the_file_has_it() {
    let mut w = window();
    publish(&mut w, "/srv/a");
    one_write(&mut w);
    let mut by_hand: toml_edit::DocumentMut = portable_roots(DOC).parse().unwrap();
    by_hand["databases"]["media"]["one_filesystem"] = toml_edit::value(true);
    reloaded(&mut w, &by_hand.to_string());
    assert!(view_of(&w, "media").one_filesystem);
    one_write(&mut w);
    reloaded(&mut w, &portable_roots(DOC));
    assert!(!view_of(&w, "media").one_filesystem);
    let written: toml_edit::DocumentMut = one_write(&mut w).2.parse().unwrap();
    let flag = written["databases"]["media"].get("one_filesystem");
    assert!(flag.is_none_or(|f| f.as_bool() == Some(false)), "{written}");
}

/// A hand edit leaves the renamed Database's entry just as the new one under
/// its old name was written: both rows stay.
#[test]
fn a_renamed_database_edited_by_hand_to_equal_the_new_one_under_its_old_name_stays() {
    let mut w = window();
    let media = db(&w, "media");
    let path = view_of(&w, "media").roots[0].scan_path.clone();
    edit(&mut w, FieldId::DatabaseName(media), "movies");
    one_write(&mut w);
    w.send(Ev::AddDatabase);
    let new = w.view().databases[2].id;
    edit(&mut w, FieldId::DatabaseName(new), "media");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(new),
        path: path.into(),
    });
    let added: toml_edit::DocumentMut = one_write(&mut w).2.parse().unwrap();
    let mut by_hand: toml_edit::DocumentMut = portable_roots(DOC).parse().unwrap();
    by_hand["databases"]["media"] = added["databases"]["media"].clone();
    reloaded(&mut w, &by_hand.to_string());
    let view = w.view().databases;
    let row = |id| view.iter().find(|d| d.id == id).map(|d| d.name.as_str());
    assert_eq!((row(media), row(new)), (Some("movies"), Some("media")));
}

/// A name a later write of ours gives another row does not count while the
/// file does not have it: `docs` waits for the name of a new Database, which
/// takes its name in turn.
#[test]
fn swapped_names_stay_apart_while_the_file_has_the_new_database_under_its_first_name() {
    let mut w = window();
    w.send(Ev::AddDatabase);
    let new = w.view().databases[2].id;
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(new),
        path: common::root("/srv/new"),
    });
    let added = one_write(&mut w);
    let docs = db(&w, "docs");
    edit(&mut w, FieldId::DatabaseName(docs), "database");
    assert_eq!(writes(&mut w), []);
    edit(&mut w, FieldId::DatabaseName(new), "docs");
    one_write(&mut w);
    reloaded(&mut w, &format!("# other\n{}", added.2));
    let view = w.view().databases;
    let shown: Vec<(DatabaseRowId, &str)> = view.iter().map(|d| (d.id, d.name.as_str())).collect();
    assert_eq!(shown[1..], [(docs, "database"), (new, "docs")]);
    assert!(
        view.iter()
            .all(|d| d.error.is_none() && d.name_conflict.is_none())
    );
    let text = one_write(&mut w).2;
    let config = Config::parse(&text).unwrap();
    let scan = |name: &str| {
        config.database(name).unwrap().roots()[0]
            .scan_path()
            .to_owned()
    };
    assert!(scan("database").ends_with("docs") && scan("docs").ends_with("new"));
}

/// Two Databases with equal Roots and options hand a name on while a third is
/// added under the freed one: a file as it was before all that takes none of
/// them away.
#[test]
fn a_name_handed_on_between_equal_databases_loses_none_when_no_write_landed() {
    let root = "[[databases.NAME.roots]]\nscan_path = \"/data/same\"\n";
    let doc = format!(
        "[databases.a]\n\n{}\n[databases.b]\n\n{}",
        root.replace("NAME", "a"),
        root.replace("NAME", "b")
    );
    let mut w = SettingsWindow::new(&portable_roots(&doc), Platform::default()).unwrap();
    let (a, b) = (db(&w, "a"), db(&w, "b"));
    edit(&mut w, FieldId::DatabaseName(a), "z");
    let first = one_write(&mut w);
    edit(&mut w, FieldId::DatabaseName(b), "a");
    one_write(&mut w);
    w.send(Ev::AddDatabase);
    let new = w.view().databases[2].id;
    edit(&mut w, FieldId::DatabaseName(new), "b");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(new),
        path: common::root("/data/same"),
    });
    one_write(&mut w);
    refuse(
        &mut w,
        first.0,
        &format!("# other\n{}", portable_roots(&doc)),
    );
    let shown: Vec<(DatabaseRowId, String)> = w
        .view()
        .databases
        .into_iter()
        .map(|d| (d.id, d.name))
        .collect();
    assert_eq!(
        shown,
        [(a, "z".into()), (b, "a".into()), (new, "b".to_string())]
    );
    let text = one_write(&mut w).2;
    let config = Config::parse(&text).unwrap();
    for name in ["z", "a", "b"] {
        assert!(config.database(name).is_some(), "{text}");
    }
}

/// Our rename is in the file with a change by hand on top, and a new Database
/// has the old name: the renamed row follows its rename, and does not take the
/// new one's entry.
#[test]
fn a_renamed_database_changed_by_hand_does_not_take_the_new_one_under_its_old_name() {
    let mut w = window();
    let docs = db(&w, "docs");
    edit(&mut w, FieldId::DatabaseName(docs), "films");
    one_write(&mut w);
    w.send(Ev::AddDatabase);
    let new = w.view().databases[2].id;
    edit(&mut w, FieldId::DatabaseName(new), "docs");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(new),
        path: common::root("/srv/new"),
    });
    let added = one_write(&mut w);
    let by_hand = format!(
        "{}\n[[databases.films.roots]]\nscan_path = \"/home/me/more\"\n",
        added.2
    );
    reloaded(&mut w, &by_hand);
    let view = w.view().databases;
    let shown: Vec<(DatabaseRowId, &str)> = view.iter().map(|d| (d.id, d.name.as_str())).collect();
    assert_eq!(shown[1..], [(docs, "films"), (new, "docs")]);
    assert_eq!(view[1].roots.len(), 2);
}

/// The renamed Database is removed by hand, and a new one has its old name:
/// the file looks as if the rename had not landed and the entry was edited
/// (the test above), so the renamed one comes back for the User to see. No row
/// goes without a word.
#[test]
fn a_renamed_database_removed_by_hand_comes_back_beside_the_new_one_under_its_old_name() {
    let mut w = window();
    let docs = db(&w, "docs");
    edit(&mut w, FieldId::DatabaseName(docs), "films");
    one_write(&mut w);
    w.send(Ev::AddDatabase);
    let new = w.view().databases[2].id;
    edit(&mut w, FieldId::DatabaseName(new), "docs");
    w.send(Ev::FolderPicked {
        target: PickTarget::NewRoot(new),
        path: common::root("/srv/new"),
    });
    let added = one_write(&mut w);
    let mut by_hand: toml_edit::DocumentMut = added.2.parse().unwrap();
    by_hand["databases"]
        .as_table_like_mut()
        .unwrap()
        .remove("films");
    reloaded(&mut w, &by_hand.to_string());
    let view = w.view().databases;
    let shown: Vec<(DatabaseRowId, &str)> = view.iter().map(|d| (d.id, d.name.as_str())).collect();
    assert_eq!(shown[1..], [(docs, "films"), (new, "docs")]);
}
