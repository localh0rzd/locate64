#!/usr/bin/env bash
# Delete stale build outputs of locate64's own packages from the cargo build dir.
#
# Every edit to a locate64 package makes cargo build it under a new hash, and the
# old hash directories stay behind (on Windows, where they are not on a RAM-backed
# /tmp, they grew to tens of GB within days). Dependencies are never touched: they
# rebuild slowly and their hashes only change when Cargo.lock or features do.
#
# For each own package (build/locate64-*/<hash> and incremental/locate64_*-<hash>,
# in every profile), the script finds the newest write in that package and keeps
# every hash directory written within PRUNE_WINDOW_HOURS (default 2) of it: the set
# built by the latest test/clippy run. Older ones are deleted. Deleting one that was
# still current is harmless: cargo rebuilds it.
#
# Usage: scripts/prune-own-builds.sh [-n]     (-n: list what would go, delete nothing)
# Needs CARGO_BUILD_BUILD_DIR (falls back to CARGO_TARGET_DIR). Run it only while no
# cargo command is running against that directory.
set -euo pipefail

dry_run=0
[[ "${1:-}" == "-n" ]] && dry_run=1

dir="${CARGO_BUILD_BUILD_DIR:-${CARGO_TARGET_DIR:-}}"
if [[ -z "$dir" || ! -d "$dir" ]]; then
    echo "prune-own-builds: set CARGO_BUILD_BUILD_DIR to the cargo build dir" >&2
    exit 1
fi
window=$(( ${PRUNE_WINDOW_HOURS:-2} * 3600 ))

newest_write() { # newest file mtime (epoch seconds) under $1, 0 if empty
    find -L "$1" -type f -printf '%T@\n' 2>/dev/null | sort -n | tail -1 | cut -d. -f1 | sed 's/^$/0/'
}

freed=0
prune_group() { # $@: hash directories of one package in one profile
    local dirs=("$@") when=() newest=0 i t d
    for i in "${!dirs[@]}"; do
        t=$(newest_write "${dirs[$i]}")
        when[i]=$t
        if (( t > newest )); then newest=$t; fi
    done
    for i in "${!dirs[@]}"; do
        d=${dirs[$i]}
        if (( when[i] < newest - window )); then
            local kb
            kb=$(du -sk "$d" 2>/dev/null | cut -f1)
            freed=$(( freed + ${kb:-0} ))
            if (( dry_run )); then echo "would delete $d"; else rm -rf "$d"; fi
        fi
    done
}

shopt -s nullglob
for profile in "$dir"/*/; do
    for pkg in "$profile"build/locate64-*/; do
        hashes=("$pkg"*/)
        (( ${#hashes[@]} > 1 )) && prune_group "${hashes[@]%/}"
    done
    if [[ -d "$profile"incremental ]]; then
        # incremental/<crate_name>-<hash>: group by crate name
        declare -A groups=()
        for inc in "$profile"incremental/locate64_*-*/; do
            name=$(basename "$inc")
            groups[${name%-*}]+="${inc%/}"$'\n'
        done
        for name in "${!groups[@]}"; do
            mapfile -t members < <(printf '%s' "${groups[$name]}")
            (( ${#members[@]} > 1 )) && prune_group "${members[@]}"
        done
        unset groups
    fi
done

verb=$([[ $dry_run == 1 ]] && echo "would free" || echo "freed")
echo "prune-own-builds: $verb $(( freed / 1024 )) MB"
