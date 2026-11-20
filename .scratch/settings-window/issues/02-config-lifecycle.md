# 02: Unapplied changes, external edits and opening the config file

**What to build:** Close with unapplied changes asks for confirmation; "config reloaded from disk" while dirty asks reload or overwrite, and while clean reloads silently; the host writes atomically (temp + rename); an "open config file in editor" command (stories 4–9).

**Blocked by:** 01

**Status:** done

- [x] Close while dirty produces a confirmation; confirming discards
- [x] External change while dirty offers reload/overwrite; while clean, the view updates
- [x] "Open config file" emits the editor command with the config path

## Comments

- Done at model level (`settings_window.rs`). `Platform.config_path`. Events: `CloseRequested` / `CloseConfirmed` / `CloseCancelled`, `ConfigReloaded { text }`, `ExternalChangeReload` / `ExternalChangeOverwrite`, `OpenConfigFileRequested`. Commands: `CloseWindow`, `OpenInEditor { path }`. View: `pending_close_confirmation`, `pending_external_change`, `external_config_error` (`settings-error-external-config-invalid` when the file on disk is not valid TOML), `open_config_enabled`. A clean reload keeps row ids of Databases that kept their name. A reload equal to the applied text or to any in-flight write's text is an echo of the model's own write and ignored. Overwrite keeps the edits for the next Apply; Apply while a change is pending counts as Overwrite. A reload drops the pre-Apply snapshots of in-flight writes (disk wins) but keeps `write_error`, so the Server sign-in retry survives. The atomic write (temp + rename) already existed in the GUI host (`atomic::write_atomic`).
- Host side not done, owned by settings-window/16: no config-file watcher sends `ConfigReloaded`; `on_close_requested` in `settings_app.rs` still hides the window instead of sending `CloseRequested`; `CloseWindow` and `OpenInEditor` are no-ops in `SettingsHost::execute`. Until then stories 5 and 7 do nothing in the running GUI. No `.ftl` entries yet.
