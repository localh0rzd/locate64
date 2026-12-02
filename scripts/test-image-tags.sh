#!/usr/bin/env bash
# Tests scripts/image-tags.sh: which image tags a release tag produces for each
# variant. Expected values are written out by hand from the rules in
# docs/deployment.md ("Container images").
#
#   scripts/test-image-tags.sh
set -uo pipefail

cd "$(dirname "$0")/.."
img=ghcr.io/o/locate64
fail=0
existing="$(mktemp)"
trap 'rm -f "$existing"' EXIT
# have TAG...: the release tags that already exist in the repository
have() { printf '%s\n' "$@" > "$existing"; }
have

# expect VARIANT TAG EXPECTED_TAGS... (suffixes after "$img:", space-separated)
expect() {
  local variant="$1" tag="$2" want="" got
  shift 2
  for t in "$@"; do want+="$img:$t"$'\n'; done
  got="$(scripts/image-tags.sh "$variant" "$tag" "$img" "$existing" 2>&1)" || got="$got (exit $?)"
  got+=$'\n'
  if [ "$got" != "$want" ]; then
    echo "FAIL $variant $tag" >&2
    echo "  want: $(echo -n "$want" | tr '\n' ' ')" >&2
    echo "  got:  $(echo -n "$got" | tr '\n' ' ')" >&2
    fail=1
  fi
}

# expect_reject TAG: not a release tag, nothing is printed, exit code is 1
expect_reject() {
  local out
  if out="$(scripts/image-tags.sh plain "$1" "$img" "$existing" 2>/dev/null)"; then
    echo "FAIL $1 was accepted: $out" >&2; fail=1
  elif [ -n "$out" ]; then
    echo "FAIL $1 printed tags before failing: $out" >&2; fail=1
  fi
}

expect plain  v1.2.3 1.2.3 1.2 1 latest
expect ffmpeg v1.2.3 1.2.3-ffmpeg 1.2-ffmpeg 1-ffmpeg latest-ffmpeg
expect plain  v10.20.30 10.20.30 10.20 10 latest
# Pre-releases are only addressable by their full version.
expect plain  v1.2.3-rc.1 1.2.3-rc.1
expect ffmpeg v1.2.3-rc.1 1.2.3-rc.1-ffmpeg
expect plain  v1.2.0-rc1 1.2.0-rc1
# 0.x: a minor bump may break, so no floating "0".
expect plain  v0.1.0 0.1.0 0.1 latest
expect ffmpeg v0.1.0 0.1.0-ffmpeg 0.1-ffmpeg latest-ffmpeg
expect plain  v0.1.0-rc.1 0.1.0-rc.1

# Floating tags never move backwards.
have v1.2.3 v1.2.2 v1.1.9 v1.0.0 v0.9.0
expect plain v1.2.3 1.2.3 1.2 1 latest        # itself in the list changes nothing
have v1.2.3 v1.3.0
expect plain v1.2.4 1.2.4 1.2                  # newer minor in the major: no 1, no latest
have v1.2.3 v1.2.5 v1.0.0
expect plain v1.2.4 1.2.4                      # newer patch in the major: no 1.2, no 1, no latest
have v1.2.3 v1.2.5 v1.3.0
expect plain v1.2.4 1.2.4                      # newer patch and minor: nothing floats
have v2.0.0 v1.9.0
expect plain v1.9.1 1.9.1 1.9 1                # newer major only: no latest
have v1.2.9 v2.0.0
expect ffmpeg v1.2.3 1.2.3-ffmpeg              # a newer patch and a newer major
have v1.9.9 v1.2.3
expect plain v1.9.9 1.9.9 1.9 1 latest
# Pre-releases and junk in the list do not count.
have v2.0.0-rc.1 v9.9.9-beta junk v1.2.3+x
expect plain v1.2.4 1.2.4 1.2 1 latest
have v1.2.4-rc.1
expect plain v1.2.4 1.2.4 1.2 1 latest
# 0.x
have v0.2.0
expect plain v0.1.5 0.1.5 0.1
have
expect_reject 1.2.3
expect_reject v1.2
expect_reject v1.2.3.4
expect_reject v01.2.3
expect_reject refs/tags/v1.2.3
expect_reject 'v1.2.3+build'
expect_reject v1.2.3-
expect_reject 'v1.2.3-rc 1'
scripts/image-tags.sh bogus v1.2.3 "$img" >/dev/null 2>&1 && { echo "FAIL unknown variant accepted" >&2; fail=1; }

[ "$fail" = 0 ] && echo "image-tags: all passed"
exit "$fail"
