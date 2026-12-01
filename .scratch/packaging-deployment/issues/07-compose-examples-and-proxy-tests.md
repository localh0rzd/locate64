# 07: Traefik, Caddy and nginx examples with streaming tests

**What to build:** `examples/traefik/compose.yaml` (labels, optional forward-auth middleware, trusted proxies set to the Traefik network), `examples/caddy/compose.yaml` + `Caddyfile` (`reverse_proxy`, `flush_interval -1`), and a documented nginx snippet. CI brings each up with a large fixture Database and the Streaming threshold forced to 0 (stories 25–27, 30).

**Blocked by:** 04; external prerequisite: `.scratch/server/issues/07`, `09` and `11`

**Status:** done

- [x] Through each proxy, the first NDJSON batch arrives measurably before the trailer
- [x] SSE events and keepalives arrive through each proxy
- [x] Traefik forward-auth's trusted header is accepted; the same header sent straight to the container port is rejected

## Comments

- TODO (from server/11, header auth): the proxy must always set or clear the trusted header (`LOCATE64_TRUSTED_HEADER`) on every route; otherwise a client-supplied header passes through and impersonates any User, including the Admin. When header auth is on, narrow `LOCATE64_TRUSTED_PROXIES` to the proxy's own network: the image default `172.16.0.0/12` covers every Docker bridge and the docker-proxy gateway, so clients of a published port look trusted and can forge the header and `X-Forwarded-For`. Never publish the container port directly while header auth is on. The header value `admin` maps to the Admin, and names match case-sensitively. An empty `LOCATE64_TRUSTED_PROXIES` variable counts as unset, so the seed file decides (with no file key, nobody is trusted); a whitespace-only variable or `trusted_proxies = ""` trusts nobody. In Docker the image default `172.16.0.0/12` overrides a seed-file key, so narrow the list with the variable, not the file.
- TODO (from server/11): add a proxy test that a client-supplied trusted header is overwritten (or cleared) by each proxy, so the Server only ever sees the proxy's value.
- Done (2026-12-01): `examples/{traefik,caddy,nginx}` and `scripts/proxy-tests.sh`, run in the CI `docker` job against `locate64:smoke`. Each example pins `LOCATE64_TRUSTED_PROXIES` to the proxy's own /32 and sets or clears `Remote-User` on every route; the script checks NDJSON first-batch-before-trailer (with a direct-to-container baseline), SSE keepalives and Update events, and that a forged header is cleared or overwritten (Traefik also with a forward-auth answer that names nobody). A negative control (nginx without the header clear) fails the script. The commented Caddy `forward_auth` and nginx `auth_request` variants are untested.
