# 07: Web app preview and thumbnail rendering

**What to build:** The Svelte Preview pane renders preview descriptors: text in a `<pre>` (never as HTML), images in `<img>`, PDFs in a bundled pdf.js viewer on the content URL, audio/video in native elements with range-based seeking, archive listings as a table, folders as the summary line, and reasons for "none" (stories 17–22, 24–25). Thumbnails view uses `<img loading="lazy">` with the bucket matching the slider. Download uses `download=1`.

**Blocked by:** 02, 03, 04; external prerequisite: `.scratch/search-window/issues/17` (web UI renders the model)

**Status:** ready-for-agent

- [ ] A browser smoke test previews each fixture kind from the in-process Server
- [ ] pdf.js is bundled (no CDN) and works under the web app's CSP
- [ ] Text containing HTML markup renders as literal text
- [ ] Seeking in a fixture video issues range requests
