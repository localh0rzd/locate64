//! The Web links section as flat lines, and the model events their controls
//! stand for.

use locate64_core::TokenStorage;
use locate64_core::settings_window::{
    Platform, SettingsCategory, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev, WebLinkField, WebLinkFieldError, WebLinkProblem, WebLinkScope,
    WebLinkText, WebLinksFailure,
};
use locate64_gui::settings_web_links_rows::{
    WebLinkAct, WebLinkKind, WebLinkLine, WebLinkRef, empty_note, event, lines,
};

const SRV: &str = "http://srv.test";
const DOC: &str =
    "[servers.\"http://srv.test\"]\nusername = \"ann\"\ntoken_id = 7\ntoken_storage = \"file\"\n";

fn link(prefix: &str, url: &str) -> WebLinkText {
    WebLinkText::new(prefix, url)
}

fn window(admin: bool) -> SettingsWindow {
    let mut w = SettingsWindow::new(
        DOC,
        Platform {
            admin_servers: if admin { vec![SRV.into()] } else { vec![] },
            ..Platform::default()
        },
    )
    .unwrap();
    w.send(Ev::Opened);
    w.drain_commands();
    w
}

fn opened(admin: bool) -> SettingsWindow {
    let mut w = window(admin);
    w.send(Ev::CategoryChosen(SettingsCategory::WebLinks));
    assert!(w.drain_commands().contains(&Cmd::LoadWebLinks {
        server: SRV.into(),
        storage: TokenStorage::File,
        pin: None,
    }));
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: vec![link("/srv", "https://files.example/")],
        own: vec![link("/srv/me", "https://me.example/")],
    });
    w.drain_commands();
    w
}

fn shown(w: &SettingsWindow) -> Vec<(WebLinkRef, WebLinkLine)> {
    lines(&w.view())
}

fn kinds(w: &SettingsWindow) -> Vec<WebLinkKind> {
    shown(w).iter().map(|(_, l)| l.kind).collect()
}

fn of_kind(w: &SettingsWindow, kind: WebLinkKind, nth: usize) -> (WebLinkRef, WebLinkLine) {
    shown(w)
        .into_iter()
        .filter(|(_, l)| l.kind == kind)
        .nth(nth)
        .unwrap()
}

#[test]
fn there_are_no_lines_until_its_category_is_open() {
    let w = window(false);
    assert!(kinds(&w).is_empty());
}

#[test]
fn the_guest_has_no_web_links() {
    let w = SettingsWindow::new(
        "[servers.\"http://srv.test\"]\nguest = true\ntoken_storage = \"file\"\n",
        Platform::default(),
    )
    .unwrap();
    assert!(shown(&w).is_empty());
}

#[test]
fn choosing_the_category_shows_loading_then_the_lists() {
    let mut w = window(false);
    w.send(Ev::CategoryChosen(SettingsCategory::WebLinks));
    assert_eq!(kinds(&w), [WebLinkKind::Server, WebLinkKind::Loading]);
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: vec![link("/srv", "https://files.example/")],
        own: vec![],
    });
    assert_eq!(
        kinds(&w),
        [
            WebLinkKind::Server,
            WebLinkKind::Heading,
            WebLinkKind::Row,
            WebLinkKind::Heading,
            WebLinkKind::AddForm,
            WebLinkKind::Tools,
            WebLinkKind::TestPath,
        ]
    );
}

#[test]
fn a_failed_load_shows_why_and_retry_asks_again() {
    let mut w = window(false);
    w.send(Ev::CategoryChosen(SettingsCategory::WebLinks));
    w.drain_commands();
    w.send(Ev::WebLinksLoadFailed { server: SRV.into() });
    assert_eq!(kinds(&w), [WebLinkKind::Server, WebLinkKind::LoadError]);
    let error = of_kind(&w, WebLinkKind::LoadError, 0);
    assert!(!error.1.note.is_empty());
    let retry = event(&error, WebLinkAct::Retry).unwrap();
    w.send(retry);
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::LoadWebLinks {
            server: SRV.into(),
            storage: TokenStorage::File,
            pin: None,
        }]
    );
}

#[test]
fn a_user_sees_the_admins_list_read_only_and_edits_their_own() {
    let w = opened(false);
    let admin_row = of_kind(&w, WebLinkKind::Row, 0);
    assert_eq!(admin_row.0.scope, Some(WebLinkScope::Admin));
    assert_eq!(admin_row.1.prefix, "/srv");
    assert_eq!(admin_row.1.url, "https://files.example/");
    assert!(!admin_row.1.editable);
    let own_row = of_kind(&w, WebLinkKind::Row, 1);
    assert_eq!(own_row.0.scope, Some(WebLinkScope::Own));
    assert!(own_row.1.editable);
    // an add form and Save only on the list that can be edited
    let forms: Vec<_> = shown(&w)
        .into_iter()
        .filter(|(_, l)| matches!(l.kind, WebLinkKind::AddForm | WebLinkKind::Tools))
        .map(|(r, _)| r.scope)
        .collect();
    assert_eq!(forms, [Some(WebLinkScope::Own), Some(WebLinkScope::Own)]);
}

#[test]
fn the_admin_edits_the_admins_list_too() {
    let w = opened(true);
    assert!(of_kind(&w, WebLinkKind::Row, 0).1.editable);
    let forms = shown(&w)
        .into_iter()
        .filter(|(_, l)| l.kind == WebLinkKind::Tools)
        .count();
    assert_eq!(forms, 2);
}

#[test]
fn typing_in_a_row_edits_it_in_the_model_and_an_unchanged_text_sends_nothing() {
    let mut w = opened(false);
    let row = of_kind(&w, WebLinkKind::Row, 1);
    assert_eq!(
        event(&row, WebLinkAct::PrefixEdited("/srv/me".into())),
        None
    );
    assert_eq!(
        event(&row, WebLinkAct::UrlEdited("https://me.example/".into())),
        None
    );
    let edit = event(&row, WebLinkAct::UrlEdited("https://new.example/".into())).unwrap();
    assert_eq!(
        edit,
        Ev::WebLinkEdited {
            server: SRV.into(),
            scope: WebLinkScope::Own,
            index: 0,
            prefix: "/srv/me".into(),
            url: "https://new.example/".into(),
        }
    );
    w.send(edit);
    let row = of_kind(&w, WebLinkKind::Row, 1);
    assert_eq!(row.1.url, "https://new.example/");
    let edit = event(&row, WebLinkAct::PrefixEdited("/srv/other".into())).unwrap();
    w.send(edit);
    let row = of_kind(&w, WebLinkKind::Row, 1);
    assert_eq!(
        (row.1.prefix.as_str(), row.1.url.as_str()),
        ("/srv/other", "https://new.example/")
    );
}

#[test]
fn a_row_with_a_wrong_field_is_marked_and_blocks_save() {
    let mut w = opened(false);
    let row = of_kind(&w, WebLinkKind::Row, 1);
    w.send(event(&row, WebLinkAct::UrlEdited("ftp://x/".into())).unwrap());
    let row = of_kind(&w, WebLinkKind::Row, 1);
    assert!(!row.1.url_error.is_empty());
    assert!(row.1.prefix_error.is_empty());
    assert!(!of_kind(&w, WebLinkKind::Tools, 0).1.can_save);
}

#[test]
fn add_remove_and_save_make_the_matching_events_and_commands() {
    let mut w = opened(false);
    let form = of_kind(&w, WebLinkKind::AddForm, 0);
    // an empty form adds nothing
    assert_eq!(
        event(
            &form,
            WebLinkAct::Add {
                prefix: String::new(),
                url: String::new()
            }
        ),
        None
    );
    w.send(
        event(
            &form,
            WebLinkAct::Add {
                prefix: "/docs".into(),
                url: "https://docs.example/".into(),
            },
        )
        .unwrap(),
    );
    assert_eq!(
        shown(&w)
            .iter()
            .filter(|(_, l)| l.kind == WebLinkKind::Row)
            .count(),
        3
    );
    let remove = event(&of_kind(&w, WebLinkKind::Row, 1), WebLinkAct::Remove).unwrap();
    w.send(remove);
    let save_line = of_kind(&w, WebLinkKind::Tools, 0);
    assert!(save_line.1.can_save);
    w.send(event(&save_line, WebLinkAct::Save).unwrap());
    assert_eq!(
        w.drain_commands(),
        vec![Cmd::StoreOwnWebLinks {
            server: SRV.into(),
            storage: TokenStorage::File,
            pin: None,
            links: vec![link("/docs", "https://docs.example/")],
        }]
    );
    assert!(of_kind(&w, WebLinkKind::Tools, 0).1.saving);
}

#[test]
fn the_servers_field_errors_show_beside_their_row_and_a_failed_store_says_so() {
    let mut w = opened(false);
    let save = of_kind(&w, WebLinkKind::Row, 1);
    w.send(event(&save, WebLinkAct::UrlEdited("https://b.example/".into())).unwrap());
    let tools = of_kind(&w, WebLinkKind::Tools, 0);
    w.send(event(&tools, WebLinkAct::Save).unwrap());
    w.drain_commands();
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: WebLinkScope::Own,
        result: Err(WebLinksFailure::Rejected(vec![WebLinkFieldError {
            index: 0,
            field: WebLinkField::Url,
            problem: WebLinkProblem::InvalidUrl,
        }])),
    });
    assert!(!of_kind(&w, WebLinkKind::Row, 1).1.url_error.is_empty());
    let mut w = opened(false);
    let row = of_kind(&w, WebLinkKind::Row, 1);
    w.send(event(&row, WebLinkAct::UrlEdited("https://b.example/".into())).unwrap());
    let tools = of_kind(&w, WebLinkKind::Tools, 0);
    w.send(event(&tools, WebLinkAct::Save).unwrap());
    w.drain_commands();
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: WebLinkScope::Own,
        result: Err(WebLinksFailure::Failed),
    });
    assert!(!of_kind(&w, WebLinkKind::Tools, 0).1.note.is_empty());
}

#[test]
fn try_a_path_shows_the_address_and_the_rule_that_matched() {
    let mut w = opened(false);
    let test = of_kind(&w, WebLinkKind::TestPath, 0);
    assert_eq!(event(&test, WebLinkAct::TestEdited(String::new())), None);
    w.send(event(&test, WebLinkAct::TestEdited("/srv/me/a.txt".into())).unwrap());
    let result = of_kind(&w, WebLinkKind::TestResult, 0);
    assert_eq!(result.1.text, "https://me.example/a.txt");
    assert!(result.1.note.contains("your own"), "{}", result.1.note);
    assert!(result.1.note.contains("/srv/me"), "{}", result.1.note);
    let rows: Vec<bool> = shown(&w)
        .iter()
        .filter(|(_, l)| l.kind == WebLinkKind::Row)
        .map(|(_, l)| l.matched)
        .collect();
    assert_eq!(rows, [false, true]);
    // the shown path is what the model keeps
    assert_eq!(
        of_kind(&w, WebLinkKind::TestPath, 0).1.text,
        "/srv/me/a.txt"
    );

    w.send(Ev::WebLinkTestPathEdited {
        server: SRV.into(),
        path: "/elsewhere/a.txt".into(),
    });
    let result = of_kind(&w, WebLinkKind::TestResult, 0);
    assert_eq!(result.1.text, "No web link for this path");
    assert_eq!(result.1.note, "");
}

#[test]
fn add_a_web_link_for_me_adds_a_row_to_focus() {
    let mut w = window(false);
    w.send(Ev::OwnWebLinkRequested {
        server: SRV.into(),
        prefix: "/srv/media".into(),
    });
    w.drain_commands();
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: vec![],
        own: vec![],
    });
    let row = of_kind(&w, WebLinkKind::Row, 0);
    assert_eq!(row.1.prefix, "/srv/media");
    assert_eq!(row.1.url, "");
    assert!(row.1.focus_url);
}

#[test]
fn an_empty_page_says_what_web_links_are_for_and_what_is_missing() {
    // no Server at all
    let mut w = SettingsWindow::new("", Platform::default()).unwrap();
    w.send(Ev::CategoryChosen(SettingsCategory::WebLinks));
    assert!(shown(&w).is_empty());
    let note = empty_note(&w.view());
    assert!(note.contains("Add a Server under Account"), "{note}");
    assert!(note.contains("Add a Server"), "{note}");
    // only a guest: there is a Server, but no sign-in
    let mut w = SettingsWindow::new(
        "[servers.\"http://srv.test\"]\nguest = true\ntoken_storage = \"file\"\n",
        Platform::default(),
    )
    .unwrap();
    w.send(Ev::CategoryChosen(SettingsCategory::WebLinks));
    let note = empty_note(&w.view());
    assert!(note.contains("sign in"), "{note}");
    // with lines, or on another page, there is no note
    assert_eq!(empty_note(&opened(false).view()), "");
    assert_eq!(empty_note(&window(false).view()), "");
}
