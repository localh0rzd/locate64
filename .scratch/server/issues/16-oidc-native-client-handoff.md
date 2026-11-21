# 16: OIDC sign-in handoff to native clients (loopback redirect, API token)

**What to build:** Let a native client (the desktop GUI, later `locate64 remote login --sso`) finish the server/12 OIDC flow and receive an API token instead of a browser cookie session (settings-window spec line 132: "OIDC uses the system browser with a loopback redirect, then mints an API token"). Found missing while doing settings-window/08: server/12 only accepts a local `return` path and ends in a `SameSite=Strict` cookie session, so nothing reaches a client outside the browser.

- `GET /api/v1/oidc/login` also accepts `loopback=http://127.0.0.1:<port>/<path>` (or `[::1]`), validated as plain `http` to a loopback IP literal (no `localhost` name, no userinfo, length-capped), not combinable with `return`, plus a client PKCE `code_challenge` (S256), separate from the verifier the Server uses with the provider, and the client's `state`.
- On a successful callback the Server creates no cookie session; it redirects the browser to the loopback URL with a single-use, short-lived handoff `code` and the client's `state`. On failure it redirects there with `error=<code>` (`oidc_denied`, `oidc_user_not_allowed`, `oidc_token_invalid`, …).
- New `POST /api/v1/oidc/token { code, code_verifier, token_name }` redeems the code exactly once, only with the matching verifier, and mints an API token for the mapped User through the same path as the existing token endpoint, with the same audit records (`Actor::Oidc`); answers `{ username, token_id, token }`.
- All server/12 rules apply unchanged: state/nonce/binder cookie, Admin refusal, auto-create, Access rules.

**Blocked by:** 12

**Status:** done

- [x] Against the stub provider in `crates/locate64-server/tests/oidc.rs`, a fake browser following redirects to a test loopback listener gets a code; redeeming it returns an API token that works on a search route
- [x] A non-loopback, `https`, `localhost`-named or malformed `loopback` is refused with 400 before any redirect to the provider
- [x] A code is single-use, expires after a short TTL, and is refused with a wrong or missing `code_verifier`
- [x] Provider refusal, an unknown or disabled User and the `admin` mapping each redirect to the loopback URL with a distinct `error`, and no token is minted
- [x] An abandoned flow leaves no token and no session; server/12's pending-store limits still apply
- [x] Without OIDC configured, both routes answer 404 (the client maps this to `SsoUnavailable`)

## Comments

- Checkbox 4's "distinct error" is per failure class: unknown, disabled and `admin` share server/12's `oidc_user_not_allowed`; the provider refusal is `oidc_denied` and a bad ID token `oidc_token_invalid`.
- A plain browser login that carries `state` or `code_challenge` without `loopback` now gets a 400.
- The new error code is `invalid_grant` (unknown, spent, expired or mismatched code, or a User disabled since the callback).
- Any 127/8 address (and `[::1]`) is accepted as the loopback; an explicit non-default port is required.
