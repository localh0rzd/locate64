# 01: Web sign-in goes to the OIDC provider when OIDC is on

**What to build:** With OIDC configured, the web UI's sign-in sends the browser straight to the provider instead of showing the password form, the way Immich's "auto launch" does. Today the web UI only ever shows the password form, and OIDC works only by typing `<Public URL>/api/v1/oidc/login` by hand. The desktop app already has its own "Sign in with SSO" and is unchanged.

- The web UI reads `server-info.sign_in_methods` (already served; contains `"oidc"` when OIDC is on). `fetchServerInfo` in `web/src/lib/http.ts` exposes it.
- Wherever the web UI would show the sign-in page (no session at start, a Guest asking to sign in, a Hit link that needs a User, "sign in as another User"), and OIDC is on, it navigates to `<base>/api/v1/oidc/login?return=<current path + query + hash>` instead, so signing in lands back where the User was (a Hit link included). `return` must be a local path; check what `login` accepts in `crates/locate64-server/src/oidc.rs` and keep within it.
- **Admin escape hatch:** the Admin cannot sign in through OIDC, so the address `<base>/?sign-in=password` (like Immich's `?autoLaunch=0`) shows the password form as today, OIDC or not. Nothing in the UI links to it.
- **Setup first:** while `setup_required` is true, the setup page shows as today; no redirect.
- **No loop after sign-out:** after the User signs out, the web UI does not redirect on its own (the provider would sign them straight back in). It shows the sign-in card with the signed-out notice and one "Sign in" button that starts the redirect; no username/password fields. Same after a failed OIDC sign-in (next point).
- **Failure lands in the web UI:** a browser (non-native) callback that fails today answers a JSON error. Instead it redirects to `<base>/?sign-in-error=<code>` (`oidc_denied`, `oidc_user_not_allowed`, `oidc_token_invalid`, provider down, …; the existing codes) with the same audit record and log line as now. The web UI shows a short localized message for it on the sign-in card with the "Sign in" button, and drops the parameter from the address. A callback whose `state` is missing, unknown or spent may also redirect there (no return path is known for it); if that is not simple, it keeps its current answer.
- Without OIDC everything is as today.
- New strings go into the web UI's message catalog in every language it has.

**Blocked by:** none

**Status:** done

- [x] With OIDC on, opening the web UI signed out navigates to `/api/v1/oidc/login` with a `return` of the current location (web unit test on the routing decision, with server-info stubbed)
- [x] A Hit link opened signed out returns to that Hit after the OIDC sign-in (`return` carries it)
- [x] `?sign-in=password` shows the password form with OIDC on
- [x] `setup_required` shows the setup page, no redirect
- [x] After sign-out and after `?sign-in-error=...` there is no automatic redirect; the card shows the "Sign in" button (and the error message), which starts the redirect
- [x] Without OIDC the sign-in page is the password form as before (existing tests still pass)
- [x] Server: a failed browser callback redirects to `<base>/?sign-in-error=<code>` (base path honoured), audit and log unchanged; native-client failures still go to the loopback URL (tests in `crates/locate64-server/tests/oidc.rs`)
- [x] `docs/deployment.md` OIDC section says the web UI redirects to the provider, names `?sign-in=password` for the Admin, and the failure redirect

## Comments
- Added in review: a sessionStorage loop guard (no second automatic redirect within 60 s of starting a login; shows `ui-sso-session-lost` instead, e.g. when the session cookie does not stick), a notice in the Guest view for `?sign-in-error`, and browser failures of `GET /api/v1/oidc/login` before the provider (discovery failure, `too_many_logins`) redirect to `<base>/?sign-in-error=<code>` too. Callbacks with a missing, unknown or spent `state` keep their JSON answer.
