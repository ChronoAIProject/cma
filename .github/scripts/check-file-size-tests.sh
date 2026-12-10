#!/usr/bin/env bash

set -euo pipefail

script_dir=$(CDPATH='' cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
readonly checker="${script_dir}/check-file-size.sh"
suite_root=$(mktemp -d "${TMPDIR:-/tmp}/cma-file-size-tests.XXXXXX")
readonly suite_root
readonly stdout_file="${suite_root}/stdout"
readonly stderr_file="${suite_root}/stderr"

trap 'rm -rf "${suite_root}"' EXIT HUP INT TERM

tests=0
case_number=0
status=0
case_root=''

fail() {
  printf 'not ok - %s\n' "$*" >&2
  exit 1
}

pass() {
  tests=$((tests + 1))
  printf 'ok %d - %s\n' "${tests}" "$1"
}

new_case() {
  case_number=$((case_number + 1))
  case_root="${suite_root}/case-${case_number}"
  mkdir -p "${case_root}"
}

make_lines() {
  local path=$1
  local count=$2
  local final_newline=${3:-yes}

  mkdir -p "$(dirname -- "${path}")"
  awk -v count="${count}" -v final_newline="${final_newline}" 'BEGIN {
    for (line = 1; line <= count; line += 1) {
      if (final_newline == "no" && line == count) {
        printf "// fixture line %d", line
      } else {
        printf "// fixture line %d\n", line
      }
    }
  }' >"${path}"
}

run_checker() {
  set +e
  "${checker}" "$@" >"${stdout_file}" 2>"${stderr_file}"
  status=$?
  set -e
}

assert_status() {
  local expected=$1
  local name=$2

  if [[ ${status} -ne ${expected} ]]; then
    fail "${name}: expected status ${expected}, got ${status}: $(<"${stderr_file}")"
  fi
}

assert_contains() {
  local file=$1
  local expected=$2
  local name=$3

  grep -F -- "${expected}" "${file}" >/dev/null || \
    fail "${name}: missing '${expected}' in ${file}: $(<"${file}")"
}

assert_not_contains() {
  local file=$1
  local unexpected=$2
  local name=$3

  if grep -F -- "${unexpected}" "${file}" >/dev/null; then
    fail "${name}: found unexpected '${unexpected}' in ${file}: $(<"${file}")"
  fi
}

new_case
make_lines "${case_root}/api/crates/core/src/model.rs" 500
make_lines "${case_root}/web/src/components/surface.tsx" 500 no
make_lines "${case_root}/web/src/api-client/client.ts" 500
make_lines "${case_root}/api/crates/client/src/lib.rs" 1
run_checker "${case_root}"
assert_status 0 'ordinary boundary'
assert_contains "${stdout_file}" 'Source file size check passed: 4 files checked.' \
  'ordinary boundary'
pass 'ordinary Rust, TypeScript, and TSX files accept exactly 500 logical lines'

new_case
make_lines "${case_root}/api/crates/core/src/too_large.rs" 501 no
make_lines "${case_root}/web/src/too_large.ts" 502
make_lines "${case_root}/web/src/api-client/too_large.tsx" 503
run_checker "${case_root}"
assert_status 1 'ordinary overflow'
assert_contains "${stderr_file}" \
  'api/crates/core/src/too_large.rs has 501 lines; the source limit is 500' \
  'ordinary overflow'
assert_contains "${stderr_file}" \
  'web/src/too_large.ts has 502 lines; the source limit is 500' \
  'ordinary overflow'
assert_contains "${stderr_file}" \
  'web/src/api-client/too_large.tsx has 503 lines; the source limit is 500' \
  'ordinary overflow'
assert_contains "${stderr_file}" \
  'Source file size check failed: 3 of 3 checked files exceed their limit.' \
  'ordinary overflow'
pass 'all ordinary-source overflows are reported in one run'

new_case
make_lines "${case_root}/api/crates/core/src/model_tests.rs" 2000
make_lines "${case_root}/api/crates/core/src/tests.rs" 2000 no
make_lines "${case_root}/web/src/model.test.ts" 2000
make_lines "${case_root}/web/src/model.test.tsx" 2000
make_lines "${case_root}/web/src/api-client/client.test.ts" 2000
make_lines "${case_root}/api/crates/core/tests/not_source.rs" 2501
make_lines "${case_root}/web/scripts/not_source.ts" 2501
make_lines "${case_root}/api/crates/client/tests/not_source.rs" 2501
make_lines "${case_root}/web/src/not_source.js" 2501
run_checker "${case_root}"
assert_status 0 'scope and test boundary'
assert_contains "${stdout_file}" 'Source file size check passed: 5 files checked.' \
  'scope and test boundary'
pass 'named test sources accept 2,000 lines while out-of-scope files remain excluded'

new_case
make_lines "${case_root}/api/crates/core/src/model_tests.rs" 2001
make_lines "${case_root}/api/crates/core/src/tests.rs" 2001 no
make_lines "${case_root}/web/src/model.test.ts" 2001
make_lines "${case_root}/web/src/model.test.tsx" 2001
make_lines "${case_root}/web/src/api-client/client.test.ts" 2001
run_checker "${case_root}"
assert_status 1 'test overflow'
assert_contains "${stderr_file}" \
  'api/crates/core/src/model_tests.rs has 2001 lines; the test source limit is 2000' \
  'test overflow'
assert_contains "${stderr_file}" \
  'api/crates/core/src/tests.rs has 2001 lines; the test source limit is 2000' \
  'test overflow'
assert_contains "${stderr_file}" \
  'Source file size check failed: 5 of 5 checked files exceed their limit.' \
  'test overflow'
pass 'named Rust, TypeScript, and TSX test sources fail above 2,000 lines'

new_case
make_lines "${case_root}/api/crates/core/src/fixtures/generated/wire.rs" 2000 no
make_lines "${case_root}/web/src/generated/fixtures/events.ts" 2000
make_lines "${case_root}/web/src/generated-fixtures/replies.tsx" 2000
make_lines "${case_root}/web/src/api-client/generated_fixtures/problems.ts" 2000
run_checker "${case_root}"
assert_status 0 'generated fixture boundary'
assert_contains "${stdout_file}" 'Source file size check passed: 4 files checked.' \
  'generated fixture boundary'
pass 'explicit generated-fixture trees accept exactly 2,000 logical lines'

new_case
make_lines "${case_root}/web/src/fixtures/generated/wire.ts" 2001 no
make_lines "${case_root}/web/src/fixtures/handwritten.ts" 501
run_checker "${case_root}"
assert_status 1 'fixture overflow and handwritten fixture'
assert_contains "${stderr_file}" \
  'web/src/fixtures/generated/wire.ts has 2001 lines; the generated fixture limit is 2000' \
  'fixture overflow and handwritten fixture'
assert_contains "${stderr_file}" \
  'web/src/fixtures/handwritten.ts has 501 lines; the source limit is 500' \
  'fixture overflow and handwritten fixture'
pass 'generated fixtures are capped at 2,000 and handwritten fixtures remain capped at 500'

new_case
make_lines "${case_root}/api/crates/core/src/model_test.rs" 501
make_lines "${case_root}/web/src/model.tests.ts" 501
make_lines "${case_root}/web/src/model.test.js" 2501
run_checker "${case_root}"
assert_status 1 'near-miss exclusions'
assert_contains "${stderr_file}" 'model_test.rs has 501 lines; the source limit is 500' \
  'near-miss exclusions'
assert_contains "${stderr_file}" 'model.tests.ts has 501 lines; the source limit is 500' \
  'near-miss exclusions'
assert_not_contains "${stderr_file}" 'model.test.js' 'near-miss exclusions'
pass 'near-miss test filenames remain subject to the production-source limit'

new_case
make_lines "${case_root}/api/crates/a crate/src/a file.rs" 501
run_checker "${case_root}"
assert_status 1 'paths with spaces'
assert_contains "${stderr_file}" \
  'api/crates/a crate/src/a file.rs has 501 lines; the source limit is 500' \
  'paths with spaces'
pass 'source paths containing spaces are scanned without word splitting'

new_case
mkdir -p "${case_root}/.github/scripts"
cp "${checker}" "${case_root}/.github/scripts/check-file-size.sh"
chmod 0755 "${case_root}/.github/scripts/check-file-size.sh"
make_lines "${case_root}/web/src/default-root.ts" 500
set +e
"${case_root}/.github/scripts/check-file-size.sh" \
  >"${stdout_file}" 2>"${stderr_file}"
status=$?
set -e
assert_status 0 'default repository root'
assert_contains "${stdout_file}" 'Source file size check passed: 1 files checked.' \
  'default repository root'
pass 'the checker discovers the repository root from its installed location'

new_case
run_checker "${case_root}/missing"
assert_status 2 'missing root'
assert_contains "${stderr_file}" 'repository root is not a directory' 'missing root'
run_checker "${case_root}" extra
assert_status 2 'extra argument'
assert_contains "${stderr_file}" 'usage: check-file-size.sh [--ci|--full] [repository-root]' \
  'extra argument'
pass 'invalid invocations fail before scanning'

new_case
run_checker "${case_root}"
assert_status 0 'empty source tree'
assert_contains "${stdout_file}" 'Source file size check passed: 0 files checked.' \
  'empty source tree'
pass 'a repository with no matching source files passes'

fixture_git() {
  git -C "${case_root}" -c user.name=Fixture -c user.email=fixture@example.invalid \
    -c commit.gpgSign=false "$@"
}

commit_fixture() {
  fixture_git add .
  fixture_git commit -qm "$1"
}

run_ci_checker() {
  local event=$1
  local base=$2
  GITHUB_EVENT_NAME="${event}" GITHUB_SHA="$(fixture_git rev-parse HEAD)" \
    CMA_FILE_SIZE_BASE="${base}" run_checker --ci "${case_root}"
}

new_case
fixture_git init -q
make_lines "${case_root}/api/crates/core/src/legacy.rs" 502
commit_fixture base
base=$(fixture_git rev-parse HEAD)

make_lines "${case_root}/web/src/new.ts" 501
commit_fixture added
run_ci_checker pull_request "${base}"
assert_status 1 'new production overflow'
assert_contains "${stderr_file}" 'web/src/new.ts has 501 lines' 'new production overflow'
assert_not_contains "${stderr_file}" 'legacy.rs' 'untouched production overflow'
pass 'new oversized production files fail and untouched legacy files are ignored'

fixture_git rm -q web/src/new.ts
make_lines "${case_root}/api/crates/core/src/legacy.rs" 502 no
commit_fixture modified
run_ci_checker push "${base}"
assert_status 1 'modified production overflow'
assert_contains "${stderr_file}" 'legacy.rs has 502 lines' 'modified production overflow'
pass 'a modified legacy production file must meet the 500-line limit'

base=$(fixture_git rev-parse HEAD)
make_lines "${case_root}/api/crates/core/src/tests/fixture.rs" 1999
make_lines "${case_root}/api/crates/core/src/contract_tests/nested/cases.rs" 1999
make_lines "${case_root}/api/crates/layer3-adapter/src/agent_sandbox/pool/v2_mock.rs" 506
commit_fixture tests
run_ci_checker pull_request "${base}"
assert_status 0 'test directory boundary'
assert_contains "${stdout_file}" '3 files checked' 'test directory boundary'
pass 'test directories and the explicit in-memory adapter fixture use the 2,000-line tier'

run_ci_checker push "${base}"
assert_status 0 'untouched legacy push'
pass 'untouched oversized source passes the push ratchet'

make_lines "${case_root}/api/crates/core/src/tests/fixture.rs" 2001
commit_fixture too-large-test
run_ci_checker pull_request "${base}"
assert_status 1 'test directory overflow'
assert_contains "${stderr_file}" 'fixture.rs has 2001 lines; the test source limit is 2000' 'test directory overflow'
pass 'test directory files still have the finite test-source limit'

run_ci_checker push 0000000000000000000000000000000000000000
assert_status 1 'missing push base'
assert_contains "${stderr_file}" 'legacy.rs has 502 lines' 'missing push base'
run_ci_checker pull_request aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa
assert_status 1 'unavailable PR base'
assert_contains "${stderr_file}" 'legacy.rs has 502 lines' 'unavailable PR base'
run_checker --full "${case_root}"
assert_status 1 'full audit'
assert_contains "${stderr_file}" 'legacy.rs has 502 lines' 'full audit'
pass 'missing bases and explicit full scans audit every source file'

printf '1..%d\n' "${tests}"
