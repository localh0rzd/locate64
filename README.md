# locate64

![Search demo with live filters and thumbnail preview](docs/screenshots/search-demo.gif)

Fast file-name search in the spirit of locate32. Index file names, sizes and
timestamps, then search from the command line, desktop app or a browser.

> **Pre-release:** build from source for now. Binaries and container images
> have yet to be published.

- Fast local search and offline search of synced Server indexes.
- Multiple Databases with Exclusions and scheduled Updates.
- Self-hosted web app with Users, Access rules, previews and thumbnails.
- Light and dark themes in both the desktop and web apps.
- CLI and Server for Windows, Linux, macOS and FreeBSD. Desktop app for
  Windows, Linux and macOS.

## Building from source

### Container build (recommended)

Docker is the only build prerequisite. From the repository root, use
[scripts/build-in-container.sh](scripts/build-in-container.sh):

```sh
./scripts/build-in-container.sh             # Linux x86-64
./scripts/build-in-container.sh --windows   # Windows x86-64
```

On Windows, run the [PowerShell equivalent](scripts/build-in-container.ps1):

```powershell
.\scripts\build-in-container.ps1 -Windows
```

Both scripts write to `dist/container/`:

- `locate64` — CLI and Server with the web app embedded.
- `locate64-gui` — desktop app (keep the CLI alongside it).
- Desktop packages for the selected platform.

Windows binaries have an `.exe` extension. Add `--test` (PowerShell `-Test`)
to run the Linux test suites before exporting. Use `--out DIR` (PowerShell
`-Out DIR`) to change the output directory.

The Linux desktop app requires glibc 2.36 or later. The Windows container build
uses the Microsoft CRT and SDK under [Microsoft's licence terms](https://go.microsoft.com/fwlink/?LinkId=2086102)
for personal builds. Published Windows releases are built on Windows.

### Native build (without Docker)

Install Rust 1.96+, Node 22.13+ (or 24+), a C/C++ toolchain, and `jq` or
Python 3. On Windows, run the shell scripts in Git Bash.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.130 --locked
./scripts/build-release.sh
```

This builds the web app, CLI/Server and desktop app in the correct order.
The binaries are in `target/release/`.

To build just the Server with its embedded web app:

```sh
./scripts/build-web.sh
./scripts/build-server.sh
```

Rebuild the Server whenever the web bundle changes. See the
[web development guide](web/README.md) for more details.

## Run the web Server

### Run in Docker

For a containerized Server, build the image and start it with a directory to
index (replace `/srv/photos` with your own directory):

```sh
docker build -t locate64:latest .
docker run -d --name locate64 --restart unless-stopped --stop-timeout 30 \
  -p 127.0.0.1:26464:26464 \
  -v /srv/photos:/data/photos:ro -v locate64-config:/config \
  -e 'LOCATE64_TRUSTED_PROXIES= ' \
  -e LOCATE64_DATABASES=photos \
  -e 'LOCATE64_DATABASE_PHOTOS_ROOTS=/data/photos=/srv/photos' \
  -e 'LOCATE64_DATABASE_PHOTOS_SCHEDULE=every 6h' \
  locate64:latest
docker logs locate64
```

Open <http://localhost:26464>. Once the Server is ready, use the one-time
setup token from the log to choose an Admin password, then start an Update
from the web app. The named volume retains Server data across container
replacements.

### Run the binary directly

```sh
./dist/container/locate64 serve
```

On Windows, run `.\dist\container\locate64.exe serve`. For a native build,
use the binary in `target/release/` instead.

Open <https://127.0.0.1:26464>, check the self-signed certificate fingerprint
against the log, and enter the setup token. Add a Database and its Roots in
Settings, then run an Update to start searching.

### Install as a boot service

On Linux (systemd 248+):

```sh
sudo install -m 0755 dist/container/locate64 /usr/local/bin/locate64
sudo locate64 service install
locate64 service status
```

On Windows, copy `dist\container\locate64.exe` to `C:\Program Files\locate64` and run
`.\locate64.exe service install` from an elevated PowerShell in that directory.

For a native build, install the binary from `target/release/`. Installation
starts the Service and prints its URL and setup token. For
configuration, LAN access, reverse proxy, Cloudflare Tunnel and upgrades,
see [Deployment](docs/deployment.md).

## Web links

If another web service (such as copyparty or nginx) already serves your files,
locate64 can link directly to the matching files and folders from search results.

For example, if a Database uses `/media` as its Published path and your file
server exposes it at `https://files.example.net/media`, go to **Settings →
Opening files → Web links**. Under **Links for everyone**, add the path prefix
`/media` and web address `https://files.example.net/media`, then press **Add**.

Users can now choose **Open in browser** or **Open web folder in browser** on
matching results. The file service handles its own access permissions. See
[Web links](docs/deployment.md#web-links) for seed-file configuration.

## Local search

Add the directory containing the binaries to your PATH, or invoke them by
their full paths. Start the desktop app (`locate64-gui`) and add a Database in
Settings, or create
`~/.config/locate64/config.toml` on Linux:

```toml
[databases.home]
[[databases.home.roots]]
scan_path = "/home/me"
exclude = ["**/node_modules", "**/.git", "**/.cache"]
```

```sh
locate64 update
locate64 search 'holiday *.jpg'
locate64 search '*.mkv size:>1G modified:2024 -sample'
locate64 errors home          # paths the last Update could not read
locate64 schedule install --daily 03:00
```

When an Update could not read some paths, **Show all…** under its errors opens
the whole list, grouped by message and folder, with a filter and **Copy all**.
The desktop app has it in Settings; in the web app, an Admin finds it in the
Update history.

The CLI also supports a remote Server:

```sh
locate64 remote login https://locate.example.com
locate64 remote search '*.mkv'
locate64 remote sync media
```

See the [query language](docs/design.md#4-query-language) for filters, globs,
regular expressions and more.

## Screenshots

| Native desktop app (light theme) | Web app (dark theme) |
|---|---|
| [![Desktop search with thumbnails and preview](docs/screenshots/desktop-search.png)](docs/screenshots/desktop-search.png) | [![Web search in dark mode](docs/screenshots/web-search.png)](docs/screenshots/web-search.png) |

## Documentation

- [Deployment](docs/deployment.md) — run, configure and upgrade the Server.
- [Configuration reference](docs/environment.md) — environment variables, TOML keys and CLI options.
- [Reverse proxy examples](examples/README.md) and [authentik SSO](docs/sso-authentik.md).
- [Design](docs/design.md), [domain vocabulary](CONTEXT.md), [architecture decisions](docs/adr/)
  and [benchmarks](docs/benchmarks.md).

MIT OR Apache-2.0.
