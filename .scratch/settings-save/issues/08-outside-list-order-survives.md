# 08: A list change keeps an order set outside

**What to build:** When a config write that changes a list (Global exclusions, Remap rules and the other lists `config_patch.rs` handles by element) is planned again on a text another program wrote, the other program's order stays unless the User changed the order themself.

Today the patch of any list-changing write carries our whole order (`ListChange.target`), and `rebase_with` puts it back over the newly reported text. Example: the file has `[a, b]`, our add of `c` is on its way, and the watcher reports `[b, a]`. The write planned again is `[a, b, c]`; it should be `[b, a, c]`. For Remap rules the order decides which rule wins.

An edited element must keep its place (an edit is a removal and an addition at the same index), and a move the User made must still win.

Found while working on 07; older than settings-save.

Three rare cases in the same code, found in the review of 07 (`push_write`, `ConfigPatch::still_owed`):
- While the file is unreadable (invalid TOML), a change still owed is forgotten. Compare with the last text that parsed instead.
- A single value set outside can be overwritten when an older write is refused with it and the newer ones then fail: carry a `Set` only if the reported text holds a value our own owed changes had set.
- An owed removal of a table's last key can leave the empty `[table]` header: keep `RemoveIfEmpty` whenever the planned text lacks the table.

One more race, found by the random test after 02 was merged (seed 2448): a Database is added and removed again while older writes are unanswered; one of those is refused with a text that still has it, then the removal is reported written. The file is right, but the window shows the removed Database as saved.

**Blocked by:** 07

**Status:** ready-for-agent

- [ ] Core tests, for Global exclusions and Remap rules:
  - an add, a removal and an edit on their way keep an order set outside;
  - an edited rule keeps its place;
  - a move by the User still wins
- [ ] The random model (`tests/settings_window_model.rs`) reorders the Global exclusions outside and checks that no write undoes it (seeds 56, 105, 108, 167, 213 and 245 failed when this was tried)
- [ ] A named test for each of the three rare cases
- [ ] Seed 2448 passes, with a named test for its cause
- [ ] A sweep of seeds 1–20000 is clean
