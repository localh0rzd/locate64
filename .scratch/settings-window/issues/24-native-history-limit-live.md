# 24: Native History limit applies without a restart

**What to build:** When the desktop Settings window writes a new `[history] limit`, the GUI sends `SearchWindowEvent::HistoryLimitChanged(limit)` to the running search window, and the native host honours `StoreHistory { entries }` so the History file is cut at once when the limit is lowered (story 48).

**Blocked by:** settings-window/17 pass A (adds `Platform.history_limit`, `HistoryLimitChanged` and `StoreHistory`)

**Status:** done

- [x] Changing the limit in desktop Settings changes the search window's History without a restart
- [x] A lowered limit cuts the History file right away, not only on the next append

## Comments

- 2026-11-30, from the settings-window/17 pass A review: natively the configured limit is read only at startup (`locate64-gui` `main.rs`, `history_limit_from_text`), and the GUI ignores `StoreHistory`. Not a regression: before pass A the native limit was ignored entirely. Not part of the MVP.

- 2026-12-04, orchestrator: done. The core settings model emits `SettingsWindowCommand::HistoryLimitChanged { limit }` after `ConfigWritten` for a write that changed `[history] limit` (nothing on a failed write or an unchanged limit); the GUI forwards it through `Environment::history_limit_changed` as `SearchWindowEvent::HistoryLimitChanged`. The native host now stores History only from `StoreHistory` (like the web; `AppendHistory` is ignored), and `HistoryFile::store` writes the model's list exactly, skipping multi-line entries, so a lowered limit cuts the file at once and a raised one sticks after restart. The startup-limit plumbing in `Storage`/`HistoryFile` is gone. Not covered by an automated test: the Settings-to-search-window closure in `main.rs` (same shape as `history_cleared`); not checked by eye.
