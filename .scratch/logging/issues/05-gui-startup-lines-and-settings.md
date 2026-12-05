# 05: The GUI logs its setup and shows its Local data directory

**What to build:** `locate64-gui` logs through `tracing`. It accepts `-v`/`-vv`/`-q` and `LOCATE64_LOG` like the CLI and writes only to stderr, never to a file. At startup, at info level, it logs its config file, its Local data directory (with source) and each configured Server's address. Its existing `eprintln!`s become events with the same text. The Settings window shows the Local data directory as read-only text, with a button that opens the folder in the platform file manager (using the existing open-folder mechanism, if there is one).

**Blocked by:** logging/01

**Status:** ready-for-agent

- [ ] Starting `locate64-gui` from a terminal prints `Config file: …`, `Local data directory: … (default)` and one line per configured Server to stderr
- [ ] `locate64-gui -v` shows debug events. `-q` hides the startup lines
- [ ] The GUI creates no log file
- [ ] The Settings window shows the Local data directory, and its button opens that folder (by hand, on Linux)
