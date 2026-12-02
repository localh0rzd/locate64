#!/usr/bin/env bash
# Prints the image references (one per line) that a release tag publishes for
# one variant. Used by .github/workflows/release.yml and tested by
# scripts/test-image-tags.sh.
#
#   scripts/image-tags.sh VARIANT TAG IMAGE [TAGS_FILE]
#   VARIANT  plain | ffmpeg   (ffmpeg adds the "-ffmpeg" suffix to every tag)
#   TAG      v1.2.3 or a pre-release such as v1.2.3-rc.1
#   IMAGE    ghcr.io/owner/locate64 (lower case)
#   TAGS_FILE  the repository's existing release tags, one per line
#            (`git tag --list 'v*'`). A floating tag is left out when a newer
#            release would own it: `latest` unless TAG is the highest release,
#            MAJOR if a newer release has that major, MAJOR.MINOR if a newer
#            patch of that line exists. Without it nothing else is known.
#
# v1.2.3         -> 1.2.3 1.2 1 latest
# v0.1.0         -> 0.1.0 0.1 latest      (no "0": a 0.x minor may break)
# v1.2.3-rc.1    -> 1.2.3-rc.1            (a pre-release never moves a floating tag)
set -euo pipefail

{ [ $# -eq 3 ] || [ $# -eq 4 ]; } || { echo "usage: $0 plain|ffmpeg TAG IMAGE [TAGS_FILE]" >&2; exit 2; }
variant="$1" tag="$2" image="$3" tags_file="${4:-/dev/null}"

case "$variant" in
  plain) suffix="" ;;
  ffmpeg) suffix="-ffmpeg" ;;
  *) echo "unknown variant: $variant" >&2; exit 2 ;;
esac

num='(0|[1-9][0-9]*)'
re="^v$num\\.$num\\.$num(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?\$"
[[ "$tag" =~ $re ]] || { echo "not a release tag (want vMAJOR.MINOR.PATCH[-PRERELEASE]): $tag" >&2; exit 1; }
major="${BASH_REMATCH[1]}" minor="${BASH_REMATCH[2]}"
full="${tag#v}"

patch="${BASH_REMATCH[3]}"
tags=("$full")
if [[ "$full" != *-* ]]; then
  # Are there newer releases that own latest, MAJOR or MAJOR.MINOR?
  newer_any=0 newer_major=0 newer_minor=0
  while IFS= read -r other; do
    [[ "$other" =~ $re ]] || continue
    [[ "$other" != *-* ]] || continue
    o1="${BASH_REMATCH[1]}" o2="${BASH_REMATCH[2]}" o3="${BASH_REMATCH[3]}"
    if (( o1 > major || (o1 == major && (o2 > minor || (o2 == minor && o3 > patch))) )); then
      newer_any=1
      [ "$o1" = "$major" ] && newer_major=1
      [ "$o1" = "$major" ] && [ "$o2" = "$minor" ] && newer_minor=1
    fi
  done < "$tags_file"
  [ "$newer_minor" = 1 ] || tags+=("$major.$minor")
  [ "$major" = 0 ] || [ "$newer_major" = 1 ] || tags+=("$major")
  [ "$newer_any" = 1 ] || tags+=(latest)
fi
for t in "${tags[@]}"; do
  echo "$image:$t$suffix"
done
