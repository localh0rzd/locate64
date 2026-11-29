# 19: Settings without a loadable config

**What to build:** Settings can be reached when the config is missing or broken, so a first run and a broken file can both be fixed from the GUI.

**Blocked by:** 02, 16

**Status:** done

Today `main.rs` builds the Settings `Environment` only when `Config::load` succeeds. Otherwise the main window shows the load error, the gear does nothing, and there is no way out except editing the file by hand.

- [x] **Missing config file** (first run): the GUI starts as with an empty config. There are no Databases or Servers, and the start panel shows. The gear opens Settings on an empty document, and Apply creates the file. `read_config_text` already reads a missing file as `""`.
- [x] **Config that parses as TOML but fails `Config::load` validation** (bad glob, overlapping Roots, …): the main window still shows the load error, and the gear opens Settings on the file's text so the user can fix it there. The Settings model accepts any parseable TOML, and Apply validates.
- [x] **Config that is not valid TOML, or cannot be read:** the main window shows the error with an "Open config file" button that opens the file in the OS editor (the same `DesktopPlatform::open` that `OpenInEditor` uses). The gear opens nothing and shows the existing "Cannot open Settings: …" notice instead of failing silently.
- [x] Whenever the config did not load, the message says that fixed changes take effect after restarting locate64.
- [x] Tests cover the paths/config split in `load` (missing file, validation error and syntax error as separate outcomes) at the seam the implementer picks, e.g. a pure `startup_config(path) -> StartupConfig` in the GUI lib.

English text is marked `TODO(fluent)`, like the rest of the GUI.

## Comments

- Done. `startup_config::startup_config(path)` sorts the config into Loaded, Missing (start with an empty config), Invalid (Settings opens on the text) or Unparseable (not TOML or unreadable). It uses `SettingsWindow::new` as the test, so well-formed TOML of the wrong shape (`databases = 5`) still opens in Settings. In `main.rs`, `load` returns `(Paths, StartupConfig)`. `install_settings` wires the gear in every case, and `show_unloaded` also starts the appearance host so the theme applies. The "Open config file" button in the main window's message shows only for Unparseable and calls `NativePlatform::open`.
- Checked in the running app. Not TOML: the error, the restart note and the button show, the button opens the file, and the gear shows "Cannot open Settings: …". Bad exclusion glob: Settings opens with the pattern flagged. Missing file in a missing directory: the start panel shows, and Apply in Settings creates the file.
- Left: in the not-loaded case `--link` / `locate64://` links are not handled, which is unchanged. A first-run user who applies Databases gets no restart hint, since Missing counts as loaded. A TOML parse error spans several lines and is centred, so its caret lines sit off the column they point at.
