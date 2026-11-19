use locate64_core::{Config, TransformPreset};

const VALID: &str = r#"
[databases.media]
one_filesystem = false
transform = "accent-folding"

[[databases.media.roots]]
scan_path = "/data/media"
published_path = "/mnt/tank/media"
exclude = ["**/node_modules", "**/.git"]

[[databases.media.roots]]
scan_path = "/data/photos"

[databases.docs]

[[databases.docs.roots]]
scan_path = "/home/me/docs"
"#;

fn err(toml: &str) -> String {
    Config::parse(toml).unwrap_err().to_string()
}

#[test]
fn a_valid_config_gives_typed_database_definitions() {
    let config = Config::parse(VALID).unwrap();
    let names: Vec<&str> = config.databases().iter().map(|d| d.name()).collect();
    assert_eq!(names, ["docs", "media"]);

    let media = config.database("media").unwrap();
    assert!(!media.one_filesystem());
    assert_eq!(media.transform(), TransformPreset::AccentFolding);
    assert_eq!(media.roots().len(), 2);
    assert_eq!(media.roots()[0].published_path(), "/mnt/tank/media");
    assert_eq!(media.roots()[0].exclude(), ["**/node_modules", "**/.git"]);
}

#[test]
fn published_path_defaults_to_the_scan_path_and_one_filesystem_is_on_by_default() {
    let config = Config::parse(VALID).unwrap();
    let photos = &config.database("media").unwrap().roots()[1];
    assert_eq!(photos.published_path(), "/data/photos");
    let docs = config.database("docs").unwrap();
    assert!(docs.one_filesystem());
    assert_eq!(docs.transform(), TransformPreset::None);
}

#[test]
fn an_unknown_transform_names_the_database_and_the_transform() {
    let e = err(r#"
[databases.media]
transform = "klingon"
[[databases.media.roots]]
scan_path = "/a"
"#);
    assert!(
        e.contains("media") && e.contains("klingon") && e.contains("transform"),
        "{e}"
    );
}

#[test]
fn a_database_without_roots_names_the_database() {
    let e = err("[databases.media]\n");
    assert!(e.contains("media") && e.contains("no roots"), "{e}");
}

#[test]
fn an_invalid_exclusion_glob_names_database_root_and_glob() {
    let e = err(r#"
[databases.media]
[[databases.media.roots]]
scan_path = "/data/media"
exclude = ["a[b"]
"#);
    assert!(
        e.contains("media") && e.contains("/data/media") && e.contains("a[b"),
        "{e}"
    );
}

#[test]
fn a_root_without_a_scan_path_names_the_database() {
    let e = err(r#"
[databases.media]
[[databases.media.roots]]
scan_path = ""
"#);
    assert!(e.contains("media") && e.contains("scan_path"), "{e}");
}

#[test]
fn a_database_name_that_cannot_be_a_file_name_is_rejected() {
    let e = err(r#"
[databases."../evil"]
[[databases."../evil".roots]]
scan_path = "/a"
"#);
    assert!(e.contains("../evil") && e.contains("name"), "{e}");
}

#[test]
fn malformed_toml_is_a_config_error() {
    assert!(!err("[databases").is_empty());
}

#[test]
fn unknown_keys_are_rejected() {
    let e = err(r#"
[databases.media]
one_filesytem = false
[[databases.media.roots]]
scan_path = "/a"
"#);
    assert!(e.contains("one_filesytem"), "{e}");
}

#[test]
fn unknown_top_level_keys_are_accepted() {
    // Other sections (e.g. `[appearance]`) belong to other specs, and
    // hand-added keys must survive Settings.
    let config = Config::parse("future_key = 1\n[appearance]\ntheme = \"dark\"\n").unwrap();
    assert!(config.databases().is_empty());
}

#[test]
fn relative_scan_and_published_paths_are_rejected_naming_database_and_root() {
    let e = err(r#"
[databases.media]
[[databases.media.roots]]
scan_path = "relative/dir"
"#);
    assert!(
        e.contains("media") && e.contains("relative/dir") && e.contains("absolute"),
        "{e}"
    );
    let e = err(r#"
[databases.media]
[[databases.media.roots]]
scan_path = "/data"
published_path = "mnt/media"
"#);
    assert!(
        e.contains("media")
            && e.contains("/data")
            && e.contains("published_path")
            && e.contains("absolute"),
        "{e}"
    );
}

#[test]
fn the_same_published_path_in_two_roots_is_rejected() {
    let e = err(r#"
[databases.media]
[[databases.media.roots]]
scan_path = "/a"
published_path = "/mnt/x"
[[databases.media.roots]]
scan_path = "/b"
published_path = "/mnt/x/"
"#);
    assert!(e.contains("media") && e.contains("/mnt/x"), "{e}");
}

#[test]
fn accent_folding_has_the_icu_transform_id_and_none_has_no_id() {
    let config = Config::parse(VALID).unwrap();
    assert_eq!(
        config.database("media").unwrap().transform_id(),
        Some("und-t-und-latn-d0-ascii")
    );
    assert_eq!(config.database("docs").unwrap().transform_id(), None);
}

#[test]
fn a_transform_id_that_is_not_compiled_in_is_a_config_error() {
    for bad in [
        "und-t-und-klingon-d0-nope",
        "not a locale",
        "transliteration",
    ] {
        let e = err(&format!(
            "[databases.media]\ntransform = \"{bad}\"\n[[databases.media.roots]]\nscan_path = \"/a\"\n"
        ));
        assert!(
            e.contains("media") && e.contains(bad) && e.contains("transform"),
            "{e}"
        );
    }
}

#[test]
fn a_compiled_in_custom_transform_id_is_accepted() {
    let config = Config::parse(
        "[databases.m]\ntransform = \"de-t-de-d0-ascii\"\n[[databases.m.roots]]\nscan_path = \"/a\"\n",
    )
    .unwrap();
    let db = config.database("m").unwrap();
    assert_eq!(db.transform(), TransformPreset::Custom);
    assert_eq!(db.transform_id(), Some("de-t-de-d0-ascii"));
}
