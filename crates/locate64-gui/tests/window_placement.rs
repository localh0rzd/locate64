use locate64_gui::window_placement::{Rect, centred_position};
use slint::{PhysicalPosition, PhysicalSize};

fn rect(x: i32, y: i32, width: u32, height: u32) -> Rect {
    Rect {
        origin: PhysicalPosition::new(x, y),
        size: PhysicalSize::new(width, height),
    }
}

const CHILD: PhysicalSize = PhysicalSize {
    width: 400,
    height: 200,
};

fn screen() -> Rect {
    rect(0, 0, 1920, 1040)
}

#[test]
fn centres_over_the_parent() {
    assert_eq!(
        centred_position(rect(100, 50, 800, 600), CHILD, Some(screen())),
        PhysicalPosition::new(300, 250)
    );
}

#[test]
fn clamps_at_each_edge() {
    assert_eq!(
        centred_position(rect(-700, -500, 800, 600), CHILD, Some(screen())),
        PhysicalPosition::new(0, 0)
    );
    assert_eq!(
        centred_position(rect(1800, 900, 800, 600), CHILD, Some(screen())),
        PhysicalPosition::new(1520, 840)
    );
}

#[test]
fn clamps_to_a_work_area_that_does_not_start_at_zero() {
    assert_eq!(
        centred_position(
            rect(1000, 0, 800, 600),
            CHILD,
            Some(rect(1920, 40, 1280, 960))
        ),
        PhysicalPosition::new(1920, 200)
    );
}

#[test]
fn an_oversized_child_sits_at_the_top_left() {
    assert_eq!(
        centred_position(
            rect(0, 0, 800, 600),
            PhysicalSize::new(3000, 2000),
            Some(screen())
        ),
        PhysicalPosition::new(0, 0)
    );
}

#[test]
fn without_a_screen_the_centre_is_kept() {
    assert_eq!(
        centred_position(rect(-700, -500, 800, 600), CHILD, None),
        PhysicalPosition::new(-500, -300)
    );
}
