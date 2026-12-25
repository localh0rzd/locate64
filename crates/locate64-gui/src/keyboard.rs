//! The keyboard of a window whose controls come and go.
//!
//! A control that is destroyed while it has the keyboard (a row removed, a button that turns
//! into another one, a page left) leaves nothing focused, and Slint then delivers no key at
//! all, Esc included. It has no public way to ask what is focused, hence `i-slint-core`
//! (pinned with `slint`).

use i_slint_core::window::{WindowInner, WindowKind};

/// Calls `take` when nothing in `window` has the keyboard. Something that has it keeps it.
/// Not to be called from a handler of a control of `window`, nor with a state borrowed that
/// such a handler borrows: it builds the window's controls, and runs their change handlers.
pub fn keep(window: &slint::Window, take: impl FnOnce()) {
    let inner = WindowInner::from_pub(window);
    // the rows of a changed model are made, and the old ones destroyed, only when asked for
    inner.ensure_tree_instantiated();
    // a tooltip is a popup too, but takes no keys
    let popup = inner
        .active_popups()
        .iter()
        .any(|p| !matches!(p.window_kind, WindowKind::ToolTip));
    if !popup && inner.focus_item.borrow().upgrade().is_none() {
        take();
    }
}
