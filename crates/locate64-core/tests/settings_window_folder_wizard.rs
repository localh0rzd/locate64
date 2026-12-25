//! The add-folder wizard of the settings model (web-ui-redesign/07): the
//! Folder, Where it shows, What to skip and Web link steps of an Admin's
//! Server, per-step validation, the suggestions, and the calls Finish emits
//! for an add and for an edit.
use locate64_core::settings_window::{
    AdminAction, AdminCall, AdminFailure, AdminOutcome, BrowseFailure, FolderEntry, FolderListing,
    FolderWizardStep as Step, FolderWizardTarget, FolderWizardView, ManagedBy, Platform,
    ServerDatabase, ServerDatabaseAction as DbAction, ServerDatabaseSpec, ServerFieldProblem,
    ServerGlobalExclusions, ServerRootSpec, SettingsCategory as Cat, SettingsWindow,
    SettingsWindowCommand as Cmd, SettingsWindowEvent as Ev, SkipPreset, SourceChoice, Viewer,
    WebLinkField, WebLinkFieldError, WebLinkProblem, WebLinkScope, WebLinkText, WebLinksFailure,
};

const SRV: &str = "https://srv.test";

fn window(admin: bool) -> SettingsWindow {
    SettingsWindow::new(
        "",
        Platform {
            web: true,
            remap_in_web_storage: true,
            remap_servers: vec![SRV.into()],
            admin_servers: if admin { vec![SRV.into()] } else { vec![] },
            viewer: Viewer::User,
            ..Platform::default()
        },
    )
    .unwrap()
}

fn open(w: &mut SettingsWindow) {
    w.send(Ev::FolderWizardOpened {
        server: SRV.into(),
        edit: None,
    });
}

fn wizard(w: &SettingsWindow) -> FolderWizardView {
    w.view().folder_wizard.expect("the wizard is open")
}

fn entry(name: &str) -> FolderEntry {
    FolderEntry {
        name: name.into(),
        symlink: false,
        hidden: name.starts_with('.'),
    }
}

fn listing(path: &str, parent: Option<&str>, names: &[&str]) -> FolderListing {
    FolderListing {
        path: path.into(),
        parent: parent.map(str::to_string),
        entries: names.iter().map(|n| entry(n)).collect(),
        truncated: false,
    }
}

fn browsed(w: &mut SettingsWindow, path: &str, parent: Option<&str>, names: &[&str]) {
    w.send(Ev::FolderWizardBrowsed {
        path: path.into(),
        result: Ok(listing(path, parent, names)),
    });
}

fn browses(cmds: &[Cmd]) -> Vec<String> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::BrowseFolder { server, path, .. } if server == SRV => Some(path.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn opening_browses_the_servers_root_and_asks_for_what_finish_needs() {
    let mut w = window(true);
    w.drain_commands();
    open(&mut w);
    let cmds = w.drain_commands();
    assert_eq!(browses(&cmds), ["/"]);
    assert!(cmds.contains(&Cmd::LoadWebLinks {
        server: SRV.into(),
        storage: Default::default(),
        pin: None
    }));
    assert!(cmds.iter().any(|c| matches!(
        c,
        Cmd::AdminRequest {
            action: AdminAction::Databases(DbAction::List),
            ..
        }
    )));
    let v = wizard(&w);
    assert_eq!(v.step, Step::Folder);
    assert!(!v.can_back);
    assert!(!v.can_next);
    assert_eq!(v.server, SRV);
}

#[test]
fn only_the_admin_of_a_server_can_open_the_wizard() {
    let mut w = window(false);
    open(&mut w);
    assert!(w.view().folder_wizard.is_none());
    assert!(browses(&w.drain_commands()).is_empty());
}

#[test]
fn entering_a_folder_browses_it_and_choosing_it_enables_next() {
    let mut w = window(true);
    open(&mut w);
    browsed(&mut w, "/", None, &["srv", "tmp"]);
    w.drain_commands();
    // the starting listing is not a choice yet
    let v = wizard(&w);
    assert_eq!(v.folder.path, None);
    assert_eq!(
        v.next_blocked.unwrap().id,
        "settings-wizard-reason-folder-none"
    );
    let names: Vec<_> = v.folder.entries.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(names, ["srv", "tmp"]);

    w.send(Ev::FolderWizardEntered { name: "srv".into() });
    assert_eq!(browses(&w.drain_commands()), ["/srv"]);
    assert_eq!(
        wizard(&w).next_blocked.unwrap().id,
        "settings-wizard-reason-folder-loading"
    );
    browsed(&mut w, "/srv", Some("/"), &["media"]);
    let v = wizard(&w);
    assert_eq!(v.folder.path.as_deref(), Some("/srv"));
    assert!(v.can_next);
    assert!(v.next_blocked.is_none());
    let crumbs: Vec<_> = v
        .folder
        .breadcrumbs
        .iter()
        .map(|c| (c.name.as_str(), c.path.as_str()))
        .collect();
    assert_eq!(crumbs, [("/", "/"), ("srv", "/srv")]);
    assert_eq!(v.folder.parent.as_deref(), Some("/"));
}

#[test]
fn up_and_a_typed_path_browse_and_a_stale_answer_is_ignored() {
    let mut w = window(true);
    open(&mut w);
    browsed(&mut w, "/", None, &[]);
    w.send(Ev::FolderWizardBrowseRequested {
        path: "/srv/media".into(),
    });
    browsed(&mut w, "/srv/media", Some("/srv"), &[]);
    w.drain_commands();
    w.send(Ev::FolderWizardUpRequested);
    assert_eq!(browses(&w.drain_commands()), ["/srv"]);
    // another folder is asked for before the answer comes
    w.send(Ev::FolderWizardBrowseRequested {
        path: "/tmp".into(),
    });
    w.drain_commands();
    browsed(&mut w, "/srv", Some("/"), &[]);
    assert_eq!(wizard(&w).folder.path, None, "the answer for /srv is stale");
    browsed(&mut w, "/tmp", Some("/"), &[]);
    assert_eq!(wizard(&w).folder.path.as_deref(), Some("/tmp"));
}

#[test]
fn a_folder_the_server_cannot_list_blocks_next_with_the_reason_and_keeps_up_working() {
    let mut w = window(true);
    open(&mut w);
    browsed(&mut w, "/", None, &["srv"]);
    w.send(Ev::FolderWizardBrowseRequested {
        path: "/nope".into(),
    });
    w.send(Ev::FolderWizardBrowsed {
        path: "/nope".into(),
        result: Err(BrowseFailure::NotFound),
    });
    let v = wizard(&w);
    assert!(!v.can_next);
    assert_eq!(
        v.folder.error.unwrap().id,
        "settings-wizard-browse-not-found"
    );
    assert_eq!(
        v.next_blocked.unwrap().id,
        "settings-wizard-browse-not-found"
    );
    // the last listing stays, so the way up is still there
    assert_eq!(v.folder.breadcrumbs.len(), 1);
}

#[test]
fn a_windows_server_path_has_drive_breadcrumbs_and_joins_with_backslashes() {
    let mut w = window(true);
    open(&mut w);
    w.send(Ev::FolderWizardBrowseRequested {
        path: r"C:\Users".into(),
    });
    browsed(&mut w, r"C:\Users", Some(r"C:\"), &["a"]);
    let crumbs: Vec<_> = wizard(&w)
        .folder
        .breadcrumbs
        .iter()
        .map(|c| (c.name.clone(), c.path.clone()))
        .collect();
    assert_eq!(
        crumbs,
        [
            (r"C:\".to_string(), r"C:\".to_string()),
            ("Users".to_string(), r"C:\Users".to_string())
        ]
    );
    w.drain_commands();
    w.send(Ev::FolderWizardEntered { name: "a".into() });
    assert_eq!(browses(&w.drain_commands()), [r"C:\Users\a"]);
}

#[test]
fn the_starting_listing_failing_on_a_windows_server_is_not_an_error() {
    let mut w = window(true);
    open(&mut w);
    w.send(Ev::FolderWizardBrowsed {
        path: "/".into(),
        result: Err(BrowseFailure::InvalidPath),
    });
    assert!(wizard(&w).folder.error.is_none());
    assert!(!wizard(&w).can_next);
}

// --- Where it shows ---

/// The Databases the Server lists: name, then Roots as (scan, published).
fn list_databases(w: &mut SettingsWindow, dbs: &[(&str, &[(&str, &str)])]) {
    let listed = dbs
        .iter()
        .map(|(name, roots)| ServerDatabase {
            spec: ServerDatabaseSpec {
                name: (*name).into(),
                transform: None,
                one_filesystem: false,
                schedule: Some("every 6h".into()),
                roots: roots
                    .iter()
                    .map(|(scan, published)| ServerRootSpec {
                        scan_path: (*scan).into(),
                        published_path: (*published).into(),
                        exclude: vec![],
                        global_exclude: true,
                    })
                    .collect(),
            },
            managed_by: None,
            schedule_managed_by: None,
            remap_suggestions: vec![],
        })
        .collect();
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Databases(DbAction::List),
        result: Ok(AdminOutcome::ServerDatabases(listed)),
    });
}

/// A window with `dbs` listed and the wizard open on `folder`, chosen.
fn at_folder(dbs: &[(&str, &[(&str, &str)])], folder: &str, names: &[&str]) -> SettingsWindow {
    let mut w = window(true);
    list_databases(&mut w, dbs);
    open(&mut w);
    browsed(&mut w, "/", None, &[]);
    w.send(Ev::FolderWizardBrowseRequested {
        path: folder.into(),
    });
    browsed(&mut w, folder, Some("/"), names);
    w.drain_commands();
    w
}

fn next(w: &mut SettingsWindow) {
    w.send(Ev::FolderWizardNext);
}

#[test]
fn next_and_back_move_between_steps_and_next_waits_for_a_valid_step() {
    let mut w = window(true);
    list_databases(&mut w, &[]);
    open(&mut w);
    next(&mut w);
    assert_eq!(wizard(&w).step, Step::Folder, "no folder chosen yet");
    browsed(&mut w, "/", None, &[]);
    w.send(Ev::FolderWizardBrowseRequested {
        path: "/srv".into(),
    });
    browsed(&mut w, "/srv", Some("/"), &[]);
    next(&mut w);
    let v = wizard(&w);
    assert_eq!(v.step, Step::WhereItShows);
    assert!(v.can_back);
    w.send(Ev::FolderWizardBack);
    assert_eq!(wizard(&w).step, Step::Folder);
    w.send(Ev::FolderWizardBack);
    assert_eq!(
        wizard(&w).step,
        Step::Folder,
        "Back stops at the first step"
    );
}

#[test]
fn the_suggested_source_is_a_new_database_named_after_the_folder() {
    let w = at_folder(
        &[("docs", &[("/mnt/docs", "/mnt/docs")])],
        "/srv/media",
        &[],
    );
    let mut w = w;
    next(&mut w);
    let s = wizard(&w).where_it_shows;
    assert_eq!(s.source, SourceChoice::New);
    assert_eq!(s.new_name, "media");
    assert_eq!(s.databases, ["docs"]);
    assert!(!s.source_locked);
}

#[test]
fn the_suggested_source_is_the_database_that_holds_a_neighbouring_folder() {
    // /srv/docs sits beside /srv/media: the same Database suits
    let mut w = at_folder(
        &[
            ("other", &[("/mnt/x", "/mnt/x")]),
            ("docs", &[("/srv/docs", "/srv/docs")]),
        ],
        "/srv/media",
        &[],
    );
    next(&mut w);
    assert_eq!(
        wizard(&w).where_it_shows.source,
        SourceChoice::Existing("docs".into())
    );
}

#[test]
fn a_new_databases_suggested_name_is_made_unique() {
    let mut w = at_folder(&[("media", &[("/mnt/m", "/mnt/m")])], "/srv/media", &[]);
    next(&mut w);
    assert_eq!(wizard(&w).where_it_shows.new_name, "media-2");
}

#[test]
fn the_published_path_defaults_to_the_scan_path_with_known_prefixes_mapped() {
    for (scan, published) in [
        ("/srv/media", "/srv/media"),
        ("/data/media", "/media"),
        (r"C:\Users\x", "/C:/Users/x"),
    ] {
        let mut w = at_folder(&[], scan, &[]);
        next(&mut w);
        assert_eq!(wizard(&w).where_it_shows.published, published, "{scan}");
    }
}

#[test]
fn the_example_hit_shows_the_published_path_with_a_folder_of_the_listing() {
    let mut w = at_folder(&[], "/srv/media", &["films", "music"]);
    next(&mut w);
    assert_eq!(wizard(&w).where_it_shows.example_hit, "/srv/media/films");
    w.send(Ev::FolderWizardPublishedEdited {
        path: "/mnt/tank/media/".into(),
    });
    assert_eq!(
        wizard(&w).where_it_shows.example_hit,
        "/mnt/tank/media/films"
    );
    let mut w = at_folder(&[], "/srv/empty", &[]);
    next(&mut w);
    assert_eq!(
        wizard(&w).where_it_shows.example_hit,
        "/srv/empty/example.txt"
    );
}

#[test]
fn the_source_and_published_path_are_checked_before_next() {
    let mut w = at_folder(
        &[("docs", &[("/srv/docs", "/pub/docs")])],
        "/srv/media",
        &[],
    );
    next(&mut w);
    let reason = |w: &SettingsWindow| wizard(w).next_blocked.map(|m| m.id);
    assert_eq!(reason(&w), None);
    w.send(Ev::FolderWizardNewDatabaseNamed { name: "  ".into() });
    assert_eq!(reason(&w), Some("settings-wizard-reason-name-empty"));
    w.send(Ev::FolderWizardNewDatabaseNamed {
        name: "docs".into(),
    });
    assert_eq!(reason(&w), Some("settings-wizard-reason-name-taken"));
    w.send(Ev::FolderWizardNewDatabaseNamed {
        name: "films".into(),
    });
    assert_eq!(reason(&w), None);
    for (typed, why) in [
        ("", "settings-wizard-reason-published-empty"),
        ("media", "settings-wizard-reason-published-relative"),
        ("/pub//x", "settings-wizard-reason-published-invalid"),
    ] {
        w.send(Ev::FolderWizardPublishedEdited { path: typed.into() });
        assert_eq!(reason(&w), Some(why), "{typed:?}");
        assert!(wizard(&w).where_it_shows.published_error.is_some());
    }
    // the Published path of another Root of the chosen Database is taken
    w.send(Ev::FolderWizardSourceChosen {
        source: SourceChoice::Existing("docs".into()),
    });
    w.send(Ev::FolderWizardPublishedEdited {
        path: "/pub/docs/".into(),
    });
    assert_eq!(
        reason(&w),
        Some("settings-wizard-reason-published-duplicate")
    );
    w.send(Ev::FolderWizardPublishedEdited {
        path: "/pub/media".into(),
    });
    assert_eq!(reason(&w), None);
    next(&mut w);
    assert_eq!(wizard(&w).step, Step::WhatToSkip);
}

// --- What to skip ---

fn at_skip(names: &[&str]) -> SettingsWindow {
    let mut w = at_folder(&[], "/srv/code", names);
    next(&mut w);
    next(&mut w);
    assert_eq!(wizard(&w).step, Step::WhatToSkip);
    w
}

fn presets_on(w: &SettingsWindow) -> Vec<SkipPreset> {
    wizard(w)
        .what_to_skip
        .presets
        .iter()
        .filter(|p| p.on)
        .map(|p| p.preset)
        .collect()
}

#[test]
fn the_presets_are_git_node_modules_caches_and_thumbnails_and_toggle_their_patterns() {
    let mut w = at_skip(&[]);
    let v = wizard(&w).what_to_skip;
    let all: Vec<_> = v.presets.iter().map(|p| p.preset).collect();
    assert_eq!(
        all,
        [
            SkipPreset::Git,
            SkipPreset::NodeModules,
            SkipPreset::Caches,
            SkipPreset::Thumbnails
        ]
    );
    assert!(v.patterns.is_empty());
    w.send(Ev::FolderWizardPresetToggled {
        preset: SkipPreset::Git,
    });
    w.send(Ev::FolderWizardPresetToggled {
        preset: SkipPreset::Thumbnails,
    });
    assert_eq!(presets_on(&w), [SkipPreset::Git, SkipPreset::Thumbnails]);
    assert_eq!(
        wizard(&w).what_to_skip.patterns,
        [".git/", "Thumbs.db", ".thumbnails/"]
    );
    w.send(Ev::FolderWizardPresetToggled {
        preset: SkipPreset::Git,
    });
    assert_eq!(presets_on(&w), [SkipPreset::Thumbnails]);
    assert_eq!(
        wizard(&w).what_to_skip.patterns,
        ["Thumbs.db", ".thumbnails/"]
    );
}

#[test]
fn own_patterns_are_checked_like_global_exclusions() {
    let mut w = at_skip(&[]);
    w.send(Ev::FolderWizardPatternAdded {
        pattern: "  *.tmp ".into(),
    });
    let v = wizard(&w).what_to_skip;
    assert_eq!(v.patterns, ["*.tmp"]);
    assert_eq!(v.add_text, "");
    // blank and repeated ones are ignored
    for p in ["", "  ", "*.tmp"] {
        w.send(Ev::FolderWizardPatternAdded { pattern: p.into() });
    }
    assert_eq!(wizard(&w).what_to_skip.patterns, ["*.tmp"]);
    // one that does not compile stays in the field with the reason
    w.send(Ev::FolderWizardPatternAdded {
        pattern: "[abc".into(),
    });
    let v = wizard(&w).what_to_skip;
    assert_eq!(v.patterns, ["*.tmp"]);
    assert_eq!(v.add_text, "[abc");
    assert_eq!(
        v.add_error.unwrap().id,
        "settings-error-global-exclusion-invalid"
    );
    w.send(Ev::FolderWizardPatternTextEdited {
        text: "[abc]".into(),
    });
    assert!(wizard(&w).what_to_skip.add_error.is_none());
    w.send(Ev::FolderWizardPatternRemoved { index: 0 });
    assert!(wizard(&w).what_to_skip.patterns.is_empty());
    // Next is always available here
    assert!(wizard(&w).can_next);
}

#[test]
fn the_sample_lists_the_listed_folders_the_patterns_skip() {
    let mut w = at_skip(&["src", ".git", "node_modules", "target"]);
    assert!(wizard(&w).what_to_skip.sample.is_empty());
    w.send(Ev::FolderWizardPresetToggled {
        preset: SkipPreset::Git,
    });
    w.send(Ev::FolderWizardPatternAdded {
        pattern: "target".into(),
    });
    let v = wizard(&w).what_to_skip;
    assert_eq!(v.sample, [".git", "target"]);
    assert_eq!(v.sample_total, 2);
    w.send(Ev::FolderWizardPresetToggled {
        preset: SkipPreset::NodeModules,
    });
    assert_eq!(
        wizard(&w).what_to_skip.sample,
        [".git", "node_modules", "target"]
    );
}

#[test]
fn the_sample_is_capped_and_counts_the_rest() {
    let names: Vec<String> = (0..9).map(|i| format!("tmp{i}")).collect();
    let refs: Vec<&str> = names.iter().map(String::as_str).collect();
    let mut w = at_skip(&refs);
    w.send(Ev::FolderWizardPatternAdded {
        pattern: "tmp*".into(),
    });
    let v = wizard(&w).what_to_skip;
    assert_eq!(v.sample.len(), 6);
    assert_eq!(v.sample_total, 9);
}

#[test]
fn the_servers_global_exclusions_skip_too_and_the_example_hit_avoids_skipped_folders() {
    let mut w = window(true);
    list_databases(&mut w, &[]);
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Databases(DbAction::GetExclude),
        result: Ok(AdminOutcome::ServerExclusions(ServerGlobalExclusions {
            patterns: vec![".git/".into()],
            managed_by: None,
        })),
    });
    open(&mut w);
    w.send(Ev::FolderWizardBrowseRequested {
        path: "/srv/code".into(),
    });
    browsed(&mut w, "/srv/code", Some("/srv"), &[".git", "src"]);
    next(&mut w);
    assert_eq!(wizard(&w).where_it_shows.example_hit, "/srv/code/src");
    next(&mut w);
    let v = wizard(&w).what_to_skip;
    assert!(v.patterns.is_empty(), "the Server's list is not copied");
    assert_eq!(v.sample, [".git"]);
}

// --- Web link ---

fn at_web_link(dbs: &[(&str, &[(&str, &str)])], folder: &str) -> SettingsWindow {
    let mut w = at_folder(dbs, folder, &[]);
    for _ in 0..3 {
        next(&mut w);
    }
    assert_eq!(wizard(&w).step, Step::WebLink);
    w
}

fn links_loaded(w: &mut SettingsWindow, rows: &[(&str, &str)]) {
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: rows.iter().map(|(p, u)| WebLinkText::new(*p, *u)).collect(),
        own: vec![],
    });
}

#[test]
fn the_web_link_is_optional_and_its_prefix_follows_the_published_path() {
    let w = at_web_link(&[], "/srv/media");
    let v = wizard(&w);
    assert_eq!(v.web_link.prefix, "/srv/media");
    assert_eq!(v.web_link.url, "");
    assert!(!v.web_link.will_add);
    assert!(v.can_finish, "no link given: nothing to wait for");
    assert!(!v.can_next, "it is the last step");
}

#[test]
fn a_link_is_checked_with_the_web_links_rules_and_waits_for_the_list() {
    let mut w = at_web_link(&[], "/srv/media");
    w.send(Ev::FolderWizardWebLinkUrlEdited {
        url: "ftp://x.test/m".into(),
    });
    let v = wizard(&w);
    assert_eq!(
        v.finish_blocked.unwrap().id,
        "settings-wizard-reason-web-link-url"
    );
    assert!(v.web_link.url_error.is_some());
    w.send(Ev::FolderWizardWebLinkUrlEdited {
        url: "https://files.test/media".into(),
    });
    // the Admin's list is still being fetched
    assert_eq!(
        wizard(&w).finish_blocked.unwrap().id,
        "settings-wizard-reason-web-links-loading"
    );
    w.send(Ev::WebLinksLoadFailed { server: SRV.into() });
    assert_eq!(
        wizard(&w).finish_blocked.unwrap().id,
        "settings-wizard-reason-web-links-failed"
    );
    links_loaded(&mut w, &[]);
    let v = wizard(&w);
    assert!(v.can_finish);
    assert!(v.web_link.will_add);
    w.send(Ev::FolderWizardWebLinkPrefixEdited {
        prefix: "media/".into(),
    });
    let v = wizard(&w);
    assert_eq!(
        v.finish_blocked.unwrap().id,
        "settings-wizard-reason-web-link-prefix"
    );
    assert!(v.web_link.prefix_error.is_some());
}

#[test]
fn a_link_waits_for_a_store_of_the_web_links_list() {
    let mut w = at_web_link(&[], "/srv/media");
    links_loaded(&mut w, &[("/a", "https://a.test")]);
    w.send(Ev::WebLinkAdded {
        server: SRV.into(),
        scope: locate64_core::settings_window::WebLinkScope::Admin,
        prefix: "/b".into(),
        url: "https://b.test".into(),
    });
    w.send(Ev::FolderWizardWebLinkUrlEdited {
        url: "https://files.test/media".into(),
    });
    assert_eq!(
        wizard(&w).finish_blocked.unwrap().id,
        "settings-wizard-reason-web-links-saving"
    );
}

#[test]
fn a_link_is_finished_while_another_row_is_being_typed() {
    let mut w = at_web_link(&[], "/srv/media");
    links_loaded(&mut w, &[("/a", "https://a.test")]);
    let id = w.view().web_links.unwrap().servers[0].admin.rows[0].id;
    let scope = locate64_core::settings_window::WebLinkScope::Admin;
    w.send(Ev::WebLinkTyped {
        server: SRV.into(),
        scope,
        id,
        prefix: "/a".into(),
        url: "https://half".into(),
    });
    w.send(Ev::FolderWizardWebLinkUrlEdited {
        url: "https://files.test/media".into(),
    });
    assert!(wizard(&w).finish_blocked.is_none());
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    answer(&mut w, sent[0].clone(), Ok(AdminOutcome::Done));
    assert!(w.drain_commands().contains(&Cmd::StoreAdminWebLinks {
        server: SRV.into(),
        storage: Default::default(),
        pin: None,
        links: vec![
            WebLinkText::new("/a", "https://a.test"),
            WebLinkText::new("/srv/media", "https://files.test/media"),
        ],
    }));
    // the wizard's link gets no mark, so no "Saving" that would end in nothing
    assert!(!w.view().marks.keys().any(|id| id.starts_with("web-link\n")));
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope,
        result: Ok(()),
    });
    let list = &w.view().web_links.unwrap().servers[0].admin;
    assert_eq!(list.rows[0].url, "https://half", "the typing stays");
}

// --- Finish ---

fn db_requests(cmds: &[Cmd]) -> Vec<DbAction> {
    cmds.iter()
        .filter_map(|c| match c {
            Cmd::AdminRequest {
                server,
                action: AdminAction::Databases(a),
                ..
            } if server == SRV => Some(a.clone()),
            _ => None,
        })
        .filter(|a| matches!(a, DbAction::Create(_) | DbAction::Replace(_)))
        .collect()
}

fn root(scan: &str, published: &str, exclude: &[&str]) -> ServerRootSpec {
    ServerRootSpec {
        scan_path: scan.into(),
        published_path: published.into(),
        exclude: exclude.iter().map(|s| s.to_string()).collect(),
        global_exclude: true,
    }
}

fn answer(w: &mut SettingsWindow, action: DbAction, result: Result<AdminOutcome, AdminFailure>) {
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Databases(action),
        result,
    });
}

#[test]
fn finish_creates_a_new_database_with_the_root() {
    let mut w = at_web_link(&[], "/srv/media");
    w.send(Ev::FolderWizardPublishedEdited {
        path: "/mnt/media".into(),
    });
    w.send(Ev::FolderWizardBack);
    w.send(Ev::FolderWizardPatternAdded {
        pattern: "*.tmp".into(),
    });
    w.send(Ev::FolderWizardNext);
    w.drain_commands();
    w.send(Ev::FolderWizardFinish);
    let expected = ServerDatabaseSpec {
        name: "media".into(),
        transform: None,
        one_filesystem: true,
        schedule: None,
        roots: vec![root("/srv/media", "/mnt/media", &["*.tmp"])],
    };
    assert_eq!(
        db_requests(&w.drain_commands()),
        [DbAction::Create(expected)]
    );
    assert!(wizard(&w).finishing);
    assert!(!wizard(&w).can_finish);
}

#[test]
fn finish_adds_the_root_to_the_chosen_database_keeping_the_rest() {
    let mut w = window(true);
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Databases(DbAction::List),
        result: Ok(AdminOutcome::ServerDatabases(vec![ServerDatabase {
            spec: ServerDatabaseSpec {
                name: "docs".into(),
                transform: Some("accent-folding".into()),
                one_filesystem: true,
                schedule: Some("every 6h".into()),
                roots: vec![root("/srv/docs", "/srv/docs", &[])],
            },
            managed_by: None,
            schedule_managed_by: None,
            remap_suggestions: vec![],
        }])),
    });
    open(&mut w);
    w.send(Ev::FolderWizardBrowseRequested {
        path: "/srv/media".into(),
    });
    browsed(&mut w, "/srv/media", Some("/srv"), &[]);
    for _ in 0..3 {
        next(&mut w);
    }
    w.drain_commands();
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    let [DbAction::Replace(spec)] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    assert_eq!(spec.name, "docs");
    assert_eq!(spec.transform.as_deref(), Some("accent-folding"));
    assert!(spec.one_filesystem);
    assert_eq!(spec.schedule.as_deref(), Some("every 6h"));
    assert_eq!(
        spec.roots,
        [
            root("/srv/docs", "/srv/docs", &[]),
            root("/srv/media", "/srv/media", &[])
        ]
    );
}

#[test]
fn finish_does_nothing_before_the_last_step_or_while_a_step_is_invalid() {
    let mut w = at_folder(&[], "/srv/media", &[]);
    w.send(Ev::FolderWizardFinish);
    assert!(db_requests(&w.drain_commands()).is_empty());
    for _ in 0..3 {
        next(&mut w);
    }
    w.send(Ev::FolderWizardBack);
    w.send(Ev::FolderWizardBack);
    w.send(Ev::FolderWizardNewDatabaseNamed { name: "".into() });
    // the step is invalid: Next stays, and so does Finish even when forced
    next(&mut w);
    w.send(Ev::FolderWizardFinish);
    assert!(db_requests(&w.drain_commands()).is_empty());
}

#[test]
fn a_finished_wizard_without_a_link_closes_when_the_server_accepts() {
    let mut w = at_web_link(&[], "/srv/media");
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    answer(&mut w, sent[0].clone(), Ok(AdminOutcome::Done));
    assert!(w.view().folder_wizard.is_none());
    // the list is read again; the still empty list does not reopen it
    list_databases(&mut w, &[]);
    assert!(w.view().folder_wizard.is_none());
}

#[test]
fn a_link_is_stored_by_appending_to_the_admins_list_once_the_database_is_in() {
    let mut w = at_web_link(&[], "/srv/media");
    links_loaded(&mut w, &[("/a", "https://a.test")]);
    w.send(Ev::FolderWizardWebLinkUrlEdited {
        url: "https://files.test/media".into(),
    });
    w.send(Ev::FolderWizardFinish);
    let cmds = w.drain_commands();
    let sent = db_requests(&cmds);
    assert!(
        !cmds
            .iter()
            .any(|c| matches!(c, Cmd::StoreAdminWebLinks { .. })),
        "the link follows the Database"
    );
    answer(&mut w, sent[0].clone(), Ok(AdminOutcome::Done));
    let cmds = w.drain_commands();
    assert!(cmds.contains(&Cmd::StoreAdminWebLinks {
        server: SRV.into(),
        storage: Default::default(),
        pin: None,
        links: vec![
            WebLinkText::new("/a", "https://a.test"),
            WebLinkText::new("/srv/media", "https://files.test/media"),
        ],
    }));
    assert!(wizard(&w).finishing);
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: WebLinkScope::Admin,
        result: Ok(()),
    });
    assert!(w.view().folder_wizard.is_none());
}

#[test]
fn a_link_for_a_prefix_the_list_has_replaces_its_url() {
    let mut w = at_web_link(&[], "/srv/media");
    links_loaded(
        &mut w,
        &[
            ("/a", "https://a.test"),
            ("/srv/media", "https://old.test/m"),
        ],
    );
    w.send(Ev::FolderWizardWebLinkUrlEdited {
        url: "https://files.test/media".into(),
    });
    assert!(wizard(&w).web_link.replaces);
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    answer(&mut w, sent[0].clone(), Ok(AdminOutcome::Done));
    assert!(w.drain_commands().contains(&Cmd::StoreAdminWebLinks {
        server: SRV.into(),
        storage: Default::default(),
        pin: None,
        links: vec![
            WebLinkText::new("/a", "https://a.test"),
            WebLinkText::new("/srv/media", "https://files.test/media"),
        ],
    }));
}

#[test]
fn a_refused_link_returns_to_its_step_and_a_retry_stores_only_the_link() {
    let mut w = at_web_link(&[], "/srv/media");
    links_loaded(&mut w, &[]);
    w.send(Ev::FolderWizardWebLinkUrlEdited {
        url: "https://files.test/media".into(),
    });
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    answer(&mut w, sent[0].clone(), Ok(AdminOutcome::Done));
    w.drain_commands();
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: WebLinkScope::Admin,
        result: Err(WebLinksFailure::Rejected(vec![WebLinkFieldError {
            index: 0,
            field: WebLinkField::Url,
            problem: WebLinkProblem::InvalidUrl,
        }])),
    });
    let v = wizard(&w);
    assert_eq!(v.step, Step::WebLink);
    assert!(!v.finishing);
    assert!(v.web_link.server_error.is_some());
    assert!(!v.can_back, "the Database exists now");
    // the list of the Web links category is back to what the Server has
    assert!(w.view().web_links.unwrap().servers[0].admin.rows.is_empty());
    // the Databases are listed again, now with the new Root: the Source and
    // Published path no longer pass their checks, which must not matter
    list_databases(&mut w, &[("media", &[("/srv/media", "/srv/media")])]);
    let v = wizard(&w);
    assert!(v.finish_blocked.is_none());
    assert!(v.can_finish);
    w.send(Ev::FolderWizardWebLinkUrlEdited {
        url: "https://files.test/m".into(),
    });
    assert!(wizard(&w).web_link.server_error.is_none());
    w.send(Ev::FolderWizardFinish);
    let cmds = w.drain_commands();
    assert!(
        db_requests(&cmds).is_empty(),
        "the Database is not made twice"
    );
    assert!(cmds.contains(&Cmd::StoreAdminWebLinks {
        server: SRV.into(),
        storage: Default::default(),
        pin: None,
        links: vec![WebLinkText::new("/srv/media", "https://files.test/m")],
    }));
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: WebLinkScope::Admin,
        result: Err(WebLinksFailure::Failed),
    });
    assert_eq!(
        wizard(&w).error.unwrap().id,
        "settings-web-links-error-store"
    );
}

#[test]
fn server_field_errors_return_to_the_step_they_belong_to() {
    let problem = |field: &str| {
        Ok(AdminOutcome::Rejected(vec![ServerFieldProblem {
            field: field.into(),
            problem: "no good".into(),
        }]))
    };
    for (field, step) in [
        ("roots[0].scan_path", Step::Folder),
        ("roots[0].published_path", Step::WhereItShows),
        ("name", Step::WhereItShows),
        ("roots[0].exclude", Step::WhatToSkip),
    ] {
        let mut w = at_web_link(&[], "/srv/media");
        w.send(Ev::FolderWizardFinish);
        let sent = db_requests(&w.drain_commands());
        answer(&mut w, sent[0].clone(), problem(field));
        let v = wizard(&w);
        assert_eq!(v.step, step, "{field}");
        assert!(!v.finishing);
        let shown = match step {
            Step::Folder => v.folder.server_error,
            Step::WhereItShows => v.where_it_shows.server_error,
            Step::WhatToSkip => v.what_to_skip.server_error,
            Step::WebLink => v.web_link.server_error,
        };
        let shown = shown.unwrap_or_else(|| panic!("{field}"));
        assert_eq!(shown.id, "settings-wizard-server-problem");
    }
}

#[test]
fn an_existing_name_returns_to_where_it_shows_and_other_failures_stay_on_the_last_step() {
    let mut w = at_web_link(&[], "/srv/media");
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    answer(&mut w, sent[0].clone(), Err(AdminFailure::DatabaseExists));
    let v = wizard(&w);
    assert_eq!(v.step, Step::WhereItShows);
    assert_eq!(
        v.where_it_shows.server_error.unwrap().id,
        "settings-admin-error-database-exists"
    );
    let mut w = at_web_link(&[], "/srv/media");
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    answer(&mut w, sent[0].clone(), Err(AdminFailure::Unreachable));
    let v = wizard(&w);
    assert_eq!(v.step, Step::WebLink);
    assert_eq!(v.error.unwrap().id, "settings-admin-error-unreachable");
    assert!(v.can_finish, "it can be tried again");
}

#[test]
fn a_database_the_seed_manages_cannot_take_the_root_and_says_why() {
    let mut w = window(true);
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Databases(DbAction::List),
        result: Ok(AdminOutcome::ServerDatabases(vec![ServerDatabase {
            spec: ServerDatabaseSpec {
                name: "main".into(),
                transform: None,
                one_filesystem: false,
                schedule: None,
                roots: vec![root("/srv/main", "/srv/main", &[])],
            },
            managed_by: Some(ManagedBy::Seed),
            schedule_managed_by: None,
            remap_suggestions: vec![],
        }])),
    });
    open(&mut w);
    w.send(Ev::FolderWizardBrowseRequested {
        path: "/srv/media".into(),
    });
    browsed(&mut w, "/srv/media", Some("/srv"), &[]);
    next(&mut w);
    w.send(Ev::FolderWizardSourceChosen {
        source: SourceChoice::Existing("main".into()),
    });
    next(&mut w);
    next(&mut w);
    w.drain_commands();
    w.send(Ev::FolderWizardFinish);
    assert!(db_requests(&w.drain_commands()).is_empty());
    let v = wizard(&w);
    assert!(!v.finishing);
    assert_eq!(v.error.unwrap().id, "settings-databases-managed-seed");
}

// --- Edit ---

fn edit_window() -> SettingsWindow {
    let mut w = window(true);
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Databases(DbAction::List),
        result: Ok(AdminOutcome::ServerDatabases(vec![ServerDatabase {
            spec: ServerDatabaseSpec {
                name: "docs".into(),
                transform: None,
                one_filesystem: false,
                schedule: None,
                roots: vec![
                    root("/srv/docs", "/srv/docs", &[]),
                    root("/srv/old", "/pub/old", &[".git/"]),
                ],
            },
            managed_by: None,
            schedule_managed_by: None,
            remap_suggestions: vec![],
        }])),
    });
    w.drain_commands();
    w.send(Ev::FolderWizardOpened {
        server: SRV.into(),
        edit: Some(FolderWizardTarget {
            database: "docs".into(),
            root: 1,
        }),
    });
    w
}

#[test]
fn edit_opens_on_the_root_and_finish_replaces_it_in_place() {
    let mut w = edit_window();
    let cmds = w.drain_commands();
    assert_eq!(browses(&cmds), ["/srv/old"]);
    browsed(&mut w, "/srv/old", Some("/srv"), &[]);
    let v = wizard(&w);
    assert_eq!(v.folder.path.as_deref(), Some("/srv/old"));
    assert!(v.can_next, "the Root's folder is the choice");
    next(&mut w);
    let s = wizard(&w).where_it_shows;
    assert_eq!(s.source, SourceChoice::Existing("docs".into()));
    assert!(s.source_locked);
    assert_eq!(s.published, "/pub/old");
    w.send(Ev::FolderWizardPublishedEdited {
        path: "/pub/older".into(),
    });
    next(&mut w);
    assert_eq!(wizard(&w).what_to_skip.patterns, [".git/"]);
    w.send(Ev::FolderWizardPatternAdded {
        pattern: "*.bak".into(),
    });
    next(&mut w);
    w.drain_commands();
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    let [DbAction::Replace(spec)] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    assert_eq!(
        spec.roots,
        [
            root("/srv/docs", "/srv/docs", &[]),
            root("/srv/old", "/pub/older", &[".git/", "*.bak"])
        ]
    );
}

#[test]
fn edit_needs_the_database_and_root_to_be_listed() {
    let mut w = window(true);
    w.send(Ev::FolderWizardOpened {
        server: SRV.into(),
        edit: Some(FolderWizardTarget {
            database: "docs".into(),
            root: 0,
        }),
    });
    assert!(w.view().folder_wizard.is_none());
    list_databases(&mut w, &[("docs", &[("/srv/docs", "/srv/docs")])]);
    w.send(Ev::FolderWizardOpened {
        server: SRV.into(),
        edit: Some(FolderWizardTarget {
            database: "docs".into(),
            root: 3,
        }),
    });
    assert!(w.view().folder_wizard.is_none());
}

// --- Entry points ---

#[test]
fn closing_the_wizard_drops_it() {
    let mut w = window(true);
    open(&mut w);
    w.send(Ev::FolderWizardClosed);
    assert!(w.view().folder_wizard.is_none());
}

#[test]
fn an_admin_with_no_databases_gets_the_wizard_when_indexed_folders_opens() {
    let mut w = window(true);
    w.send(Ev::CategoryChosen(Cat::IndexedFolders));
    w.drain_commands();
    assert!(w.view().folder_wizard.is_none(), "not listed yet");
    w.send(Ev::ServerDatabasesRequested { server: SRV.into() });
    w.drain_commands();
    list_databases(&mut w, &[]);
    let v = wizard(&w);
    assert_eq!(v.step, Step::Folder);
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::BrowseFolder { .. }))
    );
    // closing it leaves the empty list showing until the category is opened again
    w.send(Ev::FolderWizardClosed);
    list_databases(&mut w, &[]);
    assert!(w.view().folder_wizard.is_none());
    w.send(Ev::CategoryChosen(Cat::General));
    w.send(Ev::CategoryChosen(Cat::IndexedFolders));
    assert!(w.view().folder_wizard.is_some());
}

#[test]
fn a_server_with_databases_does_not_open_the_wizard_by_itself() {
    let mut w = window(true);
    w.send(Ev::CategoryChosen(Cat::IndexedFolders));
    list_databases(&mut w, &[("docs", &[("/srv/docs", "/srv/docs")])]);
    assert!(w.view().folder_wizard.is_none());
}

// --- Review fixes ---

#[test]
fn only_an_invalid_path_on_the_first_listing_is_silent() {
    for failure in [BrowseFailure::Failed, BrowseFailure::PermissionDenied] {
        let mut w = window(true);
        open(&mut w);
        w.send(Ev::FolderWizardBrowsed {
            path: "/".into(),
            result: Err(failure),
        });
        assert!(wizard(&w).folder.error.is_some(), "{failure:?}");
    }
}

#[test]
fn a_link_that_cannot_be_put_into_the_list_says_why_and_can_be_retried() {
    let mut w = at_web_link(&[], "/srv/media");
    links_loaded(&mut w, &[]);
    w.send(Ev::FolderWizardWebLinkUrlEdited {
        url: "https://files.test/media".into(),
    });
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    // the Admin adds to the Web links list while the Database is on its way
    w.send(Ev::WebLinkAdded {
        server: SRV.into(),
        scope: WebLinkScope::Admin,
        prefix: "/b".into(),
        url: "https://b.test".into(),
    });
    answer(&mut w, sent[0].clone(), Ok(AdminOutcome::Done));
    let v = wizard(&w);
    assert!(!v.finishing);
    assert!(v.database_saved);
    assert_eq!(
        v.error.unwrap().id,
        "settings-wizard-reason-web-links-saving"
    );
    assert_eq!(
        v.finish_blocked.unwrap().id,
        "settings-wizard-reason-web-links-saving"
    );
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: WebLinkScope::Admin,
        result: Ok(()),
    });
    w.drain_commands();
    w.send(Ev::FolderWizardFinish);
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::StoreAdminWebLinks { .. }))
    );
}

#[test]
fn a_link_waiting_on_a_list_that_is_not_there_says_loading_or_failed() {
    for (fail, id) in [
        (false, "settings-wizard-reason-web-links-loading"),
        (true, "settings-wizard-reason-web-links-failed"),
    ] {
        let mut w = at_web_link(&[], "/srv/media");
        links_loaded(&mut w, &[]);
        w.send(Ev::FolderWizardWebLinkUrlEdited {
            url: "https://files.test/media".into(),
        });
        w.send(Ev::FolderWizardFinish);
        let sent = db_requests(&w.drain_commands());
        // the list is fetched again while the Database is on its way
        w.send(Ev::WebLinksReloadRequested { server: SRV.into() });
        if fail {
            w.send(Ev::WebLinksLoadFailed { server: SRV.into() });
        }
        answer(&mut w, sent[0].clone(), Ok(AdminOutcome::Done));
        assert_eq!(wizard(&w).error.unwrap().id, id);
    }
}

#[test]
fn the_new_database_keeps_to_one_filesystem_like_every_other_form() {
    let mut w = at_web_link(&[], "/srv/media");
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    let DbAction::Create(spec) = &sent[0] else {
        panic!()
    };
    assert!(spec.one_filesystem);
}

#[test]
fn an_edit_finds_its_root_again_by_its_paths_and_says_when_it_is_gone() {
    let mut w = edit_window();
    browsed(&mut w, "/srv/old", Some("/srv"), &[]);
    // the list changes under the Admin: a Root is put in front of theirs
    list_databases(
        &mut w,
        &[(
            "docs",
            &[
                ("/srv/new", "/pub/new"),
                ("/srv/docs", "/srv/docs"),
                ("/srv/old", "/pub/old"),
            ],
        )],
    );
    for _ in 0..3 {
        next(&mut w);
    }
    w.drain_commands();
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    let [DbAction::Replace(spec)] = sent.as_slice() else {
        panic!("{sent:?}")
    };
    let scans: Vec<_> = spec.roots.iter().map(|r| r.scan_path.as_str()).collect();
    assert_eq!(scans, ["/srv/new", "/srv/docs", "/srv/old"]);
    assert_eq!(spec.roots[2].exclude, [".git/"]);

    // and gone: nothing is sent and the Admin is told
    let mut w = edit_window();
    browsed(&mut w, "/srv/old", Some("/srv"), &[]);
    list_databases(&mut w, &[("docs", &[("/srv/docs", "/srv/docs")])]);
    for _ in 0..3 {
        next(&mut w);
    }
    w.drain_commands();
    w.send(Ev::FolderWizardFinish);
    assert!(db_requests(&w.drain_commands()).is_empty());
    let v = wizard(&w);
    assert!(!v.finishing);
    assert_eq!(v.error.unwrap().id, "settings-wizard-error-root-gone");
}

#[test]
fn field_errors_of_another_root_do_not_blame_a_step() {
    let mut w = window(true);
    list_databases(
        &mut w,
        &[("docs", &[("/srv/docs", "/srv/docs"), ("/srv/b", "/srv/b")])],
    );
    open(&mut w);
    w.send(Ev::FolderWizardBrowseRequested {
        path: "/srv/media".into(),
    });
    browsed(&mut w, "/srv/media", Some("/srv"), &[]);
    for _ in 0..3 {
        next(&mut w);
    }
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    // the new Root is roots[2]; roots[0] is somebody else's
    let rejected = |field: &str| {
        Ok(AdminOutcome::Rejected(vec![ServerFieldProblem {
            field: field.into(),
            problem: "no good".into(),
        }]))
    };
    answer(&mut w, sent[0].clone(), rejected("roots[0].scan_path"));
    let v = wizard(&w);
    assert_eq!(v.step, Step::WebLink);
    assert!(v.folder.server_error.is_none());
    assert_eq!(v.error.unwrap().id, "settings-admin-error-invalid");
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    answer(&mut w, sent[0].clone(), rejected("roots[2].scan_path"));
    assert_eq!(wizard(&w).step, Step::Folder);
}

#[test]
fn windows_paths_are_compared_without_case_when_suggesting_a_source() {
    let mut w = at_folder(
        &[("docs", &[(r"C:\Data\Docs", "/C:/Data/Docs")])],
        r"c:\data\media",
        &[],
    );
    next(&mut w);
    assert_eq!(
        wizard(&w).where_it_shows.source,
        SourceChoice::Existing("docs".into())
    );
}

#[test]
fn a_database_the_seed_manages_is_not_suggested() {
    let mut w = window(true);
    w.send(Ev::AdminResponded {
        server: SRV.into(),
        call: AdminCall::Databases(DbAction::List),
        result: Ok(AdminOutcome::ServerDatabases(vec![ServerDatabase {
            spec: ServerDatabaseSpec {
                name: "main".into(),
                transform: None,
                one_filesystem: false,
                schedule: None,
                roots: vec![root("/srv/main", "/srv/main", &[])],
            },
            managed_by: Some(ManagedBy::Seed),
            schedule_managed_by: None,
            remap_suggestions: vec![],
        }])),
    });
    open(&mut w);
    w.send(Ev::FolderWizardBrowseRequested {
        path: "/srv/media".into(),
    });
    browsed(&mut w, "/srv/media", Some("/srv"), &[]);
    next(&mut w);
    assert_eq!(wizard(&w).where_it_shows.source, SourceChoice::New);
}

#[test]
fn closing_while_finishing_is_ignored_so_the_link_still_follows() {
    let mut w = at_web_link(&[], "/srv/media");
    links_loaded(&mut w, &[]);
    w.send(Ev::FolderWizardWebLinkUrlEdited {
        url: "https://files.test/media".into(),
    });
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    w.send(Ev::FolderWizardClosed);
    assert!(wizard(&w).finishing, "still open");
    answer(&mut w, sent[0].clone(), Ok(AdminOutcome::Done));
    assert!(
        w.drain_commands()
            .iter()
            .any(|c| matches!(c, Cmd::StoreAdminWebLinks { .. }))
    );
}

#[test]
fn the_wizards_calls_do_not_touch_the_database_form_of_the_section() {
    let mut w = at_web_link(&[], "/srv/media");
    let saved = |w: &SettingsWindow| w.view().admin.unwrap().servers[0].databases.saved;
    let before = saved(&w);
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    answer(
        &mut w,
        sent[0].clone(),
        Ok(AdminOutcome::Rejected(vec![ServerFieldProblem {
            field: "name".into(),
            problem: "no good".into(),
        }])),
    );
    let d = w.view().admin.unwrap().servers[0].databases.clone();
    assert!(d.field_errors.is_empty());
    assert!(d.error.is_none());
    next(&mut w);
    next(&mut w);
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    answer(&mut w, sent[0].clone(), Ok(AdminOutcome::Done));
    assert_eq!(
        saved(&w),
        before,
        "a web DatabaseForm would close on a bump"
    );
}

#[test]
fn opening_the_wizard_also_opens_indexed_folders() {
    let mut w = window(true);
    list_databases(&mut w, &[("docs", &[("/srv/docs", "/srv/docs")])]);
    assert_eq!(w.view().category, Cat::General);
    open(&mut w);
    assert_eq!(w.view().category, Cat::IndexedFolders);
    assert!(w.view().folder_wizard.is_some());
}

#[test]
fn browsing_carries_the_servers_token_storage_and_pin() {
    use locate64_core::{Fingerprint, TokenStorage};
    let pin = "ab".repeat(32);
    let doc = format!(
        "[servers.\"{SRV}\"]\nusername = \"ann\"\ntoken_id = 1\ntoken_storage = \"keychain\"\ntls_fingerprint = \"{pin}\"\n"
    );
    let mut w = SettingsWindow::new(
        &doc,
        Platform {
            admin_servers: vec![SRV.into()],
            viewer: Viewer::User,
            ..Platform::default()
        },
    )
    .unwrap();
    open(&mut w);
    assert!(w.drain_commands().contains(&Cmd::BrowseFolder {
        server: SRV.into(),
        path: "/".into(),
        storage: TokenStorage::Keychain,
        pin: Some(Fingerprint::parse(&pin).unwrap()),
    }));
}

mod from_cold {
    use super::*;
    use locate64_core::settings_window::ConnectionInfo;

    const DOC: &str = "[servers.\"https://srv.test\"]\nusername = \"ann\"\ntoken_id = 1\ntoken_storage = \"file\"\n";

    fn cold() -> SettingsWindow {
        SettingsWindow::new(DOC, Platform::default()).unwrap()
    }

    fn tested(w: &mut SettingsWindow, is_admin: bool) {
        w.send(Ev::ConnectionTested {
            url: SRV.into(),
            result: Ok(ConnectionInfo {
                version: None,
                username: "ann".into(),
                is_admin,
            }),
        });
    }

    #[test]
    fn a_request_before_the_admin_answer_opens_once_the_server_is_known_to_be_admin() {
        let mut w = cold();
        w.drain_commands();
        open(&mut w);
        assert!(w.view().folder_wizard.is_none());
        assert!(browses(&w.drain_commands()).is_empty());
        tested(&mut w, true);
        assert!(w.view().folder_wizard.is_some());
        assert_eq!(w.view().category, Cat::IndexedFolders);
        assert_eq!(browses(&w.drain_commands()), ["/"]);
    }

    #[test]
    fn a_server_that_is_not_an_admin_drops_the_request() {
        let mut w = cold();
        w.drain_commands();
        open(&mut w);
        tested(&mut w, false);
        assert!(w.view().folder_wizard.is_none());
        tested(&mut w, true);
        assert!(w.view().folder_wizard.is_none(), "the request is gone");
    }

    #[test]
    fn a_failed_test_drops_the_request() {
        use locate64_core::settings_window::ConnectionFailure;
        let mut w = cold();
        w.drain_commands();
        open(&mut w);
        w.send(Ev::ConnectionTested {
            url: SRV.into(),
            result: Err(ConnectionFailure::Unreachable),
        });
        tested(&mut w, true);
        assert!(w.view().folder_wizard.is_none());
    }

    #[test]
    fn signing_out_and_in_again_does_not_open_it() {
        use locate64_core::settings_window::Secret;
        let mut w = cold();
        w.drain_commands();
        open(&mut w);
        w.send(Ev::SignOutRequested { url: SRV.into() });
        w.send(Ev::TokenRevoked {
            url: SRV.into(),
            token_id: 1,
            result: Ok(()),
        });
        w.send(Ev::SignInSubmitted {
            url: SRV.into(),
            username: "ann".into(),
            password: Secret::new("pw"),
        });
        w.send(Ev::SignInSucceeded {
            url: SRV.into(),
            username: "ann".into(),
            token_id: 2,
            token: Secret::new("t"),
        });
        assert!(w.view().servers[0].signed_in, "signed in again");
        tested(&mut w, true);
        assert!(w.view().folder_wizard.is_none());
    }

    #[test]
    fn choosing_a_category_while_it_waits_drops_it() {
        let mut w = cold();
        w.drain_commands();
        open(&mut w);
        w.send(Ev::CategoryChosen(Cat::General));
        tested(&mut w, true);
        assert!(w.view().folder_wizard.is_none());
        assert_eq!(w.view().category, Cat::General);
    }

    #[test]
    fn a_waiting_request_already_shows_where_it_goes() {
        let mut w = cold();
        w.drain_commands();
        open(&mut w);
        assert_eq!(w.view().category, Cat::IndexedFolders);
    }
}

#[test]
fn opening_it_again_while_it_is_open_keeps_what_was_typed() {
    let mut w = window(true);
    w.drain_commands();
    open(&mut w);
    browsed(&mut w, "/", None, &["data"]);
    w.send(Ev::FolderWizardEntered {
        name: "data".into(),
    });
    browsed(&mut w, "/data", Some("/"), &[]);
    w.drain_commands();
    open(&mut w);
    assert_eq!(wizard(&w).folder.path.as_deref(), Some("/data"));
    assert!(w.drain_commands().is_empty());
}

#[test]
fn a_row_committed_while_the_refused_link_is_stored_still_goes() {
    let mut w = at_web_link(&[], "/srv/media");
    links_loaded(&mut w, &[("/a", "https://a.test")]);
    let id = w.view().web_links.unwrap().servers[0].admin.rows[0].id;
    w.send(Ev::FolderWizardWebLinkUrlEdited {
        url: "https://files.test/media".into(),
    });
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    answer(&mut w, sent[0].clone(), Ok(AdminOutcome::Done));
    w.drain_commands();
    w.send(Ev::WebLinkEdited {
        server: SRV.into(),
        scope: WebLinkScope::Admin,
        id,
        prefix: "/a".into(),
        url: "https://a2.test".into(),
    });
    assert!(w.drain_commands().is_empty());
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: WebLinkScope::Admin,
        result: Err(WebLinksFailure::Rejected(vec![WebLinkFieldError {
            index: 1,
            field: WebLinkField::Url,
            problem: WebLinkProblem::InvalidUrl,
        }])),
    });
    assert!(w.drain_commands().contains(&Cmd::StoreAdminWebLinks {
        server: SRV.into(),
        storage: Default::default(),
        pin: None,
        links: vec![WebLinkText::new("/a", "https://a2.test")],
    }));
}

#[test]
fn the_wizards_link_leaves_what_is_typed_in_its_row() {
    let mut w = at_web_link(&[], "/srv/media");
    links_loaded(&mut w, &[("/srv/media", "https://old.test")]);
    let scope = WebLinkScope::Admin;
    let w_id = w.view().web_links.unwrap().servers[0].admin.rows[0].id;
    let typed = |url: &str| Ev::WebLinkTyped {
        server: SRV.into(),
        scope,
        id: w_id,
        prefix: "/srv/media".into(),
        url: url.into(),
    };
    let shown = |w: &SettingsWindow| {
        w.view().web_links.unwrap().servers[0].admin.rows[0]
            .url
            .clone()
    };
    w.send(typed("https://half"));
    w.send(Ev::FolderWizardWebLinkUrlEdited {
        url: "https://files.test/media".into(),
    });
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    answer(&mut w, sent[0].clone(), Ok(AdminOutcome::Done));
    assert_eq!(shown(&w), "https://half");
    // and what is typed while the link is stored survives its refusal
    w.send(typed("https://more"));
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope,
        result: Err(WebLinksFailure::Failed),
    });
    assert_eq!(shown(&w), "https://more");
}

/// The wizard storing its link over the row `/srv/media` of [`/a`, `/srv/media`].
fn storing_the_wizards_link() -> (SettingsWindow, [u64; 2]) {
    let mut w = at_web_link(&[], "/srv/media");
    links_loaded(
        &mut w,
        &[("/a", "https://a.test"), ("/srv/media", "https://old.test")],
    );
    let rows = w.view().web_links.unwrap().servers[0].admin.rows.clone();
    w.send(Ev::FolderWizardWebLinkUrlEdited {
        url: "https://files.test/media".into(),
    });
    w.send(Ev::FolderWizardFinish);
    let sent = db_requests(&w.drain_commands());
    answer(&mut w, sent[0].clone(), Ok(AdminOutcome::Done));
    assert_eq!(admin_stores(&mut w).len(), 1);
    (w, [rows[0].id, rows[1].id])
}

fn admin_stores(w: &mut SettingsWindow) -> Vec<Vec<(String, String)>> {
    w.drain_commands()
        .into_iter()
        .filter_map(|c| match c {
            Cmd::StoreAdminWebLinks { links, .. } => {
                Some(links.into_iter().map(|l| (l.prefix, l.url)).collect())
            }
            _ => None,
        })
        .collect()
}

fn commit_admin(w: &mut SettingsWindow, id: u64, prefix: &str, url: &str) {
    w.send(Ev::WebLinkEdited {
        server: SRV.into(),
        scope: WebLinkScope::Admin,
        id,
        prefix: prefix.into(),
        url: url.into(),
    });
}

fn answer_store(w: &mut SettingsWindow, result: Result<(), WebLinksFailure>) {
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: WebLinkScope::Admin,
        result,
    });
}

fn pairs(links: &[(&str, &str)]) -> Vec<(String, String)> {
    links
        .iter()
        .map(|(p, u)| (p.to_string(), u.to_string()))
        .collect()
}

fn refusal() -> Result<(), WebLinksFailure> {
    Err(WebLinksFailure::Rejected(vec![]))
}

#[test]
fn a_refused_wizard_link_leaves_no_prefix_twice() {
    let (mut w, [a, media]) = storing_the_wizards_link();
    commit_admin(&mut w, media, "/c", "https://files.test/media");
    commit_admin(&mut w, a, "/srv/media", "https://a.test");
    answer_store(&mut w, refusal());
    assert_eq!(
        admin_stores(&mut w),
        [pairs(&[
            ("/srv/media", "https://a.test"),
            ("/c", "https://files.test/media")
        ])]
    );
}

#[test]
fn a_url_committed_in_the_row_the_wizard_took_is_sent_after_the_refusal() {
    let (mut w, [_, media]) = storing_the_wizards_link();
    commit_admin(&mut w, media, "/srv/media", "https://mine.test");
    answer_store(&mut w, refusal());
    assert_eq!(
        admin_stores(&mut w),
        [pairs(&[
            ("/a", "https://a.test"),
            ("/srv/media", "https://mine.test")
        ])]
    );
}

#[test]
fn a_wizard_store_that_gets_no_answer_leaves_the_server_unknown() {
    let (mut w, [_, media]) = storing_the_wizards_link();
    answer_store(&mut w, Err(WebLinksFailure::Failed));
    let list = w.view().web_links.unwrap().servers[0].admin.clone();
    assert!(list.error.is_some());
    // the Server may hold the wizard's link: the old one is a change to send
    commit_admin(&mut w, media, "/srv/media", "https://old.test");
    assert_eq!(
        admin_stores(&mut w),
        [pairs(&[
            ("/a", "https://a.test"),
            ("/srv/media", "https://old.test")
        ])]
    );
}

#[test]
fn an_unanswered_wizard_link_that_arrived_is_taken_from_the_server() {
    let (mut w, _) = storing_the_wizards_link();
    answer_store(&mut w, Err(WebLinksFailure::Failed));
    links_loaded(
        &mut w,
        &[
            ("/a", "https://a.test"),
            ("/srv/media", "https://files.test/media"),
        ],
    );
    let rows = w.view().web_links.unwrap().servers[0].admin.rows.clone();
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].url, "https://files.test/media");
    w.send(Ev::FooterPressed);
    assert_eq!(admin_stores(&mut w), Vec::<Vec<(String, String)>>::new());
}

#[test]
fn an_unanswered_wizard_link_is_not_doubled_by_a_row_moved_meanwhile() {
    let (mut w, [_, media]) = storing_the_wizards_link();
    commit_admin(&mut w, media, "/c", "https://files.test/media");
    answer_store(&mut w, Err(WebLinksFailure::Failed));
    links_loaded(
        &mut w,
        &[
            ("/a", "https://a.test"),
            ("/srv/media", "https://files.test/media"),
        ],
    );
    let rows = w.view().web_links.unwrap().servers[0].admin.rows.clone();
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert_eq!(rows[1].prefix, "/c");
}
