# Spec: Native desktop integration

Status: ready-for-agent

Vocabulary follows CONTEXT.md. Decisions follow design.md §6 ("GUI (Slint)", "Web app — Open"), and ADR-0002 and ADR-0006. The search window (`.scratch/search-window/`) emits host commands (open, open folder, copy, existence check, context-menu items) and explicitly leaves their OS implementations, Open with ▸ discovery, the Explorer context menu, OS icons and drag-out out of scope; this spec covers them, plus the `locate64://` protocol the web app links to.

## Problem Statement

The search window knows what I want to do with a Hit — open it, show it in its folder, open it with a particular app, copy its path, drag it into an email — but on its own it can't do any of that. On Windows I expect the Explorer right-click menu to be there, on every OS I expect file icons that look like my file manager's, and "Open with" should list the same apps my OS would. When I find a file in the web app on my laptop, I want one click to open it in the native app instead of copying a path into a terminal. None of this should ever let a web page I visit open arbitrary programs on my machine.

## Solution

`locate64-gui` gets a **platform layer**: one trait with Windows, macOS and Linux implementations, through which every host command from the search-window model is executed. It provides:

- **Open**, **Open folder** (reveal the file selected in Explorer / Finder / the freedesktop file manager), **Copy path(s)**, and **existence checks** for remapped paths.
- **Open with ▸**: the OS's registered handlers for a file (`SHAssocEnumHandlers`, gio / `mimeapps.list`, `LSCopyApplicationURLsForURL`), launched with the file.
- **Windows Explorer context menu** (`IContextMenu`): an "Explorer menu" item of the app's context menu that opens the native Explorer menu beside it (not a nested cascade: Slint's popups cannot host the shell's owner-drawn submenus), and the same menu directly on Shift+right-click. Limit: the shell builds the menu for files of one folder, so with Hits from several folders selected the item is disabled with a reason (never a menu for a subset).
- **OS file-type icons** (`SHGetFileInfo`, `NSWorkspace`, freedesktop icon theme + MIME), with the bundled set as fallback.
- **Drag out** of selected Hits to other apps as a file list.
- **`locate64://` protocol handler**: the GUI registers it, resolves the link's Published path through the user's Remap rules, and reveals (or, after confirmation, opens) the file. A second launch forwards the link to the running instance.
- **OS theme and language detection** feeding the existing model inputs.

## User Stories

### Opening and revealing

1. As a GUI user, I want Enter or double-click to open a Hit with its default app, so that I get to the file immediately.
2. As a GUI user, I want Ctrl+Enter / "Open folder" to open the containing folder with the file selected, so that I see it in context.
3. As a Linux user, I want "Open folder" to select the file in my file manager when it supports it (`org.freedesktop.FileManager1.ShowItems`), and to open the parent folder otherwise, so that it works on every desktop.
4. As a GUI user, I want opening a folder Hit to open the folder itself, so that folders behave like in my file manager.
5. As a GUI user, I want opening several selected Hits to ask before opening more than a handful, so that I don't launch 200 windows by accident.
6. As a GUI user, I want a clear message when opening fails (no default app, file gone, permission denied), so that I know what happened.
7. As a GUI user, I want remote Hits opened via their remapped local path, and file actions only enabled when that path exists, so that I never try to open something unreachable (ADR-0006).
8. As a GUI user, I want existence checks for remapped paths to be fast and never hang on an unreachable network share, so that the window stays responsive.

### Copying

9. As a GUI user, I want Ctrl+C to copy the selected Hits' paths, one per line, so that I can paste them anywhere.
10. As a GUI user, I want Copy path to copy the remapped path when there is one and the Published path otherwise, so that the copied path is useful on this machine.
11. As a GUI user, I want "Copy as file" in the context menu to put the files on the clipboard as files, so that I can paste them into a file manager.

### Open with

12. As a GUI user, I want "Open with ▸" listing the apps my OS registers for the file's type, with their icons, so that I can choose a non-default app.
13. As a GUI user, I want the default app marked in that list, so that I know which one Enter uses.
14. As a GUI user, I want "Choose another app…" to open the OS's own picker where one exists, so that I can pick anything.
15. As a GUI user with several Hits of different types selected, I want "Open with ▸" to list only apps that handle all of them, so that the choice makes sense.

### Context menu

16. As a GUI user, I want the app's own context menu on every OS (Open, Open folder, Open with ▸, Copy path, Copy as file, Preview), so that the menu is consistent.
17. As a Windows user, I want the full Explorer context menu as a submenu, so that my shell extensions (7-Zip, Git, antivirus) are available.
18. As a Windows user, I want Shift+right-click to show the Explorer context menu directly, so that power users get it in one step.
19. As a keyboard user, I want Shift+F10 / the Menu key to open the context menu on the focused Hit, so that I don't need the mouse.

### Icons

20. As a GUI user, I want each Hit to show the same icon as my file manager, so that types are recognisable.
21. As a GUI user, I want icons cached per type (extension / MIME) and looked up off the UI thread, so that scrolling a million Hits stays smooth.
22. As a GUI user, I want files whose icon depends on the file itself (e.g. Windows `.exe`, `.lnk`) to get their own icon when local and the type icon otherwise, so that I see real icons without reading remote files.
23. As a GUI user, I want the bundled icon set used when the OS has no icon or the lookup fails, so that every Hit has an icon.
24. As a GUI user, I want icons that follow light/dark themes where the OS provides them, so that they don't clash.

### Drag out

25. As a GUI user, I want to drag selected Hits into another app (email, chat, file manager) as files, so that I can attach or copy them.
26. As a GUI user, I want dragging Hits into a text field to drop their paths, so that I can paste paths by dragging.
27. As a GUI user, I want drag out disabled for Hits that don't map to an existing local path, so that I never drop a broken reference.

### locate64:// links

28. As a web user on a machine with the GUI, I want a `locate64://` link on a Hit that opens the native app at that file, so that I can go from the browser to my file manager in one click.
29. As a GUI user, I want the protocol registered when I install the GUI (and from Settings), so that links work without manual setup.
30. As a GUI user, I want a link to reveal the file in its folder by default, so that clicking a link never runs anything.
31. As a GUI user, I want a link that asks to open a file to show me the full local path and wait for my confirmation, so that a web page can't open files behind my back.
32. As a GUI user, I want links to executables, scripts and shortcuts to be revealed only, never opened, so that a link can't launch a program.
33. As a GUI user, I want a link whose Published path no Remap rule maps to show a window explaining that and offering to add a Remap rule, so that I can fix it.
34. As a GUI user, I want a link to go to the already running GUI rather than starting a second one, so that I keep one window.
35. As a GUI user, I want malformed or unknown links rejected with a message, so that bad links fail safely.
36. As a GUI user, I want a link to name the Server and Database it came from, so that the right Remap rules apply when Servers publish the same paths.

### Theme and language

37. As a GUI user, I want the app to follow the OS light/dark setting live, so that it matches my desktop.
38. As a GUI user, I want the app language to default to my OS language when it's supported, so that German users get German.

## Implementation Decisions

- **Platform trait in `locate64-gui`** (one deep module, per-OS implementations behind `cfg`): `open(paths)`, `reveal(paths)`, `open_with(handler, paths)`, `handlers_for(paths) → [Handler{id, name, icon, is_default}]`, `system_open_with_dialog(path)`, `copy_paths(text)`, `copy_files(paths)`, `exists(paths, timeout)`, `icon_for(type_key | path, size) → Image`, `start_drag(paths)`, `shell_context_menu(paths, position)` (Windows only), `theme() + theme_changed`, `locale()`. The GUI's host loop maps every search-window command to exactly one trait call and feeds the results back as model events; the trait has no knowledge of Hits, Remap rules or Sources.
- **Windows:** `ShellExecuteExW` (open), `SHOpenFolderAndSelectItems` (reveal), `SHAssocEnumHandlers` + `IAssocHandler::Invoke` (Open with), `OpenAsInfo` dialog, `SHGetFileInfo` / `IShellItemImageFactory` for icons, `IContextMenu` via `SHCreateDefaultContextMenu` for the Explorer submenu, `CF_HDROP` + `CF_UNICODETEXT` for clipboard and drag, registry `HKCU\Software\Classes\locate64` for the protocol.
- **macOS:** `NSWorkspace` open / `activateFileViewerSelectingURLs`, `LSCopyApplicationURLsForURL` + `NSWorkspace.open(_:withApplicationAt:)`, `NSWorkspace.icon(forFile:/forContentType:)`, `NSPasteboard` with file URLs, `CFBundleURLTypes` in the app bundle's `Info.plist` for the protocol, delivered through the Apple Event `kAEGetURL`.
- **Linux:** `xdg-open` / gio for open, D-Bus `org.freedesktop.FileManager1.ShowItems` with fallback to opening the parent, gio `AppInfo` / `mimeapps.list` + `.desktop` files for handlers, freedesktop icon theme lookup by MIME (shared-mime-info), `text/uri-list` for clipboard and drag (X11 and Wayland through the windowing backend), a `.desktop` file with `MimeType=x-scheme-handler/locate64` registered via `xdg-mime` for the protocol.
- **Drag out** depends on Slint's support for external drag sources. Where Slint lacks it, the platform layer starts the OS drag session itself from the GUI's native window handle. If that proves infeasible on a platform in v1, drag out is disabled there and the context menu's "Copy as file" covers the need.
- **Existence checks** run on a worker pool with a per-path timeout (default 500 ms) and are cached per remapped path prefix for a short time, so an unreachable share is detected once and doesn't block every row.
- **Icon cache:** keyed by type (extension or MIME) and size; per-file icons (`.exe`, `.ico`, `.lnk`, `.desktop`, `.app`) are looked up per path only for existing local paths and cached by (path, mtime). All lookups run off the UI thread; rows show the bundled icon until the OS icon arrives.
- **`locate64://` URL format** (defined and parsed in `locate64-core`, so the web app builds links and the GUI parses them with the same code): `locate64://reveal?server=<server-url>&db=<database>&path=<published-path>` and `locate64://open?…`. Parameters are percent-encoded UTF-8. Anything else is rejected. The Server is identified by its base URL as configured in the client, so the GUI can pick that Server's Remap rules.
- **Link handling:** the GUI resolves the Published path through the Server's Remap rules (the same remap function as the search window), checks existence, and then reveals. `open` shows a confirmation dialog with the full local path; types classified as executable (by extension and, on Unix, the executable bit; `.lnk`, `.desktop`, `.app`, `.command`, scripts) are always revealed instead. Unmapped paths open Settings at Remap rules with the prefix prefilled.
- **Single instance:** the GUI takes a per-user lock and listens on a local IPC endpoint (named pipe on Windows, Unix domain socket in the runtime directory elsewhere; on macOS the Apple Event already reaches the running app). A second launch with a URL forwards it and exits.
- **Protocol registration** is a function in the platform layer, callable from Settings and from the installer through `locate64-gui --register-protocol` / `--unregister-protocol`, writing only per-user locations (no admin rights).
- **Theme and locale** feed the existing search-window and settings model inputs; the theme-changed notification is forwarded as an event.

## Testing Decisions

- **Seams:**
  - **Search-window commands → platform trait**, tested with a fake platform: the GUI host loop is driven with model commands and the test asserts which trait calls were made with which paths, and which events were fed back. This is the highest seam that covers the GUI-specific wiring without a real OS.
  - **`locate64://` format and parsing** through `locate64-core`'s public API, together with the link-handling decision (reveal / confirm-open / reveal-only / unmapped) as a pure function of the parsed link, Remap rules, existence result and file classification.
  - **Per-OS smoke tests** in CI on Windows, macOS and Linux runners that exercise the real implementations on temp files with side effects contained: `icon_for` returns an image for common types; `handlers_for` returns a list (possibly empty on a bare runner) without error; `copy_paths` round-trips through the clipboard where the runner has one; protocol registration writes the expected per-user registry key / `.desktop` file into a sandboxed `HOME`/profile and unregistration removes it. Open, reveal, drag and the Explorer menu are checked manually from a per-OS checklist.
- **A good test** checks external behaviour: commands in, platform calls and events out; link text in, decision out. It does not inspect COM objects, D-Bus messages or icon pixels.
- **Cases to cover:**
  - every search-window file command maps to one platform call with the remapped paths, and failures come back as error events with Fluent ids;
  - "open many" confirmation threshold;
  - existence checks time out without blocking, and an unreachable prefix is cached;
  - link parsing: valid reveal/open links, percent-encoded non-ASCII and Windows paths, unknown action, missing parameters, extra parameters, wrong scheme → rejected;
  - link decision: reveal by default; open asks for confirmation; executables and shortcuts are reveal-only; unmapped path → Remap suggestion with the prefix; unknown Server → message;
  - single instance: a second instance forwards the link and exits (tested with two processes on the CI runners).
- **Prior art:** the search-window model tests define the commands this layer consumes (`.scratch/search-window/`); core public-API tests (`.scratch/local-index-core/`). The repo has no code yet.

## Out of Scope

- Linux service menus (KDE, Thunar) and macOS Services (after v1, design.md §1).
- Shell integration the other way round: "Search with locate64" in Explorer / Finder context menus.
- A tray icon, global hotkey or background agent.
- Opening remote files without a Remap rule (e.g. downloading to a temp file and opening it).
- Thumbnails (content-access spec) and the Settings window UI for Remap rules and protocol registration (settings-window spec).
- Installers themselves (packaging-deployment spec); they call the registration function defined here.
- Full screen-reader support.

## Further Notes

- The reveal-by-default rule for `locate64://` and the reveal-only list for executables are security decisions made in this spec; design.md only names the protocol.
- Slint's external drag-and-drop support is the main technical risk here; check it with a small prototype before committing to the drag-out stories.
- Windows `IContextMenu` hosting needs a message loop that can dispatch `WM_INITMENUPOPUP` and friends to the shell's handler; verify it coexists with Slint's event loop early.
