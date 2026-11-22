//! The thread that executes file commands in order, and the "open many"
//! confirmation it asks the UI thread for.

use crate::{ConfirmWindow, MainWindow};
use locate64_core::search_window::SearchWindowCommand;
use locate64_gui::desktop::{ActionHost, HostEvent, NativePlatform};
use locate64_gui::format::message_text;
use locate64_gui::render::open_many_prompt;
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;

/// Work for the action worker thread.
pub enum WorkerMsg {
    /// A file command to execute.
    Command(Box<SearchWindowCommand>),
    /// The answer to question `id` of an "open many" confirmation.
    OpenAnswer { id: u64, yes: bool },
}

/// The dialog that is up, with whether it was already answered or dismissed.
struct OpenDialog {
    window: ConfirmWindow,
    done: Rc<Cell<bool>>,
}

thread_local! {
    static DIALOG: RefCell<Option<OpenDialog>> = const { RefCell::new(None) };
}

/// Starts the one thread that executes file commands first-in first-out and
/// posts what to show back to the UI thread.
pub fn spawn(ui: slint::Weak<MainWindow>) -> mpsc::Sender<WorkerMsg> {
    let (sender, receiver) = mpsc::channel::<WorkerMsg>();
    let answers = sender.clone();
    std::thread::spawn(move || {
        let mut host = ActionHost::new(NativePlatform::default());
        for msg in receiver {
            // An answer that leaves nothing to report must not clear a notice.
            let is_answer = matches!(msg, WorkerMsg::OpenAnswer { .. });
            let events = match msg {
                WorkerMsg::Command(command) => host.execute(*command),
                WorkerMsg::OpenAnswer { id, yes: true } => host.confirm_open(id),
                WorkerMsg::OpenAnswer { id, yes: false } => {
                    host.cancel_open(id);
                    Vec::new()
                }
            };
            if is_answer && events.is_empty() {
                continue;
            }
            let ui = ui.clone();
            let answers = answers.clone();
            let _ = slint::invoke_from_event_loop(move || show_host_events(&ui, events, answers));
        }
    });
    sender
}

/// Shows the first platform-layer error in the notice line (a successful
/// action clears it) and shows or closes the "open many" question.
fn show_host_events(
    ui: &slint::Weak<MainWindow>,
    events: Vec<HostEvent>,
    answers: mpsc::Sender<WorkerMsg>,
) {
    let mut text = String::new();
    for event in &events {
        match event {
            HostEvent::Error(message) if text.is_empty() => text = message_text(message),
            HostEvent::Error(_) => {}
            HostEvent::ConfirmDismissed => close_dialog(),
            HostEvent::ConfirmOpen { id, count } => {
                if let Err(e) = ask_open_many(*id, *count, answers.clone()) {
                    // Without a dialog the safe answer is no.
                    let _ = answers.send(WorkerMsg::OpenAnswer {
                        id: *id,
                        yes: false,
                    });
                    text = e.to_string();
                }
            }
        }
    }
    if let Some(ui) = ui.upgrade() {
        ui.set_notice(text.into());
    }
}

/// Closes the dialog that is up, if any, without answering it: the host has
/// already dropped its question.
fn close_dialog() {
    DIALOG.with(|d| {
        if let Some(open) = d.borrow_mut().take() {
            open.done.set(true);
            let _ = open.window.hide();
        }
    });
}

/// Shows the confirmation for question `id` (replacing any earlier one,
/// unanswered); the answer goes to the worker with the id.
fn ask_open_many(
    id: u64,
    count: usize,
    answers: mpsc::Sender<WorkerMsg>,
) -> Result<(), slint::PlatformError> {
    close_dialog();
    let window = ConfirmWindow::new()?;
    window.set_dark(crate::appearance_app::is_dark());
    window.set_question(open_many_prompt(count).into());
    let done = Rc::new(Cell::new(false));
    let weak = window.as_weak();
    let finish = {
        let done = done.clone();
        move |yes: bool| {
            // The window's close button also lands here; answer once.
            if !done.replace(true) {
                let _ = answers.send(WorkerMsg::OpenAnswer { id, yes });
            }
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
        }
    };
    let on_yes = finish.clone();
    window.on_confirmed(move || on_yes(true));
    let on_no = finish.clone();
    window.on_cancelled(move || on_no(false));
    window.window().on_close_requested(move || {
        finish(false);
        slint::CloseRequestResponse::HideWindow
    });
    window.show()?;
    // The window needs a strong handle while it is open.
    DIALOG.with(|d| *d.borrow_mut() = Some(OpenDialog { window, done }));
    Ok(())
}
