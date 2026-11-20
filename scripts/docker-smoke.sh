#!/usr/bin/env bash
# Container smoke test: runs the locate64 image against a read-only fixture
# Root and checks that it becomes healthy, that sign-in and search work over
# HTTP, that /config survives a restart, that `docker stop` exits cleanly
# within the timeout, and that the base path is honoured.
#
#   scripts/docker-smoke.sh [IMAGE]     (default: build ./Dockerfile as locate64:smoke)
set -euo pipefail

cd "$(dirname "$0")/.."
image="${1:-}"
if [ -z "$image" ]; then
  image=locate64:smoke
  docker build -t "$image" .
fi

work="$(mktemp -d)"
name="locate64-smoke-$$"
port="${LOCATE64_SMOKE_PORT:-18080}"
cleanup() {
  docker rm -f "$name" >/dev/null 2>&1 || true
  rm -rf "$work"
}
trap cleanup EXIT

mkdir -p "$work/fixture/docs" "$work/config"
echo hello > "$work/fixture/docs/needle-file.txt"
chmod -R a+rX "$work/fixture"
chmod 777 "$work/config"   # the image's default user is nonroot (65532)

start() { # [extra docker run args...]
  docker run -d --name "$name" -p "127.0.0.1:$port:8080" \
    -v "$work/fixture:/data/fx:ro" -v "$work/config:/config" \
    -e LOCATE64_ADMIN_PASSWORD=smoke-pw \
    -e LOCATE64_DATABASES=fx -e 'LOCATE64_DATABASE_FX_ROOTS=/data/fx=/srv/fx' \
    "$@" "$image" >/dev/null
}

wait_healthy() {
  for _ in $(seq 1 30); do
    [ "$(docker inspect -f '{{.State.Health.Status}}' "$name")" = healthy ] && return 0
    sleep 2
  done
  echo "container did not become healthy" >&2
  docker logs "$name" >&2 || true
  return 1
}

# api METHOD PATH [json]  (uses the cookie jar and the CSRF header)
api() {
  local base="$1" method="$2" path="$3" body="${4:-}"
  curl -sS -m 10 -f -X "$method" -b "$work/jar" -c "$work/jar" \
    -H 'content-type: application/json' -H 'x-locate64-csrf: 1' \
    ${body:+-d "$body"} "http://127.0.0.1:$port$base$path"
}

search_finds_needle() {
  local base="$1"
  for _ in $(seq 1 20); do
    if api "$base" POST /api/v1/search '{"query":"needle"}' | grep -q '/srv/fx/docs/needle-file.txt'; then
      return 0
    fi
    sleep 1
  done
  return 1
}

echo "== healthy, sign-in, search"
start
wait_healthy
api "" POST /api/v1/session '{"username":"admin","password":"smoke-pw"}' >/dev/null
api "" POST /api/v1/admin/databases/fx/update >/dev/null
search_finds_needle ""
token="$(api "" POST /api/v1/tokens '{"name":"smoke"}' | sed -E 's/.*"token":"([^"]+)".*/\1/')"

echo "== docker stop exits cleanly within the timeout"
start_ts=$SECONDS
docker stop -t 30 "$name" >/dev/null
[ "$(docker inspect -f '{{.State.ExitCode}}' "$name")" = 0 ] || { echo "unclean exit" >&2; docker logs "$name" >&2; exit 1; }
[ $((SECONDS - start_ts)) -lt 30 ] || { echo "stop took the whole timeout" >&2; exit 1; }
docker rm "$name" >/dev/null

echo "== /config persists across a restart"
start
wait_healthy
# the API token was created before the restart and lives in /config
curl -sS -m 10 -f -H "authorization: Bearer $token" -H 'content-type: application/json' \
  -d '{"query":"needle"}' "http://127.0.0.1:$port/api/v1/search" | grep -q '/srv/fx/docs/needle-file.txt'
docker rm -f "$name" >/dev/null

echo "== base path"
rm -f "$work/jar"
start -e LOCATE64_BASE_PATH=/locate
wait_healthy
api /locate POST /api/v1/session '{"username":"admin","password":"smoke-pw"}' >/dev/null
search_finds_needle /locate

echo "docker smoke test passed"
