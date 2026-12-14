# 08: Docs and example for the Tunnel

**What to build:** A section "Reach it from outside with a Cloudflare Tunnel" in `docs/deployment.md`, `examples/cloudflare-tunnel/compose.yaml`, a line in `README.md` and `examples/README.md`, and a `CHANGELOG.md` entry.

**Blocked by:** 03, 04, 05, 06, 07

**Status:** ready-for-agent

- [ ] Step by step from nothing: a Cloudflare account with a domain, creating the tunnel, the Service URL `http://localhost:26465`, the token, the Public URL; for Docker, Linux and Windows
- [ ] Says plainly that no firewall or router change is needed for incoming connections, and what cloudflared must reach outward
- [ ] Says what becomes public, that Cloudflare can see the traffic because it ends TLS, and recommends Cloudflare Access and a strong Admin password
- [ ] Setting up Cloudflare Access: team, audience, how emails map to User names, the Admin's way in, and that the email is only as trustworthy as the identity provider
- [ ] Guest access through the Tunnel is explained
- [ ] Limits: no quick tunnels, no desktop app or CLI behind Cloudflare Access, the 125 s limit; "Always Use HTTPS" on, and Cloudflare features that inject scripts off, since the page's Content-Security-Policy blocks them
- [ ] The compose file publishes no port and passes `docker compose config`
