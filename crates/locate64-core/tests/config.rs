use crate::common;
use locate64_core::{
    Config, ConfigError, Fingerprint, ServerDef, SyncedDatabaseDef, TokenStorage, TransformPreset,
};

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
    Config::parse(&common::portable_roots(toml))
        .unwrap_err()
        .to_string()
}

#[test]
fn a_valid_config_gives_typed_database_definitions() {
    let config = Config::parse(&common::portable_roots(VALID)).unwrap();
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
fn published_path_defaults_to_the_canonical_scan_path_and_one_filesystem_is_on_by_default() {
    let config = Config::parse(&common::portable_roots(VALID)).unwrap();
    let photos = &config.database("media").unwrap().roots()[1];
    assert_eq!(
        photos.published_path(),
        if cfg!(windows) {
            "/C:/data/photos"
        } else {
            "/data/photos"
        }
    );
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
    let config = Config::parse(&common::portable_roots(VALID)).unwrap();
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
    let config = Config::parse(&common::portable_roots(
        "[databases.m]\ntransform = \"de-t-de-d0-ascii\"\n[[databases.m.roots]]\nscan_path = \"/a\"\n",
    ))
    .unwrap();
    let db = config.database("m").unwrap();
    assert_eq!(db.transform(), TransformPreset::Custom);
    assert_eq!(db.transform_id(), Some("de-t-de-d0-ascii"));
}

#[test]
fn servers_are_parsed_with_their_token_state() {
    let c = Config::parse(
        r#"
[servers."https://nas.example:8443"]
username = "alice"
token_id = 7
token_storage = "file"

[servers."http://home"]
username = "bob"
"#,
    )
    .unwrap();
    let s = c.servers();
    assert_eq!(s.len(), 2);
    assert_eq!(s[0].url, "http://home");
    assert_eq!(s[0].username, "bob");
    assert_eq!(s[0].token_id, None);
    assert_eq!(s[0].token_storage, TokenStorage::Keychain);
    assert_eq!(s[1].url, "https://nas.example:8443");
    assert_eq!(s[1].token_id, Some(7));
    assert_eq!(s[1].token_storage, TokenStorage::File);
}

#[test]
fn bad_server_entries_are_config_errors() {
    for bad in [
        "[servers.\"http://h\"]\nusername = \"a\"\ntoken_storage = \"floppy\"\n",
        "[servers.\"http://h\"]\ntoken_id = 1\n",
    ] {
        assert!(Config::parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn unknown_server_keys_are_tolerated() {
    let c = Config::parse("[servers.\"http://h\"]\nusername = \"a\"\nfingerprint = \"x\"\n");
    assert_eq!(c.unwrap().servers().len(), 1);
}

fn problem_code(text: &str) -> locate64_core::ConfigProblem {
    match Config::parse(&common::portable_roots(text)) {
        Err(ConfigError::Invalid { code, .. }) => code,
        other => panic!("expected an invalid config, got {other:?}"),
    }
}

#[test]
fn problems_carry_a_code_for_the_field_they_belong_to() {
    use locate64_core::ConfigProblem as P;
    let root = |body: &str| format!("[databases.d]\n[[databases.d.roots]]\n{body}\n");
    assert_eq!(problem_code("[databases.d]\n"), P::NoRoots);
    assert_eq!(problem_code(&root("scan_path = \"\"")), P::EmptyScanPath);
    assert_eq!(
        problem_code(&root("scan_path = \"rel\"")),
        P::RelativeScanPath
    );
    assert_eq!(
        problem_code(&root("scan_path = \"/a\"\npublished_path = \"\"")),
        P::EmptyPublishedPath
    );
    assert_eq!(
        problem_code(&root("scan_path = \"/a\"\npublished_path = \"rel\"")),
        P::RelativePublishedPath
    );
    assert_eq!(
        problem_code(&root("scan_path = \"/a\"\nexclude = [\"[\"]")),
        P::InvalidExclusion {
            pattern: "[".into()
        }
    );
    assert_eq!(problem_code("[databases.\"bad name\"]\n"), P::DatabaseName);
    assert_eq!(
        problem_code(
            "[databases.d]\ntransform = \"nope\"\n[[databases.d.roots]]\nscan_path = \"/a\"\n"
        ),
        P::Transform
    );
    assert_eq!(
        problem_code(
            "[databases.d]\n[[databases.d.roots]]\nscan_path = \"/a\"\npublished_path = \"/p\"\n[[databases.d.roots]]\nscan_path = \"/b\"\npublished_path = \"/p\"\n"
        ),
        P::DuplicatePublishedPath { root: 1 }
    );
}

#[test]
fn follow_symlinks_is_an_unknown_key() {
    let text = "[databases.d]\nfollow_symlinks = true\n[[databases.d.roots]]\nscan_path = \"/a\"\n";
    assert!(Config::parse(text).is_err());
}

#[test]
fn overlapping_roots_of_one_database_are_rejected() {
    use locate64_core::ConfigProblem as P;
    let two = |a: &str, b: &str| {
        format!(
            "[databases.d]\n[[databases.d.roots]]\nscan_path = \"{a}\"\npublished_path = \"/pa\"\n[[databases.d.roots]]\nscan_path = \"{b}\"\npublished_path = \"/pb\"\n"
        )
    };
    let overlap = |_: &str| P::OverlappingRoots { root: 1, other: 0 };
    assert_eq!(problem_code(&two("/a", "/a")), overlap("/a"));
    assert_eq!(problem_code(&two("/a", "/a/b")), overlap("/a"));
    assert_eq!(problem_code(&two("/a/b", "/a")), overlap("/a/b"));
    // the same folder with the same Published path is an overlap, not a duplicate
    let same = "[databases.d]\n[[databases.d.roots]]\nscan_path = \"/a\"\n[[databases.d.roots]]\nscan_path = \"/a\"\n";
    assert_eq!(problem_code(same), overlap("/a"));
    // a shared name prefix is not an overlap; neither is another Database
    assert!(Config::parse(&common::portable_roots(&two("/a", "/ab"))).is_ok());
    let other_db = "[databases.d]\n[[databases.d.roots]]\nscan_path = \"/a\"\n[databases.e]\n[[databases.e.roots]]\nscan_path = \"/a/b\"\n";
    assert!(Config::parse(&common::portable_roots(other_db)).is_ok());
}

#[test]
fn a_server_entry_can_pin_its_certificate() {
    let c = Config::parse(
        "[servers.\"https://h\"]\nusername = \"a\"\ntls_fingerprint = \"00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF\"\n\n[servers.\"http://p\"]\nusername = \"b\"\n",
    )
    .unwrap();
    assert_eq!(c.servers()[0].url, "http://p");
    assert_eq!(c.servers()[0].tls_fingerprint, None);
    assert_eq!(
        c.servers()[1].tls_fingerprint,
        Some(Fingerprint::parse("00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF").unwrap())
    );
    assert!(
        Config::parse("[servers.\"http://h\"]\nusername = \"a\"\ntls_fingerprint = \"AA:BB\"\n")
            .is_err()
    );
}

#[test]
fn with_server_adds_or_updates_an_entry_and_keeps_the_rest_of_the_text() {
    let before = &common::portable_roots(
        "# mine\n[databases.m]\n[[databases.m.roots]]\nscan_path = \"/x\"\n\n[servers.\"https://h\"]\nusername = \"old\"\nfuture_key = 1\n",
    );
    let def = ServerDef {
        url: "https://h".into(),
        username: "new".into(),
        token_id: Some(3),
        token_storage: TokenStorage::File,
        tls_fingerprint: Some(Fingerprint::parse("00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF").unwrap()),
        remap: Vec::new(),
        synced: Vec::new(),
        guest: false,
    };
    let after = Config::with_server(before, &def).unwrap();
    assert!(after.contains("# mine"), "{after}");
    assert!(after.contains("future_key = 1"), "{after}");
    let c = Config::parse(&after).unwrap();
    assert_eq!(c.servers(), std::slice::from_ref(&def));
    assert_eq!(c.databases().len(), 1);

    // an empty text works, and a missing pin removes none that is there
    let fresh = Config::with_server(
        "",
        &ServerDef {
            tls_fingerprint: None,
            remap: Vec::new(),
            synced: Vec::new(),
            ..def.clone()
        },
    )
    .unwrap();
    assert_eq!(
        Config::parse(&fresh).unwrap().servers()[0].token_id,
        Some(3)
    );
}

#[test]
fn the_global_exclusion_list_is_read_and_roots_use_it_unless_they_opt_out() {
    let config = Config::parse(&common::portable_roots(
        "exclude = [\"node_modules/\", \"*.tmp\"]\n\
         [databases.d]\n\
         [[databases.d.roots]]\nscan_path = \"/a\"\n\
         [[databases.d.roots]]\nscan_path = \"/b\"\nglobal_exclude = false\nexclude = [\"/x\"]\n",
    ))
    .unwrap();
    assert_eq!(config.exclude(), ["node_modules/", "*.tmp"]);
    let roots = config.database("d").unwrap().roots();
    assert!(roots[0].global_exclude());
    assert!(!roots[1].global_exclude());
    assert_eq!(roots[1].exclude(), ["/x"]);
}

#[test]
fn a_config_without_a_global_list_has_an_empty_one() {
    assert!(
        Config::parse(&common::portable_roots(VALID))
            .unwrap()
            .exclude()
            .is_empty()
    );
}

#[test]
fn an_invalid_global_pattern_is_refused_naming_it_and_the_global_list() {
    let e = Config::parse(
        "exclude = [\"a[b\"]\n[databases.d]\n[[databases.d.roots]]\nscan_path = \"/a\"\n",
    )
    .unwrap_err();
    assert!(matches!(
        e,
        ConfigError::InvalidGlobalExclusion { ref pattern, .. } if pattern == "a[b"
    ));
    let text = e.to_string();
    assert!(text.contains("a[b") && text.contains("global"), "{text}");
}

#[test]
fn synced_databases_and_their_options_are_keys_under_each_server() {
    let text = r#"
[servers."http://h"]
username = "a"

[servers."http://h".synced.main]

[servers."http://h".synced.media]
folded_names = false
automatic = true
future_key = 1

[servers."http://other"]
username = "b"
"#;
    let c = Config::parse(text).unwrap();
    // defaults: Folded names included, not automatic; database name order
    assert_eq!(
        c.servers()[0].synced,
        vec![
            SyncedDatabaseDef {
                database: "main".into(),
                folded_names: true,
                automatic: false
            },
            SyncedDatabaseDef {
                database: "media".into(),
                folded_names: false,
                automatic: true
            },
        ]
    );
    assert!(c.servers()[1].synced.is_empty());
    // signing in again leaves the sync keys alone
    let def = c.servers()[0].clone();
    let after = Config::with_server(text, &def).unwrap();
    assert_eq!(
        Config::parse(&after).unwrap().servers()[0].synced,
        def.synced
    );
}

#[test]
fn unmarking_a_synced_database_removes_only_its_table_and_keeps_the_rest_of_the_text() {
    let text = r#"# my config
[servers."http://h"]
username = "a" # me

[servers."http://h".synced.main]
folded_names = false

[servers."http://h".synced.media]
automatic = true

[servers."http://other"]
username = "b"

[servers."http://other".synced.main]
"#;
    let after = Config::without_synced(text, "http://h", "main").unwrap();
    let c = Config::parse(&after).unwrap();
    let names = |i: usize| -> Vec<String> {
        c.servers()[i]
            .synced
            .iter()
            .map(|d| d.database.clone())
            .collect()
    };
    // `http://h` first in URL order
    assert_eq!(names(0), ["media"]);
    assert_eq!(names(1), ["main"]);
    assert!(after.contains("# my config") && after.contains("# me"));
    // nothing marked, nothing to do
    assert_eq!(
        Config::without_synced(&after, "http://h", "main").unwrap(),
        after
    );
    assert_eq!(
        Config::without_synced(&after, "http://nobody", "main").unwrap(),
        after
    );
    assert!(Config::without_synced("= not toml", "http://h", "main").is_err());
}

#[test]
fn a_synced_database_name_that_cannot_be_a_file_name_is_a_config_error() {
    for bad in ["../x", "a/b", ".hidden"] {
        let text = format!(
            "[servers.\"http://h\"]\nusername = \"a\"\n[servers.\"http://h\".synced.\"{bad}\"]\n"
        );
        assert!(Config::parse(&text).is_err(), "{bad}");
    }
}

#[test]
fn a_server_without_a_guest_key_is_not_a_guest_server_and_is_written_as_before() {
    let c = Config::parse("[servers.\"https://h\"]\nusername = \"a\"\ntoken_id = 4\n").unwrap();
    assert!(!c.servers()[0].guest);
    let def = c.servers()[0].clone();
    let written = Config::with_server("", &def).unwrap();
    assert!(!written.contains("guest"), "{written}");
}

#[test]
fn a_guest_server_is_stored_with_guest_true_an_empty_username_and_no_token() {
    let def = ServerDef {
        url: "https://h".into(),
        username: String::new(),
        token_id: None,
        token_storage: TokenStorage::Keychain,
        tls_fingerprint: None,
        remap: Vec::new(),
        synced: Vec::new(),
        guest: true,
    };
    let text = Config::with_server("", &def).unwrap();
    assert!(text.contains("guest = true"), "{text}");
    assert!(!text.contains("token"), "{text}");
    // older clients require the key
    assert!(text.contains("username = \"\""), "{text}");
    let back = Config::parse(&text).unwrap();
    assert_eq!(back.servers(), std::slice::from_ref(&def));
}

#[test]
fn signing_in_to_a_guest_server_turns_it_into_a_signed_in_one() {
    let guest = "[servers.\"https://h\"]\nguest = true\n";
    let def = ServerDef {
        url: "https://h".into(),
        username: "ann".into(),
        token_id: Some(9),
        token_storage: TokenStorage::File,
        tls_fingerprint: None,
        remap: Vec::new(),
        synced: Vec::new(),
        guest: false,
    };
    let text = Config::with_server(guest, &def).unwrap();
    assert!(!text.contains("guest"), "{text}");
    assert_eq!(Config::parse(&text).unwrap().servers(), [def]);
}

#[test]
fn a_token_wins_over_a_hand_edited_guest_flag() {
    let c =
        Config::parse("[servers.\"https://h\"]\nusername = \"ann\"\ntoken_id = 4\nguest = true\n")
            .unwrap();
    let s = &c.servers()[0];
    assert!(!s.guest);
    assert_eq!(s.username, "ann");
    assert_eq!(s.token_id, Some(4));
}

#[test]
fn a_guest_entry_without_a_token_ignores_its_username() {
    let c = Config::parse("[servers.\"https://h\"]\nusername = \"ann\"\nguest = true\n").unwrap();
    let s = &c.servers()[0];
    assert!(s.guest);
    assert_eq!(s.username, "");
}

#[test]
fn a_windows_scan_path_publishes_with_forward_slashes_and_a_leading_slash() {
    use locate64_core::canonical_published_path as canon;
    assert_eq!(canon(r"C:\Users\x\tree"), "/C:/Users/x/tree");
    assert_eq!(canon("c:/Users/x"), "/C:/Users/x");
    assert_eq!(canon("/C:/Users/x"), "/C:/Users/x");
    assert_eq!(canon(r"C:\"), "/C:/");
    assert_eq!(canon(r"\\host\share\dir"), "//host/share/dir");
    assert_eq!(canon("//host/share/dir"), "//host/share/dir");
    // POSIX paths are left alone
    assert_eq!(canon("/mnt/tank/media"), "/mnt/tank/media");
    assert_eq!(canon("/data/c:/x"), "/data/c:/x");
}

#[cfg(windows)]
#[test]
fn on_windows_a_slash_led_lower_case_drive_is_upper_cased_when_published() {
    assert_eq!(
        locate64_core::canonical_published_path("/c:/Users/x"),
        "/C:/Users/x"
    );
}

#[cfg(not(windows))]
#[test]
fn off_windows_a_slash_led_lower_case_drive_name_is_a_path_of_its_own() {
    assert_eq!(
        locate64_core::canonical_published_path("/c:/Users/x"),
        "/c:/Users/x"
    );
}

#[test]
fn a_verbatim_scan_path_publishes_like_the_plain_one() {
    use locate64_core::canonical_published_path as canon;
    assert_eq!(canon(r"\\?\C:\x"), "/C:/x");
    assert_eq!(canon(r"\\?\UNC\h\s\x"), "//h/s/x");
}

#[cfg(not(windows))]
#[test]
fn off_windows_a_backslash_after_a_slash_led_drive_name_is_kept() {
    assert_eq!(
        locate64_core::canonical_published_path(r"/c:/a\b"),
        r"/c:/a\b"
    );
}

#[cfg(windows)]
#[test]
fn on_windows_published_paths_differing_in_case_are_the_same_root_path() {
    let toml = r#"
[databases.d]
[[databases.d.roots]]
scan_path = "C:/a"
published_path = "/C:/Data"
[[databases.d.roots]]
scan_path = "C:/b"
published_path = "/c:/data"
"#;
    assert!(Config::parse(toml).is_err());
}
