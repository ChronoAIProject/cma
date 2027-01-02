use cma_operation_runner::fenced_timeout::provision_cold_entry_rules::{
    provision_cold_entry, ColdEntryAction, ColdEntryObservation,
};
use cma_sandbox_domain::lease::{MajorOpKind, OpExecPhase};
use vstd::prelude::*;

verus! {

pub fn check_provision_cold_entry(
    observed: ColdEntryObservation<u64, u64, bool>,
    attempt: u32,
) {
    let action = provision_cold_entry(observed, attempt);
    assert((action matches ColdEntryAction::LoseCustody) <==> (observed matches ColdEntryObservation::ParentRead(Ok(None)) || (observed matches ColdEntryObservation::Gate(kind, phase) && !(kind is ProvisionSandbox && phase is Executing)))); // checks provision_cold_entry_result with provision_cold_entry_client::check_provision_cold_entry in fenced_timeout::provision_cold_entry::cold_entry_reads_only_executing_provision_and_splits_missing_from_unavailable
    let executing = provision_cold_entry::<u64, u64, bool>(ColdEntryObservation::Gate(MajorOpKind::ProvisionSandbox, OpExecPhase::Executing), 4u32);
    let prepared = provision_cold_entry::<u64, u64, bool>(ColdEntryObservation::Gate(MajorOpKind::ClaimPreparedSandbox, OpExecPhase::Executing), 0u32);
    let rollback = provision_cold_entry::<u64, u64, bool>(ColdEntryObservation::Gate(MajorOpKind::ProvisionSandbox, OpExecPhase::FencingRollback), 0u32);
    let missing = provision_cold_entry::<u64, u64, bool>(ColdEntryObservation::ParentRead(Ok(None)), 9u32);
    let unavailable = provision_cold_entry::<u64, u64, bool>(ColdEntryObservation::ParentRead(Err(true)), 3u32);
    let tied = provision_cold_entry::<u64, u64, bool>(ColdEntryObservation::ParentRead(Err(false)), 4u32);
    let present = provision_cold_entry::<u64, u64, bool>(ColdEntryObservation::ParentRead(Ok(Some((1u64, 2u64)))), 3u32);
    assert(executing matches ColdEntryAction::ReadParentAndWorkspace && prepared matches ColdEntryAction::LoseCustody && rollback matches ColdEntryAction::LoseCustody && missing matches ColdEntryAction::LoseCustody);
    assert(unavailable == ColdEntryAction::RetryAfterMillis(2000) && tied == ColdEntryAction::RetryAfterMillis(2000) && present == ColdEntryAction::Continue(1u64, 2u64));
}

}
