# 04: Open with ▸ on every OS

**What to build:** `handlers_for(paths)` (intersection for mixed types, default marked, with icons) and `open_with(handler, paths)` via `SHAssocEnumHandlers` / `IAssocHandler::Invoke`, gio `AppInfo` / `mimeapps.list`, and `LSCopyApplicationURLsForURL` / `NSWorkspace.open(_:withApplicationAt:)`; "Choose another app…" opens the OS picker where one exists (`OpenAsInfo`, gio dialog; omitted on macOS if unavailable) (stories 12–15).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Fake-platform test: mixed selection shows only common handlers; default is marked
- [ ] CI smoke test per OS: `handlers_for` returns a list (possibly empty) without error
- [ ] Manual checklist: launching a non-default handler opens the file
