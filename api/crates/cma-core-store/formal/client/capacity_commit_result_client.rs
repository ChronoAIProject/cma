use cma_core_store::agent_capacity_recovery::commit_result::{recovery_commit_result, RecoveryCommit};
use cma_kit_mongo::transactions::CommitResolution;
use vstd::prelude::*;

verus! {

fn only_resolved_commit_returns_work() {
    let recorded = recovery_commit_result(CommitResolution::<u8>::Committed, 91u64);
    let retry = recovery_commit_result(CommitResolution::Retry(1u8), 91u64);
    let unknown = recovery_commit_result(CommitResolution::Unknown(2u8), 91u64);
    let failed = recovery_commit_result(CommitResolution::Failed(3u8), 91u64);
    let ghost expected = recorded == RecoveryCommit::Recorded(91u64) && retry is KnownAbort
        && unknown is Unknown && failed is Unknown;
    assert(expected); // checks recovery_commit_result_rule with capacity_commit_result_client::only_resolved_commit_returns_work in recovery_commit_result::recovery_commit_retains_work_only_on_confirmation
}

}
