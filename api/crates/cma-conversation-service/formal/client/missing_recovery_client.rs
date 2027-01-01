use cma_conversation_service::missing_recovery::{
    reconciliation_pending, recovery_after_capacity, recovery_after_inspection, recovery_agent,
    CapacityObservation, MissingRecovery,
};
use vstd::prelude::*;

verus! {

pub fn check_recovery_agent(original: u64) {
    let found = recovery_agent::<u64, ()>(Ok(Some(original)));
    assert(found == Ok(original)); // checks recovery_agent_rule with check_recovery_agent in missing_recovery::store_read_keeps_the_exact_agent_or_refusal
    let gone = recovery_agent::<u64, ()>(Ok(None));
    let unavailable = recovery_agent::<u64, u8>(Err(9));
    assert(gone == Err(MissingRecovery::Superseded));
    assert(unavailable == Err(MissingRecovery::StoreUnavailable));
}

pub fn check_recovery_after_inspection() {
    let parked = recovery_after_inspection::<()>(Ok(true), false);
    assert(parked == Err(MissingRecovery::InspectionParked)); // checks recovery_after_inspection_rule with check_recovery_after_inspection in missing_recovery::inspection_failure_and_park_precede_recovery_eligibility
    let unavailable = recovery_after_inspection(Err(8u8), true);
    let ineligible = recovery_after_inspection::<()>(Ok(false), false);
    let eligible = recovery_after_inspection::<()>(Ok(false), true);
    assert(unavailable == Err(MissingRecovery::StoreUnavailable));
    assert(ineligible == Err(MissingRecovery::NotEligible));
    assert(eligible is Ok);
}

pub fn check_recovery_after_capacity(revision: u64, observed: u64) {
    let stale = recovery_after_capacity(17, Some(CapacityObservation::Ordinary { expected_revision: 18 }));
    assert(stale == Err(MissingRecovery::Superseded)); // checks recovery_after_capacity_rule with check_recovery_after_capacity in missing_recovery::capacity_keeps_exact_ordinary_revision_and_distinct_outcomes
    let current = recovery_after_capacity(17, Some(CapacityObservation::Ordinary { expected_revision: 17 }));
    assert(current is Ok);
    let same = recovery_after_capacity(revision, Some(CapacityObservation::Ordinary { expected_revision: observed }));
    assert(same is Ok <==> revision == observed);
    let unconfigured = recovery_after_capacity(revision, None);
    let recovered = recovery_after_capacity(revision, Some(CapacityObservation::Recovered));
    let deferred = recovery_after_capacity(revision, Some(CapacityObservation::Deferred));
    let invalid = recovery_after_capacity(revision, Some(CapacityObservation::InvalidEvidence));
    let unavailable = recovery_after_capacity(revision, Some(CapacityObservation::Unavailable));
    assert(unconfigured is Ok);
    assert(recovered == Err(MissingRecovery::AlreadyScheduled));
    assert(deferred == Err(MissingRecovery::CapacityDeferred));
    assert(invalid == Err(MissingRecovery::CapacityInvalidEvidence));
    assert(unavailable == Err(MissingRecovery::CapacityUnavailable));
}

pub fn check_reconciliation_pending(observed: MissingRecovery) {
    let scheduled = reconciliation_pending(MissingRecovery::ReconciliationPending);
    let attached = reconciliation_pending(MissingRecovery::Attached);
    assert(scheduled && !attached); // checks reconciliation_pending_rule with check_reconciliation_pending in missing_recovery::only_pending_reconciliation_requests_attachment
    let pending = reconciliation_pending(observed);
    assert(pending <==> observed is ReconciliationPending);
}

}
