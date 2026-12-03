# 06: GUI and CLI: add a Server as the Guest

**What to build:** The GUI renders ticket 04's "Continue as guest" in the Add Server dialog and Sign in for a guest Server in Settings → Servers, and searches a guest Server with no token. In the CLI, `locate64 remote login URL --guest` checks `server-info`, refuses with a clear message when guest access is off, and records the Server with `guest = true` and no token. `remote search` (and `--url URL` with no stored Server) searches as the Guest. When a guest Server answers 401, exit code 3 ("sign in again") applies. Certificate pinning on first use is unchanged. See spec stories 11 and 12.

**Blocked by:** 04

**Status:** done

- [x] `remote login --guest` writes a token-less Server and refuses when guest access is off
- [x] `remote search` against a guest-accessible test Server returns the Guest's Hits
- [x] A 401 from a guest Server exits 3
- [x] The GUI adds a Server as the Guest, searches it, and can later sign in to it

## Notes from ticket 04

- GUI host: map a 401 to `ServerSearchUnauthorized` (TODO in `crates/locate64-gui/src/server.rs`) and both 429 codes (`rate_limited`, `too_many_searches`) to `ServerSearchRateLimited`.
- Fill `Source::as_guest` from `ServerDef.guest`.
- The host calls for the guest rules endpoints, `server-info` and the guest switch are stubs marked `TODO(guest-access/06)` in `crates/locate64-gui/src/settings.rs`.
- No app sends `TrustCertificateConfirmed`, `CertificateUntrusted`, `CertificateChanged` or `ServerInfoRequested` yet, so the certificate prompt is unreachable. `TrustCertificateConfirmed` carries the URL and fingerprint the prompt displayed.
- When a sign-in is dropped because another pin was stored meanwhile, the token it was issued stays valid on the Server: the model has no command to discard it. The GUI has `SettingsHost::discard_token`.

## Comments

- **GUI and https.** The GUI has no certificate pinning today (settings-window/16 owns it). Its `reqwest` is built with `default-features = false` and only `blocking` and `json` (`crates/locate64-gui/Cargo.toml`), so there is no TLS at all: an `http://` Server works, an `https://` Server (pinned or system-trusted) cannot be added or searched from the GUI until that ticket lands. The CLI pins and handles https as before. The fourth box is ticked for `http://` Servers only.
- **`discard_token` is not done.** The token of a sign-in that was dropped because another pin was stored meanwhile still lives on the Server; discarding it needs a model command (see the note from ticket 04).
- **No GUI section for the guest switch and rules.** The host calls exist and are tested (`/api/v1/guest/rules`, `/guest/effective-rules`, `/admin/settings/guest-access`), but the spec puts the guest switch and rules in the web settings, so the GUI has no section for them.
- **Decisions.**
  - A Guest Server is a principal with `guest = true`, no token and an empty username. The GUI keeps its event stream (`/api/v1/events` takes the Viewer) but leaves guests out of Export sync, and ignores `synced` marks on a guest Server.
  - "Continue as guest" passes only the URL field's text to the model; the model withdraws the offer when the text is edited and skips a lookup of an unchanged URL. One trigger looks the URL up (leaving the field); Return only moves focus.
  - The model never offers "Continue as guest" for a URL already stored as a Guest or with an account.
  - Server lookups and connection tests run as spawned jobs, so they do not block the serial Settings worker.
  - CLI default Server: `remote sync` counts only Servers signed in to as a User (the only stored Guest Server gets "needs a User", exit 3, no request); `remote search` takes the only stored Server, else the only one signed in as a User, else an error. Certificate hints for a Guest Server say `login URL --guest`.
  - In `remote login --guest` only a 404 means "no server-info"; other statuses are reported as they are.
- **Hand check (2026-12-03), real GUI window against a local http Server.** "Continue as guest" appears for the URL, goes away when the URL is edited and comes back; the Server is stored with `guest = true` and no token; Test says "Connected as the Guest"; after a restart of the GUI the Guest finds and previews the allowed file and not the private one; the row's Sign in stores a token, and after a restart the User finds the private file. The CLI (`remote login --guest`, `remote search`, `remote sync`) behaves as decided above.
- **Known limit, as for every Server.** The search window reads Servers and tokens at start-up, so a Server added as the Guest appears after a restart, and one signed in to later is still searched as the Guest until then.
