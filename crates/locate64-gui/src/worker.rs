//! The thread that executes file commands in order, and the "open many"
//! confirmation it asks the UI thread for.

use crate::{ConfirmWindow, HandlerLine, MainWindow, OpenWithWindow};
use locate64_core::search_window::SearchWindowCommand;
use locate64_gui::desktop::{ActionHost, Handler, HostEvent, NativePlatform};
use locate64_gui::format::message_text;
use locate64_gui::render::{
    handler_label, open_many_prompt, open_with_cancel_text, open_with_none_text,
    open_with_other_text,
};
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
    /// The answer to Open with question `id`.
    OpenWithAnswer { id: u64, choice: HandlerChoice },
}

/// What the Open with ▸ window was closed with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandlerChoice {
    /// Launch the handler with this id.
    Pick(String),
    /// The OS's "choose another app" picker.
    ChooseOther,
    /// Closed without a choice.
    Cancel,
}

/// Either dialog the worker can ask.
enum DialogWindow {
    Confirm(ConfirmWindow),
    OpenWith(OpenWithWindow),
}

impl DialogWindow {
    fn hide(&self) -> Result<(), slint::PlatformError> {
        match self {
            DialogWindow::Confirm(w) => w.hide(),
            DialogWindow::OpenWith(w) => w.hide(),
        }
    }
}

/// The dialog that is up, with whether it was already answered or dismissed.
struct OpenDialog {
    window: DialogWindow,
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
            let is_answer = !matches!(msg, WorkerMsg::Command(_));
            let events = match msg {
                WorkerMsg::Command(command) => host.execute(*command),
                WorkerMsg::OpenAnswer { id, yes: true } => host.confirm_open(id),
                WorkerMsg::OpenAnswer { id, yes: false } => {
                    host.cancel_open(id);
                    Vec::new()
                }
                WorkerMsg::OpenWithAnswer {
                    id,
                    choice: HandlerChoice::Pick(handler),
                } => host.open_with(id, &handler),
                WorkerMsg::OpenWithAnswer {
                    id,
                    choice: HandlerChoice::ChooseOther,
                } => host.choose_other(id),
                WorkerMsg::OpenWithAnswer {
                    id,
                    choice: HandlerChoice::Cancel,
                } => {
                    host.cancel_open_with(id);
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
            HostEvent::ChooseHandler {
                id,
                handlers,
                can_choose_other,
            } => {
                if let Err(e) = ask_handler(*id, handlers, *can_choose_other, answers.clone(), ui) {
                    let _ = answers.send(WorkerMsg::OpenWithAnswer {
                        id: *id,
                        choice: HandlerChoice::Cancel,
                    });
                    text = e.to_string();
                }
            }
            HostEvent::ConfirmOpen { id, count } => {
                if let Err(e) = ask_open_many(*id, *count, answers.clone(), ui) {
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
    ui: &slint::Weak<MainWindow>,
) -> Result<(), slint::PlatformError> {
    close_dialog();
    let window = ConfirmWindow::new()?;
    locate64_gui::app_icon::set_app_id();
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
    place_over(&window, ui);
    // The window needs a strong handle while it is open.
    DIALOG.with(|d| {
        *d.borrow_mut() = Some(OpenDialog {
            window: DialogWindow::Confirm(window),
            done,
        })
    });
    Ok(())
}

/// Shows the Open with ▸ list for question `id` (replacing any earlier one,
/// unanswered); the choice goes to the worker with the id.
fn ask_handler(
    id: u64,
    handlers: &[Handler],
    can_choose_other: bool,
    answers: mpsc::Sender<WorkerMsg>,
    ui: &slint::Weak<MainWindow>,
) -> Result<(), slint::PlatformError> {
    close_dialog();
    let window = OpenWithWindow::new()?;
    locate64_gui::app_icon::set_app_id();
    window.set_dark(crate::appearance_app::is_dark());
    let lines: Vec<HandlerLine> = handlers
        .iter()
        .map(|h| HandlerLine {
            label: handler_label(h).into(),
            icon: h.icon.clone().unwrap_or_default().into(),
        })
        .collect();
    window.set_handlers(slint::ModelRc::new(slint::VecModel::from(lines)));
    window.set_can_choose_other(can_choose_other);
    window.set_none_text(open_with_none_text().into());
    window.set_other_text(open_with_other_text().into());
    window.set_cancel_text(open_with_cancel_text().into());
    let ids: Vec<String> = handlers.iter().map(|h| h.id.clone()).collect();
    let done = Rc::new(Cell::new(false));
    let weak = window.as_weak();
    let finish = {
        let done = done.clone();
        move |choice: HandlerChoice| {
            // The window's close button also lands here; answer once.
            if !done.replace(true) {
                let _ = answers.send(WorkerMsg::OpenWithAnswer { id, choice });
            }
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
        }
    };
    let on_pick = finish.clone();
    window.on_picked(move |i| {
        if let Some(h) = ids.get(i as usize) {
            on_pick(HandlerChoice::Pick(h.clone()));
        }
    });
    let on_other = finish.clone();
    window.on_other(move || on_other(HandlerChoice::ChooseOther));
    let on_cancel = finish.clone();
    window.on_cancelled(move || on_cancel(HandlerChoice::Cancel));
    window.window().on_close_requested(move || {
        finish(HandlerChoice::Cancel);
        slint::CloseRequestResponse::HideWindow
    });
    window.show()?;
    place_over(&window, ui);
    DIALOG.with(|d| {
        *d.borrow_mut() = Some(OpenDialog {
            window: DialogWindow::OpenWith(window),
            done,
        })
    });
    Ok(())
}

/// How many times [`place_over`] looks for the dialog's OS window, 10 ms apart.
const PLACE_ATTEMPTS: u32 = 50;

/// Centres the just-shown dialog over the search window and brings it to the
/// front with keyboard focus. The OS window of a dialog only exists a few
/// event-loop turns after `show()`, so this retries (up to
/// [`PLACE_ATTEMPTS`] times) until it does; a later improvement could take
/// the window from the winit backend's `winit_window()` instead.
///
/// Best effort. A search window that is gone still gets the dialog in front,
/// just not moved. A move between monitors of different scale factors may
/// land a few pixels off. Off Windows the outer rectangle mixes Slint's outer
/// position with its inner size, and on Wayland the position is meaningless.
fn place_over<C: ComponentHandle + 'static>(dialog: &C, ui: &slint::Weak<MainWindow>) {
    place_over_attempt(dialog.as_weak(), ui.clone(), PLACE_ATTEMPTS);
}

fn place_over_attempt<C: ComponentHandle + 'static>(
    dialog: slint::Weak<C>,
    ui: slint::Weak<MainWindow>,
    attempts_left: u32,
) {
    // A real Timer, not the crate's `Clock`: this waits on a real OS window,
    // which no manual clock can advance.
    slint::Timer::single_shot(std::time::Duration::from_millis(10), move || {
        let Some(window) = dialog.upgrade() else {
            return;
        };
        // Answered or closed meanwhile: never move or activate it.
        if !window.window().is_visible() {
            return;
        }
        let main = ui.upgrade();
        let ready = locate64_gui::window_placement::centre_over(
            window.window(),
            main.as_ref().map(|m| m.window()),
        );
        if ready {
            return;
        }
        if attempts_left > 1 {
            place_over_attempt(dialog, ui, attempts_left - 1);
        } else {
            tracing::warn!("the dialog's window never appeared; it stays where the OS put it");
        }
    });
}
