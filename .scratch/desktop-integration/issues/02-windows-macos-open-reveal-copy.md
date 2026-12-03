# 02: Open, reveal and copy on Windows and macOS

**What to build:** Windows (`ShellExecuteExW`, `SHOpenFolderAndSelectItems`, `CF_UNICODETEXT`) and macOS (`NSWorkspace` open / `activateFileViewerSelectingURLs`, `NSPasteboard`) implementations of `open`, `reveal` and `copy_paths`; opening a folder Hit opens the folder (stories 1–4, 9).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] CI smoke test per OS: clipboard round trip of two paths
- [ ] Manual checklist per OS: open file, open folder Hit, reveal selects the file

## Comments

- 2026-12-03, maintainer: macOS is out of scope: the NSWorkspace/NSPasteboard implementations and the macOS smoke test and checklist are wontfix. "Per OS" below means Windows only.
