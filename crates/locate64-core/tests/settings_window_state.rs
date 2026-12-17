//! The Settings category in the Window state: `window_state` follows the open
//! category, and a page loaded on `/settings` restores it from the fragment.

use locate64_core::settings_window::{
    Platform, SettingsCategory as Cat, SettingsWindow, SettingsWindowEvent as Ev, Viewer,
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

fn restored(fragment: &str) -> Ev {
    Ev::WindowStateRestored {
        state: fragment.into(),
    }
}

#[test]
fn the_window_state_is_empty_until_the_dialog_opens() {
    assert_eq!(web(Viewer::User, true).view().window_state, "");
}

#[test]
fn the_window_state_names_the_open_category() {
    let mut w = web(Viewer::User, true);
    w.send(Ev::SettingsOpened { category: None });
    assert_eq!(w.view().window_state, "cat=general");
    w.send(Ev::CategoryChosen(Cat::WebLinks));
    assert_eq!(w.view().window_state, "cat=web-links");
    w.send(Ev::SettingsOpened {
        category: Some(Cat::Server),
    });
    assert_eq!(w.view().window_state, "cat=server");
}

#[test]
fn the_window_state_is_empty_again_once_the_dialog_closes() {
    let mut w = web(Viewer::User, true);
    w.send(Ev::CategoryChosen(Cat::Account));
    w.send(Ev::SettingsClosed);
    assert_eq!(w.view().window_state, "");
    w.send(Ev::SettingsOpened { category: None });
    assert_eq!(w.view().window_state, "cat=general");
}

#[test]
fn a_restored_fragment_opens_its_category() {
    let mut w = web(Viewer::User, true);
    w.send(restored("cat=web-links"));
    let view = w.view();
    assert_eq!(view.category, Cat::WebLinks);
    assert_eq!(view.window_state, "cat=web-links");
}

#[test]
fn keys_other_than_cat_are_ignored_when_restoring() {
    let mut w = web(Viewer::User, true);
    w.send(restored(
        "q=abc&view=list&cat=account&hit=db%3A%2Fa&viewer=1&x=1",
    ));
    assert_eq!(w.view().category, Cat::Account);
}

#[test]
fn a_fragment_without_a_category_opens_the_first() {
    let mut w = web(Viewer::User, true);
    w.send(restored("q=abc"));
    let view = w.view();
    assert_eq!(view.category, Cat::General);
    assert_eq!(view.window_state, "cat=general");
}

#[test]
fn a_category_the_viewer_does_not_have_opens_the_first() {
    // a User has no Server category
    let mut w = web(Viewer::User, false);
    w.send(restored("cat=server"));
    let view = w.view();
    assert_eq!(view.category, Cat::General);
    assert_eq!(view.window_state, "cat=general");
    // nor has the Guest an Account one; the Guest's first is Sign in
    let mut g = web(Viewer::Guest, false);
    g.send(restored("cat=account"));
    let view = g.view();
    assert_eq!(view.category, Cat::SignIn);
    assert_eq!(view.window_state, "cat=sign-in");
}

#[test]
fn an_unreadable_category_opens_the_first() {
    let mut w = web(Viewer::User, true);
    w.send(restored("cat=nonsense"));
    assert_eq!(w.view().category, Cat::General);
}
