# 03: Sessions, API tokens, sign-out, rate limiting and CSRF

**What to build:** Built-in authentication (stories 17–22, 27, 75). Sign-in issues an `HttpOnly`, `SameSite=Strict` session cookie (`Secure` under TLS); sign-out ends it. Users can create, name, list and revoke API tokens (stored hashed) used as bearer tokens. Passwords use argon2id. Failed sign-ins are rate-limited per username and per address, using an injectable clock. Mutating cookie-authenticated requests must carry the required custom header; bearer requests don't.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Cookie session works for search; after sign-out it's rejected
- [ ] A created token works as a bearer; a revoked one gets 401; the token list never shows token values after creation
- [ ] Repeated failed sign-ins get rate-limited and recover after the window (driven by the clock)
- [ ] A cookie-authenticated mutation without the CSRF header is rejected; with it, it succeeds; bearer mutations don't need it
- [ ] The current-User endpoint returns the signed-in User
