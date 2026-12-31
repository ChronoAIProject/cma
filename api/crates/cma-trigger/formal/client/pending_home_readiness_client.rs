use cma_trigger::pending_home_readiness_rules::*;
use vstd::prelude::*;

verus! {

pub fn check_pending_home_activation(active: bool) {
    let disabled = pending_home_activation(None);
    assert(disabled == Err(PendingHomeReadinessError::Disabled)); // checks pending_home_activation_result with check_pending_home_activation in pending_home_readiness_observes_activation_and_exact_index
    let inactive = pending_home_activation(Some(false));
    assert(inactive == Err(PendingHomeReadinessError::CapacityInactive));
    let enabled = pending_home_activation(Some(active));
    assert((enabled is Ok) == active);
}

pub fn check_pending_home_inspected_indexes(receipt: u64) {
    let unavailable = pending_home_inspected_indexes::<u64>(Err(PendingHomeIndexInspection::Unavailable));
    assert(unavailable == Err(PendingHomeReadinessError::Unavailable)); // checks pending_home_inspected_indexes_result with check_pending_home_inspected_indexes in pending_home_readiness_observes_activation_and_exact_index
    let mismatch = pending_home_inspected_indexes::<u64>(Err(PendingHomeIndexInspection::DefinitionMismatch));
    assert(mismatch == Err(PendingHomeReadinessError::IndexMismatch));
    let missing = pending_home_inspected_indexes::<u64>(Ok(None));
    assert(missing == Err(PendingHomeReadinessError::IndexMissing));
    let inspected = pending_home_inspected_indexes(Ok(Some(receipt)));
    assert(inspected == Ok(receipt));
}

pub fn check_pending_home_index_comparison(missing: usize) {
    let absent = pending_home_index_comparison::<u8>(Ok(1));
    assert(absent == Err(PendingHomeReadinessError::IndexMissing)); // checks pending_home_index_comparison_result with check_pending_home_index_comparison in pending_home_readiness_observes_activation_and_exact_index
    let exact = pending_home_index_comparison::<u8>(Ok(0));
    assert(exact == Ok(()));
    let mismatch = pending_home_index_comparison(Err(9u8));
    assert(mismatch == Err(PendingHomeReadinessError::IndexMismatch));
    if missing > 1 {
        let observed = pending_home_index_comparison::<u8>(Ok(missing));
        assert(observed == Err(PendingHomeReadinessError::IndexMissing));
    }
}
}
