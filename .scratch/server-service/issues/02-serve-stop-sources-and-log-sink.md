# 02: Prefactor: stop sources and the log sink in `serve`

**What to build:** No change in behaviour. `serve` waits for "stop requested" from a pluggable set of sources (Ctrl-C everywhere, SIGTERM on Unix today) instead of a per-platform function, so that ticket 06 can add the Service Control Manager's stop and shutdown requests as one more source. The Server's operational log (the setup token, listening address, shutdown messages) goes through one sink that defaults to stderr and can be pointed at a file. This makes ticket 06 a small change.

**Blocked by:** None (can start immediately)

**Status:** done

- [x] `serve` still shuts down gracefully on Ctrl-C and (Unix) SIGTERM; existing tests pass unchanged
- [x] A test triggers a stop through an injected source and sees the graceful shutdown
- [x] A test points the log sink at a file and finds the setup-token line there, not on stderr
- [x] With the default sink, output on stderr is unchanged

## Comments

- Implementer (Windows): `crates/locate64-cli/src/serve_cmd.rs` now has `StopSource` (a boxed future), `default_stop_sources()` (Ctrl-C, plus SIGTERM under cfg(unix)), `serve(options, stops, log)` taking an injected `LogSink`, and `stderr_log()` / `file_log(path)`. Default stderr output is the same lines as before. Tests are in-crate unit tests in `serve_cmd.rs` (an injected stop source gives the graceful shutdown; a file sink holds the setup-token line). Existing integration tests pass. The SIGTERM source is unverified here (Unix-only, reviewed by reading); the existing `serve_stops_promptly_on_sigterm` test covers it on Linux CI. `file_log` is `allow(dead_code)` until ticket 06 uses it.
- Implementer (review fixes): the first checkbox is unticked because only Linux CI can confirm Ctrl-C/SIGTERM shutdown (cannot be run or cross-compiled here). `default_stop_sources()` is now called inside `block_on` (it must run in a Tokio runtime; documented). `serve` takes an `on_started(SocketAddr)` hook, called after `Server::start` succeeds; the tests wait on it instead of sleeping. `file_log` now reuses `update_cmd::append_log_line` (UTC timestamp, flattened newlines, creates the parent directory) and returns a `LogSink` directly. An empty source set stops at once, and a panicking source counts as a stop (documented on `serve`). `stderr_log()` stays because the CLI's own lines need a sink and the Server's default is private.
- Orchestrator: ready-for-human only for the unticked box, which needs Linux CI (or a Linux run of `serve` plus `kill -TERM`).
- Note for 06: leave Ctrl-C out of the service's source list (a failed console-handler registration resolves that source), and the audit sink still goes to stderr, which a service loses, so 06 must decide where audit records go.
- 2026-12-05, orchestrator (Linux, Ubuntu x86_64): `cargo test -p locate64-cli -p locate64-server` passes, including `cli::serve_stops_promptly_on_sigterm`. Ctrl-C checked by hand: `serve` answering `/healthz` 200, SIGINT sent to the process, "locate64 server shutting down" printed, exit 0. Closed.
