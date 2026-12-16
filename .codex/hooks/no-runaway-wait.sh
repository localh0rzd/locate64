#!/bin/bash
# PreToolUse hook for Bash: refuses the two command shapes that have left
# agents spinning for hours or killing their own shell.
#
# 1. `pgrep -f` / `pkill -f` with a plain pattern. The pattern is part of the
#    command line of the shell that runs it, so it always matches that shell:
#    `until ! pgrep -f X; do sleep 3; done` never ends, and `pkill -f X` kills
#    the caller. A pattern with a bracket (`'[l]ocate64'`) does not match
#    itself and is allowed.
# 2. A shell `until`/`while` loop (other than `while read`) with no `timeout`
#    in the command. A wait loop must have a bound.
#
# Exit 2 refuses the call and shows stderr to the agent.
cmd=$(jq -r '.tool_input.command // empty')
[ -z "$cmd" ] && exit 0

# pgrep/pkill at a command position (line start, after ; & | ( ! $( or a
# backtick, or after nice/timeout/sudo), so prose in a commit message passes.
pos='(^|[;&|(`!]|\$\(|\bdo|\bthen|\bnice([[:space:]]+-n[[:space:]]*[0-9]+)?|\btimeout[[:space:]]+[0-9.]+[smh]?|\bsudo)[[:space:]]*'
if grep -Eq "${pos}p(grep|kill)[[:space:]]+([^|;&]*[[:space:]])?(-[A-Za-z]*f[A-Za-z]*|--full)\b" <<<"$cmd"; then
    # Allowed only when every -f use has a bracketed pattern.
    if ! grep -Eq '\bp(grep|kill)\b[^|;&]*\[[^]]+\]' <<<"$cmd"; then
        cat >&2 <<'EOF'
Refused: `pgrep -f` / `pkill -f` with a plain pattern always matches the shell running this command (its command line contains the pattern), so a wait loop never ends and pkill kills its own shell.
Use one of:
- match the process name: `pgrep -x locate64-gui`, `pkill -x locate64-gui`;
- a bracketed pattern that cannot match itself: `pgrep -fa '[l]ocate64'`;
- PIDs you recorded: `kill $(cat $SCRATCH/pids)`, `wait $pid`, `tail --pid=$pid -f /dev/null`.
To wait for a background command started with run_in_background, do not poll at all: you are notified when it finishes.
EOF
        exit 2
    fi
fi

if grep -Eq '(^|[;&|({[:space:]])(until|while)[[:space:]]' <<<"$cmd" \
    && grep -Eq '(^|[;&|({[:space:]])(until|while)[[:space:]][^;]*;[[:space:]]*do\b' <<<"$cmd" \
    && ! grep -Eq '(^|[;&|({[:space:]])while[[:space:]]+(IFS=[^[:space:]]*[[:space:]]+)?read\b' <<<"$cmd" \
    && ! grep -Eq '\btimeout[[:space:]]' <<<"$cmd"; then
    cat >&2 <<'EOF'
Refused: a shell `until`/`while` loop with no bound. Wrap it in `timeout`, for example
  timeout 300 sh -c 'until test -e "$f"; do sleep 1; done'
and make sure the condition can become true. To wait for a background command started with run_in_background, do not poll: you are notified when it finishes.
EOF
    exit 2
fi
exit 0
