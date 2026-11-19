# 07: Traefik, Caddy and nginx examples with streaming tests

**What to build:** `examples/traefik/compose.yaml` (labels, optional forward-auth middleware, trusted proxies set to the Traefik network), `examples/caddy/compose.yaml` + `Caddyfile` (`reverse_proxy`, `flush_interval -1`), and a documented nginx snippet. CI brings each up with a large fixture Database and the Streaming threshold forced to 0 (stories 25–27, 30).

**Blocked by:** 04; external prerequisite: `.scratch/server/issues/07`, `09` and `11`

**Status:** ready-for-agent

- [ ] Through each proxy, the first NDJSON batch arrives measurably before the trailer
- [ ] SSE events and keepalives arrive through each proxy
- [ ] Traefik forward-auth's trusted header is accepted; the same header sent straight to the container port is rejected
