# Deployment examples

From the repository root, build the image, set the required variables, then run:

```sh
docker compose -f examples/caddy/compose.yaml up -d
```

| Example | Files | Authentication |
|---|---|---|
| [Traefik](traefik/compose.yaml) | `traefik/auth-stub.conf` | Demo forward-auth middleware; replace with your provider |
| [Caddy](caddy/compose.yaml) | `caddy/Caddyfile` | Clears trusted header until `forward_auth` is enabled |
| [nginx](nginx/compose.yaml) | `nginx/locate64.conf` | Clears trusted header until `auth_request` is enabled |
| [Cloudflare Tunnel](cloudflare-tunnel/compose.yaml) | Compose | No published port; optional Cloudflare Access |
| [Linux service](systemd/locate64-server.service) | systemd unit | Native HTTPS, configured by the seed file |

Set `LOCATE64_IMAGE` (default `locate64:latest`), `LOCATE64_PROXY_PORT`
(default 8080) and `LOCATE64_ADMIN_PASSWORD`. For the Tunnel, also set
`LOCATE64_TUNNEL_TOKEN` and `LOCATE64_PUBLIC_URL`. Add read-only Root mounts
and Database settings to the `locate64` service. Keep `/config` persistent.
See [deployment](../docs/deployment.md) for all setup steps and
[environment variables](../docs/environment.md) for defaults.

## Reverse proxy requirements

- Terminate HTTPS at the proxy. Forward client IP and scheme, and preserve the
  configured base path. Disable buffering for NDJSON and SSE (`flush_interval
  -1` in Caddy, `proxy_buffering off` in nginx).
- Overwrite or remove the trusted auth header on every route. The examples
  pin `LOCATE64_TRUSTED_PROXIES` to each proxy's IP. Keep the subnet, IP and
  trusted-proxy setting consistent if changing the network.
- Publish only the proxy's port when header authentication is enabled. The
  Traefik stub identifies everybody as `demo`; replace it before deployment.
- Keep `stop_grace_period: 30s` and configure the public URL.

`scripts/proxy-tests.sh IMAGE [traefik|caddy|nginx ...]` verifies streaming,
SSE and spoofed-header handling. The systemd example is checked by
`scripts/verify-systemd-unit.sh`.
