# 07: Certificate pinning on first use

**What to build:** In the native HTTP client shared by CLI and GUI: publicly trusted certificates verify normally; for a new Server whose certificate fails verification, report the SHA-256 fingerprint; after confirmation the pin is stored with the Server entry and later connections accept only that certificate; a mismatch is a hard error carrying both fingerprints until an explicit "trust new certificate" (stories 32–35). The settings model renders confirmation and mismatch; `locate64 remote login` prompts on the terminal or takes `--fingerprint`.

**Blocked by:** 06; external prerequisite: `.scratch/server/issues/13` (self-signed TLS)

**Status:** done

- [x] Against an in-process Server with a self-signed certificate: first connection asks, confirm pins, later connections succeed
- [x] Replacing the Server's certificate produces the mismatch error; no requests are sent until re-trust
- [x] `remote login --fingerprint` with a wrong value fails; with the right one pins
- [x] A publicly trusted certificate needs no pin

## Comments

- Done at model level (`settings_window.rs`, tests in `settings_window_certificates.rs`) and CLI level (`remote login --fingerprint`, `server_client.rs`, `tests/remote.rs`). The GUI TLS transport and the rendering of the confirmation and mismatch are handed off to settings-window/16 (see its "Pass scope from settings-window/07").
