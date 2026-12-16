# 01: Signing out of a session from an OIDC sign-in also signs out at the provider

**What to build:** Today "Sign out" ends only the Server's cookie session. The provider (authentik) keeps its own session, so the next "Sign in" lands the User straight back in without asking, and on a shared browser anyone can. Do what Immich does: OIDC RP-Initiated Logout 1.0. After the Server ends the session, the browser goes to the provider's `end_session_endpoint`, which ends the provider session and (when registered) sends the browser back to the web UI.

- **Discovery:** read the optional `end_session_endpoint` from the discovery document in `fetch_discovery` (`crates/locate64-server/src/oidc.rs`). It must pass the same `provider_url` check as the other endpoints; a missing one is fine (no provider logout), an invalid one is ignored with a warning in the log, not a failed discovery.
- **Remember the ID token:** a browser OIDC sign-in (`start_session`) stores the raw ID token with the new session (store column, with a schema migration in the store's existing style), so the sign-out can send it as `id_token_hint`. Password sign-ins, API tokens and the native-client handoff store none. The ID token is a credential-like value: never logged, never in an audit record, dropped with the session (and by `purge_expired_sessions`).
- **Sign-out answer:** `DELETE /api/v1/session` keeps ending the session and clearing the cookie. When the session has an ID token, OIDC is on and the provider announces `end_session_endpoint`, it answers `200` with JSON `{"logout_url": "<end_session_endpoint>?id_token_hint=…&client_id=…&post_logout_redirect_uri=…"}` instead of `204`. Otherwise `204` exactly as today. A discovery failure at sign-out time is not an error: the local sign-out still succeeds with `204` (log it).
- **Post-logout redirect:** `<Public URL>/?signed-out` (base path included; when no Public URL is set, the address of the request, the same way the callback URL is formed). It is sent as `post_logout_redirect_uri`, so it must be registered at the provider; document that.
- **Setting:** `LOCATE64_OIDC_PROVIDER_LOGOUT` / seed key `oidc_provider_logout`, switch, default `true`. `false` keeps today's behaviour (only the Server's session ends). An empty value is unset. Start-up summary's OIDC line says whether provider logout is on.
- **Web UI:** `signOut` in `web/src/lib/host.ts`, after wiping the local data as now, navigates to `logout_url` when the answer has one (the same way the Cloudflare Access logout leaves the page, including the held "Continue to sign out" when local data could not be deleted). With a `204` nothing changes.
- **Coming back:** the web UI opened at `?signed-out` does not redirect to the provider by itself: it shows the sign-in card with the signed-out notice and the one "Sign in" button (as after a local sign-out today), and drops the parameter from the address.
- Audit: the sign-out record (if there is one today; otherwise as the existing sign-out is audited) is unchanged; it may add that the provider logout was offered. No token in it.
- Desktop app and native-client sessions: unchanged (out of scope).
- **Docs:** `docs/environment.md` (new row), `docs/deployment.md` OIDC section (provider logout, the post-logout URL to register, the setting), `docs/sso-authentik.md` (register `https://files.example.com/?signed-out` as a *Post Logout Redirect URI* — in authentik 2025.x+ the Redirect URIs list takes entries of type *Logout*; and that the provider's **Invalidation flow** decides whether authentik's own session ends: `default-invalidation-flow`, which has a User Logout stage, ends it; `default-provider-invalidation-flow` only shows a "logged out of the application" page), `crates/locate64-server/src/seed.rs` doc comment.

**Blocked by:** none

**Status:** done

- [x] Stub provider announcing `end_session_endpoint`: OIDC browser sign-in, then `DELETE /api/v1/session` → 200 with `logout_url` carrying `id_token_hint` (the token the stub issued), `client_id` and `post_logout_redirect_uri` = `<Public URL>/?signed-out` (base path honoured); the session is gone and the cookie cleared
- [x] Same with `LOCATE64_OIDC_PROVIDER_LOGOUT=false`, with a provider that announces no `end_session_endpoint`, and for a password sign-in → 204 as today
- [x] Discovery with an `http` (non-loopback) or malformed `end_session_endpoint` → sign-in still works, sign-out answers 204
- [x] Discovery unavailable at sign-out → 204, session still ended
- [x] The ID token never appears in the log or audit output of the sign-in and sign-out (test asserts on captured log/audit)
- [x] Expired sessions purged → their ID tokens are gone (store test)
- [x] Web: sign-out answer with `logout_url` → page navigates there after the local wipe; 204 → as today (web unit tests)
- [x] Web: `?signed-out` with OIDC on → no automatic redirect, the "Sign in" button and signed-out notice show, parameter dropped
- [x] Seed key and env variable both read; empty is unset; start-up summary mentions it
- [x] Docs updated as listed
