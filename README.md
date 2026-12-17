# locate64

> **Status: preliminary.** locate64 is close to its first release, but nothing
> has been released yet. No binaries or container images are published, so for
> now you build it from source (see [Building from source](#building-from-source)).

Fast file-name search in the spirit of locate32. locate64 indexes the names,
sizes and timestamps of your files. You can search that index from the command
line, from a native desktop app, or from a browser, either on your own machine
or against a self-hosted Server that many people share.

```
*.mkv size:>1G modified:2024 path:/srv/media -sample
```

- **Fast without a daemon.** A search scans a compact Index in memory. A search
  over 10 million Entries takes tens of milliseconds (see
  [docs/benchmarks.md](docs/benchmarks.md)).
- **One query language everywhere.** It supports wildcards, regex, `size:`,
  `modified:`/`created:`, `ext:`, `type:` and `path:` subtrees, `OR`, negation
  and parentheses.
- **Several Databases.** Each Database has its own Roots, gitignore-style
  Exclusions, an optional ICU Transform (accent folding, transliteration) and
  its own Update schedule.
- **A self-hosted Server** with Users, Access rules, paged and streaming
  search, file Preview and thumbnails, and a web app built in.
- **Synced indexes.** Native clients can keep a chunked copy of a Server's
  Index and search it offline.

## Components

| | What it is | Crate |
|---|---|---|
| `locate64` | The CLI: `update`, `search`, `serve`, `schedule`, `remote`, `healthcheck` | `crates/locate64-cli` |
| `locate64 serve` | The Server: HTTP API, scheduler and embedded web app | `crates/locate64-server` |
| `locate64-gui` | The Slint desktop app: search window and settings | `crates/locate64-gui` |
| Web app | The Svelte search window and settings, which run the core model through WASM | `web/`, `crates/locate64-wasm` |
| Core | Index, scanner, query language, and the search and settings models shared by every client | `crates/locate64-core` |

Supported platforms: the CLI and Server target Windows, macOS, Linux (x86-64,
ARM64) and FreeBSD. The GUI targets Windows, macOS and Linux x86-64. The web
app runs in any modern browser, including mobile ones. Linux is the
platform that has been tested most so far.

## Quick start: local search

Describe your Databases in `<config dir>/locate64/config.toml`, which is
`~/.config/locate64/config.toml` on Linux:

```toml
[databases.home]

[[databases.home.roots]]
scan_path = "/home/me"
exclude = ["**/node_modules", "**/.git", "**/.cache"]

[databases.media]
transform = "accent-folding"

[[databases.media.roots]]
scan_path = "/mnt/tank/media"
```

Then build the Indexes and search them:

```sh
locate64 update                      # scan every Database
locate64 search 'holiday *.jpg'      # print matching paths
locate64 search report --ext pdf --modified '<30d' --columns
locate64 search '*.iso' --sort size --reverse -n 10
```

`search` exits with 0 when there are Hits, 1 when there are none and 2 on an
error. Pass `--json` or `--ndjson` for every Hit field, and `-0` for
NUL-separated output.

To keep the Indexes fresh, install an OS timer. On Linux this is a systemd
user timer that runs at low CPU and I/O priority:

```sh
locate64 schedule install --daily 03:00
```

You can also run `locate64-gui` for the desktop search window. It reads the
same config and Indexes.

## Quick start: the Server

The Server is meant to run in Docker behind a reverse proxy that terminates
TLS. Mount each Root read-only and give it a Published path, which is the path
your users know. To run it without Docker, see
[the Server as a Service](#quick-start-the-server-as-a-service-no-docker).

```sh
docker run -d --name locate64 -p 127.0.0.1:26464:26464 \
  -v /srv/photos:/data/photos:ro -v locate64-config:/config \
  -e LOCATE64_ADMIN_PASSWORD=change-me \
  -e 'LOCATE64_TRUSTED_PROXIES= ' \
  -e LOCATE64_DATABASES=photos \
  -e 'LOCATE64_DATABASE_PHOTOS_ROOTS=/data/photos=/srv/photos' \
  -e LOCATE64_DATABASE_PHOTOS_SCHEDULE='every 6h' \
  locate64:latest
```

Open `http://localhost:26464`, sign in as `admin`, and search. Admins manage
Users, Access rules, Databases, API tokens and Updates from the settings page.
Until images are published on GHCR, build `locate64:latest` yourself with
`docker build -t locate64 .`.

To let anyone search without an account, set `LOCATE64_GUEST_ACCESS=on` (or
switch it on in the Administration settings) and give the Guest Access rules;
until then the Guest sees nothing. See
[Guest access](docs/deployment.md#guest-access).

Behind a reverse proxy, set `LOCATE64_PUBLIC_URL` (seed key `public_url`; the
old `oidc_external_url` is still read as an alias) to the address people open,
so copied links and single sign-on use it. See
[Public URL](docs/deployment.md#public-url).

To reach the Server from outside without opening a port, give it a Cloudflare
Tunnel token (`LOCATE64_TUNNEL_TOKEN`). See
[Reach it from outside with a Cloudflare Tunnel](docs/deployment.md#reach-it-from-outside-with-a-cloudflare-tunnel)
and [examples/cloudflare-tunnel](examples/cloudflare-tunnel/compose.yaml).

From the command line:

```sh
locate64 remote login https://locate.example.com
locate64 remote list                 # show the stored Servers
locate64 remote search '*.mkv size:>1G'
locate64 remote sync                 # keep Synced indexes for offline search
```

[docs/deployment.md](docs/deployment.md) covers the details: the
settings and the seed file (every variable is listed in
[docs/environment.md](docs/environment.md)), base paths, Traefik/Caddy/nginx examples
(in [examples/](examples/)), trusted proxies and header auth, guest access,
OIDC, the self-signed certificate, `PUID`/`PGID`, the `-ffmpeg` image variant
for video thumbnails, and running on bare metal under systemd.

## Quick start: the Server as a Service (no Docker)

`locate64 service install` registers the Server as a Service that starts at
boot. On Linux this is a hardened systemd unit and on Windows a Windows service.
First [build](#building-from-source) the `locate64` binary. Build the web app
before it, otherwise the Server answers the API only.

**Linux** (systemd 248 or newer):

```sh
sudo install -m 0755 target/release/locate64 /usr/local/bin/locate64
sudo locate64 service install          # add --bind 0.0.0.0:26464 to serve your LAN
locate64 service status
```

**Windows**, from an elevated PowerShell (Run as administrator):

```powershell
New-Item -ItemType Directory -Force "C:\Program Files\locate64"
Copy-Item target\release\locate64.exe "C:\Program Files\locate64\"
& "C:\Program Files\locate64\locate64.exe" service install
& "C:\Program Files\locate64\locate64.exe" service status
```

Run `install` from the binary you want the Service to run, and keep that binary
in a machine-wide location such as `/usr/local/bin` or `C:\Program Files`.
Install refuses a binary under your home directory, because the Service's account
cannot read it there. By default the Server listens on `127.0.0.1:26464`, so
only this machine can reach it.

`install` starts the Service and prints its URL and a one-time **setup token**.
Open the URL, accept the self-signed certificate, and paste the token into the
setup page that opens to choose the Admin password. To read the token again, run `journalctl -u locate64-server`
on Linux. On Windows it is in `%ProgramData%\locate64\serve.log`, which you
read as Administrator.

Then add Databases to the seed file, or add them in the web settings once you
have signed in:

```toml
# Linux: /etc/locate64/seed.toml   Windows: %ProgramData%\locate64\seed.toml
bind = "127.0.0.1:26464"

[databases.photos]
schedule = "every 6h"

[[databases.photos.roots]]
scan_path = "/srv/photos"              # Windows: 'D:\Photos' (single quotes)
```

Restart the Service after you edit the seed file. On Linux run
`sudo systemctl restart locate64-server`, and on Windows run
`Restart-Service locate64-server`. The Service runs as its own account, so it
must be able to read each Root:

- **Linux:** a Root that "other" can read works. For a private tree, install
  with `--group <name>` so the Service gets a group that can read it.
- **Windows:** grant the Service account read access:
  `icacls "D:\Photos" /grant "NT SERVICE\locate64-server:(OI)(CI)RX"`.

To upgrade, put the new binary in place and run `service install` again. On
Windows run `net stop locate64-server` before you replace the binary. On Linux
replace it with `install` or `mv`, not `cp`. Reinstalling keeps your seed file
and your data. `locate64 service remove` deletes the Service and keeps both. See
[Run as a Service](docs/deployment.md#run-as-a-service) for every flag, the
file locations, the logs and the access rights.

## Query language

| Example | Meaning |
|---|---|
| `report` | the name contains "report" (case-insensitive) |
| `*.jp?g` | the whole name matches the glob |
| `foo -bar` | AND; `-` negates |
| `(a OR b) c` | grouping |
| `ext:mkv,mp4` | extension, any of |
| `type:dir` | `file`, `dir` or `link` |
| `size:>1G`, `size:1M..10M` | file size; with `type:dir` it is the Folder size |
| `modified:2024-03`, `modified:<7d` | dates (in your time zone), ranges and relative ages |
| `created:>=2023` | birth time |
| `path:/srv/media` | subtree; a value without a leading `/` is a substring |
| `regex:^IMG_\d+` | regular expression on the name |
| `case:` | case-sensitive matching |
| `db:media` | only that Database |

The full grammar is in [docs/design.md §4](docs/design.md#4-query-language).

## Building from source

You need Rust 1.96 or later. The web app also needs Node and `wasm-bindgen`.

```sh
cargo build --release -p locate64-cli     # the locate64 binary (CLI + Server)
cargo build --release -p locate64-gui     # the desktop app
```

To build all three for release in the right order, run
`scripts/build-release.sh`. `scripts/build-web.sh`, `scripts/build-server.sh`
and `scripts/build-gui.sh` build one part each.

### Building in a container

If only Docker (or Podman) is installed, build in a container. Nothing is
bind-mounted, so no `target/` appears in your checkout. The tool versions
(Rust 1.100.0, Node 26, `wasm-bindgen`, zig, `cargo-xwin` 0.25.0, MSVC CRT 14.44.17.14,
Windows SDK 10.0.26100) are pinned in the [Dockerfile](Dockerfile).

```sh
scripts/build-in-container.sh [--test] [--windows] [--out DIR]     # Linux (and WSL)
scripts/build-in-container.ps1 [-Test] [-Windows] [-Out DIR]      # Windows PowerShell
```

The binaries land in `dist/container/` (or the output folder): `locate64`, the
CLI and Server for x86_64 Linux as a static musl binary with the web app
embedded, and `locate64-gui`, the desktop app for x86_64 Linux linked against
glibc 2.36 (Debian 12 / Ubuntu 24.04 or newer), and the Linux GUI packages
`locate64-gui-<version>-x86_64-linux.tar.gz`, `locate64-gui-<version>-x86_64.AppImage`
and `locate64-gui-<version>-x86_64.flatpak` (version 0.0.0-<commit>, or
`$LOCATE64_VERSION`; see [GUI packages](docs/deployment.md#gui-packages)). `--test` / `-Test` first runs
the tests, and exports nothing if one fails. The commit in `locate64 --version`
is the short HEAD, with `-dirty` for uncommitted changes.

The same builds by hand (`LOCATE64_COMMIT` is optional):

```sh
docker buildx build --platform linux/amd64 --build-arg LOCATE64_COMMIT=$(git rev-parse --short HEAD) \
  --target artifacts --output type=local,dest=dist/container .
docker buildx build --platform linux/amd64 --target test .   # fails if a test fails
docker buildx build .                                        # the Server image (default target)
```

The `test` target runs `cargo test --workspace` under Xvfb (with
`LOCATE64_REQUIRE_CLIPBOARD=1`), the core tests without default features and on
`wasm32-wasip1`, and the web unit tests (vitest). It does not run the
headless-browser web tests, fmt, clippy or the Windows-only tests. Not built:
the signed Windows installer, aarch64.

#### Windows executables

`--windows` / `-Windows` exports `locate64.exe`, `locate64-gui.exe` and the
unsigned installer `locate64-gui-<version>-x86_64-setup.exe` (NSIS, built with
`makensis`; version `0.0.0-<commit>`, or `LOCATE64_VERSION` in the environment
or as a build arg). The programs are x86_64 (`x86_64-pc-windows-msvc`, static
CRT, so no VC++ redistributable; the GUI has its icon). They replace the Linux
files in the output folder; run the wrapper twice to get both into one
folder. They are cross-built on Linux with `cargo xwin` (clang-cl and lld), so
no Windows machine or Visual Studio is needed. By hand:

```sh
docker buildx build --platform linux/amd64 --build-arg LOCATE64_COMMIT=$(git rev-parse --short HEAD) \
  --target artifacts-windows --output type=local,dest=dist/container .
```

**Microsoft licence:** this build downloads the Visual C++ CRT and the Windows
SDK from Microsoft, and `xwin` accepts their licence terms for you
(<https://go.microsoft.com/fwlink/?LinkId=2086102>). They are for building your
own copy: do not publish these `.exe` files, the installer included (releases
build on `windows-latest`).
The download is one image layer, so it happens only once. The Windows tests are
not run (no Wine); `--test` still runs only the Linux suites.

Cargo's target directories live in BuildKit cache mounts (`locate64-target-musl`,
`locate64-target-gnu`, `locate64-target-msvc`, `locate64-target-test`), so a second
build is incremental. To reclaim the space: `docker builder prune --filter type=exec.cachemount`
(the CRT/SDK layer is not a cache mount; `docker builder prune` removes it too).

### The web app

The web app is not deployed on its own. It is a Svelte + WASM bundle that the
`locate64` binary embeds and serves at its base path, next to `/api`. Build the
bundle first, then the binary, then deploy the binary.

1. **Prerequisites** (once): Node 22 or later, the `wasm32-unknown-unknown`
   target, the `wasm-bindgen` CLI at the version in `Cargo.lock`, and `jq` or
   `python3` (the build script reads `cargo metadata` with one of them). On
   Windows, `npm run build` runs `sh`, so Git Bash's `sh` must be on `PATH`.

   ```sh
   rustup target add wasm32-unknown-unknown
   cargo install wasm-bindgen-cli --version 0.2.130 --locked
   ```

2. **Build the bundle** into `web/dist/`:

   ```sh
   cd web && npm ci && npm run build   # builds locate64-wasm, then the Svelte app
   ```

   `npm run build:app` reruns only the Vite step when the WASM is already built.

3. **Build the binary**: `cargo build --release -p locate64-cli`.
   `crates/locate64-server/build.rs` embeds `web/dist` when it holds an
   `index.html` (`LOCATE64_WEB_DIST=<dir>` picks another directory). Without a
   bundle the Server answers the API only. If cargo does not pick up a newly
   created `web/dist`, touch `crates/locate64-server/build.rs`.

4. **Deploy** the binary as usual: the Docker image (the
   [Dockerfile](Dockerfile) builds the bundle itself), a
   [Service](#quick-start-the-server-as-a-service-no-docker), or
   `locate64 serve`. Then open the Server's URL. To serve it under a sub-path
   such as `/locate64/` behind a reverse proxy, set the Server's base path; see
   [docs/deployment.md](docs/deployment.md) and [examples/](examples/).

For development, `npm run dev` starts the Vite dev server (run `npm run wasm`
once first). API calls go to the dev origin, so proxy `/api` to a running
Server yourself, or use the built bundle.

See [web/README.md](web/README.md) for the contract between the bundle and the
Server.

## Documentation

- [CONTEXT.md](CONTEXT.md): the project's vocabulary (Database, Root, Entry,
  Index, Update, Hit and so on)
- [docs/design.md](docs/design.md): scope, architecture, Index format, query
  language, Server and clients
- [docs/deployment.md](docs/deployment.md): running the Server
- [docs/environment.md](docs/environment.md): every environment variable
- [docs/adr/](docs/adr/): architecture decisions
- [docs/benchmarks.md](docs/benchmarks.md): search and Update performance

## License

MIT OR Apache-2.0.
