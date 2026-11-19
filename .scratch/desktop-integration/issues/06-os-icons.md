# 06: OS file-type icons with cache

**What to build:** `icon_for(type_key | path, size)` via `SHGetFileInfo`, `NSWorkspace.icon(forContentType:/forFile:)` and freedesktop icon theme + shared-mime-info; a cache keyed by type and size, per-file icons (`.exe`, `.ico`, `.lnk`, `.desktop`, `.app`) only for existing local paths keyed by (path, mtime); lookups off the UI thread with the bundled icon shown until ready; theme-aware where the OS provides it (stories 20–24).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Fake-platform test: one lookup per type key despite many rows; remote Hits never trigger per-file lookups
- [ ] CI smoke test per OS: icons returned for `.txt`, `.png`, a folder
- [ ] Failure falls back to the bundled icon
