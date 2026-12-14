//! Sizing a small dialog's window to its content. A window that is shown again keeps what the
//! user or the window system made of it, and the height its wrapped texts need depends on the
//! width: so each showing sets the size explicitly, and the window follows its content after.

/// Sizes a dialog's window to its content: the width it wants, then the height the content has
/// at that width.
pub fn fit_to_content(window: &slint::Window, wanted_width: f32, wanted_height: impl Fn() -> f32) {
    // the width first: what the texts need in height is read at the width the window now has
    window.set_size(slint::LogicalSize::new(wanted_width, 1.0));
    window.set_size(slint::LogicalSize::new(wanted_width, wanted_height()));
}

/// The window gets the height its content wants and keeps its width.
pub fn follow_height(window: &slint::Window, wanted_height: f32) {
    let width = window.size().to_logical(window.scale_factor()).width;
    window.set_size(slint::LogicalSize::new(width, wanted_height));
}
