# Implementation workflow

How a ticket from `.scratch/<feature>/issues/` gets built and reviewed. The main session **orchestrates**; it does not write the implementation itself.

Two custom subagents in `.claude/agents/` do the work. Their files pin the model, effort, tools and preloaded skills, so each starts with a small context: no MCP servers, no browser tools, only the one skill it needs.

| Agent | Model / effort | Tools | Preloaded skill |
|---|---|---|---|
| `locate64-implementer` | Sonnet / medium | Read, Edit, Write, Bash | `tdd` |
| `locate64-reviewer` | Opus / medium | Read, Bash (read-only use) | `code-review` |

Neither has the `Skill` tool, so they can't pull in other skills mid-run.

## Per ticket

1. **Pick the ticket.** Blockers first: only start a ticket whose `Blocked by:` tickets are all done. The working tree must be clean. Note `git rev-parse HEAD` as the review base. Create the ticket's build directory with `mkdir -p ~/.cache/locate64-tickets && mktemp -d ~/.cache/locate64-tickets/build-XXXXXX` (on disk, outside the repo) and give its path to every subagent of the ticket as `CARGO_TARGET_DIR`.

2. **Implement.** Spawn `locate64-implementer` with the ticket path. It builds test-first and leaves changes **uncommitted**, then reports files touched, tests added, the full-suite result and anything it skipped.

3. **Review.** Spawn a fresh `locate64-reviewer` (never the implementer continued) with the ticket path and the review base. It reviews the uncommitted diff on two axes (Standards, Spec) in one pass and reports findings; it edits nothing.

4. **Fix.** Send the findings back to the step-2 implementer with `SendMessage`, so it keeps its context. If the fixes are non-trivial, repeat step 3 with a new reviewer.

5. **Close out.** The orchestrator runs the tests (with the same `CARGO_TARGET_DIR`), reports `du -sh` of the build directory to the user, then deletes the build directory. It sets the ticket's `Status:` line to done (per `issue-tracker.md`), and commits only when the user asks.

## Rules

- Always use these two agent types; don't substitute `general-purpose` or pass other models.
- Implementer and reviewer are always different agents, so the review sees the code cold.
- One ticket at a time.
- Subagents run every command at nice +19 (`nice -n 19 ...`); both agent files say so.
- Throwaway output goes to `/tmp`, not the repo or `target/`. Each subagent makes its own directory with `mktemp -d /tmp/locate64-XXXXXX`. Logs, captured test output, probe programs and one-off scripts go there; cargo builds never do (see below). The subagent deletes each scratch file as soon as it has read what it needs, and deletes the directory before it reports back. Cargo's build output goes to the per-ticket build directory under `~/.cache/locate64-tickets/` (see step 1), never to the repo's `target/`. Implementer and reviewer share it, and only the orchestrator deletes it. Both agent files say so.
- At close-out the orchestrator checks that no stray files are left in the repo, that no repo `target/` exists, and that the build directory, `~/.cache/locate64-tickets/` leftovers and every `/tmp/locate64-*` scratch directory are gone. It deletes anything the ticket's subagents left.
- The build directory is not under `/tmp`: `/tmp` is a 16 GB RAM-backed tmpfs with a quota, and a cold full-workspace test build hit "Disk quota exceeded" there at 13 GB (2026-11-25).
