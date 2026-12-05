# 07: Drag out and "Copy as file" (prototype first)

**What to build:** First, a prototype checking external drag sources in Slint, or starting an OS drag session from the native window handle (`DoDragDrop` with `CF_HDROP`; `NSDraggingSession`; `text/uri-list` on X11/Wayland). Then `start_drag(paths)` with files plus a text fallback for text fields, disabled for Hits without an existing local path, and `copy_files(paths)` for "Copy as file" (stories 11, 25–27). If a platform proves infeasible, disable drag there and record why.

**Blocked by:** 01, 03

**Status:** ready-for-human

- [x] Prototype outcome per OS recorded under `## Comments`
- [x] Fake-platform test: drag and Copy as file disabled for unmapped or missing paths
- [ ] Manual checklist: drag into an email client, a file manager and a text field

## Comments

### Prototype outcome per OS

The verdicts below are a **desk analysis; no prototype was run** on any OS. Stories 25 and 26 (drag out, drop as text) are **unverified everywhere**.

- **Linux (X11/Wayland): drag out disabled, not built.** Slint 1.19 has no drag source API, and its `raw-window-handle-06` feature does give window and display handles. The real blockers: on Wayland, `wl_data_device.start_drag` needs the serial of the triggering input event, which winit does not expose; on X11 it needs a hand-written XDND source (selection ownership, `XdndEnter/Position/Drop`, pointer grab). `LinuxPlatform::can_drag_out()` is false, the model's `Platform::can_drag_out` mirrors it, so the model never emits `DragOut` there. No Slint drag gesture is wired.
- **Windows: feasible, not built.** `DoDragDrop` with an `IDataObject` carrying `CF_HDROP` and `CF_UNICODETEXT` plus an `IDropSource`, started from the pointer-down handler on the UI thread (`HWND` from the raw window handle). Reports unavailable.
- **macOS: feasible, not built.** `beginDraggingSession(with:event:source:)` on the `NSView` with file URL and string pasteboard items; needs the originating `NSEvent`, which Slint/winit does not hand out. Reports unavailable.

### Built

- Core (`crates/locate64-core/src/search_window.rs`): `Action::CopyAsFile` (native Action bar **and** context menu; appearing in the bar too is intentional, the context menu reuses the action list), last item. Enabled like Open (mapped, existing local path; same disabled reasons) and additionally needs `Platform::can_copy_files`, else disabled with `action-disabled-unsupported`. `SearchWindowEvent::DragOutStarted` emits `SearchWindowCommand::DragOut` only when `Platform::can_drag_out` is set and the paths are mapped and existing. Shared helpers `file_reason` and `action_enabled`. No history recording.
- GUI `desktop.rs`: `DesktopPlatform::can_copy_files()`, `copy_files(paths)`, `can_drag_out()` (default false), `start_drag(paths)`. `ActionHost` maps `CopyAsFile` to one `copy_files` call (failure: `action-error-copy-failed`). `DragOut` in `ActionHost` calls `start_drag` only if `can_drag_out()`. In `main.rs` `DragOut` is handled on the UI thread (a real drag must start inside the pointer handler), not on the action worker. Message text for `action-disabled-unsupported` is in `format.rs` (there are no Fluent catalogs yet).
- Linux Copy as file (`desktop/linux_clipboard.rs`, **Wayland with a data-control protocol only**): `text/uri-list` (CRLF), `x-special/gnome-copied-files`, and the paths as `text/plain[;charset=utf-8]`, `UTF8_STRING`, `STRING`, `TEXT` (library's own text additions turned off). GNOME's Mutter lacks data-control, so the item is disabled there. Served from a thread named `copy-as-file`; content vanishes on exit unless a clipboard manager keeps it; serve errors are dropped. `file_uri` moved to the shared `src/file_uri.rs`.
- Tests: core `search_window_selection.rs` (enablement, reasons, capability flags, DragOut); `tests/desktop.rs` (fake platform command routing, plus SearchWindow -> commands -> `ActionHost` acceptance tests for an unmapped Hit, a missing file and an existing file); `linux_clipboard` unit tests and a Wayland read-back test of `text/uri-list`, gnome-copied-files and `text/plain` (skips without data-control).

### Remaining

- ~~Windows `copy_files` and `start_drag`~~ built 2026-12-05 (see the comment below). macOS is out of scope (wontfix for the project).
- **Follow-up gap: X11 "Copy as file".** Feasible as a selection owner with custom targets through `x11rb` 0.13 (already in the tree via arboard), not built here; on X11 and on GNOME Wayland the item is disabled.
- Linux drag out (see above).
- The Slint GUI has no selection events wired yet (search-window/16 pass 3), so nothing was tried by hand.
- Manual checklist (for the human):
  - [ ] Wayland (wlroots/KDE): select a file, Copy as file, paste in a file manager (Dolphin/Thunar/Nautilus-compatible): file copied
  - [ ] Paste into an email composer or chat window: file attached
  - [ ] Paste into a text field: the path appears (not a `file://` URI)
  - [ ] Copy as file is disabled with a reason for a Server Hit with no Remap rule, a missing file, and on GNOME/X11
  - [ ] Windows (built, never dragged by hand): drag one and several Hits into an email client (attached), a file manager (copied) and a text field (paths dropped as text)
  - [ ] Drag does not start for Hits with an unmapped or missing path
  - [ ] Windows: dropping the dragged Hits back onto locate64's own window is a harmless no-op

### 2026-12-05: Windows Copy as file and drag out

**Built** (`crates/locate64-gui/src/desktop/windows_transfer.rs`, wired in `windows.rs`):
- `WindowsPlatform::can_copy_files()` and `can_drag_out()` are true.
- `copy_files(paths)`: replaces the clipboard with `CF_HDROP` (a wide `DROPFILES` block), `CF_UNICODETEXT` (paths, CR LF separated, so a text field gets paths, not URIs) and the registered "Preferred DropEffect" = `DROPEFFECT_COPY`. Empty input, an unopenable clipboard or a failed set map to `PlatformError::Failed`.
- `start_drag(paths)`: `OleInitialize` (balanced), the shell data object of `SHCreateDataObject` over PIDLs (the existing `data_object_for` of the Open with code, now `pub(super)`), `CF_UNICODETEXT` added with `IDataObject::SetData` (best effort), then `SHDoDragDrop` with a null window and null drop source (the shell supplies its default source), effects COPY and LINK only (no MOVE, so a drag never moves a Hit's file). Empty input fails. `main.rs` already runs `DragOut` on the UI thread via `drag_out`; no HWND is passed because `SHDoDragDrop` takes a null one. Winit also initialises OLE on the UI thread; the extra balanced `OleInitialize` is harmless.
- Dependency: none added. Only the existing `windows-sys` feature `Win32_System_Com_StructuredStorage` (for `STGMEDIUM`) was enabled for the normal build (it was already a dev-dependency feature).

**Verified** (Windows VM): integration test `windows_copy_as_file::copied_files_are_a_file_list_with_the_paths_as_text_and_a_copy_effect` calls `copy_files` with two real files (one with a non-ASCII name) and reads the real clipboard back: `CF_HDROP` via `DragQueryFileW`, `CF_UNICODETEXT`, Preferred DropEffect == 1. Unit tests for the `DROPFILES` block layout, the text, and refusing empty input (`copy_files` and `start_drag`). Clippy clean for `locate64-gui`; full workspace suite result in the run report.

**Not verified:** no real drag was run (a drag needs pointer input on a selection, and the GUI has no selection events wired yet, search-window/16), so the shell data object plus `SetData` of text, the drop into an email client, a file manager and a text field are untested. Real paste of the clipboard into Explorer or an email client was not tried either (the VM is a live desktop). Linux drag stays disabled; macOS out of scope.

**Review round (2026-12-05):** a shared `set_clipboard(&[(format, bytes)])` in `windows_transfer.rs` now serves both `copy_files` and `set_clipboard_text`; all blocks are allocated before `EmptyClipboard`, so an allocation failure leaves the user's clipboard untouched (if `SetClipboardData` fails part way, the formats set so far stay on the already emptied clipboard and the rest are missing; the error is returned). The text is built from the paths' UTF-16 units (an unpaired surrogate survives; unit test). `DRAGDROP_S_CANCEL` from `SHDoDragDrop` is logged to stderr (`locate64-gui: the drag out ended without a drop (cancelled)`); the return stays `Ok`. The two real-clipboard tests share a `CLIPBOARD` mutex, and the new one saves and restores the user's clipboard text. Manual checklist gained: dropping Hits back onto locate64's own window is a no-op.
