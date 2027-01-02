use cma_core_store::agent_inspection_park::settlement::rules::*;
use cma_kit_mongo::transactions::CommitResolution;
use cma_sandbox_domain::ownership::OwnershipError;
use vstd::prelude::*;

verus! {

fn only_a_transient_start_is_repeated() {
    let again = start_repeats(true);
    let failed = start_repeats(false);
    assert(again && !failed); // checks confirmation_start_rule with inspection_settlement_client::only_a_transient_start_is_repeated in inspection_settlement::only_a_transient_start_is_repeated
}

fn every_write_result_has_its_step() {
    let written = applied_step(Applied::Written);
    let unchanged = applied_step(Applied::Unchanged);
    let transient = applied_step(Applied::Transient);
    let refused = applied_step(Applied::Refused);
    assert(written is Commit && unchanged is Stale && transient is Repeat && refused is Fail); // checks confirmation_applied_rule with inspection_settlement_client::every_write_result_has_its_step in inspection_settlement::every_write_result_has_its_name
}

fn every_commit_result_has_its_step() {
    let committed = commit_step::<u64>(CommitResolution::Committed);
    let retry = commit_step(CommitResolution::Retry(1u64));
    let unknown = commit_step(CommitResolution::Unknown(2u64));
    let failed = commit_step(CommitResolution::Failed(3u64));
    assert(committed is Confirmed && retry is Repeat && unknown is ReadBack && failed == CommitStep::Fail(3u64)); // checks confirmation_commit_rule with inspection_settlement_client::every_commit_result_has_its_step in inspection_settlement::every_commit_result_has_its_step
}

fn only_a_stored_confirmation_counts() {
    let stored = read_back(true);
    let missing = read_back(false);
    assert(stored is Ok && missing is Err && missing->Err_0 is Stale); // checks confirmation_readback_rule with inspection_settlement_client::only_a_stored_confirmation_counts in inspection_settlement::unknown_commit_reconciles_by_readback_without_retrying
}

}
