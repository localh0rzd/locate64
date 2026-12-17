//! The first-run offer on the host side: what the profile looks like to the
//! model, that the answer is remembered, and that commands run only on consent.

use locate64_core::first_run::{Consent, FirstRunOffer};
use locate64_gui::desktop::{DesktopPlatform, PlatformError};
use locate64_gui::first_run::{FirstRun, answered};
use locate64_gui::settings_schedule::ScheduleRunner;
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Fake {
    registered: Cell<bool>,
    fail: bool,
    exe: RefCell<Option<PathBuf>>,
}

impl DesktopPlatform for Fake {
    fn open(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        unreachable!()
    }
    fn reveal(&self, _: &[PathBuf]) -> Result<(), PlatformError> {
        unreachable!()
    }
    fn copy_paths(&self, _: &str) -> Result<(), PlatformError> {
        unreachable!()
    }
    fn register_protocol(&self, exe: &Path) -> Result<(), PlatformError> {
        if self.fail {
            return Err(PlatformError::Failed);
        }
        *self.exe.borrow_mut() = Some(exe.to_path_buf());
        self.registered.set(true);
        Ok(())
    }
    fn protocol_registered(&self) -> bool {
        self.registered.get()
    }
}

#[derive(Clone, Default)]
struct Scheduler {
    seen: Arc<Mutex<Vec<Vec<String>>>>,
    installed: bool,
}

impl ScheduleRunner for Scheduler {
    fn run(&self, args: &[String]) -> Result<String, String> {
        self.seen.lock().unwrap().push(args.to_vec());
        if args == ["status"] {
            return Ok(if self.installed {
                "installed\nschedule: daily 03:00\n".into()
            } else {
                "not installed\n".into()
            });
        }
        Ok(String::new())
    }
}

fn both() -> Consent {
    Consent {
        protocol: true,
        schedule: true,
    }
}

#[test]
fn a_fresh_profile_is_offered_both_and_nothing_runs_to_find_out() {
    let dir = tempfile::tempdir().unwrap();
    let platform = Fake::default();
    let scheduler = Scheduler::default();
    let first = FirstRun::new(&platform, Some(&scheduler), "/x/gui".into(), dir.path());
    let offer = first.offer().unwrap();
    assert_eq!(
        offer,
        FirstRunOffer {
            protocol: true,
            schedule: true
        }
    );
    // Only the read-only status was asked.
    assert_eq!(*scheduler.seen.lock().unwrap(), vec![vec!["status"]]);
    assert!(!platform.registered.get());
}

#[test]
fn consent_registers_the_protocol_and_installs_the_schedule() {
    let dir = tempfile::tempdir().unwrap();
    let platform = Fake::default();
    let scheduler = Scheduler::default();
    let first = FirstRun::new(&platform, Some(&scheduler), "/x/gui".into(), dir.path());
    let offer = first.offer().unwrap();
    let problems = first.respond(&offer, both());
    assert!(problems.is_empty());
    assert_eq!(platform.exe.borrow().as_deref(), Some(Path::new("/x/gui")));
    assert_eq!(
        *scheduler.seen.lock().unwrap(),
        vec![vec!["status"], vec!["install", "--daily", "03:00"]]
    );
}

#[test]
fn declining_runs_nothing_and_is_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let platform = Fake::default();
    let scheduler = Scheduler::default();
    let first = FirstRun::new(&platform, Some(&scheduler), "/x/gui".into(), dir.path());
    let offer = first.offer().unwrap();
    let none = Consent {
        protocol: false,
        schedule: false,
    };
    assert!(first.respond(&offer, none).is_empty());
    assert!(!platform.registered.get());
    assert_eq!(*scheduler.seen.lock().unwrap(), vec![vec!["status"]]);
    assert!(answered(dir.path()));
    assert_eq!(first.offer(), None, "not asked again");
    // ...and the schedule was not looked at again.
    assert_eq!(*scheduler.seen.lock().unwrap(), vec![vec!["status"]]);
}

#[test]
fn a_failed_command_is_reported_and_the_offer_is_still_closed() {
    let dir = tempfile::tempdir().unwrap();
    let platform = Fake {
        fail: true,
        ..Fake::default()
    };
    let first = FirstRun::new(&platform, None, "/x/gui".into(), dir.path());
    let offer = first.offer().unwrap();
    // No CLI beside the GUI: the schedule is not offered.
    assert!(!offer.schedule);
    let problems = first.respond(&offer, both());
    assert_eq!(problems.len(), 1);
    assert!(problems[0].contains("locate64://"));
    assert!(answered(dir.path()));
}

#[test]
fn an_installed_schedule_and_registered_protocol_leave_nothing_to_offer() {
    let dir = tempfile::tempdir().unwrap();
    let platform = Fake::default();
    platform.registered.set(true);
    let scheduler = Scheduler {
        installed: true,
        ..Scheduler::default()
    };
    let first = FirstRun::new(&platform, Some(&scheduler), "/x/gui".into(), dir.path());
    assert_eq!(first.offer(), None);
}

#[test]
fn a_package_that_handles_the_protocol_and_has_no_schedule_offers_nothing() {
    // A Flatpak: its exported desktop file already handles locate64:// and no
    // timer can point into the sandbox.
    let dir = tempfile::tempdir().unwrap();
    let platform = Fake::default();
    let first =
        FirstRun::new(&platform, None, "/x/gui".into(), dir.path()).protocol_handled_by_package();
    assert_eq!(first.offer(), None);
    // Without that, the same profile is offered the protocol.
    let plain = FirstRun::new(&platform, None, "/x/gui".into(), dir.path());
    assert!(plain.offer().unwrap().protocol);
}
