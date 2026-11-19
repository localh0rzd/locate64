# 11: Selection, Action bar and context-menu items

**What to build:** Selection events (single, Shift/Ctrl range, Ctrl+A) update the selection, and the status bar shows selection count and total size (each Hit at its own size; folders at their Folder size). While Hits are selected, the view state lists Action bar items, the same items the context menu shows: Open, Open folder, Copy path, Open with ▸ on native; Download and a `locate64://` link on web. File actions are enabled only when a Remap rule reaches a local path and, on native, the host confirms it exists (an existence-check command); disabled items carry a reason. Copy path is always enabled and copies remapped paths. Actions apply to all selected Hits.

**Blocked by:** 10

**Status:** ready-for-agent

- [ ] Selection count and total size appear in the status bar
- [ ] Action bar items depend on platform (native vs web)
- [ ] File actions disabled with a reason when no Remap rule maps the Hit, or the local path doesn't exist (native)
- [ ] Copy path always enabled and emits a clipboard command with remapped paths for every selected Hit
- [ ] Download is disabled with a reason when the User lacks the `content` Permission
- [ ] Context menu exposes the same items and enablement as the Action bar
