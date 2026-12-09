# Changelog

## Unreleased

- Logging: with `-v` the Server logs why the scheduler starts or skips an Update, each Root's progress during an Update, Export cache hits, builds and evictions, successful sign-ins with their method, which Access rules and Rule set apply to a User's first request, and how each setting was resolved layer by layer (secrets only as `set`/`unset`).
- Logging: the Server logs through `tracing` with levels. `locate64 -v` shows debug events, `-vv` trace events and `-q` only warnings and errors; `LOCATE64_LOG` (a level or a filter such as `debug,hyper=info`) and `log_level` in the seed file set the same, with flags winning. Lines have a UTC timestamp, except under systemd (`JOURNAL_STREAM`). `ServerOptions` no longer has a `log` sink (ADR-0015).
- Scoop: releases update a Scoop bucket with `locate64` (CLI) and `locate64-gui` (desktop app) manifests; the release also carries `locate64-gui-<tag>-x86_64-windows.zip`. The Homebrew tap is not planned (no macOS package).
- The Server's default `bind` moved from `127.0.0.1:8080` to `127.0.0.1:26464` (ADR-0014). A `bind` in the seed file or `LOCATE64_BIND` keeps its port; an install that relied on the default is now on port 26464. The Docker image, the examples and the docs use 26464 too.
- GUI packages: a per-user Windows installer, a Linux tarball and an AppImage (each with the `locate64` CLI beside the GUI). On Windows, `locate64-gui --register-protocol` / `--unregister-protocol` now write and remove `HKCU\Software\Classes\locate64`. On Linux the GUI offers the `locate64://` registration and a nightly Update schedule on its first run.
