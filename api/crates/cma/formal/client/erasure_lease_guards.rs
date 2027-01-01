//! Read the exact retirement lease and keep unfinished work out of the delete page.
use cma::store::account_erasure::guards::lease_rules::{
    retirement_lease_disposition, retirement_parent_revision, retired_work_blocks, ObservedOperation,
    RetirementEvidence,
};
use vstd::prelude::*;

verus! {
fn a_retirement_lease_is_returned_and_each_missing_lease_fence_holds() {
    let stable = RetirementEvidence { seal: false, debt_groups: false, no_effect_proofs: false, preemption: false };
    let legacy = retirement_lease_disposition::<u8>(None, true, stable);
    let foreign_retired = retirement_lease_disposition::<u8>(Some(ObservedOperation::Other), true, stable);
    let foreign_open = retirement_lease_disposition::<u8>(Some(ObservedOperation::Other), false, stable);
    let seal = RetirementEvidence { seal: true, ..stable };
    let debt_groups = RetirementEvidence { debt_groups: true, ..stable };
    let no_effect = RetirementEvidence { no_effect_proofs: true, ..stable };
    let preemption = RetirementEvidence { preemption: true, ..stable };
    let preserved = retirement_lease_disposition(Some(ObservedOperation::Retirement(17u8)), true, seal);
    let no_lease_with_seal = retirement_lease_disposition::<u8>(None, false, seal);
    let no_lease_with_debt = retirement_lease_disposition::<u8>(None, false, debt_groups);
    let no_lease_with_proof = retirement_lease_disposition::<u8>(None, false, no_effect);
    let no_lease_with_preemption = retirement_lease_disposition::<u8>(None, false, preemption);
    assert(legacy == Ok(None) && foreign_retired == Err(()) && foreign_open == Ok(None) && preserved == Ok(Some(17u8)) && no_lease_with_seal == Err(()) && no_lease_with_debt == Err(()) && no_lease_with_proof == Err(()) && no_lease_with_preemption == Err(())); // checks erasure_retirement_lease_rule with a_retirement_lease_is_returned_and_each_missing_lease_fence_holds in store::account_erasure::guards::lease_tests::retirement_lease_checks_each_retained_bson_field
}

fn only_a_retired_row_with_expired_work_is_clear() {
    let missing = retired_work_blocks(true, None, None);
    let equal = retired_work_blocks(true, Some(Some(-10)), Some(-10));
    let busy = retired_work_blocks(true, Some(Some(200)), Some(199));
    let unread_expiry = retired_work_blocks(true, Some(None), Some(20));
    let unread_now = retired_work_blocks(true, Some(Some(20)), None);
    let running = retired_work_blocks(false, None, Some(200));
    assert(!missing && !equal && busy && unread_expiry && unread_now && running); // checks erasure_retired_work_rule with only_a_retired_row_with_expired_work_is_clear in store::account_erasure::guards::lease_tests::sandbox_waits_for_retirement_and_work_expiry
}

fn the_parent_fence_keeps_the_exact_stored_revision_and_signed_expected_revision() {
    let exact = retirement_parent_revision(Some(38_u8), 49);
    let missing = retirement_parent_revision::<u8>(None, 49);
    let max = retirement_parent_revision(Some(38_u8), i64::MAX as u64);
    let overflow = retirement_parent_revision(Some(38_u8), i64::MAX as u64 + 1);
    assert(exact == Some((38_u8, 49)) && missing is None && max == Some((38_u8, i64::MAX)) && overflow is None); // checks erasure_retirement_parent_revision_rule with the_parent_fence_keeps_the_exact_stored_revision_and_signed_expected_revision in store::account_erasure::guards::lease_tests::the_parent_fence_keeps_the_exact_stored_revision_and_signed_expected_revision
}
}
