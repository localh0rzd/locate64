# 07: Web app preview and thumbnail rendering

**What to build:** The Svelte Preview pane renders preview descriptors: text in a `<pre>` (never as HTML), images in `<img>`, PDFs in a bundled pdf.js viewer on the content URL, audio/video in native elements with range-based seeking, archive listings as a table, folders as the summary line, and reasons for "none" (stories 17–22, 24–25). Thumbnails view uses `<img loading="lazy">` with the bucket matching the slider. Download uses `download=1`.

**Blocked by:** 02, 03, 04; external prerequisite: `.scratch/search-window/issues/17` (web UI renders the model)

**Status:** done

- [x] A browser smoke test previews each fixture kind from the in-process Server
- [x] pdf.js is bundled (no CDN) and works under the web app's CSP
- [x] Text containing HTML markup renders as literal text
- [x] Seeking in a fixture video issues range requests

## Comments

- Done (2026-12-01): `Preview.svelte` renders text in `<pre>`, images, PDFs (bundled `pdfjs-dist`, lazy chunk, same-origin worker), audio/video, archive tables, folder summaries and "none"/403/404 reasons; Download uses `download=1` and folders show why they can't be downloaded. CSP gained `media-src 'self'`. Browser smoke test: `crates/locate64-server/tests/web_preview.rs` drives headless Chrome over a small CDP client (`web/tests/browser/`); it skips without Chrome/node/ffmpeg/`web/dist` unless `LOCATE64_REQUIRE_BROWSER`/`LOCATE64_REQUIRE_WEB_DIST` are set (CI doesn't set them yet). Checked by hand in a browser too. pdfjs-dist 6 has no `isEvalSupported` option; pdf.js runs without standard fonts/CMaps/wasm decoders, and the text `encoding` is not shown.
