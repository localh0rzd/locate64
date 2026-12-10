# 01: `locate64 remote list` shows the stored Servers

**What to build:** a `list` action for `locate64 remote` (`RemoteAction` in `crates/locate64-cli/src/cli.rs`, dispatched in `crates/locate64-cli/src/remote_cmd.rs`). It prints the Servers stored in the config's `[servers]` table, so a user can see which Servers are configured without opening `config.toml`. It reads only the config and makes no network request.

Output, one row per stored Server in URL order, with a header row and aligned columns (like the other human-readable CLI output):

| Column | Content |
|---|---|
| (marker) | `*` on the Server `remote search` uses without `--server` (the `Pick::Search` default of `pick_server`), blank otherwise and on every row when there is no such default |
| `SERVER` | the URL as stored |
| `USER` | the username; `-` for a Guest Server |
| `STATE` | `signed in` (has a token id), `signed out` (no token id, not a Guest), `guest` |
| `CERT` | `pinned` when a self-signed certificate fingerprint is pinned, else `system` |
| `SYNCED` | the Databases marked for syncing, comma-separated, or `-` |

- With no Server stored, print `no Servers stored; run \`locate64 remote login <url>\`` (with the usual `--config` hint when a non-default config is in use, as `pick_server`'s messages do) on stderr and exit 0.
- The token, the token id and the fingerprint itself are never printed.
- A config that does not parse fails like the other `remote` commands (exit 2).
- Mention `remote list` in the README's command-line snippet and in `docs/deployment.md` where `remote login` is described.

**Blocked by:** none

**Status:** done

- [x] `locate64 remote list` prints one row per stored Server with the columns above, in URL order
- [x] The `*` marks the Server `remote search` picks without `--server`, and no row when it would refuse to pick one
- [x] Signed-in, signed-out and Guest Servers show the right `USER` and `STATE`
- [x] No Servers stored: the hint on stderr, exit 0
- [x] No secret (token, token id, fingerprint) appears in the output
- [x] Integration tests in `crates/locate64-cli/tests/remote.rs` cover the cases above (they need no running Server: write the config directly or log in against the test Server already used there)
- [x] README and `docs/deployment.md` mention the command

## Comments

- 2026-12-10 (orchestrator): implemented and reviewed. The review led to a shared `load_servers` helper (list, login, search, sync), display-width padding, a Server-free test fixture whose stored URLs refuse connections, and a single-Server `*` test. 4 `remote_list` tests pass, and clippy is clean. Two locate64-cli integration tests fail on unmodified HEAD too, so this ticket didn't cause them: `update_survives_its_stderr_reader_going_away` (exit 101) and `remote_search_matches_local_search_in_every_format_and_exit_code` (warning-filter mismatch).
