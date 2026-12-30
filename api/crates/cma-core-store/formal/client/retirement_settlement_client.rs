use cma_core_store::sandbox_transactions::retirement_settlement::{retirement_gate, RetirementGate};
use vstd::prelude::*;

verus! {

pub fn only_the_observed_stage_can_clear<E>(observed: RetirementGate<E>) {
    let ghost supplied = observed;
    let allowed = retirement_gate(observed);
    let unsettled = retirement_gate::<u64>(RetirementGate::SealSettlement(Ok(false)));
    let owed = retirement_gate::<u64>(RetirementGate::PoolClaimOutstanding(Ok(true)));
    let pending_archive = retirement_gate::<u64>(RetirementGate::ArchivePending(Ok(true)));
    let clear_archive = retirement_gate::<u64>(RetirementGate::ArchivePending(Ok(false)));
    let failure = retirement_gate(RetirementGate::ArchivePending(Err(91u64)));
    assert(allowed == Ok(true) ==> (supplied matches RetirementGate::SealSettlement(Ok(true))
        || supplied matches RetirementGate::PoolClaimOutstanding(Ok(false))
        || supplied matches RetirementGate::ArchivePending(Ok(false))));
    assert(unsettled == Ok(false) && owed == Ok(false));
    assert(pending_archive == Ok(false) && clear_archive == Ok(true)); // checks retirement_gate_result with retirement_settlement_client::only_the_observed_stage_can_clear in retirement_settlement::settlement_checks_follow_the_original_transaction_order
    assert(failure == Err(91));
}

}
