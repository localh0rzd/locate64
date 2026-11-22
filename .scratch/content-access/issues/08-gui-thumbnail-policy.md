# 08: GUI thumbnail policy and executor

**What to build:** In `locate64-gui`, a pure decision function choosing Server thumbnail / OS thumbnailer / built-in generator (local or network class) / icon only from the Hit, `content` grant, filesystem kind (probe trait over `statfs`/`MNT_LOCAL`/`GetDriveType`), per-mount size limit (default 16 MB), slow-link toggle and available OS thumbnailers (stories 39–49). An executor with fake backends in tests enforces network concurrency 2 and caches built-in results in the platform cache directory.

**Blocked by:** 04

**Status:** done

- [x] Server Hit with `content` → Server thumbnail, never a local read
- [x] Local disk → OS thumbnailer when available, else built-in
- [x] Network mount → built-in only at or below the limit, never OS thumbnailers; per-mount override respected
- [x] Slow link → icon only for network mounts
- [x] Remapped Server Hit without `content` follows the local/network rules
- [x] Network-class concurrency never exceeds 2; second view hits the local cache

## Comments

- Config keys the policy must read (written by settings-window/11): `[thumbnails] slow_link` (bool, default false), `[thumbnails] network_limit_mb` (default 16) and per-mount overrides in `[thumbnails.mount_limit_mb]` (`"<mount path>" = MB`; a mount without an entry uses `network_limit_mb`).

- Implemented in `crates/locate64-gui/src/thumbnails.rs` (`decide`, `Executor`, `FsKindProbe`/`SystemFsProbe`, `ThumbnailSettings::from_toml`, `default_cache_dir`). Added gui deps: core `content` feature, `libc` (unix only) and `windows-sys` (Windows only). The `[thumbnails]` reader (`thumbnail_settings`, `ThumbnailSettings`) and `default_thumbnail_cache_dir` live in core.
- Decisions to confirm: (1) a filesystem the probe cannot classify (statfs fails) is treated as a network mount; (2) on Linux every FUSE mount counts as network (sshfs cannot be told from local FUSE by magic number); (3) a network file of unknown size gets an icon; (4) the first available OS thumbnailer in the list is used, and OS thumbnailers have no size limit on local disks; (5) built-in thumbnails (local and network class) are cached as `<cache>/locate64/thumbnails/<sha256(path, bucket, size, mtime)>`, with no eviction yet; (6) the caller passes `local_path = None` for a Server Hit no Remap rule matches (`ActionTarget.path` alone cannot tell); (7) built-in local-class generation is not throttled; the real built-in `Backends` impl over `locate64_core::content::thumbnail` and the HTTP Server backend are not written yet.
- Left for rendering (settings-window/16, search-window/16): wiring `Executor` to a worker thread and the grid/list views, building `Request` from rows (Remap result, `content_permission`), reading `[thumbnails]` from the config file and reloading on change, and the real `Backends` (Server HTTP call with 204 as none, core built-in generator, OS thumbnailers from ticket 09). The Windows `GetDriveType` and macOS `MNT_LOCAL` probes are cfg-gated and not compiled on this Linux machine.

- Review fixes applied: an OS thumbnailer that returns nothing falls back to the built-in generator; `decide` is pure (the executor probes and passes `Option<FsInfo>`); Linux `fuseblk` is local and `fuse.*` network (per-mount overrides match the bind-target path); `Executor::set_settings` keeps the gate across config reloads; one `Executor` must be shared by the search window and Preview pane; the cache key uses size plus mtime (secs and nanos) and Hits lacking either are not cached; temp files are unique and orphans are removed at start. The `statfs` on a hung NFS mount can block the worker thread (the `exists.rs` hang handling is not reused). The Windows probe imports `DRIVE_*` from `Win32::System::WindowsProgramming` and was not compiled here.
- Follow-up needed (not created): a cap on the GUI thumbnail cache with LRU eviction; the cache currently grows without bound.
