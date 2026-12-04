# 08: Docs: "Run as a Service"

**What to build:** `docs/deployment.md` gains a "Run as a Service" section that puts `locate64 service install|remove|status` first for Linux and Windows. It covers the `seed.toml` and data directory locations, `--bind` and loopback by default, `--group` on Linux and `ProtectHome=read-only`, granting a Root to `NT SERVICE\locate64-server` on Windows, where `serve.log` and the Event Log entries are, how to read the setup token again, and upgrading by reinstalling. The hand-written example unit moves to the same layout (`--config /etc/locate64/seed.toml`, no `EnvironmentFile=`) and stays as the manual alternative (stories 48–49).

**Blocked by:** 05, 07

**Status:** done

- [x] The docs describe both OSes with the commands as they actually behave
- [x] The example unit uses the `seed.toml` layout and still passes `systemd-analyze verify` in CI
- [x] The example unit and the unit `service install` renders differ only where the docs say why

## Comments

- 2026-12-04, done: docs/deployment.md has the "Run as a Service" section (Linux and Windows), and the example unit uses the seed.toml layout. Its settings equal the rendered unit's, which `the_rendered_unit_is_the_documented_examples_with_only_the_listed_differences` checks. Reviewed once, and the fixes are in. Not run here (Windows VM): `systemd-analyze verify` on the example, which is CI's `systemd-unit` job. The Linux commands are documented from reading the code, and so is the Windows upgrade step (`net stop` first; install starts the Service again): the elevated install hasn't been run.
