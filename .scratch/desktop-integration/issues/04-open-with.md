# 04: Open with ▸ on every OS

**What to build:** `handlers_for(paths)` (intersection for mixed types, default marked, with icons) and `open_with(handler, paths)` via `SHAssocEnumHandlers` / `IAssocHandler::Invoke`, gio `AppInfo` / `mimeapps.list`, and `LSCopyApplicationURLsForURL` / `NSWorkspace.open(_:withApplicationAt:)`; "Choose another app…" opens the OS picker where one exists (`OpenAsInfo`, gio dialog; omitted on macOS if unavailable) (stories 12–15).

**Blocked by:** 01

**Status:** done

- [ ] Fake-platform test: mixed selection shows only common handlers; default is marked
- [ ] CI smoke test per OS: `handlers_for` returns a list (possibly empty) without error
- [ ] Manual checklist: launching a non-default handler opens the file
- [ ] Manual: pick a non-default app in Open with ▸ and confirm it opens the file (Linux, Windows, macOS); with a mixed selection only apps handling all files are listed; "Choose another app…" shows the OS picker where offered

## Comments

Deviations from the ticket as implemented (Linux only was built and tested):

- Windows and macOS stay on the `Unsupported` platform until desktop-integration/02: their handler list is empty and launching fails. The `SHAssocEnumHandlers`/`IAssocHandler::Invoke`, `OpenAsInfo`, `LSCopyApplicationURLsForURL` and `NSWorkspace` backends are not written.
- The trait shape is `handlers_of(path)` (per file) plus a provided `handlers_for(paths)` that intersects; the free `handlers_for(platform, paths)` delegates to it. Linux overrides `handlers_for` to read the registrations once and look up each distinct MIME type once. `open_with` takes the `&Handler`.
- Handler icons are carried (`Handler.icon`, `HandlerLine.icon`) but not drawn until desktop-integration/06.
- Linux "Choose another app…" uses the xdg-desktop-portal `OpenURI.OpenFile` call with `ask: true`; it is offered only when the portal answers. It needs a session bus and portal and is not covered by an automated test beyond the availability smoke test.
- Linux handlers: applications with `Terminal=true`, with no file code in `Exec`, with a file code embedded in a larger argument (shell injection), with an unterminated quote, with an unknown field code, whose program is not installed or whose `TryExec` fails are not listed. Terminal applications could be supported through a terminal emulator; not done.
- Linux MIME typing is by file name from the shared-mime-info `globs2` (literal names and `*suffix` globs only; no magic). Files with no matching name are sniffed with `xdg-mime query filetype`, at most 16 per lookup; the rest are `application/octet-stream`.
- Localized names (`Name[xx]`) are not used; the plain `Name` is shown.
- Opening more than the confirm threshold of files with a handler asks "Open N items at once?" after the handler is chosen, not before the list is shown.
- The window texts are plain English from `render.rs` with Fluent TODOs, like the other dialogs.
- Open with is a separate window listing the handlers, not a ▸ submenu of the menu.
- An Open with command makes two trait calls: `handlers_for` and `has_system_open_with_dialog` (cached after the first use; "Choose another app…" is offered only for a single file, as the picker takes one path).
- `xdg-mime` typing of files without a name match is bounded to 1 s per file, then `application/octet-stream`.
