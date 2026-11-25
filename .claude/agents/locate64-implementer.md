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

## Scratch files go to /tmp

Never put throwaway output in the repo or `target/`. At the start, make a directory with `mktemp -d /tmp/locate64-XXXXXX` and remember its path. Put these in it:

- redirected test and build output (`> $SCRATCH/test.log`);
- probe programs and one-off scripts.

Cargo's build output never goes to the repo's `target/` either. The orchestrator gives you the shared build directory under `~/.cache/locate64-tickets/` (it persists between tickets so dependency builds are reused). Export it as `CARGO_TARGET_DIR` in every cargo command (`nice -n 19 env CARGO_TARGET_DIR=<that dir> cargo test ...`). Never run cargo without it, and never create, `cargo clean` or delete it yourself: the reviewer reuses it, and the orchestrator purges the locate64 artifacts at close-out. If you weren't given one, stop and ask. Never pass a path in the repo or `target/` to `>`, `tee`, `--out-dir`, `CARGO_TARGET_DIR` or a probe's output flag.

Delete each scratch file as soon as you have read what you need from it, not at the end: read the log, then `rm` it in the same command (`nice -n 19 sh -c 'cargo test > $SCRATCH/t.log 2>&1; grep -E "test result|FAILED|panicked" $SCRATCH/t.log; rm $SCRATCH/t.log'`). Before every report, run `git status --porcelain --ignored` and `ls target/`, and remove anything you created besides the ticket's real changes. A `target/` directory in the repo should not exist; if one appeared, say so. List what you removed in the report. As a final step, delete the directory (`rm -rf` on that exact path) and anything else you created outside the ticket's real changes. Do the same before you report again after fixing review findings.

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
