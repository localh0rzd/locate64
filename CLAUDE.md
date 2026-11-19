# locate64

## Agent skills

### Issue tracker

Issues live as local markdown files under `.scratch/<feature>/issues/`. See `docs/agents/issue-tracker.md`.

### Triage labels

Default vocabulary: `needs-triage`, `needs-info`, `ready-for-agent`, `ready-for-human`, `wontfix`. See `docs/agents/triage-labels.md`.

### Implementation workflow

Each ticket is implemented by the `locate64-implementer` subagent (Sonnet, medium), then reviewed by a separate `locate64-reviewer` subagent (Opus, medium). Both are defined in `.claude/agents/`. See `docs/agents/implementation-workflow.md`.

### Domain docs

Single-context: `CONTEXT.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
