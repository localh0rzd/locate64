//! The first run of `service install`: wait until the Service answers its
//! `/healthz`, then read its log since this start for the one-time Admin setup
//! token. Backend-neutral: the log comes through `ServiceLog`, the health
//! check through a function, so the steps run without a real service manager
//! or Server.
use locate64_server::{ADMIN_ALREADY_SET, SETUP_TOKEN_PREFIX};
use std::time::{Duration, Instant, SystemTime};

/// How often `/healthz` is asked while the Service starts.
const POLL: Duration = Duration::from_millis(250);
/// How many of the Service's last log lines a timeout shows.
/// How long a log without a setup line is read again after `/healthz` answered.
pub(crate) const SETTLE: Duration = Duration::from_secs(2);
const TAIL_LINES: usize = 20;

/// Where a backend's Service writes its log.
pub(crate) trait ServiceLog {
    /// The log from `started` on.
    fn since(&self, started: SystemTime) -> Result<String, String>;
    /// The last `lines` lines of the log.
    fn tail(&self, lines: usize) -> Result<String, String>;
    /// The command (or file) that shows the log, for the user.
    fn show_hint(&self) -> String;
}

/// What the log says about the Admin's first sign-in.
#[derive(Debug, PartialEq)]
pub(crate) enum Setup {
    /// The one-time setup token.
    Token(String),
    /// The Admin already has a password.
    AlreadySet,
    /// Neither line is in the log.
    NotFound,
}

/// The newest setup token line wins (a restart prints a new token); the
/// "already set" line only counts when no token line follows it.
pub(crate) fn setup_from_log(log: &str) -> Setup {
    let mut found = Setup::NotFound;
    for line in log.lines() {
        if let Some((_, token)) = line.split_once(SETUP_TOKEN_PREFIX) {
            found = Setup::Token(token.trim().to_string());
        } else if line.contains(ADMIN_ALREADY_SET) {
            found = Setup::AlreadySet;
        }
    }
    found
}

/// Asks `probe` until it succeeds or `wait` has passed; each ask gets at most
/// `per_try` and never runs past the deadline. The error is the last failure.
pub(crate) fn wait_for_health(
    probe: &dyn Fn(&str, Duration) -> Result<(), String>,
    url: &str,
    wait: Duration,
    per_try: Duration,
) -> Result<(), String> {
    let deadline = Instant::now() + wait;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let error = match probe(url, left.min(per_try).max(Duration::from_millis(1))) {
            Ok(()) => return Ok(()),
            Err(e) => e,
        };
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(error);
        }
        std::thread::sleep(left.min(POLL));
    }
}

/// Waits for `health_url`, then reads the setup line from the log since
/// `started`; the journal can lag behind `/healthz`, so a log without a setup
/// line is read again for up to `settle`. A timeout is an error carrying the
/// Service's last log lines.
pub(crate) fn first_run(
    log: &dyn ServiceLog,
    probe: &dyn Fn(&str, Duration) -> Result<(), String>,
    health_url: &str,
    wait: Duration,
    per_try: Duration,
    started: SystemTime,
    settle: Duration,
) -> Result<Setup, String> {
    if let Err(last) = wait_for_health(probe, health_url, wait, per_try) {
        let tail = match log.tail(TAIL_LINES) {
            Ok(text) if !text.trim().is_empty() => text.trim_end().to_string(),
            Ok(_) => format!("(the log is empty; see `{}`)", log.show_hint()),
            Err(e) => format!("(cannot read the log: {e}; see `{}`)", log.show_hint()),
        };
        return Err(format!(
            "the Service did not answer within {} seconds ({last}); its last log lines:\n{tail}",
            wait.as_secs()
        ));
    }
    // a log that cannot be read is the same as one without the line
    let deadline = Instant::now() + settle;
    loop {
        let setup = log
            .since(started)
            .map_or(Setup::NotFound, |text| setup_from_log(&text));
        let left = deadline.saturating_duration_since(Instant::now());
        if setup != Setup::NotFound || left.is_zero() {
            return Ok(setup);
        }
        std::thread::sleep(left.min(POLL));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct FakeLog {
        since: Result<String, String>,
        tail: Result<String, String>,
    }

    impl ServiceLog for FakeLog {
        fn since(&self, _: SystemTime) -> Result<String, String> {
            self.since.clone()
        }
        fn tail(&self, _: usize) -> Result<String, String> {
            self.tail.clone()
        }
        fn show_hint(&self) -> String {
            "journalctl -u x".into()
        }
    }

    fn log(since: &str) -> FakeLog {
        FakeLog {
            since: Ok(since.into()),
            tail: Ok("tail line".into()),
        }
    }

    const SHORT: Duration = Duration::from_millis(300);

    fn up(_: &str, _: Duration) -> Result<(), String> {
        Ok(())
    }

    #[test]
    fn the_token_line_gives_the_token() {
        let l = log("a\nAdmin setup token (one-time): abc123\nb\n");
        assert_eq!(
            first_run(
                &l,
                &up,
                "u",
                SHORT,
                SHORT,
                SystemTime::UNIX_EPOCH,
                Duration::ZERO
            ),
            Ok(Setup::Token("abc123".into()))
        );
    }

    #[test]
    fn a_token_from_the_journal_with_a_prefix_is_found_and_the_newest_wins() {
        let text = "Dec 04 locate64[1]: Admin setup token (one-time): old\n\
                    Dec 04 locate64[2]: Admin setup token (one-time): new\n";
        assert_eq!(setup_from_log(text), Setup::Token("new".into()));
    }

    #[test]
    fn the_already_set_line_says_so() {
        let l = log("Admin password is already set; no setup step needed\n");
        assert_eq!(
            first_run(
                &l,
                &up,
                "u",
                SHORT,
                SHORT,
                SystemTime::UNIX_EPOCH,
                Duration::ZERO
            ),
            Ok(Setup::AlreadySet)
        );
    }

    #[test]
    fn neither_line_or_an_unreadable_log_is_not_found() {
        assert_eq!(
            first_run(
                &log("hello\n"),
                &up,
                "u",
                SHORT,
                SHORT,
                SystemTime::UNIX_EPOCH,
                Duration::ZERO
            ),
            Ok(Setup::NotFound)
        );
        let broken = FakeLog {
            since: Err("no journalctl".into()),
            tail: Ok(String::new()),
        };
        assert_eq!(
            first_run(
                &broken,
                &up,
                "u",
                SHORT,
                SHORT,
                SystemTime::UNIX_EPOCH,
                Duration::ZERO
            ),
            Ok(Setup::NotFound)
        );
    }

    #[test]
    fn it_keeps_asking_until_the_service_answers() {
        let calls = Cell::new(0);
        let probe = |_: &str, _: Duration| {
            calls.set(calls.get() + 1);
            if calls.get() < 3 {
                Err("refused".into())
            } else {
                Ok(())
            }
        };
        let l = log("Admin setup token (one-time): t\n");
        let got = first_run(
            &l,
            &probe,
            "u",
            Duration::from_secs(5),
            SHORT,
            SystemTime::UNIX_EPOCH,
            Duration::ZERO,
        );
        assert_eq!(got, Ok(Setup::Token("t".into())));
        assert_eq!(calls.get(), 3);
    }

    #[test]
    fn a_service_that_never_answers_fails_in_time_with_the_last_log_lines() {
        // each ask would take far longer than the wait; the wait cuts it short
        let probe = |_: &str, budget: Duration| {
            std::thread::sleep(budget);
            Err::<(), _>("timed out".to_string())
        };
        let started = Instant::now();
        let err = first_run(
            &log(""),
            &probe,
            "u",
            Duration::from_millis(400),
            Duration::from_secs(5),
            SystemTime::UNIX_EPOCH,
            Duration::ZERO,
        )
        .unwrap_err();
        assert!(
            started.elapsed() < Duration::from_secs(3),
            "{:?}",
            started.elapsed()
        );
        assert!(err.contains("timed out"), "{err}");
        assert!(err.contains("tail line"), "{err}");
    }

    #[test]
    fn a_timeout_with_an_unreadable_log_names_the_command_to_run() {
        let l = FakeLog {
            since: Ok(String::new()),
            tail: Err("not found".into()),
        };
        let probe = |_: &str, _: Duration| Err::<(), _>("refused".to_string());
        let err = first_run(
            &l,
            &probe,
            "u",
            Duration::from_millis(100),
            SHORT,
            SystemTime::UNIX_EPOCH,
            Duration::ZERO,
        )
        .unwrap_err();
        assert!(err.contains("journalctl -u x"), "{err}");
    }

    /// A journal that shows the token only from its third read on.
    struct LaggingLog(Cell<u32>);

    impl ServiceLog for LaggingLog {
        fn since(&self, _: SystemTime) -> Result<String, String> {
            self.0.set(self.0.get() + 1);
            Ok(if self.0.get() < 3 {
                "starting\n".into()
            } else {
                "Admin setup token (one-time): late\n".into()
            })
        }
        fn tail(&self, _: usize) -> Result<String, String> {
            Ok(String::new())
        }
        fn show_hint(&self) -> String {
            "journalctl -u x".into()
        }
    }

    #[test]
    fn a_journal_that_lags_behind_healthz_is_read_again_before_giving_up() {
        let l = LaggingLog(Cell::new(0));
        let got = first_run(&l, &up, "u", SHORT, SHORT, SystemTime::UNIX_EPOCH, SETTLE);
        assert_eq!(got, Ok(Setup::Token("late".into())));
        assert_eq!(l.0.get(), 3);
    }
}
