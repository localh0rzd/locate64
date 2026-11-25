# 06: Content security headers and audit logging

**What to build:** All content, preview and thumbnail responses carry `X-Content-Type-Options: nosniff` and `Content-Security-Policy: sandbox; default-src 'none'`; HTML, XHTML, XML and SVG are always served as attachment (story 36). Content requests are written to the audit log with User, Database, Published path and kind; thumbnail cache hits are counted, not logged per request (story 37).

**Blocked by:** 01; external prerequisite: `.scratch/server/issues/15` (audit log)

**Status:** done

- [x] Every content endpoint response has both headers
- [x] An HTML and an SVG fixture are served as attachment even without `download=1`
- [x] Audit entries appear for content and preview requests with the listed fields

## Comments

- Done in 01 on the raw content endpoint: `X-Content-Type-Options: nosniff`, `Content-Security-Policy: sandbox; default-src 'none'`, and forced `Content-Disposition: attachment` for HTML, XHTML, SVG and XML. Error responses (JSON errors, 416) still lack both headers, and the audit log is not written yet.
- Built in 06: the two safety headers now come from one `map_response` layer on the content, preview and thumbnail routes (`content.rs`), so JSON errors, 400/401/403/404/416 and 204 carry them too; the per-handler copy in `respond` is gone. HTML, XHTML, SVG and XML stay forced attachments (also on 206); fixtures for HTML and SVG are tested.
- Audit reuses the server-15 writer (`AppState::audit_record`, `AuthUser::record`): actions `content.read`, `content.preview`, `content.thumbnail` (target = Published path, detail `database=<name>`, actor = User, client IP when known). A served request is a success record. A request refused for lack of the `content` Permission (403) is a failure record, throttled to one per User and action per minute (new `Kind::ContentRefused`, as server-15 does for admin probes); 404s are not audited. One record per request: a Range or HEAD request is still one record (deliberate).
- Thumbnails: cache hits are not logged; they are counted and shown at `GET /api/v1/admin/metrics` as `thumbnail_cache.hits`. Remembered failures (the 204 served from the negative cache) count as hits too. A miss that asked for generation is audited as `content.thumbnail` with its real outcome: success only when an image was produced; no thumbnail, a timeout or a failure is a failure record. A hit found after waiting for another request's decode is not audited; a permission refusal from the job goes through the throttled refusal record.
- Tests: `tests/content.rs`, `tests/preview.rs`, `tests/thumbnail.rs`.
