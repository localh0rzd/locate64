# 05: The GUI logs its setup and shows its Local data directory

**What to build:** `locate64-gui` logs through `tracing`. It accepts `-v`/`-vv`/`-q` and `LOCATE64_LOG` like the CLI and writes only to stderr, never to a file. At startup, at info level, it logs its config file, its Local data directory (with source) and each configured Server's address. Its existing `eprintln!`s become events with the same text. The Settings window shows the Local data directory as read-only text, with a button that opens the folder in the platform file manager (using the existing open-folder mechanism, if there is one).

**Blocked by:** logging/01

**Status:** done

- [x] Starting `locate64-gui` from a terminal prints `Config file: …`, `Local data directory: … (default)` and one line per configured Server to stderr
- [x] `locate64-gui -v` shows debug events. `-q` hides the startup lines
- [x] The GUI creates no log file
- [x] The Settings window shows the Local data directory, and its button opens that folder (by hand, on Linux)

## Comments

- 2026-12-09 (orchestrator): Implemented and reviewed twice; one hand check is left. Logging is now shared by the CLI and the GUI in `locate64_client::logging`, and the CLI's output is byte-identical to before. Unlike the CLI, the GUI starts even when `LOCATE64_LOG` is invalid: it warns and uses the default level instead, so the hidden installer call and Start-menu launches cannot fail silently. "Open folder" goes core → `Cmd::OpenFolder` → `SettingsHost` → `desktop::open_folder`, and creates the folder if it does not exist. On Windows the startup lines, `-q`, `-v`, the fallback and the absence of a log file were checked by hand.
  **For a human:** open Settings, check that the Local data directory row is there, and click "Open folder", on Linux (and on Windows if convenient).

- 2026-12-14, orchestrator: hand check on Linux (2026-12-14): the row is there and "Open folder" calls `xdg-open` with the Local data directory (a stand-in `xdg-open` recorded it). Not repeated on Windows. Done.
