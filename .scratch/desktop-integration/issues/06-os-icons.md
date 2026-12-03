# 06: OS file-type icons with cache

**What to build:** `icon_for(type_key | path, size)` via `SHGetFileInfo`, `NSWorkspace.icon(forContentType:/forFile:)` and freedesktop icon theme + shared-mime-info; a cache keyed by type and size, per-file icons (`.exe`, `.ico`, `.lnk`, `.desktop`, `.app`) only for existing local paths keyed by (path, mtime); lookups off the UI thread with the bundled icon shown until ready; theme-aware where the OS provides it (stories 20–24).

**Blocked by:** 01

**Status:** done

- [x] Fake-platform test: one lookup per type key despite many rows; remote Hits never trigger per-file lookups
- [x] CI smoke test per OS: icons returned for `.txt`, `.png`, a folder
- [x] Failure falls back to the bundled icon

## Comments

Built (Linux / generic part):
- `crates/locate64-gui/src/icons.rs`: platform-independent `IconService` over `DesktopPlatform::icon_for(IconTarget::Type | File, size, dark)` (new trait method, default "unavailable"; the service makes its own platform on each worker thread). Type lookups and per-file lookups run on two separate threads, so a hung network mount cannot hold up type icons; `lookup` never blocks. Type icons cached by (type, size, colour scheme); per-file icons (`.exe .ico .lnk .desktop .app`) only for Hits of a local Database whose file exists (never for folders, except macOS `.app` bundles), cached by (path, mtime, size); the platform declares which extensions are per-file (`DesktopPlatform::per_file_icon_extensions`; Linux: only `.desktop`); Server Hits only ever get the type icon. A miss or failure shows the bundled icon and failures are not retried (the cache is bounded: icons are evicted first, and when failures fill it too it starts over, so the scan is rare); `set_dark` re-looks up for the new scheme (also applied at startup).
- `src/icons/freedesktop.rs` (`FreedesktopIcons`, one shared instance per process, behind `LinuxPlatform::icon_for`): shared-mime-info plus the icon theme spec (comma-separated `Directories`/`Inherits`/`ScaledDirectories`, inheritance, `hicolor`, `<theme>-dark` preferred in the dark scheme; theme from GTK settings or gsettings with a 2 s timeout; GTK lookup order, themes outer and names inner; `Icon=foo.png` is looked up as `foo`). `.desktop` files show their own `Icon=`.
- Shared helpers extracted from the Open with code: `src/mime_db.rs` (globs2 / aliases / subclasses, now used by `linux_handlers.rs` and the icon backend) and `src/xdg.rs` (XDG home/config/cache/data dirs, also used by the thumbnailer and Open with).
- Wired into the Slint rows (details, list) and Thumbnails tiles through `present.rs` (`icon`, `has-icon`, `folder`); slint images are cached per icon on the UI thread; the bundled icon is a drawn placeholder (`FileIcon` in `main.slint`). Tile icons are requested at 0.6 of the tile, as drawn.
- Tests: `crates/locate64-gui/tests/icons.rs` (fake platform: one lookup per type key, Server Hits never per-file, failure falls back, mtime key, folders named like executables, theme change; Linux smoke test for `.txt`, `.png`, folder, which fails when the MIME database and an icon theme exist and only skips on a bare machine; hermetic freedesktop test with a two-directory theme inheriting a parent).

Remaining:
- Windows (`SHGetFileInfo`) and macOS (`NSWorkspace.icon(forContentType:/forFile:)`) implementations of `icon_for`: both report "unavailable" (bundled icon shown), as for content-access/13. The per-OS CI smoke tests for them are also open.
- SVG-only icon themes: only PNG icons are decoded (no SVG rasteriser in the GUI); such a type falls back to the bundled icon.
- HiDPI: rows request 16 px regardless of scale factor; no bundled icon artwork beyond the drawn placeholder; the Open with handler icons (`Handler.icon`) are still not drawn.
- Arriving icons reset the row/tile models (cheap now that images are cached); a per-row `row_changed` would be finer-grained.
- `locate64_core::name_extension` is now public (the extension rule of `Hit::ext`), reused for the icon type key.
- The Windows/macOS `per_file_icon_extensions` lists (`exe ico lnk ...`, `app`) come with their `icon_for`.

- 2026-12-03, maintainer: macOS is out of scope: the NSWorkspace icon backend and its smoke test are wontfix. Only the Windows (SHGetFileInfo) backend remains.
- 2026-12-03, orchestrator: the Windows backend is done (`WindowsPlatform::icon_for` in `desktop/windows.rs`):
  - **Lookup:** type icons come from `SHGetFileInfoW` with `SHGFI_USEFILEATTRIBUTES` and a dummy `x.<ext>`, so there is no disk access. Per-file icons (`exe ico lnk`) use the real path.
  - **Sizes:** `SHGetImageList` gives 16, 32, 48 and 256 px. A jumbo icon that is only a small image in the corner of the 256 canvas is fetched again at 48 px.
  - **Format and theme:** the HICON is converted to RGBA. Windows shell icons are not theme-aware, so `dark` is ignored.
  - **Threads:** the shell is warmed up once per process, which avoids a race on the first concurrent `SHGetFileInfoW`. Type and per-file lookups never wait on each other.
  - **Tests:** the Windows smoke tests (`.txt`, `.png`, folder, plain file, an existing file) run in the Windows CI job.

  The SVG theme, HiDPI and handler-icon remainders in the comment above are still open as follow-ups and do not block this ticket.
