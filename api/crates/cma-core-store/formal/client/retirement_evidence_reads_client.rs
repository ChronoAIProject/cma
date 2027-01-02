use cma_core_store::lifecycle_execution::agent_rules::single_result;
use cma_core_store::retirement_evidence_reads::{
    first_matching_evidence, retirement_child_fence_number, retirement_cleanup_start,
    retirement_pool_claim_adoption,
};
use vstd::prelude::*;

verus! {

pub fn the_first_qualifying_evidence_or_refusal_wins<F: Fn(&u8) -> Result<bool, u8> + Copy>(
    qualifies: F, other: u8, exact: u8, broken: u8, error: Ghost<u8>,
)
    requires
        forall|row: &u8| qualifies.requires((row,)),
        single_result(qualifies),
        qualifies.ensures((&other,), Ok(false)),
        qualifies.ensures((&exact,), Ok(true)),
        qualifies.ensures((&broken,), Err(error@)),
{
    let matched = [other, exact, exact, broken];
    let refused = [other, broken, exact];
    let missing = [other, other];
    let selected = first_matching_evidence(&matched, qualifies);
    let error_result = first_matching_evidence(&refused, qualifies);
    let empty = first_matching_evidence(&missing, qualifies);
    assert(
        matched@[0] == other && matched@[1] == exact && matched@[2] == exact
        && matched@[3] == broken && refused@[0] == other && refused@[1] == broken
        && refused@[2] == exact && missing@[0] == other && missing@[1] == other
    );
    assert(selected == Ok(Some(1)) && error_result == Err(error@) && empty == Ok(None)); // checks first_matching_evidence_result with retirement_evidence_reads_client::the_first_qualifying_evidence_or_refusal_wins in retirement_evidence_reads::only_the_first_reached_evidence_or_error_wins
}

pub fn a_final_start_error_is_returned_with_its_original_value() {
    let success = retirement_cleanup_start(Ok::<u8, (bool, u8)>(2), false);
    let retry = retirement_cleanup_start::<u8, u8>(Err((true, 7)), true);
    let exhausted = retirement_cleanup_start::<u8, u8>(Err((true, 11)), false);
    let permanent = retirement_cleanup_start::<u8, u8>(Err((false, 13)), true);
    assert(success == Ok(Some(2)) && retry == Ok(None) && exhausted == Err(11) && permanent == Err(13)); // checks retirement_cleanup_start_result with retirement_evidence_reads_client::a_final_start_error_is_returned_with_its_original_value in retirement_evidence_reads::a_start_error_survives_the_final_attempt
}

pub fn a_negative_fence_does_not_request_a_reread() {
    let missing = retirement_child_fence_number(None, 7u8);
    let zero = retirement_child_fence_number(Some(0), 7u8);
    let negative = retirement_child_fence_number(Some(-1), 7u8);
    assert(missing == Ok(None) && zero == Ok(Some(0)) && negative == Err(7)); // checks retirement_child_fence_number_result with retirement_evidence_reads_client::a_negative_fence_does_not_request_a_reread in retirement_evidence_reads::missing_zero_and_negative_fences_are_distinct
}

pub fn only_exact_adoption_evidence_counts(adopted: &str, other: &str)
    requires adopted@ != other@,
{
    let accepted = retirement_pool_claim_adoption(Some(adopted), adopted);
    let different = retirement_pool_claim_adoption(Some(other), adopted);
    let absent = retirement_pool_claim_adoption(None, adopted);
    assert(accepted && !different && !absent); // checks retirement_pool_claim_adoption_result with retirement_evidence_reads_client::only_exact_adoption_evidence_counts in retirement_evidence_reads::adoption_requires_its_exact_evidence
}

}
