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
your users know:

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

From the command line:

```sh
locate64 remote login https://locate.example.com
locate64 remote search '*.mkv size:>1G'
locate64 remote sync                 # keep Synced indexes for offline search
```

[docs/deployment.md](docs/deployment.md) covers the details: every
`LOCATE64_*` setting, the seed file, base paths, Traefik/Caddy/nginx examples
(in [examples/](examples/)), trusted proxies and header auth, guest access,
OIDC, the self-signed certificate, `PUID`/`PGID`, the `-ffmpeg` image variant
for video thumbnails, and running on bare metal under systemd.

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

You need Rust 1.88 or later. The web app also needs Node and `wasm-bindgen`.

```sh
cargo build --release -p locate64-cli     # the locate64 binary (CLI + Server)
cargo build --release -p locate64-gui     # the desktop app
```

The Server embeds `web/dist` when that directory exists. Build the web app
first if you want it, otherwise the Server answers the API only:

```sh
cd web && npm ci && npm run build          # builds locate64-wasm, then the Svelte app
```

See [web/README.md](web/README.md) for the contract between the bundle and the
Server.

## Documentation

- [CONTEXT.md](CONTEXT.md): the project's vocabulary (Database, Root, Entry,
  Index, Update, Hit and so on)
- [docs/design.md](docs/design.md): scope, architecture, Index format, query
  language, Server and clients
- [docs/deployment.md](docs/deployment.md): running the Server
- [docs/adr/](docs/adr/): architecture decisions
- [docs/benchmarks.md](docs/benchmarks.md): search and Update performance

## License

MIT OR Apache-2.0.
