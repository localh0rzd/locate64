# 07: Drag out and "Copy as file" (prototype first)

**What to build:** First, a prototype checking external drag sources in Slint, or starting an OS drag session from the native window handle (`DoDragDrop` with `CF_HDROP`; `NSDraggingSession`; `text/uri-list` on X11/Wayland). Then `start_drag(paths)` with files plus a text fallback for text fields, disabled for Hits without an existing local path, and `copy_files(paths)` for "Copy as file" (stories 11, 25–27). If a platform proves infeasible, disable drag there and record why.

**Blocked by:** 01, 03

**Status:** ready-for-agent

- [ ] Prototype outcome per OS recorded under `## Comments`
- [ ] Fake-platform test: drag and Copy as file disabled for unmapped or missing paths
- [ ] Manual checklist: drag into an email client, a file manager and a text field
