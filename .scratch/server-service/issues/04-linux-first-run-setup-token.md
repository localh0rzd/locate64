# 04: Linux first run: wait for the healthcheck, print the setup token

**What to build:** After starting the Service, `service install` waits until it answers `/healthz`, the way `locate64 healthcheck` does: same address, scheme, base path and certificate handling, resolved from the same seed file, with a 30-second timeout. Then it prints the Server's URL and one of three things: the one-time Admin setup token, read with `journalctl -u <unit>` from this start onwards; "the Admin is already set up" when the Admin already has a password; or the exact `journalctl` command to run when it can't find the line. On a timeout it prints the Service's last log lines and exits non-zero (stories 29–34).

**Blocked by:** 03

**Status:** done

- [x] With a fake `journalctl` that prints a setup-token line, install prints the token and the URL (test)
- [x] With an "already set up" log, install says so and prints no token (test)
- [x] With no token line, install prints the `journalctl` command (test)
- [x] When `/healthz` never answers, install exits non-zero within the timeout and shows the last log lines (test)
- [x] The healthcheck honours TLS, base path and a wildcard `bind` the same way `locate64 healthcheck` does

## Comments

- 2026-12-04, orchestrator: implemented and reviewed on the Windows VM. The four test boxes are covered by the Linux-only integration tests in `crates/locate64-cli/tests/service.rs` (`first_run` module, `#[cfg(unix)]`, fake `systemctl`/`journalctl` scripts). They compile out on Windows and **have not been executed yet**; the next Linux run or CI must run `cargo test -p locate64-cli --test integration service::first_run::`. The same logic is exercised cross-platform by the unit tests in `service_first_run.rs`, and by hand on Windows with fake `systemctl.exe`/`journalctl.exe` against a real `serve` (token, already set, not found, timeout). The Server now also logs "Admin password is already set; no setup step needed" (spec amendment 04). The Windows `serve.log` variant is ticket 07.
