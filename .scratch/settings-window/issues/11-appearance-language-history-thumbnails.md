# 11: Appearance, language, History and thumbnail settings

**What to build:** Theme (follow OS / light / dark) and language (English, German; default from OS/browser) under `[appearance]`; History limit and Clear History under `[history]`; native thumbnail settings (slow-link toggle, per-mount size limit) using the content-access keys; Ctrl+, / Cmd+, opens Settings and every field is keyboard-reachable (stories 46–49, 64).

**Blocked by:** 01

**Status:** done

- [x] Changes write the expected keys and emit theme/language-changed events
- [x] Clear History emits the clear command after confirmation
- [x] Keyboard shortcut maps with Cmd on macOS

## Comments

- Model in `crates/locate64-core/src/settings_window/preferences.rs`, tests in `tests/settings_window_preferences.rs`.
- Decided (user, 2026-11-21): these preferences are saved the moment they change, like Remap rules; Apply and Cancel do not cover them. `ThemeChanged` / `LanguageChanged` are emitted whenever the effective value changes (also after a config reload).
- Keys: `[appearance]` `theme` (`system|light|dark`) and `language` (`en|de`; no key follows the OS/browser, `LanguageChosen(None)` removes it); `[history]` `limit` (0..=1000, default 100); `[thumbnails]` `slow_link`, `network_limit_mb` (1..=10000, default 16) and `[thumbnails.mount_limit_mb]` (`"<mount path>" = MB`). The thumbnail key names were chosen here; the content-access spec only names the settings.
- Number fields validate while typed (`HistoryLimitEdited`, `ThumbnailNetworkLimitEdited`) and write on `...Committed` (Enter or blur); an invalid text is put back on commit. Unchanged values write nothing. Clear History needs `HistoryClearRequested` then `HistoryClearConfirmed` to emit `ClearHistory`.
- `opens_settings(key, modifiers, macos)` is the Ctrl+, / Cmd+, mapping, sharing `search_window::command_modifier` with the search window.
- Deferred: wiring `opens_settings` into the search window (needs an open-Settings command there); Tab/arrow reachability (rendering, settings-window/16); a history-limit event to the search window (its `HISTORY_LIMIT` is still fixed) and host execution of `ClearHistory`; web storage for Appearance and History (settings-window/12); `LC_ALL`/`LC_MESSAGES`/`LANGUAGE` for the OS language (the host reads `$LANG` only); core `Config` validation of the new keys (read leniently in the model).
- Tests were written alongside the model rather than strictly red-first.
