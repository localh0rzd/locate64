# 02: Content module: sniffing, text previews and the preview endpoint

**What to build:** The shared, native-only content module (in core behind a `content` feature, or `locate64-content`) with `sniff` (extension + magic bytes) and `text_preview(max_bytes)` (UTF-8, UTF-16 with BOM, legacy fallback, binary detection, truncated flag). `GET /api/v1/databases/{db}/preview?path=…` returns a JSON descriptor: text, image/pdf/media (pointing at the content URL), folder ("Folder · N Entries · Folder size"), or "none" with a reason (stories 14–17, 24–26). Default text limit 64 KiB, configurable.

**Blocked by:** 01

**Status:** done

- [x] UTF-8, UTF-16 (BOM) and Latin-1 fixtures decode; a binary fixture returns "binary"
- [x] Truncation flag set at the limit
- [x] Image, PDF, audio and video fixtures return descriptors with the content URL
- [x] Folder descriptor carries Entry count and Folder size from the caller's filtered view
- [x] A file deleted since the Update returns "no longer exists"; no `content` returns the permission reason

## Comments

- Folder previews also require the `content` Permission (403 `no_content_permission`), following the spec's "403 on every content endpoint", even though Folder size and Entry count are metadata the caller may already see. Flagged for the user to confirm.
