# 06: GUI and CLI: add a Server as the Guest

**What to build:** The GUI renders ticket 04's "Continue as guest" in the Add Server dialog and Sign in for a guest Server in Settings → Servers, and searches a guest Server with no token. In the CLI, `locate64 remote login URL --guest` checks `server-info`, refuses with a clear message when guest access is off, and records the Server with `guest = true` and no token. `remote search` (and `--url URL` with no stored Server) searches as the Guest. When a guest Server answers 401, exit code 3 ("sign in again") applies. Certificate pinning on first use is unchanged. See spec stories 11 and 12.

**Blocked by:** 04

**Status:** ready-for-agent

- [ ] `remote login --guest` writes a token-less Server and refuses when guest access is off
- [ ] `remote search` against a guest-accessible test Server returns the Guest's Hits
- [ ] A 401 from a guest Server exits 3
- [ ] The GUI adds a Server as the Guest, searches it, and can later sign in to it

## Notes from ticket 04

- GUI host: map a 401 to `ServerSearchUnauthorized` (TODO in `crates/locate64-gui/src/server.rs`) and both 429 codes (`rate_limited`, `too_many_searches`) to `ServerSearchRateLimited`.
- Fill `Source::as_guest` from `ServerDef.guest`.
- The host calls for the guest rules endpoints, `server-info` and the guest switch are stubs marked `TODO(guest-access/06)` in `crates/locate64-gui/src/settings.rs`.
- No app sends `TrustCertificateConfirmed`, `CertificateUntrusted`, `CertificateChanged` or `ServerInfoRequested` yet, so the certificate prompt is unreachable. `TrustCertificateConfirmed` carries the URL and fingerprint the prompt displayed.
- When a sign-in is dropped because another pin was stored meanwhile, the token it was issued stays valid on the Server: the model has no command to discard it. The GUI has `SettingsHost::discard_token`.
