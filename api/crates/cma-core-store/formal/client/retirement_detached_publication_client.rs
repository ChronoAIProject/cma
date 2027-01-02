use cma_core_store::retirement_detached_publication::*;
use vstd::prelude::*;

verus! {

pub fn adopted_claim_and_original_allocation() {
    let absent = detached_claim::<u8>(None, false);
    let orphaned = detached_claim::<u8>(None, true);
    let adopted = detached_claim(Some(11u8), true);
    let other = detached_claim(Some(21u8), false);
    let ghost exact = absent == Ok(None) && orphaned == Err(())
        && adopted == Ok(Some(11u8)) && other == Ok(Some(21u8));
    assert(exact); // checks detached_claim_result with retirement_detached_publication_client::adopted_claim_and_original_allocation in retirement_detached_publication::only_an_adopted_claim_can_recover_a_stored_home
}

pub fn only_the_expected_allocation() {
    let accepted = detached_allocation::<u8>(Ok("original"), "original");
    let wrong = detached_allocation::<u8>(Ok("foreign"), "original");
    let unreadable = detached_allocation(Err(7u8), "original");
    let ghost exact = accepted && !wrong && !unreadable;
    assert(exact); // checks detached_allocation_result with retirement_detached_publication_client::only_the_expected_allocation in retirement_detached_publication::only_an_adopted_claim_can_recover_a_stored_home
}

pub fn native_receipt_keeps_its_home() {
    let matched = detached_published_candidate(4u8, Some((9u8, Some("original"))), "original");
    let wrong = detached_published_candidate(4u8, Some((9u8, Some("foreign"))), "original");
    let legacy = detached_published_candidate(4u8, Some((9u8, None)), "original");
    let absent = detached_published_candidate::<u8, u8>(4, None, "original");
    let ghost exact = matched == Some((4u8, 9u8)) && wrong.is_none()
        && legacy.is_none() && absent.is_none();
    assert(exact); // checks detached_published_candidate_result with retirement_detached_publication_client::native_receipt_keeps_its_home in retirement_detached_publication::only_the_matching_receipt_counts_and_validation_precedes_duplicates
}

pub fn validation_precedes_duplicate() {
    let first = detached_published_fold(None, 4u8, Ok(()), 8u8);
    let refused = detached_published_fold(Some(4u8), 9u8, Err(7u8), 8u8);
    let duplicate = detached_published_fold(Some(4u8), 9u8, Ok(()), 8u8);
    let ghost exact = first == Ok(4u8) && refused == Err(7u8) && duplicate == Err(8u8);
    assert(exact); // checks detached_published_fold_result with retirement_detached_publication_client::validation_precedes_duplicate in retirement_detached_publication::only_the_matching_receipt_counts_and_validation_precedes_duplicates
}

pub fn published_first_then_primary() {
    let published = detached_publication_route(Some(4u8), Some(8u8));
    let primary = detached_publication_route(None::<u8>, Some(8u8));
    let missing = detached_publication_route::<u8, u8>(None, None);
    let ghost exact = published == DetachedPublication::VerifyPublished(4u8)
        && primary == DetachedPublication::CheckPrimary(8u8)
        && missing == DetachedPublication::Publish;
    assert(exact); // checks detached_publication_route_result with retirement_detached_publication_client::published_first_then_primary in retirement_detached_publication::published_replay_and_receiptless_primary_are_distinct
}

fn exact_receipt(value: u8) -> (accepted: bool)
    ensures accepted == (value == 23),
{
    value == 23
}

pub fn replay_preserves_receipt() {
    let exact = detached_published_replay(true, Some(23u8), exact_receipt);
    let wrong_receipt = detached_published_replay(true, Some(19u8), exact_receipt);
    let wrong_request = detached_published_replay(false, Some(23u8), exact_receipt);
    let missing = detached_published_replay(true, None, exact_receipt);
    let ghost accepted = exact && !wrong_receipt && !wrong_request && !missing;
    assert(accepted); // checks detached_published_replay_result with retirement_detached_publication_client::replay_preserves_receipt in retirement_detached_publication::published_replay_and_receiptless_primary_are_distinct
}

pub proof fn detached_published_replay_has_one_answer<R, C: FnOnce(R) -> bool>(
    request: bool, receipt: &Option<R>, compare: C, first: bool, second: bool,
)
    requires
        detached_published_replay_answers(request, receipt, compare),
        detached_published_replay_result(request, receipt, compare, first),
        detached_published_replay_result(request, receipt, compare, second),
    ensures
        first == second,
{
}

pub fn primary_requires_an_empty_receipt() {
    let exact = detached_primary_compatible::<u8>(true, None);
    let foreign = detached_primary_compatible::<u8>(false, None);
    let occupied = detached_primary_compatible(true, Some(7u8));
    let ghost accepted = exact && !foreign && !occupied;
    assert(accepted); // checks detached_primary_compatible_result with retirement_detached_publication_client::primary_requires_an_empty_receipt in retirement_detached_publication::published_replay_and_receiptless_primary_are_distinct
}

}
