# 24: Native History limit applies without a restart

**What to build:** When the desktop Settings window writes a new `[history] limit`, the GUI sends `SearchWindowEvent::HistoryLimitChanged(limit)` to the running search window, and the native host honours `StoreHistory { entries }` so the History file is cut at once when the limit is lowered (story 48).

**Blocked by:** settings-window/17 pass A (adds `Platform.history_limit`, `HistoryLimitChanged` and `StoreHistory`)

**Status:** needs-triage

- [ ] Changing the limit in desktop Settings changes the search window's History without a restart
- [ ] A lowered limit cuts the History file right away, not only on the next append

## Comments

- 2026-11-30, from the settings-window/17 pass A review: natively the configured limit is read only at startup (`locate64-gui` `main.rs`, `history_limit_from_text`), and the GUI ignores `StoreHistory`. Not a regression: before pass A the native limit was ignored entirely. Not part of the MVP.
