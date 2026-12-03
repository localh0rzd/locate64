# Spec: Packaging, deployment and scheduled Updates

Status: ready-for-agent

Vocabulary follows CONTEXT.md. Decisions follow design.md §1 ("Platforms"), §2, §5 ("Configuration and scheduling") and §7, and ADR-0001 and ADR-0005. The Server spec (`.scratch/server/`) implements the runtime behaviour (TLS, base path, trusted proxies, `/healthz`, env vars) and explicitly leaves Docker images, compose examples and release packaging to this spec. The local-index-core spec leaves the installer's OS-timer registration here.

## Problem Statement

locate64 runs, but only for someone who can build it from source. I want to install the CLI with Homebrew or Scoop, download a GUI installer for Windows or macOS, and, on my NAS or home server, run the Server with one `docker compose up` behind the Traefik or Caddy I already use, with streaming search that actually streams through the proxy. On my desktop I want my Indexes updated nightly even when the GUI isn't open, without writing a systemd unit or a Task Scheduler XML by hand. And every release should come with binaries for every platform in the support table, built the same way every time.

## Solution

- **`locate64 schedule install|remove|status`**: a CLI subcommand that registers, removes and reports an OS timer running `locate64 update` — a systemd user timer on Linux, a Task Scheduler task on Windows, a launchd agent on macOS (and a crontab entry on FreeBSD). The GUI installers and the Settings window call it.
- **Docker image:** multi-arch (amd64, arm64) on GHCR, a static musl binary on a distroless base, with a `-ffmpeg` tag. Image defaults `LOCATE64_TLS=off`, `LOCATE64_TRUSTED_PROXIES=172.16.0.0/12`, optional `LOCATE64_BASE_PATH`; `/config` volume; Roots mounted read-only under `/data/...`; `PUID`/`PGID`; `/healthz` with a Docker `HEALTHCHECK`.
- **Compose examples** for Traefik (labels, optional forward-auth middleware) and Caddy (`reverse_proxy` + `flush_interval -1`), plus proxy documentation (including nginx).
- **Releases** from CI: static binaries for every target in the platform table, GUI packages for Windows, macOS and Linux x86-64, checksums and provenance, a Homebrew tap and a Scoop bucket.

## User Stories

### Scheduled Updates on the desktop

1. As a desktop user, I want `locate64 schedule install --daily 03:00` (or `--every 6h`), so that my Indexes update automatically.
2. As a desktop user, I want the timer to run `locate64 update` as my user, without admin rights, so that installation is safe.
3. As a Linux user, I want a systemd user timer with `Persistent=true`, so that a missed run happens after the laptop wakes.
4. As a Windows user, I want a Task Scheduler task that runs when available after a missed start and doesn't wake the machine, so that it behaves like a laptop-friendly job.
5. As a macOS user, I want a launchd agent in `~/Library/LaunchAgents`, so that it runs without Terminal open.
6. As a FreeBSD user, I want a crontab entry, so that scheduling works there too.
7. As a user, I want `locate64 schedule status` to show whether the timer is installed, its schedule, last run and last result, so that I can trust it.
8. As a user, I want `locate64 schedule remove` to delete exactly what `install` created, so that uninstalling is clean.
9. As a user, I want `install` to be idempotent and to replace an older schedule, so that changing the time is just running it again.
10. As a user, I want `--dry-run` to print the unit/task/agent it would create, so that I can review it.
11. As a user, I want scheduled Updates to run at low CPU and I/O priority, so that they don't slow my machine.
12. As a user, I want scheduled Update output to go to a log file in the data directory, so that I can read what happened.
13. As a user, I want a scheduled Update that finds another Update running to skip rather than queue, so that runs don't pile up.

### Docker

14. As a self-hoster, I want a multi-arch image (amd64, arm64) on GHCR, so that it runs on my x86 server and my ARM NAS.
15. As a self-hoster, I want a tiny image with no shell or package manager, so that the attack surface is small.
16. As a self-hoster, I want a `-ffmpeg` tag that adds video thumbnails, so that I opt into the larger image only when I want it.
17. As a self-hoster, I want sensible defaults for running behind a reverse proxy (no TLS, Docker networks trusted), so that the compose file stays short.
18. As a self-hoster, I want `/config` to hold SQLite, the Chunk store and the thumbnail cache, so that backup is one volume.
19. As a self-hoster, I want to mount Roots read-only under `/data/...` and set their Published paths to the host or NAS paths, so that clients see paths they recognise (ADR-0006).
20. As a self-hoster, I want `PUID`/`PGID` so that files in `/config` are owned by my user and Roots are read with my user's permissions.
21. As a self-hoster, I want a `HEALTHCHECK` using `/healthz`, so that Docker and my orchestrator know when the Server is up.
22. As a self-hoster, I want the container to stop cleanly on `docker stop`, so that SQLite and in-progress Updates aren't corrupted.
23. As a self-hoster, I want version tags (`1`, `1.2`, `1.2.3`, `latest`) so that I can pin or follow updates.
24. As a self-hoster, I want the image signed and with an SBOM, so that I can verify what I'm running.

### Reverse proxies

25. As a Traefik user, I want an example compose file with labels and an optional Authelia/Authentik forward-auth middleware, so that single sign-on works.
26. As a Caddy user, I want an example with `reverse_proxy` and `flush_interval -1`, so that Streaming mode streams.
27. As an nginx user, I want documented settings (`proxy_buffering off` for the API, or relying on `X-Accel-Buffering: no`), so that streaming and SSE work.
28. As a self-hoster, I want docs on hosting under a subpath with `LOCATE64_BASE_PATH`, so that I can share a domain.
29. As a self-hoster, I want docs on trusted proxies and the trusted auth header, with a warning about exposing the port directly, so that I don't open an auth bypass.
30. As a self-hoster, I want the example compose files tested in CI, so that they keep working.

### Bare metal

31. As a bare-metal admin, I want a systemd service unit example for `locate64 serve`, with hardening options, so that I can run it as a service.
32. As a bare-metal admin, I want docs on the self-signed certificate, where the fingerprint is printed and how clients pin it, so that first connection is safe.

### Releases and installation

33. As a user, I want static CLI binaries for Windows, macOS (x86-64 and ARM64), Linux x86-64, Linux ARM64 and FreeBSD on every GitHub release, so that I can download and run.
34. As a user, I want SHA-256 checksums and build provenance attestations, so that I can verify downloads.
35. As a macOS user, I want `brew install locate64` (CLI) and a cask for the GUI, so that installation and updates are one command.
36. As a Windows user, I want `scoop install locate64`, so that I can install from the command line.
37. As a Windows user, I want a GUI installer that installs per-user, registers `locate64://`, adds a Start-menu entry and offers to install a nightly Update schedule, so that setup is guided.
38. As a macOS user, I want a signed, notarized `.dmg` with the app bundle, so that Gatekeeper doesn't block it.
39. As a Linux user, I want the GUI as a tarball with a `.desktop` file and an AppImage, so that I can run it on any distribution.
40. As a Linux user, I want a first-run prompt in the GUI to register `locate64://` and a schedule, since there's no installer, so that I get the same setup.
41. As a user, I want uninstalling the GUI to offer to remove the schedule and protocol registration, so that nothing is left behind.
42. As a user, I want `locate64 --version` to print the version, commit and target, so that bug reports are precise.

## Implementation Decisions

- **Scheduler module** (in `locate64-cli`, per-OS backends behind one interface): `install(schedule, command) / remove() / status()`. Schedule is `daily HH:MM` or `every N hours`. Each backend writes only per-user locations:
  - Linux: `~/.config/systemd/user/locate64-update.{service,timer}`, `Persistent=true`, `Nice=19`, `IOSchedulingClass=idle`; enabled via `systemctl --user`.
  - Windows: a per-user Task Scheduler task named `locate64 update (<DOMAIN>.<USERNAME>)` in the library's root folder (not a subfolder: the library is machine-wide, creating a subfolder may need admin rights, and `remove` would leave it behind) via the Task Scheduler COM API (or `schtasks /Create /XML`), `StartWhenAvailable=true`, `WakeToRun=false`, `Priority=7`, `MultipleInstancesPolicy=IgnoreNew`.
  - macOS: `~/Library/LaunchAgents/<reverse-dns>.locate64.update.plist` with `StartCalendarInterval` or `StartInterval`, `LowPriorityIO`, `Nice`; loaded with `launchctl bootstrap gui/<uid>`.
  - FreeBSD: a tagged line in the user's crontab, replaced or removed by its tag.
  The command run is the absolute path of the installed `locate64` with `update --log <data-dir>/update.log`; a running Update makes the scheduled run skip (existing lock, no `--wait`). `status` reads back the backend's own state plus the last result line from the log. `--dry-run` renders the backend's files without writing.
- **The Settings window and installers call `locate64 schedule …`** rather than linking the backends, so there is one implementation and one place to test.
- **Docker image:** built by a multi-stage Dockerfile: Rust musl build for `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` (cross-compiled, not emulated), final stage `gcr.io/distroless/static`. The `-ffmpeg` variant adds ffmpeg in `/usr/local/bin` and is built on `gcr.io/distroless/cc-debian12` instead of `distroless/static`: the ffmpeg is BtbN/FFmpeg-Builds' LGPL build (FFmpeg 8.1 branch, pinned by an immutable month-end release tag and SHA-256), which links glibc dynamically. Fully static ffmpeg builds exist only as GPL builds from sources with unstable URLs, so a glibc-dynamic LGPL build on the `cc` base was chosen (ticket 06). Published with `docker buildx` to GHCR with semver tags, `latest`, cosign keyless signatures and an SBOM attestation.
- **`PUID`/`PGID` without a shell:** the image starts `locate64 serve` as root; when `PUID`/`PGID` are set, `serve` fixes ownership of `/config` (only if it is not already owned by them) and drops privileges (`setgid`, `setgroups`, `setuid`) before opening any Root or listening. Without them it runs as the distroless `nonroot` user (65532). This privilege drop lives in the Server binary, Linux-only, and is a no-op unless running as root with those variables set.
- **Health check without curl:** a `locate64 healthcheck [--url]` subcommand requests `/healthz` (honouring base path and TLS settings from the env) and exits 0/1. The Dockerfile `HEALTHCHECK` uses it.
- **Signals:** `serve` handles SIGTERM/SIGINT with graceful shutdown (existing server issue 13), and Docker's stop timeout is documented as ≥ 30 s.
- **Compose examples** live in the repo under an examples directory: `traefik/compose.yaml` (labels for router, service and an optional forward-auth middleware, trusted proxies set to the Traefik network) and `caddy/compose.yaml` + `Caddyfile` (`reverse_proxy` with `flush_interval -1`). Docs add an nginx snippet and a bare-metal systemd unit with `DynamicUser=`, `ProtectSystem=strict`, `ReadOnlyPaths=` for Roots and `StateDirectory=`.
- **Release pipeline** (GitHub Actions, triggered by a version tag):
  - CLI/server: `x86_64-pc-windows-msvc`, `x86_64-apple-darwin`, `aarch64-apple-darwin` (plus a universal binary), `x86_64-unknown-linux-musl`, `aarch64-unknown-linux-musl`, `x86_64-unknown-freebsd` (cross-built).
  - GUI: Windows x86-64 installer (per-user, WiX MSI or Inno Setup; it calls `locate64-gui --register-protocol` and offers `locate64 schedule install`), macOS universal `.app` in a `.dmg`, Linux x86-64 tarball + AppImage.
  - The web UI is built first and embedded into the server binary for every target.
  - Artifacts get SHA-256 checksums and GitHub build-provenance attestations.
  - Homebrew tap (formula for the CLI, cask for the GUI) and Scoop bucket manifests are updated by the pipeline from the release checksums.
- **Code signing:** macOS signing + notarization and Windows Authenticode need certificates the maintainer must obtain; the pipeline supports them through secrets and skips signing (with a warning) when absent. Obtaining the certificates is not planned for now (issue 13 is `wontfix`), so releases ship unsigned.
- **Version info:** `--version` prints semver, git commit and target triple, embedded at build time.

## Testing Decisions

- **Seams:**
  - **`locate64 schedule` through the CLI binary** with `--dry-run` and an injected home/profile directory: tests assert on the rendered files and status output per backend. On CI runners for each OS, one real install → status → remove cycle runs against the current user (systemd user instance where available; skipped otherwise).
  - **Container smoke tests in CI** against the built image: start it with a fixture Root mounted read-only and seed env vars, wait for `HEALTHCHECK` to report healthy, sign in and search over HTTP, then `docker stop` and check a clean exit. With `PUID`/`PGID` set, check `/config` file ownership and that the process no longer runs as root.
  - **Compose smoke tests in CI:** bring up each example (Caddy, Traefik) with a large fixture Database and the Streaming threshold forced to 0, and assert that the first NDJSON batch arrives through the proxy measurably before the trailer, and that SSE events arrive through the proxy. The same check runs against the documented nginx snippet.
  - **Release dry run** on pull requests that touch packaging: build every target and package without publishing.
- **A good test** checks external behaviour: rendered unit files, exit codes, HTTP responses through the real proxy, file ownership. It does not assert on Dockerfile layer contents or workflow YAML.
- **Cases to cover:**
  - schedule: daily and interval forms for each backend; idempotent install; remove leaves nothing; status before install, after install and after a run; invalid schedule rejected; the rendered command uses the absolute binary path and a log file;
  - container: healthy within a timeout; Roots read-only and still searchable; `/config` persisted across restarts; base path honoured; `-ffmpeg` image reports ffmpeg present, the plain image reports it absent;
  - proxies: streaming not buffered; SSE keepalives pass; trusted header from Traefik's forward-auth accepted, and the same header sent directly to the container port rejected;
  - `--version` and `healthcheck` exit codes.
- **Prior art:** the Server's in-process HTTP tests (`.scratch/server/`) for the request/response checks; CLI end-to-end tests from `.scratch/local-index-core/issues/10`. The repo has no code yet.

## Out of Scope

- Built-in ACME / automatic certificates (design.md §7).
- Kubernetes manifests or Helm charts; Linux distribution packages (`.deb`, `.rpm`, AUR) and other channels (left to the community, design.md §7).
- Auto-update inside the GUI.
- Windows on ARM64 and GUI builds for Linux ARM64 / FreeBSD (not in the platform table).
- A Windows service or system-wide daemon for local Updates (per-user timers only).
- Obtaining signing certificates (human task; the pipeline only consumes them).

## Further Notes

- `locate64 healthcheck` and privilege dropping inside `serve` are decisions made here because the distroless base has neither curl nor a shell for an entrypoint script.
- The FreeBSD crontab backend and the per-OS priority settings fill gaps in design.md, which only names systemd, Task Scheduler and launchd.
- If the Windows installer choice (WiX vs Inno Setup) matters to the maintainer, settle it before the first GUI release; the spec only requires per-user install, protocol registration and the schedule offer.
