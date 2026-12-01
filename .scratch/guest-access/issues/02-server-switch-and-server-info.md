# 02: Server: the Admin's guest-access switch and `GET /api/v1/server-info`

**What to build:** Store `guest_access` so the Admin can change it with `PUT /api/v1/admin/settings/guest-access` (`{ "enabled": bool }`; read back with GET, which includes `locked`). When `LOCATE64_GUEST_ACCESS` or the seed key is set, it wins on every start and the PUT answers 409 `locked`. Turning guest access off closes open guest SSE streams and streaming searches straight away, and later guest requests get 401. Add the public `GET /api/v1/server-info` → `{ name, version, guest_access, guest_has_access, sign_in_methods }`. `guest_has_access` is true when guest access is on and the Guest's Rule set reaches at least one Database. `name` comes from a new `LOCATE64_SERVER_NAME` and defaults to the request's host. Leave a comment on search-window/17 saying the Server-name input now has an endpoint. See spec stories 1, 2, 5 and 16.

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] The Admin can switch guest access on and off with no restart; other Users get 403
- [ ] With the env var set, GET reports `locked: true` and PUT answers 409 `locked`
- [ ] Switching off closes an open guest SSE stream and an open guest streaming search
- [ ] `server-info` works without credentials, and `guest_has_access` follows the switch and the Guest's rules
- [ ] `sign_in_methods` lists password, and also OIDC when it is configured
