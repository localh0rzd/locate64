# Deploying the Server

How to run `locate64 serve` in Docker, behind a reverse proxy, and on bare
metal as a Service on Linux and Windows. Terms follow [CONTEXT.md](../CONTEXT.md). Every setting is
a `LOCATE64_*` environment variable, which wins over the same setting in the
optional seed file (`locate64 serve --config FILE`, TOML; the key is the
variable's name without the prefix, in lower case, e.g. `trusted_proxies`). An
empty variable counts as unset.
[environment.md](environment.md) lists every variable with its default.

The compose files and snippets below are copied from [examples/](../examples/),
which `scripts/proxy-tests.sh` runs in CI; the systemd unit is
[examples/systemd/locate64-server.service](../examples/systemd/locate64-server.service),
checked by `scripts/verify-systemd-unit.sh` in CI. A Service reads only its seed
file, see [Run as a Service](#run-as-a-service).

- [Docker](#docker)
- [Databases, Roots and Published paths](#databases-roots-and-published-paths)
- [Base path](#base-path)
- [Reverse proxy](#reverse-proxy)
- [Trusted proxies and the trusted auth header](#trusted-proxies-and-the-trusted-auth-header)
- [Guest access](#guest-access)
- [Public URL](#public-url)
- [OIDC sign-in](#oidc-sign-in)
- [Reach it from outside with a Cloudflare Tunnel](#reach-it-from-outside-with-a-cloudflare-tunnel)
- [The self-signed certificate](#the-self-signed-certificate)
- [Releases](#releases)
- [Run as a Service](#run-as-a-service) (Linux and Windows, and the hand-written systemd unit)

## Docker

The image runs `locate64 serve` with `LOCATE64_TLS=off` (plain HTTP, for a
proxy that terminates TLS), `LOCATE64_BIND=0.0.0.0:26464`,
`LOCATE64_DATA_DIR=/config` and `LOCATE64_TRUSTED_PROXIES=172.16.0.0/12`, and
exposes port 26464. `/config` is a volume: the Server's SQLite state, the
Indexes, the thumbnail cache and a self-signed certificate (if used) live
there, so keep it on a named volume or a bind mount or they are lost with the
container.

```yaml
services:
  locate64:
    image: ${LOCATE64_IMAGE:-locate64:latest}
    stop_grace_period: 30s
    environment:
      LOCATE64_ADMIN_PASSWORD: ${LOCATE64_ADMIN_PASSWORD:?set LOCATE64_ADMIN_PASSWORD}
    volumes:
      - config:/config
      # - /srv/photos:/data/photos:ro
volumes:
  config:
```

(Adapted from the `locate64` service in `examples/*/compose.yaml`, without the
proxy settings.)

- **Video thumbnails: the `-ffmpeg` variant.** The plain image has no ffmpeg,
  so video files get no thumbnail (the Server logs
  `ffmpeg: not found or not working ...` once at start-up). The `-ffmpeg` tag
  (see [Container images](#container-images)) is the same image plus ffmpeg at
  `/usr/local/bin/ffmpeg` (about 317 MB against about 86 MB for the plain image on amd64;
  estimated: the previous sizes plus the 40 MB cloudflared binary, to be
  measured again at the next image build). It turns video thumbnails on, and start-up logs
  `ffmpeg: <path>`; the Server behaves the same otherwise. Build it from the
  Dockerfile with `--target ffmpeg`. Its base is `distroless/cc-debian12` (glibc,
  still no shell) rather than `distroless/static`, because this ffmpeg links
  glibc dynamically.
  The ffmpeg is the LGPL build of the FFmpeg 8.1 branch
  (commit `n8.1.3-27-g8dca1586f4`) from BtbN/FFmpeg-Builds
  (<https://github.com/BtbN/FFmpeg-Builds>), taken from the release
  `autobuild-2026-10-31-12-59` (a month-end autobuild, which BtbN keeps) and
  verified by SHA-256 in the Dockerfile for amd64 and arm64. The checksum
  guarantees integrity, not availability: if the asset is ever removed the build
  fails and the Dockerfile needs a newer release and checksums. FFmpeg's source
  is at <https://github.com/FFmpeg/FFmpeg> (tag `n8.1.3`, plus the commits up
  to `8dca1586f4`). It is licensed under the LGPLv2.1 or later; the image
  carries the licence text and the source reference in `/usr/share/doc/ffmpeg/`
  (`LICENSE.txt`, `SOURCE`; the archive has no other licence files). The Server
  only runs it as a separate process.
- **cloudflared is in both images.** `/usr/local/bin/cloudflared` (release
  2026.12.0, Apache-2.0, pinned by SHA-256 per architecture in the Dockerfile;
  the licence text and source reference are in `/usr/share/doc/cloudflared/`)
  is what the Server starts when `LOCATE64_TUNNEL_TOKEN` is set; it is on the
  Server's `PATH`, so no setting is needed. The image does not expose any port for it:
  it only connects out, and the Server listens for it on loopback inside the
  container. Without a token it is never started.
- **Stop timeout of at least 30 seconds.** On `docker stop` the Server stops
  accepting connections, lets in-progress requests and Updates finish for
  `LOCATE64_SHUTDOWN_GRACE_SECONDS` (default 10) and exits. The stop timeout is
  the ceiling after which Docker kills the container, and its own default is 10
  seconds, which leaves no room for the grace. Use `docker stop -t 30`, or
  `stop_grace_period: 30s` in compose (as the examples do), and keep the grace
  below it. The Server is PID 1 and gets SIGTERM; it passes SIGTERM on to
  cloudflared and waits for it within the same grace. Indexes are replaced
  atomically, so even a kill leaves a consistent Index, but the running Update
  is lost.
- **Without a proxy, narrow the trusted proxies.** The image default
  `LOCATE64_TRUSTED_PROXIES=172.16.0.0/12` covers every Docker bridge,
  including the gateway that clients of a published port appear to come from.
  The Server then believes their `X-Forwarded-For`, so a client can pick the
  address that per-address rate limits and audit records see. Without a proxy
  set the variable to a single space, which trusts nobody (an empty value
  counts as unset and leaves the default), or to the proxy's own address (see
  [below](#trusted-proxies-and-the-trusted-auth-header)).
- **User.** By default the Server starts as root only to drop to the distroless
  `nonroot` user (65532) before it opens anything; `/config` must then be
  writable by 65532. With `PUID` and `PGID` both set it makes `/config` owned
  by that user and group first, and runs as them. `docker run --user ...` skips
  the drop. A `PUID` or `PGID` of 0 keeps root and prints a warning.
- **Health.** The image's `HEALTHCHECK` runs `locate64 healthcheck`, which asks
  `/healthz` using the same `LOCATE64_*` settings (scheme, address, base path).
- **The first Admin.** Set `LOCATE64_ADMIN_PASSWORD` (it is applied on every
  start, so a password changed through the API is reverted by the next restart;
  remove the variable to let the stored one stand). Without it the Server
  prints `Admin setup token (one-time): ...` to its log until a password is
  set. The web app shows a setup page for it (paste the token, choose the
  password twice; you are signed in as the Admin); without a browser, call
  `POST /api/v1/setup/admin-password` with `{"token": ..., "password": ...}`.
  The setup page appears while `GET /api/v1/server-info` says
  `setup_required` (the Admin has no password); "Sign in instead" leads to the
  normal sign-in page. When the Admin already has
  a password it logs `Admin password is already set; no setup step needed`
  instead (`locate64 service install` reads both lines).
- **Logs** (operational messages and one JSON audit line per event) go to
  stderr: `docker logs`.

## Databases, Roots and Published paths

A Database names one or more Roots. Inside a container a Root's **Scan path**
is where the Server reads it (`/data/...`); its **Published path** is what Users
see and what Remap rules start from (`/srv/...`, the path Users know, e.g. the NAS path). Mount
each Root read-only.

```sh
docker run -d --name locate64 -p 127.0.0.1:26464:26464 \
  -v /srv/photos:/data/photos:ro -v locate64-config:/config \
  -e LOCATE64_ADMIN_PASSWORD=change-me \
  -e 'LOCATE64_TRUSTED_PROXIES= ' \
  -e LOCATE64_DATABASES=photos \
  -e 'LOCATE64_DATABASE_PHOTOS_ROOTS=/data/photos=/srv/photos' \
  locate64:latest
```

(Adapted from `scripts/docker-smoke.sh`, which runs the same variables against
a fixture Root. The single space after `=` in `LOCATE64_TRUSTED_PROXIES` trusts
nobody; see above.)

- `LOCATE64_DATABASES` lists the Database names (comma-separated) to define
  from the environment; each gets `LOCATE64_DATABASE_<NAME>_ROOTS`, where
  `<NAME>` is upper case with every character that is not a letter or digit
  turned into `_`.
- `_ROOTS` is a `;`-separated list of `scan[=published]`. Without `=published`
  the Published path is the Scan path. Paths containing `=` or `;` cannot be
  written this way; use the seed file.
- Optional per Database: `_EXCLUDE` (comma-separated globs for every Root),
  `_TRANSFORM`, `_ONE_FILESYSTEM`, and `_SCHEDULE` (`every <n>m|h|d` or a
  five-field cron expression in UTC, e.g. `every 6h`) for automatic Updates.
  `LOCATE64_EXCLUDE` is the Global exclusion list;
  `LOCATE64_MAX_CONCURRENT_UPDATES` (default 2) limits Updates at once.
- Databases defined this way are stored on start; Admins can also manage
  Databases in the web app and the Admin API.
- `web_links` in the seed file (no variable) states the Admin's **Web links**;
  see [Web links](#web-links). Unlike the other seed keys, a stated list is
  stored only when it differs from the list the seed last applied, so an
  Admin's later edit in the Admin API survives a restart with the seed
  unchanged; change the seed's list and the next start replaces the stored one.

## Web links

A **Web link** says where a web file server (copyparty, nginx autoindex and
the like) serves a Published path, so a Hit under it can be opened in a
browser by someone who has no mount. Example: the Database's Root has the
Published path `/media`, and copyparty serves the same folder at
`https://files.example.net/media`. Put this in the seed file:

```toml
web_links = [{ prefix = "/media", url = "https://files.example.net/media" }]
```

A Hit at `/media/Holiday pics/beach #1.jpg` then carries the `web_link`
`https://files.example.net/media/Holiday%20pics/beach%20%231.jpg`. Each
segment after the prefix is percent-encoded. The same Hit also carries the
`web_folder_link`
`https://files.example.net/media/Holiday%20pics/`, the address of its folder.
(The Server's test suite loads exactly this line and checks both addresses.)

- **The Admin's links** apply to everyone, the Guest included. Set them in
  the seed file (no environment variable; see the note under
  [Databases, Roots and Published paths](#databases-roots-and-published-paths)
  for how a seeded list and later edits interact) or with
  `PUT /api/v1/admin/web-links`.
- **A User's own links** are seen only by that User, and win over the
  Admin's for the same prefix. `PUT /api/v1/web-links/own` sets them; the
  Guest has none.
- **Which link:** the longest prefix that matches whole path segments wins
  (`/media` does not match `/mediathek`); `/` matches everything.
- **A prefix** is an absolute Published path; a **URL** is absolute `http` or
  `https`, with no query, fragment, spaces or login.
- **Name-only Hits get the link too.** A Hit the viewer may see only by name
  (Permission `metadata`) has its Web link like any other: `metadata` only
  stops locate64 from sending the bytes, and the web server decides who gets
  the file. So a viewer may follow a link that the web server then refuses.
- **Hits with no match have none**, and so do **local Hits** (a local Index
  or a Synced index): the rules are not exported, only the Server adds links.
- Changing a link shows in the next search; Hits of an earlier search,
  including its later pages, keep their old address.

### Web folder links

A Hit with a Web link usually also has a **Web folder link**: the address of the folder that holds it, or of the Hit itself when it is a folder. Right after "Open in browser" and "Copy web link", the row menu and the Action bar (in the desktop app and the web app) and the Preview (in the web app) offer:

- **Open web folder in browser** (Ctrl+Shift+O, Cmd+Shift+O on macOS) when exactly one Hit is selected and it has one.
- **Copy web folder link** (Ctrl+Shift+K, Cmd+Shift+K on macOS) when every selected Hit has one; it copies one line per distinct folder, in list order, so several Hits in one folder give one line.

In the web app the two keys stay the browser's while the action is not offered.

A folder gives its own address; a file or a symlink (even one pointing to a folder) gives the address of the folder it lies in. The address always ends in `/`. A Hit without a Web link has no Web folder link. Neither has the one case left over: a file whose Published path is exactly a link's prefix (a link with the prefix `/media/report.pdf`, say). Its folder, `/media`, lies outside that link, so the file gets a Web folder link only if another link covers `/media`; otherwise `web_folder_link` is absent and the two actions are not offered.

## Logging

The Server logs through `tracing` (ADR-0015): one line per event on stderr,
starting with a UTC timestamp (none under systemd, where `JOURNAL_STREAM` is
set and the journal adds one) and then the message; there is no level column,
and a dependency's line starts with its module (`hyper::proto: ...`). The Windows Service writes `serve.log` in the
data directory instead, with the stamp format of `update.log`. The default level
is info. The setup token line is logged as a warning, so `-q` still shows it.

- `locate64 -v serve` shows debug events, `-vv` trace events (and what the
  dependencies log), `-q` only warnings and errors.
- `LOCATE64_LOG` or `log_level` in the seed file sets a level (`debug`, for
  our crates alone) or a filter (`debug,hyper=info`, taken as written). Seed file, then environment, then flags, with
  the flags winning.
- Our own crates are shown at the chosen level; rustls, hyper and the OIDC
  client show only at trace or when a filter names them.
- With `-v` the Server also says why it does what it does: why the scheduler
  starts or skips an Update, each Root's start and finish with its Entry count
  and time, Export cache hits, builds and evictions, each successful sign-in
  with its method (password, OIDC, auth header, sign-in link) and each
  Guest's first request, which Access rules and Rule set apply to a User on
  their first request, and how every setting was resolved, layer by layer
  (default, seed file, variable, flag), for example `bind: default
  127.0.0.1:26464, seed file 0.0.0.0:26464, LOCATE64_BIND unset →
  0.0.0.0:26464`. Secrets show only as `set` or `unset`; no passwords,
  tokens or session cookies are logged.

The other commands log the same way. `locate64 update` always prints the config
file and the Local data directory it uses, each with its source (`default`,
`from --config` or `from --data-dir`); a timer-driven `update --log` always
appends those two lines to `update.log` before its result line, whatever the
level. `locate64 search` prints nothing extra on stderr, because stdout carries
the Hits, and prints the same two lines only with `-v`. `-q` leaves warnings
and errors only. Warnings are stamped like every other line; two kinds of line
are not, because the GUI reads them: the final `error: ...` line of a failed
command, and the `  <path>: <message>` lines `update` prints for entries it
could not read (always shown, whatever the level).

`locate64-gui` logs the same way, to stderr only and never to a file, so start
it from a terminal to see it. It takes `-v`, `-vv` and `-q` and reads
`LOCATE64_LOG` like the CLI. Unlike the CLI it starts anyway when
`LOCATE64_LOG` does not parse: it uses the default level and logs a warning.
At startup it logs the config file and the Local data directory with their
sources, then one `Server: <url>` line per configured
Server; `-q` hides them. Its failures (a config write, an Index that cannot be
reopened, a missing file manager) are logged as errors with the text they
always had. Settings shows the Local data directory with an "Open folder"
button that opens it in the file manager (creating the folder if it is missing).

## Base path

To serve the Server under a prefix (`https://example.com/locate64/`), set
`LOCATE64_BASE_PATH=/locate64` (letters, digits, `-`, `.`, `_`, `~` between
slashes; `locate64/` and `/locate64/` mean the same). Every route, `/healthz`
included, lives under the prefix, and the web app, its `<base href>`, cookies
and the OIDC callback follow it. The Server does not answer without the prefix,
so **the proxy must keep the prefix** when it forwards: do not use
`strip_prefix` (Traefik), `handle_path` (Caddy) or a `proxy_pass` URI with a
path (nginx). Apply the header rules below to the prefixed route as well.

## Reverse proxy

Terminate TLS at the proxy; the image serves plain HTTP by default. Working
configurations for Traefik, Caddy and nginx are in
[examples/](../examples/README.md), each a compose file you run with
`docker compose -f examples/<proxy>/compose.yaml up -d` (`LOCATE64_IMAGE`,
`LOCATE64_PROXY_PORT`, `LOCATE64_ADMIN_PASSWORD`).

**Streaming.** Search results (`application/x-ndjson`) and event streams
(`text/event-stream`) must reach the client as the Server writes them. The
Server sends `X-Accel-Buffering: no` on both, and the examples switch buffering
off explicitly:

Caddy:

```
reverse_proxy locate64:26464 {
	flush_interval -1
}
```

nginx:

```
proxy_http_version 1.1;
proxy_set_header Connection "";
proxy_buffering off;
proxy_request_buffering off;
# An event stream can be quiet for a while (keepalive every 15 s).
proxy_read_timeout 1h;
```

Traefik flushes streaming responses on its own. An event stream is silent for
at most `LOCATE64_SSE_KEEPALIVE_SECONDS` (default 15) before a keepalive
comment, so a proxy idle timeout above that is enough.

Also pass the client address and scheme (nginx: `proxy_set_header
X-Forwarded-For $remote_addr;` and `X-Forwarded-Proto $scheme`). The Server
reads both only from a trusted proxy: `X-Forwarded-For` for rate limits and
audit records, and `X-Forwarded-Proto: https` to mark its cookies `Secure`, so
a browser never sends the session cookie over plain HTTP. Caddy and Traefik
send both on their own. Also send `Strict-Transport-Security` from the proxy.

## Trusted proxies and the trusted auth header

A forward-auth proxy (Authelia, Authentik, oauth2-proxy, ...) can sign Users in
for the Server: set `LOCATE64_TRUSTED_HEADER=Remote-User` (the header's name)
and the Server takes the User's name from that header on requests that come
from a **trusted proxy**. `LOCATE64_TRUSTED_PROXIES` is a comma-separated list
of addresses and CIDR ranges (IPv4 or IPv6) of the peers allowed to send that
header and `X-Forwarded-For`. With the header set and no trusted proxies the
Server logs a warning and header authentication does nothing.

```yaml
    environment:
      LOCATE64_TRUSTED_HEADER: Remote-User
      # Only Traefik: narrower than the image default 172.16.0.0/12.
      LOCATE64_TRUSTED_PROXIES: 172.28.10.2
      # Uncomment to create a User on first sign-in instead of refusing them.
      # LOCATE64_TRUSTED_HEADER_AUTO_CREATE: "true"
```

> **Warning: header authentication is only as safe as the proxy.**
>
> - **Set or clear the header on every route.** If the proxy lets a
>   client-supplied `Remote-User` through on any route, the client is any User,
>   including the Admin: the header value `admin` is the Admin, and names match
>   case-sensitively. Traefik removes the incoming header and replaces it with
>   the forward-auth answer; Caddy `header_up -Remote-User` and nginx
>   `proxy_set_header Remote-User "";` delete it. When you add a route or a
>   `location`, repeat the line there.
> - **Trust only the proxy.** The image default `172.16.0.0/12` covers every
>   Docker bridge, including the gateway that clients of a published port
>   appear to come from, so with it a client can forge the header and
>   `X-Forwarded-For`. Narrow `LOCATE64_TRUSTED_PROXIES` to the proxy's own
>   address (the examples pin it with a fixed `ipv4_address` and subnet; if a
>   subnet overlaps a network on your host, change the subnet, the address and
>   the variable together). Set it with the variable, not the seed file: in
>   Docker the image's default overrides a seed-file key.
> - **Never publish the Server's port (26464)** while header auth is on; only
>   the proxy's port.
> - An empty `LOCATE64_TRUSTED_PROXIES` counts as unset, so the seed file
>   decides (with no file key nobody is trusted). A whitespace-only variable or
>   `trusted_proxies = ""` trusts nobody. An empty entry in a non-empty list is
>   an error.

`scripts/proxy-tests.sh` checks all of this: a forged `Remote-User` never
reaches the Server through any of the three proxies (on `/api/v1/user`,
`/api/v1/admin/metrics`, search and events), the header is accepted from the
proxy, and the same header sent straight to the container port is refused.

With [guest access](#guest-access) on, a request without the header is the
Guest, not a 401.

A header User who does not exist is refused unless
`LOCATE64_TRUSTED_HEADER_AUTO_CREATE` is true, which creates them on first
request. The Traefik example's `auth` service is a stub that names everyone
`demo`, which therefore refuses everybody until you wire in a real identity
provider (Caddy's and nginx's forward-auth blocks are commented out in
`examples/caddy/Caddyfile` and `examples/nginx/locate64.conf` for the same
reason).

**CSRF header for clients behind forward-auth.** Requests authenticated by the
trusted header are ambient credentials like a session cookie, so every unsafe
request (POST, PATCH, DELETE) must carry the `x-locate64-csrf` header with any
non-empty value, or the Server answers 403 `csrf_header_required`. The web app
sends it itself. A script or other non-browser client behind forward-auth must
add it, e.g. `curl -X POST -H 'x-locate64-csrf: 1' ...`. Requests with a bearer
API token (`Authorization: Bearer ...`) are exempt.

## Guest access

Searching and browsing need a signed-in User by default (`/healthz`,
`/api/v1/version` and `/api/v1/server-info` are public). With guest access
**on**, a request with no credentials (no trusted header, session cookie or
token) is served as the **Guest**: a built-in principal that cannot sign in
and has Access rules like any User. A bad cookie or token is still 401 and
never becomes the Guest. Signed-in Users are unaffected. The Guest can search,
list Databases, and preview or download content (if its rules grant
`content`); it cannot use tokens, account Saved searches, the settings and
Admin API, or sync Databases for offline search.

- **The switch.** Off by default. Set `LOCATE64_GUEST_ACCESS` (`on`/`off`,
  also `true`/`false`, `yes`/`no`, `1`/`0`) or `guest_access` in the seed file
  and it is stored on every start and **locks** the switch: the Admin's `PUT
  /api/v1/admin/settings/guest-access` answers 409 `locked`, and the web
  settings page says it is set by the seed file or an environment variable.
  Removing the variable only unlocks the switch: the last stored value stays,
  so guest access stays on until you set `off` or use the switch. Without
  either setting, an Admin turns it on and off in the web app (Settings,
  Administration, "Guest access") with no restart. Turning it off at once
  ends everything the Guest has open (event streams, searches in flight,
  downloads) while signed-in Users' keep running; later requests without
  credentials get 401.
- **The Guest sees nothing until you grant it Access rules.** Switching it on
  by mistake exposes nothing, and the switch shows "Guest can see nothing yet"
  while guest access is on and no rule lets the Guest see anything (a deny
  rule does not clear it). In Settings, Administration, "Access rules", pick
  "Guest" (first in the list) and add allow or deny rules for `metadata` or
  `content` on a subtree or a whole Database, as for a User. Over the API
  these are `/api/v1/guest/rules` and `/api/v1/guest/effective-rules` (Admin
  only). While the Guest sees at least one Database, the web app opens
  straight into the search window instead of the sign-in page, with a "Sign
  in" button.
- **A viewer's own rules** are at `GET /api/v1/user/effective-rules`, with
  an optional `?database=`, for a signed-in User or, with guest access on,
  the Guest. The answer has the Admin endpoints' shape, but lists only the
  Databases the viewer can see (naming a hidden one is an `unknown_database`
  400, as for an unknown name) and only deny paths inside their allowed
  subtrees, so no path outside their rules appears.
- **`LOCATE64_SERVER_NAME`** is the name the public `GET /api/v1/server-info`
  reports, which the web app shows in its header. Unset, it is `null` and the
  header shows "locate64". The same response says whether guest access is on and
  whether the Guest can see anything.
- **Limits per address**, for the Guest only (an IPv6 /64 counts as one
  address; behind a proxy the address is the one `X-Forwarded-For` names, and
  only a trusted proxy's is believed):

  | Variable | Default | Limits |
  |---|---|---|
  | `LOCATE64_GUEST_SEARCHES_PER_MINUTE` | 60 | new searches (not page fetches) |
  | `LOCATE64_GUEST_STREAMS` | 2 | streaming searches open at once |
  | `LOCATE64_GUEST_CONTENT_BYTES_PER_MINUTE` | 268435456 (256 MiB) | bytes of previews, thumbnails and downloads |

  `0` turns a limit off. Over a limit the answer is 429 `rate_limited` with
  `Retry-After`, and the audit log records it at most once a minute per
  address. A response is served while any content budget is left, so one file
  may overdraw it; the budget is then charged for what is sent, in the minute
  it is sent, and this limit never cuts a running download. Bytes reserved
  for a download the client abandons are given back. While a file larger than
  what is left is open it has reserved all that is left, so other previews,
  thumbnails and downloads from that address get 429 until it ends or the
  window does. Two more limits count per address for the Guest even when
  `LOCATE64_GUEST_STREAMS` is `0`: `LOCATE64_SSE_MAX_STREAMS_PER_USER` for
  event streams (default 8) and `LOCATE64_MAX_CONCURRENT_SEARCHES_PER_USER`
  (default 4; 429 `too_many_searches`).
- **Audit.** Content reads, previews, newly made thumbnails and refusals are
  recorded with `"user": null`, `"guest": true` and the client address;
  searches, the Databases list and event streams are not.
- **Clients.** The GUI offers "Continue as guest" when you add a Server that
  allows it. `locate64 remote login URL --guest` records the Server without a
  token, and `locate64 remote search --url URL` searches as the Guest when
  that URL is not stored.

> **Warning: behind a forward-auth proxy, unauthenticated requests become
> Guest requests.** With `LOCATE64_TRUSTED_HEADER` set and guest access on, a
> request with no session cookie or token and no usable header is the Guest:
> the header is missing or empty, or the request came from a peer not in
> `LOCATE64_TRUSTED_PROXIES`. So any path the proxy leaves open (a bypass
> rule, a health check, a route without the auth middleware) reaches the
> Server as the Guest and sees whatever the Guest's Access rules grant. Keep
> the Guest's rules empty, or turn guest access off, unless every such path
> is meant to be public. A header naming an unknown User is a 401, unless
> `LOCATE64_TRUSTED_HEADER_AUTO_CREATE` is on, which creates them.

## Synced indexes and the Export cache

The Exports that Synced indexes download are cached on disk, per Rule set
and version, up to `LOCATE64_EXPORT_CACHE_BYTES` (seed key
`export_cache_bytes`, default 2147483648 = 2 GiB of stored Chunk bytes). The
least recently used Rule sets are evicted first. A 10M-Entry Database costs
about 0.75 GB per Rule set over three retained versions (72 MB at 1M); raise
it with many restricted Rule sets.

## Public URL

The Public URL is the complete address people use to reach the web UI,
nothing appended: scheme, host, port and any path, e.g.
`https://example.com/files` (a proxy may publish the Server under a different
path than its own base path). It is used for the links people copy (Hit
links), for sign-in links and for the OIDC callback
(`<Public URL>/api/v1/oidc/callback`; `LOCATE64_OIDC_REDIRECT_URL` still
wins). Clients read it from the public `GET /api/v1/version` as `public_url`
(`null` when unset). Without one, the web UI uses the address in the browser
and the desktop app the Server address it is connected to; the OIDC callback
then uses the address of the login request.

Set `LOCATE64_PUBLIC_URL` or `public_url` in the seed file, or an Admin sets
it in Settings, Server. Only `http` and `https` are accepted, without a query
or fragment; a trailing slash is trimmed. An `http` address is accepted with a
warning, since links over http can't be copied with one click on other
machines. A seed value is stored on every start and **locks** the setting
(`PUT /api/v1/admin/settings/public-url` answers 409 `locked`).

The old `LOCATE64_OIDC_EXTERNAL_URL` / `oidc_external_url` is still read as
an alias: its value plus the base path becomes the Public URL, so existing
setups behave as before. When both are set, `public_url` wins.

## OIDC sign-in

OIDC sign-in is off until `LOCATE64_OIDC_ISSUER` (the provider's issuer URL;
the Server reads its `/.well-known/openid-configuration`) is set, which then
also needs `LOCATE64_OIDC_CLIENT_ID`; the callback is on the
[Public URL](#public-url), or the address of the login request when none is
set.
Sign-in starts at `GET <base path>/api/v1/oidc/login`.

With OIDC on, the web UI sends the browser straight to the provider wherever it
would show the sign-in page, and the sign-in lands back where the User was (a
Hit link included). Only the admin group (`LOCATE64_OIDC_ADMIN_GROUP`) signs in
as the Admin through OIDC; the address `<base path>/?sign-in=password` always
shows the password form (nothing in the web UI links to it). After signing out,
and after a failed OIDC sign-in, the web UI does not redirect by itself (the
provider would sign the User straight back in): it shows one "Sign in" button. A
browser sign-in that fails (provider unreachable, too many sign-ins under way,
denied, User not allowed, bad ID token) redirects to
`<base path>/?sign-in-error=<code>` (for example `oidc_user_not_allowed`), and the web
UI shows a short message there; the failure is logged and audited as before. A
callback with a missing, unknown or spent state keeps its JSON answer.

| Variable | Meaning |
|---|---|
| `LOCATE64_OIDC_ISSUER` | The issuer URL; switches OIDC on. |
| `LOCATE64_OIDC_CLIENT_ID` | The client id registered with the provider. |
| `LOCATE64_OIDC_CLIENT_SECRET` | The client secret; leave unset for a public client. Never logged. |
| `LOCATE64_OIDC_EXTERNAL_URL` | Old name of the [Public URL](#public-url), still read as an alias: its value plus the base path becomes the Public URL (`LOCATE64_PUBLIC_URL` wins when both are set). |
| `LOCATE64_OIDC_REDIRECT_URL` | The whole redirect URL for the callback alone; wins over the Public URL. |
| `LOCATE64_OIDC_SCOPES` | Extra scopes, space or comma separated; `openid` is always requested. |
| `LOCATE64_OIDC_USER_CLAIM` | The ID token claim that names the User: `sub` (default), `email` (accepted only when the provider marks it verified) or `preferred_username`. |
| `LOCATE64_OIDC_ADMIN_GROUP` | A group name: a sign-in whose verified ID token has a `groups` claim, an array of strings, holding exactly this name is the Admin (see below). Unset or empty: no group does. |
| `LOCATE64_OIDC_AUTO_CREATE` | Create a User on first sign-in instead of refusing (default false). |
| `LOCATE64_OIDC_CA_FILE` | PEM file of extra CA certificates, for a provider behind a private CA. |
| `LOCATE64_OIDC_ALLOW_HTTP` | Allow an `http` issuer and endpoints (default false). |
| `LOCATE64_OIDC_PROVIDER_LOGOUT` | Signing out of the web UI also ends the provider's session (default true; see below). `false` ends only the Server's session. |

Step by step for authentik: [SSO with authentik](sso-authentik.md).

Register this redirect URL with the provider:
`<Public URL>/api/v1/oidc/callback`, for example
`https://files.example.com/locate64/api/v1/oidc/callback` (or exactly the
`LOCATE64_OIDC_REDIRECT_URL` you set).

Caveats:

- **Provider logout.** By default, signing out of a web session that came from
  an OIDC sign-in also ends the provider's own session, so the next **Sign in**
  asks for credentials instead of signing the User straight back in (on a
  shared browser anyone could be). The Server ends its session, then the web
  UI wipes this browser's local data and goes to the provider's
  `end_session_endpoint` (OIDC RP-Initiated Logout 1.0) with `id_token_hint`
  (the ID token, kept with the session and dropped with it; never logged or
  audited) and `client_id`, but no `post_logout_redirect_uri`:
  the browser stays on the provider's own "logged out" page (authentik's offers
  to log back in or to log out of authentik too), and nothing needs
  registering at the provider. It needs a provider that announces an `end_session_endpoint` in its
  discovery document (an unusable one, such as `http` off loopback, is ignored
  with a warning in the log), and is skipped when the provider cannot be asked
  at sign-out: the local sign-out always succeeds. Set
  `LOCATE64_OIDC_PROVIDER_LOGOUT=false` to end only the Server's session. The
  start-up summary says whether it is on. The desktop app's and native
  clients' sessions are unchanged.
- Only **RS256**-signed ID tokens are accepted.
- The issuer and every endpoint it announces must be `https`, unless on a
  loopback host or `LOCATE64_OIDC_ALLOW_HTTP` is set.
- The image has no system CA bundle (the Server trusts its bundled web roots).
  A provider behind a private CA needs `LOCATE64_OIDC_CA_FILE` pointing at a PEM
  file mounted into the container, e.g. `-v ./ca.pem:/etc/locate64/ca.pem:ro`
  with `LOCATE64_OIDC_CA_FILE=/etc/locate64/ca.pem`.
- **Claim choice.** `sub` is stable and cannot be chosen by the User. A verified
  `email` is safe too. Use `preferred_username` only where Users cannot choose
  or change it: whoever holds a name signs in as that User. Names match
  case-sensitively and no *name* signs in as the Admin: an ID token that maps
  to the name `admin` is refused, whether the admin group is set or not.
- **Admin group.** With `LOCATE64_OIDC_ADMIN_GROUP` set, a sign-in whose ID
  token has a `groups` claim (an array of strings) containing exactly that name
  (case-sensitive) is the Admin, in the web UI and for the desktop app's
  sign-in (which then gets an Admin API token). The group is not looked up as a
  User and nothing is created. The provider has to put `groups` in the ID token
  (in authentik, the `profile` scope; some providers need a mapping or a scope
  such as `groups`, see `LOCATE64_OIDC_SCOPES`); a token without it, or with
  another group, is mapped by name as usual. The operator configures the
  provider, so a group assigned there is trusted: put only the people who may
  administer locate64 in it. The sign-in is audited and logged as the Admin
  through OIDC, naming the group, the token's `sub` and its
  `preferred_username` when present, so it is clear which provider account it
  was. While the Admin has no password yet, such a sign-in is refused
  (`oidc_setup_required`, audited and logged; the web UI says to finish the
  setup first), so the setup token cannot be bypassed. Removing someone from
  the group does not end an Admin session or API token they already have:
  revoke them in Settings or change the Admin password.
- Run with `--insecure-http` (or the image's `LOCATE64_TLS=off`) behind a
  TLS-terminating proxy, the session cookie and the short-lived OIDC binding
  cookie lack `Secure`, because the Server cannot see the HTTPS. The same holds
  for the built-in sign-in.
- The number of pending logins is capped globally: an attacker with many source
  addresses can make `GET /api/v1/oidc/login` answer 429. Password sign-in is
  unaffected.
- Do not share the Server's cookie domain with untrusted subdomains. The OIDC
  binding cookie cannot use the `__Host-` prefix (its path is the callback
  route), so a sibling subdomain could set it.

## Reach it from outside with a Cloudflare Tunnel

A Cloudflare Tunnel makes the web UI reachable from the internet without
opening a port in your firewall or router. The Server starts `cloudflared`,
Cloudflare's connector, which connects **outward** to Cloudflare and carries
requests for your address back to the Server. You need a Cloudflare account
and a domain whose DNS Cloudflare serves. The Server needs no public address;
`cloudflared` needs outgoing connections to Cloudflare (port 7844, TCP and
UDP; see Cloudflare's firewall page) and to `https://<team>/cdn-cgi/access/certs` if you use
Cloudflare Access.

**Status: untested against Cloudflare itself.** The Tunnel is tested with a
stand-in `cloudflared` and with signed test tokens. A hand check with a real
tunnel and a real Cloudflare Access application is still to be done (ticket
cloudflare-tunnel/09). Until then, read this section as what the code does,
and expect small differences in Cloudflare's dashboard. The menu paths and
names below ("Zero Trust, Networks, Tunnels", type "Cloudflared", "public
hostname", "Application Audience (AUD) Tag") are names as of December 2026;
Cloudflare's dashboard changes.

What becomes public: the whole web UI and API at the Public URL, as if you had
published the Server's port. Cloudflare ends TLS for your address, so it can
see the traffic, including passwords and file names. Protect it with a strong
Admin password and, better, Cloudflare Access (below).

Only **named** tunnels work (the ones with a token). Quick tunnels
(`trycloudflare.com`) are not supported: their address changes at every start
and event streams do not work through them.

### 1. Create the tunnel

1. In the Cloudflare dashboard open Zero Trust, Networks, Tunnels, and create
   a tunnel of type **Cloudflared**. Name it.
2. On the page that shows install commands, copy the **token**: the long
   string after `--token` (or `service install`). Do not run those commands;
   the Server runs `cloudflared` itself. The token is a secret: whoever has it
   can run your tunnel.
3. Add a **public hostname** (an application route): the hostname you want,
   such as `files.example.com`, and as its service the type **HTTP** with URL
   `http://localhost:26465` (the **Service URL**). That is the Server's tunnel
   port, `LOCATE64_TUNNEL_BIND`, default `127.0.0.1:26465`. The Server and
   `cloudflared` run on the same machine (or in the same container), so
   `localhost` is right. Do not change the Server's default tunnel port once a
   Tunnel uses it: the address is typed into Cloudflare's dashboard, not into
   the Server. It takes loopback addresses only; any other is a start error.
4. Turn **Always Use HTTPS** on for the domain (SSL/TLS, Edge Certificates).
   The Tunnel marks every cookie `Secure`, so a page opened over plain HTTP
   cannot sign in.
5. Turn off Cloudflare features that add scripts to pages: Rocket Loader,
   Email Address Obfuscation, Web Analytics (the automatic beacon), and
   similar. The web UI's Content-Security-Policy allows only its own scripts
   and blocks them, so they only fill the browser console with errors, and
   Rocket Loader can break the page.

### 2. Give the Server the token and the Public URL

Set these where the Server reads its settings (Docker: environment; Service:
the seed file, whose key is the variable's name without the prefix, in lower
case; see [environment.md](environment.md)). None can be changed in the web UI, and
a change needs a restart.

| Variable | Seed key | Meaning |
|---|---|---|
| `LOCATE64_TUNNEL_TOKEN` | `tunnel_token` | The token. Setting it turns the Tunnel on. A secret, shown only as set or unset |
| `LOCATE64_TUNNEL_BIND` | `tunnel_bind` | The tunnel port, default `127.0.0.1:26465` |
| `LOCATE64_CLOUDFLARED_PATH` | `cloudflared_path` | The program, default `cloudflared` (looked up on `PATH`) |

Then set the [Public URL](#public-url) to the address from step 3, for
example `LOCATE64_PUBLIC_URL=https://files.example.com`, or in Settings,
Server. Without it, the links people copy would use whatever address their
browser had; start-up logs a warning, and Settings, Server shows it, while
the Tunnel is on and the Public URL is not set.

The Server starts `cloudflared` only when the Admin has a password and the
tunnel port is listening. Until the Admin has a password, the log says that
the Tunnel waits for it, and the one-time setup is never on the internet. Set
the password (`LOCATE64_ADMIN_PASSWORD`, or the setup page on the local
address) and the Tunnel starts at once. Setting the password on the setup
page needs no restart; a new or changed Tunnel variable does.

- **Docker.** Both images contain `cloudflared`, and no port is published:
  see [examples/cloudflare-tunnel/compose.yaml](../examples/cloudflare-tunnel/compose.yaml)
  and [the Docker notes](#docker). Use a stop timeout of 30 s.
- **Linux and Windows.** Install `cloudflared` from Cloudflare's downloads so
  that the Service finds it, or set `cloudflared_path`; put `tunnel_token` in
  the seed file. [The Tunnel in a Service](#the-tunnel-in-a-service) covers the
  Service's `PATH`, the hardened unit and the Job Object, and is not repeated
  here. To try it by hand: `LOCATE64_TUNNEL_TOKEN=... locate64 serve`.

### See that it works

Settings, Server shows the Tunnel's state read-only, as the Admin. The same
is `GET /api/v1/admin/tunnel` (Admin only):

```json
{"state": "connected", "error": null, "retry_at": null, "cloudflare_access": false}
```

`state` is one of `off` (no token), `waiting_for_admin_password`,
`connecting`, `connected` and `failed`. With `failed`, `error` says what went
wrong last and `retry_at` is the Unix time (seconds) of the next try.
`cloudflare_access` says whether Cloudflare Access is configured and the
Tunnel is on. It stays
`true` while the Server cannot fetch Cloudflare's keys: then every request of
the Tunnel is refused, and the state still reads `connected`. "Connected"
comes from `cloudflared`'s own readiness: at least one connection to
Cloudflare is up.

A Tunnel that fails never stops the Server: the normal port goes on serving.

### Client addresses

On the tunnel port the client's address is the one in `CF-Connecting-IP`, when
that header holds exactly one valid address (else the address of
`cloudflared`, loopback). Rate limits and audit records show it. `X-Forwarded-For`
and `LOCATE64_TRUSTED_PROXIES` play no part there, and the
[trusted auth header](#trusted-proxies-and-the-trusted-auth-header) is
ignored on the tunnel port, always, so a header sent through a Tunnel never
names a User. The normal port ignores all Cloudflare headers.

### Cloudflare Access (optional)

Cloudflare Access puts Cloudflare's own sign-in in front of the address and
tells the Server who signed in, so Users do not sign in twice. The Server
checks Cloudflare's signed token itself, so a mistake in the dashboard does
not expose it. Cloudflare Access is Cloudflare's sign-in; it is not a
locate64 Access rule (what a User may see).

1. In Zero Trust, Access, Applications, add a **self-hosted** application for
   the hostname from section 1, step 3, and a policy that lets in the people you want.
2. Note the **team domain** (`<team name>.cloudflareaccess.com`, shown in
   Cloudflare's Zero Trust settings) and the
   application's **Application Audience (AUD) Tag**.
3. Set `LOCATE64_CLOUDFLARE_ACCESS_TEAM` (`cloudflare_access_team`) and
   `LOCATE64_CLOUDFLARE_ACCESS_AUD` (`cloudflare_access_aud`). Both are
   needed, else the Server does not start. The team is a host name only: no
   `https://`, port or path. Without a tunnel token they do nothing, and the
   Server logs a warning.
4. Optionally `LOCATE64_CLOUDFLARE_ACCESS_AUTO_CREATE=true` (default
   `false`): a User is created on first sign-in instead of the person being
   unknown.

With it on, every request on the tunnel port, static files and `/healthz`
included, needs a valid `Cf-Access-Jwt-Assertion` token; otherwise the answer
is 403 `cloudflare_access_required`. The Server fetches the keys from
`https://<team>/cdn-cgi/access/certs` and keeps them for an hour. When it
cannot get any, the tunnel port refuses everything and the normal port is
unaffected. A `CF_Authorization` cookie is not read.

Who the request is, once it is past the gate, in this order:

1. A bearer token (API token), as anywhere (a bad one is 401).
2. A valid locate64 session. That is how the **Admin** gets in: sign in with
   the password, whatever Cloudflare Access calls you.
3. The User whose name equals the token's `email` claim, matched like the
   OIDC claim (see [OIDC sign-in](#oidc-sign-in)). It is never the Admin and
   never a disabled User. An unknown email is a User created when auto-create
   is on, else 401. The email is only as trustworthy as the identity provider
   of your Cloudflare Access policy: do not let an identity provider that
   anybody can register an address with into the policy. A User signed in
   this way sends the `X-Locate64-Csrf` header on unsafe requests, as with a
   session cookie.
4. The **Guest**, when [guest access](#guest-access) is on and the token has
   no `email` claim and no session cookie was sent; else 401, which shows the sign-in page.

Guest access through the Tunnel works as everywhere: the Guest is anybody
without credentials, and only what its Access rules grant is visible. With
Cloudflare Access on, the Guest has passed Cloudflare Access first. Without
it, **anybody on the internet** who knows the address is the Guest while
guest access is on.

**Sign out and switching users.** Under a session, "Sign out" ends it and the
page comes back as whoever Cloudflare Access names. Signed in by Cloudflare
Access, "Sign out" removes this browser's local data and goes to
`/cdn-cgi/access/logout` on the same host, which ends the Cloudflare Access
session. "Sign in as another user" in the account menu opens the normal
sign-in page, for the Admin and for Users with a password. The item appears
only while you are signed in by Cloudflare Access.

### Limits

- **Event streams and the 125 s limit.** Cloudflare answers 524 after 125 s
  without a byte. Event streams send a keepalive every 15 s, so they stay
  open; a streaming search sends nothing while it has found nothing, so a
  query that finds nothing for two minutes may end in a 524. Whether
  `text/event-stream` and `application/x-ndjson` are sent on at once by
  `cloudflared` was read in its source, not tested (ticket 09).
- **Desktop app and CLI.** Without Cloudflare Access they can use the Public
  URL like any other address. Behind Cloudflare Access they cannot sign in
  (that needs service tokens, which are not supported).
- Only HTTP routes of the Server. TCP, SSH and WARP routes, creating the
  tunnel through Cloudflare's API, and other tunnel providers are not
  supported.
- `cloudflared` is kept at a release Cloudflare still supports (a year);
  the Docker images carry a pinned one, see [Releases](#releases).

### Troubleshooting

All lines are in the Server's log (Docker: `docker logs`).

- `the Tunnel waits for the Admin password: ...`: set the Admin password; the
  Tunnel starts at once.
- `cloudflared not found: ...` or `cannot start cloudflared (...)`: the
  program is not on the Server's `PATH` or cannot run. Install it, or set
  `cloudflared_path` (`LOCATE64_CLOUDFLARED_PATH`). Except on Windows, the
  message says where it looked. The Server keeps serving and tries again on its own after 1 s,
  doubling up to 5 min; the delay starts over after 10 min of running.
- `cloudflared exited (...)`: the reason follows when `cloudflared` printed
  one. A wrong token shows here, and as `failed` in the status. Warnings and
  errors of `cloudflared` itself are in the log as `cloudflared: ...`; the
  token never is.
- The tunnel port is taken (another program on 26465): an error in the log,
  and the Server keeps running without the Tunnel and tries the port again
  with the same growing delays. Free the port.
- Cloudflare shows a 502 for the address: the Service URL in the dashboard is
  wrong (not `http://localhost:26465`), or the tunnel port is not listening.
- Cloudflare shows its "tunnel not connected" error page: the Server or
  `cloudflared` is not running. Check the Tunnel state in Settings.
- 403 `cloudflare_access_required` on every page, although you signed in at
  Cloudflare: the audience tag or team is wrong, the clock is off by over a
  minute, or the Server cannot fetch the keys (see the log at `-v`;
  Docker: `LOCATE64_LOG=debug`).
- `cloudflared did not stop within the shutdown grace ...; killing it` (not on
  Windows, where it is ended at once): normal after a stuck connection;
  raise `LOCATE64_SHUTDOWN_GRACE_SECONDS` if requests are cut off.

## The self-signed certificate

(Any HTTPS the Server serves itself, with this or your own certificate, uses the
post-quantum key exchange X25519MLKEM768 with clients that support it and a
classical one with the others. Behind a proxy that terminates TLS, the proxy decides.)

Without `LOCATE64_TLS=off` (or `--insecure-http`) and without
`LOCATE64_TLS_CERT` and `LOCATE64_TLS_KEY` (PEM files, set together), the
Server serves HTTPS with a self-signed certificate for `localhost`,
`127.0.0.1` and `::1`. It generates it on first run as `tls-cert.pem` and
`tls-key.pem` (the key at mode 0600) in the data directory and reuses it on
later starts. Delete both files to get a new certificate.

**The fingerprint** is printed to the Server's log, on every start, as one
line:

```
TLS certificate SHA-256 fingerprint: AB:CD:...
```

As a Service on Linux read it with `journalctl -u locate64-server`, on Windows in
`serve.log`; in Docker with
`docker logs`. (The image runs with TLS off; this concerns bare metal or an
image run without `LOCATE64_TLS=off`.) Browsers warn about the certificate;
compare the fingerprint they show with the logged one before accepting it.

**Pinning from the command line.** `locate64 remote login` pins a self-signed
certificate by its SHA-256 fingerprint on first use and refuses it later if it
changed:

```sh
locate64 remote login https://nas.example:8443               # asks you to confirm the fingerprint
locate64 remote login https://nas.example:8443 --fingerprint AB:CD:...   # no question
```

Compare what it shows with the log line. The pin is the trust anchor:
`remote login` and later commands ignore the certificate's name and chain, so a
Server reached under another name than `localhost` still works with the
generated certificate. Browsers do check the name, so for a browser on another
name use your own certificate (`LOCATE64_TLS_CERT`/`LOCATE64_TLS_KEY`) or
terminate TLS at a proxy.

`locate64 remote list` shows the stored Servers (user, signed in or out,
whether the certificate is pinned, synced Databases) without contacting them.

## Releases

Whoever tags a release copies the `## Unreleased` entries of `CHANGELOG.md` into that release's notes and moves them under the new version.

Before tagging, raise the pinned cloudflared release in the `Dockerfile`: change
`CLOUDFLARED_VERSION` (the URLs and the `SOURCE` lines follow it), the two
binary SHA-256 values (amd64 and arm64, from the release notes at
<https://github.com/cloudflare/cloudflared/releases>) and the licence SHA-256
(of `LICENSE` at the new tag), and run the image smoke test.
Cloudflare supports a cloudflared version for one year only, and the images
carry it, so an image with an old pin stops getting fixes.

Every `v*` tag publishes a GitHub Release (`.github/workflows/release.yml`)
with `locate64` archives for Windows (x86-64, `.zip`, C runtime linked
statically), macOS (x86-64, ARM64 and universal), Linux (static musl, x86-64
and ARM64) and FreeBSD (x86-64), a `SHA256SUMS` file, and a build-provenance
attestation bundle, `locate64-<tag>.intoto.jsonl`, covering every file. A tag
with a `-` in it (`v1.2.0-rc1`) is marked as a pre-release. Pull requests
touching packaging paths build every target as a dry run and never publish.
`locate64 --version` prints the version, the first 12 characters of the commit
and the target, for example
`locate64 0.1.0 (commit 1a2b3c4d5e6f, x86_64-unknown-linux-musl)`.

Verify a download (the file names carry the tag):

```sh
sha256sum --check --ignore-missing SHA256SUMS            # Linux
shasum -a 256 -c --ignore-missing SHA256SUMS             # macOS
gh attestation verify locate64-v0.1.0-x86_64-unknown-linux-musl.tar.gz --repo OWNER/locate64
# offline, with the bundle from the release:
gh attestation verify locate64-v0.1.0-x86_64-unknown-linux-musl.tar.gz \
  --repo OWNER/locate64 --bundle locate64-v0.1.0.intoto.jsonl
```

### GUI packages

Each release also carries the desktop app, with the `locate64` CLI beside
`locate64-gui` (the GUI runs every local Update with it):

| File | What it is |
|---|---|
| `locate64-gui-<tag>-x86_64-setup.exe` | Windows x86-64 installer (NSIS), per user, no admin rights. |
| `locate64-gui-<tag>-x86_64-windows.zip` | Windows x86-64 portable: both programs side by side (what [Scoop](#scoop-windows) installs). |
| `locate64-gui-<tag>-x86_64-linux.tar.gz` | Linux x86-64: `bin/`, a `.desktop` file and an icon under `share/`. |
| `locate64-gui-<tag>-x86_64.AppImage` | Linux x86-64 AppImage (`chmod +x` and run). |
| `locate64-gui-<tag>-x86_64.flatpak` | Linux x86-64 Flatpak bundle (see [Flatpak](#flatpak)). |

The Windows installer puts the programs under `%LOCALAPPDATA%\Programs\locate64`,
adds a Start-menu entry and registers `locate64://` links
(`locate64-gui --register-protocol`). The wizard offers the nightly Update at
03:00 (`locate64 schedule install --daily 03:00`); silent: `/S /SCHEDULE` (the
installer's own switch; put `/D=<folder>` last, unquoted, to choose the folder).
The uninstaller asks whether to remove the link registration and the schedule as
well (`locate64-gui --unregister-protocol`, `locate64 schedule remove`); a silent
uninstall (`uninstall.exe /S`, in the install folder) does so only with
`/CLEANUP`. An installation made by the earlier installer (before NSIS) is
uninstalled first (keeping its registrations), so an upgrade leaves one entry in
Apps & features. Close locate64 (the window and any running `locate64 update`)
before you upgrade or uninstall: the installer does not replace programs that
are in use. Failed registration or cleanup commands are appended to
`%TEMP%\locate64-setup.log`.

On Linux there is no installer, so the GUI asks once on its first run whether to
register `locate64://` links and a nightly Update schedule, and does only what you
tick. From an AppImage the links name the AppImage file; the schedule is not
offered there (the CLI inside an AppImage is gone when the timer fires), so use the
tarball or `locate64 schedule install`. An AppImage also writes, at every start, a
desktop entry hidden from the menus (`~/.local/share/applications/locate64-gui.desktop`)
and its icon (`~/.local/share/icons/hicolor/scalable/apps/locate64.svg`): the desktop
takes the window's name and icon from them. An entry that is already installed is kept.

#### Flatpak

```sh
flatpak install --user ./locate64-gui-<tag>-x86_64.flatpak   # fetches org.freedesktop.Platform//26.08 from Flathub
flatpak run io.github.localh0rzd.locate64
```

The app id is `io.github.localh0rzd.locate64`. The bundle repackages the same
binaries as the tarball (nothing is compiled in the Flatpak SDK) and has the
permissions below, and no others:

| Permission | Why |
|---|---|
| `--socket=wayland`, `--socket=fallback-x11` | The window (X11 only where there is no Wayland). |
| `--share=ipc` | Shared memory that X11 needs. |
| `--device=dri` | GPU rendering of the window. |
| `--share=network` | Connecting to Servers and syncing. |
| `--filesystem=host` | A file indexer must see your files. Read-write, because opening, copying and dropping files act on them. |

Its exported desktop file handles `locate64://` links, so the GUI neither offers
nor registers anything on its first run and Settings has no protocol section; the
schedule is not offered either. Known limits: the "Open with" list shows only the
runtime's applications (the host's `.desktop` files are not visible), opening a
file goes through the OpenURI portal (`xdg-open`), the thumbnail cache is under
`~/.var/app/io.github.localh0rzd.locate64/cache`, and there is no schedule: use
`locate64 schedule install` from the tarball, or the static CLI.

`scripts/package-linux-gui.sh` builds all three Linux packages (it needs `flatpak`
on `PATH`, for `build-export` and `build-bundle` only) and
`scripts/smoke-flatpak.sh x.flatpak` installs a bundle into a private Flatpak
installation and checks it.

### Scoop (Windows)

Every release also updates a [Scoop](https://scoop.sh) bucket, so a per-user install
is a command (replace `OWNER/scoop-locate64` with the bucket repository):

```powershell
scoop bucket add locate64 https://github.com/OWNER/scoop-locate64
scoop install locate64        # the CLI: locate64.exe on your PATH
scoop install locate64-gui    # the desktop app, with locate64.exe beside it; Start-menu entry
scoop update locate64 locate64-gui
```

The manifests download the release's `locate64-<tag>-x86_64-pc-windows-msvc.zip`
and `locate64-gui-<tag>-x86_64-windows.zip` and check them against the checksums
in `SHA256SUMS`; `scripts/make-scoop-manifests.ps1` writes them (tested by
`scripts/test-scoop-manifests.ps1`) and each manifest carries `checkver` and
`autoupdate`, so the bucket's own tooling can follow new releases too. Only
`locate64-gui.exe` is put on `PATH` by the GUI app, so the two apps never both
provide `locate64`; install both and the GUI runs its Updates with the copy
beside it. Unlike the installer, Scoop does not register `locate64://` links or
the nightly Update: run `locate64-gui --register-protocol` and
`locate64 schedule install --daily 03:00` yourself, and undo them with
`locate64-gui --unregister-protocol` and `locate64 schedule remove` before
`scoop uninstall`. Scoop installs under `%USERPROFILE%\scoop`, a per-user
location, so `locate64 service install` refuses that binary (see
[Windows](#windows)): for a Service, put `locate64.exe` in
`C:\Program Files\locate64` instead. Pre-releases (`v1.2.0-rc1`) are not
pushed to the bucket.

The workflow pushes to the bucket after the GitHub Release exists. The bucket is its
own repository with the manifests in `bucket/`; set the repository variable
`SCOOP_BUCKET_REPO` (`OWNER/NAME`) and the secret `SCOOP_BUCKET_TOKEN` (a token with
write access to it). Without them the job warns and does nothing. On every run,
including pull requests, a Windows job installs real Scoop, installs both apps
from a local bucket served with the built files, and checks `locate64 --version`.

The Windows programs are signed when the repository has the `SIGN_PFX_BASE64` and
`SIGN_PFX_PASSWORD` secrets; without them the build warns and ships unsigned
(Windows SmartScreen will say so). There is no macOS package.

### Container images

The same workflow pushes both image variants to GHCR (amd64 and arm64) after
the GitHub Release is created, as `ghcr.io/OWNER/locate64` (lower case); the
`-ffmpeg` variant has a `-ffmpeg` suffix on every tag. The tags come from
`scripts/image-tags.sh` (tested by `scripts/test-image-tags.sh`, which CI runs):

| Release tag   | Plain image                   | `-ffmpeg` variant                                         |
| ------------- | ----------------------------- | --------------------------------------------------------- |
| `v1.2.3`      | `1.2.3`, `1.2`, `1`, `latest` | `1.2.3-ffmpeg`, `1.2-ffmpeg`, `1-ffmpeg`, `latest-ffmpeg` |
| `v1.2.3-rc.1` | `1.2.3-rc.1` only             | `1.2.3-rc.1-ffmpeg` only                                  |

Floating tags never move backwards. A pre-release publishes only its full
version. For a release, the workflow lists the repository's existing `v*`
tags and leaves out `latest` unless this is the highest release, `MAJOR` if a
newer release in that major exists, and `MAJOR.MINOR` if a newer patch of that
line exists (so a `v1.1.5` after `v1.2.0` publishes only `1.1.5` and `1.1`).
Versions 0.x have no `MAJOR` tag (`v0.1.0` gives `0.1.0`, `0.1`, `latest`),
because a 0.x minor may break. Tags with build metadata (`+`) are rejected.

Each image index is signed with cosign keyless signing (the workflow's GitHub
OIDC identity, recorded in the Sigstore transparency log). Two SBOMs are
attached: a cosign-signed SPDX JSON attestation (`cosign verify-attestation`),
and BuildKit's SBOM and provenance, which `docker buildx imagetools inspect`
shows.

```sh
image=ghcr.io/OWNER/locate64:1.2.3        # or :1.2.3-ffmpeg; OWNER in lower case
# the tags and platforms
docker buildx imagetools inspect "$image"
# the signature: must name this repository's release workflow and a v* tag.
# The identity keeps the repository's real case (Owner/locate64); (?i) ignores it.
cosign verify "$image" \
  --certificate-identity-regexp '(?i)^https://github.com/OWNER/locate64/\.github/workflows/release\.yml@refs/tags/v' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
# the signed SPDX SBOM
cosign verify-attestation --type spdxjson "$image" \
  --certificate-identity-regexp '(?i)^https://github.com/OWNER/locate64/\.github/workflows/release\.yml@refs/tags/v' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
# BuildKit's SBOM and provenance
docker buildx imagetools inspect "$image" --format '{{ json .SBOM }}'
docker buildx imagetools inspect "$image" --format '{{ json .Provenance }}'
```

The first push with `GITHUB_TOKEN` creates the package as private. After the
first release the maintainer must set the package's visibility to Public
(GitHub, Packages, `locate64`, Package settings; do the same for the
`-ffmpeg` variant, which is the same package with other tags), or nobody else
can pull it.

Checking a release workflow change without a real release, in a fork:

1. Push a pre-release tag of the current version, `v<version>-test.1` (the
   part before the first `-` must equal the workspace version). Confirm that
   exactly `<version>-test.1` and `<version>-test.1-ffmpeg` appear under the
   fork's Packages.
2. Push the plain `v<version>`. Confirm `<version>`, `<major>.<minor>`,
   `latest` (and `<major>` unless 0.x) and their `-ffmpeg` twins appear, and
   that the pre-release did not move any of them.
3. `docker login ghcr.io` (a personal access token with `read:packages`; the
   package is private until set Public), then run the commands above against
   those tags with the fork's name.
4. Delete the tags, the releases and the test package versions.

`scripts/test-image-tags.sh` checks the tag rules without a fork.

## Run as a Service

`locate64 service install` registers the Server as a Service that starts at
boot and stops cleanly with the machine: a hardened systemd system unit on
Linux, a Windows service on Windows. The same three commands work on both:

```sh
sudo locate64 service install      # Windows: locate64 service install, from an elevated prompt
locate64 service status
sudo locate64 service remove
```

Install and remove need root or Administrator rights and say so when they are
not run that way. Run the command from the binary you want the Service to run:
the Service's command line holds that binary's absolute path. It must be in a
machine-wide location (`/usr/local/bin`, `C:\Program Files\locate64`); install
refuses a binary the Service's account cannot read and execute, such as one under
your home directory or in a per-user Scoop folder, and names the path.

The flags of `install`:

- `--bind ADDR` sets `bind` in the starter seed file. The default is
  `127.0.0.1:26464`: **only this machine can reach the Service** until you set
  another address (`--bind 0.0.0.0:26464` for your LAN, or edit `bind` in the
  seed file later). `--bind` is refused when the seed file already exists:
  change `bind` in the file.
- `--config FILE` and `--data-dir DIR` move the seed file and the data
  directory (defaults below).
- `--group NAME` (Linux only) gives the Service a supplementary group, see
  [Roots](#linux-systemd) (the Roots bullet).
- `--dry-run` prints what install would create (the unit or the service
  definition with the access rights, then the starter seed file) and changes
  nothing. It needs no elevation.

The Service reads **only its seed file** (TOML, one key per setting: the
variable's name without `LOCATE64_`, in lower case, so `bind`, `tls`,
`trusted_proxies`, `admin_password`; Databases as `[databases.<name>]` tables).
It sets no environment variables, so there is exactly one place to edit.
Install creates a starter seed file with `bind` and no Databases when there is
none, and leaves an existing one untouched, so reinstalling never loses your
settings. Restart the Service after editing the seed file. Add Databases to the
seed file or, once the Admin has signed in, in the web settings:

```toml
bind = "127.0.0.1:26464"

[databases.photos]
schedule = "every 6h"

[[databases.photos.roots]]
scan_path = "/srv/photos"           # Windows: 'D:\Photos' (single quotes)
```

|                       | Linux                           | Windows                                      |
| --------------------- | ------------------------------- | -------------------------------------------- |
| Service name          | `locate64-server`               | `locate64-server`                            |
| Seed file             | `/etc/locate64/seed.toml` (0600)| `%ProgramData%\locate64\seed.toml`           |
| Data directory        | `/var/lib/locate64` (0700)      | `%ProgramData%\locate64\`                    |
| Account               | a dynamic user (`DynamicUser=`) | `NT SERVICE\locate64-server`                 |
| Log                   | the journal                     | `serve.log` in the data directory, and the Event Log |
| Restart after a failure | `Restart=on-failure`   | the SCM restarts it after 5 s, 5 s and 30 s  |

The data directory holds the SQLite state (users, OIDC secrets), the Indexes,
the thumbnail cache and the self-signed certificate with its private key, so it
and the seed file are readable only by the Service's account (on Windows also
SYSTEM and Administrators; install removes the read access Users inherit from
`%ProgramData%`).

`install` starts the Service (it is enabled at boot), waits up to 30 seconds
for its `/healthz`, then prints the URL and the one-time **Admin setup token**:

```
service installed
seed file: /etc/locate64/seed.toml
data directory: /var/lib/locate64
url: https://127.0.0.1:26464
setup token: ...
open the URL and use the one-time setup token to choose the Admin password
```

The web app opens on a setup page while the Admin has no password: paste the
token there and choose the password. (`POST /api/v1/setup/admin-password`
does the same without a browser.)

If the Admin already has a password it says `the Admin is already set up; no
setup token is needed`; if the token is not in the log it prints the command
that shows the log. If the Service does not answer in time, install fails and
shows the last lines of the log.

**Reading the setup token again.** The Server logs it on every start until the
Admin has a password; restarting the Service prints a new token, and the newest
line is the valid one. On Linux run `journalctl -u locate64-server`; on Windows
read `%ProgramData%\locate64\serve.log` (in the data directory) as
Administrator. The self-signed certificate's fingerprint is logged on every
start too: compare it with what the browser shows before accepting the
certificate (see [The self-signed certificate](#the-self-signed-certificate)).

### Linux (systemd)

```sh
sudo locate64 service install --group photos
```

writes `/etc/systemd/system/locate64-server.service`, runs `systemctl
daemon-reload` and `systemctl enable --now locate64-server`. It needs systemd
248 or newer. The unit is
[examples/systemd/locate64-server.service](../examples/systemd/locate64-server.service)
with your binary path: see [the hand-written unit](#the-hand-written-unit).

- **Logs:** `journalctl -u locate64-server` (certificate fingerprint, setup
  token, errors).
- **Settings:** edit `/etc/locate64/seed.toml`, then `sudo systemctl restart
  locate64-server`. The seed file is root-only, so the unit hands it to the
  dynamic user as a credential (`LoadCredential=`, read as `%d/seed.toml`);
  that is why the seed file is not in the unit's `ExecStart=` as a plain path.
- **Data directory:** `--data-dir` must be a directory below `/var/lib/` (it
  becomes `StateDirectory=`, mode 0700), with names of letters, digits, `.`,
  `_` and `-`; install refuses other values.
- **Roots the Service can read (Linux).** The Service is a dynamic user that reads only
  what "other" may read, and it may add Roots later in the web settings, so the
  file system is read-only for it but not hidden. `ProtectHome=read-only` makes
  `/home` visible, so a Root under `/home` works when its permissions allow
  (and the directories above it allow "other" to enter them). For a private tree
  give the Service a group that can read it: `--group <name>` writes
  `SupplementaryGroups=<name>`; install refuses a group that does not exist. A
  Root the Service cannot read shows up as an Update error naming the path.
- `status` works without root, but then the URL is `unknown` (the seed file is
  readable only by root):

```
installed
running: yes
enabled at boot: yes
url: https://127.0.0.1:26464
binary: /usr/local/bin/locate64
seed file: /etc/locate64/seed.toml
data directory: /var/lib/locate64
```

### Windows

From an elevated prompt (Run as administrator):

```bat
locate64 service install
```

registers the service `locate64-server` ("locate64 Server") with the Service
Control Manager, start type automatic, running as the virtual account
`NT SERVICE\locate64-server` (no password; the account follows from the service
name), and starts it. The SCM restarts it after a failure (after 5 s, 5 s and
30 s; the count resets after 24 hours) and gives it the shutdown grace plus 20
seconds to stop on a system shutdown. `shutdown_grace_seconds` is read at
install time for that, so a change to it reaches the system's timeout only
after you run `install` again. Stopping from `services.msc`, `sc stop` or
`net stop locate64-server` finishes requests and Updates within the grace, as
SIGTERM does on Linux.

- **Logs:** a Service has no console, so the Server's messages (certificate
  fingerprint, setup token, errors) go to `serve.log` in the data directory,
  `%ProgramData%\locate64\serve.log` by default; only the Service's account,
  SYSTEM and Administrators can read it. Start and fatal-error messages are in
  the Windows Event Log too: Event Viewer, Windows Logs, Application, source
  `locate64-server`. When the Service fails to start, `services.msc` shows the
  error and Event Viewer explains it.
- **Settings:** edit `%ProgramData%\locate64\seed.toml` (open it as
  Administrator), then `net stop locate64-server && net start locate64-server`.
- **Access rights.** Install checks that an existing data directory and seed
  file belong to Administrators, SYSTEM or the installing user (and refuses otherwise), then sets
  their owner and rights: the Service's account gets modify on the data
  directory and read on the seed file, SYSTEM and Administrators full control,
  and nobody else anything. Junctions and symbolic links in those paths are
  refused. `locate64 service install --dry-run` lists these rules.
- **Roots.** The Service account has no rights to your folders. Grant it read
  access to each Root, for example (`(OI)(CI)` makes the rule apply to
  everything inside; use `RX` for read and execute):

  ```bat
  icacls "D:\Photos" /grant "NT SERVICE\locate64-server:(OI)(CI)RX"
  ```

  A Root the Service cannot read shows up as an Update error naming the path.
- **The binary** must be readable by Users or by the Service's account, which
  rules out most per-user installs: put it in `C:\Program Files\locate64` and
  run `service install` from there.
- `status` works without elevation, but then the URL is `unknown (the seed file is readable only by Administrators)`:

```
installed
running: yes
enabled at boot: yes
url: https://127.0.0.1:26464
binary: C:\Program Files\locate64\locate64.exe
seed file: C:\ProgramData\locate64\seed.toml
data directory: C:\ProgramData\locate64
```

### The Tunnel in a Service

With `tunnel_token` in the seed file, the Service starts `cloudflared` itself
and stops it with the Server.

- **Where cloudflared is found.** On the Service's own `PATH`, not yours: a
  systemd unit typically has `/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin`, and the
  Windows Service has the machine's `PATH` (a per-user install directory is
  not on it). Anywhere else, set `cloudflared_path = "/opt/cloudflared/cloudflared"` in the
  seed file. When the program is missing or the Service's account cannot run
  it, the Server logs an error that names what it tried and this setting, and
  goes on serving.
- **Linux.** The hardened unit lets cloudflared connect out over IPv4, IPv6
  (TCP and QUIC) and netlink (`RestrictAddressFamilies=AF_INET AF_INET6
  AF_UNIX AF_NETLINK`). cloudflared is in the unit's cgroup, so stopping or
  killing the Service (`KillMode=control-group`) leaves none behind. cloudflared's
  warnings about the UDP buffer size and "ICMP proxy unavailable" are expected
  under the hardened unit and harmless.
- **Windows.** cloudflared is put in a Job Object that the system closes with
  the Server, so it ends when the Service stops or is killed. It has no stop
  signal there, so it is ended at once, without its drain grace: a Service has
  no console for CTRL_BREAK.
- **The token** is in the seed file, which only the Service's account (and
  root, SYSTEM and Administrators) can read, as `admin_password` and
  `oidc_client_secret` are. The Server passes it to cloudflared through its
  environment only.

### Upgrading, changing a flag, removing

**Upgrade by reinstalling:** put the new binary in place (on Windows run `net stop locate64-server` first: the running Service locks `locate64.exe`; install starts it again. On Linux replace the file with `install` or `mv`, not `cp`, which fails with "Text file busy" on a running binary) and run `locate64
service install` again (with the same flags you want to keep: `--group`,
`--config`, `--data-dir`; `--bind` is for the first install, an existing seed
file keeps its own `bind`). Install rewrites the unit or service definition from
the flags, restarts the Service and reports what changed in it:

```
service installed
Service definition changed:
-ExecStart=/home/me/locate64 serve ...
+ExecStart=/usr/local/bin/locate64 serve ...
```

or `Service definition unchanged`. On Windows the changed lines are the registration lines (`image path: ...`, `start: ...` and so on) instead of unit lines. The seed file and the data directory are
kept.

**Remove:** `locate64 service remove` stops and deletes the Service (on Windows
also its Event Log source). It keeps the seed file and the data directory and
prints both paths (`kept the seed file: ...`, `kept the data directory: ...`):
delete them by hand if you want them gone. When nothing is installed it prints
`service not installed, nothing to remove` and exits 0, so scripts can call it.

### The hand-written unit

On Linux the unit can be installed by hand instead. It is the unit `service
install` renders, so use it when you want to keep it in your own configuration
management. The seed file is the same `seed.toml`, passed as a credential:

```sh
sudo install -m 644 examples/systemd/locate64-server.service /etc/systemd/system/
sudo install -d -m 755 /etc/locate64 && sudo install -m 600 /dev/null /etc/locate64/seed.toml
sudoedit /etc/locate64/seed.toml               # bind = "...", your Databases
sudo systemctl daemon-reload && sudo systemctl enable --now locate64-server
journalctl -u locate64-server                  # certificate fingerprint, setup token
```

Install the `locate64` binary at `/usr/local/bin/locate64` first (or change
`ExecStart=`). The example differs from what `service install` renders only in
its comments, in the binary path (`install` writes the path of the binary you
ran it from) and in `#SupplementaryGroups=photos`, which is commented out here
and is what `--group photos` writes. `scripts/verify-systemd-unit.sh` runs
`systemd-analyze verify` in CI on the example and on the rendered unit
(with and without `--group`), and the cargo test `the_rendered_unit_is_the_documented_examples_with_only_the_listed_differences` checks that their settings are the same.

What the unit does:

- `DynamicUser=yes`: a transient, unprivileged user, new each start; no account
  to create. `StateDirectory=locate64` is the only writable place,
  `/var/lib/locate64` (mode 0700), passed as `--data-dir`. It holds the SQLite
  state, Indexes, thumbnail cache and the self-signed certificate.
- `ProtectSystem=strict` makes the whole file system read-only for the Server
  and `ProtectHome=read-only` keeps `/home` readable, so every Root that "other"
  can read works, including one added later in the web settings. A dynamic user
  reads only what "other" may read; for private files uncomment
  `SupplementaryGroups=<group>`.
- No capabilities, `NoNewPrivileges=`, private `/tmp` and `/dev`, no kernel,
  clock or control-group access, only IP and Unix sockets, no namespaces. There
  is no `SystemCallFilter=` or `MemoryDenyWriteExecute=`, because they were not
  tried against the video thumbnailer (ffmpeg).
- **Ports below 1024** (say `bind = "0.0.0.0:443"`) need the capability: in the
  unit set `CapabilityBoundingSet=CAP_NET_BIND_SERVICE` and
  `AmbientCapabilities=CAP_NET_BIND_SERVICE` (the commented lines next to the
  empty ones), or keep a high port and put a proxy in front.
- **Your own TLS certificate.** The dynamic user cannot read your key files, so
  let systemd copy them in with `LoadCredential=` (the commented lines in the
  unit): `LoadCredential=tls-cert:/etc/ssl/locate64/cert.pem`,
  `LoadCredential=tls-key:/etc/ssl/locate64/key.pem` and
  `Environment=LOCATE64_TLS_CERT=%d/tls-cert LOCATE64_TLS_KEY=%d/tls-key`,
  where `%d` is the unit's credentials directory
  (`/run/credentials/locate64-server.service`). This is the one place where an
  environment variable is used: systemd does not expand `%d` in the seed file,
  so the `Environment=` line does it (the seed keys `tls_cert` and `tls_key` with
  the literal `/run/credentials/locate64-server.service/tls-cert` paths work too). Alternatively put the certificate behind a
  proxy and set `tls = "off"` in the seed file.
- `TimeoutStopSec=30`, `Restart=on-failure` (with `StartLimitBurst=5` in 60
  seconds): `systemctl stop` sends SIGTERM, the Server finishes requests and
  Updates for `shutdown_grace_seconds` (default 10) and exits, and systemd
  kills it after 30 seconds. As with Docker's stop timeout, keep the grace below
  that ceiling.
- By default the Server listens on `127.0.0.1:26464` with the self-signed
  certificate; set `bind` in the seed file to listen elsewhere. Define Databases
  as above (the Scan path alone is the Published path too; add
  `published_path` otherwise).
- Updates run inside the Server (per-Database `schedule`, or from the web app);
  `locate64 schedule` is for the user-level `locate64 update` timer and is not
  needed here.
