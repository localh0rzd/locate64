# Implementation workflow

How a ticket from `.scratch/<feature>/issues/` gets built and reviewed. The main session **orchestrates**; it does not write the implementation itself.

Two custom subagents in `.claude/agents/` do the work. Their files pin the model, effort, tools and preloaded skills, so each starts with a small context: no MCP servers, no browser tools, only the one skill it needs.

| Agent | Model / effort | Tools | Preloaded skill |
|---|---|---|---|
| `locate64-implementer` | Sonnet / medium | Read, Edit, Write, Bash | `tdd` |
| `locate64-reviewer` | Opus / medium | Read, Bash (read-only use) | `code-review` |

Neither has the `Skill` tool, so they can't pull in other skills mid-run.

## Per ticket

1. **Pick the ticket.** Blockers first: only start a ticket whose `Blocked by:` tickets are all done. The working tree must be clean. Note `git rev-parse HEAD` as the review base. Run `scripts/cargo-dirs.sh` (idempotent; it must run again after a reboot) and give the two variables it prints, `CARGO_BUILD_BUILD_DIR` and `CARGO_TARGET_DIR`, to every subagent of the ticket. The build dir `~/.cache/locate64-tickets/target` is on disk, outside the repo, and keeps dependency builds between tickets and reboots. locate64's own packages, the incremental caches, the test scratch dir and the final binaries are symlinked or placed under the RAM-backed `/tmp/locate64-cargo`, so rebuilds barely write to the SSD (~0.02 GB per edit, down from ~1.2 GB).

2. **Implement.** Spawn `locate64-implementer` with the ticket path. It builds test-first and leaves changes **uncommitted**, then reports files touched, tests added, the full-suite result and anything it skipped.

3. **Review.** Spawn a fresh `locate64-reviewer` (never the implementer continued) with the ticket path and the review base. It reviews the uncommitted diff on two axes (Standards, Spec) in one pass and reports findings; it edits nothing. It also checks the focus rule (see `.claude/agents/locate64-reviewer.md`): nothing appears, disappears, moves or changes because focus moved.

4. **Fix.** Send the findings back to the step-2 implementer with `SendMessage`, so it keeps its context. If the fixes are non-trivial, repeat step 3 with a new reviewer.

5. **Close out.** The orchestrator runs the tests (with the same two variables), then frees the RAM with `rm -rf /tmp/locate64-cargo && scripts/cargo-dirs.sh` and reports `du -sh /tmp/locate64-cargo` before that. Once no cargo command is running, it deletes the stale builds of locate64's own packages with `scripts/prune-own-builds.sh` (same `CARGO_BUILD_BUILD_DIR`) and reports the MB it freed: every edit makes cargo build an own package under a new hash and leaves the old one behind. The script keeps the latest build of each own package and never touches dependencies. Dependency builds are never purged. It sets the ticket's `Status:` line to done (per `issue-tracker.md`), and commits only when the user asks.

## Rules

- Always use these two agent types; don't substitute `general-purpose` or pass other models.
- Implementer and reviewer are always different agents, so the review sees the code cold.
- One ticket at a time.
- Subagents run every command at nice +19 (`nice -n 19 ...`); both agent files say so.
- No agent polls for a process in a loop. `pgrep -f`/`pkill -f` with a plain pattern always matches the shell running it, which once left a subagent's `until ! pgrep -f ...` wait spinning for about seven hours (2026-11-30). A sleep loop is not idle to the stale guard, so that guard does not catch it. The project hook `.claude/hooks/no-runaway-wait.sh` (registered in `.claude/settings.json`) refuses `pgrep -f`/`pkill -f` without a bracketed pattern, and `until`/`while` loops with no `timeout`.
- **No turn ends on a pending result.** A subagent's report is final: it reports only after every command it started has ended (both agent files say so). The orchestrator never ends its turn "waiting for the agent to finish". When a report is partial or says something is still running, the orchestrator, in the same turn, checks the tree itself (`git status`, the tests) and carries on, or asks the agent for the missing result with `SendMessage`. On 2026-12-04 an implementer handed back while its own test run was still going, its second report was refused, and the orchestrator ended its turn to wait for it: the session sat idle for hours with the review fixes uncommitted.
- A process that has used no CPU and done no IO for 5 minutes is stale and is terminated. Subagents run every cargo command, test run and binary they start under `scripts/stale-guard.sh`, which watches the command's whole session and sends TERM, then KILL, after `STALE_SECS` (default 300) idle seconds, exiting 124. Both agent files say so. A guard kill is a hang to explain, not a run to retry. This also ends a Server or GUI left waiting with nobody calling it; the orchestrator's own by-hand GUI checks run without the guard and are stopped by hand.
- Throwaway output goes to `/tmp`, not the repo or `target/`. Each subagent makes its own directory with `mktemp -d /tmp/locate64-XXXXXX`. Logs, captured test output, probe programs and one-off scripts go there; cargo builds never do (see below). The subagent deletes each scratch file as soon as it has read what it needs, and deletes the directory before it reports back. Cargo's build output goes to the two directories from step 1, never to the repo's `target/`. Implementer and reviewer share them; neither cleans, deletes or re-links them. Both agent files say so.
- Each subagent cleans up after itself before every report: it stops every process it started (servers, GUI, Updates, background helpers, each run under `timeout`) and keeps test data (databases, seed files, indexes, accounts) under its scratch directory by pointing the `XDG_*` and `LOCATE64_DATA_DIR` / `LOCATE64_RUNTIME_DIR` / `LOCATE64_SYNC_DIR` variables there (on Windows `XDG_*` is ignored, so the `LOCATE64_*` ones are what keep `%APPDATA%` and `%LOCALAPPDATA%` untouched), so the user's real data, config and cache dirs are never touched.
- At close-out the orchestrator checks that no subagent's `locate64` process is still running (`pgrep -fa '[l]ocate64'`), that no stray files are left in the repo, that no repo `target/` exists, that `~/.cache/locate64-tickets/` holds nothing but `target/`, and that every `/tmp/locate64-*` scratch directory other than `/tmp/locate64-cargo` is gone. It deletes anything the ticket's subagents left.
- Dependencies stay on disk because `/tmp` is a 16 GB RAM-backed tmpfs with a quota: a cold full-workspace test build hit "Disk quota exceeded" there at 13 GB (2026-11-25). The locate64-only part is ~3 GB.
- Tests wait, tell time and hook into components in one way per crate: see `test-seams.md`.

## On Windows

- `scripts/cargo-dirs.sh` and `scripts/stale-guard.sh` need Linux (`/proc`, `setsid`, a RAM-backed `/tmp`). On Windows the orchestrator gives both cargo variables the one on-disk directory `C:/Users/<user>/.cache/locate64-tickets/target-win`, and subagents wrap commands in `timeout` instead of the stale guard (`stale-guard.sh` fails at once there: `setsid: command not found`). With no RAM-backed `/tmp` there, own-package builds pile up on disk (66 GB by 2026-12-09), so the close-out run of `scripts/prune-own-builds.sh` is what keeps `target-win` small; it runs under Git Bash.
- Tests ignored on Windows cite the ticket that owns the gap (`#[cfg_attr(windows, ignore = "<feature>/<NN> ...")]`); test-only portability gaps cite `windows-support/02`.
- The Windows machine is the user's live desktop. Subagents do not open files, folders, URLs or apps there (Notepad, Explorer, the browser) unless the orchestrator asks for that run; such tests stay `#[ignore]`d. The GUI may be started for a by-hand check, but it is closed afterwards.
