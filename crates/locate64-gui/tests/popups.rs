//! The main window's menus: the Hit right-click menu and the button-opened menus are Slint `Menu`s
//! (`ContextMenuArea`); an item forwards its event and Slint closes the menu. Runs the real
//! `main.slint` on Slint's software renderer, without a display.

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

struct Headless;

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        let window = MinimalSoftwareWindow::new(Default::default());
        LAST_WINDOW.with(|w| *w.borrow_mut() = Some(window.clone()));
        Ok(window)
    }

    /// Slint's timers read this: a test moves it with `advance`.
    fn duration_since_start(&self) -> std::time::Duration {
        std::time::Duration::from_millis(NOW_MS.get())
    }
}

thread_local! {
    /// The window the platform made last, for a test that draws it.
    static LAST_WINDOW: RefCell<Option<Rc<MinimalSoftwareWindow>>> = const { RefCell::new(None) };
    static NOW_MS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Draws the window the platform made last once, so that its layout is current.
fn draw_last() {
    use slint::platform::software_renderer::Rgb565Pixel;
    let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
    let mut buf = vec![Rgb565Pixel(0); 960 * 680];
    window.draw_if_needed(|r| {
        r.render(&mut buf, 960);
    });
}

/// Moves the window's time and runs the timers that fall due.
fn advance(ms: u64) {
    NOW_MS.set(NOW_MS.get() + ms);
    slint::platform::update_timers_and_animations();
}

fn main_window() -> MainWindow {
    // The platform is per thread; every test runs on its own thread.
    // A test can build a second window (to measure a menu in).
    match slint::platform::set_platform(Box::new(Headless)) {
        Ok(()) | Err(slint::platform::SetPlatformError::AlreadySet) => {}
        Err(e) => panic!("platform: {e}"),
    }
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

fn key(ui: &MainWindow, key: slint::platform::Key) {
    let t = SharedString::from(key);
    ui.window()
        .dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
    ui.window()
        .dispatch_event(WindowEvent::KeyReleased { text: t });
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
    use slint::platform::Key;

    fn menu_at(ui: &MainWindow, labels: &[&str], x: f32) {
        ui.set_context_actions(ModelRc::new(VecModel::from(
            labels.iter().map(|l| action(l)).collect::<Vec<_>>(),
        )));
        ui.set_ctx_x(x);
        ui.set_ctx_y(100.0);
        ui.invoke_show_context();
    }

    fn menu(ui: &MainWindow, labels: &[&str]) {
        menu_at(ui, labels, 100.0);
    }

    /// Where, relative to the menu's anchor, a click activates item `n` of "Open", "Copy path":
    /// found by clicking over a grid in a window of its own, so the item geometry is Slint's.
    fn item_offset(n: i32) -> (f32, f32) {
        // The geometry is the same in every test: found once for the whole process.
        static FOUND: std::sync::OnceLock<[(f32, f32); 2]> = std::sync::OnceLock::new();
        FOUND.get_or_init(|| [scan_item(0), scan_item(1)])[n as usize]
    }

    fn scan_item(n: i32) -> (f32, f32) {
        let ui = main_window();
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let sink = chosen.clone();
        ui.on_context_action_invoked(move |i| sink.borrow_mut().push(i));
        let at = scan(&ui, 100..320, 100..300, (6, 4), |ui, (x, y)| {
            menu(ui, &["Open", "Copy path"]);
            chosen.borrow_mut().clear();
            click(ui, x, y);
            chosen.borrow().as_slice() == [n]
        })
        .expect("an item is found");
        (at.0 - 100.0, at.1 - 100.0)
    }

    fn click_item(ui: &MainWindow, n: i32, x: f32) {
        let (dx, dy) = item_offset(n);
        click(ui, x + dx, 100.0 + dy);
    }

    fn click_second(ui: &MainWindow) {
        click_item(ui, 1, 100.0);
    }

    fn draw_1200() {
        use slint::platform::software_renderer::Rgb565Pixel;
        let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
        let size = window.size();
        let mut buf = vec![Rgb565Pixel(0); (size.width * size.height) as usize];
        window.draw_if_needed(|r| {
            r.render(&mut buf, size.width as usize);
        });
    }

    /// Right-clicks the list at window point `(x, y)` with the list scrolled down by `scrolled`
    /// rows, opens the menu where `row-context` says (as `main.rs` does), and reports which item a
    /// click just below and right of the pointer picks.
    fn right_click_then_first_item(scrolled: f32, (x, y): (f32, f32)) -> (Vec<i32>, (f32, f32)) {
        let ui = main_window();
        ui.set_show_start(false);
        let model = VecModel::from(
            (0..300)
                .map(|i| ui::RowData {
                    name: SharedString::from(format!("IMG_{i}.jpg")),
                    source_id: SharedString::from("s"),
                    published_path: SharedString::from(format!("/p/IMG_{i}.jpg")),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        );
        ui.set_rows(ModelRc::new(model));
        draw_1200();
        ui.set_list_content_y(-(scrolled * 22.0));
        draw_1200();
        let anchor = Rc::new(RefCell::new(None));
        let sink = anchor.clone();
        ui.on_row_context(move |_, _, ax, ay, _| *sink.borrow_mut() = Some((ax, ay)));
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let sink = chosen.clone();
        ui.on_context_action_invoked(move |i| sink.borrow_mut().push(i));
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
        pointer(
            &ui,
            |position| WindowEvent::PointerPressed {
                position,
                button: slint::platform::PointerEventButton::Right,
            },
            x,
            y,
        );
        pointer(
            &ui,
            |position| WindowEvent::PointerReleased {
                position,
                button: slint::platform::PointerEventButton::Right,
            },
            x,
            y,
        );
        let (ax, ay) = anchor.borrow().expect("the row reports a right-click");
        ui.set_context_actions(ModelRc::new(VecModel::from(vec![
            action("Open"),
            action("Copy path"),
        ])));
        ui.set_ctx_x(ax);
        ui.set_ctx_y(ay);
        ui.invoke_show_context();
        // The menu's corner is at the pointer: just below and right of it is its first item (the
        // menu's padding, then 28px items). A fixed point, not `item_offset`, which would follow the
        // menu wherever it opened.
        click(&ui, x + 20.0, y + 16.0);
        let got = chosen.borrow().clone();
        (got, (ax, ay))
    }

    /// The menu opens at the pointer, wherever the list is scrolled.
    #[test]
    fn a_right_click_opens_the_menu_at_the_pointer() {
        for scrolled in [0.0, 100.0] {
            let (chosen, anchor) = right_click_then_first_item(scrolled, (500.0, 400.0));
            assert_eq!(
                chosen,
                vec![0],
                "scrolled {scrolled} rows: the anchor was {anchor:?}"
            );
        }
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
    fn the_keyboard_picks_an_item_and_escape_closes_the_menu() {
        let ui = main_window();
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let sink = chosen.clone();
        ui.on_context_action_invoked(move |i| sink.borrow_mut().push(i));
        menu(&ui, &["Open", "Copy path"]);
        key(&ui, Key::DownArrow);
        key(&ui, Key::Return);
        assert_eq!(*chosen.borrow(), vec![0], "Enter chose an item");
        chosen.borrow_mut().clear();
        menu(&ui, &["Open", "Copy path"]);
        key(&ui, Key::Escape);
        click_second(&ui);
        assert!(chosen.borrow().is_empty(), "Esc closed the menu");
    }

    #[test]
    fn a_menu_closed_by_escape_is_reported_dismissed_at_the_next_key() {
        let ui = main_window();
        let dismissed = Rc::new(RefCell::new(0));
        let sink = dismissed.clone();
        ui.on_context_dismissed(move || *sink.borrow_mut() += 1);
        menu(&ui, &["Open", "Copy path"]);
        key(&ui, Key::Escape);
        assert_eq!(*dismissed.borrow(), 0, "Slint does not say it closed");
        type_text(&ui, "a");
        assert_eq!(*dismissed.borrow(), 1);
        type_text(&ui, "b");
        assert_eq!(*dismissed.borrow(), 1, "reported once");
    }

    #[test]
    fn a_chosen_item_is_not_reported_dismissed() {
        let ui = main_window();
        let dismissed = Rc::new(RefCell::new(0));
        let sink = dismissed.clone();
        ui.on_context_dismissed(move || *sink.borrow_mut() += 1);
        menu(&ui, &["Open", "Copy path"]);
        click_second(&ui);
        type_text(&ui, "a");
        assert_eq!(*dismissed.borrow(), 0);
    }

    #[test]
    fn a_disabled_item_names_why_in_its_text() {
        let ui = main_window();
        let title = |tooltip: &str| {
            ui.invoke_context_title(ActionData {
                tooltip: tooltip.into(),
                ..action("Copy path")
            })
        };
        assert_eq!(title(""), "Copy path");
        assert_eq!(title("Path not found"), "Copy path (Path not found)");
    }

    #[test]
    fn a_disabled_item_is_not_forwarded() {
        let ui = main_window();
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let sink = chosen.clone();
        ui.on_context_action_invoked(move |i| sink.borrow_mut().push(i));
        ui.set_context_actions(ModelRc::new(VecModel::from(vec![
            action("Open"),
            ActionData {
                enabled: false,
                tooltip: "Path not found".into(),
                ..action("Copy path")
            },
        ])));
        ui.set_ctx_x(100.0);
        ui.set_ctx_y(100.0);
        ui.invoke_show_context();
        click_second(&ui);
        assert!(chosen.borrow().is_empty());
    }

    /// What `present::render` does when the Explorer menu check finishes: the items change in place.
    fn items_change_under(ui: &MainWindow) {
        ui.set_context_actions(rows::sync_model(
            &ui.get_context_actions(),
            vec![action("Open"), action("Copy path")],
        ));
        advance(10);
    }

    #[test]
    fn a_menu_closed_by_escape_stays_closed_when_its_items_change() {
        let ui = main_window();
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let sink = chosen.clone();
        ui.on_context_action_invoked(move |i| sink.borrow_mut().push(i));
        let (dx, dy) = item_offset(1);
        menu(&ui, &["Open", "Checking"]);
        key(&ui, Key::Escape);
        items_change_under(&ui);
        click(&ui, 100.0 + dx, 100.0 + dy);
        assert!(chosen.borrow().is_empty(), "the menu did not come back");
    }

    #[test]
    fn a_menu_closed_by_a_click_outside_stays_closed_when_its_items_change() {
        let ui = main_window();
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let sink = chosen.clone();
        ui.on_context_action_invoked(move |i| sink.borrow_mut().push(i));
        let (dx, dy) = item_offset(1);
        menu(&ui, &["Open", "Checking"]);
        click(&ui, 5.0, 700.0);
        items_change_under(&ui);
        click(&ui, 100.0 + dx, 100.0 + dy);
        assert!(chosen.borrow().is_empty(), "the menu did not come back");
    }

    #[test]
    fn keys_inside_an_open_menu_stay_in_it() {
        let ui = main_window();
        let keys = Rc::new(RefCell::new(0));
        let sink = keys.clone();
        ui.on_key_input(move |_, _, _, _, _| {
            *sink.borrow_mut() += 1;
            false
        });
        let dismissed = Rc::new(RefCell::new(0));
        let sink = dismissed.clone();
        ui.on_context_dismissed(move || *sink.borrow_mut() += 1);
        menu(&ui, &["Open", "Copy path"]);
        key(&ui, Key::DownArrow);
        key(&ui, Key::DownArrow);
        key(&ui, Key::UpArrow);
        key(&ui, Key::Return);
        assert_eq!(*keys.borrow(), 0, "the model saw no key");
        assert_eq!(*dismissed.borrow(), 0);
    }

    #[test]
    fn closing_the_popups_tells_the_model_a_menu_that_was_open_is_gone() {
        let ui = main_window();
        let dismissed = Rc::new(RefCell::new(0));
        let sink = dismissed.clone();
        ui.on_context_dismissed(move || *sink.borrow_mut() += 1);
        menu(&ui, &["Open", "Copy path"]);
        ui.invoke_close_popups();
        slint::platform::update_timers_and_animations();
        assert_eq!(*dismissed.borrow(), 1);
        ui.invoke_close_popups();
        slint::platform::update_timers_and_animations();
        assert_eq!(*dismissed.borrow(), 1, "once");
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
                // As the host does: Slint closes a menu after its item's event.
                let weak = weak.clone();
                locate64_gui::input::defer_to_next_turn(move || {
                    let ui = weak.upgrade().unwrap();
                    ui.set_ctx_x(600.0);
                    ui.invoke_show_context();
                });
            }
        });
        chosen
    }

    #[test]
    fn an_event_that_opens_another_menu_leaves_it_open() {
        let (dx, dy) = item_offset(1);
        let ui = main_window();
        let chosen = reopening_menu(&ui);
        menu(&ui, &["Open", "Copy path"]);
        click_second(&ui);
        advance(2);
        // The new menu (x 600, y 100) is up: the trailing close did not take it down.
        click(&ui, 600.0 + dx, 100.0 + dy);
        assert_eq!(*chosen.borrow(), vec![1, 1]);
    }

    #[test]
    fn an_event_that_opens_another_menu_closes_the_old_one() {
        let ui = main_window();
        let chosen = reopening_menu(&ui);
        menu(&ui, &["Open", "Copy path"]);
        click_second(&ui);
        advance(2);
        click_second(&ui);
        assert_eq!(*chosen.borrow(), vec![1]);
    }
}

mod save_popup {
    use super::*;
    use slint::platform::Key;

    /// Opens the form, types `name` into the field at `field`, opens the targets' menu under it
    /// (the "Save to..." button is 32px below the field's middle) and picks the second target
    /// by the keyboard.
    fn save_to_second(ui: &MainWindow, star: (f32, f32), field: (f32, f32), name: &str) {
        if !ui.get_editing_save_name() {
            click(ui, star.0, star.1);
        }
        click(ui, field.0, field.1);
        type_text(ui, name);
        click(ui, field.0, field.1 + 32.0);
        key(ui, Key::DownArrow);
        key(ui, Key::DownArrow);
        key(ui, Key::Return);
    }

    /// The Save search form as found in the window.
    struct Form {
        /// The star button.
        star: (f32, f32),
        /// The name field, found by typing into it.
        field: (f32, f32),
        /// What was saved: name and target index.
        saved: Rc<RefCell<Vec<(String, i32)>>>,
    }

    fn form(ui: &MainWindow) -> Form {
        ui.set_can_save(true);
        ui.set_save_targets(ModelRc::new(VecModel::from(vec![
            SharedString::from("This computer"),
            SharedString::from("Server"),
        ])));
        let saved = Rc::new(RefCell::new(Vec::new()));
        let sink = saved.clone();
        ui.on_save_requested(move |name, j| sink.borrow_mut().push((name.to_string(), j)));
        let star = scan(ui, 0..1200, 32..80, (20, 20), |ui, (x, y)| {
            click(ui, x, y);
            ui.get_editing_save_name()
        })
        .expect("a button opens the save popup");
        let field = scan(
            ui,
            (star.0 as u32).saturating_sub(260)..star.0 as u32 + 10,
            star.1 as u32..star.1 as u32 + 96,
            (12, 4),
            |ui, p| {
                save_to_second(ui, star, p, "mine");
                saved.borrow().iter().any(|s| *s == ("mine".to_string(), 1))
            },
        )
        .expect("the typed name and target were forwarded");
        saved.borrow_mut().clear();
        Form { star, field, saved }
    }

    #[test]
    fn typing_after_the_form_opens_goes_to_the_name_field() {
        let ui = main_window();
        let Form { star, field, saved } = form(&ui);
        // The form's own click on the field is not made: the field has the keyboard already.
        click(&ui, star.0, star.1);
        type_text(&ui, "kept");
        click(&ui, field.0, field.1 + 32.0);
        key(&ui, Key::DownArrow);
        key(&ui, Key::DownArrow);
        key(&ui, Key::Return);
        assert_eq!(*saved.borrow(), vec![("kept".to_string(), 1)]);
    }

    #[test]
    fn a_name_typed_and_abandoned_is_gone_when_the_form_opens_again() {
        let ui = main_window();
        let Form { star, field, saved } = form(&ui);
        click(&ui, star.0, star.1);
        click(&ui, field.0, field.1);
        type_text(&ui, "abandoned");
        // A click outside closes the form without saving.
        click(&ui, 5.0, 700.0);
        assert!(!ui.get_editing_save_name());
        save_to_second(&ui, star, field, "");
        assert_eq!(*saved.borrow(), vec![(String::new(), 1)]);
    }

    #[test]
    fn the_targets_menu_opens_by_keyboard() {
        let ui = main_window();
        let Form { star, field, saved } = form(&ui);
        click(&ui, star.0, star.1);
        // The name field has the keyboard; Tab reaches the "Save to..." button.
        click(&ui, field.0, field.1);
        key(&ui, Key::Tab);
        key(&ui, Key::Space);
        key(&ui, Key::DownArrow);
        key(&ui, Key::Return);
        assert_eq!(*saved.borrow(), vec![(String::new(), 0)]);
    }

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
        // Hunt for the name field: only a click in it makes the typed name arrive.
        let hit = scan(
            &ui,
            (star.0 as u32).saturating_sub(260)..star.0 as u32 + 10,
            star.1 as u32..star.1 as u32 + 96,
            (12, 4),
            |ui, p| {
                save_to_second(ui, star, p, "mine");
                saved.borrow().iter().any(|s| *s == ("mine".to_string(), 1))
            },
        );
        let (x, y) = hit.expect("the typed name and target were forwarded");
        assert!(!ui.get_editing_save_name(), "the popup is closed");
        // The reopened popup starts with an empty name.
        saved.borrow_mut().clear();
        save_to_second(&ui, star, (x, y), "");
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

/// Points under a menu button's left part, where a menu opened at its left edge has its items:
/// Slint draws the menu, so the item rows are found by trying every few pixels.
fn below() -> Vec<(f32, f32)> {
    (5..24).map(|k| (10.0, 6.0 * k as f32)).collect()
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
    fn escape_closes_a_button_menu_and_the_keyboard_picks_its_item() {
        let ui = main_window();
        ui.set_filter_menu(strings(&["size", "date"]));
        let added = Rc::new(RefCell::new(Vec::new()));
        let sink = added.clone();
        ui.on_filter_added(move |n| sink.borrow_mut().push(n.to_string()));
        // Find the button: the click that opens the menu is the one after which Enter picks.
        let button = scan(&ui, 0..900, 40..240, (20, 12), |ui, (x, y)| {
            click(ui, x, y);
            key(ui, slint::platform::Key::DownArrow);
            key(ui, slint::platform::Key::DownArrow);
            key(ui, slint::platform::Key::Return);
            !added.borrow().is_empty()
        })
        .expect("the button is found");
        assert_eq!(*added.borrow(), vec!["date".to_string()]);
        added.borrow_mut().clear();
        click(&ui, button.0, button.1);
        key(&ui, slint::platform::Key::Escape);
        key(&ui, slint::platform::Key::Return);
        assert!(added.borrow().is_empty(), "Esc closed the menu");
    }

    /// Tabs to each control in turn, presses Space, then Down and Enter: whichever control is a
    /// menu button opens its menu and picks the first item.
    fn open_by_keyboard(ui: &MainWindow, done: impl Fn() -> bool) -> bool {
        for _ in 0..80 {
            key(ui, slint::platform::Key::Tab);
            key(ui, slint::platform::Key::Space);
            key(ui, slint::platform::Key::DownArrow);
            key(ui, slint::platform::Key::Return);
            if done() {
                return true;
            }
            key(ui, slint::platform::Key::Escape);
        }
        false
    }

    #[test]
    fn the_filter_menu_opens_by_keyboard() {
        let ui = main_window();
        ui.set_filter_menu(strings(&["size", "date"]));
        let added = Rc::new(RefCell::new(Vec::new()));
        let sink = added.clone();
        ui.on_filter_added(move |n| sink.borrow_mut().push(n.to_string()));
        assert!(open_by_keyboard(&ui, || !added.borrow().is_empty()));
        assert_eq!(*added.borrow(), vec!["size".to_string()]);
    }

    /// The model as the app wires it: it is offered every key first and claims all but Tab (Space
    /// toggles the preview, Enter opens the Hit, in the app).
    fn model_claims_every_key_but_tab(ui: &MainWindow) {
        ui.on_key_input(|text, _, _, _, _| text.as_str() != "\t");
    }

    #[test]
    fn a_focused_menu_button_keeps_space_and_enter_from_the_model() {
        let ui = main_window();
        model_claims_every_key_but_tab(&ui);
        ui.set_filter_menu(strings(&["size", "date"]));
        ui.set_addable_columns(strings(&["Created", "Size"]));
        let added = Rc::new(RefCell::new(Vec::new()));
        let sink = added.clone();
        ui.on_filter_added(move |n| sink.borrow_mut().push(n.to_string()));
        let sink = added.clone();
        ui.on_column_added(move |i| sink.borrow_mut().push(i.to_string()));
        assert!(open_by_keyboard(&ui, || added.borrow().len() >= 2));
        assert!(added.borrow().contains(&"size".to_string()));
        assert!(added.borrow().contains(&"0".to_string()));
    }

    #[test]
    fn a_menu_button_removed_while_focused_gives_space_and_enter_back_to_the_model() {
        let ui = main_window();
        let spaces = Rc::new(RefCell::new(0));
        let sink = spaces.clone();
        ui.on_key_input(move |text, _, _, _, _| {
            if text.as_str() == " " {
                *sink.borrow_mut() += 1;
            }
            text.as_str() != "\t"
        });
        render(&ui, 0);
        // No "+ filter" button: the first menu button in Tab order is a sidebar one.
        ui.set_filter_menu(strings(&[]));
        let chosen = Rc::new(RefCell::new(Vec::new()));
        let sink = chosen.clone();
        ui.on_user_menu_chosen(move |i, j| sink.borrow_mut().push((i, j)));
        let mut focused = false;
        for _ in 0..80 {
            key(&ui, slint::platform::Key::Tab);
            key(&ui, slint::platform::Key::Space);
            key(&ui, slint::platform::Key::DownArrow);
            key(&ui, slint::platform::Key::Return);
            if !chosen.borrow().is_empty() {
                focused = true;
                break;
            }
            key(&ui, slint::platform::Key::Escape);
        }
        assert!(
            focused,
            "a sidebar menu button had the keyboard and opened its menu"
        );
        // Its row goes away (a Source removed live), and the results get the keyboard.
        ui.set_sidebar(ModelRc::new(VecModel::from(Vec::new())));
        ui.invoke_focus_area(ui::FocusArea::Results);
        let before = *spaces.borrow();
        key(&ui, slint::platform::Key::Space);
        assert_eq!(
            *spaces.borrow(),
            before + 1,
            "Space reaches the model again"
        );
    }

    #[test]
    fn enter_opens_a_focused_menu_button_and_ctrl_enter_still_reaches_the_model() {
        let ui = main_window();
        let keys = Rc::new(RefCell::new(Vec::new()));
        let sink = keys.clone();
        ui.on_key_input(move |text, control, _, _, _| {
            if text.as_str() != "\t" {
                sink.borrow_mut().push((text.to_string(), control));
            }
            text.as_str() != "\t"
        });
        ui.set_filter_menu(strings(&["size", "date"]));
        let added = Rc::new(RefCell::new(Vec::new()));
        let sink = added.clone();
        ui.on_filter_added(move |n| sink.borrow_mut().push(n.to_string()));
        // Tab to the button (past the toolbar's), open it with Enter, pick with Enter.
        assert!(open_by_keyboard(&ui, || !added.borrow().is_empty()));
        added.borrow_mut().clear();
        keys.borrow_mut().clear();
        let enter = SharedString::from(slint::platform::Key::Return);
        let with_ctrl = |ui: &MainWindow| {
            ui.window().dispatch_event(WindowEvent::KeyPressed {
                text: SharedString::from(slint::platform::Key::Control),
            });
            key(ui, slint::platform::Key::Return);
            ui.window().dispatch_event(WindowEvent::KeyReleased {
                text: SharedString::from(slint::platform::Key::Control),
            });
        };
        with_ctrl(&ui);
        assert!(
            keys.borrow()
                .iter()
                .any(|(t, ctrl)| *t == enter.as_str() && *ctrl),
            "Ctrl+Enter reached the model: {:?}",
            keys.borrow()
        );
        keys.borrow_mut().clear();
        key(&ui, slint::platform::Key::Return);
        key(&ui, slint::platform::Key::DownArrow);
        key(&ui, slint::platform::Key::Return);
        assert_eq!(*added.borrow(), vec!["size".to_string()]);
        assert!(
            keys.borrow().iter().all(|(t, _)| *t != enter.as_str()),
            "plain Enter stayed out of the model: {:?}",
            keys.borrow()
        );
    }

    #[test]
    fn the_column_menu_opens_by_keyboard() {
        let ui = main_window();
        ui.set_addable_columns(strings(&["Created", "Size"]));
        let added = Rc::new(RefCell::new(Vec::new()));
        let sink = added.clone();
        ui.on_column_added(move |i| sink.borrow_mut().push(i));
        assert!(open_by_keyboard(&ui, || !added.borrow().is_empty()));
        assert_eq!(*added.borrow(), vec![0]);
    }

    #[test]
    fn the_sidebar_menus_open_by_keyboard() {
        let ui = main_window();
        render(&ui, 0);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let sink = seen.clone();
        ui.on_user_menu_chosen(move |i, j| sink.borrow_mut().push(format!("user {i} {j}")));
        let sink = seen.clone();
        ui.on_update_all_chosen(move || sink.borrow_mut().push("all".into()));
        let sink = seen.clone();
        ui.on_update_start_chosen(move |i| sink.borrow_mut().push(format!("start {i}")));
        // Three kinds of button, each reached by Tab; keep going until every kind fired.
        let kinds = ["user 0 0", "all", "start 2"];
        let all = || kinds.iter().all(|k| seen.borrow().iter().any(|s| s == k));
        assert!(open_by_keyboard(&ui, all), "{:?}", seen.borrow());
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
        open_and_pick(&ui, 0..400, 40..200, (12, 12), &below(), || {
            chosen.borrow().last() == Some(&(0, 1))
        });
        assert_eq!(chosen.borrow().last(), Some(&(0, 1)));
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
        let (p1, p2) = open_and_pick(&ui, 0..400, 40..200, (12, 12), &below(), || {
            seen.borrow().iter().any(|s| s == "0 1")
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
        let (p1, p2) = open_and_pick(&ui, 0..400, 40..300, (12, 12), &below(), || {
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
        let (p1, p2) = open_and_pick(&ui, 0..400, 40..300, (10, 10), &below(), || {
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
        let picks = below();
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
        // p2 is not the first item of the menu either.
        started.borrow_mut().clear();
        click(&ui, p1.0, p1.1);
        click(&ui, p2.0, p2.1);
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
        let (p1, p2) = open_and_pick(&ui, 0..400, 0..300, (10, 10), &below(), || {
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
        // The "Save to..." button is the form's last row; find it by picking the second target
        // with the keyboard from each click.
        let button = scan(
            &ui,
            (star.0 as u32).saturating_sub(260)..star.0 as u32 + 10,
            star.1 as u32 + 40..star.1 as u32 + 140,
            (12, 4),
            |ui, (x, y)| {
                if !ui.get_editing_save_name() {
                    click(ui, star.0, star.1);
                }
                click(ui, x, y);
                key(ui, slint::platform::Key::DownArrow);
                key(ui, slint::platform::Key::DownArrow);
                key(ui, slint::platform::Key::Return);
                !seen.borrow().is_empty()
            },
        )
        .expect("the button opens the targets");
        assert_eq!(*seen.borrow(), ["1"]);
        // A render between opening the menu and choosing (the lists are rebuilt in place) must
        // not lose the choice.
        for between in [true, false] {
            seen.borrow_mut().clear();
            if !ui.get_editing_save_name() {
                click(&ui, star.0, star.1);
            }
            click(&ui, button.0, button.1);
            if between {
                render(&ui, 1);
            }
            key(&ui, slint::platform::Key::DownArrow);
            key(&ui, slint::platform::Key::Return);
            assert_eq!(*seen.borrow(), ["0"], "render between: {between}");
        }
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
            (150.0, 146.0),
            &|| seen.borrow().len(),
            &|| seen.borrow_mut().clear(),
        );
    }
}

mod hints {
    use super::*;

    fn move_to(ui: &MainWindow, x: f32, y: f32) {
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
        slint::platform::update_timers_and_animations();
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
    fn a_window_with_a_focused_button_is_focused() {
        // Alt opens the menu bar only while the window has the keyboard: a toolbar button has it too.
        let ui = main_window();
        key(&ui, slint::platform::Key::Tab);
        assert!(ui.invoke_window_focused());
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

/// The toolbar, the view switcher and the Action bar are standard buttons: Tab reaches each, Space
/// presses it.
mod standard_buttons {
    use super::*;
    use slint::platform::Key;

    #[test]
    fn tab_reaches_every_toolbar_view_and_action_button_and_space_presses_it() {
        let ui = main_window();
        // The model as the app wires it: it claims every key but Tab (Space toggles the preview).
        ui.on_key_input(|text, _, _, _, _| text.as_str() != "\t");
        ui.set_can_history(true);
        ui.set_can_save(true);
        ui.set_actions(ModelRc::new(VecModel::from(vec![
            action("Open"),
            action("Copy path"),
        ])));
        let seen = Rc::new(RefCell::new(Vec::<String>::new()));
        let sink = seen.clone();
        ui.on_sidebar_toggled(move || sink.borrow_mut().push("sidebar".into()));
        let sink = seen.clone();
        ui.on_history_requested(move || sink.borrow_mut().push("history".into()));
        let sink = seen.clone();
        ui.on_view_switched(move |v| sink.borrow_mut().push(format!("view {v:?}")));
        let sink = seen.clone();
        ui.on_preview_toggled(move || sink.borrow_mut().push("preview".into()));
        let sink = seen.clone();
        ui.on_open_settings(move || sink.borrow_mut().push("settings".into()));
        let sink = seen.clone();
        ui.on_action_invoked(move |i| sink.borrow_mut().push(format!("action {i}")));
        let want = [
            "sidebar",
            "history",
            "view Details",
            "view List",
            "view Thumbnails",
            "preview",
            "settings",
            "action 0",
            "action 1",
        ];
        let mut save_form_opened = false;
        for _ in 0..60 {
            key(&ui, Key::Tab);
            key(&ui, Key::Space);
            save_form_opened |= ui.get_editing_save_name();
            key(&ui, Key::Escape);
        }
        assert!(
            save_form_opened,
            "the Save search button was reached and pressed"
        );
        let seen = seen.borrow();
        for w in want {
            assert!(seen.iter().any(|s| s == w), "{w} not reached: {seen:?}");
        }
    }

    #[test]
    fn tab_reaches_a_source_check_box_and_space_and_enter_toggle_it() {
        let ui = main_window();
        ui.on_key_input(|text, _, _, _, _| text.as_str() != "\t");
        render(&ui, 0);
        let toggled = Rc::new(RefCell::new(Vec::<(String, bool)>::new()));
        let sink = toggled.clone();
        ui.on_source_toggled(move |s, on| sink.borrow_mut().push((s.to_string(), on)));
        let by = |k: Key| {
            toggled.borrow_mut().clear();
            for _ in 0..60 {
                key(&ui, Key::Tab);
                key(&ui, k);
                if !toggled.borrow().is_empty() {
                    return true;
                }
                key(&ui, Key::Escape);
            }
            false
        };
        assert!(by(Key::Space), "Space on a Source's check box");
        assert!(by(Key::Return), "Enter on a Source's check box");
    }

    #[test]
    fn keys_reach_the_model_once_focus_is_given_back_after_a_focused_action_button_went_away() {
        let ui = main_window();
        let enters = Rc::new(RefCell::new(0));
        let sink = enters.clone();
        ui.on_key_input(move |text, _, _, _, _| {
            if text.as_str() == "\n" {
                *sink.borrow_mut() += 1;
            }
            text.as_str() != "\t"
        });
        ui.set_actions(ModelRc::new(VecModel::from(vec![action("Open")])));
        let invoked = Rc::new(RefCell::new(0));
        let sink = invoked.clone();
        ui.on_action_invoked(move |_| *sink.borrow_mut() += 1);
        for _ in 0..60 {
            key(&ui, Key::Tab);
            key(&ui, Key::Return);
            if *invoked.borrow() > 0 {
                break;
            }
        }
        assert!(*invoked.borrow() > 0, "the Action button had the keyboard");
        // The selection is cleared: the button goes away while it has focus.
        ui.set_actions(ModelRc::new(VecModel::from(Vec::new())));
        slint::platform::update_timers_and_animations();
        // Slint drops the focus of a destroyed item: nothing gets keys until focus is given back.
        ui.invoke_focus_area(ui::FocusArea::Results);
        let before = *enters.borrow();
        key(&ui, Key::Return);
        assert_eq!(
            *enters.borrow(),
            before + 1,
            "Enter reaches the model again"
        );
    }
}

/// The Settings window's category list: reachable and choosable by keyboard.
mod settings_categories {
    use super::*;
    use slint::platform::Key;

    #[test]
    fn tab_reaches_each_category_and_space_chooses_it() {
        match slint::platform::set_platform(Box::new(Headless)) {
            Ok(()) | Err(slint::platform::SetPlatformError::AlreadySet) => {}
            Err(e) => panic!("platform: {e}"),
        }
        let ui = ui::SettingsWindow::new().unwrap();
        ui.window().set_size(PhysicalSize::new(900, 700));
        let rows: Vec<ui::CategoryRowData> = ["General", "Indexed folders", "Account"]
            .iter()
            .enumerate()
            .map(|(i, l)| ui::CategoryRowData {
                label: (*l).into(),
                note: "".into(),
                selected: i == 0,
            })
            .collect();
        ui.set_categories(ModelRc::new(VecModel::from(rows)));
        ui.show().unwrap();
        let chosen = Rc::new(RefCell::new(Vec::<i32>::new()));
        let sink = chosen.clone();
        ui.on_category_chosen(move |i| sink.borrow_mut().push(i));
        for _ in 0..40 {
            key_in(&ui, Key::Tab);
            key_in(&ui, Key::Space);
        }
        let chosen = chosen.borrow();
        for i in 0..3 {
            assert!(chosen.contains(&i), "category {i} not chosen: {chosen:?}");
        }
    }

    /// The window drawn with the given category rows, as pixels.
    fn drawn(rows: &[(&str, &str)]) -> Vec<slint::platform::software_renderer::Rgb565Pixel> {
        use slint::platform::software_renderer::Rgb565Pixel;
        let _ = slint::platform::set_platform(Box::new(Headless));
        let ui = ui::SettingsWindow::new().unwrap();
        ui.window().set_size(PhysicalSize::new(400, 300));
        let rows: Vec<ui::CategoryRowData> = rows
            .iter()
            .map(|(l, n)| ui::CategoryRowData {
                label: (*l).into(),
                note: (*n).into(),
                selected: false,
            })
            .collect();
        ui.set_categories(ModelRc::new(VecModel::from(rows)));
        ui.show().unwrap();
        let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
        let mut buf = vec![Rgb565Pixel(0); 400 * 300];
        window.draw_if_needed(|r| {
            r.render(&mut buf, 400);
        });
        buf
    }

    #[test]
    fn two_server_categories_are_told_apart_by_their_visible_note() {
        let ab = drawn(&[
            ("Server", "http://aaaa.test"),
            ("Server", "http://bbbb.test"),
        ]);
        let ba = drawn(&[
            ("Server", "http://bbbb.test"),
            ("Server", "http://aaaa.test"),
        ]);
        let none = drawn(&[("Server", ""), ("Server", "")]);
        assert_ne!(ab, ba, "the notes are drawn");
        assert_ne!(ab, none);
    }

    fn key_in(ui: &ui::SettingsWindow, key: Key) {
        let t = SharedString::from(key);
        ui.window()
            .dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
        ui.window()
            .dispatch_event(WindowEvent::KeyReleased { text: t });
    }
}

/// A button that goes away, or disables itself, under its own press: the keyboard must not stay
/// claimed for it.
mod vanishing_buttons {
    use super::*;
    use slint::platform::Key;

    /// Tabs and presses Space until `fired` says the control it reached acted.
    fn press_until(ui: &MainWindow, fired: impl Fn() -> bool) {
        for _ in 0..300 {
            key(ui, Key::Tab);
            key(ui, Key::Space);
            if fired() {
                return;
            }
        }
        panic!("the control was not reached");
    }

    fn claiming_model(ui: &MainWindow) -> Rc<RefCell<u32>> {
        let spaces = Rc::new(RefCell::new(0));
        let sink = spaces.clone();
        ui.on_key_input(move |text, _, _, _, _| {
            if text.as_str() == " " {
                *sink.borrow_mut() += 1;
            }
            text.as_str() != "\t"
        });
        spaces
    }

    #[test]
    fn an_action_bar_emptied_under_a_focused_button_leaves_no_claim() {
        let ui = main_window();
        claiming_model(&ui);
        ui.set_actions(ModelRc::new(VecModel::from(vec![action("Open")])));
        let done = Rc::new(RefCell::new(false));
        let sink = done.clone();
        ui.on_action_invoked(move |_| *sink.borrow_mut() = true);
        press_until(&ui, || *done.borrow());
        ui.set_actions(ModelRc::new(VecModel::from(Vec::new())));
        slint::platform::update_timers_and_animations();
        assert!(!ui.invoke_window_focused(), "nothing has the keyboard");
    }

    #[test]
    fn the_preview_open_button_going_away_under_its_focus_leaves_no_claim() {
        let ui = main_window();
        claiming_model(&ui);
        ui.set_preview_open(true);
        ui.set_preview_has_target(true);
        ui.set_preview_can_open(true);
        let done = Rc::new(RefCell::new(false));
        let (sink, weak) = (done.clone(), ui.as_weak());
        ui.on_preview_open_clicked(move || {
            *sink.borrow_mut() = true;
            weak.unwrap().set_preview_can_open(false);
        });
        press_until(&ui, || *done.borrow());
        slint::platform::update_timers_and_animations();
        assert!(!ui.invoke_window_focused(), "nothing has the keyboard");
    }

    #[test]
    fn open_config_file_going_away_under_its_focus_leaves_no_claim() {
        let ui = main_window();
        claiming_model(&ui);
        ui.set_show_message(true);
        ui.set_show_open_config(true);
        let done = Rc::new(RefCell::new(false));
        let (sink, weak) = (done.clone(), ui.as_weak());
        ui.on_open_config_file(move || {
            *sink.borrow_mut() = true;
            weak.unwrap().set_show_open_config(false);
        });
        press_until(&ui, || *done.borrow());
        slint::platform::update_timers_and_animations();
        assert!(!ui.invoke_window_focused(), "nothing has the keyboard");
    }

    #[test]
    fn cancel_destroyed_by_its_own_press_leaves_no_claim() {
        let ui = main_window();
        claiming_model(&ui);
        ui.set_streaming(true);
        let done = Rc::new(RefCell::new(false));
        let (sink, weak) = (done.clone(), ui.as_weak());
        ui.on_stream_cancelled(move || {
            *sink.borrow_mut() = true;
            weak.unwrap().set_streaming(false);
        });
        press_until(&ui, || *done.borrow());
        slint::platform::update_timers_and_animations();
        assert!(!ui.invoke_window_focused(), "nothing has the keyboard");
    }

    #[test]
    fn the_new_above_pill_destroyed_by_its_own_press_leaves_no_claim() {
        let ui = main_window();
        claiming_model(&ui);
        ui.set_new_above_text("3 new above".into());
        let done = Rc::new(RefCell::new(false));
        let (sink, weak) = (done.clone(), ui.as_weak());
        ui.on_new_above_clicked(move || {
            *sink.borrow_mut() = true;
            weak.unwrap().set_new_above_text("".into());
        });
        press_until(&ui, || *done.borrow());
        slint::platform::update_timers_and_animations();
        assert!(!ui.invoke_window_focused(), "nothing has the keyboard");
    }

    #[test]
    fn the_ranked_order_badge_disabled_by_its_own_press_does_not_swallow_keys() {
        let ui = main_window();
        let spaces = claiming_model(&ui);
        ui.set_ranked(false);
        ui.set_show_start(false);
        ui.set_col_widths(ui::ColumnWidthsData {
            name: 400.0,
            ..Default::default()
        });
        ui.set_headers(ModelRc::new(VecModel::from(
            vec![ui::HeaderData::default()],
        )));
        slint::platform::update_timers_and_animations();
        let done = Rc::new(RefCell::new(false));
        let (sink, weak) = (done.clone(), ui.as_weak());
        ui.on_sort_reset(move || {
            *sink.borrow_mut() = true;
            weak.unwrap().set_ranked(true);
        });
        press_until(&ui, || *done.borrow());
        slint::platform::update_timers_and_animations();
        let before = *spaces.borrow();
        key(&ui, Key::Space);
        assert!(
            !ui.invoke_window_focused() || *spaces.borrow() == before + 1,
            "the window claims the keyboard for a button that cannot use it"
        );
    }
}

/// The Settings window at its minimum size: every page shows all its controls by scrolling
/// vertically only (native-ui-overhaul/05). The window is filled with one line of every kind of
/// every list the pages are made of, each with text as long as a real path or note.
mod settings_minimum {
    use super::*;
    use ui::*;

    const LONG: &str = "/srv/data/shared/projects/2026/quarterly-reports/archive/final";

    fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
        ModelRc::new(VecModel::from(items))
    }

    fn settings_window() -> SettingsWindow {
        match slint::platform::set_platform(Box::new(Headless)) {
            Ok(()) | Err(slint::platform::SetPlatformError::AlreadySet) => {}
            Err(e) => panic!("platform: {e}"),
        }
        let ui = SettingsWindow::new().unwrap();
        ui.show().unwrap();
        ui
    }

    fn fill(ui: &SettingsWindow) {
        let text = SharedString::from(LONG);
        let choices = model(vec![
            SharedString::from("None"),
            SharedString::from("Custom"),
        ]);
        use LineKind as L;
        ui.set_lines(model(
            [
                L::DatabaseName,
                L::ScanPath,
                L::PublishedPath,
                L::Exclude,
                L::RootTools,
                L::DatabaseTools,
                L::GlobalHeader,
                L::GlobalPattern,
                L::GlobalTools,
                L::RootGlobal,
                L::UpdateTools,
                L::Transform,
            ]
            .map(|kind| SettingsLine {
                kind,
                text: text.clone(),
                note: text.clone(),
                error: text.clone(),
                choices: choices.clone(),
                custom_id_shown: true,
                can_start: true,
                can_stop: true,
                update_line: text.clone(),
                ..Default::default()
            })
            .to_vec(),
        ));
        use AdminKind as A;
        ui.set_admin_lines(model(
            [
                A::Server,
                A::GlobalHeader,
                A::GlobalPattern,
                A::GlobalTools,
                A::Database,
                A::DeleteConfirm,
                A::Update,
                A::NewDatabase,
                A::FormHeader,
                A::FormName,
                A::FormSchedule,
                A::FormOneFilesystem,
                A::FormScan,
                A::FormPublished,
                A::FormGlobal,
                A::FormExclude,
                A::FormRootTools,
                A::FormTools,
                A::FormTransform,
                A::History,
                A::Root,
                A::PublicUrl,
            ]
            .map(|kind| AdminLineData {
                kind,
                text: text.clone(),
                note: text.clone(),
                error: text.clone(),
                choices: choices.clone(),
                custom_id_shown: true,
                enabled: true,
                can_start: true,
                can_stop: true,
                ..Default::default()
            })
            .to_vec(),
        ));
        use UserKind as U;
        ui.set_user_lines(model(
            [
                U::Server,
                U::User,
                U::DeleteConfirm,
                U::Reset,
                U::AddName,
                U::AddPassword,
            ]
            .map(|kind| UserLineData {
                kind,
                text: text.clone(),
                is_admin: true,
                reason: text.clone(),
                error: text.clone(),
                show_disable: true,
                show_delete: true,
                can_disable: true,
                can_delete: true,
                can_reset: true,
                ..Default::default()
            })
            .to_vec(),
        ));
        use AccessKind as K;
        ui.set_access_lines(model(
            [
                K::Server,
                K::UserChoice,
                K::DatabaseFilter,
                K::Error,
                K::Managed,
                K::Explain,
                K::Rule,
                K::FormHeader,
                K::FormDatabase,
                K::FormPath,
                K::FormEffect,
                K::FormPermission,
                K::FormTools,
                K::PreviewTools,
                K::PreviewDatabase,
                K::PreviewNode,
                K::PickerHeader,
                K::PickerChild,
                K::PickerNote,
            ]
            .map(|kind| AccessLineData {
                kind,
                text: text.clone(),
                note: text.clone(),
                error: text.clone(),
                choices: choices.clone(),
                enabled: true,
                can_browse: true,
                can_go_up: true,
                editing: true,
                saves: true,
                picker_open: true,
                database: text.clone(),
                status: text.clone(),
                ..Default::default()
            })
            .to_vec(),
        ));
        use SyncKind as Y;
        ui.set_sync_lines(model(
            [Y::Server, Y::Database, Y::Error, Y::Loading]
                .map(|kind| SyncLineData {
                    kind,
                    text: text.clone(),
                    size: SharedString::from("1.2 GB"),
                    error: text.clone(),
                    show_folded: true,
                    options_enabled: true,
                    ..Default::default()
                })
                .to_vec(),
        ));
        use WebLinkKind as W;
        ui.set_web_link_lines(model(
            [
                W::Server,
                W::Loading,
                W::LoadError,
                W::Heading,
                W::Row,
                W::AddForm,
                W::Status,
                W::TestPath,
                W::TestResult,
            ]
            .map(|kind| WebLinkLineData {
                kind,
                text: text.clone(),
                prefix: text.clone(),
                url: text.clone(),
                prefix_error: text.clone(),
                url_error: text.clone(),
                note: text.clone(),
                editable: true,
                saving: true,
                ..Default::default()
            })
            .to_vec(),
        ));
        ui.set_servers(model(vec![ServerRowData {
            title: text.clone(),
            status: text.clone(),
            certificate_changed: text.clone(),
            ..Default::default()
        }]));
        ui.set_categories(model(
            ["General", "Indexed folders", "Opening files", "Account"]
                .map(|label| CategoryRowData {
                    label: label.into(),
                    note: text.clone(),
                    ..Default::default()
                })
                .to_vec(),
        ));
        ui.set_show_databases(true);
        ui.set_show_schedule(true);
        ui.set_schedule_controls(true);
        ui.set_schedule_status(text.clone());
        ui.set_schedule_error(text.clone());
        ui.set_show_servers(true);
        ui.set_show_appearance(true);
        ui.set_show_history(true);
        ui.set_thumbnails_shown(true);
        ui.set_local_data_dir(text.clone());
        ui.set_external_error(text.clone());
        ui.set_network_error(text.clone());
        ui.set_mount_error(text.clone());
        ui.set_form_errors(text.clone());
        ui.set_config_error(text.clone());
        ui.set_mounts(model(vec![MountLimitData {
            mark: Default::default(),
            mount: text.clone(),
            limit: SharedString::from("100"),
        }]));
        ui.set_history_error(text.clone());
        ui.set_servers_error(text);
    }

    #[test]
    fn every_page_fits_the_minimum_width_so_it_only_scrolls_vertically() {
        let ui = settings_window();
        fill(&ui);
        let minimum = PhysicalSize::new(
            ui.get_smallest_width() as u32,
            ui.get_smallest_height() as u32,
        );
        ui.window().set_size(minimum);
        slint::platform::update_timers_and_animations();
        assert!(ui.get_page_width() > 0.0, "the page has a width");
        assert!(
            ui.get_page_content_width() <= ui.get_page_width() + 0.5,
            "the page content is {} px wide in a page of {} px",
            ui.get_page_content_width(),
            ui.get_page_width()
        );
    }

    /// The rows with a field and buttons beside it must give way, or their right-hand
    /// buttons run under the scroll bar.
    #[test]
    fn a_roots_paths_fit_the_minimum_width() {
        let ui = settings_window();
        ui.set_show_databases(true);
        ui.window().set_size(PhysicalSize::new(640, 420));
        for kind in [LineKind::ScanPath, LineKind::PublishedPath] {
            ui.set_lines(model(vec![SettingsLine {
                kind,
                text: "/a".into(),
                note: "(same as Scan path)".into(),
                ..Default::default()
            }]));
            slint::platform::update_timers_and_animations();
            draw_last();
            assert!(
                ui.get_page_content_width() <= ui.get_page_width() + 0.5,
                "{kind:?}: {} px in a page of {} px",
                ui.get_page_content_width(),
                ui.get_page_width()
            );
        }
    }

    #[test]
    fn the_mount_row_fits_the_minimum_width() {
        let ui = settings_window();
        ui.set_show_databases(false);
        ui.set_thumbnails_shown(true);
        ui.window().set_size(PhysicalSize::new(640, 420));
        slint::platform::update_timers_and_animations();
        draw_last();
        assert!(
            ui.get_page_content_width() <= ui.get_page_width() + 0.5,
            "{} px in a page of {} px",
            ui.get_page_content_width(),
            ui.get_page_width()
        );
    }

    #[test]
    fn a_wrapped_setting_name_keeps_room_for_its_mark() {
        let ui = settings_window();
        ui.set_show_databases(false);
        ui.set_show_history(true);
        ui.set_thumbnails_shown(true);
        ui.set_show_appearance(true);
        let height = |width| {
            ui.window().set_size(PhysicalSize::new(width, 420));
            slint::platform::update_timers_and_animations();
            draw_last();
            ui.get_page_content_height()
        };
        // at 640 the History limit's name takes a second line, and the description
        // of "Clear History" below it does too: each makes its own row taller
        let (wide, narrow) = (height(960), height(640));
        assert!(
            narrow - wide >= 2.0 * 14.0,
            "{narrow} px at the minimum width, {wide} px wider"
        );
    }

    /// A write that failed shows its reason on the page the change was made on, not only
    /// on Indexed folders, since the window stays open after it.
    #[test]
    fn a_failed_write_or_a_changed_file_error_does_not_move_the_page() {
        let ui = settings_window();
        ui.set_show_databases(false);
        ui.window().set_size(PhysicalSize::new(640, 420));
        slint::platform::update_timers_and_animations();
        draw_last();
        let (height, y) = (ui.get_page_content_height(), ui.get_page_y());
        for long in [false, true] {
            let text = if long {
                "could not write ".repeat(100)
            } else {
                "could not write".into()
            };
            ui.set_config_error(SharedString::from(text.as_str()));
            ui.set_external_error(SharedString::from(text.as_str()));
            slint::platform::update_timers_and_animations();
            draw_last();
            assert_eq!(
                ui.get_page_content_height(),
                height,
                "the page keeps its size"
            );
            assert_eq!(ui.get_page_y(), y, "the page stays where it was");
        }
    }

    /// The Transform line keeps the room of its note while the custom ID is shown, and an error
    /// is one line at any width: neither moves the rows below when it appears.
    #[test]
    fn a_note_or_an_error_on_the_transform_line_does_not_move_the_rows_below() {
        let height = |note: &str, error: &str| {
            let ui = settings_window();
            ui.window().set_size(PhysicalSize::new(640, 420));
            ui.set_show_databases(true);
            ui.set_lines(model(
                (0..30)
                    .map(|_| SettingsLine {
                        kind: LineKind::Transform,
                        custom_id_shown: true,
                        note: SharedString::from(note),
                        error: SharedString::from(error),
                        ..Default::default()
                    })
                    .collect(),
            ));
            slint::platform::update_timers_and_animations();
            draw_last();
            slint::platform::update_timers_and_animations();
            ui.get_page_content_height()
        };
        let quiet = height("", "");
        assert!(quiet > 420.0, "the lines overflow the window: {quiet}");
        assert_eq!(height("A note.", ""), quiet, "a note");
        assert_eq!(
            height("", &"does not match any Transform ".repeat(20)),
            quiet,
            "a long error"
        );
    }

    #[test]
    fn the_minimum_is_the_layouts_but_never_below_640_by_420() {
        let ui = settings_window();
        // nothing in the layout asks for more
        assert_eq!(ui.get_smallest_width(), 640.0);
        assert_eq!(ui.get_smallest_height(), 420.0);
    }

    /// Many Server categories and each banner at the minimum size: the category column scrolls
    /// instead of growing the window's minimum, and the page still fits. (Questions are dialogs
    /// now, not banners; the one banner left is the external config error.)
    #[test]
    fn many_categories_and_a_banner_do_not_grow_the_minimum_or_overflow() {
        let banners: [fn(&SettingsWindow); 1] =
            [|ui| ui.set_external_error(SharedString::from(LONG))];
        for banner in banners {
            let ui = settings_window();
            fill(&ui);
            ui.set_categories(model(
                (0..40)
                    .map(|n| CategoryRowData {
                        label: SharedString::from(format!("Server {n}")),
                        note: SharedString::from(LONG),
                        selected: n == 0,
                    })
                    .collect(),
            ));
            banner(&ui);
            slint::platform::update_timers_and_animations();
            assert_eq!(ui.get_smallest_width(), 640.0, "forty categories");
            // the banner takes height from the page, which still has some left
            ui.window().set_size(PhysicalSize::new(
                ui.get_smallest_width() as u32,
                ui.get_smallest_height() as u32,
            ));
            slint::platform::update_timers_and_animations();
            assert!(
                ui.get_page_height() >= 100.0,
                "page height {}",
                ui.get_page_height()
            );
            assert!(
                ui.get_page_content_width() <= ui.get_page_width() + 0.5,
                "content {} in a page of {}",
                ui.get_page_content_width(),
                ui.get_page_width()
            );
        }
    }

    /// The rows must not hold the window wide: the user can shrink it well below 750 px.
    #[test]
    fn the_rows_do_not_keep_the_window_wide() {
        let ui = settings_window();
        fill(&ui);
        slint::platform::update_timers_and_animations();
        assert!(
            ui.get_smallest_width() < 750.0,
            "minimum width with one-line rows: {}",
            ui.get_smallest_width()
        );
    }

    /// While a question's dialog is up a click on the Settings window brings the dialog forward
    /// (it may be behind) and reaches nothing under it; with no dialog it does neither.
    #[test]
    fn a_click_on_the_blocked_settings_window_raises_the_dialog() {
        let ui = settings_window();
        ui.window().set_size(PhysicalSize::new(960, 680));
        let raised = Rc::new(RefCell::new(0));
        let sink = raised.clone();
        ui.on_prompt_raise(move || *sink.borrow_mut() += 1);
        let click_at = |x: f32, y: f32| {
            let position = LogicalPosition::new(x, y);
            ui.window()
                .dispatch_event(WindowEvent::PointerMoved { position });
            ui.window().dispatch_event(WindowEvent::PointerPressed {
                position,
                button: slint::platform::PointerEventButton::Left,
            });
            ui.window().dispatch_event(WindowEvent::PointerReleased {
                position,
                button: slint::platform::PointerEventButton::Left,
            });
        };
        slint::platform::update_timers_and_animations();
        click_at(500.0, 300.0);
        assert_eq!(*raised.borrow(), 0, "no dialog, nothing to raise");
        ui.set_prompt_open(true);
        slint::platform::update_timers_and_animations();
        click_at(500.0, 300.0);
        assert_eq!(*raised.borrow(), 1);
    }

    /// The prefix and URL fields of a Web link shrink with the page: the Remove and Add buttons
    /// stay inside it (they were cut at the right edge when the fields kept their own minimum).
    #[test]
    fn the_web_link_rows_fit_the_page_at_the_minimum_width() {
        use WebLinkKind as W;
        let ui = settings_window();
        ui.set_web_link_lines(model(
            [W::Server, W::Heading, W::Row, W::AddForm, W::Status]
                .map(|kind| WebLinkLineData {
                    kind,
                    text: "Files".into(),
                    prefix: "/data".into(),
                    url: "https://files.example/".into(),
                    editable: true,
                    saving: true,
                    ..Default::default()
                })
                .to_vec(),
        ));
        ui.window().set_size(PhysicalSize::new(640, 420));
        slint::platform::update_timers_and_animations();
        draw_last();
        assert!(ui.get_page_width() > 0.0);
        assert!(
            ui.get_page_content_width() <= ui.get_page_width() + 0.5,
            "the Web links are {} px wide in a page of {} px",
            ui.get_page_content_width(),
            ui.get_page_width()
        );
    }

    /// A row's controls name their row, not the line it is on: lines move when
    /// the lists are read anew.
    #[test]
    fn a_web_link_field_hands_back_its_rows_id_not_its_line() {
        use WebLinkKind as W;
        let ui = settings_window();
        ui.window().set_size(PhysicalSize::new(640, 420));
        let typed = Rc::new(RefCell::new(Vec::new()));
        let log = typed.clone();
        ui.on_web_link_typed(move |row, _, _| log.borrow_mut().push(row));
        ui.set_web_link_lines(model(vec![
            WebLinkLineData {
                kind: W::Heading,
                ..Default::default()
            },
            WebLinkLineData {
                kind: W::Row,
                editable: true,
                focus_url: true,
                row_id: 42,
                ..Default::default()
            },
        ]));
        for _ in 0..3 {
            slint::platform::update_timers_and_animations();
            draw_last();
        }
        let text = SharedString::from("x");
        let window = ui.window();
        window.dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text });
        assert_eq!(*typed.borrow(), [42]);
    }

    /// Leaving a field of a Web link starts a store: saying so moves nothing (the focus rule).
    #[test]
    fn saying_that_the_web_links_are_saved_moves_nothing() {
        use WebLinkKind as W;
        let ui = settings_window();
        ui.window().set_size(PhysicalSize::new(640, 420));
        let height = |saving: bool| {
            ui.set_web_link_lines(model(
                [W::Heading, W::AddForm, W::Status, W::TestPath]
                    .into_iter()
                    // enough rows that the page scrolls, so its height is its content's
                    .chain([W::Row; 20])
                    .map(|kind| WebLinkLineData {
                        kind,
                        editable: true,
                        saving: saving && kind == W::Status,
                        ..Default::default()
                    })
                    .collect::<Vec<_>>(),
            ));
            slint::platform::update_timers_and_animations();
            draw_last();
            ui.get_page_content_height()
        };
        let idle = height(false);
        assert!(idle > 1000.0, "the page scrolls: {idle}");
        assert_eq!(height(true), idle);
    }

    /// At the minimum width the page still fits.
    #[test]
    fn the_page_fits_at_the_minimum_width() {
        let ui = settings_window();
        fill(&ui);
        ui.window().set_size(PhysicalSize::new(640, 420));
        slint::platform::update_timers_and_animations();
        assert!(ui.get_page_content_width() <= ui.get_page_width() + 0.5);
    }
}

/// Selecting a Hit shows the Action bar, and opening the Preview shows a long name: neither
/// raises the window's minimum, so the window never changes size by itself.
#[test]
fn selecting_a_hit_or_previewing_it_does_not_change_the_windows_minimum() {
    let ui = main_window();
    ui.set_preview_open(true);
    slint::platform::update_timers_and_animations();
    drawn_main_window();
    let (width, height) = (ui.get_smallest_width(), ui.get_smallest_height());
    ui.set_status_selection("1 of 2,000 selected".into());
    ui.set_actions(ModelRc::from(Rc::new(VecModel::from(
        [
            "Open",
            "Open folder",
            "Copy path",
            "Copy name",
            "Show in file manager",
            "Properties",
            "Open in browser",
            "Delete",
        ]
        .map(action)
        .to_vec(),
    ))));
    slint::platform::update_timers_and_animations();
    drawn_main_window();
    assert_eq!(
        ui.get_smallest_width(),
        width,
        "the Action bar is not wider"
    );
    assert_eq!(
        ui.get_smallest_height(),
        height,
        "the Action bar is not taller"
    );
    ui.set_preview_has_target(true);
    ui.set_preview_name("a-very-long-file-name-without-any-break-in-it-at-all.tar.gz".into());
    ui.set_preview_details("1,234,567 bytes, modified yesterday, in a folder far away".into());
    slint::platform::update_timers_and_animations();
    drawn_main_window();
    assert_eq!(ui.get_smallest_width(), width, "the Preview is not wider");
    assert_eq!(
        ui.get_smallest_height(),
        height,
        "the Preview is not taller"
    );
}

/// The Action bar's buttons are drawn and clickable: at the default size and at the smallest.
#[test]
fn the_action_bars_buttons_can_be_clicked_at_the_default_and_the_smallest_width() {
    for width in [1200u32, 700] {
        let ui = main_window();
        ui.window().set_size(PhysicalSize::new(width, 750));
        ui.set_status_selection("1 of 2 selected".into());
        ui.set_actions(ModelRc::from(Rc::new(VecModel::from(
            ["Open", "Copy path", "Properties"].map(action).to_vec(),
        ))));
        slint::platform::update_timers_and_animations();
        drawn_main_window();
        assert!(
            ui.get_action_buttons_width() >= 100.0,
            "width {width}: the buttons have {} px",
            ui.get_action_buttons_width()
        );
        let invoked = Rc::new(RefCell::new(Vec::<i32>::new()));
        let sink = invoked.clone();
        ui.on_action_invoked(move |i| sink.borrow_mut().push(i));
        // The bar is somewhere in the bottom of the window: click along its left end.
        for y in (500..750_i32).step_by(4) {
            for x in (20..width as i32 - 20).step_by(10) {
                click(&ui, x as f32, y as f32);
            }
        }
        assert!(
            invoked.borrow().contains(&0),
            "width {width}: no click reached the first button: {:?}",
            invoked.borrow()
        );
    }
}

#[test]
fn the_main_windows_minimum_comes_from_its_layout_and_is_below_its_default() {
    let ui = main_window();
    assert!(ui.get_smallest_width() > 0.0 && ui.get_smallest_width() < 1200.0);
    assert!(ui.get_smallest_height() > 0.0 && ui.get_smallest_height() < 750.0);
}

#[test]
fn at_the_main_windows_minimum_the_query_field_and_the_name_column_stay_usable() {
    let ui = main_window();
    ui.window().set_size(PhysicalSize::new(
        ui.get_smallest_width().ceil() as u32,
        ui.get_smallest_height().ceil() as u32,
    ));
    slint::platform::update_timers_and_animations();
    assert!(
        ui.get_query_field_width() >= 160.0,
        "the Query field is {} px wide",
        ui.get_query_field_width()
    );
    // the widest case: the Source column shown, the Preview pane closed
    let list = ui.get_list_width() - locate64_gui::render::LIST_GUTTER_PX;
    let widths = locate64_gui::render::column_widths(list, true, 0);
    assert!(widths.name >= 80.0, "the Name column is {} px", widths.name);
    assert!(ui.get_smallest_height() >= 280.0);
}

#[test]
fn the_save_search_star_is_drawn_whole_and_centred_in_its_button() {
    let ui = main_window();
    ui.set_can_save(true);
    slint::platform::update_timers_and_animations();
    slint::platform::update_timers_and_animations();
    let px = drawn_main_window();
    let (x, y) = (ui.get_star_x() as i32, ui.get_star_y() as i32);
    let (w, h) = (ui.get_star_box_width() as i32, 32);
    // the dark pixels of the icon, inside the button's own outline
    let (mut left, mut right) = (i32::MAX, i32::MIN);
    for py in y + 4..y + h - 4 {
        for pxx in x + 2..x + w - 2 {
            let (r, g, b) = px[py as usize * 1200 + pxx as usize];
            if (r as u32 + g as u32 + b as u32) < 450 {
                left = left.min(pxx - x);
                right = right.max(pxx - x);
            }
        }
    }
    assert!(left <= right, "no icon in the button");
    assert!(
        right - left >= 11,
        "the star is cut: {left}..{right} of {w}"
    );
    let (before, after) = (left, w - 1 - right);
    assert!(
        (before - after).abs() <= 2,
        "the star sits off-centre: {before} px left of it, {after} right (box {w})"
    );
}

/// The brightness (sum of the channels, 765 white) of the pixel on the middle of a button's left
/// edge (its top edge lies under the Query field's border), in the window drawn over white.
fn left_edge_brightness(ui: &MainWindow, x: f32, y: f32) -> u32 {
    use slint::platform::software_renderer::PremultipliedRgbaColor;
    let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
    let white = PremultipliedRgbaColor {
        red: 255,
        green: 255,
        blue: 255,
        alpha: 255,
    };
    let mut buf = vec![white; 1200 * 750];
    window.draw_if_needed(|r| {
        r.render(&mut buf, 1200);
    });
    let _ = ui;
    let p = buf[(y as usize + 16) * 1200 + x as usize];
    p.red as u32 + p.green as u32 + p.blue as u32
}

/// The window drawn over white: 1200 x 750 pixels as (red, green, blue).
fn drawn_main_window() -> Vec<(u8, u8, u8)> {
    use slint::platform::software_renderer::PremultipliedRgbaColor;
    let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
    let white = PremultipliedRgbaColor {
        red: 255,
        green: 255,
        blue: 255,
        alpha: 255,
    };
    let mut buf = vec![white; 1200 * 750];
    window.draw_if_needed(|r| {
        r.render(&mut buf, 1200);
    });
    buf.iter().map(|p| (p.red, p.green, p.blue)).collect()
}

/// A disabled button is outlined as faintly as an enabled one, corners included: the four
/// corners of its box show no mark of the standard style's own (dark) outline, in both themes.
#[test]
fn the_corners_of_a_disabled_button_show_no_dark_outline_in_either_theme() {
    for dark in [false, true] {
        let ui = main_window();
        ui.set_dark(dark);
        ui.set_can_save(false);
        slint::platform::update_timers_and_animations();
        slint::platform::update_timers_and_animations();
        let px = drawn_main_window();
        let at = |x: i32, y: i32| {
            let (r, g, b) = px[y as usize * 1200 + x as usize];
            r as i32 + g as i32 + b as i32
        };
        let (x, y) = (ui.get_star_x() as i32, ui.get_star_y() as i32);
        let (w, h) = (ui.get_star_box_width() as i32, 32);
        // the surface beside the button, just outside its box
        let surface = at(x - 4, y + h + 2);
        for (cx, cy) in [(0, h - 1), (w - 1, h - 1)] {
            let sign = if cx == 0 { 1 } else { -1 };
            for dx in 0..3 {
                for dy in 0..3 {
                    let v = at(x + cx + sign * dx, y + cy - dy);
                    assert!(
                        (v - surface).abs() <= 60,
                        "dark={dark}: corner pixel ({dx},{dy}) of the box at ({x},{y}) is {v}, the surface {surface}"
                    );
                }
            }
        }
    }
}

#[test]
fn a_disabled_button_has_no_darker_border_than_an_enabled_one_in_the_light_theme() {
    let ui = main_window();
    ui.set_can_save(false);
    slint::platform::update_timers_and_animations();
    let disabled = left_edge_brightness(&ui, ui.get_star_x(), ui.get_star_y());
    let enabled = left_edge_brightness(&ui, ui.get_gear_x(), ui.get_gear_y());
    assert!(
        disabled + 100 >= enabled,
        "disabled edge {disabled}, enabled edge {enabled}"
    );
}

/// The text fields of the Databases section write when they are left: Return and losing the focus
/// commit, and what the model shows back does not disturb the field being typed in.
mod settings_fields {
    use super::*;
    use slint::Model;
    use slint::platform::Key;
    use ui::{LineKind, SettingsLine, SettingsWindow};

    struct Page {
        ui: SettingsWindow,
        lines: Rc<VecModel<SettingsLine>>,
        edits: Rc<RefCell<Vec<(i32, String)>>>,
        commits: Rc<RefCell<Vec<i32>>>,
    }

    fn line(kind: LineKind, text: &str) -> SettingsLine {
        SettingsLine {
            kind,
            text: text.into(),
            custom_id_shown: true,
            ..Default::default()
        }
    }

    fn page(rows: Vec<SettingsLine>) -> Page {
        match slint::platform::set_platform(Box::new(Headless)) {
            Ok(()) | Err(slint::platform::SetPlatformError::AlreadySet) => {}
            Err(e) => panic!("platform: {e}"),
        }
        let ui = SettingsWindow::new().unwrap();
        ui.window().set_size(PhysicalSize::new(960, 680));
        ui.show().unwrap();
        ui.set_show_databases(true);
        let lines = Rc::new(VecModel::from(rows));
        ui.set_lines(ModelRc::from(lines.clone()));
        let edits = Rc::new(RefCell::new(Vec::new()));
        let sink = edits.clone();
        ui.on_line_edited(move |i, t| sink.borrow_mut().push((i, t.to_string())));
        let commits = Rc::new(RefCell::new(Vec::new()));
        let sink = commits.clone();
        ui.on_line_committed(move |i| sink.borrow_mut().push(i));
        let page = Page {
            ui,
            lines,
            edits,
            commits,
        };
        page.settle();
        page
    }

    impl Page {
        fn settle(&self) {
            use slint::platform::software_renderer::Rgb565Pixel;
            slint::platform::update_timers_and_animations();
            let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
            let mut buf = vec![Rgb565Pixel(0); 960 * 680];
            window.draw_if_needed(|r| {
                r.render(&mut buf, 960);
            });
            slint::platform::update_timers_and_animations();
        }

        /// What the window shows.
        fn frame(&self) -> Vec<u16> {
            use slint::platform::software_renderer::Rgb565Pixel;
            let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
            let mut buf = vec![Rgb565Pixel(0); 960 * 680];
            window.request_redraw();
            window.draw_if_needed(|r| {
                r.render(&mut buf, 960);
            });
            buf.iter().map(|p| p.0).collect()
        }

        fn key(&self, key: impl Into<SharedString>) {
            let t = key.into();
            let w = self.ui.window();
            w.dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
            w.dispatch_event(WindowEvent::KeyReleased { text: t });
            self.settle();
        }

        /// Tabs until typing a letter reaches a field of the page.
        fn focus_a_field(&self) {
            for _ in 0..6 {
                self.key(Key::Tab);
                self.key("x");
                if !self.edits.borrow().is_empty() {
                    self.key(Key::Backspace);
                    self.edits.borrow_mut().clear();
                    return;
                }
            }
            panic!("no field was reached");
        }
    }

    const FIELDS: [(LineKind, &str); 5] = [
        (LineKind::DatabaseName, "docs"),
        (LineKind::ScanPath, "/data/docs"),
        (LineKind::PublishedPath, "/pub/docs"),
        (LineKind::Exclude, "**/.git"),
        (LineKind::Transform, "und-t"),
    ];

    #[test]
    fn return_commits_each_text_field() {
        for (kind, text) in FIELDS {
            let p = page(vec![line(kind, text)]);
            p.focus_a_field();
            p.key("z");
            assert!(
                p.commits.borrow().is_empty(),
                "{text}: typing is not committing"
            );
            p.key(Key::Return);
            assert_eq!(*p.commits.borrow(), [0], "{text}: Return commits");
        }
    }

    #[test]
    fn leaving_each_text_field_commits_it() {
        for (kind, text) in FIELDS {
            let p = page(vec![line(kind, text)]);
            p.focus_a_field();
            p.key("z");
            assert!(p.commits.borrow().is_empty());
            p.key(Key::Tab);
            assert_eq!(*p.commits.borrow(), [0], "{text}: losing the focus commits");
        }
    }

    #[test]
    fn the_text_and_cursor_survive_the_model_showing_the_rows_again() {
        let p = page(vec![line(LineKind::ScanPath, "/data")]);
        p.focus_a_field();
        p.key("a");
        p.key("b");
        p.key(Key::LeftArrow);
        // the model answers: the typed text on the line, and a note appears
        let typed = p.edits.borrow().last().unwrap().1.clone();
        let mut row = line(LineKind::ScanPath, &typed);
        row.note = "something".into();
        p.lines.set_row_data(0, row);
        p.settle();
        p.key("X");
        assert_eq!(p.edits.borrow().last().unwrap().1, "aXb");
    }

    #[test]
    fn the_focus_stays_with_its_row_when_rows_come_in_before_it() {
        use locate64_gui::rows::sync_keyed_rows;
        let p = page(vec![
            line(LineKind::ScanPath, "/a"),
            line(LineKind::ScanPath, "/b"),
        ]);
        p.focus_a_field();
        // find the field that has the focus: type, see which row it edits
        p.key("q");
        let (at, _) = p
            .edits
            .borrow()
            .last()
            .cloned()
            .expect("a field has the focus");
        p.edits.borrow_mut().clear();
        // a row comes in before the focused one (the file changed)
        let mut old: Vec<u32> = vec![1, 2];
        let rows = |k: &[u32]| -> Vec<(u32, SettingsLine)> {
            k.iter()
                .map(|k| (*k, line(LineKind::ScanPath, &format!("/{k}"))))
                .collect()
        };
        // the rows' texts as typed so far
        let typed = p.lines.row_data(at as usize).unwrap().text;
        let mut now = rows(&[0, 1, 2]);
        now[(at + 1) as usize].1.text = typed.clone();
        old = sync_keyed_rows(&p.lines, &old, now);
        assert_eq!(old, [0, 1, 2]);
        p.settle();
        p.key("w");
        assert_eq!(
            p.edits.borrow().last().map(|e| e.0),
            Some(at + 1),
            "the same field still has the focus, now one row down"
        );
    }

    fn counted(set: impl FnOnce(Box<dyn FnMut()>)) -> Rc<std::cell::Cell<u32>> {
        let count = Rc::new(std::cell::Cell::new(0));
        let sink = count.clone();
        set(Box::new(move || sink.set(sink.get() + 1)));
        count
    }

    fn close_requests(p: &Page) -> Rc<std::cell::Cell<u32>> {
        counted(|f| {
            let f = RefCell::new(f);
            p.ui.on_close_requested(move || (f.borrow_mut())());
        })
    }

    #[test]
    fn esc_asks_to_close_a_window_just_opened_and_one_with_the_keyboard_in_a_field() {
        let p = page(vec![line(LineKind::ScanPath, "/a")]);
        let asked = close_requests(&p);
        p.key(Key::Escape);
        assert_eq!(asked.get(), 1, "nothing was clicked yet");
        p.focus_a_field();
        p.key(Key::Escape);
        assert_eq!(asked.get(), 2, "from a field");
    }

    #[test]
    fn esc_still_asks_after_the_window_takes_the_keyboard_back_from_a_row_that_is_gone() {
        let p = page(vec![line(LineKind::ScanPath, "/a")]);
        let asked = close_requests(&p);
        p.focus_a_field();
        p.lines.set_vec(Vec::new());
        p.settle();
        p.ui.invoke_take_keyboard();
        p.key(Key::Escape);
        assert_eq!(asked.get(), 1);
    }

    #[test]
    fn the_footer_button_is_pressed_as_close_and_as_save() {
        let p = page(Vec::new());
        let pressed = counted(|f| {
            let f = RefCell::new(f);
            p.ui.on_footer_pressed(move || (f.borrow_mut())());
        });
        for (label, save) in [("Close", false), ("Save", true)] {
            p.ui.set_footer_label(label.into());
            p.ui.set_footer_save(save);
            p.settle();
            let before = pressed.get();
            // the footer's button sits at the bottom right of the window
            let at = LogicalPosition::new(960.0 - 40.0, 680.0 - 24.0);
            let w = p.ui.window();
            w.dispatch_event(WindowEvent::PointerMoved { position: at });
            w.dispatch_event(WindowEvent::PointerPressed {
                position: at,
                button: slint::platform::PointerEventButton::Left,
            });
            w.dispatch_event(WindowEvent::PointerReleased {
                position: at,
                button: slint::platform::PointerEventButton::Left,
            });
            p.settle();
            assert_eq!(pressed.get(), before + 1, "{label}");
        }
    }

    #[test]
    fn a_refused_save_never_reads_saved() {
        use ui::MarkData;
        let row = |saving, saved| SettingsLine {
            mark: MarkData { saving, saved },
            ..line(LineKind::ScanPath, "/a")
        };
        let p = page(vec![row(false, false)]);
        let plain = p.frame();
        p.lines.set_row_data(0, row(true, false));
        p.settle();
        assert!(p.frame() != plain, "Saving… is drawn");
        // refused: the model drops the mark
        p.lines.set_row_data(0, row(false, false));
        p.settle();
        assert!(p.frame() == plain, "nothing is left to read");
        // a save that did happen fades out
        p.lines.set_row_data(0, row(false, true));
        p.settle();
        p.lines.set_row_data(0, row(false, false));
        p.settle();
        assert!(p.frame() != plain, "still fading");
    }

    #[test]
    fn the_footer_button_keeps_the_keyboard_when_save_becomes_close() {
        // how many Tabs it is to the button, which pressing it would give up
        let at_save = || {
            let p = page(Vec::new());
            p.ui.set_footer_label("Save".into());
            p.ui.set_footer_save(true);
            p.settle();
            let pressed = counted(|f| {
                let f = RefCell::new(f);
                p.ui.on_footer_pressed(move || (f.borrow_mut())());
            });
            (p, pressed)
        };
        let tabs = (1..40)
            .find(|&n| {
                let (p, pressed) = at_save();
                (0..n).for_each(|_| p.key(Key::Tab));
                p.key(Key::Return);
                pressed.get() == 1
            })
            .expect("Tab reaches the footer's button");
        let (p, pressed) = at_save();
        let asked = close_requests(&p);
        (0..tabs).for_each(|_| p.key(Key::Tab));
        // the field left on the way is written
        p.ui.set_footer_label("Close".into());
        p.ui.set_footer_save(false);
        p.settle();
        p.key(Key::Return);
        assert_eq!(pressed.get(), 1, "the button still has the keyboard");
        let (p, _) = at_save();
        let asked_after = close_requests(&p);
        (0..tabs).for_each(|_| p.key(Key::Tab));
        p.ui.set_footer_save(false);
        p.settle();
        p.key(Key::Escape);
        assert_eq!((asked.get(), asked_after.get()), (0, 1), "Esc is heard");
    }

    #[test]
    fn the_close_question_leaves_the_keyboard_in_the_field() {
        // a field that loses the keyboard commits, and Discard would be too late
        let p = page(vec![line(LineKind::ScanPath, "/a")]);
        p.focus_a_field();
        p.ui.set_close_asked(true);
        p.ui.set_prompt_open(true);
        p.settle();
        assert!(p.commits.borrow().is_empty());
        p.ui.set_prompt_open(false);
        p.settle();
        p.key("k");
        assert!(!p.edits.borrow().is_empty(), "still in the field");
    }

    #[test]
    fn a_click_on_the_page_leaves_the_keyboard_in_the_field() {
        let p = page(vec![line(LineKind::ScanPath, "/a")]);
        p.focus_a_field();
        let at = LogicalPosition::new(100.0, 560.0);
        let w = p.ui.window();
        w.dispatch_event(WindowEvent::PointerMoved { position: at });
        w.dispatch_event(WindowEvent::PointerPressed {
            position: at,
            button: slint::platform::PointerEventButton::Left,
        });
        w.dispatch_event(WindowEvent::PointerReleased {
            position: at,
            button: slint::platform::PointerEventButton::Left,
        });
        p.settle();
        assert!(p.commits.borrow().is_empty());
    }

    #[test]
    fn marks_and_their_fading_move_nothing() {
        use ui::MarkData;
        let rows = |mark: MarkData| {
            [
                LineKind::DatabaseName,
                LineKind::ScanPath,
                LineKind::PublishedPath,
                LineKind::Exclude,
                LineKind::Transform,
                LineKind::DatabaseTools,
                LineKind::RootGlobal,
                LineKind::GlobalHeader,
            ]
            .map(|kind| SettingsLine {
                mark: mark.clone(),
                ..line(kind, "x")
            })
            .to_vec()
        };
        let none = MarkData {
            saving: false,
            saved: false,
        };
        let p = page(rows(none.clone()));
        p.ui.set_show_schedule(true);
        p.ui.set_schedule_controls(true);
        p.ui.set_show_appearance(true);
        p.ui.set_show_history(true);
        p.settle();
        let height = p.ui.get_page_content_height();
        let width = p.ui.get_page_content_width();
        for mark in [
            MarkData {
                saving: true,
                saved: false,
            },
            MarkData {
                saving: false,
                saved: true,
            },
            none,
        ] {
            p.lines.set_vec(rows(mark.clone()));
            p.ui.set_theme_mark(mark.clone());
            p.ui.set_language_mark(mark.clone());
            p.ui.set_history_mark(mark.clone());
            p.ui.set_schedule_mark(mark.clone());
            p.settle();
            assert_eq!(p.ui.get_page_content_height(), height, "{mark:?}");
            assert_eq!(p.ui.get_page_content_width(), width, "{mark:?}");
        }
    }
}

/// The question dialogs: Esc cancels wherever the keyboard is, a dialog shown again starts with
/// the keyboard on its first field (or the text), and the Settings page's focus return and
/// modality reach the right controls.
mod prompt_dialogs {
    use super::*;
    use slint::platform::Key;
    use ui::*;

    fn platform() {
        match slint::platform::set_platform(Box::new(Headless)) {
            Ok(()) | Err(slint::platform::SetPlatformError::AlreadySet) => {}
            Err(e) => panic!("platform: {e}"),
        }
    }

    fn key_in(window: &slint::Window, key: impl Into<SharedString>) {
        let t = key.into();
        window.dispatch_event(WindowEvent::KeyPressed { text: t.clone() });
        window.dispatch_event(WindowEvent::KeyReleased { text: t });
    }

    fn counter() -> Rc<RefCell<u32>> {
        Rc::new(RefCell::new(0))
    }

    fn data(with_field: bool) -> PromptData {
        PromptData {
            title_text: "Title".into(),
            text: "Delete it?".into(),
            action_text: "Delete".into(),
            alt_text: "Delete more".into(),
            cancel_text: "Cancel".into(),
            field1_label: if with_field { "Name".into() } else { "".into() },
            ..Default::default()
        }
    }

    /// Every kind of question, at the sizes a window system may give.
    fn questions() -> Vec<(&'static str, PromptData)> {
        let fingerprint = "ab01cd23ef45".repeat(6)[..64].to_string();
        let long = "The Server at https://files.example.test presents a certificate that locate64 \
            does not know. Trust it only if the fingerprint below is the one the Server's owner \
            gave you, and remember the choice is kept with the Server.";
        let base = PromptData {
            title_text: "Title".into(),
            action_text: "Trust Certificate".into(),
            cancel_text: "Cancel".into(),
            ..Default::default()
        };
        vec![
            ("short", PromptData { text: "Delete it?".into(), ..base.clone() }),
            ("long", PromptData { text: long.into(), ..base.clone() }),
            (
                "fingerprint",
                PromptData { text: long.into(), detail: fingerprint.into(), ..base.clone() },
            ),
            (
                "long url",
                PromptData {
                    text: "Remove https://a-very-long-server-name.subdomain.example.test/with/a/long/path/that/has/no/spaces/at/all?"
                        .into(),
                    ..base.clone()
                },
            ),
            (
                "field",
                PromptData {
                    text: "Name the new user.".into(),
                    field1_label: "Name".into(),
                    field2_label: "Password".into(),
                    error: "That name is taken, and this line is long enough to wrap once more.".into(),
                    ..base.clone()
                },
            ),
        ]
    }

    /// Lays the dialog out: what an `if` switched on exists after a draw.
    fn lay_out(ui: &slint::Window) {
        use slint::platform::software_renderer::Rgb565Pixel;
        let size = ui.size();
        slint::platform::update_timers_and_animations();
        let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
        let mut buf = vec![Rgb565Pixel(0); (size.width * size.height) as usize];
        for _ in 0..2 {
            window.draw_if_needed(|r| {
                r.render(&mut buf, size.width as usize);
            });
        }
    }

    /// The corner pixel of the dialog as drawn now.
    fn corner(ui: &slint::Window) -> u16 {
        use slint::platform::software_renderer::Rgb565Pixel;
        let size = ui.size();
        slint::platform::update_timers_and_animations();
        let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
        let mut buf = vec![Rgb565Pixel(0); (size.width * size.height) as usize];
        for _ in 0..2 {
            window.draw_if_needed(|r| {
                r.render(&mut buf, size.width as usize);
            });
        }
        buf[(size.width * 2 + 2) as usize].0
    }

    /// The question with three buttons needs more than the preferred width; it does so on every
    /// showing, not only the first.
    #[test]
    fn a_question_with_three_buttons_is_as_wide_as_its_buttons_every_time_it_is_shown() {
        platform();
        let ui = ChoicePromptDialog::new().unwrap();
        ui.set_data(PromptData {
            title_text: "Remove Server".into(),
            text: "Remove it?".into(),
            action_text: "Remove Server".into(),
            alt_text: "Remove Server and delete its Index".into(),
            cancel_text: "Cancel".into(),
            ..Default::default()
        });
        let showing = |ui: &ChoicePromptDialog| {
            locate64_gui::window_fit::fit_to_content(ui.window(), ui.get_wanted_width(), || {
                ui.get_wanted_height()
            });
            ui.show().unwrap();
            locate64_gui::window_fit::fit_to_content(ui.window(), ui.get_wanted_width(), || {
                ui.get_wanted_height()
            });
            lay_out(ui.window());
            ui.window().size()
        };
        let first = showing(&ui);
        let smallest = ui.get_smallest_width();
        assert!(
            smallest > 440.0,
            "the buttons need more than 440: {smallest}"
        );
        assert!(
            first.width as f32 >= smallest,
            "{first:?} against {smallest}"
        );
        ui.hide().unwrap();
        let second = showing(&ui);
        assert_eq!(second, first, "the second showing is as wide as the first");
        assert!(second.width as f32 >= ui.get_smallest_width());
    }

    /// A question that is up when the theme changes follows it.
    #[test]
    fn a_question_that_is_up_follows_a_change_of_the_theme() {
        platform();
        let plain = PromptDialog::new().unwrap();
        plain.set_data(data(false));
        plain.show().unwrap();
        plain
            .window()
            .set_size(slint::LogicalSize::new(440.0, 200.0));
        let light = corner(plain.window());
        plain.set_dark(true);
        let dark = corner(plain.window());
        assert_ne!(light, dark, "the plain question stays in the old theme");
        plain.set_dark(false);
        assert_eq!(corner(plain.window()), light);
        let choice = ChoicePromptDialog::new().unwrap();
        choice.set_data(data(false));
        choice.show().unwrap();
        choice
            .window()
            .set_size(slint::LogicalSize::new(440.0, 200.0));
        let light = corner(choice.window());
        choice.set_dark(true);
        assert_ne!(
            light,
            corner(choice.window()),
            "the choice question stays in the old theme"
        );
    }

    #[test]
    fn a_question_wants_a_height_that_fits_its_content_and_its_buttons_stay_natural() {
        platform();
        for (name, data) in questions() {
            let ui = PromptDialog::new().unwrap();
            ui.set_data(data);
            ui.show().unwrap();
            for width in [440.0, 560.0] {
                locate64_gui::window_fit::fit_to_content(ui.window(), width, || {
                    ui.get_wanted_height()
                });
                lay_out(ui.window());
                let wanted = ui.get_wanted_height();
                assert!(wanted < 350.0, "{name} at {width}: {wanted}");
                ui.window().set_size(slint::LogicalSize::new(width, wanted));
                lay_out(ui.window());
                let natural = ui.get_button_height();
                assert!(natural > 0.0 && natural < 50.0, "{name}: {natural}");
                for taller in [wanted * 2.0, 900.0] {
                    ui.window().set_size(slint::LogicalSize::new(width, taller));
                    lay_out(ui.window());
                    assert_eq!(
                        ui.get_button_height(),
                        natural,
                        "{name} at {width}x{taller}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_fingerprint_without_spaces_does_not_widen_the_window_and_is_shown_whole() {
        platform();
        let (_, data) = questions()
            .into_iter()
            .find(|(n, _)| *n == "fingerprint")
            .unwrap();
        let ui = PromptDialog::new().unwrap();
        ui.set_data(data.clone());
        ui.show().unwrap();
        assert!(
            ui.get_smallest_width() <= 440.0,
            "{}",
            ui.get_smallest_width()
        );
        // wrapped, it takes more height than without it
        locate64_gui::window_fit::fit_to_content(ui.window(), 440.0, || ui.get_wanted_height());
        lay_out(ui.window());
        let with = ui.get_wanted_height();
        ui.set_data(PromptData {
            detail: "".into(),
            ..data
        });
        lay_out(ui.window());
        assert!(with > ui.get_wanted_height() + 20.0);
    }

    #[test]
    fn a_choice_dialog_fits_its_content_too() {
        platform();
        for (name, data) in questions() {
            let ui = ChoicePromptDialog::new().unwrap();
            ui.set_data(PromptData {
                alt_text: "Remove and delete the Index".into(),
                ..data
            });
            ui.show().unwrap();
            locate64_gui::window_fit::fit_to_content(ui.window(), 440.0, || ui.get_wanted_height());
            lay_out(ui.window());
            let wanted = ui.get_wanted_height();
            assert!(wanted < 350.0, "{name}: {wanted}");
            ui.window().set_size(slint::LogicalSize::new(440.0, wanted));
            lay_out(ui.window());
            let natural = ui.get_button_height();
            ui.window().set_size(slint::LogicalSize::new(440.0, 900.0));
            lay_out(ui.window());
            assert!(
                natural < 50.0 && ui.get_button_height() == natural,
                "{name}"
            );
        }
    }

    #[test]
    fn the_other_dialogs_with_wrapped_text_keep_their_buttons_natural_too() {
        platform();
        let confirm = ui::ConfirmWindow::new().unwrap();
        confirm.set_question(
            "Open https://a-link.example.test/with/a/long/path in the browser? "
                .repeat(3)
                .into(),
        );
        confirm.show().unwrap();
        confirm
            .window()
            .set_size(slint::LogicalSize::new(320.0, 200.0));
        lay_out(confirm.window());
        let natural = confirm.get_button_height();
        confirm
            .window()
            .set_size(slint::LogicalSize::new(320.0, 800.0));
        lay_out(confirm.window());
        assert!(natural < 50.0 && confirm.get_button_height() == natural);
        let first = ui::FirstRunWindow::new().unwrap();
        first.set_intro("Set up locate64 for this account. ".repeat(4).into());
        first.set_offer_protocol(true);
        first.set_protocol_text("Open locate64:// links".into());
        first.set_offer_schedule(true);
        first.set_schedule_text("Update the index every night".into());
        first.show().unwrap();
        first
            .window()
            .set_size(slint::LogicalSize::new(420.0, 300.0));
        lay_out(first.window());
        let natural = first.get_button_row_height();
        first
            .window()
            .set_size(slint::LogicalSize::new(420.0, 900.0));
        lay_out(first.window());
        assert!(natural < 50.0 && first.get_button_row_height() == natural);
    }

    /// A window shown again for other content, and left at another size meanwhile, is sized to
    /// its new content.
    #[test]
    fn a_dialog_shown_again_is_sized_to_its_new_content() {
        platform();
        let all = questions();
        let ui = PromptDialog::new().unwrap();
        ui.set_data(all[2].1.clone());
        ui.show().unwrap();
        let told = counter();
        let sink = told.clone();
        let weak = ui.as_weak();
        ui.on_wanted_height_changed(move || {
            *sink.borrow_mut() += 1;
            let ui = weak.upgrade().unwrap();
            locate64_gui::window_fit::follow_height(ui.window(), ui.get_wanted_height());
        });
        locate64_gui::window_fit::fit_to_content(ui.window(), 440.0, || ui.get_wanted_height());
        lay_out(ui.window());
        let tall = ui.get_wanted_height();
        // the user (or an X window without a window manager) leaves it huge
        ui.window().set_size(slint::LogicalSize::new(725.0, 1014.0));
        ui.hide().unwrap();
        ui.set_data(all[0].1.clone());
        locate64_gui::window_fit::fit_to_content(ui.window(), 440.0, || ui.get_wanted_height());
        ui.show().unwrap();
        lay_out(ui.window());
        let size = ui.window().size();
        assert_eq!(size.width, 440);
        assert!(
            (size.height as f32) < tall - 40.0,
            "{size:?} against {tall}"
        );
        assert!(*told.borrow() >= 1, "the window follows the content");
    }

    /// An Add Server dialog the user enlarged opens at its step's size the next time.
    #[test]
    fn the_add_server_dialog_opens_at_the_size_of_its_step_after_being_enlarged() {
        platform();
        let ui = AddServerDialog::new().unwrap();
        ui.set_opened(1);
        ui.show().unwrap();
        locate64_gui::window_fit::fit_to_content(ui.window(), ui.get_wanted_width(), || {
            ui.get_wanted_height()
        });
        lay_out(ui.window());
        let first = ui.window().size();
        ui.window().set_size(slint::LogicalSize::new(600.0, 500.0));
        ui.hide().unwrap();
        locate64_gui::window_fit::fit_to_content(ui.window(), ui.get_wanted_width(), || {
            ui.get_wanted_height()
        });
        ui.show().unwrap();
        locate64_gui::window_fit::fit_to_content(ui.window(), ui.get_wanted_width(), || {
            ui.get_wanted_height()
        });
        lay_out(ui.window());
        assert_eq!(ui.window().size(), first);
    }

    /// The sign-in step of a guest Server's "Sign in": it opens connecting, then the offers come.
    /// The window follows the step after the callback that says so, never from inside it: a
    /// window resized while its frame is prepared shows that frame at the old size on Wayland
    /// (the offers cut off, the rest unpainted) until something else redraws it. The headless
    /// platform draws no stale frame, so this holds the order, and the hand check the picture.
    #[test]
    fn the_sign_in_step_is_followed_on_the_turn_after_its_height_changes() {
        platform();
        let ui = AddServerDialog::new().unwrap();
        let inside = Rc::new(RefCell::new(Vec::<u32>::new()));
        let (sink, weak) = (inside.clone(), ui.as_weak());
        ui.on_wanted_height_changed(move || {
            let ui = weak.upgrade().unwrap();
            locate64_gui::window_fit::follow_height_soon(&ui, AddServerDialog::get_wanted_height);
            sink.borrow_mut().push(ui.window().size().height);
        });
        ui.set_step(1);
        ui.set_server("https://l64.example.test".into());
        ui.set_opened(1);
        ui.show().unwrap();
        locate64_gui::window_fit::fit_to_content(ui.window(), ui.get_wanted_width(), || {
            ui.get_wanted_height()
        });
        lay_out(ui.window());
        let connecting = ui.window().size().height;
        inside.borrow_mut().clear();
        ui.set_step(2);
        ui.set_password_offered(true);
        ui.set_sso_offered(true);
        ui.set_token_note("The token is kept in the system keychain.".into());
        for _ in 0..3 {
            // the follow is a timer: it runs before the size is read for drawing
            slint::platform::update_timers_and_animations();
            lay_out(ui.window());
        }
        assert!(
            !inside.borrow().is_empty(),
            "the height change was not told"
        );
        assert!(
            inside.borrow().iter().all(|h| *h == connecting),
            "resized inside the callback: {:?} from {connecting}",
            inside.borrow()
        );
        let h = ui
            .window()
            .size()
            .to_logical(ui.window().scale_factor())
            .height;
        assert!(h > connecting as f32, "{h} after {connecting}");
        assert!(
            h + 0.5 >= ui.get_wanted_height(),
            "cut off: {h} < {}",
            ui.get_wanted_height()
        );
    }

    #[test]
    fn escape_cancels_a_prompt_dialog_with_a_button_focused() {
        platform();
        let ui = PromptDialog::new().unwrap();
        ui.set_data(data(false));
        ui.show().unwrap();
        slint::platform::update_timers_and_animations();
        let cancelled = counter();
        let sink = cancelled.clone();
        ui.on_cancel(move || *sink.borrow_mut() += 1);
        key_in(ui.window(), Key::Tab);
        key_in(ui.window(), Key::Escape);
        assert_eq!(*cancelled.borrow(), 1);
    }

    #[test]
    fn escape_cancels_a_choice_dialog_with_a_button_focused() {
        platform();
        let ui = ChoicePromptDialog::new().unwrap();
        ui.set_data(data(false));
        ui.show().unwrap();
        slint::platform::update_timers_and_animations();
        let cancelled = counter();
        let sink = cancelled.clone();
        ui.on_cancel(move || *sink.borrow_mut() += 1);
        key_in(ui.window(), Key::Tab);
        key_in(ui.window(), Key::Tab);
        key_in(ui.window(), Key::Escape);
        assert_eq!(*cancelled.borrow(), 1);
    }

    #[test]
    fn escape_cancels_a_confirm_window_with_a_button_focused() {
        platform();
        let ui = ConfirmWindow::new().unwrap();
        ui.show().unwrap();
        slint::platform::update_timers_and_animations();
        let cancelled = counter();
        let sink = cancelled.clone();
        ui.on_cancelled(move || *sink.borrow_mut() += 1);
        key_in(ui.window(), Key::Tab);
        key_in(ui.window(), Key::Escape);
        assert_eq!(*cancelled.borrow(), 1);
    }

    #[test]
    fn a_button_of_a_dialog_is_pressed_by_space() {
        platform();
        let ui = PromptDialog::new().unwrap();
        ui.set_data(data(false));
        ui.show().unwrap();
        slint::platform::update_timers_and_animations();
        let confirmed = counter();
        let sink = confirmed.clone();
        ui.on_confirmed(move || *sink.borrow_mut() += 1);
        // Cancel has the keyboard; the action button is the one before it
        key_in(ui.window(), Key::Backtab);
        key_in(ui.window(), " ");
        assert_eq!(*confirmed.borrow(), 1);
    }

    /// Asked twice, a dialog does not come back with its action button focused.
    #[test]
    fn a_dialog_shown_again_starts_without_a_button_focused() {
        platform();
        let ui = PromptDialog::new().unwrap();
        ui.set_data(data(false));
        ui.set_opened(1);
        ui.show().unwrap();
        slint::platform::update_timers_and_animations();
        let confirmed = counter();
        let sink = confirmed.clone();
        ui.on_confirmed(move || *sink.borrow_mut() += 1);
        key_in(ui.window(), Key::Tab);
        ui.hide().unwrap();
        ui.set_data(data(false));
        ui.set_opened(2);
        ui.show().unwrap();
        slint::platform::update_timers_and_animations();
        key_in(ui.window(), " ");
        key_in(ui.window(), Key::Return);
        assert_eq!(*confirmed.borrow(), 0, "the action button had the keyboard");
    }

    /// A question opens with the keyboard on Cancel: Return or Space keeps, never destroys.
    #[test]
    fn a_question_opens_with_cancel_focused_and_return_or_space_presses_it() {
        platform();
        for key in [Key::Return.into(), SharedString::from(" ")] {
            let plain = PromptDialog::new().unwrap();
            plain.set_data(data(false));
            plain.set_opened(1);
            plain.show().unwrap();
            slint::platform::update_timers_and_animations();
            let (confirmed, cancelled) = (counter(), counter());
            let (c, k) = (confirmed.clone(), cancelled.clone());
            plain.on_confirmed(move || *c.borrow_mut() += 1);
            plain.on_cancel(move || *k.borrow_mut() += 1);
            key_in(plain.window(), key.clone());
            assert_eq!(
                (*confirmed.borrow(), *cancelled.borrow()),
                (0, 1),
                "{key:?}"
            );

            let choice = ChoicePromptDialog::new().unwrap();
            choice.set_data(data(false));
            choice.set_opened(1);
            choice.show().unwrap();
            slint::platform::update_timers_and_animations();
            let (acted, cancelled) = (counter(), counter());
            let (a, b, k) = (acted.clone(), acted.clone(), cancelled.clone());
            choice.on_confirmed(move || *a.borrow_mut() += 1);
            choice.on_alternated(move || *b.borrow_mut() += 1);
            choice.on_cancel(move || *k.borrow_mut() += 1);
            key_in(choice.window(), key.clone());
            assert_eq!((*acted.borrow(), *cancelled.borrow()), (0, 1), "{key:?}");
        }
    }

    /// A form shown again types into its first field, not into the button last used.
    #[test]
    fn a_form_shown_again_takes_typing_in_its_first_field() {
        platform();
        let ui = PromptDialog::new().unwrap();
        ui.set_data(data(true));
        ui.set_opened(1);
        ui.show().unwrap();
        slint::platform::update_timers_and_animations();
        let edits = Rc::new(RefCell::new(Vec::<String>::new()));
        let sink = edits.clone();
        ui.on_field_edited(move |_, t| sink.borrow_mut().push(t.to_string()));
        key_in(ui.window(), Key::Tab);
        key_in(ui.window(), Key::Tab);
        ui.hide().unwrap();
        ui.set_opened(2);
        ui.show().unwrap();
        slint::platform::update_timers_and_animations();
        key_in(ui.window(), "x");
        assert_eq!(edits.borrow().last().map(String::as_str), Some("x"));
    }

    /// The Add Server dialog: step one's Return connects, Esc closes, and each step shows
    /// only what the model says.
    mod add_server {
        use super::*;

        fn dialog(step: i32) -> AddServerDialog {
            platform();
            let ui = AddServerDialog::new().unwrap();
            ui.set_step(step);
            ui.set_opened(1);
            ui.show().unwrap();
            slint::platform::update_timers_and_animations();
            ui
        }

        #[test]
        fn return_in_the_url_field_connects_with_what_was_typed() {
            let ui = dialog(0);
            ui.set_url_text("http://h.test".into());
            slint::platform::update_timers_and_animations();
            let sent = Rc::new(RefCell::new(Vec::<String>::new()));
            let sink = sent.clone();
            ui.on_connect(move |u| sink.borrow_mut().push(u.to_string()));
            key_in(ui.window(), Key::Return);
            assert_eq!(*sent.borrow(), ["http://h.test"]);
        }

        #[test]
        fn typing_in_the_url_field_reports_the_edit_and_looks_nothing_up() {
            let ui = dialog(0);
            let edits = Rc::new(RefCell::new(Vec::<String>::new()));
            let sink = edits.clone();
            ui.on_url_edited(move |t| sink.borrow_mut().push(t.to_string()));
            let connects = counter();
            let sink = connects.clone();
            ui.on_connect(move |_| *sink.borrow_mut() += 1);
            key_in(ui.window(), "h");
            key_in(ui.window(), Key::Tab);
            assert_eq!(edits.borrow().last().map(String::as_str), Some("h"));
            assert_eq!(*connects.borrow(), 0, "leaving the field connects nothing");
        }

        #[test]
        fn escape_closes_it_on_every_step_with_or_without_a_field() {
            platform();
            for (step, password) in [(0, false), (1, false), (2, true), (2, false), (3, false)] {
                let ui = AddServerDialog::new().unwrap();
                ui.set_step(step);
                ui.set_password_offered(password);
                ui.set_opened(1);
                ui.show().unwrap();
                slint::platform::update_timers_and_animations();
                let closed = counter();
                let sink = closed.clone();
                ui.on_cancel(move || *sink.borrow_mut() += 1);
                key_in(ui.window(), Key::Escape);
                assert_eq!(*closed.borrow(), 1, "step {step}, password {password}");
                // also with a button focused
                key_in(ui.window(), Key::Tab);
                key_in(ui.window(), Key::Escape);
                assert_eq!(*closed.borrow(), 2, "step {step} after Tab");
            }
        }

        #[test]
        fn return_in_the_password_field_signs_in_and_empties_it() {
            let ui = dialog(2);
            ui.set_password_offered(true);
            slint::platform::update_timers_and_animations();
            let sent = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
            let sink = sent.clone();
            ui.on_sign_in(move |u, p| sink.borrow_mut().push((u.to_string(), p.to_string())));
            // the user name has the keyboard: type it, Return moves to the password
            key_in(ui.window(), "a");
            key_in(ui.window(), "n");
            key_in(ui.window(), Key::Return);
            key_in(ui.window(), "p");
            key_in(ui.window(), "w");
            key_in(ui.window(), Key::Return);
            assert_eq!(*sent.borrow(), [("an".to_string(), "pw".to_string())]);
            // nothing is sent twice: the field was emptied
            key_in(ui.window(), Key::Return);
            assert_eq!(sent.borrow().last().unwrap().1, "");
        }

        #[test]
        fn return_does_not_sign_in_while_a_sign_in_is_under_way() {
            let ui = dialog(2);
            ui.set_password_offered(true);
            ui.set_signing_in(true);
            slint::platform::update_timers_and_animations();
            let sent = counter();
            let sink = sent.clone();
            ui.on_sign_in(move |_, _| *sink.borrow_mut() += 1);
            key_in(ui.window(), Key::Return);
            key_in(ui.window(), Key::Return);
            assert_eq!(*sent.borrow(), 0);
        }

        /// The buttons of a step: nothing is pressable that the step does not show. Pressed by
        /// Tab to each button and Space, in the order the step lays them out.
        #[test]
        fn each_step_has_exactly_its_buttons() {
            let presses = |ui: &AddServerDialog, tabs: usize| {
                let log = Rc::new(RefCell::new(Vec::<&'static str>::new()));
                let sink = log.clone();
                ui.on_back(move || sink.borrow_mut().push("back"));
                let sink = log.clone();
                ui.on_cancel(move || sink.borrow_mut().push("cancel"));
                let sink = log.clone();
                ui.on_connect(move |_| sink.borrow_mut().push("connect"));
                let sink = log.clone();
                ui.on_sso_start(move || sink.borrow_mut().push("sso"));
                let sink = log.clone();
                ui.on_continue_as_guest(move || sink.borrow_mut().push("guest"));
                for _ in 0..tabs {
                    key_in(ui.window(), Key::Tab);
                }
                key_in(ui.window(), " ");
                log.borrow().clone()
            };
            // step one: the field, Cancel, Connect
            let ui = dialog(0);
            assert_eq!(presses(&ui, 2), ["connect"]);
            // step two with SSO and guest only: SSO, guest, Back, Cancel
            let ui = dialog(2);
            ui.set_sso_offered(true);
            ui.set_guest_offered(true);
            slint::platform::update_timers_and_animations();
            assert_eq!(presses(&ui, 1), ["sso"]);
            let ui = dialog(2);
            ui.set_sso_offered(true);
            ui.set_guest_offered(true);
            slint::platform::update_timers_and_animations();
            assert_eq!(presses(&ui, 2), ["guest"]);
            // nothing offered: Back is the first button
            let ui = dialog(2);
            assert_eq!(presses(&ui, 1), ["back"]);
            // cannot be reached: Back, Cancel
            let ui = dialog(3);
            ui.set_reason("Server unreachable.".into());
            assert_eq!(presses(&ui, 1), ["back"]);
        }

        /// The window's own minimum comes from its layout: the long texts of a step wrap instead
        /// of widening it, and it opens at least as large as its minimum.
        #[test]
        fn long_texts_wrap_and_the_minimum_stays_below_the_default_size() {
            let long = SharedString::from(
                "https://a-very-long-host-name.example.org/with/a/long/path/that/goes/on/and/on",
            );
            let ui = dialog(0);
            let width_at_step_one = ui.get_smallest_width();
            for step in 0..4 {
                let ui = dialog(step);
                ui.set_password_offered(true);
                ui.set_sso_offered(true);
                ui.set_guest_offered(true);
                ui.set_server(long.clone());
                ui.set_reason(long.clone());
                ui.set_url_error(long.clone());
                ui.set_sign_in_error(long.clone());
                ui.set_token_note(long.clone());
                ui.set_sso_waiting(true);
                ui.set_waiting_text(long.clone());
                slint::platform::update_timers_and_animations();
                assert!(
                    ui.get_smallest_width() <= 560.0,
                    "step {step}: {} wide",
                    ui.get_smallest_width()
                );
                assert!(ui.get_smallest_height() > 0.0);
            }
            assert!(width_at_step_one <= 560.0);
        }

        fn type_in(ui: &AddServerDialog, text: &str) {
            for c in text.chars() {
                key_in(ui.window(), c.to_string());
            }
        }

        #[test]
        fn what_was_typed_in_the_password_field_is_gone_when_the_step_changes() {
            let ui = dialog(2);
            ui.set_password_offered(true);
            slint::platform::update_timers_and_animations();
            draw_at(460, 400);
            type_in(&ui, "x"); // the user name has the keyboard
            key_in(ui.window(), Key::Tab);
            type_in(&ui, "secret");
            assert_eq!(ui.get_password_text(), "secret");
            // back to the URL step: the field is not on screen any more, the text must not be kept
            ui.set_step(0);
            slint::platform::update_timers_and_animations();
            assert_eq!(ui.get_password_text(), "");
            draw_at(460, 400);
            assert_eq!(ui.get_password_text(), "");
            // and the host empties both, hidden or not, when the dialog closes
            ui.set_password_text("again".into());
            ui.set_user_text("ann".into());
            ui.set_password_text("".into());
            ui.set_user_text("".into());
            assert_eq!(
                (ui.get_password_text(), ui.get_user_text()),
                ("".into(), "".into())
            );
        }

        #[test]
        fn the_window_wants_the_height_of_its_step() {
            let ui = dialog(2);
            ui.window().set_size(slint::LogicalSize::new(460.0, 400.0));
            ui.set_password_offered(true);
            ui.set_sso_offered(true);
            ui.set_guest_offered(true);
            settle(&ui);
            let offers = ui.get_wanted_height();
            ui.set_step(0);
            settle(&ui);
            let url = ui.get_wanted_height();
            assert!(offers > url + 40.0, "{offers} against {url}");
            ui.set_step(2);
            settle(&ui);
            assert_eq!(
                ui.get_wanted_height(),
                offers,
                "and again the offers' height"
            );
        }

        #[test]
        fn the_dialog_says_when_its_wanted_height_changed_after_the_layout() {
            let ui = dialog(0);
            ui.window().set_size(slint::LogicalSize::new(460.0, 400.0));
            settle(&ui);
            let told = counter();
            let sink = told.clone();
            ui.on_wanted_height_changed(move || *sink.borrow_mut() += 1);
            ui.set_password_offered(true);
            ui.set_step(2);
            settle(&ui);
            assert!(*told.borrow() >= 1);
        }

        /// Lays the dialog out anew: what an `if` switched on exists after a draw.
        fn settle(_ui: &AddServerDialog) {
            for _ in 0..2 {
                slint::platform::update_timers_and_animations();
                draw_at(460, 400);
            }
        }

        #[test]
        fn the_buttons_keep_their_height_when_the_window_is_taller_than_the_step() {
            for step in 0..4 {
                let ui = dialog(step);
                ui.set_password_offered(true);
                ui.set_sso_offered(true);
                ui.set_guest_offered(true);
                ui.set_reason("Server unreachable.".into());
                slint::platform::update_timers_and_animations();
                draw_at(460, 400);
                let wanted = ui.get_wanted_height();
                ui.window().set_size(slint::LogicalSize::new(460.0, wanted));
                slint::platform::update_timers_and_animations();
                let natural = ui.get_button_row_height();
                assert!(natural > 0.0 && natural < 60.0, "step {step}: {natural}");
                for taller in [wanted * 2.0, wanted * 3.0] {
                    ui.window().set_size(slint::LogicalSize::new(460.0, taller));
                    slint::platform::update_timers_and_animations();
                    draw_at(460, 1200);
                    assert_eq!(
                        ui.get_button_row_height(),
                        natural,
                        "step {step} at {taller}"
                    );
                }
            }
        }

        #[test]
        fn a_question_over_the_dialog_blocks_its_keys() {
            let ui = dialog(1);
            let closed = counter();
            let sink = closed.clone();
            ui.on_cancel(move || *sink.borrow_mut() += 1);
            ui.set_blocked(true);
            slint::platform::update_timers_and_animations();
            key_in(ui.window(), Key::Escape);
            assert_eq!(*closed.borrow(), 0);
            ui.set_blocked(false);
            slint::platform::update_timers_and_animations();
            ui.set_opened(2);
            slint::platform::update_timers_and_animations();
            key_in(ui.window(), Key::Escape);
            assert_eq!(
                *closed.borrow(),
                1,
                "the keyboard is back when the question is gone"
            );
        }

        #[test]
        fn a_guest_rows_sign_in_button_asks_for_the_dialog_and_takes_the_keyboard_back() {
            platform();
            let ui = SettingsWindow::new().unwrap();
            ui.window().set_size(PhysicalSize::new(960, 680));
            ui.show().unwrap();
            ui.set_show_servers(true);
            ui.set_servers(ModelRc::new(VecModel::from(vec![ServerRowData {
                url: "http://s.test".into(),
                title: "s".into(),
                guest: true,
                ..Default::default()
            }])));
            slint::platform::update_timers_and_animations();
            draw_settings();
            slint::platform::update_timers_and_animations();
            let asked = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
            let sink = asked.clone();
            ui.on_add_server(move |key, url| {
                sink.borrow_mut().push((key.to_string(), url.to_string()))
            });
            ui.invoke_focus_row("servers-sign-in:0".into());
            slint::platform::update_timers_and_animations();
            key_in(ui.window(), " ");
            assert_eq!(
                *asked.borrow(),
                [("servers-sign-in:0".to_string(), "http://s.test".to_string())]
            );
        }

        #[test]
        fn a_signed_out_rows_sign_in_button_asks_for_the_dialog_too() {
            platform();
            let ui = SettingsWindow::new().unwrap();
            ui.window().set_size(PhysicalSize::new(960, 680));
            ui.show().unwrap();
            ui.set_show_servers(true);
            ui.set_servers(ModelRc::new(VecModel::from(vec![ServerRowData {
                url: "http://s.test".into(),
                title: "s".into(),
                signed_out: true,
                ..Default::default()
            }])));
            slint::platform::update_timers_and_animations();
            draw_settings();
            slint::platform::update_timers_and_animations();
            let asked = Rc::new(RefCell::new(Vec::<(String, String)>::new()));
            let sink = asked.clone();
            ui.on_add_server(move |key, url| {
                sink.borrow_mut().push((key.to_string(), url.to_string()))
            });
            ui.invoke_focus_row("servers-sign-in:0".into());
            slint::platform::update_timers_and_animations();
            key_in(ui.window(), " ");
            assert_eq!(
                *asked.borrow(),
                [("servers-sign-in:0".to_string(), "http://s.test".to_string())]
            );
        }

        /// Draws the window once.
        fn draw_settings() {
            draw_at(960, 680);
        }

        /// Draws the last window shown, which lays out what its conditions switched on.
        pub(super) fn draw_at(width: usize, height: usize) {
            use slint::platform::software_renderer::Rgb565Pixel;
            let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
            let mut buf = vec![Rgb565Pixel(0); width * height];
            window.draw_if_needed(|r| {
                r.render(&mut buf, width);
            });
        }
    }

    /// The "Sessions and tokens" dialog: Esc and Close ask to close it, Revoke / End name their
    /// line, it is sized to its list up to a maximum, and the list scrolls beyond that.
    mod sessions {
        use super::*;
        use ui::{CredAct, CredKind, CredLineData, SessionsDialog};

        fn lines(tokens: usize) -> ModelRc<CredLineData> {
            let mut v = vec![CredLineData {
                kind: CredKind::Heading,
                text: "API tokens".into(),
                note: "".into(),
            }];
            for i in 0..tokens {
                v.push(CredLineData {
                    kind: CredKind::Token,
                    text: format!("token {i}").into(),
                    note: "created 01/15/2027 08:00 AM".into(),
                });
            }
            v.push(CredLineData {
                kind: CredKind::Heading,
                text: "Sessions".into(),
                note: "".into(),
            });
            v.push(CredLineData {
                kind: CredKind::Session,
                text: "Session 3".into(),
                note: "expires 01/15/2027 08:16 AM".into(),
            });
            ModelRc::new(VecModel::from(v))
        }

        fn dialog(tokens: usize) -> SessionsDialog {
            platform();
            let ui = SessionsDialog::new().unwrap();
            ui.set_heading("Sessions and tokens: ann".into());
            ui.set_server("http://srv.test".into());
            ui.set_can_link(true);
            ui.set_lines(lines(tokens));
            ui.set_opened(1);
            ui.show().unwrap();
            // sized the way the app sizes it: the width first, then the height it needs there
            locate64_gui::window_fit::fit_to_content(ui.window(), ui.get_wanted_width(), || {
                settle(&ui);
                ui.get_wanted_height()
            });
            settle(&ui);
            ui
        }

        fn settle(_ui: &SessionsDialog) {
            for _ in 0..2 {
                slint::platform::update_timers_and_animations();
                add_server::draw_at(480, 700);
            }
        }

        fn presses(ui: &SessionsDialog) -> Rc<RefCell<Vec<(i32, CredAct)>>> {
            let sent = Rc::new(RefCell::new(Vec::new()));
            let sink = sent.clone();
            ui.on_press(move |i, a| sink.borrow_mut().push((i, a)));
            sent
        }

        #[test]
        fn escape_asks_to_close_with_the_keyboard_on_close_and_after_tab() {
            let ui = dialog(2);
            let sent = presses(&ui);
            key_in(ui.window(), Key::Escape);
            assert_eq!(*sent.borrow(), [(-1, CredAct::Close)]);
            key_in(ui.window(), Key::Tab);
            key_in(ui.window(), Key::Escape);
            assert_eq!(sent.borrow().len(), 2);
        }

        #[test]
        fn a_dialog_shown_again_has_the_keyboard_on_close_not_on_a_revoke_button() {
            let ui = dialog(2);
            let sent = presses(&ui);
            // Return on the focused button: Close, whatever the list holds
            key_in(ui.window(), Key::Return);
            assert_eq!(*sent.borrow(), [(-1, CredAct::Close)]);
            ui.set_opened(2);
            slint::platform::update_timers_and_animations();
            key_in(ui.window(), Key::Return);
            assert_eq!(sent.borrow().len(), 2);
            assert_eq!(sent.borrow()[1], (-1, CredAct::Close));
        }

        #[test]
        fn focus_row_reaches_the_revoke_button_of_its_line() {
            let ui = dialog(2);
            let sent = presses(&ui);
            // line 1 is the first token
            ui.invoke_focus_row("creds:1".into());
            slint::platform::update_timers_and_animations();
            key_in(ui.window(), Key::Return);
            assert_eq!(*sent.borrow(), [(1, CredAct::Remove)]);
        }

        #[test]
        fn escape_still_closes_after_the_focused_line_became_a_note() {
            let ui = dialog(2);
            let sent = presses(&ui);
            ui.invoke_focus_row("creds:1".into());
            slint::platform::update_timers_and_animations();
            // the token was revoked: its line is now "No API tokens."
            let note = CredLineData {
                kind: CredKind::Note,
                text: "No API tokens.".into(),
                note: "".into(),
            };
            let mut v: Vec<CredLineData> = slint::Model::iter(&ui.get_lines()).collect();
            v.splice(1..3, [note]);
            ui.set_lines(ModelRc::new(VecModel::from(v)));
            settle(&ui);
            key_in(ui.window(), Key::Escape);
            assert_eq!(*sent.borrow(), [(-1, CredAct::Close)]);
        }

        fn link_dialog() -> ui::SignInLinkDialog {
            platform();
            let ui = ui::SignInLinkDialog::new().unwrap();
            ui.set_prompt("Sign-in link for ann".into());
            ui.set_url("http://srv.test/sign-in?t=0123456789abcdef0123456789abcdef".into());
            ui.set_note("Expires in 10 minutes. It is shown once.".into());
            ui.set_opened(1);
            ui.show().unwrap();
            locate64_gui::window_fit::fit_to_content(ui.window(), ui.get_wanted_width(), || {
                for _ in 0..2 {
                    slint::platform::update_timers_and_animations();
                    add_server::draw_at(480, 700);
                }
                ui.get_wanted_height()
            });
            slint::platform::update_timers_and_animations();
            ui
        }

        #[test]
        fn the_sign_in_link_dialog_is_as_tall_as_its_content_with_natural_buttons() {
            let ui = link_dialog();
            // title, link (two lines), note, buttons and the copy note: about 200, not 371
            let h = ui.get_wanted_height();
            assert!(h > 120.0 && h < 260.0, "{h}");
        }

        /// The real link (a 64-digit token after `/sign-in/`) wraps at a "/": the window is as wide
        /// as its longest unbreakable part and as tall as the content at that width, no more.
        #[test]
        fn the_sign_in_link_dialog_has_no_empty_room_below_its_buttons() {
            platform();
            let ui = ui::SignInLinkDialog::new().unwrap();
            ui.set_prompt("Sign-in link for ann".into());
            ui.set_url(
                format!(
                    "https://localhost:18066/api/v1/sign-in/{}",
                    "0123456789abcdef".repeat(4)
                )
                .into(),
            );
            ui.set_note("Expires in 10 minutes. It is shown once.".into());
            ui.set_opened(1);
            ui.show().unwrap();
            locate64_gui::window_fit::fit_to_content(ui.window(), ui.get_wanted_width(), || {
                for _ in 0..3 {
                    slint::platform::update_timers_and_animations();
                    add_server::draw_at(700, 700);
                }
                ui.get_wanted_height()
            });
            for _ in 0..3 {
                slint::platform::update_timers_and_animations();
                add_server::draw_at(700, 700);
            }
            let size = ui.window().size();
            let scale = ui.window().scale_factor();
            let height = size.height as f32 / scale;
            let free = height - ui.get_content_bottom();
            // the padding below the last line, and not a line more
            assert!(
                (20.0..=28.0).contains(&free),
                "the window is {height} px tall, {free} px of it below the content (width {})",
                size.width
            );
        }

        #[test]
        fn the_sign_in_link_dialog_says_when_the_height_its_content_needs_changes() {
            let ui = link_dialog();
            let n = counter();
            let sink = n.clone();
            ui.on_wanted_height_changed(move || *sink.borrow_mut() += 1);
            let before = ui.get_wanted_height();
            // the window ends up narrower than it was fitted at: the URL wraps once more
            ui.window().set_size(slint::LogicalSize::new(260.0, 400.0));
            for _ in 0..2 {
                slint::platform::update_timers_and_animations();
                add_server::draw_at(480, 700);
            }
            assert!(
                ui.get_wanted_height() > before,
                "{before} -> {}",
                ui.get_wanted_height()
            );
            assert!(*n.borrow() > 0, "the window is not told to follow");
        }

        #[test]
        fn escape_closes_the_sign_in_link_dialog_and_close_has_the_keyboard() {
            let ui = link_dialog();
            let n = counter();
            let sink = n.clone();
            ui.on_dismiss(move || *sink.borrow_mut() += 1);
            key_in(ui.window(), Key::Escape);
            assert_eq!(*n.borrow(), 1);
            // Return presses the focused button: Close, not Copy
            key_in(ui.window(), Key::Return);
            assert_eq!(*n.borrow(), 2);
        }

        #[test]
        fn keys_are_swallowed_while_a_question_is_up_over_it() {
            let ui = dialog(1);
            let sent = presses(&ui);
            ui.set_blocked(true);
            slint::platform::update_timers_and_animations();
            key_in(ui.window(), Key::Escape);
            key_in(ui.window(), Key::Return);
            assert!(sent.borrow().is_empty());
        }

        #[test]
        fn it_is_as_tall_as_its_list_up_to_a_maximum_and_never_narrower_than_its_buttons() {
            let short = dialog(1);
            let few = short.get_wanted_height();
            assert!(few > 100.0 && few < short.get_tallest(), "{few}");
            assert!(short.get_wanted_width() >= short.get_smallest_width());
            let long = dialog(80);
            assert_eq!(long.get_wanted_height(), long.get_tallest());
            // the buttons fit in the narrowest the dialog goes
            assert!(
                long.get_smallest_width() <= 480.0,
                "{}",
                long.get_smallest_width()
            );
        }

        #[test]
        fn the_admin_has_no_sign_in_link_button() {
            let ui = dialog(1);
            let with = ui.get_wanted_width();
            ui.set_can_link(false);
            settle(&ui);
            assert!(ui.get_wanted_width() <= with);
            // Tab through to every button: none of them is the link
            let sent = presses(&ui);
            for _ in 0..6 {
                key_in(ui.window(), Key::Tab);
                key_in(ui.window(), Key::Space);
            }
            assert!(!sent.borrow().iter().any(|(_, a)| *a == CredAct::SignInLink));
        }
    }

    fn user_page() -> SettingsWindow {
        platform();
        let ui = SettingsWindow::new().unwrap();
        ui.window().set_size(PhysicalSize::new(960, 680));
        ui.show().unwrap();
        ui.set_user_lines(ModelRc::new(VecModel::from(vec![UserLineData {
            kind: UserKind::Server,
            text: "http://x".into(),
            ..Default::default()
        }])));
        slint::platform::update_timers_and_animations();
        // the rows exist once the window is laid out and drawn
        draw();
        slint::platform::update_timers_and_animations();
        ui
    }

    /// Draws the window once.
    fn draw() {
        use slint::platform::software_renderer::Rgb565Pixel;
        let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
        let mut buf = vec![Rgb565Pixel(0); 960 * 680];
        window.draw_if_needed(|r| {
            r.render(&mut buf, 960);
        });
    }

    fn presses(ui: &SettingsWindow) -> Rc<RefCell<u32>> {
        let n = counter();
        let sink = n.clone();
        ui.on_user_press(move |_, act| {
            if act == UserAct::OpenAdd {
                *sink.borrow_mut() += 1;
            }
        });
        n
    }

    #[test]
    fn focus_row_gives_the_keyboard_to_the_button_with_that_key() {
        let ui = user_page();
        let n = presses(&ui);
        ui.invoke_focus_row("users:0".into());
        slint::platform::update_timers_and_animations();
        key_in(ui.window(), " ");
        assert_eq!(*n.borrow(), 1);
    }

    #[test]
    fn focus_row_with_another_key_leaves_the_button_alone() {
        let ui = user_page();
        let n = presses(&ui);
        ui.invoke_focus_row("users:7".into());
        slint::platform::update_timers_and_animations();
        key_in(ui.window(), " ");
        assert_eq!(*n.borrow(), 0);
    }

    #[test]
    fn keys_do_not_reach_the_page_while_a_question_is_up() {
        let ui = user_page();
        let n = presses(&ui);
        ui.invoke_focus_row("users:0".into());
        slint::platform::update_timers_and_animations();
        ui.set_prompt_open(true);
        slint::platform::update_timers_and_animations();
        key_in(ui.window(), " ");
        key_in(ui.window(), Key::Return);
        assert_eq!(*n.borrow(), 0);
    }

    /// The add-folder wizard's window: a size of its own that the Server's answer does not
    /// change, its buttons in view with a deep path, even folder rows and a gutter for the scroll
    /// bar.
    mod folder_wizard {
        use super::*;
        use ui::{CrumbData, FolderRowData, FolderWizardDialog};

        /// The wizard looking at `path`: its crumbs and its Path field.
        fn go_to(ui: &FolderWizardDialog, path: &str) {
            let mut crumbs = vec![CrumbData {
                name: "/".into(),
                path: "/".into(),
            }];
            let mut at = String::new();
            for part in path.split('/').filter(|p| !p.is_empty()) {
                at.push('/');
                at.push_str(part);
                crumbs.push(CrumbData {
                    name: part.into(),
                    path: at.clone().into(),
                });
            }
            ui.set_crumbs(ModelRc::new(VecModel::from(crumbs)));
            ui.set_folder_path(path.into());
        }

        fn wizard(path: &str, entries: usize) -> FolderWizardDialog {
            platform();
            let ui = FolderWizardDialog::new().unwrap();
            ui.set_steps(ModelRc::new(VecModel::from(vec![
                "Folder".into(),
                "Where it shows".into(),
                "What to skip".into(),
                "Web link".into(),
            ])));
            go_to(&ui, path);
            ui.set_can_up(true);
            let rows: Vec<FolderRowData> = (0..entries)
                .map(|i| FolderRowData {
                    name: format!("folder-{i}").into(),
                    note: if i % 2 == 0 {
                        "hidden".into()
                    } else {
                        "".into()
                    },
                })
                .collect();
            ui.set_entries(ModelRc::new(VecModel::from(rows)));
            ui.show().unwrap();
            ui
        }

        fn at(ui: &FolderWizardDialog, w: u32, h: u32) {
            ui.window().set_size(PhysicalSize::new(w, h));
            lay_out(ui.window());
        }

        fn at_default(ui: &FolderWizardDialog) {
            at(
                ui,
                ui.get_default_width() as u32,
                ui.get_default_height() as u32,
            );
        }

        fn at_smallest(ui: &FolderWizardDialog) {
            at(
                ui,
                ui.get_smallest_width().ceil() as u32,
                ui.get_smallest_height().ceil() as u32,
            );
        }

        const DEEP: &str = "/tmp/a/b/c/d/e";
        const LONG: &str =
            "/tmp/a-very-long-folder-name/and-another-long-name/and-yet-one-more/last";

        #[test]
        fn it_opens_high_enough_for_the_list_whatever_the_answer_was() {
            let empty = wizard("/", 0);
            let full = wizard("/", 60);
            assert!(
                empty.get_default_height() >= 400.0,
                "{}",
                empty.get_default_height()
            );
            assert_eq!(empty.get_default_height(), full.get_default_height());
            assert_eq!(empty.get_default_width(), full.get_default_width());
        }

        #[test]
        fn at_its_smallest_the_list_still_shows_a_few_folders() {
            let ui = wizard("/", 60);
            at_smallest(&ui);
            // whole rows from the first row's top to the page's bottom, rows 8 px apart
            let rows = |ui: &FolderWizardDialog| {
                let room = ui.get_page_bottom() - ui.get_first_row_y();
                ((room + 8.0) / (ui.get_first_row_height() + 8.0)).floor()
            };
            assert!(rows(&ui) >= 3.0, "{} whole rows", rows(&ui));
            ui.set_reason("The folder cannot be read by the Server, so it cannot be added.".into());
            lay_out(ui.window());
            assert!(rows(&ui) >= 2.0, "{} whole rows with a reason", rows(&ui));
        }

        #[test]
        fn every_step_fits_the_smallest_window_without_scrolling_sideways() {
            let ui = wizard("/", 5);
            ui.set_presets(ModelRc::new(VecModel::from(
                ["Git", "node_modules", "Caches", "Thumbnails"]
                    .map(|name| ui::PresetData {
                        name: name.into(),
                        on: false,
                    })
                    .to_vec(),
            )));
            for step in 0..4 {
                ui.set_step(step);
                at_smallest(&ui);
                assert!(
                    ui.get_page_content_width() <= ui.get_page_width() + 0.5,
                    "step {step}: {} in {}",
                    ui.get_page_content_width(),
                    ui.get_page_width()
                );
            }
        }

        #[test]
        fn the_crumb_row_shows_its_end_again_after_the_keyboard_scrolled_it() {
            let ui = wizard(LONG, 5);
            at_smallest(&ui);
            key_in(ui.window(), Key::Tab);
            lay_out(ui.window());
            go_to(
                &ui,
                "/tmp/another-very-long-folder-name/and-a-second-long-name/and-a-third-one/deep",
            );
            lay_out(ui.window());
            assert!(
                ui.get_crumbs_content_width() > ui.get_crumbs_view_width(),
                "the path must overflow for this test"
            );
            assert!(
                ui.get_crumbs_content_end() <= ui.get_crumbs_view_width() + 0.5,
                "{} past {}",
                ui.get_crumbs_content_end(),
                ui.get_crumbs_view_width()
            );
        }

        #[test]
        fn go_and_up_stay_in_the_window_with_a_deep_path() {
            for path in ["/", DEEP, LONG] {
                let ui = wizard(path, 5);
                for size in 0..2 {
                    if size == 0 {
                        at_default(&ui)
                    } else {
                        at_smallest(&ui)
                    }
                    let width = ui.window().size().width as f32;
                    assert!(
                        ui.get_up_right() > ui.get_go_left() && ui.get_go_left() > 0.0,
                        "{path}: Go at {}, Up ends at {}",
                        ui.get_go_left(),
                        ui.get_up_right()
                    );
                    assert!(
                        ui.get_up_right() <= width,
                        "{path}: {} of {width}",
                        ui.get_up_right()
                    );
                    assert!(
                        ui.get_page_content_width() <= ui.get_page_width() + 0.5,
                        "{path}: the page is wider than its window"
                    );
                }
            }
        }

        #[test]
        fn the_crumb_row_ends_at_the_current_folder() {
            let ui = wizard(LONG, 5);
            at_smallest(&ui);
            assert!(
                ui.get_crumbs_view_width() < ui.get_crumbs_content_width(),
                "the path must overflow for this test"
            );
            assert!(
                ui.get_crumbs_content_end() <= ui.get_crumbs_view_width() + 0.5,
                "{} past {}",
                ui.get_crumbs_content_end(),
                ui.get_crumbs_view_width()
            );
        }

        #[test]
        fn a_lone_root_crumb_is_not_stretched() {
            let ui = wizard("/", 5);
            at_default(&ui);
            assert!(
                ui.get_first_crumb_width() > 0.0 && ui.get_first_crumb_width() < 60.0,
                "{}",
                ui.get_first_crumb_width()
            );
        }

        #[test]
        fn folder_rows_are_as_wide_as_the_list() {
            let ui = wizard("/", 5);
            at_default(&ui);
            assert!(
                ui.get_first_row_width() >= ui.get_page_width() - 20.0,
                "{} of {}",
                ui.get_first_row_width(),
                ui.get_page_width()
            );
        }

        #[test]
        fn the_keyboard_reaches_a_folder_and_return_enters_it() {
            let ui = wizard(DEEP, 3);
            at_default(&ui);
            let entered = Rc::new(RefCell::new(Vec::<String>::new()));
            let sink = entered.clone();
            ui.on_entered(move |n| sink.borrow_mut().push(n.to_string()));
            for _ in 0..30 {
                key_in(ui.window(), Key::Tab);
                key_in(ui.window(), Key::Return);
                if !entered.borrow().is_empty() {
                    break;
                }
            }
            assert_eq!(
                entered.borrow().first().map(String::as_str),
                Some("folder-0")
            );
        }

        #[test]
        fn the_scroll_bar_has_its_own_gutter() {
            let ui = wizard("/", 60);
            at_default(&ui);
            assert!(
                ui.get_up_right() <= ui.get_page_right() - 14.0,
                "{} of {}",
                ui.get_up_right(),
                ui.get_page_right()
            );
        }
    }
}

/// The grip at a Details column's right edge: a drag asks for the width the pointer is at, and the
/// release says the drag is over.
mod column_grips {
    use super::*;

    #[test]
    fn dragging_the_name_columns_edge_asks_for_the_wider_width_and_ends_on_release() {
        let ui = main_window();
        ui.set_show_start(false);
        ui.set_sidebar_collapsed(true);
        ui.set_col_widths(ui::ColumnWidthsData {
            name: 400.0,
            path: 300.0,
            size: 92.0,
            modified: 136.0,
            ..Default::default()
        });
        ui.set_headers(ModelRc::new(VecModel::from(vec![
            ui::HeaderData::default();
            4
        ])));
        slint::platform::update_timers_and_animations();
        let asked = Rc::new(RefCell::new(Vec::<(i32, f32)>::new()));
        let done = Rc::new(RefCell::new(0));
        let sink = asked.clone();
        ui.on_column_dragged(move |i, w| sink.borrow_mut().push((i, w)));
        let sink = done.clone();
        ui.on_column_drag_done(move || *sink.borrow_mut() += 1);
        // With the sidebar collapsed the list starts at the window's left edge, so Name's grip
        // ends at x = 400; the header row's height depends on the layout above it.
        let x = 397.0;
        let found = (0..240).step_by(2).find_map(|y| {
            let y = y as f32;
            press(&ui, x, y);
            ui.window().dispatch_event(WindowEvent::PointerMoved {
                position: LogicalPosition::new(x + 30.0, y),
            });
            release(&ui, x + 30.0, y);
            let first = asked.borrow().first().copied();
            asked.borrow_mut().clear();
            first
        });
        let (index, width) = found.expect("no column grip answered a drag");
        assert_eq!(index, 0);
        assert!((width - 430.0).abs() < 0.5, "asked for {width}");
        assert!(*done.borrow() >= 1, "the release did not end the drag");
    }
}

mod result_list_models {
    use super::*;
    use locate64_gui::row_window::{ADDED_AT_ONCE, Changes};
    use slint::{Model, ModelNotify, ModelTracker};
    use std::cell::Cell;
    use ui::RowData;

    /// A list of `len` rows that counts how often Slint asks for a row: a widget made for a row
    /// asks for it.
    struct Counting {
        notify: ModelNotify,
        len: Cell<usize>,
        asked: Cell<usize>,
    }

    impl Model for Counting {
        type Data = RowData;
        fn row_count(&self) -> usize {
            self.len.get()
        }
        fn row_data(&self, row: usize) -> Option<RowData> {
            self.asked.set(self.asked.get() + 1);
            (row < self.len.get()).then(RowData::default)
        }
        fn model_tracker(&self) -> &dyn ModelTracker {
            &self.notify
        }
    }

    fn draw_big() {
        use slint::platform::software_renderer::Rgb565Pixel;
        let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
        let mut buf = vec![Rgb565Pixel(0); 1200 * 750];
        window.draw_if_needed(|r| {
            r.render(&mut buf, 1200);
        });
    }

    /// The list shown with `len` rows, scrolled to its end, and the model.
    fn list_at_its_end(len: usize) -> (MainWindow, Rc<Counting>) {
        let ui = main_window();
        ui.set_show_start(false);
        let model = Rc::new(Counting {
            notify: ModelNotify::default(),
            len: Cell::new(len),
            asked: Cell::new(0),
        });
        ui.set_rows(ModelRc::from(model.clone()));
        draw_big();
        ui.set_list_content_y(-(len as f32 * 22.0));
        draw_big();
        (ui, model)
    }

    /// Rows asked for by drawing after `len` more rows were added at the end, told as `changes`.
    fn asked_after_adding(more: usize, reset: bool, follows: bool) -> usize {
        let (_ui, model) = list_at_its_end(5_000);
        model.asked.set(0);
        let old = model.len.get();
        model.len.set(old + more);
        let changes = Changes {
            added: old..old + more,
            ..Changes::default()
        };
        if reset {
            assert!(changes.notify(&model.notify, true));
        } else {
            model.notify.row_added(old, more);
        }
        if follows {
            // the view keeps to the end
            _ui.set_list_content_y(-((old + more) as f32 * 22.0));
        }
        draw_big();
        model.asked.get()
    }

    #[test]
    fn many_rows_added_where_the_view_follows_the_end_build_a_widget_each_unless_told_as_a_reset() {
        let more = 20 * ADDED_AT_ONCE;
        // the view stays where it was: nothing to build either way
        assert!(asked_after_adding(more, false, false) < ADDED_AT_ONCE);
        assert!(asked_after_adding(more, true, false) < ADDED_AT_ONCE);
        // the view moves with the end: told one by one, a widget for every row added
        assert!(asked_after_adding(more, false, true) >= more);
        assert!(asked_after_adding(more, true, true) < ADDED_AT_ONCE);
    }

    /// The real components, the real order of reports: the list scrolled to row 48, the grid
    /// shown, the list shown again. `ScrollSync` is fed what the components report, as `main.rs`
    /// does; the list must be at row 48 again.
    #[test]
    fn the_list_is_where_it_was_left_after_a_visit_to_the_grid() {
        use locate64_gui::input::ScrollSync;
        use ui::ViewKind;
        let ui = main_window();
        ui.set_show_start(false);
        let model = Rc::new(Counting {
            notify: ModelNotify::default(),
            len: Cell::new(2000),
            asked: Cell::new(0),
        });
        ui.set_rows(ModelRc::from(model));
        let sync = Rc::new(RefCell::new(ScrollSync::default()));
        let reports = Rc::new(RefCell::new(Vec::<(f32, f32)>::new()));
        {
            let reports = reports.clone();
            ui.on_scrolled(move |offset, visible| reports.borrow_mut().push((offset, visible)));
        }
        let take_list_reports = |ui: &MainWindow| {
            for (offset, visible) in reports.borrow_mut().drain(..) {
                sync.borrow_mut().report(offset, visible);
            }
            let _ = ui;
        };
        draw_big();
        take_list_reports(&ui);
        ui.set_list_content_y(-(48.0 * 22.0));
        draw_big();
        take_list_reports(&ui);
        // the model's scroll_top is 48 now
        sync.borrow_mut().follow(48);
        // Thumbnails
        sync.borrow_mut().show_tiles(true);
        ui.set_view_mode(ViewKind::Thumbnails);
        draw_big();
        // the grid starts at its top and says so: the model's row is 0
        sync.borrow_mut().report_tiles(0, 8);
        sync.borrow_mut().follow(0);
        // Details again
        let moved = sync.borrow_mut().show_tiles(false);
        assert!(moved);
        ui.set_view_mode(ViewKind::Details);
        draw_big();
        take_list_reports(&ui);
        let told = sync.borrow_mut().follow(0);
        draw_big();
        take_list_reports(&ui);
        let at = -ui.get_list_content_y() / 22.0;
        assert!(
            (at - 48.0).abs() < 1.0,
            "the list is at row {at}, not 48 (the host said {told:?})"
        );
    }
}

/// The focus rule (native-ui-overhaul/11): nothing appears, disappears or moves because focus
/// moved. The chip editor and the Query's Autocomplete follow the focus no more.
mod focus_rule {
    use super::*;
    use slint::platform::Key;
    use ui::{ChipData, ChipKind, FocusArea};

    /// The window at the size `draw_last` has a buffer for.
    fn main_window() -> MainWindow {
        let ui = super::main_window();
        ui.window().set_size(PhysicalSize::new(960, 680));
        ui
    }

    fn chip(name: &str, toggle: bool) -> ChipData {
        ChipData {
            name: name.into(),
            text: name.into(),
            value: SharedString::new(),
            kind: ChipKind::Unset,
            toggle,
            placeholder: SharedString::new(),
        }
    }

    fn chip_rows() -> Vec<ChipData> {
        vec![chip("ext", false), chip("fold", true)]
    }

    /// What `present::render` does with the chips: the model is updated in place (a new model
    /// would rebuild every chip, and the editor with its text). Must follow `present::render`.
    fn render_chips(ui: &MainWindow) {
        ui.set_chips(rows::sync_model(&ui.get_chips(), chip_rows()));
        draw_last();
    }

    /// A window with an editable "ext" chip and a toggle chip "fold", the "ext" editor opened by a click.
    fn editing() -> MainWindow {
        let ui = main_window();
        render_chips(&ui);
        click(&ui, 30.0, 92.0);
        draw_last();
        ui
    }

    #[test]
    fn a_chip_editor_stays_when_the_focus_moves_elsewhere() {
        let ui = editing();
        assert!(ui.invoke_chip_editor_focused());
        ui.invoke_focus_area(FocusArea::Query);
        draw_last();
        assert_eq!(ui.get_editing_chip(), "ext");
        assert!(
            !ui.invoke_chip_editor_focused(),
            "the Query has the keys, not the editor"
        );
        ui.invoke_focus_area(FocusArea::Results);
        assert_eq!(ui.get_editing_chip(), "ext");
    }

    #[test]
    fn a_chip_editor_stays_when_the_window_loses_the_keyboard() {
        let ui = editing();
        ui.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(false));
        draw_last();
        assert_eq!(ui.get_editing_chip(), "ext");
        ui.window()
            .dispatch_event(WindowEvent::WindowActiveChanged(true));
        draw_last();
        assert_eq!(ui.get_editing_chip(), "ext");
    }

    #[test]
    fn escape_in_the_chip_editor_closes_it_and_says_so() {
        let ui = editing();
        let ended = Rc::new(RefCell::new(0));
        let e = ended.clone();
        ui.on_chip_edit_ended(move || *e.borrow_mut() += 1);
        key(&ui, Key::Escape);
        assert_eq!(ui.get_editing_chip(), "");
        assert_eq!(*ended.borrow(), 1);
    }

    #[test]
    fn a_click_on_another_chip_ends_the_edit() {
        let ui = editing();
        let clicked = Rc::new(RefCell::new(Vec::<String>::new()));
        let c = clicked.clone();
        ui.on_chip_clicked(move |n| c.borrow_mut().push(n.to_string()));
        let ended = Rc::new(RefCell::new(0));
        let e = ended.clone();
        ui.on_chip_edit_ended(move || *e.borrow_mut() += 1);
        // the chip row is at y 92; each try starts with the editor open, which widens the first chip
        let found = scan(&ui, 0..600, 92..93, (4, 1), |ui, (x, y)| {
            ui.set_editing_chip("ext".into());
            draw_last();
            click(ui, x, y);
            !clicked.borrow().is_empty()
        });
        assert!(found.is_some());
        assert_eq!(*clicked.borrow(), vec!["fold".to_string()]);
        assert_eq!(ui.get_editing_chip(), "");
        assert!(*ended.borrow() >= 1);
    }

    #[test]
    fn a_click_on_the_edited_chip_ends_the_edit() {
        let ui = editing();
        // the chip's own padding, left of its editor: the first pixels of the row
        let found = scan(&ui, 0..600, 40..300, (3, 3), |ui, (x, y)| {
            click(ui, x, y);
            ui.get_editing_chip().is_empty()
        });
        assert!(found.is_some());
    }

    use locate64_core::search_window::{
        Platform as SearchPlatform, SearchWindow, SearchWindowEvent as Ev, Source,
    };

    /// The model's Autocomplete in the window, as `present::render` and `field_cursor_moved` of
    /// main.rs put it there (they must follow each other).
    fn show(ui: &MainWindow, w: &SearchWindow) {
        ui.set_suggestions(rows::strings(
            w.view().suggestions.iter().map(String::as_str),
        ));
        draw_last();
    }

    fn typed(ui: &MainWindow, text: &str) -> SearchWindow {
        let mut w = SearchWindow::new(vec![Source::local("home")], SearchPlatform::default());
        ui.invoke_focus_area(FocusArea::Query);
        type_text(ui, text);
        w.send(Ev::QueryChanged(text.into()));
        w.send(Ev::CursorMoved(text.chars().count()));
        show(ui, &w);
        w
    }

    /// The Query loses the keyboard: the window tells the model, which renders.
    fn blur(ui: &MainWindow, w: &mut SearchWindow) {
        ui.invoke_focus_area(FocusArea::Results);
        draw_last();
        w.send(Ev::QueryBlurred);
        show(ui, w);
    }

    #[test]
    fn autocomplete_closes_when_the_query_loses_the_focus_and_does_not_come_back_with_it() {
        let ui = main_window();
        let mut w = typed(&ui, "si");
        assert!(ui.get_suggestions_shown());
        blur(&ui, &mut w);
        assert!(!ui.get_suggestions_shown());
        ui.invoke_focus_area(FocusArea::Query);
        draw_last();
        assert!(
            !ui.get_suggestions_shown(),
            "the focus coming back is not an edit"
        );
        // an edit: the model says so
        type_text(&ui, "z");
        w.send(Ev::QueryChanged("siz".into()));
        w.send(Ev::CursorMoved(3));
        show(&ui, &w);
        assert!(ui.get_suggestions_shown(), "an edit shows it again");
    }

    #[test]
    fn a_caret_move_shows_autocomplete_again_and_the_model_agrees_with_what_is_shown() {
        let ui = main_window();
        let mut w = typed(&ui, "si");
        blur(&ui, &mut w);
        ui.invoke_focus_area(FocusArea::Query);
        draw_last();
        assert!(!ui.get_suggestions_shown());
        // Left, then Right: the window tells the model the caret and shows what the model offers
        w.send(Ev::CursorMoved(1));
        show(&ui, &w);
        w.send(Ev::CursorMoved(2));
        show(&ui, &w);
        assert!(ui.get_suggestions_shown());
        assert_eq!(
            w.view().suggestions,
            ["size:"],
            "Tab would complete what is listed"
        );
    }

    #[test]
    fn a_query_the_program_rewrites_while_the_field_is_unfocused_does_not_bring_autocomplete_back()
    {
        let ui = main_window();
        let mut w = typed(&ui, "si");
        blur(&ui, &mut w);
        // the model puts another Query in the field: its caret moves, not the User's doing
        ui.set_query_text("si".into());
        w.send(Ev::CursorSynced(2));
        show(&ui, &w);
        ui.invoke_focus_area(FocusArea::Query);
        draw_last();
        assert!(!ui.get_suggestions_shown());
        assert!(
            w.view().suggestions.is_empty(),
            "Tab completes nothing either"
        );
    }

    #[test]
    fn a_render_between_keystrokes_leaves_the_chip_editor_and_its_text_alone() {
        let ui = editing();
        assert_eq!(ui.get_editing_chip(), "ext");
        type_text(&ui, "md");
        render_chips(&ui);
        type_text(&ui, "x");
        render_chips(&ui);
        assert_eq!(ui.get_editing_chip(), "ext");
        assert_eq!(ui.get_chip_draft(), "mdx");
        assert!(ui.invoke_chip_editor_focused());
    }

    #[test]
    fn a_render_does_not_take_the_keyboard_from_the_query_back_into_the_editor() {
        let ui = editing();
        type_text(&ui, "md");
        ui.invoke_focus_area(FocusArea::Query);
        draw_last();
        type_text(&ui, "x");
        render_chips(&ui);
        type_text(&ui, "y");
        render_chips(&ui);
        assert_eq!(ui.get_query_text(), "xy");
        assert_eq!(ui.get_chip_draft(), "md");
        assert!(!ui.invoke_chip_editor_focused());
        assert_eq!(ui.get_editing_chip(), "ext");
    }
}

/// A double-click on a row: `row-double-clicked` must reach the host, also when the first click
/// selected the row (the host redraws it in between, as `main.rs` does).
mod double_click {
    use super::*;
    use slint::Model;

    fn draw() {
        use slint::platform::software_renderer::Rgb565Pixel;
        let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
        let size = window.size();
        let mut buf = vec![Rgb565Pixel(0); (size.width * size.height) as usize];
        window.draw_if_needed(|r| {
            r.render(&mut buf, size.width as usize);
        });
    }

    fn double_clicks(select_on_click: bool) -> Vec<String> {
        let ui = main_window();
        ui.set_show_start(false);
        let model = Rc::new(VecModel::from(
            (0..50)
                .map(|i| ui::RowData {
                    name: SharedString::from(format!("IMG_{i}.jpg")),
                    source_id: SharedString::from("s"),
                    published_path: SharedString::from(format!("/p/IMG_{i}.jpg")),
                    ..Default::default()
                })
                .collect::<Vec<_>>(),
        ));
        ui.set_rows(ModelRc::from(model.clone()));
        draw();
        let opened = Rc::new(RefCell::new(Vec::new()));
        let sink = opened.clone();
        ui.on_row_double_clicked(move |_, path| sink.borrow_mut().push(path.to_string()));
        {
            let model = model.clone();
            ui.on_row_clicked(move |_, path, _, _| {
                if select_on_click {
                    for i in 0..model.row_count() {
                        let mut row = model.row_data(i).unwrap();
                        let want = row.published_path == path;
                        if row.selected != want {
                            row.selected = want;
                            model.set_row_data(i, row);
                        }
                    }
                }
            });
        }
        let (x, y) = (500.0, 300.0);
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
        press(&ui, x, y);
        draw();
        release(&ui, x, y);
        draw();
        advance(80);
        press(&ui, x, y);
        draw();
        release(&ui, x, y);
        draw();
        opened.borrow().clone()
    }

    /// The Thumbnails grid: the first click selects a tile, so the host rewrites its grid row.
    /// `keep_models`: the row gets its tile list back changed in place ([`rows::NestedModels`],
    /// as `present.rs` does), or a new list (as it did, which made the tiles anew).
    fn tile_double_clicks(keep_models: bool) -> (usize, Vec<String>) {
        use slint::Model;
        use ui::{TileData, TileRowData, ViewKind};
        let ui = main_window();
        ui.set_show_start(false);
        ui.set_view_mode(ViewKind::Thumbnails);
        ui.set_tile_size(180.0);
        ui.set_tile_row_height(230.0);
        const COLUMNS: usize = 6;
        let tiles_of = |row: usize, selected: &str| -> Vec<TileData> {
            (0..COLUMNS)
                .map(|c| {
                    let path = format!("/p/IMG_{}.jpg", row * COLUMNS + c);
                    TileData {
                        name: SharedString::from(path.clone()),
                        selected: path == selected,
                        source_id: SharedString::from("s"),
                        published_path: SharedString::from(path),
                        ..Default::default()
                    }
                })
                .collect()
        };
        let nested = Rc::new(rows::NestedModels::<TileData>::new());
        let row_of = {
            let nested = nested.clone();
            move |row: usize, selected: &str| -> TileRowData {
                let tiles = tiles_of(row, selected);
                TileRowData {
                    tiles: if keep_models {
                        nested.model(row, tiles)
                    } else {
                        ModelRc::new(VecModel::from(tiles))
                    },
                }
            }
        };
        let grid = Rc::new(VecModel::from(
            (0..5).map(|r| row_of(r, "")).collect::<Vec<_>>(),
        ));
        ui.set_tile_rows(ModelRc::from(grid.clone()));
        draw();
        let clicked = Rc::new(RefCell::new(0usize));
        let opened = Rc::new(RefCell::new(Vec::new()));
        let sink = opened.clone();
        ui.on_row_double_clicked(move |_, path| sink.borrow_mut().push(path.to_string()));
        {
            let (grid, clicked) = (grid.clone(), clicked.clone());
            ui.on_row_clicked(move |_, path, _, _| {
                *clicked.borrow_mut() += 1;
                for r in 0..grid.row_count() {
                    grid.set_row_data(r, row_of(r, &path));
                }
            });
        }
        let (x, y) = (400.0, 300.0);
        ui.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
        press(&ui, x, y);
        draw();
        release(&ui, x, y);
        draw();
        advance(80);
        press(&ui, x, y);
        draw();
        release(&ui, x, y);
        draw();
        let clicks = *clicked.borrow();
        (clicks, opened.borrow().clone())
    }

    #[test]
    fn a_double_click_on_a_tile_opens_it() {
        let (clicks, opened) = tile_double_clicks(true);
        assert!(clicks > 0, "the point is on a tile");
        assert_eq!(opened.len(), 1, "the first click selects the tile");
    }

    #[test]
    fn a_double_click_on_a_row_opens_it() {
        assert_eq!(double_clicks(false).len(), 1, "plain rows");
        assert_eq!(
            double_clicks(true).len(),
            1,
            "the first click selects the row"
        );
    }
}

/// The selection of a tile surrounds the whole tile, its image included, not only the name.
#[test]
fn the_selection_surrounds_the_whole_tile() {
    use slint::Model;
    use slint::platform::software_renderer::Rgb565Pixel;
    use ui::{TileData, TileRowData, ViewKind};
    const WIDTH: usize = 1200;
    let ui = main_window();
    ui.set_show_start(false);
    ui.set_view_mode(ViewKind::Thumbnails);
    ui.set_tile_size(180.0);
    ui.set_tile_row_height(228.0);
    let tile = |selected| TileData {
        name: "IMG.jpg".into(),
        has_thumb: true,
        thumb: slint::Image::from_rgba8(slint::SharedPixelBuffer::new(40, 40)),
        selected,
        ..Default::default()
    };
    let tiles = Rc::new(VecModel::from(vec![tile(false), tile(false)]));
    ui.set_tile_rows(ModelRc::new(VecModel::from(vec![TileRowData {
        tiles: ModelRc::from(tiles.clone()),
    }])));
    let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
    let mut buf = vec![Rgb565Pixel(0); WIDTH * 750];
    let mut draw = || {
        window.request_redraw();
        window.draw_if_needed(|r| {
            r.render(&mut buf, WIDTH);
        });
        buf.clone()
    };
    let before = draw();
    tiles.set_row_data(0, tile(true));
    let after = draw();
    let changed = |x: usize, y: usize| before[y * WIDTH + x] != after[y * WIDTH + x];
    let all: Vec<(usize, usize)> = (0..750)
        .flat_map(|y| (0..WIDTH).map(move |x| (x, y)))
        .filter(|&(x, y)| changed(x, y))
        .collect();
    let (left, right) = (
        all.iter().map(|p| p.0).min().expect("the selection shows"),
        all.iter().map(|p| p.0).max().unwrap(),
    );
    let (top, bottom) = (all[0].1, all[all.len() - 1].1);
    assert_eq!(right - left + 1, 180, "as wide as the tile");
    assert!(bottom - top + 1 > 180, "the image and the name");
    let (middle_x, middle_y) = ((left + right) / 2, top + 90);
    for (side, (x, y)) in [
        ("left", (left + 3, middle_y)),
        ("right", (right - 3, middle_y)),
        ("top", (middle_x, top + 3)),
        ("bottom", (middle_x, bottom - 3)),
    ] {
        assert!(changed(x, y), "no selection at the {side} of the tile");
    }
}

/// The List view shows the name before the path, also when the row is too narrow for both.
#[test]
fn the_list_view_shows_the_name() {
    use slint::platform::software_renderer::Rgb565Pixel;
    use ui::{RowData, SegmentData, ViewKind};
    const WIDTH: usize = 1200;
    let ui = main_window();
    ui.set_show_start(false);
    ui.set_view_mode(ViewKind::List);
    let segments = |text: &str| {
        ModelRc::new(VecModel::from(vec![SegmentData {
            text: text.into(),
            highlighted: false,
        }]))
    };
    let window = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
    let draw = |name: &str, path: &str| {
        ui.set_rows(ModelRc::new(VecModel::from(vec![RowData {
            name: name.into(),
            name_segments: segments(name),
            path: path.into(),
            path_segments: segments(path),
            ..Default::default()
        }])));
        let mut buf = vec![Rgb565Pixel(0); WIDTH * 750];
        // The layout settles in the second drawing.
        for _ in 0..2 {
            window.request_redraw();
            window.draw_if_needed(|r| {
                r.render(&mut buf, WIDTH);
            });
        }
        buf
    };
    // The columns of the window that a name changes, with nothing drawn for the path.
    let name_span = |name: &str| {
        let (without, with) = (draw("", ""), draw(name, ""));
        let xs = || (0..without.len()).filter(|&i| without[i] != with[i]);
        let left = xs().map(|i| i % WIDTH).min().expect("the name shows");
        (left, xs().map(|i| i % WIDTH).max().unwrap())
    };
    let (left, right) = name_span("holiday.jpg");
    assert!(right - left > 30, "the whole name: {left} to {right}");
    assert!(
        right - left < 200,
        "no wider than its text: {left} to {right}"
    );
    let (_, right) = name_span(&"holiday ".repeat(60));
    assert!(right < WIDTH, "a long name ends in the row");

    let long_path = "/photos".repeat(60);
    let (one, other) = (
        draw("holiday.jpg", &long_path),
        draw("HOLIDAY.jpg", &long_path),
    );
    assert!(one != other, "a long path leaves the name its room");
}

mod error_list_row {
    use super::{Headless, LAST_WINDOW, ui};
    use slint::platform::software_renderer::Rgb565Pixel;
    use slint::{ComponentHandle, ModelRc, PhysicalSize, VecModel};
    use std::rc::Rc;

    /// The Error list window drawn with one path row of these two pieces.
    fn drawn(head: &str, tail: &str) -> Vec<u16> {
        let _ = slint::platform::set_platform(Box::new(Headless));
        let window = ui::ErrorListWindow::new().unwrap();
        let row = ui::ErrorRowData {
            depth: 1,
            head: head.into(),
            tail: tail.into(),
            ..Default::default()
        };
        window.set_rows(ModelRc::from(Rc::new(VecModel::from(vec![row]))));
        window.set_row_count(1);
        window.window().set_size(PhysicalSize::new(760, 560));
        window.show().unwrap();
        let adapter = LAST_WINDOW.with(|w| w.borrow().clone()).unwrap();
        let mut buffer = vec![Rgb565Pixel(0); 760 * 560];
        adapter.request_redraw();
        adapter.draw_if_needed(|renderer| {
            renderer.render(&mut buffer, 760);
        });
        buffer.into_iter().map(|p| p.0).collect()
    }

    #[test]
    fn a_head_narrower_than_the_room_it_is_squeezed_to_is_drawn() {
        // `e/f` cut before its last name: the head is a few pixels wide
        assert!(drawn("e", "/f") != drawn("", "/f"));
    }
}
