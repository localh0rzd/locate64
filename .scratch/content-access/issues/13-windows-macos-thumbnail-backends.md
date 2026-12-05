# 13: Windows and macOS OS thumbnail backends

**What to build:** The Windows and macOS implementations of the OS thumbnailer seam added in 09 (`OsBackends` in `crates/locate64-gui/src/thumbnails.rs`): `IShellItemImageFactory::GetImage` on Windows and QuickLook `QLThumbnailGenerator` on macOS. Each makes `OsBackends::available()` list its `OsThumbnailer` and `OsBackends::thumbnail` return an image (encoded and fitted to the bucket the way the freedesktop backend's output is, via the core `thumbnail`) or `None` when the OS has none. Blocking calls, safe on the Executor's worker thread, local filesystems only per the policy. Add `windows-latest` and `macos-latest` CI jobs that run `system_os_thumbnailer_gives_an_image_or_unavailable`. Needs the Windows and macOS targets (and a QuickLook binding, e.g. objc2 crates) to type-check.

**Blocked by:** 09

**Status:** done

- [x] Windows: `IShellItemImageFactory::GetImage` backend; CI smoke test on `windows-latest` returns an image for a PNG fixture or reports "unavailable" without error
- [ ] ~~macOS: QuickLook `QLThumbnailGenerator` backend; CI smoke test on `macos-latest` returns an image for a PNG fixture or reports "unavailable" without error~~ — wontfix: macOS is out of scope (2026-12-03)
- [x] Manual checklist, Windows: photos, videos and PDFs on a local disk show Explorer-like thumbnails in the Thumbnails view
- [ ] ~~Manual checklist, macOS: photos, videos and PDFs on a local disk show Finder-like thumbnails in the Thumbnails view~~ — wontfix: macOS is out of scope (2026-12-03)

## Comments

- 2026-12-03, maintainer: macOS is out of scope: the QuickLook backend, the macos-latest CI job and the macOS manual checklist are wontfix. Only the Windows backend remains.
- 2026-12-03, orchestrator: the Windows backend is built, in `crates/locate64-gui/src/thumbnails/windows_shell.rs`.
  - **How it works:** `SHCreateItemFromParsingName` and `IShellItemImageFactory::GetImage` with `SIIGBF_THUMBNAILONLY`. The result is converted to straight RGBA and fitted with the core `thumbnail`.
  - **Time limits:** each call runs on a helper thread and gives up after 15 s (`OS_THUMBNAIL_TIMEOUT`). Abandoned calls are capped at 4. A file that timed out is remembered for the session by path and mtime.
  - **Path guard:** UNC paths are refused, as a check on top of the policy's local-filesystem probe.
  - **Shared code:** the Win32 helpers it shares with the icon code moved to `src/win32.rs`.
  - **Tests:** the smoke test runs, not ignored, in the Windows CI job. The cache test that 2026-12-03 deferred to this ticket runs again; its ignore was a 100 ns timestamp precision issue in the test.
  - **Still open:** the Windows manual checklist, which needs a human. Note that the GUI currently uses the Executor only for the Preview pane, so check thumbnails there as well as in the Thumbnails view.

- 2026-12-04, orchestrator: the Windows manual check, on the Windows 11 VM (debug build, local `media` folder with a PNG, JPG, MP4 and PDF).
  - **Preview pane: Explorer-like.**
    - The PNG and JPG show their pictures.
    - The MP4 shows its (white) first frame.
    - The PDF shows a generic page, exactly as Explorer does on this VM, which has no PDF thumbnail handler.
  - **Thumbnails view: no thumbnails, only the OS file-type icons.** No code requests thumbnails for tiles: `present.rs` `set_tiles` builds `TilesModel` with only `icon_size`, and main.slint's tile comment says thumbnails are content-access/08. The Executor is used only by the Preview pane (`preview.rs` `media_executor`).
  - **Box:** stays unticked. Filed content-access/14 for the missing wiring.
- 2026-12-05, orchestrator: the last Windows box is now ticked. content-access/14 connected the tiles to the Executor. In the Thumbnails view on the Windows 11 VM, the MP4, PNG and JPG show Explorer-like thumbnails, and the PDF keeps its icon, as it does in Explorer here. The macOS boxes are wontfix, so this ticket is done.
