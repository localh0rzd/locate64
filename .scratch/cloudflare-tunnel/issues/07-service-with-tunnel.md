# 07: The Tunnel in a Service on Linux and Windows

**What to build:** The Tunnel works when the Server runs as a Service: the hardened systemd unit and the Windows virtual account can start cloudflared and let it connect. See story 3.

**Blocked by:** 02

**Status:** ready-for-agent

- [ ] The rendered unit and `examples/systemd/locate64-server.service` allow what cloudflared needs and no more (check `RestrictAddressFamilies`), and `scripts/verify-systemd-unit.sh` passes
- [ ] cloudflared is found on the Service's own `PATH`; when it is missing or unreadable for the Service's account, the error names the path and suggests `cloudflared_path = "..."` in the seed file
- [ ] Stopping or killing the Service leaves no cloudflared behind, on both systems
- [ ] The token in the seed file is readable only by the Service's account, as other secrets are

## Comments

### 2026-12-15: gap left by ticket 02 on Windows

On Windows cloudflared is killed at shutdown with no grace (it has no stop signal there). Consider CTRL_BREAK with CREATE_NEW_PROCESS_GROUP, if it works for a Service (a Service has no console, so it may not).
