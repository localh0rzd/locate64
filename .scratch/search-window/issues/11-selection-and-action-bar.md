# 11: Selection, Action bar and context-menu items

**What to build:** Selection events (single, Shift/Ctrl range, Ctrl+A) update the selection, and the status bar shows selection count and total size (each Hit at its own size; folders at their Folder size). While Hits are selected, the view state lists Action bar items, the same items the context menu shows: Open, Open folder, Copy path, Open with ▸ on native; Download and a `locate64://` link on web. File actions are enabled only when a Remap rule reaches a local path and, on native, the host confirms it exists (an existence-check command); disabled items carry a reason. Copy path is always enabled and copies remapped paths. Actions apply to all selected Hits.

**Blocked by:** 10

**Status:** done

- [x] Selection count and total size appear in the status bar
- [x] Action bar items depend on platform (native vs web)
- [x] File actions disabled with a reason when no Remap rule maps the Hit, or the local path doesn't exist (native)
- [x] Copy path always enabled and emits a clipboard command with remapped paths for every selected Hit
- [x] Download is disabled with a reason when the User lacks the `content` Permission
- [x] Context menu exposes the same items and enablement as the Action bar

## Comments

**Deviation (spec story 64):** the web Action bar also lists Copy path (Copy path, Download, `locate64://` link). The ticket names only Download and the link for web, but Copy path is "always enabled" and works on any platform. Web has no file actions (Open, Open folder, Open with) and no existence checks.
- Done at model level. Selection is keyed by `HitKey { source, published_path }` and pruned only once a search has settled (or a Source is unchecked), so it survives re-sorts, capped re-queries, paged refreshes and the Synced fallback. Events: `HitClicked` (Plain/Toggle/Range), `SelectAll`, `ContextMenuRequested`, `ActionInvoked`, `PathsChecked`.
- File actions need every selected Hit reachable (local, or matched by a Remap rule) and confirmed by the host: the model emits one `CheckPathsExist { paths }` batch when a search's results are adopted or the selection/Remap rules change; answers are `Exists | Missing | Unreachable`, accepted only for paths still requested; paths a batch leaves out become Unreachable. Caching with expiry is the host's job (desktop-integration/03).
- The GUI executes none of the new commands yet (desktop-integration/01) and renders nothing (search-window/16 pass 3).
