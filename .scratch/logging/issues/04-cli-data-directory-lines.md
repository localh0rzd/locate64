# 04: The CLI says which config file and Local data directory it uses

**What to build:** `locate64 update`, `search`, `schedule` and `remote` log through `tracing` with the global `-v`/`-q` and `LOCATE64_LOG` from logging/01. On stderr, `update` always prints its config file and Local data directory, each with its source (`--config`/`--data-dir`, or default). The scheduled timer appends these lines to `update.log`, so that file records which directory each run used. `search` prints the same lines only with `-v`, because its stdout carries Hits. Replace the existing ad-hoc `eprintln!`s with events at a suitable level, keeping their text. Exception: the interactive progress line (`\r\x1b[K`) stays as it is.

**Blocked by:** logging/01

**Status:** done

- [x] `locate64 update` prints `Config file: <path> (default)` and `Local data directory: <path> (default)` to stderr, or `(from --config)` / `(from --data-dir)`
- [x] A timer-driven `update --log` writes those two lines into `update.log` in its existing stamp format
- [x] `locate64 search foo` prints only Hits on stdout and nothing extra on stderr. `locate64 -v search foo` adds the two lines on stderr
- [x] `-q update` prints only warnings and errors

## Comments

- 2026-12-09 (orchestrator): Done after one review round. Two lines stay unstamped direct stderr writes because the GUI parses them: the per-path error lines (`parse_path_error_line`, two-space prefix) and the final `error: …` line (`settings_schedule.rs` strips it). The `update.log` location lines are written whatever the log level, so the timer's log always records the directories; if that write fails the Update warns and continues. `tests/schedule.rs` is unix-only and was not run on the Windows VM.
