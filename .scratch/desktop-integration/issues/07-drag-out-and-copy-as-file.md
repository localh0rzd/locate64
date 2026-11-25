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

- Windows and macOS `copy_files` (`CF_HDROP`; `NSPasteboard` file URLs) and `start_drag`.
- **Follow-up gap: X11 "Copy as file".** Feasible as a selection owner with custom targets through `x11rb` 0.13 (already in the tree via arboard), not built here; on X11 and on GNOME Wayland the item is disabled.
- Linux drag out (see above).
- The Slint GUI has no selection events wired yet (search-window/16 pass 3), so nothing was tried by hand.
- Manual checklist (for the human):
  - [ ] Wayland (wlroots/KDE): select a file, Copy as file, paste in a file manager (Dolphin/Thunar/Nautilus-compatible): file copied
  - [ ] Paste into an email composer or chat window: file attached
  - [ ] Paste into a text field: the path appears (not a `file://` URI)
  - [ ] Copy as file is disabled with a reason for a Server Hit with no Remap rule, a missing file, and on GNOME/X11
  - [ ] Windows/macOS (after implementing): drag one and several Hits into an email client (attached), a file manager (copied) and a text field (paths dropped as text)
  - [ ] Drag does not start for Hits with an unmapped or missing path
