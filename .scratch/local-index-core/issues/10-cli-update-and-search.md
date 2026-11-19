# 10: `locate64 update` and `locate64 search` CLI

**What to build:** The `locate64` binary's local commands (see `../spec.md`, "CLI"). `update [db…] [--wait] [--config]` updates all or the named Databases, prints progress and a summary (Entries, time, errors), and exits non-zero if any Database failed. `search <query>` takes Query text plus convenience flags (`--ext`, `--type`, `--size`, `--modified`, `--db`, `--case`, `--sort`, `--reverse`, `-n`, `--count`), which are translated into Query text and ANDed. The CLI has no matching logic of its own. Output: plain paths (default), `-0`, `--columns`, `--json`, `--ndjson`. Exit codes are 0 with Hits, 1 with none, 2 on errors. A few end-to-end tests run the binary against a temp config and tree; they don't re-test matching.

**Blocked by:** 06, 09

**Status:** ready-for-agent

- [ ] `update` with and without Database names; non-zero exit when one fails; `--wait` behaviour
- [ ] Each convenience flag produces the same Hits as the equivalent Query text
- [ ] `-0` output survives names containing newlines
- [ ] `--json`/`--ndjson` include every Hit field
- [ ] Exit codes 0 / 1 / 2
- [ ] A "no Index" Database suggests running `locate64 update`
- [ ] Parse errors print the Query with a caret at the error position
