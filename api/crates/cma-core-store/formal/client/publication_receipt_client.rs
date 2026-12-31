use cma_core_store::agent_worker_transaction::publication_receipt::rules::*;
use vstd::prelude::*;

verus! {

fn same(left: &u8, right: &u8) -> (same: bool)
    ensures same == (*left == *right),
{
    *left == *right
}

fn only_an_adopted_publication_may_have_another_agent() {
    let same = agent_confirmed(false, true);
    let changed = agent_confirmed(false, false);
    let adopted = agent_confirmed(true, false);
    assert(same && !changed && adopted); // checks work_receipt_agent_rule with publication_receipt_client::only_an_adopted_publication_may_have_another_agent in publication_receipt::the_agent_must_be_the_published_one
}

fn an_adopted_publication_leaves_its_worktree_out() {
    let compared = worktree_to_confirm(false, Some(7u8));
    let adopted = worktree_to_confirm(true, Some(7u8));
    let absent = worktree_to_confirm(false, None::<u8>);
    assert(compared == Some(7u8) && adopted == None::<u8> && absent == None::<u8>); // checks work_receipt_worktree_rule with publication_receipt_client::an_adopted_publication_leaves_its_worktree_out in publication_receipt::an_adopted_publication_is_confirmed_by_its_record
}

fn the_last_entry_stands_at_the_agent() {
    let same = tail_reaches(Some(7), 7);
    let early = tail_reaches(Some(6), 7);
    let late = tail_reaches(Some(8), 7);
    let none = tail_reaches(None, 7);
    assert(same && !early && !late && none); // checks work_receipt_tail_rule with publication_receipt_client::the_last_entry_stands_at_the_agent in publication_receipt::a_receipt_ends_at_its_agent
}

fn a_record_holds_the_whole_receipt() {
    let both = recorded_result(true, true);
    let agent = recorded_result(false, true);
    let logs = recorded_result(true, false);
    assert(both && !agent && !logs); // checks work_receipt_record_rule with publication_receipt_client::a_record_holds_the_whole_receipt in publication_receipt::an_adopted_publication_is_confirmed_by_its_record
}

fn each_published_entry_is_found_in_its_order() {
    let earlier = published_step(Some(5), 4, &1u8, Some(&1u8), same);
    let first = published_step(Some(5), 5, &1u8, Some(&1u8), same);
    let changed = published_step(Some(5), 5, &2u8, Some(&1u8), same);
    let extra = published_step(Some(5), 6, &1u8, None, same);
    let silent = published_step(None, 6, &1u8, None, same);
    assert(earlier is Earlier && first is Published && changed is Changed && extra is Changed && silent is Earlier); // checks work_receipt_step_rule with publication_receipt_client::each_published_entry_is_found_in_its_order in publication_receipt::every_published_entry_is_found_in_the_log
}

fn no_published_entry_may_be_missing() {
    let whole = log_whole(2, 2);
    let short = log_whole(1, 2);
    assert(whole && !short); // checks work_receipt_log_rule with publication_receipt_client::no_published_entry_may_be_missing in publication_receipt::every_published_entry_is_found_in_the_log
}

fn a_published_event_is_stored() {
    let stored = event_confirmed(true, true);
    let missing = event_confirmed(true, false);
    let none = event_confirmed(false, false);
    assert(stored && !missing && none); // checks work_receipt_event_rule with publication_receipt_client::a_published_event_is_stored in publication_receipt::a_published_event_must_be_stored
}

} // verus!
