//! The Stop confirmation of the search window's sidebar: an Update that ran
//! for over a minute asks before its scan is thrown away. The model decides
//! when to ask (`views::update_stop_step`); this only shows the question.

use crate::ConfirmWindow;
use locate64_core::search_window::SourceId;
use locate64_gui::format::SidebarLine;
use locate64_gui::format::{STOP_CONFIRM_TEXT, STOP_KEEP_TEXT, stop_prompt};
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

thread_local! {
    /// The question that is up, so a second one replaces it.
    static DIALOG: RefCell<Option<(ConfirmWindow, SourceId)>> = const { RefCell::new(None) };
}

/// Asks whether to stop the Update of `database`; `on_yes` runs if the user
/// says so, nothing happens otherwise. Call on the UI thread.
pub fn ask_stop(
    source: SourceId,
    database: &str,
    on_yes: impl Fn() + 'static,
) -> Result<(), slint::PlatformError> {
    if let Some((old, _)) = DIALOG.with(|d| d.borrow_mut().take()) {
        let _ = old.hide();
    }
    let window = ConfirmWindow::new()?;
    locate64_gui::app_icon::set_app_id();
    window.set_dark(crate::appearance_app::is_dark());
    window.set_question(stop_prompt(database).into());
    window.set_confirm_text(STOP_CONFIRM_TEXT.into());
    window.set_cancel_text(STOP_KEEP_TEXT.into());
    let answered = Rc::new(Cell::new(false));
    let weak = window.as_weak();
    let finish = Rc::new({
        let answered = answered.clone();
        move |yes: bool| {
            // The window's close button also lands here; answer once.
            if !answered.replace(true) && yes {
                on_yes();
            }
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
        }
    });
    let yes = finish.clone();
    window.on_confirmed(move || yes(true));
    let no = finish.clone();
    window.on_cancelled(move || no(false));
    window.window().on_close_requested(move || {
        finish(false);
        slint::CloseRequestResponse::HideWindow
    });
    window.show()?;
    DIALOG.with(|d| *d.borrow_mut() = Some((window, source)));
    Ok(())
}

/// Closes the question when the Update it was about is over: it must not be
/// answerable once its Update has ended. Call after every render.
pub fn dismiss_if_over(lines: &[SidebarLine]) {
    let over = DIALOG.with(|d| {
        d.borrow().as_ref().is_some_and(|(_, source)| {
            locate64_gui::views::confirmed_stop_event(lines, source).is_none()
        })
    });
    if over && let Some((window, _)) = DIALOG.with(|d| d.borrow_mut().take()) {
        let _ = window.hide();
    }
}
