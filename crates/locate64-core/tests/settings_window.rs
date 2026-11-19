use locate64_core::settings_window::{
    DatabaseRowId, FieldId, MessageArg, Platform, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev,
};
use locate64_core::{Config, ConfigError};

const DOC: &str = r#"# my locate64 config
future_key = "kept"

# the media disk
[databases.media]
one_filesystem = false # keep going

[[databases.media.roots]]
scan_path = "/data/media"

[databases.docs]

[[databases.docs.roots]]
scan_path = "/home/me/docs"
"#;

fn window(doc: &str) -> SettingsWindow {
    SettingsWindow::new(doc, Platform::default()).unwrap()
}

/// The row id of the Database that is called `name` right now.
fn row(w: &SettingsWindow, name: &str) -> DatabaseRowId {
    w.view()
        .databases
        .iter()
        .find(|d| d.name == name)
        .unwrap()
        .id
}

fn rename(w: &mut SettingsWindow, id: DatabaseRowId, to: &str) {
    w.send(Ev::FieldEdited {
        field: FieldId::DatabaseName(id),
        value: to.into(),
    });
}

fn written(w: &mut SettingsWindow) -> String {
    match w.drain_commands().as_slice() {
        [Cmd::WriteConfig { text }] => text.clone(),
        other => panic!("expected one write, got {other:?}"),
    }
}

fn names(w: &SettingsWindow) -> Vec<String> {
    w.view().databases.iter().map(|d| d.name.clone()).collect()
}

#[test]
fn applying_a_rename_keeps_comments_order_and_unknown_keys() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    assert!(w.view().dirty);
    w.send(Ev::Apply);
    let text = written(&mut w);

    let expected = DOC.replace("databases.media", "databases.movies");
    assert_eq!(text, expected);
    assert!(Config::parse(&text).unwrap().database("movies").is_some());
    assert!(!w.view().dirty);
}

#[test]
fn a_duplicate_name_is_a_field_error_and_disables_apply() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    rename(&mut w, id, "docs");
    let view = w.view();
    let media = &view.databases[0];
    let error = media.error.as_ref().expect("field error");
    assert_eq!(error.id, "settings-error-duplicate-database-name");
    assert_eq!(error.args, [("name", MessageArg::Text("docs".into()))]);
    assert!(!view.apply_enabled);
    w.send(Ev::Apply);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn cancel_restores_the_last_applied_names_and_writes_nothing() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    w.send(Ev::Apply);
    w.drain_commands();
    let id = row(&w, "movies");
    rename(&mut w, id, "films");
    w.send(Ev::Cancel);
    assert_eq!(names(&w), ["movies", "docs"]);
    assert!(!w.view().dirty);
    assert!(w.drain_commands().is_empty());
}

#[test]
fn validation_reports_what_the_config_module_reports() {
    let mut w = window(DOC);
    let id = row(&w, "media");
    rename(&mut w, id, "bad name");
    let view = w.view();
    let error = view.databases[0].error.as_ref().expect("field error");
    let Err(ConfigError::Invalid { problem, .. }) = Config::parse(
        &DOC.replace("databases.media", "databases.\"bad name\"")
            .replace("future_key = \"kept\"", ""),
    ) else {
        panic!("Config accepts the name");
    };
    assert_eq!(error.id, "settings-error-config-invalid");
    assert_eq!(error.args, [("problem", MessageArg::Text(problem))]);
    assert!(!view.apply_enabled);
}

#[test]
fn renames_can_swap_names() {
    let mut w = window(DOC);
    let (media, docs) = (row(&w, "media"), row(&w, "docs"));
    rename(&mut w, media, "docs");
    rename(&mut w, docs, "media");
    assert!(w.view().apply_enabled);
    w.send(Ev::Apply);
    let text = written(&mut w);
    let c = Config::parse(&text).unwrap();
    assert_eq!(
        c.database("docs").unwrap().roots()[0].scan_path().to_str(),
        Some("/data/media")
    );
}

#[test]
fn another_databases_config_error_still_shows_while_a_duplicate_exists() {
    let doc = r#"
[databases.a]
[[databases.a.roots]]
scan_path = "/a"
[databases.b]
[[databases.b.roots]]
scan_path = "relative"
[databases.c]
[[databases.c.roots]]
scan_path = "/c"
"#;
    let mut w = window(doc);
    let c = row(&w, "c");
    rename(&mut w, c, "a");
    let view = w.view();
    assert_eq!(
        view.databases[0].error.as_ref().unwrap().id,
        "settings-error-duplicate-database-name"
    );
    assert_eq!(
        view.databases[1].error.as_ref().unwrap().id,
        "settings-error-config-invalid"
    );
    assert_eq!(
        view.databases[2].error.as_ref().unwrap().id,
        "settings-error-duplicate-database-name"
    );
}

#[test]
fn renaming_works_when_databases_is_an_inline_table() {
    let doc = "databases = { media = { roots = [{ scan_path = \"/m\" }] }, docs = { roots = [{ scan_path = \"/d\" }] } }\n";
    let mut w = window(doc);
    let id = row(&w, "media");
    rename(&mut w, id, "movies");
    w.send(Ev::Apply);
    let text = written(&mut w);
    let config = Config::parse(&text).unwrap();
    assert_eq!(
        config.database("movies").unwrap().roots()[0]
            .scan_path()
            .to_str(),
        Some("/m")
    );
    assert!(config.database("media").is_none());
}
