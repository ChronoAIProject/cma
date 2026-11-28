#!/usr/bin/env bash
set -euo pipefail

# This fixture runs on the Runtime image job's Linux x64 runner.
[[ "$(uname -s):$(uname -m)" == 'Linux:x86_64' ]]
cd -- "$(dirname -- "${BASH_SOURCE[0]}")/../.."
fixture_dir=$(mktemp -d)
trap 'rm -rf -- "$fixture_dir"' EXIT

download() {
  local url=$1 digest=$2 archive=$3
  curl --fail --silent --show-error --location --proto '=https' --proto-redir '=https' \
    --connect-timeout 10 --max-time 180 --output "$archive" "$url"
  printf '%s  %s\n' "$digest" "$archive" | sha512sum --check
}

# The archives are pinned separately from the bridge's patched source SHA-256.
download 'https://registry.npmjs.org/@agentclientprotocol/codex-acp/-/codex-acp-2.12.1.tgz' \
  e111952be6c8d93ee491c7f38f8864982b57d5b566a170759d1d885e6cd7f4a5425d463a723f5c947932b86401b88b36b30afd4dfd00756718fb97d06981e965 \
  "$fixture_dir/acp.tgz"
download 'https://registry.npmjs.org/@openai/codex/-/codex-0.172.0-linux-x64.tgz' \
  609aba5b3dcf1575792d9d0e41cdffa3e829337a4b990ffc9fcb8cdb317f9b43bff33103fae48f4fc2e7d4a191aea47c43a7a89fd61d5a586e780ba755367e7a \
  "$fixture_dir/codex.tgz"

export CMA_ACP_2_12_1_SOURCE="$fixture_dir/bridge.mjs"
export CMA_CODEX_TEST_BINARY="$fixture_dir/codex"
tar -xOzf "$fixture_dir/acp.tgz" package/dist/index.js > "$CMA_ACP_2_12_1_SOURCE"
tar -xOzf "$fixture_dir/codex.tgz" \
  package/vendor/x86_64-unknown-linux-musl/bin/codex > "$CMA_CODEX_TEST_BINARY"
chmod +x "$CMA_CODEX_TEST_BINARY"

node --version
acp_version=$(node "$CMA_ACP_2_12_1_SOURCE" --version)
codex_version=$("$CMA_CODEX_TEST_BINARY" --version)
printf '%s\n' "$acp_version" "$codex_version"
[[ "$acp_version" == '@agentclientprotocol/codex-acp 2.12.1' ]]
[[ "$codex_version" == 'codex-cli 0.172.0' ]]
sha256sum "$CMA_ACP_2_12_1_SOURCE" "$CMA_CODEX_TEST_BINARY"
codex_tests=api/crates/layer3-adapter/src/codex
node --test "$codex_tests/session_commands.test.cjs" "$codex_tests/session_commands_2_12_1.test.cjs"
