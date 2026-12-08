# 04: Models: Open in browser, Copy link, and the Web links settings category

**What to build:** Search-window model: a row's view gets `has_web_link`; the row menu, the Preview's action list and the Action bar get `OpenWebLink` and `CopyWebLink` when the Hit has one (absent otherwise), emitting host commands `OpenUrl(url)` and `CopyText(url)`. Settings model: a **Web links** category. The Admin edits the Admin's list (add, edit, remove, "try a path" via core `web_link`, field errors from the Server) and a User sees the Admin's read-only and edits their own; the Guest has no such category. Host commands `LoadWebLinks`, `StoreAdminWebLinks`, `StoreOwnWebLinks` and their answer events. A folder row's "Add a web link for me…" opens the own-link form prefilled with the folder's Published path. See spec stories 3, 6–10.

**Blocked by:** 01 (server calls can be faked in model tests)

**Status:** done

- [x] The actions appear only on Hits with a link and emit the right command with the right URL
- [x] "Try a path" uses the same function as the Server and shows which rule matched
- [x] Category per viewer: Admin editable, User read-only + own, Guest absent
- [x] Server field errors show beside the row they belong to

## Comments

- 2026-12-08: done. Accepted deviations: Copy web link emits the existing `CopyToClipboard{text}` (not a new `CopyText`); Open needs exactly one selected Hit with a link, Copy needs every selected Hit to have one (newline-joined); "Add a web link for me…" is in the row menu only, for one folder on a non-Guest Server Source; lists are drafts stored with an explicit Save; `LoadWebLinks` is sent when the category opens. Keyboard: Ctrl/Cmd+O opens, Ctrl/Cmd+K copies, claimed only while the action is present. Web labels: ui-OpenWebLink, ui-CopyWebLink ("Copy web link", distinct from ui-CopyLink), ui-AddWebLink. Hosts still ignore the new commands (05/06). The wizard step (story 4) is left to web-ui-redesign/07.
