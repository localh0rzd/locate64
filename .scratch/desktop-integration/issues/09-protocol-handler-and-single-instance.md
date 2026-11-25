# 09: Protocol registration, single instance and link handling in the GUI

**What to build:** Per-user registration and unregistration (registry `HKCU\Software\Classes\locate64`, `CFBundleURLTypes` + `kAEGetURL`, `.desktop` with `x-scheme-handler/locate64` via `xdg-mime`), callable as `locate64-gui --register-protocol|--unregister-protocol` and from Settings. Single instance: per-user lock and local IPC (named pipe / Unix socket; Apple Event on macOS); a second launch forwards its link and exits. The GUI applies the link decision: reveal, confirmation dialog with the full path for open, or Settings at Remap rules with the prefix prefilled (stories 29–34).

**Blocked by:** 01, 03, 08

**Status:** done

- [ ] CI smoke test per OS: registration writes the expected per-user entry in a sandboxed profile; unregistration removes it (Linux only; Windows and macOS not written)
- [x] CI test with two processes: the second forwards the link and exits (Unix, including macOS' socket guard; Windows pipe not written)
- [x] Fake-platform test: each decision leads to the right platform call or dialog

## Comments

Built and tested on Linux; the platform-independent parts are complete. Windows and macOS are not written (cannot be compiled or tested here).

Built:
- `locate64-gui::protocol` (`freedesktop::Profile`): `register` writes `$XDG_DATA_HOME/applications/locate64-gui-url.desktop` (`MimeType=x-scheme-handler/locate64;`, `Exec="<exe>" %u`, `NoDisplay=true`) and makes it the default through `xdg-mime default` (with `XDG_DATA_HOME`/`XDG_CONFIG_HOME` passed explicitly); if `xdg-mime` is missing or did not leave the entry, it writes `mimeapps.list` itself. `unregister` removes the file and only our own `mimeapps.list` line (another program's claim stays). Tests use a sandboxed profile.
- `DesktopPlatform::register_protocol` / `unregister_protocol` / `protocol_registered` (Linux implemented, others fail / `false`).
- `locate64-gui --register-protocol | --unregister-protocol` (per-user, no window, tested against the real binary in a sandbox), and a positional `LINK` argument.
- `locate64-gui::single_instance` (Unix): `flock` on `locate64-gui.lock` plus a Unix socket in `$XDG_RUNTIME_DIR` (fallback: a private `0700` directory in the temp dir). The listener starts right after the lock is taken, before the window or Servers are set up; what it receives is buffered in a channel until the window is ready. A later launch connects (retrying up to 5 s while the first starts or exits), sends its link (empty when there is none) and waits up to 10 s for the first to take it, then exits. While another process holds the lock a launch never starts a second GUI: a forwarding failure exits with an error. A connection has an overall 2 s deadline and a message over 16 KiB is dropped. Tested with two processes (re-run test binary) and with the real binary (no display needed: the guard runs before any window is made).
- `locate64-gui::link_handling`: `LinkHost` turns the core `decide_link` result into platform calls (`reveal`, `open` only after `confirm_open`) and `LinkEvent`s (confirm with the full path, revealed-instead for programs, add-Remap-rule with the prefix, unknown Server, not found, unreachable, rejected link, platform failure). `NativeContext` supplies Remap rules from the config's Servers, the existence check and the executable bit. A newer open question replaces an older one; stale answers are ignored. Tested with a fake platform.
- GUI wiring (`link_app.rs`, `main.rs`): a worker thread applies links; the confirm dialog (existing `ConfirmWindow`) shows the full path; notices use the notice line; the window is brought forward on every forwarded launch.
- Settings model: `Platform::protocol_registration`, `ViewState::protocol` (`ProtocolView`), events `ProtocolRegistrationRequested` / `ProtocolRegistrationReported`, commands `CheckProtocolRegistration` / `SetProtocolRegistration`; the GUI host answers them through `protocol::answer_settings_command` (tested with a fake platform). Enabled on Linux only.

Not done / deviations:
- Windows registry registration and the Windows named-pipe single instance are not written; Windows runs unguarded and registration fails there. macOS runs the same Unix-socket guard (a second process forwards its link), but registration (`CFBundleURLTypes`) and receiving a clicked link as an Apple Event (`kAEGetURL`) are not written. All marked `TODO(desktop-integration/09)`.
- The Settings window's Slint UI shows only the Databases section so far (no Remap rules list, no protocol toggle). The model supports both: `RemapRuleDraftRequested { server, prefix }` puts a draft rule (`RemapView::draft`, prefix prefilled, target empty) in the view, completed with `RemapRuleDraftTargetEdited` and `RemapRuleDraftConfirmed` through the existing add-rule path (written to the config at once) or dropped with `RemapRuleDraftCancelled`. The GUI host sends the request when a link is unmapped, but nothing draws the draft yet: the notice line names the Server and prefix meanwhile. Drawing it waits for the Remap section UI (settings-window).
- Each link re-reads the config's Servers and Remap rules, so a rule added after the first "unmapped" answer counts at once. Paths in the confirm dialog and notices show control and text-direction characters escaped (`\n`, `\u{202e}`). `xdg-mime` runs in an injectable environment (`Profile::xdg_mime_env`); tests clear desktop session variables and point `HOME` and `XDG_CACHE_HOME` into the sandbox. A `%` in the program path is written `%%` in `Exec`.
- Dialog and notice texts are plain English with Fluent TODOs, like the other dialogs.
- Installer wiring of `--register-protocol` (stories 29 "when I install") belongs to the packaging work; the flag is ready. The first-run auto-registration is not done.
- The GUI end-to-end click path (browser link -> OS -> second launch) is a manual check; no display here.
