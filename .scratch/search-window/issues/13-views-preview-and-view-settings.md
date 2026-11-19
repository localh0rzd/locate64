# 13: Views, Preview pane and remembered view settings

**What to build:** The view switcher (Details | List | Thumbnails, with a thumbnail size in Thumbnails view), the Preview pane (toggle, width, target = focused Hit, following the focus as it moves), and per-Database view settings (view, columns, sort, Preview state and width, thumbnail size) persisted through host commands and restored when that Database is the active scope.

**Blocked by:** 03, 11

**Status:** ready-for-agent

- [ ] Switching views updates the view state; thumbnail size exists only in Thumbnails view
- [ ] Preview toggles, follows the focused Hit, and keeps its width
- [ ] View settings change emits a persist command keyed by Database
- [ ] Reopening with stored settings restores view, columns, sort and Preview state
