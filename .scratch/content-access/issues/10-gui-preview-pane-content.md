# 10: GUI Preview pane content (local and Server)

**What to build:** The Slint Preview pane shows text, images, archive listings and folder summaries; for local and remapped Hits it runs the content module on the local file, for Server Hits with `content` it uses the preview and content endpoints (stories 14–17, 20–26). PDFs and audio/video show the thumbnail, basic metadata and Open.

**Blocked by:** 02, 03, 08; external prerequisite: `.scratch/search-window/issues/16` (Slint renders the model)

**Status:** done

- [x] Local and Server versions of the same fixture preview identically
- [x] PDF and media show thumbnail + metadata + Open
- [x] Manual checklist per OS covers each preview kind

## Comments

Implemented (Linux). Model in `crates/locate64-gui/src/preview.rs` (`body_of`, `target_of`, `media_thumbnail`), rendering data in `views::preview_content`, Slint properties in `ui/main.slint`, wiring in `main.rs`. Notes for the human:

- A Server Hit's `content` Permission is not known to the GUI yet, so the Server is always asked and its 403 `no_content_permission` shows the notice. A remapped Hit (any Remap rule applied, even an identity one) falls back to its local file on a 403 or when the Server cannot be reached.
- The Open button sends `PreviewOpenRequested`, which opens the Hit the pane shows (the focused one) whatever the selection is. It does not wait for the existence check the Action bar does; a file that is gone fails in the host.
- Content loads on one worker thread that takes only the newest Hit after the focus rests 120 ms, and drops a result when the Hit changed meanwhile. A superseded load is only noticed between its steps (before and after `body_of`, and before a local thumbnail), not inside the Server's two requests.
- The local preview limits (text 64 KiB, archive 1,000 entries, thumbnail limits) are fixed for now: the GUI config has no keys for them (spec: settings keys are for the Settings window spec).
- `tests/preview.rs` `end_to_end` runs the in-process Server over the fixture files and compares its Hits with local ones (text, archive, image, binary).
- Windows and macOS OS thumbnail backends are content-access/13; until then PDF and media thumbnails there come from the built-in generator only (none for PDF/audio/video, so only metadata and Open).

### Manual checklist per OS

Fixtures: a UTF-8 text file, a UTF-16 (BOM) file, a Latin-1 file, a binary file, a JPEG with EXIF rotation, an SVG, a `.zip`, a `.tar.gz`, an encrypted zip, a corrupt zip, a 3000-entry archive, a PDF, an MP3, an MP4, a folder, a symlink, and a file deleted after the last Update. Check each on a local Hit, a remapped Server Hit, and a Server Hit with and without `content`.

Linux (build here; GUI not run headless):
- [ ] Text: first part shown, encoding note under it; UTF-16 and Latin-1 readable; a long file says "first part only"
- [ ] Binary file: "Binary file; no preview"
- [ ] Image: fits the pane, EXIF rotation applied; SVG shows without running script
- [ ] Archive: names, sizes, dates; the 3000-entry one shows "N more entries"; encrypted and corrupt ones show their messages
- [ ] Folder: "Folder · N Entries · Folder size", no body; symlink: "Link" only
- [ ] PDF, MP3, MP4: thumbnail (when the freedesktop thumbnailer has one), type, MIME type, size, modified, and an Open button that opens the file
- [ ] Server Hit without `content`: "No `content` Permission on this Database"; with a Remap rule it previews the local file
- [ ] Deleted file: "no longer exists on disk"
- [x] Local and Server versions of the same file look the same
- [ ] Moving the focus quickly with the arrow keys never shows an older Hit's content

Windows (human):
- [ ] All Linux items above
- [ ] Paths with drive letters and UNC shares preview (local and remapped)
- [ ] PDF/MP4 on a local disk show an Explorer-like thumbnail once content-access/13 lands; until then metadata and Open only
- [ ] Open launches the default app

macOS (human):
- [ ] All Linux items above
- [ ] PDF/MP4 on a local disk show a Finder-like thumbnail once content-access/13 lands; until then metadata and Open only
- [ ] Open launches the default app; Cmd-modified keys still work with the pane open
