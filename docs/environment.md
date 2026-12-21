# Configuration reference

Reference for Server, client, build and test configuration. For deployment steps,
see [deployment.md](deployment.md).

## The Server

Precedence is defaults, TOML seed (`serve --config FILE`), environment, then
CLI flags. Seed keys are the lowercase variable names without `LOCATE64_`,
except `LOCATE64_LOG` maps to `log_level`. Installed Services use their seed file.
Empty variables are unset. Switches accept `true`/`1`/`yes`/`on` and
`false`/`0`/`no`/`off`. Numeric values are positive integers unless specified;
invalid settings fail startup. Use `locate64 -v serve` to inspect resolved
settings (secrets are redacted).

### Basics

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_BIND` | `127.0.0.1:26464` | Address and port to listen on. An IP address, not a host name |
| `LOCATE64_DATA_DIR` | `locate64/server` in the platform data directory (Linux: `~/.local/share/locate64/server`) | SQLite state, Indexes, thumbnail cache and the self-signed certificate. `--data-dir` wins. Not read by the other commands |
| `LOCATE64_ADMIN_PASSWORD` | none | The Admin's password, applied on every start. Without one the Server logs a one-time setup token |
| `LOCATE64_SERVER_NAME` | none | The name the Server reports to clients; the web app shows it in its header, "locate64" when unset |
| `LOCATE64_PUBLIC_URL` | none | The complete address people use to reach the web UI. Locks the setting in the web app. See [Public URL](deployment.md#public-url) |
| `LOCATE64_BASE_PATH` | none (the root) | Prefix of every route, e.g. `/locate64`. See [Base path](deployment.md#base-path) |
| `LOCATE64_LOG` | `info` | Log level (`error`, `warn`, `info`, `debug`, `trace`) or a filter such as `debug,hyper=info`. `-v`, `-vv` and `-q` win. See [Logging](deployment.md#logging) |
| `LOCATE64_SHUTDOWN_GRACE_SECONDS` | `10` | How long a shutdown lets requests and Updates finish. 0 is allowed |

### TLS

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_TLS` | unset (TLS is on) | Only `off` is accepted: plain HTTP. Cannot be combined with the two below |
| `LOCATE64_TLS_CERT` | none | PEM certificate file. Set it together with `LOCATE64_TLS_KEY`; without both, a self-signed certificate is used |
| `LOCATE64_TLS_KEY` | none | PEM private key file |

### Cloudflare Tunnel

Seed file or environment only. Without a token nothing changes: no extra port.
See [ADR 0018](adr/0018-server-runs-cloudflared-on-its-own-port.md).

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_TUNNEL_TOKEN` | none | Tunnel token. Enables the dedicated tunnel port and starts cloudflared when the Admin has a password. Secret. |
| `LOCATE64_TUNNEL_BIND` | `127.0.0.1:26465` | Loopback-only HTTP listener for the tunnel. Set Cloudflare’s service URL to `http://localhost:26465` by default. Uses `CF-Connecting-IP` for client addresses and Secure cookies. |
| `LOCATE64_CLOUDFLARED_PATH` | `cloudflared` | Path or executable name for cloudflared. The Server manages its startup, retries and shutdown; see [ADR 0018](adr/0018-server-runs-cloudflared-on-its-own-port.md). |
| `LOCATE64_CLOUDFLARE_ACCESS_TEAM` | none | Team hostname, e.g. `example.cloudflareaccess.com` (no scheme, port or path). Set together with the audience. All tunnel requests require a valid `Cf-Access-Jwt-Assertion` JWT when enabled; the primary port is unaffected. |
| `LOCATE64_CLOUDFLARE_ACCESS_AUD` | none | Application Audience tag from Cloudflare Access. Required with the team. |
| `LOCATE64_CLOUDFLARE_ACCESS_AUTO_CREATE` | `false` | Create a User on first sign-in through Cloudflare Access instead of treating them as unknown |

Cloudflare Access validates RS256 JWTs and requires its team and audience
settings together. Authentication priority is a bearer token, a valid local
session, then a User matching the JWT’s email (case-sensitive, enabled,
non-Admin), or the Guest when enabled and no email or session was supplied.
Unsafe cookie/header/Access requests require `X-Locate64-Csrf`. The normal
Server port uses its own authentication independently.

The cloudflared child receives the token as `TUNNEL_TOKEN` and inherits only
`PATH`, `HOME`, `SSL_CERT_FILE`, `SSL_CERT_DIR`, proxy variables and, on Windows,
`SystemRoot`, `SystemDrive`, `TEMP`, `TMP`, `USERPROFILE` and `ProgramData`.

### Databases

`<NAME>` is the Database's name in upper case, with every character that is not
a letter or digit turned into `_` (`my-db` becomes `MY_DB`). See
[Databases, Roots and Published paths](deployment.md#databases-roots-and-published-paths).

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_DATABASES` | none | Comma-separated names of Databases to define, besides those in the seed file. Variables for a name that is in neither are ignored |
| `LOCATE64_DATABASE_<NAME>_ROOTS` | none | `;`-separated list of `scan[=published]`. Replaces the Roots in the seed file. Paths that contain `;` or `=` need the seed file |
| `LOCATE64_DATABASE_<NAME>_EXCLUDE` | none | Comma-separated Exclusions, applied to every Root of the Database |
| `LOCATE64_DATABASE_<NAME>_TRANSFORM` | `none` | `none`, `accent-folding`, or the ID of a Transform compiled into the build |
| `LOCATE64_DATABASE_<NAME>_ONE_FILESYSTEM` | `true` | Switch: do not cross into other mounted filesystems while scanning |
| `LOCATE64_DATABASE_<NAME>_SCHEDULE` | none | Automatic Updates: `every <n>m`, `every <n>h`, `every <n>d`, or a five-field cron expression in UTC |
| `LOCATE64_EXCLUDE` | none | Comma-separated Global exclusions. Replaces the seed file's `exclude` and makes the list read-only in the web app |
| `LOCATE64_MAX_CONCURRENT_UPDATES` | `2` | Updates that run at once, at most 64 |

### Seed file tables

These keys also support local Databases (the `schedule` key is Server-only).
Paths are absolute. `published_path` defaults to `scan_path`.

| Key | Default | Meaning |
|---|---|---|
| `exclude` | `[]` | Global gitignore-style Exclusions |
| `[databases.<name>].one_filesystem` | `true` | Remain on one filesystem (Unix) |
| `[databases.<name>].transform` | none | `none`, `accent-folding` or a compiled Transform ID |
| `[databases.<name>].schedule` | none | Server Update interval or five-field UTC cron |
| `[[databases.<name>.roots]].scan_path` | required | Directory to scan |
| `[[databases.<name>.roots]].published_path` | Scan path | Path exposed to clients |
| `[[databases.<name>.roots]].exclude` | `[]` | Additional per-Root Exclusions |
| `[[databases.<name>.roots]].global_exclude` | `true` | Apply Global exclusions to this Root |
| `[users.<name>].password` | none | Server User password; absent preserves a stored password |
| `[users.<name>].disabled` | omitted | Disable/enable User; absent preserves stored status |
| `[[users.<name>.rules]].database` | required | Database covered by the rule |
| `[[users.<name>.rules]].path` | whole Database | Published subtree covered by the rule |
| `[[users.<name>.rules]].effect` | `allow` | `allow` or `deny` (deny wins) |
| `[[users.<name>.rules]].permission` | `metadata` | `metadata` or `content` |
| `web_links` | omitted | Admin list of `{ prefix, url }` rules for Published paths |

A supplied User rule list replaces the stored list; an omitted list preserves
it. A User created without a password cannot sign in until one is set. User
rules and Web links have no corresponding environment variables. Guest rules
are configured in Administration. See the [seed examples](deployment.md#configuration).

### Trusted proxies and header sign-in

Read [the warning](deployment.md#trusted-proxies-and-the-trusted-auth-header)
before you set these.

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_TRUSTED_PROXIES` | none (the Docker image sets `172.16.0.0/12`) | Comma-separated addresses and CIDR ranges that may send `X-Forwarded-For`, `X-Forwarded-Proto` and the trusted header. A single space trusts nobody |
| `LOCATE64_TRUSTED_HEADER` | none (off) | The header with the signed-in User's name, e.g. `Remote-User` |
| `LOCATE64_TRUSTED_HEADER_AUTO_CREATE` | `false` | Switch: create an unknown User on first sign-in instead of refusing |

### OIDC sign-in

Off until `LOCATE64_OIDC_ISSUER` is set. Setting any of the others without it is
an error. See [OIDC sign-in](deployment.md#oidc-sign-in).

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_OIDC_ISSUER` | none (off) | The provider's issuer URL |
| `LOCATE64_OIDC_CLIENT_ID` | none | The client ID. Required when the issuer is set |
| `LOCATE64_OIDC_CLIENT_SECRET` | none | The client secret. Leave it out for a public client |
| `LOCATE64_OIDC_REDIRECT_URL` | the Public URL plus `/api/v1/oidc/callback` | The whole callback URL, when it must differ |
| `LOCATE64_OIDC_SCOPES` | none | Extra scopes, separated by spaces or commas. `openid` is always requested |
| `LOCATE64_OIDC_USER_CLAIM` | `sub` | The ID token claim that names the User |
| `LOCATE64_OIDC_ADMIN_GROUP` | none | A group name: an ID token whose `groups` claim (an array of strings) holds exactly this name signs in as the Admin. Case-sensitive; needs the provider to put `groups` in the ID token |
| `LOCATE64_OIDC_AUTO_CREATE` | `false` | Switch: create an unknown User on first sign-in instead of refusing |
| `LOCATE64_OIDC_CA_FILE` | none | PEM file of CA certificates to trust besides the bundled web roots |
| `LOCATE64_OIDC_ALLOW_HTTP` | `false` | Switch: allow an `http` provider that is not on a loopback host |
| `LOCATE64_OIDC_PROVIDER_LOGOUT` | `true` | Also sign out of the OIDC provider when it advertises an `end_session_endpoint`. Set false for local sign-out only. |
| `LOCATE64_OIDC_EXTERNAL_URL` | none | Old alias: its value plus the base path is the Public URL when `LOCATE64_PUBLIC_URL` is not set |

### Guest access

See [Guest access](deployment.md#guest-access).

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_GUEST_ACCESS` | `off` | Switch: serve requests without credentials as the Guest. Locks the setting in the web app |
| `LOCATE64_GUEST_SEARCHES_PER_MINUTE` | `60` | New searches per minute and address. 0 means no limit |
| `LOCATE64_GUEST_STREAMS` | `2` | Streaming searches open at once per address. 0 means no limit |
| `LOCATE64_GUEST_CONTENT_BYTES_PER_MINUTE` | `268435456` (256 MiB) | Bytes of previews, thumbnails and downloads per minute and address. 0 means no limit |

### Search limits

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_MAX_HITS` | `1000000` | Hits kept per search; a longer result is cut |
| `LOCATE64_MAX_STORED_HITS` | `2000000` | Hits held by all kept results together. Must not be below `LOCATE64_MAX_HITS` |
| `LOCATE64_RESULT_TTL_SECONDS` | `300` | How long a result stays available for later pages |
| `LOCATE64_STREAM_THRESHOLD_MS` | `1000` | How long a search may run before its response becomes a stream. 0 streams every search that does not opt out |
| `LOCATE64_MAX_CONCURRENT_SEARCHES_PER_USER` | `4` | Searches one User may have running at once (for the Guest, per address) |
| `LOCATE64_VIEW_CACHE_VIEWS` | `64` | Filtered views of Indexes kept in memory, one per Rule set |
| `LOCATE64_SSE_KEEPALIVE_SECONDS` | `15` | Silence on an event stream before a keepalive comment is sent |
| `LOCATE64_SSE_MAX_STREAMS_PER_USER` | `8` | Event streams one User may hold open at once |

### Synced indexes

See [Synced indexes and the Export cache](deployment.md#synced-indexes-and-the-export-cache).

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_EXPORT_CACHE_BYTES` | `2147483648` (2 GiB) | Disk space for cached Exports, after which the least recently used Rule sets are evicted |
| `LOCATE64_EXPORT_RETAINED_VERSIONS` | `3` | Index versions per Database whose Chunks are kept |
| `LOCATE64_EXPORT_GC_GRACE_SECONDS` | `3600` | How long a Chunk must be untouched before it may be deleted. 0 is allowed |

### Previews and thumbnails

| Variable | Default | Limit | Meaning |
|---|---|---|---|
| `LOCATE64_TEXT_PREVIEW_BYTES` | `65536` (64 KiB) | 16 MiB | Bytes of a file that a text preview shows |
| `LOCATE64_ARCHIVE_LISTING_ENTRIES` | `1000` | 100000 | Entries of an archive that a preview lists |
| `LOCATE64_THUMBNAIL_CACHE_BYTES` | `1073741824` (1 GiB) | 1 TiB | Disk space for the thumbnail cache |
| `LOCATE64_THUMBNAIL_MAX_SOURCE_BYTES` | `67108864` (64 MiB) | 4 GiB | Larger image and SVG files get no thumbnail. Does not apply to videos |
| `LOCATE64_THUMBNAIL_CONCURRENCY` | `2` | 16 | Thumbnails generated at once |
| `LOCATE64_THUMBNAIL_TIMEOUT_SECONDS` | `10` | 600 | Time one thumbnail may take |
| `LOCATE64_THUMBNAIL_NEGATIVE_TTL_SECONDS` | `3600` | 2592000 (30 days) | How long a file that failed is remembered as having no thumbnail |
| `LOCATE64_FFMPEG_PATH` | `ffmpeg` | | The ffmpeg for video thumbnails: a path, or a name looked up in `PATH`. Not used on Windows, where videos get no thumbnails |
| `LOCATE64_SVG_RENDERER_PATH` | none (the Server's own executable) | | A separate program that renders SVG files. On Windows give a path, since a name is not looked up in `PATH` |

### Other variables the Server reads

| Variable | Meaning |
|---|---|
| `PUID`, `PGID` | Linux, when started as root: the numeric user and group to run as. The data directory is handed to them first. Set both or neither; with neither, the Server drops to 65532 |
| `PATH` | Where `ffmpeg` and the SVG renderer are looked up (not on Windows) |
| `LD_LIBRARY_PATH` | Passed on to ffmpeg, which otherwise gets an empty environment |
| `JOURNAL_STREAM` | Set by systemd. When present, log lines carry no timestamp, because the journal adds one |

The Server does not use `HTTP_PROXY` or the like for its requests to the OIDC
provider.

## The Docker image and the example compose files

The image sets these, so there they override the seed file:

| Variable | Value in the image |
|---|---|
| `LOCATE64_BIND` | `0.0.0.0:26464` |
| `LOCATE64_DATA_DIR` | `/config` |
| `LOCATE64_TLS` | `off` |
| `LOCATE64_TRUSTED_PROXIES` | `172.16.0.0/12` |

`docker compose` substitutes these in the files under [examples/](../examples/README.md);
the Server itself does not read the first two:

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_IMAGE` | `locate64:latest` | The image to run |
| `LOCATE64_PROXY_PORT` | `8080` | The host port of the proxy |
| `LOCATE64_ADMIN_PASSWORD` | none, required | Passed on to the Server |

## The CLI and the desktop app

Settings come from the TOML config file, flags and these variables:

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_LOG` | `info` | As for the Server. The CLI refuses an invalid value; `locate64-gui` warns and uses the default |
| `LOCATE64_SYNC_DIR` | `locate64/sync` in the platform cache directory | Where Synced indexes are kept |
| `LOCATE64_RUNTIME_DIR` | Linux: `$XDG_RUNTIME_DIR/locate64`, or the Local data directory without one; elsewhere `locate64` in the temp directory | Where a running Update publishes its progress and receives a stop request. The CLI and the desktop app must agree on it to see each other's Updates |

Use `--config` and `--data-dir` to override the local config and Index paths.
Defaults are `locate64/config.toml` under the platform config directory and
`locate64/` under the platform data directory (Linux: `~/.config` and
`~/.local/share`, Windows: `%APPDATA%`, macOS: `~/Library/Application Support`).
For all command flags, run `locate64 --help`, `locate64 <command> --help`,
`locate64 remote <command> --help` or `locate64-gui --help`.

### Command options

| Command | Main options |
|---|---|
| All CLI commands | `--config`, `--data-dir`, `-v`/`-vv`, `-q` |
| `update [DB…]` | `--wait`, `--stop`, `--log FILE` |
| `search` / `remote search` | `--ext`, `--type`, `--size`, `--modified`, `--db`, `--case`, `--sort`, `--reverse`, `--limit`, `--count`, `--null`, `--columns`, `--json`, `--ndjson`; remote also accepts `--server URL` / `--url URL` |
| `schedule install` | `--daily HH:MM` or `--every Nh`, `--dry-run` |
| `serve` | `--insecure-http` |
| `service install` | `--bind`, `--group` (Linux), `--dry-run` |
| `remote login` | `--username`, `--password-stdin`, `--guest`, `--fingerprint` |
| `remote sync [DB…]` | `--server`, `--forget` |
| `locate64-gui` | `--config`, `--data-dir`, `-v`/`-vv`, `-q`, `--register-protocol`, `--unregister-protocol` and optional `locate64://` link |

### Local configuration file

Use the Database and Root keys from [Seed file tables](#seed-file-tables).
The desktop Settings window edits the following local settings. Web clients
store the corresponding appearance, History, Remap and view preferences in
the browser or account.

| Key | Default | Meaning |
|---|---|---|
| `[appearance].theme` | `system` | `system`, `light` or `dark` |
| `[appearance].language` | system language | `en` or `de` |
| `[history].limit` | `100` | Queries retained, 0 to 1000 |
| `[thumbnails].slow_link` | `false` | Disable local thumbnail generation on network shares |
| `[thumbnails].network_limit_mb` | `16` | Default network file thumbnail size limit in MiB |
| `[thumbnails.mount_limit_mb]."<mount path>"` | inherited | Per-mount size limit in MiB (1–10000) |
| `[servers."<url>"].username` | none | Signed-in User |
| `[servers."<url>"].token_id` | none | Stored API token identifier |
| `[servers."<url>"].token_storage` | `keychain` | `keychain` or `file`; CLI-created tokens use a protected file |
| `[servers."<url>"].tls_fingerprint` | none | Pinned SHA-256 certificate fingerprint |
| `[servers."<url>"].guest` | `false` | Connect without an account |
| `[[servers."<url>".remap]]` | `[]` | `{ from, to }` Published-path substitutions, tried in order |
| `[servers."<url>".synced.<database>].folded_names` | `true` | Include the Folded-name stream when syncing |
| `[servers."<url>".synced.<database>].automatic` | `false` | Automatically sync from the desktop app |

Server entries and token IDs are maintained by login and Settings. Local view
mode, sort, visible columns, thumbnail size, sidebar and Preview preferences
are saved per Database or Saved search. Local Update schedules are managed by
`locate64 schedule` or the desktop Settings window.

### Variables of the system

| Variable | Used for |
|---|---|
| `HOME` | Default directories, and the timer files that `schedule` writes on Linux and macOS |
| `XDG_CONFIG_HOME`, `XDG_DATA_HOME`, `XDG_CACHE_HOME`, `XDG_RUNTIME_DIR` | Linux and FreeBSD: the config file, the Indexes, Synced indexes and thumbnails, and runtime files. Not used for the CLI's directories on macOS and Windows |
| `XDG_CONFIG_DIRS`, `XDG_DATA_DIRS`, `XDG_CURRENT_DESKTOP`, `PATH` | Desktop app on Linux: finding the programs for "Open with", and the system's thumbnailers |
| `DISPLAY`, `WAYLAND_DISPLAY` | Desktop app on Linux: the display to open on, and how files are copied to the clipboard |
| `LC_ALL`, `LC_MESSAGES`, `LANG` | Desktop app: the UI language, first one set wins (on macOS only when the system names none; not on Windows) |
| `LC_ALL`, `LC_TIME`, `LANG` | Desktop app on Linux: the format of dates and times |
| `TZ` | The time zone of dates in Queries and in the list of Hits |
| `TMPDIR` | Temporary files; on macOS and FreeBSD also the runtime directory, and the desktop app's single-instance lock when `XDG_RUNTIME_DIR` is not set |
| `COLUMNS` | `update`: the width of the progress line, when the terminal does not report one (default 80) |
| `JOURNAL_STREAM` | As for the Server |
| `APPIMAGE` | Set by the AppImage runtime: the file registered as the handler for `locate64://` links |
| `FLATPAK_ID` | Set by `flatpak run`: the desktop app then uses it as its window app id, and offers no `locate64://` registration or schedule (the package's desktop file handles the links) |
| `USERNAME`, `USERDOMAIN` | Windows: the name of the scheduled task of `schedule install` |
| `ProgramData` | Windows: where `service install` puts the seed file and the data (default `C:\ProgramData`) |

### Variables of the libraries

These belong to libraries locate64 is built with and may change with them:

| Variable | Used for |
|---|---|
| `HTTP_PROXY`, `HTTPS_PROXY`, `ALL_PROXY`, `NO_PROXY` (also in lower case) | Desktop app: the proxy for connections to a Server. The CLI's `remote` commands connect directly |
| `SLINT_BACKEND` | Desktop app: select the Slint rendering backend (e.g. `winit-software`) |
| `SLINT_SCALE_FACTOR` | Desktop app: overrides the display's scale factor, e.g. `1.5` |
| `RAYON_NUM_THREADS` | The number of threads a search uses (default: all cores) |

## Building

Read while compiling, not by the finished programs. See
[Building from source](../README.md#building-from-source).

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_VERSION` | `0.0.0-<commit>` | Output package version used by the container build scripts and Docker build arg |
| `LOCATE64_COMMIT` | the checkout's `HEAD` | The commit shown by `locate64 --version` (12 characters, a `-dirty` suffix is kept). Also a build argument of the [Dockerfile](../Dockerfile) |
| `LOCATE64_WEB_DIST` | `web/dist` | The web bundle to embed in the binary, relative to the repository |
| `WASM_BINDGEN` | `wasm-bindgen` from `PATH`, else from `$CARGO_HOME/bin` | The `wasm-bindgen` program for `scripts/build-wasm.sh` |
| `CARGO_HOME` | `~/.cargo` | Where `scripts/build-wasm.sh` looks for `wasm-bindgen` |
| `CARGO_TARGET_DIR`, `CARGO_BUILD_BUILD_DIR` | Cargo defaults | Override Cargo output and build cache directories |
| `CLOUDFLARED_VERSION` | pinned in `Dockerfile` | Build arg for the bundled cloudflared version; update checksums when changing it |
| `XWIN_CRT_VERSION_PIN`, `XWIN_SDK_VERSION_PIN` | pinned in `Dockerfile` | Build args for the Windows cross-build CRT and SDK versions |

Packaging, as the release workflow does it (see [Releases](deployment.md#releases)):

| Variable | Read by | Meaning |
|---|---|---|
| `APPIMAGETOOL` | `scripts/package-linux-gui.sh` | Path of `appimagetool`. Required |
| `APPIMAGE_RUNTIME` | `scripts/package-linux-gui.sh` | Path of the AppImage runtime file. Required |
| `FLATPAK_USER_DIR` | `scripts/smoke-flatpak.sh` | The Flatpak installation to install the bundle into (default: a scratch directory, removed afterwards) |
| `SIGN_PFX_BASE64` | `scripts/sign-windows.sh` | The signing certificate (`.pfx`) in base64. Without it nothing is signed. A repository secret |
| `SIGN_PFX_PASSWORD` | `scripts/sign-windows.sh` | Its password. A repository secret |
| `SCOOP_BUCKET_REPO` | release workflow | `OWNER/NAME` of the Scoop bucket. A repository variable |
| `SCOOP_BUCKET_TOKEN` | release workflow | Token that may push to the bucket. A repository secret |

## Tests, benchmarks and helper scripts

For work on locate64 itself. Where no value is given, any value switches the
variable on.

### Tests

| Variable | Meaning |
|---|---|
| `LOCATE64_REQUIRE_WEB_DIST` | Fail instead of skip when `web/dist` is not built |
| `LOCATE64_REQUIRE_BROWSER` | Fail instead of skip when the browser tests miss Chrome, Node or ffmpeg |
| `LOCATE64_REQUIRE_CLIPBOARD=1` | Fail instead of skip when the clipboard test has no clipboard |
| `LOCATE64_TEST_SYSTEMD` | Run the `schedule` test against the real systemd user instance |
| `LOCATE64_TEST_WINDOWS_SERVICE=1` | Run the Service test against the real Service Control Manager (needs an elevated shell) |
| `LOCATE64_REGENERATE_FIXTURES` | Rewrite the WASM test fixtures instead of comparing with them |
| `LOCATE64_UPDATE_POLL_MS` | Read by `locate64 update`: how often it looks for a stop request, in milliseconds. For tests only |
| `CI` | Fail instead of skip when the content tests cannot create symlinks (Windows) |
| `LOCATE64_CHROME` | The Chrome or Chromium for the browser tests. Default: one on `PATH`, else Playwright's |
| `PLAYWRIGHT_BROWSERS_PATH` | Where Playwright keeps its browsers (default `~/.cache/ms-playwright`) |
| `LOCATE64_WASM_PREOPEN` | `scripts/wasm-runner.mjs`: the directory the WASM program sees as `/` (default: the current one) |
| `LOCATE64_WASM_REPORT_RSS` | `scripts/wasm-runner.mjs`: print the peak memory at the end |

The settings window's model test (`settings_window_model`) runs random edits:

| Variable | Default | Meaning |
|---|---|---|
| `MODEL_SEED` | none | Run only this seed |
| `MODEL_SEEDS` | `40` | How many seeds to run |
| `MODEL_OFFSET` | `0` | Start after this seed |
| `MODEL_TAIL` | `25` | Steps printed on a failure |
| `MODEL_FULL` | off | Do not shorten the printed steps |
| `MODEL_VIEW` | off | Also record what the window shows after each step |

### Benchmarks

See [benchmarks.md](benchmarks.md).

| Variable | Default | Meaning |
|---|---|---|
| `LOCATE64_BENCH_ENTRIES` | `10000000`; `1000000` for `build_load` and `export_sync` | Entries in the synthetic Index |
| `LOCATE64_BENCH_FILES` | `200000` | Files in the tree of the `update` benchmark |
| `LOCATE64_BENCH_TRANSFORM=1` | off | Build the Index with a Transform |
| `LOCATE64_BENCH_REPS` | `10` | Repetitions in the `best_of` example |
| `LOCATE64_BENCH_STEP` | `export` | `export_sync`: `export` or `delta` |
| `LOCATE64_BENCH_INDEX` | none | `export_sync`: a file to keep the Index in between runs |
| `LOCATE64_BENCH_PACK` | none | `export_sync`: a file to write the Chunks to, for the sync benchmarks |
| `LOCATE64_BENCH_TIMEOUT` | `600` | `web/tests/browser/sync-bench.mjs`: seconds before it gives up |

### Helper scripts

| Variable | Default | Read by |
|---|---|---|
| `LOCATE64_SMOKE_PORT` | `18080` | `scripts/docker-smoke.sh`, `scripts/docker-smoke-ffmpeg.sh`: the host port |
| `LOCATE64_PROXY_TEST_PORT` | `18090` | `scripts/proxy-tests.sh`: the first host port |
| `LOCATE64_PROXY_TEST_FILES` | `100000` | `scripts/proxy-tests.sh`: files in the test Database |
| `LOCATE64_PROXY_TEST_CPUS` | `1` | `scripts/proxy-tests.sh`: CPUs the Server gets in the streaming check |
| `LOCATE64_BUILD_DIR` | `~/.cache/locate64-tickets/target` | `scripts/cargo-dirs.sh`: build directory on disk |
| `LOCATE64_RAM_DIR` | `/tmp/locate64-cargo` | `scripts/cargo-dirs.sh`: directory for the files that change on every build |
| `CARGO_BUILD_BUILD_DIR`, else `CARGO_TARGET_DIR` | none, required | `scripts/prune-own-builds.sh`: the build directory to clean |
| `PRUNE_WINDOW_HOURS` | `2` | `scripts/prune-own-builds.sh`: keep builds written this close to the newest |
| `STALE_SECS` | `300` | `scripts/stale-guard.sh`: idle seconds before the command is stopped |
| `STALE_POLL` | `10` | `scripts/stale-guard.sh`: seconds between checks |
