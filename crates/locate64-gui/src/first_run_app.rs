//! The Linux first-run window: offers `locate64://` registration and a nightly
//! Update schedule once, since there is no installer to do it. The decision is
//! `locate64_core::first_run`; `locate64_gui::first_run` runs it. This only
//! shows the question.

use crate::{FirstRunWindow, MainWindow};
use locate64_core::first_run::{Consent, FirstRunOffer};
use locate64_gui::desktop::NativePlatform;
use locate64_gui::first_run::FirstRun;
use locate64_gui::settings_schedule::{ExeScheduleRunner, ScheduleRunner};
use locate64_gui::update_host::ExeRunner;
use slint::ComponentHandle;
use std::path::PathBuf;

/// Where the profile lives.
#[derive(Clone)]
pub struct Profile {
    pub config_dir: PathBuf,
    pub config_path: PathBuf,
    pub data_dir: PathBuf,
}

/// The `locate64 schedule` runner: the CLI next to the GUI. Not in an AppImage,
/// whose CLI sits in a mount that is gone when the timer fires, nor in a
/// Flatpak, whose `/app/bin/locate64` does not exist on the host.
fn scheduler(profile: &Profile) -> Option<ExeScheduleRunner> {
    if locate64_gui::protocol::in_appimage() || locate64_gui::protocol::in_flatpak() {
        return None;
    }
    let exe = ExeRunner::cli_next_to(&std::env::current_exe().ok()?);
    exe.is_file()
        .then(|| ExeScheduleRunner::new(exe, profile.config_path.clone(), profile.data_dir.clone()))
}

fn with_first_run<R>(profile: &Profile, f: impl FnOnce(&FirstRun<'_>) -> R) -> Option<R> {
    let platform = NativePlatform::default();
    let scheduler = scheduler(profile);
    let exe = locate64_gui::protocol::this_program().ok()?;
    let mut first = FirstRun::new(
        &platform,
        scheduler.as_ref().map(|s| s as &dyn ScheduleRunner),
        exe,
        &profile.config_dir,
    );
    if locate64_gui::protocol::in_flatpak() {
        first = first.protocol_handled_by_package();
    }
    Some(f(&first))
}

/// Looks at the profile off the UI thread (the schedule status runs the CLI)
/// and, when there is something to offer, shows the window.
pub fn start(profile: Profile, ui: &MainWindow) {
    if !cfg!(target_os = "linux") {
        return;
    }
    let weak = ui.as_weak();
    std::thread::spawn(move || {
        let Some(Some(offer)) = with_first_run(&profile, |f| f.offer()) else {
            return;
        };
        let _ = slint::invoke_from_event_loop(move || {
            if let Err(e) = show(profile, offer, weak) {
                tracing::error!("cannot show the first-run window: {e}");
            }
        });
    });
}

thread_local! {
    static WINDOW: std::cell::RefCell<Option<FirstRunWindow>> = const { std::cell::RefCell::new(None) };
}

fn show(
    profile: Profile,
    offer: FirstRunOffer,
    main: slint::Weak<MainWindow>,
) -> Result<(), slint::PlatformError> {
    let window = FirstRunWindow::new()?;
    locate64_gui::app_icon::set_app_id();
    window.set_dark(crate::appearance_app::is_dark());
    window.set_intro("Set up locate64 for this account? Each item is optional.".into());
    window.set_offer_protocol(offer.protocol);
    window.set_protocol_text("Open locate64:// links with locate64".into());
    window.set_offer_schedule(offer.schedule);
    window.set_schedule_text("Update my Indexes every night at 03:00".into());
    window.set_confirm_text("Set up".into());
    window.set_cancel_text("Not now".into());
    let finish = {
        let weak = window.as_weak();
        std::rc::Rc::new(move |consent: Consent| {
            // Runs the CLI: keep it off the UI thread.
            let profile = profile.clone();
            let main = main.clone();
            std::thread::spawn(move || {
                let problems = with_first_run(&profile, |f| f.respond(&offer, consent))
                    .unwrap_or_else(|| vec!["Could not find this program.".to_string()]);
                if !problems.is_empty() {
                    let _ = slint::invoke_from_event_loop(move || {
                        if let Some(ui) = main.upgrade() {
                            ui.set_notice(problems.join(" ").into());
                        }
                    });
                }
            });
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
        })
    };
    let confirm = finish.clone();
    window.on_confirmed(move |protocol, schedule| confirm(Consent { protocol, schedule }));
    let decline = finish.clone();
    window.on_cancelled(move || {
        decline(Consent {
            protocol: false,
            schedule: false,
        })
    });
    window.window().on_close_requested(move || {
        finish(Consent {
            protocol: false,
            schedule: false,
        });
        slint::CloseRequestResponse::HideWindow
    });
    window.show()?;
    WINDOW.with(|w| *w.borrow_mut() = Some(window));
    Ok(())
}
