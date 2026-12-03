# 13: Windows and macOS OS thumbnail backends

**What to build:** The Windows and macOS implementations of the OS thumbnailer seam added in 09 (`OsBackends` in `crates/locate64-gui/src/thumbnails.rs`): `IShellItemImageFactory::GetImage` on Windows and QuickLook `QLThumbnailGenerator` on macOS. Each makes `OsBackends::available()` list its `OsThumbnailer` and `OsBackends::thumbnail` return an image (encoded and fitted to the bucket the way the freedesktop backend's output is, via the core `thumbnail`) or `None` when the OS has none. Blocking calls, safe on the Executor's worker thread, local filesystems only per the policy. Add `windows-latest` and `macos-latest` CI jobs that run `system_os_thumbnailer_gives_an_image_or_unavailable`. Needs the Windows and macOS targets (and a QuickLook binding, e.g. objc2 crates) to type-check.

**Blocked by:** 09

**Status:** ready-for-agent

- [ ] Windows: `IShellItemImageFactory::GetImage` backend; CI smoke test on `windows-latest` returns an image for a PNG fixture or reports "unavailable" without error
- [ ] ~~macOS: QuickLook `QLThumbnailGenerator` backend; CI smoke test on `macos-latest` returns an image for a PNG fixture or reports "unavailable" without error
~~ — wontfix: macOS is out of scope (2026-12-03)
- [ ] Manual checklist, Windows: photos, videos and PDFs on a local disk show Explorer-like thumbnails in the Thumbnails view
- [ ] ~~Manual checklist, macOS: photos, videos and PDFs on a local disk show Finder-like thumbnails in the Thumbnails view
~~ — wontfix: macOS is out of scope (2026-12-03)

## Comments

- 2026-12-03, maintainer: macOS is out of scope: the QuickLook backend, the macos-latest CI job and the macOS manual checklist are wontfix. Only the Windows backend remains.
