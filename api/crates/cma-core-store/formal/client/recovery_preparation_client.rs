use cma_core_store::agent_capacity_recovery::commit_result::RecoveryCommit;
use cma_core_store::agent_capacity_recovery::preparation::rules::*;
use vstd::prelude::*;

verus! {

fn an_earlier_admission_stays_unresolved() {
    let new = fresh_admission(RecoveryCommit::Recorded(Some(7u64)));
    let earlier = fresh_admission(RecoveryCommit::Recorded(None::<u64>));
    let unknown = fresh_admission(RecoveryCommit::<Option<u64>>::Unknown);
    let aborted = fresh_admission(RecoveryCommit::<Option<u64>>::KnownAbort);
    assert(new == RecoveryCommit::Recorded(7u64) && earlier is Unknown && unknown is Unknown && aborted is KnownAbort); // checks recovery_fresh_admission_rule with recovery_preparation_client::an_earlier_admission_stays_unresolved in recovery_admission::an_earlier_admission_stays_unresolved
}

fn only_a_legacy_log_is_staged() {
    let staged = staging_permit(true, Some(7u64));
    let refused = staging_permit(true, None::<u64>);
    let segmented = staging_permit(false, Some(7u64));
    assert(staged == Ok::<Option<u64>, NoSlot>(Some(7u64)) && refused is Err && segmented == Ok::<Option<u64>, NoSlot>(None)); // checks recovery_staging_permit_rule with recovery_preparation_client::only_a_legacy_log_is_staged in recovery_admission::only_a_legacy_log_is_staged
}

} // verus!
