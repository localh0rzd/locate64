# 03: Server: Cloudflare Access as gate and sign-in

**What to build:** The three `LOCATE64_CLOUDFLARE_ACCESS_*` settings, the check of `Cf-Access-Jwt-Assertion` on every request of the tunnel port, and signing in the User it names. Share the key-set cache and RS256 verification with OIDC (`oidc.rs`, `jwt.rs`) instead of writing them twice; an Access token has no nonce. See spec "Cloudflare Access", stories 7, 8 and 9.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] Team without audience, or the reverse, is a start error; a team value with a path, port or `http://` is refused
- [ ] With it on, the tunnel port answers 403 `cloudflare_access_required` for a missing, repeated, expired, not yet valid or forged token, a wrong issuer or audience, and any algorithm but RS256, on static files, `server-info` and `healthz` too
- [ ] The normal port neither needs nor believes the header
- [ ] Keys rotate without a restart; tokens with unknown key ids cannot make the Server fetch without limit; without usable keys the tunnel port refuses and recovers by itself
- [ ] Identity follows the spec's order: bearer token, valid session, email, Guest. A stale session cookie does not block the email; without a User it is 401, not the Guest
- [ ] The Admin and disabled Users are never signed in by email; a token without `email` passes the gate and names nobody
- [ ] Auto-create works like the OIDC one and is off by default
- [ ] Unsafe requests signed in this way need the CSRF header
- [ ] `GET /api/v1/user` says how the User is signed in (session or Cloudflare Access)
- [ ] Audit records for sign-ins, created Users and refusals are there and throttled like those of the trusted header
- [ ] The variables are in `docs/environment.md`
