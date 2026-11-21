# 08: OIDC sign-in from native clients

**What to build:** "Sign in with SSO" opens the system browser with a loopback redirect, completes the Server's OIDC flow and mints an API token stored like a password sign-in (story 30).

**Blocked by:** 06; external prerequisite: `.scratch/server/issues/16` (OIDC native-client handoff)

**Status:** ready-for-agent

- [ ] Against a stub OIDC provider and the in-process Server, the flow ends with a stored token
- [x] Cancelling or timing out leaves no Server entry and shows a reason

## Comments

- Model pass done (`settings_window.rs`, tests in `crates/locate64-core/tests/settings_window_sso.rs`): `SsoSignInSubmitted { url }` sends `SsoSignIn { url, token_name, pin }`; the host answers like a password sign-in (`SignInSucceeded` carries the User; token stored and Server entry written as for a password sign-in; certificate handling shared). `SsoSignInCancelled` sends `CancelSsoSignIn { url }`. New `SignInFailure::{Cancelled, TimedOut, SsoUnavailable, SsoRefused}` map to `settings-servers-error-sso-*` messages (English in `locate64-gui/src/format.rs`); a failed, cancelled or timed-out flow leaves no Server entry, and late answers after a cancel are ignored. `ViewState.server_sign_in_sso_pending` tells an SSO wait from a password one. Second checkbox ticked.
- Still open (first checkbox): the host half, i.e. loopback listener, system browser, a real timeout, code exchange and an end-to-end test against the stub provider and the in-process Server. It waits for `.scratch/server/issues/16` (server/12 only gives a browser cookie session, nothing a loopback client can receive). The timeout is only tested for now by injecting `SignInFailed { TimedOut }`. The GUI host answers `SsoSignIn` with `SsoUnavailable` meanwhile; the host scope is described under server/16 and in the "Pass scope from settings-window/08" note of 16-slint-renders-settings.md (rendering only).
