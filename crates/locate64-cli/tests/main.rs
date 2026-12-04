//! All of this crate's integration tests, linked into one test binary so
//! a build links the dependency tree once instead of once per file.

mod cli;
mod remote;
// Fakes `systemctl`/`crontab`/`schtasks` with shell scripts on PATH, so unix only;
// `schedule_windows` runs the real Task Scheduler.
#[cfg(unix)]
mod schedule;
#[cfg(windows)]
mod schedule_windows;
// `service` with a fake `systemctl` is unix only; the "not supported" case runs everywhere else.
mod service;
