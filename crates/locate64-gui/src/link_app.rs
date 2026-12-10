//! `locate64://` links in the window: a worker thread applies each link
//! (existence checks can block on a dead share), and what it decided is shown
//! on the UI thread: the notice line, the confirmation before a file is
//! opened, Settings for an unmapped path.

use crate::{ConfirmWindow, MainWindow};
use locate64_gui::desktop::NativePlatform;
use locate64_gui::link_handling::{
    LinkEvent, LinkHost, NativeContext, link_event_text, open_link_prompt,
};
use slint::ComponentHandle;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::mpsc;

enum Msg {
    /// A link (or text that is not one) to apply.
    Link(String),
    /// The answer to the open question `id`.
    Answer { id: u64, yes: bool },
}

thread_local! {
    static SENDER: RefCell<Option<mpsc::Sender<Msg>>> = const { RefCell::new(None) };
    /// The confirmation that is up, with whether it was answered or dismissed.
    static DIALOG: RefCell<Option<(ConfirmWindow, Rc<Cell<bool>>)>> = const { RefCell::new(None) };
}

/// Starts the link worker. Each link reads the config's Servers and their
/// Remap rules afresh, so a rule added in Settings counts at once.
pub fn start(ui: slint::Weak<MainWindow>, config_path: std::path::PathBuf) {
    let (sender, receiver) = mpsc::channel::<Msg>();
    let answers = sender.clone();
    std::thread::spawn(move || {
        let mut host = LinkHost::new(NativePlatform::default());
        for msg in receiver {
            let events = match msg {
                Msg::Link(text) => {
                    host.handle(&text, &NativeContext::from_config_file(&config_path))
                }
                Msg::Answer { id, yes: true } => host.confirm_open(id),
                Msg::Answer { id, yes: false } => {
                    host.cancel_open(id);
                    Vec::new()
                }
            };
            if events.is_empty() {
                continue;
            }
            let (ui, answers) = (ui.clone(), answers.clone());
            let _ = slint::invoke_from_event_loop(move || show(&ui, events, answers));
        }
    });
    SENDER.with(|s| *s.borrow_mut() = Some(sender));
}

/// Applies a link forwarded by a later launch, or came with this one. Empty
/// text means "come forward" and applies nothing. Call on the UI thread.
pub fn handle(text: String, ui: &slint::Weak<MainWindow>) {
    if let Some(ui) = ui.upgrade() {
        // Bring the window up, whatever the link is.
        let window = ui.window();
        window.set_minimized(false);
        let _ = ui.show();
    }
    if text.is_empty() {
        return;
    }
    SENDER.with(|s| {
        if let Some(sender) = s.borrow().as_ref() {
            let _ = sender.send(Msg::Link(text));
        }
    });
}

fn show(ui: &slint::Weak<MainWindow>, events: Vec<LinkEvent>, answers: mpsc::Sender<Msg>) {
    let mut text = None;
    for event in &events {
        match event {
            LinkEvent::ConfirmDismissed => close_dialog(),
            LinkEvent::ConfirmOpen { id, path } => {
                if let Err(e) = ask_open(*id, path, answers.clone()) {
                    // Without a dialog the safe answer is no.
                    let _ = answers.send(Msg::Answer {
                        id: *id,
                        yes: false,
                    });
                    text = Some(e.to_string());
                }
            }
            // Settings opens with the rule in its model; its window cannot draw
            // the Remap section yet, so the notice says what to add.
            LinkEvent::AddRemapRule { server, prefix } => {
                crate::open_settings_at_remap(server.clone(), prefix.clone());
                text = text.or_else(|| link_event_text(event));
            }
            other => text = text.or_else(|| link_event_text(other)),
        }
    }
    if let (Some(text), Some(ui)) = (text, ui.upgrade()) {
        ui.set_notice(text.into());
    }
}

fn close_dialog() {
    DIALOG.with(|d| {
        if let Some((window, done)) = d.borrow_mut().take() {
            done.set(true);
            let _ = window.hide();
        }
    });
}

/// Shows the full local path and waits for the user to say yes.
fn ask_open(id: u64, path: &str, answers: mpsc::Sender<Msg>) -> Result<(), slint::PlatformError> {
    close_dialog();
    let window = ConfirmWindow::new()?;
    locate64_gui::app_icon::set_app_id();
    window.set_dark(crate::appearance_app::is_dark());
    window.set_question(open_link_prompt(path).into());
    let done = Rc::new(Cell::new(false));
    let weak = window.as_weak();
    let finish = {
        let done = done.clone();
        move |yes: bool| {
            // The window's close button also lands here; answer once.
            if !done.replace(true) {
                let _ = answers.send(Msg::Answer { id, yes });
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
    DIALOG.with(|d| *d.borrow_mut() = Some((window, done)));
    Ok(())
}
