#!/usr/bin/env bash
set -euo pipefail

scratch=$(mktemp -d "${RUNNER_TEMP:?}/web-native-replay.XXXXXXXX")
native_pid=
public_pid=
phase=prepare
cleanup() {
  local status=$?
  trap - EXIT
  if (( status != 0 )); then
    local receipt="$RUNNER_TEMP/web-native-replay-failure"
    mkdir -p "$receipt"
    printf 'phase=%s\nexit=%s\n' "$phase" "$status" > "$receipt/result.txt"
    for component in native public browser; do
      log="$scratch/$component.log"
      [ -f "$log" ] || continue
      # Keep only fixed diagnostic labels, never arbitrary fixture output.
      awk '
        /Native tools deadline/ {seen["bridge timeout"]++}
        /Native stdout must report operation/ {seen["native output missing"]++}
        /Browser replay proof did not finish/ {seen["browser completion missing"]++}
        /assertion .* failed|AssertionError/ {seen["assertion failure"]++}
        /Test timeout|TimeoutError/ {seen["test timeout"]++}
        END {
          printf "lines=%d\n", NR
          for (label in seen) printf "%s=%d\n", label, seen[label]
        }
      ' "$log" > "$receipt/$component.log"
    done
  fi
  for worker in "$native_pid" "$public_pid"; do
    if [ -n "$worker" ]; then
      if kill -0 "$worker" 2>/dev/null; then kill -TERM "$worker"; fi
      wait "$worker" || true
    fi
  done
  find "$scratch" -depth -delete
  exit "$status"
}
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

# Reuse the same reviewed upstream release, digest and safe extractor as the runtime image.
runtime=api/crates/layer4-runtime
pin() {
  local value
  value=$(awk -F= -v name="$1" '$1 == "ARG " name { print $2 }' "$runtime/Dockerfile")
  [[ "$value" =~ ^[0-9a-f]{64}$ ]] || { echo "Invalid runtime digest pin: $1" >&2; return 1; }
  printf '%s\n' "$value"
}
version=$(awk -F= '$1 == "ARG CODEX_VERSION" { print $2 }' "$runtime/Dockerfile")
release=$(awk -F= '$1 == "ARG CODEX_FORK_RELEASE" { print $2 }' "$runtime/Dockerfile")
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
[[ "$release" =~ ^cma-codex-[0-9.]+-[0-9a-f]+$ ]]
target=x86_64-unknown-linux-musl
case "$(uname -m)" in x86_64) ;; *) echo 'Native replay requires Linux x64' >&2; exit 1 ;; esac
# The verified fork installer overlays the matching upstream npm vendor layout.
test "$version" = 0.165.0
curl --fail --silent --show-error --max-time 120 -o "$scratch/upstream.tgz" \
  "https://registry.npmjs.org/@openai/codex/-/codex-$version-linux-x64.tgz"
digest=$(openssl dgst -sha512 -binary "$scratch/upstream.tgz" | openssl base64 -A)
test "$digest" = 'FotDc7bVHwaommtsdDP8PPrH0a5IwC/t8H/LhdEcH4EBqgeYFRCtptiHcuwgvNRCLbTbOyFE/Ur6GzYCljgaSQ=='
mkdir "$scratch/vendor"
tar -xzf "$scratch/upstream.tgz" --no-same-owner --no-same-permissions \
  -C "$scratch/vendor" --strip-components=3 "package/vendor/$target"
printf '%s  %s\n' "$(pin CODEX_UPSTREAM_NATIVE_SHA256_AMD64)" "$scratch/vendor/bin/codex" | sha256sum --check
curl --fail --silent --show-error --location --max-time 120 -o "$scratch/codex.tar.gz" \
  "https://github.com/ChronoAIProject/codex/releases/download/$release/codex-package-$target.tar.gz"
python3 -B "$runtime/image/install-codex-package.py" "$scratch/codex.tar.gz" \
  "$(pin CODEX_FORK_PACKAGE_SHA256_AMD64)" "$target" "$version" "$scratch/vendor" \
  "$(pin CODEX_NATIVE_SHA256_AMD64)" "$(pin CODEX_FORK_CODE_MODE_SHA256_AMD64)" \
  "$(pin CODEX_FORK_BWRAP_SHA256_AMD64)" "$(pin CODEX_FORK_RG_SHA256_AMD64)"
export CMA_CODEX_TEST_BINARY="$scratch/vendor/bin/codex"
export CMA_ACP_TEST_BRIDGE="$PWD/web/scripts/ci-native-replay-bridge.mjs"
export CMA_REPLAY_NATIVE_FILE="$scratch/native.json"
export CMA_REPLAY_PUBLIC_FILE="$scratch/public.json"
export CMA_REPLAY_ADDRESS_FILE="$scratch/address"
export CMA_REPLAY_PUBLIC_RELEASE="$scratch/complete"
export CMA_REPLAY_BROWSER_RELEASE="$CMA_REPLAY_PUBLIC_RELEASE"
export CMA_REPLAY_RELEASE_FILE="$CMA_REPLAY_PUBLIC_RELEASE"
export CMA_REPLAY_BROWSER_OUTPUT="$scratch/browser"

wait_for_file() {
  local path=$1 worker=$2 deadline=$((SECONDS + $3))
  while [ ! -s "$path" ]; do
    if ! kill -0 "$worker" 2>/dev/null || (( SECONDS >= deadline )); then
      printf 'Replay did not produce %s\n' "${path##*/}" >&2
      return 1
    fi
    sleep 1
  done
}

phase=native-capture
timeout --kill-after=10s 7m node --test api/crates/cma-sandbox-adapter/src/codex/operation_replay.test.cjs \
  > "$scratch/native.log" 2>&1 &
native_pid=$!
wait_for_file "$CMA_REPLAY_NATIVE_FILE" "$native_pid" 240
phase=public-startup
(
  cd api
  exec timeout --kill-after=10s 4m cargo test --locked -p layer1-public \
    --lib agent_v2::operation_replay_tests::native_operations_survive_public_replay_and_browser_reload -- \
    --ignored --exact
) > "$scratch/public.log" 2>&1 &
public_pid=$!
wait_for_file "$CMA_REPLAY_ADDRESS_FILE" "$public_pid" 45
read -r address < "$CMA_REPLAY_ADDRESS_FILE" || test -n "$address"
[[ "$address" =~ ^http://127\.0\.0\.1:[0-9]+$ ]]

phase=browser
(
  cd web
  node node_modules/playwright/cli.js test --config e2e/operation-output.config.ts \
    --workers=1 --global-timeout=120000 --output "$CMA_REPLAY_BROWSER_OUTPUT"
) > "$scratch/browser.log" 2>&1
phase=completion
test -e "$CMA_REPLAY_BROWSER_RELEASE"
echo 'Browser finished the public replay checks'
wait "$public_pid"
public_pid=
wait "$native_pid"
native_pid=
test -s "$CMA_REPLAY_NATIVE_FILE.verified.json"
echo 'Native executions, public replay and browser reload verified'
