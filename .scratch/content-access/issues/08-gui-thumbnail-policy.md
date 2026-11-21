# 08: GUI thumbnail policy and executor

**What to build:** In `locate64-gui`, a pure decision function choosing Server thumbnail / OS thumbnailer / built-in generator (local or network class) / icon only from the Hit, `content` grant, filesystem kind (probe trait over `statfs`/`MNT_LOCAL`/`GetDriveType`), per-mount size limit (default 16 MB), slow-link toggle and available OS thumbnailers (stories 39–49). An executor with fake backends in tests enforces network concurrency 2 and caches built-in results in the platform cache directory.

**Blocked by:** 04

**Status:** ready-for-agent

- [ ] Server Hit with `content` → Server thumbnail, never a local read
- [ ] Local disk → OS thumbnailer when available, else built-in
- [ ] Network mount → built-in only at or below the limit, never OS thumbnailers; per-mount override respected
- [ ] Slow link → icon only for network mounts
- [ ] Remapped Server Hit without `content` follows the local/network rules
- [ ] Network-class concurrency never exceeds 2; second view hits the local cache

## Comments

- Config keys the policy must read (written by settings-window/11): `[thumbnails] slow_link` (bool, default false), `[thumbnails] network_limit_mb` (default 16) and per-mount overrides in `[thumbnails.mount_limit_mb]` (`"<mount path>" = MB`; a mount without an entry uses `network_limit_mb`).
