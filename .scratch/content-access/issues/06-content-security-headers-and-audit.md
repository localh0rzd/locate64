# 06: Content security headers and audit logging

**What to build:** All content, preview and thumbnail responses carry `X-Content-Type-Options: nosniff` and `Content-Security-Policy: sandbox; default-src 'none'`; HTML, XHTML, XML and SVG are always served as attachment (story 36). Content requests are written to the audit log with User, Database, Published path and kind; thumbnail cache hits are counted, not logged per request (story 37).

**Blocked by:** 01; external prerequisite: `.scratch/server/issues/15` (audit log)

**Status:** ready-for-agent

- [ ] Every content endpoint response has both headers
- [ ] An HTML and an SVG fixture are served as attachment even without `download=1`
- [ ] Audit entries appear for content and preview requests with the listed fields

## Comments

- Done in 01 on the raw content endpoint: `X-Content-Type-Options: nosniff`, `Content-Security-Policy: sandbox; default-src 'none'`, and forced `Content-Disposition: attachment` for HTML, XHTML, SVG and XML. Error responses (JSON errors, 416) still lack both headers, and the audit log is not written yet.
