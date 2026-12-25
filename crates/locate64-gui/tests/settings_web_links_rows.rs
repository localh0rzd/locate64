//! The Web links section as flat lines, and the model events their controls
//! stand for.

use locate64_core::TokenStorage;
use locate64_core::settings_window::{
    Platform, ServerConfigPart, SettingsCategory, SettingsWindow, SettingsWindowCommand as Cmd,
    SettingsWindowEvent as Ev, WebLinkField, WebLinkFieldError, WebLinkProblem, WebLinkScope,
    WebLinkText, WebLinksFailure,
};
use locate64_gui::settings_prompt::web_link_removal;
use locate64_gui::settings_web_links_rows::{
    RowKeys, WebLinkAct, WebLinkKind, WebLinkLine, WebLinkRef, empty_note, event, lines,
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
            WebLinkKind::Status,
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
    // an add form only on the list that can be edited
    let forms: Vec<_> = shown(&w)
        .into_iter()
        .filter(|(_, l)| l.kind == WebLinkKind::AddForm)
        .map(|(r, _)| r.scope)
        .collect();
    assert_eq!(forms, [Some(WebLinkScope::Own)]);
}

#[test]
fn the_admin_edits_the_admins_list_too() {
    let w = opened(true);
    assert!(of_kind(&w, WebLinkKind::Row, 0).1.editable);
    let forms = shown(&w)
        .into_iter()
        .filter(|(_, l)| l.kind == WebLinkKind::AddForm)
        .count();
    assert_eq!(forms, 2);
}

fn typed(prefix: &str, url: &str) -> WebLinkAct {
    WebLinkAct::Typed {
        prefix: prefix.into(),
        url: url.into(),
    }
}

fn commit(prefix: &str, url: &str) -> WebLinkAct {
    WebLinkAct::Commit {
        prefix: prefix.into(),
        url: url.into(),
    }
}

/// The row's URL is left with `url` in it.
fn committed(w: &mut SettingsWindow, url: &str) {
    let row = of_kind(w, WebLinkKind::Row, 1);
    w.send(event(&row, commit("/srv/me", url)).unwrap());
}

fn stored(w: &mut SettingsWindow, result: Result<(), WebLinksFailure>) {
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: WebLinkScope::Own,
        result,
    });
}

fn own_store(links: &[(&str, &str)]) -> Cmd {
    Cmd::StoreOwnWebLinks {
        server: SRV.into(),
        storage: TokenStorage::File,
        pin: None,
        links: links.iter().map(|(p, u)| link(p, u)).collect(),
    }
}

#[test]
fn typing_in_a_row_reaches_the_model_and_leaving_it_stores_the_list() {
    let mut w = opened(false);
    let row = of_kind(&w, WebLinkKind::Row, 1);
    assert_eq!(event(&row, typed("/srv/me", "https://me.example/")), None);
    let edit = event(&row, typed("/srv/me", "https://new.example/")).unwrap();
    w.send(edit);
    assert!(w.drain_commands().is_empty());
    assert_eq!(
        of_kind(&w, WebLinkKind::Row, 1).1.url,
        "https://new.example/"
    );
    committed(&mut w, "https://new.example/");
    assert_eq!(
        w.drain_commands(),
        [own_store(&[("/srv/me", "https://new.example/")])]
    );
    assert!(of_kind(&w, WebLinkKind::Status, 0).1.saving);
    stored(&mut w, Ok(()));
    assert!(!of_kind(&w, WebLinkKind::Status, 0).1.saving);
}

#[test]
fn a_row_with_a_wrong_field_is_marked_and_not_sent() {
    let mut w = opened(false);
    committed(&mut w, "ftp://x/");
    let row = of_kind(&w, WebLinkKind::Row, 1);
    assert!(!row.1.url_error.is_empty());
    assert!(row.1.prefix_error.is_empty());
    assert!(w.drain_commands().is_empty());
}

#[test]
fn the_add_form_shows_what_the_model_holds_and_adds_it() {
    let mut w = opened(false);
    let form = of_kind(&w, WebLinkKind::AddForm, 0);
    // an empty form adds nothing
    let add = |prefix: &str, url: &str| WebLinkAct::Add {
        prefix: prefix.into(),
        url: url.into(),
    };
    assert_eq!(event(&form, add("", "")), None);
    let typing = WebLinkAct::NewTyped {
        prefix: "/docs".into(),
        url: String::new(),
    };
    w.send(event(&form, typing).unwrap());
    assert_eq!(of_kind(&w, WebLinkKind::AddForm, 0).1.prefix, "/docs");
    w.send(event(&form, add("/docs", "https://docs.example/")).unwrap());
    assert_eq!(of_kind(&w, WebLinkKind::AddForm, 0).1.prefix, "");
    assert_eq!(
        w.drain_commands(),
        [own_store(&[
            ("/srv/me", "https://me.example/"),
            ("/docs", "https://docs.example/")
        ])]
    );
}

#[test]
fn remove_asks_and_the_answer_decides() {
    let mut w = opened(false);
    let remove = event(&of_kind(&w, WebLinkKind::Row, 1), WebLinkAct::Remove).unwrap();
    w.send(remove);
    assert!(w.drain_commands().is_empty());
    let asked = web_link_removal(&w.view(), SRV, WebLinkScope::Own).cloned();
    assert_eq!(
        Some(asked.unwrap().id),
        of_kind(&w, WebLinkKind::Row, 1).0.id
    );
}

#[test]
fn the_servers_field_errors_show_beside_their_row_and_a_failed_store_says_so() {
    let mut w = opened(false);
    committed(&mut w, "https://b.example/");
    w.drain_commands();
    stored(
        &mut w,
        Err(WebLinksFailure::Rejected(vec![WebLinkFieldError {
            index: 0,
            field: WebLinkField::Url,
            problem: WebLinkProblem::InvalidUrl,
        }])),
    );
    assert!(!of_kind(&w, WebLinkKind::Row, 1).1.url_error.is_empty());
    let mut w = opened(false);
    committed(&mut w, "https://b.example/");
    w.drain_commands();
    stored(&mut w, Err(WebLinksFailure::Failed));
    assert!(!of_kind(&w, WebLinkKind::Status, 0).1.note.is_empty());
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

/// The window updates its lines in place: a line that came and went with a
/// store would hand the focused field of a later line to another row.
#[test]
fn a_store_on_its_way_moves_no_line() {
    let mut w = opened(true);
    let before = kinds(&w);
    let row = of_kind(&w, WebLinkKind::Row, 0);
    w.send(event(&row, commit("/srv", "https://other.example/")).unwrap());
    assert_eq!(kinds(&w), before);
    w.send(Ev::WebLinksStored {
        server: SRV.into(),
        scope: WebLinkScope::Admin,
        result: Err(WebLinksFailure::Failed),
    });
    assert_eq!(kinds(&w), before);
}

#[test]
fn a_lines_control_names_its_row_after_the_lists_were_read_anew() {
    let mut w = opened(true);
    let row = of_kind(&w, WebLinkKind::Row, 0);
    // someone else put a link before it
    w.send(Ev::ServerConfigChanged {
        server: SRV.into(),
        part: ServerConfigPart::WebLinks,
        database: None,
    });
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: vec![
            link("/new", "https://new.example/"),
            link("/srv", "https://files.example/"),
        ],
        own: vec![link("/srv/me", "https://me.example/")],
    });
    assert_eq!(of_kind(&w, WebLinkKind::Row, 1).0, row.0);
    w.send(event(&row, commit("/srv", "https://mine.example/")).unwrap());
    let rows: Vec<String> = shown(&w)
        .into_iter()
        .filter(|(_, l)| l.kind == WebLinkKind::Row)
        .map(|(_, l)| l.url)
        .collect();
    assert_eq!(
        rows,
        [
            "https://new.example/",
            "https://mine.example/",
            "https://me.example/"
        ]
    );
}

#[test]
fn a_rows_number_finds_its_line_wherever_the_row_moved() {
    let mut w = opened(true);
    let mut keys = RowKeys::default();
    let before = shown(&w);
    let row = of_kind(&w, WebLinkKind::Row, 0).0;
    let key = keys.key(&row);
    assert_eq!(keys.key(&row), key, "a row keeps its number");
    assert_eq!(keys.row(&before, key).unwrap().0, row);
    w.send(Ev::ServerConfigChanged {
        server: SRV.into(),
        part: ServerConfigPart::WebLinks,
        database: None,
    });
    w.send(Ev::WebLinksLoaded {
        server: SRV.into(),
        admin: vec![
            link("/new", "https://new.example/"),
            link("/srv", "https://files.example/"),
        ],
        own: vec![link("/srv/me", "https://me.example/")],
    });
    let after = shown(&w);
    assert_eq!(
        keys.row(&after, key).unwrap().1.url,
        "https://files.example/"
    );
    // the same id in the other list is another row
    let own = after
        .iter()
        .find(|(r, l)| l.kind == WebLinkKind::Row && r.scope == Some(WebLinkScope::Own))
        .unwrap();
    assert_ne!(keys.key(&own.0), key);
    assert!(keys.row(&after, -1).is_none());
}
