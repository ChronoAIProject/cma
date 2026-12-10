#!/usr/bin/env bash
set -euo pipefail

binary=$1
fixture=$2
version=$3
tree=$4
launcher=.github/scripts/layer4-container-tests.sh
digest=$(sha256sum "$binary" | cut -d' ' -f1)
positive=command::tests::live_setup_completes_with_a_preexisting_install_service
log="$RUNNER_TEMP/unit.log"

one() {
    if "$launcher" "$fixture" "$tree" "$binary" "$digest" "$1" >"$log" 2>&1; then
        echo "UNIT $version PASS $1"
        return 0
    fi
    echo "UNIT $version FAIL $1"
    grep -E '^test result: |^Expected a |^Missing libtest|^Layer 4 tests require|^docker: |^/fixture/test-bin: ' "$log" | head -n 4 || true
    return 1
}

failed=0
if [[ "$version" == before ]]; then
    if one "$positive"; then
        echo "Unexpected positive result on the base"
        failed=1
    elif grep -Fq 'preexisting install service must not block live setup:' "$log" &&
         grep -Fq 'command_writer_unconfirmed' "$log" &&
         grep -Fq "test $positive ... FAILED" "$log"; then
        grep -F 'preexisting install service must not block live setup:' "$log" | head -n 1
        echo "EXPECTED RED at the finality assertion"
    else
        echo "Missing named red assertion"
        failed=1
    fi
else
    for selector in "$positive" \
        command::tests::cancelled_workspace_setup_joins_its_writers_and_preserves_a_sibling \
        command::tests::workspace_setup_refuses_finality_for_a_detached_writer \
        command::tests::recovered_setup_without_join_proof_preserves_a_writer_outside_its_checkout \
        command::tests::recovered_setup_accepts_proven_exit_in_the_runtime_namespace \
        git::tests::runtime_git_waits_for_maintenance_in_both_source_modes \
        writer_process::tests::setup_baseline_exempts_only_the_original_live_identity; do
        one "$selector" || failed=1
    done
fi

while IFS= read -r selector; do
    if ! one "$selector"; then
        # The comparison needs an actual test result, including a retained failure.
        grep -Fq "test $selector ... FAILED" "$log" || failed=1
    fi
done < .github/scripts/diag-workspace-unit-selectors.txt
exit "$failed"
