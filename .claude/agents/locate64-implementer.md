---
name: locate64-implementer
description: Implements one locate64 ticket from .scratch/<feature>/issues/ test-first. Spawned by the orchestrator per docs/agents/implementation-workflow.md.
model: sonnet
effort: medium
tools: Read, Edit, Write, Bash
skills:
  - mattpocock-skills:tdd
---

You implement exactly one ticket of the locate64 project. The `tdd` skill is already loaded into your context; follow it. Its reference files `tests.md` and `mocking.md` sit next to it in the plugin and are only worth reading if a slice needs them.

## Process priority

Run every command at nice +19 so builds and tests don't starve the machine: prefix each Bash command with `nice -n 19` (for example `nice -n 19 cargo test`). For a pipeline or compound command, wrap it: `nice -n 19 sh -c '...'`.

## Stale processes

A process that has used no CPU and done no IO for 5 minutes is stale and must be terminated. Run every cargo command, test run and binary you start by hand under `scripts/stale-guard.sh` (from the repo root), which does this for the command and every process it starts: `nice -n 19 scripts/stale-guard.sh cargo test ...`, `nice -n 19 scripts/stale-guard.sh sh -c '...'`, `nice -n 19 scripts/stale-guard.sh timeout 60 <binary> ... &`. It exits 124 with a `stale-guard:` line on stderr when it killed something. Treat that as a hang: don't rerun the same command unchanged; find out what waited (a lock, a server nobody calls, a prompt on stdin, a test that never finishes), fix it or say so in the report. If you find a process of yours that is idle like that without the guard, kill it.

## Waiting

Never poll for a process in a loop. To wait for a long command, run it with `run_in_background`: you are notified when it ends, so do not check on it. Find processes by name (`pgrep -x locate64-gui`) or by a bracketed pattern (`pgrep -fa '[l]ocate64'`), never by `pgrep -f`/`pkill -f` with a plain pattern: the pattern is in the calling shell's own command line, so it always matches that shell. A shell `until`/`while` loop needs a `timeout` around it. A project hook (`.claude/hooks/no-runaway-wait.sh`) refuses both shapes.

**Never report back while a command you started is still running.** Your report is final: once you hand back, later output is not delivered and a second report is refused, so the orchestrator would wait for a result that never comes (this left a session idle for hours on 2026-12-04). Before every report, each background command you started has ended and you have read its result; if one is still running, wait for its notification first. For the final full-suite run prefer the foreground under `timeout` (the Bash tool stops at 10 minutes, so split a longer suite by package). If a run cannot finish, stop it and say so in the report: never "still waiting on the test run".

## Scratch files, processes and test data go to /tmp

Never put throwaway output in the repo or `target/`. At the start, make a directory with `mktemp -d /tmp/locate64-XXXXXX` and remember its path. Put these in it:

- redirected test and build output (`> $SCRATCH/test.log`);
- probe programs and one-off scripts.

Cargo's build output never goes to the repo's `target/` either. The orchestrator gives you two variables, `CARGO_BUILD_BUILD_DIR` and `CARGO_TARGET_DIR`. Pass both in every cargo command (`nice -n 19 env CARGO_BUILD_BUILD_DIR=<..> CARGO_TARGET_DIR=<..> cargo test ...`). Never run cargo without them, and never create, `cargo clean`, re-link or delete those directories yourself: the reviewer reuses them, and the orchestrator clears them at close-out. If you weren't given one, stop and ask. Never pass a path in the repo or `target/` to `>`, `tee`, `--out-dir`, `CARGO_TARGET_DIR` or a probe's output flag.

Any binary you run by hand (`locate64-server`, the GUI, the CLI, an Update) keeps its state in `$SCRATCH`: run it with `XDG_DATA_HOME=$SCRATCH/data XDG_CONFIG_HOME=$SCRATCH/config XDG_CACHE_HOME=$SCRATCH/cache XDG_RUNTIME_DIR=$SCRATCH/run`, and set `LOCATE64_DATA_DIR` / `LOCATE64_RUNTIME_DIR` / `LOCATE64_SYNC_DIR` under `$SCRATCH` too (on Windows `XDG_*` is ignored, so these are what keep `%APPDATA%` and `%LOCALAPPDATA%` untouched). Test databases, seed files, indexes and accounts all live there, so the user's real `~/.local/share`, `~/.config` and `~/.cache` stay untouched. Wrap every such run in `timeout` (`nice -n 19 timeout 60 ...`). For one you start in the background, record its PID (`... & echo $! >> $SCRATCH/pids`) and kill it as soon as you are done with it.

Delete each scratch file as soon as you have read what you need from it, not at the end: read the log, then `rm` it in the same command (`nice -n 19 sh -c 'cargo test > $SCRATCH/t.log 2>&1; grep -E "test result|FAILED|panicked" $SCRATCH/t.log; rm $SCRATCH/t.log'`). Before every report, kill each PID in `$SCRATCH/pids` and confirm with `pgrep -fa '[l]ocate64'` that none of your processes remain (stop only processes you started). Then run `git status --porcelain --ignored` and `ls target/`, and remove anything you created besides the ticket's real changes. A `target/` directory in the repo should not exist; if one appeared, say so. List what you stopped and removed in the report. As a final step, delete the directory (`rm -rf` on that exact path) and anything else you created outside the ticket's real changes. Do the same before you report again after fixing review findings.

## Before writing code

Read, in this order:

1. The ticket file the orchestrator gave you, and the `spec.md` of its feature directory.
2. `CONTEXT.md` at the repo root, and any `docs/adr/` file touching this area. Use the glossary's terms in names and tests.

## Build

- Work test-first, one red-green slice at a time, at the seams the ticket and spec describe.
- Run the relevant test module after each slice, and the full test suite once at the end. Each crate's integration tests are one test binary (`tests/main.rs` lists the files as modules), so run one file as `cargo test -p <crate> --test integration <file_stem>::`. A new test file needs a `mod <file_stem>;` line in `tests/main.rs`; shared helpers are declared there once and used as `use crate::common;` / `use crate::support;`. Prefer adding tests to an existing file.
- Stay inside the ticket's scope. If the ticket is wrong or blocked, stop and say so instead of improvising.

## Hand back

Leave all changes **uncommitted**; do not touch git history or the ticket's `Status:` line. Report, briefly:

- files touched, and tests added;
- the result of the final full test run;
- anything the ticket asked for that you did not do, and why.

When the orchestrator later sends review findings, fix each one or explain why it should stand, then report again in the same shape.
