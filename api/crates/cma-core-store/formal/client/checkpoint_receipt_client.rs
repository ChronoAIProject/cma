use cma_core_store::lifecycle_transaction::checkpoint_receipt_rules::{
    begins_checkpoint_capture, captured_agent_confirmed, captured_child_confirmed,
    receipt_database_matches, written_capture_fence, CapturedRecord,
};
use cma_core_store::lifecycle_transaction::checkpoint_receipt_rules::{captured_agent_confirmed_rule, captured_child_confirmed_rule};
use vstd::prelude::*;

verus! {
    pub fn only_the_begin_records_its_children() {
        let begin = begins_checkpoint_capture(false, true);
        let running = begins_checkpoint_capture(true, true);
        let finished = begins_checkpoint_capture(true, false);
        let absent = begins_checkpoint_capture(false, false);
        assert(begin && !running && !finished && !absent); // checks begins_checkpoint_capture_rule with checkpoint_receipt_client::only_the_begin_records_its_children in checkpoint_receipt::only_the_begin_of_a_capture_records_children
    }

    pub fn only_a_positive_fence_was_written() {
        let first = written_capture_fence(Some(1));
        let zero = written_capture_fence(Some(0));
        let negative = written_capture_fence(Some(-1));
        let absent = written_capture_fence(None);
        assert(first == Some(1i64) && zero is None && negative is None && absent is None); // checks written_capture_fence_rule with checkpoint_receipt_client::only_a_positive_fence_was_written in checkpoint_receipt::only_a_positive_fence_was_written_by_this_begin
    }

    pub fn a_receipt_stays_in_its_database() {
        proof { reveal_strlit("cma"); reveal_strlit("other"); }
        let same = receipt_database_matches("cma", "cma");
        let other = receipt_database_matches("cma", "other");
        assert("cma"@.len() != "other"@.len());
        assert(same && !other); // checks receipt_database_matches_rule with checkpoint_receipt_client::a_receipt_stays_in_its_database in checkpoint_receipt::a_child_is_confirmed_only_under_its_recorded_fence
    }

    pub fn a_child_is_confirmed_only_under_its_fence(actual: u64, recorded: u64, stored: Option<i64>, fence: i64) {
        let any = captured_child_confirmed(actual, recorded, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, stored, fence);
        let other_fence = captured_child_confirmed(7u64, 7u64, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, Some(5), 4);
        let changed = captured_child_confirmed(7u64, 8u64, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, Some(4), 4);
        let ghost exact = any == (actual == recorded && stored == Some(fence)) && !other_fence && !changed;
        assert(exact); // checks captured_child_confirmed_rule with checkpoint_receipt_client::a_child_is_confirmed_only_under_its_fence in checkpoint_receipt::a_child_is_confirmed_only_under_its_recorded_fence
    }

    pub fn an_agent_source_is_read_only_for_the_same_agent(agent: u64, source: u64, recorded: u64, stored: Option<i64>, fence: i64) {
        let any = captured_agent_confirmed(agent, CapturedRecord { agent, source: recorded, fence }, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, || -> (found: Result<u64, u8>) ensures found == Ok::<u64, u8>(source), { Ok(source) }, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, stored);
        let unreadable = captured_agent_confirmed(agent, CapturedRecord { agent, source: recorded, fence }, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, || -> (found: Result<u64, u8>) ensures found == Err::<u64, u8>(9u8), { Err(9u8) }, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, stored);
        let changed = captured_agent_confirmed(7u64, CapturedRecord { agent: 8u64, source: recorded, fence }, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, || -> (found: Result<u64, u8>) requires false, { Err(9u8) }, |l: u64, r: u64| -> (same: bool) ensures same == (l == r), { l == r }, Some(fence));
        let ghost exact = any == Ok::<bool, u8>(source == recorded && stored == Some(fence))
            && unreadable == Err::<bool, u8>(9u8) && changed == Ok::<bool, u8>(false);
        assert(exact); // checks captured_agent_confirmed_rule with checkpoint_receipt_client::an_agent_source_is_read_only_for_the_same_agent in checkpoint_receipt::a_child_is_confirmed_only_under_its_recorded_fence
    }

    proof fn captured_child_confirmed_has_one_answer<C, F: FnOnce(C, C) -> bool>(
        actual: C, recorded: C, same: F, stored: Option<i64>, fence: i64,
        one: bool, other: bool,
    )
        requires
            cma_core_store::rules::answers_one_result_for(same, actual, recorded),
            captured_child_confirmed_rule(actual, recorded, same, stored, fence, one),
            captured_child_confirmed_rule(actual, recorded, same, stored, fence, other),
        ensures
            one == other,
    {
    }

    proof fn captured_agent_confirmed_has_one_answer<A, S, R, E, F: FnOnce(A, A) -> bool, G: FnOnce() -> Result<S, E>, H: FnOnce(S, R) -> bool>(
        actual: A, recorded: CapturedRecord<A, R>, same_agent: F, source: G, same_source: H, stored: Option<i64>,
        one: Result<bool, E>, other: Result<bool, E>,
    )
        requires
            cma_core_store::rules::answers_one_result_for(same_agent, actual, recorded.agent),
            cma_core_store::rules::answers_yes(same_agent, actual, recorded.agent) ==> cma_core_store::rules::answers_one_result(source),
            forall|found: S| #[trigger] source.ensures((), Ok::<S, E>(found)) ==> cma_core_store::rules::answers_one_result_for(same_source, found, recorded.source),
            captured_agent_confirmed_rule(actual, recorded, same_agent, source, same_source, stored, one),
            captured_agent_confirmed_rule(actual, recorded, same_agent, source, same_source, stored, other),
        ensures
            one == other,
    {
    }
}
