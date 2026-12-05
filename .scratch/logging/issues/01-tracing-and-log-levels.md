# 01: The Server logs through `tracing`, with a level setting

**What to build:** Replace the Server's `LogSink` line callback with `tracing` events (ADR-0015), and add the level setting. Every existing `log(...)` / `(app.log)(...)` call becomes an event at a suitable level, with no change to its text. This includes the setup token line, `ADMIN_ALREADY_SET`, the TLS fingerprint, ffmpeg/SVG probing, Update start/finish, the scheduler, the Export cache, and tombstone sweeping. Stderr, the Windows Service's `serve.log` (`serve_cmd::file_log`) and the tests that capture log lines all become `tracing-subscriber` layers writing where the sink used to.

**Blocked by:** none

**Status:** ready-for-agent

- The level comes from a global `-v`/`-vv`/`-q` on `locate64`, from `LOCATE64_LOG` (a level or an `EnvFilter` directive) and from `log_level` in the seed file. They layer like other Server settings: seed file, then environment, then flags.
- The default level is info. Our own crates log at debug with `-v` and at trace with `-vv`. Dependencies (rustls, hyper, the OIDC client) are shown only at trace or when named in `LOCATE64_LOG`.
- Format: a UTC timestamp and one event per line. There's no timestamp when `JOURNAL_STREAM` is set. `serve.log` keeps the `update.log` stamp format.
- `ServerOptions` no longer carries a `log` sink. Tests capture events through a test subscriber instead.

- [ ] Every line the Server logs today still appears at the default level, with the same text
- [ ] `-q` hides info lines but keeps warnings and errors. `-v` shows debug events. `LOCATE64_LOG=debug,hyper=info` is honoured
- [ ] `log_level = "debug"` in the seed file works, and `LOCATE64_LOG` and `-v` override it
- [ ] Under `JOURNAL_STREAM` lines carry no timestamp. Otherwise they start with a UTC timestamp
- [ ] On Windows, `serve --windows-service` still writes `serve.log` in its existing format
- [ ] Existing tests that look for the listening-address or setup-token lines still pass
