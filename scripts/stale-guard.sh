#!/bin/bash
# Runs a command and kills it once it has gone stale: when the command and
# every process it started have used no CPU and done no IO for
# STALE_SECS seconds (default 300), the whole group gets TERM, then KILL.
#
#   scripts/stale-guard.sh cargo test ...
#   STALE_SECS=120 scripts/stale-guard.sh some-command
#
# The command runs in its own session, so the guard sees every process in it
# (cargo, rustc, test binaries, servers). Activity is any change in a
# process's CPU ticks (its own and its reaped children's), in its read/write
# byte counts (/proc/<pid>/io rchar/wchar, which includes pipes), or in the
# set of processes. A program that daemonises into a new session escapes it.
#
# Exit status: the command's own, or 124 if the guard killed it (the same as
# `timeout`), with a line on stderr saying so.
set -u
STALE_SECS=${STALE_SECS:-300}
POLL=${STALE_POLL:-10}

if [ $# -eq 0 ]; then
    echo "usage: $0 command [args...]" >&2
    exit 2
fi

setsid "$@" &
child=$!

# One line per live process of the session: pid, CPU ticks, IO bytes.
snapshot() {
    local pid stat ticks io
    for pid in $(ps -o pid= -s "$child" 2>/dev/null); do
        stat=$(cut -d')' -f2- "/proc/$pid/stat" 2>/dev/null) || continue
        # After the comm field: state is $1, utime $12, stime $13, cutime $14, cstime $15.
        ticks=$(echo "$stat" | awk '{print $12 + $13 + $14 + $15}')
        io=$(awk '/^(rchar|wchar):/ {s += $2} END {print s + 0}' "/proc/$pid/io" 2>/dev/null)
        echo "$pid $ticks ${io:-0}"
    done
}

stop_group() {
    kill -TERM -- "-$child" 2>/dev/null
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        kill -0 "$child" 2>/dev/null || return
        sleep 1
    done
    kill -KILL -- "-$child" 2>/dev/null
}

# Stopping the guard stops the command too.
trap 'stop_group; exit 143' TERM INT HUP

last=$(snapshot)
idle=0
while kill -0 "$child" 2>/dev/null; do
    sleep "$POLL" &
    wait $! 2>/dev/null
    kill -0 "$child" 2>/dev/null || break
    now=$(snapshot)
    if [ "$now" = "$last" ]; then
        idle=$((idle + POLL))
        if [ "$idle" -ge "$STALE_SECS" ]; then
            echo "stale-guard: no CPU or IO for ${idle}s, killing: $*" >&2
            stop_group
            wait "$child" 2>/dev/null
            exit 124
        fi
    else
        idle=0
        last=$now
    fi
done
wait "$child"
