# 10: OS theme and locale detection

**What to build:** `theme()` with live change notifications and `locale()` per OS, forwarded as inputs/events to the search-window and settings models (stories 37–38).

**Blocked by:** 01

**Status:** done

- [ ] Fake-platform test: a theme change event reaches the models
- [ ] German OS locale selects German when no override is set; unsupported locales fall back to English
- [ ] Manual checklist: switching OS dark mode updates the running GUI

## Comments

**Implemented:** `DesktopPlatform::watch_theme` (reads on its own thread, then reports changes; Linux via the freedesktop portal `org.freedesktop.appearance color-scheme` with `SettingChanged` subscribed before `Read`; Windows/macOS poll `reg`/`defaults` every 2 s as a stopgap, TODO for `RegNotifyChangeKeyValue`/`AppleInterfaceThemeChangedNotification`) and `native_locale()` (cached once; `LC_ALL`/`LC_MESSAGES`/`LANG` on Linux, `GetUserDefaultLocaleName` on Windows, `defaults` on macOS). The settings model gets `OsColorSchemeChanged` and emits `ColorSchemeChanged`; the search-window model gets `Platform.language` from the `[appearance] language` override else the OS locale (core `language_from_text`). The search-window model has no theme input, so the main window's scheme is GUI glue (`appearance_app.rs`, one store resolved with core `Theme::resolve`, also following config-file edits via `config_watch`). Slint colours moved to a `Pal` global with light and dark palettes; `Palette.color-scheme` follows it.

**Not verified:** the manual checklist (switching OS dark mode updates the running GUI) has not been run; the Windows/macOS backends are not compiled or run here (only their output parsers are tested); the dark palette has had no visual review. Still open elsewhere: no theme picker in the Slint UI, and re-localising open windows after a language change (settings-window/16).
