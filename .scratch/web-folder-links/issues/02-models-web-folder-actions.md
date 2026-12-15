# 02: Models: Open web folder in browser, Copy web folder link, and their keys

**What to build:** In the search-window model:
- **Actions.** `Action::OpenWebFolderLink` and `Action::CopyWebFolderLink`, placed right after `CopyWebLink` and absent when they don't apply.
  - Open: exactly one selected Hit with a Web folder link; emits `OpenUrl { url }`.
  - Copy: every selected Hit has one; emits `CopyToClipboard { text }` with the distinct links in display order (as Copy web link), joined by newlines.
- **Row view.** Gains `has_web_folder_link`.
- **Keys.** Ctrl/Cmd+Shift+O and Ctrl/Cmd+Shift+K, claimed only while the action is present. Plain Ctrl+O and Ctrl+K must now require Shift to be up: today `key_action` ignores Shift, so Ctrl+Shift+K copies the Web link.
- **Labels.** Web message ids `ui-OpenWebFolderLink` ("Open web folder in browser" / "Web-Ordner im Browser öffnen") and `ui-CopyWebFolderLink` ("Copy web folder link" / "Web-Ordnerlink kopieren"). `web/src/lib/types.ts` mirrors the new action names and view field.

See spec stories 1–6.

**Blocked by:** 01

**Status:** done

- [x] Presence tests: one Hit with or without the field; several Hits, all or not all with it
- [x] The copied text has duplicates removed and keeps display order
- [x] Ctrl+Shift+O/K are claimed only while the action is present; with Shift held, Ctrl+O/K no longer do Open/Copy web link

## Comments

- 2026-12-15, done: `Action::OpenWebFolderLink` / `CopyWebFolderLink` after `CopyWebLink`; the presence code for both link kinds is one `link_actions` closure. Accepted deviation: Copy keeps display order, like Copy web link (spec updated). All four web-link keys go through `KeyAction::Invoke`; plain Ctrl+O/K need Shift up. Other Ctrl+Shift+letters are still claimed as their Ctrl shortcut (pre-existing, out of scope). No per-action shortcut hint text exists in the model.
