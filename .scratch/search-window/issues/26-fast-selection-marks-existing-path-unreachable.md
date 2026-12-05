# 26: Extending the selection quickly marks an existing path "cannot be reached"

**What to build:**
- Found in the Linux hand check of search-window/16 (2026-12-05). In the GUI, select one Hit and press Shift+Down twice in quick succession. Open, Open folder and Open with stay disabled. Their reason is `action-disabled-path-unreachable` for the last Hit ("… cannot be reached."), and the file does exist.
- Cause, in `locate64-core` `search_window.rs`:
  1. `refresh_existence(true)` calls `forget_missing_paths`, which keeps only `Answered(Exists)`. So a path whose check is still `Requested(k)` is dropped on every selection event, then asked again in a new batch `k+1` together with the newly selected path.
  2. The late answer to batch `k` arrives. The `PathsChecked` handler finds its batch from the first answered path that is `Requested`, and that path is now `Requested(k+1)`. So the handler takes `k+1` as the batch.
  3. The handler then marks every other path still `Requested(k+1)` as `Unreachable`. That includes the new path, whose real answer comes in batch `k+1` and is then ignored, because nothing is `Requested` any more.
- Fix it so that a late answer to an older batch never closes a newer one. For example, `forget_missing_paths` could keep `Requested` entries (only forget Missing and Unreachable answers), so a path is not asked again while its check is in flight. Or the batch could be carried in `CheckPathsExist` / `PathsChecked`. Decide which in the fix; the model must still ask again on the next selection event for paths whose answer was Missing or Unreachable (search-window/11).

**Blocked by:** none

**Status:** needs-triage

- [ ] Two selection events before the first check is answered: once both answers arrive, every existing selected path is `Exists` and file actions are enabled
- [ ] Missing and Unreachable answers are still asked again on the next selection event
- [ ] A core test reproduces the sequence above (select, extend, extend, answer batch 1, answer batch 2)

## Comments

- 2026-12-05, orchestrator: filed from the Linux hand check of search-window/16 (headless gnome-shell, Xwayland, a GUI debug build at `1904384`). The Action bar tooltip read "/tmp/locate64-hc/fx/big/d42/file-42424.txt cannot be reached." for a file that exists. The other two selected Hits were fine.
