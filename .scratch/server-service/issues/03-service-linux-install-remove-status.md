# 03: `locate64 service` on Linux: install, remove, status

**What to build:** A new `locate64 service install|remove|status` subcommand, built like `locate64 schedule`: a backend trait with `render`/`install`/`remove`/`status` under the same contract (install writes exactly what render returns), and a systemd backend. Install renders the hardened `locate64-server.service` system unit from the documented example, with these changes: `ExecStart` is the absolute path of the running binary plus `serve --config <seed> --data-dir <data>`; no `EnvironmentFile=` or `ReadOnlyPaths=`; `ProtectHome=read-only`. It creates a starter `/etc/locate64/seed.toml` (mode 0600) with `bind` from `--bind` or the default when no seed file exists, and leaves an existing seed file alone. It then runs `systemctl daemon-reload` and `enable --now`. `--config` and `--data-dir` override the defaults (`/etc/locate64/seed.toml`, `/var/lib/locate64`). Running install again rewrites the unit and restarts the Service. Install refuses when not run as root, and refuses `--bind` when a seed file already exists, pointing at the seed's `bind`. `--dry-run` prints the unit and the starter seed file without writing anything. Remove stops, disables and deletes the unit, runs `daemon-reload`, keeps the data directory and the seed file, prints their paths, and does nothing when nothing is installed. Status shows installed, running, enabled at boot, URL, binary, seed file and data directory, and works without root. On other platforms `service` says it is not supported. Hidden test flags: `--root DIR` (prefixes every path written or read) and `--name` (the unit name) (stories 1, 3–7, 11–15, 18–19, 24, 26, 35–36, 38–42, 47).

**Blocked by:** 01

**Status:** done

- [x] CLI tests through the binary with `--root`, `--name` and a fake `systemctl` first on `PATH`, following the schedule tests
- [x] `--dry-run` writes nothing and prints the unit and the starter seed file
- [x] Install writes the unit and a 0600 seed file and calls `daemon-reload` then `enable --now`
- [x] A second install rewrites the unit, keeps the seed file and restarts the Service
- [x] `--bind` with an existing seed file fails with a message naming the seed's `bind`
- [x] Non-root install is refused with a clear message
- [x] Remove keeps the data and seed file, prints their paths, and a second remove is a no-op exiting 0
- [x] Status prints the fields from `systemctl show`
- [x] The rendered unit is the documented example's hardening with only the listed differences

## Comments

Implemented on a Windows VM with no Linux. Verified here by binary tests with `--backend systemd --root` (no `systemctl` involved): `--dry-run`, the rendered unit against `examples/systemd/locate64-server.service`, the `--bind` refusal, the non-root refusal (install and remove), status and remove with nothing installed, status read from a hand-written unit file, and the data-directory refusal. Not run here, so unticked: the cases using the fake `systemctl` (`tests/service.rs::with_fake_systemctl`, unix only) and the `cfg(unix)` code (`geteuid`, the 0600 seed): CLI tests with the fake, install, second install, remove keeping the data (the "second remove is a no-op" part is verified here), and status fields from `systemctl show`. These need Linux CI.

Deliberate departures from the spec and the example unit:
- **Seed as a credential.** The seed file is root:root 0600, which a `DynamicUser=` Service without capabilities cannot read. The unit has `LoadCredential=seed.toml:<seed path>` and `ExecStart=<exe> serve --config %d/seed.toml --data-dir <data>` (the spec says `--config <seed>`). `status` and `remove` read the seed path from the `LoadCredential=seed.toml:` line. Relative paths in a seed file (`tls_cert`, `tls_key`, `index_source`) are used as written, relative to the working directory and not to the seed's directory, so `%d` changes nothing for them.
- **Data directory below `/var/lib`.** `ProtectSystem=strict` makes everything but `StateDirectory=` read-only. `--data-dir` under `/var/lib/` renders `StateDirectory=<path relative to /var/lib>` (systemd creates and chowns it); any other `--data-dir` is refused with a message that the systemd Service keeps its data under `/var/lib`.
- **Dropped lines.** `EnvironmentFile=`, `ReadOnlyPaths=` and `Environment=LOCATE64_DATA_DIR=` (the Service sets no environment; `--data-dir` is in `ExecStart`). `ProtectHome=read-only` replaces `ProtectHome=yes`.
- **Status source.** The binary, seed file and data directory in `status` come from the unit file, not from `systemctl show`; only running and enabled come from `systemctl show`. Without root the seed file cannot be read, so `status` prints `url: unknown (the seed file is readable only by root)`.
- `remove` needs root too, and fails when `systemctl disable --now` fails unless systemd reports `LoadState=not-found`.

- 2026-12-05, orchestrator (Linux, Ubuntu x86_64): the unix-only cases pass: all 11 `service::with_fake_systemctl` tests (install writes the unit and a 0600 seed and calls `daemon-reload` then `enable --now`; a second install rewrites the unit, keeps the seed and restarts; remove keeps seed and data, a second remove is a no-op; status prints the `systemctl show` fields) and the `service::first_run` tests. `scripts/verify-systemd-unit.sh` (the CI `systemd-unit` job) passes for the example and the rendered units. Clippy `-D warnings` clean. Closed.
