# Deploying the Server

The `locate64` binary serves the HTTP API and the embedded web app on port
26464. Follow the [build and quick-start instructions](../README.md#building-from-source)
to get the image or binary.

## Docker

The quickest deployment is the [Docker quick start](../README.md#run-in-docker).
The image serves HTTP and includes `cloudflared`. For video thumbnails, build
and use the FFmpeg variant:

```sh
docker build --target ffmpeg -t locate64:ffmpeg .
```

Keep these settings when deploying or upgrading:

- Persist `/config`, which holds Server state, Indexes and thumbnail cache.
  The default container user is 65532. Set both `PUID` and `PGID` if you need
  a different user/group, and ensure it can read the mounted Roots.
- Mount Roots read-only. Expose port 26464 on loopback for local access, or
  attach the container to a TLS-terminating reverse proxy.
- Allow 30 seconds for shutdown (`--stop-timeout 30` or Compose's
  `stop_grace_period: 30s`). The image also provides a health check.
- Without a reverse proxy, set `LOCATE64_TRUSTED_PROXIES` to a single space
  to trust nobody. An empty value leaves the image's default in effect.

On first start, use `docker logs locate64` to get the one-time setup token.
Alternatively, set `LOCATE64_ADMIN_PASSWORD` to your chosen password and
sign in as `admin`. The variable reapplies the password on every start;
remove it after setup if you want to manage the password in the web app.

To upgrade, build or pull the new image, then recreate the container with
its original settings and volume. With Compose, run
`docker compose up -d --force-recreate` after building or pulling the image.

## Configuration

A foreground Server accepts `LOCATE64_*` environment variables and an optional
TOML seed file:

```sh
locate64 serve --config seed.toml
```

Precedence is defaults, seed file, environment, then flags. Empty environment
values count as unset. An installed Service uses its seed file for configuration.
See [environment.md](environment.md) for all settings and defaults.

### Databases, Roots and Published paths

A Database groups one or more Roots. The Scan path is where the Server reads
the files. The Published path is what Users see, for example a NAS mount path.

```toml
[databases.photos]
schedule = "every 6h"

[[databases.photos.roots]]
scan_path = "/data/photos"
published_path = "/srv/photos"
exclude = ["**/.cache"]
```

Use the actual filesystem path for `scan_path` (`'D:\Photos'` on Windows).
Omit `published_path` when both paths are the same. In Docker, the equivalent
configuration uses:

```yaml
LOCATE64_DATABASES: photos
LOCATE64_DATABASE_PHOTOS_ROOTS: /data/photos=/srv/photos
LOCATE64_DATABASE_PHOTOS_SCHEDULE: every 6h
```

Admins can also configure Databases, Users and Access rules in the web app.
Run **Update now** after adding a Database to index its files. Schedules use
`every 6h` or a five-field UTC cron expression.

![Web settings for indexed folders and Updates](screenshots/web-settings.png)

### Users and Access rules

In Settings → Server, add Users and grant access per Database or Published
subtree. `metadata` permits search; `content` also permits previews and downloads.
Deny rules take precedence over allow rules. Access can also be seeded:

```toml
[users.editor]
# Set the password here or through Administration.
[[users.editor.rules]]
database = "Photography"
effect = "allow"
permission = "content"
```

See the [seed table reference](environment.md#seed-file-tables) for all fields.

![Desktop Server settings with Users and Access rules](screenshots/desktop-settings.png)

### Web links

Map Published paths to URLs served by a separate web file server, such as
copyparty or nginx. In **Settings → Opening files → Web links**, Admins can add
links for everyone; Users can add their own links. A link is saved when you
press **Add**, and a changed one when you leave its field or press Enter. If
someone else changed the same link in the meantime, the last save of a list
wins. Use **Try a path** to check the resolved address. A matching Hit offers Open in browser and
Open web folder in browser when available.

Alternatively, configure the Admin's links with the seed file:

```toml
web_links = [{ prefix = "/media", url = "https://files.example.net/media" }]
```

Place this at the top level of the seed file. `/media/Holiday pics/beach #1.jpg`
then links to `https://files.example.net/media/Holiday%20pics/beach%20%231.jpg`
and its folder to `https://files.example.net/media/Holiday%20pics/`.
The longest matching path prefix
wins. Users can have their own rules, which override the Admin's rule for the
same prefix. Web links are included even for metadata-only Hits, and the file
server enforces its own access permissions. Changing the seeded list replaces
the stored list; an unchanged seed preserves subsequent Admin edits.

### Logging

Use `docker logs locate64`, `journalctl -u locate64-server` on Linux, or
`%ProgramData%\locate64\serve.log` on Windows for Server logs. For a foreground
Server, run `locate64 -v serve` for debug logging or `-vv` for trace. Set
`LOCATE64_LOG` (seed key `log_level`) for a persistent level. The debug output
shows how settings were resolved, with secrets redacted.

## Run as a Service

Build with [the container build script](../README.md#building-from-source)
and install the binary from `dist/container/` (or `target/release/` for a
native build) in a machine-wide location. `service install` starts the Service
and enables it at boot. Installation and removal require root or Administrator
privileges.

### Linux (systemd)

Requires systemd 248 or later.

```sh
sudo install -m 0755 dist/container/locate64 /usr/local/bin/locate64
sudo locate64 service install
locate64 service status
```

For private Roots, grant a group read access and install with `--group NAME`.
The Service uses a dynamic user. All parent directories must be traversable
by that user or group. A [systemd unit example](../examples/systemd/locate64-server.service)
is available for installations managed by your own configuration tools.

### Windows

Run in elevated PowerShell:

```powershell
New-Item -ItemType Directory -Force 'C:\Program Files\locate64'
Copy-Item dist\container\locate64.exe 'C:\Program Files\locate64\'
& 'C:\Program Files\locate64\locate64.exe' service install
& 'C:\Program Files\locate64\locate64.exe' service status
```

The Service runs as `NT SERVICE\locate64-server`. Grant it access to the
Roots it should index, for example:

```powershell
icacls 'D:\Photos' /grant 'NT SERVICE\locate64-server:(OI)(CI)RX'
```

### Configure and administer the Service

Open the URL printed by `service install` (normally
<https://127.0.0.1:26464>). Verify the certificate fingerprint in the log and
enter the one-time setup token to choose the Admin password.

| | Linux | Windows |
|---|---|---|
| Seed file | `/etc/locate64/seed.toml` | `%ProgramData%\locate64\seed.toml` |
| Data directory | `/var/lib/locate64` | `%ProgramData%\locate64` |
| Restart | `sudo systemctl restart locate64-server` | `Restart-Service locate64-server` |
| Logs | `sudo journalctl -u locate64-server` | `serve.log` in the data directory |

Edit the seed file as root or Administrator and restart the Service. To make
it reachable on the LAN, set `bind = "0.0.0.0:26464"` and configure TLS for the
hostname users will access. For the first install, `--bind` sets the starter
seed file's address. `--config` and `--data-dir` select custom locations;
`--dry-run` previews installation. Run `locate64 service install --help` for
all options.

To upgrade, replace the binary, then rerun `service install` with the same
custom flags (except `--bind`, which is only for the first install). On Linux,
use `install` or `mv` to replace the running binary. On Windows, run
`Stop-Service locate64-server` first. The seed and data are retained.

`locate64 service remove` stops and unregisters the Service while keeping its
seed and data.

## Reverse proxy

The [Compose examples](../examples/README.md) cover Traefik, Caddy and nginx.
Build the image first, configure the Roots and Admin password in the example,
then run from the repository root:

```sh
docker compose -f examples/caddy/compose.yaml up -d
```

For production, terminate HTTPS at the proxy, keep HTTP between the proxy and
Server, set the Public URL, and forward the original scheme and client IP.
Disable buffering of NDJSON search responses and SSE events; the supplied
examples do this. Keep the upstream idle timeout above the SSE keepalive
(default 15 seconds).

### Base path

For `https://example.com/locate64/`, set `LOCATE64_BASE_PATH=/locate64` and
preserve that prefix when forwarding. All routes, including `/healthz`, use it.

### Trusted proxies and the trusted auth header

Set `LOCATE64_TRUSTED_PROXIES` to the actual proxy's IP or CIDR range, including
when using Docker. The image's default trusts `172.16.0.0/12`, which includes Docker bridge addresses.
The Server trusts forwarded addresses and HTTPS scheme only from trusted peers.

For forward-auth, additionally set `LOCATE64_TRUSTED_HEADER=Remote-User` (or
your proxy's chosen header). Create matching Users or set
`LOCATE64_TRUSTED_HEADER_AUTO_CREATE=true`.

**Important:** a trusted header can identify any User, including `admin`.
The proxy must overwrite the header with an authenticated identity or remove
it on every route. Publish only the proxy's port when header auth is enabled.
The Traefik example's auth service is a demo stub; replace it with a real
identity provider before exposing it.

API clients using header authentication must send `X-Locate64-Csrf: 1` for
unsafe requests, such as POST or DELETE. Bearer API tokens are exempt.

## Public URL

Set `LOCATE64_PUBLIC_URL=https://files.example.com` (include the base path if
used), or set `public_url` in the seed file or the Server settings. This is the
complete address for copied links, sign-in links and the OIDC callback. A seed
or environment value locks the setting in the web app. The legacy
`LOCATE64_OIDC_EXTERNAL_URL` alias is still supported.

## Guest access

Enable `LOCATE64_GUEST_ACCESS=on`, or turn on Guest access in Administration.
Then grant the Guest Access rules for specific Databases or subtrees.
`metadata` allows search and `content` also allows previews and downloads.
Guest access is off by default and exposes only what its rules permit.

The guest rate limits are listed in [environment.md](environment.md#guest-access).
When enabled through configuration, the switch is locked. Removing that setting
unlocks it and retains the last stored value. Disable Guest access if all
requests behind a forward-auth proxy must have an authenticated identity.

## OIDC sign-in

Register an OIDC client with your provider, set the Public URL and configure:

```sh
LOCATE64_OIDC_ISSUER=https://sso.example.com/application/o/locate64/
LOCATE64_OIDC_CLIENT_ID=locate64
LOCATE64_OIDC_CLIENT_SECRET=your-client-secret
```

Register `<Public URL>/api/v1/oidc/callback` as the redirect URL. The provider
must sign ID tokens with RS256. The default User identity claim is `sub`;
verified `email` is also supported. Use `preferred_username` only if Users
cannot choose or change it. For private CAs, configure `LOCATE64_OIDC_CA_FILE`.

Set `LOCATE64_OIDC_AUTO_CREATE=true` to create Users on first sign-in. Optionally
set `LOCATE64_OIDC_ADMIN_GROUP` to a trusted provider group, whose members
receive full Admin access after the first Admin setup is complete. Password
sign-in remains available at `/?sign-in=password` under the Server's base path.

See [SSO with authentik](sso-authentik.md) for setup steps and
[environment.md](environment.md#oidc-sign-in) for the full OIDC settings.

## Reach it from outside with a Cloudflare Tunnel

1. In Cloudflare Zero Trust, create a Cloudflared tunnel and copy its token.
2. Add a public hostname with HTTP service URL `http://localhost:26465` (the
   Server's dedicated loopback tunnel port). Enable Always Use HTTPS and
   disable script injection features such as Rocket Loader.
3. Set `LOCATE64_TUNNEL_TOKEN` and `LOCATE64_PUBLIC_URL` in Docker, or
   `tunnel_token` and `public_url` in the Service's seed file.

The Server starts its own `cloudflared` after the Admin password is set.
Both Docker image variants include it. For a native Service, install
`cloudflared` on the machine-wide PATH or set `cloudflared_path` in the seed
file. Restart after changing tunnel configuration.

The ready-to-use [Tunnel Compose file](../examples/cloudflare-tunnel/compose.yaml)
requires `LOCATE64_ADMIN_PASSWORD`, `LOCATE64_TUNNEL_TOKEN` and
`LOCATE64_PUBLIC_URL`. No inbound port needs to be published. Check the tunnel
state in Settings or the Server logs. If it fails, local access still works.

### Cloudflare Access (optional)

Create a self-hosted application for the hostname and an Access policy. Set
`LOCATE64_CLOUDFLARE_ACCESS_TEAM` to the team domain (hostname only) and
`LOCATE64_CLOUDFLARE_ACCESS_AUD` to the application's audience tag. Both are
required. The tunnel then requires a valid Cloudflare Access JWT on every
request. The normal Server port is independent of this gate.

Users are mapped to the token's email claim. Choose a trusted identity provider
and optionally enable `LOCATE64_CLOUDFLARE_ACCESS_AUTO_CREATE`. Admin password
sign-in remains available. Access rules in locate64 determine which files the
User can see. Keep Guest access off unless its files are intended for public
access or for everyone who passes the Cloudflare Access policy.

## The self-signed certificate

Native Servers use HTTPS by default and generate `tls-cert.pem` and
`tls-key.pem` in the data directory for localhost. Verify the SHA-256
fingerprint printed in the log before accepting the certificate in a browser
or pinning it with `locate64 remote login URL`.

For other hostnames, use a certificate with the matching hostname (`tls_cert`
and `tls_key` in the seed file, both PEM files) or a TLS-terminating proxy.
Use `tls = "off"` or `--insecure-http` for plain HTTP behind a proxy.
The [systemd example](../examples/systemd/locate64-server.service) shows how
to provide private TLS keys through systemd credentials.

## Synced indexes and the Export cache

The Server caches exports by Rule set and Index version. The default limit
is 2 GiB (`LOCATE64_EXPORT_CACHE_BYTES`); increase it for many Users with
distinct Access rules and large Databases.

## Releases

The project is pre-release. The [release workflow](../.github/workflows/release.yml)
publishes archives, desktop packages, checksums and signed container images
when a `v*` tag is pushed. CLI archives include Windows (`locate64-<tag>-x86_64-pc-windows-msvc.zip`),
Linux musl, macOS and FreeBSD. See [building from source](../README.md#building-from-source)
for local packages until releases are available.

### GUI packages

- Windows x86-64: `locate64-gui-<tag>-x86_64-setup.exe` (NSIS) or
  `locate64-gui-<tag>-x86_64-windows.zip`. The installer offers protocol
  registration and a nightly local Update. Close the app and any Update before
  upgrading. The per-user installer is separate from the machine-wide Service.
- Linux x86-64: tarball, AppImage or Flatpak. Make the AppImage executable
  (`chmod +x`) and run it. Use the standalone CLI or tarball to schedule local
  Updates when using AppImage or Flatpak.

#### Flatpak

```sh
flatpak install --user ./locate64-gui-<tag>-x86_64.flatpak
flatpak run io.github.localh0rzd.locate64
```

The bundle uses the Freedesktop 26.08 runtime and host filesystem access.

### Scoop (Windows)

Once the release bucket is published (replace `OWNER` with its owner):

```powershell
scoop bucket add locate64 https://github.com/OWNER/scoop-locate64
scoop install locate64 locate64-gui
```

Scoop installs per-user binaries. Copy the CLI to a machine-wide directory to
install the Server Service.

### Container images

Releases publish amd64 and arm64 images to `ghcr.io/OWNER/locate64`. For a stable release such as `v1.2.3`, the tags are `1.2.3`, `1.2`, `1`
and `latest`. Floating tags never move backwards, and 0.x releases omit
the major-only tag. Pre-releases have full-version tags only. Append
`-ffmpeg` for video thumbnail support.

### Release checklist

- Move the Unreleased changelog entries under the release version, update
  the Dockerfile's cloudflared pin and hashes, and smoke-test the new image.
- Use the release workflow and check the published SHA256SUMS, build
  attestations, cosign signatures and SBOMs.
- On the first release, set the GHCR package visibility to Public. To publish
  Scoop manifests, configure `SCOOP_BUCKET_REPO` and `SCOOP_BUCKET_TOKEN`.
  Windows signing uses `SIGN_PFX_BASE64` and `SIGN_PFX_PASSWORD`.
