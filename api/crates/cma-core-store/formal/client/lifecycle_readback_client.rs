use cma_core_store::lifecycle_transaction::readback_rules::{
    commit_readback_time, first_match, first_publication, next_receipt_effect,
    recorded_effect_confirmed, recorded_row_confirmed, segmented_change, ReceiptCounts,
    ReceiptEffect, SegmentedChangeRoute,
};
use cma_core_store::lifecycle_transaction::readback_rules::{first_match_rule, recorded_row_confirmed_rule};
use vstd::prelude::*;

verus! {
    pub fn only_an_equal_row_confirms_an_effect() {
        let equal = recorded_effect_confirmed(Some(true));
        let changed = recorded_effect_confirmed(Some(false));
        let missing = recorded_effect_confirmed(None);
        assert(equal && !changed && !missing); // checks recorded_effect_confirmed_rule with lifecycle_readback_client::only_an_equal_row_confirms_an_effect in lifecycle_readback::only_an_equal_row_confirms_an_effect
    }

    pub fn a_missing_row_confirms_nothing(found: u64, recorded: u64) {
        let any = recorded_row_confirmed(Some(found), recorded, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r });
        let missing = recorded_row_confirmed(None::<u64>, recorded, |l: u64, r: u64| -> (same: bool) requires false, { true });
        let ghost exact = any == (found == recorded) && !missing;
        assert(exact); // checks recorded_row_confirmed_rule with lifecycle_readback_client::a_missing_row_confirms_nothing in lifecycle_readback::only_an_equal_row_confirms_an_effect
    }

    pub fn an_untimed_commit_has_no_snapshot(time: u64) {
        let timed = commit_readback_time(Some(time));
        let untimed = commit_readback_time(None::<u64>);
        let ghost exact = timed is Ok && timed->Ok_0 == time && untimed is Err;
        assert(exact); // checks commit_readback_time_rule with lifecycle_readback_client::an_untimed_commit_has_no_snapshot in lifecycle_readback::an_unknown_commit_is_read_at_its_own_time
    }

    pub fn a_receipt_is_compared_in_order() {
        let counts = ReceiptCounts { segments: 1, agents: 2, logs: 0, events: 1 };
        let children = next_receipt_effect(counts, ReceiptEffect::Sandbox);
        let segment = next_receipt_effect(counts, ReceiptEffect::Children);
        let agent = next_receipt_effect(counts, ReceiptEffect::Segment(0));
        let second = next_receipt_effect(counts, ReceiptEffect::Agent(0));
        let event = next_receipt_effect(counts, ReceiptEffect::Agent(1));
        let end = next_receipt_effect(counts, ReceiptEffect::Event(0));
        let empty = next_receipt_effect(ReceiptCounts { segments: 0, agents: 0, logs: 0, events: 0 }, ReceiptEffect::Children);
        let ghost exact = children == Some(ReceiptEffect::Children) && segment == Some(ReceiptEffect::Segment(0))
            && agent == Some(ReceiptEffect::Agent(0)) && second == Some(ReceiptEffect::Agent(1))
            && event == Some(ReceiptEffect::Event(0)) && end is None && empty is None;
        assert(exact); // checks next_receipt_effect_rule with lifecycle_readback_client::a_receipt_is_compared_in_order in lifecycle_readback::a_receipt_is_compared_in_one_order
    }

    pub fn the_first_named_record_is_taken(records: &[u64], wanted: u64) {
        let found = first_match(records, &wanted, |record: &u64, wanted: &u64| -> (same: bool) ensures same == (*record == *wanted), { *record == *wanted });
        let ghost exact = match found {
            Some(index) => index < records@.len() && records@[index as int] == wanted
                && forall|i: int| 0 <= i < index ==> #[trigger] records@[i] != wanted,
            None => forall|i: int| 0 <= i < records@.len() ==> #[trigger] records@[i] != wanted,
        };
        assert(exact); // checks first_match_rule with lifecycle_readback_client::the_first_named_record_is_taken in lifecycle_readback::the_first_named_record_is_taken
    }

    pub fn only_a_stored_segmented_agent_publishes(agent: u64, row: u32) {
        let unknown = segmented_change(None::<u64>, None::<(u32, bool)>);
        let missing = segmented_change(Some(agent), None::<(u32, bool)>);
        let complete = segmented_change(Some(agent), Some((row, false)));
        let segmented = segmented_change(Some(agent), Some((row, true)));
        let ghost exact = unknown is Missing && missing is Missing && complete is Complete
            && segmented == SegmentedChangeRoute::Publish(agent, row);
        assert(exact); // checks segmented_change_rule with lifecycle_readback_client::only_a_stored_segmented_agent_publishes in lifecycle_readback::only_a_stored_segmented_agent_publishes
    }

    pub fn an_agent_publishes_once(replaced: u64) {
        let first = first_publication(None::<u64>);
        let second = first_publication(Some(replaced));
        assert(first && !second); // checks first_publication_rule with lifecycle_readback_client::an_agent_publishes_once in lifecycle_readback::only_a_stored_segmented_agent_publishes
    }

    proof fn recorded_row_confirmed_has_one_answer<T, F: FnOnce(T, T) -> bool>(
        found: Option<T>, recorded: T, same: F,
        one: bool, other: bool,
    )
        requires
            found is Some ==> cma_core_store::rules::answers_one_result_for(same, found->0, recorded),
            recorded_row_confirmed_rule(found, recorded, same, one),
            recorded_row_confirmed_rule(found, recorded, same, other),
        ensures
            one == other,
    {
    }

    proof fn first_match_has_one_answer<T, K, F: Fn(&T, &K) -> bool>(
        records: &[T], wanted: &K, same: F,
        one: Option<usize>, other: Option<usize>,
    )
        requires
            forall|i: int| 0 <= i < records@.len() ==> cma_core_store::rules::answers_one_result_for(same, &#[trigger] records@[i], wanted),
            first_match_rule(records, wanted, same, one),
            first_match_rule(records, wanted, same, other),
        ensures
            one == other,
    {
    }
}
