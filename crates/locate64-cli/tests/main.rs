//! All of this crate's integration tests, linked into one test binary so
//! a build links the dependency tree once instead of once per file.

mod cli;
mod remote;
#[path = "../../locate64-server/src/test_log.rs"]
mod test_log;
// Fakes `systemctl`/`crontab`/`schtasks` with shell scripts on PATH, so unix only;
// `schedule_windows` runs the real Task Scheduler.
#[cfg(unix)]
mod schedule;
#[cfg(windows)]
mod schedule_windows;
// `service`: the systemd cases that call `systemctl` (a fake one) are unix only, the SCM cases
// (`scm`) are Windows only, and the "not supported" case runs on every other platform.
mod service;
