# 07: Certificate pinning on first use

**What to build:** In the native HTTP client shared by CLI and GUI: publicly trusted certificates verify normally; for a new Server whose certificate fails verification, report the SHA-256 fingerprint; after confirmation the pin is stored with the Server entry and later connections accept only that certificate; a mismatch is a hard error carrying both fingerprints until an explicit "trust new certificate" (stories 32–35). The settings model renders confirmation and mismatch; `locate64 remote login` prompts on the terminal or takes `--fingerprint`.

**Blocked by:** 06; external prerequisite: `.scratch/server/issues/13` (self-signed TLS)

**Status:** ready-for-agent

- [ ] Against an in-process Server with a self-signed certificate: first connection asks, confirm pins, later connections succeed
- [ ] Replacing the Server's certificate produces the mismatch error; no requests are sent until re-trust
- [ ] `remote login --fingerprint` with a wrong value fails; with the right one pins
- [ ] A publicly trusted certificate needs no pin
