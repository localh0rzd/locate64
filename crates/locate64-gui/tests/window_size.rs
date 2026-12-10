use locate64_gui::window_size::{Size, WindowSizes, initial_size};

const DEFAULT: Size = Size::new(960.0, 680.0);
const MINIMUM: Size = Size::new(600.0, 400.0);
const WORK: Size = Size::new(1920.0, 1040.0);

#[test]
fn opens_at_the_default_when_nothing_is_stored() {
    assert_eq!(initial_size(DEFAULT, MINIMUM, None, Some(WORK)), DEFAULT);
}

#[test]
fn the_default_is_capped_at_ninety_percent_of_the_work_area() {
    // 90% of 1024x600 is 921.6 x 540
    let small = Size::new(1024.0, 600.0);
    assert_eq!(
        initial_size(DEFAULT, MINIMUM, None, Some(small)),
        Size::new(921.6, 540.0)
    );
}

#[test]
fn a_stored_size_wins_over_the_default() {
    let stored = Size::new(700.0, 500.0);
    assert_eq!(
        initial_size(DEFAULT, MINIMUM, Some(stored), Some(WORK)),
        stored
    );
}

#[test]
fn a_stored_size_below_the_minimum_in_either_direction_is_ignored() {
    for stored in [Size::new(500.0, 500.0), Size::new(800.0, 300.0)] {
        assert_eq!(
            initial_size(DEFAULT, MINIMUM, Some(stored), Some(WORK)),
            DEFAULT
        );
    }
}

#[test]
fn a_stored_size_larger_than_the_work_area_is_capped_too() {
    let stored = Size::new(3000.0, 2000.0);
    assert_eq!(
        initial_size(DEFAULT, MINIMUM, Some(stored), Some(WORK)),
        Size::new(1728.0, 936.0)
    );
}

#[test]
fn the_cap_never_goes_below_the_minimum() {
    let tiny = Size::new(500.0, 300.0);
    assert_eq!(initial_size(DEFAULT, MINIMUM, None, Some(tiny)), MINIMUM);
}

#[test]
fn without_a_work_area_nothing_is_capped() {
    let big = Size::new(5000.0, 4000.0);
    assert_eq!(initial_size(DEFAULT, MINIMUM, Some(big), None), big);
}

#[test]
fn a_size_is_remembered_per_window_across_runs() {
    let dir = tempfile::tempdir().unwrap();
    let sizes = WindowSizes::in_dir(dir.path());
    assert_eq!(sizes.load("settings"), None);
    sizes.store("settings", Size::new(777.0, 555.0)).unwrap();
    sizes.store("main", Size::new(1300.0, 800.0)).unwrap();
    let again = WindowSizes::in_dir(dir.path());
    assert_eq!(again.load("settings"), Some(Size::new(777.0, 555.0)));
    assert_eq!(again.load("main"), Some(Size::new(1300.0, 800.0)));
}

#[test]
fn an_unreadable_file_means_nothing_is_stored() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("window-sizes.json"), "not json").unwrap();
    assert_eq!(WindowSizes::in_dir(dir.path()).load("settings"), None);
}

#[test]
fn physical_pixels_become_logical_by_the_real_scale_factor() {
    // 1.5 on a 3840x2160 monitor is 2560x1440 logical; 1.0 changes nothing
    assert_eq!(
        locate64_gui::window_size::to_logical((3840, 2160), 1.5),
        Size::new(2560.0, 1440.0)
    );
    assert_eq!(
        locate64_gui::window_size::to_logical((1920, 1040), 1.0),
        WORK
    );
}

#[test]
fn a_hidpi_work_area_caps_in_logical_pixels() {
    // 2560x1440 physical at 2.0 is 1280x720 logical: the 960x680 default is capped to 648 high
    let area = locate64_gui::window_size::to_logical((2560, 1440), 2.0);
    assert_eq!(
        initial_size(DEFAULT, MINIMUM, None, Some(area)),
        Size::new(960.0, 648.0)
    );
}

#[test]
fn only_a_normal_window_is_remembered() {
    use locate64_gui::window_size::{WindowState, remember_state};
    let dir = tempfile::tempdir().unwrap();
    let sizes = WindowSizes::in_dir(dir.path());
    let normal = WindowState::default();
    for state in [
        WindowState {
            maximized: true,
            ..normal
        },
        WindowState {
            fullscreen: true,
            ..normal
        },
        WindowState {
            minimized: true,
            ..normal
        },
    ] {
        remember_state(dir.path(), "settings", state, (1920, 1040), 1.0);
        assert_eq!(sizes.load("settings"), None, "{state:?}");
    }
    remember_state(dir.path(), "settings", normal, (1500, 900), 1.5);
    assert_eq!(sizes.load("settings"), Some(Size::new(1000.0, 600.0)));
}

#[test]
fn a_window_that_is_not_measurable_is_not_remembered() {
    use locate64_gui::window_size::{WindowState, remember_state};
    let dir = tempfile::tempdir().unwrap();
    remember_state(dir.path(), "main", WindowState::default(), (0, 0), 1.0);
    assert_eq!(WindowSizes::in_dir(dir.path()).load("main"), None);
}

#[test]
fn a_window_too_big_for_its_monitor_shrinks_to_ninety_percent() {
    use locate64_gui::window_size::shrunk_to_fit;
    assert_eq!(
        shrunk_to_fit(Size::new(1200.0, 750.0), MINIMUM, Size::new(1024.0, 600.0)),
        Some(Size::new(921.6, 540.0))
    );
    // only the direction that is too big shrinks
    assert_eq!(
        shrunk_to_fit(Size::new(800.0, 750.0), MINIMUM, Size::new(1024.0, 600.0)),
        Some(Size::new(800.0, 540.0))
    );
}

#[test]
fn a_window_that_fits_is_left_alone_and_never_grown() {
    use locate64_gui::window_size::shrunk_to_fit;
    assert_eq!(shrunk_to_fit(DEFAULT, MINIMUM, WORK), None);
    // below the minimum already (the layout will not allow it): not grown here
    assert_eq!(shrunk_to_fit(Size::new(500.0, 300.0), MINIMUM, WORK), None);
}
