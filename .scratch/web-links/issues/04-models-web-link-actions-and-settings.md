# 04: Models: Open in browser, Copy link, and the Web links settings category

**What to build:** Search-window model: a row's view gets `has_web_link`; the row menu, the Preview's action list and the Action bar get `OpenWebLink` and `CopyWebLink` when the Hit has one (absent otherwise), emitting host commands `OpenUrl(url)` and `CopyText(url)`. Settings model: a **Web links** category. The Admin edits the Admin's list (add, edit, remove, "try a path" via core `web_link`, field errors from the Server) and a User sees the Admin's read-only and edits their own; the Guest has no such category. Host commands `LoadWebLinks`, `StoreAdminWebLinks`, `StoreOwnWebLinks` and their answer events. A folder row's "Add a web link for me…" opens the own-link form prefilled with the folder's Published path. See spec stories 3, 6–10.

**Blocked by:** 01 (server calls can be faked in model tests)

**Status:** ready-for-agent

- [ ] The actions appear only on Hits with a link and emit the right command with the right URL
- [ ] "Try a path" uses the same function as the Server and shows which rule matched
- [ ] Category per viewer: Admin editable, User read-only + own, Guest absent
- [ ] Server field errors show beside the row they belong to

## Comments
