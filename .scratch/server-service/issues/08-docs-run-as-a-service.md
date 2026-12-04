# 08: Docs: "Run as a Service"

**What to build:** `docs/deployment.md` gains a "Run as a Service" section that puts `locate64 service install|remove|status` first for Linux and Windows. It covers the `seed.toml` and data directory locations, `--bind` and loopback by default, `--group` on Linux and `ProtectHome=read-only`, granting a Root to `NT SERVICE\locate64-server` on Windows, where `serve.log` and the Event Log entries are, how to read the setup token again, and upgrading by reinstalling. The hand-written example unit moves to the same layout (`--config /etc/locate64/seed.toml`, no `EnvironmentFile=`) and stays as the manual alternative (stories 48–49).

**Blocked by:** 05, 07

**Status:** ready-for-agent

- [ ] The docs describe both OSes with the commands as they actually behave
- [ ] The example unit uses the `seed.toml` layout and still passes `systemd-analyze verify` in CI
- [ ] The example unit and the unit `service install` renders differ only where the docs say why
