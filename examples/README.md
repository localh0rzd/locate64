# Reverse proxy examples

Compose files that put locate64 behind Traefik, Caddy or nginx, and a hardened
systemd unit for bare metal (`systemd/locate64-server.service`). The settings,
warnings and install steps are explained in
[docs/deployment.md](../docs/deployment.md).

The compose files put locate64 behind Traefik, Caddy or nginx. Each one is
tested by `scripts/proxy-tests.sh` (see below), so they do what they say.

| Proxy | Files | Header auth |
|---|---|---|
| Traefik | `traefik/compose.yaml`, `traefik/auth-stub.conf` | forward-auth middleware, on by default |
| Caddy | `caddy/compose.yaml`, `caddy/Caddyfile` | on in the Server; Caddy clears the header until you enable the `forward_auth` block |
| nginx | `nginx/compose.yaml`, `nginx/locate64.conf` | on in the Server; nginx clears the header until you enable the `auth_request` block |

`cloudflare-tunnel/compose.yaml` is not a proxy: it reaches the Server from
outside through a Cloudflare Tunnel, with no published port (see
[Reach it from outside with a Cloudflare Tunnel](../docs/deployment.md#reach-it-from-outside-with-a-cloudflare-tunnel)).
Set `LOCATE64_TUNNEL_TOKEN` and `LOCATE64_PUBLIC_URL` as well as the password.
It is not covered by `scripts/proxy-tests.sh`.

Run one with `docker compose -f examples/<proxy>/compose.yaml up -d`. Set
`LOCATE64_IMAGE` to the image to run, `LOCATE64_PROXY_PORT` for the port the
proxy publishes (default 8080), and `LOCATE64_ADMIN_PASSWORD`. Mount your
Roots read-only under `/data/...` on the `locate64` service and define the
Databases as in the main documentation.

## What every proxy must do

- **Stream, do not buffer.** Search results (`application/x-ndjson`) and
  event streams (`text/event-stream`) must reach the client as the Server
  sends them. The Server marks both with `X-Accel-Buffering: no`; the examples
  also turn buffering off explicitly (`flush_interval -1` in Caddy,
  `proxy_buffering off` in nginx, Traefik flushes streaming responses on its
  own) and do not time streams out early.
- **Set or clear the trusted header on every route.** With header auth on
  (`LOCATE64_TRUSTED_HEADER=Remote-User`) the Server believes that header
  from a trusted proxy. If the proxy lets a client-supplied `Remote-User`
  through on any route, the client is any User, including the Admin (the
  value `admin`). The examples either overwrite the header with the
  forward-auth answer (Traefik; Caddy and nginx when their forward-auth block
  is on) or delete it (Caddy `header_up -Remote-User`, nginx
  `proxy_set_header Remote-User ""`). When you add a route or a `location`,
  repeat that line there.
- **Trust only the proxy.** `LOCATE64_TRUSTED_PROXIES` is the proxy's own
  address, which the compose file pins (`172.28.<n>.2`). The image default
  `172.16.0.0/12` covers every Docker bridge, including the gateway that
  clients of a published port appear to come from, so with it a client could
  forge the header. Never publish the Server's port (`26464`) while header
  auth is on. An empty `LOCATE64_TRUSTED_PROXIES` counts as unset; a
  whitespace-only value trusts nobody.
- The subnets (`172.28.10.0/24`, `.11`, `.12`) and the proxy's address are
  fixed. If one overlaps a network on your host, change the subnet, the
  proxy's `ipv4_address` and `LOCATE64_TRUSTED_PROXIES` together.
- The Traefik example's `auth` service is a stub that names everyone "demo".
  That User does not exist unless `LOCATE64_TRUSTED_HEADER_AUTO_CREATE` is
  on, so the example refuses everybody until you wire in a real identity
  provider.
- Terminate TLS at the proxy (the image runs with `LOCATE64_TLS=off`).

## The tests

`scripts/proxy-tests.sh IMAGE [traefik|caddy|nginx ...]` brings each example
up with a large generated fixture Database, the Streaming threshold at 0 and a
1-second keepalive, then checks through the proxy that:

- the first NDJSON batch of a search arrives well before its trailer (the
  Server is slowed with `docker update --cpus`, the baseline straight to the
  container must show the same gap);
- SSE events and keepalives arrive as they are sent;
- a client-supplied `Remote-User` is overwritten (Traefik) or cleared (Caddy,
  nginx) on `/api/v1/user`, `/api/v1/admin/metrics`, `/api/v1/search` and `/api/v1/events`, so the
  Server never sees it;
- the Traefik forward-auth header is accepted, and the same header sent
  straight to the container port is refused.

CI runs it in the `docker` job, after the smoke test, against the same image.
