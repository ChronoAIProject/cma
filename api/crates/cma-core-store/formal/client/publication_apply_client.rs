use cma_core_store::agent_worker_transaction::publication_apply::rules::*;
use cma_core_store::work_publication::rules::FenceFailure;
use vstd::prelude::*;

verus! {

fn a_rebuilt_step_needs_its_agent_and_its_parents() {
    let first = rebuild_step(4, 4, None);
    let held = rebuild_step(4, 4, Some(true));
    let changed = rebuild_step(5, 4, Some(true));
    let newer = rebuild_step(4, 4, Some(false));
    assert(first is Hold && held is Publish && changed is Stale && newer is Stale); // checks rebuilt_step_rule with publication_apply_client::a_rebuilt_step_needs_its_agent_and_its_parents in publication_apply::every_step_of_a_publication_has_its_answer
}

fn a_staged_log_is_offered_once() {
    let staged = adoption_offer(true, false, Some(7u8));
    let unselected = adoption_offer(false, true, Some(7u8));
    let offered = adoption_offer(false, false, Some(7u8));
    assert(staged is None && unselected == Some(None::<u8>) && offered == Some(Some(7u8))); // checks adoption_offer_rule with publication_apply_client::a_staged_log_is_offered_once in publication_apply::every_step_of_a_publication_has_its_answer
}

fn only_an_unknown_entry_is_added() {
    let kept = |entry: &u64| -> (known: bool)
        ensures known == (*entry < 3),
    {
        *entry < 3
    };
    let list: [u64; 2] = [1, 5];
    let next = list.as_slice();
    let adds = adds_entry(next, kept);
    proof {
        assert(next@[1] == 5);
    }
    assert(adds); // checks added_entry_rule with publication_apply_client::only_an_unknown_entry_is_added in publication_apply::only_a_new_debt_needs_its_sandbox
}

/// The same lists and the same answers give one result.
proof fn an_added_entry_has_one_answer<'a, T, F: Fn(&'a T) -> bool>(next: &'a [T], kept: F, one: bool, other: bool)
    requires added_entry_rule(next, kept, one), added_entry_rule(next, kept, other),
    ensures one == other,
{
    if one != other {
        let missed = choose |i: int| 0 <= i < next@.len() && !kept.ensures((&#[trigger] next@[i],), true);
        assert(kept.ensures((&next@[missed],), true));
    }
}

/// The same hold with the same error gives one report.
proof fn an_obligation_failure_has_one_answer<D, E, F: FnOnce(E) -> D>(
    unknown: bool, error: E, unavailable: F, one: FenceFailure<D, E>, other: FenceFailure<D, E>,
)
    requires
        unavailable_answers_once(unknown, error, unavailable),
        obligation_failure_rule(unknown, error, unavailable, one),
        obligation_failure_rule(unknown, error, unavailable, other),
    ensures one == other,
{
}

fn a_new_debt_needs_its_sandbox() {
    let none = obligation_step(false, Some(false));
    let first = obligation_step(true, None);
    let held = obligation_step(true, Some(true));
    let lost = obligation_step(true, Some(false));
    assert(none is Publish && first is Hold && held is Publish && lost is Refuse); // checks obligation_step_rule with publication_apply_client::a_new_debt_needs_its_sandbox in publication_apply::every_step_of_a_publication_has_its_answer
}

fn only_an_unknown_hold_is_unavailable() {
    let unavailable = |error: u64| -> (refusal: u32)
        ensures refusal == error % 100,
    {
        (error % 100) as u32
    };
    let unknown: FenceFailure<u32, u64> = obligation_failure(true, 207, unavailable);
    let driver: FenceFailure<u32, u64> = obligation_failure(false, 207, unavailable);
    assert(unknown == FenceFailure::<u32, u64>::Domain(7) && driver == FenceFailure::<u32, u64>::Driver(207)); // checks obligation_failure_rule with publication_apply_client::only_an_unknown_hold_is_unavailable in publication_apply::an_unknown_hold_is_unavailable
}

fn a_log_ends_where_its_source_says() {
    let proved = ProvedLog { entries: 9, last: None, scanned: Some(4u8) };
    let segments = prior_log(6, Some(Some(3u8)), None);
    let history = prior_log(6, None, Some(proved));
    assert(segments == PriorLog { entries: 6, last: Some(3u8), head: Some(3u8) } && history == PriorLog { entries: 9, last: None, head: Some(4u8) }); // checks prior_log_rule with publication_apply_client::a_log_ends_where_its_source_says in publication_apply::every_step_of_a_publication_has_its_answer
}

fn an_observed_open_is_judged_by_its_proof() {
    let open = publication_check(Some(5u8), true);
    let without = publication_check(None::<u8>, true);
    let ordinary = publication_check(None::<u8>, false);
    assert(open == PublicationCheck::Prepared(5u8) && without is WithSandbox && ordinary is Ordinary); // checks publication_check_rule with publication_apply_client::an_observed_open_is_judged_by_its_proof in publication_apply::every_step_of_a_publication_has_its_answer
}

} // verus!
