# 14: `locate64 remote login` and `remote search`

**What to build:** The CLI's Server commands (story 19): `remote login <url>` signs in, creates an API token and stores it per Server in the client config (pinning the self-signed fingerprint on first use when the Server has no trusted certificate); `remote search <query>` runs a Server search with the same flags and output formats as local `search` (plain, `-0`, columns, JSON, NDJSON) and exit codes, consuming paged or Streaming responses transparently. Tested end-to-end against an in-process Server.

**Blocked by:** 07, 13; external prerequisite: `.scratch/local-index-core/issues/10` (CLI search flags and output formats)

**Status:** done

- [ ] `remote login` stores a token; later `remote search` uses it; a revoked token gives a clear sign-in prompt
- [ ] First connection to a self-signed Server shows the fingerprint and pins it; a changed certificate is refused
- [ ] Output and exit codes match local `search` for the same fixture
- [ ] A Streaming response produces correctly sorted output

## Comments

- From 03: sign-in (`POST /api/v1/session`) returns only a session cookie, no token. `remote login` must sign in, then `POST /api/v1/tokens {name}` with that cookie plus a non-empty `X-Locate64-Csrf` header, and store the returned token.
- From settings-window/06: the client-side `[servers."<url>"]` schema lives in core `Config` (`ServerDef`, `TokenStorage`, `Config::servers()` / `parse_servers`); reuse it for `remote login`.
- Implementation (server/14): the interactive pin prompt (`Pin this certificate ...? [y/N]`) and the no-echo terminal password prompt are not covered by tests, because the test harness has no pty; only `--accept-fingerprint` and `--password-stdin` are exercised end to end. Check both by hand on a real terminal. The CLI keeps tokens in a `0600` file only (no OS keychain support); logging in over an entry whose `token_storage` was `keychain` switches it to `file` and prints a note on stderr that the keychain entry is no longer used; `remote search` exits 3 when the user must sign in again.
