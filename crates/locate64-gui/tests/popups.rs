//! The repeated items of the main window's popups forward their event, then close the popup
//! (search-window/22). Runs the real `main.slint` on Slint's software renderer, without a display.

#[allow(dead_code, clippy::all, unused_qualifications)]
mod ui {
    slint::include_modules!();
}

use locate64_gui::rows;
use slint::platform::software_renderer::MinimalSoftwareWindow;
use slint::platform::{Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, LogicalPosition, ModelRc, PhysicalSize, SharedString, VecModel};
use std::cell::RefCell;
use std::rc::Rc;
use ui::{ActionData, MainWindow};

/// The height of the MenuBar, drawn inside the window: popup coordinates (`ctx-y`) are relative to
/// the content below it, pointer events to the window.
const MENU_BAR_HEIGHT: f32 = 44.0;

struct Headless;

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(MinimalSoftwareWindow::new(Default::default()))
    }

    /// Slint's timers read this: a test moves it with `advance`.
    fn duration_since_start(&self) -> std::time::Duration {
        std::time::Duration::from_millis(NOW_MS.get())
    }
}

thread_local! {
    static NOW_MS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Moves the window's time and runs the timers that fall due.
fn advance(ms: u64) {
    NOW_MS.set(NOW_MS.get() + ms);
    slint::platform::update_timers_and_animations();
}

fn main_window() -> MainWindow {
    // The platform is per thread; every test runs on its own thread.
    slint::platform::set_platform(Box::new(Headless)).unwrap();
    let ui = MainWindow::new().unwrap();
    ui.window().set_size(PhysicalSize::new(1200, 750));
    ui.show().unwrap();
    ui
}

fn click(ui: &MainWindow, x: f32, y: f32) {
    ui.window().dispatch_event(WindowEvent::PointerMoved {
        position: LogicalPosition::new(x, y),
    });
    press(ui, x, y);
    release(ui, x, y);
}

fn action(label: &str) -> ActionData {
    ActionData {
        label: SharedString::from(label),
        enabled: true,
        tooltip: SharedString::new(),
    }
}

fn type_text(ui: &MainWindow, text: &str) {
    for ch in text.chars() {
        let t = SharedString::from(ch.to_string());
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: t });
    }
}

/// Clicks every point of a grid over `x` and `y` until `done` says the click did its work.
fn scan(
    ui: &MainWindow,
    x: std::ops::Range<u32>,
    y: std::ops::Range<u32>,
    step: (usize, usize),
    mut done: impl FnMut(&MainWindow, (f32, f32)) -> bool,
) -> Option<(f32, f32)> {
    for py in y.step_by(step.1) {
        for px in x.clone().step_by(step.0) {
            let p = (px as f32, py as f32);
            if done(ui, p) {
                return Some(p);
            }
        }
    }
    None
}

mod context_menu {
    use super::*;

    fn menu(ui: &MainWindow, labels: &[&str]) {
        ui.set_context_actions(ModelRc::new(VecModel::from(
            labels.iter().map(|l| action(l)).collect::<Vec<_>>(),
        )));
        ui.set_ctx_x(100.0);
        ui.set_ctx_y(100.0);
        ui.invoke_show_context();
    }

    /// Items are 28px high inside 4px of padding: the second one spans y 132..160 in the popup, 176..204 in the window under the menu bar.
    fn click_second(ui: &MainWindow) {
        click(ui, 150.0, 146.0 + MENU_BAR_HEIGHT);
    }

    #[test]
    fn an_item_forwards_its_index_and_closes_the_menu() {
        let ui = main_window();
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let sink = chosen.clone();
        ui.on_context_action_invoked(move |i| sink.borrow_mut().push(i));
        menu(&ui, &["Open", "Copy path"]);
        click_second(&ui);
        assert_eq!(*chosen.borrow(), vec![1]);
        // Closed: the same place is no longer an item.
        click_second(&ui);
        assert_eq!(*chosen.borrow(), vec![1]);
    }

    #[test]
    fn an_event_that_replaces_the_items_still_closes_the_menu() {
        let ui = main_window();
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let sink = chosen.clone();
        let weak = ui.as_weak();
        ui.on_context_action_invoked(move |i| {
            sink.borrow_mut().push(i);
            let ui = weak.upgrade().unwrap();
            ui.set_context_actions(ModelRc::new(VecModel::from(vec![
                action("a"),
                action("b"),
                action("c"),
            ])));
        });
        menu(&ui, &["Open", "Copy path"]);
        click_second(&ui);
        click_second(&ui);
        assert_eq!(*chosen.borrow(), vec![1]);
    }

    #[test]
    fn an_event_that_closes_the_menu_itself_is_safe() {
        let ui = main_window();
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let sink = chosen.clone();
        let weak = ui.as_weak();
        ui.on_context_action_invoked(move |i| {
            sink.borrow_mut().push(i);
            weak.upgrade().unwrap().invoke_close_context();
        });
        menu(&ui, &["Open", "Copy path"]);
        click_second(&ui);
        click_second(&ui);
        assert_eq!(*chosen.borrow(), vec![1]);
    }

    /// The first action opens the menu again at x 600 (once, so the second click is not endless).
    fn reopening_menu(ui: &MainWindow) -> Rc<RefCell<Vec<i32>>> {
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let sink = chosen.clone();
        let weak = ui.as_weak();
        ui.on_context_action_invoked(move |i| {
            sink.borrow_mut().push(i);
            if sink.borrow().len() == 1 {
                let ui = weak.upgrade().unwrap();
                ui.set_ctx_x(600.0);
                ui.invoke_show_context();
            }
        });
        chosen
    }

    #[test]
    fn an_event_that_opens_another_menu_leaves_it_open() {
        let ui = main_window();
        let chosen = reopening_menu(&ui);
        menu(&ui, &["Open", "Copy path"]);
        click_second(&ui);
        // The new menu (x 600, y 100) is up: the trailing close did not take it down.
        click(&ui, 650.0, 146.0 + MENU_BAR_HEIGHT);
        assert_eq!(*chosen.borrow(), vec![1, 1]);
    }

    #[test]
    fn an_event_that_opens_another_menu_closes_the_old_one() {
        let ui = main_window();
        let chosen = reopening_menu(&ui);
        menu(&ui, &["Open", "Copy path"]);
        click_second(&ui);
        click_second(&ui);
        assert_eq!(*chosen.borrow(), vec![1]);
    }
}

mod save_popup {
    use super::*;

    #[test]
    fn a_target_forwards_the_typed_name_and_index_then_closes_and_the_reopened_popup_starts_empty()
    {
        let ui = main_window();
        ui.set_can_save(true);
        ui.set_save_targets(ModelRc::new(VecModel::from(vec![
            SharedString::from("This computer"),
            SharedString::from("Server"),
        ])));
        let saved = Rc::new(RefCell::new(Vec::new()));
        let sink = saved.clone();
        ui.on_save_requested(move |name, j| sink.borrow_mut().push((name.to_string(), j)));
        // The star button is the one click that opens the popup.
        let star = scan(&ui, 0..1200, 32..80, (20, 20), |ui, (x, y)| {
            click(ui, x, y);
            ui.get_editing_save_name()
        })
        .expect("a button opens the save popup");
        // Hunt for the name field (click it, type), whose second target lies 60px below its middle:
        // the popup has 8px of padding, a 15px label, 4px gaps, the 28px field, then 28px items.
        let hit = scan(
            &ui,
            (star.0 as u32).saturating_sub(260)..star.0 as u32 + 10,
            star.1 as u32..star.1 as u32 + 96,
            (12, 4),
            |ui, (x, y)| {
                // A click beside the popup closes it: open it again.
                if !ui.get_editing_save_name() {
                    click(ui, star.0, star.1);
                }
                click(ui, x, y);
                type_text(ui, "mine");
                click(ui, x, y + 60.0);
                saved.borrow().iter().any(|s| *s == ("mine".to_string(), 1))
            },
        );
        let (x, y) = hit.expect("the typed name and target were forwarded");
        assert!(!ui.get_editing_save_name(), "the popup is closed");
        // The reopened popup starts with an empty name (a new popup is built on every show).
        saved.borrow_mut().clear();
        click(&ui, star.0, star.1);
        click(&ui, x, y + 60.0);
        assert_eq!(*saved.borrow(), vec![(String::new(), 1)]);
        assert!(!ui.get_editing_save_name(), "the popup is closed");
    }
}

/// Finds a button by clicking a coarse grid, each click followed by clicks at `dy` below it, where
/// the popup's first items are. `done` says whether the item's event arrived. The click that opens
/// a popup can be anywhere inside its button, so the `dy`s step by less than an item's height.
fn open_and_pick(
    ui: &MainWindow,
    x: std::ops::Range<u32>,
    y: std::ops::Range<u32>,
    step: (usize, usize),
    pick: &[(f32, f32)],
    mut done: impl FnMut() -> bool,
) -> Option<((f32, f32), (f32, f32))> {
    let mut found = None;
    scan(ui, x, y, step, |ui, (px, py)| {
        for (dx, dy) in pick {
            click(ui, px, py);
            click(ui, px + dx, py + dy);
            if done() {
                found = Some(((px, py), (px + dx, py + dy)));
                return true;
            }
        }
        false
    });
    found
}

fn strings(names: &[&str]) -> ModelRc<SharedString> {
    ModelRc::new(VecModel::from(
        names
            .iter()
            .map(|n| SharedString::from(*n))
            .collect::<Vec<_>>(),
    ))
}

mod other_popups {
    use super::*;
    use ui::SidebarLineData;

    #[test]
    fn plus_filter_forwards_the_name() {
        let ui = main_window();
        ui.set_filter_menu(strings(&["size", "date"]));
        let added = Rc::new(RefCell::new(Vec::new()));
        let sink = added.clone();
        ui.on_filter_added(move |n| sink.borrow_mut().push(n.to_string()));
        // The 68x24 button; its popup starts 2px under it, with 4px of padding and 28px items.
        open_and_pick(&ui, 0..900, 40..240, (20, 12), &[(0.0, 34.0)], || {
            !added.borrow().is_empty()
        });
        assert_eq!(*added.borrow(), vec!["size".to_string()]);
    }

    #[test]
    fn the_user_menu_forwards_line_and_item() {
        let ui = main_window();
        let line = SidebarLineData {
            is_header: true,
            is_server: true,
            has_menu: true,
            menu_labels: strings(&["Sign out", "Open in browser"]),
            text: "Server".into(),
            ..Default::default()
        };
        ui.set_sidebar(ModelRc::new(VecModel::from(vec![line])));
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let sink = chosen.clone();
        ui.on_user_menu_chosen(move |i, j| sink.borrow_mut().push((i, j)));
        // The 24x24 button; item 1 spans 58..86px under its top.
        open_and_pick(&ui, 0..400, 40..200, (12, 12), &[(-60.0, 62.0)], || {
            !chosen.borrow().is_empty()
        });
        assert_eq!(*chosen.borrow(), vec![(0, 1)]);
    }

    #[test]
    fn column_plus_forwards_the_index() {
        let ui = main_window();
        ui.set_addable_columns(strings(&["Created", "Size"]));
        let added = Rc::new(RefCell::new(Vec::new()));
        let sink = added.clone();
        ui.on_column_added(move |i| sink.borrow_mut().push(i));
        let pick: Vec<_> = (2..8).map(|k| (-60.0, 10.0 * k as f32)).collect();
        open_and_pick(&ui, 800..1200, 40..200, (12, 8), &pick, || {
            !added.borrow().is_empty()
        });
        assert_eq!(*added.borrow(), vec![0]);
    }
}

fn pointer(ui: &MainWindow, event: fn(LogicalPosition) -> WindowEvent, x: f32, y: f32) {
    ui.window()
        .dispatch_event(event(LogicalPosition::new(x, y)));
}

fn press(ui: &MainWindow, x: f32, y: f32) {
    pointer(
        ui,
        |position| WindowEvent::PointerPressed {
            position,
            button: slint::platform::PointerEventButton::Left,
        },
        x,
        y,
    );
}

fn release(ui: &MainWindow, x: f32, y: f32) {
    pointer(
        ui,
        |position| WindowEvent::PointerReleased {
            position,
            button: slint::platform::PointerEventButton::Left,
        },
        x,
        y,
    );
}

fn texts(names: &[&str]) -> Vec<SharedString> {
    names.iter().map(|n| SharedString::from(*n)).collect()
}

/// What `present::render` sets on the window for the lists behind popups. It copies that
/// function's wiring (in-place models, the nested `menu_labels` kept) and must follow it; `tick` changes the
/// text of the sidebar lines, as Update progress does.
fn render(ui: &MainWindow, tick: u32) {
    let lines = SIDEBAR_LINES.get()(tick);
    ui.set_sidebar(rows::sync_model_keeping(
        &ui.get_sidebar(),
        lines,
        |old, new| new.menu_labels = rows::same_strings(&old.menu_labels, &new.menu_labels),
    ));
    ui.set_filter_menu(rows::sync_model(
        &ui.get_filter_menu(),
        texts(&["size", "date"]),
    ));
    ui.set_addable_columns(rows::sync_model(
        &ui.get_addable_columns(),
        texts(&["Created", "Size"]),
    ));
    ui.set_save_targets(rows::sync_model(
        &ui.get_save_targets(),
        texts(&["This computer", "Server"]),
    ));
    // Lists with no popup in them are replaced by new models, as before: that must not matter.
    ui.set_headers(ModelRc::new(VecModel::from(
        vec![ui::HeaderData::default()],
    )));
    ui.set_saved_lines(rows::sync_model(
        &ui.get_saved_lines(),
        vec![ui::SavedLineData::default()],
    ));
    ui.set_context_actions(rows::sync_model(
        &ui.get_context_actions(),
        vec![action("Open"), action("Copy path")],
    ));
}

thread_local! {
    /// What `render` builds the sidebar from; a test that needs other rows sets its own (each
    /// test has its own thread).
    static SIDEBAR_LINES: std::cell::Cell<fn(u32) -> Vec<ui::SidebarLineData>> =
        const { std::cell::Cell::new(sidebar_lines) };
}

fn sidebar_lines(tick: u32) -> Vec<ui::SidebarLineData> {
    use ui::SidebarLineData as L;
    vec![
        L {
            is_header: true,
            is_server: true,
            has_menu: true,
            menu_labels: strings(&["Sign out", "Open in browser"]),
            text: format!("Server {tick}").into(),
            ..Default::default()
        },
        L {
            is_header: true,
            has_update_all: true,
            can_update_all: true,
            text: format!("This computer {tick}").into(),
            ..Default::default()
        },
        L {
            source: "db".into(),
            has_row_menu: true,
            has_update_items: true,
            can_sync_now: true,
            can_start: true,
            can_stop: true,
            text: format!("Database {tick}").into(),
            ..Default::default()
        },
        L {
            source: "db2".into(),
            has_row_menu: true,
            has_update_items: true,
            can_sync_now: true,
            can_start: true,
            can_stop: true,
            text: format!("Second database {tick}").into(),
            ..Default::default()
        },
    ]
}

/// A popup's item must work when a render comes between opening the popup and the click, between
/// the press and the release, and when the render changes the text of a line.
fn survives_renders(
    ui: &MainWindow,
    open: &dyn Fn(),
    item: (f32, f32),
    fired: &dyn Fn() -> usize,
    reset: &dyn Fn(),
) {
    for (what, between_press, tick) in [
        ("unchanged lists, render before the click", false, 0),
        ("unchanged lists, render between press and release", true, 0),
        ("changed text, render before the click", false, 1),
        ("changed text, render between press and release", true, 1),
    ] {
        render(ui, 0);
        reset();
        open();
        press_item(ui, item, between_press, tick);
        assert_eq!(fired(), 1, "{what}");
    }
}

fn press_item(ui: &MainWindow, (x, y): (f32, f32), between_press: bool, tick: u32) {
    if between_press {
        press(ui, x, y);
        render(ui, tick);
        release(ui, x, y);
    } else {
        render(ui, tick);
        click(ui, x, y);
    }
}

mod across_renders {
    use super::*;

    fn recorded() -> Rc<RefCell<Vec<String>>> {
        Rc::new(RefCell::new(Vec::new()))
    }

    #[test]
    fn plus_filter() {
        let ui = main_window();
        render(&ui, 0);
        let seen = recorded();
        let sink = seen.clone();
        ui.on_filter_added(move |n| sink.borrow_mut().push(n.to_string()));
        let (p1, p2) = open_and_pick(&ui, 0..900, 40..240, (20, 12), &[(0.0, 34.0)], || {
            !seen.borrow().is_empty()
        })
        .expect("the button is found");
        survives_renders(
            &ui,
            &|| click(&ui, p1.0, p1.1),
            p2,
            &|| seen.borrow().len(),
            &|| seen.borrow_mut().clear(),
        );
    }

    #[test]
    fn column_plus() {
        let ui = main_window();
        render(&ui, 0);
        let seen = recorded();
        let sink = seen.clone();
        ui.on_column_added(move |i| sink.borrow_mut().push(i.to_string()));
        let pick: Vec<_> = (2..8).map(|k| (-60.0, 10.0 * k as f32)).collect();
        let (p1, p2) = open_and_pick(&ui, 800..1200, 40..200, (12, 8), &pick, || {
            !seen.borrow().is_empty()
        })
        .expect("the button is found");
        survives_renders(
            &ui,
            &|| click(&ui, p1.0, p1.1),
            p2,
            &|| seen.borrow().len(),
            &|| seen.borrow_mut().clear(),
        );
    }

    #[test]
    fn user_menu() {
        let ui = main_window();
        render(&ui, 0);
        let seen = recorded();
        let sink = seen.clone();
        ui.on_user_menu_chosen(move |i, j| sink.borrow_mut().push(format!("{i} {j}")));
        let (p1, p2) = open_and_pick(&ui, 0..400, 40..200, (12, 12), &[(-60.0, 62.0)], || {
            !seen.borrow().is_empty()
        })
        .expect("the button is found");
        survives_renders(
            &ui,
            &|| click(&ui, p1.0, p1.1),
            p2,
            &|| seen.borrow().len(),
            &|| seen.borrow_mut().clear(),
        );
    }

    #[test]
    fn update_all() {
        let ui = main_window();
        render(&ui, 0);
        let seen = recorded();
        let sink = seen.clone();
        ui.on_update_all_chosen(move || sink.borrow_mut().push(String::new()));
        let toggled = recorded();
        let sink = toggled.clone();
        ui.on_source_toggled(move |s, _| sink.borrow_mut().push(s.to_string()));
        let (p1, p2) = open_and_pick(&ui, 0..400, 40..300, (12, 12), &[(-60.0, 34.0)], || {
            !seen.borrow().is_empty()
        })
        .expect("the button is found");
        toggled.borrow_mut().clear();
        survives_renders(
            &ui,
            &|| click(&ui, p1.0, p1.1),
            p2,
            &|| seen.borrow().len(),
            &|| seen.borrow_mut().clear(),
        );
        assert!(toggled.borrow().is_empty(), "no Source row was toggled");
    }

    #[test]
    fn update_now() {
        let ui = main_window();
        render(&ui, 0);
        let seen = recorded();
        let sink = seen.clone();
        ui.on_update_start_chosen(move |i| sink.borrow_mut().push(i.to_string()));
        let (p1, p2) = open_and_pick(&ui, 0..400, 40..300, (10, 10), &[(-60.0, 34.0)], || {
            !seen.borrow().is_empty()
        })
        .expect("the button is found");
        survives_renders(
            &ui,
            &|| click(&ui, p1.0, p1.1),
            p2,
            &|| seen.borrow().len(),
            &|| seen.borrow_mut().clear(),
        );
    }

    #[test]
    fn sync_now() {
        let ui = main_window();
        render(&ui, 0);
        let seen = recorded();
        let sink = seen.clone();
        ui.on_sync_now_chosen(move |i| sink.borrow_mut().push(i.to_string()));
        let started = recorded();
        let sink = started.clone();
        ui.on_update_start_chosen(move |i| sink.borrow_mut().push(i.to_string()));
        // The lines are: server header, "This computer" header, db (2), db2 (3). The third item
        // of the menu is 28px under Stop, which is 28px under Update now. Find the first row's
        // button, then the second row's, which is under it.
        let picks = [(-60.0, 80.0), (-60.0, 92.0), (-60.0, 102.0)];
        let (first, _) = open_and_pick(&ui, 0..400, 40..300, (10, 10), &picks, || {
            !seen.borrow().is_empty()
        })
        .expect("the first row's button is found");
        assert_eq!(*seen.borrow(), ["2"]);
        seen.borrow_mut().clear();
        let (p1, p2) = open_and_pick(
            &ui,
            0..400,
            first.1 as u32 + 12..300,
            (10, 10),
            &picks,
            || seen.borrow().iter().any(|i| i == "3"),
        )
        .expect("the second row's button is found");
        assert!(
            started.borrow().is_empty(),
            "the item is not Update now: {:?}",
            started.borrow()
        );
        survives_renders(
            &ui,
            &|| click(&ui, p1.0, p1.1),
            p2,
            &|| {
                // the item of the second row sends that row's index, and no other row's
                let seen = seen.borrow();
                assert!(seen.iter().all(|i| i == "3"), "{seen:?}");
                seen.len()
            },
            &|| seen.borrow_mut().clear(),
        );
    }

    #[test]
    fn sync_now_alone_is_the_first_item_and_starts_no_update() {
        use ui::SidebarLineData as L;
        let ui = main_window();
        SIDEBAR_LINES.set(|tick| {
            vec![L {
                source: "db".into(),
                has_row_menu: true,
                can_sync_now: true,
                text: format!("Database {tick}").into(),
                ..Default::default()
            }]
        });
        render(&ui, 0);
        let seen = recorded();
        let sink = seen.clone();
        ui.on_sync_now_chosen(move |i| sink.borrow_mut().push(i.to_string()));
        let others = recorded();
        let sink = others.clone();
        ui.on_update_start_chosen(move |i| sink.borrow_mut().push(format!("start {i}")));
        let sink = others.clone();
        ui.on_update_stop_chosen(move |i| sink.borrow_mut().push(format!("stop {i}")));
        let (p1, p2) = open_and_pick(&ui, 0..400, 0..300, (10, 10), &[(-60.0, 34.0)], || {
            !seen.borrow().is_empty()
        })
        .expect("the button is found");
        assert_eq!(*seen.borrow(), ["0"]);
        assert!(others.borrow().is_empty(), "{:?}", others.borrow());
        survives_renders(
            &ui,
            &|| click(&ui, p1.0, p1.1),
            p2,
            &|| seen.borrow().len(),
            &|| seen.borrow_mut().clear(),
        );
        assert!(others.borrow().is_empty(), "{:?}", others.borrow());
    }

    #[test]
    fn save_targets() {
        let ui = main_window();
        ui.set_can_save(true);
        render(&ui, 0);
        let seen = recorded();
        let sink = seen.clone();
        ui.on_save_requested(move |_, j| sink.borrow_mut().push(j.to_string()));
        let star = scan(&ui, 0..1200, 32..80, (20, 20), |ui, (x, y)| {
            click(ui, x, y);
            ui.get_editing_save_name()
        })
        .expect("a button opens the save popup");
        // Target 0 is 73px under the popup's top, 32px under the name field's middle; the popup
        // starts 6px under the button, whose top is somewhere above the click.
        let item = open_and_pick_item(&ui, star, &seen);
        survives_renders(
            &ui,
            &|| click(&ui, star.0, star.1),
            item,
            &|| seen.borrow().len(),
            &|| seen.borrow_mut().clear(),
        );
    }

    /// The first (x, y) under the star that sends a save request.
    fn open_and_pick_item(
        ui: &MainWindow,
        star: (f32, f32),
        seen: &Rc<RefCell<Vec<String>>>,
    ) -> (f32, f32) {
        let hit = scan(
            ui,
            (star.0 as u32).saturating_sub(260)..star.0 as u32 + 10,
            star.1 as u32 + 40..star.1 as u32 + 140,
            (12, 4),
            |ui, (x, y)| {
                if !ui.get_editing_save_name() {
                    click(ui, star.0, star.1);
                }
                click(ui, x, y);
                !seen.borrow().is_empty()
            },
        );
        seen.borrow_mut().clear();
        hit.expect("a target is found")
    }

    #[test]
    fn context_menu() {
        let ui = main_window();
        render(&ui, 0);
        let seen = recorded();
        let sink = seen.clone();
        ui.on_context_action_invoked(move |i| sink.borrow_mut().push(i.to_string()));
        ui.set_ctx_x(100.0);
        ui.set_ctx_y(100.0);
        survives_renders(
            &ui,
            &|| ui.invoke_show_context(),
            (150.0, 146.0 + MENU_BAR_HEIGHT),
            &|| seen.borrow().len(),
            &|| seen.borrow_mut().clear(),
        );
    }
}

mod hints {
    use super::*;

    fn actions(tooltip: &str) -> Vec<ActionData> {
        vec![ActionData {
            tooltip: tooltip.into(),
            ..action("Open")
        }]
    }

    fn set_actions(ui: &MainWindow, rows: Vec<ActionData>) {
        ui.set_actions(rows::sync_model(&ui.get_actions(), rows));
        slint::platform::update_timers_and_animations();
    }

    fn move_to(ui: &MainWindow, x: f32, y: f32) {
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
        slint::platform::update_timers_and_animations();
    }

    #[test]
    fn emptying_the_actions_in_place_clears_their_hint() {
        let ui = main_window();
        set_actions(&ui, actions("a"));
        ui.set_hint("x".into());
        slint::platform::update_timers_and_animations();
        set_actions(&ui, Vec::new());
        assert_eq!(ui.get_hint(), "");
    }

    #[test]
    fn an_action_buttons_tooltip_that_changes_under_the_pointer_updates_the_hint() {
        let ui = main_window();
        set_actions(&ui, actions("old"));
        let at = scan(&ui, 0..600, 600..750, (10, 10), |ui, (x, y)| {
            move_to(ui, x, y);
            ui.get_hint() == "old"
        })
        .expect("the pointer finds the button");
        set_actions(&ui, actions("new"));
        assert_eq!(ui.get_hint(), "new", "pointer at {at:?}");
    }

    #[test]
    fn a_menu_items_tooltip_that_changes_under_the_pointer_updates_the_hint() {
        let ui = main_window();
        let items = |tooltip: &str| {
            ui.set_context_actions(rows::sync_model(
                &ui.get_context_actions(),
                actions(tooltip),
            ));
        };
        items("old");
        ui.set_ctx_x(100.0);
        ui.set_ctx_y(100.0);
        ui.invoke_show_context();
        move_to(&ui, 150.0, 118.0 + MENU_BAR_HEIGHT);
        assert_eq!(ui.get_hint(), "old");
        items("new");
        slint::platform::update_timers_and_animations();
        assert_eq!(ui.get_hint(), "new");
    }

    fn line(text: &str, tooltip: &str) -> ui::SavedLineData {
        ui::SavedLineData {
            text: text.into(),
            tooltip: tooltip.into(),
            ..Default::default()
        }
    }

    /// Which list of Saved searches a test works on.
    #[derive(Clone, Copy)]
    enum List {
        Sidebar,
        Start,
    }

    /// What `present.rs` does on a render: the list is updated in place.
    fn render_saved(ui: &MainWindow, list: List, rows_: Vec<ui::SavedLineData>) {
        match list {
            List::Sidebar => ui.set_saved_lines(rows::sync_model(&ui.get_saved_lines(), rows_)),
            List::Start => {
                ui.set_show_start(true);
                ui.set_start_saved(rows::sync_model(&ui.get_start_saved(), rows_));
            }
        }
        slint::platform::update_timers_and_animations();
    }

    fn hover_saved(ui: &MainWindow, want: &str) -> (f32, f32) {
        scan(ui, 0..1200, 0..750, (6, 4), |ui, (x, y)| {
            move_to(ui, x, y);
            ui.get_hint() == want
        })
        .expect("the pointer finds the saved search")
    }

    fn away(ui: &MainWindow) {
        move_to(ui, 1199.0, 749.0);
    }

    #[test]
    fn leaving_a_saved_search_after_a_render_clears_its_hint_in_the_sidebar() {
        leaving_a_saved_search_after_a_render_clears_its_hint(List::Sidebar);
    }

    #[test]
    fn leaving_a_saved_search_after_a_render_clears_its_hint_in_the_start_panel() {
        leaving_a_saved_search_after_a_render_clears_its_hint(List::Start);
    }

    fn leaving_a_saved_search_after_a_render_clears_its_hint(list: List) {
        {
            let ui = main_window();
            render_saved(&ui, list, vec![line("a", "savedhint")]);
            hover_saved(&ui, "savedhint");
            render_saved(&ui, list, vec![line("a", "savedhint")]);
            away(&ui);
            assert_eq!(ui.get_hint(), "");
        }
    }

    #[test]
    fn a_saved_searchs_tooltip_that_changes_under_the_pointer_updates_the_hint_in_the_sidebar() {
        a_saved_searchs_tooltip_that_changes_under_the_pointer_updates_the_hint(List::Sidebar);
    }

    #[test]
    fn a_saved_searchs_tooltip_that_changes_under_the_pointer_updates_the_hint_in_the_start_panel()
    {
        a_saved_searchs_tooltip_that_changes_under_the_pointer_updates_the_hint(List::Start);
    }

    fn a_saved_searchs_tooltip_that_changes_under_the_pointer_updates_the_hint(list: List) {
        {
            let ui = main_window();
            render_saved(&ui, list, vec![line("a", "old")]);
            hover_saved(&ui, "old");
            render_saved(&ui, list, vec![line("a", "new")]);
            assert_eq!(ui.get_hint(), "new");
        }
    }

    #[test]
    fn removing_the_hovered_saved_search_clears_its_hint_in_the_sidebar() {
        removing_the_hovered_saved_search_clears_its_hint(List::Sidebar);
    }

    #[test]
    fn removing_the_hovered_saved_search_clears_its_hint_in_the_start_panel() {
        removing_the_hovered_saved_search_clears_its_hint(List::Start);
    }

    fn removing_the_hovered_saved_search_clears_its_hint(list: List) {
        {
            let ui = main_window();
            render_saved(&ui, list, vec![line("a", "savedhint")]);
            hover_saved(&ui, "savedhint");
            render_saved(&ui, list, Vec::new());
            assert_eq!(ui.get_hint(), "");
        }
    }
}

/// Busy feedback (web-ui-polish/03): a search that lasts 150 ms dims the Hits and shows the spinner.
mod busy {
    use super::*;

    #[test]
    fn a_search_that_lasts_150_ms_shows_busy_and_its_end_clears_it() {
        let ui = main_window();
        assert!(!ui.get_busy());
        ui.set_searching(true);
        advance(0); // the event loop notices the new state
        advance(149);
        assert!(!ui.get_busy(), "a fast search shows nothing yet");
        advance(2);
        assert!(ui.get_busy());
        ui.set_searching(false);
        advance(0);
        assert!(!ui.get_busy());
    }

    #[test]
    fn a_search_that_ends_within_the_delay_never_shows_busy() {
        let ui = main_window();
        ui.set_searching(true);
        advance(0);
        advance(100);
        ui.set_searching(false);
        advance(300);
        assert!(!ui.get_busy());
    }

    #[test]
    fn a_new_search_starts_the_delay_again() {
        let ui = main_window();
        ui.set_searching(true);
        advance(0);
        advance(200);
        ui.set_searching(false);
        advance(0);
        assert!(!ui.get_busy());
        ui.set_searching(true);
        advance(0);
        advance(100);
        assert!(!ui.get_busy(), "the delay counts from the new search");
        advance(60);
        assert!(ui.get_busy());
    }
}

mod menu_bar {
    use super::*;
    use locate64_gui::input::open_menu_bar;

    #[test]
    fn the_menu_bar_opens_and_its_items_switch_the_view() {
        let ui = main_window();
        let switched = Rc::new(RefCell::new(Vec::new()));
        let seen = switched.clone();
        ui.on_view_switched(move |mode| seen.borrow_mut().push(format!("{mode:?}")));
        open_menu_bar(ui.window());
        advance(10);
        // The View menu opens under its title: Details at about y 56, List at about y 80.
        click(&ui, 40.0, 80.0);
        assert_eq!(switched.borrow().as_slice(), ["List"]);
    }

    #[test]
    fn f10_over_an_open_popup_closes_it_and_opens_the_menu_bar() {
        let ui = main_window();
        let switched = Rc::new(RefCell::new(Vec::new()));
        let seen = switched.clone();
        ui.on_view_switched(move |mode| seen.borrow_mut().push(format!("{mode:?}")));
        ui.invoke_show_context();
        advance(10);
        ui.invoke_close_popups();
        open_menu_bar(ui.window());
        advance(10);
        click(&ui, 40.0, 80.0);
        assert_eq!(switched.borrow().as_slice(), ["List"]);
    }

    #[test]
    fn a_window_that_lost_the_keyboard_is_not_focused() {
        // Alt+Tab on X11: the Alt release comes before the focus loss, and the host checks this.
        let ui = main_window();
        ui.invoke_focus_area(ui::FocusArea::Query);
        assert!(ui.invoke_window_focused());
        ui.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(false));
        assert!(!ui.invoke_window_focused());
    }
}
