# 09: OS thumbnailer backends

**What to build:** Real implementations of the thumbnailer trait: `IShellItemImageFactory` (Windows), QuickLook `QLThumbnailGenerator` (macOS), freedesktop thumbnail cache lookup plus `.thumbnailer` entries (Linux). Invoked only for local filesystems per the policy, off the UI thread.

**Blocked by:** 08

**Status:** ready-for-agent

- [ ] CI smoke test per OS returns an image for a PNG fixture or reports "unavailable" without error
- [ ] Manual checklist per OS: photos, videos and PDFs show OS thumbnails in the Thumbnails view
