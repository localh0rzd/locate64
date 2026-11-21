# Implementation workflow

How a ticket from `.scratch/<feature>/issues/` gets built and reviewed. The main session **orchestrates**; it does not write the implementation itself.

Two custom subagents in `.claude/agents/` do the work. Their files pin the model, effort, tools and preloaded skills, so each starts with a small context: no MCP servers, no browser tools, only the one skill it needs.

| Agent | Model / effort | Tools | Preloaded skill |
|---|---|---|---|
| `locate64-implementer` | Sonnet / medium | Read, Edit, Write, Bash | `tdd` |
| `locate64-reviewer` | Opus / medium | Read, Bash (read-only use) | `code-review` |

Neither has the `Skill` tool, so they can't pull in other skills mid-run.

## Per ticket

1. **Pick the ticket.** Blockers first: only start a ticket whose `Blocked by:` tickets are all done. The working tree must be clean. Note `git rev-parse HEAD` as the review base.

2. **Implement.** Spawn `locate64-implementer` with the ticket path. It builds test-first and leaves changes **uncommitted**, then reports files touched, tests added, the full-suite result and anything it skipped.

3. **Review.** Spawn a fresh `locate64-reviewer` (never the implementer continued) with the ticket path and the review base. It reviews the uncommitted diff on two axes (Standards, Spec) in one pass and reports findings; it edits nothing.

4. **Fix.** Send the findings back to the step-2 implementer with `SendMessage`, so it keeps its context. If the fixes are non-trivial, repeat step 3 with a new reviewer.

5. **Close out.** The orchestrator runs the tests, sets the ticket's `Status:` line to done (per `issue-tracker.md`), and commits only when the user asks.

## Rules

- Always use these two agent types; don't substitute `general-purpose` or pass other models.
- Implementer and reviewer are always different agents, so the review sees the code cold.
- One ticket at a time.
- Subagents run every command at nice +19 (`nice -n 19 ...`); both agent files say so.
