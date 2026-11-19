# 12: Search window shows Folder size (GUI and web)

**What to build:** The shared search window (design.md §6) shows Folder size wherever size appears. The GUI and the web app only render what core and the Server return.

**Blocked by:** 03 (Sorting by Size mixes folders and files); external prerequisite: the search window (Details view, Preview pane, status bar, mobile layout) must exist

**Status:** ready-for-agent

- [ ] The Size column shows Folder size for folders, with an "indexed size" tooltip
- [ ] Sorting by the Size column mixes folders and files; keyboard sorting and Preview work for folders as for files
- [ ] The Preview pane for a folder shows "Folder · N Entries · Folder size"
- [ ] The status-bar selection total counts each selected Hit at its own size (folders at their Folder size, even when a file inside is also selected)
- [ ] The mobile web two-line row shows Folder size in "path · size · date"
- [ ] The screen reader announces a folder's Size cell with its value (best effort)
- [ ] With multiple Sources, each folder's Folder size comes from its own Source, and same-named folders aren't merged
