# 10: GUI Preview pane content (local and Server)

**What to build:** The Slint Preview pane shows text, images, archive listings and folder summaries; for local and remapped Hits it runs the content module on the local file, for Server Hits with `content` it uses the preview and content endpoints (stories 14–17, 20–26). PDFs and audio/video show the thumbnail, basic metadata and Open.

**Blocked by:** 02, 03, 08; external prerequisite: `.scratch/search-window/issues/16` (Slint renders the model)

**Status:** ready-for-agent

- [ ] Local and Server versions of the same fixture preview identically
- [ ] PDF and media show thumbnail + metadata + Open
- [ ] Manual checklist per OS covers each preview kind
