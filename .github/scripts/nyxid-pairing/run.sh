#!/usr/bin/env bash
set +x
set -euo pipefail

# Usage: run.sh NYXID_CHECKOUT RECEIPTS_FILE (the output must not already exist).
wait_for_manifest() {
  local pid=$1 manifest=$2 deadline=$((SECONDS + $3))
  while (( SECONDS < deadline )); do
    kill -0 "$pid" 2>/dev/null || return 1
    [[ ! -L "$manifest" ]] || return 1
    if [[ -e "$manifest" ]]; then
      [[ -f "$manifest" ]]
      return
    fi
    sleep 1
  done
  return 124
}

wait_for_exit() {
  local pid=$1 deadline=$((SECONDS + $2))
  while kill -0 "$pid" 2>/dev/null; do
    (( SECONDS < deadline )) || return 124
    sleep 1
  done
}

stop_process() {
  local pid=$1
  [[ -n "$pid" ]] || return 0
  kill -TERM "$pid" 2>/dev/null || true
  wait_for_exit "$pid" 5 || kill -KILL "$pid" 2>/dev/null || true
  wait "$pid" 2>/dev/null || true
}

compile_test() {
  local directory=$1 package=$2 binary=$3
  (
    cd "$directory"
    cargo test -p "$package" --bin "$binary" --no-run --locked --message-format=json
  ) >"$private_dir/$package-build.json" 2>"$private_dir/$package-build.log" || return
  python3 -I - "$private_dir/$package-build.json" "$binary" <<'PY'
import json
import os
import sys

with open(sys.argv[1]) as source:
    messages = [json.loads(line) for line in source]
executables = {
    item['executable'] for item in messages
    if item.get('reason') == 'compiler-artifact'
    and item['target']['name'] == sys.argv[2]
    and item['target']['kind'] == ['bin']
    and item['profile']['test'] and item.get('executable')
}
assert len(executables) == 1
executable = executables.pop()
assert os.path.isfile(executable) and os.access(executable, os.X_OK)
print(executable)
PY
}

verify_ignored_test() {
  local directory=$1 package=$2 binary=$3 name=$4
  (
    cd "$directory"
    cargo test -p "$package" --bin "$binary" --locked -- --list --ignored
  ) >"$private_dir/$package-list.log" 2>&1
  [[ $(grep -Fxc -- "$name: test" "$private_dir/$package-list.log") == 1 ]]
}

filter_receipts() {
  python3 -I - "$1" "$2" "$3" <<'PY'
import json
import sys

prefix = b'CMA_NYXID_PAIR_V1 '
phases = set('ordinary mcp request_binding rest permissions_revoked '
             'permissions_restored service_revoked service_restored '
             'ordinary_revoked proof_revoked proof_restored stop '
             'shutdown_acknowledged listener_closed'.split())
states = {}
count = size = 0
with open(sys.argv[1], 'rb') as source, open(sys.argv[2], 'w') as output:
    while line := source.readline(1025):
        if not line.startswith(prefix):
            # Discard oversized raw log lines without retaining them in memory.
            while line and not line.endswith(b'\n'):
                line = source.readline(1025)
            continue
        assert len(line) <= 1024 and line.endswith(b'\n')
        event = json.loads(line[len(prefix):])
        assert type(event) is dict
        assert set(event) == {'phase', 'status', 'elapsed_ms', 'http_statuses'}
        phase, status = event['phase'], event['status']
        assert phase in phases and status in {'started', 'passed', 'failed'}
        assert type(event['elapsed_ms']) is int and 0 <= event['elapsed_ms'] < 2**64
        codes = event['http_statuses']
        assert type(codes) is list and len(codes) <= 16
        assert all(type(code) is int and 100 <= code <= 599 for code in codes)
        assert (phase not in states and status == 'started') or (
            states.get(phase) == 'started' and status in {'passed', 'failed'})
        states[phase] = status
        safe = prefix.decode() + json.dumps(event, separators=(',', ':')) + '\n'
        count += 1
        size += len(safe.encode())
        assert count <= 28 and size <= 28672
        output.write(safe)
    if int(sys.argv[3]) == 0:
        assert set(states) == phases and all(state == 'passed' for state in states.values())
PY
}

cleanup() {
  local status=$?
  trap - EXIT
  trap '' HUP INT TERM
  set +e
  stop_process "$cma_pid"
  stop_process "$fixture_pid"
  if [[ -n "$container" ]]; then
    docker rm --force --volumes "$container" >/dev/null 2>&1 || status=1
  fi
  [[ -z "$private_dir" ]] || rm -rf -- "$private_dir" || status=1
  if [[ -n "$receipts" ]]; then
    cat -- "$receipts" >&3 || status=1
  fi
  printf 'exit_code=%d\n' "$status" >&3
  exit "$status"
}

main() {
  umask 077
  private_dir='' receipts='' fixture_pid='' cma_pid='' container=''
  exec 3>&1
  exec >/dev/null 2>&1
  trap cleanup EXIT
  trap 'exit 129' HUP
  trap 'exit 130' INT
  trap 'exit 143' TERM
  [[ $# == 2 ]] || exit 2
  local script_dir repo_root nyxid_root output pin cma_binary nyxid_binary endpoint port
  script_dir=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
  repo_root=$(cd -- "$script_dir/../../.." && pwd -P)
  nyxid_root=$(cd -- "$1" && pwd -P)
  output=$(cd -- "$(dirname -- "$2")" && pwd -P)/$(basename -- "$2")
  (set -o noclobber; : >"$output")
  receipts=$output
  private_dir=$(mktemp -d "${TMPDIR:-/tmp}/cma-nyxid-pair.XXXXXXXX")
  chmod 700 "$private_dir"
  exec >"$private_dir/runner.log" 2>&1
  pin=$(cat "$script_dir/nyxid-commit")
  [[ "$pin" =~ ^[0-9a-f]{40}$ ]] || exit 1
  [[ $(git -C "$nyxid_root" rev-parse HEAD) == "$pin" ]] || exit 1
  git -C "$nyxid_root" diff --quiet HEAD --

  local cma_test='auth::resource_request::tests::paired::real_nyxid_keys_and_egress_authorize_only_current_owner_reads'
  local nyxid_test='services::resource_request_proof::tests::joined::serve_joined_cma_acceptance_fixture'
  # Finish both builds and discovery before starting the 600-second fixture.
  cma_binary=$(compile_test "$repo_root/api" cma cma)
  nyxid_binary=$(compile_test "$nyxid_root/backend" nyxid nyxid-server)
  verify_ignored_test "$repo_root/api" cma cma "$cma_test"
  verify_ignored_test "$nyxid_root/backend" nyxid nyxid-server "$nyxid_test"

  container="cma-nyxid-pair-${private_dir##*.}"
  docker run --detach --name "$container" --publish 127.0.0.1::27017 \
    --memory 1g --pids-limit 256 \
    --tmpfs /data/db:rw,size=536870912 --tmpfs /data/configdb:rw,size=16777216 \
    mongo:8.0.13@sha256:cf340b1e5283843c63eb12999922f20c463ae31285f746d30f05dcc21cd1d47c \
    mongod --bind_ip_all --noauth --wiredTigerCacheSizeGB 0.25
  endpoint=$(docker port "$container" 27017/tcp)
  [[ "$endpoint" =~ ^127\.0\.0\.1:([0-9]{4,5})$ ]] || exit 1
  port=$((10#${BASH_REMATCH[1]}))
  (( port > 1024 && port <= 65535 && port != 27017 && port != 27018 )) || exit 1
  local ready=0 attempt
  for ((attempt=0; attempt<60; attempt++)); do
    if docker exec "$container" mongosh --quiet \
      'mongodb://127.0.0.1:27017/admin?directConnection=true&serverSelectionTimeoutMS=1000&connectTimeoutMS=1000' \
      --eval 'quit(db.runCommand({ping: 1}).ok === 1 ? 0 : 1)'; then
      ready=1
      break
    fi
    sleep 1
  done
  [[ "$ready" == 1 ]] || exit 124

  local manifest="$private_dir/manifest.json"
  [[ ! -e "$manifest" && ! -L "$manifest" ]] || exit 1
  (
    cd "$nyxid_root/backend"
    export NYXID_TEST_DATABASE_URL="mongodb://$endpoint/nyxid_pair?directConnection=true"
    export NYXID_CMA_JOINED_MANIFEST="$manifest"
    exec "$nyxid_binary" "$nyxid_test" --ignored --exact --nocapture --format terse
  ) >"$private_dir/nyxid.log" 2>&1 &
  fixture_pid=$!
  wait_for_manifest "$fixture_pid" "$manifest" 120

  (
    cd "$repo_root/api"
    export CMA_NYXID_PAIR_MANIFEST="$manifest"
    exec "$cma_binary" "$cma_test" --ignored --exact --nocapture --format terse
  ) >"$private_dir/cma.log" 2>&1 &
  cma_pid=$!
  local status=0
  wait_for_exit "$cma_pid" 450 || exit 124
  wait "$cma_pid" || status=$?
  cma_pid=''
  filter_receipts "$private_dir/cma.log" "$receipts" "$status" || exit 1
  (( status == 0 )) || exit "$status"
  wait_for_exit "$fixture_pid" 10 || exit 124
  wait "$fixture_pid" || status=$?
  fixture_pid=''
  exit "$status"
}

if [[ "${BASH_SOURCE[0]}" == "$0" ]]; then
  main "$@"
fi
