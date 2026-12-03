# 02: Open, reveal and copy on Windows and macOS

**What to build:** Windows (`ShellExecuteExW`, `SHOpenFolderAndSelectItems`, `CF_UNICODETEXT`) and macOS (`NSWorkspace` open / `activateFileViewerSelectingURLs`, `NSPasteboard`) implementations of `open`, `reveal` and `copy_paths`; opening a folder Hit opens the folder (stories 1–4, 9).

**Blocked by:** 01

**Status:** ready-for-human

- [x] CI smoke test per OS: clipboard round trip of two paths
- [ ] Manual checklist per OS: open file, open folder Hit, reveal selects the file

## Comments

- 2026-12-03, maintainer: macOS is out of scope: the NSWorkspace/NSPasteboard implementations and the macOS smoke test and checklist are wontfix. "Per OS" below means Windows only.
- 2026-12-03, orchestrator: Windows is implemented in `crates/locate64-gui/src/desktop/windows.rs`:
  - `open` uses `ShellExecuteExW` with the default verb.
  - `reveal` uses `SHOpenFolderAndSelectItems`, one window per parent folder. A drive or share root is shown selected in its parent, and `reveal` never runs a default verb, because `locate64://` links reach it (story 30). If selecting fails, the parent folder opens instead.
  - `copy_paths` puts the paths on the clipboard as `CF_UNICODETEXT`, separated by CRLF.
  - `open_url` (http and https only) was added too.

  Windows "Open with" is split out to 11. The clipboard round trip runs in the Windows CI job. What is left is the manual checklist, for a human on Windows:
  - Open a file. It should start in its default app.
  - Open a folder Hit. It should open in Explorer.
  - Reveal a file. Explorer should open on its folder with the file selected.
  - Optionally, run `cargo test -p locate64-gui --test integration -- --ignored windows_`, which opens real windows.

  Tick the checklist box when done, and set the status to done.
