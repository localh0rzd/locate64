# Operational logs go through `tracing`, with levels

The Server, the CLI and the GUI log through the `tracing` crate, filtered by level, instead of the `LogSink` line callback the Server started with. The old sink had no levels, so every added detail was either always shown or never written, and nobody could tell which Server data directory or seed file a running Server used. `tracing` adds levels and per-module filters (`LOCATE64_LOG=debug,hyper=info`). It also surfaces what the dependencies themselves log, such as rustls, hyper and the OIDC client, which is where TLS and sign-in problems show up.

The level comes from `-v`/`-vv`/`-q`, `LOCATE64_LOG` or the seed file's `log_level`, layered like every other Server setting. At the default level each program prints a startup summary: one plain line per resolved setting, saying where the value came from (`Server data directory: /var/lib/locate64 (from --data-dir)`). The summary never prints a secret value, only whether it is set.

## Considered Options

- **Add a level to `LogSink`**: rejected. It would mean hand-rolling filtering and would still not show what the dependencies log.
- **A per-request access log**: left out. A reverse proxy in front of the Server already provides one.

## Consequences

Every existing `log(...)` call becomes a `tracing` event. The stderr output, the Windows Service log file and the tests that capture log lines all become subscribers writing where the sink used to.
