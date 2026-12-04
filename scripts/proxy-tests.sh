#!/usr/bin/env bash
# Reverse proxy tests: brings each example under examples/ up with docker
# compose (Traefik, Caddy, nginx), against a large generated fixture Database,
# the Streaming threshold at 0 and a 1-second SSE keepalive, and checks
# through the proxy that
#
#  - the first NDJSON batch of a search arrives measurably before its trailer
#    (the Server container is CPU-limited so the search takes seconds; the same
#    measurement straight to the container must show the gap, so the check
#    cannot pass without meaning);
#  - SSE keepalives and events arrive as they are sent;
#  - a client-supplied trusted header (Remote-User) never reaches the Server:
#    Traefik overwrites it with the forward-auth answer, Caddy and nginx clear
#    it, on every route tried (/api/v1/user, /api/v1/admin/metrics, search,
#    events), in any letter case. Each answer is the same with and without the
#    forged header, and decisive: behind Traefik "demo" is not the Admin
#    (admin-only route 403, search finds nothing, an event stream receives no
#    Update events), and a forward-auth answer without Remote-User leaves the
#    Server with no header (401), so Traefik removes as well as overwrites;
#  - the trusted header is accepted from the proxy (Traefik forward-auth; a
#    request from the proxy's own container for the others) and the same
#    header sent straight to the container port is refused.
#
#   scripts/proxy-tests.sh IMAGE [traefik|caddy|nginx ...]   (default: all three)
#
# Knobs: LOCATE64_PROXY_TEST_CPUS (CPUs the Server gets during the streaming
# check, default 1), LOCATE64_PROXY_TEST_FILES (fixture size, default 100000),
# LOCATE64_PROXY_TEST_PORT (first host port, default 18090).
# Every container, network and volume it creates is removed on exit.
set -euo pipefail

cd "$(dirname "$0")/.."
root="$(pwd)"
image="${1:?usage: scripts/proxy-tests.sh IMAGE [traefik|caddy|nginx ...]}"
shift
proxies=("$@")
[ ${#proxies[@]} -gt 0 ] || proxies=(traefik caddy nginx)

files="${LOCATE64_PROXY_TEST_FILES:-100000}"
base_port="${LOCATE64_PROXY_TEST_PORT:-18090}"
password=proxytest-pw
work="$(mktemp -d)"
started=()   # proxies brought up, for the teardown

export LOCATE64_IMAGE="$image" LOCATE64_ADMIN_PASSWORD="$password"

compose() { # PROXY args...
  local proxy="$1"; shift
  timeout 180 docker compose -f "$root/examples/$proxy/compose.yaml" \
    -f "$work/$proxy.override.yaml" "$@"
}

cleanup() {
  local status=$? proxy
  for proxy in ${started[@]+"${started[@]}"}; do
    if [ "$status" != 0 ]; then
      echo "== logs of $proxy" >&2
      compose "$proxy" logs --no-color --tail 40 >&2 || true
    fi
    LOCATE64_PROXY_PORT=0 compose "$proxy" down -v --remove-orphans -t 5 >/dev/null 2>&1 || true
  done
  rm -rf "$work"
  exit "$status"
}
trap cleanup EXIT

fail() { echo "FAIL: $*" >&2; exit 1; }

# --- timing helper -----------------------------------------------------------
# stamp_lines: copies stdin lines as "<seconds since this started> <what>",
# stamping each when it arrives. <what> is header, hits or trailer for an
# NDJSON line (the "type" key is last in the Server's sorted JSON), else the
# first 48 characters of the line.
stamp_lines() {
  local line t start now tag
  t=${EPOCHREALTIME/,/.}; start=$((10#${t%.*} * 1000000 + 10#${t#*.}))
  while IFS= read -r line; do
    t=${EPOCHREALTIME/,/.}; now=$((10#${t%.*} * 1000000 + 10#${t#*.}))
    case "$line" in
      *'"type":"trailer"'*) tag=trailer ;;
      *'"type":"header"'*) tag=header ;;
      *'"type":"hits"'*) tag=hits ;;
      *) tag=${line:0:48} ;;
    esac
    printf '%d.%03d %s\n' $(((now - start) / 1000000)) $((((now - start) % 1000000) / 1000)) "$tag"
  done
}

# num_ge A B: A >= B as decimals
num_ge() { awk -v a="$1" -v b="$2" 'BEGIN { exit !(a >= b) }'; }
num_le() { awk -v a="$1" -v b="$2" 'BEGIN { exit !(a <= b) }'; }
num_sub() { awk -v a="$1" -v b="$2" 'BEGIN { printf "%.3f", a - b }'; }

# --- fixture -------------------------------------------------------------------
echo "== fixture: $files files"
mkdir -p "$work/fx/big" "$work/fx/small"
echo hello > "$work/fx/small/small-file.txt"
dirs=$(((files + 999) / 1000))
seq 0 $((dirs - 1)) | sed "s|^|$work/fx/big/d|" | xargs mkdir -p
(cd "$work/fx" && awk -v files="$files" 'BEGIN {
  for (n = 0; n < files; n++) printf "big/d%d/file-%d\n", int(n / 1000), n
}' | xargs -n 5000 touch)
chmod -R a+rX "$work/fx"

# --- per-proxy settings ----------------------------------------------------------
write_override() { # PROXY
  cat > "$work/$1.override.yaml" <<EOF
services:
  locate64:
    environment:
      LOCATE64_STREAM_THRESHOLD_MS: "0"
      LOCATE64_SSE_KEEPALIVE_SECONDS: "1"
      LOCATE64_DATABASES: big,small
      LOCATE64_DATABASE_BIG_ROOTS: /data/big=/srv/big
      LOCATE64_DATABASE_SMALL_ROOTS: /data/small=/srv/small
      LOCATE64_TRUSTED_HEADER_AUTO_CREATE: "true"
    volumes:
      - $work/fx/big:/data/big:ro
      - $work/fx/small:/data/small:ro
EOF
}

# --- helpers over HTTP -------------------------------------------------------------
# status OUTFILE curl-args...: the HTTP status, the body in OUTFILE ("000" when
# curl gave up, e.g. an event stream that is cut off on purpose).
status() {
  local out="$1"; shift
  curl -sS -m "${CURL_MAX:-10}" -o "$out" -w '%{http_code}' "$@" 2>/dev/null || true
}

search_body='{"query":"file-","databases":["big"]}'

# wait_ok URL MESSAGE: waits (at most 60 s) for URL to answer 200.
wait_ok() {
  local url="$1" message="$2"
  for _ in $(seq 1 60); do
    [ "$(status "$work/wait.out" "$url")" = 200 ] && return 0
    sleep 1
  done
  fail "$message"
}

# ndjson_times PROXY URL TOKEN: prints "FIRST_BATCH_SECONDS TRAILER_SECONDS" of
# a streamed search of URL (fails the whole run on a malformed stream; call it
# as `x="$(ndjson_times ...)" || exit 1`).
ndjson_times() {
  local proxy="$1" url="$2" token="$3" times="$work/ndjson.times" first trailer
  curl -sS -N -m 120 -H "authorization: Bearer $token" -H 'content-type: application/json' \
    -H 'x-locate64-csrf: 1' -d "$search_body" "$url/api/v1/search" | stamp_lines > "$times"
  first="$(awk '$2 == "hits" { print $1; exit }' "$times")"
  trailer="$(awk '$2 == "trailer" { print $1 }' "$times")"
  [ -n "$first" ] && [ -n "$trailer" ] || { head -3 "$times" >&2; fail "$proxy: stream without a hits batch or trailer"; }
  head -1 "$times" | grep -q ' header$' || fail "$proxy: the stream does not start with its header"
  echo "$first $trailer"
}

# check_route PROXY LABEL EXPECTED_STATUS COMPARE_BODY curl-args...
# A request through the proxy answers EXPECTED_STATUS, and the same request
# with a forged Remote-User: admin (in three letter cases) gets the same status
# and, unless COMPARE_BODY is 0, the same body (the volatile result_id aside).
check_route() {
  local proxy="$1" label="$2" expected="$3" compare="$4"; shift 4
  local plain forged header
  plain="$(status "$work/plain" "$@")"
  [ "$plain" = "$expected" ] || fail "$proxy $label: expected $expected without a forged header, got $plain"
  for header in "Remote-User: admin" "remote-user: admin" "REMOTE-USER: admin"; do
    forged="$(status "$work/forged" -H "$header" "$@")"
    [ "$forged" = "$plain" ] || fail "$proxy $label: a forged '$header' changed the status ($plain -> $forged)"
    if [ "$compare" != 0 ]; then
      sed 's/"result_id":"[^"]*"//' "$work/plain" > "$work/plain.n"
      sed 's/"result_id":"[^"]*"//' "$work/forged" > "$work/forged.n"
      cmp -s "$work/plain.n" "$work/forged.n" \
        || { diff "$work/plain.n" "$work/forged.n" >&2 || true; fail "$proxy $label: a forged '$header' changed the answer"; }
    fi
  done
  echo "   $label: $plain with and without a forged header"
}

run_proxy() { # PROXY INDEX
  local proxy="$1" index="$2"
  local port=$((base_port + index))
  local proxy_url="http://127.0.0.1:$port"
  local out="$work/$proxy.out" ip cid token jar="$work/$proxy.jar"
  write_override "$proxy"
  export LOCATE64_PROXY_PORT="$port"

  echo "== $proxy: up"
  started+=("$proxy")
  compose "$proxy" up -d >/dev/null
  cid="$(compose "$proxy" ps -q locate64)"
  ip="$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$cid")"
  [ -n "$ip" ] || fail "no address for the locate64 container"
  local direct="http://$ip:26464"

  wait_ok "$direct/healthz" "$proxy: the Server did not come up"
  wait_ok "$proxy_url/healthz" "$proxy: /healthz does not pass through the proxy"

  # An API token for the Admin, made straight against the container (the test's
  # own door; the checks below go through the proxy with it).
  curl -sS -m 10 -f -c "$jar" -H 'content-type: application/json' -H 'x-locate64-csrf: 1' \
    -d "{\"username\":\"admin\",\"password\":\"$password\"}" "$direct/api/v1/session" >/dev/null
  token="$(curl -sS -m 10 -f -b "$jar" -H 'content-type: application/json' -H 'x-locate64-csrf: 1' \
    -d '{"name":"proxytest"}' "$direct/api/v1/tokens" | sed -E 's/.*"token":"([^"]+)".*/\1/')"
  [ -n "$token" ] || fail "no API token"
  local auth=(-H "authorization: Bearer $token")
  local json=(-H 'content-type: application/json' -H 'x-locate64-csrf: 1')

  echo "== $proxy: indexing the fixture"
  for db in big small; do
    curl -sS -m 10 -f -X POST "${auth[@]}" "${json[@]}" "$direct/api/v1/admin/databases/$db/update" >/dev/null
  done
  for _ in $(seq 1 180); do
    curl -sS -m 20 "${auth[@]}" "${json[@]}" \
      -d '{"query":"file-1","databases":["big"],"stream":false}' "$direct/api/v1/search" > "$out" || true
    grep -q '"name":"file-1"' "$out" && break
    sleep 1
  done
  grep -q '"name":"file-1"' "$out" || fail "$proxy: the fixture Database was not indexed in time"

  # --- NDJSON streaming ----------------------------------------------------------
  echo "== $proxy: first NDJSON batch arrives before the trailer"
  docker update --cpus "${LOCATE64_PROXY_TEST_CPUS:-1}" "$cid" >/dev/null
  local times
  times="$(ndjson_times "$proxy" "$direct" "$token")" || exit 1
  read -r d_first d_trailer <<<"$times"
  times="$(ndjson_times "$proxy" "$proxy_url" "$token")" || exit 1
  read -r p_first p_trailer <<<"$times"
  docker update --cpu-quota -1 "$cid" >/dev/null
  echo "   direct: first batch ${d_first}s, trailer ${d_trailer}s; through $proxy: first batch ${p_first}s, trailer ${p_trailer}s"
  num_ge "$(num_sub "$d_trailer" "$d_first")" 1.0 \
    || fail "the search is too fast to tell buffering from streaming (direct gap under 1s); raise LOCATE64_PROXY_TEST_FILES"
  num_ge "$(num_sub "$p_trailer" "$p_first")" 1.0 \
    || fail "$proxy: the first batch (${p_first}s) arrived with the trailer (${p_trailer}s): the proxy buffers the stream"

  # --- SSE -------------------------------------------------------------------------
  echo "== $proxy: SSE keepalives and events arrive as they are sent"
  local sse="$work/sse.times"
  (curl -sS -N -m 9 "${auth[@]}" "$proxy_url/api/v1/events" | stamp_lines > "$sse") 2>/dev/null &
  local sse_pid=$!
  sleep 3
  [ "$(status "$out" -X POST "${auth[@]}" "${json[@]}" "$proxy_url/api/v1/admin/databases/small/update")" = 202 ] \
    || { cat "$out" >&2; fail "$proxy: could not start an Update through the proxy"; }
  wait "$sse_pid" || true   # curl ends by its own -m 9 timeout
  local first_keepalive started_ev finished_ev
  first_keepalive="$(awk '/^[0-9.]+ : keepalive/ { print $1; exit }' "$sse")"
  started_ev="$(awk '/^[0-9.]+ event: update_started/ { print $1; exit }' "$sse")"
  finished_ev="$(awk '/^[0-9.]+ event: index_updated/ { print $1; exit }' "$sse")"
  echo "   first keepalive ${first_keepalive:-none}s; update_started ${started_ev:-none}s (update triggered at about 3s); index_updated ${finished_ev:-none}s"
  [ -n "$first_keepalive" ] && num_le "$first_keepalive" 2.5 \
    || { cat "$sse" >&2; fail "$proxy: no SSE keepalive within 2.5s (keepalive interval is 1s)"; }
  [ "$(grep -c ': keepalive' "$sse")" -ge 3 ] || { cat "$sse" >&2; fail "$proxy: fewer than 3 keepalives in 9s"; }
  [ -n "$started_ev" ] && num_ge "$started_ev" 2.9 && num_le "$started_ev" 6.0 \
    || { cat "$sse" >&2; fail "$proxy: update_started did not arrive within 3s of the Update"; }
  [ -n "$finished_ev" ] || { cat "$sse" >&2; fail "$proxy: no index_updated event"; }

  # --- the trusted header ----------------------------------------------------------
  echo "== $proxy: the trusted header"
  local csrf=(-H 'x-locate64-csrf: 1') header
  # Positive control, so the refusals below mean something: header auth is on
  # and accepts the header from the proxy.
  if [ "$proxy" = traefik ]; then
    [ "$(status "$out" "$proxy_url/api/v1/user")" = 200 ] && grep -q '"username":"demo"' "$out" \
      || { cat "$out" >&2; fail "traefik: the forward-auth header was not accepted"; }
  else
    local proxy_cid
    proxy_cid="$(compose "$proxy" ps -q "$proxy")"
    timeout 30 docker exec "$proxy_cid" wget -qO- --header 'Remote-User: demo' http://locate64:26464/api/v1/user \
      | grep -q '"username":"demo"' || fail "$proxy: header auth does not accept the header from the proxy's own address"
  fi
  # Straight to the container port the same header is refused (the peer is the
  # Docker gateway, not the trusted proxy).
  for value in demo admin; do
    [ "$(status "$out" -H "Remote-User: $value" "$direct/api/v1/user")" = 401 ] \
      || fail "$proxy: Remote-User: $value sent to the container port was not refused"
  done
  # Through the proxy, a forged header changes nothing on any route. Without
  # credentials Caddy and nginx answer 401 everywhere (the header is cleared);
  # behind Traefik forward-auth the User is "demo" (not the Admin, so the
  # admin-only route is 403 even when the forged header says admin).
  local ok=401 ok_metrics=401
  [ "$proxy" != traefik ] || { ok=200; ok_metrics=403; }
  local search_small='{"query":"small","stream":false}'
  check_route "$proxy" "GET /api/v1/user" "$ok" 1 "$proxy_url/api/v1/user"
  check_route "$proxy" "GET /api/v1/admin/metrics" "$ok_metrics" 1 "$proxy_url/api/v1/admin/metrics"
  check_route "$proxy" "POST /api/v1/search" "$ok" 1 "${csrf[@]}" "${json[@]}" -d "$search_small" "$proxy_url/api/v1/search"
  CURL_MAX=3 check_route "$proxy" "GET /api/v1/events" "$ok" 0 "$proxy_url/api/v1/events"
  if [ "$proxy" = traefik ]; then
    # Decisive for the routes whose status does not tell the Admin from "demo":
    # the Admin finds small-file.txt, "demo" (no access Rules) finds nothing.
    status "$out" "${csrf[@]}" "${json[@]}" -H 'Remote-User: admin' -d "$search_small" "$proxy_url/api/v1/search" >/dev/null
    grep -q '"total":0' "$out" && ! grep -q 'small-file' "$out" \
      || { cat "$out" >&2; fail "traefik: a forged Remote-User: admin searched as the Admin"; }
    # The forward-auth service approves this one request without naming a
    # User. The Server must then see no header at all: Traefik removed the
    # forged one, so the answer is 401, not the Admin's 200.
    for header in "Remote-User: admin" "remote-user: admin"; do
      [ "$(status "$out" -H "$header" "$proxy_url/api/v1/user?as=nobody")" = 401 ] \
        || fail "traefik: a forged '$header' survived a forward-auth answer without Remote-User"
    done
  fi
  # An event stream opened with a forged header must not carry the Admin's
  # events: trigger an Update of "small" and see none of it arrive. (The
  # stream above, opened with the Admin's token, does get them.)
  local forged_sse="$work/forged-sse.times"
  (curl -sS -N -m 5 -H 'Remote-User: admin' "$proxy_url/api/v1/events" | stamp_lines > "$forged_sse") 2>/dev/null &
  local forged_pid=$!
  sleep 2
  [ "$(status "$out" -X POST "${auth[@]}" "${json[@]}" "$proxy_url/api/v1/admin/databases/small/update")" = 202 ] \
    || fail "$proxy: could not start an Update through the proxy"
  wait "$forged_pid" || true
  ! grep -q 'event: update_started' "$forged_sse" \
    || { cat "$forged_sse" >&2; fail "$proxy: a forged Remote-User: admin received the Admin's events"; }
  echo "   forged event stream: no Update events"

  echo "== $proxy: down"
  LOCATE64_PROXY_PORT=0 compose "$proxy" down -v --remove-orphans -t 5 >/dev/null
  started=()
  echo "$proxy: passed"
}

i=0
for proxy in "${proxies[@]}"; do
  [ -f "examples/$proxy/compose.yaml" ] || fail "no example for $proxy"
  run_proxy "$proxy" "$i"
  i=$((i + 1))
done
echo "proxy tests passed: ${proxies[*]}"
