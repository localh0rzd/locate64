# 09: Protocol registration, single instance and link handling in the GUI

**What to build:** Per-user registration and unregistration (registry `HKCU\Software\Classes\locate64`, `CFBundleURLTypes` + `kAEGetURL`, `.desktop` with `x-scheme-handler/locate64` via `xdg-mime`), callable as `locate64-gui --register-protocol|--unregister-protocol` and from Settings. Single instance: per-user lock and local IPC (named pipe / Unix socket; Apple Event on macOS); a second launch forwards its link and exits. The GUI applies the link decision: reveal, confirmation dialog with the full path for open, or Settings at Remap rules with the prefix prefilled (stories 29–34).

**Blocked by:** 01, 03, 08

**Status:** ready-for-agent

- [ ] CI smoke test per OS: registration writes the expected per-user entry in a sandboxed profile; unregistration removes it
- [ ] CI test with two processes: the second forwards the link and exits
- [ ] Fake-platform test: each decision leads to the right platform call or dialog
