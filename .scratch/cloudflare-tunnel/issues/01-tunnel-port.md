# 01: Server: the tunnel port

**What to build:** `LOCATE64_TUNNEL_TOKEN` and `LOCATE64_TUNNEL_BIND` (with seed keys) and, when the token is set, a second plain-HTTP listener that serves the same app. Requests are marked by the listener they came in on. Nothing starts cloudflared yet. See spec "Settings" and "Tunnel port", stories 1 and 6.

**Blocked by:** none

**Status:** ready-for-agent

- [ ] Without a token there is no second listener; an empty token counts as unset
- [ ] With a token the web UI, API, NDJSON and SSE work on the tunnel port, under the same base path, while the normal port keeps its TLS
- [ ] A `tunnel_bind` that is not loopback is a start error that names the setting; a taken port is logged as an error and the Server keeps running
- [ ] On the tunnel port, rate limits and audit records use `CF-Connecting-IP`; with several values or a bad one they use the peer. `X-Forwarded-For` is ignored even when loopback is a trusted proxy
- [ ] The trusted auth header is ignored on the tunnel port even when loopback is a trusted proxy
- [ ] Cookies set on the tunnel port carry `Secure`
- [ ] The normal port ignores `CF-Connecting-IP`
- [ ] Responses with file names, Hits, previews, thumbnails or file bytes may not be stored by a shared cache (Cloudflare caches by file extension otherwise); checked by a test over those routes
- [ ] The token appears in no log line, at any level; the startup summary says set or unset
- [ ] Both listeners stop within the shutdown grace
- [ ] The variables are in `docs/environment.md`
