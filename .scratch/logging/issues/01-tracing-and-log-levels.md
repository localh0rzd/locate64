# 01: The Server logs through `tracing`, with a level setting

**What to build:** Replace the Server's `LogSink` line callback with `tracing` events (ADR-0015), and add the level setting. Every existing `log(...)` / `(app.log)(...)` call becomes an event at a suitable level, with no change to its text. This includes the setup token line, `ADMIN_ALREADY_SET`, the TLS fingerprint, ffmpeg/SVG probing, Update start/finish, the scheduler, the Export cache, and tombstone sweeping. Stderr, the Windows Service's `serve.log` (`serve_cmd::file_log`) and the tests that capture log lines all become `tracing-subscriber` layers writing where the sink used to.

**Blocked by:** none

**Status:** done

- The level comes from a global `-v`/`-vv`/`-q` on `locate64`, from `LOCATE64_LOG` (a level or an `EnvFilter` directive) and from `log_level` in the seed file. They layer like other Server settings: seed file, then environment, then flags.
- The default level is info. Our own crates log at debug with `-v` and at trace with `-vv`. Dependencies (rustls, hyper, the OIDC client) are shown only at trace or when named in `LOCATE64_LOG`.
- Format: a UTC timestamp and one event per line. There's no timestamp when `JOURNAL_STREAM` is set. `serve.log` keeps the `update.log` stamp format.
- `ServerOptions` no longer carries a `log` sink. Tests capture events through a test subscriber instead.

- [x] Every line the Server logs today still appears at the default level, with the same text
- [x] `-q` hides info lines but keeps warnings and errors. `-v` shows debug events. `LOCATE64_LOG=debug,hyper=info` is honoured
- [x] `log_level = "debug"` in the seed file works, and `LOCATE64_LOG` and `-v` override it
- [x] Under `JOURNAL_STREAM` lines carry no timestamp. Otherwise they start with a UTC timestamp
- [ ] On Windows, `serve --windows-service` still writes `serve.log` in its existing format
- [x] Existing tests that look for the listening-address or setup-token lines still pass

## Comments

- 2026-12-09: done. The Server logs through `tracing`; `LogSink`/`ServerOptions.log` are gone and `ServerOptions.log_level` comes from the seed `log_level`, then `LOCATE64_LOG`, then `-v`/`-vv`/`-q` (`crates/locate64-cli/src/logging.rs`). A bare level such as `debug` means our crates only (`off,locate64=debug`); a real directive passes through, so dependencies show only at `-vv` or when named. Lines are a UTC stamp (none under `JOURNAL_STREAM`) and the message, with no level prefix; the setup token and `ADMIN_ALREADY_SET` lines are warn, so `-q` still shows them. All Server spawns go through `crate::task` (enforced by `crates/locate64-server/clippy.toml`, hyper gets its executor) so per-test log capture (`test_log.rs`, documented in test-seams.md) sees spawned work. Added one debug event `log filter: <directive>`; logging/02 may fold it into the per-setting source lines. Not run: the real Windows Service writing `serve.log` under SCM (needs elevation; `FileLog` is unit-tested). hyper's own tracing feature is off in this build, so dependency hiding is proven by unit tests, not the binary.
