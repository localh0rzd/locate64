# 05: Tunnel status in the API and in Settings

**What to build:** `GET /api/v1/admin/tunnel` (Admin only) and a read-only Tunnel part in Settings, Server in the web app, next to the Public URL. See spec "Status", story 4.

**Blocked by:** 02

**Status:** ready-for-agent

- [ ] The endpoint gives the state, the last error, the next retry and whether Cloudflare Access is on; never the token; 403 for other Users and 401 for the Guest
- [ ] Settings shows each state in plain words, in English and German, and follows changes without a reload
- [ ] With the Tunnel off it says how to turn it on, with a pointer to the docs
- [ ] With the Tunnel on and no Public URL, Settings and the start-up log warn, since copied links would not work from outside
