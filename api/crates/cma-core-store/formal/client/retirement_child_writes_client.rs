use cma_core_store::sandbox_storage::retirement_child_writes::rules::*;
use cma_kit_mongo::{guarded::TransitionOutcome, transactions::CommitResolution};
use vstd::prelude::*;

verus! {
    pub fn a_child_has_five_attempts(late: usize)
        requires late >= 5,
    {
        let first = child_insert_attempt(0);
        let last = child_insert_attempt(4);
        let ended = child_insert_attempt(late);
        assert(first && last && !ended); // checks child_insert_attempt_rule with retirement_child_writes_client::a_child_has_five_attempts in retirement_child_writes::a_child_insertion_has_five_attempts
    }

    pub fn only_a_confirmed_commit_stores_a_child(duplicate: bool, retryable: bool) {
        let stored = child_insert_step(ChildInsertEnd::<u32>::Sent(CommitResolution::Committed), 1u8, 2u8);
        let retried = child_insert_step(ChildInsertEnd::<u32>::Sent(CommitResolution::Retry(7)), 1u8, 2u8);
        let unknown = child_insert_step(ChildInsertEnd::<u32>::Sent(CommitResolution::Unknown(7)), 1u8, 2u8);
        let failed = child_insert_step(ChildInsertEnd::<u32>::Sent(CommitResolution::Failed(8)), 1u8, 2u8);
        let fenced = child_insert_step(ChildInsertEnd::<u32>::Fenced, 1u8, 2u8);
        let lost = child_insert_step(ChildInsertEnd::<u32>::Failed { retryable: true, duplicate, error: 9 }, 1u8, 2u8);
        let taken = child_insert_step(ChildInsertEnd::<u32>::Failed { retryable: false, duplicate: true, error: 9 }, 1u8, 2u8);
        let broken = child_insert_step(ChildInsertEnd::<u32>::Failed { retryable, duplicate: false, error: 9 }, 1u8, 2u8);
        let ghost sent = stored == ChildInsertStep::<u8, u32>::Finished(Ok(())) && retried is Again
            && unknown == ChildInsertStep::<u8, u32>::Unavailable(7) && failed == ChildInsertStep::<u8, u32>::Unavailable(8);
        let ghost refused = fenced == ChildInsertStep::<u8, u32>::Finished(Err(1)) && lost is Again
            && taken == ChildInsertStep::<u8, u32>::Finished(Err(2)) && (!retryable ==> broken == ChildInsertStep::<u8, u32>::Unavailable(9));
        assert(sent && refused); // checks child_insert_step_rule with retirement_child_writes_client::only_a_confirmed_commit_stores_a_child in retirement_child_writes::only_a_confirmed_commit_stores_the_child
    }

    pub fn a_settlement_repeats_the_lease_fence(fence: i64, revision: i64) {
        let plan = child_settlement_plan(fence, revision);
        let ghost names = plan.status@ == "deleted"@ && plan.lease_operation@ == "op_id"@ && plan.lease_fence.0@ == plan.fence.0@
            && plan.fence.0@ == "op_fence"@ && plan.update.0@ == "$set"@ && plan.update.1@ == "agent_settled_operation"@
            && plan.operation@ == "operation_id"@ && plan.generation.0@ == "observation_generation"@;
        assert(names && plan.fence.1 == fence && plan.lease_fence.1 == fence && plan.generation.1 == revision); // checks child_settlement_plan_rule with retirement_child_writes_client::a_settlement_repeats_the_lease_fence in retirement_child_writes::a_settlement_names_the_operation_its_fence_and_the_revision
    }

    pub fn only_an_applied_write_settles() {
        let applied = child_settlement_result(Ok::<_, u8>(TransitionOutcome::Applied), 1u8);
        let stale = child_settlement_result(Ok::<_, u8>(TransitionOutcome::StaleFence), 1u8);
        let newer = child_settlement_result(Ok::<_, u8>(TransitionOutcome::Superseded), 1u8);
        let failed = child_settlement_result(Err::<TransitionOutcome, u8>(2u8), 1u8);
        assert(applied == Ok::<(), u8>(()) && stale == Err::<(), u8>(1) && newer == stale && failed == Err::<(), u8>(2)); // checks child_settlement_result_rule with retirement_child_writes_client::only_an_applied_write_settles in retirement_child_writes::only_an_applied_write_settles_the_agent
    }

    pub fn a_new_item_is_found(stored: u64, other: u64)
        requires stored != other,
    {
        let same = |left: &u64, right: &u64| -> (equal: bool)
            ensures equal == (*left == *right)
        { *left == *right };
        let one = [stored];
        let two = [stored, other];
        let grown = adds_item(&one, &two, same);
        let kept = adds_item(&two, &one, same);
        let ghost before = one@;
        let ghost after = two@;
        proof {
            assert(after[1] == other && before[0] == stored && after[0] == stored);
            assert(before.len() == 1 && after.len() == 2);
            assert(!known_item(before, after, same, 1));
            assert forall|i: int| 0 <= i < before.len() implies !added_item(after, before, same, i) by {
                assert(!same.ensures((&after[0], &before[i]), false));
            }
        }
        assert(grown && !kept); // checks adds_item_rule with retirement_child_writes_client::a_new_item_is_found in retirement_child_writes::new_work_differs_from_every_stored_item
    }

    /// The same inputs have one answer.
    proof fn adds_item_has_one_answer<T, F: Fn(&T, &T) -> bool>(
        previous: &[T], next: &[T], same: F, one: bool, other: bool,
    )
        requires
            one_answer(same),
            adds_item_rule(previous@, next@, same, one),
            adds_item_rule(previous@, next@, same, other),
        ensures
            one == other,
    {
    }
}
