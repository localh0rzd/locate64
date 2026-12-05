# Spec: Verbose, levelled logging

Status: ready-for-agent

Vocabulary follows CONTEXT.md (**Server**, **Service**, **Local data directory**, **Server data directory**, **Update**, **Access rule**, **Rule set**, **Export**). The decision to log through `tracing` with levels and a startup summary is ADR-0015. The audit log (`AuditSink`) is separate and out of scope.

## Problem Statement

When I start a Server I can't tell which Server data directory, seed file or certificate it is using, or why. Each one could come from the built-in default, the seed file, a `LOCATE64_*` variable or `--data-dir`. The CLI and the GUI don't say which Local data directory they read either. Beyond that, the logs carry very little: nothing on the scheduler's decisions, on sign-ins, on which Access rules applied, or on what TLS and OIDC are doing. There's no way to ask for more.

## Solution

- **Levels:** every program logs through `tracing`. The level comes from `-v` (debug), `-vv` (trace, including dependencies), `-q` (warnings and errors only), `LOCATE64_LOG` (a level or a filter such as `debug,hyper=info`) and, for the Server, `log_level` in the seed file. They layer like every other Server setting: seed file, then environment, then flags, with flags winning.
- **Startup summary at the default level:** one plain line per resolved setting, naming its source (default, seed file, `LOCATE64_…`, or flag), e.g. `Server data directory: /var/lib/locate64 (from --data-dir)`. Secrets are never printed, only `set` or `unset`. The setup token line stays as it is.
- **What each level shows:**
  - Info (default): the startup summary; Update started, finished, failed or cancelled; sign-in refusals; warnings and errors.
  - Debug: why the scheduler starts or skips an Update; Export cache hits, builds and evictions; successful sign-ins and their method (password, OIDC, auth header, Guest); which Access rules and Rule set applied to a User; each Root starting and finishing during an Update; how each setting was resolved, layer by layer.
  - Trace: all of the above, plus what the dependencies log (rustls, hyper, the OIDC client).
- **Format:** plain text, one event per line, starting with a UTC timestamp. Exception: when `JOURNAL_STREAM` is set (running under systemd), there's no timestamp because journald adds one. The Windows Service's `serve.log` and the timer's `update.log` keep their existing stamp format. No JSON output.
- **CLI:** `locate64 update` always prints its config file and Local data directory, with their sources, to stderr, so the timer's `update.log` records them too. `locate64 search` prints them only with `-v`, because stdout carries the results.
- **GUI:** at startup it logs its config file, Local data directory and each configured Server's address to stderr. It writes no log file. The Settings window shows the Local data directory and has a button that opens the folder.

## Out of scope

- A per-request access log (a reverse proxy provides one)
- JSON or other structured output formats
- A GUI log file
- Changes to the audit log
