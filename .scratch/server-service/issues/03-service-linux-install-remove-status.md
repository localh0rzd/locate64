# 03: `locate64 service` on Linux: install, remove, status

**What to build:** A new `locate64 service install|remove|status` subcommand, built like `locate64 schedule`: a backend trait with `render`/`install`/`remove`/`status` under the same contract (install writes exactly what render returns), and a systemd backend. Install renders the hardened `locate64-server.service` system unit from the documented example, with these changes: `ExecStart` is the absolute path of the running binary plus `serve --config <seed> --data-dir <data>`; no `EnvironmentFile=` or `ReadOnlyPaths=`; `ProtectHome=read-only`. It creates a starter `/etc/locate64/seed.toml` (mode 0600) with `bind` from `--bind` or the default when no seed file exists, and leaves an existing seed file alone. It then runs `systemctl daemon-reload` and `enable --now`. `--config` and `--data-dir` override the defaults (`/etc/locate64/seed.toml`, `/var/lib/locate64`). Running install again rewrites the unit and restarts the Service. Install refuses when not run as root, and refuses `--bind` when a seed file already exists, pointing at the seed's `bind`. `--dry-run` prints the unit and the starter seed file without writing anything. Remove stops, disables and deletes the unit, runs `daemon-reload`, keeps the data directory and the seed file, prints their paths, and does nothing when nothing is installed. Status shows installed, running, enabled at boot, URL, binary, seed file and data directory, and works without root. On other platforms `service` says it is not supported. Hidden test flags: `--root DIR` (prefixes every path written or read) and `--name` (the unit name) (stories 1, 3–7, 11–15, 18–19, 24, 26, 35–36, 38–42, 47).

**Blocked by:** 01

**Status:** ready-for-agent

- [ ] CLI tests through the binary with `--root`, `--name` and a fake `systemctl` first on `PATH`, following the schedule tests
- [ ] `--dry-run` writes nothing and prints the unit and the starter seed file
- [ ] Install writes the unit and a 0600 seed file and calls `daemon-reload` then `enable --now`
- [ ] A second install rewrites the unit, keeps the seed file and restarts the Service
- [ ] `--bind` with an existing seed file fails with a message naming the seed's `bind`
- [ ] Non-root install is refused with a clear message
- [ ] Remove keeps the data and seed file, prints their paths, and a second remove is a no-op exiting 0
- [ ] Status prints the fields from `systemctl show`
- [ ] The rendered unit is the documented example's hardening with only the listed differences
