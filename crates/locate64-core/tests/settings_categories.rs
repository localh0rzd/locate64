//! The Settings categories: which ones each viewer and platform gets, which
//! sections sit in them, and how one is chosen.

use locate64_core::settings_window::{
    Platform, SettingsCategory as Cat, SettingsSection as Section, SettingsWindow,
    SettingsWindowEvent as Ev, ViewState, Viewer,
};

fn web(viewer: Viewer, admin: bool) -> SettingsWindow {
    SettingsWindow::new(
        "",
        Platform {
            web: true,
            remap_in_web_storage: true,
            viewer,
            admin_servers: if admin {
                vec!["https://srv".into()]
            } else {
                vec![]
            },
            ..Platform::default()
        },
    )
    .unwrap()
}

fn native(admin_servers: &[&str]) -> SettingsWindow {
    SettingsWindow::new(
        "",
        Platform {
            native_thumbnails: true,
            admin_servers: admin_servers.iter().map(|s| s.to_string()).collect(),
            ..Platform::default()
        },
    )
    .unwrap()
}

fn kinds(view: &ViewState) -> Vec<Cat> {
    view.categories.iter().map(|c| c.category).collect()
}

#[test]
fn the_web_admin_gets_five_categories() {
    assert_eq!(
        kinds(&web(Viewer::User, true).view()),
        [
            Cat::General,
            Cat::IndexedFolders,
            Cat::WebLinks,
            Cat::Account,
            Cat::Server
        ]
    );
}

#[test]
fn the_web_user_gets_what_you_can_search_instead_of_folders_and_server() {
    assert_eq!(
        kinds(&web(Viewer::User, false).view()),
        [
            Cat::General,
            Cat::WhatYouCanSearch,
            Cat::WebLinks,
            Cat::Account
        ]
    );
}

#[test]
fn the_web_guest_gets_sign_in_first() {
    assert_eq!(
        kinds(&web(Viewer::Guest, false).view()),
        [Cat::SignIn, Cat::General, Cat::WhatYouCanSearch]
    );
}

#[test]
fn a_guest_never_gets_server_even_when_told_it_administers_one() {
    assert_eq!(
        kinds(&web(Viewer::Guest, true).view()),
        [Cat::SignIn, Cat::General, Cat::WhatYouCanSearch]
    );
}

#[test]
fn native_lists_the_local_categories_and_one_server_per_administered_server() {
    assert_eq!(
        kinds(&native(&[]).view()),
        [
            Cat::General,
            Cat::IndexedFolders,
            Cat::WebLinks,
            Cat::Account
        ]
    );
    let view = native(&["https://a", "https://b"]).view();
    assert_eq!(
        kinds(&view),
        [
            Cat::General,
            Cat::IndexedFolders,
            Cat::WebLinks,
            Cat::Account,
            Cat::Server,
            Cat::Server
        ]
    );
    let servers: Vec<_> = view
        .categories
        .iter()
        .filter(|c| c.category == Cat::Server)
        .map(|c| c.server.as_deref())
        .collect();
    assert_eq!(servers, [Some("https://a"), Some("https://b")]);
}

#[test]
fn sections_sit_in_the_categories_of_the_spec_table() {
    let view = web(Viewer::User, true).view();
    let sections = |c: Cat| {
        view.categories
            .iter()
            .find(|x| x.category == c)
            .unwrap()
            .sections
            .clone()
    };
    assert_eq!(
        sections(Cat::General),
        [Section::Appearance, Section::History]
    );
    assert_eq!(sections(Cat::IndexedFolders), [Section::ServerDatabases]);
    assert_eq!(sections(Cat::WebLinks), [Section::Remap]);
    assert_eq!(
        sections(Cat::Account),
        [Section::ApiTokens, Section::SavedSearches]
    );
    assert_eq!(sections(Cat::Server), [Section::Admin]);

    let view = native(&[]).view();
    let sections = |c: Cat| {
        view.categories
            .iter()
            .find(|x| x.category == c)
            .unwrap()
            .sections
            .clone()
    };
    assert_eq!(
        sections(Cat::General),
        [Section::Appearance, Section::History, Section::Thumbnails]
    );
    assert_eq!(
        sections(Cat::IndexedFolders),
        [Section::Databases, Section::Schedule]
    );
    assert_eq!(sections(Cat::Account), [Section::Servers]);
}

#[test]
fn search_locally_is_a_general_section_while_on() {
    let w = SettingsWindow::new(
        "",
        Platform {
            web: true,
            local_search: true,
            ..Platform::default()
        },
    )
    .unwrap();
    let general = &w.view().categories[0];
    assert_eq!(general.category, Cat::General);
    assert!(general.sections.contains(&Section::SearchLocally));
}

#[test]
fn no_section_is_reachable_from_two_categories() {
    for w in [
        web(Viewer::User, true),
        web(Viewer::User, false),
        web(Viewer::Guest, false),
        native(&["https://a"]),
        native(&["https://a", "https://b"]),
    ] {
        let view = w.view();
        let mut seen = std::collections::HashSet::new();
        // the same Server category repeated per Server shows the same section
        let mut once = Vec::new();
        for c in &view.categories {
            for s in &c.sections {
                if c.category == Cat::Server && once.contains(s) {
                    continue;
                }
                once.push(*s);
                assert!(seen.insert(format!("{s:?}")), "{s:?} in two categories");
            }
        }
        let mut flat = view.sections.clone();
        flat.dedup();
        assert_eq!(flat.len(), view.sections.len(), "no repeats in `sections`");
        assert_eq!(
            seen.len(),
            view.sections.len(),
            "every shown section is in a category"
        );
    }
}

#[test]
fn every_category_has_a_label_and_a_note_id() {
    for c in web(Viewer::User, true).view().categories {
        let stem = match c.category {
            Cat::General => "general",
            Cat::IndexedFolders => "indexed-folders",
            Cat::WebLinks => "web-links",
            Cat::Account => "account",
            Cat::Server => "server",
            other => panic!("{other:?}"),
        };
        assert_eq!(c.label.id, format!("settings-category-{stem}"));
        assert_eq!(c.note.id, format!("settings-category-{stem}-note"));
    }
    let guest = web(Viewer::Guest, false).view().categories;
    assert_eq!(guest[0].label.id, "settings-category-sign-in");
    assert_eq!(guest[2].label.id, "settings-category-what-guests-see");
    let user = web(Viewer::User, false).view().categories;
    assert_eq!(user[1].label.id, "settings-category-what-you-can-search");
}

#[test]
fn the_first_category_is_open_until_one_is_chosen() {
    let mut w = web(Viewer::User, true);
    assert_eq!(w.view().category, Cat::General);
    w.send(Ev::CategoryChosen(Cat::Account));
    assert_eq!(w.view().category, Cat::Account);
}

#[test]
fn opening_with_a_category_selects_it_and_none_keeps_the_first() {
    let mut w = web(Viewer::User, false);
    w.send(Ev::SettingsOpened {
        category: Some(Cat::WebLinks),
    });
    assert_eq!(w.view().category, Cat::WebLinks);
    w.send(Ev::SettingsOpened { category: None });
    assert_eq!(w.view().category, Cat::General);
}

#[test]
fn a_missing_category_opens_the_first() {
    let mut w = web(Viewer::User, false);
    w.send(Ev::SettingsOpened {
        category: Some(Cat::Server),
    });
    assert_eq!(w.view().category, Cat::General);
    let mut g = web(Viewer::Guest, false);
    g.send(Ev::CategoryChosen(Cat::Account));
    assert_eq!(g.view().category, Cat::SignIn);
}

#[test]
fn a_native_server_category_is_chosen_by_server() {
    let mut w = native(&["https://a", "https://b"]);
    w.send(Ev::ServerCategoryChosen {
        server: "https://b".into(),
    });
    let view = w.view();
    assert_eq!(view.category, Cat::Server);
    assert_eq!(view.category_server.as_deref(), Some("https://b"));
}

#[test]
fn the_guests_remap_rules_live_in_general() {
    let view = web(Viewer::Guest, false).view();
    let general = view
        .categories
        .iter()
        .find(|c| c.category == Cat::General)
        .unwrap();
    assert_eq!(
        general.sections,
        [Section::Appearance, Section::History, Section::Remap]
    );
    assert_eq!(general.note.id, "settings-category-general-guest-note");
    assert_eq!(general.label.id, "settings-category-general");
}
