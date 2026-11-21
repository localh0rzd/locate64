# 17: Admin: any User's API tokens and sessions, and one-time sign-in links

**What to build:** Admin-only endpoints so that an Admin can help a User who lost a device or is locked out (settings-window stories 53 and 54). Found missing while doing settings-window/13: server/03 only lets a User list and revoke their own API tokens (`GET /api/v1/tokens`, `DELETE /api/v1/tokens/{id}`), nothing lists sessions, and nothing issues a sign-in link, although the settings-window spec says the Admin endpoints already exist.

- `GET /api/v1/users/{name}/tokens` lists a User's API tokens (`id`, `name`, `created`; never values) and `DELETE /api/v1/users/{name}/tokens/{id}` revokes one.
- `GET /api/v1/users/{name}/sessions` lists a User's sessions (an id and the expiry; never the secret or its hash) and `DELETE /api/v1/users/{name}/sessions/{id}` ends one.
- `POST /api/v1/users/{name}/sign-in-link` returns a single-use, short-lived URL that signs that User in with a cookie session (and nothing else); it can be redeemed once and then only expires. Not available for the Admin account.
- All are Admin-only, unknown Users answer 404, every change is audited like the other User changes (actor, action, target; never a token, session secret or link value), and a link's value is shown only in the response that creates it.

**Blocked by:** 03

**Status:** done

- [x] A non-Admin gets 403 on each route; an unknown User gets 404
- [x] The token and session lists never show secrets; revoking a token makes a bearer request with it fail with 401, ending a session makes its cookie fail
- [x] A sign-in link works exactly once, expires after its TTL (driven by the clock), and cannot be created for the Admin
- [x] Each change emits one audit record without secrets

## Comments

- The sign-in link response field is `path` (it already includes the Server's base path, if any; clients join it with the Server's origin, scheme and authority, not with the full Server URL), not an absolute URL.
- Redemption redirects to `{base}/`, which has no web UI until search-window/17 serves it.
- Expired or spent links currently get a JSON 401; a friendly page is a follow-up for the web UI.
- Session ids are stable (migration 8 rebuilds `sessions` with an `AUTOINCREMENT` id), so an id is never reused.
